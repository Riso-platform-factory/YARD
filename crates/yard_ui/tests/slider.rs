#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;
#[allow(dead_code)]
#[path = "support/form_controls.rs"]
mod support;

use gpui::{
    App, InteractiveElement, IntoElement, Modifiers, MouseButton, ParentElement, Styled,
    TestAppContext, Window,
    accesskit::{Action, ActionData, Orientation, Role},
    div, point, px,
};
use std::{cell::RefCell, rc::Rc};
use support::Form;
use yard_ui::Slider;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Event {
    Change(f64),
    End(f64),
}

fn open(
    cx: &mut TestAppContext,
    build: impl Fn(f64) -> Slider + 'static,
    initial: f64,
) -> (Form, Rc<RefCell<Vec<Event>>>) {
    let state = Rc::new(RefCell::new(initial));
    let events = Rc::new(RefCell::new(Vec::new()));
    let captured = events.clone();
    let form = Form::open(cx, move || {
        let changed = state.clone();
        let change_events = captured.clone();
        let end_events = captured.clone();
        let value = *state.borrow();
        div()
            .id("slider-fixture")
            .w(px(300.))
            .child(
                build(value)
                    .on_change(move |value, window: &mut Window, _: &mut App| {
                        *changed.borrow_mut() = value;
                        change_events.borrow_mut().push(Event::Change(value));
                        window.refresh();
                    })
                    .on_change_end(move |value, _, _| {
                        end_events.borrow_mut().push(Event::End(value))
                    }),
            )
            .into_any_element()
    });
    (form, events)
}

#[gpui::test]
fn default_slider_keys_drive_changes_and_end_callbacks(cx: &mut TestAppContext) {
    let build = |value| Slider::new("volume", "Volume", value);
    let (mut form, events) = open(cx, build, 50.);
    let tree = a11y::draw_tree(&mut form.visual);
    let (_, node) = a11y::find_in(&tree, a11y::root_id(&tree), Role::Slider, "Volume");
    assert_eq!(node.role(), Role::Slider);
    assert_eq!(node.label(), Some("Volume"));
    assert_eq!(node.orientation(), Some(Orientation::Horizontal));
    assert_eq!(node.min_numeric_value(), Some(0.));
    assert_eq!(node.max_numeric_value(), Some(100.));
    assert_eq!(node.numeric_value(), Some(50.));
    assert_eq!(node.numeric_value_step(), Some(1.));
    assert_eq!(node.numeric_value_jump(), Some(10.));

    form.key("tab");
    let slider_focus = form.focused().unwrap();
    assert_ne!(slider_focus, form.before);
    assert_ne!(slider_focus, form.after);
    assert!(form.ring("slider"));
    for (key, expected) in [
        ("right", 51.),
        ("up", 52.),
        ("left", 51.),
        ("down", 50.),
        ("pageup", 60.),
        ("pagedown", 50.),
        ("home", 0.),
        ("end", 100.),
    ] {
        events.borrow_mut().clear();
        form.key(key);
        assert_eq!(
            *events.borrow(),
            [Event::Change(expected), Event::End(expected)],
            "{key}"
        );
    }
    events.borrow_mut().clear();
    form.key("space");
    form.key("enter");
    assert!(events.borrow().is_empty());
    assert_eq!(form.focused(), Some(slider_focus));
    form.key("tab");
    assert_eq!(form.focused(), Some(form.after.clone()));
}

#[gpui::test]
fn snapping_uses_minimum_as_origin_and_reaches_non_grid_maximum(cx: &mut TestAppContext) {
    let build = |value| {
        Slider::new("size-slider", "Size", value)
            .range(3., 13.)
            .step(4.)
            .large_step(8.)
    };
    for (given, expected) in [(-99., 3.), (6., 7.), (10., 11.), (13., 13.), (99., 13.)] {
        let (mut form, _) = open(cx, build, given);
        let tree = a11y::draw_tree(&mut form.visual);
        let (_, node) = a11y::find_in(&tree, a11y::root_id(&tree), Role::Slider, "Size");
        assert_eq!(node.numeric_value(), Some(expected));
    }
    let (mut form, events) = open(cx, build, 3.);
    form.key("tab");
    form.key("pageup");
    form.key("right");
    form.key("home");
    assert_eq!(
        *events.borrow(),
        [
            Event::Change(11.),
            Event::End(11.),
            Event::Change(13.),
            Event::End(13.),
            Event::Change(3.),
            Event::End(3.),
        ]
    );
}

#[gpui::test]
fn track_press_jumps_drag_continues_outside_and_release_ends_once(cx: &mut TestAppContext) {
    let (mut form, events) = open(cx, |value| Slider::new("drag", "Drag", value), 0.);
    let track = form.bounds("slider-track");
    let middle = track.center();
    let outside = point(track.right() + px(20.), track.bottom() + px(25.));
    form.visual
        .simulate_mouse_down(middle, MouseButton::Left, Modifiers::default());
    assert_eq!(*events.borrow(), [Event::Change(50.)]);
    form.draw();
    form.visual
        .simulate_mouse_move(outside, MouseButton::Left, Modifiers::default());
    assert_eq!(*events.borrow(), [Event::Change(50.), Event::Change(100.)]);
    form.draw();
    form.visual
        .simulate_mouse_up(outside, MouseButton::Left, Modifiers::default());
    form.visual
        .simulate_mouse_move(middle, None, Modifiers::default());
    assert_eq!(
        *events.borrow(),
        [Event::Change(50.), Event::Change(100.), Event::End(100.)]
    );
}

#[gpui::test]
fn accessible_slider_actions_share_change_and_end_callbacks(cx: &mut TestAppContext) {
    let current = Rc::new(RefCell::new(10.));
    let events = Rc::new(RefCell::new(Vec::new()));
    let make_slider = {
        let (current, events) = (current.clone(), events.clone());
        move || {
            let value = *current.borrow();
            let state = current.clone();
            let changes = events.clone();
            let ends = events.clone();
            Slider::new("a11y-slider", "Value", value)
                .on_change(move |value, _, _| {
                    *state.borrow_mut() = value;
                    changes.borrow_mut().push(Event::Change(value));
                })
                .on_change_end(move |value, _, _| ends.borrow_mut().push(Event::End(value)))
        }
    };
    let render = make_slider.clone();
    let mut form = Form::open(cx, move || render().into_any_element());
    let tree = a11y::draw_tree(&mut form.visual);
    let (_, node) = a11y::find_in(&tree, a11y::root_id(&tree), Role::Slider, "Value");
    for (action, data, expected) in [
        (Action::Increment, None, 11.),
        (Action::Decrement, None, 10.),
        (Action::SetValue, Some(ActionData::NumericValue(999.)), 100.),
    ] {
        assert!(node.supports_action(action));
        let slider = make_slider();
        form.visual
            .update(|window, cx| slider.a11y_action(action, data, window, cx));
        assert_eq!(
            *events.borrow(),
            [Event::Change(expected), Event::End(expected)]
        );
        events.borrow_mut().clear();
    }
}

#[gpui::test]
fn disabled_slider_skips_tab_and_refuses_pointer_and_accessibility(cx: &mut TestAppContext) {
    let build = |value| Slider::new("disabled-slider", "Unavailable", value).disabled(true);
    let (mut form, events) = open(cx, build, 5.);
    let tree = a11y::draw_tree(&mut form.visual);
    let (_, node) = a11y::find_in(&tree, a11y::root_id(&tree), Role::Slider, "Unavailable");
    assert!(node.is_disabled());
    form.key("tab");
    assert_eq!(form.focused(), Some(form.after.clone()));
    form.click("slider-track");
    assert_eq!(form.focused(), Some(form.after.clone()));
    let captured = events.clone();
    let slider =
        build(5.).on_change(move |value, _, _| captured.borrow_mut().push(Event::Change(value)));
    form.visual.update(|window, cx| {
        slider.a11y_action(
            Action::SetValue,
            Some(ActionData::NumericValue(50.)),
            window,
            cx,
        );
    });
    assert!(events.borrow().is_empty());
}

#[gpui::test]
fn invalid_sliders_draw_at_start_and_ignore_pointer_and_keys(cx: &mut TestAppContext) {
    let (mut valid, _) = open(
        cx,
        |value| Slider::new("valid-reference", "Range", value),
        0.,
    );
    let start = valid.bounds("slider-thumb").center().x - valid.bounds("slider-track").left();
    for (id, min, max, value) in [
        ("equal-range", 4., 4., 4.),
        ("reverse-range", 8., 2., 4.),
        ("nan-value", 0., 100., f64::NAN),
        ("infinite-value", 0., 100., f64::INFINITY),
    ] {
        let (mut form, events) = open(
            cx,
            move |value| Slider::new(id, "Range", value).range(min, max),
            value,
        );
        assert_eq!(
            form.bounds("slider-thumb").center().x - form.bounds("slider-track").left(),
            start
        );
        form.click("slider-track");
        form.key("tab");
        form.key("right");
        form.key("end");
        assert!(events.borrow().is_empty(), "{id}");
    }
}

#[gpui::test]
fn keys_step_between_off_grid_maximum_and_last_grid_point(cx: &mut TestAppContext) {
    let (mut form, events) = open(
        cx,
        |value| {
            Slider::new("off-grid-keys", "Value", value)
                .range(0., 10.)
                .step(3.)
        },
        0.,
    );
    form.key("tab");
    for (key, expected) in [
        ("end", 10.),
        ("left", 9.),
        ("left", 6.),
        ("right", 9.),
        ("right", 10.),
        ("home", 0.),
        ("right", 3.),
    ] {
        events.borrow_mut().clear();
        form.key(key);
        assert_eq!(
            *events.borrow(),
            [Event::Change(expected), Event::End(expected)],
            "{key}"
        );
    }
}

#[gpui::test]
fn accessibility_steps_between_off_grid_maximum_and_last_grid_point(cx: &mut TestAppContext) {
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut form = Form::open(cx, || div().into_any_element());
    for (value, action, expected) in [
        (10., Action::Decrement, 9.),
        (9., Action::Decrement, 6.),
        (6., Action::Increment, 9.),
        (9., Action::Increment, 10.),
    ] {
        let changes = events.clone();
        let ends = events.clone();
        let slider = Slider::new("off-grid-a11y", "Value", value)
            .range(0., 10.)
            .step(3.)
            .on_change(move |value, _, _| changes.borrow_mut().push(Event::Change(value)))
            .on_change_end(move |value, _, _| ends.borrow_mut().push(Event::End(value)));
        form.visual
            .update(|window, cx| slider.a11y_action(action, None, window, cx));
        assert_eq!(
            *events.borrow(),
            [Event::Change(expected), Event::End(expected)],
            "{action:?} from {value}"
        );
        events.borrow_mut().clear();
    }
}

fn assert_decimal_change(events: &[Event], expected: f64, step: &str) {
    let [Event::Change(changed), Event::End(ended)] = events else {
        panic!("{step}: expected one change and one end event, got {events:?}");
    };
    for actual in [changed, ended] {
        assert!(
            (actual - expected).abs() <= 1e-12,
            "{step}: expected {expected}, got {actual}"
        );
    }
}

#[gpui::test]
fn decimal_slider_keys_step_down_from_the_maximum_without_a_rounding_stop(cx: &mut TestAppContext) {
    let (mut form, events) = open(
        cx,
        |value| {
            Slider::new("decimal-keys", "Value", value)
                .range(0., 0.9)
                .step(0.3)
        },
        0.,
    );
    form.key("tab");
    for (key, expected) in [
        ("end", 0.9),
        ("left", 0.6),
        ("left", 0.3),
        ("right", 0.6),
        ("right", 0.9),
    ] {
        events.borrow_mut().clear();
        form.key(key);
        assert_decimal_change(&events.borrow(), expected, key);
    }
}

#[gpui::test]
fn decimal_slider_accessibility_steps_down_from_the_maximum_without_a_rounding_stop(
    cx: &mut TestAppContext,
) {
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut form = Form::open(cx, || div().into_any_element());
    for (value, action, expected) in [
        (0.9, Action::Decrement, 0.6),
        (0.6, Action::Decrement, 0.3),
        (0.3, Action::Increment, 0.6),
        (0.6, Action::Increment, 0.9),
    ] {
        let changes = events.clone();
        let ends = events.clone();
        let slider = Slider::new("decimal-a11y", "Value", value)
            .range(0., 0.9)
            .step(0.3)
            .on_change(move |value, _, _| changes.borrow_mut().push(Event::Change(value)))
            .on_change_end(move |value, _, _| ends.borrow_mut().push(Event::End(value)));
        form.visual
            .update(|window, cx| slider.a11y_action(action, None, window, cx));
        assert_decimal_change(
            &events.borrow(),
            expected,
            &format!("{action:?} from {value}"),
        );
        events.borrow_mut().clear();
    }
}

#[gpui::test]
fn ten_decimal_steps_reach_each_endpoint_exactly(cx: &mut TestAppContext) {
    let (mut form, events) = open(
        cx,
        |value| {
            Slider::new("decimal-endpoints", "Value", value)
                .range(0., 1.)
                .step(0.1)
        },
        0.,
    );
    form.key("tab");
    let mut ticks = 0;
    for (key, delta) in [("up", 1), ("down", -1)] {
        for _ in 0..10 {
            events.borrow_mut().clear();
            form.key(key);
            ticks += delta;
            let expected = f64::from(ticks) / 10.;
            let events = events.borrow();
            assert_decimal_change(&events, expected, &format!("{key} to {expected}"));
            if expected == 0. || expected == 1. {
                assert_eq!(*events, [Event::Change(expected), Event::End(expected)]);
            }
        }
    }
}

#[gpui::test]
fn pointer_clicks_near_and_at_the_right_edge_commit_the_exact_maximum(cx: &mut TestAppContext) {
    let clicks = [0.99, 1.].map(|fraction| {
        let (mut form, events) = open(
            cx,
            |value| {
                Slider::new("pointer-maximum", "Value", value)
                    .range(0., 0.9)
                    .step(0.3)
            },
            0.,
        );
        let track = form.bounds("slider-track");
        // GPUI excludes the right edge from hit testing. Use the final
        // representable point inside the hitbox for the 100% click.
        let x = if fraction == 1. {
            px(track.right().as_f32().next_down())
        } else {
            track.left() + track.size.width * fraction
        };
        form.visual
            .simulate_click(point(x, track.center().y), Modifiers::default());
        events.take()
    });
    let exact_maximum = || vec![Event::Change(0.9), Event::End(0.9)];
    assert_eq!(
        clicks,
        [exact_maximum(), exact_maximum()],
        "99% and rightmost hit-testable point"
    );
}

#[gpui::test]
fn dragging_across_the_right_edge_does_not_emit_another_change_for_the_same_tick(
    cx: &mut TestAppContext,
) {
    let (mut form, events) = open(
        cx,
        |value| {
            Slider::new("drag-maximum", "Value", value)
                .range(0., 0.9)
                .step(0.3)
        },
        0.,
    );
    let track = form.bounds("slider-track");
    let near = point(track.left() + track.size.width * 0.99, track.center().y);
    let outside = point(track.right() + px(10.), track.center().y);
    form.visual
        .simulate_mouse_down(near, MouseButton::Left, Modifiers::default());
    form.draw();
    form.visual
        .simulate_mouse_move(outside, MouseButton::Left, Modifiers::default());
    form.draw();
    form.visual
        .simulate_mouse_up(outside, MouseButton::Left, Modifiers::default());
    assert_eq!(*events.borrow(), [Event::Change(0.9), Event::End(0.9)]);
}

#[gpui::test]
fn accessible_set_value_emits_the_canonical_tick_and_exact_maximum(cx: &mut TestAppContext) {
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut form = Form::open(cx, || div().into_any_element());
    for (requested, expected) in [(0.3000000000000001, 0.3), (0.8999999999999999, 0.9)] {
        let changes = events.clone();
        let ends = events.clone();
        let slider = Slider::new("a11y-canonical-ticks", "Value", 0.)
            .range(0., 0.9)
            .step(0.3)
            .on_change(move |value, _, _| changes.borrow_mut().push(Event::Change(value)))
            .on_change_end(move |value, _, _| ends.borrow_mut().push(Event::End(value)));
        form.visual.update(|window, cx| {
            slider.a11y_action(
                Action::SetValue,
                Some(ActionData::NumericValue(requested)),
                window,
                cx,
            );
        });
        assert_eq!(
            *events.borrow(),
            [Event::Change(expected), Event::End(expected)],
            "SetValue({requested})"
        );
        events.borrow_mut().clear();
    }
}

#[gpui::test]
fn keys_step_from_the_displayed_tick_when_the_caller_value_is_off_grid(cx: &mut TestAppContext) {
    let cases = [
        (5.9, "right", 8.),
        (5.9, "left", 4.),
        (6.1, "left", 4.),
        (6.1, "right", 8.),
    ];
    let actual = cases.map(|(initial, key, _)| {
        let (mut form, events) = open(
            cx,
            |value| {
                Slider::new("off-grid-caller-keys", "Value", value)
                    .range(0., 10.)
                    .step(2.)
            },
            initial,
        );
        form.key("tab");
        form.key(key);
        events.take()
    });
    let expected = cases.map(|(_, _, value)| vec![Event::Change(value), Event::End(value)]);
    assert_eq!(actual, expected, "cases: {cases:?}");
}

#[gpui::test]
fn accessibility_steps_from_the_displayed_tick_when_the_caller_value_is_off_grid(
    cx: &mut TestAppContext,
) {
    let mut form = Form::open(cx, || div().into_any_element());
    let actions = [Action::Increment, Action::Decrement];
    let actual = actions.map(|action| {
        let events = Rc::new(RefCell::new(Vec::new()));
        let changes = events.clone();
        let ends = events.clone();
        let slider = Slider::new("off-grid-caller-a11y", "Value", 5.9)
            .range(0., 10.)
            .step(2.)
            .on_change(move |value, _, _| changes.borrow_mut().push(Event::Change(value)))
            .on_change_end(move |value, _, _| ends.borrow_mut().push(Event::End(value)));
        form.visual
            .update(|window, cx| slider.a11y_action(action, None, window, cx));
        events.take()
    });
    let expected = [8., 4.].map(|value| vec![Event::Change(value), Event::End(value)]);
    assert_eq!(actual, expected, "actions: {actions:?}");
}

#[gpui::test]
fn a_move_without_the_left_button_ends_a_lost_drag(cx: &mut TestAppContext) {
    let (mut form, events) = open(cx, |value| Slider::new("lost-drag", "Drag", value), 0.);
    let track = form.bounds("slider-track");
    let at_70 = point(track.left() + track.size.width * 0.7, track.center().y);
    let at_20 = point(track.left() + track.size.width * 0.2, track.center().y);
    form.visual
        .simulate_mouse_down(track.center(), MouseButton::Left, Modifiers::default());
    form.draw();
    form.visual
        .simulate_mouse_move(at_70, MouseButton::Left, Modifiers::default());
    form.draw();
    form.visual
        .simulate_mouse_move(at_20, None, Modifiers::default());
    form.draw();
    form.visual
        .simulate_mouse_move(track.center(), None, Modifiers::default());
    assert_eq!(
        *events.borrow(),
        [Event::Change(50.), Event::Change(70.), Event::End(70.)]
    );
}

#[gpui::test]
fn a_release_after_a_lost_drag_does_nothing(cx: &mut TestAppContext) {
    let (mut form, events) = open(
        cx,
        |value| Slider::new("lost-drag-release", "Drag", value),
        0.,
    );
    let track = form.bounds("slider-track");
    let at_70 = point(track.left() + track.size.width * 0.7, track.center().y);
    let outside = point(track.right() + px(20.), track.bottom() + px(25.));
    form.visual
        .simulate_mouse_down(track.center(), MouseButton::Left, Modifiers::default());
    form.draw();
    form.visual
        .simulate_mouse_move(at_70, MouseButton::Left, Modifiers::default());
    form.draw();
    form.visual
        .simulate_mouse_move(outside, None, Modifiers::default());
    assert_eq!(
        *events.borrow(),
        [Event::Change(50.), Event::Change(70.), Event::End(70.)],
        "the lost drag must end before any later mouse release"
    );
    form.draw();
    form.visual
        .simulate_mouse_up(outside, MouseButton::Left, Modifiers::default());
    form.visual
        .simulate_mouse_up(track.center(), MouseButton::Left, Modifiers::default());
    assert_eq!(
        *events.borrow(),
        [Event::Change(50.), Event::Change(70.), Event::End(70.)]
    );
}

#[gpui::test]
fn a_normal_drag_still_ends_once_on_release(cx: &mut TestAppContext) {
    let (mut form, events) = open(cx, |value| Slider::new("normal-drag", "Drag", value), 0.);
    let track = form.bounds("slider-track");
    let at_70 = point(track.left() + track.size.width * 0.7, track.center().y);
    form.visual
        .simulate_mouse_down(track.center(), MouseButton::Left, Modifiers::default());
    form.draw();
    form.visual
        .simulate_mouse_move(at_70, MouseButton::Left, Modifiers::default());
    form.draw();
    form.visual
        .simulate_mouse_up(at_70, MouseButton::Left, Modifiers::default());
    form.visual
        .simulate_mouse_move(track.center(), None, Modifiers::default());
    assert_eq!(
        *events.borrow(),
        [Event::Change(50.), Event::Change(70.), Event::End(70.)]
    );
}

#[gpui::test]
fn a_move_without_a_button_when_no_drag_is_active_does_nothing(cx: &mut TestAppContext) {
    let (mut form, events) = open(cx, |value| Slider::new("idle-move", "Drag", value), 25.);
    let track = form.bounds("slider-track");
    let outside = point(track.right() + px(20.), track.bottom() + px(25.));
    for position in [
        point(track.left(), track.center().y),
        track.center(),
        point(track.right(), track.center().y),
        outside,
    ] {
        form.visual
            .simulate_mouse_move(position, None, Modifiers::default());
    }
    assert!(events.borrow().is_empty());
}
