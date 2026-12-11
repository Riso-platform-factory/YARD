pub(crate) struct SpellcheckFixture;

pub(crate) fn install_test_spellcheck(_: &mut gpui::App) -> SpellcheckFixture {
    SpellcheckFixture
}
