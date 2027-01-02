//! Contract tests for `yard::ReopenClosedTab` (`cmd-shift-t` / `ctrl-shift-t`).

use futures::channel::oneshot;
use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Context, DismissEvent, EventEmitter, FocusHandle,
    Focusable, InteractiveElement, IntoElement, MouseButton, Pixels, Render, SharedString, Styled,
    TestAppContext, VisualTestContext, Window, WindowHandle, WindowOptions, div, point, px, size,
};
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
use yard_layout::NodeId;
use yard_shell::{
    self as shell, CloseDecision, Extension, ItemTabs, Items, NodeInfo, NodeState, Page, PropsView,
    Shell, bind_default_keys, inspect, new_shell, open_pages, selected_tab, set_layout_file,
    set_state_file, user_layer_len,
};
use yard_test::press_key;

#[cfg(target_os = "macos")]
const REOPEN_KEY: &str = "cmd-shift-t";
#[cfg(not(target_os = "macos"))]
const REOPEN_KEY: &str = "ctrl-shift-t";

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-shell-tab-reopen-{}-{}-{nanos:x}",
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

fn id(value: &str) -> NodeId {
    NodeId::parse(value).unwrap()
}

#[derive(Clone, Default, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct CardProps {
    label: String,
}

struct Card {
    node: String,
    props: CardProps,
    saved_count: u64,
    plain_count: u64,
    focus: FocusHandle,
}

impl PropsView<CardProps> for Card {
    fn set_props(&mut self, props: CardProps, _: &mut Context<Self>) {
        self.props = props;
    }
}

impl NodeState for Card {
    fn save_state(&self, _: &App) -> serde_json::Value {
        json!({ "saved_count": self.saved_count })
    }

    fn restore_state(&mut self, state: serde_json::Value, _: &mut Window, _: &mut Context<Self>) {
        if let Some(count) = state.get("saved_count").and_then(serde_json::Value::as_u64) {
            self.saved_count = count;
        }
    }
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        div()
            .id(SharedString::from(format!("card-{node}")))
            .debug_selector(move || format!("CARD-{node}"))
            .track_focus(&self.focus)
            .size_full()
    }
}

type Views = Rc<RefCell<BTreeMap<(u64, String), gpui::WeakEntity<Card>>>>;

struct TestModal {
    focus: FocusHandle,
}

impl Focusable for TestModal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EventEmitter<DismissEvent> for TestModal {}
impl yard_ui::ModalView for TestModal {}

impl Render for TestModal {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("modal-test")
            .debug_selector(|| "MODAL-TEST".into())
            .track_focus(&self.focus)
            .w(px(200.))
            .h(px(120.))
    }
}

struct DocItems {
    keys: Vec<SharedString>,
}

impl Items for DocItems {
    fn items(&self) -> Vec<SharedString> {
        self.keys.clone()
    }
}

impl ItemTabs for DocItems {
    fn close_item(&mut self, key: &SharedString, _: &mut Window, cx: &mut Context<Self>) {
        self.keys.retain(|item| item != key);
        cx.notify();
    }

    fn new_item(&mut self, _: &mut Window, _: &mut Context<Self>) {}
}

fn draw(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    cx.run_until_parked();
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn open_window(cx: &mut TestAppContext) -> WindowHandle<Shell> {
    let open = cx.update(|cx| cx.open_window(WindowOptions::default(), new_shell));
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(open.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let window = slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap();
    cx.simulate_window_resize(window.into(), size(px(1200.), px(800.)));
    draw(window, cx);
    window
}

fn bounds(visual: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing debug bounds for {selector}"))
}

fn tab_selector(node: &str) -> &'static str {
    match node {
        "a" => "TAB-a",
        "b" => "TAB-b",
        "c" => "TAB-c",
        "d" => "TAB-d",
        "alpha" => "TAB-alpha",
        "beta" => "TAB-beta",
        "gamma" => "TAB-gamma",
        "panel" => "TAB-panel",
        "good" => "TAB-good",
        "taken" => "TAB-taken",
        "ghost" => "TAB-ghost",
        "tpl@doc" => "TAB-tpl@doc",
        "t00" => "TAB-t00",
        "t01" => "TAB-t01",
        "t02" => "TAB-t02",
        "t03" => "TAB-t03",
        "t04" => "TAB-t04",
        "t05" => "TAB-t05",
        "t06" => "TAB-t06",
        "t07" => "TAB-t07",
        "t08" => "TAB-t08",
        "t09" => "TAB-t09",
        "t10" => "TAB-t10",
        "t11" => "TAB-t11",
        "t12" => "TAB-t12",
        "t13" => "TAB-t13",
        "t14" => "TAB-t14",
        "t15" => "TAB-t15",
        "t16" => "TAB-t16",
        "t17" => "TAB-t17",
        "t18" => "TAB-t18",
        "t19" => "TAB-t19",
        "t20" => "TAB-t20",
        "t21" => "TAB-t21",
        "t22" => "TAB-t22",
        _ => panic!("unknown tab node {node}"),
    }
}

fn register_card(cx: &mut App, ext: &Extension, views: &Views) {
    let views = views.clone();
    ext.register_with_props::<CardProps, Card>(
        cx,
        "tour.card",
        &[],
        move |props, node, _, window, cx| {
            let wid = window.window_handle().window_id().as_u64();
            let focus = shell::focus_handle(window, cx, node.as_str())
                .unwrap_or_else(|| cx.focus_handle())
                .tab_index(0)
                .tab_stop(true);
            let card = Card {
                node: node.to_string(),
                props,
                saved_count: 0,
                plain_count: 0,
                focus,
            };
            views
                .borrow_mut()
                .insert((wid, node.to_string()), cx.entity().downgrade());
            card
        },
    );
    ext.register_state::<Card>(cx, "tour.card");
}

fn middle_close(window: WindowHandle<Shell>, cx: &mut TestAppContext, node: &str) {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let center = bounds(&mut visual, tab_selector(node)).center();
    visual.simulate_mouse_down(center, MouseButton::Middle, Default::default());
    visual.simulate_mouse_up(center, MouseButton::Middle, Default::default());
    draw(window, cx);
}

fn reopen_key(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    press_key(&mut visual, REOPEN_KEY);
    draw(window, cx);
}

fn reopen_action(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    let action = cx
        .update(|cx| cx.build_action("yard::ReopenClosedTab", None))
        .expect("yard::ReopenClosedTab action must be registered");
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| window.dispatch_action(action, cx))
        .unwrap();
    draw(window, cx);
}

fn node_info(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    target: &str,
) -> Option<NodeInfo> {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.activate_window();
            inspect(window, cx)
                .into_iter()
                .find(|n| n.id.as_str() == target)
        })
        .unwrap()
}

fn direct_children(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    parent: &str,
) -> Vec<String> {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.activate_window();
            let tree = inspect(window, cx);
            let Some(parent_depth) = tree
                .iter()
                .find(|n| n.id.as_str() == parent)
                .map(|n| n.depth)
            else {
                return Vec::new();
            };
            let start = tree.iter().position(|n| n.id.as_str() == parent).unwrap() + 1;
            let mut children = Vec::new();
            for node in &tree[start..] {
                if node.depth <= parent_depth {
                    break;
                }
                if node.depth == parent_depth + 1 {
                    children.push(node.id.to_string());
                }
            }
            children
        })
        .unwrap()
}

#[gpui::test]
fn reopen_restores_place_props_hidden_owner_and_three_level_subtree_and_selects_it(
    cx: &mut TestAppContext,
) {
    let views = Views::default();
    cx.update(|cx| {
        yard_ui::init(cx);
        bind_default_keys(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_card(cx, &ext, &views);
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place_with_props(
            cx,
            "alpha",
            "tour.card",
            "tabs",
            "children",
            json!({"label": "A"}),
        );
        // Three-level subtree at index 1.
        ext.place(cx, "panel", "yard.row", "tabs", "children");
        ext.place(cx, "mid", "yard.column", "panel", "children");
        ext.place_with_props(
            cx,
            "leaf-one",
            "tour.card",
            "mid",
            "children",
            json!({"label": "One"}),
        );
        ext.place_with_props(
            cx,
            "leaf-two",
            "tour.card",
            "mid",
            "children",
            json!({"label": "Two"}),
        );
        ext.hide_at_start(cx, "leaf-one");
        ext.place_with_props(
            cx,
            "omega",
            "tour.card",
            "tabs",
            "children",
            json!({"label": "Z"}),
        );
    });
    let window = open_window(cx);
    assert_eq!(
        direct_children(window, cx, "tabs"),
        ["alpha", "panel", "omega"]
    );

    middle_close(window, cx, "panel");
    assert_eq!(direct_children(window, cx, "tabs"), ["alpha", "omega"]);
    assert!(node_info(window, cx, "leaf-one").is_none());

    reopen_key(window, cx);
    assert_eq!(
        direct_children(window, cx, "tabs"),
        ["alpha", "panel", "omega"]
    );
    assert_eq!(direct_children(window, cx, "panel"), ["mid"]);
    assert_eq!(direct_children(window, cx, "mid"), ["leaf-one", "leaf-two"]);
    assert_eq!(
        AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| selected_tab(window, cx, "tabs"))
            .unwrap(),
        Some(id("panel"))
    );

    let panel = node_info(window, cx, "panel").unwrap();
    assert_eq!(panel.component.as_str(), "yard.row");
    assert_eq!(panel.extension.as_str(), "tour");
    let leaf_one = node_info(window, cx, "leaf-one").unwrap();
    assert!(leaf_one.hidden, "hidden flag must come back");
    assert_eq!(leaf_one.props.get("label"), Some(&json!("One")));
    assert_eq!(leaf_one.extension.as_str(), "tour");
    let leaf_two = node_info(window, cx, "leaf-two").unwrap();
    assert!(!leaf_two.hidden);
    assert_eq!(leaf_two.props.get("label"), Some(&json!("Two")));

    // Closing the reopened tab again and reopening it via action still works.
    middle_close(window, cx, "panel");
    assert!(node_info(window, cx, "panel").is_none());
    reopen_action(window, cx);
    assert_eq!(
        direct_children(window, cx, "tabs"),
        ["alpha", "panel", "omega"]
    );
    assert_eq!(
        AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| selected_tab(window, cx, "tabs"))
            .unwrap(),
        Some(id("panel"))
    );
}

#[gpui::test]
fn close_three_reopen_three_in_reverse_order_and_fourth_does_nothing(cx: &mut TestAppContext) {
    let views = Views::default();
    cx.update(|cx| {
        yard_ui::init(cx);
        bind_default_keys(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_card(cx, &ext, &views);
        ext.place_root(cx, "tabs", "yard.tabs");
        for name in ["a", "b", "c", "d"] {
            ext.place(cx, name, "tour.card", "tabs", "children");
        }
    });
    let window = open_window(cx);
    middle_close(window, cx, "a");
    middle_close(window, cx, "b");
    middle_close(window, cx, "c");
    assert_eq!(direct_children(window, cx, "tabs"), ["d"]);

    reopen_key(window, cx);
    assert!(node_info(window, cx, "c").is_some());
    assert!(node_info(window, cx, "b").is_none());
    assert_eq!(
        AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| selected_tab(window, cx, "tabs"))
            .unwrap(),
        Some(id("c"))
    );

    reopen_action(window, cx);
    assert!(node_info(window, cx, "b").is_some());
    assert!(node_info(window, cx, "a").is_none());
    assert_eq!(
        AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| selected_tab(window, cx, "tabs"))
            .unwrap(),
        Some(id("b"))
    );

    reopen_key(window, cx);
    assert_eq!(direct_children(window, cx, "tabs"), ["a", "b", "c", "d"]);
    assert_eq!(
        AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| selected_tab(window, cx, "tabs"))
            .unwrap(),
        Some(id("a"))
    );

    let len_before = AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| user_layer_len(window, cx))
        .unwrap();
    reopen_key(window, cx);
    assert_eq!(direct_children(window, cx, "tabs"), ["a", "b", "c", "d"]);
    assert_eq!(
        AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| user_layer_len(window, cx))
            .unwrap(),
        len_before
    );
}

#[gpui::test]
fn missing_place_appends_to_end_and_pruned_drop_pane_falls_back_to_focused_then_first_tabs(
    cx: &mut TestAppContext,
) {
    // 1. Place index no longer exists -> appends at the end.
    {
        let mut app = cx.new_app();
        let views = Views::default();
        let ext = app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            register_card(cx, &ext, &views);
            ext.place_root(cx, "tabs", "yard.tabs");
            for name in ["a", "b", "c", "d"] {
                ext.place(cx, name, "tour.card", "tabs", "children");
            }
            ext
        });
        let window = open_window(&mut app);
        middle_close(window, &mut app, "d");
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                ext.remove(window, cx, "b");
                ext.remove(window, cx, "c");
            })
            .unwrap();
        draw(window, &mut app);
        reopen_key(window, &mut app);
        assert_eq!(direct_children(window, &mut app, "tabs"), ["a", "d"]);
    }

    // 2. Parent pane made by a drop was pruned -> goes to focused tabs, else first shown tabs.
    {
        let mut app = cx.new_app();
        let views = Views::default();
        let ext = app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            register_card(cx, &ext, &views);
            ext.place_root(cx, "root", "yard.row");
            ext.place(cx, "first-tabs", "yard.tabs", "root", "children");
            ext.place(cx, "second-tabs", "yard.tabs", "root", "children");
            ext.place(cx, "a", "tour.card", "first-tabs", "children");
            ext.place(cx, "b", "tour.card", "first-tabs", "children");
            ext.place(cx, "c", "tour.card", "second-tabs", "children");
            ext
        });
        let window = open_window(&mut app);
        let mut visual = VisualTestContext::from_window(window.into(), &app);

        // Drag `b` to the bottom edge of `second-tabs` to create a drop-made pane.
        let tab_b = bounds(&mut visual, "TAB-b").center();
        let target = bounds(&mut visual, "CARD-c");
        let bottom_edge = point(target.center().x, target.bottom() - px(4.));
        visual.simulate_mouse_move(tab_b, None, Default::default());
        visual.simulate_mouse_down(tab_b, MouseButton::Left, Default::default());
        visual.simulate_mouse_move(
            point(tab_b.x + px(5.), tab_b.y),
            MouseButton::Left,
            Default::default(),
        );
        draw(window, &mut app);
        visual.simulate_mouse_move(bottom_edge, MouseButton::Left, Default::default());
        draw(window, &mut app);
        visual.simulate_mouse_up(bottom_edge, MouseButton::Left, Default::default());
        draw(window, &mut app);

        let drop_pane = visual
            .update(|window, cx| {
                inspect(window, cx)
                    .into_iter()
                    .find(|n| n.id.as_str().starts_with("tabs-"))
                    .map(|n| n.id.to_string())
            })
            .expect("drop created a tabs-<n> pane");
        assert_eq!(direct_children(window, &mut app, &drop_pane), ["b"]);

        // Closing `b` prunes the drop-made pane.
        middle_close(window, &mut app, "b");
        assert!(node_info(window, &mut app, &drop_pane).is_none());

        // Focus inside `second-tabs` -> reopen places `b` at the end of `second-tabs`.
        let mut visual = VisualTestContext::from_window(window.into(), &app);
        let card_c = bounds(&mut visual, "CARD-c").center();
        visual.simulate_click(card_c, Default::default());
        draw(window, &mut app);
        reopen_key(window, &mut app);
        assert_eq!(direct_children(window, &mut app, "second-tabs"), ["c", "b"]);

        // Remove the old parent and blur focus to exercise the first shown fallback.
        middle_close(window, &mut app, "b");
        visual.update(|window, cx| ext.remove(window, cx, "second-tabs"));
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| window.blur(cx))
            .unwrap();
        draw(window, &mut app);
        reopen_key(window, &mut app);
        assert_eq!(direct_children(window, &mut app, "first-tabs"), ["a", "b"]);
    }
}

#[gpui::test]
fn conflicting_entries_are_dropped_all_or_nothing_and_next_opens(cx: &mut TestAppContext) {
    let views = Views::default();
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        bind_default_keys(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_card(cx, &ext, &views);
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place(cx, "good", "tour.card", "tabs", "children");
        ext.place(cx, "panel", "yard.row", "tabs", "children");
        ext.place(cx, "child-a", "tour.card", "panel", "children");
        ext.place(cx, "child-b", "tour.card", "panel", "children");
        ext.place(cx, "taken", "tour.card", "tabs", "children");
        ext.place(cx, "anchor", "tour.card", "tabs", "children");
        ext
    });
    let window = open_window(cx);
    middle_close(window, cx, "good");
    middle_close(window, cx, "panel");
    middle_close(window, cx, "taken");

    // Reuse `taken` and `child-b` before reopening.
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            ext.add(window, cx, "taken", "tour.card", "tabs", "children");
            ext.add(window, cx, "child-b", "tour.card", "tabs", "children");
        })
        .unwrap();
    draw(window, cx);

    // One reopen skips `taken` (id in use) and `panel` (descendant id `child-b`
    // in use, leaving NO `panel` or `child-a`), then opens `good`.
    reopen_key(window, cx);
    assert!(node_info(window, cx, "panel").is_none());
    assert!(node_info(window, cx, "child-a").is_none());
    assert!(node_info(window, cx, "good").is_some());
}

#[gpui::test]
fn history_keeps_at_most_twenty_newest_tabs(cx: &mut TestAppContext) {
    let views = Views::default();
    let names: Vec<String> = (0..23).map(|i| format!("t{i:02}")).collect();
    cx.update(|cx| {
        yard_ui::init(cx);
        bind_default_keys(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_card(cx, &ext, &views);
        ext.place_root(cx, "tabs", "yard.tabs");
        for name in &names {
            ext.place(cx, name, "tour.card", "tabs", "children");
        }
    });
    let window = open_window(cx);
    for name in &names[..22] {
        middle_close(window, cx, name);
    }
    assert_eq!(direct_children(window, cx, "tabs"), ["t22"]);

    for _ in 0..25 {
        reopen_key(window, cx);
    }
    assert!(
        node_info(window, cx, "t00").is_none(),
        "oldest beyond 20 must be evicted"
    );
    assert!(
        node_info(window, cx, "t01").is_none(),
        "second oldest beyond 20 must be evicted"
    );
    for name in &names[2..] {
        assert!(node_info(window, cx, name).is_some(), "{name} must reopen");
    }
}

#[gpui::test]
fn node_state_comes_back_on_reopen_while_plain_counter_resets(cx: &mut TestAppContext) {
    let views = Views::default();
    cx.update(|cx| {
        yard_ui::init(cx);
        bind_default_keys(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_card(cx, &ext, &views);
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place(cx, "alpha", "tour.card", "tabs", "children");
        ext.place(cx, "beta", "tour.card", "tabs", "children");
    });
    let window = open_window(cx);
    let wid = window.window_id().as_u64();
    let old_id = {
        let old_entity = views.borrow()[&(wid, "alpha".into())].upgrade().unwrap();
        let old_id = old_entity.entity_id();
        cx.update(|cx| {
            old_entity.update(cx, |card, _| {
                card.saved_count = 7;
                card.plain_count = 13;
            });
        });
        old_id
    };

    middle_close(window, cx, "alpha");
    assert!(node_info(window, cx, "alpha").is_none());
    reopen_key(window, cx);

    assert!(
        node_info(window, cx, "alpha").is_some(),
        "reopen must bring alpha back"
    );
    let new_entity = views.borrow()[&(wid, "alpha".into())].upgrade().unwrap();
    assert_ne!(
        new_entity.entity_id(),
        old_id,
        "reopened tab must get a new view"
    );
    cx.update(|cx| {
        assert_eq!(
            new_entity.read(cx).saved_count,
            7,
            "NodeState must come back"
        );
        assert_eq!(
            new_entity.read(cx).plain_count,
            0,
            "plain view counter must reset"
        );
    });
}

#[gpui::test]
fn non_user_removes_item_tabs_and_pages_are_not_kept_and_reset_or_switch_clears_history(
    cx: &mut TestAppContext,
) {
    let views = Views::default();
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        bind_default_keys(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_card(cx, &ext, &views);
        let model = cx.new(|_| DocItems {
            keys: vec!["doc".into()],
        });
        ext.provide_window(cx, model);
        ext.register_page(cx, Page::new("settings").title("Settings"), |_, cx| {
            let focus = cx.focus_handle();
            cx.new(|_| Card {
                node: "page".into(),
                props: CardProps::default(),
                saved_count: 0,
                plain_count: 0,
                focus,
            })
            .into()
        });
        ext.named_layout(cx, "tour.alt", |layout| {
            layout.set_hidden("gamma", true);
        });
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "tabs", "yard.tabs", "root", "children");
        ext.place(cx, "alpha", "tour.card", "tabs", "children");
        ext.place(cx, "beta", "tour.card", "tabs", "children");
        ext.place(cx, "gamma", "tour.card", "tabs", "children");
        ext.place(cx, "items", "yard.tabs", "root", "children");
        ext.item_tabs::<DocItems>(cx, "items");
        ext.place(cx, "tpl", "tour.card", "items", "children");
        ext
    });
    let window = open_window(cx);

    // Extension::remove, item tab close, and page close are not kept.
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| ext.remove(window, cx, "alpha"))
        .unwrap();
    draw(window, cx);
    middle_close(window, cx, "tpl@doc");
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            ext.open_page(window, cx, "settings");
            ext.close_page(window, cx, "settings");
        })
        .unwrap();
    draw(window, cx);
    reopen_key(window, cx);
    assert!(node_info(window, cx, "alpha").is_none());
    assert!(node_info(window, cx, "tpl@doc").is_none());
    assert!(
        AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| open_pages(window, cx))
            .unwrap()
            .is_empty()
    );

    // Reset Layout empties history.
    middle_close(window, cx, "beta");
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| ext.reset_layout(window, cx))
        .unwrap();
    draw(window, cx);
    middle_close(window, cx, "gamma");
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| ext.reset_layout(window, cx))
        .unwrap();
    draw(window, cx);
    reopen_key(window, cx);
    assert_eq!(
        direct_children(window, cx, "tabs"),
        ["alpha", "beta", "gamma"]
    );

    // Layout switch empties history even after switching back.
    middle_close(window, cx, "beta");
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            ext.show_layout(window, cx, "tour.alt");
            ext.show_layout(window, cx, "yard.default");
        })
        .unwrap();
    draw(window, cx);
    reopen_key(window, cx);
    assert!(node_info(window, cx, "beta").is_none());
}

#[gpui::test]
fn two_windows_keep_separate_histories_and_page_or_modal_blocks_reopen(cx: &mut TestAppContext) {
    let views = Views::default();
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        bind_default_keys(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_card(cx, &ext, &views);
        ext.register_page(cx, Page::new("one").title("One"), |_, cx| {
            let focus = cx.focus_handle();
            cx.new(|_| Card {
                node: "page".into(),
                props: CardProps::default(),
                saved_count: 0,
                plain_count: 0,
                focus,
            })
            .into()
        });
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place(cx, "alpha", "tour.card", "tabs", "children");
        ext.place(cx, "beta", "tour.card", "tabs", "children");
        ext.place(cx, "gamma", "tour.card", "tabs", "children");
        ext
    });
    let w1 = open_window(cx);
    let w2 = open_window(cx);

    middle_close(w1, cx, "alpha");
    middle_close(w2, cx, "beta");

    // With a page open in w1, reopen does nothing and does not drop `alpha`.
    AnyWindowHandle::from(w1)
        .update(cx, |_, window, cx| ext.open_page(window, cx, "one"))
        .unwrap();
    draw(w1, cx);
    reopen_key(w1, cx);
    assert!(node_info(w1, cx, "alpha").is_none());
    AnyWindowHandle::from(w1)
        .update(cx, |_, window, cx| ext.close_page(window, cx, "one"))
        .unwrap();
    draw(w1, cx);

    // With a modal open in w1, reopen does nothing and does not drop `alpha`.
    AnyWindowHandle::from(w1)
        .update(cx, |_, window, cx| {
            ext.toggle_modal::<TestModal>(window, cx, |_, cx| TestModal {
                focus: cx.focus_handle().tab_index(0).tab_stop(true),
            });
        })
        .unwrap();
    draw(w1, cx);
    reopen_key(w1, cx);
    assert!(node_info(w1, cx, "alpha").is_none());
    AnyWindowHandle::from(w1)
        .update(cx, |_, window, cx| ext.hide_modal(window, cx))
        .unwrap();
    draw(w1, cx);

    reopen_key(w1, cx);
    assert!(node_info(w1, cx, "alpha").is_some());
    assert!(node_info(w1, cx, "beta").is_some());

    reopen_key(w2, cx);
    assert!(node_info(w2, cx, "beta").is_some());
    assert!(node_info(w2, cx, "alpha").is_some());
}

#[gpui::test]
fn reopened_tab_persists_across_restart_once_and_reset_gives_default(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let layout_path = temp.path().join("layout.json");
    let state_path = temp.path().join("state.json");

    {
        let mut app = cx.new_app();
        let views = Views::default();
        app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            set_layout_file(cx, layout_path.clone());
            set_state_file(cx, state_path.clone());
            let ext = Extension::new(cx, "tour").unwrap();
            register_card(cx, &ext, &views);
            ext.place_root(cx, "tabs", "yard.tabs");
            ext.place(cx, "alpha", "tour.card", "tabs", "children");
            ext.place(cx, "beta", "tour.card", "tabs", "children");
            ext.place(cx, "gamma", "tour.card", "tabs", "children");
        });
        let window = open_window(&mut app);
        middle_close(window, &mut app, "beta");
        reopen_key(window, &mut app);
        assert_eq!(
            direct_children(window, &mut app, "tabs"),
            ["alpha", "beta", "gamma"]
        );
        app.executor().advance_clock(Duration::from_millis(200));
        app.run_until_parked();
    }

    {
        let mut app = cx.new_app();
        let views = Views::default();
        let ext = app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            set_layout_file(cx, layout_path.clone());
            set_state_file(cx, state_path.clone());
            let ext = Extension::new(cx, "tour").unwrap();
            register_card(cx, &ext, &views);
            ext.place_root(cx, "tabs", "yard.tabs");
            ext.place(cx, "alpha", "tour.card", "tabs", "children");
            ext.place(cx, "beta", "tour.card", "tabs", "children");
            ext.place(cx, "gamma", "tour.card", "tabs", "children");
            ext
        });
        let window = open_window(&mut app);
        assert_eq!(
            direct_children(window, &mut app, "tabs"),
            ["alpha", "beta", "gamma"],
            "reopened tab must be present exactly once after restart"
        );
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| ext.reset_layout(window, cx))
            .unwrap();
        draw(window, &mut app);
        assert_eq!(
            direct_children(window, &mut app, "tabs"),
            ["alpha", "beta", "gamma"]
        );
        assert_eq!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| user_layer_len(window, cx))
                .unwrap(),
            0
        );
    }
}

#[gpui::test]
fn reopen_treats_hidden_parent_or_hidden_ancestor_as_gone(cx: &mut TestAppContext) {
    let views = Views::default();
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        bind_default_keys(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_card(cx, &ext, &views);
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "first-tabs", "yard.tabs", "root", "children");
        ext.place(cx, "group", "yard.column", "root", "children");
        ext.place(cx, "second-tabs", "yard.tabs", "group", "children");
        ext.place(cx, "a", "tour.card", "first-tabs", "children");
        ext.place(cx, "b", "tour.card", "second-tabs", "children");
        ext.place(cx, "c", "tour.card", "second-tabs", "children");
        ext
    });
    let window = open_window(cx);

    // Hidden parent itself counts as gone: reopen goes to the focused container.
    middle_close(window, cx, "b");
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            ext.set_hidden(window, cx, "second-tabs", true)
        })
        .unwrap();
    draw(window, cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let card_a = bounds(&mut visual, "CARD-a").center();
    visual.simulate_click(card_a, Default::default());
    draw(window, cx);
    reopen_key(window, cx);
    assert_eq!(
        direct_children(window, cx, "first-tabs"),
        ["a", "b"],
        "a hidden parent tabs container must be treated as gone"
    );
    assert_eq!(direct_children(window, cx, "second-tabs"), ["c"]);

    // Hidden ancestor of the parent counts as gone: with focus blurred, reopen goes to first shown.
    visual.update(|window, cx| ext.set_hidden(window, cx, "second-tabs", false));
    draw(window, cx);
    middle_close(window, cx, "c");
    visual.update(|window, cx| ext.set_hidden(window, cx, "group", true));
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| window.blur(cx))
        .unwrap();
    draw(window, cx);
    reopen_key(window, cx);
    assert_eq!(
        direct_children(window, cx, "first-tabs"),
        ["a", "b", "c"],
        "a parent tabs container under a hidden ancestor must be treated as gone"
    );
    assert!(direct_children(window, cx, "second-tabs").is_empty());
}

#[gpui::test]
fn reopen_shows_tab_hidden_while_close_guard_waited_and_keeps_hidden_children(
    cx: &mut TestAppContext,
) {
    let views = Views::default();
    let sender: Rc<RefCell<Option<oneshot::Sender<bool>>>> = Rc::default();
    let sender_in_guard = sender.clone();
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        bind_default_keys(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_card(cx, &ext, &views);
        ext.register(cx, "tour.guarded", &[], |node, _, window, cx| {
            let focus = shell::focus_handle(window, cx, node.as_str())
                .unwrap_or_else(|| cx.focus_handle())
                .tab_index(0)
                .tab_stop(true);
            cx.new(|_| Card {
                node: node.to_string(),
                props: CardProps::default(),
                saved_count: 0,
                plain_count: 0,
                focus,
            })
            .into()
        });
        ext.on_tab_close(cx, "tour.guarded", move |_, _, cx| {
            let (tx, rx) = oneshot::channel::<bool>();
            *sender_in_guard.borrow_mut() = Some(tx);
            CloseDecision::Wait(cx.spawn(async move |_| rx.await.unwrap_or(false)))
        });
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place(cx, "alpha", "tour.card", "tabs", "children");
        ext.place(cx, "panel", "yard.row", "tabs", "children");
        ext.place(cx, "child", "tour.card", "panel", "children");
        ext.place(cx, "guard", "tour.guarded", "panel", "children");
        ext.hide_at_start(cx, "child");
        ext
    });
    let window = open_window(cx);

    middle_close(window, cx, "panel");
    assert!(node_info(window, cx, "panel").is_some());

    // Hide the closing tab while its guard waits, then let the close proceed.
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            ext.set_hidden(window, cx, "panel", true)
        })
        .unwrap();
    draw(window, cx);
    sender.borrow_mut().take().unwrap().send(true).unwrap();
    draw(window, cx);
    assert!(node_info(window, cx, "panel").is_none());

    reopen_key(window, cx);
    let panel = node_info(window, cx, "panel").expect("panel must reopen");
    assert!(
        !panel.hidden,
        "a reopened tab that was hidden while its guard waited must come back shown"
    );
    assert_eq!(
        AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| selected_tab(window, cx, "tabs"))
            .unwrap(),
        Some(id("panel"))
    );
    let child = node_info(window, cx, "child").expect("child must reopen");
    assert!(
        child.hidden,
        "hidden children inside the tab must stay hidden"
    );
}
