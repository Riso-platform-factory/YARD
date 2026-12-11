use gpui::App;
use yard_shell::{GlobalShortcutBackend, global_shortcuts_backend, set_global_shortcuts_backend};

pub(crate) type GlobalShortcutsFixture = GlobalShortcutBackend;

pub(crate) fn install_test_global_shortcuts(cx: &mut App) -> GlobalShortcutsFixture {
    if let Some(backend) = global_shortcuts_backend(cx) {
        return backend.clone();
    }
    let backend = GlobalShortcutBackend::memory();
    set_global_shortcuts_backend(cx, backend.clone());
    backend
}

impl crate::TestApp {
    pub fn global_shortcuts_backend(&self) -> &GlobalShortcutBackend {
        &self._global_shortcuts_backend
    }
}
