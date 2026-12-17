#[path = "support/contracts.rs"]
mod support;
use gpui::{
    TestAppContext,
    accesskit::{Live, NodeId, TreeUpdate},
};
use support::Fixture;
type Announcement = (NodeId, String);
fn polite(tree: &TreeUpdate) -> Vec<Announcement> {
    tree.nodes
        .iter()
        .filter(|(_, n)| n.live() == Some(Live::Polite))
        .map(|(id, n)| (*id, n.label().or(n.value()).unwrap_or_default().to_owned()))
        .collect()
}
fn drain(f: &mut Fixture) -> Vec<TreeUpdate> {
    f.visual.update(yard_ui::debug_take_production_a11y_updates)
}
fn once(f: &mut Fixture, expected: &str) {
    let frames = drain(f);
    let announcements: Vec<_> = frames.iter().flat_map(polite).collect();
    assert_eq!(
        announcements.len(),
        1,
        "one Polite frame per action: {frames:?}"
    );
    assert_eq!(announcements[0].1, expected);
    let id = announcements[0].0;
    let polite_frame = frames
        .iter()
        .position(|t| {
            t.nodes
                .iter()
                .any(|(candidate, n)| *candidate == id && n.live() == Some(Live::Polite))
        })
        .unwrap();
    assert!(frames[polite_frame + 1..].iter().any(|t| {
        t.nodes
            .iter()
            .any(|(candidate, n)| *candidate == id && n.live() == Some(Live::Off))
    }));
    assert_eq!(
        f.visual
            .update(|w, cx| yard_shell::toast_waiting_count(w, cx)),
        0
    );
    for secret in ["hello", "secret-repair", "secret-reset"] {
        for (_, n) in frames
            .iter()
            .flat_map(|t| &t.nodes)
            .filter(|(_, n)| n.live().is_some())
        {
            assert!(!format!("{n:?}").contains(secret));
        }
    }
    f.draw();
    let redraws = drain(f);
    assert!(
        redraws.iter().flat_map(polite).next().is_none(),
        "redraw must never add a Polite frame"
    );
    assert!(
        redraws
            .iter()
            .flat_map(|t| &t.nodes)
            .any(|(candidate, n)| *candidate == id && n.live() == Some(Live::Off))
    );
}
#[gpui::test]
fn refusal_reset_and_repair_announce_once_without_values_and_keep_focus(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, r#"{"sample":{"greeting":"secret-reset"}}"#);
    f.open();
    f.click("settings-nav:app:sample");
    drain(&mut f);
    f.edit("item:sample.folders:0", " ");
    once(&mut f, support::ERROR);
    // Dismiss the visible toast so the next queued announcement can be shown.
    f.click("TOAST-DISMISS");
    drain(&mut f);
    f.focus("field:sample.greeting");
    f.click("reset:sample.greeting");
    once(&mut f, "Greeting reset to default");
    support::assert_native_focus(&mut f, "field:sample.greeting");
    let tree = f.tree();
    let id = support::control_id(&tree, "Greeting", gpui::Role::TextInput);
    assert_eq!(
        tree.nodes
            .iter()
            .find(|(candidate, _)| *candidate == id)
            .unwrap()
            .1
            .label(),
        Some("Greeting")
    );

    let mut app = cx.new_app();
    let mut f = Fixture::new(
        &mut app,
        r#"{"sample":{"folders":42,"greeting":"secret-repair"}}"#,
    );
    f.open();
    f.click("settings-nav:app:sample");
    drain(&mut f);
    f.click("repair-section:sample");
    f.click("repair-confirm");
    once(&mut f, "Sample reset");
    support::assert_native_focus(&mut f, "settings-nav:app:sample");
    let tree = f.tree();
    let id = support::control_id(&tree, "Sample", gpui::Role::ListBoxOption);
    assert_eq!(
        tree.nodes
            .iter()
            .find(|(candidate, _)| *candidate == id)
            .unwrap()
            .1
            .label(),
        Some("Sample")
    );
}
