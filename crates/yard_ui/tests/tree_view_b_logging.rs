#[path = "support/tree_view_part_b.rs"]
mod support;

use gpui::{Modifiers, TestAppContext};
use std::{
    collections::BTreeMap,
    rc::Rc,
    sync::{Arc, Mutex},
    time::Duration,
};
use support::{
    Loader, TestNode, advance, branch, click_row, draw, fixture, focus, lazy, leaf, press_key,
    scripted_loader, show, visible,
};
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use yard_ui::TreeSelectionMode::Multiple;

#[derive(Debug, Default)]
struct Fields(BTreeMap<String, String>);

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.record_str(field, &format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }
}

#[derive(Debug)]
struct Group {
    name: &'static str,
    level: Level,
    fields: Fields,
}

#[derive(Debug)]
struct Line {
    group: Option<u64>,
    level: Level,
    target: &'static str,
    fields: Fields,
}

#[derive(Default, Debug)]
struct Capture {
    groups: Vec<Group>,
    entered: Vec<u64>,
    lines: Vec<Line>,
}

impl Capture {
    fn operations(&self, name: &str) -> impl Iterator<Item = (u64, &Group)> {
        self.groups
            .iter()
            .enumerate()
            .filter_map(move |(index, group)| {
                (group.name == name).then_some((index as u64 + 1, group))
            })
    }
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

    fn new_span(&self, attributes: &Attributes<'_>) -> Id {
        let mut capture = self.0.lock().unwrap();
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        capture.groups.push(Group {
            name: attributes.metadata().name(),
            level: *attributes.metadata().level(),
            fields,
        });
        Id::from_u64(capture.groups.len() as u64)
    }

    fn record(&self, span: &Id, values: &Record<'_>) {
        values.record(&mut self.0.lock().unwrap().groups[span.into_u64() as usize - 1].fields);
    }

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut capture = self.0.lock().unwrap();
        let mut fields = Fields::default();
        event.record(&mut fields);
        let group = event
            .parent()
            .map(Id::into_u64)
            .or_else(|| capture.entered.last().copied());
        capture.lines.push(Line {
            group,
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

static DIAGNOSTICS: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&DiagnosticLogger).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct DiagnosticLogger;

impl log::Log for DiagnosticLogger {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        DIAGNOSTICS.lock().unwrap().push(format!(
            "{} {} {}",
            record.level(),
            record.target(),
            record.args()
        ));
    }

    fn flush(&self) {}
}

fn assert_group(
    capture: &Capture,
    name: &str,
    fields: &[(&str, &str)],
    level: Level,
    message: &str,
) {
    let expected: BTreeMap<_, _> = fields
        .iter()
        .map(|&(key, value)| (key.into(), value.into()))
        .collect();
    assert!(
        capture.operations(name).any(|(id, group)| {
            group.level == Level::INFO
                && group.fields.0 == expected
                && capture.lines.iter().any(|line| {
                    line.group == Some(id)
                        && line.level == level
                        && line
                            .fields
                            .0
                            .get("message")
                            .is_some_and(|value| value == message)
                })
        }),
        "missing {name} {expected:?} with {level} {message}: {capture:?}",
    );
}

fn assert_trace(trace: &Trace, message: &str, action: impl FnOnce()) {
    let start = trace.0.lock().unwrap().lines.len();
    action();
    let capture = trace.0.lock().unwrap();
    let mut levels = capture.lines[start..]
        .iter()
        .filter(|line| {
            line.target.starts_with("yard_ui::")
                && line
                    .fields
                    .0
                    .get("message")
                    .is_some_and(|value| value == message)
        })
        .map(|line| line.level)
        .peekable();
    assert!(levels.peek().is_some(), "missing {message}");
    assert!(
        levels.all(|level| level == Level::TRACE),
        "{message} must be trace-only"
    );
}

#[gpui::test]
fn lazy_and_input_operations_keep_their_groups_levels_and_private_fields(cx: &mut TestAppContext) {
    const PRIVATE_ID: usize = 918_273_645;
    const PRIVATE_CHILD_ID: usize = 918_273_646;
    const PRIVATE_LABEL: &str = "Zyvqx confidential tree label";
    const PRIVATE_DATA: &str = "confidential-tree-application-data";
    const PRIVATE_ERROR: &str = "confidential-tree-loader-error";
    let delay = Duration::from_secs(1);
    let (loader, _loads) = scripted_loader([
        (delay, Ok(vec![leaf(PRIVATE_CHILD_ID)])),
        (delay, Err(PRIVATE_ERROR.into())),
        (delay, Ok(vec![leaf(PRIVATE_CHILD_ID + 1)])),
        (delay, Ok(vec![leaf(40), leaf(40)])),
        (delay, Ok(vec![leaf(PRIVATE_ID)])),
    ]);
    let loader: Loader = Rc::new(move |id, cx| {
        tracing::debug!(target: "tree_test", "loader invoked");
        loader(id, cx)
    });
    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        let siblings = vec![
            TestNode {
                label: PRIVATE_LABEL.into(),
                data: PRIVATE_DATA,
                ..leaf(PRIVATE_ID)
            },
            lazy(1),
            lazy(2),
            lazy(3),
            branch(4, vec![]),
        ];
        let (tree, events, _subscription) =
            fixture(cx, vec![branch(10, siblings)], Multiple, Some(loader));
        let mut visual = show(cx, &tree, 260.);
        focus(&mut visual, &tree);
        press_key(&mut visual, "home");
        press_key(&mut visual, "right");
        press_key(&mut visual, "right");
        press_key(&mut visual, "shift-8->*");
        assert!(
            trace.0.lock().unwrap().lines.iter().any(|line| {
                line.target == "yard_ui::text"
                    && line.level == Level::TRACE
                    && line
                        .fields
                        .0
                        .get("message")
                        .is_some_and(|msg| msg == "rendering label")
                    && line
                        .fields
                        .0
                        .get("color")
                        .is_some_and(|color| color == "Muted")
            }),
            "a pending load renders a muted label",
        );
        visual.update(|_, cx| tree.update(cx, |tree, cx| tree.collapse(&3, cx)));
        draw(&mut visual);
        advance(cx, &mut visual, delay);
        assert_eq!(
            visible(&visual, &tree),
            [
                Some(10),
                Some(PRIVATE_ID),
                Some(1),
                Some(PRIVATE_CHILD_ID),
                Some(2),
                None,
                Some(3),
                Some(4)
            ]
        );

        for _ in 0..2 {
            let start = trace.0.lock().unwrap().lines.len();
            events.borrow_mut().clear();
            visual.update(|_, cx| {
                tree.update(cx, |tree, cx| {
                    tree.reload_children(&1, cx);
                })
            });
            draw(&mut visual);
            advance(cx, &mut visual, delay);
            assert_eq!(
                visible(&visual, &tree),
                [
                    Some(10),
                    Some(PRIVATE_ID),
                    Some(1),
                    Some(PRIVATE_CHILD_ID),
                    Some(2),
                    None,
                    Some(3),
                    Some(4)
                ]
            );
            assert!(visual.read(|cx| tree.read(cx).is_expanded(&1)));
            assert!(
                !events
                    .borrow()
                    .iter()
                    .any(|event| matches!(event, support::Event::ChildrenLoaded { .. }))
            );
            let capture = trace.0.lock().unwrap();
            assert!(
                capture.operations("tree-load-children").any(|(id, _)| {
                    capture.lines[start..]
                        .iter()
                        .any(|line| line.group == Some(id) && line.level == Level::WARN)
                }),
                "duplicate load result must warn in its load group"
            );
        }

        press_key(&mut visual, "home");
        press_key(&mut visual, "right");
        press_key(&mut visual, "enter");
        assert_trace(&trace, "tree selection changed", || {
            click_row(&mut visual, 1, Modifiers::default(), 2);
            press_key(&mut visual, "space");
        });
        assert_trace(&trace, "tree active changed", || {
            press_key(&mut visual, "down")
        });
        assert_trace(&trace, "tree type-to-find matched", || {
            for key in ["z", "y", "v", "q", "x"] {
                press_key(&mut visual, key);
            }
        });
    });

    let capture = trace.0.lock().unwrap();
    let depth = [("depth", "1")];
    for (level, message) in [
        (Level::DEBUG, "loader invoked"),
        (Level::DEBUG, "children loaded"),
        (Level::DEBUG, "children load cancelled"),
        (Level::WARN, "children load failed"),
    ] {
        assert_group(&capture, "tree-load-children", &depth, level, message);
    }

    let invoked_groups: Vec<_> = capture
        .lines
        .iter()
        .filter(|line| line.target == "tree_test")
        .map(|line| line.group.expect("loader called outside its span"))
        .collect();
    let load_groups: Vec<_> = capture
        .operations("tree-load-children")
        .map(|(id, _)| id)
        .collect();
    assert_eq!(load_groups.len(), 5);
    assert_eq!(invoked_groups, load_groups);
    assert_group(
        &capture,
        "tree-expand-siblings",
        &[("depth", "1"), ("expanded", "4")],
        Level::DEBUG,
        "sibling nodes expanded",
    );
    for via in ["key", "click"] {
        assert_group(
            &capture,
            "tree-activate",
            &[("depth", "1"), ("via", via)],
            Level::DEBUG,
            "tree node activated",
        );
    }
    let output = format!("{capture:?}\n{:?}", DIAGNOSTICS.lock().unwrap());
    for secret in [
        PRIVATE_ID.to_string().as_str(),
        PRIVATE_CHILD_ID.to_string().as_str(),
        PRIVATE_LABEL,
        PRIVATE_DATA,
        PRIVATE_ERROR,
        "zyvqx",
    ] {
        assert!(
            !output.contains(secret),
            "tree logs leaked application or input content"
        );
    }
    assert!(
        capture
            .lines
            .iter()
            .filter(|line| line.target.contains("tree_view"))
            .all(|line| {
                !line.fields.0.keys().any(|field| {
                    matches!(
                        field.as_str(),
                        "id" | "label" | "data" | "text" | "key" | "prefix" | "query" | "error"
                    )
                })
            }),
        "tree trace contains a private field"
    );
}
