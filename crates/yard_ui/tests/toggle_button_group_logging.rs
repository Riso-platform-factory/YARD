//! YARD#165 item 6a: logging of `ToggleButtonGroup`
//! (`docs/src/development/form-controls.md`, `### ToggleButtonGroup`).

yard_log_capture::install_before_main!();

#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;
#[allow(dead_code)]
#[path = "support/form_controls.rs"]
mod support;

use gpui::{IntoElement, TestAppContext, accesskit::Role};
use std::collections::BTreeSet;
use support::Form;
use tracing::Level;
use yard_ui::{IconName, ToggleButtonGroup};

const ID: &str = "logging-toggle";
const OPTIONS: [(&str, &str); 3] = [
    ("logging-toggle-list", "List"),
    ("logging-toggle-grid", "Grid"),
    ("logging-toggle-tree", "Tree"),
];

#[gpui::test]
fn a_change_logs_form_control_change_with_the_toggle_group_control(cx: &mut TestAppContext) {
    yard_log_capture::capture_trace(|trace| {
        let selected = std::rc::Rc::new(std::cell::Cell::new(0));
        let mut form = Form::open(cx, {
            let selected = selected.clone();
            move || {
                let next = selected.clone();
                ToggleButtonGroup::new(ID, "View")
                    .option(OPTIONS[0].0, OPTIONS[0].1)
                    .option(OPTIONS[1].0, OPTIONS[1].1)
                    .option(OPTIONS[2].0, OPTIONS[2].1)
                    .selected(selected.get())
                    .on_change(move |index, window, _| {
                        next.set(index);
                        window.refresh();
                    })
                    .into_any_element()
            }
        });
        // One change by click, one by an arrow, and a click on the selected option.
        form.click(OPTIONS[2].0);
        form.visual
            .update(|window, cx| window.focus(&form.before, cx));
        form.key("tab");
        form.key("left");
        form.click(OPTIONS[1].0);
        assert_eq!(selected.get(), 1);

        let all_groups = trace.groups();
        let all_lines = trace.lines();
        let changes: Vec<_> = all_groups
            .iter()
            .filter(|group| group.name == "form-control-change")
            .collect();
        assert_eq!(
            changes.len(),
            2,
            "one form-control-change per change, none for the selected option: {changes:#?}"
        );
        for group in changes {
            assert!(group.target.starts_with("yard_ui"), "{group:?}");
            assert_eq!(
                group.level,
                Level::DEBUG,
                "a change is logged at debug: {group:?}"
            );
            assert_eq!(
                group.fields.get("control").map(|v| v.trim_matches('"')),
                Some("toggle_button_group"),
                "{group:?}"
            );
            assert_eq!(
                group.fields.get("id").map(|v| v.trim_matches('"')),
                Some(ID),
                "{group:?}"
            );
            let mut scope_ids = BTreeSet::from([group.id]);
            loop {
                let before = scope_ids.len();
                for candidate in &all_groups {
                    if let Some(parent) = candidate.parent
                        && scope_ids.contains(&parent)
                    {
                        scope_ids.insert(candidate.id);
                    }
                }
                if scope_ids.len() == before {
                    break;
                }
            }
            let lines: Vec<_> = all_lines
                .iter()
                .filter(|line| line.group.is_some_and(|id| scope_ids.contains(&id)))
                .collect();
            assert!(
                lines.iter().any(|event| event.level == Level::DEBUG),
                "the change group holds a debug line: {lines:?}"
            );
            assert!(
                lines
                    .iter()
                    .all(|event| event.level != Level::WARN && event.level != Level::ERROR),
                "a change is not a warning: {lines:?}"
            );
        }
    });
}

#[gpui::test]
fn an_option_without_a_label_warns_once(cx: &mut TestAppContext) {
    let unnamed = || {
        ToggleButtonGroup::new("unnamed-toggle", "View")
            .option("unnamed-toggle-list", "List")
            .icon_option("unnamed-toggle-tree", IconName::ListTree, "")
            .selected(0)
            .on_change(|_, _, _| {})
    };
    let tree = yard_log_capture::capture_trace(|trace| {
        let mut form = Form::open(cx, move || unnamed().into_any_element());
        form.draw();
        form.draw();
        form.key("tab");
        form.key("right");
        let tree = a11y::draw_tree(&mut form.visual);

        let lines = trace.lines();
        let warnings: Vec<_> = lines
            .iter()
            .filter(|event| event.target.starts_with("yard_ui") && event.level == Level::WARN)
            .collect();
        assert_eq!(
            warnings.len(),
            1,
            "an option with an empty label warns once, not on every draw: {warnings:#?}"
        );
        tree
    });

    let (group_id, _) = a11y::find_in(&tree, a11y::root_id(&tree), Role::RadioGroup, "View");
    let options: Vec<_> = a11y::descendants(&tree, group_id)
        .into_iter()
        .filter(|(_, option)| option.role() == Role::RadioButton)
        .collect();
    assert_eq!(options.len(), 2);
    assert!(
        options[1].1.label().is_none_or(str::is_empty),
        "the option is drawn without a name: {:?}",
        options[1].1.label()
    );
    assert_eq!(options[0].1.label(), Some("List"));
}
