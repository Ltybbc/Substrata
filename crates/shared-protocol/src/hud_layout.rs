//! Single source of truth for Desktop HUD widget dimensions, screen placement math,
//! and deterministic anti-overlap collision resolution.

use crate::config::{HudConfig, HudWidgetConfig};
use crate::topology::MonitorRect;

pub const HUD_CLOCK_BASE_W: u32 = 460;
pub const HUD_CLOCK_BASE_H: u32 = 150;
pub const HUD_NOW_PLAYING_BASE_W: u32 = 440;
pub const HUD_NOW_PLAYING_BASE_H: u32 = 104;
pub const HUD_NOW_PLAYING_EXPANDED_W: u32 = 440;
pub const HUD_NOW_PLAYING_EXPANDED_H: u32 = 166;
pub const HUD_SPECTRUM_BASE_W: u32 = 460;
pub const HUD_SPECTRUM_BASE_H: u32 = 96;
pub const HUD_SYSTEM_BASE_W: u32 = 320;
pub const HUD_SYSTEM_BASE_H: u32 = 104;
pub const HUD_SCENE_BASE_W: u32 = 380;
pub const HUD_SCENE_BASE_H: u32 = 104;
pub const HUD_BRUSH_BASE_W: u32 = 432;
pub const HUD_BRUSH_BASE_H: u32 = 92;
pub const HUD_TOGGLE_BASE_W: u32 = 286;
pub const HUD_TOGGLE_BASE_H: u32 = 52;
pub const HUD_MOOD_WAVE_BASE_W: u32 = 440;
pub const HUD_MOOD_WAVE_BASE_H: u32 = 124;
pub const HUD_WIDGET_GAP_PX: f32 = 12.0;

/// Identifier for every Desktop HUD widget.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HudWidgetId {
    Clock,
    NowPlaying,
    MiniSpectrum,
    SystemMonitor,
    SceneBadge,
    BrushControls,
    InteractiveToggle,
    MoodWave,
}

impl HudWidgetId {
    pub const ALL: [HudWidgetId; 8] = [
        Self::Clock,
        Self::NowPlaying,
        Self::MiniSpectrum,
        Self::SystemMonitor,
        Self::SceneBadge,
        Self::BrushControls,
        Self::InteractiveToggle,
        Self::MoodWave,
    ];

    pub const fn as_index(self) -> usize {
        match self {
            Self::Clock => 0,
            Self::NowPlaying => 1,
            Self::MiniSpectrum => 2,
            Self::SystemMonitor => 3,
            Self::SceneBadge => 4,
            Self::BrushControls => 5,
            Self::InteractiveToggle => 6,
            Self::MoodWave => 7,
        }
    }
}

/// Axis-aligned rectangle in monitor-local physical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PixelRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl PixelRect {
    pub fn overlaps_with_gap(self, other: PixelRect, gap: f32) -> bool {
        self.x < other.x + other.w + gap
            && self.x + self.w + gap > other.x
            && self.y < other.y + other.h + gap
            && self.y + self.h + gap > other.y
    }

    pub fn overlap_area_with_gap(self, other: PixelRect, gap: f32) -> f32 {
        let ox = (self.x + self.w + gap).min(other.x + other.w) - self.x.max(other.x - gap);
        let oy = (self.y + self.h + gap).min(other.y + other.h) - self.y.max(other.y - gap);
        if ox > 0.0 && oy > 0.0 {
            ox * oy
        } else {
            0.0
        }
    }
}

/// Returns an immutable reference to a widget's configuration inside [`HudConfig`].
pub fn widget_config(hud: &HudConfig, id: HudWidgetId) -> &HudWidgetConfig {
    match id {
        HudWidgetId::Clock => &hud.clock,
        HudWidgetId::NowPlaying => &hud.now_playing,
        HudWidgetId::MiniSpectrum => &hud.mini_spectrum,
        HudWidgetId::SystemMonitor => &hud.system_monitor,
        HudWidgetId::SceneBadge => &hud.scene_badge,
        HudWidgetId::BrushControls => &hud.brush_controls,
        HudWidgetId::InteractiveToggle => &hud.interactive_toggle,
        HudWidgetId::MoodWave => &hud.mood_wave,
    }
}

/// Returns a mutable reference to a widget's configuration inside [`HudConfig`].
pub fn widget_config_mut(hud: &mut HudConfig, id: HudWidgetId) -> &mut HudWidgetConfig {
    match id {
        HudWidgetId::Clock => &mut hud.clock,
        HudWidgetId::NowPlaying => &mut hud.now_playing,
        HudWidgetId::MiniSpectrum => &mut hud.mini_spectrum,
        HudWidgetId::SystemMonitor => &mut hud.system_monitor,
        HudWidgetId::SceneBadge => &mut hud.scene_badge,
        HudWidgetId::BrushControls => &mut hud.brush_controls,
        HudWidgetId::InteractiveToggle => &mut hud.interactive_toggle,
        HudWidgetId::MoodWave => &mut hud.mood_wave,
    }
}

/// Returns `(base_width, base_height)` in logical pixels for `id`, accounting for `now_playing_expanded`.
pub fn widget_base_size(id: HudWidgetId, hud: &HudConfig) -> (u32, u32) {
    match id {
        HudWidgetId::Clock => (HUD_CLOCK_BASE_W, HUD_CLOCK_BASE_H),
        HudWidgetId::NowPlaying => {
            if hud.now_playing_expanded {
                (HUD_NOW_PLAYING_EXPANDED_W, HUD_NOW_PLAYING_EXPANDED_H)
            } else {
                (HUD_NOW_PLAYING_BASE_W, HUD_NOW_PLAYING_BASE_H)
            }
        }
        HudWidgetId::MiniSpectrum => (HUD_SPECTRUM_BASE_W, HUD_SPECTRUM_BASE_H),
        HudWidgetId::SystemMonitor => (HUD_SYSTEM_BASE_W, HUD_SYSTEM_BASE_H),
        HudWidgetId::SceneBadge => (HUD_SCENE_BASE_W, HUD_SCENE_BASE_H),
        HudWidgetId::BrushControls => (HUD_BRUSH_BASE_W, HUD_BRUSH_BASE_H),
        HudWidgetId::InteractiveToggle => (HUD_TOGGLE_BASE_W, HUD_TOGGLE_BASE_H),
        HudWidgetId::MoodWave => (HUD_MOOD_WAVE_BASE_W, HUD_MOOD_WAVE_BASE_H),
    }
}

/// Returns whether a raw [`HudWidgetConfig`] should render on `monitor_index`.
pub fn widget_visible_on_monitor(
    cfg: &HudWidgetConfig,
    monitor_index: usize,
    is_primary: bool,
) -> bool {
    if !cfg.enabled {
        return false;
    }
    match cfg.monitor_index {
        Some(target) => target == monitor_index,
        None => is_primary || monitor_index == 0,
    }
}

/// Returns whether widget `id` is visible on `monitor_index` (honoring mandatory toggle pill rules).
pub fn hud_widget_visible_on_monitor(
    hud: &HudConfig,
    id: HudWidgetId,
    monitor_index: usize,
    is_primary: bool,
) -> bool {
    if id == HudWidgetId::InteractiveToggle {
        let show = hud.interactive_toggle.enabled || hud.needs_toggle_pill();
        if !show {
            return false;
        }
        return match hud.interactive_toggle.monitor_index {
            Some(target) => target == monitor_index,
            None => is_primary || monitor_index == 0,
        };
    }
    widget_visible_on_monitor(widget_config(hud, id), monitor_index, is_primary)
}

fn screen_margin(sw: f32, sh: f32) -> f32 {
    18.0f32.min(sw * 0.05).min(sh * 0.05)
}

/// Computes the widget rectangle in monitor-local pixels, clamped inside safe margins.
pub fn compute_widget_rect_px(
    screen_w: u32,
    screen_h: u32,
    base_w: u32,
    base_h: u32,
    cfg: &HudWidgetConfig,
) -> PixelRect {
    let sw = screen_w.max(1) as f32;
    let sh = screen_h.max(1) as f32;
    let scale = cfg.scale.clamp(0.5, 2.0);
    let margin = screen_margin(sw, sh);

    let max_w = (sw - margin * 2.0).max(16.0);
    let max_h = (sh - margin * 2.0).max(16.0);
    let w = (base_w as f32 * scale).min(max_w);
    let h = (base_h as f32 * scale).min(max_h);

    let avail_x = (sw - w - margin * 2.0).max(0.0);
    let avail_y = (sh - h - margin * 2.0).max(0.0);
    let x = margin + avail_x * (cfg.x_percent.clamp(0.0, 100.0) / 100.0);
    let y = margin + avail_y * (cfg.y_percent.clamp(0.0, 100.0) / 100.0);

    PixelRect { x, y, w, h }
}

/// Computes `[left, top, width, height]` in normalized `[0..1]` screen UV, clamped inside margins.
pub fn compute_widget_rect_uv(
    screen_w: u32,
    screen_h: u32,
    base_w: u32,
    base_h: u32,
    cfg: &HudWidgetConfig,
) -> [f32; 4] {
    let sw = screen_w.max(1) as f32;
    let sh = screen_h.max(1) as f32;
    let r = compute_widget_rect_px(screen_w, screen_h, base_w, base_h, cfg);
    [r.x / sw, r.y / sh, r.w / sw, r.h / sh]
}

/// Converts a clamped monitor-local pixel top-left coordinate back to `(x_percent, y_percent)`.
pub fn pixel_pos_to_percent(
    screen_w: u32,
    screen_h: u32,
    w: f32,
    h: f32,
    x: f32,
    y: f32,
) -> (f32, f32) {
    let sw = screen_w.max(1) as f32;
    let sh = screen_h.max(1) as f32;
    let margin = screen_margin(sw, sh);
    let avail_x = (sw - w - margin * 2.0).max(0.0);
    let avail_y = (sh - h - margin * 2.0).max(0.0);

    let xp = if avail_x > 1e-4 {
        ((x - margin) / avail_x * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    };
    let yp = if avail_y > 1e-4 {
        ((y - margin) / avail_y * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    };
    (xp, yp)
}

#[derive(Clone, Copy)]
struct PlacedWidget {
    id: HudWidgetId,
    rect: PixelRect,
}

fn clamp_rect_to_bounds(r: PixelRect, min_x: f32, min_y: f32, max_x: f32, max_y: f32) -> PixelRect {
    PixelRect {
        x: r.x.clamp(min_x, (max_x - r.w).max(min_x)),
        y: r.y.clamp(min_y, (max_y - r.h).max(min_y)),
        w: r.w,
        h: r.h,
    }
}

fn count_conflicts(items: &[PlacedWidget], target_idx: usize, gap: f32) -> usize {
    let tr = items[target_idx].rect;
    items
        .iter()
        .enumerate()
        .filter(|&(i, other)| i != target_idx && tr.overlaps_with_gap(other.rect, gap))
        .count()
}

fn find_nearest_free_position(
    items: &[PlacedWidget],
    mover_idx: usize,
    obstacle: PixelRect,
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
    gap: f32,
) -> PixelRect {
    let cur = items[mover_idx].rect;
    // Direct cardinal ejection candidates around the obstacle (Above, Below, Left, Right).
    let raw_candidates = [
        (cur.x, obstacle.y - gap - cur.h),
        (cur.x, obstacle.y + obstacle.h + gap),
        (obstacle.x - gap - cur.w, cur.y),
        (obstacle.x + obstacle.w + gap, cur.y),
    ];

    let mut best: Option<(usize, f32, PixelRect)> = None;
    for (cx, cy) in raw_candidates {
        let cand = clamp_rect_to_bounds(
            PixelRect {
                x: cx,
                y: cy,
                w: cur.w,
                h: cur.h,
            },
            min_x,
            min_y,
            max_x,
            max_y,
        );
        let conflicts = items
            .iter()
            .enumerate()
            .filter(|&(i, other)| i != mover_idx && cand.overlaps_with_gap(other.rect, gap))
            .count();
        let dist = (cand.x - cur.x).hypot(cand.y - cur.y);
        let replace = match best {
            None => true,
            Some((b_conf, b_dist, _)) => {
                conflicts < b_conf || (conflicts == b_conf && dist < b_dist)
            }
        };
        if replace {
            best = Some((conflicts, dist, cand));
        }
    }

    if let Some((0, _, cand)) = best {
        return cand;
    }

    // Fallback: deterministic spiral search for the nearest completely free slot on screen.
    let step_x = 36.0f32;
    let step_y = 32.0f32;
    let max_rings = 24i32;
    let mut best_free: Option<(f32, PixelRect)> = None;

    for ring in 1..=max_rings {
        for dy in -ring..=ring {
            for dx in -ring..=ring {
                if dx.abs() != ring && dy.abs() != ring {
                    continue;
                }
                let cand = clamp_rect_to_bounds(
                    PixelRect {
                        x: cur.x + dx as f32 * step_x,
                        y: cur.y + dy as f32 * step_y,
                        w: cur.w,
                        h: cur.h,
                    },
                    min_x,
                    min_y,
                    max_x,
                    max_y,
                );
                let hits = items
                    .iter()
                    .enumerate()
                    .any(|(i, other)| i != mover_idx && cand.overlaps_with_gap(other.rect, gap));
                if !hits {
                    let dist = (cand.x - cur.x).hypot(cand.y - cur.y);
                    if best_free.map(|(bd, _)| dist < bd).unwrap_or(true) {
                        best_free = Some((dist, cand));
                    }
                }
            }
        }
        if let Some((_, cand)) = best_free {
            return cand;
        }
    }

    best.map(|(_, _, cand)| cand).unwrap_or(cur)
}

/// Deterministically resolves all overlapping visible Desktop HUD widgets inside monitor bounds.
///
/// When `anchor` is `Some(id)`, that widget stays put while neighbors slide aside cleanly.
/// Returns `true` if any widget position was modified.
pub fn resolve_hud_overlaps(
    hud: &mut HudConfig,
    monitors: &[MonitorRect],
    anchor: Option<HudWidgetId>,
) -> bool {
    if !hud.prevent_overlap {
        return false;
    }

    let fallback = [MonitorRect {
        index: 0,
        name: "DEFAULT".to_string(),
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
        dpi_scale: 1.0,
        is_primary: true,
    }];
    let mon_list = if monitors.is_empty() {
        &fallback[..]
    } else {
        monitors
    };

    let mut any_changed = false;

    for mon in mon_list {
        let sw = mon.width.max(1) as f32;
        let sh = mon.height.max(1) as f32;
        let margin = screen_margin(sw, sh);
        let min_x = margin;
        let min_y = margin;
        let max_x = sw - margin;
        let max_y = sh - margin;

        let mut placed: Vec<PlacedWidget> = Vec::new();
        for id in HudWidgetId::ALL {
            if !hud_widget_visible_on_monitor(hud, id, mon.index, mon.is_primary) {
                continue;
            }
            let (bw, bh) = widget_base_size(id, hud);
            let cfg = widget_config(hud, id);
            placed.push(PlacedWidget {
                id,
                rect: compute_widget_rect_px(mon.width, mon.height, bw, bh, cfg),
            });
        }

        if placed.len() < 2 {
            continue;
        }

        let original_rects: Vec<PixelRect> = placed.iter().map(|p| p.rect).collect();
        let gap = HUD_WIDGET_GAP_PX;

        for _pass in 0..32 {
            let mut moved_in_pass = false;
            for i in 0..placed.len() {
                for j in (i + 1)..placed.len() {
                    if !placed[i].rect.overlaps_with_gap(placed[j].rect, gap) {
                        continue;
                    }
                    // Prefer moving the non-anchor widget so dragged or newly expanded widgets hold ground.
                    let (mover_idx, obstacle_idx) = if anchor == Some(placed[i].id) {
                        (j, i)
                    } else if anchor == Some(placed[j].id) {
                        (i, j)
                    } else {
                        (j, i)
                    };

                    let obstacle_rect = placed[obstacle_idx].rect;
                    let moved_rect = find_nearest_free_position(
                        &placed,
                        mover_idx,
                        obstacle_rect,
                        min_x,
                        min_y,
                        max_x,
                        max_y,
                        gap,
                    );
                    if (moved_rect.x - placed[mover_idx].rect.x).abs() > 0.25
                        || (moved_rect.y - placed[mover_idx].rect.y).abs() > 0.25
                    {
                        placed[mover_idx].rect = moved_rect;
                        moved_in_pass = true;
                    } else if anchor.is_none()
                        || (placed[mover_idx].id != anchor.unwrap_or(HudWidgetId::Clock)
                            && count_conflicts(&placed, obstacle_idx, gap) > 0)
                    {
                        let alt = find_nearest_free_position(
                            &placed,
                            obstacle_idx,
                            placed[mover_idx].rect,
                            min_x,
                            min_y,
                            max_x,
                            max_y,
                            gap,
                        );
                        if (alt.x - placed[obstacle_idx].rect.x).abs() > 0.25
                            || (alt.y - placed[obstacle_idx].rect.y).abs() > 0.25
                        {
                            placed[obstacle_idx].rect = alt;
                            moved_in_pass = true;
                        }
                    }
                }
            }
            if !moved_in_pass {
                break;
            }
        }

        // Write modified coordinates back to `hud`.
        for (idx, item) in placed.iter().enumerate() {
            let orig = original_rects[idx];
            if (item.rect.x - orig.x).abs() > 0.25 || (item.rect.y - orig.y).abs() > 0.25 {
                let (xp, yp) = pixel_pos_to_percent(
                    mon.width,
                    mon.height,
                    item.rect.w,
                    item.rect.h,
                    item.rect.x,
                    item.rect.y,
                );
                let cfg = widget_config_mut(hud, item.id);
                cfg.x_percent = (xp * 10.0).round() / 10.0;
                cfg.y_percent = (yp * 10.0).round() / 10.0;
                any_changed = true;
            }
        }
    }

    any_changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_mon() -> MonitorRect {
        MonitorRect {
            index: 0,
            name: "M0".to_string(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            dpi_scale: 1.0,
            is_primary: true,
        }
    }

    fn rect_for(hud: &HudConfig, id: HudWidgetId, mon: &MonitorRect) -> PixelRect {
        let (bw, bh) = widget_base_size(id, hud);
        compute_widget_rect_px(mon.width, mon.height, bw, bh, widget_config(hud, id))
    }

    fn assert_in_bounds(r: PixelRect, mon: &MonitorRect) {
        let m = screen_margin(mon.width as f32, mon.height as f32);
        assert!(r.x >= m - 0.5, "x out of left bound: {} < {m}", r.x);
        assert!(r.y >= m - 0.5, "y out of top bound: {} < {m}", r.y);
        assert!(
            r.x + r.w <= mon.width as f32 - m + 0.5,
            "right overflow: {}+{} > {}",
            r.x,
            r.w,
            mon.width as f32 - m
        );
        assert!(
            r.y + r.h <= mon.height as f32 - m + 0.5,
            "bottom overflow: {}+{} > {}",
            r.y,
            r.h,
            mon.height as f32 - m
        );
    }

    #[test]
    fn prevent_overlap_disabled_leaves_overlapping_widgets_untouched() {
        let mon = test_mon();
        let mut hud = HudConfig::default();
        hud.prevent_overlap = false;
        hud.clock.enabled = true;
        hud.clock.x_percent = 50.0;
        hud.clock.y_percent = 50.0;
        hud.system_monitor.enabled = true;
        hud.system_monitor.x_percent = 50.0;
        hud.system_monitor.y_percent = 50.0;

        let changed = resolve_hud_overlaps(&mut hud, &[mon], Some(HudWidgetId::Clock));
        assert!(!changed);
        assert_eq!(hud.clock.x_percent, 50.0);
        assert_eq!(hud.system_monitor.x_percent, 50.0);
    }

    #[test]
    fn dragged_anchor_pushes_neighbor_into_free_space_within_bounds() {
        let mon = test_mon();
        let mut hud = HudConfig::default();
        hud.prevent_overlap = true;
        hud.clock.enabled = true;
        hud.clock.x_percent = 50.0;
        hud.clock.y_percent = 50.0;
        hud.system_monitor.enabled = true;
        hud.system_monitor.x_percent = 50.0;
        hud.system_monitor.y_percent = 50.0;

        let orig_clock = rect_for(&hud, HudWidgetId::Clock, &mon);
        let changed = resolve_hud_overlaps(&mut hud, &[mon.clone()], Some(HudWidgetId::Clock));
        assert!(changed);

        let r_clock = rect_for(&hud, HudWidgetId::Clock, &mon);
        let r_sys = rect_for(&hud, HudWidgetId::SystemMonitor, &mon);
        assert!((r_clock.x - orig_clock.x).abs() < 2.0);
        assert!((r_clock.y - orig_clock.y).abs() < 2.0);
        assert!(!r_clock.overlaps_with_gap(r_sys, HUD_WIDGET_GAP_PX - 1.0));
        assert_in_bounds(r_clock, &mon);
        assert_in_bounds(r_sys, &mon);
    }

    #[test]
    fn expanding_now_playing_pushes_adjacent_widget_cleanly_within_screen() {
        let mon = test_mon();
        let mut hud = HudConfig::default();
        hud.prevent_overlap = true;
        hud.now_playing.enabled = true;
        hud.now_playing.x_percent = 5.0;
        hud.now_playing.y_percent = 95.0;
        hud.now_playing_expanded = false;

        // Place mood_wave directly above compact now_playing without overlap.
        hud.mood_wave.enabled = true;
        hud.mood_wave.x_percent = 5.0;
        hud.mood_wave.y_percent = 81.5;

        let r_np_compact = rect_for(&hud, HudWidgetId::NowPlaying, &mon);
        let r_mw_before = rect_for(&hud, HudWidgetId::MoodWave, &mon);
        assert!(
            !r_np_compact.overlaps_with_gap(r_mw_before, 0.0),
            "compact layout should start clear"
        );

        // Expand now_playing — its height grows from 104 to 166 px and collides with mood_wave.
        hud.now_playing_expanded = true;
        let r_np_exp_pre = rect_for(&hud, HudWidgetId::NowPlaying, &mon);
        assert!(r_np_exp_pre.overlaps_with_gap(r_mw_before, HUD_WIDGET_GAP_PX));

        let changed = resolve_hud_overlaps(&mut hud, &[mon.clone()], Some(HudWidgetId::NowPlaying));
        assert!(changed, "expanding now_playing must shift adjacent mood_wave");

        let r_np_after = rect_for(&hud, HudWidgetId::NowPlaying, &mon);
        let r_mw_after = rect_for(&hud, HudWidgetId::MoodWave, &mon);
        assert!(!r_np_after.overlaps_with_gap(r_mw_after, HUD_WIDGET_GAP_PX - 1.5));
        assert_in_bounds(r_np_after, &mon);
        assert_in_bounds(r_mw_after, &mon);
    }

    #[test]
    fn crowded_corner_with_four_widgets_resolves_all_collisions_in_bounds() {
        let mon = test_mon();
        let mut hud = HudConfig::default();
        hud.prevent_overlap = true;
        let ids = [
            HudWidgetId::Clock,
            HudWidgetId::SystemMonitor,
            HudWidgetId::SceneBadge,
            HudWidgetId::MoodWave,
        ];
        for id in ids {
            let cfg = widget_config_mut(&mut hud, id);
            cfg.enabled = true;
            cfg.x_percent = 0.0;
            cfg.y_percent = 0.0;
        }

        let changed = resolve_hud_overlaps(&mut hud, &[mon.clone()], Some(HudWidgetId::Clock));
        assert!(changed);

        let rects: Vec<PixelRect> = ids.iter().map(|&id| rect_for(&hud, id, &mon)).collect();
        for (i, r) in rects.iter().enumerate() {
            assert_in_bounds(*r, &mon);
            for (j, other) in rects.iter().enumerate().skip(i + 1) {
                assert!(
                    !r.overlaps_with_gap(*other, HUD_WIDGET_GAP_PX - 1.5),
                    "widgets {i} and {j} still overlap: {r:?} vs {other:?}"
                );
            }
        }
    }
}
