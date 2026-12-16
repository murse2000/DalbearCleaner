#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use dalbear_cleaner::{app, autostart, config, log, updater};
use std::mem::size_of;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, LPARAM, WPARAM,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Controls::{
    ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_BROADCAST, PostMessageW, RegisterWindowMessageW,
};
use windows::core::w;

struct SingleInstance(HANDLE);

impl Drop for SingleInstance {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

enum InstanceLock {
    First(SingleInstance),
    AlreadyRunning,
    Unavailable,
}

fn acquire_single_instance() -> InstanceLock {
    unsafe {
        match CreateMutexW(None, false, w!("Local\\DalbearCleanerSingleInstance")) {
            Ok(handle) => {
                if GetLastError() == ERROR_ALREADY_EXISTS {
                    let _ = CloseHandle(handle);
                    InstanceLock::AlreadyRunning
                } else {
                    InstanceLock::First(SingleInstance(handle))
                }
            }
            Err(_) => InstanceLock::Unavailable,
        }
    }
}

fn notify_existing_instance() {
    unsafe {
        let msg = RegisterWindowMessageW(w!("DalbearCleaner.ShowWindow"));
        if msg != 0 {
            let _ = PostMessageW(Some(HWND_BROADCAST), msg, WPARAM(0), LPARAM(0));
        }
    }
}

/// Best-effort removal of a `.old` exe left by a self-update; retries shortly
/// after startup in case the previous process is still exiting.
fn cleanup_old_executable_with_retry() {
    updater::cleanup_old_executable();
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let backup = updater::backup_path(&exe);
    if !backup.exists() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("dalbear-old-cleanup".into())
        .spawn(move || {
            for _ in 0..10 {
                std::thread::sleep(std::time::Duration::from_millis(1000));
                let _ = std::fs::remove_file(&backup);
                if !backup.exists() {
                    log::info("이전 실행 파일(.old) 정리 완료");
                    return;
                }
            }
            log::warn("이전 실행 파일(.old)을 삭제하지 못했습니다");
        });
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let parsed = app::AppArgs::parse(&args);

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let icc = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_STANDARD_CLASSES,
        };
        let _ = InitCommonControlsEx(&icc);
    }

    let _instance = match acquire_single_instance() {
        InstanceLock::First(guard) => Some(guard),
        InstanceLock::AlreadyRunning => {
            notify_existing_instance();
            return;
        }
        InstanceLock::Unavailable => None,
    };

    let mut cfg = config::load();
    cfg.general.run_at_startup = autostart::refresh_task_if_enabled(cfg.general.run_at_startup);
    if let Err(err) = config::save(&cfg) {
        log::warn(&format!("설정 저장 실패: {err}"));
    }
    cleanup_old_executable_with_retry();
    log::info(&format!(
        "DalbearCleaner v{} 시작 (autostart={}, updated_from={:?})",
        updater::current_version(),
        parsed.autostart,
        parsed.updated_from
    ));

    let code = app::run(cfg, parsed);
    log::info(&format!("DalbearCleaner 종료 (code={code})"));
    std::process::exit(code);
}
