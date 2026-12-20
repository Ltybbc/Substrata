//! Windows 10 & Windows 11 (including 24H2+) `Progman` / `WorkerW` desktop host detector.
//!
//! Strategy:
//! 1. Locate `"Progman"` and send undocumented message `0x052C` (`WM_SPAWN_WORKERW`) via
//!    `SendMessageTimeoutW` so Explorer spawns the desktop background `WorkerW` layer.
//! 2. Search for `"SHELLDLL_DefView"`:
//!    - **Classic Win10 / Win11 <= 23H2**: `SHELLDLL_DefView` sits inside either `Progman`
//!      or a top-level `WorkerW`, and the wallpaper host is the *next* top-level sibling
//!      `WorkerW` after the window containing `SHELLDLL_DefView`.
//!    - **Win11 24H2+**: Explorer often keeps `SHELLDLL_DefView` inside `Progman` and spawns
//!      a child `WorkerW` *directly inside `Progman`* (sibling below `SHELLDLL_DefView`).
//!      If no top-level `WorkerW` is found, or if `Progman` contains a child `WorkerW`, we
//!      inspect `Progman` children carefully and select the background `WorkerW` (or fall
//!      back to `Progman` itself when appropriate) while logging the detected hierarchy.

use anyhow::{anyhow, Context};
use tracing::{info, warn};
use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, GetClassNameW, GetWindowRect, IsWindowVisible,
    SendMessageTimeoutW, SMTO_NORMAL,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerWStrategy {
    /// Classic Windows 10 / 11 <=23H2: top-level `WorkerW` sibling after `SHELLDLL_DefView` host.
    TopLevelSiblingWorkerW,
    /// Windows 11 24H2+: child `WorkerW` inside `Progman` behind `SHELLDLL_DefView`.
    ProgmanChildWorkerW,
    /// Fallback: attach directly to `Progman` when no separate `WorkerW` exists.
    ProgmanFallback,
}

#[derive(Debug, Clone)]
pub struct WorkerWHost {
    pub parent_hwnd: HWND,
    /// Top-level window hosting `SHELLDLL_DefView` (used to place the click-capture overlay
    /// immediately above desktop icons and below normal application windows).
    pub defview_host_hwnd: Option<HWND>,
    /// Virtual screen X of `parent_hwnd` client/window origin (may be negative on multi-monitor).
    pub origin_x: i32,
    /// Virtual screen Y of `parent_hwnd` client/window origin.
    pub origin_y: i32,
    pub strategy: WorkerWStrategy,
}

/// Discovers the desktop wallpaper host `HWND` behind desktop icons.
pub fn locate_desktop_workerw() -> anyhow::Result<WorkerWHost> {
    // SAFETY: Standard Win32 window lookup by constant UTF-16 class name.
    let progman = unsafe { FindWindowW(w!("Progman"), PCWSTR::null()) }
        .context("Failed to locate Progman window")?;
    if progman.0.is_null() {
        return Err(anyhow!("Progman HWND is null"));
    }

    // Spawn WorkerW behind desktop icons (send 0x052C twice as used by Windows desktop hosts).
    let mut result: usize = 0;
    // SAFETY: `SendMessageTimeoutW` safely times out after 1000 ms if Explorer is busy.
    unsafe {
        let _ = SendMessageTimeoutW(
            progman,
            0x052C,
            WPARAM(0x0D),
            LPARAM(0x01),
            SMTO_NORMAL,
            1000,
            Some(&mut result),
        );
        let _ = SendMessageTimeoutW(
            progman,
            0x052C,
            WPARAM(0),
            LPARAM(0),
            SMTO_NORMAL,
            1000,
            Some(&mut result),
        );
    }

    // 1. Classic top-level WorkerW search via EnumWindows.
    let mut search = TopLevelSearch {
        defview_host: HWND::default(),
        sibling_workerw: HWND::default(),
    };
    unsafe {
        let _ = EnumWindows(
            Some(find_workerw_proc),
            LPARAM(&mut search as *mut TopLevelSearch as isize),
        );
    }

    if !search.sibling_workerw.0.is_null() && unsafe { IsWindowVisible(search.sibling_workerw) }.as_bool() {
        let (origin_x, origin_y) = window_origin(search.sibling_workerw);
        info!(
            hwnd = ?search.sibling_workerw,
            origin_x,
            origin_y,
            strategy = ?WorkerWStrategy::TopLevelSiblingWorkerW,
            "Located desktop host via top-level WorkerW"
        );
        return Ok(WorkerWHost {
            parent_hwnd: search.sibling_workerw,
            defview_host_hwnd: if search.defview_host.0.is_null() {
                None
            } else {
                Some(search.defview_host)
            },
            origin_x,
            origin_y,
            strategy: WorkerWStrategy::TopLevelSiblingWorkerW,
        });
    }

    // 2. Windows 11 24H2+ layout: `SHELLDLL_DefView` and `WorkerW` are both children of `Progman`.
    let child_defview =
        unsafe { FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), PCWSTR::null()) }
            .unwrap_or_default();
    let child_workerw =
        unsafe { FindWindowExW(Some(progman), None, w!("WorkerW"), PCWSTR::null()) }
            .unwrap_or_default();

    if !child_workerw.0.is_null() {
        let (origin_x, origin_y) = window_origin(child_workerw);
        info!(
            hwnd = ?child_workerw,
            has_child_defview = !child_defview.0.is_null(),
            origin_x,
            origin_y,
            strategy = ?WorkerWStrategy::ProgmanChildWorkerW,
            "Located desktop host via Win11 24H2+ Progman child WorkerW"
        );
        return Ok(WorkerWHost {
            parent_hwnd: child_workerw,
            defview_host_hwnd: Some(progman),
            origin_x,
            origin_y,
            strategy: WorkerWStrategy::ProgmanChildWorkerW,
        });
    }

    // 3. Fallback: if a sibling top-level WorkerW existed even while invisible, or attach to Progman.
    if !search.sibling_workerw.0.is_null() {
        let (origin_x, origin_y) = window_origin(search.sibling_workerw);
        warn!(
            hwnd = ?search.sibling_workerw,
            origin_x,
            origin_y,
            "Using non-visible top-level WorkerW fallback"
        );
        return Ok(WorkerWHost {
            parent_hwnd: search.sibling_workerw,
            defview_host_hwnd: if search.defview_host.0.is_null() {
                None
            } else {
                Some(search.defview_host)
            },
            origin_x,
            origin_y,
            strategy: WorkerWStrategy::TopLevelSiblingWorkerW,
        });
    }

    let (origin_x, origin_y) = window_origin(progman);
    warn!(
        hwnd = ?progman,
        origin_x,
        origin_y,
        strategy = ?WorkerWStrategy::ProgmanFallback,
        "WorkerW not found; falling back to Progman parent"
    );
    Ok(WorkerWHost {
        parent_hwnd: progman,
        defview_host_hwnd: Some(progman),
        origin_x,
        origin_y,
        strategy: WorkerWStrategy::ProgmanFallback,
    })
}

struct TopLevelSearch {
    defview_host: HWND,
    sibling_workerw: HWND,
}

unsafe extern "system" fn find_workerw_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let state = &mut *(lparam.0 as *mut TopLevelSearch);
    let defview = FindWindowExW(Some(hwnd), None, w!("SHELLDLL_DefView"), PCWSTR::null())
        .unwrap_or_default();

    if !defview.0.is_null() {
        state.defview_host = hwnd;
        // Find the next top-level WorkerW after `hwnd` in Z-order.
        if let Ok(workerw) = FindWindowExW(None, Some(hwnd), w!("WorkerW"), PCWSTR::null()) {
            if !workerw.0.is_null() && is_workerw_class(workerw) {
                state.sibling_workerw = workerw;
                return BOOL(0);
            }
        }
    }

    BOOL(1)
}

unsafe fn is_workerw_class(hwnd: HWND) -> bool {
    let mut buf = [0u16; 64];
    let len = GetClassNameW(hwnd, &mut buf);
    if len <= 0 {
        return false;
    }
    String::from_utf16_lossy(&buf[..len as usize]) == "WorkerW"
}

fn window_origin(hwnd: HWND) -> (i32, i32) {
    let mut rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rect) }.is_ok() {
        (rect.left, rect.top)
    } else {
        (0, 0)
    }
}
