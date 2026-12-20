//! Multi-monitor virtual desktop topology and UV coordinate mapping.
//!
//! Pure math with zero OS dependencies, designed to handle arbitrary monitor
//! arrangements including negative virtual coordinates (e.g. secondary monitor on the left)
//! and mixed DPI scales.

use crate::config::MonitorMode;
use serde::{Deserialize, Serialize};

/// Physical or preview display geometry in virtual desktop coordinates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonitorRect {
    pub index: usize,
    pub name: String,
    /// Left edge in virtual desktop coordinates (may be negative).
    pub x: i32,
    /// Top edge in virtual desktop coordinates (may be negative).
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub dpi_scale: f32,
    pub is_primary: bool,
}

/// Bounding rectangle covering all monitors in virtual desktop space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VirtualDesktopBounds {
    pub min_x: i32,
    pub min_y: i32,
    pub max_x: i32,
    pub max_y: i32,
    pub width: u32,
    pub height: u32,
}

/// Per-monitor UV sub-rectangle within shader space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MonitorUvRegion {
    /// Offset added to local `[0..1]` UV coordinates.
    pub uv_offset: [f32; 2],
    /// Scale multiplied into local `[0..1]` UV coordinates.
    pub uv_scale: [f32; 2],
    /// Aspect ratio (`width / height`) of the target coordinate space.
    pub aspect: f32,
}

/// Computes the bounding box across all monitors, handling negative origins cleanly.
pub fn compute_virtual_bounds(monitors: &[MonitorRect]) -> VirtualDesktopBounds {
    if monitors.is_empty() {
        return VirtualDesktopBounds {
            min_x: 0,
            min_y: 0,
            max_x: 1920,
            max_y: 1080,
            width: 1920,
            height: 1080,
        };
    }

    let mut min_x = i32::MAX;
    let mut min_y = i32::MAX;
    let mut max_x = i32::MIN;
    let mut max_y = i32::MIN;

    for mon in monitors {
        let right = (mon.x as i64 + mon.width as i64).clamp(i32::MIN as i64, i32::MAX as i64) as i32;
        let bottom = (mon.y as i64 + mon.height as i64).clamp(i32::MIN as i64, i32::MAX as i64) as i32;
        min_x = min_x.min(mon.x);
        min_y = min_y.min(mon.y);
        max_x = max_x.max(right);
        max_y = max_y.max(bottom);
    }

    let width = (max_x as i64 - min_x as i64).max(1) as u32;
    let height = (max_y as i64 - min_y as i64).max(1) as u32;

    VirtualDesktopBounds {
        min_x,
        min_y,
        max_x,
        max_y,
        width,
        height,
    }
}

/// Computes the UV region (`uv_offset`, `uv_scale`, `aspect`) for `monitor` under `mode`.
///
/// In [`MonitorMode::UnifiedCanvas`], local monitor UV `[0..1] x [0..1]` maps seamlessly into
/// `[0..1] x [0..1]` of the full virtual desktop so shader patterns flow across monitor bezels.
pub fn monitor_uv_region(
    monitor: &MonitorRect,
    bounds: &VirtualDesktopBounds,
    mode: MonitorMode,
) -> MonitorUvRegion {
    let mon_w = monitor.width.max(1) as f32;
    let mon_h = monitor.height.max(1) as f32;

    match mode {
        MonitorMode::UnifiedCanvas => {
            let total_w = bounds.width.max(1) as f32;
            let total_h = bounds.height.max(1) as f32;
            let offset_x = (monitor.x as i64 - bounds.min_x as i64) as f32 / total_w;
            let offset_y = (monitor.y as i64 - bounds.min_y as i64) as f32 / total_h;
            MonitorUvRegion {
                uv_offset: [offset_x, offset_y],
                uv_scale: [mon_w / total_w, mon_h / total_h],
                aspect: total_w / total_h,
            }
        }
        MonitorMode::Independent | MonitorMode::Mirror | MonitorMode::LinkedPair => MonitorUvRegion {
            uv_offset: [0.0, 0.0],
            uv_scale: [1.0, 1.0],
            aspect: mon_w / mon_h,
        },
    }
}

/// Normalizes global cursor coordinates into `[0.0, 1.0]` across `bounds`.
pub fn cursor_to_normalized(cursor_x: i32, cursor_y: i32, bounds: &VirtualDesktopBounds) -> [f32; 2] {
    let w = bounds.width.max(1) as f32;
    let h = bounds.height.max(1) as f32;
    let nx = ((cursor_x as i64 - bounds.min_x as i64) as f32 / w).clamp(0.0, 1.0);
    let ny = ((cursor_y as i64 - bounds.min_y as i64) as f32 / h).clamp(0.0, 1.0);
    [nx, ny]
}

/// Maps global cursor coordinates into the active shader UV space for `monitor`.
pub fn cursor_to_monitor_uv(
    cursor_x: i32,
    cursor_y: i32,
    monitor: &MonitorRect,
    bounds: &VirtualDesktopBounds,
    mode: MonitorMode,
) -> [f32; 2] {
    match mode {
        MonitorMode::UnifiedCanvas => cursor_to_normalized(cursor_x, cursor_y, bounds),
        MonitorMode::Independent | MonitorMode::Mirror | MonitorMode::LinkedPair => {
            let mw = monitor.width.max(1) as f32;
            let mh = monitor.height.max(1) as f32;
            let lx = (cursor_x as i64 - monitor.x as i64) as f32 / mw;
            let ly = (cursor_y as i64 - monitor.y as i64) as f32 / mh;
            [lx, ly]
        }
    }
}

/// Finds the monitor whose virtual-desktop rectangle contains `(cursor_x, cursor_y)`.
pub fn find_monitor_at_cursor(
    monitors: &[MonitorRect],
    cursor_x: i32,
    cursor_y: i32,
) -> Option<&MonitorRect> {
    monitors.iter().find(|mon| {
        let right = (mon.x as i64 + mon.width as i64).clamp(i32::MIN as i64, i32::MAX as i64) as i32;
        let bottom =
            (mon.y as i64 + mon.height as i64).clamp(i32::MIN as i64, i32::MAX as i64) as i32;
        cursor_x >= mon.x && cursor_x < right && cursor_y >= mon.y && cursor_y < bottom
    })
}

/// Maps global screen cursor coordinates into the active brush UV space for `monitor`.
///
/// In [`MonitorMode::UnifiedCanvas`], uses global normalized virtual-desktop coordinates.
/// In [`MonitorMode::Independent`], [`MonitorMode::LinkedPair`], and [`MonitorMode::Mirror`],
/// converts `(cursor_x, cursor_y)` into local unclamped UV coordinates of `monitor`.
pub fn cursor_to_brush_uv(
    cursor_x: i32,
    cursor_y: i32,
    monitor: &MonitorRect,
    bounds: &VirtualDesktopBounds,
    mode: MonitorMode,
) -> [f32; 2] {
    match mode {
        MonitorMode::UnifiedCanvas => cursor_to_normalized(cursor_x, cursor_y, bounds),
        MonitorMode::Independent | MonitorMode::LinkedPair | MonitorMode::Mirror => {
            let mw = monitor.width.max(1) as f32;
            let mh = monitor.height.max(1) as f32;
            let u = (cursor_x as i64 - monitor.x as i64) as f32 / mw;
            let v = (cursor_y as i64 - monitor.y as i64) as f32 / mh;
            [u, v]
        }
    }
}

/// Maps global screen cursor coordinates into the shared GPU compute simulation brush UV
/// and returns the monitor index under the cursor when not in [`MonitorMode::UnifiedCanvas`].
pub fn cursor_to_sim_brush_uv(
    cursor_x: i32,
    cursor_y: i32,
    monitors: &[MonitorRect],
    bounds: &VirtualDesktopBounds,
    mode: MonitorMode,
) -> ([f32; 2], Option<usize>) {
    match mode {
        MonitorMode::UnifiedCanvas => (cursor_to_normalized(cursor_x, cursor_y, bounds), None),
        MonitorMode::Independent | MonitorMode::LinkedPair | MonitorMode::Mirror => {
            let mon = find_monitor_at_cursor(monitors, cursor_x, cursor_y)
                .or_else(|| monitors.iter().find(|m| m.is_primary))
                .or_else(|| monitors.first());
            match mon {
                Some(m) => (cursor_to_brush_uv(cursor_x, cursor_y, m, bounds, mode), Some(m.index)),
                None => (cursor_to_normalized(cursor_x, cursor_y, bounds), None),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn left_and_primary_monitors() -> Vec<MonitorRect> {
        vec![
            MonitorRect {
                index: 0,
                name: "DISPLAY1".to_string(),
                x: 0,
                y: 0,
                width: 2560,
                height: 1440,
                dpi_scale: 1.25,
                is_primary: true,
            },
            MonitorRect {
                index: 1,
                name: "DISPLAY2".to_string(),
                x: -1920,
                y: 180,
                width: 1920,
                height: 1080,
                dpi_scale: 1.0,
                is_primary: false,
            },
        ]
    }

    #[test]
    fn virtual_bounds_handles_negative_coordinates() {
        let monitors = left_and_primary_monitors();
        let bounds = compute_virtual_bounds(&monitors);
        assert_eq!(bounds.min_x, -1920);
        assert_eq!(bounds.min_y, 0);
        assert_eq!(bounds.max_x, 2560);
        assert_eq!(bounds.max_y, 1440);
        assert_eq!(bounds.width, 4480);
        assert_eq!(bounds.height, 1440);
    }

    #[test]
    fn unified_canvas_seam_is_continuous() {
        let monitors = left_and_primary_monitors();
        let bounds = compute_virtual_bounds(&monitors);

        let left_uv = monitor_uv_region(&monitors[1], &bounds, MonitorMode::UnifiedCanvas);
        let right_uv = monitor_uv_region(&monitors[0], &bounds, MonitorMode::UnifiedCanvas);

        // Right edge of left monitor (`x = -1920 + 1920 = 0`) must match left edge of primary (`x = 0`).
        let left_mon_right_edge = left_uv.uv_offset[0] + left_uv.uv_scale[0];
        assert!((left_mon_right_edge - right_uv.uv_offset[0]).abs() < 1e-6);
        assert!((left_uv.aspect - right_uv.aspect).abs() < 1e-6);
    }

    #[test]
    fn cursor_normalization_across_negative_monitor() {
        let monitors = left_and_primary_monitors();
        let bounds = compute_virtual_bounds(&monitors);

        let left_edge = cursor_to_normalized(-1920, 0, &bounds);
        assert!((left_edge[0] - 0.0).abs() < 1e-6);
        assert!((left_edge[1] - 0.0).abs() < 1e-6);

        let seam = cursor_to_normalized(0, 720, &bounds);
        let expected_x = 1920.0 / 4480.0;
        assert!((seam[0] - expected_x).abs() < 1e-6);
        assert!((seam[1] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn dual_monitor_brush_uv_3440x1440_and_1920x1080() {
        let monitors = vec![
            MonitorRect {
                index: 0,
                name: "ULTRAWIDE".to_string(),
                x: 0,
                y: 0,
                width: 3440,
                height: 1440,
                dpi_scale: 1.0,
                is_primary: true,
            },
            MonitorRect {
                index: 1,
                name: "FULLHD".to_string(),
                x: 3440,
                y: 0,
                width: 1920,
                height: 1080,
                dpi_scale: 1.0,
                is_primary: false,
            },
        ];
        let bounds = compute_virtual_bounds(&monitors);
        assert_eq!(bounds.width, 5360);
        assert_eq!(bounds.height, 1440);

        // Center of Monitor 0 (1720, 720):
        for mode in [
            MonitorMode::Independent,
            MonitorMode::LinkedPair,
            MonitorMode::Mirror,
        ] {
            let (uv0, idx0) = cursor_to_sim_brush_uv(1720, 720, &monitors, &bounds, mode);
            assert_eq!(idx0, Some(0));
            assert!((uv0[0] - 0.5).abs() < 1e-5, "mode={mode:?} uv0={uv0:?}");
            assert!((uv0[1] - 0.5).abs() < 1e-5, "mode={mode:?} uv0={uv0:?}");

            // Center of Monitor 1 (3440 + 960 = 4400, 540):
            let (uv1, idx1) = cursor_to_sim_brush_uv(4400, 540, &monitors, &bounds, mode);
            assert_eq!(idx1, Some(1));
            assert!((uv1[0] - 0.5).abs() < 1e-5, "mode={mode:?} uv1={uv1:?}");
            assert!((uv1[1] - 0.5).abs() < 1e-5, "mode={mode:?} uv1={uv1:?}");

            // Local UV on Monitor 0 when cursor is on Monitor 1 must be > 1.0 (unclamped).
            let m0_from_m1 = cursor_to_brush_uv(4400, 540, &monitors[0], &bounds, mode);
            assert!(m0_from_m1[0] > 1.2);
        }

        // UnifiedCanvas uses full virtual desktop width (5360).
        let (u_uv, u_idx) =
            cursor_to_sim_brush_uv(1720, 720, &monitors, &bounds, MonitorMode::UnifiedCanvas);
        assert_eq!(u_idx, None);
        assert!((u_uv[0] - 1720.0 / 5360.0).abs() < 1e-5);
        assert!((u_uv[1] - 0.5).abs() < 1e-5);

        // Negative-X secondary monitor (-1920, 0, 1920x1080) + primary (0, 0, 3440x1440):
        let neg_monitors = vec![
            MonitorRect {
                index: 0,
                name: "ULTRAWIDE".to_string(),
                x: 0,
                y: 0,
                width: 3440,
                height: 1440,
                dpi_scale: 1.0,
                is_primary: true,
            },
            MonitorRect {
                index: 1,
                name: "LEFT_FHD".to_string(),
                x: -1920,
                y: 0,
                width: 1920,
                height: 1080,
                dpi_scale: 1.0,
                is_primary: false,
            },
        ];
        let neg_bounds = compute_virtual_bounds(&neg_monitors);
        let (left_uv, left_idx) = cursor_to_sim_brush_uv(
            -960,
            540,
            &neg_monitors,
            &neg_bounds,
            MonitorMode::Independent,
        );
        assert_eq!(left_idx, Some(1));
        assert!((left_uv[0] - 0.5).abs() < 1e-5);
        assert!((left_uv[1] - 0.5).abs() < 1e-5);

        let (right_uv, right_idx) = cursor_to_sim_brush_uv(
            1720,
            720,
            &neg_monitors,
            &neg_bounds,
            MonitorMode::LinkedPair,
        );
        assert_eq!(right_idx, Some(0));
        assert!((right_uv[0] - 0.5).abs() < 1e-5);
        assert!((right_uv[1] - 0.5).abs() < 1e-5);
    }
}
