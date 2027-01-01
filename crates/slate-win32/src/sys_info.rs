//! Real Windows system status & resource monitoring (CPU, RAM, battery).
//! Uses documented Win32 APIs (`GetSystemTimes`, `GlobalMemoryStatusEx`,
//! `GetSystemPowerStatus`) with no mock values.

use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;

/// Snapshot of real system resource usage.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemSnapshot {
    pub cpu_percent: u8,
    pub ram_percent: u8,
    pub ram_used_gb: f32,
    pub ram_total_gb: f32,
}

/// Stateful CPU/RAM sampler using `GetSystemTimes` deltas.
#[derive(Debug, Default)]
pub struct SystemMonitor {
    prev_idle: u64,
    prev_kernel: u64,
    prev_user: u64,
    initialized: bool,
}

impl SystemMonitor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn sample(&mut self) -> SystemSnapshot {
        let cpu_percent = self.sample_cpu_percent();
        let (ram_percent, ram_used_gb, ram_total_gb) = sample_memory();
        SystemSnapshot {
            cpu_percent,
            ram_percent,
            ram_used_gb,
            ram_total_gb,
        }
    }

    fn sample_cpu_percent(&mut self) -> u8 {
        let mut idle_ft = FILETIME::default();
        let mut kernel_ft = FILETIME::default();
        let mut user_ft = FILETIME::default();
        // SAFETY: Valid pointers to stack `FILETIME` structs.
        if unsafe { GetSystemTimes(Some(&mut idle_ft), Some(&mut kernel_ft), Some(&mut user_ft)) }
            .is_err()
        {
            return 0;
        }

        let idle = filetime_to_u64(idle_ft);
        let kernel = filetime_to_u64(kernel_ft);
        let user = filetime_to_u64(user_ft);

        if !self.initialized {
            self.prev_idle = idle;
            self.prev_kernel = kernel;
            self.prev_user = user;
            self.initialized = true;
            return 0;
        }

        let d_idle = idle.saturating_sub(self.prev_idle);
        let d_kernel = kernel.saturating_sub(self.prev_kernel);
        let d_user = user.saturating_sub(self.prev_user);

        self.prev_idle = idle;
        self.prev_kernel = kernel;
        self.prev_user = user;

        let total = d_kernel.saturating_add(d_user);
        if total == 0 {
            return 0;
        }
        let busy = total.saturating_sub(d_idle);
        ((busy * 100) / total).min(100) as u8
    }
}

fn filetime_to_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

fn sample_memory() -> (u8, f32, f32) {
    let mut mem = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `dwLength` is initialized to `size_of::<MEMORYSTATUSEX>()`.
    if unsafe { GlobalMemoryStatusEx(&mut mem) }.is_err() {
        return (0, 0.0, 0.0);
    }
    let total_gb = (mem.ullTotalPhys as f64 / (1024.0 * 1024.0 * 1024.0)) as f32;
    let avail_gb = (mem.ullAvailPhys as f64 / (1024.0 * 1024.0 * 1024.0)) as f32;
    let used_gb = (total_gb - avail_gb).max(0.0);
    (mem.dwMemoryLoad.min(100) as u8, used_gb, total_gb)
}

/// Read hardware battery status if a system battery is present.
pub fn read_battery_status() -> Option<String> {
    let mut status = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut status) }.is_err() {
        return None;
    }
    if status.BatteryFlag == 128 || status.BatteryLifePercent == 255 {
        return None;
    }
    let prefix = if status.ACLineStatus == 1 { "AC " } else { "" };
    Some(format!("{prefix}{}%", status.BatteryLifePercent))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_real_memory() {
        let mut mon = SystemMonitor::new();
        let snap = mon.sample();
        assert!(snap.ram_total_gb > 0.0);
        assert!(snap.ram_percent <= 100);
    }
}
