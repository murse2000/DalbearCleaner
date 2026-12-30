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
pub const SAVE: usize = 915;
pub const PREVIEW: usize = 916;
pub const MONITOR: usize = 917;
pub const PRESETS: usize = 918;
pub const SAVE_NIGHT: usize = 919;
const OFFSET: usize = 920;
const APPS: usize = 921;
const EXCEPTIONS: usize = 922;
const PROTECT: usize = 923;
const ADAPTIVE: usize = 924;
const TOP: usize = 925;
const STATUS: usize = 926;
const WARNING: usize = 927;
const SUMMARY: usize = 928;
const NOTE: usize = 929;
const NIGHT_NOTE: usize = 930;

#[derive(Default)]
pub struct Advanced {
    controls: Vec<(usize, HWND, Page, [i32; 4])>,
    monitors: Vec<crate::night_color::Display>,
}
impl Advanced {
    pub(super) fn new(p: HWND, h: HINSTANCE) -> Self {
        use Page::*;
        let mut a = Self::default();
        let mut add = |id, w, page, rect| a.controls.push((id, w, page, rect));
        let button = |label, id| make_button(p, label, id, h, false);
        let label = |text| make_label(p, text, SS_LEFT, h);
        add(
            SMART,
            button("스마트 관리", SMART),
            Home,
            [242, 306, 138, 34],
        );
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
            label("워킹 셋 상위 10개 프로세스"),
            Smart,
            [18, 36, 360, 20],
        );
        add(TOP, label("측정 중"), Smart, [18, 59, 364, 176]);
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
            label("앱 이름은 쉼표로 구분"),
            Smart,
            [18, 406, 244, 22],
        );
        add(SAVE, button("저장", SAVE), Smart, [270, 400, 112, 30]);
        add(
            0,
            label("모니터별 야간 색온도"),
            Displays,
            [18, 42, 360, 22],
        );
        add(
            MONITOR,
            make_combo(p, MONITOR, &[], h),
            Displays,
            [18, 72, 364, 180],
        );
        add(0, label("일정 온도 보정 (K)"), Displays, [18, 116, 150, 22]);
        let values = (-10..=10)
            .map(|i| format!("{:+} K", i * 100))
            .collect::<Vec<_>>();
        add(
            OFFSET,
            make_combo(p, OFFSET, &values, h),
            Displays,
            [185, 112, 190, 200],
        );
        add(
            0,
            label(
                "음수는 더 따뜻하게, 양수는 더 차갑게 조정합니다.\r\n저장하면 선택한 화면의 야간 일정에 적용됩니다.",
            ),
            Displays,
            [18, 151, 364, 50],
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
            label("앱 이름은 쉼표로 구분"),
            Displays,
            [18, 390, 245, 46],
        );
        add(
            SAVE_NIGHT,
            button("저장", SAVE_NIGHT),
            Displays,
            [270, 390, 112, 30],
        );
        add(
            0,
            label("정리 통계   /   최근 50건 기준"),
            Stats,
            [18, 43, 364, 22],
        );
        add(SUMMARY, label(""), Stats, [18, 78, 364, 350]);
        a
    }
    fn get(&self, id: usize) -> HWND {
        self.controls.iter().find(|c| c.0 == id).unwrap().1
    }
    pub(super) fn layout(&self, dpi: u32) {
        for &(_, w, _, [x, y, width, height]) in &self.controls {
            move_control(w, x, y, width, height, dpi);
        }
    }
    pub(super) fn fonts(&self, f: &Fonts) {
        for &(id, w, _, _) in &self.controls {
            unsafe {
                set_font(w, if id == TOP { f.small } else { f.body });
            }
        }
    }
    pub(super) fn show(&self, page: Page) {
        for &(_, w, p, _) in &self.controls {
            show_control(w, p == page);
        }
    }
    pub fn open(&mut self, c: &Config) {
        let opt = &c.smart;
        set_check(self.get(PROTECT), opt.protect);
        set_check(self.get(ADAPTIVE), opt.adaptive);
        set_text(self.get(APPS), &opt.apps.join(", "));
        set_text(self.get(EXCEPTIONS), &opt.exceptions.join(", "));
        for id in [NOTE, NIGHT_NOTE] {
            set_text(self.get(id), "앱 이름은 쉼표로 구분");
        }
        self.monitors = crate::night_color::displays();
        let combo = self.get(MONITOR);
        unsafe {
            SendMessageW(combo, CB_RESETCONTENT, None, None);
            for d in &self.monitors {
                let s = wide(&d.label);
                SendMessageW(combo, CB_ADDSTRING, None, Some(LPARAM(s.as_ptr() as isize)));
            }
            SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(0)), None);
        }
        self.select(c);
    }
    fn selected(&self) -> Option<&str> {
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
                c.smart.offsets.insert(id, k);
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
    pub fn note(&self, night: bool, text: &str) {
        set_text(self.get(if night { NIGHT_NOTE } else { NOTE }), text);
    }
    pub fn update(&self, d: &crate::smart::Dashboard) {
        set_text(self.get(TOP), &d.top);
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
        set_text(
            self.get(SUMMARY),
            &history::statistics(h, &crate::util::local_datetime()),
        );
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
        for dpi in [96, 120, 144, 192] {
            panel.layout(dpi);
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
