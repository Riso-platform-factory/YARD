use gpui::{
    TestAppContext,
    accesskit::{Node, TreeUpdate},
};
use yard_test::TestApp;
gpui::actions!(active_option_probe, [Alpha, Beta, Gamma]);
fn active(tree: &TreeUpdate) -> &Node {
    let input = &tree
        .nodes
        .iter()
        .find(|(id, _)| *id == tree.focus)
        .unwrap()
        .1;
    let id = input.active_descendant().expect("highlighted option");
    let option = &tree
        .nodes
        .iter()
        .find(|(candidate, _)| *candidate == id)
        .unwrap()
        .1;
    assert_eq!(option.role(), gpui::Role::ListBoxOption);
    assert_eq!(option.is_selected(), Some(true));
    assert!(option.label().is_some_and(|s| !s.is_empty()));
    let options: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == gpui::Role::ListBoxOption)
        .collect();
    assert_eq!(option.size_of_set(), Some(options.len()));
    assert_eq!(
        option.position_in_set(),
        Some(
            options
                .iter()
                .position(|(candidate, _)| *candidate == id)
                .unwrap()
                + 1
        )
    );
    option
}
#[gpui::test]
fn active_descendant_tracks_both_directions_and_filter_with_name_and_position(
    cx: &mut TestAppContext,
) {
    let app = TestApp::builder()
        .extension("command_palette", command_palette::init)
        .extension("active_option_probe", |cx, ext| {
            ext.on_action::<Alpha>(cx, |_, _, _| {});
            ext.on_action::<Beta>(cx, |_, _, _| {});
            ext.on_action::<Gamma>(cx, |_, _, _| {});
        })
        .boot(cx);
    let mut visual = app.visual(cx);
    // Capture actual updates from the production AccessKit publisher, rather
    // than accepting the input's reconstructed snapshot as the only evidence.
    visual.update(yard_ui::debug_enable_production_a11y);
    visual.dispatch_action(command_palette::Toggle);
    app.draw(cx);
    let snapshot = |v: &mut gpui::VisualTestContext| {
        v.update(|w, cx| command_palette::palette_input_a11y_nodes(w, cx).unwrap())
    };
    let first = snapshot(&mut visual);
    let first_name = active(&first).label().unwrap().to_owned();
    visual.simulate_keystrokes("down");
    app.draw(cx);
    let down = snapshot(&mut visual);
    assert_ne!(active(&down).label(), Some(first_name.as_str()));
    visual.simulate_keystrokes("up");
    app.draw(cx);
    assert_eq!(
        active(&snapshot(&mut visual)).label(),
        Some(first_name.as_str())
    );
    visual.simulate_input("active option probe gamma");
    app.draw(cx);
    let filtered = snapshot(&mut visual);
    let option = active(&filtered);
    assert!(option.label().unwrap().to_lowercase().contains("gamma"));
    assert_eq!(option.position_in_set(), Some(1));
    assert_eq!(option.size_of_set(), Some(1));
    let published = visual.update(yard_ui::debug_take_production_a11y_updates);
    let production = published.last().expect("live palette tree update");
    let input = production
        .nodes
        .iter()
        .map(|(_, n)| n)
        .find(|n| n.active_descendant().is_some())
        .expect("production active descendant");
    let id = input.active_descendant().unwrap();
    let production_option = &production
        .nodes
        .iter()
        .find(|(candidate, _)| *candidate == id)
        .expect("active descendant is in the production tree")
        .1;
    assert_eq!(production_option.role(), gpui::Role::ListBoxOption);
    assert_eq!(production_option.label(), option.label());
    assert_eq!(production_option.position_in_set(), Some(1));
    assert_eq!(production_option.size_of_set(), Some(1));
    visual.simulate_input("no-such-command");
    app.draw(cx);
    let empty = snapshot(&mut visual);
    assert!(
        empty
            .nodes
            .iter()
            .find(|(id, _)| *id == empty.focus)
            .unwrap()
            .1
            .active_descendant()
            .is_none()
    );
}
