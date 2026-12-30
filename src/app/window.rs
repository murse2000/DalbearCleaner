//! Main window creation, WndProc and message loop.

use super::*;

pub(super) fn confirm(hwnd: HWND, text: &str, title: &str) -> bool {
    let text_w = wide(text);
    let title_w = wide(title);
    unsafe {
        MessageBoxW(
            Some(hwnd),
            PCWSTR(text_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            MB_YESNO | MB_ICONQUESTION,
        ) == IDYES
    }
}

unsafe extern "system" fn main_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        if msg == WM_NCCREATE {
            let cs = lparam.0 as *const CREATESTRUCTW;
            if !cs.is_null() {
                let app_ptr = (*cs).lpCreateParams as *mut App;
                if !app_ptr.is_null() {
                    let app = &mut *app_ptr;
                    app.hwnd = hwnd;
                    app.shared.hwnd.store(hwnd.0 as isize, Ordering::SeqCst);
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, app_ptr as isize);
                }
            }
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }

        let app_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App;
        if app_ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let app = &mut *app_ptr;

        match msg {
            WM_CREATE => app.on_create(),
            WM_COMMAND => {
                app.on_command(wparam, lparam);
                LRESULT(0)
            }
            windows::Win32::UI::WindowsAndMessaging::WM_GETMINMAXINFO => {
                let info =
                    &mut *(lparam.0 as *mut windows::Win32::UI::WindowsAndMessaging::MINMAXINFO);
                let widget = app.ui.page == Page::Widget;
                let (x, y) = ui::window_size(ui::get_dpi(hwnd), true, widget);
                info.ptMinTrackSize = windows::Win32::Foundation::POINT { x, y };
                if widget {
                    info.ptMaxTrackSize = info.ptMinTrackSize;
                }
                LRESULT(0)
            }
            WM_SIZE => {
                if (wparam.0 as u32) & 0xFFFF == SIZE_MINIMIZED {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                } else if !app.ui.hwnd.0.is_null() {
                    ui::layout(&mut app.ui, ui::get_dpi(hwnd));
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = ShowWindow(hwnd, SW_HIDE);
                LRESULT(0)
            }
            WM_DESTROY => {
                app.shared.shutdown.store(true, Ordering::SeqCst);
                app.shared.wake();
                app.shared.restore_night_color();
                crate::keep_awake::release();
                app.shared.shutdown_clipboard_saver();
                app.unregister_power_notifications();
                let _ = RemoveClipboardFormatListener(hwnd);
                app.clipboard_window.destroy();
                app.hotkey_window.destroy();
                app.protect_window.destroy();
                app.log_window.destroy();
                app.tray.remove();
                if let Err(err) = crate::hotkey::unregister(hwnd) {
                    log::warn(&format!("전역 단축키 해제 실패: {err}"));
                }
                let clipboard_hotkey = app
                    .shared
                    .config
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clipboard
                    .open_hotkey_enabled;
                if clipboard_hotkey && let Err(err) = crate::hotkey::unregister_clipboard(hwnd) {
                    log::warn(&format!("클립보드 단축키 해제 실패: {err}"));
                }
                let (clipboard_pause_hotkey, night_pause_hotkey) = {
                    let cfg = app.shared.config.lock().unwrap_or_else(|e| e.into_inner());
                    (
                        cfg.clipboard.pause_hotkey_enabled,
                        cfg.night_color.pause_hotkey_enabled,
                    )
                };
                if clipboard_pause_hotkey
                    && let Err(err) = crate::hotkey::unregister_clipboard_pause(hwnd)
                {
                    log::warn(&format!("클립보드 일시정지 단축키 해제 실패: {err}"));
                }
                if night_pause_hotkey && let Err(err) = crate::hotkey::unregister_night_pause(hwnd)
                {
                    log::warn(&format!("야간 일시정지 단축키 해제 실패: {err}"));
                }
                PostQuitMessage(0);
                LRESULT(0)
            }
            WM_CLIPBOARDUPDATE => {
                app.on_clipboard_update();
                LRESULT(0)
            }
            windows::Win32::UI::WindowsAndMessaging::WM_HSCROLL
                if app.ui.page == Page::Displays
                    && lparam.0 == app.ui.advanced.get(ui::advanced::SLIDE).0 as isize =>
            {
                app.ui.advanced.slide();
                if wparam.0 & 0xffff != 5 {
                    app.save_advanced(true);
                }
                LRESULT(0)
            }
            WM_TIMER => {
                app.on_timer(wparam.0);
                LRESULT(0)
            }
            WM_DPICHANGED => {
                let dpi = (wparam.0 & 0xFFFF) as u32;
                let rect = &*(lparam.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                ui::layout(&mut app.ui, dpi);
                LRESULT(0)
            }
            WM_ERASEBKGND => {
                let hdc = HDC(wparam.0 as *mut c_void);
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                FillRect(hdc, &rc, app.ui.bg_brush);
                LRESULT(1)
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
                let hdc = HDC(wparam.0 as *mut c_void);
                SetBkMode(hdc, TRANSPARENT);
                SetBkColor(hdc, theme::bg());
                SetTextColor(hdc, theme::text());
                LRESULT(app.ui.bg_brush.0 as isize)
            }
            WM_DRAWITEM => {
                let dis = &*(lparam.0 as *const DRAWITEMSTRUCT);
                if dis.CtlType == ODT_BUTTON {
                    ui::draw_button(&app.ui, dis);
                }
                LRESULT(1)
            }
            WM_NEXTDLGCTL => {
                // Dialog navigation (Tab/Shift+Tab) from IsDialogMessageW.
                // lParam != 0: wParam is the target HWND; lParam == 0:
                // wParam == 0 -> next tabstop, otherwise previous.
                if lparam.0 != 0 {
                    let target = HWND(wparam.0 as *mut c_void);
                    if !target.0.is_null() {
                        let _ = SetFocus(Some(target));
                    }
                } else {
                    let forward = wparam.0 == 0;
                    let _ = ui::focus_next_control(hwnd, forward);
                }
                LRESULT(0)
            }
            WM_HOTKEY => {
                let id = wparam.0 as i32;
                if id == crate::hotkey::HOTKEY_ID {
                    app.request_clean();
                } else if id == crate::hotkey::HOTKEY_CLIPBOARD_ID
                    && !scheduler::is_fullscreen_foreground()
                {
                    app.open_clipboard_window();
                } else if id == crate::hotkey::HOTKEY_CLIPBOARD_PAUSE_ID {
                    app.toggle_clipboard_pause_hotkey();
                } else if id == crate::hotkey::HOTKEY_NIGHT_PAUSE_ID {
                    app.toggle_night_color_pause();
                }
                LRESULT(0)
            }
            WM_APP_TRAY => {
                let raw = lparam.0 as usize;
                let event = (raw & 0xFFFF) as u32;
                let icon_id = ((raw >> 16) & 0xFFFF) as u32;
                if icon_id == tray::TRAY_ICON_ID {
                    let x = (wparam.0 & 0xFFFF) as u16 as i16 as i32;
                    let y = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
                    tray::handle_tray_event(app, event, x, y);
                }
                LRESULT(0)
            }
            WM_APP_METRICS => {
                app.on_metrics();
                LRESULT(0)
            }
            WM_APP_CLEAN_START => {
                app.on_clean_start((wparam.0 & 1) != 0);
                LRESULT(0)
            }
            WM_APP_CLEAN_DONE => {
                app.on_clean_done((wparam.0 & 1) != 0);
                LRESULT(0)
            }
            WM_APP_UPDATE => {
                app.on_update_message(wparam.0 as u32);
                LRESULT(0)
            }
            WM_APP_UPDATE_EXIT => {
                app.exit_app();
                LRESULT(0)
            }
            WM_APP_AUTOSTART_DONE => {
                app.on_autostart_done();
                LRESULT(0)
            }
            WM_APP_HISTORY_UPDATED => {
                let snapshot = app
                    .shared
                    .history
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                app.ui.refresh_history(&snapshot);
                LRESULT(0)
            }
            WM_APP_HISTORY_CLEARED => {
                app.on_history_cleared();
                LRESULT(0)
            }
            WM_APP_CLIPBOARD_SYNC => {
                app.on_clipboard_sync();
                LRESULT(0)
            }
            WM_APP_HOTKEY_SYNC => {
                app.on_hotkey_sync();
                LRESULT(0)
            }
            WM_APP_CLIPBOARD_SAVE_FAILED => {
                app.on_clipboard_save_failed();
                LRESULT(0)
            }
            WM_SETTINGCHANGE => {
                app.on_setting_change();
                LRESULT(0)
            }
            WM_POWERBROADCAST => {
                app.on_power_broadcast(wparam, lparam);
                LRESULT(0)
            }
            WM_DISPLAYCHANGE => {
                if app.ui.page == Page::Displays {
                    app.ui.advanced.refresh_displays(&app.config_snapshot());
                }
                app.shared.request_night_color_refresh();
                LRESULT(0)
            }
            WM_WTSSESSION_CHANGE => {
                if wparam.0 as u32 == WTS_SESSION_UNLOCK {
                    app.shared.request_night_color_refresh();
                }
                LRESULT(0)
            }
            WM_QUERYENDSESSION => LRESULT(1),
            WM_ENDSESSION => {
                if wparam.0 != 0 {
                    app.shared.shutdown.store(true, Ordering::SeqCst);
                    app.shared.restore_night_color();
                    crate::keep_awake::release();
                    app.shared.shutdown_clipboard_saver();
                    app.unregister_power_notifications();
                    let _ = RemoveClipboardFormatListener(hwnd);
                    app.clipboard_window.destroy();
                    app.hotkey_window.destroy();
                    app.protect_window.destroy();
                    app.log_window.destroy();
                    app.tray.remove();
                    PostQuitMessage(0);
                }
                LRESULT(0)
            }
            _ => {
                if app.show_request_msg != 0 && msg == app.show_request_msg {
                    app.show_window();
                    LRESULT(0)
                } else if app.taskbar_created_msg != 0 && msg == app.taskbar_created_msg {
                    app.readd_tray();
                    LRESULT(0)
                } else {
                    DefWindowProcW(hwnd, msg, wparam, lparam)
                }
            }
        }
    }
}

pub fn run(config: Config, args: AppArgs, startup_warning: Option<String>) -> i32 {
    let dark = crate::theme::resolve(config.general.theme);
    crate::theme::set_dark(dark);
    crate::theme::apply_process_mode(dark);
    let hinst = unsafe {
        GetModuleHandleW(None)
            .map(|m| HINSTANCE(m.0))
            .unwrap_or_default()
    };
    ui::register_classes(hinst);

    let class_name = w!("DalbearCleanerMainWindow");
    let icon = unsafe {
        LoadIconW(Some(hinst), PCWSTR(std::ptr::without_provenance::<u16>(1))).unwrap_or_default()
    };
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style: WNDCLASS_STYLES(0),
        lpfnWndProc: Some(main_wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: icon,
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
        hbrBackground: HBRUSH::default(),
        lpszMenuName: PCWSTR::null(),
        lpszClassName: class_name,
        hIconSm: icon,
    };
    if unsafe { RegisterClassExW(&wc) } == 0 {
        log::error("메인 창 클래스 등록 실패");
        return 1;
    }

    let app = Box::new(App::new(
        config,
        args,
        startup_warning,
        history::load(),
        crate::clipboard_history::load(),
    ));
    let app_ptr = Box::into_raw(app);

    let created = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
            w!("DalbearCleaner"),
            ui::main_window_style(),
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            400,
            448,
            None,
            None,
            Some(hinst),
            Some(app_ptr as *const c_void),
        )
    };
    let hwnd = match created {
        Ok(hwnd) => hwnd,
        Err(err) => {
            log::error(&format!("메인 창 생성 실패: {err}"));
            unsafe {
                drop(Box::from_raw(app_ptr));
            }
            return 1;
        }
    };

    let mut msg = MSG::default();
    let code = loop {
        let ret = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if ret.0 == 0 {
            break msg.wParam.0 as i32;
        }
        if ret.0 == -1 {
            break 1;
        }
        // Enter/Esc/Ctrl+1..9 accelerators while the clipboard window is active,
        // and key capture while the hotkey window is setting a chord.
        if unsafe { (*app_ptr).clipboard_window.translate_accelerator(&msg) } {
            continue;
        }
        if unsafe { (*app_ptr).hotkey_window.pre_translate_key(&msg) } {
            continue;
        }
        if unsafe { IsDialogMessageW(hwnd, &msg) }.as_bool() {
            continue;
        }
        let clipboard_hwnd = unsafe { (*app_ptr).clipboard_window.hwnd() };
        if !clipboard_hwnd.0.is_null()
            && unsafe { IsDialogMessageW(clipboard_hwnd, &msg) }.as_bool()
        {
            continue;
        }
        let hotkey_hwnd = unsafe { (*app_ptr).hotkey_window.hwnd() };
        if !hotkey_hwnd.0.is_null() && unsafe { IsDialogMessageW(hotkey_hwnd, &msg) }.as_bool() {
            continue;
        }
        let protect_hwnd = unsafe { (*app_ptr).protect_window.hwnd() };
        if !protect_hwnd.0.is_null() && unsafe { IsDialogMessageW(protect_hwnd, &msg) }.as_bool() {
            continue;
        }
        let log_hwnd = unsafe { (*app_ptr).log_window.hwnd() };
        if !log_hwnd.0.is_null() && unsafe { IsDialogMessageW(log_hwnd, &msg) }.as_bool() {
            continue;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    };

    unsafe {
        (*app_ptr).shared.shutdown_clipboard_saver();
        (*app_ptr).unregister_power_notifications();
        (*app_ptr).clipboard_window.destroy();
        (*app_ptr).hotkey_window.destroy();
        (*app_ptr).protect_window.destroy();
        (*app_ptr).log_window.destroy();
        (*app_ptr).shared.restore_night_color();
        crate::keep_awake::release();
        drop(Box::from_raw(app_ptr));
    }
    code
}

#[cfg(test)]
mod render_tests;
