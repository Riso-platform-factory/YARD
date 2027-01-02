#[allow(dead_code)]
#[path = "../../yard_ui/tests/support/a11y.rs"]
mod a11y;

use gpui::{
    AnyWindowHandle, App, AppContext, Context, Entity, FocusHandle, Global, InteractiveElement,
    IntoElement, ParentElement, Render, Role, SharedString, Styled, TestAppContext,
    VisualTestContext, Window, WindowHandle, WindowId, WindowOptions, div, px, size,
};
use std::collections::BTreeMap;
use yard_shell::{
    CloseTab, Extension, NodeState, Page, PageBars, ReopenClosedTab, Shell, Tab, Tabs, Titled,
    is_window_edited, new_shell, selected_tab,
};

struct DocView {
    title: SharedString,
    edited: bool,
    focus: FocusHandle,
}

impl Render for DocView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .track_focus(&self.focus)
            .child(self.title.clone())
    }
}

impl Titled for DocView {
    fn title(&self, _: &App) -> SharedString {
        self.title.clone()
    }

    fn edited(&self, _: &App) -> bool {
        self.edited
    }
}

impl NodeState for DocView {
    fn save_state(&self, _: &App) -> serde_json::Value {
        serde_json::json!({ "edited": self.edited })
    }

    fn restore_state(&mut self, state: serde_json::Value, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(edited) = state.get("edited").and_then(serde_json::Value::as_bool) {
            self.edited = edited;
            cx.notify();
        }
    }
}

struct GroupView {
    title: SharedString,
    edited: bool,
    slots: yard_shell::Slots,
}

impl Render for GroupView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().children(self.slots.views("children"))
    }
}

impl Titled for GroupView {
    fn title(&self, _: &App) -> SharedString {
        self.title.clone()
    }

    fn edited(&self, _: &App) -> bool {
        self.edited
    }
}

struct DefaultEditedView {
    title: SharedString,
}

impl Render for DefaultEditedView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.title.clone())
    }
}

impl Titled for DefaultEditedView {
    fn title(&self, _: &App) -> SharedString {
        self.title.clone()
    }
}

struct PlainView;

impl Render for PlainView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

#[derive(Default)]
struct ViewHandles {
    docs: BTreeMap<(WindowId, String), Entity<DocView>>,
    groups: BTreeMap<(WindowId, String), Entity<GroupView>>,
    pages: BTreeMap<(WindowId, String), Entity<DocView>>,
}

impl Global for ViewHandles {}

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
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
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
    app.simulate_window_resize(window.into(), size(px(1000.), px(700.)));
    draw(window, app);
    window
}

fn notify_doc_edited(
    app: &mut TestAppContext,
    window: WindowHandle<Shell>,
    node: &str,
    edited: bool,
) {
    let window_id = AnyWindowHandle::from(window).window_id();
    app.update(|cx| {
        let view = cx
            .global::<ViewHandles>()
            .docs
            .get(&(window_id, node.to_owned()))
            .unwrap_or_else(|| panic!("missing doc view for {node}"))
            .clone();
        view.update(cx, |doc, cx| {
            doc.edited = edited;
            cx.notify();
        });
    });
    app.run_until_parked();
}

fn set_doc_edited(app: &mut TestAppContext, window: WindowHandle<Shell>, node: &str, edited: bool) {
    notify_doc_edited(app, window, node, edited);
    draw(window, app);
}

fn set_group_edited(
    app: &mut TestAppContext,
    window: WindowHandle<Shell>,
    node: &str,
    edited: bool,
) {
    let window_id = AnyWindowHandle::from(window).window_id();
    app.update(|cx| {
        let view = cx
            .global::<ViewHandles>()
            .groups
            .get(&(window_id, node.to_owned()))
            .unwrap_or_else(|| panic!("missing group view for {node}"))
            .clone();
        view.update(cx, |group, cx| {
            group.edited = edited;
            cx.notify();
        });
    });
    draw(window, app);
}

fn set_page_edited(
    app: &mut TestAppContext,
    window: WindowHandle<Shell>,
    page: &str,
    edited: bool,
) {
    let window_id = AnyWindowHandle::from(window).window_id();
    app.update(|cx| {
        let view = cx
            .global::<ViewHandles>()
            .pages
            .get(&(window_id, page.to_owned()))
            .unwrap_or_else(|| panic!("missing page view for {page}"))
            .clone();
        view.update(cx, |doc, cx| {
            doc.edited = edited;
            cx.notify();
        });
    });
    draw(window, app);
}

fn tab_description(visual: &mut VisualTestContext, label: &str) -> Option<String> {
    let tree = a11y::draw_tree(visual);
    tree.nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Tab && node.label() == Some(label))
        .map(|(_, node)| node.description().map(str::to_owned))
        .unwrap_or_else(|| panic!("missing Role::Tab named {label:?}"))
}

fn title_for(node: &str) -> &'static str {
    match node {
        "alpha" => "Alpha",
        "beta" => "Beta",
        "inner-doc" => "Inner Doc",
        "split-doc" => "Split Doc",
        "group" => "Group",
        "unreg" => "Unregistered",
        "default-titled" => "Default",
        _ => "Document",
    }
}

fn focus_doc(app: &mut TestAppContext, window: WindowHandle<Shell>, node: &str) {
    let window_id = AnyWindowHandle::from(window).window_id();
    AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            let focus = cx
                .global::<ViewHandles>()
                .docs
                .get(&(window_id, node.to_owned()))
                .unwrap_or_else(|| panic!("missing doc view for {node}"))
                .read(cx)
                .focus
                .clone();
            focus.focus(window, cx);
        })
        .unwrap();
}

fn register_doc(cx: &mut App, ext: &Extension) {
    ext.register(cx, "tour.doc", &[], |node, _, window, cx| {
        let window_id = window.window_handle().window_id();
        let node_id = node.to_string();
        let title = title_for(&node_id).into();
        let view = cx.new(|cx| DocView {
            title,
            edited: false,
            focus: cx.focus_handle(),
        });
        cx.default_global::<ViewHandles>()
            .docs
            .insert((window_id, node_id), view.clone());
        view.into()
    });
    ext.register_title::<DocView>(cx, "tour.doc");
    ext.register_state::<DocView>(cx, "tour.doc");
}

fn setup_basic(app: &mut TestAppContext) -> Extension {
    app.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_ui::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
        let ext = Extension::new(cx, "tour").unwrap();
        register_doc(cx, &ext);
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place(cx, "alpha", "tour.doc", "tabs", "children");
        ext.place(cx, "beta", "tour.doc", "tabs", "children");
        ext
    })
}

#[gpui::test]
fn layout_tab_follows_views_edited_after_notify_in_both_directions_and_only_that_tab(
    cx: &mut TestAppContext,
) {
    let mut app = cx.new_app();
    let _ext = setup_basic(&mut app);
    let window = open_window(&mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);

    assert_eq!(
        visual.update(|window, cx| selected_tab(window, cx, "tabs")),
        Some(yard_layout::NodeId::parse("alpha").unwrap()),
        "alpha starts selected and beta starts unselected"
    );
    assert!(visual.debug_bounds("tab-edited:alpha").is_none());
    assert!(visual.debug_bounds("tab-edited:beta").is_none());
    assert_eq!(tab_description(&mut visual, "Alpha"), None);
    assert_eq!(tab_description(&mut visual, "Beta"), None);

    // Selected tab turns edited: check debug bounds before any manual draw.
    notify_doc_edited(&mut app, window, "alpha", true);
    assert!(visual.debug_bounds("tab-edited:alpha").is_some());
    assert!(visual.debug_bounds("tab-edited:beta").is_none());
    assert_eq!(
        tab_description(&mut visual, "Alpha").as_deref(),
        Some("Edited")
    );
    assert_eq!(tab_description(&mut visual, "Beta"), None);

    // Unselected tab turns edited independently: check debug bounds before any manual draw.
    notify_doc_edited(&mut app, window, "beta", true);
    assert!(visual.debug_bounds("tab-edited:alpha").is_some());
    assert!(visual.debug_bounds("tab-edited:beta").is_some());
    assert_eq!(
        tab_description(&mut visual, "Alpha").as_deref(),
        Some("Edited")
    );
    assert_eq!(
        tab_description(&mut visual, "Beta").as_deref(),
        Some("Edited")
    );

    // Turning alpha (selected) clean removes only alpha's mark.
    notify_doc_edited(&mut app, window, "alpha", false);
    assert!(visual.debug_bounds("tab-edited:alpha").is_none());
    assert!(visual.debug_bounds("tab-edited:beta").is_some());
    assert_eq!(tab_description(&mut visual, "Alpha"), None);
    assert_eq!(
        tab_description(&mut visual, "Beta").as_deref(),
        Some("Edited")
    );

    // Turning beta (unselected) clean removes beta's mark too.
    notify_doc_edited(&mut app, window, "beta", false);
    assert!(visual.debug_bounds("tab-edited:alpha").is_none());
    assert!(visual.debug_bounds("tab-edited:beta").is_none());
    assert_eq!(tab_description(&mut visual, "Alpha"), None);
    assert_eq!(tab_description(&mut visual, "Beta"), None);
}

#[gpui::test]
fn page_tab_shows_no_mark_even_when_its_view_is_edited(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let ext = app.update(|cx| {
        yard_ui::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
        let ext = Extension::new(cx, "tour").unwrap();
        register_doc(cx, &ext);
        ext.place_root(cx, "root", "tour.doc");
        ext.register_page(cx, Page::new("doc").title("Document"), |window, cx| {
            let window_id = window.window_handle().window_id();
            let view = cx.new(|cx| DocView {
                title: "Document".into(),
                edited: false,
                focus: cx.focus_handle(),
            });
            cx.default_global::<ViewHandles>()
                .pages
                .insert((window_id, "doc".into()), view.clone());
            view.into()
        });
        ext
    });
    let window = open_window(&mut app);
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| ext.open_page(window, cx, "doc"))
        .unwrap();
    draw(window, &mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);

    assert!(
        visual
            .debug_bounds("tab-edited:yard-tab-page:doc")
            .is_none()
    );
    assert_eq!(tab_description(&mut visual, "Document"), None);

    set_page_edited(&mut app, window, "doc", true);
    assert!(
        visual
            .debug_bounds("tab-edited:yard-tab-page:doc")
            .is_none()
    );
    assert_eq!(tab_description(&mut visual, "Document"), None);

    set_page_edited(&mut app, window, "doc", false);
    assert!(
        visual
            .debug_bounds("tab-edited:yard-tab-page:doc")
            .is_none()
    );
    assert_eq!(tab_description(&mut visual, "Document"), None);
}

#[gpui::test]
fn unregistered_split_and_nested_tabs_show_no_mark_when_children_are_edited(
    cx: &mut TestAppContext,
) {
    let mut app = cx.new_app();
    app.update(|cx| {
        yard_ui::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
        let ext = Extension::new(cx, "tour").unwrap();
        register_doc(cx, &ext);
        ext.place_root(cx, "outer", "yard.tabs");
        ext.place(cx, "split", "yard.row", "outer", "children");
        ext.place(cx, "split-doc", "tour.doc", "split", "children");
        ext.place(cx, "inner-tabs", "yard.tabs", "outer", "children");
        ext.place(cx, "inner-doc", "tour.doc", "inner-tabs", "children");
    });
    let window = open_window(&mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);

    set_doc_edited(&mut app, window, "split-doc", true);
    set_doc_edited(&mut app, window, "inner-doc", true);

    assert!(visual.debug_bounds("tab-edited:split").is_none());
    assert!(visual.debug_bounds("tab-edited:inner-tabs").is_none());
    assert_eq!(tab_description(&mut visual, "split"), None);
    assert_eq!(tab_description(&mut visual, "inner-tabs"), None);
}

#[gpui::test]
fn titled_group_holding_split_or_nested_tabs_follows_only_its_own_view(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    app.update(|cx| {
        yard_ui::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
        let ext = Extension::new(cx, "tour").unwrap();
        register_doc(cx, &ext);
        ext.register(
            cx,
            "tour.group",
            &["children"],
            |node, slots, window, cx| {
                let window_id = window.window_handle().window_id();
                let node_id = node.to_string();
                let title = title_for(&node_id).into();
                let view = cx.new(|_| GroupView {
                    title,
                    edited: false,
                    slots,
                });
                cx.default_global::<ViewHandles>()
                    .groups
                    .insert((window_id, node_id), view.clone());
                view.into()
            },
        );
        ext.register_title::<GroupView>(cx, "tour.group");
        ext.place_root(cx, "outer", "yard.tabs");
        ext.place(cx, "group", "tour.group", "outer", "children");
        ext.place(cx, "inner-tabs", "yard.tabs", "group", "children");
        ext.place(cx, "inner-doc", "tour.doc", "inner-tabs", "children");
    });
    let window = open_window(&mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);

    // Editing a child inside the group does not mark the group's tab, only the inner tab.
    set_doc_edited(&mut app, window, "inner-doc", true);
    assert!(visual.debug_bounds("tab-edited:group").is_none());
    assert_eq!(tab_description(&mut visual, "Group"), None);
    assert!(visual.debug_bounds("tab-edited:inner-doc").is_some());
    assert_eq!(
        tab_description(&mut visual, "Inner Doc").as_deref(),
        Some("Edited")
    );

    // Marking the group itself marks the group's tab.
    set_group_edited(&mut app, window, "group", true);
    assert!(visual.debug_bounds("tab-edited:group").is_some());
    assert_eq!(
        tab_description(&mut visual, "Group").as_deref(),
        Some("Edited")
    );

    // Clearing the child keeps the group's mark.
    set_doc_edited(&mut app, window, "inner-doc", false);
    assert!(visual.debug_bounds("tab-edited:group").is_some());
    assert!(visual.debug_bounds("tab-edited:inner-doc").is_none());

    // Clearing the group clears its mark.
    set_group_edited(&mut app, window, "group", false);
    assert!(visual.debug_bounds("tab-edited:group").is_none());
    assert_eq!(tab_description(&mut visual, "Group"), None);
}

#[gpui::test]
fn component_without_register_title_shows_no_edited_mark(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    app.update(|cx| {
        yard_ui::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
        let ext = Extension::new(cx, "tour").unwrap();
        // View implements Titled with edited = true, but register_title is never called.
        ext.register(cx, "tour.unreg", &[], |_, _, _, cx| {
            cx.new(|cx| DocView {
                title: "Ignored".into(),
                edited: true,
                focus: cx.focus_handle(),
            })
            .into()
        });
        ext.register(cx, "tour.plain", &[], |_, _, _, cx| {
            cx.new(|_| PlainView).into()
        });
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place(cx, "unreg", "tour.unreg", "tabs", "children");
        ext.place(cx, "plain", "tour.plain", "tabs", "children");
    });
    let window = open_window(&mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);

    assert!(visual.debug_bounds("tab-edited:unreg").is_none());
    assert!(visual.debug_bounds("tab-edited:plain").is_none());
    assert_eq!(tab_description(&mut visual, "unreg"), None);
    assert_eq!(tab_description(&mut visual, "plain"), None);
}

#[gpui::test]
fn titled_view_with_default_edited_shows_no_mark(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    app.update(|cx| {
        yard_ui::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
        let ext = Extension::new(cx, "tour").unwrap();
        ext.register(cx, "tour.default", &[], |_, _, _, cx| {
            cx.new(|_| DefaultEditedView {
                title: "Default".into(),
            })
            .into()
        });
        ext.register_title::<DefaultEditedView>(cx, "tour.default");
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place(cx, "default-titled", "tour.default", "tabs", "children");
    });
    let window = open_window(&mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);

    assert!(visual.debug_bounds("tab-edited:default-titled").is_none());
    assert_eq!(tab_description(&mut visual, "Default"), None);
}

#[gpui::test]
fn bar_tabs_model_shows_edited_mark_from_tab(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let ext = app.update(|cx| {
        yard_ui::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
        let ext = Extension::new(cx, "tour").unwrap();
        register_doc(cx, &ext);
        ext.place_root(cx, "root", "tour.doc");
        ext.register_page(cx, Page::new("files").title("Files"), |_, cx| {
            cx.new(|_| PlainView).into()
        });
        ext
    });
    let window = open_window(&mut app);
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            ext.open_page(window, cx, "files");
            ext.set_page_bars(
                window,
                cx,
                "files",
                PageBars::new().status_bar(
                    Tabs::new([
                        Tab::new("a.rs", "a.rs").closable().edited(true),
                        Tab::new("b.rs", "b.rs").closable(),
                    ])
                    .selected("a.rs"),
                ),
            );
        })
        .unwrap();
    draw(window, &mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);

    assert_eq!(
        tab_description(&mut visual, "a.rs").as_deref(),
        Some("Edited")
    );
    assert_eq!(tab_description(&mut visual, "b.rs"), None);
    assert!(visual.debug_bounds("tab-edited:yard-tab-a.rs").is_some());
    assert!(visual.debug_bounds("tab-edited:yard-tab-b.rs").is_none());
}

#[gpui::test]
fn edited_mark_survives_move_hide_show_and_close_reopen(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let ext = setup_basic(&mut app);
    let window = open_window(&mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);

    set_doc_edited(&mut app, window, "alpha", true);
    assert!(visual.debug_bounds("tab-edited:alpha").is_some());
    assert!(visual.debug_bounds("tab-edited:beta").is_none());

    // Move alpha after beta.
    visual.update(|window, cx| ext.move_node(window, cx, "alpha", "tabs", "children", 1));
    draw(window, &mut app);
    let alpha_tab = visual.debug_bounds("TAB-alpha").unwrap();
    let beta_tab = visual.debug_bounds("TAB-beta").unwrap();
    assert!(alpha_tab.origin.x > beta_tab.origin.x);
    assert!(visual.debug_bounds("tab-edited:alpha").is_some());
    assert!(visual.debug_bounds("tab-edited:beta").is_none());

    // Hide and show alpha.
    visual.update(|window, cx| ext.set_hidden(window, cx, "alpha", true));
    draw(window, &mut app);
    assert!(visual.debug_bounds("TAB-alpha").is_none());
    assert!(visual.debug_bounds("tab-edited:alpha").is_none());
    visual.update(|window, cx| ext.set_hidden(window, cx, "alpha", false));
    draw(window, &mut app);
    assert!(visual.debug_bounds("tab-edited:alpha").is_some());
    assert!(visual.debug_bounds("tab-edited:beta").is_none());

    // Select alpha by clicking its tab, then close and reopen it (state persists through NodeState).
    let alpha_center = visual.debug_bounds("TAB-alpha").unwrap().center();
    visual.simulate_click(alpha_center, gpui::Modifiers::default());
    draw(window, &mut app);
    assert_eq!(
        visual.update(|window, cx| selected_tab(window, cx, "tabs")),
        Some(yard_layout::NodeId::parse("alpha").unwrap())
    );
    focus_doc(&mut app, window, "alpha");
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            window.dispatch_action(Box::new(CloseTab), cx);
        })
        .unwrap();
    draw(window, &mut app);
    assert!(visual.debug_bounds("TAB-alpha").is_none());
    assert!(visual.debug_bounds("tab-edited:alpha").is_none());

    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            window.dispatch_action(Box::new(ReopenClosedTab), cx);
        })
        .unwrap();
    draw(window, &mut app);
    assert!(visual.debug_bounds("TAB-alpha").is_some());
    assert!(visual.debug_bounds("tab-edited:alpha").is_some());
    assert!(visual.debug_bounds("tab-edited:beta").is_none());
}

#[gpui::test]
fn two_windows_have_independent_edited_marks(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let _ext = setup_basic(&mut app);
    let win1 = open_window(&mut app);
    let win2 = open_window(&mut app);
    let mut visual1 = VisualTestContext::from_window(win1.into(), &app);
    let mut visual2 = VisualTestContext::from_window(win2.into(), &app);

    set_doc_edited(&mut app, win1, "alpha", true);
    draw(win2, &mut app);
    assert!(visual1.debug_bounds("tab-edited:alpha").is_some());
    assert_eq!(
        tab_description(&mut visual1, "Alpha").as_deref(),
        Some("Edited")
    );
    assert!(visual2.debug_bounds("tab-edited:alpha").is_none());
    assert_eq!(tab_description(&mut visual2, "Alpha"), None);

    set_doc_edited(&mut app, win1, "alpha", false);
    set_doc_edited(&mut app, win2, "alpha", true);
    assert!(visual1.debug_bounds("tab-edited:alpha").is_none());
    assert_eq!(tab_description(&mut visual1, "Alpha"), None);
    assert!(visual2.debug_bounds("tab-edited:alpha").is_some());
    assert_eq!(
        tab_description(&mut visual2, "Alpha").as_deref(),
        Some("Edited")
    );
}

#[gpui::test]
fn edited_description_in_english_and_vietnamese(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let _ext = setup_basic(&mut app);
    let window = open_window(&mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);

    set_doc_edited(&mut app, window, "alpha", true);
    assert_eq!(
        tab_description(&mut visual, "Alpha").as_deref(),
        Some("Edited")
    );

    app.update(|cx| yard_i18n::set_system_locale_for_tests(cx, Some("vi")));
    draw(window, &mut app);
    assert_eq!(
        tab_description(&mut visual, "Alpha").as_deref(),
        Some("Chưa lưu")
    );
}

#[gpui::test]
fn closing_an_edited_tab_asks_nothing_and_leaves_window_edited_unchanged(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let ext = setup_basic(&mut app);
    let window = open_window(&mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);

    let before = AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| is_window_edited(window, cx))
        .unwrap();
    assert!(!before);

    set_doc_edited(&mut app, window, "alpha", true);
    let after_mark = AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| is_window_edited(window, cx))
        .unwrap();
    assert!(
        !after_mark,
        "Titled::edited must not set the window edited state"
    );

    // Close the edited tab: no dialog opens and it closes immediately.
    focus_doc(&mut app, window, "alpha");
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            window.dispatch_action(Box::new(CloseTab), cx);
        })
        .unwrap();
    draw(window, &mut app);

    let tree = a11y::draw_tree(&mut visual);
    assert!(
        !tree
            .nodes
            .iter()
            .any(|(_, node)| matches!(node.role(), Role::Dialog | Role::AlertDialog)),
        "closing an edited tab must not ask by itself"
    );
    assert_eq!(
        visual.update(|window, cx| selected_tab(window, cx, "tabs")),
        Some(yard_layout::NodeId::parse("beta").unwrap())
    );
    assert!(visual.debug_bounds("TAB-alpha").is_none());

    // An explicitly set window edited state stays true after closing an edited tab.
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            ext.set_window_edited(window, true, cx);
            assert!(is_window_edited(window, cx));
        })
        .unwrap();
    set_doc_edited(&mut app, window, "beta", true);
    focus_doc(&mut app, window, "beta");
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            window.dispatch_action(Box::new(CloseTab), cx);
        })
        .unwrap();
    draw(window, &mut app);
    let after_close = AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| is_window_edited(window, cx))
        .unwrap();
    assert!(
        after_close,
        "closing an edited tab must leave the window edited state unchanged"
    );
}
