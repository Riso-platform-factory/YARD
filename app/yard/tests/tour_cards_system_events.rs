#![cfg(feature = "dev")]

//! Integration and template tests for `examples/system_events_tour` (`system-events` #71 part C):
//! - unset `SYSTEM_EVENTS_TOUR` does nothing, draws nothing, and logs no warning;
//! - unknown `SYSTEM_EVENTS_TOUR` logs a `WARN` and draws nothing;
//! - `observe` draws one card titled `"System events"` on the tour card template with power
//!   source, power saver, and network as value / waiting / unavailable, sleep and display
//!   capabilities, and the recent events list (newest first, at most ten) updated from the
//!   memory backend's drivers (plug/unplug, power saver, network, sleep and wake with fields read
//!   again, and display connected/changed/removed);
//! - `keep-awake` draws one card titled `"System events"` with a **Keep awake** `yard_ui::Switch`
//!   (off at start), showing asking, held, or unavailable from the fake backend, and releasing on
//!   switch off, on closing the card, and on quit (each exactly once);
//! - the tour never touches the host (memory backend only in tests), never asks the system to
//!   sleep, probes no server, emits zero `ERROR`s, and never leaks any network name, display name,
//!   or keep-awake reason text into any log line.
//!
//! Assumed seams for `examples/system_events_tour`:
//! - Added as optional dependency `system_events_tour` in `app/yard/Cargo.toml` (enabled under
//!   feature `dev`) and registered once in `app/yard/src/dev/review.rs` as
//!   `("system_events_tour", system_events_tour::init)`.
//! - Card prefix: `system-events-tour` (`system-events-tour-card`, `system-events-tour-title`,
//!   `system-events-tour-group-<n>`, `system-events-tour-group-<n>-heading`,
//!   `system-events-tour-group-<n>-status`), title `"System events"`.
//! - `observe` selectors & wording:
//!   - State & capability rows: `system-events-tour-power-source`, `system-events-tour-power-saver`,
//!     `system-events-tour-network`, `system-events-tour-sleep-events`,
//!     `system-events-tour-display-events`.
//!   - Each reading shows its value, `"waiting"`, or `"unavailable"`; capabilities show
//!     `"available"` (or `"supported"` / `"observed"` / `"yes"`), `"waiting"`, or `"unavailable"`.
//!   - Recent events group heading contains `"Recent"` (e.g. `"Recent events"`), with newest-first
//!     event rows `system-events-tour-event-0` .. `system-events-tour-event-9` (capped at 10;
//!     `system-events-tour-event-10` is never present).
//! - `keep-awake` selectors & controls:
//!   - `yard_ui::Switch::new("system-events-tour-keep-awake", "Keep awake", ...)` (off at start;
//!     on while asking/held; returns to off on unavailable/refused).
//!   - `Button::new("system-events-tour-close-card", "Close the card")` wrapped with debug
//!     selector `"system-events-tour-close-card"`, closing the card and releasing any held or
//!     pending keep-awake token.
//!   - Group status line reports the live state (`"asking"`, `"held"`, or `"unavailable"`, and
//!     none of those while off).

mod tour_cards_support;

use gpui::{AnyWindowHandle, Bounds, Pixels, TestAppContext, VisualTestContext, px};
use serde_json::json;
use std::{
    env,
    ffi::OsString,
    sync::{Arc, OnceLock},
};
use tour_cards_support::{
    BootedTour, RenderTrace, TourSpec, approx, contains_rect, lock_tests, no_menus,
    verify_tour_card_template_with_env,
    window_bars_support::{TextRecorder, bounds, click, draw, resize},
};
use tracing::Level;
use yard_shell::{
    DisplayChangeFlags, FakeKeepAwakeMode, NativeDetails, NetworkStatus, PowerSource,
    SystemEventsBackend, SystemReading, SystemState, set_system_events_backend,
};
use yard_test::{TestApp, Trace, TraceGroup, capture_logs_on_all_threads};
use yard_ui::{A11yPreferences, set_system_a11y_preferences_for_test};

const ENV: &str = "SYSTEM_EVENTS_TOUR";
const PREFIX: &str = "system-events-tour";
const TITLE: &str = "System events";

const POWER_SOURCE: &str = "system-events-tour-power-source";
const POWER_SAVER: &str = "system-events-tour-power-saver";
const NETWORK: &str = "system-events-tour-network";
const SLEEP_EVENTS: &str = "system-events-tour-sleep-events";
const DISPLAY_EVENTS: &str = "system-events-tour-display-events";

const OBSERVE_FIELD_SELECTORS: [&str; 5] = [
    POWER_SOURCE,
    POWER_SAVER,
    NETWORK,
    SLEEP_EVENTS,
    DISPLAY_EVENTS,
];

const KEEP_AWAKE_SWITCH: &str = "system-events-tour-keep-awake";
const KEEP_AWAKE_LABEL: &str = "Keep awake";
const CLOSE_CARD: (&str, &str) = ("system-events-tour-close-card", "Close the card");

const CANARY_DISPLAY_NAME: &str = "Studio Display CANARY_TOUR_DISP_7a1c";
const CANARY_DISPLAY_SERIAL: &str = "SN-TOUR-CANARY-5541";
const CANARY_DISPLAY_UUID: &str = "6ba7b810-9dad-11d1-80b4-00c04fd430c8";
const CANARY_NETWORK_NAME: &str = "CorpWiFi-TOUR-SSID-3f9e";
const CANARY_IP_ADDRESS: &str = "198.51.100.42";
const CANARY_INTERFACE: &str = "en0-tour-canary";
const CANARY_MACHINE_ID: &str = "machine-tour-canary-cafe";
const CANARY_NATIVE_ERROR: &str = "IOReturn(0xe00002bc): CANARY_TOUR_ERR_91b2";

const ALL_NATIVE_CANARIES: [&str; 8] = [
    CANARY_DISPLAY_NAME,
    CANARY_DISPLAY_SERIAL,
    CANARY_DISPLAY_UUID,
    CANARY_NETWORK_NAME,
    CANARY_IP_ADDRESS,
    CANARY_INTERFACE,
    CANARY_MACHINE_ID,
    CANARY_NATIVE_ERROR,
];

fn planted_details() -> NativeDetails {
    NativeDetails {
        display_name: Some(CANARY_DISPLAY_NAME.to_owned()),
        display_serial: Some(CANARY_DISPLAY_SERIAL.to_owned()),
        display_uuid: Some(CANARY_DISPLAY_UUID.to_owned()),
        network_name: Some(CANARY_NETWORK_NAME.to_owned()),
        address: Some(CANARY_IP_ADDRESS.to_owned()),
        interface: Some(CANARY_INTERFACE.to_owned()),
        machine_id: Some(CANARY_MACHINE_ID.to_owned()),
        native_error: Some(CANARY_NATIVE_ERROR.to_owned()),
    }
}

fn full_available_state() -> SystemState {
    SystemState {
        power_source: SystemReading::Available(PowerSource::External),
        power_saver: SystemReading::Available(false),
        network: SystemReading::Available(NetworkStatus::Online),
        sleep_events: SystemReading::Available(()),
        display_events: SystemReading::Available(()),
    }
}

fn event_selector(index: usize) -> &'static str {
    const SELECTORS: [&str; 12] = [
        "system-events-tour-event-0",
        "system-events-tour-event-1",
        "system-events-tour-event-2",
        "system-events-tour-event-3",
        "system-events-tour-event-4",
        "system-events-tour-event-5",
        "system-events-tour-event-6",
        "system-events-tour-event-7",
        "system-events-tour-event-8",
        "system-events-tour-event-9",
        "system-events-tour-event-10",
        "system-events-tour-event-11",
    ];
    SELECTORS[index]
}

fn registered_extensions() -> &'static [(&'static str, yard_app::Init)] {
    static EXTENSIONS: OnceLock<Vec<(&'static str, yard_app::Init)>> = OnceLock::new();
    EXTENSIONS.get_or_init(|| {
        let registered: Vec<_> = yard::dev::extensions()
            .into_iter()
            .filter(|(name, _)| *name == "system_events_tour")
            .collect();
        assert_eq!(
            registered.len(),
            1,
            "register examples/system_events_tour as \"system_events_tour\" exactly once in app/yard/src/dev/review.rs"
        );
        registered
    })
}

fn spec() -> TourSpec {
    TourSpec::simple(
        "system_events_tour",
        PREFIX,
        ENV,
        "observe",
        registered_extensions(),
    )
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
    backend: SystemEventsBackend,
    text: Arc<TextRecorder>,
}

impl LiveTour {
    fn open(case: Option<&str>, preinstalled_backend: Option<SystemEventsBackend>) -> Self {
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
            if let Some(backend) = preinstalled_backend.as_ref() {
                set_system_events_backend(cx, backend.clone());
            }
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
        let backend = preinstalled_backend.unwrap_or_else(|| app.system_events_backend().clone());
        let window: AnyWindowHandle = app.window().into();
        resize(window, &mut cx, 1400., 1200.);
        let mut tour = Self {
            _env: env,
            cx,
            app,
            backend,
            text,
        };
        tour.visual().update(|window, _| window.activate_window());
        tour.redraw();
        tour
    }

    fn visual(&self) -> VisualTestContext {
        self.app.visual(&self.cx)
    }

    fn backend(&self) -> &SystemEventsBackend {
        &self.backend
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

    /// Inspects `yard_ui::Switch`'s painted track (32x20 px) and thumb (12x12 px) quads at 16 px
    /// rem to prove the tour renders a real `Switch` and to check its on/off state.
    fn switch_is_on(&mut self, selector: &'static str) -> bool {
        self.redraw();
        let mut visual = self.visual();
        let switch_bounds = bounds(&mut visual, selector);
        visual.update(|window, _| {
            let scale = window.scale_factor();
            let to_px = |value: gpui::ScaledPixels| px(value.as_f32() / scale);
            let quads: Vec<Bounds<Pixels>> = window
                .painted_quads()
                .into_iter()
                .map(|quad| {
                    Bounds::new(quad.bounds.origin.map(to_px), quad.bounds.size.map(to_px))
                })
                .filter(|rect| contains_rect(switch_bounds.dilate(px(1.)), *rect))
                .collect();
            let track = quads
                .iter()
                .copied()
                .find(|rect| approx(rect.size.width, px(32.)) && approx(rect.size.height, px(20.)))
                .unwrap_or_else(|| {
                    panic!(
                        "{selector} must render yard_ui::Switch (expected 32x20 track quad inside {switch_bounds:?}, saw {quads:?})"
                    )
                });
            let thumb = quads
                .iter()
                .copied()
                .find(|rect| {
                    contains_rect(track.dilate(px(1.)), *rect)
                        && approx(rect.size.width, px(12.))
                        && approx(rect.size.height, px(12.))
                })
                .unwrap_or_else(|| {
                    panic!(
                        "{selector} must render yard_ui::Switch thumb (expected 12x12 quad inside track {track:?}, saw {quads:?})"
                    )
                });
            thumb.center().x > track.center().x
        })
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

fn assert_memory_backend_started(trace: &Trace) -> TraceGroup {
    let starts = groups_named(trace, "system-events-start");
    assert_eq!(
        starts.len(),
        1,
        "expected exactly one system-events-start group: {starts:#?}"
    );
    let start = starts.into_iter().next().unwrap();
    assert_eq!(start.level, Level::INFO);
    assert_eq!(
        start.fields.get("backend").map(String::as_str),
        Some("memory"),
        "tests must run strictly on the memory backend (never touching host): {start:#?}"
    );
    start
}

fn assert_start_logged_fields(trace: &Trace, start: &TraceGroup, fields: &[&str]) {
    let start_lines = trace.lines_in(start);
    for &field in fields {
        let kebab = field.replace('_', "-");
        let mentioned = start_lines.iter().any(|line| {
            line.level == Level::DEBUG
                && (line.message.contains(field)
                    || line.message.contains(&kebab)
                    || line.fields.contains_key(field)
                    || line.fields.values().any(|v| v == field || v == &kebab))
        });
        assert!(
            mentioned,
            "system-events-start must log reading {field} at DEBUG: {start_lines:#?}"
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

fn assert_no_secrets_in_logs(trace: &Trace, context: &str, extra_secrets: &[&str]) {
    let dump = format!(
        "{:?}\n{:?}\n{:?}",
        trace.groups(),
        trace.lines(),
        trace.records(),
    );
    for secret in ALL_NATIVE_CANARIES
        .into_iter()
        .chain(extra_secrets.iter().copied())
    {
        assert!(
            !secret.is_empty(),
            "{context}: secret canary must not be empty"
        );
        assert!(
            !dump.contains(secret),
            "{context}: forbidden text {secret:?} leaked into logs:\n{dump}"
        );
    }
}

fn assert_keep_awake_request_result(trace: &Trace, group: &TraceGroup, expected_result: &str) {
    assert_eq!(group.name, "system-keep-awake-request");
    assert_eq!(group.level, Level::INFO);
    assert_eq!(
        group.fields.get("extension").map(String::as_str),
        Some("system_events_tour"),
        "system-keep-awake-request must carry extension=\"system_events_tour\": {group:#?}"
    );
    let lines = trace.lines_in(group);
    let last = lines
        .last()
        .expect("system-keep-awake-request must end with a DEBUG result line");
    assert_eq!(
        last.level,
        Level::DEBUG,
        "terminal result line must be DEBUG: {lines:#?}"
    );
    assert_eq!(
        last.fields
            .get("result")
            .map(|value| value.trim_matches('"')),
        Some(expected_result),
        "expected result={expected_result:?}, got {lines:#?}"
    );
}

fn assert_keep_awake_release_group(group: &TraceGroup) {
    assert_eq!(group.name, "system-keep-awake-release");
    assert_eq!(group.level, Level::INFO);
    assert_eq!(
        group.fields.get("extension").map(String::as_str),
        Some("system_events_tour"),
        "system-keep-awake-release must carry extension=\"system_events_tour\": {group:#?}"
    );
}

fn split_observe_sections(lines: &[String]) -> (&[String], &[String]) {
    let recent_idx = lines
        .iter()
        .position(|line| line.to_ascii_lowercase().contains("recent"))
        .unwrap_or_else(|| {
            panic!("expected a 'Recent events' heading in observe card; shaped={lines:?}")
        });
    (&lines[..recent_idx], &lines[recent_idx + 1..])
}

fn any_line_contains(lines: &[String], needle: &str) -> bool {
    let needle = needle.to_ascii_lowercase();
    lines
        .iter()
        .any(|line| line.to_ascii_lowercase().contains(&needle))
}

fn any_line_has_word(lines: &[String], word: &str) -> bool {
    let word = word.to_ascii_lowercase();
    lines.iter().any(|line| {
        line.split(|ch: char| !ch.is_ascii_alphanumeric())
            .any(|token| token.eq_ignore_ascii_case(&word))
    })
}

fn keep_awake_status_lines(lines: &[String]) -> Vec<String> {
    let after_switch = lines
        .iter()
        .position(|line| line == KEEP_AWAKE_LABEL)
        .map_or(lines, |idx| &lines[idx + 1..]);
    after_switch
        .iter()
        .filter(|line| line.as_str() != CLOSE_CARD.1)
        .cloned()
        .collect()
}

fn assert_valid_tour_reason(reason: &str) {
    assert!(
        !reason.trim().is_empty(),
        "tour keep-awake reason must not be blank"
    );
    assert!(
        reason.len() <= 256,
        "tour keep-awake reason must fit in 256 bytes, got {} bytes",
        reason.len()
    );
    assert!(
        !reason.chars().any(char::is_control),
        "tour keep-awake reason must not contain control characters: {reason:?}"
    );
}

// ---------------------------------------------------------------------------
// 1. Unset & unknown SYSTEM_EVENTS_TOUR cases.
// ---------------------------------------------------------------------------

#[test]
fn unset_draws_nothing_unknown_draws_one_refusal_card_and_warns() {
    let _lock = lock_tests();
    let mut env = Environment::new();
    env.set(ENV, None);

    let spec = spec();
    let baseline = BootedTour::open_custom(&[], None, &[], 16., 1400., 1200.).shaped_lines();

    for case in [None, Some("not-a-system-events-case")] {
        env.set(ENV, None);
        capture_logs_on_all_threads(|trace| {
            let mut tour = BootedTour::open_with_env(spec, case, 16., 1400., 1200.);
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
                "system_events_tour",
                case.is_some(),
            );
            assert_eq!(tour.cx.windows().len(), 1);
            assert_eq!(
                tour.app.system_events_backend().keep_awake_request_count(),
                0,
                "case={case:?} must never request keep-awake"
            );
            assert_memory_backend_started(trace);
            assert_no_network_probes(trace, "unset-or-unknown");
            trace.assert_no_errors();

            let warned = trace.records().iter().any(|record| {
                record.level == log::Level::Warn
                    && (record.target.starts_with("system_events_tour")
                        || record.message.contains(ENV))
            }) || trace.lines().iter().any(|line| {
                line.level == Level::WARN
                    && (line.target.starts_with("system_events_tour")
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

    // `observe`: card template with no required buttons.
    let observe_spec = spec()
        .without_buttons()
        .with_extra_children(&OBSERVE_FIELD_SELECTORS);
    env.set(ENV, None);
    verify_tour_card_template_with_env(observe_spec, "observe");

    {
        env.set(ENV, None);
        let mut tour = BootedTour::open_with_env(observe_spec, Some("observe"), 16., 1400., 1200.);
        let render = RenderTrace::default();
        tour.redraw_capturing(&render);
        assert_eq!(render.snapshot().cards, 1, "observe");
        let lines = tour.shaped_lines();
        assert_eq!(
            lines.iter().filter(|line| line.as_str() == TITLE).count(),
            2,
            "observe: expected exactly one {TITLE:?} card title"
        );
        let mut visual = tour.visual();
        let card = bounds(&mut visual, observe_spec.card_selector());
        for selector in OBSERVE_FIELD_SELECTORS {
            assert!(
                contains_rect(card, bounds(&mut visual, selector)),
                "observe: {selector} must sit inside card"
            );
        }
        assert!(
            visual.debug_bounds(KEEP_AWAKE_SWITCH).is_none(),
            "observe must not draw the keep-awake switch"
        );
        assert!(
            visual.debug_bounds(CLOSE_CARD.0).is_none(),
            "observe must not draw keep-awake's Close the card button"
        );
        assert_eq!(
            tour.app.system_events_backend().keep_awake_request_count(),
            0,
            "observe must never request keep-awake"
        );
        drop(visual);
        tour.cx.quit();
        tour.cx.run_until_parked();
    }

    // `keep-awake`: card template with Switch + Close the card button.
    let keep_awake_spec = spec()
        .single_control()
        .with_extra_children(&[KEEP_AWAKE_SWITCH, CLOSE_CARD.0]);
    env.set(ENV, None);
    verify_tour_card_template_with_env(keep_awake_spec, "keep-awake");

    {
        env.set(ENV, None);
        let mut tour = LiveTour::open(Some("keep-awake"), None);
        let lines = tour.shaped_lines();
        assert_eq!(
            lines.iter().filter(|line| line.as_str() == TITLE).count(),
            2,
            "keep-awake: expected exactly one {TITLE:?} card title"
        );
        assert!(
            lines.iter().any(|line| line == KEEP_AWAKE_LABEL),
            "keep-awake: expected {KEEP_AWAKE_LABEL:?} label; shaped={lines:?}"
        );
        assert!(
            lines.iter().any(|line| line == CLOSE_CARD.1),
            "keep-awake: expected {:?} button label; shaped={lines:?}",
            CLOSE_CARD.1
        );
        assert!(
            !tour.switch_is_on(KEEP_AWAKE_SWITCH),
            "keep-awake: switch must be off at start"
        );
        let mut visual = tour.visual();
        let card = bounds(&mut visual, keep_awake_spec.card_selector());
        assert!(contains_rect(card, bounds(&mut visual, KEEP_AWAKE_SWITCH)));
        assert!(contains_rect(card, bounds(&mut visual, CLOSE_CARD.0)));
        for selector in OBSERVE_FIELD_SELECTORS {
            assert!(
                visual.debug_bounds(selector).is_none(),
                "keep-awake must not draw observe field {selector}"
            );
        }
        assert_eq!(
            tour.backend().keep_awake_request_count(),
            0,
            "keep-awake must not request an inhibitor before the switch is turned on"
        );
        drop(visual);
        tour.quit();
    }
}

// ---------------------------------------------------------------------------
// 3. `observe`: initial mixed state (value / waiting / unavailable) & capabilities.
// ---------------------------------------------------------------------------

#[test]
fn observe_shows_initial_value_waiting_and_unavailable_states_and_capabilities() {
    let _lock = lock_tests();
    let backend = SystemEventsBackend::memory().with_initial_state(SystemState {
        power_source: SystemReading::Available(PowerSource::External),
        power_saver: SystemReading::Pending,
        network: SystemReading::Unavailable,
        sleep_events: SystemReading::Available(()),
        display_events: SystemReading::Unavailable,
    });
    backend.set_native_details(planted_details());

    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(Some("observe"), Some(backend.clone()));
        let lines = tour.shaped_lines();
        let (state_lines, _recent_lines) = split_observe_sections(&lines);

        assert!(
            any_line_contains(state_lines, "external"),
            "observe must show initial PowerSource::External; state_lines={state_lines:?}"
        );
        assert!(
            any_line_has_word(state_lines, "waiting"),
            "observe must show initial Pending field as 'waiting'; state_lines={state_lines:?}"
        );
        assert!(
            any_line_has_word(state_lines, "unavailable"),
            "observe must show initial Unavailable field/capability as 'unavailable'; state_lines={state_lines:?}"
        );
        assert!(
            any_line_has_word(state_lines, "available")
                || any_line_has_word(state_lines, "supported")
                || any_line_has_word(state_lines, "observed")
                || any_line_has_word(state_lines, "yes"),
            "observe must show Available sleep capability; state_lines={state_lines:?}"
        );

        let mut visual = tour.visual();
        assert!(
            visual.debug_bounds(event_selector(0)).is_none(),
            "observe must have no recent event rows before any change event arrives"
        );
        drop(visual);

        let start = assert_memory_backend_started(trace);
        assert_start_logged_fields(
            trace,
            &start,
            &["power_source", "network", "sleep_events", "display_events"],
        );
        assert!(
            groups_named(trace, "system-event").is_empty(),
            "initial snapshot alone must not fabricate system-event groups"
        );
        assert_eq!(tour.backend().keep_awake_request_count(), 0);
        assert_no_network_probes(trace, "observe-initial");
        trace.assert_no_errors();
        assert_no_secrets_in_logs(trace, "observe-initial", &[]);

        tour.quit();
    });
}

// ---------------------------------------------------------------------------
// 4. `observe`: live transitions through value / waiting / unavailable via TestApp backend.
// ---------------------------------------------------------------------------

#[test]
fn observe_updates_fields_capabilities_and_logs_only_real_changes() {
    let _lock = lock_tests();

    capture_logs_on_all_threads(|trace| {
        // Uses TestApp's default memory backend (`TestApp::system_events_backend()`), where all
        // five fields start Pending ("waiting").
        let mut tour = LiveTour::open(Some("observe"), None);
        tour.backend().set_native_details(planted_details());

        let initial_lines = tour.shaped_lines();
        let (initial_state, _) = split_observe_sections(&initial_lines);
        assert!(
            any_line_has_word(initial_state, "waiting"),
            "default TestApp backend starts Pending so card must show 'waiting': {initial_state:?}"
        );
        assert!(
            !any_line_has_word(initial_state, "unavailable"),
            "Pending fields must read as 'waiting', not 'unavailable': {initial_state:?}"
        );
        assert!(tour.visual().debug_bounds(event_selector(0)).is_none());

        // Deliver initial available readings for all five fields.
        tour.backend()
            .emit_power_source(SystemReading::Available(PowerSource::External));
        tour.backend()
            .emit_power_saver(SystemReading::Available(false));
        tour.backend()
            .emit_network(SystemReading::Available(NetworkStatus::Online));
        tour.backend()
            .emit_sleep_events(SystemReading::Available(()));
        tour.backend()
            .emit_display_events(SystemReading::Available(()));
        tour.pump_and_redraw();

        let lines = tour.shaped_lines();
        let (state_lines, _) = split_observe_sections(&lines);
        assert!(
            any_line_contains(state_lines, "external"),
            "{state_lines:?}"
        );
        assert!(any_line_has_word(state_lines, "off"), "{state_lines:?}");
        assert!(any_line_contains(state_lines, "online"), "{state_lines:?}");
        assert!(
            !any_line_has_word(state_lines, "waiting"),
            "once all five fields resolve, 'waiting' must disappear: {state_lines:?}"
        );
        assert!(
            !any_line_has_word(state_lines, "unavailable"),
            "all-available state must not show 'unavailable': {state_lines:?}"
        );

        let events_after_initial = groups_named(trace, "system-event").len();
        assert_eq!(events_after_initial, 5);

        // Emitting a duplicate value must produce no new `system-event` group.
        tour.backend()
            .emit_power_source(SystemReading::Available(PowerSource::External));
        tour.pump_and_redraw();
        assert_eq!(
            groups_named(trace, "system-event").len(),
            events_after_initial,
            "duplicate reading must not emit a system-event group"
        );

        // Unplug (Battery) and exercise remaining PowerSource variants, then Unavailable (no stale value).
        tour.backend()
            .emit_power_source(SystemReading::Available(PowerSource::Battery));
        tour.pump_and_redraw();
        let lines = tour.shaped_lines();
        let (state_lines, _) = split_observe_sections(&lines);
        assert!(any_line_contains(state_lines, "battery"), "{state_lines:?}");

        for (source, expected_token) in [
            (PowerSource::Ups, "ups"),
            (PowerSource::BatteryOrUps, "battery"),
            (PowerSource::NotOnBattery, "battery"),
        ] {
            tour.backend()
                .emit_power_source(SystemReading::Available(source));
            tour.pump_and_redraw();
            let lines = tour.shaped_lines();
            let (state_lines, _) = split_observe_sections(&lines);
            assert!(
                any_line_contains(state_lines, expected_token),
                "power source {source:?} should render visibly; state_lines={state_lines:?}"
            );
        }

        tour.backend().emit_power_source(SystemReading::Unavailable);
        tour.pump_and_redraw();
        let lines = tour.shaped_lines();
        let (state_lines, _) = split_observe_sections(&lines);
        assert!(
            any_line_has_word(state_lines, "unavailable"),
            "unavailable power source must show 'unavailable': {state_lines:?}"
        );
        assert!(
            !any_line_contains(state_lines, "external")
                && !any_line_contains(state_lines, "battery"),
            "unavailable power source must not show a stale value: {state_lines:?}"
        );
        tour.backend()
            .emit_power_source(SystemReading::Available(PowerSource::External));
        tour.pump_and_redraw();

        // Power saver: on -> unavailable -> off.
        tour.backend()
            .emit_power_saver(SystemReading::Available(true));
        tour.pump_and_redraw();
        let lines = tour.shaped_lines();
        let (state_lines, _) = split_observe_sections(&lines);
        assert!(any_line_has_word(state_lines, "on"), "{state_lines:?}");

        tour.backend().emit_power_saver(SystemReading::Unavailable);
        tour.pump_and_redraw();
        let lines = tour.shaped_lines();
        let (state_lines, _) = split_observe_sections(&lines);
        assert!(
            any_line_has_word(state_lines, "unavailable"),
            "unavailable power saver must show 'unavailable': {state_lines:?}"
        );
        tour.backend()
            .emit_power_saver(SystemReading::Available(false));
        tour.pump_and_redraw();

        // Network: limited -> offline -> unavailable -> online.
        for (status, expected) in [
            (NetworkStatus::Limited, "limited"),
            (NetworkStatus::Offline, "offline"),
        ] {
            tour.backend()
                .emit_network(SystemReading::Available(status));
            tour.pump_and_redraw();
            let lines = tour.shaped_lines();
            let (state_lines, _) = split_observe_sections(&lines);
            assert!(
                any_line_contains(state_lines, expected),
                "network {status:?} should show {expected:?}: {state_lines:?}"
            );
        }
        tour.backend().emit_network(SystemReading::Unavailable);
        tour.pump_and_redraw();
        let lines = tour.shaped_lines();
        let (state_lines, _) = split_observe_sections(&lines);
        assert!(
            any_line_has_word(state_lines, "unavailable"),
            "unavailable network must show 'unavailable': {state_lines:?}"
        );
        assert!(
            !any_line_contains(state_lines, "offline")
                && !any_line_contains(state_lines, "online")
                && !any_line_contains(state_lines, "limited"),
            "unavailable network must not keep a stale reading: {state_lines:?}"
        );

        let start = assert_memory_backend_started(trace);
        assert_start_logged_fields(
            trace,
            &start,
            &[
                "power_source",
                "power_saver",
                "network",
                "sleep_events",
                "display_events",
            ],
        );
        assert_eq!(tour.backend().keep_awake_request_count(), 0);
        assert!(groups_named(trace, "system-keep-awake-request").is_empty());
        assert_no_network_probes(trace, "observe-live-updates");
        trace.assert_no_errors();
        assert_no_secrets_in_logs(trace, "observe-live-updates", &[]);

        tour.quit();
    });
}

// ---------------------------------------------------------------------------
// 5. `observe`: sleep/wake reread, displays, newest-first ordering, cap of 10.
// ---------------------------------------------------------------------------

#[test]
fn observe_lists_recent_events_newest_first_capped_at_ten_and_rereads_fields_on_wake() {
    let _lock = lock_tests();
    let backend = SystemEventsBackend::memory().with_initial_state(full_available_state());
    backend.set_native_details(planted_details());

    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(Some("observe"), Some(backend.clone()));
        assert!(tour.visual().debug_bounds(event_selector(0)).is_none());
        let reads_before_wake = backend.read_count();

        // 1. Sleep, then stage updated fields and wake so fields are read again after wake.
        backend.emit_will_sleep();
        tour.pump_and_redraw();
        assert!(tour.visual().debug_bounds(event_selector(0)).is_some());
        assert!(tour.visual().debug_bounds(event_selector(1)).is_none());

        backend.set_staged_state(SystemState {
            power_source: SystemReading::Available(PowerSource::Battery),
            power_saver: SystemReading::Available(true),
            network: SystemReading::Available(NetworkStatus::Limited),
            sleep_events: SystemReading::Available(()),
            display_events: SystemReading::Available(()),
        });
        backend.emit_did_wake();
        tour.pump_and_redraw();

        assert_eq!(
            backend.read_count(),
            reads_before_wake + 1,
            "DidWake must trigger reading every field again"
        );
        let lines = tour.shaped_lines();
        let (state_lines, _) = split_observe_sections(&lines);
        assert!(
            any_line_contains(state_lines, "battery"),
            "wake reread must update power source to battery: {state_lines:?}"
        );
        assert!(
            any_line_has_word(state_lines, "on"),
            "wake reread must update power saver to on: {state_lines:?}"
        );
        assert!(
            any_line_contains(state_lines, "limited"),
            "wake reread must update network to limited: {state_lines:?}"
        );

        // 2. Display connected, changed, and removed.
        backend.emit_display_added();
        tour.pump_and_redraw();
        backend.emit_display_changed(DisplayChangeFlags {
            bounds: true,
            refresh_rate: false,
        });
        tour.pump_and_redraw();
        backend.emit_display_removed();
        tour.pump_and_redraw();

        // Expect 8 events: WillSleep, DidWake, 3 wake-reread field changes, DisplayAdded,
        // DisplayChanged, DisplayRemoved.
        let mut visual = tour.visual();
        let card = bounds(&mut visual, spec().card_selector());
        let mut prev_top: Option<Pixels> = None;
        for index in 0..8 {
            let row = bounds(&mut visual, event_selector(index));
            assert!(
                contains_rect(card, row),
                "event row {index} must sit inside card"
            );
            if let Some(prev) = prev_top {
                assert!(
                    row.top() >= prev,
                    "event rows must stack top-to-bottom (row {index} top {:?} < prev {:?})",
                    row.top(),
                    prev
                );
            }
            prev_top = Some(row.top());
        }
        assert!(visual.debug_bounds(event_selector(8)).is_none());
        drop(visual);

        // Verify newest-first ordering in the recent-events text lines.
        let lines = tour.shaped_lines();
        let (_, recent_lines) = split_observe_sections(&lines);
        let find_recent = |pred: &dyn Fn(&str) -> bool, desc: &str| -> usize {
            recent_lines
                .iter()
                .position(|line| pred(&line.to_ascii_lowercase()))
                .unwrap_or_else(|| panic!("expected {desc} in recent events; got {recent_lines:?}"))
        };
        let pos_removed = find_recent(
            &|s| s.contains("display") && (s.contains("remov") || s.contains("disconnect")),
            "display removed",
        );
        let pos_changed = find_recent(
            &|s| s.contains("display") && s.contains("chang"),
            "display changed",
        );
        let pos_added = find_recent(
            &|s| s.contains("display") && (s.contains("add") || s.contains("connect")),
            "display added",
        );
        let pos_wake = find_recent(&|s| s.contains("wake") || s.contains("woke"), "did wake");
        let pos_sleep = find_recent(&|s| s.contains("sleep"), "will sleep");

        assert!(
            pos_removed < pos_changed
                && pos_changed < pos_added
                && pos_added < pos_wake
                && pos_wake < pos_sleep,
            "recent events must be newest first (removed={pos_removed}, changed={pos_changed}, added={pos_added}, wake={pos_wake}, sleep={pos_sleep}); recent_lines={recent_lines:?}"
        );

        // 3. Emit 10 newer power/network changes so all 8 earlier events are evicted and list
        //    stays capped at 10.
        for step in 0..10 {
            if step % 2 == 0 {
                backend.emit_network(SystemReading::Available(NetworkStatus::Offline));
            } else {
                backend.emit_network(SystemReading::Available(NetworkStatus::Online));
            }
            tour.pump_and_redraw();
        }

        let mut visual = tour.visual();
        let card = bounds(&mut visual, spec().card_selector());
        let mut prev_top: Option<Pixels> = None;
        for index in 0..10 {
            let row = bounds(&mut visual, event_selector(index));
            assert!(
                contains_rect(card, row),
                "capped event row {index} must sit inside card"
            );
            if let Some(prev) = prev_top {
                assert!(row.top() >= prev);
            }
            prev_top = Some(row.top());
        }
        assert!(
            visual.debug_bounds(event_selector(10)).is_none(),
            "recent events list must hold at most ten entries"
        );
        drop(visual);

        let lines = tour.shaped_lines();
        let (_, recent_lines) = split_observe_sections(&lines);
        assert!(
            !any_line_contains(recent_lines, "sleep")
                && !any_line_contains(recent_lines, "wake")
                && !any_line_contains(recent_lines, "woke")
                && !any_line_contains(recent_lines, "display"),
            "older events past the 10-entry cap must be dropped; recent_lines={recent_lines:?}"
        );

        let event_kinds: Vec<_> = groups_named(trace, "system-event")
            .into_iter()
            .filter_map(|group| group.fields.get("kind").cloned())
            .collect();
        for expected_kind in [
            "will-sleep",
            "did-wake",
            "power-source",
            "power-saver",
            "network",
            "display-added",
            "display-changed",
            "display-removed",
        ] {
            assert!(
                event_kinds.iter().any(|kind| kind == expected_kind),
                "expected system-event kind={expected_kind:?}, saw {event_kinds:?}"
            );
        }

        assert_memory_backend_started(trace);
        assert_eq!(backend.keep_awake_request_count(), 0);
        assert_no_network_probes(trace, "observe-recent-events");
        trace.assert_no_errors();
        assert_no_secrets_in_logs(trace, "observe-recent-events", &[]);

        tour.quit();
    });
}

// ---------------------------------------------------------------------------
// 6. `keep-awake`: asking, held, unavailable, refused, and release on switch off.
// ---------------------------------------------------------------------------

#[test]
fn keep_awake_switch_shows_asking_held_unavailable_and_releases_on_switch_off() {
    let _lock = lock_tests();

    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(Some("keep-awake"), None);
        let backend = tour.backend().clone();
        backend.set_native_details(planted_details());

        // Off at start, zero requests.
        assert!(!tour.switch_is_on(KEEP_AWAKE_SWITCH));
        assert_eq!(backend.keep_awake_request_count(), 0);
        assert_eq!(backend.keep_awake_active_count(), 0);
        assert_eq!(backend.keep_awake_release_count(), 0);
        let start_status = keep_awake_status_lines(&tour.shaped_lines());
        assert!(
            !any_line_contains(&start_status, "asking")
                && !any_line_contains(&start_status, "held")
                && !any_line_contains(&start_status, "unavailable"),
            "initial status must be off/idle, saw {start_status:?}"
        );

        // 1. Asking -> Held -> Switch off releases exactly once.
        backend.set_keep_awake_mode(FakeKeepAwakeMode::Manual);
        tour.press(KEEP_AWAKE_SWITCH);

        assert_eq!(backend.keep_awake_request_count(), 1);
        assert_eq!(backend.keep_awake_active_count(), 0);
        assert!(
            tour.switch_is_on(KEEP_AWAKE_SWITCH),
            "switch must appear on while asking"
        );
        let asking_status = keep_awake_status_lines(&tour.shaped_lines());
        assert!(
            any_line_contains(&asking_status, "asking"),
            "status must show asking while request is pending; saw {asking_status:?}"
        );

        let pending = backend
            .take_pending_keep_awake()
            .expect("switch on must submit a keep-awake request");
        let reason = pending.reason().to_owned();
        assert_valid_tour_reason(&reason);

        let assertion = pending.grant();
        tour.pump_and_redraw();

        assert_eq!(backend.keep_awake_active_count(), 1);
        assert_eq!(assertion.release_count(), 0);
        assert!(
            tour.switch_is_on(KEEP_AWAKE_SWITCH),
            "switch must stay on while held"
        );
        let held_status = keep_awake_status_lines(&tour.shaped_lines());
        assert!(
            any_line_contains(&held_status, "held"),
            "status must show held after grant; saw {held_status:?}"
        );

        // Switch off -> releases exactly once.
        tour.press(KEEP_AWAKE_SWITCH);
        assert!(!tour.switch_is_on(KEEP_AWAKE_SWITCH));
        assert_eq!(assertion.release_count(), 1);
        assert_eq!(backend.keep_awake_active_count(), 0);
        assert_eq!(backend.keep_awake_release_count(), 1);
        let off_status = keep_awake_status_lines(&tour.shaped_lines());
        assert!(
            !any_line_contains(&off_status, "asking")
                && !any_line_contains(&off_status, "held")
                && !any_line_contains(&off_status, "unavailable"),
            "status must clear asking/held after switching off; saw {off_status:?}"
        );

        // 2. Unavailable from fake -> shows unavailable and switch returns to off.
        backend.set_keep_awake_mode(FakeKeepAwakeMode::Unavailable);
        tour.press(KEEP_AWAKE_SWITCH);
        assert_eq!(backend.keep_awake_request_count(), 2);
        assert_eq!(backend.keep_awake_active_count(), 0);
        assert!(
            !tour.switch_is_on(KEEP_AWAKE_SWITCH),
            "switch must return to off when keep-awake is unavailable"
        );
        let unavail_status = keep_awake_status_lines(&tour.shaped_lines());
        assert!(
            any_line_contains(&unavail_status, "unavailable"),
            "status must show unavailable; saw {unavail_status:?}"
        );

        // 3. Refused from fake -> also reads as unavailable in the UI.
        backend.set_keep_awake_mode(FakeKeepAwakeMode::Refuse);
        tour.press(KEEP_AWAKE_SWITCH);
        assert_eq!(backend.keep_awake_request_count(), 3);
        assert_eq!(backend.keep_awake_active_count(), 0);
        assert!(
            !tour.switch_is_on(KEEP_AWAKE_SWITCH),
            "switch must return to off when keep-awake is refused"
        );
        let refused_status = keep_awake_status_lines(&tour.shaped_lines());
        assert!(
            any_line_contains(&refused_status, "unavailable"),
            "refused keep-awake must read as unavailable; saw {refused_status:?}"
        );

        // 4. Switch off while still asking -> cancels and releases any late grant once.
        backend.set_keep_awake_mode(FakeKeepAwakeMode::Manual);
        tour.press(KEEP_AWAKE_SWITCH);
        let pending_cancelled = backend
            .take_pending_keep_awake()
            .expect("pending request before switch off");
        let asking_again = keep_awake_status_lines(&tour.shaped_lines());
        assert!(
            any_line_contains(&asking_again, "asking"),
            "{asking_again:?}"
        );

        tour.press(KEEP_AWAKE_SWITCH);
        assert!(!tour.switch_is_on(KEEP_AWAKE_SWITCH));
        let late_assertion = pending_cancelled.grant();
        tour.pump_and_redraw();
        assert_eq!(backend.keep_awake_active_count(), 0);
        assert_eq!(
            late_assertion.release_count(),
            1,
            "a late grant after switching off must be released immediately and exactly once"
        );

        tour.quit();
        assert_eq!(assertion.release_count(), 1);
        assert_eq!(late_assertion.release_count(), 1);

        let requests = groups_named(trace, "system-keep-awake-request");
        assert_eq!(requests.len(), 4, "{requests:#?}");
        assert_keep_awake_request_result(trace, &requests[0], "held");
        assert_keep_awake_request_result(trace, &requests[1], "unavailable");
        assert_keep_awake_request_result(trace, &requests[2], "refused");
        assert_keep_awake_request_result(trace, &requests[3], "cancelled");

        let releases = groups_named(trace, "system-keep-awake-release");
        assert_eq!(releases.len(), 2, "{releases:#?}");
        for release in &releases {
            assert_keep_awake_release_group(release);
        }

        assert_memory_backend_started(trace);
        assert!(
            groups_named(trace, "system-event").is_empty(),
            "keep-awake must never fabricate system events"
        );
        assert_no_network_probes(trace, "keep-awake-switch");
        trace.assert_no_errors();
        assert_no_secrets_in_logs(trace, "keep-awake-switch", &[reason.as_str()]);
    });
}

// ---------------------------------------------------------------------------
// 7. `keep-awake`: closing the card releases held or pending keep-awake once.
// ---------------------------------------------------------------------------

#[test]
fn keep_awake_releases_exactly_once_on_close_card() {
    let _lock = lock_tests();

    // Subcase A: held token released on close card, not double-released on quit.
    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(Some("keep-awake"), None);
        let backend = tour.backend().clone();
        backend.set_native_details(planted_details());
        backend.set_keep_awake_mode(FakeKeepAwakeMode::Manual);

        tour.press(KEEP_AWAKE_SWITCH);
        let pending = backend
            .take_pending_keep_awake()
            .expect("pending keep-awake request");
        let reason = pending.reason().to_owned();
        assert_valid_tour_reason(&reason);
        let assertion = pending.grant();
        tour.pump_and_redraw();

        assert_eq!(backend.keep_awake_active_count(), 1);
        assert_eq!(assertion.release_count(), 0);

        tour.press(CLOSE_CARD.0);
        assert!(
            tour.visual().debug_bounds(spec().card_selector()).is_none(),
            "pressing Close the card must remove the tour card"
        );
        assert_eq!(
            assertion.release_count(),
            1,
            "closing the card must release the held keep-awake immediately and once"
        );
        assert_eq!(backend.keep_awake_active_count(), 0);
        assert_eq!(backend.keep_awake_release_count(), 1);

        // Quitting afterward must not release a second time.
        tour.quit();
        assert_eq!(assertion.release_count(), 1);
        assert_eq!(backend.keep_awake_release_count(), 1);

        let requests = groups_named(trace, "system-keep-awake-request");
        assert_eq!(requests.len(), 1);
        assert_keep_awake_request_result(trace, &requests[0], "held");

        let releases = groups_named(trace, "system-keep-awake-release");
        assert_eq!(releases.len(), 1, "{releases:#?}");
        assert_keep_awake_release_group(&releases[0]);

        assert_memory_backend_started(trace);
        assert_no_network_probes(trace, "keep-awake-close-card");
        trace.assert_no_errors();
        assert_no_secrets_in_logs(trace, "keep-awake-close-card", &[reason.as_str()]);
    });

    // Subcase B: pending request cancelled on close card; late grant released once.
    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(Some("keep-awake"), None);
        let backend = tour.backend().clone();
        backend.set_keep_awake_mode(FakeKeepAwakeMode::Manual);

        tour.press(KEEP_AWAKE_SWITCH);
        let pending = backend
            .take_pending_keep_awake()
            .expect("pending keep-awake request before close");
        let reason = pending.reason().to_owned();
        assert_valid_tour_reason(&reason);

        tour.press(CLOSE_CARD.0);
        assert!(tour.visual().debug_bounds(spec().card_selector()).is_none());

        let late_assertion = pending.grant();
        tour.pump_and_redraw();
        assert_eq!(backend.keep_awake_active_count(), 0);
        assert_eq!(late_assertion.release_count(), 1);

        tour.quit();
        assert_eq!(late_assertion.release_count(), 1);

        let requests = groups_named(trace, "system-keep-awake-request");
        assert_eq!(requests.len(), 1);
        assert_keep_awake_request_result(trace, &requests[0], "cancelled");
        let releases = groups_named(trace, "system-keep-awake-release");
        assert_eq!(releases.len(), 1);
        assert_keep_awake_release_group(&releases[0]);
        trace.assert_no_errors();
        assert_no_secrets_in_logs(trace, "keep-awake-close-card-pending", &[reason.as_str()]);
    });
}

// ---------------------------------------------------------------------------
// 8. `keep-awake`: quitting releases held keep-awake exactly once.
// ---------------------------------------------------------------------------

#[test]
fn keep_awake_releases_exactly_once_on_quit() {
    let _lock = lock_tests();

    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(Some("keep-awake"), None);
        let backend = tour.backend().clone();
        backend.set_native_details(planted_details());
        backend.set_keep_awake_mode(FakeKeepAwakeMode::Manual);

        tour.press(KEEP_AWAKE_SWITCH);
        let pending = backend
            .take_pending_keep_awake()
            .expect("pending keep-awake request");
        let reason = pending.reason().to_owned();
        assert_valid_tour_reason(&reason);
        let assertion = pending.grant();
        tour.pump_and_redraw();

        assert_eq!(backend.keep_awake_active_count(), 1);
        assert_eq!(assertion.release_count(), 0);

        tour.quit();

        assert_eq!(
            assertion.release_count(),
            1,
            "quitting must release the held keep-awake exactly once"
        );
        assert_eq!(backend.keep_awake_active_count(), 0);
        assert_eq!(backend.keep_awake_release_count(), 1);

        let requests = groups_named(trace, "system-keep-awake-request");
        assert_eq!(requests.len(), 1, "{requests:#?}");
        assert_keep_awake_request_result(trace, &requests[0], "held");

        let releases = groups_named(trace, "system-keep-awake-release");
        assert_eq!(releases.len(), 1, "{releases:#?}");
        assert_keep_awake_release_group(&releases[0]);

        assert_memory_backend_started(trace);
        assert!(groups_named(trace, "system-event").is_empty());
        assert_no_network_probes(trace, "keep-awake-quit");
        trace.assert_no_errors();
        assert_no_secrets_in_logs(trace, "keep-awake-quit", &[reason.as_str()]);
    });
}
