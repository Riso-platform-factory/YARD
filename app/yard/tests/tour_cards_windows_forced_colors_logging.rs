#![cfg(feature = "dev")]
//! Logging acceptance tests for windows-forced-colors (#52) part D: the tour's
//! init and per-step lifecycle groups use fixed fields only (`case`, `step`),
//! part A–C production groups (`a11y-preferences`, `a11y-apply`,
//! `color-snapshot`) appear as in production, unset runs emit no tour log lines,
//! unknown cases warn without leaking raw input, and no color value, Windows
//! contrast theme name, or setting/registry path leaks over 20 runs.
//!
//! Seams this file assumes (part D adds the tour crate and review wiring; until
//! then these tests fail because `windows_forced_colors_tour` is not registered
//! in `yard::dev::extensions()`):
//! - Crate & wiring: `examples/windows_forced_colors_tour` (package
//!   `windows_forced_colors_tour`), registered exactly once in
//!   `app/yard/src/dev/review.rs` as
//!   `("windows_forced_colors_tour", windows_forced_colors_tour::init)`.
//! - Env var: `WINDOWS_FORCED_COLORS_TOUR` with cases `"live"`, `"aquatic"`,
//!   `"desert"`, `"dusk"`, `"night-sky"`, `"custom"`, `"transition"`, and
//!   `"unavailable"`. Unset emits zero tour groups, trace lines, or diagnostic
//!   records. Unknown logs a `WARN` in `tracing` and `log` without echoing the
//!   raw input value and without opening `windows-forced-colors-tour-init`.
//! - Tour lifecycle groups:
//!   - `windows-forced-colors-tour-init` entered during `init` for valid cases,
//!     with exact fixed fields `{"case"}` (`case` = selected case slug).
//!   - `windows-forced-colors-tour-step` entered around each `transition` step
//!     button click, with exact fixed fields `{"case", "step"}`
//!     (`case = "transition"`, `step = "first" | "second" | "duplicate" | "off"`),
//!     surrounding the delivery call so `a11y-preferences` runs inside it.
//! - Transition button selectors: `windows-forced-colors-tour-step-first`,
//!   `windows-forced-colors-tour-step-second`,
//!   `windows-forced-colors-tour-step-duplicate`,
//!   `windows-forced-colors-tour-step-off`.
//! - Delivery path: fixed, `transition`, and `unavailable` cases feed through
//!   part A's test delivery seam (`set_system_forced_colors_for_test` and
//!   `set_system_a11y_preferences_for_test`), so production `a11y-preferences`,
//!   `a11y-apply`, and `color-snapshot` groups run normally; `live` leaves the
//!   installed system source untouched.

mod forced_colors_support;
mod tour_cards_support;

use forced_colors_support::{
    AQUATIC, CUSTOM, DESERT, DUSK, FakeColors, NIGHT_SKY, NORMAL, Roles, colorref, install, notify,
};
use gpui::{AnyWindowHandle, App, TestAppContext};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    ffi::OsString,
    sync::{Arc, OnceLock},
};
use tour_cards_support::{
    BootedTour, lock_tests,
    window_bars_support::{TextRecorder, click, resize},
};
use yard_test::{TestApp, Trace, TraceGroup, TraceLine, capture_logs_on_all_threads};

const ENV: &str = "WINDOWS_FORCED_COLORS_TOUR";
const EXT: &str = "windows_forced_colors_tour";
const INIT_GROUP: &str = "windows-forced-colors-tour-init";
const STEP_GROUP: &str = "windows-forced-colors-tour-step";

const STEP_FIRST: &str = "windows-forced-colors-tour-step-first";
const STEP_SECOND: &str = "windows-forced-colors-tour-step-second";
const STEP_DUPLICATE: &str = "windows-forced-colors-tour-step-duplicate";
const STEP_OFF: &str = "windows-forced-colors-tour-step-off";

const SENTINEL_A: Roles = [
    0x1A2B3C, 0x4D5E6F, 0x7A8B9E, 0xA1B2C4, 0xD4E5F7, 0x2E1D0C, 0x5F4E3D, 0x8E7D6C,
];
const SENTINEL_B: Roles = [
    0x13579B, 0x2468AC, 0x3B5D7F, 0x6A4C2E, 0x9D8F71, 0xC1A3E5, 0xE7C9AB, 0x0F2D4B,
];

const THEME_CASE_SLUGS: [&str; 4] = ["aquatic", "desert", "dusk", "night-sky"];

struct EnvRestore {
    previous: Option<OsString>,
}

impl EnvRestore {
    fn set(value: Option<&str>) -> Self {
        let previous = std::env::var_os(ENV);
        // SAFETY: every test in this binary holds `lock_tests()` while mutating env vars.
        unsafe {
            match value {
                Some(val) => std::env::set_var(ENV, val),
                None => std::env::remove_var(ENV),
            }
        }
        Self { previous }
    }
}

impl Drop for EnvRestore {
    fn drop(&mut self) {
        // SAFETY: every test in this binary holds `lock_tests()` through drop.
        unsafe {
            match &self.previous {
                Some(val) => std::env::set_var(ENV, val),
                None => std::env::remove_var(ENV),
            }
        }
    }
}

struct StepExpectation {
    selector: &'static str,
    step: &'static str,
    available: &'static str,
    changed: &'static str,
    applies: usize,
    forced_colors: Option<&'static str>,
}

struct CaseExpectation {
    case: &'static str,
    expect_forced_colors: bool,
    with_live_palette: bool,
}

fn extensions() -> &'static [(&'static str, yard_app::Init)] {
    static EXTENSIONS: OnceLock<Vec<(&'static str, yard_app::Init)>> = OnceLock::new();
    EXTENSIONS.get_or_init(|| {
        let found: Vec<_> = yard::dev::extensions()
            .into_iter()
            .filter(|(name, _)| *name == EXT)
            .collect();
        assert_eq!(
            found.len(),
            1,
            "missing examples/windows_forced_colors_tour and its dev/review.rs registration"
        );
        found
    })
}

fn open_tour(case: Option<&str>, before_boot: impl FnOnce(&mut App)) -> BootedTour {
    let _tour_env = EnvRestore::set(case);
    let _clear_others = tour_cards_support::EnvGuard::set(None);
    let _tour_env_active = EnvRestore::set(case);

    let text = Arc::new(TextRecorder::default());
    let mut cx =
        TestAppContext::build_with_text_system(gpui::TestDispatcher::new(0), None, text.clone());
    cx.update(before_boot);
    let mut builder = TestApp::builder()
        .application(yard::startup::application())
        .menus(tour_cards_support::no_menus)
        .settings(json!({
            "theme": {
                "ui_font_size": 16.,
                "ui_density": "default",
                "mode": "dark",
            },
            "accessibility": {
                "high_contrast": "system",
                "scale_text": false,
            }
        }));
    for (name, init) in tour_cards_support::instrument_extensions(extensions()) {
        builder = builder.extension(name, init);
    }
    let app = builder.boot(&mut cx);
    tour_cards_support::open_requested_tour_pages(app.window().into(), &mut cx);
    let window: AnyWindowHandle = app.window().into();
    resize(window, &mut cx, 1400., 2400.);
    let mut tour = BootedTour { cx, app, text };
    tour.cx.run_until_parked();
    tour.redraw();
    tour
}

fn quit(tour: BootedTour) {
    tour.cx.quit();
    tour.cx.run_until_parked();
}

fn field<'a>(fields: &'a BTreeMap<String, String>, key: &str) -> &'a str {
    fields
        .get(key)
        .map(|value| value.trim_matches('"'))
        .unwrap_or_else(|| panic!("missing field {key:?} in {fields:?}"))
}

fn groups_named(trace: &Trace, name: &str) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.name == name)
        .collect()
}

fn palette_reads(trace: &Trace) -> Vec<TraceLine> {
    let names: HashMap<u64, String> = trace
        .groups()
        .into_iter()
        .map(|group| (group.id, group.name))
        .collect();
    let reads: Vec<TraceLine> = trace
        .lines()
        .into_iter()
        .filter(|line| line.fields.contains_key("available") && line.fields.contains_key("changed"))
        .collect();
    for line in &reads {
        assert_eq!(
            line.group.and_then(|id| names.get(&id)).map(String::as_str),
            Some("a11y-preferences"),
            "palette read must belong to a11y-preferences: {line:?}"
        );
        assert_eq!(line.level, tracing::Level::DEBUG, "{line:?}");
        assert_eq!(
            line.fields
                .keys()
                .map(String::as_str)
                .collect::<BTreeSet<_>>(),
            BTreeSet::from(["available", "changed", "trigger"]),
            "palette read must log fixed fields only: {line:?}"
        );
    }
    reads
}

fn is_descendant(groups: &[TraceGroup], child_id: u64, ancestor_id: u64) -> bool {
    let parents: HashMap<u64, Option<u64>> = groups
        .iter()
        .map(|group| (group.id, group.parent))
        .collect();
    let mut current = Some(child_id);
    while let Some(id) = current {
        if id == ancestor_id {
            return true;
        }
        current = parents.get(&id).copied().flatten();
    }
    false
}

fn sentinel_color_forms(rgb: u32) -> Vec<String> {
    let raw = colorref(rgb);
    let mut forms = vec![
        format!("{rgb:06x}"),
        format!("{rgb:x}"),
        format!("{raw:06x}"),
        format!("{raw:x}"),
        raw.to_string(),
        rgb.to_string(),
    ];
    for byte in &rgb.to_be_bytes()[1..] {
        let channel = (f32::from(*byte) / 255.0).to_string();
        if channel.len() >= 7 {
            forms.push(channel[..7].to_owned());
        }
    }
    forms
}

fn fixture_color_forms(rgb: u32) -> Vec<String> {
    if rgb == 0 {
        return vec!["#000000".into(), "0x000000".into()];
    }
    let raw = colorref(rgb);
    vec![
        format!("{rgb:06x}"),
        format!("{raw:06x}"),
        raw.to_string(),
        rgb.to_string(),
    ]
}

fn all_log_entries(trace: &Trace) -> Vec<String> {
    let groups = trace
        .groups()
        .into_iter()
        .map(|group| format!("group {} {:?}", group.name, group.fields));
    let lines = trace
        .lines()
        .into_iter()
        .map(|line| format!("line {} {:?}", line.message, line.fields));
    let records = trace
        .records()
        .into_iter()
        .map(|record| format!("record {}", record.message));
    groups
        .chain(lines)
        .chain(records)
        .map(|text| text.to_lowercase())
        .collect()
}

fn platform_and_tour_entries(trace: &Trace, allow_init_case_slug: Option<&str>) -> Vec<String> {
    let groups = trace.groups();
    let parents: HashMap<u64, (String, Option<u64>)> = groups
        .iter()
        .map(|group| (group.id, (group.name.clone(), group.parent)))
        .collect();
    let in_scope = |mut id: Option<u64>| {
        while let Some((name, parent)) = id.and_then(|id| parents.get(&id)) {
            if name.starts_with("a11y-")
                || name == "color-snapshot"
                || name.starts_with("windows-forced-colors-tour")
            {
                return true;
            }
            id = *parent;
        }
        false
    };
    let group_entries = groups
        .iter()
        .filter(|group| {
            group.name.starts_with("a11y-")
                || group.name == "color-snapshot"
                || group.name.starts_with("windows-forced-colors-tour")
        })
        .map(|group| {
            // The tour init span's `case` field legitimately names the requested
            // case slug (`aquatic`, `desert`, `dusk`, `night-sky`) when that case
            // was explicitly selected; scrub only that field when checking for
            // leaked Windows theme names.
            let mut fields = group.fields.clone();
            if group.name == INIT_GROUP
                && let Some(allowed) = allow_init_case_slug
                && fields
                    .get("case")
                    .is_some_and(|val| val.trim_matches('"') == allowed)
            {
                fields.remove("case");
            }
            format!("group {} {:?}", group.name, fields)
        });
    let line_entries = trace
        .lines()
        .into_iter()
        .filter(|line| {
            in_scope(line.group)
                || line.target.contains("a11y_preferences")
                || line.target.contains("forced_colors")
                || line.target.contains("colors")
                || line.target.starts_with(EXT)
        })
        .map(|line| format!("line {} {:?}", line.message, line.fields));
    let record_entries = trace
        .records()
        .into_iter()
        .filter(|record| {
            record.target.contains("a11y_preferences")
                || record.target.contains("forced_colors")
                || record.target.contains("colors")
                || record.target.starts_with(EXT)
        })
        .map(|record| format!("record {}", record.message));
    group_entries
        .chain(line_entries)
        .chain(record_entries)
        .map(|text| text.to_lowercase())
        .collect()
}

fn assert_log_privacy(
    trace: &Trace,
    sentinels: &[Roles],
    fixtures: &[Roles],
    allow_init_case_slug: Option<&str>,
    context: &str,
) {
    trace.assert_no_errors();
    let everything = all_log_entries(trace);
    let scoped = platform_and_tour_entries(trace, allow_init_case_slug);
    let mut leaks = Vec::new();

    for roles in sentinels {
        for rgb in *roles {
            for form in sentinel_color_forms(rgb) {
                leaks.extend(
                    everything
                        .iter()
                        .filter(|entry| entry.contains(&form))
                        .map(|entry| format!("sentinel {rgb:06x} as {form}: {entry}")),
                );
            }
        }
    }
    for roles in fixtures {
        for rgb in *roles {
            for form in fixture_color_forms(rgb) {
                leaks.extend(
                    everything
                        .iter()
                        .filter(|entry| entry.contains(&form))
                        .map(|entry| format!("fixture {rgb:06x} as {form}: {entry}")),
                );
            }
        }
    }
    let forbidden = [
        "aquatic",
        "desert",
        "dusk",
        "night sky",
        "night-sky",
        "nightsky",
        "high contrast #",
        "accessibility.high_contrast",
        "theme.color_customizations",
        "control panel",
        "hkey_",
        "hkcu",
        ".theme",
        "ease of access themes",
    ];
    for needle in forbidden {
        leaks.extend(
            scoped
                .iter()
                .filter(|entry| entry.contains(needle))
                .map(|entry| format!("{needle}: {entry}")),
        );
    }
    assert!(
        leaks.is_empty(),
        "{context}: log privacy violations:\n{}",
        leaks.join("\n")
    );
}

#[test]
fn unset_logs_nothing_from_the_tour_and_unknown_warns_without_leaking_input() {
    let _lock = lock_tests();

    // 1. Unset: zero tour groups, trace lines, or diagnostic records.
    capture_logs_on_all_threads(|trace| {
        let tour = open_tour(None, |cx| notify(cx, Some(false)));
        let tour_groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| {
                group.target.starts_with(EXT) || group.name.starts_with("windows-forced-colors")
            })
            .collect();
        let tour_lines: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|line| line.target.starts_with(EXT))
            .collect();
        let tour_records: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| record.target.starts_with(EXT))
            .collect();
        assert!(tour_groups.is_empty(), "unset groups: {tour_groups:?}");
        assert!(tour_lines.is_empty(), "unset lines: {tour_lines:?}");
        assert!(tour_records.is_empty(), "unset records: {tour_records:?}");
        trace.assert_no_errors();
        quit(tour);
    });

    // 2. Unknown case: warns in tracing + log without echoing raw value or opening init group.
    const CANARY: &str = "UNKNOWN_FORCED_COLORS_CANARY";
    capture_logs_on_all_threads(|trace| {
        let tour = open_tour(Some(CANARY), |cx| notify(cx, Some(false)));
        assert!(
            groups_named(trace, INIT_GROUP).is_empty(),
            "unknown case must not open {INIT_GROUP}"
        );
        assert!(
            trace
                .lines()
                .iter()
                .any(|line| line.target.starts_with(EXT) && line.level == tracing::Level::WARN),
            "expected tracing WARN from {EXT}, got {:?}",
            trace.lines()
        );
        assert!(
            trace
                .records()
                .iter()
                .any(|record| record.target.starts_with(EXT) && record.level == log::Level::Warn),
            "expected diagnostic log WARN from {EXT}, got {:?}",
            trace.records()
        );
        let combined = all_log_entries(trace).join("\n");
        assert!(
            !combined.contains(&CANARY.to_lowercase()),
            "unknown-case warning leaked raw env value"
        );
        trace.assert_no_errors();
        quit(tour);
    });
}

#[test]
fn init_and_step_groups_record_fixed_fields_and_production_groups_appear() {
    let _lock = lock_tests();

    let cases = [
        CaseExpectation {
            case: "live",
            expect_forced_colors: true,
            with_live_palette: true,
        },
        CaseExpectation {
            case: "live",
            expect_forced_colors: false,
            with_live_palette: false,
        },
        CaseExpectation {
            case: "aquatic",
            expect_forced_colors: true,
            with_live_palette: false,
        },
        CaseExpectation {
            case: "desert",
            expect_forced_colors: true,
            with_live_palette: false,
        },
        CaseExpectation {
            case: "dusk",
            expect_forced_colors: true,
            with_live_palette: false,
        },
        CaseExpectation {
            case: "night-sky",
            expect_forced_colors: true,
            with_live_palette: false,
        },
        CaseExpectation {
            case: "custom",
            expect_forced_colors: true,
            with_live_palette: false,
        },
        CaseExpectation {
            case: "transition",
            expect_forced_colors: true,
            with_live_palette: false,
        },
        CaseExpectation {
            case: "unavailable",
            expect_forced_colors: false,
            with_live_palette: false,
        },
    ];

    for entry in cases {
        capture_logs_on_all_threads(|trace| {
            let live_colors = FakeColors::new(SENTINEL_A);
            let tour = open_tour(Some(entry.case), |cx| {
                if entry.case == "live" {
                    if entry.with_live_palette {
                        install(cx, Some(true), &live_colors);
                    } else {
                        notify(cx, Some(false));
                    }
                }
            });

            // Tour init group with fixed `case` field only.
            let inits = groups_named(trace, INIT_GROUP);
            // Fixed cases are applied by an explicit case-button click after
            // opening. That click rebuilds the case card under tour-case.
            let expected_inits = if entry.case == "live" { 1 } else { 2 };
            assert_eq!(inits.len(), expected_inits, "{}: {INIT_GROUP}", entry.case);
            for init in &inits {
                assert_eq!(
                    init.fields
                        .keys()
                        .map(String::as_str)
                        .collect::<BTreeSet<_>>(),
                    BTreeSet::from(["case"]),
                    "{}: {INIT_GROUP} must carry only the fixed `case` field: {:?}",
                    entry.case,
                    init
                );
                assert_eq!(field(&init.fields, "case"), entry.case);
            }

            // Production part A–C groups ran normally.
            let expected_flag = if entry.expect_forced_colors {
                "true"
            } else {
                "false"
            };
            let applies = groups_named(trace, "a11y-apply");
            let last_apply = applies
                .last()
                .unwrap_or_else(|| panic!("{}: missing a11y-apply group", entry.case));
            assert_eq!(
                field(&last_apply.fields, "forced_colors"),
                expected_flag,
                "{}: {last_apply:?}",
                entry.case
            );
            let snapshots = groups_named(trace, "color-snapshot");
            let last_snapshot = snapshots
                .last()
                .unwrap_or_else(|| panic!("{}: missing color-snapshot group", entry.case));
            assert_eq!(
                field(&last_snapshot.fields, "forced_colors"),
                expected_flag,
                "{}: {last_snapshot:?}",
                entry.case
            );
            let reads = palette_reads(trace);
            assert!(
                reads.iter().any(|line| {
                    field(&line.fields, "trigger") == "startup"
                        && field(&line.fields, "available") == expected_flag
                }),
                "{}: missing startup palette read with available={expected_flag}: {reads:?}",
                entry.case
            );
            trace.assert_no_errors();
            quit(tour);
        });
    }

    // Per-step groups in `transition` surround the delivery work and carry fixed `case` & `step`.
    let mut transition = open_tour(Some("transition"), |_| {});
    let steps = [
        StepExpectation {
            selector: STEP_SECOND,
            step: "second",
            available: "true",
            changed: "true",
            applies: 1,
            forced_colors: Some("true"),
        },
        StepExpectation {
            selector: STEP_DUPLICATE,
            step: "duplicate",
            available: "true",
            changed: "false",
            applies: 0,
            forced_colors: None,
        },
        StepExpectation {
            selector: STEP_OFF,
            step: "off",
            available: "false",
            changed: "true",
            applies: 1,
            forced_colors: Some("false"),
        },
        StepExpectation {
            selector: STEP_FIRST,
            step: "first",
            available: "true",
            changed: "true",
            applies: 1,
            forced_colors: Some("true"),
        },
    ];

    for expected in steps {
        capture_logs_on_all_threads(|trace| {
            let mut visual = transition.visual();
            click(&mut visual, expected.selector);
            drop(visual);
            transition.cx.run_until_parked();
            transition.redraw();

            let step_groups = groups_named(trace, STEP_GROUP);
            assert_eq!(
                step_groups.len(),
                1,
                "{}: expected one {STEP_GROUP}, got {step_groups:?}",
                expected.step
            );
            let step_group = &step_groups[0];
            assert_eq!(
                step_group
                    .fields
                    .keys()
                    .map(String::as_str)
                    .collect::<BTreeSet<_>>(),
                BTreeSet::from(["case", "step"]),
                "{}: {STEP_GROUP} must carry fixed fields `case` and `step` only: {step_group:?}",
                expected.step
            );
            assert_eq!(field(&step_group.fields, "case"), "transition");
            assert_eq!(field(&step_group.fields, "step"), expected.step);

            let all_groups = trace.groups();
            let pref_groups = groups_named(trace, "a11y-preferences");
            assert_eq!(
                pref_groups.len(),
                1,
                "{}: expected one a11y-preferences group: {pref_groups:?}",
                expected.step
            );
            assert!(
                is_descendant(&all_groups, pref_groups[0].id, step_group.id),
                "{}: a11y-preferences must run inside {STEP_GROUP}: {all_groups:?}",
                expected.step
            );

            let reads = palette_reads(trace);
            assert_eq!(reads.len(), 1, "{}: {reads:?}", expected.step);
            assert_eq!(field(&reads[0].fields, "trigger"), "notification");
            assert_eq!(field(&reads[0].fields, "available"), expected.available);
            assert_eq!(field(&reads[0].fields, "changed"), expected.changed);

            let applies = groups_named(trace, "a11y-apply");
            let snapshots = groups_named(trace, "color-snapshot");
            assert_eq!(
                applies.len(),
                expected.applies,
                "{}: {applies:?}",
                expected.step
            );
            assert_eq!(
                snapshots.len(),
                expected.applies,
                "{}: {snapshots:?}",
                expected.step
            );
            if let Some(flag) = expected.forced_colors {
                assert_eq!(field(&applies[0].fields, "forced_colors"), flag);
                assert_eq!(field(&snapshots[0].fields, "forced_colors"), flag);
            }
            trace.assert_no_errors();
        });
    }
    quit(transition);
}

#[test]
fn no_log_leaks_colors_theme_names_or_paths_over_twenty_runs() {
    let _lock = lock_tests();
    let all_fixtures = [AQUATIC, DESERT, DUSK, NIGHT_SKY, CUSTOM];

    for run in 0..20 {
        // 1. Live case with SENTINEL_A -> SENTINEL_B -> off.
        capture_logs_on_all_threads(|trace| {
            let colors = FakeColors::new(SENTINEL_A);
            let mut tour = open_tour(Some("live"), |cx| install(cx, Some(true), &colors));
            colors.show(SENTINEL_B);
            tour.cx.update(|cx| notify(cx, Some(true)));
            tour.cx.run_until_parked();
            tour.redraw();
            colors.show(NORMAL);
            tour.cx.update(|cx| notify(cx, Some(false)));
            tour.cx.run_until_parked();
            tour.redraw();
            assert_log_privacy(
                trace,
                &[SENTINEL_A, SENTINEL_B],
                &[],
                None,
                &format!("run {run} live"),
            );
            quit(tour);
        });

        // 2. Fixed cases, transition steps, and unavailable.
        for case in [
            "aquatic",
            "desert",
            "dusk",
            "night-sky",
            "custom",
            "transition",
            "unavailable",
        ] {
            capture_logs_on_all_threads(|trace| {
                let mut tour = open_tour(Some(case), |_| {});
                if case == "transition" {
                    for selector in [STEP_SECOND, STEP_DUPLICATE, STEP_OFF, STEP_FIRST] {
                        let mut visual = tour.visual();
                        click(&mut visual, selector);
                        drop(visual);
                        tour.cx.run_until_parked();
                        tour.redraw();
                    }
                }
                let allowed_slug = THEME_CASE_SLUGS.contains(&case).then_some(case);
                assert_log_privacy(
                    trace,
                    &[],
                    &all_fixtures,
                    allowed_slug,
                    &format!("run {run} {case}"),
                );
                quit(tour);
            });
        }
    }
}
