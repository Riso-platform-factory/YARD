#![cfg(feature = "dev")]

//! Integration, template, and logging tests for `examples/locale_formats_tour`
//! (`locale-formats` #74 part C):
//! - unset `LOCALE_FORMATS_TOUR` does nothing, draws nothing, emits no tour or formatter groups,
//!   logs no warning, and writes no file or setting;
//! - unknown `LOCALE_FORMATS_TOUR` logs a `WARN`, draws nothing, and writes no file or setting;
//! - both cases (`formats` and `settings`) draw one card titled `"Locale formats"` on the shared
//!   tour card template (`docs/src/development/ui-design-rules.md`);
//! - `formats` renders the exact pinned ICU4X 2.4 outputs listed in the tour README in English and
//!   Vietnamese from the fixed date (29 February 2028) and fixed UTC clock/offset
//!   (`2028-02-29T14:05:09Z`, `+00:00`), redraws every value in place when pressing `"English"`
//!   and `"Tiếng Việt"`, and writes `language.locale` to `settings.json`;
//! - `settings` opens the settings editor (`Settings` → `Language`), verifies the Language
//!   dropdown rows and order (`Follow system` / `Theo ngôn ngữ hệ thống`, `English`,
//!   `Tiếng Việt`), and verifies choosing each language and `Follow system` by both mouse and
//!   keyboard updates the UI and `settings.json` (removing `language.locale` on `Follow system`);
//! - logging: `locale-formatter-init{kind, style}` fires exactly once per kind and length after
//!   each language change (0 on steady-state redraws or repeated same-language clicks),
//!   `settings-editor-change{section, field}` wraps settings writes and resets in `settings`, and
//!   no formatted value, number, date, time, list item, or configured tag appears in any log line;
//! - nothing touches the system's language or time zone.
//!
//! Assumed seams for `examples/locale_formats_tour`:
//! - Workspace wiring:
//!   - Crate at `examples/locale_formats_tour` (automatically discovered by root workspace
//!     `examples/*` glob);
//!   - Added as optional dependency `locale_formats_tour` in `app/yard/Cargo.toml` (enabled under
//!     feature `dev`);
//!   - Registered once in `app/yard/src/dev/review.rs` as
//!     `("locale_formats_tour", locale_formats_tour::init)`;
//!   - Add `"LOCALE_FORMATS_TOUR"` to `ALL_TOUR_ENV_VARS` in
//!     `app/yard/tests/tour_cards_support/mod.rs`.
//! - Environment variable: `LOCALE_FORMATS_TOUR` accepts `"formats"` and `"settings"`.
//!   - Unset: returns immediately without registering views, logging warnings, or opening spans.
//!   - Unknown value: logs a `WARN` (naming `LOCALE_FORMATS_TOUR` or the case) and draws nothing.
//!   - Valid case: opens an `INFO` lifecycle group `locale-formats-tour-init` while registering
//!     and placing the root card view.
//!   - Do not register catalogs for languages beyond `en` and `vi` (so the settings dropdown lists
//!     only `Follow system`, `English`, and `Tiếng Việt`).
//! - Card template & debug selectors:
//!   - Card prefix `locale-formats-tour`:
//!     `locale-formats-tour-card`, `locale-formats-tour-title` (`Headline::new("Locale formats")`
//!     at `HeadlineSize::Small`), contiguous `locale-formats-tour-group-<n>` groups wrapped in
//!     `CardScroll::reveal_group`, each with `locale-formats-tour-group-<n>-heading`
//!     (`SectionHeader`), and optional `locale-formats-tour-group-<n>-status` (`StatusLine`),
//!     inside `CardScroll::new(...)`.
//! - `formats` case:
//!   - Language switcher buttons wrapped in `CardScroll::focus_target` inside an `ActionRow` with
//!     debug selectors and labels (non-tag IDs):
//!     - `("locale-formats-tour-lang-english", "English")` -> writes `language.locale = "en"`
//!     - `("locale-formats-tour-lang-vietnamese", "Tiếng Việt")` -> writes `language.locale = "vi"`
//!   - Fixed deterministic inputs (never reading `chrono::Local` or `SystemTime::now()`):
//!     - Numbers: `1_234_567` and `"1234567.50".parse::<yard_i18n::Decimal>()`
//!     - Fixed instant `UNIX_EPOCH + Duration::from_secs(1_835_445_909)` (`2028-02-29T14:05:09Z`)
//!       at fixed offset `+00:00` (`yard_i18n::to_date_time_with_offset`), giving civil date
//!       `2028-02-29` (`DateLength::Short`, `Medium`, `Long`), civil time `14:05:09`
//!       (`TimeLength::Short`, `Medium`), and civil date-time `2028-02-29 14:05:09`
//!       (`DateLength::Short`, `Medium`, `Long`)
//!     - Relative times against that same fixed reference instant:
//!       `reference - 180s` (3 minutes ago), `reference + 7200s` (in 2 hours), `reference` (now)
//!     - List: `&["A", "B", "C"]`
//!   - Each of the 14 formatted outputs is drawn in its own `yard_ui::Label` (for example as the
//!     value child of `yard_ui::FormRow`) so the exact ICU string is shaped verbatim.
//! - `settings` case:
//!   - Draws the `"Locale formats"` tour card with a button wrapped in `CardScroll::focus_target`
//!     having debug selector `"locale-formats-tour-open-settings"` (for example labeled
//!     `"Open Settings"`) that dispatches `settings_editor::Open` on the window, plus at least one
//!     live formatted sample (`yard_i18n::format_number(cx, 1_234_567)` in its own `Label`) so the
//!     card visibly updates in place when the language changes in Settings → Language.

mod tour_cards_support;

use gpui::{AnyWindowHandle, Bounds, Hsla, Pixels, Quad, TestAppContext, VisualTestContext, px};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    ffi::OsString,
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};
use tour_cards_support::{
    BootedTour, EnvGuard, TourSpec, approx, contains_rect, lock_tests, no_menus,
    verify_tour_card_template_with_env,
    window_bars_support::{TextRecorder, bounds, click, draw, resize},
};
use tracing::Level;
use yard_i18n::{formatter_build_count_for_tests, locale, set_system_locale_for_tests};
use yard_test::{TestApp, Trace, TraceGroup, capture_logs, press_key};
use yard_ui::{A11yPreferences, set_system_a11y_preferences_for_test};

const ENV: &str = "LOCALE_FORMATS_TOUR";
const EXT_NAME: &str = "locale_formats_tour";
const SETTINGS_EXT_NAME: &str = "settings_editor";
const PREFIX: &str = "locale-formats-tour";
const TITLE: &str = "Locale formats";

const BTN_ENGLISH: &str = "locale-formats-tour-lang-english";
const BTN_VIETNAMESE: &str = "locale-formats-tour-lang-vietnamese";
const BTN_OPEN_SETTINGS: &str = "locale-formats-tour-open-settings";

const SYSTEM_LOCALE_ZONE_VARS: [&str; 7] = [
    "LANG",
    "LC_ALL",
    "LC_MESSAGES",
    "LC_NUMERIC",
    "LC_TIME",
    "LANGUAGE",
    "TZ",
];

const MENU_ROWS: [&str; 8] = [
    "menu-row-0",
    "menu-row-1",
    "menu-row-2",
    "menu-row-3",
    "menu-row-4",
    "menu-row-5",
    "menu-row-6",
    "menu-row-7",
];

/// Pinned ICU4X 2.4 outputs for the `formats` case in English (`en`) from:
/// - numbers: `1_234_567`, `1234567.50`
/// - fixed instant `2028-02-29T14:05:09Z` at fixed offset `+00:00`
/// - relative times: `-180s`, `+7200s`, `0s` against that fixed clock
/// - list: `["A", "B", "C"]`
const EXPECTED_EN_OUTPUTS: [&str; 14] = [
    "1,234,567",
    "1,234,567.50",
    "2/29/28",
    "Feb 29, 2028",
    "February 29, 2028",
    "2:05\u{202f}PM",
    "2:05:09\u{202f}PM",
    "2/29/28, 2:05\u{202f}PM",
    "Feb 29, 2028, 2:05:09\u{202f}PM",
    "February 29, 2028 at 2:05:09\u{202f}PM",
    "3 minutes ago",
    "in 2 hours",
    "now",
    "A, B, and C",
];

/// Pinned ICU4X 2.4 outputs for the `formats` case in Vietnamese (`vi`) from the same inputs.
const EXPECTED_VI_OUTPUTS: [&str; 14] = [
    "1.234.567",
    "1.234.567,50",
    "29/02/2028",
    "29 thg 2, 2028",
    "29 tháng 2 2028",
    "14:05",
    "14:05:09",
    "14:05 29/02/2028",
    "14:05:09 29 thg 2, 2028",
    "lúc 14:05:09 29 tháng 2 2028",
    "3 phút trước",
    "sau 2 giờ nữa",
    "bây giờ",
    "A, B và C",
];

/// Exact 13 `(kind, style)` formatter keys initialized once per language by `formats`:
/// - `number` (`decimal`) is shared by both `1_234_567` and `1234567.50`
/// - `date` (`short`, `medium`, `long`)
/// - `time` (`short`, `medium`)
/// - `date-time` (`short`, `medium`, `long`)
/// - `relative` (`minute`, `hour`, `second`)
/// - `list` (`wide`)
const EXPECTED_FORMATTER_INITS: [(&str, &str); 13] = [
    ("number", "decimal"),
    ("date", "short"),
    ("date", "medium"),
    ("date", "long"),
    ("time", "short"),
    ("time", "medium"),
    ("date-time", "short"),
    ("date-time", "medium"),
    ("date-time", "long"),
    ("relative", "minute"),
    ("relative", "hour"),
    ("relative", "second"),
    ("list", "wide"),
];

const FORBIDDEN_LOG_SUBSTRINGS: [&str; 24] = [
    "1234567",
    "1,234,567",
    "1.234.567",
    "1234567.50",
    "1,234,567.50",
    "1.234.567,50",
    "2028",
    "2/29",
    "29/02",
    "feb 29",
    "february",
    "thg 2",
    "tháng 2",
    "2:05",
    "14:05",
    "3 minutes",
    "3 phút",
    "2 hours",
    "2 giờ",
    "bây giờ",
    "a, b, and c",
    "a, b và c",
    "qaa-x-tour74c",
    "fr-x-tour74d",
];

const FORBIDDEN_PRIVACY_FIELDS: [&str; 15] = [
    "value",
    "date",
    "time",
    "zone",
    "timezone",
    "items",
    "item",
    "list",
    "result",
    "output",
    "formatted",
    "tag",
    "locale",
    "requested",
    "language",
];

const FORBIDDEN_EXACT_VALUES: [&str; 6] = ["A", "B", "C", "en", "vi", "now"];

const PLANTED_INITIAL_TAG: &str = "qaa-x-tour74c";
const PLANTED_INITIAL_TOKEN: &str = "tour74c";
const PLANTED_UPDATED_TAG: &str = "fr-x-tour74d";
const PLANTED_UPDATED_TOKEN: &str = "tour74d";

struct LocaleTourGuard {
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl LocaleTourGuard {
    fn acquire() -> Self {
        let lock = lock_tests();
        // Install yard_test's inert tracing router + diagnostic logger before any test hits
        // yard_i18n callsites, preventing callsite interest-cache flakiness across test orders.
        capture_logs(|_| {});
        clear_tour_env();
        Self { _lock: lock }
    }
}

impl Drop for LocaleTourGuard {
    fn drop(&mut self) {
        clear_tour_env();
    }
}

fn clear_tour_env() {
    // SAFETY: every test in this binary holds `lock_tests()` while mutating tour env vars.
    unsafe { env::remove_var(ENV) };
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
            "register examples/locale_formats_tour as \"locale_formats_tour\" exactly once in app/yard/src/dev/review.rs"
        );
        registered
    })
}

fn registered_extensions_with_settings() -> &'static [(&'static str, yard_app::Init)] {
    static EXTENSIONS: OnceLock<Vec<(&'static str, yard_app::Init)>> = OnceLock::new();
    EXTENSIONS.get_or_init(|| {
        let all = yard::dev::extensions();
        let tour: Vec<_> = all
            .iter()
            .copied()
            .filter(|(name, _)| *name == EXT_NAME)
            .collect();
        assert_eq!(
            tour.len(),
            1,
            "register examples/locale_formats_tour as \"locale_formats_tour\" exactly once in app/yard/src/dev/review.rs"
        );
        let settings: Vec<_> = all
            .iter()
            .copied()
            .filter(|(name, _)| *name == SETTINGS_EXT_NAME)
            .collect();
        assert_eq!(
            settings.len(),
            1,
            "settings_editor must be registered once in yard::dev::extensions()"
        );
        vec![tour[0], settings[0]]
    })
}

fn formats_spec() -> TourSpec {
    TourSpec::simple(EXT_NAME, PREFIX, ENV, "formats", registered_extensions())
        .with_expected_titles(&[TITLE])
        .with_control_selectors(&[BTN_ENGLISH, BTN_VIETNAMESE])
        .without_status()
}

fn settings_spec() -> TourSpec {
    TourSpec::simple(
        EXT_NAME,
        PREFIX,
        ENV,
        "settings",
        registered_extensions_with_settings(),
    )
    .with_expected_titles(&[TITLE])
    .with_control_selectors(&[BTN_OPEN_SETTINGS])
    .single_control()
    .without_status()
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

fn open_tour(
    extensions: &[(&'static str, yard_app::Init)],
    case: Option<&str>,
    settings: Value,
    width: f32,
    height: f32,
) -> BootedTour {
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
    for (ext_name, init) in tour_cards_support::instrument_extensions(extensions) {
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
        "{context}: locale_formats_tour must write no extra files, found {extra:?}"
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

fn has_ancestor(groups: &BTreeMap<u64, TraceGroup>, start: u64, ancestor: u64) -> bool {
    let mut current = groups.get(&start).and_then(|group| group.parent);
    while let Some(id) = current {
        if id == ancestor {
            return true;
        }
        current = groups.get(&id).and_then(|group| group.parent);
    }
    false
}

fn formatter_init_counts(trace: &Trace) -> BTreeMap<(String, String), usize> {
    let mut counts = BTreeMap::new();
    for group in trace.groups() {
        if group.name == "locale-formatter-init" {
            assert_eq!(
                group.level,
                Level::INFO,
                "locale-formatter-init must be an INFO span: {group:#?}"
            );
            let kind = group
                .fields
                .get("kind")
                .map(|v| clean_field(v).to_owned())
                .unwrap_or_else(|| panic!("locale-formatter-init missing kind: {group:#?}"));
            let style = group
                .fields
                .get("style")
                .map(|v| clean_field(v).to_owned())
                .unwrap_or_else(|| panic!("locale-formatter-init missing style: {group:#?}"));
            *counts.entry((kind, style)).or_insert(0) += 1;
        }
    }
    counts
}

fn assert_exact_formatter_inits(trace: &Trace, context: &str) {
    let counts = formatter_init_counts(trace);
    let expected: BTreeMap<(String, String), usize> = EXPECTED_FORMATTER_INITS
        .into_iter()
        .map(|(kind, style)| ((kind.to_owned(), style.to_owned()), 1))
        .collect();
    assert_eq!(
        counts, expected,
        "{context}: expected locale-formatter-init exactly once per kind and length"
    );
}

fn assert_privacy_clean(trace: &Trace, extra_forbidden: &[&str], context: &str) {
    let mut dump = String::new();
    for group in trace.groups() {
        let _ = write!(
            dump,
            "group({} {} {:?}) ",
            group.target, group.name, group.fields
        );
        if (group.target.starts_with("yard_i18n") && group.name != "catalog-register")
            || group.target.starts_with(EXT_NAME)
        {
            for (key, value) in &group.fields {
                let lower_key = key.to_ascii_lowercase();
                assert!(
                    !FORBIDDEN_PRIVACY_FIELDS.contains(&lower_key.as_str()),
                    "{context}: {name} must not log sensitive field {key:?}: {group:#?}",
                    name = group.name,
                );
                let cleaned = clean_field(value);
                assert!(
                    !FORBIDDEN_EXACT_VALUES.contains(&cleaned),
                    "{context}: {name} leaked value/tag {cleaned:?} in field {key:?}: {group:#?}",
                    name = group.name,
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
        if line.target.starts_with("yard_i18n") || line.target.starts_with(EXT_NAME) {
            for (key, value) in &line.fields {
                let lower_key = key.to_ascii_lowercase();
                assert!(
                    !FORBIDDEN_PRIVACY_FIELDS.contains(&lower_key.as_str()),
                    "{context}: line in {} must not log sensitive field {key:?}: {line:#?}",
                    line.target,
                );
                let cleaned = clean_field(value);
                assert!(
                    !FORBIDDEN_EXACT_VALUES.contains(&cleaned),
                    "{context}: line in {} leaked value/tag {cleaned:?} in field {key:?}: {line:#?}",
                    line.target,
                );
            }
            for token in line
                .message
                .split(|ch: char| !ch.is_alphanumeric() && ch != '-' && ch != '_')
            {
                assert!(
                    !FORBIDDEN_EXACT_VALUES.contains(&token),
                    "{context}: line in {} leaked token {token:?} in message: {line:#?}",
                    line.target,
                );
            }
        }
    }
    for record in trace.records() {
        let _ = write!(dump, "record({} {:?}) ", record.target, record.message);
    }

    let dump_lower = dump.to_ascii_lowercase();
    for needle in FORBIDDEN_LOG_SUBSTRINGS
        .iter()
        .copied()
        .chain(extra_forbidden.iter().copied())
    {
        assert!(
            !dump_lower.contains(&needle.to_ascii_lowercase()),
            "{context}: sensitive text {needle:?} leaked into logs:\n{dump}"
        );
    }
}

fn assert_exact_outputs(lines: &[String], expected: &[&str], forbidden: &[&str], context: &str) {
    for &value in expected {
        assert!(
            lines.iter().any(|line| line == value),
            "{context}: missing exact ICU output {value:?}; shaped={lines:?}"
        );
    }
    for &stale in forbidden {
        assert!(
            !lines.iter().any(|line| line == stale),
            "{context}: stale output {stale:?} must not remain after redraw; shaped={lines:?}"
        );
    }
}

fn assert_dropdown_rows(visual: &mut VisualTestContext, expected_items: &[&'static str]) {
    let mut previous_top = None;
    for (index, item_selector) in expected_items.iter().copied().enumerate() {
        let row_selector = MENU_ROWS[index];
        let row_bounds = visual
            .debug_bounds(row_selector)
            .unwrap_or_else(|| panic!("expected {row_selector} for {item_selector:?}"));
        let item_bounds = visual
            .debug_bounds(item_selector)
            .unwrap_or_else(|| panic!("expected dropdown option {item_selector:?}"));
        assert!(
            row_bounds.intersect(&item_bounds) == item_bounds,
            "row {index} must be {item_selector:?} (row={row_bounds:?}, item={item_bounds:?})"
        );
        if let Some(prev) = previous_top {
            assert!(
                row_bounds.top() > prev,
                "row {index} ({item_selector:?}) must sit below row {} ({:?} > {:?})",
                index - 1,
                row_bounds.top(),
                prev
            );
        }
        previous_top = Some(row_bounds.top());
    }
    let extra = MENU_ROWS[expected_items.len()];
    assert!(
        visual.debug_bounds(extra).is_none(),
        "dropdown must contain exactly {} rows (unexpected {extra})",
        expected_items.len()
    );
}

fn has_border(quad: &Quad) -> bool {
    quad.border_widths.top.as_f32() > 0.
        || quad.border_widths.right.as_f32() > 0.
        || quad.border_widths.bottom.as_f32() > 0.
        || quad.border_widths.left.as_f32() > 0.
}

fn has_focus_ring_in(
    quads: &[Quad],
    bounds: Bounds<Pixels>,
    scale_factor: f32,
    border_focused: Hsla,
) -> bool {
    const TOLERANCE: f32 = 4.0;
    quads.iter().any(|quad| {
        if quad.border_color != border_focused || !has_border(quad) {
            return false;
        }
        let in_pixels = quad.bounds.map(|edge| px(edge.as_f32() / scale_factor));
        f32::from(in_pixels.left()) >= f32::from(bounds.left()) - TOLERANCE
            && f32::from(in_pixels.top()) >= f32::from(bounds.top()) - TOLERANCE
            && f32::from(in_pixels.right()) <= f32::from(bounds.right()) + TOLERANCE
            && f32::from(in_pixels.bottom()) <= f32::from(bounds.bottom()) + TOLERANCE
    })
}

fn ring_visible_on(visual: &mut VisualTestContext, selector: &'static str) -> bool {
    let Some(bounds) = visual.debug_bounds(selector) else {
        return false;
    };
    let (quads, scale, border_focused) = visual.update(|window, cx| {
        (
            window.painted_quads(),
            window.scale_factor(),
            yard_ui::palette(cx).border_focused,
        )
    });
    has_focus_ring_in(&quads, bounds, scale, border_focused)
}

fn focus_language_dropdown(tour: &mut BootedTour) {
    let window: AnyWindowHandle = tour.app.window().into();
    let mut visual = tour.visual();
    visual.update(|window, _| window.activate_window());
    for _ in 0..24 {
        if ring_visible_on(&mut visual, "field:language.locale") {
            return;
        }
        visual.simulate_keystrokes("tab");
        draw(window, &mut tour.cx);
    }
    panic!("Tab must reach field:language.locale");
}

fn open_settings_language_via_tour(tour: &mut BootedTour) {
    assert!(
        !tour
            .visual()
            .update(|window, cx| yard_shell::open_pages(window, cx))
            .contains(&"settings_editor.settings".to_owned()),
        "Settings page must be closed before clicking Open Settings"
    );
    click_and_redraw(tour, BTN_OPEN_SETTINGS, 2);
    assert!(
        tour.visual()
            .update(|window, cx| yard_shell::open_pages(window, cx))
            .contains(&"settings_editor.settings".to_owned()),
        "clicking {BTN_OPEN_SETTINGS} must open the Settings page"
    );
    click_and_redraw(tour, "settings-nav:general", 2);
    assert!(
        tour.visual()
            .debug_bounds("field:language.locale")
            .is_some(),
        "Settings → Language must draw field:language.locale"
    );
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
fn unset_locale_formats_tour_does_nothing_and_logs_no_warning_or_tour_groups() {
    let _guard = LocaleTourGuard::acquire();
    let env_before = snapshot_system_env();
    let mut empty_shell = BootedTour::open_custom(&[], None, &[], 16., 1400., 900.);
    let baseline_text = empty_shell.shaped_lines();

    capture_logs(|trace| {
        let mut tour = open_tour(registered_extensions(), None, base_settings(), 1400., 900.);
        let settings_before = settings_file_contents(&tour);
        let spec = formats_spec();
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
        assert_eq!(
            tour.cx.read(formatter_build_count_for_tests),
            0,
            "unset {ENV} must not initialize any locale formatter"
        );
        assert_no_host_side_effects(&tour, "unset");
        assert_system_env_unchanged(&env_before, "unset");

        let tour_groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| {
                group.name.starts_with("locale-formats-tour")
                    || group.name == "locale-formatter-init"
            })
            .collect();
        assert!(
            tour_groups.is_empty(),
            "unset {ENV} must open no locale-formats-tour* or locale-formatter-init groups: {tour_groups:#?}"
        );
        let tour_lines: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|line| line.target.starts_with(EXT_NAME))
            .collect();
        assert!(
            tour_lines.is_empty(),
            "unset {ENV} must emit no locale_formats_tour trace lines: {tour_lines:#?}"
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
fn unknown_locale_formats_tour_case_warns_and_draws_nothing() {
    let _guard = LocaleTourGuard::acquire();
    let env_before = snapshot_system_env();
    let baseline_text =
        open_tour(registered_extensions(), None, base_settings(), 1400., 900.).shaped_lines();

    capture_logs(|trace| {
        let mut unknown = open_tour(
            registered_extensions(),
            Some("unknown-locale-formats-case"),
            base_settings(),
            1400.,
            900.,
        );
        let settings_before = settings_file_contents(&unknown);
        let spec = formats_spec();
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
        }
        tour_cards_support::assert_refused_page(
            &mut unknown,
            &baseline_text,
            "locale_formats_tour",
            true,
        );
        assert_eq!(
            settings_file_contents(&unknown),
            settings_before,
            "unknown {ENV} case must not change settings"
        );
        assert_eq!(
            unknown.cx.read(formatter_build_count_for_tests),
            0,
            "unknown {ENV} case must not initialize any locale formatter"
        );
        assert_no_host_side_effects(&unknown, "unknown");
        assert_system_env_unchanged(&env_before, "unknown");

        let warnings = filtered_warnings(trace);
        assert!(
            warnings.iter().any(|message| {
                message.contains(ENV) || message.contains("unknown-locale-formats-case")
            }),
            "expected a WARN naming {ENV} or the unknown case value: {warnings:?}"
        );
        assert!(
            formatter_init_counts(trace).is_empty(),
            "unknown {ENV} case must not open locale-formatter-init groups"
        );
        trace.assert_no_errors();
    });
}

#[test]
fn locale_formats_tour_follows_the_shared_card_template_in_both_cases() {
    let _guard = LocaleTourGuard::acquire();
    verify_tour_card_template_with_env(formats_spec(), "formats");
    clear_tour_env();
    verify_tour_card_template_with_env(settings_spec(), "settings");
}

#[test]
fn formats_case_displays_exact_icu_outputs_redraws_in_place_and_writes_language_setting() {
    let _guard = LocaleTourGuard::acquire();
    let env_before = snapshot_system_env();
    let mut tour = open_tour(
        registered_extensions(),
        Some("formats"),
        base_settings(),
        1400.,
        1200.,
    );
    tour.cx
        .update(|cx| set_system_locale_for_tests(cx, Some("en")));
    tour.redraw();

    let spec = formats_spec();
    let initial_card = {
        let mut visual = tour.visual();
        let card = bounds(&mut visual, spec.card_selector());
        let title = bounds(&mut visual, spec.title_selector());
        let en_btn = bounds(&mut visual, BTN_ENGLISH);
        let vi_btn = bounds(&mut visual, BTN_VIETNAMESE);
        for (name, rect) in [
            (spec.title_selector(), title),
            (BTN_ENGLISH, en_btn),
            (BTN_VIETNAMESE, vi_btn),
        ] {
            assert!(
                contains_rect(card, rect),
                "{name} ({rect:?}) must sit inside card ({card:?})"
            );
        }
        card
    };

    // 1. Initial English render: title, language buttons, and all 14 exact pinned ICU outputs.
    tour.cx.read(|cx| assert_eq!(locale(cx).as_str(), "en"));
    let en_lines = tour.shaped_lines();
    assert!(
        en_lines.iter().any(|line| line == TITLE),
        "formats card must display title {TITLE:?}: {en_lines:?}"
    );
    assert!(
        en_lines.iter().any(|line| line == "English")
            && en_lines.iter().any(|line| line == "Tiếng Việt"),
        "formats card must display English and Tiếng Việt buttons: {en_lines:?}"
    );
    assert_exact_outputs(
        &en_lines,
        &EXPECTED_EN_OUTPUTS,
        &EXPECTED_VI_OUTPUTS,
        "formats initial en",
    );

    // 2. Press "Tiếng Việt": redraws in place with exact Vietnamese ICU outputs and writes settings.
    let windows_before = tour.cx.read(|cx| cx.windows().len());
    click_and_redraw(&mut tour, BTN_VIETNAMESE, 2);
    tour.cx.read(|cx| assert_eq!(locale(cx).as_str(), "vi"));
    assert_eq!(
        tour.cx.read(|cx| cx.windows().len()),
        windows_before,
        "pressing Tiếng Việt must redraw in place without opening another window"
    );
    assert!(
        !tour
            .visual()
            .update(|window, cx| yard_shell::has_modal(window, cx)),
        "pressing Tiếng Việt must redraw in place without opening a modal"
    );
    let vi_card = bounds(&mut tour.visual(), spec.card_selector());
    assert!(
        approx(vi_card.left(), initial_card.left()) && approx(vi_card.top(), initial_card.top()),
        "pressing Tiếng Việt must keep card in place (before={initial_card:?}, after={vi_card:?})"
    );
    let saved_vi = read_settings_json(&tour);
    assert_eq!(
        saved_vi["language"]["locale"],
        json!("vi"),
        "pressing Tiếng Việt must write language.locale = \"vi\" to settings.json: {saved_vi}"
    );
    assert_eq!(
        saved_vi["theme"]["mode"],
        json!("dark"),
        "pressing Tiếng Việt must preserve other settings: {saved_vi}"
    );
    let vi_lines = tour.shaped_lines();
    assert_exact_outputs(
        &vi_lines,
        &EXPECTED_VI_OUTPUTS,
        &EXPECTED_EN_OUTPUTS,
        "formats after Tiếng Việt",
    );

    // 3. Press "English": redraws in place with exact English ICU outputs and writes settings.
    click_and_redraw(&mut tour, BTN_ENGLISH, 2);
    tour.cx.read(|cx| assert_eq!(locale(cx).as_str(), "en"));
    let en_card = bounds(&mut tour.visual(), spec.card_selector());
    assert!(
        approx(en_card.left(), initial_card.left()) && approx(en_card.top(), initial_card.top()),
        "pressing English must keep card in place (before={initial_card:?}, after={en_card:?})"
    );
    let saved_en = read_settings_json(&tour);
    assert_eq!(
        saved_en["language"]["locale"],
        json!("en"),
        "pressing English must write language.locale = \"en\" to settings.json: {saved_en}"
    );
    let back_en_lines = tour.shaped_lines();
    assert!(
        back_en_lines.iter().any(|line| line == TITLE),
        "returning to English must keep title {TITLE:?}: {back_en_lines:?}"
    );
    assert_exact_outputs(
        &back_en_lines,
        &EXPECTED_EN_OUTPUTS,
        &EXPECTED_VI_OUTPUTS,
        "formats back to en",
    );

    // 4. Repeat switching to confirm idempotent in-place redraws.
    click_and_redraw(&mut tour, BTN_VIETNAMESE, 2);
    assert_exact_outputs(
        &tour.shaped_lines(),
        &EXPECTED_VI_OUTPUTS,
        &EXPECTED_EN_OUTPUTS,
        "formats second Tiếng Việt",
    );
    click_and_redraw(&mut tour, BTN_ENGLISH, 2);
    assert_exact_outputs(
        &tour.shaped_lines(),
        &EXPECTED_EN_OUTPUTS,
        &EXPECTED_VI_OUTPUTS,
        "formats second English",
    );

    // 5. Prove buttons only write settings.json and never alter the system locale:
    //    with system locale set to `vi`, clicking English keeps `en` via settings.json,
    //    and resetting `language.locale` returns immediately to system `vi`.
    tour.cx
        .update(|cx| set_system_locale_for_tests(cx, Some("vi")));
    click_and_redraw(&mut tour, BTN_ENGLISH, 2);
    tour.cx.read(|cx| assert_eq!(locale(cx).as_str(), "en"));
    tour.app.write_settings(&mut tour.cx, base_settings());
    draw_frames(&mut tour, 2);
    tour.cx.read(|cx| assert_eq!(locale(cx).as_str(), "vi"));

    assert_no_host_side_effects(&tour, "formats");
    assert_system_env_unchanged(&env_before, "formats");
}

#[test]
fn formats_logging_emits_formatter_init_once_per_kind_and_style_and_leaks_nothing() {
    let _guard = LocaleTourGuard::acquire();

    // 1. Initial boot + first render builds each of the 13 (kind, style) formatters once.
    let mut tour = capture_logs(|trace| {
        let tour = open_tour(
            registered_extensions(),
            Some("formats"),
            base_settings(),
            1400.,
            1200.,
        );
        let init_groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| group.name == "locale-formats-tour-init" && group.level == Level::INFO)
            .collect();
        assert!(
            !init_groups.is_empty(),
            "formats case must open a `locale-formats-tour-init` INFO group: {:#?}",
            trace.groups()
        );
        assert_exact_formatter_inits(trace, "formats initial boot");
        assert!(
            filtered_warnings(trace).is_empty(),
            "formats boot must emit no WARN: {:?}",
            filtered_warnings(trace)
        );
        trace.assert_no_errors();
        assert_privacy_clean(trace, &[], "formats initial boot");
        tour
    });
    assert_eq!(
        tour.cx.read(formatter_build_count_for_tests),
        EXPECTED_FORMATTER_INITS.len(),
        "initial formats render must build exactly {} formatters",
        EXPECTED_FORMATTER_INITS.len()
    );

    // 2. Steady-state redraw in the same language hits the cache (0 new builds).
    capture_logs(|trace| {
        tour.redraw();
        assert!(
            formatter_init_counts(trace).is_empty(),
            "steady-state redraw must not rebuild formatters: {:?}",
            formatter_init_counts(trace)
        );
        let formatted_lines: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|line| line.target.starts_with("yard_i18n") && line.message == "formatted")
            .collect();
        assert!(
            formatted_lines.len() >= EXPECTED_EN_OUTPUTS.len(),
            "steady-state redraw must trace formatted calls at TRACE: {formatted_lines:#?}"
        );
        for line in &formatted_lines {
            assert_eq!(line.level, Level::TRACE);
            assert_eq!(
                line.fields.get("hit").map(|v| clean_field(v)),
                Some("true"),
                "steady-state redraw must hit formatter cache: {line:#?}"
            );
        }
        assert!(filtered_warnings(trace).is_empty());
        trace.assert_no_errors();
        assert_privacy_clean(trace, &[], "formats steady redraw");
    });
    assert_eq!(
        tour.cx.read(formatter_build_count_for_tests),
        EXPECTED_FORMATTER_INITS.len()
    );

    // 3. Switch en -> vi: exactly 1 locale-formatter-init per (kind, style).
    capture_logs(|trace| {
        click_and_redraw(&mut tour, BTN_VIETNAMESE, 2);
        assert_exact_formatter_inits(trace, "formats switch en -> vi");
        assert!(filtered_warnings(trace).is_empty());
        trace.assert_no_errors();
        assert_privacy_clean(trace, &[], "formats switch en -> vi");
    });
    assert_eq!(
        tour.cx.read(formatter_build_count_for_tests),
        EXPECTED_FORMATTER_INITS.len() * 2
    );

    // 4. Pressing Tiếng Việt again while already in vi builds 0 new formatters.
    capture_logs(|trace| {
        click_and_redraw(&mut tour, BTN_VIETNAMESE, 2);
        assert!(
            formatter_init_counts(trace).is_empty(),
            "pressing Tiếng Việt again when already in vi must not rebuild formatters: {:?}",
            formatter_init_counts(trace)
        );
        assert!(filtered_warnings(trace).is_empty());
        trace.assert_no_errors();
        assert_privacy_clean(trace, &[], "formats repeat vi click");
    });
    assert_eq!(
        tour.cx.read(formatter_build_count_for_tests),
        EXPECTED_FORMATTER_INITS.len() * 2
    );

    // 5. Switch vi -> en: exactly 1 locale-formatter-init per (kind, style).
    capture_logs(|trace| {
        click_and_redraw(&mut tour, BTN_ENGLISH, 2);
        assert_exact_formatter_inits(trace, "formats switch vi -> en");
        assert!(filtered_warnings(trace).is_empty());
        trace.assert_no_errors();
        assert_privacy_clean(trace, &[], "formats switch vi -> en");
    });
    assert_eq!(
        tour.cx.read(formatter_build_count_for_tests),
        EXPECTED_FORMATTER_INITS.len() * 3
    );

    // 6. Booting `formats` with a planted configured tag never leaks that tag into any log line.
    capture_logs(|trace| {
        let mut settings = base_settings();
        settings["language"] = json!({"locale": PLANTED_INITIAL_TAG});
        let mut planted = open_tour(
            registered_extensions(),
            Some("formats"),
            settings,
            1400.,
            1200.,
        );
        click_and_redraw(&mut planted, BTN_VIETNAMESE, 2);
        trace.assert_no_errors();
        assert_privacy_clean(
            trace,
            &[PLANTED_INITIAL_TAG, PLANTED_INITIAL_TOKEN],
            "formats with planted tag",
        );
    });
}

fn capture_settings_and_card(tour: &mut BootedTour) -> Vec<String> {
    let mut lines = tour.shaped_lines();
    tour.visual().dispatch_action(yard_shell::ClosePage);
    draw_frames(tour, 2);
    assert!(
        !tour
            .visual()
            .update(|window, cx| yard_shell::open_pages(window, cx))
            .contains(&"settings_editor.settings".to_owned())
    );
    lines.extend(tour.shaped_lines());
    open_settings_language_via_tour(tour);
    lines
}

#[test]
fn settings_case_shows_language_dropdown_order_and_updates_ui_and_file_by_mouse_and_keyboard() {
    let _guard = LocaleTourGuard::acquire();
    let env_before = snapshot_system_env();
    let base = base_settings();
    let mut tour = open_tour(
        registered_extensions_with_settings(),
        Some("settings"),
        base.clone(),
        1200.,
        900.,
    );
    tour.cx
        .update(|cx| set_system_locale_for_tests(cx, Some("en")));
    tour.redraw();

    // Card shows title "Locale formats" and live English formatted number.
    let card_lines = tour.shaped_lines();
    assert!(
        card_lines.iter().any(|line| line == TITLE),
        "settings card must display title {TITLE:?}: {card_lines:?}"
    );
    assert!(
        card_lines.iter().any(|line| line == "1,234,567"),
        "settings card must display live English formatted sample \"1,234,567\": {card_lines:?}"
    );

    // Open Settings → Language through the tour's Open Settings button.
    open_settings_language_via_tour(&mut tour);

    let collapsed_en = capture_settings_and_card(&mut tour);
    assert!(
        collapsed_en.iter().any(|line| line == "Follow system"),
        "collapsed trigger must show \"Follow system\" in English: {collapsed_en:?}"
    );

    // 1. Mouse: open dropdown and check exact rows and order.
    click_and_redraw(&mut tour, "field:language.locale", 3);
    assert_dropdown_rows(
        &mut tour.visual(),
        &[
            "MENU_ITEM-Follow system",
            "MENU_ITEM-English",
            "MENU_ITEM-Tiếng Việt",
        ],
    );

    // Choose Tiếng Việt with the mouse.
    click_and_redraw(&mut tour, "MENU_ITEM-Tiếng Việt", 3);
    tour.cx.read(|cx| assert_eq!(locale(cx).as_str(), "vi"));
    assert_eq!(read_settings_json(&tour)["language"]["locale"], json!("vi"));
    let vi_lines = capture_settings_and_card(&mut tour);
    assert!(
        vi_lines.iter().any(|line| line == "Cài đặt")
            && vi_lines.iter().any(|line| line == "Ngôn ngữ")
            && vi_lines.iter().any(|line| line == "Tiếng Việt")
            && vi_lines.iter().any(|line| line == "1.234.567"),
        "choosing Tiếng Việt by mouse must redraw settings UI and card in Vietnamese: {vi_lines:?}"
    );
    assert!(
        !vi_lines.iter().any(|line| line == "1,234,567"),
        "stale English formatted number must not remain after choosing vi: {vi_lines:?}"
    );

    // Reopen dropdown in Vietnamese: Follow system is localized first, endonyms stay in order.
    click_and_redraw(&mut tour, "field:language.locale", 3);
    assert!(
        tour.visual()
            .debug_bounds("MENU_ITEM-Follow system")
            .is_none(),
        "in vi, Follow system row must be localized"
    );
    assert_dropdown_rows(
        &mut tour.visual(),
        &[
            "MENU_ITEM-Theo ngôn ngữ hệ thống",
            "MENU_ITEM-English",
            "MENU_ITEM-Tiếng Việt",
        ],
    );

    // Choose English with the mouse.
    click_and_redraw(&mut tour, "MENU_ITEM-English", 3);
    tour.cx.read(|cx| assert_eq!(locale(cx).as_str(), "en"));
    assert_eq!(read_settings_json(&tour)["language"]["locale"], json!("en"));
    let en_lines = capture_settings_and_card(&mut tour);
    assert!(
        en_lines.iter().any(|line| line == "Settings")
            && en_lines.iter().any(|line| line == "Language")
            && en_lines.iter().any(|line| line == "English")
            && en_lines.iter().any(|line| line == "1,234,567"),
        "choosing English by mouse must redraw settings UI and card in English: {en_lines:?}"
    );
    assert!(
        !en_lines.iter().any(|line| line == "1.234.567"),
        "stale Vietnamese formatted number must not remain after choosing en: {en_lines:?}"
    );

    // Set system locale to vi, then choose Follow system with the mouse -> removes setting & follows vi.
    tour.cx
        .update(|cx| set_system_locale_for_tests(cx, Some("vi")));
    click_and_redraw(&mut tour, "field:language.locale", 3);
    click_and_redraw(&mut tour, "MENU_ITEM-Follow system", 3);
    tour.cx.read(|cx| assert_eq!(locale(cx).as_str(), "vi"));
    assert_eq!(
        read_settings_json(&tour),
        base,
        "choosing Follow system by mouse must remove language.locale from settings.json"
    );
    let raw_after_mouse_reset =
        fs::read_to_string(tour.app.paths().settings_file()).expect("read settings.json");
    assert!(
        !raw_after_mouse_reset.contains("\"locale\"")
            && !raw_after_mouse_reset.contains("\"language\""),
        "Follow system must remove language.locale from settings.json: {raw_after_mouse_reset}"
    );
    assert!(
        tour.visual()
            .debug_bounds("reset:language.locale")
            .is_none(),
        "Follow system clears modified state on language.locale"
    );
    let follow_vi_lines = capture_settings_and_card(&mut tour);
    assert!(
        follow_vi_lines.iter().any(|line| line == "Cài đặt")
            && follow_vi_lines
                .iter()
                .any(|line| line == "Theo ngôn ngữ hệ thống")
            && follow_vi_lines.iter().any(|line| line == "1.234.567"),
        "Follow system with system vi must redraw UI and card in Vietnamese: {follow_vi_lines:?}"
    );

    // 2. Keyboard flow: start with system locale `en`, choose Tiếng Việt -> English -> Follow system.
    tour.cx
        .update(|cx| set_system_locale_for_tests(cx, Some("en")));
    draw_frames(&mut tour, 2);
    tour.cx.read(|cx| assert_eq!(locale(cx).as_str(), "en"));

    // Keyboard: choose Tiếng Việt (row 2).
    focus_language_dropdown(&mut tour);
    {
        let mut visual = tour.visual();
        press_key(&mut visual, "enter");
    }
    draw_frames(&mut tour, 3);
    assert_dropdown_rows(
        &mut tour.visual(),
        &[
            "MENU_ITEM-Follow system",
            "MENU_ITEM-English",
            "MENU_ITEM-Tiếng Việt",
        ],
    );
    {
        let mut visual = tour.visual();
        visual.simulate_keystrokes("home down down enter");
    }
    draw_frames(&mut tour, 3);
    tour.cx.read(|cx| assert_eq!(locale(cx).as_str(), "vi"));
    assert_eq!(read_settings_json(&tour)["language"]["locale"], json!("vi"));
    let kb_vi_lines = capture_settings_and_card(&mut tour);
    assert!(
        kb_vi_lines.iter().any(|line| line == "Cài đặt")
            && kb_vi_lines.iter().any(|line| line == "1.234.567"),
        "choosing Tiếng Việt by keyboard must update UI and card: {kb_vi_lines:?}"
    );

    // Keyboard: choose English (row 1).
    focus_language_dropdown(&mut tour);
    {
        let mut visual = tour.visual();
        press_key(&mut visual, "space");
    }
    draw_frames(&mut tour, 3);
    {
        let mut visual = tour.visual();
        visual.simulate_keystrokes("home down enter");
    }
    draw_frames(&mut tour, 3);
    tour.cx.read(|cx| assert_eq!(locale(cx).as_str(), "en"));
    assert_eq!(read_settings_json(&tour)["language"]["locale"], json!("en"));
    let kb_en_lines = capture_settings_and_card(&mut tour);
    assert!(
        kb_en_lines.iter().any(|line| line == "Settings")
            && kb_en_lines.iter().any(|line| line == "1,234,567"),
        "choosing English by keyboard must update UI and card: {kb_en_lines:?}"
    );

    // Keyboard: choose Follow system (row 0) with system locale vi -> removes setting & follows vi.
    tour.cx
        .update(|cx| set_system_locale_for_tests(cx, Some("vi")));
    focus_language_dropdown(&mut tour);
    {
        let mut visual = tour.visual();
        press_key(&mut visual, "enter");
    }
    draw_frames(&mut tour, 3);
    {
        let mut visual = tour.visual();
        visual.simulate_keystrokes("home enter");
    }
    draw_frames(&mut tour, 3);
    tour.cx.read(|cx| assert_eq!(locale(cx).as_str(), "vi"));
    assert_eq!(
        read_settings_json(&tour),
        base,
        "choosing Follow system by keyboard must remove language.locale from settings.json"
    );
    let raw_after_kb_reset =
        fs::read_to_string(tour.app.paths().settings_file()).expect("read settings.json");
    assert!(
        !raw_after_kb_reset.contains("\"locale\"") && !raw_after_kb_reset.contains("\"language\""),
        "Follow system by keyboard must remove language.locale from settings.json: {raw_after_kb_reset}"
    );
    let kb_follow_lines = capture_settings_and_card(&mut tour);
    assert!(
        kb_follow_lines.iter().any(|line| line == "Cài đặt")
            && kb_follow_lines.iter().any(|line| line == "1.234.567"),
        "Follow system by keyboard must update UI and card in Vietnamese: {kb_follow_lines:?}"
    );

    assert_no_host_side_effects(&tour, "settings");
    assert_system_env_unchanged(&env_before, "settings");
}

#[test]
fn settings_case_logging_records_editor_changes_and_never_logs_tags_or_values() {
    let _guard = LocaleTourGuard::acquire();

    capture_logs(|trace| {
        let mut initial_settings = base_settings();
        initial_settings["language"] = json!({"locale": PLANTED_INITIAL_TAG});
        let mut tour = open_tour(
            registered_extensions_with_settings(),
            Some("settings"),
            initial_settings,
            1200.,
            900.,
        );
        tour.cx
            .update(|cx| set_system_locale_for_tests(cx, Some("en")));
        tour.redraw();

        let init_groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| group.name == "locale-formats-tour-init" && group.level == Level::INFO)
            .collect();
        assert!(
            !init_groups.is_empty(),
            "settings case must open a `locale-formats-tour-init` INFO group: {:#?}",
            trace.groups()
        );

        open_settings_language_via_tour(&mut tour);

        // Choose Tiếng Việt -> settings-editor-change wrapping settings-write.
        click_and_redraw(&mut tour, "field:language.locale", 3);
        click_and_redraw(&mut tour, "MENU_ITEM-Tiếng Việt", 3);
        capture_settings_and_card(&mut tour);

        // Choose English -> settings-editor-change wrapping settings-write.
        click_and_redraw(&mut tour, "field:language.locale", 3);
        click_and_redraw(&mut tour, "MENU_ITEM-English", 3);
        capture_settings_and_card(&mut tour);

        // Choose Follow system -> settings-editor-change wrapping settings-reset.
        click_and_redraw(&mut tour, "field:language.locale", 3);
        click_and_redraw(&mut tour, "MENU_ITEM-Follow system", 3);

        // Write a second planted configured tag to disk while open so reload + locale-apply run.
        let mut updated = base_settings();
        updated["language"] = json!({"locale": PLANTED_UPDATED_TAG});
        tour.app.write_settings(&mut tour.cx, updated);
        draw_frames(&mut tour, 2);

        trace.assert_no_errors();
        assert!(
            filtered_warnings(trace).is_empty(),
            "settings case must emit no WARN: {:?}",
            filtered_warnings(trace)
        );

        let groups = trace.groups();
        let by_id: BTreeMap<u64, TraceGroup> = groups
            .iter()
            .cloned()
            .map(|group| (group.id, group))
            .collect();

        let changes: Vec<&TraceGroup> = groups
            .iter()
            .filter(|group| {
                group.name == "settings-editor-change"
                    && group.level == Level::INFO
                    && group.fields.get("section").map(|v| clean_field(v)) == Some("language")
                    && group.fields.get("field").map(|v| clean_field(v)) == Some("locale")
            })
            .collect();
        assert!(
            changes.len() >= 3,
            "expected settings-editor-change{{section=\"language\", field=\"locale\"}} for Tiếng Việt, English, and Follow system; got {changes:#?}"
        );

        let write_group = groups
            .iter()
            .find(|group| {
                group.name == "settings-write"
                    && group.fields.get("section").map(|v| clean_field(v)) == Some("language")
                    && group.fields.get("field").map(|v| clean_field(v)) == Some("locale")
            })
            .unwrap_or_else(|| {
                panic!("expected settings-write{{section=\"language\", field=\"locale\"}} in {groups:#?}")
            });
        assert!(
            changes
                .iter()
                .any(|change| has_ancestor(&by_id, write_group.id, change.id)),
            "settings-editor-change must wrap settings-write"
        );

        let reset_group = groups
            .iter()
            .find(|group| {
                group.name == "settings-reset"
                    && group.fields.get("section").map(|v| clean_field(v)) == Some("language")
                    && group.fields.get("field").map(|v| clean_field(v)) == Some("locale")
            })
            .unwrap_or_else(|| {
                panic!("expected settings-reset{{section=\"language\", field=\"locale\"}} in {groups:#?}")
            });
        assert!(
            changes
                .iter()
                .any(|change| has_ancestor(&by_id, reset_group.id, change.id)),
            "settings-editor-change must wrap settings-reset"
        );

        // Switching en (fallback) -> vi -> en builds number formatter once per language transition.
        let formatter_inits = formatter_init_counts(trace);
        assert_eq!(
            formatter_inits.get(&("number".to_owned(), "decimal".to_owned())),
            Some(&3),
            "settings card number formatter must initialize once initially (en), once on vi, and once back on en: {formatter_inits:?}"
        );

        assert_privacy_clean(
            trace,
            &[
                PLANTED_INITIAL_TAG,
                PLANTED_INITIAL_TOKEN,
                PLANTED_UPDATED_TAG,
                PLANTED_UPDATED_TOKEN,
            ],
            "settings logging",
        );
    });
}

#[test]
fn locale_formats_tour_source_never_mutates_system_language_or_time_zone() {
    let _guard = LocaleTourGuard::acquire();
    let src_dir = repository_root().join("examples/locale_formats_tour/src");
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
        "Local::now",
        "SystemTime::now",
        "systemsetup",
        "localectl",
        "timedatectl",
        "tzutil",
    ];
    let mut violations = BTreeSet::new();
    for path in files {
        let raw = fs::read_to_string(&path).expect("read locale_formats_tour source");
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
        "examples/locale_formats_tour/src must never touch system language, host clock, or time zone:\n{}",
        violations.into_iter().collect::<Vec<_>>().join("\n")
    );
}
