//! Memory cleaning engine. All operations require an elevated (administrator) token.

use crate::config::TargetConfig;
use crate::memory::available_phys_bytes;
use std::ffi::c_void;
use std::mem::size_of;
use std::time::Instant;
use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, LUID};
use windows::Win32::Security::{
    AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Memory::SetSystemFileCacheSize;
use windows::Win32::System::ProcessStatus::EmptyWorkingSet;
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, OpenProcess, OpenProcessToken,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA,
};
use windows::core::{s, w};

const SYSTEM_MEMORY_LIST_INFORMATION: u32 = 80;
const SYSTEM_COMBINE_PHYSICAL_MEMORY_INFORMATION: u32 = 130;
const SYSTEM_REGISTRY_RECONCILIATION_INFORMATION: u32 = 155;

const MEMORY_EMPTY_WORKING_SETS: u32 = 2;
const MEMORY_FLUSH_MODIFIED_LIST: u32 = 3;
const MEMORY_PURGE_STANDBY_LIST: u32 = 4;
const MEMORY_PURGE_LOW_PRIORITY_STANDBY_LIST: u32 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CleanKind {
    Full,
    CachePurge,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CleanReport {
    pub kind: CleanKind,
    pub available_before: u64,
    pub freed_bytes: u64,
    pub duration_ms: u64,
    pub succeeded: Vec<&'static str>,
    pub failed: Vec<&'static str>,
}

impl CleanReport {
    pub fn any_success(&self) -> bool {
        !self.succeeded.is_empty()
    }

    pub fn any_failed(&self) -> bool {
        !self.failed.is_empty()
    }

    pub fn all_failed(&self) -> bool {
        self.succeeded.is_empty() && !self.failed.is_empty()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetKind {
    FileCache,
    WorkingSet,
    StandbyLowPriority,
    RegistryCache,
    CombineMemory,
    StandbyList,
    ModifiedPageList,
}

impl TargetKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::FileCache => "파일 캐시",
            Self::WorkingSet => "워킹 셋",
            Self::StandbyLowPriority => "스탠바이 목록(저우선)",
            Self::RegistryCache => "레지스트리 캐시",
            Self::CombineMemory => "메모리 병합",
            Self::StandbyList => "스탠바이 목록",
            Self::ModifiedPageList => "수정된 페이지 목록",
        }
    }
}

/// Targets enabled in the config, in execution/report order.
pub fn enabled_targets(targets: &TargetConfig) -> Vec<TargetKind> {
    let mut out = Vec::with_capacity(7);
    if targets.file_cache {
        out.push(TargetKind::FileCache);
    }
    if targets.working_set {
        out.push(TargetKind::WorkingSet);
    }
    if targets.standby_low_priority {
        out.push(TargetKind::StandbyLowPriority);
    }
    if targets.registry_cache {
        out.push(TargetKind::RegistryCache);
    }
    if targets.combine_memory {
        out.push(TargetKind::CombineMemory);
    }
    if targets.standby_list {
        out.push(TargetKind::StandbyList);
    }
    if targets.modified_page_list {
        out.push(TargetKind::ModifiedPageList);
    }
    out
}

/// Run a full clean for every enabled target.
pub fn run_full(targets: &TargetConfig) -> CleanReport {
    let chosen = enabled_targets(targets);
    let before = available_phys_bytes();
    let started = Instant::now();
    enable_privileges();

    let mut succeeded = Vec::new();
    let mut failed = Vec::new();
    for target in chosen {
        let ok = execute_target(target);
        if ok {
            succeeded.push(target.label());
        } else {
            failed.push(target.label());
        }
    }

    let after = available_phys_bytes();
    CleanReport {
        kind: CleanKind::Full,
        available_before: before,
        freed_bytes: if before == 0 {
            0
        } else {
            after.saturating_sub(before)
        },
        duration_ms: started.elapsed().as_millis() as u64,
        succeeded,
        failed,
    }
}

/// Anti-stutter action: purge the standby cache only.
pub fn run_cache_purge() -> CleanReport {
    let before = available_phys_bytes();
    let started = Instant::now();
    enable_privileges();

    let ok = purge_command(MEMORY_PURGE_STANDBY_LIST)
        || purge_command(MEMORY_PURGE_LOW_PRIORITY_STANDBY_LIST);
    let mut succeeded = Vec::new();
    let mut failed = Vec::new();
    if ok {
        succeeded.push("스탠바이 목록(캐시)");
    } else {
        failed.push("스탠바이 목록(캐시)");
    }

    let after = available_phys_bytes();
    CleanReport {
        kind: CleanKind::CachePurge,
        available_before: before,
        freed_bytes: if before == 0 {
            0
        } else {
            after.saturating_sub(before)
        },
        duration_ms: started.elapsed().as_millis() as u64,
        succeeded,
        failed,
    }
}

fn execute_target(target: TargetKind) -> bool {
    match target {
        TargetKind::FileCache => unsafe {
            SetSystemFileCacheSize(usize::MAX, usize::MAX, 0).is_ok()
        },
        TargetKind::WorkingSet => purge_command(MEMORY_EMPTY_WORKING_SETS) || trim_each_process(),
        TargetKind::StandbyLowPriority => purge_command(MEMORY_PURGE_LOW_PRIORITY_STANDBY_LIST),
        TargetKind::RegistryCache => {
            nt_set_system_information(
                SYSTEM_REGISTRY_RECONCILIATION_INFORMATION,
                std::ptr::null_mut(),
                0,
            ) >= 0
        }
        TargetKind::CombineMemory => combine_memory(),
        TargetKind::StandbyList => purge_command(MEMORY_PURGE_STANDBY_LIST),
        TargetKind::ModifiedPageList => purge_command(MEMORY_FLUSH_MODIFIED_LIST),
    }
}

fn purge_command(command: u32) -> bool {
    let mut cmd = command;
    nt_set_system_information(
        SYSTEM_MEMORY_LIST_INFORMATION,
        (&mut cmd as *mut u32).cast::<c_void>(),
        size_of::<u32>() as u32,
    ) >= 0
}

#[repr(C)]
struct MemoryCombineInformationEx {
    handle: *mut c_void,
    pages_combined: usize,
    flags: u32,
}

fn combine_memory() -> bool {
    let mut info = MemoryCombineInformationEx {
        handle: std::ptr::null_mut(),
        pages_combined: 0,
        flags: 0,
    };
    nt_set_system_information(
        SYSTEM_COMBINE_PHYSICAL_MEMORY_INFORMATION,
        (&mut info as *mut MemoryCombineInformationEx).cast::<c_void>(),
        size_of::<MemoryCombineInformationEx>() as u32,
    ) >= 0
}

type NtSetSystemInformationFn = unsafe extern "system" fn(u32, *mut c_void, u32) -> i32;

fn nt_set_system_information(info_class: u32, buffer: *mut c_void, length: u32) -> i32 {
    unsafe {
        let Ok(ntdll) = GetModuleHandleW(w!("ntdll.dll")) else {
            return -1;
        };
        let Some(proc) = GetProcAddress(ntdll, s!("NtSetSystemInformation")) else {
            return -1;
        };
        let func: NtSetSystemInformationFn = std::mem::transmute(proc);
        func(info_class, buffer, length)
    }
}

/// Fallback for working set trimming when the system-wide command is unavailable.
fn trim_each_process() -> bool {
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return false;
        };
        let own_pid = GetCurrentProcessId();
        let mut trimmed_any = false;
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snapshot, &mut entry).is_ok() {
            loop {
                let pid = entry.th32ProcessID;
                if pid != 0
                    && pid != own_pid
                    && let Ok(handle) = OpenProcess(
                        PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_QUOTA,
                        false,
                        pid,
                    )
                {
                    if EmptyWorkingSet(handle).is_ok() {
                        trimmed_any = true;
                    }
                    let _ = CloseHandle(handle);
                }
                if Process32NextW(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snapshot);
        trimmed_any
    }
}

fn enable_privileges() {
    for name in [
        w!("SeProfileSingleProcessPrivilege"),
        w!("SeIncreaseQuotaPrivilege"),
        w!("SeDebugPrivilege"),
    ] {
        unsafe {
            let mut token = HANDLE::default();
            if OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
                &mut token,
            )
            .is_err()
            {
                continue;
            }
            let mut luid = LUID::default();
            if LookupPrivilegeValueW(None, name, &mut luid).is_ok() {
                let tp = TOKEN_PRIVILEGES {
                    PrivilegeCount: 1,
                    Privileges: [LUID_AND_ATTRIBUTES {
                        Luid: luid,
                        Attributes: SE_PRIVILEGE_ENABLED,
                    }],
                };
                let _ = AdjustTokenPrivileges(token, false, Some(&tp), 0, None, None);
                let _ = windows::Win32::Foundation::GetLastError() == ERROR_SUCCESS;
            }
            let _ = CloseHandle(token);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_select_five_of_seven_targets_in_order() {
        let t = TargetConfig::default();
        assert_eq!(
            enabled_targets(&t),
            vec![
                TargetKind::FileCache,
                TargetKind::WorkingSet,
                TargetKind::StandbyLowPriority,
                TargetKind::RegistryCache,
                TargetKind::CombineMemory,
            ]
        );
    }

    #[test]
    fn all_targets_enabled_lists_all_seven() {
        let t = TargetConfig {
            file_cache: true,
            working_set: true,
            standby_low_priority: true,
            registry_cache: true,
            combine_memory: true,
            standby_list: true,
            modified_page_list: true,
        };
        let list = enabled_targets(&t);
        assert_eq!(list.len(), 7);
        assert_eq!(list.last(), Some(&TargetKind::ModifiedPageList));
    }

    #[test]
    fn disabled_targets_are_skipped() {
        let t = TargetConfig {
            file_cache: false,
            working_set: false,
            standby_low_priority: false,
            registry_cache: false,
            combine_memory: false,
            standby_list: true,
            modified_page_list: false,
        };
        assert_eq!(enabled_targets(&t), vec![TargetKind::StandbyList]);
    }

    #[test]
    fn report_helpers() {
        let ok = CleanReport {
            kind: CleanKind::Full,
            available_before: 0,
            freed_bytes: 10,
            duration_ms: 1,
            succeeded: vec!["a"],
            failed: vec![],
        };
        assert!(ok.any_success());
        assert!(!ok.any_failed());
        assert!(!ok.all_failed());

        let bad = CleanReport {
            succeeded: vec![],
            failed: vec!["a"],
            ..ok.clone()
        };
        assert!(!bad.any_success());
        assert!(bad.any_failed());
        assert!(bad.all_failed());
    }
}
