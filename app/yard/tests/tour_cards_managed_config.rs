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
    app.visual(&cx)
        .update(yard_ui::debug_enable_production_a11y);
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
fn placed_card_main_landmark_uses_the_card_title() {
    let _lock = lock_tests();
    let _env = environment(Some("locked"));
    // TODO(a11y-test-activation): This checks a render snapshot. Call
    // VisualTestContext::simulate_accessibility_activation and check yard-body's
    // label in the last frame via Window::last_a11y_tree_update (gpui/src/window/a11y.rs).
    // https://github.com/Riso-platform-factory/YARD/issues/49
    let shell: String = include_str!("../../../crates/yard_shell/src/shell.rs")
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    assert!(shell.contains(".role(Role::Main)"));
    assert!(shell.contains("(None,Some(root))=>body.aria_label(tab_title(&root,cx).0)"));
    capture_logs_on_all_threads(|trace| {
        let mut tour = open(Some("locked"));
        assert!(
            tour.shaped_lines()
                .iter()
                .any(|line| line == "Managed configuration")
        );
        let label = tour
            .visual()
            .update(|window, _| yard_shell::debug_main_landmark_label(window));
        quit(&mut tour);
        assert_eq!(
            label.as_deref(),
            Some("Managed configuration"),
            "the real Main builder must receive the card title"
        );
        assert!(
            !format!("{:?}{:?}", trace.lines(), trace.groups()).contains("Managed configuration"),
            "the lifecycle trace must not expose the card title"
        );
    });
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
                .read(yard_shell::open_pages)
                .contains(&"settings_editor.settings".to_owned())
        );
        assert!(
            tour.visual()
                .debug_bounds("settings-nav:appearance")
                .is_some()
        );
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
        tour.visual().debug_bounds("settings-nav:general").is_some(),
        "real startup must expose updates in the settings editor"
    );
    press(tour, "settings-nav:general");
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
        let expected_value = if locale == "vi" { "Tắt" } else { "Off" };
        let lines = tour.shaped_lines();
        assert!(lines.iter().any(|line| line == expected_value), "{lines:?}");
        assert!(lines.iter().any(|line| line == message), "{lines:?}");
        let mut visual = tour.visual();
        assert!(visual.debug_bounds("managed:updates.automatic").is_some());
        assert!(visual.debug_bounds("field:updates.automatic").is_none());
        assert!(visual.debug_bounds("reset:updates.automatic").is_none());
        let tree = visual
            .update(yard_ui::debug_take_production_a11y_updates)
            .pop()
            .expect("production editor semantics");
        let mut by_id = std::collections::HashMap::with_capacity(tree.nodes.len());
        for (id, node) in &tree.nodes {
            assert!(
                by_id.insert(*id, node).is_none(),
                "duplicate node id {id:?} in production accessibility recording"
            );
        }
        let (row_id, row) = tree
            .nodes
            .iter()
            .find(|(_, node)| {
                node.role() == gpui::accesskit::Role::Group && node.label() == Some(row_title)
            })
            .expect("localized Automatic updates row semantics");
        assert_eq!(row.description(), Some(message));
        assert_eq!(
            row.value(),
            None,
            "managed Group row must have no value (the value belongs on its Label child)"
        );
        // GPUI assembles the parent link outside the headless producer recording.
        let child_id = managed_value_id(*row_id);
        assert_ne!(child_id, *row_id, "managed Group row must not own itself");
        let child = by_id
            .get(&child_id)
            .expect("managed row Label child in snapshot");
        assert_eq!(child.role(), gpui::accesskit::Role::Label);
        assert_eq!(child.value(), Some(expected_value));
        assert!(
            child.children().is_empty(),
            "managed Label child must carry its value directly without children"
        );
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

// Regression tests from the macOS live tour. Keep the earlier raw-value
// assertions above unchanged: they document the behavior being replaced.
fn assert_single_policy_warning(unreadable: bool) {
    let _lock = lock_tests();
    let mut env = environment(Some("invalid"));
    if unreadable {
        // Reading a directory is an actual file-read failure on every host;
        // chmod would not reliably fail when tests run as an administrator.
        env.put(
            format!(
                "{}_POLICY_FILE",
                yard::startup::application().product.environment_prefix()
            ),
            Some(fixture("invalid").parent().unwrap().as_os_str()),
        );
    }
    let expected = if unreadable {
        "managed-config-load outcome=unreadable accepted=0"
    } else {
        "managed-config-load outcome=entries-refused accepted=2 refused=2"
    };
    let mut failures = Vec::new();
    for run in 0..20 {
        capture_logs_on_all_threads(|trace| {
            let mut tour = open(None);
            let group = trace
                .group("managed-config-load")
                .expect("startup policy load");
            assert_eq!(group.fields.get("source").map(String::as_str), Some("file"));
            let warnings: Vec<_> = trace
                .lines_in(&group)
                .into_iter()
                .filter(|line| line.level == tracing::Level::WARN)
                .collect();
            let diagnostics: Vec<_> = trace
                .records()
                .into_iter()
                .filter(|line| {
                    line.target.starts_with("yard_settings") && line.level == log::Level::Warn
                })
                .collect();
            assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
            assert_eq!(diagnostics[0].message, expected);
            // Include all policy span fields, events and diagnostics in redaction checks.
            let output = format!("{:?}{:?}{diagnostics:?}", group, trace.lines_in(&group));
            for secret in [
                PROXY,
                "managed-tour-proxy.internal",
                "8473",
                "INVALID_TOUR_VALUE",
                "UNKNOWN_TOUR_NAME_CANARY",
                "false",
                "policies/invalid.json",
            ] {
                assert!(
                    !output.contains(secret),
                    "policy output leaked {secret}: {output}"
                );
            }
            // yard_test captures the two channels separately. The live lifecycle
            // logger also displays diagnostic WARNs in the entered group, so
            // count their projection alongside explicit tracing WARNs. Startup
            // performs exactly one policy load within this capture.
            let lifecycle_warnings = warnings.len() + diagnostics.len();
            if lifecycle_warnings != 1 {
                failures.push(format!(
                    "run {run}: expected one WARN in managed-config-load, got {lifecycle_warnings}: tracing={warnings:?}, diagnostics={diagnostics:?}"
                ));
            }
            quit(&mut tour);
        });
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn refused_file_has_one_lifecycle_and_one_diagnostic_warning() {
    assert_single_policy_warning(false);
}

#[test]
fn unreadable_file_has_one_lifecycle_and_one_diagnostic_warning() {
    assert_single_policy_warning(true);
}

fn check_readable_managed_value(
    tour: &mut BootedTour,
    title: &str,
    expected: &str,
    failures: &mut Vec<String>,
) {
    let lines = tour.shaped_lines();
    // Match the value beside this row's title; a sibling (for example the
    // editable theme.dark row titled "Dark") must not satisfy the assertion.
    if !lines
        .windows(2)
        .any(|pair| pair[0] == title && pair[1] == expected)
    {
        failures.push(format!(
            "{title}: visible value must be {expected:?}, got {lines:?}"
        ));
    }
    let tree = tour
        .visual()
        .update(yard_ui::debug_take_production_a11y_updates)
        .pop()
        .expect("production managed editor semantics");
    let mut by_id = std::collections::HashMap::with_capacity(tree.nodes.len());
    for (id, node) in &tree.nodes {
        assert!(
            by_id.insert(*id, node).is_none(),
            "duplicate node id {id:?} in production accessibility recording"
        );
    }
    let (row_id, row) = tree
        .nodes
        .iter()
        .find(|(_, node)| {
            node.role() == gpui::accesskit::Role::Group && node.label() == Some(title)
        })
        .expect("localized managed row");
    if row.value().is_some() {
        failures.push(format!(
            "{title}: managed Group row must have no value, got {:?}",
            row.value()
        ));
    }
    // GPUI assembles parent links outside the headless recording (YARD#82).
    // Inspect the value child using the identity used by the producer.
    let child_id = managed_value_id(*row_id);
    assert_ne!(child_id, *row_id, "{title}: cycle at {child_id:?}");
    let child = by_id
        .get(&child_id)
        .unwrap_or_else(|| panic!("{title}: missing child node {child_id:?} in snapshot"));
    if child.role() != gpui::accesskit::Role::Label
        || child.value() != Some(expected)
        || !child.children().is_empty()
    {
        failures.push(format!(
            "{title}: managed child must be Role::Label with value {expected:?} and no children, got role={:?}, value={:?}, children={:?}",
            child.role(),
            child.value(),
            child.children()
        ));
    }
}

fn assert_managed_boolean_wording(locale: &str, on: &str, off: &str) {
    let _lock = lock_tests();
    let mut env = environment(None);
    let path = std::env::temp_dir().join(format!(
        "managed-wording-{}-{locale}.json",
        std::process::id()
    ));
    env.put(
        format!(
            "{}_POLICY_FILE",
            yard::startup::application().product.environment_prefix()
        ),
        Some(path.as_os_str()),
    );
    let mut failures = Vec::new();
    // Proposed catalog keys: settings_editor.value.on / settings_editor.value.off.
    // Switch currently exposes a boolean accessibility state, without wording keys.
    for (value, expected) in [(true, on), (false, off)] {
        fs::write(
            &path,
            serde_json::json!({"policies":{"AutomaticUpdates":value}}).to_string(),
        )
        .unwrap();
        let mut tour = open(None);
        let title = open_updates_editor(&mut tour, locale, !value);
        check_readable_managed_value(&mut tour, title, expected, &mut failures);
        quit(&mut tour);
    }
    fs::remove_file(path).unwrap();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn managed_boolean_uses_english_wording_in_text_and_accessibility() {
    assert_managed_boolean_wording("en", "On", "Off");
}

#[test]
fn managed_boolean_uses_vietnamese_wording_in_text_and_accessibility() {
    assert_managed_boolean_wording("vi", "Bật", "Tắt");
}

fn assert_managed_choice_wording(locale: &str, mode_title: &str, dark: &str, proxy_title: &str) {
    let _lock = lock_tests();
    let _env = environment(Some("locked"));
    let mut tour = open(Some("locked"));
    tour.app.write_settings(
        &mut tour.cx,
        serde_json::json!({"language":{"locale":locale}}),
    );
    tour.visual().dispatch_action(settings_editor::Open);
    tour.redraw();
    let mut failures = Vec::new();
    // Free text retains the exact value, including punctuation and casing.
    press(&mut tour, "settings-nav:network");
    check_readable_managed_value(&mut tour, proxy_title, PROXY, &mut failures);
    press(&mut tour, "settings-nav:appearance");
    // Proposed option key: settings_editor.option.theme.mode.dark. The editable
    // dropdown currently uses raw schema options too; it needs the same label.
    check_readable_managed_value(&mut tour, mode_title, dark, &mut failures);
    quit(&mut tour);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn managed_choice_uses_english_label_and_preserves_proxy() {
    assert_managed_choice_wording("en", "Mode", "Dark", "Proxy");
}

#[test]
fn managed_choice_uses_vietnamese_label_and_preserves_proxy() {
    assert_managed_choice_wording("vi", "Chế độ", "Tối", "Máy chủ proxy");
}

fn assert_editable_mode_labels(locale: &str, labels: [&str; 3]) {
    let _lock = lock_tests();
    let _env = environment(None);
    let mut failures = Vec::new();
    // Catalog keys: settings_editor.option.theme.mode.{system,dark,light}.
    // Editable dropdown labels and options are checked in the rendered page.
    for (value, expected) in ["system", "dark", "light"].into_iter().zip(labels) {
        let mut tour = open(None);
        tour.app.write_settings(
            &mut tour.cx,
            serde_json::json!({
                "language":{"locale":locale}, "theme":{"mode":value}
            }),
        );
        tour.visual().dispatch_action(settings_editor::Open);
        tour.redraw();
        press(&mut tour, "settings-nav:appearance");
        assert!(tour.visual().debug_bounds("field:theme.mode").is_some());
        assert!(tour.visual().debug_bounds("managed:theme.mode").is_none());
        let lines = tour.shaped_lines();
        if !lines.iter().any(|line| line == expected) || lines.iter().any(|line| line == value) {
            failures.push(format!(
                "{locale} mode={value}: selected visible label must be {expected:?}, got {lines:?}"
            ));
        }
        press(&mut tour, "field:theme.mode");
        let selectors = match locale {
            "en" => ["MENU_ITEM-System", "MENU_ITEM-Dark", "MENU_ITEM-Light"],
            "vi" => ["MENU_ITEM-Hệ thống", "MENU_ITEM-Tối", "MENU_ITEM-Sáng"],
            _ => unreachable!(),
        };
        for (label, selector) in labels.into_iter().zip(selectors) {
            if tour.visual().debug_bounds(selector).is_none() {
                failures.push(format!("{locale}: missing dropdown option {label:?}"));
            }
        }
        quit(&mut tour);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn editable_mode_uses_english_labels_in_text_and_menu_options() {
    assert_editable_mode_labels("en", ["System", "Dark", "Light"]);
}

#[test]
fn editable_mode_uses_vietnamese_labels_in_text_and_menu_options() {
    assert_editable_mode_labels("vi", ["Hệ thống", "Tối", "Sáng"]);
}

struct CrossPlatformManagedRow {
    managed_selector: &'static str,
    field_selector: &'static str,
    reset_selector: &'static str,
    title: &'static str,
    value: &'static str,
}

// YARD#43: on Linux, AccessKit's AT-SPI adapter drops string Node::value on Role::Group.
// Contract form: the managed row is a Role::Group with the field's localized label, the
// localized "Managed by your organization" description, and no value; it owns one
// Role::Label child whose Node::value is the value in effect in the editor's words.
fn check_managed_row_readable_on_every_system(
    tour: &mut BootedTour,
    locale: &str,
    managed_message: &str,
    expected: &CrossPlatformManagedRow,
    failures: &mut Vec<String>,
) {
    let lines = tour.shaped_lines();
    if !lines
        .windows(2)
        .any(|pair| pair[0] == expected.title && pair[1] == expected.value)
        || !lines.iter().any(|line| line == managed_message)
    {
        failures.push(format!(
            "{locale} {}: visible text must still show {:?}, {:?}, and {:?}; got {lines:?}",
            expected.managed_selector, expected.title, expected.value, managed_message
        ));
    }

    let mut visual = tour.visual();
    if visual.debug_bounds(expected.managed_selector).is_none() {
        failures.push(format!(
            "{locale} {}: missing managed row element",
            expected.managed_selector
        ));
    }
    if visual.debug_bounds(expected.field_selector).is_some() {
        failures.push(format!(
            "{locale} {}: managed row must have no edit control ({})",
            expected.managed_selector, expected.field_selector
        ));
    }
    if visual.debug_bounds(expected.reset_selector).is_some() {
        failures.push(format!(
            "{locale} {}: managed row must have no reset control ({})",
            expected.managed_selector, expected.reset_selector
        ));
    }

    let tree = visual
        .update(yard_ui::debug_take_production_a11y_updates)
        .pop()
        .expect("production managed editor semantics");
    let mut by_id = std::collections::HashMap::with_capacity(tree.nodes.len());
    for (id, node) in &tree.nodes {
        assert!(
            by_id.insert(*id, node).is_none(),
            "duplicate node id {id:?} in production accessibility recording"
        );
    }

    let managed_bounds = visual
        .debug_bounds(expected.managed_selector)
        .expect("managed row bounds");
    let scale = visual.update(|window, _| f64::from(window.scale_factor()));
    let matching: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, node)| {
            node.role() == gpui::accesskit::Role::Group
                && node.label() == Some(expected.title)
                && node.bounds().is_some_and(|bounds| {
                    bounds.x0 >= f64::from(f32::from(managed_bounds.left())) * scale - 1.
                        && bounds.y0 >= f64::from(f32::from(managed_bounds.top())) * scale - 1.
                        && bounds.x1 <= f64::from(f32::from(managed_bounds.right())) * scale + 1.
                        && bounds.y1 <= f64::from(f32::from(managed_bounds.bottom())) * scale + 1.
                })
        })
        .collect();
    if matching.len() != 1 {
        failures.push(format!(
            "{locale} {}: expected 1 Group row labeled {:?}, found {}: {:?}",
            expected.managed_selector,
            expected.title,
            matching.len(),
            tree.nodes
        ));
        return;
    }
    let (row_id, row) = matching[0];

    if row.description() != Some(managed_message) {
        failures.push(format!(
            "{locale} {}: Group description must be {:?}, got {:?}",
            expected.managed_selector,
            managed_message,
            row.description()
        ));
    }
    if row.value().is_some() {
        failures.push(format!(
            "{locale} {}: managed Group row must have no value, got {:?}",
            expected.managed_selector,
            row.value()
        ));
    }

    let mut descendants = Vec::new();
    let mut stack = vec![managed_value_id(*row_id)];
    let mut visited = std::collections::HashSet::from([*row_id]);
    while let Some(id) = stack.pop() {
        assert!(
            visited.insert(id),
            "{locale} {}: cycle in accessibility children at {id:?}",
            expected.managed_selector
        );
        let child = *by_id.get(&id).unwrap_or_else(|| {
            panic!(
                "{locale} {}: missing child node {id:?} in production accessibility recording",
                expected.managed_selector
            )
        });
        descendants.push(child);
        if child.role() != gpui::accesskit::Role::Group {
            stack.extend(child.children().iter().rev().copied());
        }
    }

    let forbidden_actions = [
        gpui::accesskit::Action::Click,
        gpui::accesskit::Action::SetValue,
        gpui::accesskit::Action::ReplaceSelectedText,
        gpui::accesskit::Action::Increment,
        gpui::accesskit::Action::Decrement,
        gpui::accesskit::Action::Expand,
        gpui::accesskit::Action::Collapse,
        gpui::accesskit::Action::CustomAction,
    ];
    let forbidden_roles = [
        gpui::accesskit::Role::Button,
        gpui::accesskit::Role::CheckBox,
        gpui::accesskit::Role::Switch,
        gpui::accesskit::Role::ComboBox,
        gpui::accesskit::Role::EditableComboBox,
        gpui::accesskit::Role::TextInput,
        gpui::accesskit::Role::MultilineTextInput,
        gpui::accesskit::Role::SearchInput,
        gpui::accesskit::Role::NumberInput,
        gpui::accesskit::Role::Slider,
        gpui::accesskit::Role::SpinButton,
        gpui::accesskit::Role::RadioButton,
        gpui::accesskit::Role::MenuItem,
    ];
    for node in std::iter::once(row).chain(descendants.iter().copied()) {
        for action in forbidden_actions {
            if node.supports_action(action) {
                failures.push(format!(
                    "{locale} {}: managed row must not expose action {action:?}: {node:?}",
                    expected.managed_selector
                ));
            }
        }
        if forbidden_roles.contains(&node.role()) {
            failures.push(format!(
                "{locale} {}: managed row must not expose interactive role {:?}: {node:?}",
                expected.managed_selector,
                node.role()
            ));
        }
    }

    // Parent links are assembled by GPUI, outside this recording (YARD#82).
    let child = by_id[&managed_value_id(*row_id)];
    if child.role() != gpui::accesskit::Role::Label
        || child.value() != Some(expected.value)
        || !child.children().is_empty()
    {
        failures.push(format!(
            "{locale} {} ({:?}): child must be Role::Label with value {:?} and no children; got role={:?}, value={:?}, children={:?}",
            expected.managed_selector,
            expected.title,
            expected.value,
            child.role(),
            child.value(),
            child.children()
        ));
    }
}

fn assert_all_managed_rows_readable_on_every_system(
    locale: &str,
    managed_message: &str,
    mode_title: &'static str,
    dark: &'static str,
    proxy_title: &'static str,
    updates_title: &'static str,
    off: &'static str,
) {
    let _lock = lock_tests();
    let mut failures = Vec::new();
    {
        let _env = environment(Some("locked"));
        let mut tour = open(Some("locked"));
        tour.app.write_settings(
            &mut tour.cx,
            serde_json::json!({"language": {"locale": locale}}),
        );
        tour.visual().dispatch_action(settings_editor::Open);
        tour.redraw();
        press(&mut tour, "settings-nav:appearance");
        check_managed_row_readable_on_every_system(
            &mut tour,
            locale,
            managed_message,
            &CrossPlatformManagedRow {
                managed_selector: "managed:theme.mode",
                field_selector: "field:theme.mode",
                reset_selector: "reset:theme.mode",
                title: mode_title,
                value: dark,
            },
            &mut failures,
        );
        press(&mut tour, "settings-nav:network");
        check_managed_row_readable_on_every_system(
            &mut tour,
            locale,
            managed_message,
            &CrossPlatformManagedRow {
                managed_selector: "managed:network.proxy",
                field_selector: "field:network.proxy",
                reset_selector: "reset:network.proxy",
                title: proxy_title,
                value: PROXY,
            },
            &mut failures,
        );
        quit(&mut tour);
    }
    {
        let _env = environment(Some("updates"));
        let mut tour = open(Some("updates"));
        let title = open_updates_editor(&mut tour, locale, true);
        assert_eq!(title, updates_title);
        check_managed_row_readable_on_every_system(
            &mut tour,
            locale,
            managed_message,
            &CrossPlatformManagedRow {
                managed_selector: "managed:updates.automatic",
                field_selector: "field:updates.automatic",
                reset_selector: "reset:updates.automatic",
                title: updates_title,
                value: off,
            },
            &mut failures,
        );
        quit(&mut tour);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn managed_rows_expose_readable_values_on_every_system_in_english() {
    assert_all_managed_rows_readable_on_every_system(
        "en",
        "Managed by your organization",
        "Mode",
        "Dark",
        "Proxy",
        "Automatic updates",
        "Off",
    );
}

#[test]
fn managed_rows_expose_readable_values_on_every_system_in_vietnamese() {
    assert_all_managed_rows_readable_on_every_system(
        "vi",
        "Được quản lý bởi tổ chức của bạn",
        "Chế độ",
        "Tối",
        "Máy chủ proxy",
        "Tự động cập nhật",
        "Tắt",
    );
}

// Match the identity supplied by the production managed-value producer.
fn managed_value_id(parent: gpui::accesskit::NodeId) -> gpui::accesskit::NodeId {
    use std::hash::{Hash, Hasher};
    let mut hash = std::hash::DefaultHasher::new();
    parent.0.hash(&mut hash);
    "value".hash(&mut hash);
    gpui::accesskit::NodeId(hash.finish())
}
