#![cfg(feature = "dev")]

//! Integration and template tests for `examples/icon_set_tour` (`icon-set` #64 part C):
//! - unset `ICON_SET_TOUR` does nothing, draws nothing, emits no `icon-set-tour-*` group, logs no
//!   warning, and touches no file or setting;
//! - unknown `ICON_SET_TOUR` logs a `WARN` and draws nothing;
//! - `compare` draws one card titled `"Built-in icons"` on the tour card template
//!   (`docs/src/development/ui-design-rules.md`) with all six Zed/Lucide pairs listed in the tour
//!   README (`Plus`/`Calendar`, `Check`/`Search`, `Close`/`Folder`, `Info`/`Settings`,
//!   `Warning`/`Database`, `Person`/`Bell`), each drawn at 12, 16, and 48 px (`IconSize::XSmall`,
//!   `Medium`, `XLarge`) and in `Default`, `Muted`, `Accent`, and `Warning` colors, verified by
//!   id, size, and color via the `yard_ui::icon::paint` trace and `icon_draws_for_test` in both
//!   One Dark and One Light themes;
//! - `gallery` draws one card titled `"Built-in icons"` on the tour card template with a search
//!   field (`yard_ui::TextField`), size and color choices (`yard_ui::Dropdown`), a virtualized
//!   grid (`yard_ui::VirtualList`) that builds only visible rows (bounded icon draws per frame,
//!   changing as the grid scrolls), a status line `"<n> of 2,159"` that updates for `arrow`
//!   (`122 of 2,159`), `clock` (`37 of 2,159`), and `zzz` (`0 of 2,159` plus a no-match message),
//!   and shows the selected icon's id (`yard.clock_4`) and `IconName` (`Clock4`) after a click;
//! - icon cells use `yard_ui::IconButton` with accessible labels (`aria_label`) and tooltips
//!   (`Tooltip::text(...)`), verified via live hover tooltip spans/text and source inspection;
//! - `icon-set-tour-filter` logs the match count and never logs the search text (verified with
//!   distinctive canary queries as well as `arrow` and `clock`);
//! - neither case writes any file or changes any setting.
//!
//! Assumed seams for `examples/icon_set_tour`:
//! - Added to workspace `Cargo.toml` members, added as optional dependency `icon_set_tour` in
//!   `app/yard/Cargo.toml` (enabled by feature `dev`), and registered once in
//!   `app/yard/src/dev/review.rs` as `("icon_set_tour", icon_set_tour::init)`.
//! - Card prefix: `icon-set-tour` (`icon-set-tour-card`, `icon-set-tour-title`,
//!   `icon-set-tour-group-<n>`, `icon-set-tour-group-<n>-heading`,
//!   `icon-set-tour-group-<n>-status`), title `"Built-in icons"`.
//! - `compare` draws display-only `yard_ui::Icon`s for all six Zed/Lucide pairs across the three
//!   sizes (`XSmall`/12 px, `Medium`/16 px, `XLarge`/48 px) and four colors (`Default`, `Muted`,
//!   `Accent`, `Warning`), with each Zed icon paired with its Lucide counterpart at the same
//!   `(size, color)` combinations.
//! - `gallery` controls (debug selectors):
//!   - `icon-set-tour-search`: container around the search `yard_ui::TextField` (`text-field-box`);
//!   - `icon-set-tour-size`: `yard_ui::Dropdown::new("icon-set-tour-size", ...)` with options
//!     covering 12 px (`XSmall`), 16 px (`Medium`), and 48 px (`XLarge`);
//!   - `icon-set-tour-color`: `yard_ui::Dropdown::new("icon-set-tour-color", ...)` with options
//!     covering `Default`, `Muted`, `Accent`, and `Warning`; sits beside `icon-set-tour-size`
//!     with an 8 px gap (e.g. in an `ActionRow`) in the same group;
//!   - `icon-set-tour-grid`: container around the bounded-height `yard_ui::VirtualList` grid whose
//!     rows render `yard_ui::IconButton` cells (which automatically expose `ICON-<IconName>` debug
//!     selectors), each with `.aria_label(...)` and `.tooltip(Tooltip::text(...))` naming the icon;
//!   - Status line (`yard_ui::StatusLine` at `icon-set-tour-group-<n>-status`) displays
//!     `"<n> of 2,159"` (comma-formatted for 2,159) and updates on every search change; zero
//!     matches also display a no-match message; clicking an icon cell shows its id (`yard.<snake>`)
//!     and `IconName` (`Debug` variant name).
//! - Logging:
//!   - `icon-set-tour-init` `INFO` span when a valid case initializes;
//!   - `icon-set-tour-filter` `INFO` span with a `DEBUG` line reporting the numeric match count
//!     (and never logging the search query text in any span, line, field, or diagnostic record);
//!   - unknown `ICON_SET_TOUR` value logs a `WARN` naming the env var or value and draws nothing.

mod tour_cards_support;

use gpui::{Hsla, Modifiers, Pixels, Point, ScrollDelta, ScrollEvent, TouchPhase, point, px};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::Duration,
};
use tour_cards_support::{
    BootedTour, TourSpec, approx, contains_rect, lock_tests, verify_tour_card_template_with_env,
    window_bars_support::{bounds, click},
};
use tracing::Level;
use yard_test::{Trace, TraceGroup, capture_logs, press_key};
use yard_ui::{
    IconDraw, IconId, IconName, IconSize, Menu, TextColor, clear_icon_draws_for_test,
    icon_draws_for_test,
};

const ENV: &str = "ICON_SET_TOUR";
const EXT_NAME: &str = "icon_set_tour";
const PREFIX: &str = "icon-set-tour";
const TITLE: &str = "Built-in icons";

const GALLERY_SEARCH: &str = "icon-set-tour-search";
const GALLERY_SIZE: &str = "icon-set-tour-size";
const GALLERY_COLOR: &str = "icon-set-tour-color";
const GALLERY_GRID: &str = "icon-set-tour-grid";

const TOOLTIP_DELAY: Duration = Duration::from_millis(600);

/// Maximum total icon draws allowed per frame in the virtualized gallery grid.
/// `IconName::ALL` has 2,159 icons; a bounded viewport plus `VirtualList` overdraw
/// builds only visible rows (~10-25 rows), staying well under 25% of the catalog.
const MAX_VIRTUALIZED_ICON_DRAWS_PER_FRAME: usize = 450;

const COMPARE_PAIRS: [(IconName, IconName); 6] = [
    (IconName::Plus, IconName::Calendar),
    (IconName::Check, IconName::Search),
    (IconName::Close, IconName::Folder),
    (IconName::Info, IconName::Settings),
    (IconName::Warning, IconName::Database),
    (IconName::Person, IconName::Bell),
];

const COMPARE_SIZES: [(IconSize, &str, f32); 3] = [
    (IconSize::XSmall, "XSmall", 12.),
    (IconSize::Medium, "Medium", 16.),
    (IconSize::XLarge, "XLarge", 48.),
];

const COMPARE_COLORS: [(TextColor, &str); 4] = [
    (TextColor::Default, "Default"),
    (TextColor::Muted, "Muted"),
    (TextColor::Accent, "Accent"),
    (TextColor::Warning, "Warning"),
];

const MENU_ROWS: [&str; 16] = [
    "menu-row-0",
    "menu-row-1",
    "menu-row-2",
    "menu-row-3",
    "menu-row-4",
    "menu-row-5",
    "menu-row-6",
    "menu-row-7",
    "menu-row-8",
    "menu-row-9",
    "menu-row-10",
    "menu-row-11",
    "menu-row-12",
    "menu-row-13",
    "menu-row-14",
    "menu-row-15",
];

const FORBIDDEN_FILTER_FIELDS: [&str; 7] = [
    "query", "search", "text", "needle", "input", "filter", "term",
];

#[cfg(target_os = "macos")]
const SELECT_ALL_KEY: &str = "cmd-a";
#[cfg(not(target_os = "macos"))]
const SELECT_ALL_KEY: &str = "ctrl-a";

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
            "register examples/icon_set_tour as \"icon_set_tour\" exactly once in app/yard/src/dev/review.rs"
        );
        registered
    })
}

fn compare_spec() -> TourSpec {
    TourSpec::simple(EXT_NAME, PREFIX, ENV, "compare", registered_extensions())
        .with_expected_titles(&[TITLE])
        .without_buttons()
        .without_status()
}

fn gallery_spec() -> TourSpec {
    TourSpec::simple(EXT_NAME, PREFIX, ENV, "gallery", registered_extensions())
        .with_expected_titles(&[TITLE])
        .with_control_selectors(&[GALLERY_SIZE, GALLERY_COLOR])
        .with_extra_children(&[GALLERY_SEARCH, GALLERY_GRID])
}

fn open(case: Option<&str>, width: f32, height: f32) -> BootedTour {
    let mut tour = BootedTour::open_with_env(gallery_spec(), case, 16., width, height);
    tour.redraw();
    tour
}

fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("workspace root")
        .to_path_buf()
}

fn expected_matches(query: &str) -> usize {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return IconName::ALL.len();
    }
    IconName::ALL
        .iter()
        .copied()
        .filter(|&name| {
            let id = IconId::from(name);
            id.as_str().to_ascii_lowercase().contains(&q)
                || format!("{name:?}").to_ascii_lowercase().contains(&q)
        })
        .count()
}

fn format_with_commas(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, ch) in digits.chars().rev().enumerate() {
        if index > 0 && index % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

fn status_count_text(matches: usize) -> String {
    format!(
        "{} of {}",
        format_with_commas(matches),
        format_with_commas(IconName::ALL.len())
    )
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct TracedIconPaint {
    id: String,
    size: String,
    color: String,
}

fn capture_frame_icons(tour: &mut BootedTour) -> (Vec<TracedIconPaint>, Vec<IconDraw>) {
    let traced = capture_logs(|trace| {
        tour.cx.update(clear_icon_draws_for_test);
        tour.redraw();
        let mut events = Vec::new();
        for line in trace.lines() {
            if line.target.starts_with("yard_ui::icon") && line.message == "rendering icon" {
                assert_eq!(
                    line.level,
                    Level::TRACE,
                    "icon paint must log at TRACE: {line:?}"
                );
                assert_eq!(
                    line.group, None,
                    "icon paint trace must not join a lifecycle group: {line:?}"
                );
                let id = line
                    .fields
                    .get("id")
                    .map(|v| v.trim_matches('"').to_owned())
                    .unwrap_or_else(|| panic!("icon paint trace missing id: {line:?}"));
                let size = line
                    .fields
                    .get("size")
                    .map(|v| v.trim_matches('"').to_owned())
                    .unwrap_or_else(|| panic!("icon paint trace missing size: {line:?}"));
                let color = line
                    .fields
                    .get("color")
                    .map(|v| v.trim_matches('"').to_owned())
                    .unwrap_or_else(|| panic!("icon paint trace missing color: {line:?}"));
                events.push(TracedIconPaint { id, size, color });
            }
        }
        events
    });
    let draws = tour.cx.read(icon_draws_for_test);
    assert_eq!(
        traced.len(),
        draws.len(),
        "every painted icon must emit one rendering icon TRACE line (trace={}, draws={})",
        traced.len(),
        draws.len()
    );
    (traced, draws)
}

fn subtract_multiset<T: Ord + Clone>(items: &[T], baseline: &[T]) -> Vec<T> {
    let mut counts: BTreeMap<&T, usize> = BTreeMap::new();
    for item in baseline {
        *counts.entry(item).or_default() += 1;
    }
    let mut out = Vec::new();
    for item in items {
        if let Some(remaining) = counts.get_mut(item)
            && *remaining > 0
        {
            *remaining -= 1;
            continue;
        }
        out.push(item.clone());
    }
    out
}

fn parse_traced_size(raw: &str) -> Option<&'static str> {
    if raw == "XSmall" || raw == "12px" || raw == "12.0px" {
        Some("XSmall")
    } else if raw == "Medium" || raw == "16px" || raw == "16.0px" {
        Some("Medium")
    } else if raw == "XLarge" || raw == "48px" || raw == "48.0px" {
        Some("XLarge")
    } else {
        None
    }
}

fn canonical_draw_size(size: Pixels) -> Option<&'static str> {
    COMPARE_SIZES
        .iter()
        .find(|(_, _, expected_px)| approx(size, px(*expected_px)))
        .map(|(_, label, _)| *label)
}

fn canonical_draw_color(
    color: Hsla,
    palette: &[(TextColor, &'static str, Hsla)],
) -> Option<&'static str> {
    palette
        .iter()
        .find(|(_, _, expected)| *expected == color)
        .map(|(_, label, _)| *label)
}

fn wheel(tour: &mut BootedTour, position: Point<Pixels>, dx: f32, dy: f32) {
    let mut visual = tour.visual();
    visual.simulate_event(ScrollEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
        touch_phase: TouchPhase::Moved,
        ..Default::default()
    });
    drop(visual);
    tour.cx.run_until_parked();
    tour.redraw();
}

fn focus_search_field(tour: &mut BootedTour) {
    let mut visual = tour.visual();
    visual.update(|window, _| window.activate_window());
    let field_rect = bounds(&mut visual, GALLERY_SEARCH);
    let target = visual
        .debug_bounds("text-field-box")
        .filter(|box_rect| contains_rect(field_rect, *box_rect))
        .unwrap_or(field_rect);
    visual.simulate_click(target.center(), Modifiers::default());
    drop(visual);
    tour.cx.run_until_parked();
    tour.redraw();
    let is_text_input = tour.visual().update(|window, _| {
        window
            .context_stack()
            .iter()
            .any(|ctx| ctx.primary().is_some_and(|entry| entry.key == "TextInput"))
    });
    assert!(
        is_text_input,
        "clicking {GALLERY_SEARCH} must focus a TextInput control"
    );
}

fn replace_search_query(tour: &mut BootedTour, query: &str) {
    focus_search_field(tour);
    {
        let mut visual = tour.visual();
        press_key(&mut visual, SELECT_ALL_KEY);
        if query.is_empty() {
            press_key(&mut visual, "backspace");
        } else {
            visual.simulate_input(query);
        }
    }
    tour.cx.run_until_parked();
    tour.redraw();
}

fn select_dropdown_option(
    tour: &mut BootedTour,
    dropdown_selector: &'static str,
    matcher: impl Fn(&str) -> bool,
    description: &str,
) -> String {
    let mut visual = tour.visual();
    visual.update(|window, _| window.activate_window());
    click(&mut visual, dropdown_selector);
    let (_, _, rows) = visual.update(|window, cx| {
        Menu::a11y_nodes(window, cx)
            .unwrap_or_else(|| panic!("clicking {dropdown_selector} must open its dropdown menu"))
    });
    let labels: Vec<String> = rows
        .iter()
        .map(|(_, node)| node.label().unwrap_or_default().to_owned())
        .collect();
    let index = labels
        .iter()
        .position(|label| matcher(label))
        .unwrap_or_else(|| {
            panic!("dropdown {dropdown_selector} missing {description} option; options={labels:?}")
        });
    assert!(
        index < MENU_ROWS.len(),
        "dropdown {dropdown_selector} option index {index} exceeds test helper limit"
    );
    click(&mut visual, MENU_ROWS[index]);
    drop(visual);
    tour.cx.run_until_parked();
    tour.redraw();
    labels[index].clone()
}

fn grid_icon_draws(draws: &[IconDraw]) -> Vec<&IconDraw> {
    draws
        .iter()
        .filter(|draw| !matches!(draw.id.as_str(), "yard.chevron_down" | "yard.close"))
        .collect()
}

fn hover_and_capture_tooltip(
    tour: &mut BootedTour,
    selector: &'static str,
    away: Point<Pixels>,
) -> (Vec<TraceGroup>, Vec<String>) {
    {
        let mut visual = tour.visual();
        visual.simulate_mouse_move(away, None, Modifiers::default());
    }
    tour.cx.run_until_parked();
    tour.redraw();

    let center = bounds(&mut tour.visual(), selector).center();
    let groups = capture_logs(|trace| {
        {
            let mut visual = tour.visual();
            visual.simulate_mouse_move(center, None, Modifiers::default());
        }
        tour.cx.executor().advance_clock(TOOLTIP_DELAY);
        tour.cx.run_until_parked();
        tour.redraw();
        trace
            .groups()
            .into_iter()
            .filter(|group| group.name == "tooltip-show")
            .collect::<Vec<_>>()
    });
    let shaped = tour.shaped_lines();

    {
        let mut visual = tour.visual();
        visual.simulate_mouse_move(away, None, Modifiers::default());
    }
    tour.cx.run_until_parked();
    tour.redraw();

    (groups, shaped)
}

fn settings_file_contents(tour: &BootedTour) -> Option<Vec<u8>> {
    let path = tour.app.paths().settings_file();
    fs::read(path).ok()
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

fn home_root(tour: &BootedTour) -> PathBuf {
    tour.app
        .paths()
        .config_dir()
        .parent()
        .expect("YARD_HOME parent")
        .to_path_buf()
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
        "{context}: icon_set_tour must write no files, found {extra:?}"
    );
}

fn is_icon_set_tour_warning(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("icon_set_tour") || lower.contains("icon-set-tour")
}

fn assert_no_init_warnings(trace: &Trace, case: &str) {
    // GPUI installs its fake client when creating the headless context.
    let mut warnings = trace.warnings();
    if let Some(index) = warnings
        .iter()
        .position(|warning| warning == "Using fake HTTP client with 404 response")
    {
        warnings.remove(index);
    }
    assert!(
        warnings.is_empty(),
        "{case} init must emit no WARN: {warnings:?}"
    );
}

fn assert_filter_trace_clean_and_counted(
    trace: &Trace,
    expected_count: usize,
    forbidden_needles: &[&str],
    context: &str,
) {
    let errors = trace.errors();
    assert!(
        errors.is_empty(),
        "{context}: unexpected ERROR logs: {errors:#?}"
    );
    let warnings = trace.warnings();
    assert!(
        warnings.is_empty(),
        "{context}: unexpected WARN logs: {warnings:#?}"
    );

    let filter_groups: Vec<TraceGroup> = trace
        .groups()
        .into_iter()
        .filter(|group| group.name == "icon-set-tour-filter")
        .collect();
    assert!(
        !filter_groups.is_empty(),
        "{context}: filtering must open an `icon-set-tour-filter` INFO group; groups={:#?}",
        trace.groups()
    );

    let expected_str = expected_count.to_string();
    let last_group = filter_groups.last().unwrap();
    assert_eq!(
        last_group.level,
        Level::INFO,
        "{context}: icon-set-tour-filter must be an INFO span: {last_group:#?}"
    );
    let last_lines = trace.lines_in(last_group);
    let has_debug = last_lines.iter().any(|line| line.level == Level::DEBUG);
    assert!(
        has_debug,
        "{context}: icon-set-tour-filter must log a DEBUG step inside its group: {last_lines:#?}"
    );

    let has_expected_count = last_group
        .fields
        .values()
        .any(|val| val.trim_matches('"') == expected_str)
        || last_lines.iter().any(|line| {
            line.level == Level::DEBUG
                && (line
                    .fields
                    .values()
                    .any(|val| val.trim_matches('"') == expected_str)
                    || line
                        .message
                        .split(|ch: char| !ch.is_ascii_digit())
                        .any(|token| token == expected_str))
        });
    assert!(
        has_expected_count,
        "{context}: icon-set-tour-filter must log match count {expected_count}; group={last_group:#?}, lines={last_lines:#?}"
    );

    for group in &filter_groups {
        for key in group.fields.keys() {
            assert!(
                !FORBIDDEN_FILTER_FIELDS.contains(&key.to_ascii_lowercase().as_str()),
                "{context}: icon-set-tour-filter must not carry query field {key:?}: {group:#?}"
            );
        }
        for line in trace.lines_in(group) {
            for key in line.fields.keys() {
                assert!(
                    !FORBIDDEN_FILTER_FIELDS.contains(&key.to_ascii_lowercase().as_str()),
                    "{context}: icon-set-tour-filter line must not carry query field {key:?}: {line:#?}"
                );
            }
        }
    }

    let mut global_dump = String::new();
    for group in trace.groups() {
        let _ = write!(global_dump, "group({} {:?}) ", group.name, group.fields);
    }
    for line in trace.lines() {
        let _ = write!(
            global_dump,
            "line({} {:?} {:?}) ",
            line.target, line.message, line.fields
        );
    }
    for record in trace.records() {
        let _ = write!(global_dump, "record({:?}) ", record.message);
    }
    let global_lower = global_dump.to_ascii_lowercase();
    for needle in forbidden_needles {
        assert!(
            !global_lower.contains(&needle.to_ascii_lowercase()),
            "{context}: search text {needle:?} leaked into logs:\n{global_dump}"
        );
    }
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

/// Extracts the chained expression starting at `start` (just after `IconButton::new`)
/// up to the statement boundary (`;`, `,`, or closing delimiter at depth 0).
fn extract_chained_expr(source: &str, start: usize) -> &str {
    let bytes = source.as_bytes();
    let mut depth_paren = 0usize;
    let mut depth_brace = 0usize;
    let mut depth_bracket = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    let mut i = start;
    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'(' => depth_paren += 1,
            b')' => {
                if depth_paren == 0 {
                    break;
                }
                depth_paren -= 1;
            }
            b'{' => depth_brace += 1,
            b'}' => {
                if depth_brace == 0 {
                    break;
                }
                depth_brace -= 1;
            }
            b'[' => depth_bracket += 1,
            b']' => {
                if depth_bracket == 0 {
                    break;
                }
                depth_bracket -= 1;
            }
            b';' | b',' if depth_paren == 0 && depth_brace == 0 && depth_bracket == 0 => {
                break;
            }
            _ => {}
        }
        i += 1;
    }
    &source[start..i]
}

fn has_non_empty_aria_label(fragment: &str) -> bool {
    let Some(pos) = fragment.find(".aria_label(") else {
        return false;
    };
    let rest = fragment[pos + ".aria_label(".len()..].trim_start();
    !rest.starts_with("\"\"") && !rest.starts_with(')')
}

#[test]
fn unset_icon_set_tour_does_nothing_and_logs_no_warning_or_tour_groups() {
    let _lock = lock_tests();
    let mut empty_shell = BootedTour::open_custom(&[], None, &[], 16., 1400., 900.);
    let baseline_text = empty_shell.shaped_lines();

    capture_logs(|trace| {
        let mut tour = open(None, 1400., 900.);
        let settings_before = settings_file_contents(&tour);
        let mut visual = tour.visual();
        let spec = gallery_spec();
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
        drop(visual);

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

        let tour_groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| group.name.starts_with("icon-set-tour"))
            .collect();
        assert!(
            tour_groups.is_empty(),
            "unset {ENV} must open no icon-set-tour-* groups: {tour_groups:#?}"
        );
        let tour_lines: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|line| line.target.starts_with(EXT_NAME))
            .collect();
        assert!(
            tour_lines.is_empty(),
            "unset {ENV} must emit no icon_set_tour trace lines: {tour_lines:#?}"
        );
        let tour_warnings: Vec<_> = trace
            .warnings()
            .into_iter()
            .filter(|msg| is_icon_set_tour_warning(msg))
            .collect();
        assert!(
            tour_warnings.is_empty(),
            "unset {ENV} must log no warning: {tour_warnings:#?}"
        );
        trace.assert_no_errors();
    });
}

#[test]
fn unknown_icon_set_tour_case_warns_and_draws_nothing() {
    let _lock = lock_tests();
    let baseline_text = open(None, 1400., 900.).shaped_lines();

    capture_logs(|trace| {
        let mut unknown = open(Some("unknown-icon-set-case"), 1400., 900.);
        let settings_before = settings_file_contents(&unknown);
        let spec = gallery_spec();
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
            "icon_set_tour",
            true,
        );
        assert_eq!(
            settings_file_contents(&unknown),
            settings_before,
            "unknown {ENV} case must not change settings"
        );
        assert_no_host_side_effects(&unknown, "unknown");

        let warnings = trace.warnings();
        assert!(
            warnings.iter().any(|message| {
                message.contains(ENV) || message.contains("unknown-icon-set-case")
            }),
            "expected a WARN naming {ENV} or the unknown case value: {warnings:?}"
        );
        trace.assert_no_errors();
    });
}

#[test]
fn icon_set_tour_follows_the_shared_card_template_in_both_cases() {
    let _lock = lock_tests();
    verify_tour_card_template_with_env(compare_spec(), "compare");
    verify_tour_card_template_with_env(gallery_spec(), "gallery");
}

#[test]
fn compare_case_draws_all_readme_pairs_sizes_and_colors_via_icon_paint_trace_in_dark_and_light_themes()
 {
    let _lock = lock_tests();

    let mut empty_shell = BootedTour::open_custom(&[], None, &[], 16., 1400., 2400.);
    let (baseline_trace, _) = capture_frame_icons(&mut empty_shell);

    let mut tour = capture_logs(|trace| {
        let tour = BootedTour::open_with_env(compare_spec(), Some("compare"), 16., 1400., 2400.);
        let init_groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| group.name == "icon-set-tour-init" && group.level == Level::INFO)
            .collect();
        assert!(
            !init_groups.is_empty(),
            "compare case must open an `icon-set-tour-init` INFO group: {:#?}",
            trace.groups()
        );
        assert_no_init_warnings(trace, "compare");
        trace.assert_no_errors();
        tour
    });

    let settings_before = settings_file_contents(&tour);
    let shaped = tour.shaped_lines();
    assert!(
        shaped.iter().any(|line| line == TITLE),
        "compare card must display title {TITLE:?}: {shaped:?}"
    );
    assert_eq!(
        settings_file_contents(&tour),
        settings_before,
        "compare case must not modify settings"
    );
    assert_no_host_side_effects(&tour, "compare-dark");

    type ColorPalette = Vec<(TextColor, &'static str, Hsla)>;
    let mut mode_palettes: Vec<(&str, ColorPalette)> = Vec::new();

    for mode in ["dark", "light"] {
        if mode == "light" {
            tour.app.write_settings(
                &mut tour.cx,
                json!({
                    "theme": {
                        "ui_font_size": 16.,
                        "ui_density": "default",
                        "mode": "light"
                    },
                    "accessibility": {
                        "scale_text": false
                    }
                }),
            );
            tour.redraw();
        }

        let palette: Vec<(TextColor, &str, Hsla)> = tour.cx.read(|cx| {
            COMPARE_COLORS
                .into_iter()
                .map(|(color, name)| (color, name, color.hsla(cx)))
                .collect()
        });
        mode_palettes.push((mode, palette.clone()));

        let (traced, draws) = capture_frame_icons(&mut tour);
        let compare_traced = subtract_multiset(&traced, &baseline_trace);

        let mut trace_sizes_by_id: BTreeMap<String, BTreeSet<&'static str>> = BTreeMap::new();
        let mut trace_colors_by_id: BTreeMap<String, BTreeSet<&'static str>> = BTreeMap::new();
        let mut trace_pairs_by_id: BTreeMap<String, BTreeSet<(&'static str, &'static str)>> =
            BTreeMap::new();

        for event in &compare_traced {
            let size = parse_traced_size(&event.size);
            let color = COMPARE_COLORS
                .iter()
                .find(|(_, name)| *name == event.color.as_str())
                .map(|(_, name)| *name);
            if let Some(size) = size {
                trace_sizes_by_id
                    .entry(event.id.clone())
                    .or_default()
                    .insert(size);
            }
            if let Some(color) = color {
                trace_colors_by_id
                    .entry(event.id.clone())
                    .or_default()
                    .insert(color);
            }
            if let (Some(size), Some(color)) = (size, color) {
                trace_pairs_by_id
                    .entry(event.id.clone())
                    .or_default()
                    .insert((size, color));
            }
        }

        let mut draw_sizes_by_id: BTreeMap<String, BTreeSet<&'static str>> = BTreeMap::new();
        let mut draw_colors_by_id: BTreeMap<String, BTreeSet<&'static str>> = BTreeMap::new();
        for draw in &draws {
            if let Some(size) = canonical_draw_size(draw.size) {
                draw_sizes_by_id
                    .entry(draw.id.as_str().to_owned())
                    .or_default()
                    .insert(size);
            }
            if let Some(color) = canonical_draw_color(draw.color, &palette) {
                draw_colors_by_id
                    .entry(draw.id.as_str().to_owned())
                    .or_default()
                    .insert(color);
            }
        }

        let expected_sizes: BTreeSet<&'static str> =
            COMPARE_SIZES.iter().map(|(_, name, _)| *name).collect();
        let expected_colors: BTreeSet<&'static str> =
            COMPARE_COLORS.iter().map(|(_, name)| *name).collect();

        for (zed, lucide) in COMPARE_PAIRS {
            let zed_id = IconId::from(zed).as_str().to_owned();
            let lucide_id = IconId::from(lucide).as_str().to_owned();

            for id in [&zed_id, &lucide_id] {
                let got_trace_sizes = trace_sizes_by_id.get(id).cloned().unwrap_or_default();
                assert!(
                    expected_sizes.is_subset(&got_trace_sizes),
                    "{mode}: icon paint trace for {id} must include all sizes {expected_sizes:?}; got {got_trace_sizes:?} (all traced={compare_traced:?})"
                );
                let got_trace_colors = trace_colors_by_id.get(id).cloned().unwrap_or_default();
                assert!(
                    expected_colors.is_subset(&got_trace_colors),
                    "{mode}: icon paint trace for {id} must include all colors {expected_colors:?}; got {got_trace_colors:?} (all traced={compare_traced:?})"
                );

                let got_draw_sizes = draw_sizes_by_id.get(id).cloned().unwrap_or_default();
                assert!(
                    expected_sizes.is_subset(&got_draw_sizes),
                    "{mode}: icon_draws_for_test for {id} must paint 12, 16, and 48 px; got {got_draw_sizes:?}"
                );
                let got_draw_colors = draw_colors_by_id.get(id).cloned().unwrap_or_default();
                assert!(
                    expected_colors.is_subset(&got_draw_colors),
                    "{mode}: icon_draws_for_test for {id} must paint theme Default, Muted, Accent, and Warning colors; got {got_draw_colors:?}"
                );
            }

            let zed_combos = trace_pairs_by_id.get(&zed_id).cloned().unwrap_or_default();
            let lucide_combos = trace_pairs_by_id
                .get(&lucide_id)
                .cloned()
                .unwrap_or_default();
            assert_eq!(
                zed_combos, lucide_combos,
                "{mode}: paired icons {zed_id} and {lucide_id} must be drawn at the exact same (size, color) combinations"
            );
        }
    }

    assert_ne!(
        mode_palettes[0].1, mode_palettes[1].1,
        "One Dark and One Light must resolve distinct theme icon colors"
    );
}

#[test]
fn gallery_case_virtualizes_grid_filters_by_query_updates_size_and_color_and_selects_clicked_icon()
{
    let _lock = lock_tests();
    assert_eq!(
        IconName::ALL.len(),
        2_159,
        "icon-set catalog must contain 2,159 built-in icons"
    );
    assert_eq!(expected_matches("arrow"), 122);
    assert_eq!(expected_matches("clock"), 37);
    assert_eq!(expected_matches("zzz"), 0);

    let mut tour = open(Some("gallery"), 1400., 900.);
    let settings_before = settings_file_contents(&tour);
    let spec = gallery_spec();

    // 1. Controls and initial status line ("2,159 of 2,159").
    let (card_rect, grid_rect) = {
        let mut visual = tour.visual();
        let card = bounds(&mut visual, spec.card_selector());
        let search = bounds(&mut visual, GALLERY_SEARCH);
        let size_dd = bounds(&mut visual, GALLERY_SIZE);
        let color_dd = bounds(&mut visual, GALLERY_COLOR);
        let grid = bounds(&mut visual, GALLERY_GRID);
        for (name, rect) in [
            (GALLERY_SEARCH, search),
            (GALLERY_SIZE, size_dd),
            (GALLERY_COLOR, color_dd),
            (GALLERY_GRID, grid),
        ] {
            assert!(
                contains_rect(card, rect),
                "{name} ({rect:?}) must sit inside card ({card:?})"
            );
        }
        (card, grid)
    };
    let _ = card_rect;

    let initial_lines = tour.shaped_lines();
    assert!(
        initial_lines.iter().any(|line| line == TITLE),
        "gallery card must display title {TITLE:?}: {initial_lines:?}"
    );
    let full_status = status_count_text(IconName::ALL.len());
    assert!(
        initial_lines.iter().any(|line| line.contains(&full_status)),
        "initial gallery status line must report {full_status:?}: {initial_lines:?}"
    );

    // 2. Virtualized grid: only visible rows (+ overdraw) build icons, and scrolling swaps rows.
    let (_, initial_draws) = capture_frame_icons(&mut tour);
    let initial_grid_draws = grid_icon_draws(&initial_draws);
    assert!(
        initial_grid_draws.len() >= 10,
        "gallery grid must draw visible icon cells; got {}",
        initial_grid_draws.len()
    );
    assert!(
        initial_grid_draws.len() <= MAX_VIRTUALIZED_ICON_DRAWS_PER_FRAME,
        "gallery grid drew {} icons in one frame (limit {MAX_VIRTUALIZED_ICON_DRAWS_PER_FRAME} for {} total icons); grid must be virtualized so only visible rows build icons",
        initial_grid_draws.len(),
        IconName::ALL.len()
    );
    let initial_ids: BTreeSet<String> = initial_grid_draws
        .iter()
        .map(|draw| draw.id.as_str().to_owned())
        .collect();

    for _ in 0..8 {
        wheel(&mut tour, grid_rect.center(), 0., -240.);
    }
    let (_, scrolled_draws) = capture_frame_icons(&mut tour);
    let scrolled_grid_draws = grid_icon_draws(&scrolled_draws);
    assert!(
        scrolled_grid_draws.len() >= 10
            && scrolled_grid_draws.len() <= MAX_VIRTUALIZED_ICON_DRAWS_PER_FRAME,
        "scrolled gallery grid must stay bounded (got {})",
        scrolled_grid_draws.len()
    );
    let scrolled_ids: BTreeSet<String> = scrolled_grid_draws
        .iter()
        .map(|draw| draw.id.as_str().to_owned())
        .collect();
    assert_ne!(
        scrolled_ids, initial_ids,
        "scrolling the virtualized grid must build a different slice of icons"
    );

    // 3. Filter for `arrow`: status line updates to "122 of 2,159" and grid icons match.
    replace_search_query(&mut tour, "arrow");
    let arrow_lines = tour.shaped_lines();
    let arrow_status = status_count_text(122);
    assert!(
        arrow_lines.iter().any(|line| line.contains(&arrow_status)),
        "filtering by `arrow` must show {arrow_status:?}: {arrow_lines:?}"
    );
    let (_, arrow_draws) = capture_frame_icons(&mut tour);
    let arrow_grid = grid_icon_draws(&arrow_draws);
    assert!(
        !arrow_grid.is_empty() && arrow_grid.len() <= MAX_VIRTUALIZED_ICON_DRAWS_PER_FRAME,
        "`arrow` filter must draw a bounded non-empty set of icons, got {}",
        arrow_grid.len()
    );
    assert!(
        arrow_grid
            .iter()
            .all(|draw| draw.id.as_str().contains("arrow")),
        "every grid icon drawn for `arrow` must match `arrow`; got {:?}",
        arrow_grid.iter().map(|d| d.id.as_str()).collect::<Vec<_>>()
    );

    // 4. Filter for `clock`: status line updates to "37 of 2,159", click Clock4 -> shows id & IconName.
    replace_search_query(&mut tour, "clock");
    let clock_lines = tour.shaped_lines();
    let clock_status = status_count_text(37);
    assert!(
        clock_lines.iter().any(|line| line.contains(&clock_status)),
        "filtering by `clock` must show {clock_status:?}: {clock_lines:?}"
    );
    assert!(
        !clock_lines.iter().any(|line| line.contains("yard.clock_4")),
        "yard.clock_4 must not appear as selected before clicking it: {clock_lines:?}"
    );
    let (_, clock_draws) = capture_frame_icons(&mut tour);
    let clock_grid = grid_icon_draws(&clock_draws);
    assert!(
        !clock_grid.is_empty(),
        "`clock` filter must draw matching icons"
    );
    assert!(
        clock_grid
            .iter()
            .all(|draw| draw.id.as_str().contains("clock")),
        "every grid icon drawn for `clock` must match `clock`; got {:?}",
        clock_grid.iter().map(|d| d.id.as_str()).collect::<Vec<_>>()
    );

    // Click Clock4 and verify selected id (`yard.clock_4`) and IconName (`Clock4`).
    {
        let mut visual = tour.visual();
        let clock4_bounds = bounds(&mut visual, "ICON-Clock4");
        assert!(
            contains_rect(grid_rect, clock4_bounds),
            "ICON-Clock4 ({clock4_bounds:?}) must sit inside the gallery grid ({grid_rect:?})"
        );
        click(&mut visual, "ICON-Clock4");
    }
    tour.cx.run_until_parked();
    tour.redraw();
    let selected_clock4 = tour.shaped_lines();
    assert!(
        selected_clock4
            .iter()
            .any(|line| line.contains("yard.clock_4")),
        "clicking Clock4 must display its id `yard.clock_4`: {selected_clock4:?}"
    );
    assert!(
        selected_clock4.iter().any(|line| line.contains("Clock4")),
        "clicking Clock4 must display its IconName `Clock4`: {selected_clock4:?}"
    );

    // Click AlarmClock and verify selection updates to `yard.alarm_clock` / `AlarmClock`.
    {
        let mut visual = tour.visual();
        click(&mut visual, "ICON-AlarmClock");
    }
    tour.cx.run_until_parked();
    tour.redraw();
    let selected_alarm = tour.shaped_lines();
    assert!(
        selected_alarm
            .iter()
            .any(|line| line.contains("yard.alarm_clock")),
        "clicking AlarmClock must display its id `yard.alarm_clock`: {selected_alarm:?}"
    );
    assert!(
        selected_alarm
            .iter()
            .any(|line| line.contains("AlarmClock")),
        "clicking AlarmClock must display its IconName `AlarmClock`: {selected_alarm:?}"
    );
    assert!(
        !selected_alarm
            .iter()
            .any(|line| line.contains("yard.clock_4")),
        "selecting AlarmClock must replace the previous yard.clock_4 selection: {selected_alarm:?}"
    );

    // 5. Size and color dropdown choices update the painted grid icons.
    type SizeCase = (&'static str, fn(&str) -> bool, f32);
    let size_cases: [SizeCase; 3] = [
        (
            "48 px / XLarge",
            |label| {
                let lower = label.to_ascii_lowercase();
                label.contains("48") || lower.contains("xlarge") || lower.contains("large")
            },
            48.,
        ),
        (
            "12 px / XSmall",
            |label| {
                let lower = label.to_ascii_lowercase();
                label.contains("12") || lower.contains("xsmall") || lower == "small"
            },
            12.,
        ),
        (
            "16 px / Medium",
            |label| {
                let lower = label.to_ascii_lowercase();
                label.contains("16") || lower.contains("medium") || lower.contains("default")
            },
            16.,
        ),
    ];
    for (desc, matcher, expected_px) in size_cases {
        let chosen = select_dropdown_option(&mut tour, GALLERY_SIZE, matcher, desc);
        let (_, sized_draws) = capture_frame_icons(&mut tour);
        let grid_draws = grid_icon_draws(&sized_draws);
        assert!(
            !grid_draws.is_empty(),
            "grid must still draw icons after choosing size {chosen:?}"
        );
        assert!(
            grid_draws
                .iter()
                .all(|draw| approx(draw.size, px(expected_px))),
            "choosing size {chosen:?} ({desc}) must paint grid icons at {expected_px} px; got {:?}",
            grid_draws
                .iter()
                .map(|d| (d.id.as_str(), d.size))
                .collect::<Vec<_>>()
        );
    }

    for (expected_color, needle) in [
        (TextColor::Accent, "accent"),
        (TextColor::Warning, "warning"),
        (TextColor::Muted, "muted"),
        (TextColor::Default, "default"),
    ] {
        let chosen = select_dropdown_option(
            &mut tour,
            GALLERY_COLOR,
            |label| label.to_ascii_lowercase().contains(needle),
            needle,
        );
        let expected_hsla = tour.cx.read(|cx| expected_color.hsla(cx));
        let (_, colored_draws) = capture_frame_icons(&mut tour);
        // Exclude the currently selected AlarmClock cell in case selected toggle_state overrides its tint.
        let unselected_grid: Vec<_> = grid_icon_draws(&colored_draws)
            .into_iter()
            .filter(|draw| draw.id.as_str() != "yard.alarm_clock")
            .collect();
        assert!(
            !unselected_grid.is_empty(),
            "expected unselected grid icons after choosing color {chosen:?}"
        );
        assert!(
            unselected_grid
                .iter()
                .all(|draw| draw.color == expected_hsla),
            "choosing color {chosen:?} must paint unselected grid icons with {expected_color:?} ({expected_hsla:?}); got {:?}",
            unselected_grid
                .iter()
                .map(|d| (d.id.as_str(), d.color))
                .collect::<Vec<_>>()
        );
    }

    // 6. Filter for `zzz`: "0 of 2,159", no-match message, and zero grid icons drawn.
    replace_search_query(&mut tour, "zzz");
    let zzz_lines = tour.shaped_lines();
    let zero_status = status_count_text(0);
    assert!(
        zzz_lines.iter().any(|line| line.contains(&zero_status)),
        "filtering by `zzz` must show {zero_status:?}: {zzz_lines:?}"
    );
    assert!(
        zzz_lines.iter().any(|line| {
            let lower = line.to_ascii_lowercase();
            lower.contains("no match")
                || lower.contains("no icon")
                || lower.contains("nothing match")
        }),
        "filtering by `zzz` must display a no-match message: {zzz_lines:?}"
    );
    let (_, zzz_draws) = capture_frame_icons(&mut tour);
    let zzz_grid = grid_icon_draws(&zzz_draws);
    assert!(
        zzz_grid.is_empty(),
        "no-match query `zzz` must draw 0 grid icons; got {:?}",
        zzz_grid.iter().map(|d| d.id.as_str()).collect::<Vec<_>>()
    );
    {
        let mut visual = tour.visual();
        assert!(visual.debug_bounds("ICON-Clock4").is_none());
        assert!(visual.debug_bounds("ICON-AlarmClock").is_none());
    }

    // 7. Clearing the search restores all 2,159 icons (still virtualized).
    replace_search_query(&mut tour, "");
    let restored_lines = tour.shaped_lines();
    assert!(
        restored_lines
            .iter()
            .any(|line| line.contains(&full_status)),
        "clearing the search must restore {full_status:?}: {restored_lines:?}"
    );
    let (_, restored_draws) = capture_frame_icons(&mut tour);
    let restored_grid = grid_icon_draws(&restored_draws);
    assert!(
        restored_grid.len() >= 10 && restored_grid.len() <= MAX_VIRTUALIZED_ICON_DRAWS_PER_FRAME,
        "clearing the search must keep the grid virtualized (got {} icon draws)",
        restored_grid.len()
    );

    assert_eq!(
        settings_file_contents(&tour),
        settings_before,
        "gallery case must not change settings"
    );
    assert_no_host_side_effects(&tour, "gallery");
}

#[test]
fn gallery_icon_cells_expose_accessible_labels_and_tooltips() {
    let _lock = lock_tests();
    let mut tour = open(Some("gallery"), 1400., 900.);
    replace_search_query(&mut tour, "clock");

    // 1. Confirm gallery icon cells render through `yard_ui::IconButton`.
    let icon_button_renders = capture_logs(|trace| {
        tour.redraw();
        trace
            .lines()
            .into_iter()
            .filter(|line| {
                line.target == "yard_ui::button" && line.message == "rendering icon button"
            })
            .count()
    });
    assert!(
        icon_button_renders >= 2,
        "gallery icon cells must render as yard_ui::IconButton controls (observed {icon_button_renders})"
    );

    // 2. Confirm hovering icon cells shows real `yard_ui::Tooltip`s naming each icon.
    let grid_rect = bounds(&mut tour.visual(), GALLERY_GRID);
    let away = point(px(1350.), px(850.));
    assert!(
        !grid_rect.contains(&away),
        "away hover point must lie outside the gallery grid"
    );

    for (selector, snake_name, variant_name) in [
        ("ICON-Clock4", "clock_4", "Clock4"),
        ("ICON-AlarmClock", "alarm_clock", "AlarmClock"),
    ] {
        let (groups, shaped) = hover_and_capture_tooltip(&mut tour, selector, away);
        assert!(
            !groups.is_empty(),
            "hovering {selector} must open a `tooltip-show` group"
        );
        let title = groups
            .last()
            .unwrap()
            .fields
            .get("title")
            .map(|value| value.trim_matches('"').to_owned())
            .unwrap_or_else(|| {
                panic!(
                    "tooltip-show group for {selector} must carry a non-empty title: {groups:#?}"
                )
            });
        assert!(
            title.contains(snake_name) || title.contains(variant_name),
            "tooltip for {selector} must name the icon ({snake_name} or {variant_name}); got {title:?}"
        );
        assert!(
            shaped.iter().any(|line| line.contains(&title)),
            "hovered tooltip {title:?} for {selector} must be painted; shaped={shaped:?}"
        );

        let after_leave = tour.shaped_lines();
        assert!(
            !after_leave.iter().any(|line| line == &title),
            "moving away from {selector} must dismiss its tooltip {title:?}: {after_leave:?}"
        );
    }

    // 3. When AccessKit is active on the platform, verify Button nodes carry accessible labels.
    let (a11y_active, tree_json) = tour
        .visual()
        .update(|window, _| (window.is_a11y_active(), window.debug_a11y_tree_json()));
    if let Some(tree_json) = tree_json {
        let tree: Value = serde_json::from_str(&tree_json).unwrap();
        let nodes = tree["nodes"].as_object().expect("AccessKit nodes");
        for (snake_name, variant_name) in [("clock_4", "Clock4"), ("alarm_clock", "AlarmClock")] {
            let found = nodes.values().any(|node| {
                node["aria"]["role"] == "Button"
                    && node["aria"]["label"].as_str().is_some_and(|label| {
                        label.contains(snake_name) || label.contains(variant_name)
                    })
            });
            assert!(
                found,
                "AccessKit tree must expose an accessible Button label for {snake_name}/{variant_name}"
            );
        }
    } else {
        assert!(!a11y_active);
    }

    // 4. GPUI's headless platform keeps AccessKit inactive (`debug_a11y_tree_json() == None`),
    // so also verify in `examples/icon_set_tour/src/` that every `IconButton::new(` sets both
    // a non-empty `.aria_label(...)` and `.tooltip(...)`.
    let src_dir = repository_root().join("examples/icon_set_tour/src");
    let mut files = Vec::new();
    collect_rust_files(&src_dir, &mut files);
    files.sort();
    assert!(
        !files.is_empty(),
        "expected Rust source files under {}",
        src_dir.display()
    );

    let mut total_icon_buttons = 0usize;
    let mut violations = Vec::new();
    for path in files {
        let raw = fs::read_to_string(&path).expect("read icon_set_tour source");
        let stripped = strip_rust_comments(&raw);
        let mut offset = 0usize;
        while let Some(rel) = stripped[offset..].find("IconButton::new") {
            total_icon_buttons += 1;
            let start = offset + rel + "IconButton::new".len();
            let chain = extract_chained_expr(&stripped, start);
            if !has_non_empty_aria_label(chain) {
                violations.push(format!(
                    "{}: IconButton::new(...) is missing a non-empty .aria_label(...)",
                    path.display()
                ));
            }
            if !chain.contains(".tooltip(") {
                violations.push(format!(
                    "{}: IconButton::new(...) is missing .tooltip(...)",
                    path.display()
                ));
            }
            offset = start;
        }
    }
    assert!(
        total_icon_buttons >= 1,
        "examples/icon_set_tour/src must build gallery icon cells with yard_ui::IconButton::new"
    );
    assert!(
        violations.is_empty(),
        "every IconButton in examples/icon_set_tour/src must set an accessible label and tooltip:\n{}",
        violations.join("\n")
    );
}

#[test]
fn gallery_filter_logging_records_match_count_and_never_search_text() {
    let _lock = lock_tests();

    let mut tour = capture_logs(|trace| {
        let tour = open(Some("gallery"), 1400., 900.);
        let init_groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| group.name == "icon-set-tour-init" && group.level == Level::INFO)
            .collect();
        assert!(
            !init_groups.is_empty(),
            "gallery case must open an `icon-set-tour-init` INFO group: {:#?}",
            trace.groups()
        );
        assert_no_init_warnings(trace, "gallery");
        trace.assert_no_errors();
        tour
    });

    let queries: [(&str, usize, &[&str]); 5] = [
        ("arrow", 122, &["arrow"]),
        ("clock", 37, &["clock"]),
        (
            "zzz-secret-query-9f4c",
            0,
            &["zzz-secret-query-9f4c", "secret-query", "9f4c", "zzz"],
        ),
        (
            "xq-canary-7b2e",
            0,
            &["xq-canary-7b2e", "canary-7b2e", "7b2e"],
        ),
        ("", IconName::ALL.len(), &["xq-canary-7b2e", "9f4c"]),
    ];

    for (query, expected_count, forbidden) in queries {
        focus_search_field(&mut tour);
        capture_logs(|trace| {
            {
                let mut visual = tour.visual();
                press_key(&mut visual, SELECT_ALL_KEY);
                if query.is_empty() {
                    press_key(&mut visual, "backspace");
                } else {
                    visual.simulate_input(query);
                }
            }
            tour.cx.run_until_parked();
            tour.redraw();

            // For icon-name queries like `arrow` and `clock`, `rendering icon` trace lines legitimately
            // contain icon ids (`yard.arrow_down`, `yard.clock_4`), so check that `icon-set-tour-filter`
            // itself never carries the query text, while canary queries never appear anywhere in logs.
            let is_canary = expected_count == 0 || query.is_empty();
            if is_canary {
                assert_filter_trace_clean_and_counted(
                    trace,
                    expected_count,
                    forbidden,
                    &format!("gallery filter {query:?}"),
                );
            } else {
                assert_filter_trace_clean_and_counted(
                    trace,
                    expected_count,
                    &[],
                    &format!("gallery filter {query:?}"),
                );
                let mut filter_dump = String::new();
                for group in trace
                    .groups()
                    .into_iter()
                    .filter(|group| group.name == "icon-set-tour-filter")
                {
                    let _ = write!(filter_dump, "group({:?}) ", group.fields);
                    for line in trace.lines_in(&group) {
                        let _ = write!(filter_dump, "line({:?} {:?}) ", line.message, line.fields);
                    }
                }
                let filter_lower = filter_dump.to_ascii_lowercase();
                for needle in forbidden {
                    assert!(
                        !filter_lower.contains(&needle.to_ascii_lowercase()),
                        "gallery filter {query:?}: search text {needle:?} leaked into icon-set-tour-filter:\n{filter_dump}"
                    );
                }
            }
        });
    }
}
