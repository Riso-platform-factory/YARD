//! Current tracing promises for the six core interactive controls of `yard_ui`
//! that are not already covered by existing logging tests.

yard_log_capture::install_before_main!();

#[allow(dead_code)]
#[path = "support/control_promises.rs"]
mod control_support;
#[allow(dead_code)]
#[path = "support/text_input_state_platform.rs"]
mod platform;

use control_support::{BuildOptions, ControlKind, build_control, run_a11y_action};
use gpui::{
    Context, FocusHandle, InteractiveElement, IntoElement, KeyUpEvent, Keystroke, Modifiers,
    MouseButton, ParentElement, Render, Styled, TestAppContext, VisualTestContext, Window,
    accesskit::Action as A11yAction, div, px, size,
};
use std::rc::Rc;
use tracing::Level;
use yard_log_capture::{TraceGroup, TraceLine};
use yard_ui::v_flex;

struct Snapshot {
    groups: Vec<TraceGroup>,
    lines: Vec<TraceLine>,
}

fn capture_step(f: impl FnOnce()) -> Snapshot {
    yard_log_capture::capture_trace(|trace| {
        f();
        Snapshot {
            groups: trace.groups(),
            lines: trace.lines(),
        }
    })
}

fn capture_a11y_action(kind: ControlKind, disabled: bool, action: A11yAction) -> Snapshot {
    capture_step(|| {
        let _ = run_a11y_action(kind, disabled, true, false, Some(action));
    })
}

struct Host {
    kind: ControlKind,
    disabled: bool,
    with_handler: bool,
    focus: FocusHandle,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex().size_full().p_4().child(build_control(
            self.kind,
            BuildOptions {
                disabled: self.disabled,
                with_handler: self.with_handler,
                focus: Some(self.focus.clone()),
                on_activate: Rc::new(|| {}),
            },
        ))
    }
}

fn open_visual(
    cx: &mut TestAppContext,
    kind: ControlKind,
    disabled: bool,
    with_handler: bool,
) -> (VisualTestContext, FocusHandle) {
    cx.update(yard_ui::init);
    let window = cx.open_window(size(px(360.), px(240.)), move |_, cx| Host {
        kind,
        disabled,
        with_handler,
        focus: cx.focus_handle(),
    });
    let focus = window.read_with(cx, |host, _| host.focus.clone()).unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| {
        window.activate_window();
        window.refresh();
        window.draw(cx).clear(cx);
    });
    (visual, focus)
}

fn press_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .unwrap()
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(KeyUpEvent { keystroke });
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

fn click_control(visual: &mut VisualTestContext, kind: ControlKind) {
    let center = visual
        .debug_bounds(kind.selector())
        .unwrap_or_else(|| panic!("missing bounds for {}", kind.selector()))
        .center();
    let modifiers = Modifiers::default();
    visual.simulate_mouse_move(center, None, modifiers);
    visual.simulate_mouse_down(center, MouseButton::Left, modifiers);
    visual.simulate_mouse_up(center, MouseButton::Left, modifiers);
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

fn field<'a>(
    fields: &'a std::collections::BTreeMap<String, String>,
    name: &str,
) -> Option<&'a str> {
    fields.get(name).map(|value| value.trim_matches('"'))
}

fn assert_refusal(
    snapshot: &Snapshot,
    kind: ControlKind,
    via: &str,
    expected: Option<(&str, &[(&str, &str)])>,
) {
    let refusals: Vec<_> = snapshot
        .lines
        .iter()
        .filter(|event| event.message.contains("refused"))
        .collect();
    match expected {
        None => assert!(
            refusals.is_empty(),
            "disabled {} via {via} emitted unexpected refusal: {refusals:#?}",
            kind.name()
        ),
        Some((message, fields)) => {
            assert_eq!(
                refusals.len(),
                1,
                "disabled {} via {via} must emit one refusal, got {refusals:#?}",
                kind.name()
            );
            let event = refusals[0];
            assert_eq!(event.level, Level::TRACE, "{} via {via}", kind.name());
            assert_eq!(event.message, message, "{} via {via}", kind.name());
            for &(key, value) in fields {
                assert_eq!(
                    field(&event.fields, key),
                    Some(value),
                    "{} via {via} field {key}",
                    kind.name()
                );
            }
            assert_eq!(
                event.fields.len(),
                fields.len(),
                "{} via {via} unexpected extra fields: {:?}",
                kind.name(),
                event.fields
            );
        }
    }
}

#[gpui::test]
fn disabled_refusal_logs(cx: &mut TestAppContext) {
    struct Spec {
        kind: ControlKind,
        pointer: Option<(&'static str, &'static [(&'static str, &'static str)])>,
        focus: Option<(&'static str, &'static [(&'static str, &'static str)])>,
        click: Option<(&'static str, &'static [(&'static str, &'static str)])>,
    }
    let table = [
        Spec {
            kind: ControlKind::Checkbox,
            pointer: Some((
                "form control action refused",
                &[
                    ("control", "checkbox"),
                    ("action", "pointer"),
                    ("reason", "disabled"),
                ],
            )),
            focus: Some((
                "form control action refused",
                &[
                    ("control", "checkbox"),
                    ("action", "focus"),
                    ("reason", "disabled"),
                ],
            )),
            click: Some((
                "form control action refused",
                &[
                    ("control", "checkbox"),
                    ("action", "click"),
                    ("reason", "disabled"),
                ],
            )),
        },
        Spec {
            kind: ControlKind::Switch,
            pointer: Some((
                "form control action refused",
                &[
                    ("control", "switch"),
                    ("action", "pointer"),
                    ("reason", "disabled"),
                ],
            )),
            focus: Some((
                "form control action refused",
                &[
                    ("control", "switch"),
                    ("action", "focus"),
                    ("reason", "disabled"),
                ],
            )),
            click: Some((
                "form control action refused",
                &[
                    ("control", "switch"),
                    ("action", "click"),
                    ("reason", "disabled"),
                ],
            )),
        },
        Spec {
            kind: ControlKind::RadioOption,
            pointer: Some((
                "form control action refused",
                &[
                    ("control", "radio_group"),
                    ("action", "pointer"),
                    ("reason", "disabled"),
                ],
            )),
            focus: Some((
                "form control action refused",
                &[
                    ("control", "radio_group"),
                    ("action", "focus"),
                    ("reason", "disabled"),
                ],
            )),
            click: Some((
                "form control action refused",
                &[
                    ("control", "radio_group"),
                    ("action", "click"),
                    ("reason", "disabled"),
                ],
            )),
        },
        Spec {
            kind: ControlKind::Button,
            pointer: Some(("button pointer refused", &[("reason", "disabled")])),
            focus: None,
            click: Some(("button action refused", &[("reason", "disabled")])),
        },
        Spec {
            kind: ControlKind::IconButton,
            pointer: Some(("button pointer refused", &[("reason", "disabled")])),
            focus: None,
            click: Some(("button action refused", &[("reason", "disabled")])),
        },
        Spec {
            kind: ControlKind::CustomControl,
            pointer: Some(("custom control pointer refused", &[("reason", "disabled")])),
            focus: Some(("custom control focus refused", &[("reason", "disabled")])),
            click: Some((
                "custom control click refused",
                &[("id", "cp-custom-control"), ("reason", "disabled")],
            )),
        },
    ];

    assert_eq!(table.len(), ControlKind::ALL.len());
    for spec in table {
        let (mut visual, _focus) = open_visual(cx, spec.kind, true, true);
        let pointer_snap = capture_step(|| {
            click_control(&mut visual, spec.kind);
        });
        assert_refusal(&pointer_snap, spec.kind, "pointer", spec.pointer);

        let focus_snap = capture_a11y_action(spec.kind, true, A11yAction::Focus);
        assert_refusal(&focus_snap, spec.kind, "a11y focus", spec.focus);

        let click_snap = capture_a11y_action(spec.kind, true, A11yAction::Click);
        assert_refusal(&click_snap, spec.kind, "a11y click", spec.click);
    }
}

#[gpui::test]
fn disabled_button_without_handler_pointer_refusal_logs(cx: &mut TestAppContext) {
    for kind in [ControlKind::Button, ControlKind::IconButton] {
        let (mut visual, _focus) = open_visual(cx, kind, true, false);
        let pointer_snap = capture_step(|| {
            click_control(&mut visual, kind);
        });
        assert_refusal(
            &pointer_snap,
            kind,
            "pointer without handler",
            Some(("button pointer refused", &[("reason", "disabled")])),
        );
    }
}

struct LoadingButtonHost;

impl Render for LoadingButtonHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex().size_full().p_4().child(
            div()
                .debug_selector(|| ControlKind::Button.selector().into())
                .child(
                    yard_ui::Button::new(ControlKind::Button.id(), ControlKind::Button.label())
                        .loading(true)
                        .on_click(|_, _| {}),
                ),
        )
    }
}

#[gpui::test]
fn loading_button_pointer_refusal_logs(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let window = cx.open_window(size(px(360.), px(240.)), |_, _| LoadingButtonHost);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| {
        window.activate_window();
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let snap = capture_step(|| {
        click_control(&mut visual, ControlKind::Button);
    });
    assert_refusal(
        &snap,
        ControlKind::Button,
        "loading pointer",
        Some(("button action refused", &[("reason", "loading")])),
    );
    assert!(
        snap.groups.iter().all(|span| span.name != "button-click"),
        "loading button must not open button-click span"
    );
}

#[gpui::test]
fn activation_groups_and_fields_match_current_behavior(cx: &mut TestAppContext) {
    struct Spec {
        kind: ControlKind,
        group: &'static str,
        control_field: Option<&'static str>,
        a11y_wrapper: Option<&'static str>,
    }
    let table = [
        Spec {
            kind: ControlKind::Checkbox,
            group: "form-control-change",
            control_field: Some("checkbox"),
            a11y_wrapper: Some("form-control-a11y"),
        },
        Spec {
            kind: ControlKind::Switch,
            group: "form-control-change",
            control_field: Some("switch"),
            a11y_wrapper: Some("form-control-a11y"),
        },
        Spec {
            kind: ControlKind::RadioOption,
            group: "form-control-change",
            control_field: Some("radio_group"),
            a11y_wrapper: Some("form-control-a11y"),
        },
        Spec {
            kind: ControlKind::Button,
            group: "button-click",
            control_field: None,
            a11y_wrapper: None,
        },
        Spec {
            kind: ControlKind::IconButton,
            group: "button-click",
            control_field: None,
            a11y_wrapper: None,
        },
    ];

    for spec in table {
        let check = |snap: &Snapshot, via: &str, expect_a11y: bool| {
            let groups: Vec<_> = snap
                .groups
                .iter()
                .filter(|span| span.name == spec.group)
                .collect();
            assert_eq!(
                groups.len(),
                1,
                "{} via {via} must open one {} span, got {groups:#?}",
                spec.kind.name(),
                spec.group
            );
            let span = groups[0];
            assert_eq!(span.level, Level::DEBUG, "{} via {via}", spec.kind.name());
            assert_eq!(
                field(&span.fields, "id"),
                Some(spec.kind.span_id()),
                "{} via {via} id field",
                spec.kind.name()
            );
            if let Some(control) = spec.control_field {
                assert_eq!(
                    field(&span.fields, "control"),
                    Some(control),
                    "{} via {via} control field",
                    spec.kind.name()
                );
            }

            let wrappers: Vec<_> = snap
                .groups
                .iter()
                .filter(|s| s.name == "form-control-a11y")
                .collect();
            if expect_a11y && let Some(wrapper_name) = spec.a11y_wrapper {
                assert_eq!(
                    wrappers.len(),
                    1,
                    "{} via {via} must open one {wrapper_name} span",
                    spec.kind.name()
                );
                let wrapper = wrappers[0];
                assert_eq!(wrapper.level, Level::INFO);
                assert_eq!(field(&wrapper.fields, "control"), spec.control_field);
                assert_eq!(field(&wrapper.fields, "action"), Some("click"));
                let scope = yard_log_capture::group_and_descendants(&snap.groups, wrapper.id);
                assert!(
                    scope.contains(&span.id),
                    "{} via {via}: {} must run inside {wrapper_name}",
                    spec.kind.name(),
                    spec.group
                );
            } else {
                assert!(
                    wrappers.is_empty(),
                    "{} via {via} must not open form-control-a11y: {wrappers:#?}",
                    spec.kind.name()
                );
            }
        };

        let (mut visual, focus) = open_visual(cx, spec.kind, false, true);
        let pointer_snap = capture_step(|| {
            click_control(&mut visual, spec.kind);
        });
        check(&pointer_snap, "pointer", false);

        visual.update(|window, cx| window.focus(&focus, cx));
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        for key in ["enter", "space"] {
            let key_snap = capture_step(|| {
                press_key(&mut visual, key);
            });
            check(&key_snap, key, false);
        }

        let a11y_snap = capture_a11y_action(spec.kind, false, A11yAction::Click);
        check(&a11y_snap, "a11y click", true);
    }
}
