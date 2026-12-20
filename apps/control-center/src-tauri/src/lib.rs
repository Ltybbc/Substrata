//! Tauri 2 Thin UI backend for Substrata Control Center.
//!
//! Communicates with `core-daemon` via Named Pipes (`CONTROL_PIPE_NAME`) and streams
//! lock-free 64-band FFT + energy telemetry from Windows Shared Memory (`DEFAULT_SHM_NAME`).
//! Closing the window terminates the entire `control-center` process cleanly (0 MB RAM in background).

pub mod ipc_client;

use serde::Serialize;
use shared_protocol::config::AppLocale;
use shared_protocol::i18n::{tr_format, TextKey};
use shared_protocol::ipc::{FullStateSnapshot, IpcCommand, IpcResponse};
use shared_protocol::ports::SharedMemoryRegion;
use shared_protocol::shm::DEFAULT_SHM_NAME;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::ipc::Channel;
use tauri::{Manager, WindowEvent};

#[cfg(windows)]
use shared_protocol::adapters::win32_shm::WindowsSharedMemory;

#[derive(Debug, Clone, Serialize)]
pub struct TelemetryFrame {
    pub bass: f32,
    pub mid: f32,
    pub high: f32,
    pub overall: f32,
    pub spectral_flux: f32,
    pub master_muted: bool,
    pub active_source_loopback: bool,
    pub spectrum: Vec<f32>,
    pub cursor_norm_x: f32,
    pub cursor_norm_y: f32,
    pub timestamp_us: u64,
}

struct TelemetryStreamState {
    cancel_token: Mutex<Option<Arc<AtomicBool>>>,
    paused: Arc<AtomicBool>,
}

impl Default for TelemetryStreamState {
    fn default() -> Self {
        Self {
            cancel_token: Mutex::new(None),
            paused: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl TelemetryStreamState {
    fn replace_token(&self) -> Arc<AtomicBool> {
        let mut guard = self.cancel_token.lock().expect("telemetry token mutex");
        if let Some(prev) = guard.take() {
            prev.store(true, Ordering::Release);
        }
        let next = Arc::new(AtomicBool::new(false));
        *guard = Some(Arc::clone(&next));
        next
    }

    fn cancel_all(&self) {
        if let Ok(mut guard) = self.cancel_token.lock() {
            if let Some(prev) = guard.take() {
                prev.store(true, Ordering::Release);
            }
        }
    }
}

#[tauri::command]
fn set_telemetry_paused(paused: bool, state: tauri::State<'_, TelemetryStreamState>) {
    state.paused.store(paused, Ordering::Release);
}

#[tauri::command]
async fn set_autostart(enabled: bool) -> Result<IpcResponse, String> {
    ipc_client::send_command(IpcCommand::SetAutostart { enabled }).await
}

#[tauri::command]
fn set_ui_locale(locale: AppLocale) {
    ipc_client::set_cached_locale(locale);
}

#[tauri::command]
fn set_window_glass_effect(window: tauri::WebviewWindow, enabled: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        use windows::core::{s, w};
        use windows::Win32::Foundation::HWND;
        use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};
        use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

        #[repr(C)]
        struct AccentPolicy {
            accent_state: u32,
            accent_flags: u32,
            gradient_color: u32,
            animation_id: u32,
        }

        #[repr(C)]
        struct WindowCompositionAttribData {
            attrib: u32,
            pv_data: *mut c_void,
            cb_data: usize,
        }

        type SetWindowCompositionAttributeFn =
            unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> i32;

        const DWMWA_SYSTEMBACKDROP_TYPE_ID: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(38);
        const DWMSBT_NONE: u32 = 1;
        const WCA_ACCENT_POLICY: u32 = 19;
        const ACCENT_DISABLED: u32 = 0;
        const ACCENT_ENABLE_ACRYLICBLURBEHIND: u32 = 4;

        let raw_hwnd = window.hwnd().map_err(|e| e.to_string())?.0;
        let hwnd = HWND(raw_hwnd);

        unsafe {
            // Clear Windows 11 system backdrop so DWM never swaps to an opaque fallback on focus loss.
            let backdrop: u32 = DWMSBT_NONE;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE_ID,
                (&backdrop as *const u32).cast::<c_void>(),
                std::mem::size_of::<u32>() as u32,
            );

            let user32 = GetModuleHandleW(w!("user32.dll")).map_err(|e| e.to_string())?;
            if let Some(proc_addr) = GetProcAddress(user32, s!("SetWindowCompositionAttribute")) {
                let func: SetWindowCompositionAttributeFn = std::mem::transmute(proc_addr);
                let mut policy = if enabled {
                    AccentPolicy {
                        accent_state: ACCENT_ENABLE_ACRYLICBLURBEHIND,
                        accent_flags: 2,
                        // ABGR: ~60% alpha dark obsidian tint (remains translucent when unfocused).
                        gradient_color: 0x9916_0E0A,
                        animation_id: 0,
                    }
                } else {
                    AccentPolicy {
                        accent_state: ACCENT_DISABLED,
                        accent_flags: 0,
                        gradient_color: 0,
                        animation_id: 0,
                    }
                };
                let mut data = WindowCompositionAttribData {
                    attrib: WCA_ACCENT_POLICY,
                    pv_data: (&mut policy as *mut AccentPolicy).cast::<c_void>(),
                    cb_data: std::mem::size_of::<AccentPolicy>(),
                };
                let _ = func(hwnd, &mut data);
            }
        }
    }

    #[cfg(not(windows))]
    {
        let _ = (window, enabled);
    }

    Ok(())
}

#[tauri::command]
async fn send_daemon_command(cmd: IpcCommand) -> Result<IpcResponse, String> {
    ipc_client::send_command(cmd).await
}

#[tauri::command]
async fn get_full_state() -> Result<FullStateSnapshot, String> {
    match ipc_client::send_command(IpcCommand::GetFullState).await? {
        IpcResponse::FullState { state } => {
            ipc_client::set_cached_locale(state.config.locale);
            Ok(*state)
        }
        IpcResponse::Error { message } => Err(message),
        other => {
            let resp_str = format!("{other:?}");
            Err(tr_format(
                ipc_client::cached_locale(),
                TextKey::ErrUnexpectedIpcResponse,
                &[("resp", &resp_str)],
            ))
        }
    }
}

#[tauri::command]
fn open_folder(path: String) -> Result<(), String> {
    let locale = ipc_client::cached_locale();
    let target = PathBuf::from(&path);
    if !target.exists() {
        std::fs::create_dir_all(&target).map_err(|e| {
            let path_str = target.display().to_string();
            let err_str = e.to_string();
            tr_format(
                locale,
                TextKey::ErrCreateFolderFailed,
                &[("path", &path_str), ("err", &err_str)],
            )
        })?;
    }
    #[cfg(windows)]
    {
        Command::new("explorer.exe").arg(&target).spawn().map_err(|e| {
            let err_str = e.to_string();
            tr_format(locale, TextKey::ErrOpenExplorerFailed, &[("err", &err_str)])
        })?;
    }
    Ok(())
}

#[tauri::command]
fn start_telemetry_stream(
    window: tauri::WebviewWindow,
    on_frame: Channel<TelemetryFrame>,
    state: tauri::State<'_, TelemetryStreamState>,
) -> Result<(), String> {
    let cancel = state.replace_token();
    let paused = Arc::clone(&state.paused);

    tauri::async_runtime::spawn(async move {
        #[cfg(windows)]
        let shm = WindowsSharedMemory::create_or_open(DEFAULT_SHM_NAME).ok();

        let mut ticker = tokio::time::interval(Duration::from_millis(22));
        let mut last_timestamp_us: u64 = u64::MAX;
        loop {
            ticker.tick().await;
            if cancel.load(Ordering::Acquire) {
                break;
            }
            if paused.load(Ordering::Acquire) || window.is_minimized().unwrap_or(false) {
                tokio::time::sleep(Duration::from_millis(120)).await;
                continue;
            }

            let maybe_frame = {
                #[cfg(windows)]
                {
                    if let Some(region) = &shm {
                        let snap = region.block().read_snapshot();
                        if snap.timestamp_us == last_timestamp_us {
                            None
                        } else {
                            last_timestamp_us = snap.timestamp_us;
                            Some(TelemetryFrame {
                                bass: snap.bass,
                                mid: snap.mid,
                                high: snap.high,
                                overall: snap.overall,
                                spectral_flux: snap.spectral_flux,
                                master_muted: snap.master_muted,
                                active_source_loopback: snap.active_source_loopback,
                                spectrum: snap.spectrum.to_vec(),
                                cursor_norm_x: snap.cursor_norm_x,
                                cursor_norm_y: snap.cursor_norm_y,
                                timestamp_us: snap.timestamp_us,
                            })
                        }
                    } else if last_timestamp_us == 0 {
                        None
                    } else {
                        last_timestamp_us = 0;
                        Some(TelemetryFrame {
                            bass: 0.0,
                            mid: 0.0,
                            high: 0.0,
                            overall: 0.0,
                            spectral_flux: 0.0,
                            master_muted: false,
                            active_source_loopback: false,
                            spectrum: vec![0.0; 64],
                            cursor_norm_x: 0.5,
                            cursor_norm_y: 0.5,
                            timestamp_us: 0,
                        })
                    }
                }
                #[cfg(not(windows))]
                {
                    if last_timestamp_us == 0 {
                        None
                    } else {
                        last_timestamp_us = 0;
                        Some(TelemetryFrame {
                            bass: 0.0,
                            mid: 0.0,
                            high: 0.0,
                            overall: 0.0,
                            spectral_flux: 0.0,
                            master_muted: false,
                            active_source_loopback: false,
                            spectrum: vec![0.0; 64],
                            cursor_norm_x: 0.5,
                            cursor_norm_y: 0.5,
                            timestamp_us: 0,
                        })
                    }
                }
            };

            if let Some(frame) = maybe_frame {
                if on_frame.send(frame).is_err() {
                    break;
                }
            }
        }
    });

    Ok(())
}

#[cfg(windows)]
struct SingleInstanceGuard(windows::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl SingleInstanceGuard {
    fn acquire() -> Option<Self> {
        use windows::core::w;
        use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
        use windows::Win32::System::Threading::CreateMutexW;

        let handle = unsafe {
            CreateMutexW(None, true, w!(r"Local\SubstrataControlCenter_SingleInstance"))
        }
        .ok()?;
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            unsafe {
                let _ = CloseHandle(handle);
            }
            return None;
        }
        Some(Self(handle))
    }
}

#[cfg(windows)]
impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

#[cfg(windows)]
fn focus_existing_control_center() {
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextW, IsWindowVisible, SetForegroundWindow, ShowWindow, SW_RESTORE,
    };

    const TITLES: [&str; 2] = [
        "Substrata Control Center",
        "Substrata — Центр управления",
    ];

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let mut buf = [0u16; 256];
        let len = GetWindowTextW(hwnd, &mut buf) as usize;
        if len == 0 {
            return BOOL(1);
        }
        let title = String::from_utf16_lossy(&buf[..len]);
        if TITLES.iter().any(|&t| title == t) {
            let out = lparam.0 as *mut Option<HWND>;
            *out = Some(hwnd);
            return BOOL(0);
        }
        BOOL(1)
    }

    let mut found: Option<HWND> = None;
    let _ = unsafe { EnumWindows(Some(enum_cb), LPARAM((&mut found as *mut _) as isize)) };
    if let Some(hwnd) = found {
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(windows)]
    let Some(_instance_guard) = SingleInstanceGuard::acquire() else {
        focus_existing_control_center();
        return;
    };

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(TelemetryStreamState::default())
        .invoke_handler(tauri::generate_handler![
            set_ui_locale,
            set_window_glass_effect,
            send_daemon_command,
            get_full_state,
            open_folder,
            start_telemetry_stream,
            set_telemetry_paused,
            set_autostart
        ])
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { .. } = event {
                window.state::<TelemetryStreamState>().cancel_all();
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running Substrata Control Center");
}
