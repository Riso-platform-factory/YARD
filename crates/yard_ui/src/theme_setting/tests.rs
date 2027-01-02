use super::*;

struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-ui-theme-setting-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // The temporary directory may already be gone.
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn settings_file(temp: &TempDir, content: &str) -> std::path::PathBuf {
    let path = temp.path().join("settings.json");
    std::fs::write(&path, content).unwrap();
    path
}

// The startup's order: the store, the file, the watch, the UI, then the theme setting.
fn startup(cx: &mut gpui::App, settings: std::path::PathBuf) {
    yard_settings::init(cx);
    yard_settings::load(cx, settings);
    yard_settings::watch(cx);
    crate::init(cx);
    apply_theme_setting(cx);
}

// The same startup while the OS's appearance is dark: `init` records the test
// platform's light, so dark is recorded again before the setting applies.
fn startup_dark(cx: &mut gpui::App, settings: std::path::PathBuf) {
    yard_settings::init(cx);
    yard_settings::load(cx, settings);
    yard_settings::watch(cx);
    crate::init(cx);
    record(cx, theme::Appearance::Dark);
    apply_theme_setting(cx);
}

// The appearance the OS reports, recorded the way `init` and a window's report record it.
fn record(cx: &mut gpui::App, appearance: theme::Appearance) {
    theme::SystemAppearance::global_mut(cx).0 = appearance;
}

fn rgb(color: gpui::Hsla) -> (u8, u8, u8) {
    let rgba = gpui::Rgba::from(color);
    (
        (rgba.r * 255.).round() as u8,
        (rgba.g * 255.).round() as u8,
        (rgba.b * 255.).round() as u8,
    )
}

// One second of the test clock runs the watch's next check.
fn tick(cx: &gpui::TestAppContext) {
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
}

// A switch sets the theme global again; `unchanged` does not. The returned
// subscription keeps the count alive.
fn theme_switches(cx: &mut gpui::App) -> (std::rc::Rc<std::cell::Cell<usize>>, gpui::Subscription) {
    let switches = std::rc::Rc::new(std::cell::Cell::new(0usize));
    let counted = switches.clone();
    let subscription = cx.observe_global::<theme::GlobalTheme>(move |_| {
        counted.set(counted.get() + 1);
    });
    (switches, subscription)
}

// A window the theme setting follows: opening it reports the OS's appearance.
fn window(cx: &mut gpui::TestAppContext) {
    cx.add_window(|window, cx| {
        follow_appearance(window, cx);
        gpui::EmptyView
    });
    cx.run_until_parked();
}

// Without a section the mode is now `system`: the test platform's light
// appearance gives One Light.
#[gpui::test]
fn without_a_settings_file_one_light_is_active(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    cx.update(|cx| startup(cx, path.clone()));
    cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));
    assert!(!path.exists());
}

#[gpui::test]
fn without_the_theme_section_one_light_is_active(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, "{}");
    cx.update(|cx| startup(cx, path.clone()));
    cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{}");
}

// Without a section, system follows the OS: a dark startup applies One Dark.
#[gpui::test]
fn without_a_section_a_dark_appearance_activates_one_dark(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    cx.update(|cx| startup_dark(cx, path.clone()));
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
    assert!(!path.exists());
}

#[gpui::test]
fn light_mode_activates_one_light(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": {"mode": "light"}}"#);
    cx.update(|cx| startup(cx, path));
    cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));
}

#[gpui::test]
fn dark_mode_activates_the_theme_named_by_dark(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": {"mode": "dark", "dark": "One Light"}}"#);
    cx.update(|cx| startup(cx, path));
    cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));
}

#[gpui::test]
fn an_unregistered_theme_name_keeps_one_dark(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(
        &temp,
        r#"{"theme": {"mode": "light", "light": "Solarized"}}"#,
    );
    cx.update(|cx| startup(cx, path));
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
}

// An unreadable section falls back to the defaults, whose mode is system.
#[gpui::test]
fn a_mode_of_another_value_activates_one_light(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": {"mode": "dim"}}"#);
    cx.update(|cx| startup(cx, path));
    cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));
}

#[gpui::test]
fn a_theme_section_that_is_not_an_object_activates_one_light(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": "One Dark"}"#);
    cx.update(|cx| startup(cx, path));
    cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));
}

#[gpui::test]
fn the_palettes_background_differs_between_one_dark_and_one_light(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let settings = settings_file(&temp, r#"{"theme": {"mode": "light"}}"#);
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings);
        crate::init(cx);
    });
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
    let dark = cx.read(|cx| rgb(crate::palette(cx).background));
    cx.update(apply_theme_setting);
    cx.read(|cx| {
        assert_eq!(active_theme(cx), "One Light");
        assert_ne!(dark, rgb(crate::palette(cx).background));
    });
}

// Startup with no file leaves One Light; an edit to dark switches.
#[gpui::test]
fn an_edit_from_no_file_to_dark_switches_to_one_dark(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    cx.update(|cx| startup(cx, path.clone()));
    cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));
    let (switches, _subscription) = cx.update(theme_switches);

    std::fs::write(&path, r#"{"theme": {"mode": "dark"}}"#).unwrap();
    tick(cx);

    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
    assert_eq!(switches.get(), 1);
}

// Deleting the file brings the defaults back: system on a light platform.
#[gpui::test]
fn deleting_the_file_switches_to_one_light(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": {"mode": "dark"}}"#);
    cx.update(|cx| startup(cx, path.clone()));
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
    let (switches, _subscription) = cx.update(theme_switches);

    std::fs::remove_file(&path).unwrap();
    tick(cx);

    cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));
    assert_eq!(switches.get(), 1);
}

#[gpui::test]
fn an_edit_of_dark_while_mode_is_light_does_not_switch(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": {"mode": "light"}}"#);
    cx.update(|cx| startup(cx, path.clone()));
    let (switches, _subscription) = cx.update(theme_switches);

    // The section changed, but the theme `mode` chooses is the one already active.
    std::fs::write(
        &path,
        r#"{"theme": {"mode": "light", "dark": "One Light"}}"#,
    )
    .unwrap();
    tick(cx);

    cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));
    assert_eq!(switches.get(), 0);
}

#[gpui::test]
fn an_edit_to_an_unregistered_name_keeps_the_active_theme(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": {"mode": "light"}}"#);
    cx.update(|cx| startup(cx, path.clone()));
    let (switches, _subscription) = cx.update(theme_switches);

    std::fs::write(
        &path,
        r#"{"theme": {"mode": "light", "light": "Solarized"}}"#,
    )
    .unwrap();
    tick(cx);

    cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));
    assert_eq!(switches.get(), 0);
}

#[gpui::test]
fn a_broken_edit_keeps_the_active_theme(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": {"mode": "light"}}"#);
    cx.update(|cx| startup(cx, path.clone()));
    let (switches, _subscription) = cx.update(theme_switches);

    // The section's new content cannot be read: the last good value stays.
    std::fs::write(&path, r#"{"theme": {"mode": "dim"}}"#).unwrap();
    tick(cx);

    cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));
    assert_eq!(switches.get(), 0);
}

// A window reports the OS's appearance. While the mode is system the theme of
// the new appearance becomes active.
#[gpui::test]
fn in_system_mode_a_reported_light_appearance_activates_one_light(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": {"mode": "system"}}"#);
    cx.update(|cx| startup_dark(cx, path));
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
    let (switches, _subscription) = cx.update(theme_switches);

    window(cx);

    cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));
    assert_eq!(switches.get(), 1);
}

// While the mode is dark a change of appearance is recorded and the theme stays.
#[gpui::test]
fn in_dark_mode_a_reported_light_appearance_keeps_one_dark(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": {"mode": "dark"}}"#);
    cx.update(|cx| startup(cx, path));
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
    let (switches, _subscription) = cx.update(theme_switches);

    // The recorded appearance is dark, so the window's light report is a change.
    cx.update(|cx| record(cx, theme::Appearance::Dark));
    window(cx);

    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
    assert_eq!(switches.get(), 0);
}

// The section's mode changes to system: the theme of the current appearance is
// applied — dark here, so the theme stays.
#[gpui::test]
fn an_edit_to_system_applies_the_theme_of_the_current_appearance(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": {"mode": "dark"}}"#);
    cx.update(|cx| startup(cx, path.clone()));
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
    let (switches, _subscription) = cx.update(theme_switches);

    // The OS's appearance went dark while the mode was dark: it is recorded.
    cx.update(|cx| record(cx, theme::Appearance::Dark));

    std::fs::write(&path, r#"{"theme": {"mode": "system"}}"#).unwrap();
    tick(cx);

    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
    assert_eq!(switches.get(), 0);
}

// The same edit while the current appearance is light switches to One Light.
#[gpui::test]
fn an_edit_to_system_switches_to_one_light(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": {"mode": "dark"}}"#);
    cx.update(|cx| startup(cx, path.clone()));
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
    let (switches, _subscription) = cx.update(theme_switches);

    std::fs::write(&path, r#"{"theme": {"mode": "system"}}"#).unwrap();
    tick(cx);

    cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));
    assert_eq!(switches.get(), 1);
}

// The same appearance reported twice does nothing.
#[gpui::test]
fn the_same_appearance_reported_twice_changes_nothing(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": {"mode": "system"}}"#);
    cx.update(|cx| startup(cx, path));
    cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));
    let (switches, _subscription) = cx.update(theme_switches);

    window(cx);
    window(cx);

    cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));
    assert_eq!(switches.get(), 0);
}

// ----- ui-font -----

// A test app backed by the machine's text system, so that installed families —
// Menlo among them, and IBM Plex Sans once the bundled fonts register — are
// known. The default test text system knows no font at all.
#[cfg(target_os = "macos")]
fn fonts_app(cx: &gpui::TestAppContext) -> gpui::TestAppContext {
    gpui::TestAppContext::build_with_text_system(
        cx.dispatcher.clone(),
        None,
        std::sync::Arc::new(gpui_platform_apple::AppleTextSystem::new()),
    )
}

// The font `ui_font` and `ui_font_size` give is the one the settings provider
// gives Zed's components.
#[cfg(target_os = "macos")]
fn assert_ui_font(cx: &gpui::App, family: &str, size: f32) {
    let font = crate::ui_font(cx);
    let size = gpui::px(size);
    assert_eq!(font.family, family);
    assert_eq!(crate::ui_font_size(cx), size);
    let provider = theme::theme_settings(cx);
    assert_eq!(provider.ui_font(cx).family, font.family);
    assert_eq!(provider.ui_font_size(cx), size);
}

// Without values the bundled font applies at 16px.
#[cfg(target_os = "macos")]
#[gpui::test]
fn without_values_the_ui_font_is_ibm_plex_sans_at_16(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    let app = fonts_app(cx);
    app.update(|cx| startup(cx, path.clone()));
    app.read(|cx| assert_ui_font(cx, "IBM Plex Sans", 16.));
    assert!(!path.exists());
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn a_ui_font_size_in_the_section_applies(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": {"ui_font_size": 20}}"#);
    let app = fonts_app(cx);
    app.update(|cx| startup(cx, path));
    app.read(|cx| assert_ui_font(cx, "IBM Plex Sans", 20.));
}

// A size below 6 clamps to 6, as Zed does.
#[cfg(target_os = "macos")]
#[gpui::test]
fn a_ui_font_size_below_6_is_clamped_to_6(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": {"ui_font_size": 2}}"#);
    let app = fonts_app(cx);
    app.update(|cx| startup(cx, path));
    app.read(|cx| assert_ui_font(cx, "IBM Plex Sans", 6.));
}

// A size above 100 clamps to 100.
#[cfg(target_os = "macos")]
#[gpui::test]
fn a_ui_font_size_above_100_is_clamped_to_100(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": {"ui_font_size": 200}}"#);
    let app = fonts_app(cx);
    app.update(|cx| startup(cx, path));
    app.read(|cx| assert_ui_font(cx, "IBM Plex Sans", 100.));
}

// The size is a number of pixels, with or without decimals.
#[cfg(target_os = "macos")]
#[gpui::test]
fn a_ui_font_size_with_decimals_applies(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": {"ui_font_size": 13.5}}"#);
    let app = fonts_app(cx);
    app.update(|cx| startup(cx, path));
    app.read(|cx| assert_ui_font(cx, "IBM Plex Sans", 13.5));
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn an_installed_ui_font_family_applies(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": {"ui_font_family": "Menlo"}}"#);
    let app = fonts_app(cx);
    app.update(|cx| startup(cx, path));
    app.read(|cx| assert_ui_font(cx, "Menlo", 16.));
}

// The default family applies instead, and the size still applies.
#[cfg(target_os = "macos")]
#[gpui::test]
fn a_ui_font_family_that_is_not_installed_keeps_the_default(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(
        &temp,
        r#"{"theme": {"ui_font_family": "Nope Sans", "ui_font_size": 20}}"#,
    );
    let app = fonts_app(cx);
    app.update(|cx| startup(cx, path));
    app.run_until_parked();
    app.read(|cx| assert_ui_font(cx, "IBM Plex Sans", 20.));
}

// A change of the size while running applies at once, as a change of theme does.
#[cfg(target_os = "macos")]
#[gpui::test]
fn an_edit_of_the_ui_font_size_applies(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": {"ui_font_size": 16}}"#);
    let app = fonts_app(cx);
    app.update(|cx| startup(cx, path.clone()));
    app.read(|cx| assert_ui_font(cx, "IBM Plex Sans", 16.));

    std::fs::write(&path, r#"{"theme": {"ui_font_size": 24}}"#).unwrap();
    tick(&app);

    app.read(|cx| assert_ui_font(cx, "IBM Plex Sans", 24.));
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn an_edit_of_the_ui_font_family_applies(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    let app = fonts_app(cx);
    app.update(|cx| startup(cx, path.clone()));
    app.read(|cx| assert_ui_font(cx, "IBM Plex Sans", 16.));

    std::fs::write(&path, r#"{"theme": {"ui_font_family": "Menlo"}}"#).unwrap();
    tick(&app);

    app.read(|cx| assert_ui_font(cx, "Menlo", 16.));
}

// Only the theme changed: the font is as it was.
#[cfg(target_os = "macos")]
#[gpui::test]
fn an_edit_of_only_the_theme_leaves_the_ui_font_as_it_was(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": {"ui_font_size": 20}}"#);
    let app = fonts_app(cx);
    app.update(|cx| startup(cx, path.clone()));
    app.read(|cx| assert_ui_font(cx, "IBM Plex Sans", 20.));

    std::fs::write(&path, r#"{"theme": {"mode": "dark", "ui_font_size": 20}}"#).unwrap();
    tick(&app);

    app.read(|cx| {
        assert_eq!(active_theme(cx), "One Dark");
        assert_ui_font(cx, "IBM Plex Sans", 20.);
    });
}

// ----- density -----

// The density the settings provider gives Zed's components.
fn assert_density(cx: &gpui::App, density: theme::UiDensity) {
    let provider = theme::theme_settings(cx);
    assert_eq!(provider.ui_density(cx), density);
}

// Without a value the default density applies.
#[gpui::test]
fn without_a_value_the_density_is_default(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    cx.update(|cx| startup(cx, path.clone()));
    cx.read(|cx| assert_density(cx, theme::UiDensity::Default));
    assert!(!path.exists());
}

#[gpui::test]
fn compact_density_applies(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": {"ui_density": "compact"}}"#);
    cx.update(|cx| startup(cx, path));
    cx.read(|cx| assert_density(cx, theme::UiDensity::Compact));
}

#[gpui::test]
fn comfortable_density_applies(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": {"ui_density": "comfortable"}}"#);
    cx.update(|cx| startup(cx, path));
    cx.read(|cx| assert_density(cx, theme::UiDensity::Comfortable));
}

// A value that is none of the three cannot be read: at startup the section's
// last good values are its defaults.
#[gpui::test]
fn a_ui_density_of_another_value_keeps_the_default(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": {"ui_density": "huge"}}"#);
    cx.update(|cx| startup(cx, path));
    cx.read(|cx| assert_density(cx, theme::UiDensity::Default));
}

// The section's new content cannot be read: the last good value stays.
#[gpui::test]
fn a_broken_density_edit_keeps_the_last_good_value(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": {"ui_density": "compact"}}"#);
    cx.update(|cx| startup(cx, path.clone()));
    cx.read(|cx| assert_density(cx, theme::UiDensity::Compact));

    std::fs::write(&path, r#"{"theme": {"ui_density": "huge"}}"#).unwrap();
    tick(cx);

    cx.read(|cx| assert_density(cx, theme::UiDensity::Compact));
}

// A change of the density while running applies at once, as a change of theme does.
#[gpui::test]
fn an_edit_from_default_to_compact_applies(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": {"ui_density": "default"}}"#);
    cx.update(|cx| startup(cx, path.clone()));
    cx.read(|cx| assert_density(cx, theme::UiDensity::Default));

    std::fs::write(&path, r#"{"theme": {"ui_density": "compact"}}"#).unwrap();
    tick(cx);

    cx.read(|cx| assert_density(cx, theme::UiDensity::Compact));
}

// Only the theme changed: the density is as it was.
#[gpui::test]
fn an_edit_of_only_the_theme_leaves_the_density_as_it_was(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": {"ui_density": "comfortable"}}"#);
    cx.update(|cx| startup(cx, path.clone()));
    cx.read(|cx| assert_density(cx, theme::UiDensity::Comfortable));

    std::fs::write(
        &path,
        r#"{"theme": {"mode": "dark", "ui_density": "comfortable"}}"#,
    )
    .unwrap();
    tick(cx);

    cx.read(|cx| {
        assert_eq!(active_theme(cx), "One Dark");
        assert_density(cx, theme::UiDensity::Comfortable);
    });
}

#[gpui::test]
fn missing_configured_theme_keeps_the_pristine_last_valid_base(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme":{"mode":"dark"}}"#);
    cx.update(|cx| startup(cx, path.clone()));
    let original = cx.read(|cx| crate::palette(cx).background);

    std::fs::write(
        &path,
        r##"{"theme":{"mode":"dark","dark":"Missing",
            "color_customizations":{"background":"#234567"}}}"##,
    )
    .unwrap();
    tick(cx);
    cx.read(|cx| {
        assert_eq!(active_theme(cx), "One Dark");
        assert_eq!(rgb(crate::palette(cx).background), (0x23, 0x45, 0x67));
    });

    let themes = temp.path().join("themes");
    std::fs::create_dir(&themes).unwrap();
    std::fs::write(
        themes.join("replacement.json"),
        r##"{"name":"Replacement","author":"Test","themes":[
            {"name":"One Dark","appearance":"dark","style":{"background":"#abcdef"}}
        ]}"##,
    )
    .unwrap();
    cx.update(|cx| assert_eq!(crate::load_user_themes(cx, &themes), 1));
    std::fs::write(&path, r#"{"theme":{"mode":"dark","dark":"Missing"}}"#).unwrap();
    tick(cx);

    cx.read(|cx| {
        assert_eq!(active_theme(cx), "One Dark");
        assert_eq!(crate::palette(cx).background, original);
        assert_eq!(crate::color("background", cx), Some(original));
    });
}

#[test]
fn resolution_from_settings_and_catalog_needs_no_app() {
    use crate::theme_catalog::Source;
    use Appearance::{Dark, Light};

    let mut catalog = Catalog::default();
    let prototype = theme::ThemeRegistry::default().get("One Dark").unwrap();
    for (name, appearance, contrast) in [
        ("One Dark", Dark, false),
        ("One Light", Light, false),
        ("Light High Contrast", Light, true),
        ("Custom", Dark, true),
    ] {
        let mut theme = (*prototype).clone();
        theme.name = name.into();
        theme.appearance = appearance;
        catalog.add(
            Source::Bundled,
            ThemeEntry::new(theme, contrast, Default::default()),
        );
    }
    let previous = catalog.lookup("One Dark").unwrap();
    let normal = (false, None);
    let contrast = (true, None);
    let forced = (true, Some(SystemPalette::from([gpui::Rgba::default(); 8])));
    let early = Some(&previous);
    let hc = "Light High Contrast";
    for (mode, system, light, fallback, (requested, forced_palette), expected) in [
        (Mode::System, Dark, "One Light", None, normal, "One Dark"),
        (Mode::Light, Dark, "Missing", early, normal, "One Dark"),
        (Mode::System, Light, "Missing", None, normal, "One Light"),
        (Mode::Dark, Light, "Missing", None, normal, "One Dark"),
        (Mode::Light, Dark, "One Light", None, contrast, hc),
        (Mode::System, Light, "One Light", None, forced, "One Light"),
        (Mode::Light, Dark, "Custom", None, contrast, "Custom"),
    ] {
        let settings = ThemeSettings {
            mode,
            light: light.into(),
            ..Default::default()
        };
        let resolved = resolve(Inputs {
            settings: &settings,
            system,
            catalog: &catalog,
            requested,
            forced_palette,
            previous_base: fallback,
            preview: None,
            previous_font: None,
        });
        assert_eq!(resolved.colors.base.theme.name, expected);
        assert_eq!(resolved.missing, light == "Missing" && mode != Mode::Dark);
        assert_eq!(resolved.colors.forced_palette, forced_palette);
    }
    let default = DEFAULT_UI_FONT_FAMILY;
    for (family, raw_size, expected, size, missing) in [
        (None, None, DEFAULT_UI_FONT_FAMILY, 16., false),
        (Some("Installed"), Some(13.5), "Installed", 13.5, false),
        (Some("Absent"), Some(2.), "Absent", 6., false),
        (Some(default), Some(101.), default, 100., false),
    ] {
        let settings = ThemeSettings {
            ui_font_family: family.map(String::from),
            ui_font_size: raw_size,
            ui_density: Some(Density::Compact),
            ..Default::default()
        };
        let resolved = resolve(Inputs {
            settings: &settings,
            system: Dark,
            catalog: &catalog,
            requested: false,
            forced_palette: None,
            previous_base: None,
            preview: None,
            previous_font: None,
        });
        assert_eq!(resolved.font.face.family, expected);
        assert_eq!(resolved.font.size, size);
        assert_eq!(resolved.font.missing, missing);
        assert_eq!(resolved.font.raw_size, raw_size.unwrap_or(16.));
        assert_eq!(resolved.density, theme::UiDensity::Compact);
    }
}

// ----- background ui-font check -----

#[derive(Clone)]
struct FakeTextSystem {
    dispatcher: gpui::TestDispatcher,
    installed: Arc<std::sync::Mutex<Vec<String>>>,
    calls: Arc<std::sync::atomic::AtomicUsize>,
    on_main_thread: Arc<std::sync::Mutex<Vec<bool>>>,
}

impl FakeTextSystem {
    fn new(dispatcher: gpui::TestDispatcher, installed: &[&str]) -> Self {
        Self {
            dispatcher,
            installed: Arc::new(std::sync::Mutex::new(
                installed.iter().map(|name| (*name).to_owned()).collect(),
            )),
            calls: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            on_main_thread: Arc::new(std::sync::Mutex::new(Vec::new())),
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn on_main_thread(&self) -> Vec<bool> {
        self.on_main_thread.lock().unwrap().clone()
    }
}

impl gpui::PlatformTextSystem for FakeTextSystem {
    fn add_fonts(&self, fonts: Vec<std::borrow::Cow<'static, [u8]>>) -> gpui::Result<()> {
        gpui::NoopTextSystem.add_fonts(fonts)
    }

    fn all_font_names(&self) -> Vec<String> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.on_main_thread
            .lock()
            .unwrap()
            .push(gpui::PlatformDispatcher::is_main_thread(&self.dispatcher));
        self.installed.lock().unwrap().clone()
    }

    fn font_id(&self, descriptor: &gpui::Font) -> gpui::Result<gpui::FontId> {
        gpui::NoopTextSystem.font_id(descriptor)
    }

    fn font_metrics(&self, font_id: gpui::FontId) -> gpui::FontMetrics {
        gpui::NoopTextSystem.font_metrics(font_id)
    }

    fn typographic_bounds(
        &self,
        font_id: gpui::FontId,
        glyph_id: gpui::GlyphId,
    ) -> gpui::Result<gpui::Bounds<f32>> {
        gpui::NoopTextSystem.typographic_bounds(font_id, glyph_id)
    }

    fn advance(
        &self,
        font_id: gpui::FontId,
        glyph_id: gpui::GlyphId,
    ) -> gpui::Result<gpui::Size<f32>> {
        gpui::NoopTextSystem.advance(font_id, glyph_id)
    }

    fn glyph_for_char(&self, font_id: gpui::FontId, ch: char) -> Option<gpui::GlyphId> {
        gpui::NoopTextSystem.glyph_for_char(font_id, ch)
    }

    fn glyph_raster_bounds(
        &self,
        params: &gpui::RenderGlyphParams,
    ) -> gpui::Result<gpui::Bounds<gpui::DevicePixels>> {
        gpui::NoopTextSystem.glyph_raster_bounds(params)
    }

    fn rasterize_glyph(
        &self,
        params: &gpui::RenderGlyphParams,
        raster_bounds: gpui::Bounds<gpui::DevicePixels>,
    ) -> gpui::Result<(gpui::Size<gpui::DevicePixels>, Vec<u8>)> {
        gpui::NoopTextSystem.rasterize_glyph(params, raster_bounds)
    }

    fn layout_line(
        &self,
        text: &str,
        font_size: gpui::Pixels,
        runs: &[gpui::FontRun],
    ) -> gpui::LineLayout {
        gpui::NoopTextSystem.layout_line(text, font_size, runs)
    }

    fn recommended_rendering_mode(
        &self,
        font_id: gpui::FontId,
        font_size: gpui::Pixels,
    ) -> gpui::TextRenderingMode {
        gpui::NoopTextSystem.recommended_rendering_mode(font_id, font_size)
    }
}

fn fake_fonts_app(
    cx: &gpui::TestAppContext,
    installed: &[&str],
) -> (gpui::TestAppContext, FakeTextSystem) {
    let fake = FakeTextSystem::new(cx.dispatcher.clone(), installed);
    let app = gpui::TestAppContext::build_with_text_system(
        cx.dispatcher.clone(),
        None,
        Arc::new(fake.clone()),
    );
    (app, fake)
}

fn assert_font_state(cx: &gpui::App, family: &str, size: f32) {
    let font = crate::ui_font(cx);
    let size = gpui::px(size);
    assert_eq!(font.family, family);
    assert_eq!(crate::ui_font_size(cx), size);
    let provider = theme::theme_settings(cx);
    assert_eq!(provider.ui_font(cx).family, font.family);
    assert_eq!(provider.ui_font_size(cx), size);
}

#[gpui::test]
fn requested_ui_font_applies_before_check_and_missing_falls_back_keeping_size(
    cx: &mut gpui::TestAppContext,
) {
    let temp = TempDir::new();
    let path = settings_file(
        &temp,
        r#"{"theme": {"ui_font_family": "Nope Sans", "ui_font_size": 20}}"#,
    );
    let (app, _fake) = fake_fonts_app(cx, &["IBM Plex Sans", "Menlo"]);
    app.update(|cx| startup(cx, path.clone()));

    app.read(|cx| {
        assert_font_state(cx, "Nope Sans", 20.);
        assert_eq!(missing_ui_font(cx), None);
    });

    app.run_until_parked();

    app.read(|cx| {
        assert_font_state(cx, DEFAULT_UI_FONT_FAMILY, 20.);
        assert_eq!(missing_ui_font(cx), Some("Nope Sans".into()));
    });
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(saved["theme"]["ui_font_family"], "Nope Sans");
}

#[gpui::test]
fn system_ui_font_applies_and_is_never_missing_when_unlisted(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(
        &temp,
        r#"{"theme": {"ui_font_family": ".SystemUIFont", "ui_font_size": 18}}"#,
    );
    let (app, fake) = fake_fonts_app(cx, &["IBM Plex Sans"]);
    app.update(|cx| startup(cx, path));

    app.read(|cx| {
        assert_font_state(cx, ".SystemUIFont", 18.);
        assert_eq!(missing_ui_font(cx), None);
    });

    app.run_until_parked();

    app.read(|cx| {
        assert_font_state(cx, ".SystemUIFont", 18.);
        assert_eq!(missing_ui_font(cx), None);
    });
    assert_eq!(fake.calls(), 0);
}

#[gpui::test]
fn default_name_and_unset_ui_font_are_never_missing(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let unset = settings_file(&temp, "{}");
    let (app, fake) = fake_fonts_app(cx, &[]);
    app.update(|cx| startup(cx, unset));
    app.read(|cx| {
        assert_font_state(cx, DEFAULT_UI_FONT_FAMILY, 16.);
        assert_eq!(missing_ui_font(cx), None);
    });
    app.run_until_parked();
    app.read(|cx| {
        assert_font_state(cx, DEFAULT_UI_FONT_FAMILY, 16.);
        assert_eq!(missing_ui_font(cx), None);
    });
    assert_eq!(fake.calls(), 0);

    let explicit = settings_file(
        &temp,
        &format!(r#"{{"theme": {{"ui_font_family": "{DEFAULT_UI_FONT_FAMILY}"}}}}"#),
    );
    let (app, fake) = fake_fonts_app(cx, &[]);
    app.update(|cx| startup(cx, explicit));
    app.read(|cx| {
        assert_font_state(cx, DEFAULT_UI_FONT_FAMILY, 16.);
        assert_eq!(missing_ui_font(cx), None);
    });
    app.run_until_parked();
    app.read(|cx| {
        assert_font_state(cx, DEFAULT_UI_FONT_FAMILY, 16.);
        assert_eq!(missing_ui_font(cx), None);
    });
    assert_eq!(fake.calls(), 0);
}

#[gpui::test]
fn missing_ui_font_tracks_each_state_and_clears_when_valid_again(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, "{}");
    let (app, _fake) = fake_fonts_app(cx, &["IBM Plex Sans", "Menlo"]);
    app.update(|cx| startup(cx, path.clone()));
    app.run_until_parked();
    app.read(|cx| {
        assert_font_state(cx, DEFAULT_UI_FONT_FAMILY, 16.);
        assert_eq!(missing_ui_font(cx), None);
    });

    std::fs::write(&path, r#"{"theme": {"ui_font_family": "Nope Sans"}}"#).unwrap();
    tick(&app);
    app.read(|cx| {
        assert_font_state(cx, DEFAULT_UI_FONT_FAMILY, 16.);
        assert_eq!(missing_ui_font(cx), Some("Nope Sans".into()));
    });

    std::fs::write(&path, r#"{"theme": {"ui_font_family": "Menlo"}}"#).unwrap();
    tick(&app);
    app.read(|cx| {
        assert_font_state(cx, "Menlo", 16.);
        assert_eq!(missing_ui_font(cx), None);
    });

    std::fs::write(&path, r#"{"theme": {"ui_font_family": "Still Nope"}}"#).unwrap();
    tick(&app);
    app.read(|cx| {
        assert_font_state(cx, DEFAULT_UI_FONT_FAMILY, 16.);
        assert_eq!(missing_ui_font(cx), Some("Still Nope".into()));
    });

    std::fs::write(&path, r#"{"theme": {"ui_font_family": ".SystemUIFont"}}"#).unwrap();
    tick(&app);
    app.read(|cx| {
        assert_font_state(cx, ".SystemUIFont", 16.);
        assert_eq!(missing_ui_font(cx), None);
    });

    std::fs::write(&path, r#"{"theme": {"ui_font_family": "Still Nope"}}"#).unwrap();
    tick(&app);
    app.read(|cx| assert_eq!(missing_ui_font(cx), Some("Still Nope".into())));

    std::fs::write(
        &path,
        format!(r#"{{"theme": {{"ui_font_family": "{DEFAULT_UI_FONT_FAMILY}"}}}}"#),
    )
    .unwrap();
    tick(&app);
    app.read(|cx| {
        assert_font_state(cx, DEFAULT_UI_FONT_FAMILY, 16.);
        assert_eq!(missing_ui_font(cx), None);
    });

    std::fs::write(&path, r#"{"theme": {"ui_font_family": "Still Nope"}}"#).unwrap();
    tick(&app);
    app.read(|cx| assert_eq!(missing_ui_font(cx), Some("Still Nope".into())));

    std::fs::write(&path, r#"{"theme": {}}"#).unwrap();
    tick(&app);
    app.read(|cx| {
        assert_font_state(cx, DEFAULT_UI_FONT_FAMILY, 16.);
        assert_eq!(missing_ui_font(cx), None);
    });
}

fn settle<T: 'static>(app: &gpui::TestAppContext, task: gpui::Task<T>) -> T {
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    app.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    app.run_until_parked();
    slot.borrow_mut().take().expect("task completed")
}

#[gpui::test]
fn changing_ui_font_while_check_is_pending_ignores_the_older_answer(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": {"ui_font_family": "Old Missing"}}"#);
    let (app, fake) = fake_fonts_app(cx, &["IBM Plex Sans", "Menlo"]);
    app.update(|cx| startup(cx, path.clone()));

    app.read(|cx| {
        assert_font_state(cx, "Old Missing", 16.);
        assert_eq!(missing_ui_font(cx), None);
        assert_eq!(fake.calls(), 0);
    });

    let write_task = app.update(|cx| {
        yard_settings::write::<ThemeSettings>(cx, "ui_font_family", serde_json::json!("Menlo"))
    });
    let outcome = settle(&app, write_task);
    assert_eq!(outcome, yard_settings::WriteOutcome::Written);

    app.read(|cx| {
        assert_font_state(cx, "Menlo", 16.);
        assert_eq!(missing_ui_font(cx), None);
    });
}

#[gpui::test]
fn changing_to_another_missing_font_while_check_is_pending_reports_only_the_newer_name(
    cx: &mut gpui::TestAppContext,
) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": {"ui_font_family": "Old Missing"}}"#);
    let (app, fake) = fake_fonts_app(cx, &["IBM Plex Sans"]);
    app.update(|cx| startup(cx, path));

    app.read(|cx| {
        assert_font_state(cx, "Old Missing", 16.);
        assert_eq!(missing_ui_font(cx), None);
        assert_eq!(fake.calls(), 0);
    });

    let write_task = app.update(|cx| {
        yard_settings::write::<ThemeSettings>(
            cx,
            "ui_font_family",
            serde_json::json!("New Missing"),
        )
    });
    let outcome = settle(&app, write_task);
    assert_eq!(outcome, yard_settings::WriteOutcome::Written);

    app.read(|cx| {
        assert_font_state(cx, DEFAULT_UI_FONT_FAMILY, 16.);
        assert_eq!(missing_ui_font(cx), Some("New Missing".into()));
    });
}

#[gpui::test]
fn all_font_names_runs_off_the_ui_thread(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": {"ui_font_family": "Menlo"}}"#);
    let (app, fake) = fake_fonts_app(cx, &["IBM Plex Sans", "Menlo"]);
    app.update(|cx| startup(cx, path.clone()));
    assert_eq!(fake.calls(), 0);

    app.run_until_parked();
    assert_eq!(fake.calls(), 1);
    assert_eq!(fake.on_main_thread(), vec![false]);

    std::fs::write(&path, r#"{"theme": {"ui_font_family": "Nope Sans"}}"#).unwrap();
    tick(&app);
    assert_eq!(fake.calls(), 2);
    assert_eq!(fake.on_main_thread(), vec![false, false]);
}

#[gpui::test]
fn all_font_names_is_not_called_again_for_size_theme_or_density_changes(
    cx: &mut gpui::TestAppContext,
) {
    let temp = TempDir::new();
    for (family, expected_family, expected_missing) in [
        ("Menlo", "Menlo", None),
        (
            "Nope Sans",
            DEFAULT_UI_FONT_FAMILY,
            Some("Nope Sans".into()),
        ),
    ] {
        let path = settings_file(
            &temp,
            &format!(
                r#"{{"theme": {{"ui_font_family": "{family}", "ui_font_size": 16, "mode": "light", "ui_density": "default"}}}}"#
            ),
        );
        let (app, fake) = fake_fonts_app(cx, &["IBM Plex Sans", "Menlo"]);
        app.update(|cx| startup(cx, path.clone()));
        app.run_until_parked();
        assert_eq!(fake.calls(), 1);
        app.read(|cx| {
            assert_font_state(cx, expected_family, 16.);
            assert_eq!(missing_ui_font(cx), expected_missing);
        });

        std::fs::write(
            &path,
            format!(
                r#"{{"theme": {{"ui_font_family": "{family}", "ui_font_size": 22, "mode": "light", "ui_density": "default"}}}}"#
            ),
        )
        .unwrap();
        tick(&app);
        assert_eq!(fake.calls(), 1);
        app.read(|cx| assert_font_state(cx, expected_family, 22.));

        std::fs::write(
            &path,
            format!(
                r#"{{"theme": {{"ui_font_family": "{family}", "ui_font_size": 22, "mode": "dark", "ui_density": "default"}}}}"#
            ),
        )
        .unwrap();
        tick(&app);
        assert_eq!(fake.calls(), 1);
        app.read(|cx| assert_eq!(active_theme(cx), "One Dark"));

        std::fs::write(
            &path,
            format!(
                r#"{{"theme": {{"ui_font_family": "{family}", "ui_font_size": 22, "mode": "dark", "ui_density": "compact"}}}}"#
            ),
        )
        .unwrap();
        tick(&app);
        assert_eq!(fake.calls(), 1);
        app.read(|cx| {
            assert_density(cx, theme::UiDensity::Compact);
            assert_eq!(missing_ui_font(cx), expected_missing);
        });
    }
}

// ----- code font and font fallbacks -----

fn assert_code_font_state(cx: &gpui::App, family: &str) {
    let font = crate::code_font(cx);
    assert_eq!(font.family, family);
    let provider = theme::theme_settings(cx);
    assert_eq!(provider.buffer_font(cx).family, font.family);
    assert_eq!(provider.buffer_font(cx), &font);
}

fn assert_fallbacks(font: &gpui::Font, expected: Option<&[&str]>) {
    let actual: Option<Vec<&str>> = font
        .fallbacks
        .as_ref()
        .map(|list| list.fallback_list().iter().map(String::as_str).collect());
    let expected = expected.map(|list| list.to_vec());
    assert_eq!(actual, expected, "unexpected fallbacks on {font:?}");
}

fn assert_both_fallbacks(cx: &gpui::App, expected: Option<&[&str]>) {
    let provider = theme::theme_settings(cx);
    assert_fallbacks(&crate::ui_font(cx), expected);
    assert_fallbacks(provider.ui_font(cx), expected);
    assert_fallbacks(&crate::code_font(cx), expected);
    assert_fallbacks(provider.buffer_font(cx), expected);
}

fn missing_font_notifications(
    cx: &mut gpui::App,
) -> (std::rc::Rc<std::cell::Cell<usize>>, gpui::Subscription) {
    let count = std::rc::Rc::new(std::cell::Cell::new(0usize));
    let counted = count.clone();
    let subscription = cx.observe_global::<MissingFontChanged>(move |_| {
        counted.set(counted.get() + 1);
    });
    (count, subscription)
}

#[test]
fn default_code_font_family_constant_is_lilex() {
    assert_eq!(crate::DEFAULT_CODE_FONT_FAMILY, "Lilex");
}

#[gpui::test]
fn code_font_schema_declares_control_and_font_group_order(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    cx.update(|cx| {
        startup(cx, path);
        crate::theme_description::describe_theme_settings(cx);
    });
    cx.read(|cx| {
        let sections = yard_settings::described_sections(cx);
        let theme = sections
            .iter()
            .find(|s| s.key == "theme")
            .expect("theme section described");
        assert_eq!(
            theme.schema["properties"]["ui_font_family"]["x-yard-control"],
            "ui-font"
        );
        assert_eq!(
            theme.schema["properties"]["code_font_family"]["x-yard-control"],
            "code-font"
        );
        let groups = theme.schema["x-yard-groups"]
            .as_array()
            .expect("theme x-yard-groups array");
        let font_group = groups
            .iter()
            .find(|g| g["key"] == "font")
            .expect("font group in theme schema");
        let fields: Vec<&str> = font_group["fields"]
            .as_array()
            .expect("font group fields array")
            .iter()
            .map(|v| v.as_str().expect("field name string"))
            .collect();
        assert_eq!(
            fields,
            [
                "ui_font_family",
                "code_font_family",
                "font_fallbacks",
                "ui_font_size",
                "ui_density",
            ]
        );
    });
}

#[gpui::test]
fn unset_default_and_system_code_font_never_check_or_report_missing(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    for (name, content, expected) in [
        ("unset.json", "{}", crate::DEFAULT_CODE_FONT_FAMILY),
        (
            "explicit.json",
            r#"{"theme": {"code_font_family": "Lilex"}}"#,
            crate::DEFAULT_CODE_FONT_FAMILY,
        ),
        (
            "system.json",
            r#"{"theme": {"code_font_family": ".SystemUIFont"}}"#,
            ".SystemUIFont",
        ),
    ] {
        let path = temp.path().join(name);
        std::fs::write(&path, content).unwrap();
        let (app, fake) = fake_fonts_app(cx, &[]);
        app.update(|cx| startup(cx, path));
        app.read(|cx| {
            assert_code_font_state(cx, expected);
            assert_eq!(missing_code_font(cx), None);
        });
        app.run_until_parked();
        app.read(|cx| {
            assert_code_font_state(cx, expected);
            assert_eq!(missing_code_font(cx), None);
        });
        assert_eq!(fake.calls(), 0, "{name} must not call all_font_names");
    }
}

#[gpui::test]
fn installed_code_font_applies_and_checks_off_the_ui_thread(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": {"code_font_family": "Menlo"}}"#);
    let (app, fake) = fake_fonts_app(cx, &["IBM Plex Sans", "Lilex", "Menlo"]);
    app.update(|cx| startup(cx, path));
    assert_eq!(fake.calls(), 0);
    app.read(|cx| {
        assert_code_font_state(cx, "Menlo");
        assert_eq!(missing_code_font(cx), None);
    });

    app.run_until_parked();

    app.read(|cx| {
        assert_code_font_state(cx, "Menlo");
        assert_eq!(missing_code_font(cx), None);
    });
    assert_eq!(fake.calls(), 1);
    assert_eq!(fake.on_main_thread(), vec![false]);
}

#[gpui::test]
fn requested_code_font_applies_before_check_and_missing_falls_back_to_lilex(
    cx: &mut gpui::TestAppContext,
) {
    let temp = TempDir::new();
    let path = settings_file(&temp, r#"{"theme": {"code_font_family": "Nope Mono"}}"#);
    let (app, fake) = fake_fonts_app(cx, &["IBM Plex Sans", "Lilex", "Menlo"]);
    app.update(|cx| startup(cx, path.clone()));
    let (notified, _sub) = app.update(missing_font_notifications);

    app.read(|cx| {
        assert_code_font_state(cx, "Nope Mono");
        assert_eq!(missing_code_font(cx), None);
        assert_eq!(missing_ui_font(cx), None);
        assert_font_state(cx, DEFAULT_UI_FONT_FAMILY, 16.);
    });

    app.run_until_parked();

    app.read(|cx| {
        assert_code_font_state(cx, crate::DEFAULT_CODE_FONT_FAMILY);
        assert_eq!(missing_code_font(cx), Some("Nope Mono".into()));
        assert_eq!(missing_ui_font(cx), None);
        assert_font_state(cx, DEFAULT_UI_FONT_FAMILY, 16.);
    });
    assert_eq!(notified.get(), 1);
    assert_eq!(fake.calls(), 1);
    assert_eq!(fake.on_main_thread(), vec![false]);
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(saved["theme"]["code_font_family"], "Nope Mono");
}

#[gpui::test]
fn missing_code_font_tracks_each_state_and_clears_when_valid_again(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, "{}");
    let (app, _fake) = fake_fonts_app(cx, &["IBM Plex Sans", "Lilex", "Menlo"]);
    app.update(|cx| startup(cx, path.clone()));
    app.run_until_parked();
    app.read(|cx| {
        assert_code_font_state(cx, crate::DEFAULT_CODE_FONT_FAMILY);
        assert_eq!(missing_code_font(cx), None);
    });

    let steps = [
        (
            r#"{"theme": {"code_font_family": "Nope Mono"}}"#,
            crate::DEFAULT_CODE_FONT_FAMILY,
            Some("Nope Mono"),
        ),
        (r#"{"theme": {"code_font_family": "Menlo"}}"#, "Menlo", None),
        (
            r#"{"theme": {"code_font_family": "Still Nope"}}"#,
            crate::DEFAULT_CODE_FONT_FAMILY,
            Some("Still Nope"),
        ),
        (
            r#"{"theme": {"code_font_family": ".SystemUIFont"}}"#,
            ".SystemUIFont",
            None,
        ),
        (
            r#"{"theme": {"code_font_family": "Still Nope"}}"#,
            crate::DEFAULT_CODE_FONT_FAMILY,
            Some("Still Nope"),
        ),
        (
            r#"{"theme": {"code_font_family": "Lilex"}}"#,
            crate::DEFAULT_CODE_FONT_FAMILY,
            None,
        ),
        (
            r#"{"theme": {"code_font_family": "Still Nope"}}"#,
            crate::DEFAULT_CODE_FONT_FAMILY,
            Some("Still Nope"),
        ),
        (r#"{"theme": {}}"#, crate::DEFAULT_CODE_FONT_FAMILY, None),
    ];

    for (content, expected_family, expected_missing) in steps {
        std::fs::write(&path, content).unwrap();
        tick(&app);
        app.read(|cx| {
            assert_code_font_state(cx, expected_family);
            assert_eq!(
                missing_code_font(cx),
                expected_missing.map(SharedString::from)
            );
            assert_eq!(missing_ui_font(cx), None);
        });
    }
}

#[gpui::test]
fn missing_ui_and_code_fonts_at_the_same_time_each_keep_their_own_answer(
    cx: &mut gpui::TestAppContext,
) {
    let temp = TempDir::new();
    let path = settings_file(
        &temp,
        r#"{"theme": {"ui_font_family": "Nope Sans", "code_font_family": "Nope Mono"}}"#,
    );
    let (app, fake) = fake_fonts_app(cx, &["IBM Plex Sans", "Lilex", "Menlo"]);
    app.update(|cx| startup(cx, path.clone()));
    let (notified, _sub) = app.update(missing_font_notifications);

    app.read(|cx| {
        assert_font_state(cx, "Nope Sans", 16.);
        assert_code_font_state(cx, "Nope Mono");
        assert_eq!(missing_ui_font(cx), None);
        assert_eq!(missing_code_font(cx), None);
    });

    app.run_until_parked();

    app.read(|cx| {
        assert_font_state(cx, DEFAULT_UI_FONT_FAMILY, 16.);
        assert_code_font_state(cx, crate::DEFAULT_CODE_FONT_FAMILY);
        assert_eq!(missing_ui_font(cx), Some("Nope Sans".into()));
        assert_eq!(missing_code_font(cx), Some("Nope Mono".into()));
    });
    assert_eq!(fake.calls(), 2);
    assert_eq!(fake.on_main_thread(), vec![false, false]);
    assert!(notified.get() >= 2);

    // Fixing only code_font_family leaves missing_ui_font intact and checks only code once.
    std::fs::write(
        &path,
        r#"{"theme": {"ui_font_family": "Nope Sans", "code_font_family": "Menlo"}}"#,
    )
    .unwrap();
    tick(&app);
    assert_eq!(fake.calls(), 3);
    app.read(|cx| {
        assert_font_state(cx, DEFAULT_UI_FONT_FAMILY, 16.);
        assert_code_font_state(cx, "Menlo");
        assert_eq!(missing_ui_font(cx), Some("Nope Sans".into()));
        assert_eq!(missing_code_font(cx), None);
    });

    // Fixing ui_font_family clears it without touching code_font_family.
    std::fs::write(
        &path,
        r#"{"theme": {"ui_font_family": "Menlo", "code_font_family": "Menlo"}}"#,
    )
    .unwrap();
    tick(&app);
    assert_eq!(fake.calls(), 4);
    app.read(|cx| {
        assert_font_state(cx, "Menlo", 16.);
        assert_code_font_state(cx, "Menlo");
        assert_eq!(missing_ui_font(cx), None);
        assert_eq!(missing_code_font(cx), None);
    });
}

#[gpui::test]
fn replacing_one_pending_font_check_does_not_touch_the_other(cx: &mut gpui::TestAppContext) {
    // 1. Replace UI font check with installed Menlo while code font check is pending.
    let temp = TempDir::new();
    let path = settings_file(
        &temp,
        r#"{"theme": {"ui_font_family": "Old UI", "code_font_family": "Code Missing"}}"#,
    );
    let (app, fake) = fake_fonts_app(cx, &["IBM Plex Sans", "Lilex", "Menlo"]);
    app.update(|cx| startup(cx, path));
    app.read(|cx| {
        assert_font_state(cx, "Old UI", 16.);
        assert_code_font_state(cx, "Code Missing");
        assert_eq!(missing_ui_font(cx), None);
        assert_eq!(missing_code_font(cx), None);
        assert_eq!(fake.calls(), 0);
    });
    let write_task = app.update(|cx| {
        yard_settings::write::<ThemeSettings>(cx, "ui_font_family", serde_json::json!("Menlo"))
    });
    assert_eq!(
        settle(&app, write_task),
        yard_settings::WriteOutcome::Written
    );
    app.read(|cx| {
        assert_font_state(cx, "Menlo", 16.);
        assert_code_font_state(cx, crate::DEFAULT_CODE_FONT_FAMILY);
        assert_eq!(missing_ui_font(cx), None);
        assert_eq!(missing_code_font(cx), Some("Code Missing".into()));
    });

    // 2. Replace code font check with another missing name while UI font check is pending.
    let path = settings_file(
        &temp,
        r#"{"theme": {"ui_font_family": "UI Missing", "code_font_family": "Old Code"}}"#,
    );
    let (app, fake) = fake_fonts_app(cx, &["IBM Plex Sans", "Lilex"]);
    app.update(|cx| startup(cx, path));
    app.read(|cx| {
        assert_font_state(cx, "UI Missing", 16.);
        assert_code_font_state(cx, "Old Code");
        assert_eq!(fake.calls(), 0);
    });
    let write_task = app.update(|cx| {
        yard_settings::write::<ThemeSettings>(cx, "code_font_family", serde_json::json!("New Code"))
    });
    assert_eq!(
        settle(&app, write_task),
        yard_settings::WriteOutcome::Written
    );
    app.read(|cx| {
        assert_font_state(cx, DEFAULT_UI_FONT_FAMILY, 16.);
        assert_code_font_state(cx, crate::DEFAULT_CODE_FONT_FAMILY);
        assert_eq!(missing_ui_font(cx), Some("UI Missing".into()));
        assert_eq!(missing_code_font(cx), Some("New Code".into()));
    });
}

#[gpui::test]
fn font_fallbacks_apply_to_both_faces_in_order_and_never_start_a_check(
    cx: &mut gpui::TestAppContext,
) {
    let temp = TempDir::new();
    let path = settings_file(&temp, "{}");
    let (app, fake) = fake_fonts_app(cx, &["IBM Plex Sans", "Lilex", "Menlo"]);
    app.update(|cx| startup(cx, path.clone()));
    app.run_until_parked();
    assert_eq!(fake.calls(), 0);
    app.read(|cx| assert_both_fallbacks(cx, None));

    // Explicit empty list stays None.
    std::fs::write(&path, r#"{"theme": {"font_fallbacks": []}}"#).unwrap();
    tick(&app);
    assert_eq!(fake.calls(), 0);
    app.read(|cx| assert_both_fallbacks(cx, None));

    // Ordered list applies to both faces even with unknown names, without calling all_font_names.
    std::fs::write(
        &path,
        r#"{"theme": {"font_fallbacks": ["Noto Sans CJK SC", "No Such Font", "Apple Color Emoji"]}}"#,
    )
    .unwrap();
    tick(&app);
    assert_eq!(fake.calls(), 0);
    let expected = ["Noto Sans CJK SC", "No Such Font", "Apple Color Emoji"];
    app.read(|cx| {
        assert_both_fallbacks(cx, Some(&expected));
        assert_eq!(missing_ui_font(cx), None);
        assert_eq!(missing_code_font(cx), None);
    });

    // Reordering applies at once without checking.
    std::fs::write(
        &path,
        r#"{"theme": {"font_fallbacks": ["Apple Color Emoji", "Noto Sans CJK SC"]}}"#,
    )
    .unwrap();
    tick(&app);
    assert_eq!(fake.calls(), 0);
    let reordered = ["Apple Color Emoji", "Noto Sans CJK SC"];
    app.read(|cx| assert_both_fallbacks(cx, Some(&reordered)));

    // Missing UI and code fonts both keep the fallbacks after falling back to defaults.
    std::fs::write(
        &path,
        r#"{"theme": {
            "ui_font_family": "Nope Sans",
            "code_font_family": "Nope Mono",
            "font_fallbacks": ["Apple Color Emoji", "Noto Sans CJK SC"]
        }}"#,
    )
    .unwrap();
    tick(&app);
    assert_eq!(fake.calls(), 2);
    app.read(|cx| {
        assert_font_state(cx, DEFAULT_UI_FONT_FAMILY, 16.);
        assert_code_font_state(cx, crate::DEFAULT_CODE_FONT_FAMILY);
        assert_eq!(missing_ui_font(cx), Some("Nope Sans".into()));
        assert_eq!(missing_code_font(cx), Some("Nope Mono".into()));
        assert_both_fallbacks(cx, Some(&reordered));
    });

    // Updating fallbacks on fallen-back faces applies without re-checking.
    std::fs::write(
        &path,
        r#"{"theme": {
            "ui_font_family": "Nope Sans",
            "code_font_family": "Nope Mono",
            "font_fallbacks": ["Fallback Three"]
        }}"#,
    )
    .unwrap();
    tick(&app);
    assert_eq!(fake.calls(), 2);
    app.read(|cx| {
        assert_font_state(cx, DEFAULT_UI_FONT_FAMILY, 16.);
        assert_code_font_state(cx, crate::DEFAULT_CODE_FONT_FAMILY);
        assert_both_fallbacks(cx, Some(&["Fallback Three"]));
    });

    // Clearing fallbacks back to empty returns None on both faces without re-checking.
    std::fs::write(
        &path,
        r#"{"theme": {
            "ui_font_family": "Nope Sans",
            "code_font_family": "Nope Mono",
            "font_fallbacks": []
        }}"#,
    )
    .unwrap();
    tick(&app);
    assert_eq!(fake.calls(), 2);
    app.read(|cx| {
        assert_font_state(cx, DEFAULT_UI_FONT_FAMILY, 16.);
        assert_code_font_state(cx, crate::DEFAULT_CODE_FONT_FAMILY);
        assert_both_fallbacks(cx, None);
    });
}

#[gpui::test]
fn buffer_font_size_follows_ui_font_size_at_16_20_and_6(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    let path = settings_file(&temp, "{}");
    let (app, _fake) = fake_fonts_app(cx, &["IBM Plex Sans", "Lilex"]);
    app.update(|cx| startup(cx, path.clone()));

    app.read(|cx| {
        assert_eq!(crate::ui_font_size(cx), gpui::px(16.));
        assert_eq!(
            theme::theme_settings(cx).buffer_font_size(cx),
            gpui::px(15.)
        );
    });

    for (configured, expected_ui, expected_code) in [
        (20., 20., 20. * 15. / 16.),
        (6., 6., 6. * 15. / 16.),
        (2., 6., 6. * 15. / 16.),
        (16., 16., 15.),
    ] {
        std::fs::write(
            &path,
            format!(r#"{{"theme": {{"ui_font_size": {configured}}}}}"#),
        )
        .unwrap();
        tick(&app);
        app.read(|cx| {
            assert_eq!(crate::ui_font_size(cx), gpui::px(expected_ui));
            assert_eq!(
                theme::theme_settings(cx).buffer_font_size(cx),
                gpui::px(expected_code),
                "buffer_font_size at ui_font_size={configured}"
            );
        });
    }
}

#[gpui::test]
fn unrelated_changes_do_not_recheck_code_font(cx: &mut gpui::TestAppContext) {
    let temp = TempDir::new();
    for (family, expected_family, expected_missing) in [
        ("Menlo", "Menlo", None),
        (
            "Nope Mono",
            crate::DEFAULT_CODE_FONT_FAMILY,
            Some("Nope Mono".into()),
        ),
    ] {
        let path = settings_file(
            &temp,
            &format!(
                r#"{{"theme": {{"code_font_family": "{family}", "ui_font_size": 16, "mode": "light", "ui_density": "default"}}}}"#
            ),
        );
        let (app, fake) = fake_fonts_app(cx, &["IBM Plex Sans", "Lilex", "Menlo"]);
        app.update(|cx| startup(cx, path.clone()));
        app.run_until_parked();
        assert_eq!(fake.calls(), 1);
        app.read(|cx| {
            assert_code_font_state(cx, expected_family);
            assert_eq!(missing_code_font(cx), expected_missing);
        });

        for update in [
            format!(
                r#"{{"theme": {{"code_font_family": "{family}", "ui_font_size": 22, "mode": "light", "ui_density": "default"}}}}"#
            ),
            format!(
                r#"{{"theme": {{"code_font_family": "{family}", "ui_font_size": 22, "mode": "dark", "ui_density": "default"}}}}"#
            ),
            format!(
                r#"{{"theme": {{"code_font_family": "{family}", "ui_font_size": 22, "mode": "dark", "ui_density": "compact"}}}}"#
            ),
            format!(
                r#"{{"theme": {{"code_font_family": "{family}", "ui_font_size": 22, "mode": "dark", "ui_density": "compact", "font_fallbacks": ["Apple Color Emoji"]}}}}"#
            ),
        ] {
            std::fs::write(&path, update).unwrap();
            tick(&app);
            assert_eq!(fake.calls(), 1);
            app.read(|cx| {
                assert_code_font_state(cx, expected_family);
                assert_eq!(missing_code_font(cx), expected_missing);
            });
        }
    }
}
