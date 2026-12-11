use gpui::App;
use yard_ui::{SpellcheckBackend, set_spellcheck_backend, spellcheck_backend};

pub(crate) type SpellcheckFixture = SpellcheckBackend;

pub(crate) fn install_test_spellcheck(cx: &mut App) -> SpellcheckFixture {
    if let Some(backend) = spellcheck_backend(cx) {
        return backend.clone();
    }
    let backend = SpellcheckBackend::memory();
    set_spellcheck_backend(cx, backend.clone());
    backend
}

impl crate::TestApp {
    pub fn spellcheck_backend(&self) -> &SpellcheckBackend {
        &self._spellcheck_backend
    }
}
