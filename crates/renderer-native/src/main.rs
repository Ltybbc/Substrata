#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! `renderer-native` binary: Win32 multi-monitor WorkerW / windowed GPU shader renderer.

mod adapters;
mod domain;
mod ports;

use crate::adapters::shader_watcher::ShaderWatcher;
use crate::adapters::wgpu_renderer::WgpuRenderer;
use crate::adapters::win32_display::{
    build_preview_monitors, enable_per_monitor_dpi_v2, poll_pointer_input, Win32CursorProvider,
    Win32DisplayProvider,
};
use crate::adapters::win32_overlay::{
    drain_mouse_events_into, set_overlay_cursor, DesktopCaptureOverlay, OverlayCursor,
    OverlayMouseEvent,
};
use crate::adapters::win32_window::{pump_messages, Win32RenderWindow, Win32SystemEventWindow};
use crate::adapters::win32_workerw::locate_desktop_workerw;
use crate::domain::hud::{
    hit_test_draggable_widget, hit_test_hud, is_over_now_playing_volume, pixel_pos_to_percent,
    resolve_hud_overlaps, volume_from_screen_x, widget_base_size, HudHitAction, HudHitResult,
    HudHoverTarget, HudWidgetId,
};
use shared_protocol::hud_layout::widget_config_mut;
use crate::domain::scene::SceneState;
use crate::ports::{CursorProvider, DisplayTopologyProvider};
use base64::Engine;
use clap::Parser;
use shared_protocol::adapters::win32_shm::WindowsSharedMemory;
use shared_protocol::config::{
    resolve_default_app_paths, CanvasBrushMode, RenderMode, SubstrataConfig,
};
use shared_protocol::custom_shader::ensure_example_custom_shaders;
use shared_protocol::i18n::{tr_format, TextKey};
use shared_protocol::ipc::{
    read_frame, write_frame, IpcCommand, IpcResponse, CONTROL_PIPE_NAME, DEFAULT_PIPE_NAME,
};
use shared_protocol::ports::SharedMemoryRegion;
use shared_protocol::shm::DEFAULT_SHM_NAME;
use shared_protocol::topology::cursor_to_normalized;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tokio::net::windows::named_pipe::ClientOptions;
use tracing::{error, info, warn};

#[derive(Debug, Parser)]
#[command(name = "renderer-native", about = "Substrata DX12 multi-monitor wallpaper renderer")]
struct Cli {
    /// Render into standard desktop preview windows instead of attaching to WorkerW.
    #[arg(long)]
    windowed: bool,

    /// Optional number of preview windows when `--windowed` is used (e.g. 2 to simulate dual-monitor).
    #[arg(long, default_value_t = 0)]
    preview_monitors: usize,

    /// Windows Named Pipe endpoint for IPC commands.
    #[arg(long, default_value = DEFAULT_PIPE_NAME)]
    pipe: String,

    /// Windows Shared Memory name for real-time audio/cursor telemetry.
    #[arg(long, default_value = DEFAULT_SHM_NAME)]
    shm: String,

    /// Target frame rate cap.
    #[arg(long)]
    fps: Option<u32>,

    /// Path to substrata.toml configuration file.
    #[arg(long, default_value = "substrata.toml")]
    config: PathBuf,

    /// Directory containing user-supplied custom `.wgsl` / `.glsl` shaders.
    #[arg(long)]
    shaders_dir: Option<PathBuf>,
}

enum RendererEvent {
    Command(IpcCommand, Option<tokio::sync::oneshot::Sender<IpcResponse>>),
    PipeDisconnected,
}

struct DesktopWidgetDrag {
    widget: HudWidgetId,
    monitor_index: usize,
    grab_offset_x: f32,
    grab_offset_y: f32,
    start_screen: (i32, i32),
    moved: bool,
    pending_click: Option<HudHitResult>,
}

struct HighResFramePacer {
    #[cfg(windows)]
    timer: Option<windows::Win32::Foundation::HANDLE>,
}

impl HighResFramePacer {
    fn new() -> Self {
        #[cfg(windows)]
        {
            use windows::Win32::System::Threading::{
                CreateWaitableTimerExW, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
            };
            const TIMER_ALL_ACCESS: u32 = 0x001F_0003;
            let handle = unsafe {
                CreateWaitableTimerExW(
                    None,
                    None,
                    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                    TIMER_ALL_ACCESS,
                )
            }
            .ok();
            Self { timer: handle }
        }
        #[cfg(not(windows))]
        {
            Self {}
        }
    }

    fn sleep_for(&self, dur: Duration) {
        if dur.is_zero() {
            return;
        }
        #[cfg(windows)]
        if let Some(timer) = self.timer {
            use windows::Win32::System::Threading::{
                SetWaitableTimer, WaitForSingleObject, INFINITE,
            };
            let due_100ns = -((dur.as_nanos() / 100) as i64).max(1);
            let ok = unsafe { SetWaitableTimer(timer, &due_100ns, 0, None, None, false) }.is_ok();
            if ok {
                unsafe {
                    let _ = WaitForSingleObject(timer, INFINITE);
                }
                return;
            }
        }
        std::thread::sleep(dur);
    }
}

#[cfg(windows)]
impl Drop for HighResFramePacer {
    fn drop(&mut self) {
        if let Some(timer) = self.timer.take() {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(timer);
            }
        }
    }
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "renderer_native=info,wgpu=warn".into()),
        )
        .init();

    enable_per_monitor_dpi_v2();
    let cli = Cli::parse();

    let mut config = SubstrataConfig::load_or_create(&cli.config)?;
    let target_fps = cli.fps.unwrap_or(config.target_fps).clamp(15, 240);
    let render_mode = if cli.windowed {
        RenderMode::WindowedPreview
    } else {
        RenderMode::DesktopWallpaper
    };

    let display_provider = Win32DisplayProvider;
    let raw_monitors = display_provider.enumerate_monitors()?;
    let monitors = match render_mode {
        RenderMode::WindowedPreview => {
            let count = if cli.preview_monitors > 0 {
                cli.preview_monitors
            } else {
                raw_monitors.len().max(1)
            };
            build_preview_monitors(&raw_monitors, count)
        }
        RenderMode::DesktopWallpaper => raw_monitors,
    };

    let mut workerw_host = if render_mode == RenderMode::DesktopWallpaper {
        match locate_desktop_workerw() {
            Ok(host) => {
                info!(strategy = ?host.strategy, "Desktop WorkerW host ready");
                Some(host)
            }
            Err(err) => {
                warn!("Could not locate desktop WorkerW ({err:#}); falling back to windowed preview");
                None
            }
        }
    } else {
        None
    };

    let mut effective_mode = if workerw_host.is_some() {
        RenderMode::DesktopWallpaper
    } else {
        RenderMode::WindowedPreview
    };

    let sys_events = Win32SystemEventWindow::create()?;

    let mut overlay = if let Some(ref host) = workerw_host {
        match DesktopCaptureOverlay::create(&monitors, host.defview_host_hwnd) {
            Ok(ov) => Some(ov),
            Err(err) => {
                warn!("Could not create desktop click-capture overlay ({err:#}); continuing without click blocking");
                None
            }
        }
    } else {
        None
    };

    let mut windows = Vec::with_capacity(monitors.len());
    for mon in &monitors {
        windows.push(Win32RenderWindow::create(
            mon.clone(),
            effective_mode,
            workerw_host.as_ref(),
        )?);
    }

    let shaders_dir = cli
        .shaders_dir
        .clone()
        .unwrap_or_else(|| resolve_default_app_paths(Some(&cli.config)).shaders_dir);
    if let Err(err) = ensure_example_custom_shaders(&shaders_dir) {
        warn!(path = %shaders_dir.display(), "Failed to prepare custom shaders directory: {err}");
    }

    let mut scene = SceneState::from_config(&config, monitors);
    let mut renderer = WgpuRenderer::new(windows, shaders_dir.clone())?;
    let shader_watcher = ShaderWatcher::start(&shaders_dir);
    let shm = WindowsSharedMemory::create_or_open(&cli.shm)?;
    let cursor_provider = Win32CursorProvider;

    let (evt_tx, evt_rx) = mpsc::channel::<RendererEvent>();
    let pipe_name = cli.pipe.clone();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio client runtime");
        rt.block_on(ipc_client_loop(pipe_name, evt_tx));
    });

    let (control_tx, control_rx) = mpsc::channel::<IpcCommand>();
    let control_pipe_name = CONTROL_PIPE_NAME.to_string();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio control sender runtime");
        rt.block_on(control_pipe_sender_loop(control_pipe_name, control_rx));
    });

    // Report initial custom shader compile diagnostics once connected.
    let _ = control_tx.send(IpcCommand::ReportCustomShaderDiagnostics {
        diagnostics: renderer.custom_shader_diagnostics(),
    });

    info!(
        ?effective_mode,
        target_fps,
        monitor_count = scene.monitors.len(),
        "renderer-native main loop started"
    );

    let mut base_target_fps = cli.fps.unwrap_or(config.target_fps).clamp(15, 240);
    let mut frame_budget = Duration::from_secs_f64(1.0 / base_target_fps as f64);
    let start_time = Instant::now();
    let mut prev_frame_instant = Instant::now();
    let mut last_cycle_check = Instant::now();
    let mut last_clip_report = Instant::now();
    let mut dragging_volume: Option<usize> = None;
    let mut dragging_widget: Option<DesktopWidgetDrag> = None;
    let mut last_vol_emit = Instant::now() - Duration::from_secs(1);
    let mut last_drag_emit = Instant::now() - Duration::from_secs(1);
    let mut pending_reconfig_at: Option<Instant> = None;
    let mut pending_explorer_reattach = false;
    let mut device_lost_exit = false;
    let mut running = true;
    let frame_pacer = HighResFramePacer::new();
    let mut eco_idle = shared_protocol::config::EcoIdleState::new();
    let mut prev_eco_cursor: Option<(i32, i32)> = None;
    let mut mouse_events_scratch: Vec<OverlayMouseEvent> = Vec::with_capacity(32);

    while running {
        let frame_start = Instant::now();
        let dt_sec = frame_start
            .duration_since(prev_frame_instant)
            .as_secs_f32()
            .clamp(0.0, 0.25);
        prev_frame_instant = frame_start;

        if pump_messages() {
            info!("Preview window closed by user; exiting renderer");
            break;
        }

        let (display_or_dpi_changed, explorer_restarted) = sys_events.take_topology_events();
        if explorer_restarted {
            info!("Explorer TaskbarCreated received; scheduling WorkerW re-attachment");
            pending_explorer_reattach = true;
            pending_reconfig_at = Some(Instant::now() + Duration::from_millis(500));
        } else if display_or_dpi_changed {
            info!("Display or DPI change received; scheduling surface reconfiguration");
            if !pending_explorer_reattach {
                pending_reconfig_at = Some(Instant::now() + Duration::from_millis(250));
            }
        }

        while let Ok(evt) = evt_rx.try_recv() {
            match evt {
                RendererEvent::Command(cmd, reply_tx) => {
                    let resp = handle_command(
                        cmd,
                        &cli.config,
                        &mut config,
                        &mut scene,
                        &mut renderer,
                        &cursor_provider,
                        &shm,
                        &control_tx,
                        start_time.elapsed().as_secs_f32(),
                        &mut base_target_fps,
                        &mut frame_budget,
                        &mut running,
                    );
                    if let Some(tx) = reply_tx {
                        let _ = tx.send(resp);
                    }
                }
                RendererEvent::PipeDisconnected => {
                    // Stay alive briefly or exit cleanly if daemon vanished.
                    info!("IPC pipe closed by daemon; shutting down renderer");
                    running = false;
                }
            }
        }

        // Drain hot-reload events from the custom shaders folder (~120 ms debounced).
        let mut shaders_changed = false;
        while let Some(evt) = shader_watcher.try_recv() {
            if renderer.handle_shader_watch_event(evt) {
                shaders_changed = true;
            }
        }
        if shaders_changed {
            let _ = control_tx.send(IpcCommand::ReportCustomShaderDiagnostics {
                diagnostics: renderer.custom_shader_diagnostics(),
            });
        }

        if !running {
            break;
        }

        if scene.perf_paused_all || sys_events.is_system_paused() {
            renderer.set_all_videos_paused(true);
            std::thread::sleep(Duration::from_millis(120));
            continue;
        }

        if let Some(reconfig_at) = pending_reconfig_at {
            if Instant::now() >= reconfig_at {
                let raw_monitors = match display_provider.enumerate_monitors() {
                    Ok(m) if !m.is_empty() => m,
                    Ok(_) => {
                        warn!("No monitors detected during reconfigure; retrying in 500ms");
                        pending_reconfig_at = Some(Instant::now() + Duration::from_millis(500));
                        std::thread::sleep(Duration::from_millis(80));
                        continue;
                    }
                    Err(err) => {
                        warn!("enumerate_monitors failed during reconfigure ({err:#}); retrying in 500ms");
                        pending_reconfig_at = Some(Instant::now() + Duration::from_millis(500));
                        std::thread::sleep(Duration::from_millis(80));
                        continue;
                    }
                };
                let new_monitors = match render_mode {
                    RenderMode::WindowedPreview => {
                        let count = if cli.preview_monitors > 0 {
                            cli.preview_monitors
                        } else {
                            raw_monitors.len().max(1)
                        };
                        build_preview_monitors(&raw_monitors, count)
                    }
                    RenderMode::DesktopWallpaper => raw_monitors,
                };
                let new_workerw = if render_mode == RenderMode::DesktopWallpaper {
                    match locate_desktop_workerw() {
                        Ok(host) => Some(host),
                        Err(err) => {
                            warn!("Could not re-locate WorkerW ({err:#}); retrying in 500ms");
                            pending_reconfig_at = Some(Instant::now() + Duration::from_millis(500));
                            std::thread::sleep(Duration::from_millis(80));
                            continue;
                        }
                    }
                } else {
                    None
                };
                let new_effective_mode = if new_workerw.is_some() {
                    RenderMode::DesktopWallpaper
                } else {
                    RenderMode::WindowedPreview
                };

                drop(overlay.take());
                let reconfig_res = renderer.reconfigure_monitors(|| {
                    let mut new_windows = Vec::with_capacity(new_monitors.len());
                    for mon in &new_monitors {
                        new_windows.push(Win32RenderWindow::create(
                            mon.clone(),
                            new_effective_mode,
                            new_workerw.as_ref(),
                        )?);
                    }
                    Ok(new_windows)
                });
                match reconfig_res {
                    Ok(()) => {
                        workerw_host = new_workerw;
                        effective_mode = new_effective_mode;
                        overlay = if let Some(ref host) = workerw_host {
                            match DesktopCaptureOverlay::create(&new_monitors, host.defview_host_hwnd) {
                                Ok(ov) => Some(ov),
                                Err(err) => {
                                    warn!("Could not recreate desktop click-capture overlay ({err:#})");
                                    None
                                }
                            }
                        } else {
                            None
                        };
                        scene.update_monitors(new_monitors);
                        dragging_volume = None;
                        dragging_widget = None;
                        pending_reconfig_at = None;
                        pending_explorer_reattach = false;
                        info!(
                            ?effective_mode,
                            monitor_count = scene.monitors.len(),
                            "Reconfigured renderer surfaces and desktop host"
                        );
                    }
                    Err(err) => {
                        warn!("Surface reconfigure failed ({err:#}); retrying in 500ms");
                        pending_reconfig_at = Some(Instant::now() + Duration::from_millis(500));
                        std::thread::sleep(Duration::from_millis(80));
                        continue;
                    }
                }
            }
        }

        let brush_active = scene.canvas_interaction.brush_mode != CanvasBrushMode::Off;
        let cursor_now = cursor_provider.cursor_pos().unwrap_or((0, 0));

        let (over_desktop, over_hud_surface) = if let Some(ref mut ov) = overlay {
            ov.sync_capture_state(
                cursor_now,
                &scene.monitors,
                &scene.hud_config,
                brush_active,
                dragging_widget.is_some(),
                renderer.hwnds(),
            )
        } else {
            let over_hud = crate::domain::hud::cursor_over_interactive_hud_surface(
                cursor_now.0,
                cursor_now.1,
                &scene.monitors,
                &scene.hud_config,
            );
            (true, dragging_widget.is_some() || over_hud)
        };

        let hovered_hit = if over_desktop || dragging_volume.is_some() {
            hit_test_hud(cursor_now.0, cursor_now.1, &scene.monitors, &scene.hud_config)
        } else {
            None
        };
        let hovered_target: Option<HudHoverTarget> = if dragging_volume.is_some() {
            Some(HudHoverTarget::NpVolTrack)
        } else {
            hovered_hit.map(|h| h.hover)
        };
        let hover_draggable = over_desktop
            && !scene.hud_config.lock_positions
            && hit_test_draggable_widget(
                cursor_now.0,
                cursor_now.1,
                &scene.monitors,
                &scene.hud_config,
            )
            .is_some();
        let next_cursor = if dragging_widget.is_some() {
            OverlayCursor::Move
        } else if hovered_target.is_some() {
            OverlayCursor::Hand
        } else if hover_draggable {
            OverlayCursor::Move
        } else {
            OverlayCursor::Arrow
        };
        set_overlay_cursor(next_cursor);

        // Handle captured clicks / slider drags / desktop widget dragging / mouse wheel on HUD.
        drain_mouse_events_into(&mut mouse_events_scratch);
        for evt in mouse_events_scratch.drain(..) {
            match evt {
                OverlayMouseEvent::LeftDown(sx, sy) => {
                    let hit = hit_test_hud(sx, sy, &scene.monitors, &scene.hud_config);
                    if let Some(h) = hit {
                        if h.is_volume_slider {
                            dragging_volume = Some(h.monitor_index);
                            dispatch_hud_action(
                                h.action,
                                &mut scene,
                                &mut renderer,
                                &control_tx,
                                &mut last_vol_emit,
                                true,
                            );
                            continue;
                        }
                    }
                    if !scene.hud_config.lock_positions {
                        if let Some((wid, mon_idx, off_x, off_y)) =
                            hit_test_draggable_widget(sx, sy, &scene.monitors, &scene.hud_config)
                        {
                            dragging_widget = Some(DesktopWidgetDrag {
                                widget: wid,
                                monitor_index: mon_idx,
                                grab_offset_x: off_x,
                                grab_offset_y: off_y,
                                start_screen: (sx, sy),
                                moved: false,
                                pending_click: hit,
                            });
                            continue;
                        }
                    }
                    if let Some(h) = hit {
                        dispatch_hud_action(
                            h.action,
                            &mut scene,
                            &mut renderer,
                            &control_tx,
                            &mut last_vol_emit,
                            true,
                        );
                    }
                }
                OverlayMouseEvent::Move(sx, sy) => {
                    if let Some(mon_idx) = dragging_volume {
                        if let Some(mon) = scene.monitors.iter().find(|m| m.index == mon_idx) {
                            let vol =
                                volume_from_screen_x(sx, mon, &scene.hud_config.now_playing);
                            dispatch_hud_action(
                                HudHitAction::SetSystemVolume(vol),
                                &mut scene,
                                &mut renderer,
                                &control_tx,
                                &mut last_vol_emit,
                                false,
                            );
                        }
                    } else if let Some(ref mut drag) = dragging_widget {
                        let dist = ((sx - drag.start_screen.0) as f32)
                            .hypot((sy - drag.start_screen.1) as f32);
                        if !drag.moved && dist >= 5.0 {
                            drag.moved = true;
                        }
                        if drag.moved {
                            if let Some(mon) =
                                scene.monitors.iter().find(|m| m.index == drag.monitor_index)
                            {
                                let (bw, bh) = widget_base_size(drag.widget, &scene.hud_config);
                                let scale = widget_config_mut(&mut scene.hud_config, drag.widget)
                                    .scale
                                    .clamp(0.5, 2.0);
                                let w = bw as f32 * scale;
                                let h = bh as f32 * scale;
                                let local_x = (sx - mon.x) as f32 - drag.grab_offset_x;
                                let local_y = (sy - mon.y) as f32 - drag.grab_offset_y;
                                let (xp, yp) = pixel_pos_to_percent(
                                    mon.width, mon.height, w, h, local_x, local_y,
                                );
                                let slot = widget_config_mut(&mut scene.hud_config, drag.widget);
                                slot.x_percent = (xp * 10.0).round() / 10.0;
                                slot.y_percent = (yp * 10.0).round() / 10.0;
                                if scene.hud_config.prevent_overlap {
                                    resolve_hud_overlaps(
                                        &mut scene.hud_config,
                                        &scene.monitors,
                                        Some(drag.widget),
                                    );
                                }
                                scene.snap_hud_visual_pos(drag.widget);
                                if last_drag_emit.elapsed() >= Duration::from_millis(120) {
                                    last_drag_emit = Instant::now();
                                    let _ = control_tx.send(IpcCommand::SetHudConfig {
                                        config: scene.hud_config.sanitized(),
                                    });
                                }
                            }
                        }
                    }
                }
                OverlayMouseEvent::LeftUp(sx, _sy) => {
                    if let Some(mon_idx) = dragging_volume.take() {
                        if let Some(mon) = scene.monitors.iter().find(|m| m.index == mon_idx) {
                            let vol =
                                volume_from_screen_x(sx, mon, &scene.hud_config.now_playing);
                            dispatch_hud_action(
                                HudHitAction::SetSystemVolume(vol),
                                &mut scene,
                                &mut renderer,
                                &control_tx,
                                &mut last_vol_emit,
                                true,
                            );
                        }
                    } else if let Some(drag) = dragging_widget.take() {
                        if drag.moved {
                            let cfg = scene.hud_config.sanitized();
                            scene.hud_config = cfg.clone();
                            last_drag_emit = Instant::now();
                            let _ = control_tx.send(IpcCommand::SetHudConfig { config: cfg });
                        } else if let Some(h) = drag.pending_click {
                            dispatch_hud_action(
                                h.action,
                                &mut scene,
                                &mut renderer,
                                &control_tx,
                                &mut last_vol_emit,
                                true,
                            );
                        }
                    }
                }
                OverlayMouseEvent::Wheel(sx, sy, delta) => {
                    if is_over_now_playing_volume(sx, sy, &scene.monitors, &scene.hud_config) {
                        let step = if delta > 0 { 0.05 } else { -0.05 };
                        dispatch_hud_action(
                            HudHitAction::AdjustSystemVolume(step),
                            &mut scene,
                            &mut renderer,
                            &control_tx,
                            &mut last_vol_emit,
                            true,
                        );
                    }
                }
                OverlayMouseEvent::RightDown(_, _) | OverlayMouseEvent::RightUp(_, _) => {}
            }
        }

        let overlay_hwnds: &[windows::Win32::Foundation::HWND] = overlay
            .as_ref()
            .map(|o| o.hwnds())
            .unwrap_or(&[]);
        let brush_active_now = scene.canvas_interaction.brush_mode != CanvasBrushMode::Off;
        let pointer = poll_pointer_input(
            renderer.hwnds(),
            overlay_hwnds,
            brush_active_now,
            over_hud_surface || dragging_volume.is_some() || dragging_widget.is_some(),
        );
        let cursor = pointer.cursor_pos;
        let norm = cursor_to_normalized(cursor.0, cursor.1, &scene.bounds);
        shm.block()
            .write_cursor(cursor.0 as f32, cursor.1 as f32, norm[0], norm[1]);

        let telemetry = shm.block().read_snapshot();
        scene.update_telemetry(&telemetry);
        scene.update_modulation(cursor, dt_sec, &telemetry);
        if last_cycle_check.elapsed() >= Duration::from_secs(5) {
            last_cycle_check = Instant::now();
            scene.refresh_atmosphere_cycle_if_needed();
        }
        scene.advance(dt_sec);

        let elapsed_sec = start_time.elapsed().as_secs_f32();
        renderer.render_frame(
            &scene,
            pointer,
            hovered_target,
            dt_sec,
            elapsed_sec,
            &telemetry,
        );
        if renderer.is_device_lost() {
            error!("DX12 device lost; exiting cleanly for supervisor restart");
            device_lost_exit = true;
            break;
        }
        {
            let (progress, last_path, last_error, active_or_done) = renderer.take_clip_status();
            if active_or_done && (last_path.is_some() || last_error.is_some() || last_clip_report.elapsed() >= Duration::from_millis(250)) {
                last_clip_report = Instant::now();
                let _ = control_tx.send(IpcCommand::ReportClipStatus {
                    progress,
                    last_path,
                    last_error,
                });
            }
        }

        let frame_elapsed = frame_start.elapsed();
        let mouse_moved = prev_eco_cursor.map_or(true, |p| p != cursor);
        prev_eco_cursor = Some(cursor);
        let current_base_fps = (1.0 / frame_budget.as_secs_f64()).round().clamp(15.0, 240.0) as u32;
        let effective_fps = eco_idle.update(
            start_time.elapsed(),
            current_base_fps,
            scene.post_fx.eco_idle_fps,
            scene.post_fx.eco_idle_enabled,
            mouse_moved,
            telemetry.overall,
        );
        let effective_budget = Duration::from_secs_f64(1.0 / effective_fps.max(1) as f64);
        if frame_elapsed < effective_budget {
            frame_pacer.sleep_for(effective_budget - frame_elapsed);
        }
    }

    drop(shader_watcher);
    drop(overlay);
    drop(renderer);
    drop(sys_events);
    if device_lost_exit {
        return Err(anyhow::anyhow!(
            "DX12 GPU device lost (TDR); exiting for supervisor restart"
        ));
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn handle_command(
    cmd: IpcCommand,
    config_path: &Path,
    config: &mut SubstrataConfig,
    scene: &mut SceneState,
    renderer: &mut WgpuRenderer,
    cursor_provider: &Win32CursorProvider,
    shm: &WindowsSharedMemory,
    control_tx: &mpsc::Sender<IpcCommand>,
    time_sec: f32,
    base_target_fps: &mut u32,
    frame_budget: &mut Duration,
    running: &mut bool,
) -> IpcResponse {
    match cmd {
        IpcCommand::SetShader {
            monitor_index,
            shader,
            params,
        } => {
            scene.set_shader(monitor_index, shader, params);
            IpcResponse::Ack
        }
        IpcCommand::SetVideoScene {
            monitor_index,
            video,
        } => {
            scene.set_video_scene(monitor_index, video);
            IpcResponse::Ack
        }
        IpcCommand::SetSceneKind {
            monitor_index,
            kind,
        } => {
            scene.set_scene_kind(monitor_index, kind);
            IpcResponse::Ack
        }
        IpcCommand::SetPaletteOverride { palette } => {
            scene.set_palette_override(palette);
            IpcResponse::Ack
        }
        IpcCommand::ApplyPreset { preset_id } => {
            if let Ok(reloaded) = SubstrataConfig::load_or_create(config_path) {
                *config = reloaded;
            }
            if let Some(preset) = config.find_preset(&preset_id) {
                scene.apply_preset(preset);
                IpcResponse::Ack
            } else {
                IpcResponse::Error {
                    message: tr_format(
                        config.locale,
                        TextKey::ErrUnknownPreset,
                        &[("id", &preset_id)],
                    ),
                }
            }
        }
        IpcCommand::SetMonitorMode { mode } => {
            scene.monitor_mode = mode;
            IpcResponse::Ack
        }
        IpcCommand::SetTargetFps { fps } => {
            let clamped = fps.clamp(15, 240);
            *base_target_fps = clamped;
            let effective = scene
                .perf_throttle_fps
                .map(|t| t.min(clamped))
                .unwrap_or(clamped);
            *frame_budget = Duration::from_secs_f64(1.0 / effective as f64);
            IpcResponse::Ack
        }
        IpcCommand::SetRenderPerformanceState {
            paused_all,
            paused_monitors,
            throttle_fps,
        } => {
            scene.perf_paused_all = paused_all;
            scene.perf_paused_monitors = paused_monitors;
            scene.perf_throttle_fps = throttle_fps;
            let effective = throttle_fps
                .map(|t| t.min(*base_target_fps))
                .unwrap_or(*base_target_fps)
                .clamp(15, 240);
            *frame_budget = Duration::from_secs_f64(1.0 / effective as f64);
            IpcResponse::Ack
        }
        IpcCommand::SetHudConfig { config: hud_cfg } => {
            scene.hud_config = hud_cfg.sanitized();
            if scene.hud_config.prevent_overlap {
                resolve_hud_overlaps(&mut scene.hud_config, &scene.monitors, None);
            }
            IpcResponse::Ack
        }
        IpcCommand::SetHudMoodInfo {
            state,
            mood_index,
            confidence,
            palette,
        } => {
            scene.hud_mood = crate::domain::hud::HudMoodState {
                state,
                mood_index,
                confidence,
                palette,
            };
            IpcResponse::Ack
        }
        IpcCommand::SetHudNowPlaying {
            available,
            title,
            artist,
            status,
            accent_color,
            thumbnail_rgba_b64,
            system_volume,
        } => {
            let thumbnail_rgba = thumbnail_rgba_b64.and_then(|b64| {
                base64::engine::general_purpose::STANDARD
                    .decode(b64.as_bytes())
                    .ok()
            });
            scene.hud_now_playing = crate::domain::hud::HudNowPlayingState {
                available,
                title,
                artist,
                status,
                accent_color,
                thumbnail_rgba,
                system_volume: system_volume.clamp(0.0, 1.0),
            };
            IpcResponse::Ack
        }
        IpcCommand::SetSystemVolume { .. } => IpcResponse::Ack,
        IpcCommand::SetHudSceneInfo {
            preset_id,
            preset_name,
            active_voices,
        } => {
            scene.hud_scene_info = crate::domain::hud::HudSceneInfoState {
                preset_id,
                preset_name,
                active_voices,
            };
            IpcResponse::Ack
        }
        IpcCommand::SetCanvasInteraction { config: ci_cfg } => {
            scene.canvas_interaction = ci_cfg.sanitized();
            IpcResponse::Ack
        }
        IpcCommand::ClearCanvas => {
            renderer.request_clear_canvas();
            IpcResponse::Ack
        }
        IpcCommand::SetAtmosphereCycle { config: cycle } => {
            scene.set_atmosphere_cycle(cycle);
            IpcResponse::Ack
        }
        IpcCommand::SetOverlayLayer { config: layer_cfg } => {
            scene.overlay_layer = layer_cfg.sanitized();
            IpcResponse::Ack
        }
        IpcCommand::SetPostFx { config: pfx_cfg } => {
            scene.post_fx = pfx_cfg.sanitized();
            IpcResponse::Ack
        }
        IpcCommand::SetModulationRoutes { routes } => {
            scene.modulation_routes = shared_protocol::config::sanitize_modulation_routes(&routes);
            IpcResponse::Ack
        }
        IpcCommand::ReloadCustomShaders => {
            let diagnostics = renderer.reload_all_custom_shaders();
            let _ = control_tx.send(IpcCommand::ReportCustomShaderDiagnostics { diagnostics });
            IpcResponse::Ack
        }
        IpcCommand::TakeSnapshot { output_dir } => {
            let dir_str = output_dir.unwrap_or_else(|| scene.snapshots_dir.clone());
            let cursor = cursor_provider.cursor_pos().unwrap_or((0, 0));
            let telemetry = shm.block().read_snapshot();
            match renderer.take_snapshot(scene, cursor, time_sec, &telemetry, Path::new(&dir_str)) {
                Ok(paths) => IpcResponse::SnapshotSaved { paths },
                Err(err) => {
                    let err_str = format!("{err:#}");
                    IpcResponse::Error {
                        message: tr_format(
                            config.locale,
                            TextKey::ErrSnapshotFailed,
                            &[("err", &err_str)],
                        ),
                    }
                }
            }
        }
        IpcCommand::SetLocale { locale } => {
            config.locale = locale;
            scene.locale = locale;
            IpcResponse::Ack
        }
        IpcCommand::RecordClip {
            monitor_index,
            duration_secs,
        } => {
            if let Err(err) = renderer.start_clip_recording(monitor_index, duration_secs) {
                warn!(?err, "failed to start MP4 clip recording");
                IpcResponse::Error {
                    message: err.to_string(),
                }
            } else {
                IpcResponse::Ack
            }
        }
        IpcCommand::Shutdown => {
            *running = false;
            IpcResponse::Ack
        }
        IpcCommand::GetFullState
        | IpcCommand::SavePreset { .. }
        | IpcCommand::DeletePreset { .. }
        | IpcCommand::UpdateAudioSource { .. }
        | IpcCommand::AddAudioSource { .. }
        | IpcCommand::RemoveAudioSource { .. }
        | IpcCommand::SetMasterMute { .. }
        | IpcCommand::SetMasterVolume { .. }
        | IpcCommand::SetAudioReactivitySource { .. }
        | IpcCommand::SetMusicPaletteSync { .. }
        | IpcCommand::SetDuckingConfig { .. }
        | IpcCommand::SetAudioSensitivity { .. }
        | IpcCommand::SetAudioMoodPalette { .. }
        | IpcCommand::SetAudioMoodConfig { .. }
        | IpcCommand::SetPerformanceGuardConfig { .. }
        | IpcCommand::GetRuntimeStatus
        | IpcCommand::MediaPlayPause
        | IpcCommand::MediaNext
        | IpcCommand::MediaPrevious
        | IpcCommand::GetNowPlaying
        | IpcCommand::SetRenderMode { .. }
        | IpcCommand::SetAutostart { .. }
        | IpcCommand::ListCustomShaders
        | IpcCommand::ImportCustomShader { .. }
        | IpcCommand::SetCustomShaderParam { .. }
        | IpcCommand::ReportCustomShaderDiagnostics { .. }
        | IpcCommand::ReportClipStatus { .. }
        | IpcCommand::ExportPreset { .. }
        | IpcCommand::ImportPreset { .. }
        | IpcCommand::SetAutomationRules { .. } => IpcResponse::Ack,
    }
}

fn dispatch_hud_action(
    action: HudHitAction,
    scene: &mut SceneState,
    renderer: &mut WgpuRenderer,
    control_tx: &mpsc::Sender<IpcCommand>,
    last_vol_emit: &mut Instant,
    force_emit: bool,
) {
    match action {
        HudHitAction::ToggleWidgetsInteractive => {
            scene.hud_config.widgets_interactive = !scene.hud_config.widgets_interactive;
            let cfg = scene.hud_config.sanitized();
            scene.hud_config = cfg.clone();
            let _ = control_tx.send(IpcCommand::SetHudConfig { config: cfg });
        }
        HudHitAction::ToggleLockPositions => {
            scene.hud_config.lock_positions = !scene.hud_config.lock_positions;
            let cfg = scene.hud_config.sanitized();
            scene.hud_config = cfg.clone();
            let _ = control_tx.send(IpcCommand::SetHudConfig { config: cfg });
        }
        HudHitAction::SetBrushMode(mode) => {
            scene.canvas_interaction.brush_mode = mode;
            let cfg = scene.canvas_interaction.sanitized();
            scene.canvas_interaction = cfg.clone();
            let _ = control_tx.send(IpcCommand::SetCanvasInteraction { config: cfg });
        }
        HudHitAction::ClearCanvas => {
            renderer.request_clear_canvas();
            let _ = control_tx.send(IpcCommand::ClearCanvas);
        }
        HudHitAction::MediaPrevious => {
            let _ = control_tx.send(IpcCommand::MediaPrevious);
        }
        HudHitAction::MediaPlayPause => {
            let _ = control_tx.send(IpcCommand::MediaPlayPause);
        }
        HudHitAction::MediaNext => {
            let _ = control_tx.send(IpcCommand::MediaNext);
        }
        HudHitAction::SetSystemVolume(vol) => {
            let clamped = vol.clamp(0.0, 1.0);
            scene.hud_now_playing.system_volume = clamped;
            if force_emit || last_vol_emit.elapsed() >= Duration::from_millis(40) {
                *last_vol_emit = Instant::now();
                let _ = control_tx.send(IpcCommand::SetSystemVolume { volume: clamped });
            }
        }
        HudHitAction::AdjustSystemVolume(delta) => {
            let next = (scene.hud_now_playing.system_volume + delta).clamp(0.0, 1.0);
            scene.hud_now_playing.system_volume = next;
            *last_vol_emit = Instant::now();
            let _ = control_tx.send(IpcCommand::SetSystemVolume { volume: next });
        }
    }
}

async fn control_pipe_sender_loop(pipe_name: String, rx: mpsc::Receiver<IpcCommand>) {
    let mut client = None;
    loop {
        let Ok(cmd) = rx.recv() else {
            break;
        };
        if client.is_none() {
            if let Ok(c) = ClientOptions::new().open(&pipe_name) {
                client = Some(c);
            } else {
                continue;
            }
        }
        if let Some(ref mut stream) = client {
            if write_frame(stream, &cmd).await.is_err()
                || read_frame::<_, IpcResponse>(stream).await.is_err()
            {
                client = None;
                // Reconnect once and retry non-streaming commands cleanly.
                if let Ok(mut retry_stream) = ClientOptions::new().open(&pipe_name) {
                    if write_frame(&mut retry_stream, &cmd).await.is_ok() {
                        let _ = read_frame::<_, IpcResponse>(&mut retry_stream).await;
                    }
                    client = Some(retry_stream);
                }
            }
        }
    }
}

async fn ipc_client_loop(pipe_name: String, evt_tx: mpsc::Sender<RendererEvent>) {
    const ERROR_PIPE_BUSY: i32 = 231;

    let mut client = loop {
        match ClientOptions::new().open(&pipe_name) {
            Ok(c) => break c,
            Err(err) if err.raw_os_error() == Some(ERROR_PIPE_BUSY) => {
                tokio::time::sleep(Duration::from_millis(40)).await;
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                // Daemon may not have opened the pipe yet (e.g., standalone launch).
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            Err(err) => {
                warn!("IPC client connect error on {pipe_name}: {err}");
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
        }
    };

    info!(%pipe_name, "Connected to core-daemon IPC pipe");

    loop {
        match read_frame::<_, IpcCommand>(&mut client).await {
            Ok(Some(cmd)) => {
                let (resp_tx, resp_rx) = tokio::sync::oneshot::channel();
                if evt_tx
                    .send(RendererEvent::Command(cmd, Some(resp_tx)))
                    .is_err()
                {
                    break;
                }
                if let Ok(resp) = resp_rx.await {
                    if let Err(err) = write_frame(&mut client, &resp).await {
                        warn!("Failed to write IPC response: {err}");
                        break;
                    }
                }
            }
            Ok(None) => {
                let _ = evt_tx.send(RendererEvent::PipeDisconnected);
                break;
            }
            Err(err) => {
                error!("IPC read error: {err}");
                let _ = evt_tx.send(RendererEvent::PipeDisconnected);
                break;
            }
        }
    }
}
