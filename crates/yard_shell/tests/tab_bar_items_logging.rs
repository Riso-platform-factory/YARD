//! Logging acceptance tests for #82 `tabs-trailing-actions`.
//! Every test in this binary runs under `yard_test::capture_logs` so tracing
//! callsites and diagnostic records are captured consistently under one lock.

use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Context, DismissEvent, EventEmitter, FocusHandle,
    Focusable, InteractiveElement, IntoElement, Pixels, Render, Styled, TestAppContext,
    VisualTestContext, Window, div, px, size,
};
use std::{cell::Cell, rc::Rc};
use tracing::Level;
use yard_shell::{Bar, Bars, Click, Extension, Item};
use yard_test::{TraceGroup, capture_logs, press_key};
use yard_ui::IconName;

yard_test::install_before_main!();

gpui::actions!(probe, [LogTabAction]);

struct Card(String);

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let node = self.0.clone();
        div()
            .debug_selector(move || format!("CARD-{node}"))
            .size_full()
    }
}

struct Popup(FocusHandle);

impl Focusable for Popup {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.0.clone()
    }
}

impl EventEmitter<DismissEvent> for Popup {}

impl Render for Popup {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("log-tab-popup")
            .w(px(120.))
            .h(px(80.))
            .track_focus(&self.0)
    }
}

fn draw(window: AnyWindowHandle, cx: &mut TestAppContext) {
    cx.run_until_parked();
    window
        .update(cx, |_, window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing debug bounds for {selector}"));
    visual.simulate_click(bounds.center(), Default::default());
    visual.run_until_parked();
}

fn field<'a>(group: &'a TraceGroup, name: &str) -> &'a str {
    group
        .fields
        .get(name)
        .unwrap_or_else(|| panic!("missing field {name} in {group:?}"))
}

#[gpui::test]
fn tab_bar_item_operations_log_expected_groups_and_only_refusals_error(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        cx.update(|cx| {
            yard_ui::init(cx);
            yard_shell::bind_default_keys(cx);
            yard_shell::configure_bars(cx, Bars::default());
        });
        let ext = cx.update(|cx| {
            let ext = Extension::new(cx, "probe").unwrap();
            ext.register(cx, "probe.card", &[], |node, _, _, cx| {
                cx.new(|_| Card(node.to_string())).into()
            });
            ext.on_action(cx, |_: &LogTabAction, _, _| {
                tracing::info!("tab item action handled");
            });

            ext.place_root(cx, "root", "yard.row");
            ext.place(cx, "main_tabs", "yard.tabs", "root", "children");
            ext.place(cx, "a", "probe.card", "main_tabs", "children");
            ext.place(cx, "b", "probe.card", "main_tabs", "children");
            ext.place(cx, "plain_row", "yard.row", "root", "children");
            ext.place(cx, "c", "probe.card", "plain_row", "children");

            // Valid items on a `yard.tabs` node.
            ext.register_item(
                cx,
                Item::new("act")
                    .at(Bar::tabs("main_tabs"))
                    .icon(IconName::Check.into())
                    .on_click(Click::action(LogTabAction)),
            );
            ext.register_item(
                cx,
                Item::new("pop")
                    .at(Bar::tabs("main_tabs"))
                    .text("Details")
                    .on_click(Click::popup(|_, cx| {
                        let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                        cx.new(|_| Popup(focus)).into()
                    })),
            );
            // Missing node and non-tabs node: not errors.
            ext.register_item(
                cx,
                Item::new("missing-node")
                    .at(Bar::tabs("nowhere"))
                    .text("Ghost"),
            );
            ext.register_item(
                cx,
                Item::new("non-tabs-node")
                    .at(Bar::tabs("plain_row"))
                    .text("Row"),
            );
            // Refusals: neither icon nor text, blank node id, duplicate owner.
            ext.register_item(
                cx,
                Item::new("neither")
                    .at(Bar::tabs("main_tabs"))
                    .tooltip("Tooltip alone"),
            );
            ext.register_item(cx, Item::new("blank-empty").at(Bar::tabs("")).text("Empty"));
            ext.register_item(
                cx,
                Item::new("blank-spaces")
                    .at(Bar::tabs("   "))
                    .text("Spaces"),
            );

            let second = Extension::new(cx, "second").unwrap();
            second.register_item(
                cx,
                Item::new("act")
                    .at(Bar::tabs("main_tabs"))
                    .text("Duplicate"),
            );
            ext
        });

        let task =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let out = slot.clone();
        cx.update(|cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(task.await);
            })
            .detach();
        });
        cx.run_until_parked();
        let window: AnyWindowHandle = slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
            .into();
        cx.simulate_window_resize(window, size(px(1000.), px(600.)));
        draw(window, cx);
        let mut visual = VisualTestContext::from_window(window, cx);

        let groups = trace.groups();
        let registrations: Vec<_> = groups
            .iter()
            .filter(|g| {
                g.name == "item-register" && matches!(field(g, "extension"), "probe" | "second")
            })
            .collect();
        assert_eq!(registrations.len(), 8, "{registrations:#?}");

        let mut refusal_lines = Vec::new();
        for (extension, id, expected_side, refused) in [
            ("probe", "act", "main_tabs", false),
            ("probe", "pop", "main_tabs", false),
            ("probe", "missing-node", "nowhere", false),
            ("probe", "non-tabs-node", "plain_row", false),
            ("probe", "neither", "main_tabs", true),
            ("probe", "blank-empty", "", true),
            ("probe", "blank-spaces", "   ", true),
            ("second", "act", "main_tabs", true),
        ] {
            let matches: Vec<_> = registrations
                .iter()
                .filter(|g| field(g, "extension") == extension && field(g, "id") == id)
                .collect();
            assert_eq!(matches.len(), 1, "{extension}/{id}: {registrations:#?}");
            let group = matches[0];
            assert_eq!(group.level, Level::INFO);
            assert_eq!(
                field(group, "bar"),
                "tabs",
                "{extension}/{id} must log bar = \"tabs\": {group:?}"
            );
            assert_eq!(
                field(group, "side"),
                expected_side,
                "{extension}/{id} must log side = {expected_side:?}: {group:?}"
            );
            let errors: Vec<_> = trace
                .lines_in(group)
                .into_iter()
                .filter(|line| line.level == Level::ERROR)
                .collect();
            assert_eq!(
                errors.len(),
                usize::from(refused),
                "{extension}/{id}: {errors:?}"
            );
            refusal_lines.extend(errors);
        }

        let mark = groups.len();
        cx.update(|cx| {
            ext.update_item(cx, "act", |item| item.text("Run now"));
            ext.set_item_hidden(cx, "act", true);
            ext.set_item_hidden(cx, "act", false);
        });
        draw(window, cx);
        click(&mut visual, "yard-item-act");
        draw(window, cx);
        click(&mut visual, "yard-item-pop");
        draw(window, cx);
        assert!(visual.debug_bounds("yard-popup-pop").is_some());
        press_key(&mut visual, "escape");
        draw(window, cx);
        assert!(visual.debug_bounds("yard-popup-pop").is_none());

        // Hiding the tabs node while its popup is open logs item-popup{open = false}.
        click(&mut visual, "yard-item-pop");
        draw(window, cx);
        assert!(visual.debug_bounds("yard-popup-pop").is_some());
        window
            .update(cx, |_, window, cx| {
                ext.set_hidden(window, cx, "main_tabs", true)
            })
            .unwrap();
        draw(window, cx);
        assert!(visual.debug_bounds("yard-popup-pop").is_none());

        let groups = trace.groups();
        let mut operations = Vec::new();
        for group in &groups[mark..] {
            if !matches!(
                group.name.as_str(),
                "item-update" | "item-click" | "item-popup"
            ) {
                continue;
            }
            assert_eq!(group.level, Level::INFO);
            assert_eq!(field(group, "extension"), "probe");
            if group.name == "item-click" {
                let handler = groups
                    .iter()
                    .find(|candidate| {
                        candidate.name == "extension-action" && candidate.parent == Some(group.id)
                    })
                    .expect("action handler must run inside item-click");
                assert!(
                    trace
                        .lines_in(handler)
                        .iter()
                        .any(|line| line.message == "tab item action handled"),
                    "missing handler log inside item-click"
                );
            }
            operations.push((
                group.name.as_str(),
                field(group, "id"),
                group.fields.get("open").map(String::as_str),
            ));
        }
        assert_eq!(
            operations,
            [
                ("item-update", "act", None),
                ("item-update", "act", None),
                ("item-update", "act", None),
                ("item-click", "act", None),
                ("item-popup", "pop", Some("true")),
                ("item-popup", "pop", Some("false")),
                ("item-popup", "pop", Some("true")),
                ("item-popup", "pop", Some("false")),
            ]
        );

        let all_trace_errors: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|line| line.level == Level::ERROR)
            .collect();
        assert_eq!(
            all_trace_errors.len(),
            refusal_lines.len(),
            "only refused items may log trace ERROR: {all_trace_errors:?}"
        );
        let all_diagnostic_errors: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| record.level == log::Level::Error)
            .collect();
        assert_eq!(
            all_diagnostic_errors.len(),
            refusal_lines.len(),
            "only refused items may log diagnostic Error: {all_diagnostic_errors:?}"
        );
    });
}

#[gpui::test]
fn drawing_tab_bar_items_and_open_popup_logs_nothing_above_trace(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        cx.update(|cx| {
            yard_ui::init(cx);
            yard_shell::bind_default_keys(cx);
            yard_shell::configure_bars(cx, Bars::default());
        });
        cx.update(|cx| {
            let ext = Extension::new(cx, "probe").unwrap();
            ext.register(cx, "probe.card", &[], |node, _, _, cx| {
                cx.new(|_| Card(node.to_string())).into()
            });
            ext.place_root(cx, "main_tabs", "yard.tabs");
            ext.place(cx, "a", "probe.card", "main_tabs", "children");
            ext.place(cx, "b", "probe.card", "main_tabs", "children");
            ext.register_item(
                cx,
                Item::new("pop")
                    .at(Bar::tabs("main_tabs"))
                    .text("Details")
                    .on_click(Click::popup(|_, cx| {
                        let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                        cx.new(|_| Popup(focus)).into()
                    })),
            );
        });
        let task =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let out = slot.clone();
        cx.update(|cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(task.await);
            })
            .detach();
        });
        cx.run_until_parked();
        let window: AnyWindowHandle = slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
            .into();
        cx.simulate_window_resize(window, size(px(900.), px(600.)));
        draw(window, cx);
        let mut visual = VisualTestContext::from_window(window, cx);

        for open in [false, true] {
            if open {
                click(&mut visual, "yard-item-pop");
                draw(window, cx);
                assert!(visual.debug_bounds("yard-popup-pop").is_some());
            }
            let (groups_before, lines_before, records_before) = (
                trace.groups().len(),
                trace.lines().len(),
                trace.records().len(),
            );
            visual.update(|window, cx| {
                for _ in 0..5 {
                    window.refresh();
                    window.draw(cx).clear(cx);
                }
            });
            let new_groups = trace.groups().split_off(groups_before);
            let new_lines = trace.lines().split_off(lines_before);
            let new_records = trace.records().split_off(records_before);
            assert!(
                new_groups
                    .iter()
                    .all(|g| !g.target.starts_with("yard_") || g.level == Level::TRACE),
                "open={open}: unexpected groups per frame: {new_groups:?}"
            );
            assert!(
                new_lines
                    .iter()
                    .all(|l| !l.target.starts_with("yard_") || l.level == Level::TRACE),
                "open={open}: unexpected lines per frame: {new_lines:?}"
            );
            assert!(
                new_records
                    .iter()
                    .all(|r| !r.target.starts_with("yard_") || r.level == log::Level::Trace),
                "open={open}: unexpected diagnostic records per frame: {new_records:?}"
            );
        }
        trace.assert_no_errors();
    });
}

fn tab_bar_rect(visual: &mut VisualTestContext, node: &str) -> Bounds<Pixels> {
    visual.update(|window, cx| {
        let tabs = yard_shell::node_bounds(window, cx, node)
            .unwrap_or_else(|| panic!("missing node bounds for {node}"));
        let height = yard_ui::tab_bar_height(cx);
        Bounds::new(tabs.origin, size(tabs.size.width, height))
    })
}

fn assert_inside(outer: Bounds<Pixels>, inner: Bounds<Pixels>, label: &str) {
    assert!(
        inner.left() >= outer.left() - px(1.)
            && inner.top() >= outer.top() - px(1.)
            && inner.right() <= outer.right() + px(1.)
            && inner.bottom() <= outer.bottom() + px(2.),
        "{label}: {inner:?} is not inside {outer:?}"
    );
}

#[gpui::test]
fn tabs_node_in_only_first_of_two_windows_shows_item_there_only_without_errors(
    cx: &mut TestAppContext,
) {
    capture_logs(|trace| {
        let home = tempfile::tempdir().unwrap();
        let layout_path = home.path().join("layout.json");
        let layouts_dir = home.path().join("layouts");
        let action_hits = Rc::new(Cell::new(0));
        let hits = action_hits.clone();

        cx.update(|cx| {
            yard_ui::init(cx);
            yard_shell::bind_default_keys(cx);
            yard_shell::configure_bars(cx, Bars::default());
            yard_shell::set_layout_file(cx, layout_path);
            yard_shell::set_named_layout_files(cx, move |name| {
                layouts_dir.join(format!("{name}.json"))
            });
        });

        let ext = cx.update(|cx| {
            let ext = Extension::new(cx, "probe").unwrap();
            ext.register(cx, "probe.card", &[], |node, _, _, cx| {
                cx.new(|_| Card(node.to_string())).into()
            });
            ext.on_action(cx, move |_: &LogTabAction, _, _| {
                hits.set(hits.get() + 1);
            });

            ext.place_root(cx, "root", "yard.row");
            ext.place(cx, "plain", "probe.card", "root", "children");
            ext.named_layout(cx, "probe.with_tabs", |layout| {
                layout.add("only_tabs", "yard.tabs", "root", "children");
                layout.add("a", "probe.card", "only_tabs", "children");
                layout.add("b", "probe.card", "only_tabs", "children");
            });

            ext.register_item(
                cx,
                Item::new("first-only-act")
                    .at(Bar::tabs("only_tabs"))
                    .icon(IconName::Check.into())
                    .text("Run")
                    .order(0)
                    .on_click(Click::action(LogTabAction)),
            );
            ext.register_item(
                cx,
                Item::new("first-only-pop")
                    .at(Bar::tabs("only_tabs"))
                    .text("Details")
                    .order(1)
                    .on_click(Click::popup(|_, cx| {
                        let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                        cx.new(|_| Popup(focus)).into()
                    })),
            );
            ext
        });

        let task =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let out = slot.clone();
        cx.update(|cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(task.await);
            })
            .detach();
        });
        cx.run_until_parked();
        let first: AnyWindowHandle = slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
            .into();
        cx.simulate_window_resize(first, size(px(900.), px(600.)));
        draw(first, cx);
        let mut one = VisualTestContext::from_window(first, cx);

        let task =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let out = slot.clone();
        cx.update(|cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(task.await);
            })
            .detach();
        });
        cx.run_until_parked();
        let second: AnyWindowHandle = slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
            .into();
        cx.simulate_window_resize(second, size(px(900.), px(600.)));
        draw(second, cx);
        let mut two = VisualTestContext::from_window(second, cx);

        // Neither window has `only_tabs` in the default layout.
        for (label, visual) in [("first", &mut one), ("second", &mut two)] {
            assert!(
                visual.debug_bounds("yard-item-first-only-act").is_none(),
                "{label} must not show item before tabs node exists"
            );
            assert!(
                visual.debug_bounds("yard-item-first-only-pop").is_none(),
                "{label} must not show popup item before tabs node exists"
            );
        }

        // Case 1: a named layout places `only_tabs` in the first window only.
        first
            .update(cx, |_, window, cx| {
                ext.show_layout(window, cx, "probe.with_tabs");
            })
            .unwrap();
        draw(first, cx);
        draw(second, cx);

        first
            .update(cx, |_, window, _| window.activate_window())
            .unwrap();
        cx.run_until_parked();
        let bar = tab_bar_rect(&mut one, "only_tabs");
        let act_bounds = one
            .debug_bounds("yard-item-first-only-act")
            .expect("item must show in first window's tabs bar");
        let pop_bounds = one
            .debug_bounds("yard-item-first-only-pop")
            .expect("popup item must show in first window's tabs bar");
        assert_inside(bar, act_bounds, "act item inside first window's tabs bar");
        assert_inside(bar, pop_bounds, "pop item inside first window's tabs bar");
        assert!(
            act_bounds.left() >= one.debug_bounds("TAB-b").unwrap().right(),
            "item sits right of tabs in first window"
        );

        second
            .update(cx, |_, window, _| window.activate_window())
            .unwrap();
        cx.run_until_parked();
        assert!(
            two.debug_bounds("CARD-plain").is_some(),
            "second window keeps the default layout"
        );
        assert!(
            two.debug_bounds("yard-item-first-only-act").is_none(),
            "second window without the tabs node must not show act item"
        );
        assert!(
            two.debug_bounds("yard-item-first-only-pop").is_none(),
            "second window without the tabs node must not show pop item"
        );

        // Interacting with and updating the items in the first window leaves the second clean.
        first
            .update(cx, |_, window, _| window.activate_window())
            .unwrap();
        cx.run_until_parked();
        click(&mut one, "yard-item-first-only-act");
        draw(first, cx);
        draw(second, cx);
        assert_eq!(action_hits.get(), 1);

        click(&mut one, "yard-item-first-only-pop");
        draw(first, cx);
        draw(second, cx);
        assert!(one.debug_bounds("yard-popup-first-only-pop").is_some());
        assert!(two.debug_bounds("yard-popup-first-only-pop").is_none());

        cx.update(|cx| ext.update_item(cx, "first-only-act", |item| item.text("Updated")));
        draw(first, cx);
        draw(second, cx);
        assert!(one.debug_bounds("yard-item-first-only-act").is_some());
        assert!(two.debug_bounds("yard-item-first-only-act").is_none());

        // Switching the first window back removes the tabs node and its items from both windows.
        first
            .update(cx, |_, window, cx| {
                ext.show_layout(window, cx, "yard.default");
            })
            .unwrap();
        draw(first, cx);
        draw(second, cx);
        for (label, visual) in [("first", &mut one), ("second", &mut two)] {
            assert!(
                visual.debug_bounds("yard-item-first-only-act").is_none(),
                "{label}: item must hide after switching back to default"
            );
            assert!(
                visual.debug_bounds("yard-item-first-only-pop").is_none(),
                "{label}: popup item must hide after switching back to default"
            );
            assert!(
                visual.debug_bounds("yard-popup-first-only-pop").is_none(),
                "{label}: popup must be closed after switching back to default"
            );
        }

        // Case 2: a user-layer op places `only_tabs` in the first window only.
        first
            .update(cx, |_, window, cx| {
                ext.add(window, cx, "only_tabs", "yard.tabs", "root", "children");
                ext.add(window, cx, "c", "probe.card", "only_tabs", "children");
            })
            .unwrap();
        draw(first, cx);
        draw(second, cx);

        first
            .update(cx, |_, window, _| window.activate_window())
            .unwrap();
        cx.run_until_parked();
        let bar = tab_bar_rect(&mut one, "only_tabs");
        let act_bounds = one
            .debug_bounds("yard-item-first-only-act")
            .expect("item must show in first window after user-layer add");
        assert_inside(bar, act_bounds, "act item inside user-layer tabs bar");
        assert!(
            two.debug_bounds("yard-item-first-only-act").is_none(),
            "second window must not show item after user-layer add in first window"
        );
        assert!(
            two.debug_bounds("yard-item-first-only-pop").is_none(),
            "second window must not show popup item after user-layer add in first window"
        );

        trace.assert_no_errors();
    });
}
