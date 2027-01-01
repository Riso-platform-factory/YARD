use gpui::{TestAppContext, WindowAppearance};
use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_shell::ToggleThemeMode;
use yard_test::TestApp;
use yard_ui::{
    active_theme, choose_theme, load_user_themes, set_window_appearance_adapter_for_test,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-toggle-mode-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // Best-effort cleanup of the test temporary directory.
        fs::remove_dir_all(&self.0).ok();
    }
}

fn read_settings(app: &TestApp) -> Value {
    serde_json::from_slice(&fs::read(app.paths().settings_file()).unwrap()).unwrap()
}

#[gpui::test]
fn toggle_theme_mode_flips_explicit_and_system_modes_preserving_theme_names(
    cx: &mut TestAppContext,
) {
    let app = TestApp::builder()
        .settings(json!({
            "theme": {
                "mode": "dark",
                "dark": "One Dark",
                "light": "One Light"
            }
        }))
        .boot(cx);
    let mut visual = app.visual(cx);
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));

    // Explicit dark -> light.
    visual.dispatch_action(ToggleThemeMode);
    cx.run_until_parked();
    assert_eq!(
        read_settings(&app)["theme"],
        json!({"mode": "light", "dark": "One Dark", "light": "One Light"})
    );
    cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));

    // Explicit light -> dark.
    visual.dispatch_action(ToggleThemeMode);
    cx.run_until_parked();
    assert_eq!(
        read_settings(&app)["theme"],
        json!({"mode": "dark", "dark": "One Dark", "light": "One Light"})
    );
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));

    // System showing light (test platform default) -> dark.
    app.write_settings(
        cx,
        json!({"theme": {"mode": "system", "dark": "One Dark", "light": "One Light"}}),
    );
    cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));
    visual.dispatch_action(ToggleThemeMode);
    cx.run_until_parked();
    assert_eq!(
        read_settings(&app)["theme"],
        json!({"mode": "dark", "dark": "One Dark", "light": "One Light"})
    );
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));

    // System showing dark -> light.
    let mut dark_cx = cx.new_app();
    dark_cx.update(|cx| {
        set_window_appearance_adapter_for_test(cx, |_, _| {}, |_| WindowAppearance::Dark);
    });
    let dark_app = TestApp::builder()
        .settings(json!({"theme": {"mode": "system", "dark": "One Dark", "light": "One Light"}}))
        .boot(&mut dark_cx);
    let mut dark_visual = dark_app.visual(&dark_cx);
    dark_cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
    dark_visual.dispatch_action(ToggleThemeMode);
    dark_cx.run_until_parked();
    assert_eq!(
        read_settings(&dark_app)["theme"],
        json!({"mode": "light", "dark": "One Dark", "light": "One Light"})
    );
    dark_cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));
}

#[gpui::test]
fn toggle_theme_mode_twice_before_save_returns_to_original_mode(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .settings(json!({
            "theme": {
                "mode": "dark",
                "dark": "One Dark",
                "light": "One Light"
            }
        }))
        .boot(cx);
    let mut visual = app.visual(cx);
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));

    visual.update(|window, cx| {
        window.dispatch_action(Box::new(ToggleThemeMode), cx);
        window.dispatch_action(Box::new(ToggleThemeMode), cx);
    });
    cx.run_until_parked();

    assert_eq!(
        read_settings(&app)["theme"],
        json!({"mode": "dark", "dark": "One Dark", "light": "One Light"})
    );
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
}

#[gpui::test]
fn choose_theme_then_toggle_mode_immediately_keeps_chosen_name_and_flips_mode(
    cx: &mut TestAppContext,
) {
    let temp = TempDir::new();
    let themes_dir = temp.0.join("themes");
    fs::create_dir_all(&themes_dir).unwrap();
    fs::write(
        themes_dir.join("late.json"),
        r##"{
            "name": "Late Family",
            "author": "yard tests",
            "themes": [
                {"name": "One Late", "appearance": "light", "style": {"background": "#eeddccff"}}
            ]
        }"##,
    )
    .unwrap();

    let app = TestApp::builder()
        .settings(json!({
            "theme": {
                "mode": "dark",
                "dark": "One Dark",
                "light": "One Light"
            }
        }))
        .boot(cx);
    cx.update(|cx| {
        assert_eq!(load_user_themes(cx, &themes_dir), 1);
    });
    let mut visual = app.visual(cx);
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));

    visual.update(|window, cx| {
        choose_theme(cx, "One Late");
        window.dispatch_action(Box::new(ToggleThemeMode), cx);
    });
    cx.run_until_parked();

    assert_eq!(
        read_settings(&app)["theme"],
        json!({"mode": "dark", "dark": "One Dark", "light": "One Late"})
    );
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
}

#[gpui::test]
fn toggle_theme_mode_has_no_default_key_and_is_not_in_any_menu(cx: &mut TestAppContext) {
    let application = yard::startup::application();
    let mut builder = TestApp::builder().application(application);
    for &(name, init) in yard::startup::EXTENSIONS {
        builder = builder.extension(name, init);
    }
    cx.update(yard::menus::register_catalogs);
    let app = builder.menus(yard::menus::menus).boot(cx);
    let mut visual = app.visual(cx);

    cx.read(|cx| {
        let bindings = cx.key_bindings();
        let bindings = bindings.borrow();
        assert_eq!(
            bindings.bindings_for_action(&ToggleThemeMode).count(),
            0,
            "ToggleThemeMode must have no default key binding"
        );
        let menus = cx.get_menus().expect("menus registered");
        for menu in menus {
            for item in menu.items {
                if let gpui::MenuItem::Action { action, .. } = item {
                    assert_ne!(
                        action.name(),
                        "yard::ToggleThemeMode",
                        "ToggleThemeMode must be command palette only, not in menu {}",
                        menu.name
                    );
                }
            }
        }
    });

    assert!(
        visual
            .update(|window, cx| window.available_actions(cx))
            .iter()
            .any(|action| action.name() == "yard::ToggleThemeMode"),
        "ToggleThemeMode must be available to the command palette"
    );
}
