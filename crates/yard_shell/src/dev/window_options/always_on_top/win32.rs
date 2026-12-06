use super::{AlwaysOnTopResult, always_on_top_from_win32_ex_style, always_on_top_win32_pos};
use gpui::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::{
    Foundation::{ERROR_SUCCESS, GetLastError, HWND, SetLastError},
    UI::WindowsAndMessaging::{GWL_EXSTYLE, GetWindowLongW, SET_WINDOW_POS_FLAGS, SetWindowPos},
};

pub(super) fn native(window: &Window, on: Option<bool>) -> AlwaysOnTopResult {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return AlwaysOnTopResult::Unavailable;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return AlwaysOnTopResult::Unavailable;
    };
    let hwnd = HWND(handle.hwnd.get() as *mut _);
    // The HWND is borrowed from this live GPUI window on its thread.
    unsafe {
        if let Some(on) = on {
            let (insert_after, flags) = always_on_top_win32_pos(on);
            let insert_after = HWND(insert_after as *mut _);
            if SetWindowPos(
                hwnd,
                Some(insert_after),
                0,
                0,
                0,
                0,
                SET_WINDOW_POS_FLAGS(flags),
            )
            .is_err()
            {
                return AlwaysOnTopResult::Failed;
            }
        }
        SetLastError(ERROR_SUCCESS);
        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE);
        if ex_style == 0 && GetLastError() != ERROR_SUCCESS {
            return AlwaysOnTopResult::Failed;
        }
        always_on_top_from_win32_ex_style(ex_style as u32).into()
    }
}
