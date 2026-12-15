pub fn application() -> yard_app::Application {
    yard_app::application!()
}

pub const EXTENSIONS: &[(&str, yard_app::Init)] = &[
    ("command_palette", command_palette::init),
    // Remove this entry, the settings_editor dependency, and the menu item to remove Settings.
    ("settings_editor", settings_editor::init),
    ("tasks", tasks::init),
];
