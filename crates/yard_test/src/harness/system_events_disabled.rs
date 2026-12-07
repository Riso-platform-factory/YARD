pub(crate) struct SystemEventsFixture;

pub(crate) fn install_test_system_events(_: &mut gpui::App) -> SystemEventsFixture {
    SystemEventsFixture
}
