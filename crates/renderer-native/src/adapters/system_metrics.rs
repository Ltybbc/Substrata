//! Lightweight Windows system CPU / RAM metrics sampler for the Desktop HUD.

use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SystemMetrics {
    pub cpu_percent: f32,
    pub ram_percent: f32,
    pub ram_used_gb: f32,
    pub ram_total_gb: f32,
}

impl Default for SystemMetrics {
    fn default() -> Self {
        Self {
            cpu_percent: 0.0,
            ram_percent: 0.0,
            ram_used_gb: 0.0,
            ram_total_gb: 0.0,
        }
    }
}

/// Computes CPU utilization percentage from two `(idle, kernel, user)` tick snapshots.
///
/// Note: Win32 `GetSystemTimes` kernel time INCLUDES idle time.
pub fn compute_cpu_percent(prev: (u64, u64, u64), curr: (u64, u64, u64)) -> f32 {
    let d_idle = curr.0.saturating_sub(prev.0);
    let d_kernel = curr.1.saturating_sub(prev.1);
    let d_user = curr.2.saturating_sub(prev.2);
    let total = d_kernel.saturating_add(d_user);
    if total == 0 {
        return 0.0;
    }
    let busy = d_kernel.saturating_sub(d_idle).saturating_add(d_user);
    ((busy as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32
}

/// Polls CPU and RAM usage at most once per second without allocating.
pub struct SystemMetricsSampler {
    last_sample_at: Option<Instant>,
    prev_times: Option<(u64, u64, u64)>,
    current: SystemMetrics,
}

impl Default for SystemMetricsSampler {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemMetricsSampler {
    pub fn new() -> Self {
        Self {
            last_sample_at: None,
            prev_times: None,
            current: SystemMetrics::default(),
        }
    }

    pub fn sample_if_due(&mut self) -> SystemMetrics {
        let due = match self.last_sample_at {
            None => true,
            Some(t) => t.elapsed() >= Duration::from_secs(1),
        };
        if !due {
            return self.current;
        }
        self.last_sample_at = Some(Instant::now());

        #[cfg(windows)]
        {
            if let Some(times) = read_system_times() {
                if let Some(prev) = self.prev_times {
                    self.current.cpu_percent = compute_cpu_percent(prev, times);
                }
                self.prev_times = Some(times);
            }
            if let Some((pct, used_gb, total_gb)) = read_memory_status() {
                self.current.ram_percent = pct;
                self.current.ram_used_gb = used_gb;
                self.current.ram_total_gb = total_gb;
            }
        }

        self.current
    }
}

#[cfg(windows)]
fn read_system_times() -> Option<(u64, u64, u64)> {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::GetSystemTimes;

    fn ft_to_u64(ft: FILETIME) -> u64 {
        ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
    }

    let mut idle = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    unsafe {
        GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).ok()?;
    }
    Some((ft_to_u64(idle), ft_to_u64(kernel), ft_to_u64(user)))
}

#[cfg(windows)]
fn read_memory_status() -> Option<(f32, f32, f32)> {
    use std::mem::size_of;
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    let mut mem = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    unsafe {
        GlobalMemoryStatusEx(&mut mem).ok()?;
    }
    let total = mem.ullTotalPhys as f64;
    let avail = mem.ullAvailPhys as f64;
    let used = (total - avail).max(0.0);
    let pct = if total > 0.0 {
        ((used / total) * 100.0).clamp(0.0, 100.0) as f32
    } else {
        mem.dwMemoryLoad as f32
    };
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    Some((pct, (used / GIB) as f32, (total / GIB) as f32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_delta_excludes_idle_from_kernel_time() {
        // Prev: idle=100, kernel=200, user=100
        // Curr: idle=150 (+50), kernel=270 (+70, so 20 busy kernel), user=130 (+30 busy user)
        // Total = 70 + 30 = 100; busy = 20 + 30 = 50 -> 50%
        let pct = compute_cpu_percent((100, 200, 100), (150, 270, 130));
        assert!((pct - 50.0).abs() < 1e-4, "expected 50%, got {pct}");

        assert_eq!(compute_cpu_percent((100, 200, 100), (100, 200, 100)), 0.0);
    }
}
