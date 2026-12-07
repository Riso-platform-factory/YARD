use gpui::App;
use yard_shell::{SystemEventsBackend, set_system_events_backend};

pub(crate) type SystemEventsFixture = SystemEventsBackend;

pub(crate) fn install_test_system_events(cx: &mut App) -> SystemEventsFixture {
    let backend = SystemEventsBackend::memory();
    set_system_events_backend(cx, backend.clone());
    backend
}

impl crate::TestApp {
    pub fn system_events_backend(&self) -> &SystemEventsBackend {
        &self._system_events_backend
    }
}
