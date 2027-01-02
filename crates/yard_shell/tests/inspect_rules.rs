use gpui::{AppContext, IntoElement, ParentElement, SharedString, Styled, TestAppContext};
use std::{cell::Cell, collections::BTreeMap, fmt::Write as _, rc::Rc};
use yard_log_capture::{Trace, TraceGroup, TraceLine};
use yard_shell as shell;

yard_log_capture::install_before_main!();

fn ancestors_of(by_id: &BTreeMap<u64, &TraceGroup>, parent: Option<u64>) -> Vec<String> {
    let mut stack = Vec::new();
    let mut cur = parent;
    while let Some(id) = cur {
        let Some(group) = by_id.get(&id) else {
            break;
        };
        stack.push(group.name.clone());
        cur = group.parent;
    }
    stack.reverse();
    stack
}

fn line_fields(line: &TraceLine) -> String {
    let mut text = String::new();
    if !line.message.is_empty() {
        write!(text, " message={}", line.message).unwrap();
    }
    for (key, value) in &line.fields {
        write!(text, " {key}={}", value.trim_matches('"')).unwrap();
    }
    text
}

fn groups_since(trace: &Trace, from: usize) -> Vec<(String, Vec<String>)> {
    let all = trace.groups();
    let by_id: BTreeMap<u64, &TraceGroup> = all.iter().map(|g| (g.id, g)).collect();
    all[from..]
        .iter()
        .map(|g| (g.name.clone(), ancestors_of(&by_id, g.parent)))
        .collect()
}

fn events_since(trace: &Trace, from: usize) -> Vec<(String, Vec<String>)> {
    let all = trace.groups();
    let by_id: BTreeMap<u64, &TraceGroup> = all.iter().map(|g| (g.id, g)).collect();
    trace.lines()[from..]
        .iter()
        .map(|line| (line_fields(line), ancestors_of(&by_id, line.group)))
        .collect()
}

fn info_events_since(trace: &Trace, from: usize) -> Vec<(String, Vec<String>)> {
    let all = trace.groups();
    let by_id: BTreeMap<u64, &TraceGroup> = all.iter().map(|g| (g.id, g)).collect();
    trace.lines()[from..]
        .iter()
        .filter(|line| line.level == tracing::Level::INFO)
        .map(|line| (line_fields(line), ancestors_of(&by_id, line.group)))
        .collect()
}

fn host(app: &mut TestAppContext) -> shell::Extension {
    app.update(|cx| {
        yard_ui::init(cx);
        let host = shell::Extension::new(cx, "tour").unwrap();
        host.register(cx, "tour.card", &[], |_, _, _, cx| {
            cx.new(|_| gpui::Empty).into()
        });
        host.place_root(cx, "root", "yard.row");
        host.place(cx, "a", "tour.card", "root", "children");
        host.place(cx, "b", "tour.card", "root", "children");
        host
    })
}

fn open(app: &mut TestAppContext) -> gpui::WindowHandle<shell::Shell> {
    {
        let __yard_open = app.update(|cx| cx.open_window(Default::default(), shell::new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        app.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        app.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    }
}

#[gpui::test]
fn moving_a_default_node_keeps_its_origin(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let host = host(&mut app);
    let window = open(&mut app);
    window
        .update(&mut app, |_, window, cx| {
            host.move_node(window, cx, "b", "root", "children", 0);
            let nodes = shell::inspect(window, cx);
            assert_eq!(nodes[1].id, "b");
            assert_eq!(nodes[1].origin, shell::Origin::Default);
        })
        .unwrap();
}

#[gpui::test]
fn a_named_node_leaves_on_default_and_readded_ids_belong_to_their_layer(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let host = host(&mut app);
    app.update(|cx| {
        host.named_layout(cx, "tour.extra", |layout| {
            layout.remove("a");
            layout.add("a", "tour.card", "root", "children");
            layout.add("extra", "tour.card", "root", "children");
        })
    });
    let window = open(&mut app);
    window
        .update(&mut app, |_, window, cx| {
            host.show_layout(window, cx, "tour.extra");
            let nodes = shell::inspect(window, cx);
            for id in ["a", "extra"] {
                let node = nodes.iter().find(|node| node.id == id).unwrap();
                assert_eq!(node.origin, shell::Origin::NamedLayout("tour.extra".into()));
            }
            host.remove(window, cx, "extra");
            host.add(window, cx, "extra", "tour.card", "root", "children");
            assert_eq!(
                shell::inspect(window, cx).last().unwrap().origin,
                shell::Origin::UserLayer
            );
            host.show_layout(window, cx, "yard.default");
            let nodes = shell::inspect(window, cx);
            assert_eq!(
                nodes
                    .iter()
                    .map(|node| node.id.as_str())
                    .collect::<Vec<_>>(),
                ["root", "a", "b"]
            );
            assert!(
                nodes
                    .iter()
                    .all(|node| node.origin == shell::Origin::Default)
            );
        })
        .unwrap();
}

struct Names;
impl shell::Items for Names {
    fn items(&self) -> Vec<SharedString> {
        vec!["ada".into()]
    }
}
struct Container(shell::Slots);
impl gpui::Render for Container {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().size_full().children(self.0.views("children"))
    }
}

#[gpui::test]
fn copies_follow_the_templates_own_hidden_flag(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let host = app.update(|cx| {
        yard_ui::init(cx);
        let host = shell::Extension::new(cx, "tour").unwrap();
        host.register(cx, "tour.names", &["children"], |_, slots, _, cx| {
            cx.new(|_| Container(slots)).into()
        });
        host.provide::<Names>(cx, "tour.names", |_, cx| cx.new(|_| Names));
        host.register(cx, "tour.card", &[], |_, _, _, cx| {
            cx.new(|_| gpui::Empty).into()
        });
        host.place_root(cx, "root", "tour.names");
        host.place(cx, "row", "yard.row", "root", "children");
        host.item_slot::<Names>(cx, "row", "children");
        host.place(cx, "name", "tour.card", "row", "children");
        host
    });
    let window = open(&mut app);
    window
        .update(&mut app, |_, window, cx| {
            for hidden in [true, false, true, false] {
                host.set_hidden(window, cx, "name", hidden);
                let nodes = shell::inspect(window, cx);
                let copy = nodes.iter().find(|node| node.id == "name@ada").unwrap();
                assert_eq!(copy.hidden, hidden);
                assert_eq!(copy.origin, shell::Origin::Copy("ada".into()));
                assert_eq!(copy.depth, 2);
            }
        })
        .unwrap();
}

#[gpui::test]
fn subscriptions_for_two_windows_can_be_dropped_in_any_order(cx: &mut TestAppContext) {
    for order in [[0, 1, 2, 3], [3, 2, 1, 0], [1, 3, 0, 2], [2, 0, 3, 1]] {
        let mut app = cx.new_app();
        let host = host(&mut app);
        let one = open(&mut app);
        let two = open(&mut app);
        let calls: Vec<_> = (0..4).map(|_| Rc::new(Cell::new(0))).collect();
        let mut subscriptions: Vec<_> = calls
            .iter()
            .enumerate()
            .map(|(index, calls)| {
                let calls = calls.clone();
                let window = if index < 2 { one } else { two };
                Some(
                    window
                        .update(&mut app, |_, window, cx| {
                            shell::observe_layout(window, cx, move |_, _| {
                                calls.set(calls.get() + 1)
                            })
                        })
                        .unwrap(),
                )
            })
            .collect();
        let mut expected = [0; 4];
        for drop_index in order {
            subscriptions[drop_index].take();
            one.update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "a", true)
            })
            .unwrap();
            for (index, subscription) in subscriptions.iter().enumerate() {
                if index < 2 {
                    expected[index] += usize::from(subscription.is_some());
                }
                assert_eq!(calls[index].get(), expected[index]);
            }
            two.update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "a", true)
            })
            .unwrap();
            for (index, subscription) in subscriptions.iter().enumerate() {
                if index >= 2 {
                    expected[index] += usize::from(subscription.is_some());
                }
                assert_eq!(calls[index].get(), expected[index]);
            }
        }
        let calls = Rc::new(Cell::new(0));
        let counter = calls.clone();
        let _replacement = two
            .update(&mut app, |_, window, cx| {
                shell::observe_layout(window, cx, move |_, _| counter.set(counter.get() + 1))
            })
            .unwrap();
        one.update(&mut app, |_, window, cx| {
            host.set_hidden(window, cx, "a", false)
        })
        .unwrap();
        assert_eq!(calls.get(), 0);
        two.update(&mut app, |_, window, cx| {
            host.set_hidden(window, cx, "a", false)
        })
        .unwrap();
        assert_eq!(calls.get(), 1);
    }
}

#[gpui::test]
fn registering_a_component_without_changing_the_tree_does_not_notify(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let host = host(&mut app);
    let window = open(&mut app);
    let calls = Rc::new(Cell::new(0));
    let counter = calls.clone();
    let _subscription = window
        .update(&mut app, |_, window, cx| {
            shell::observe_layout(window, cx, move |_, _| counter.set(counter.get() + 1))
        })
        .unwrap();
    app.update(|cx| {
        host.register(cx, "tour.other", &[], |_, _, _, cx| {
            cx.new(|_| gpui::Empty).into()
        })
    });
    assert_eq!(calls.get(), 0);
}

#[gpui::test]
fn restore_keeps_final_origins_and_notifies_at_most_once(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let path = std::env::temp_dir().join(format!("yard-inspect-rules-{}.json", std::process::id()));
    std::fs::write(
        &path,
        r#"{"version":1,"operations":[{"op":"hide","node":"a"},{"op":"add","node":"restored","component":"tour.card","extension":"tour","parent":"root","slot":"children"}]}"#,
    )
    .unwrap();
    let calls = Rc::new(std::cell::RefCell::new(Vec::new()));
    let recorded = calls.clone();
    app.update(|cx| {
        yard_ui::init(cx);
        shell::set_layout_file(cx, path.clone());
        let host = shell::Extension::new(cx, "tour").unwrap();
        host.register(cx, "tour.names", &["children"], |_, slots, _, cx| {
            cx.new(|_| Container(slots)).into()
        });
        host.provide::<Names>(cx, "tour.names", |_, cx| cx.new(|_| Names));
        host.register(cx, "tour.card", &[], |_, _, _, cx| {
            cx.new(|_| gpui::Empty).into()
        });
        host.register(cx, "tour.panel", &[], move |_, _, window, cx| {
            let recorded = recorded.clone();
            cx.new(|cx| ObservedPanel {
                _subscription: shell::observe_layout(window, cx, move |window, cx| {
                    recorded.borrow_mut().push(shell::inspect(window, cx))
                }),
            })
            .into()
        });
        host.place_root(cx, "root", "tour.names");
        host.place(cx, "a", "tour.card", "root", "children");
        host.place(cx, "panel", "tour.panel", "root", "children");
        host.place(cx, "row", "yard.row", "root", "children");
        host.item_slot::<Names>(cx, "row", "children");
        host.place(cx, "name", "tour.card", "row", "children");
    });
    let window = open(&mut app);
    std::fs::remove_file(path).unwrap();
    let tree = window
        .update(&mut app, |_, window, cx| shell::inspect(window, cx))
        .unwrap();
    let check_tree = |nodes: &[shell::NodeInfo]| {
        assert!(nodes.iter().find(|node| node.id == "a").unwrap().hidden);
        assert!(nodes.iter().any(|node| node.id == "name@ada"));
        assert_eq!(
            nodes
                .iter()
                .find(|node| node.id == "restored")
                .unwrap()
                .origin,
            shell::Origin::UserLayer
        );
        assert_eq!(
            nodes.iter().find(|node| node.id == "a").unwrap().origin,
            shell::Origin::Default
        );
        assert_eq!(
            nodes
                .iter()
                .find(|node| node.id == "name@ada")
                .unwrap()
                .origin,
            shell::Origin::Copy("ada".into())
        );
    };
    check_tree(&tree);
    let calls = calls.borrow();
    assert!(
        calls.len() <= 1,
        "expected at most one observer call on open, got {}",
        calls.len()
    );
    if let Some(observed) = calls.first() {
        check_tree(observed);
    }
}

struct Card {
    node: String,
    slots: shell::Slots,
}
impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        use gpui::InteractiveElement;
        gpui::div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full()
            .children(self.slots.views("body"))
    }
}

fn draw(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            let _ = window.draw(cx);
        })
        .unwrap();
}

#[gpui::test]
fn split_observers_see_only_the_completed_transaction_and_no_rollback(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        for rollback in [false, true] {
            let mut app = cx.new_app();
            app.update(|cx| {
                yard_ui::init(cx);
                let host = shell::Extension::new(cx, "tour").unwrap();
                host.register(cx, "tour.card", &["body"], |node, slots, _, cx| {
                    cx.new(|_| Card {
                        node: node.to_string(),
                        slots,
                    })
                    .into()
                });
                if rollback {
                    host.place_root(cx, "root", "yard.tabs");
                    host.place(cx, "branch", "tour.card", "root", "children");
                    host.place(cx, "other", "tour.card", "root", "children");
                    host.place(cx, "inner", "yard.column", "branch", "body");
                    host.place(cx, "pad", "tour.card", "inner", "children");
                    host.place(cx, "leaf", "tour.card", "inner", "children");
                } else {
                    host.place_root(cx, "root", "yard.row");
                    host.place(cx, "tabs", "yard.tabs", "root", "children");
                    host.place(cx, "b", "tour.card", "tabs", "children");
                    host.place(cx, "target", "tour.card", "root", "children");
                }
            });
            let window = open(&mut app);
            app.simulate_window_resize(window.into(), gpui::size(gpui::px(1200.), gpui::px(700.)));
            window
                .update(&mut app, |_, window, _| window.refresh())
                .unwrap();
            draw(window, &mut app);
            let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
            let calls = Rc::new(std::cell::RefCell::new(Vec::new()));
            let recorded = calls.clone();
            let _subscription = visual.update(|window, cx| {
                shell::observe_layout(window, cx, move |window, cx| {
                    recorded.borrow_mut().push(shell::inspect(window, cx))
                })
            });
            let start = visual
                .debug_bounds(if rollback { "TAB-branch" } else { "TAB-b" })
                .unwrap()
                .center();
            let target = visual
                .debug_bounds(if rollback { "CARD-leaf" } else { "CARD-target" })
                .unwrap();
            let to = if rollback {
                gpui::point(target.left() + gpui::px(8.), target.center().y)
            } else {
                gpui::point(target.center().x, target.top() + gpui::px(8.))
            };
            let before_events = trace.lines().len();
            visual.simulate_mouse_move(start, None, Default::default());
            visual.simulate_mouse_down(start, gpui::MouseButton::Left, Default::default());
            visual.simulate_mouse_move(
                gpui::point(start.x + gpui::px(5.), start.y),
                gpui::MouseButton::Left,
                Default::default(),
            );
            draw(window, &mut app);
            visual.simulate_mouse_move(
                gpui::point((start.x + to.x) * 0.5, (start.y + to.y) * 0.5),
                gpui::MouseButton::Left,
                Default::default(),
            );
            visual.simulate_mouse_move(to, gpui::MouseButton::Left, Default::default());
            draw(window, &mut app);
            assert!(calls.borrow().is_empty());
            visual.simulate_mouse_up(to, gpui::MouseButton::Left, Default::default());
            draw(window, &mut app);
            if rollback {
                let events = events_since(trace, before_events);
                let info_events = info_events_since(trace, before_events);
                let refusals: Vec<_> = info_events
                    .iter()
                    .filter(|(fields, _)| fields.contains("cycle"))
                    .collect();
                assert_eq!(
                    refusals.len(),
                    1,
                    "expected one cycle refusal: {refusals:?}"
                );
                assert_eq!(
                    refusals[0].1.last().map(String::as_str),
                    Some("split-on-drop"),
                    "cycle refusal must be inside split-on-drop: {:?}",
                    refusals[0]
                );
                for forbidden in [
                    "node added",
                    "node moved",
                    "recorded",
                    "split created",
                    "tabs created",
                    "view dropped",
                    "split on drop undone",
                ] {
                    assert!(
                        !events.iter().any(|(fields, _)| fields.contains(forbidden)),
                        "unexpected {forbidden:?} in refused split: {events:?}"
                    );
                }
                assert!(calls.borrow().is_empty());
                assert_eq!(
                    visual.update(|window, cx| shell::user_layer_len(window, cx)),
                    0
                );
            } else {
                assert_eq!(calls.borrow().len(), 1);
                let calls = calls.borrow();
                let b = calls[0].iter().find(|node| node.id == "b").unwrap();
                let tabs = calls[0].iter().find(|node| node.id == "tabs-1").unwrap();
                assert_eq!(b.depth, tabs.depth + 1);
                assert_eq!(tabs.origin, shell::Origin::UserLayer);
                assert_eq!(
                    visual.update(|window, cx| shell::user_layer_len(window, cx)),
                    4
                );
            }
        }
    });
}

#[gpui::test]
fn focus_alone_does_not_notify(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let _host = host(&mut app);
    let window = open(&mut app);
    let calls = Rc::new(Cell::new(0));
    let counter = calls.clone();
    let _subscription = window
        .update(&mut app, |_, window, cx| {
            shell::observe_layout(window, cx, move |_, _| counter.set(counter.get() + 1))
        })
        .unwrap();
    for id in ["a", "b", "a"] {
        window
            .update(&mut app, |_, window, cx| {
                shell::focus_handle(window, cx, id)
                    .unwrap()
                    .focus(window, cx);
                assert_eq!(shell::focused_node(window, cx).unwrap().as_str(), id);
            })
            .unwrap();
        assert_eq!(calls.get(), 0);
    }
}

#[gpui::test]
fn reset_removes_user_origins_and_preserves_named_origins(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let host = host(&mut app);
    app.update(|cx| {
        host.named_layout(cx, "tour.extra", |layout| {
            layout.add("extra", "tour.card", "root", "children")
        })
    });
    let window = open(&mut app);
    window
        .update(&mut app, |_, window, cx| {
            host.show_layout(window, cx, "tour.extra");
            host.add(window, cx, "user", "tour.card", "root", "children");
            assert_eq!(
                shell::inspect(window, cx)
                    .iter()
                    .find(|node| node.id == "user")
                    .unwrap()
                    .origin,
                shell::Origin::UserLayer
            );
            host.set_hidden(window, cx, "a", true);
            host.reset_layout(window, cx);
            let nodes = shell::inspect(window, cx);
            assert_eq!(
                nodes
                    .iter()
                    .map(|node| node.id.as_str())
                    .collect::<Vec<_>>(),
                ["root", "a", "b", "extra"]
            );
            assert!(!nodes.iter().find(|node| node.id == "a").unwrap().hidden);
            assert_eq!(
                nodes.iter().find(|node| node.id == "a").unwrap().origin,
                shell::Origin::Default
            );
            assert_eq!(
                nodes.iter().find(|node| node.id == "extra").unwrap().origin,
                shell::Origin::NamedLayout("tour.extra".into())
            );
        })
        .unwrap();
}

struct ChangingNames(Vec<SharedString>);
impl shell::Items for ChangingNames {
    fn items(&self) -> Vec<SharedString> {
        self.0.clone()
    }
}

#[gpui::test]
fn one_notify_changes_two_sibling_item_groups_and_notifies_once(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let model = app.update(|cx| {
            yard_ui::init(cx);
            let host = shell::Extension::new(cx, "tour").unwrap();
            let model = cx.new(|_| ChangingNames(vec!["ada".into()]));
            host.register(cx, "tour.names", &["children"], |_, slots, _, cx| {
                cx.new(|_| Container(slots)).into()
            });
            let provided = model.clone();
            host.provide::<ChangingNames>(cx, "tour.names", move |_, _| provided.clone());
            host.register(cx, "tour.card", &[], |_, _, _, cx| {
                cx.new(|_| gpui::Empty).into()
            });
            host.place_root(cx, "root", "tour.names");
            for (row, name) in [("one", "first"), ("two", "second")] {
                host.place(cx, row, "yard.row", "root", "children");
                host.item_slot::<ChangingNames>(cx, row, "children");
                host.place(cx, name, "tour.card", row, "children");
            }
            model
        });
        let window = open(&mut app);
        let calls = Rc::new(Cell::new(0));
        let count = calls.clone();
        let _subscription = window
            .update(&mut app, |_, window, cx| {
                shell::observe_layout(window, cx, move |window, cx| {
                    count.set(count.get() + 1);
                    let nodes = shell::inspect(window, cx);
                    for id in ["first@bea", "second@bea"] {
                        assert!(nodes.iter().any(|node| node.id == id));
                    }
                })
            })
            .unwrap();
        let gmark = trace.groups().len();
        let emark = trace.lines().len();
        app.update(|cx| {
            model.update(cx, |model, cx| {
                model.0.push("bea".into());
                cx.notify();
            })
        });
        assert_eq!(calls.get(), 1);
        let recorded_groups = groups_since(trace, gmark);
        let groups = recorded_groups
            .iter()
            .filter(|(name, _)| name == "items-changed")
            .collect::<Vec<_>>();
        assert_eq!(groups.len(), 2);
        for (_, ancestors) in groups {
            assert!(
                !ancestors.iter().any(|name| name == "items-changed"),
                "{ancestors:?}"
            );
        }
        let recorded_events = events_since(trace, emark);
        let lines = recorded_events
            .iter()
            .filter(|(fields, _)| fields.contains("layout observers"))
            .collect::<Vec<_>>();
        assert_eq!(lines.len(), 1);
        assert!(!lines[0].1.iter().any(|name| name == "items-changed"));
    });
}

#[gpui::test]
fn startup_components_have_the_same_restore_ancestry_as_production(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let path =
            std::env::temp_dir().join(format!("yard-inspect-ancestry-{}.json", std::process::id()));
        std::fs::write(
            &path,
            r#"{"version":1,"operations":[{"op":"hide","node":"a"}]}"#,
        )
        .unwrap();
        let production = cx.new_app();
        let slot = production.update(|cx| {
            yard_ui::init(cx);
            yard_shell::set_layout_file(cx, path.clone());
            let host = yard_shell::Extension::new(cx, "tour").unwrap();
            host.register(cx, "tour.card", &[], |_, _, _, cx| {
                cx.new(|_| gpui::Empty).into()
            });
            host.place_root(cx, "root", "yard.row");
            host.place(cx, "a", "tour.card", "root", "children");
            host.place(cx, "b", "tour.card", "root", "children");
            let task = cx.open_window(Default::default(), yard_shell::new_shell);
            let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let out = slot.clone();
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(task.await);
            })
            .detach();
            slot
        });
        production.run_until_parked();
        let _ = slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap();
        let expected = groups_since(trace, 0)
            .into_iter()
            .filter(|(name, _)| name == "component-create")
            .collect::<Vec<_>>();
        assert!(!expected.is_empty());
        assert!(
            expected
                .iter()
                .all(|(_, ancestors)| !ancestors.iter().any(|name| name == "layout-restore"))
        );
        let gmark = trace.groups().len();
        let mut app = cx.new_app();
        host(&mut app);
        app.update(|cx| shell::set_layout_file(cx, path.clone()));
        let window = open(&mut app);
        let nodes = window
            .update(&mut app, |_, window, cx| shell::inspect(window, cx))
            .unwrap();
        assert!(nodes.iter().find(|node| node.id == "a").unwrap().hidden);
        let actual = groups_since(trace, gmark)
            .into_iter()
            .filter(|(name, _)| name == "component-create")
            .collect::<Vec<_>>();
        assert_eq!(actual, expected);
        std::fs::remove_file(path).unwrap();
    });
}

struct ObservedPanel {
    _subscription: gpui::Subscription,
}
impl gpui::Render for ObservedPanel {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        use gpui::InteractiveElement;
        gpui::div()
            .size_full()
            .debug_selector(|| "OBSERVED-PANEL".to_owned())
    }
}

#[gpui::test]
fn closing_a_window_or_removing_a_panel_releases_its_view_and_subscription(
    cx: &mut TestAppContext,
) {
    for close_window in [false, true] {
        let mut app = cx.new_app();
        let host = host(&mut app);
        let weak = Rc::new(std::cell::RefCell::new(None));
        let panel = weak.clone();
        let calls = Rc::new(Cell::new(0));
        let count = calls.clone();
        app.update(|cx| {
            host.register(cx, "tour.panel", &[], move |_, _, window, cx| {
                let count = count.clone();
                let entity = cx.new(|cx| ObservedPanel {
                    _subscription: shell::observe_layout(window, cx, move |_, _| {
                        count.set(count.get() + 1)
                    }),
                });
                *panel.borrow_mut() = Some(entity.downgrade());
                entity.into()
            });
            host.place(cx, "panel", "tour.panel", "root", "children");
        });
        let window = open(&mut app);
        assert!(weak.borrow().as_ref().unwrap().upgrade().is_some());
        window
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "a", true)
            })
            .unwrap();
        assert_eq!(calls.get(), 1);
        if close_window {
            window
                .update(&mut app, |_, window, _| window.remove_window())
                .unwrap();
        } else {
            window
                .update(&mut app, |_, window, cx| host.remove(window, cx, "panel"))
                .unwrap();
        }
        assert!(
            weak.borrow().as_ref().unwrap().upgrade().is_none(),
            "the global view map must release the panel"
        );
        let before = calls.get();
        if !close_window {
            window
                .update(&mut app, |_, window, cx| {
                    host.set_hidden(window, cx, "a", false)
                })
                .unwrap();
        }
        assert_eq!(calls.get(), before);
    }
}

#[gpui::test]
fn shared_and_dynamically_added_panels_live_until_the_last_window_closes_in_either_order(
    cx: &mut TestAppContext,
) {
    for (close_first, dynamic) in [(0, false), (1, false), (0, true), (1, true)] {
        let mut app = cx.new_app();
        let host = host(&mut app);
        let weak = Rc::new(std::cell::RefCell::new(None));
        let panel = weak.clone();
        let calls = Rc::new(Cell::new(0));
        let counter = calls.clone();
        app.update(|cx| {
            host.register(cx, "tour.panel", &[], move |_, _, window, cx| {
                let count = counter.clone();
                let entity = cx.new(|cx| ObservedPanel {
                    _subscription: shell::observe_layout(window, cx, move |_, _| {
                        count.set(count.get() + 1)
                    }),
                });
                *panel.borrow_mut() = Some(entity.downgrade());
                entity.into()
            });
            if !dynamic {
                host.place(cx, "panel", "tour.panel", "root", "children");
            }
        });
        let windows = [open(&mut app), open(&mut app)];
        if dynamic {
            windows[0]
                .update(&mut app, |_, window, cx| {
                    host.add(window, cx, "panel", "tour.panel", "root", "children");
                })
                .unwrap();
            calls.set(0);
        }
        for window in windows {
            app.simulate_window_resize(window.into(), gpui::size(gpui::px(900.), gpui::px(600.)));
            draw(window, &mut app);
        }
        windows[close_first]
            .update(&mut app, |_, window, _| window.remove_window())
            .unwrap();
        assert_eq!(
            weak.borrow().as_ref().unwrap().upgrade().is_some(),
            close_first != usize::from(!dynamic)
        );
        let survivor = windows[1 - close_first];
        survivor
            .update(&mut app, |_, window, _| window.refresh())
            .unwrap();
        draw(survivor, &mut app);
        let mut visual = gpui::VisualTestContext::from_window(survivor.into(), &app);
        assert_eq!(
            visual.debug_bounds("OBSERVED-PANEL").is_some(),
            !dynamic || close_first == 1,
            "the surviving window renders only its own panel"
        );
        survivor
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "a", true)
            })
            .unwrap();
        assert_eq!(calls.get(), usize::from(!dynamic || close_first == 1));
        survivor
            .update(&mut app, |_, window, _| window.remove_window())
            .unwrap();
        assert!(weak.borrow().as_ref().unwrap().upgrade().is_none());
        assert_eq!(calls.get(), usize::from(!dynamic || close_first == 1));
    }
}
