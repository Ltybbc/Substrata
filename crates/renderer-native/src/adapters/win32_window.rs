//! Pure Win32 HWND window wrapper for both WorkerW-embedded wallpaper surfaces
//! and `--windowed` preview surfaces.

use crate::adapters::win32_workerw::WorkerWHost;
use anyhow::Context;
use raw_window_handle::{
    RawDisplayHandle, RawWindowHandle, Win32WindowHandle, WindowsDisplayHandle,
};
use shared_protocol::config::RenderMode;
use shared_protocol::topology::MonitorRect;
use std::num::NonZeroIsize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Once;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{InvalidateRect, HBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetClientRect, GetWindowRect, LoadCursorW, PeekMessageW, RegisterClassExW,
    RegisterWindowMessageW, SetParent, SetWindowPos, ShowWindow, TranslateMessage, CS_HREDRAW,
    CS_VREDRAW, HWND_BOTTOM, IDC_ARROW, MSG, PM_REMOVE, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_SHOW,
    SW_SHOWNOACTIVATE, WM_CLOSE, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_ERASEBKGND, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_POWERBROADCAST, WM_RBUTTONDOWN, WM_RBUTTONUP,
    WM_WTSSESSION_CHANGE, WNDCLASSEXW, WS_CHILD, WS_CLIPSIBLINGS, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_OVERLAPPED, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};
use windows::Win32::System::RemoteDesktop::{
    WTSRegisterSessionNotification, WTSUnRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION,
};
use std::sync::atomic::AtomicU32;

const WTS_SESSION_LOCK_CODE: u32 = 0x7;
const WTS_SESSION_UNLOCK_CODE: u32 = 0x8;
const PBT_APMSUSPEND_CODE: u32 = 0x0004;
const PBT_APMRESUMESUSPEND_CODE: u32 = 0x0007;
const PBT_APMRESUMEAUTOMATIC_CODE: u32 = 0x0012;

static CLASS_REGISTER: Once = Once::new();
static SYS_EVENT_CLASS_REGISTER: Once = Once::new();
static CLOSE_REQUESTED: AtomicBool = AtomicBool::new(false);
static SESSION_LOCKED: AtomicBool = AtomicBool::new(false);
static SYSTEM_SUSPENDED: AtomicBool = AtomicBool::new(false);
static DISPLAY_OR_DPI_DIRTY: AtomicBool = AtomicBool::new(false);
static EXPLORER_RESTARTED: AtomicBool = AtomicBool::new(false);
static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);

const WINDOW_CLASS_NAME: PCWSTR = w!("SubstrataRendererSurfaceWindow");
const SYS_EVENT_CLASS_NAME: PCWSTR = w!("SubstrataRendererSysEventsWindow");

fn ensure_window_class_registered() -> anyhow::Result<()> {
    let mut reg_err: Option<anyhow::Error> = None;
    CLASS_REGISTER.call_once(|| {
        // SAFETY: Registers a standard Win32 window class once per process.
        unsafe {
            let hinstance = match GetModuleHandleW(None) {
                Ok(h) => h,
                Err(e) => {
                    reg_err = Some(anyhow::Error::new(e));
                    return;
                }
            };
            let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(wnd_proc),
                hInstance: hinstance.into(),
                hCursor: cursor,
                hbrBackground: HBRUSH::default(),
                lpszClassName: WINDOW_CLASS_NAME,
                ..Default::default()
            };
            if RegisterClassExW(&wc) == 0 {
                reg_err = Some(anyhow::anyhow!("RegisterClassExW failed"));
            }
        }
    });
    if let Some(err) = reg_err {
        return Err(err);
    }
    Ok(())
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let client_to_screen = |hwnd: HWND, lparam: LPARAM| -> (i32, i32) {
        let lx = (lparam.0 & 0xFFFF) as i16 as i32;
        let ly = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
        let mut rc = RECT::default();
        if GetWindowRect(hwnd, &mut rc).is_ok() {
            (rc.left + lx, rc.top + ly)
        } else {
            (lx, ly)
        }
    };
    match msg {
        WM_CLOSE => {
            CLOSE_REQUESTED.store(true, Ordering::Relaxed);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_DPICHANGED => {
            DISPLAY_OR_DPI_DIRTY.store(true, Ordering::Release);
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_LBUTTONDOWN => {
            let (sx, sy) = client_to_screen(hwnd, lparam);
            crate::adapters::win32_overlay::push_mouse_event(
                crate::adapters::win32_overlay::OverlayMouseEvent::LeftDown(sx, sy),
            );
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_LBUTTONUP => {
            let (sx, sy) = client_to_screen(hwnd, lparam);
            crate::adapters::win32_overlay::push_mouse_event(
                crate::adapters::win32_overlay::OverlayMouseEvent::LeftUp(sx, sy),
            );
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_RBUTTONDOWN => {
            let (sx, sy) = client_to_screen(hwnd, lparam);
            crate::adapters::win32_overlay::push_mouse_event(
                crate::adapters::win32_overlay::OverlayMouseEvent::RightDown(sx, sy),
            );
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_RBUTTONUP => {
            let (sx, sy) = client_to_screen(hwnd, lparam);
            crate::adapters::win32_overlay::push_mouse_event(
                crate::adapters::win32_overlay::OverlayMouseEvent::RightUp(sx, sy),
            );
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_MOUSEMOVE => {
            let (sx, sy) = client_to_screen(hwnd, lparam);
            crate::adapters::win32_overlay::push_mouse_event(
                crate::adapters::win32_overlay::OverlayMouseEvent::Move(sx, sy),
            );
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_MOUSEWHEEL => {
            let sx = (lparam.0 & 0xFFFF) as i16 as i32;
            let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
            crate::adapters::win32_overlay::push_mouse_event(
                crate::adapters::win32_overlay::OverlayMouseEvent::Wheel(sx, sy, delta),
            );
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Owned Win32 window surface for one monitor.
pub struct Win32RenderWindow {
    pub hwnd: HWND,
    pub monitor: MonitorRect,
    workerw_parent: Option<HWND>,
}

impl Win32RenderWindow {
    pub fn create(
        monitor: MonitorRect,
        mode: RenderMode,
        workerw: Option<&WorkerWHost>,
    ) -> anyhow::Result<Self> {
        ensure_window_class_registered()?;
        let hinstance = unsafe { GetModuleHandleW(None) }.context("GetModuleHandleW failed")?;

        let (hwnd, workerw_parent) = match (mode, workerw) {
            (RenderMode::DesktopWallpaper, Some(host)) => {
                let rel_x = monitor.x - host.origin_x;
                let rel_y = monitor.y - host.origin_y;
                let style = WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS;
                let ex_style = WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW;
                let title: Vec<u16> = format!("Substrata Desktop {}", monitor.index)
                    .encode_utf16()
                    .chain(std::iter::once(0))
                    .collect();

                // SAFETY: Valid registered class and valid parent WorkerW/Progman HWND.
                let hwnd = unsafe {
                    CreateWindowExW(
                        ex_style,
                        WINDOW_CLASS_NAME,
                        PCWSTR(title.as_ptr()),
                        style,
                        rel_x,
                        rel_y,
                        monitor.width as i32,
                        monitor.height as i32,
                        Some(host.parent_hwnd),
                        None,
                        Some(hinstance.into()),
                        None,
                    )
                }
                .context("CreateWindowExW failed for DesktopWallpaper")?;

                unsafe {
                    let _ = SetParent(hwnd, Some(host.parent_hwnd));
                    let _ = SetWindowPos(
                        hwnd,
                        Some(HWND_BOTTOM),
                        rel_x,
                        rel_y,
                        monitor.width as i32,
                        monitor.height as i32,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                }
                (hwnd, Some(host.parent_hwnd))
            }
            _ => {
                let style = WS_OVERLAPPEDWINDOW | WS_VISIBLE;
                let ex_style = Default::default();
                let mut rc = RECT {
                    left: 0,
                    top: 0,
                    right: monitor.width as i32,
                    bottom: monitor.height as i32,
                };
                unsafe {
                    let _ = AdjustWindowRectEx(&mut rc, style, false, ex_style);
                }
                let outer_w = (rc.right - rc.left).max(320);
                let outer_h = (rc.bottom - rc.top).max(240);
                let title: Vec<u16> = format!(
                    "Substrata Preview — {} ({}x{})",
                    monitor.name, monitor.width, monitor.height
                )
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();

                let hwnd = unsafe {
                    CreateWindowExW(
                        ex_style,
                        WINDOW_CLASS_NAME,
                        PCWSTR(title.as_ptr()),
                        style,
                        monitor.x,
                        monitor.y,
                        outer_w,
                        outer_h,
                        None,
                        None,
                        Some(hinstance.into()),
                        None,
                    )
                }
                .context("CreateWindowExW failed for WindowedPreview")?;

                unsafe {
                    let _ = ShowWindow(hwnd, SW_SHOW);
                }
                (hwnd, None)
            }
        };

        Ok(Self {
            hwnd,
            monitor,
            workerw_parent,
        })
    }

    pub fn client_size(&self) -> (u32, u32) {
        let mut rc = RECT::default();
        if unsafe { GetClientRect(self.hwnd, &mut rc) }.is_ok() {
            (
                (rc.right - rc.left).max(1) as u32,
                (rc.bottom - rc.top).max(1) as u32,
            )
        } else {
            (self.monitor.width.max(1), self.monitor.height.max(1))
        }
    }

    pub fn raw_window_handle(&self) -> anyhow::Result<RawWindowHandle> {
        let raw_hwnd = NonZeroIsize::new(self.hwnd.0 as isize)
            .ok_or_else(|| anyhow::anyhow!("HWND is null"))?;
        let mut handle = Win32WindowHandle::new(raw_hwnd);
        if let Ok(hinst) = unsafe { GetModuleHandleW(None) } {
            handle.hinstance = NonZeroIsize::new(hinst.0 as isize);
        }
        Ok(RawWindowHandle::Win32(handle))
    }

    pub fn raw_display_handle(&self) -> RawDisplayHandle {
        RawDisplayHandle::Windows(WindowsDisplayHandle::new())
    }
}

impl Drop for Win32RenderWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
            if let Some(parent) = self.workerw_parent {
                let _ = InvalidateRect(Some(parent), None, true);
            }
        }
    }
}

/// Hidden top-level window receiving session lock/unlock, power suspend/resume,
/// display/DPI changes, and Explorer `TaskbarCreated` notifications.
pub struct Win32SystemEventWindow {
    hwnd: HWND,
    wts_registered: bool,
}

impl Win32SystemEventWindow {
    pub fn create() -> anyhow::Result<Self> {
        let mut reg_err: Option<anyhow::Error> = None;
        SYS_EVENT_CLASS_REGISTER.call_once(|| unsafe {
            let hinstance = match GetModuleHandleW(None) {
                Ok(h) => h,
                Err(e) => {
                    reg_err = Some(anyhow::Error::new(e));
                    return;
                }
            };
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(sys_event_wnd_proc),
                hInstance: hinstance.into(),
                lpszClassName: SYS_EVENT_CLASS_NAME,
                ..Default::default()
            };
            if RegisterClassExW(&wc) == 0 {
                reg_err = Some(anyhow::anyhow!("RegisterClassExW(sys_event) failed"));
            }
        });
        if let Some(err) = reg_err {
            return Err(err);
        }

        let taskbar_msg = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
        TASKBAR_CREATED_MSG.store(taskbar_msg, Ordering::Release);

        let hinstance = unsafe { GetModuleHandleW(None) }.context("GetModuleHandleW failed")?;
        // Top-level invisible WS_OVERLAPPED window (NOT HWND_MESSAGE) so Windows delivers WM_POWERBROADCAST.
        let hwnd = unsafe {
            CreateWindowExW(
                Default::default(),
                SYS_EVENT_CLASS_NAME,
                w!("Substrata Renderer Events"),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(hinstance.into()),
                None,
            )
        }
        .context("CreateWindowExW failed for Win32SystemEventWindow")?;

        let wts_registered =
            unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) }.is_ok();
        if !wts_registered {
            tracing::warn!("WTSRegisterSessionNotification failed in renderer-native");
        }

        Ok(Self {
            hwnd,
            wts_registered,
        })
    }

    pub fn is_system_paused(&self) -> bool {
        SESSION_LOCKED.load(Ordering::Acquire) || SYSTEM_SUSPENDED.load(Ordering::Acquire)
    }

    /// Returns `(display_or_dpi_changed, explorer_restarted)` and clears both flags.
    pub fn take_topology_events(&self) -> (bool, bool) {
        let display = DISPLAY_OR_DPI_DIRTY.swap(false, Ordering::AcqRel);
        let explorer = EXPLORER_RESTARTED.swap(false, Ordering::AcqRel);
        (display, explorer)
    }
}

impl Drop for Win32SystemEventWindow {
    fn drop(&mut self) {
        unsafe {
            if self.wts_registered {
                let _ = WTSUnRegisterSessionNotification(self.hwnd);
            }
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

unsafe extern "system" fn sys_event_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let taskbar_msg = TASKBAR_CREATED_MSG.load(Ordering::Acquire);
    if taskbar_msg != 0 && msg == taskbar_msg {
        EXPLORER_RESTARTED.store(true, Ordering::Release);
        return LRESULT(0);
    }

    match msg {
        WM_WTSSESSION_CHANGE => {
            match wparam.0 as u32 {
                WTS_SESSION_LOCK_CODE => {
                    SESSION_LOCKED.store(true, Ordering::Release);
                }
                WTS_SESSION_UNLOCK_CODE => {
                    SESSION_LOCKED.store(false, Ordering::Release);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            match wparam.0 as u32 {
                PBT_APMSUSPEND_CODE => {
                    SYSTEM_SUSPENDED.store(true, Ordering::Release);
                }
                PBT_APMRESUMEAUTOMATIC_CODE | PBT_APMRESUMESUSPEND_CODE => {
                    SYSTEM_SUSPENDED.store(false, Ordering::Release);
                }
                _ => {}
            }
            LRESULT(1)
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            DISPLAY_OR_DPI_DIRTY.store(true, Ordering::Release);
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Pumps pending Win32 messages without blocking; returns `true` if user closed a preview window.
pub fn pump_messages() -> bool {
    let mut msg = MSG::default();
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    CLOSE_REQUESTED.load(Ordering::Relaxed)
}
