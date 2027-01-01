yard_log_capture::install_before_main!();

#[path = "support/tree_view.rs"]
mod support;
#[path = "support/virtual_list.rs"]
mod visual_support;

use gpui::{AppContext, IntoElement, TestAppContext, VisualTestContext};
use std::collections::BTreeMap;
use support::{TestNode, TestTree, branch, leaf, viewport};
use tracing::Level;
use visual_support::{draw_once, open};
use yard_log_capture::Trace;

fn assert_group(trace: &Trace, name: &str, fields: &[(&str, &str)], level: Level) {
    let expected: BTreeMap<String, String> = fields
        .iter()
        .map(|&(key, value)| (key.into(), value.into()))
        .collect();
    let groups = trace.groups();
    let group = groups
        .iter()
        .find(|group| group.name == name && group.fields == expected)
        .unwrap_or_else(|| {
            panic!(
                "missing {name} with {expected:?}: {groups:?} {:?}",
                trace.lines()
            )
        });
    assert_eq!(group.level, Level::INFO);
    let lines = trace.lines_in(group);
    assert!(
        lines.iter().any(|line| line.level == level),
        "missing {level} inside {group:?}: {lines:?}"
    );
}

fn assert_disclosure_icons(trace: &Trace, visual: &mut VisualTestContext, expected: &[&str]) {
    let start = trace.lines().len();
    draw_once(visual);
    let lines = trace.lines();
    let mut icons: Vec<_> = lines[start..]
        .iter()
        .filter(|line| line.target == "yard_ui::icon::paint" && line.message == "rendering icon")
        .map(|line| line.fields["id"].as_str())
        .collect();
    icons.sort_unstable();
    assert_eq!(icons, expected);
}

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
    yard_log_capture::capture_logs(|trace| {
        let tree = cx.update(|cx| {
            yard_ui::init(cx);
            cx.new(|cx| TestTree::new("tree", vec![], cx).unwrap())
        });
        let rendered = tree.clone();
        let mut visual = open(cx, 260., 160., move |_, _| {
            viewport(&rendered, 120.).into_any_element()
        });
        draw_once(&mut visual);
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
            "the only label on the empty tree uses the muted role"
        );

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
        assert_disclosure_icons(trace, &mut visual, &["yard.chevron_right"]);

        visual.update(|_, cx| {
            tree.update(cx, |tree, cx| {
                tree.expand(&PRIVATE_ID, cx);
            })
        });
        assert_disclosure_icons(
            trace,
            &mut visual,
            &["yard.chevron_down", "yard.chevron_right"],
        );

        visual.update(|_, cx| {
            tree.update(cx, |tree, cx| {
                tree.expand(&2, cx);
                tree.collapse(&PRIVATE_ID, cx);
            })
        });
        assert_disclosure_icons(trace, &mut visual, &["yard.chevron_right"]);

        let warnings_before = trace
            .lines()
            .into_iter()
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
                .lines()
                .into_iter()
                .filter(|line| line.level == Level::WARN)
                .count()
                > warnings_before,
            "duplicate child refusal must warn"
        );

        assert_group(trace, "tree-set-roots", &[("roots", "2")], Level::DEBUG);
        assert_group(trace, "tree-set-roots", &[("roots", "3")], Level::WARN);
        assert_group(
            trace,
            "tree-expand",
            &[("depth", "0"), ("lazy", "false")],
            Level::DEBUG,
        );
        assert_group(
            trace,
            "tree-expand",
            &[("depth", "1"), ("lazy", "false")],
            Level::DEBUG,
        );
        assert_group(
            trace,
            "tree-collapse",
            &[("depth", "0"), ("hidden_rows", "2")],
            Level::DEBUG,
        );

        let built: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|line| line.message == "tree rows built")
            .collect();
        assert!(!built.is_empty(), "missing tree row-builder events");
        assert!(built.iter().all(|line| line.level == Level::TRACE));

        let private_id = PRIVATE_ID.to_string();
        trace.assert_absent(
            &[&private_id, PRIVATE_LABEL, PRIVATE_DATA],
            "tree logs leaked private node content",
        );
    });
}
