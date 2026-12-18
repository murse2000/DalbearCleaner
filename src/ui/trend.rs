//! Home memory usage trend graph child window.

use super::meter::parent_app;
use super::{COLOR_ACCENT, COLOR_BG, COLOR_MUTED, scale_logical};
use crate::trend::TREND_SAMPLES;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreatePen, CreateSolidBrush,
    DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, EndPaint,
    FillRect, HDC, HFONT, HGDIOBJ, LineTo, MoveToEx, PAINTSTRUCT, PS_SOLID, SRCCOPY, SelectObject,
    SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetClientRect, WM_ERASEBKGND, WM_PAINT,
};

/// Map samples to plot coordinates: newest sample at `right`, 0% at `bottom`,
/// 100% at `top`.
pub fn trend_points(
    samples: &[f32],
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
) -> Vec<(i32, i32)> {
    if samples.is_empty() || right <= left || bottom <= top {
        return Vec::new();
    }
    let step = (right - left) as f64 / (TREND_SAMPLES - 1) as f64;
    let len = samples.len();
    samples
        .iter()
        .enumerate()
        .map(|(i, raw)| {
            let value = if raw.is_finite() {
                f64::from(*raw).clamp(0.0, 100.0)
            } else {
                0.0
            };
            let x = right as f64 - (len - 1 - i) as f64 * step;
            let y = bottom as f64 - (value / 100.0) * (bottom - top) as f64;
            (
                (x.round() as i32).clamp(left, right),
                (y.round() as i32).clamp(top, bottom),
            )
        })
        .collect()
}

pub(super) unsafe extern "system" fn trend_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                paint_trend(hwnd, hdc);
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

unsafe fn paint_trend(hwnd: HWND, hdc: HDC) {
    unsafe {
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let w = rc.right - rc.left;
        let h = rc.bottom - rc.top;
        if w <= 0 || h <= 0 {
            return;
        }

        let (samples, font, dpi) = match parent_app(hwnd) {
            Some(ptr) => {
                let app = &*ptr;
                let samples: Vec<f32> = app
                    .shared
                    .trend
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .samples()
                    .to_vec();
                (samples, app.ui.fonts.small, app.ui.dpi.max(96))
            }
            None => (Vec::new(), HFONT::default(), 96),
        };

        let mem = CreateCompatibleDC(Some(hdc));
        if mem.0.is_null() {
            return;
        }
        let bmp = CreateCompatibleBitmap(hdc, w, h);
        let old_bmp = SelectObject(mem, HGDIOBJ(bmp.0));

        let bg_brush = CreateSolidBrush(COLOR_BG);
        FillRect(mem, &rc, bg_brush);
        let _ = DeleteObject(HGDIOBJ(bg_brush.0));

        let old_font = if !font.0.is_null() {
            SelectObject(mem, HGDIOBJ(font.0))
        } else {
            HGDIOBJ::default()
        };
        SetBkMode(mem, TRANSPARENT);
        SetTextColor(mem, COLOR_MUTED);
        let mut label: Vec<u16> = "최근 60초".encode_utf16().collect();
        let mut label_rc = RECT {
            left: scale_logical(4, dpi),
            top: scale_logical(1, dpi),
            right: w,
            bottom: scale_logical(18, dpi),
        };
        DrawTextW(
            mem,
            &mut label,
            &mut label_rc,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        if !old_font.0.is_null() {
            SelectObject(mem, old_font);
        }

        let left = scale_logical(4, dpi);
        let right = w - scale_logical(4, dpi);
        let top = scale_logical(20, dpi);
        let bottom = h - scale_logical(4, dpi);
        let points = trend_points(&samples, left, top, right, bottom);
        if points.len() >= 2 {
            let pen = CreatePen(PS_SOLID, scale_logical(2, dpi).max(1), COLOR_ACCENT);
            let old_pen = SelectObject(mem, HGDIOBJ(pen.0));
            let _ = MoveToEx(mem, points[0].0, points[0].1, None);
            for &(x, y) in &points[1..] {
                let _ = LineTo(mem, x, y);
            }
            SelectObject(mem, old_pen);
            let _ = DeleteObject(HGDIOBJ(pen.0));
        } else if let Some(&(x, y)) = points.first() {
            let dot = scale_logical(3, dpi).max(2);
            let dot_rc = RECT {
                left: x - dot,
                top: y - dot,
                right: x + dot + 1,
                bottom: y + dot + 1,
            };
            let brush = CreateSolidBrush(COLOR_ACCENT);
            FillRect(mem, &dot_rc, brush);
            let _ = DeleteObject(HGDIOBJ(brush.0));
        }

        let _ = BitBlt(hdc, 0, 0, w, h, Some(mem), 0, 0, SRCCOPY);
        SelectObject(mem, old_bmp);
        let _ = DeleteObject(HGDIOBJ(bmp.0));
        let _ = DeleteDC(mem);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trend_points_map_samples_into_bounds_with_newest_at_right() {
        assert!(trend_points(&[], 0, 0, 100, 50).is_empty());
        let one = trend_points(&[50.0], 0, 0, 100, 50);
        assert_eq!(one, vec![(100, 25)]);
        let two = trend_points(&[0.0, 100.0], 0, 0, 100, 50);
        assert_eq!(two.len(), 2);
        assert_eq!(two[1], (100, 0));
        assert!(two[0].0 < 100 && two[0].1 == 50);
        let full = trend_points(&[0.0; 60], 0, 0, 100, 50);
        assert_eq!(full.len(), 60);
        assert!(full.iter().all(|&(x, y)| (0..=100).contains(&x) && y == 50));
        assert!(full[0].0 >= 0);
        let clamped = trend_points(&[-999.0, 999.0], 10, 10, 110, 60);
        assert!(
            clamped
                .iter()
                .all(|&(x, y)| (10..=110).contains(&x) && (10..=60).contains(&y))
        );
    }
}
