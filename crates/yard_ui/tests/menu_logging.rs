#[allow(dead_code)]
#[path = "support/menu.rs"]
mod support;

use gpui::{
    InteractiveElement, IntoElement, Modifiers, ParentElement, Styled, TestAppContext, div, point,
    px,
};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    rc::Rc,
    sync::{Arc, Mutex},
};
use support::{Fixture, Rename, button, popover, target};
use tracing::{
    Level, Metadata, Subscriber,
    field::{Field, Visit},
    span,
    subscriber::Interest,
};
use yard_ui::{ContextMenuExt, Menu};

static TRACE_LOCK: Mutex<()> = Mutex::new(());
static DIAGNOSTICS: Mutex<Vec<(log::Level, String)>> = Mutex::new(Vec::new());

struct DiagnosticLogger;

#[ctor::ctor(unsafe)]
fn install_diagnostic_logger() {
    if log::set_logger(&DiagnosticLogger).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

impl log::Log for DiagnosticLogger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("yard_ui")
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            DIAGNOSTICS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push((record.level(), record.args().to_string()));
        }
    }

    fn flush(&self) {}
}

fn take_diagnostic_errors() -> Vec<String> {
    DIAGNOSTICS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .drain(..)
        .filter_map(|(level, message)| (level == log::Level::Error).then_some(message))
        .collect()
}

fn clear_diagnostics() {
    DIAGNOSTICS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}

fn record_contains(record: &Record, needle: &str) -> bool {
    record.name.contains(needle)
        || record
            .fields
            .iter()
            .any(|(key, value)| key.contains(needle) || value.contains(needle))
}

#[derive(Default)]
struct Fields(BTreeMap<String, String>);

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }
}

#[derive(Debug)]
struct Record {
    name: &'static str,
    target: &'static str,
    level: Level,
    fields: BTreeMap<String, String>,
    spans: Vec<&'static str>,
}

impl Record {
    fn new(metadata: &Metadata<'static>, fields: Fields, spans: Vec<&'static str>) -> Self {
        Self {
            name: metadata.name(),
            target: metadata.target(),
            level: *metadata.level(),
            fields: fields.0,
            spans,
        }
    }
    fn field(&self, key: &str) -> Option<&str> {
        self.fields.get(key).map(|value| value.trim_matches('"'))
    }
}

#[derive(Default)]
struct Capture {
    spans: Vec<Record>,
    events: Vec<Record>,
    entered: Vec<span::Id>,
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Capture>>);

impl Subscriber for Trace {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &span::Attributes<'_>) -> span::Id {
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        let mut capture = self.0.lock().unwrap();
        let active: Vec<_> = capture
            .entered
            .iter()
            .map(|id| capture.spans[id.into_u64() as usize - 1].name)
            .collect();
        capture
            .spans
            .push(Record::new(attributes.metadata(), fields, active));
        span::Id::from_u64(capture.spans.len() as u64)
    }
    fn record(&self, span: &span::Id, record: &span::Record<'_>) {
        let mut fields = Fields::default();
        record.record(&mut fields);
        self.0.lock().unwrap().spans[span.into_u64() as usize - 1]
            .fields
            .extend(fields.0);
    }
    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}
    fn enter(&self, span: &span::Id) {
        self.0.lock().unwrap().entered.push(span.clone());
    }
    fn exit(&self, span: &span::Id) {
        let mut capture = self.0.lock().unwrap();
        if let Some(pos) = capture.entered.iter().rposition(|id| id == span) {
            capture.entered.remove(pos);
        }
    }
    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        let mut capture = self.0.lock().unwrap();
        let active: Vec<_> = capture
            .entered
            .iter()
            .map(|id| capture.spans[id.into_u64() as usize - 1].name)
            .collect();
        capture
            .events
            .push(Record::new(event.metadata(), fields, active));
    }
}

#[gpui::test]
fn menus_log_open_sources_run_index_and_close_without_user_labels(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    const SECRET: &str = "private-report-customer-381947";
    let card = Rc::new(RefCell::new(None));
    let mut fixture = Fixture::open(cx, move |host, _, _| {
        div()
            .size_full()
            .relative()
            .child(target(host, SECRET))
            .child(button(host))
            .child(popover(card.clone()))
            .into_any_element()
    });
    let focus = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.target.clone());
    let pointer = fixture.bounds("context-target").center();
    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        fixture.right_click(pointer, Modifiers::default());
        let hover = Trace::default();
        tracing::subscriber::with_default(hover.clone(), || {
            fixture.hover("menu-row-4");
        });
        let hover = hover.0.lock().unwrap();
        let menu_records: Vec<_> = hover
            .spans
            .iter()
            .chain(&hover.events)
            .filter(|record| record.target.starts_with("yard_ui") && record.target.contains("menu"))
            .collect();
        assert!(!menu_records.is_empty(), "hover should emit a menu log");
        for record in menu_records {
            assert_eq!(record.level, Level::TRACE, "{record:?}");
        }
        drop(hover);
        fixture.key("escape");

        fixture.focus(&focus);
        fixture.key("shift-f10");
        fixture.key("tab");
        fixture.click("menu-button-host");
        fixture.click("outside");

        fixture.focus(&focus);
        fixture
            .visual
            .update(|window, cx| yard_ui::show_context_menu_for_element(&focus, window, cx));
        fixture.draw();
        fixture.key("end");
        fixture.key("enter");

        fixture.visual.update(|window, cx| {
            Menu::new("logged-extension")
                .entry("Entry", |_, _| {})
                .open(window, cx, point(px(70.), px(60.)));
        });
        fixture.draw();
        fixture.key("escape");
        fixture.click("popover-trigger-host");
        fixture.key("escape");
    });

    let capture = trace.0.lock().unwrap();
    for (via, id) in [
        ("pointer", "file-actions"),
        ("keyboard", "file-actions"),
        ("button", "file-actions"),
        ("accessibility", "file-actions"),
        ("extension", "logged-extension"),
    ] {
        assert!(
            capture.spans.iter().any(|span| {
                span.name == "menu-open"
                    && span.field("via") == Some(via)
                    && span.field("id") == Some(id)
            }),
            "missing menu-open for {via}"
        );
    }
    assert!(capture.spans.iter().any(|span| {
        span.name == "menu-run"
            && span.field("id") == Some("file-actions")
            && span.field("item") == Some("6")
    }));
    assert!(capture.spans.iter().any(|span| {
        span.name == "popover-open" && span.field("id") == Some("preview-popover")
    }));
    let reasons: Vec<_> = capture
        .events
        .iter()
        .filter(|event| {
            event.level == Level::DEBUG
                && event.target.starts_with("yard_ui")
                && (event.target.contains("menu") || event.target.contains("popover"))
        })
        .filter_map(|event| event.field("reason"))
        .map(str::to_lowercase)
        .collect();
    for reason in ["escape", "tab", "outside", "run"] {
        assert!(
            reasons.iter().any(|logged| logged.contains(reason)),
            "{reason} missing from {reasons:?}"
        );
    }
    for record in capture.spans.iter().chain(&capture.events) {
        assert!(!record.name.contains(SECRET));
        for (key, value) in &record.fields {
            assert!(
                !key.contains(SECRET) && !value.contains(SECRET),
                "user label in {key}"
            );
        }
    }
}

#[gpui::test]
fn menu_action_without_explicit_focus_logs_inside_menu_run(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut fixture = Fixture::open(cx, |host, _, _| {
        let focus = host.target.clone();
        let hits = host.hits.clone();
        div()
            .id("action-log-target")
            .absolute()
            .top(px(55.))
            .left(px(35.))
            .w(px(120.))
            .h(px(34.))
            .track_focus(&focus)
            .on_action(move |_: &Rename, _, _| {
                tracing::debug!(action = "rename", "menu action ran");
                hits.borrow_mut().push("rename");
            })
            .context_menu(|_, _, _| {
                Menu::new("action-no-focus").action("Rename", Box::new(Rename), None)
            })
            .child("Files")
            .into_any_element()
    });

    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        fixture.key("shift-f10");
        fixture.key("enter");
    });

    assert_eq!(
        fixture
            .root
            .read_with(&fixture.visual, |host, _| host.hits.borrow().clone()),
        ["rename"]
    );
    let capture = trace.0.lock().unwrap();
    let handler_event = capture
        .events
        .iter()
        .find(|event| event.field("message") == Some("menu action ran"))
        .expect("action handler should emit a tracing event");
    assert!(
        handler_event.spans.contains(&"menu-run"),
        "action handler logged outside `menu-run`: active spans were {:?}",
        handler_event.spans
    );
}

#[gpui::test]
fn nested_submenu_logs_one_error_with_menu_id_and_without_label(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    const MENU_ID: &str = "nested-submenu-menu";
    const SECRET_SUBMENU: &str = "private-nested-submenu-719283";
    const SECRET_ENTRY: &str = "private-nested-entry-482019";

    let mut fixture = Fixture::open(cx, |_, _, _| div().into_any_element());
    clear_diagnostics();
    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();
        fixture.visual.update(|window, cx| {
            Menu::new(MENU_ID)
                .submenu("Level one", |sub| {
                    sub.entry("Before", |_, _| {})
                        .submenu(SECRET_SUBMENU, |deep| deep.entry(SECRET_ENTRY, |_, _| {}))
                        .entry("After", |_, _| {})
                })
                .open(window, cx, point(px(40.), px(40.)));
        });
        fixture.draw();
        fixture.key("right");
    });

    let diag_errors = take_diagnostic_errors();
    let capture = trace.0.lock().unwrap();
    let trace_errors: Vec<_> = capture
        .events
        .iter()
        .filter(|event| event.level == Level::ERROR && event.target.starts_with("yard_ui"))
        .collect();

    assert!(
        trace_errors.len() <= 1
            && diag_errors.len() <= 1
            && (trace_errors.len() == 1 || diag_errors.len() == 1),
        "expected exactly one ERROR for nested submenu: trace={trace_errors:#?}, log={diag_errors:#?}"
    );
    for event in &trace_errors {
        assert!(
            record_contains(event, MENU_ID),
            "ERROR event must name menu id {MENU_ID:?}: {event:?}"
        );
        assert!(!record_contains(event, SECRET_SUBMENU));
        assert!(!record_contains(event, SECRET_ENTRY));
    }
    for message in &diag_errors {
        assert!(
            message.contains(MENU_ID),
            "ERROR diagnostic must name menu id {MENU_ID:?}: {message:?}"
        );
        assert!(!message.contains(SECRET_SUBMENU));
        assert!(!message.contains(SECRET_ENTRY));
    }
}

#[gpui::test]
fn one_level_submenu_logs_no_error(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut fixture = Fixture::open(cx, |_, _, _| div().into_any_element());
    clear_diagnostics();
    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();
        fixture.visual.update(|window, cx| {
            Menu::new("one-level-menu")
                .submenu("Level one", |sub| sub.entry("Child", |_, _| {}))
                .open(window, cx, point(px(40.), px(40.)));
        });
        fixture.draw();
        fixture.key("right");
        fixture.key("escape");
        fixture.key("escape");
    });

    let diag_errors = take_diagnostic_errors();
    let capture = trace.0.lock().unwrap();
    let trace_errors: Vec<_> = capture
        .events
        .iter()
        .filter(|event| event.level == Level::ERROR && event.target.starts_with("yard_ui"))
        .collect();
    assert!(
        trace_errors.is_empty() && diag_errors.is_empty(),
        "one-level submenu must log no ERROR: trace={trace_errors:#?}, log={diag_errors:#?}"
    );
}

#[gpui::test]
fn removing_popover_trigger_logs_trigger_removed(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let show = Rc::new(std::cell::Cell::new(true));
    let visible = show.clone();
    let card = Rc::new(RefCell::new(None));
    let mut fixture = Fixture::open(cx, move |_, _, _| {
        div()
            .size_full()
            .relative()
            .children(visible.get().then(|| popover(card.clone())))
            .into_any_element()
    });

    clear_diagnostics();
    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();
        fixture.click("popover-trigger-host");
        fixture.bounds("popover-card");

        show.set(false);
        fixture
            .root
            .update(&mut fixture.visual, |_, cx| cx.notify());
        fixture.draw();
        fixture.draw();
    });

    assert!(
        fixture.visual.debug_bounds("popover-card").is_none(),
        "popover must close when its trigger is removed"
    );
    let capture = trace.0.lock().unwrap();
    let closed_trigger_removed = capture.events.iter().any(|event| {
        event.level == Level::DEBUG
            && event.target.starts_with("yard_ui")
            && event.target.contains("popover")
            && event.field("reason") == Some("trigger-removed")
    });
    assert!(
        closed_trigger_removed,
        "expected debug popover close with reason=trigger-removed, got {:#?}",
        capture.events
    );
}
