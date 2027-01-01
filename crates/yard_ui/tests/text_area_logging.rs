yard_log_capture::install_before_main!();

#[allow(dead_code)]
#[path = "support/text_area.rs"]
mod support;

#[allow(dead_code)]
#[path = "support/text_area_text_system.rs"]
mod text_system;

use gpui::{TestAppContext, px};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use support::Fixture;
use tracing::Level;

#[gpui::test]
fn text_area_operations_log_lengths_and_kinds_without_leaking_text(cx: &mut TestAppContext) {
    const SET: &str = "secretSetJc7";
    const TYPED: &str = "secretTypeQw8";
    const CLIPBOARD: &str = "secretClipboardVp4";
    const PREEDIT: &str = "secretPreeditKd3";
    const COMMIT: &str = "secretCommitFn9";
    const ERROR: &str = "secretRasterizerErrorHt5";
    const SELECTION: &str = "secretAccessibilitySelectionYk6";

    let mut f = Fixture::new(cx, 240., Some(2), false);
    yard_log_capture::capture_logs(|trace| {
        f.set_text(SET);
        f.type_chunk(TYPED);
        f.keys("enter");
        f.paste(CLIPBOARD);
        f.keys("backspace");
        f.shortcut("a");
        f.shortcut("c");
        f.shortcut("x");
        f.shortcut("z");
        f.shortcut("shift-z");
        f.mark(PREEDIT);
        f.commit(COMMIT);
        f.shortcut("enter");
        assert_eq!(f.text(), COMMIT);

        let all_groups = trace.groups();
        let all_lines = trace.lines();
        for name in ["text-area-set", "text-area-confirm"] {
            let groups: Vec<_> = all_groups.iter().filter(|span| span.name == name).collect();
            assert_eq!(groups.len(), 1, "one {name} group");
            assert_eq!(groups[0].level, Level::INFO);
        }
        for kind in [
            "type", "newline", "paste", "cut", "delete", "undo", "redo", "ime",
        ] {
            let groups: Vec<_> = all_groups
                .iter()
                .filter(|span| {
                    span.name == "text-area-edit"
                        && span
                            .fields
                            .get("kind")
                            .is_some_and(|field| field.trim_matches('"') == kind)
                })
                .collect();
            assert!(
                !groups.is_empty(),
                "missing text-area-edit group for {kind}"
            );
            assert!(
                groups.iter().all(|span| span.level == Level::TRACE),
                "{kind}"
            );
            let mut scope = std::collections::BTreeSet::new();
            for group in &groups {
                scope.extend(yard_log_capture::group_and_descendants(
                    &all_groups,
                    group.id,
                ));
            }
            assert!(
                all_lines.iter().any(|event| {
                    event.level == Level::TRACE
                        && event.group.is_some_and(|id| scope.contains(&id))
                        && event.fields.iter().any(|(key, value)| {
                            (key.contains("len") || key.contains("bytes"))
                                && value.parse::<usize>().is_ok()
                        })
                }),
                "missing byte lengths in a trace event for {kind}"
            );
        }

        f.set_text(&format!("{SET}\n{}", "several lines\n".repeat(8)));
        f.wheel(-10_000.);
        let first_span = trace.groups().len();
        let first_event = trace.lines().len();
        f.wheel(80.);
        f.host.update(&mut f.cx, |host, cx| {
            host.width = px(150.);
            cx.notify();
        });
        f.draw();
        for _ in 0..4 {
            f.cx.executor().advance_clock(Duration::from_millis(550));
            f.draw();
        }
        let groups_after = trace.groups();
        let lines_after = trace.lines();
        let mut frame_count = 0usize;
        for span in groups_after[first_span..]
            .iter()
            .filter(|entry| entry.target.contains("text_area"))
        {
            frame_count += 1;
            assert_eq!(
                span.level,
                Level::TRACE,
                "frame work at elevated level: {span:?}"
            );
        }
        for event in lines_after[first_event..]
            .iter()
            .filter(|entry| entry.target.contains("text_area"))
        {
            frame_count += 1;
            assert_eq!(
                event.level,
                Level::TRACE,
                "frame work at elevated level: {event:?}"
            );
        }
        assert!(frame_count > 0, "frame actions emitted no TextArea trace");

        let backend = Arc::new(text_system::TestTextSystem::BrokenRasterizer {
            private_error: ERROR,
            attempts: AtomicUsize::new(0),
        });
        let mut fault_cx =
            TestAppContext::build_with_text_system(cx.dispatcher.clone(), None, backend.clone());
        let mut fault = Fixture::new(&mut fault_cx, 240., Some(2), false);
        fault.set_text("x");
        let text_system::TestTextSystem::BrokenRasterizer { attempts, .. } = &*backend else {
            unreachable!();
        };
        assert!(
            attempts.load(Ordering::Relaxed) > 0,
            "paint reached the failing backend"
        );

        f.set_text(SELECTION);
        f.update(|area, window, _| area.a11y_runs(window));
        for (anchor, focus) in [((usize::MAX, 0), (0, 0)), ((0, 0), (0, usize::MAX))] {
            let start = trace.lines().len();
            assert!(
                !f.update(|area, window, cx| area.set_a11y_selection(anchor, focus, window, cx))
            );
            assert!(
                trace.lines()[start..]
                    .iter()
                    .any(|entry| entry.target.contains("text_area") && entry.level == Level::INFO),
                "an invalid accessibility selection emits an INFO refusal"
            );
        }

        // Publish IDs for the drawn revision, then replace the value after its
        // old layout is painted. TestPlatform otherwise redraws on each update.
        use gpui::accesskit::{Role, TextPosition, TextSelection};
        f.host.update(&mut f.cx, |host, cx| {
            host.width = px(400.);
            cx.notify();
        });
        f.set_text(&format!("{SELECTION}\nsecond\nthird"));
        let old_tree = f.update(|area, window, _| area.a11y_tree_update(window));
        let old_second = old_tree
            .nodes
            .iter()
            .find_map(|(_, node)| {
                (node.role() == Role::MultilineTextInput).then(|| node.children()[1])
            })
            .unwrap();
        let request = TextSelection {
            anchor: TextPosition {
                node: old_second,
                character_index: 0,
            },
            focus: TextPosition {
                node: old_second,
                character_index: 6,
            },
        };
        let changed = format!("inserted\n{SELECTION}\nsecond\nthird");
        f.host.update(&mut f.cx, |host, cx| {
            host.replace_during_paint = Some(changed.clone());
            cx.notify();
        });
        assert_eq!(f.text(), changed);
        let before = (
            f.read(yard_ui::TextArea::selection),
            f.caret(),
            f.read(yard_ui::TextArea::scroll_y),
            f.changed.get(),
        );
        let start = trace.lines().len();
        assert!(!f.update(|area, window, cx| area.set_a11y_selection_by_id(request, window, cx)));
        assert!(
            trace.lines()[start..]
                .iter()
                .any(|entry| entry.target.contains("text_area") && entry.level == Level::INFO)
        );
        assert_eq!(f.text(), changed);
        assert_eq!(
            (
                f.read(yard_ui::TextArea::selection),
                f.caret(),
                f.read(yard_ui::TextArea::scroll_y),
                f.changed.get()
            ),
            before
        );

        f.draw();
        f.update(|area, window, _| area.a11y_tree_update(window));
        let before = f.read(yard_ui::TextArea::selection);
        if f.update(|area, window, cx| area.set_a11y_selection_by_id(request, window, cx)) {
            let selected = f.read(yard_ui::TextArea::selection);
            assert_eq!(f.text().get(selected), Some("second"));
        } else {
            assert_eq!(f.read(yard_ui::TextArea::selection), before);
        }

        let reflow_text = format!("stable\n{}", "abcdefghijklmnopqrstuvwxyz".repeat(3));
        f.set_text(&reflow_text);
        let published_runs = |f: &mut Fixture| {
            let update = f.update(|area, window, _| area.a11y_tree_update(window));
            let parent = update
                .nodes
                .iter()
                .find(|(_, node)| node.role() == Role::MultilineTextInput)
                .unwrap();
            parent
                .1
                .children()
                .iter()
                .map(|id| {
                    let node = &update
                        .nodes
                        .iter()
                        .find(|(candidate, _)| candidate == id)
                        .unwrap()
                        .1;
                    (*id, node.value().unwrap().to_owned())
                })
                .collect::<Vec<_>>()
        };
        let old = published_runs(&mut f);
        let old_position = TextPosition {
            node: old[1].0,
            character_index: 3,
        };
        let old_request = TextSelection {
            anchor: old_position,
            focus: old_position,
        };
        f.host.update(&mut f.cx, |host, cx| {
            host.width = px(140.);
            cx.notify();
        });
        f.draw();
        let new = published_runs(&mut f);
        assert_eq!(old[0], new[0], "the unchanged earlier run keeps its ID");
        assert_eq!(old[0].1, "stable\n");
        assert!(old[1].1.starts_with(&new[1].1) && old[1].1.len() > new[1].1.len());
        let state = |f: &mut Fixture| {
            (
                f.read(yard_ui::TextArea::selection),
                f.read(yard_ui::TextArea::selection_reversed),
                f.caret(),
                f.read(yard_ui::TextArea::scroll_y),
                f.read(yard_ui::TextArea::undo_len),
                f.changed.get(),
            )
        };
        let before = state(&mut f);
        let start = trace.lines().len();
        assert!(
            !f.update(|area, window, cx| area.set_a11y_selection_by_id(old_request, window, cx)),
            "the old second-run ID is stale after republishing a different byte span"
        );
        assert!(
            trace.lines()[start..]
                .iter()
                .any(|entry| entry.target.contains("text_area") && entry.level == Level::INFO)
        );
        assert_eq!(state(&mut f), before);
        assert_eq!(f.text(), reflow_text);

        assert!(
            trace
                .records()
                .iter()
                .any(|record| record.message.contains("could not paint text area")),
            "expected a paint diagnostic"
        );
        trace.assert_absent(
            &[SET, TYPED, CLIPBOARD, PREEDIT, COMMIT, ERROR, SELECTION],
            "text area log output leaked secret",
        );
    });

    yard_log_capture::capture_trace(|trace| {
        f.set_text("info level check");
        f.type_chunk("x");
        f.keys("enter");
        f.paste("y");
        f.keys("backspace");
        f.shortcut("a");
        f.shortcut("x");
        f.shortcut("z");
        f.shortcut("shift-z");
        f.mark("p");
        f.commit("c");
        f.shortcut("enter");

        let info_groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|span| span.level <= Level::INFO)
            .collect();
        let info_lines: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|event| event.level <= Level::INFO)
            .collect();
        assert!(
            info_groups
                .iter()
                .any(|span| span.name == "text-area-set" && span.level == Level::INFO),
            "info capture must still see text-area-set"
        );
        assert!(
            info_groups
                .iter()
                .any(|span| span.name == "text-area-confirm" && span.level == Level::INFO),
            "info capture must still see text-area-confirm"
        );
        assert!(
            info_groups.iter().all(|span| span.name != "text-area-edit"),
            "info capture must not see any text-area-edit group: {info_groups:?}"
        );
        assert!(
            info_lines.iter().all(|event| {
                !matches!(
                    event.message.as_str(),
                    "edited" | "history" | "composing" | "composition ended"
                )
            }),
            "info capture must not see text-area-edit step events: {info_lines:?}"
        );
    });
}

#[gpui::test]
fn each_new_deletion_key_logs_text_area_edit_delete_with_lengths(cx: &mut TestAppContext) {
    const SECRET: &str = "secretDeleteMn2";
    #[cfg(target_os = "macos")]
    let keys: &[(&str, &str)] = &[
        ("shift-backspace", "alpha beta"),
        ("alt-backspace", "alpha beta"),
        ("alt-delete", "alpha beta"),
        ("cmd-backspace", "alpha\nbeta"),
    ];
    #[cfg(not(target_os = "macos"))]
    let keys: &[(&str, &str)] = &[
        ("shift-backspace", "alpha beta"),
        ("ctrl-backspace", "alpha beta"),
        ("ctrl-delete", "alpha beta"),
    ];

    let mut f = Fixture::new(cx, 240., Some(4), false);
    let mut failures = Vec::new();
    for &(key, sample) in keys {
        let initial = format!("{SECRET} {sample}");
        f.set_text(&initial);
        if key.ends_with("delete") {
            f.update(|area, window, cx| {
                use gpui::EntityInputHandler as _;
                area.set_selected_text_range(0..0, window, cx);
            });
        }
        yard_log_capture::capture_trace(|trace| {
            f.keys(key);
            if f.text() == initial {
                failures.push(format!("{key}: did not delete text"));
                return;
            }
            let all_groups = trace.groups();
            let all_lines = trace.lines();
            let groups: Vec<_> = all_groups
                .iter()
                .filter(|span| {
                    span.name == "text-area-edit"
                        && span
                            .fields
                            .get("kind")
                            .is_some_and(|field| field.trim_matches('"') == "delete")
                })
                .collect();
            if groups.is_empty() {
                failures.push(format!(
                    "{key}: missing text-area-edit{{kind=delete}} group"
                ));
                return;
            }
            if !groups.iter().all(|span| span.level == Level::TRACE) {
                failures.push(format!(
                    "{key}: text-area-edit{{kind=delete}} must be TRACE"
                ));
            }
            let mut scope = std::collections::BTreeSet::new();
            for group in &groups {
                scope.extend(yard_log_capture::group_and_descendants(
                    &all_groups,
                    group.id,
                ));
            }
            if !all_lines.iter().any(|event| {
                event.level == Level::TRACE
                    && event.group.is_some_and(|id| scope.contains(&id))
                    && event.fields.iter().any(|(name, value)| {
                        (name.contains("len") || name.contains("bytes"))
                            && value.parse::<usize>().is_ok()
                    })
            }) {
                failures.push(format!(
                    "{key}: missing byte length trace event inside text-area-edit{{kind=delete}}"
                ));
            }
            trace.assert_absent(
                &[SECRET],
                &format!("{key}: leaked text into tracing output"),
            );
        });
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
#[ignore = "GPUI's test platform cannot dispatch AccessKit SetValue"]
fn native_set_value_trace_uses_the_a11y_kind_and_excludes_the_value() {
    // Capture lifecycle.jsonl from a native adapter SetValue to this exact
    // sentinel, after the editable TextArea has been drawn.
    const SENTINEL: &str = "secretNativeSetterXf2";
    let dir = std::env::var_os("TEXT_AREA_A11Y_DUMPS").expect("set TEXT_AREA_A11Y_DUMPS");
    let path = std::path::PathBuf::from(dir).join("lifecycle.jsonl");
    let trace = std::fs::read_to_string(&path).expect("read native lifecycle trace");
    assert!(
        !trace.contains(SENTINEL),
        "an accessibility value reached the trace"
    );
    let entries: Vec<serde_json::Value> = trace
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("one lifecycle JSON entry per line"))
        .collect();
    let group = entries
        .iter()
        .find(|entry| {
            entry["kind"] == "group-start"
                && entry["name"] == "text-area-edit"
                && entry["fields"]["kind"] == "a11y"
        })
        .expect("SetValue opens a text-area-edit group with kind a11y");
    assert!(
        entries.iter().any(|entry| {
            entry["kind"] == "line"
                && entry["group"] == group["id"]
                && entry["level"] == "TRACE"
                && entry["fields"].as_object().is_some_and(|fields| {
                    fields.iter().any(|(key, value)| {
                        (key.contains("len") || key.contains("bytes"))
                            && value.as_u64().or_else(|| value.as_str()?.parse().ok())
                                == Some(SENTINEL.len() as u64)
                    })
                })
        }),
        "SetValue logs the byte length at trace inside the group"
    );
}
