//! Custom double-buffered GDI memory usage meter.

use super::*;

pub(super) unsafe extern "system" fn meter_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => LRESULT(1),
            windows::Win32::UI::WindowsAndMessaging::WM_PRINTCLIENT => {
                paint_meter(hwnd, HDC(wparam.0 as *mut std::ffi::c_void));
                LRESULT(0)
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                paint_meter(hwnd, hdc);
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

pub(super) unsafe fn parent_app(hwnd: HWND) -> Option<*const App> {
    unsafe {
        let parent = GetParent(hwnd).ok()?;
        let ptr = GetWindowLongPtrW(parent, GWLP_USERDATA) as *const App;
        if ptr.is_null() { None } else { Some(ptr) }
    }
}

unsafe fn paint_meter(hwnd: HWND, hdc: HDC) {
    unsafe {
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let w = rc.right - rc.left;
        let h = rc.bottom - rc.top;
        if w <= 0 || h <= 0 {
            return;
        }

        let (pct, font, dpi) = match parent_app(hwnd) {
            Some(ptr) => {
                let app = &*ptr;
                let pct = app
                    .shared
                    .metrics
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .phys_pct();
                (pct, app.ui.fonts.big, app.ui.dpi.max(96))
            }
            None => (0.0, HFONT::default(), 96),
        };

        let mem = CreateCompatibleDC(Some(hdc));
        if mem.0.is_null() {
            return;
        }
        let bmp = CreateCompatibleBitmap(hdc, w, h);
        let old_bmp = SelectObject(mem, HGDIOBJ(bmp.0));

        let bg_brush = CreateSolidBrush(crate::theme::bg());
        FillRect(mem, &rc, bg_brush);
        let _ = DeleteObject(HGDIOBJ(bg_brush.0));

        let track_h = scale_logical(10, dpi).min(h / 2).max(8);
        let margin = scale_logical(6, dpi);
        let top = (h - scale_logical(21, dpi)).min(h - track_h - 1).max(0);

        let color = if pct >= 90.0 {
            crate::theme::red()
        } else if pct >= 70.0 {
            crate::theme::orange()
        } else {
            crate::theme::accent()
        };

        let old_font = if !font.0.is_null() {
            SelectObject(mem, HGDIOBJ(font.0))
        } else {
            HGDIOBJ::default()
        };
        SetBkMode(mem, TRANSPARENT);
        SetTextColor(mem, color);
        let mut pct_text: Vec<u16> = format_percent(pct).encode_utf16().collect();
        let mut text_rc = RECT {
            left: rc.left,
            top: rc.top,
            right: rc.right,
            bottom: top.saturating_sub(2).max(rc.top + 1),
        };
        DrawTextW(
            mem,
            &mut pct_text,
            &mut text_rc,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        if !old_font.0.is_null() {
            SelectObject(mem, old_font);
        }

        if let Some(ptr) = parent_app(hwnd) {
            let prev = SelectObject(mem, HGDIOBJ((*ptr).ui.fonts.group.0));
            let mut label = if pct >= 90. {
                "위험"
            } else if pct >= 70. {
                "주의"
            } else {
                "정상"
            }
            .encode_utf16()
            .collect::<Vec<_>>();
            let mut bounds = RECT {
                left: w * 3 / 4,
                top: 0,
                right: w,
                bottom: top,
            };
            DrawTextW(
                mem,
                &mut label,
                &mut bounds,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            SelectObject(mem, prev);
        }
        let null_pen = CreatePen(PS_NULL, 0, windows::Win32::Foundation::COLORREF(0));
        let old_pen = SelectObject(mem, HGDIOBJ(null_pen.0));

        let track_brush = CreateSolidBrush(crate::theme::track());
        let old_brush = SelectObject(mem, HGDIOBJ(track_brush.0));
        let _ = RoundRect(
            mem,
            margin,
            top,
            w - margin,
            top + track_h,
            track_h,
            track_h,
        );

        let inner = (w - 2 * margin).max(1);
        let fill = ((inner as f64 * pct.clamp(0.0, 100.0)) / 100.0).round() as i32;
        if fill > 0 {
            let fill_w = fill.max(track_h).min(inner);
            let fill_brush = CreateSolidBrush(color);
            let prev = SelectObject(mem, HGDIOBJ(fill_brush.0));
            let _ = RoundRect(
                mem,
                margin,
                top,
                margin + fill_w,
                top + track_h,
                track_h,
                track_h,
            );
            SelectObject(mem, prev);
            let _ = DeleteObject(HGDIOBJ(fill_brush.0));
        }

        SelectObject(mem, old_brush);
        SelectObject(mem, old_pen);
        let _ = DeleteObject(HGDIOBJ(track_brush.0));
        let _ = DeleteObject(HGDIOBJ(null_pen.0));

        let _ = BitBlt(hdc, 0, 0, w, h, Some(mem), 0, 0, SRCCOPY);
        SelectObject(mem, old_bmp);
        let _ = DeleteObject(HGDIOBJ(bmp.0));
        let _ = DeleteDC(mem);
    }
}
