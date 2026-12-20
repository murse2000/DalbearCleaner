//! Separate top-level clipboard history window: search, preview, pin, delete
//! and paste into the previously active window.

use super::*;
use crate::app::Shared;
use crate::clipboard_history::{self, ClipItem, ClipKind, ClipboardHistory};
use crate::log;
use crate::theme;
use crate::util::wide;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateSolidBrush, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
    DeleteDC, DeleteObject, DrawTextW, FillRect, HALFTONE, HBRUSH, HDC, HGDIOBJ, InvalidateRect,
    SRCCOPY, SelectObject, SetBkColor, SetBkMode, SetStretchBltMode, SetTextColor, StretchBlt,
    TRANSPARENT,
};
use windows::Win32::System::SystemServices::{SS_LEFT, SS_OWNERDRAW};
use windows::Win32::UI::Controls::{
    DRAWITEMSTRUCT, EM_SETCUEBANNER, EM_SETSEL, LIST_VIEW_ITEM_STATE_FLAGS, LVCF_FMT, LVCF_TEXT,
    LVCF_WIDTH, LVCFMT_LEFT, LVCOLUMNW, LVIF_TEXT, LVIS_FOCUSED, LVIS_SELECTED, LVITEMW,
    LVM_DELETEALLITEMS, LVM_ENSUREVISIBLE, LVM_GETNEXTITEM, LVM_INSERTCOLUMNW, LVM_INSERTITEMW,
    LVM_SETCOLUMNWIDTH, LVM_SETEXTENDEDLISTVIEWSTYLE, LVM_SETITEMSTATE, LVM_SETITEMTEXTW,
    LVN_ITEMCHANGED, LVNI_SELECTED, LVS_EX_FULLROWSELECT, LVS_NOSORTHEADER, LVS_REPORT,
    LVS_SHOWSELALWAYS, LVS_SINGLESEL, NM_DBLCLK, NMHDR, ODT_STATIC, WC_LISTVIEWW,
};
use windows::Win32::UI::HiDpi::AdjustWindowRectExForDpi;
use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::WindowsAndMessaging::{
    ACCEL, ACCEL_VIRT_FLAGS, CREATESTRUCTW, CreateAcceleratorTableW, CreateWindowExW,
    DefWindowProcW, DestroyAcceleratorTable, DestroyWindow, EN_CHANGE, FCONTROL, FVIRTKEY,
    GWLP_USERDATA, GetClientRect, GetForegroundWindow, GetSystemMetrics, GetWindowLongPtrW, HACCEL,
    IDYES, IsWindow, IsWindowVisible, MB_ICONERROR, MB_ICONQUESTION, MB_OK, MB_YESNO, MSG,
    MessageBoxW, PostMessageW, SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_SHOW, SWP_NOACTIVATE,
    SWP_NOZORDER, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TranslateAcceleratorW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_CREATE,
    WM_CTLCOLORBTN, WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC, WM_DESTROY,
    WM_DPICHANGED, WM_DRAWITEM, WM_ERASEBKGND, WM_NCCREATE, WM_NOTIFY, WS_BORDER, WS_CAPTION,
    WS_CHILD, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};
use windows::core::{PCWSTR, PWSTR, w};

fn confirm(hwnd: HWND, text: &str, title: &str) -> bool {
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

const LOGICAL_W: i32 = 400;
const LOGICAL_H: i32 = 448;

const ID_EDIT_SEARCH: usize = 801;
const ID_LIST: usize = 802;
const ID_BTN_PASTE: usize = 803;
const ID_BTN_COPY: usize = 804;
const ID_BTN_PIN: usize = 805;
const ID_BTN_DELETE: usize = 806;
const ID_BTN_CLEAR: usize = 807;
const ID_IMG_PREVIEW: usize = 808;

const CMD_PASTE: usize = 900;
const CMD_CLOSE: usize = 901;
const CMD_PASTE_FIRST: usize = 910;
const PASTE_SLOTS: usize = 9;
const MAX_VISIBLE_ROWS: usize = 500;

fn clipboard_window_style() -> WINDOW_STYLE {
    WINDOW_STYLE(WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0)
}

pub struct ClipboardWindow {
    shared: Option<Arc<Shared>>,
    main_hwnd: HWND,
    hwnd: HWND,
    dpi: u32,
    fonts: Fonts,
    bg_brush: HBRUSH,
    edt_search: HWND,
    list: HWND,
    lbl_status: HWND,
    lbl_preview: HWND,
    img_preview: HWND,
    preview_bitmap: Option<crate::clipboard_image::ImageBitmap>,
    preview_image_id: Option<u64>,
    preview_info: String,
    btn_paste: HWND,
    btn_copy: HWND,
    btn_pin: HWND,
    btn_delete: HWND,
    btn_clear: HWND,
    lbl_hint: HWND,
    haccel: HACCEL,
    visible_ids: Vec<u64>,
    previous_foreground: HWND,
    refreshing: bool,
}

impl Default for ClipboardWindow {
    fn default() -> Self {
        Self {
            shared: None,
            main_hwnd: HWND::default(),
            hwnd: HWND::default(),
            dpi: 96,
            fonts: Fonts::default(),
            bg_brush: HBRUSH::default(),
            edt_search: HWND::default(),
            list: HWND::default(),
            lbl_status: HWND::default(),
            lbl_preview: HWND::default(),
            img_preview: HWND::default(),
            preview_bitmap: None,
            preview_image_id: None,
            preview_info: String::new(),
            btn_paste: HWND::default(),
            btn_copy: HWND::default(),
            btn_pin: HWND::default(),
            btn_delete: HWND::default(),
            btn_clear: HWND::default(),
            lbl_hint: HWND::default(),
            haccel: HACCEL::default(),
            visible_ids: Vec::new(),
            previous_foreground: HWND::default(),
            refreshing: false,
        }
    }
}

impl Drop for ClipboardWindow {
    fn drop(&mut self) {
        if !self.haccel.0.is_null() {
            unsafe {
                let _ = DestroyAcceleratorTable(self.haccel);
            }
        }
        self.fonts.delete();
        if !self.bg_brush.0.is_null() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(self.bg_brush.0));
            }
        }
    }
}

impl ClipboardWindow {
    pub fn init(&mut self, shared: Arc<Shared>, main_hwnd: HWND) {
        self.shared = Some(shared);
        self.main_hwnd = main_hwnd;
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// Handle Enter / Esc / Ctrl+1..9 while the window is visible and active.
    pub fn translate_accelerator(&self, msg: &MSG) -> bool {
        if self.hwnd.0.is_null() || self.haccel.0.is_null() {
            return false;
        }
        unsafe {
            if !IsWindowVisible(self.hwnd).as_bool() {
                return false;
            }
            if GetForegroundWindow() != self.hwnd {
                return false;
            }
            TranslateAcceleratorW(self.hwnd, self.haccel, msg) != 0
        }
    }

    pub fn open(&mut self) {
        self.open_with_target(HWND::default());
    }

    /// Open the window. When focus is on the main window (tray menu or a
    /// button), `fallback_target` is the external window to paste back into.
    pub fn open_with_target(&mut self, fallback_target: HWND) {
        if self.shared.is_none() {
            return;
        }
        let foreground = unsafe { GetForegroundWindow() };
        if !foreground.0.is_null() && foreground != self.hwnd {
            self.previous_foreground = if foreground != self.main_hwnd {
                foreground
            } else {
                fallback_target
            };
        }
        if self.hwnd.0.is_null() {
            let hinst = current_hinstance();
            let ptr = self as *const Self as *const c_void;
            let created = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("DalbearClipboard"),
                    w!("DalbearCleaner 클립보드 기록"),
                    clipboard_window_style(),
                    0,
                    0,
                    LOGICAL_W,
                    LOGICAL_H,
                    Some(self.main_hwnd),
                    None,
                    Some(hinst),
                    Some(ptr),
                )
            };
            if let Err(err) = created {
                log::error(&format!("클립보드 기록 창 생성 실패: {err}"));
                return;
            }
        }
        self.refresh_list();
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOW);
            let _ = SetForegroundWindow(self.hwnd);
            let _ = SetFocus(Some(self.edt_search));
            SendMessageW(
                self.edt_search,
                EM_SETSEL,
                Some(WPARAM(0)),
                Some(LPARAM(-1)),
            );
        }
    }

    pub fn hide_window(&mut self) {
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }

    pub fn destroy(&mut self) {
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }

    pub fn set_theme(&mut self, dark: bool) {
        if self.hwnd.0.is_null() {
            return;
        }
        theme::replace_brush(&mut self.bg_brush);
        theme::apply_window_theme(self.hwnd, dark);
        theme::apply_listview_theme(self.list);
        unsafe {
            if !self.img_preview.0.is_null() {
                let _ = InvalidateRect(Some(self.img_preview), None, true);
            }
            let _ = InvalidateRect(Some(self.hwnd), None, true);
        }
    }

    pub fn refresh_if_visible(&mut self) {
        if self.hwnd.0.is_null() || !unsafe { IsWindowVisible(self.hwnd) }.as_bool() {
            return;
        }
        self.refresh_list();
    }

    fn on_create(&mut self) {
        self.dpi = get_dpi(self.hwnd);
        if self.fonts.title.0.is_null() {
            self.fonts = Fonts::create(self.dpi);
        } else {
            let old = std::mem::replace(&mut self.fonts, Fonts::create(self.dpi));
            old.delete();
        }
        if self.bg_brush.0.is_null() {
            self.bg_brush = unsafe { CreateSolidBrush(theme::bg()) };
        }
        let hinst = current_hinstance();
        let parent = self.hwnd;

        self.edt_search = make_edit(parent, "", ID_EDIT_SEARCH, hinst);
        let cue = wide("검색 (초성 가능)");
        unsafe {
            SendMessageW(
                self.edt_search,
                EM_SETCUEBANNER,
                Some(WPARAM(1)),
                Some(LPARAM(cue.as_ptr() as isize)),
            );
        }
        self.list = create_clipboard_list(parent, hinst, self.dpi);
        self.lbl_status = make_label(parent, "", SS_LEFT, hinst);
        self.lbl_preview = make_label(parent, "", SS_LEFT, hinst);
        self.img_preview = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                PCWSTR::null(),
                WS_CHILD | WINDOW_STYLE(SS_OWNERDRAW.0),
                0,
                0,
                0,
                0,
                Some(parent),
                Some(HMENU(ID_IMG_PREVIEW as *mut c_void)),
                Some(hinst),
                None,
            )
        }
        .unwrap_or_default();
        self.btn_paste = make_button(parent, "붙여넣기", ID_BTN_PASTE, hinst, false);
        self.btn_copy = make_button(parent, "복사", ID_BTN_COPY, hinst, false);
        self.btn_pin = make_button(parent, "고정", ID_BTN_PIN, hinst, false);
        self.btn_delete = make_button(parent, "삭제", ID_BTN_DELETE, hinst, false);
        self.btn_clear = make_button(parent, "전체 삭제", ID_BTN_CLEAR, hinst, false);
        self.lbl_hint = make_label(
            parent,
            "Enter 붙여넣기 · Ctrl+1~9 빠른 붙여넣기 · Esc 닫기",
            SS_LEFT,
            hinst,
        );
        self.apply_fonts();
        self.create_accelerators();
        self.layout();
        self.resize_and_center();
        theme::apply_listview_theme(self.list);
        theme::apply_window_theme(self.hwnd, theme::is_dark());
    }

    fn apply_fonts(&self) {
        unsafe {
            set_font(self.edt_search, self.fonts.body);
            set_font(self.list, self.fonts.body);
            set_font(self.lbl_status, self.fonts.small);
            set_font(self.lbl_preview, self.fonts.body);
            set_font(self.img_preview, self.fonts.body);
            set_font(self.btn_paste, self.fonts.body);
            set_font(self.btn_copy, self.fonts.body);
            set_font(self.btn_pin, self.fonts.body);
            set_font(self.btn_delete, self.fonts.body);
            set_font(self.btn_clear, self.fonts.body);
            set_font(self.lbl_hint, self.fonts.small);
        }
    }

    fn create_accelerators(&mut self) {
        let mut accels = vec![
            ACCEL {
                fVirt: FVIRTKEY,
                key: VK_RETURN.0,
                cmd: CMD_PASTE as u16,
            },
            ACCEL {
                fVirt: FVIRTKEY,
                key: VK_ESCAPE.0,
                cmd: CMD_CLOSE as u16,
            },
        ];
        for i in 0..PASTE_SLOTS {
            accels.push(ACCEL {
                fVirt: ACCEL_VIRT_FLAGS(FVIRTKEY.0 | FCONTROL.0),
                key: (b'1' + i as u8) as u16,
                cmd: (CMD_PASTE_FIRST + i) as u16,
            });
        }
        self.haccel = unsafe { CreateAcceleratorTableW(&accels) }.unwrap_or_default();
    }

    fn resize_and_center(&self) {
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: scale_logical(LOGICAL_W, self.dpi),
            bottom: scale_logical(LOGICAL_H, self.dpi),
        };
        unsafe {
            let _ = AdjustWindowRectExForDpi(
                &mut rc,
                clipboard_window_style(),
                false,
                WINDOW_EX_STYLE(0),
                self.dpi,
            );
            let width = rc.right - rc.left;
            let height = rc.bottom - rc.top;
            let screen_w = GetSystemMetrics(SM_CXSCREEN);
            let screen_h = GetSystemMetrics(SM_CYSCREEN);
            let x = ((screen_w - width) / 2).max(0);
            let y = ((screen_h - height) / 2).max(0);
            let _ = SetWindowPos(
                self.hwnd,
                None,
                x,
                y,
                width,
                height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    fn on_dpi(&mut self, dpi: u32) {
        let dpi = if dpi < 48 { 96 } else { dpi };
        if self.dpi == dpi {
            return;
        }
        let old = std::mem::replace(&mut self.fonts, Fonts::create(dpi));
        self.dpi = dpi;
        self.apply_fonts();
        old.delete();
        self.layout();
    }

    fn on_destroy(&mut self) {
        if !self.haccel.0.is_null() {
            unsafe {
                let _ = DestroyAcceleratorTable(self.haccel);
            }
            self.haccel = HACCEL::default();
        }
        self.preview_bitmap = None;
        self.preview_image_id = None;
        self.preview_info.clear();
        self.hwnd = HWND::default();
        self.visible_ids.clear();
        self.refreshing = false;
    }

    fn layout(&self) {
        place_rect(self.edt_search, 12, 12, 376, 24, self.dpi);
        place_rect(self.lbl_status, 12, 40, 376, 14, self.dpi);
        place_rect(self.list, 12, 58, 376, 268, self.dpi);
        place_rect(self.lbl_preview, 12, 332, 376, 46, self.dpi);
        place_rect(self.img_preview, 12, 332, 376, 46, self.dpi);
        place_rect(self.btn_paste, 12, 386, 100, 26, self.dpi);
        place_rect(self.btn_copy, 116, 386, 76, 26, self.dpi);
        place_rect(self.btn_pin, 196, 386, 64, 26, self.dpi);
        place_rect(self.btn_delete, 264, 386, 56, 26, self.dpi);
        place_rect(self.btn_clear, 324, 386, 64, 26, self.dpi);
        place_rect(self.lbl_hint, 12, 420, 376, 14, self.dpi);
        if !self.list.0.is_null() {
            for (index, width) in clipboard_column_widths(self.dpi).into_iter().enumerate() {
                unsafe {
                    SendMessageW(
                        self.list,
                        LVM_SETCOLUMNWIDTH,
                        Some(WPARAM(index)),
                        Some(LPARAM(width as isize)),
                    );
                }
            }
        }
    }

    fn selected_index(&self) -> Option<usize> {
        if self.list.0.is_null() {
            return None;
        }
        let index = unsafe {
            SendMessageW(
                self.list,
                LVM_GETNEXTITEM,
                Some(WPARAM(usize::MAX)),
                Some(LPARAM(LVNI_SELECTED as isize)),
            )
            .0
        };
        usize::try_from(index).ok()
    }

    fn selected_id(&self) -> Option<u64> {
        let index = self.selected_index()?;
        self.visible_ids.get(index).copied()
    }

    fn select_row(&mut self, index: usize) {
        if self.list.0.is_null() || index >= self.visible_ids.len() {
            return;
        }
        let flags = LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED.0 | LVIS_FOCUSED.0);
        let item = LVITEMW {
            stateMask: flags,
            state: flags,
            iItem: index as i32,
            ..Default::default()
        };
        unsafe {
            SendMessageW(
                self.list,
                LVM_SETITEMSTATE,
                Some(WPARAM(index)),
                Some(LPARAM(&item as *const LVITEMW as isize)),
            );
            SendMessageW(
                self.list,
                LVM_ENSUREVISIBLE,
                Some(WPARAM(index)),
                Some(LPARAM(0)),
            );
        }
        self.update_preview();
    }

    fn refresh_list(&mut self) {
        if self.list.0.is_null() {
            return;
        }
        let Some(shared) = self.shared.clone() else {
            return;
        };
        self.refreshing = true;
        let query = get_text(self.edt_search);
        let previous_selection = self.selected_id();
        let now = crate::util::unix_now();
        let (rows, ids, total, matched, paused) = {
            let guard = shared
                .clipboard_history
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let mut ids = guard.filtered_ids(&query);
            let total = guard.items.len();
            let matched = ids.len();
            ids.truncate(MAX_VISIBLE_ROWS);
            let rows: Vec<[String; 3]> = ids
                .iter()
                .filter_map(|id| guard.item(*id))
                .map(|item| {
                    [
                        item.kind.label().to_string(),
                        clipboard_history::preview(item),
                        clipboard_history::display_time(item, now),
                    ]
                })
                .collect();
            (rows, ids, total, matched, shared.is_clipboard_paused())
        };

        unsafe {
            SendMessageW(self.list, LVM_DELETEALLITEMS, None, None);
        }
        for (row, cells) in rows.iter().enumerate() {
            let mut first = wide(&cells[0]);
            let item = LVITEMW {
                mask: LVIF_TEXT,
                iItem: row as i32,
                iSubItem: 0,
                pszText: PWSTR(first.as_mut_ptr()),
                cchTextMax: first.len() as i32,
                ..Default::default()
            };
            unsafe {
                SendMessageW(
                    self.list,
                    LVM_INSERTITEMW,
                    None,
                    Some(LPARAM(&item as *const LVITEMW as isize)),
                );
            }
            for (sub, cell) in cells.iter().enumerate().skip(1) {
                let mut text = wide(cell);
                let sub_item = LVITEMW {
                    iItem: row as i32,
                    iSubItem: sub as i32,
                    pszText: PWSTR(text.as_mut_ptr()),
                    cchTextMax: text.len() as i32,
                    ..Default::default()
                };
                unsafe {
                    SendMessageW(
                        self.list,
                        LVM_SETITEMTEXTW,
                        Some(WPARAM(row)),
                        Some(LPARAM(&sub_item as *const LVITEMW as isize)),
                    );
                }
            }
        }
        self.visible_ids = ids;

        let status = if query.trim().is_empty() {
            format!("총 {}개", crate::util::format_int(total as u64))
        } else if matched > rows.len() {
            format!(
                "{}개 중 {}개 · 상위 {}개 표시",
                crate::util::format_int(total as u64),
                crate::util::format_int(matched as u64),
                MAX_VISIBLE_ROWS
            )
        } else {
            format!(
                "{}개 중 {}개",
                crate::util::format_int(total as u64),
                crate::util::format_int(matched as u64)
            )
        };
        let status = if paused {
            format!("{status} · 일시 정지됨")
        } else {
            status
        };
        set_text(self.lbl_status, &status);

        let selection = previous_selection
            .and_then(|id| self.visible_ids.iter().position(|&x| x == id))
            .or_else(|| (!self.visible_ids.is_empty()).then_some(0));
        match selection {
            Some(index) => self.select_row(index),
            None => {
                if total == 0 {
                    set_text(
                        self.lbl_preview,
                        "기록이 없습니다. 텍스트·파일·이미지를 복사하면 자동으로 기록됩니다.",
                    );
                } else {
                    set_text(self.lbl_preview, "검색 결과가 없습니다.");
                }
                show_control(self.img_preview, false);
                show_control(self.lbl_preview, true);
                set_text(self.btn_pin, "고정");
            }
        }
        self.refreshing = false;
    }

    fn update_preview(&mut self) {
        let item = self.selected_item();
        match item {
            Some(item) if item.kind == ClipKind::Image => {
                self.prepare_image_preview(&item);
                set_text(self.lbl_preview, "");
                show_control(self.lbl_preview, false);
                show_control(self.img_preview, true);
                unsafe {
                    let _ = InvalidateRect(Some(self.img_preview), None, true);
                }
                set_text(
                    self.btn_pin,
                    if item.pinned {
                        "고정 해제"
                    } else {
                        "고정"
                    },
                );
            }
            Some(item) => {
                show_control(self.img_preview, false);
                show_control(self.lbl_preview, true);
                set_text(self.lbl_preview, &clipboard_history::detail_text(&item));
                set_text(
                    self.btn_pin,
                    if item.pinned {
                        "고정 해제"
                    } else {
                        "고정"
                    },
                );
            }
            None => {
                show_control(self.img_preview, false);
                show_control(self.lbl_preview, true);
                set_text(self.lbl_preview, "");
                set_text(self.btn_pin, "고정");
            }
        }
    }

    fn prepare_image_preview(&mut self, item: &ClipItem) {
        if self.preview_image_id == Some(item.id) {
            return;
        }
        self.preview_bitmap = None;
        self.preview_image_id = Some(item.id);
        let Some(image) = item.image.as_ref() else {
            self.preview_info = "이미지 데이터가 없습니다".to_string();
            return;
        };
        match crate::clipboard_image::preview_bitmap_from_base64(&image.png_base64) {
            Ok(bitmap) => {
                self.preview_info = format!(
                    "이미지 {}×{} · {}",
                    bitmap.width,
                    bitmap.height,
                    crate::clipboard_image::format_image_size(image.bytes)
                );
                self.preview_bitmap = Some(bitmap);
            }
            Err(err) => {
                log::warn(&format!("클립보드 이미지 미리보기 실패: {err}"));
                self.preview_info = "이미지를 표시하지 못했습니다".to_string();
            }
        }
    }

    fn on_draw_item(&mut self, lparam: LPARAM) -> bool {
        let dis = unsafe { &*(lparam.0 as *const DRAWITEMSTRUCT) };
        if dis.CtlType != ODT_STATIC || dis.CtlID as usize != ID_IMG_PREVIEW {
            return false;
        }
        unsafe {
            let hdc = dis.hDC;
            FillRect(hdc, &dis.rcItem, self.bg_brush);
            let mut text_left = dis.rcItem.left + 4;
            if let Some(bitmap) = &self.preview_bitmap
                && bitmap.width > 0
                && bitmap.height > 0
            {
                let max_w = 84;
                let max_h = (dis.rcItem.bottom - dis.rcItem.top - 4).max(1);
                let scale_w = (bitmap.width as i32 * max_h / bitmap.height as i32).clamp(1, max_w);
                let scale_h =
                    (bitmap.height as i32 * scale_w / bitmap.width as i32).clamp(1, max_h);
                let dst_x = dis.rcItem.left + 2;
                let dst_y = dis.rcItem.top + ((dis.rcItem.bottom - dis.rcItem.top) - scale_h) / 2;
                let mem = CreateCompatibleDC(Some(hdc));
                if !mem.0.is_null() {
                    let old = SelectObject(mem, HGDIOBJ(bitmap.hbitmap.0));
                    let _ = SetStretchBltMode(hdc, HALFTONE);
                    let _ = StretchBlt(
                        hdc,
                        dst_x,
                        dst_y,
                        scale_w,
                        scale_h,
                        Some(mem),
                        0,
                        0,
                        bitmap.width as i32,
                        bitmap.height as i32,
                        SRCCOPY,
                    );
                    SelectObject(mem, old);
                    let _ = DeleteDC(mem);
                }
                text_left = dst_x + scale_w + 8;
            }
            if !self.preview_info.is_empty() {
                let mut text: Vec<u16> = self.preview_info.encode_utf16().collect();
                let mut rc = RECT {
                    left: text_left,
                    top: dis.rcItem.top,
                    right: dis.rcItem.right - 4,
                    bottom: dis.rcItem.bottom,
                };
                let old_font = SelectObject(hdc, HGDIOBJ(self.fonts.body.0));
                SetBkMode(hdc, TRANSPARENT);
                SetTextColor(hdc, theme::text());
                DrawTextW(
                    hdc,
                    &mut text,
                    &mut rc,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
                SelectObject(hdc, old_font);
            }
        }
        true
    }

    fn selected_item(&self) -> Option<ClipItem> {
        let shared = self.shared.as_ref()?;
        let id = self.selected_id()?;
        shared
            .clipboard_history
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .item(id)
            .cloned()
    }

    fn write_item_to_clipboard(&mut self, item: &ClipItem) -> bool {
        let written = if item.kind == ClipKind::Image {
            match item.image.as_ref() {
                Some(image) => crate::clipboard_image::write_image_to_clipboard(self.hwnd, image),
                None => Err("이미지 데이터가 없습니다".to_string()),
            }
        } else {
            crate::clipboard::write_item(self.hwnd, item.kind, &item.text, &item.files)
        };
        match written {
            Ok(seq) => {
                if let Some(shared) = &self.shared {
                    shared.clipboard_ignore_seq.store(seq, Ordering::SeqCst);
                }
                true
            }
            Err(err) => {
                log::error(&format!("클립보드 복사 실패: {err}"));
                self.show_error("클립보드 복사 실패", &err);
                false
            }
        }
    }

    fn paste_selected(&mut self) {
        let Some(item) = self.selected_item() else {
            return;
        };
        self.paste_item(item);
    }

    fn paste_at(&mut self, slot: usize) {
        let Some(id) = self.visible_ids.get(slot).copied() else {
            return;
        };
        let Some(shared) = self.shared.clone() else {
            return;
        };
        let item = shared
            .clipboard_history
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .item(id)
            .cloned();
        if let Some(item) = item {
            self.paste_item(item);
        }
    }

    fn paste_item(&mut self, item: ClipItem) {
        if !self.write_item_to_clipboard(&item) {
            return;
        }
        self.hide_window();
        let Some(shared) = &self.shared else {
            return;
        };
        let target = self.previous_foreground;
        if !target.0.is_null() && unsafe { IsWindow(Some(target)) }.as_bool() {
            if let Err(err) = crate::clipboard::focus_and_paste(target) {
                log::warn(&format!("자동 붙여넣기 실패: {err}"));
            }
            if let Some(main) = shared.hwnd() {
                unsafe {
                    let _ = PostMessageW(
                        Some(main),
                        crate::app::WM_APP_CLIPBOARD_SYNC,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        }
    }

    fn copy_selected(&mut self) {
        let Some(item) = self.selected_item() else {
            return;
        };
        if self.write_item_to_clipboard(&item) {
            set_text(
                self.lbl_status,
                &format!(
                    "클립보드에 복사됨 · {} · {}",
                    item.kind.label(),
                    clipboard_history::preview(&item)
                ),
            );
        }
    }

    fn save_and_notify(&mut self, shared: &Shared, snapshot: &ClipboardHistory) {
        shared.schedule_clipboard_save(snapshot.clone());
        if let Some(main) = shared.hwnd() {
            unsafe {
                let _ = PostMessageW(
                    Some(main),
                    crate::app::WM_APP_CLIPBOARD_SYNC,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }

    fn toggle_pin_selected(&mut self) {
        let Some(shared) = self.shared.clone() else {
            return;
        };
        let Some(id) = self.selected_id() else {
            return;
        };
        let snapshot = {
            let mut guard = shared
                .clipboard_history
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if guard.toggle_pin(id).is_none() {
                return;
            }
            guard.clone()
        };
        self.save_and_notify(&shared, &snapshot);
        self.refresh_list();
    }

    fn delete_selected(&mut self) {
        let Some(shared) = self.shared.clone() else {
            return;
        };
        let Some(id) = self.selected_id() else {
            return;
        };
        let snapshot = {
            let mut guard = shared
                .clipboard_history
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if !guard.remove(id) {
                return;
            }
            guard.clone()
        };
        self.save_and_notify(&shared, &snapshot);
        self.refresh_list();
    }

    fn clear_all(&mut self) {
        let Some(shared) = self.shared.clone() else {
            return;
        };
        if !confirm(
            self.hwnd,
            "클립보드 기록을 모두 지우시겠습니까?",
            "전체 삭제",
        ) {
            return;
        }
        let snapshot = {
            let mut guard = shared
                .clipboard_history
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            guard.clear();
            guard.clone()
        };
        self.save_and_notify(&shared, &snapshot);
        self.refresh_list();
    }

    fn on_command(&mut self, wparam: WPARAM) {
        let id = wparam.0 & 0xFFFF;
        let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
        if (CMD_PASTE_FIRST..CMD_PASTE_FIRST + PASTE_SLOTS).contains(&id) {
            self.paste_at(id - CMD_PASTE_FIRST);
            return;
        }
        match id {
            CMD_PASTE | ID_BTN_PASTE => self.paste_selected(),
            CMD_CLOSE => self.hide_window(),
            ID_BTN_COPY => self.copy_selected(),
            ID_BTN_PIN => self.toggle_pin_selected(),
            ID_BTN_DELETE => self.delete_selected(),
            ID_BTN_CLEAR => self.clear_all(),
            ID_EDIT_SEARCH if code == EN_CHANGE => self.refresh_list(),
            _ => {}
        }
    }

    fn on_notify(&mut self, lparam: LPARAM) {
        if lparam.0 == 0 {
            return;
        }
        let header = unsafe { &*(lparam.0 as *const NMHDR) };
        if header.idFrom != ID_LIST || self.refreshing {
            return;
        }
        match header.code {
            NM_DBLCLK => self.paste_selected(),
            LVN_ITEMCHANGED => self.update_preview(),
            _ => {}
        }
    }

    fn show_error(&self, title: &str, text: &str) {
        let title_w = wide(title);
        let text_w = wide(text);
        unsafe {
            MessageBoxW(
                Some(self.hwnd),
                PCWSTR(text_w.as_ptr()),
                PCWSTR(title_w.as_ptr()),
                MB_OK | MB_ICONERROR,
            );
        }
    }
}

fn clipboard_column_widths(dpi: u32) -> [i32; 3] {
    [56, 236, 84].map(|w| scale_logical(w, dpi))
}

fn create_clipboard_list(parent: HWND, hinst: HINSTANCE, dpi: u32) -> HWND {
    let style = WS_CHILD
        | WS_VISIBLE
        | WS_BORDER
        | WS_TABSTOP
        | WINDOW_STYLE(LVS_REPORT | LVS_SINGLESEL | LVS_NOSORTHEADER | LVS_SHOWSELALWAYS);
    let list = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            WC_LISTVIEWW,
            PCWSTR::null(),
            style,
            0,
            0,
            0,
            0,
            Some(parent),
            Some(HMENU(ID_LIST as *mut c_void)),
            Some(hinst),
            None,
        )
        .unwrap_or_default()
    };
    unsafe {
        SendMessageW(
            list,
            LVM_SETEXTENDEDLISTVIEWSTYLE,
            Some(WPARAM(LVS_EX_FULLROWSELECT as usize)),
            Some(LPARAM(LVS_EX_FULLROWSELECT as isize)),
        );
        let titles = ["종류", "내용", "시각"];
        let widths = clipboard_column_widths(dpi);
        for (index, title) in titles.iter().enumerate() {
            let mut title_w = wide(title);
            let column = LVCOLUMNW {
                mask: LVCF_FMT | LVCF_TEXT | LVCF_WIDTH,
                fmt: LVCFMT_LEFT,
                cx: widths[index],
                pszText: PWSTR(title_w.as_mut_ptr()),
                cchTextMax: title_w.len() as i32,
                ..Default::default()
            };
            SendMessageW(
                list,
                LVM_INSERTCOLUMNW,
                Some(WPARAM(index)),
                Some(LPARAM(&column as *const LVCOLUMNW as isize)),
            );
        }
    }
    list
}

pub(super) unsafe extern "system" fn clipboard_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        if msg == WM_NCCREATE {
            let cs = lparam.0 as *const CREATESTRUCTW;
            if !cs.is_null() {
                let ptr = (*cs).lpCreateParams as *mut ClipboardWindow;
                if !ptr.is_null() {
                    let cw = &mut *ptr;
                    cw.hwnd = hwnd;
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
                }
            }
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ClipboardWindow;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let cw = &mut *ptr;
        match msg {
            WM_CREATE => {
                cw.on_create();
                LRESULT(0)
            }
            WM_CLOSE => {
                cw.hide_window();
                LRESULT(0)
            }
            WM_DESTROY => {
                cw.on_destroy();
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
                cw.on_dpi(dpi);
                LRESULT(0)
            }
            WM_ERASEBKGND => {
                let hdc = HDC(wparam.0 as *mut c_void);
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                FillRect(hdc, &rc, cw.bg_brush);
                LRESULT(1)
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
                let hdc = HDC(wparam.0 as *mut c_void);
                SetBkMode(hdc, TRANSPARENT);
                SetBkColor(hdc, theme::bg());
                SetTextColor(hdc, theme::text());
                LRESULT(cw.bg_brush.0 as isize)
            }
            WM_COMMAND => {
                cw.on_command(wparam);
                LRESULT(0)
            }
            WM_DRAWITEM => {
                cw.on_draw_item(lparam);
                LRESULT(1)
            }
            WM_NOTIFY => {
                cw.on_notify(lparam);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_widths_fit_client_and_scale_with_dpi() {
        let w96 = clipboard_column_widths(96);
        assert_eq!(w96, [56, 236, 84]);
        assert_eq!(w96.iter().sum::<i32>(), 376);
        let w144 = clipboard_column_widths(144);
        assert_eq!(w144, [84, 354, 126]);
        assert_eq!(w144.iter().sum::<i32>(), 564);
    }
}
