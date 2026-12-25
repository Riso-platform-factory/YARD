//! Delivery tests for windows-forced-colors (#52) part A: the palette in the
//! snapshot `yard_ui/a11y_preferences` delivers, through a fake `GetSysColor`
//! so they run on every system.
//!
//! - startup with the flag on, off, or unknown;
//! - a change of palette with the flag still on (Aquatic to Dusk), a
//!   duplicate, a burst of wake signals for one change, the flag turned off;
//! - a failed or partial read (no palette, never a mix of old and new);
//! - nothing read per frame;
//! - `accessibility.high_contrast` `system`, `on`, and `off`, and a snapshot
//!   without a palette (what macOS and Linux deliver).
//!
//! Seams this file assumes (part A adds them; until then it does not compile):
//! - `yard_ui::forced_colors::{PaletteSource, SystemColorRole, SystemPalette,
//!   decode_colorref}` (see `crates/yard_ui/tests/forced_colors.rs`);
//! - `yard_ui::forced_colors::active_palette(cx: &App) ->
//!   Option<SystemPalette>`: the system palette in effect, `None` when
//!   `accessibility.high_contrast` is `off`, when no contrast theme is on,
//!   when it could not be read, and off Windows;
//! - `yard_ui::set_system_forced_colors_for_test(cx, impl PaletteSource +
//!   'static)` (with `test-support`): the fake `GetSysColor` the provider's
//!   reads use; installed before boot, it is read at startup. Without it, the
//!   test provider reads no palette (even on Windows), representing a
//!   macOS/Linux snapshot.
//!
//! Each call to the existing `set_system_a11y_preferences_for_test` stands for
//! one wake signal; see `forced_colors_support/mod.rs`. A delivery is counted
//! as one `a11y-apply` group, which `yard_ui` opens once per delivered change.
//! Part A maps nothing onto the theme, so these tests do not check the theme
//! while a palette is in effect; part B does.

mod forced_colors_support;

use forced_colors_support::*;
use gpui::TestAppContext;
use serde_json::json;
use yard_test::{TestApp, Trace, capture_trace};
use yard_ui::{
    active_theme,
    forced_colors::{SystemColorRole, SystemPalette, active_palette},
    set_system_a11y_read_error_for_test,
};

yard_test::install_before_main!();

fn boot(
    cx: &mut TestAppContext,
    policy: &str,
    high_contrast: Option<bool>,
    colors: &FakeColors,
) -> TestApp {
    cx.update(|cx| install(cx, high_contrast, colors));
    TestApp::builder()
        .settings(json!({
            "theme": {"mode": "dark"},
            "accessibility": {"high_contrast": policy},
        }))
        .boot(cx)
}

fn active(cx: &TestAppContext) -> Option<SystemPalette> {
    cx.read(active_palette)
}

fn count(trace: &Trace, name: &str) -> usize {
    trace
        .groups()
        .iter()
        .filter(|group| group.name == name)
        .count()
}

#[gpui::test]
fn the_palette_is_delivered_at_startup_when_a_contrast_theme_is_on(cx: &mut TestAppContext) {
    let colors = FakeColors::new(AQUATIC);
    let _app = boot(cx, "system", Some(true), &colors);
    assert_eq!(active(cx), Some(palette(AQUATIC)));
}

#[gpui::test]
fn no_palette_at_startup_without_a_contrast_theme(cx: &mut TestAppContext) {
    let colors = FakeColors::new(NORMAL);
    let _app = boot(cx, "system", Some(false), &colors);
    assert_eq!(active(cx), None);
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
}

#[gpui::test]
fn no_palette_when_the_contrast_flag_is_unknown(cx: &mut TestAppContext) {
    let colors = FakeColors::new(AQUATIC);
    let _app = boot(cx, "system", None, &colors);
    assert_eq!(active(cx), None);
}

#[gpui::test]
fn a_new_palette_with_the_flag_still_on_is_delivered_once(cx: &mut TestAppContext) {
    let colors = FakeColors::new(AQUATIC);
    let _app = boot(cx, "system", Some(true), &colors);

    colors.show(DUSK);
    capture_trace(|trace| {
        cx.update(|cx| notify(cx, Some(true)));
        cx.run_until_parked();
        assert_eq!(active(cx), Some(palette(DUSK)));
        assert_eq!(count(trace, "a11y-apply"), 1, "{:?}", trace.groups());
    });
}

#[gpui::test]
fn a_duplicate_is_not_delivered(cx: &mut TestAppContext) {
    let colors = FakeColors::new(AQUATIC);
    let _app = boot(cx, "system", Some(true), &colors);

    capture_trace(|trace| {
        cx.update(|cx| notify(cx, Some(true)));
        cx.run_until_parked();
        assert_eq!(active(cx), Some(palette(AQUATIC)));
        assert_eq!(count(trace, "a11y-apply"), 0, "{:?}", trace.groups());
        assert_eq!(count(trace, "color-snapshot"), 0, "{:?}", trace.groups());
    });
}

#[gpui::test]
fn a_burst_of_wake_signals_for_one_change_delivers_and_applies_once(cx: &mut TestAppContext) {
    let colors = FakeColors::new(AQUATIC);
    let _app = boot(cx, "system", Some(true), &colors);

    colors.show(DUSK);
    capture_trace(|trace| {
        // WM_SYSCOLORCHANGE, WM_SETTINGCHANGE, and ColorValuesChanged for one switch.
        for _ in 0..3 {
            cx.update(|cx| notify(cx, Some(true)));
        }
        cx.run_until_parked();
        assert_eq!(active(cx), Some(palette(DUSK)));
        assert_eq!(count(trace, "a11y-apply"), 1, "{:?}", trace.groups());
        assert!(
            count(trace, "color-snapshot") <= 1,
            "one rebuild at most: {:?}",
            trace.groups()
        );
    });
}

#[gpui::test]
fn turning_the_contrast_theme_off_delivers_no_palette(cx: &mut TestAppContext) {
    let colors = FakeColors::new(AQUATIC);
    let _app = boot(cx, "system", Some(true), &colors);

    // Windows answers with its normal colors once the contrast theme is off.
    colors.show(NORMAL);
    capture_trace(|trace| {
        cx.update(|cx| notify(cx, Some(false)));
        cx.run_until_parked();
        assert_eq!(active(cx), None);
        assert_eq!(count(trace, "a11y-apply"), 1, "{:?}", trace.groups());
    });
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));

    colors.show(AQUATIC);
    cx.update(|cx| notify(cx, Some(true)));
    assert_eq!(
        active(cx),
        Some(palette(AQUATIC)),
        "back on, delivered again"
    );
}

#[gpui::test]
fn a_partial_read_delivers_no_palette_and_never_a_mix(cx: &mut TestAppContext) {
    let colors = FakeColors::new(AQUATIC);
    let _app = boot(cx, "system", Some(true), &colors);

    // Dusk is on, but one role could not be read: neither Aquatic nor a mix.
    colors.show(DUSK);
    colors.fail(SystemColorRole::Hotlight, "fake partial read");
    cx.update(|cx| notify(cx, Some(true)));
    assert_eq!(active(cx), None);
    cx.read(|cx| assert_eq!(active_theme(cx), "Dark High Contrast"));

    colors.show(DUSK);
    cx.update(|cx| notify(cx, Some(true)));
    assert_eq!(
        active(cx),
        Some(palette(DUSK)),
        "the next full read recovers"
    );
}

#[gpui::test]
fn a_failed_read_delivers_no_palette(cx: &mut TestAppContext) {
    let colors = FakeColors::new(AQUATIC);
    let _app = boot(cx, "system", Some(true), &colors);

    colors.fail_all("fake failed read");
    cx.update(|cx| notify(cx, Some(true)));
    assert_eq!(active(cx), None);
    cx.read(|cx| assert_eq!(active_theme(cx), "Dark High Contrast"));

    colors.show(AQUATIC);
    cx.update(|cx| notify(cx, Some(true)));
    assert_eq!(active(cx), Some(palette(AQUATIC)));

    // A failure to read the preferences themselves drops the palette too.
    cx.update(|cx| set_system_a11y_read_error_for_test(cx, "fake preferences failure"));
    assert_eq!(active(cx), None);
}

#[gpui::test]
fn a_failure_at_startup_delivers_no_palette(cx: &mut TestAppContext) {
    let colors = FakeColors::new(AQUATIC);
    colors.fail(SystemColorRole::GrayText, "fake startup failure");
    let _app = boot(cx, "system", Some(true), &colors);
    assert_eq!(active(cx), None);
    cx.read(|cx| assert_eq!(active_theme(cx), "Dark High Contrast"));
}

#[gpui::test]
fn nothing_is_read_per_frame(cx: &mut TestAppContext) {
    let colors = FakeColors::new(AQUATIC);
    let app = boot(cx, "system", Some(true), &colors);
    let after_startup = colors.reads();
    assert!(after_startup > 0, "the palette is read at startup");

    for _ in 0..5 {
        app.draw(cx);
    }
    assert_eq!(
        colors.reads(),
        after_startup,
        "drawing read the system colors"
    );
    assert_eq!(active(cx), Some(palette(AQUATIC)));
}

#[gpui::test]
fn off_ignores_the_system_palette(cx: &mut TestAppContext) {
    let colors = FakeColors::new(AQUATIC);
    let app = boot(cx, "off", Some(true), &colors);
    assert_eq!(active(cx), None);
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));

    colors.show(DUSK);
    cx.update(|cx| notify(cx, Some(true)));
    assert_eq!(active(cx), None, "a change while off is ignored too");

    app.write_settings(
        cx,
        json!({"theme": {"mode": "dark"}, "accessibility": {"high_contrast": "system"}}),
    );
    assert_eq!(active(cx), Some(palette(DUSK)), "system follows it again");

    app.write_settings(
        cx,
        json!({"theme": {"mode": "dark"}, "accessibility": {"high_contrast": "off"}}),
    );
    assert_eq!(active(cx), None);
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
}

#[gpui::test]
fn system_uses_the_system_palette(cx: &mut TestAppContext) {
    let colors = FakeColors::new(DUSK);
    let _app = boot(cx, "system", Some(true), &colors);
    assert_eq!(active(cx), Some(palette(DUSK)));
}

#[gpui::test]
fn on_uses_the_system_palette_when_there_is_one(cx: &mut TestAppContext) {
    let colors = FakeColors::new(DUSK);
    let _app = boot(cx, "on", Some(true), &colors);
    assert_eq!(active(cx), Some(palette(DUSK)));

    colors.show(AQUATIC);
    cx.update(|cx| notify(cx, Some(true)));
    assert_eq!(active(cx), Some(palette(AQUATIC)));

    colors.show(NORMAL);
    cx.update(|cx| notify(cx, Some(false)));
    assert_eq!(active(cx), None);
    cx.read(|cx| assert_eq!(active_theme(cx), "Dark High Contrast"));
}

#[gpui::test]
fn on_without_a_system_palette_keeps_the_bundled_palette(cx: &mut TestAppContext) {
    let colors = FakeColors::new(NORMAL);
    let _app = boot(cx, "on", Some(false), &colors);
    assert_eq!(active(cx), None);
    cx.read(|cx| assert_eq!(active_theme(cx), "Dark High Contrast"));

    colors.show(AQUATIC);
    colors.fail(SystemColorRole::Window, "fake failed read");
    cx.update(|cx| notify(cx, Some(true)));
    assert_eq!(active(cx), None, "a contrast theme that cannot be read");
    cx.read(|cx| assert_eq!(active_theme(cx), "Dark High Contrast"));
}

/// macOS (Increase Contrast) and Linux (the portal) deliver a preference and
/// no palette: with no palette source, behaviour is today's.
#[gpui::test]
fn a_snapshot_without_a_palette_keeps_todays_behaviour(cx: &mut TestAppContext) {
    cx.update(|cx| notify(cx, Some(true)));
    let app = TestApp::builder()
        .settings(json!({"theme": {"mode": "dark"}}))
        .boot(cx);
    assert_eq!(active(cx), None);
    cx.read(|cx| assert_eq!(active_theme(cx), "Dark High Contrast"));

    app.write_settings(
        cx,
        json!({"theme": {"mode": "dark"}, "accessibility": {"high_contrast": "on"}}),
    );
    cx.update(|cx| notify(cx, Some(false)));
    assert_eq!(active(cx), None);
    cx.read(|cx| assert_eq!(active_theme(cx), "Dark High Contrast"));

    cx.update(|cx| notify(cx, Some(true)));
    app.write_settings(
        cx,
        json!({"theme": {"mode": "dark"}, "accessibility": {"high_contrast": "off"}}),
    );
    assert_eq!(active(cx), None);
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
}
