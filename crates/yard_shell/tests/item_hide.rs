#[allow(dead_code)]
#[path = "../../yard_ui/tests/support/a11y.rs"]
mod a11y;

use futures::channel::oneshot;
use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Context, DismissEvent, EventEmitter, FocusHandle,
    Focusable, InteractiveElement, IntoElement, MouseButton, Pixels, Point, Render, Role, Styled,
    TestAppContext, VisualTestContext, Window, WindowOptions,
    accesskit::{Node, Toggled},
    div, point, px, size,
};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    fs,
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
};
use yard_shell::{
    Bar, Click, End, Extension, Item, JobResult, JobSpec, Page, PageBars, Side, Tab, Tabs,
};
use yard_test::{TestApp, press_key};
use yard_ui::{IconName, Menu};

struct Card {
    focus: Option<FocusHandle>,
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let card = div()
            .id("item-hide-card")
            .debug_selector(|| "item-hide-card".into())
            .size_full();
        match &self.focus {
            Some(focus) => card.track_focus(focus),
            None => card,
        }
    }
}

struct PopupPanel {
    focus: FocusHandle,
    dropped: Rc<AtomicBool>,
}

impl Focusable for PopupPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EventEmitter<DismissEvent> for PopupPanel {}

impl Drop for PopupPanel {
    fn drop(&mut self) {
        self.dropped.store(true, Ordering::SeqCst);
    }
}

impl Render for PopupPanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("item-hide-popup")
            .w(px(160.))
            .h(px(80.))
            .flex_shrink_0()
            .track_focus(&self.focus)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MenuRow {
    role: Role,
    label: String,
    disabled: bool,
    toggled: Option<Toggled>,
}

fn selector(name: String) -> &'static str {
    Box::leak(name.into_boxed_str())
}

fn tour_init(cx: &mut App, ext: &Extension) {
    ext.register(cx, "tour.card", &[], |_, _, _, cx| {
        let focus = cx.focus_handle().tab_index(0).tab_stop(true);
        cx.new(|_| Card { focus: Some(focus) }).into()
    });
    ext.place_root(cx, "root", "tour.card");
}

fn boot(
    cx: &mut TestAppContext,
    settings: Value,
    setup: impl FnOnce(&mut App, &Extension),
) -> (TestApp, VisualTestContext, Extension) {
    let app = TestApp::builder()
        .settings(settings)
        .extension("tour", tour_init)
        .boot(cx);
    let ext = cx.update(|cx| {
        let ext = Extension::new(cx, "items").unwrap();
        setup(cx, &ext);
        ext
    });
    cx.simulate_window_resize(app.window().into(), size(px(800.), px(600.)));
    let mut visual = app.visual(cx);
    visual.simulate_accessibility_activation();
    visual.update(|window, _| window.activate_window());
    app.draw(cx);
    (app, visual, ext)
}

fn open_second_window(cx: &mut TestAppContext) -> (AnyWindowHandle, VisualTestContext) {
    let open = cx.update(|cx| cx.open_window(WindowOptions::default(), yard_shell::new_shell));
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(open.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let window: AnyWindowHandle = slot
        .borrow_mut()
        .take()
        .expect("second window open task completed")
        .unwrap()
        .into();
    cx.simulate_window_resize(window, size(px(800.), px(600.)));
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.simulate_accessibility_activation();
    draw_window(window, cx);
    (window, visual)
}

fn draw_window(window: AnyWindowHandle, cx: &mut TestAppContext) {
    cx.run_until_parked();
    window
        .update(cx, |_, window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn bounds(visual: &mut VisualTestContext, sel: &str) -> Bounds<Pixels> {
    visual
        .debug_bounds(selector(sel.to_owned()))
        .unwrap_or_else(|| panic!("missing debug bounds for {sel}"))
}

fn right_click_point(
    window: AnyWindowHandle,
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    at: Point<Pixels>,
) {
    visual.simulate_mouse_move(at, None, Default::default());
    visual.simulate_mouse_down(at, MouseButton::Right, Default::default());
    visual.simulate_mouse_up(at, MouseButton::Right, Default::default());
    draw_window(window, cx);
}

fn right_click(
    window: AnyWindowHandle,
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    sel: &str,
) {
    let at = bounds(visual, sel).center();
    right_click_point(window, cx, visual, at);
}

fn open_menu_rows(visual: &mut VisualTestContext) -> Vec<MenuRow> {
    let (_, _, rows) = visual
        .update(|window, cx| Menu::a11y_nodes(window, cx))
        .expect("status bar context menu must be open");
    rows.into_iter()
        .map(|(_, node): (_, Node)| MenuRow {
            role: node.role(),
            label: node.label().unwrap_or_default().to_owned(),
            disabled: node.is_disabled(),
            toggled: node.toggled(),
        })
        .collect()
}

fn assert_menu_closed(visual: &mut VisualTestContext) {
    assert!(
        visual.update(|window, cx| Menu::a11y_nodes(window, cx).is_none()),
        "menu must be closed"
    );
}

fn click_menu_entry(
    window: AnyWindowHandle,
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    label: &str,
) {
    let rows = open_menu_rows(visual);
    let index = rows
        .iter()
        .position(|row| row.label == label)
        .unwrap_or_else(|| panic!("menu entry {label:?} missing from {rows:?}"));
    assert!(
        !rows[index].disabled,
        "menu entry {label:?} must be enabled: {rows:?}"
    );
    let row_bounds = bounds(visual, &format!("menu-row-{index}"));
    visual.simulate_click(row_bounds.center(), Default::default());
    draw_window(window, cx);
}

fn read_settings(app: &TestApp) -> Value {
    let bytes = fs::read(app.paths().settings_file()).expect("settings file exists");
    serde_json::from_slice(&bytes).expect("settings file is valid JSON")
}

fn hidden_items_in_file(app: &TestApp) -> Vec<String> {
    let value = read_settings(app);
    value
        .get("status_bar")
        .and_then(|section| section.get("hidden_items"))
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|item| item.as_str().expect("string id").to_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn status_bar_absent(visual: &mut VisualTestContext) -> bool {
    visual
        .debug_bounds("yard-status-bar")
        .is_none_or(|b| b.size.height == px(0.))
}

fn focus_status_item(
    window: AnyWindowHandle,
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    expected_label: &str,
) -> gpui::FocusHandle {
    let card = bounds(visual, "item-hide-card").center();
    visual.simulate_click(card, Default::default());
    draw_window(window, cx);
    for _ in 0..8 {
        press_key(visual, "tab");
        draw_window(window, cx);
        let tree = a11y::draw_active_tree(visual);
        let (_, node) = a11y::focused_node(&tree);
        if node.role() == Role::Button && node.label() == Some(expected_label) {
            return visual
                .update(|window, cx| window.focused(cx))
                .expect("focused handle");
        }
    }
    panic!("Tab did not reach status item {expected_label:?}");
}

#[gpui::test]
fn menu_lists_shown_status_items_in_bar_order_with_accessible_names_and_checks(
    cx: &mut TestAppContext,
) {
    let (app, mut visual, _ext) = boot(cx, json!({}), |cx, ext| {
        ext.register_item(
            cx,
            Item::new("right-b")
                .at(Bar::Status(Side::Right))
                .icon(IconName::Check.into())
                .order(10),
        );
        ext.register_item(
            cx,
            Item::new("right-a")
                .at(Bar::Status(Side::Right))
                .icon(IconName::Check.into())
                .tooltip("Right Tooltip")
                .order(10),
        );
        ext.register_item(
            cx,
            Item::new("center")
                .at(Bar::Status(Side::Center))
                .text("Center Item")
                .tooltip("Center Tooltip")
                .order(0),
        );
        ext.register_item(
            cx,
            Item::new("left-late")
                .at(Bar::Status(Side::Left))
                .text("Left Late")
                .order(20),
        );
        ext.register_item(
            cx,
            Item::new("left-early")
                .at(Bar::Status(Side::Left))
                .text("Left Early")
                .tooltip("Ignored Tooltip")
                .order(5),
        );
        ext.register_item(
            cx,
            Item::new("ext-hidden")
                .at(Bar::Status(Side::Left))
                .text("Hidden By Extension")
                .order(1),
        );
        ext.set_item_hidden(cx, "ext-hidden", true);
    });
    let window: AnyWindowHandle = app.window().into();

    let expected = [
        ("Left Early", Toggled::True),
        ("Left Late", Toggled::True),
        ("Center Item", Toggled::True),
        ("Right Tooltip", Toggled::True),
        ("right-b", Toggled::True),
    ];

    // Right-click on an item.
    right_click(window, cx, &mut visual, "yard-item-left-early");
    let rows = open_menu_rows(&mut visual);
    let actual: Vec<(&str, Role, bool, Option<Toggled>)> = rows
        .iter()
        .map(|row| (row.label.as_str(), row.role, row.disabled, row.toggled))
        .collect();
    let wanted: Vec<(&str, Role, bool, Option<Toggled>)> = expected
        .iter()
        .map(|(label, toggled)| (*label, Role::MenuItemCheckBox, false, Some(*toggled)))
        .collect();
    assert_eq!(actual, wanted);

    press_key(&mut visual, "escape");
    draw_window(window, cx);
    assert_menu_closed(&mut visual);

    // Right-click on empty space inside the status bar.
    let bar = bounds(&mut visual, "yard-status-bar");
    let left_late = bounds(&mut visual, "yard-item-left-late");
    let center = bounds(&mut visual, "yard-item-center");
    let empty_x = (left_late.right() + center.left()) / 2.;
    let empty_point = point(empty_x, bar.center().y);
    assert!(
        !left_late.contains(&empty_point) && !center.contains(&empty_point),
        "empty point must not hit an item"
    );
    right_click_point(window, cx, &mut visual, empty_point);
    let empty_rows = open_menu_rows(&mut visual);
    assert_eq!(empty_rows, rows);
}

#[gpui::test]
fn hiding_and_showing_from_menu_updates_item_menu_and_settings_file(cx: &mut TestAppContext) {
    let (app, mut visual, _ext) = boot(cx, json!({}), |cx, ext| {
        ext.register_item(
            cx,
            Item::new("sync")
                .at(Bar::Status(Side::Left))
                .text("Sync")
                .order(1),
        );
        ext.register_item(
            cx,
            Item::new("branch")
                .at(Bar::Status(Side::Left))
                .text("Branch")
                .order(2),
        );
    });
    let window: AnyWindowHandle = app.window().into();

    assert!(visual.debug_bounds("yard-item-sync").is_some());
    assert!(visual.debug_bounds("yard-item-branch").is_some());

    right_click(window, cx, &mut visual, "yard-item-sync");
    click_menu_entry(window, cx, &mut visual, "Sync");
    assert_menu_closed(&mut visual);
    assert!(
        visual.debug_bounds("yard-item-sync").is_none(),
        "hidden item must not be drawn"
    );
    assert!(visual.debug_bounds("yard-item-branch").is_some());
    assert_eq!(hidden_items_in_file(&app), vec!["sync".to_owned()]);

    right_click(window, cx, &mut visual, "yard-item-branch");
    let rows = open_menu_rows(&mut visual);
    assert_eq!(rows[0].label, "Sync");
    assert_eq!(rows[0].toggled, Some(Toggled::False));
    assert_eq!(rows[1].label, "Branch");
    assert_eq!(rows[1].toggled, Some(Toggled::True));

    click_menu_entry(window, cx, &mut visual, "Sync");
    assert_menu_closed(&mut visual);
    assert!(
        visual.debug_bounds("yard-item-sync").is_some(),
        "shown item must be drawn again"
    );
    assert!(
        hidden_items_in_file(&app).is_empty(),
        "showing the last hidden item must leave hidden_items empty or absent: {}",
        read_settings(&app)
    );
}

#[gpui::test]
fn hidden_item_is_skipped_by_keyboard_focus_order(cx: &mut TestAppContext) {
    let (app, mut visual, _ext) = boot(cx, json!({}), |cx, ext| {
        ext.register_item(
            cx,
            Item::new("first")
                .at(Bar::Status(Side::Left))
                .text("First")
                .order(1),
        );
        ext.register_item(
            cx,
            Item::new("middle")
                .at(Bar::Status(Side::Left))
                .text("Middle")
                .order(2),
        );
        ext.register_item(
            cx,
            Item::new("last")
                .at(Bar::Status(Side::Left))
                .text("Last")
                .order(3),
        );
    });
    let window: AnyWindowHandle = app.window().into();

    right_click(window, cx, &mut visual, "yard-item-middle");
    click_menu_entry(window, cx, &mut visual, "Middle");
    assert!(visual.debug_bounds("yard-item-middle").is_none());

    focus_status_item(window, cx, &mut visual, "First");
    press_key(&mut visual, "right");
    draw_window(window, cx);
    let tree = a11y::draw_active_tree(&mut visual);
    let (_, focused) = a11y::focused_node(&tree);
    assert_eq!(focused.role(), Role::Button);
    assert_eq!(
        focused.label(),
        Some("Last"),
        "focus must skip hidden Middle item and move directly to Last"
    );
}

#[gpui::test]
fn two_windows_hide_and_show_status_item_at_once(cx: &mut TestAppContext) {
    let (app, mut visual_one, _ext) = boot(cx, json!({}), |cx, ext| {
        ext.register_item(
            cx,
            Item::new("sync")
                .at(Bar::Status(Side::Left))
                .text("Sync")
                .order(1),
        );
        ext.register_item(
            cx,
            Item::new("branch")
                .at(Bar::Status(Side::Left))
                .text("Branch")
                .order(2),
        );
    });
    let window_one: AnyWindowHandle = app.window().into();
    let (window_two, mut visual_two) = open_second_window(cx);

    assert!(visual_one.debug_bounds("yard-item-sync").is_some());
    assert!(visual_two.debug_bounds("yard-item-sync").is_some());

    right_click(window_one, cx, &mut visual_one, "yard-item-sync");
    click_menu_entry(window_one, cx, &mut visual_one, "Sync");
    draw_window(window_two, cx);
    assert!(visual_one.debug_bounds("yard-item-sync").is_none());
    assert!(
        visual_two.debug_bounds("yard-item-sync").is_none(),
        "hiding an item in one window must hide it in the other window at once"
    );

    right_click(window_two, cx, &mut visual_two, "yard-item-branch");
    click_menu_entry(window_two, cx, &mut visual_two, "Sync");
    draw_window(window_one, cx);
    assert!(
        visual_one.debug_bounds("yard-item-sync").is_some(),
        "showing an item in the second window must show it in the first at once"
    );
    assert!(visual_two.debug_bounds("yard-item-sync").is_some());
}

#[gpui::test]
fn hiding_item_from_settings_closes_its_open_popup(cx: &mut TestAppContext) {
    let dropped = Rc::new(AtomicBool::new(false));
    let dropped_for_popup = dropped.clone();
    let (app, mut visual, _ext) = boot(cx, json!({}), move |cx, ext| {
        let dropped = dropped_for_popup.clone();
        ext.register_item(
            cx,
            Item::new("pop")
                .at(Bar::Status(Side::Left))
                .text("Details")
                .on_click(Click::popup(move |_, cx| {
                    let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                    cx.new(|_| PopupPanel {
                        focus,
                        dropped: dropped.clone(),
                    })
                    .into()
                })),
        );
        ext.register_item(
            cx,
            Item::new("keep").at(Bar::Status(Side::Right)).text("Keep"),
        );
    });
    let window: AnyWindowHandle = app.window().into();

    let item = bounds(&mut visual, "yard-item-pop");
    visual.simulate_click(item.center(), Default::default());
    draw_window(window, cx);
    assert!(visual.debug_bounds("yard-popup-pop").is_some());
    assert!(!dropped.load(Ordering::SeqCst));

    app.write_settings(cx, json!({ "status_bar": { "hidden_items": ["pop"] } }));
    draw_window(window, cx);
    assert!(visual.debug_bounds("yard-item-pop").is_none());
    assert!(
        visual.debug_bounds("yard-popup-pop").is_none(),
        "hiding an item must close its open popup"
    );
    assert!(
        dropped.load(Ordering::SeqCst),
        "popup view must be dropped when its item is hidden"
    );
}

#[gpui::test]
fn hiding_last_item_removes_status_bar_and_editing_settings_restores_it(cx: &mut TestAppContext) {
    let (app, mut visual, _ext) = boot(cx, json!({}), |cx, ext| {
        ext.register_item(
            cx,
            Item::new("only").at(Bar::Status(Side::Left)).text("Only"),
        );
    });
    let window: AnyWindowHandle = app.window().into();

    assert!(!status_bar_absent(&mut visual));
    right_click(window, cx, &mut visual, "yard-item-only");
    click_menu_entry(window, cx, &mut visual, "Only");
    assert!(
        status_bar_absent(&mut visual),
        "status bar must disappear when its last item is hidden"
    );
    let body_full = bounds(&mut visual, "item-hide-card");
    assert_eq!(body_full.bottom(), px(600.));

    app.write_settings(cx, json!({ "status_bar": { "hidden_items": [] } }));
    draw_window(window, cx);
    assert!(
        !status_bar_absent(&mut visual),
        "editing the settings file live must bring the status bar back"
    );
    assert!(visual.debug_bounds("yard-item-only").is_some());
}

#[gpui::test]
fn unknown_id_is_kept_when_hiding_another_item(cx: &mut TestAppContext) {
    let (app, mut visual, _ext) = boot(
        cx,
        json!({ "status_bar": { "hidden_items": ["ghost"] } }),
        |cx, ext| {
            ext.register_item(
                cx,
                Item::new("alpha")
                    .at(Bar::Status(Side::Left))
                    .text("Alpha")
                    .order(1),
            );
            ext.register_item(
                cx,
                Item::new("beta")
                    .at(Bar::Status(Side::Left))
                    .text("Beta")
                    .order(2),
            );
        },
    );
    let window: AnyWindowHandle = app.window().into();

    assert!(visual.debug_bounds("yard-item-alpha").is_some());
    assert!(visual.debug_bounds("yard-item-beta").is_some());

    right_click(window, cx, &mut visual, "yard-item-alpha");
    let rows = open_menu_rows(&mut visual);
    let labels: Vec<&str> = rows.iter().map(|row| row.label.as_str()).collect();
    assert_eq!(labels, ["Alpha", "Beta"], "unknown id must not be listed");

    click_menu_entry(window, cx, &mut visual, "Alpha");
    let saved = hidden_items_in_file(&app);
    assert!(
        saved.iter().any(|id| id == "ghost"),
        "unknown id must stay in hidden_items: {saved:?}"
    );
    assert!(
        saved.iter().any(|id| id == "alpha"),
        "newly hidden id must be added: {saved:?}"
    );
}

#[gpui::test]
fn extension_hidden_state_and_user_hidden_state_are_independent(cx: &mut TestAppContext) {
    let (app, mut visual, ext) = boot(cx, json!({}), |cx, ext| {
        ext.register_item(
            cx,
            Item::new("alpha")
                .at(Bar::Status(Side::Left))
                .text("Alpha")
                .order(1),
        );
        ext.register_item(
            cx,
            Item::new("beta")
                .at(Bar::Status(Side::Left))
                .text("Beta")
                .order(2),
        );
    });
    let window: AnyWindowHandle = app.window().into();

    right_click(window, cx, &mut visual, "yard-item-alpha");
    click_menu_entry(window, cx, &mut visual, "Alpha");
    assert!(visual.debug_bounds("yard-item-alpha").is_none());

    // Extension asking to show the item does not override the user hiding it.
    cx.update(|cx| ext.set_item_hidden(cx, "alpha", false));
    draw_window(window, cx);
    assert!(
        visual.debug_bounds("yard-item-alpha").is_none(),
        "set_item_hidden(false) must not show an item that the user hid"
    );
    right_click(window, cx, &mut visual, "yard-item-beta");
    let rows = open_menu_rows(&mut visual);
    assert_eq!(rows[0].label, "Alpha");
    assert_eq!(rows[0].toggled, Some(Toggled::False));
    press_key(&mut visual, "escape");
    draw_window(window, cx);

    // When the extension also hides it, the menu stops listing it.
    cx.update(|cx| ext.set_item_hidden(cx, "alpha", true));
    draw_window(window, cx);
    right_click(window, cx, &mut visual, "yard-item-beta");
    let rows = open_menu_rows(&mut visual);
    assert_eq!(
        rows.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(),
        ["Beta"]
    );
    press_key(&mut visual, "escape");
    draw_window(window, cx);

    // When the extension stops hiding it, it returns to the menu unchecked and stays hidden.
    cx.update(|cx| ext.set_item_hidden(cx, "alpha", false));
    draw_window(window, cx);
    assert!(visual.debug_bounds("yard-item-alpha").is_none());
    right_click(window, cx, &mut visual, "yard-item-beta");
    let rows = open_menu_rows(&mut visual);
    assert_eq!(rows[0].label, "Alpha");
    assert_eq!(rows[0].toggled, Some(Toggled::False));
}

#[gpui::test]
fn background_jobs_item_can_be_hidden_from_status_bar_menu(cx: &mut TestAppContext) {
    let (app, mut visual, ext) = boot(cx, json!({}), |cx, ext| {
        ext.register_item(
            cx,
            Item::new("keep").at(Bar::Status(Side::Left)).text("Keep"),
        );
    });
    let window: AnyWindowHandle = app.window().into();
    let (_finish, done) = oneshot::channel::<JobResult<()>>();
    let _job = cx.update(|cx| {
        ext.start_job(
            cx,
            JobSpec::new("item-hide-job", "Index files"),
            move |_| async move { done.await.unwrap_or(JobResult::Ok(())) },
        )
        .unwrap()
    });
    draw_window(window, cx);
    assert!(visual.debug_bounds("yard-item-background-jobs").is_some());

    right_click(window, cx, &mut visual, "yard-item-background-jobs");
    click_menu_entry(window, cx, &mut visual, "Background jobs");
    assert!(
        visual.debug_bounds("yard-item-background-jobs").is_none(),
        "background jobs item must be hideable from the status bar menu"
    );
    assert_eq!(
        hidden_items_in_file(&app),
        vec!["background-jobs".to_owned()]
    );
}

#[gpui::test]
fn shift_f10_on_focused_status_item_opens_menu_and_escape_restores_focus(cx: &mut TestAppContext) {
    let (app, mut visual, _ext) = boot(cx, json!({}), |cx, ext| {
        ext.register_item(
            cx,
            Item::new("sync")
                .at(Bar::Status(Side::Left))
                .text("Sync")
                .order(1),
        );
        ext.register_item(
            cx,
            Item::new("branch")
                .at(Bar::Status(Side::Left))
                .text("Branch")
                .order(2),
        );
    });
    let window: AnyWindowHandle = app.window().into();
    let item_focus = focus_status_item(window, cx, &mut visual, "Sync");

    press_key(&mut visual, "shift-f10");
    draw_window(window, cx);
    let rows = open_menu_rows(&mut visual);
    assert_eq!(
        rows.iter()
            .map(|r| (r.label.as_str(), r.role, r.toggled))
            .collect::<Vec<_>>(),
        [
            ("Sync", Role::MenuItemCheckBox, Some(Toggled::True)),
            ("Branch", Role::MenuItemCheckBox, Some(Toggled::True)),
        ]
    );

    press_key(&mut visual, "escape");
    draw_window(window, cx);
    assert_menu_closed(&mut visual);
    assert_eq!(
        visual.update(|window, cx| window.focused(cx)),
        Some(item_focus),
        "escape must return focus to the status bar item"
    );
}

#[cfg(not(target_os = "macos"))]
#[gpui::test]
fn menu_key_on_focused_status_item_opens_menu(cx: &mut TestAppContext) {
    let (app, mut visual, _ext) = boot(cx, json!({}), |cx, ext| {
        ext.register_item(
            cx,
            Item::new("sync").at(Bar::Status(Side::Left)).text("Sync"),
        );
    });
    let window: AnyWindowHandle = app.window().into();
    focus_status_item(window, cx, &mut visual, "Sync");

    press_key(&mut visual, "menu");
    draw_window(window, cx);
    let rows = open_menu_rows(&mut visual);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].label, "Sync");
    assert_eq!(rows[0].toggled, Some(Toggled::True));
}

#[gpui::test]
fn right_click_in_title_bar_and_activity_bar_does_not_open_status_item_menu(
    cx: &mut TestAppContext,
) {
    let (app, mut visual, _ext) = boot(cx, json!({}), |cx, ext| {
        ext.register_item(
            cx,
            Item::new("title-item")
                .at(Bar::Title(Side::Left))
                .text("Title Item"),
        );
        ext.register_item(
            cx,
            Item::new("act-item")
                .at(Bar::Activity(End::Top))
                .icon(IconName::Check.into())
                .tooltip("Activity Item"),
        );
        ext.register_item(
            cx,
            Item::new("status-item")
                .at(Bar::Status(Side::Left))
                .text("Status Item"),
        );
    });
    let window: AnyWindowHandle = app.window().into();

    right_click(window, cx, &mut visual, "yard-item-title-item");
    assert_menu_closed(&mut visual);

    let title_bar = bounds(&mut visual, "yard-title-bar");
    let title_item = bounds(&mut visual, "yard-item-title-item");
    let title_empty = point(title_item.right() + px(24.), title_bar.center().y);
    assert!(title_bar.contains(&title_empty));
    right_click_point(window, cx, &mut visual, title_empty);
    assert_menu_closed(&mut visual);

    right_click(window, cx, &mut visual, "yard-item-act-item");
    assert_menu_closed(&mut visual);

    let act_bar = bounds(&mut visual, "yard-activity-bar");
    let act_item = bounds(&mut visual, "yard-item-act-item");
    let act_empty = point(act_bar.center().x, act_item.bottom() + px(40.));
    assert!(act_bar.contains(&act_empty));
    right_click_point(window, cx, &mut visual, act_empty);
    assert_menu_closed(&mut visual);
}

#[gpui::test]
fn page_claimed_middle_still_shows_when_all_registered_status_items_are_hidden(
    cx: &mut TestAppContext,
) {
    let (app, mut visual, ext) = boot(cx, json!({}), |cx, ext| {
        ext.register_item(
            cx,
            Item::new("sync").at(Bar::Status(Side::Left)).text("Sync"),
        );
        ext.register_page(cx, Page::new("workspace").title("Workspace"), |_, cx| {
            cx.new(|_| Card { focus: None }).into()
        });
    });
    let window: AnyWindowHandle = app.window().into();
    window
        .update(cx, |_, window, cx| {
            ext.open_page(window, cx, "workspace");
            ext.set_page_bars(
                window,
                cx,
                "workspace",
                PageBars::new().status_bar(
                    Tabs::new([Tab::new("a", "Page Tab A"), Tab::new("b", "Page Tab B")])
                        .selected("a"),
                ),
            );
        })
        .unwrap();
    draw_window(window, cx);
    let tree = a11y::draw_tree(&mut visual);
    assert!(
        tree.nodes
            .iter()
            .any(|(_, node)| node.role() == Role::Tab && node.label() == Some("Page Tab A")),
        "page claimed middle must be drawn before hiding status items"
    );

    right_click(window, cx, &mut visual, "yard-item-sync");
    let rows = open_menu_rows(&mut visual);
    assert_eq!(
        rows.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(),
        ["Sync"],
        "page claimed tabs must not be listed in the status bar menu"
    );
    click_menu_entry(window, cx, &mut visual, "Sync");

    assert!(visual.debug_bounds("yard-item-sync").is_none());
    assert!(
        !status_bar_absent(&mut visual),
        "status bar must remain shown for the page's claimed middle"
    );
    let tree = a11y::draw_tree(&mut visual);
    assert!(
        tree.nodes
            .iter()
            .any(|(_, node)| node.role() == Role::Tab && node.label() == Some("Page Tab A")),
        "page claimed middle must still show when all registered status items are hidden"
    );
}

#[gpui::test]
fn invalid_hidden_items_value_leaves_status_items_shown(cx: &mut TestAppContext) {
    let (_app, mut visual, _ext) = boot(
        cx,
        json!({ "status_bar": { "hidden_items": "sync" } }),
        |cx, ext| {
            ext.register_item(
                cx,
                Item::new("sync").at(Bar::Status(Side::Left)).text("Sync"),
            );
        },
    );
    assert!(
        visual.debug_bounds("yard-item-sync").is_some(),
        "an invalid hidden_items value must not hide items"
    );
}
