#[allow(dead_code)]
#[path = "../../yard_ui/tests/support/a11y.rs"]
mod a11y;

use gpui::{
    AnyElement, Bounds, Context, FocusHandle, InteractiveElement, IntoElement, KeyBinding,
    KeyUpEvent, Keystroke, Modifiers, ParentElement, Pixels, Render, Styled, TestAppContext,
    VisualTestContext, Window,
    accesskit::{Action, Role},
    div, px, size,
};
use tracing::Level;
use yard_log_capture::{TraceGroup, group_and_descendants};
use yard_ui::{RichText, v_flex};

yard_log_capture::install_before_main!();

gpui::actions!(rich_text_shell_logging, [NextStop, PreviousStop]);

fn field<'a>(group: &'a TraceGroup, name: &str) -> Option<&'a str> {
    group.fields.get(name).map(|v| v.trim_matches('"'))
}

fn is_under_test_target(target: &str) -> bool {
    const MODULES: &[&str] = &[
        "yard_ui::rich_text",
        "yard_shell::rich_text",
        "yard_shell::external_open",
    ];
    MODULES.iter().any(|module| {
        target == *module
            || target
                .strip_prefix(module)
                .is_some_and(|rest| rest.starts_with("::"))
    })
}

struct Host<F> {
    content: F,
    before: FocusHandle,
}

impl<F: Fn(&mut Window, &mut gpui::App) -> AnyElement + 'static> Render for Host<F> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .items_start()
            .gap_3()
            .p_4()
            .key_context("RichTextShellLogHost")
            .on_action(|_: &NextStop, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousStop, window, cx| window.focus_prev(cx))
            .child(div().id("log-before").track_focus(&self.before).h(px(20.)))
            .child(div().w(px(520.)).child((self.content)(window, cx)))
    }
}

fn draw(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    visual.run_until_parked();
}

fn bounds(visual: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("expected `{selector}`"))
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let center = bounds(visual, selector).center();
    visual.simulate_click(center, Modifiers::default());
    draw(visual);
}

fn key(visual: &mut VisualTestContext, keys: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(keys, os)
        .expect("valid keystroke")
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(KeyUpEvent { keystroke });
    draw(visual);
}

#[gpui::test]
fn rich_text_external_open_logs_groups_refusals_and_never_leaks_private_data(
    cx: &mut TestAppContext,
) {
    const SECRET_TEXT: &str = "top-secret-announcement";
    const SECRET_LABEL: &str = "secret-button-label";
    const ALLOWED_URL: &str = "https://example.com/private-doc?session=tok_12345#anchor";
    const JS_URL: &str = "javascript:alert('secret-payload')";
    const FILE_URL: &str = "file:///Users/alice/private-ledger.txt";
    const CRED_URL: &str = "https://alice-secret:pw-9999@example.com/vault";

    yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| {
            yard_shell::init(cx);
            yard_ui::init(cx);
            cx.bind_keys([
                KeyBinding::new("tab", NextStop, Some("RichTextShellLogHost")),
                KeyBinding::new("shift-tab", PreviousStop, Some("RichTextShellLogHost")),
            ]);
        });

        let make_rt = || {
            RichText::new()
                .id("shell-log-links")
                .text(SECRET_TEXT)
                .text(" ")
                .link(SECRET_LABEL, ALLOWED_URL)
                .text(" ")
                .link("JS", JS_URL)
                .text(" ")
                .link("File", FILE_URL)
                .text(" ")
                .link("Creds", CRED_URL)
        };

        let window = cx.open_window(size(px(640.), px(360.)), |_, cx| Host {
            content: move |_: &mut Window, _: &mut gpui::App| make_rt().into_any_element(),
            before: cx.focus_handle().tab_stop(true),
        });
        let before = window.read_with(cx, |host, _| host.before.clone()).unwrap();
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        visual.update(|window, cx| {
            window.activate_window();
            window.focus(&before, cx);
        });
        draw(&mut visual);

        // 1. Allowed click
        click(&mut visual, "shell-log-links/link/0");
        // 2. Refused javascript: click
        click(&mut visual, "shell-log-links/link/1");
        // 3. Refused file: click
        click(&mut visual, "shell-log-links/link/2");
        // 4. Refused credentials click
        click(&mut visual, "shell-log-links/link/3");
        // 5. Keyboard Enter on allowed link 0
        visual.update(|window, cx| window.focus(&before, cx));
        draw(&mut visual);
        key(&mut visual, "tab");
        key(&mut visual, "enter");
        // 6. Accessibility Action::Click on refused file: link ("File") through the drawn tree.
        let drawn = a11y::draw_tree(&mut visual);
        let file_id = drawn
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::Link && node.label() == Some("File"))
            .expect("drawn File link node")
            .0;
        visual.update(|window, cx| {
            assert!(RichText::dispatch_a11y_action(
                "shell-log-links",
                file_id,
                Action::Click,
                window,
                cx,
            ));
        });

        let groups = trace.groups();
        let lines = trace.lines();

        let rt_spans: Vec<&TraceGroup> = groups
            .iter()
            .filter(|span| span.name == "rich-text-link-open")
            .collect();
        assert_eq!(
            rt_spans.len(),
            6,
            "expected 6 rich-text-link-open spans: {rt_spans:#?}"
        );

        let expected_vias = ["click", "click", "click", "click", "key", "a11y"];
        for (span, via) in rt_spans.iter().zip(expected_vias) {
            assert_eq!(span.level, Level::INFO);
            assert!(span.entered, "rich-text-link-open span was not entered");
            assert_eq!(field(span, "via"), Some(via));
        }

        let ext_spans: Vec<&TraceGroup> = groups
            .iter()
            .filter(|span| span.name == "external-open")
            .collect();
        assert_eq!(
            ext_spans.len(),
            6,
            "each link open must go through external-open: {ext_spans:#?}"
        );

        // Every external-open span sits inside its corresponding rich-text-link-open span.
        for (rt_span, ext_span) in rt_spans.iter().zip(&ext_spans) {
            assert!(ext_span.entered, "external-open span was not entered");
            let descendants = group_and_descendants(&groups, rt_span.id);
            assert!(
                descendants.contains(&ext_span.id),
                "external-open span {} must be nested inside rich-text-link-open {}: {ext_span:#?}",
                ext_span.id,
                rt_span.id
            );
            assert_eq!(field(ext_span, "kind"), Some("url"));
        }

        let events_in = |span_id: u64| {
            let ids = group_and_descendants(&groups, span_id);
            lines
                .iter()
                .filter(|event| event.group.is_some_and(|id| ids.contains(&id)))
                .collect::<Vec<_>>()
        };

        // Allowed calls (indices 0 and 4): DEBUG "handed off" with host="example.com", no INFO refusal.
        for idx in [0usize, 4] {
            let events = events_in(ext_spans[idx].id);
            assert_eq!(field(ext_spans[idx], "scheme"), Some("https"));
            assert!(
                events.iter().any(|event| {
                    event.level == Level::DEBUG
                        && event.message.contains("handed off")
                        && event.fields.get("host").map(|v| v.trim_matches('"'))
                            == Some("example.com")
                }),
                "allowed call {idx} must log DEBUG handed off with host: {events:#?}"
            );
            assert!(
                !events
                    .iter()
                    .any(|event| event.level == Level::INFO && event.message.contains("refused")),
                "allowed call {idx} must not log refusal"
            );
        }

        // Refused calls (indices 1, 2, 3, 5): INFO "refused" inside external-open, no "handed off", no ERROR.
        let expected_refusals = [
            (1usize, "javascript", "scheme not allowed"),
            (2usize, "file", "scheme not allowed"),
            (3usize, "https", "invalid URL"),
            (5usize, "file", "scheme not allowed"),
        ];
        for (idx, scheme, reason) in expected_refusals {
            let span = ext_spans[idx];
            assert_eq!(field(span, "scheme"), Some(scheme));
            let events = events_in(span.id);
            assert!(
                events.iter().any(|event| {
                    event.level == Level::INFO
                        && event.message.contains("refused")
                        && event.fields.get("reason").map(|v| v.trim_matches('"')) == Some(reason)
                }),
                "refused call {idx} must log INFO refused with reason={reason:?}: {events:#?}"
            );
            assert!(
                !events
                    .iter()
                    .any(|event| event.message.contains("handed off")),
                "refused call {idx} must not hand off to GPUI"
            );
        }

        assert!(
            lines
                .iter()
                .filter(|event| event.target.starts_with("yard"))
                .all(|event| event.level != Level::ERROR),
            "no ERROR events allowed in rich-text or external-open"
        );

        let under_test_diagnostics: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| is_under_test_target(&record.target))
            .collect();
        assert!(
            under_test_diagnostics.is_empty(),
            "no diagnostic logs expected from rich-text or external-open: {under_test_diagnostics:?}"
        );

        trace.assert_absent(
            &[
                SECRET_TEXT,
                SECRET_LABEL,
                "private-doc",
                "tok_12345",
                "anchor",
                "secret-payload",
                "private-ledger.txt",
                "alice-secret",
                "pw-9999",
                "vault",
            ],
            "logs leaked private data",
        );
    });
}
