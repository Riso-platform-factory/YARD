//! Lifecycle trace tests for `c5-tab-focus` (#147), rule 7.

#[path = "support/tab_focus.rs"]
mod support;

use gpui::{AppContext, TestAppContext, VisualTestContext};
use std::{collections::BTreeMap, sync::Mutex};
use support::*;
use yard_shell::Extension;
use yard_test::{Trace, TraceGroup, capture_trace};

yard_test::install_before_main!();

// Serializes test setup as well as capture so no thread hits a callsite without a listener.
static TEST_LOCK: Mutex<()> = Mutex::new(());

fn lock_test() -> std::sync::MutexGuard<'static, ()> {
    TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

const SECRET_TITLE_A: &str = "SecretTabTitleAlpha";
const SECRET_TITLE_B: &str = "SecretTabTitleBeta";
const SECRET_TEXT: &str = "SuperSecretInputValue";

fn tab_focus_groups(trace: &Trace) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.name == "tab-focus")
        .collect()
}

fn value_matches(raw: &str, expected: &str) -> bool {
    raw.trim_matches('"') == expected
}

fn group_text(trace: &Trace, group: &TraceGroup) -> String {
    let mut parts = Vec::new();
    for (k, v) in &group.fields {
        parts.push(format!("{k}={v}"));
    }
    for line in trace.lines_in(group) {
        parts.push(line.message);
        for (k, v) in &line.fields {
            parts.push(format!("{k}={v}"));
        }
    }
    parts.join(" ")
}

fn assert_group_has_no_secrets(trace: &Trace, group: &TraceGroup) {
    let text = group_text(trace, group);
    for secret in [SECRET_TITLE_A, SECRET_TITLE_B, SECRET_TEXT] {
        assert!(
            !text.contains(secret),
            "tab-focus group must not leak {secret}: {text}"
        );
    }
}

fn assert_group_reports_result(
    trace: &Trace,
    group: &TraceGroup,
    container: &str,
    tab: &str,
    expected_terms: &[&str],
) {
    assert_eq!(
        group.level,
        tracing::Level::DEBUG,
        "tab-focus group must be at DEBUG level"
    );
    assert!(
        group.fields.values().any(|v| value_matches(v, container)),
        "tab-focus group must record container {container}: {:?}",
        group.fields
    );
    assert!(
        group.fields.values().any(|v| value_matches(v, tab)),
        "tab-focus group must record tab {tab}: {:?}",
        group.fields
    );
    let combined = group_text(trace, group).to_ascii_lowercase();
    assert!(
        expected_terms.iter().any(|term| combined.contains(term)),
        "tab-focus group must report one of {expected_terms:?}: {combined}"
    );
    assert_group_has_no_secrets(trace, group);
}

#[gpui::test]
fn logs_tab_focus_for_first_remembered_and_none_without_titles_or_text(cx: &mut TestAppContext) {
    let _guard = lock_test();
    let cards = Cards::default();
    let titles = BTreeMap::from([
        ("a".to_string(), SECRET_TITLE_A.into()),
        ("b".to_string(), SECRET_TITLE_B.into()),
    ]);
    cx.update(|cx| {
        init_shell(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_fields_with_titles(cx, &ext, &cards, titles);
        ext.register(cx, "tour.plain", &[], |node, _, _, cx| {
            let node_name = node.to_string();
            cx.new(|_| PlainCard {
                node: node_name,
                title: "SecretPlainTitle".into(),
            })
            .into()
        });
        ext.register_title::<PlainCard>(cx, "tour.plain");
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place(cx, "a", "tour.fields", "tabs", "children");
        ext.place(cx, "b", "tour.fields", "tabs", "children");
        ext.place(cx, "plain", "tour.plain", "tabs", "children");
    });
    let window = open_window(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    // Put secret text into a's second field so we can verify it never appears in the trace.
    click(&mut visual, window, cx, "FIELD-a-1");
    type_text(&mut visual, window, cx, SECRET_TEXT);

    for (previous, target, result) in [
        ("a", "b", "first"),
        ("b", "a", "remembered"),
        ("a", "plain", "none"),
    ] {
        capture_trace(|trace| {
            click(&mut visual, window, cx, &format!("TAB-{target}"));
            assert!(trace.warnings().is_empty(), "{:?}", trace.warnings());
            assert!(trace.errors().is_empty(), "{:?}", trace.errors());
            let groups = tab_focus_groups(trace);
            let (selected, press) = groups
                .split_last()
                .expect("missing transfer to clicked tab");
            // A draw during the press returns focus to the still-selected tab.
            for group in press {
                assert_group_reports_result(trace, group, "tabs", previous, &["remembered"]);
            }
            assert_group_reports_result(trace, selected, "tabs", target, &[result]);
            assert!(
                !group_text(trace, selected).contains("SecretPlainTitle"),
                "tab-focus group must not leak plain tab title"
            );
        });
    }
}

#[gpui::test]
fn logs_no_tab_focus_group_when_focus_is_elsewhere(cx: &mut TestAppContext) {
    let _guard = lock_test();
    let cards = Cards::default();
    let model = cx.update(|cx| {
        init_shell(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        let mut names = Names::new(&["a", "b"]);
        names.later = true;
        let model = cx.new(|_| names);
        ext.provide_window(cx, model.clone());
        register_components(cx, &ext, &cards);
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "other", "tour.fields", "root", "children");
        ext.place(cx, "tabs", "yard.tabs", "root", "children");
        ext.item_tabs::<Names>(cx, "tabs");
        ext.place(cx, "name", "tour.fields", "tabs", "children");
        model
    });
    let window = open_window(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    click(&mut visual, window, cx, "NEW-tabs");
    click(&mut visual, window, cx, "FIELD-other-0");

    capture_trace(|trace| {
        cx.update(|cx| model.update(cx, |names, cx| names.apply(cx)));
        draw(window, cx);
        assert_eq!(selected(window, cx, "tabs").as_deref(), Some("name@new-1"));
        assert!(trace.warnings().is_empty(), "{:?}", trace.warnings());
        assert!(trace.errors().is_empty(), "{:?}", trace.errors());
        let groups = tab_focus_groups(trace);
        assert!(
            groups.is_empty(),
            "expected no tab-focus group when focus is elsewhere: {groups:?}"
        );
    });
}
