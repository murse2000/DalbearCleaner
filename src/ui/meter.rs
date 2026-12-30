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

        use super::visual::{block, rect, text};
        use crate::theme::{hero, rgb};
        use windows::Win32::Graphics::Gdi::{DT_LEFT, DT_RIGHT};
        let pad = w / 24;
        let radius = (h / 3).min(w / 10);
        block(mem, rect(0, 0, w, h + radius), hero(), radius);
        let bar = (h / 14).max(4);
        let y = h - bar - h / 9;
        let (status, color) = if pct >= 90. {
            ("위험", rgb(255, 142, 145))
        } else if pct >= 70. {
            ("주의", rgb(255, 202, 113))
        } else {
            ("정상", rgb(104, 228, 199))
        };
        text(
            mem,
            rect(pad, 0, w / 2, y),
            &format_percent(pct),
            rgb(250, 252, 255),
            font,
            DT_LEFT,
        );
        if let Some(ptr) = parent_app(hwnd) {
            let fonts = (*ptr).ui.fonts;
            let badge_w = scale_logical(56, dpi).min(w / 5);
            let badge_h = scale_logical(23, dpi).min(y);
            let x = w - pad - badge_w;
            let top = (y - badge_h) / 2;
            block(
                mem,
                rect(x, top, badge_w, badge_h),
                rgb(47, 66, 97),
                badge_h,
            );
            block(
                mem,
                rect(
                    x + badge_w / 6,
                    y / 2 - badge_h / 8,
                    badge_h / 4,
                    badge_h / 4,
                ),
                color,
                badge_h,
            );
            text(
                mem,
                rect(x + badge_w / 4, top, badge_w * 7 / 10, badge_h),
                status,
                color,
                fonts.group,
                DT_CENTER,
            );
            text(
                mem,
                rect(w / 2, 0, x - w / 2 - pad / 2, y),
                "메모리 상태",
                rgb(191, 207, 233),
                fonts.body,
                DT_RIGHT,
            );
        }
        let length = w - 2 * pad;
        block(mem, rect(pad, y, length, bar), rgb(60, 80, 115), bar);
        block(
            mem,
            rect(
                pad,
                y,
                (pct.clamp(0., 100.) * length as f64 / 100.).round() as i32,
                bar,
            ),
            color,
            bar,
        );
        let _ = BitBlt(hdc, 0, 0, w, h, Some(mem), 0, 0, SRCCOPY);
        SelectObject(mem, old_bmp);
        let _ = DeleteObject(HGDIOBJ(bmp.0));
        let _ = DeleteDC(mem);
    }
}
