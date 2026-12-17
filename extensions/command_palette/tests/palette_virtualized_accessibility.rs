use gpui::{
    Action, Role, ScrollDelta, ScrollEvent, TestAppContext, TouchPhase, VisualTestContext,
    accesskit::{Node, NodeId, TreeUpdate},
    point, px,
};
use yard_test::TestApp;

macro_rules! probe_commands {
    ($($name:ident),* $(,)?) => {
        gpui::actions!(scroll_option_probe, [$($name),*]);
        fn register(cx: &mut gpui::App, ext: &yard_shell::Extension) {
            $(ext.on_action::<$name>(cx, |_, _, _| {});)*
        }
        fn expected_names() -> Vec<String> {
            vec![$(command_palette::humanize_action_name($name::name_for_type())),*]
        }
    };
}

probe_commands!(
    Item00, Item01, Item02, Item03, Item04, Item05, Item06, Item07, Item08, Item09, Item10, Item11,
    Item12, Item13, Item14, Item15, Item16, Item17, Item18, Item19, Item20, Item21, Item22, Item23,
    Item24, Item25, Item26, Item27, Item28, Item29,
);

fn snapshot(visual: &mut VisualTestContext) -> TreeUpdate {
    visual
        .update(yard_ui::debug_take_production_a11y_updates)
        .pop()
        .expect("current draw's production payload")
}

fn node(tree: &TreeUpdate, id: NodeId) -> &Node {
    let nodes: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(candidate, _)| *candidate == id)
        .collect();
    assert_eq!(nodes.len(), 1, "referenced node is published exactly once");
    &nodes[0].1
}

fn assert_results(tree: &TreeUpdate, expected: &[String]) -> Option<NodeId> {
    let inputs: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == Role::TextInput)
        .collect();
    assert_eq!(inputs.len(), 1);
    let input = &inputs[0].1;
    for id in input.children() {
        assert_ne!(node(tree, *id).role(), Role::ListBoxOption);
    }
    for (_, listbox) in tree.nodes.iter().filter(|(_, n)| n.role() == Role::ListBox) {
        for id in listbox.children() {
            assert_eq!(node(tree, *id).role(), Role::ListBoxOption);
        }
    }
    let options: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == Role::ListBoxOption)
        .collect();
    assert_eq!(
        options.len(),
        expected.len(),
        "no duplicate or stale options"
    );
    let listboxes: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == Role::ListBox)
        .collect();
    assert_eq!(listboxes.len(), 1);
    let (listbox_id, listbox) = listboxes[0];
    assert_eq!(listbox.children().len(), expected.len());
    assert_eq!(
        listbox.size_of_set(),
        Some(expected.len()),
        "full result count belongs to the listbox, including offscreen options"
    );
    if expected.is_empty() {
        assert!(
            input.active_descendant().is_none(),
            "no stale active descendant"
        );
        return None;
    }
    // This is the recorded final producer payload. GPUI's native child assembly
    // is unavailable here (#82); the runner checks the native listbox order.
    for (position, (id, name)) in listbox.children().iter().zip(expected).enumerate() {
        let option = node(tree, *id);
        assert_eq!(option.role(), Role::ListBoxOption);
        assert_eq!(
            option.label(),
            Some(name.as_str()),
            "result order at {position}"
        );
        assert_eq!(option.position_in_set(), Some(position));
        let parents: Vec<_> = tree
            .nodes
            .iter()
            .filter(|(_, n)| n.children().contains(id))
            .map(|(id, _)| id)
            .collect();
        assert_eq!(parents, vec![listbox_id], "option belongs only to listbox");
        assert!(!input.children().contains(id));
    }
    let selected: Vec<_> = options
        .iter()
        .filter(|(_, n)| n.is_selected() == Some(true))
        .collect();
    assert_eq!(
        selected.len(),
        1,
        "selected exactly once, including offscreen"
    );
    let active = input
        .active_descendant()
        .expect("selected option reference");
    assert_eq!(active, selected[0].0);
    assert!(listbox.children().contains(&active));
    Some(active)
}

#[gpui::test]
fn scrolled_palette_preserves_result_order_and_selection_through_its_lifecycle(
    cx: &mut TestAppContext,
) {
    let app = TestApp::builder()
        .extension("command_palette", command_palette::init)
        .extension("scroll_option_probe", register)
        .boot(cx);
    let mut visual = app.visual(cx);
    let names = expected_names();
    let selectors: Vec<&'static str> = (0..names.len())
        .map(|index| &*Box::leak(format!("PALETTE-ROW-{index}").into_boxed_str()))
        .collect();
    visual.update(yard_ui::debug_enable_production_a11y);
    visual.dispatch_action(command_palette::Toggle);
    app.draw(cx);
    visual.simulate_input("scroll option probe");
    app.draw(cx);
    let initial = snapshot(&mut visual);
    let active = assert_results(&initial, &names).unwrap();
    assert_eq!(node(&initial, active).label(), Some(names[0].as_str()));
    assert!(
        visual.debug_bounds(selectors[names.len() - 1]).is_none(),
        "results exceed viewport"
    );

    let first_row = visual
        .debug_bounds(selectors[0])
        .expect("first row initially drawn");
    visual.simulate_event(ScrollEvent {
        position: first_row.center(),
        delta: ScrollDelta::Pixels(point(px(0.), -first_row.size.height * 10.)),
        touch_phase: TouchPhase::Moved,
        ..Default::default()
    });
    app.draw(cx);
    let drawn: Vec<_> = selectors
        .iter()
        .enumerate()
        .filter(|(_, selector)| visual.debug_bounds(selector).is_some())
        .map(|(index, _)| index)
        .collect();
    assert!(!drawn.is_empty(), "middle range is drawn");
    assert!(!drawn.contains(&0), "selected first option is off screen");
    assert!(
        !drawn.contains(&(names.len() - 1)),
        "scroll stops before end"
    );
    assert!(
        drawn.contains(&10),
        "scrolled to the middle range: {drawn:?}"
    );
    let middle = snapshot(&mut visual);
    let offscreen = assert_results(&middle, &names).unwrap();
    assert_eq!(node(&middle, offscreen).label(), Some(names[0].as_str()));

    visual.simulate_input(" item29");
    app.draw(cx);
    let filtered = snapshot(&mut visual);
    assert_results(&filtered, &names[29..]);
    assert!(
        visual.debug_bounds(selectors[0]).is_some(),
        "filter resets scroll"
    );
    visual.simulate_input(" no-such-result");
    app.draw(cx);
    let empty = snapshot(&mut visual);
    assert_results(&empty, &[]);

    visual.simulate_keystrokes("escape");
    app.draw(cx);
    assert!(!visual.update(|window, cx| yard_shell::has_modal(window, cx)));
    let closed = visual.update(yard_ui::debug_take_production_a11y_updates);
    assert!(
        closed
            .iter()
            .flat_map(|update| &update.nodes)
            .all(|(_, n)| { n.role() != Role::ListBoxOption && n.active_descendant().is_none() })
    );
    visual.dispatch_action(command_palette::Toggle);
    app.draw(cx);
    let reopened = snapshot(&mut visual);
    let all_names: Vec<_> = reopened
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == Role::ListBoxOption)
        .map(|(_, n)| n.label().unwrap().to_owned())
        .collect();
    assert!(all_names.len() > names.len(), "reopen clears the old query");
    let mut sorted_names = all_names;
    sorted_names.sort();
    for name in &names {
        assert!(
            sorted_names.contains(name),
            "reopen restores command {name}"
        );
    }
    assert_results(&reopened, &sorted_names);
    visual.simulate_input("scroll option probe");
    app.draw(cx);
    let refiltered = snapshot(&mut visual);
    let selected = assert_results(&refiltered, &names).unwrap();
    assert_eq!(node(&refiltered, selected).label(), Some(names[0].as_str()));
}
