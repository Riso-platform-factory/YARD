//! Lifecycle logging tests for hiding status bar items from the context menu.

use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Context, InteractiveElement, IntoElement,
    MouseButton, Pixels, Render, Styled, TestAppContext, VisualTestContext, Window, div, px, size,
};
use serde_json::{Value, json};
use std::{cell::RefCell, fs, rc::Rc, sync::Mutex};
use tracing::Level;
use yard_shell::{Bar, Extension, Item, Side};
use yard_test::{TestApp, capture_logs, capture_trace};
use yard_ui::Menu;

yard_test::install_before_main!();

static LOCK: Mutex<()> = Mutex::new(());

struct Card;

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("item-hide-log-card")
            .debug_selector(|| "item-hide-log-card".into())
            .size_full()
    }
}

fn selector(name: String) -> &'static str {
    Box::leak(name.into_boxed_str())
}

fn tour_init(cx: &mut App, ext: &Extension) {
    ext.register(cx, "tour.card", &[], |_, _, _, cx| cx.new(|_| Card).into());
    ext.place_root(cx, "root", "tour.card");
}

fn boot(
    cx: &mut TestAppContext,
    settings: Value,
    setup: impl FnOnce(&mut App, &Extension),
) -> (TestApp, VisualTestContext) {
    let app = TestApp::builder()
        .settings(settings)
        .extension("tour", tour_init)
        .boot(cx);
    cx.update(|cx| {
        let ext = Extension::new(cx, "items").unwrap();
        setup(cx, &ext);
    });
    cx.simulate_window_resize(app.window().into(), size(px(800.), px(600.)));
    let mut visual = app.visual(cx);
    visual.simulate_accessibility_activation();
    visual.update(|window, _| window.activate_window());
    app.draw(cx);
    (app, visual)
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

fn choose_menu_entry(
    window: AnyWindowHandle,
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    item_selector: &str,
    label: &str,
) {
    let center = bounds(visual, item_selector).center();
    visual.simulate_mouse_move(center, None, Default::default());
    visual.simulate_mouse_down(center, MouseButton::Right, Default::default());
    visual.simulate_mouse_up(center, MouseButton::Right, Default::default());
    draw_window(window, cx);
    let (_, _, rows) = visual
        .update(|window, cx| Menu::a11y_nodes(window, cx))
        .expect("status bar context menu must be open");
    let index = rows
        .iter()
        .position(|(_, node)| node.label() == Some(label))
        .unwrap_or_else(|| panic!("menu entry {label:?} missing"));
    let row = bounds(visual, &format!("menu-row-{index}"));
    visual.simulate_click(row.center(), Default::default());
    draw_window(window, cx);
}

#[gpui::test]
fn hiding_and_showing_logs_items_hidden_by_user_group_with_count_and_applied(
    cx: &mut TestAppContext,
) {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (app, mut visual) = boot(cx, json!({}), |cx, ext| {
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

    capture_trace(|trace| {
        let g_mark = trace.groups().len();
        choose_menu_entry(window, cx, &mut visual, "yard-item-alpha", "Alpha");
        assert!(visual.debug_bounds("yard-item-alpha").is_none());

        let groups = trace.groups();
        let hide_groups: Vec<_> = groups[g_mark..]
            .iter()
            .filter(|group| group.name == "items-hidden-by-user")
            .cloned()
            .collect();
        assert_eq!(
            hide_groups.len(),
            1,
            "expected one items-hidden-by-user group on hide: {hide_groups:?}"
        );
        assert_eq!(
            hide_groups[0].fields.get("count").map(String::as_str),
            Some("1"),
            "expected count=1 on hide: {:?}",
            hide_groups[0].fields
        );
        assert!(
            trace
                .lines_in(&hide_groups[0])
                .iter()
                .any(|line| line.level == Level::DEBUG && line.message == "applied"),
            "expected DEBUG 'applied' inside items-hidden-by-user: {:?}",
            trace.lines_in(&hide_groups[0])
        );
        assert!(
            groups[g_mark..].iter().any(|group| {
                group.name == "settings-write"
                    && group.fields.get("section").map(String::as_str) == Some("status_bar")
                    && group.fields.get("field").map(String::as_str) == Some("hidden_items")
            }),
            "expected settings-write group for status_bar.hidden_items: {:?}",
            &groups[g_mark..]
        );

        let g_mark = trace.groups().len();
        choose_menu_entry(window, cx, &mut visual, "yard-item-beta", "Alpha");
        assert!(visual.debug_bounds("yard-item-alpha").is_some());

        let groups = trace.groups();
        let show_groups: Vec<_> = groups[g_mark..]
            .iter()
            .filter(|group| group.name == "items-hidden-by-user")
            .cloned()
            .collect();
        assert_eq!(
            show_groups.len(),
            1,
            "expected one items-hidden-by-user group on show: {show_groups:?}"
        );
        assert_eq!(
            show_groups[0].fields.get("count").map(String::as_str),
            Some("0"),
            "expected count=0 on show: {:?}",
            show_groups[0].fields
        );
        assert!(
            trace
                .lines_in(&show_groups[0])
                .iter()
                .any(|line| line.level == Level::DEBUG && line.message == "applied"),
            "expected DEBUG 'applied' inside items-hidden-by-user: {:?}",
            trace.lines_in(&show_groups[0])
        );
        assert!(trace.warnings().is_empty(), "{:?}", trace.warnings());
        trace.assert_no_errors();
    });
}

#[gpui::test]
fn unknown_id_in_hidden_items_logs_no_warning(cx: &mut TestAppContext) {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let app_slot: Rc<RefCell<Option<(TestApp, VisualTestContext)>>> = Rc::new(RefCell::new(None));
    let out = app_slot.clone();

    capture_trace(|trace| {
        let (app, mut visual) = boot(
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
        choose_menu_entry(window, cx, &mut visual, "yard-item-alpha", "Alpha");
        assert!(visual.debug_bounds("yard-item-alpha").is_none());
        assert!(
            trace.warnings().is_empty(),
            "unknown id must log no WARN: {:?}",
            trace.warnings()
        );
        trace.assert_no_errors();
        *out.borrow_mut() = Some((app, visual));
    });
}

#[gpui::test]
fn broken_settings_file_write_logs_warn_or_settings_write_info_and_keeps_item_shown(
    cx: &mut TestAppContext,
) {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (app, mut visual) = boot(cx, json!({}), |cx, ext| {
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

    fs::write(app.paths().settings_file(), "{broken").unwrap();

    capture_logs(|trace| {
        let g_mark = trace.groups().len();
        let l_mark = trace.lines().len();
        let r_mark = trace.records().len();
        choose_menu_entry(window, cx, &mut visual, "yard-item-alpha", "Alpha");

        assert!(
            visual.debug_bounds("yard-item-alpha").is_some(),
            "item must stay visible when the settings write fails"
        );
        let groups = trace.groups();
        let lines = trace.lines();
        let records = trace.records();
        let has_warn = lines[l_mark..].iter().any(|line| line.level == Level::WARN)
            || records[r_mark..]
                .iter()
                .any(|record| record.level == log::Level::Warn);
        let has_settings_write_info = groups[g_mark..].iter().any(|group| {
            group.name == "settings-write"
                && group.fields.get("section").map(String::as_str) == Some("status_bar")
                && group.fields.get("field").map(String::as_str) == Some("hidden_items")
                && trace
                    .lines_in(group)
                    .iter()
                    .any(|line| line.level == Level::INFO)
        });
        assert!(
            has_warn || has_settings_write_info,
            "broken settings file write must log a WARN or an INFO inside settings-write{{section=status_bar, field=hidden_items}}; lines={:?}, records={:?}, groups={:?}",
            &lines[l_mark..],
            &records[r_mark..],
            &groups[g_mark..]
        );
        trace.assert_no_errors();
    });
}
