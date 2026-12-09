use gpui::App;
use yard_shell::{DockTaskbarBackend, dock_taskbar_backend, set_dock_taskbar_backend};

pub(super) type DockTaskbarFixture = DockTaskbarBackend;

pub(super) fn install_test_dock_taskbar(cx: &mut App) -> DockTaskbarFixture {
    if dock_taskbar_backend(cx).is_none() {
        set_dock_taskbar_backend(cx, DockTaskbarBackend::memory());
    }
    dock_taskbar_backend(cx)
        .expect("TestApp installed the dock taskbar backend")
        .clone()
}

impl crate::TestApp {
    pub fn dock_taskbar_backend(&self) -> &DockTaskbarBackend {
        &self._dock_taskbar_backend
    }
}
