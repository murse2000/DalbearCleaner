//! Render an isolated hidden window, without invoking startup, tray or cleanup.
use super::*;
use crate::clipboard_image::{DecodedImage, bgra_to_dib, decode_base64_png, dib_to_png_image};
use windows::Win32::{Graphics::Gdi::*, UI::WindowsAndMessaging::*};

unsafe extern "system" fn preview_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_DRAWITEM | WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLOREDIT
            | WM_CTLCOLORLISTBOX | WM_ERASEBKGND | WM_SIZE => main_wndproc(hwnd, msg, wp, lp),
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

fn render(hwnd: HWND, width: i32, height: i32) -> Vec<u8> {
    unsafe {
        let dc = CreateCompatibleDC(None);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bmp = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
        let previous = SelectObject(dc, HGDIOBJ(bmp.0));
        SendMessageW(hwnd, WM_ERASEBKGND, Some(WPARAM(dc.0 as usize)), None);
        let mut child = GetWindow(hwnd, GW_CHILD);
        while let Ok(w) = child {
            child = GetWindow(w, GW_HWNDNEXT);
            if GetWindowLongPtrW(w, GWL_STYLE) as u32 & WS_VISIBLE.0 == 0 {
                continue;
            }
            let mut rc = RECT::default();
            GetWindowRect(w, &mut rc).unwrap();
            let mut origin = windows::Win32::Foundation::POINT {
                x: rc.left,
                y: rc.top,
            };
            let _ = ScreenToClient(hwnd, &mut origin);
            assert!(
                origin.x >= 0
                    && origin.y >= 0
                    && origin.x + rc.right - rc.left <= width + 1
                    && origin.y + rc.bottom - rc.top <= height + 1,
                "control {} outside {}x{} at {:?}, {:?}",
                GetDlgCtrlID(w),
                width,
                height,
                origin,
                rc
            );
            let save = SaveDC(dc);
            let _ = SetViewportOrgEx(dc, origin.x, origin.y, None);
            IntersectClipRect(dc, 0, 0, rc.right - rc.left, rc.bottom - rc.top);
            SendMessageW(
                w,
                WM_PRINT,
                Some(WPARAM(dc.0 as usize)),
                Some(LPARAM(
                    (PRF_CLIENT | PRF_CHILDREN | PRF_ERASEBKGND | PRF_NONCLIENT) as isize,
                )),
            );
            let _ = RestoreDC(dc, save);
        }
        let _ = GdiFlush();
        let mut data =
            std::slice::from_raw_parts(bits.cast::<u8>(), (width * height * 4) as usize).to_vec();
        SelectObject(dc, previous);
        let _ = DeleteObject(HGDIOBJ(bmp.0));
        let _ = DeleteDC(dc);
        for pixel in data.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
        data
    }
}

#[test]
fn render_main_pages() {
    let instance = unsafe { HINSTANCE(GetModuleHandleW(None).unwrap().0) };
    ui::register_classes(instance);
    let class = w!("DalbearPreviewTests");
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(preview_proc),
        hInstance: instance,
        lpszClassName: class,
        ..Default::default()
    };
    let mut app = Box::new(App::new(
        Config::default(),
        AppArgs::default(),
        None,
        Default::default(),
        Default::default(),
    ));
    unsafe {
        assert_ne!(RegisterClassExW(&wc), 0);
        app.hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("Preview"),
            WS_POPUP,
            0,
            0,
            480,
            560,
            None,
            None,
            Some(instance),
            None,
        )
        .unwrap();
        app.ui = ui::create(app.hwnd);
        SetWindowLongPtrW(app.hwnd, GWLP_USERDATA, (&raw mut *app) as isize);
    }
    if std::env::var_os("DALBEAR_PREVIEW_DARK").is_some() {
        crate::theme::set_dark(true);
        app.ui.set_theme(true);
    }
    let cfg = app.config_snapshot();
    app.ui.apply_config(&cfg);
    app.ui.apply_enabled(&cfg, false);
    app.ui.advanced.open(&cfg);
    let gb = 1 << 30;
    let metrics = crate::memory::Metrics {
        total_phys: 64 * gb,
        avail_phys: 33 * gb,
        commit_used: 36 * gb,
        commit_total: 90 * gb,
        ws_total: 38 * gb,
        cached_bytes: 8 * gb,
    };
    *app.shared.metrics.lock().unwrap() = metrics;
    app.ui.update_metrics(&metrics);
    for n in 0..60 {
        app.shared
            .trend
            .lock()
            .unwrap()
            .push(44. + (n as f64 / 5.).sin() * 7.);
    }
    app.shared.trend.lock().unwrap().push(metrics.phys_pct());
    let mut data = crate::smart::Dashboard {
        status: "자동 정리 대기".into(),
        ..Default::default()
    };
    for i in 1..=10 {
        data.top.push(crate::smart::Process {
            pid: i,
            name: format!("Example-{i}.exe"),
            ws: gb * 11 / (i as u64 + 1),
            private: gb,
        });
    }
    app.ui.advanced.update(&data);
    let mut history = CleanHistory::default();
    history.push(history::CleanRecord {
        time: crate::util::local_datetime(),
        manual: true,
        kind: history::RecordKind::Full,
        freed_bytes: gb,
        delta_30s: Some(750 * 1024 * 1024),
        duration_ms: 300,
        succeeded: vec!["테스트".into()],
        failed: vec![],
    });
    app.ui.refresh_history(&history);
    app.ui.set_last_report("마지막 정리 · 1.0 GB 확보");
    ui::set_text(app.ui.pause_label, "자동 정리 대기");
    for target in [
        ui::advanced::SMART,
        ui::advanced::DISPLAY,
        ui::advanced::STATS,
        ui::advanced::SEARCH,
    ] {
        app.on_command(WPARAM(target), LPARAM(0));
        assert_ne!(app.ui.page, Page::Home);
    }
    app.ui.refresh_history(&history);
    app.ui.advanced.update(&data);
    for (width, height) in [
        (400, 448),
        (480, 560),
        (620, 650),
        (720, 840),
        (960, 1120),
        (264, 66),
    ] {
        unsafe {
            MoveWindow(app.hwnd, 0, 0, width, height, false).unwrap();
        }
        for page in [
            Page::Home,
            Page::Smart,
            Page::History,
            Page::Stats,
            Page::Night,
            Page::Displays,
            Page::Tools,
            Page::Settings,
            Page::Search,
            Page::Widget,
        ] {
            if (width == 264) != (page == Page::Widget) {
                continue;
            }
            app.ui.set_page(page);
            ui::layout(
                &mut app.ui,
                match width {
                    720 => 144,
                    960 => 192,
                    _ => 96,
                },
            );
            let bgra = render(app.hwnd, width, height);
            assert!(bgra.as_chunks::<4>().0.iter().any(|p| p[..] != bgra[..4]));
            if let Some(dir) = std::env::var_os("DALBEAR_PREVIEW_DIR") {
                let dib = bgra_to_dib(&DecodedImage {
                    width: width as u32,
                    height: height as u32,
                    bgra,
                })
                .unwrap();
                let png = dib_to_png_image(&dib).unwrap();
                std::fs::write(
                    std::path::PathBuf::from(dir).join(format!("{page:?}-{width}.png")),
                    decode_base64_png(&png.png_base64).unwrap(),
                )
                .unwrap();
            }
        }
    }
    app.ui.animation = Some((
        std::time::Instant::now() - std::time::Duration::from_secs(2),
        gb,
        "완료".into(),
    ));
    assert!(!app.ui.animate());
    app.widget(true);
    assert_eq!(app.ui.page, Page::Widget);
    app.widget(false);
    assert_eq!(app.ui.page, Page::Home);
    unsafe {
        SetWindowLongPtrW(app.hwnd, GWLP_USERDATA, 0);
        DestroyWindow(app.hwnd).unwrap();
    }
    app.shared.shutdown_clipboard_saver();
    if std::env::var_os("DALBEAR_PREVIEW_DARK").is_some() {
        crate::theme::set_dark(false);
    }
}
