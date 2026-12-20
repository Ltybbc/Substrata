//! Background 1 s automation rules evaluator ("If -> Then").

use shared_protocol::automation::{AutomationContext, AutomationEngine, ResolvedActions};
use shared_protocol::ipc::MediaPlaybackStatus;
use std::collections::HashSet;
use std::time::{Duration, Instant};

#[cfg(windows)]
pub fn sample_running_processes() -> HashSet<String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    let mut out = HashSet::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return out;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                if len > 0 {
                    let name = String::from_utf16_lossy(&entry.szExeFile[..len])
                        .trim()
                        .to_ascii_lowercase();
                    if !name.is_empty() {
                        out.insert(name);
                    }
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    out
}

#[cfg(not(windows))]
pub fn sample_running_processes() -> HashSet<String> {
    HashSet::new()
}

#[cfg(windows)]
pub fn sample_on_battery() -> bool {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

    let mut status = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut status) }.is_ok() {
        // ACLineStatus == 0 means offline (running on battery).
        status.ACLineStatus == 0
    } else {
        false
    }
}

#[cfg(not(windows))]
pub fn sample_on_battery() -> bool {
    false
}

#[cfg(windows)]
pub fn sample_local_hour() -> u8 {
    use windows::Win32::System::SystemInformation::GetLocalTime;

    let st = unsafe { GetLocalTime() };
    (st.wHour as u8) % 24
}

#[cfg(not(windows))]
pub fn sample_local_hour() -> u8 {
    12
}

pub fn build_context(playback_status: MediaPlaybackStatus) -> AutomationContext {
    AutomationContext {
        running_processes: sample_running_processes(),
        hour: sample_local_hour(),
        music_playing: playback_status == MediaPlaybackStatus::Playing,
        on_battery: sample_on_battery(),
    }
}

pub struct AutomationTickState {
    engine: AutomationEngine,
    started_at: Instant,
    last_resolved: ResolvedActions,
}

impl Default for AutomationTickState {
    fn default() -> Self {
        Self::new()
    }
}

impl AutomationTickState {
    pub fn new() -> Self {
        Self {
            engine: AutomationEngine::new(AutomationEngine::DEFAULT_HYSTERESIS),
            started_at: Instant::now(),
            last_resolved: ResolvedActions::default(),
        }
    }

    /// Evaluates `rules` and returns `Some(next)` only when resolved actions change.
    pub fn tick(
        &mut self,
        rules: &[shared_protocol::automation::AutomationRule],
        ctx: &AutomationContext,
    ) -> Option<ResolvedActions> {
        let now: Duration = self.started_at.elapsed();
        let next = self.engine.evaluate(rules, ctx, now);
        if next != self.last_resolved {
            self.last_resolved = next.clone();
            Some(next)
        } else {
            None
        }
    }
}
