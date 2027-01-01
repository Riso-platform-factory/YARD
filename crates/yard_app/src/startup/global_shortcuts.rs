use gpui::App;
use yard_shell::{GlobalShortcutBackend, global_shortcuts_backend, set_global_shortcuts_backend};

pub(crate) fn install_global_shortcuts(cx: &mut App, product: yard_product::Product) {
    if global_shortcuts_backend(cx).is_none() {
        #[cfg(any(test, feature = "test-support"))]
        if cx.is_test() {
            set_global_shortcuts_backend(cx, GlobalShortcutBackend::memory());
            return;
        }
        set_global_shortcuts_backend(cx, GlobalShortcutBackend::system_for_product(product));
    }
}
