//! Custom shader discovery, path helpers, starter examples, and ISF / `// @param` metadata parsing.

use crate::ipc::{
    CustomShaderDiagnostic, CustomShaderKind, CustomShaderMeta, CustomShaderParamKind,
    CustomShaderParamMeta,
};
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::path::Path;

/// Maximum accepted custom shader file size (256 KiB).
pub const MAX_CUSTOM_SHADER_BYTES: usize = 256 * 1024;

/// Maximum number of scalar float channels mapped into `ShaderParams::custom_params` (`4 x vec4`).
pub const MAX_CUSTOM_PARAM_CHANNELS: usize = 16;

/// Built-in starter custom shaders copied into an empty `shaders/` folder on first run.
pub const EXAMPLE_CUSTOM_SHADERS: &[(&str, &str)] = &[
    (
        "chromatic_waves.wgsl",
        include_str!("../assets/shaders/chromatic_waves.wgsl"),
    ),
    (
        "audio_horizon.glsl",
        include_str!("../assets/shaders/audio_horizon.glsl"),
    ),
    (
        "prism_tunnel.glsl",
        include_str!("../assets/shaders/prism_tunnel.glsl"),
    ),
];

/// Returns `true` for supported custom shader file extensions (case-insensitive, without leading dot).
pub fn is_supported_shader_ext(ext: &str) -> bool {
    shader_kind_from_ext(ext).is_some()
}

/// Maps a file extension (without leading dot) to its [`CustomShaderKind`].
pub fn shader_kind_from_ext(ext: &str) -> Option<CustomShaderKind> {
    match ext.to_ascii_lowercase().as_str() {
        "wgsl" => Some(CustomShaderKind::Wgsl),
        "glsl" | "frag" | "fs" => Some(CustomShaderKind::Glsl),
        _ => None,
    }
}

/// Normalizes a file stem into a safe, lowercase slug identifier.
pub fn normalize_shader_slug(stem: &str) -> String {
    let mut out = String::with_capacity(stem.len());
    let mut last_sep = false;
    for ch in stem.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_sep = false;
        } else if (ch == '_' || ch == '-' || ch == ' ') && !last_sep && !out.is_empty() {
            out.push('_');
            last_sep = true;
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "shader".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Converts a snake/kebab slug into a human-friendly title (e.g. `chromatic_waves` -> `Chromatic Waves`).
pub fn prettify_slug(slug: &str) -> String {
    let mut words = Vec::new();
    for part in slug.split(['_', '-']) {
        if part.is_empty() {
            continue;
        }
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            let mut word = String::new();
            for c in first.to_uppercase() {
                word.push(c);
            }
            word.push_str(chars.as_str());
            words.push(word);
        }
    }
    if words.is_empty() {
        slug.to_string()
    } else {
        words.join(" ")
    }
}

/// Ensures `dir` exists and seeds it with starter example shaders if no supported shaders exist yet.
pub fn ensure_example_custom_shaders(dir: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let has_any = fs::read_dir(dir)?.filter_map(|e| e.ok()).any(|entry| {
        let p = entry.path();
        p.is_file()
            && p.extension()
                .and_then(|e| e.to_str())
                .map(is_supported_shader_ext)
                .unwrap_or(false)
    });
    if !has_any {
        for (file_name, content) in EXAMPLE_CUSTOM_SHADERS {
            let target = dir.join(file_name);
            if !target.exists() {
                fs::write(target, content)?;
            }
        }
    }
    Ok(())
}

/// Scans `dir` for supported custom shader files, returning metadata sorted by slug.
pub fn scan_custom_shaders_dir(dir: &Path) -> Vec<CustomShaderMeta> {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in read_dir.filter_map(|e| e.ok()) {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        let Some(kind) = shader_kind_from_ext(ext) else {
            continue;
        };
        let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some(stem) = path.file_stem().and_then(|n| n.to_str()) else {
            continue;
        };
        let slug = normalize_shader_slug(stem);
        let len = entry.metadata().map(|m| m.len() as usize).unwrap_or(0);
        if len > MAX_CUSTOM_SHADER_BYTES {
            out.push(CustomShaderMeta {
                slug: slug.clone(),
                name: prettify_slug(&slug),
                file_name: file_name.to_string(),
                path: path.display().to_string(),
                kind,
                params: Vec::new(),
                default_custom_params: [[0.0; 4]; 4],
                diagnostic: Some(CustomShaderDiagnostic {
                    slug,
                    file_name: file_name.to_string(),
                    line: None,
                    column: None,
                    message: format!(
                        "File exceeds 256 KB limit ({len} > {MAX_CUSTOM_SHADER_BYTES} bytes)"
                    ),
                }),
            });
            continue;
        }

        let source = match fs::read_to_string(&path) {
            Ok(s) => s,
            Err(err) => {
                out.push(CustomShaderMeta {
                    slug: slug.clone(),
                    name: prettify_slug(&slug),
                    file_name: file_name.to_string(),
                    path: path.display().to_string(),
                    kind,
                    params: Vec::new(),
                    default_custom_params: [[0.0; 4]; 4],
                    diagnostic: Some(CustomShaderDiagnostic {
                        slug,
                        file_name: file_name.to_string(),
                        line: None,
                        column: None,
                        message: format!("Failed to read shader file: {err}"),
                    }),
                });
                continue;
            }
        };

        out.push(parse_custom_shader_metadata(
            &slug, file_name, &path, kind, &source,
        ));
    }

    out.sort_by(|a, b| a.slug.cmp(&b.slug).then_with(|| a.file_name.cmp(&b.file_name)));
    out.dedup_by(|a, b| a.slug == b.slug);
    out
}

/// Parses ISF JSON headers (`/*{ "INPUTS": [...] }*/`) and `// @param` / `// @name` annotations.
pub fn parse_custom_shader_metadata(
    slug: &str,
    file_name: &str,
    path: &Path,
    kind: CustomShaderKind,
    source: &str,
) -> CustomShaderMeta {
    let mut name: Option<String> = None;
    let mut params: Vec<CustomShaderParamMeta> = Vec::new();
    let mut seen_names: HashSet<String> = HashSet::new();
    let mut default_custom_params = [[0.0f32; 4]; 4];
    let mut next_slot = 0usize;

    // 1. Parse optional ISF JSON header `/*{ ... }*/`.
    if let Some(json_str) = extract_isf_json_block(source) {
        if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(json_str) {
            if let Some(title) = map
                .get("DESCRIPTION")
                .or_else(|| map.get("NAME"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                name = Some(title.to_string());
            }

            if let Some(Value::Array(inputs)) = map.get("INPUTS") {
                for item in inputs {
                    if let Some((pname, label, pkind)) = parse_isf_input(item) {
                        push_param(
                            pname,
                            label,
                            pkind,
                            &mut seen_names,
                            &mut next_slot,
                            &mut params,
                            &mut default_custom_params,
                        );
                    }
                }
            }
        }
    }

    // 2. Parse line-level `// @name` and `// @param` comments (supports both WGSL and GLSL).
    for line in source.lines() {
        let trimmed = line.trim();
        let Some(after_slash) = trimmed.strip_prefix("//") else {
            continue;
        };
        let directive = after_slash.trim();
        if let Some(rest) = directive.strip_prefix("@name") {
            if name.is_none() {
                let candidate = rest.trim().trim_matches('"');
                if !candidate.is_empty() {
                    name = Some(candidate.to_string());
                }
            }
        } else if let Some(rest) = directive.strip_prefix("@param") {
            if let Some((pname, label, pkind)) = parse_param_directive(rest.trim()) {
                push_param(
                    pname,
                    label,
                    pkind,
                    &mut seen_names,
                    &mut next_slot,
                    &mut params,
                    &mut default_custom_params,
                );
            }
        }
    }

    CustomShaderMeta {
        slug: slug.to_string(),
        name: name.unwrap_or_else(|| prettify_slug(slug)),
        file_name: file_name.to_string(),
        path: path.display().to_string(),
        kind,
        params,
        default_custom_params,
        diagnostic: None,
    }
}

fn push_param(
    name: String,
    label: String,
    kind: CustomShaderParamKind,
    seen_names: &mut HashSet<String>,
    next_slot: &mut usize,
    params: &mut Vec<CustomShaderParamMeta>,
    defaults: &mut [[f32; 4]; 4],
) {
    if name.is_empty() || seen_names.contains(&name) {
        return;
    }
    match kind {
        CustomShaderParamKind::Float { min, max, default } => {
            if *next_slot >= MAX_CUSTOM_PARAM_CHANNELS {
                return;
            }
            let slot = *next_slot;
            *next_slot += 1;
            let clamped = if default.is_finite() {
                default.clamp(min, max)
            } else {
                min
            };
            defaults[slot / 4][slot % 4] = clamped;
            seen_names.insert(name.clone());
            params.push(CustomShaderParamMeta {
                name,
                label,
                slot,
                kind: CustomShaderParamKind::Float {
                    min,
                    max,
                    default: clamped,
                },
            });
        }
        CustomShaderParamKind::Bool { default } => {
            if *next_slot >= MAX_CUSTOM_PARAM_CHANNELS {
                return;
            }
            let slot = *next_slot;
            *next_slot += 1;
            defaults[slot / 4][slot % 4] = if default { 1.0 } else { 0.0 };
            seen_names.insert(name.clone());
            params.push(CustomShaderParamMeta {
                name,
                label,
                slot,
                kind: CustomShaderParamKind::Bool { default },
            });
        }
        CustomShaderParamKind::Color { default } => {
            // Align color parameters to a vec4 boundary so GLSL/WGSL can index a full `vec4`.
            let aligned_slot = next_slot.div_ceil(4) * 4;
            if aligned_slot + 4 > MAX_CUSTOM_PARAM_CHANNELS {
                return;
            }
            let clean = [
                clamp01(default[0], 1.0),
                clamp01(default[1], 1.0),
                clamp01(default[2], 1.0),
                clamp01(default[3], 1.0),
            ];
            defaults[aligned_slot / 4] = clean;
            *next_slot = aligned_slot + 4;
            seen_names.insert(name.clone());
            params.push(CustomShaderParamMeta {
                name,
                label,
                slot: aligned_slot,
                kind: CustomShaderParamKind::Color { default: clean },
            });
        }
    }
}

fn clamp01(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        fallback
    }
}

/// Extracts the inner JSON object text from the first `/*{ ... }*/` ISF block comment.
pub fn extract_isf_json_block(source: &str) -> Option<&str> {
    let mut rest = source;
    let mut offset = 0usize;
    while let Some(rel_start) = rest.find("/*") {
        let abs_start = offset + rel_start;
        let after_open = &source[abs_start + 2..];
        let trimmed_ws = after_open.trim_start();
        let ws_len = after_open.len() - trimmed_ws.len();
        if trimmed_ws.starts_with('{') {
            let json_start = abs_start + 2 + ws_len;
            let close_rel = source[json_start..].find("*/")?;
            let json_end = json_start + close_rel;
            return Some(source[json_start..json_end].trim());
        }
        let advance = rel_start + 2;
        offset += advance;
        rest = &source[offset..];
    }
    None
}

fn parse_isf_input(item: &Value) -> Option<(String, String, CustomShaderParamKind)> {
    let obj = item.as_object()?;
    let name = obj.get("NAME")?.as_str()?.trim();
    if !is_valid_ident(name) {
        return None;
    }
    let label = obj
        .get("LABEL")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| prettify_slug(name));
    let ty = obj.get("TYPE")?.as_str()?.trim().to_ascii_lowercase();

    let kind = match ty.as_str() {
        "float" => {
            let min = obj.get("MIN").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
            let raw_max = obj.get("MAX").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32;
            let min = if min.is_finite() { min } else { 0.0 };
            let max = if raw_max.is_finite() && raw_max > min {
                raw_max
            } else {
                min + 1.0
            };
            let def = obj
                .get("DEFAULT")
                .and_then(|v| v.as_f64())
                .map(|v| v as f32)
                .unwrap_or((min + max) * 0.5)
                .clamp(min, max);
            CustomShaderParamKind::Float {
                min,
                max,
                default: def,
            }
        }
        "bool" => {
            let def = match obj.get("DEFAULT") {
                Some(Value::Bool(b)) => *b,
                Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0) != 0.0,
                _ => false,
            };
            CustomShaderParamKind::Bool { default: def }
        }
        "color" => {
            let default = match obj.get("DEFAULT") {
                Some(Value::Array(arr)) => [
                    arr.first().and_then(|v| v.as_f64()).unwrap_or(1.0) as f32,
                    arr.get(1).and_then(|v| v.as_f64()).unwrap_or(1.0) as f32,
                    arr.get(2).and_then(|v| v.as_f64()).unwrap_or(1.0) as f32,
                    arr.get(3).and_then(|v| v.as_f64()).unwrap_or(1.0) as f32,
                ],
                _ => [1.0, 1.0, 1.0, 1.0],
            };
            CustomShaderParamKind::Color { default }
        }
        _ => return None,
    };

    Some((name.to_string(), label, kind))
}

fn parse_param_directive(spec: &str) -> Option<(String, String, CustomShaderParamKind)> {
    let (raw_name, rest) = spec.split_once(':')?;
    let name = raw_name.trim();
    if !is_valid_ident(name) {
        return None;
    }

    let rest = rest.trim();
    let open_paren = rest.find('(')?;
    let close_paren = rest[open_paren + 1..].find(')')? + open_paren + 1;
    let type_name = rest[..open_paren].trim().to_ascii_lowercase();
    let inner = rest[open_paren + 1..close_paren].trim();
    let tail = rest[close_paren + 1..].trim();

    let label = if let Some(after_q) = tail.strip_prefix('"') {
        after_q
            .split_once('"')
            .map(|(l, _)| l.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| prettify_slug(name))
    } else {
        prettify_slug(name)
    };

    let kind = match type_name.as_str() {
        "float" => {
            let (range_part, def_part) = match inner.split_once('=') {
                Some((r, d)) => (r.trim(), Some(d.trim())),
                None => (inner, None),
            };
            let (min_s, max_s) = range_part.split_once("..")?;
            let min = min_s.trim().parse::<f32>().ok()?;
            let max = max_s.trim().parse::<f32>().ok()?;
            if !min.is_finite() || !max.is_finite() || max <= min {
                return None;
            }
            let def = match def_part {
                Some(d) => d.parse::<f32>().ok()?.clamp(min, max),
                None => (min + max) * 0.5,
            };
            CustomShaderParamKind::Float {
                min,
                max,
                default: def,
            }
        }
        "bool" => {
            let default = match inner.to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" | "on" => true,
                "false" | "0" | "no" | "off" => false,
                _ => return None,
            };
            CustomShaderParamKind::Bool { default }
        }
        "color" => {
            let default = parse_color_literal(inner)?;
            CustomShaderParamKind::Color { default }
        }
        _ => return None,
    };

    Some((name.to_string(), label, kind))
}

fn parse_color_literal(raw: &str) -> Option<[f32; 4]> {
    let trimmed = raw.trim().trim_matches('"');
    if let Some(hex) = trimmed.strip_prefix('#') {
        if hex.len() == 6 || hex.len() == 8 {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()? as f32 / 255.0;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()? as f32 / 255.0;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()? as f32 / 255.0;
            let a = if hex.len() == 8 {
                u8::from_str_radix(&hex[6..8], 16).ok()? as f32 / 255.0
            } else {
                1.0
            };
            return Some([r, g, b, a]);
        }
        return None;
    }

    let parts: Vec<f32> = trimmed
        .split(',')
        .map(|s| s.trim().parse::<f32>())
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    if parts.len() == 3 || parts.len() == 4 {
        return Some([
            clamp01(parts[0], 1.0),
            clamp01(parts[1], 1.0),
            clamp01(parts[2], 1.0),
            clamp01(parts.get(3).copied().unwrap_or(1.0), 1.0),
        ]);
    }
    None
}

fn is_valid_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_isf_json_inputs_and_aligns_color_slots() {
        let src = r#"/*{
            "DESCRIPTION": "ISF Test Shader",
            "INPUTS": [
                { "NAME": "gain", "LABEL": "Gain", "TYPE": "float", "MIN": 0.2, "MAX": 3.0, "DEFAULT": 1.5 },
                { "NAME": "invert", "TYPE": "bool", "DEFAULT": true },
                { "NAME": "tint", "LABEL": "Tint", "TYPE": "color", "DEFAULT": [0.2, 0.4, 0.8] }
            ]
        }*/
        void mainImage(out vec4 fragColor, in vec2 fragCoord) {}"#;

        let meta = parse_custom_shader_metadata(
            "isf_test",
            "isf_test.glsl",
            Path::new("shaders/isf_test.glsl"),
            CustomShaderKind::Glsl,
            src,
        );
        assert_eq!(meta.name, "ISF Test Shader");
        assert_eq!(meta.params.len(), 3);
        assert_eq!(meta.params[0].slot, 0);
        assert_eq!(meta.params[1].slot, 1);
        // Color aligns to vec4 boundary (slot 4 -> row 1).
        assert_eq!(meta.params[2].slot, 4);
        assert_eq!(meta.default_custom_params[0][0], 1.5);
        assert_eq!(meta.default_custom_params[0][1], 1.0);
        assert_eq!(meta.default_custom_params[1], [0.2, 0.4, 0.8, 1.0]);
    }

    #[test]
    fn parses_wgsl_param_directives_and_enforces_16_channel_cap() {
        let mut src = String::from(
            "// @name Wave Demo\n\
             // @param speed_mul: float(0.5..4.0 = 2.0) \"Speed\"\n\
             // @param mirror: bool(true) \"Mirror\"\n\
             // @param accent: color(#ff8040) \"Accent Color\"\n",
        );
        for i in 0..15 {
            src.push_str(&format!("// @param extra_{i}: float(0.0..1.0 = 0.25)\n"));
        }

        let meta = parse_custom_shader_metadata(
            "wave_demo",
            "wave_demo.wgsl",
            Path::new("shaders/wave_demo.wgsl"),
            CustomShaderKind::Wgsl,
            &src,
        );
        assert_eq!(meta.name, "Wave Demo");
        // Slots used: 0 (speed_mul), 1 (mirror), 4..8 (accent), 8..16 (extra_0..extra_7) => 11 params total.
        assert_eq!(meta.params.len(), 11);
        assert_eq!(meta.default_custom_params[0][0], 2.0);
        assert_eq!(meta.default_custom_params[0][1], 1.0);
        assert!((meta.default_custom_params[1][0] - 1.0).abs() < 1e-4);
        assert!((meta.default_custom_params[1][1] - 128.0 / 255.0).abs() < 1e-3);
        assert!((meta.default_custom_params[1][2] - 64.0 / 255.0).abs() < 1e-3);
        assert_eq!(meta.params[3].name, "extra_0");
        assert_eq!(meta.params[3].slot, 8);
        assert_eq!(meta.params[10].slot, 15);
    }

    #[test]
    fn handles_malformed_isf_json_gracefully() {
        let src = "/*{ not valid json }*/\n// @param glow: float(0..2 = 1.0) \"Glow\"\n";
        let meta = parse_custom_shader_metadata(
            "bad_isf",
            "bad_isf.glsl",
            Path::new("shaders/bad_isf.glsl"),
            CustomShaderKind::Glsl,
            src,
        );
        assert_eq!(meta.name, "Bad Isf");
        assert_eq!(meta.params.len(), 1);
        assert_eq!(meta.params[0].name, "glow");
        assert_eq!(meta.default_custom_params[0][0], 1.0);
    }

    #[test]
    fn starter_shaders_parse_expected_params() {
        let meta_wgsl = parse_custom_shader_metadata(
            "chromatic_waves",
            "chromatic_waves.wgsl",
            Path::new("shaders/chromatic_waves.wgsl"),
            CustomShaderKind::Wgsl,
            EXAMPLE_CUSTOM_SHADERS[0].1,
        );
        assert_eq!(meta_wgsl.name, "Chromatic Waves");
        assert_eq!(meta_wgsl.params.len(), 4);

        let meta_horizon = parse_custom_shader_metadata(
            "audio_horizon",
            "audio_horizon.glsl",
            Path::new("shaders/audio_horizon.glsl"),
            CustomShaderKind::Glsl,
            EXAMPLE_CUSTOM_SHADERS[1].1,
        );
        assert_eq!(meta_horizon.name, "Audio Horizon");
        assert_eq!(meta_horizon.params.len(), 4);
    }
}
