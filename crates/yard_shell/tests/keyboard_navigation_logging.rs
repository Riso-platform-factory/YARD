use gpui::{
    AppContext, FocusHandle, Focusable, InteractiveElement, IntoElement, ParentElement, Styled,
    TestAppContext, VisualTestContext, px, size,
};
use yard_log_capture::{TraceGroup, TraceLine};
use yard_shell::Extension;
use yard_ui::{Button, Modal, ModalView, Section, v_flex};

yard_log_capture::install_before_main!();

fn capture_slice(
    trace: &yard_log_capture::Trace,
    f: impl FnOnce(),
) -> (Vec<TraceGroup>, Vec<TraceLine>) {
    let groups_before = trace.groups().len();
    let lines_before = trace.lines().len();
    f();
    (
        trace.groups()[groups_before..].to_vec(),
        trace.lines()[lines_before..].to_vec(),
    )
}

struct TwoButtonsPane {
    node: String,
}

impl gpui::Render for TwoButtonsPane {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        v_flex()
            .debug_selector(move || format!("CARD-{node}"))
            .size_full()
            .gap_2()
            .p_2()
            .child(Button::new(format!("btn-1-{}", self.node), "One").on_click(|_, _| {}))
            .child(Button::new(format!("btn-2-{}", self.node), "Two").on_click(|_, _| {}))
    }
}

struct TwoButtonsModal {
    focus: FocusHandle,
}

impl TwoButtonsModal {
    fn new(cx: &mut gpui::Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
        }
    }
}

impl gpui::EventEmitter<gpui::DismissEvent> for TwoButtonsModal {}
impl Focusable for TwoButtonsModal {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}
impl ModalView for TwoButtonsModal {}
impl gpui::Render for TwoButtonsModal {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        Modal::new("log-modal")
            .aria_label("Log modal")
            .track_focus(&self.focus)
            .section(
                Section::new().child(
                    v_flex()
                        .gap_2()
                        .p_4()
                        .child(Button::new("m-1", "First").on_click(|_, _| {}))
                        .child(Button::new("m-2", "Second").on_click(|_, _| {})),
                ),
            )
    }
}

fn draw(window: gpui::WindowHandle<yard_shell::Shell>, cx: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} has bounds"));
    visual.simulate_click(bounds.center(), gpui::Modifiers::default());
}

#[gpui::test]
fn keyboard_navigation_logs_trace_only_movements_modal_restore_and_keys_bind_count(
    cx: &mut TestAppContext,
) {
    let all_events = yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();

        // 1. `keys-bind` counts the new `tab` and `shift-tab` bindings.
        let (bind_spans, bind_events) = capture_slice(trace, || {
            let _group = tracing::info_span!("app-init").entered();
            app.update(yard_shell::bind_default_keys);
        });
        let expected_keys_bind_count = app.read(|cx| yard_keymap::binding_specs(cx).len());
        let keys_bind = bind_spans
            .iter()
            .find(|span| span.name == "keys-bind")
            .expect("keys-bind group must open");
        assert!(keys_bind.entered, "`keys-bind` must be entered");
        assert_eq!(keys_bind.level, tracing::Level::INFO);
        assert_eq!(
            keys_bind.fields.get("count").map(String::as_str),
            Some(expected_keys_bind_count.to_string().as_str()),
            "keys-bind count must include tab and shift-tab: {keys_bind:#?}"
        );
        let inside_bind: Vec<&TraceLine> = bind_events
            .iter()
            .filter(|event| event.group == Some(keys_bind.id))
            .collect();
        assert_eq!(
            inside_bind.len(),
            expected_keys_bind_count,
            "one debug line per bound key inside keys-bind: {inside_bind:#?}"
        );
        for (keys, action) in [
            ("tab", "yard::FocusNext"),
            ("shift-tab", "yard::FocusPrevious"),
        ] {
            assert_eq!(
                inside_bind
                    .iter()
                    .filter(|event| {
                        event.level == tracing::Level::DEBUG
                            && event.fields.get("keys").map(|v| v.trim_matches('"')) == Some(keys)
                            && event.fields.get("action").map(|v| v.trim_matches('"'))
                                == Some(action)
                            && event.fields.get("context").map(|v| v.trim_matches('"'))
                                == Some("Shell")
                    })
                    .count(),
                1,
                "keys-bind must log `{keys}` -> `{action}` in Shell once: {inside_bind:#?}"
            );
        }

        // Boot a shell window with two panes.
        app.update(yard_ui::init);
        let ext = app.update(|cx| {
            let ext = Extension::new(cx, "nav_log").unwrap();
            ext.register(cx, "nav_log.pane", &[], |node, _, _, cx| {
                cx.new(|_| TwoButtonsPane {
                    node: node.to_string(),
                })
                .into()
            });
            ext.place_root(cx, "root", "yard.row");
            ext.place(cx, "a", "nav_log.pane", "root", "children");
            ext.place(cx, "b", "nav_log.pane", "root", "children");
            ext
        });
        let window = {
            let __yard_open = app
                .update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
            let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let __yard_out = __yard_slot.clone();
            app.update(|__yard_cx| {
                __yard_cx
                    .spawn(async move |_| {
                        *__yard_out.borrow_mut() = Some(__yard_open.await);
                    })
                    .detach();
            });
            app.run_until_parked();
            __yard_slot
                .borrow_mut()
                .take()
                .expect("window open task completed")
                .unwrap()
        };
        app.simulate_window_resize(window.into(), size(px(800.), px(600.)));
        draw(window, &mut app);
        let mut visual = VisualTestContext::from_window(window.into(), &app);

        // Focus pane `a` and move onto its first button before capturing keystrokes.
        click(&mut visual, "CARD-a");
        draw(window, &mut app);
        visual.simulate_keystrokes("tab");
        draw(window, &mut app);

        // 2. Shell focus movement logs `focus moved` at TRACE only, with no group per keystroke.
        let (shell_move_spans, shell_move_events) = capture_slice(trace, || {
            visual.simulate_keystrokes("tab");
            visual.simulate_keystrokes("shift-tab");
        });
        assert!(
            shell_move_spans.is_empty(),
            "Tab / Shift+Tab must not open a lifecycle group per keystroke: {shell_move_spans:#?}"
        );
        let focus_moved: Vec<&TraceLine> = shell_move_events
            .iter()
            .filter(|event| event.message == "focus moved")
            .collect();
        assert_eq!(
            focus_moved.len(),
            2,
            "expected two `focus moved` trace lines: {shell_move_events:#?}"
        );
        for event in &focus_moved {
            assert_eq!(
                event.level,
                tracing::Level::TRACE,
                "`focus moved` must log at TRACE only: {event:#?}"
            );
            assert_eq!(
                event.group, None,
                "`focus moved` must not sit inside a per-keystroke group: {event:#?}"
            );
            assert!(
                event.fields.contains_key("direction"),
                "`focus moved` must record `direction`: {event:#?}"
            );
        }
        assert!(
            shell_move_events
                .iter()
                .all(|event| event.level == tracing::Level::TRACE),
            "per-keystroke shell focus movement must log at TRACE only: {shell_move_events:#?}"
        );

        // Open a modal over pane `a`.
        draw(window, &mut app);
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                ext.toggle_modal::<TwoButtonsModal>(window, cx, |_, cx| TwoButtonsModal::new(cx));
            })
            .unwrap();
        draw(window, &mut app);
        draw(window, &mut app);

        // 3. Modal focus movement logs `modal focus moved` at TRACE only, with no group per keystroke.
        // Move through the two modal buttons and wrap both forward and backward.
        let (modal_move_spans, modal_move_events) = capture_slice(trace, || {
            visual.simulate_keystrokes("tab"); // -> m-1 (not wrapped)
            visual.simulate_keystrokes("tab"); // -> m-2 (not wrapped)
            visual.simulate_keystrokes("tab"); // -> m-1 (wrapped forward)
            visual.simulate_keystrokes("shift-tab"); // -> m-2 (wrapped backward)
        });
        assert!(
            modal_move_spans.is_empty(),
            "Tab / Shift+Tab inside a modal must not open a group per keystroke: {modal_move_spans:#?}"
        );
        let modal_moved: Vec<&TraceLine> = modal_move_events
            .iter()
            .filter(|event| event.message == "modal focus moved")
            .collect();
        assert_eq!(
            modal_moved.len(),
            4,
            "expected four `modal focus moved` trace lines: {modal_move_events:#?}"
        );
        for event in &modal_moved {
            assert_eq!(
                event.level,
                tracing::Level::TRACE,
                "`modal focus moved` must log at TRACE only: {event:#?}"
            );
            assert_eq!(
                event.group, None,
                "`modal focus moved` must not sit inside a per-keystroke group: {event:#?}"
            );
            assert!(
                event.fields.contains_key("direction"),
                "`modal focus moved` must record `direction`: {event:#?}"
            );
            assert!(
                event.fields.contains_key("wrapped"),
                "`modal focus moved` must record `wrapped`: {event:#?}"
            );
        }
        assert!(
            modal_moved
                .iter()
                .any(|event| event.fields.get("wrapped").map(String::as_str) == Some("false")),
            "expected at least one non-wrapping `modal focus moved`: {modal_moved:#?}"
        );
        assert!(
            modal_moved
                .iter()
                .any(|event| event.fields.get("wrapped").map(String::as_str) == Some("true")),
            "expected at least one wrapping `modal focus moved`: {modal_moved:#?}"
        );
        assert!(
            modal_move_events
                .iter()
                .all(|event| event.level == tracing::Level::TRACE),
            "per-keystroke modal focus movement must log at TRACE only: {modal_move_events:#?}"
        );

        // 4. Closing the modal while earlier focus still exists logs `focus restored` inside `modal-hide`.
        let (restore_spans, restore_events) = capture_slice(trace, || {
            visual.simulate_keystrokes("escape");
        });
        let restore_hide = restore_spans
            .iter()
            .find(|span| span.name == "modal-hide")
            .expect("closing modal opens `modal-hide`");
        assert!(restore_hide.entered, "`modal-hide` must be entered");
        assert_eq!(restore_hide.level, tracing::Level::INFO);
        assert!(
            restore_events.iter().any(|event| {
                event.group == Some(restore_hide.id)
                    && event.level == tracing::Level::DEBUG
                    && event.message == "focus restored"
            }),
            "`modal-hide` must log `focus restored` at DEBUG: {restore_events:#?}"
        );
        assert!(
            !restore_events
                .iter()
                .any(|event| event.message == "focus fell back to shell"),
            "must not log fallback when focus was restored: {restore_events:#?}"
        );
        draw(window, &mut app);

        // 5. Reopen modal over pane `a`, remove pane `a`, then close: logs `focus fell back to shell`.
        click(&mut visual, "CARD-a");
        draw(window, &mut app);
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                ext.toggle_modal::<TwoButtonsModal>(window, cx, |_, cx| TwoButtonsModal::new(cx));
            })
            .unwrap();
        draw(window, &mut app);
        draw(window, &mut app);

        window
            .update(&mut app, |_, window, cx| ext.remove(window, cx, "a"))
            .unwrap();
        draw(window, &mut app);
        draw(window, &mut app);

        let (fallback_spans, fallback_events) = capture_slice(trace, || {
            visual.simulate_keystrokes("escape");
        });
        let fallback_hide = fallback_spans
            .iter()
            .find(|span| span.name == "modal-hide")
            .expect("closing modal with stale focus opens `modal-hide`");
        assert!(fallback_hide.entered, "`modal-hide` must be entered");
        assert_eq!(fallback_hide.level, tracing::Level::INFO);
        assert!(
            fallback_events.iter().any(|event| {
                event.group == Some(fallback_hide.id)
                    && event.level == tracing::Level::DEBUG
                    && event.message == "focus fell back to shell"
            }),
            "`modal-hide` must log `focus fell back to shell` at DEBUG when prior focus is gone: {fallback_events:#?}"
        );
        assert!(
            !fallback_events
                .iter()
                .any(|event| event.message == "focus restored"),
            "must not log `focus restored` when falling back to shell: {fallback_events:#?}"
        );
        trace.lines()
    });

    assert!(
        all_events
            .iter()
            .all(|event| event.level != tracing::Level::ERROR),
        "no ERROR events expected: {all_events:#?}"
    );
}
