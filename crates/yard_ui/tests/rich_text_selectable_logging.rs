// Alone in this binary: captures tracing output and installs the process-wide
// diagnostic logger so no other test can race on tracing's callsite cache.
// Run this test target 20 times in fresh processes once the code exists.

#[allow(dead_code)]
#[path = "support/rich_text_selectable.rs"]
mod support;

use gpui::{
    Modifiers, TestAppContext,
    accesskit::{Action, NodeId, Role, TextPosition, TextSelection},
    point, px,
};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    rc::Rc,
    sync::{Arc, Mutex},
    time::Duration,
};
use support::{SelectableFixture, init_app, range_of};
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use yard_ui::{RichText, SelectableRichText, Span};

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

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.0.insert(field.name().to_owned(), value.to_string());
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
fn selectable_rich_text_copy_and_link_logging_never_leaks_text_urls_or_clipboard(
    cx: &mut TestAppContext,
) {
    const SECRET_BODY: &str = "classified-selectable-body";
    const SECRET_CODE: &str = "secret-selectable-flag";
    const SECRET_LABEL: &str = "private-selectable-caption";
    const SECRET_HOST: &str = "private-selectable.internal";
    const SECRET_PATH: &str = "confidential/token-54321";
    const SECRET_URL: &str =
        "https://private-selectable.internal/confidential/token-54321?auth=secret99";
    const SECRET_CLIPBOARD: &str = "preexisting-clipboard-secret-xyz";

    let trace = Trace::default();
    let handled = Rc::new(RefCell::new(Vec::<String>::new()));

    // Initialize app/keys before entering the subscriber so startup/key-binding logs
    // are separate from interactive rich-text operation logging.
    init_app(cx);

    let handled_cb = handled.clone();
    tracing::subscriber::with_default(trace.clone(), || {
        let mut fixture = SelectableFixture::open_initialized(cx, 360., move |window, cx| {
            let handled = handled_cb.clone();
            SelectableRichText::new(
                RichText::new()
                    .text(SECRET_BODY)
                    .text(" ")
                    .code(SECRET_CODE)
                    .text(" ")
                    .span(Span::new(SECRET_LABEL).bold().link(SECRET_URL)),
                window,
                cx,
            )
            .label("Logged selectable")
            .on_link(move |url, _, _| handled.borrow_mut().push(url.to_owned()))
        });

        let plain = fixture.plain_text();
        let body_range = range_of(&plain, SECRET_BODY);
        let link_range = range_of(&plain, SECRET_LABEL);
        let body_pt = fixture.bounds_for_bytes(body_range.clone())[0].center();
        let link_bounds = fixture.bounds_for_bytes(link_range.clone())[0];

        // Hover over link past tooltip delay, drag selection, double-click, triple-click.
        fixture
            .visual
            .simulate_mouse_move(link_bounds.center(), None, Modifiers::default());
        fixture
            .visual
            .executor()
            .advance_clock(Duration::from_millis(600));
        fixture.visual.run_until_parked();
        fixture.draw();

        fixture.drag(
            point(link_bounds.left() + px(2.), link_bounds.center().y),
            point(link_bounds.left() + px(28.), link_bounds.center().y),
        );
        fixture.multi_click_at(body_pt, 2);
        fixture.multi_click_at(body_pt, 3);
        fixture.key("escape");
        assert!(fixture.selection().is_empty());

        // 1. Empty-selection Copy -> no-op, leaves clipboard untouched, emits NO rich-text-copy group.
        fixture.write_clipboard(SECRET_CLIPBOARD);
        fixture.shortcut("c");
        assert_eq!(fixture.clipboard().as_deref(), Some(SECRET_CLIPBOARD));

        // 2. Keyboard copy of selection -> rich-text-copy{kind="selection", via="key"}.
        fixture.shortcut("a");
        fixture.shortcut("c");
        assert_eq!(fixture.clipboard().as_deref(), Some(plain.as_str()));

        // 3. Context-menu Copy of selection -> rich-text-copy{kind="selection", via="menu"}.
        fixture.right_click_at(body_pt);
        fixture.click_menu_item("Copy");
        fixture.assert_menu_closed();
        assert_eq!(fixture.clipboard().as_deref(), Some(plain.as_str()));

        // 4. Context-menu Copy Link -> rich-text-copy{kind="link", via="menu"}.
        fixture.right_click_at(link_bounds.center());
        fixture.click_menu_item("Copy Link");
        fixture.assert_menu_closed();
        assert_eq!(fixture.clipboard().as_deref(), Some(SECRET_URL));

        // 5. Link activation via click, key, and a11y -> rich-text-link-open{via}.
        fixture.click_at(link_bounds.center());

        fixture.focus_before();
        fixture.key("tab"); // SelectableRichText
        fixture.key("tab"); // link 0
        fixture.key("enter");

        let link_node_id = fixture.update(|text, window, _| {
            text.a11y_tree_update(window)
                .nodes
                .into_iter()
                .find(|(_, node)| node.role() == Role::Link)
                .expect("Document exposes Link node")
                .0
        });
        assert!(fixture.update(|text, window, cx| {
            text.dispatch_a11y_link_action(link_node_id, Action::Click, window, cx)
        }));

        // 6. Stale/invalid a11y SetTextSelection -> refused cleanly, no ERROR.
        assert!(!fixture.update(|text, window, cx| {
            text.set_a11y_selection_by_id(
                TextSelection {
                    anchor: TextPosition {
                        node: NodeId(999_999),
                        character_index: 0,
                    },
                    focus: TextPosition {
                        node: NodeId(999_999),
                        character_index: 0,
                    },
                },
                window,
                cx,
            )
        }));
    });

    assert_eq!(
        handled.borrow().len(),
        3,
        "click, key, and a11y should each activate the link once"
    );

    let captured = trace.0.lock().unwrap();
    assert!(captured.entered.is_empty(), "all spans must be exited");

    let copies: Vec<&Group> = captured
        .groups
        .iter()
        .filter(|group| group.name == "rich-text-copy")
        .collect();
    assert_eq!(
        copies.len(),
        3,
        "expected 3 rich-text-copy groups (selection/key, selection/menu, link/menu): {copies:#?}"
    );
    let copy_fields: Vec<(Option<&str>, Option<&str>)> = copies
        .iter()
        .map(|group| {
            assert_eq!(group.level, Level::INFO);
            (
                group.fields.0.get("kind").map(String::as_str),
                group.fields.0.get("via").map(String::as_str),
            )
        })
        .collect();
    assert_eq!(
        copy_fields,
        [
            (Some("selection"), Some("key")),
            (Some("selection"), Some("menu")),
            (Some("link"), Some("menu")),
        ]
    );

    let link_opens: Vec<&Group> = captured
        .groups
        .iter()
        .filter(|group| group.name == "rich-text-link-open")
        .collect();
    let link_vias: Vec<Option<&str>> = link_opens
        .iter()
        .map(|group| {
            assert_eq!(group.level, Level::INFO);
            group.fields.0.get("via").map(String::as_str)
        })
        .collect();
    assert_eq!(link_vias, [Some("click"), Some("key"), Some("a11y")]);

    // Filter to rich_text module targets: never ERROR, and outside operation groups only TRACE.
    let operation_group_ids: Vec<u64> = captured
        .groups
        .iter()
        .filter(|group| {
            matches!(
                group.name,
                "rich-text-copy" | "rich-text-link-open" | "rich-text-a11y-selection"
            )
        })
        .map(|group| group.id)
        .collect();
    for line in &captured.lines {
        if is_rich_text_target(line.target) {
            assert_ne!(
                line.level,
                Level::ERROR,
                "rich_text must not log ERROR: {line:?}"
            );
            let inside_operation = line
                .span_stack
                .iter()
                .any(|id| operation_group_ids.contains(id));
            if !inside_operation {
                assert_eq!(
                    line.level,
                    Level::TRACE,
                    "layout/hover/drag/paint must log at TRACE only: {line:?}"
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

    // No text, link label, URL, or clipboard content may appear anywhere in logs.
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
        SECRET_CLIPBOARD,
        "token-54321",
        "secret99",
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
