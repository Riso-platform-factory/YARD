#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;
#[allow(dead_code)]
#[path = "support/text_input_state_platform.rs"]
mod platform;

use gpui::{
    AppContext, IntoElement, Modifiers, ParentElement, Role, SharedString, Styled, TestAppContext,
    VisualTestContext, Window,
    accesskit::{Action, Invalid, Live, Node, TreeUpdate},
    div, px, size,
};
use yard_ui::Dropdown;

struct Host {
    options: Vec<SharedString>,
    selected: Option<usize>,
    disabled: bool,
    invalid: bool,
    description: Option<SharedString>,
}

impl gpui::Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let mut d = Dropdown::new("font", "Font family", self.options.clone(), self.selected)
            .searchable()
            .disabled(self.disabled)
            .field_accessibility(self.description.clone(), self.invalid);
        if !self.options.is_empty() {
            d = d.on_select(|_, _, _| {});
        }
        div().size_full().child(d)
    }
}

fn open(
    cx: &mut TestAppContext,
    window_size: gpui::Size<gpui::Pixels>,
    host: Host,
) -> VisualTestContext {
    cx.update(|cx| {
        yard_ui::init(cx);
        yard_ui::bind_text_input_keys(cx);
    });
    let window = cx.open_window(window_size, move |_, _| host);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_accessibility_activation();
    pump(&mut visual, 3);
    visual
}

fn pump(visual: &mut VisualTestContext, frames: usize) {
    visual.run_until_parked();
    for _ in 0..frames {
        visual.update(|w, cx| {
            w.simulate_next_frame(cx);
            w.refresh();
            w.draw(cx).clear(cx);
        });
        visual.run_until_parked();
    }
}

fn find_combobox<'a>(tree: &'a TreeUpdate, label: &str) -> (gpui::accesskit::NodeId, &'a Node) {
    tree.nodes
        .iter()
        .find(|(_, n)| n.role() == Role::ComboBox && n.label() == Some(label))
        .map(|(id, n)| (*id, n))
        .unwrap_or_else(|| panic!("missing ComboBox {label:?} in {tree:?}"))
}

fn find_input<'a>(tree: &'a TreeUpdate) -> (gpui::accesskit::NodeId, &'a Node) {
    let inputs: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == Role::TextInput)
        .collect();
    assert_eq!(inputs.len(), 1, "popup exposes one query TextInput");
    (inputs[0].0, &inputs[0].1)
}

#[gpui::test]
fn trigger_exposes_combobox_metadata_and_disabled_removes_expand_collapse(cx: &mut TestAppContext) {
    let mut visual = open(
        cx,
        size(px(640.), px(480.)),
        Host {
            options: vec!["IBM Plex Sans".into(), "Menlo".into()],
            selected: Some(1),
            disabled: false,
            invalid: true,
            description: Some("Choose a font.".into()),
        },
    );
    let tree = a11y::draw_active_tree(&mut visual);
    let (_, combo) = find_combobox(&tree, "Font family");
    assert_eq!(combo.value(), Some("Menlo"));
    assert_eq!(combo.description(), Some("Choose a font."));
    assert_eq!(combo.invalid(), Some(Invalid::True));
    assert_eq!(combo.is_expanded(), Some(false));
    assert!(combo.supports_action(Action::Expand));
    assert!(combo.supports_action(Action::Collapse));

    let mut disabled = open(
        cx,
        size(px(640.), px(480.)),
        Host {
            options: vec!["IBM Plex Sans".into()],
            selected: Some(0),
            disabled: true,
            invalid: false,
            description: None,
        },
    );
    let disabled_tree = a11y::draw_active_tree(&mut disabled);
    let (_, disabled_combo) = find_combobox(&disabled_tree, "Font family");
    assert!(disabled_combo.is_disabled());
    assert!(!disabled_combo.supports_action(Action::Expand));
    assert!(!disabled_combo.supports_action(Action::Collapse));
}

#[gpui::test]
fn open_popup_exposes_labeled_input_active_option_and_listbox(cx: &mut TestAppContext) {
    let mut visual = open(
        cx,
        size(px(640.), px(480.)),
        Host {
            options: vec!["Alpha".into(), "Beta".into(), "Gamma".into()],
            selected: Some(1),
            disabled: false,
            invalid: false,
            description: None,
        },
    );
    let trigger = visual.debug_bounds("font").expect("trigger bounds");
    visual.simulate_click(trigger.center(), Modifiers::default());
    pump(&mut visual, 3);

    let open_tree = a11y::draw_active_tree(&mut visual);
    let (_, combo) = find_combobox(&open_tree, "Font family");
    assert_eq!(combo.is_expanded(), Some(true));

    let (input_id, input) = find_input(&open_tree);
    assert_eq!(input.label(), Some("Font family"));
    assert_eq!(open_tree.focus, input_id);

    let active_id = input.active_descendant().expect("active option id");
    let active = a11y::node(&open_tree, active_id);
    assert_eq!(active.role(), Role::ListBoxOption);
    assert_eq!(active.label(), Some("Beta"));
    assert_eq!(active.is_selected(), Some(true));
    assert_eq!(active.position_in_set(), Some(1));

    let (listbox_id, listbox) = a11y::find_by_role(&open_tree, Role::ListBox);
    assert_eq!(listbox.size_of_set(), Some(3));
    assert!(listbox.children().contains(&active_id));
    assert!(
        listbox
            .children()
            .iter()
            .all(|id| { a11y::node(&open_tree, *id).role() == Role::ListBoxOption }),
        "listbox {listbox_id:?} children must be ListBoxOptions"
    );

    // Filtering to no matches clears active_descendant and announces polite status.
    visual.simulate_input("zzz");
    pump(&mut visual, 2);
    let empty_tree = a11y::draw_active_tree(&mut visual);
    let (_, empty_input) = find_input(&empty_tree);
    assert!(empty_input.active_descendant().is_none());
    let has_status = empty_tree
        .nodes
        .iter()
        .any(|(_, n)| n.role() == Role::Status && n.live() == Some(Live::Polite));
    assert!(has_status, "empty filter state must announce polite Status");

    // Closing updates aria_expanded back to false.
    visual.simulate_keystrokes("escape");
    pump(&mut visual, 2);
    let reclosed = a11y::draw_active_tree(&mut visual);
    assert_eq!(
        find_combobox(&reclosed, "Font family").1.is_expanded(),
        Some(false)
    );
}

#[test]
fn expand_and_collapse_a11y_actions_open_and_close_popup() {
    platform::run_with_text_input_probe(
        |cx| {
            yard_ui::init(cx);
            yard_ui::bind_text_input_keys(cx);
        },
        |probe, cx| async move {
            let window: gpui::AnyWindowHandle = cx
                .open_window(gpui::WindowOptions::default(), |_, cx| {
                    cx.new(|_| Host {
                        options: vec!["Alpha".into(), "Beta".into(), "Gamma".into()],
                        selected: Some(1),
                        disabled: false,
                        invalid: false,
                        description: None,
                    })
                })
                .await
                .expect("window")
                .into();
            probe.activate_a11y();
            let draw = async || {
                for _ in 0..3 {
                    cx.update(|cx| {
                        window
                            .update(cx, |_, window, cx| {
                                window.simulate_next_frame(cx);
                                window.refresh();
                                window.draw(cx).clear(cx);
                            })
                            .unwrap();
                    });
                    probe.settle(&cx).await;
                }
            };
            draw().await;
            let closed = probe.a11y_tree();
            let (combo_id, combo) = find_combobox(&closed, "Font family");
            assert_eq!(combo.is_expanded(), Some(false));

            probe.a11y_action(Action::Expand, combo_id);
            draw().await;
            let open = probe.a11y_tree();
            assert_eq!(
                find_combobox(&open, "Font family").1.is_expanded(),
                Some(true)
            );
            let (_, input) = find_input(&open);
            assert_eq!(input.label(), Some("Font family"));
            assert!(input.active_descendant().is_some());

            let (open_combo_id, _) = find_combobox(&open, "Font family");
            probe.a11y_action(Action::Collapse, open_combo_id);
            draw().await;
            let reclosed = probe.a11y_tree();
            assert_eq!(
                find_combobox(&reclosed, "Font family").1.is_expanded(),
                Some(false)
            );
        },
    );
}

#[gpui::test]
fn virtualized_options_publish_full_count_and_selected_positions(cx: &mut TestAppContext) {
    let options: Vec<SharedString> = (0..35).map(|i| format!("Option {i:02}").into()).collect();
    let mut visual = open(
        cx,
        size(px(640.), px(360.)),
        Host {
            options,
            selected: Some(28),
            disabled: false,
            invalid: false,
            description: None,
        },
    );
    let trigger = visual.debug_bounds("font").expect("trigger bounds");
    visual.simulate_click(trigger.center(), Modifiers::default());
    pump(&mut visual, 3);

    let open_tree = a11y::draw_active_tree(&mut visual);
    let (_, listbox) = a11y::find_by_role(&open_tree, Role::ListBox);
    assert_eq!(listbox.size_of_set(), Some(35));
    let (_, input) = find_input(&open_tree);
    let active = a11y::node(
        &open_tree,
        input.active_descendant().expect("active option"),
    );
    assert_eq!(active.label(), Some("Option 28"));
    assert_eq!(active.position_in_set(), Some(28));
    assert_eq!(active.is_selected(), Some(true));
}
