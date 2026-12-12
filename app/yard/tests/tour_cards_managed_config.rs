#![cfg(feature = "dev")]

//! Coder wiring: add `examples/managed_config_tour`, optional dev dependency in yard,
//! and exactly one (`managed_config_tour`, managed_config_tour::init) in dev/review.rs.
//! Add MANAGED_CONFIG_TOUR to tour_cards_support::ALL_TOUR_ENV_VARS.
//! Ship policies/locked.json, policies/invalid.json, policies/updates.json and README runs
//! with the product-derived POLICY_FILE variable and a fresh product HOME.
//! Fixtures: locked = ThemeMode dark + ProxyUrl http://managed-tour-proxy.internal:8473;
//! invalid = ThemeMode INVALID_TOUR_VALUE + UNKNOWN_TOUR_NAME_CANARY + valid ProxyUrl
//! and AutomaticUpdates false; updates = AutomaticUpdates false.
//! All card selectors use managed-config-tour; controls are open-settings and try-change.
//! The invalid case shows known refused names and unknown counts only, never raw input.

mod tour_cards_support;

use std::{fs, path::PathBuf, sync::OnceLock};
use tour_cards_support::window_bars_support::click;
use tour_cards_support::{BootedTour, TourSpec, lock_tests, verify_tour_card_template_with_env};
use yard_test::{Trace, capture_logs_on_all_threads};

const ENV: &str = "MANAGED_CONFIG_TOUR";
const EXT: &str = "managed_config_tour";
const PREFIX: &str = "managed-config-tour";
const CARD: &str = "managed-config-tour-card";
const OPEN: &str = "managed-config-tour-open-settings";
const CHANGE: &str = "managed-config-tour-try-change";
const PROXY: &str = "http://managed-tour-proxy.internal:8473";

fn extensions() -> &'static [(&'static str, yard_app::Init)] {
    static EXTENSIONS: OnceLock<Vec<(&'static str, yard_app::Init)>> = OnceLock::new();
    EXTENSIONS.get_or_init(|| {
        let mut found: Vec<_> = yard::dev::extensions()
            .into_iter()
            .filter(|(name, _)| *name == EXT)
            .collect();
        assert_eq!(
            found.len(),
            1,
            "missing examples/managed_config_tour and its dev/review.rs registration"
        );
        found.push(("settings_editor", settings_editor::init));
        found
    })
}

fn spec(case: &'static str) -> TourSpec {
    let spec = TourSpec::simple(EXT, PREFIX, ENV, case, extensions())
        .with_expected_titles(&["Managed configuration"]);
    if case == "locked" {
        spec.with_control_selectors(&[OPEN, CHANGE])
    } else {
        spec.without_buttons()
    }
}

struct Environment(Vec<(String, Option<std::ffi::OsString>)>);
impl Environment {
    fn set() -> Self {
        Self(Vec::new())
    }
    fn put(&mut self, key: String, value: Option<&std::ffi::OsStr>) {
        self.0.push((key.clone(), std::env::var_os(&key)));
        // SAFETY: every test holds lock_tests, and mutation precedes startup.
        unsafe {
            match value {
                Some(v) => std::env::set_var(key, v),
                None => std::env::remove_var(key),
            }
        }
    }
}
impl Drop for Environment {
    fn drop(&mut self) {
        // SAFETY: application quit and lock_tests still held.
        unsafe {
            for (key, value) in self.0.drain(..).rev() {
                match value {
                    Some(v) => std::env::set_var(key, v),
                    None => std::env::remove_var(key),
                }
            }
        }
    }
}

fn fixture(case: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/managed_config_tour/policies")
        .join(format!("{case}.json"))
}

fn environment(case: Option<&str>) -> Environment {
    let mut env = Environment::set();
    env.put(ENV.into(), None);
    let variable = format!(
        "{}_POLICY_FILE",
        yard::startup::application().product.environment_prefix()
    );
    let path = case
        .filter(|case| ["locked", "invalid", "updates"].contains(case))
        .map(fixture);
    if let Some(path) = &path {
        assert!(path.is_file(), "coder must add {}", path.display());
        let file: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        let policies = &file["policies"];
        match case.unwrap() {
            "locked" => {
                assert_eq!(policies["ThemeMode"], "dark");
                assert_eq!(policies["ProxyUrl"], PROXY);
            }
            "invalid" => {
                assert_eq!(policies["ThemeMode"], "INVALID_TOUR_VALUE");
                assert!(policies.get("UNKNOWN_TOUR_NAME_CANARY").is_some());
                assert_eq!(policies["ProxyUrl"], PROXY);
                assert_eq!(policies["AutomaticUpdates"], false);
            }
            "updates" => assert_eq!(policies["AutomaticUpdates"], false),
            _ => unreachable!(),
        }
    }
    env.put(variable, path.as_deref().map(std::path::Path::as_os_str));
    env
}

fn open(case: Option<&str>) -> BootedTour {
    let _env = tour_cards_support::EnvGuard::set_with_extra(case.map(|case| (ENV, case)), &[]);
    let text =
        std::sync::Arc::new(tour_cards_support::window_bars_support::TextRecorder::default());
    let mut cx = gpui::TestAppContext::build_with_text_system(
        gpui::TestDispatcher::new(0),
        None,
        text.clone(),
    );
    let mut application = yard::startup::application();
    // A configured updater makes absence of update-check meaningful in the updates case.
    if case == Some("updates") {
        application.update_url = "http://127.0.0.1:9/managed-tour-update-trap";
    }
    let mut builder = yard_test::TestApp::builder()
        .application(application)
        .menus(tour_cards_support::no_menus)
        .settings(serde_json::json!({"theme": {"mode": "light"}, "updates": {"automatic": true}}));
    for &(name, init) in extensions() {
        builder = builder.extension(name, init);
    }
    let app = builder.boot(&mut cx);
    tour_cards_support::window_bars_support::resize(app.window().into(), &mut cx, 1100., 850.);
    BootedTour { cx, app, text }
}

fn press(tour: &mut BootedTour, selector: &'static str) {
    click(&mut tour.visual(), selector);
    tour.cx.run_until_parked();
    tour.redraw();
}

fn quit(tour: &mut BootedTour) {
    tour.cx.quit();
    tour.cx.run_until_parked();
}

fn private(trace: &Trace) {
    // Check every editor/tour target in both log channels, including span fields.
    let output = format!(
        "{:?}{:?}{:?}",
        trace
            .groups()
            .into_iter()
            .filter(|g| g.target.starts_with(EXT) || g.target.starts_with("settings_editor"))
            .collect::<Vec<_>>(),
        trace
            .lines()
            .into_iter()
            .filter(|g| g.target.starts_with(EXT) || g.target.starts_with("settings_editor"))
            .collect::<Vec<_>>(),
        trace
            .records()
            .into_iter()
            .filter(|g| g.target.starts_with(EXT) || g.target.starts_with("settings_editor"))
            .collect::<Vec<_>>()
    );
    for forbidden in [
        PROXY,
        "dark",
        "false",
        "managed-tour-proxy.internal",
        "8473",
        "INVALID_TOUR_VALUE",
        "UNKNOWN_TOUR_NAME_CANARY",
        "policies/locked.json",
        "policies/invalid.json",
        "policies/updates.json",
    ] {
        assert!(!output.contains(forbidden), "log leaked {forbidden}");
    }
    for case in ["locked", "invalid", "updates"] {
        assert!(!output.contains(&fixture(case).to_string_lossy().to_string()));
    }
    trace.assert_no_errors();
}

#[test]
fn unset_is_inert_and_unknown_warns_without_drawing_or_logging_the_input() {
    let _lock = lock_tests();
    for case in [None, Some("UNKNOWN_CASE_PRIVATE_CANARY")] {
        let _env = environment(case);
        capture_logs_on_all_threads(|trace| {
            let mut tour = open(case);
            assert!(tour.visual().debug_bounds(CARD).is_none());
            let warnings: Vec<_> = trace
                .lines()
                .into_iter()
                .filter(|line| line.target.starts_with(EXT) && line.level == tracing::Level::WARN)
                .collect();
            let diagnostics: Vec<_> = trace
                .records()
                .into_iter()
                .filter(|line| line.target.starts_with(EXT) && line.level == log::Level::Warn)
                .collect();
            assert_eq!(!warnings.is_empty(), case.is_some());
            assert_eq!(!diagnostics.is_empty(), case.is_some());
            if case.is_none() {
                assert!(
                    !trace
                        .groups()
                        .iter()
                        .any(|group| group.target.starts_with(EXT))
                );
            }
            assert!(
                !format!("{:?}{:?}", trace.lines(), trace.records())
                    .contains("UNKNOWN_CASE_PRIVATE_CANARY")
            );
            private(trace);
            quit(&mut tour);
        });
    }
}

#[test]
fn each_case_uses_the_shared_card_template() {
    let _lock = lock_tests();
    for case in ["locked", "invalid", "updates"] {
        // Check registration before fixture existence, so the first red is the missing wiring.
        let spec = spec(case);
        let _env = environment(Some(case));
        verify_tour_card_template_with_env(spec, case);
    }
}

#[test]
fn locked_opens_editor_and_shows_real_refused_change() {
    let _lock = lock_tests();
    extensions();
    let _env = environment(Some("locked"));
    capture_logs_on_all_threads(|trace| {
        let mut tour = open(Some("locked"));
        let text = tour.shaped_lines().join("\n");
        assert!(
            text.contains("Managed configuration") && text.contains("dark") && text.contains(PROXY),
            "{text}"
        );
        let before = fs::read(tour.app.paths().settings_file()).unwrap();
        press(&mut tour, CHANGE);
        let text = tour.shaped_lines().join("\n");
        assert!(
            text.contains("Managed by your organization"),
            "refused change shows its reason: {text}"
        );
        assert_eq!(fs::read(tour.app.paths().settings_file()).unwrap(), before);
        assert!(
            trace
                .lines()
                .iter()
                .any(|line| line.level == tracing::Level::INFO
                    && (line.target.starts_with(EXT) || line.target.starts_with("yard_settings"))
                    && (line.message.contains("refus")
                        || line.fields.values().any(|v| v.contains("managed"))))
        );
        press(&mut tour, OPEN);
        assert!(
            tour.visual()
                .update(|window, cx| yard_shell::has_modal(window, cx))
        );
        assert!(tour.visual().debug_bounds("section:theme").is_some());
        private(trace);
        quit(&mut tour);
    });
}

#[test]
fn invalid_lists_known_refusal_and_unknown_count_while_applying_the_rest() {
    let _lock = lock_tests();
    extensions();
    let _env = environment(Some("invalid"));
    capture_logs_on_all_threads(|trace| {
        let mut tour = open(Some("invalid"));
        let text = tour.shaped_lines().join("\n");
        assert!(
            text.contains("ThemeMode") && text.to_lowercase().contains("refus"),
            "{text}"
        );
        assert!(
            text.to_lowercase().contains("unknown") && text.contains('1'),
            "{text}"
        );
        assert!(!text.contains("UNKNOWN_TOUR_NAME_CANARY") && !text.contains("INVALID_TOUR_VALUE"));
        assert!(
            text.contains("ProxyUrl") && text.contains("AutomaticUpdates"),
            "applied rest: {text}"
        );
        private(trace);
        quit(&mut tour);
    });
}

#[test]
fn updates_off_by_policy_does_not_start_updater() {
    let _lock = lock_tests();
    extensions();
    let _env = environment(Some("updates"));
    capture_logs_on_all_threads(|trace| {
        let mut tour = open(Some("updates"));
        let text = tour.shaped_lines().join("\n").to_lowercase();
        assert!(
            text.contains("policy") && text.contains("off") && text.contains("not start"),
            "{text}"
        );
        tour.cx
            .executor()
            .advance_clock(std::time::Duration::from_secs(5));
        tour.cx.run_until_parked();
        assert!(
            !trace
                .groups()
                .iter()
                .any(|group| group.name == "update-check")
        );
        private(trace);
        quit(&mut tour);
    });
}

#[test]
fn editor_and_tour_logs_are_private_over_twenty_runs() {
    let _lock = lock_tests();
    extensions();
    for _ in 0..20 {
        for case in ["locked", "invalid", "updates"] {
            let _env = environment(Some(case));
            capture_logs_on_all_threads(|trace| {
                let mut tour = open(Some(case));
                if case == "locked" {
                    press(&mut tour, CHANGE);
                    press(&mut tour, OPEN);
                }
                private(trace);
                quit(&mut tour);
            });
        }
    }
}

fn localized_updates_help(locale: &str) -> String {
    let root =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../extensions/settings_editor/locales");
    let catalog = |locale: &str| -> serde_json::Value {
        serde_json::from_slice(&fs::read(root.join(format!("{locale}.json"))).unwrap()).unwrap()
    };
    let en = catalog("en");
    let translated = catalog(locale);
    let help = translated["help.updates.automatic"]
        .as_str()
        .filter(|help| !help.trim().is_empty())
        .expect("updates.automatic must have non-empty localized help");
    assert_ne!(
        help, "User preference, overridden by the startup policy snapshot when managed.",
        "row help must not fall back to the struct doc comment"
    );
    if locale == "vi" {
        assert_ne!(
            Some(help),
            en["help.updates.automatic"].as_str(),
            "Vietnamese help must be translated"
        );
    }
    help.to_owned()
}

fn open_updates_editor(tour: &mut BootedTour, locale: &str, automatic: bool) -> &'static str {
    let (section_title, row_title) = match locale {
        "en" => ("Updates", "Automatic updates"),
        "vi" => ("Cập nhật", "Tự động cập nhật"),
        _ => panic!("unsupported test locale"),
    };
    tour.app.write_settings(
        &mut tour.cx,
        serde_json::json!({
            "language": {"locale": locale}, "updates": {"automatic": automatic}
        }),
    );
    tour.visual().dispatch_action(settings_editor::Open);
    tour.redraw();
    assert!(
        tour.visual().debug_bounds("section:updates").is_some(),
        "real startup must expose updates in the settings editor"
    );
    press(tour, "section:updates");
    let lines = tour.shaped_lines();
    assert!(lines.iter().any(|line| line == section_title), "{lines:?}");
    assert!(lines.iter().any(|line| line == row_title), "{lines:?}");
    assert!(
        lines.iter().all(|line| line
            != "User preference, overridden by the startup policy snapshot when managed."),
        "the struct doc comment must not be shown as a title or help: {lines:?}"
    );
    row_title
}

#[test]
fn updates_policy_row_is_off_managed_and_has_no_edit_or_reset() {
    let _lock = lock_tests();
    let _env = environment(Some("updates"));
    for (locale, message) in [
        ("en", "Managed by your organization"),
        ("vi", "Được quản lý bởi tổ chức của bạn"),
    ] {
        let mut tour = open(Some("updates"));
        let row_title = open_updates_editor(&mut tour, locale, true);
        let lines = tour.shaped_lines();
        assert!(lines.iter().any(|line| line == "false"), "{lines:?}");
        assert!(lines.iter().any(|line| line == message), "{lines:?}");
        let mut visual = tour.visual();
        assert!(visual.debug_bounds("managed:updates.automatic").is_some());
        assert!(visual.debug_bounds("field:updates.automatic").is_none());
        assert!(visual.debug_bounds("reset:updates.automatic").is_none());
        let tree = visual
            .update(|window, cx| settings_editor::debug_a11y_snapshot(window, cx))
            .expect("current editor semantics");
        let row = tree
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some(row_title))
            .expect("localized Automatic updates row semantics");
        assert_eq!(row.1.value(), Some("false"));
        assert_eq!(row.1.description(), Some(message));
        quit(&mut tour);
    }
}

#[test]
fn updates_row_without_policy_is_editable_and_resettable() {
    let _lock = lock_tests();
    let _env = environment(None);
    for locale in ["en", "vi"] {
        let mut tour = open(None);
        let help = localized_updates_help(locale);
        open_updates_editor(&mut tour, locale, false);
        let lines = tour.shaped_lines();
        assert!(
            lines.iter().any(|line| line == &help),
            "localized updates help must be rendered for this row: {lines:?}"
        );
        assert!(
            tour.visual()
                .debug_bounds("managed:updates.automatic")
                .is_none()
        );
        assert!(
            tour.visual()
                .debug_bounds("field:updates.automatic")
                .is_some()
        );
        assert!(
            tour.visual()
                .debug_bounds("reset:updates.automatic")
                .is_some()
        );
        press(&mut tour, "reset:updates.automatic");
        let value = |tour: &BootedTour| {
            let saved: serde_json::Value =
                serde_json::from_slice(&fs::read(tour.app.paths().settings_file()).unwrap())
                    .unwrap();
            saved["updates"]["automatic"].as_bool().unwrap_or(true)
        };
        assert!(value(&tour));
        press(&mut tour, "field:updates.automatic");
        assert!(!value(&tour));
        quit(&mut tour);
    }
}
