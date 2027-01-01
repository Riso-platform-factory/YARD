use gpui::{
    App, AppContext, Bounds, Context, Entity, FocusHandle, Hsla, InteractiveElement, IntoElement,
    KeyUpEvent, Keystroke, Modifiers, ParentElement, Pixels, Render, Size, Styled, TestAppContext,
    VisualTestContext, Window, WindowHandle,
    accesskit::{Node, NodeId},
    div, px, size,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};
use yard_shell::{Bars, Extension, Shell};
use yard_ui::{Menu, TextColor};

gpui::actions!(
    menu_bar_windows_tests,
    [
        FirstAction,
        SecondAction,
        ThirdAction,
        FourthAction,
        FifthAction,
        WindowOnlyAction,
    ]
);

struct Probe {
    dropped: Rc<Cell<bool>>,
}

impl Drop for Probe {
    fn drop(&mut self) {
        self.dropped.set(true);
    }
}

struct Body {
    other: FocusHandle,
    handles_window_only: bool,
    window_only_hits: Rc<Cell<usize>>,
    _probe: Entity<Probe>,
}

impl Render for Body {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let mut root = div()
            .size_full()
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .key_context("MenuBarWindowsBody");
        if self.handles_window_only {
            let hits = self.window_only_hits.clone();
            root = root.on_action(move |_: &WindowOnlyAction, _, _| hits.set(hits.get() + 1));
        }
        root.child(
            div()
                .id("non-text-control")
                .debug_selector(|| "non-text-control".into())
                .track_focus(&self.other)
                .h(px(28.))
                .w(px(140.))
                .child("Non-text"),
        )
    }
}

struct MountedBody {
    entity: Entity<Body>,
    probe: Entity<Probe>,
    probe_dropped: Rc<Cell<bool>>,
}

struct AppFixture {
    mounted: Rc<RefCell<Vec<MountedBody>>>,
    window_only_hits: Rc<Cell<usize>>,
}

impl AppFixture {
    fn init(
        cx: &mut TestAppContext,
        first_handles_only: bool,
        configure: impl FnOnce(&mut App, &Extension),
    ) -> Self {
        let mounted: Rc<RefCell<Vec<MountedBody>>> = Rc::default();
        let captured = mounted.clone();
        let window_only_hits = Rc::new(Cell::new(0usize));
        let hits = window_only_hits.clone();
        let count = Rc::new(Cell::new(0usize));
        cx.update(|cx| {
            yard_ui::init(cx);
            yard_shell::init(cx);
            yard_shell::bind_default_keys(cx);
            yard_shell::force_menu_bar(cx, true);
            yard_shell::set_menu_bar_always_underline(cx, false);
            yard_shell::configure_bars(cx, Bars::default());
            let ext = Extension::new(cx, "menu_bar_windows_tests").unwrap();
            ext.register(
                cx,
                "menu_bar_windows_tests.body",
                &[],
                move |_, _, _, cx| {
                    let index = count.get();
                    count.set(index + 1);
                    let probe_dropped = Rc::new(Cell::new(false));
                    let probe_flag = probe_dropped.clone();
                    let probe = cx.new(|_| Probe {
                        dropped: probe_flag,
                    });
                    let probe_for_body = probe.clone();
                    let hits = hits.clone();
                    let entity = cx.new(|cx| Body {
                        other: cx.focus_handle().tab_stop(true),
                        handles_window_only: !first_handles_only || index == 0,
                        window_only_hits: hits,
                        _probe: probe_for_body,
                    });
                    captured.borrow_mut().push(MountedBody {
                        entity: entity.clone(),
                        probe,
                        probe_dropped,
                    });
                    entity.into()
                },
            );
            ext.place_root(cx, "menu-bar-windows-root", "yard.row");
            ext.place(
                cx,
                "menu-bar-windows-body",
                "menu_bar_windows_tests.body",
                "menu-bar-windows-root",
                "children",
            );
            configure(cx, &ext);
        });
        Self {
            mounted,
            window_only_hits,
        }
    }

    fn open_raw(&self, cx: &mut TestAppContext, viewport: Size<Pixels>) -> WindowHandle<Shell> {
        let window = {
            let open_task = cx
                .update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
            let slot = Rc::new(RefCell::new(None));
            let out = slot.clone();
            cx.update(|cx| {
                cx.spawn(async move |_| {
                    *out.borrow_mut() = Some(open_task.await);
                })
                .detach();
            });
            cx.run_until_parked();
            slot.borrow_mut()
                .take()
                .expect("window open task completed")
                .unwrap()
        };
        cx.simulate_window_resize(window.into(), viewport);
        window
    }

    fn take_last_mounted(&self) -> MountedBody {
        self.mounted
            .borrow_mut()
            .pop()
            .expect("body view was mounted in shell")
    }

    fn open_drawn(
        &self,
        cx: &mut TestAppContext,
        viewport: Size<Pixels>,
    ) -> (WindowHandle<Shell>, VisualTestContext, MountedBody) {
        let window = self.open_raw(cx, viewport);
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        draw(&mut visual);
        let body = self.take_last_mounted();
        (window, visual, body)
    }
}

fn default_viewport() -> Size<Pixels> {
    size(px(1000.), px(600.))
}

fn next_frame(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    visual.update(|window, cx| {
        window.simulate_next_frame(cx);
        window.refresh();
        window.draw(cx).clear(cx);
    });
    visual.run_until_parked();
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

fn activate(visual: &mut VisualTestContext) {
    visual.update(|window, _| window.activate_window());
    draw(visual);
}

fn is_active(visual: &mut VisualTestContext) -> bool {
    visual.update(|window, _| window.is_window_active())
}

fn focused(visual: &mut VisualTestContext) -> Option<FocusHandle> {
    visual.update(|window, cx| window.focused(cx))
}

fn focus_other(visual: &mut VisualTestContext, body: &Entity<Body>) -> FocusHandle {
    let other = body.read_with(visual, |body, _| body.other.clone());
    visual.update(|window, cx| other.focus(window, cx));
    draw(visual);
    assert!(
        visual.update(|window, _| other.is_focused(window)),
        "precondition: non-text control should be focused"
    );
    other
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

fn press_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .unwrap()
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(KeyUpEvent { keystroke });
    draw(visual);
}

fn tap_alt(visual: &mut VisualTestContext) {
    visual.simulate_modifiers_change(Modifiers::alt());
    draw(visual);
    visual.simulate_modifiers_change(Modifiers::default());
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

fn underlines_in(
    visual: &mut VisualTestContext,
    area: Bounds<Pixels>,
) -> Vec<(Bounds<Pixels>, Hsla)> {
    visual.update(|window, _| {
        let scale = window.scale_factor();
        window
            .painted_underlines()
            .into_iter()
            .filter_map(|underline| {
                let rect = underline.bounds.map(|pixel| px(pixel.as_f32() / scale));
                let intersects = rect.left() < area.right()
                    && rect.right() > area.left()
                    && rect.top() < area.bottom()
                    && rect.bottom() > area.top();
                intersects.then_some((rect, underline.color))
            })
            .collect()
    })
}

fn bar_underlines(visual: &mut VisualTestContext) -> Vec<(Bounds<Pixels>, Hsla)> {
    let area = bounds(visual, "yard-menu-bar");
    underlines_in(visual, area)
}

fn assert_bar_idle(visual: &mut VisualTestContext, context: &str) {
    let (_, root, items) = bar_a11y(visual);
    assert_eq!(
        root.active_descendant(),
        None,
        "{context}: menu bar must have no active descendant"
    );
    assert!(
        items
            .iter()
            .all(|(_, node)| node.is_expanded() == Some(false)),
        "{context}: no menu bar item should be expanded"
    );
    assert!(
        bar_underlines(visual).is_empty(),
        "{context}: resting menu bar must draw no underlines"
    );
}

fn assert_single_underline_in(
    visual: &mut VisualTestContext,
    selector: &'static str,
    expected_color: Hsla,
    context: &str,
) {
    let area = bounds(visual, selector);
    let found = underlines_in(visual, area);
    assert_eq!(
        found.len(),
        1,
        "{context}: expected one underline in {selector} ({area:?}), found {found:?}"
    );
    assert_eq!(found[0].1, expected_color, "{context}: underline color");
}

fn narrow_width_for(visual: &mut VisualTestContext) -> Size<Pixels> {
    let menu = bounds(visual, "yard-menu-bar");
    let middle = bounds(visual, "yard-title-middle");
    let [left_caption, right_caption] =
        visual.update(|window, cx| yard_ui::caption_footprint(window, cx));
    let narrow = left_caption + menu.size.width + right_caption + middle.size.width - px(16.);
    size(narrow, px(600.))
}

fn set_standard_menus(cx: &mut App) {
    cx.on_action(|_: &FirstAction, _| {});
    cx.on_action(|_: &SecondAction, _| {});
    yard_shell::set_menus(
        cx,
        vec![
            gpui::Menu::new("&File").items(vec![gpui::MenuItem::action("&New", FirstAction)]),
            gpui::Menu::new("&Edit").items(vec![gpui::MenuItem::action("&Undo", SecondAction)]),
        ],
    );
}

#[gpui::test]
fn f10_in_one_window_leaves_other_window_unchanged_and_escape_restores_focus(
    cx: &mut TestAppContext,
) {
    let fixture = AppFixture::init(cx, false, |cx, _| set_standard_menus(cx));
    let (_, mut first, first_body) = fixture.open_drawn(cx, default_viewport());
    let (_, mut second, second_body) = fixture.open_drawn(cx, default_viewport());
    let first_other = focus_other(&mut first, &first_body.entity);
    let second_other = focus_other(&mut second, &second_body.entity);
    activate(&mut first);
    cx.executor().advance_clock(Duration::from_millis(250));
    let text_color = first.read(|cx| TextColor::Default.hsla(cx));

    // Second window at rest: entering first window with F10 leaves second alone.
    press_key(&mut first, "f10");
    let (_, first_root, first_items) = bar_a11y(&mut first);
    assert_eq!(first_root.active_descendant(), Some(first_items[0].0));
    assert_single_underline_in(
        &mut first,
        "app-menu-0",
        text_color,
        "first entered via f10",
    );
    assert_ne!(focused(&mut first), Some(first_other.clone()));

    assert_eq!(focused(&mut second), Some(second_other.clone()));
    assert_bar_idle(&mut second, "second at rest while first entered via f10");
    assert!(second.debug_bounds("menu-surface").is_none());

    // Escape in first window restores focus to what had it in first window.
    press_key(&mut first, "escape");
    assert_eq!(focused(&mut first), Some(first_other.clone()));
    assert_bar_idle(&mut first, "first after escape");
    assert_eq!(focused(&mut second), Some(second_other.clone()));
    assert_bar_idle(&mut second, "second after first escape");

    // Open an application menu in the inactive second window and verify entering
    // and leaving the first window with F10/Escape leaves it untouched.
    click(&mut second, "app-menu-0");
    bounds(&mut second, "menu-surface");
    let second_focus_before = focused(&mut second);
    let second_underlines_before = bar_underlines(&mut second);
    let (_, second_root_before, second_items_before) = bar_a11y(&mut second);
    assert_eq!(second_items_before[0].1.is_expanded(), Some(true));
    assert!(!second_underlines_before.is_empty());

    press_key(&mut first, "f10");
    let (_, first_root, first_items) = bar_a11y(&mut first);
    assert_eq!(first_root.active_descendant(), Some(first_items[0].0));
    assert_ne!(focused(&mut first), Some(first_other.clone()));

    assert!(second.debug_bounds("menu-surface").is_some());
    assert_eq!(focused(&mut second), second_focus_before);
    assert_eq!(bar_underlines(&mut second), second_underlines_before);
    let (_, second_root_after, second_items_after) = bar_a11y(&mut second);
    assert_eq!(
        second_root_after.active_descendant(),
        second_root_before.active_descendant()
    );
    assert_eq!(second_items_after[0].1.is_expanded(), Some(true));

    press_key(&mut first, "escape");
    assert_eq!(focused(&mut first), Some(first_other));
    assert_bar_idle(&mut first, "first after second escape");
    assert!(second.debug_bounds("menu-surface").is_some());
    assert_eq!(focused(&mut second), second_focus_before);
    assert_eq!(bar_underlines(&mut second), second_underlines_before);
    let (_, _, second_items_final) = bar_a11y(&mut second);
    assert_eq!(second_items_final[0].1.is_expanded(), Some(true));
}

#[gpui::test]
fn alt_pressed_in_one_window_and_released_in_other_enters_neither_bar(cx: &mut TestAppContext) {
    let fixture = AppFixture::init(cx, false, |cx, _| set_standard_menus(cx));
    let (_, mut first, first_body) = fixture.open_drawn(cx, default_viewport());
    let (_, mut second, second_body) = fixture.open_drawn(cx, default_viewport());
    let first_other = focus_other(&mut first, &first_body.entity);
    let second_other = focus_other(&mut second, &second_body.entity);
    activate(&mut first);
    cx.executor().advance_clock(Duration::from_millis(250));
    let text_color = first.read(|cx| TextColor::Default.hsla(cx));

    // Press Alt in first window, release Alt in second window without switching active window.
    first.simulate_modifiers_change(Modifiers::alt());
    draw(&mut first);
    assert_single_underline_in(&mut first, "app-menu-0", text_color, "alt held in first");
    assert!(bar_underlines(&mut second).is_empty());

    second.simulate_modifiers_change(Modifiers::default());
    draw(&mut second);
    assert_bar_idle(&mut second, "second after receiving stray alt release");
    assert_eq!(focused(&mut second), Some(second_other.clone()));
    press_key(&mut second, "down");
    assert!(second.debug_bounds("menu-surface").is_none());

    // Now switch focus to second window and release Alt there: neither bar enters.
    activate(&mut second);
    second.simulate_modifiers_change(Modifiers::default());
    draw(&mut second);
    draw(&mut first);
    assert_bar_idle(&mut first, "first after second activated");
    assert_bar_idle(&mut second, "second after alt release on switch");
    assert_eq!(focused(&mut first), Some(first_other.clone()));
    assert_eq!(focused(&mut second), Some(second_other.clone()));

    // Returning to first window and releasing Alt does not enter first's bar either.
    activate(&mut first);
    cx.executor().advance_clock(Duration::from_millis(250));
    first.simulate_modifiers_change(Modifiers::default());
    draw(&mut first);
    assert_bar_idle(&mut first, "first after returning with disarmed alt");
    assert_eq!(focused(&mut first), Some(first_other));
    press_key(&mut first, "down");
    assert!(first.debug_bounds("menu-surface").is_none());
}

#[gpui::test]
fn activation_alt_guard_is_per_window_using_executor_clock(cx: &mut TestAppContext) {
    let fixture = AppFixture::init(cx, false, |cx, _| set_standard_menus(cx));
    let (_, mut first, first_body) = fixture.open_drawn(cx, default_viewport());
    let (_, mut second, second_body) = fixture.open_drawn(cx, default_viewport());
    let first_other = focus_other(&mut first, &first_body.entity);
    let second_other = focus_other(&mut second, &second_body.entity);

    // First window past its guard accepts an Alt tap.
    activate(&mut first);
    cx.executor().advance_clock(Duration::from_millis(250));
    tap_alt(&mut first);
    let (_, first_root, first_items) = bar_a11y(&mut first);
    assert_eq!(first_root.active_descendant(), Some(first_items[0].0));
    tap_alt(&mut first);
    assert_eq!(focused(&mut first), Some(first_other.clone()));

    // Activating the second window starts its own 250 ms guard.
    activate(&mut second);
    tap_alt(&mut second);
    assert_bar_idle(&mut second, "second alt tap immediately after activation");
    assert_eq!(focused(&mut second), Some(second_other.clone()));

    cx.executor().advance_clock(Duration::from_millis(249));
    tap_alt(&mut second);
    assert_bar_idle(&mut second, "second alt tap at 249 ms after activation");
    assert_eq!(focused(&mut second), Some(second_other.clone()));

    cx.executor().advance_clock(Duration::from_millis(1));
    tap_alt(&mut second);
    let (_, second_root, second_items) = bar_a11y(&mut second);
    assert_eq!(second_root.active_descendant(), Some(second_items[0].0));
    assert_ne!(focused(&mut second), Some(second_other.clone()));
    tap_alt(&mut second);
    assert_eq!(focused(&mut second), Some(second_other));

    // Reactivating the first window restarts its own 250 ms guard.
    activate(&mut first);
    cx.executor().advance_clock(Duration::from_millis(249));
    tap_alt(&mut first);
    assert_bar_idle(&mut first, "first alt tap at 249 ms after reactivation");
    assert_eq!(focused(&mut first), Some(first_other.clone()));

    cx.executor().advance_clock(Duration::from_millis(1));
    tap_alt(&mut first);
    let (_, first_root, first_items) = bar_a11y(&mut first);
    assert_eq!(first_root.active_descendant(), Some(first_items[0].0));
    assert_ne!(focused(&mut first), Some(first_other));
}

#[gpui::test]
fn activation_guard_holds_when_window_is_activated_before_first_bar_draw(cx: &mut TestAppContext) {
    // Open with no menus so the window draws without building its menu bar yet.
    let fixture = AppFixture::init(cx, false, |_, _| {});
    let (_, mut visual, body) = fixture.open_drawn(cx, default_viewport());

    let before_draw = visual.update(|window, cx| yard_shell::menu_bar_a11y_nodes(window, cx));
    assert!(
        before_draw.is_none(),
        "precondition: bar must not have been drawn yet"
    );

    // Activate before the menu bar is drawn for the first time.
    visual.update(|window, _| window.activate_window());
    visual.run_until_parked();
    assert!(is_active(&mut visual));
    assert!(
        visual
            .update(|window, cx| yard_shell::menu_bar_a11y_nodes(window, cx))
            .is_none(),
        "bar should still not be drawn immediately after activation"
    );

    // Advance partway through the guard, then install menus and draw the bar for the first time.
    cx.executor().advance_clock(Duration::from_millis(100));
    cx.update(set_standard_menus);
    draw(&mut visual);
    let other = focus_other(&mut visual, &body.entity);
    bar_a11y(&mut visual);

    // Tap right after first draw (100 ms since activation): still guarded.
    tap_alt(&mut visual);
    assert_bar_idle(&mut visual, "alt tap at 100 ms after pre-draw activation");
    assert_eq!(focused(&mut visual), Some(other.clone()));

    // At 249 ms since activation: still guarded.
    cx.executor().advance_clock(Duration::from_millis(149));
    tap_alt(&mut visual);
    assert_bar_idle(&mut visual, "alt tap at 249 ms after pre-draw activation");
    assert_eq!(focused(&mut visual), Some(other.clone()));

    // At 250 ms since activation: accepted.
    cx.executor().advance_clock(Duration::from_millis(1));
    tap_alt(&mut visual);
    let (_, root, items) = bar_a11y(&mut visual);
    assert_eq!(root.active_descendant(), Some(items[0].0));
    assert_ne!(focused(&mut visual), Some(other));
}

#[gpui::test]
fn different_window_widths_collapse_independently_on_resize(cx: &mut TestAppContext) {
    let fixture = AppFixture::init(cx, false, |cx, _| {
        cx.on_action(|_: &FirstAction, _| {});
        cx.on_action(|_: &SecondAction, _| {});
        cx.on_action(|_: &ThirdAction, _| {});
        cx.on_action(|_: &FourthAction, _| {});
        cx.on_action(|_: &FifthAction, _| {});
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("File").items(vec![gpui::MenuItem::action("New", FirstAction)]),
                gpui::Menu::new("Edit").items(vec![gpui::MenuItem::action("Undo", SecondAction)]),
                gpui::Menu::new("View").items(vec![gpui::MenuItem::action("Zoom", ThirdAction)]),
                gpui::Menu::new("Window")
                    .items(vec![gpui::MenuItem::action("Minimize", FourthAction)]),
                gpui::Menu::new("Help").items(vec![gpui::MenuItem::action("About", FifthAction)]),
            ],
        );
    });
    let (first_window, mut first, _) = fixture.open_drawn(cx, default_viewport());
    let (_, mut second, _) = fixture.open_drawn(cx, default_viewport());

    let narrow = narrow_width_for(&mut first);
    cx.simulate_window_resize(first_window.into(), narrow);
    draw(&mut first);
    draw(&mut second);

    // First window collapsed; second window remains expanded.
    bounds(&mut first, "yard-menu-bar-overflow");
    assert!(first.debug_bounds("app-menu-0").is_none());
    let (_, _, first_items) = bar_a11y(&mut first);
    assert_eq!(first_items.len(), 1);
    assert_eq!(first_items[0].1.label(), Some("Application menu"));

    assert!(second.debug_bounds("yard-menu-bar-overflow").is_none());
    bounds(&mut second, "app-menu-0");
    bounds(&mut second, "app-menu-4");
    let (_, _, second_items) = bar_a11y(&mut second);
    assert_eq!(second_items.len(), 5);

    // Open a menu in second window, then resize first wide and narrow again:
    // second window stays expanded with its menu open.
    click(&mut second, "app-menu-0");
    bounds(&mut second, "menu-surface");

    cx.simulate_window_resize(first_window.into(), default_viewport());
    draw(&mut first);
    draw(&mut second);
    assert!(first.debug_bounds("yard-menu-bar-overflow").is_none());
    bounds(&mut first, "app-menu-0");
    bounds(&mut first, "app-menu-4");
    let (_, _, first_items) = bar_a11y(&mut first);
    assert_eq!(first_items.len(), 5);

    assert!(second.debug_bounds("yard-menu-bar-overflow").is_none());
    bounds(&mut second, "app-menu-4");
    bounds(&mut second, "menu-surface");

    cx.simulate_window_resize(first_window.into(), narrow);
    draw(&mut first);
    draw(&mut second);
    bounds(&mut first, "yard-menu-bar-overflow");
    assert!(first.debug_bounds("app-menu-0").is_none());

    assert!(second.debug_bounds("yard-menu-bar-overflow").is_none());
    bounds(&mut second, "app-menu-4");
    bounds(&mut second, "menu-surface");
}

#[gpui::test]
fn set_menus_updates_both_active_and_inactive_windows_on_next_frame(cx: &mut TestAppContext) {
    let fixture = AppFixture::init(cx, false, |cx, _| set_standard_menus(cx));
    let (_, mut first, _) = fixture.open_drawn(cx, default_viewport());
    let (_, mut second, _) = fixture.open_drawn(cx, default_viewport());
    activate(&mut first);
    assert!(is_active(&mut first));
    assert!(!is_active(&mut second));

    let (_, _, first_before) = bar_a11y(&mut first);
    let (_, _, second_before) = bar_a11y(&mut second);
    let initial_names = [Some("File"), Some("Edit")];
    assert_eq!(
        first_before
            .iter()
            .map(|(_, n)| n.label())
            .collect::<Vec<_>>(),
        initial_names
    );
    assert_eq!(
        second_before
            .iter()
            .map(|(_, n)| n.label())
            .collect::<Vec<_>>(),
        initial_names
    );

    cx.update(|cx| {
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("Tệp").items(vec![gpui::MenuItem::action("Mới", FirstAction)]),
                gpui::Menu::new("Sửa")
                    .items(vec![gpui::MenuItem::action("Hoàn tác", SecondAction)]),
                gpui::Menu::new("Xem")
                    .items(vec![gpui::MenuItem::action("Thu phóng", ThirdAction)]),
                gpui::Menu::new("Trợ giúp")
                    .items(vec![gpui::MenuItem::action("Giới thiệu", FourthAction)]),
            ],
        );
    });
    next_frame(&mut first);
    next_frame(&mut second);

    assert!(is_active(&mut first));
    assert!(!is_active(&mut second), "second window must stay inactive");

    let expected = [Some("Tệp"), Some("Sửa"), Some("Xem"), Some("Trợ giúp")];
    let (_, _, first_after) = bar_a11y(&mut first);
    assert_eq!(
        first_after
            .iter()
            .map(|(_, n)| n.label())
            .collect::<Vec<_>>(),
        expected
    );
    bounds(&mut first, "app-menu-3");

    let (_, _, second_after) = bar_a11y(&mut second);
    assert_eq!(
        second_after
            .iter()
            .map(|(_, n)| n.label())
            .collect::<Vec<_>>(),
        expected
    );
    bounds(&mut second, "app-menu-3");

    click(&mut first, "app-menu-0");
    let (_, _, rows) = menu_a11y(&mut first);
    assert_eq!(rows[0].1.label(), Some("Mới"));
}

#[gpui::test]
fn menu_item_action_is_enabled_only_in_window_where_available(cx: &mut TestAppContext) {
    let fixture = AppFixture::init(cx, true, |cx, _| {
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("Actions")
                    .items(vec![gpui::MenuItem::action("Only First", WindowOnlyAction)]),
            ],
        );
    });
    let (_, mut first, first_body) = fixture.open_drawn(cx, default_viewport());
    let (_, mut second, second_body) = fixture.open_drawn(cx, default_viewport());
    focus_other(&mut first, &first_body.entity);
    focus_other(&mut second, &second_body.entity);

    // First window handles WindowOnlyAction: item is enabled and runs.
    activate(&mut first);
    click(&mut first, "app-menu-0");
    let (_, _, first_rows) = menu_a11y(&mut first);
    assert_eq!(first_rows[0].1.label(), Some("Only First"));
    assert!(
        !first_rows[0].1.is_disabled(),
        "action handled in first window must be enabled there"
    );
    click(&mut first, "menu-row-0");
    assert_eq!(fixture.window_only_hits.get(), 1);

    // Second window does not handle WindowOnlyAction: item is disabled and does not run.
    activate(&mut second);
    click(&mut second, "app-menu-0");
    let (_, _, second_rows) = menu_a11y(&mut second);
    assert_eq!(second_rows[0].1.label(), Some("Only First"));
    assert!(
        second_rows[0].1.is_disabled(),
        "action unavailable in second window must be disabled there"
    );
    click(&mut second, "menu-row-0");
    assert_eq!(fixture.window_only_hits.get(), 1);
}

#[gpui::test]
fn closing_window_with_open_menu_releases_handles_and_keeps_other_window_working(
    cx: &mut TestAppContext,
) {
    let ran = Rc::new(Cell::new(0usize));
    let ran_counter = ran.clone();
    let fixture = AppFixture::init(cx, false, move |cx, _| {
        cx.on_action(move |_: &FirstAction, _| ran_counter.set(ran_counter.get() + 1));
        cx.on_action(|_: &SecondAction, _| {});
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("&File").items(vec![gpui::MenuItem::action("&New", FirstAction)]),
                gpui::Menu::new("&Edit").items(vec![gpui::MenuItem::action("&Undo", SecondAction)]),
            ],
        );
    });
    let (_, mut first, first_body) = fixture.open_drawn(cx, default_viewport());
    let (second_window, mut second, second_body) = fixture.open_drawn(cx, default_viewport());
    let first_other = focus_other(&mut first, &first_body.entity);

    let weak_second_body = second_body.entity.downgrade();
    let weak_second_probe = second_body.probe.downgrade();
    let second_probe_dropped = second_body.probe_dropped.clone();
    let weak_second_origin = {
        let other = focus_other(&mut second, &second_body.entity);
        other.downgrade()
    };

    activate(&mut second);
    cx.executor().advance_clock(Duration::from_millis(250));
    press_key(&mut second, "f10");
    let weak_second_bar_focus = focused(&mut second)
        .expect("menu bar focus handle while entered")
        .downgrade();
    press_key(&mut second, "down");
    bounds(&mut second, "menu-surface");

    drop(second_body);
    drop(second);
    second_window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    draw(&mut first);

    assert!(
        weak_second_bar_focus.upgrade().is_none(),
        "closed window menu bar focus handle must be released"
    );
    assert!(
        weak_second_origin.upgrade().is_none(),
        "closed window origin focus handle must be released"
    );
    assert!(
        weak_second_body.upgrade().is_none(),
        "closed window body entity must be released"
    );
    assert!(
        weak_second_probe.upgrade().is_none(),
        "entity held by closed window body must be released"
    );
    assert!(
        second_probe_dropped.get(),
        "probe Drop must run when closed window is released"
    );

    // Remaining window's bar continues to work cleanly.
    activate(&mut first);
    cx.executor().advance_clock(Duration::from_millis(250));
    tap_alt(&mut first);
    let (_, root, items) = bar_a11y(&mut first);
    assert_eq!(root.active_descendant(), Some(items[0].0));
    press_key(&mut first, "down");
    bounds(&mut first, "menu-surface");
    press_key(&mut first, "enter");
    assert_eq!(ran.get(), 1);
    assert_eq!(focused(&mut first), Some(first_other));
    assert_bar_idle(&mut first, "remaining window after running menu action");
}

#[gpui::test]
fn closing_activated_window_that_never_drew_bar_releases_it_and_keeps_other_window_working(
    cx: &mut TestAppContext,
) {
    let ran = Rc::new(Cell::new(0usize));
    let ran_counter = ran.clone();
    let fixture = AppFixture::init(cx, false, move |cx, _| {
        cx.on_action(move |_: &FirstAction, _| ran_counter.set(ran_counter.get() + 1));
        cx.on_action(|_: &SecondAction, _| {});
    });
    let (_, mut first, first_body) = fixture.open_drawn(cx, default_viewport());
    let first_other = focus_other(&mut first, &first_body.entity);

    // Open and activate a second window while menus are empty so it never draws a bar.
    let (second_window, mut second, second_body) = fixture.open_drawn(cx, default_viewport());
    let weak_second_body = second_body.entity.downgrade();
    let weak_second_probe = second_body.probe.downgrade();
    let second_probe_dropped = second_body.probe_dropped.clone();
    let weak_second_origin = second_body
        .entity
        .read_with(&first, |body, _| body.other.downgrade());

    assert!(
        second
            .update(|window, cx| yard_shell::menu_bar_a11y_nodes(window, cx))
            .is_none(),
        "precondition: bar must never have been drawn in second window"
    );
    activate(&mut second);
    assert!(is_active(&mut second));
    assert!(
        second
            .update(|window, cx| yard_shell::menu_bar_a11y_nodes(window, cx))
            .is_none(),
        "bar must still not be drawn after activation"
    );

    drop(second_body);
    drop(second);
    second_window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    draw(&mut first);

    assert!(
        weak_second_origin.upgrade().is_none(),
        "closed undrawn window origin focus handle must be released"
    );
    assert!(
        weak_second_body.upgrade().is_none(),
        "closed undrawn window body entity must be released"
    );
    assert!(
        weak_second_probe.upgrade().is_none(),
        "entity held by closed undrawn window body must be released"
    );
    assert!(
        second_probe_dropped.get(),
        "probe Drop must run when undrawn window closes"
    );

    // Install menus and confirm the remaining window's bar works cleanly.
    cx.update(|cx| {
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("&File").items(vec![gpui::MenuItem::action("&New", FirstAction)]),
                gpui::Menu::new("&Edit").items(vec![gpui::MenuItem::action("&Undo", SecondAction)]),
            ],
        );
    });
    activate(&mut first);
    cx.executor().advance_clock(Duration::from_millis(250));
    press_key(&mut first, "f10");
    let (_, root, items) = bar_a11y(&mut first);
    assert_eq!(root.active_descendant(), Some(items[0].0));
    press_key(&mut first, "escape");
    assert_eq!(focused(&mut first), Some(first_other));
    assert_bar_idle(&mut first, "remaining window after escape");

    click(&mut first, "app-menu-0");
    click(&mut first, "menu-row-0");
    assert_eq!(ran.get(), 1);
}
