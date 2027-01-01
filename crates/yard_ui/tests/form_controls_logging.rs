yard_log_capture::install_before_main!();

#[allow(dead_code)]
#[path = "support/form_text.rs"]
mod form_text;
#[allow(dead_code)]
#[path = "support/number_field.rs"]
mod number_fixture;
#[allow(dead_code)]
#[path = "support/form_controls.rs"]
mod support;

use form_text::Editor;
use gpui::{
    IntoElement, Keystroke, Modifiers, MouseButton, ParentElement, Styled, TestAppContext,
    accesskit::Action, div, point, px,
};
use support::Form;
use tracing::Level;
use yard_log_capture::{TraceGroup, TraceLine};
use yard_ui::{CheckState, Checkbox, NumberField, RadioGroup, Slider, Switch, TextInput, v_flex};

/// The `valid` and `clamped` fields of one `number-field-commit` group.
type Commit = (String, String);

struct Capture {
    groups: Vec<TraceGroup>,
    lines: Vec<TraceLine>,
}

fn capture_trace(f: impl FnOnce()) -> Capture {
    yard_log_capture::capture_trace(|trace| {
        f();
        Capture {
            groups: trace.groups(),
            lines: trace.lines(),
        }
    })
}

fn lines_under(captured: &Capture, root_id: u64) -> Vec<&TraceLine> {
    let scope = yard_log_capture::group_and_descendants(&captured.groups, root_id);
    captured
        .lines
        .iter()
        .filter(|event| event.group.is_some_and(|id| scope.contains(&id)))
        .collect()
}

#[gpui::test]
fn form_changes_and_a11y_actions_are_grouped_and_disabled_actions_only_trace(
    cx: &mut TestAppContext,
) {
    let checkbox = || {
        Checkbox::new("logging-checkbox", "Checkbox", CheckState::Unchecked).on_change(|_, _, _| {})
    };
    let mut check = Form::open(cx, move || checkbox().into_any_element());
    let mut switch = Form::open(cx, || {
        Switch::new("logging-switch", "Switch", false)
            .on_toggle(|_, _, _| {})
            .into_any_element()
    });
    let mut radio = Form::open(cx, || {
        RadioGroup::new("logging-radio", "Radio group")
            .option("logging-radio-option", "Option")
            .on_change(|_, _, _| {})
            .into_any_element()
    });
    let captured = capture_trace(|| {
        check.click("checkbox-indicator");
        switch.click("logging-switch");
        radio.click("logging-radio-option");
        check
            .visual
            .update(|window, cx| checkbox().a11y_click(window, cx));
    });
    for (controls, id) in [
        (&["checkbox"][..], "logging-checkbox"),
        (&["switch"][..], "logging-switch"),
        (
            &["radio", "radio-group", "radio_group"][..],
            "logging-radio",
        ),
    ] {
        assert!(
            captured.groups.iter().any(|span| {
                span.name == "form-control-change"
                    && span
                        .fields
                        .get("control")
                        .is_some_and(|value| controls.contains(&value.trim_matches('"')))
                    && span
                        .fields
                        .get("id")
                        .is_some_and(|value| value.trim_matches('"') == id)
                    && lines_under(&captured, span.id)
                        .iter()
                        .any(|event| event.level == Level::DEBUG)
            }),
            "expected form-control-change and a DEBUG event for {id}"
        );
    }
    assert!(
        captured.groups.iter().any(|span| {
            span.name == "form-control-a11y"
                && span
                    .fields
                    .get("control")
                    .is_some_and(|value| value.trim_matches('"') == "checkbox")
                && span
                    .fields
                    .get("action")
                    .is_some_and(|value| value.trim_matches('"').eq_ignore_ascii_case("click"))
        }),
        "the checkbox accessibility click opens its own group"
    );

    let refused = capture_trace(|| {
        check
            .visual
            .update(|window, cx| checkbox().disabled(true).a11y_click(window, cx));
    });
    let mut traced_disabled = false;
    for span in refused
        .groups
        .iter()
        .filter(|entry| entry.target.starts_with("yard_ui"))
    {
        assert_eq!(span.level, Level::TRACE, "{span:?}");
        if span
            .fields
            .values()
            .any(|value| value.trim_matches('"') == "disabled")
        {
            traced_disabled = true;
        }
    }
    for line in refused
        .lines
        .iter()
        .filter(|entry| entry.target.starts_with("yard_ui"))
    {
        assert_eq!(line.level, Level::TRACE, "{line:?}");
        if line.message.contains("disabled")
            || line
                .fields
                .values()
                .any(|value| value.trim_matches('"') == "disabled")
        {
            traced_disabled = true;
        }
    }
    assert!(traced_disabled, "a disabled attempt is traced");

    assert_text_field_limit_logging(cx);
    assert_number_and_slider_logging(cx);
    assert_number_step_and_commit_logging(cx);
    assert_lost_slider_drag_logging(cx);
}

fn assert_text_field_limit_logging(cx: &mut TestAppContext) {
    const TYPED: &str = "form-typed-secret";
    const PASSWORD: &str = "form-password-secret";
    const CLIPPED: &str = "👩🏽‍💻e\u{301}";
    const DISCARDED: &str = "form-discarded-secret";
    let pasted = format!("{CLIPPED}{DISCARDED}");
    let mut editor = Editor::open(cx, TextInput::new);
    editor.focus();
    yard_log_capture::capture_trace(|trace| {
        for (masked, value) in [(false, TYPED), (true, PASSWORD)] {
            editor.update(|input, _, cx| input.set_masked(masked, cx));
            editor.set_text("");
            editor.view.update(|window, cx| {
                window.dispatch_keystroke(
                    Keystroke {
                        key: "a".into(),
                        key_char: Some(value.into()),
                        ..Default::default()
                    },
                    cx,
                );
            });
            assert_eq!(editor.text(), value);
        }
        editor.set_text("");
        editor.update(|input, _, cx| input.set_max_length(Some(2), cx));
        editor.draw();
        editor.paste(&pasted);
        assert_eq!(editor.text(), CLIPPED);

        let logs = Capture {
            groups: trace.groups(),
            lines: trace.lines(),
        };
        let before = pasted.len().to_string();
        let after = CLIPPED.len().to_string();
        assert!(
            logs.groups.iter().any(|span| {
                span.name == "text-field-limit"
                    && span
                        .fields
                        .get("id")
                        .is_some_and(|id| !id.trim_matches('"').is_empty())
                    && lines_under(&logs, span.id).iter().any(|event| {
                        event.level == Level::DEBUG
                            && event.fields.values().any(|field| field == &before)
                            && event.fields.values().any(|field| field == &after)
                    })
            }),
            "expected a text-field-limit span with a DEBUG event carrying both byte lengths"
        );
        trace.assert_absent(
            &[TYPED, PASSWORD, CLIPPED, DISCARDED, &pasted],
            "text field limit log leaked secret",
        );
    });
}

fn assert_number_and_slider_logging(cx: &mut TestAppContext) {
    const ACCEPTED: &str = "617.4291";
    const CLAMPED: &str = "98672.5413";
    const INVALID: &str = "private-invalid-number";
    let mut editor = number_fixture::open(cx, |window, cx| {
        NumberField::new(window, cx)
            .range(0., 999.)
            .precision(4)
            .value(2.)
    });
    let slider = || Slider::new("logging-slider", "Volume", 25.).on_change(|_, _, _| {});
    let mut form = Form::open(cx, move || {
        div().w(px(300.)).child(slider()).into_any_element()
    });
    form.key("tab");

    yard_log_capture::capture_trace(|trace| {
        number_fixture::focus(&mut editor);
        for input in [ACCEPTED, CLAMPED, INVALID] {
            number_fixture::type_text(&mut editor, input);
            editor.keys("enter");
        }
        editor.update(|field, window, cx| field.a11y_action(Action::Decrement, None, window, cx));
        form.key("right");
        form.visual
            .update(|window, cx| slider().a11y_action(Action::Increment, None, window, cx));

        let captured = Capture {
            groups: trace.groups(),
            lines: trace.lines(),
        };
        let commit = |valid: &str, clamped: &str| {
            captured.groups.iter().any(|span| {
                span.name == "number-field-commit"
                    && span
                        .fields
                        .get("id")
                        .is_some_and(|id| !id.trim_matches('"').is_empty())
                    && lines_under(&captured, span.id).iter().any(|event| {
                        event.level == Level::DEBUG
                            && event
                                .fields
                                .get("valid")
                                .is_some_and(|value| value == valid)
                            && event
                                .fields
                                .get("clamped")
                                .is_some_and(|value| value == clamped)
                    })
            })
        };
        assert!(commit("true", "false"), "ordinary valid commit");
        assert!(commit("true", "true"), "clamped commit");
        assert!(commit("false", "false"), "invalid commit");

        for (names, action) in [
            (&["number-field", "number_field", "number"][..], "decrement"),
            (&["slider"][..], "increment"),
        ] {
            assert!(
                captured.groups.iter().any(|span| {
                    span.name == "form-control-change"
                        && span
                            .fields
                            .get("control")
                            .is_some_and(|control| names.contains(&control.trim_matches('"')))
                        && span
                            .fields
                            .get("id")
                            .is_some_and(|id| !id.trim_matches('"').is_empty())
                        && lines_under(&captured, span.id)
                            .iter()
                            .any(|event| event.level == Level::DEBUG)
                }),
                "missing change group for {names:?}"
            );
            assert!(
                captured.groups.iter().any(|span| {
                    span.name == "form-control-a11y"
                        && span
                            .fields
                            .get("control")
                            .is_some_and(|control| names.contains(&control.trim_matches('"')))
                        && span.fields.get("action").is_some_and(|value| {
                            value.trim_matches('"').eq_ignore_ascii_case(action)
                        })
                }),
                "missing accessibility group for {names:?}"
            );
        }
        trace.assert_absent(
            &[ACCEPTED, CLAMPED, INVALID],
            "number/slider log leaked secret",
        );
    });

    let track = form.bounds("slider-track");
    form.visual
        .simulate_mouse_down(track.center(), MouseButton::Left, Modifiers::default());
    form.draw();
    let drag = capture_trace(|| {
        for x in [
            track.left() + track.size.width / 4.,
            track.right() + px(10.),
        ] {
            form.visual.simulate_mouse_move(
                point(x, track.center().y),
                MouseButton::Left,
                Modifiers::default(),
            );
        }
    });
    form.visual
        .simulate_mouse_up(track.center(), MouseButton::Left, Modifiers::default());
    for entry in drag
        .groups
        .iter()
        .filter(|entry| entry.target.starts_with("yard_ui"))
    {
        assert_eq!(entry.level, Level::TRACE, "{entry:?}");
    }
    for entry in drag
        .lines
        .iter()
        .filter(|entry| entry.target.starts_with("yard_ui"))
    {
        assert_eq!(entry.level, Level::TRACE, "{entry:?}");
    }

    let warning = capture_trace(|| {
        let mut bad = Form::open(cx, || {
            v_flex()
                .w(px(300.))
                .child(Slider::new("bad-range-one", "Equal", 4.).range(4., 4.))
                .child(Slider::new("bad-range-two", "Reversed", 4.).range(5., 1.))
                .child(Slider::new("nonfinite-slider", "Non-finite", f64::NAN))
                .into_any_element()
        });
        for _ in 0..4 {
            bad.draw();
        }
    });
    for id in ["bad-range-one", "bad-range-two", "nonfinite-slider"] {
        let count = warning
            .lines
            .iter()
            .filter(|event| {
                let event_has_id = event
                    .fields
                    .get("id")
                    .is_some_and(|value| value.trim_matches('"') == id);
                let ancestor_has_id = event.group.is_some_and(|mut gid| {
                    loop {
                        let Some(group) = warning.groups.iter().find(|g| g.id == gid) else {
                            break false;
                        };
                        if group
                            .fields
                            .get("id")
                            .is_some_and(|value| value.trim_matches('"') == id)
                        {
                            break true;
                        }
                        let Some(parent) = group.parent else {
                            break false;
                        };
                        gid = parent;
                    }
                });
                event.level == Level::WARN && (event_has_id || ancestor_has_id)
            })
            .count();
        assert_eq!(count, 1, "{id} should warn exactly once across redraws");
    }
}

const NUMBER_FIELD_NAMES: [&str; 3] = ["number-field", "number_field", "number"];

/// The `form-control-change` groups of a number field, each with a `DEBUG` line.
fn number_changes(captured: &Capture) -> usize {
    captured
        .groups
        .iter()
        .filter(|span| {
            span.name == "form-control-change"
                && span
                    .fields
                    .get("control")
                    .is_some_and(|control| NUMBER_FIELD_NAMES.contains(&control.trim_matches('"')))
                && span
                    .fields
                    .get("id")
                    .is_some_and(|id| !id.trim_matches('"').is_empty())
                && lines_under(captured, span.id)
                    .iter()
                    .any(|event| event.level == Level::DEBUG)
        })
        .count()
}

/// One entry per `number-field-commit` group: what its `DEBUG` line says, or
/// two empty strings when the group has no id or no such line.
fn number_commits(captured: &Capture) -> Vec<Commit> {
    captured
        .groups
        .iter()
        .filter(|span| span.name == "number-field-commit")
        .map(|span| {
            let named = span
                .fields
                .get("id")
                .is_some_and(|id| !id.trim_matches('"').is_empty());
            lines_under(captured, span.id)
                .into_iter()
                .filter(|event| named && event.level == Level::DEBUG)
                .find_map(|event| {
                    Some((
                        event.fields.get("valid")?.clone(),
                        event.fields.get("clamped")?.clone(),
                    ))
                })
                .unwrap_or_default()
        })
        .collect()
}

/// A step that starts from the text being typed, and `commit(cx)` called by a
/// form: both are a user change (`form-control-change`), only `commit(cx)` is
/// a commit (`number-field-commit` with `valid` and `clamped`), and neither
/// logs the text or a number that comes from it.
fn assert_number_step_and_commit_logging(cx: &mut TestAppContext) {
    const TYPED: &str = "617.4291";
    const STEPPED: &str = "618.4291";
    const CLAMPED: &str = "98672.5413";
    const INVALID: &str = "private-invalid-number";
    const SECRETS: [&str; 4] = [TYPED, STEPPED, CLAMPED, INVALID];
    let commit = |valid: &str, clamped: &str| -> Commit { (valid.to_owned(), clamped.to_owned()) };

    // The field is at its maximum: only the typed number lets `up` change it.
    let mut editor = number_fixture::open(cx, |window, cx| {
        NumberField::new(window, cx)
            .range(0., 999.)
            .precision(4)
            .value(999.)
    });
    number_fixture::focus(&mut editor);

    yard_log_capture::capture_trace(|trace| {
        number_fixture::type_text(&mut editor, TYPED);
        editor.keys("up");
        let captured = Capture {
            groups: trace.groups(),
            lines: trace.lines(),
        };
        assert_eq!(
            number_changes(&captured),
            1,
            "a step from typed text is one user change, in one form-control-change group"
        );
        // A step is a change, not a commit, also when it starts from typed text.
        assert_eq!(
            number_commits(&captured),
            Vec::<Commit>::new(),
            "a step from typed text opens no number-field-commit group"
        );
        trace.assert_absent(&SECRETS, "a step from typed text");
    });
    assert_eq!(editor.read(NumberField::value), 618.4291);

    for (typed, returned, group, changes) in [
        (TYPED, Some(617.4291), commit("true", "false"), 1),
        (CLAMPED, Some(999.), commit("true", "true"), 1),
        (INVALID, None, commit("false", "false"), 0),
    ] {
        let got: Option<f64> = yard_log_capture::capture_trace(|trace| {
            number_fixture::type_text(&mut editor, typed);
            let got = editor.update(|field, _, cx| field.commit(cx));
            let captured = Capture {
                groups: trace.groups(),
                lines: trace.lines(),
            };
            assert_eq!(
                number_commits(&captured),
                [group],
                "commit(cx) opens one number-field-commit group with valid and clamped \
                 (returned {returned:?})"
            );
            assert_eq!(
                number_changes(&captured),
                changes,
                "commit(cx) logs a form-control-change only when the value changes \
                 (returned {returned:?})"
            );
            trace.assert_absent(&SECRETS, "commit(cx)");
            got
        });
        assert_eq!(got, returned, "commit(cx) of a typed text");
    }
}

fn assert_lost_slider_drag_logging(cx: &mut TestAppContext) {
    let mut form = Form::open(cx, || {
        div()
            .w(px(300.))
            .child(
                Slider::new("lost-drag-logging", "Volume", 25.)
                    .on_change(|_, _, _| {})
                    .on_change_end(|_, _, _| {}),
            )
            .into_any_element()
    });
    let track = form.bounds("slider-track");
    let target = point(track.left() + track.size.width * 0.7, track.center().y);
    form.visual
        .simulate_mouse_down(track.center(), MouseButton::Left, Modifiers::default());
    form.draw();
    form.visual
        .simulate_mouse_move(target, MouseButton::Left, Modifiers::default());
    form.draw();

    let captured = capture_trace(|| {
        form.visual
            .simulate_mouse_move(track.center(), None, Modifiers::default());
        form.visual.simulate_mouse_move(
            point(track.left(), track.center().y),
            None,
            Modifiers::default(),
        );
        form.visual
            .simulate_mouse_up(track.center(), MouseButton::Left, Modifiers::default());
    });
    let ended: Vec<_> = captured
        .lines
        .iter()
        .filter(|event| {
            event.target.starts_with("yard_ui")
                && event.level == Level::DEBUG
                && event
                    .message
                    .contains("slider drag ended without a release")
        })
        .collect();
    assert_eq!(
        ended.len(),
        1,
        "expected one DEBUG 'slider drag ended without a release' event, got {:?}",
        captured.lines
    );
    let warnings: Vec<_> = captured
        .lines
        .iter()
        .filter(|event| event.target.starts_with("yard_ui") && event.level <= Level::WARN)
        .collect();
    assert!(
        warnings.is_empty(),
        "expected no WARN or ERROR events when a slider drag ends without a release, got {warnings:?}"
    );
}
