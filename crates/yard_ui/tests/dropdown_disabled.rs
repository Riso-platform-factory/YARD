//! YARD#165 Item 3: `.disabled(true)` disables a dropdown that has options and `on_select`.
//! Kept in its own test binary because `Dropdown::disabled` does not exist yet, so this file
//! fails to compile today without blocking the rest of `dropdown.rs`.

use gpui::{
    IntoElement, ParentElement, Styled, TestAppContext, VisualTestContext,
    accesskit::{Action, Role},
    div, px, size,
};
use yard_ui::{Dropdown, debug_enable_production_a11y, debug_production_a11y_snapshot};

struct DisabledDropdownHost;

impl gpui::Render for DisabledDropdownHost {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div().size_full().child(
            Dropdown::new(
                "sort",
                "Disabled sort",
                vec!["Name".into(), "Date".into()],
                Some(0),
            )
            .on_select(|_, _, _| {})
            .disabled(true),
        )
    }
}

#[gpui::test]
fn disabled_true_disables_a_dropdown_with_options_and_on_select(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let window = cx.open_window(size(px(400.), px(200.)), |_, _| DisabledDropdownHost);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| {
        window.activate_window();
        debug_enable_production_a11y(window, cx);
    });
    for _ in 0..2 {
        visual.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    let snapshot = visual.update(|window, cx| debug_production_a11y_snapshot(window, cx));
    let node = snapshot
        .nodes
        .into_iter()
        .find_map(|(_, node)| {
            (node.role() == Role::ComboBox && node.label() == Some("Disabled sort")).then_some(node)
        })
        .expect("missing Role::ComboBox node labeled 'Disabled sort'");
    assert!(
        node.is_disabled(),
        "a dropdown with .disabled(true) must be marked Disabled on its node"
    );
    assert!(
        !node.supports_action(Action::Expand),
        "a dropdown with .disabled(true) must not advertise Action::Expand"
    );
    assert!(
        !node.supports_action(Action::Collapse),
        "a dropdown with .disabled(true) must not advertise Action::Collapse"
    );
}
