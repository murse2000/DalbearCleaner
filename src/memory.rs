//! Memory metrics: physical, commit (virtual), working set total, cached (standby + modified).

use crate::util::MIB;
use std::ffi::c_void;
use std::mem::size_of;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Performance::{
    PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE, PDH_FMT_LARGE,
    PDH_HCOUNTER, PDH_HQUERY, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
    PdhGetFormattedCounterValue, PdhOpenQueryW,
};
use windows::Win32::System::ProcessStatus::{
    GetPerformanceInfo, K32GetProcessMemoryInfo, PERFORMANCE_INFORMATION, PROCESS_MEMORY_COUNTERS,
    PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ};
use windows::core::w;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Metrics {
    pub total_phys: u64,
    pub avail_phys: u64,
    /// Commit limit (physical + page file).
    pub commit_total: u64,
    pub commit_used: u64,
    /// Sum of all process working sets.
    pub ws_total: u64,
    /// Standby cache (core + normal + reserve) + modified page list.
    pub cached_bytes: u64,
}

impl Metrics {
    pub fn used_phys(&self) -> u64 {
        self.total_phys.saturating_sub(self.avail_phys)
    }

    pub fn free_bytes(&self) -> u64 {
        self.avail_phys
    }

    pub fn phys_pct(&self) -> f64 {
        pct(self.used_phys(), self.total_phys)
    }

    pub fn commit_pct(&self) -> f64 {
        pct(self.commit_used, self.commit_total)
    }

    pub fn ws_pct(&self) -> f64 {
        pct(self.ws_total, self.total_phys)
    }

    pub fn cached_pct(&self) -> f64 {
        pct(self.cached_bytes, self.total_phys)
    }

    pub fn cached_mb(&self) -> u64 {
        self.cached_bytes / MIB
    }

    pub fn free_mb(&self) -> u64 {
        self.avail_phys / MIB
    }
}

fn pct(part: u64, total: u64) -> f64 {
    if total == 0 {
        0.0
    } else {
        part as f64 * 100.0 / total as f64
    }
}

/// Free physical memory in bytes (cheap, used before/after cleaning).
pub fn available_phys_bytes() -> u64 {
    let mut ms = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    unsafe {
        if GlobalMemoryStatusEx(&mut ms).is_ok() {
            ms.ullAvailPhys
        } else {
            0
        }
    }
}

struct PdhSampler {
    query: PDH_HQUERY,
    counters: Vec<PDH_HCOUNTER>,
}

impl PdhSampler {
    fn new() -> Option<Self> {
        const COUNTERS: [windows::core::PCWSTR; 4] = [
            w!(r"\Memory\Standby Cache Core Bytes"),
            w!(r"\Memory\Standby Cache Normal Priority Bytes"),
            w!(r"\Memory\Standby Cache Reserve Bytes"),
            w!(r"\Memory\Modified Page List Bytes"),
        ];
        unsafe {
            let mut query = PDH_HQUERY(std::ptr::null_mut());
            if PdhOpenQueryW(None, 0, &mut query) != 0 {
                return None;
            }
            let mut counters = Vec::with_capacity(COUNTERS.len());
            for path in COUNTERS {
                let mut counter = PDH_HCOUNTER(std::ptr::null_mut());
                if PdhAddEnglishCounterW(query, path, 0, &mut counter) != 0 {
                    let _ = PdhCloseQuery(query);
                    return None;
                }
                counters.push(counter);
            }
            let sampler = Self { query, counters };
            // Prime the query; the first formatted read is usually invalid.
            let _ = PdhCollectQueryData(sampler.query);
            Some(sampler)
        }
    }

    fn read(&self) -> Option<u64> {
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return None;
            }
            let mut total: u64 = 0;
            for &counter in &self.counters {
                let mut value = PDH_FMT_COUNTERVALUE::default();
                let status = PdhGetFormattedCounterValue(counter, PDH_FMT_LARGE, None, &mut value);
                if status != 0
                    || !matches!(value.CStatus, PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA)
                {
                    return None;
                }
                let bytes = value.Anonymous.largeValue;
                if bytes < 0 {
                    return None;
                }
                total = total.saturating_add(bytes as u64);
            }
            Some(total)
        }
    }
}

impl Drop for PdhSampler {
    fn drop(&mut self) {
        unsafe {
            let _ = PdhCloseQuery(self.query);
        }
    }
}

/// Stateful sampler; keeps the PDH query open between samples.
pub struct Sampler {
    pdh: Option<PdhSampler>,
    pub rows: Vec<crate::smart::Process>,
    pub names: Vec<String>,
    pub valid_cache: bool,
    ws: u64,
}

impl Sampler {
    pub fn new() -> Self {
        Self {
            pdh: PdhSampler::new(),
            rows: vec![],
            names: vec![],
            valid_cache: false,
            ws: 0,
        }
    }

    pub fn sample(&mut self) -> Metrics {
        self.tick(true)
    }
    pub fn tick(&mut self, scan: bool) -> Metrics {
        let mut ms = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        unsafe {
            let _ = GlobalMemoryStatusEx(&mut ms);
        }

        let mut pi = PERFORMANCE_INFORMATION {
            cb: size_of::<PERFORMANCE_INFORMATION>() as u32,
            ..Default::default()
        };
        unsafe {
            let _ = GetPerformanceInfo(&mut pi, size_of::<PERFORMANCE_INFORMATION>() as u32);
        }
        let page = pi.PageSize as u64;

        let cached = self.pdh.as_ref().and_then(|p| p.read());
        self.valid_cache = cached.is_some() && ms.ullTotalPhys > 0;

        if scan {
            self.ws = scan_processes(&mut self.rows, &mut self.names);
        }
        let ws_total = self.ws;

        Metrics {
            total_phys: ms.ullTotalPhys,
            avail_phys: ms.ullAvailPhys,
            commit_total: (pi.CommitLimit as u64).saturating_mul(page),
            commit_used: (pi.CommitTotal as u64).saturating_mul(page),
            ws_total,
            cached_bytes: cached.unwrap_or_default(),
        }
    }
}

impl Default for Sampler {
    fn default() -> Self {
        Self::new()
    }
}

pub fn protection_active(apps: &[String]) -> bool {
    let mut names = Vec::new();
    scan_processes(&mut Vec::new(), &mut names);
    names.is_empty() || names.iter().any(|n| apps.contains(n))
}
fn scan_processes(rows: &mut Vec<crate::smart::Process>, names: &mut Vec<String>) -> u64 {
    rows.clear();
    names.clear();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return 0;
        };
        let mut total: u64 = 0;
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snapshot, &mut entry).is_ok() {
            loop {
                let pid = entry.th32ProcessID;
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|c| *c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]).to_ascii_lowercase();
                names.push(name.clone());
                if pid != 0
                    && let Ok(handle) =
                        OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, false, pid)
                {
                    let mut pmc = PROCESS_MEMORY_COUNTERS_EX {
                        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
                        ..Default::default()
                    };
                    if K32GetProcessMemoryInfo(
                        handle,
                        (&raw mut pmc).cast::<PROCESS_MEMORY_COUNTERS>(),
                        pmc.cb,
                    )
                    .as_bool()
                    {
                        rows.push(crate::smart::Process {
                            pid,
                            name,
                            ws: pmc.WorkingSetSize as u64,
                            private: pmc.PrivateUsage as u64,
                        });
                        total = total.saturating_add(pmc.WorkingSetSize as u64);
                    }
                    let _ = CloseHandle(handle);
                }
                if Process32NextW(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snapshot);
        total
    }
}

#[allow(dead_code)]
fn _assert_handle_is_pointer(h: HANDLE) -> *mut c_void {
    h.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_metrics() -> Metrics {
        Metrics {
            total_phys: 32 * 1024 * MIB,
            avail_phys: 28 * 1024 * MIB,
            commit_total: 40 * 1024 * MIB,
            commit_used: 8 * 1024 * MIB,
            ws_total: 4 * 1024 * MIB,
            cached_bytes: 9 * 1024 * MIB,
        }
    }

    #[test]
    fn computes_used_free_and_percentages() {
        let m = sample_metrics();
        assert_eq!(m.used_phys(), 4 * 1024 * MIB);
        assert_eq!(m.free_bytes(), 28 * 1024 * MIB);
        assert!((m.phys_pct() - 12.5).abs() < 1e-9);
        assert!((m.commit_pct() - 20.0).abs() < 1e-9);
        assert!((m.ws_pct() - 12.5).abs() < 1e-9);
        assert!((m.cached_pct() - 28.125).abs() < 1e-9);
        assert_eq!(m.cached_mb(), 9 * 1024);
        assert_eq!(m.free_mb(), 28 * 1024);
    }

    #[test]
    fn zero_totals_do_not_divide_by_zero() {
        let m = Metrics::default();
        assert_eq!(m.phys_pct(), 0.0);
        assert_eq!(m.commit_pct(), 0.0);
        assert_eq!(m.ws_pct(), 0.0);
        assert_eq!(m.cached_pct(), 0.0);
        assert_eq!(m.used_phys(), 0);
    }

    #[test]
    #[ignore = "two-minute local sampler soak"]
    fn live_sampler_soak() {
        let mut sampler = Sampler::new();
        let mut dashboard = crate::smart::Dashboard::default();
        let mut tracker = crate::smart::Tracker::default();
        for tick in 0..120 {
            let scan = tick % 5 == 0 || tick >= 60;
            let m = sampler.tick(scan);
            assert!(m.total_phys > 0 && m.ws_total > 0 && m.avail_phys <= m.total_phys);
            if scan {
                tracker.observe(tick, &mut sampler.rows, &mut dashboard);
                assert!(!dashboard.top.is_empty());
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    }

    #[test]
    fn sampler_returns_plausible_values() {
        let mut s = Sampler::new();
        let _ = s.sample(); // prime PDH
        let m = s.sample();
        assert!(m.total_phys > 0, "total physical memory should be > 0");
        assert!(m.avail_phys <= m.total_phys);
        assert!(m.commit_total > 0);
        assert!(m.commit_used <= m.commit_total);
        assert!(m.ws_total > 0, "working set sum should be > 0");
        // Cached may legitimately be tiny on a fresh boot, but must be below total.
        assert!(m.cached_bytes <= m.total_phys);
    }
}
