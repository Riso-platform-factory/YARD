use gpui::App;
use yard_shell::{SystemEventsBackend, set_system_events_backend};

pub(crate) fn install_system_events(cx: &mut App) {
    #[cfg(any(test, feature = "test-support"))]
    if cx.is_test() {
        set_system_events_backend(cx, SystemEventsBackend::memory());
        return;
    }
    set_system_events_backend(cx, SystemEventsBackend::system());
}
