use std::mem::size_of;
use windows::Win32::System::ProcessStatus::{
    EmptyWorkingSet, GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::GetCurrentProcess;

#[derive(Debug, Clone, Copy, Default)]
pub struct MemoryStats {
    #[allow(dead_code)]
    pub working_set_mb: f64,
    pub private_mb: f64,
}

pub fn current_memory_stats() -> MemoryStats {
    unsafe {
        let handle = GetCurrentProcess();
        let mut pmc = PROCESS_MEMORY_COUNTERS_EX::default();
        pmc.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let ok = GetProcessMemoryInfo(
            handle,
            &mut pmc as *mut PROCESS_MEMORY_COUNTERS_EX as *mut PROCESS_MEMORY_COUNTERS,
            pmc.cb,
        );
        if ok.is_ok() {
            MemoryStats {
                working_set_mb: pmc.WorkingSetSize as f64 / (1024.0 * 1024.0),
                private_mb: pmc.PrivateUsage as f64 / (1024.0 * 1024.0),
            }
        } else {
            MemoryStats::default()
        }
    }
}

/// Hint Windows to release unused physical pages after we drop caches / video decoder.
pub fn trim_working_set() {
    unsafe {
        let handle = GetCurrentProcess();
        let _ = EmptyWorkingSet(handle);
    }
}
