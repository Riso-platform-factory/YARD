//! Contract tests for `Extension::on_tab_close` (layout tab close guards).

use futures::channel::oneshot;
use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Context, InteractiveElement, IntoElement,
    MouseButton, Pixels, PromptLevel, Render, SharedString, Styled, TestAppContext,
    VisualTestContext, Window, WindowHandle, WindowOptions, div, px, size,
};
#[path = "support/trace_text.rs"]
mod trace_text;

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fs,
    path::PathBuf,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_layout::NodeId;
use yard_log_capture::Trace;
use yard_shell::{
    CloseDecision, CloseOutcome, Extension, ItemTabs, Items, NodeInfo, Prompt, Shell,
    bind_default_keys, focused_node, inspect, new_shell, selected_tab, set_layout_file,
    user_layer_len,
};
use yard_test::press_key;

yard_log_capture::install_before_main!();

#[cfg(target_os = "macos")]
const CLOSE_KEY: &str = "cmd-w";
#[cfg(not(target_os = "macos"))]
const CLOSE_KEY: &str = "ctrl-w";

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-shell-tab-close-guard-{}-{}-{nanos:x}",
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

fn collect_lines(trace: &Trace) -> Vec<String> {
    trace_text::collect_lines(
        trace,
        &trace_text::LineOptions {
            targets: &["yard_shell"],
            min_level: tracing::Level::DEBUG,
            group: trace_text::GroupFormat::NAME_STRIP_ALL,
            fields: trace_text::FieldFormat::STRIP_ALL,
            message_quotes: trace_text::Quotes::StripAll,
            records: None,
        },
    )
}

fn captured(cx: &mut TestAppContext, test: impl FnOnce(&mut TestAppContext, &Trace)) {
    yard_log_capture::capture_logs(|trace| test(cx, trace));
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

fn id(value: &str) -> NodeId {
    NodeId::parse(value).unwrap()
}

struct Card {
    node: String,
    counter: u64,
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        div()
            .id(SharedString::from(format!("card-{node}")))
            .debug_selector(move || format!("CARD-{node}"))
            .size_full()
    }
}

type Views = Rc<RefCell<BTreeMap<(u64, String), gpui::WeakEntity<Card>>>>;

fn draw(window: WindowHandle<Shell>, app: &mut TestAppContext) {
    app.run_until_parked();
    AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    app.run_until_parked();
}

fn open_window(app: &mut TestAppContext) -> WindowHandle<Shell> {
    let open = app.update(|cx| cx.open_window(WindowOptions::default(), new_shell));
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    app.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(open.await);
        })
        .detach();
    });
    app.run_until_parked();
    let window = slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap();
    app.simulate_window_resize(window.into(), size(px(900.), px(600.)));
    draw(window, app);
    window
}

fn bounds(visual: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing debug bounds for {selector}"))
}

fn tab_selector(node: &str) -> &'static str {
    match node {
        "alpha" => "TAB-alpha",
        "beta" => "TAB-beta",
        "panel" => "TAB-panel",
        "tpl@doc" => "TAB-tpl@doc",
        "plain" => "TAB-plain",
        "guarded" => "TAB-guarded",
        _ => panic!("unknown tab node {node}"),
    }
}

fn close_selector(node: &str) -> &'static str {
    match node {
        "alpha" => "CLOSE-alpha",
        "beta" => "CLOSE-beta",
        "panel" => "CLOSE-panel",
        "tpl@doc" => "CLOSE-tpl@doc",
        "plain" => "CLOSE-plain",
        "guarded" => "CLOSE-guarded",
        _ => panic!("unknown close node {node}"),
    }
}

fn register_cards(cx: &mut App, ext: &Extension, views: &Views) {
    for component in ["tour.card", "tour.guarded", "tour.required"] {
        let views = views.clone();
        ext.register(cx, component, &[], move |node, _, window, cx| {
            let wid = window.window_handle().window_id().as_u64();
            let card = cx.new(|_| Card {
                node: node.to_string(),
                counter: 0,
            });
            views
                .borrow_mut()
                .insert((wid, node.to_string()), card.downgrade());
            card.into()
        });
    }
    ext.require(cx, "tour.required");
}

fn save_prompt() -> Prompt {
    Prompt::new(
        PromptLevel::Warning,
        "Close this tab?",
        &["Save", "Don't Save", "Cancel"],
    )
}

#[derive(Clone, Copy)]
enum CloseBy {
    Button,
    Middle,
    Key,
}

fn trigger_close(window: WindowHandle<Shell>, app: &mut TestAppContext, node: &str, by: CloseBy) {
    AnyWindowHandle::from(window)
        .update(app, |_, window, _| window.activate_window())
        .unwrap();
    // GPUI's test platform resets the pointer to the origin on activation.
    app.run_until_parked();
    let mut visual = VisualTestContext::from_window(window.into(), app);
    let tab_center = bounds(&mut visual, tab_selector(node)).center();
    match by {
        CloseBy::Button => {
            visual.simulate_mouse_move(tab_center, None, Default::default());
            draw(window, app);
            let close_center = bounds(&mut visual, close_selector(node)).center();
            visual.simulate_click(close_center, Default::default());
        }
        CloseBy::Middle => {
            visual.simulate_mouse_down(tab_center, MouseButton::Middle, Default::default());
            visual.simulate_mouse_up(tab_center, MouseButton::Middle, Default::default());
        }
        CloseBy::Key => {
            visual.simulate_click(tab_center, Default::default());
            draw(window, app);
            press_key(&mut visual, CLOSE_KEY);
        }
    }
    draw(window, app);
}

#[derive(Clone, PartialEq, Eq, Debug)]
struct Snapshot {
    tree: Vec<(String, String, bool)>,
    selected: Option<NodeId>,
    focused: Option<NodeId>,
    layer_len: usize,
    view_id: gpui::EntityId,
    counter: u64,
    layout_bytes: Option<Vec<u8>>,
}

fn capture_state(
    window: WindowHandle<Shell>,
    app: &mut TestAppContext,
    views: &Views,
    node: &str,
    layout_path: &std::path::Path,
) -> Snapshot {
    let wid = window.window_id().as_u64();
    let entity = views.borrow()[&(wid, node.to_owned())]
        .upgrade()
        .expect("guarded view still alive");
    let (tree, selected, focused, layer_len, counter) = AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            let tree: Vec<(String, String, bool)> = inspect(window, cx)
                .into_iter()
                .map(|n: NodeInfo| (n.id.to_string(), n.component.to_string(), n.hidden))
                .collect();
            (
                tree,
                selected_tab(window, cx, "tabs"),
                focused_node(window, cx),
                user_layer_len(window, cx),
                entity.read(cx).counter,
            )
        })
        .unwrap();
    Snapshot {
        tree,
        selected,
        focused,
        layer_len,
        view_id: entity.entity_id(),
        counter,
        layout_bytes: fs::read(layout_path).ok(),
    }
}

fn set_counter(
    window: WindowHandle<Shell>,
    app: &mut TestAppContext,
    views: &Views,
    node: &str,
    value: u64,
) {
    let wid = window.window_id().as_u64();
    let entity = views.borrow()[&(wid, node.to_owned())]
        .upgrade()
        .expect("view alive");
    app.update(|cx| entity.update(cx, |card, _| card.counter = value));
}

#[gpui::test]
fn guard_allow_closes_in_the_same_event_for_button_middle_and_key(cx: &mut TestAppContext) {
    for by in [CloseBy::Button, CloseBy::Middle, CloseBy::Key] {
        captured(cx, |cx, trace| {
            let mut app = cx.new_app();
            let views = Views::default();
            let asked = Rc::new(RefCell::new(Vec::<String>::new()));
            let asked_in_guard = asked.clone();
            app.update(|cx| {
                yard_ui::init(cx);
                bind_default_keys(cx);
                let ext = Extension::new(cx, "tour").unwrap();
                register_cards(cx, &ext, &views);
                ext.on_tab_close(
                    cx,
                    "tour.guarded",
                    move |node: &str, _: &mut Window, _: &mut App| {
                        asked_in_guard.borrow_mut().push(node.to_owned());
                        CloseDecision::Allow
                    },
                );
                ext.place_root(cx, "tabs", "yard.tabs");
                ext.place(cx, "alpha", "tour.guarded", "tabs", "children");
                ext.place(cx, "beta", "tour.card", "tabs", "children");
            });
            let window = open_window(&mut app);
            let mark = collect_lines(trace).len();
            trigger_close(window, &mut app, "alpha", by);
            assert_eq!(*asked.borrow(), vec!["alpha"]);
            assert!(
                AnyWindowHandle::from(window)
                    .update(&mut app, |_, window, cx| !inspect(window, cx)
                        .iter()
                        .any(|n| n.id.as_str() == "alpha"))
                    .unwrap(),
                "Allow must close the tab in the same event"
            );
            assert_eq!(
                AnyWindowHandle::from(window)
                    .update(&mut app, |_, window, cx| selected_tab(window, cx, "tabs"))
                    .unwrap(),
                Some(id("beta"))
            );
            let lines = collect_lines(trace)[mark..].to_vec();
            assert!(
                lines
                    .iter()
                    .any(|line| line.contains("DEBUG") && line.contains("allow")),
                "guard Allow should log a DEBUG line: {lines:#?}"
            );
            assert!(errors(trace).is_empty(), "{:?}", errors(trace));
        });
    }
}

#[gpui::test]
fn guard_cancel_leaves_tree_view_selection_focus_and_file_unchanged(cx: &mut TestAppContext) {
    for by in [CloseBy::Button, CloseBy::Middle, CloseBy::Key] {
        captured(cx, |cx, trace| {
            let temp = TempDir::new();
            let layout_path = temp.path().join("layout.json");
            let mut app = cx.new_app();
            let views = Views::default();
            app.update(|cx| {
                yard_ui::init(cx);
                bind_default_keys(cx);
                set_layout_file(cx, layout_path.clone());
                let ext = Extension::new(cx, "tour").unwrap();
                register_cards(cx, &ext, &views);
                ext.on_tab_close(
                    cx,
                    "tour.guarded",
                    |_: &str, _: &mut Window, _: &mut App| CloseDecision::Cancel,
                );
                ext.place_root(cx, "tabs", "yard.tabs");
                ext.place(cx, "alpha", "tour.guarded", "tabs", "children");
                ext.place(cx, "beta", "tour.card", "tabs", "children");
            });
            let window = open_window(&mut app);
            set_counter(window, &mut app, &views, "alpha", 42);
            let mut visual = VisualTestContext::from_window(window.into(), &app);
            let alpha_tab = bounds(&mut visual, "TAB-alpha").center();
            visual.simulate_click(alpha_tab, Default::default());
            draw(window, &mut app);
            let before = capture_state(window, &mut app, &views, "alpha", &layout_path);

            trigger_close(window, &mut app, "alpha", by);
            app.executor().advance_clock(Duration::from_millis(200));
            app.run_until_parked();

            let after = capture_state(window, &mut app, &views, "alpha", &layout_path);
            assert_eq!(after, before, "refused close must leave all state intact");
            assert!(errors(trace).is_empty(), "{:?}", errors(trace));
        });
    }
}

#[gpui::test]
fn guard_prompt_answers_allow_cancel_and_dismiss_across_all_triggers(cx: &mut TestAppContext) {
    for by in [CloseBy::Button, CloseBy::Middle, CloseBy::Key] {
        // Answer "Don't Save" -> Allow.
        captured(cx, |cx, trace| {
            let mut app = cx.new_app();
            let views = Views::default();
            app.update(|cx| {
                yard_ui::init(cx);
                bind_default_keys(cx);
                let ext = Extension::new(cx, "tour").unwrap();
                register_cards(cx, &ext, &views);
                ext.on_tab_close(
                    cx,
                    "tour.guarded",
                    |_: &str, _: &mut Window, _: &mut App| {
                        CloseDecision::prompt(save_prompt(), |answer, _, _| match answer {
                            Some(1) => CloseOutcome::Allow,
                            _ => CloseOutcome::Cancel,
                        })
                    },
                );
                ext.place_root(cx, "tabs", "yard.tabs");
                ext.place(cx, "alpha", "tour.guarded", "tabs", "children");
                ext.place(cx, "beta", "tour.card", "tabs", "children");
            });
            let window = open_window(&mut app);
            trigger_close(window, &mut app, "alpha", by);
            assert!(app.has_pending_prompt());
            assert!(
                AnyWindowHandle::from(window)
                    .update(&mut app, |_, window, cx| inspect(window, cx)
                        .iter()
                        .any(|n| n.id.as_str() == "alpha"))
                    .unwrap()
            );
            app.simulate_prompt_answer("Don't Save");
            draw(window, &mut app);
            assert!(
                AnyWindowHandle::from(window)
                    .update(&mut app, |_, window, cx| !inspect(window, cx)
                        .iter()
                        .any(|n| n.id.as_str() == "alpha"))
                    .unwrap()
            );
            assert!(errors(trace).is_empty(), "{:?}", errors(trace));
        });

        // Answer "Cancel" -> Cancel.
        captured(cx, |cx, trace| {
            let temp = TempDir::new();
            let layout_path = temp.path().join("layout.json");
            let mut app = cx.new_app();
            let views = Views::default();
            app.update(|cx| {
                yard_ui::init(cx);
                bind_default_keys(cx);
                set_layout_file(cx, layout_path.clone());
                let ext = Extension::new(cx, "tour").unwrap();
                register_cards(cx, &ext, &views);
                ext.on_tab_close(
                    cx,
                    "tour.guarded",
                    |_: &str, _: &mut Window, _: &mut App| {
                        CloseDecision::prompt(save_prompt(), |answer, _, _| match answer {
                            Some(1) => CloseOutcome::Allow,
                            _ => CloseOutcome::Cancel,
                        })
                    },
                );
                ext.place_root(cx, "tabs", "yard.tabs");
                ext.place(cx, "alpha", "tour.guarded", "tabs", "children");
                ext.place(cx, "beta", "tour.card", "tabs", "children");
            });
            let window = open_window(&mut app);
            set_counter(window, &mut app, &views, "alpha", 7);
            if matches!(by, CloseBy::Key) {
                AnyWindowHandle::from(window)
                    .update(&mut app, |_, window, cx| {
                        yard_shell::node_focus_handle(window, cx, "tabs")
                            .unwrap()
                            .focus(window, cx);
                    })
                    .unwrap();
                draw(window, &mut app);
            }
            let before = capture_state(window, &mut app, &views, "alpha", &layout_path);
            trigger_close(window, &mut app, "alpha", by);
            assert!(app.has_pending_prompt());
            app.simulate_prompt_answer("Cancel");
            draw(window, &mut app);
            app.executor().advance_clock(Duration::from_millis(200));
            app.run_until_parked();
            assert_eq!(
                capture_state(window, &mut app, &views, "alpha", &layout_path),
                before
            );
            assert!(errors(trace).is_empty(), "{:?}", errors(trace));
        });

        // Dismissed without an answer -> Cancel.
        captured(cx, |cx, trace| {
            let mut app = cx.new_app();
            let views = Views::default();
            app.update(|cx| {
                yard_ui::init(cx);
                bind_default_keys(cx);
                cx.set_prompt_builder(gpui::fallback_prompt_renderer);
                let ext = Extension::new(cx, "tour").unwrap();
                register_cards(cx, &ext, &views);
                ext.on_tab_close(
                    cx,
                    "tour.guarded",
                    |_: &str, _: &mut Window, _: &mut App| {
                        CloseDecision::prompt(save_prompt(), |answer, _, _| match answer {
                            Some(1) => CloseOutcome::Allow,
                            _ => CloseOutcome::Cancel,
                        })
                    },
                );
                ext.place_root(cx, "tabs", "yard.tabs");
                ext.place(cx, "alpha", "tour.guarded", "tabs", "children");
                ext.place(cx, "beta", "tour.card", "tabs", "children");
            });
            let window = open_window(&mut app);
            trigger_close(window, &mut app, "alpha", by);
            assert!(
                window
                    .update(&mut app, |_, window, _| window.has_active_prompt())
                    .unwrap()
            );
            window
                .update(&mut app, |_, window, cx| {
                    drop(window.prompt(PromptLevel::Info, "dismiss", None, &["OK"], cx));
                })
                .unwrap();
            draw(window, &mut app);
            assert!(
                AnyWindowHandle::from(window)
                    .update(&mut app, |_, window, cx| inspect(window, cx)
                        .iter()
                        .any(|n| n.id.as_str() == "alpha"))
                    .unwrap()
            );
            assert!(errors(trace).is_empty(), "{:?}", errors(trace));
        });
    }
}

#[gpui::test]
fn guard_wait_true_closes_and_wait_false_keeps_state(cx: &mut TestAppContext) {
    for (by, outcome) in [
        (CloseBy::Button, true),
        (CloseBy::Middle, true),
        (CloseBy::Key, true),
        (CloseBy::Button, false),
        (CloseBy::Middle, false),
        (CloseBy::Key, false),
    ] {
        captured(cx, |cx, trace| {
            let temp = TempDir::new();
            let layout_path = temp.path().join("layout.json");
            let mut app = cx.new_app();
            let views = Views::default();
            let sender: Rc<RefCell<Option<oneshot::Sender<bool>>>> = Rc::default();
            let sender_in_guard = sender.clone();
            app.update(|cx| {
                yard_ui::init(cx);
                bind_default_keys(cx);
                set_layout_file(cx, layout_path.clone());
                let ext = Extension::new(cx, "tour").unwrap();
                register_cards(cx, &ext, &views);
                ext.on_tab_close(
                    cx,
                    "tour.guarded",
                    move |_: &str, _: &mut Window, cx: &mut App| {
                        let (tx, rx) = oneshot::channel::<bool>();
                        *sender_in_guard.borrow_mut() = Some(tx);
                        CloseDecision::Wait(cx.spawn(async move |_| rx.await.unwrap_or(false)))
                    },
                );
                ext.place_root(cx, "tabs", "yard.tabs");
                ext.place(cx, "alpha", "tour.guarded", "tabs", "children");
                ext.place(cx, "beta", "tour.card", "tabs", "children");
            });
            let window = open_window(&mut app);
            set_counter(window, &mut app, &views, "alpha", 9);
            if matches!(by, CloseBy::Key) {
                AnyWindowHandle::from(window)
                    .update(&mut app, |_, window, cx| {
                        yard_shell::node_focus_handle(window, cx, "tabs")
                            .unwrap()
                            .focus(window, cx);
                    })
                    .unwrap();
                draw(window, &mut app);
            }
            let before = capture_state(window, &mut app, &views, "alpha", &layout_path);

            trigger_close(window, &mut app, "alpha", by);
            assert!(sender.borrow().is_some(), "Wait task must be started");
            assert_eq!(
                capture_state(window, &mut app, &views, "alpha", &layout_path),
                before,
                "tab must stay unchanged while waiting"
            );

            sender.borrow_mut().take().unwrap().send(outcome).unwrap();
            draw(window, &mut app);
            app.executor().advance_clock(Duration::from_millis(200));
            app.run_until_parked();

            let still_there = AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| {
                    inspect(window, cx).iter().any(|n| n.id.as_str() == "alpha")
                })
                .unwrap();
            assert_eq!(still_there, !outcome);
            if !outcome {
                assert_eq!(
                    capture_state(window, &mut app, &views, "alpha", &layout_path),
                    before
                );
            }
            assert!(errors(trace).is_empty(), "{:?}", errors(trace));
        });
    }
}

#[gpui::test]
fn subtree_asks_guards_in_tree_order_and_stops_after_first_refusal(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let views = Views::default();
        let asked = Rc::new(RefCell::new(Vec::<String>::new()));
        let refuse_first = Rc::new(Cell::new(true));
        let asked_in_guard = asked.clone();
        let refuse_in_guard = refuse_first.clone();
        app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            register_cards(cx, &ext, &views);
            ext.on_tab_close(
                cx,
                "tour.guarded",
                move |node: &str, _: &mut Window, _: &mut App| {
                    asked_in_guard.borrow_mut().push(node.to_owned());
                    if node == "first" && refuse_in_guard.get() {
                        CloseDecision::Cancel
                    } else {
                        CloseDecision::Allow
                    }
                },
            );
            ext.place_root(cx, "tabs", "yard.tabs");
            ext.place(cx, "panel", "yard.row", "tabs", "children");
            ext.place(cx, "first", "tour.guarded", "panel", "children");
            ext.place(cx, "second", "tour.guarded", "panel", "children");
            ext.place(cx, "other", "tour.card", "tabs", "children");
        });
        let window = open_window(&mut app);

        trigger_close(window, &mut app, "panel", CloseBy::Middle);
        assert_eq!(
            *asked.borrow(),
            vec!["first"],
            "the second guarded node must not be asked after the first refuses"
        );
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| inspect(window, cx)
                    .iter()
                    .any(|n| n.id.as_str() == "panel"))
                .unwrap()
        );

        asked.borrow_mut().clear();
        refuse_first.set(false);
        trigger_close(window, &mut app, "panel", CloseBy::Middle);
        assert_eq!(
            *asked.borrow(),
            vec!["first", "second"],
            "guarded descendants must be asked in tree order"
        );
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| !inspect(window, cx)
                    .iter()
                    .any(|n| n.id.as_str() == "panel"))
                .unwrap()
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

#[gpui::test]
fn required_node_in_subtree_refuses_before_any_guard_runs(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let views = Views::default();
        let calls = Rc::new(Cell::new(0usize));
        let calls_in_guard = calls.clone();
        app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            register_cards(cx, &ext, &views);
            ext.on_tab_close(
                cx,
                "tour.guarded",
                move |_: &str, _: &mut Window, _: &mut App| {
                    calls_in_guard.set(calls_in_guard.get() + 1);
                    CloseDecision::Allow
                },
            );
            ext.place_root(cx, "tabs", "yard.tabs");
            ext.place(cx, "panel", "yard.row", "tabs", "children");
            ext.place(cx, "guarded", "tour.guarded", "panel", "children");
            ext.place(cx, "pinned", "tour.required", "panel", "children");
            ext.place(cx, "other", "tour.card", "tabs", "children");
        });
        let window = open_window(&mut app);

        trigger_close(window, &mut app, "panel", CloseBy::Middle);
        assert_eq!(
            calls.get(),
            0,
            "no guard may run when subtree has a required node"
        );
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| inspect(window, cx)
                    .iter()
                    .any(|n| n.id.as_str() == "panel"))
                .unwrap()
        );

        trigger_close(window, &mut app, "panel", CloseBy::Key);
        assert_eq!(calls.get(), 0);
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| inspect(window, cx)
                    .iter()
                    .any(|n| n.id.as_str() == "panel"))
                .unwrap()
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

#[gpui::test]
fn second_request_while_waiting_does_nothing_while_another_tab_closes(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let views = Views::default();
        let calls = Rc::new(Cell::new(0usize));
        let sender: Rc<RefCell<Option<oneshot::Sender<bool>>>> = Rc::default();
        let calls_in_guard = calls.clone();
        let sender_in_guard = sender.clone();
        app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            register_cards(cx, &ext, &views);
            ext.on_tab_close(
                cx,
                "tour.guarded",
                move |_: &str, _: &mut Window, cx: &mut App| {
                    calls_in_guard.set(calls_in_guard.get() + 1);
                    let (tx, rx) = oneshot::channel::<bool>();
                    *sender_in_guard.borrow_mut() = Some(tx);
                    CloseDecision::Wait(cx.spawn(async move |_| rx.await.unwrap_or(false)))
                },
            );
            ext.place_root(cx, "tabs", "yard.tabs");
            ext.place(cx, "alpha", "tour.guarded", "tabs", "children");
            ext.place(cx, "beta", "tour.card", "tabs", "children");
            ext.place(cx, "gamma", "tour.card", "tabs", "children");
        });
        let window = open_window(&mut app);

        trigger_close(window, &mut app, "alpha", CloseBy::Middle);
        assert_eq!(calls.get(), 1);
        trigger_close(window, &mut app, "alpha", CloseBy::Button);
        assert_eq!(
            calls.get(),
            1,
            "second request while waiting must not ask again"
        );

        // Another tab can still be closed meanwhile.
        trigger_close(window, &mut app, "beta", CloseBy::Middle);
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| !inspect(window, cx)
                    .iter()
                    .any(|n| n.id.as_str() == "beta"))
                .unwrap()
        );
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| inspect(window, cx)
                    .iter()
                    .any(|n| n.id.as_str() == "alpha"))
                .unwrap()
        );

        sender.borrow_mut().take().unwrap().send(true).unwrap();
        draw(window, &mut app);
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| !inspect(window, cx)
                    .iter()
                    .any(|n| n.id.as_str() == "alpha"))
                .unwrap()
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

#[gpui::test]
fn during_wait_replaced_node_stays_moved_node_closes_and_closed_window_does_not_panic(
    cx: &mut TestAppContext,
) {
    // 1. Removed and added again under the same id -> replacement stays.
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let views = Views::default();
        let sender: Rc<RefCell<Option<oneshot::Sender<bool>>>> = Rc::default();
        let sender_in_guard = sender.clone();
        let ext = app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            register_cards(cx, &ext, &views);
            ext.on_tab_close(
                cx,
                "tour.guarded",
                move |_: &str, _: &mut Window, cx: &mut App| {
                    let (tx, rx) = oneshot::channel::<bool>();
                    *sender_in_guard.borrow_mut() = Some(tx);
                    CloseDecision::Wait(cx.spawn(async move |_| rx.await.unwrap_or(false)))
                },
            );
            ext.place_root(cx, "tabs", "yard.tabs");
            ext.place(cx, "alpha", "tour.guarded", "tabs", "children");
            ext.place(cx, "beta", "tour.card", "tabs", "children");
            ext
        });
        let window = open_window(&mut app);
        let wid = window.window_id().as_u64();
        trigger_close(window, &mut app, "alpha", CloseBy::Middle);

        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                ext.remove(window, cx, "alpha");
                ext.add(window, cx, "alpha", "tour.guarded", "tabs", "children");
            })
            .unwrap();
        draw(window, &mut app);
        let replacement_id = views.borrow()[&(wid, "alpha".into())]
            .upgrade()
            .unwrap()
            .entity_id();

        sender.borrow_mut().take().unwrap().send(true).unwrap();
        draw(window, &mut app);
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| inspect(window, cx)
                    .iter()
                    .any(|n| n.id.as_str() == "alpha"))
                .unwrap(),
            "a node removed and re-added under its id must stay"
        );
        assert_eq!(
            views.borrow()[&(wid, "alpha".into())]
                .upgrade()
                .unwrap()
                .entity_id(),
            replacement_id
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });

    // 2. Moved to another container during wait -> closes where it is.
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let views = Views::default();
        let sender: Rc<RefCell<Option<oneshot::Sender<bool>>>> = Rc::default();
        let sender_in_guard = sender.clone();
        let ext = app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            register_cards(cx, &ext, &views);
            ext.on_tab_close(
                cx,
                "tour.guarded",
                move |_: &str, _: &mut Window, cx: &mut App| {
                    let (tx, rx) = oneshot::channel::<bool>();
                    *sender_in_guard.borrow_mut() = Some(tx);
                    CloseDecision::Wait(cx.spawn(async move |_| rx.await.unwrap_or(false)))
                },
            );
            ext.place_root(cx, "root", "yard.row");
            ext.place(cx, "left", "yard.tabs", "root", "children");
            ext.place(cx, "right", "yard.tabs", "root", "children");
            ext.place(cx, "alpha", "tour.guarded", "left", "children");
            ext.place(cx, "beta", "tour.card", "left", "children");
            ext.place(cx, "gamma", "tour.card", "right", "children");
            ext
        });
        let window = open_window(&mut app);
        trigger_close(window, &mut app, "alpha", CloseBy::Middle);

        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                ext.move_node(window, cx, "alpha", "right", "children", 0)
            })
            .unwrap();
        draw(window, &mut app);
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| inspect(window, cx)
                    .iter()
                    .any(|n| n.id.as_str() == "alpha"))
                .unwrap()
        );

        sender.borrow_mut().take().unwrap().send(true).unwrap();
        draw(window, &mut app);
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| !inspect(window, cx)
                    .iter()
                    .any(|n| n.id.as_str() == "alpha"))
                .unwrap(),
            "a node moved to another container during wait must close where it is"
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });

    // 3. Window closed during wait -> nothing panics when task resolves.
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let views = Views::default();
        let sender: Rc<RefCell<Option<oneshot::Sender<bool>>>> = Rc::default();
        let sender_in_guard = sender.clone();
        app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            register_cards(cx, &ext, &views);
            ext.on_tab_close(
                cx,
                "tour.guarded",
                move |_: &str, _: &mut Window, cx: &mut App| {
                    let (tx, rx) = oneshot::channel::<bool>();
                    *sender_in_guard.borrow_mut() = Some(tx);
                    CloseDecision::Wait(cx.spawn(async move |_| rx.await.unwrap_or(false)))
                },
            );
            ext.place_root(cx, "tabs", "yard.tabs");
            ext.place(cx, "alpha", "tour.guarded", "tabs", "children");
            ext.place(cx, "beta", "tour.card", "tabs", "children");
        });
        let window = open_window(&mut app);
        trigger_close(window, &mut app, "alpha", CloseBy::Middle);
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, _| window.remove_window())
            .unwrap();
        app.run_until_parked();
        sender.borrow_mut().take().unwrap().send(true).unwrap();
        app.run_until_parked();
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

#[gpui::test]
fn two_windows_with_same_layout_do_not_mix_pending_tab_closes(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let views = Views::default();
        let senders: Rc<RefCell<BTreeMap<u64, oneshot::Sender<bool>>>> = Rc::default();
        let senders_in_guard = senders.clone();
        app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            register_cards(cx, &ext, &views);
            ext.on_tab_close(
                cx,
                "tour.guarded",
                move |_: &str, window: &mut Window, cx: &mut App| {
                    let wid = window.window_handle().window_id().as_u64();
                    let (tx, rx) = oneshot::channel::<bool>();
                    senders_in_guard.borrow_mut().insert(wid, tx);
                    CloseDecision::Wait(cx.spawn(async move |_| rx.await.unwrap_or(false)))
                },
            );
            ext.place_root(cx, "tabs", "yard.tabs");
            ext.place(cx, "alpha", "tour.guarded", "tabs", "children");
            ext.place(cx, "beta", "tour.card", "tabs", "children");
        });
        let w1 = open_window(&mut app);
        let w2 = open_window(&mut app);
        let id1 = w1.window_id().as_u64();
        let id2 = w2.window_id().as_u64();

        trigger_close(w1, &mut app, "alpha", CloseBy::Middle);
        trigger_close(w2, &mut app, "alpha", CloseBy::Middle);
        assert_eq!(senders.borrow().len(), 2);

        senders
            .borrow_mut()
            .remove(&id1)
            .unwrap()
            .send(true)
            .unwrap();
        draw(w1, &mut app);
        draw(w2, &mut app);

        let w1_has = AnyWindowHandle::from(w1)
            .update(&mut app, |_, window, cx| {
                window.activate_window();
                inspect(window, cx).iter().any(|n| n.id.as_str() == "alpha")
            })
            .unwrap();
        let w2_has = AnyWindowHandle::from(w2)
            .update(&mut app, |_, window, cx| {
                window.activate_window();
                inspect(window, cx).iter().any(|n| n.id.as_str() == "alpha")
            })
            .unwrap();
        assert!(!w1_has, "window 1's alpha should close");
        assert!(w2_has, "window 2's alpha must remain waiting");

        senders
            .borrow_mut()
            .remove(&id2)
            .unwrap()
            .send(false)
            .unwrap();
        draw(w2, &mut app);
        let w2_has_after = AnyWindowHandle::from(w2)
            .update(&mut app, |_, window, cx| {
                window.activate_window();
                inspect(window, cx).iter().any(|n| n.id.as_str() == "alpha")
            })
            .unwrap();
        assert!(w2_has_after, "window 2's alpha refused and stays");
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

struct DocItems {
    keys: Vec<SharedString>,
    closed: Rc<RefCell<Vec<SharedString>>>,
}

impl Items for DocItems {
    fn items(&self) -> Vec<SharedString> {
        self.keys.clone()
    }
}

impl ItemTabs for DocItems {
    fn close_item(&mut self, key: &SharedString, _: &mut Window, cx: &mut Context<Self>) {
        self.closed.borrow_mut().push(key.clone());
        self.keys.retain(|item| item != key);
        cx.notify();
    }

    fn new_item(&mut self, _: &mut Window, _: &mut Context<Self>) {}
}

#[gpui::test]
fn non_user_closes_window_close_and_item_tabs_do_not_call_guard(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let views = Views::default();
        let calls = Rc::new(Cell::new(0usize));
        let item_closes = Rc::new(RefCell::new(Vec::<SharedString>::new()));
        let calls_in_guard = calls.clone();
        let item_closes_in_model = item_closes.clone();
        let ext = app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            register_cards(cx, &ext, &views);
            ext.on_tab_close(
                cx,
                "tour.guarded",
                move |_: &str, _: &mut Window, _: &mut App| {
                    calls_in_guard.set(calls_in_guard.get() + 1);
                    CloseDecision::Cancel
                },
            );
            let model = cx.new(|_| DocItems {
                keys: vec!["doc".into()],
                closed: item_closes_in_model,
            });
            ext.provide_window(cx, model);
            ext.named_layout(cx, "tour.alt", |layout| {
                layout.set_hidden("alpha", true);
            });
            ext.place_root(cx, "root", "yard.row");
            ext.place(cx, "tabs", "yard.tabs", "root", "children");
            ext.place(cx, "alpha", "tour.guarded", "tabs", "children");
            ext.place(cx, "beta", "tour.guarded", "tabs", "children");
            ext.place(cx, "items", "yard.tabs", "root", "children");
            ext.item_tabs::<DocItems>(cx, "items");
            ext.place(cx, "tpl", "tour.guarded", "items", "children");
            ext
        });
        let window = open_window(&mut app);

        // Extension::remove does not call guard.
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| ext.remove(window, cx, "alpha"))
            .unwrap();
        draw(window, &mut app);
        assert_eq!(calls.get(), 0);
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| !inspect(window, cx)
                    .iter()
                    .any(|n| n.id.as_str() == "alpha"))
                .unwrap()
        );

        // Reset Layout does not call guard.
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| ext.reset_layout(window, cx))
            .unwrap();
        draw(window, &mut app);
        assert_eq!(calls.get(), 0);

        // Layout switch does not call guard.
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                ext.show_layout(window, cx, "tour.alt")
            })
            .unwrap();
        draw(window, &mut app);
        assert_eq!(calls.get(), 0);

        // Item tab calls ItemTabs::close_item, not on_tab_close.
        trigger_close(window, &mut app, "tpl@doc", CloseBy::Middle);
        assert_eq!(*item_closes.borrow(), vec![SharedString::from("doc")]);
        assert_eq!(calls.get(), 0);

        // Window close does not call on_tab_close.
        let mut visual = VisualTestContext::from_window(window.into(), &app);
        if !visual.simulate_close() {
            app.run_until_parked();
        }
        assert_eq!(calls.get(), 0);
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

#[gpui::test]
fn foreign_component_and_duplicate_guard_log_error_and_keep_original(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let views = Views::default();
        let first_calls = Rc::new(Cell::new(0usize));
        let second_calls = Rc::new(Cell::new(0usize));
        let foreign_calls = Rc::new(Cell::new(0usize));
        let first_in_guard = first_calls.clone();
        let second_in_guard = second_calls.clone();
        let foreign_in_guard = foreign_calls.clone();

        app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            let owner = Extension::new(cx, "tour").unwrap();
            let other = Extension::new(cx, "other").unwrap();
            register_cards(cx, &owner, &views);

            // Component of another extension logs ERROR and registers nothing.
            other.on_tab_close(
                cx,
                "tour.card",
                move |_: &str, _: &mut Window, _: &mut App| {
                    foreign_in_guard.set(foreign_in_guard.get() + 1);
                    CloseDecision::Cancel
                },
            );
            assert_eq!(
                errors(trace).len(),
                1,
                "foreign component must log an ERROR"
            );

            // First guard succeeds.
            owner.on_tab_close(
                cx,
                "tour.guarded",
                move |_: &str, _: &mut Window, _: &mut App| {
                    first_in_guard.set(first_in_guard.get() + 1);
                    CloseDecision::Cancel
                },
            );
            assert_eq!(errors(trace).len(), 1);

            // Second guard for same component logs ERROR and first guard still holds.
            owner.on_tab_close(
                cx,
                "tour.guarded",
                move |_: &str, _: &mut Window, _: &mut App| {
                    second_in_guard.set(second_in_guard.get() + 1);
                    CloseDecision::Allow
                },
            );
            assert_eq!(errors(trace).len(), 2, "duplicate guard must log an ERROR");

            owner.place_root(cx, "tabs", "yard.tabs");
            owner.place(cx, "plain", "tour.card", "tabs", "children");
            owner.place(cx, "guarded", "tour.guarded", "tabs", "children");
        });
        let window = open_window(&mut app);

        trigger_close(window, &mut app, "plain", CloseBy::Middle);
        assert_eq!(foreign_calls.get(), 0);
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| !inspect(window, cx)
                    .iter()
                    .any(|n| n.id.as_str() == "plain"))
                .unwrap(),
            "foreign guard must not have been registered"
        );

        trigger_close(window, &mut app, "guarded", CloseBy::Middle);
        assert_eq!(first_calls.get(), 1, "first guard must still run");
        assert_eq!(second_calls.get(), 0, "second guard must not replace first");
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| inspect(window, cx)
                    .iter()
                    .any(|n| n.id.as_str() == "guarded"))
                .unwrap(),
            "first guard's Cancel must still hold"
        );
    });
}

#[gpui::test]
fn layout_switch_and_reset_end_waiting_closes_without_affecting_later_requests(
    cx: &mut TestAppContext,
) {
    // Switching layouts ends an earlier wait so its late true cannot close a later request.
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let views = Views::default();
        let senders: Rc<RefCell<Vec<oneshot::Sender<bool>>>> = Rc::default();
        let senders_in_guard = senders.clone();
        let ext = app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            register_cards(cx, &ext, &views);
            ext.on_tab_close(
                cx,
                "tour.guarded",
                move |_: &str, _: &mut Window, cx: &mut App| {
                    let (tx, rx) = oneshot::channel::<bool>();
                    senders_in_guard.borrow_mut().push(tx);
                    CloseDecision::Wait(cx.spawn(async move |_| rx.await.unwrap_or(false)))
                },
            );
            ext.named_layout(cx, "tour.alt", |layout| {
                layout.set_hidden("beta", true);
            });
            ext.place_root(cx, "tabs", "yard.tabs");
            ext.place(cx, "alpha", "tour.guarded", "tabs", "children");
            ext.place(cx, "beta", "tour.card", "tabs", "children");
            ext
        });
        let window = open_window(&mut app);
        let wid = window.window_id().as_u64();
        let initial_view = views.borrow()[&(wid, "alpha".into())]
            .upgrade()
            .unwrap()
            .entity_id();

        trigger_close(window, &mut app, "alpha", CloseBy::Middle);
        assert_eq!(senders.borrow().len(), 1);

        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                ext.show_layout(window, cx, "tour.alt");
            })
            .unwrap();
        draw(window, &mut app);
        assert_eq!(
            views.borrow()[&(wid, "alpha".into())]
                .upgrade()
                .unwrap()
                .entity_id(),
            initial_view,
            "layout switch keeps alpha's view"
        );

        trigger_close(window, &mut app, "alpha", CloseBy::Middle);
        assert_eq!(senders.borrow().len(), 2);

        let first = senders.borrow_mut().remove(0);
        first.send(true).unwrap();
        draw(window, &mut app);
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| inspect(window, cx)
                    .iter()
                    .any(|n| n.id.as_str() == "alpha"))
                .unwrap(),
            "an answer from before a layout switch must not close the tab for a later request"
        );

        let second = senders.borrow_mut().remove(0);
        second.send(true).unwrap();
        draw(window, &mut app);
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| !inspect(window, cx)
                    .iter()
                    .any(|n| n.id.as_str() == "alpha"))
                .unwrap(),
            "the later request must still close the tab when it resolves true"
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });

    // Reset Layout ends an earlier wait so its late false cannot cancel a later request.
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let views = Views::default();
        let senders: Rc<RefCell<Vec<oneshot::Sender<bool>>>> = Rc::default();
        let senders_in_guard = senders.clone();
        let ext = app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            register_cards(cx, &ext, &views);
            ext.on_tab_close(
                cx,
                "tour.guarded",
                move |_: &str, _: &mut Window, cx: &mut App| {
                    let (tx, rx) = oneshot::channel::<bool>();
                    senders_in_guard.borrow_mut().push(tx);
                    CloseDecision::Wait(cx.spawn(async move |_| rx.await.unwrap_or(false)))
                },
            );
            ext.place_root(cx, "tabs", "yard.tabs");
            ext.place(cx, "alpha", "tour.guarded", "tabs", "children");
            ext.place(cx, "beta", "tour.card", "tabs", "children");
            ext
        });
        let window = open_window(&mut app);
        let wid = window.window_id().as_u64();
        let initial_view = views.borrow()[&(wid, "alpha".into())]
            .upgrade()
            .unwrap()
            .entity_id();

        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                ext.set_hidden(window, cx, "beta", true)
            })
            .unwrap();
        draw(window, &mut app);

        trigger_close(window, &mut app, "alpha", CloseBy::Middle);
        assert_eq!(senders.borrow().len(), 1);

        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| ext.reset_layout(window, cx))
            .unwrap();
        draw(window, &mut app);
        assert_eq!(
            views.borrow()[&(wid, "alpha".into())]
                .upgrade()
                .unwrap()
                .entity_id(),
            initial_view,
            "reset layout keeps alpha's view"
        );

        trigger_close(window, &mut app, "alpha", CloseBy::Middle);
        assert_eq!(senders.borrow().len(), 2);

        let first = senders.borrow_mut().remove(0);
        first.send(false).unwrap();
        draw(window, &mut app);

        let second = senders.borrow_mut().remove(0);
        second.send(true).unwrap();
        draw(window, &mut app);
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| !inspect(window, cx)
                    .iter()
                    .any(|n| n.id.as_str() == "alpha"))
                .unwrap(),
            "an answer from before reset layout must not clear a later request for the same view"
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

#[gpui::test]
fn guard_that_removes_tab_or_switches_layout_leaves_no_prompt_or_pending_close(
    cx: &mut TestAppContext,
) {
    // Removing its own tab before returning a prompt opens no prompt and lets a re-added tab close.
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let views = Views::default();
        let calls = Rc::new(Cell::new(0usize));
        let calls_in_guard = calls.clone();
        let ext_slot: Rc<RefCell<Option<Extension>>> = Rc::default();
        let ext_in_guard = ext_slot.clone();
        let ext = app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            register_cards(cx, &ext, &views);
            *ext_slot.borrow_mut() = Some(ext.clone());
            ext.on_tab_close(
                cx,
                "tour.guarded",
                move |_: &str, window: &mut Window, cx: &mut App| {
                    let count = calls_in_guard.get() + 1;
                    calls_in_guard.set(count);
                    if count == 1 {
                        ext_in_guard
                            .borrow()
                            .as_ref()
                            .unwrap()
                            .remove(window, cx, "alpha");
                        CloseDecision::prompt(save_prompt(), |_, _, _| CloseOutcome::Allow)
                    } else {
                        CloseDecision::Allow
                    }
                },
            );
            ext.place_root(cx, "tabs", "yard.tabs");
            ext.place(cx, "alpha", "tour.guarded", "tabs", "children");
            ext.place(cx, "beta", "tour.card", "tabs", "children");
            ext
        });
        let window = open_window(&mut app);

        trigger_close(window, &mut app, "alpha", CloseBy::Middle);
        assert!(
            !app.has_pending_prompt(),
            "no prompt may open after the guard removes its own tab"
        );
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| !inspect(window, cx)
                    .iter()
                    .any(|n| n.id.as_str() == "alpha"))
                .unwrap()
        );

        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                ext.add(window, cx, "alpha", "tour.guarded", "tabs", "children");
            })
            .unwrap();
        draw(window, &mut app);
        trigger_close(window, &mut app, "alpha", CloseBy::Middle);
        assert_eq!(calls.get(), 2);
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| !inspect(window, cx)
                    .iter()
                    .any(|n| n.id.as_str() == "alpha"))
                .unwrap()
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });

    // Removing its own tab before returning a wait keeps nothing marked as closing.
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let views = Views::default();
        let calls = Rc::new(Cell::new(0usize));
        let calls_in_guard = calls.clone();
        let pending_tx: Rc<RefCell<Option<oneshot::Sender<bool>>>> = Rc::default();
        let tx_in_guard = pending_tx.clone();
        let ext_slot: Rc<RefCell<Option<Extension>>> = Rc::default();
        let ext_in_guard = ext_slot.clone();
        let ext = app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            register_cards(cx, &ext, &views);
            *ext_slot.borrow_mut() = Some(ext.clone());
            ext.on_tab_close(
                cx,
                "tour.guarded",
                move |_: &str, window: &mut Window, cx: &mut App| {
                    let count = calls_in_guard.get() + 1;
                    calls_in_guard.set(count);
                    if count == 1 {
                        ext_in_guard
                            .borrow()
                            .as_ref()
                            .unwrap()
                            .remove(window, cx, "alpha");
                        let (tx, rx) = oneshot::channel::<bool>();
                        *tx_in_guard.borrow_mut() = Some(tx);
                        CloseDecision::Wait(cx.spawn(async move |_| rx.await.unwrap_or(false)))
                    } else {
                        CloseDecision::Allow
                    }
                },
            );
            ext.place_root(cx, "tabs", "yard.tabs");
            ext.place(cx, "alpha", "tour.guarded", "tabs", "children");
            ext.place(cx, "beta", "tour.card", "tabs", "children");
            ext
        });
        let window = open_window(&mut app);

        trigger_close(window, &mut app, "alpha", CloseBy::Middle);
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| !inspect(window, cx)
                    .iter()
                    .any(|n| n.id.as_str() == "alpha"))
                .unwrap()
        );

        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                ext.add(window, cx, "alpha", "tour.guarded", "tabs", "children");
            })
            .unwrap();
        draw(window, &mut app);
        trigger_close(window, &mut app, "alpha", CloseBy::Middle);
        assert_eq!(calls.get(), 2);
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| !inspect(window, cx)
                    .iter()
                    .any(|n| n.id.as_str() == "alpha"))
                .unwrap()
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });

    // Switching layouts before returning a prompt opens no prompt and leaves the tab closable.
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let views = Views::default();
        let calls = Rc::new(Cell::new(0usize));
        let calls_in_guard = calls.clone();
        let ext_slot: Rc<RefCell<Option<Extension>>> = Rc::default();
        let ext_in_guard = ext_slot.clone();
        app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            register_cards(cx, &ext, &views);
            *ext_slot.borrow_mut() = Some(ext.clone());
            ext.on_tab_close(
                cx,
                "tour.guarded",
                move |_: &str, window: &mut Window, cx: &mut App| {
                    let count = calls_in_guard.get() + 1;
                    calls_in_guard.set(count);
                    if count == 1 {
                        ext_in_guard
                            .borrow()
                            .as_ref()
                            .unwrap()
                            .show_layout(window, cx, "tour.alt");
                        CloseDecision::prompt(save_prompt(), |_, _, _| CloseOutcome::Allow)
                    } else {
                        CloseDecision::Allow
                    }
                },
            );
            ext.named_layout(cx, "tour.alt", |layout| {
                layout.set_hidden("beta", true);
            });
            ext.place_root(cx, "tabs", "yard.tabs");
            ext.place(cx, "alpha", "tour.guarded", "tabs", "children");
            ext.place(cx, "beta", "tour.card", "tabs", "children");
        });
        let window = open_window(&mut app);

        trigger_close(window, &mut app, "alpha", CloseBy::Middle);
        assert!(
            !app.has_pending_prompt(),
            "no prompt may open after the guard switches layouts"
        );
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| inspect(window, cx)
                    .iter()
                    .any(|n| n.id.as_str() == "alpha"))
                .unwrap()
        );

        trigger_close(window, &mut app, "alpha", CloseBy::Middle);
        assert_eq!(calls.get(), 2);
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| !inspect(window, cx)
                    .iter()
                    .any(|n| n.id.as_str() == "alpha"))
                .unwrap()
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });

    // Switching layouts before returning a wait must not leave the kept view marked as closing.
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let views = Views::default();
        let calls = Rc::new(Cell::new(0usize));
        let calls_in_guard = calls.clone();
        let pending_tx: Rc<RefCell<Option<oneshot::Sender<bool>>>> = Rc::default();
        let tx_in_guard = pending_tx.clone();
        let ext_slot: Rc<RefCell<Option<Extension>>> = Rc::default();
        let ext_in_guard = ext_slot.clone();
        app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            register_cards(cx, &ext, &views);
            *ext_slot.borrow_mut() = Some(ext.clone());
            ext.on_tab_close(
                cx,
                "tour.guarded",
                move |_: &str, window: &mut Window, cx: &mut App| {
                    let count = calls_in_guard.get() + 1;
                    calls_in_guard.set(count);
                    if count == 1 {
                        ext_in_guard
                            .borrow()
                            .as_ref()
                            .unwrap()
                            .show_layout(window, cx, "tour.alt");
                        let (tx, rx) = oneshot::channel::<bool>();
                        *tx_in_guard.borrow_mut() = Some(tx);
                        CloseDecision::Wait(cx.spawn(async move |_| rx.await.unwrap_or(false)))
                    } else {
                        CloseDecision::Allow
                    }
                },
            );
            ext.named_layout(cx, "tour.alt", |layout| {
                layout.set_hidden("beta", true);
            });
            ext.place_root(cx, "tabs", "yard.tabs");
            ext.place(cx, "alpha", "tour.guarded", "tabs", "children");
            ext.place(cx, "beta", "tour.card", "tabs", "children");
        });
        let window = open_window(&mut app);

        trigger_close(window, &mut app, "alpha", CloseBy::Middle);
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| inspect(window, cx)
                    .iter()
                    .any(|n| n.id.as_str() == "alpha"))
                .unwrap()
        );

        // While the discarded wait is unresolved, alpha must still be closable.
        trigger_close(window, &mut app, "alpha", CloseBy::Middle);
        assert_eq!(
            calls.get(),
            2,
            "switching layouts inside a guard before returning Wait must not block closing the tab"
        );
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| !inspect(window, cx)
                    .iter()
                    .any(|n| n.id.as_str() == "alpha"))
                .unwrap()
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

#[gpui::test]
fn subtree_guards_follow_current_subtree_without_repeating_nodes(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let views = Views::default();
        let asked = Rc::new(RefCell::new(Vec::<String>::new()));
        let rearrange = Rc::new(Cell::new(true));
        let refuse_moved_in = Rc::new(Cell::new(true));
        let asked_in_guard = asked.clone();
        let rearrange_in_guard = rearrange.clone();
        let refuse_in_guard = refuse_moved_in.clone();
        let ext_slot: Rc<RefCell<Option<Extension>>> = Rc::default();
        let ext_in_guard = ext_slot.clone();
        app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            register_cards(cx, &ext, &views);
            *ext_slot.borrow_mut() = Some(ext.clone());
            ext.on_tab_close(
                cx,
                "tour.guarded",
                move |node: &str, window: &mut Window, cx: &mut App| {
                    asked_in_guard.borrow_mut().push(node.to_owned());
                    if node == "first" && rearrange_in_guard.replace(false) {
                        let ext = ext_in_guard.borrow();
                        let ext = ext.as_ref().unwrap();
                        ext.move_node(window, cx, "second", "other_tabs", "children", 0);
                        ext.move_node(window, cx, "moved_in", "panel", "children", 0);
                        CloseDecision::Allow
                    } else if node == "moved_in" && refuse_in_guard.get() {
                        CloseDecision::Cancel
                    } else {
                        CloseDecision::Allow
                    }
                },
            );
            ext.place_root(cx, "root", "yard.row");
            ext.place(cx, "tabs", "yard.tabs", "root", "children");
            ext.place(cx, "other_tabs", "yard.tabs", "root", "children");
            ext.place(cx, "panel", "yard.row", "tabs", "children");
            ext.place(cx, "first", "tour.guarded", "panel", "children");
            ext.place(cx, "second", "tour.guarded", "panel", "children");
            ext.place(cx, "keeper", "tour.card", "tabs", "children");
            ext.place(cx, "moved_in", "tour.guarded", "other_tabs", "children");
        });
        let window = open_window(&mut app);

        trigger_close(window, &mut app, "panel", CloseBy::Middle);
        assert_eq!(
            *asked.borrow(),
            vec!["first", "moved_in"],
            "a node moved out before its turn must not be asked, a node moved in must be asked, and none may be asked twice"
        );
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| inspect(window, cx)
                    .iter()
                    .any(|n| n.id.as_str() == "panel"))
                .unwrap(),
            "refusal from the node moved into the subtree must keep the tab open"
        );
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| inspect(window, cx)
                    .iter()
                    .any(|n| n.id.as_str() == "second"))
                .unwrap()
        );

        asked.borrow_mut().clear();
        refuse_moved_in.set(false);
        trigger_close(window, &mut app, "panel", CloseBy::Middle);
        assert_eq!(*asked.borrow(), vec!["moved_in", "first"]);
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| !inspect(window, cx)
                    .iter()
                    .any(|n| n.id.as_str() == "panel"))
                .unwrap()
        );
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| !inspect(window, cx)
                    .iter()
                    .any(|n| n.id.as_str() == "moved_in"))
                .unwrap()
        );
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| inspect(window, cx)
                    .iter()
                    .any(|n| n.id.as_str() == "second"))
                .unwrap()
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}
