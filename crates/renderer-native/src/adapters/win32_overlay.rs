//! Transparent Win32 click-capture overlay positioned above desktop icons (`SHELLDLL_DefView`)
//! and below normal application windows.
//!
//! Responsibilities:
//! 1. While an interactive brush mode (`Vortex` / `Repel` / `Obstacle`) is active and the cursor
//!    is over the desktop, intercepts mouse clicks so Windows never selects desktop icons or draws
//!    the blue rubber-band marquee.
//! 2. While interactive HUD widgets (`interactive_toggle`, `brush_controls`, expanded `now_playing`)
//!    are hovered over the desktop, intercepts mouse clicks/wheel events and forwards them to the
//!    HUD hit-tester without ever activating or stealing focus from foreground apps.

use crate::domain::hud::cursor_over_interactive_hud_surface;
use shared_protocol::config::HudConfig;
use shared_protocol::topology::MonitorRect;
use std::collections::VecDeque;
use std::sync::{Mutex, Once, OnceLock};
use std::time::{Duration, Instant};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::GetStockObject;
use windows::Win32::Graphics::Gdi::BLACK_BRUSH;
use windows::Win32::Graphics::Gdi::HBRUSH;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClassNameW, GetWindow, GetWindowLongW,
    GetWindowRect, LoadCursorW, RegisterClassExW, SetCursor, SetLayeredWindowAttributes,
    SetWindowLongW, SetWindowPos, ShowWindow, WindowFromPoint, CS_HREDRAW, CS_VREDRAW,
    GWL_EXSTYLE, GW_HWNDPREV, HWND_NOTOPMOST, IDC_ARROW, IDC_HAND, IDC_SIZEALL, LWA_ALPHA,
    MA_NOACTIVATE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW,
    SW_HIDE, SW_SHOWNOACTIVATE, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
};

const OVERLAY_CLASS_NAME: PCWSTR = w!("SubstrataDesktopCaptureOverlay");

/// Cursor shape displayed by the desktop capture overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayCursor {
    Arrow = 0,
    Hand = 1,
    Move = 2,
}

static OVERLAY_CLASS_ONCE: Once = Once::new();
static MOUSE_QUEUE: OnceLock<Mutex<VecDeque<OverlayMouseEvent>>> = OnceLock::new();
static OVERLAY_CURSOR: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Screen-space mouse event captured by either the desktop overlay or a preview window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayMouseEvent {
    LeftDown(i32, i32),
    LeftUp(i32, i32),
    RightDown(i32, i32),
    RightUp(i32, i32),
    Move(i32, i32),
    Wheel(i32, i32, i16),
}

fn mouse_queue() -> &'static Mutex<VecDeque<OverlayMouseEvent>> {
    MOUSE_QUEUE.get_or_init(|| Mutex::new(VecDeque::with_capacity(64)))
}

pub fn push_mouse_event(evt: OverlayMouseEvent) {
    if let Ok(mut q) = mouse_queue().lock() {
        if q.len() >= 256 {
            q.pop_front();
        }
        q.push_back(evt);
    }
}

pub fn drain_mouse_events_into(out: &mut Vec<OverlayMouseEvent>) {
    out.clear();
    if let Ok(mut q) = mouse_queue().lock() {
        out.extend(q.drain(..));
    }
}

pub(crate) fn is_desktop_window_class_utf16(cls: &[u16]) -> bool {
    const PROGMAN: &[u16] = &[b'P' as u16, b'r' as u16, b'o' as u16, b'g' as u16, b'm' as u16, b'a' as u16, b'n' as u16];
    const WORKERW: &[u16] = &[b'W' as u16, b'o' as u16, b'r' as u16, b'k' as u16, b'e' as u16, b'r' as u16, b'W' as u16];
    const DEFVIEW: &[u16] = &[
        b'S' as u16, b'H' as u16, b'E' as u16, b'L' as u16, b'L' as u16, b'D' as u16, b'L' as u16,
        b'L' as u16, b'_' as u16, b'D' as u16, b'e' as u16, b'f' as u16, b'V' as u16, b'i' as u16,
        b'e' as u16, b'w' as u16,
    ];
    const LISTVIEW: &[u16] = &[
        b'S' as u16, b'y' as u16, b's' as u16, b'L' as u16, b'i' as u16, b's' as u16, b't' as u16,
        b'V' as u16, b'i' as u16, b'e' as u16, b'w' as u16, b'3' as u16, b'2' as u16,
    ];
    cls == PROGMAN || cls == WORKERW || cls == DEFVIEW || cls == LISTVIEW
}

pub fn set_overlay_cursor(cursor: OverlayCursor) {
    OVERLAY_CURSOR.store(cursor as u8, std::sync::atomic::Ordering::Relaxed);
}

fn lparam_to_screen(hwnd: HWND, lparam: LPARAM) -> (i32, i32) {
    let lx = (lparam.0 & 0xFFFF) as i16 as i32;
    let ly = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
    let mut rc = windows::Win32::Foundation::RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rc) }.is_ok() {
        (rc.left + lx, rc.top + ly)
    } else {
        (lx, ly)
    }
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_SETCURSOR => {
            let id = match OVERLAY_CURSOR.load(std::sync::atomic::Ordering::Relaxed) {
                1 => IDC_HAND,
                2 => IDC_SIZEALL,
                _ => IDC_ARROW,
            };
            if let Ok(cur) = LoadCursorW(None, id) {
                SetCursor(Some(cur));
            }
            LRESULT(1)
        }
        WM_LBUTTONDOWN => {
            let (sx, sy) = lparam_to_screen(hwnd, lparam);
            push_mouse_event(OverlayMouseEvent::LeftDown(sx, sy));
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (sx, sy) = lparam_to_screen(hwnd, lparam);
            push_mouse_event(OverlayMouseEvent::LeftUp(sx, sy));
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            let (sx, sy) = lparam_to_screen(hwnd, lparam);
            push_mouse_event(OverlayMouseEvent::RightDown(sx, sy));
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let (sx, sy) = lparam_to_screen(hwnd, lparam);
            push_mouse_event(OverlayMouseEvent::RightUp(sx, sy));
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (sx, sy) = lparam_to_screen(hwnd, lparam);
            push_mouse_event(OverlayMouseEvent::Move(sx, sy));
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let raw_x = (lparam.0 & 0xFFFF) as i16 as i32;
            let raw_y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
            push_mouse_event(OverlayMouseEvent::Wheel(raw_x, raw_y, delta));
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn ensure_overlay_class_registered() -> anyhow::Result<()> {
    let mut reg_err: Option<anyhow::Error> = None;
    OVERLAY_CLASS_ONCE.call_once(|| unsafe {
        let hinstance = match GetModuleHandleW(None) {
            Ok(h) => h,
            Err(e) => {
                reg_err = Some(anyhow::Error::new(e));
                return;
            }
        };
        let brush = HBRUSH(GetStockObject(BLACK_BRUSH).0);
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(overlay_wnd_proc),
            hInstance: hinstance.into(),
            hCursor: cursor,
            hbrBackground: brush,
            lpszClassName: OVERLAY_CLASS_NAME,
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            reg_err = Some(anyhow::anyhow!("RegisterClassExW(overlay) failed"));
        }
    });
    if let Some(err) = reg_err {
        return Err(err);
    }
    Ok(())
}

struct OverlayWindow {
    hwnd: HWND,
    monitor: MonitorRect,
    visible: bool,
    capturing: bool,
}

/// Manages invisible per-monitor Win32 capture windows sitting directly above desktop icons.
pub struct DesktopCaptureOverlay {
    windows: Vec<OverlayWindow>,
    hwnd_cache: Vec<HWND>,
    defview_host: Option<HWND>,
    last_z_refresh: Instant,
}

impl DesktopCaptureOverlay {
    pub fn create(monitors: &[MonitorRect], defview_host: Option<HWND>) -> anyhow::Result<Self> {
        ensure_overlay_class_registered()?;
        let hinstance = unsafe { GetModuleHandleW(None) }?;
        let mut windows = Vec::with_capacity(monitors.len());

        for mon in monitors {
            let ex_style =
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
            let style = WS_POPUP;
            let hwnd = unsafe {
                CreateWindowExW(
                    ex_style,
                    OVERLAY_CLASS_NAME,
                    w!("Substrata Overlay"),
                    style,
                    mon.x,
                    mon.y,
                    mon.width.max(1) as i32,
                    mon.height.max(1) as i32,
                    None,
                    None,
                    Some(hinstance.into()),
                    None,
                )
            }?;
            // Alpha = 1/255: visually completely invisible while remaining 100% hit-testable
            // whenever WS_EX_TRANSPARENT is cleared.
            unsafe {
                let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 1, LWA_ALPHA);
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            windows.push(OverlayWindow {
                hwnd,
                monitor: mon.clone(),
                visible: false,
                capturing: false,
            });
        }

        let hwnd_cache = windows.iter().map(|w| w.hwnd).collect();
        Ok(Self {
            windows,
            hwnd_cache,
            defview_host,
            last_z_refresh: Instant::now() - Duration::from_secs(10),
        })
    }

    pub fn hwnds(&self) -> &[HWND] {
        &self.hwnd_cache
    }

    /// Synchronizes visibility, Z-order, and `WS_EX_TRANSPARENT` click-through state.
    ///
    /// Returns `(over_desktop, over_hud_surface)`.
    pub fn sync_capture_state(
        &mut self,
        cursor_pos: (i32, i32),
        monitors: &[MonitorRect],
        hud: &HudConfig,
        brush_active: bool,
        dragging_widget: bool,
        render_hwnds: &[HWND],
    ) -> (bool, bool) {
        let need_any = brush_active
            || dragging_widget
            || hud.interactive_toggle.enabled
            || hud.needs_toggle_pill();
        if !need_any {
            for win in &mut self.windows {
                if win.visible || win.capturing {
                    set_transparent(win.hwnd, true);
                    unsafe {
                        let _ = ShowWindow(win.hwnd, SW_HIDE);
                    }
                    win.visible = false;
                    win.capturing = false;
                }
            }
            return (false, false);
        }

        let over_desktop =
            dragging_widget || is_point_over_desktop(cursor_pos, render_hwnds, &self.hwnd_cache);
        let over_hud = dragging_widget
            || (over_desktop
                && cursor_over_interactive_hud_surface(cursor_pos.0, cursor_pos.1, monitors, hud));

        let mut newly_shown = false;
        for win in &mut self.windows {
            let inside_mon = cursor_pos.0 >= win.monitor.x
                && cursor_pos.0 < win.monitor.x + win.monitor.width as i32
                && cursor_pos.1 >= win.monitor.y
                && cursor_pos.1 < win.monitor.y + win.monitor.height as i32;
            let should_capture =
                over_desktop && (brush_active || dragging_widget || (over_hud && inside_mon));

            if should_capture && !win.visible {
                unsafe {
                    let _ = ShowWindow(win.hwnd, SW_SHOWNOACTIVATE);
                }
                win.visible = true;
                newly_shown = true;
            } else if !should_capture && win.visible {
                set_transparent(win.hwnd, true);
                unsafe {
                    let _ = ShowWindow(win.hwnd, SW_HIDE);
                }
                win.visible = false;
                win.capturing = false;
                continue;
            }

            if win.visible && win.capturing != should_capture {
                set_transparent(win.hwnd, !should_capture);
                win.capturing = should_capture;
            }
        }

        if newly_shown || (over_desktop && self.last_z_refresh.elapsed() >= Duration::from_millis(500))
        {
            self.ensure_above_desktop_below_apps();
            self.last_z_refresh = Instant::now();
        }

        (over_desktop, over_hud)
    }

    fn ensure_above_desktop_below_apps(&self) {
        let mut insert_after = HWND_NOTOPMOST;
        if let Some(defview_host) = self.defview_host {
            let mut cur = unsafe { GetWindow(defview_host, GW_HWNDPREV) }.unwrap_or_default();
            let mut hops = 0;
            while !cur.0.is_null() && hops < 64 {
                if !self.windows.iter().any(|w| w.hwnd == cur) {
                    insert_after = cur;
                    break;
                }
                cur = unsafe { GetWindow(cur, GW_HWNDPREV) }.unwrap_or_default();
                hops += 1;
            }
        }

        for win in &self.windows {
            if !win.visible {
                continue;
            }
            unsafe {
                let _ = SetWindowPos(
                    win.hwnd,
                    Some(insert_after),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
        }
    }
}

impl Drop for DesktopCaptureOverlay {
    fn drop(&mut self) {
        for win in &self.windows {
            unsafe {
                let _ = DestroyWindow(win.hwnd);
            }
        }
    }
}

fn set_transparent(hwnd: HWND, transparent: bool) {
    unsafe {
        let cur = GetWindowLongW(hwnd, GWL_EXSTYLE);
        let next = if transparent {
            cur | (WS_EX_TRANSPARENT.0 as i32)
        } else {
            cur & !(WS_EX_TRANSPARENT.0 as i32)
        };
        if next != cur {
            SetWindowLongW(hwnd, GWL_EXSTYLE, next);
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
}

pub fn is_point_over_desktop(
    cursor_pos: (i32, i32),
    render_hwnds: &[HWND],
    overlay_hwnds: &[HWND],
) -> bool {
    let pt = POINT {
        x: cursor_pos.0,
        y: cursor_pos.1,
    };
    let hit = unsafe { WindowFromPoint(pt) };
    if hit.0.is_null() {
        return false;
    }
    if render_hwnds.contains(&hit) || overlay_hwnds.contains(&hit) {
        return true;
    }
    let mut class_buf = [0u16; 64];
    let len = unsafe { GetClassNameW(hit, &mut class_buf) } as usize;
    if len == 0 {
        return false;
    }
    is_desktop_window_class_utf16(&class_buf[..len])
}
