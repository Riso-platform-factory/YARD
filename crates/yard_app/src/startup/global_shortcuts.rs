use gpui::App;
use yard_shell::{GlobalShortcutBackend, global_shortcuts_backend, set_global_shortcuts_backend};

pub(crate) fn install_global_shortcuts(cx: &mut App, product: yard_product::Product) {
    if global_shortcuts_backend(cx).is_none() {
        let backend = if cx.is_test() {
            GlobalShortcutBackend::memory()
        } else {
            GlobalShortcutBackend::system_for_product(product)
        };
        set_global_shortcuts_backend(cx, backend);
    }
}
