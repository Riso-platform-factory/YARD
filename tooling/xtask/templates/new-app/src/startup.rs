pub fn application() -> yard_app::Application {
    yard_app::application!().window_defaults(yard_app::WindowDefaults {
        initial_size: None,
        min_size: Some(gpui::size(gpui::px(360.), gpui::px(240.))),
    })
}

pub const EXTENSIONS: &[(&str, yard_app::Init)] = &[
    ("command_palette", command_palette::init),
    // Remove this entry, the settings_editor dependency, and the menu item to remove Settings.
    ("settings_editor", settings_editor::init),
];
