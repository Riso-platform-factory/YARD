#![cfg(feature = "dev")]

//! Integration and template tests for `examples/dock_taskbar_tour` (`dock-taskbar` #72 part C):
//! - unset `DOCK_TASKBAR_TOUR` does nothing, draws nothing, touches no backend, and logs no warning;
//! - unknown `DOCK_TASKBAR_TOUR` logs a `WARN`, draws nothing, and touches no backend;
//! - each case (`badge`, `progress`, `attention`) draws one card titled `"Dock and taskbar"` on
//!   the tour card template (`docs/src/development/ui-design-rules.md`) with the controls listed
//!   in the tour README (`examples/dock_taskbar_tour/README.md`);
//! - pressing controls routes through `yard_shell::Extension` (`set_dock_badge`,
//!   `set_taskbar_progress`, `request_dock_attention`, `cancel_dock_attention`) to the memory
//!   backend (`TestApp::dock_taskbar_backend`):
//!   - `badge`: 0, 1, 120, plus unavailable handling, with the full count and result in the card's
//!     status line;
//!   - `progress`: none, indeterminate, 40 %, error, and paused, plus unavailable states shown
//!     without losing the last working progress state;
//!   - `attention`: requested after 3 seconds on the fake clock, `AlreadyActive` on a second press
//!     while active (and when the window stays active), ended by window activation, unavailable
//!     shown, and never activating a window;
//! - closing the card and quitting each clear everything the tour set (badge, progress, active
//!   attention, and any pending 3-second attention timer);
//! - no count, percentage, window title, or native detail leaks into any log line; nothing
//!   touches the host.
//!
//! Assumed seams for `examples/dock_taskbar_tour`:
//! - Added as optional dependency `dock_taskbar_tour` in `app/yard/Cargo.toml` (enabled under
//!   feature `dev`) and registered once in `app/yard/src/dev/review.rs` as
//!   `("dock_taskbar_tour", dock_taskbar_tour::init)`.
//! - Card prefix: `dock-taskbar-tour` (`dock-taskbar-tour-card`, `dock-taskbar-tour-title`,
//!   `dock-taskbar-tour-group-<n>`, `dock-taskbar-tour-group-<n>-heading`,
//!   `dock-taskbar-tour-group-<n>-status`), title `"Dock and taskbar"`.
//! - Non-numeric button IDs / debug selectors (so `yard_ui::button`'s `button-click` span never
//!   logs a count or percentage) with exact README labels:
//!   - `badge`:
//!     - `("dock-taskbar-tour-badge-clear", "0")`
//!     - `("dock-taskbar-tour-badge-one", "1")`
//!     - `("dock-taskbar-tour-badge-many", "120")`
//!   - `progress`:
//!     - `("dock-taskbar-tour-progress-none", "None")`
//!     - `("dock-taskbar-tour-progress-indeterminate", "Indeterminate")`
//!     - `("dock-taskbar-tour-progress-normal", "40 %")`
//!     - `("dock-taskbar-tour-progress-error", "Error")` (sends `TaskbarProgress::Error(p)` with `1..=100`)
//!     - `("dock-taskbar-tour-progress-paused", "Paused")` (sends `TaskbarProgress::Paused(p)` with `1..=100`)
//!   - `attention`:
//!     - `("dock-taskbar-tour-attention-request", "Request attention in 3 seconds")`
//!   - All three cases include `("dock-taskbar-tour-close-card", "Close the card")` (wrapped with
//!     debug selector `"dock-taskbar-tour-close-card"`), closing the card and clearing any badge,
//!     progress, active attention request, or pending 3-second attention timer.
//! - Status line (`yard_ui::StatusLine`, 12 px) wording:
//!   - `badge`: includes the full count (`"0"`, `"1"`, `"120"`) and result (`"submitted"` /
//!     `"cleared"` / `"unavailable"`).
//!   - `progress`: includes the mode and result (`"submitted"` / `"cleared"`), and `"unavailable"`
//!     when the backend returns `DockTaskbarResult::Unavailable(_)`.
//!   - `attention`: shows requested/active after the 3-second request succeeds, `"already active"`
//!     on `DockAttentionResult::AlreadyActive`, and `"unavailable"` on
//!     `DockAttentionResult::Unavailable(_)`.

mod tour_cards_support;

use gpui::{AnyWindowHandle, Subscription, TestAppContext, VisualTestContext, px};
use serde_json::json;
use std::{
    cell::Cell,
    env,
    ffi::OsString,
    fmt::Write as _,
    rc::Rc,
    sync::{Arc, OnceLock},
    time::Duration,
};
use tour_cards_support::{
    BootedTour, RenderTrace, TourSpec, approx, contains_rect, lock_tests, no_menus,
    verify_tour_card_template_with_env,
    window_bars_support::{TextRecorder, bounds, click, draw, resize},
};
use tracing::Level;
use yard_shell::{
    DockTaskbarBackend, DockTaskbarNativeDetails, DockTaskbarOp, DockTaskbarResult,
    DockTaskbarUnavailable, TaskbarProgress,
};
use yard_test::{TestApp, Trace, TraceGroup, capture_logs_on_all_threads};
use yard_ui::{A11yPreferences, set_system_a11y_preferences_for_test};

const ENV: &str = "DOCK_TASKBAR_TOUR";
const EXT_NAME: &str = "dock_taskbar_tour";
const PREFIX: &str = "dock-taskbar-tour";
const TITLE: &str = "Dock and taskbar";

const BADGE_0: (&str, &str) = ("dock-taskbar-tour-badge-clear", "0");
const BADGE_1: (&str, &str) = ("dock-taskbar-tour-badge-one", "1");
const BADGE_120: (&str, &str) = ("dock-taskbar-tour-badge-many", "120");

const PROGRESS_NONE: (&str, &str) = ("dock-taskbar-tour-progress-none", "None");
const PROGRESS_INDETERMINATE: (&str, &str) =
    ("dock-taskbar-tour-progress-indeterminate", "Indeterminate");
const PROGRESS_40: (&str, &str) = ("dock-taskbar-tour-progress-normal", "40 %");
const PROGRESS_ERROR: (&str, &str) = ("dock-taskbar-tour-progress-error", "Error");
const PROGRESS_PAUSED: (&str, &str) = ("dock-taskbar-tour-progress-paused", "Paused");

const ATTENTION_REQUEST: (&str, &str) = (
    "dock-taskbar-tour-attention-request",
    "Request attention in 3 seconds",
);
const CLOSE_CARD: (&str, &str) = ("dock-taskbar-tour-close-card", "Close the card");

const CANARY_WINDOW_TITLE: &str = "Secret Dock Inbox - Q4 Board Memo 8c4e";
const CANARY_WINDOW_HANDLE: &str = "HWND(0xDEAD_BEEF_7331)";
const CANARY_DESKTOP_PATH: &str = "/Users/canary/Applications/SecretDock.app/secret.desktop";
const CANARY_NATIVE_ERROR: &str = "HRESULT(0x80070005): CANARY_DOCK_ERR_8f2a";
const CANARY_DBUS_PAYLOAD: &str = "application://canary.secret.desktop {count: 120, progress: 0.4}";

const ALL_NATIVE_CANARIES: [&str; 5] = [
    CANARY_WINDOW_TITLE,
    CANARY_WINDOW_HANDLE,
    CANARY_DESKTOP_PATH,
    CANARY_NATIVE_ERROR,
    CANARY_DBUS_PAYLOAD,
];

fn planted_details() -> DockTaskbarNativeDetails {
    DockTaskbarNativeDetails {
        window_handle: Some(CANARY_WINDOW_HANDLE.to_owned()),
        desktop_path: Some(CANARY_DESKTOP_PATH.to_owned()),
        native_error: Some(CANARY_NATIVE_ERROR.to_owned()),
        dbus_payload: Some(CANARY_DBUS_PAYLOAD.to_owned()),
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
            "register examples/dock_taskbar_tour as \"dock_taskbar_tour\" exactly once in app/yard/src/dev/review.rs"
        );
        registered
    })
}

fn spec() -> TourSpec {
    TourSpec::simple(EXT_NAME, PREFIX, ENV, "badge", registered_extensions())
        .with_expected_titles(&[TITLE])
}

// All tests in this binary hold `lock_tests()` while mutating process environment variables.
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

struct LiveTour {
    _env: Environment,
    cx: TestAppContext,
    app: TestApp,
    backend: DockTaskbarBackend,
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
        let backend = app.dock_taskbar_backend().clone();
        backend.set_native_details(planted_details());
        let window: AnyWindowHandle = app.window().into();
        // Window dimensions deliberately avoid containing "40" or "120".
        resize(window, &mut cx, 960., 780.);
        let mut tour = Self {
            _env: env,
            cx,
            app,
            backend,
            text,
        };
        tour.activate_window();
        tour.redraw();
        tour
    }

    fn visual(&self) -> VisualTestContext {
        self.app.visual(&self.cx)
    }

    fn backend(&self) -> &DockTaskbarBackend {
        &self.backend
    }

    fn set_window_title(&mut self, title: &str) {
        let window: AnyWindowHandle = self.app.window().into();
        window
            .update(&mut self.cx, |_, window, _| window.set_window_title(title))
            .unwrap();
        self.redraw();
    }

    fn activate_window(&mut self) {
        self.visual().update(|window, _| window.activate_window());
        self.cx.run_until_parked();
    }

    fn deactivate_window(&mut self) {
        self.visual().deactivate_window();
        self.cx.run_until_parked();
    }

    fn is_window_active(&mut self) -> bool {
        self.visual().update(|window, _| window.is_window_active())
    }

    fn observe_activations(&mut self) -> (Rc<Cell<usize>>, Subscription) {
        let activations = Rc::new(Cell::new(0usize));
        let counter = activations.clone();
        let sub = self
            .app
            .window()
            .update(&mut self.cx, |_, window, cx| {
                cx.observe_window_activation(window, move |_, window, _| {
                    if window.is_window_active() {
                        counter.set(counter.get() + 1);
                    }
                })
            })
            .unwrap();
        (activations, sub)
    }

    fn advance_clock(&mut self, duration: Duration) {
        self.cx.executor().advance_clock(duration);
        self.pump_and_redraw();
    }

    fn pump_and_redraw(&mut self) {
        self.cx.run_until_parked();
        self.redraw();
    }

    fn redraw(&mut self) {
        let window: AnyWindowHandle = self.app.window().into();
        if self.cx.windows().contains(&window) {
            draw(window, &mut self.cx);
        } else {
            self.cx.run_until_parked();
        }
    }

    fn press(&mut self, selector: &'static str) {
        self.activate_window();
        self.redraw();
        click(&mut self.visual(), selector);
        self.pump_and_redraw();
    }

    fn press_without_activating(&mut self, selector: &'static str) {
        self.redraw();
        click(&mut self.visual(), selector);
        self.pump_and_redraw();
    }

    /// Returns all lines shaped at 12 px (`LabelSize::Small` at 16 px rem, used by
    /// `yard_ui::StatusLine` and section headings), excluding 14 px button labels and the 16 px
    /// card title.
    fn small_lines(&mut self) -> Vec<String> {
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

fn groups_named(trace: &Trace, name: &str) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.name == name)
        .collect()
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
        last.fields
            .get("result")
            .map(|value| value.trim_matches('"')),
        Some(expected_result),
        "terminal line of {} must carry result={expected_result:?}: {lines:#?}",
        group.name
    );
}

fn assert_badge_group(trace: &Trace, group: &TraceGroup, expected_clear: &str, expected: &str) {
    assert_eq!(group.name, "dock-badge-set");
    assert_eq!(group.level, Level::INFO);
    assert_eq!(
        group.fields.get("extension").map(String::as_str),
        Some(EXT_NAME),
        "dock-badge-set must come from {EXT_NAME}: {group:#?}"
    );
    assert_eq!(
        group.fields.get("backend").map(String::as_str),
        Some("memory"),
        "tests must run strictly on the memory backend: {group:#?}"
    );
    assert_eq!(
        group.fields.get("clear").map(String::as_str),
        Some(expected_clear),
        "dock-badge-set must carry clear={expected_clear:?}: {group:#?}"
    );
    assert_eq!(
        group.fields.len(),
        3,
        "dock-badge-set must carry only extension, backend, clear: {group:#?}"
    );
    assert_terminal_debug_result(trace, group, expected);
}

fn assert_progress_group(trace: &Trace, group: &TraceGroup, expected_mode: &str, expected: &str) {
    assert_eq!(group.name, "taskbar-progress-set");
    assert_eq!(group.level, Level::INFO);
    assert_eq!(
        group.fields.get("extension").map(String::as_str),
        Some(EXT_NAME),
        "taskbar-progress-set must come from {EXT_NAME}: {group:#?}"
    );
    assert_eq!(
        group.fields.get("backend").map(String::as_str),
        Some("memory"),
        "tests must run strictly on the memory backend: {group:#?}"
    );
    assert_eq!(
        group.fields.get("mode").map(String::as_str),
        Some(expected_mode),
        "taskbar-progress-set must carry mode={expected_mode:?}: {group:#?}"
    );
    assert_eq!(
        group.fields.len(),
        3,
        "taskbar-progress-set must carry only extension, backend, mode: {group:#?}"
    );
    assert_terminal_debug_result(trace, group, expected);
}

fn assert_attention_group(trace: &Trace, group: &TraceGroup, expected_op: &str, expected: &str) {
    assert_eq!(group.name, "dock-attention");
    assert_eq!(group.level, Level::INFO);
    assert_eq!(
        group.fields.get("extension").map(String::as_str),
        Some(EXT_NAME),
        "dock-attention must come from {EXT_NAME}: {group:#?}"
    );
    assert_eq!(
        group.fields.get("backend").map(String::as_str),
        Some("memory"),
        "tests must run strictly on the memory backend: {group:#?}"
    );
    assert_eq!(
        group.fields.get("operation").map(String::as_str),
        Some(expected_op),
        "dock-attention must carry operation={expected_op:?}: {group:#?}"
    );
    assert_eq!(
        group.fields.len(),
        3,
        "dock-attention must carry only extension, backend, operation: {group:#?}"
    );
    assert_terminal_debug_result(trace, group, expected);
}

fn assert_quit_clear_group(trace: &Trace) {
    let clears = groups_named(trace, "dock-taskbar-clear");
    assert_eq!(
        clears.len(),
        1,
        "quit must emit one dock-taskbar-clear group: {clears:#?}"
    );
    let clear = &clears[0];
    assert_eq!(clear.level, Level::INFO);
    assert_eq!(
        clear.fields.get("backend").map(String::as_str),
        Some("memory"),
        "dock-taskbar-clear must run on the memory backend: {clear:#?}"
    );
    assert_eq!(clear.fields.get("reason").map(String::as_str), Some("quit"));
    assert_eq!(clear.fields.len(), 2, "{clear:#?}");
    assert_terminal_debug_result(trace, clear, "cleared");
}

fn assert_clear_before_close_connection(backend: &DockTaskbarBackend, context: &str) {
    assert!(
        backend.connection_closed(),
        "{context}: quit must close the dock-taskbar connection"
    );
    let ops = backend.operations();
    let clear_pos = ops.iter().rposition(|op| *op == DockTaskbarOp::ClearAll);
    let close_pos = ops
        .iter()
        .rposition(|op| *op == DockTaskbarOp::CloseConnection);
    assert!(
        matches!((clear_pos, close_pos), (Some(c), Some(k)) if c < k),
        "{context}: quit must clear everything before closing the connection; ops={ops:?}"
    );
}

fn is_dock_or_tour_target(target: &str) -> bool {
    target.starts_with(EXT_NAME) || target.contains("dock_taskbar")
}

fn is_dock_span_name(name: &str) -> bool {
    matches!(
        name,
        "dock-badge-set" | "taskbar-progress-set" | "dock-attention" | "dock-taskbar-clear"
    )
}

fn has_token(text: &str, token: &str) -> bool {
    text.split(|ch: char| !ch.is_ascii_alphanumeric())
        .any(|part| part.eq_ignore_ascii_case(token))
}

fn changed_lines(initial: &[String], current: &[String]) -> Vec<String> {
    current
        .iter()
        .filter(|line| !initial.contains(line))
        .cloned()
        .collect()
}

/// Verifies the logging redaction rules from `docs/src/development/dock-taskbar.md`:
/// - no window title or native detail anywhere in the entire trace or diagnostic log;
/// - no count, percentage, or forbidden numeric token in any dock-taskbar or tour span, line,
///   or diagnostic record.
fn assert_no_sensitive_data_in_logs(
    trace: &Trace,
    context: &str,
    forbidden_substrings: &[&str],
    forbidden_tokens: &[&str],
) {
    let mut global_dump = String::new();
    for group in trace.groups() {
        let _ = write!(global_dump, "group({} {:?}) ", group.name, group.fields);
    }
    for line in trace.lines() {
        let _ = write!(global_dump, "line({:?} {:?}) ", line.message, line.fields);
    }
    for record in trace.records() {
        let _ = write!(global_dump, "record({:?}) ", record.message);
    }
    for secret in ALL_NATIVE_CANARIES {
        assert!(
            !global_dump.contains(secret),
            "{context}: forbidden text {secret:?} leaked into logs:\n{global_dump}"
        );
    }

    let dock_group_ids: Vec<u64> = trace
        .groups()
        .into_iter()
        .filter(|group| is_dock_span_name(&group.name) || is_dock_or_tour_target(&group.target))
        .map(|group| group.id)
        .collect();

    const FORBIDDEN_FIELD_KEYS: [&str; 7] = [
        "count",
        "badge",
        "percent",
        "percentage",
        "progress",
        "title",
        "window_title",
    ];

    let mut dock_dump = String::new();
    for group in trace.groups() {
        if dock_group_ids.contains(&group.id) {
            for key in group.fields.keys() {
                assert!(
                    !FORBIDDEN_FIELD_KEYS.contains(&key.as_str()),
                    "{context}: forbidden field {key:?} in group {group:#?}"
                );
            }
            let _ = write!(dock_dump, "group({} {:?}) ", group.name, group.fields);
        }
    }
    for line in trace.lines() {
        let in_dock_group = line.group.is_some_and(|id| dock_group_ids.contains(&id));
        if in_dock_group || is_dock_or_tour_target(&line.target) {
            for key in line.fields.keys() {
                assert!(
                    !FORBIDDEN_FIELD_KEYS.contains(&key.as_str()),
                    "{context}: forbidden field {key:?} in line {line:#?}"
                );
            }
            let _ = write!(dock_dump, "line({:?} {:?}) ", line.message, line.fields);
        }
    }
    for record in trace.records() {
        if is_dock_or_tour_target(&record.target) {
            let _ = write!(dock_dump, "record({:?}) ", record.message);
        }
    }

    for &needle in forbidden_substrings {
        assert!(
            !needle.is_empty(),
            "{context}: forbidden substring must not be empty"
        );
        assert!(
            !dock_dump.contains(needle),
            "{context}: forbidden value {needle:?} leaked into dock/tour logs:\n{dock_dump}"
        );
    }
    for &token in forbidden_tokens {
        assert!(
            !has_token(&dock_dump, token),
            "{context}: forbidden numeric token {token:?} leaked into dock/tour logs:\n{dock_dump}"
        );
    }
}

fn assert_no_network_probes(trace: &Trace, context: &str) {
    for group in trace.groups() {
        assert!(
            !matches!(
                group.name.as_str(),
                "http-request" | "sse-stream" | "sse-connect" | "websocket-connection"
            ),
            "{context}: tour must never probe a server, saw span {group:#?}"
        );
    }
}

// ---------------------------------------------------------------------------
// 1. Unset & unknown DOCK_TASKBAR_TOUR cases.
// ---------------------------------------------------------------------------

#[test]
fn unset_draws_nothing_unknown_draws_one_refusal_card_and_warns() {
    let _lock = lock_tests();
    let mut env = Environment::new();
    env.set(ENV, None);

    let spec = spec();
    let baseline = BootedTour::open_custom(&[], None, &[], 16., 960., 780.).shaped_lines();

    for case in [None, Some("not-a-dock-taskbar-case")] {
        env.set(ENV, None);
        capture_logs_on_all_threads(|trace| {
            let mut tour = BootedTour::open_with_env(spec, case, 16., 960., 780.);
            let render = RenderTrace::default();
            tour.redraw_capturing_in(trace, &render);

            assert_eq!(
                render.snapshot().cards,
                usize::from(case.is_some()),
                "case={case:?}"
            );
            assert!(
                tour.visual().debug_bounds(spec.card_selector()).is_none(),
                "case={case:?} must not draw a card"
            );
            tour_cards_support::assert_refused_page(
                &mut tour,
                &baseline,
                "dock_taskbar_tour",
                case.is_some(),
            );
            assert_eq!(tour.cx.windows().len(), 1);

            let backend = tour.app.dock_taskbar_backend();
            assert_eq!(backend.badge(), 0, "case={case:?}");
            assert_eq!(backend.progress(), TaskbarProgress::None, "case={case:?}");
            assert!(!backend.attention_active(), "case={case:?}");
            assert!(
                backend.operations().is_empty(),
                "case={case:?} must touch no backend operation, saw {:?}",
                backend.operations()
            );
            assert!(
                groups_named(trace, "dock-badge-set").is_empty()
                    && groups_named(trace, "taskbar-progress-set").is_empty()
                    && groups_named(trace, "dock-attention").is_empty(),
                "case={case:?} must emit no dock-taskbar operation groups"
            );

            assert_no_network_probes(trace, "unset-or-unknown");
            trace.assert_no_errors();

            let warned = trace.records().iter().any(|record| {
                record.level == log::Level::Warn
                    && (record.target.starts_with(EXT_NAME) || record.message.contains(ENV))
            }) || trace.lines().iter().any(|line| {
                line.level == Level::WARN
                    && (line.target.starts_with(EXT_NAME)
                        || line.message.contains(ENV)
                        || line.fields.values().any(|value| value == ENV))
            });
            assert_eq!(
                warned,
                case.is_some(),
                "only an unknown {ENV} case must emit a WARN (case={case:?}, records={:#?}, lines={:#?})",
                trace.records(),
                trace.lines()
            );

            assert!(!tour.cx.did_prompt_for_paths());
            assert!(!tour.cx.did_prompt_for_new_path());
            assert_eq!(tour.cx.opened_url(), None);

            tour.cx.quit();
            tour.cx.run_until_parked();
        });
    }
}

// ---------------------------------------------------------------------------
// 2. Tour card template and per-case controls.
// ---------------------------------------------------------------------------

#[test]
fn each_case_draws_one_template_card_with_its_controls() {
    let _lock = lock_tests();
    let mut env = Environment::new();
    env.set(ENV, None);

    const BADGE_EXTRA: [&str; 4] = [BADGE_0.0, BADGE_1.0, BADGE_120.0, CLOSE_CARD.0];
    const PROGRESS_EXTRA: [&str; 6] = [
        PROGRESS_NONE.0,
        PROGRESS_INDETERMINATE.0,
        PROGRESS_40.0,
        PROGRESS_ERROR.0,
        PROGRESS_PAUSED.0,
        CLOSE_CARD.0,
    ];
    const ATTENTION_EXTRA: [&str; 2] = [ATTENTION_REQUEST.0, CLOSE_CARD.0];

    struct CaseCheck {
        case: &'static str,
        spec: TourSpec,
        expected: &'static [(&'static str, &'static str)],
        forbidden: &'static [(&'static str, &'static str)],
    }

    let cases = [
        CaseCheck {
            case: "badge",
            spec: spec().with_extra_children(&BADGE_EXTRA),
            expected: &[BADGE_0, BADGE_1, BADGE_120, CLOSE_CARD],
            forbidden: &[
                PROGRESS_NONE,
                PROGRESS_INDETERMINATE,
                PROGRESS_40,
                PROGRESS_ERROR,
                PROGRESS_PAUSED,
                ATTENTION_REQUEST,
            ],
        },
        CaseCheck {
            case: "progress",
            spec: spec().with_extra_children(&PROGRESS_EXTRA),
            expected: &[
                PROGRESS_NONE,
                PROGRESS_INDETERMINATE,
                PROGRESS_40,
                PROGRESS_ERROR,
                PROGRESS_PAUSED,
                CLOSE_CARD,
            ],
            forbidden: &[BADGE_0, BADGE_1, BADGE_120, ATTENTION_REQUEST],
        },
        CaseCheck {
            case: "attention",
            spec: spec()
                .single_control()
                .with_extra_children(&ATTENTION_EXTRA),
            expected: &[ATTENTION_REQUEST, CLOSE_CARD],
            forbidden: &[
                BADGE_0,
                BADGE_1,
                BADGE_120,
                PROGRESS_NONE,
                PROGRESS_INDETERMINATE,
                PROGRESS_40,
                PROGRESS_ERROR,
                PROGRESS_PAUSED,
            ],
        },
    ];

    for CaseCheck {
        case,
        spec: case_spec,
        expected: expected_controls,
        forbidden: forbidden_controls,
    } in cases
    {
        env.set(ENV, None);
        verify_tour_card_template_with_env(case_spec, case);

        env.set(ENV, None);
        let mut tour = BootedTour::open_with_env(case_spec, Some(case), 16., 960., 780.);
        let render = RenderTrace::default();
        tour.redraw_capturing(&render);
        assert_eq!(
            render.snapshot().cards,
            1,
            "{case}: expected exactly one yard_ui::Card"
        );

        let lines = tour.shaped_lines();
        assert_eq!(
            lines.iter().filter(|line| line.as_str() == TITLE).count(),
            2,
            "{case}: expected exactly one {TITLE:?} card title; shaped={lines:?}"
        );

        let mut visual = tour.visual();
        let card = bounds(&mut visual, case_spec.card_selector());
        for &(selector, label) in expected_controls {
            let rect = bounds(&mut visual, selector);
            assert!(
                contains_rect(card, rect),
                "{case}: control {selector} ({rect:?}) must sit inside card ({card:?})"
            );
            assert!(
                lines.iter().any(|line| line == label),
                "{case}: expected button label {label:?} for {selector}; shaped={lines:?}"
            );
        }
        for &(selector, _) in forbidden_controls {
            assert!(
                visual.debug_bounds(selector).is_none(),
                "{case}: must not draw another case's control {selector}"
            );
        }

        let backend = tour.app.dock_taskbar_backend();
        assert!(
            backend.operations().is_empty(),
            "{case}: opening the card must not write to the backend before a button is pressed: {:?}",
            backend.operations()
        );
        assert_eq!(backend.badge(), 0);
        assert_eq!(backend.progress(), TaskbarProgress::None);
        assert!(!backend.attention_active());

        drop(visual);
        tour.cx.quit();
        tour.cx.run_until_parked();
    }
}

// ---------------------------------------------------------------------------
// 3. `badge`: 0 / 1 / 120 through Extension handle, full count & result in
//    status line, unavailable state, and no count in logs.
// ---------------------------------------------------------------------------

#[test]
fn badge_case_sets_0_1_120_updates_status_and_redacts_logs() {
    let _lock = lock_tests();

    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(Some("badge"));
        tour.set_window_title(CANARY_WINDOW_TITLE);
        let backend = tour.backend().clone();

        assert_eq!(backend.badge(), 0);
        assert!(backend.operations().is_empty());

        // Press "1".
        tour.press(BADGE_1.0);
        assert_eq!(backend.badge(), 1);
        assert_eq!(backend.operations(), vec![DockTaskbarOp::SetBadge(1)]);
        let small = tour.small_lines();
        assert!(
            small
                .iter()
                .any(|line| has_token(line, "1") && line.to_ascii_lowercase().contains("submitted")),
            "badge=1 status line must report count 1 and result; small_lines={small:?}"
        );

        // Press "120" -> memory backend receives 120, status line reports full count "120" & result.
        tour.press(BADGE_120.0);
        assert_eq!(backend.badge(), 120);
        assert_eq!(
            backend.operations(),
            vec![DockTaskbarOp::SetBadge(1), DockTaskbarOp::SetBadge(120)]
        );
        let small = tour.small_lines();
        assert!(
            small.iter().any(|line| {
                has_token(line, "120") && line.to_ascii_lowercase().contains("submitted")
            }),
            "badge=120 status line must report full count 120 and result; small_lines={small:?}"
        );

        // Press "0" -> clears badge to 0, status line reports 0 and result.
        tour.press(BADGE_0.0);
        assert_eq!(backend.badge(), 0);
        assert_eq!(
            backend.operations(),
            vec![
                DockTaskbarOp::SetBadge(1),
                DockTaskbarOp::SetBadge(120),
                DockTaskbarOp::SetBadge(0),
            ]
        );
        let small = tour.small_lines();
        assert!(
            small.iter().any(|line| {
                let lower = line.to_ascii_lowercase();
                has_token(line, "0") && (lower.contains("submitted") || lower.contains("cleared"))
            }),
            "badge=0 status line must report count 0 and result; small_lines={small:?}"
        );

        // Unavailable backend (e.g. Linux without LauncherEntry) keeps previous state and says unavailable.
        backend.set_badge_unavailable(Some(DockTaskbarUnavailable::NoLauncher));
        tour.press(BADGE_120.0);
        assert_eq!(
            backend.badge(),
            0,
            "unavailable badge write must keep the last working count"
        );
        let small = tour.small_lines();
        assert!(
            small.iter().any(|line| {
                has_token(line, "120") && line.to_ascii_lowercase().contains("unavailable")
            }),
            "unavailable badge=120 status line must report full count 120 and unavailable; small_lines={small:?}"
        );
        backend.set_badge_unavailable(None);

        tour.quit();

        let badge_groups = groups_named(trace, "dock-badge-set");
        assert_eq!(badge_groups.len(), 5, "{badge_groups:#?}");
        assert_badge_group(trace, &badge_groups[0], "false", "submitted");
        assert_badge_group(trace, &badge_groups[1], "false", "submitted");
        assert_badge_group(trace, &badge_groups[2], "true", "submitted");
        assert_badge_group(trace, &badge_groups[3], "false", "unavailable");
        // The shell has already cleared and shut down the shared backend on quit.
        assert_badge_group(trace, &badge_groups[4], "true", "unavailable");
        assert!(groups_named(trace, "taskbar-progress-set").is_empty());
        assert!(groups_named(trace, "dock-attention").is_empty());
        assert_quit_clear_group(trace);

        assert_no_network_probes(trace, "badge-case");
        trace.assert_no_errors();
        assert_no_sensitive_data_in_logs(trace, "badge-case", &["120", "99+"], &["0", "1", "120"]);
    });
}

// ---------------------------------------------------------------------------
// 4. `progress`: none / indeterminate / 40 % / error / paused, unavailable
//    states shown, and no percentage in logs.
// ---------------------------------------------------------------------------

#[test]
fn progress_case_sets_all_modes_shows_unavailable_and_redacts_logs() {
    let _lock = lock_tests();

    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(Some("progress"));
        tour.set_window_title(CANARY_WINDOW_TITLE);
        let backend = tour.backend().clone();
        let initial_small = tour.small_lines();

        assert_eq!(backend.progress(), TaskbarProgress::None);
        assert!(backend.operations().is_empty());

        // 1. Indeterminate
        tour.press(PROGRESS_INDETERMINATE.0);
        assert_eq!(backend.progress(), TaskbarProgress::Indeterminate);
        let small = tour.small_lines();
        assert!(
            small.iter().any(|line| {
                let lower = line.to_ascii_lowercase();
                lower.contains("indeterminate") && lower.contains("submitted")
            }),
            "indeterminate status line must report mode and submitted; small_lines={small:?}"
        );

        // 2. 40 %
        tour.press(PROGRESS_40.0);
        assert_eq!(backend.progress(), TaskbarProgress::Normal(40));
        let small = tour.small_lines();
        assert!(
            small.iter().any(|line| {
                let lower = line.to_ascii_lowercase();
                has_token(line, "40") && lower.contains("submitted")
            }),
            "40 % status line must report 40 and submitted; small_lines={small:?}"
        );

        // 3. Error
        tour.press(PROGRESS_ERROR.0);
        let error_percent = match backend.progress() {
            TaskbarProgress::Error(p) if (1..=100).contains(&p) => p,
            other => panic!("Error button must set TaskbarProgress::Error(1..=100), got {other:?}"),
        };
        let small = tour.small_lines();
        assert!(
            small.iter().any(|line| {
                let lower = line.to_ascii_lowercase();
                lower.contains("error") && lower.contains("submitted")
            }),
            "error status line must report error and submitted; small_lines={small:?}"
        );

        // 4. Paused
        tour.press(PROGRESS_PAUSED.0);
        let paused_percent = match backend.progress() {
            TaskbarProgress::Paused(p) if (1..=100).contains(&p) => p,
            other => {
                panic!("Paused button must set TaskbarProgress::Paused(1..=100), got {other:?}")
            }
        };
        let small = tour.small_lines();
        assert!(
            small.iter().any(|line| {
                let lower = line.to_ascii_lowercase();
                lower.contains("paused") && lower.contains("submitted")
            }),
            "paused status line must report paused and submitted; small_lines={small:?}"
        );

        // 5. None
        tour.press(PROGRESS_NONE.0);
        assert_eq!(backend.progress(), TaskbarProgress::None);
        let small = tour.small_lines();
        assert!(
            small.iter().any(|line| {
                let lower = line.to_ascii_lowercase();
                (lower.contains("none") || lower.contains("cleared"))
                    && (lower.contains("submitted") || lower.contains("cleared"))
            }),
            "none status line must report none/cleared and result; small_lines={small:?}"
        );

        // 6. Unavailable modes (simulating Linux LauncherEntry where indeterminate/error/paused
        //    are UnsupportedMode, and missing launcher is NoLauncher).
        tour.press(PROGRESS_40.0);
        assert_eq!(backend.progress(), TaskbarProgress::Normal(40));

        for (selector, mode_name) in [
            (PROGRESS_INDETERMINATE.0, "indeterminate"),
            (PROGRESS_ERROR.0, "error"),
            (PROGRESS_PAUSED.0, "paused"),
        ] {
            backend.fail_next_progress(DockTaskbarResult::Unavailable(
                DockTaskbarUnavailable::UnsupportedMode,
            ));
            tour.press(selector);
            assert_eq!(
                backend.progress(),
                TaskbarProgress::Normal(40),
                "{mode_name}: Unavailable must preserve the last working progress state"
            );
            let small = changed_lines(&initial_small, &tour.small_lines());
            assert!(
                small
                    .iter()
                    .any(|line| line.to_ascii_lowercase().contains("unavailable")),
                "{mode_name}: status line must show unavailable; changed_small={small:?}"
            );
            assert!(
                !small
                    .iter()
                    .any(|line| line.to_ascii_lowercase().contains("submitted")),
                "{mode_name}: unavailable status must not claim submitted; changed_small={small:?}"
            );
        }

        backend.set_progress_unavailable(Some(DockTaskbarUnavailable::NoLauncher));
        tour.press(PROGRESS_40.0);
        assert_eq!(backend.progress(), TaskbarProgress::Normal(40));
        let small = changed_lines(&initial_small, &tour.small_lines());
        assert!(
            small
                .iter()
                .any(|line| line.to_ascii_lowercase().contains("unavailable")),
            "NoLauncher progress write must show unavailable in status line; changed_small={small:?}"
        );
        backend.set_progress_unavailable(None);

        tour.quit();

        let progress_groups = groups_named(trace, "taskbar-progress-set");
        let expected_groups = [
            ("indeterminate", "submitted"),
            ("normal", "submitted"),
            ("error", "submitted"),
            ("paused", "submitted"),
            ("none", "submitted"),
            ("normal", "submitted"),
            ("indeterminate", "unavailable"),
            ("error", "unavailable"),
            ("paused", "unavailable"),
            ("normal", "unavailable"),
            ("none", "unavailable"),
        ];
        assert_eq!(
            progress_groups.len(),
            expected_groups.len(),
            "{progress_groups:#?}"
        );
        for (group, (mode, result)) in progress_groups.iter().zip(expected_groups) {
            assert_progress_group(trace, group, mode, result);
        }
        assert!(groups_named(trace, "dock-badge-set").is_empty());
        assert!(groups_named(trace, "dock-attention").is_empty());
        assert_quit_clear_group(trace);

        let err_pct_str = error_percent.to_string();
        let paused_pct_str = paused_percent.to_string();
        assert_no_network_probes(trace, "progress-case");
        trace.assert_no_errors();
        assert_no_sensitive_data_in_logs(
            trace,
            "progress-case",
            &["40%", "40 %", "0.4"],
            &["40", err_pct_str.as_str(), paused_pct_str.as_str()],
        );
    });
}

// ---------------------------------------------------------------------------
// 5. `attention`: 3 s fake-clock delay, AlreadyActive on second press, ended
//    by activation, never activating a window, no window title in logs.
// ---------------------------------------------------------------------------

#[test]
fn attention_case_requests_after_3s_reports_already_active_and_ends_on_activation() {
    let _lock = lock_tests();

    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(Some("attention"));
        tour.set_window_title(CANARY_WINDOW_TITLE);
        let backend = tour.backend().clone();
        let initial_small = tour.small_lines();
        let (activations, _sub) = tour.observe_activations();

        // 1. Press "Request attention in 3 seconds" while active, then verify nothing fires before 3 s.
        tour.press(ATTENTION_REQUEST.0);
        assert!(
            !backend.attention_active(),
            "attention must not fire immediately on click"
        );
        assert!(backend.operations().is_empty());
        assert!(groups_named(trace, "dock-attention").is_empty());

        tour.advance_clock(Duration::from_millis(2900));
        assert!(
            !backend.attention_active(),
            "attention must not fire before 3 seconds elapse"
        );
        assert!(backend.operations().is_empty());
        assert!(groups_named(trace, "dock-attention").is_empty());

        // Switch away (deactivate window) before the 3-second timer fires.
        tour.deactivate_window();
        assert!(!tour.is_window_active());
        assert!(tour.cx.update(|cx| cx.active_window().is_none()));
        activations.set(0);

        // Advance past 3 seconds -> attention is requested without ever activating the window.
        tour.advance_clock(Duration::from_millis(150));
        assert!(
            backend.attention_active(),
            "attention must become active after 3 seconds on the fake clock"
        );
        assert_eq!(backend.operations(), vec![DockTaskbarOp::RequestAttention]);
        assert_eq!(
            activations.get(),
            0,
            "requesting attention must never activate or raise a window"
        );
        assert!(
            !tour.is_window_active(),
            "window must remain inactive after attention is requested"
        );
        assert!(
            tour.cx.update(|cx| cx.active_window().is_none()),
            "no window may gain focus from attention"
        );
        let groups = groups_named(trace, "dock-attention");
        assert_eq!(groups.len(), 1, "{groups:#?}");
        assert_attention_group(trace, &groups[0], "request", "submitted");

        let requested_status = changed_lines(&initial_small, &tour.small_lines());
        assert!(
            requested_status.iter().any(|line| {
                let lower = line.to_ascii_lowercase();
                (lower.contains("request")
                    || lower.contains("active")
                    || lower.contains("submitted"))
                    && !lower.contains("already active")
                    && !lower.contains("already-active")
                    && !lower.contains("unavailable")
            }),
            "status line must reflect active/requested attention; changed_small={requested_status:?}"
        );

        // 2. Second press while attention is active -> AlreadyActive, without activating the window
        //    and without cancelling or duplicating the active backend request.
        tour.press_without_activating(ATTENTION_REQUEST.0);
        assert!(
            !tour.is_window_active(),
            "second press test must keep the window inactive while attention is active"
        );
        assert_eq!(activations.get(), 0);
        // Support both an immediate second request and a 3-second delayed second request (both
        // fall well within DOCK_ATTENTION_TIMEOUT = 15 s).
        if groups_named(trace, "dock-attention").len() == 1 {
            tour.advance_clock(Duration::from_millis(3050));
        }

        let groups = groups_named(trace, "dock-attention");
        assert_eq!(
            groups.len(),
            2,
            "second press while active must go through Extension::request_dock_attention: {groups:#?}"
        );
        assert_attention_group(trace, &groups[1], "request", "already-active");
        assert!(
            backend.attention_active(),
            "AlreadyActive second press must keep the existing attention request active"
        );
        assert_eq!(
            backend.operations(),
            vec![DockTaskbarOp::RequestAttention],
            "AlreadyActive must not send a second RequestAttention or cancel the active one"
        );
        assert_eq!(
            activations.get(),
            0,
            "AlreadyActive second press must never activate the window"
        );
        assert!(!tour.is_window_active());
        let second_status = changed_lines(&initial_small, &tour.small_lines());
        assert!(
            second_status.iter().any(|line| {
                let lower = line.to_ascii_lowercase();
                lower.contains("already active") || lower.contains("already-active")
            }),
            "second press while active must say already active in status line; changed_small={second_status:?}"
        );

        // 3. Returning to YARD (activating the window) ends attention.
        tour.activate_window();
        assert!(tour.is_window_active());
        assert!(
            !backend.attention_active(),
            "returning to YARD (activating the window) must end attention"
        );
        assert_eq!(
            backend.operations(),
            vec![
                DockTaskbarOp::RequestAttention,
                DockTaskbarOp::CancelAttention,
            ]
        );
        let groups = groups_named(trace, "dock-attention");
        assert_eq!(groups.len(), 3, "{groups:#?}");
        assert_attention_group(trace, &groups[2], "cancel", "cleared");

        // 4. Pressing while staying in YARD (window remains active at t = 3 s) also yields AlreadyActive.
        tour.press(ATTENTION_REQUEST.0);
        tour.advance_clock(Duration::from_millis(3050));
        assert!(!backend.attention_active());
        assert_eq!(
            backend.operations(),
            vec![
                DockTaskbarOp::RequestAttention,
                DockTaskbarOp::CancelAttention,
            ],
            "requesting while window is already active must not touch the backend"
        );
        let groups = groups_named(trace, "dock-attention");
        assert_eq!(groups.len(), 4, "{groups:#?}");
        assert_attention_group(trace, &groups[3], "request", "already-active");
        let active_win_status = changed_lines(&initial_small, &tour.small_lines());
        assert!(
            active_win_status.iter().any(|line| {
                let lower = line.to_ascii_lowercase();
                lower.contains("already active") || lower.contains("already-active")
            }),
            "status line must report already active when window stayed active; changed_small={active_win_status:?}"
        );

        // 5. Unavailable attention (e.g. Wayland without a launcher) is surfaced in the status line.
        backend.set_attention_unavailable(Some(DockTaskbarUnavailable::NoLauncher));
        tour.press(ATTENTION_REQUEST.0);
        tour.deactivate_window();
        activations.set(0);
        tour.advance_clock(Duration::from_millis(3050));
        assert!(!backend.attention_active());
        assert_eq!(activations.get(), 0);
        assert!(!tour.is_window_active());
        let groups = groups_named(trace, "dock-attention");
        assert_eq!(groups.len(), 5, "{groups:#?}");
        assert_attention_group(trace, &groups[4], "request", "unavailable");
        let unavail_status = changed_lines(&initial_small, &tour.small_lines());
        assert!(
            unavail_status
                .iter()
                .any(|line| line.to_ascii_lowercase().contains("unavailable")),
            "status line must report unavailable when attention is unavailable; changed_small={unavail_status:?}"
        );
        backend.set_attention_unavailable(None);

        tour.quit();

        assert!(groups_named(trace, "dock-badge-set").is_empty());
        assert!(groups_named(trace, "taskbar-progress-set").is_empty());
        assert_quit_clear_group(trace);
        assert_no_network_probes(trace, "attention-case");
        trace.assert_no_errors();
        assert_no_sensitive_data_in_logs(trace, "attention-case", &[], &[]);
    });
}

// ---------------------------------------------------------------------------
// 6. Closing the card clears everything the tour set.
// ---------------------------------------------------------------------------

#[test]
fn closing_the_card_clears_badge_progress_active_attention_and_pending_timer() {
    let _lock = lock_tests();
    let card_selector = spec().card_selector();

    // Subcase A: closing the badge card clears the badge.
    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(Some("badge"));
        tour.set_window_title(CANARY_WINDOW_TITLE);
        let backend = tour.backend().clone();

        tour.press(BADGE_120.0);
        assert_eq!(backend.badge(), 120);

        tour.press(CLOSE_CARD.0);
        assert!(
            tour.visual().debug_bounds(card_selector).is_none(),
            "badge: pressing Close the card must remove the tour card"
        );
        assert_eq!(
            backend.badge(),
            0,
            "badge: closing the card must clear the badge immediately"
        );
        assert_eq!(
            backend.operations(),
            vec![DockTaskbarOp::SetBadge(120), DockTaskbarOp::SetBadge(0)]
        );

        tour.quit();

        let badge_groups = groups_named(trace, "dock-badge-set");
        assert_eq!(badge_groups.len(), 2, "{badge_groups:#?}");
        assert_badge_group(trace, &badge_groups[0], "false", "submitted");
        assert_badge_group(trace, &badge_groups[1], "true", "submitted");
        assert_quit_clear_group(trace);
        trace.assert_no_errors();
        assert_no_sensitive_data_in_logs(trace, "close-card-badge", &["120", "99+"], &["0", "120"]);
    });

    // Subcase B: closing the progress card clears progress.
    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(Some("progress"));
        tour.set_window_title(CANARY_WINDOW_TITLE);
        let backend = tour.backend().clone();

        tour.press(PROGRESS_40.0);
        assert_eq!(backend.progress(), TaskbarProgress::Normal(40));

        tour.press(CLOSE_CARD.0);
        assert!(
            tour.visual().debug_bounds(card_selector).is_none(),
            "progress: pressing Close the card must remove the tour card"
        );
        assert_eq!(
            backend.progress(),
            TaskbarProgress::None,
            "progress: closing the card must clear taskbar progress immediately"
        );
        assert_eq!(
            backend.operations(),
            vec![
                DockTaskbarOp::SetProgress(TaskbarProgress::Normal(40)),
                DockTaskbarOp::SetProgress(TaskbarProgress::None),
            ]
        );

        tour.quit();

        let progress_groups = groups_named(trace, "taskbar-progress-set");
        assert_eq!(progress_groups.len(), 2, "{progress_groups:#?}");
        assert_progress_group(trace, &progress_groups[0], "normal", "submitted");
        assert_progress_group(trace, &progress_groups[1], "none", "submitted");
        assert_quit_clear_group(trace);
        trace.assert_no_errors();
        assert_no_sensitive_data_in_logs(
            trace,
            "close-card-progress",
            &["40%", "40 %", "0.4"],
            &["40"],
        );
    });

    // Subcase C: closing the attention card while attention is active cancels it without
    // relying on window activation.
    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(Some("attention"));
        tour.set_window_title(CANARY_WINDOW_TITLE);
        let backend = tour.backend().clone();
        let (activations, _sub) = tour.observe_activations();

        tour.press(ATTENTION_REQUEST.0);
        tour.deactivate_window();
        activations.set(0);
        tour.advance_clock(Duration::from_millis(3050));
        assert!(backend.attention_active());
        assert_eq!(activations.get(), 0);

        tour.press_without_activating(CLOSE_CARD.0);
        assert!(
            !tour.is_window_active(),
            "closing the card in this test must not activate the window"
        );
        assert_eq!(activations.get(), 0);
        assert!(
            tour.visual().debug_bounds(card_selector).is_none(),
            "attention: pressing Close the card must remove the tour card"
        );
        assert!(
            !backend.attention_active(),
            "attention: closing the card must cancel active attention"
        );
        assert_eq!(
            backend.operations(),
            vec![
                DockTaskbarOp::RequestAttention,
                DockTaskbarOp::CancelAttention,
            ]
        );

        tour.quit();

        let groups = groups_named(trace, "dock-attention");
        assert_eq!(groups.len(), 2, "{groups:#?}");
        assert_attention_group(trace, &groups[0], "request", "submitted");
        assert_attention_group(trace, &groups[1], "cancel", "cleared");
        assert_quit_clear_group(trace);
        trace.assert_no_errors();
        assert_no_sensitive_data_in_logs(trace, "close-card-attention-active", &[], &[]);
    });

    // Subcase D: closing the attention card before the 3-second timer fires cancels the timer
    // so attention is never requested afterward.
    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(Some("attention"));
        tour.set_window_title(CANARY_WINDOW_TITLE);
        let backend = tour.backend().clone();

        tour.press(ATTENTION_REQUEST.0);
        tour.deactivate_window();
        tour.advance_clock(Duration::from_secs(1));
        assert!(!backend.attention_active());

        tour.press_without_activating(CLOSE_CARD.0);
        assert!(tour.visual().debug_bounds(card_selector).is_none());

        tour.advance_clock(Duration::from_secs(5));
        assert!(
            !backend.attention_active(),
            "closing the card must cancel a pending 3-second attention timer"
        );
        assert!(
            backend.operations().is_empty(),
            "a cancelled 3-second timer must never hit the backend: {:?}",
            backend.operations()
        );
        assert!(
            groups_named(trace, "dock-attention").is_empty(),
            "a cancelled 3-second timer must emit no dock-attention group"
        );

        tour.quit();

        assert_quit_clear_group(trace);
        trace.assert_no_errors();
        assert_no_sensitive_data_in_logs(trace, "close-card-attention-pending", &[], &[]);
    });
}

// ---------------------------------------------------------------------------
// 7. Quitting clears everything the tour set.
// ---------------------------------------------------------------------------

#[test]
fn quit_clears_badge_progress_and_attention_without_touching_host() {
    let _lock = lock_tests();

    // Subcase A: badge left set on quit.
    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(Some("badge"));
        tour.set_window_title(CANARY_WINDOW_TITLE);
        let backend = tour.backend().clone();

        tour.press(BADGE_120.0);
        assert_eq!(backend.badge(), 120);

        tour.quit();

        assert_eq!(backend.badge(), 0, "quit must clear the badge");
        assert_clear_before_close_connection(&backend, "quit-badge");
        assert_quit_clear_group(trace);
        assert_no_network_probes(trace, "quit-badge");
        trace.assert_no_errors();
        assert_no_sensitive_data_in_logs(trace, "quit-badge", &["120", "99+"], &["120"]);
    });

    // Subcase B: progress left set on quit.
    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(Some("progress"));
        tour.set_window_title(CANARY_WINDOW_TITLE);
        let backend = tour.backend().clone();

        tour.press(PROGRESS_40.0);
        assert_eq!(backend.progress(), TaskbarProgress::Normal(40));

        tour.quit();

        assert_eq!(
            backend.progress(),
            TaskbarProgress::None,
            "quit must clear taskbar progress"
        );
        assert_clear_before_close_connection(&backend, "quit-progress");
        assert_quit_clear_group(trace);
        assert_no_network_probes(trace, "quit-progress");
        trace.assert_no_errors();
        assert_no_sensitive_data_in_logs(trace, "quit-progress", &["40%", "40 %", "0.4"], &["40"]);
    });

    // Subcase C: active attention left set on quit.
    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(Some("attention"));
        tour.set_window_title(CANARY_WINDOW_TITLE);
        let backend = tour.backend().clone();
        let (activations, _sub) = tour.observe_activations();

        tour.press(ATTENTION_REQUEST.0);
        tour.deactivate_window();
        activations.set(0);
        tour.advance_clock(Duration::from_millis(3050));
        assert!(backend.attention_active());

        tour.quit();

        assert!(
            !backend.attention_active(),
            "quit must clear active attention"
        );
        assert_eq!(
            activations.get(),
            0,
            "quit must clear attention without activating a window"
        );
        assert_clear_before_close_connection(&backend, "quit-attention-active");
        assert_quit_clear_group(trace);
        assert_no_network_probes(trace, "quit-attention-active");
        trace.assert_no_errors();
        assert_no_sensitive_data_in_logs(trace, "quit-attention-active", &[], &[]);
    });

    // Subcase D: pending 3-second attention timer on quit.
    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(Some("attention"));
        tour.set_window_title(CANARY_WINDOW_TITLE);
        let backend = tour.backend().clone();

        tour.press(ATTENTION_REQUEST.0);
        tour.deactivate_window();
        tour.advance_clock(Duration::from_secs(1));
        assert!(!backend.attention_active());

        tour.quit();

        assert!(!backend.attention_active());
        assert!(
            !backend
                .operations()
                .contains(&DockTaskbarOp::RequestAttention),
            "quit during a pending 3-second timer must never request attention: {:?}",
            backend.operations()
        );
        assert_clear_before_close_connection(&backend, "quit-attention-pending");
        assert_quit_clear_group(trace);
        assert_no_network_probes(trace, "quit-attention-pending");
        trace.assert_no_errors();
        assert_no_sensitive_data_in_logs(trace, "quit-attention-pending", &[], &[]);
    });
}
