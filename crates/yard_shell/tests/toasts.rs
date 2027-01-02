use gpui::{
    AppContext, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    TestAppContext,
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    rc::Rc,
    time::Duration,
};
use yard_shell::Extension;
use yard_ui::{Toast, ToastKind};

const WIDTH: f32 = 800.;
const HEIGHT: f32 = 600.;
// The title bar's height on each platform, as Zed's `platform_title_bar_height`
// gives it: 32 px on Windows, and at least 34 px elsewhere.
const TITLE_BAR: f32 = if cfg!(windows) { 32. } else { 34. };
// The toast's bottom edge rests this far above the window's bottom edge.
const TOAST_LIFT: f32 = 40.;
const TOAST_LIFETIME: Duration = Duration::from_secs(10);
const ERROR_TOAST_LIFETIME: Duration = Duration::from_secs(30);
const MINIMUM_RESUME: Duration = Duration::from_millis(800);
// Past the 150 ms entry animation the toast rests at its final place.
const ENTRY_SETTLED: Duration = Duration::from_millis(200);

fn body_frame() -> gpui::Bounds<gpui::Pixels> {
    gpui::Bounds::new(
        gpui::point(gpui::px(0.), gpui::px(TITLE_BAR)),
        gpui::size(gpui::px(WIDTH), gpui::px(HEIGHT - TITLE_BAR)),
    )
}

struct Card {
    node: String,
}

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full()
    }
}

/// A card with two buttons in a row at the toast's height: `beside` at the
/// left and `under` centred, so the toast covers `under` and not `beside`.
struct BottomButtons {
    node: String,
    under: Rc<Cell<usize>>,
    beside: Rc<Cell<usize>>,
}

impl gpui::Render for BottomButtons {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let under = self.under.clone();
        let beside = self.beside.clone();
        gpui::div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full()
            .flex()
            .flex_col()
            .justify_end()
            .pb(gpui::px(TOAST_LIFT))
            .child(
                gpui::div()
                    .flex()
                    .flex_row()
                    .w_full()
                    .child(
                        gpui::div().w(gpui::px(120.)).flex().flex_row().child(
                            gpui::div()
                                .debug_selector(|| "BUTTON-beside".to_string())
                                .child(
                                    yard_ui::Button::new("beside", "beside")
                                        .size(yard_ui::ButtonSize::Compact)
                                        .on_click(move |_, _| beside.set(beside.get() + 1)),
                                ),
                        ),
                    )
                    .child(
                        gpui::div()
                            .flex_1()
                            .flex()
                            .flex_row()
                            .justify_center()
                            .child(
                                gpui::div()
                                    .debug_selector(|| "BUTTON-under".to_string())
                                    .child(
                                        yard_ui::Button::new("under", "under")
                                            .size(yard_ui::ButtonSize::Compact)
                                            .on_click(move |_, _| under.set(under.get() + 1)),
                                    ),
                            ),
                    )
                    .child(gpui::div().w(gpui::px(120.))),
            )
    }
}

/// A fixed-size modal surface, like the modal layer tests use.
struct TestModal {
    focus: gpui::FocusHandle,
}

impl TestModal {
    fn new(cx: &mut gpui::Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
        }
    }
}

impl gpui::EventEmitter<gpui::DismissEvent> for TestModal {}
impl gpui::Focusable for TestModal {
    fn focus_handle(&self, _: &gpui::App) -> gpui::FocusHandle {
        self.focus.clone()
    }
}
impl yard_ui::ModalView for TestModal {}
impl gpui::Render for TestModal {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div()
            .id("MODAL-TEST")
            .role(gpui::Role::Dialog)
            .aria_label("Test modal")
            .debug_selector(|| "MODAL-TEST".to_string())
            .track_focus(&self.focus)
            .w(gpui::px(240.))
            .h(gpui::px(120.))
    }
}

fn draw(window: gpui::WindowHandle<yard_shell::Shell>, cx: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}

/// Opens an 800×600 dev-shell window over the layout that `place` builds, with
/// the default keys bound as the startup binds them.
fn open_app(
    cx: &mut TestAppContext,
    place: impl FnOnce(&mut gpui::App, &Extension),
) -> (Extension, gpui::WindowHandle<yard_shell::Shell>) {
    cx.update(yard_ui::init);
    let ext = cx.update(|cx| {
        // The startup binds the default keys in `app-init`, before extensions run.
        yard_shell::bind_default_keys(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        ext.register(cx, "tour.card", &[], |node, _, _, cx| {
            cx.new(|_| Card {
                node: node.to_string(),
            })
            .into()
        });
        place(cx, &ext);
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
    cx.simulate_window_resize(window.into(), gpui::size(gpui::px(WIDTH), gpui::px(HEIGHT)));
    activate(window, cx);
    draw(window, cx);
    (ext, window)
}

/// A node's bounds in the last draw, if it was drawn.
fn node_bounds(
    visual: &mut gpui::VisualTestContext,
    node: &str,
) -> Option<gpui::Bounds<gpui::Pixels>> {
    visual.update(|window, cx| yard_shell::node_bounds(window, cx, node))
}

/// The node the dev shell says has the focus, if any.
fn focused(visual: &mut gpui::VisualTestContext) -> Option<String> {
    visual.update(|window, cx| yard_shell::focused_node(window, cx).map(|node| node.to_string()))
}

/// Whether the dev shell's layer shows a modal.
fn has_modal(visual: &mut gpui::VisualTestContext) -> bool {
    visual.update(|window, cx| yard_shell::has_modal(window, cx))
}

/// Whether the dev shell's layer shows a toast.
fn has_toast(visual: &mut gpui::VisualTestContext) -> bool {
    visual.update(|window, cx| yard_shell::has_toast(window, cx))
}

/// Clicks the center of the element with `selector`.
fn click(visual: &mut gpui::VisualTestContext, selector: &'static str) {
    let bounds = bounds_of(visual, selector);
    visual.simulate_click(bounds.center(), gpui::Modifiers::default());
}

/// The bounds of the element with `selector` in the last draw.
fn bounds_of(
    visual: &mut gpui::VisualTestContext,
    selector: &'static str,
) -> gpui::Bounds<gpui::Pixels> {
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} has bounds"))
}

/// Shows `toast` through the extension.
fn show_toast(
    ext: &Extension,
    window: gpui::WindowHandle<yard_shell::Shell>,
    cx: &mut TestAppContext,
    toast: Toast,
) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| ext.show_toast(toast, window, cx))
        .unwrap();
}

/// Closes the shown toast through the extension.
fn hide_toast(
    ext: &Extension,
    window: gpui::WindowHandle<yard_shell::Shell>,
    cx: &mut TestAppContext,
) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| ext.hide_toast(window, cx))
        .unwrap();
}

/// Shows a modal of type `V` through the extension.
fn show_modal<V: yard_ui::ModalView>(
    ext: &Extension,
    window: gpui::WindowHandle<yard_shell::Shell>,
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut gpui::Window, &mut gpui::Context<V>) -> V + 'static,
) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| ext.toggle_modal::<V>(window, cx, build))
        .unwrap();
}

/// Registers a `tour.buttons` component that counts its buttons' clicks into
/// `under` and `beside`.
fn register_buttons(
    ext: &Extension,
    cx: &mut gpui::App,
    under: Rc<Cell<usize>>,
    beside: Rc<Cell<usize>>,
) {
    ext.register(cx, "tour.buttons", &[], move |node, _, _, cx| {
        let under = under.clone();
        let beside = beside.clone();
        cx.new(|_| BottomButtons {
            node: node.to_string(),
            under,
            beside,
        })
        .into()
    });
}

/// Advances the test clock by `duration` and runs everything it unblocks. The
/// first park lets a just-spawned timer register its deadline before the clock
/// moves.
fn advance(cx: &mut TestAppContext, duration: Duration) {
    cx.run_until_parked();
    cx.executor().advance_clock(duration);
    cx.run_until_parked();
}

/// The toast row is centred horizontally in the window and its bottom edge is
/// 40 px above the window's bottom, both within 1 px.
fn assert_toast_position(visual: &mut gpui::VisualTestContext) {
    let toast = bounds_of(visual, "TOAST");
    assert!(
        (f32::from(toast.center().x) - WIDTH / 2.).abs() <= 1.,
        "the toast is centred horizontally: {toast:?}"
    );
    assert!(
        (f32::from(toast.bottom()) - (HEIGHT - TOAST_LIFT)).abs() <= 1.,
        "the toast's bottom edge is 40 px above the window's bottom: {toast:?}"
    );
}

/// Opens a dev-shell window over the focused card `a` of a one-card layout.
fn open_over_focused_card(
    cx: &mut TestAppContext,
) -> (
    Extension,
    gpui::WindowHandle<yard_shell::Shell>,
    gpui::VisualTestContext,
) {
    let (ext, window) = open_app(cx, |cx, ext| {
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "tour.card", "root", "children");
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    click(&mut visual, "CARD-a");
    draw(window, cx);
    assert_eq!(focused(&mut visual).as_deref(), Some("a"));
    (ext, window, visual)
}

#[gpui::test]
fn a_shown_toast_is_centred_40_px_up_and_keeps_the_focus(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_over_focused_card(cx);
    show_toast(&ext, window, cx, Toast::new(ToastKind::Info, "hello"));
    draw(window, cx);
    assert!(
        has_toast(&mut visual),
        "has_toast is true while a toast is shown"
    );
    assert_eq!(
        focused(&mut visual).as_deref(),
        Some("a"),
        "the toast does not take the focus"
    );
    advance(cx, ENTRY_SETTLED);
    draw(window, cx);
    assert_toast_position(&mut visual);
    assert_eq!(focused(&mut visual).as_deref(), Some("a"));
}

#[gpui::test]
fn each_kind_shows_and_only_a_toast_with_a_button_draws_one(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_over_focused_card(cx);
    for (kind, text) in [
        (ToastKind::Info, "information"),
        (ToastKind::Warning, "warning"),
        (ToastKind::Error, "error"),
    ] {
        show_toast(&ext, window, cx, Toast::new(kind, text));
        draw(window, cx);
        assert!(has_toast(&mut visual), "the {text} toast is shown");
        bounds_of(&mut visual, "TOAST");
        assert_eq!(
            visual.debug_bounds("TOAST-ACTION"),
            None,
            "no button was set on the {text} toast"
        );
        hide_toast(&ext, window, cx);
        draw(window, cx);
        assert!(!has_toast(&mut visual));
    }
    show_toast(
        &ext,
        window,
        cx,
        Toast::new(ToastKind::Error, "failed").action("Retry", |_, _| {}),
    );
    draw(window, cx);
    let toast = bounds_of(&mut visual, "TOAST");
    let action = bounds_of(&mut visual, "TOAST-ACTION");
    let dismiss = bounds_of(&mut visual, "TOAST-DISMISS");
    assert!(
        toast.contains(&action.center()) && toast.contains(&dismiss.center()),
        "the buttons are inside the toast row"
    );
    assert!(
        action.center().x < dismiss.center().x,
        "the action sits between the text and the close button"
    );
    hide_toast(&ext, window, cx);
    draw(window, cx);
    assert!(!has_toast(&mut visual));
}

#[gpui::test]
fn the_toast_closes_itself_at_ten_seconds(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_over_focused_card(cx);
    show_toast(&ext, window, cx, Toast::new(ToastKind::Info, "ten seconds"));
    draw(window, cx);
    advance(cx, TOAST_LIFETIME - Duration::from_millis(1));
    draw(window, cx);
    assert!(
        has_toast(&mut visual),
        "just before 10 s the toast is still shown"
    );
    bounds_of(&mut visual, "TOAST");
    advance(cx, Duration::from_millis(1));
    draw(window, cx);
    assert!(!has_toast(&mut visual), "at 10 s the toast is gone");
    assert_eq!(visual.debug_bounds("TOAST"), None);
    assert_eq!(
        focused(&mut visual).as_deref(),
        Some("a"),
        "the focus never moved"
    );
}

#[gpui::test]
fn the_pointer_over_the_toast_pauses_the_timer(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_over_focused_card(cx);
    show_toast(&ext, window, cx, Toast::new(ToastKind::Warning, "hover"));
    draw(window, cx);
    advance(cx, Duration::from_secs(5));
    draw(window, cx);
    let toast = bounds_of(&mut visual, "TOAST");
    visual.simulate_mouse_move(toast.center(), None, gpui::Modifiers::default());
    draw(window, cx);
    advance(cx, TOAST_LIFETIME);
    draw(window, cx);
    assert!(
        has_toast(&mut visual),
        "the pointer over the toast pauses the timer"
    );
    visual.simulate_mouse_move(
        gpui::point(gpui::px(10.), gpui::px(10.)),
        None,
        gpui::Modifiers::default(),
    );
    draw(window, cx);
    advance(cx, Duration::from_secs(5) - Duration::from_millis(1));
    draw(window, cx);
    assert!(
        has_toast(&mut visual),
        "just before the time that was left has passed, the toast is still shown"
    );
    advance(cx, Duration::from_millis(1));
    draw(window, cx);
    assert!(
        !has_toast(&mut visual),
        "it closes when the time that was left has passed"
    );
}

#[gpui::test]
fn with_less_than_0_8_seconds_left_the_toast_closes_0_8_seconds_after_the_pointer_leaves(
    cx: &mut TestAppContext,
) {
    let (ext, window, mut visual) = open_over_focused_card(cx);
    show_toast(
        &ext,
        window,
        cx,
        Toast::new(ToastKind::Error, "nearly gone"),
    );
    draw(window, cx);
    advance(cx, ERROR_TOAST_LIFETIME - Duration::from_millis(500));
    draw(window, cx);
    let toast = bounds_of(&mut visual, "TOAST");
    visual.simulate_mouse_move(toast.center(), None, gpui::Modifiers::default());
    draw(window, cx);
    visual.simulate_mouse_move(
        gpui::point(gpui::px(10.), gpui::px(10.)),
        None,
        gpui::Modifiers::default(),
    );
    draw(window, cx);
    advance(cx, MINIMUM_RESUME - Duration::from_millis(1));
    draw(window, cx);
    assert!(
        has_toast(&mut visual),
        "just before 0.8 s the toast is still shown"
    );
    advance(cx, Duration::from_millis(1));
    draw(window, cx);
    assert!(!has_toast(&mut visual), "at 0.8 s the toast is gone");
}

#[gpui::test]
fn moving_with_the_action_pressed_keeps_the_toast_paused(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_over_focused_card(cx);
    let runs = Rc::new(Cell::new(0));
    let count = runs.clone();
    show_toast(
        &ext,
        window,
        cx,
        Toast::new(ToastKind::Info, "Saved").action("Undo", move |_, _| {
            count.set(count.get() + 1);
        }),
    );
    draw(window, cx);
    advance(cx, TOAST_LIFETIME - Duration::from_millis(500));
    draw(window, cx);

    let action = bounds_of(&mut visual, "TOAST-ACTION");
    let start = action.center();
    let end = gpui::point(start.x + gpui::px(1.), start.y);
    assert!(action.contains(&end));
    let left = gpui::MouseButton::Left;
    visual.simulate_mouse_move(start, None, Default::default());
    visual.simulate_mouse_down(start, left, Default::default());
    visual.simulate_mouse_move(end, left, Default::default());
    advance(cx, MINIMUM_RESUME + Duration::from_millis(1));
    draw(window, cx);
    assert!(
        has_toast(&mut visual),
        "the held pointer still pauses the toast"
    );
    assert_eq!(runs.get(), 0, "the action waits for release");

    visual.simulate_mouse_up(end, left, Default::default());
    draw(window, cx);
    assert_eq!(runs.get(), 1, "the click lands on release");
    assert!(!has_toast(&mut visual));
}

#[gpui::test]
fn the_close_button_closes_the_toast(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_over_focused_card(cx);
    show_toast(&ext, window, cx, Toast::new(ToastKind::Info, "close me"));
    draw(window, cx);
    click(&mut visual, "TOAST-DISMISS");
    draw(window, cx);
    assert!(!has_toast(&mut visual), "the close button closed the toast");
    assert_eq!(visual.debug_bounds("TOAST"), None);
    assert_eq!(focused(&mut visual).as_deref(), Some("a"));
}

#[gpui::test]
fn the_action_button_runs_its_handler_once_and_closes_the_toast(cx: &mut TestAppContext) {
    let clicks = Rc::new(Cell::new(0));
    let (ext, window, mut visual) = open_over_focused_card(cx);
    show_toast(
        &ext,
        window,
        cx,
        Toast::new(ToastKind::Error, "failed").action("Retry", {
            let clicks = clicks.clone();
            move |_, _| clicks.set(clicks.get() + 1)
        }),
    );
    draw(window, cx);
    click(&mut visual, "TOAST-ACTION");
    draw(window, cx);
    assert_eq!(clicks.get(), 1, "the handler ran once");
    assert!(!has_toast(&mut visual), "the button closed the toast");
    assert_eq!(focused(&mut visual).as_deref(), Some("a"));
}

#[gpui::test]
fn a_middle_click_closes_the_toast(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_over_focused_card(cx);
    show_toast(&ext, window, cx, Toast::new(ToastKind::Info, "middle"));
    draw(window, cx);
    let toast = bounds_of(&mut visual, "TOAST");
    visual.simulate_mouse_down(
        toast.center(),
        gpui::MouseButton::Middle,
        gpui::Modifiers::default(),
    );
    visual.simulate_mouse_up(
        toast.center(),
        gpui::MouseButton::Middle,
        gpui::Modifiers::default(),
    );
    draw(window, cx);
    assert!(!has_toast(&mut visual), "a middle click closed the toast");
    assert_eq!(visual.debug_bounds("TOAST"), None);
    assert_eq!(focused(&mut visual).as_deref(), Some("a"));
}

#[gpui::test]
fn a_click_on_the_toast_does_not_reach_below_and_a_click_beside_does(cx: &mut TestAppContext) {
    let under = Rc::new(Cell::new(0));
    let beside = Rc::new(Cell::new(0));
    let (ext, window) = open_app(cx, {
        let under = under.clone();
        let beside = beside.clone();
        move |cx, ext| {
            register_buttons(ext, cx, under, beside);
            ext.place_root(cx, "root", "tour.buttons");
        }
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    show_toast(&ext, window, cx, Toast::new(ToastKind::Info, "cover"));
    draw(window, cx);
    advance(cx, ENTRY_SETTLED);
    draw(window, cx);
    let toast = bounds_of(&mut visual, "TOAST");
    let below = bounds_of(&mut visual, "BUTTON-under");
    assert!(
        toast.contains(&below.center()),
        "the button sits under the toast"
    );
    visual.simulate_click(toast.center(), gpui::Modifiers::default());
    draw(window, cx);
    visual.simulate_click(below.center(), gpui::Modifiers::default());
    draw(window, cx);
    assert_eq!(
        under.get(),
        0,
        "a click on the toast does not reach the button under it"
    );
    assert_eq!(beside.get(), 0);
    assert!(
        has_toast(&mut visual),
        "a left click does not close the toast"
    );
    let off = bounds_of(&mut visual, "BUTTON-beside");
    assert!(
        !toast.contains(&off.center()),
        "the button sits beside the toast"
    );
    click(&mut visual, "BUTTON-beside");
    draw(window, cx);
    assert_eq!(
        beside.get(),
        1,
        "a click beside the toast reaches the card's button"
    );
}

#[gpui::test]
fn hide_toast_closes_it_and_without_one_nothing_changes(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_over_focused_card(cx);
    hide_toast(&ext, window, cx);
    draw(window, cx);
    assert!(!has_toast(&mut visual));
    assert_eq!(visual.debug_bounds("TOAST"), None);
    assert_eq!(
        focused(&mut visual).as_deref(),
        Some("a"),
        "hide_toast with no toast changes nothing"
    );
    show_toast(&ext, window, cx, Toast::new(ToastKind::Warning, "hide"));
    draw(window, cx);
    assert!(has_toast(&mut visual));
    hide_toast(&ext, window, cx);
    draw(window, cx);
    assert!(!has_toast(&mut visual), "hide_toast closed the toast");
    assert_eq!(visual.debug_bounds("TOAST"), None);
    assert_eq!(focused(&mut visual).as_deref(), Some("a"));
}

// The localized message callback runs as the toast is drawn. Recording each
// distinct message in a frame also detects two different toasts drawn together.
#[derive(Default, Clone)]
struct DrawnToasts(Rc<RefCell<BTreeSet<String>>>);

impl DrawnToasts {
    fn toast(&self, text: impl Into<String>) -> Toast {
        let text = text.into();
        let drawn = self.clone();
        Toast::localized(ToastKind::Info, move |_| {
            drawn.0.borrow_mut().insert(text.clone());
            text.clone().into()
        })
    }

    fn assert_visible(
        &self,
        window: gpui::WindowHandle<yard_shell::Shell>,
        cx: &mut TestAppContext,
        visual: &mut gpui::VisualTestContext,
        expected: Option<&str>,
    ) {
        self.0.borrow_mut().clear();
        draw(window, cx);
        let drawn = self.0.borrow();
        assert_eq!(
            drawn.iter().map(String::as_str).collect::<Vec<_>>(),
            expected.into_iter().collect::<Vec<_>>()
        );
        assert_eq!(has_toast(visual), expected.is_some());
    }
}

fn activate(window: gpui::WindowHandle<yard_shell::Shell>, cx: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn a_burst_keeps_its_order_and_each_toast_gets_ten_seconds_when_shown(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_over_focused_card(cx);
    let drawn = DrawnToasts::default();
    for text in ["first", "second", "third"] {
        show_toast(&ext, window, cx, drawn.toast(text));
    }
    for text in ["first", "second", "third"] {
        drawn.assert_visible(window, cx, &mut visual, Some(text));
        assert_eq!(focused(&mut visual).as_deref(), Some("a"));
        let tick = Duration::from_millis(1);
        advance(cx, TOAST_LIFETIME - tick);
        drawn.assert_visible(window, cx, &mut visual, Some(text));
        advance(cx, tick);
    }
    drawn.assert_visible(window, cx, &mut visual, None);
}

#[gpui::test]
fn the_initial_toast_gets_ten_seconds_from_its_first_frame(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_over_focused_card(cx);
    let drawn = DrawnToasts::default();
    visual.update(|window, cx| {
        ext.show_toast(drawn.toast("first"), window, cx);
        // Age the toast without yielding to the renderer.
        cx.background_executor()
            .advance_clock(Duration::from_secs(5));
        assert!(
            drawn.0.borrow().is_empty(),
            "no frame drew the toast during the stall"
        );
    });
    drawn.assert_visible(window, cx, &mut visual, Some("first"));
    advance(cx, TOAST_LIFETIME - Duration::from_millis(1));
    drawn.assert_visible(window, cx, &mut visual, Some("first"));
    advance(cx, Duration::from_millis(1));
    drawn.assert_visible(window, cx, &mut visual, None);
}

#[gpui::test]
fn a_queued_successor_gets_ten_seconds_from_its_first_frame(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_over_focused_card(cx);
    let drawn = DrawnToasts::default();
    for text in ["first", "second"] {
        show_toast(&ext, window, cx, drawn.toast(text));
    }
    drawn.assert_visible(window, cx, &mut visual, Some("first"));
    visual.update(|window, cx| {
        ext.hide_toast(window, cx);
        cx.background_executor()
            .advance_clock(Duration::from_secs(5));
        assert!(
            !drawn.0.borrow().contains("second"),
            "no frame drew the successor during the stall"
        );
    });
    drawn.assert_visible(window, cx, &mut visual, Some("second"));
    advance(cx, TOAST_LIFETIME - Duration::from_millis(1));
    drawn.assert_visible(window, cx, &mut visual, Some("second"));
    advance(cx, Duration::from_millis(1));
    drawn.assert_visible(window, cx, &mut visual, None);
}

#[gpui::test]
fn early_dismissals_promote_one_toast_and_the_old_deadline_is_harmless(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_over_focused_card(cx);
    let drawn = DrawnToasts::default();
    for method in ["close", "middle", "hide"] {
        for text in ["first", "second", "third"] {
            show_toast(&ext, window, cx, drawn.toast(text));
        }
        drawn.assert_visible(window, cx, &mut visual, Some("first"));
        advance(cx, Duration::from_secs(5));
        drawn.assert_visible(window, cx, &mut visual, Some("first"));
        match method {
            "close" => click(&mut visual, "TOAST-DISMISS"),
            "middle" => {
                let point = bounds_of(&mut visual, "TOAST").center();
                visual.simulate_mouse_down(point, gpui::MouseButton::Middle, Default::default());
                visual.simulate_mouse_up(point, gpui::MouseButton::Middle, Default::default());
            }
            "hide" => hide_toast(&ext, window, cx),
            _ => unreachable!(),
        }
        drawn.assert_visible(window, cx, &mut visual, Some("second"));
        visual.simulate_mouse_move(
            gpui::point(gpui::px(10.), gpui::px(10.)),
            None,
            Default::default(),
        );
        advance(cx, Duration::from_secs(5));
        drawn.assert_visible(window, cx, &mut visual, Some("second"));
        advance(cx, Duration::from_secs(5));
        drawn.assert_visible(window, cx, &mut visual, Some("third"));
        hide_toast(&ext, window, cx);
        drawn.assert_visible(window, cx, &mut visual, None);
    }
}

#[gpui::test]
fn the_queue_keeps_the_visible_toast_and_the_newest_twenty_waiting(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_over_focused_card(cx);
    let drawn = DrawnToasts::default();
    for index in 0..25 {
        show_toast(&ext, window, cx, drawn.toast(index.to_string()));
    }
    for index in std::iter::once(0).chain(5..25) {
        drawn.assert_visible(window, cx, &mut visual, Some(&index.to_string()));
        hide_toast(&ext, window, cx);
    }
    drawn.assert_visible(window, cx, &mut visual, None);
}

#[gpui::test]
fn dismissing_in_one_window_never_advances_the_other_queue(cx: &mut TestAppContext) {
    let (ext, first, mut first_visual) = open_over_focused_card(cx);
    let second = {
        let __yard_open = cx.update(|cx| cx.open_window(Default::default(), yard_shell::new_shell));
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
    let mut second_visual = gpui::VisualTestContext::from_window(second.into(), cx);
    let drawn = DrawnToasts::default();
    for (window, texts) in [(first, ["a1", "a2"]), (second, ["b1", "b2"])] {
        for text in texts {
            show_toast(&ext, window, cx, drawn.toast(text));
        }
    }
    drawn.assert_visible(first, cx, &mut first_visual, Some("a1"));
    drawn.assert_visible(second, cx, &mut second_visual, Some("b1"));
    hide_toast(&ext, first, cx);
    drawn.assert_visible(first, cx, &mut first_visual, Some("a2"));
    drawn.assert_visible(second, cx, &mut second_visual, Some("b1"));
    hide_toast(&ext, second, cx);
    drawn.assert_visible(second, cx, &mut second_visual, Some("b2"));
    drawn.assert_visible(first, cx, &mut first_visual, Some("a2"));
}

#[gpui::test]
fn with_no_toast_the_layer_takes_no_room_and_blocks_nothing(cx: &mut TestAppContext) {
    let beside = Rc::new(Cell::new(0));
    let (_ext, window) = open_app(cx, {
        let beside = beside.clone();
        move |cx, ext| {
            register_buttons(ext, cx, Rc::new(Cell::new(0)), beside);
            ext.place_root(cx, "root", "tour.buttons");
        }
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    assert_eq!(
        node_bounds(&mut visual, "root"),
        Some(body_frame()),
        "the root fills the body: the layer took no room"
    );
    assert!(!has_toast(&mut visual));
    click(&mut visual, "BUTTON-beside");
    draw(window, cx);
    assert_eq!(beside.get(), 1, "the click reached the button");
    click(&mut visual, "BUTTON-beside");
    draw(window, cx);
    assert_eq!(beside.get(), 2, "each click reaches the button");
}

#[gpui::test]
fn a_modal_over_a_toast_closes_on_a_click_and_the_toast_stays(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_over_focused_card(cx);
    show_toast(&ext, window, cx, Toast::new(ToastKind::Info, "under modal"));
    draw(window, cx);
    advance(cx, ENTRY_SETTLED);
    draw(window, cx);
    show_modal::<TestModal>(&ext, window, cx, |_, cx| TestModal::new(cx));
    draw(window, cx);
    assert!(
        has_modal(&mut visual) && has_toast(&mut visual),
        "a modal over a shown toast"
    );
    let toast = bounds_of(&mut visual, "TOAST");
    let modal = bounds_of(&mut visual, "MODAL-TEST");
    assert!(
        !modal.contains(&toast.center()),
        "the click point sits outside the modal"
    );
    visual.simulate_click(toast.center(), gpui::Modifiers::default());
    draw(window, cx);
    assert!(
        !has_modal(&mut visual),
        "a click where the toast is closed the modal"
    );
    assert!(has_toast(&mut visual), "the click did not reach the toast");
    bounds_of(&mut visual, "TOAST");
}

#[gpui::test]
fn focus_toast_shortcut_keeps_focus_in_the_open_modal(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_over_focused_card(cx);
    cx.update(|cx| {
        cx.bind_keys([gpui::KeyBinding::new(
            "f8",
            yard_shell::FocusToast,
            Some("Shell"),
        )]);
    });
    show_toast(&ext, window, cx, Toast::new(ToastKind::Info, "Under modal"));
    draw(window, cx);
    let previous_focus = visual.update(|window, cx| window.focused(cx).unwrap());
    show_modal::<TestModal>(&ext, window, cx, |_, cx| TestModal::new(cx));
    draw(window, cx);
    let modal_focus = visual.update(|window, cx| window.focused(cx).unwrap());
    assert_ne!(modal_focus, previous_focus);
    assert!(has_modal(&mut visual) && has_toast(&mut visual));

    visual.simulate_keystrokes("f8");
    draw(window, cx);
    assert!(
        visual.update(|window, _| modal_focus.is_focused(window)),
        "Focus Toast leaves focus in the modal"
    );
    visual.simulate_keystrokes("escape");
    draw(window, cx);
    assert!(!has_modal(&mut visual), "Escape still dismisses the modal");
    assert!(has_toast(&mut visual), "Escape did not dismiss the toast");
    assert!(visual.update(|window, _| previous_focus.is_focused(window)));
}

fn focus_toast(visual: &mut gpui::VisualTestContext) -> gpui::FocusHandle {
    visual.update(|window, cx| {
        let action = window
            .available_actions(cx)
            .into_iter()
            .find(|action| action.name().rsplit("::").next() == Some("FocusToast"))
            .expect("Focus Toast is available to the command palette");
        assert!(window.bindings_for_action(action.as_ref()).is_empty());
        window.dispatch_action(action, cx);
    });
    visual.update(|window, cx| window.focused(cx).expect("toast control has focus"))
}

#[gpui::test]
fn focus_toast_tabs_between_controls_and_escape_promotes_and_restores_focus(
    cx: &mut TestAppContext,
) {
    let (ext, window, mut visual) = open_over_focused_card(cx);
    let drawn = DrawnToasts::default();
    let runs = Rc::new(Cell::new(0));
    let count = runs.clone();
    show_toast(
        &ext,
        window,
        cx,
        drawn
            .toast("first")
            .action("Retry", move |_, _| count.set(count.get() + 1)),
    );
    show_toast(&ext, window, cx, drawn.toast("second"));
    drawn.assert_visible(window, cx, &mut visual, Some("first"));
    visual.simulate_keystrokes("escape");
    drawn.assert_visible(window, cx, &mut visual, Some("first"));
    let action_focus = focus_toast(&mut visual);
    assert_ne!(focused(&mut visual).as_deref(), Some("a"));
    draw(window, cx);
    visual.simulate_keystrokes("tab");
    let close_focus = visual.update(|window, cx| window.focused(cx).unwrap());
    assert!(close_focus != action_focus);
    visual.simulate_keystrokes("shift-tab");
    assert!(visual.update(|window, _| action_focus.is_focused(window)));
    visual.simulate_keystrokes("tab enter");
    drawn.assert_visible(window, cx, &mut visual, Some("second"));
    assert_eq!(runs.get(), 0, "Enter on close did not invoke the action");
    assert_eq!(focused(&mut visual).as_deref(), Some("a"));
    show_toast(&ext, window, cx, drawn.toast("third"));
    focus_toast(&mut visual);
    assert_ne!(focused(&mut visual).as_deref(), Some("a"));
    draw(window, cx);
    visual.simulate_keystrokes("escape");
    drawn.assert_visible(window, cx, &mut visual, Some("third"));
    assert_eq!(focused(&mut visual).as_deref(), Some("a"));
    focus_toast(&mut visual);
    draw(window, cx);
    visual.simulate_keystrokes("enter");
    drawn.assert_visible(window, cx, &mut visual, None);
    assert_eq!(focused(&mut visual).as_deref(), Some("a"));
}

#[gpui::test]
fn hover_focus_and_inactivity_hold_the_timer_until_all_clear(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_over_focused_card(cx);
    let other = {
        let __yard_open = cx.update(|cx| cx.open_window(Default::default(), yard_shell::new_shell));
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
    activate(window, cx);
    let prior_focus = visual.update(|window, cx| window.focused(cx).unwrap());
    let drawn = DrawnToasts::default();
    show_toast(&ext, window, cx, drawn.toast("first"));
    drawn.assert_visible(window, cx, &mut visual, Some("first"));
    advance(cx, TOAST_LIFETIME - Duration::from_millis(500));
    drawn.assert_visible(window, cx, &mut visual, Some("first"));
    let center = bounds_of(&mut visual, "TOAST").center();
    visual.simulate_mouse_move(center, None, Default::default());
    advance(cx, TOAST_LIFETIME);
    drawn.assert_visible(window, cx, &mut visual, Some("first"));

    focus_toast(&mut visual);
    activate(other, cx);
    visual.simulate_mouse_move(
        gpui::point(gpui::px(10.), gpui::px(10.)),
        None,
        Default::default(),
    );
    advance(cx, TOAST_LIFETIME);
    drawn.assert_visible(window, cx, &mut visual, Some("first"));

    activate(window, cx);
    advance(cx, TOAST_LIFETIME);
    drawn.assert_visible(window, cx, &mut visual, Some("first"));
    visual.update(|window, cx| prior_focus.focus(window, cx));
    advance(cx, MINIMUM_RESUME - Duration::from_millis(1));
    drawn.assert_visible(window, cx, &mut visual, Some("first"));
    advance(cx, Duration::from_millis(1));
    drawn.assert_visible(window, cx, &mut visual, None);
}

#[gpui::test]
fn an_inactive_window_and_a_toast_promoted_under_the_pointer_pause(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_over_focused_card(cx);
    let other = {
        let __yard_open = cx.update(|cx| cx.open_window(Default::default(), yard_shell::new_shell));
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
    activate(other, cx);
    assert!(!visual.update(|window, _| window.is_window_active()));
    cx.update(|cx| cx.set_reduce_motion(true));
    let drawn = DrawnToasts::default();
    for message in ["toast A", "toast B"] {
        show_toast(&ext, window, cx, drawn.toast(message));
    }
    advance(cx, TOAST_LIFETIME);
    drawn.assert_visible(window, cx, &mut visual, Some("toast A"));
    activate(window, cx);
    advance(cx, ENTRY_SETTLED);
    draw(window, cx);
    let center = bounds_of(&mut visual, "TOAST").center();
    visual.simulate_mouse_move(center, None, Default::default());
    hide_toast(&ext, window, cx);
    drawn.assert_visible(window, cx, &mut visual, Some("toast B"));
    advance(cx, TOAST_LIFETIME);
    drawn.assert_visible(window, cx, &mut visual, Some("toast B"));
    visual.simulate_mouse_move(
        gpui::point(gpui::px(10.), gpui::px(10.)),
        None,
        Default::default(),
    );
    advance(cx, TOAST_LIFETIME - Duration::from_millis(1));
    drawn.assert_visible(window, cx, &mut visual, Some("toast B"));
    advance(cx, Duration::from_millis(1));
    drawn.assert_visible(window, cx, &mut visual, None);
}

#[gpui::test]
fn old_frame_close_action_and_middle_click_cannot_remove_the_next_toast(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_over_focused_card(cx);
    let drawn = DrawnToasts::default();
    let runs = Rc::new(Cell::new(0));
    for (selector, button) in [
        ("TOAST-DISMISS", gpui::MouseButton::Left),
        ("TOAST-ACTION", gpui::MouseButton::Left),
        ("TOAST", gpui::MouseButton::Middle),
    ] {
        let count = runs.clone();
        show_toast(
            &ext,
            window,
            cx,
            drawn
                .toast("old")
                .action("Run", move |_, _| count.set(count.get() + 1)),
        );
        show_toast(&ext, window, cx, drawn.toast("next"));
        drawn.assert_visible(window, cx, &mut visual, Some("old"));
        let position = bounds_of(&mut visual, selector).center();
        visual.update(|window, cx| {
            let down = gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                button,
                position,
                modifiers: Default::default(),
                click_count: 1,
                first_mouse: false,
            });
            // For a button, establish the press before promotion. Middle click
            // dismisses on the press itself, so deliver its press after promotion.
            if button == gpui::MouseButton::Left {
                window.dispatch_event(down.clone(), cx);
            }
            ext.hide_toast(window, cx);
            if button == gpui::MouseButton::Middle {
                window.dispatch_event(down, cx);
            }
            window.dispatch_event(
                gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                    button,
                    position,
                    modifiers: Default::default(),
                    click_count: 1,
                }),
                cx,
            );
        });
        drawn.assert_visible(window, cx, &mut visual, Some("next"));
        assert_eq!(runs.get(), 0);
        hide_toast(&ext, window, cx);
    }
}
