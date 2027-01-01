yard_log_capture::install_before_main!();

#[path = "support/tree_view_part_b.rs"]
mod support;

use gpui::{Modifiers, TestAppContext};
use std::{collections::BTreeMap, rc::Rc, time::Duration};
use support::{
    Loader, TestNode, advance, branch, click_row, draw, fixture, focus, lazy, leaf, press_key,
    scripted_loader, show, visible,
};
use tracing::Level;
use yard_log_capture::Trace;
use yard_ui::TreeSelectionMode::Multiple;

fn assert_group(trace: &Trace, name: &str, fields: &[(&str, &str)], level: Level, message: &str) {
    let expected: BTreeMap<String, String> = fields
        .iter()
        .map(|&(key, value)| (key.into(), value.into()))
        .collect();
    let groups = trace.groups();
    assert!(
        groups.iter().any(|group| {
            group.name == name
                && group.level == Level::INFO
                && group.fields == expected
                && trace
                    .lines_in(group)
                    .iter()
                    .any(|line| line.level == level && line.message == message)
        }),
        "missing {name} {expected:?} with {level} {message}: {groups:?} {:?}",
        trace.lines()
    );
}

fn assert_trace(trace: &Trace, message: &str, action: impl FnOnce()) {
    let start = trace.lines().len();
    action();
    let lines = trace.lines();
    let mut levels = lines[start..]
        .iter()
        .filter(|line| line.target.starts_with("yard_ui::") && line.message == message)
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
    yard_log_capture::capture_logs(|trace| {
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
            trace.lines().iter().any(|line| {
                line.target == "yard_ui::text"
                    && line.level == Level::TRACE
                    && line.message == "rendering label"
                    && line
                        .fields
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
            let start = trace.lines().len();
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
            let groups = trace.groups();
            let lines = trace.lines();
            assert!(
                groups
                    .iter()
                    .filter(|group| group.name == "tree-load-children")
                    .any(|group| {
                        lines[start..]
                            .iter()
                            .any(|line| line.group == Some(group.id) && line.level == Level::WARN)
                    }),
                "duplicate load result must warn in its load group"
            );
        }

        press_key(&mut visual, "home");
        press_key(&mut visual, "right");
        press_key(&mut visual, "enter");
        assert_trace(trace, "tree selection changed", || {
            click_row(&mut visual, 1, Modifiers::default(), 2);
            press_key(&mut visual, "space");
        });
        assert_trace(trace, "tree active changed", || {
            press_key(&mut visual, "down")
        });
        assert_trace(trace, "tree type-to-find matched", || {
            for key in ["z", "y", "v", "q", "x"] {
                press_key(&mut visual, key);
            }
        });

        let depth = [("depth", "1")];
        for (level, message) in [
            (Level::DEBUG, "loader invoked"),
            (Level::DEBUG, "children loaded"),
            (Level::DEBUG, "children load cancelled"),
            (Level::WARN, "children load failed"),
        ] {
            assert_group(trace, "tree-load-children", &depth, level, message);
        }

        let invoked_groups: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|line| line.target == "tree_test")
            .map(|line| line.group.expect("loader called outside its span"))
            .collect();
        let load_groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| group.name == "tree-load-children")
            .map(|group| group.id)
            .collect();
        assert_eq!(load_groups.len(), 5);
        assert_eq!(invoked_groups, load_groups);
        assert_group(
            trace,
            "tree-expand-siblings",
            &[("depth", "1"), ("expanded", "4")],
            Level::DEBUG,
            "sibling nodes expanded",
        );
        for via in ["key", "click"] {
            assert_group(
                trace,
                "tree-activate",
                &[("depth", "1"), ("via", via)],
                Level::DEBUG,
                "tree node activated",
            );
        }
        let private_id = PRIVATE_ID.to_string();
        let private_child_id = PRIVATE_CHILD_ID.to_string();
        trace.assert_absent(
            &[
                &private_id,
                &private_child_id,
                PRIVATE_LABEL,
                PRIVATE_DATA,
                PRIVATE_ERROR,
                "zyvqx",
            ],
            "tree logs leaked application or input content",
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
                            "id" | "label" | "data" | "text" | "key" | "prefix" | "query" | "error"
                        )
                    })
                }),
            "tree trace contains a private field"
        );
    });
}
