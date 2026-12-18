#![cfg(feature = "dev")]

//! Integration, template, interaction, and logging tests for
//! `examples/global_shortcuts_tour` (`global-shortcuts` #77 part C):
//! - unset `GLOBAL_SHORTCUTS_TOUR` does nothing (no registration, no card, no warning);
//! - unknown `GLOBAL_SHORTCUTS_TOUR` logs a `WARN`, draws nothing, and registers nothing;
//! - each case (`active`, `conflict`, `unavailable`) draws one card titled `"Global shortcuts"`
//!   on the shared tour card template (`docs/src/development/ui-design-rules.md`) with the three
//!   fixed chord choices (`ctrl-alt-shift-f8`, `ctrl-alt-shift-f9`, `ctrl-alt-shift-f10`),
//!   **Register**, **Release**, a status line, and a press counter, registering nothing before
//!   **Register**;
//! - `active`: registering `ctrl-alt-shift-f9`, sending two presses and one press+repeat+release
//!   counts 3 (holding does not repeat); choosing `ctrl-alt-shift-f10` releases `f9` first
//!   (operations order) and registers `f10`; `f9` presses no longer count while `f10` presses do;
//!   **Release** closes the registration (`"Not registered"`, no chord counts); closing the card's
//!   window and quitting each release a registered shortcut;
//! - `conflict`: a reserved chord shows `"Taken by another application"` and counts nothing; after
//!   it is freed, **Register** succeeds and counts presses; switching onto a reserved chord
//!   releases the old shortcut first and leaves none active;
//! - `unavailable`: an unavailable backend shows `"Unavailable"` with the reason (`"Wayland
//!   session"`, `"No service"`, ...), counts no presses, and keeps **Register** enabled for retry;
//! - logging matches the README and contract (`global-shortcut-register` with terminal `DEBUG`
//!   `result`, `global-shortcut-unregister` with `cause` in `drop`/`close`/`quit`, refusals at
//!   `INFO`, presses at `TRACE`), with no chord, tour label, or native detail in any line.
//!
//! Assumed seams for `examples/global_shortcuts_tour`:
//! - Workspace wiring (for the coder):
//!   - Crate at `examples/global_shortcuts_tour` (`#![cfg(feature = "dev")]`, automatically
//!     discovered by root workspace `examples/*` glob) with `README.md` matching
//!     `~/riso-codex/prompts/gs-tour-README.md`;
//!   - Optional dependency `global_shortcuts_tour` in `app/yard/Cargo.toml` (enabled under
//!     feature `dev`);
//!   - Registered once in `app/yard/src/dev/review.rs` as
//!     `("global_shortcuts_tour", global_shortcuts_tour::init)`;
//!   - Add `"GLOBAL_SHORTCUTS_TOUR"` to `ALL_TOUR_ENV_VARS` in
//!     `app/yard/tests/tour_cards_support/mod.rs`.
//! - Public API of `examples/global_shortcuts_tour`:
//!   - `pub fn init(cx: &mut gpui::App, extension: &yard_shell::Extension)` (standard
//!     `yard_app::Init` entry point; no extra public API).
//! - Environment variable: `GLOBAL_SHORTCUTS_TOUR` accepts `"active"`, `"conflict"`, and
//!   `"unavailable"`.
//!   - Unset: returns immediately without registering views, registering shortcuts, opening spans,
//!     or logging warnings.
//!   - Unknown value: logs a `WARN` (naming `GLOBAL_SHORTCUTS_TOUR` or `"unknown"`/`"case"`) and
//!     draws and registers nothing.
//! - Card template & selectors (shared across all three cases):
//!   - Card prefix `global-shortcuts-tour`:
//!     - `global-shortcuts-tour-card` (`yard_ui::Card`)
//!     - `global-shortcuts-tour-title` (`Headline::new("Global shortcuts").size(HeadlineSize::Small)`)
//!     - Contiguous `global-shortcuts-tour-group-<n>` groups wrapped in `CardScroll::reveal_group`,
//!       each with `global-shortcuts-tour-group-<n>-heading` (`SectionHeader`), and at least one
//!       group containing `global-shortcuts-tour-group-<n>-status` (`StatusLine`).
//!   - Three fixed chord choices (displayed as `ctrl-alt-shift-f8`, `ctrl-alt-shift-f9`,
//!     `ctrl-alt-shift-f10`; neutral IDs avoid leaking chord tokens through `yard_ui` widget
//!     traces):
//!     - `global-shortcuts-tour-choice-0` -> `ctrl-alt-shift-f8`
//!     - `global-shortcuts-tour-choice-1` -> `ctrl-alt-shift-f9`
//!     - `global-shortcuts-tour-choice-2` -> `ctrl-alt-shift-f10`
//!     - Choosing a chord while unregistered updates selection only (no registration). Choosing a
//!       different chord while registered drops the old registration first (`cause=drop`) and then
//!       registers the newly selected chord.
//!   - Action buttons in an `ActionRow`, wrapped in `CardScroll::focus_target`:
//!     - `global-shortcuts-tour-register` — `Button` labelled `"Register"` (principal action,
//!       stays enabled when `Unavailable` so the user can retry)
//!     - `global-shortcuts-tour-release` — `Button` labelled `"Release"` (calls
//!       `GlobalShortcutRegistration::close()`, emitting `cause=close`, and updates status to
//!       `"Not registered"`)
//!   - Press counter inside a group:
//!     - `global-shortcuts-tour-press-count` displaying `"Presses: <n>"` (or another line
//!       containing `"press"` and the numeric count `<n>`).
//!   - Status line wording (`global-shortcuts-tour-group-<n>-status`):
//!     - Initial and after **Release**: `"Not registered"`
//!     - After confirmation: `"Registered"`
//!     - On `GlobalShortcutError::Conflict`: `"Taken by another application"`
//!     - On `GlobalShortcutError::Unavailable(reason)`: `"Unavailable"` with the human reason
//!       (e.g. `"Wayland session"`, `"No service"`).
//!   - Tour logging must never include any chord string or tour UI label (such as `"Global
//!     shortcuts"`, `"Taken by another application"`, `"Not registered"`, `"Wayland session"`, or
//!     `"No service"`).

mod tour_cards_support;

use gpui::{AnyWindowHandle, TestAppContext, VisualTestContext, px};
use serde_json::json;
use std::{
    env,
    ffi::OsString,
    fmt::Write as _,
    sync::{Arc, OnceLock},
};
use tour_cards_support::{
    BootedTour, TourSpec, approx, contains_rect, lock_tests, no_menus,
    verify_tour_card_template_with_env,
    window_bars_support::{TextRecorder, bounds, click, draw, resize},
};
use tracing::Level;
use yard_shell::{
    GlobalShortcutBackend, GlobalShortcutChord, GlobalShortcutNativeDetails, GlobalShortcutOp,
    GlobalShortcutUnavailable,
};
use yard_test::{TestApp, Trace, TraceGroup, capture_logs_on_all_threads};
use yard_ui::{A11yPreferences, set_system_a11y_preferences_for_test};

const ENV: &str = "GLOBAL_SHORTCUTS_TOUR";
const EXT_NAME: &str = "global_shortcuts_tour";
const PREFIX: &str = "global-shortcuts-tour";
const TITLE: &str = "Global shortcuts";

const CHORD_F8: &str = "ctrl-alt-shift-f8";
const CHORD_F9: &str = "ctrl-alt-shift-f9";
const CHORD_F10: &str = "ctrl-alt-shift-f10";

const CHOICE_F8: &str = "global-shortcuts-tour-choice-0";
const CHOICE_F9: &str = "global-shortcuts-tour-choice-1";
const CHOICE_F10: &str = "global-shortcuts-tour-choice-2";

const BTN_REGISTER: &str = "global-shortcuts-tour-register";
const BTN_RELEASE: &str = "global-shortcuts-tour-release";
const PRESS_COUNT: &str = "global-shortcuts-tour-press-count";

const CASES: [&str; 3] = ["active", "conflict", "unavailable"];

const CANARY_LABEL: &str = "CANARY_TOUR_GS_LABEL_71a3";
const CANARY_NATIVE_ERROR: &str = "OSStatus(-9878): CANARY_TOUR_GS_ERR_44b9";
const CANARY_WINDOW_TITLE: &str = "CANARY_TOUR_GS_WINDOW_88c2";
const CANARY_FOCUSED_APP: &str = "CANARY_TOUR_GS_APP_19d5";

const NATIVE_CANARIES: [&str; 4] = [
    CANARY_LABEL,
    CANARY_NATIVE_ERROR,
    CANARY_WINDOW_TITLE,
    CANARY_FOCUSED_APP,
];

const FORBIDDEN_CHORD_SUBSTRINGS: [&str; 4] = [CHORD_F8, CHORD_F9, CHORD_F10, "ctrl-alt-shift"];

const FORBIDDEN_KEY_TOKENS: [&str; 3] = ["f8", "f9", "f10"];

const FORBIDDEN_TOUR_LABELS: [&str; 5] = [
    "global shortcuts",
    "taken by another application",
    "not registered",
    "wayland session",
    "no service",
];

const FORBIDDEN_PRIVACY_FIELDS: [&str; 12] = [
    "chord",
    "key",
    "keys",
    "shortcut",
    "shortcut_id",
    "label",
    "title",
    "status",
    "error",
    "native_error",
    "window",
    "app",
];

fn planted_details() -> GlobalShortcutNativeDetails {
    GlobalShortcutNativeDetails {
        label: Some(CANARY_LABEL.to_owned()),
        native_error: Some(CANARY_NATIVE_ERROR.to_owned()),
        window_title: Some(CANARY_WINDOW_TITLE.to_owned()),
        focused_app: Some(CANARY_FOCUSED_APP.to_owned()),
    }
}

fn chord(input: &str) -> GlobalShortcutChord {
    GlobalShortcutChord::parse(input).expect("valid tour chord")
}

struct GlobalShortcutsTourGuard {
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl GlobalShortcutsTourGuard {
    fn acquire() -> Self {
        let lock = lock_tests();
        // Install yard_test's inert tracing router + diagnostic logger before any test hits
        // yard_shell / global_shortcuts_tour callsites, avoiding interest-cache flakiness.
        capture_logs_on_all_threads(|_| {});
        tracing::callsite::rebuild_interest_cache();
        clear_tour_env();
        Self { _lock: lock }
    }
}

impl Drop for GlobalShortcutsTourGuard {
    fn drop(&mut self) {
        clear_tour_env();
    }
}

fn clear_tour_env() {
    // SAFETY: every test in this binary holds `lock_tests()` while mutating tour env vars.
    unsafe { env::remove_var(ENV) };
}

struct Environment {
    saved: Vec<(&'static str, Option<OsString>)>,
}

impl Environment {
    fn new() -> Self {
        Self { saved: Vec::new() }
    }

    fn set(&mut self, key: &'static str, value: Option<&str>) {
        self.saved.push((key, env::var_os(key)));
        // SAFETY: every test in this binary holds `lock_tests()` while mutating env vars.
        unsafe {
            match value {
                Some(value) => env::set_var(key, value),
                None => env::remove_var(key),
            }
        }
    }
}

impl Drop for Environment {
    fn drop(&mut self) {
        // SAFETY: caller still holds `lock_tests()`.
        unsafe {
            for (key, value) in self.saved.drain(..).rev() {
                match value {
                    Some(value) => env::set_var(key, value),
                    None => env::remove_var(key),
                }
            }
        }
    }
}

fn registered_extensions() -> &'static [(&'static str, yard_app::Init)] {
    static EXTENSIONS: OnceLock<Vec<(&'static str, yard_app::Init)>> = OnceLock::new();
    EXTENSIONS.get_or_init(|| {
        let registered: Vec<_> = yard::dev::extensions()
            .into_iter()
            .filter(|(name, _)| *name == EXT_NAME)
            .collect();
        assert_eq!(
            registered.len(),
            1,
            "register examples/global_shortcuts_tour as \"global_shortcuts_tour\" exactly once in app/yard/src/dev/review.rs"
        );
        registered
    })
}

fn spec(case: &'static str) -> TourSpec {
    TourSpec::simple(EXT_NAME, PREFIX, ENV, case, registered_extensions())
        .with_expected_titles(&[TITLE])
        .with_control_selectors(&[BTN_REGISTER, BTN_RELEASE])
        .with_extra_children(&[CHOICE_F8, CHOICE_F9, CHOICE_F10, PRESS_COUNT])
}

struct LiveTour {
    _env: Environment,
    cx: TestAppContext,
    app: TestApp,
    text: Arc<TextRecorder>,
}

impl LiveTour {
    fn open(case: Option<&str>) -> Self {
        let mut env = Environment::new();
        for &var in tour_cards_support::ALL_TOUR_ENV_VARS {
            env.set(var, None);
        }
        env.set(ENV, case);

        let text = Arc::new(TextRecorder::default());
        let mut cx = TestAppContext::build_with_text_system(
            gpui::TestDispatcher::new(0),
            None,
            text.clone(),
        );
        cx.update(|cx| {
            set_system_a11y_preferences_for_test(
                cx,
                A11yPreferences {
                    high_contrast: None,
                    reduce_motion: None,
                    text_scale: Some(1.0),
                },
            );
        });

        let mut builder = TestApp::builder()
            .application(yard::startup::application())
            .menus(no_menus)
            .settings(json!({
                "theme": {
                    "ui_font_size": 16.,
                    "ui_density": "default",
                    "mode": "dark"
                },
                "accessibility": {
                    "scale_text": false
                }
            }));
        for (name, init) in tour_cards_support::instrument_extensions(registered_extensions()) {
            builder = builder.extension(name, init);
        }
        let app = builder.boot(&mut cx);
        tour_cards_support::open_requested_tour_pages(app.window().into(), &mut cx);
        let window: AnyWindowHandle = app.window().into();
        resize(window, &mut cx, 1400., 1000.);
        let mut tour = Self {
            _env: env,
            cx,
            app,
            text,
        };
        tour.visual().update(|window, _| window.activate_window());
        tour.redraw();
        tour
    }

    fn backend(&self) -> &GlobalShortcutBackend {
        self.app.global_shortcuts_backend()
    }

    fn visual(&self) -> VisualTestContext {
        self.app.visual(&self.cx)
    }

    fn redraw(&mut self) {
        let window: AnyWindowHandle = self.app.window().into();
        if self.cx.windows().contains(&window) {
            draw(window, &mut self.cx);
        } else {
            self.cx.run_until_parked();
        }
    }

    fn pump_and_redraw(&mut self) {
        self.cx.run_until_parked();
        self.redraw();
    }

    fn press(&mut self, selector: &'static str) {
        self.visual().update(|window, _| window.activate_window());
        self.redraw();
        click(&mut self.visual(), selector);
        self.pump_and_redraw();
    }

    fn shaped_lines(&mut self) -> Vec<String> {
        self.text.lines.lock().unwrap().clear();
        self.text.sized.lock().unwrap().clear();
        self.cx
            .read(|cx| cx.text_system().add_fonts(vec![]).unwrap());
        self.redraw();
        self.text.lines.lock().unwrap().clone()
    }

    fn shaped_12px_lines(&mut self) -> Vec<String> {
        self.text.lines.lock().unwrap().clear();
        self.text.sized.lock().unwrap().clear();
        self.cx
            .read(|cx| cx.text_system().add_fonts(vec![]).unwrap());
        self.redraw();
        self.text
            .sized
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, size)| approx(*size, px(12.)))
            .map(|(text, _)| text.clone())
            .collect()
    }

    fn assert_no_host_side_effects(&self, context: &str) {
        assert!(
            !self.cx.did_prompt_for_paths(),
            "{context}: tour must never open a system open-file dialog"
        );
        assert!(
            !self.cx.did_prompt_for_new_path(),
            "{context}: tour must never open a system save-file dialog"
        );
        assert_eq!(
            self.cx.opened_url(),
            None,
            "{context}: tour must never open an external URL"
        );
    }

    fn quit(self) {
        self.assert_no_host_side_effects("quit");
        self.cx.quit();
        self.cx.run_until_parked();
    }
}

fn read_press_count(tour: &mut LiveTour) -> usize {
    let lines = tour.shaped_lines();
    let matches: Vec<(&str, usize)> = lines
        .iter()
        .filter_map(|line| {
            let lower = line.to_ascii_lowercase();
            if !lower.contains("press") {
                return None;
            }
            let number = line
                .split(|ch: char| !ch.is_ascii_alphanumeric())
                .find_map(|token| {
                    (!token.is_empty() && token.bytes().all(|b| b.is_ascii_digit()))
                        .then(|| token.parse::<usize>().ok())
                        .flatten()
                })?;
            Some((line.as_str(), number))
        })
        .collect();
    assert_eq!(
        matches.len(),
        1,
        "expected exactly one press-counter line containing \"press\" and a numeric count (e.g. \"Presses: 0\"); shaped_lines={lines:?}, matches={matches:?}"
    );
    matches[0].1
}

fn assert_status_registered(tour: &mut LiveTour, context: &str) {
    let lines = tour.shaped_12px_lines();
    assert!(
        lines
            .iter()
            .any(|line| line.contains("Registered") && !line.contains("Not registered")),
        "{context}: expected 12 px status line reading \"Registered\"; shaped_12px={lines:?}"
    );
    assert!(
        !lines.iter().any(|line| line.contains("Not registered")),
        "{context}: \"Not registered\" must not appear while registered; shaped_12px={lines:?}"
    );
    assert!(
        !lines
            .iter()
            .any(|line| line.contains("Taken by another application")),
        "{context}: conflict text must clear once registered; shaped_12px={lines:?}"
    );
}

fn assert_status_not_registered(tour: &mut LiveTour, context: &str) {
    let lines = tour.shaped_12px_lines();
    assert!(
        lines.iter().any(|line| line.contains("Not registered")),
        "{context}: expected 12 px status line reading \"Not registered\"; shaped_12px={lines:?}"
    );
}

fn assert_status_conflict(tour: &mut LiveTour, context: &str) {
    let lines = tour.shaped_12px_lines();
    assert!(
        lines
            .iter()
            .any(|line| line.contains("Taken by another application")),
        "{context}: expected 12 px status line reading \"Taken by another application\"; shaped_12px={lines:?}"
    );
    assert!(
        !lines
            .iter()
            .any(|line| line.contains("Registered") && !line.contains("Not registered")),
        "{context}: status must not read \"Registered\" on conflict; shaped_12px={lines:?}"
    );
}

fn assert_status_unavailable(tour: &mut LiveTour, expected_reason_needle: &str, context: &str) {
    let lines = tour.shaped_12px_lines();
    let needle = expected_reason_needle.to_ascii_lowercase();
    assert!(
        lines.iter().any(|line| {
            line.contains("Unavailable") && line.to_ascii_lowercase().contains(&needle)
        }),
        "{context}: expected 12 px status line containing \"Unavailable\" and reason {expected_reason_needle:?}; shaped_12px={lines:?}"
    );
    assert!(
        !lines
            .iter()
            .any(|line| line.contains("Registered") && !line.contains("Not registered")),
        "{context}: status must not read \"Registered\" when unavailable; shaped_12px={lines:?}"
    );
}

fn filtered_warnings(trace: &Trace) -> Vec<String> {
    // GPUI installs its fake HTTP client when creating the headless context.
    let mut warnings = trace.warnings();
    if let Some(index) = warnings
        .iter()
        .position(|warning| warning == "Using fake HTTP client with 404 response")
    {
        warnings.remove(index);
    }
    warnings
}

fn groups_named(trace: &Trace, name: &str) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.name == name)
        .collect()
}

fn clean_field(value: &str) -> &str {
    value.trim_matches('"')
}

fn assert_terminal_debug_result(trace: &Trace, group: &TraceGroup, expected_result: &str) {
    let lines = trace.lines_in(group);
    let last = lines
        .last()
        .unwrap_or_else(|| panic!("group {} must end with a DEBUG result line", group.name));
    assert_eq!(
        last.level,
        Level::DEBUG,
        "terminal line of {} must be DEBUG: {lines:#?}",
        group.name
    );
    assert_eq!(
        last.fields.get("result").map(|v| clean_field(v)),
        Some(expected_result),
        "terminal line of {} must carry result={expected_result:?}: {lines:#?}",
        group.name
    );
    let result_count = lines
        .iter()
        .filter(|line| line.fields.contains_key("result"))
        .count();
    assert_eq!(
        result_count, 1,
        "group {} must emit exactly one result line: {lines:#?}",
        group.name
    );
}

fn assert_register_group(trace: &Trace, group: &TraceGroup, expected_result: &str) {
    assert_eq!(group.name, "global-shortcut-register");
    assert_eq!(group.level, Level::INFO);
    assert_eq!(
        group.fields.get("extension").map(|v| clean_field(v)),
        Some(EXT_NAME),
        "global-shortcut-register must carry extension={EXT_NAME:?}: {group:#?}"
    );
    assert_eq!(
        group.fields.get("backend").map(|v| clean_field(v)),
        Some("memory"),
        "global-shortcut-register must run on memory backend (never touching host): {group:#?}"
    );
    assert_eq!(
        group.fields.len(),
        2,
        "global-shortcut-register must carry only extension and backend: {group:#?}"
    );
    assert_terminal_debug_result(trace, group, expected_result);
}

fn assert_refusal_info(trace: &Trace, group: &TraceGroup, expected_reason: &str) {
    let lines = trace.lines_in(group);
    let info_lines: Vec<_> = lines
        .iter()
        .filter(|line| line.level == Level::INFO)
        .collect();
    assert_eq!(
        info_lines.len(),
        1,
        "expected exactly one INFO refusal line inside {}: {lines:#?}",
        group.name
    );
    assert_eq!(
        info_lines[0].fields.get("reason").map(|v| clean_field(v)),
        Some(expected_reason),
        "INFO refusal inside {} must carry reason={expected_reason:?}: {lines:#?}",
        group.name
    );
}

fn assert_unregister_group(
    trace: &Trace,
    group: &TraceGroup,
    expected_cause: &str,
    expected_result: &str,
) {
    assert_eq!(group.name, "global-shortcut-unregister");
    assert_eq!(group.level, Level::INFO);
    assert_eq!(
        group.fields.get("extension").map(|v| clean_field(v)),
        Some(EXT_NAME),
        "global-shortcut-unregister must carry extension={EXT_NAME:?}: {group:#?}"
    );
    assert_eq!(
        group.fields.get("backend").map(|v| clean_field(v)),
        Some("memory"),
        "global-shortcut-unregister must run on memory backend: {group:#?}"
    );
    assert_eq!(
        group.fields.get("cause").map(|v| clean_field(v)),
        Some(expected_cause),
        "global-shortcut-unregister must carry cause={expected_cause:?}: {group:#?}"
    );
    assert_eq!(
        group.fields.len(),
        3,
        "global-shortcut-unregister must carry only extension, backend, cause: {group:#?}"
    );
    assert_terminal_debug_result(trace, group, expected_result);
}

fn assert_press_trace_lines(trace: &Trace, expected_count: usize, context: &str) {
    let all_press: Vec<_> = trace
        .lines()
        .into_iter()
        .filter(|line| {
            line.target.contains("global_shortcuts")
                && line.message.to_ascii_lowercase().contains("press")
        })
        .collect();
    assert_eq!(
        all_press.len(),
        expected_count,
        "{context}: expected {expected_count} global-shortcut press trace line(s); saw {all_press:#?}"
    );
    for line in &all_press {
        assert_eq!(
            line.level,
            Level::TRACE,
            "{context}: press delivery must log at TRACE only: {line:#?}"
        );
        assert_eq!(
            line.fields.get("extension").map(|v| clean_field(v)),
            Some(EXT_NAME),
            "{context}: press trace line must carry extension={EXT_NAME:?}: {line:#?}"
        );
        assert_eq!(
            line.fields.get("backend").map(|v| clean_field(v)),
            Some("memory"),
            "{context}: press trace line must carry backend=\"memory\": {line:#?}"
        );
    }
}

fn assert_privacy_clean(trace: &Trace, context: &str) {
    let mut full_dump = String::new();
    let mut scoped_dump = String::new();

    for group in trace.groups() {
        let entry = format!("group({} {} {:?}) ", group.target, group.name, group.fields);
        full_dump.push_str(&entry);
        let is_gs_or_tour = group.target.contains("global_shortcuts")
            || group.target.starts_with(EXT_NAME)
            || group.name.starts_with("global-shortcut");
        if is_gs_or_tour || group.target.starts_with("yard_ui") {
            scoped_dump.push_str(&entry);
        }
        if is_gs_or_tour {
            for key in group.fields.keys() {
                let lower = key.to_ascii_lowercase();
                assert!(
                    !FORBIDDEN_PRIVACY_FIELDS.contains(&lower.as_str()),
                    "{context}: span {} must not log sensitive field {key:?}: {group:#?}",
                    group.name
                );
            }
        }
    }
    for line in trace.lines() {
        let entry = format!(
            "line({} {:?} {:?}) ",
            line.target, line.message, line.fields
        );
        full_dump.push_str(&entry);
        let is_gs_or_tour =
            line.target.contains("global_shortcuts") || line.target.starts_with(EXT_NAME);
        if is_gs_or_tour || line.target.starts_with("yard_ui") {
            scoped_dump.push_str(&entry);
        }
        if is_gs_or_tour {
            for key in line.fields.keys() {
                let lower = key.to_ascii_lowercase();
                assert!(
                    !FORBIDDEN_PRIVACY_FIELDS.contains(&lower.as_str()),
                    "{context}: line in {} must not log sensitive field {key:?}: {line:#?}",
                    line.target
                );
            }
        }
    }
    for record in trace.records() {
        let entry = format!("record({} {:?}) ", record.target, record.message);
        full_dump.push_str(&entry);
        if record.target.contains("global_shortcuts")
            || record.target.starts_with(EXT_NAME)
            || record.target.starts_with("yard_ui")
        {
            scoped_dump.push_str(&entry);
        }
    }

    let full_lower = full_dump.to_ascii_lowercase();
    let scoped_lower = scoped_dump.to_ascii_lowercase();

    for canary in NATIVE_CANARIES {
        assert!(
            !full_dump.contains(canary),
            "{context}: planted native detail {canary:?} leaked into logs:\n{full_dump}"
        );
    }
    for needle in FORBIDDEN_CHORD_SUBSTRINGS {
        assert!(
            !full_lower.contains(needle),
            "{context}: chord {needle:?} leaked into logs:\n{full_dump}"
        );
    }
    for token in FORBIDDEN_KEY_TOKENS {
        let leaked_in_scoped = scoped_lower
            .split(|ch: char| !ch.is_ascii_alphanumeric())
            .any(|word| word == token);
        assert!(
            !leaked_in_scoped,
            "{context}: chord key token {token:?} leaked into global-shortcut / tour / UI logs:\n{scoped_dump}"
        );
    }
    for label in FORBIDDEN_TOUR_LABELS {
        assert!(
            !full_lower.contains(label),
            "{context}: tour label {label:?} leaked into logs:\n{full_dump}"
        );
    }
    // Also verify debug output of the backend and its operations never leaks chords/details.
    let mut details_check = String::new();
    let _ = write!(details_check, "{:?}", planted_details());
    for canary in NATIVE_CANARIES {
        assert!(
            !details_check.contains(canary),
            "{context}: GlobalShortcutNativeDetails Debug must stay redacted"
        );
    }
}

// ---------------------------------------------------------------------------
// 1. Unset & unknown GLOBAL_SHORTCUTS_TOUR.
// ---------------------------------------------------------------------------

#[test]
fn unset_global_shortcuts_tour_does_nothing_registers_nothing_and_logs_no_warning() {
    let _guard = GlobalShortcutsTourGuard::acquire();
    let mut empty_shell = BootedTour::open_custom(&[], None, &[], 16., 1400., 1000.);
    let baseline_text = empty_shell.shaped_lines();

    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(None);
        let spec = spec("active");
        {
            let mut visual = tour.visual();
            for selector in [
                spec.card_selector(),
                spec.title_selector(),
                spec.group_selector(0),
                CHOICE_F8,
                CHOICE_F9,
                CHOICE_F10,
                BTN_REGISTER,
                BTN_RELEASE,
                PRESS_COUNT,
            ] {
                assert!(
                    visual.debug_bounds(selector).is_none(),
                    "unset {ENV} must not draw {selector:?}"
                );
            }
        }
        assert_eq!(
            tour.shaped_lines(),
            baseline_text,
            "unset {ENV} must draw nothing beyond the empty shell"
        );
        assert!(
            tour.backend().active_chords().is_empty(),
            "unset {ENV} must register no global shortcut"
        );
        assert!(
            tour.backend().operations().is_empty(),
            "unset {ENV} must submit no global shortcut backend operations"
        );

        let gs_groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| {
                group.name.starts_with("global-shortcut")
                    || group.name.starts_with("global-shortcuts-tour")
            })
            .collect();
        assert!(
            gs_groups.is_empty(),
            "unset {ENV} must open no global-shortcut* groups: {gs_groups:#?}"
        );
        let tour_lines: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|line| line.target.starts_with(EXT_NAME))
            .collect();
        assert!(
            tour_lines.is_empty(),
            "unset {ENV} must emit no {EXT_NAME} trace lines: {tour_lines:#?}"
        );
        assert!(
            filtered_warnings(trace).is_empty(),
            "unset {ENV} must log no warning: {:?}",
            filtered_warnings(trace)
        );
        trace.assert_no_errors();

        tour.quit();
    });
}

#[test]
fn unknown_global_shortcuts_tour_case_warns_draws_nothing_and_registers_nothing() {
    let _guard = GlobalShortcutsTourGuard::acquire();
    let baseline_text = LiveTour::open(None).shaped_lines();

    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(Some("unknown-global-shortcuts-case"));
        let spec = spec("active");
        {
            let mut visual = tour.visual();
            for selector in [
                spec.card_selector(),
                spec.title_selector(),
                spec.group_selector(0),
                CHOICE_F8,
                CHOICE_F9,
                CHOICE_F10,
                BTN_REGISTER,
                BTN_RELEASE,
                PRESS_COUNT,
            ] {
                assert!(
                    visual.debug_bounds(selector).is_none(),
                    "unknown {ENV} case must not draw {selector:?}"
                );
            }
        }
        tour_cards_support::assert_refused_text(
            tour.shaped_lines(),
            &baseline_text,
            "global_shortcuts_tour",
            true,
        );
        assert!(
            tour.cx
                .read(yard_shell::open_pages)
                .contains(&"tour:global_shortcuts_tour".into())
        );
        tour.visual().update(yard_ui::debug_enable_production_a11y);
        tour.redraw();
        let frames = tour
            .visual()
            .update(yard_ui::debug_take_production_a11y_updates);
        assert!(
            frames
                .last()
                .unwrap()
                .nodes
                .iter()
                .any(|(_, node)| node.role() == gpui::Role::Tab
                    && node.label() == Some("Global shortcuts")
                    && node.is_selected() == Some(true))
        );
        assert!(
            tour.backend().active_chords().is_empty(),
            "unknown {ENV} case must register no global shortcut"
        );
        assert!(
            tour.backend().operations().is_empty(),
            "unknown {ENV} case must submit no backend operations"
        );

        let warnings = filtered_warnings(trace);
        assert!(
            warnings.iter().any(|message| {
                let lower = message.to_ascii_lowercase();
                message.contains(ENV)
                    || lower.contains("unknown")
                    || lower.contains("unknown-global-shortcuts-case")
            }),
            "unknown {ENV} case must log a WARN naming {ENV} or unknown case: {warnings:?}"
        );
        assert!(
            groups_named(trace, "global-shortcut-register").is_empty()
                && groups_named(trace, "global-shortcut-unregister").is_empty(),
            "unknown {ENV} case must open no global-shortcut-register/unregister groups"
        );
        trace.assert_no_errors();
        assert_privacy_clean(trace, "unknown-case");

        tour.quit();
    });
}

// ---------------------------------------------------------------------------
// 2. Shared tour card template across all three cases.
// ---------------------------------------------------------------------------

#[test]
fn global_shortcuts_tour_follows_the_shared_card_template_in_all_cases() {
    let _guard = GlobalShortcutsTourGuard::acquire();
    for case in CASES {
        verify_tour_card_template_with_env(spec(case), case);
        clear_tour_env();
    }
}

// ---------------------------------------------------------------------------
// 3. Initial state for every case: controls, status, counter, zero registrations.
// ---------------------------------------------------------------------------

#[test]
fn each_case_draws_controls_status_and_counter_and_registers_nothing_before_register() {
    let _guard = GlobalShortcutsTourGuard::acquire();

    for case in CASES {
        capture_logs_on_all_threads(|trace| {
            let mut tour = LiveTour::open(Some(case));
            let case_spec = spec(case);
            {
                let mut visual = tour.visual();
                let card = bounds(&mut visual, case_spec.card_selector());
                let title = bounds(&mut visual, case_spec.title_selector());
                assert!(
                    contains_rect(card, title),
                    "{case}: title must sit inside card"
                );
                for selector in [
                    CHOICE_F8,
                    CHOICE_F9,
                    CHOICE_F10,
                    BTN_REGISTER,
                    BTN_RELEASE,
                    PRESS_COUNT,
                ] {
                    let rect = bounds(&mut visual, selector);
                    assert!(
                        contains_rect(card, rect),
                        "{case}: {selector} ({rect:?}) must sit inside card ({card:?})"
                    );
                }
                let has_status = (0..8).any(|index| {
                    visual
                        .debug_bounds(case_spec.status_selector(index))
                        .is_some_and(|rect| contains_rect(card, rect))
                });
                assert!(
                    has_status,
                    "{case}: card must expose a `{PREFIX}-group-<n>-status` status line"
                );
            }

            let lines = tour.shaped_lines();
            for expected in [TITLE, CHORD_F8, CHORD_F9, CHORD_F10, "Register", "Release"] {
                assert!(
                    lines.iter().any(|line| line.contains(expected)),
                    "{case}: expected {expected:?} in card text; shaped_lines={lines:?}"
                );
            }
            assert_status_not_registered(&mut tour, case);
            assert_eq!(
                read_press_count(&mut tour),
                0,
                "{case}: press counter must start at 0"
            );

            assert!(
                tour.backend().active_chords().is_empty(),
                "{case}: nothing may be registered before pressing Register"
            );
            assert!(
                tour.backend().operations().is_empty(),
                "{case}: no backend operation may run before pressing Register"
            );

            // Choosing among the three chords before pressing Register registers nothing.
            for choice in [CHOICE_F8, CHOICE_F9, CHOICE_F10] {
                tour.press(choice);
                assert!(
                    tour.backend().active_chords().is_empty(),
                    "{case}: choosing {choice} before Register must not register anything"
                );
                assert!(
                    tour.backend().operations().is_empty(),
                    "{case}: choosing {choice} before Register must run no backend op"
                );
            }

            // Pressing unregistered chords does not increment the press counter.
            for key_chord in [CHORD_F8, CHORD_F9, CHORD_F10] {
                tour.backend().press_chord(key_chord);
            }
            tour.pump_and_redraw();
            assert_eq!(
                read_press_count(&mut tour),
                0,
                "{case}: unregistered chords must not increment press counter"
            );

            assert!(
                groups_named(trace, "global-shortcut-register").is_empty()
                    && groups_named(trace, "global-shortcut-unregister").is_empty(),
                "{case}: no register/unregister groups before Register"
            );
            assert!(
                filtered_warnings(trace).is_empty(),
                "{case}: unexpected warnings: {:?}",
                filtered_warnings(trace)
            );
            trace.assert_no_errors();
            assert_privacy_clean(trace, case);

            tour.quit();
        });
    }
}

// ---------------------------------------------------------------------------
// 4. `active`: register f9, 2 presses + press/repeat/release = 3, switch to
//    f10 releases f9 first, old chord stops counting, Release closes it.
// ---------------------------------------------------------------------------

#[test]
fn active_case_registers_counts_presses_without_repeat_switches_in_order_and_releases() {
    let _guard = GlobalShortcutsTourGuard::acquire();

    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(Some("active"));
        let backend = tour.backend().clone();
        backend.set_native_details(planted_details());

        // Choose ctrl-alt-shift-f9 and verify nothing is registered until Register.
        tour.press(CHOICE_F9);
        assert!(backend.active_chords().is_empty());
        assert!(backend.operations().is_empty());

        // Register ctrl-alt-shift-f9.
        tour.press(BTN_REGISTER);
        assert_eq!(backend.active_chords(), vec![chord(CHORD_F9)]);
        assert_status_registered(&mut tour, "active-after-register-f9");
        assert_eq!(read_press_count(&mut tour), 0);

        // Two taps plus one held press (press + repeat + release) count 3.
        backend.press_chord(CHORD_F9);
        tour.pump_and_redraw();
        backend.press_chord(CHORD_F9);
        tour.pump_and_redraw();
        backend.press_chord(CHORD_F9);
        backend.repeat_chord(CHORD_F9);
        backend.repeat_chord(CHORD_F9);
        backend.release_chord(CHORD_F9);
        tour.pump_and_redraw();

        assert_eq!(
            read_press_count(&mut tour),
            3,
            "two presses and one press+repeat+release must count exactly 3"
        );

        // Choosing ctrl-alt-shift-f10 while f9 is registered releases f9 first, then registers f10.
        backend.clear_operations();
        tour.press(CHOICE_F10);

        let switch_ops = backend.operations();
        assert_eq!(
            switch_ops.len(),
            2,
            "switching from f9 to f10 must emit Unregister(f9) then Register(f10); got {switch_ops:?}"
        );
        assert!(
            matches!(
                &switch_ops[0],
                GlobalShortcutOp::Unregister { chord: c, .. } if *c == chord(CHORD_F9)
            ),
            "first switch operation must unregister f9; got {switch_ops:?}"
        );
        assert!(
            matches!(
                &switch_ops[1],
                GlobalShortcutOp::Register { chord: c, .. } if *c == chord(CHORD_F10)
            ),
            "second switch operation must register f10; got {switch_ops:?}"
        );
        assert_eq!(backend.active_chords(), vec![chord(CHORD_F10)]);
        assert_status_registered(&mut tour, "active-after-switch-f10");

        let count_after_switch = read_press_count(&mut tour);
        assert!(
            count_after_switch == 3 || count_after_switch == 0,
            "press counter after switching chords should keep 3 or reset to 0; got {count_after_switch}"
        );

        // Old chord (f9) no longer counts; new chord (f10) counts.
        backend.press_chord(CHORD_F9);
        tour.pump_and_redraw();
        assert_eq!(
            read_press_count(&mut tour),
            count_after_switch,
            "pressing old chord f9 after switching to f10 must not count"
        );

        backend.press_chord(CHORD_F10);
        tour.pump_and_redraw();
        assert_eq!(
            read_press_count(&mut tour),
            count_after_switch + 1,
            "pressing newly registered f10 must increment the press counter"
        );

        // Pressing Release closes the registration and sets status to "Not registered".
        backend.clear_operations();
        tour.press(BTN_RELEASE);

        assert!(
            backend.active_chords().is_empty(),
            "Release must unregister the active shortcut"
        );
        assert!(
            matches!(
                backend.operations().as_slice(),
                [GlobalShortcutOp::Unregister { chord: c, .. }] if *c == chord(CHORD_F10)
            ),
            "Release must emit Unregister(f10); got {:?}",
            backend.operations()
        );
        assert_status_not_registered(&mut tour, "active-after-release");

        // No chord counts after Release.
        backend.press_chord(CHORD_F10);
        backend.press_chord(CHORD_F9);
        tour.pump_and_redraw();
        assert_eq!(
            read_press_count(&mut tour),
            count_after_switch + 1,
            "no chord may count after Release"
        );

        tour.quit();

        let registers = groups_named(trace, "global-shortcut-register");
        assert_eq!(registers.len(), 2, "{registers:#?}");
        assert_register_group(trace, &registers[0], "registered");
        assert_register_group(trace, &registers[1], "registered");

        let unregisters = groups_named(trace, "global-shortcut-unregister");
        assert_eq!(unregisters.len(), 2, "{unregisters:#?}");
        assert_unregister_group(trace, &unregisters[0], "drop", "unregistered");
        assert_unregister_group(trace, &unregisters[1], "close", "unregistered");

        assert_press_trace_lines(trace, 4, "active-case");
        assert!(
            filtered_warnings(trace).is_empty(),
            "active case must emit no warnings: {:?}",
            filtered_warnings(trace)
        );
        trace.assert_no_errors();
        assert_privacy_clean(trace, "active-case");
    });
}

// ---------------------------------------------------------------------------
// 5. Quit and window close release a registered shortcut.
// ---------------------------------------------------------------------------

#[test]
fn quit_releases_registered_shortcut_with_quit_cause() {
    let _guard = GlobalShortcutsTourGuard::acquire();

    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(Some("active"));
        let backend = tour.backend().clone();
        backend.set_native_details(planted_details());

        tour.press(CHOICE_F8);
        tour.press(BTN_REGISTER);
        assert_eq!(backend.active_chords(), vec![chord(CHORD_F8)]);
        assert_status_registered(&mut tour, "quit-before-quit");

        backend.press_chord(CHORD_F8);
        tour.pump_and_redraw();
        assert_eq!(read_press_count(&mut tour), 1);

        backend.clear_operations();
        tour.quit();

        assert!(
            backend.active_chords().is_empty(),
            "quitting with a registered shortcut must release it"
        );
        assert!(
            matches!(
                backend.operations().as_slice(),
                [GlobalShortcutOp::Unregister { chord: c, .. }] if *c == chord(CHORD_F8)
            ),
            "quit must unregister f8; got {:?}",
            backend.operations()
        );

        let registers = groups_named(trace, "global-shortcut-register");
        assert_eq!(registers.len(), 1, "{registers:#?}");
        assert_register_group(trace, &registers[0], "registered");

        let unregisters = groups_named(trace, "global-shortcut-unregister");
        assert_eq!(unregisters.len(), 1, "{unregisters:#?}");
        assert_unregister_group(trace, &unregisters[0], "quit", "unregistered");

        assert_press_trace_lines(trace, 1, "quit-case");
        assert!(
            filtered_warnings(trace).is_empty(),
            "quit case must emit no warnings: {:?}",
            filtered_warnings(trace)
        );
        trace.assert_no_errors();
        assert_privacy_clean(trace, "quit-case");
    });
}

#[test]
fn closing_card_window_releases_registered_shortcut_once() {
    let _guard = GlobalShortcutsTourGuard::acquire();

    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(Some("active"));
        let backend = tour.backend().clone();
        backend.set_native_details(planted_details());

        tour.press(CHOICE_F9);
        tour.press(BTN_REGISTER);
        assert_eq!(backend.active_chords(), vec![chord(CHORD_F9)]);

        backend.clear_operations();
        let window: AnyWindowHandle = tour.app.window().into();
        window
            .update(&mut tour.cx, |_, window, _| window.remove_window())
            .unwrap();
        tour.cx.run_until_parked();

        assert!(
            backend.active_chords().is_empty(),
            "closing the card's window must release the registered shortcut"
        );
        assert!(
            matches!(
                backend.operations().as_slice(),
                [GlobalShortcutOp::Unregister { chord: c, .. }] if *c == chord(CHORD_F9)
            ),
            "closing the card's window must unregister f9; got {:?}",
            backend.operations()
        );

        // Stale press after window close must be ignored cleanly.
        backend.press_chord(CHORD_F9);
        tour.cx.run_until_parked();

        // Quitting afterward must not release a second time.
        tour.quit();

        let unregisters = groups_named(trace, "global-shortcut-unregister");
        assert_eq!(
            unregisters.len(),
            1,
            "closing the window and then quitting must release exactly once: {unregisters:#?}"
        );
        let cause = unregisters[0]
            .fields
            .get("cause")
            .map(|v| clean_field(v))
            .unwrap_or("");
        assert!(
            cause == "drop" || cause == "close",
            "closing the card's window must unregister with cause drop or close; got {cause:?}"
        );
        assert_unregister_group(trace, &unregisters[0], cause, "unregistered");

        assert!(
            filtered_warnings(trace).is_empty(),
            "window-close case must emit no warnings: {:?}",
            filtered_warnings(trace)
        );
        trace.assert_no_errors();
        assert_privacy_clean(trace, "window-close-case");
    });
}

// ---------------------------------------------------------------------------
// 6. `conflict`: reserved chord refuses with "Taken by another application",
//    counts nothing, and succeeds once freed.
// ---------------------------------------------------------------------------

#[test]
fn conflict_case_shows_taken_by_another_application_and_succeeds_after_release() {
    let _guard = GlobalShortcutsTourGuard::acquire();

    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(Some("conflict"));
        let backend = tour.backend().clone();
        backend.set_native_details(planted_details());

        backend.reserve_system_chord(CHORD_F9);
        tour.press(CHOICE_F9);
        tour.press(BTN_REGISTER);

        assert!(
            backend.active_chords().is_empty(),
            "conflicting chord must not become registered"
        );
        assert_status_conflict(&mut tour, "conflict-initial");
        backend.press_chord(CHORD_F9);
        tour.pump_and_redraw();
        assert_eq!(
            read_press_count(&mut tour),
            0,
            "conflicting registration must count nothing"
        );

        // Free the chord and retry Register -> succeeds and counts presses.
        backend.release_system_chord(CHORD_F9);
        tour.press(BTN_REGISTER);

        assert_eq!(backend.active_chords(), vec![chord(CHORD_F9)]);
        assert_status_registered(&mut tour, "conflict-after-retry");
        backend.press_chord(CHORD_F9);
        tour.pump_and_redraw();
        assert_eq!(
            read_press_count(&mut tour),
            1,
            "retried registration after conflict is freed must count presses"
        );

        // Switching to a reserved chord releases the old one first and leaves none active.
        backend.reserve_system_chord(CHORD_F10);
        backend.clear_operations();
        tour.press(CHOICE_F10);

        assert!(
            backend.active_chords().is_empty(),
            "switching to a conflicting chord must release the old one and leave none active"
        );
        assert!(
            matches!(
                backend.operations().as_slice(),
                [GlobalShortcutOp::Unregister { chord: c, .. }] if *c == chord(CHORD_F9)
            ),
            "switching to a conflicting chord must unregister f9 first; got {:?}",
            backend.operations()
        );
        assert_status_conflict(&mut tour, "conflict-on-switch");
        backend.press_chord(CHORD_F9);
        backend.press_chord(CHORD_F10);
        tour.pump_and_redraw();
        assert_eq!(
            read_press_count(&mut tour),
            1,
            "neither old nor conflicting chord may count after a refused switch"
        );

        // Free f10, register it, then verify quit releases it with cause=quit.
        backend.release_system_chord(CHORD_F10);
        tour.press(BTN_REGISTER);
        assert_eq!(backend.active_chords(), vec![chord(CHORD_F10)]);
        assert_status_registered(&mut tour, "conflict-after-f10-retry");

        tour.quit();
        assert!(backend.active_chords().is_empty());

        let registers = groups_named(trace, "global-shortcut-register");
        assert_eq!(registers.len(), 4, "{registers:#?}");
        assert_register_group(trace, &registers[0], "conflict");
        assert_refusal_info(trace, &registers[0], "conflict");
        assert_register_group(trace, &registers[1], "registered");
        assert_register_group(trace, &registers[2], "conflict");
        assert_refusal_info(trace, &registers[2], "conflict");
        assert_register_group(trace, &registers[3], "registered");

        let unregisters = groups_named(trace, "global-shortcut-unregister");
        assert_eq!(unregisters.len(), 2, "{unregisters:#?}");
        assert_unregister_group(trace, &unregisters[0], "drop", "unregistered");
        assert_unregister_group(trace, &unregisters[1], "quit", "unregistered");

        assert_press_trace_lines(trace, 1, "conflict-case");
        assert!(
            filtered_warnings(trace).is_empty(),
            "conflict case must emit no warnings: {:?}",
            filtered_warnings(trace)
        );
        trace.assert_no_errors();
        assert_privacy_clean(trace, "conflict-case");
    });
}

// ---------------------------------------------------------------------------
// 7. `unavailable`: shows "Unavailable" with reason, keeps Register enabled,
//    and counts no presses.
// ---------------------------------------------------------------------------

#[test]
fn unavailable_case_shows_reason_keeps_register_enabled_and_counts_no_presses() {
    let _guard = GlobalShortcutsTourGuard::acquire();

    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(Some("unavailable"));
        let backend = tour.backend().clone();
        backend.set_native_details(planted_details());

        // 1. Wayland session -> "Unavailable" + "Wayland ...", no presses.
        backend.set_unavailable(Some(GlobalShortcutUnavailable::Wayland));
        tour.press(CHOICE_F9);
        tour.press(BTN_REGISTER);

        assert!(backend.active_chords().is_empty());
        assert_status_unavailable(&mut tour, "wayland", "unavailable-wayland");
        backend.press_chord(CHORD_F9);
        tour.pump_and_redraw();
        assert_eq!(
            read_press_count(&mut tour),
            0,
            "unavailable backend must count no presses"
        );

        // 2. Register stays enabled: switching reason to NoService and clicking Register again
        //    tries again and updates the displayed reason.
        backend.set_unavailable(Some(GlobalShortcutUnavailable::NoService));
        tour.press(BTN_REGISTER);

        assert!(backend.active_chords().is_empty());
        assert_status_unavailable(&mut tour, "no service", "unavailable-no-service");
        backend.press_chord(CHORD_F9);
        tour.pump_and_redraw();
        assert_eq!(read_press_count(&mut tour), 0);

        // 3. Clearing unavailability allows Register retry to succeed.
        backend.set_unavailable(None);
        tour.press(BTN_REGISTER);

        assert_eq!(backend.active_chords(), vec![chord(CHORD_F9)]);
        assert_status_registered(&mut tour, "unavailable-after-recovery");
        backend.press_chord(CHORD_F9);
        tour.pump_and_redraw();
        assert_eq!(read_press_count(&mut tour), 1);

        tour.quit();
        assert!(backend.active_chords().is_empty());

        let registers = groups_named(trace, "global-shortcut-register");
        assert_eq!(registers.len(), 3, "{registers:#?}");
        assert_register_group(trace, &registers[0], "unavailable");
        assert_refusal_info(trace, &registers[0], "wayland");
        assert_register_group(trace, &registers[1], "unavailable");
        assert_refusal_info(trace, &registers[1], "no-service");
        assert_register_group(trace, &registers[2], "registered");

        let unregisters = groups_named(trace, "global-shortcut-unregister");
        assert_eq!(unregisters.len(), 1, "{unregisters:#?}");
        assert_unregister_group(trace, &unregisters[0], "quit", "unregistered");

        assert_press_trace_lines(trace, 1, "unavailable-case");
        assert!(
            filtered_warnings(trace).is_empty(),
            "unavailable case must emit no warnings: {:?}",
            filtered_warnings(trace)
        );
        trace.assert_no_errors();
        assert_privacy_clean(trace, "unavailable-case");
    });
}
