#[path = "support/contracts.rs"]
mod support;

use gpui::{Role, TestAppContext, accesskit::TreeUpdate};
use std::{fs, time::Duration};
use support::Fixture;

const RESET_FILE: &str = "settings-file-reset";
const CONFIRM_RESET: &str = "settings-file-reset-confirm";
const READ_ERROR: &str = "Could not read settings.json.";
const BACKUP_SENTENCE: &str = "The current file is kept as a backup beside it.";

fn has_field_error(tree: &TreeUpdate, needle: &str) -> bool {
    tree.nodes
        .iter()
        .filter(|(_, node)| matches!(node.role(), Role::TextInput | Role::Label))
        .any(|(_, node)| {
            node.label().is_some_and(|s| s.contains(needle))
                || node.value().is_some_and(|s| s.contains(needle))
                || node.description().is_some_and(|s| s.contains(needle))
        })
}

#[gpui::test]
fn field_read_error_clears_after_file_is_fixed_on_disk(cx: &mut TestAppContext) {
    let mut f = Fixture::with(cx, "{\n  \"a\": ?\n}", yard_settings::watch);
    f.open();
    f.click("settings-nav:app:sample");

    f.edit_with_keyboard("field:sample.greeting", "changed");
    let before_tree = f.tree();
    assert!(
        has_field_error(&before_tree, READ_ERROR),
        "expected field error {READ_ERROR:?} after refused edit on broken file; tree={before_tree:?}"
    );

    fs::write(&f.path, "{}").unwrap();
    f.visual.executor().advance_clock(Duration::from_secs(1));
    f.visual.run_until_parked();
    f.draw();

    let after_tree = f.tree();
    assert!(
        !has_field_error(&after_tree, READ_ERROR),
        "stale field error {READ_ERROR:?} stayed after file was fixed on disk; tree={after_tree:?}"
    );
}

#[gpui::test]
fn field_read_error_clears_after_reset_file_confirm(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, "{\n  \"a\": ?\n}");
    f.open();
    f.click("settings-nav:app:sample");

    f.edit_with_keyboard("field:sample.greeting", "changed");
    let before_tree = f.tree();
    assert!(
        has_field_error(&before_tree, READ_ERROR),
        "expected field error {READ_ERROR:?} after refused edit on broken file; tree={before_tree:?}"
    );

    f.click(RESET_FILE);
    f.click(CONFIRM_RESET);

    let after_tree = f.tree();
    assert!(
        !has_field_error(&after_tree, READ_ERROR),
        "stale field error {READ_ERROR:?} stayed after Reset file -> Confirm reset; tree={after_tree:?}"
    );
}

#[gpui::test]
fn backup_sentence_is_exposed_in_accessibility_tree_after_reset_file(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, "{\n  \"a\": ?\n}");
    f.open();
    f.click(RESET_FILE);

    let tree = f.tree();
    let has_sentence_node = tree.nodes.iter().any(|(_, node)| {
        node.label() == Some(BACKUP_SENTENCE) || node.value() == Some(BACKUP_SENTENCE)
    });
    let confirm_has_description = tree.nodes.iter().any(|(_, node)| {
        node.role() == Role::Button
            && node.label() == Some("Confirm reset")
            && node.description() == Some(BACKUP_SENTENCE)
    });
    assert!(
        has_sentence_node || confirm_has_description,
        "expected {BACKUP_SENTENCE:?} as a node label/value or Confirm reset description; tree={tree:?}"
    );
}
