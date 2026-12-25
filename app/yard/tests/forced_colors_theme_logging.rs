//! Logging tests for windows-forced-colors (#52) part B: the existing
//! `a11y-apply` and `color-snapshot` groups record the overlay with fixed
//! fields (`forced_colors = true|false`), and no line, group field, or
//! diagnostic record leaks any color value, Windows contrast theme name, or
//! setting/registry path.
//!
//! Seams this file assumes (part B adds the `forced_colors` field to the
//! existing `a11y-apply` and `color-snapshot` spans):
//! - `a11y-apply` span includes the fixed boolean field `forced_colors`
//!   (`"true"` when the system palette overlay is active, `"false"` otherwise),
//!   alongside `high_contrast`, `reduce_motion`, and `text_scale`;
//! - `color-snapshot` span includes the fixed boolean field `forced_colors`
//!   (`"true"` when the system palette overlay is applied, `"false"` otherwise).
//!
//! Uses `capture_logs_on_all_threads` guarded by one shared binary-wide lock
//! (`TEST_LOCK`), matching YARD's all-thread capture pattern; run 20 times once
//! part B is implemented.

mod forced_colors_support;

use forced_colors_support::*;
use gpui::TestAppContext;
use serde_json::json;
use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard},
};
use yard_test::{TestApp, Trace, TraceGroup, capture_logs_on_all_threads};
use yard_ui::forced_colors::SystemColorRole;

yard_test::install_before_main!();

static TEST_LOCK: Mutex<()> = Mutex::new(());

fn lock_capture() -> MutexGuard<'static, ()> {
    TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

const SENTINEL_A: Roles = [
    0x1A2B3C, 0x4D5E6F, 0x7A8B9E, 0xA1B2C4, 0xD4E5F7, 0x2E1D0C, 0x5F4E3D, 0x8E7D6C,
];
const SENTINEL_B: Roles = [
    0x13579B, 0x2468AC, 0x3B5D7F, 0x6A4C2E, 0x9D8F71, 0xC1A3E5, 0xE7C9AB, 0x0F2D4B,
];

fn groups_named(trace: &Trace, name: &str) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.name == name)
        .collect()
}

fn forced_colors_field(group: &TraceGroup) -> &str {
    group
        .fields
        .get("forced_colors")
        .map(|value| value.trim_matches('"'))
        .unwrap_or_else(|| panic!("missing forced_colors field on {group:?}"))
}

fn color_forms(rgb: u32) -> Vec<String> {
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

fn overlay_and_preference_text(trace: &Trace) -> Vec<String> {
    let groups = trace.groups();
    let parents: HashMap<u64, (String, Option<u64>)> = groups
        .iter()
        .map(|group| (group.id, (group.name.clone(), group.parent)))
        .collect();
    let in_scope = |mut id: Option<u64>| {
        while let Some((name, parent)) = id.and_then(|id| parents.get(&id)) {
            if name.starts_with("a11y-") || name == "color-snapshot" {
                return true;
            }
            id = *parent;
        }
        false
    };
    let group_fields = groups
        .iter()
        .filter(|group| group.name.starts_with("a11y-") || group.name == "color-snapshot")
        .map(|group| format!("{} {:?}", group.name, group.fields));
    let lines = trace
        .lines()
        .into_iter()
        .filter(|line| {
            in_scope(line.group)
                || line.target.contains("a11y_preferences")
                || line.target.contains("forced_colors")
                || line.target.contains("colors")
        })
        .map(|line| format!("{} {:?}", line.message, line.fields));
    let records = trace
        .records()
        .into_iter()
        .filter(|record| {
            record.target.contains("a11y_preferences")
                || record.target.contains("forced_colors")
                || record.target.contains("colors")
        })
        .map(|record| record.message);
    group_fields
        .chain(lines)
        .chain(records)
        .map(|text| text.to_lowercase())
        .collect()
}

#[gpui::test]
fn a11y_apply_and_color_snapshot_record_forced_colors_on_transitions_and_skip_duplicates(
    cx: &mut TestAppContext,
) {
    let _guard = lock_capture();
    let colors = FakeColors::new(SENTINEL_A);

    let app = capture_logs_on_all_threads(|trace| {
        cx.update(|cx| install(cx, Some(true), &colors));
        let app = TestApp::builder()
            .settings(json!({
                "theme": {"mode": "dark"},
                "accessibility": {"high_contrast": "system"},
            }))
            .boot(cx);

        let applies = groups_named(trace, "a11y-apply");
        let last_apply = applies.last().expect("startup a11y-apply");
        assert_eq!(forced_colors_field(last_apply), "true", "{last_apply:?}");
        assert_eq!(
            last_apply.fields.get("high_contrast").map(String::as_str),
            Some("true"),
            "{last_apply:?}"
        );
        let snapshots = groups_named(trace, "color-snapshot");
        let last_snapshot = snapshots.last().expect("startup color-snapshot");
        assert_eq!(
            forced_colors_field(last_snapshot),
            "true",
            "{last_snapshot:?}"
        );
        trace.assert_no_errors();
        app
    });

    // Live switch SENTINEL_A -> SENTINEL_B with flag still on: one apply, one snapshot, both true.
    colors.show(SENTINEL_B);
    capture_logs_on_all_threads(|trace| {
        cx.update(|cx| notify(cx, Some(true)));
        cx.run_until_parked();
        let applies = groups_named(trace, "a11y-apply");
        let snapshots = groups_named(trace, "color-snapshot");
        assert_eq!(applies.len(), 1, "{applies:?}");
        assert_eq!(snapshots.len(), 1, "{snapshots:?}");
        assert_eq!(forced_colors_field(&applies[0]), "true", "{applies:?}");
        assert_eq!(forced_colors_field(&snapshots[0]), "true", "{snapshots:?}");
        trace.assert_no_errors();
    });

    // Duplicate notification: zero applies, zero snapshots.
    capture_logs_on_all_threads(|trace| {
        cx.update(|cx| notify(cx, Some(true)));
        cx.run_until_parked();
        assert!(groups_named(trace, "a11y-apply").is_empty());
        assert!(groups_named(trace, "color-snapshot").is_empty());
        trace.assert_no_errors();
    });

    // Turning system contrast off: one apply and one snapshot, both forced_colors = false.
    colors.show(NORMAL);
    capture_logs_on_all_threads(|trace| {
        cx.update(|cx| notify(cx, Some(false)));
        cx.run_until_parked();
        let applies = groups_named(trace, "a11y-apply");
        let snapshots = groups_named(trace, "color-snapshot");
        assert_eq!(applies.len(), 1, "{applies:?}");
        assert_eq!(snapshots.len(), 1, "{snapshots:?}");
        assert_eq!(forced_colors_field(&applies[0]), "false", "{applies:?}");
        assert_eq!(forced_colors_field(&snapshots[0]), "false", "{snapshots:?}");
        trace.assert_no_errors();
    });

    // Turning back on, then disabling via accessibility.high_contrast = "off": logs forced_colors = false.
    colors.show(SENTINEL_A);
    cx.update(|cx| notify(cx, Some(true)));
    cx.run_until_parked();
    capture_logs_on_all_threads(|trace| {
        app.write_settings(
            cx,
            json!({
                "theme": {"mode": "dark"},
                "accessibility": {"high_contrast": "off"},
            }),
        );
        let applies = groups_named(trace, "a11y-apply");
        let snapshots = groups_named(trace, "color-snapshot");
        assert_eq!(applies.len(), 1, "{applies:?}");
        assert_eq!(snapshots.len(), 1, "{snapshots:?}");
        assert_eq!(forced_colors_field(&applies[0]), "false", "{applies:?}");
        assert_eq!(forced_colors_field(&snapshots[0]), "false", "{snapshots:?}");
        trace.assert_no_errors();
    });
}

#[gpui::test]
fn no_palette_logs_forced_colors_false_even_when_high_contrast_is_on(cx: &mut TestAppContext) {
    let _guard = lock_capture();
    capture_logs_on_all_threads(|trace| {
        cx.update(|cx| notify(cx, Some(true)));
        let _app = TestApp::builder()
            .settings(json!({
                "theme": {"mode": "dark"},
                "accessibility": {"high_contrast": "system"},
            }))
            .boot(cx);

        let applies = groups_named(trace, "a11y-apply");
        let last_apply = applies.last().expect("startup a11y-apply");
        assert_eq!(
            last_apply.fields.get("high_contrast").map(String::as_str),
            Some("true"),
            "{last_apply:?}"
        );
        assert_eq!(forced_colors_field(last_apply), "false", "{last_apply:?}");

        let snapshots = groups_named(trace, "color-snapshot");
        let last_snapshot = snapshots.last().expect("startup color-snapshot");
        assert_eq!(
            forced_colors_field(last_snapshot),
            "false",
            "{last_snapshot:?}"
        );
        trace.assert_no_errors();
    });
}

#[gpui::test]
fn no_overlay_log_line_carries_a_color_a_theme_name_or_a_setting_path(cx: &mut TestAppContext) {
    let _guard = lock_capture();
    let colors = FakeColors::new(SENTINEL_A);
    let custom_hexes = ["12e4b7", "7f3c91", "c4519a"];

    let (all_text, scoped_text) = capture_logs_on_all_threads(|trace| {
        cx.update(|cx| install(cx, Some(true), &colors));
        let app = TestApp::builder()
            .settings(json!({
                "theme": {
                    "mode": "dark",
                    "color_customizations": {
                        "background": "#12e4b7",
                        "text": "#7f3c91",
                        "border": "#c4519a",
                    },
                },
                "accessibility": {"high_contrast": "system"},
            }))
            .boot(cx);

        colors.show(SENTINEL_B);
        cx.update(|cx| notify(cx, Some(true)));
        cx.update(|cx| notify(cx, Some(true)));

        colors.fail(SystemColorRole::Hotlight, "fake overlay read failure");
        cx.update(|cx| notify(cx, Some(true)));

        colors.show(SENTINEL_A);
        cx.update(|cx| notify(cx, Some(true)));

        app.write_settings(
            cx,
            json!({
                "theme": {
                    "mode": "dark",
                    "color_customizations": {
                        "background": "#12e4b7",
                        "text": "#7f3c91",
                        "border": "#c4519a",
                    },
                },
                "accessibility": {"high_contrast": "off"},
            }),
        );
        app.write_settings(
            cx,
            json!({
                "theme": {
                    "mode": "dark",
                    "color_customizations": {
                        "background": "#12e4b7",
                        "text": "#7f3c91",
                        "border": "#c4519a",
                    },
                },
                "accessibility": {"high_contrast": "system"},
            }),
        );
        colors.show(NORMAL);
        cx.update(|cx| notify(cx, Some(false)));
        app.draw(cx);

        let applies = groups_named(trace, "a11y-apply");
        let snapshots = groups_named(trace, "color-snapshot");
        assert!(
            applies.iter().any(|g| forced_colors_field(g) == "true")
                && applies.iter().any(|g| forced_colors_field(g) == "false"),
            "expected both true and false a11y-apply groups: {applies:?}"
        );
        assert!(
            snapshots.iter().any(|g| forced_colors_field(g) == "true")
                && snapshots.iter().any(|g| forced_colors_field(g) == "false"),
            "expected both true and false color-snapshot groups: {snapshots:?}"
        );
        trace.assert_no_errors();

        (everything(trace), overlay_and_preference_text(trace))
    });

    let mut leaks = Vec::new();
    for rgb in SENTINEL_A.into_iter().chain(SENTINEL_B) {
        for form in color_forms(rgb) {
            leaks.extend(
                all_text
                    .iter()
                    .filter(|text| text.contains(&form))
                    .map(|text| format!("color {rgb:06x} as {form}: {text}")),
            );
        }
    }
    for hex in custom_hexes {
        leaks.extend(
            all_text
                .iter()
                .filter(|text| text.contains(hex))
                .map(|text| format!("customization #{hex}: {text}")),
        );
    }
    let forbidden_names_and_paths = [
        "aquatic",
        "desert",
        "dusk",
        "night sky",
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
    for needle in forbidden_names_and_paths {
        leaks.extend(
            scoped_text
                .iter()
                .filter(|text| text.contains(needle))
                .map(|text| format!("{needle}: {text}")),
        );
    }
    assert!(leaks.is_empty(), "{}", leaks.join("\n"));
}
