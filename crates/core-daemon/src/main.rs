#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! `core-daemon` binary: Substrata orchestrator (config, SHM, dual IPC pipes, 3D audio, renderer, tray).

mod adapters;
mod domain;
mod ports;

use crate::adapters::config_saver::ConfigSaver;
use crate::adapters::control_center_launcher::open_or_focus_control_center;
use crate::adapters::ipc_server::{
    run_control_pipe_server, run_pipe_server, ControlCommandHandler, RendererRequest,
};
use crate::adapters::performance_guard::PerformanceGuardService;
use crate::adapters::process_manager::RendererProcessManager;
use crate::adapters::system_events::SystemEventsWindow;
use crate::adapters::tray::{TrayAction, TrayController, TraySyncHandle};
use crate::adapters::win32_display::enumerate_monitors;
use crate::adapters::win32_smtc::{SmtcAction, SmtcService};
use crate::domain::state::{resolve_effective_palette, DaemonState};
use crate::ports::RendererSupervisorPort;
use audio_engine::AudioEngine;
use clap::Parser;
use shared_protocol::adapters::win32_shm::WindowsSharedMemory;
use shared_protocol::config::{
    is_unc_path, resolve_default_app_paths, AppLocale, AudioSourceKind, RenderMode, SubstrataConfig,
};
use shared_protocol::custom_shader::{
    ensure_example_custom_shaders, is_supported_shader_ext, normalize_shader_slug,
    MAX_CUSTOM_SHADER_BYTES,
};
use shared_protocol::i18n::{tr, tr_format, TextKey};
use shared_protocol::ipc::{
    FullStateSnapshot, IpcCommand, IpcResponse, MediaPlaybackStatus, CONTROL_PIPE_NAME,
    DEFAULT_PIPE_NAME,
};
use shared_protocol::shm::DEFAULT_SHM_NAME;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{broadcast, mpsc};
use tracing::{error, info, warn};

#[derive(Debug, Parser)]
#[command(name = "core-daemon", about = "Substrata interactive desktop daemon")]
struct Cli {
    /// Launch renderer in standard preview windows instead of attaching to WorkerW.
    #[arg(long)]
    windowed: bool,

    /// Disable 3D procedural audio engine output.
    #[arg(long)]
    no_audio: bool,

    /// Optional number of preview windows when `--windowed` is active (e.g. 2).
    #[arg(long, default_value_t = 0)]
    preview_monitors: usize,

    /// Path to substrata.toml configuration file (defaults to Portable or %APPDATA%\Substrata\substrata.toml).
    #[arg(long)]
    config: Option<PathBuf>,
}

#[cfg(windows)]
struct SingleInstanceGuard(windows::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl SingleInstanceGuard {
    fn acquire() -> Option<Self> {
        use windows::core::w;
        use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
        use windows::Win32::System::Threading::CreateMutexW;

        let handle = unsafe {
            CreateMutexW(None, true, w!(r"Local\SubstrataCoreDaemon_SingleInstance"))
        }
        .ok()?;
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            unsafe {
                let _ = CloseHandle(handle);
            }
            return None;
        }
        Some(Self(handle))
    }
}

#[cfg(windows)]
impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

struct DaemonControlHandler {
    state: Arc<Mutex<DaemonState>>,
    audio: Arc<AudioEngine>,
    smtc: Arc<SmtcService>,
    perf_guard: Arc<PerformanceGuardService>,
    supervisor: Arc<RendererProcessManager>,
    ipc_tx: mpsc::Sender<RendererRequest>,
    renderer_connected: Arc<AtomicBool>,
    locale_atomic: Arc<AtomicU8>,
    tray_sync: TraySyncHandle,
    config_saver: ConfigSaver,
    audio_enabled: bool,
    preview_monitors: usize,
    clip_state: Arc<Mutex<(Option<shared_protocol::ipc::ClipProgress>, Option<String>, Option<String>)>>,
    shutdown_tx: broadcast::Sender<()>,
}

impl DaemonControlHandler {
    fn current_locale(&self) -> AppLocale {
        AppLocale::from_u8(self.locale_atomic.load(Ordering::Acquire))
    }

    fn snapshots_dir_abs(rel_or_abs: &str) -> String {
        let p = Path::new(rel_or_abs);
        if p.is_absolute() {
            p.display().to_string()
        } else if let Ok(cwd) = std::env::current_dir() {
            cwd.join(p).display().to_string()
        } else {
            rel_or_abs.to_string()
        }
    }

    fn build_full_state(&self) -> FullStateSnapshot {
        let now_playing = self.smtc.snapshot();
        let raw_mood = self.audio.audio_mood_snapshot();
        let guard = self.state.lock().expect("state lock");
        let monitors = enumerate_monitors(guard.config.render_mode, self.preview_monitors);
        let snapshots_dir_abs = Self::snapshots_dir_abs(&guard.config.snapshots_dir);
        let (_, audio_mood) = resolve_effective_palette(&guard.config, &now_playing, &raw_mood);
        FullStateSnapshot {
            config: guard.config.clone(),
            active_shader: guard.active_shader.clone(),
            active_shader_params: guard.active_shader_params.clone(),
            active_scene_kind: guard.active_scene_kind,
            active_video: guard.active_video.clone(),
            per_monitor_shaders: guard.per_monitor_shaders.clone(),
            audio_sources: guard.audio_sources.clone(),
            monitors,
            renderer_connected: self.renderer_connected.load(Ordering::Acquire),
            renderer_name: "renderer-native".to_string(),
            audio_enabled: self.audio_enabled,
            snapshots_dir_abs,
            shaders_dir_abs: guard.shaders_dir.display().to_string(),
            custom_shaders: guard.custom_shaders.clone(),
            now_playing,
            performance_guard_status: self.perf_guard.status(),
            audio_mood,
            autostart_enabled: {
                #[cfg(windows)]
                {
                    crate::adapters::win32_autostart::is_autostart_enabled()
                }
                #[cfg(not(windows))]
                {
                    false
                }
            },
            clip_recording: self.clip_state.lock().ok().and_then(|g| g.0.clone()),
            last_clip_path: self.clip_state.lock().ok().and_then(|g| g.1.clone()),
            last_clip_error: self.clip_state.lock().ok().and_then(|g| g.2.clone()),
        }
    }

    async fn push_resolved_palette(&self) {
        let now_playing = self.smtc.snapshot();
        let raw_mood = self.audio.audio_mood_snapshot();
        let (palette, mood_info, fallback_pal) = {
            let guard = self.state.lock().expect("state lock");
            let (pal, mood) = resolve_effective_palette(&guard.config, &now_playing, &raw_mood);
            (pal, mood, guard.active_shader_params.palette)
        };
        let _ = self
            .ipc_tx
            .send(RendererRequest::fire_and_forget(
                IpcCommand::SetPaletteOverride { palette },
            ))
            .await;
        let _ = self
            .ipc_tx
            .send(RendererRequest::fire_and_forget(
                IpcCommand::SetHudMoodInfo {
                    state: mood_info.state,
                    mood_index: mood_info.mood_index,
                    confidence: mood_info.confidence,
                    palette: palette
                        .or(mood_info.latched_palette)
                        .unwrap_or(fallback_pal),
                },
            ))
            .await;
    }
}

impl ControlCommandHandler for DaemonControlHandler {
    fn handle<'a>(
        &'a self,
        cmd: IpcCommand,
    ) -> Pin<Box<dyn Future<Output = IpcResponse> + Send + 'a>> {
        Box::pin(async move {
            match cmd {
                IpcCommand::GetFullState => IpcResponse::FullState {
                    state: Box::new(self.build_full_state()),
                },
                IpcCommand::ApplyPreset { preset_id } => {
                    let result = {
                        let mut guard = self.state.lock().expect("state lock");
                        guard.switch_preset(&preset_id)
                    };
                    if let Some((preset, cmds)) = result {
                        self.config_saver.flush().await;
                        self.audio.apply_preset(&preset);
                        let hud_cmd = {
                            let guard = self.state.lock().expect("state lock");
                            guard.hud_scene_info_command()
                        };
                        for c in cmds {
                            let _ = self.ipc_tx.send(RendererRequest::fire_and_forget(c)).await;
                        }
                        let _ = self
                            .ipc_tx
                            .send(RendererRequest::fire_and_forget(hud_cmd))
                            .await;
                        self.tray_sync.request_sync();
                        IpcResponse::FullState {
                            state: Box::new(self.build_full_state()),
                        }
                    } else {
                        IpcResponse::Error {
                            message: tr_format(
                                self.current_locale(),
                                TextKey::ErrUnknownPreset,
                                &[("id", &preset_id)],
                            ),
                        }
                    }
                }
                IpcCommand::SavePreset { name, id } => {
                    {
                        let mut guard = self.state.lock().expect("state lock");
                        guard.save_preset(name, id);
                    }
                    self.config_saver.flush().await;
                    self.tray_sync.request_sync();
                    IpcResponse::FullState {
                        state: Box::new(self.build_full_state()),
                    }
                }
                IpcCommand::DeletePreset { preset_id } => {
                    let outcome = {
                        let mut guard = self.state.lock().expect("state lock");
                        let res = guard.delete_preset(&preset_id);
                        res.map(|switched| (switched, guard.config.active_preset.clone()))
                    };
                    match outcome {
                        Ok((true, active_id)) => {
                            self.config_saver.flush().await;
                            let preset = {
                                let guard = self.state.lock().expect("state lock");
                                guard.config.find_preset(&active_id).cloned()
                            };
                            if let Some(p) = preset {
                                self.audio.apply_preset(&p);
                                let _ = self
                                    .ipc_tx
                                    .send(RendererRequest::fire_and_forget(
                                        IpcCommand::ApplyPreset { preset_id: p.id },
                                    ))
                                    .await;
                            }
                            self.tray_sync.request_sync();
                            IpcResponse::FullState {
                                state: Box::new(self.build_full_state()),
                            }
                        }
                        Ok((false, _)) => {
                            self.config_saver.flush().await;
                            self.tray_sync.request_sync();
                            IpcResponse::FullState {
                                state: Box::new(self.build_full_state()),
                            }
                        }
                        Err(message) => IpcResponse::Error { message },
                    }
                }
                IpcCommand::SetShader {
                    monitor_index,
                    shader,
                    params,
                } => {
                    let cmd = {
                        let mut guard = self.state.lock().expect("state lock");
                        guard.set_shader(monitor_index, shader, params)
                    };
                    self.config_saver.schedule();
                    let _ = self
                        .ipc_tx
                        .send(RendererRequest::fire_and_forget(cmd))
                        .await;
                    self.tray_sync.request_sync();
                    IpcResponse::Ack
                }
                IpcCommand::SetVideoScene {
                    monitor_index,
                    video,
                } => {
                    if is_unc_path(&video.path) {
                        return IpcResponse::Error {
                            message: tr(self.current_locale(), TextKey::ErrUncPathNotAllowed)
                                .to_string(),
                        };
                    }
                    if !video.path.trim().is_empty() && !Path::new(&video.path).is_file() {
                        return IpcResponse::Error {
                            message: tr_format(
                                self.current_locale(),
                                TextKey::ErrInvalidVideoPath,
                                &[("path", &video.path)],
                            ),
                        };
                    }
                    let cmd = {
                        let mut guard = self.state.lock().expect("state lock");
                        guard.set_video_scene(monitor_index, video)
                    };
                    self.config_saver.schedule();
                    let _ = self
                        .ipc_tx
                        .send(RendererRequest::fire_and_forget(cmd))
                        .await;
                    IpcResponse::FullState {
                        state: Box::new(self.build_full_state()),
                    }
                }
                IpcCommand::SetSceneKind {
                    monitor_index,
                    kind,
                } => {
                    let cmd = {
                        let mut guard = self.state.lock().expect("state lock");
                        guard.set_scene_kind(monitor_index, kind)
                    };
                    self.config_saver.schedule();
                    let _ = self
                        .ipc_tx
                        .send(RendererRequest::fire_and_forget(cmd))
                        .await;
                    IpcResponse::FullState {
                        state: Box::new(self.build_full_state()),
                    }
                }
                IpcCommand::SetPaletteOverride { palette } => {
                    let _ = self
                        .ipc_tx
                        .send(RendererRequest::fire_and_forget(
                            IpcCommand::SetPaletteOverride { palette },
                        ))
                        .await;
                    IpcResponse::Ack
                }
                IpcCommand::SetMonitorMode { mode } => {
                    let cmd = {
                        let mut guard = self.state.lock().expect("state lock");
                        guard.switch_monitor_mode(mode)
                    };
                    self.config_saver.schedule();
                    let _ = self
                        .ipc_tx
                        .send(RendererRequest::fire_and_forget(cmd))
                        .await;
                    self.tray_sync.request_sync();
                    IpcResponse::FullState {
                        state: Box::new(self.build_full_state()),
                    }
                }
                IpcCommand::UpdateAudioSource { source } => {
                    if let AudioSourceKind::AudioFile { path } = &source.kind {
                        if is_unc_path(path) {
                            return IpcResponse::Error {
                                message: tr(self.current_locale(), TextKey::ErrUncPathNotAllowed)
                                    .to_string(),
                            };
                        }
                    }
                    let kind_changed = {
                        let mut guard = self.state.lock().expect("state lock");
                        guard.update_audio_source(source.clone())
                    };
                    self.config_saver.schedule();
                    if kind_changed {
                        self.audio.replace_single_source(&source);
                    } else {
                        self.audio.update_source(source);
                    }
                    IpcResponse::Ack
                }
                IpcCommand::AddAudioSource { source } => {
                    if let AudioSourceKind::AudioFile { path } = &source.kind {
                        if is_unc_path(path) {
                            return IpcResponse::Error {
                                message: tr(self.current_locale(), TextKey::ErrUncPathNotAllowed)
                                    .to_string(),
                            };
                        }
                    }
                    let (sources, hud_cmd) = {
                        let mut guard = self.state.lock().expect("state lock");
                        let list = guard.add_audio_source(source);
                        (list, guard.hud_scene_info_command())
                    };
                    self.config_saver.schedule();
                    self.audio.apply_sources(&sources);
                    let _ = self
                        .ipc_tx
                        .send(RendererRequest::fire_and_forget(hud_cmd))
                        .await;
                    IpcResponse::FullState {
                        state: Box::new(self.build_full_state()),
                    }
                }
                IpcCommand::RemoveAudioSource { source_id } => {
                    let (removed, sources, hud_cmd) = {
                        let mut guard = self.state.lock().expect("state lock");
                        let removed = guard.remove_audio_source(&source_id);
                        (
                            removed,
                            guard.audio_sources.clone(),
                            guard.hud_scene_info_command(),
                        )
                    };
                    if removed {
                        self.config_saver.schedule();
                        self.audio.apply_sources(&sources);
                        let _ = self
                            .ipc_tx
                            .send(RendererRequest::fire_and_forget(hud_cmd))
                            .await;
                        IpcResponse::FullState {
                            state: Box::new(self.build_full_state()),
                        }
                    } else {
                        IpcResponse::Error {
                            message: tr_format(
                                self.current_locale(),
                                TextKey::ErrAudioSourceNotFound,
                                &[("id", &source_id)],
                            ),
                        }
                    }
                }
                IpcCommand::SetMasterMute { muted } => {
                    let cmd = {
                        let mut guard = self.state.lock().expect("state lock");
                        guard.set_master_mute(muted)
                    };
                    self.config_saver.schedule();
                    self.audio.set_master_mute(muted);
                    let _ = self
                        .ipc_tx
                        .send(RendererRequest::fire_and_forget(cmd))
                        .await;
                    self.tray_sync.request_sync();
                    IpcResponse::FullState {
                        state: Box::new(self.build_full_state()),
                    }
                }
                IpcCommand::SetMasterVolume { volume } => {
                    let clamped = {
                        let mut guard = self.state.lock().expect("state lock");
                        guard.set_master_volume(volume)
                    };
                    self.config_saver.schedule();
                    self.audio.set_master_volume(clamped);
                    IpcResponse::Ack
                }
                IpcCommand::SetAudioReactivitySource { source } => {
                    {
                        let mut guard = self.state.lock().expect("state lock");
                        guard.set_audio_reactivity_source(source);
                    }
                    self.config_saver.schedule();
                    self.audio.set_reactivity_source(source);
                    IpcResponse::FullState {
                        state: Box::new(self.build_full_state()),
                    }
                }
                IpcCommand::SetMusicPaletteSync { enabled } => {
                    {
                        let mut guard = self.state.lock().expect("state lock");
                        guard.set_music_palette_sync(enabled);
                    }
                    self.config_saver.schedule();
                    self.push_resolved_palette().await;
                    self.tray_sync.request_sync();
                    IpcResponse::FullState {
                        state: Box::new(self.build_full_state()),
                    }
                }
                IpcCommand::SetDuckingConfig { mode, depth } => {
                    let (m, d) = {
                        let mut guard = self.state.lock().expect("state lock");
                        guard.set_ducking_config(mode, depth)
                    };
                    self.config_saver.schedule();
                    self.audio.set_ducking_config(m, d);
                    IpcResponse::FullState {
                        state: Box::new(self.build_full_state()),
                    }
                }
                IpcCommand::SetAudioSensitivity {
                    sensitivity,
                    auto_gain,
                } => {
                    let (s, ag) = {
                        let mut guard = self.state.lock().expect("state lock");
                        guard.set_audio_sensitivity(sensitivity, auto_gain)
                    };
                    self.config_saver.schedule();
                    self.audio.set_audio_sensitivity(s, ag);
                    IpcResponse::Ack
                }
                IpcCommand::SetAudioMoodPalette { enabled } => {
                    {
                        let mut guard = self.state.lock().expect("state lock");
                        guard.set_audio_mood_palette(enabled);
                    }
                    self.config_saver.schedule();
                    self.audio.set_audio_mood_palette(enabled);
                    self.push_resolved_palette().await;
                    IpcResponse::FullState {
                        state: Box::new(self.build_full_state()),
                    }
                }
                IpcCommand::SetAudioMoodConfig { config } => {
                    let sanitized = {
                        let mut guard = self.state.lock().expect("state lock");
                        guard.set_audio_mood_config(config)
                    };
                    self.config_saver.schedule();
                    self.audio.set_audio_mood_config(sanitized);
                    self.push_resolved_palette().await;
                    IpcResponse::FullState {
                        state: Box::new(self.build_full_state()),
                    }
                }
                IpcCommand::SetPerformanceGuardConfig { config } => {
                    {
                        let mut guard = self.state.lock().expect("state lock");
                        guard.set_performance_guard(config.clone());
                    }
                    self.config_saver.schedule();
                    self.perf_guard.update_config(config);
                    self.tray_sync.request_sync();
                    IpcResponse::FullState {
                        state: Box::new(self.build_full_state()),
                    }
                }
                IpcCommand::SetRenderPerformanceState { .. }
                | IpcCommand::SetHudNowPlaying { .. }
                | IpcCommand::SetHudSceneInfo { .. }
                | IpcCommand::SetHudMoodInfo { .. } => IpcResponse::Ack,
                IpcCommand::SetSystemVolume { volume } => {
                    let clamped = volume.clamp(0.0, 1.0);
                    self.smtc.set_system_volume(clamped);
                    let snap = self.smtc.hud_snapshot();
                    let _ = self
                        .ipc_tx
                        .send(RendererRequest::fire_and_forget(
                            IpcCommand::SetHudNowPlaying {
                                available: snap.info.available,
                                title: snap.info.title,
                                artist: snap.info.artist,
                                status: snap.info.status,
                                accent_color: snap.info.extracted_palette.map(|p| p[1]),
                                thumbnail_rgba_b64: snap.thumbnail_rgba_b64,
                                system_volume: clamped,
                            },
                        ))
                        .await;
                    IpcResponse::Ack
                }
                IpcCommand::SetCanvasInteraction { config } => {
                    let sanitized = {
                        let mut guard = self.state.lock().expect("state lock");
                        guard.set_canvas_interaction(config)
                    };
                    self.config_saver.schedule();
                    let _ = self
                        .ipc_tx
                        .send(RendererRequest::fire_and_forget(
                            IpcCommand::SetCanvasInteraction { config: sanitized },
                        ))
                        .await;
                    self.tray_sync.request_sync();
                    IpcResponse::FullState {
                        state: Box::new(self.build_full_state()),
                    }
                }
                IpcCommand::ClearCanvas => {
                    let _ = self
                        .ipc_tx
                        .send(RendererRequest::fire_and_forget(IpcCommand::ClearCanvas))
                        .await;
                    IpcResponse::Ack
                }
                IpcCommand::SetAtmosphereCycle { config } => {
                    let saved = {
                        let mut guard = self.state.lock().expect("state lock");
                        guard.set_atmosphere_cycle(config)
                    };
                    self.config_saver.schedule();
                    self.audio.set_atmosphere_cycle(saved.clone());
                    let _ = self
                        .ipc_tx
                        .send(RendererRequest::fire_and_forget(
                            IpcCommand::SetAtmosphereCycle { config: saved },
                        ))
                        .await;
                    IpcResponse::FullState {
                        state: Box::new(self.build_full_state()),
                    }
                }
                IpcCommand::SetOverlayLayer { config } => {
                    let saved = {
                        let mut guard = self.state.lock().expect("state lock");
                        guard.set_overlay_layer(config)
                    };
                    self.config_saver.schedule();
                    let _ = self
                        .ipc_tx
                        .send(RendererRequest::fire_and_forget(
                            IpcCommand::SetOverlayLayer { config: saved },
                        ))
                        .await;
                    IpcResponse::FullState {
                        state: Box::new(self.build_full_state()),
                    }
                }
                IpcCommand::SetPostFx { config } => {
                    let saved = {
                        let mut guard = self.state.lock().expect("state lock");
                        guard.set_post_fx(config)
                    };
                    self.perf_guard.set_pause_occluded(saved.pause_occluded_monitors);
                    self.config_saver.schedule();
                    let _ = self
                        .ipc_tx
                        .send(RendererRequest::fire_and_forget(IpcCommand::SetPostFx {
                            config: saved,
                        }))
                        .await;
                    IpcResponse::FullState {
                        state: Box::new(self.build_full_state()),
                    }
                }
                IpcCommand::SetModulationRoutes { routes } => {
                    let saved = {
                        let mut guard = self.state.lock().expect("state lock");
                        guard.set_modulation_routes(routes)
                    };
                    self.config_saver.schedule();
                    let _ = self
                        .ipc_tx
                        .send(RendererRequest::fire_and_forget(
                            IpcCommand::SetModulationRoutes { routes: saved },
                        ))
                        .await;
                    IpcResponse::FullState {
                        state: Box::new(self.build_full_state()),
                    }
                }
                IpcCommand::ListCustomShaders => {
                    let (shaders, shaders_dir_abs) = {
                        let mut guard = self.state.lock().expect("state lock");
                        guard.refresh_custom_shaders();
                        (
                            guard.custom_shaders.clone(),
                            guard.shaders_dir.display().to_string(),
                        )
                    };
                    IpcResponse::CustomShaders {
                        shaders,
                        shaders_dir_abs,
                    }
                }
                IpcCommand::ImportCustomShader { source_path } => {
                    let locale = self.current_locale();
                    if is_unc_path(&source_path) {
                        return IpcResponse::Error {
                            message: tr(locale, TextKey::ErrUncPathNotAllowed).to_string(),
                        };
                    }
                    let src = Path::new(&source_path);
                    if !src.is_file() {
                        return IpcResponse::Error {
                            message: tr_format(
                                locale,
                                TextKey::ErrCustomShaderNotFound,
                                &[("path", &source_path)],
                            ),
                        };
                    }
                    let ext = src
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    if !is_supported_shader_ext(&ext) {
                        return IpcResponse::Error {
                            message: tr(locale, TextKey::ErrCustomShaderInvalidExt).to_string(),
                        };
                    }
                    let file_len = std::fs::metadata(src)
                        .map(|m| m.len() as usize)
                        .unwrap_or(0);
                    if file_len > MAX_CUSTOM_SHADER_BYTES {
                        return IpcResponse::Error {
                            message: tr(locale, TextKey::ErrCustomShaderTooLarge).to_string(),
                        };
                    }

                    let shaders_dir = {
                        let guard = self.state.lock().expect("state lock");
                        guard.shaders_dir.clone()
                    };
                    if let Err(err) = std::fs::create_dir_all(&shaders_dir) {
                        let err_str = err.to_string();
                        return IpcResponse::Error {
                            message: tr_format(
                                locale,
                                TextKey::ErrCustomShaderImportFailed,
                                &[("err", &err_str)],
                            ),
                        };
                    }

                    let stem = src
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("shader");
                    let base_slug = normalize_shader_slug(stem);
                    let mut target = shaders_dir.join(format!("{base_slug}.{ext}"));
                    let mut counter = 2usize;
                    while target.exists() {
                        target = shaders_dir.join(format!("{base_slug}_{counter}.{ext}"));
                        counter += 1;
                    }
                    if let Err(err) = std::fs::copy(src, &target) {
                        let err_str = err.to_string();
                        return IpcResponse::Error {
                            message: tr_format(
                                locale,
                                TextKey::ErrCustomShaderImportFailed,
                                &[("err", &err_str)],
                            ),
                        };
                    }

                    {
                        let mut guard = self.state.lock().expect("state lock");
                        guard.refresh_custom_shaders();
                    }
                    if self.renderer_connected.load(Ordering::Acquire) {
                        let (req, rx) = RendererRequest::with_reply(IpcCommand::ReloadCustomShaders);
                        if self.ipc_tx.send(req).await.is_ok() {
                            let _ = tokio::time::timeout(Duration::from_secs(2), rx).await;
                        }
                        tokio::time::sleep(Duration::from_millis(60)).await;
                    }
                    IpcResponse::FullState {
                        state: Box::new(self.build_full_state()),
                    }
                }
                IpcCommand::ReloadCustomShaders => {
                    {
                        let mut guard = self.state.lock().expect("state lock");
                        guard.refresh_custom_shaders();
                    }
                    if self.renderer_connected.load(Ordering::Acquire) {
                        let (req, rx) = RendererRequest::with_reply(IpcCommand::ReloadCustomShaders);
                        if self.ipc_tx.send(req).await.is_ok() {
                            let _ = tokio::time::timeout(Duration::from_secs(2), rx).await;
                        }
                        tokio::time::sleep(Duration::from_millis(60)).await;
                    }
                    IpcResponse::FullState {
                        state: Box::new(self.build_full_state()),
                    }
                }
                IpcCommand::SetCustomShaderParam {
                    monitor_index,
                    slug,
                    slot,
                    values,
                } => {
                    let cmd = {
                        let mut guard = self.state.lock().expect("state lock");
                        guard.set_custom_shader_param(monitor_index, &slug, slot, &values)
                    };
                    self.config_saver.schedule();
                    let _ = self
                        .ipc_tx
                        .send(RendererRequest::fire_and_forget(cmd))
                        .await;
                    IpcResponse::Ack
                }
                IpcCommand::ReportCustomShaderDiagnostics { diagnostics } => {
                    let mut guard = self.state.lock().expect("state lock");
                    guard.update_custom_shader_diagnostics(diagnostics);
                    IpcResponse::Ack
                }
                IpcCommand::SetHudConfig { config } => {
                    let sanitized = {
                        let mut guard = self.state.lock().expect("state lock");
                        let monitors =
                            enumerate_monitors(guard.config.render_mode, self.preview_monitors);
                        guard.set_hud(config, &monitors)
                    };
                    self.config_saver.schedule();
                    let _ = self
                        .ipc_tx
                        .send(RendererRequest::fire_and_forget(IpcCommand::SetHudConfig {
                            config: sanitized,
                        }))
                        .await;
                    IpcResponse::FullState {
                        state: Box::new(self.build_full_state()),
                    }
                }
                IpcCommand::GetRuntimeStatus => {
                    let now_playing = self.smtc.snapshot();
                    let raw_mood = self.audio.audio_mood_snapshot();
                    let (audio_mood, canvas_interaction, atmosphere_cycle, hud, custom_shaders) = {
                        let guard = self.state.lock().expect("state lock");
                        (
                            resolve_effective_palette(&guard.config, &now_playing, &raw_mood).1,
                            guard.config.canvas_interaction.clone(),
                            guard.config.atmosphere_cycle.clone(),
                            guard.config.hud.clone(),
                            guard.custom_shaders.clone(),
                        )
                    };
                    IpcResponse::RuntimeStatus {
                        now_playing: Box::new(now_playing),
                        performance_guard_status: self.perf_guard.status(),
                        audio_mood,
                        canvas_interaction,
                        atmosphere_cycle,
                        hud,
                        custom_shaders,
                    }
                }
                IpcCommand::MediaPlayPause => {
                    if self.smtc.send_action(SmtcAction::PlayPause) {
                        IpcResponse::Ack
                    } else {
                        IpcResponse::Error {
                            message: tr(
                                self.current_locale(),
                                TextKey::ErrMediaControlUnavailable,
                            )
                            .to_string(),
                        }
                    }
                }
                IpcCommand::MediaNext => {
                    if self.smtc.send_action(SmtcAction::Next) {
                        IpcResponse::Ack
                    } else {
                        IpcResponse::Error {
                            message: tr(
                                self.current_locale(),
                                TextKey::ErrMediaControlUnavailable,
                            )
                            .to_string(),
                        }
                    }
                }
                IpcCommand::MediaPrevious => {
                    if self.smtc.send_action(SmtcAction::Previous) {
                        IpcResponse::Ack
                    } else {
                        IpcResponse::Error {
                            message: tr(
                                self.current_locale(),
                                TextKey::ErrMediaControlUnavailable,
                            )
                            .to_string(),
                        }
                    }
                }
                IpcCommand::GetNowPlaying => IpcResponse::NowPlaying {
                    info: Box::new(self.smtc.snapshot()),
                },
                IpcCommand::TakeSnapshot { output_dir } => {
                    let locale = self.current_locale();
                    let dir = output_dir.unwrap_or_else(|| {
                        self.state
                            .lock()
                            .expect("state lock")
                            .config
                            .snapshots_dir
                            .clone()
                    });
                    if !self.renderer_connected.load(Ordering::Acquire) {
                        return IpcResponse::Error {
                            message: tr(locale, TextKey::ErrRendererNotConnected).to_string(),
                        };
                    }
                    let (req, rx) = RendererRequest::with_reply(IpcCommand::TakeSnapshot {
                        output_dir: Some(dir),
                    });
                    if self.ipc_tx.send(req).await.is_err() {
                        return IpcResponse::Error {
                            message: tr(locale, TextKey::ErrQueueSnapshotFailed).to_string(),
                        };
                    }
                    match tokio::time::timeout(Duration::from_secs(5), rx).await {
                        Ok(Ok(resp)) => resp,
                        Ok(Err(_)) => IpcResponse::Error {
                            message: tr(locale, TextKey::ErrRendererDroppedSnapshot).to_string(),
                        },
                        Err(_) => IpcResponse::Error {
                            message: tr(locale, TextKey::ErrSnapshotTimeout).to_string(),
                        },
                    }
                }
                IpcCommand::SetRenderMode { mode } => {
                    let changed = {
                        let mut guard = self.state.lock().expect("state lock");
                        guard.set_render_mode(mode)
                    };
                    self.config_saver.flush().await;
                    if changed {
                        if let Err(err) = self.supervisor.restart(mode) {
                            let err_str = format!("{err:#}");
                            return IpcResponse::Error {
                                message: tr_format(
                                    self.current_locale(),
                                    TextKey::ErrRestartRendererFailed,
                                    &[("err", &err_str)],
                                ),
                            };
                        }
                    }
                    self.tray_sync.request_sync();
                    IpcResponse::FullState {
                        state: Box::new(self.build_full_state()),
                    }
                }
                IpcCommand::SetTargetFps { fps } => {
                    let cmd = {
                        let mut guard = self.state.lock().expect("state lock");
                        guard.set_target_fps(fps)
                    };
                    self.config_saver.schedule();
                    self.supervisor.set_target_fps(fps);
                    let _ = self
                        .ipc_tx
                        .send(RendererRequest::fire_and_forget(cmd))
                        .await;
                    IpcResponse::FullState {
                        state: Box::new(self.build_full_state()),
                    }
                }
                IpcCommand::SetLocale { locale } => {
                    {
                        let mut guard = self.state.lock().expect("state lock");
                        guard.set_locale(locale);
                    }
                    self.config_saver.schedule();
                    self.locale_atomic.store(locale.as_u8(), Ordering::Release);
                    let _ = self
                        .ipc_tx
                        .send(RendererRequest::fire_and_forget(IpcCommand::SetLocale {
                            locale,
                        }))
                        .await;
                    self.tray_sync.request_sync();
                    IpcResponse::FullState {
                        state: Box::new(self.build_full_state()),
                    }
                }
                IpcCommand::SetAutostart { enabled } => {
                    #[cfg(windows)]
                    {
                        if let Err(err) =
                            crate::adapters::win32_autostart::set_autostart_enabled(enabled)
                        {
                            let err_str = err.to_string();
                            return IpcResponse::Error {
                                message: tr_format(
                                    self.current_locale(),
                                    TextKey::ErrAutostartUpdateFailed,
                                    &[("err", &err_str)],
                                ),
                            };
                        }
                    }
                    #[cfg(not(windows))]
                    {
                        let _ = enabled;
                    }
                    IpcResponse::FullState {
                        state: Box::new(self.build_full_state()),
                    }
                }
                IpcCommand::RecordClip {
                    monitor_index,
                    duration_secs,
                } => {
                    if !matches!(duration_secs, 5 | 10 | 15) {
                        return IpcResponse::Error {
                            message: tr(self.current_locale(), TextKey::ErrClipDurationInvalid)
                                .to_string(),
                        };
                    }
                    if let Ok(mut g) = self.clip_state.lock() {
                        g.0 = Some(shared_protocol::ipc::ClipProgress {
                            monitor_index,
                            elapsed_ms: 0,
                            total_ms: (duration_secs as u64) * 1000,
                        });
                        g.2 = None;
                    }
                    let _ = self
                        .ipc_tx
                        .send(RendererRequest::fire_and_forget(IpcCommand::RecordClip {
                            monitor_index,
                            duration_secs,
                        }))
                        .await;
                    IpcResponse::FullState {
                        state: Box::new(self.build_full_state()),
                    }
                }
                IpcCommand::ReportClipStatus {
                    progress,
                    last_path,
                    last_error,
                } => {
                    if let Ok(mut g) = self.clip_state.lock() {
                        g.0 = progress;
                        if last_path.is_some() {
                            g.1 = last_path;
                        }
                        if last_error.is_some() {
                            g.2 = last_error;
                        }
                    }
                    IpcResponse::Ack
                }
                IpcCommand::ExportPreset { preset_id, path } => {
                    if shared_protocol::preset_io::is_unc_path(&path) {
                        return IpcResponse::Error {
                            message: tr(self.current_locale(), TextKey::ErrUncPathNotAllowed)
                                .to_string(),
                        };
                    }
                    if !path.to_ascii_lowercase().ends_with(".substrata.json") {
                        return IpcResponse::Error {
                            message: tr(self.current_locale(), TextKey::ErrPresetPathInvalid)
                                .to_string(),
                        };
                    }
                    let preset_opt = {
                        let guard = self.state.lock().expect("state lock");
                        guard
                            .config
                            .presets
                            .iter()
                            .find(|p| p.id == preset_id)
                            .cloned()
                    };
                    let Some(preset) = preset_opt else {
                        return IpcResponse::Error {
                            message: tr_format(
                                self.current_locale(),
                                TextKey::ErrPresetNotFound,
                                &[("id", &preset_id)],
                            ),
                        };
                    };
                    let json = shared_protocol::preset_io::export_preset_json(&preset);
                    if let Err(err) = std::fs::write(&path, json) {
                        let err_s = err.to_string();
                        return IpcResponse::Error {
                            message: tr_format(
                                self.current_locale(),
                                TextKey::ErrPresetExportFailed,
                                &[("err", &err_s)],
                            ),
                        };
                    }
                    IpcResponse::Ack
                }
                IpcCommand::ImportPreset { path } => {
                    if shared_protocol::preset_io::is_unc_path(&path) {
                        return IpcResponse::Error {
                            message: tr(self.current_locale(), TextKey::ErrUncPathNotAllowed)
                                .to_string(),
                        };
                    }
                    if !path.to_ascii_lowercase().ends_with(".substrata.json") {
                        return IpcResponse::Error {
                            message: tr(self.current_locale(), TextKey::ErrPresetPathInvalid)
                                .to_string(),
                        };
                    }
                    let content = match std::fs::read_to_string(&path) {
                        Ok(c) => c,
                        Err(err) => {
                            let err_s = err.to_string();
                            return IpcResponse::Error {
                                message: tr_format(
                                    self.current_locale(),
                                    TextKey::ErrPresetImportFailed,
                                    &[("err", &err_s)],
                                ),
                            };
                        }
                    };
                    let mut preset = match shared_protocol::preset_io::import_preset_json(&content) {
                        Ok(p) => p,
                        Err(err) => {
                            let err_s = err.to_string();
                            return IpcResponse::Error {
                                message: tr_format(
                                    self.current_locale(),
                                    TextKey::ErrPresetImportFailed,
                                    &[("err", &err_s)],
                                ),
                            };
                        }
                    };
                    {
                        let mut guard = self.state.lock().expect("state lock");
                        let base_id = if preset.id.trim().is_empty() {
                            "imported-preset".to_string()
                        } else {
                            preset.id.clone()
                        };
                        let mut unique_id = base_id.clone();
                        let mut n = 2usize;
                        while guard.config.presets.iter().any(|p| p.id == unique_id) {
                            unique_id = format!("{base_id}-{n}");
                            n += 1;
                        }
                        preset.id = unique_id;
                        guard.config.presets.push(preset);
                    }
                    self.config_saver.schedule();
                    IpcResponse::FullState {
                        state: Box::new(self.build_full_state()),
                    }
                }
                IpcCommand::SetAutomationRules { rules } => {
                    {
                        let mut guard = self.state.lock().expect("state lock");
                        guard.config.automation_rules =
                            rules.into_iter().map(|r| r.sanitized()).collect();
                    }
                    self.config_saver.schedule();
                    IpcResponse::FullState {
                        state: Box::new(self.build_full_state()),
                    }
                }
                IpcCommand::Shutdown => {
                    let _ = self
                        .ipc_tx
                        .send(RendererRequest::fire_and_forget(IpcCommand::Shutdown))
                        .await;
                    let _ = self.shutdown_tx.send(());
                    IpcResponse::Ack
                }
            }
        })
    }
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "core_daemon=info,audio_engine=info".into()),
        )
        .init();

    #[cfg(windows)]
    let Some(_instance_guard) = SingleInstanceGuard::acquire() else {
        info!("Another core-daemon instance is already running; focusing Control Center");
        let _ = open_or_focus_control_center();
        return Ok(());
    };

    let cli = Cli::parse();
    let app_paths = resolve_default_app_paths(cli.config.as_deref());
    info!(
        config = %app_paths.config_path.display(),
        snapshots = %app_paths.snapshots_dir.display(),
        shaders = %app_paths.shaders_dir.display(),
        portable = app_paths.is_portable,
        "Resolved Substrata storage paths"
    );
    if let Err(err) = ensure_example_custom_shaders(&app_paths.shaders_dir) {
        warn!(
            path = %app_paths.shaders_dir.display(),
            "Failed to seed starter custom shaders: {err}"
        );
    }
    let mut config = SubstrataConfig::load_or_create(&app_paths.config_path)?;
    if !app_paths.is_portable
        && (config.snapshots_dir.trim().is_empty() || config.snapshots_dir.trim() == "snapshots")
    {
        config.snapshots_dir = app_paths.snapshots_dir.display().to_string();
    }
    if cli.windowed {
        config.render_mode = RenderMode::WindowedPreview;
    }

    let state = Arc::new(Mutex::new(DaemonState::new_with_shaders_dir(
        config.clone(),
        app_paths.shaders_dir.clone(),
    )));
    let shm = Arc::new(WindowsSharedMemory::create_or_open(DEFAULT_SHM_NAME)?);
    let (ipc_tx, ipc_rx) = mpsc::channel::<RendererRequest>(64);
    let (sync_req_tx, mut sync_req_rx) = mpsc::unbounded_channel::<()>();
    let (shutdown_tx, _) = broadcast::channel::<()>(4);
    let renderer_connected = Arc::new(AtomicBool::new(false));
    let locale_atomic = Arc::new(AtomicU8::new(config.locale.as_u8()));

    let smtc_holder: Arc<Mutex<Option<Arc<SmtcService>>>> = Arc::new(Mutex::new(None));

    let initial_preset = config.active_preset_or_first().clone();
    let mood_callback: audio_engine::adapters::wasapi_loopback::MoodUpdateCallback = {
        let state_ref = Arc::clone(&state);
        let ipc_ref = ipc_tx.clone();
        let smtc_ref = Arc::clone(&smtc_holder);
        Arc::new(move |mood_info| {
            let np = smtc_ref
                .lock()
                .ok()
                .and_then(|g| g.as_ref().map(|s| s.snapshot()))
                .unwrap_or_default();
            let (palette, resolved_mood, fallback_pal) = {
                let guard = state_ref.lock().expect("state lock");
                let (pal, mood) = resolve_effective_palette(&guard.config, &np, &mood_info);
                (pal, mood, guard.active_shader_params.palette)
            };
            if ipc_ref
                .try_send(RendererRequest::fire_and_forget(
                    IpcCommand::SetPaletteOverride { palette },
                ))
                .is_err()
            {
                warn!("IPC queue full; dropped mood palette override update");
            }
            let _ = ipc_ref.try_send(RendererRequest::fire_and_forget(
                IpcCommand::SetHudMoodInfo {
                    state: resolved_mood.state,
                    mood_index: resolved_mood.mood_index,
                    confidence: resolved_mood.confidence,
                    palette: palette
                        .or(resolved_mood.latched_palette)
                        .unwrap_or(fallback_pal),
                },
            ));
        })
    };

    let audio = Arc::new(AudioEngine::start(
        !cli.no_audio,
        &initial_preset,
        config.master_volume,
        config.master_muted,
        config.audio_reactivity_source,
        config.ducking_mode,
        config.ducking_depth,
        config.audio_sensitivity,
        config.audio_auto_gain,
        config.audio_mood_palette,
        config.audio_mood_config.clone(),
        config.atmosphere_cycle.clone(),
        mood_callback,
        shm,
    )?);

    let smtc = {
        let state_ref = Arc::clone(&state);
        let audio_ref = Arc::clone(&audio);
        let ipc_ref = ipc_tx.clone();
        let last_track_key = Arc::new(Mutex::new(String::new()));
        Arc::new(SmtcService::start(move |snap| {
            let info = &snap.info;
            let is_playing = info.status == MediaPlaybackStatus::Playing;
            audio_ref.set_smtc_playing(is_playing);

            if info.available {
                let track_key = format!("{}|{}", info.artist, info.title);
                if !track_key.is_empty() && track_key != "|" {
                    if let Ok(mut prev) = last_track_key.lock() {
                        if !prev.is_empty() && *prev != track_key {
                            audio_ref.notify_track_changed();
                        }
                        *prev = track_key;
                    }
                }
            }

            let _ = ipc_ref.try_send(RendererRequest::fire_and_forget(
                IpcCommand::SetHudNowPlaying {
                    available: info.available,
                    title: info.title.clone(),
                    artist: info.artist.clone(),
                    status: info.status,
                    accent_color: info.extracted_palette.map(|p| p[1]),
                    thumbnail_rgba_b64: snap.thumbnail_rgba_b64,
                    system_volume: snap.system_volume,
                },
            ));

            let raw_mood = audio_ref.audio_mood_snapshot();
            let (palette, resolved_mood, fallback_pal, should_push) = {
                let guard = state_ref.lock().expect("state lock");
                let push = guard.config.music_palette_sync || guard.config.audio_mood_palette;
                let (pal, mood) = resolve_effective_palette(&guard.config, info, &raw_mood);
                (pal, mood, guard.active_shader_params.palette, push)
            };
            if should_push {
                let _ = ipc_ref.try_send(RendererRequest::fire_and_forget(
                    IpcCommand::SetPaletteOverride { palette },
                ));
            }
            let _ = ipc_ref.try_send(RendererRequest::fire_and_forget(
                IpcCommand::SetHudMoodInfo {
                    state: resolved_mood.state,
                    mood_index: resolved_mood.mood_index,
                    confidence: resolved_mood.confidence,
                    palette: palette
                        .or(resolved_mood.latched_palette)
                        .unwrap_or(fallback_pal),
                },
            ));
        }))
    };
    if let Ok(mut g) = smtc_holder.lock() {
        *g = Some(Arc::clone(&smtc));
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;

    let config_saver =
        ConfigSaver::spawn(rt.handle(), Arc::clone(&state), app_paths.config_path.clone());

    let pipe_shutdown_rx = shutdown_tx.subscribe();
    let pipe_name = DEFAULT_PIPE_NAME.to_string();
    let pipe_connected = Arc::clone(&renderer_connected);
    let pipe_locale = Arc::clone(&locale_atomic);
    rt.spawn(async move {
        run_pipe_server(
            pipe_name,
            ipc_rx,
            sync_req_tx,
            pipe_connected,
            pipe_locale,
            pipe_shutdown_rx,
        )
        .await;
    });

    let supervisor = Arc::new(RendererProcessManager::new(
        app_paths.config_path.clone(),
        app_paths.shaders_dir.clone(),
        DEFAULT_PIPE_NAME.to_string(),
        DEFAULT_SHM_NAME.to_string(),
        config.target_fps,
        cli.preview_monitors,
        ipc_tx.clone(),
    )?);

    supervisor.spawn(config.render_mode)?;

    let mut tray = {
        let guard = state.lock().expect("state lock");
        let init_pg = shared_protocol::ipc::PerformanceGuardStatus {
            state: if guard.config.performance_guard.enabled {
                shared_protocol::ipc::PerformanceGuardState::Active
            } else {
                shared_protocol::ipc::PerformanceGuardState::Disabled
            },
            ..Default::default()
        };
        TrayController::build(
            guard.config.locale,
            &guard.config.presets,
            &guard.config.active_preset,
            &guard.active_shader,
            guard.config.monitor_mode,
            guard.config.canvas_interaction.brush_mode,
            guard.config.music_palette_sync,
            guard.config.master_muted,
            guard.config.render_mode,
            &init_pg,
        )?
    };

    let tray_sync = tray.sync_handle();
    let perf_guard = {
        let audio_ref = Arc::clone(&audio);
        let ipc_ref = ipc_tx.clone();
        Arc::new(PerformanceGuardService::start(
            config.performance_guard.clone(),
            Arc::new(move |decision| {
                audio_ref.set_performance_guard_pause(decision.pause_audio);
                let _ = ipc_ref.try_send(RendererRequest::fire_and_forget(
                    IpcCommand::SetRenderPerformanceState {
                        paused_all: decision.paused_all,
                        paused_monitors: decision.paused_monitors,
                        throttle_fps: decision.throttle_fps,
                    },
                ));
                tray_sync.request_sync();
            }),
        ))
    };
    perf_guard.set_pause_occluded(config.post_fx.pause_occluded_monitors);

    let sys_events = SystemEventsWindow::create(Arc::clone(&perf_guard))?;

    // Whenever a renderer connects, push the active preset, monitor mode, video scenes, FPS, HUD, guard state, and palette override.
    {
        let state_ref = Arc::clone(&state);
        let smtc_ref = Arc::clone(&smtc);
        let audio_ref = Arc::clone(&audio);
        let pg_ref = Arc::clone(&perf_guard);
        let ipc_tx_sync = ipc_tx.clone();
        let mut sync_shutdown = shutdown_tx.subscribe();
        rt.spawn(async move {
            loop {
                tokio::select! {
                    Some(()) = sync_req_rx.recv() => {
                        let hud_snap = smtc_ref.hud_snapshot();
                        let np = hud_snap.info;
                        let raw_mood = audio_ref.audio_mood_snapshot();
                        let pg_dec = pg_ref.current_decision();
                        let cmds = {
                            let guard = state_ref.lock().expect("state lock");
                            let (pal, mood_info) =
                                resolve_effective_palette(&guard.config, &np, &raw_mood);
                            guard.initial_sync_commands(
                                pal,
                                &mood_info,
                                &np,
                                hud_snap.thumbnail_rgba_b64,
                                hud_snap.system_volume,
                                pg_dec.paused_all,
                                pg_dec.paused_monitors,
                                pg_dec.throttle_fps,
                            )
                        };
                        for cmd in cmds {
                            if ipc_tx_sync.send(RendererRequest::fire_and_forget(cmd)).await.is_err() {
                                break;
                            }
                        }
                    }
                    _ = sync_shutdown.recv() => break,
                }
            }
        });
    }

    let clip_state = Arc::new(Mutex::new((None, None, None)));
    {
        let state_ref = Arc::clone(&state);
        let smtc_ref = Arc::clone(&smtc);
        let ipc_tx_auto = ipc_tx.clone();
        let mut auto_shutdown = shutdown_tx.subscribe();
        rt.spawn(async move {
            let mut runner = crate::adapters::automation_runner::AutomationTickState::new();
            let mut interval = tokio::time::interval(Duration::from_secs(1));
            loop {
                tokio::select! {
                    _ = interval.tick() => {
                        let playback = smtc_ref.snapshot().status;
                        let ctx = crate::adapters::automation_runner::build_context(playback);
                        let (rules, base_fps, base_fx, base_hud) = {
                            let guard = state_ref.lock().expect("state lock");
                            (
                                guard.config.automation_rules.clone(),
                                guard.config.target_fps,
                                guard.config.post_fx.clone(),
                                guard.config.hud.clone(),
                            )
                        };
                        if let Some(resolved) = runner.tick(&rules, &ctx) {
                            if let Some(preset_id) = resolved.switch_preset {
                                let cmds = {
                                    let mut guard = state_ref.lock().expect("state lock");
                                    if guard.config.active_preset != preset_id {
                                        guard
                                            .switch_preset(&preset_id)
                                            .map(|(_, c)| c)
                                            .unwrap_or_default()
                                    } else {
                                        Vec::new()
                                    }
                                };
                                for cmd in cmds {
                                    let _ = ipc_tx_auto.send(RendererRequest::fire_and_forget(cmd)).await;
                                }
                            }
                            let eff_fps = resolved.target_fps.unwrap_or(base_fps).clamp(15, 240);
                            let _ = ipc_tx_auto
                                .send(RendererRequest::fire_and_forget(IpcCommand::SetTargetFps {
                                    fps: eff_fps,
                                }))
                                .await;
                            let mut fx = base_fx;
                            if let Some(intensity) = resolved.post_fx_intensity {
                                let k = intensity.clamp(0.0, 1.0);
                                fx.bloom_strength *= k;
                                fx.chromatic_aberration *= k;
                                fx.vignette *= k;
                                fx.film_grain *= k;
                            }
                            let _ = ipc_tx_auto
                                .send(RendererRequest::fire_and_forget(IpcCommand::SetPostFx {
                                    config: fx,
                                }))
                                .await;
                            if let Some(hud_vis) = resolved.hud_visible {
                                let mut hud = base_hud;
                                hud.clock.enabled = hud_vis;
                                hud.now_playing.enabled = hud_vis;
                                hud.mini_spectrum.enabled = hud_vis;
                                hud.system_monitor.enabled = hud_vis;
                                hud.scene_badge.enabled = hud_vis;
                                hud.brush_controls.enabled = hud_vis;
                                hud.mood_wave.enabled = hud_vis;
                                let _ = ipc_tx_auto
                                    .send(RendererRequest::fire_and_forget(IpcCommand::SetHudConfig {
                                        config: hud,
                                    }))
                                    .await;
                            }
                        }
                    }
                    _ = auto_shutdown.recv() => break,
                }
            }
        });
    }

    let control_handler: Arc<dyn ControlCommandHandler> = Arc::new(DaemonControlHandler {
        state: Arc::clone(&state),
        audio: Arc::clone(&audio),
        smtc: Arc::clone(&smtc),
        perf_guard: Arc::clone(&perf_guard),
        supervisor: Arc::clone(&supervisor),
        ipc_tx: ipc_tx.clone(),
        renderer_connected: Arc::clone(&renderer_connected),
        locale_atomic: Arc::clone(&locale_atomic),
        tray_sync: tray.sync_handle(),
        config_saver: config_saver.clone(),
        audio_enabled: !cli.no_audio,
        preview_monitors: cli.preview_monitors,
        clip_state,
        shutdown_tx: shutdown_tx.clone(),
    });
    let control_shutdown_rx = shutdown_tx.subscribe();
    rt.spawn(async move {
        run_control_pipe_server(
            CONTROL_PIPE_NAME.to_string(),
            control_handler,
            control_shutdown_rx,
        )
        .await;
    });

    info!(
        "Substrata core-daemon is running (system tray + control pipe {} active)",
        CONTROL_PIPE_NAME
    );

    tray.run_event_loop(
        |action, tray_ref| {
            let mut guard = state.lock().expect("state lock");
            match action {
                TrayAction::OpenControlCenter => {
                    drop(guard);
                    if let Err(err) = open_or_focus_control_center() {
                        warn!("Failed to open Control Center: {err:#}");
                    }
                    return true;
                }
                TrayAction::SelectPreset(preset_id) => {
                    if let Some((preset, cmds)) = guard.switch_preset(&preset_id) {
                        audio.apply_preset(&preset);
                        for cmd in cmds {
                            let _ = ipc_tx.try_send(RendererRequest::fire_and_forget(cmd));
                        }
                        let _ = ipc_tx.try_send(RendererRequest::fire_and_forget(
                            guard.hud_scene_info_command(),
                        ));
                        config_saver.schedule();
                    }
                }
                TrayAction::SelectShader(shader) => {
                    let cmd = guard.switch_shader(shader);
                    let _ = ipc_tx.try_send(RendererRequest::fire_and_forget(cmd));
                }
                TrayAction::SelectMonitorMode(mode) => {
                    let cmd = guard.switch_monitor_mode(mode);
                    let _ = ipc_tx.try_send(RendererRequest::fire_and_forget(cmd));
                    config_saver.schedule();
                }
                TrayAction::SelectBrushMode(mode) => {
                    let mut cfg = guard.config.canvas_interaction.clone();
                    cfg.brush_mode = mode;
                    let saved = guard.set_canvas_interaction(cfg);
                    config_saver.schedule();
                    let _ = ipc_tx.try_send(RendererRequest::fire_and_forget(
                        IpcCommand::SetCanvasInteraction { config: saved },
                    ));
                }
                TrayAction::ToggleCanvasBrush => {
                    let saved = guard.toggle_canvas_brush();
                    config_saver.schedule();
                    let _ = ipc_tx.try_send(RendererRequest::fire_and_forget(
                        IpcCommand::SetCanvasInteraction { config: saved },
                    ));
                }
                TrayAction::ClearCanvas => {
                    let _ = ipc_tx.try_send(RendererRequest::fire_and_forget(
                        IpcCommand::ClearCanvas,
                    ));
                }
                TrayAction::MediaPlayPause => {
                    let _ = smtc.send_action(SmtcAction::PlayPause);
                }
                TrayAction::MediaNext => {
                    let _ = smtc.send_action(SmtcAction::Next);
                }
                TrayAction::MediaPrevious => {
                    let _ = smtc.send_action(SmtcAction::Previous);
                }
                TrayAction::ToggleMusicPaletteSync => {
                    let next = !guard.config.music_palette_sync;
                    guard.set_music_palette_sync(next);
                    config_saver.schedule();
                    let np = smtc.snapshot();
                    let raw_mood = audio.audio_mood_snapshot();
                    let palette = resolve_effective_palette(&guard.config, &np, &raw_mood).0;
                    let _ = ipc_tx.try_send(RendererRequest::fire_and_forget(
                        IpcCommand::SetPaletteOverride { palette },
                    ));
                }
                TrayAction::SelectLocale(locale) => {
                    guard.set_locale(locale);
                    locale_atomic.store(locale.as_u8(), Ordering::Release);
                    config_saver.schedule();
                    let _ = ipc_tx.try_send(RendererRequest::fire_and_forget(
                        IpcCommand::SetLocale { locale },
                    ));
                }
                TrayAction::ToggleMute => {
                    let (muted, cmd) = guard.toggle_master_mute();
                    audio.set_master_mute(muted);
                    let _ = ipc_tx.try_send(RendererRequest::fire_and_forget(cmd));
                    config_saver.schedule();
                }
                TrayAction::TakeSnapshot => {
                    let dir = guard.config.snapshots_dir.clone();
                    let _ = ipc_tx.try_send(RendererRequest::fire_and_forget(
                        IpcCommand::TakeSnapshot {
                            output_dir: Some(dir),
                        },
                    ));
                }
                TrayAction::ToggleRenderMode => {
                    let next_mode = guard.toggle_render_mode();
                    drop(guard);
                    config_saver.flush_blocking();
                    if let Err(err) = supervisor.restart(next_mode) {
                        error!("Failed to restart renderer in {next_mode:?}: {err:#}");
                    }
                    let pg_status = perf_guard.status();
                    let guard = state.lock().expect("state lock");
                    tray_ref.sync_state(
                        guard.config.locale,
                        &guard.config.presets,
                        &guard.config.active_preset,
                        &guard.active_shader,
                        guard.config.monitor_mode,
                        guard.config.canvas_interaction.brush_mode,
                        guard.config.music_palette_sync,
                        guard.config.master_muted,
                        guard.config.render_mode,
                        &pg_status,
                    );
                    return true;
                }
                TrayAction::Quit => {
                    info!("Quit selected from system tray; shutting down");
                    let _ = ipc_tx.try_send(RendererRequest::fire_and_forget(IpcCommand::Shutdown));
                    let _ = shutdown_tx.send(());
                    return false;
                }
            }

            let pg_status = perf_guard.status();
            tray_ref.sync_state(
                guard.config.locale,
                &guard.config.presets,
                &guard.config.active_preset,
                &guard.active_shader,
                guard.config.monitor_mode,
                guard.config.canvas_interaction.brush_mode,
                guard.config.music_palette_sync,
                guard.config.master_muted,
                guard.config.render_mode,
                &pg_status,
            );
            true
        },
        |tray_ref| {
            let pg_status = perf_guard.status();
            let guard = state.lock().expect("state lock");
            tray_ref.sync_state(
                guard.config.locale,
                &guard.config.presets,
                &guard.config.active_preset,
                &guard.active_shader,
                guard.config.monitor_mode,
                guard.config.canvas_interaction.brush_mode,
                guard.config.music_palette_sync,
                guard.config.master_muted,
                guard.config.render_mode,
                &pg_status,
            );
        },
    );

    config_saver.flush_blocking();
    let _ = shutdown_tx.send(());
    drop(sys_events);
    drop(perf_guard);
    supervisor.stop();
    drop(audio);
    rt.shutdown_timeout(Duration::from_secs(1));

    Ok(())
}
