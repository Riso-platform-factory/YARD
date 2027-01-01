//! YARD#165 item 7: logging test for `yard_ui::CustomControl`.
//!
//! Contract (`docs/src/development/keyboard-navigation.md`):
//! - A `CustomControl` click runs in a `custom-control-click` span at `DEBUG`
//!   with its `id`.
//! - A disabled control never runs `on_click` and opens no click span.

yard_log_capture::install_before_main!();

use gpui::{
    FocusHandle, InteractiveElement, IntoElement, KeyBinding, KeyUpEvent, Keystroke, Modifiers,
    MouseButton, ParentElement, Render, Styled, TestAppContext, VisualTestContext, Window, div, px,
    size,
};
use std::collections::BTreeSet;
use tracing::Level;
use yard_ui::{CustomControl, Label, v_flex};

gpui::actions!(custom_control_logging_test, [FocusNext]);

const ENABLED_ID: &str = "pin-control";
const DISABLED_ID: &str = "disabled-pin";

struct Page {
    enabled_focus: FocusHandle,
    disabled_focus: FocusHandle,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        v_flex()
            .id("host")
            .key_context("Host")
            .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
            .size_full()
            .p_6()
            .gap_6()
            .items_start()
            .child(
                div().debug_selector(|| "ENABLED".into()).child(
                    CustomControl::new(ENABLED_ID, self.enabled_focus.clone(), "Pin")
                        .on_click(|_, _| {
                            tracing::debug!("handled pin");
                        })
                        .px_3()
                        .py_1()
                        .child(Label::new("Pin")),
                ),
            )
            .child(
                div().debug_selector(|| "DISABLED".into()).child(
                    CustomControl::new(DISABLED_ID, self.disabled_focus.clone(), "Disabled pin")
                        .disabled(true)
                        .on_click(|_, _| {
                            tracing::debug!("handled disabled pin");
                        })
                        .px_3()
                        .py_1()
                        .child(Label::new("Disabled pin")),
                ),
            )
    }
}

fn step_frames(visual: &mut VisualTestContext, frames: usize) {
    for _ in 0..frames {
        visual.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
}

fn press_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .expect("valid keystroke")
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(KeyUpEvent { keystroke });
    step_frames(visual, 1);
}

fn click_selector(visual: &mut VisualTestContext, selector: &'static str) {
    let center = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing debug bounds for {selector:?}"))
        .center();
    let modifiers = Modifiers::default();
    visual.simulate_mouse_move(center, None, modifiers);
    visual.simulate_mouse_down(center, MouseButton::Left, modifiers);
    visual.simulate_mouse_up(center, MouseButton::Left, modifiers);
    step_frames(visual, 1);
}

#[gpui::test]
fn a_click_runs_in_a_custom_control_click_span(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_ui::init(cx);
        cx.bind_keys([KeyBinding::new("tab", FocusNext, Some("Host"))]);
    });
    let window = cx.open_window(size(px(400.), px(240.)), |_, cx| Page {
        enabled_focus: cx.focus_handle(),
        disabled_focus: cx.focus_handle(),
    });
    let (enabled_focus, disabled_focus) = window
        .read_with(cx, |page, _| {
            (page.enabled_focus.clone(), page.disabled_focus.clone())
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    step_frames(&mut visual, 2);

    yard_log_capture::capture_trace(|trace| {
        // Enabled: mouse click, enter, space, and accessibility Click.
        click_selector(&mut visual, "ENABLED");
        visual.update(|window, cx| window.focus(&enabled_focus, cx));
        step_frames(&mut visual, 1);
        press_key(&mut visual, "enter");
        press_key(&mut visual, "space");
        let enabled_control = CustomControl::new(ENABLED_ID, enabled_focus.clone(), "Pin")
            .on_click(|_, _| {
                tracing::debug!("handled pin");
            });
        visual.update(|window, cx| enabled_control.a11y_click(window, cx));

        // Disabled: mouse click and accessibility Click produce no span or event.
        click_selector(&mut visual, "DISABLED");
        let disabled_control =
            CustomControl::new(DISABLED_ID, disabled_focus.clone(), "Disabled pin")
                .disabled(true)
                .on_click(|_, _| {
                    tracing::debug!("handled disabled pin");
                });
        visual.update(|window, cx| disabled_control.a11y_click(window, cx));

        let all_groups = trace.groups();
        let all_lines = trace.lines();
        let clicks: Vec<_> = all_groups
            .iter()
            .filter(|group| group.name == "custom-control-click")
            .collect();
        assert_eq!(
            clicks.len(),
            4,
            "each enabled click path opens one custom-control-click span: {clicks:#?}"
        );
        for group in clicks {
            assert!(
                group.target.starts_with("yard_ui"),
                "span target must be in yard_ui: {group:?}"
            );
            assert_eq!(
                group.level,
                Level::DEBUG,
                "custom-control-click must log at debug: {group:?}"
            );
            assert_eq!(
                group.fields.get("id").map(|v| v.trim_matches('"')),
                Some(ENABLED_ID),
                "custom-control-click must carry the control's id: {group:?}"
            );
            let mut scope_ids = BTreeSet::from([group.id]);
            loop {
                let before = scope_ids.len();
                for candidate in &all_groups {
                    if let Some(parent) = candidate.parent
                        && scope_ids.contains(&parent)
                    {
                        scope_ids.insert(candidate.id);
                    }
                }
                if scope_ids.len() == before {
                    break;
                }
            }
            let events_in_span: Vec<_> = all_lines
                .iter()
                .filter(|event| event.group.is_some_and(|id| scope_ids.contains(&id)))
                .collect();
            assert!(
                events_in_span
                    .iter()
                    .any(|event| event.level == Level::DEBUG && event.message == "handled pin"),
                "the owner's line must run inside the custom-control-click span: {events_in_span:#?}"
            );
            assert!(
                events_in_span
                    .iter()
                    .all(|event| event.level != Level::WARN && event.level != Level::ERROR),
                "an enabled click must not emit WARN or ERROR: {events_in_span:#?}"
            );
        }
        assert!(
            !all_lines
                .iter()
                .any(|event| event.message == "handled disabled pin"),
            "a disabled control must never run on_click: {all_lines:?}"
        );
    });
}
