//! Windows System Tray (`tray-icon` 0.27) UI and Win32 message loop.

use shared_protocol::config::{
    AppLocale, AtmospherePreset, CanvasBrushMode, MonitorMode, RenderMode, ShaderId,
};
use shared_protocol::i18n::{localized_preset_name, tr, tr_format, TextKey};
use shared_protocol::ipc::{PerformanceGuardState, PerformanceGuardStatus};
use std::collections::HashMap;
use tray_icon::menu::{
    CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu,
};
use tray_icon::{Icon, MouseButton, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, PostThreadMessageW, TranslateMessage, MSG, WM_APP, WM_HOTKEY,
    WM_QUIT,
};

const WM_APP_TRAY_WAKE: u32 = WM_APP + 1;
const WM_APP_SYNC_TRAY: u32 = WM_APP + 2;
const HOTKEY_TOGGLE_BRUSH_ID: i32 = 0x5344;
const VK_D: u32 = 0x44;

/// Thread-safe handle allowing async Control Center handlers to request a tray menu/checkmark refresh.
#[derive(Debug, Clone, Copy)]
pub struct TraySyncHandle {
    thread_id: u32,
}

impl TraySyncHandle {
    pub fn request_sync(&self) {
        // SAFETY: `PostThreadMessageW` safely posts a custom `WM_APP` message to the Win32 GUI thread.
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_APP_SYNC_TRAY, WPARAM(0), LPARAM(0));
        }
    }
}

/// User action triggered from the Windows system tray menu or icon double-click.
#[derive(Debug, Clone)]
pub enum TrayAction {
    OpenControlCenter,
    SelectPreset(String),
    SelectShader(ShaderId),
    SelectMonitorMode(MonitorMode),
    SelectBrushMode(CanvasBrushMode),
    ToggleCanvasBrush,
    ClearCanvas,
    MediaPlayPause,
    MediaNext,
    MediaPrevious,
    ToggleMusicPaletteSync,
    SelectLocale(AppLocale),
    ToggleMute,
    TakeSnapshot,
    ToggleRenderMode,
    Quit,
}

struct TrayMenuHandles {
    open_cc_item: MenuItem,
    preset_items: HashMap<MenuId, (String, CheckMenuItem)>,
    shader_aurora: CheckMenuItem,
    shader_bio: CheckMenuItem,
    shader_physarum: CheckMenuItem,
    shader_vortex: CheckMenuItem,
    brush_off: CheckMenuItem,
    brush_vortex: CheckMenuItem,
    brush_repel: CheckMenuItem,
    brush_obstacle: CheckMenuItem,
    brush_clear: MenuItem,
    mode_independent: CheckMenuItem,
    mode_unified: CheckMenuItem,
    mode_mirror: CheckMenuItem,
    mode_linked: CheckMenuItem,
    media_play_pause: MenuItem,
    media_next: MenuItem,
    media_prev: MenuItem,
    music_palette_sync: CheckMenuItem,
    lang_en: CheckMenuItem,
    lang_ru: CheckMenuItem,
    perf_guard_status_item: MenuItem,
    mute_item: CheckMenuItem,
    snapshot_item: MenuItem,
    windowed_item: CheckMenuItem,
    quit_item: MenuItem,
}

fn format_perf_guard_tray_label(locale: AppLocale, status: &PerformanceGuardStatus) -> String {
    let proc_name = status
        .active_process
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| tr(locale, TextKey::TrayPerfGuardUnknownApp));

    match status.state {
        PerformanceGuardState::Active => tr(locale, TextKey::TrayPerfGuardActive).to_string(),
        PerformanceGuardState::Disabled => tr(locale, TextKey::TrayPerfGuardDisabled).to_string(),
        PerformanceGuardState::PausedAll => {
            tr_format(locale, TextKey::TrayPerfGuardPausedAll, &[("process", proc_name)])
        }
        PerformanceGuardState::PausedMonitor => {
            let mon_str = status.covered_monitor_index.unwrap_or(0).to_string();
            if status.active_process.is_some() {
                tr_format(
                    locale,
                    TextKey::TrayPerfGuardPausedMonitorProcess,
                    &[("process", proc_name), ("monitor", &mon_str)],
                )
            } else {
                tr_format(
                    locale,
                    TextKey::TrayPerfGuardPausedMonitor,
                    &[("monitor", &mon_str)],
                )
            }
        }
        PerformanceGuardState::Throttled => {
            tr_format(locale, TextKey::TrayPerfGuardThrottled, &[("process", proc_name)])
        }
    }
}

pub struct TrayController {
    tray_icon: TrayIcon,
    main_tid: u32,
    menu_rx: std::sync::mpsc::Receiver<MenuEvent>,
    tray_rx: std::sync::mpsc::Receiver<TrayIconEvent>,
    locale: AppLocale,
    preset_signature: Vec<(String, String)>,
    handles: TrayMenuHandles,
}

fn build_preset_signature(presets: &[AtmospherePreset]) -> Vec<(String, String)> {
    presets
        .iter()
        .map(|p| (p.id.clone(), p.name.clone()))
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn build_tray_menu(
    locale: AppLocale,
    presets: &[AtmospherePreset],
    active_preset_id: &str,
    active_shader: &ShaderId,
    monitor_mode: MonitorMode,
    brush_mode: CanvasBrushMode,
    music_palette_sync: bool,
    master_muted: bool,
    render_mode: RenderMode,
    perf_guard_status: &PerformanceGuardStatus,
) -> anyhow::Result<(Menu, TrayMenuHandles)> {
    let menu = Menu::new();
    let open_cc_item = MenuItem::new(tr(locale, TextKey::TrayOpenControlCenter), true, None);
    menu.append(&open_cc_item)?;
    menu.append(&PredefinedMenuItem::separator())?;

    // Atmosphere submenu
    let atmosphere_sub = Submenu::new(tr(locale, TextKey::TraySubmenuAtmosphere), true);
    let mut preset_items = HashMap::new();
    for preset in presets {
        let checked = preset.id == active_preset_id;
        let label = localized_preset_name(locale, &preset.id, &preset.name);
        let item = CheckMenuItem::new(label, true, checked, None);
        atmosphere_sub.append(&item)?;
        preset_items.insert(item.id().clone(), (preset.id.clone(), item));
    }

    // Shader submenu
    let shader_sub = Submenu::new(tr(locale, TextKey::TraySubmenuShader), true);
    let shader_aurora = CheckMenuItem::new(
        ShaderId::AuroraFlow.display_name_localized(locale),
        true,
        active_shader == &ShaderId::AuroraFlow,
        None,
    );
    let shader_bio = CheckMenuItem::new(
        ShaderId::BioluminescentField.display_name_localized(locale),
        true,
        active_shader == &ShaderId::BioluminescentField,
        None,
    );
    let shader_physarum = CheckMenuItem::new(
        ShaderId::Physarum.display_name_localized(locale),
        true,
        active_shader == &ShaderId::Physarum,
        None,
    );
    let shader_vortex = CheckMenuItem::new(
        ShaderId::ParticleVortex.display_name_localized(locale),
        true,
        active_shader == &ShaderId::ParticleVortex,
        None,
    );
    shader_sub.append(&shader_aurora)?;
    shader_sub.append(&shader_bio)?;
    shader_sub.append(&shader_physarum)?;
    shader_sub.append(&shader_vortex)?;

    // Desktop Brush submenu
    let brush_sub = Submenu::new(tr(locale, TextKey::TraySubmenuBrush), true);
    let brush_off = CheckMenuItem::new(
        CanvasBrushMode::Off.display_name_localized(locale),
        true,
        brush_mode == CanvasBrushMode::Off,
        None,
    );
    let brush_vortex = CheckMenuItem::new(
        CanvasBrushMode::Vortex.display_name_localized(locale),
        true,
        brush_mode == CanvasBrushMode::Vortex,
        None,
    );
    let brush_repel = CheckMenuItem::new(
        CanvasBrushMode::Repel.display_name_localized(locale),
        true,
        brush_mode == CanvasBrushMode::Repel,
        None,
    );
    let brush_obstacle = CheckMenuItem::new(
        CanvasBrushMode::Obstacle.display_name_localized(locale),
        true,
        brush_mode == CanvasBrushMode::Obstacle,
        None,
    );
    let brush_clear = MenuItem::new(tr(locale, TextKey::TrayClearCanvas), true, None);
    brush_sub.append(&brush_off)?;
    brush_sub.append(&brush_vortex)?;
    brush_sub.append(&brush_repel)?;
    brush_sub.append(&brush_obstacle)?;
    brush_sub.append(&PredefinedMenuItem::separator())?;
    brush_sub.append(&brush_clear)?;

    // Monitor Mode submenu
    let mode_sub = Submenu::new(tr(locale, TextKey::TraySubmenuMonitorMode), true);
    let mode_independent = CheckMenuItem::new(
        MonitorMode::Independent.display_name_localized(locale),
        true,
        monitor_mode == MonitorMode::Independent,
        None,
    );
    let mode_unified = CheckMenuItem::new(
        MonitorMode::UnifiedCanvas.display_name_localized(locale),
        true,
        monitor_mode == MonitorMode::UnifiedCanvas,
        None,
    );
    let mode_mirror = CheckMenuItem::new(
        MonitorMode::Mirror.display_name_localized(locale),
        true,
        monitor_mode == MonitorMode::Mirror,
        None,
    );
    let mode_linked = CheckMenuItem::new(
        MonitorMode::LinkedPair.display_name_localized(locale),
        true,
        monitor_mode == MonitorMode::LinkedPair,
        None,
    );
    mode_sub.append(&mode_independent)?;
    mode_sub.append(&mode_unified)?;
    mode_sub.append(&mode_mirror)?;
    mode_sub.append(&mode_linked)?;

    // Media Controls submenu
    let media_sub = Submenu::new(tr(locale, TextKey::TraySubmenuMedia), true);
    let media_play_pause = MenuItem::new(tr(locale, TextKey::TrayMediaPlayPause), true, None);
    let media_next = MenuItem::new(tr(locale, TextKey::TrayMediaNext), true, None);
    let media_prev = MenuItem::new(tr(locale, TextKey::TrayMediaPrevious), true, None);
    let music_palette_sync_item = CheckMenuItem::new(
        tr(locale, TextKey::TrayMusicPaletteSync),
        true,
        music_palette_sync,
        None,
    );
    media_sub.append(&media_play_pause)?;
    media_sub.append(&media_next)?;
    media_sub.append(&media_prev)?;
    media_sub.append(&PredefinedMenuItem::separator())?;
    media_sub.append(&music_palette_sync_item)?;

    // Language submenu
    let lang_sub = Submenu::new(tr(locale, TextKey::TraySubmenuLanguage), true);
    let lang_en = CheckMenuItem::new(
        tr(locale, TextKey::TrayLanguageEn),
        true,
        locale == AppLocale::En,
        None,
    );
    let lang_ru = CheckMenuItem::new(
        tr(locale, TextKey::TrayLanguageRu),
        true,
        locale == AppLocale::Ru,
        None,
    );
    lang_sub.append(&lang_en)?;
    lang_sub.append(&lang_ru)?;

    let perf_guard_status_item = MenuItem::new(
        format_perf_guard_tray_label(locale, perf_guard_status),
        false,
        None,
    );
    let mute_item = CheckMenuItem::new(tr(locale, TextKey::TrayMuteAudio), true, master_muted, None);
    let snapshot_item = MenuItem::new(tr(locale, TextKey::TrayTakeSnapshot), true, None);
    let windowed_item = CheckMenuItem::new(
        tr(locale, TextKey::TrayWindowedPreview),
        true,
        render_mode == RenderMode::WindowedPreview,
        None,
    );
    let quit_item = MenuItem::new(tr(locale, TextKey::TrayQuit), true, None);

    menu.append(&perf_guard_status_item)?;
    menu.append(&PredefinedMenuItem::separator())?;
    menu.append(&atmosphere_sub)?;
    menu.append(&shader_sub)?;
    menu.append(&brush_sub)?;
    menu.append(&mode_sub)?;
    menu.append(&media_sub)?;
    menu.append(&lang_sub)?;
    menu.append(&PredefinedMenuItem::separator())?;
    menu.append(&mute_item)?;
    menu.append(&snapshot_item)?;
    menu.append(&windowed_item)?;
    menu.append(&PredefinedMenuItem::separator())?;
    menu.append(&quit_item)?;

    let handles = TrayMenuHandles {
        open_cc_item,
        preset_items,
        shader_aurora,
        shader_bio,
        shader_physarum,
        shader_vortex,
        brush_off,
        brush_vortex,
        brush_repel,
        brush_obstacle,
        brush_clear,
        mode_independent,
        mode_unified,
        mode_mirror,
        mode_linked,
        media_play_pause,
        media_next,
        media_prev,
        music_palette_sync: music_palette_sync_item,
        lang_en,
        lang_ru,
        perf_guard_status_item,
        mute_item,
        snapshot_item,
        windowed_item,
        quit_item,
    };

    Ok((menu, handles))
}

impl TrayController {
    /// Builds the system tray icon & menu on the current Win32 GUI thread.
    #[allow(clippy::too_many_arguments)]
    pub fn build(
        locale: AppLocale,
        presets: &[AtmospherePreset],
        active_preset_id: &str,
        active_shader: &ShaderId,
        monitor_mode: MonitorMode,
        brush_mode: CanvasBrushMode,
        music_palette_sync: bool,
        master_muted: bool,
        render_mode: RenderMode,
        perf_guard_status: &PerformanceGuardStatus,
    ) -> anyhow::Result<Self> {
        let main_tid = unsafe { GetCurrentThreadId() };
        unsafe {
            let _ = RegisterHotKey(
                None,
                HOTKEY_TOGGLE_BRUSH_ID,
                MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT,
                VK_D,
            );
        }
        let (menu_tx, menu_rx) = std::sync::mpsc::channel::<MenuEvent>();
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event| {
            let _ = menu_tx.send(event);
            unsafe {
                let _ = PostThreadMessageW(main_tid, WM_APP_TRAY_WAKE, WPARAM(0), LPARAM(0));
            }
        })));

        let (tray_tx, tray_rx) = std::sync::mpsc::channel::<TrayIconEvent>();
        TrayIconEvent::set_event_handler(Some(move |event| {
            let _ = tray_tx.send(event);
            unsafe {
                let _ = PostThreadMessageW(main_tid, WM_APP_TRAY_WAKE, WPARAM(0), LPARAM(0));
            }
        }));

        let (menu, handles) = build_tray_menu(
            locale,
            presets,
            active_preset_id,
            active_shader,
            monitor_mode,
            brush_mode,
            music_palette_sync,
            master_muted,
            render_mode,
            perf_guard_status,
        )?;

        let icon = build_aurora_tray_icon()?;
        let tray_icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_tooltip(tr(locale, TextKey::TrayTooltip))
            .with_icon(icon)
            .build()?;

        Ok(Self {
            tray_icon,
            main_tid,
            menu_rx,
            tray_rx,
            locale,
            preset_signature: build_preset_signature(presets),
            handles,
        })
    }

    pub fn sync_handle(&self) -> TraySyncHandle {
        TraySyncHandle {
            thread_id: self.main_tid,
        }
    }

    /// Synchronizes tray checkmarks, rebuilding the entire menu immediately if locale or preset list changed.
    #[allow(clippy::too_many_arguments)]
    pub fn sync_state(
        &mut self,
        locale: AppLocale,
        presets: &[AtmospherePreset],
        active_preset_id: &str,
        active_shader: &ShaderId,
        monitor_mode: MonitorMode,
        brush_mode: CanvasBrushMode,
        music_palette_sync: bool,
        master_muted: bool,
        render_mode: RenderMode,
        perf_guard_status: &PerformanceGuardStatus,
    ) {
        let next_sig = build_preset_signature(presets);
        if locale != self.locale || next_sig != self.preset_signature {
            if let Ok((menu, handles)) = build_tray_menu(
                locale,
                presets,
                active_preset_id,
                active_shader,
                monitor_mode,
                brush_mode,
                music_palette_sync,
                master_muted,
                render_mode,
                perf_guard_status,
            ) {
                self.tray_icon.set_menu(Some(Box::new(menu)));
                let _ = self
                    .tray_icon
                    .set_tooltip(Some(tr(locale, TextKey::TrayTooltip)));
                self.handles = handles;
                self.locale = locale;
                self.preset_signature = next_sig;
                return;
            }
        }

        self.sync_checks(
            locale,
            active_preset_id,
            active_shader,
            monitor_mode,
            brush_mode,
            music_palette_sync,
            master_muted,
            render_mode,
            perf_guard_status,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn sync_checks(
        &self,
        locale: AppLocale,
        active_preset_id: &str,
        active_shader: &ShaderId,
        monitor_mode: MonitorMode,
        brush_mode: CanvasBrushMode,
        music_palette_sync: bool,
        master_muted: bool,
        render_mode: RenderMode,
        perf_guard_status: &PerformanceGuardStatus,
    ) {
        self.handles
            .perf_guard_status_item
            .set_text(format_perf_guard_tray_label(locale, perf_guard_status));
        for (id, item) in self.handles.preset_items.values() {
            item.set_checked(id == active_preset_id);
        }
        self.handles
            .shader_aurora
            .set_checked(active_shader == &ShaderId::AuroraFlow);
        self.handles
            .shader_bio
            .set_checked(active_shader == &ShaderId::BioluminescentField);
        self.handles
            .shader_physarum
            .set_checked(active_shader == &ShaderId::Physarum);
        self.handles
            .shader_vortex
            .set_checked(active_shader == &ShaderId::ParticleVortex);
        self.handles
            .brush_off
            .set_checked(brush_mode == CanvasBrushMode::Off);
        self.handles
            .brush_vortex
            .set_checked(brush_mode == CanvasBrushMode::Vortex);
        self.handles
            .brush_repel
            .set_checked(brush_mode == CanvasBrushMode::Repel);
        self.handles
            .brush_obstacle
            .set_checked(brush_mode == CanvasBrushMode::Obstacle);
        self.handles
            .mode_independent
            .set_checked(monitor_mode == MonitorMode::Independent);
        self.handles
            .mode_unified
            .set_checked(monitor_mode == MonitorMode::UnifiedCanvas);
        self.handles
            .mode_mirror
            .set_checked(monitor_mode == MonitorMode::Mirror);
        self.handles
            .mode_linked
            .set_checked(monitor_mode == MonitorMode::LinkedPair);
        self.handles
            .music_palette_sync
            .set_checked(music_palette_sync);
        self.handles.lang_en.set_checked(locale == AppLocale::En);
        self.handles.lang_ru.set_checked(locale == AppLocale::Ru);
        self.handles.mute_item.set_checked(master_muted);
        self.handles
            .windowed_item
            .set_checked(render_mode == RenderMode::WindowedPreview);
    }

    fn resolve_menu_event(&self, id: &MenuId) -> Option<TrayAction> {
        if id == self.handles.open_cc_item.id() {
            return Some(TrayAction::OpenControlCenter);
        }
        if let Some((preset_id, _)) = self.handles.preset_items.get(id) {
            return Some(TrayAction::SelectPreset(preset_id.clone()));
        }
        if id == self.handles.shader_aurora.id() {
            return Some(TrayAction::SelectShader(ShaderId::AuroraFlow));
        }
        if id == self.handles.shader_bio.id() {
            return Some(TrayAction::SelectShader(ShaderId::BioluminescentField));
        }
        if id == self.handles.shader_physarum.id() {
            return Some(TrayAction::SelectShader(ShaderId::Physarum));
        }
        if id == self.handles.shader_vortex.id() {
            return Some(TrayAction::SelectShader(ShaderId::ParticleVortex));
        }
        if id == self.handles.brush_off.id() {
            return Some(TrayAction::SelectBrushMode(CanvasBrushMode::Off));
        }
        if id == self.handles.brush_vortex.id() {
            return Some(TrayAction::SelectBrushMode(CanvasBrushMode::Vortex));
        }
        if id == self.handles.brush_repel.id() {
            return Some(TrayAction::SelectBrushMode(CanvasBrushMode::Repel));
        }
        if id == self.handles.brush_obstacle.id() {
            return Some(TrayAction::SelectBrushMode(CanvasBrushMode::Obstacle));
        }
        if id == self.handles.brush_clear.id() {
            return Some(TrayAction::ClearCanvas);
        }
        if id == self.handles.mode_independent.id() {
            return Some(TrayAction::SelectMonitorMode(MonitorMode::Independent));
        }
        if id == self.handles.mode_unified.id() {
            return Some(TrayAction::SelectMonitorMode(MonitorMode::UnifiedCanvas));
        }
        if id == self.handles.mode_mirror.id() {
            return Some(TrayAction::SelectMonitorMode(MonitorMode::Mirror));
        }
        if id == self.handles.mode_linked.id() {
            return Some(TrayAction::SelectMonitorMode(MonitorMode::LinkedPair));
        }
        if id == self.handles.media_play_pause.id() {
            return Some(TrayAction::MediaPlayPause);
        }
        if id == self.handles.media_next.id() {
            return Some(TrayAction::MediaNext);
        }
        if id == self.handles.media_prev.id() {
            return Some(TrayAction::MediaPrevious);
        }
        if id == self.handles.music_palette_sync.id() {
            return Some(TrayAction::ToggleMusicPaletteSync);
        }
        if id == self.handles.lang_en.id() {
            return Some(TrayAction::SelectLocale(AppLocale::En));
        }
        if id == self.handles.lang_ru.id() {
            return Some(TrayAction::SelectLocale(AppLocale::Ru));
        }
        if id == self.handles.mute_item.id() {
            return Some(TrayAction::ToggleMute);
        }
        if id == self.handles.snapshot_item.id() {
            return Some(TrayAction::TakeSnapshot);
        }
        if id == self.handles.windowed_item.id() {
            return Some(TrayAction::ToggleRenderMode);
        }
        if id == self.handles.quit_item.id() {
            return Some(TrayAction::Quit);
        }
        None
    }

    /// Runs the blocking Win32 message loop for the tray icon until [`TrayAction::Quit`] or `WM_QUIT`.
    pub fn run_event_loop<F, S>(&mut self, mut on_action: F, mut on_sync: S)
    where
        F: FnMut(TrayAction, &mut Self) -> bool,
        S: FnMut(&mut Self),
    {
        let mut msg = MSG::default();

        loop {
            while let Ok(evt) = self.menu_rx.try_recv() {
                if let Some(action) = self.resolve_menu_event(evt.id()) {
                    let keep_running = on_action(action, self);
                    if !keep_running {
                        return;
                    }
                }
            }

            while let Ok(evt) = self.tray_rx.try_recv() {
                if matches!(
                    evt,
                    TrayIconEvent::DoubleClick {
                        button: MouseButton::Left,
                        ..
                    }
                ) {
                    let keep_running = on_action(TrayAction::OpenControlCenter, self);
                    if !keep_running {
                        return;
                    }
                }
            }

            let ret = unsafe { GetMessageW(&mut msg, None, 0, 0) };
            if ret.0 <= 0 || msg.message == WM_QUIT {
                break;
            }
            if msg.message == WM_APP_SYNC_TRAY {
                on_sync(self);
                continue;
            }
            if msg.message == WM_HOTKEY && msg.wParam.0 as i32 == HOTKEY_TOGGLE_BRUSH_ID {
                let keep_running = on_action(TrayAction::ToggleCanvasBrush, self);
                if !keep_running {
                    return;
                }
                continue;
            }
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

impl Drop for TrayController {
    fn drop(&mut self) {
        unsafe {
            let _ = UnregisterHotKey(None, HOTKEY_TOGGLE_BRUSH_ID);
        }
    }
}

/// Generates a crisp 32x32 procedural aurora orb RGBA icon (no external PNG asset required).
fn build_aurora_tray_icon() -> anyhow::Result<Icon> {
    let size = 32u32;
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);

    for y in 0..size {
        for x in 0..size {
            let nx = (x as f32 + 0.5) / size as f32 * 2.0 - 1.0;
            let ny = (y as f32 + 0.5) / size as f32 * 2.0 - 1.0;
            let r = (nx * nx + ny * ny).sqrt();

            if r > 0.94 {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                let edge_alpha = ((0.94 - r) * 14.0).clamp(0.0, 1.0);
                let wave = (nx * 2.6 + ny * 1.4).sin() * 0.5 + 0.5;
                let glow = (-r * r * 2.4).exp();

                let red = (18.0 + 95.0 * (1.0 - wave) * glow) as u8;
                let green = (60.0 + 185.0 * wave * glow) as u8;
                let blue = (120.0 + 130.0 * glow) as u8;
                let alpha = (edge_alpha * 255.0) as u8;
                rgba.extend_from_slice(&[red, green, blue, alpha]);
            }
        }
    }

    Ok(Icon::from_rgba(rgba, size, size)?)
}
