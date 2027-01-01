yard_log_capture::install_before_main!();

#[path = "support/tree_view_part_b.rs"]
mod support;

use gpui::TestAppContext;
use std::collections::BTreeSet;
use support::{TestNode, TreeChildren, branch, draw, fixture, lazy, leaf, show};
use tracing::Level;
use yard_log_capture::Trace;
use yard_ui::{TreeEdit, TreeSelectionMode::None as NoSelection, TreeViewError};

fn assert_edit_group(trace: &Trace, seen: &BTreeSet<u64>, edits: &str, level: Level) {
    let groups = trace.groups();
    let group = groups
        .iter()
        .find(|group| group.name == "tree-edit" && !seen.contains(&group.id))
        .unwrap_or_else(|| panic!("missing new tree-edit group: {groups:?}"));
    assert_eq!(group.level, Level::INFO);
    assert_eq!(
        group.fields.get("edits").map(String::as_str),
        Some(edits),
        "unexpected tree-edit fields: {group:?}"
    );
    let lines = trace.lines_in(group);
    assert!(
        lines.iter().any(|line| line.level == level),
        "missing {level} inside {group:?}: {lines:?}"
    );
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

    yard_log_capture::capture_logs(|trace| {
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
        let seen: BTreeSet<u64> = trace.groups().into_iter().map(|g| g.id).collect();
        visual.update(|_, cx| {
            tree.update(cx, |tree, cx| {
                tree.edit([], cx).unwrap();
            });
        });
        assert_edit_group(trace, &seen, "0", Level::DEBUG);

        // Successful batch of 2 edits.
        let seen: BTreeSet<u64> = trace.groups().into_iter().map(|g| g.id).collect();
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
        assert_edit_group(trace, &seen, "2", Level::DEBUG);

        // 3-item list refused at its 2nd edit records edits = 2 at DEBUG only.
        let seen: BTreeSet<u64> = trace.groups().into_iter().map(|g| g.id).collect();
        let lines_before = trace.lines().len();
        let diags_before = trace.records().len();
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
        assert_edit_group(trace, &seen, "2", Level::DEBUG);
        assert!(
            trace.lines()[lines_before..]
                .iter()
                .all(|line| line.level > Level::WARN),
            "mid-list UnknownNode refusal must not WARN or ERROR in trace"
        );
        assert!(
            trace.records()[diags_before..]
                .iter()
                .all(|record| record.level > log::Level::Warn),
            "mid-list UnknownNode refusal must not WARN or ERROR in diagnostic log"
        );

        // DuplicateNodeId warns in BOTH tracing and diagnostic log.
        let seen: BTreeSet<u64> = trace.groups().into_iter().map(|g| g.id).collect();
        let diags_before = trace.records().len();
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
        assert_edit_group(trace, &seen, "1", Level::WARN);
        assert!(
            trace.records()[diags_before..]
                .iter()
                .any(|record| record.level == log::Level::Warn),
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
            let seen: BTreeSet<u64> = trace.groups().into_iter().map(|g| g.id).collect();
            let lines_before = trace.lines().len();
            let diags_before = trace.records().len();
            visual.update(|_, cx| {
                tree.update(cx, |tree, cx| {
                    assert_eq!(tree.edit([item], cx), Err(expected_err));
                });
            });
            assert_edit_group(trace, &seen, "1", Level::DEBUG);
            assert!(
                trace.lines()[lines_before..]
                    .iter()
                    .all(|line| line.level > Level::WARN),
                "refusal {expected_err:?} must not WARN or ERROR in trace"
            );
            assert!(
                trace.records()[diags_before..]
                    .iter()
                    .all(|record| record.level > log::Level::Warn),
                "refusal {expected_err:?} must not WARN or ERROR in diagnostic log"
            );
        }

        let private_id = PRIVATE_ID.to_string();
        let private_missing_id = PRIVATE_MISSING_ID.to_string();
        trace.assert_absent(
            &[
                &private_id,
                &private_missing_id,
                PRIVATE_LABEL,
                PRIVATE_NEW_LABEL,
                PRIVATE_DATA,
            ],
            "tree-edit logs leaked private node content",
        );
        assert!(
            trace
                .lines()
                .iter()
                .filter(|line| line.target.contains("tree_view"))
                .all(|line| {
                    !line.fields.keys().any(|field| {
                        matches!(
                            field.as_str(),
                            "id" | "label" | "data" | "parent" | "text" | "key"
                        )
                    })
                }),
            "tree-edit trace contains a private field"
        );
    });
}
