#[path = "window_bars_support/pages.rs"]
mod pages;
mod window_bars_support;

use gpui::{
    AnyWindowHandle, App, AppContext, Context, DismissEvent, EntityId, EventEmitter, FocusHandle,
    Focusable, Global, InteractiveElement, IntoElement, KeyUpEvent, Keystroke, MouseButton, Render,
    ScrollDelta, ScrollEvent, StatefulInteractiveElement, Styled, TestAppContext,
    VisualTestContext, Window, WindowId, div, point, px, size,
};
use pages::*;
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fs,
    rc::Rc,
    time::Duration,
};
use tracing::Level;
use window_bars_support::*;
use yard_app::{Bar, Bars, Click, Item, Side, SideBar, View};
use yard_shell::{AutostartBackend, Extension, SecretStore, TrayBackend, side_bar_state};
use yard_test::{TestApp, Trace, capture_logs, press_key};
use yard_ui::IconName;

yard_test::install_before_main!();

fn assert_no_warnings_or_errors(trace: &Trace) {
    assert_no_warnings_or_errors_since(trace, 0, 0);
}

fn assert_no_warnings_or_errors_since(trace: &Trace, start_lines: usize, start_records: usize) {
    let bad_lines: Vec<_> = trace
        .lines()
        .into_iter()
        .skip(start_lines)
        .filter(|line| matches!(line.level, Level::WARN | Level::ERROR))
        .collect();
    assert!(
        bad_lines.is_empty(),
        "unexpected WARN/ERROR lines: {bad_lines:?}"
    );
    let bad_records: Vec<_> = trace
        .records()
        .into_iter()
        .skip(start_records)
        .filter(|record| matches!(record.level, log::Level::Warn | log::Level::Error))
        .collect();
    assert!(
        bad_records.is_empty(),
        "unexpected WARN/ERROR logs: {bad_records:?}"
    );
}

fn pump_frames(visual: &mut VisualTestContext, cx: &mut TestAppContext) {
    for _ in 0..4 {
        let callbacks = visual.update(|window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
        visual.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse("f12").unwrap(),
        });
        cx.run_until_parked();
        if callbacks == 0 {
            break;
        }
    }
}

fn activate_window(window: AnyWindowHandle, cx: &mut TestAppContext) -> VisualTestContext {
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.update(|window, _| window.activate_window());
    cx.run_until_parked();
    draw(window, cx);
    visual
}

#[derive(Default)]
struct ViewCounts {
    side_bars: BTreeMap<(WindowId, &'static str), (EntityId, usize, usize)>,
    popups: BTreeMap<(WindowId, &'static str), (usize, usize)>,
}
impl Global for ViewCounts {}

struct SimplePopup {
    focus: FocusHandle,
    selector: String,
    dismiss_on_click: bool,
}
impl Focusable for SimplePopup {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl EventEmitter<DismissEvent> for SimplePopup {}
impl Render for SimplePopup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let selector = self.selector.clone();
        let dismiss = self.dismiss_on_click;
        let el = div()
            .id(selector.clone())
            .debug_selector(move || selector.clone())
            .track_focus(&self.focus)
            .w(px(160.))
            .h(px(80.));
        if dismiss {
            el.on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
        } else {
            el
        }
    }
}

fn counted_popup(cx: &mut App, ext: &Extension, id: &'static str, bar: Bar) {
    counted_popup_with(cx, ext, id, bar, false);
}

fn counted_popup_with(
    cx: &mut App,
    ext: &Extension,
    id: &'static str,
    bar: Bar,
    dismiss_on_click: bool,
) {
    ext.register_item(
        cx,
        Item::new(id)
            .at(bar)
            .text(id)
            .on_click(Click::popup(move |window, cx| {
                let window_id = window.window_handle().window_id();
                cx.default_global::<ViewCounts>()
                    .popups
                    .entry((window_id, id))
                    .or_default()
                    .0 += 1;
                let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                cx.new(|cx| {
                    cx.on_release(move |_, cx| {
                        cx.default_global::<ViewCounts>()
                            .popups
                            .entry((window_id, id))
                            .or_default()
                            .1 += 1;
                    })
                    .detach();
                    SimplePopup {
                        focus,
                        selector: format!("popup-body-{id}"),
                        dismiss_on_click,
                    }
                })
                .into()
            })),
    );
}

fn popup_counts(cx: &TestAppContext, window: AnyWindowHandle, id: &'static str) -> (usize, usize) {
    cx.read(|cx| {
        cx.try_global::<ViewCounts>()
            .and_then(|c| c.popups.get(&(window.window_id(), id)).copied())
            .unwrap_or((0, 0))
    })
}

struct TrackedView {
    id: &'static str,
    side_bar: bool,
    focus: FocusHandle,
}

impl Render for TrackedView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let selector = format!(
            "{}-{}",
            if self.side_bar {
                "counted-sb"
            } else {
                "counted-page"
            },
            self.id
        );
        div()
            .id(selector.clone())
            .debug_selector(move || selector.clone())
            .track_focus(&self.focus)
            .size_full()
    }
}

fn register_counted_side_bar_view(
    cx: &mut App,
    ext: &Extension,
    id: &'static str,
    side: SideBar,
    title: &'static str,
    order: i32,
) {
    ext.register_view(
        cx,
        View::new(id)
            .at(side)
            .icon(IconName::Check.into())
            .title(title)
            .order(order),
        move |window, cx| {
            let window_id = window.window_handle().window_id();
            let focus = cx.focus_handle().tab_index(0).tab_stop(true);
            let entity = cx.new(|cx| {
                cx.on_release(move |_, cx| {
                    cx.default_global::<ViewCounts>()
                        .side_bars
                        .entry((window_id, id))
                        .or_insert((EntityId::from(0u64), 0, 0))
                        .2 += 1;
                })
                .detach();
                TrackedView {
                    id,
                    side_bar: true,
                    focus,
                }
            });
            let eid = entity.entity_id();
            let entry = cx
                .default_global::<ViewCounts>()
                .side_bars
                .entry((window_id, id))
                .or_insert((eid, 0, 0));
            entry.0 = eid;
            entry.1 += 1;
            entity.into()
        },
    );
}

fn side_bar_entity(
    cx: &TestAppContext,
    window: AnyWindowHandle,
    id: &'static str,
) -> (EntityId, usize, usize) {
    cx.read(|cx| cx.global::<ViewCounts>().side_bars[&(window.window_id(), id)])
}

fn restart_app(cx: &mut TestAppContext, home: &TestApp, bars: Bars, init: yard_app::Init) {
    cx.update(|cx| {
        let app = yard::startup::application().bars(bars);
        yard_app::init_with_backends(
            cx,
            app,
            home.paths(),
            &[("probe", init)],
            |_, _| Vec::new(),
            &RefCell::new(yard_app::OpenUrls::default()),
            yard_app::Backends {
                secret_store: Some(SecretStore::memory()),
                tray_backend: Some(TrayBackend::memory()),
                autostart_backend: Some(AutostartBackend::memory()),
            },
        );
        yard_app::open_initial_windows(cx, app, home.paths());
    });
    cx.run_until_parked();
}

fn settle_session(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
}

fn saved_session(home: &TestApp) -> Value {
    let text = fs::read_to_string(home.paths().session_file()).expect("session.json");
    serde_json::from_str(&text).expect("valid session JSON")
}

// 1. Two windows, each its own

#[gpui::test]
fn popups_of_different_items_close_independently_across_windows(cx: &mut TestAppContext) {
    capture_logs(|_| {
        fn fixture(cx: &mut App, ext: &Extension) {
            root(cx, ext);
            counted_popup_with(cx, ext, "title-left", Bar::Title(Side::Left), true);
            counted_popup(cx, ext, "status-right", Bar::Status(Side::Right));
        }

        let app = large_app(cx, Bars::default(), fixture);
        let first = AnyWindowHandle::from(app.window());
        let mut one = app.visual(cx);
        let second = second_window(first, &mut one, cx);
        let mut two = VisualTestContext::from_window(second, cx);

        click(&mut one, "yard-item-title-left");
        draw(first, cx);
        click(&mut two, "yard-item-status-right");
        draw(second, cx);
        bounds(&mut one, "yard-popup-title-left");
        bounds(&mut two, "yard-popup-status-right");
        absent(&mut one, &["yard-popup-status-right"]);
        absent(&mut two, &["yard-popup-title-left"]);
        assert_eq!(popup_counts(cx, first, "title-left"), (1, 0));
        assert_eq!(popup_counts(cx, second, "status-right"), (1, 0));

        // B is active; closing A's popup via item click leaves B's popup open.
        two.update(|window, _| window.activate_window());
        cx.run_until_parked();
        click(&mut one, "yard-item-title-left");
        draw(first, cx);
        draw(second, cx);
        absent(&mut one, &["yard-popup-title-left"]);
        bounds(&mut two, "yard-popup-status-right");
        assert_eq!(popup_counts(cx, first, "title-left"), (1, 1));
        assert_eq!(popup_counts(cx, second, "status-right"), (1, 0));

        // Re-open A's popup; with A active, Escape in B closes only B's popup.
        click(&mut one, "yard-item-title-left");
        draw(first, cx);
        one.update(|window, _| window.activate_window());
        cx.run_until_parked();
        press_key(&mut two, "escape");
        draw(first, cx);
        draw(second, cx);
        bounds(&mut one, "yard-popup-title-left");
        absent(&mut two, &["yard-popup-status-right"]);
        assert_eq!(popup_counts(cx, first, "title-left"), (2, 1));
        assert_eq!(popup_counts(cx, second, "status-right"), (1, 1));

        // Re-open B's popup; DismissEvent from A's popup closes only A's popup.
        click(&mut two, "yard-item-status-right");
        draw(second, cx);
        click(&mut one, "popup-body-title-left");
        draw(first, cx);
        draw(second, cx);
        absent(&mut one, &["yard-popup-title-left"]);
        bounds(&mut two, "yard-popup-status-right");
        assert_eq!(popup_counts(cx, first, "title-left"), (2, 2));
        assert_eq!(popup_counts(cx, second, "status-right"), (2, 1));
    });
}

#[gpui::test]
fn side_bar_view_entities_and_state_are_separate_per_window(cx: &mut TestAppContext) {
    capture_logs(|_| {
        fn fixture(cx: &mut App, ext: &Extension) {
            root(cx, ext);
            register_counted_side_bar_view(cx, ext, "explorer", SideBar::Left, "Explorer", 10);
            register_counted_side_bar_view(cx, ext, "search", SideBar::Left, "Search", 20);
            register_counted_side_bar_view(cx, ext, "outline", SideBar::Right, "Outline", 10);
        }

        let app = large_app(cx, both_open(), fixture);
        let first = AnyWindowHandle::from(app.window());
        let mut one = app.visual(cx);
        let second = second_window(first, &mut one, cx);
        let mut two = VisualTestContext::from_window(second, cx);

        let (a_entity, a_created, a_dropped) = side_bar_entity(cx, first, "explorer");
        let (b_entity, b_created, b_dropped) = side_bar_entity(cx, second, "explorer");
        assert_ne!(a_entity, b_entity);
        assert_eq!((a_created, a_dropped), (1, 0));
        assert_eq!((b_created, b_dropped), (1, 0));

        let a_width = bounds(&mut one, LEFT).size.width;
        // With A active, change B's left view, resize B's left sash, and close B's right bar.
        one.update(|window, _| window.activate_window());
        cx.run_until_parked();
        second
            .update(cx, |_, window, cx| {
                ext(cx).show_view(window, cx, "search");
            })
            .unwrap();
        let sash = bounds(&mut two, SASH_LEFT).center();
        drag(&mut two, sash, point(sash.x + px(48.), sash.y));
        click(&mut two, TOGGLE_RIGHT);
        draw(first, cx);
        draw(second, cx);

        assert_state(&mut one, SideBar::Left, true, "explorer");
        assert_state(&mut one, SideBar::Right, true, "outline");
        assert_eq!(bounds(&mut one, LEFT).size.width, a_width);
        // Window A is still active: verify B's drawn views and width without activating B.
        bounds(&mut two, "counted-sb-search");
        absent(&mut two, &["counted-sb-explorer", RIGHT]);
        assert!(bounds(&mut two, LEFT).size.width > a_width);
        // Activate B to read `side_bar_state` (which queries the active window).
        two.update(|window, _| window.activate_window());
        cx.run_until_parked();
        assert_state(&mut two, SideBar::Left, true, "search");
        assert_state(&mut two, SideBar::Right, false, "outline");

        // Close A; A's view entities drop while B's stay alive.
        one.update(|window, _| window.activate_window());
        cx.run_until_parked();
        dispatch(&mut one, "yard::CloseWindow");
        cx.run_until_parked();
        assert_eq!(cx.windows(), [second]);
        assert_eq!(side_bar_entity(cx, first, "explorer").2, 1);
        assert_eq!(side_bar_entity(cx, first, "outline").2, 1);
        assert_eq!(side_bar_entity(cx, second, "explorer").2, 0);
        assert_eq!(side_bar_entity(cx, second, "search").2, 0);
        assert_eq!(side_bar_entity(cx, second, "outline").2, 0);
    });
}

#[gpui::test]
fn page_tab_history_is_separate_per_window(cx: &mut TestAppContext) {
    capture_logs(|_| {
        let (app, first) = app(cx, pages);
        let mut one = app.visual(cx);
        let second = second_window(first, &mut one, cx);
        let mut two = VisualTestContext::from_window(second, cx);

        open(first, cx, "one");
        open(first, cx, "two");
        open(first, cx, "three");
        open(second, cx, "one");
        open(second, cx, "three");
        open(second, cx, "two");

        // B is active; closing three in A selects A's prior tab (two) without affecting B.
        two.update(|window, _| window.activate_window());
        cx.run_until_parked();
        close(first, cx, "three");
        draw(second, cx);
        assert_eq!(shown(&mut one), Some("two"));
        assert_eq!(shown(&mut two), Some("two"));
        assert_eq!(open_ids(second, cx), ["one", "three", "two"]);

        // A is active; closing two in B selects B's prior tab (three) without affecting A.
        one.update(|window, _| window.activate_window());
        cx.run_until_parked();
        close(second, cx, "two");
        draw(first, cx);
        assert_eq!(shown(&mut two), Some("three"));
        assert_eq!(shown(&mut one), Some("two"));
        assert_eq!(open_ids(first, cx), ["one", "two"]);

        close(first, cx, "two");
        assert_eq!(shown(&mut one), Some("one"));
        assert_eq!(shown(&mut two), Some("three"));
    });
}

#[gpui::test]
fn page_and_status_tab_scroll_are_separate_per_window(cx: &mut TestAppContext) {
    capture_logs(|_| {
        fn fixture(cx: &mut App, ext: &Extension) {
            counted_root(cx, ext);
            for id in MANY {
                register_page(cx, ext, id, id);
            }
            bar_items(cx, ext);
        }

        let (app, first) = app(cx, fixture);
        let mut one = app.visual(cx);
        let second = second_window(first, &mut one, cx);
        let mut two = VisualTestContext::from_window(second, cx);

        for window in [first, second] {
            window
                .update(cx, |_, window, cx| {
                    let ext = ext(cx);
                    for id in MANY {
                        ext.open_page(window, cx, id);
                    }
                    ext.set_page_bars(
                        window,
                        cx,
                        "t00",
                        PageBars::new().status_bar(Tabs::new(MANY.map(tab)).selected("t00")),
                    );
                    ext.open_page(window, cx, "t00");
                })
                .unwrap();
            draw(window, cx);
        }

        let a_page_first_before = bounds(&mut one, "page-tab:t00").left();
        let b_page_first_before = bounds(&mut two, "page-tab:t00").left();
        let a_status_first_before = bounds(&mut one, "yard-tab-t00").left();
        let b_status_first_before = bounds(&mut two, "yard-tab-t00").left();
        let a_title_zone = bounds(&mut one, "page-tabs");
        let a_status_zone = bounds(&mut one, STATUS_ZONE);

        one.simulate_event(ScrollEvent {
            position: a_title_zone.center(),
            delta: ScrollDelta::Pixels(point(px(-5000.), px(0.))),
            ..Default::default()
        });
        one.simulate_event(ScrollEvent {
            position: a_status_zone.center(),
            delta: ScrollDelta::Pixels(point(px(-5000.), px(0.))),
            ..Default::default()
        });
        draw(first, cx);
        draw(second, cx);

        assert!(bounds(&mut one, "page-tab:t00").left() < a_page_first_before);
        assert!(bounds(&mut one, "yard-tab-t00").left() < a_status_first_before);
        assert_eq!(bounds(&mut two, "page-tab:t00").left(), b_page_first_before);
        assert_eq!(
            bounds(&mut two, "yard-tab-t00").left(),
            b_status_first_before
        );
    });
}

// 2. What is shared reaches both

#[gpui::test]
fn registering_updating_and_hiding_an_item_reach_both_windows(cx: &mut TestAppContext) {
    capture_logs(|_| {
        let app = large_app(cx, Bars::default(), root);
        let first = AnyWindowHandle::from(app.window());
        let mut one = app.visual(cx);
        let second = second_window(first, &mut one, cx);
        let mut two = VisualTestContext::from_window(second, cx);
        two.update(|window, _| window.activate_window());
        cx.run_until_parked();
        pump_frames(&mut one, cx);
        assert!(!one.update(|window, _| window.is_window_active()));

        cx.update(|cx| {
            ext(cx).register_item(cx, Item::new("late").at(Bar::Status(Side::Left)).text("A"));
        });
        cx.run_until_parked();
        pump_frames(&mut one, cx);
        pump_frames(&mut two, cx);
        let w_a = bounds(&mut one, "yard-item-late").size.width;
        let w_b = bounds(&mut two, "yard-item-late").size.width;

        cx.update(|cx| {
            ext(cx).update_item(cx, "late", |item| item.text("Much wider item text"));
        });
        cx.run_until_parked();
        pump_frames(&mut one, cx);
        pump_frames(&mut two, cx);
        assert!(bounds(&mut one, "yard-item-late").size.width > w_a);
        assert!(bounds(&mut two, "yard-item-late").size.width > w_b);

        cx.update(|cx| ext(cx).set_item_hidden(cx, "late", true));
        cx.run_until_parked();
        pump_frames(&mut one, cx);
        pump_frames(&mut two, cx);
        absent(&mut one, &["yard-item-late"]);
        absent(&mut two, &["yard-item-late"]);

        cx.update(|cx| ext(cx).set_item_hidden(cx, "late", false));
        cx.run_until_parked();
        pump_frames(&mut one, cx);
        pump_frames(&mut two, cx);
        bounds(&mut one, "yard-item-late");
        bounds(&mut two, "yard-item-late");
    });
}

#[gpui::test]
fn view_badge_updates_reach_both_windows(cx: &mut TestAppContext) {
    capture_logs(|_| {
        let app = large_app(cx, Bars::default(), populated);
        let first = AnyWindowHandle::from(app.window());
        let mut one = app.visual(cx);
        let second = second_window(first, &mut one, cx);
        let mut two = VisualTestContext::from_window(second, cx);
        two.update(|window, _| window.activate_window());
        cx.run_until_parked();
        pump_frames(&mut one, cx);
        assert!(!one.update(|window, _| window.is_window_active()));

        cx.update(|cx| ext(cx).set_view_badge(cx, "explorer", Some(7)));
        cx.run_until_parked();
        pump_frames(&mut one, cx);
        pump_frames(&mut two, cx);
        bounds(&mut one, "yard-view-badge-explorer");
        bounds(&mut two, "yard-view-badge-explorer");
        assert!(!one.update(|window, _| window.is_window_active()));

        cx.update(|cx| ext(cx).set_view_badge(cx, "explorer", None));
        cx.run_until_parked();
        pump_frames(&mut one, cx);
        pump_frames(&mut two, cx);
        absent(&mut one, &["yard-view-badge-explorer"]);
        absent(&mut two, &["yard-view-badge-explorer"]);
    });
}

#[gpui::test]
fn language_switch_updates_both_windows(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        fn fixture(cx: &mut App, ext: &Extension) {
            yard_i18n::register(
                cx,
                "probe",
                "en",
                r#"{"view.title":"Explorer EN","page.title":"Settings EN"}"#,
            )
            .unwrap();
            yard_i18n::register(
                cx,
                "probe",
                "vi",
                r#"{"view.title":"Kham pha VI","page.title":"Cai dat VI"}"#,
            )
            .unwrap();
            root(cx, ext);
            ext.register_view(
                cx,
                View::new("i18n-view")
                    .at(SideBar::Left)
                    .icon(IconName::Check.into())
                    .title_key("probe.view.title"),
                |_, cx| {
                    cx.new(|cx| TrackedView {
                        id: "i18n-view",
                        side_bar: true,
                        focus: cx.focus_handle(),
                    })
                    .into()
                },
            );
            ext.register_page(
                cx,
                Page::new("i18n-page").title_key("probe.page.title"),
                |_, cx| {
                    cx.new(|cx| TrackedView {
                        id: "i18n-page",
                        side_bar: false,
                        focus: cx.focus_handle(),
                    })
                    .into()
                },
            );
        }

        let app = builder(both_open(), fixture)
            .settings(json!({"language":{"locale":"en"}}))
            .boot(cx);
        let first = AnyWindowHandle::from(app.window());
        resize(first, cx, 1200., 900.);
        let mut one = app.visual(cx);
        let second = second_window(first, &mut one, cx);
        let mut two = VisualTestContext::from_window(second, cx);
        open(first, cx, "i18n-page");
        open(second, cx, "i18n-page");
        two.update(|window, _| window.activate_window());
        cx.run_until_parked();
        pump_frames(&mut one, cx);
        pump_frames(&mut two, cx);

        let translated_keys = |start: usize| -> Vec<String> {
            trace
                .lines()
                .into_iter()
                .skip(start)
                .filter(|line| line.target.starts_with("yard_i18n") && line.message == "translated")
                .filter_map(|line| line.fields.get("key").cloned())
                .collect()
        };

        app.write_settings(cx, json!({"language":{"locale":"vi"}}));
        cx.run_until_parked();
        for (window, visual) in [(first, &mut one), (second, &mut two)] {
            let start = trace.lines().len();
            draw(window, cx);
            let keys = translated_keys(start);
            assert!(
                keys.iter().any(|k| k == "probe.view.title"),
                "probe.view.title must be re-translated in {window:?}: {keys:?}"
            );
            assert!(
                keys.iter().any(|k| k == "probe.page.title"),
                "probe.page.title must be re-translated in {window:?}: {keys:?}"
            );
            assert!(
                keys.iter().any(|k| k == "yard_shell.window_bars.title_bar"),
                "title_bar label must be re-translated in {window:?}: {keys:?}"
            );
            let _ = visual;
        }
        assert!(!one.update(|window, _| window.is_window_active()));
        cx.read(|cx| {
            assert_eq!(yard_i18n::locale(cx).as_ref(), "vi");
            assert_eq!(yard_i18n::t(cx, "probe.view.title").as_ref(), "Kham pha VI");
            assert_eq!(yard_i18n::t(cx, "probe.page.title").as_ref(), "Cai dat VI");
        });
    });
}

// 3. A window closed while something of it waits

#[gpui::test]
fn closing_window_during_popup_deferred_close_is_clean(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        fn fixture(cx: &mut App, ext: &Extension) {
            root(cx, ext);
            counted_popup(cx, ext, "changing", Bar::Status(Side::Left));
        }

        let app = large_app(cx, Bars::default(), fixture);
        let first = AnyWindowHandle::from(app.window());
        let mut one = app.visual(cx);
        let second = second_window(first, &mut one, cx);
        let mut two = VisualTestContext::from_window(second, cx);

        click(&mut one, "yard-item-changing");
        draw(first, cx);
        click(&mut two, "yard-item-changing");
        draw(second, cx);
        assert_eq!(popup_counts(cx, first, "changing"), (1, 0));
        assert_eq!(popup_counts(cx, second, "changing"), (1, 0));

        let start_lines = trace.lines().len();
        let start_records = trace.records().len();
        // Queue deferred close in both windows, then remove window A before deferred runs.
        cx.update(|cx| ext(cx).set_item_hidden(cx, "changing", true));
        first
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
        draw(second, cx);

        assert_eq!(cx.windows(), [second]);
        assert_eq!(popup_counts(cx, first, "changing"), (1, 1));
        assert_eq!(popup_counts(cx, second, "changing"), (1, 1));
        absent(&mut two, &["yard-popup-changing", "yard-item-changing"]);
        assert_no_warnings_or_errors_since(trace, start_lines, start_records);
    });
}

#[gpui::test]
fn closing_window_with_pending_page_focus_move_is_clean(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        let (app, first) = app(cx, pages);
        let mut one = app.visual(cx);
        let second = second_window(first, &mut one, cx);
        let mut two = VisualTestContext::from_window(second, cx);

        // Open a page and draw once so BodyFrame queues the deferred run_transition,
        // then remove the window before run_until_parked executes it.
        first
            .update(cx, |_, window, cx| {
                ext(cx).open_page(window, cx, "one");
                window.refresh();
                window.draw(cx).clear(cx);
                window.remove_window();
            })
            .unwrap();
        cx.run_until_parked();

        assert_eq!(cx.windows(), [second]);
        open(second, cx, "two");
        assert_eq!(shown(&mut two), Some("two"));
        assert_no_warnings_or_errors(trace);
    });
}

#[gpui::test]
fn closing_window_during_side_bar_drag_is_clean(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        let app = large_app(cx, both_open(), populated);
        let first = AnyWindowHandle::from(app.window());
        let mut one = app.visual(cx);
        let second = second_window(first, &mut one, cx);
        let mut two = VisualTestContext::from_window(second, cx);

        let sash_a = bounds(&mut one, SASH_LEFT).center();
        one.simulate_mouse_move(sash_a, None, Default::default());
        one.simulate_mouse_down(sash_a, MouseButton::Left, Default::default());
        one.simulate_mouse_move(
            point(sash_a.x + px(40.), sash_a.y),
            MouseButton::Left,
            Default::default(),
        );
        // Close window A mid-drag (no mouse up).
        first
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();

        assert_eq!(cx.windows(), [second]);
        let before = bounds(&mut two, LEFT).size.width;
        let sash_b = bounds(&mut two, SASH_LEFT).center();
        drag(&mut two, sash_b, point(sash_b.x + px(32.), sash_b.y));
        draw(second, cx);
        assert!(bounds(&mut two, LEFT).size.width > before);
        assert_no_warnings_or_errors(trace);
    });
}

#[gpui::test]
fn closing_window_with_pending_bar_redraw_is_clean(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        let app = large_app(cx, Bars::default(), populated);
        let first = AnyWindowHandle::from(app.window());
        let mut one = app.visual(cx);
        let second = second_window(first, &mut one, cx);
        let mut two = VisualTestContext::from_window(second, cx);

        first
            .update(cx, |_, window, cx| {
                ext(cx).show_view(window, cx, "explorer");
                window.remove_window();
            })
            .unwrap();
        cx.run_until_parked();

        assert_eq!(cx.windows(), [second]);
        second
            .update(cx, |_, window, cx| {
                ext(cx).show_view(window, cx, "search");
            })
            .unwrap();
        draw(second, cx);
        assert_state(&mut two, SideBar::Left, true, "search");
        assert_no_warnings_or_errors(trace);
    });
}

#[gpui::test]
fn closing_window_while_page_view_is_being_made_is_clean(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        #[derive(Default)]
        struct SelfCloseStats {
            created: usize,
            dropped: usize,
        }
        impl Global for SelfCloseStats {}

        struct SelfClosingPage;
        impl Render for SelfClosingPage {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().id("self-close")
            }
        }

        fn fixture(cx: &mut App, ext: &Extension) {
            root(cx, ext);
            register_page(cx, ext, "other", "Other");
            ext.register_page(
                cx,
                Page::new("self-close").title("Self Close"),
                |window, cx| {
                    cx.default_global::<SelfCloseStats>().created += 1;
                    window.remove_window();
                    cx.new(|cx| {
                        cx.on_release(|_, cx| {
                            cx.default_global::<SelfCloseStats>().dropped += 1;
                        })
                        .detach();
                        SelfClosingPage
                    })
                    .into()
                },
            );
        }

        let (app, first) = app(cx, fixture);
        let mut one = app.visual(cx);
        let second = second_window(first, &mut one, cx);
        let mut two = VisualTestContext::from_window(second, cx);

        first
            .update(cx, |_, window, cx| {
                ext(cx).open_page(window, cx, "self-close");
            })
            .unwrap();
        cx.run_until_parked();

        assert_eq!(cx.windows(), [second]);
        open(second, cx, "other");
        assert!(two.debug_bounds("page-other").is_some());
        assert_no_warnings_or_errors(trace);
        let stats = cx.read(|cx| {
            let s = cx.global::<SelfCloseStats>();
            (s.created, s.dropped)
        });
        assert_eq!(
            stats,
            (1, 1),
            "page view built while its window closes must be released"
        );
    });
}

// 4. The order at closing

#[gpui::test]
fn closing_window_saves_pages_and_side_bars_and_releases_views(cx: &mut TestAppContext) {
    capture_logs(|_| {
        fn fixture(cx: &mut App, ext: &Extension) {
            root(cx, ext);
            register_counted_side_bar_view(cx, ext, "explorer", SideBar::Left, "Explorer", 10);
            register_page(cx, ext, "one", "Page One");
            register_page(cx, ext, "two", "Page Two");
            counted_popup(cx, ext, "pop", Bar::Status(Side::Right));
        }

        let home = builder(Bars::default(), root).boot(cx);
        let mut run = cx.new_app();
        restart_app(&mut run, &home, both_open(), fixture);
        let first = run.windows()[0];
        let mut one = activate_window(first, &mut run);
        resize(first, &mut run, 1200., 900.);
        let second = second_window(first, &mut one, &mut run);
        let mut two = activate_window(second, &mut run);

        open(first, &mut run, "one");
        open(first, &mut run, "two");
        click(&mut one, "yard-item-pop");
        draw(first, &mut run);

        open(second, &mut run, "one");
        click(&mut two, "yard-item-pop");
        draw(second, &mut run);

        // Close first of two: its views drop while second's survive.
        one.update(|window, _| window.activate_window());
        run.run_until_parked();
        dispatch(&mut one, "yard::CloseWindow");
        run.run_until_parked();
        assert_eq!(run.windows(), [second]);
        assert_eq!(side_bar_entity(&run, first, "explorer").2, 1);
        assert_eq!(window_lifetime(&run, first, "one"), (1, 1));
        assert_eq!(window_lifetime(&run, first, "two"), (1, 1));
        assert_eq!(popup_counts(&run, first, "pop"), (1, 1));
        assert_eq!(side_bar_entity(&run, second, "explorer").2, 0);
        assert_eq!(window_lifetime(&run, second, "one"), (1, 0));
        assert_eq!(popup_counts(&run, second, "pop"), (1, 0));

        // Resize second's side bar and close the last window: session keeps its pages & side bars.
        let sash = bounds(&mut two, SASH_LEFT).center();
        drag(&mut two, sash, point(sash.x + px(32.), sash.y));
        draw(second, &mut run);
        two.update(|window, _| window.activate_window());
        run.run_until_parked();
        dispatch(&mut two, "yard::CloseWindow");
        run.run_until_parked();
        settle_session(&mut run);

        assert_eq!(side_bar_entity(&run, second, "explorer").2, 1);
        assert_eq!(window_lifetime(&run, second, "one"), (1, 1));
        assert_eq!(popup_counts(&run, second, "pop"), (1, 1));

        let session = saved_session(&home);
        let windows = session["windows"].as_array().expect("windows array");
        assert_eq!(windows.len(), 1);
        assert_eq!(windows[0]["pages"], json!(["one"]));
        assert_eq!(windows[0]["selected_page"], json!("one"));
        assert_eq!(windows[0]["side_bars"][0]["open"], json!(true));
        assert_eq!(windows[0]["side_bars"][0]["view"], json!("explorer"));
        assert!(windows[0]["side_bars"][0]["width_rems"].as_f64().unwrap() > 16.);
    });
}

// 5. Opening

#[gpui::test]
fn first_frame_of_new_and_restored_window_has_side_bars_pages_and_claims(cx: &mut TestAppContext) {
    capture_logs(|_| {
        #[derive(Default)]
        struct FrameProbe {
            seen_side_bar: Rc<Cell<bool>>,
            seen_page: Rc<Cell<bool>>,
            seen_claim: Rc<Cell<bool>>,
        }
        impl Global for FrameProbe {}

        struct ClaimingPage {
            seen: Rc<Cell<bool>>,
        }
        impl Render for ClaimingPage {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                self.seen.set(true);
                div().id("claimed-page").size_full()
            }
        }

        struct FlagSideBar {
            seen: Rc<Cell<bool>>,
        }
        impl Render for FlagSideBar {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                self.seen.set(true);
                div().id("flag-sb").size_full()
            }
        }

        fn fixture(cx: &mut App, ext: &Extension) {
            let probe = FrameProbe::default();
            let sb_seen = probe.seen_side_bar.clone();
            let page_seen = probe.seen_page.clone();
            let claim_seen = probe.seen_claim.clone();
            cx.set_global(probe);
            root(cx, ext);
            ext.register_view(
                cx,
                View::new("explorer")
                    .at(SideBar::Left)
                    .icon(IconName::Check.into())
                    .title("Explorer"),
                move |_, cx| {
                    let sb_seen = sb_seen.clone();
                    cx.new(|_| FlagSideBar { seen: sb_seen }).into()
                },
            );
            let ext_for_page = ext.clone();
            ext.register_page(
                cx,
                Page::new("claimed").title("Claimed"),
                move |window, cx| {
                    ext_for_page.set_page_bars(
                        window,
                        cx,
                        "claimed",
                        PageBars::new().status_bar([Item::new("first-frame-claim")
                            .text("Claim")
                            .on_click(Click::action(BarControl))]),
                    );
                    claim_seen.set(true);
                    let page_seen = page_seen.clone();
                    cx.new(|_| ClaimingPage { seen: page_seen }).into()
                },
            );
        }

        // New window with startup page and open_at_first side bar.
        let mut fresh = cx.new_app();
        let app = builder(Bars::default().open_at_first(SideBar::Left), |cx, ext| {
            fixture(cx, ext);
            yard_shell::set_startup_pages(cx, vec!["claimed".into()]);
        })
        .settings(json!({"theme":{"ui_font_size":16}}))
        .boot(&mut fresh);
        let window = AnyWindowHandle::from(app.window());
        fresh.simulate_window_resize(window, size(px(1200.), px(900.)));
        window
            .update(&mut fresh, |_, window, cx| {
                window.draw(cx).clear(cx);
            })
            .unwrap();
        let mut visual = VisualTestContext::from_window(window, &fresh);
        let (sb_ok, page_ok, claim_ok) = fresh.read(|cx| {
            let p = cx.global::<FrameProbe>();
            (p.seen_side_bar.get(), p.seen_page.get(), p.seen_claim.get())
        });
        assert!(sb_ok, "fresh window first frame has side bar");
        assert!(page_ok, "fresh window first frame has page");
        assert!(claim_ok, "fresh window first frame set page claim");
        assert!(
            visual.debug_bounds("yard-item-first-frame-claim").is_some(),
            "fresh window first frame draws the page claim"
        );
        drop(visual);
        drop(fresh);

        // Restored window from session.json.
        let home = builder(Bars::default(), root).boot(cx);
        let session_path = home.paths().session_file();
        fs::create_dir_all(session_path.parent().unwrap()).unwrap();
        fs::write(
            &session_path,
            json!({
                "version": 1,
                "windows": [{
                    "bounds": {"state": "windowed", "x": 0, "y": 0, "width": 1200, "height": 900},
                    "display": null,
                    "layout": "yard.default",
                    "layers": {},
                    "side_bars": [{"open": true, "view": "explorer", "width_rems": 18.0}, null],
                    "pages": ["claimed"],
                    "selected_page": "claimed"
                }]
            })
            .to_string(),
        )
        .unwrap();
        let mut restored = cx.new_app();
        restart_app(&mut restored, &home, Bars::default(), fixture);
        let window = restored.windows()[0];
        let mut visual = VisualTestContext::from_window(window, &restored);
        let (sb_ok, page_ok, claim_ok) = restored.read(|cx| {
            let p = cx.global::<FrameProbe>();
            (p.seen_side_bar.get(), p.seen_page.get(), p.seen_claim.get())
        });
        assert!(sb_ok, "restored window first frame has side bar");
        assert!(page_ok, "restored window first frame has page");
        assert!(claim_ok, "restored window first frame set page claim");
        assert!(
            visual.debug_bounds("yard-item-first-frame-claim").is_some(),
            "restored window first frame draws the page claim"
        );
    });
}

#[gpui::test]
fn show_background_jobs_before_first_draw_opens_popup_in_first_frame(cx: &mut TestAppContext) {
    capture_logs(|_| {
        let app = large_app(cx, Bars::default(), root);
        let first = AnyWindowHandle::from(app.window());
        let mut one = app.visual(cx);
        dispatch(&mut one, "yard::NewWindow");
        cx.run_until_parked();
        let second = cx
            .windows()
            .into_iter()
            .find(|window| *window != first)
            .unwrap();
        let mut two = VisualTestContext::from_window(second, cx);
        let document =
            two.update(|window, cx| yard_shell::node_focus_handle(window, cx, "document").unwrap());

        dispatch(&mut two, "yard::ShowBackgroundJobs");
        cx.run_until_parked();
        second
            .update(cx, |_, window, cx| {
                window.draw(cx).clear(cx);
            })
            .unwrap();

        let popup = bounds(&mut two, "yard-popup-background-jobs");
        let viewport = two
            .update(|window, _| gpui::Bounds::new(point(px(0.), px(0.)), window.viewport_size()));
        assert_eq!(
            viewport.intersect(&popup),
            popup,
            "popup must lie inside the second window: {popup:?} vs {viewport:?}"
        );
        let focused = two.update(|window, cx| window.focused(cx));
        assert!(focused.is_some(), "keyboard focus must be inside the popup");
        assert_ne!(focused, Some(document));

        draw(first, cx);
        absent(&mut one, &["yard-popup-background-jobs"]);

        // Escape only closes the popup when focus is inside the ItemPopup context.
        press_key(&mut two, "escape");
        cx.run_until_parked();
        draw(second, cx);
        absent(&mut two, &["yard-popup-background-jobs"]);
    });
}

#[gpui::test]
fn first_drawn_view_stays_shown_and_saved_when_an_earlier_ordered_view_registers_later(
    cx: &mut TestAppContext,
) {
    capture_logs(|_| {
        let home = builder(Bars::default(), root)
            .settings(json!({"theme":{"ui_font_size":16}}))
            .boot(cx);
        let mut run = cx.new_app();
        restart_app(
            &mut run,
            &home,
            Bars::default().open_at_first(SideBar::Left),
            root,
        );
        let window = run.windows()[0];
        let mut visual = activate_window(window, &mut run);
        resize(window, &mut run, 1200., 900.);
        assert!(
            visual
                .update(|window, cx| side_bar_state(window, cx, SideBar::Left))
                .is_none()
        );

        run.update(|cx| {
            let ext = ext(cx);
            register_counted_side_bar_view(cx, &ext, "alpha", SideBar::Left, "Alpha", 10);
        });
        draw(window, &mut run);
        assert_state(&mut visual, SideBar::Left, true, "alpha");
        bounds(&mut visual, "counted-sb-alpha");

        run.update(|cx| {
            let ext = ext(cx);
            register_counted_side_bar_view(cx, &ext, "beta", SideBar::Left, "Beta", 0);
        });
        draw(window, &mut run);
        assert_state(&mut visual, SideBar::Left, true, "alpha");
        bounds(&mut visual, "counted-sb-alpha");
        absent(&mut visual, &["counted-sb-beta"]);

        visual.update(|window, _| window.activate_window());
        run.run_until_parked();
        dispatch(&mut visual, "yard::CloseWindow");
        run.run_until_parked();
        settle_session(&mut run);

        let session = saved_session(&home);
        let saved = &session["windows"][0]["side_bars"][0];
        assert_eq!(saved["open"], json!(true));
        assert_eq!(saved["view"], json!("alpha"));
    });
}

#[gpui::test]
fn toggle_opens_first_view_after_an_earlier_ordered_view_registers_later(cx: &mut TestAppContext) {
    capture_logs(|_| {
        let home = builder(Bars::default(), root)
            .settings(json!({"theme":{"ui_font_size":16}}))
            .boot(cx);
        let mut run = cx.new_app();
        restart_app(&mut run, &home, Bars::default(), root);
        let window = run.windows()[0];
        let mut visual = activate_window(window, &mut run);
        resize(window, &mut run, 1200., 900.);
        assert!(
            visual
                .update(|window, cx| side_bar_state(window, cx, SideBar::Left))
                .is_none()
        );

        run.update(|cx| {
            let ext = ext(cx);
            register_counted_side_bar_view(cx, &ext, "alpha", SideBar::Left, "Alpha", 10);
        });
        draw(window, &mut run);
        assert_state(&mut visual, SideBar::Left, false, "alpha");

        run.update(|cx| {
            let ext = ext(cx);
            register_counted_side_bar_view(cx, &ext, "beta", SideBar::Left, "Beta", 0);
        });
        draw(window, &mut run);
        assert_state(&mut visual, SideBar::Left, false, "alpha");

        click(&mut visual, TOGGLE_LEFT);
        draw(window, &mut run);
        assert_state(&mut visual, SideBar::Left, true, "alpha");
        bounds(&mut visual, "counted-sb-alpha");
        absent(&mut visual, &["counted-sb-beta"]);
    });
}

#[gpui::test]
fn show_view_at_first_and_resize_keep_shown_view_and_width_when_an_earlier_ordered_view_registers_later(
    cx: &mut TestAppContext,
) {
    capture_logs(|_| {
        let home = builder(Bars::default(), root)
            .settings(json!({"theme":{"ui_font_size":16}}))
            .boot(cx);
        let mut run = cx.new_app();
        restart_app(
            &mut run,
            &home,
            Bars::default().open_at_first(SideBar::Left),
            root,
        );
        let window = run.windows()[0];
        let mut visual = activate_window(window, &mut run);
        resize(window, &mut run, 1200., 900.);

        run.update(|cx| {
            let ext = ext(cx);
            register_counted_side_bar_view(cx, &ext, "alpha", SideBar::Left, "Alpha", 10);
        });
        draw(window, &mut run);
        assert_state(&mut visual, SideBar::Left, true, "alpha");
        bounds(&mut visual, "counted-sb-alpha");

        run.update(|cx| ext(cx).show_view_at_first(cx, "alpha"));
        draw(window, &mut run);

        let rem = run.read(yard_ui::ui_font_size);
        let sash = bounds(&mut visual, SASH_LEFT).center();
        let before = bounds(&mut visual, LEFT).size.width;
        drag(&mut visual, sash, point(sash.x + rem * 8., sash.y));
        draw(window, &mut run);
        let resized = bounds(&mut visual, LEFT).size.width;
        assert!(resized > before, "side bar width must increase after drag");

        run.update(|cx| {
            let ext = ext(cx);
            register_counted_side_bar_view(cx, &ext, "beta", SideBar::Left, "Beta", 0);
        });
        draw(window, &mut run);
        assert_state(&mut visual, SideBar::Left, true, "alpha");
        bounds(&mut visual, "counted-sb-alpha");
        absent(&mut visual, &["counted-sb-beta"]);
        assert_eq!(bounds(&mut visual, LEFT).size.width, resized);

        visual.update(|window, _| window.activate_window());
        run.run_until_parked();
        dispatch(&mut visual, "yard::CloseWindow");
        run.run_until_parked();
        settle_session(&mut run);

        let session = saved_session(&home);
        let saved = &session["windows"][0]["side_bars"][0];
        assert_eq!(saved["open"], json!(true));
        assert_eq!(saved["view"], json!("alpha"));
        let saved_width = saved["width_rems"].as_f64().expect("saved width_rems");
        let expected_rems = f64::from(resized / rem);
        assert!(
            (saved_width - expected_rems).abs() < 0.25,
            "saved width {saved_width} should match resized width {expected_rems}"
        );
    });
}

#[gpui::test]
fn view_registered_by_root_factory_before_first_draw_shows_and_is_saved(cx: &mut TestAppContext) {
    capture_logs(|_| {
        fn fixture(cx: &mut App, ext: &Extension) {
            cx.set_global(Probe(ext.clone()));
            ext.register(cx, "probe.root-with-view", &[], |node, _, window, cx| {
                let ext = cx.global::<Probe>().0.clone();
                register_counted_side_bar_view(cx, &ext, "beta", SideBar::Left, "Beta", 0);
                let focus = yard_shell::focus_handle(window, cx, &node.to_string())
                    .expect("shell node focus handle")
                    .tab_index(0)
                    .tab_stop(true);
                cx.new(|_| TrackedView {
                    id: "document",
                    side_bar: false,
                    focus,
                })
                .into()
            });
            ext.place_root(cx, "document", "probe.root-with-view");
            register_counted_side_bar_view(cx, ext, "alpha", SideBar::Left, "Alpha", 10);
        }

        let home = builder(Bars::default(), root)
            .settings(json!({"theme":{"ui_font_size":16}}))
            .boot(cx);
        let mut run = cx.new_app();
        restart_app(
            &mut run,
            &home,
            Bars::default().open_at_first(SideBar::Left),
            fixture,
        );
        let window = run.windows()[0];
        let mut visual = activate_window(window, &mut run);
        resize(window, &mut run, 1200., 900.);

        assert_state(&mut visual, SideBar::Left, true, "beta");
        bounds(&mut visual, "counted-sb-beta");
        absent(&mut visual, &["counted-sb-alpha"]);

        visual.update(|window, _| window.activate_window());
        run.run_until_parked();
        dispatch(&mut visual, "yard::CloseWindow");
        run.run_until_parked();
        settle_session(&mut run);

        let session = saved_session(&home);
        let saved = &session["windows"][0]["side_bars"][0];
        assert_eq!(saved["open"], json!(true));
        assert_eq!(saved["view"], json!("beta"));
    });
}

// 6. An inactive window

#[gpui::test]
fn inactive_window_shows_changed_badge_item_and_page_without_activating(cx: &mut TestAppContext) {
    capture_logs(|_| {
        fn fixture(cx: &mut App, ext: &Extension) {
            populated(cx, ext);
            register_page(cx, ext, "one", "Page One");
            text_item(cx, ext, "changing", Bar::Title(Side::Left), "A");
        }

        let app = large_app(cx, Bars::default(), fixture);
        let first = AnyWindowHandle::from(app.window());
        let mut one = app.visual(cx);
        let original_width = bounds(&mut one, "yard-item-changing").size.width;
        let second = second_window(first, &mut one, cx);
        let mut two = VisualTestContext::from_window(second, cx);
        two.update(|window, _| window.activate_window());
        cx.run_until_parked();
        pump_frames(&mut one, cx);
        assert!(!one.update(|window, _| window.is_window_active()));

        // Badge change.
        cx.update(|cx| ext(cx).set_view_badge(cx, "explorer", Some(9)));
        cx.run_until_parked();
        pump_frames(&mut one, cx);
        bounds(&mut one, "yard-view-badge-explorer");
        assert!(!one.update(|window, _| window.is_window_active()));

        // Item change.
        cx.update(|cx| {
            ext(cx).update_item(cx, "changing", |item| item.text("Much wider inactive text"));
        });
        cx.run_until_parked();
        pump_frames(&mut one, cx);
        assert!(bounds(&mut one, "yard-item-changing").size.width > original_width);
        assert!(!one.update(|window, _| window.is_window_active()));

        // Page change.
        first
            .update(cx, |_, window, cx| ext(cx).open_page(window, cx, "one"))
            .unwrap();
        cx.run_until_parked();
        pump_frames(&mut one, cx);
        bounds(&mut one, "page-one");
        assert!(!one.update(|window, _| window.is_window_active()));
    });
}

// 7. Calls inside callbacks

#[gpui::test]
fn callbacks_and_factories_may_change_items_pages_and_side_bars(cx: &mut TestAppContext) {
    capture_logs(|_| {
        gpui::actions!(probe, [MutateFromItem]);

        type Press = Rc<dyn Fn(&mut Window, &mut App)>;

        struct ActionButton {
            selector: &'static str,
            focus: FocusHandle,
            on_press: Press,
        }
        impl Render for ActionButton {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let on_press = self.on_press.clone();
                let selector = self.selector;
                div()
                    .id(selector)
                    .debug_selector(move || selector.into())
                    .track_focus(&self.focus)
                    .size_full()
                    .on_click(move |_, window, cx| on_press(window, cx))
            }
        }

        struct MutatingPopup {
            focus: FocusHandle,
            on_press: Press,
        }
        impl Focusable for MutatingPopup {
            fn focus_handle(&self, _: &App) -> FocusHandle {
                self.focus.clone()
            }
        }
        impl EventEmitter<DismissEvent> for MutatingPopup {}
        impl Render for MutatingPopup {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let on_press = self.on_press.clone();
                div()
                    .id("mutating-popup-btn")
                    .debug_selector(|| "mutating-popup-btn".into())
                    .track_focus(&self.focus)
                    .w(px(160.))
                    .h(px(60.))
                    .on_click(cx.listener(move |_, _, window, cx| {
                        on_press(window, cx);
                        cx.emit(DismissEvent);
                    }))
            }
        }

        fn fixture(cx: &mut App, ext: &Extension) {
            root(cx, ext);
            text_item(cx, ext, "target", Bar::Status(Side::Left), "Init");

            let ext_item = ext.clone();
            ext.on_action(cx, move |_: &MutateFromItem, window, cx| {
                ext_item.update_item(cx, "target", |i| i.text("From item"));
                ext_item.open_page(window, cx, "cb-page");
                ext_item.show_view(window, cx, "cb-sb");
            });
            ext.register_item(
                cx,
                Item::new("trigger-action")
                    .at(Bar::Status(Side::Left))
                    .text("Run")
                    .on_click(Click::action(MutateFromItem)),
            );

            let ext_pop_new = ext.clone();
            let ext_pop_click = ext.clone();
            ext.register_item(
                cx,
                Item::new("trigger-popup")
                    .at(Bar::Status(Side::Right))
                    .text("Pop")
                    .on_click(Click::popup(move |window, cx| {
                        ext_pop_new.update_item(cx, "target", |i| i.text("From popup new"));
                        ext_pop_new.open_page(window, cx, "cb-page");
                        ext_pop_new.show_view(window, cx, "cb-sb");
                        let ext_click = ext_pop_click.clone();
                        let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                        cx.new(|_| MutatingPopup {
                            focus,
                            on_press: Rc::new(move |window, cx| {
                                ext_click.update_item(cx, "target", |i| i.text("From popup click"));
                                ext_click.close_page(window, cx, "cb-page");
                                ext_click.toggle_view(window, cx, "cb-sb");
                            }),
                        })
                        .into()
                    })),
            );

            let ext_page_new = ext.clone();
            let ext_page_click = ext.clone();
            ext.register_page(
                cx,
                Page::new("cb-page").title("CB Page"),
                move |window, cx| {
                    ext_page_new.set_page_bars(
                        window,
                        cx,
                        "cb-page",
                        PageBars::new().status_bar([Item::new("cb-claim").text("Claim")]),
                    );
                    ext_page_new.update_item(cx, "target", |i| i.text("From page new"));
                    let ext_click = ext_page_click.clone();
                    let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                    cx.new(|_| ActionButton {
                        selector: "cb-page-btn",
                        focus,
                        on_press: Rc::new(move |window, cx| {
                            ext_click.update_item(cx, "target", |i| i.text("From page click"));
                            ext_click.show_view(window, cx, "cb-sb-2");
                            ext_click.close_page(window, cx, "cb-page");
                        }),
                    })
                    .into()
                },
            );

            let ext_sb_new = ext.clone();
            let ext_sb_click = ext.clone();
            ext.register_view(
                cx,
                View::new("cb-sb")
                    .at(SideBar::Left)
                    .icon(IconName::Check.into())
                    .title("CB SB"),
                move |window, cx| {
                    ext_sb_new.update_item(cx, "target", |i| i.text("From sb new"));
                    ext_sb_new.open_page(window, cx, "cb-page");
                    let ext_click = ext_sb_click.clone();
                    let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                    cx.new(|_| ActionButton {
                        selector: "cb-sb-btn",
                        focus,
                        on_press: Rc::new(move |window, cx| {
                            ext_click.update_item(cx, "target", |i| i.text("From sb click"));
                            ext_click.open_page(window, cx, "cb-page");
                            ext_click.show_view(window, cx, "cb-sb-2");
                        }),
                    })
                    .into()
                },
            );
            ext.register_view(
                cx,
                View::new("cb-sb-2")
                    .at(SideBar::Left)
                    .icon(IconName::Check.into())
                    .title("CB SB 2"),
                |_, cx| {
                    cx.new(|cx| ActionButton {
                        selector: "cb-sb-2-btn",
                        focus: cx.focus_handle(),
                        on_press: Rc::new(|_, _| {}),
                    })
                    .into()
                },
            );
        }

        let app = large_app(cx, Bars::default(), fixture);
        let window = AnyWindowHandle::from(app.window());
        let mut visual = app.visual(cx);

        // Item action opens page, shows side bar, updates item.
        click(&mut visual, "yard-item-trigger-action");
        draw(window, cx);
        assert_state(&mut visual, SideBar::Left, true, "cb-sb");
        assert_eq!(open_ids(window, cx), ["cb-page"]);
        bounds(&mut visual, "yard-item-cb-claim");

        // Side bar button switches side bar view and keeps page open.
        click(&mut visual, "cb-sb-btn");
        draw(window, cx);
        assert_state(&mut visual, SideBar::Left, true, "cb-sb-2");
        assert_eq!(open_ids(window, cx), ["cb-page"]);

        // Page button closes page.
        click(&mut visual, "cb-page-btn");
        draw(window, cx);
        assert!(open_ids(window, cx).is_empty());

        // Popup factory opens page & toggles side bar; clicking popup dismisses, closes page, toggles side bar.
        click(&mut visual, "yard-item-trigger-popup");
        draw(window, cx);
        assert_eq!(open_ids(window, cx), ["cb-page"]);
        assert_state(&mut visual, SideBar::Left, true, "cb-sb");
        click(&mut visual, "mutating-popup-btn");
        draw(window, cx);
        assert!(open_ids(window, cx).is_empty());
        assert_state(&mut visual, SideBar::Left, false, "cb-sb");
        absent(&mut visual, &["yard-popup-trigger-popup"]);
    });
}
