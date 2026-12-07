use gpui::App;
use yard_shell::{SystemEventsBackend, set_system_events_backend};

pub(crate) fn install_system_events(cx: &mut App) {
    let backend = if cx.is_test() {
        SystemEventsBackend::memory()
    } else {
        SystemEventsBackend::system()
    };
    set_system_events_backend(cx, backend);
}
