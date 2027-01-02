//! Contract tests for the context menu on layout tabs (`yard.tabs`) and item tabs.

use futures::channel::oneshot;
use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Context, FocusHandle, InteractiveElement,
    IntoElement, KeyBinding, Keystroke, MouseButton, Pixels, Render, Role, SharedString, Styled,
    TestAppContext, VisualTestContext, Window, WindowHandle, WindowOptions, div, px, size,
};
use std::{cell::RefCell, rc::Rc};
use yard_layout::NodeId;
use yard_shell::{
    self as shell, CloseDecision, Extension, ItemTabs, Items, Shell, bind_default_keys, inspect,
    new_shell, selected_tab,
};
use yard_test::press_key;
use yard_ui::Menu;

#[cfg(target_os = "macos")]
const ALT_CLOSE_KEY: &str = "alt-cmd-w";
#[cfg(not(target_os = "macos"))]
const ALT_CLOSE_KEY: &str = "alt-ctrl-w";

struct Card {
    node: String,
    focus: FocusHandle,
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

fn id(value: &str) -> NodeId {
    NodeId::parse(value).unwrap()
}

fn selector(name: String) -> &'static str {
    Box::leak(name.into_boxed_str())
}

fn draw(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    cx.run_until_parked();
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.simulate_next_frame(cx);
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
    cx.simulate_window_resize(window.into(), size(px(1200.), px(700.)));
    draw(window, cx);
    window
}

fn register_cards(cx: &mut App, ext: &Extension) {
    for component in ["tour.card", "tour.guarded", "tour.required"] {
        ext.register(cx, component, &[], |node, _, window, cx| {
            let focus = shell::focus_handle(window, cx, node.as_str())
                .unwrap_or_else(|| cx.focus_handle())
                .tab_index(0)
                .tab_stop(true);
            cx.new(|_| Card {
                node: node.to_string(),
                focus,
            })
            .into()
        });
    }
    ext.require(cx, "tour.required");
}

fn bounds(visual: &mut VisualTestContext, sel: &'static str) -> Bounds<Pixels> {
    visual
        .debug_bounds(sel)
        .unwrap_or_else(|| panic!("missing debug bounds for {sel}"))
}

fn direct_children(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    parent: &str,
) -> Vec<String> {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            let tree = inspect(window, cx);
            let Some(start) = tree.iter().position(|n| n.id.as_str() == parent) else {
                return Vec::new();
            };
            let parent_depth = tree[start].depth;
            let mut children = Vec::new();
            for node in &tree[start + 1..] {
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

#[derive(Clone, Debug, PartialEq, Eq)]
struct MenuRow {
    role: Role,
    label: String,
    disabled: bool,
    shortcut: Option<String>,
}

fn open_menu_rows(visual: &mut VisualTestContext) -> Vec<MenuRow> {
    let (_, _, rows) = visual
        .update(|window, cx| Menu::a11y_nodes(window, cx))
        .expect("context menu must be open");
    rows.into_iter()
        .map(|(_, node)| MenuRow {
            role: node.role(),
            label: node.label().unwrap_or_default().to_owned(),
            disabled: node.is_disabled(),
            shortcut: node.keyboard_shortcut().map(str::to_owned),
        })
        .collect()
}

fn assert_layout_menu_shape(rows: &[MenuRow]) {
    let shape: Vec<(Role, &str)> = rows
        .iter()
        .map(|row| (row.role, row.label.as_str()))
        .collect();
    assert_eq!(
        shape,
        [
            (Role::MenuItem, "Close Tab"),
            (Role::MenuItem, "Close Others"),
            (Role::Splitter, ""),
            (Role::MenuItem, "Close Left"),
            (Role::MenuItem, "Close Right"),
            (Role::Splitter, ""),
            (Role::MenuItem, "Close All"),
        ]
    );
}

fn right_click_tab(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    node: &str,
) {
    let center = bounds(visual, selector(format!("TAB-{node}"))).center();
    visual.simulate_mouse_move(center, None, Default::default());
    visual.simulate_mouse_down(center, MouseButton::Right, Default::default());
    visual.simulate_mouse_up(center, MouseButton::Right, Default::default());
    draw(window, cx);
}

fn click_menu_entry(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    label: &str,
) {
    let rows = open_menu_rows(visual);
    let index = rows
        .iter()
        .position(|row| row.role == Role::MenuItem && row.label == label)
        .unwrap_or_else(|| panic!("menu entry {label:?} missing from {rows:?}"));
    assert!(
        !rows[index].disabled,
        "menu entry {label:?} must be enabled: {rows:?}"
    );
    let row_bounds = bounds(visual, selector(format!("menu-row-{index}")));
    visual.simulate_click(row_bounds.center(), Default::default());
    draw(window, cx);
}

fn reopen_tab(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    let action = cx
        .update(|cx| cx.build_action("yard::ReopenClosedTab", None))
        .expect("yard::ReopenClosedTab must be registered");
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| window.dispatch_action(action, cx))
        .unwrap();
    draw(window, cx);
}

fn live_close_tab_shortcut(visual: &mut VisualTestContext) -> String {
    visual.update(|window, cx| {
        let action = cx
            .build_action("yard::CloseTab", None)
            .expect("yard::CloseTab must be registered");
        let binding = window
            .highest_precedence_binding_for_action(action.as_ref())
            .expect("yard::CloseTab must have a key binding");
        let os = cx.platform_info().os;
        binding
            .keystrokes()
            .iter()
            .map(|key| key.display(os).to_string())
            .collect::<Vec<_>>()
            .join(" ")
    })
}

fn shown_key(visual: &mut VisualTestContext, key: &str) -> String {
    let key = key.to_owned();
    visual.update(move |_, cx| {
        Keystroke::parse_with_os(&key, cx.platform_info().os)
            .expect("valid keystroke")
            .display(cx.platform_info().os)
            .to_string()
    })
}

fn setup_five_tabs(cx: &mut TestAppContext) -> WindowHandle<Shell> {
    cx.update(|cx| {
        yard_ui::init(cx);
        bind_default_keys(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_cards(cx, &ext);
        ext.place_root(cx, "tabs", "yard.tabs");
        for name in ["t1", "t2", "t3", "t4", "t5"] {
            ext.place(cx, name, "tour.card", "tabs", "children");
        }
    });
    open_window(cx)
}

#[gpui::test]
fn right_click_on_unselected_tab_opens_menu_without_selecting_and_shows_live_shortcut(
    cx: &mut TestAppContext,
) {
    let window = setup_five_tabs(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    assert_eq!(
        visual.update(|window, cx| selected_tab(window, cx, "tabs")),
        Some(id("t1"))
    );

    let expected_shortcut = live_close_tab_shortcut(&mut visual);
    right_click_tab(window, cx, &mut visual, "t3");

    let rows = open_menu_rows(&mut visual);
    assert_layout_menu_shape(&rows);
    assert_eq!(
        rows[0].shortcut.as_deref(),
        Some(expected_shortcut.as_str()),
        "Close Tab must display the live shortcut of yard::CloseTab"
    );
    assert_eq!(
        visual.update(|window, cx| selected_tab(window, cx, "tabs")),
        Some(id("t1")),
        "right-clicking an unselected tab must not select it"
    );

    press_key(&mut visual, "escape");
    draw(window, cx);
    assert!(visual.update(|window, cx| Menu::a11y_nodes(window, cx).is_none()));

    // Rebinding yard::CloseTab updates the shortcut shown when the menu opens again.
    cx.update(|cx| {
        cx.bind_keys([KeyBinding::new(
            ALT_CLOSE_KEY,
            shell::CloseTab,
            Some("Shell"),
        )]);
    });
    let expected_rebound = shown_key(&mut visual, ALT_CLOSE_KEY);
    right_click_tab(window, cx, &mut visual, "t3");
    let rows = open_menu_rows(&mut visual);
    assert_eq!(
        rows[0].shortcut.as_deref(),
        Some(expected_rebound.as_str()),
        "Close Tab must follow the rebound live key of yard::CloseTab"
    );
}

#[gpui::test]
fn five_entries_on_middle_tab_leave_expected_tabs_selection_and_reopen_order(
    cx: &mut TestAppContext,
) {
    struct Case {
        entry: &'static str,
        left: &'static [&'static str],
        selected: Option<&'static str>,
        reopen_order: &'static [&'static str],
    }

    let cases = [
        Case {
            entry: "Close Tab",
            left: &["t1", "t2", "t4", "t5"],
            selected: Some("t1"),
            reopen_order: &["t3"],
        },
        Case {
            entry: "Close Others",
            left: &["t3"],
            selected: Some("t3"),
            reopen_order: &["t5", "t4", "t2", "t1"],
        },
        Case {
            entry: "Close Left",
            left: &["t3", "t4", "t5"],
            selected: Some("t3"),
            reopen_order: &["t2", "t1"],
        },
        Case {
            entry: "Close Right",
            left: &["t1", "t2", "t3"],
            selected: Some("t1"),
            reopen_order: &["t5", "t4"],
        },
        Case {
            entry: "Close All",
            left: &[],
            selected: None,
            reopen_order: &["t5", "t4", "t3", "t2", "t1"],
        },
    ];

    for case in cases {
        let mut app = cx.new_app();
        let window = setup_five_tabs(&mut app);
        let mut visual = VisualTestContext::from_window(window.into(), &app);
        assert_eq!(
            visual.update(|window, cx| selected_tab(window, cx, "tabs")),
            Some(id("t1"))
        );

        right_click_tab(window, &mut app, &mut visual, "t3");
        click_menu_entry(window, &mut app, &mut visual, case.entry);

        assert_eq!(
            direct_children(window, &mut app, "tabs"),
            case.left,
            "{}: remaining tabs",
            case.entry
        );
        assert_eq!(
            visual.update(|window, cx| selected_tab(window, cx, "tabs")),
            case.selected.map(id),
            "{}: selected tab",
            case.entry
        );

        for expected in case.reopen_order {
            reopen_tab(window, &mut app);
            assert_eq!(
                visual.update(|window, cx| selected_tab(window, cx, "tabs")),
                Some(id(expected)),
                "{}: reopened tab must be last closed first",
                case.entry
            );
        }
        assert_eq!(
            direct_children(window, &mut app, "tabs"),
            ["t1", "t2", "t3", "t4", "t5"],
            "{}: all closed tabs restored in place",
            case.entry
        );
    }
}

fn disabled_map(rows: &[MenuRow]) -> Vec<(&'static str, bool)> {
    const LABELS: &[&str] = &[
        "Close Tab",
        "Close Others",
        "Close Left",
        "Close Right",
        "Close All",
    ];
    LABELS
        .iter()
        .map(|label| {
            let row = rows
                .iter()
                .find(|row| row.role == Role::MenuItem && row.label == *label)
                .unwrap_or_else(|| panic!("missing menu item {label:?} in {rows:?}"));
            (*label, row.disabled)
        })
        .collect()
}

#[gpui::test]
fn disabled_entries_match_position_and_required_tabs(cx: &mut TestAppContext) {
    // 1. First and last tabs in a strip of three closable tabs.
    {
        let mut app = cx.new_app();
        app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            register_cards(cx, &ext);
            ext.place_root(cx, "tabs", "yard.tabs");
            for name in ["a", "b", "c"] {
                ext.place(cx, name, "tour.card", "tabs", "children");
            }
        });
        let window = open_window(&mut app);
        let mut visual = VisualTestContext::from_window(window.into(), &app);

        right_click_tab(window, &mut app, &mut visual, "a");
        assert_eq!(
            disabled_map(&open_menu_rows(&mut visual)),
            [
                ("Close Tab", false),
                ("Close Others", false),
                ("Close Left", true),
                ("Close Right", false),
                ("Close All", false),
            ]
        );
        press_key(&mut visual, "escape");
        draw(window, &mut app);

        right_click_tab(window, &mut app, &mut visual, "c");
        assert_eq!(
            disabled_map(&open_menu_rows(&mut visual)),
            [
                ("Close Tab", false),
                ("Close Others", false),
                ("Close Left", false),
                ("Close Right", true),
                ("Close All", false),
            ]
        );
    }

    // 2. Single closable tab: Close Others, Close Left, and Close Right are disabled.
    {
        let mut app = cx.new_app();
        app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            register_cards(cx, &ext);
            ext.place_root(cx, "tabs", "yard.tabs");
            ext.place(cx, "only", "tour.card", "tabs", "children");
        });
        let window = open_window(&mut app);
        let mut visual = VisualTestContext::from_window(window.into(), &app);

        right_click_tab(window, &mut app, &mut visual, "only");
        assert_eq!(
            disabled_map(&open_menu_rows(&mut visual)),
            [
                ("Close Tab", false),
                ("Close Others", true),
                ("Close Left", true),
                ("Close Right", true),
                ("Close All", false),
            ]
        );
    }

    // 3. Required neighbours: entries whose only other tabs are required are disabled,
    //    and required tabs are never closed by Close Others or Close All.
    {
        let mut app = cx.new_app();
        app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            register_cards(cx, &ext);
            ext.place_root(cx, "tabs", "yard.tabs");
            ext.place(cx, "req-left", "tour.required", "tabs", "children");
            ext.place(cx, "mid", "tour.card", "tabs", "children");
            ext.place(cx, "req-right", "tour.required", "tabs", "children");
        });
        let window = open_window(&mut app);
        let mut visual = VisualTestContext::from_window(window.into(), &app);

        right_click_tab(window, &mut app, &mut visual, "mid");
        assert_eq!(
            disabled_map(&open_menu_rows(&mut visual)),
            [
                ("Close Tab", false),
                ("Close Others", true),
                ("Close Left", true),
                ("Close Right", true),
                ("Close All", false),
            ]
        );
        press_key(&mut visual, "escape");
        draw(window, &mut app);

        // Required tab itself has Close Tab disabled, while Close Others/Right/All can close `mid`.
        right_click_tab(window, &mut app, &mut visual, "req-left");
        assert_eq!(
            disabled_map(&open_menu_rows(&mut visual)),
            [
                ("Close Tab", true),
                ("Close Others", false),
                ("Close Left", true),
                ("Close Right", false),
                ("Close All", false),
            ]
        );
        click_menu_entry(window, &mut app, &mut visual, "Close Others");
        assert_eq!(
            direct_children(window, &mut app, "tabs"),
            ["req-left", "req-right"],
            "Close Others must never close required tabs"
        );

        // With only required tabs left, every entry is disabled.
        right_click_tab(window, &mut app, &mut visual, "req-left");
        assert_eq!(
            disabled_map(&open_menu_rows(&mut visual)),
            [
                ("Close Tab", true),
                ("Close Others", true),
                ("Close Left", true),
                ("Close Right", true),
                ("Close All", true),
            ]
        );
    }

    // 4. Close All skips required tabs and closes only closable tabs.
    {
        let mut app = cx.new_app();
        app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            register_cards(cx, &ext);
            ext.place_root(cx, "tabs", "yard.tabs");
            ext.place(cx, "req-a", "tour.required", "tabs", "children");
            ext.place(cx, "a", "tour.card", "tabs", "children");
            ext.place(cx, "b", "tour.card", "tabs", "children");
            ext.place(cx, "req-b", "tour.required", "tabs", "children");
        });
        let window = open_window(&mut app);
        let mut visual = VisualTestContext::from_window(window.into(), &app);

        right_click_tab(window, &mut app, &mut visual, "a");
        click_menu_entry(window, &mut app, &mut visual, "Close All");
        assert_eq!(
            direct_children(window, &mut app, "tabs"),
            ["req-a", "req-b"],
            "Close All must never close required tabs"
        );
    }
}

type PendingGuards = Rc<RefCell<Vec<(String, oneshot::Sender<bool>)>>>;

#[gpui::test]
fn async_guards_run_sequentially_stop_on_refusal_and_skip_removed_tabs(cx: &mut TestAppContext) {
    // 1. First allowed -> second asked only after first closes; second refused -> third never asked.
    {
        let mut app = cx.new_app();
        let asked = Rc::new(RefCell::new(Vec::<String>::new()));
        let senders = PendingGuards::default();
        let asked_guard = asked.clone();
        let senders_guard = senders.clone();
        app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            register_cards(cx, &ext);
            ext.on_tab_close(
                cx,
                "tour.guarded",
                move |node: &str, _: &mut Window, cx: &mut App| {
                    asked_guard.borrow_mut().push(node.to_owned());
                    let (tx, rx) = oneshot::channel::<bool>();
                    senders_guard.borrow_mut().push((node.to_owned(), tx));
                    CloseDecision::Wait(cx.spawn(async move |_| rx.await.unwrap_or(false)))
                },
            );
            ext.place_root(cx, "tabs", "yard.tabs");
            for name in ["a", "b", "c"] {
                ext.place(cx, name, "tour.guarded", "tabs", "children");
            }
        });
        let window = open_window(&mut app);
        let mut visual = VisualTestContext::from_window(window.into(), &app);

        right_click_tab(window, &mut app, &mut visual, "a");
        click_menu_entry(window, &mut app, &mut visual, "Close All");
        assert_eq!(*asked.borrow(), ["a"], "only the first guard may be asked");
        assert_eq!(direct_children(window, &mut app, "tabs"), ["a", "b", "c"]);

        let (node, tx_a) = senders.borrow_mut().remove(0);
        assert_eq!(node, "a");
        tx_a.send(true).unwrap();
        draw(window, &mut app);
        assert_eq!(
            direct_children(window, &mut app, "tabs"),
            ["b", "c"],
            "first tab must be closed before the second guard runs"
        );
        assert_eq!(*asked.borrow(), ["a", "b"]);

        let (node, tx_b) = senders.borrow_mut().remove(0);
        assert_eq!(node, "b");
        tx_b.send(false).unwrap();
        draw(window, &mut app);
        assert_eq!(
            *asked.borrow(),
            ["a", "b"],
            "refusal of the second guard must stop before the third"
        );
        assert_eq!(
            direct_children(window, &mut app, "tabs"),
            ["b", "c"],
            "first stays closed while second and third stay open"
        );
    }

    // 2. A tab removed by code while an earlier guard waits is skipped and the next one is asked.
    {
        let mut app = cx.new_app();
        let asked = Rc::new(RefCell::new(Vec::<String>::new()));
        let senders = PendingGuards::default();
        let asked_guard = asked.clone();
        let senders_guard = senders.clone();
        let ext = app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            register_cards(cx, &ext);
            ext.on_tab_close(
                cx,
                "tour.guarded",
                move |node: &str, _: &mut Window, cx: &mut App| {
                    asked_guard.borrow_mut().push(node.to_owned());
                    let (tx, rx) = oneshot::channel::<bool>();
                    senders_guard.borrow_mut().push((node.to_owned(), tx));
                    CloseDecision::Wait(cx.spawn(async move |_| rx.await.unwrap_or(false)))
                },
            );
            ext.place_root(cx, "tabs", "yard.tabs");
            for name in ["a", "b", "c"] {
                ext.place(cx, name, "tour.guarded", "tabs", "children");
            }
            ext
        });
        let window = open_window(&mut app);
        let mut visual = VisualTestContext::from_window(window.into(), &app);

        right_click_tab(window, &mut app, &mut visual, "a");
        click_menu_entry(window, &mut app, &mut visual, "Close All");
        assert_eq!(*asked.borrow(), ["a"]);

        visual.update(|window, cx| ext.remove(window, cx, "b"));
        draw(window, &mut app);
        assert_eq!(direct_children(window, &mut app, "tabs"), ["a", "c"]);

        let (node, tx_a) = senders.borrow_mut().remove(0);
        assert_eq!(node, "a");
        tx_a.send(true).unwrap();
        draw(window, &mut app);
        assert_eq!(
            *asked.borrow(),
            ["a", "c"],
            "removed tab must be skipped and the next one asked"
        );
        assert_eq!(direct_children(window, &mut app, "tabs"), ["c"]);

        let (node, tx_c) = senders.borrow_mut().remove(0);
        assert_eq!(node, "c");
        tx_c.send(true).unwrap();
        draw(window, &mut app);
        assert!(direct_children(window, &mut app, "tabs").is_empty());
    }
}

#[gpui::test]
fn item_tabs_offer_only_close_tab_and_ask_model_with_clicked_key(cx: &mut TestAppContext) {
    let closed = Rc::new(RefCell::new(Vec::<SharedString>::new()));
    let closed_model = closed.clone();
    cx.update(|cx| {
        yard_ui::init(cx);
        bind_default_keys(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        register_cards(cx, &ext);
        let model = cx.new(|_| DocItems {
            keys: vec!["ada".into(), "bob".into(), "cy".into()],
            closed: closed_model,
        });
        ext.provide_window(cx, model);
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.item_tabs::<DocItems>(cx, "tabs");
        ext.place(cx, "tpl", "tour.card", "tabs", "children");
    });
    let window = open_window(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    assert_eq!(
        visual.update(|window, cx| selected_tab(window, cx, "tabs").map(|node| node.to_string())),
        Some("tpl@ada".to_owned())
    );

    let expected_shortcut = live_close_tab_shortcut(&mut visual);
    right_click_tab(window, cx, &mut visual, "tpl@bob");
    let rows = open_menu_rows(&mut visual);
    assert_eq!(
        rows.len(),
        1,
        "item tabs must offer only Close Tab: {rows:?}"
    );
    assert_eq!(rows[0].role, Role::MenuItem);
    assert_eq!(rows[0].label, "Close Tab");
    assert!(!rows[0].disabled);
    assert_eq!(
        rows[0].shortcut.as_deref(),
        Some(expected_shortcut.as_str())
    );
    assert_eq!(
        visual.update(|window, cx| selected_tab(window, cx, "tabs").map(|node| node.to_string())),
        Some("tpl@ada".to_owned()),
        "right-clicking an item tab must not select it"
    );

    click_menu_entry(window, cx, &mut visual, "Close Tab");
    assert_eq!(*closed.borrow(), [SharedString::from("bob")]);
    assert!(visual.debug_bounds("TAB-tpl@bob").is_none());
    assert_eq!(
        visual.update(|window, cx| selected_tab(window, cx, "tabs").map(|node| node.to_string())),
        Some("tpl@ada".to_owned())
    );
}

fn tab_has_focus_ring(visual: &mut VisualTestContext, node: &str) -> bool {
    let tab = bounds(visual, selector(format!("TAB-{node}")));
    visual.update(|window, cx| {
        let color = yard_ui::palette(cx).border_focused;
        let scale = window.scale_factor();
        window.painted_quads().iter().any(|quad| {
            if quad.border_color != color || quad.border_widths.top.as_f32() == 0. {
                return false;
            }
            let ring = quad.bounds.map(|edge| px(edge.as_f32() / scale));
            (ring.left() - tab.left()).abs() <= px(2.)
                && (ring.right() - tab.right()).abs() <= px(2.)
                && (ring.top() - tab.top()).abs() <= px(2.)
                && (ring.bottom() - tab.bottom()).abs() <= px(2.)
        })
    })
}

#[gpui::test]
fn shift_f10_on_focused_tab_opens_menu_and_escape_restores_focus(cx: &mut TestAppContext) {
    let window = setup_five_tabs(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    let card = bounds(&mut visual, "CARD-t1").center();
    visual.simulate_click(card, Default::default());
    draw(window, cx);

    let mut reached = false;
    for _ in 0..8 {
        press_key(&mut visual, "tab");
        draw(window, cx);
        if tab_has_focus_ring(&mut visual, "t1") {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab must reach the selected tab header");
    press_key(&mut visual, "right");
    draw(window, cx);
    assert!(
        tab_has_focus_ring(&mut visual, "t2"),
        "Right arrow must move roving focus to t2"
    );
    let focused_tab = visual
        .update(|window, cx| window.focused(cx))
        .expect("tab t2 focus handle");
    assert_eq!(
        visual.update(|window, cx| selected_tab(window, cx, "tabs")),
        Some(id("t2")),
        "Right arrow must select the tab it reaches"
    );

    let expected_shortcut = live_close_tab_shortcut(&mut visual);
    press_key(&mut visual, "shift-f10");
    draw(window, cx);
    let rows = open_menu_rows(&mut visual);
    assert_layout_menu_shape(&rows);
    assert_eq!(
        rows[0].shortcut.as_deref(),
        Some(expected_shortcut.as_str())
    );
    assert_eq!(
        visual.update(|window, cx| selected_tab(window, cx, "tabs")),
        Some(id("t2")),
        "opening the menu leaves the selection as it was"
    );

    press_key(&mut visual, "escape");
    draw(window, cx);
    assert!(visual.update(|window, cx| Menu::a11y_nodes(window, cx).is_none()));
    assert_eq!(
        visual.update(|window, cx| window.focused(cx)),
        Some(focused_tab),
        "escape must return focus to the tab that opened the menu"
    );
}
