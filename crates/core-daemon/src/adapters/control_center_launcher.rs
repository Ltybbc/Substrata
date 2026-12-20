//! Launcher for the Thin UI `control-center.exe` process.
//!
//! Focuses an already-open Control Center window regardless of active UI locale;
//! otherwise spawns `control-center.exe` as an independent process so closing it releases all UI RAM.

use anyhow::Context;
use std::path::PathBuf;
use std::process::Command;
use tracing::info;
use windows::core::{BOOL, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, SetForegroundWindow,
    ShowWindow, SW_RESTORE,
};

pub const CONTROL_CENTER_WINDOW_TITLES: [&str; 2] = [
    "Substrata Control Center",
    "Substrata — Центр управления",
];

fn hwnd_matches_control_center(hwnd: HWND) -> bool {
    if unsafe { !IsWindowVisible(hwnd).as_bool() } {
        return false;
    }
    let mut title_buf = [0u16; 256];
    let title_len = unsafe { GetWindowTextW(hwnd, &mut title_buf) } as usize;
    if title_len == 0 {
        return false;
    }
    let title = String::from_utf16_lossy(&title_buf[..title_len]);

    if CONTROL_CENTER_WINDOW_TITLES.iter().any(|&t| title == t) {
        return true;
    }
    if !title.starts_with("Substrata") {
        return false;
    }

    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == 0 {
        return false;
    }
    let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return false;
    };
    let mut path_buf = [0u16; 512];
    let mut size = path_buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_FORMAT(0),
            PWSTR(path_buf.as_mut_ptr()),
            &mut size,
        )
    }
    .is_ok();
    unsafe {
        let _ = CloseHandle(handle);
    }
    if !ok {
        return false;
    }
    let exe_path = String::from_utf16_lossy(&path_buf[..size as usize]).to_ascii_lowercase();
    exe_path.ends_with(r"\control-center.exe") || exe_path == "control-center.exe"
}

unsafe extern "system" fn enum_windows_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let out_ptr = lparam.0 as *mut Option<HWND>;
    if hwnd_matches_control_center(hwnd) {
        *out_ptr = Some(hwnd);
        return BOOL(0);
    }
    BOOL(1)
}

/// Finds an already-running Control Center window regardless of active EN/RU locale.
pub fn find_control_center_window() -> Option<HWND> {
    let mut found: Option<HWND> = None;
    let _ = unsafe { EnumWindows(Some(enum_windows_cb), LPARAM((&mut found as *mut _) as isize)) };
    found
}

/// Focuses an existing Control Center window or spawns `control-center.exe`.
pub fn open_or_focus_control_center() -> anyhow::Result<()> {
    if let Some(hwnd) = find_control_center_window() {
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        }
        info!("Focused existing Control Center window");
        return Ok(());
    }

    let exe = resolve_control_center_exe()?;
    info!(exe = %exe.display(), "Launching Substrata Control Center");
    Command::new(&exe)
        .spawn()
        .with_context(|| format!("failed to launch {}", exe.display()))?;
    Ok(())
}

fn resolve_control_center_exe() -> anyhow::Result<PathBuf> {
    let current = std::env::current_exe().context("failed to determine current_exe")?;
    let mut candidates = Vec::new();
    if let Some(dir) = current.parent() {
        candidates.push(dir.join("control-center.exe"));
    }
    candidates.extend([
        PathBuf::from("target/debug/control-center.exe"),
        PathBuf::from("target/release/control-center.exe"),
        PathBuf::from("apps/control-center/src-tauri/target/debug/control-center.exe"),
        PathBuf::from("apps/control-center/src-tauri/target/release/control-center.exe"),
    ]);

    for candidate in candidates {
        if candidate.exists() {
            return Ok(candidate);
        }
    }

    Ok(PathBuf::from("control-center.exe"))
}
