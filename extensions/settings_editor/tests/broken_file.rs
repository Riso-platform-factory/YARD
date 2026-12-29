#[path = "support/contracts.rs"]
mod support;

use gpui::{
    Role, TestAppContext,
    accesskit::{Live, TreeUpdate},
};
use serde_json::{Map, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use support::Fixture;
use yard_shell::{ExternalOpenCall, take_external_open_calls};

const CALLOUT: &str = "settings-file-problem";
const OPEN_FILE: &str = "settings-file-open";
const RESET_FILE: &str = "settings-file-reset";
const CONFIRM_RESET: &str = "settings-file-reset-confirm";
const CANCEL_RESET: &str = "settings-file-reset-cancel";
const ALL_IDS: [&str; 5] = [CALLOUT, OPEN_FILE, RESET_FILE, CONFIRM_RESET, CANCEL_RESET];

fn canonical(path: &Path) -> PathBuf {
    let canonical = fs::canonicalize(path).unwrap();
    #[cfg(windows)]
    let canonical = PathBuf::from(canonical.to_str().unwrap().trim_start_matches(r"\\?\"));
    canonical
}

fn drain(f: &mut Fixture) -> Vec<TreeUpdate> {
    f.visual.update(yard_ui::debug_take_production_a11y_updates)
}

fn polite_texts(frames: &[TreeUpdate]) -> Vec<String> {
    frames
        .iter()
        .flat_map(|t| &t.nodes)
        .filter(|(_, n)| n.live() == Some(Live::Polite))
        .map(|(_, n)| n.label().or(n.value()).unwrap_or_default().to_owned())
        .collect()
}

fn assert_none_present(f: &mut Fixture) {
    for id in ALL_IDS {
        assert!(
            f.visual.debug_bounds(id).is_none(),
            "expected {id} to be absent"
        );
    }
}

#[gpui::test]
fn valid_settings_file_hides_all_broken_file_controls(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, r#"{"sample": {"greeting": "ok"}}"#);
    f.open();
    assert_none_present(&mut f);
    f.click("settings-nav:app:sample");
    assert_none_present(&mut f);
}

#[gpui::test]
fn broken_file_shows_callout_on_every_section_with_position_and_accessible_names(
    cx: &mut TestAppContext,
) {
    let broken = "{\n  \"a\": ?\n}";
    let mut f = Fixture::new(cx, broken);
    f.open();

    for section in [None, Some("settings-nav:app:sample")] {
        if let Some(nav) = section {
            f.click(nav);
        }
        assert!(f.visual.debug_bounds(CALLOUT).is_some());
        assert!(f.visual.debug_bounds(OPEN_FILE).is_some());
        assert!(f.visual.debug_bounds(RESET_FILE).is_some());
        assert!(f.visual.debug_bounds(CONFIRM_RESET).is_none());
        assert!(f.visual.debug_bounds(CANCEL_RESET).is_none());

        let tree = f.tree();
        let group = support::named(&tree, "settings.json has an error");
        assert_eq!(group.role(), Role::Group);
        let description = group
            .description()
            .expect("callout description includes line and column");
        assert!(
            description.contains('2') && description.contains('8'),
            "expected line 2 and column 8 in callout description: {description:?}"
        );
        let _ = support::control_id(&tree, "Open file", Role::Button);
        let _ = support::control_id(&tree, "Reset file", Role::Button);
    }
}

#[gpui::test]
fn open_file_button_hands_settings_path_to_shell(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, "{\n  \"a\": ?\n}");
    f.open();
    f.click(OPEN_FILE);
    assert_eq!(
        f.visual.read(take_external_open_calls),
        vec![ExternalOpenCall::Open(canonical(&f.path))]
    );
}

#[gpui::test]
fn reset_file_requires_confirmation_and_cancel_leaves_file_unchanged(cx: &mut TestAppContext) {
    let broken = "{\n  \"a\": ?\n}";
    let mut f = Fixture::new(cx, broken);
    let before = f.bytes();
    f.open();

    f.click(RESET_FILE);
    assert_eq!(f.bytes(), before);
    assert!(f.visual.debug_bounds(CONFIRM_RESET).is_some());
    assert!(f.visual.debug_bounds(CANCEL_RESET).is_some());

    let tree = f.tree();
    let _ = support::control_id(&tree, "Confirm reset", Role::Button);
    let _ = support::control_id(&tree, "Cancel", Role::Button);

    f.click(CANCEL_RESET);
    assert_eq!(f.bytes(), before);
    assert!(f.visual.debug_bounds(CONFIRM_RESET).is_none());
    assert!(f.visual.debug_bounds(CANCEL_RESET).is_none());
    assert!(f.visual.debug_bounds(CALLOUT).is_some());
    assert!(!f.path.parent().unwrap().join("settings.json.bak").exists());
}

#[gpui::test]
fn confirm_reset_backs_up_empties_file_announces_backup_and_focuses_selected_section(
    cx: &mut TestAppContext,
) {
    let broken = "{\n  \"a\": ?\n}";
    let mut f = Fixture::new(cx, broken);
    let before = f.bytes();
    f.open();
    f.click("settings-nav:app:sample");
    drain(&mut f);

    f.click(RESET_FILE);
    f.click(CONFIRM_RESET);

    assert_eq!(f.json(), Value::Object(Map::new()));
    let backup = f.path.parent().unwrap().join("settings.json.bak");
    assert_eq!(fs::read(&backup).unwrap(), before);
    assert_none_present(&mut f);

    let frames = drain(&mut f);
    let announcements = polite_texts(&frames);
    assert!(
        announcements
            .iter()
            .any(|text| text.contains("settings.json.bak")),
        "expected a polite announcement containing settings.json.bak, got: {announcements:?}"
    );
    support::assert_native_focus(&mut f, "settings-nav:app:sample");
}

#[gpui::test]
fn invalid_utf8_file_shows_callout_with_error_title(cx: &mut TestAppContext) {
    let mut f = Fixture::with(cx, "{}", yard_settings::watch);
    f.open();
    assert_none_present(&mut f);

    fs::write(&f.path, b"\xff\xfe").unwrap();
    f.visual.executor().advance_clock(Duration::from_secs(1));
    f.visual.run_until_parked();
    f.draw();
    assert!(f.visual.debug_bounds(CALLOUT).is_some());
    let tree = f.tree();
    let group = support::named(&tree, "settings.json has an error");
    assert_eq!(group.role(), Role::Group);
}

#[gpui::test]
fn callout_tracks_file_fixed_and_broken_on_disk_while_open(cx: &mut TestAppContext) {
    let mut f = Fixture::with(cx, "{\n  \"a\": ?\n}", yard_settings::watch);
    f.open();
    assert!(f.visual.debug_bounds(CALLOUT).is_some());

    // Fixed on disk while the page is open.
    fs::write(&f.path, r#"{"sample": {"greeting": "fixed"}}"#).unwrap();
    f.visual.executor().advance_clock(Duration::from_secs(1));
    f.visual.run_until_parked();
    f.draw();
    assert_none_present(&mut f);

    // Broken on disk while the page is open.
    fs::write(&f.path, "{\n  \"a\": 1,\n  \"b\": ?\n}").unwrap();
    f.visual.executor().advance_clock(Duration::from_secs(1));
    f.visual.run_until_parked();
    f.draw();
    assert!(f.visual.debug_bounds(CALLOUT).is_some());
    let tree = f.tree();
    let group = support::named(&tree, "settings.json has an error");
    let description = group
        .description()
        .expect("callout description includes line and column");
    assert!(
        description.contains('3') && description.contains('8'),
        "expected line 3 and column 8 in callout description: {description:?}"
    );
}
