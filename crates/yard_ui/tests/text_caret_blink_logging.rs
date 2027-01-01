//! Trace logging contract test for caret blink:
//! one `TRACE` event `caret blink` per tick with only the field `on`,
//! carrying no text and no id.

yard_log_capture::install_before_main!();

use gpui::{
    AppContext as _, Entity, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, TestAppContext, VisualTestContext, Window, div, px,
    size,
};
use std::time::Duration;
use tracing::Level;
use yard_ui::{TextArea, TextInput, bind_text_area_keys, bind_text_input_keys, v_flex};

const BLINK: Duration = Duration::from_millis(500);
const SECRET: &str = "sentinel-caret-secret-9f3c7e";

#[derive(Clone, Copy, Debug)]
enum FieldKind {
    Input,
    Area,
}

enum FieldEntity {
    Input(Entity<TextInput>),
    Area(Entity<TextArea>),
}

impl FieldEntity {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        match self {
            Self::Input(e) => e.focus_handle(cx),
            Self::Area(e) => e.focus_handle(cx),
        }
    }

    fn set_text(&self, text: &str, cx: &mut gpui::App) {
        match self {
            Self::Input(e) => e.update(cx, |input, cx| input.set_text(text, cx)),
            Self::Area(e) => e.update(cx, |area, cx| area.set_text(text, cx)),
        }
    }
}

struct Host {
    other: FocusHandle,
    field: FieldEntity,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let element = match &self.field {
            FieldEntity::Input(e) => e.clone().into_any_element(),
            FieldEntity::Area(e) => e.clone().into_any_element(),
        };
        v_flex()
            .size_full()
            .p(px(16.))
            .child(div().id("other").track_focus(&self.other).h(px(20.)))
            .child(div().w(px(320.)).child(element))
    }
}

fn check_kind(cx: &mut TestAppContext, kind: FieldKind) {
    cx.update(|cx| {
        yard_ui::init(cx);
        bind_text_input_keys(cx);
        bind_text_area_keys(cx);
        cx.set_reduce_motion(false);
    });
    let window = cx.open_window(size(px(640.), px(480.)), move |window, cx| {
        let other = cx.focus_handle().tab_stop(true);
        let field = match kind {
            FieldKind::Input => FieldEntity::Input(cx.new(|cx| TextInput::new(window, cx))),
            FieldKind::Area => FieldEntity::Area(cx.new(|cx| TextArea::new(window, cx).rows(4))),
        };
        Host { other, field }
    });
    let (other, focus) = window
        .read_with(cx, |host, cx| {
            (host.other.clone(), host.field.focus_handle(cx))
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| {
        window.activate_window();
        other.focus(window, cx);
        window.refresh();
        window.draw(cx).clear(cx);
    });
    visual.run_until_parked();
    window
        .update(cx, |host, _, cx| host.field.set_text(SECRET, cx))
        .unwrap();
    visual.run_until_parked();

    yard_log_capture::capture_trace(|trace| {
        visual.update(|window, cx| {
            focus.focus(window, cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();

        for _ in 0..3 {
            visual.executor().advance_clock(BLINK);
            visual.run_until_parked();
        }

        let events = trace.lines();
        let blinks: Vec<_> = events
            .iter()
            .filter(|event| event.message == "caret blink")
            .collect();
        assert_eq!(
            blinks.len(),
            3,
            "{kind:?}: expected one `caret blink` trace event per tick, got {events:?}"
        );
        let expected_on = ["false", "true", "false"];
        for (event, expected) in blinks.iter().zip(expected_on) {
            assert_eq!(event.level, Level::TRACE, "{kind:?}: {event:?}");
            assert_eq!(
                event.fields.len(),
                1,
                "{kind:?}: `caret blink` must carry only message and `on`, got {event:?}"
            );
            assert_eq!(
                event.fields.get("on").map(String::as_str),
                Some(expected),
                "{kind:?}: unexpected `on` value in {event:?}"
            );
        }
        trace.assert_absent(
            &[SECRET],
            &format!("{kind:?}: trace output must not contain field text"),
        );
    });

    // No `caret blink` line while the window is inactive.
    yard_log_capture::capture_trace(|trace| {
        visual.deactivate_window();
        for _ in 0..3 {
            visual.executor().advance_clock(BLINK);
            visual.run_until_parked();
        }
        let inactive_blinks: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|event| event.message == "caret blink")
            .collect();
        assert!(
            inactive_blinks.is_empty(),
            "{kind:?}: expected no `caret blink` event while window is inactive, got {inactive_blinks:?}"
        );
    });
    visual.update(|window, _| window.activate_window());
    visual.run_until_parked();

    // No `caret blink` line after blur.
    yard_log_capture::capture_trace(|trace| {
        visual.update(|window, cx| {
            other.focus(window, cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
        for _ in 0..3 {
            visual.executor().advance_clock(BLINK);
            visual.run_until_parked();
        }
        let blur_blinks: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|event| event.message == "caret blink")
            .collect();
        assert!(
            blur_blinks.is_empty(),
            "{kind:?}: expected no `caret blink` event after blur, got {blur_blinks:?}"
        );
    });

    // No `caret blink` line with reduced motion on.
    yard_log_capture::capture_trace(|trace| {
        visual.update(|window, cx| {
            cx.set_reduce_motion(true);
            focus.focus(window, cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
        for _ in 0..3 {
            visual.executor().advance_clock(BLINK);
            visual.run_until_parked();
        }
        let rm_blinks: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|event| event.message == "caret blink")
            .collect();
        assert!(
            rm_blinks.is_empty(),
            "{kind:?}: expected no `caret blink` event with reduced motion, got {rm_blinks:?}"
        );
    });
}

#[gpui::test]
fn caret_blink_logs_only_on_flag_per_tick(cx: &mut TestAppContext) {
    check_kind(cx, FieldKind::Input);
    check_kind(cx, FieldKind::Area);
}
