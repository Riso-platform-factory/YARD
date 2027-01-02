#[allow(dead_code)]
#[path = "../../tests/support/a11y.rs"]
mod a11y;
use super::*;
use crate::{Label, v_flex};
use gpui::{InteractiveElement, Styled, TestAppContext, div, px, size};
use std::{cell::Cell, rc::Rc};

#[test]
fn default_spacing_is_dense() {
    assert_eq!(ListItemSpacing::default(), ListItemSpacing::Dense);
}

#[gpui::test]
fn plain_clickable_row_cursor_follows_enabled_state(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let window = cx.open_window(size(px(400.), px(600.)), |_, _| DescribedItems);
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| {
        type PlainRow = crate::a11y_producer::Produced<gpui::Stateful<gpui::Div>>;
        for disabled in [false, true] {
            let mut rendered = ListItem::new("cursor-probe")
                .on_click(|_, _| {})
                .disabled(disabled)
                .render(window, cx)
                .into_any_element();
            let row = rendered.downcast_mut::<PlainRow>().expect("plain row root");
            assert_eq!(
                row.test_mouse_cursor(),
                if disabled {
                    None
                } else {
                    Some(gpui::CursorStyle::PointingHand)
                }
            );
        }
    });
}

struct DescribedItems;
impl gpui::Render for DescribedItems {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        v_flex()
            .child(
                ListItem::new("described")
                    .track_focus(&cx.focus_handle())
                    .aria_label("Described")
                    .aria_description("Item details")
                    .child(Label::new("Described")),
            )
            .child(
                ListItem::new("plain")
                    .track_focus(&cx.focus_handle())
                    .aria_label("Plain")
                    .child(Label::new("Plain")),
            )
    }
}

#[gpui::test]
fn optional_description_belongs_to_the_items_own_accessible_node(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let window = cx.open_window(size(px(400.), px(600.)), |_, _| DescribedItems);
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    visual.simulate_accessibility_activation();
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let frames = a11y::draw_active_tree(&mut visual);
    let nodes = &frames.nodes;
    let items: Vec<_> = nodes
        .iter()
        .filter(|(_, node)| node.role() == gpui::Role::ListItem)
        .collect();
    assert_eq!(items.len(), 2);
    for (label, description) in [("Described", Some("Item details")), ("Plain", None)] {
        let (_, node) = items
            .iter()
            .find(|(_, node)| node.label() == Some(label))
            .unwrap();
        assert_eq!(node.description(), description);
        assert!(node.supports_action(gpui::accesskit::Action::Focus));
    }
}

struct BuilderVariants {
    clicks: Rc<Cell<usize>>,
}

impl gpui::Render for BuilderVariants {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        let clicks = self.clicks.clone();
        v_flex()
            .size_full()
            .child(
                ListHeader::new("Standalone")
                    .inset(true)
                    .end_slot(Label::new("3")),
            )
            .child(
                List::default()
                    .header(
                        ListHeader::new("Inset header")
                            .inset(true)
                            .start_slot(Label::new("*"))
                            .end_slot(Label::new("end")),
                    )
                    .child(
                        div().debug_selector(|| "DISABLED_AFTER".into()).child(
                            ListItem::new("disabled-after")
                                .inset(true)
                                .selectable(false)
                                .on_click(move |_, _| clicks.set(clicks.get() + 1))
                                .disabled(true)
                                .child(Label::new("Disabled after on_click")),
                        ),
                    )
                    .child(ListSeparator),
            )
    }
}

#[gpui::test]
fn disabling_after_on_click_still_suppresses_handler(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let clicks = Rc::new(Cell::new(0));
    let counted = clicks.clone();
    let window = cx.open_window(size(px(400.), px(600.)), |_, _| BuilderVariants {
        clicks: counted,
    });
    let mut cx = gpui::VisualTestContext::from_window(window.into(), cx);
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let bounds = cx
        .debug_bounds("DISABLED_AFTER")
        .expect("disabled item draws");
    cx.simulate_click(bounds.center(), gpui::Modifiers::default());
    assert_eq!(clicks.get(), 0);
}
