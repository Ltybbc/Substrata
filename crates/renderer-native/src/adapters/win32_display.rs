//! Win32 display enumeration, Per-Monitor DPI v2 initialization, and cursor polling.

use crate::ports::{CursorProvider, DisplayTopologyProvider};
use shared_protocol::topology::MonitorRect;
use std::mem::size_of;
use tracing::{info, warn};
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetCursorPos, WindowFromPoint, MONITORINFOF_PRIMARY,
};

/// Enables Per-Monitor DPI Awareness v2 early during startup so Win32 coordinates
/// represent true physical pixels across mixed-DPI displays.
pub fn enable_per_monitor_dpi_v2() {
    // SAFETY: Standard process-wide DPI awareness setup called before creating any HWNDs.
    let ok = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    if let Err(err) = ok {
        warn!("SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2) warning: {err}");
    }
}

pub struct Win32DisplayProvider;

impl DisplayTopologyProvider for Win32DisplayProvider {
    fn enumerate_monitors(&self) -> anyhow::Result<Vec<MonitorRect>> {
        let mut monitors: Vec<MonitorRect> = Vec::new();
        let lparam = LPARAM(&mut monitors as *mut Vec<MonitorRect> as isize);

        // SAFETY: `enum_monitor_proc` receives a valid pointer to `monitors` for the duration
        // of the synchronous `EnumDisplayMonitors` call.
        let ok = unsafe { EnumDisplayMonitors(None, None, Some(enum_monitor_proc), lparam) };
        if !ok.as_bool() {
            anyhow::bail!("EnumDisplayMonitors failed");
        }

        // Put primary monitor first for deterministic index 0, then sort left-to-right.
        monitors.sort_by_key(|m| (!m.is_primary, m.x, m.y));
        for (idx, mon) in monitors.iter_mut().enumerate() {
            mon.index = idx;
            info!(
                index = mon.index,
                name = %mon.name,
                x = mon.x,
                y = mon.y,
                width = mon.width,
                height = mon.height,
                dpi_scale = mon.dpi_scale,
                primary = mon.is_primary,
                "Detected monitor"
            );
        }

        Ok(monitors)
    }
}

unsafe extern "system" fn enum_monitor_proc(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _lprect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let list = &mut *(lparam.0 as *mut Vec<MonitorRect>);

    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;

    if GetMonitorInfoW(hmonitor, &mut info as *mut MONITORINFOEXW as *mut _).as_bool() {
        let rc = info.monitorInfo.rcMonitor;
        let width = (rc.right - rc.left).max(1) as u32;
        let height = (rc.bottom - rc.top).max(1) as u32;
        let is_primary = (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0;

        let nul_pos = info
            .szDevice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.szDevice.len());
        let name = String::from_utf16_lossy(&info.szDevice[..nul_pos]);

        let mut dpi_x = 96u32;
        let mut dpi_y = 96u32;
        let dpi_scale = if GetDpiForMonitor(hmonitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok() {
            (dpi_x as f32 / 96.0).max(0.5)
        } else {
            1.0
        };

        list.push(MonitorRect {
            index: list.len(),
            name,
            x: rc.left,
            y: rc.top,
            width,
            height,
            dpi_scale,
            is_primary,
        });
    }

    BOOL(1)
}

pub struct Win32CursorProvider;

impl CursorProvider for Win32CursorProvider {
    fn cursor_pos(&self) -> Option<(i32, i32)> {
        let mut pt = POINT::default();
        // SAFETY: `pt` points to a stack-allocated `POINT`.
        if unsafe { GetCursorPos(&mut pt) }.is_ok() {
            Some((pt.x, pt.y))
        } else {
            None
        }
    }
}

/// Real-time desktop pointer & mouse-button state used by the Canvas Interaction layer.
#[derive(Debug, Clone, Copy, Default)]
pub struct PointerInputState {
    pub cursor_pos: (i32, i32),
    pub lmb_down: bool,
    pub rmb_down: bool,
    pub over_canvas: bool,
}

/// Polls cursor position and, only while brush mode is active, mouse buttons and desktop hit-test.
pub fn poll_pointer_input(
    render_hwnds: &[HWND],
    overlay_hwnds: &[HWND],
    brush_active: bool,
    suppress_canvas_over_hud: bool,
) -> PointerInputState {
    let mut pt = POINT::default();
    let ok = unsafe { GetCursorPos(&mut pt) }.is_ok();
    if !ok {
        return PointerInputState::default();
    }
    if !brush_active {
        return PointerInputState {
            cursor_pos: (pt.x, pt.y),
            lmb_down: false,
            rmb_down: false,
            over_canvas: false,
        };
    }

    let lmb_down = unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } < 0;
    let rmb_down = unsafe { GetAsyncKeyState(VK_RBUTTON.0 as i32) } < 0;

    let over_canvas = if suppress_canvas_over_hud {
        false
    } else {
        let hit = unsafe { WindowFromPoint(pt) };
        let over_ours = render_hwnds.contains(&hit) || overlay_hwnds.contains(&hit);
        if over_ours {
            true
        } else if !hit.0.is_null() {
            let mut class_buf = [0u16; 64];
            let len = unsafe { GetClassNameW(hit, &mut class_buf) } as usize;
            if len > 0 {
                crate::adapters::win32_overlay::is_desktop_window_class_utf16(&class_buf[..len])
            } else {
                false
            }
        } else {
            false
        }
    };

    PointerInputState {
        cursor_pos: (pt.x, pt.y),
        lmb_down,
        rmb_down,
        over_canvas,
    }
}

/// Builds virtual preview monitor rects when testing multi-monitor layouts in `--windowed` mode.
pub fn build_preview_monitors(real_monitors: &[MonitorRect], requested_count: usize) -> Vec<MonitorRect> {
    if requested_count <= 1 || real_monitors.len() >= requested_count {
        return real_monitors
            .iter()
            .enumerate()
            .map(|(i, m)| MonitorRect {
                index: i,
                name: m.name.clone(),
                x: m.x + if i == 0 { 80 } else { 0 },
                y: m.y + 80,
                width: (m.width as f32 * 0.48).round().max(640.0) as u32,
                height: (m.height as f32 * 0.48).round().max(360.0) as u32,
                dpi_scale: m.dpi_scale,
                is_primary: m.is_primary,
            })
            .collect();
    }

    // Synthesize `requested_count` side-by-side preview windows so multi-monitor behavior
    // can be verified even on a single-display machine.
    let w = 800u32;
    let h = 450u32;
    (0..requested_count)
        .map(|i| MonitorRect {
            index: i,
            name: format!("PREVIEW-{}", i + 1),
            x: 60 + (i as i32) * (w as i32 + 24),
            y: 90,
            width: w,
            height: h,
            dpi_scale: 1.0,
            is_primary: i == 0,
        })
        .collect()
}
