#![cfg(feature = "dev")]

// Alone in this binary: captures both yard_ui (`rich-text-link-open`) and
// yard_shell (`external-open`) tracing spans/events plus diagnostic logs so no
// other test can race on tracing's callsite cache. Run 20 times once the code exists.

use gpui::{
    AnyElement, Bounds, Context, FocusHandle, InteractiveElement, IntoElement, KeyBinding,
    KeyUpEvent, Keystroke, Modifiers, ParentElement, Pixels, Render, Styled, TestAppContext,
    VisualTestContext, Window,
    accesskit::{Action, Role},
    div, px, size,
};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use yard_ui::{RichText, v_flex};

gpui::actions!(rich_text_shell_logging, [NextStop, PreviousStop]);

#[derive(Clone, Debug)]
struct SpanRecord {
    id: u64,
    level: Level,
    name: &'static str,
    parent_stack: Vec<u64>,
    fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
struct EventRecord {
    level: Level,
    target: &'static str,
    span_stack: Vec<u64>,
    message: String,
    fields: BTreeMap<String, String>,
}

#[derive(Default, Debug)]
struct Captured {
    spans: Vec<SpanRecord>,
    entered: Vec<u64>,
    events: Vec<EventRecord>,
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Captured>>);

#[derive(Default)]
struct FieldMap(BTreeMap<String, String>);

impl Visit for FieldMap {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(
            field.name().to_owned(),
            format!("{value:?}").trim_matches('"').to_owned(),
        );
    }
}

impl Subscriber for Trace {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &Attributes<'_>) -> Id {
        let mut fields = FieldMap::default();
        attributes.record(&mut fields);
        let mut captured = self.0.lock().unwrap();
        let id = captured.spans.len() as u64 + 1;
        let parent_stack = captured.entered.clone();
        captured.spans.push(SpanRecord {
            id,
            level: *attributes.metadata().level(),
            name: attributes.metadata().name(),
            parent_stack,
            fields: fields.0,
        });
        Id::from_u64(id)
    }

    fn record(&self, span: &Id, values: &Record<'_>) {
        let mut fields = FieldMap::default();
        values.record(&mut fields);
        let mut captured = self.0.lock().unwrap();
        let idx = span.into_u64() as usize - 1;
        captured.spans[idx].fields.extend(fields.0);
    }

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut fields = FieldMap::default();
        event.record(&mut fields);
        let message = fields.0.get("message").cloned().unwrap_or_default();
        let mut captured = self.0.lock().unwrap();
        let span_stack = captured.entered.clone();
        captured.events.push(EventRecord {
            level: *event.metadata().level(),
            target: event.metadata().target(),
            span_stack,
            message,
            fields: fields.0,
        });
    }

    fn enter(&self, id: &Id) {
        self.0.lock().unwrap().entered.push(id.into_u64());
    }

    fn exit(&self, id: &Id) {
        assert_eq!(self.0.lock().unwrap().entered.pop(), Some(id.into_u64()));
    }
}

#[derive(Clone, Debug)]
struct DiagnosticRecord {
    target: String,
    line: String,
}

static DIAGNOSTICS: Mutex<Vec<DiagnosticRecord>> = Mutex::new(Vec::new());

struct DiagnosticLogger;

impl log::Log for DiagnosticLogger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("yard")
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            DIAGNOSTICS.lock().unwrap().push(DiagnosticRecord {
                target: record.target().to_owned(),
                line: format!("{} {} {}", record.level(), record.target(), record.args()),
            });
        }
    }

    fn flush(&self) {}
}

fn is_under_test_target(target: &str) -> bool {
    const MODULES: &[&str] = &[
        "yard_ui::dev::rich_text",
        "yard_ui::rich_text",
        "yard_shell::dev::rich_text",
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

    let trace = Trace::default();
    log::set_logger(&DiagnosticLogger).unwrap();
    log::set_max_level(log::LevelFilter::Trace);

    tracing::subscriber::with_default(trace.clone(), || {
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
        // 6. Accessibility Action::Click on refused file: link ("File") through the rendered tree.
        visual.update(|window, cx| {
            let tree = RichText::rendered_a11y_tree("shell-log-links", window, cx)
                .expect("rendered RichText with id exposes an accessibility tree");
            let file_id = tree
                .nodes
                .iter()
                .find(|(_, node)| node.role() == Role::Link && node.label() == Some("File"))
                .expect("rendered File link node")
                .0;
            assert!(RichText::dispatch_a11y_action(
                "shell-log-links",
                file_id,
                Action::Click,
                window,
                cx,
            ));
        });
    });

    let captured = trace.0.lock().unwrap();
    assert!(captured.entered.is_empty());

    let rt_spans: Vec<&SpanRecord> = captured
        .spans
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
        assert_eq!(span.fields.get("via").map(String::as_str), Some(via));
    }

    let ext_spans: Vec<&SpanRecord> = captured
        .spans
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
        assert!(
            ext_span.parent_stack.contains(&rt_span.id),
            "external-open span {} must be nested inside rich-text-link-open {}: {ext_span:#?}",
            ext_span.id,
            rt_span.id
        );
        assert_eq!(ext_span.fields.get("kind").map(String::as_str), Some("url"));
    }

    let events_in = |span_id: u64| -> Vec<&EventRecord> {
        captured
            .events
            .iter()
            .filter(|event| event.span_stack.contains(&span_id))
            .collect()
    };

    // Allowed calls (indices 0 and 4): DEBUG "handed off" with host="example.com", no INFO refusal.
    for idx in [0usize, 4] {
        let events = events_in(ext_spans[idx].id);
        assert_eq!(
            ext_spans[idx].fields.get("scheme").map(String::as_str),
            Some("https")
        );
        assert!(
            events.iter().any(|event| {
                event.level == Level::DEBUG
                    && event.message.contains("handed off")
                    && event.fields.get("host").map(String::as_str) == Some("example.com")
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
        assert_eq!(span.fields.get("scheme").map(String::as_str), Some(scheme));
        let events = events_in(span.id);
        assert!(
            events.iter().any(|event| {
                event.level == Level::INFO
                    && event.message.contains("refused")
                    && event.fields.get("reason").map(String::as_str) == Some(reason)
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
        captured
            .events
            .iter()
            .filter(|event| event.target.starts_with("yard"))
            .all(|event| event.level != Level::ERROR),
        "no ERROR events allowed in rich-text or external-open"
    );

    let diagnostics = DIAGNOSTICS.lock().unwrap();
    let under_test_diagnostics: Vec<&str> = diagnostics
        .iter()
        .filter(|record| is_under_test_target(&record.target))
        .map(|record| record.line.as_str())
        .collect();
    assert!(
        under_test_diagnostics.is_empty(),
        "no diagnostic logs expected from rich-text or external-open: {under_test_diagnostics:?}"
    );

    let all_diagnostics: Vec<&str> = diagnostics
        .iter()
        .map(|record| record.line.as_str())
        .collect();
    let dump = format!("{captured:?}\n{all_diagnostics:?}");
    for secret in [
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
    ] {
        assert!(
            !dump.contains(secret),
            "logs leaked private data `{secret}`:\n{dump}"
        );
    }
}
