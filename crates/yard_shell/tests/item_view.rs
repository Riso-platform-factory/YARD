#[allow(dead_code)]
#[path = "../../yard_ui/tests/support/a11y.rs"]
mod a11y;

use gpui::{
    AnyView, AnyWindowHandle, App, AppContext, Bounds, Context, DismissEvent, EventEmitter,
    FocusHandle, Focusable, InteractiveElement, IntoElement, ParentElement, Pixels, Render, Role,
    SharedString, Styled, TestAppContext, VisualTestContext, WeakEntity, Window, WindowId,
    WindowOptions, div, px, rems, size,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use yard_shell::{Bar, Bars, Click, End, Extension, Item, Page, PageBars, Side};
use yard_test::press_key;
use yard_ui::{IconName, Label, LabelSize};

gpui::actions!(probe, [Ping, Pong]);

struct Card {
    focus: Option<FocusHandle>,
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let card = div().id("probe-card").size_full();
        match &self.focus {
            Some(focus) => card.track_focus(focus),
            None => card,
        }
    }
}

struct PopupPanel {
    focus: FocusHandle,
}

impl Focusable for PopupPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EventEmitter<DismissEvent> for PopupPanel {}

impl Render for PopupPanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("item-view-popup-panel")
            .w(px(140.))
            .h(px(80.))
            .flex_shrink_0()
            .track_focus(&self.focus)
    }
}

struct ViewRecord {
    window_id: WindowId,
    entity: WeakEntity<ProbeView>,
    renders: Rc<Cell<usize>>,
}

#[derive(Clone, Default)]
struct ProbeLog {
    built: Rc<RefCell<Vec<ViewRecord>>>,
    released: Rc<Cell<usize>>,
}

impl ProbeLog {
    fn built_count(&self) -> usize {
        self.built.borrow().len()
    }

    fn released_count(&self) -> usize {
        self.released.get()
    }

    fn record(&self, index: usize) -> (WindowId, WeakEntity<ProbeView>, usize) {
        let records = self.built.borrow();
        let rec = &records[index];
        (rec.window_id, rec.entity.clone(), rec.renders.get())
    }

    fn entity(&self, index: usize) -> gpui::Entity<ProbeView> {
        self.record(index).1.upgrade().expect("view entity alive")
    }

    fn builder(&self, tag: &'static str) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
        self.sized_builder(tag, Some(24.), None)
    }

    fn sized_builder(
        &self,
        tag: &'static str,
        width: Option<f32>,
        long_text: Option<SharedString>,
    ) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
        let log = self.clone();
        move |window, cx| {
            let renders = Rc::new(Cell::new(0));
            let released = log.released.clone();
            let view_renders = renders.clone();
            let long_text = long_text.clone();
            let entity = cx.new(|cx| {
                cx.on_release(move |_, _| released.set(released.get() + 1))
                    .detach();
                ProbeView {
                    tag,
                    value: 0,
                    width,
                    long_text,
                    renders: view_renders,
                }
            });
            log.built.borrow_mut().push(ViewRecord {
                window_id: window.window_handle().window_id(),
                entity: entity.downgrade(),
                renders,
            });
            entity.into()
        }
    }
}

struct ProbeView {
    tag: &'static str,
    value: usize,
    width: Option<f32>,
    long_text: Option<SharedString>,
    renders: Rc<Cell<usize>>,
}

impl Render for ProbeView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.renders.set(self.renders.get() + 1);
        let tag = self.tag;
        let value = self.value;
        let inner = div()
            .debug_selector(move || format!("VIEW-{tag}-{value}"))
            .h(px(14.))
            .flex()
            .items_center();
        let inner = match self.width {
            Some(width) => inner.w(px(width)),
            None => inner.min_w_0(),
        };
        match &self.long_text {
            Some(text) => inner.child(Label::new(text.clone()).size(LabelSize::Small).truncate()),
            None => inner,
        }
    }
}

fn init_shell(cx: &mut TestAppContext, setup: impl FnOnce(&mut App, &Extension)) -> Extension {
    cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_shell::configure_bars(cx, Bars::default());
        let ext = Extension::new(cx, "probe").unwrap();
        ext.register(cx, "probe.card", &[], |_, _, _, cx| {
            cx.new(|_| Card { focus: None }).into()
        });
        setup(cx, &ext);
        ext
    })
}

fn open_window(
    cx: &mut TestAppContext,
    width: f32,
    height: f32,
) -> (AnyWindowHandle, VisualTestContext) {
    let task = cx.update(|cx| cx.open_window(WindowOptions::default(), yard_shell::new_shell));
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let window: AnyWindowHandle = slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap()
        .into();
    cx.simulate_window_resize(window, size(px(width), px(height)));
    draw(window, cx);
    let visual = VisualTestContext::from_window(window, cx);
    (window, visual)
}

fn draw(window: AnyWindowHandle, cx: &mut TestAppContext) {
    cx.run_until_parked();
    window
        .update(cx, |_, window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn bounds(visual: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing debug bounds for {selector}"))
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let at = bounds(visual, selector).center();
    visual.simulate_click(at, Default::default());
    visual.run_until_parked();
}

fn assert_inside(outer: Bounds<Pixels>, inner: Bounds<Pixels>, label: &str) {
    assert!(
        inner.left() >= outer.left() - px(1.)
            && inner.top() >= outer.top() - px(1.)
            && inner.right() <= outer.right() + px(1.)
            && inner.bottom() <= outer.bottom() + px(1.),
        "{label}: {inner:?} is not inside {outer:?}"
    );
}

fn near(actual: Pixels, expected: Pixels, label: &str) {
    assert!(
        (actual - expected).abs() <= px(1.5),
        "{label}: {actual:?} vs {expected:?}"
    );
}

fn find_buttons<'a>(
    tree: &'a gpui::accesskit::TreeUpdate,
    label: &str,
) -> Vec<(gpui::accesskit::NodeId, &'a gpui::accesskit::Node)> {
    tree.nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::Button && node.label() == Some(label))
        .map(|(id, node)| (*id, node))
        .collect()
}

#[gpui::test]
fn view_draws_inside_status_item_without_own_icon_or_text(cx: &mut TestAppContext) {
    let log = ProbeLog::default();
    let probe = log.clone();
    init_shell(cx, |cx, ext| {
        ext.place_root(cx, "root", "probe.card");
        ext.register_item(
            cx,
            Item::new("with-view")
                .at(Bar::Status(Side::Left))
                .icon(IconName::Check.into())
                .text("Hidden status text")
                .view(probe.builder("status")),
        );
        ext.register_item(
            cx,
            Item::new("bare-view")
                .at(Bar::Status(Side::Left))
                .text("X")
                .view(ProbeLog::default().builder("bare")),
        );
        ext.register_item(
            cx,
            Item::new("plain-text")
                .at(Bar::Status(Side::Right))
                .icon(IconName::Check.into())
                .text("Visible status text"),
        );
    });
    let (_window, mut visual) = open_window(cx, 800., 600.);

    let item = bounds(&mut visual, "yard-item-with-view");
    let view = bounds(&mut visual, "VIEW-status-0");
    assert_inside(item, view, "view sits inside its status bar item");

    // Neither the item's own icon nor its long text contributes to its width.
    let bare = bounds(&mut visual, "yard-item-bare-view");
    let plain = bounds(&mut visual, "yard-item-plain-text");
    assert_eq!(
        item.size.width, bare.size.width,
        "item with icon, long text, and view matches bare view width"
    );
    assert!(
        item.size.width < plain.size.width,
        "item with compact view stays narrower than icon and text item: {item:?} vs {plain:?}"
    );

    let tree = a11y::draw_tree(&mut visual);
    let buttons = find_buttons(&tree, "Hidden status text");
    assert_eq!(buttons.len(), 1, "item appears as one accessible button");
    let (button_id, _) = buttons[0];
    assert!(
        !a11y::descendants(&tree, button_id)
            .iter()
            .any(|(_, node)| node.role() == Role::Label
                && node.label() == Some("Hidden status text")),
        "the item's own text label must not be drawn when it has a view"
    );
    let plain_buttons = find_buttons(&tree, "Visible status text");
    assert_eq!(plain_buttons.len(), 1);
    assert!(
        a11y::descendants(&tree, plain_buttons[0].0)
            .iter()
            .any(|(_, node)| node.role() == Role::Label
                && node.label() == Some("Visible status text")),
        "control item without a view still draws its text label"
    );
}

#[gpui::test]
fn two_windows_build_distinct_views_once_each_and_notify_only_redraws_its_window(
    cx: &mut TestAppContext,
) {
    let log = ProbeLog::default();
    let probe = log.clone();
    init_shell(cx, |cx, ext| {
        ext.place_root(cx, "root", "probe.card");
        ext.register_item(
            cx,
            Item::new("shared")
                .at(Bar::Status(Side::Left))
                .text("Shared")
                .view(probe.builder("shared")),
        );
    });
    let (first, mut visual_one) = open_window(cx, 800., 600.);
    let (second, mut visual_two) = open_window(cx, 800., 600.);

    assert_eq!(log.built_count(), 2, "builder runs once per window");
    let (win_one_id, weak_one, renders_one_before) = log.record(0);
    let (win_two_id, weak_two, renders_two_before) = log.record(1);
    assert_ne!(
        win_one_id, win_two_id,
        "each builder receives its own window"
    );
    assert_ne!(
        weak_one.entity_id(),
        weak_two.entity_id(),
        "each window owns a distinct view entity"
    );

    // Forced redraws do not invoke the builder again.
    draw(first, cx);
    draw(second, cx);
    assert_eq!(log.built_count(), 2, "redraws must not call the builder");

    // Mutating and notifying only window one redraws window one's view alone
    // via GPUI's automatic flush of dirty windows, without touching window two.
    let (_, _, renders_one_before_notify) = log.record(0);
    let (_, _, renders_two_before_notify) = log.record(1);
    assert!(renders_one_before_notify >= renders_one_before);
    assert!(renders_two_before_notify >= renders_two_before);

    let first_view = log.entity(0);
    cx.update(|cx| {
        first_view.update(cx, |view, cx| {
            view.value = 42;
            cx.notify();
        });
    });
    cx.run_until_parked();

    let (_, _, renders_one_after) = log.record(0);
    let (_, _, renders_two_after) = log.record(1);
    assert_eq!(log.built_count(), 2, "notify must not call the builder");
    assert!(
        renders_one_after > renders_one_before_notify,
        "notified view must render again"
    );
    assert_eq!(
        renders_two_after, renders_two_before_notify,
        "other window's view must not render again"
    );
    assert!(visual_one.debug_bounds("VIEW-shared-42").is_some());
    assert!(visual_two.debug_bounds("VIEW-shared-0").is_some());

    // Confirm notifying window two triggers automatic redraw there alone,
    // proving the previous equality check actually detects dirtying window two.
    let second_view = log.entity(1);
    cx.update(|cx| {
        second_view.update(cx, |view, cx| {
            view.value = 7;
            cx.notify();
        });
    });
    cx.run_until_parked();

    let (_, _, renders_one_final) = log.record(0);
    let (_, _, renders_two_final) = log.record(1);
    assert_eq!(log.built_count(), 2, "notify must not call the builder");
    assert!(
        renders_two_final > renders_two_after,
        "second window's own notify must redraw it automatically"
    );
    assert_eq!(
        renders_one_final, renders_one_after,
        "first window's view must not render again"
    );
    assert!(visual_one.debug_bounds("VIEW-shared-42").is_some());
    assert!(visual_two.debug_bounds("VIEW-shared-7").is_some());
}

#[gpui::test]
fn item_is_one_focusable_button_named_by_text_or_tooltip_and_activates_from_keys_and_view_click(
    cx: &mut TestAppContext,
) {
    let pings = Rc::new(Cell::new(0));
    let pings_on_action = pings.clone();
    let log = ProbeLog::default();
    let text_probe = log.clone();
    let tip_probe = ProbeLog::default();
    let card_focus = Rc::new(RefCell::new(None));
    let card_focus_slot = card_focus.clone();
    init_shell(cx, |cx, ext| {
        ext.on_action(cx, move |_: &Ping, _, _| {
            pings_on_action.set(pings_on_action.get() + 1);
        });
        ext.register(cx, "probe.focus_sink", &[], move |_, _, _, cx| {
            let focus = cx.focus_handle().tab_index(0).tab_stop(true);
            *card_focus_slot.borrow_mut() = Some(focus.clone());
            cx.new(|_| Card { focus: Some(focus) }).into()
        });
        ext.place_root(cx, "root", "probe.focus_sink");
        ext.register_item(
            cx,
            Item::new("named-by-text")
                .at(Bar::Status(Side::Left))
                .text("Sync")
                .tooltip("Sync details")
                .order(0)
                .view(text_probe.builder("sync"))
                .on_click(Click::action(Ping)),
        );
        ext.register_item(
            cx,
            Item::new("named-by-tip")
                .at(Bar::Status(Side::Left))
                .tooltip("Backup status")
                .order(1)
                .view(tip_probe.builder("backup")),
        );
    });
    let (window, mut visual) = open_window(cx, 800., 600.);

    let tree = a11y::draw_tree(&mut visual);
    let sync_buttons = find_buttons(&tree, "Sync");
    assert_eq!(sync_buttons.len(), 1, "one button named by text");
    assert!(
        find_buttons(&tree, "Sync details").is_empty(),
        "tooltip does not replace text as accessible name"
    );
    let backup_buttons = find_buttons(&tree, "Backup status");
    assert_eq!(backup_buttons.len(), 1, "one button named by tooltip");

    // Tab from the body card lands directly on the status bar item.
    let card_focus = card_focus.borrow().clone().expect("body card focus handle");
    visual.update(|window, cx| card_focus.focus(window, cx));
    draw(window, cx);
    press_key(&mut visual, "tab");
    draw(window, cx);
    let tree = a11y::draw_active_tree(&mut visual);
    let (_, focused) = a11y::focused_node(&tree);
    assert_eq!(focused.role(), Role::Button);
    assert_eq!(focused.label(), Some("Sync"));

    press_key(&mut visual, "enter");
    draw(window, cx);
    assert_eq!(pings.get(), 1, "enter runs Click::action");

    press_key(&mut visual, "space");
    draw(window, cx);
    assert_eq!(pings.get(), 2, "space runs Click::action");

    // A click directly on the view's own area runs Click::action.
    click(&mut visual, "VIEW-sync-0");
    draw(window, cx);
    assert_eq!(pings.get(), 3, "clicking the view runs Click::action");
}

#[gpui::test]
fn popup_opens_at_item_and_closes_on_second_view_click_keeping_view_state(cx: &mut TestAppContext) {
    let log = ProbeLog::default();
    let probe = log.clone();
    init_shell(cx, |cx, ext| {
        ext.place_root(cx, "root", "probe.card");
        ext.register_item(
            cx,
            Item::new("pop")
                .at(Bar::Status(Side::Left))
                .text("Details")
                .view(probe.builder("pop"))
                .on_click(Click::popup(|_, cx| {
                    let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                    cx.new(|_| PopupPanel { focus }).into()
                })),
        );
    });
    let (window, mut visual) = open_window(cx, 800., 600.);

    let view = log.entity(0);
    cx.update(|cx| {
        view.update(cx, |view, cx| {
            view.value = 55;
            cx.notify();
        });
    });
    draw(window, cx);

    let item = bounds(&mut visual, "yard-item-pop");
    let (viewport, margin) =
        visual.update(|window, _| (window.viewport_size(), window.rem_size() / 2.));
    click(&mut visual, "VIEW-pop-55");
    draw(window, cx);
    let popup = bounds(&mut visual, "yard-popup-pop");
    let expected_x = item
        .left()
        .clamp(margin, viewport.width - margin - popup.size.width);
    near(
        popup.bottom(),
        item.top(),
        "popup bottom attaches to item top",
    );
    near(popup.left(), expected_x, "popup left aligns with left item");
    assert_eq!(log.built_count(), 1);
    assert_eq!(view.read_with(cx, |v, _| v.value), 55);

    click(&mut visual, "VIEW-pop-55");
    draw(window, cx);
    assert!(
        visual.debug_bounds("yard-popup-pop").is_none(),
        "second click on the view closes the popup"
    );
    assert_eq!(log.built_count(), 1);
    assert_eq!(log.released_count(), 0);
    assert_eq!(view.read_with(cx, |v, _| v.value), 55);
}

#[gpui::test]
fn view_is_kept_across_hide_and_non_view_updates(cx: &mut TestAppContext) {
    let pongs = Rc::new(Cell::new(0));
    let pongs_on_action = pongs.clone();
    let log = ProbeLog::default();
    let probe = log.clone();
    let ext = init_shell(cx, |cx, ext| {
        ext.on_action(cx, move |_: &Pong, _, _| {
            pongs_on_action.set(pongs_on_action.get() + 1);
        });
        ext.place_root(cx, "root", "probe.card");
        ext.register_item(
            cx,
            Item::new("kept")
                .at(Bar::Status(Side::Left))
                .text("Initial")
                .view(probe.builder("kept"))
                .on_click(Click::action(Ping)),
        );
    });
    let (window, mut visual) = open_window(cx, 800., 600.);
    let original = log.entity(0);
    let original_id = original.entity_id();
    cx.update(|cx| {
        original.update(cx, |view, cx| {
            view.value = 7;
            cx.notify();
        });
    });
    draw(window, cx);

    cx.update(|cx| ext.set_item_hidden(cx, "kept", true));
    draw(window, cx);
    assert!(visual.debug_bounds("yard-item-kept").is_none());
    assert_eq!(log.released_count(), 0);

    cx.update(|cx| ext.set_item_hidden(cx, "kept", false));
    draw(window, cx);
    assert!(visual.debug_bounds("VIEW-kept-7").is_some());
    assert_eq!(log.built_count(), 1);
    assert_eq!(log.entity(0).entity_id(), original_id);

    let updates: Vec<Box<dyn FnOnce(Item) -> Item>> = vec![
        Box::new(|item| item.tooltip("Updated tooltip")),
        Box::new(|item| item.order(10)),
        Box::new(|item| item.on_click(Click::action(Pong))),
        Box::new(|item| item.text("Renamed")),
    ];
    for update in updates {
        cx.update(|cx| ext.update_item(cx, "kept", update));
        draw(window, cx);
        assert!(visual.debug_bounds("VIEW-kept-7").is_some());
        assert_eq!(log.built_count(), 1, "update must not rebuild view");
        assert_eq!(log.released_count(), 0, "update must not release view");
        assert_eq!(log.entity(0).entity_id(), original_id);
    }

    click(&mut visual, "VIEW-kept-7");
    draw(window, cx);
    assert_eq!(pongs.get(), 1, "updated click action runs");

    let tree = a11y::draw_tree(&mut visual);
    assert_eq!(find_buttons(&tree, "Renamed").len(), 1);
}

#[gpui::test]
fn view_is_rebuilt_and_old_released_on_reregister_and_view_replacement(cx: &mut TestAppContext) {
    let log = ProbeLog::default();
    let initial = log.clone();
    let reregister = log.clone();
    let replaced = log.clone();
    let ext = init_shell(cx, |cx, ext| {
        ext.place_root(cx, "root", "probe.card");
        ext.register_item(
            cx,
            Item::new("item")
                .at(Bar::Status(Side::Left))
                .text("First")
                .view(initial.builder("one")),
        );
    });
    let (window, mut visual) = open_window(cx, 800., 600.);
    let (_, weak_one, _) = log.record(0);
    assert!(weak_one.upgrade().is_some());
    assert!(visual.debug_bounds("VIEW-one-0").is_some());

    cx.update(|cx| {
        ext.register_item(
            cx,
            Item::new("item")
                .at(Bar::Status(Side::Left))
                .text("Second")
                .view(reregister.builder("two")),
        );
    });
    draw(window, cx);
    assert_eq!(log.built_count(), 2);
    assert!(
        weak_one.upgrade().is_none(),
        "registering again drops the old view"
    );
    assert_eq!(log.released_count(), 1);
    let (_, weak_two, _) = log.record(1);
    assert!(weak_two.upgrade().is_some());
    assert!(visual.debug_bounds("VIEW-two-0").is_some());

    cx.update(|cx| {
        ext.update_item(cx, "item", move |item| item.view(replaced.builder("three")));
    });
    draw(window, cx);
    assert_eq!(log.built_count(), 3);
    assert!(
        weak_two.upgrade().is_none(),
        "replacing the view drops the old view"
    );
    assert_eq!(log.released_count(), 2);
    assert!(visual.debug_bounds("VIEW-three-0").is_some());
}

#[gpui::test]
fn closing_one_window_releases_its_view_while_other_keeps_its_own(cx: &mut TestAppContext) {
    let log = ProbeLog::default();
    let probe = log.clone();
    init_shell(cx, |cx, ext| {
        ext.place_root(cx, "root", "probe.card");
        ext.register_item(
            cx,
            Item::new("item")
                .at(Bar::Status(Side::Left))
                .text("Status")
                .view(probe.builder("win")),
        );
    });
    let (first, _visual_one) = open_window(cx, 800., 600.);
    let (second, mut visual_two) = open_window(cx, 800., 600.);

    let (_, weak_one, _) = log.record(0);
    let second_view = log.entity(1);
    let weak_two = second_view.downgrade();
    cx.update(|cx| {
        second_view.update(cx, |view, cx| {
            view.value = 99;
            cx.notify();
        });
    });
    draw(second, cx);

    first
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();

    assert!(
        weak_one.upgrade().is_none(),
        "closed window releases its view"
    );
    assert_eq!(log.released_count(), 1);
    assert!(
        weak_two.upgrade().is_some(),
        "surviving window keeps its view"
    );
    draw(second, cx);
    assert_eq!(log.built_count(), 2);
    assert!(visual_two.debug_bounds("VIEW-win-99").is_some());
}

#[gpui::test]
fn long_truncating_label_in_view_stays_within_text_item_width_and_narrow_bar_layout(
    cx: &mut TestAppContext,
) {
    let long: SharedString = "W".repeat(80).into();
    let view_log = ProbeLog::default();
    let view_probe = view_log.clone();
    let view_long = long.clone();
    init_shell(cx, |cx, ext| {
        ext.place_root(cx, "root", "probe.card");
        ext.register_item(
            cx,
            Item::new("long")
                .at(Bar::Status(Side::Left))
                .text("Long")
                .view(view_probe.sized_builder("long", None, Some(view_long))),
        );
        ext.register_item(
            cx,
            Item::new("right").at(Bar::Status(Side::Right)).text("End"),
        );
    });
    let (view_window, mut view_visual) = open_window(cx, 800., 600.);

    let mut text_app = cx.new_app();
    init_shell(&mut text_app, |cx, ext| {
        ext.place_root(cx, "root", "probe.card");
        ext.register_item(cx, Item::new("long").at(Bar::Status(Side::Left)).text(long));
        ext.register_item(
            cx,
            Item::new("right").at(Bar::Status(Side::Right)).text("End"),
        );
    });
    let (text_window, mut text_visual) = open_window(&mut text_app, 800., 600.);

    let view_item = bounds(&mut view_visual, "yard-item-long");
    let text_item = bounds(&mut text_visual, "yard-item-long");
    let max_width = view_visual.update(|window, _| rems(16.).to_pixels(window.rem_size()));
    assert!(view_item.size.width > px(0.));
    assert!(
        view_item.size.width <= text_item.size.width,
        "view item must be no wider than text item: {view_item:?} vs {text_item:?}"
    );
    assert!(
        view_item.size.width <= max_width,
        "view item stays within the capped bar item width: {view_item:?}"
    );

    // In a narrow window, the bar's other items stay as with a text item.
    cx.simulate_window_resize(view_window, size(px(220.), px(400.)));
    text_app.simulate_window_resize(text_window, size(px(220.), px(400.)));
    draw(view_window, cx);
    draw(text_window, &mut text_app);

    let view_right = bounds(&mut view_visual, "yard-item-right");
    let text_right = bounds(&mut text_visual, "yard-item-right");
    assert_eq!(
        view_right, text_right,
        "other items in a narrow bar keep the same bounds as with a text item"
    );
}

#[gpui::test]
fn view_item_without_text_and_tooltip_is_refused_and_clearing_text_on_update_is_refused(
    cx: &mut TestAppContext,
) {
    let refused_log = ProbeLog::default();
    let icon_only_log = ProbeLog::default();
    let kept_log = ProbeLog::default();
    let ext = init_shell(cx, |cx, ext| {
        ext.place_root(cx, "root", "probe.card");
        ext.register_item(
            cx,
            Item::new("neither")
                .at(Bar::Status(Side::Left))
                .view(refused_log.builder("neither")),
        );
        ext.register_item(
            cx,
            Item::new("icon-no-name")
                .at(Bar::Status(Side::Left))
                .icon(IconName::Check.into())
                .view(icon_only_log.builder("icon")),
        );
        ext.register_item(
            cx,
            Item::new("named")
                .at(Bar::Status(Side::Left))
                .text("Named")
                .view(kept_log.builder("named")),
        );
    });
    let (window, mut visual) = open_window(cx, 800., 600.);

    assert!(visual.debug_bounds("yard-item-neither").is_none());
    assert!(visual.debug_bounds("yard-item-icon-no-name").is_none());
    assert_eq!(refused_log.built_count(), 0);
    assert_eq!(icon_only_log.built_count(), 0);

    let original = kept_log.entity(0);
    cx.update(|cx| {
        original.update(cx, |view, cx| {
            view.value = 12;
            cx.notify();
        });
        ext.update_item(cx, "named", |item| item.text(""));
    });
    draw(window, cx);

    assert!(visual.debug_bounds("yard-item-named").is_some());
    assert!(visual.debug_bounds("VIEW-named-12").is_some());
    assert_eq!(kept_log.built_count(), 1);
    assert_eq!(kept_log.released_count(), 0);
    let tree = a11y::draw_tree(&mut visual);
    assert_eq!(find_buttons(&tree, "Named").len(), 1);
}

#[gpui::test]
fn activity_bar_ignores_view_refuses_missing_icon_and_releases_when_moved_there(
    cx: &mut TestAppContext,
) {
    let no_icon_log = ProbeLog::default();
    let act_log = ProbeLog::default();
    let moving_log = ProbeLog::default();
    let ext = init_shell(cx, |cx, ext| {
        ext.place_root(cx, "root", "probe.card");
        ext.register_item(
            cx,
            Item::new("act-no-icon")
                .at(Bar::Activity(End::Top))
                .tooltip("No icon")
                .view(no_icon_log.builder("no-icon")),
        );
        ext.register_item(
            cx,
            Item::new("act-with-icon")
                .at(Bar::Activity(End::Top))
                .icon(IconName::Check.into())
                .tooltip("With icon")
                .view(act_log.builder("act")),
        );
        ext.register_item(
            cx,
            Item::new("mover")
                .at(Bar::Status(Side::Left))
                .icon(IconName::Check.into())
                .text("Mover")
                .view(moving_log.builder("mover")),
        );
    });
    let (window, mut visual) = open_window(cx, 800., 600.);

    assert!(visual.debug_bounds("yard-item-act-no-icon").is_none());
    assert_eq!(no_icon_log.built_count(), 0);

    let activity = bounds(&mut visual, "yard-activity-bar");
    let act_item = bounds(&mut visual, "yard-item-act-with-icon");
    assert_inside(activity, act_item, "activity bar item with icon is drawn");
    let square = visual.update(|window, _| rems(1.5).to_pixels(window.rem_size()));
    assert_eq!(act_item.size.width, square);
    assert_eq!(act_item.size.height, square);
    assert_eq!(act_log.built_count(), 0, "activity bar never builds view");
    assert!(visual.debug_bounds("VIEW-act-0").is_none());

    let (_, weak_mover, _) = moving_log.record(0);
    assert!(weak_mover.upgrade().is_some());
    assert!(visual.debug_bounds("VIEW-mover-0").is_some());

    cx.update(|cx| {
        ext.update_item(cx, "mover", |item| item.at(Bar::Activity(End::Bottom)));
    });
    draw(window, cx);

    assert!(
        weak_mover.upgrade().is_none(),
        "moving item to the Activity Bar releases its view"
    );
    assert_eq!(moving_log.released_count(), 1);
    assert_eq!(moving_log.built_count(), 1);
    // The status bar disappears with its last item, so the Activity Bar grows.
    let activity = bounds(&mut visual, "yard-activity-bar");
    let moved = bounds(&mut visual, "yard-item-mover");
    assert_inside(activity, moved, "moved item draws in the Activity Bar");
    assert!(visual.debug_bounds("VIEW-mover-0").is_none());
}

#[gpui::test]
fn view_draws_in_tabs_bar_and_survives_redraw_in_page_claimed_middle(cx: &mut TestAppContext) {
    let tabs_log = ProbeLog::default();
    let page_log = ProbeLog::default();
    let ext = init_shell(cx, |cx, ext| {
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place(cx, "a", "probe.card", "tabs", "children");
        ext.register_item(
            cx,
            Item::new("tab-view")
                .at(Bar::tabs("tabs"))
                .text("Tab view")
                .view(tabs_log.builder("tab")),
        );
        ext.register_page(cx, Page::new("p1").title("Page"), |_, cx| {
            cx.new(|_| Card { focus: None }).into()
        });
    });
    let (window, mut visual) = open_window(cx, 900., 600.);

    let tab_item = bounds(&mut visual, "yard-item-tab-view");
    let tab_view = bounds(&mut visual, "VIEW-tab-0");
    assert_inside(tab_item, tab_view, "view draws inside tabs bar item");
    assert_eq!(tabs_log.built_count(), 1);

    let page_probe = page_log.clone();
    window
        .update(cx, |_, window, cx| {
            ext.open_page(window, cx, "p1");
            ext.set_page_bars(
                window,
                cx,
                "p1",
                PageBars::new()
                    .status_bar([Item::new("mid").text("Mid").view(page_probe.builder("mid"))]),
            );
        })
        .unwrap();
    draw(window, cx);

    let mid_item = bounds(&mut visual, "yard-item-mid");
    let mid_view = bounds(&mut visual, "VIEW-mid-0");
    assert_inside(mid_item, mid_view, "view draws inside page claimed middle");
    assert_eq!(page_log.built_count(), 1);

    let mid_entity = page_log.entity(0);
    let mid_id = mid_entity.entity_id();
    cx.update(|cx| {
        mid_entity.update(cx, |view, cx| {
            view.value = 33;
            cx.notify();
        });
    });
    draw(window, cx);
    draw(window, cx);

    assert_eq!(
        page_log.built_count(),
        1,
        "claimed middle view must survive redraws"
    );
    assert_eq!(page_log.released_count(), 0);
    assert_eq!(page_log.entity(0).entity_id(), mid_id);
    assert!(visual.debug_bounds("VIEW-mid-33").is_some());
}

#[gpui::test]
fn disabled_extension_draws_no_item_and_builds_no_view(cx: &mut TestAppContext) {
    let log = ProbeLog::default();
    let probe = log.clone();
    cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_shell::configure_bars(cx, Bars::default());
        let host = Extension::new(cx, "host").unwrap();
        host.register(cx, "host.card", &[], |_, _, _, cx| {
            cx.new(|_| Card { focus: None }).into()
        });
        host.place_root(cx, "root", "host.card");

        let off = Extension::new_for_startup(cx, "off", false).unwrap();
        off.register_item(
            cx,
            Item::new("off-item")
                .at(Bar::Status(Side::Left))
                .text("Off")
                .view(probe.builder("off")),
        );
    });
    let (_window, mut visual) = open_window(cx, 800., 600.);

    assert!(visual.debug_bounds("yard-item-off-item").is_none());
    assert!(visual.debug_bounds("VIEW-off-0").is_none());
    assert_eq!(log.built_count(), 0);
}
