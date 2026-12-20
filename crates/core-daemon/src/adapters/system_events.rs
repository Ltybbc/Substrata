//! Hidden top-level Win32 window receiving session lock/unlock (`WTSRegisterSessionNotification`)
//! and power suspend/resume (`WM_POWERBROADCAST`) events on the daemon GUI thread.

use crate::adapters::performance_guard::PerformanceGuardService;
use anyhow::Context;
use std::sync::{Arc, Mutex, Once, OnceLock};
use tracing::{info, warn};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{
    WTSRegisterSessionNotification, WTSUnRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassExW, WM_POWERBROADCAST,
    WM_WTSSESSION_CHANGE, WNDCLASSEXW, WS_OVERLAPPED,
};

const SYS_EVENTS_CLASS: PCWSTR = w!("SubstrataDaemonSysEventsWindow");
const WTS_SESSION_LOCK_CODE: u32 = 0x7;
const WTS_SESSION_UNLOCK_CODE: u32 = 0x8;
const PBT_APMSUSPEND_CODE: u32 = 0x0004;
const PBT_APMRESUMESUSPEND_CODE: u32 = 0x0007;
const PBT_APMRESUMEAUTOMATIC_CODE: u32 = 0x0012;

static CLASS_ONCE: Once = Once::new();
static PERF_GUARD_REF: OnceLock<Mutex<Option<Arc<PerformanceGuardService>>>> = OnceLock::new();

fn perf_guard_slot() -> &'static Mutex<Option<Arc<PerformanceGuardService>>> {
    PERF_GUARD_REF.get_or_init(|| Mutex::new(None))
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_WTSSESSION_CHANGE => {
            let guard = perf_guard_slot()
                .lock()
                .ok()
                .and_then(|g| g.as_ref().map(Arc::clone));
            if let Some(pg) = guard {
                match wparam.0 as u32 {
                    WTS_SESSION_LOCK_CODE => {
                        info!("Windows session locked (Win+L); forcing pause");
                        pg.set_session_locked(true);
                    }
                    WTS_SESSION_UNLOCK_CODE => {
                        info!("Windows session unlocked; resuming normal guard evaluation");
                        pg.set_session_locked(false);
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            let guard = perf_guard_slot()
                .lock()
                .ok()
                .and_then(|g| g.as_ref().map(Arc::clone));
            if let Some(pg) = guard {
                match wparam.0 as u32 {
                    PBT_APMSUSPEND_CODE => {
                        info!("Windows entering suspend; forcing pause");
                        pg.set_system_suspended(true);
                    }
                    PBT_APMRESUMEAUTOMATIC_CODE | PBT_APMRESUMESUSPEND_CODE => {
                        info!("Windows resumed from suspend; resuming normal guard evaluation");
                        pg.set_system_suspended(false);
                    }
                    _ => {}
                }
            }
            LRESULT(1)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Owned hidden top-level window subscribed to WTS session and power notifications.
///
/// Must be created on the main Win32 GUI thread (pumped by `TrayController::run_event_loop`)
/// and dropped before `PerformanceGuardService`.
pub struct SystemEventsWindow {
    hwnd: HWND,
    wts_registered: bool,
}

impl SystemEventsWindow {
    pub fn create(perf_guard: Arc<PerformanceGuardService>) -> anyhow::Result<Self> {
        let mut reg_err: Option<anyhow::Error> = None;
        CLASS_ONCE.call_once(|| unsafe {
            let hinstance = match GetModuleHandleW(None) {
                Ok(h) => h,
                Err(e) => {
                    reg_err = Some(anyhow::Error::new(e));
                    return;
                }
            };
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wnd_proc),
                hInstance: hinstance.into(),
                lpszClassName: SYS_EVENTS_CLASS,
                ..Default::default()
            };
            if RegisterClassExW(&wc) == 0 {
                reg_err = Some(anyhow::anyhow!("RegisterClassExW(daemon_sys_events) failed"));
            }
        });
        if let Some(err) = reg_err {
            return Err(err);
        }

        if let Ok(mut slot) = perf_guard_slot().lock() {
            *slot = Some(perf_guard);
        }

        let hinstance = unsafe { GetModuleHandleW(None) }.context("GetModuleHandleW failed")?;
        // Top-level invisible WS_OVERLAPPED window (NOT HWND_MESSAGE) so WM_POWERBROADCAST is delivered.
        let hwnd = unsafe {
            CreateWindowExW(
                Default::default(),
                SYS_EVENTS_CLASS,
                w!("Substrata Daemon Events"),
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
        .context("CreateWindowExW failed for SystemEventsWindow")?;

        let wts_registered =
            unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) }.is_ok();
        if !wts_registered {
            warn!("WTSRegisterSessionNotification failed in core-daemon");
        }

        Ok(Self {
            hwnd,
            wts_registered,
        })
    }
}

impl Drop for SystemEventsWindow {
    fn drop(&mut self) {
        if let Ok(mut slot) = perf_guard_slot().lock() {
            *slot = None;
        }
        unsafe {
            if self.wts_registered {
                let _ = WTSUnRegisterSessionNotification(self.hwnd);
            }
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
