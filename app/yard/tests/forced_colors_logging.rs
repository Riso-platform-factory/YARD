//! Logging tests for windows-forced-colors (#52) part A: the palette read
//! inside the existing `a11y-preferences{source}` group with fixed fields
//! only, one `WARN` per kind of failure, and no color value, Windows theme
//! name, or setting path in any line.
//!
//! Seams this file assumes (part A adds them; until then it does not compile):
//! - `yard_ui::forced_colors::{PaletteSource, SystemColorRole, SystemPalette,
//!   decode_colorref}` (see `crates/yard_ui/tests/forced_colors.rs`);
//! - `yard_ui::set_system_forced_colors_for_test(cx, impl PaletteSource +
//!   'static)` (with `test-support`), the fake `GetSysColor`.
//!
//! What the logging must look like:
//! - every pass of the reader (the startup read, and each notification, here
//!   each call to the existing `set_system_a11y_preferences_for_test`) logs
//!   one `DEBUG` line inside the `a11y-preferences` group, whose fields are
//!   exactly `trigger` (`startup` or `notification`), `available` (a palette
//!   was read), and `changed` (it differs from the one delivered before);
//! - a failed read is a handled problem: one `WARN` in the diagnostic log per
//!   kind of failure for the life of the provider, naming the fake's cause
//!   text, and a trace line naming it every time it happens; never an `ERROR`;
//! - no line, group field, or diagnostic record carries a color of the
//!   palette, as `#rrggbb`, `0xrrggbb`, `rgba(..)`, a `COLORREF` in hex or
//!   decimal, or a channel as a float. Sixteen distinctive sentinel colors are
//!   planted to prove it.
//!
//! The captures are on the calling thread (`capture_logs`), which shares a
//! binary safely; run these 20 times once the code exists.

mod forced_colors_support;

use forced_colors_support::*;
use gpui::TestAppContext;
use serde_json::json;
use std::collections::{BTreeSet, HashMap};
use yard_test::{TestApp, Trace, TraceLine, capture_logs};
use yard_ui::forced_colors::SystemColorRole;

yard_test::install_before_main!();

const SENTINEL_A: Roles = [
    0x1A2B3C, 0x4D5E6F, 0x7A8B9E, 0xA1B2C4, 0xD4E5F7, 0x2E1D0C, 0x5F4E3D, 0x8E7D6C,
];
const SENTINEL_B: Roles = [
    0x13579B, 0x2468AC, 0x3B5D7F, 0x6A4C2E, 0x9D8F71, 0xC1A3E5, 0xE7C9AB, 0x0F2D4B,
];

fn boot(cx: &mut TestAppContext, colors: &FakeColors) -> TestApp {
    cx.update(|cx| install(cx, Some(true), colors));
    TestApp::builder()
        .settings(json!({"theme": {"mode": "dark"}}))
        .boot(cx)
}

fn field<'a>(line: &'a TraceLine, key: &str) -> &'a str {
    line.fields
        .get(key)
        .map(|value| value.trim_matches('"'))
        .unwrap_or_else(|| panic!("{key} missing in {line:?}"))
}

/// The palette read lines, checked for their group, level, and fixed fields.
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
            "the palette read belongs to the preference read: {line:?}"
        );
        assert_eq!(line.level, tracing::Level::DEBUG, "{line:?}");
        assert_eq!(
            line.fields
                .keys()
                .map(String::as_str)
                .collect::<BTreeSet<_>>(),
            BTreeSet::from(["available", "changed", "trigger"]),
            "fixed fields only: {line:?}"
        );
        assert!(
            matches!(field(line, "trigger"), "startup" | "notification"),
            "{line:?}"
        );
    }
    reads
}

fn summary(line: &TraceLine) -> (&str, &str, &str) {
    (
        field(line, "trigger"),
        field(line, "available"),
        field(line, "changed"),
    )
}

/// Runs one notification and returns the one palette read line it logged.
fn notified(cx: &mut TestAppContext, trace: &Trace, high_contrast: Option<bool>) -> TraceLine {
    let before = palette_reads(trace).len();
    cx.update(|cx| notify(cx, high_contrast));
    cx.run_until_parked();
    let reads = palette_reads(trace);
    assert_eq!(reads.len(), before + 1, "one palette read line per pass");
    reads.last().cloned().unwrap()
}

#[gpui::test]
fn the_palette_read_logs_fixed_fields_inside_the_preference_read(cx: &mut TestAppContext) {
    let colors = FakeColors::new(SENTINEL_A);
    let _app = capture_logs(|trace| {
        let app = boot(cx, &colors);
        let startup: Vec<TraceLine> = palette_reads(trace)
            .into_iter()
            .filter(|line| field(line, "trigger") == "startup")
            .collect();
        assert_eq!(startup.len(), 1, "{:?}", trace.lines());
        assert_eq!(summary(&startup[0]), ("startup", "true", "true"));

        let duplicate = notified(cx, trace, Some(true));
        assert_eq!(summary(&duplicate), ("notification", "true", "false"));

        colors.show(SENTINEL_B);
        let switched = notified(cx, trace, Some(true));
        assert_eq!(summary(&switched), ("notification", "true", "true"));

        colors.show(NORMAL);
        let off = notified(cx, trace, Some(false));
        assert_eq!(summary(&off), ("notification", "false", "true"));
        let still_off = notified(cx, trace, Some(false));
        assert_eq!(summary(&still_off), ("notification", "false", "false"));
        trace.assert_no_errors();
        app
    });
}

fn warnings(trace: &Trace, cause: &str) -> usize {
    trace
        .records()
        .iter()
        .filter(|record| {
            record.target.starts_with("yard_ui::")
                && record.level == log::Level::Warn
                && record.message.contains(cause)
        })
        .count()
}

fn traced(trace: &Trace, cause: &str) -> usize {
    trace
        .lines()
        .iter()
        .filter(|line| {
            line.message.contains(cause) || line.fields.values().any(|value| value.contains(cause))
        })
        .count()
}

#[gpui::test]
fn a_failed_read_warns_once_per_kind_and_is_traced_every_time(cx: &mut TestAppContext) {
    let fault = "fake hotlight read failure";
    let other_fault = "fake gray text read failure";
    let colors = FakeColors::new(AQUATIC);
    let _app = boot(cx, &colors);

    capture_logs(|trace| {
        colors.fail(SystemColorRole::Hotlight, fault);
        for _ in 0..3 {
            let read = notified(cx, trace, Some(true));
            assert_eq!(field(&read, "available"), "false", "{read:?}");
        }
        colors.show(AQUATIC);
        let recovered = notified(cx, trace, Some(true));
        assert_eq!(summary(&recovered), ("notification", "true", "true"));
        colors.fail(SystemColorRole::Hotlight, fault);
        notified(cx, trace, Some(true));

        colors.show(AQUATIC);
        colors.fail(SystemColorRole::GrayText, other_fault);
        for _ in 0..2 {
            notified(cx, trace, Some(true));
        }

        assert_eq!(warnings(trace, fault), 1, "{:?}", trace.records());
        assert_eq!(warnings(trace, other_fault), 1, "{:?}", trace.records());
        assert!(traced(trace, fault) >= 4, "{:?}", trace.lines());
        assert!(traced(trace, other_fault) >= 2, "{:?}", trace.lines());
        trace.assert_no_errors();
    });
}

/// Every way a sentinel color could be written: `rrggbb` (covers `#rrggbb`,
/// `0xrrggbb`, and `rgba(0xrrggbbff)`), the `COLORREF` in hex and decimal, the
/// RGB value in decimal, and each channel as a float.
fn forms(rgb: u32) -> Vec<String> {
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

/// Everything captured, as lowercase text.
fn everything(trace: &Trace) -> Vec<String> {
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

/// What the accessibility preferences log: the lines inside their groups,
/// those groups' fields, and their diagnostic records.
fn preference_text(trace: &Trace) -> Vec<String> {
    let groups = trace.groups();
    let parents: HashMap<u64, (String, Option<u64>)> = groups
        .iter()
        .map(|group| (group.id, (group.name.clone(), group.parent)))
        .collect();
    let in_preferences = |mut id: Option<u64>| {
        while let Some((name, parent)) = id.and_then(|id| parents.get(&id)) {
            if name.starts_with("a11y-") {
                return true;
            }
            id = *parent;
        }
        false
    };
    let group_fields = groups
        .iter()
        .filter(|group| group.name.starts_with("a11y-"))
        .map(|group| format!("{:?}", group.fields));
    let lines = trace
        .lines()
        .into_iter()
        .filter(|line| {
            in_preferences(line.group)
                || line.target.contains("a11y_preferences")
                || line.target.contains("forced_colors")
        })
        .map(|line| format!("{} {:?}", line.message, line.fields));
    let records = trace
        .records()
        .into_iter()
        .filter(|record| {
            record.target.contains("a11y_preferences") || record.target.contains("forced_colors")
        })
        .map(|record| record.message);
    group_fields
        .chain(lines)
        .chain(records)
        .map(|text| text.to_lowercase())
        .collect()
}

#[gpui::test]
fn no_line_carries_a_color_a_theme_name_or_a_setting_path(cx: &mut TestAppContext) {
    let colors = FakeColors::new(SENTINEL_A);
    let (everything, preferences) = capture_logs(|trace| {
        let app = boot(cx, &colors);
        cx.update(|cx| notify(cx, Some(true)));
        colors.show(SENTINEL_B);
        for _ in 0..3 {
            cx.update(|cx| notify(cx, Some(true)));
        }
        colors.fail(SystemColorRole::Highlight, "fake highlight read failure");
        cx.update(|cx| notify(cx, Some(true)));
        colors.show(SENTINEL_A);
        cx.update(|cx| notify(cx, Some(true)));
        app.write_settings(
            cx,
            json!({"theme": {"mode": "dark"}, "accessibility": {"high_contrast": "off"}}),
        );
        app.write_settings(
            cx,
            json!({"theme": {"mode": "dark"}, "accessibility": {"high_contrast": "on"}}),
        );
        colors.show(SENTINEL_B);
        cx.update(|cx| notify(cx, Some(false)));
        app.draw(cx);
        assert!(
            palette_reads(trace).len() >= 8,
            "the palette reads were logged: {:?}",
            trace.lines()
        );
        (everything(trace), preference_text(trace))
    });

    let mut leaks = Vec::new();
    for rgb in SENTINEL_A.into_iter().chain(SENTINEL_B) {
        for form in forms(rgb) {
            leaks.extend(
                everything
                    .iter()
                    .filter(|text| text.contains(&form))
                    .map(|text| format!("color {rgb:06x} as {form}: {text}")),
            );
        }
    }
    let names_and_paths = [
        "aquatic",
        "desert",
        "dusk",
        "night sky",
        "nightsky",
        "high contrast #",
        "accessibility.high_contrast",
        "control panel",
        "hkey_",
        "hkcu",
        ".theme",
        "ease of access themes",
    ];
    for needle in names_and_paths {
        leaks.extend(
            preferences
                .iter()
                .filter(|text| text.contains(needle))
                .map(|text| format!("{needle}: {text}")),
        );
    }
    assert!(leaks.is_empty(), "{}", leaks.join("\n"));
}
