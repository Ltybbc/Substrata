//! Preset import/export (`.substrata.json`) with strict validation, sanitization, and UNC blocking.

use serde::{Deserialize, Serialize};

use crate::config::{AtmospherePreset, AudioSourceKind};

pub const PRESET_FORMAT_ID: &str = "substrata.preset";
pub const PRESET_FORMAT_VERSION: u32 = 1;
pub const MAX_PRESET_JSON_BYTES: usize = 1024 * 1024; // 1 MiB

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PresetFile {
    pub format: String,
    pub version: u32,
    pub preset: AtmospherePreset,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresetImportError {
    TooLarge(usize),
    InvalidJson(String),
    InvalidFormat(String),
    UnsupportedVersion(u32),
    UncPathRejected(String),
}

impl std::fmt::Display for PresetImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLarge(n) => write!(f, "preset file too large ({n} bytes)"),
            Self::InvalidJson(e) => write!(f, "invalid preset JSON: {e}"),
            Self::InvalidFormat(s) => write!(f, "invalid preset format: {s}"),
            Self::UnsupportedVersion(v) => write!(f, "unsupported preset version: {v}"),
            Self::UncPathRejected(p) => write!(f, "UNC network path rejected: {p}"),
        }
    }
}

impl std::error::Error for PresetImportError {}

/// Returns `true` if `path` looks like a Windows UNC or device-namespace network path.
pub fn is_unc_path(path: &str) -> bool {
    let trimmed = path.trim();
    trimmed.starts_with(r"\\")
        || trimmed.starts_with("//")
        || trimmed.to_ascii_uppercase().starts_with(r"\\?\UNC\")
}

/// Serializes an [`AtmospherePreset`] into a pretty `.substrata.json` payload.
pub fn export_preset_json(preset: &AtmospherePreset) -> String {
    let file = PresetFile {
        format: PRESET_FORMAT_ID.to_string(),
        version: PRESET_FORMAT_VERSION,
        preset: preset.clone(),
    };
    serde_json::to_string_pretty(&file).unwrap_or_else(|_| "{}".to_string())
}

/// Parses, validates, sanitizes, and checks UNC paths on a `.substrata.json` payload.
pub fn import_preset_json(json: &str) -> Result<AtmospherePreset, PresetImportError> {
    if json.len() > MAX_PRESET_JSON_BYTES {
        return Err(PresetImportError::TooLarge(json.len()));
    }
    let parsed: PresetFile =
        serde_json::from_str(json).map_err(|e| PresetImportError::InvalidJson(e.to_string()))?;
    if parsed.format != PRESET_FORMAT_ID {
        return Err(PresetImportError::InvalidFormat(parsed.format));
    }
    if parsed.version != PRESET_FORMAT_VERSION {
        return Err(PresetImportError::UnsupportedVersion(parsed.version));
    }

    let mut preset = parsed.preset;
    // Reject UNC paths in video scene, per-monitor overrides, and audio sources.
    if let Some(ref v) = preset.video {
        if is_unc_path(&v.path) {
            return Err(PresetImportError::UncPathRejected(v.path.clone()));
        }
    }
    for ov in preset.per_monitor_shaders.values() {
        if let Some(ref v) = ov.video {
            if is_unc_path(&v.path) {
                return Err(PresetImportError::UncPathRejected(v.path.clone()));
            }
        }
    }
    for src in &preset.audio_sources {
        if let AudioSourceKind::AudioFile { path } = &src.kind {
            if is_unc_path(path) {
                return Err(PresetImportError::UncPathRejected(path.clone()));
            }
        }
    }

    preset.shader_params = preset.shader_params.sanitized();
    for ov in preset.per_monitor_shaders.values_mut() {
        ov.params = ov.params.sanitized();
    }
    Ok(preset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ShaderId, ShaderParams, SubstrataConfig, VideoSceneConfig};

    #[test]
    fn preset_roundtrip_sanitizes_and_matches() {
        let mut preset = SubstrataConfig::default_with_presets().presets[0].clone();
        preset.shader_params.speed = 99.0; // out of range
        let json = export_preset_json(&preset);
        let imported = import_preset_json(&json).expect("import should succeed");
        let mut expected = preset;
        expected.shader_params = expected.shader_params.sanitized();
        assert_eq!(imported, expected);
    }

    #[test]
    fn preset_import_rejects_unc_paths() {
        let mut preset = SubstrataConfig::default_with_presets().presets[0].clone();
        preset.video = Some(VideoSceneConfig {
            path: r"\\server\share\loop.mp4".to_string(),
            ..VideoSceneConfig::default()
        });
        let json = export_preset_json(&preset);
        assert!(matches!(
            import_preset_json(&json),
            Err(PresetImportError::UncPathRejected(_))
        ));
        let _ = (ShaderId::AuroraFlow, ShaderParams::default());
    }
}
