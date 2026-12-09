use gpui::App;
use yard_shell::{DockTaskbarBackend, dock_taskbar_backend, set_dock_taskbar_backend};

pub(super) fn install(cx: &mut App, identifier: &str) {
    if dock_taskbar_backend(cx).is_none() {
        let backend = if cx.is_test() {
            DockTaskbarBackend::memory()
        } else {
            DockTaskbarBackend::system(identifier)
        };
        set_dock_taskbar_backend(cx, backend);
    }
}
