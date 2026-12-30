//! Theme state, system dark-mode detection and Win32 dark theme helpers.

use crate::config::ThemeMode;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::Foundation::{COLORREF, ERROR_SUCCESS, HWND, LPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    RDW_ALLCHILDREN, RDW_ERASE, RDW_FRAME, RDW_INVALIDATE, RDW_UPDATENOW, RedrawWindow,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::Controls::SetWindowTheme;
use windows::Win32::UI::WindowsAndMessaging::{EnumChildWindows, SendMessageW};
use windows::core::{BOOL, PCSTR, PCWSTR, w};

static DARK: AtomicBool = AtomicBool::new(false);

const LVM_SETBKCOLOR: u32 = 0x1001;
const LVM_SETTEXTCOLOR: u32 = 0x1024;
const LVM_SETTEXTBKCOLOR: u32 = 0x1026;

pub const fn rgb(r: u32, g: u32, b: u32) -> COLORREF {
    COLORREF(r | (g << 8) | (b << 16))
}

pub fn is_dark() -> bool {
    DARK.load(Ordering::Relaxed)
}

pub fn set_dark(dark: bool) {
    DARK.store(dark, Ordering::Relaxed);
}

pub fn resolve(mode: ThemeMode) -> bool {
    match mode {
        ThemeMode::System => system_prefers_dark(),
        ThemeMode::Light => false,
        ThemeMode::Dark => true,
    }
}

/// True when Windows app mode is dark (`AppsUseLightTheme` == 0).
pub fn system_prefers_dark() -> bool {
    let mut value: u32 = 1;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut c_void),
            Some(&mut size),
        )
    };
    status == ERROR_SUCCESS && value == 0
}

pub fn bg() -> COLORREF {
    if is_dark() {
        rgb(15, 21, 34)
    } else {
        rgb(242, 245, 250)
    }
}

pub fn text() -> COLORREF {
    if is_dark() {
        rgb(240, 240, 240)
    } else {
        rgb(32, 43, 60)
    }
}

pub fn muted() -> COLORREF {
    if is_dark() {
        rgb(166, 182, 204)
    } else {
        rgb(85, 103, 128)
    }
}

pub fn accent() -> COLORREF {
    if is_dark() {
        rgb(145, 174, 255)
    } else {
        rgb(54, 83, 201)
    }
}

pub fn accent_soft() -> COLORREF {
    if is_dark() {
        rgb(39, 56, 92)
    } else {
        rgb(223, 231, 253)
    }
}

pub fn pressed() -> COLORREF {
    if is_dark() {
        rgb(45, 55, 66)
    } else {
        rgb(238, 242, 247)
    }
}

pub fn track() -> COLORREF {
    if is_dark() {
        rgb(50, 65, 90)
    } else {
        rgb(220, 227, 238)
    }
}

pub fn orange() -> COLORREF {
    rgb(242, 153, 74)
}

pub fn red() -> COLORREF {
    if is_dark() {
        rgb(255, 107, 107)
    } else {
        rgb(235, 87, 87)
    }
}

pub fn list_bg() -> COLORREF {
    if is_dark() {
        rgb(27, 36, 54)
    } else {
        rgb(255, 255, 255)
    }
}

pub fn list_text() -> COLORREF {
    text()
}

/// Apply ListView background/text colors (dark theme aware).
pub fn apply_listview_theme(list: HWND) {
    if list.0.is_null() {
        return;
    }
    unsafe {
        SendMessageW(
            list,
            LVM_SETBKCOLOR,
            None,
            Some(LPARAM(list_bg().0 as isize)),
        );
        SendMessageW(
            list,
            LVM_SETTEXTCOLOR,
            None,
            Some(LPARAM(list_text().0 as isize)),
        );
        SendMessageW(
            list,
            LVM_SETTEXTBKCOLOR,
            None,
            Some(LPARAM(list_bg().0 as isize)),
        );
    }
}

fn uxtheme_ordinal(ordinal: u32) -> Option<unsafe extern "system" fn() -> isize> {
    unsafe {
        let module = LoadLibraryW(w!("uxtheme.dll")).ok()?;
        GetProcAddress(module, PCSTR(ordinal as usize as *const u8))
    }
}

/// Best-effort process-wide dark mode opt-in using the well-known uxtheme
/// ordinals used by classic Win32 common controls (no-op if unavailable).
pub fn apply_process_mode(dark: bool) {
    unsafe {
        if let Some(addr) = uxtheme_ordinal(135) {
            let set_mode: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(addr);
            // PreferredAppMode: 2 = ForceDark, 3 = ForceLight.
            let _ = set_mode(if dark { 2 } else { 3 });
        }
        if let Some(addr) = uxtheme_ordinal(136) {
            let flush: unsafe extern "system" fn() = std::mem::transmute(addr);
            flush();
        }
    }
}

fn allow_dark_window(hwnd: HWND, dark: bool) {
    unsafe {
        if let Some(addr) = uxtheme_ordinal(133) {
            let allow: unsafe extern "system" fn(HWND, BOOL) = std::mem::transmute(addr);
            allow(hwnd, BOOL(i32::from(dark)));
        }
    }
}

unsafe extern "system" fn theme_child_proc(child: HWND, lparam: LPARAM) -> BOOL {
    let dark = lparam.0 != 0;
    unsafe {
        allow_dark_window(child, dark);
        let theme: PCWSTR = if dark {
            w!("DarkMode_Explorer")
        } else {
            PCWSTR::null()
        };
        let _ = SetWindowTheme(child, theme, PCWSTR::null());
    }
    BOOL(1)
}

/// Apply title-bar DWM dark mode and common-control dark theme to a window
/// and its child controls, then repaint the tree.
pub fn apply_window_theme(hwnd: HWND, dark: bool) {
    if hwnd.0.is_null() {
        return;
    }
    unsafe {
        let flag = BOOL(i32::from(dark));
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &flag as *const BOOL as *const c_void,
            std::mem::size_of::<BOOL>() as u32,
        );
        // Older Windows 10 builds use attribute 19 for the same setting.
        let _ = DwmSetWindowAttribute(
            hwnd,
            windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(19),
            &flag as *const BOOL as *const c_void,
            std::mem::size_of::<BOOL>() as u32,
        );
        allow_dark_window(hwnd, dark);
        let theme: PCWSTR = if dark {
            w!("DarkMode_Explorer")
        } else {
            PCWSTR::null()
        };
        let _ = SetWindowTheme(hwnd, theme, PCWSTR::null());
        let _ = EnumChildWindows(
            Some(hwnd),
            Some(theme_child_proc),
            LPARAM(usize::from(dark) as isize),
        );
        let _ = RedrawWindow(
            Some(hwnd),
            None,
            None,
            RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN | RDW_UPDATENOW,
        );
    }
}

/// Refresh an existing brush to the current window background color.
pub fn replace_brush(brush: &mut windows::Win32::Graphics::Gdi::HBRUSH) {
    use windows::Win32::Graphics::Gdi::{CreateSolidBrush, DeleteObject, HGDIOBJ};
    unsafe {
        if !brush.0.is_null() {
            let _ = DeleteObject(HGDIOBJ(brush.0));
        }
        *brush = CreateSolidBrush(bg());
    }
}

pub fn hero() -> COLORREF {
    if is_dark() {
        rgb(28, 42, 70)
    } else {
        rgb(28, 45, 80)
    }
}
pub fn metric(index: usize) -> COLORREF {
    [
        rgb(24, 177, 151),
        rgb(92, 121, 235),
        rgb(149, 111, 217),
        rgb(53, 157, 207),
    ][index]
}
pub fn surface() -> COLORREF {
    if is_dark() {
        rgb(27, 36, 54)
    } else {
        rgb(255, 255, 255)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_and_dark_palettes_are_distinct() {
        set_dark(false);
        let light_bg = bg();
        let light_text = text();
        let light_list = list_bg();
        set_dark(true);
        let dark_bg = bg();
        assert_ne!(light_bg, dark_bg);
        assert_ne!(light_text, text());
        assert_ne!(light_list, list_bg());
        assert_eq!(accent(), rgb(145, 174, 255));
        assert_eq!(muted(), rgb(166, 182, 204));
        set_dark(false);
        assert_eq!(accent(), rgb(54, 83, 201));
        assert_eq!(bg(), rgb(242, 245, 250));
    }

    #[test]
    fn resolve_maps_explicit_modes() {
        assert!(!resolve(ThemeMode::Light));
        assert!(resolve(ThemeMode::Dark));
    }
}
