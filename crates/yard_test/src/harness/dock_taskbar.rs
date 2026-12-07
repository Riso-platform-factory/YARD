use gpui::App;
use yard_shell::{DockTaskbarBackend, dock_taskbar_backend};

pub(crate) type DockTaskbarFixture = DockTaskbarBackend;

pub(crate) fn dock_taskbar_fixture(cx: &App) -> DockTaskbarFixture {
    dock_taskbar_backend(cx)
        .expect("startup installed the TestApp dock taskbar backend")
        .clone()
}

impl crate::TestApp {
    pub fn dock_taskbar_backend(&self) -> &DockTaskbarBackend {
        &self._dock_taskbar_backend
    }
}
