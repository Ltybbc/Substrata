//! Ports and lock-free command contracts for `audio-engine`.

use crate::domain::generators::SoundGenerator;
use crate::domain::spatial::{SpatialParams, SpatialVoiceProcessor};
use shared_protocol::config::{AtmosphereCycleConfig, AudioSourceKind, DuckingMode};
use shared_protocol::shm::{SPECTRUM_BANDS, WAVEFORM_SAMPLES};
use std::path::Path;
use std::sync::Arc;

/// Pre-decoded mono audio buffer ready for zero-allocation looping playback.
#[derive(Debug, Clone)]
pub struct DecodedAudio {
    pub sample_rate: u32,
    pub samples: Arc<[f32]>,
}

/// Analyzed telemetry frame emitted lock-free from the audio callback to the SHM coordinator.
#[derive(Debug, Clone, Copy)]
pub struct AnalyzedTelemetryFrame {
    pub bass: f32,
    pub mid: f32,
    pub high: f32,
    pub overall: f32,
    pub spectral_flux: f32,
    pub rms: f32,
    pub master_muted: bool,
    pub spectrum: [f32; SPECTRUM_BANDS],
    pub waveform: [u8; WAVEFORM_SAMPLES],
}

impl Default for AnalyzedTelemetryFrame {
    fn default() -> Self {
        Self {
            bass: 0.0,
            mid: 0.0,
            high: 0.0,
            overall: 0.0,
            spectral_flux: 0.0,
            rms: 0.0,
            master_muted: false,
            spectrum: [0.0; SPECTRUM_BANDS],
            waveform: [128u8; WAVEFORM_SAMPLES],
        }
    }
}

/// Copy-only voice category used inside the real-time audio callback (zero heap data).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceCategory {
    ProceduralRain,
    ProceduralWind,
    ProceduralFire,
    ProceduralAmbience,
    AmbientPad,
    AudioFile,
}

impl VoiceCategory {
    pub fn from_kind(kind: &AudioSourceKind) -> Self {
        match kind {
            AudioSourceKind::ProceduralRain { .. } => Self::ProceduralRain,
            AudioSourceKind::ProceduralWind { .. } => Self::ProceduralWind,
            AudioSourceKind::ProceduralFire { .. } => Self::ProceduralFire,
            AudioSourceKind::ProceduralAmbience { .. } => Self::ProceduralAmbience,
            AudioSourceKind::AmbientPad { .. } => Self::AmbientPad,
            AudioSourceKind::AudioFile { .. } => Self::AudioFile,
        }
    }
}

/// Deterministic FNV-1a 64-bit hash for identifying audio sources on the RT thread without `String`.
#[inline]
pub fn hash_source_id(id: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in id.as_bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Zero-allocation, `Copy` spatial update sent to the real-time audio callback.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SourceSpatialUpdate {
    pub id_hash: u64,
    pub slot_hint: Option<usize>,
    pub spatial: SpatialParams,
}

/// Port for loading user-supplied looping `.wav` / `.ogg` audio files off the audio thread.
pub trait AudioFileLoader: Send + Sync {
    fn load_mono(&self, path: &Path) -> anyhow::Result<DecodedAudio>;
}

/// Pre-allocated voice bundle constructed on the control thread and transferred to the audio callback.
/// Contains zero heap-owned `String`s so accidental drop/replace cannot allocate or free strings on RT.
pub struct PreparedVoice {
    pub id_hash: u64,
    pub category: VoiceCategory,
    pub generator: SoundGenerator,
    pub spatial: SpatialVoiceProcessor,
}

/// Lock-free commands pushed from the control thread to the real-time audio callback.
pub enum AudioCommand {
    ReplaceVoices(Vec<PreparedVoice>),
    ReplaceSingleVoice(PreparedVoice),
    UpdateSource(SourceSpatialUpdate),
    SetMasterVolume(f32),
    SetMasterMute(bool),
    SetDuckingConfig { mode: DuckingMode, depth: f32 },
    SetAtmosphereCycle {
        config: AtmosphereCycleConfig,
        current_hour: u32,
    },
    SetPerformanceGuardPause(bool),
}
