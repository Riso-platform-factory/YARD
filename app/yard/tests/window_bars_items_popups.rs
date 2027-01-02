use gpui::StatefulInteractiveElement;
mod window_bars_support;

use gpui::{
    AnyWindowHandle, App, AppContext, Context, DismissEvent, EventEmitter, FocusHandle, Focusable,
    Global, InteractiveElement, IntoElement, ParentElement, Render, ScrollDelta, ScrollEvent,
    Styled, TestAppContext, VisualTestContext, WeakEntity, Window, div, point, px, size,
};
use window_bars_support::*;
use yard_app::{Bar, Bars, Click, End, Item, Side};
use yard_shell::Extension;
use yard_test::press_key;
use yard_ui::IconName;

#[derive(Default)]
struct PopupViews {
    created: usize,
    dropped: usize,
    last: Option<WeakEntity<Details>>,
}
impl Global for PopupViews {}

struct Details {
    focus: FocusHandle,
    width: f32,
    height: f32,
}

impl Focusable for Details {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EventEmitter<DismissEvent> for Details {}

impl Render for Details {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        yard_ui::v_flex()
            .id("popup-details")
            .w(px(self.width))
            .h(px(self.height))
            .flex_shrink_0()
            .track_focus(&self.focus)
            .justify_end()
            .child(
                div()
                    .h(px(16.))
                    .w_full()
                    .debug_selector(|| "popup-far-content".into()),
            )
    }
}

fn cases() -> [(Bar, &'static str, &'static str, &'static str); 8] {
    [
        (
            Bar::Title(Side::Left),
            "title-left",
            "yard-item-title-left",
            "yard-popup-title-left",
        ),
        (
            Bar::Title(Side::Center),
            "title-center",
            "yard-item-title-center",
            "yard-popup-title-center",
        ),
        (
            Bar::Title(Side::Right),
            "title-right",
            "yard-item-title-right",
            "yard-popup-title-right",
        ),
        (
            Bar::Status(Side::Left),
            "status-left",
            "yard-item-status-left",
            "yard-popup-status-left",
        ),
        (
            Bar::Status(Side::Center),
            "status-center",
            "yard-item-status-center",
            "yard-popup-status-center",
        ),
        (
            Bar::Status(Side::Right),
            "status-right",
            "yard-item-status-right",
            "yard-popup-status-right",
        ),
        (
            Bar::Activity(End::Top),
            "activity-top",
            "yard-item-activity-top",
            "yard-popup-activity-top",
        ),
        (
            Bar::Activity(End::Bottom),
            "activity-bottom",
            "yard-item-activity-bottom",
            "yard-popup-activity-bottom",
        ),
    ]
}

fn popup_item(cx: &mut App, ext: &Extension, id: &'static str, bar: Bar, width: f32, height: f32) {
    ext.register_item(
        cx,
        Item::new(id)
            .at(bar)
            .icon(IconName::Check.into())
            .tooltip(id)
            .on_click(Click::popup(move |_, cx| {
                let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                let entity = cx.new(|cx| {
                    cx.on_release(|_, cx| cx.default_global::<PopupViews>().dropped += 1)
                        .detach();
                    Details {
                        focus,
                        width,
                        height,
                    }
                });
                let views = cx.default_global::<PopupViews>();
                views.created += 1;
                views.last = Some(entity.downgrade());
                entity.into()
            })),
    );
}

fn popups(cx: &mut App, ext: &Extension) {
    root(cx, ext);
    for (bar, id, _, _) in cases() {
        popup_item(cx, ext, id, bar, 180., 120.);
    }
}

fn near(actual: gpui::Pixels, expected: gpui::Pixels, edge: &str) {
    assert!(
        (actual - expected).abs() <= px(1.),
        "{edge}: {actual:?} vs {expected:?}"
    );
}

#[gpui::test]
fn each_popup_attaches_to_its_item_and_lines_up_on_its_side(cx: &mut TestAppContext) {
    let app = large_app(cx, Bars::default(), popups);
    let mut visual = app.visual(cx);
    for (bar, id, trigger, popup) in cases() {
        click(&mut visual, trigger);
        app.draw(cx);
        let item = bounds(&mut visual, trigger);
        let panel = bounds(&mut visual, popup);
        let (viewport, margin) =
            visual.update(|window, _| (window.viewport_size(), window.rem_size() / 2.));
        let fitted_x =
            |x: gpui::Pixels| x.clamp(margin, viewport.width - margin - panel.size.width);
        let fitted_y =
            |y: gpui::Pixels| y.clamp(margin, viewport.height - margin - panel.size.height);
        match &bar {
            Bar::Title(_) => near(panel.top(), item.bottom(), id),
            Bar::Status(_) => near(panel.bottom(), item.top(), id),
            Bar::Activity(_) => near(panel.left(), item.right(), id),
            #[allow(unreachable_patterns)]
            _ => unreachable!("cases covers window bars only"),
        }
        match &bar {
            Bar::Title(Side::Left) | Bar::Status(Side::Left) => {
                near(panel.left(), fitted_x(item.left()), id)
            }
            Bar::Title(Side::Center) | Bar::Status(Side::Center) => near(
                panel.left(),
                fitted_x(item.center().x - panel.size.width / 2.),
                id,
            ),
            Bar::Title(Side::Right) | Bar::Status(Side::Right) => {
                near(panel.left(), fitted_x(item.right() - panel.size.width), id)
            }
            Bar::Activity(End::Top) => near(panel.top(), fitted_y(item.top()), id),
            Bar::Activity(End::Bottom) => {
                near(panel.top(), fitted_y(item.bottom() - panel.size.height), id)
            }
            #[allow(unreachable_patterns)]
            _ => unreachable!("cases covers window bars only"),
        }
        press_key(&mut visual, "escape");
        app.draw(cx);
        absent(&mut visual, &[popup]);
    }
}

fn oversize(cx: &mut App, ext: &Extension) {
    root(cx, ext);
    popup_item(cx, ext, "wide", Bar::Activity(End::Top), 300., 120.);
    popup_item(cx, ext, "tall", Bar::Status(Side::Right), 110., 170.);
}

#[gpui::test]
fn small_window_moves_an_overflowing_popup_inside_without_shrinking_it(cx: &mut TestAppContext) {
    let app = large_app(cx, Bars::default(), oversize);
    resize(app.window().into(), cx, 320., 190.);
    let mut visual = app.visual(cx);
    let viewport = gpui::Bounds::new(point(px(0.), px(0.)), size(px(320.), px(190.)));
    for (trigger, popup, width, height) in [
        ("yard-item-wide", "yard-popup-wide", 300., 120.),
        ("yard-item-tall", "yard-popup-tall", 110., 170.),
    ] {
        let item = bounds(&mut visual, trigger);
        if trigger == "yard-item-wide" {
            assert!(item.right() + px(width) > viewport.right());
            assert!(item.left() - px(width) < viewport.left());
        } else {
            assert!(item.top() - px(height) < viewport.top());
            assert!(item.bottom() + px(height) > viewport.bottom());
        }
        click(&mut visual, trigger);
        app.draw(cx);
        let panel = bounds(&mut visual, popup);
        assert_eq!(panel.size, size(px(width + 2.), px(height + 2.)));
        assert_eq!(viewport.intersect(&panel), panel);
        press_key(&mut visual, "escape");
        app.draw(cx);
    }
}

#[gpui::test]
fn activity_popup_flips_left_when_the_right_margin_leaves_no_room(cx: &mut TestAppContext) {
    fn narrow_popup(cx: &mut App, ext: &Extension) {
        root(cx, ext);
        popup_item(cx, ext, "narrow", Bar::Activity(End::Top), 3., 60.);
    }
    let app = builder(Bars::default(), narrow_popup)
        .settings(serde_json::json!({"theme":{"ui_font_size":22}}))
        .boot(cx);
    resize(app.window().into(), cx, 1200., 900.);
    let mut visual = app.visual(cx);
    let selector = "yard-item-narrow";
    let margin = visual.update(|window, _| window.rem_size() / 2.);
    let width = bounds(&mut visual, selector).right() + margin + px(1.);
    resize(app.window().into(), cx, width.as_f32(), 270.);
    let item = bounds(&mut visual, selector);
    assert!(item.left() >= margin + px(5.));
    assert!(item.right() + px(5.) > width - margin);
    click(&mut visual, selector);
    app.draw(cx);
    let popup = bounds(&mut visual, "yard-popup-narrow");
    assert_eq!(popup.size, size(px(5.), px(62.)));
    assert!(
        popup.right() <= item.left() && popup.left() >= margin,
        "{popup:?} must flip to the left of {item:?}"
    );
}

fn focused(visual: &mut VisualTestContext) -> FocusHandle {
    visual
        .update(|window, cx| window.focused(cx))
        .expect("keyboard focus")
}

fn counts(cx: &TestAppContext) -> (usize, usize) {
    cx.read(|cx| {
        let views = cx.global::<PopupViews>();
        (views.created, views.dropped)
    })
}

#[gpui::test]
fn each_close_path_returns_focus_and_releases_the_view(cx: &mut TestAppContext) {
    let app = large_app(cx, Bars::default(), single_title_popup);
    let mut visual = app.visual(cx);
    let trigger = "yard-item-title-left";
    let panel = "yard-popup-title-left";
    let body =
        visual.update(|window, cx| yard_shell::node_focus_handle(window, cx, "document").unwrap());
    visual.update(|window, cx| body.focus(window, cx));
    press_key(&mut visual, "shift-f6");
    app.draw(cx);
    let item_focus = focused(&mut visual);
    assert_ne!(item_focus, body);
    for (index, close) in ["escape", "trigger", "dismiss-event"]
        .into_iter()
        .enumerate()
    {
        // Keyboard opening starts from the known trigger focus and also checks
        // that mouse opening and keyboard opening share the focus behavior.
        if index == 0 {
            press_key(&mut visual, "enter");
        } else {
            click(&mut visual, trigger);
        }
        app.draw(cx);
        let hit = bounds(&mut visual, panel).center();
        let entity = cx.read(|cx| cx.global::<PopupViews>().last.clone().unwrap());
        let popup_focus = cx.read(|cx| entity.upgrade().unwrap().read(cx).focus.clone());
        assert_eq!(focused(&mut visual), popup_focus, "{close}");
        assert_eq!(counts(cx), (index + 1, index));
        visual.simulate_click(hit, Default::default());
        app.draw(cx);
        bounds(&mut visual, panel);
        match close {
            "escape" => press_key(&mut visual, "escape"),
            "trigger" => click(&mut visual, trigger),
            "dismiss-event" => visual.update(|_, cx| {
                entity
                    .upgrade()
                    .unwrap()
                    .update(cx, |_, cx| cx.emit(DismissEvent));
            }),
            _ => unreachable!(),
        }
        app.draw(cx);
        absent(&mut visual, &[panel]);
        assert_eq!(focused(&mut visual), item_focus, "{close}");
        assert_eq!(counts(cx), (index + 1, index + 1), "{close}");
        assert!(entity.upgrade().is_none(), "{close}");
    }
}

#[gpui::test]
fn replacement_is_local_to_one_window(cx: &mut TestAppContext) {
    let app = large_app(cx, Bars::default(), popups);
    let first = AnyWindowHandle::from(app.window());
    let mut one = app.visual(cx);
    dispatch(&mut one, "yard::NewWindow");
    cx.run_until_parked();
    let second = cx
        .windows()
        .into_iter()
        .find(|window| *window != first)
        .unwrap();
    resize(second, cx, 1200., 900.);
    let mut two = VisualTestContext::from_window(second, cx);

    click(&mut one, "yard-item-title-left");
    draw(first, cx);
    click(&mut two, "yard-item-title-left");
    draw(second, cx);
    bounds(&mut one, "yard-popup-title-left");
    bounds(&mut two, "yard-popup-title-left");

    click(&mut two, "yard-item-status-right");
    draw(second, cx);
    absent(&mut two, &["yard-popup-title-left"]);
    bounds(&mut two, "yard-popup-status-right");
    bounds(&mut one, "yard-popup-title-left");
    absent(&mut one, &["yard-popup-status-right"]);
    assert_eq!(counts(cx), (3, 1));
}

fn single_title_popup(cx: &mut App, ext: &Extension) {
    root(cx, ext);
    popup_item(cx, ext, "title-left", Bar::Title(Side::Left), 180., 120.);
}

fn click_title_popup(visual: &mut VisualTestContext) {
    click(visual, "yard-item-title-left");
}

#[gpui::test]
fn f6_leaves_the_popup_and_drops_its_view(cx: &mut TestAppContext) {
    fn fixture(cx: &mut App, ext: &Extension) {
        root(cx, ext);
        popup_item(cx, ext, "status-left", Bar::Status(Side::Left), 180., 120.);
    }
    let app = large_app(cx, Bars::default(), fixture);
    let mut visual = app.visual(cx);
    click(&mut visual, "yard-item-status-left");
    app.draw(cx);
    bounds(&mut visual, "yard-popup-status-left");
    press_key(&mut visual, "f6");
    app.draw(cx);
    let document =
        visual.update(|window, cx| yard_shell::node_focus_handle(window, cx, "document").unwrap());
    assert_eq!(focused(&mut visual), document);
    absent(&mut visual, &["yard-popup-status-left"]);
    assert_eq!(counts(cx), (1, 1));
}

#[gpui::test]
fn clicking_outside_leaves_the_clicked_body_focused(cx: &mut TestAppContext) {
    let app = large_app(cx, Bars::default(), single_title_popup);
    let mut visual = app.visual(cx);
    click_title_popup(&mut visual);
    app.draw(cx);
    let at = bounds(&mut visual, "document").center();
    assert!(!bounds(&mut visual, "yard-popup-title-left").contains(&at));
    visual.simulate_click(at, Default::default());
    app.draw(cx);
    absent(&mut visual, &["yard-popup-title-left"]);
    let document =
        visual.update(|window, cx| yard_shell::node_focus_handle(window, cx, "document").unwrap());
    assert_eq!(focused(&mut visual), document);
    assert_eq!(counts(cx), (1, 1));
}

#[derive(Clone, Copy, Debug)]
enum Change {
    Reregister,
    Hide,
    ExcludeRegion,
}

fn assert_change_closes_both(cx: &mut TestAppContext, change: Change) {
    fn fixture(cx: &mut App, ext: &Extension) {
        root(cx, ext);
        popup_item(cx, ext, "changing", Bar::Status(Side::Left), 180., 120.);
    }
    const TRIGGER: &str = "yard-item-changing";
    const POPUP: &str = "yard-popup-changing";
    let app = large_app(cx, Bars::default(), fixture);
    let first = AnyWindowHandle::from(app.window());
    let mut one = app.visual(cx);
    dispatch(&mut one, "yard::NewWindow");
    cx.run_until_parked();
    let second = cx
        .windows()
        .into_iter()
        .find(|window| *window != first)
        .unwrap();
    resize(second, cx, 1200., 900.);
    let mut two = VisualTestContext::from_window(second, cx);
    let mut items = Vec::new();
    for (window, visual) in [(first, &mut one), (second, &mut two)] {
        let document = visual
            .update(|window, cx| yard_shell::node_focus_handle(window, cx, "document").unwrap());
        visual.update(|window, cx| document.focus(window, cx));
        press_key(visual, "f6");
        draw(window, cx);
        items.push(focused(visual));
        click(visual, TRIGGER);
        draw(window, cx);
        bounds(visual, POPUP);
    }
    assert_eq!(counts(cx), (2, 0));
    cx.update(|cx| {
        let ext = cx.global::<Probe>().0.clone();
        match change {
            Change::Reregister => {
                popup_item(cx, &ext, "changing", Bar::Status(Side::Left), 190., 120.)
            }
            Change::Hide => ext.set_item_hidden(cx, "changing", true),
            Change::ExcludeRegion => {
                yard_shell::configure_bars(cx, Bars::default().without(yard_app::Region::StatusBar))
            }
        }
    });
    for (window, visual, item) in [(first, &mut one, &items[0]), (second, &mut two, &items[1])] {
        draw(window, cx);
        absent(visual, &[POPUP]);
        if matches!(change, Change::Hide | Change::ExcludeRegion) {
            absent(visual, &[TRIGGER]);
            assert!(
                !visual.update(|window, _| item.is_focused(window)),
                "{change:?}"
            );
        }
    }
    assert_eq!(counts(cx), (2, 2), "{change:?}");
    cx.update(|cx| match change {
        Change::Hide => cx
            .global::<Probe>()
            .0
            .clone()
            .set_item_hidden(cx, "changing", false),
        Change::ExcludeRegion => yard_shell::configure_bars(cx, Bars::default()),
        Change::Reregister => {}
    });
    for (window, visual) in [(first, &mut one), (second, &mut two)] {
        draw(window, cx);
        click(visual, TRIGGER);
        draw(window, cx);
        bounds(visual, POPUP);
    }
    assert_eq!(
        counts(cx),
        (4, 2),
        "the first click opens a fresh popup in each window"
    );
}

#[gpui::test]
fn updating_an_item_keeps_its_popup_open_in_both_windows(cx: &mut TestAppContext) {
    fn fixture(cx: &mut App, ext: &Extension) {
        root(cx, ext);
        popup_item(cx, ext, "changing", Bar::Status(Side::Left), 180., 120.);
    }
    const TRIGGER: &str = "yard-item-changing";
    const POPUP: &str = "yard-popup-changing";
    let app = large_app(cx, Bars::default(), fixture);
    let first = AnyWindowHandle::from(app.window());
    let mut one = app.visual(cx);
    dispatch(&mut one, "yard::NewWindow");
    cx.run_until_parked();
    let second = cx
        .windows()
        .into_iter()
        .find(|window| *window != first)
        .unwrap();
    resize(second, cx, 1200., 900.);
    let mut two = VisualTestContext::from_window(second, cx);
    for (window, visual) in [(first, &mut one), (second, &mut two)] {
        click(visual, TRIGGER);
        draw(window, cx);
        bounds(visual, POPUP);
    }
    assert_eq!(counts(cx), (2, 0));
    cx.update(|cx| {
        cx.global::<Probe>()
            .0
            .clone()
            .update_item(cx, "changing", |item| item.text("Changed"));
    });
    for (window, visual) in [(first, &mut one), (second, &mut two)] {
        draw(window, cx);
        bounds(visual, POPUP);
    }
    assert_eq!(counts(cx), (2, 0));
    for (window, visual) in [(first, &mut one), (second, &mut two)] {
        click(visual, TRIGGER);
        draw(window, cx);
        absent(visual, &[POPUP]);
    }
    assert_eq!(counts(cx), (2, 2));
    for (window, visual) in [(first, &mut one), (second, &mut two)] {
        click(visual, TRIGGER);
        draw(window, cx);
        bounds(visual, POPUP);
    }
    assert_eq!(
        counts(cx),
        (4, 2),
        "reopening after closing creates a fresh popup in each window"
    );
}

#[gpui::test]
fn registering_an_item_again_closes_its_popup_in_both_windows(cx: &mut TestAppContext) {
    assert_change_closes_both(cx, Change::Reregister);
}

#[gpui::test]
fn hiding_an_item_closes_its_popup_in_both_windows_without_focusing_it(cx: &mut TestAppContext) {
    assert_change_closes_both(cx, Change::Hide);
}

#[gpui::test]
fn excluding_a_region_closes_its_popup_in_both_windows(cx: &mut TestAppContext) {
    assert_change_closes_both(cx, Change::ExcludeRegion);
}

#[derive(Default)]
struct ModalClicks(usize);
impl Global for ModalClicks {}

struct OverlappingModal(FocusHandle);
impl Focusable for OverlappingModal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.0.clone()
    }
}
impl EventEmitter<DismissEvent> for OverlappingModal {}
impl yard_ui::ModalView for OverlappingModal {}
impl Render for OverlappingModal {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("overlap-modal")
            .w(px(360.))
            .h(px(110.))
            .track_focus(&self.0)
            .debug_selector(|| "overlap-modal".into())
            .on_click(|_, _, cx| cx.default_global::<ModalClicks>().0 += 1)
    }
}

#[gpui::test]
fn opening_a_modal_releases_the_popup_and_the_overlap_accepts_modal_clicks(
    cx: &mut TestAppContext,
) {
    fn fixture(cx: &mut App, ext: &Extension) {
        root(cx, ext);
        popup_item(cx, ext, "center", Bar::Title(Side::Center), 900., 210.);
    }
    let app = large_app(cx, Bars::default(), fixture);
    let mut visual = app.visual(cx);
    click(&mut visual, "yard-item-center");
    app.draw(cx);
    let popup = bounds(&mut visual, "yard-popup-center");
    visual.update(|window, cx| {
        cx.global::<Probe>()
            .0
            .clone()
            .toggle_modal(window, cx, |_, cx| OverlappingModal(cx.focus_handle()))
    });
    app.draw(cx);
    let overlap = bounds(&mut visual, "overlap-modal").intersect(&popup);
    assert!(
        overlap.size.width > px(10.) && overlap.size.height > px(10.),
        "{overlap:?}"
    );
    visual.simulate_click(overlap.center(), Default::default());
    app.draw(cx);
    assert_eq!(
        cx.read(|cx| cx.try_global::<ModalClicks>().map(|clicks| clicks.0)),
        Some(1)
    );
    absent(&mut visual, &["yard-popup-center"]);
    assert_eq!(counts(cx), (1, 1));
}

#[gpui::test]
fn tall_popups_fit_inside_window_margins_and_scroll_to_far_content(cx: &mut TestAppContext) {
    fn fixture(cx: &mut App, ext: &Extension) {
        root(cx, ext);
        popup_item(cx, ext, "tall", Bar::Title(Side::Center), 180., 600.);
    }
    let app = large_app(cx, Bars::default(), fixture);
    resize(app.window().into(), cx, 640., 320.);
    let mut visual = app.visual(cx);
    click(&mut visual, "yard-item-tall");
    app.draw(cx);
    let popup = bounds(&mut visual, "yard-popup-tall");
    let margin = visual.update(|window, _| window.rem_size() / 2.);
    let allowed = rect(margin, margin, px(640.) - margin, px(320.) - margin);
    assert_eq!(popup.intersect(&allowed), popup);
    assert!(
        visual
            .debug_bounds("popup-far-content")
            .is_none_or(|far| far.top() >= popup.bottom())
    );
    visual.simulate_event(ScrollEvent {
        position: popup.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-600.))),
        ..Default::default()
    });
    app.draw(cx);
    let far = bounds(&mut visual, "popup-far-content");
    assert_eq!(
        far.intersect(&popup),
        far,
        "{far:?} scrolled into {popup:?}"
    );
}

fn clipping_fixture(cx: &mut App, ext: &Extension) {
    root(cx, ext);
    ext.register_item(
        cx,
        Item::new("before")
            .at(Bar::Status(Side::Left))
            .text("W".repeat(43))
            .order(-1),
    );
    popup_item(cx, ext, "clipped", Bar::Status(Side::Left), 180., 100.);
    ext.register_item(
        cx,
        Item::new("right")
            .at(Bar::Status(Side::Right))
            .text("Right"),
    );
}

fn clip_status_trigger(
    app: &yard_test::TestApp,
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
) {
    let trigger = bounds(visual, "yard-item-clipped");
    let right = bounds(visual, "yard-item-right");
    let original_width = visual.update(|window, _| window.viewport_size().width);
    let right_reserve = original_width - right.left();
    // Keep the clipped trigger's raw bounds in the window so directional
    // hit-testing can still encounter them, beyond the left group's mask.
    let width = trigger.left() + right_reserve / 2.;
    resize(app.window().into(), cx, width.as_f32(), 480.);
    let left = bounds(visual, "yard-status-left");
    let trigger = bounds(visual, "yard-item-clipped");
    assert!(
        trigger.left() >= left.right() && trigger.left() < width,
        "{trigger:?} versus {left:?}"
    );
}

#[gpui::test]
fn directional_focus_skips_a_fully_clipped_item(cx: &mut TestAppContext) {
    let app = large_app(cx, Bars::default(), clipping_fixture);
    let mut visual = app.visual(cx);
    click(&mut visual, "yard-item-clipped");
    app.draw(cx);
    press_key(&mut visual, "escape");
    app.draw(cx);
    let clipped = focused(&mut visual);
    clip_status_trigger(&app, cx, &mut visual);
    let first = bounds(&mut visual, "yard-item-before");
    let visible = first.intersect(&bounds(&mut visual, "yard-status-left"));
    visual.simulate_click(visible.center(), Default::default());
    app.draw(cx);
    assert_ne!(focused(&mut visual), clipped);
    let start = focused(&mut visual);
    let mut visits = Vec::new();
    for key in ["tab", "right"] {
        visual.update(|window, cx| start.focus(window, cx));
        app.draw(cx);
        press_key(&mut visual, key);
        app.draw(cx);
        visits.push((key, focused(&mut visual)));
    }
    visual.update(|window, cx| start.focus(window, cx));
    app.draw(cx);
    visual.dispatch_action(yard_shell::FocusRight);
    app.draw(cx);
    visits.push(("FocusRight", focused(&mut visual)));
    for (path, focus) in visits {
        assert_ne!(focus, clipped, "{path} reached a fully clipped item");
    }
}

#[gpui::test]
fn escape_does_not_restore_focus_to_a_clipped_popup_trigger(cx: &mut TestAppContext) {
    assert_clipped_trigger_dismissal(cx, ClippedDismissal::EscapeFromPopup);
}

#[gpui::test]
fn escape_moves_focus_off_the_clipped_trigger_of_an_open_popup(cx: &mut TestAppContext) {
    assert_clipped_trigger_dismissal(cx, ClippedDismissal::EscapeFromTrigger);
}

#[gpui::test]
fn a_dismiss_event_moves_focus_off_the_clipped_trigger_of_an_open_popup(cx: &mut TestAppContext) {
    assert_clipped_trigger_dismissal(cx, ClippedDismissal::EventFromTrigger);
}

#[derive(Clone, Copy)]
enum ClippedDismissal {
    EscapeFromPopup,
    EscapeFromTrigger,
    EventFromTrigger,
}

fn assert_clipped_trigger_dismissal(cx: &mut TestAppContext, dismissal: ClippedDismissal) {
    let app = large_app(cx, Bars::default(), clipping_fixture);
    let mut visual = app.visual(cx);
    click(&mut visual, "yard-item-clipped");
    app.draw(cx);
    press_key(&mut visual, "escape");
    app.draw(cx);
    let clipped = focused(&mut visual);
    let at = bounds(&mut visual, "yard-item-clipped").center();
    let document =
        visual.update(|window, cx| yard_shell::node_focus_handle(window, cx, "document").unwrap());
    visual.simulate_mouse_down(at, gpui::MouseButton::Left, Default::default());
    // Keep a distinct focus target at the instant the click opens the popup.
    visual.update(|window, cx| document.focus(window, cx));
    visual.simulate_mouse_up(at, gpui::MouseButton::Left, Default::default());
    app.draw(cx);
    if !matches!(dismissal, ClippedDismissal::EscapeFromPopup) {
        visual.update(|window, cx| clipped.focus(window, cx));
        app.draw(cx);
        assert_eq!(focused(&mut visual), clipped);
    }
    clip_status_trigger(&app, cx, &mut visual);
    bounds(&mut visual, "yard-popup-clipped");
    if matches!(dismissal, ClippedDismissal::EventFromTrigger) {
        let view = cx.read(|cx| cx.global::<PopupViews>().last.clone().unwrap());
        visual.update(|_, cx| {
            view.upgrade()
                .expect("popup view still alive")
                .update(cx, |_, cx| cx.emit(DismissEvent));
        });
    } else {
        press_key(&mut visual, "escape");
    }
    app.draw(cx);
    absent(&mut visual, &["yard-popup-clipped"]);
    assert_ne!(focused(&mut visual), clipped);
    assert_eq!(focused(&mut visual), document);
    assert_eq!(counts(cx), (2, 2));
}

#[gpui::test]
fn dismissing_blurs_a_clipped_popup_trigger_if_its_fallback_becomes_hidden(
    cx: &mut TestAppContext,
) {
    fn fixture(cx: &mut App, ext: &Extension) {
        clipping_fixture(cx, ext);
        // A separate bar keeps the trigger clipped when the fallback disappears.
        ext.register_item(
            cx,
            Item::new("fallback")
                .at(Bar::Title(Side::Center))
                .text("Fallback"),
        );
    }

    let app = large_app(cx, Bars::default(), fixture);
    let mut visual = app.visual(cx);
    let fallback = control_focus(&mut visual, "yard-item-fallback");
    let at = bounds(&mut visual, "yard-item-clipped").center();
    visual.simulate_mouse_down(at, gpui::MouseButton::Left, Default::default());
    let trigger = focused(&mut visual);
    assert_ne!(trigger, fallback);
    // Restore the previous focus before mouse-up opens the popup.
    visual.update(|window, cx| fallback.focus(window, cx));
    visual.simulate_mouse_up(at, gpui::MouseButton::Left, Default::default());
    app.draw(cx);
    bounds(&mut visual, "yard-popup-clipped");
    let popup = cx.read(|cx| cx.global::<PopupViews>().last.clone().unwrap());
    visual.update(|window, cx| trigger.focus(window, cx));
    app.draw(cx);
    clip_status_trigger(&app, cx, &mut visual);
    assert_eq!(focused(&mut visual), trigger);
    bounds(&mut visual, "yard-popup-clipped");
    bounds(&mut visual, "yard-item-fallback");

    let blurred = std::rc::Rc::new(std::cell::Cell::new(false));
    let observed_blur = blurred.clone();
    visual.update(|window, cx| {
        popup
            .upgrade()
            .unwrap()
            .update(cx, |_, cx| cx.emit(DismissEvent));
        // GPUI queues the emit. Hide after its close listener chooses the
        // fallback, but before that listener's deferred restore executes.
        window.defer(cx, move |window, cx| {
            cx.global::<Probe>()
                .0
                .clone()
                .set_item_hidden(cx, "fallback", true);
            // Observe the blur before the shell's focus-loss handler can focus
            // the window root on the next draw.
            window.defer(cx, move |window, cx| {
                observed_blur.set(window.focused(cx).is_none());
            });
        });
    });
    app.draw(cx);
    absent(&mut visual, &["yard-item-fallback", "yard-popup-clipped"]);
    assert_eq!(counts(cx), (1, 1));
    assert!(blurred.get(), "the restore must blur the clipped trigger");
    assert!(!visual.update(|window, _| trigger.is_focused(window)));
}

#[gpui::test]
fn updating_an_item_queues_a_frame_in_an_inactive_window(cx: &mut TestAppContext) {
    assert_inactive_window_redraw(cx, false);
}

#[gpui::test]
fn opening_a_popup_queues_a_frame_in_an_inactive_window(cx: &mut TestAppContext) {
    assert_inactive_window_redraw(cx, true);
}

fn assert_inactive_window_redraw(cx: &mut TestAppContext, open_popup: bool) {
    use gpui::{KeyUpEvent, Keystroke};

    let app = large_app(cx, Bars::default(), single_title_popup);
    let first = AnyWindowHandle::from(app.window());
    let mut visual = app.visual(cx);
    let original = bounds(&mut visual, "yard-item-title-left").size.width;
    let document =
        visual.update(|window, cx| yard_shell::node_focus_handle(window, cx, "document").unwrap());
    visual.update(|window, cx| document.focus(window, cx));
    press_key(&mut visual, "shift-f6");
    app.draw(cx);
    let item = focused(&mut visual);
    assert_ne!(item, document);
    dispatch(&mut visual, "yard::NewWindow");
    cx.run_until_parked();
    let second = cx
        .windows()
        .into_iter()
        .find(|window| *window != first)
        .unwrap();
    let mut foreground = VisualTestContext::from_window(second, cx);
    foreground.update(|window, _| window.activate_window());
    cx.run_until_parked();
    draw(second, cx);
    visual.update(|window, cx| {
        window.simulate_next_frame(cx);
    });
    app.draw(cx);
    assert!(!visual.update(|window, _| window.is_window_active()));

    let input_frame = |visual: &mut VisualTestContext| {
        visual.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse("f12").unwrap(),
        });
    };
    if !open_popup {
        cx.update(|cx| {
            cx.global::<Probe>()
                .0
                .clone()
                .update_item(cx, "title-left", |item| {
                    item.text("New text for the inactive window")
                })
        });
        cx.run_until_parked();
        let callbacks = visual.update(|window, cx| window.simulate_next_frame(cx));
        assert!(callbacks > 0, "update must wake the inactive window");
        cx.run_until_parked();
        input_frame(&mut visual);
        assert!(bounds(&mut visual, "yard-item-title-left").size.width > original);
        return;
    }

    assert_eq!(focused(&mut visual), item);
    press_key(&mut visual, "enter");
    cx.run_until_parked();
    let callbacks = visual.update(|window, cx| window.simulate_next_frame(cx));
    assert!(callbacks > 0, "popup opening must wake the inactive window");
    cx.run_until_parked();
    input_frame(&mut visual);
    bounds(&mut visual, "yard-popup-title-left");
    absent(&mut foreground, &["yard-popup-title-left"]);
}

struct PopupInputs {
    field: FocusHandle,
    list: FocusHandle,
}

impl Focusable for PopupInputs {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.field.clone()
    }
}

impl EventEmitter<DismissEvent> for PopupInputs {}

impl Render for PopupInputs {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let control = |name: &'static str, focus: &FocusHandle| {
            div()
                .id(name)
                .w(px(180.))
                .h(px(32.))
                .track_focus(focus)
                .debug_selector(move || name.into())
        };
        // Neither control contains the other in GPUI's focus dispatch tree.
        yard_ui::v_flex()
            .id("popup-inputs")
            .tab_index(20)
            .tab_stop(false)
            .tab_group()
            .child(control("popup-field", &self.field))
            .child(control("popup-list", &self.list))
    }
}

struct InputHandles(FocusHandle, FocusHandle);
impl Global for InputHandles {}

fn input_popup(cx: &mut App, ext: &Extension, focus_list: bool) {
    root(cx, ext);
    ext.register_item(
        cx,
        Item::new("inputs")
            .at(Bar::Title(Side::Center))
            .text("Inputs")
            .on_click(Click::popup(move |window, cx| {
                let field = cx.focus_handle().tab_index(0).tab_stop(true);
                let list = cx.focus_handle().tab_index(1).tab_stop(true);
                cx.set_global(InputHandles(field.clone(), list.clone()));
                if focus_list {
                    list.focus(window, cx);
                }
                cx.new(|_| PopupInputs { field, list }).into()
            })),
    );
}

fn assert_sibling_focus_keeps_popup(cx: &mut TestAppContext, by_mouse: bool) {
    let app = large_app(cx, Bars::default(), |cx, ext| input_popup(cx, ext, false));
    let mut visual = app.visual(cx);
    click(&mut visual, "yard-item-inputs");
    app.draw(cx);
    let (field, list) = cx.read(|cx| {
        let InputHandles(field, list) = cx.global::<InputHandles>();
        (field.clone(), list.clone())
    });
    assert_eq!(focused(&mut visual), field);
    assert!(!visual.update(|window, _| field.contains(&list, window)));
    if by_mouse {
        click(&mut visual, "popup-list");
    } else {
        press_key(&mut visual, "tab");
    }
    app.draw(cx);
    bounds(&mut visual, "yard-popup-inputs");
    assert_eq!(focused(&mut visual), list);
}

#[gpui::test]
fn clicking_a_sibling_of_the_popups_focusable_handle_keeps_it_open(cx: &mut TestAppContext) {
    assert_sibling_focus_keeps_popup(cx, true);
}

#[gpui::test]
fn tabbing_to_a_sibling_of_the_popups_focusable_handle_keeps_it_open(cx: &mut TestAppContext) {
    assert_sibling_focus_keeps_popup(cx, false);
}

#[gpui::test]
fn a_popup_factory_can_focus_its_list_before_the_first_draw(cx: &mut TestAppContext) {
    let app = large_app(cx, Bars::default(), |cx, ext| input_popup(cx, ext, true));
    let mut visual = app.visual(cx);
    click(&mut visual, "yard-item-inputs");
    app.draw(cx);
    bounds(&mut visual, "yard-popup-inputs");
    let list = cx.read(|cx| cx.global::<InputHandles>().1.clone());
    assert_eq!(focused(&mut visual), list);
}

struct UpdateCommand {
    focus: FocusHandle,
    defer_body_focus: bool,
}
impl Focusable for UpdateCommand {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl EventEmitter<DismissEvent> for UpdateCommand {}
impl Render for UpdateCommand {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let defer_body_focus = self.defer_body_focus;
        div()
            .id("update-command")
            .w(px(140.))
            .h(px(32.))
            .track_focus(&self.focus)
            .debug_selector(|| "update-command".into())
            .on_click(move |_, window, cx| {
                let ext = cx.global::<Probe>().0.clone();
                ext.update_item(cx, "updatable", |item| item.text("Updated"));
                let focus_body = |window: &mut Window, cx: &mut App| {
                    yard_shell::node_focus_handle(window, cx, "document")
                        .unwrap()
                        .focus(window, cx);
                };
                if defer_body_focus {
                    window.defer(cx, focus_body);
                } else {
                    focus_body(window, cx);
                }
            })
    }
}

#[gpui::test]
fn updating_from_a_popup_command_keeps_the_focus_the_command_moves_to_the_body(
    cx: &mut TestAppContext,
) {
    assert_popup_command_keeps_body_focus(cx, false);
}

#[gpui::test]
fn a_queued_popup_focus_restore_preserves_a_later_deferred_body_focus(cx: &mut TestAppContext) {
    assert_popup_command_keeps_body_focus(cx, true);
}

fn update_command_fixture(cx: &mut App, ext: &Extension, defer_body_focus: bool) {
    root(cx, ext);
    ext.register_item(
        cx,
        Item::new("updatable")
            .at(Bar::Title(Side::Center))
            .text("Update")
            .on_click(Click::popup(move |_, cx| {
                let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                cx.new(|_| UpdateCommand {
                    focus,
                    defer_body_focus,
                })
                .into()
            })),
    );
}

fn assert_popup_command_keeps_body_focus(cx: &mut TestAppContext, defer_body_focus: bool) {
    let fixture: yard_app::Init = if defer_body_focus {
        |cx, ext| update_command_fixture(cx, ext, true)
    } else {
        |cx, ext| update_command_fixture(cx, ext, false)
    };
    let app = large_app(cx, Bars::default(), fixture);
    let mut visual = app.visual(cx);
    click(&mut visual, "yard-item-updatable");
    app.draw(cx);
    click(&mut visual, "update-command");
    app.draw(cx);
    absent(&mut visual, &["yard-popup-updatable"]);
    let body =
        visual.update(|window, cx| yard_shell::node_focus_handle(window, cx, "document").unwrap());
    assert_eq!(focused(&mut visual), body);
}

fn activity_clipping_fixture(cx: &mut App, ext: &Extension) {
    root(cx, ext);
    for (order, id) in ["one", "two", "three", "four", "five"]
        .into_iter()
        .enumerate()
    {
        register(cx, ext, id, yard_app::SideBar::Left, id, order as i32);
    }
    popup_item(cx, ext, "activity-clip", Bar::Activity(End::Top), 130., 65.);
}

#[gpui::test]
fn a_previously_focused_activity_icon_ignores_keys_after_being_fully_clipped(
    cx: &mut TestAppContext,
) {
    use yard_app::SideBar;

    let app = large_app(cx, Bars::default(), activity_clipping_fixture);
    let mut visual = app.visual(cx);
    let selector = "yard-view-icon-five";
    control_focus(&mut visual, selector);
    app.draw(cx);
    assert_state(&mut visual, SideBar::Left, true, "five");
    let icon_top = bounds(&mut visual, selector).top();
    resize(app.window().into(), cx, 800., (icon_top - px(4.)).as_f32());
    app.draw(cx);
    let activity = bounds(&mut visual, ACTIVITY);
    assert!(
        visual
            .debug_bounds(selector)
            .is_none_or(|icon| icon.top() >= activity.bottom())
    );
    let mut open_after_key = Vec::new();
    for key in ["space", "enter"] {
        press_key(&mut visual, key);
        app.draw(cx);
        let side = state(&mut visual, SideBar::Left);
        assert_eq!(side.view.as_deref(), Some("five"));
        open_after_key.push((key, side.open));
    }
    assert_eq!(open_after_key, [("space", true), ("enter", true)]);
}

#[gpui::test]
fn a_previously_focused_side_bar_toggle_ignores_keys_after_being_fully_clipped(
    cx: &mut TestAppContext,
) {
    use yard_app::{Meet, SideBar};

    fn fixture(cx: &mut App, ext: &Extension) {
        root(cx, ext);
        register(cx, ext, "first", SideBar::Left, "First", 0);
        ext.register_item(
            cx,
            Item::new("leading")
                .at(Bar::Title(Side::Left))
                .text("Short"),
        );
    }

    let app = large_app(cx, Bars::default().title_bar(Meet::Joined), fixture);
    let mut visual = app.visual(cx);
    control_focus(&mut visual, TOGGLE_LEFT);
    app.draw(cx);
    assert_state(&mut visual, SideBar::Left, true, "first");
    visual.update(|_, cx| {
        let ext = cx.global::<Probe>().0.clone();
        ext.update_item(cx, "leading", |item| item.text("W".repeat(24)));
        // Several bounded items are needed to overflow a joined segment once
        // each item's label is capped.
        ext.register_item(
            cx,
            Item::new("leading-extra")
                .at(Bar::Title(Side::Left))
                .text("W".repeat(24))
                .order(1),
        );
    });
    app.draw(cx);
    let group = bounds(&mut visual, "yard-title-left");
    assert!(
        visual
            .debug_bounds(TOGGLE_LEFT)
            .is_none_or(|toggle| toggle.left() >= group.right())
    );
    let mut open_after_key = Vec::new();
    for key in ["space", "enter"] {
        press_key(&mut visual, key);
        app.draw(cx);
        let side = state(&mut visual, SideBar::Left);
        assert_eq!(side.view.as_deref(), Some("first"));
        open_after_key.push((key, side.open));
    }
    assert_eq!(open_after_key, [("space", true), ("enter", true)]);
}

#[gpui::test]
fn escape_skips_a_clipped_view_icon_as_well_as_the_clipped_popup_trigger(cx: &mut TestAppContext) {
    let app = large_app(cx, Bars::default(), activity_clipping_fixture);
    let mut visual = app.visual(cx);
    let icon = control_focus(&mut visual, "yard-view-icon-five");
    app.draw(cx);
    let trigger = bounds(&mut visual, "yard-item-activity-clip").center();
    visual.simulate_mouse_down(trigger, gpui::MouseButton::Left, Default::default());
    let item = focused(&mut visual);
    assert_ne!(icon, item);
    // The icon is the previous focus at the moment the popup opens.
    visual.update(|window, cx| icon.focus(window, cx));
    visual.simulate_mouse_up(trigger, gpui::MouseButton::Left, Default::default());
    app.draw(cx);
    bounds(&mut visual, "yard-popup-activity-clip");
    let icon_top = bounds(&mut visual, "yard-view-icon-five").top();
    resize(app.window().into(), cx, 800., (icon_top - px(4.)).as_f32());
    app.draw(cx);
    let activity = bounds(&mut visual, ACTIVITY);
    for selector in ["yard-view-icon-five", "yard-item-activity-clip"] {
        assert!(
            visual
                .debug_bounds(selector)
                .is_none_or(|control| control.top() >= activity.bottom()),
            "{selector} must be fully clipped"
        );
    }
    bounds(&mut visual, "yard-popup-activity-clip");
    press_key(&mut visual, "escape");
    app.draw(cx);
    absent(&mut visual, &["yard-popup-activity-clip"]);
    assert!(
        !visual.update(|window, _| icon.is_focused(window)),
        "Escape restored the clipped view icon"
    );
    assert!(
        !visual.update(|window, _| item.is_focused(window)),
        "Escape restored the clipped trigger"
    );
    assert_eq!(counts(cx), (1, 1));
}

#[derive(Default)]
struct FirstPopupPaint(Option<(gpui::Size<gpui::Pixels>, gpui::Bounds<gpui::Pixels>)>);
impl Global for FirstPopupPaint {}

struct MeasuredPopup(FocusHandle);

impl Focusable for MeasuredPopup {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.0.clone()
    }
}

impl EventEmitter<DismissEvent> for MeasuredPopup {}

impl Render for MeasuredPopup {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("measured-popup")
            .track_focus(&self.0)
            .w(px(160.))
            .h(px(80.))
            .child(
                gpui::canvas(
                    |_, _, _| {},
                    |bounds, (), window, cx| {
                        cx.global_mut::<FirstPopupPaint>()
                            .0
                            .get_or_insert((window.viewport_size(), bounds));
                    },
                )
                .size_full(),
            )
    }
}

fn measured_popup(cx: &mut App, ext: &Extension, side: Side) {
    cx.set_global(FirstPopupPaint::default());
    ext.register_item(
        cx,
        Item::new("moved")
            .at(Bar::Status(side))
            .text("Trigger")
            .on_click(Click::popup(|_, cx| {
                let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                cx.new(|_| MeasuredPopup(focus)).into()
            })),
    );
}

fn assert_popup_follows_first_frame(cx: &mut TestAppContext, change_width: bool) {
    fn fixture(cx: &mut App, ext: &Extension) {
        root(cx, ext);
        ext.register_item(
            cx,
            Item::new("before")
                .at(Bar::Status(Side::Right))
                .text("A")
                .order(-1),
        );
        measured_popup(cx, ext, Side::Right);
        ext.register_item(
            cx,
            Item::new("after")
                .at(Bar::Status(Side::Right))
                .text("After")
                .order(1),
        );
    }
    // A leading item's width can move a following item in a left-aligned group.
    fn width_fixture(cx: &mut App, ext: &Extension) {
        root(cx, ext);
        ext.register_item(
            cx,
            Item::new("before")
                .at(Bar::Status(Side::Left))
                .text("Before")
                .order(-1),
        );
        measured_popup(cx, ext, Side::Left);
    }
    let app = large_app(
        cx,
        Bars::default(),
        if change_width { width_fixture } else { fixture },
    );
    let mut visual = app.visual(cx);
    let trigger = "yard-item-moved";
    let panel = "yard-popup-moved";
    click(&mut visual, trigger);
    app.draw(cx);
    let old_item = bounds(&mut visual, trigger);
    let old_popup = bounds(&mut visual, panel);
    cx.update(|cx| cx.set_global(FirstPopupPaint::default()));

    if change_width {
        visual.update(|_, cx| {
            cx.global::<Probe>()
                .0
                .clone()
                .update_item(cx, "before", |item| {
                    item.text("A much wider preceding contribution")
                })
        });
    } else {
        cx.simulate_window_resize(app.window().into(), size(px(900.), px(700.)));
    }
    // The test backend can paint automatically when a window update ends.
    // Record the popup in its paint callback so the first sample survives
    // even if the backend has already drawn a corrective frame.
    app.draw(cx);
    let new_item = bounds(&mut visual, trigger);
    let (first_viewport, new_popup) = cx.read(|cx| {
        cx.global::<FirstPopupPaint>()
            .0
            .expect("the popup was painted")
    });
    if !change_width {
        assert_eq!(first_viewport, size(px(900.), px(700.)));
    }
    assert_ne!(new_item.origin, old_item.origin);
    assert_ne!(
        new_popup.origin, old_popup.origin,
        "first popup paint stayed at the old anchor"
    );
    if change_width {
        near(new_popup.left(), new_item.left(), "first-frame left edge");
    } else {
        near(
            new_popup.right(),
            new_item.right(),
            "first-frame right edge",
        );
    }
    near(
        new_popup.bottom(),
        new_item.top(),
        "first-frame bottom edge",
    );
}

#[gpui::test]
fn a_popup_follows_its_item_in_the_first_frame_after_a_resize(cx: &mut TestAppContext) {
    assert_popup_follows_first_frame(cx, false);
}

#[gpui::test]
fn a_popup_follows_its_item_in_the_first_frame_after_a_neighbor_changes_width(
    cx: &mut TestAppContext,
) {
    assert_popup_follows_first_frame(cx, true);
}

#[gpui::test]
fn closing_a_window_drops_its_open_popup_view(cx: &mut TestAppContext) {
    let app = large_app(cx, Bars::default(), single_title_popup);
    let first = AnyWindowHandle::from(app.window());
    let mut one = app.visual(cx);
    dispatch(&mut one, "yard::NewWindow");
    cx.run_until_parked();
    let second = cx
        .windows()
        .into_iter()
        .find(|window| *window != first)
        .unwrap();
    resize(second, cx, 1200., 900.);
    let mut two = VisualTestContext::from_window(second, cx);
    for (window, visual) in [(first, &mut one), (second, &mut two)] {
        click_title_popup(visual);
        draw(window, cx);
        bounds(visual, "yard-popup-title-left");
    }
    assert_eq!(counts(cx), (2, 0));
    dispatch(&mut one, "yard::CloseWindow");
    cx.run_until_parked();
    assert_eq!(cx.windows(), [second]);
    assert_eq!(counts(cx), (2, 1));
    draw(second, cx);
    bounds(&mut two, "yard-popup-title-left");
    assert_eq!(counts(cx), (2, 1));
}

#[gpui::test]
fn a_deferred_item_update_does_not_steal_focus_from_a_modal(cx: &mut TestAppContext) {
    let app = large_app(cx, Bars::default(), single_title_popup);
    let mut visual = app.visual(cx);
    click_title_popup(&mut visual);
    app.draw(cx);
    bounds(&mut visual, "yard-popup-title-left");
    let modal = visual.update(|window, cx| {
        let ext = cx.global::<Probe>().0.clone();
        ext.update_item(cx, "title-left", |item| item.text("Changed"));
        let focus = cx.focus_handle();
        let modal_focus = focus.clone();
        ext.toggle_modal(window, cx, move |_, _| OverlappingModal(modal_focus));
        focus
    });
    app.draw(cx);
    absent(&mut visual, &["yard-popup-title-left"]);
    bounds(&mut visual, "overlap-modal");
    assert_eq!(focused(&mut visual), modal);
    assert_eq!(counts(cx), (1, 1));
}

gpui::actions!(probe, [SwitchedAction, EqualAction]);

struct InputPopup {
    input: gpui::Entity<yard_ui::TextInput>,
    focus: FocusHandle,
    selector: &'static str,
}

impl Focusable for InputPopup {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EventEmitter<DismissEvent> for InputPopup {}

impl Render for InputPopup {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let selector = self.selector;
        div()
            .id(selector)
            .debug_selector(move || selector.into())
            .w(px(220.))
            .h(px(48.))
            .track_focus(&self.focus)
            .child(self.input.clone())
    }
}

#[derive(Default)]
struct InputPopups {
    created: usize,
    dropped: usize,
    by_window: std::collections::BTreeMap<
        gpui::WindowId,
        (
            gpui::EntityId,
            gpui::Entity<yard_ui::TextInput>,
            FocusHandle,
        ),
    >,
}
impl Global for InputPopups {}

fn input_popup_stats(cx: &TestAppContext) -> (usize, usize) {
    cx.read(|cx| {
        cx.try_global::<InputPopups>()
            .map_or((0, 0), |stats| (stats.created, stats.dropped))
    })
}

fn input_popup_for(
    cx: &TestAppContext,
    window: AnyWindowHandle,
) -> (
    gpui::EntityId,
    gpui::Entity<yard_ui::TextInput>,
    FocusHandle,
) {
    cx.read(|cx| {
        cx.global::<InputPopups>()
            .by_window
            .get(&window.window_id())
            .cloned()
            .expect("input popup recorded for window")
    })
}

fn input_popup_click() -> Click {
    Click::popup(|window, cx| {
        let input = cx.new(|cx| yard_ui::TextInput::new(window, cx));
        let focus = input.focus_handle(cx);
        let window_id = window.window_handle().window_id();
        let entity = cx.new(|cx| {
            cx.on_release(|_, cx| cx.default_global::<InputPopups>().dropped += 1)
                .detach();
            InputPopup {
                input: input.clone(),
                focus: focus.clone(),
                selector: "input-popup-surface",
            }
        });
        focus.focus(window, cx);
        let stats = cx.default_global::<InputPopups>();
        stats.created += 1;
        stats
            .by_window
            .insert(window_id, (entity.entity_id(), input, focus));
        entity.into()
    })
}

fn assert_attached_above(
    visual: &mut VisualTestContext,
    trigger: &'static str,
    popup: &'static str,
    label: &str,
) -> (gpui::Bounds<gpui::Pixels>, gpui::Bounds<gpui::Pixels>) {
    let item = bounds(visual, trigger);
    let panel = bounds(visual, popup);
    near(panel.left(), item.left(), &format!("{label} left"));
    near(panel.bottom(), item.top(), &format!("{label} bottom"));
    (item, panel)
}

#[test]
fn popup_with_focused_input_survives_updates_and_follows_item_in_both_windows() {
    let text = std::sync::Arc::new(TextRecorder::default());
    let mut context =
        TestAppContext::build_with_text_system(gpui::TestDispatcher::new(0), None, text.clone());
    let cx = &mut context;

    fn fixture(cx: &mut App, ext: &Extension) {
        root(cx, ext);
        ext.register_item(
            cx,
            Item::new("neighbor")
                .at(Bar::Status(Side::Left))
                .text("N")
                .order(-1),
        );
        ext.register_item(
            cx,
            Item::new("tracked")
                .at(Bar::Status(Side::Left))
                .icon(IconName::Check.into())
                .text("Sync")
                .tooltip("Initial tip")
                .order(0)
                .on_click(input_popup_click()),
        );
        ext.register_item(
            cx,
            Item::new("after")
                .at(Bar::Status(Side::Left))
                .text("After")
                .order(1),
        );
    }

    let app = large_app(cx, Bars::default(), fixture);
    let first = AnyWindowHandle::from(app.window());
    let mut one = app.visual(cx);
    click(&mut one, "yard-item-tracked");
    draw(first, cx);
    let (entity_id, input, input_focus) = input_popup_for(cx, first);
    assert_eq!(focused(&mut one), input_focus);
    one.simulate_input("hello");
    draw(first, cx);
    assert_eq!(cx.read(|cx| input.read(cx).text().to_owned()), "hello");
    let (initial_item, _) =
        assert_attached_above(&mut one, "yard-item-tracked", "yard-popup-tracked", "open");

    for label in ["Syncing 1", "Syncing longer text 2", "S3"] {
        cx.update(|cx| {
            cx.global::<Probe>()
                .0
                .clone()
                .update_item(cx, "tracked", |item| item.text(label));
        });
        draw(first, cx);
        assert_eq!(input_popup_stats(cx), (1, 0), "{label}");
        let (now_id, _, _) = input_popup_for(cx, first);
        assert_eq!(now_id, entity_id, "{label}");
        assert_eq!(
            cx.read(|cx| input.read(cx).text().to_owned()),
            "hello",
            "{label}"
        );
        assert_eq!(focused(&mut one), input_focus, "{label}");
        assert_attached_above(&mut one, "yard-item-tracked", "yard-popup-tracked", label);
    }

    // A wider neighbor shifts the trigger right while the popup stays open.
    let before_neighbor = bounds(&mut one, "yard-item-tracked");
    cx.update(|cx| {
        cx.global::<Probe>()
            .0
            .clone()
            .update_item(cx, "neighbor", |item| item.text("Much wider neighbor"));
    });
    draw(first, cx);
    let (after_neighbor, _) = assert_attached_above(
        &mut one,
        "yard-item-tracked",
        "yard-popup-tracked",
        "neighbor widened",
    );
    assert!(
        after_neighbor.left() > before_neighbor.left()
            && after_neighbor.left() != initial_item.left()
    );
    assert_eq!(input_popup_stats(cx), (1, 0));
    assert_eq!(cx.read(|cx| input.read(cx).text().to_owned()), "hello");
    assert_eq!(focused(&mut one), input_focus);

    // Icon, tooltip, and order updates keep the view and follow the new slot.
    cx.update(|cx| {
        cx.global::<Probe>()
            .0
            .clone()
            .update_item(cx, "tracked", |item| item.icon(IconName::Plus.into()));
    });
    draw(first, cx);
    cx.update(|cx| {
        cx.global::<Probe>()
            .0
            .clone()
            .update_item(cx, "tracked", |item| item.tooltip("Updated tip"));
    });
    draw(first, cx);
    cx.update(|cx| {
        cx.global::<Probe>()
            .0
            .clone()
            .update_item(cx, "tracked", |item| item.order(5));
    });
    draw(first, cx);
    let after_bounds = bounds(&mut one, "yard-item-after");
    let (reordered, _) = assert_attached_above(
        &mut one,
        "yard-item-tracked",
        "yard-popup-tracked",
        "reordered",
    );
    assert!(reordered.left() >= after_bounds.right());
    assert_eq!(input_popup_stats(cx), (1, 0));
    assert_eq!(cx.read(|cx| input.read(cx).text().to_owned()), "hello");
    assert_eq!(focused(&mut one), input_focus);

    // Two windows with the first inactive: both show new text and keep their popups.
    dispatch(&mut one, "yard::NewWindow");
    cx.run_until_parked();
    let second = cx
        .windows()
        .into_iter()
        .find(|window| *window != first)
        .unwrap();
    resize(second, cx, 1200., 900.);
    let mut two = VisualTestContext::from_window(second, cx);
    click(&mut two, "yard-item-tracked");
    draw(second, cx);
    let (second_id, second_input, second_focus) = input_popup_for(cx, second);
    assert_ne!(second_id, entity_id);
    assert_eq!(focused(&mut two), second_focus);
    two.simulate_input("win2");
    draw(second, cx);
    two.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert!(!one.update(|window, _| window.is_window_active()));
    assert!(two.update(|window, _| window.is_window_active()));
    let widths = [
        bounds(&mut one, "yard-item-tracked").size.width,
        bounds(&mut two, "yard-item-tracked").size.width,
    ];
    text.lines.lock().unwrap().clear();

    cx.update(|cx| {
        cx.global::<Probe>()
            .0
            .clone()
            .update_item(cx, "tracked", |item| item.text("Synced everywhere"));
    });
    cx.run_until_parked();
    let inactive_callbacks = one.update(|window, cx| window.simulate_next_frame(cx));
    assert!(inactive_callbacks > 0, "update must wake inactive window");
    draw(first, cx);
    draw(second, cx);
    assert!(
        text.lines
            .lock()
            .unwrap()
            .iter()
            .any(|line| line == "Synced everywhere"),
        "updated label must be drawn"
    );
    for (window, visual, old_width, expected_id, expected_input, expected_text, expected_focus) in [
        (
            first,
            &mut one,
            widths[0],
            entity_id,
            &input,
            "hello",
            &input_focus,
        ),
        (
            second,
            &mut two,
            widths[1],
            second_id,
            &second_input,
            "win2",
            &second_focus,
        ),
    ] {
        let (now_id, _, _) = input_popup_for(cx, window);
        assert_eq!(now_id, expected_id);
        assert_eq!(
            cx.read(|cx| expected_input.read(cx).text().to_owned()),
            expected_text
        );
        assert_eq!(focused(visual), *expected_focus);
        let (item, _) = assert_attached_above(
            visual,
            "yard-item-tracked",
            "yard-popup-tracked",
            "both windows after update",
        );
        assert!(item.size.width > old_width);
    }
    assert_eq!(input_popup_stats(cx), (2, 0));
}

#[derive(Default)]
struct FactoryCounts {
    a: usize,
    b: usize,
    a_id: Option<gpui::EntityId>,
}
impl Global for FactoryCounts {}

struct TaggedPopup {
    focus: FocusHandle,
    selector: &'static str,
}

impl Focusable for TaggedPopup {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EventEmitter<DismissEvent> for TaggedPopup {}

impl Render for TaggedPopup {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let selector = self.selector;
        div()
            .id(selector)
            .debug_selector(move || selector.into())
            .w(px(160.))
            .h(px(80.))
            .track_focus(&self.focus)
    }
}

#[gpui::test]
fn updating_popup_factory_keeps_open_view_and_uses_new_factory_on_next_open(
    cx: &mut TestAppContext,
) {
    fn fixture(cx: &mut App, ext: &Extension) {
        root(cx, ext);
        ext.register_item(
            cx,
            Item::new("factory")
                .at(Bar::Status(Side::Left))
                .text("Factory")
                .on_click(Click::popup(|_, cx| {
                    let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                    let entity = cx.new(|_| TaggedPopup {
                        focus,
                        selector: "popup-factory-a",
                    });
                    let counts = cx.default_global::<FactoryCounts>();
                    counts.a += 1;
                    counts.a_id = Some(entity.entity_id());
                    entity.into()
                })),
        );
    }
    let app = large_app(cx, Bars::default(), fixture);
    let mut visual = app.visual(cx);
    click(&mut visual, "yard-item-factory");
    app.draw(cx);
    bounds(&mut visual, "popup-factory-a");
    absent(&mut visual, &["popup-factory-b"]);
    let first_id = cx.read(|cx| cx.global::<FactoryCounts>().a_id.unwrap());
    assert_eq!(
        cx.read(|cx| {
            let counts = cx.global::<FactoryCounts>();
            (counts.a, counts.b)
        }),
        (1, 0)
    );

    cx.update(|cx| {
        cx.global::<Probe>()
            .0
            .clone()
            .update_item(cx, "factory", |item| {
                item.on_click(Click::popup(|_, cx| {
                    let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                    cx.default_global::<FactoryCounts>().b += 1;
                    cx.new(|_| TaggedPopup {
                        focus,
                        selector: "popup-factory-b",
                    })
                    .into()
                }))
            });
    });
    app.draw(cx);
    bounds(&mut visual, "popup-factory-a");
    absent(&mut visual, &["popup-factory-b"]);
    assert_eq!(
        cx.read(|cx| {
            let counts = cx.global::<FactoryCounts>();
            (counts.a, counts.b, counts.a_id)
        }),
        (1, 0, Some(first_id))
    );

    press_key(&mut visual, "escape");
    app.draw(cx);
    absent(&mut visual, &["yard-popup-factory"]);
    click(&mut visual, "yard-item-factory");
    app.draw(cx);
    bounds(&mut visual, "popup-factory-b");
    absent(&mut visual, &["popup-factory-a"]);
    assert_eq!(
        cx.read(|cx| {
            let counts = cx.global::<FactoryCounts>();
            (counts.a, counts.b)
        }),
        (1, 1)
    );
}

#[gpui::test]
fn changing_item_away_from_popup_or_to_another_bar_closes_it(cx: &mut TestAppContext) {
    #[derive(Clone, Copy, Debug)]
    enum Kind {
        Action,
        Nothing,
        OtherBar,
    }
    for kind in [Kind::Action, Kind::Nothing, Kind::OtherBar] {
        let mut app_cx = cx.new_app();
        let app = large_app(&mut app_cx, Bars::default(), |cx, ext| {
            root(cx, ext);
            popup_item(cx, ext, "leaving", Bar::Status(Side::Left), 180., 120.);
        });
        let mut visual = app.visual(&app_cx);
        click(&mut visual, "yard-item-leaving");
        app.draw(&mut app_cx);
        bounds(&mut visual, "yard-popup-leaving");
        assert_eq!(counts(&app_cx), (1, 0), "{kind:?}");

        app_cx.update(|cx| {
            cx.global::<Probe>()
                .0
                .clone()
                .update_item(cx, "leaving", |item| match kind {
                    Kind::Action => item.on_click(Click::action(SwitchedAction)),
                    Kind::Nothing => Item::new("leaving")
                        .at(Bar::Status(Side::Left))
                        .icon(IconName::Check.into())
                        .tooltip("leaving"),
                    Kind::OtherBar => item.at(Bar::Title(Side::Right)),
                });
        });
        app.draw(&mut app_cx);
        absent(&mut visual, &["yard-popup-leaving"]);
        assert_eq!(counts(&app_cx), (1, 1), "{kind:?}");
    }
}

#[derive(Default)]
struct RenderCounts {
    body: usize,
    popup: usize,
}
impl Global for RenderCounts {}

struct CountingBody(FocusHandle);
impl Render for CountingBody {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        cx.default_global::<RenderCounts>().body += 1;
        div()
            .id("counting-body")
            .debug_selector(|| "document".into())
            .track_focus(&self.0)
            .size_full()
    }
}

struct CountingPopup(FocusHandle);
impl Focusable for CountingPopup {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_ref()
    }
}
impl CountingPopup {
    fn focus_ref(&self) -> FocusHandle {
        self.0.clone()
    }
}
impl EventEmitter<DismissEvent> for CountingPopup {}
impl Render for CountingPopup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        cx.default_global::<RenderCounts>().popup += 1;
        div()
            .id("counting-popup")
            .debug_selector(|| "counting-popup".into())
            .w(px(160.))
            .h(px(80.))
            .track_focus(&self.0)
    }
}

struct StoredClick(Click);
impl Global for StoredClick {}

#[test]
fn equal_item_update_does_not_redraw_and_changed_update_draws_inactive_window() {
    let text = std::sync::Arc::new(TextRecorder::default());
    let mut context =
        TestAppContext::build_with_text_system(gpui::TestDispatcher::new(0), None, text.clone());
    let cx = &mut context;

    fn fixture(cx: &mut App, ext: &Extension) {
        cx.set_global(Probe(ext.clone()));
        ext.register(cx, "probe.counting", &[], |node, _, window, cx| {
            let focus = yard_shell::focus_handle(window, cx, node.as_str())
                .unwrap()
                .tab_stop(true);
            cx.new(|_| CountingBody(focus)).into()
        });
        ext.place_root(cx, "document", "probe.counting");
        let click = Click::popup(|_, cx| {
            let focus = cx.focus_handle().tab_index(0).tab_stop(true);
            cx.new(|_| CountingPopup(focus)).into()
        });
        cx.set_global(StoredClick(click.clone()));
        ext.register_item(
            cx,
            Item::new("same-popup")
                .at(Bar::Status(Side::Left))
                .icon(IconName::Check.into())
                .text("Same")
                .tooltip("Tip")
                .order(1)
                .on_click(click),
        );
        ext.register_item(
            cx,
            Item::new("same-action")
                .at(Bar::Status(Side::Left))
                .icon(IconName::Check.into())
                .text("Act")
                .tooltip("Act tip")
                .order(2)
                .on_click(Click::action(EqualAction)),
        );
    }

    let app = large_app(cx, Bars::default(), fixture);
    let first = AnyWindowHandle::from(app.window());
    let mut one = app.visual(cx);
    click(&mut one, "yard-item-same-popup");
    draw(first, cx);
    bounds(&mut one, "yard-popup-same-popup");

    // Confirm both counters advance on a real redraw before trusting a zero delta.
    let after_open = cx.read(|cx| {
        let c = cx.global::<RenderCounts>();
        (c.body, c.popup)
    });
    assert!(after_open.0 > 0 && after_open.1 > 0, "{after_open:?}");
    draw(first, cx);
    let baseline = cx.read(|cx| {
        let c = cx.global::<RenderCounts>();
        (c.body, c.popup)
    });
    assert!(
        baseline.0 > after_open.0 && baseline.1 > after_open.1,
        "counters must increment on refresh: {after_open:?} -> {baseline:?}"
    );
    // window_bars_support::draw does not run on_next_frame callbacks; drain the one queued by show_popup.
    one.update(|window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();
    let baseline = cx.read(|cx| {
        let c = cx.global::<RenderCounts>();
        (c.body, c.popup)
    });

    // Equal update with a cloned Click must neither schedule a frame nor redraw.
    let saved_click = cx.read(|cx| cx.global::<StoredClick>().0.clone());
    cx.update(|cx| {
        cx.global::<Probe>()
            .0
            .clone()
            .update_item(cx, "same-popup", move |item| {
                item.at(Bar::Status(Side::Left))
                    .icon(IconName::Check.into())
                    .text("Same")
                    .tooltip("Tip")
                    .order(1)
                    .on_click(saved_click)
            });
    });
    cx.run_until_parked();
    assert_eq!(
        one.update(|window, cx| window.simulate_next_frame(cx)),
        0,
        "equal cloned-click update must not schedule a frame"
    );
    assert_eq!(
        cx.read(|cx| {
            let c = cx.global::<RenderCounts>();
            (c.body, c.popup)
        }),
        baseline,
        "equal cloned-click update must not re-render body or popup"
    );
    bounds(&mut one, "yard-popup-same-popup");

    // Equal update with a separate equal action value must not schedule a frame or redraw.
    cx.update(|cx| {
        cx.global::<Probe>()
            .0
            .clone()
            .update_item(cx, "same-action", |item| {
                item.at(Bar::Status(Side::Left))
                    .icon(IconName::Check.into())
                    .text("Act")
                    .tooltip("Act tip")
                    .order(2)
                    .on_click(Click::action(EqualAction))
            });
    });
    cx.run_until_parked();
    assert_eq!(
        one.update(|window, cx| window.simulate_next_frame(cx)),
        0,
        "equal action update must not schedule a frame"
    );
    assert_eq!(
        cx.read(|cx| {
            let c = cx.global::<RenderCounts>();
            (c.body, c.popup)
        }),
        baseline,
        "equal action update must not re-render body or popup"
    );

    // A changed update wakes an inactive window and draws the bars.
    dispatch(&mut one, "yard::NewWindow");
    cx.run_until_parked();
    let second = cx
        .windows()
        .into_iter()
        .find(|window| *window != first)
        .unwrap();
    let mut two = VisualTestContext::from_window(second, cx);
    two.update(|window, _| window.activate_window());
    cx.run_until_parked();
    draw(second, cx);
    assert!(!one.update(|window, _| window.is_window_active()));
    let before_inactive_change = cx.read(|cx| {
        let c = cx.global::<RenderCounts>();
        (c.body, c.popup)
    });
    let old_width = bounds(&mut one, "yard-item-same-action").size.width;
    text.lines.lock().unwrap().clear();

    cx.update(|cx| {
        cx.global::<Probe>()
            .0
            .clone()
            .update_item(cx, "same-action", |item| {
                item.text("Changed inactive label")
            });
    });
    cx.run_until_parked();
    let callbacks = one.update(|window, cx| window.simulate_next_frame(cx));
    assert!(callbacks > 0, "changed update must wake inactive window");
    cx.run_until_parked();
    let after_inactive_change = cx.read(|cx| {
        let c = cx.global::<RenderCounts>();
        (c.body, c.popup)
    });
    assert!(
        after_inactive_change.0 > before_inactive_change.0
            && after_inactive_change.1 > before_inactive_change.1,
        "changed update must draw by itself after simulate_next_frame: {before_inactive_change:?} -> {after_inactive_change:?}"
    );
    one.update(|window, cx| window.draw(cx).clear(cx));
    assert!(
        text.lines
            .lock()
            .unwrap()
            .iter()
            .any(|line| line == "Changed inactive label"),
        "changed update must draw new text in inactive window"
    );
    assert!(bounds(&mut one, "yard-item-same-action").size.width > old_width);
}
