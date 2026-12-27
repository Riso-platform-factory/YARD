#[path = "support/contracts.rs"]
mod support;

use gpui::TestAppContext;
use serde_json::json;
use support::Fixture;

#[gpui::test]
fn two_quick_structured_edits_to_same_root_keep_both(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, r#"{"sample":{"folders":["one","two"]}}"#);
    f.open();
    f.click("settings-nav:app:sample");

    let gate = f
        .visual
        .update(|_, cx| yard_settings::hold_writes(cx))
        .expect("hold_writes must return a gate in tests");

    // Submit two edits to distinct items in the same `folders` list before either finishes writing.
    f.edit_with_keyboard("item:sample.folders:0", "alpha");
    f.edit_with_keyboard("item:sample.folders:1", "beta");

    // Neither write has touched disk yet while held.
    assert_eq!(f.json()["sample"]["folders"], json!(["one", "two"]));

    f.visual.update(|_, cx| gate.release(cx));
    f.draw();

    assert_eq!(
        f.json()["sample"]["folders"],
        json!(["alpha", "beta"]),
        "two quick structured edits to the same root must preserve both changes"
    );
}

#[gpui::test]
fn a_stale_completion_does_not_overwrite_a_newer_value(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, r#"{"sample":{"greeting":"initial"}}"#);
    f.open();
    f.click("settings-nav:app:sample");

    let gate = f
        .visual
        .update(|_, cx| yard_settings::hold_writes(cx))
        .expect("hold_writes must return a gate in tests");

    // Queue an edit that will be refused, followed immediately by a newer valid edit.
    f.edit_with_keyboard("field:sample.greeting", "REFUSED-old");
    f.edit_with_keyboard("field:sample.greeting", "newer-valid");

    // While held, the saved value is still "initial".
    assert_eq!(f.json()["sample"]["greeting"], "initial");
    f.visual.read(|cx| {
        assert_eq!(
            yard_settings::get::<support::Sample>(cx).greeting,
            "initial"
        )
    });

    f.visual.update(|_, cx| gate.release(cx));
    f.draw();

    assert_eq!(f.json()["sample"]["greeting"], "newer-valid");
    f.visual.read(|cx| {
        assert_eq!(
            yard_settings::get::<support::Sample>(cx).greeting,
            "newer-valid"
        )
    });
    let tree = f.tree();
    assert!(
        tree.nodes.iter().all(|(_, node)| node
            .description()
            .is_none_or(|d| !d.contains(support::GREETING_ERROR))),
        "a stale refusal completion must not show an error over the newer saved value"
    );
}

#[gpui::test]
fn a_refused_edit_shows_the_refusal_not_the_value(cx: &mut TestAppContext) {
    const REJECTED: &str = "REFUSED-secret-value-9f3c";

    let mut f = Fixture::new(cx, r#"{"sample":{"greeting":"saved"}}"#);
    f.open();
    f.click("settings-nav:app:sample");

    let gate = f
        .visual
        .update(|_, cx| yard_settings::hold_writes(cx))
        .expect("hold_writes must return a gate in tests");

    f.edit_with_keyboard("field:sample.greeting", REJECTED);

    // While waiting on disk, the unsaved value is never published.
    assert_eq!(f.json()["sample"]["greeting"], "saved");
    f.visual
        .read(|cx| assert_eq!(yard_settings::get::<support::Sample>(cx).greeting, "saved"));

    f.visual.update(|_, cx| gate.release(cx));
    f.draw();

    assert_eq!(f.json()["sample"]["greeting"], "saved");
    f.visual
        .read(|cx| assert_eq!(yard_settings::get::<support::Sample>(cx).greeting, "saved"));
    let tree = f.tree();
    assert!(
        tree.nodes.iter().any(|(_, node)| node
            .description()
            .is_some_and(|d| d.contains(support::GREETING_ERROR))),
        "refused edit must display the refusal message"
    );
    assert!(
        tree.nodes
            .iter()
            .all(|(_, node)| { node.description().is_none_or(|d| !d.contains(REJECTED)) }),
        "refusal description must not echo the rejected value"
    );
}
