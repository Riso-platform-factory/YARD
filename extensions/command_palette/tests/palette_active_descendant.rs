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
    let listbox = tree
        .nodes
        .iter()
        .find(|(_, n)| n.role() == gpui::Role::ListBox)
        .expect("results listbox");
    assert_eq!(listbox.1.size_of_set(), Some(options.len()));
    assert_eq!(
        option.position_in_set(),
        Some(
            options
                .iter()
                .position(|(candidate, _)| *candidate == id)
                .unwrap()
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
    assert_eq!(option.position_in_set(), Some(0));
    assert_eq!(
        filtered
            .nodes
            .iter()
            .find(|(_, n)| n.role() == gpui::Role::ListBox)
            .unwrap()
            .1
            .size_of_set(),
        Some(1)
    );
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
    assert_eq!(production_option.position_in_set(), Some(0));
    assert_eq!(
        production
            .nodes
            .iter()
            .find(|(_, n)| n.role() == gpui::Role::ListBox)
            .unwrap()
            .1
            .size_of_set(),
        Some(1)
    );
    visual.simulate_input("no-such-command");
    app.draw(cx);
    let empty = snapshot(&mut visual);
    let listbox = empty
        .nodes
        .iter()
        .find(|(_, n)| n.role() == gpui::Role::ListBox)
        .expect("empty results listbox");
    assert_eq!(listbox.1.size_of_set(), Some(0));
    assert!(listbox.1.children().is_empty());
    assert!(
        empty
            .nodes
            .iter()
            .all(|(_, n)| n.role() != gpui::Role::ListBoxOption)
    );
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

#[gpui::test]
fn palette_options_are_published_once_under_the_listbox(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .extension("command_palette", command_palette::init)
        .extension("active_option_probe", |cx, ext| {
            ext.on_action::<Alpha>(cx, |_, _, _| {});
            ext.on_action::<Beta>(cx, |_, _, _| {});
            ext.on_action::<Gamma>(cx, |_, _, _| {});
        })
        .boot(cx);
    let mut visual = app.visual(cx);
    visual.update(yard_ui::debug_enable_production_a11y);
    visual.dispatch_action(command_palette::Toggle);
    app.draw(cx);
    visual.simulate_input("active option probe");
    app.draw(cx);
    let published = visual.update(yard_ui::debug_take_production_a11y_updates);
    // Check one draw's production payload, without merging separate updates or
    // substituting the input's reconstructed snapshot.
    let production = published
        .last()
        .expect("filtered palette production update");
    let options: Vec<_> = production
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == gpui::Role::ListBoxOption)
        .collect();
    let labels: Vec<_> = options.iter().map(|(_, node)| node.label()).collect();
    assert_eq!(
        options.len(),
        3,
        "three matching commands must produce exactly three options: {labels:?}"
    );
    for command in ["alpha", "beta", "gamma"] {
        assert_eq!(
            options
                .iter()
                .filter(|(_, node)| node
                    .label()
                    .is_some_and(|label| label.to_lowercase().ends_with(command)))
                .count(),
            1,
            "{command} must have exactly one production option"
        );
    }
    let inputs: Vec<_> = production
        .nodes
        .iter()
        .filter(|(_, node)| node.active_descendant().is_some())
        .collect();
    assert_eq!(
        inputs.len(),
        1,
        "one palette input has an active descendant"
    );
    let (input_id, input) = inputs[0];
    let active_id = input.active_descendant().unwrap();
    let selected: Vec<_> = options
        .iter()
        .filter(|(_, node)| node.is_selected() == Some(true))
        .collect();
    assert_eq!(selected.len(), 1, "exactly one palette option is selected");
    assert_eq!(
        active_id, selected[0].0,
        "input must reference the single selected listbox option"
    );
    for (id, node) in &options {
        assert!(
            !input.children().contains(id),
            "input publishes option {:?} as its child; options must belong to the listbox",
            node.label()
        );
    }
    let listboxes: Vec<_> = production
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == gpui::Role::ListBox)
        .collect();
    assert_eq!(listboxes.len(), 1, "palette must publish its listbox");
    let (listbox_id, listbox) = listboxes[0];
    assert_eq!(listbox.size_of_set(), Some(options.len()));
    for (position, id) in listbox.children().iter().enumerate() {
        let option = &production
            .nodes
            .iter()
            .find(|(candidate, _)| candidate == id)
            .unwrap()
            .1;
        assert_eq!(option.position_in_set(), Some(position));
    }
    for (id, _) in &options {
        let parents: Vec<_> = production
            .nodes
            .iter()
            .filter(|(_, node)| node.children().contains(id))
            .map(|(id, _)| id)
            .collect();
        assert_eq!(
            parents,
            vec![listbox_id],
            "each option must be owned only by the listbox"
        );
    }
    assert_ne!(input_id, listbox_id);
    assert_eq!(listbox.children().len(), options.len());
}
