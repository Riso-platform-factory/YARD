use gpui::App;
use yard_shell::{DockTaskbarBackend, dock_taskbar_backend, set_dock_taskbar_backend};

pub(crate) fn install(cx: &mut App) {
    if cx.is_test() && dock_taskbar_backend(cx).is_none() {
        set_dock_taskbar_backend(cx, DockTaskbarBackend::memory());
    }
}
