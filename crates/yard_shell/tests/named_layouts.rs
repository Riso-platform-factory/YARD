#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{AppContext, InteractiveElement, IntoElement, Styled, TestAppContext, px};
use serde_json::json;
use std::{
    cell::RefCell,
    collections::BTreeMap,
    fs,
    path::PathBuf,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_layout::{Operation, decode};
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
            "yard-shell-named-layouts-{}-{}-{nanos:x}",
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

fn is_diag_target(target: &str) -> bool {
    target.starts_with("yard_shell") || target.starts_with("yard_migrate")
}

fn diag_records(trace: &Trace) -> Vec<(log::Level, String, String)> {
    trace
        .records()
        .into_iter()
        .filter(|record| is_diag_target(&record.target))
        .map(|record| (record.level, record.target, record.message))
        .collect()
}

fn errors(trace: &Trace) -> Vec<String> {
    diag_records(trace)
        .into_iter()
        .filter(|(level, _, _)| *level == log::Level::Error)
        .map(|(_, _, message)| message)
        .collect()
}

fn warnings(trace: &Trace) -> Vec<(String, String)> {
    diag_records(trace)
        .into_iter()
        .filter(|(level, _, _)| *level == log::Level::Warn)
        .map(|(_, target, message)| (target, message))
        .collect()
}

fn group_label(group: &TraceGroup) -> String {
    trace_text::group_label(group, trace_text::GroupFormat::NAME)
}

fn collect_lines(trace: &Trace) -> Vec<String> {
    trace_text::collect_lines(
        trace,
        &trace_text::LineOptions {
            targets: &["yard_shell", "yard_layout"],
            min_level: tracing::Level::DEBUG,
            group: trace_text::GroupFormat::NAME,
            fields: trace_text::FieldFormat::KEEP,
            message_quotes: trace_text::Quotes::Keep,
            records: None,
        },
    )
}

fn collect_stacks(trace: &Trace) -> Vec<Vec<String>> {
    let groups = trace.groups();
    let by_id: BTreeMap<u64, &TraceGroup> = groups.iter().map(|group| (group.id, group)).collect();
    groups
        .iter()
        .filter(|group| group.target.starts_with("yard_shell"))
        .map(|group| {
            let mut stack = vec![group_label(group)];
            let mut parent = group.parent;
            while let Some(id) = parent {
                let Some(ancestor) = by_id.get(&id) else {
                    break;
                };
                stack.push(group_label(ancestor));
                parent = ancestor.parent;
            }
            stack.reverse();
            stack
        })
        .collect()
}

fn captured(cx: &mut TestAppContext, test: impl FnOnce(&mut TestAppContext, &Trace)) {
    yard_log_capture::capture_logs(|trace| test(cx, trace));
}

// A card fills the zone its container gives it and is found as `CARD-<node>`;
// its `count` is view state a test can set and read back.
struct Card {
    node: String,
    count: u32,
}

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full()
    }
}

// The view each node got, so a card's identity and state can be checked for
// being kept or dropped.
type Views = Rc<RefCell<BTreeMap<String, gpui::WeakEntity<Card>>>>;

fn extension(app: &mut TestAppContext) -> (shell::Extension, Views) {
    let views = Views::default();
    let host = app.update(|cx| {
        yard_ui::init(cx);
        let host = shell::Extension::new(cx, "tour").unwrap();
        let created = views.clone();
        host.register(cx, "tour.card", &[], move |node, _, _, cx| {
            let card = cx.new(|_| Card {
                node: node.to_string(),
                count: 0,
            });
            created
                .borrow_mut()
                .insert(node.to_string(), card.downgrade());
            card.into()
        });
        host
    });
    (host, views)
}

// Draw without forcing a refresh: operations must schedule it themselves.
fn draw(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            let _ = window.draw(cx);
        })
        .unwrap();
}

fn open_and_draw(app: &mut TestAppContext) -> gpui::WindowHandle<shell::Shell> {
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
    draw(window, app);
    window
}

fn click(visual: &mut gpui::VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"));
    visual.simulate_click(bounds.center(), gpui::Modifiers::default());
}

fn focused(visual: &mut gpui::VisualTestContext) -> Option<String> {
    visual.update(|window, cx| shell::focused_node(window, cx).map(|node| node.to_string()))
}

fn view(views: &Views, node: &str) -> gpui::Entity<Card> {
    views.borrow()[node]
        .upgrade()
        .unwrap_or_else(|| panic!("{node} has a view"))
}

fn view_id(views: &Views, node: &str) -> gpui::EntityId {
    view(views, node).entity_id()
}

fn show_layout(
    window: gpui::WindowHandle<shell::Shell>,
    app: &mut TestAppContext,
    host: &shell::Extension,
    name: &str,
) {
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| host.show_layout(window, cx, name))
        .unwrap();
}

fn reset_layout(
    window: gpui::WindowHandle<shell::Shell>,
    app: &mut TestAppContext,
    host: &shell::Extension,
) {
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| host.reset_layout(window, cx))
        .unwrap();
}

fn shown(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext) -> String {
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            shell::shown_layout(cx, window).to_string()
        })
        .unwrap()
}

fn settle(app: &TestAppContext) {
    app.run_until_parked();
    app.executor().advance_clock(Duration::from_millis(150));
    app.run_until_parked();
}

fn saved_ops(layout_path: &std::path::Path) -> Vec<Operation> {
    decode(&fs::read_to_string(layout_path).unwrap()).unwrap()
}

fn is_hide(operation: &Operation, node: &str) -> bool {
    matches!(operation, Operation::SetHidden { node: id, hidden: true } if id.as_str() == node)
}

// `debug_bounds` takes a `&'static str`: a selector made at runtime is leaked.
fn selector(name: String) -> &'static str {
    Box::leak(name.into_boxed_str())
}

// The named cards are drawn in this order along their row or column.
fn assert_order(visual: &mut gpui::VisualTestContext, order: &[&str]) {
    let mut previous: Option<gpui::Pixels> = None;
    for node in order {
        let bounds = visual
            .debug_bounds(selector(format!("CARD-{node}")))
            .unwrap_or_else(|| panic!("CARD-{node} is not drawn"));
        if let Some(x) = previous {
            assert!(x < bounds.origin.x, "CARD-{node} is out of order");
        }
        previous = Some(bounds.origin.x);
    }
}

// True when `line` holds `node` as a `node` field, quoted or not.
fn node_field(line: &str, node: &str) -> bool {
    line.contains(&format!("node=\"{node}\""))
        || line.contains(&format!("node={node} "))
        || line.ends_with(&format!("node={node}"))
}

// A window starts on `yard.default`; a named layout's operations apply over
// the default when the window switches to it, and switching back shows the
// default with its own user layer.
#[gpui::test]
fn a_window_starts_with_yard_default_and_switching_back_gives_the_default_with_its_layer(
    cx: &mut TestAppContext,
) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let layout_path = temp.path().join("data").join("layout.json");
        let layouts = temp.path().join("data").join("layouts");
        let mut app = cx.new_app();
        let files = layouts.clone();
        app.update(|cx| {
            shell::set_layout_file(cx, layout_path.clone());
            shell::set_named_layout_files(cx, move |name| files.join(format!("{name}.json")));
        });
        let (host, _views) = extension(&mut app);
        app.update(|cx| {
            host.place_root(cx, "root", "yard.row");
            for node in ["a", "b", "c"] {
                host.place(cx, node, "tour.card", "root", "children");
            }
            host.named_layout(cx, "tour.swap", |layout| {
                layout.move_node("c", "root", "children", 0);
            });
        });
        let window = open_and_draw(&mut app);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
        assert_eq!(shown(window, &mut app), "yard.default");
        assert_order(&mut visual, &["a", "b", "c"]);

        // One operation in the default's user layer: `b` hidden.
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "b", true);
            })
            .unwrap();
        draw(window, &mut app);
        assert!(visual.debug_bounds("CARD-b").is_none());
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            1
        );

        // The swap is the default plus `move c first`; the default's layer is
        // not the swap's, so `b` shows again.
        show_layout(window, &mut app, &host, "tour.swap");
        draw(window, &mut app);
        assert_eq!(shown(window, &mut app), "tour.swap");
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            0
        );
        assert_order(&mut visual, &["c", "a", "b"]);

        // Back on `yard.default`: the order is the default's and `b` is hidden
        // again by the default's own user layer.
        show_layout(window, &mut app, &host, "yard.default");
        draw(window, &mut app);
        assert_eq!(shown(window, &mut app), "yard.default");
        assert!(visual.debug_bounds("CARD-b").is_none());
        assert_order(&mut visual, &["a", "c"]);
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            1
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// A node shown before and after a switch keeps its view and its state; a node
// that leaves has its view dropped; a node that comes has its view created.
// The focus stays on its node while it is shown and goes to the window when
// the node leaves.
#[gpui::test]
fn a_switch_keeps_views_of_shared_nodes_drops_leavers_and_creates_comers(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let (host, views) = extension(&mut app);
        app.update(|cx| {
            host.place_root(cx, "root", "yard.row");
            for node in ["a", "b", "c"] {
                host.place(cx, node, "tour.card", "root", "children");
            }
            host.named_layout(cx, "tour.diet", |layout| {
                layout.remove("a");
                layout.add("d", "tour.card", "root", "children");
            });
        });
        let window = open_and_draw(&mut app);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
        let a_id = view_id(&views, "a");
        let b_id = view_id(&views, "b");
        app.update(|cx| view(&views, "b").update(cx, |card, _| card.count = 7));
        click(&mut visual, "CARD-b");
        draw(window, &mut app);
        assert_eq!(focused(&mut visual).as_deref(), Some("b"));

        show_layout(window, &mut app, &host, "tour.diet");
        draw(window, &mut app);
        // `a` left: its view is dropped. `b` and `c` stayed: same entities,
        // same state. `d` came: a fresh view.
        assert!(
            views.borrow()["a"].upgrade().is_none(),
            "a's view outlived it"
        );
        assert_eq!(view_id(&views, "b"), b_id, "b's view was recreated");
        assert_eq!(app.update(|cx| view(&views, "b").read(cx).count), 7);
        assert!(views.borrow()["c"].upgrade().is_some());
        assert!(views.borrow()["d"].upgrade().is_some());
        assert_eq!(app.update(|cx| view(&views, "d").read(cx).count), 0);
        assert!(visual.debug_bounds("CARD-a").is_none());
        assert_order(&mut visual, &["b", "c", "d"]);
        assert_eq!(
            focused(&mut visual).as_deref(),
            Some("b"),
            "b is still shown, so it keeps the focus"
        );

        // Focus a node the next switch removes: the focus goes to the window.
        click(&mut visual, "CARD-d");
        draw(window, &mut app);
        assert_eq!(focused(&mut visual).as_deref(), Some("d"));
        show_layout(window, &mut app, &host, "yard.default");
        draw(window, &mut app);
        assert!(
            focused(&mut visual).is_none(),
            "d left, so the window took the focus"
        );
        assert!(
            views.borrow()["d"].upgrade().is_none(),
            "d's view outlived it"
        );
        // `a` comes back with a new view and fresh state.
        assert_ne!(
            view_id(&views, "a"),
            a_id,
            "a's view was kept over its absence"
        );
        assert_eq!(app.update(|cx| view(&views, "a").read(cx).count), 0);
        assert_order(&mut visual, &["a", "b", "c"]);
        assert_eq!(shown(window, &mut app), "yard.default");
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// An operation made while a named layout is shown is recorded in that
// layout's user layer and saved to its file only. Switching away and back
// restores it, a reset drops only the shown layout's layer, and a restart
// opens on `yard.default`.
#[gpui::test]
fn an_operation_while_a_named_layout_is_shown_is_saved_to_its_file_only_and_a_reset_drops_only_it(
    cx: &mut TestAppContext,
) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let layout_path = temp.path().join("data").join("layout.json");
        let layouts = temp.path().join("data").join("layouts");
        let swap_path = layouts.join("tour.swap.json");
        let place = |app: &mut TestAppContext, host: &shell::Extension| {
            app.update(|cx| {
                host.place_root(cx, "root", "yard.row");
                for node in ["a", "b", "c"] {
                    host.place(cx, node, "tour.card", "root", "children");
                }
                host.named_layout(cx, "tour.swap", |layout| {
                    layout.move_node("c", "root", "children", 0);
                });
            });
        };
        let mut app = cx.new_app();
        let files = layouts.clone();
        app.update(|cx| {
            shell::set_layout_file(cx, layout_path.clone());
            shell::set_named_layout_files(cx, move |name| files.join(format!("{name}.json")));
        });
        let (host, _views) = extension(&mut app);
        place(&mut app, &host);
        let window = open_and_draw(&mut app);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);

        // `b` hidden is the default layout's user layer, saved to layout.json.
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "b", true);
            })
            .unwrap();
        settle(&app);
        let ops = saved_ops(&layout_path);
        assert_eq!(ops.len(), 1, "{ops:?}");
        assert!(is_hide(&ops[0], "b"), "{ops:?}");

        show_layout(window, &mut app, &host, "tour.swap");
        draw(window, &mut app);
        // `c` hidden is the swap's user layer, saved to its file only.
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "c", true);
            })
            .unwrap();
        settle(&app);
        let ops = saved_ops(&swap_path);
        assert_eq!(ops.len(), 1, "{ops:?}");
        assert!(is_hide(&ops[0], "c"), "{ops:?}");
        let ops = saved_ops(&layout_path);
        assert_eq!(
            ops.len(),
            1,
            "the default's file got the swap's operation: {ops:?}"
        );
        assert!(is_hide(&ops[0], "b"), "{ops:?}");

        // Away and back: the file is read again and `c` is hidden in the swap.
        show_layout(window, &mut app, &host, "yard.default");
        draw(window, &mut app);
        assert!(visual.debug_bounds("CARD-c").is_some());
        show_layout(window, &mut app, &host, "tour.swap");
        draw(window, &mut app);
        assert!(
            visual.debug_bounds("CARD-c").is_none(),
            "the swap's saved hide is applied again"
        );
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            1
        );
        assert_order(&mut visual, &["a", "b"]);

        // A reset drops the shown layout's layer only: `c` is back before `a`,
        // and the default's file still holds its own hide.
        reset_layout(window, &mut app, &host);
        draw(window, &mut app);
        settle(&app);
        assert_eq!(shown(window, &mut app), "tour.swap");
        assert_order(&mut visual, &["c", "a", "b"]);
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            0
        );
        let ops = saved_ops(&layout_path);
        assert_eq!(
            ops.len(),
            1,
            "the default's file was rewritten by the swap's reset: {ops:?}"
        );
        assert!(is_hide(&ops[0], "b"), "{ops:?}");

        // The drop reaches the file: away and back, `c` is shown in the swap.
        show_layout(window, &mut app, &host, "yard.default");
        draw(window, &mut app);
        show_layout(window, &mut app, &host, "tour.swap");
        draw(window, &mut app);
        assert!(
            visual.debug_bounds("CARD-c").is_some(),
            "the reset's layer came back from the file"
        );

        // A restart opens on `yard.default`, restored from layout.json.
        {
            let mut app = cx.new_app();
            let files = layouts.clone();
            app.update(|cx| {
                shell::set_layout_file(cx, layout_path.clone());
                shell::set_named_layout_files(cx, move |name| files.join(format!("{name}.json")));
            });
            let (host, _views) = extension(&mut app);
            place(&mut app, &host);
            let window = open_and_draw(&mut app);
            let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
            assert_eq!(shown(window, &mut app), "yard.default");
            assert!(visual.debug_bounds("CARD-b").is_none());
            assert!(visual.debug_bounds("CARD-c").is_some());
            assert_eq!(
                gpui::AnyWindowHandle::from(window)
                    .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                    .unwrap(),
                1
            );
        }
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// A named layout's operation that the rules refuse is skipped with an INFO,
// and the rest of its operations apply.
#[gpui::test]
fn a_named_layouts_refused_operations_are_skipped_with_an_info_and_the_rest_applies(
    cx: &mut TestAppContext,
) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let (host, _views) = extension(&mut app);
        app.update(|cx| {
            host.place_root(cx, "root", "yard.row");
            for node in ["a", "b", "c"] {
                host.place(cx, node, "tour.card", "root", "children");
            }
            host.named_layout(cx, "tour.mixed", |layout| {
                // `a` is in the default tree: a second add is refused.
                layout.add("a", "tour.card", "root", "children");
                // `ghost` is nowhere: the remove is refused.
                layout.remove("ghost");
                layout.set_hidden("b", true);
                layout.set_props("a", json!({"note": "kept"}));
                layout.add_with_props("d", "tour.card", "root", "children", json!({"note": "new"}));
            });
        });
        let window = open_and_draw(&mut app);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
        let before = collect_lines(trace).len();
        show_layout(window, &mut app, &host, "tour.mixed");
        draw(window, &mut app);
        let lines = collect_lines(trace)[before..].to_vec();
        for node in ["a", "ghost"] {
            assert!(
                lines.iter().any(|line| {
                    line.contains(": INFO") && line.contains("skipped") && node_field(line, node)
                }),
                "missing the skipped INFO for {node} in {lines:#?}"
            );
        }
        // The rest applied: `b` is hidden and `d` is added at the end.
        assert!(visual.debug_bounds("CARD-b").is_none());
        assert_order(&mut visual, &["a", "c", "d"]);
        assert_eq!(shown(window, &mut app), "tour.mixed");
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            0
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// The registration refusals each log an ERROR, an unknown name keeps the
// shown layout with an INFO, and showing the layout already shown changes
// nothing beyond a `debug` `already shown`.
#[gpui::test]
fn registration_refusals_unknown_names_and_reshowing_the_shown_layout(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let mut app = cx.new_app();
        let files = temp.path().join("data").join("layouts");
        app.update(|cx| {
            shell::set_layout_file(cx, temp.path().join("data").join("layout.json"));
            shell::set_named_layout_files(cx, move |name| files.join(format!("{name}.json")));
        });
        let (host, _views) = extension(&mut app);
        app.update(|cx| {
            host.place_root(cx, "root", "yard.row");
            for node in ["a", "b", "c"] {
                host.place(cx, node, "tour.card", "root", "children");
            }
            host.named_layout(cx, "tour.dup", |layout| {
                layout.set_hidden("b", true);
            });
            // Each refusal logs one ERROR: an invalid name, a name outside the
            // extension's namespace, `yard.default`, and a second registration.
            for name in ["bad name", "other.swap", "yard.default", "tour.dup"] {
                let before = errors(trace).len();
                host.named_layout(cx, name, |_| {});
                assert!(
                    errors(trace).len() > before,
                    "the registration of {name:?} logged no ERROR"
                );
            }
        });
        assert_eq!(errors(trace).len(), 4, "{:?}", errors(trace));
        let window = open_and_draw(&mut app);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);

        // A refused registration registered nothing: `other.swap` is unknown.
        let before = collect_lines(trace).len();
        show_layout(window, &mut app, &host, "other.swap");
        let lines = collect_lines(trace)[before..].to_vec();
        assert!(
            lines.iter().any(|line| {
                line.starts_with("layout-switch")
                    && line.contains(": INFO")
                    && line.contains("no named layout")
                    && line.contains("other.swap")
            }),
            "missing the unknown-name INFO in {lines:#?}"
        );
        assert_eq!(shown(window, &mut app), "yard.default");

        // The window already shows `yard.default`: showing it again logs
        // `already shown` and changes nothing — no restore and no switch.
        let before = collect_lines(trace).len();
        let stacks_before = collect_stacks(trace).len();
        show_layout(window, &mut app, &host, "yard.default");
        draw(window, &mut app);
        let lines = collect_lines(trace)[before..].to_vec();
        assert!(
            lines.iter().any(|line| {
                line.starts_with("layout-switch")
                    && line.contains(": DEBUG")
                    && line.contains("already shown")
            }),
            "missing `already shown` in {lines:#?}"
        );
        assert!(
            !lines.iter().any(|line| line.contains("switched"))
                && !collect_stacks(trace)[stacks_before..]
                    .iter()
                    .flatten()
                    .any(|label| label.starts_with("layout-restore")),
            "reshowing the shown layout did work: {lines:#?}"
        );
        assert_eq!(shown(window, &mut app), "yard.default");
        assert_order(&mut visual, &["a", "b", "c"]);

        // Switch to `tour.dup`, which hides `b`; showing it again is
        // `already shown`, and an unknown name keeps it.
        show_layout(window, &mut app, &host, "tour.dup");
        draw(window, &mut app);
        assert!(visual.debug_bounds("CARD-b").is_none());
        assert_eq!(shown(window, &mut app), "tour.dup");
        let before = collect_lines(trace).len();
        show_layout(window, &mut app, &host, "tour.dup");
        let lines = collect_lines(trace)[before..].to_vec();
        assert!(
            lines.iter().any(|line| {
                line.starts_with("layout-switch") && line.contains("already shown")
            }),
            "missing `already shown` in {lines:#?}"
        );
        let before = collect_lines(trace).len();
        show_layout(window, &mut app, &host, "tour.ghost");
        let lines = collect_lines(trace)[before..].to_vec();
        assert!(
            lines.iter().any(|line| {
                line.starts_with("layout-switch")
                    && line.contains(": INFO")
                    && line.contains("no named layout")
                    && line.contains("tour.ghost")
            }),
            "missing the unknown-name INFO in {lines:#?}"
        );
        draw(window, &mut app);
        assert_eq!(shown(window, &mut app), "tour.dup");
        assert!(visual.debug_bounds("CARD-b").is_none());
        assert_eq!(errors(trace).len(), 4, "{:?}", errors(trace));
    });
}

// A switch ends zoom, as a reset ends it.
#[gpui::test]
fn a_switch_ends_zoom(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let (host, _views) = extension(&mut app);
        app.update(|cx| {
            host.place_root(cx, "root", "yard.row");
            for node in ["a", "b", "c"] {
                host.place(cx, node, "tour.card", "root", "children");
            }
            host.named_layout(cx, "tour.swap", |layout| {
                layout.move_node("c", "root", "children", 0);
            });
        });
        let window = open_and_draw(&mut app);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.set_zoomed(window, cx, "b");
            })
            .unwrap();
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::zoomed(window, cx))
                .unwrap()
                .as_deref(),
            Some("b")
        );
        draw(window, &mut app);
        assert!(visual.debug_bounds("CARD-b").is_some());
        assert!(visual.debug_bounds("CARD-a").is_none());

        show_layout(window, &mut app, &host, "tour.swap");
        assert!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::zoomed(window, cx))
                .unwrap()
                .is_none(),
            "the switch kept the zoom"
        );
        draw(window, &mut app);
        assert_order(&mut visual, &["c", "a", "b"]);
        assert_eq!(shown(window, &mut app), "tour.swap");
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// Without `set_named_layout_files` the named layouts' user layers live in
// memory only, warned once: the layer survives a switch away and back.
#[gpui::test]
fn without_named_layout_files_the_layers_live_in_memory_only_with_a_warn_once(
    cx: &mut TestAppContext,
) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let (host, _views) = extension(&mut app);
        app.update(|cx| {
            host.place_root(cx, "root", "yard.row");
            for node in ["a", "b", "c"] {
                host.place(cx, node, "tour.card", "root", "children");
            }
            host.named_layout(cx, "tour.swap", |layout| {
                layout.move_node("c", "root", "children", 0);
            });
        });
        let window = open_and_draw(&mut app);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
        show_layout(window, &mut app, &host, "tour.swap");
        draw(window, &mut app);
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "c", true);
            })
            .unwrap();
        draw(window, &mut app);
        assert!(visual.debug_bounds("CARD-c").is_none());
        show_layout(window, &mut app, &host, "yard.default");
        draw(window, &mut app);
        assert!(visual.debug_bounds("CARD-c").is_some());
        show_layout(window, &mut app, &host, "tour.swap");
        draw(window, &mut app);
        assert!(
            visual.debug_bounds("CARD-c").is_none(),
            "the in-memory layer kept the hide across the switches"
        );
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            1
        );
        assert_eq!(warnings(trace).len(), 1, "{:?}", warnings(trace));
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// A named layout's file that cannot be read warns once, as at restore, stays
// untouched, and the layout's own operations still apply.
#[gpui::test]
fn a_broken_named_layout_file_warns_and_applies_no_user_layer(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let layout_path = temp.path().join("data").join("layout.json");
        let layouts = temp.path().join("data").join("layouts");
        let swap_path = layouts.join("tour.swap.json");
        fs::create_dir_all(&layouts).unwrap();
        fs::write(&swap_path, "not json").unwrap();
        let mut app = cx.new_app();
        let files = layouts.clone();
        app.update(|cx| {
            shell::set_layout_file(cx, layout_path.clone());
            shell::set_named_layout_files(cx, move |name| files.join(format!("{name}.json")));
        });
        let (host, _views) = extension(&mut app);
        app.update(|cx| {
            host.place_root(cx, "root", "yard.row");
            for node in ["a", "b", "c"] {
                host.place(cx, node, "tour.card", "root", "children");
            }
            host.named_layout(cx, "tour.swap", |layout| {
                layout.move_node("c", "root", "children", 0);
            });
        });
        let window = open_and_draw(&mut app);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
        let warns_before = warnings(trace).len();
        show_layout(window, &mut app, &host, "tour.swap");
        draw(window, &mut app);
        // The broken file warns once via yard_migrate, is moved aside, and the swap still applies.
        let warns = warnings(trace);
        let new_warns = &warns[warns_before..];
        assert_eq!(
            new_warns.len(),
            1,
            "expected exactly one WARN from yard_migrate and zero from yard_shell: {new_warns:?}"
        );
        assert!(
            new_warns[0].0.starts_with("yard_migrate"),
            "expected WARN from yard_migrate, got: {new_warns:?}"
        );
        assert!(
            !new_warns
                .iter()
                .any(|(target, _)| target.starts_with("yard_shell")),
            "unexpected duplicate WARN from yard_shell: {new_warns:?}"
        );
        assert!(!swap_path.exists());
        assert_eq!(
            fs::read_to_string(layouts.join("tour.swap.json.corrupt.bak")).unwrap(),
            "not json"
        );
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            0
        );
        assert_order(&mut visual, &["c", "a", "b"]);

        // The next operation rewrites the file.
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "c", true);
            })
            .unwrap();
        settle(&app);
        let ops = saved_ops(&swap_path);
        assert_eq!(ops.len(), 1, "{ops:?}");
        assert!(is_hide(&ops[0], "c"), "{ops:?}");
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}
