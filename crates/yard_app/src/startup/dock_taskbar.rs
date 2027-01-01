use gpui::App;
use yard_shell::{DockTaskbarBackend, dock_taskbar_backend, set_dock_taskbar_backend};

pub(super) fn install(cx: &mut App, identifier: &str) {
    if dock_taskbar_backend(cx).is_none() {
        #[cfg(any(test, feature = "test-support"))]
        if cx.is_test() {
            set_dock_taskbar_backend(cx, DockTaskbarBackend::memory());
            return;
        }
        set_dock_taskbar_backend(cx, DockTaskbarBackend::system(identifier));
    }
}
