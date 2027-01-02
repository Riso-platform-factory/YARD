use gpui::App;
use std::path::Path;
use yard_ui::{
    SpellcheckBackend, init_spellcheck, set_spellcheck_backend, set_spellcheck_data_dir,
    spellcheck_backend,
};

pub(crate) fn install_spellcheck(cx: &mut App, data_dir: &Path) {
    let installed = spellcheck_backend(cx);
    let backend = installed.cloned().unwrap_or_else(|| {
        #[cfg(any(test, feature = "test-support"))]
        if cx.is_test() {
            return SpellcheckBackend::memory();
        }
        SpellcheckBackend::system()
    });
    if backend.is_system()
        && let Err(reason) = init_spellcheck()
    {
        log::warn!("could not initialize the system spell checker: {reason:?}");
    }
    if installed.is_none() {
        set_spellcheck_backend(cx, backend);
    }
    set_spellcheck_data_dir(cx, data_dir.to_path_buf());
    yard_shell::install_spellcheck_error_toast(cx);
}
