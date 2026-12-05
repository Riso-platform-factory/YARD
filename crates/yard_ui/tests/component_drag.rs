#![cfg(feature = "dev")]

#[path = "support/component_drag.rs"]
mod support;

use gpui::{
    AppContext, Context, Entity, FileDropEvent, InteractiveElement, IntoElement, ParentElement,
    Pixels, Point, Render, Styled, TestAppContext, VisualTestContext, Window,
    accesskit::{Action, Live, NodeId, Role, TreeUpdate},
    div, point, px, size,
};
use std::{cell::Cell, rc::Rc};
use support::{Fixture, ITEM_ID, Nesting, REFUSAL, TARGET_ID, TARGET_LABEL, outside_target};
use yard_ui::{
    Tab, TabBar,
    drag_drop::{ComponentDropped, FileDropTarget},
};

fn delivery() -> (gpui::SharedString, gpui::SharedString) {
    (ITEM_ID.into(), TARGET_ID.into())
}

fn assert_preview(fixture: &mut Fixture, shown: bool) {
    assert_eq!(
        fixture.visual.debug_bounds("component-preview").is_some(),
        shown
    );
    assert_eq!(fixture.visual.update(|_, cx| cx.has_active_drag()), shown);
}

fn assert_hover(fixture: &mut Fixture, shown: bool) {
    let target = fixture.target_point();
    assert_hover_at(fixture, target, shown);
}

fn assert_hover_at(fixture: &mut Fixture, target: Point<Pixels>, shown: bool) {
    assert_eq!(hover_tokens_at(fixture, target), (shown, shown));
}

fn hover_tokens_at(fixture: &mut Fixture, target: Point<Pixels>) -> (bool, bool) {
    fixture.visual.update(|window, cx| {
        let background = yard_ui::color("drop_target_background", cx).unwrap();
        let border = yard_ui::color("drop_target_border", cx).unwrap();
        let quads = window.painted_quads();
        let target = target.scale(window.scale_factor());
        (
            quads
                .iter()
                .any(|quad| quad.bounds.contains(&target) && quad.background == background.into()),
            quads.iter().any(|quad| {
                quad.bounds.contains(&target)
                    && quad.border_color == border
                    && quad.border_widths.top > Default::default()
            }),
        )
    })
}

fn polite_status(fixture: &mut Fixture) -> String {
    let snapshot = fixture
        .visual
        .update(|window, cx| fixture.target.read(cx).debug_a11y_snapshot(window, cx));
    assert!(
        snapshot
            .nodes
            .iter()
            .any(|(_, node)| { node.role() == Role::Group && node.label() == Some(TARGET_LABEL) })
    );
    polite_status_node(snapshot).1
}

fn polite_status_node(snapshot: TreeUpdate) -> (NodeId, String) {
    let (id, status) = snapshot
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Status)
        .expect("target status");
    assert_eq!(status.live(), Some(Live::Polite));
    assert_eq!(status.value(), status.label());
    (*id, status.value().unwrap_or_default().to_owned())
}

#[gpui::test]
fn pointer_drop_shows_preview_and_delivers_once(cx: &mut TestAppContext) {
    let mut fixture = Fixture::new(cx, true);
    let target = fixture.target_point();
    fixture
        .visual
        .simulate_mouse_move(target, None, Default::default());
    fixture.draw();
    assert_preview(&mut fixture, false);
    assert_hover(&mut fixture, false);

    fixture.start();
    assert_preview(&mut fixture, true);
    assert_hover(&mut fixture, false);
    fixture.move_drag(target);
    assert_hover(&mut fixture, true);
    assert!(fixture.deliveries.borrow().is_empty());
    assert_eq!(fixture.final_checks.get(), 0);

    fixture.move_drag(outside_target());
    assert_hover(&mut fixture, false);
    assert_preview(&mut fixture, true);
    fixture.move_drag(target);
    assert_hover(&mut fixture, true);
    fixture.release(target);
    assert_hover(&mut fixture, false);
    assert_preview(&mut fixture, false);
    fixture.release(target);
    assert_eq!(fixture.final_checks.get(), 1);
    assert_eq!(fixture.deliveries.borrow().as_slice(), &[delivery()]);
}

#[gpui::test]
fn matching_target_rechecks_policy_at_release_and_announces_refusal(cx: &mut TestAppContext) {
    let mut fixture = Fixture::new(cx, true);
    let target = fixture.target_point();
    fixture.hover_allowed.set(false);
    fixture.start();
    fixture.move_drag(target);
    assert_preview(&mut fixture, true);
    assert_hover(&mut fixture, false);

    fixture.hover_allowed.set(true);
    fixture.move_drag(target);
    assert_hover(&mut fixture, true);
    assert_eq!(fixture.final_checks.get(), 0);
    fixture.drop_allowed.set(false);
    fixture.release(target);

    assert_eq!(fixture.final_checks.get(), 1);
    assert!(fixture.deliveries.borrow().is_empty());
    assert_eq!(polite_status(&mut fixture), REFUSAL);
    assert_preview(&mut fixture, false);
    assert_hover(&mut fixture, false);
}

#[gpui::test]
fn escape_and_outside_release_cancel_without_delivery(cx: &mut TestAppContext) {
    let mut fixture = Fixture::new(cx, true);
    let target = fixture.target_point();

    fixture.start();
    fixture.move_drag(target);
    assert_preview(&mut fixture, true);
    assert_hover(&mut fixture, true);
    fixture.visual.simulate_keystrokes("escape");
    fixture.draw();
    assert_preview(&mut fixture, false);
    assert_hover(&mut fixture, false);
    fixture.release(target);
    assert!(fixture.deliveries.borrow().is_empty());

    fixture.start();
    fixture.move_drag(target);
    assert_preview(&mut fixture, true);
    fixture.move_drag(outside_target());
    fixture.release(outside_target());
    assert_preview(&mut fixture, false);
    assert_hover(&mut fixture, false);
    assert!(fixture.deliveries.borrow().is_empty());
    assert_eq!(fixture.final_checks.get(), 0);
}

#[gpui::test]
fn mismatched_type_has_no_hover_or_delivery(cx: &mut TestAppContext) {
    let mut fixture = Fixture::new(cx, false);
    let target = fixture.target_point();
    fixture.start();
    fixture.move_drag(target);
    assert_preview(&mut fixture, true);
    assert_hover(&mut fixture, false);
    fixture.release(target);
    assert_preview(&mut fixture, false);
    assert_eq!(fixture.final_checks.get(), 0);
    assert!(fixture.deliveries.borrow().is_empty());
}

#[gpui::test]
fn keyboard_move_chooses_labelled_target_and_shares_delivery_and_status(cx: &mut TestAppContext) {
    let mut fixture = Fixture::new(cx, true);
    let idle = polite_status(&mut fixture);
    assert!(fixture.source_snapshot().nodes.iter().any(|(_, node)| {
        node.role() == Role::Button
            && node.label() == Some("Move to…")
            && node.supports_action(Action::Click)
    }));
    // The first tab stop in the fixture is the source's Move to… button.
    fixture.visual.simulate_keystrokes("tab");
    fixture.draw();
    fixture.visual.simulate_keystrokes("enter");
    fixture.draw();
    assert!(fixture.source_snapshot().nodes.iter().any(|(_, node)| {
        matches!(node.role(), Role::MenuItem | Role::Button)
            && node.label() == Some(TARGET_LABEL)
            && node.supports_action(Action::Click)
    }));
    assert!(fixture.deliveries.borrow().is_empty());
    assert_preview(&mut fixture, false);

    // The picker puts keyboard focus on its first destination.
    fixture.visual.simulate_keystrokes("enter");
    fixture.draw();
    assert_eq!(fixture.deliveries.borrow().as_slice(), &[delivery()]);
    assert_eq!(fixture.final_checks.get(), 1);
    let keyboard_status = polite_status(&mut fixture);
    assert!(!keyboard_status.is_empty());
    assert_ne!(keyboard_status, idle);

    let target = fixture.target_point();
    fixture.start();
    fixture.move_drag(target);
    fixture.release(target);
    assert_eq!(
        fixture.deliveries.borrow().as_slice(),
        &[delivery(), delivery()]
    );
    assert_eq!(fixture.final_checks.get(), 2);
    assert_eq!(polite_status(&mut fixture), keyboard_status);
}

fn nested_points(fixture: &mut Fixture) -> (Point<Pixels>, Point<Pixels>) {
    let outer = fixture.visual.debug_bounds("target-region").unwrap();
    let inner = fixture.visual.debug_bounds("inner-region").unwrap();
    (
        outer.origin + point(px(4.), px(12.)),
        inner.origin + point(px(12.), px(12.)),
    )
}

#[gpui::test]
fn nested_matching_target_has_exclusive_hover_and_final_refusal(cx: &mut TestAppContext) {
    let mut fixture = Fixture::with_nesting(
        cx,
        true,
        Nesting::Component {
            matching: true,
            refuses: true,
        },
    );
    let (outer, inner) = nested_points(&mut fixture);
    fixture.start();
    fixture.move_drag(inner);
    assert_hover_at(&mut fixture, inner, true);
    let outer_highlight = hover_tokens_at(&mut fixture, outer);
    assert_eq!(fixture.inner_checks.get(), 0);

    fixture.release(inner);
    let inner_status = polite_status_node(fixture.visual.update(|window, cx| {
        fixture
            .inner
            .as_ref()
            .unwrap()
            .read(cx)
            .debug_a11y_snapshot(window, cx)
    }));
    assert_eq!(inner_status.1, REFUSAL);
    assert_eq!(fixture.inner_checks.get(), 1);
    assert_eq!(fixture.final_checks.get(), 0);
    assert!(fixture.deliveries.borrow().is_empty());
    assert!(polite_status(&mut fixture).is_empty());
    assert_eq!(
        outer_highlight,
        (false, false),
        "only the matching inner target may show hover tokens"
    );
}

#[gpui::test]
fn nested_wrong_type_leaves_hover_and_delivery_to_outer(cx: &mut TestAppContext) {
    let mut fixture = Fixture::with_nesting(
        cx,
        true,
        Nesting::Component {
            matching: false,
            refuses: false,
        },
    );
    let (outer, inner) = nested_points(&mut fixture);
    fixture.start();
    fixture.move_drag(inner);
    assert_hover_at(&mut fixture, outer, true);
    fixture.release(inner);
    assert_eq!(fixture.deliveries.borrow().as_slice(), &[delivery()]);
    assert_eq!(fixture.final_checks.get(), 1);
    assert_eq!(fixture.inner_checks.get(), 0);
}

#[gpui::test]
fn file_target_inside_component_target_leaves_component_drag_to_outer(cx: &mut TestAppContext) {
    let mut fixture = Fixture::with_nesting(cx, true, Nesting::FileInside);
    let (_, inner) = nested_points(&mut fixture);
    fixture.start();
    fixture.move_drag(inner);
    let hover = hover_tokens_at(&mut fixture, inner);
    fixture.release(inner);
    assert_eq!(fixture.deliveries.borrow().as_slice(), &[delivery()]);
    assert_eq!(fixture.file_deliveries.get(), 0);
    assert_eq!(hover, (true, true));
}

#[gpui::test]
fn component_inside_file_target_keeps_component_and_system_drops_independent(
    cx: &mut TestAppContext,
) {
    let mut fixture = Fixture::with_nesting(cx, true, Nesting::FileOutside);
    let (_, inner) = nested_points(&mut fixture);
    fixture.start();
    fixture.move_drag(inner);
    assert_hover_at(&mut fixture, inner, true);
    fixture.release(inner);
    assert_eq!(fixture.deliveries.borrow().as_slice(), &[delivery()]);
    assert_eq!(fixture.file_deliveries.get(), 0);

    let file = tempfile::NamedTempFile::new().unwrap();
    fixture.visual.simulate_event(FileDropEvent::Entered {
        position: inner,
        paths: gpui::ExternalPaths([file.path().to_owned()].into_iter().collect()),
    });
    fixture.draw();
    fixture
        .visual
        .simulate_event(FileDropEvent::Submit { position: inner });
    fixture.visual.simulate_event(FileDropEvent::Ended);
    fixture.draw();
    assert_eq!(fixture.file_deliveries.get(), 1);
    assert_eq!(fixture.deliveries.borrow().as_slice(), &[delivery()]);
}

struct TabPreview;

impl Render for TabPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child("Tab preview")
    }
}

struct TabDropHost {
    file: Entity<FileDropTarget>,
    deliveries: Rc<Cell<u32>>,
}

impl Render for TabDropHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let deliveries = self.deliveries.clone();
        div()
            .id("tab-drop-host")
            .size_full()
            .on_drop(move |tab: &u32, _, _| deliveries.set(*tab))
            .child(TabBar::new("regression-tabbar").tabs(vec![
                Tab::new("regression-tab", "Draggable tab")
                    .debug_selectors("regression-tab", "regression-close")
                    .on_drag(42u32, |_, _, cx| cx.new(|_| TabPreview).into()),
            ]))
            .child(self.file.clone())
    }
}

#[gpui::test]
fn file_target_does_not_block_tab_drag_to_ancestor(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_ui::init(cx);
    });
    let deliveries = Rc::new(Cell::new(0));
    let window = cx.open_window(size(px(460.), px(280.)), |_, cx| TabDropHost {
        file: cx.new(|_| FileDropTarget::new("files", "Files")),
        deliveries: deliveries.clone(),
    });
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let redraw = |visual: &mut VisualTestContext| {
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    };
    redraw(&mut visual);
    let start = visual.debug_bounds("regression-tab").unwrap().center();
    let finish = visual.debug_bounds("files/choose-files").unwrap().center();
    let button = gpui::MouseButton::Left;
    visual.simulate_mouse_move(start, None, Default::default());
    visual.simulate_mouse_down(start, button, Default::default());
    visual.simulate_mouse_move(
        start + point(px(8.), px(0.)),
        Some(button),
        Default::default(),
    );
    assert!(visual.update(|_, cx| cx.has_active_drag()));
    visual.simulate_mouse_move(finish, Some(button), Default::default());
    redraw(&mut visual);
    visual.simulate_mouse_up(finish, button, Default::default());
    assert_eq!(deliveries.get(), 42);
}

#[gpui::test]
fn removing_dragged_source_cancels_before_release(cx: &mut TestAppContext) {
    let mut fixture = Fixture::new(cx, true);
    let target = fixture.target_point();
    fixture.start();
    fixture.move_drag(target);
    assert_preview(&mut fixture, true);
    fixture.source_visible.set(false);
    fixture.draw();
    assert!(
        fixture
            .visual
            .debug_bounds("component-drag-source")
            .is_none()
    );
    let preview_at_unmount = fixture.visual.debug_bounds("component-preview");
    let active_at_unmount = fixture.visual.update(|_, cx| cx.has_active_drag());
    fixture.release(target);
    assert!(
        fixture.deliveries.borrow().is_empty(),
        "a stale source was delivered"
    );
    assert!(
        preview_at_unmount.is_none(),
        "unmount must clear the preview before release"
    );
    assert!(
        !active_at_unmount,
        "unmount must cancel the active drag before release"
    );
    assert_preview(&mut fixture, false);
}

#[gpui::test]
fn removing_hovered_target_cancels_instead_of_falling_through(cx: &mut TestAppContext) {
    let mut fixture = Fixture::with_nesting(
        cx,
        true,
        Nesting::Component {
            matching: true,
            refuses: false,
        },
    );
    let (_, inner) = nested_points(&mut fixture);
    fixture.start();
    fixture.move_drag(inner);
    assert_preview(&mut fixture, true);
    assert_hover_at(&mut fixture, inner, true);
    fixture.inner_visible.set(false);
    fixture.draw();
    let preview_at_unmount = fixture.visual.debug_bounds("component-preview");
    let active_at_unmount = fixture.visual.update(|_, cx| cx.has_active_drag());
    fixture.release(inner);
    assert!(
        fixture.deliveries.borrow().is_empty(),
        "release fell through to the outer target"
    );
    assert!(
        preview_at_unmount.is_none(),
        "unmount must clear the preview before release"
    );
    assert!(
        !active_at_unmount,
        "unmount must cancel the active drag before release"
    );
    assert_preview(&mut fixture, false);
}

fn open_move_menu(fixture: &mut Fixture) -> gpui::FocusHandle {
    fixture.visual.simulate_keystrokes("tab");
    fixture.draw();
    let source = fixture
        .visual
        .update(|window, cx| window.focused(cx).unwrap());
    fixture.visual.simulate_keystrokes("enter");
    fixture.draw();
    assert!(fixture.source_snapshot().nodes.iter().any(|(_, node)| {
        node.role() == Role::Button
            && node.label() == Some("Move to…")
            && node.is_expanded() == Some(true)
    }));
    source
}

#[gpui::test]
fn first_keyboard_move_in_standalone_window_restores_source_focus(cx: &mut TestAppContext) {
    let mut fixture = Fixture::new(cx, true);
    let source = open_move_menu(&mut fixture);
    fixture.visual.simulate_keystrokes("enter");
    fixture.draw();
    assert_eq!(fixture.deliveries.borrow().as_slice(), &[delivery()]);
    assert!(fixture.visual.update(|window, _| source.is_focused(window)));
}

#[gpui::test]
fn keyboard_move_restores_destination_focus_if_application_removes_source(cx: &mut TestAppContext) {
    let mut fixture = Fixture::new(cx, true);
    let source_visible = fixture.source_visible.clone();
    let _remove_source = fixture.visual.update(|_, cx| {
        cx.subscribe(&fixture.target, move |_, _: &ComponentDropped, _| {
            source_visible.set(false);
        })
    });
    open_move_menu(&mut fixture);
    fixture.visual.simulate_keystrokes("enter");
    fixture.draw();
    assert_eq!(fixture.deliveries.borrow().as_slice(), &[delivery()]);
    assert!(
        fixture
            .visual
            .debug_bounds("component-drag-source")
            .is_none()
    );
    assert!(
        fixture.focus_in_destination(),
        "the destination should own focus"
    );
}

fn repeated_component_results(fixture: &mut Fixture, allowed: bool) {
    fixture.drop_allowed.set(allowed);
    let target = fixture.target_point();
    let mut results = Vec::new();
    for _ in 0..2 {
        fixture.start();
        fixture.move_drag(target);
        fixture.release(target);
        results.push(polite_status_node(fixture.visual.update(|window, cx| {
            fixture.target.read(cx).debug_a11y_snapshot(window, cx)
        })));
    }
    assert_eq!(fixture.final_checks.get(), 2);
    assert_eq!(
        fixture.deliveries.borrow().len(),
        if allowed { 2 } else { 0 }
    );
    if allowed {
        assert!(!results[0].1.is_empty());
    } else {
        assert_eq!(results[0].1, REFUSAL);
    }
    assert!(!results[1].1.is_empty());
    assert_ne!(
        results[0], results[1],
        "same node ID and value suppress the second announcement"
    );
}

#[gpui::test]
fn identical_component_successes_each_update_polite_status(cx: &mut TestAppContext) {
    repeated_component_results(&mut Fixture::new(cx, true), true);
}

#[gpui::test]
fn identical_component_refusals_each_update_polite_status(cx: &mut TestAppContext) {
    repeated_component_results(&mut Fixture::new(cx, true), false);
}
