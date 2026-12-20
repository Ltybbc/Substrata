//! Asynchronous IPC contract over Windows Named Pipes.
//!
//! Messages use length-prefixed (`u32` little-endian) UTF-8 JSON frames so
//! both Rust daemons and a future Tauri 2 / Svelte 5 UI can communicate cleanly.

use crate::automation::AutomationRule;
use crate::config::{
    AppLocale, AtmosphereCycleConfig, AudioMoodConfig, AudioReactivitySource, AudioSourceConfig,
    CanvasInteractionConfig, DuckingMode, HudConfig, ModulationRoute, MonitorMode,
    MonitorShaderOverride, OverlayLayerConfig, PerformanceGuardConfig, PostFxConfig, RenderMode,
    ShaderId, ShaderParams, SubstrataConfig, VideoSceneConfig, VisualSceneKind,
};
use crate::topology::MonitorRect;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Default Windows Named Pipe endpoint for daemon -> renderer commands.
pub const DEFAULT_PIPE_NAME: &str = r"\\.\pipe\substrata-ipc-v1";

/// Control Center Named Pipe endpoint for UI -> daemon RPC commands.
pub const CONTROL_PIPE_NAME: &str = r"\\.\pipe\substrata-control-v1";

/// Maximum accepted IPC frame payload size (4 MiB) to prevent malformed length OOMs.
pub const MAX_IPC_FRAME_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum IpcError {
    #[error("IPC frame exceeds max size ({size} > {MAX_IPC_FRAME_BYTES} bytes)")]
    FrameTooLarge { size: usize },
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
}

/// Playback status reported by Windows SMTC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MediaPlaybackStatus {
    #[default]
    Stopped,
    Playing,
    Paused,
}

/// Active Windows media session metadata and extracted album-art palette.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct NowPlayingInfo {
    pub available: bool,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub status: MediaPlaybackStatus,
    pub thumbnail_data_url: Option<String>,
    pub extracted_palette: Option<[[f32; 4]; 4]>,
}

/// Current operational state of Performance Guard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PerformanceGuardState {
    #[default]
    Active,
    Disabled,
    PausedAll,
    PausedMonitor,
    Throttled,
}

/// Live Performance Guard status reported to Control Center and system tray.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct PerformanceGuardStatus {
    pub state: PerformanceGuardState,
    pub active_process: Option<String>,
    pub covered_monitor_index: Option<usize>,
    pub audio_paused: bool,
}

/// Status of the zero-allocation Music vs Speech/Silence mood palette detector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AudioMoodState {
    #[default]
    Disabled,
    WaitingForMusic,
    MusicDetectedLatched,
    OverriddenByCoverArt,
}

/// Live Audio Mood detector status and latched 4-color palette.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct AudioMoodInfo {
    pub state: AudioMoodState,
    pub confidence: f32,
    pub latched_palette: Option<[[f32; 4]; 4]>,
    #[serde(default)]
    pub mood_id: Option<String>,
    #[serde(default)]
    pub mood_index: Option<u16>,
}

/// Source language format of a user-supplied custom shader file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CustomShaderKind {
    Wgsl,
    Glsl,
}

/// Auto-generated UI control specification extracted from ISF JSON or `// @param` annotations.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CustomShaderParamKind {
    Float {
        min: f32,
        max: f32,
        default: f32,
    },
    Bool {
        default: bool,
    },
    Color {
        default: [f32; 4],
    },
}

/// Metadata describing one user-tunable parameter mapped into `ShaderParams::custom_params`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CustomShaderParamMeta {
    pub name: String,
    pub label: String,
    /// Starting flat channel index in `0..16` (`custom_params[slot / 4][slot % 4]`).
    /// `Color` consumes 4 consecutive aligned channels.
    pub slot: usize,
    pub kind: CustomShaderParamKind,
}

/// Compilation or validation error reported for a custom shader without crashing the renderer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomShaderDiagnostic {
    pub slug: String,
    pub file_name: String,
    #[serde(default)]
    pub line: Option<u32>,
    #[serde(default)]
    pub column: Option<u32>,
    pub message: String,
}

/// Registry metadata for a discovered custom shader file on disk.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CustomShaderMeta {
    pub slug: String,
    pub name: String,
    pub file_name: String,
    pub path: String,
    pub kind: CustomShaderKind,
    #[serde(default)]
    pub params: Vec<CustomShaderParamMeta>,
    #[serde(default)]
    pub default_custom_params: [[f32; 4]; 4],
    #[serde(default)]
    pub diagnostic: Option<CustomShaderDiagnostic>,
}

/// Progress of an active MP4 clip recording.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipProgress {
    pub monitor_index: usize,
    pub elapsed_ms: u64,
    pub total_ms: u64,
}

/// Full live daemon state synchronized to Control Center upon connect or mutation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FullStateSnapshot {
    pub config: SubstrataConfig,
    pub active_shader: ShaderId,
    pub active_shader_params: ShaderParams,
    pub active_scene_kind: VisualSceneKind,
    pub active_video: Option<VideoSceneConfig>,
    pub per_monitor_shaders: BTreeMap<String, MonitorShaderOverride>,
    pub audio_sources: Vec<AudioSourceConfig>,
    pub monitors: Vec<MonitorRect>,
    pub renderer_connected: bool,
    pub renderer_name: String,
    pub audio_enabled: bool,
    pub snapshots_dir_abs: String,
    #[serde(default)]
    pub shaders_dir_abs: String,
    #[serde(default)]
    pub custom_shaders: Vec<CustomShaderMeta>,
    pub now_playing: NowPlayingInfo,
    #[serde(default)]
    pub performance_guard_status: PerformanceGuardStatus,
    #[serde(default)]
    pub audio_mood: AudioMoodInfo,
    #[serde(default)]
    pub autostart_enabled: bool,
    #[serde(default)]
    pub clip_recording: Option<ClipProgress>,
    #[serde(default)]
    pub last_clip_path: Option<String>,
    #[serde(default)]
    pub last_clip_error: Option<String>,
}

fn default_system_volume() -> f32 {
    1.0
}

/// Commands sent between `core-daemon`, `renderer-native`, and `control-center`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum IpcCommand {
    GetFullState,
    SetShader {
        monitor_index: Option<usize>,
        shader: ShaderId,
        params: ShaderParams,
    },
    SetVideoScene {
        monitor_index: Option<usize>,
        video: VideoSceneConfig,
    },
    SetSceneKind {
        monitor_index: Option<usize>,
        kind: VisualSceneKind,
    },
    SetPaletteOverride {
        palette: Option<[[f32; 4]; 4]>,
    },
    ApplyPreset {
        preset_id: String,
    },
    SavePreset {
        name: String,
        id: Option<String>,
    },
    DeletePreset {
        preset_id: String,
    },
    SetMonitorMode {
        mode: MonitorMode,
    },
    UpdateAudioSource {
        source: AudioSourceConfig,
    },
    AddAudioSource {
        source: AudioSourceConfig,
    },
    RemoveAudioSource {
        source_id: String,
    },
    SetMasterMute {
        muted: bool,
    },
    SetMasterVolume {
        volume: f32,
    },
    SetAudioReactivitySource {
        source: AudioReactivitySource,
    },
    SetMusicPaletteSync {
        enabled: bool,
    },
    SetDuckingConfig {
        mode: DuckingMode,
        depth: f32,
    },
    SetAudioSensitivity {
        sensitivity: f32,
        auto_gain: bool,
    },
    SetAudioMoodPalette {
        enabled: bool,
    },
    SetAudioMoodConfig {
        config: AudioMoodConfig,
    },
    SetHudMoodInfo {
        state: AudioMoodState,
        mood_index: Option<u16>,
        confidence: f32,
        palette: [[f32; 4]; 4],
    },
    SetPerformanceGuardConfig {
        config: PerformanceGuardConfig,
    },
    SetRenderPerformanceState {
        paused_all: bool,
        paused_monitors: Vec<usize>,
        throttle_fps: Option<u32>,
    },
    SetHudConfig {
        config: HudConfig,
    },
    SetHudNowPlaying {
        available: bool,
        title: String,
        artist: String,
        status: MediaPlaybackStatus,
        accent_color: Option<[f32; 4]>,
        #[serde(default)]
        thumbnail_rgba_b64: Option<String>,
        #[serde(default = "default_system_volume")]
        system_volume: f32,
    },
    SetSystemVolume {
        volume: f32,
    },
    SetHudSceneInfo {
        preset_id: String,
        preset_name: String,
        active_voices: usize,
    },
    SetCanvasInteraction {
        config: CanvasInteractionConfig,
    },
    ClearCanvas,
    SetAtmosphereCycle {
        config: AtmosphereCycleConfig,
    },
    SetOverlayLayer {
        config: OverlayLayerConfig,
    },
    SetPostFx {
        config: PostFxConfig,
    },
    SetModulationRoutes {
        routes: Vec<ModulationRoute>,
    },
    ListCustomShaders,
    ImportCustomShader {
        source_path: String,
    },
    ReloadCustomShaders,
    SetCustomShaderParam {
        monitor_index: Option<usize>,
        slug: String,
        slot: usize,
        values: Vec<f32>,
    },
    ReportCustomShaderDiagnostics {
        diagnostics: Vec<CustomShaderDiagnostic>,
    },
    GetRuntimeStatus,
    MediaPlayPause,
    MediaNext,
    MediaPrevious,
    GetNowPlaying,
    TakeSnapshot {
        output_dir: Option<String>,
    },
    SetRenderMode {
        mode: RenderMode,
    },
    SetTargetFps {
        fps: u32,
    },
    SetLocale {
        locale: AppLocale,
    },
    SetAutostart {
        enabled: bool,
    },
    RecordClip {
        monitor_index: usize,
        duration_secs: u32,
    },
    ReportClipStatus {
        progress: Option<ClipProgress>,
        last_path: Option<String>,
        last_error: Option<String>,
    },
    ExportPreset {
        preset_id: String,
        path: String,
    },
    ImportPreset {
        path: String,
    },
    SetAutomationRules {
        rules: Vec<AutomationRule>,
    },
    Shutdown,
}

/// Responses returned over the IPC pipes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum IpcResponse {
    Ack,
    FullState { state: Box<FullStateSnapshot> },
    NowPlaying { info: Box<NowPlayingInfo> },
    RuntimeStatus {
        now_playing: Box<NowPlayingInfo>,
        performance_guard_status: PerformanceGuardStatus,
        audio_mood: AudioMoodInfo,
        #[serde(default)]
        canvas_interaction: CanvasInteractionConfig,
        #[serde(default)]
        atmosphere_cycle: AtmosphereCycleConfig,
        #[serde(default)]
        hud: HudConfig,
        #[serde(default)]
        custom_shaders: Vec<CustomShaderMeta>,
    },
    CustomShaders {
        shaders: Vec<CustomShaderMeta>,
        shaders_dir_abs: String,
    },
    SnapshotSaved { paths: Vec<String> },
    Error { message: String },
}

/// Serializes any serde value into a length-prefixed (`u32` LE) JSON frame.
pub fn encode_frame<T: Serialize>(value: &T) -> Result<Vec<u8>, IpcError> {
    let payload = serde_json::to_vec(value)?;
    if payload.len() > MAX_IPC_FRAME_BYTES {
        return Err(IpcError::FrameTooLarge {
            size: payload.len(),
        });
    }
    let mut frame = Vec::with_capacity(4 + payload.len());
    frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(&payload);
    Ok(frame)
}

/// Deserializes a JSON payload slice (without the 4-byte length header).
pub fn decode_payload<T: for<'de> Deserialize<'de>>(payload: &[u8]) -> Result<T, IpcError> {
    Ok(serde_json::from_slice(payload)?)
}

/// Writes a length-prefixed JSON frame to an async writer.
pub async fn write_frame<W, T>(writer: &mut W, value: &T) -> Result<(), IpcError>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let frame = encode_frame(value)?;
    writer.write_all(&frame).await?;
    writer.flush().await?;
    Ok(())
}

/// Reads one length-prefixed JSON frame from an async reader.
///
/// Returns `Ok(None)` on clean EOF before the 4-byte length prefix.
pub async fn read_frame<R, T>(reader: &mut R) -> Result<Option<T>, IpcError>
where
    R: AsyncRead + Unpin,
    T: for<'de> Deserialize<'de>,
{
    let mut len_buf = [0u8; 4];
    match reader.read_exact(&mut len_buf).await {
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(err) => return Err(IpcError::Io(err)),
    }

    let len = u32::from_le_bytes(len_buf) as usize;
    if len > MAX_IPC_FRAME_BYTES {
        return Err(IpcError::FrameTooLarge { size: len });
    }

    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload).await?;
    let parsed = decode_payload(&payload)?;
    Ok(Some(parsed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AmbienceEnvironment, AudioSourceKind, RainIntensity, VideoScaleMode};

    #[tokio::test]
    async fn ipc_command_roundtrip_over_duplex() {
        let commands = vec![
            IpcCommand::GetFullState,
            IpcCommand::SetShader {
                monitor_index: Some(1),
                shader: ShaderId::Custom("chromatic_waves".to_string()),
                params: ShaderParams {
                    custom_params: [
                        [1.5, 0.75, 1.0, 0.0],
                        [0.2, 0.4, 0.8, 1.0],
                        [0.0; 4],
                        [0.0; 4],
                    ],
                    ..ShaderParams::default()
                },
            },
            IpcCommand::ListCustomShaders,
            IpcCommand::ImportCustomShader {
                source_path: "C:\\shaders\\demo.wgsl".to_string(),
            },
            IpcCommand::ReloadCustomShaders,
            IpcCommand::SetCustomShaderParam {
                monitor_index: Some(0),
                slug: "chromatic_waves".to_string(),
                slot: 4,
                values: vec![0.2, 0.6, 0.9, 1.0],
            },
            IpcCommand::ReportCustomShaderDiagnostics {
                diagnostics: vec![CustomShaderDiagnostic {
                    slug: "broken".to_string(),
                    file_name: "broken.glsl".to_string(),
                    line: Some(12),
                    column: Some(5),
                    message: "unexpected token".to_string(),
                }],
            },
            IpcCommand::SetVideoScene {
                monitor_index: Some(0),
                video: VideoSceneConfig {
                    path: "C:\\videos\\rain.mp4".to_string(),
                    scale_mode: VideoScaleMode::Fit,
                    playback_rate: 1.5,
                    brightness: 1.1,
                    saturation: 0.9,
                },
            },
            IpcCommand::SetSceneKind {
                monitor_index: Some(0),
                kind: VisualSceneKind::Video,
            },
            IpcCommand::SetPaletteOverride {
                palette: Some(ShaderParams::default().palette),
            },
            IpcCommand::SavePreset {
                name: "Midnight Rain".to_string(),
                id: None,
            },
            IpcCommand::DeletePreset {
                preset_id: "midnight-rain".to_string(),
            },
            IpcCommand::SetMonitorMode {
                mode: MonitorMode::LinkedPair,
            },
            IpcCommand::UpdateAudioSource {
                source: AudioSourceConfig {
                    id: "rain".to_string(),
                    kind: AudioSourceKind::ProceduralRain {
                        intensity: RainIntensity::Heavy,
                    },
                    x: -0.5,
                    y: 0.25,
                    distance: 1.5,
                    volume: 0.8,
                    muted: false,
                },
            },
            IpcCommand::UpdateAudioSource {
                source: AudioSourceConfig {
                    id: "wind".to_string(),
                    kind: AudioSourceKind::ProceduralWind {
                        speed: 0.6,
                        gustiness: 0.5,
                    },
                    x: 0.5,
                    y: 0.25,
                    distance: 1.5,
                    volume: 0.4,
                    muted: false,
                },
            },
            IpcCommand::UpdateAudioSource {
                source: AudioSourceConfig {
                    id: "fire".to_string(),
                    kind: AudioSourceKind::ProceduralFire { intensity: 0.7 },
                    x: 0.0,
                    y: 0.6,
                    distance: 0.9,
                    volume: 0.8,
                    muted: false,
                },
            },
            IpcCommand::UpdateAudioSource {
                source: AudioSourceConfig {
                    id: "ambience".to_string(),
                    kind: AudioSourceKind::ProceduralAmbience {
                        environment: AmbienceEnvironment::Forest,
                    },
                    x: -0.4,
                    y: -0.3,
                    distance: 1.8,
                    volume: 0.5,
                    muted: false,
                },
            },
            IpcCommand::AddAudioSource {
                source: AudioSourceConfig {
                    id: "custom".to_string(),
                    kind: AudioSourceKind::AudioFile {
                        path: "assets/rain.ogg".to_string(),
                    },
                    x: 0.2,
                    y: 0.4,
                    distance: 1.0,
                    volume: 0.7,
                    muted: false,
                },
            },
            IpcCommand::RemoveAudioSource {
                source_id: "custom".to_string(),
            },
            IpcCommand::SetMasterMute { muted: true },
            IpcCommand::SetAudioReactivitySource {
                source: AudioReactivitySource::Auto,
            },
            IpcCommand::SetMusicPaletteSync { enabled: true },
            IpcCommand::SetDuckingConfig {
                mode: DuckingMode::DuckPadOnly,
                depth: 0.75,
            },
            IpcCommand::SetAudioSensitivity {
                sensitivity: 2.25,
                auto_gain: true,
            },
            IpcCommand::SetAudioMoodPalette { enabled: true },
            IpcCommand::SetAudioMoodConfig {
                config: AudioMoodConfig::default(),
            },
            IpcCommand::SetHudMoodInfo {
                state: AudioMoodState::MusicDetectedLatched,
                mood_index: Some(12),
                confidence: 0.87,
                palette: ShaderParams::default().palette,
            },
            IpcCommand::SetPerformanceGuardConfig {
                config: PerformanceGuardConfig::default(),
            },
            IpcCommand::SetRenderPerformanceState {
                paused_all: false,
                paused_monitors: vec![1],
                throttle_fps: Some(15),
            },
            IpcCommand::SetHudConfig {
                config: HudConfig::default(),
            },
            IpcCommand::SetHudNowPlaying {
                available: true,
                title: "Track".to_string(),
                artist: "Artist".to_string(),
                status: MediaPlaybackStatus::Playing,
                accent_color: Some([0.2, 0.8, 0.7, 1.0]),
                thumbnail_rgba_b64: Some("AAAA".to_string()),
                system_volume: 0.65,
            },
            IpcCommand::SetSystemVolume { volume: 0.42 },
            IpcCommand::SetHudSceneInfo {
                preset_id: "night-rain-aurora".to_string(),
                preset_name: "Night Rain & Aurora".to_string(),
                active_voices: 3,
            },
            IpcCommand::SetCanvasInteraction {
                config: CanvasInteractionConfig::default(),
            },
            IpcCommand::ClearCanvas,
            IpcCommand::SetAtmosphereCycle {
                config: AtmosphereCycleConfig::default(),
            },
            IpcCommand::SetOverlayLayer {
                config: OverlayLayerConfig::default(),
            },
            IpcCommand::SetPostFx {
                config: PostFxConfig::default(),
            },
            IpcCommand::SetModulationRoutes {
                routes: vec![ModulationRoute::default()],
            },
            IpcCommand::GetRuntimeStatus,
            IpcCommand::MediaPlayPause,
            IpcCommand::MediaNext,
            IpcCommand::MediaPrevious,
            IpcCommand::GetNowPlaying,
            IpcCommand::TakeSnapshot {
                output_dir: Some("snapshots".to_string()),
            },
            IpcCommand::SetRenderMode {
                mode: RenderMode::WindowedPreview,
            },
            IpcCommand::SetTargetFps { fps: 120 },
            IpcCommand::SetLocale {
                locale: AppLocale::Ru,
            },
            IpcCommand::SetAutostart { enabled: true },
            IpcCommand::Shutdown,
        ];

        let (mut client, mut server) = tokio::io::duplex(16384);
        for cmd in &commands {
            write_frame(&mut client, cmd).await.expect("write frame");
            let decoded: IpcCommand = read_frame(&mut server)
                .await
                .expect("read frame")
                .expect("some command");
            assert_eq!(&decoded, cmd);
        }

        let resp = IpcResponse::SnapshotSaved {
            paths: vec!["snapshots/frame.png".to_string()],
        };
        write_frame(&mut server, &resp).await.expect("write resp");
        let decoded_resp: IpcResponse = read_frame(&mut client)
            .await
            .expect("read resp")
            .expect("some resp");
        assert_eq!(decoded_resp, resp);

        let now_playing = IpcResponse::NowPlaying {
            info: Box::new(NowPlayingInfo {
                available: true,
                title: "Midnight".to_string(),
                artist: "Substrata".to_string(),
                album: "Stage 3".to_string(),
                status: MediaPlaybackStatus::Playing,
                thumbnail_data_url: None,
                extracted_palette: Some(ShaderParams::default().palette),
            }),
        };
        write_frame(&mut server, &now_playing)
            .await
            .expect("write now playing");
        let decoded_np: IpcResponse = read_frame(&mut client)
            .await
            .expect("read now playing")
            .expect("some now playing");
        assert_eq!(decoded_np, now_playing);

        let full_resp = IpcResponse::FullState {
            state: Box::new(FullStateSnapshot {
                config: SubstrataConfig::default_with_presets(),
                active_shader: ShaderId::AuroraFlow,
                active_shader_params: ShaderParams::default(),
                active_scene_kind: VisualSceneKind::Shader,
                active_video: None,
                per_monitor_shaders: BTreeMap::new(),
                audio_sources: vec![],
                monitors: vec![],
                renderer_connected: true,
                renderer_name: "renderer-native".to_string(),
                audio_enabled: true,
                snapshots_dir_abs: "snapshots".to_string(),
                shaders_dir_abs: "shaders".to_string(),
                custom_shaders: vec![],
                now_playing: NowPlayingInfo::default(),
                performance_guard_status: PerformanceGuardStatus::default(),
                audio_mood: AudioMoodInfo::default(),
                autostart_enabled: false,
                clip_recording: None,
                last_clip_path: None,
                last_clip_error: None,
            }),
        };
        write_frame(&mut server, &full_resp)
            .await
            .expect("write full state");
        let decoded_full: IpcResponse = read_frame(&mut client)
            .await
            .expect("read full state")
            .expect("some full state");
        assert_eq!(decoded_full, full_resp);

        let rt_resp = IpcResponse::RuntimeStatus {
            now_playing: Box::new(NowPlayingInfo::default()),
            performance_guard_status: PerformanceGuardStatus {
                state: PerformanceGuardState::PausedMonitor,
                active_process: Some("game.exe".to_string()),
                covered_monitor_index: Some(0),
                audio_paused: true,
            },
            audio_mood: AudioMoodInfo {
                state: AudioMoodState::MusicDetectedLatched,
                confidence: 0.82,
                latched_palette: Some(ShaderParams::default().palette),
                mood_id: Some("emerald_mist".to_string()),
                mood_index: Some(29),
            },
            canvas_interaction: CanvasInteractionConfig::default(),
            atmosphere_cycle: AtmosphereCycleConfig::default(),
            hud: HudConfig::default(),
            custom_shaders: vec![],
        };
        write_frame(&mut server, &rt_resp)
            .await
            .expect("write runtime status");
        let decoded_rt: IpcResponse = read_frame(&mut client)
            .await
            .expect("read runtime status")
            .expect("some runtime status");
        assert_eq!(decoded_rt, rt_resp);
    }
}
