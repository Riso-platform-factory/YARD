use super::*;
use crate::{default_button_layout, parse_button_layout, v_flex};
use gpui::{TestAppContext, Tiling, WindowButtonLayout, div};

const ITEM_WIDTH: f32 = 40.;

struct Bar {
    host: (Platform, Decorations, Option<WindowButtonLayout>),
}

fn item(selector: &'static str) -> impl IntoElement {
    div()
        .debug_selector(move || selector.into())
        .w(px(ITEM_WIDTH))
        .h_4()
}

impl gpui::Render for Bar {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let mut bar = TitleBar::new("title-bar")
            .left(item("LEFT"))
            .center(item("CENTER"))
            .right(item("RIGHT"));
        bar.host = Some(self.host);
        v_flex()
            .debug_selector(|| "BAR".into())
            .w(px(800.))
            .child(bar)
    }
}

fn client() -> Decorations {
    Decorations::Client {
        tiling: Tiling::default(),
    }
}

/// Draws the bar with its window buttons as `host` has them, and checks that
/// the center item stays in the middle and every item in order.
fn assert_center_stays_in_the_middle(
    cx: &mut TestAppContext,
    host: (Platform, Decorations, Option<WindowButtonLayout>),
) {
    cx.update(crate::init);
    let (_, cx) = cx.add_window_view(|_, _| Bar { host });
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let bar = cx.debug_bounds("BAR").expect("the bar is drawn");
    let left = cx.debug_bounds("LEFT").expect("the left item is drawn");
    let center = cx.debug_bounds("CENTER").expect("the center item is drawn");
    let right = cx.debug_bounds("RIGHT").expect("the right item is drawn");
    let offset = (center.center().x - bar.center().x).abs();
    assert!(
        offset < px(0.5),
        "{host:?}: {center:?} is {offset:?} off the middle of {bar:?}"
    );
    assert!(
        left.right() <= center.left() && center.right() <= right.left(),
        "{host:?}: {left:?} {center:?} {right:?}"
    );
}

#[gpui::test]
fn the_center_stays_in_the_middle_beside_the_windows_buttons(cx: &mut TestAppContext) {
    assert_center_stays_in_the_middle(cx, (Platform::Windows, Decorations::Server, None));
}

#[gpui::test]
fn the_center_stays_in_the_middle_beside_linux_buttons_on_the_right(cx: &mut TestAppContext) {
    assert_center_stays_in_the_middle(
        cx,
        (Platform::Linux, client(), Some(default_button_layout())),
    );
}

#[gpui::test]
fn the_center_stays_in_the_middle_beside_linux_buttons_on_the_left(cx: &mut TestAppContext) {
    assert_center_stays_in_the_middle(
        cx,
        (
            Platform::Linux,
            client(),
            parse_button_layout("close,minimize,maximize:"),
        ),
    );
}

#[gpui::test]
fn the_center_stays_in_the_middle_beside_linux_buttons_on_both_sides(cx: &mut TestAppContext) {
    assert_center_stays_in_the_middle(
        cx,
        (
            Platform::Linux,
            client(),
            parse_button_layout("close:minimize,maximize"),
        ),
    );
}

#[gpui::test]
fn the_center_stays_in_the_middle_without_buttons(cx: &mut TestAppContext) {
    assert_center_stays_in_the_middle(cx, (Platform::Mac, Decorations::Server, None));
}

struct PrefixBar {
    width: Pixels,
    prefix_width: Pixels,
    center_width: Pixels,
    host: (Platform, Decorations, Option<WindowButtonLayout>),
}

impl gpui::Render for PrefixBar {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let prefix = div()
            .debug_selector(|| "PREFIX".into())
            .flex_none()
            .w(self.prefix_width)
            .h_4();
        let center = div()
            .debug_selector(|| "CENTER".into())
            .flex_none()
            .w(self.center_width)
            .h_4();
        let mut bar = TitleBar::new("prefix-title-bar")
            .window_groups([Pixels::ZERO; 2], false)
            .left_prefix(prefix, |_, _, _| {})
            .left(item("LEFT"))
            .center(center)
            .right(item("RIGHT"));
        bar.host = Some(self.host);
        v_flex()
            .debug_selector(|| "BAR".into())
            .w(self.width)
            .child(bar)
    }
}

#[gpui::test]
fn left_prefix_sits_after_linux_left_caption_buttons_and_before_left_items(
    cx: &mut TestAppContext,
) {
    cx.update(crate::init);
    let layout = parse_button_layout("close,minimize,maximize:").expect("valid button layout");
    let (_, cx) = cx.add_window_view(|_, _| PrefixBar {
        width: px(800.),
        prefix_width: px(80.),
        center_width: px(40.),
        host: (Platform::Linux, client(), Some(layout)),
    });
    let left_caption = cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        linux_button_width(&layout.left, window.window_controls(), window.rem_size())
    });
    assert!(
        left_caption > px(0.),
        "Linux left-side caption layout must have a non-zero width"
    );

    let bar = cx.debug_bounds("BAR").expect("bar is drawn");
    let prefix = cx.debug_bounds("PREFIX").expect("left prefix is drawn");
    let left = cx.debug_bounds("LEFT").expect("left item is drawn");
    assert!(
        prefix.left() >= bar.left() + left_caption,
        "left prefix {prefix:?} overlapped Linux left caption buttons ({left_caption:?})"
    );
    assert!(
        prefix.right() <= left.left(),
        "left prefix {prefix:?} must sit before left item {left:?}"
    );
}

#[gpui::test]
fn left_prefix_stays_before_windows_right_caption_buttons(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (_, cx) = cx.add_window_view(|_, _| PrefixBar {
        width: px(800.),
        prefix_width: px(80.),
        center_width: px(40.),
        host: (Platform::Windows, Decorations::Server, None),
    });
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    assert!(
        WINDOWS_BUTTONS_WIDTH > px(0.),
        "Windows right-side caption layout must have a non-zero width"
    );

    let bar = cx.debug_bounds("BAR").expect("bar is drawn");
    let prefix = cx.debug_bounds("PREFIX").expect("left prefix is drawn");
    let left = cx.debug_bounds("LEFT").expect("left item is drawn");
    let right = cx.debug_bounds("RIGHT").expect("right item is drawn");
    assert!(
        prefix.right() <= left.left(),
        "left prefix {prefix:?} must sit before left item {left:?}"
    );
    assert!(
        prefix.right() <= bar.right() - WINDOWS_BUTTONS_WIDTH,
        "left prefix {prefix:?} overlapped Windows right caption buttons ({WINDOWS_BUTTONS_WIDTH:?})"
    );
    assert!(
        right.right() <= bar.right() - WINDOWS_BUTTONS_WIDTH,
        "right item {right:?} overlapped Windows right caption buttons ({WINDOWS_BUTTONS_WIDTH:?})"
    );
}

#[gpui::test]
fn oversized_center_does_not_clip_left_prefix_beside_caption_buttons(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let linux_left = parse_button_layout("close,minimize,maximize:").expect("valid button layout");
    for (name, host) in [
        (
            "linux-left-buttons",
            (Platform::Linux, client(), Some(linux_left)),
        ),
        (
            "windows-right-buttons",
            (Platform::Windows, Decorations::Server, None),
        ),
    ] {
        let (_, cx) = cx.add_window_view(|_, _| PrefixBar {
            width: px(320.),
            prefix_width: px(28.),
            center_width: px(600.),
            host,
        });
        let (left_caption, right_caption) = cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let left = if host.0 == Platform::Linux {
                linux_button_width(
                    &linux_left.left,
                    window.window_controls(),
                    window.rem_size(),
                )
            } else {
                Pixels::ZERO
            };
            let right = if host.0 == Platform::Windows {
                WINDOWS_BUTTONS_WIDTH
            } else {
                Pixels::ZERO
            };
            (left, right)
        });
        let bar = cx.debug_bounds("BAR").expect("bar is drawn");
        let title_left = cx
            .debug_bounds("yard-title-left")
            .expect("title left group is drawn");
        let prefix = cx.debug_bounds("PREFIX").expect("left prefix is drawn");
        assert_eq!(
            prefix.size.width,
            px(28.),
            "{name}: compact prefix lost its width"
        );
        assert!(
            prefix.left() >= bar.left() + left_caption,
            "{name}: prefix {prefix:?} overlapped left caption clearance {left_caption:?}"
        );
        assert!(
            prefix.right() <= bar.right() - right_caption,
            "{name}: prefix {prefix:?} overlapped right caption clearance {right_caption:?}"
        );
        assert!(
            prefix.right() <= title_left.right(),
            "{name}: oversized center clipped prefix {prefix:?} outside yard-title-left {title_left:?}"
        );
    }
}
