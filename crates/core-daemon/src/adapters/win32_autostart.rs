//! Windows Run-key autostart management (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`).

use anyhow::Context;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ, REG_VALUE_TYPE,
};

const RUN_SUBKEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const VALUE_NAME: PCWSTR = w!("Substrata");

struct RegKeyGuard(HKEY);

impl Drop for RegKeyGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

/// Returns `true` if Substrata is currently registered to launch at Windows sign-in.
pub fn is_autostart_enabled() -> bool {
    let mut hkey = HKEY::default();
    let status = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, Some(0), KEY_READ, &mut hkey) };
    if status != ERROR_SUCCESS {
        return false;
    }
    let _guard = RegKeyGuard(hkey);

    let mut value_type = REG_VALUE_TYPE::default();
    let mut byte_len = 0u32;
    let status = unsafe {
        RegQueryValueExW(
            hkey,
            VALUE_NAME,
            None,
            Some(&mut value_type),
            None,
            Some(&mut byte_len),
        )
    };
    status == ERROR_SUCCESS && value_type == REG_SZ && byte_len > 2
}

/// Adds or removes the `"Substrata"` value under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
pub fn set_autostart_enabled(enabled: bool) -> anyhow::Result<()> {
    let mut hkey = HKEY::default();
    let status =
        unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, Some(0), KEY_SET_VALUE, &mut hkey) };
    if status != ERROR_SUCCESS {
        return Err(anyhow::anyhow!("RegOpenKeyExW failed with code {}", status.0));
    }
    let _guard = RegKeyGuard(hkey);

    if enabled {
        let exe = std::env::current_exe().context("failed to resolve current_exe")?;
        let quoted = format!("\"{}\"", exe.display());
        let wide: Vec<u16> = quoted.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes = unsafe {
            std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * std::mem::size_of::<u16>())
        };
        let status = unsafe { RegSetValueExW(hkey, VALUE_NAME, Some(0), REG_SZ, Some(bytes)) };
        if status != ERROR_SUCCESS {
            return Err(anyhow::anyhow!("RegSetValueExW failed with code {}", status.0));
        }
    } else {
        let status = unsafe { RegDeleteValueW(hkey, VALUE_NAME) };
        if status != ERROR_SUCCESS && status != ERROR_FILE_NOT_FOUND {
            return Err(anyhow::anyhow!("RegDeleteValueW failed with code {}", status.0));
        }
    }

    Ok(())
}
