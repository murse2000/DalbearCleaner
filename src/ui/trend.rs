//! Home memory usage trend graph child window.

use super::meter::parent_app;
use super::scale_logical;
use crate::trend::TREND_SAMPLES;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreatePen, CreateSolidBrush,
    DRAW_TEXT_FORMAT, DT_CENTER, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER,
    DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, HDC, HFONT, HGDIOBJ, LineTo, MoveToEx,
    PAINTSTRUCT, PS_SOLID, SRCCOPY, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetClientRect, WM_ERASEBKGND, WM_PAINT,
};

/// Plot rectangle `(left, top, right, bottom)` leaving room for axis labels.
pub fn trend_plot_bounds(width: i32, height: i32, dpi: u32) -> (i32, i32, i32, i32) {
    let left = scale_logical(34, dpi);
    let right = width - scale_logical(8, dpi);
    let top = scale_logical(20, dpi);
    let bottom = height - scale_logical(18, dpi);
    (left, top, right, bottom)
}

unsafe fn draw_label(hdc: HDC, text: &str, mut rc: RECT, flags: DRAW_TEXT_FORMAT) {
    let mut text_w: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        DrawTextW(hdc, &mut text_w, &mut rc, flags);
    }
}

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
            windows::Win32::UI::WindowsAndMessaging::WM_PRINTCLIENT => {
                paint_trend(hwnd, HDC(wparam.0 as *mut std::ffi::c_void));
                LRESULT(0)
            }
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

        let bg_brush = CreateSolidBrush(crate::theme::bg());
        FillRect(mem, &rc, bg_brush);
        let _ = DeleteObject(HGDIOBJ(bg_brush.0));

        use super::visual::{block, rect};
        use crate::theme::{hero, rgb};
        let radius = (h / 4).min(w / 10);
        block(mem, rect(0, -radius, w, h + radius), hero(), radius);
        let old_font = if !font.0.is_null() {
            SelectObject(mem, HGDIOBJ(font.0))
        } else {
            HGDIOBJ::default()
        };
        SetBkMode(mem, TRANSPARENT);

        let (left, top, right, bottom) = trend_plot_bounds(w - w / 24, h - h / 12, dpi);
        let left = left + w / 44;
        let right = right + scale_logical(8, dpi);
        if right > left && bottom > top {
            SetTextColor(mem, rgb(183, 202, 231));
            draw_label(
                mem,
                "최근 60초",
                RECT {
                    left,
                    top: scale_logical(1, dpi),
                    right,
                    bottom: scale_logical(18, dpi),
                },
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            if let Some(last) = samples.last() {
                SetTextColor(mem, rgb(129, 181, 255));
                let first = samples.first().copied().unwrap_or(*last);
                let latest = match (samples.len(), last - first) {
                    (0..=1, _) => "측정 중".to_owned(),
                    (_, d) if d.abs() < 0.05 => "변화  0.0%p".to_owned(),
                    (_, d) => format!("변화  {d:+.1}%p"),
                };
                draw_label(
                    mem,
                    &latest,
                    RECT {
                        left: left + scale_logical(120, dpi),
                        top: scale_logical(1, dpi),
                        right,
                        bottom: scale_logical(18, dpi),
                    },
                    DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
                SetTextColor(mem, rgb(183, 202, 231));
            }

            let grid_pen = CreatePen(PS_SOLID, scale_logical(1, dpi).max(1), rgb(48, 67, 100));
            let old_pen = SelectObject(mem, HGDIOBJ(grid_pen.0));
            for step in 0..=4 {
                let y = bottom - ((bottom - top) as f64 * step as f64 / 4.0).round() as i32;
                let _ = MoveToEx(mem, left, y, None);
                let _ = LineTo(mem, right, y);
            }
            let mid_x = (left + right) / 2;
            for x in [left, mid_x, right] {
                let _ = MoveToEx(mem, x, top, None);
                let _ = LineTo(mem, x, bottom);
            }
            SelectObject(mem, old_pen);
            let _ = DeleteObject(HGDIOBJ(grid_pen.0));

            let label_half = scale_logical(7, dpi);
            for (center_y, text) in [(top, "100%"), ((top + bottom) / 2, "50%"), (bottom, "0%")] {
                draw_label(
                    mem,
                    text,
                    RECT {
                        left: 0,
                        top: center_y - label_half,
                        right: left - scale_logical(4, dpi),
                        bottom: center_y + label_half,
                    },
                    DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
            }

            let x_top = bottom + scale_logical(2, dpi);
            let x_bottom = h - h / 12;
            draw_label(
                mem,
                "-60초",
                RECT {
                    left,
                    top: x_top,
                    right: left + scale_logical(44, dpi),
                    bottom: x_bottom,
                },
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            draw_label(
                mem,
                "-30초",
                RECT {
                    left: mid_x - scale_logical(24, dpi),
                    top: x_top,
                    right: mid_x + scale_logical(24, dpi),
                    bottom: x_bottom,
                },
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            draw_label(
                mem,
                "지금",
                RECT {
                    left: right - scale_logical(40, dpi),
                    top: x_top,
                    right,
                    bottom: x_bottom,
                },
                DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );

            let points = trend_points(&samples, left, top, right, bottom);
            if points.len() >= 2 {
                use windows::Win32::Foundation::POINT;
                use windows::Win32::Graphics::Gdi::{GetStockObject, NULL_PEN, Polygon};
                let mut area: Vec<_> = points.iter().map(|&(x, y)| POINT { x, y }).collect();
                area.push(POINT {
                    x: right,
                    y: bottom,
                });
                area.push(POINT {
                    x: points[0].0,
                    y: bottom,
                });
                let fill = CreateSolidBrush(rgb(43, 72, 119));
                let old = SelectObject(mem, HGDIOBJ(fill.0));
                let pen = SelectObject(mem, GetStockObject(NULL_PEN));
                let _ = Polygon(mem, &area);
                SelectObject(mem, pen);
                SelectObject(mem, old);
                let _ = DeleteObject(HGDIOBJ(fill.0));

                let pen = CreatePen(PS_SOLID, scale_logical(2, dpi).max(1), rgb(129, 181, 255));
                let old_pen = SelectObject(mem, HGDIOBJ(pen.0));
                let _ = MoveToEx(mem, points[0].0, points[0].1, None);
                for &(x, y) in &points[1..] {
                    let _ = LineTo(mem, x, y);
                }
                SelectObject(mem, old_pen);
                let _ = DeleteObject(HGDIOBJ(pen.0));
            }
            if let Some(&(x, y)) = points.last() {
                let dot = scale_logical(3, dpi).max(2);
                let dot_rc = RECT {
                    left: x - dot,
                    top: y - dot,
                    right: x + dot + 1,
                    bottom: y + dot + 1,
                };
                block(mem, dot_rc, rgb(180, 218, 255), dot * 2);
            }
        }

        if !old_font.0.is_null() {
            SelectObject(mem, old_font);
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
    fn trend_plot_bounds_reserve_axis_label_margins() {
        let (left, top, right, bottom) = trend_plot_bounds(400, 96, 96);
        assert_eq!((left, top, right, bottom), (34, 20, 392, 78));
        assert!(left > 0 && top > 0 && right < 400 && bottom < 96);
        assert!(right - left > 300 && bottom - top > 40);

        let (l120, t120, r120, b120) = trend_plot_bounds(500, 120, 120);
        assert!(l120 > left && t120 > top);
        assert!(r120 <= 500 && b120 < 120);
        let (l150, _, _, b150) = trend_plot_bounds(600, 144, 150);
        assert!(l150 > l120 && b150 < 144);
    }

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
