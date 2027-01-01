#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;
#[path = "support/number_field.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/form_text.rs"]
mod form_text;
#[allow(dead_code)]
#[path = "support/text_area_text_system.rs"]
mod text_system;

use fixture::{Event, Number, focus, open, text, type_text};
use gpui::{
    EntityInputHandler, Focusable, Modifiers, ScrollDelta, ScrollEvent, TestAppContext,
    accesskit::{Action, ActionData, Role},
    point, px,
};
use yard_ui::NumberField;

fn stepper_disabled(editor: &mut Number, key: &str) -> bool {
    let label = editor.view.read(|cx| yard_i18n::t(cx, key));
    let tree = a11y::draw_tree(&mut editor.view);
    a11y::find_in(&tree, a11y::root_id(&tree), Role::Button, &label)
        .1
        .is_disabled()
}

fn click(editor: &mut Number, selector: &'static str) {
    let at = editor.view.debug_bounds(selector).unwrap().center();
    editor.view.simulate_click(at, Modifiers::default());
    editor.draw();
}

#[gpui::test]
fn step_keys_and_buttons_round_and_clamp_and_only_input_is_a_tab_stop(cx: &mut TestAppContext) {
    let mut editor = open(cx, |window, cx| {
        NumberField::new(window, cx)
            .label("Line height")
            .range(0., 2.)
            .step(0.1)
            .precision(1)
            .value(0.2)
    });
    let inner = editor.read(|field| field.input().clone());
    editor.keys("tab");
    editor
        .view
        .update(|window, cx| assert!(inner.focus_handle(cx).is_focused(window)));
    let chrome = editor
        .view
        .debug_bounds("text-field-box")
        .unwrap()
        .dilate(px(4.));
    assert!(editor.view.update(|window, cx| {
        let color = yard_ui::palette(cx).border_focused;
        let scale = window.scale_factor();
        window.painted_quads().iter().any(|quad| {
            quad.border_color == color
                && quad.border_widths.top.as_f32() > 0.
                && chrome.contains(&quad.bounds.origin.map(|value| px(value.as_f32() / scale)))
                && chrome.contains(
                    &quad
                        .bounds
                        .bottom_right()
                        .map(|value| px(value.as_f32() / scale)),
                )
        })
    }));
    for (key, value, shown) in [
        ("up", 0.3, "0.3"),
        ("down", 0.2, "0.2"),
        ("pageup", 1.2, "1.2"),
        ("pagedown", 0.2, "0.2"),
    ] {
        editor.keys(key);
        assert_eq!(editor.read(NumberField::value), value, "{key}");
        assert_eq!(text(&editor), shown, "{key}");
    }
    editor.keys("tab");
    editor
        .view
        .update(|window, _| assert!(editor.after.is_focused(window)));
    click(&mut editor, "number-field-decrement");
    assert_eq!(editor.read(NumberField::value), 0.1);
    click(&mut editor, "number-field-increment");
    assert_eq!(editor.read(NumberField::value), 0.2);

    editor.update(|field, _, cx| field.set_value(-99., cx));
    editor.draw();
    assert_eq!(editor.read(NumberField::value), 0.);
    assert!(stepper_disabled(&mut editor, "yard_ui.decrement"));
    let events = editor.events();
    click(&mut editor, "number-field-decrement");
    assert_eq!(editor.events(), events);
    editor.update(|field, _, cx| field.set_value(99., cx));
    editor.draw();
    assert_eq!(editor.read(NumberField::value), 2.);
    assert!(stepper_disabled(&mut editor, "yard_ui.increment"));
    let events = editor.events();
    click(&mut editor, "number-field-increment");
    assert_eq!(editor.events(), events);
}

#[gpui::test]
fn editing_is_free_until_enter_or_blur_then_validates_and_emits_once(cx: &mut TestAppContext) {
    let mut editor = open(cx, |window, cx| {
        NumberField::new(window, cx)
            .range(-5., 10.)
            .precision(0)
            .value(4.)
    });
    focus(&mut editor);
    for draft in ["", "-", "1."] {
        type_text(&mut editor, draft);
        assert_eq!(text(&editor), draft);
        assert_eq!(editor.read(NumberField::value), 4.);
        assert!(editor.events().is_empty());
    }
    editor.keys("enter");
    assert_eq!(text(&editor), "1");
    assert_eq!(editor.read(NumberField::value), 1.);
    assert_eq!(editor.events(), [Event::Changed(1.), Event::Confirmed(1.)]);
    for invalid in ["", "-", "1,5", "1e0", "1+2"] {
        type_text(&mut editor, invalid);
        assert_eq!(text(&editor), invalid);
        editor.keys("enter");
        assert_eq!(text(&editor), "1");
        assert_eq!(editor.read(NumberField::value), 1.);
    }
    let changed = |editor: &Number| {
        editor
            .events()
            .into_iter()
            .filter(|event| matches!(event, Event::Changed(_)))
            .collect::<Vec<_>>()
    };
    assert_eq!(changed(&editor), [Event::Changed(1.)]);

    for (draft, value) in [("+3.0", 3.), ("90", 10.), ("no", 10.), ("", 10.)] {
        focus(&mut editor);
        type_text(&mut editor, draft);
        editor.keys("tab");
        editor
            .view
            .update(|window, _| assert!(editor.after.is_focused(window)));
        assert_eq!(editor.read(NumberField::value), value, "{draft:?}");
        assert_eq!(text(&editor), value.to_string(), "{draft:?}");
    }
    assert_eq!(
        changed(&editor),
        [Event::Changed(1.), Event::Changed(3.), Event::Changed(10.)]
    );
    focus(&mut editor);
    type_text(&mut editor, "-90");
    editor.keys("enter");
    assert_eq!(text(&editor), "-5");
    assert!(
        editor
            .events()
            .ends_with(&[Event::Changed(-5.), Event::Confirmed(-5.)])
    );
}

#[gpui::test]
fn home_and_end_move_the_caret_and_wheel_leaves_value_alone(cx: &mut TestAppContext) {
    let mut editor = open(cx, |window, cx| {
        NumberField::new(window, cx).range(0., 900.).value(123.)
    });
    let inner = editor.read(|field| field.input().clone());
    let over = editor.view.debug_bounds("text-field-box").unwrap().center();
    for focused in [false, true] {
        if focused {
            focus(&mut editor);
            for (key, caret) in [("home", 0..0), ("end", 3..3)] {
                editor.keys(key);
                let selection = editor.view.update(|window, cx| {
                    inner.update(cx, |input, cx| {
                        input.selected_text_range(true, window, cx).unwrap().range
                    })
                });
                assert_eq!(selection, caret);
            }
        }
        editor.view.simulate_event(ScrollEvent {
            position: over,
            delta: ScrollDelta::Pixels(point(px(0.), px(-50.))),
            ..Default::default()
        });
        assert_eq!(editor.read(NumberField::value), 123.);
        assert!(editor.events().is_empty());
    }
}

#[gpui::test]
fn spinbutton_metadata_and_actions_follow_value_error_and_modes(cx: &mut TestAppContext) {
    let mut editor = open(cx, |window, cx| {
        NumberField::new(window, cx)
            .label("Size")
            .help("In points")
            .range(2., 30.)
            .step(2.)
            .large_step(6.)
            .value(12.)
    });
    editor.update(|field, _, cx| field.set_error(Some("Check size".into()), cx));
    let tree = a11y::draw_tree(&mut editor.view);
    let (_, node) = a11y::find_by_role(&tree, Role::SpinButton);
    assert_eq!(node.role(), Role::SpinButton);
    assert_eq!(node.label(), Some("Size"));
    assert_eq!(node.description(), Some("Check size. In points"));
    assert_eq!(node.numeric_value(), Some(12.));
    assert_eq!(node.min_numeric_value(), Some(2.));
    assert_eq!(node.max_numeric_value(), Some(30.));
    assert_eq!(node.numeric_value_step(), Some(2.));
    assert_eq!(node.numeric_value_jump(), Some(6.));
    assert_eq!(node.value(), Some("12"));
    focus(&mut editor);
    editor.keys("pageup");
    assert_eq!(editor.read(NumberField::value), 18.);
    editor.keys("pagedown");
    for (action, data, expected) in [
        (Action::Increment, None, 14.),
        (Action::Decrement, None, 12.),
        (Action::SetValue, Some(ActionData::NumericValue(99.)), 30.),
        (Action::SetValue, Some(ActionData::Value("8".into())), 8.),
    ] {
        assert!(node.supports_action(action));
        editor.update(|field, window, cx| field.a11y_action(action, data, window, cx));
        assert_eq!(editor.read(NumberField::value), expected);
        assert_eq!(editor.events().last(), Some(&Event::Changed(expected)));
    }
    editor.update(|field, _, cx| field.set_read_only(true, cx));
    let tree = a11y::draw_tree(&mut editor.view);
    let (_, read_only) = a11y::find_by_role(&tree, Role::SpinButton);
    assert!(read_only.is_read_only());
    assert!(!read_only.supports_action(Action::SetValue));
    let events = editor.events();
    editor.keys("up down pageup pagedown");
    click(&mut editor, "number-field-increment");
    editor.update(|field, window, cx| {
        field.a11y_action(Action::Increment, None, window, cx);
        field.a11y_action(
            Action::SetValue,
            Some(ActionData::NumericValue(20.)),
            window,
            cx,
        );
    });
    assert_eq!(editor.read(NumberField::value), 8.);
    assert_eq!(editor.events(), events);

    editor.update(|field, _, cx| {
        field.set_read_only(false, cx);
        field.set_disabled(true, cx);
    });
    let tree = a11y::draw_tree(&mut editor.view);
    assert!(a11y::find_by_role(&tree, Role::SpinButton).1.is_disabled());
    editor
        .view
        .update(|window, cx| editor.before.focus(window, cx));
    editor.keys("tab");
    editor
        .view
        .update(|window, _| assert!(editor.after.is_focused(window)));
    click(&mut editor, "number-field-decrement");
    assert_eq!(editor.read(NumberField::value), 8.);
    assert_eq!(editor.events(), events);
}

#[gpui::test]
fn stepper_button_names_follow_locale_catalogs(cx: &mut TestAppContext) {
    fn catalog(source: &str) -> serde_json::Map<String, serde_json::Value> {
        serde_json::from_str(source).unwrap()
    }
    let en = catalog(include_str!("../locales/en.json"));
    let vi = catalog(include_str!("../locales/vi.json"));
    assert_eq!(en.len(), vi.len());
    assert!(en.keys().all(|key| vi.contains_key(key)));
    assert_eq!(en["decrement"], "Decrement");
    assert_eq!(en["increment"], "Increment");

    cx.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
    });
    let mut editor = open(cx, |window, cx| NumberField::new(window, cx).value(5.));
    for (locale, messages) in [("en", &en), ("vi", &vi)] {
        editor
            .view
            .update(|_, cx| yard_i18n::set_system_locale_for_tests(cx, Some(locale)));
        let tree = a11y::draw_tree(&mut editor.view);
        editor
            .view
            .read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), locale));
        let root = a11y::root_id(&tree);
        let (_, decrement) = a11y::find_in(
            &tree,
            root,
            Role::Button,
            messages["decrement"].as_str().unwrap(),
        );
        let (_, increment) = a11y::find_in(
            &tree,
            root,
            Role::Button,
            messages["increment"].as_str().unwrap(),
        );
        assert_eq!(decrement.label(), messages["decrement"].as_str());
        assert_eq!(increment.label(), messages["increment"].as_str());
    }
}

#[gpui::test]
fn integer_field_uses_the_displayable_maximum_for_every_input_path(cx: &mut TestAppContext) {
    let mut editor = open(cx, |window, cx| {
        NumberField::new(window, cx)
            .range(0., 1.2)
            .step(1.)
            .precision(0)
            .value(1.)
    });
    focus(&mut editor);
    editor.keys("up");
    assert_eq!(
        editor.read(NumberField::value),
        1.,
        "up at the effective maximum"
    );
    click(&mut editor, "number-field-increment");
    editor.update(|field, window, cx| field.a11y_action(Action::Increment, None, window, cx));
    assert_eq!(editor.read(NumberField::value), 1.);
    assert!(editor.events().is_empty());
    assert!(stepper_disabled(&mut editor, "yard_ui.increment"));

    // Start each write below the end so the resulting value depends on the clamp.
    editor.update(|field, _, cx| field.set_value(0., cx));
    editor.update(|field, window, cx| {
        field.a11y_action(
            Action::SetValue,
            Some(ActionData::NumericValue(1.2)),
            window,
            cx,
        );
    });
    assert_eq!(editor.read(NumberField::value), 1.);
    assert_eq!(text(&editor), "1");

    editor.update(|field, _, cx| field.set_value(0., cx));
    focus(&mut editor);
    type_text(&mut editor, "1.2");
    editor.keys("enter");
    assert_eq!(editor.read(NumberField::value), 1.);
    assert_eq!(text(&editor), "1");
    let tree = a11y::draw_tree(&mut editor.view);
    let (_, node) = a11y::find_by_role(&tree, Role::SpinButton);
    assert_eq!(node.min_numeric_value(), Some(0.));
    assert_eq!(node.max_numeric_value(), Some(1.));
}

#[gpui::test]
fn fractional_field_rounds_both_endpoints_inward(cx: &mut TestAppContext) {
    let mut editor = open(cx, |window, cx| {
        NumberField::new(window, cx)
            .range(0.05, 0.95)
            .step(0.1)
            .precision(1)
            .value(0.5)
    });
    focus(&mut editor);
    for (key, steps, expected, rendered, disabled_button) in
        [("down", 5, 0.1, "0.1", 0), ("up", 9, 0.9, "0.9", 1)]
    {
        for _ in 0..steps {
            editor.keys(key);
        }
        assert_eq!(editor.read(NumberField::value), expected, "{key}");
        assert_eq!(text(&editor), rendered);
        let buttons = [
            stepper_disabled(&mut editor, "yard_ui.decrement"),
            stepper_disabled(&mut editor, "yard_ui.increment"),
        ];
        assert!(buttons[disabled_button]);
        assert!(!buttons[1 - disabled_button]);
        let events = editor.events();
        editor.keys(key);
        assert_eq!(editor.events(), events, "stepping beyond {rendered}");
    }
    let tree = a11y::draw_tree(&mut editor.view);
    let (_, node) = a11y::find_by_role(&tree, Role::SpinButton);
    assert_eq!(node.min_numeric_value(), Some(0.1));
    assert_eq!(node.max_numeric_value(), Some(0.9));
}

#[gpui::test]
fn only_the_number_field_box_paints_a_keyboard_focus_border(cx: &mut TestAppContext) {
    let mut editor = open(cx, |window, cx| {
        NumberField::new(window, cx).label("Line height").value(3.)
    });
    editor.keys("tab");
    editor.keys("left");
    editor.draw();
    let inner = editor.read(|field| field.input().clone());
    editor
        .view
        .update(|window, cx| assert!(inner.focus_handle(cx).is_focused(window)));
    form_text::assert_one_field_focus_border(&mut editor.view);
}

#[gpui::test]
fn blur_commit_notifies_the_field_and_draws_the_committed_text_without_a_caret(
    cx: &mut TestAppContext,
) {
    use std::{
        cell::Cell,
        rc::Rc,
        sync::{Arc, Mutex},
    };
    use theme::ActiveTheme;

    let shaped = Arc::new(Mutex::new(Vec::new()));
    let mut headless = TestAppContext::build_with_text_system(
        cx.dispatcher.clone(),
        None,
        Arc::new(text_system::TestTextSystem::RecordShaping(shaped.clone())),
    );
    let mut failures = Vec::new();
    for (draft, expected) in [("1,5", "1.3"), ("8.4", "2.0"), ("+1.6", "1.6")] {
        let mut editor = open(&mut headless, |window, cx| {
            NumberField::new(window, cx)
                .label("Line height")
                .range(1., 2.)
                .precision(1)
                .value(1.3)
        });
        let notifications = Rc::new(Cell::new(0));
        let observed = notifications.clone();
        let entity = editor.entity.clone();
        let _subscription = editor
            .view
            .update(|_, cx| cx.observe(&entity, move |_, _| observed.set(observed.get() + 1)));
        focus(&mut editor);
        type_text(&mut editor, draft);
        // Let the shaping cache discard the old value before observing the blur frame.
        editor.draw();
        editor.draw();
        assert_eq!(text(&editor), draft);
        let bounds = editor.view.debug_bounds("text-field-box").unwrap();
        let has_caret = |editor: &mut Number| {
            editor.view.update(|window, cx| {
                let cursor = cx.theme().players().local().cursor.into();
                let scale = window.scale_factor();
                window.painted_quads().iter().any(|quad| {
                    quad.background == cursor
                        && (quad.bounds.size.width.as_f32() / scale - 2.).abs() < 0.5
                        && bounds.contains(&quad.bounds.center().map(|p| px(p.as_f32() / scale)))
                })
            })
        };
        assert!(
            has_caret(&mut editor),
            "expected a focused caret for {draft:?}"
        );
        notifications.set(0);
        shaped.lock().unwrap().clear();

        editor.keys("tab");
        editor
            .view
            .update(|window, _| assert!(editor.after.is_focused(window)));
        // GPUI delivers blur listeners after painting the focus-transition frame.
        // Process that frame and its follow-up without forcing a refresh.
        editor.view.update(|window, cx| window.draw(cx).clear(cx));
        editor.view.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.draw(cx).clear(cx);
        });
        assert_eq!(
            text(&editor),
            expected,
            "the blur handler committed {draft:?}"
        );
        let lines = shaped.lock().unwrap();
        let notified = notifications.get() > 0;
        let shaped_committed_text = lines.iter().any(|line| line == expected);
        let caret = has_caret(&mut editor);
        if !notified || !shaped_committed_text || caret {
            failures.push((draft, notified, shaped_committed_text, caret));
        }
    }
    assert!(
        failures.is_empty(),
        "draft, notified, shaped committed text, caret painted: {failures:?}"
    );
}
