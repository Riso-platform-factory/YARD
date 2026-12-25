#[path = "support/tree_view.rs"]
mod support;
#[path = "support/virtual_list.rs"]
mod visual_support;

use gpui::{AppContext, IntoElement, TestAppContext, VisualTestContext};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use support::{TestNode, TestTree, branch, leaf, viewport};
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use visual_support::{draw_once, open};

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

    fn has_level(&self, group: u64, level: Level) -> bool {
        self.lines
            .iter()
            .any(|line| line.group == Some(group) && line.level == level)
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

fn assert_group(capture: &Capture, name: &str, fields: &[(&str, &str)], level: Level) {
    let expected = fields
        .iter()
        .map(|&(key, value)| (key.into(), value.into()))
        .collect();
    let (id, group) = capture
        .operations(name)
        .find(|(_, group)| group.fields.0 == expected)
        .unwrap_or_else(|| panic!("missing {name} with {expected:?}: {capture:?}"));
    assert_eq!(group.level, Level::INFO);
    assert!(
        capture.has_level(id, level),
        "missing {level} inside {group:?}: {capture:?}"
    );
}

fn assert_disclosure_icons(trace: &Trace, visual: &mut VisualTestContext, expected: &[&str]) {
    let start = trace.0.lock().unwrap().lines.len();
    draw_once(visual);
    let capture = trace.0.lock().unwrap();
    let mut icons: Vec<_> = capture.lines[start..]
        .iter()
        .filter(|line| {
            line.target == "yard_ui::icon::paint"
                && line
                    .fields
                    .0
                    .get("message")
                    .is_some_and(|msg| msg == "rendering icon")
        })
        .map(|line| line.fields.0["id"].as_str())
        .collect();
    icons.sort_unstable();
    assert_eq!(icons, expected);
}

// The diagnostic logger and shared tracing callsites occupy their own binary.
#[gpui::test]
fn tree_operations_group_safe_fields_and_rendering_stays_at_trace(cx: &mut TestAppContext) {
    const PRIVATE_ID: usize = 918_273_645;
    const PRIVATE_LABEL: &str = "private-tree-label";
    const PRIVATE_DATA: &str = "private-tree-data";
    let private = |children| TestNode {
        id: PRIVATE_ID,
        label: PRIVATE_LABEL.into(),
        data: PRIVATE_DATA,
        children,
    };
    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        let tree = cx.update(|cx| {
            yard_ui::init(cx);
            cx.new(|cx| TestTree::new("tree", vec![], cx).unwrap())
        });
        let rendered = tree.clone();
        let mut visual = open(cx, 260., 160., move |_, _| {
            viewport(&rendered, 120.).into_any_element()
        });
        draw_once(&mut visual);
        {
            let capture = trace.0.lock().unwrap();
            assert!(
                capture.lines.iter().any(|line| {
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
                "the only label on the empty tree uses the muted role"
            );
        }

        visual.update(|_, cx| {
            tree.update(cx, |tree, cx| {
                tree.set_roots(
                    vec![
                        private(support::TreeChildren::Loaded(vec![branch(
                            2,
                            vec![leaf(3)],
                        )])),
                        leaf(4),
                    ],
                    cx,
                )
                .unwrap();
                let duplicate_roots = vec![
                    private(support::TreeChildren::Leaf),
                    private(support::TreeChildren::Leaf),
                    leaf(6),
                ];
                assert!(tree.set_roots(duplicate_roots, cx).is_err());
            })
        });
        assert_disclosure_icons(&trace, &mut visual, &["yard.chevron_right"]);

        visual.update(|_, cx| {
            tree.update(cx, |tree, cx| {
                tree.expand(&PRIVATE_ID, cx);
            })
        });
        assert_disclosure_icons(
            &trace,
            &mut visual,
            &["yard.chevron_down", "yard.chevron_right"],
        );

        visual.update(|_, cx| {
            tree.update(cx, |tree, cx| {
                tree.expand(&2, cx);
                tree.collapse(&PRIVATE_ID, cx);
            })
        });
        assert_disclosure_icons(&trace, &mut visual, &["yard.chevron_right"]);

        let warnings_before = trace
            .0
            .lock()
            .unwrap()
            .lines
            .iter()
            .filter(|line| line.level == Level::WARN)
            .count();
        visual.update(|_, cx| {
            tree.update(cx, |tree, cx| {
                assert!(
                    tree.set_children(&PRIVATE_ID, vec![private(support::TreeChildren::Leaf)], cx)
                        .is_err()
                );
            })
        });
        assert!(
            trace
                .0
                .lock()
                .unwrap()
                .lines
                .iter()
                .filter(|line| line.level == Level::WARN)
                .count()
                > warnings_before,
            "duplicate child refusal must warn"
        );
    });

    let capture = trace.0.lock().unwrap();
    assert_group(&capture, "tree-set-roots", &[("roots", "2")], Level::DEBUG);
    assert_group(&capture, "tree-set-roots", &[("roots", "3")], Level::WARN);
    assert_group(
        &capture,
        "tree-expand",
        &[("depth", "0"), ("lazy", "false")],
        Level::DEBUG,
    );
    assert_group(
        &capture,
        "tree-expand",
        &[("depth", "1"), ("lazy", "false")],
        Level::DEBUG,
    );
    assert_group(
        &capture,
        "tree-collapse",
        &[("depth", "0"), ("hidden_rows", "2")],
        Level::DEBUG,
    );

    let built: Vec<_> = capture
        .lines
        .iter()
        .filter(|line| {
            line.fields
                .0
                .get("message")
                .is_some_and(|msg| msg == "tree rows built")
        })
        .collect();
    assert!(!built.is_empty(), "missing tree row-builder events");
    assert!(built.iter().all(|line| line.level == Level::TRACE));

    let output = format!("{capture:?}\n{:?}", DIAGNOSTICS.lock().unwrap());
    for secret in [PRIVATE_ID.to_string().as_str(), PRIVATE_LABEL, PRIVATE_DATA] {
        assert!(
            !output.contains(secret),
            "tree logs leaked private node content"
        );
    }
}
