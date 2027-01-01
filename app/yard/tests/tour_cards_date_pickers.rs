#![cfg(feature = "dev")]

//! Integration, template, interaction, localization, and logging tests for
//! `examples/date_pickers_tour` (`date-pickers` #75 part D):
//! - unset `DATE_PICKERS_TOUR` does nothing, draws nothing, emits no tour or picker groups,
//!   logs no warning, and writes no file or setting;
//! - unknown `DATE_PICKERS_TOUR` logs a `WARN`, draws nothing, emits no picker groups, and
//!   writes no file or setting;
//! - every case (`date`, `time`, `range`) draws one card titled `"Date pickers"` on the shared
//!   tour card template (`docs/src/development/ui-design-rules.md`) with the pickers,
//!   constraints, fixed initial values (no machine clock), and status line the README lists;
//! - `"English"` and `"Tiếng Việt"` language buttons write only `language.locale` in
//!   `settings.json` (never touching system locale, clock, or time zone) and re-localize the
//!   pickers and status lines in place;
//! - representative README actions for `date`, `time`, and `range` run through the real
//!   `DatePicker`, `TimePicker`, and `DateRangePicker` components;
//! - logging emits `date-pickers-tour-init` and the picker lifecycle spans (`picker-open`,
//!   `picker-commit`, `picker-refuse`, `picker-dismiss`, plus `TRACE` navigation/editing) with
//!   fixed kinds and never leaks any date, time, or picker label in any line.
//!
//! Assumed seams for `examples/date_pickers_tour`:
//! - Workspace wiring (for the coder):
//!   - Crate at `examples/date_pickers_tour` (`#![cfg(feature = "dev")]`, automatically discovered
//!     by root workspace `examples/*` glob) with `README.md` matching
//!     `~/riso-codex/prompts/date-tour-README.md`;
//!   - Added as optional dependency `date_pickers_tour` in `app/yard/Cargo.toml` (enabled under
//!     feature `dev`);
//!   - Registered once in `app/yard/src/dev/review.rs` as
//!     `("date_pickers_tour", date_pickers_tour::init)`;
//!   - Add `"DATE_PICKERS_TOUR"` to `ALL_TOUR_ENV_VARS` in
//!     `app/yard/tests/tour_cards_support/mod.rs`.
//! - Environment variable: `DATE_PICKERS_TOUR` accepts `"date"`, `"time"`, and `"range"`.
//!   - Unset: returns immediately without registering views, logging warnings, or opening spans.
//!   - Unknown value: logs a `WARN` (naming `DATE_PICKERS_TOUR` or the unknown case) and draws
//!     nothing.
//!   - Valid case: opens an `INFO` lifecycle group `date-pickers-tour-init` while registering and
//!     placing the root card view inside `CardScroll::new(...)`.
//! - Card template & shared selectors (all three cases):
//!   - Card prefix `date-pickers-tour`:
//!     `date-pickers-tour-card`, `date-pickers-tour-title` (`Headline::new("Date pickers")` at
//!     `HeadlineSize::Small`), contiguous `date-pickers-tour-group-<n>` groups wrapped in
//!     `CardScroll::reveal_group`, each with `date-pickers-tour-group-<n>-heading`
//!     (`SectionHeader`), and at least one group containing `date-pickers-tour-group-<n>-status`
//!     (`StatusLine`).
//!   - Language switcher buttons present on every case inside an `ActionRow`, wrapped in
//!     `CardScroll::focus_target`:
//!     - `("date-pickers-tour-lang-english", "English")` -> writes `language.locale = "en"`
//!     - `("date-pickers-tour-lang-vietnamese", "Tiếng Việt")` -> writes `language.locale = "vi"`
//!   - Each picker uses a descriptive multi-word label (distinct from `kind` tokens like `"date"`,
//!     `"time"`, `"range"`), e.g. `"Bounded date"`, `"Weekdays only"`, `"Appointment time"`,
//!     `"Report range"`.
//! - Fixed deterministic values and picker IDs (never reading `chrono::Local`, `chrono::Utc`,
//!   `SystemTime::now()`, or `to_local_date_time`):
//!   - `date` case:
//!     - First picker `DatePicker` with id `"date-pickers-tour-date-bounded"`, initial value
//!       `Some(2028-02-14)` (Monday), constraints `DateConstraints::new().min(2028-02-01).max(2028-02-28)`.
//!     - Second picker `DatePicker` with id `"date-pickers-tour-date-weekdays"`, initial value
//!       `Some(2028-02-16)` (Wednesday), constraints `DateConstraints::new().no_weekends(true)`.
//!     - Status line(s) (`date-pickers-tour-group-<n>-status`) display the chosen dates formatted
//!       with `yard_i18n::format_date` (e.g. `DateLength::Medium`).
//!   - `time` case:
//!     - `TimePicker` with id `"date-pickers-tour-time"`, initial value `Some(09:30)`, constraints
//!       `TimeConstraints::new().min(08:00).max(22:00)`.
//!     - Status line (`date-pickers-tour-group-<n>-status`) displays the chosen time formatted
//!       with `yard_i18n::format_time(cx, time, TimeLength::Short)`.
//!   - `range` case:
//!     - `DateRangePicker` with id `"date-pickers-tour-range"`, initial value
//!       `Some(DateRange::new(2028-02-14, 2028-02-16))`, constraints
//!       `DateConstraints::new().disabled_dates([2028-02-10]).no_weekends(true)`.
//!     - Status line (`date-pickers-tour-group-<n>-status`) displays the applied range formatted
//!       with `yard_i18n::format_date` (e.g. `DateLength::Medium` or `DateLength::Short`).

#[allow(dead_code)]
#[path = "../../../crates/yard_ui/tests/support/a11y.rs"]
mod a11y;
mod tour_cards_support;

use gpui::{
    AnyWindowHandle, KeyUpEvent, Keystroke, Modifiers, MouseButton, TestAppContext,
    VisualTestContext,
    accesskit::{Node, Role, TreeUpdate},
    px,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    env,
    ffi::OsString,
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, OnceLock},
};
use tour_cards_support::{
    BootedTour, EnvGuard, TourSpec, approx, contains_rect, lock_tests, no_menus,
    verify_tour_card_template_with_env,
    window_bars_support::{TextRecorder, bounds, click, resize},
};
use tracing::Level;
use yard_i18n::{format_year_month_for, locale, set_system_locale_for_tests};
use yard_test::{TestApp, Trace, TraceGroup, capture_logs};
use yard_ui::{A11yPreferences, set_system_a11y_preferences_for_test};

const ENV: &str = "DATE_PICKERS_TOUR";
const EXT_NAME: &str = "date_pickers_tour";
const PREFIX: &str = "date-pickers-tour";
const TITLE: &str = "Date pickers";

const BTN_ENGLISH: &str = "date-pickers-tour-lang-english";
const BTN_VIETNAMESE: &str = "date-pickers-tour-lang-vietnamese";

const PICKER_DATE_BOUNDED: &str = "date-pickers-tour-date-bounded";
const PICKER_DATE_WEEKDAYS: &str = "date-pickers-tour-date-weekdays";
const PICKER_TIME: &str = "date-pickers-tour-time";
const PICKER_RANGE: &str = "date-pickers-tour-range";

const SYSTEM_LOCALE_ZONE_VARS: [&str; 7] = [
    "LANG",
    "LC_ALL",
    "LC_MESSAGES",
    "LC_NUMERIC",
    "LC_TIME",
    "LANGUAGE",
    "TZ",
];

const FORBIDDEN_DATE_LOG_SUBSTRINGS: [&str; 31] = [
    "2028",
    "2028-01",
    "2028-02",
    "2028-03",
    "2/14/28",
    "2/16/28",
    "2/10/28",
    "2/8/28",
    "2/9/28",
    "2/11/28",
    "2/19/28",
    "2/29/28",
    "14/02/2028",
    "16/02/2028",
    "10/02/2028",
    "08/02/2028",
    "09/02/2028",
    "february",
    "january",
    "march",
    "feb ",
    "tháng 2",
    "thg 2",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
    "thứ hai",
];

const FORBIDDEN_TIME_LOG_SUBSTRINGS: [&str; 17] = [
    "09:30", "9:30", "09:31", "9:31", "10:29", "07:29", "7:29", "07:31", "7:31", "09:29", "9:29",
    "21:29", "21:31", "23:59", "08:00", "22:00", "08:30",
];

const FORBIDDEN_PRIVACY_FIELDS: [&str; 15] = [
    "date", "time", "start", "end", "range", "value", "label", "day", "month", "year", "hour",
    "minute", "period", "title", "tooltip",
];

const FORBIDDEN_PERIOD_TOKENS: [&str; 2] = ["AM", "PM"];

struct DatePickersTourGuard {
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl DatePickersTourGuard {
    fn acquire() -> Self {
        let lock = lock_tests();
        // Install yard_test's inert tracing router + diagnostic logger before any test hits
        // yard_ui / date_pickers callsites, preventing callsite interest-cache flakiness.
        capture_logs(|_| {});
        clear_tour_env();
        Self { _lock: lock }
    }
}

impl Drop for DatePickersTourGuard {
    fn drop(&mut self) {
        clear_tour_env();
    }
}

fn clear_tour_env() {
    // SAFETY: every test in this binary holds `lock_tests()` while mutating tour env vars.
    unsafe { env::remove_var(ENV) };
}

fn intern_selector(selector: impl Into<String>) -> &'static str {
    static SELECTORS: LazyLock<Mutex<HashSet<&'static str>>> = LazyLock::new(Mutex::default);
    let selector = selector.into();
    let mut set = SELECTORS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(&existing) = set.get(selector.as_str()) {
        existing
    } else {
        let leaked: &'static str = Box::leak(selector.into_boxed_str());
        set.insert(leaked);
        leaked
    }
}

fn picker_sel(picker_id: &str, suffix: &str) -> &'static str {
    intern_selector(format!("{picker_id}/{suffix}"))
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
            "register examples/date_pickers_tour as \"date_pickers_tour\" exactly once in app/yard/src/dev/review.rs"
        );
        registered
    })
}

fn date_spec() -> TourSpec {
    TourSpec::simple(EXT_NAME, PREFIX, ENV, "date", registered_extensions())
        .with_expected_titles(&[TITLE])
        .with_control_selectors(&[BTN_ENGLISH, BTN_VIETNAMESE])
        // DatePicker renders its own 12 px default-color caption label (two pickers in `date`).
        .with_bar_small_labels(2)
}

fn time_spec() -> TourSpec {
    TourSpec::simple(EXT_NAME, PREFIX, ENV, "time", registered_extensions())
        .with_expected_titles(&[TITLE])
        .with_control_selectors(&[BTN_ENGLISH, BTN_VIETNAMESE])
        // TimePicker renders its own 12 px default-color caption label.
        .with_bar_small_labels(1)
}

fn range_spec() -> TourSpec {
    TourSpec::simple(EXT_NAME, PREFIX, ENV, "range", registered_extensions())
        .with_expected_titles(&[TITLE])
        .with_control_selectors(&[BTN_ENGLISH, BTN_VIETNAMESE])
        // DateRangePicker renders its own 12 px default-color caption label.
        .with_bar_small_labels(1)
}

fn base_settings() -> Value {
    json!({
        "theme": {
            "ui_font_size": 16.0,
            "ui_density": "default",
            "mode": "dark"
        },
        "accessibility": {
            "scale_text": false
        }
    })
}

fn open_tour(case: Option<&str>, settings: Value, width: f32, height: f32) -> BootedTour {
    clear_tour_env();
    let _env = EnvGuard::set(case.map(|val| (ENV, val)));
    let text = Arc::new(TextRecorder::default());
    let mut cx =
        TestAppContext::build_with_text_system(gpui::TestDispatcher::new(0), None, text.clone());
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
        .settings(settings);
    for (ext_name, init) in tour_cards_support::instrument_extensions(registered_extensions()) {
        builder = builder.extension(ext_name, init);
    }
    let app = builder.boot(&mut cx);
    tour_cards_support::open_requested_tour_pages(app.window().into(), &mut cx);
    let window: AnyWindowHandle = app.window().into();
    resize(window, &mut cx, width, height);
    clear_tour_env();
    let mut tour = BootedTour { cx, app, text };
    tour.redraw();
    tour
}

fn draw_frames(tour: &mut BootedTour, frames: usize) {
    let window: AnyWindowHandle = tour.app.window().into();
    for _ in 0..frames {
        window
            .update(&mut tour.cx, |_, window, cx| {
                window.simulate_next_frame(cx);
                window.refresh();
                let _ = window.draw(cx);
            })
            .unwrap();
        tour.cx.run_until_parked();
    }
}

fn click_and_redraw(tour: &mut BootedTour, selector: &'static str, frames: usize) {
    {
        let mut visual = tour.visual();
        visual.update(|window, _| window.activate_window());
        click(&mut visual, selector);
    }
    draw_frames(tour, frames);
}

fn hover_and_redraw(tour: &mut BootedTour, selector: &'static str, frames: usize) {
    {
        let mut visual = tour.visual();
        visual.update(|window, _| window.activate_window());
        let at = bounds(&mut visual, selector).center();
        visual.simulate_mouse_move(at, None::<MouseButton>, Modifiers::default());
    }
    draw_frames(tour, frames);
}

fn send_key(tour: &mut BootedTour, key: &str) {
    {
        let mut visual = tour.visual();
        visual.update(|window, _| window.activate_window());
        let os = visual.read(|cx| cx.platform_info().os);
        let keystroke = Keystroke::parse_with_os(key, os)
            .unwrap_or_else(|err| panic!("valid keystroke {key:?}: {err}"))
            .with_simulated_ime();
        visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
        visual.simulate_event(KeyUpEvent { keystroke });
    }
    draw_frames(tour, 2);
}

fn type_digits(tour: &mut BootedTour, text: &str) {
    for ch in text.chars() {
        let token = ch.to_string();
        let keystroke = Keystroke {
            key: token.clone(),
            key_char: Some(token),
            ..Default::default()
        };
        {
            let mut visual = tour.visual();
            visual.update(|window, _| window.activate_window());
            visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
            visual.simulate_event(KeyUpEvent { keystroke });
        }
        draw_frames(tour, 1);
    }
    draw_frames(tour, 1);
}

fn shaped_12px_lines(tour: &mut BootedTour) -> Vec<String> {
    tour.text.lines.lock().unwrap().clear();
    tour.text.sized.lock().unwrap().clear();
    tour.cx
        .read(|cx| cx.text_system().add_fonts(vec![]).unwrap());
    tour.redraw();
    tour.text
        .sized
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, size)| approx(*size, px(12.)))
        .map(|(text, _)| text.clone())
        .collect()
}

fn assert_status_shows_any(tour: &mut BootedTour, candidates: &[&str], context: &str) {
    let lines_12 = shaped_12px_lines(tour);
    assert!(
        candidates
            .iter()
            .any(|needle| lines_12.iter().any(|line| line.contains(needle))),
        "{context}: expected a 12 px status line containing one of {candidates:?}; shaped 12 px lines={lines_12:?}"
    );
}

fn assert_status_omits_all(tour: &mut BootedTour, forbidden: &[&str], context: &str) {
    let lines_12 = shaped_12px_lines(tour);
    for &needle in forbidden {
        assert!(
            !lines_12.iter().any(|line| line.contains(needle)),
            "{context}: stale/discarded value {needle:?} must not appear in 12 px status lines; shaped={lines_12:?}"
        );
    }
}

fn assert_has_group_status(visual: &mut VisualTestContext, context: &str) {
    let found = (0..12).any(|index| {
        let sel = intern_selector(format!("{PREFIX}-group-{index}-status"));
        visual.debug_bounds(sel).is_some()
    });
    assert!(
        found,
        "{context}: expected at least one `{PREFIX}-group-<n>-status` StatusLine"
    );
}

fn picker_subtree(tour: &mut BootedTour, picker_id: &'static str) -> TreeUpdate {
    let mut visual = tour.visual();
    let field = bounds(&mut visual, picker_sel(picker_id, "field"));
    let scale = visual.update(|window, _| window.scale_factor());
    let drawn = a11y::draw_tree(&mut visual);
    let field_center = (
        f64::from((field.center().x * scale).as_f32()),
        f64::from((field.center().y * scale).as_f32()),
    );
    let (group_id, _) = drawn
        .nodes
        .iter()
        .filter(|(_, node)| {
            node.role() == Role::Group
                && node.label().is_some()
                && node.bounds().is_some_and(|rect| {
                    field_center.0 >= rect.x0
                        && field_center.0 <= rect.x1
                        && field_center.1 >= rect.y0
                        && field_center.1 <= rect.y1
                })
        })
        .min_by(|(_, a), (_, b)| {
            let area = |n: &Node| {
                let r = n.bounds().unwrap();
                (r.x1 - r.x0) * (r.y1 - r.y0)
            };
            area(a).total_cmp(&area(b))
        })
        .unwrap_or_else(|| panic!("expected drawn Group node for picker {picker_id:?}"));
    let mut sub = a11y::subtree(&drawn, *group_id);
    if !sub.nodes.iter().any(|(_, n)| n.role() == Role::Dialog)
        && let Some((dialog_id, _)) = drawn.nodes.iter().find(|(_, n)| n.role() == Role::Dialog)
    {
        let dialog_sub = a11y::subtree(&drawn, *dialog_id);
        let focus_in_dialog = dialog_sub.nodes.iter().any(|(id, _)| *id == drawn.focus);
        if let Some((_, root)) = sub.nodes.iter_mut().find(|(id, _)| *id == *group_id) {
            root.push_child(*dialog_id);
        }
        for entry in dialog_sub.nodes {
            if !sub.nodes.iter().any(|(id, _)| *id == entry.0) {
                sub.nodes.push(entry);
            }
        }
        if focus_in_dialog {
            sub.focus = drawn.focus;
        }
    }
    sub
}

fn date_snapshot(tour: &mut BootedTour, picker_id: &'static str) -> TreeUpdate {
    picker_subtree(tour, picker_id)
}

fn time_snapshot(tour: &mut BootedTour, picker_id: &'static str) -> TreeUpdate {
    picker_subtree(tour, picker_id)
}

fn range_snapshot(tour: &mut BootedTour, picker_id: &'static str) -> TreeUpdate {
    picker_subtree(tour, picker_id)
}

fn picker_label(tree: &TreeUpdate) -> String {
    tree.nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Group)
        .and_then(|(_, node)| node.label())
        .map(str::to_owned)
        .expect("picker root Group node must expose a non-empty label")
}

fn trigger_node(tree: &TreeUpdate) -> &Node {
    tree.nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Button && node.has_popup().is_some())
        .map(|(_, node)| node)
        .expect("picker must expose a calendar trigger Button with HasPopup::Dialog")
}

fn active_day_node(tree: &TreeUpdate) -> Option<&Node> {
    tree.nodes
        .iter()
        .find(|(id, node)| *id == tree.focus && node.role() == Role::GridCell)
        .map(|(_, node)| node)
}

fn calendar_heading(tree: &TreeUpdate) -> Option<&str> {
    tree.nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Heading)
        .and_then(|(_, node)| node.label())
}

fn calendar_status(tree: &TreeUpdate) -> Option<&str> {
    tree.nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Status)
        .and_then(|(_, node)| node.value().or_else(|| node.label()))
}

fn column_headers(tree: &TreeUpdate) -> Vec<&str> {
    let mut headers: Vec<(usize, &str)> = tree
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::ColumnHeader)
        .filter_map(|(_, node)| Some((node.column_index()?, node.label()?)))
        .collect();
    headers.sort_by_key(|(col, _)| *col);
    headers.into_iter().map(|(_, label)| label).collect()
}

fn find_button<'a>(tree: &'a TreeUpdate, label: &str) -> Option<&'a Node> {
    tree.nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Button && node.label() == Some(label))
        .map(|(_, node)| node)
}

fn find_day_cell<'a>(tree: &'a TreeUpdate, needle: &str) -> Option<&'a Node> {
    tree.nodes
        .iter()
        .find(|(_, node)| {
            node.role() == Role::GridCell
                && node.label().is_some_and(|label| label.contains(needle))
        })
        .map(|(_, node)| node)
}

fn find_spin_button<'a>(tree: &'a TreeUpdate, label: &str) -> Option<&'a Node> {
    tree.nodes
        .iter()
        .find(|(_, node)| node.role() == Role::SpinButton && node.label() == Some(label))
        .map(|(_, node)| node)
}

fn period_buttons(tree: &TreeUpdate) -> Vec<&Node> {
    let mut buttons: Vec<(usize, &Node)> = tree
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::RadioButton)
        .map(|(_, node)| (node.position_in_set().unwrap_or(usize::MAX), node))
        .collect();
    buttons.sort_by_key(|(pos, _)| *pos);
    buttons.into_iter().map(|(_, node)| node).collect()
}

fn snapshot_system_env() -> BTreeMap<&'static str, Option<OsString>> {
    SYSTEM_LOCALE_ZONE_VARS
        .into_iter()
        .map(|key| (key, env::var_os(key)))
        .collect()
}

fn assert_system_env_unchanged(before: &BTreeMap<&'static str, Option<OsString>>, context: &str) {
    let after = snapshot_system_env();
    assert_eq!(
        &after, before,
        "{context}: tour must never mutate system locale or time zone env vars"
    );
}

fn settings_file_contents(tour: &BootedTour) -> Option<Vec<u8>> {
    fs::read(tour.app.paths().settings_file()).ok()
}

fn read_settings_json(tour: &BootedTour) -> Value {
    let bytes = fs::read(tour.app.paths().settings_file()).expect("read settings.json");
    serde_json::from_slice(&bytes).expect("settings.json is valid JSON")
}

fn assert_only_language_locale_changed(
    before: &Value,
    after: &Value,
    expected_locale: &str,
    context: &str,
) {
    let mut expected = before.clone();
    expected["language"] = json!({ "locale": expected_locale });
    assert_eq!(
        after, &expected,
        "{context}: language button must write only language.locale = {expected_locale:?} in settings.json"
    );
}

fn home_root(tour: &BootedTour) -> PathBuf {
    tour.app
        .paths()
        .config_dir()
        .parent()
        .expect("YARD_HOME parent")
        .to_path_buf()
}

fn tour_files_under(home: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(home: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let rel = path.strip_prefix(home).unwrap_or(&path);
            let mut comps = rel.components();
            let first = comps.next().and_then(|c| c.as_os_str().to_str());
            if matches!(first, Some("config" | "logs" | "cache" | "themes")) {
                continue;
            }
            if first == Some("data") {
                let second = comps.next().and_then(|c| c.as_os_str().to_str());
                if matches!(second, Some("store")) {
                    continue;
                }
                if let Some(name) = second
                    && (name.starts_with("data.sqlite")
                        || matches!(
                            name,
                            "layout.json" | "state.json" | "session.json" | "window.json"
                        ))
                {
                    continue;
                }
            }
            if path.is_dir() {
                walk(home, &path, out);
            } else if path.is_file()
                && let Ok(bytes) = fs::read(&path)
            {
                out.insert(path, bytes);
            }
        }
    }
    let mut files = BTreeMap::new();
    walk(home, home, &mut files);
    files
}

fn assert_no_host_side_effects(tour: &BootedTour, context: &str) {
    assert!(
        !tour.cx.did_prompt_for_paths(),
        "{context}: tour must never open a system open-file dialog"
    );
    assert!(
        !tour.cx.did_prompt_for_new_path(),
        "{context}: tour must never open a system save-file dialog"
    );
    assert_eq!(
        tour.cx.opened_url(),
        None,
        "{context}: tour must never open an external URL"
    );
    let extra = tour_files_under(&home_root(tour));
    assert!(
        extra.is_empty(),
        "{context}: date_pickers_tour must write no extra files, found {extra:?}"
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

fn clean_field(value: &str) -> &str {
    value.trim_matches('"')
}

fn matching_picker_groups(
    trace: &Trace,
    name: &str,
    required_fields: &[(&str, &str)],
) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|group| {
            group.name == name
                && group.level == Level::INFO
                && required_fields.iter().all(|(key, expected)| {
                    group
                        .fields
                        .get(*key)
                        .is_some_and(|actual| clean_field(actual) == *expected)
                })
        })
        .collect()
}

fn assert_has_group_with_debug(
    trace: &Trace,
    name: &str,
    required_fields: &[(&str, &str)],
    context: &str,
) {
    let groups = matching_picker_groups(trace, name, required_fields);
    let has_debug = groups.iter().any(|group| {
        trace
            .lines()
            .iter()
            .any(|line| line.group == Some(group.id) && line.level == Level::DEBUG)
    });
    assert!(
        has_debug,
        "{context}: expected INFO span `{name}` with fields {required_fields:?} containing a DEBUG event; matching={groups:#?}, all_groups={:#?}",
        trace.groups()
    );
}

fn assert_privacy_clean(trace: &Trace, picker_labels: &[String], context: &str) {
    let mut dump = String::new();
    for group in trace.groups() {
        let _ = write!(
            dump,
            "group({} {} {:?}) ",
            group.target, group.name, group.fields
        );
        let is_picker_or_tour =
            group.target.starts_with(EXT_NAME) || group.target.contains("date_pickers");
        if is_picker_or_tour {
            for (key, value) in &group.fields {
                let lower_key = key.to_ascii_lowercase();
                assert!(
                    !FORBIDDEN_PRIVACY_FIELDS.contains(&lower_key.as_str()),
                    "{context}: {} must not log sensitive field {key:?}: {group:#?}",
                    group.name
                );
                let cleaned = clean_field(value);
                assert!(
                    !FORBIDDEN_PERIOD_TOKENS.contains(&cleaned),
                    "{context}: {} leaked day period {cleaned:?} in field {key:?}: {group:#?}",
                    group.name
                );
            }
        }
    }
    for line in trace.lines() {
        let _ = write!(
            dump,
            "line({} {:?} {:?}) ",
            line.target, line.message, line.fields
        );
        let is_picker_or_tour =
            line.target.starts_with(EXT_NAME) || line.target.contains("date_pickers");
        if is_picker_or_tour {
            for (key, value) in &line.fields {
                let lower_key = key.to_ascii_lowercase();
                assert!(
                    !FORBIDDEN_PRIVACY_FIELDS.contains(&lower_key.as_str()),
                    "{context}: line in {} must not log sensitive field {key:?}: {line:#?}",
                    line.target
                );
                let cleaned = clean_field(value);
                assert!(
                    !FORBIDDEN_PERIOD_TOKENS.contains(&cleaned),
                    "{context}: line in {} leaked day period {cleaned:?} in field {key:?}: {line:#?}",
                    line.target
                );
            }
            for token in line
                .message
                .split(|ch: char| !ch.is_alphanumeric() && ch != '-' && ch != '_')
            {
                assert!(
                    !FORBIDDEN_PERIOD_TOKENS.contains(&token),
                    "{context}: line in {} leaked day period token {token:?} in message: {line:#?}",
                    line.target
                );
            }
        }
    }
    for record in trace.records() {
        let _ = write!(dump, "record({} {:?}) ", record.target, record.message);
    }

    let dump_lower = dump.to_ascii_lowercase();
    for needle in FORBIDDEN_DATE_LOG_SUBSTRINGS
        .iter()
        .chain(FORBIDDEN_TIME_LOG_SUBSTRINGS.iter())
    {
        assert!(
            !dump_lower.contains(&needle.to_ascii_lowercase()),
            "{context}: date/time text {needle:?} leaked into logs:\n{dump}"
        );
    }
    for label in picker_labels {
        let trimmed = label.trim();
        assert!(
            !trimmed.is_empty(),
            "{context}: picker label must be non-empty"
        );
        assert!(
            !dump_lower.contains(&trimmed.to_ascii_lowercase()),
            "{context}: picker label {trimmed:?} leaked into logs:\n{dump}"
        );
    }
}

fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("workspace root")
        .to_path_buf()
}

fn strip_rust_comments(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut chars = source.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '/' && chars.peek() == Some(&'/') {
            for c in chars.by_ref() {
                if c == '\n' {
                    out.push('\n');
                    break;
                }
            }
            continue;
        }
        if ch == '/' && chars.peek() == Some(&'*') {
            chars.next();
            let mut depth = 1usize;
            while depth > 0 {
                let Some(c) = chars.next() else {
                    break;
                };
                if c == '\n' {
                    out.push('\n');
                } else if c == '/' && chars.peek() == Some(&'*') {
                    chars.next();
                    depth += 1;
                } else if c == '*' && chars.peek() == Some(&'/') {
                    chars.next();
                    depth -= 1;
                }
            }
            continue;
        }
        out.push(ch);
    }
    out
}

fn collect_rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = path.file_name().unwrap().to_string_lossy();
        if path.is_dir() {
            if name != "tests" {
                collect_rust_files(&path, out);
            }
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs")
            && name != "tests.rs"
            && name != "testing.rs"
            && !name.ends_with("_tests.rs")
        {
            out.push(path);
        }
    }
}

#[test]
fn unset_date_pickers_tour_does_nothing_and_logs_no_warning_or_picker_groups() {
    let _guard = DatePickersTourGuard::acquire();
    let env_before = snapshot_system_env();
    let mut empty_shell = BootedTour::open_custom(&[], None, &[], 16., 1400., 900.);
    let baseline_text = empty_shell.shaped_lines();

    capture_logs(|trace| {
        let mut tour = open_tour(None, base_settings(), 1400., 900.);
        let settings_before = settings_file_contents(&tour);
        let spec = date_spec();
        {
            let mut visual = tour.visual();
            assert!(
                visual.debug_bounds(spec.card_selector()).is_none(),
                "unset {ENV} must draw no tour card"
            );
            assert!(
                visual.debug_bounds(spec.title_selector()).is_none(),
                "unset {ENV} must draw no tour title"
            );
            assert!(
                visual.debug_bounds(spec.group_selector(0)).is_none(),
                "unset {ENV} must draw no tour groups"
            );
            for picker in [
                PICKER_DATE_BOUNDED,
                PICKER_DATE_WEEKDAYS,
                PICKER_TIME,
                PICKER_RANGE,
            ] {
                assert!(
                    visual.debug_bounds(picker_sel(picker, "field")).is_none(),
                    "unset {ENV} must mount no picker {picker:?}"
                );
            }
        }
        assert_eq!(
            tour.shaped_lines(),
            baseline_text,
            "unset {ENV} must draw nothing beyond the empty shell"
        );
        assert_eq!(
            settings_file_contents(&tour),
            settings_before,
            "unset {ENV} must not change settings"
        );
        assert_no_host_side_effects(&tour, "unset");
        assert_system_env_unchanged(&env_before, "unset");

        let groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| {
                group.name.starts_with("date-pickers-tour") || group.name.starts_with("picker-")
            })
            .collect();
        assert!(
            groups.is_empty(),
            "unset {ENV} must open no date-pickers-tour* or picker-* groups: {groups:#?}"
        );
        let tour_lines: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|line| line.target.starts_with(EXT_NAME))
            .collect();
        assert!(
            tour_lines.is_empty(),
            "unset {ENV} must emit no date_pickers_tour trace lines: {tour_lines:#?}"
        );
        assert!(
            filtered_warnings(trace).is_empty(),
            "unset {ENV} must log no warning: {:?}",
            filtered_warnings(trace)
        );
        trace.assert_no_errors();
    });
}

#[test]
fn unknown_date_pickers_tour_case_warns_and_draws_nothing() {
    let _guard = DatePickersTourGuard::acquire();
    let env_before = snapshot_system_env();
    let baseline_text = open_tour(None, base_settings(), 1400., 900.).shaped_lines();

    capture_logs(|trace| {
        let mut unknown = open_tour(
            Some("unknown-date-pickers-case"),
            base_settings(),
            1400.,
            900.,
        );
        let settings_before = settings_file_contents(&unknown);
        let spec = date_spec();
        {
            let mut visual = unknown.visual();
            assert!(
                visual.debug_bounds(spec.card_selector()).is_none(),
                "unknown {ENV} case must draw no tour card"
            );
            assert!(
                visual.debug_bounds(spec.title_selector()).is_none(),
                "unknown {ENV} case must draw no tour title"
            );
            assert!(
                visual.debug_bounds(spec.group_selector(0)).is_none(),
                "unknown {ENV} case must draw no tour groups"
            );
            for picker in [
                PICKER_DATE_BOUNDED,
                PICKER_DATE_WEEKDAYS,
                PICKER_TIME,
                PICKER_RANGE,
            ] {
                assert!(
                    visual.debug_bounds(picker_sel(picker, "field")).is_none(),
                    "unknown {ENV} case must mount no picker {picker:?}"
                );
            }
        }
        tour_cards_support::assert_refused_page(
            &mut unknown,
            &baseline_text,
            "date_pickers_tour",
            true,
        );
        assert_eq!(
            settings_file_contents(&unknown),
            settings_before,
            "unknown {ENV} case must not change settings"
        );
        assert_no_host_side_effects(&unknown, "unknown");
        assert_system_env_unchanged(&env_before, "unknown");

        let warnings = filtered_warnings(trace);
        assert!(
            warnings.iter().any(|message| {
                message.contains(ENV) || message.contains("unknown-date-pickers-case")
            }),
            "expected a WARN naming {ENV} or the unknown case value: {warnings:?}"
        );
        let picker_groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| group.name.starts_with("picker-"))
            .collect();
        assert!(
            picker_groups.is_empty(),
            "unknown {ENV} case must open no picker-* groups: {picker_groups:#?}"
        );
        trace.assert_no_errors();
    });
}

#[test]
fn date_pickers_tour_follows_the_shared_card_template_in_all_cases() {
    let _guard = DatePickersTourGuard::acquire();
    verify_tour_card_template_with_env(date_spec(), "date");
    clear_tour_env();
    verify_tour_card_template_with_env(time_spec(), "time");
    clear_tour_env();
    verify_tour_card_template_with_env(range_spec(), "range");
}

#[test]
fn date_case_shows_bounded_and_weekday_pickers_enforces_constraints_runs_actions_and_relocalizes() {
    let _guard = DatePickersTourGuard::acquire();
    let env_before = snapshot_system_env();
    let initial_settings = base_settings();
    let mut tour = open_tour(Some("date"), initial_settings.clone(), 1400., 1000.);
    tour.cx
        .update(|cx| set_system_locale_for_tests(cx, Some("en")));
    tour.redraw();

    let spec = date_spec();
    {
        let mut visual = tour.visual();
        let card = bounds(&mut visual, spec.card_selector());
        let title = bounds(&mut visual, spec.title_selector());
        let en_btn = bounds(&mut visual, BTN_ENGLISH);
        let vi_btn = bounds(&mut visual, BTN_VIETNAMESE);
        let bounded = bounds(&mut visual, picker_sel(PICKER_DATE_BOUNDED, "field"));
        let weekdays = bounds(&mut visual, picker_sel(PICKER_DATE_WEEKDAYS, "field"));
        for (name, rect) in [
            (spec.title_selector(), title),
            (BTN_ENGLISH, en_btn),
            (BTN_VIETNAMESE, vi_btn),
            (picker_sel(PICKER_DATE_BOUNDED, "field"), bounded),
            (picker_sel(PICKER_DATE_WEEKDAYS, "field"), weekdays),
        ] {
            assert!(
                contains_rect(card, rect),
                "{name} ({rect:?}) must sit inside card ({card:?})"
            );
        }
        assert_has_group_status(&mut visual, "date case");
        // English date segment order: Month < Day < Year.
        let month_x = bounds(
            &mut visual,
            picker_sel(PICKER_DATE_BOUNDED, "segment/month"),
        )
        .left();
        let day_x = bounds(&mut visual, picker_sel(PICKER_DATE_BOUNDED, "segment/day")).left();
        let year_x = bounds(&mut visual, picker_sel(PICKER_DATE_BOUNDED, "segment/year")).left();
        assert!(
            month_x < day_x && day_x < year_x,
            "English bounded date segments must be Month < Day < Year ({month_x:?}, {day_x:?}, {year_x:?})"
        );
    }

    // Fixed initial values (no machine clock): bounded = 2028-02-14, weekdays = 2028-02-16.
    let bounded_tree = date_snapshot(&mut tour, PICKER_DATE_BOUNDED);
    assert_eq!(
        trigger_node(&bounded_tree).value(),
        Some("2/14/28"),
        "bounded date picker must start at fixed value 2028-02-14"
    );
    let weekdays_tree = date_snapshot(&mut tour, PICKER_DATE_WEEKDAYS);
    assert_eq!(
        trigger_node(&weekdays_tree).value(),
        Some("2/16/28"),
        "no-weekends date picker must start at fixed value 2028-02-16"
    );
    assert_status_shows_any(
        &mut tour,
        &["2/14/28", "Feb 14, 2028", "February 14, 2028"],
        "date case initial bounded status line",
    );

    // 1. Bounded picker (1–28 February 2028): open on value, month buttons stop at bounds,
    //    keyboard moves as contract says, out-of-bounds day refuses, valid day commits & updates status.
    click_and_redraw(&mut tour, picker_sel(PICKER_DATE_BOUNDED, "trigger"), 3);
    let open_bounded = date_snapshot(&mut tour, PICKER_DATE_BOUNDED);
    assert_eq!(
        calendar_heading(&open_bounded),
        Some(format_year_month_for("en", 2028, 2).as_str()),
        "bounded calendar must open on February 2028"
    );
    let active = active_day_node(&open_bounded).expect("active day on open");
    assert!(
        active
            .label()
            .is_some_and(|label| label.contains("February 14, 2028")),
        "bounded calendar must open on initial value 2028-02-14; active={:?}",
        active.label()
    );
    assert_eq!(active.is_selected(), Some(true));
    assert_eq!(
        column_headers(&open_bounded).first().copied(),
        Some("Sunday"),
        "English calendar week must start on Sunday"
    );
    assert!(
        find_button(&open_bounded, "Previous month")
            .expect("Previous month button")
            .is_disabled(),
        "Previous month button must stop at 2028-02-01 bound"
    );
    assert!(
        find_button(&open_bounded, "Next month")
            .expect("Next month button")
            .is_disabled(),
        "Next month button must stop at 2028-02-28 bound"
    );
    let past_max = find_day_cell(&open_bounded, "February 29, 2028")
        .expect("2028-02-29 cell visible in February 2028");
    assert!(past_max.is_disabled(), "2028-02-29 must be disabled");
    assert_eq!(
        past_max.description(),
        Some("This date is outside the allowed range."),
        "2028-02-29 must explain the bounds constraint"
    );

    // Keyboard navigation: right (+1), down (+7), home (Sunday), end (Saturday), pagedown (+1m), pageup (-1m).
    for (key, expected_date) in [
        ("right", "February 15, 2028"),
        ("down", "February 22, 2028"),
        ("home", "February 20, 2028"),
        ("end", "February 26, 2028"),
        ("pagedown", "March 26, 2028"),
        ("pageup", "February 26, 2028"),
    ] {
        send_key(&mut tour, key);
        let snap = date_snapshot(&mut tour, PICKER_DATE_BOUNDED);
        let label = active_day_node(&snap).and_then(|node| node.label());
        assert!(
            label.is_some_and(|text| text.contains(expected_date)),
            "pressing {key} must move active day to {expected_date:?}; got {label:?}"
        );
    }

    // Try a day past the bounds (2028-02-29): refused, calendar stays open, value unchanged.
    click_and_redraw(
        &mut tour,
        picker_sel(PICKER_DATE_BOUNDED, "calendar/day/2028-02-29"),
        2,
    );
    assert!(
        tour.visual()
            .debug_bounds(picker_sel(PICKER_DATE_BOUNDED, "calendar"))
            .is_some(),
        "clicking out-of-bounds 2028-02-29 must keep calendar open"
    );
    let refused_bounded = date_snapshot(&mut tour, PICKER_DATE_BOUNDED);
    assert!(
        calendar_status(&refused_bounded)
            .is_some_and(|text| text.contains("This date is outside the allowed range.")),
        "refusing 2028-02-29 must explain the bounds refusal in calendar status: {:?}",
        calendar_status(&refused_bounded)
    );
    assert_eq!(
        trigger_node(&refused_bounded).value(),
        Some("2/14/28"),
        "refused out-of-bounds click must not change picker value"
    );

    // Choose a valid day (2028-02-10): commits, closes calendar, updates value and status line.
    click_and_redraw(
        &mut tour,
        picker_sel(PICKER_DATE_BOUNDED, "calendar/day/2028-02-10"),
        3,
    );
    assert!(
        tour.visual()
            .debug_bounds(picker_sel(PICKER_DATE_BOUNDED, "calendar"))
            .is_none(),
        "choosing valid 2028-02-10 must close the calendar"
    );
    assert_eq!(
        trigger_node(&date_snapshot(&mut tour, PICKER_DATE_BOUNDED)).value(),
        Some("2/10/28"),
        "choosing 2028-02-10 must update bounded picker value"
    );
    assert_status_shows_any(
        &mut tour,
        &["2/10/28", "Feb 10, 2028", "February 10, 2028"],
        "date case status line after choosing 2028-02-10",
    );

    // 2. Second picker (no weekends): open on value, try Saturday 2028-02-19 -> refused.
    click_and_redraw(&mut tour, picker_sel(PICKER_DATE_WEEKDAYS, "trigger"), 3);
    let open_weekdays = date_snapshot(&mut tour, PICKER_DATE_WEEKDAYS);
    assert!(
        active_day_node(&open_weekdays)
            .and_then(|node| node.label())
            .is_some_and(|label| label.contains("February 16, 2028")),
        "weekdays calendar must open on fixed value 2028-02-16"
    );
    let saturday = find_day_cell(&open_weekdays, "February 19, 2028")
        .expect("Saturday 2028-02-19 visible in February 2028");
    assert!(
        saturday.is_disabled(),
        "Saturday 2028-02-19 must be disabled"
    );
    assert_eq!(
        saturday.description(),
        Some("Weekend dates are unavailable."),
        "Saturday 2028-02-19 must explain the weekend constraint"
    );
    click_and_redraw(
        &mut tour,
        picker_sel(PICKER_DATE_WEEKDAYS, "calendar/day/2028-02-19"),
        2,
    );
    assert!(
        tour.visual()
            .debug_bounds(picker_sel(PICKER_DATE_WEEKDAYS, "calendar"))
            .is_some(),
        "clicking weekend Saturday must keep calendar open"
    );
    let refused_weekdays = date_snapshot(&mut tour, PICKER_DATE_WEEKDAYS);
    assert!(
        calendar_status(&refused_weekdays)
            .is_some_and(|text| text.contains("Weekend dates are unavailable.")),
        "refusing Saturday must explain weekend refusal in status: {:?}",
        calendar_status(&refused_weekdays)
    );
    assert_eq!(
        trigger_node(&refused_weekdays).value(),
        Some("2/16/28"),
        "refused Saturday must not change weekdays picker value"
    );
    send_key(&mut tour, "escape");

    // 3. Press Tiếng Việt: writes ONLY language.locale = "vi", re-localizes segments, status,
    //    calendar week start (Monday / Thứ Hai), month heading, and weekend reason.
    click_and_redraw(&mut tour, BTN_VIETNAMESE, 3);
    tour.cx.read(|cx| assert_eq!(locale(cx).as_str(), "vi"));
    assert_only_language_locale_changed(
        &initial_settings,
        &read_settings_json(&tour),
        "vi",
        "date case Tiếng Việt button",
    );
    {
        let mut visual = tour.visual();
        let day_x = bounds(&mut visual, picker_sel(PICKER_DATE_BOUNDED, "segment/day")).left();
        let month_x = bounds(
            &mut visual,
            picker_sel(PICKER_DATE_BOUNDED, "segment/month"),
        )
        .left();
        let year_x = bounds(&mut visual, picker_sel(PICKER_DATE_BOUNDED, "segment/year")).left();
        assert!(
            day_x < month_x && month_x < year_x,
            "Vietnamese bounded date segments must re-order to Day < Month < Year ({day_x:?}, {month_x:?}, {year_x:?})"
        );
    }
    assert_status_shows_any(
        &mut tour,
        &["10/02/2028", "10 thg 2, 2028", "10 tháng 2 2028"],
        "date case status line in Vietnamese",
    );

    click_and_redraw(&mut tour, picker_sel(PICKER_DATE_BOUNDED, "trigger"), 3);
    let vi_bounded = date_snapshot(&mut tour, PICKER_DATE_BOUNDED);
    assert_eq!(
        calendar_heading(&vi_bounded),
        Some(format_year_month_for("vi", 2028, 2).as_str()),
        "Vietnamese calendar must show localized month heading"
    );
    assert_eq!(
        column_headers(&vi_bounded).first().copied(),
        Some("Thứ Hai"),
        "Vietnamese calendar week must start on Monday (Thứ Hai)"
    );
    send_key(&mut tour, "escape");

    click_and_redraw(&mut tour, picker_sel(PICKER_DATE_WEEKDAYS, "trigger"), 3);
    let vi_weekdays = date_snapshot(&mut tour, PICKER_DATE_WEEKDAYS);
    let vi_sat = find_day_cell(&vi_weekdays, "19").expect("Vietnamese 19th cell");
    assert!(vi_sat.is_disabled());
    assert_eq!(
        vi_sat.description(),
        Some("Không thể chọn ngày cuối tuần."),
        "Vietnamese weekend cell must show localized weekend refusal"
    );
    send_key(&mut tour, "escape");

    // 4. Press English: writes ONLY language.locale = "en" and never mutates system locale.
    tour.cx
        .update(|cx| set_system_locale_for_tests(cx, Some("vi")));
    click_and_redraw(&mut tour, BTN_ENGLISH, 3);
    tour.cx.read(|cx| assert_eq!(locale(cx).as_str(), "en"));
    assert_only_language_locale_changed(
        &initial_settings,
        &read_settings_json(&tour),
        "en",
        "date case English button",
    );
    tour.app.write_settings(&mut tour.cx, initial_settings);
    draw_frames(&mut tour, 2);
    tour.cx.read(|cx| assert_eq!(locale(cx).as_str(), "vi"));

    assert_no_host_side_effects(&tour, "date");
    assert_system_env_unchanged(&env_before, "date");
}

#[test]
fn time_case_shows_bounded_time_picker_runs_actions_and_relocalizes() {
    let _guard = DatePickersTourGuard::acquire();
    let env_before = snapshot_system_env();
    let initial_settings = base_settings();
    let mut tour = open_tour(Some("time"), initial_settings.clone(), 1400., 900.);
    tour.cx
        .update(|cx| set_system_locale_for_tests(cx, Some("en")));
    tour.redraw();

    let spec = time_spec();
    {
        let mut visual = tour.visual();
        let card = bounds(&mut visual, spec.card_selector());
        let field = bounds(&mut visual, picker_sel(PICKER_TIME, "field"));
        let period = bounds(&mut visual, picker_sel(PICKER_TIME, "segment/period"));
        assert!(
            contains_rect(card, field),
            "TimePicker must sit inside card"
        );
        assert!(
            contains_rect(card, period),
            "English TimePicker must draw AM/PM period control"
        );
        assert_has_group_status(&mut visual, "time case");
    }

    // Initial fixed value: 09:30 in English 12-hour clock (1..=12 with AM selected).
    let init_snap = time_snapshot(&mut tour, PICKER_TIME);
    let hour = find_spin_button(&init_snap, "Hour").expect("English Hour spin button");
    let minute = find_spin_button(&init_snap, "Minute").expect("English Minute spin button");
    assert_eq!(hour.value(), Some("09"), "initial fixed hour must be 09");
    assert_eq!(hour.min_numeric_value(), Some(1.0));
    assert_eq!(hour.max_numeric_value(), Some(12.0));
    assert_eq!(
        minute.value(),
        Some("30"),
        "initial fixed minute must be 30"
    );
    let periods = period_buttons(&init_snap);
    assert_eq!(periods.len(), 2, "English must expose AM and PM choices");
    assert_eq!(periods[0].label(), Some("AM"));
    assert_eq!(periods[0].is_selected(), Some(true));
    assert_eq!(periods[1].label(), Some("PM"));
    assert_eq!(periods[1].is_selected(), Some(false));
    assert_status_shows_any(
        &mut tour,
        &["9:30\u{202f}AM", "9:30 AM"],
        "time case initial English status line",
    );

    // 1. Step hour up (09 -> 10), move right to minute, step down (30 -> 29), commit with Enter.
    click_and_redraw(&mut tour, picker_sel(PICKER_TIME, "segment/hour"), 2);
    send_key(&mut tour, "up");
    send_key(&mut tour, "right");
    send_key(&mut tour, "down");
    send_key(&mut tour, "enter");
    let stepped = time_snapshot(&mut tour, PICKER_TIME);
    assert_eq!(
        find_spin_button(&stepped, "Hour").and_then(|n| n.value()),
        Some("10")
    );
    assert_eq!(
        find_spin_button(&stepped, "Minute").and_then(|n| n.value()),
        Some("29")
    );
    assert_status_shows_any(
        &mut tour,
        &["10:29\u{202f}AM", "10:29 AM"],
        "time case status line after stepping to 10:29 AM",
    );

    // 2. Type digits past lower bound (07:29 < 08:00): refused with message, value stays 10:29.
    click_and_redraw(&mut tour, picker_sel(PICKER_TIME, "segment/hour"), 2);
    type_digits(&mut tour, "07");
    send_key(&mut tour, "enter");
    assert!(
        tour.visual()
            .debug_bounds(picker_sel(PICKER_TIME, "error"))
            .is_some(),
        "typing 07:29 below 08:00 bound must show an error message"
    );
    assert_status_shows_any(
        &mut tour,
        &["This time is outside the allowed range."],
        "time case bounds refusal message",
    );
    assert_status_shows_any(
        &mut tour,
        &["10:29\u{202f}AM", "10:29 AM"],
        "refused 07:29 must keep committed 10:29 AM",
    );

    // 3. Cancel draft, type 59 into minute, step up past 59: refused, never wrapped to 00.
    send_key(&mut tour, "escape");
    click_and_redraw(&mut tour, picker_sel(PICKER_TIME, "segment/minute"), 2);
    type_digits(&mut tour, "59");
    send_key(&mut tour, "up");
    let past_59 = time_snapshot(&mut tour, PICKER_TIME);
    assert_eq!(
        find_spin_button(&past_59, "Minute").and_then(|n| n.value()),
        Some("59"),
        "stepping past minute 59 must never wrap to 00"
    );
    assert!(
        tour.visual()
            .debug_bounds(picker_sel(PICKER_TIME, "error"))
            .is_some(),
        "stepping past minute 59 must show a refusal message"
    );
    send_key(&mut tour, "enter");
    assert_status_shows_any(
        &mut tour,
        &["10:29\u{202f}AM", "10:29 AM"],
        "pressing Enter after a refused step must commit nothing new",
    );

    // 4. Cancel draft, type 09 -> Enter (09:29 AM), then switch AM -> PM (21:29, inside 08:00..=22:00).
    send_key(&mut tour, "escape");
    click_and_redraw(&mut tour, picker_sel(PICKER_TIME, "segment/hour"), 2);
    type_digits(&mut tour, "09");
    send_key(&mut tour, "enter");
    click_and_redraw(&mut tour, picker_sel(PICKER_TIME, "segment/period/pm"), 3);
    let pm_snap = time_snapshot(&mut tour, PICKER_TIME);
    let pm_periods = period_buttons(&pm_snap);
    assert_eq!(pm_periods[0].is_selected(), Some(false));
    assert_eq!(pm_periods[1].is_selected(), Some(true));
    assert_status_shows_any(
        &mut tour,
        &["9:29\u{202f}PM", "9:29 PM"],
        "time case status line after switching to PM",
    );

    // 5. Press Tiếng Việt: writes ONLY language.locale = "vi", re-localizes to 24-hour clock
    //    (no AM/PM, hour 0..=23 showing 21, status line 21:29).
    click_and_redraw(&mut tour, BTN_VIETNAMESE, 3);
    tour.cx.read(|cx| assert_eq!(locale(cx).as_str(), "vi"));
    assert_only_language_locale_changed(
        &initial_settings,
        &read_settings_json(&tour),
        "vi",
        "time case Tiếng Việt button",
    );
    assert!(
        tour.visual()
            .debug_bounds(picker_sel(PICKER_TIME, "segment/period"))
            .is_none(),
        "Vietnamese 24-hour TimePicker must hide AM/PM period control"
    );
    let vi_snap = time_snapshot(&mut tour, PICKER_TIME);
    let vi_hour = find_spin_button(&vi_snap, "Giờ").expect("Vietnamese Giờ spin button");
    let vi_minute = find_spin_button(&vi_snap, "Phút").expect("Vietnamese Phút spin button");
    assert_eq!(vi_hour.min_numeric_value(), Some(0.0));
    assert_eq!(vi_hour.max_numeric_value(), Some(23.0));
    assert_eq!(
        vi_hour.value(),
        Some("21"),
        "9:29 PM must display as hour 21 in vi"
    );
    assert_eq!(vi_minute.value(), Some("29"));
    assert_status_shows_any(
        &mut tour,
        &["21:29"],
        "time case Vietnamese 24h status line",
    );

    // 6. Step past 23 in Vietnamese 24h: refused with localized message, never wraps to 00.
    click_and_redraw(&mut tour, picker_sel(PICKER_TIME, "segment/hour"), 2);
    type_digits(&mut tour, "23");
    send_key(&mut tour, "up");
    let past_23 = time_snapshot(&mut tour, PICKER_TIME);
    assert_eq!(
        find_spin_button(&past_23, "Giờ").and_then(|n| n.value()),
        Some("23"),
        "stepping past hour 23 must never wrap to 00"
    );
    assert_status_shows_any(
        &mut tour,
        &["Giờ này nằm ngoài phạm vi cho phép."],
        "Vietnamese bounds refusal when stepping past hour 23",
    );
    send_key(&mut tour, "escape");

    // 7. Press English: writes ONLY language.locale = "en" and returns to 12-hour clock.
    click_and_redraw(&mut tour, BTN_ENGLISH, 3);
    tour.cx.read(|cx| assert_eq!(locale(cx).as_str(), "en"));
    assert_only_language_locale_changed(
        &initial_settings,
        &read_settings_json(&tour),
        "en",
        "time case English button",
    );
    assert!(
        tour.visual()
            .debug_bounds(picker_sel(PICKER_TIME, "segment/period"))
            .is_some(),
        "returning to English must restore AM/PM period control"
    );

    assert_no_host_side_effects(&tour, "time");
    assert_system_env_unchanged(&env_before, "time");
}

#[test]
fn range_case_shows_constrained_range_picker_runs_actions_and_relocalizes() {
    let _guard = DatePickersTourGuard::acquire();
    let env_before = snapshot_system_env();
    let initial_settings = base_settings();
    let mut tour = open_tour(Some("range"), initial_settings.clone(), 1400., 1000.);
    tour.cx
        .update(|cx| set_system_locale_for_tests(cx, Some("en")));
    tour.redraw();

    let spec = range_spec();
    {
        let mut visual = tour.visual();
        let card = bounds(&mut visual, spec.card_selector());
        let field = bounds(&mut visual, picker_sel(PICKER_RANGE, "field"));
        assert!(
            contains_rect(card, field),
            "DateRangePicker must sit inside card"
        );
        assert_has_group_status(&mut visual, "range case");
    }

    // Fixed initial value: 2028-02-14 – 2028-02-16 (no machine clock).
    let init_snap = range_snapshot(&mut tour, PICKER_RANGE);
    assert_eq!(
        trigger_node(&init_snap).value(),
        Some("2/14/28 – 2/16/28"),
        "range picker must start at fixed value 2028-02-14 – 2028-02-16"
    );
    assert_status_shows_any(
        &mut tour,
        &["2/14/28", "Feb 14, 2028", "February 14, 2028"],
        "range case initial status line start date",
    );
    assert_status_shows_any(
        &mut tour,
        &["2/16/28", "Feb 16, 2028", "February 16, 2028"],
        "range case initial status line end date",
    );

    // 1. Open calendar: Apply is initially disabled; 2028-02-10 is blackout-disabled;
    //    Saturday 2028-02-12 is weekend-disabled.
    click_and_redraw(&mut tour, picker_sel(PICKER_RANGE, "trigger"), 3);
    let open_snap = range_snapshot(&mut tour, PICKER_RANGE);
    assert_eq!(
        calendar_heading(&open_snap),
        Some(format_year_month_for("en", 2028, 2).as_str()),
        "range calendar must open on February 2028"
    );
    assert!(
        find_button(&open_snap, "Apply")
            .expect("Apply button")
            .is_disabled(),
        "Apply must be disabled until a valid differing range is chosen"
    );
    let blackout = find_day_cell(&open_snap, "February 10, 2028")
        .expect("disabled day 2028-02-10 visible in February 2028");
    assert!(blackout.is_disabled(), "2028-02-10 must be disabled");
    assert_eq!(
        blackout.description(),
        Some("This date is unavailable."),
        "2028-02-10 must explain its blackout refusal"
    );
    let weekend = find_day_cell(&open_snap, "February 12, 2028")
        .expect("Saturday 2028-02-12 visible in February 2028");
    assert!(
        weekend.is_disabled(),
        "Saturday 2028-02-12 must be disabled"
    );
    assert_eq!(
        weekend.description(),
        Some("Weekend dates are unavailable."),
        "Saturday 2028-02-12 must explain its weekend refusal"
    );

    // 2. Choose start 2028-02-08, move right to preview 2028-02-09 (preview, never selected).
    click_and_redraw(
        &mut tour,
        picker_sel(PICKER_RANGE, "calendar/day/2028-02-08"),
        2,
    );
    send_key(&mut tour, "right");
    let preview_snap = range_snapshot(&mut tour, PICKER_RANGE);
    let start_cell =
        find_day_cell(&preview_snap, "February 8, 2028").expect("start cell 2028-02-08");
    assert!(
        start_cell
            .label()
            .is_some_and(|label| label.contains("Start of range")),
        "2028-02-08 must be marked as Start of range: {:?}",
        start_cell.label()
    );
    let preview_cell =
        find_day_cell(&preview_snap, "February 9, 2028").expect("preview cell 2028-02-09");
    assert!(
        preview_cell
            .label()
            .is_some_and(|label| label.contains("Preview end")),
        "moving right after choosing start must preview 2028-02-09 as Preview end: {:?}",
        preview_cell.label()
    );
    assert_eq!(
        preview_cell.is_selected(),
        Some(false),
        "preview end must never be marked selected"
    );
    assert!(
        find_button(&preview_snap, "Apply")
            .expect("Apply button")
            .is_disabled(),
        "Apply must stay disabled while only start is chosen"
    );

    // 3. Choose an end across the disabled day (2028-02-11 crosses blackout 2028-02-10):
    //    refused with explanation, Apply stays disabled.
    click_and_redraw(
        &mut tour,
        picker_sel(PICKER_RANGE, "calendar/day/2028-02-11"),
        2,
    );
    let refused_snap = range_snapshot(&mut tour, PICKER_RANGE);
    assert!(
        calendar_status(&refused_snap)
            .is_some_and(|text| text.contains("The range includes an unavailable date.")),
        "crossing disabled 2028-02-10 must explain the refusal in calendar status: {:?}",
        calendar_status(&refused_snap)
    );
    assert!(
        find_button(&refused_snap, "Apply")
            .expect("Apply button")
            .is_disabled(),
        "Apply must remain disabled after a refused span across the disabled day"
    );

    // 4. Restart on 2028-02-08, then choose 2028-02-09 and apply the range.
    click_and_redraw(
        &mut tour,
        picker_sel(PICKER_RANGE, "calendar/day/2028-02-08"),
        2,
    );
    assert!(
        find_button(&range_snapshot(&mut tour, PICKER_RANGE), "Apply")
            .expect("Apply button")
            .is_disabled(),
        "the first valid choice after a refusal must start a new range"
    );
    click_and_redraw(
        &mut tour,
        picker_sel(PICKER_RANGE, "calendar/day/2028-02-09"),
        2,
    );
    let valid_snap = range_snapshot(&mut tour, PICKER_RANGE);
    assert!(
        !find_button(&valid_snap, "Apply")
            .expect("Apply button")
            .is_disabled(),
        "Apply must be enabled for valid range 2028-02-08 – 2028-02-09"
    );
    click_and_redraw(&mut tour, picker_sel(PICKER_RANGE, "calendar/apply"), 3);
    assert!(
        tour.visual()
            .debug_bounds(picker_sel(PICKER_RANGE, "calendar"))
            .is_none(),
        "pressing Apply must close the calendar"
    );
    assert_eq!(
        trigger_node(&range_snapshot(&mut tour, PICKER_RANGE)).value(),
        Some("2/8/28 – 2/9/28"),
        "pressing Apply must commit 2028-02-08 – 2028-02-09"
    );
    assert_status_shows_any(
        &mut tour,
        &["2/8/28", "Feb 8, 2028", "February 8, 2028"],
        "range case status line after Apply (start)",
    );
    assert_status_shows_any(
        &mut tour,
        &["2/9/28", "Feb 9, 2028", "February 9, 2028"],
        "range case status line after Apply (end)",
    );

    // 5. Start another valid range (2028-02-17 – 2028-02-18) and press Escape: draft discarded.
    click_and_redraw(&mut tour, picker_sel(PICKER_RANGE, "trigger"), 3);
    click_and_redraw(
        &mut tour,
        picker_sel(PICKER_RANGE, "calendar/day/2028-02-17"),
        2,
    );
    click_and_redraw(
        &mut tour,
        picker_sel(PICKER_RANGE, "calendar/day/2028-02-18"),
        2,
    );
    assert!(
        !find_button(&range_snapshot(&mut tour, PICKER_RANGE), "Apply")
            .expect("Apply button")
            .is_disabled(),
        "draft 2028-02-17 – 2028-02-18 must enable Apply before Escape"
    );
    send_key(&mut tour, "escape");
    assert!(
        tour.visual()
            .debug_bounds(picker_sel(PICKER_RANGE, "calendar"))
            .is_none(),
        "pressing Escape must close the range calendar"
    );
    assert_eq!(
        trigger_node(&range_snapshot(&mut tour, PICKER_RANGE)).value(),
        Some("2/8/28 – 2/9/28"),
        "Escape must discard the draft and keep 2028-02-08 – 2028-02-09"
    );
    assert_status_omits_all(
        &mut tour,
        &["2/17/28", "Feb 17, 2028", "2/18/28", "Feb 18, 2028"],
        "Escape must not leak discarded draft into status line",
    );

    // 6. Press Tiếng Việt: writes ONLY language.locale = "vi", re-localizes picker, status, and calendar.
    click_and_redraw(&mut tour, BTN_VIETNAMESE, 3);
    tour.cx.read(|cx| assert_eq!(locale(cx).as_str(), "vi"));
    assert_only_language_locale_changed(
        &initial_settings,
        &read_settings_json(&tour),
        "vi",
        "range case Tiếng Việt button",
    );
    assert_eq!(
        trigger_node(&range_snapshot(&mut tour, PICKER_RANGE)).value(),
        Some("08/02/2028 – 09/02/2028"),
        "range picker trigger value must re-localize to Vietnamese"
    );
    assert_status_shows_any(
        &mut tour,
        &["08/02/2028", "8 thg 2, 2028", "8 tháng 2 2028"],
        "range case Vietnamese status line (start)",
    );
    click_and_redraw(&mut tour, picker_sel(PICKER_RANGE, "trigger"), 3);
    let vi_open = range_snapshot(&mut tour, PICKER_RANGE);
    assert_eq!(
        column_headers(&vi_open).first().copied(),
        Some("Thứ Hai"),
        "Vietnamese range calendar must start week on Monday (Thứ Hai)"
    );
    assert!(
        find_button(&vi_open, "Áp dụng").is_some(),
        "Vietnamese range calendar must localize Apply as Áp dụng"
    );
    send_key(&mut tour, "escape");

    assert_no_host_side_effects(&tour, "range");
    assert_system_env_unchanged(&env_before, "range");
}

#[test]
fn date_pickers_tour_logging_emits_expected_groups_and_never_logs_dates_times_or_labels() {
    let _guard = DatePickersTourGuard::acquire();

    // 1. `date` case logging: date-pickers-tour-init, picker-open{kind="date"},
    //    picker-refuse{kind="date", reason="bounds"|"weekend"}, picker-commit{kind="date"},
    //    picker-dismiss{kind="date", reason="escape"}, TRACE navigation; no date or label leaked.
    capture_logs(|trace| {
        let mut tour = open_tour(Some("date"), base_settings(), 1400., 1000.);
        tour.cx
            .update(|cx| set_system_locale_for_tests(cx, Some("en")));
        tour.redraw();

        let labels = vec![
            picker_label(&date_snapshot(&mut tour, PICKER_DATE_BOUNDED)),
            picker_label(&date_snapshot(&mut tour, PICKER_DATE_WEEKDAYS)),
        ];

        click_and_redraw(&mut tour, picker_sel(PICKER_DATE_BOUNDED, "trigger"), 3);
        hover_and_redraw(
            &mut tour,
            picker_sel(PICKER_DATE_BOUNDED, "calendar/day/2028-02-29"),
            2,
        );
        send_key(&mut tour, "right");
        click_and_redraw(
            &mut tour,
            picker_sel(PICKER_DATE_BOUNDED, "calendar/day/2028-02-29"),
            2,
        );
        click_and_redraw(
            &mut tour,
            picker_sel(PICKER_DATE_BOUNDED, "calendar/day/2028-02-10"),
            3,
        );

        click_and_redraw(&mut tour, picker_sel(PICKER_DATE_WEEKDAYS, "trigger"), 3);
        click_and_redraw(
            &mut tour,
            picker_sel(PICKER_DATE_WEEKDAYS, "calendar/day/2028-02-19"),
            2,
        );
        send_key(&mut tour, "escape");

        click_and_redraw(&mut tour, BTN_VIETNAMESE, 3);
        click_and_redraw(&mut tour, BTN_ENGLISH, 3);

        assert!(
            !matching_picker_groups(trace, "date-pickers-tour-init", &[]).is_empty(),
            "date case must open a `date-pickers-tour-init` INFO group: {:#?}",
            trace.groups()
        );
        assert_has_group_with_debug(trace, "picker-open", &[("kind", "date")], "date open");
        assert_has_group_with_debug(
            trace,
            "picker-refuse",
            &[("kind", "date"), ("reason", "bounds")],
            "date bounds refusal",
        );
        assert_has_group_with_debug(
            trace,
            "picker-refuse",
            &[("kind", "date"), ("reason", "weekend")],
            "date weekend refusal",
        );
        assert_has_group_with_debug(trace, "picker-commit", &[("kind", "date")], "date commit");
        assert_has_group_with_debug(
            trace,
            "picker-dismiss",
            &[("kind", "date"), ("reason", "escape")],
            "date escape dismiss",
        );
        assert!(
            trace.lines().iter().any(|line| {
                line.level == Level::TRACE && line.message.contains("navigated calendar")
            }),
            "date case keyboard navigation must log at TRACE"
        );
        assert!(
            filtered_warnings(trace).is_empty(),
            "date case must emit no WARN: {:?}",
            filtered_warnings(trace)
        );
        trace.assert_no_errors();
        assert_privacy_clean(trace, &labels, "date case logging");
    });

    // 2. `time` case logging: date-pickers-tour-init, picker-commit{kind="time"},
    //    picker-refuse{kind="time", reason="bounds"}, TRACE stepping/editing; no time or label leaked.
    capture_logs(|trace| {
        let mut tour = open_tour(Some("time"), base_settings(), 1400., 900.);
        tour.cx
            .update(|cx| set_system_locale_for_tests(cx, Some("en")));
        tour.redraw();

        let labels = vec![picker_label(&time_snapshot(&mut tour, PICKER_TIME))];

        click_and_redraw(&mut tour, picker_sel(PICKER_TIME, "segment/minute"), 2);
        send_key(&mut tour, "up");
        send_key(&mut tour, "enter");

        click_and_redraw(&mut tour, picker_sel(PICKER_TIME, "segment/hour"), 2);
        type_digits(&mut tour, "07");
        send_key(&mut tour, "enter");
        send_key(&mut tour, "escape");

        click_and_redraw(&mut tour, picker_sel(PICKER_TIME, "segment/period/pm"), 3);
        click_and_redraw(&mut tour, BTN_VIETNAMESE, 3);

        assert!(
            !matching_picker_groups(trace, "date-pickers-tour-init", &[]).is_empty(),
            "time case must open a `date-pickers-tour-init` INFO group: {:#?}",
            trace.groups()
        );
        assert_has_group_with_debug(trace, "picker-commit", &[("kind", "time")], "time commit");
        assert_has_group_with_debug(
            trace,
            "picker-refuse",
            &[("kind", "time"), ("reason", "bounds")],
            "time bounds refusal",
        );
        assert!(
            trace.lines().iter().any(|line| {
                line.level == Level::TRACE && line.message.contains("stepped picker segment")
            }),
            "time case stepping must log at TRACE"
        );
        assert!(
            filtered_warnings(trace).is_empty(),
            "time case must emit no WARN: {:?}",
            filtered_warnings(trace)
        );
        trace.assert_no_errors();
        assert_privacy_clean(trace, &labels, "time case logging");
    });

    // 3. `range` case logging: date-pickers-tour-init, picker-open{kind="range"},
    //    picker-refuse{kind="range", reason="blackout"}, exactly one picker-commit{kind="range"}
    //    (Apply commits once; Escape discards without committing), picker-dismiss{kind="range", reason="escape"};
    //    no date, time, or label leaked.
    capture_logs(|trace| {
        let mut tour = open_tour(Some("range"), base_settings(), 1400., 1000.);
        tour.cx
            .update(|cx| set_system_locale_for_tests(cx, Some("en")));
        tour.redraw();

        let labels = vec![picker_label(&range_snapshot(&mut tour, PICKER_RANGE))];

        click_and_redraw(&mut tour, picker_sel(PICKER_RANGE, "trigger"), 3);
        click_and_redraw(
            &mut tour,
            picker_sel(PICKER_RANGE, "calendar/day/2028-02-08"),
            2,
        );
        send_key(&mut tour, "right");
        click_and_redraw(
            &mut tour,
            picker_sel(PICKER_RANGE, "calendar/day/2028-02-11"),
            2,
        );
        click_and_redraw(
            &mut tour,
            picker_sel(PICKER_RANGE, "calendar/day/2028-02-08"),
            2,
        );
        click_and_redraw(
            &mut tour,
            picker_sel(PICKER_RANGE, "calendar/day/2028-02-09"),
            2,
        );
        click_and_redraw(&mut tour, picker_sel(PICKER_RANGE, "calendar/apply"), 3);

        click_and_redraw(&mut tour, picker_sel(PICKER_RANGE, "trigger"), 3);
        click_and_redraw(
            &mut tour,
            picker_sel(PICKER_RANGE, "calendar/day/2028-02-17"),
            2,
        );
        click_and_redraw(
            &mut tour,
            picker_sel(PICKER_RANGE, "calendar/day/2028-02-18"),
            2,
        );
        send_key(&mut tour, "escape");

        click_and_redraw(&mut tour, BTN_VIETNAMESE, 3);

        assert!(
            !matching_picker_groups(trace, "date-pickers-tour-init", &[]).is_empty(),
            "range case must open a `date-pickers-tour-init` INFO group: {:#?}",
            trace.groups()
        );
        assert_has_group_with_debug(trace, "picker-open", &[("kind", "range")], "range open");
        assert_has_group_with_debug(
            trace,
            "picker-refuse",
            &[("kind", "range"), ("reason", "blackout")],
            "range blackout refusal",
        );
        assert_has_group_with_debug(trace, "picker-commit", &[("kind", "range")], "range apply");
        let range_commits = matching_picker_groups(trace, "picker-commit", &[("kind", "range")]);
        assert_eq!(
            range_commits.len(),
            1,
            "Apply must commit exactly once and Escape must not commit: {range_commits:#?}"
        );
        assert_has_group_with_debug(
            trace,
            "picker-dismiss",
            &[("kind", "range"), ("reason", "escape")],
            "range escape dismiss",
        );
        assert!(
            filtered_warnings(trace).is_empty(),
            "range case must emit no WARN: {:?}",
            filtered_warnings(trace)
        );
        trace.assert_no_errors();
        assert_privacy_clean(trace, &labels, "range case logging");
    });
}

#[test]
fn date_pickers_tour_source_never_reads_machine_clock_or_mutates_system_locale_or_zone() {
    let _guard = DatePickersTourGuard::acquire();
    let src_dir = repository_root().join("examples/date_pickers_tour/src");
    let mut files = Vec::new();
    collect_rust_files(&src_dir, &mut files);
    files.sort();
    assert!(
        !files.is_empty(),
        "expected Rust source files under {}",
        src_dir.display()
    );

    let forbidden_patterns = [
        "set_var",
        "remove_var",
        "Command::new",
        "set_system_locale_for_tests",
        "to_local_date_time",
        "chrono::Local",
        "chrono::Utc",
        "Local::now",
        "Utc::now",
        "SystemTime::now",
        "systemsetup",
        "localectl",
        "timedatectl",
        "tzutil",
    ];
    let mut violations = BTreeSet::new();
    for path in files {
        let raw = fs::read_to_string(&path).expect("read date_pickers_tour source");
        let stripped = strip_rust_comments(&raw);
        for pattern in forbidden_patterns {
            if stripped.contains(pattern) {
                violations.insert(format!(
                    "{}: contains forbidden `{pattern}`",
                    path.display()
                ));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "examples/date_pickers_tour/src must never touch machine clock, system language, or time zone:\n{}",
        violations.into_iter().collect::<Vec<_>>().join("\n")
    );
}
