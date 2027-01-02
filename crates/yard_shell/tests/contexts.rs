use gpui::{AppContext, IntoElement, ParentElement, Styled, TestAppContext, px};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    fmt::Write as _,
    fs,
    path::PathBuf,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_layout::NodeId;
use yard_log_capture::{Trace, TraceGroup};
use yard_shell as shell;

yard_log_capture::install_before_main!();

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-shell-contexts-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn errors(trace: &Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| {
            record.target.starts_with("yard_shell") && record.level == log::Level::Error
        })
        .map(|record| record.message)
        .collect()
}

fn format_group(group: &TraceGroup) -> String {
    let mut text = group.name.clone();
    for (key, value) in &group.fields {
        let rendered = match key.as_str() {
            "path" | "file" => value
                .trim_matches('"')
                .rsplit(['/', '\\'])
                .next()
                .unwrap()
                .to_owned(),
            _ => value.trim_matches('"').to_owned(),
        };
        write!(text, " {key}={rendered}").unwrap();
    }
    text
}

fn lines(trace: &Trace) -> Vec<String> {
    let groups: BTreeMap<u64, String> = trace
        .groups()
        .into_iter()
        .map(|group| (group.id, format_group(&group)))
        .collect();
    trace
        .lines()
        .into_iter()
        .filter(|line| {
            (line.target.starts_with("yard_shell") || line.target.starts_with("yard_layout"))
                && line.level != tracing::Level::TRACE
        })
        .map(|line| {
            let group = line
                .group
                .and_then(|id| groups.get(&id))
                .map(String::as_str)
                .unwrap_or("none");
            let mut text = format!("{group}: {}", line.level);
            if !line.message.is_empty() {
                write!(text, " message={}", line.message).unwrap();
            }
            for (key, value) in &line.fields {
                let rendered = match key.as_str() {
                    "path" | "file" => value
                        .trim_matches('"')
                        .rsplit(['/', '\\'])
                        .next()
                        .unwrap()
                        .to_owned(),
                    _ => value.trim_matches('"').to_owned(),
                };
                write!(text, " {key}={rendered}").unwrap();
            }
            text
        })
        .collect()
}

// The model a `tour.counter` node gives to the nodes under it: a number.
struct Count(u32);

fn counter_value(node: &NodeId) -> u32 {
    match node.as_str() {
        "counter" => 10,
        "inner" => 11,
        "counter2" => 20,
        _ => 0,
    }
}

type Shown = Rc<RefCell<Vec<(String, Option<u32>)>>>;

// A view that asks for a Count on every draw and records what it receives.
struct Asking {
    node: String,
    shown: Shown,
}

impl gpui::Render for Asking {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl IntoElement {
        let value = shell::context::<Count>(window, cx, &self.node).map(|model| model.read(cx).0);
        let node = self.node.clone();
        let shown = self.shown.clone();
        gpui::div().size_full().child(
            gpui::canvas(
                move |_, _, _| shown.borrow_mut().push((node, value)),
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
    }
}

// A view that draws its `body` slot.
struct Container {
    node: String,
    slots: shell::Slots,
    shown: Shown,
}

impl gpui::Render for Container {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        let shown = self.shown.clone();
        gpui::div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                gpui::canvas(
                    move |_, _, _| shown.borrow_mut().push((node, None)),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .children(
                self.slots
                    .views("body")
                    .into_iter()
                    .map(|view| gpui::div().flex_1().min_h_0().child(view)),
            )
    }
}

fn draw(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext, shown: &Shown) {
    shown.borrow_mut().clear();
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}

fn open_and_draw(app: &mut TestAppContext, shown: &Shown) -> gpui::WindowHandle<shell::Shell> {
    let window = {
        let __yard_open =
            app.update(|cx| cx.open_window(gpui::WindowOptions::default(), shell::new_shell));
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
    };
    app.simulate_window_resize(window.into(), gpui::size(px(900.), px(600.)));
    window.update(app, |_, window, _| window.refresh()).unwrap();
    draw(window, app, shown);
    window
}

fn names(shown: &Shown) -> Vec<String> {
    shown
        .borrow()
        .iter()
        .map(|(node, _)| node.clone())
        .collect()
}

// The model value a node's view last recorded, or none if it recorded none.
fn seen(shown: &Shown, node: &str) -> Option<u32> {
    shown
        .borrow()
        .iter()
        .rev()
        .find(|(name, _)| name == node)
        .and_then(|(_, value)| *value)
}

// Every node of the default tree, in draw order.
fn expected_tree() -> Vec<String> {
    [
        "counter", "left", "right", "inner", "deep", "twin", "pair", "needy", "carrier",
        "counter2", "deep2", "other", "outside",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

// Asserts an INFO event holding `message` inside the group `group`.
fn assert_info_in(lines: &[String], group: &str, message: &str) {
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with(&format!("{group}: INFO")) && line.contains(message)),
        "missing INFO {message:?} in {group} in {lines:#?}"
    );
}

// The default tree: `counter` gives a Count(10) to `left`, `right`, `inner`,
// and `needy` under `pair`; `inner` gives a Count(11) to `deep` and `twin`;
// `counter2` gives a Count(20) to `deep2` inside `carrier`; `other` is a plain
// container and `outside` asks for a Count that nothing gives.
fn setup(app: &mut TestAppContext) -> (shell::Extension, shell::Extension, Shown) {
    let shown = Shown::default();
    let (host, guest) = app.update(|cx| {
        yard_ui::init(cx);
        let host = shell::Extension::new(cx, "tour").unwrap();
        let guest = shell::Extension::new(cx, "guest").unwrap();
        let counter_shown = shown.clone();
        host.register(cx, "tour.counter", &["body"], move |node, slots, _, cx| {
            cx.new(|_| Container {
                node: node.to_string(),
                slots,
                shown: counter_shown.clone(),
            })
            .into()
        });
        host.provide::<Count>(cx, "tour.counter", |node, cx| {
            cx.new(|_| Count(counter_value(node)))
        });
        let card_shown = shown.clone();
        host.register(cx, "tour.card", &["body"], move |node, slots, _, cx| {
            cx.new(|_| Container {
                node: node.to_string(),
                slots,
                shown: card_shown.clone(),
            })
            .into()
        });
        let count_shown = shown.clone();
        host.register(cx, "tour.count_card", &[], move |node, _, _, cx| {
            cx.new(|_| Asking {
                node: node.to_string(),
                shown: count_shown.clone(),
            })
            .into()
        });
        host.require_context::<Count>(cx, "tour.count_card");
        let leaf_shown = shown.clone();
        host.register(cx, "tour.leaf", &[], move |node, _, _, cx| {
            cx.new(|_| Asking {
                node: node.to_string(),
                shown: leaf_shown.clone(),
            })
            .into()
        });
        guest.register(cx, "guest.card", &[], |_, _, _, cx| {
            cx.new(|_| gpui::Empty).into()
        });
        host.place_root(cx, "root", "yard.row");
        host.place(cx, "counter", "tour.counter", "root", "children");
        host.place(cx, "left", "tour.count_card", "counter", "body");
        host.place(cx, "right", "tour.count_card", "counter", "body");
        host.place(cx, "inner", "tour.counter", "counter", "body");
        host.place(cx, "deep", "tour.count_card", "inner", "body");
        host.place(cx, "twin", "tour.count_card", "inner", "body");
        host.place(cx, "pair", "tour.card", "counter", "body");
        host.place(cx, "needy", "tour.count_card", "pair", "body");
        host.place(cx, "carrier", "tour.card", "root", "children");
        host.place(cx, "counter2", "tour.counter", "carrier", "body");
        host.place(cx, "deep2", "tour.count_card", "counter2", "body");
        host.place(cx, "other", "tour.card", "root", "children");
        host.place(cx, "outside", "tour.leaf", "root", "children");
        (host, guest)
    });
    (host, guest, shown)
}

#[gpui::test]
fn two_nodes_under_one_giving_node_share_its_model_and_a_change_shows_in_both(
    cx: &mut TestAppContext,
) {
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let (_host, _guest, shown) = setup(&mut app);
        let window = open_and_draw(&mut app, &shown);
        let (left, right) = window
            .update(&mut app, |_, window, cx| {
                (
                    shell::context::<Count>(window, cx, "left").unwrap(),
                    shell::context::<Count>(window, cx, "right").unwrap(),
                )
            })
            .unwrap();
        // One model for both: counter's, the giving node above them.
        assert_eq!(left.entity_id(), right.entity_id());
        assert_eq!(app.update(|cx| left.read(cx).0), 10);
        assert_eq!(seen(&shown, "left"), Some(10));
        assert_eq!(seen(&shown, "right"), Some(10));
        // A change to it shows in both.
        app.update(|cx| left.update(cx, |count, _| count.0 = 2));
        draw(window, &mut app, &shown);
        assert_eq!(seen(&shown, "left"), Some(2));
        assert_eq!(seen(&shown, "right"), Some(2));
        // `needy` under `pair` receives the same model.
        let needy = window
            .update(&mut app, |_, window, cx| {
                shell::context::<Count>(window, cx, "needy").unwrap()
            })
            .unwrap();
        assert_eq!(needy.entity_id(), left.entity_id());
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

#[gpui::test]
fn a_node_under_two_giving_nodes_receives_the_nearest_ones_model(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let (_host, _guest, shown) = setup(&mut app);
        let window = open_and_draw(&mut app, &shown);
        let (deep, twin, left, deep2) = window
            .update(&mut app, |_, window, cx| {
                (
                    shell::context::<Count>(window, cx, "deep").unwrap(),
                    shell::context::<Count>(window, cx, "twin").unwrap(),
                    shell::context::<Count>(window, cx, "left").unwrap(),
                    shell::context::<Count>(window, cx, "deep2").unwrap(),
                )
            })
            .unwrap();
        // deep and twin share inner's model, not counter's above them all and not
        // counter2's in another subtree.
        assert_eq!(deep.entity_id(), twin.entity_id());
        assert_ne!(deep.entity_id(), left.entity_id());
        assert_ne!(deep.entity_id(), deep2.entity_id());
        assert_eq!(app.update(|cx| deep.read(cx).0), 11);
        assert_eq!(app.update(|cx| left.read(cx).0), 10);
        assert_eq!(app.update(|cx| deep2.read(cx).0), 20);
        assert_eq!(seen(&shown, "deep"), Some(11));
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

#[gpui::test]
fn a_node_with_no_giving_node_above_receives_the_windows_model_or_none(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let (host, _guest, shown) = setup(&mut app);
        let window = open_and_draw(&mut app, &shown);
        // Nothing gives a Count above outside, and the window gives none.
        assert!(
            window
                .update(&mut app, |_, window, cx| {
                    shell::context::<Count>(window, cx, "outside")
                })
                .unwrap()
                .is_none()
        );
        // A type nothing gives is none anywhere.
        assert!(
            window
                .update(&mut app, |_, window, cx| {
                    shell::context::<String>(window, cx, "left")
                })
                .unwrap()
                .is_none()
        );
        // The window is given a model.
        let window_model = app.update(|cx| {
            let model = cx.new(|_| Count(77));
            host.provide_window::<Count>(cx, model.clone());
            model
        });
        assert_eq!(
            window
                .update(&mut app, |_, window, cx| {
                    shell::context::<Count>(window, cx, "outside")
                        .unwrap()
                        .entity_id()
                })
                .unwrap(),
            window_model.entity_id()
        );
        // The nearest giving node still wins over the window's model.
        let left = window
            .update(&mut app, |_, window, cx| {
                shell::context::<Count>(window, cx, "left").unwrap()
            })
            .unwrap();
        assert_ne!(left.entity_id(), window_model.entity_id());
        assert_eq!(app.update(|cx| left.read(cx).0), 10);
        // The asking view draws the window's model too.
        draw(window, &mut app, &shown);
        assert_eq!(seen(&shown, "outside"), Some(77));
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

#[gpui::test]
fn after_a_move_under_another_giving_node_context_returns_that_nodes_model(
    cx: &mut TestAppContext,
) {
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let (host, _guest, shown) = setup(&mut app);
        let window = open_and_draw(&mut app, &shown);
        let counter_model = window
            .update(&mut app, |_, window, cx| {
                shell::context::<Count>(window, cx, "left").unwrap()
            })
            .unwrap();
        assert_eq!(app.update(|cx| counter_model.read(cx).0), 10);
        window
            .update(&mut app, |_, window, cx| {
                host.move_node(window, cx, "left", "counter2", "body", 0)
            })
            .unwrap();
        draw(window, &mut app, &shown);
        // `context` returns counter2's model now, the one deep2 receives.
        let (left, deep2) = window
            .update(&mut app, |_, window, cx| {
                (
                    shell::context::<Count>(window, cx, "left").unwrap(),
                    shell::context::<Count>(window, cx, "deep2").unwrap(),
                )
            })
            .unwrap();
        assert_eq!(left.entity_id(), deep2.entity_id());
        assert_ne!(left.entity_id(), counter_model.entity_id());
        assert_eq!(app.update(|cx| left.read(cx).0), 20);
        // And the view drew the model of its new place.
        assert_eq!(seen(&shown, "left"), Some(20));
        assert_eq!(
            window
                .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            1
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

#[gpui::test]
fn placing_adding_and_moving_a_requiring_node_without_a_model_above_are_refused(
    cx: &mut TestAppContext,
) {
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let (host, _guest, shown) = setup(&mut app);
        // A place at startup is refused: stray is never in the tree.
        app.update(|cx| host.place(cx, "stray", "tour.count_card", "root", "children"));
        let window = open_and_draw(&mut app, &shown);
        assert_eq!(names(&shown), expected_tree());
        let any_window = gpui::AnyWindowHandle::from(window);
        any_window
            .update(&mut app, |_, window, cx| {
                host.add(window, cx, "added", "tour.count_card", "root", "children");
                host.move_node(window, cx, "left", "root", "children", 0);
                // `pair` carries `needy`: moving it out from under the model is
                // refused too.
                host.move_node(window, cx, "pair", "root", "children", 0);
            })
            .unwrap();
        draw(window, &mut app, &shown);
        // The tree is unchanged and nothing was recorded in the user layer.
        assert_eq!(names(&shown), expected_tree());
        assert_eq!(
            window
                .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            0
        );
        // left and needy still receive counter's model.
        for node in ["left", "needy"] {
            assert_eq!(
                window
                    .update(&mut app, |_, window, cx| {
                        shell::context::<Count>(window, cx, node)
                            .unwrap()
                            .read(cx)
                            .0
                    })
                    .unwrap(),
                10
            );
        }
        let lines = lines(trace);
        for (group, message) in [
            (
                "node-place component=tour.count_card node=stray parent=root slot=children",
                "stray requires a Count model, and none is above root",
            ),
            (
                "layout-op extension=tour node=added op=add",
                "added requires a Count model, and none is above root",
            ),
            (
                "layout-op extension=tour node=left op=move",
                "left requires a Count model, and none is above root",
            ),
            (
                "layout-op extension=tour node=pair op=move",
                "needy requires a Count model, and none is above root",
            ),
        ] {
            assert_info_in(&lines, group, message);
        }
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

#[gpui::test]
fn moving_a_giving_nodes_parent_carrying_its_requiring_children_is_allowed(
    cx: &mut TestAppContext,
) {
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let (host, _guest, shown) = setup(&mut app);
        let window = open_and_draw(&mut app, &shown);
        let before = window
            .update(&mut app, |_, window, cx| {
                shell::context::<Count>(window, cx, "deep2").unwrap()
            })
            .unwrap();
        // `carrier` moves under `other`, a place with no model, and carries
        // counter2 and its requiring deep2 along: allowed.
        window
            .update(&mut app, |_, window, cx| {
                host.move_node(window, cx, "carrier", "other", "body", 0)
            })
            .unwrap();
        draw(window, &mut app, &shown);
        let after = window
            .update(&mut app, |_, window, cx| {
                shell::context::<Count>(window, cx, "deep2").unwrap()
            })
            .unwrap();
        assert_eq!(before.entity_id(), after.entity_id());
        assert_eq!(
            names(&shown),
            [
                "counter", "left", "right", "inner", "deep", "twin", "pair", "needy", "other",
                "carrier", "counter2", "deep2", "outside",
            ]
        );
        assert_eq!(
            window
                .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            1
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

#[gpui::test]
fn a_requiring_node_where_the_window_gives_the_model_is_allowed(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let (host, _guest, shown) = setup(&mut app);
        let window_model = app.update(|cx| {
            let model = cx.new(|_| Count(77));
            host.provide_window::<Count>(cx, model.clone());
            // No node above `root` gives a Count, but the window does.
            host.place(cx, "windowed", "tour.count_card", "root", "children");
            model
        });
        let window = open_and_draw(&mut app, &shown);
        assert!(names(&shown).contains(&"windowed".to_string()));
        assert_eq!(
            window
                .update(&mut app, |_, window, cx| {
                    shell::context::<Count>(window, cx, "windowed")
                        .unwrap()
                        .entity_id()
                })
                .unwrap(),
            window_model.entity_id()
        );
        assert_eq!(seen(&shown, "windowed"), Some(77));
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

#[gpui::test]
fn a_saved_move_refused_by_the_rule_is_skipped_at_restore(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let layout_path = temp.path().join("layout.json");
    fs::write(
        &layout_path,
        r#"{"version": 1, "operations": [
            {"op": "move", "node": "left", "parent": "root", "slot": "children", "index": 0},
            {"op": "hide", "node": "right"}
        ]}"#,
    )
    .unwrap();
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        app.update(|cx| shell::set_layout_file(cx, layout_path.clone()));
        let (_host, _guest, shown) = setup(&mut app);
        let window = open_and_draw(&mut app, &shown);
        // The refused move is skipped: left stays under counter. The hide of
        // right still applies.
        window
            .update(&mut app, |_, window, cx| {
                assert_eq!(shell::user_layer_len(window, cx), 1);
                assert!(shell::is_hidden(window, cx, "right"));
                assert_eq!(
                    shell::context::<Count>(window, cx, "left")
                        .unwrap()
                        .read(cx)
                        .0,
                    10
                );
            })
            .unwrap();
        assert_eq!(
            names(&shown),
            [
                "counter", "left", "inner", "deep", "twin", "pair", "needy", "carrier", "counter2",
                "deep2", "other", "outside",
            ]
        );
        let lines = lines(trace);
        assert!(
            lines.iter().any(|line| {
                line.starts_with("layout-restore file=layout.json: INFO")
                    && line.contains("skipped")
                    && line.contains("node=left")
                    && line.contains("requires a Count model, and none is above root")
            }),
            "missing the skipped move in {lines:#?}"
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

#[gpui::test]
fn a_nodes_model_is_dropped_when_its_node_is_removed(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let (host, _guest, shown) = setup(&mut app);
        let window = open_and_draw(&mut app, &shown);
        let weak = window
            .update(&mut app, |_, window, cx| {
                shell::context::<Count>(window, cx, "left")
                    .unwrap()
                    .downgrade()
            })
            .unwrap();
        assert!(weak.upgrade().is_some());
        window
            .update(&mut app, |_, window, cx| host.remove(window, cx, "counter"))
            .unwrap();
        draw(window, &mut app, &shown);
        assert!(
            weak.upgrade().is_none(),
            "counter's model outlived its node"
        );
        // A surviving node's model lives on.
        let deep2 = window
            .update(&mut app, |_, window, cx| {
                shell::context::<Count>(window, cx, "deep2").unwrap()
            })
            .unwrap();
        assert_eq!(app.update(|cx| deep2.read(cx).0), 20);
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

#[gpui::test]
fn provide_and_require_context_before_and_after_register_both_work(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let (host, _guest, shown) = setup(&mut app);
        app.update(|cx| {
            // Declared before the component is registered.
            host.provide::<Count>(cx, "tour.early_giver", |_, cx| cx.new(|_| Count(3)));
            host.require_context::<Count>(cx, "tour.early_card");
            let early_shown = shown.clone();
            host.register(
                cx,
                "tour.early_giver",
                &["body"],
                move |node, slots, _, cx| {
                    cx.new(|_| Container {
                        node: node.to_string(),
                        slots,
                        shown: early_shown.clone(),
                    })
                    .into()
                },
            );
            let early_card_shown = shown.clone();
            host.register(cx, "tour.early_card", &[], move |node, _, _, cx| {
                cx.new(|_| Asking {
                    node: node.to_string(),
                    shown: early_card_shown.clone(),
                })
                .into()
            });
            // Declared after the component is registered.
            let late_shown = shown.clone();
            host.register(
                cx,
                "tour.late_giver",
                &["body"],
                move |node, slots, _, cx| {
                    cx.new(|_| Container {
                        node: node.to_string(),
                        slots,
                        shown: late_shown.clone(),
                    })
                    .into()
                },
            );
            host.provide::<Count>(cx, "tour.late_giver", |_, cx| cx.new(|_| Count(4)));
            let late_card_shown = shown.clone();
            host.register(cx, "tour.late_card", &[], move |node, _, _, cx| {
                cx.new(|_| Asking {
                    node: node.to_string(),
                    shown: late_card_shown.clone(),
                })
                .into()
            });
            host.require_context::<Count>(cx, "tour.late_card");
            host.place(cx, "early", "tour.early_giver", "root", "children");
            host.place(cx, "early_card", "tour.early_card", "early", "body");
            host.place(cx, "late", "tour.late_giver", "root", "children");
            host.place(cx, "late_card", "tour.late_card", "late", "body");
        });
        let window = open_and_draw(&mut app, &shown);
        window
            .update(&mut app, |_, window, cx| {
                assert_eq!(
                    shell::context::<Count>(window, cx, "early_card")
                        .unwrap()
                        .read(cx)
                        .0,
                    3
                );
                assert_eq!(
                    shell::context::<Count>(window, cx, "late_card")
                        .unwrap()
                        .read(cx)
                        .0,
                    4
                );
            })
            .unwrap();
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

#[gpui::test]
fn the_declaration_refusals_each_log_an_error(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let (host, _guest, shown) = setup(&mut app);
        let window = open_and_draw(&mut app, &shown);
        // A component may both give and require the same type: tour.counter now
        // requires a Count too, and tour.count_card gives one. Neither is a
        // refusal.
        app.update(|cx| {
            host.require_context::<Count>(cx, "tour.counter");
            host.provide::<Count>(cx, "tour.count_card", |_, cx| cx.new(|_| Count(0)));
        });
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
        app.update(|cx| {
            host.provide::<Count>(cx, "bad component", |_, cx| cx.new(|_| Count(0)));
            host.provide::<Count>(cx, "guest.card", |_, cx| cx.new(|_| Count(0)));
            // tour.counter already gives a Count, and tour.count_card already
            // requires one: the same declaration again is refused.
            host.provide::<Count>(cx, "tour.counter", |_, cx| cx.new(|_| Count(0)));
            host.require_context::<Count>(cx, "bad component");
            host.require_context::<Count>(cx, "guest.card");
            host.require_context::<Count>(cx, "tour.count_card");
            // A window model given twice for one type is refused; the first stays.
            let first = cx.new(|_| Count(1));
            host.provide_window::<Count>(cx, first);
            let second = cx.new(|_| Count(2));
            host.provide_window::<Count>(cx, second);
        });
        let errors = errors(trace);
        assert_eq!(errors.len(), 7, "{errors:?}");
        for (component, expected) in [
            ("bad component", 2),
            ("guest.card", 2),
            ("tour.counter", 1),
            ("tour.count_card", 1),
        ] {
            assert_eq!(
                errors
                    .iter()
                    .filter(|message| message.contains(component))
                    .count(),
                expected,
                "expected {expected} ERRORs for {component} in {errors:?}"
            );
        }
        // The first window model stays.
        assert_eq!(
            window
                .update(&mut app, |_, window, cx| {
                    shell::context::<Count>(window, cx, "outside").map(|m| m.read(cx).0)
                })
                .unwrap(),
            Some(1)
        );
        // The declarations that stand still work.
        assert_eq!(
            window
                .update(&mut app, |_, window, cx| {
                    shell::context::<Count>(window, cx, "left").map(|m| m.read(cx).0)
                })
                .unwrap(),
            Some(10)
        );
    });
}
