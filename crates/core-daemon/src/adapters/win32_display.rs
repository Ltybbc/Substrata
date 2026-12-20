//! Win32 display topology enumeration for Control Center state snapshots.

use shared_protocol::config::RenderMode;
use shared_protocol::topology::MonitorRect;
use std::mem::size_of;
use windows::core::BOOL;
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;

/// Enumerates connected displays in virtual desktop coordinates, or synthesizes preview
/// monitor rects when `--windowed --preview-monitors N` is active.
pub fn enumerate_monitors(render_mode: RenderMode, preview_monitors: usize) -> Vec<MonitorRect> {
    let mut monitors: Vec<MonitorRect> = Vec::new();
    let lparam = LPARAM(&mut monitors as *mut Vec<MonitorRect> as isize);

    // SAFETY: `enum_monitor_proc` receives a valid pointer to `monitors` for the synchronous call.
    let ok = unsafe { EnumDisplayMonitors(None, None, Some(enum_monitor_proc), lparam) };
    if !ok.as_bool() || monitors.is_empty() {
        monitors.push(MonitorRect {
            index: 0,
            name: "DISPLAY1".to_string(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            dpi_scale: 1.0,
            is_primary: true,
        });
    } else {
        monitors.sort_by_key(|m| (!m.is_primary, m.x, m.y));
        for (idx, mon) in monitors.iter_mut().enumerate() {
            mon.index = idx;
        }
    }

    if render_mode == RenderMode::WindowedPreview && preview_monitors > 1 && monitors.len() < preview_monitors {
        let w = 800u32;
        let h = 450u32;
        return (0..preview_monitors)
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
            .collect();
    }

    monitors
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
        let dpi_scale =
            if GetDpiForMonitor(hmonitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok() {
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
