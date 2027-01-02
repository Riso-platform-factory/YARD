use super::*;
use crate::{default_button_layout, parse_button_layout, v_flex};
use gpui::{TestAppContext, Tiling, WindowButtonLayout, div};

const ITEM_WIDTH: f32 = 40.;

type CaptionHost = (Platform, Decorations, Option<WindowButtonLayout>);

struct ClaimedPrefixBar {
    host: CaptionHost,
    width: Rc<Cell<Pixels>>,
    selected_width: Pixels,
    collapsed: Rc<Cell<bool>>,
    room: Rc<Cell<Pixels>>,
}

impl gpui::Render for ClaimedPrefixBar {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let collapsed = self.collapsed.clone();
        let room = self.room.clone();
        let prefix = div()
            .debug_selector(|| "CLAIMED-PREFIX".into())
            .flex_none()
            .w(if collapsed.get() { px(28.) } else { px(216.) })
            .h_4();
        let zone = h_flex().size_full().child(
            div()
                .debug_selector(|| "SELECTED-TAB".into())
                .flex_none()
                .w(self.selected_width)
                .h_4(),
        );
        let mut bar = TitleBar::new("claimed-prefix-title-bar")
            .window_groups([Pixels::ZERO; 2])
            .zone(zone)
            .zone_min_width(self.selected_width)
            .left_prefix(prefix, move |available, window, cx| {
                room.set(available);
                // Keep the expanded requirement independent of the current
                // prefix width, just as the application menu does.
                let next = px(216.) > available;
                if collapsed.get() != next {
                    let collapsed = collapsed.clone();
                    window.defer(cx, move |window, _| {
                        collapsed.set(next);
                        window.refresh();
                    });
                }
            });
        bar.host = Some(self.host);
        v_flex().w(self.width.get()).child(bar)
    }
}

fn settle_claimed_prefix(cx: &mut gpui::VisualTestContext) {
    for _ in 0..4 {
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
    }
}

#[gpui::test]
fn claimed_zone_menu_budget_collapses_and_expands_for_each_caption_host(cx: &mut TestAppContext) {
    for host in [
        (Platform::Linux, Decorations::Server, None),
        (Platform::Mac, Decorations::Server, None),
        (Platform::Windows, Decorations::Server, None),
    ] {
        for selected_width in [px(44.), px(86.)] {
            let mut app = cx.new_app();
            app.update(crate::init);
            let width = Rc::new(Cell::new(px(1000.)));
            let collapsed = Rc::new(Cell::new(false));
            let room = Rc::new(Cell::new(Pixels::ZERO));
            let (_, visual) = app.add_window_view(|_, _| ClaimedPrefixBar {
                host,
                width: width.clone(),
                selected_width,
                collapsed: collapsed.clone(),
                room: room.clone(),
            });
            settle_claimed_prefix(visual);
            assert!(!collapsed.get(), "{host:?}: wide menu must expand");
            let chrome = width.get() - room.get() - selected_width;
            // This is the Linux runner's actual caption configuration. Its
            // menus legitimately fit at the former fixed test breakpoints.
            if host.0 == Platform::Linux {
                width.set(if selected_width == px(44.) {
                    px(300.)
                } else {
                    px(320.)
                });
                settle_claimed_prefix(visual);
                assert!(room.get() >= px(216.), "{host:?}: {:?}", room.get());
                assert!(!collapsed.get());
            }
            width.set(px(216.) + selected_width + chrome - px(16.));
            settle_claimed_prefix(visual);
            assert!(room.get() < px(216.), "{host:?}: {:?}", room.get());
            assert!(collapsed.get(), "{host:?}: over-budget menu must collapse");
            assert_eq!(
                visual.debug_bounds("CLAIMED-PREFIX").unwrap().size.width,
                px(28.)
            );
            let tab = visual.debug_bounds("SELECTED-TAB").unwrap();
            let middle = visual.debug_bounds("yard-title-middle").unwrap();
            assert_eq!(tab.size.width, selected_width);
            assert_eq!(
                middle.intersect(&tab),
                tab,
                "{host:?}: selected tab clipped"
            );
            width.set(px(1000.));
            settle_claimed_prefix(visual);
            assert!(room.get() >= px(216.), "{host:?}");
            assert!(!collapsed.get(), "{host:?}: widening must expand again");
            assert_eq!(
                visual.debug_bounds("CLAIMED-PREFIX").unwrap().size.width,
                px(216.)
            );
        }
    }
}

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
            .window_groups([Pixels::ZERO; 2])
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
            .window_groups([Pixels::ZERO; 2])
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

struct HostedBar {
    host: CaptionHost,
    rem_size: Pixels,
}

impl gpui::Render for HostedBar {
    fn render(&mut self, window: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        window.set_rem_size(self.rem_size);
        let mut bar = TitleBar::new("hosted-title-bar").window_groups([Pixels::ZERO; 2]);
        bar.host = Some(self.host);
        v_flex().w(px(800.)).child(
            div()
                .debug_selector(|| "HOSTED-BAR".into())
                .w_full()
                .child(bar),
        )
    }
}

#[gpui::test]
fn windows_caption_buttons_match_title_bar_height_at_large_ui_font(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (_, visual) = cx.add_window_view(|_, _| HostedBar {
        host: (Platform::Windows, Decorations::Server, None),
        rem_size: px(24.),
    });
    let expected_height = px(42.);
    visual.update(|window, cx| {
        window.set_rem_size(px(24.));
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let bar = visual
        .debug_bounds("HOSTED-BAR")
        .expect("title bar is drawn");
    assert_eq!(bar.size.height, expected_height);
    let controls_top = bar.origin.y;
    let controls_right = bar.right();
    for (label, offset_from_right) in [("minimize", 90.), ("maximize", 54.), ("close", 18.)] {
        let pos = point(
            controls_right - px(offset_from_right),
            controls_top + px(38.),
        );
        visual.update(|window, cx| {
            window.simulate_mouse_move(pos, cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let hovered_quad = visual.update(|window, _| {
            let scale = window.scale_factor();
            window
                .painted_quads()
                .into_iter()
                .map(|q| q.bounds.map(|p| px(p.as_f32() / scale)))
                .find(|bounds| bounds.contains(&pos) && bounds.size.width == px(36.))
        });
        let bounds = hovered_quad.unwrap_or_else(|| {
            panic!("{label} caption button did not cover {pos:?} inside {expected_height:?} bar")
        });
        assert_eq!(
            bounds.size.height, expected_height,
            "{label} caption button height must match title bar height"
        );
    }
}

#[gpui::test]
fn inactive_title_bar_uses_inactive_background_on_linux_only(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (active_color, inactive_color) = cx.read(|cx| {
        let colors = cx.theme().colors();
        (
            colors.title_bar_background,
            colors.title_bar_inactive_background,
        )
    });
    assert_ne!(
        active_color, inactive_color,
        "precondition: theme must distinguish active and inactive title bar backgrounds"
    );

    for (platform, expect_inactive) in [
        (Platform::Linux, true),
        (Platform::Mac, false),
        (Platform::Windows, false),
    ] {
        let mut app = cx.new_app();
        app.update(crate::init);
        use gpui::AppContext;
        let open_hosted = |app: &mut TestAppContext, platform: Platform| {
            let slot = Rc::new(std::cell::RefCell::new(None));
            let out = slot.clone();
            let task = app.update(|cx| {
                cx.open_window(gpui::WindowOptions::default(), move |_, cx| {
                    cx.new(|_| HostedBar {
                        host: (platform, client(), Some(default_button_layout())),
                        rem_size: px(16.),
                    })
                })
            });
            app.update(|cx| {
                cx.spawn(async move |_| {
                    *out.borrow_mut() = Some(task.await);
                })
                .detach();
            });
            app.run_until_parked();
            slot.borrow_mut()
                .take()
                .expect("window open task completed")
                .unwrap()
        };
        let first = open_hosted(&mut app, platform);
        // Opening and activating a second window deactivates the first.
        let second = open_hosted(&mut app, platform);
        assert_ne!(first, second);
        let mut visual_first = gpui::VisualTestContext::from_window(first.into(), &app);
        visual_first.update(|window, cx| {
            assert!(
                !window.is_window_active(),
                "{platform:?}: first window must be inactive"
            );
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let bar = visual_first
            .debug_bounds("HOSTED-BAR")
            .expect("inactive title bar is drawn");
        let bar_bg = visual_first.update(|window, _| {
            let scale = window.scale_factor();
            let center = bar.center();
            window
                .painted_quads()
                .into_iter()
                .find(|quad| {
                    let rect = quad.bounds.map(|p| px(p.as_f32() / scale));
                    rect.contains(&center)
                        && (rect.size.width - bar.size.width).abs() <= px(2.)
                        && (rect.size.height - bar.size.height).abs() <= px(2.)
                        && quad.background.as_solid().is_some()
                })
                .and_then(|quad| quad.background.as_solid())
        });
        let expected = if expect_inactive {
            inactive_color
        } else {
            active_color
        };
        assert_eq!(
            bar_bg,
            Some(expected),
            "{platform:?}: inactive title bar background mismatch"
        );

        // When active, every platform uses title_bar_background.
        visual_first.update(|window, _| {
            window.activate_window();
        });
        visual_first.run_until_parked();
        visual_first.update(|window, cx| {
            assert!(window.is_window_active());
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let active_bg = visual_first.update(|window, _| {
            let scale = window.scale_factor();
            let center = bar.center();
            window
                .painted_quads()
                .into_iter()
                .find(|quad| {
                    let rect = quad.bounds.map(|p| px(p.as_f32() / scale));
                    rect.contains(&center)
                        && (rect.size.width - bar.size.width).abs() <= px(2.)
                        && (rect.size.height - bar.size.height).abs() <= px(2.)
                        && quad.background.as_solid().is_some()
                })
                .and_then(|quad| quad.background.as_solid())
        });
        assert_eq!(
            active_bg,
            Some(active_color),
            "{platform:?}: active title bar background mismatch"
        );
    }
}
