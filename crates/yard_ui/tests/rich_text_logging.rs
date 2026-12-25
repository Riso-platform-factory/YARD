// Alone in this binary: captures tracing output and installs the process-wide
// diagnostic logger so no other test can race on tracing's callsite cache.
// Run this test target 20 times in fresh processes once the code exists.

#[allow(dead_code)]
#[path = "support/rich_text.rs"]
mod support;

use gpui::{
    IntoElement, Modifiers, ParentElement, Styled, TestAppContext,
    accesskit::{Action, Role},
    point, px,
};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    rc::Rc,
    sync::{Arc, Mutex},
    time::Duration,
};
use support::Fixture;
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use yard_ui::RichText;

#[derive(Debug, Default)]
struct Fields(BTreeMap<String, String>);

impl Visit for Fields {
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

#[derive(Debug)]
struct Group {
    id: u64,
    name: &'static str,
    level: Level,
    fields: Fields,
}

#[derive(Debug)]
struct Line {
    span_stack: Vec<u64>,
    level: Level,
    target: &'static str,
    fields: Fields,
}

#[derive(Default, Debug)]
struct Captured {
    groups: Vec<Group>,
    entered: Vec<u64>,
    lines: Vec<Line>,
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Captured>>);

impl Subscriber for Trace {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &Attributes<'_>) -> Id {
        let mut captured = self.0.lock().unwrap();
        let id = captured.groups.len() as u64 + 1;
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        captured.groups.push(Group {
            id,
            name: attributes.metadata().name(),
            level: *attributes.metadata().level(),
            fields,
        });
        Id::from_u64(id)
    }

    fn record(&self, span: &Id, values: &Record<'_>) {
        let mut captured = self.0.lock().unwrap();
        let idx = span.into_u64() as usize - 1;
        values.record(&mut captured.groups[idx].fields);
    }

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut captured = self.0.lock().unwrap();
        let mut fields = Fields::default();
        event.record(&mut fields);
        let span_stack = captured.entered.clone();
        captured.lines.push(Line {
            span_stack,
            level: *event.metadata().level(),
            target: event.metadata().target(),
            fields,
        });
    }

    fn enter(&self, span: &Id) {
        self.0.lock().unwrap().entered.push(span.into_u64());
    }

    fn exit(&self, span: &Id) {
        assert_eq!(self.0.lock().unwrap().entered.pop(), Some(span.into_u64()));
    }
}

#[derive(Clone, Debug)]
struct DiagnosticRecord {
    target: String,
    line: String,
}

static DIAGNOSTICS: Mutex<Vec<DiagnosticRecord>> = Mutex::new(Vec::new());

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&DiagnosticLogger).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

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

fn is_rich_text_target(target: &str) -> bool {
    const MODULES: &[&str] = &["yard_ui::rich_text"];
    MODULES.iter().any(|module| {
        target == *module
            || target
                .strip_prefix(module)
                .is_some_and(|rest| rest.starts_with("::"))
    })
}

#[gpui::test]
fn rich_text_link_open_logs_via_and_never_leaks_text_labels_or_urls(cx: &mut TestAppContext) {
    const SECRET_BODY: &str = "classified-release-body";
    const SECRET_CODE: &str = "secret-cli-flag";
    const SECRET_LABEL: &str = "private-link-caption";
    const SECRET_HOST: &str = "private-portal.internal";
    const SECRET_PATH: &str = "confidential/token-98765";
    const SECRET_URL: &str = "https://private-portal.internal/confidential/token-98765?auth=xyz";

    let trace = Trace::default();
    let handled = Rc::new(RefCell::new(Vec::<String>::new()));

    let handled_cb = handled.clone();
    let make_custom = move || {
        let handled = handled_cb.clone();
        RichText::new()
            .id("logged-custom")
            .text(SECRET_BODY)
            .text(" ")
            .code(SECRET_CODE)
            .text(" ")
            .link(SECRET_LABEL, SECRET_URL)
            .on_link(move |url, _, _| handled.borrow_mut().push(url.to_owned()))
    };
    let make_default = || {
        RichText::new()
            .id("logged-default")
            .text(SECRET_BODY)
            .text(" ")
            .link(SECRET_LABEL, SECRET_URL)
            .truncate()
    };

    tracing::subscriber::with_default(trace.clone(), || {
        let mut fixture = Fixture::open(cx, 320., move |_, _| {
            yard_ui::v_flex()
                .gap_2()
                .child(make_custom())
                .child(make_default())
                .into_any_element()
        });

        // Render, layout, truncation, hover (including past tooltip delay), and drag cancel.
        fixture.draw();
        let link = fixture.bounds("logged-custom/link/0");
        fixture
            .visual
            .simulate_mouse_move(link.center(), None, Modifiers::default());
        fixture
            .visual
            .executor()
            .advance_clock(Duration::from_millis(600));
        fixture.visual.run_until_parked();
        fixture.draw();
        fixture.drag(
            point(link.left() + px(2.), link.center().y),
            point(link.left() + px(26.), link.center().y),
        );

        // 1. Click activation -> via="click".
        fixture.click("logged-custom/link/0");

        // 2. Keyboard Enter activation -> via="key".
        fixture.visual.update(|window, cx| {
            window.focus(&fixture.before, cx);
        });
        fixture.draw();
        fixture.key("tab");
        fixture.key("enter");

        // 3. Accessibility Action::Click -> via="a11y" through the rendered tree.
        fixture.visual.update(|window, cx| {
            let tree = RichText::rendered_a11y_tree("logged-custom", window, cx)
                .expect("rendered RichText with id exposes an accessibility tree");
            let (link_id, _) = tree
                .nodes
                .iter()
                .find(|(_, node)| node.role() == Role::Link)
                .expect("rendered RichText exposes its visible Link node");
            assert!(RichText::dispatch_a11y_action(
                "logged-custom",
                *link_id,
                Action::Click,
                window,
                cx,
            ));
        });

        // 4. Default no-opener refusal on click -> still enters rich-text-link-open{via="click"}, no ERROR.
        fixture.click("logged-default/link/0");
    });

    assert_eq!(
        handled.borrow().len(),
        3,
        "click, key, and a11y should each activate the link once"
    );

    let captured = trace.0.lock().unwrap();
    assert!(captured.entered.is_empty(), "all spans must be exited");

    let link_opens: Vec<&Group> = captured
        .groups
        .iter()
        .filter(|group| group.name == "rich-text-link-open")
        .collect();
    assert_eq!(
        link_opens.len(),
        4,
        "expected 4 rich-text-link-open groups (click, key, a11y, default refusal): {link_opens:#?}"
    );

    let vias: Vec<Option<&str>> = link_opens
        .iter()
        .map(|group| {
            assert_eq!(group.level, Level::INFO);
            group.fields.0.get("via").map(String::as_str)
        })
        .collect();
    assert_eq!(
        vias,
        [Some("click"), Some("key"), Some("a11y"), Some("click")]
    );

    // Every rich_text event outside `rich-text-link-open` (layout, truncation, hover, drag, paint)
    // must be TRACE only, and nothing in rich_text may log ERROR.
    let link_open_ids: Vec<u64> = link_opens.iter().map(|group| group.id).collect();
    for line in &captured.lines {
        if is_rich_text_target(line.target) {
            assert_ne!(
                line.level,
                Level::ERROR,
                "rich_text must not log ERROR: {line:?}"
            );
            let inside_link_open = line.span_stack.iter().any(|id| link_open_ids.contains(id));
            if !inside_link_open {
                assert_eq!(
                    line.level,
                    Level::TRACE,
                    "layout/truncation/hover/drag/paint must log at TRACE only: {line:?}"
                );
            }
        }
    }

    let diagnostics = DIAGNOSTICS.lock().unwrap();
    let rich_text_diagnostics: Vec<&str> = diagnostics
        .iter()
        .filter(|record| is_rich_text_target(&record.target))
        .map(|record| record.line.as_str())
        .collect();
    assert!(
        rich_text_diagnostics.is_empty(),
        "rich_text must emit no diagnostic logs during normal use or refusal: {rich_text_diagnostics:?}"
    );

    let all_diagnostics: Vec<&str> = diagnostics
        .iter()
        .map(|record| record.line.as_str())
        .collect();
    let full_dump = format!("{captured:?}\n{all_diagnostics:?}");
    for secret in [
        SECRET_BODY,
        SECRET_CODE,
        SECRET_LABEL,
        SECRET_HOST,
        SECRET_PATH,
        SECRET_URL,
        "token-98765",
        "auth=xyz",
    ] {
        assert!(
            !full_dump.contains(secret),
            "log output leaked `{secret}`:\n{full_dump}"
        );
        for line in &captured.lines {
            for (key, value) in &line.fields.0 {
                assert!(
                    !key.contains(secret) && !value.contains(secret),
                    "event field `{key}` leaked `{secret}`: {line:?}"
                );
            }
        }
    }
}
