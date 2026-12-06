use super::{AlwaysOnTopResult, always_on_top_appkit_level, always_on_top_from_appkit_level};
use gpui::Window;
use objc2_app_kit::NSView;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

pub(super) fn native(window: &Window, on: Option<bool>) -> AlwaysOnTopResult {
    let Some(_main_thread) = objc2::MainThreadMarker::new() else {
        return if on.is_some() {
            AlwaysOnTopResult::Failed
        } else {
            AlwaysOnTopResult::Unavailable
        };
    };
    let Ok(window_handle) = HasWindowHandle::window_handle(window) else {
        return AlwaysOnTopResult::Unavailable;
    };
    let RawWindowHandle::AppKit(handle) = window_handle.as_raw() else {
        return AlwaysOnTopResult::Unavailable;
    };
    // GPUI keeps this NSView alive for the handle borrow on the AppKit thread.
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    let Some(window) = view.window() else {
        return AlwaysOnTopResult::Unavailable;
    };
    if let Some(on) = on {
        window.setLevel(always_on_top_appkit_level(on));
    }
    always_on_top_from_appkit_level(window.level()).into()
}
