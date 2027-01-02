//! Contract tests for `c5-tab-moves` (part 1: tab selection history).

use gpui::{
    AnyWindowHandle, App, AppContext, Context, FocusHandle, InteractiveElement, IntoElement,
    MouseButton, Render, Role, SharedString, StatefulInteractiveElement, Styled, TestAppContext,
    VisualTestContext, Window, WindowHandle, WindowOptions, div, px, size,
};
use serde_json::json;
use std::{
    cell::RefCell,
    collections::BTreeMap,
    fs,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};
use yard_layout::NodeId;
use yard_shell::{
    self as shell, Bars, ClosePage, Emptiable, Extension, ItemTabs, Items, Page, SelectNextTab,
    Shell, open_pages, page_is_visible,
};
use yard_test::press_key;

#[cfg(target_os = "macos")]
const CLOSE_KEY: &str = "cmd-w";
#[cfg(not(target_os = "macos"))]
const CLOSE_KEY: &str = "ctrl-w";

type Cards = Rc<RefCell<BTreeMap<String, gpui::WeakEntity<Card>>>>;

struct Card {
    node: String,
    empty: bool,
    focus: FocusHandle,
}

impl Emptiable for Card {
    fn is_empty(&self, _: &App) -> bool {
        self.empty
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

struct Names {
    names: Vec<SharedString>,
}

impl Items for Names {
    fn items(&self) -> Vec<SharedString> {
        self.names.clone()
    }
}

impl ItemTabs for Names {
    fn close_item(&mut self, key: &SharedString, _: &mut Window, cx: &mut Context<Self>) {
        self.names.retain(|name| name != key);
        cx.notify();
    }

    fn new_item(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.names.push(SharedString::from("new"));
        cx.notify();
    }
}

struct RootPane(FocusHandle);

impl Render for RootPane {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("root-pane")
            .debug_selector(|| "ROOT-PANE".to_string())
            .role(Role::Group)
            .track_focus(&self.0)
            .size_full()
    }
}

struct PagePane {
    id: &'static str,
    focus: FocusHandle,
}

impl Render for PagePane {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let id = self.id;
        div()
            .id(SharedString::from(format!("page-pane-{id}")))
            .debug_selector(move || format!("page-{id}"))
            .role(Role::Group)
            .track_focus(&self.focus)
            .size_full()
    }
}

fn id(value: &str) -> NodeId {
    NodeId::parse(value).unwrap()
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
    let open = cx.update(|cx| cx.open_window(WindowOptions::default(), shell::new_shell));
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
    cx.simulate_window_resize(window.into(), size(px(1000.), px(700.)));
    draw(window, cx);
    window
}

fn setup_tabs(cx: &mut TestAppContext, with_park: bool) -> (Extension, Cards) {
    let cards = Cards::default();
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        shell::bind_default_keys(cx);
        shell::configure_bars(cx, Bars::default());
        let ext = Extension::new(cx, "tour").unwrap();
        let created = cards.clone();
        ext.register(cx, "tour.card", &[], move |node, _, _, cx| {
            let focus = cx.focus_handle().tab_stop(true);
            let card = cx.new(|_| Card {
                node: node.to_string(),
                empty: false,
                focus,
            });
            created
                .borrow_mut()
                .insert(node.to_string(), card.downgrade());
            card.into()
        });
        ext.register_empty::<Card>(cx, "tour.card");
        if with_park {
            ext.place_root(cx, "root", "yard.row");
            ext.place(cx, "tabs", "yard.tabs", "root", "children");
            ext.place(cx, "park", "yard.tabs", "root", "children");
            ext.place(cx, "p1", "tour.card", "park", "children");
        } else {
            ext.place_root(cx, "tabs", "yard.tabs");
        }
        for node in ["a", "b", "c", "d"] {
            ext.place(cx, node, "tour.card", "tabs", "children");
        }
        ext
    });
    (ext, cards)
}

fn setup_pages(cx: &mut TestAppContext) -> Extension {
    cx.update(|cx| {
        yard_ui::init(cx);
        shell::bind_default_keys(cx);
        shell::configure_bars(cx, Bars::default());
        let ext = Extension::new(cx, "tour").unwrap();
        ext.register(cx, "tour.root", &[], |_, _, _, cx| {
            let focus = cx.focus_handle().tab_stop(true);
            cx.new(|_| RootPane(focus)).into()
        });
        ext.place_root(cx, "root", "tour.root");
        for (page, title) in [("a", "A"), ("x", "X"), ("b", "B"), ("c", "C")] {
            ext.register_page(cx, Page::new(page).title(title), move |_, cx| {
                let focus = cx.focus_handle().tab_stop(true);
                cx.new(|_| PagePane { id: page, focus }).into()
            });
        }
        ext
    })
}

fn click(
    visual: &mut VisualTestContext,
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    selector: &'static str,
) {
    let at = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"))
        .center();
    visual.simulate_click(at, Default::default());
    draw(window, cx);
}

fn click_close_tab(
    visual: &mut VisualTestContext,
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    tab_selector: &'static str,
    close_selector: &'static str,
) {
    let tab = visual
        .debug_bounds(tab_selector)
        .unwrap_or_else(|| panic!("missing {tab_selector}"))
        .center();
    visual.simulate_mouse_move(tab, None, Default::default());
    draw(window, cx);
    let close = visual
        .debug_bounds(close_selector)
        .unwrap_or_else(|| panic!("missing {close_selector}"))
        .center();
    visual.simulate_click(close, Default::default());
    draw(window, cx);
}

fn middle_click(
    visual: &mut VisualTestContext,
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    selector: &'static str,
) {
    let at = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"))
        .center();
    visual.simulate_mouse_down(at, MouseButton::Middle, Default::default());
    visual.simulate_mouse_up(at, MouseButton::Middle, Default::default());
    draw(window, cx);
}

fn set_empty(cx: &mut TestAppContext, cards: &Cards, node: &str, empty: bool) {
    cx.update(|cx| {
        cards
            .borrow()
            .get(node)
            .and_then(|weak| weak.upgrade())
            .expect("node has a view")
            .update(cx, |card, cx| {
                card.empty = empty;
                cx.notify();
            });
    });
}

fn selected(window: WindowHandle<Shell>, cx: &mut TestAppContext, tabs: &str) -> Option<NodeId> {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| shell::selected_tab(window, cx, tabs))
        .unwrap()
}

fn select_history_a_d_c(
    visual: &mut VisualTestContext,
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
) {
    assert_eq!(selected(window, cx, "tabs"), Some(id("a")));
    click(visual, window, cx, "TAB-d");
    click(visual, window, cx, "TAB-c");
    assert_eq!(selected(window, cx, "tabs"), Some(id("c")));
}

fn shown_page(window: WindowHandle<Shell>, cx: &mut TestAppContext) -> Option<&'static str> {
    ["a", "x", "b", "c"].into_iter().find(|page| {
        cx.update(|cx| {
            AnyWindowHandle::from(window)
                .update(cx, |_, w, cx| page_is_visible(w, cx, page))
                .unwrap()
        })
    })
}

fn open_page(ext: &Extension, window: WindowHandle<Shell>, cx: &mut TestAppContext, page: &str) {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| ext.open_page(window, cx, page))
        .unwrap();
    draw(window, cx);
}

fn close_page_api(
    ext: &Extension,
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    page: &str,
) {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| ext.close_page(window, cx, page))
        .unwrap();
    draw(window, cx);
}

fn temp_state_file(tag: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let _ = (tag, COUNTER.fetch_add(1, Ordering::Relaxed));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.json");
    (dir, path)
}

#[gpui::test]
fn close_selects_most_recently_selected_then_older(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let (_ext, _cards) = setup_tabs(&mut app, false);
    let window = open_window(&mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);

    select_history_a_d_c(&mut visual, window, &mut app);
    click_close_tab(&mut visual, window, &mut app, "TAB-c", "CLOSE-c");
    assert_eq!(
        selected(window, &mut app, "tabs"),
        Some(id("d")),
        "closing c must return to d, not first tab a"
    );
    middle_click(&mut visual, window, &mut app, "TAB-d");
    assert_eq!(selected(window, &mut app, "tabs"), Some(id("a")));
}

#[gpui::test]
fn hide_selects_most_recently_selected_then_older(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let (ext, _cards) = setup_tabs(&mut app, false);
    let window = open_window(&mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);

    select_history_a_d_c(&mut visual, window, &mut app);
    visual.update(|window, cx| ext.set_hidden(window, cx, "c", true));
    draw(window, &mut app);
    assert_eq!(
        selected(window, &mut app, "tabs"),
        Some(id("d")),
        "hiding c must return to d, not first tab a"
    );
    visual.update(|window, cx| ext.set_hidden(window, cx, "d", true));
    draw(window, &mut app);
    assert_eq!(selected(window, &mut app, "tabs"), Some(id("a")));
}

#[gpui::test]
fn emptying_selects_most_recently_selected_then_older(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let (_ext, cards) = setup_tabs(&mut app, false);
    let window = open_window(&mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);

    select_history_a_d_c(&mut visual, window, &mut app);
    set_empty(&mut app, &cards, "c", true);
    draw(window, &mut app);
    assert_eq!(
        selected(window, &mut app, "tabs"),
        Some(id("d")),
        "emptying c must return to d, not first tab a"
    );
    set_empty(&mut app, &cards, "d", true);
    draw(window, &mut app);
    assert_eq!(selected(window, &mut app, "tabs"), Some(id("a")));
}

#[gpui::test]
fn move_to_another_container_selects_most_recently_selected_then_older(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let (ext, _cards) = setup_tabs(&mut app, true);
    let window = open_window(&mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);

    select_history_a_d_c(&mut visual, window, &mut app);
    visual.update(|window, cx| ext.move_node(window, cx, "c", "park", "children", usize::MAX));
    draw(window, &mut app);
    assert_eq!(
        selected(window, &mut app, "tabs"),
        Some(id("d")),
        "moving c away must return to d, not first tab a"
    );
    visual.update(|window, cx| ext.move_node(window, cx, "d", "park", "children", usize::MAX));
    draw(window, &mut app);
    assert_eq!(selected(window, &mut app, "tabs"), Some(id("a")));
}

#[gpui::test]
fn item_model_removal_selects_most_recently_selected_then_older(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let model = app.update(|cx| {
        yard_ui::init(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        let model = cx.new(|_| Names {
            names: ["a", "b", "c", "d"].into_iter().map(Into::into).collect(),
        });
        ext.provide_window(cx, model.clone());
        ext.register(cx, "tour.card", &[], |node, _, _, cx| {
            let focus = cx.focus_handle().tab_stop(true);
            cx.new(|_| Card {
                node: node.to_string(),
                empty: false,
                focus,
            })
            .into()
        });
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.item_tabs::<Names>(cx, "tabs");
        ext.place(cx, "name", "tour.card", "tabs", "children");
        model
    });
    let window = open_window(&mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);

    assert_eq!(
        selected(window, &mut app, "tabs").map(|node| node.to_string()),
        Some("name@a".to_string())
    );
    click(&mut visual, window, &mut app, "TAB-name@d");
    click(&mut visual, window, &mut app, "TAB-name@c");
    assert_eq!(
        selected(window, &mut app, "tabs").map(|node| node.to_string()),
        Some("name@c".to_string())
    );

    app.update(|cx| {
        model.update(cx, |names, cx| {
            names.names.retain(|name| name.as_str() != "c");
            cx.notify();
        });
    });
    draw(window, &mut app);
    assert_eq!(
        selected(window, &mut app, "tabs").map(|node| node.to_string()),
        Some("name@d".to_string()),
        "removing item c must return to d, not first tab a"
    );
    app.update(|cx| {
        model.update(cx, |names, cx| {
            names.names.retain(|name| name.as_str() != "d");
            cx.notify();
        });
    });
    draw(window, &mut app);
    assert_eq!(
        selected(window, &mut app, "tabs").map(|node| node.to_string()),
        Some("name@a".to_string())
    );
}

#[gpui::test]
fn unshown_new_item_is_not_remembered_when_it_later_gets_content(cx: &mut TestAppContext) {
    struct EmptyNewNames {
        names: Vec<SharedString>,
    }

    impl Items for EmptyNewNames {
        fn items(&self) -> Vec<SharedString> {
            self.names.clone()
        }
    }

    impl ItemTabs for EmptyNewNames {
        fn close_item(&mut self, key: &SharedString, _: &mut Window, cx: &mut Context<Self>) {
            self.names.retain(|name| name != key);
            cx.notify();
        }

        fn new_item(&mut self, _: &mut Window, cx: &mut Context<Self>) {
            self.names.push(SharedString::from("c"));
            cx.notify();
        }
    }

    let cards = Cards::default();
    let mut app = cx.new_app();
    app.update(|cx| {
        yard_ui::init(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        let model = cx.new(|_| EmptyNewNames {
            names: ["a", "b"].into_iter().map(Into::into).collect(),
        });
        ext.provide_window(cx, model);
        let created = cards.clone();
        ext.register(cx, "tour.card", &[], move |node, _, _, cx| {
            let focus = cx.focus_handle().tab_stop(true);
            let card = cx.new(|_| Card {
                node: node.to_string(),
                // The new item `c` starts empty before layout ever shows a tab for it.
                empty: node.as_str() == "name@c",
                focus,
            });
            created
                .borrow_mut()
                .insert(node.to_string(), card.downgrade());
            card.into()
        });
        ext.register_empty::<Card>(cx, "tour.card");
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.item_tabs::<EmptyNewNames>(cx, "tabs");
        ext.place(cx, "name", "tour.card", "tabs", "children");
    });
    let window = open_window(&mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);

    // Use `a`, then `b`, establishing history [name@a, name@b].
    assert_eq!(
        selected(window, &mut app, "tabs").map(|node| node.to_string()),
        Some("name@a".to_string())
    );
    click(&mut visual, window, &mut app, "TAB-name@b");
    assert_eq!(
        selected(window, &mut app, "tabs").map(|node| node.to_string()),
        Some("name@b".to_string())
    );

    // Click `+` to add `name@c` while its view reports itself empty from the start.
    let new_button = visual.debug_bounds("NEW-tabs").unwrap().center();
    visual.simulate_click(new_button, Default::default());
    draw(window, &mut app);
    assert!(
        visual.debug_bounds("TAB-name@c").is_none(),
        "empty new item c must have no tab"
    );
    assert_eq!(
        selected(window, &mut app, "tabs").map(|node| node.to_string()),
        Some("name@b".to_string())
    );

    // Once `name@c` gains content it appears, without jumping ahead of `name@a`.
    set_empty(&mut app, &cards, "name@c", false);
    draw(window, &mut app);
    assert!(visual.debug_bounds("TAB-name@c").is_some());
    assert_eq!(
        selected(window, &mut app, "tabs").map(|node| node.to_string()),
        Some("name@b".to_string())
    );

    click_close_tab(&mut visual, window, &mut app, "TAB-name@b", "CLOSE-name@b");
    assert_eq!(
        selected(window, &mut app, "tabs").map(|node| node.to_string()),
        Some("name@a".to_string()),
        "closing b must select a, not unshown empty item c"
    );
}

#[gpui::test]
fn extension_remove_selects_most_recently_selected_then_older(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let (ext, _cards) = setup_tabs(&mut app, false);
    let window = open_window(&mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);

    select_history_a_d_c(&mut visual, window, &mut app);
    visual.update(|window, cx| ext.remove(window, cx, "c"));
    draw(window, &mut app);
    assert_eq!(
        selected(window, &mut app, "tabs"),
        Some(id("d")),
        "removing c via Extension::remove must return to d, not first tab a"
    );
    visual.update(|window, cx| ext.remove(window, cx, "d"));
    draw(window, &mut app);
    assert_eq!(selected(window, &mut app, "tabs"), Some(id("a")));
}

#[gpui::test]
fn next_key_press_before_new_frame_acts_on_next_selected_tab(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let (ext, _cards) = setup_tabs(&mut app, false);
    let window = open_window(&mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);

    // Clicking TAB-c selects c (with history [a, d, c]) and leaves focus on `tabs`.
    select_history_a_d_c(&mut visual, window, &mut app);
    // Remove c and dispatch SelectNextTab before any new frame draws.
    visual.update(|window, cx| ext.remove(window, cx, "c"));
    visual.dispatch_action(SelectNextTab);
    draw(window, &mut app);
    // Next shown tab after removing c is d; SelectNextTab on [a, b, d] wraps from d to a.
    // If it acted on first tab a instead, it would have stepped to b.
    assert_eq!(
        selected(window, &mut app, "tabs"),
        Some(id("a")),
        "SelectNextTab before draw must step from d to a, not from a to b"
    );
}

#[gpui::test]
fn without_history_saved_selection_falls_back_left_then_right(cx: &mut TestAppContext) {
    // Left neighbour: saved selection is `c` in [a, b, c, d]. No prior clicks.
    {
        let (_dir, state_file) = temp_state_file("left");
        fs::write(
            &state_file,
            json!({
                "version": 1,
                "windows": [{
                    "tabs": {"component": "yard.tabs", "state": {"selected": "c"}}
                }]
            })
            .to_string(),
        )
        .unwrap();
        let mut app = cx.new_app();
        let (_ext, _cards) = setup_tabs(&mut app, false);
        app.update(|cx| shell::set_state_file(cx, state_file));
        let window = open_window(&mut app);
        let mut visual = VisualTestContext::from_window(window.into(), &app);
        assert_eq!(selected(window, &mut app, "tabs"), Some(id("c")));

        click_close_tab(&mut visual, window, &mut app, "TAB-c", "CLOSE-c");
        assert_eq!(
            selected(window, &mut app, "tabs"),
            Some(id("b")),
            "with no history, closing c must select its left neighbour b, not a"
        );
    }

    // Right neighbour: saved selection is `b` in [a (hidden), b, c, d]. No prior clicks.
    {
        let (_dir, state_file) = temp_state_file("right");
        fs::write(
            &state_file,
            json!({
                "version": 1,
                "windows": [{
                    "tabs": {"component": "yard.tabs", "state": {"selected": "b"}}
                }]
            })
            .to_string(),
        )
        .unwrap();
        let mut app = cx.new_app();
        let (ext, _cards) = setup_tabs(&mut app, false);
        app.update(|cx| {
            ext.hide_at_start(cx, "a");
            shell::set_state_file(cx, state_file);
        });
        let window = open_window(&mut app);
        let mut visual = VisualTestContext::from_window(window.into(), &app);
        assert_eq!(selected(window, &mut app, "tabs"), Some(id("b")));

        click_close_tab(&mut visual, window, &mut app, "TAB-b", "CLOSE-b");
        assert_eq!(
            selected(window, &mut app, "tabs"),
            Some(id("c")),
            "with no history and no left neighbour, closing b must select right neighbour c"
        );
    }
}

#[gpui::test]
fn closing_unselected_tab_keeps_selection_and_drops_it_from_history(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let (_ext, _cards) = setup_tabs(&mut app, false);
    let window = open_window(&mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);

    // Choose b (not first tab a) so history is [a, b, d, c].
    click(&mut visual, window, &mut app, "TAB-b");
    click(&mut visual, window, &mut app, "TAB-d");
    click(&mut visual, window, &mut app, "TAB-c");
    assert_eq!(selected(window, &mut app, "tabs"), Some(id("c")));

    // Closing unselected d keeps c selected and removes d from history.
    middle_click(&mut visual, window, &mut app, "TAB-d");
    assert_eq!(selected(window, &mut app, "tabs"), Some(id("c")));

    // Closing c selects b (not first tab a).
    click_close_tab(&mut visual, window, &mut app, "TAB-c", "CLOSE-c");
    assert_eq!(
        selected(window, &mut app, "tabs"),
        Some(id("b")),
        "after closing unselected d, closing c must return to b"
    );
}

#[gpui::test]
fn removed_and_readded_tab_is_not_remembered_from_before(cx: &mut TestAppContext) {
    // Remove and re-add.
    {
        let mut app = cx.new_app();
        let (ext, _cards) = setup_tabs(&mut app, false);
        let window = open_window(&mut app);
        let mut visual = VisualTestContext::from_window(window.into(), &app);

        click(&mut visual, window, &mut app, "TAB-b");
        click(&mut visual, window, &mut app, "TAB-d");
        click(&mut visual, window, &mut app, "TAB-c");
        visual.update(|window, cx| ext.remove(window, cx, "d"));
        draw(window, &mut app);
        assert_eq!(selected(window, &mut app, "tabs"), Some(id("c")));

        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                ext.add(window, cx, "d", "tour.card", "tabs", "children");
            })
            .unwrap();
        draw(window, &mut app);
        assert_eq!(selected(window, &mut app, "tabs"), Some(id("c")));

        click_close_tab(&mut visual, window, &mut app, "TAB-c", "CLOSE-c");
        assert_eq!(
            selected(window, &mut app, "tabs"),
            Some(id("b")),
            "re-added d must not be remembered from before its removal"
        );
    }

    // Hide and show.
    {
        let mut app = cx.new_app();
        let (ext, _cards) = setup_tabs(&mut app, false);
        let window = open_window(&mut app);
        let mut visual = VisualTestContext::from_window(window.into(), &app);

        click(&mut visual, window, &mut app, "TAB-b");
        click(&mut visual, window, &mut app, "TAB-d");
        click(&mut visual, window, &mut app, "TAB-c");
        visual.update(|window, cx| ext.set_hidden(window, cx, "d", true));
        draw(window, &mut app);
        visual.update(|window, cx| ext.set_hidden(window, cx, "d", false));
        draw(window, &mut app);

        click_close_tab(&mut visual, window, &mut app, "TAB-c", "CLOSE-c");
        assert_eq!(
            selected(window, &mut app, "tabs"),
            Some(id("b")),
            "hidden and shown d must not be remembered from before it left the strip"
        );
    }
}

// Protection test: already passes today.
#[gpui::test]
fn startup_without_saved_selection_and_reset_select_first_with_content(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let cards = Cards::default();
    let ext = app.update(|cx| {
        yard_ui::init(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        let created = cards.clone();
        ext.register(cx, "tour.card", &[], move |node, _, _, cx| {
            let focus = cx.focus_handle().tab_stop(true);
            let card = cx.new(|_| Card {
                node: node.to_string(),
                empty: node.as_str() == "a",
                focus,
            });
            created
                .borrow_mut()
                .insert(node.to_string(), card.downgrade());
            card.into()
        });
        ext.register_empty::<Card>(cx, "tour.card");
        ext.place_root(cx, "tabs", "yard.tabs");
        for node in ["a", "b", "c", "d"] {
            ext.place(cx, node, "tour.card", "tabs", "children");
        }
        ext
    });
    let window = open_window(&mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);

    assert_eq!(selected(window, &mut app, "tabs"), Some(id("b")));
    click(&mut visual, window, &mut app, "TAB-c");
    assert_eq!(selected(window, &mut app, "tabs"), Some(id("c")));
    // Make a user-layer change so reset_layout discards a non-empty user layer.
    visual.update(|window, cx| ext.set_hidden(window, cx, "d", true));
    draw(window, &mut app);

    set_empty(&mut app, &cards, "a", false);
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| ext.reset_layout(window, cx))
        .unwrap();
    draw(window, &mut app);
    assert_eq!(selected(window, &mut app, "tabs"), Some(id("a")));
}

fn activate(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    window
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn two_windows_have_independent_tab_histories(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let (_ext, _cards) = setup_tabs(&mut app, false);
    let w1 = open_window(&mut app);
    let w2 = open_window(&mut app);
    let mut v1 = VisualTestContext::from_window(w1.into(), &app);
    let mut v2 = VisualTestContext::from_window(w2.into(), &app);

    // Window 1 history: [a, b, d, c] -> closing c should select d.
    activate(w1, &mut app);
    click(&mut v1, w1, &mut app, "TAB-b");
    click(&mut v1, w1, &mut app, "TAB-d");
    click(&mut v1, w1, &mut app, "TAB-c");
    assert_eq!(selected(w1, &mut app, "tabs"), Some(id("c")));

    // Window 2 history: [a, c, b, d] -> closing d should select b.
    activate(w2, &mut app);
    click(&mut v2, w2, &mut app, "TAB-c");
    click(&mut v2, w2, &mut app, "TAB-b");
    click(&mut v2, w2, &mut app, "TAB-d");
    assert_eq!(selected(w2, &mut app, "tabs"), Some(id("d")));

    activate(w1, &mut app);
    assert_eq!(selected(w1, &mut app, "tabs"), Some(id("c")));
    click_close_tab(&mut v1, w1, &mut app, "TAB-c", "CLOSE-c");
    assert_eq!(
        selected(w1, &mut app, "tabs"),
        Some(id("d")),
        "window 1 must select d from its own history"
    );

    activate(w2, &mut app);
    assert_eq!(selected(w2, &mut app, "tabs"), Some(id("d")));
    click_close_tab(&mut v2, w2, &mut app, "TAB-d", "CLOSE-d");
    assert_eq!(
        selected(w2, &mut app, "tabs"),
        Some(id("b")),
        "window 2 must select b from its own history"
    );
}

#[gpui::test]
fn pages_history_across_multiple_closes_via_api_button_and_key(cx: &mut TestAppContext) {
    for mode in ["api", "button", "key"] {
        let mut app = cx.new_app();
        let ext = setup_pages(&mut app);
        let window = open_window(&mut app);
        let mut visual = VisualTestContext::from_window(window.into(), &app);

        for page in ["a", "x", "b", "c"] {
            open_page(&ext, window, &mut app, page);
        }
        assert_eq!(
            visual.update(|window, cx| open_pages(window, cx)),
            ["a", "x", "b", "c"]
        );

        click(&mut visual, window, &mut app, "page-tab:a");
        click(&mut visual, window, &mut app, "page-tab:b");
        click(&mut visual, window, &mut app, "page-tab:c");
        assert_eq!(shown_page(window, &mut app), Some("c"));

        let close_selected = |mode: &str,
                              page: &'static str,
                              close_sel: &'static str,
                              visual: &mut VisualTestContext,
                              app: &mut TestAppContext| {
            match mode {
                "api" => close_page_api(&ext, window, app, page),
                "button" => click(visual, window, app, close_sel),
                "key" => {
                    press_key(visual, CLOSE_KEY);
                    draw(window, app);
                }
                _ => unreachable!(),
            }
        };

        close_selected(mode, "c", "page-tab-close:c", &mut visual, &mut app);
        assert_eq!(
            shown_page(window, &mut app),
            Some("b"),
            "{mode}: after closing c"
        );

        close_selected(mode, "b", "page-tab-close:b", &mut visual, &mut app);
        assert_eq!(
            shown_page(window, &mut app),
            Some("a"),
            "{mode}: after closing c then b, a must show, not x"
        );

        close_selected(mode, "a", "page-tab-close:a", &mut visual, &mut app);
        assert_eq!(
            shown_page(window, &mut app),
            Some("x"),
            "{mode}: after closing a"
        );

        close_selected(mode, "x", "page-tab-close:x", &mut visual, &mut app);
        assert_eq!(
            shown_page(window, &mut app),
            None,
            "{mode}: root shows after closing all"
        );
        assert!(
            visual.debug_bounds("ROOT-PANE").is_some(),
            "{mode}: root drawn"
        );
        assert!(
            visual.debug_bounds("page-tabs").is_none(),
            "{mode}: page strip gone"
        );
        assert!(
            visual.debug_bounds("window-title").is_some(),
            "{mode}: window title shown"
        );
    }
}

#[gpui::test]
fn pages_close_key_action_matches_history_and_two_windows_have_own_page_history(
    cx: &mut TestAppContext,
) {
    let mut app = cx.new_app();
    let ext = setup_pages(&mut app);
    let w1 = open_window(&mut app);
    let w2 = open_window(&mut app);
    let mut v1 = VisualTestContext::from_window(w1.into(), &app);
    let mut v2 = VisualTestContext::from_window(w2.into(), &app);

    for page in ["a", "x", "b", "c"] {
        open_page(&ext, w1, &mut app, page);
        open_page(&ext, w2, &mut app, page);
    }

    // Window 1: a, b, c -> closing c gives b, closing b gives a.
    click(&mut v1, w1, &mut app, "page-tab:a");
    click(&mut v1, w1, &mut app, "page-tab:b");
    click(&mut v1, w1, &mut app, "page-tab:c");

    // Window 2: x, a, c -> closing c gives a, closing a gives x.
    click(&mut v2, w2, &mut app, "page-tab:x");
    click(&mut v2, w2, &mut app, "page-tab:a");
    click(&mut v2, w2, &mut app, "page-tab:c");

    v1.dispatch_action(ClosePage);
    draw(w1, &mut app);
    assert_eq!(shown_page(w1, &mut app), Some("b"));
    v1.dispatch_action(ClosePage);
    draw(w1, &mut app);
    assert_eq!(shown_page(w1, &mut app), Some("a"));

    v2.dispatch_action(ClosePage);
    draw(w2, &mut app);
    assert_eq!(shown_page(w2, &mut app), Some("a"));
    v2.dispatch_action(ClosePage);
    draw(w2, &mut app);
    assert_eq!(shown_page(w2, &mut app), Some("x"));
}

#[gpui::test]
fn pages_closing_unselected_drops_it_from_history(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let ext = setup_pages(&mut app);
    let window = open_window(&mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);

    for page in ["a", "x", "b", "c"] {
        open_page(&ext, window, &mut app, page);
    }
    click(&mut visual, window, &mut app, "page-tab:a");
    click(&mut visual, window, &mut app, "page-tab:b");
    click(&mut visual, window, &mut app, "page-tab:c");

    close_page_api(&ext, window, &mut app, "b");
    assert_eq!(shown_page(window, &mut app), Some("c"));

    close_page_api(&ext, window, &mut app, "c");
    assert_eq!(
        shown_page(window, &mut app),
        Some("a"),
        "after closing unselected b, closing c must return to a, not x"
    );
}
