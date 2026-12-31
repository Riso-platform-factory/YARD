#[path = "support/tree_view_part_b.rs"]
mod support;

use gpui::TestAppContext;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use support::{TestNode, TreeChildren, branch, draw, fixture, lazy, leaf, show};
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use yard_ui::{TreeEdit, TreeSelectionMode::None as NoSelection, TreeViewError};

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

fn assert_edit_group(capture: &Capture, start_groups: usize, edits: &str, level: Level) -> u64 {
    let (id, group) = capture
        .operations("tree-edit")
        .find(|(id, _)| *id as usize > start_groups)
        .unwrap_or_else(|| panic!("missing tree-edit group after {start_groups}: {capture:?}"));
    assert_eq!(group.level, Level::INFO);
    assert_eq!(
        group.fields.0.get("edits").map(String::as_str),
        Some(edits),
        "unexpected tree-edit fields: {group:?}"
    );
    assert!(
        capture
            .lines
            .iter()
            .any(|line| line.group == Some(id) && line.level == level),
        "missing {level} inside {group:?}: {capture:?}"
    );
    id
}

#[gpui::test]
fn tree_edit_logs_group_levels_and_keeps_ids_and_labels_private(cx: &mut TestAppContext) {
    const PRIVATE_ID: usize = 918_273_645;
    const PRIVATE_MISSING_ID: usize = 827_364_519;
    const PRIVATE_LABEL: &str = "Zyvqx private edit label";
    const PRIVATE_NEW_LABEL: &str = "Wplmk renamed secret label";
    const PRIVATE_DATA: &str = "confidential-edit-data";

    let private_node = |id, label: &str| TestNode {
        id,
        label: label.to_owned().into(),
        data: PRIVATE_DATA,
        children: TreeChildren::Leaf,
    };

    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        let (tree, _, _sub) = fixture(
            cx,
            vec![
                branch(1, vec![private_node(PRIVATE_ID, PRIVATE_LABEL)]),
                lazy(2),
            ],
            NoSelection,
            None,
        );
        let mut visual = show(cx, &tree, 200.);

        // Empty call records edits = 0.
        let groups_before = trace.0.lock().unwrap().groups.len();
        visual.update(|_, cx| {
            tree.update(cx, |tree, cx| {
                tree.edit([], cx).unwrap();
            });
        });
        assert_edit_group(&trace.0.lock().unwrap(), groups_before, "0", Level::DEBUG);

        // Successful batch of 2 edits.
        let groups_before = trace.0.lock().unwrap().groups.len();
        visual.update(|_, cx| {
            tree.update(cx, |tree, cx| {
                tree.edit(
                    [
                        TreeEdit::Rename {
                            id: PRIVATE_ID,
                            label: PRIVATE_NEW_LABEL.into(),
                        },
                        TreeEdit::Insert {
                            parent: None,
                            index: 0,
                            node: leaf(3),
                        },
                    ],
                    cx,
                )
                .unwrap();
            });
        });
        draw(&mut visual);
        assert_edit_group(&trace.0.lock().unwrap(), groups_before, "2", Level::DEBUG);

        // 3-item list refused at its 2nd edit records edits = 2 at DEBUG only.
        let groups_before = trace.0.lock().unwrap().groups.len();
        let lines_before = trace.0.lock().unwrap().lines.len();
        let diags_before = DIAGNOSTICS.lock().unwrap().len();
        visual.update(|_, cx| {
            tree.update(cx, |tree, cx| {
                assert_eq!(
                    tree.edit(
                        [
                            TreeEdit::Insert {
                                parent: None,
                                index: 0,
                                node: leaf(5),
                            },
                            TreeEdit::Remove {
                                id: PRIVATE_MISSING_ID,
                            },
                            TreeEdit::Insert {
                                parent: None,
                                index: 0,
                                node: leaf(6),
                            },
                        ],
                        cx,
                    ),
                    Err(TreeViewError::UnknownNode)
                );
            });
        });
        let capture = trace.0.lock().unwrap();
        assert_edit_group(&capture, groups_before, "2", Level::DEBUG);
        assert!(
            capture.lines[lines_before..]
                .iter()
                .all(|line| line.level > Level::WARN),
            "mid-list UnknownNode refusal must not WARN or ERROR in trace"
        );
        assert!(
            DIAGNOSTICS.lock().unwrap()[diags_before..]
                .iter()
                .all(|line| !line.starts_with("WARN ") && !line.starts_with("ERROR ")),
            "mid-list UnknownNode refusal must not WARN or ERROR in diagnostic log"
        );
        drop(capture);

        // DuplicateNodeId warns in BOTH tracing and diagnostic log.
        let groups_before = trace.0.lock().unwrap().groups.len();
        let diags_before = DIAGNOSTICS.lock().unwrap().len();
        visual.update(|_, cx| {
            tree.update(cx, |tree, cx| {
                assert_eq!(
                    tree.edit(
                        [TreeEdit::Insert {
                            parent: None,
                            index: 0,
                            node: private_node(PRIVATE_ID, PRIVATE_LABEL),
                        }],
                        cx,
                    ),
                    Err(TreeViewError::DuplicateNodeId)
                );
            });
        });
        assert_edit_group(&trace.0.lock().unwrap(), groups_before, "1", Level::WARN);
        assert!(
            DIAGNOSTICS.lock().unwrap()[diags_before..]
                .iter()
                .any(|line| line.starts_with("WARN ")),
            "duplicate refusal must emit WARN in diagnostic log"
        );

        // Non-duplicate refusals log at DEBUG only, never WARN/ERROR in either log.
        let refusals = [
            (
                TreeEdit::Insert {
                    parent: Some(PRIVATE_MISSING_ID),
                    index: 0,
                    node: leaf(4),
                },
                TreeViewError::UnknownParent,
            ),
            (
                TreeEdit::Remove {
                    id: PRIVATE_MISSING_ID,
                },
                TreeViewError::UnknownNode,
            ),
            (
                TreeEdit::Insert {
                    parent: Some(2),
                    index: 0,
                    node: leaf(4),
                },
                TreeViewError::NotLoaded,
            ),
            (
                TreeEdit::Move {
                    id: 1,
                    parent: Some(PRIVATE_ID),
                    index: 0,
                },
                TreeViewError::MoveIntoItself,
            ),
        ];
        for (item, expected_err) in refusals {
            let groups_before = trace.0.lock().unwrap().groups.len();
            let lines_before = trace.0.lock().unwrap().lines.len();
            let diags_before = DIAGNOSTICS.lock().unwrap().len();
            visual.update(|_, cx| {
                tree.update(cx, |tree, cx| {
                    assert_eq!(tree.edit([item], cx), Err(expected_err));
                });
            });
            let capture = trace.0.lock().unwrap();
            assert_edit_group(&capture, groups_before, "1", Level::DEBUG);
            assert!(
                capture.lines[lines_before..]
                    .iter()
                    .all(|line| line.level > Level::WARN),
                "refusal {expected_err:?} must not WARN or ERROR in trace"
            );
            assert!(
                DIAGNOSTICS.lock().unwrap()[diags_before..]
                    .iter()
                    .all(|line| !line.starts_with("WARN ") && !line.starts_with("ERROR ")),
                "refusal {expected_err:?} must not WARN or ERROR in diagnostic log"
            );
        }
    });

    let capture = trace.0.lock().unwrap();
    let diagnostics = DIAGNOSTICS.lock().unwrap();
    let output = format!("{capture:?}\n{diagnostics:?}");
    for secret in [
        PRIVATE_ID.to_string(),
        PRIVATE_MISSING_ID.to_string(),
        PRIVATE_LABEL.to_owned(),
        PRIVATE_NEW_LABEL.to_owned(),
        PRIVATE_DATA.to_owned(),
    ] {
        assert!(
            !output.contains(&secret),
            "tree-edit logs leaked private node content: {secret}"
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
                        "id" | "label" | "data" | "parent" | "text" | "key"
                    )
                })
            }),
        "tree-edit trace contains a private field"
    );
}
