#![cfg(feature = "dev")]

mod undo_stack_support;

use std::convert::Infallible;
use tracing::Level;
use undo_stack_support::{MIB, add, add_keyed, set_weight, set_weight_keyed, stack};
use yard_shell::EditOutcome;
use yard_test::{Trace, TraceGroup, TraceLine, capture_logs};

const LABEL: &str = "private-label-4c1f7";
const ITEM: &str = "private-item-9d3a2";
const KEY_LABEL: &str = "private-key-label-e51b8";

struct Seen {
    group: TraceGroup,
    lines: Vec<TraceLine>,
}

impl Seen {
    fn field(&self, name: &str) -> Option<String> {
        self.group
            .fields
            .get(name)
            .or_else(|| self.lines.iter().find_map(|line| line.fields.get(name)))
            .map(|value| value.trim_matches('"').to_owned())
    }

    fn debug_result(&self) -> Option<String> {
        self.lines
            .iter()
            .filter(|line| line.level == Level::DEBUG)
            .find_map(|line| line.fields.get("result"))
            .map(|value| value.trim_matches('"').to_owned())
    }
}

/// The groups of one name, in the order they opened.
fn seen(trace: &Trace, name: &str) -> Vec<Seen> {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.name == name)
        .map(|group| Seen {
            lines: trace.lines_in(&group),
            group,
        })
        .collect()
}

fn last(trace: &Trace, name: &str) -> Seen {
    seen(trace, name)
        .pop()
        .unwrap_or_else(|| panic!("no `{name}` group"))
}

#[test]
fn an_edit_that_is_recorded_logs_its_group_with_scope_and_counts() {
    let (mut stack, _) = stack();
    capture_logs(|trace| {
        add(&mut stack, "add-item", "a");
        let edit = last(trace, "undo-stack-edit");
        assert_eq!(edit.field("scope").as_deref(), Some("document"));
        assert_eq!(edit.debug_result().as_deref(), Some("recorded"));
        assert_eq!(edit.field("entries").as_deref(), Some("1"));
        assert_eq!(edit.field("dropped").as_deref(), Some("0"));
        trace.assert_no_errors();
    });
}

#[test]
fn a_grouped_edit_logs_grouped_and_does_not_count_a_new_entry() {
    let (mut stack, _) = stack();
    capture_logs(|trace| {
        add_keyed(&mut stack, "move-item", 1, "a");
        add_keyed(&mut stack, "move-item", 1, "b");
        let edits = seen(trace, "undo-stack-edit");
        assert_eq!(edits.len(), 2);
        assert_eq!(edits[0].debug_result().as_deref(), Some("recorded"));
        assert_eq!(edits[0].field("entries").as_deref(), Some("1"));
        assert_eq!(edits[0].field("dropped").as_deref(), Some("0"));
        assert_eq!(edits[1].debug_result().as_deref(), Some("grouped"));
        assert_eq!(edits[1].field("entries").as_deref(), Some("1"));
        assert_eq!(edits[1].field("dropped").as_deref(), Some("0"));
        trace.assert_no_errors();
    });
}

#[test]
fn a_grouped_edit_that_drops_an_old_entry_logs_dropped_count() {
    let (mut stack, clock) = stack();
    assert_eq!(
        set_weight(&mut stack, MIB),
        EditOutcome::Recorded { dropped: 0 }
    );
    assert_eq!(
        set_weight(&mut stack, 0),
        EditOutcome::Recorded { dropped: 0 }
    );
    assert_eq!(
        set_weight_keyed(&mut stack, "resize", 1, MIB),
        EditOutcome::Recorded { dropped: 0 }
    );
    capture_logs(|trace| {
        clock.advance_ms(100);
        assert_eq!(
            set_weight_keyed(&mut stack, "resize", 1, 5 * MIB / 2),
            EditOutcome::Grouped
        );
        let edit = last(trace, "undo-stack-edit");
        assert_eq!(edit.field("scope").as_deref(), Some("document"));
        assert_eq!(edit.debug_result().as_deref(), Some("grouped"));
        assert_eq!(edit.field("entries").as_deref(), Some("2"));
        assert_eq!(edit.field("dropped").as_deref(), Some("1"));
        trace.assert_no_errors();
    });
}

#[test]
fn a_refused_edit_logs_refused_without_an_error_and_without_the_reason() {
    let (mut stack, _) = stack();
    add(&mut stack, "add-item", "a");
    capture_logs(|trace| {
        let result = stack.edit("rename-item", |doc| {
            doc.items.push(ITEM.into());
            Err::<(), _>("private-reason-77aa")
        });
        assert!(result.is_err());
        let edit = last(trace, "undo-stack-edit");
        assert_eq!(edit.debug_result().as_deref(), Some("refused"));
        assert_eq!(edit.field("entries").as_deref(), Some("1"));
        assert_eq!(edit.field("dropped").as_deref(), Some("0"));
        assert!(edit.lines.iter().all(|line| line.level >= Level::INFO));
        for line in trace.lines() {
            let formatted = format!("{} {:?}", line.message, line.fields);
            assert!(!formatted.contains("private-reason-77aa"), "{formatted}");
        }
        trace.assert_no_errors();
        assert!(trace.warnings().is_empty());
    });
}

#[test]
fn an_edit_with_no_change_is_a_debug_no_op_without_an_info_line() {
    let (mut stack, _) = stack();
    add(&mut stack, "add-item", "a");
    capture_logs(|trace| {
        let outcome = stack
            .edit("rename-item", |doc| {
                let first = doc.items[0].clone();
                doc.items[0] = first;
                Ok::<(), Infallible>(())
            })
            .unwrap();
        assert_eq!(outcome, EditOutcome::Unchanged);
        let unchanged = last(trace, "undo-stack-edit");
        assert_eq!(unchanged.field("scope").as_deref(), Some("document"));
        assert_eq!(unchanged.debug_result().as_deref(), Some("unchanged"));
        assert_eq!(unchanged.field("entries").as_deref(), Some("1"));
        assert_eq!(unchanged.field("dropped").as_deref(), Some("0"));
        assert!(
            unchanged
                .lines
                .iter()
                .all(|line| line.level == Level::DEBUG),
            "unchanged edit must log only at debug with no info, warn, or error line: {:?}",
            unchanged.lines
        );
        assert!(
            trace.lines().iter().all(|line| line.level == Level::DEBUG),
            "no info, warn, or error line: {:?}",
            trace.lines()
        );
        trace.assert_no_errors();
        assert!(trace.warnings().is_empty());
    });
}

#[test]
fn dropped_entries_are_counted() {
    let (mut stack, _) = stack();
    for n in 0..100 {
        add(&mut stack, "add-item", &n.to_string());
    }
    capture_logs(|trace| {
        add(&mut stack, "add-item", "100");
        let edit = last(trace, "undo-stack-edit");
        assert_eq!(edit.field("dropped").as_deref(), Some("1"));
        assert_eq!(edit.field("entries").as_deref(), Some("100"));
    });

    // Dropping a redo branch on a new edit never counts toward `dropped`.
    let (mut stack, _) = self::stack();
    add(&mut stack, "add-item", "a");
    add(&mut stack, "add-item", "b");
    assert!(stack.undo());
    capture_logs(|trace| {
        add(&mut stack, "add-item", "c");
        let edit = last(trace, "undo-stack-edit");
        assert_eq!(edit.field("dropped").as_deref(), Some("0"));
        assert_eq!(edit.field("entries").as_deref(), Some("2"));
    });

    // An oversized edit on an empty stack drops 0 prior entries and is not kept (0 entries).
    let (mut stack, _) = self::stack();
    capture_logs(|trace| {
        set_weight(&mut stack, 5 * MIB);
        let edit = last(trace, "undo-stack-edit");
        assert_eq!(edit.field("dropped").as_deref(), Some("0"));
        assert_eq!(edit.field("entries").as_deref(), Some("0"));
    });

    // An oversized edit clears prior undo entries (counted in `dropped`) and ignores redo.
    let (mut stack, _) = self::stack();
    add(&mut stack, "add-item", "a");
    add(&mut stack, "add-item", "b");
    add(&mut stack, "add-item", "c");
    assert!(stack.undo());
    capture_logs(|trace| {
        set_weight(&mut stack, 5 * MIB);
        let edit = last(trace, "undo-stack-edit");
        assert_eq!(edit.field("dropped").as_deref(), Some("2"));
        assert_eq!(edit.field("entries").as_deref(), Some("0"));
    });
}

#[test]
fn undo_and_redo_log_their_groups_and_results() {
    let (mut stack, _) = stack();
    add(&mut stack, "add-item", "a");
    add(&mut stack, "move-item", "b");
    capture_logs(|trace| {
        assert!(stack.undo());
        let undo = last(trace, "undo-stack-undo");
        assert_eq!(undo.field("scope").as_deref(), Some("document"));
        assert_eq!(undo.debug_result().as_deref(), Some("undone"));
        assert_eq!(undo.field("entries").as_deref(), Some("1"));

        assert!(stack.redo());
        let redo = last(trace, "undo-stack-redo");
        assert_eq!(redo.field("scope").as_deref(), Some("document"));
        assert_eq!(redo.debug_result().as_deref(), Some("redone"));
        assert_eq!(redo.field("entries").as_deref(), Some("2"));
        trace.assert_no_errors();
    });
}

#[test]
fn nothing_to_undo_or_redo_is_a_debug_no_op_without_an_info_line() {
    let (mut stack, _) = stack();
    capture_logs(|trace| {
        assert!(!stack.undo());
        assert!(!stack.redo());
        for name in ["undo-stack-undo", "undo-stack-redo"] {
            let nothing = last(trace, name);
            assert_eq!(
                nothing.field("scope").as_deref(),
                Some("document"),
                "{name}"
            );
            assert_eq!(nothing.debug_result().as_deref(), Some("nothing"), "{name}");
            assert!(
                nothing.lines.iter().all(|line| line.level == Level::DEBUG),
                "{name}: only debug lines, no info, warn, or error line: {:?}",
                nothing.lines
            );
            assert_eq!(nothing.field("entries").as_deref(), Some("0"), "{name}");
        }
        assert!(
            trace.lines().iter().all(|line| line.level == Level::DEBUG),
            "no info, warn, or error line: {:?}",
            trace.lines()
        );
        trace.assert_no_errors();
        assert!(trace.warnings().is_empty());
    });

    add(&mut stack, "add-item", "a");
    capture_logs(|trace| {
        assert!(!stack.redo());
        let nothing = last(trace, "undo-stack-redo");
        assert_eq!(nothing.debug_result().as_deref(), Some("nothing"));
        assert_eq!(nothing.field("entries").as_deref(), Some("1"));
        assert!(
            trace.lines().iter().all(|line| line.level == Level::DEBUG),
            "no info, warn, or error line: {:?}",
            trace.lines()
        );
        trace.assert_no_errors();
        assert!(trace.warnings().is_empty());
    });
}

#[test]
fn reset_logs_its_group_with_the_cleared_history() {
    let (mut stack, _) = stack();
    add(&mut stack, "add-item", "a");
    capture_logs(|trace| {
        stack.reset();
        let reset = last(trace, "undo-stack-reset");
        assert_eq!(reset.field("scope").as_deref(), Some("document"));
        assert_eq!(reset.debug_result().as_deref(), Some("cleared"));
        assert_eq!(reset.field("entries").as_deref(), Some("0"));
        trace.assert_no_errors();
    });
}

#[test]
fn no_label_item_or_model_contents_appear_in_any_line() {
    let (mut stack, clock) = stack();
    capture_logs(|trace| {
        assert_eq!(
            stack
                .edit(LABEL, |doc| {
                    doc.items.push(ITEM.into());
                    Ok::<(), Infallible>(())
                })
                .unwrap(),
            EditOutcome::Recorded { dropped: 0 }
        );
        assert_eq!(
            stack
                .edit_keyed(KEY_LABEL, 7, |doc| {
                    doc.items.push(ITEM.into());
                    Ok::<(), Infallible>(())
                })
                .unwrap(),
            EditOutcome::Recorded { dropped: 0 }
        );
        clock.advance_ms(100);
        assert_eq!(
            stack
                .edit_keyed(KEY_LABEL, 7, |doc| {
                    doc.items.push(ITEM.into());
                    Ok::<(), Infallible>(())
                })
                .unwrap(),
            EditOutcome::Grouped
        );
        assert_eq!(
            stack.edit(LABEL, |_| Ok::<(), Infallible>(())).unwrap(),
            EditOutcome::Unchanged
        );
        let _ = stack.edit(LABEL, |doc| {
            doc.items.push(ITEM.into());
            Err::<(), _>(format!("failed on {ITEM} with {LABEL}"))
        });
        assert!(stack.undo());
        assert!(stack.redo());
        assert!(stack.undo());
        assert!(stack.undo());
        assert!(!stack.undo());
        stack.reset();

        let edits = seen(trace, "undo-stack-edit");
        assert_eq!(edits.len(), 5);
        for edit in &edits {
            assert!(edit.field("entries").is_some(), "missing entries field");
            assert!(edit.field("dropped").is_some(), "missing dropped field");
        }
        assert_eq!(edits[2].debug_result().as_deref(), Some("grouped"));

        let mut text = String::new();
        for group in trace.groups() {
            text += &format!("{} {} {:?}\n", group.name, group.target, group.fields);
        }
        for line in trace.lines() {
            text += &format!("{} {:?}\n", line.message, line.fields);
        }
        for record in trace.records() {
            text += &format!("{} {}\n", record.target, record.message);
        }
        assert!(text.contains("undo-stack-edit"), "{text}");
        for private in [LABEL, ITEM, KEY_LABEL, "private-"] {
            assert!(!text.contains(private), "`{private}` leaked:\n{text}");
        }
    });
}
