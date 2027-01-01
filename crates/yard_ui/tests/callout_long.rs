#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;
use gpui::{
    Bounds, ClipboardItem, Context, InteractiveElement, IntoElement, ParentElement, Pixels, Render,
    Role, ScrollDelta, ScrollEvent, Styled, TestAppContext, TouchPhase, VisualTestContext, Window,
    accesskit::{Action, Live, Node, TreeUpdate},
    div, point, px, size,
};
use std::{cell::Cell, rc::Rc};
use yard_ui::Button;
use yard_ui::feedback::{Callout, Severity};

fn forty_lines() -> String {
    (1..=40)
        .map(|i| format!("Line {i}: details about the failure"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn bounds_of(visual: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"))
}

fn near(actual: Pixels, expected: f32, tol: f32, label: &str) {
    assert!(
        (f32::from(actual) - expected).abs() <= tol,
        "{label}: got {actual:?}, expected {expected}px (tol {tol}px)"
    );
}

fn contains_bounds(outer: Bounds<Pixels>, inner: Bounds<Pixels>, tol: f32) -> bool {
    let t = px(tol);
    inner.left() >= outer.left() - t
        && inner.right() <= outer.right() + t
        && inner.top() >= outer.top() - t
        && inner.bottom() <= outer.bottom() + t
}

fn draw(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        window.set_rem_size(px(16.));
        window.refresh();
        window.draw(cx).clear(cx);
    });
    visual.run_until_parked();
}

fn open(cx: &mut TestAppContext, view: impl Render + 'static) -> VisualTestContext {
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
        yard_ui::init(cx);
    });
    let window = cx.open_window(size(px(800.), px(600.)), |_, _| view);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    draw(&mut visual);
    visual
}

fn snapshot(visual: &mut VisualTestContext) -> TreeUpdate {
    a11y::draw_tree(visual)
}

fn named<'a>(tree: &'a TreeUpdate, label: &str) -> &'a Node {
    &tree
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some(label))
        .unwrap_or_else(|| panic!("missing accessible node {label:?}"))
        .1
}

struct PlainCallout;

impl Render for PlainCallout {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(px(680.)).child(
            Callout::new("plain", Severity::Info, "Title")
                .body("Short body.")
                .action(Button::new("retry", "Retry").on_click(|_, _| {}))
                .on_dismiss(|_, _| {}),
        )
    }
}

#[gpui::test]
fn callout_without_new_options_keeps_present_bounds_and_nodes(cx: &mut TestAppContext) {
    // Baseline measured on the untouched codebase before c5-toasts:
    // 800x600 window, w=680px, rem_size=16px, locale="en".
    let mut visual = open(cx, PlainCallout);

    let surface = bounds_of(&mut visual, "plain/surface");
    let body = bounds_of(&mut visual, "plain/body");
    let action = bounds_of(&mut visual, "plain/action");
    let dismiss = bounds_of(&mut visual, "plain/dismiss");

    near(surface.origin.x, 0., 0.5, "plain surface x");
    near(surface.origin.y, 0., 0.5, "plain surface y");
    near(surface.size.width, 680., 0.5, "plain surface width");
    near(surface.size.height, 93., 0.5, "plain surface height");
    near(body.origin.x, 28., 0.5, "plain body x");
    near(body.origin.y, 35.5, 0.5, "plain body y");
    near(body.size.width, 644., 0.5, "plain body width");
    near(body.size.height, 19.5, 0.5, "plain body height");
    near(action.origin.x, 8., 0.5, "plain action x");
    near(action.origin.y, 63., 0.5, "plain action y");
    near(action.size.width, 50., 0.5, "plain action width");
    near(action.size.height, 22., 0.5, "plain action height");
    near(dismiss.origin.x, 66., 0.5, "plain dismiss x");
    near(dismiss.origin.y, 63., 0.5, "plain dismiss y");
    near(dismiss.size.width, 24., 0.5, "plain dismiss width");
    near(dismiss.size.height, 22., 0.5, "plain dismiss height");
    assert_eq!(visual.debug_bounds("plain/copy"), None);

    let tree = snapshot(&mut visual);
    let group = named(&tree, "Title");
    assert_eq!(group.role(), Role::Group);
    assert_eq!(group.description(), Some("Short body."));
    assert_eq!(group.live().unwrap_or(Live::Off), Live::Off);
    for label in ["Retry", "Dismiss"] {
        let button = named(&tree, label);
        assert_eq!(button.role(), Role::Button);
        assert!(button.supports_action(Action::Click));
    }
    assert!(
        tree.nodes
            .iter()
            .all(|(_, node)| node.label() != Some("Copy message"))
    );
}

struct LongCalloutView {
    body: String,
    actions: Rc<Cell<usize>>,
    dismissals: Rc<Cell<usize>>,
    parent_scrolls: Rc<Cell<usize>>,
}

impl Render for LongCalloutView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let actions = self.actions.clone();
        let dismissals = self.dismissals.clone();
        let parent_scrolls = self.parent_scrolls.clone();
        div()
            .id("callout-scroll-parent")
            .w(px(680.))
            .h(px(600.))
            .flex()
            .flex_col()
            .on_scroll(move |_, _, _| {
                parent_scrolls.set(parent_scrolls.get() + 1);
            })
            .child(Callout::new("single", Severity::Info, "One line").body("Line 1"))
            .child(
                Callout::new("long", Severity::Error, "Many lines")
                    .body(self.body.clone())
                    .body_max_lines(4)
                    .action(
                        Button::new("retry", "Retry")
                            .on_click(move |_, _| actions.set(actions.get() + 1)),
                    )
                    .on_dismiss(move |_, _| dismissals.set(dismissals.get() + 1)),
            )
    }
}

#[gpui::test]
fn body_max_lines_clips_to_four_lines_scrolls_and_keeps_controls_visible(cx: &mut TestAppContext) {
    let actions = Rc::new(Cell::new(0));
    let dismissals = Rc::new(Cell::new(0));
    let parent_scrolls = Rc::new(Cell::new(0));
    let mut visual = open(
        cx,
        LongCalloutView {
            body: forty_lines(),
            actions: actions.clone(),
            dismissals: dismissals.clone(),
            parent_scrolls: parent_scrolls.clone(),
        },
    );

    let one_line = bounds_of(&mut visual, "single/body").size.height;
    let body = bounds_of(&mut visual, "long/body");
    let surface = bounds_of(&mut visual, "long/surface");
    let action = bounds_of(&mut visual, "long/action");
    let dismiss = bounds_of(&mut visual, "long/dismiss");
    let window_bounds = Bounds::new(point(px(0.), px(0.)), size(px(800.), px(600.)));

    let expected_four = f32::from(one_line) * 4.;
    near(
        body.size.height,
        expected_four,
        f32::from(one_line) * 0.5 + 1.,
        "body_max_lines(4) viewport height",
    );
    assert!(contains_bounds(surface, action, 0.5));
    assert!(contains_bounds(surface, dismiss, 0.5));
    assert!(contains_bounds(window_bounds, action, 0.5));
    assert!(contains_bounds(window_bounds, dismiss, 0.5));
    assert!(action.top() >= body.bottom() - px(0.5));

    // Positive control: wheel outside the capped body reaches the parent.
    let single_body = bounds_of(&mut visual, "single/body");
    visual.simulate_event(ScrollEvent {
        position: single_body.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-120.))),
        touch_phase: TouchPhase::Moved,
        ..ScrollEvent::default()
    });
    draw(&mut visual);
    assert_eq!(parent_scrolls.get(), 1);

    // Wheel over the capped body scrolls inside and does not reach the parent.
    visual.simulate_event(ScrollEvent {
        position: body.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-120.))),
        touch_phase: TouchPhase::Moved,
        ..ScrollEvent::default()
    });
    draw(&mut visual);
    assert_eq!(
        parent_scrolls.get(),
        1,
        "wheel over body_max_lines viewport must scroll it instead of parent"
    );

    visual.simulate_click(action.center(), Default::default());
    visual.simulate_click(dismiss.center(), Default::default());
    draw(&mut visual);
    assert_eq!(actions.get(), 1);
    assert_eq!(dismissals.get(), 1);
}

struct CopyableCallouts {
    title: &'static str,
    body: &'static str,
    actions: Rc<Cell<usize>>,
    dismissals: Rc<Cell<usize>>,
}

impl Render for CopyableCallouts {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let actions = self.actions.clone();
        let dismissals = self.dismissals.clone();
        div()
            .w(px(680.))
            .flex()
            .flex_col()
            .child(
                Callout::new("with_controls", Severity::Error, self.title)
                    .body(self.body)
                    .copyable()
                    .action(
                        Button::new("retry", "Retry")
                            .on_click(move |_, _| actions.set(actions.get() + 1)),
                    )
                    .on_dismiss(move |_, _| dismissals.set(dismissals.get() + 1)),
            )
            .child(
                Callout::new("solo", Severity::Warning, self.title)
                    .body(self.body)
                    .copyable(),
            )
    }
}

#[gpui::test]
fn copyable_copies_title_and_body_without_running_action_or_dismiss(cx: &mut TestAppContext) {
    let title = "Sync failed";
    let body = "Connection refused by remote host.";
    let actions = Rc::new(Cell::new(0));
    let dismissals = Rc::new(Cell::new(0));
    let mut visual = open(
        cx,
        CopyableCallouts {
            title,
            body,
            actions: actions.clone(),
            dismissals: dismissals.clone(),
        },
    );

    visual.update(|_, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
    });
    let copy_with = bounds_of(&mut visual, "with_controls/copy");
    visual.simulate_click(copy_with.center(), Default::default());
    draw(&mut visual);
    let copied = cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .expect("clipboard text after copy");
    assert!(
        copied.contains(title) && copied.contains(body),
        "copied text must include title and body: {copied:?}"
    );
    assert_eq!(actions.get(), 0, "Copy must not run the callout action");
    assert_eq!(dismissals.get(), 0, "Copy must not dismiss the callout");

    // Copyable callout with no action and no close button still draws and copies.
    assert_eq!(visual.debug_bounds("solo/action"), None);
    assert_eq!(visual.debug_bounds("solo/dismiss"), None);
    visual.update(|_, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
    });
    let copy_solo = bounds_of(&mut visual, "solo/copy");
    visual.simulate_click(copy_solo.center(), Default::default());
    draw(&mut visual);
    let copied_solo = cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .expect("clipboard text after solo copy");
    assert!(
        copied_solo.contains(title) && copied_solo.contains(body),
        "solo copied text must include title and body: {copied_solo:?}"
    );
}

struct AnnouncedLongCallouts(String);

impl Render for AnnouncedLongCallouts {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(680.))
            .flex()
            .flex_col()
            .child(
                Callout::new("polite", Severity::Warning, "Delayed")
                    .body(self.0.clone())
                    .body_max_lines(4)
                    .copyable()
                    .announce_politely(),
            )
            .child(
                Callout::new("urgent", Severity::Error, "Failed")
                    .body(self.0.clone())
                    .body_max_lines(4)
                    .copyable()
                    .announce_urgently(),
            )
    }
}

#[gpui::test]
fn announced_callout_with_body_max_lines_keeps_whole_live_text(cx: &mut TestAppContext) {
    let body = forty_lines();
    let mut visual = open(cx, AnnouncedLongCallouts(body.clone()));
    let tree = snapshot(&mut visual);

    for (mode, role, title) in [
        (Live::Polite, Role::Status, "Delayed"),
        (Live::Assertive, Role::Alert, "Failed"),
    ] {
        let expected = format!("{title}. {body}");
        let node = tree
            .nodes
            .iter()
            .find(|(_, node)| node.live() == Some(mode))
            .map(|(_, node)| node)
            .unwrap_or_else(|| panic!("missing {mode:?} live node"));
        assert_eq!(node.role(), role);
        assert_eq!(node.label(), Some(expected.as_str()));
        assert_eq!(node.value(), Some(expected.as_str()));
    }
}

struct WheelCallouts {
    short_body: &'static str,
    long_body: String,
    parent_scrolls: Rc<Cell<usize>>,
}

impl Render for WheelCallouts {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let parent_scrolls = self.parent_scrolls.clone();
        div()
            .id("callout-wheel-parent")
            .w(px(680.))
            .h(px(600.))
            .flex()
            .flex_col()
            .on_scroll(move |_, _, _| {
                parent_scrolls.set(parent_scrolls.get() + 1);
            })
            .child(
                Callout::new("short", Severity::Info, "Short")
                    .body(self.short_body)
                    .body_max_lines(4),
            )
            .child(
                Callout::new("long", Severity::Error, "Long")
                    .body(self.long_body.clone())
                    .body_max_lines(4),
            )
    }
}

fn wheel(visual: &mut VisualTestContext, position: gpui::Point<Pixels>, delta_y: f32) {
    visual.simulate_event(ScrollEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(0.), px(delta_y))),
        touch_phase: TouchPhase::Moved,
        ..ScrollEvent::default()
    });
    draw(visual);
}

#[gpui::test]
fn body_max_lines_non_overflowing_lets_wheel_scroll_page(cx: &mut TestAppContext) {
    let parent_scrolls = Rc::new(Cell::new(0));
    let mut visual = open(
        cx,
        WheelCallouts {
            short_body: "One short line.",
            long_body: forty_lines(),
            parent_scrolls: parent_scrolls.clone(),
        },
    );

    let short_body = bounds_of(&mut visual, "short/body");
    wheel(&mut visual, short_body.center(), -120.);
    assert_eq!(
        parent_scrolls.get(),
        1,
        "wheel down over a non-overflowing body_max_lines callout must scroll the page"
    );

    wheel(&mut visual, short_body.center(), 120.);
    assert_eq!(
        parent_scrolls.get(),
        2,
        "wheel up over a non-overflowing body_max_lines callout must scroll the page"
    );
}

#[gpui::test]
fn body_max_lines_overflowing_takes_wheel_until_bounds_then_scrolls_page(cx: &mut TestAppContext) {
    let parent_scrolls = Rc::new(Cell::new(0));
    let mut visual = open(
        cx,
        WheelCallouts {
            short_body: "One short line.",
            long_body: forty_lines(),
            parent_scrolls: parent_scrolls.clone(),
        },
    );

    let long_body = bounds_of(&mut visual, "long/body");

    // At the start, scrolling upwards cannot move the body and must scroll the page.
    wheel(&mut visual, long_body.center(), 120.);
    assert_eq!(
        parent_scrolls.get(),
        1,
        "wheel up at the start of an overflowing callout body must scroll the page"
    );

    // Scrolling downwards is consumed by the body until it reaches the end,
    // after which the next step scrolls the page.
    let mut consumed_down = 0usize;
    for _ in 0..100 {
        wheel(&mut visual, long_body.center(), -120.);
        if parent_scrolls.get() > 1 {
            break;
        }
        consumed_down += 1;
    }
    assert!(
        consumed_down >= 2,
        "overflowing callout body must consume downward wheel steps before reaching its end (consumed {consumed_down})"
    );
    assert_eq!(
        parent_scrolls.get(),
        2,
        "wheel down at the end of an overflowing callout body must scroll the page"
    );

    // Scrolling back upwards is consumed until the body returns to its start,
    // after which the next step scrolls the page.
    let mut consumed_up = 0usize;
    for _ in 0..100 {
        wheel(&mut visual, long_body.center(), 120.);
        if parent_scrolls.get() > 2 {
            break;
        }
        consumed_up += 1;
    }
    assert!(
        consumed_up >= 2,
        "overflowing callout body must consume upward wheel steps until returning to its start (consumed {consumed_up})"
    );
    assert_eq!(
        parent_scrolls.get(),
        3,
        "wheel up back at the start of an overflowing callout body must scroll the page"
    );
}

struct ZeroLinesCallouts {
    body: String,
    parent_scrolls: Rc<Cell<usize>>,
}

impl Render for ZeroLinesCallouts {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let parent_scrolls = self.parent_scrolls.clone();
        div()
            .id("callout-zero-parent")
            .w(px(680.))
            .h(px(600.))
            .flex()
            .flex_col()
            .on_scroll(move |_, _, _| {
                parent_scrolls.set(parent_scrolls.get() + 1);
            })
            .child(Callout::new("single", Severity::Info, "Single").body("Line 1"))
            .child(
                Callout::new("one", Severity::Error, "One")
                    .body(self.body.clone())
                    .body_max_lines(1),
            )
            .child(
                Callout::new("zero", Severity::Error, "Zero")
                    .body(self.body.clone())
                    .body_max_lines(0),
            )
    }
}

#[gpui::test]
fn body_max_lines_zero_behaves_as_one_line_and_scrolls_rest(cx: &mut TestAppContext) {
    let parent_scrolls = Rc::new(Cell::new(0));
    let mut visual = open(
        cx,
        ZeroLinesCallouts {
            body: forty_lines(),
            parent_scrolls: parent_scrolls.clone(),
        },
    );

    let single_body = bounds_of(&mut visual, "single/body");
    let one_body = bounds_of(&mut visual, "one/body");
    let zero_body = bounds_of(&mut visual, "zero/body");
    near(
        zero_body.size.height,
        f32::from(single_body.size.height),
        1.,
        "body_max_lines(0) shows one line like an uncapped single-line body",
    );
    near(
        zero_body.size.height,
        f32::from(one_body.size.height),
        0.5,
        "body_max_lines(0) matches body_max_lines(1) height",
    );

    wheel(&mut visual, zero_body.center(), -120.);
    assert_eq!(
        parent_scrolls.get(),
        0,
        "body_max_lines(0) scrolls the remaining lines instead of the page"
    );
}
