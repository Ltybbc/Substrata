//! Performance Guard — automatic fullscreen game/app detection and pause/throttle controller.
//!
//! Uses `SHQueryUserNotificationState` (`QUNS_RUNNING_D3D_FULL_SCREEN` / `QUNS_BUSY`) and
//! foreground window bounds relative to its monitor (`GetForegroundWindow` + `GetWindowRect` +
//! `MonitorFromWindow`), ignoring Windows desktop shell windows and Substrata itself.

use shared_protocol::config::{PerformanceGuardAction, PerformanceGuardConfig};
use shared_protocol::ipc::{PerformanceGuardState, PerformanceGuardStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// Desktop shell window classes that must never trigger Performance Guard.
const IGNORED_CLASSES: &[&str] = &[
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "NotifyIconOverflowWindow",
    "SubstrataRendererSurfaceWindow",
    "SubstrataDesktopCaptureOverlay",
];

/// Substrata's own executable names (lowercase) ignored by Performance Guard.
const IGNORED_PROCESSES: &[&str] = &[
    "core-daemon.exe",
    "renderer-native.exe",
    "control-center.exe",
    "substrata-control-center.exe",
    "substrata control center.exe",
];

/// Target FPS when [`PerformanceGuardAction::ThrottleFps`] is active.
pub const THROTTLE_FPS_CAP: u32 = 15;

/// Pure snapshot of the foreground window and OS notification state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForegroundWindowSnapshot {
    pub class_name: String,
    pub process_name: String,
    /// Window rectangle `[left, top, right, bottom]` in screen pixels.
    pub rect: [i32; 4],
    pub monitor_index: Option<usize>,
    /// Monitor rectangle `[left, top, right, bottom]` in screen pixels.
    pub monitor_rect: Option<[i32; 4]>,
    pub is_d3d_fullscreen: bool,
    pub is_busy: bool,
    pub is_maximized: bool,
    pub has_window_frame: bool,
}

/// Output decision produced by [`evaluate_performance_guard`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PerformanceGuardDecision {
    pub status: PerformanceGuardStatus,
    pub paused_all: bool,
    pub paused_monitors: Vec<usize>,
    pub throttle_fps: Option<u32>,
    pub pause_audio: bool,
}

impl PerformanceGuardDecision {
    pub fn active() -> Self {
        Self {
            status: PerformanceGuardStatus {
                state: PerformanceGuardState::Active,
                active_process: None,
                covered_monitor_index: None,
                audio_paused: false,
            },
            paused_all: false,
            paused_monitors: Vec::new(),
            throttle_fps: None,
            pause_audio: false,
        }
    }

    pub fn disabled() -> Self {
        Self {
            status: PerformanceGuardStatus {
                state: PerformanceGuardState::Disabled,
                active_process: None,
                covered_monitor_index: None,
                audio_paused: false,
            },
            paused_all: false,
            paused_monitors: Vec::new(),
            throttle_fps: None,
            pause_audio: false,
        }
    }
}

fn normalize_exe_name(name: &str) -> String {
    let trimmed = name.trim().to_ascii_lowercase();
    if let Some((_, file)) = trimmed.rsplit_once(['\\', '/']) {
        file.to_string()
    } else {
        trimmed
    }
}

fn list_contains_process(list: &[String], proc_name: &str) -> bool {
    let target = normalize_exe_name(proc_name);
    if target.is_empty() {
        return false;
    }
    let target_stem = target.strip_suffix(".exe").unwrap_or(&target);
    list.iter().any(|entry| {
        let e = normalize_exe_name(entry);
        if e.is_empty() {
            return false;
        }
        let e_stem = e.strip_suffix(".exe").unwrap_or(&e);
        e == target || e_stem == target_stem
    })
}

fn window_covers_monitor(win_rect: [i32; 4], mon_rect: [i32; 4]) -> bool {
    const TOLERANCE: i32 = 2;
    let mon_w = mon_rect[2] - mon_rect[0];
    let mon_h = mon_rect[3] - mon_rect[1];
    if mon_w <= 0 || mon_h <= 0 {
        return false;
    }
    win_rect[0] <= mon_rect[0] + TOLERANCE
        && win_rect[1] <= mon_rect[1] + TOLERANCE
        && win_rect[2] >= mon_rect[2] - TOLERANCE
        && win_rect[3] >= mon_rect[3] - TOLERANCE
}

/// Computes the fraction of `work_rect` covered by `win_rect` in `[0.0, 1.0]`.
pub fn coverage_ratio(win_rect: [i32; 4], work_rect: [i32; 4]) -> f32 {
    let work_w = (work_rect[2] - work_rect[0]).max(0) as f64;
    let work_h = (work_rect[3] - work_rect[1]).max(0) as f64;
    let work_area = work_w * work_h;
    if work_area <= 0.0 {
        return 0.0;
    }
    let ix0 = win_rect[0].max(work_rect[0]);
    let iy0 = win_rect[1].max(work_rect[1]);
    let ix1 = win_rect[2].min(work_rect[2]);
    let iy1 = win_rect[3].min(work_rect[3]);
    let iw = (ix1 - ix0).max(0) as f64;
    let ih = (iy1 - iy0).max(0) as f64;
    ((iw * ih) / work_area).clamp(0.0, 1.0) as f32
}

/// Pure testable decision logic for Performance Guard.
#[cfg(test)]
pub fn evaluate_performance_guard(
    config: &PerformanceGuardConfig,
    snapshot: Option<&ForegroundWindowSnapshot>,
) -> PerformanceGuardDecision {
    evaluate_performance_guard_with_system(config, snapshot, false, false)
}

/// Evaluates Performance Guard taking OS session lock (`Win+L`) and suspend state into account.
/// Session lock and suspend unconditionally pause rendering even when `config.enabled == false`.
pub fn evaluate_performance_guard_with_system(
    config: &PerformanceGuardConfig,
    snapshot: Option<&ForegroundWindowSnapshot>,
    session_locked: bool,
    system_suspended: bool,
) -> PerformanceGuardDecision {
    if session_locked || system_suspended {
        let pause_audio = system_suspended || config.pause_audio_on_fullscreen;
        return PerformanceGuardDecision {
            status: PerformanceGuardStatus {
                state: PerformanceGuardState::PausedAll,
                active_process: None,
                covered_monitor_index: None,
                audio_paused: pause_audio,
            },
            paused_all: true,
            paused_monitors: Vec::new(),
            throttle_fps: None,
            pause_audio,
        };
    }

    if !config.enabled {
        return PerformanceGuardDecision::disabled();
    }

    let Some(snap) = snapshot else {
        return PerformanceGuardDecision::active();
    };

    if IGNORED_CLASSES
        .iter()
        .any(|&cls| cls.eq_ignore_ascii_case(&snap.class_name))
    {
        return PerformanceGuardDecision::active();
    }

    let norm_proc = normalize_exe_name(&snap.process_name);
    if IGNORED_PROCESSES.iter().any(|&p| p == norm_proc) {
        return PerformanceGuardDecision::active();
    }

    // Explicit whitelist overrides all detection rules.
    if list_contains_process(&config.whitelist_processes, &norm_proc) {
        return PerformanceGuardDecision::active();
    }

    let blacklisted = list_contains_process(&config.blacklist_processes, &norm_proc);
    let covers_monitor = snap
        .monitor_rect
        .map(|mr| window_covers_monitor(snap.rect, mr))
        .unwrap_or(false);

    let is_borderless_fullscreen =
        covers_monitor && !snap.is_maximized && !snap.has_window_frame;
    let triggered = blacklisted || snap.is_d3d_fullscreen || is_borderless_fullscreen;
    if !triggered {
        return PerformanceGuardDecision::active();
    }

    let active_process = if norm_proc.is_empty() {
        None
    } else {
        Some(norm_proc)
    };
    let pause_audio = config.pause_audio_on_fullscreen;

    match config.action {
        PerformanceGuardAction::PauseAll => PerformanceGuardDecision {
            status: PerformanceGuardStatus {
                state: PerformanceGuardState::PausedAll,
                active_process,
                covered_monitor_index: snap.monitor_index,
                audio_paused: pause_audio,
            },
            paused_all: true,
            paused_monitors: Vec::new(),
            throttle_fps: None,
            pause_audio,
        },
        PerformanceGuardAction::PauseCoveredMonitor => {
            if let Some(mon_idx) = snap.monitor_index {
                PerformanceGuardDecision {
                    status: PerformanceGuardStatus {
                        state: PerformanceGuardState::PausedMonitor,
                        active_process,
                        covered_monitor_index: Some(mon_idx),
                        audio_paused: pause_audio,
                    },
                    paused_all: false,
                    paused_monitors: vec![mon_idx],
                    throttle_fps: None,
                    pause_audio,
                }
            } else {
                PerformanceGuardDecision {
                    status: PerformanceGuardStatus {
                        state: PerformanceGuardState::PausedAll,
                        active_process,
                        covered_monitor_index: None,
                        audio_paused: pause_audio,
                    },
                    paused_all: true,
                    paused_monitors: Vec::new(),
                    throttle_fps: None,
                    pause_audio,
                }
            }
        }
        PerformanceGuardAction::ThrottleFps => PerformanceGuardDecision {
            status: PerformanceGuardStatus {
                state: PerformanceGuardState::Throttled,
                active_process,
                covered_monitor_index: snap.monitor_index,
                audio_paused: pause_audio,
            },
            paused_all: false,
            paused_monitors: Vec::new(),
            throttle_fps: Some(THROTTLE_FPS_CAP),
            pause_audio,
        },
    }
}

/// Callback invoked whenever the evaluated Performance Guard decision changes.
pub type GuardChangeCallback = Arc<dyn Fn(PerformanceGuardDecision) + Send + Sync>;

/// Background service polling Windows foreground windows and notification state.
pub struct PerformanceGuardService {
    config: Arc<Mutex<PerformanceGuardConfig>>,
    decision: Arc<Mutex<PerformanceGuardDecision>>,
    session_locked: Arc<AtomicBool>,
    system_suspended: Arc<AtomicBool>,
    pause_occluded: Arc<AtomicBool>,
    on_change: GuardChangeCallback,
    stop_flag: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl PerformanceGuardService {
    pub fn start(
        initial_config: PerformanceGuardConfig,
        on_change: GuardChangeCallback,
    ) -> Self {
        let initial_decision = if initial_config.enabled {
            PerformanceGuardDecision::active()
        } else {
            PerformanceGuardDecision::disabled()
        };
        let config = Arc::new(Mutex::new(initial_config));
        let decision = Arc::new(Mutex::new(initial_decision));
        let session_locked = Arc::new(AtomicBool::new(false));
        let system_suspended = Arc::new(AtomicBool::new(false));
        let pause_occluded = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::new(AtomicBool::new(false));

        let t_cfg = Arc::clone(&config);
        let t_dec = Arc::clone(&decision);
        let t_locked = Arc::clone(&session_locked);
        let t_suspended = Arc::clone(&system_suspended);
        let t_occl = Arc::clone(&pause_occluded);
        let t_cb = Arc::clone(&on_change);
        let t_stop = Arc::clone(&stop_flag);

        let worker = std::thread::Builder::new()
            .name("substrata-perf-guard".to_string())
            .spawn(move || {
                let mut probe_cache = ForegroundProbeCache::default();
                while !t_stop.load(Ordering::Acquire) {
                    let cfg = t_cfg.lock().map(|g| g.clone()).unwrap_or_default();
                    let locked_evt = t_locked.load(Ordering::Acquire);
                    let suspended_evt = t_suspended.load(Ordering::Acquire);
                    let mut next = if locked_evt || suspended_evt {
                        evaluate_performance_guard_with_system(&cfg, None, locked_evt, suspended_evt)
                    } else if cfg.enabled {
                        let probe = probe_foreground_state(&mut probe_cache);
                        evaluate_performance_guard_with_system(
                            &cfg,
                            probe.snapshot.as_ref(),
                            probe.user_not_present,
                            false,
                        )
                    } else {
                        // Still check QUNS_NOT_PRESENT on lock screen even if user disabled guard.
                        let probe = probe_foreground_state(&mut probe_cache);
                        if probe.user_not_present {
                            evaluate_performance_guard_with_system(&cfg, None, true, false)
                        } else {
                            PerformanceGuardDecision::disabled()
                        }
                    };
                    if !next.paused_all && t_occl.load(Ordering::Acquire) {
                        for idx in probe_occluded_monitors() {
                            if !next.paused_monitors.contains(&idx) {
                                next.paused_monitors.push(idx);
                            }
                        }
                        next.paused_monitors.sort_unstable();
                    }

                    let changed = {
                        if let Ok(mut g) = t_dec.lock() {
                            if *g != next {
                                *g = next.clone();
                                true
                            } else {
                                false
                            }
                        } else {
                            false
                        }
                    };
                    if changed {
                        t_cb(next);
                    }
                    std::thread::sleep(Duration::from_millis(500));
                }
            })
            .ok();

        Self {
            config,
            decision,
            session_locked,
            system_suspended,
            pause_occluded,
            on_change,
            stop_flag,
            worker,
        }
    }

    fn reevaluate_now(&self) {
        let cfg = self.config.lock().map(|g| g.clone()).unwrap_or_default();
        let locked_evt = self.session_locked.load(Ordering::Acquire);
        let suspended_evt = self.system_suspended.load(Ordering::Acquire);
        let next = if locked_evt || suspended_evt {
            evaluate_performance_guard_with_system(&cfg, None, locked_evt, suspended_evt)
        } else if cfg.enabled {
            let mut probe_cache = ForegroundProbeCache::default();
            let probe = probe_foreground_state(&mut probe_cache);
            evaluate_performance_guard_with_system(
                &cfg,
                probe.snapshot.as_ref(),
                probe.user_not_present,
                false,
            )
        } else {
            PerformanceGuardDecision::disabled()
        };
        let changed = if let Ok(mut g) = self.decision.lock() {
            if *g != next {
                *g = next.clone();
                true
            } else {
                false
            }
        } else {
            false
        };
        if changed {
            (self.on_change)(next);
        }
    }

    pub fn set_session_locked(&self, locked: bool) {
        self.session_locked.store(locked, Ordering::Release);
        self.reevaluate_now();
    }

    pub fn set_system_suspended(&self, suspended: bool) {
        self.system_suspended.store(suspended, Ordering::Release);
        self.reevaluate_now();
    }

    pub fn set_pause_occluded(&self, enabled: bool) {
        self.pause_occluded.store(enabled, Ordering::Release);
        self.reevaluate_now();
    }

    pub fn update_config(&self, next_config: PerformanceGuardConfig) {
        if let Ok(mut g) = self.config.lock() {
            *g = next_config;
        }
        self.reevaluate_now();
    }

    pub fn current_decision(&self) -> PerformanceGuardDecision {
        self.decision
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| PerformanceGuardDecision::active())
    }

    pub fn status(&self) -> PerformanceGuardStatus {
        self.current_decision().status
    }
}

impl Drop for PerformanceGuardService {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[derive(Default)]
struct ForegroundProbeCache {
    last_hwnd: isize,
    last_pid: u32,
    class_name: String,
    process_name: String,
}

struct ForegroundProbeResult {
    snapshot: Option<ForegroundWindowSnapshot>,
    user_not_present: bool,
}

#[cfg(windows)]
fn probe_foreground_state(cache: &mut ForegroundProbeCache) -> ForegroundProbeResult {
    use crate::adapters::win32_display::enumerate_monitors;
    use shared_protocol::config::RenderMode;
    use std::mem::size_of;
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{CloseHandle, RECT};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::Shell::{
        SHQueryUserNotificationState, QUNS_BUSY, QUNS_NOT_PRESENT, QUNS_RUNNING_D3D_FULL_SCREEN,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetWindowLongW, GetWindowRect,
        GetWindowThreadProcessId, IsZoomed, GWL_STYLE, WS_CAPTION, WS_MAXIMIZE, WS_THICKFRAME,
    };

    unsafe {
        let notif_state = SHQueryUserNotificationState().ok();
        let user_not_present = notif_state == Some(QUNS_NOT_PRESENT);
        let is_d3d_fullscreen = notif_state == Some(QUNS_RUNNING_D3D_FULL_SCREEN);
        let is_busy = notif_state == Some(QUNS_BUSY);

        // On Winlogon / lock screen `GetForegroundWindow()` returns NULL; check QUNS_NOT_PRESENT
        // BEFORE bailing out so the renderer never unpauses on the lock screen.
        if user_not_present {
            return ForegroundProbeResult {
                snapshot: None,
                user_not_present: true,
            };
        }

        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return ForegroundProbeResult {
                snapshot: None,
                user_not_present: false,
            };
        }

        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let hwnd_raw = hwnd.0 as isize;
        if hwnd_raw != cache.last_hwnd || pid != cache.last_pid {
            let mut class_buf = [0u16; 128];
            let class_len = GetClassNameW(hwnd, &mut class_buf);
            cache.class_name = if class_len > 0 {
                String::from_utf16_lossy(&class_buf[..class_len as usize])
            } else {
                String::new()
            };

            cache.process_name.clear();
            if pid != 0 {
                if let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                    let mut path_buf = [0u16; 512];
                    let mut size = path_buf.len() as u32;
                    if QueryFullProcessImageNameW(
                        handle,
                        PROCESS_NAME_FORMAT(0),
                        PWSTR(path_buf.as_mut_ptr()),
                        &mut size,
                    )
                    .is_ok()
                    {
                        let full = String::from_utf16_lossy(&path_buf[..size as usize]);
                        cache.process_name = normalize_exe_name(&full);
                    }
                    let _ = CloseHandle(handle);
                }
            }
            cache.last_hwnd = hwnd_raw;
            cache.last_pid = pid;
        }
        let class_name = cache.class_name.clone();
        let process_name = cache.process_name.clone();

        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        let is_maximized = IsZoomed(hwnd).as_bool() || (style & WS_MAXIMIZE.0) != 0;
        let has_window_frame = (style & (WS_CAPTION.0 | WS_THICKFRAME.0)) != 0;

        let mut win_rect = RECT::default();
        let rect = if GetWindowRect(hwnd, &mut win_rect).is_ok() {
            [
                win_rect.left,
                win_rect.top,
                win_rect.right,
                win_rect.bottom,
            ]
        } else {
            [0, 0, 0, 0]
        };

        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mon_info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let monitor_rect = if !hmon.0.is_null() && GetMonitorInfoW(hmon, &mut mon_info).as_bool() {
            let rc = mon_info.rcMonitor;
            Some([rc.left, rc.top, rc.right, rc.bottom])
        } else {
            None
        };

        let monitor_index = monitor_rect.and_then(|mr| {
            let monitors = enumerate_monitors(RenderMode::DesktopWallpaper, 0);
            monitors
                .iter()
                .find(|m| {
                    (m.x - mr[0]).abs() <= 2
                        && (m.y - mr[1]).abs() <= 2
                        && (m.width as i32 - (mr[2] - mr[0])).abs() <= 2
                        && (m.height as i32 - (mr[3] - mr[1])).abs() <= 2
                })
                .map(|m| m.index)
        });

        ForegroundProbeResult {
            snapshot: Some(ForegroundWindowSnapshot {
                class_name,
                process_name,
                rect,
                monitor_index,
                monitor_rect,
                is_d3d_fullscreen,
                is_busy,
                is_maximized,
                has_window_frame,
            }),
            user_not_present: false,
        }
    }
}

#[cfg(windows)]
fn probe_occluded_monitors() -> Vec<usize> {
    use std::ffi::c_void;
    use std::mem::size_of;
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM, RECT};
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId,
        IsIconic, IsWindowVisible, GWL_EXSTYLE, WS_EX_TOOLWINDOW,
    };

    struct EnumCtx {
        own_pid: u32,
        monitors: Vec<(usize, [i32; 4])>,
        occluded: Vec<usize>,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = unsafe { &mut *(lparam.0 as *mut EnumCtx) };
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                return BOOL(1);
            }
            let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            if (ex_style & WS_EX_TOOLWINDOW.0) != 0 {
                return BOOL(1);
            }
            let mut cloaked: u32 = 0;
            if DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                &mut cloaked as *mut u32 as *mut c_void,
                size_of::<u32>() as u32,
            )
            .is_ok()
                && cloaked != 0
            {
                return BOOL(1);
            }
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == ctx.own_pid {
                return BOOL(1);
            }
            let mut cls_buf = [0u16; 128];
            let cls_len = GetClassNameW(hwnd, &mut cls_buf);
            if cls_len > 0 {
                let cls = String::from_utf16_lossy(&cls_buf[..cls_len as usize]);
                if IGNORED_CLASSES.iter().any(|&c| c.eq_ignore_ascii_case(&cls)) {
                    return BOOL(1);
                }
            }
            let mut wr = RECT::default();
            if GetWindowRect(hwnd, &mut wr).is_err() {
                return BOOL(1);
            }
            let win_rect = [wr.left, wr.top, wr.right, wr.bottom];
            let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            if hmon.0.is_null() {
                return BOOL(1);
            }
            let mut mi = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(hmon, &mut mi).as_bool() {
                return BOOL(1);
            }
            let work = [
                mi.rcWork.left,
                mi.rcWork.top,
                mi.rcWork.right,
                mi.rcWork.bottom,
            ];
            let mr = [
                mi.rcMonitor.left,
                mi.rcMonitor.top,
                mi.rcMonitor.right,
                mi.rcMonitor.bottom,
            ];
            if coverage_ratio(win_rect, work) >= 0.95 {
                if let Some((idx, _)) = ctx.monitors.iter().find(|(_, m)| {
                    (m[0] - mr[0]).abs() <= 2
                        && (m[1] - mr[1]).abs() <= 2
                        && (m[2] - mr[2]).abs() <= 2
                        && (m[3] - mr[3]).abs() <= 2
                }) {
                    if !ctx.occluded.contains(idx) {
                        ctx.occluded.push(*idx);
                    }
                }
            }
        }
        BOOL(1)
    }

    let raw_monitors =
        crate::adapters::win32_display::enumerate_monitors(shared_protocol::config::RenderMode::DesktopWallpaper, 0);
    let monitors: Vec<(usize, [i32; 4])> = raw_monitors
        .into_iter()
        .map(|m| (m.index, [m.x, m.y, m.x + m.width as i32, m.y + m.height as i32]))
        .collect();
    if monitors.is_empty() {
        return Vec::new();
    }
    let mut ctx = EnumCtx {
        own_pid: unsafe { GetCurrentProcessId() },
        monitors,
        occluded: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM(&mut ctx as *mut EnumCtx as isize));
    }
    ctx.occluded.sort_unstable();
    ctx.occluded
}

#[cfg(not(windows))]
fn probe_occluded_monitors() -> Vec<usize> {
    Vec::new()
}

#[cfg(not(windows))]
fn probe_foreground_state() -> ForegroundProbeResult {
    ForegroundProbeResult {
        snapshot: None,
        user_not_present: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game_snapshot(mon_idx: usize, is_d3d: bool) -> ForegroundWindowSnapshot {
        ForegroundWindowSnapshot {
            class_name: "GameWindowClass".to_string(),
            process_name: "cyberpunk2077.exe".to_string(),
            rect: [0, 0, 1920, 1080],
            monitor_index: Some(mon_idx),
            monitor_rect: Some([0, 0, 1920, 1080]),
            is_d3d_fullscreen: is_d3d,
            is_busy: false,
            is_maximized: false,
            has_window_frame: false,
        }
    }

    #[test]
    fn pause_all_on_d3d_fullscreen_and_borderless_window() {
        let cfg = PerformanceGuardConfig {
            enabled: true,
            action: PerformanceGuardAction::PauseAll,
            pause_audio_on_fullscreen: false,
            whitelist_processes: vec![],
            blacklist_processes: vec![],
        };

        let d3d = evaluate_performance_guard(&cfg, Some(&game_snapshot(0, true)));
        assert_eq!(d3d.status.state, PerformanceGuardState::PausedAll);
        assert!(d3d.paused_all);
        assert!(!d3d.pause_audio);
        assert_eq!(d3d.status.active_process.as_deref(), Some("cyberpunk2077.exe"));

        // Borderless fullscreen window covering monitor also triggers.
        let borderless = evaluate_performance_guard(&cfg, Some(&game_snapshot(0, false)));
        assert_eq!(borderless.status.state, PerformanceGuardState::PausedAll);
        assert!(borderless.paused_all);
    }

    #[test]
    fn pause_covered_monitor_only_pauses_target_monitor() {
        let cfg = PerformanceGuardConfig {
            enabled: true,
            action: PerformanceGuardAction::PauseCoveredMonitor,
            pause_audio_on_fullscreen: false,
            whitelist_processes: vec![],
            blacklist_processes: vec![],
        };

        let dec = evaluate_performance_guard(&cfg, Some(&game_snapshot(1, true)));
        assert_eq!(dec.status.state, PerformanceGuardState::PausedMonitor);
        assert!(!dec.paused_all);
        assert_eq!(dec.paused_monitors, vec![1]);
        assert_eq!(dec.status.covered_monitor_index, Some(1));
    }

    #[test]
    fn throttle_fps_caps_to_15_fps() {
        let cfg = PerformanceGuardConfig {
            enabled: true,
            action: PerformanceGuardAction::ThrottleFps,
            pause_audio_on_fullscreen: false,
            whitelist_processes: vec![],
            blacklist_processes: vec![],
        };

        let dec = evaluate_performance_guard(&cfg, Some(&game_snapshot(0, true)));
        assert_eq!(dec.status.state, PerformanceGuardState::Throttled);
        assert!(!dec.paused_all);
        assert!(dec.paused_monitors.is_empty());
        assert_eq!(dec.throttle_fps, Some(15));
    }

    #[test]
    fn ignores_desktop_shell_and_substrata_windows() {
        let cfg = PerformanceGuardConfig::default();
        for cls in ["Progman", "WorkerW", "Shell_TrayWnd", "SubstrataRendererSurfaceWindow"] {
            let snap = ForegroundWindowSnapshot {
                class_name: cls.to_string(),
                process_name: "explorer.exe".to_string(),
                rect: [0, 0, 1920, 1080],
                monitor_index: Some(0),
                monitor_rect: Some([0, 0, 1920, 1080]),
                is_d3d_fullscreen: true,
                is_busy: true,
                is_maximized: false,
                has_window_frame: false,
            };
            let dec = evaluate_performance_guard(&cfg, Some(&snap));
            assert_eq!(dec.status.state, PerformanceGuardState::Active, "class {cls} should be ignored");
            assert!(!dec.paused_all);
        }

        let self_app = ForegroundWindowSnapshot {
            class_name: "WindowClass".to_string(),
            process_name: "core-daemon.exe".to_string(),
            rect: [0, 0, 1920, 1080],
            monitor_index: Some(0),
            monitor_rect: Some([0, 0, 1920, 1080]),
            is_d3d_fullscreen: true,
            is_busy: false,
            is_maximized: false,
            has_window_frame: false,
        };
        assert_eq!(
            evaluate_performance_guard(&cfg, Some(&self_app)).status.state,
            PerformanceGuardState::Active
        );
    }

    #[test]
    fn whitelist_and_blacklist_override_detection() {
        let cfg = PerformanceGuardConfig {
            enabled: true,
            action: PerformanceGuardAction::PauseAll,
            pause_audio_on_fullscreen: false,
            whitelist_processes: vec!["chrome.exe".to_string()],
            blacklist_processes: vec!["blender".to_string()],
        };

        // Whitelisted browser in fullscreen stays Active.
        let browser = ForegroundWindowSnapshot {
            class_name: "Chrome_WidgetWin_1".to_string(),
            process_name: "chrome.exe".to_string(),
            rect: [0, 0, 1920, 1080],
            monitor_index: Some(0),
            monitor_rect: Some([0, 0, 1920, 1080]),
            is_d3d_fullscreen: true,
            is_busy: false,
            is_maximized: false,
            has_window_frame: false,
        };
        assert_eq!(
            evaluate_performance_guard(&cfg, Some(&browser)).status.state,
            PerformanceGuardState::Active
        );

        // Blacklisted windowed app pauses immediately.
        let blender = ForegroundWindowSnapshot {
            class_name: "GHOST_WindowClass".to_string(),
            process_name: "blender.exe".to_string(),
            rect: [100, 100, 1280, 720],
            monitor_index: Some(0),
            monitor_rect: Some([0, 0, 1920, 1080]),
            is_d3d_fullscreen: false,
            is_busy: false,
            is_maximized: false,
            has_window_frame: true,
        };
        assert_eq!(
            evaluate_performance_guard(&cfg, Some(&blender)).status.state,
            PerformanceGuardState::PausedAll
        );
    }

    #[test]
    fn pause_audio_on_fullscreen_follows_config_flag() {
        let mut cfg = PerformanceGuardConfig::default();
        cfg.pause_audio_on_fullscreen = true;
        let dec = evaluate_performance_guard(&cfg, Some(&game_snapshot(0, true)));
        assert!(dec.pause_audio);
        assert!(dec.status.audio_paused);

        cfg.enabled = false;
        let off = evaluate_performance_guard(&cfg, Some(&game_snapshot(0, true)));
        assert_eq!(off.status.state, PerformanceGuardState::Disabled);
        assert!(!off.pause_audio);
    }

    #[test]
    fn session_lock_and_suspend_pause_unconditionally_even_when_disabled() {
        let mut cfg = PerformanceGuardConfig::default();
        cfg.enabled = false;
        cfg.pause_audio_on_fullscreen = false;

        let locked = evaluate_performance_guard_with_system(&cfg, None, true, false);
        assert_eq!(locked.status.state, PerformanceGuardState::PausedAll);
        assert!(locked.paused_all);
        assert!(!locked.pause_audio);

        let suspended = evaluate_performance_guard_with_system(&cfg, None, false, true);
        assert_eq!(suspended.status.state, PerformanceGuardState::PausedAll);
        assert!(suspended.paused_all);
        assert!(suspended.pause_audio);

        // Null foreground window with no lock/suspend stays Active when enabled.
        cfg.enabled = true;
        let normal = evaluate_performance_guard_with_system(&cfg, None, false, false);
        assert_eq!(normal.status.state, PerformanceGuardState::Active);
        assert!(!normal.paused_all);
    }

    #[test]
    fn maximized_browser_ide_and_framed_windows_do_not_pause() {
        let cfg = PerformanceGuardConfig::default();

        // Maximized browser with frame overhang and spurious QUNS_BUSY must stay Active.
        let max_browser = ForegroundWindowSnapshot {
            class_name: "Chrome_WidgetWin_1".to_string(),
            process_name: "chrome.exe".to_string(),
            rect: [-8, -8, 1928, 1088],
            monitor_index: Some(0),
            monitor_rect: Some([0, 0, 1920, 1080]),
            is_d3d_fullscreen: false,
            is_busy: true,
            is_maximized: true,
            has_window_frame: true,
        };
        let dec_browser = evaluate_performance_guard(&cfg, Some(&max_browser));
        assert_eq!(dec_browser.status.state, PerformanceGuardState::Active);
        assert!(!dec_browser.paused_all);

        // Maximized frameless IDE / custom-titlebar window must stay Active.
        let max_ide = ForegroundWindowSnapshot {
            class_name: "Chrome_WidgetWin_1".to_string(),
            process_name: "code.exe".to_string(),
            rect: [0, 0, 1920, 1080],
            monitor_index: Some(0),
            monitor_rect: Some([0, 0, 1920, 1080]),
            is_d3d_fullscreen: false,
            is_busy: false,
            is_maximized: true,
            has_window_frame: false,
        };
        let dec_ide = evaluate_performance_guard(&cfg, Some(&max_ide));
        assert_eq!(dec_ide.status.state, PerformanceGuardState::Active);
        assert!(!dec_ide.paused_all);

        // Framed non-maximized window covering the monitor rect must stay Active.
        let framed = ForegroundWindowSnapshot {
            class_name: "ApplicationFrameWindow".to_string(),
            process_name: "explorer.exe".to_string(),
            rect: [0, 0, 1920, 1080],
            monitor_index: Some(0),
            monitor_rect: Some([0, 0, 1920, 1080]),
            is_d3d_fullscreen: false,
            is_busy: false,
            is_maximized: false,
            has_window_frame: true,
        };
        let dec_framed = evaluate_performance_guard(&cfg, Some(&framed));
        assert_eq!(dec_framed.status.state, PerformanceGuardState::Active);
        assert!(!dec_framed.paused_all);

        // Control Center process is always ignored even if frameless fullscreen.
        let cc = ForegroundWindowSnapshot {
            class_name: "TauriWindow".to_string(),
            process_name: "substrata control center.exe".to_string(),
            rect: [0, 0, 1920, 1080],
            monitor_index: Some(0),
            monitor_rect: Some([0, 0, 1920, 1080]),
            is_d3d_fullscreen: false,
            is_busy: false,
            is_maximized: false,
            has_window_frame: false,
        };
        let dec_cc = evaluate_performance_guard(&cfg, Some(&cc));
        assert_eq!(dec_cc.status.state, PerformanceGuardState::Active);
        assert!(!dec_cc.paused_all);
    }

    #[test]
    fn coverage_ratio_computes_overlap_correctly() {
        assert!((coverage_ratio([0, 0, 1920, 1080], [0, 0, 1920, 1080]) - 1.0).abs() < 1e-6);
        assert!((coverage_ratio([0, 0, 960, 1080], [0, 0, 1920, 1080]) - 0.5).abs() < 1e-6);
        assert_eq!(coverage_ratio([2000, 0, 3000, 1080], [0, 0, 1920, 1080]), 0.0);
        assert_eq!(coverage_ratio([0, 0, 100, 100], [0, 0, 0, 0]), 0.0);
    }
}
