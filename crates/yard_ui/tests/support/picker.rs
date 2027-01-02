#![allow(
    dead_code,
    reason = "shared helpers used by subsets of picker test binaries"
)]

#[path = "a11y.rs"]
pub mod a11y;

use gpui::{
    AppContext, Entity, Focusable, IntoElement, Keystroke, Modifiers, ParentElement, Role, Styled,
    Subscription, TestAppContext, VisualTestContext, Window,
    accesskit::{Live, Node, NodeId, TreeUpdate},
    px, size,
};
use std::{cell::RefCell, rc::Rc};
use yard_ui::{Picker, PickerEvent, PickerItem, v_flex};

pub struct PickerHost {
    pub picker: Entity<Picker>,
    pub confirmed: Rc<RefCell<Vec<usize>>>,
    _sub: Subscription,
}

impl PickerHost {
    pub fn new(
        picker: Entity<Picker>,
        confirmed: Rc<RefCell<Vec<usize>>>,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        let recorded = confirmed.clone();
        let sub = cx.subscribe(&picker, move |_, _, event: &PickerEvent, _| match event {
            PickerEvent::Confirmed(index) => recorded.borrow_mut().push(*index),
        });
        Self {
            picker,
            confirmed,
            _sub: sub,
        }
    }
}

impl gpui::Render for PickerHost {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        v_flex().size_full().child(self.picker.clone())
    }
}

pub struct OpenPicker {
    pub host: Entity<PickerHost>,
    pub picker: Entity<Picker>,
    pub confirmed: Rc<RefCell<Vec<usize>>>,
    pub visual: VisualTestContext,
}

pub fn open_picker(
    cx: &mut TestAppContext,
    items: Vec<PickerItem>,
    window_size: gpui::Size<gpui::Pixels>,
    configure: impl FnOnce(Picker) -> Picker + 'static,
) -> OpenPicker {
    cx.update(|cx| {
        yard_ui::init(cx);
        yard_ui::bind_text_input_keys(cx);
    });
    let confirmed = Rc::new(RefCell::new(Vec::new()));
    let confirmed_for_window = confirmed.clone();
    let window = cx.open_window(window_size, move |window, cx| {
        let picker = cx.new(|cx| configure(Picker::new(items, window, cx)));
        let focus = picker.focus_handle(cx);
        window.focus(&focus, cx);
        PickerHost::new(picker, confirmed_for_window, cx)
    });
    let host = window.entity(cx).unwrap();
    let picker = cx.read(|cx| host.read(cx).picker.clone());
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_accessibility_activation();
    OpenPicker {
        host,
        picker,
        confirmed,
        visual,
    }
}

pub fn open_default_picker(cx: &mut TestAppContext, items: Vec<PickerItem>) -> OpenPicker {
    open_picker(cx, items, size(px(640.), px(480.)), |picker| {
        picker
            .label("Search items")
            .placeholder("Type to search...")
            .empty_message("No matches")
    })
}

pub fn row_selector(index: usize) -> &'static str {
    Box::leak(format!("PICKER-ROW-{index}").into_boxed_str())
}

pub fn draw_no_pump(visual: &mut VisualTestContext) -> TreeUpdate {
    a11y::draw_active_tree(visual)
}

pub fn draw_settled(visual: &mut VisualTestContext) -> TreeUpdate {
    visual.run_until_parked();
    a11y::draw_active_tree(visual)
}

pub fn send_key_no_pump(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os).expect("valid keystroke");
    visual.update(|window, cx| {
        window.dispatch_keystroke(keystroke, cx);
    });
}

pub fn send_text_no_pump(visual: &mut VisualTestContext, text: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    for ch in text.chars() {
        let keystroke = Keystroke::parse_with_os(&ch.to_string(), os)
            .expect("valid character keystroke")
            .with_simulated_ime();
        visual.update(|window, cx| {
            window.dispatch_keystroke(keystroke, cx);
        });
    }
}

pub fn type_settled(visual: &mut VisualTestContext, text: &str) {
    visual.simulate_input(text);
    visual.run_until_parked();
}

pub fn click_row(visual: &mut VisualTestContext, index: usize) {
    let selector = row_selector(index);
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} must have bounds"));
    visual.simulate_click(bounds.center(), Modifiers::default());
}

pub fn option_labels(tree: &TreeUpdate) -> Vec<String> {
    let listboxes: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::ListBox)
        .collect();
    assert_eq!(
        listboxes.len(),
        1,
        "picker exposes one results listbox: {:?}",
        tree.nodes
    );
    let (listbox_id, listbox) = listboxes[0];
    let mut options: Vec<(usize, String)> = listbox
        .children()
        .iter()
        .map(|id| {
            let option = a11y::node(tree, *id);
            assert_eq!(option.role(), Role::ListBoxOption);
            let parents: Vec<_> = tree
                .nodes
                .iter()
                .filter(|(_, n)| n.children().contains(id))
                .map(|(pid, _)| *pid)
                .collect();
            assert_eq!(parents, vec![*listbox_id], "option belongs only to listbox");
            (
                option.position_in_set().expect("option position_in_set"),
                option.label().expect("option label").to_owned(),
            )
        })
        .collect();
    options.sort_by_key(|(pos, _)| *pos);
    assert_eq!(
        listbox.size_of_set(),
        Some(options.len()),
        "listbox size_of_set matches full result count"
    );
    options.into_iter().map(|(_, label)| label).collect()
}

pub fn single_input(tree: &TreeUpdate) -> (NodeId, &Node) {
    let inputs: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::TextInput)
        .collect();
    assert_eq!(inputs.len(), 1, "picker exposes one query TextInput");
    (inputs[0].0, &inputs[0].1)
}

pub fn selected_option(tree: &TreeUpdate) -> Option<(usize, String)> {
    let (_, input) = single_input(tree);
    let active_id = input.active_descendant()?;
    let option = a11y::node(tree, active_id);
    assert_eq!(option.role(), Role::ListBoxOption);
    assert_eq!(option.is_selected(), Some(true));
    Some((
        option.position_in_set().expect("selected position_in_set"),
        option.label().expect("selected label").to_owned(),
    ))
}

pub fn status_announcements(tree: &TreeUpdate) -> Vec<(NodeId, Option<String>, Option<String>)> {
    tree.nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::Status && node.live() == Some(Live::Polite))
        .map(|(id, node)| {
            (
                *id,
                node.label().map(str::to_owned),
                node.value().map(str::to_owned),
            )
        })
        .collect()
}
