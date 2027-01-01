yard_log_capture::install_before_main!();

#[allow(dead_code)]
#[path = "support/menu.rs"]
mod support;

use gpui::{
    InteractiveElement, IntoElement, Modifiers, ParentElement, Styled, TestAppContext, div, point,
    px,
};
use std::{cell::RefCell, rc::Rc};
use support::{Fixture, Rename, button, popover, target};
use tracing::Level;
use yard_ui::{ContextMenuExt, Menu};

#[gpui::test]
fn menus_log_open_sources_run_index_and_close_without_user_labels(cx: &mut TestAppContext) {
    const SECRET: &str = "private-report-customer-381947";
    let card = Rc::new(RefCell::new(None));
    let mut fixture = Fixture::open(cx, move |host, _, _| {
        div()
            .size_full()
            .relative()
            .child(target(host, SECRET))
            .child(button(host))
            .child(popover(card.clone()))
            .into_any_element()
    });
    let focus = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.target.clone());
    let pointer = fixture.bounds("context-target").center();
    yard_log_capture::capture_logs(|trace| {
        fixture.right_click(pointer, Modifiers::default());
        let groups_before_hover = trace.groups().len();
        let lines_before_hover = trace.lines().len();
        fixture.hover("menu-row-4");
        let groups_after_hover = trace.groups();
        let lines_after_hover = trace.lines();
        let hover_groups = groups_after_hover[groups_before_hover..]
            .iter()
            .filter(|record| {
                record.target.starts_with("yard_ui") && record.target.contains("menu")
            });
        let hover_lines = lines_after_hover[lines_before_hover..]
            .iter()
            .filter(|record| {
                record.target.starts_with("yard_ui") && record.target.contains("menu")
            });
        let mut hover_count = 0usize;
        for record in hover_groups {
            hover_count += 1;
            assert_eq!(record.level, Level::TRACE, "{record:?}");
        }
        for record in hover_lines {
            hover_count += 1;
            assert_eq!(record.level, Level::TRACE, "{record:?}");
        }
        assert!(hover_count > 0, "hover should emit a menu log");
        fixture.key("escape");

        fixture.focus(&focus);
        fixture.key("shift-f10");
        fixture.key("tab");
        fixture.click("menu-button-host");
        fixture.click("outside");

        fixture.focus(&focus);
        fixture
            .visual
            .update(|window, cx| yard_ui::show_context_menu_for_element(&focus, window, cx));
        fixture.draw();
        fixture.key("end");
        fixture.key("enter");

        fixture.visual.update(|window, cx| {
            Menu::new("logged-extension")
                .entry("Entry", |_, _| {})
                .open(window, cx, point(px(70.), px(60.)));
        });
        fixture.draw();
        fixture.key("escape");
        fixture.click("popover-trigger-host");
        fixture.key("escape");

        let groups = trace.groups();
        for (via, id) in [
            ("pointer", "file-actions"),
            ("keyboard", "file-actions"),
            ("button", "file-actions"),
            ("accessibility", "file-actions"),
            ("extension", "logged-extension"),
        ] {
            assert!(
                groups.iter().any(|span| {
                    span.name == "menu-open"
                        && span.fields.get("via").map(|v| v.trim_matches('"')) == Some(via)
                        && span.fields.get("id").map(|v| v.trim_matches('"')) == Some(id)
                }),
                "missing menu-open for {via}"
            );
        }
        assert!(groups.iter().any(|span| {
            span.name == "menu-run"
                && span.fields.get("id").map(|v| v.trim_matches('"')) == Some("file-actions")
                && span.fields.get("item").map(|v| v.trim_matches('"')) == Some("6")
        }));
        assert!(groups.iter().any(|span| {
            span.name == "popover-open"
                && span.fields.get("id").map(|v| v.trim_matches('"')) == Some("preview-popover")
        }));
        let reasons: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|event| {
                event.level == Level::DEBUG
                    && event.target.starts_with("yard_ui")
                    && (event.target.contains("menu") || event.target.contains("popover"))
            })
            .filter_map(|event| {
                event
                    .fields
                    .get("reason")
                    .map(|value| value.trim_matches('"').to_lowercase())
            })
            .collect();
        for reason in ["escape", "tab", "outside", "run"] {
            assert!(
                reasons.iter().any(|logged| logged.contains(reason)),
                "{reason} missing from {reasons:?}"
            );
        }
        trace.assert_absent(&[SECRET], "user label in menu log");
    });
}

#[gpui::test]
fn menu_action_without_explicit_focus_logs_inside_menu_run(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |host, _, _| {
        let focus = host.target.clone();
        let hits = host.hits.clone();
        div()
            .id("action-log-target")
            .absolute()
            .top(px(55.))
            .left(px(35.))
            .w(px(120.))
            .h(px(34.))
            .track_focus(&focus)
            .on_action(move |_: &Rename, _, _| {
                tracing::debug!(action = "rename", "menu action ran");
                hits.borrow_mut().push("rename");
            })
            .context_menu(|_, _, _| {
                Menu::new("action-no-focus").action("Rename", Box::new(Rename), None)
            })
            .child("Files")
            .into_any_element()
    });

    yard_log_capture::capture_logs(|trace| {
        fixture.key("shift-f10");
        fixture.key("enter");

        assert_eq!(
            fixture
                .root
                .read_with(&fixture.visual, |host, _| host.hits.borrow().clone()),
            ["rename"]
        );
        let groups = trace.groups();
        let lines = trace.lines();
        let handler_event = lines
            .iter()
            .find(|event| event.message == "menu action ran")
            .expect("action handler should emit a tracing event");
        let in_menu_run = groups
            .iter()
            .filter(|group| group.name == "menu-run")
            .any(|group| {
                let ids = yard_log_capture::group_and_descendants(&groups, group.id);
                handler_event.group.is_some_and(|id| ids.contains(&id))
            });
        assert!(
            in_menu_run,
            "action handler logged outside `menu-run`: event={handler_event:?}, groups={groups:?}"
        );
    });
}

#[gpui::test]
fn nested_submenu_logs_one_error_with_menu_id_and_without_label(cx: &mut TestAppContext) {
    const MENU_ID: &str = "nested-submenu-menu";
    const SECRET_SUBMENU: &str = "private-nested-submenu-719283";
    const SECRET_ENTRY: &str = "private-nested-entry-482019";

    let mut fixture = Fixture::open(cx, |_, _, _| div().into_any_element());
    yard_log_capture::capture_logs(|trace| {
        fixture.visual.update(|window, cx| {
            Menu::new(MENU_ID)
                .submenu("Level one", |sub| {
                    sub.entry("Before", |_, _| {})
                        .submenu(SECRET_SUBMENU, |deep| deep.entry(SECRET_ENTRY, |_, _| {}))
                        .entry("After", |_, _| {})
                })
                .open(window, cx, point(px(40.), px(40.)));
        });
        fixture.draw();
        fixture.key("right");

        let diag_errors: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| {
                record.level == log::Level::Error && record.target.starts_with("yard_ui")
            })
            .collect();
        let trace_errors: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|event| event.level == Level::ERROR && event.target.starts_with("yard_ui"))
            .collect();

        assert!(
            trace_errors.len() <= 1
                && diag_errors.len() <= 1
                && (trace_errors.len() == 1 || diag_errors.len() == 1),
            "expected exactly one ERROR for nested submenu: trace={trace_errors:#?}, log={diag_errors:#?}"
        );
        for event in &trace_errors {
            assert!(
                event.message.contains(MENU_ID)
                    || event
                        .fields
                        .iter()
                        .any(|(key, value)| key.contains(MENU_ID) || value.contains(MENU_ID)),
                "ERROR event must name menu id {MENU_ID:?}: {event:?}"
            );
        }
        for record in &diag_errors {
            assert!(
                record.message.contains(MENU_ID),
                "ERROR diagnostic must name menu id {MENU_ID:?}: {record:?}"
            );
        }
        trace.assert_absent(
            &[SECRET_SUBMENU, SECRET_ENTRY],
            "nested submenu error leaked secret",
        );
    });
}

#[gpui::test]
fn one_level_submenu_logs_no_error(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |_, _, _| div().into_any_element());
    yard_log_capture::capture_logs(|trace| {
        fixture.visual.update(|window, cx| {
            Menu::new("one-level-menu")
                .submenu("Level one", |sub| sub.entry("Child", |_, _| {}))
                .open(window, cx, point(px(40.), px(40.)));
        });
        fixture.draw();
        fixture.key("right");
        fixture.key("escape");
        fixture.key("escape");

        let diag_errors: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| {
                record.level == log::Level::Error && record.target.starts_with("yard_ui")
            })
            .collect();
        let trace_errors: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|event| event.level == Level::ERROR && event.target.starts_with("yard_ui"))
            .collect();
        assert!(
            trace_errors.is_empty() && diag_errors.is_empty(),
            "one-level submenu must log no ERROR: trace={trace_errors:#?}, log={diag_errors:#?}"
        );
    });
}

#[gpui::test]
fn removing_popover_trigger_logs_trigger_removed(cx: &mut TestAppContext) {
    let show = Rc::new(std::cell::Cell::new(true));
    let visible = show.clone();
    let card = Rc::new(RefCell::new(None));
    let mut fixture = Fixture::open(cx, move |_, _, _| {
        div()
            .size_full()
            .relative()
            .children(visible.get().then(|| popover(card.clone())))
            .into_any_element()
    });

    yard_log_capture::capture_logs(|trace| {
        fixture.click("popover-trigger-host");
        fixture.bounds("popover-card");

        show.set(false);
        fixture
            .root
            .update(&mut fixture.visual, |_, cx| cx.notify());
        fixture.draw();
        fixture.draw();

        assert!(
            fixture.visual.debug_bounds("popover-card").is_none(),
            "popover must close when its trigger is removed"
        );
        let closed_trigger_removed = trace.lines().into_iter().any(|event| {
            event.level == Level::DEBUG
                && event.target.starts_with("yard_ui")
                && event.target.contains("popover")
                && event.fields.get("reason").map(|v| v.trim_matches('"'))
                    == Some("trigger-removed")
        });
        assert!(
            closed_trigger_removed,
            "expected debug popover close with reason=trigger-removed, got {:#?}",
            trace.lines()
        );
    });
}
