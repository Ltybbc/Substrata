//! Platform-agnostic Desktop HUD layout, uniform definitions, and state.

use bytemuck::{Pod, Zeroable};
use shared_protocol::config::{CanvasBrushMode, HudConfig, HudWidgetConfig};
pub use shared_protocol::hud_layout::{
    compute_widget_rect_px, compute_widget_rect_uv, hud_widget_visible_on_monitor,
    pixel_pos_to_percent, resolve_hud_overlaps, widget_base_size, widget_config,
    widget_visible_on_monitor, HudWidgetId, HUD_BRUSH_BASE_H, HUD_BRUSH_BASE_W, HUD_CLOCK_BASE_H,
    HUD_CLOCK_BASE_W, HUD_MOOD_WAVE_BASE_H, HUD_MOOD_WAVE_BASE_W, HUD_NOW_PLAYING_BASE_H,
    HUD_NOW_PLAYING_BASE_W, HUD_NOW_PLAYING_EXPANDED_H, HUD_NOW_PLAYING_EXPANDED_W,
    HUD_SCENE_BASE_H, HUD_SCENE_BASE_W, HUD_SPECTRUM_BASE_H, HUD_SPECTRUM_BASE_W,
    HUD_SYSTEM_BASE_H, HUD_SYSTEM_BASE_W, HUD_TOGGLE_BASE_H, HUD_TOGGLE_BASE_W,
};
use shared_protocol::ipc::{AudioMoodState, MediaPlaybackStatus};
use shared_protocol::topology::MonitorRect;

pub const HUD_THUMBNAIL_SIZE: u32 = 64;

/// Local-pixel rectangle inside a HUD card texture (shared by rasterizer and hit-tester).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LocalRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl LocalRect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

// Shared hit-test/render rects for Desktop Brush widget (432 × 92).
pub const BRUSH_BTN_OFF: LocalRect = LocalRect::new(16.0, 38.0, 68.0, 38.0);
pub const BRUSH_BTN_VORTEX: LocalRect = LocalRect::new(90.0, 38.0, 82.0, 38.0);
pub const BRUSH_BTN_REPEL: LocalRect = LocalRect::new(178.0, 38.0, 82.0, 38.0);
pub const BRUSH_BTN_OBSTACLE: LocalRect = LocalRect::new(266.0, 38.0, 74.0, 38.0);
pub const BRUSH_BTN_CLEAR: LocalRect = LocalRect::new(348.0, 38.0, 68.0, 38.0);

// Shared hit-test/render rects for Expanded Now Playing widget (440 × 166).
pub const NP_THUMB_RECT: LocalRect = LocalRect::new(18.0, 18.0, 80.0, 80.0);
pub const NP_BTN_PREV: LocalRect = LocalRect::new(18.0, 114.0, 42.0, 36.0);
pub const NP_BTN_PLAY_PAUSE: LocalRect = LocalRect::new(66.0, 114.0, 48.0, 36.0);
pub const NP_BTN_NEXT: LocalRect = LocalRect::new(120.0, 114.0, 42.0, 36.0);
pub const NP_BTN_VOL_DOWN: LocalRect = LocalRect::new(178.0, 118.0, 26.0, 28.0);
pub const NP_VOL_TRACK: LocalRect = LocalRect::new(210.0, 116.0, 148.0, 32.0);
pub const NP_BTN_VOL_UP: LocalRect = LocalRect::new(364.0, 118.0, 26.0, 28.0);

// Shared hit-test/render rects for Master Control Pill widget (286 × 52).
pub const TOGGLE_BTN_INTERACTIVE: LocalRect = LocalRect::new(6.0, 6.0, 146.0, 40.0);
pub const TOGGLE_BTN_LOCK_POS: LocalRect = LocalRect::new(158.0, 6.0, 122.0, 40.0);

/// Interactive hover target rendered with subtle accent highlight.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HudHoverTarget {
    InteractiveToggle,
    LockPositions,
    BrushOff,
    BrushVortex,
    BrushRepel,
    BrushObstacle,
    BrushClear,
    NpPrev,
    NpPlayPause,
    NpNext,
    NpVolDown,
    NpVolTrack,
    NpVolUp,
}

/// Action triggered by clicking or scrolling on an interactive Desktop HUD widget.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HudHitAction {
    ToggleWidgetsInteractive,
    ToggleLockPositions,
    SetBrushMode(CanvasBrushMode),
    ClearCanvas,
    MediaPrevious,
    MediaPlayPause,
    MediaNext,
    SetSystemVolume(f32),
    AdjustSystemVolume(f32),
}

/// Hit-test result for a screen-space coordinate over Desktop HUD widgets.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HudHitResult {
    pub action: HudHitAction,
    pub hover: HudHoverTarget,
    pub is_volume_slider: bool,
    pub monitor_index: usize,
}

/// 16-byte aligned uniform block shared identically with `hud_overlay.wgsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct HudOverlayUniforms {
    /// `[left, top, width, height]` in normalized screen UV `[0..1]`.
    pub rect_uv: [f32; 4],
    pub accent_primary: [f32; 4],
    pub accent_secondary: [f32; 4],
    pub opacity: f32,
    /// `0` = RGBA texture widget, `1` = GPU Mini-Spectrum, `2` = Mood & Live Waveform card.
    pub mode: u32,
    pub bar_count: u32,
    pub time_sec: f32,
    pub spectrum: [[f32; 4]; 16],
}

/// Live Music Mood state mirrored from `core-daemon` for the `mood_wave` Desktop HUD widget.
#[derive(Debug, Clone, PartialEq)]
pub struct HudMoodState {
    pub state: AudioMoodState,
    pub mood_index: Option<u16>,
    pub confidence: f32,
    pub palette: [[f32; 4]; 4],
}

impl Default for HudMoodState {
    fn default() -> Self {
        Self {
            state: AudioMoodState::Disabled,
            mood_index: None,
            confidence: 0.0,
            palette: [
                [0.02, 0.04, 0.09, 1.0],
                [0.08, 0.56, 0.62, 1.0],
                [0.24, 0.85, 0.64, 1.0],
                [0.54, 0.36, 0.92, 1.0],
            ],
        }
    }
}

/// Compact Now Playing metadata mirrored to the renderer for the Desktop HUD card.
#[derive(Debug, Clone, PartialEq)]
pub struct HudNowPlayingState {
    pub available: bool,
    pub title: String,
    pub artist: String,
    pub status: MediaPlaybackStatus,
    pub accent_color: Option<[f32; 4]>,
    pub thumbnail_rgba: Option<Vec<u8>>,
    pub system_volume: f32,
}

impl Default for HudNowPlayingState {
    fn default() -> Self {
        Self {
            available: false,
            title: String::new(),
            artist: String::new(),
            status: MediaPlaybackStatus::Stopped,
            accent_color: None,
            thumbnail_rgba: None,
            system_volume: 1.0,
        }
    }
}

/// Compact Scene & Atmosphere metadata mirrored to the renderer for the HUD badge widget.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HudSceneInfoState {
    pub preset_id: String,
    pub preset_name: String,
    pub active_voices: usize,
}

fn screen_to_widget_local_px(
    screen_x: i32,
    screen_y: i32,
    mon: &MonitorRect,
    base_w: u32,
    base_h: u32,
    cfg: &HudWidgetConfig,
) -> Option<(f32, f32)> {
    let rect_uv = compute_widget_rect_uv(mon.width, mon.height, base_w, base_h, cfg);
    let sw = mon.width.max(1) as f32;
    let sh = mon.height.max(1) as f32;
    let lx = (screen_x - mon.x) as f32;
    let ly = (screen_y - mon.y) as f32;
    let rx = rect_uv[0] * sw;
    let ry = rect_uv[1] * sh;
    let rw = rect_uv[2] * sw;
    let rh = rect_uv[3] * sh;
    if lx < rx || lx > rx + rw || ly < ry || ly > ry + rh || rw <= 1.0 || rh <= 1.0 {
        return None;
    }
    Some((
        ((lx - rx) / rw) * base_w as f32,
        ((ly - ry) / rh) * base_h as f32,
    ))
}

/// Computes the normalized volume (`0.0..=1.0`) along the expanded Now Playing slider track
/// for a screen-space cursor X coordinate.
pub fn volume_from_screen_x(
    screen_x: i32,
    mon: &MonitorRect,
    cfg: &HudWidgetConfig,
) -> f32 {
    let rect_uv = compute_widget_rect_uv(
        mon.width,
        mon.height,
        HUD_NOW_PLAYING_EXPANDED_W,
        HUD_NOW_PLAYING_EXPANDED_H,
        cfg,
    );
    let sw = mon.width.max(1) as f32;
    let rx = rect_uv[0] * sw;
    let rw = (rect_uv[2] * sw).max(1.0);
    let local_x = (((screen_x - mon.x) as f32 - rx) / rw) * HUD_NOW_PLAYING_EXPANDED_W as f32;
    ((local_x - (NP_VOL_TRACK.x + 8.0)) / (NP_VOL_TRACK.w - 16.0)).clamp(0.0, 1.0)
}

/// Returns `true` when `(screen_x, screen_y)` lies anywhere over an active interactive HUD card
/// or (when unlocked) over any visible draggable Desktop HUD widget.
pub fn cursor_over_interactive_hud_surface(
    screen_x: i32,
    screen_y: i32,
    monitors: &[MonitorRect],
    hud: &HudConfig,
) -> bool {
    if !hud.lock_positions && hit_test_draggable_widget(screen_x, screen_y, monitors, hud).is_some()
    {
        return true;
    }
    let show_toggle_any = hud.interactive_toggle.enabled || hud.needs_toggle_pill();
    for mon in monitors {
        if show_toggle_any
            && widget_visible_on_monitor(
                &HudWidgetConfig {
                    enabled: true,
                    ..hud.interactive_toggle.clone()
                },
                mon.index,
                mon.is_primary,
            )
            && screen_to_widget_local_px(
                screen_x,
                screen_y,
                mon,
                HUD_TOGGLE_BASE_W,
                HUD_TOGGLE_BASE_H,
                &hud.interactive_toggle,
            )
            .is_some()
        {
            return true;
        }
        if !hud.widgets_interactive {
            continue;
        }
        if widget_visible_on_monitor(&hud.brush_controls, mon.index, mon.is_primary)
            && screen_to_widget_local_px(
                screen_x,
                screen_y,
                mon,
                HUD_BRUSH_BASE_W,
                HUD_BRUSH_BASE_H,
                &hud.brush_controls,
            )
            .is_some()
        {
            return true;
        }
        if hud.now_playing_expanded
            && widget_visible_on_monitor(&hud.now_playing, mon.index, mon.is_primary)
            && screen_to_widget_local_px(
                screen_x,
                screen_y,
                mon,
                HUD_NOW_PLAYING_EXPANDED_W,
                HUD_NOW_PLAYING_EXPANDED_H,
                &hud.now_playing,
            )
            .is_some()
        {
            return true;
        }
    }
    false
}

/// Returns `(widget_id, monitor_index, grab_offset_x_px, grab_offset_y_px)` for the topmost
/// visible Desktop HUD widget under `(screen_x, screen_y)`, or `None` if locked or empty.
pub fn hit_test_draggable_widget(
    screen_x: i32,
    screen_y: i32,
    monitors: &[MonitorRect],
    hud: &HudConfig,
) -> Option<(HudWidgetId, usize, f32, f32)> {
    if hud.lock_positions {
        return None;
    }
    const ORDER: [HudWidgetId; 8] = [
        HudWidgetId::InteractiveToggle,
        HudWidgetId::BrushControls,
        HudWidgetId::MoodWave,
        HudWidgetId::SceneBadge,
        HudWidgetId::SystemMonitor,
        HudWidgetId::MiniSpectrum,
        HudWidgetId::NowPlaying,
        HudWidgetId::Clock,
    ];
    for mon in monitors {
        let lx = (screen_x - mon.x) as f32;
        let ly = (screen_y - mon.y) as f32;
        for id in ORDER {
            if !hud_widget_visible_on_monitor(hud, id, mon.index, mon.is_primary) {
                continue;
            }
            let (bw, bh) = widget_base_size(id, hud);
            let cfg = widget_config(hud, id);
            let r = compute_widget_rect_px(mon.width, mon.height, bw, bh, cfg);
            if lx >= r.x && lx <= r.x + r.w && ly >= r.y && ly <= r.y + r.h {
                return Some((id, mon.index, lx - r.x, ly - r.y));
            }
        }
    }
    None
}

/// Pure hit-tester for all clickable buttons and sliders across Desktop HUD widgets.
pub fn hit_test_hud(
    screen_x: i32,
    screen_y: i32,
    monitors: &[MonitorRect],
    hud: &HudConfig,
) -> Option<HudHitResult> {
    let show_toggle_any = hud.interactive_toggle.enabled || hud.needs_toggle_pill();
    for mon in monitors {
        // 1. Master Control Pill (Interactive Toggle + Lock Positions) is ALWAYS clickable.
        if show_toggle_any
            && widget_visible_on_monitor(
                &HudWidgetConfig {
                    enabled: true,
                    ..hud.interactive_toggle.clone()
                },
                mon.index,
                mon.is_primary,
            )
        {
            if let Some((lx, ly)) = screen_to_widget_local_px(
                screen_x,
                screen_y,
                mon,
                HUD_TOGGLE_BASE_W,
                HUD_TOGGLE_BASE_H,
                &hud.interactive_toggle,
            ) {
                if TOGGLE_BTN_LOCK_POS.contains(lx, ly) {
                    return Some(HudHitResult {
                        action: HudHitAction::ToggleLockPositions,
                        hover: HudHoverTarget::LockPositions,
                        is_volume_slider: false,
                        monitor_index: mon.index,
                    });
                }
                return Some(HudHitResult {
                    action: HudHitAction::ToggleWidgetsInteractive,
                    hover: HudHoverTarget::InteractiveToggle,
                    is_volume_slider: false,
                    monitor_index: mon.index,
                });
            }
        }

        if !hud.widgets_interactive {
            continue;
        }

        // 2. Desktop Brush Controls widget.
        if widget_visible_on_monitor(&hud.brush_controls, mon.index, mon.is_primary) {
            if let Some((lx, ly)) = screen_to_widget_local_px(
                screen_x,
                screen_y,
                mon,
                HUD_BRUSH_BASE_W,
                HUD_BRUSH_BASE_H,
                &hud.brush_controls,
            ) {
                if BRUSH_BTN_OFF.contains(lx, ly) {
                    return Some(HudHitResult {
                        action: HudHitAction::SetBrushMode(CanvasBrushMode::Off),
                        hover: HudHoverTarget::BrushOff,
                        is_volume_slider: false,
                        monitor_index: mon.index,
                    });
                }
                if BRUSH_BTN_VORTEX.contains(lx, ly) {
                    return Some(HudHitResult {
                        action: HudHitAction::SetBrushMode(CanvasBrushMode::Vortex),
                        hover: HudHoverTarget::BrushVortex,
                        is_volume_slider: false,
                        monitor_index: mon.index,
                    });
                }
                if BRUSH_BTN_REPEL.contains(lx, ly) {
                    return Some(HudHitResult {
                        action: HudHitAction::SetBrushMode(CanvasBrushMode::Repel),
                        hover: HudHoverTarget::BrushRepel,
                        is_volume_slider: false,
                        monitor_index: mon.index,
                    });
                }
                if BRUSH_BTN_OBSTACLE.contains(lx, ly) {
                    return Some(HudHitResult {
                        action: HudHitAction::SetBrushMode(CanvasBrushMode::Obstacle),
                        hover: HudHoverTarget::BrushObstacle,
                        is_volume_slider: false,
                        monitor_index: mon.index,
                    });
                }
                if BRUSH_BTN_CLEAR.contains(lx, ly) {
                    return Some(HudHitResult {
                        action: HudHitAction::ClearCanvas,
                        hover: HudHoverTarget::BrushClear,
                        is_volume_slider: false,
                        monitor_index: mon.index,
                    });
                }
            }
        }

        // 3. Expanded Now Playing (SMTC) widget.
        if hud.now_playing_expanded
            && widget_visible_on_monitor(&hud.now_playing, mon.index, mon.is_primary)
        {
            if let Some((lx, ly)) = screen_to_widget_local_px(
                screen_x,
                screen_y,
                mon,
                HUD_NOW_PLAYING_EXPANDED_W,
                HUD_NOW_PLAYING_EXPANDED_H,
                &hud.now_playing,
            ) {
                if NP_BTN_PREV.contains(lx, ly) {
                    return Some(HudHitResult {
                        action: HudHitAction::MediaPrevious,
                        hover: HudHoverTarget::NpPrev,
                        is_volume_slider: false,
                        monitor_index: mon.index,
                    });
                }
                if NP_BTN_PLAY_PAUSE.contains(lx, ly) {
                    return Some(HudHitResult {
                        action: HudHitAction::MediaPlayPause,
                        hover: HudHoverTarget::NpPlayPause,
                        is_volume_slider: false,
                        monitor_index: mon.index,
                    });
                }
                if NP_BTN_NEXT.contains(lx, ly) {
                    return Some(HudHitResult {
                        action: HudHitAction::MediaNext,
                        hover: HudHoverTarget::NpNext,
                        is_volume_slider: false,
                        monitor_index: mon.index,
                    });
                }
                if NP_BTN_VOL_DOWN.contains(lx, ly) {
                    return Some(HudHitResult {
                        action: HudHitAction::AdjustSystemVolume(-0.08),
                        hover: HudHoverTarget::NpVolDown,
                        is_volume_slider: false,
                        monitor_index: mon.index,
                    });
                }
                if NP_VOL_TRACK.contains(lx, ly) {
                    let vol = ((lx - (NP_VOL_TRACK.x + 8.0)) / (NP_VOL_TRACK.w - 16.0))
                        .clamp(0.0, 1.0);
                    return Some(HudHitResult {
                        action: HudHitAction::SetSystemVolume(vol),
                        hover: HudHoverTarget::NpVolTrack,
                        is_volume_slider: true,
                        monitor_index: mon.index,
                    });
                }
                if NP_BTN_VOL_UP.contains(lx, ly) {
                    return Some(HudHitResult {
                        action: HudHitAction::AdjustSystemVolume(0.08),
                        hover: HudHoverTarget::NpVolUp,
                        is_volume_slider: false,
                        monitor_index: mon.index,
                    });
                }
            }
        }
    }
    None
}

/// Returns `true` when `(screen_x, screen_y)` hovers over the expanded Now Playing volume region.
pub fn is_over_now_playing_volume(
    screen_x: i32,
    screen_y: i32,
    monitors: &[MonitorRect],
    hud: &HudConfig,
) -> bool {
    if !hud.widgets_interactive || !hud.now_playing.enabled || !hud.now_playing_expanded {
        return false;
    }
    for mon in monitors {
        if !widget_visible_on_monitor(&hud.now_playing, mon.index, mon.is_primary) {
            continue;
        }
        if let Some((lx, ly)) = screen_to_widget_local_px(
            screen_x,
            screen_y,
            mon,
            HUD_NOW_PLAYING_EXPANDED_W,
            HUD_NOW_PLAYING_EXPANDED_H,
            &hud.now_playing,
        ) {
            if ly >= 104.0 && lx >= 170.0 {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hud_uniforms_alignment_matches_wgsl() {
        assert_eq!(std::mem::size_of::<HudOverlayUniforms>() % 16, 0);
        assert_eq!(std::mem::size_of::<HudOverlayUniforms>(), 320);
    }

    #[test]
    fn widget_rect_stays_inside_screen_bounds() {
        for (xp, yp, sc) in [
            (0.0, 0.0, 1.0),
            (100.0, 100.0, 1.8),
            (50.0, 50.0, 2.0),
            (-10.0, 120.0, 0.5),
        ] {
            let cfg = HudWidgetConfig {
                enabled: true,
                monitor_index: None,
                x_percent: xp,
                y_percent: yp,
                scale: sc,
                opacity: 0.9,
            };
            let [l, t, w, h] = compute_widget_rect_uv(1920, 1080, 460, 150, &cfg);
            assert!(l >= 0.0 && t >= 0.0, "negative origin: {l}, {t}");
            assert!(l + w <= 1.0001 && t + h <= 1.0001, "overflowed bounds: {l}+{w}, {t}+{h}");
            assert!(w > 0.0 && h > 0.0);
        }
    }

    #[test]
    fn widget_monitor_visibility_resolves_primary_and_explicit() {
        let mut cfg = HudWidgetConfig {
            enabled: false,
            monitor_index: None,
            ..HudWidgetConfig::default()
        };
        assert!(!widget_visible_on_monitor(&cfg, 0, true));

        cfg.enabled = true;
        assert!(widget_visible_on_monitor(&cfg, 0, true));
        assert!(!widget_visible_on_monitor(&cfg, 1, false));

        cfg.monitor_index = Some(1);
        assert!(!widget_visible_on_monitor(&cfg, 0, true));
        assert!(widget_visible_on_monitor(&cfg, 1, false));
    }

    #[test]
    fn hit_test_covers_master_toggle_brush_buttons_and_expanded_np() {
        let mon = MonitorRect {
            index: 0,
            name: "M0".into(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            dpi_scale: 1.0,
            is_primary: true,
        };
        let mut hud = HudConfig::default();
        hud.brush_controls = HudWidgetConfig {
            enabled: true,
            monitor_index: Some(0),
            x_percent: 0.0,
            y_percent: 0.0,
            scale: 1.0,
            opacity: 0.9,
        };
        hud.interactive_toggle = HudWidgetConfig {
            enabled: true,
            monitor_index: Some(0),
            x_percent: 100.0,
            y_percent: 0.0,
            scale: 1.0,
            opacity: 0.9,
        };
        hud.now_playing = HudWidgetConfig {
            enabled: true,
            monitor_index: Some(0),
            x_percent: 0.0,
            y_percent: 100.0,
            scale: 1.0,
            opacity: 0.9,
        };
        hud.now_playing_expanded = true;
        hud.widgets_interactive = true;

        let local_to_screen = |base_w: u32, base_h: u32, cfg: &HudWidgetConfig, r: LocalRect| {
            let uv = compute_widget_rect_uv(mon.width, mon.height, base_w, base_h, cfg);
            let sx = uv[0] * mon.width as f32 + r.x + r.w * 0.5;
            let sy = uv[1] * mon.height as f32 + r.y + r.h * 0.5;
            (sx.round() as i32, sy.round() as i32)
        };

        // Test all 5 Brush buttons.
        for (rect, expected) in [
            (BRUSH_BTN_OFF, HudHitAction::SetBrushMode(CanvasBrushMode::Off)),
            (BRUSH_BTN_VORTEX, HudHitAction::SetBrushMode(CanvasBrushMode::Vortex)),
            (BRUSH_BTN_REPEL, HudHitAction::SetBrushMode(CanvasBrushMode::Repel)),
            (BRUSH_BTN_OBSTACLE, HudHitAction::SetBrushMode(CanvasBrushMode::Obstacle)),
            (BRUSH_BTN_CLEAR, HudHitAction::ClearCanvas),
        ] {
            let (sx, sy) =
                local_to_screen(HUD_BRUSH_BASE_W, HUD_BRUSH_BASE_H, &hud.brush_controls, rect);
            let hit = hit_test_hud(sx, sy, std::slice::from_ref(&mon), &hud)
                .expect("should hit brush button");
            assert_eq!(hit.action, expected);
        }

        // Test expanded Now Playing transport & volume buttons.
        for (rect, expected) in [
            (NP_BTN_PREV, HudHitAction::MediaPrevious),
            (NP_BTN_PLAY_PAUSE, HudHitAction::MediaPlayPause),
            (NP_BTN_NEXT, HudHitAction::MediaNext),
        ] {
            let (sx, sy) = local_to_screen(
                HUD_NOW_PLAYING_EXPANDED_W,
                HUD_NOW_PLAYING_EXPANDED_H,
                &hud.now_playing,
                rect,
            );
            let hit = hit_test_hud(sx, sy, std::slice::from_ref(&mon), &hud)
                .expect("should hit media button");
            assert_eq!(hit.action, expected);
        }

        let (vsx, vsy) = local_to_screen(
            HUD_NOW_PLAYING_EXPANDED_W,
            HUD_NOW_PLAYING_EXPANDED_H,
            &hud.now_playing,
            NP_VOL_TRACK,
        );
        let vhit = hit_test_hud(vsx, vsy, std::slice::from_ref(&mon), &hud)
            .expect("should hit volume slider");
        assert!(vhit.is_volume_slider);
        if let HudHitAction::SetSystemVolume(v) = vhit.action {
            assert!((v - 0.5).abs() < 0.05, "expected ~0.5, got {v}");
        } else {
            panic!("expected SetSystemVolume");
        }

        // When widgets_interactive is false, Brush & Now Playing become click-through,
        // while the Master Interactive Toggle REMAINS clickable!
        hud.widgets_interactive = false;
        let (bx, by) = local_to_screen(
            HUD_BRUSH_BASE_W,
            HUD_BRUSH_BASE_H,
            &hud.brush_controls,
            BRUSH_BTN_VORTEX,
        );
        assert!(hit_test_hud(bx, by, std::slice::from_ref(&mon), &hud).is_none());
        assert!(!cursor_over_interactive_hud_surface(bx, by, std::slice::from_ref(&mon), &hud));

        let (tx, ty) = local_to_screen(
            HUD_TOGGLE_BASE_W,
            HUD_TOGGLE_BASE_H,
            &hud.interactive_toggle,
            TOGGLE_BTN_INTERACTIVE,
        );
        let thit = hit_test_hud(tx, ty, std::slice::from_ref(&mon), &hud)
            .expect("master toggle must always be clickable");
        assert_eq!(thit.action, HudHitAction::ToggleWidgetsInteractive);
        assert!(cursor_over_interactive_hud_surface(tx, ty, std::slice::from_ref(&mon), &hud));

        let (lx, ly) = local_to_screen(
            HUD_TOGGLE_BASE_W,
            HUD_TOGGLE_BASE_H,
            &hud.interactive_toggle,
            TOGGLE_BTN_LOCK_POS,
        );
        let lhit = hit_test_hud(lx, ly, std::slice::from_ref(&mon), &hud)
            .expect("lock positions toggle must always be clickable");
        assert_eq!(lhit.action, HudHitAction::ToggleLockPositions);

        // Test desktop dragging lock/unlock behavior on mood_wave widget.
        hud.mood_wave = HudWidgetConfig {
            enabled: true,
            monitor_index: Some(0),
            x_percent: 50.0,
            y_percent: 50.0,
            scale: 1.0,
            opacity: 0.9,
        };
        let (mx, my) = local_to_screen(
            HUD_MOOD_WAVE_BASE_W,
            HUD_MOOD_WAVE_BASE_H,
            &hud.mood_wave,
            LocalRect::new(20.0, 20.0, 100.0, 60.0),
        );
        hud.lock_positions = true;
        assert!(hit_test_draggable_widget(mx, my, std::slice::from_ref(&mon), &hud).is_none());

        hud.lock_positions = false;
        let (drag_id, drag_mon, _, _) =
            hit_test_draggable_widget(mx, my, std::slice::from_ref(&mon), &hud)
                .expect("unlocked widget must be draggable");
        assert_eq!(drag_id, HudWidgetId::MoodWave);
        assert_eq!(drag_mon, 0);
    }
}
