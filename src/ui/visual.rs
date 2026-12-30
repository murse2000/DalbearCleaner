//! GDI drawing for the dashboard, monitor layout, process rows and history.
use super::advanced::*;
use super::*;
use crate::util::format_freed;
use windows::Win32::Foundation::{COLORREF, CloseHandle};
use windows::Win32::Graphics::Gdi::{
    DEVMODEW, DT_END_ELLIPSIS, DT_RIGHT, DrawFocusRect, ENUM_CURRENT_SETTINGS,
    EnumDisplaySettingsW, GetStockObject, NULL_PEN,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DI_NORMAL, DestroyIcon, DrawIconEx, HICON, IDI_APPLICATION, LoadIconW,
};

#[derive(Default)]
pub(super) struct Icon(HICON);
impl Icon {
    pub fn for_pid(pid: u32) -> Self {
        let mut icon = Self::default();
        unsafe {
            let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                return icon;
            };
            let mut buf = [0u16; 1024];
            let mut len = 1023;
            let ok = QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_FORMAT(0),
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            );
            let _ = CloseHandle(handle);
            if ok.is_ok() && buf[1] == b':' as u16 {
                windows::Win32::UI::Shell::ExtractIconExW(
                    PCWSTR(buf.as_ptr()),
                    0,
                    None,
                    Some(&mut icon.0),
                    1,
                );
            }
        }
        icon
    }
}
impl Drop for Icon {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            unsafe {
                let _ = DestroyIcon(self.0);
            }
        }
    }
}

pub fn bounds(displays: &[crate::night_color::Display]) -> Vec<RECT> {
    displays
        .iter()
        .enumerate()
        .map(|(i, d)| unsafe {
            let mut mode = DEVMODEW {
                dmSize: size_of::<DEVMODEW>() as u16,
                ..Default::default()
            };
            if EnumDisplaySettingsW(
                PCWSTR(wide(&d.path).as_ptr()),
                ENUM_CURRENT_SETTINGS,
                &mut mode,
            )
            .as_bool()
            {
                let p = mode.Anonymous1.Anonymous2.dmPosition;
                rect(p.x, p.y, mode.dmPelsWidth as i32, mode.dmPelsHeight as i32)
            } else {
                rect(i as i32 * 1600, 0, 1600, 900)
            }
        })
        .collect()
}
fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}
pub(super) fn fit(screens: &[RECT], w: i32, h: i32) -> Vec<RECT> {
    let Some(first) = screens.first() else {
        return vec![];
    };
    let b = screens.iter().fold(*first, |b, r| RECT {
        left: b.left.min(r.left),
        right: b.right.max(r.right),
        top: b.top.min(r.top),
        bottom: b.bottom.max(r.bottom),
    });
    let (bw, bh) = ((b.right - b.left).max(1), (b.bottom - b.top).max(1));
    let scale = ((w - 12) as f64 / bw as f64).min((h - 12) as f64 / bh as f64);
    let px = |x: i32| (x as f64 * scale).round() as i32;
    screens
        .iter()
        .map(|r| {
            rect(
                (w - px(bw)) / 2 + px(r.left - b.left) + 2,
                (h - px(bh)) / 2 + px(r.top - b.top) + 2,
                (px(r.right - r.left) - 4).max(1),
                (px(r.bottom - r.top) - 4).max(1),
            )
        })
        .collect()
}

#[derive(Clone, Default)]
pub(super) struct Day {
    instant: u64,
    delayed: i64,
    count: usize,
    measured: usize,
}
pub fn aggregate(history: &CleanHistory, range: usize, today: &str) -> (Vec<Day>, String) {
    let now = history::ordinal(today).unwrap_or_default();
    let mut days = vec![Day::default(); range];
    let (mut manual, mut failed, mut increased) = (0, 0, 0);
    for r in &history.records {
        let Some(date) = history::ordinal(&r.time) else {
            continue;
        };
        let Some(day) = days.get_mut((now - date) as usize) else {
            continue;
        };
        day.count += 1;
        day.instant = day.instant.saturating_add(r.freed_bytes);
        manual += usize::from(r.manual);
        failed += usize::from(!r.failed.is_empty());
        if let Some(delta) = r.delta_30s {
            day.delayed = day.delayed.saturating_add(delta);
            day.measured += 1;
            increased += usize::from(delta > 0);
        }
    }
    days.reverse();
    let count: usize = days.iter().map(|d| d.count).sum();
    let samples: usize = days.iter().map(|d| d.measured).sum();
    let bytes = days.iter().fold(0u64, |v, d| v.saturating_add(d.instant));
    (
        days,
        format!(
            "최근 {range}일   ·   정리 {count}회   ·   직후 합계 {}\r\n수동 {manual}회   자동 {}회   실패 포함 {failed}회\r\n30초 후 가용량 증가   {increased} / {samples}건",
            format_freed(bytes),
            count - manual
        ),
    )
}
pub(super) fn block(dc: HDC, r: RECT, color: COLORREF, radius: i32) {
    if r.right <= r.left || r.bottom <= r.top {
        return;
    }
    unsafe {
        let brush = CreateSolidBrush(color);
        let old = SelectObject(dc, HGDIOBJ(brush.0));
        let pen = SelectObject(dc, GetStockObject(NULL_PEN));
        let _ = RoundRect(dc, r.left, r.top, r.right, r.bottom, radius, radius);
        SelectObject(dc, pen);
        SelectObject(dc, old);
        let _ = DeleteObject(HGDIOBJ(brush.0));
    }
}
fn text(
    dc: HDC,
    mut r: RECT,
    value: &str,
    color: COLORREF,
    font: HFONT,
    align: windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT,
) {
    unsafe {
        let old = SelectObject(dc, HGDIOBJ(font.0));
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, color);
        DrawTextW(
            dc,
            &mut value.encode_utf16().collect::<Vec<_>>(),
            &mut r,
            align | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
        SelectObject(dc, old);
    }
}
fn chart(dc: HDC, w: i32, h: i32, f: &Fonts, days: &[Day]) {
    let green = theme::rgb(19, 156, 125);
    let high = days
        .iter()
        .map(|d| d.instant.max(d.delayed.max(0) as u64))
        .max()
        .unwrap_or(0);
    let low = days
        .iter()
        .map(|d| d.delayed.min(0).unsigned_abs())
        .max()
        .unwrap_or(0);
    let span = high.saturating_add(low).max(1);
    let height = |v: u64| (v as f64 / span as f64 * (h * 60 / 100) as f64).round() as i32;
    let zero = h * 76 / 100 - height(low);
    text(
        dc,
        rect(0, 0, w / 2, h / 8),
        "■ 직후 확보량",
        theme::accent(),
        f.group,
        DT_CENTER,
    );
    text(
        dc,
        rect(w / 2, 0, w / 2, h / 8),
        "■ 30초 후 증감",
        green,
        f.group,
        DT_CENTER,
    );
    block(dc, rect(10, zero, w - 20, 1), theme::muted(), 1);
    let step = (w - 28) / days.len().max(1) as i32;
    let bw = (step * 2 / 5).clamp(2, w / 12);
    for (i, d) in days.iter().enumerate() {
        let x = 14 + (w - 28) * (2 * i as i32 + 1) / (2 * days.len() as i32);
        let a = height(d.instant);
        let b = height(d.delayed.unsigned_abs());
        block(dc, rect(x - bw, zero - a, bw, a), theme::accent(), 3);
        block(
            dc,
            rect(x + 1, if d.delayed >= 0 { zero - b } else { zero }, bw, b),
            if d.delayed < 0 { theme::red() } else { green },
            3,
        );
        let age = days.len() - 1 - i;
        if days.len() <= 7 || age.is_multiple_of(7) {
            let label = if age == 0 {
                "오늘".into()
            } else {
                format!("-{age}일")
            };
            text(
                dc,
                rect(
                    (x - w / 14).clamp(0, w - w / 7),
                    h * 78 / 100,
                    w / 7,
                    h / 10,
                ),
                &label,
                theme::muted(),
                f.small,
                DT_CENTER,
            );
        }
    }
    let caption = if days.iter().all(|d| d.count == 0) {
        "해당 기간 정리 기록 없음".into()
    } else if low == 0 {
        format!("일별 합계   ·   최대 {}", format_freed(high))
    } else {
        format!(
            "일별 합계   ·   최대 {}   ·   최저 -{}",
            format_freed(high),
            format_freed(low)
        )
    };
    text(
        dc,
        rect(0, h * 88 / 100, w, h / 10),
        &caption,
        theme::muted(),
        f.body,
        DT_CENTER,
    );
}
pub fn draw(ui: &Ui, dis: &DRAWITEMSTRUCT) -> bool {
    let id = dis.CtlID as usize;
    if matches!(
        id,
        ID_NAV_HOME | ID_NAV_HISTORY | ID_NAV_NIGHT | ID_NAV_TOOLS | ID_NAV_SETTINGS | SMART
    ) {
        return false;
    }
    let dc = dis.hDC;
    let r = dis.rcItem;
    let (w, h) = (r.right, r.bottom);
    if w < 24 || h < 3 {
        return true;
    }
    let f = &ui.fonts;
    let a = &ui.advanced;
    let pressed = dis.itemState.0 & ODS_SELECTED.0 != 0;
    block(dc, r, theme::bg(), 1);
    let base = if pressed {
        theme::accent_soft()
    } else {
        theme::surface()
    };
    match id {
        ID_BTN_CLEAN => {
            let color = if !unsafe { IsWindowEnabled(dis.hwndItem) }.as_bool() {
                theme::muted()
            } else if pressed {
                theme::rgb(24, 84, 175)
            } else {
                theme::rgb(34, 106, 222)
            };
            block(dc, r, color, h / 2);
            text(
                dc,
                r,
                &get_text(dis.hwndItem),
                theme::rgb(255, 255, 255),
                f.button,
                DT_CENTER,
            );
            let icon = crate::tray::load_resource_icon(if ui.animation.is_some() { 2 } else { 1 });
            if let Some(icon) = icon {
                let phase = ui
                    .animation
                    .as_ref()
                    .map_or(0., |(start, _, _)| start.elapsed().as_secs_f64());
                let dy = (phase * 18.).sin() * h as f64 * 0.12;
                unsafe {
                    let _ = DrawIconEx(
                        dc,
                        h / 3,
                        h / 6 + dy as i32,
                        icon,
                        h * 2 / 3,
                        h * 2 / 3,
                        0,
                        None,
                        DI_NORMAL,
                    );
                }
            }
        }
        CARDS => {
            let m = a.metrics.get();
            let values = [
                ("가용", m.avail_phys),
                ("커밋", m.commit_used),
                ("워킹 셋", m.ws_total),
                ("캐시", m.cached_bytes),
            ];
            for (i, (name, v)) in values.iter().enumerate() {
                let x = w * i as i32 / 4;
                let cw = w / 4 - 4;
                block(dc, rect(x, 0, cw, h), base, 16);
                text(
                    dc,
                    rect(x, 0, cw, h / 3),
                    name,
                    theme::muted(),
                    f.body,
                    DT_CENTER,
                );
                text(
                    dc,
                    rect(x, h / 3, cw, h / 4),
                    &format_freed(*v),
                    theme::text(),
                    f.group,
                    DT_CENTER,
                );
                let max = if i == 1 { m.commit_total } else { m.total_phys };
                let detail = if i == 1 {
                    format!(
                        "{} / {}",
                        format_percent(m.commit_pct()),
                        format_freed(m.commit_total)
                    )
                } else {
                    format_percent(*v as f64 * 100.0 / max.max(1) as f64)
                };
                text(
                    dc,
                    rect(x, h * 7 / 12, cw, h / 4),
                    &detail,
                    theme::muted(),
                    f.small,
                    DT_CENTER,
                );
                let width = ((cw - 14) as f64 * (*v as f64 / max.max(1) as f64).min(1.)) as i32;
                block(dc, rect(x + 7, h * 7 / 8, cw - 14, 4), theme::track(), 4);
                block(dc, rect(x + 7, h * 7 / 8, width, 4), theme::accent(), 4);
            }
        }
        MAP => {
            for (i, b) in fit(&a.bounds, w, h).into_iter().enumerate() {
                let selected = a.selected() == Some(&a.monitors[i].id);
                block(
                    dc,
                    b,
                    if selected {
                        theme::accent_soft()
                    } else {
                        theme::track()
                    },
                    9,
                );
                text(
                    dc,
                    b,
                    &a.monitors[i].path.replace(r"\\.\DISPLAY", ""),
                    if selected {
                        theme::accent()
                    } else {
                        theme::text()
                    },
                    f.title,
                    DT_CENTER,
                );
            }
        }
        CHART => {
            block(dc, r, base, 18);
            chart(dc, w, h, f, &a.bars.borrow());
        }
        ROW..=LAST => {
            if let Some(p) = a.rows.get(id - ROW) {
                block(dc, r, base, 2);
                let peak = a.rows.iter().map(|v| v.ws).max().unwrap_or(1).max(1);
                block(dc, rect(w / 2, h / 3, w / 5, h / 3), theme::track(), 5);
                block(
                    dc,
                    rect(
                        w / 2,
                        h / 3,
                        (w as f64 * 0.2 * p.ws as f64 / peak as f64) as i32,
                        h / 3,
                    ),
                    theme::accent(),
                    5,
                );
                unsafe {
                    let icon = a
                        .icons
                        .get(&p.pid)
                        .map(|i| i.0)
                        .filter(|v| !v.0.is_null())
                        .unwrap_or_else(|| LoadIconW(None, IDI_APPLICATION).unwrap_or_default());
                    let _ = DrawIconEx(dc, 2, 1, icon, h - 2, h - 2, 0, None, DI_NORMAL);
                }
                text(
                    dc,
                    rect(h + 4, 0, w / 2 - h - 6, h),
                    &format!("{} · {}", p.name, p.pid),
                    theme::text(),
                    f.body,
                    windows::Win32::Graphics::Gdi::DT_LEFT,
                );
                text(
                    dc,
                    rect(w * 7 / 10, 0, w * 3 / 10 - 6, h),
                    &format!("{}   ＋", format_freed(p.ws)),
                    theme::accent(),
                    f.body,
                    DT_RIGHT,
                );
            }
        }
        _ => {
            let enabled = unsafe { IsWindowEnabled(dis.hwndItem) }.as_bool();
            let edge = if pressed {
                theme::accent()
            } else {
                theme::track()
            };
            let radius = (h / 2).min(20);
            block(dc, r, edge, radius);
            block(dc, rect(1, 1, w - 2, h - 2), base, radius);
            text(
                dc,
                r,
                &get_text(dis.hwndItem),
                if !enabled {
                    theme::muted()
                } else if matches!(id, MINI | STATS | DISPLAY | SEARCH | PREVIEW | RUN) {
                    theme::accent()
                } else {
                    theme::text()
                },
                f.group,
                DT_CENTER,
            );
        }
    }
    if dis.itemState.0 & windows::Win32::UI::Controls::ODS_FOCUS.0 != 0 {
        unsafe {
            let _ = DrawFocusRect(dc, &r);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn map_preserves_negative_coordinates_and_orientation() {
        let result = fit(
            &[rect(-1920, 0, 1920, 1080), rect(0, -300, 1080, 1920)],
            360,
            90,
        );
        assert!(result[0].right < result[1].left && result[1].top < result[0].top);
        assert!(
            result
                .iter()
                .all(|r| r.left >= 0 && r.right <= 360 && r.bottom <= 90)
        );
    }
    #[test]
    fn stats_compare_signed_samples_and_filter_dates() {
        let mut h = CleanHistory::default();
        for (when, n) in [
            ("2026-12-30", Some(-500)),
            ("2026-12-31", None),
            ("2026-12-05", Some(20)),
        ] {
            h.push(history::CleanRecord {
                time: when.into(),
                manual: true,
                kind: history::RecordKind::Full,
                freed_bytes: 1000,
                delta_30s: n,
                duration_ms: 0,
                succeeded: vec![],
                failed: vec![],
            });
        }
        let (days, _) = aggregate(&h, 7, "2026-12-31");
        assert_eq!(days[5].delayed, -500);
        assert_eq!(days[6].measured, 0);
        assert_eq!(days.iter().map(|d| d.count).sum::<usize>(), 2);
        assert_eq!(
            aggregate(&h, 30, "2026-12-31")
                .0
                .iter()
                .map(|d| d.count)
                .sum::<usize>(),
            3
        );
    }
}
