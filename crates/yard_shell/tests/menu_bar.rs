#[path = "../../yard_ui/tests/support/quads.rs"]
mod quads;

use gpui::{
    App, AppContext, Bounds, ClipboardItem, Context, DismissEvent, Entity, EventEmitter,
    FocusHandle, Focusable, InteractiveElement, IntoElement, KeyUpEvent, Keystroke, Modifiers,
    MouseButton, OsAction, ParentElement, Pixels, Point, Render, Size, Styled, SystemMenuType,
    TestAppContext, VisualTestContext, Window,
    accesskit::{Action as A11yAction, HasPopup, Node, NodeId, Orientation, Role, Toggled},
    div, point, px, size,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use yard_shell::{Bar, Bars, Click, Extension, Item, Meet, Shell, Side, SideBar, View};
use yard_ui::{Button, Menu, Popover, TextInput};

gpui::actions!(
    menu_bar_tests,
    [
        FirstAction,
        SecondAction,
        BlockedAction,
        DisabledMenuAction,
        WordWrapAction,
        ZoomAction,
        NewFileAction,
        RecentReportAction,
        EditAction,
    ]
);

struct Surface {
    selector: &'static str,
    focus: FocusHandle,
}

impl Surface {
    fn new(selector: &'static str, cx: &mut Context<Self>) -> Self {
        Self {
            selector,
            focus: cx.focus_handle(),
        }
    }
}

impl EventEmitter<DismissEvent> for Surface {}
impl Focusable for Surface {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl Render for Surface {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| self.selector.to_owned())
            .track_focus(&self.focus)
            .w(px(180.))
            .h(px(80.))
            .child("Overlay content")
    }
}

struct Modal {
    focus: FocusHandle,
}

impl EventEmitter<DismissEvent> for Modal {}
impl Focusable for Modal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl yard_ui::ModalView for Modal {
    fn dims_background(&self) -> bool {
        true
    }
}
impl Render for Modal {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("menu-bar-modal")
            .debug_selector(|| "menu-bar-modal".into())
            .track_focus(&self.focus)
            .w(px(300.))
            .h(px(120.))
            .child("Modal")
    }
}

struct Body {
    other: FocusHandle,
    input: Entity<TextInput>,
}

impl Render for Body {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .id("non-text-control")
                    .debug_selector(|| "non-text-control".into())
                    .track_focus(&self.other)
                    .h(px(28.))
                    .w(px(140.))
                    .child("Non-text"),
            )
            .child(
                div()
                    .debug_selector(|| "text-input-host".into())
                    .w(px(240.))
                    .child(self.input.clone()),
            )
            .child(
                div()
                    .debug_selector(|| "shell-popover-trigger".into())
                    .child(Popover::new(
                        "shell-popover",
                        Button::new("preview", "Preview"),
                        |_, cx| cx.new(|cx| Surface::new("shell-popover-content", cx)),
                    )),
            )
    }
}

struct SidePanel;

impl Render for SidePanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child("Side panel")
    }
}

struct Harness {
    ext: Extension,
    window: gpui::WindowHandle<Shell>,
    visual: VisualTestContext,
    body: Entity<Body>,
}

fn draw(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    for _ in 0..2 {
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
    }
}

fn setup_with(
    cx: &mut TestAppContext,
    bars: Bars,
    viewport: Size<Pixels>,
    configure: impl FnOnce(&mut App, &Extension),
) -> Harness {
    let body_slot: Rc<RefCell<Option<Entity<Body>>>> = Rc::default();
    let capture_body = body_slot.clone();
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        yard_ui::bind_text_input_keys(cx);
        yard_shell::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_shell::force_menu_bar(cx, true);
        yard_shell::configure_bars(cx, bars);
        let ext = Extension::new(cx, "menu-bar-test").unwrap();
        ext.register(cx, "menu-bar-test.body", &[], move |_, _, window, cx| {
            let entity = cx.new(|cx| Body {
                other: cx.focus_handle().tab_stop(true),
                input: cx.new(|cx| TextInput::new(window, cx)),
            });
            *capture_body.borrow_mut() = Some(entity.clone());
            entity.into()
        });
        ext.place_root(cx, "menu-bar-root", "yard.row");
        ext.place(
            cx,
            "menu-bar-body",
            "menu-bar-test.body",
            "menu-bar-root",
            "children",
        );
        configure(cx, &ext);
        ext
    });
    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        cx.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        cx.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    cx.simulate_window_resize(window.into(), viewport);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, _| window.activate_window());
    draw(&mut visual);
    let body = body_slot
        .borrow()
        .clone()
        .expect("body view was mounted in shell");
    Harness {
        ext,
        window,
        visual,
        body,
    }
}

fn setup(cx: &mut TestAppContext, configure: impl FnOnce(&mut App, &Extension)) -> Harness {
    setup_with(cx, Bars::default(), size(px(1000.), px(600.)), configure)
}

fn bounds(visual: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} was not drawn"))
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let at = bounds(visual, selector).center();
    visual.simulate_click(at, Modifiers::default());
    draw(visual);
}

fn hover(visual: &mut VisualTestContext, selector: &'static str) {
    let at = bounds(visual, selector).center();
    visual.simulate_mouse_move(at, None, Modifiers::default());
    draw(visual);
}

fn press_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .unwrap()
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(KeyUpEvent { keystroke });
    draw(visual);
}

fn bar_a11y(visual: &mut VisualTestContext) -> (NodeId, Node, Vec<(NodeId, Node)>) {
    visual.update(|window, cx| {
        yard_shell::menu_bar_a11y_nodes(window, cx).expect("drawn menu bar accessibility nodes")
    })
}

fn menu_a11y(visual: &mut VisualTestContext) -> (NodeId, Node, Vec<(NodeId, Node)>) {
    visual.update(|window, cx| Menu::a11y_nodes(window, cx).expect("open menu accessibility nodes"))
}

fn submenu_a11y(visual: &mut VisualTestContext) -> (NodeId, Node, Vec<(NodeId, Node)>) {
    visual.update(|window, cx| {
        Menu::submenu_a11y_nodes(window, cx).expect("open submenu accessibility nodes")
    })
}

fn assert_inside(outer: Bounds<Pixels>, inner: Bounds<Pixels>) {
    assert!(
        inner.left() >= outer.left()
            && inner.top() >= outer.top()
            && inner.right() <= outer.right()
            && inner.bottom() <= outer.bottom(),
        "{inner:?} is not inside {outer:?}"
    );
}

/// Measure the expanded fixture, including its actual caption controls and
/// window title, then leave the menus 16px short of their required room.
fn collapse_with_measured_budget(cx: &mut TestAppContext, harness: &mut Harness) {
    bounds(&mut harness.visual, "app-menu-0");
    assert!(
        harness
            .visual
            .debug_bounds("yard-menu-bar-overflow")
            .is_none()
    );
    assert!(
        harness.visual.debug_bounds("page-tabs").is_none(),
        "no tab strip while only the root is shown"
    );
    let menu = bounds(&mut harness.visual, "yard-menu-bar");
    let middle = bounds(&mut harness.visual, "yard-title-middle");
    let title = bounds(&mut harness.visual, "window-title");
    assert_inside(middle, title);
    let [left_caption, right_caption] = harness
        .visual
        .update(|window, cx| yard_ui::caption_footprint(window, cx));
    let narrow = left_caption + menu.size.width + right_caption + middle.size.width - px(16.);
    cx.simulate_window_resize(harness.window.into(), size(narrow, px(600.)));
    draw(&mut harness.visual);
    let overflow = bounds(&mut harness.visual, "yard-menu-bar-overflow");
    assert_inside(bounds(&mut harness.visual, "yard-title-left"), overflow);
    assert!(harness.visual.debug_bounds("window-title").is_some());
}

fn press_and_release(visual: &mut VisualTestContext, position: Point<Pixels>) -> (bool, bool) {
    let result = visual.update(|window, cx| {
        let down = window.dispatch_event(
            gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                button: MouseButton::Left,
                position,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
        let up = window.dispatch_event(
            gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                button: MouseButton::Left,
                position,
                modifiers: Modifiers::default(),
                click_count: 1,
            }),
            cx,
        );
        (down.propagate, up.propagate)
    });
    draw(visual);
    result
}

#[gpui::test]
fn menus_from_set_menus_are_drawn_in_order_and_redraw_on_second_set_menus(cx: &mut TestAppContext) {
    let mut harness = setup(cx, |cx, _| {
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("File").items(vec![gpui::MenuItem::action("New", FirstAction)]),
                gpui::Menu::new("Edit").items(vec![gpui::MenuItem::action("Undo", SecondAction)]),
                gpui::Menu::new("View").items(vec![gpui::MenuItem::action("Zoom", ZoomAction)]),
            ],
        );
    });

    let title_bar = bounds(&mut harness.visual, "yard-title-bar");
    let (_, _, items) = bar_a11y(&mut harness.visual);
    let names: Vec<Option<&str>> = items.iter().map(|(_, node)| node.label()).collect();
    assert_eq!(names, [Some("File"), Some("Edit"), Some("View")]);

    let first = bounds(&mut harness.visual, "app-menu-0");
    let second = bounds(&mut harness.visual, "app-menu-1");
    let third = bounds(&mut harness.visual, "app-menu-2");
    for menu_bounds in [first, second, third] {
        assert_inside(title_bar, menu_bounds);
    }
    assert!(first.right() <= second.left(), "{first:?} vs {second:?}");
    assert!(second.right() <= third.left(), "{second:?} vs {third:?}");
    assert!(harness.visual.debug_bounds("app-menu-3").is_none());

    // A second set_menus (as on a language switch) redraws the bar in place
    // without forcing a manual refresh.
    cx.update(|cx| {
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("Tệp").items(vec![gpui::MenuItem::action("Mới", FirstAction)]),
                gpui::Menu::new("Sửa")
                    .items(vec![gpui::MenuItem::action("Hoàn tác", SecondAction)]),
                gpui::Menu::new("Xem").items(vec![gpui::MenuItem::action("Thu phóng", ZoomAction)]),
                gpui::Menu::new("Cửa sổ")
                    .items(vec![gpui::MenuItem::action("Đóng", NewFileAction)]),
            ],
        );
    });
    harness.visual.run_until_parked();

    let (_, _, updated) = bar_a11y(&mut harness.visual);
    let updated_names: Vec<Option<&str>> = updated.iter().map(|(_, node)| node.label()).collect();
    assert_eq!(
        updated_names,
        [Some("Tệp"), Some("Sửa"), Some("Xem"), Some("Cửa sổ")]
    );
    assert!(harness.visual.debug_bounds("app-menu-3").is_some());

    click(&mut harness.visual, "app-menu-0");
    let (_, _, rows) = menu_a11y(&mut harness.visual);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].1.label(), Some("Mới"));
}

#[gpui::test]
fn separators_collapse_and_empty_submenus_and_system_menus_are_dropped(cx: &mut TestAppContext) {
    let mut harness = setup(cx, |cx, _| {
        cx.on_action(|_: &FirstAction, _| {});
        cx.on_action(|_: &SecondAction, _| {});
        yard_shell::set_menus(
            cx,
            vec![gpui::Menu::new("File").items(vec![
                gpui::MenuItem::separator(),
                gpui::MenuItem::separator(),
                gpui::MenuItem::os_submenu("Services", SystemMenuType::Services),
                gpui::MenuItem::submenu(gpui::Menu::new("Empty")),
                gpui::MenuItem::submenu(gpui::Menu::new("OnlyDropped").items(vec![
                    gpui::MenuItem::separator(),
                    gpui::MenuItem::os_submenu("Services", SystemMenuType::Services),
                ])),
                gpui::MenuItem::separator(),
                gpui::MenuItem::action("First", FirstAction),
                gpui::MenuItem::separator(),
                gpui::MenuItem::separator(),
                gpui::MenuItem::separator(),
                gpui::MenuItem::action("Second", SecondAction),
                gpui::MenuItem::separator(),
                gpui::MenuItem::submenu(gpui::Menu::new("TrailingEmpty")),
                gpui::MenuItem::separator(),
            ])],
        );
    });

    click(&mut harness.visual, "app-menu-0");
    let (_, _, rows) = menu_a11y(&mut harness.visual);
    let summary: Vec<(Role, Option<&str>)> = rows
        .iter()
        .map(|(_, node)| (node.role(), node.label()))
        .collect();
    assert_eq!(
        summary,
        [
            (Role::MenuItem, Some("First")),
            (Role::Splitter, None),
            (Role::MenuItem, Some("Second")),
        ]
    );
}

#[gpui::test]
fn disabled_top_level_menu_and_disabled_item_stay_disabled(cx: &mut TestAppContext) {
    let hits: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let first_hits = hits.clone();
    let blocked_hits = hits.clone();
    let disabled_menu_hits = hits.clone();
    let mut harness = setup(cx, move |cx, _| {
        cx.on_action(move |_: &FirstAction, _| first_hits.borrow_mut().push("first"));
        cx.on_action(move |_: &BlockedAction, _| blocked_hits.borrow_mut().push("blocked"));
        cx.on_action(move |_: &DisabledMenuAction, _| {
            disabled_menu_hits.borrow_mut().push("disabled-menu");
        });
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("File").items(vec![
                    gpui::MenuItem::action("Enabled", FirstAction),
                    gpui::MenuItem::action("Blocked", BlockedAction).disabled(true),
                ]),
                gpui::Menu::new("Tools")
                    .disabled(true)
                    .items(vec![gpui::MenuItem::action("Build", DisabledMenuAction)]),
            ],
        );
    });

    // The disabled top-level menu is drawn, marked disabled, and does not open on click.
    bounds(&mut harness.visual, "app-menu-1");
    let (_, _, bar_items) = bar_a11y(&mut harness.visual);
    assert!(!bar_items[0].1.is_disabled());
    assert!(bar_items[1].1.is_disabled());

    click(&mut harness.visual, "app-menu-1");
    assert!(
        harness.visual.debug_bounds("menu-surface").is_none(),
        "disabled top-level menu must not open"
    );

    // Open File, verify Blocked is disabled, and verify hovering disabled Tools does not open Tools.
    click(&mut harness.visual, "app-menu-0");
    let (_, _, rows) = menu_a11y(&mut harness.visual);
    assert_eq!(rows[0].1.label(), Some("Enabled"));
    assert!(!rows[0].1.is_disabled());
    assert_eq!(rows[1].1.label(), Some("Blocked"));
    assert!(rows[1].1.is_disabled());

    click(&mut harness.visual, "menu-row-1");
    assert!(
        hits.borrow().is_empty(),
        "disabled item must not run on click"
    );
    assert!(harness.visual.debug_bounds("menu-surface").is_some());

    hover(&mut harness.visual, "app-menu-1");
    let (_, _, bar_items) = bar_a11y(&mut harness.visual);
    assert_eq!(
        bar_items[1].1.is_expanded(),
        Some(false),
        "hovering a disabled top-level menu must not open it"
    );

    // Enabled item still runs cleanly.
    if harness.visual.debug_bounds("menu-surface").is_none() {
        click(&mut harness.visual, "app-menu-0");
    }
    click(&mut harness.visual, "menu-row-0");
    assert!(harness.visual.debug_bounds("menu-surface").is_none());
    assert_eq!(hits.borrow().as_slice(), ["first"]);
}

#[gpui::test]
fn edit_copy_tracks_text_input_focus_availability_and_copies_selection(cx: &mut TestAppContext) {
    let mut harness = setup(cx, |cx, _| {
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("Edit").items(vec![gpui::MenuItem::os_action(
                    "Copy",
                    yard_shell::text_input::Copy,
                    OsAction::Copy,
                )]),
            ],
        );
    });

    let (other, input) = harness.body.read_with(&harness.visual, |body, _| {
        (body.other.clone(), body.input.clone())
    });

    // Outside a text input: Edit -> Copy is disabled.
    harness.visual.update(|window, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string("unchanged".into()));
        other.focus(window, cx);
    });
    draw(&mut harness.visual);

    click(&mut harness.visual, "app-menu-0");
    let (_, _, rows) = menu_a11y(&mut harness.visual);
    assert_eq!(rows[0].1.label(), Some("Copy"));
    assert!(
        rows[0].1.is_disabled(),
        "Edit -> Copy must be disabled when focus is outside a text input"
    );
    click(&mut harness.visual, "menu-row-0");
    assert_eq!(
        harness
            .visual
            .read(|cx| cx.read_from_clipboard().and_then(|item| item.text())),
        Some("unchanged".to_owned())
    );
    // Close Edit menu.
    click(&mut harness.visual, "app-menu-0");
    assert!(harness.visual.debug_bounds("menu-surface").is_none());

    // Inside a text input: Edit -> Copy is enabled and copies the input's selected text.
    harness.visual.update(|window, cx| {
        let focus = input.focus_handle(cx);
        focus.focus(window, cx);
    });
    draw(&mut harness.visual);
    harness.visual.simulate_input("hello menu bar");
    draw(&mut harness.visual);
    harness.visual.update(|window, cx| {
        window.dispatch_action(Box::new(yard_shell::text_input::SelectAll), cx);
        cx.write_to_clipboard(ClipboardItem::new_string("stale".into()));
    });
    draw(&mut harness.visual);

    click(&mut harness.visual, "app-menu-0");
    let (_, _, rows) = menu_a11y(&mut harness.visual);
    assert_eq!(rows[0].1.label(), Some("Copy"));
    assert!(
        !rows[0].1.is_disabled(),
        "Edit -> Copy must be enabled when a text input was focused before the menu opened"
    );
    assert!(
        rows[0].1.keyboard_shortcut().is_some(),
        "Edit -> Copy should display its shortcut hint in the text input context"
    );

    click(&mut harness.visual, "menu-row-0");
    assert!(harness.visual.debug_bounds("menu-surface").is_none());
    assert_eq!(
        harness
            .visual
            .read(|cx| cx.read_from_clipboard().and_then(|item| item.text())),
        Some("hello menu bar".to_owned()),
        "running Edit -> Copy from the menu bar must act on the focused text input"
    );
}

#[gpui::test]
fn checked_menu_item_action_shows_check_mark_and_key_hint(cx: &mut TestAppContext) {
    let hits = Rc::new(Cell::new(0usize));
    let counter = hits.clone();
    let mut harness = setup(cx, move |cx, _| {
        cx.on_action(move |_: &WordWrapAction, _| counter.set(counter.get() + 1));
        cx.on_action(|_: &ZoomAction, _| {});
        cx.bind_keys([
            gpui::KeyBinding::new("f8", WordWrapAction, None),
            gpui::KeyBinding::new("f9", ZoomAction, None),
        ]);
        yard_shell::set_menus(
            cx,
            vec![gpui::Menu::new("View").items(vec![
                gpui::MenuItem::action("Word Wrap", WordWrapAction).checked(true),
                gpui::MenuItem::action("Zoom", ZoomAction),
            ])],
        );
    });

    click(&mut harness.visual, "app-menu-0");
    let (_, _, rows) = menu_a11y(&mut harness.visual);
    assert_eq!(rows[0].1.label(), Some("Word Wrap"));
    assert_eq!(rows[0].1.role(), Role::MenuItemCheckBox);
    assert_eq!(rows[0].1.toggled(), Some(Toggled::True));
    assert_eq!(
        rows[0]
            .1
            .keyboard_shortcut()
            .map(str::to_lowercase)
            .as_deref(),
        Some("f8")
    );

    assert_eq!(rows[1].1.label(), Some("Zoom"));
    assert_eq!(rows[1].1.role(), Role::MenuItem);
    assert_eq!(rows[1].1.toggled(), None);
    assert_eq!(
        rows[1]
            .1
            .keyboard_shortcut()
            .map(str::to_lowercase)
            .as_deref(),
        Some("f9")
    );

    click(&mut harness.visual, "menu-row-0");
    assert!(harness.visual.debug_bounds("menu-surface").is_none());
    assert_eq!(hits.get(), 1);
}

#[gpui::test]
fn bar_sits_at_start_of_title_bar_left_group_after_caption_and_before_items_and_toggle(
    cx: &mut TestAppContext,
) {
    let mut harness = setup(cx, |cx, ext| {
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("File").items(vec![gpui::MenuItem::action("New", FirstAction)]),
                gpui::Menu::new("Edit").items(vec![gpui::MenuItem::action("Edit", EditAction)]),
            ],
        );
        ext.register_item(
            cx,
            Item::new("ext-left").at(Bar::Title(Side::Left)).text("Ext"),
        );
        ext.register_view(cx, View::new("files").at(SideBar::Left), |_, cx| {
            cx.new(|_| SidePanel).into()
        });
    });

    let title_bar = bounds(&mut harness.visual, "yard-title-bar");
    let title_left = bounds(&mut harness.visual, "yard-title-left");
    let menu_bar = bounds(&mut harness.visual, "yard-menu-bar");
    let ext_left = bounds(&mut harness.visual, "yard-item-ext-left");
    let left_toggle = bounds(&mut harness.visual, "yard-toggle-left");
    let [left_caption, right_caption] = harness
        .visual
        .update(|window, cx| yard_ui::caption_footprint(window, cx));
    #[cfg(target_os = "macos")]
    assert!(
        left_caption > px(0.),
        "macOS title bar must report a non-zero left caption footprint"
    );
    #[cfg(target_os = "windows")]
    assert!(
        right_caption > px(0.),
        "Windows title bar must report a non-zero right caption footprint"
    );

    assert_inside(title_bar, menu_bar);
    assert_inside(title_left, menu_bar);
    assert!(
        menu_bar.left() >= title_bar.left() + left_caption,
        "menu bar {menu_bar:?} overlapped left caption clearance {left_caption:?}"
    );
    assert!(
        menu_bar.right() <= title_bar.right() - right_caption,
        "menu bar {menu_bar:?} overlapped right caption clearance {right_caption:?}"
    );
    assert!(
        menu_bar.right() <= ext_left.left(),
        "menu bar {menu_bar:?} must sit before extension item {ext_left:?}"
    );
    assert!(
        ext_left.right() <= left_toggle.left(),
        "extension item {ext_left:?} must sit before left toggle {left_toggle:?}"
    );
}

#[gpui::test]
fn bar_collapses_when_narrow_and_keeps_nested_submenus_and_commands_reachable(
    cx: &mut TestAppContext,
) {
    let hits: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let new_hits = hits.clone();
    let report_hits = hits.clone();
    let edit_hits = hits.clone();

    let mut harness = setup_with(
        cx,
        Bars::default(),
        size(px(1000.), px(600.)),
        move |cx, _| {
            cx.on_action(move |_: &NewFileAction, _| new_hits.borrow_mut().push("new"));
            cx.on_action(move |_: &RecentReportAction, _| report_hits.borrow_mut().push("report"));
            cx.on_action(move |_: &EditAction, _| edit_hits.borrow_mut().push("edit"));
            cx.on_action(|_: &ZoomAction, _| {});
            yard_shell::set_menus(
                cx,
                vec![
                    gpui::Menu::new("File").items(vec![
                        gpui::MenuItem::action("New", NewFileAction),
                        gpui::MenuItem::submenu(gpui::Menu::new("Recent").items(vec![
                            gpui::MenuItem::action("Quarterly Report", RecentReportAction),
                        ])),
                    ]),
                    gpui::Menu::new("Edit")
                        .items(vec![gpui::MenuItem::action("Duplicate", EditAction)]),
                    gpui::Menu::new("View").items(vec![gpui::MenuItem::action("Zoom", ZoomAction)]),
                    gpui::Menu::new("Window")
                        .items(vec![gpui::MenuItem::action("Minimize", ZoomAction)]),
                    gpui::Menu::new("Help")
                        .items(vec![gpui::MenuItem::action("About", ZoomAction)]),
                ],
            );
        },
    );

    // Wide window: expanded bar.
    bounds(&mut harness.visual, "app-menu-0");
    bounds(&mut harness.visual, "app-menu-4");
    assert!(
        harness
            .visual
            .debug_bounds("yard-menu-bar-overflow")
            .is_none(),
        "wide window should not collapse the menu bar"
    );

    // Narrow window: collapses into one "Application menu" button.
    collapse_with_measured_budget(cx, &mut harness);
    bounds(&mut harness.visual, "yard-menu-bar-overflow");
    assert!(
        harness.visual.debug_bounds("app-menu-0").is_none(),
        "collapsed menu bar should not draw individual top-level buttons"
    );
    let (_, root, items) = bar_a11y(&mut harness.visual);
    let collapsed_named = root.label() == Some("Application menu")
        || items
            .iter()
            .any(|(_, node)| node.label() == Some("Application menu"));
    assert!(
        collapsed_named,
        "collapsed button should be named \"Application menu\""
    );

    // Opening the button lists top-level menus as submenus.
    click(&mut harness.visual, "yard-menu-bar-overflow");
    let (_, _, top_rows) = menu_a11y(&mut harness.visual);
    let top_labels: Vec<Option<&str>> = top_rows.iter().map(|(_, node)| node.label()).collect();
    assert_eq!(
        top_labels,
        [
            Some("File"),
            Some("Edit"),
            Some("View"),
            Some("Window"),
            Some("Help"),
        ]
    );
    for (_, node) in &top_rows {
        assert_eq!(
            node.has_popup(),
            Some(HasPopup::Menu),
            "top-level menu {:?} should be a submenu in the collapsed menu",
            node.label()
        );
    }

    // Opening the button lists top-level menus as submenus with no row selected yet.
    // `down` selects "File" before `right` opens its submenu.
    press_key(&mut harness.visual, "down");
    press_key(&mut harness.visual, "right");
    bounds(&mut harness.visual, "menu-submenu");
    let (_, _, sub_rows) = submenu_a11y(&mut harness.visual);
    let sub_summary: Vec<(Role, Option<&str>)> = sub_rows
        .iter()
        .map(|(_, node)| (node.role(), node.label()))
        .collect();
    assert_eq!(
        sub_summary,
        [
            (Role::MenuItem, Some("New")),
            (Role::Heading, Some("Recent")),
            (Role::MenuItem, Some("Quarterly Report")),
        ]
    );

    // Every command stays reachable: run "New", then run nested "Quarterly Report", then "Duplicate".
    press_key(&mut harness.visual, "enter");
    assert!(harness.visual.debug_bounds("menu-surface").is_none());

    click(&mut harness.visual, "yard-menu-bar-overflow");
    press_key(&mut harness.visual, "down");
    press_key(&mut harness.visual, "right");
    press_key(&mut harness.visual, "down");
    press_key(&mut harness.visual, "enter");
    assert!(harness.visual.debug_bounds("menu-surface").is_none());

    click(&mut harness.visual, "yard-menu-bar-overflow");
    // First `down` selects "File"; second moves to "Edit".
    press_key(&mut harness.visual, "down");
    press_key(&mut harness.visual, "down");
    press_key(&mut harness.visual, "right");
    press_key(&mut harness.visual, "enter");
    assert!(harness.visual.debug_bounds("menu-surface").is_none());

    assert_eq!(hits.borrow().as_slice(), ["new", "report", "edit"]);

    // Widening the window expands the bar again.
    cx.simulate_window_resize(harness.window.into(), size(px(1000.), px(600.)));
    draw(&mut harness.visual);
    assert!(
        harness
            .visual
            .debug_bounds("yard-menu-bar-overflow")
            .is_none()
    );
    bounds(&mut harness.visual, "app-menu-0");
}

#[gpui::test]
fn bar_collapses_in_joined_title_bar_with_open_left_side_bar(cx: &mut TestAppContext) {
    let bars = Bars::default()
        .title_bar(Meet::Joined)
        .open_at_first(SideBar::Left);
    let mut harness = setup_with(cx, bars, size(px(1000.), px(600.)), |cx, ext| {
        ext.register_view(cx, View::new("explorer").at(SideBar::Left), |_, cx| {
            cx.new(|_| SidePanel).into()
        });
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("Application")
                    .items(vec![gpui::MenuItem::action("Quit", FirstAction)]),
                gpui::Menu::new("File").items(vec![gpui::MenuItem::action("New", NewFileAction)]),
                gpui::Menu::new("Edit").items(vec![gpui::MenuItem::action("Edit", EditAction)]),
                gpui::Menu::new("Selection")
                    .items(vec![gpui::MenuItem::action("All", SecondAction)]),
                gpui::Menu::new("View").items(vec![gpui::MenuItem::action("Zoom", ZoomAction)]),
                gpui::Menu::new("Window")
                    .items(vec![gpui::MenuItem::action("Minimize", ZoomAction)]),
            ],
        );
    });

    // At 1000px wide, Meet::Joined with an open left side bar constrains yard-title-left
    // so the 6-menu bar does not fit and collapses into the Application menu button.
    bounds(&mut harness.visual, "yard-menu-bar-overflow");
    assert!(
        harness.visual.debug_bounds("app-menu-0").is_none(),
        "joined title bar with open left side bar should collapse the menu bar"
    );

    // Closing the left side bar gives the left group full width again, expanding the bar.
    click(&mut harness.visual, "yard-toggle-left");
    assert!(
        harness
            .visual
            .debug_bounds("yard-menu-bar-overflow")
            .is_none(),
        "closing the joined left side bar should let the menu bar expand"
    );
    bounds(&mut harness.visual, "app-menu-0");
    bounds(&mut harness.visual, "app-menu-5");
}

#[gpui::test]
fn pointer_click_toggles_hover_switches_and_mouse_down_does_not_drag(cx: &mut TestAppContext) {
    let mut harness = setup(cx, |cx, _| {
        cx.on_action(|_: &FirstAction, _| {});
        cx.on_action(|_: &SecondAction, _| {});
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("File")
                    .items(vec![gpui::MenuItem::action("From File", FirstAction)]),
                gpui::Menu::new("Edit")
                    .items(vec![gpui::MenuItem::action("From Edit", SecondAction)]),
            ],
        );
    });

    // Hovering without an open menu does nothing.
    hover(&mut harness.visual, "app-menu-1");
    assert!(harness.visual.debug_bounds("menu-surface").is_none());

    // First click opens File.
    click(&mut harness.visual, "app-menu-0");
    bounds(&mut harness.visual, "menu-surface");
    let (_, _, rows) = menu_a11y(&mut harness.visual);
    assert_eq!(rows[0].1.label(), Some("From File"));

    // Hovering Edit while File is open switches to Edit.
    hover(&mut harness.visual, "app-menu-1");
    bounds(&mut harness.visual, "menu-surface");
    let (_, _, rows) = menu_a11y(&mut harness.visual);
    assert_eq!(rows[0].1.label(), Some("From Edit"));
    let (_, _, bar_items) = bar_a11y(&mut harness.visual);
    assert_eq!(bar_items[0].1.is_expanded(), Some(false));
    assert_eq!(bar_items[1].1.is_expanded(), Some(true));

    // Second click on Edit closes it.
    click(&mut harness.visual, "app-menu-1");
    assert!(harness.visual.debug_bounds("menu-surface").is_none());
    let (_, _, bar_items) = bar_a11y(&mut harness.visual);
    assert_eq!(bar_items[1].1.is_expanded(), Some(false));

    // A mouse down on a menu button stops propagation (never starts a window drag).
    let menu_center = bounds(&mut harness.visual, "app-menu-0").center();
    let (down_prop, _) = press_and_release(&mut harness.visual, menu_center);
    assert!(
        !down_prop,
        "mouse down on a menu bar item must stop propagation so it does not drag the window"
    );
    // Close if the click opened it.
    if harness.visual.debug_bounds("menu-surface").is_some() {
        click(&mut harness.visual, "app-menu-0");
    }

    // Pressing and dragging from a menu item must not trigger a window move.
    harness
        .visual
        .simulate_mouse_down(menu_center, MouseButton::Left, Modifiers::default());
    harness.visual.simulate_mouse_move(
        point(menu_center.x + px(24.), menu_center.y + px(8.)),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    harness
        .visual
        .simulate_mouse_up(menu_center, MouseButton::Left, Modifiers::default());
    draw(&mut harness.visual);
    if harness.visual.debug_bounds("menu-surface").is_some() {
        click(&mut harness.visual, "app-menu-0");
    }

    // Empty title bar keeps its drag area (mouse down propagates).
    let title_bar = bounds(&mut harness.visual, "yard-title-bar");
    let menu_bar = bounds(&mut harness.visual, "yard-menu-bar");
    let empty = point(menu_bar.right() + px(80.), title_bar.center().y);
    assert!(title_bar.contains(&empty) && !menu_bar.contains(&empty));
    let (empty_down_prop, _) = press_and_release(&mut harness.visual, empty);
    assert!(
        empty_down_prop,
        "empty title bar beside the menu bar must keep propagating mouse down for window drag"
    );
}

#[gpui::test]
fn one_overlay_interacts_with_bar_popup_popover_context_menu_and_modal(cx: &mut TestAppContext) {
    let mut harness = setup(cx, |cx, ext| {
        cx.on_action(|_: &FirstAction, _| {});
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("File")
                    .items(vec![gpui::MenuItem::action("From File", FirstAction)]),
            ],
        );
        ext.register_item(
            cx,
            Item::new("preview-popup")
                .at(Bar::Status(Side::Left))
                .text("Popup")
                .on_click(Click::popup(|_, cx| {
                    cx.new(|cx| Surface::new("bar-popup-content", cx)).into()
                })),
        );
    });

    // Bar menu <-> bar-item popup.
    click(&mut harness.visual, "app-menu-0");
    bounds(&mut harness.visual, "menu-surface");
    click(&mut harness.visual, "yard-item-preview-popup");
    assert!(harness.visual.debug_bounds("menu-surface").is_none());
    bounds(&mut harness.visual, "bar-popup-content");
    click(&mut harness.visual, "app-menu-0");
    assert!(harness.visual.debug_bounds("bar-popup-content").is_none());
    bounds(&mut harness.visual, "menu-surface");

    // Bar menu <-> popover.
    click(&mut harness.visual, "shell-popover-trigger");
    assert!(harness.visual.debug_bounds("menu-surface").is_none());
    bounds(&mut harness.visual, "shell-popover-content");
    click(&mut harness.visual, "app-menu-0");
    assert!(
        harness
            .visual
            .debug_bounds("shell-popover-content")
            .is_none()
    );
    bounds(&mut harness.visual, "menu-surface");

    // Bar menu <-> context menu.
    let ext = harness.ext.clone();
    harness.visual.update(|window, cx| {
        ext.show_context_menu(
            window,
            cx,
            point(px(400.), px(240.)),
            Menu::new("extension-menu").entry("From extension", |_, _| {}),
        );
    });
    draw(&mut harness.visual);
    let (_, _, bar_items) = bar_a11y(&mut harness.visual);
    assert_eq!(bar_items[0].1.is_expanded(), Some(false));
    let (_, _, rows) = menu_a11y(&mut harness.visual);
    assert_eq!(rows[0].1.label(), Some("From extension"));

    click(&mut harness.visual, "app-menu-0");
    let (_, _, bar_items) = bar_a11y(&mut harness.visual);
    assert_eq!(bar_items[0].1.is_expanded(), Some(true));
    let (_, _, rows) = menu_a11y(&mut harness.visual);
    assert_eq!(rows[0].1.label(), Some("From File"));

    // Modal closes an open bar menu.
    let ext = harness.ext.clone();
    harness.visual.update(|window, cx| {
        ext.toggle_modal::<Modal>(window, cx, |_, cx| Modal {
            focus: cx.focus_handle().tab_stop(true),
        });
    });
    draw(&mut harness.visual);
    assert!(harness.visual.debug_bounds("menu-surface").is_none());
    bounds(&mut harness.visual, "menu-bar-modal");
    let (_, _, bar_items) = bar_a11y(&mut harness.visual);
    assert_eq!(bar_items[0].1.is_expanded(), Some(false));
}

#[gpui::test]
fn accessibility_exposes_menu_bar_and_top_level_items(cx: &mut TestAppContext) {
    let mut harness = setup(cx, |cx, _| {
        cx.on_action(|_: &FirstAction, _| {});
        cx.on_action(|_: &SecondAction, _| {});
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("&File").items(vec![gpui::MenuItem::action("New", FirstAction)]),
                gpui::Menu::new("E&dit").items(vec![gpui::MenuItem::action("Undo", SecondAction)]),
                gpui::Menu::new("Find && &Replace")
                    .disabled(true)
                    .items(vec![gpui::MenuItem::action("Replace", DisabledMenuAction)]),
            ],
        );
    });

    let (_, root, items) = bar_a11y(&mut harness.visual);
    assert_eq!(root.role(), Role::MenuBar);
    assert_eq!(root.label(), Some("Application menu"));
    assert_eq!(root.orientation(), Some(Orientation::Horizontal));
    assert_eq!(root.children().len(), 3);
    assert_eq!(items.len(), 3);

    let expected_names = ["File", "Edit", "Find & Replace"];
    for (index, ((id, node), expected_name)) in items.iter().zip(expected_names).enumerate() {
        assert_eq!(root.children()[index], *id);
        assert_eq!(node.role(), Role::MenuItem);
        assert_eq!(node.label(), Some(expected_name));
        assert_eq!(node.position_in_set(), Some(index));
        assert_eq!(node.size_of_set(), Some(expected_names.len()));
        assert_eq!(node.has_popup(), Some(HasPopup::Menu));
        assert_eq!(node.is_expanded(), Some(false));
        assert_eq!(node.is_disabled(), index == 2);
        if index < 2 {
            assert!(node.supports_action(A11yAction::Click));
            assert!(node.supports_action(A11yAction::Expand));
            assert!(node.supports_action(A11yAction::Collapse));
        }
    }

    click(&mut harness.visual, "app-menu-0");
    let (_, _, expanded) = bar_a11y(&mut harness.visual);
    assert_eq!(expanded[0].1.is_expanded(), Some(true));
    assert_eq!(expanded[1].1.is_expanded(), Some(false));
    assert_eq!(expanded[2].1.is_expanded(), Some(false));

    click(&mut harness.visual, "app-menu-0");
    let (_, _, collapsed) = bar_a11y(&mut harness.visual);
    assert_eq!(collapsed[0].1.is_expanded(), Some(false));
}

#[gpui::test]
fn accessibility_exposes_top_level_menu_set_size_through_its_container(cx: &mut TestAppContext) {
    let mut harness = setup(cx, |cx, _| {
        cx.on_action(|_: &FirstAction, _| {});
        yard_shell::set_menus(
            cx,
            ["File", "Edit", "View"]
                .into_iter()
                .map(|name| {
                    gpui::Menu::new(name).items(vec![gpui::MenuItem::action("Run", FirstAction)])
                })
                .collect(),
        );
    });

    harness.visual.simulate_accessibility_activation();
    let mut container_sizes = Vec::new();
    for (width, expected_names) in [
        (1000., &["File", "Edit", "View"][..]),
        (100., &["Application menu"][..]),
    ] {
        cx.simulate_window_resize(harness.window.into(), size(px(width), px(600.)));
        draw(&mut harness.visual);
        harness.visual.update(|window, _| {
            let tree = window.last_a11y_tree_update().unwrap();
            for (index, name) in expected_names.iter().enumerate() {
                let (_, item) = tree
                    .nodes
                    .iter()
                    .find(|(_, node)| node.role() == Role::MenuItem && node.label() == Some(*name))
                    .expect("rendered menu item");
                assert_eq!(item.position_in_set(), Some(index), "{name}");
            }
        });
        let (_, root, items) = bar_a11y(&mut harness.visual);
        assert_eq!(items.len(), expected_names.len());
        for (index, ((id, node), name)) in items.iter().zip(expected_names).enumerate() {
            assert_eq!(root.children()[index], *id);
            assert_eq!(node.role(), Role::MenuItem);
            assert_eq!(node.label(), Some(*name));
            // AccessKit stores zero-based positions. Its UIA adapter adds one.
            assert_eq!(
                node.position_in_set().map(|position| position + 1),
                Some(index + 1)
            );
            assert_eq!(node.size_of_set(), Some(expected_names.len()));
        }
        container_sizes.push(root.size_of_set());
    }
    // The pinned UIA adapter reads SizeOfSet from an ancestor of the item.
    assert_eq!(
        container_sizes,
        [Some(3), Some(1)],
        "expanded and collapsed menu bars"
    );
}

#[gpui::test]
fn collapsed_menu_bar_accessibility_exposes_expand_collapse_through_file_submenu_to_command(
    cx: &mut TestAppContext,
) {
    let hits = Rc::new(Cell::new(0usize));
    let counter = hits.clone();
    let mut harness = setup_with(
        cx,
        Bars::default(),
        size(px(1000.), px(600.)),
        move |cx, _| {
            cx.on_action(move |_: &NewFileAction, _| counter.set(counter.get() + 1));
            cx.on_action(|_: &EditAction, _| {});
            cx.on_action(|_: &ZoomAction, _| {});
            cx.on_action(|_: &DisabledMenuAction, _| {});
            yard_shell::set_menus(
                cx,
                vec![
                    gpui::Menu::new("File")
                        .items(vec![gpui::MenuItem::action("New", NewFileAction)]),
                    gpui::Menu::new("Edit")
                        .items(vec![gpui::MenuItem::action("Duplicate", EditAction)]),
                    gpui::Menu::new("View").items(vec![gpui::MenuItem::action("Zoom", ZoomAction)]),
                    gpui::Menu::new("Tools")
                        .disabled(true)
                        .items(vec![gpui::MenuItem::action("Build", DisabledMenuAction)]),
                    gpui::Menu::new("Help")
                        .items(vec![gpui::MenuItem::action("About", ZoomAction)]),
                ],
            );
        },
    );

    collapse_with_measured_budget(cx, &mut harness);
    bounds(&mut harness.visual, "yard-menu-bar-overflow");
    let (_, _, bar_items) = bar_a11y(&mut harness.visual);
    assert_eq!(bar_items.len(), 1);
    assert_eq!(bar_items[0].1.label(), Some("Application menu"));
    assert!(bar_items[0].1.supports_action(A11yAction::Expand));
    assert!(bar_items[0].1.supports_action(A11yAction::Collapse));

    // Note: GPUI's TestPlatform never activates AccessKit and Window::handle_a11y_action is
    // pub(crate); once yard_shell and yard_ui::Menu expose a11y action dispatch helpers, also
    // drive this path via Action::Expand on "Application menu", Action::Expand on "File", and
    // Action::Click on "New".
    click(&mut harness.visual, "yard-menu-bar-overflow");
    let (_, _, top_rows) = menu_a11y(&mut harness.visual);
    let file_row = &top_rows
        .iter()
        .find(|(_, node)| node.label() == Some("File"))
        .expect("File submenu row")
        .1;
    assert_eq!(file_row.has_popup(), Some(HasPopup::Menu));
    assert_eq!(file_row.is_expanded(), Some(false));
    assert!(
        file_row.supports_action(A11yAction::Expand),
        "collapsed bar File submenu row must support Action::Expand"
    );
    assert!(
        file_row.supports_action(A11yAction::Collapse),
        "collapsed bar File submenu row must support Action::Collapse"
    );

    let tools_row = &top_rows
        .iter()
        .find(|(_, node)| node.label() == Some("Tools"))
        .expect("disabled Tools submenu row")
        .1;
    assert!(tools_row.is_disabled());
    assert!(!tools_row.supports_action(A11yAction::Expand));
    assert!(!tools_row.supports_action(A11yAction::Collapse));

    // Pointer-opened overflow menu has no row selected until `down` selects "File".
    press_key(&mut harness.visual, "down");
    press_key(&mut harness.visual, "right");
    bounds(&mut harness.visual, "menu-submenu");
    let (_, _, sub_rows) = submenu_a11y(&mut harness.visual);
    assert_eq!(sub_rows[0].1.label(), Some("New"));
    assert!(sub_rows[0].1.supports_action(A11yAction::Click));

    press_key(&mut harness.visual, "enter");
    assert!(harness.visual.debug_bounds("menu-surface").is_none());
    assert_eq!(hits.get(), 1);
}

#[gpui::test]
fn oversized_window_title_does_not_clip_collapsed_menu_bar_trigger(cx: &mut TestAppContext) {
    let mut harness = setup_with(cx, Bars::default(), size(px(1000.), px(600.)), |cx, _| {
        yard_shell::set_window_title(cx, "Short");
        cx.on_action(|_: &NewFileAction, _| {});
        cx.on_action(|_: &EditAction, _| {});
        cx.on_action(|_: &ZoomAction, _| {});
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("File").items(vec![gpui::MenuItem::action("New", NewFileAction)]),
                gpui::Menu::new("Edit").items(vec![gpui::MenuItem::action("Edit", EditAction)]),
                gpui::Menu::new("View").items(vec![gpui::MenuItem::action("Zoom", ZoomAction)]),
                gpui::Menu::new("Window")
                    .items(vec![gpui::MenuItem::action("Minimize", ZoomAction)]),
                gpui::Menu::new("Help").items(vec![gpui::MenuItem::action("About", ZoomAction)]),
            ],
        );
    });

    collapse_with_measured_budget(cx, &mut harness);
    let baseline = bounds(&mut harness.visual, "yard-menu-bar-overflow");
    assert!(baseline.size.width > px(0.));

    // An oversized window title must not squeeze the left group so that the
    // compact "Application menu" trigger is clipped.
    let wide_title = "Oversized Window Title ".repeat(12);
    cx.update(|cx| yard_shell::set_window_title(cx, &wide_title));
    draw(&mut harness.visual);

    let title_bar = bounds(&mut harness.visual, "yard-title-bar");
    let title_left = bounds(&mut harness.visual, "yard-title-left");
    let overflow = bounds(&mut harness.visual, "yard-menu-bar-overflow");
    let [left_caption, right_caption] = harness
        .visual
        .update(|window, cx| yard_ui::caption_footprint(window, cx));

    assert!(
        overflow.size.width >= baseline.size.width,
        "compact trigger shrank from {:?} to {:?}",
        baseline.size.width,
        overflow.size.width
    );
    assert_inside(title_left, overflow);
    assert!(
        overflow.left() >= title_bar.left() + left_caption,
        "compact trigger {overflow:?} overlapped left caption clearance {left_caption:?}"
    );
    assert!(
        overflow.right() <= title_bar.right() - right_caption,
        "compact trigger {overflow:?} overlapped right caption clearance {right_caption:?}"
    );

    click(&mut harness.visual, "yard-menu-bar-overflow");
    bounds(&mut harness.visual, "menu-surface");
}

#[derive(Clone, Default)]
struct RecordingTextSystem {
    lines: std::sync::Arc<std::sync::Mutex<Vec<(String, Pixels)>>>,
    glyphs: std::sync::Arc<std::sync::Mutex<Vec<(gpui::GlyphId, Pixels)>>>,
}

impl RecordingTextSystem {
    fn clear(&self, cx: &TestAppContext) {
        self.lines.lock().unwrap_or_else(|e| e.into_inner()).clear();
        cx.read(|cx| cx.text_system().add_fonts(vec![]).unwrap());
    }

    fn snapshot(&self) -> Vec<String> {
        self.shaped().into_iter().map(|(text, _)| text).collect()
    }

    fn shaped(&self) -> Vec<(String, Pixels)> {
        self.lines.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl gpui::PlatformTextSystem for RecordingTextSystem {
    fn add_fonts(&self, fonts: Vec<std::borrow::Cow<'static, [u8]>>) -> gpui::Result<()> {
        gpui::NoopTextSystem.add_fonts(fonts)
    }

    fn all_font_names(&self) -> Vec<String> {
        gpui::NoopTextSystem.all_font_names()
    }

    fn font_id(&self, descriptor: &gpui::Font) -> gpui::Result<gpui::FontId> {
        gpui::NoopTextSystem.font_id(descriptor)
    }

    fn font_metrics(&self, font_id: gpui::FontId) -> gpui::FontMetrics {
        gpui::NoopTextSystem.font_metrics(font_id)
    }

    fn typographic_bounds(
        &self,
        font_id: gpui::FontId,
        glyph_id: gpui::GlyphId,
    ) -> gpui::Result<Bounds<f32>> {
        gpui::NoopTextSystem.typographic_bounds(font_id, glyph_id)
    }

    fn advance(&self, font_id: gpui::FontId, glyph_id: gpui::GlyphId) -> gpui::Result<Size<f32>> {
        gpui::NoopTextSystem.advance(font_id, glyph_id)
    }

    fn glyph_for_char(&self, font_id: gpui::FontId, ch: char) -> Option<gpui::GlyphId> {
        gpui::NoopTextSystem.glyph_for_char(font_id, ch)
    }

    fn glyph_raster_bounds(
        &self,
        params: &gpui::RenderGlyphParams,
    ) -> gpui::Result<Bounds<gpui::DevicePixels>> {
        self.glyphs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((params.glyph_id, params.font_size));
        gpui::NoopTextSystem.glyph_raster_bounds(params)
    }

    fn rasterize_glyph(
        &self,
        params: &gpui::RenderGlyphParams,
        raster_bounds: Bounds<gpui::DevicePixels>,
    ) -> gpui::Result<(Size<gpui::DevicePixels>, Vec<u8>)> {
        gpui::NoopTextSystem.rasterize_glyph(params, raster_bounds)
    }

    fn layout_line(
        &self,
        text: &str,
        font_size: Pixels,
        runs: &[gpui::FontRun],
    ) -> gpui::LineLayout {
        self.lines
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((text.to_owned(), font_size));
        let mut line = gpui::NoopTextSystem.layout_line(text, font_size, runs);
        for run in &mut line.runs {
            let mut glyphs = std::mem::take(&mut run.glyphs).into_vec();
            for glyph in &mut glyphs {
                glyph.id = gpui::GlyphId(u32::from(text[glyph.index..].chars().next().unwrap()));
            }
            run.glyphs = gpui::ShapedGlyphs::from_vec(glyphs);
        }
        line
    }

    fn recommended_rendering_mode(
        &self,
        font_id: gpui::FontId,
        font_size: Pixels,
    ) -> gpui::TextRenderingMode {
        gpui::NoopTextSystem.recommended_rendering_mode(font_id, font_size)
    }
}

#[test]
fn drawn_bar_localizes_window_menu_in_vi_locale() {
    let recorder = RecordingTextSystem::default();
    let cx = TestAppContext::build_with_text_system(
        gpui::TestDispatcher::new(0),
        None,
        std::sync::Arc::new(recorder.clone()),
    );
    let localized = cx.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_ui::init(cx);
        yard_shell::init(cx);
        if cfg!(target_os = "macos") {
            yard_shell::force_menu_bar(cx, true);
        } else {
            yard_shell::register_menu_bar(cx);
        }
        yard_shell::configure_bars(cx, Bars::default());
        yard_i18n::set_system_locale_for_tests(cx, Some("vi"));
        assert_eq!(yard_i18n::locale(cx).as_ref(), "vi");

        let ext = Extension::new(cx, "menu-bar-i18n").unwrap();
        ext.register(cx, "menu-bar-i18n.body", &[], |_, _, _, cx| {
            cx.new(|_| SidePanel).into()
        });
        ext.place_root(cx, "menu-bar-i18n-root", "yard.row");
        ext.place(
            cx,
            "menu-bar-i18n-body",
            "menu-bar-i18n.body",
            "menu-bar-i18n-root",
            "children",
        );

        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("Tệp").items(vec![gpui::MenuItem::action("Mới", FirstAction)]),
                gpui::Menu::new("Window")
                    .items(vec![gpui::MenuItem::action("Thu nhỏ", ZoomAction)]),
            ],
        );

        let localized = yard_i18n::t(cx, "yard_shell.window");
        assert_ne!(
            localized.as_ref(),
            "Window",
            "yard_shell.window must resolve to the Vietnamese translation in vi locale"
        );
        localized
    });

    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        cx.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        cx.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    cx.simulate_window_resize(window.into(), size(px(1000.), px(600.)));
    let mut visual = VisualTestContext::from_window(window.into(), &cx);
    visual.update(|window, _| window.activate_window());
    draw(&mut visual);

    recorder.clear(&cx);
    draw(&mut visual);

    bounds(&mut visual, "app-menu-1");
    let (_, _, bar_items) = bar_a11y(&mut visual);
    let a11y_names: Vec<Option<&str>> = bar_items.iter().map(|(_, node)| node.label()).collect();
    let drawn = recorder.snapshot();

    // Only the forced macOS path translates the native "Window" menu name; on Linux and
    // Windows, a caller-supplied menu literally named "Window" keeps its given name.
    if cfg!(target_os = "macos") {
        assert_eq!(
            a11y_names,
            [Some("Tệp"), Some(localized.as_ref())],
            "forced macOS bar accessibility name kept English \"Window\" instead of yard_shell.window ({localized:?})"
        );
        assert!(
            drawn.iter().any(|line| line == localized.as_ref()),
            "forced macOS bar label did not render localized yard_shell.window ({localized:?}), shaped lines: {drawn:?}"
        );
        assert!(
            !drawn.iter().any(|line| line == "Window"),
            "forced macOS bar label still rendered English \"Window\" in vi locale, shaped lines: {drawn:?}"
        );
    } else {
        assert_eq!(
            a11y_names,
            [Some("Tệp"), Some("Window")],
            "non-macOS bar accessibility name renamed caller \"Window\" menu to {a11y_names:?}"
        );
        assert!(
            drawn.iter().any(|line| line == "Window"),
            "non-macOS bar label did not preserve caller \"Window\" name, shaped lines: {drawn:?}"
        );
        assert!(
            !drawn.iter().any(|line| line == localized.as_ref()),
            "non-macOS bar label unexpectedly translated caller \"Window\" to {localized:?}, shaped lines: {drawn:?}"
        );

        cx.update(|cx| yard_shell::force_menu_bar(cx, true));
        recorder.clear(&cx);
        draw(&mut visual);
        let (_, _, forced_items) = bar_a11y(&mut visual);
        let forced_names: Vec<Option<&str>> =
            forced_items.iter().map(|(_, node)| node.label()).collect();
        assert_eq!(
            forced_names,
            [Some("Tệp"), Some("Window")],
            "non-macOS bar must keep caller \"Window\" title even when forced"
        );
    }
}

#[gpui::test]
fn app_menu_bar_rows_share_context_menu_geometry_and_hit_bounds(cx: &mut TestAppContext) {
    use gpui::accesskit::Rect;

    for (density, font) in [
        ("compact", 16.),
        ("default", 16.),
        ("comfortable", 16.),
        ("default", 24.),
    ] {
        let mut app = cx.new_app();
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("settings.json");
        let settings = serde_json::json!({
            "theme": { "ui_density": density, "ui_font_size": font, "mode": "dark" }
        });
        std::fs::write(&path, settings.to_string()).unwrap();
        let hits = Rc::new(Cell::new(0));
        let action_hits = hits.clone();
        let mut harness = setup(&mut app, |cx, _| {
            yard_settings::init(cx);
            yard_settings::load(cx, path);
            yard_ui::apply_theme_setting(cx);
            assert_eq!(yard_ui::ui_font_size(cx), px(font));
            cx.on_action(move |_: &FirstAction, _| action_hits.set(action_hits.get() + 1));
            cx.on_action(|_: &SecondAction, _| {});
            yard_shell::set_menus(
                cx,
                vec![gpui::Menu::new("File").items(vec![
                    gpui::MenuItem::action("First", FirstAction),
                    gpui::MenuItem::separator(),
                    gpui::MenuItem::action("Second", SecondAction),
                ])],
            );
        });

        let visual = &mut harness.visual;
        let selectors = ["menu-row-0", "menu-row-1", "menu-row-2"];
        visual.update(|window, cx| {
            Menu::new("metric-context-reference")
                .entry("First", |_, _| {})
                .separator()
                .entry("Second", |_, _| {})
                .open(window, cx, point(px(40.), px(130.)));
        });
        draw(visual);
        let reference = selectors.map(|selector| bounds(visual, selector).size.height);
        press_key(visual, "escape");

        click(visual, "app-menu-0");
        let rows = selectors.map(|selector| bounds(visual, selector));
        assert_eq!(
            rows.map(|row| row.size.height),
            reference,
            "{density}, {font}"
        );
        assert!(rows[1].size.height < rows[0].size.height, "{rows:?}");
        let scale = visual.update(|window, _| window.scale_factor());
        let scaled = |value: Pixels| f64::from(value.as_f32() * scale);
        let (_, _, nodes) = menu_a11y(visual);
        assert_eq!(nodes.len(), rows.len());
        for ((_, node), row) in nodes.iter().zip(rows) {
            assert_eq!(
                node.bounds(),
                Some(Rect::new(
                    scaled(row.left()),
                    scaled(row.top()),
                    scaled(row.right()),
                    scaled(row.bottom()),
                )),
                "{density}, {font}: {:?}",
                node.role(),
            );
        }

        let [entry, separator, _] = rows;
        for (y, expected) in [
            (separator.top() + px(0.5), 0),
            (entry.bottom() - px(0.5), 1),
        ] {
            visual.simulate_click(point(entry.center().x, y), Modifiers::default());
            draw(visual);
            assert_eq!(hits.get(), expected, "{density}, {font}, y={y:?}");
        }
    }
}

#[test]
fn top_level_menu_buttons_draw_small_subtle_labels_with_four_pixel_gaps() {
    let recorder = RecordingTextSystem::default();
    let mut cx = TestAppContext::build_with_text_system(
        gpui::TestDispatcher::new(0),
        None,
        std::sync::Arc::new(recorder.clone()),
    );
    let labels = ["♠File", "♣Edit", "♦View"];
    let mut harness = setup(&mut cx, |cx, _| {
        yard_shell::set_menus(
            cx,
            labels
                .map(|name| {
                    gpui::Menu::new(name).items(vec![gpui::MenuItem::action("New", FirstAction)])
                })
                .into(),
        );
    });
    let visual = &mut harness.visual;
    let selectors = ["app-menu-0", "app-menu-1", "app-menu-2"];
    let buttons = selectors.map(|selector| bounds(visual, selector));
    let drawn = recorder
        .glyphs
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    for (label, trigger) in labels.into_iter().zip(buttons) {
        // The distinctive first glyph is unique to its visible menu label. The
        // overflow measurement shapes this text but never requests a raster.
        let marker = gpui::GlyphId(u32::from(label.chars().next().unwrap()));
        let sizes: Vec<_> = drawn
            .iter()
            .filter_map(|(glyph, size)| (*glyph == marker).then_some(*size))
            .collect();
        assert!(
            !sizes.is_empty() && sizes.iter().all(|size| *size == px(12.)),
            "{label} requested glyph rasters at {sizes:?}",
        );
        let expected =
            gpui::PlatformTextSystem::layout_line(&gpui::NoopTextSystem, label, px(12.), &[]).width;
        let visible_width = trigger.size.width - px(8.);
        assert!(
            (visible_width - expected).as_f32().abs() <= 1.,
            "{label} occupies {visible_width:?} inside {trigger:?}, wanted {expected:?}"
        );
    }
    for pair in buttons.windows(2) {
        assert_eq!(pair[1].left() - pair[0].right(), px(4.), "{pair:?}");
    }

    let fill = |visual: &mut VisualTestContext| {
        visual.update(|window, _| {
            window.painted_quads().into_iter().find_map(|quad| {
                let area = quad
                    .bounds
                    .map(|pixel| px(pixel.as_f32() / window.scale_factor()));
                (area.left() == buttons[0].left()
                    && area.right() == buttons[0].right()
                    && area.contains(&buttons[0].center())
                    && !quad.background.is_transparent())
                .then_some(quad.background)
            })
        })
    };

    visual.simulate_mouse_move(point(px(800.), px(400.)), None, Modifiers::default());
    draw(visual);
    assert!(fill(visual).is_none(), "Subtle rests without a fill");
    hover(visual, selectors[0]);
    let hovered = visual.read(|cx| yard_ui::color("ghost_element_hover", cx).unwrap());
    assert_eq!(fill(visual), Some(gpui::Background::from(hovered)));
}

#[gpui::test]
fn top_level_menu_buttons_paint_the_theme_subtle_resting_fill(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("settings.json");
    std::fs::write(&path, r##"{"theme":{"mode":"dark","color_customizations":{"ghost_element_background":"#277455"}}}"##).unwrap();
    let mut harness = setup(cx, |cx, _| {
        yard_settings::init(cx);
        yard_settings::load(cx, path);
        yard_ui::apply_theme_setting(cx);
        yard_shell::set_menus(
            cx,
            vec![gpui::Menu::new("File").items(vec![gpui::MenuItem::action("New", FirstAction)])],
        );
    });
    let visual = &mut harness.visual;
    visual.simulate_mouse_move(point(px(800.), px(400.)), None, Modifiers::default());
    draw(visual);
    let button = bounds(visual, "app-menu-0");
    visual.update(|window, cx| {
        let resting = yard_ui::color("ghost_element_background", cx).unwrap();
        assert_eq!(resting, gpui::rgb(0x277455).into());
        let scale = window.scale_factor();
        assert!(
            window.painted_quads().into_iter().any(|quad| {
                let painted = quad.bounds.map(|pixel| px(pixel.as_f32() / scale));
                painted == button && quad.background == gpui::Background::from(resting)
            }),
            "resting Subtle fill {resting:?} was not painted in {button:?}"
        );
    });
}

#[derive(Clone, Default)]
struct RecordShadows {
    shadows: Rc<RefCell<Vec<gpui::Shadow>>>,
    atlas: std::sync::Arc<gpui::HeadlessAtlas>,
}

impl gpui::PlatformHeadlessRenderer for RecordShadows {
    fn render_scene_to_image(
        &mut self,
        scene: &gpui::Scene,
        _: Size<gpui::DevicePixels>,
    ) -> gpui::Result<gpui::BgraImage> {
        self.shadows.replace(scene.shadows.clone());
        gpui::BgraImage::from_bgra(1, 1, vec![0; 4])
    }

    fn render_scene(&mut self, _: &gpui::Scene, _: Size<gpui::DevicePixels>) -> gpui::Result<()> {
        Ok(())
    }

    fn sprite_atlas(&self) -> std::sync::Arc<dyn gpui::PlatformAtlas> {
        self.atlas.clone()
    }
}

struct RaisedSurfaces {
    root: FocusHandle,
    toast: Entity<yard_ui::ToastLayer>,
}

impl Render for RaisedSurfaces {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .relative()
            .track_focus(&self.root)
            .child(
                div()
                    .absolute()
                    .top(px(12.))
                    .left(px(40.))
                    .child(Popover::new(
                        "frame-popover",
                        Button::new("frame-trigger", "Preview"),
                        |_, cx| cx.new(|cx| Surface::new("frame-popover-content", cx)),
                    )),
            )
            .child(
                div().absolute().top(px(12.)).left(px(230.)).child(
                    yard_ui::Dropdown::new(
                        "frame-dropdown",
                        "Choice",
                        vec!["First".into(), "Second".into()],
                        None,
                    )
                    .on_select(|_, _, _| {}),
                ),
            )
            .child(
                yard_ui::raised_frame(div(), cx)
                    .absolute()
                    .top(px(120.))
                    .left(px(550.))
                    .w(px(110.))
                    .h(px(70.)),
            )
            .child(self.toast.clone())
            .child(yard_ui::render_menu_overlay(&self.root, window, cx))
    }
}

fn click_surface_trigger(window: &mut Window, cx: &mut App, x: f32) {
    let position = point(px(x), px(22.));
    window.dispatch_event(
        gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
            button: MouseButton::Left,
            position,
            click_count: 1,
            ..Default::default()
        }),
        cx,
    );
    window.dispatch_event(
        gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
            button: MouseButton::Left,
            position,
            click_count: 1,
            ..Default::default()
        }),
        cx,
    );
}

#[test]
fn menu_popover_dropdown_and_toast_paint_the_same_level_two_frame() {
    let recorder = RecordShadows::default();
    let capture = recorder.clone();
    let mut cx = gpui::HeadlessAppContext::with_platform(
        std::sync::Arc::new(gpui::NoopTextSystem),
        std::sync::Arc::new(()),
        move || Ok(Some(Box::new(capture.clone()))),
    );
    cx.update(|cx| {
        yard_ui::init(cx);
        cx.set_reduce_motion(true);
    });
    let window = cx
        .open_window(size(px(730.), px(490.)), |_, cx| {
            cx.new(|cx| RaisedSurfaces {
                root: cx.focus_handle(),
                toast: cx.new(|_| yard_ui::ToastLayer::new()),
            })
        })
        .unwrap();

    let frame =
        |window: &mut Window, cx: &mut App, name: &str, in_region: fn(Bounds<Pixels>) -> bool| {
            window.refresh();
            window.draw(cx).clear(cx);
            window.render_to_image().unwrap();
            let scale = window.scale_factor();
            let background = yard_ui::color("elevated_surface_background", cx).unwrap();
            let border = yard_ui::color("border_variant", cx).unwrap();
            let quads = quads::reconstruct_quads(&window.painted_quads());
            let surface = quads
                .iter()
                .find(|quad| {
                    in_region(quad.bounds.map(|pixel| px(pixel.as_f32() / scale)))
                        && quad.background == gpui::Background::from(background)
                })
                .unwrap_or_else(|| panic!("{name} must paint the elevated surface background"));
            let edge = quads
                .iter()
                .find(|quad| quad.bounds == surface.bounds && quad.border_color == border)
                .unwrap_or_else(|| panic!("{name} must paint a border_variant outline"));
            assert_eq!(edge.corner_radii, surface.corner_radii, "{name}");
            for width in [
                edge.border_widths.top,
                edge.border_widths.right,
                edge.border_widths.bottom,
                edge.border_widths.left,
            ] {
                assert_eq!(width.as_f32() / scale, 1., "{name}");
            }
            let shadows: Vec<_> = recorder
                .shadows
                .borrow()
                .iter()
                .filter(|shadow| {
                    // GPUI 0.3 stores `(bounds + offset).dilate(spread)` in `shape_bounds`
                    // (covered to integer pixels) and `shape_bounds.dilate(blur * 3)` in `bounds`.
                    let outer = shadow.shape_bounds;
                    let inner = surface.bounds;
                    outer.left() <= inner.right()
                        && outer.right() >= inner.left()
                        && outer.top() <= inner.bottom()
                        && outer.bottom() >= inner.top()
                        && (outer.left() - inner.left()).as_f32().abs() <= 20.
                        && (outer.top() - inner.top()).as_f32().abs() <= 20.
                        && (outer.size.width - inner.size.width).as_f32().abs() <= 2.
                        && (outer.size.height - inner.size.height).as_f32().abs() <= 2.
                })
                .map(|shadow| {
                    let offset = (shadow.shape_bounds.origin - surface.bounds.origin)
                        .map(|coordinate| coordinate.as_f32() / scale);
                    assert_eq!(
                        shadow.bounds,
                        shadow.shape_bounds.dilate(shadow.blur_radius * 3.),
                        "{name}"
                    );
                    assert_eq!(shadow.shape_corner_radii, surface.corner_radii, "{name}");
                    (
                        offset,
                        shadow.blur_radius.as_f32() / scale,
                        shadow.color,
                        u32::from(shadow.inset.as_bool()),
                    )
                })
                .collect();
            (surface.corner_radii, shadows)
        };

    let toast = window
        .update(&mut cx, |host, window, cx| {
            window.activate_window();
            window.set_rem_size(yard_ui::ui_font_size(cx));
            host.root.focus(window, cx);
            host.toast.clone()
        })
        .unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        let reference = frame(window, cx, "raised_frame", |area| area.left() >= px(550.));
        assert_eq!(reference.0.top_left.as_f32() / window.scale_factor(), 8.);
        assert_eq!(
            reference.1,
            [
                (point(0., 2.), 3., gpui::hsla(0., 0., 0., 0.12), 0),
                (point(0., 1.), 0., gpui::hsla(0., 0., 0., 0.06), 0),
            ],
        );

        Menu::new("frame-menu")
            .entry("Open", |_, _| {})
            .open(window, cx, point(px(40.), px(130.)));
        let upper_left = |area: Bounds<Pixels>| area.left() < px(180.) && area.top() < px(300.);
        assert_eq!(frame(window, cx, "menu", upper_left), reference);
        yard_ui::close_window_overlay(window, cx, yard_ui::OverlayCloseReason::Escape);

        window.refresh();
        window.draw(cx).clear(cx);
        click_surface_trigger(window, cx, 55.);
        assert_eq!(frame(window, cx, "popover", upper_left), reference);
        yard_ui::close_window_overlay(window, cx, yard_ui::OverlayCloseReason::Escape);

        window.refresh();
        window.draw(cx).clear(cx);
        click_surface_trigger(window, cx, 245.);
        assert_eq!(
            frame(window, cx, "dropdown", |area| area.left() >= px(180.)
                && area.left() < px(550.)
                && area.top() < px(300.)),
            reference,
        );

        toast.update(cx, |layer, cx| {
            layer.show_toast(yard_ui::Toast::new(yard_ui::ToastKind::Info, "Saved"), cx)
        });
        assert_eq!(
            frame(window, cx, "toast", |area| area.top() >= px(350.)),
            reference
        );
    })
    .unwrap();
}

type FrameSignature = (
    gpui::Corners<gpui::ScaledPixels>,
    Vec<(Point<f32>, f32, gpui::Hsla, u32)>,
);

struct PaintedFrame {
    bounds: Bounds<Pixels>,
    signature: FrameSignature,
}

fn shadows_near(
    recorder: &RecordShadows,
    surface_bounds: Bounds<gpui::ScaledPixels>,
    scale: f32,
    corner_radii: gpui::Corners<gpui::ScaledPixels>,
    name: &str,
) -> Vec<(Point<f32>, f32, gpui::Hsla, u32)> {
    recorder
        .shadows
        .borrow()
        .iter()
        .filter(|shadow| {
            // GPUI 0.3 stores `(bounds + offset).dilate(spread)` in `shape_bounds`
            // (covered to integer pixels) and `shape_bounds.dilate(blur * 3)` in `bounds`.
            let outer = shadow.shape_bounds;
            outer.left() <= surface_bounds.right()
                && outer.right() >= surface_bounds.left()
                && outer.top() <= surface_bounds.bottom()
                && outer.bottom() >= surface_bounds.top()
                && (outer.left() - surface_bounds.left()).as_f32().abs() <= 20.
                && (outer.top() - surface_bounds.top()).as_f32().abs() <= 20.
                && (outer.size.width - surface_bounds.size.width)
                    .as_f32()
                    .abs()
                    <= 2.
                && (outer.size.height - surface_bounds.size.height)
                    .as_f32()
                    .abs()
                    <= 2.
        })
        .map(|shadow| {
            let offset = (shadow.shape_bounds.origin - surface_bounds.origin)
                .map(|coordinate| coordinate.as_f32() / scale);
            assert_eq!(
                shadow.bounds,
                shadow.shape_bounds.dilate(shadow.blur_radius * 3.),
                "{name}"
            );
            assert_eq!(shadow.shape_corner_radii, corner_radii, "{name}");
            (
                offset,
                shadow.blur_radius.as_f32() / scale,
                shadow.color,
                u32::from(shadow.inset.as_bool()),
            )
        })
        .collect()
}

fn draw_with_shadows(window: &mut Window, cx: &mut App) {
    window.refresh();
    window.draw(cx).clear(cx);
    window.render_to_image().unwrap();
}

fn painted_frames_in(
    window: &mut Window,
    cx: &mut App,
    recorder: &RecordShadows,
    name: &str,
    in_region: impl Fn(Bounds<Pixels>) -> bool,
) -> Vec<PaintedFrame> {
    draw_with_shadows(window, cx);
    let scale = window.scale_factor();
    let background = yard_ui::color("elevated_surface_background", cx).unwrap();
    let border = yard_ui::color("border_variant", cx).unwrap();
    let quads = quads::reconstruct_quads(&window.painted_quads());
    quads
        .iter()
        .filter_map(|surface| {
            let logical = surface.bounds.map(|pixel| px(pixel.as_f32() / scale));
            if !in_region(logical) || surface.background != gpui::Background::from(background) {
                return None;
            }
            let edge = quads
                .iter()
                .find(|quad| quad.bounds == surface.bounds && quad.border_color == border)?;
            assert_eq!(edge.corner_radii, surface.corner_radii, "{name}");
            for width in [
                edge.border_widths.top,
                edge.border_widths.right,
                edge.border_widths.bottom,
                edge.border_widths.left,
            ] {
                assert_eq!(width.as_f32() / scale, 1., "{name}");
            }
            let shadows = shadows_near(recorder, surface.bounds, scale, surface.corner_radii, name);
            Some(PaintedFrame {
                bounds: logical,
                signature: (surface.corner_radii, shadows),
            })
        })
        .collect()
}

fn assert_bounds_near(actual: Bounds<Pixels>, expected: Bounds<Pixels>, name: &str) {
    assert!(
        (actual.origin.x - expected.origin.x).abs() <= px(1.)
            && (actual.origin.y - expected.origin.y).abs() <= px(1.)
            && (actual.size.width - expected.size.width).abs() <= px(1.)
            && (actual.size.height - expected.size.height).abs() <= px(1.),
        "{name}: frame bounds {actual:?} did not match popup surface bounds {expected:?}"
    );
}

struct BarePopupContent {
    focus: FocusHandle,
    width: f32,
    height: f32,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    far_bounds: Option<Rc<Cell<Option<Bounds<Pixels>>>>>,
}

impl EventEmitter<DismissEvent> for BarePopupContent {}

impl Focusable for BarePopupContent {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for BarePopupContent {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let bounds_slot = self.bounds.clone();
        let mut root = div()
            .id("bare-popup-content")
            .track_focus(&self.focus)
            .relative()
            .w(px(self.width))
            .h(px(self.height))
            .flex_shrink_0()
            .child(
                gpui::canvas(
                    move |bounds, _, _| {
                        bounds_slot.set(Some(bounds));
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .inset_0()
                .size_full(),
            );
        if let Some(far_slot) = &self.far_bounds {
            let far_slot = far_slot.clone();
            root = root.flex().flex_col().justify_end().child(
                div().h(px(16.)).w_full().child(
                    gpui::canvas(
                        move |bounds, _, _| {
                            far_slot.set(Some(bounds));
                        },
                        |_, (), _, _| {},
                    )
                    .size_full(),
                ),
            );
        }
        root
    }
}

struct ReferenceFrameBody {
    focus: FocusHandle,
}

impl Render for ReferenceFrameBody {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().relative().track_focus(&self.focus).child(
            yard_ui::raised_frame(div(), cx)
                .absolute()
                .top(px(40.))
                .left(px(420.))
                .w(px(110.))
                .h(px(70.)),
        )
    }
}

fn open_shell_with_shadows(
    viewport: Size<Pixels>,
    configure: impl FnOnce(&mut App, &Extension),
) -> (
    gpui::HeadlessAppContext,
    gpui::WindowHandle<Shell>,
    RecordShadows,
    FocusHandle,
) {
    let recorder = RecordShadows::default();
    let capture = recorder.clone();
    let mut cx = gpui::HeadlessAppContext::with_platform(
        std::sync::Arc::new(gpui::NoopTextSystem),
        std::sync::Arc::new(()),
        move || Ok(Some(Box::new(capture.clone()))),
    );
    let body_focus = cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_shell::configure_bars(cx, Bars::default());
        cx.set_reduce_motion(true);
        let focus = cx.focus_handle().tab_index(0).tab_stop(true);
        let body_focus = focus.clone();
        let ext = Extension::new(cx, "frame-probe").unwrap();
        ext.register(cx, "frame-probe.body", &[], move |_, _, _, cx| {
            let focus = body_focus.clone();
            cx.new(|_| ReferenceFrameBody { focus }).into()
        });
        ext.place_root(cx, "root", "frame-probe.body");
        configure(cx, &ext);
        focus
    });
    let window = cx.open_window(viewport, yard_shell::new_shell).unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        window.activate_window();
        window.set_rem_size(yard_ui::ui_font_size(cx));
        draw_with_shadows(window, cx);
    })
    .unwrap();
    (cx, window, recorder, body_focus)
}

fn dispatch_key(window: &mut Window, cx: &mut App, key: &'static str) {
    window.dispatch_event(
        gpui::PlatformInput::KeyDown(gpui::KeyDownEvent {
            keystroke: Keystroke::parse(key).unwrap(),
            is_held: false,
            prefer_character_input: false,
        }),
        cx,
    );
    window.dispatch_event(
        gpui::PlatformInput::KeyUp(KeyUpEvent {
            keystroke: Keystroke::parse(key).unwrap(),
        }),
        cx,
    );
}

fn open_bar_popup_by_keyboard(
    window: &mut Window,
    cx: &mut App,
    body_focus: &FocusHandle,
    opened: &Rc<Cell<Option<Bounds<Pixels>>>>,
) {
    body_focus.focus(window, cx);
    draw_with_shadows(window, cx);
    dispatch_key(window, cx, "f6");
    draw_with_shadows(window, cx);
    assert_ne!(
        window.focused(cx).as_ref(),
        Some(body_focus),
        "FocusNextRegion must move focus onto the status bar item"
    );
    dispatch_key(window, cx, "enter");
    draw_with_shadows(window, cx);
    assert!(
        opened.get().is_some(),
        "activating the bar item must open and draw its popup"
    );
}

#[test]
fn bar_item_popup_paints_the_same_level_two_frame_as_raised_frame() {
    let popup_bounds = Rc::new(Cell::new(None));
    let capture = popup_bounds.clone();
    let (mut cx, window, recorder, body_focus) =
        open_shell_with_shadows(size(px(640.), px(420.)), move |cx, ext| {
            ext.register_item(
                cx,
                Item::new("bare-popup")
                    .at(Bar::Status(Side::Left))
                    .text("Details")
                    .on_click(Click::popup(move |_, cx| {
                        let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                        let bounds = capture.clone();
                        cx.new(|_| BarePopupContent {
                            focus,
                            width: 180.,
                            height: 90.,
                            bounds,
                            far_bounds: None,
                        })
                        .into()
                    })),
            );
        });

    cx.update_window(window.into(), |_, window, cx| {
        let reference_frames = painted_frames_in(window, cx, &recorder, "raised_frame", |area| {
            area.left() >= px(400.)
        });
        assert_eq!(reference_frames.len(), 1, "expected one reference frame");
        let reference = &reference_frames[0];
        assert_eq!(
            reference.signature.0.top_left.as_f32() / window.scale_factor(),
            8.
        );
        assert_eq!(
            reference.signature.1,
            [
                (point(0., 2.), 3., gpui::hsla(0., 0., 0., 0.12), 0),
                (point(0., 1.), 0., gpui::hsla(0., 0., 0., 0.06), 0),
            ],
        );

        open_bar_popup_by_keyboard(window, cx, &body_focus, &popup_bounds);
        let content_bounds = popup_bounds.get().expect("popup content bounds");

        let popup_frames = painted_frames_in(window, cx, &recorder, "bar item popup", |area| {
            area.left() < px(400.)
        });
        assert_eq!(
            popup_frames.len(),
            1,
            "bar item popup must paint exactly one level-two raised frame"
        );
        assert_eq!(popup_frames[0].signature, reference.signature);
        assert_bounds_near(
            popup_frames[0].bounds,
            content_bounds.dilate(px(1.)),
            "bar item popup",
        );
    })
    .unwrap();
}

#[test]
fn background_jobs_popup_paints_exactly_one_level_two_frame() {
    let (mut cx, window, recorder, body_focus) =
        open_shell_with_shadows(size(px(800.), px(600.)), |cx, _| {
            yard_settings::init(cx);
            yard_i18n::init(cx);
            yard_shell::install_background_jobs_status(cx);
        });

    let reference = cx
        .update_window(window.into(), |_, window, cx| {
            body_focus.focus(window, cx);
            let reference_frames =
                painted_frames_in(window, cx, &recorder, "raised_frame", |area| {
                    area.left() >= px(400.) && area.top() < px(150.)
                });
            assert_eq!(reference_frames.len(), 1, "expected one reference frame");
            let show_jobs = window
                .available_actions(cx)
                .into_iter()
                .find(|action| action.name().rsplit("::").next() == Some("ShowBackgroundJobs"))
                .expect("ShowBackgroundJobs action");
            window.dispatch_action(show_jobs, cx);
            (
                reference_frames[0].bounds,
                reference_frames[0].signature.clone(),
            )
        })
        .unwrap();

    cx.update_window(window.into(), |_, window, cx| {
        draw_with_shadows(window, cx);
        let all_frames =
            painted_frames_in(window, cx, &recorder, "background jobs popup", |area| {
                area != reference.0
            });
        assert_eq!(
            all_frames.len(),
            1,
            "background jobs popup must paint exactly one level-two raised frame, got {}",
            all_frames.len()
        );
        assert_eq!(all_frames[0].signature, reference.1);
    })
    .unwrap();
}

#[test]
fn oversized_bar_item_popup_keeps_its_frame_inside_the_window_while_content_scrolls() {
    let popup_bounds = Rc::new(Cell::new(None));
    let far_bounds = Rc::new(Cell::new(None));
    let capture = popup_bounds.clone();
    let capture_far = far_bounds.clone();
    let viewport = size(px(640.), px(320.));
    let (mut cx, window, recorder, body_focus) =
        open_shell_with_shadows(viewport, move |cx, ext| {
            ext.register_item(
                cx,
                Item::new("tall-bare-popup")
                    .at(Bar::Status(Side::Left))
                    .text("Tall")
                    .on_click(Click::popup(move |_, cx| {
                        let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                        let bounds = capture.clone();
                        let far_bounds = capture_far.clone();
                        cx.new(|_| BarePopupContent {
                            focus,
                            width: 180.,
                            height: 600.,
                            bounds,
                            far_bounds: Some(far_bounds),
                        })
                        .into()
                    })),
            );
        });

    cx.update_window(window.into(), |_, window, cx| {
        let reference_frames = painted_frames_in(window, cx, &recorder, "raised_frame", |area| {
            area.left() >= px(400.)
        });
        assert_eq!(reference_frames.len(), 1, "expected one reference frame");
        let reference = &reference_frames[0];

        open_bar_popup_by_keyboard(window, cx, &body_focus, &popup_bounds);
        let frames_before = painted_frames_in(window, cx, &recorder, "oversized popup", |area| {
            area.left() < px(400.)
        });
        assert_eq!(
            frames_before.len(),
            1,
            "oversized bar item popup must paint exactly one level-two raised frame"
        );
        let frame_before = &frames_before[0];
        assert_eq!(frame_before.signature, reference.signature);
        let window_bounds = Bounds::new(point(px(0.), px(0.)), viewport);
        assert_eq!(
            window_bounds.intersect(&frame_before.bounds),
            frame_before.bounds,
            "popup frame must stay inside the window: {:?}",
            frame_before.bounds
        );

        let far_before = far_bounds.get().expect("far content bounds before scroll");
        assert!(
            far_before.top() >= frame_before.bounds.bottom(),
            "far content {far_before:?} should start below frame {:?}",
            frame_before.bounds
        );

        window.dispatch_event(
            gpui::PlatformInput::Scroll(gpui::ScrollEvent {
                position: frame_before.bounds.center(),
                delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-600.))),
                ..Default::default()
            }),
            cx,
        );
        draw_with_shadows(window, cx);

        let frames_after =
            painted_frames_in(window, cx, &recorder, "scrolled oversized popup", |area| {
                area.left() < px(400.)
            });
        assert_eq!(
            frames_after.len(),
            1,
            "scrolled bar item popup must still paint exactly one level-two raised frame"
        );
        assert_eq!(frames_after[0].signature, reference.signature);
        assert_eq!(frames_after[0].bounds, frame_before.bounds);

        let far_after = far_bounds.get().expect("far content bounds after scroll");
        assert_eq!(
            far_after.intersect(&frames_after[0].bounds),
            far_after,
            "far content {far_after:?} must scroll inside frame {:?}",
            frames_after[0].bounds
        );
    })
    .unwrap();
}
