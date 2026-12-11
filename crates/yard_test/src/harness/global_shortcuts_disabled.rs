pub(crate) struct GlobalShortcutsFixture;

pub(crate) fn install_test_global_shortcuts(_: &mut gpui::App) -> GlobalShortcutsFixture {
    GlobalShortcutsFixture
}
