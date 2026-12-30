//! Additional pages share the main window's fonts, focus handling and DPI.
use super::*;
use windows::Win32::UI::WindowsAndMessaging::{
    CB_ADDSTRING, CB_GETCURSEL, CB_RESETCONTENT, CB_SETCURSEL,
};

pub const SMART: usize = 910;
pub const DISPLAY: usize = 911;
pub const STATS: usize = 912;
pub const PICK: usize = 913;
pub const EXCEPT: usize = 914;

pub const PREVIEW: usize = 916;
pub const MONITOR: usize = 917;
pub const PRESETS: usize = 918;

pub const OFFSET: usize = 920;
pub const APPS: usize = 921;
pub const EXCEPTIONS: usize = 922;
pub const PROTECT: usize = 923;
pub const ADAPTIVE: usize = 924;

const CHART_NOTE: usize = 973;
const RESULT: usize = 972;
pub const SORT: usize = 931;
pub const ROW: usize = 940;
pub const LAST: usize = 949;
pub const CHART: usize = 950;
pub const RANGE: usize = 951;
pub const MAP: usize = 952;
pub const SLIDE: usize = 953;
pub const SEARCH: usize = 954;
pub const QUERY: usize = 955;
pub const HIT: usize = 956;
pub const END: usize = 962;
pub const COMPACT: usize = 963;
pub const NUMERIC: usize = 964;
pub const MINI: usize = 965;
pub const EXPAND: usize = 966;
pub const RUN: usize = 967;
pub const USAGE: usize = 968;
pub const CARDS: usize = 969;
pub const EFFECT: usize = 970;
pub const OPEN_MINI: usize = 971;
pub const MATCHES: [(&str, usize); 7] = [
    ("자동 정리 · 임계치 · 테마 · 업데이트", ID_NAV_SETTINGS),
    ("단축키 변경", ID_BTN_HOTKEYS),
    ("스마트 관리 · 보호 앱 · 메모리", SMART),
    ("클립보드 · 절전 방지", ID_NAV_TOOLS),
    ("야간 색온도 · 일몰 일정", ID_NAV_NIGHT),
    ("모니터 · 화면별 보정 · 예외 앱", DISPLAY),
    ("기록 · 통계 · 확보량", STATS),
];

const STATUS: usize = 926;
const WARNING: usize = 927;
const SUMMARY: usize = 928;
const NOTE: usize = 929;
const NIGHT_NOTE: usize = 930;

#[derive(Default)]
pub struct Advanced {
    controls: Vec<(usize, HWND, Page, [i32; 4])>,
    pub(crate) rows: Vec<crate::smart::Process>,
    pub(super) icons: std::collections::HashMap<u32, visual::Icon>,
    pub(super) bounds: Vec<RECT>,
    pub(super) bars: std::cell::RefCell<Vec<visual::Day>>,
    pub(super) metrics: std::cell::Cell<Metrics>,
    pub(super) monitors: Vec<crate::night_color::Display>,
}
impl Advanced {
    pub(super) fn new(p: HWND, h: HINSTANCE) -> Self {
        use Page::*;
        let mut a = Self::default();
        let mut add = |id, w, page, rect| a.controls.push((id, w, page, rect));
        let button = |label, id| make_button(p, label, id, h, true);
        let label = |text| make_label(p, text, SS_LEFT, h);
        add(MINI, button("미니 위젯", MINI), Home, [250, 306, 132, 36]);
        add(
            DISPLAY,
            button("화면별 설정", DISPLAY),
            Night,
            [260, 31, 120, 24],
        );
        add(
            STATS,
            button("통계 보기", STATS),
            History,
            [260, 410, 120, 24],
        );
        add(
            0,
            label("상위 10개 · 행을 눌러 보호 목록에 추가"),
            Smart,
            [18, 36, 226, 20],
        );

        let custom = |title, id| make_button(p, title, id, h, true);
        add(
            SORT,
            make_combo(
                p,
                SORT,
                &["메모리 순".into(), "이름 순".into(), "PID 순".into()],
                h,
            ),
            Smart,
            [249, 32, 132, 130],
        );
        for i in 0..10 {
            add(
                ROW + i,
                custom("보호 추가", ROW + i),
                Smart,
                [18, 58 + 17 * i as i32, 364, 17],
            );
        }
        add(
            CARDS,
            custom("메모리 상세", CARDS),
            Home,
            [18, 222, 364, 75],
        );
        add(
            EFFECT,
            make_label(p, "", SS_CENTER, h),
            Home,
            [18, 377, 364, 18],
        );
        add(
            SEARCH,
            button("화면 · 검색", SEARCH),
            Settings,
            [251, 404, 116, 25],
        );
        add(0, label("설정 검색"), Search, [18, 40, 360, 22]);
        add(QUERY, make_edit(p, "", QUERY, h), Search, [18, 66, 364, 25]);
        for (i, (name, _)) in MATCHES.iter().enumerate() {
            add(
                HIT + i,
                button(name, HIT + i),
                Search,
                [18, 99 + i as i32 * 30, 364, 28],
            );
        }
        add(RESULT, label(""), Search, [18, 311, 364, 18]);
        add(
            COMPACT,
            make_checkbox(p, "컴팩트 모드  400 × 448", COMPACT, h),
            Search,
            [18, 335, 360, 24],
        );
        add(
            NUMERIC,
            make_checkbox(p, "트레이에 메모리 사용률 숫자 표시", NUMERIC, h),
            Search,
            [18, 368, 360, 24],
        );
        add(
            OPEN_MINI,
            button("미니 위젯 열기", OPEN_MINI),
            Search,
            [18, 404, 364, 28],
        );
        add(USAGE, label("측정 중"), Widget, [10, 9, 104, 48]);
        add(RUN, button("정리", RUN), Widget, [118, 12, 62, 40]);
        add(EXPAND, button("확대", EXPAND), Widget, [185, 12, 68, 40]);
        add(
            RANGE,
            make_combo(
                p,
                RANGE,
                &["오늘".into(), "최근 7일".into(), "최근 30일".into()],
                h,
            ),
            Stats,
            [256, 35, 126, 120],
        );
        add(CHART_NOTE, label(""), Stats, [18, 399, 364, 36]);
        add(
            CHART,
            custom("일별 확보량 비교", CHART),
            Stats,
            [18, 141, 364, 249],
        );
        add(MAP, custom("모니터 선택", MAP), Displays, [18, 34, 364, 82]);
        unsafe {
            use windows::Win32::UI::Controls::*;
            let _ = InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_BAR_CLASSES,
            });
            let slider = controls::create_control(
                p,
                TRACKBAR_CLASSW,
                "",
                WS_CHILD | WS_TABSTOP | WINDOW_STYLE(TBS_AUTOTICKS),
                SLIDE,
                h,
            );
            SendMessageW(
                slider,
                TBM_SETRANGE,
                Some(WPARAM(1)),
                Some(LPARAM(20 << 16)),
            );
            add(SLIDE, slider, Displays, [18, 161, 192, 34]);
        }

        add(WARNING, label(""), Smart, [18, 237, 364, 18]);
        add(STATUS, label(""), Smart, [18, 258, 364, 18]);
        add(
            PROTECT,
            make_checkbox(p, "아래 앱 실행 중 자동 정리 보류", PROTECT, h),
            Smart,
            [18, 282, 360, 20],
        );
        add(APPS, make_edit(p, "", APPS, h), Smart, [18, 306, 364, 23]);
        add(
            PICK,
            button("실행 앱 추가", PICK),
            Smart,
            [18, 333, 118, 25],
        );
        add(
            PRESETS,
            button("AI·개발·렌더링 앱 추가", PRESETS),
            Smart,
            [144, 333, 238, 25],
        );
        add(
            ADAPTIVE,
            make_checkbox(
                p,
                "확보 효과가 연속으로 낮으면 정리 간격 늘리기",
                ADAPTIVE,
                h,
            ),
            Smart,
            [18, 365, 364, 20],
        );
        add(
            NOTE,
            label("쉼표로 구분 · 입력 후 자동 저장"),
            Smart,
            [18, 406, 244, 22],
        );

        add(
            MONITOR,
            make_combo(p, MONITOR, &[], h),
            Displays,
            [18, 121, 364, 180],
        );

        let values = (-10..=10)
            .map(|i| format!("{:+} K", i * 100))
            .collect::<Vec<_>>();
        add(
            OFFSET,
            make_combo(p, OFFSET, &values, h),
            Displays,
            [222, 162, 160, 200],
        );

        add(
            PREVIEW,
            button("저녁 색온도 10초 미리보기", PREVIEW),
            Displays,
            [18, 205, 364, 32],
        );
        add(
            0,
            label("전경에 있을 때 모든 화면의 야간 색온도를 해제할 앱"),
            Displays,
            [18, 260, 366, 38],
        );
        add(
            EXCEPTIONS,
            make_edit(p, "", EXCEPTIONS, h),
            Displays,
            [18, 302, 364, 24],
        );
        add(
            EXCEPT,
            button("실행 앱 추가", EXCEPT),
            Displays,
            [18, 336, 135, 26],
        );
        add(
            NIGHT_NOTE,
            label("쉼표로 구분 · 입력 후 자동 저장"),
            Displays,
            [18, 390, 245, 46],
        );

        add(
            0,
            label("정리 통계   /   최근 50건 기준"),
            Stats,
            [18, 43, 230, 22],
        );
        add(SUMMARY, label(""), Stats, [18, 74, 364, 64]);
        unsafe {
            SendMessageW(a.get(RANGE), CB_SETCURSEL, Some(WPARAM(1)), None);
            SendMessageW(a.get(SORT), CB_SETCURSEL, Some(WPARAM(0)), None);
        }
        a
    }
    pub fn get(&self, id: usize) -> HWND {
        self.controls.iter().find(|c| c.0 == id).unwrap().1
    }
    pub(super) fn layout(&self, size: Grid, dpi: u32) {
        for &(_, w, page, rect) in &self.controls {
            if page == Page::Widget {
                let [x, y, wid, h] = rect;
                move_control(w, x, y, wid, h, dpi);
            } else {
                size.place(w, rect);
            }
        }
    }
    pub(super) fn fonts(&self, f: &Fonts) {
        for &(id, w, _, _) in &self.controls {
            unsafe {
                set_font(
                    w,
                    if (ROW..=LAST).contains(&id) {
                        f.small
                    } else {
                        f.body
                    },
                );
            }
        }
    }
    pub(super) fn show(&self, page: Page) {
        for &(_, w, p, _) in &self.controls {
            show_control(w, p == page);
        }
    }
    pub fn open(&mut self, c: &Config) {
        set_check(self.get(COMPACT), c.compact);
        set_check(self.get(NUMERIC), c.numeric_tray);
        let opt = &c.smart;
        set_check(self.get(PROTECT), opt.protect);
        set_check(self.get(ADAPTIVE), opt.adaptive);
        set_text(self.get(APPS), &opt.apps.join(", "));
        set_text(self.get(EXCEPTIONS), &opt.exceptions.join(", "));
        for id in [NOTE, NIGHT_NOTE] {
            set_text(self.get(id), "쉼표로 구분 · 입력 후 자동 저장");
        }
        self.refresh_displays(c);
    }
    pub fn refresh_displays(&mut self, c: &Config) {
        let old = self.selected().map(str::to_owned);
        self.monitors = crate::night_color::displays();
        self.bounds = visual::bounds(&self.monitors);
        let combo = self.get(MONITOR);
        unsafe {
            SendMessageW(combo, CB_RESETCONTENT, None, None);
            for d in &self.monitors {
                let s = wide(&d.label);
                SendMessageW(combo, CB_ADDSTRING, None, Some(LPARAM(s.as_ptr() as isize)));
            }
            let index = self
                .monitors
                .iter()
                .position(|d| Some(d.id.as_str()) == old.as_deref())
                .unwrap_or(0);
            SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(index)), None);
        }
        self.select(c);
    }
    pub(super) fn selected(&self) -> Option<&str> {
        let i = unsafe { SendMessageW(self.get(MONITOR), CB_GETCURSEL, None, None).0 };
        self.monitors.get(i as usize).map(|d| d.id.as_str())
    }
    pub fn select(&self, c: &Config) {
        let k = self
            .selected()
            .and_then(|id| c.smart.offsets.get(id))
            .copied()
            .unwrap_or_default();
        unsafe {
            SendMessageW(
                self.get(SLIDE),
                windows::Win32::UI::Controls::TBM_SETPOS,
                Some(WPARAM(1)),
                Some(LPARAM((10 + k / 100) as isize)),
            );
            let _ = InvalidateRect(Some(self.get(MAP)), None, false);
            SendMessageW(
                self.get(OFFSET),
                CB_SETCURSEL,
                Some(WPARAM((10 + k / 100) as usize)),
                None,
            );
        }
    }
    pub fn offset(&self) -> Option<(String, i32)> {
        let i = unsafe { SendMessageW(self.get(OFFSET), CB_GETCURSEL, None, None).0 };
        Some((self.selected()?.into(), (i as i32 - 10) * 100))
    }
    pub fn read(&self, c: &mut Config, night: bool) {
        if night {
            c.smart.exceptions =
                crate::config::parse_excluded_apps_text(&get_text(self.get(EXCEPTIONS)));
            if let Some((id, k)) = self.offset() {
                if k == 0 {
                    c.smart.offsets.remove(&id);
                } else {
                    c.smart.offsets.insert(id, k);
                }
            }
        } else {
            c.smart.apps = crate::config::parse_excluded_apps_text(&get_text(self.get(APPS)));
            c.smart.protect = is_checked(self.get(PROTECT));
            c.smart.adaptive = is_checked(self.get(ADAPTIVE));
        }
    }
    pub fn add_apps(&self, night: bool, names: &str) {
        let edit = self.get(if night { EXCEPTIONS } else { APPS });
        let list =
            crate::config::parse_excluded_apps_text(&format!("{},{}", get_text(edit), names));
        set_text(edit, &list.join(", "));
        if !night {
            set_check(self.get(PROTECT), true);
        }
    }
    pub fn filter(&self) {
        let q = get_text(self.get(QUERY)).trim().to_lowercase();
        let mut count = 0;
        for (i, (name, _)) in MATCHES.iter().enumerate() {
            let keywords = [
                "정리 주기 캐시 게임 시작 다크 라이트 업데이트",
                "핫키 바로가기",
                "프로세스 누수 보호 예외",
                "복사 히스토리 붙여넣기 배터리 화면 꺼짐",
                "밝기 블루라이트 시간 자동",
                "디스플레이 미리보기 켈빈",
                "그래프 일별 주간",
            ];
            let hit = name.to_lowercase().contains(&q) || keywords[i].contains(&q);
            show_control(self.get(HIT + i), hit);
            if hit {
                count += 1;
            }
        }
        set_text(
            self.get(RESULT),
            if count == 0 {
                "일치하는 설정이 없습니다"
            } else {
                ""
            },
        );
    }
    pub fn slide(&self) {
        let i = unsafe {
            SendMessageW(
                self.get(SLIDE),
                windows::Win32::UI::WindowsAndMessaging::WM_USER, /* TBM_GETPOS */
                None,
                None,
            )
            .0
        };
        unsafe {
            SendMessageW(
                self.get(OFFSET),
                CB_SETCURSEL,
                Some(WPARAM(i as usize)),
                None,
            );
        }
    }
    pub fn next_monitor(&self) {
        if self.monitors.is_empty() {
            return;
        }
        unsafe {
            let map = self.get(MAP);
            let mut rc = RECT::default();
            let _ = GetClientRect(map, &mut rc);
            let mut pt = windows::Win32::Foundation::POINT::default();
            let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt);
            let _ = windows::Win32::Graphics::Gdi::ScreenToClient(map, &mut pt);
            let hit = visual::fit(&self.bounds, rc.right, rc.bottom)
                .iter()
                .position(|b| pt.x >= b.left && pt.x < b.right && pt.y >= b.top && pt.y < b.bottom);
            let w = self.get(MONITOR);
            let i = SendMessageW(w, CB_GETCURSEL, None, None).0;
            SendMessageW(
                w,
                CB_SETCURSEL,
                Some(WPARAM(
                    hit.unwrap_or((i + 1) as usize % self.monitors.len()),
                )),
                None,
            );
        }
    }
    pub fn note(&self, night: bool, text: &str) {
        set_text(self.get(if night { NIGHT_NOTE } else { NOTE }), text);
    }
    pub fn update(&mut self, d: &crate::smart::Dashboard) {
        self.rows.clone_from(&d.top);
        self.icons
            .retain(|pid, _| self.rows.iter().any(|r| r.pid == *pid));
        match combo_selected_value(self.get(SORT), &[0, 1, 2]) {
            Some(1) => self.rows.sort_by(|a, b| a.name.cmp(&b.name)),
            Some(2) => self.rows.sort_by_key(|r| r.pid),
            _ => {}
        }
        for i in 0..10 {
            let w = self.get(ROW + i);
            if let Some(r) = self.rows.get(i) {
                self.icons
                    .entry(r.pid)
                    .or_insert_with(|| visual::Icon::for_pid(r.pid));
                let label = format!("{} 보호 목록 추가", r.name);
                if get_text(w) != label {
                    set_text(w, &label);
                }
            }
            enable_window(w, i < self.rows.len());
            unsafe {
                let _ = InvalidateRect(Some(w), None, false);
            }
        }
        set_text(self.get(STATUS), &d.status);
        set_text(
            self.get(WARNING),
            if d.warning.is_empty() {
                "지속 증가 감시 중 · 약 10분 기준"
            } else {
                &d.warning
            },
        );
    }
    pub fn stats(&self, h: &CleanHistory) {
        let range = combo_selected_value(self.get(RANGE), &[1, 7, 30]).unwrap_or(7);
        let (bars, text) = visual::aggregate(h, range as usize, &crate::util::local_datetime());
        *self.bars.borrow_mut() = bars;
        set_text(self.get(SUMMARY), &text);
        set_text(
            self.get(CHART_NOTE),
            "30초 후 값은 측정된 건만 합산합니다. 빨강은 감소입니다.",
        );
        unsafe {
            let _ = InvalidateRect(Some(self.get(CHART)), None, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_POPUP,
    };
    #[test]
    fn hidden_native_pages_roundtrip() {
        let instance = current_hinstance();
        let owner = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("QA"),
                WS_POPUP,
                0,
                0,
                400,
                448,
                None,
                None,
                Some(instance),
                None,
            )
        }
        .unwrap();
        let mut panel = Advanced::new(owner, instance);
        assert!(panel.controls.iter().all(|c| !c.1.0.is_null()));
        let mut cfg = Config::default();
        panel.open(&cfg);
        assert_eq!(combo_selected_value(panel.get(RANGE), &[1, 7, 30]), Some(7));
        assert_eq!(combo_selected_value(panel.get(SORT), &[0, 1, 2]), Some(0));
        assert!(!get_text(panel.get(MONITOR)).is_empty());
        set_text(panel.get(QUERY), "단축키");
        panel.show(Page::Search);
        panel.filter();
        for i in 0..7 {
            let style = unsafe { GetWindowLongPtrW(panel.get(HIT + i), GWL_STYLE) } as u32;
            assert_eq!(style & WS_VISIBLE.0 != 0, i == 1);
        }
        panel.show(Page::Displays);
        unsafe {
            SendMessageW(
                panel.get(SLIDE),
                windows::Win32::UI::Controls::TBM_SETPOS,
                Some(WPARAM(1)),
                Some(LPARAM(13)),
            );
        }
        panel.slide();
        assert_eq!(panel.offset().unwrap().1, 300);
        panel.read(&mut cfg, true);
        assert_eq!(cfg.smart.offsets.values().next(), Some(&300));
        for dpi in [96, 120, 144, 192] {
            panel.layout(Grid::new(RECT::default(), dpi), dpi);
        }
        panel.show(Page::Smart);
        panel.add_apps(false, "Game.exe,game.exe");
        panel.read(&mut cfg, false);
        assert!(cfg.smart.protect);
        assert_eq!(cfg.smart.apps, ["game.exe"]);
        panel.show(Page::Displays);
        panel.add_apps(true, "photo.exe");
        panel.read(&mut cfg, true);
        assert_eq!(cfg.smart.exceptions, ["photo.exe"]);
        panel.show(Page::Stats);
        panel.stats(&CleanHistory::default());
        assert!(get_text(panel.get(SUMMARY)).contains("7일"));
        unsafe {
            DestroyWindow(owner).unwrap();
        }
    }
}
