//! Contract tests for the 2 px landing-side line shown while dragging a layout tab.

use gpui::{
    AnyWindowHandle, AppContext, Bounds, Context, Hsla, InteractiveElement, IntoElement,
    MouseButton, Pixels, Render, ScaledPixels, SharedString, Styled, TestAppContext,
    VisualTestContext, Window, WindowHandle, WindowOptions, div, point, px, size,
};
use std::{cell::RefCell, rc::Rc};
use yard_shell::{Extension, Shell, bind_default_keys, inspect, new_shell};
use yard_ui::forced_colors::{SystemColorRole, role_for};

struct Card {
    node: String,
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        div()
            .id(SharedString::from(format!("card-{node}")))
            .size_full()
    }
}

fn selector(name: String) -> &'static str {
    Box::leak(name.into_boxed_str())
}

fn draw(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    cx.run_until_parked();
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn open_window(cx: &mut TestAppContext) -> WindowHandle<Shell> {
    let open = cx.update(|cx| cx.open_window(WindowOptions::default(), new_shell));
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(open.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let window = slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap();
    cx.simulate_window_resize(window.into(), size(px(1200.), px(700.)));
    draw(window, cx);
    window
}

fn bounds(visual: &mut VisualTestContext, sel: &'static str) -> Bounds<Pixels> {
    visual
        .debug_bounds(sel)
        .unwrap_or_else(|| panic!("missing debug bounds for {sel}"))
}

fn direct_children(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    parent: &str,
) -> Vec<String> {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            let tree = inspect(window, cx);
            let Some(start) = tree.iter().position(|n| n.id.as_str() == parent) else {
                return Vec::new();
            };
            let parent_depth = tree[start].depth;
            let mut children = Vec::new();
            for node in &tree[start + 1..] {
                if node.depth <= parent_depth {
                    break;
                }
                if node.depth == parent_depth + 1 {
                    children.push(node.id.to_string());
                }
            }
            children
        })
        .unwrap()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DropSide {
    Left,
    Right,
}

fn painted_side_lines(
    visual: &mut VisualTestContext,
    tab: Bounds<Pixels>,
    color: Hsla,
) -> Vec<DropSide> {
    visual.update(|window, _| {
        let scale = window.scale_factor();
        let to_logical = |b: Bounds<ScaledPixels>| b.map(|edge| px(edge.as_f32() / scale));
        let is_two_px = |v: ScaledPixels| (v.as_f32() / scale - 2.0).abs() <= 0.5;
        let overlaps_tab_y = |b: Bounds<Pixels>| {
            let top = b.top().max(tab.top());
            let bottom = b.bottom().min(tab.bottom());
            bottom - top >= tab.size.height * 0.5
        };

        let mut sides = Vec::new();
        for quad in window.painted_quads() {
            let rect = to_logical(quad.bounds);
            if !overlaps_tab_y(rect) {
                continue;
            }
            // Case 1: filled 2 px vertical bar in `color`.
            if quad.background == gpui::Background::from(color) && is_two_px(quad.bounds.size.width)
            {
                if (rect.left() - tab.left()).abs() <= px(3.) {
                    sides.push(DropSide::Left);
                } else if (rect.right() - tab.right()).abs() <= px(3.) {
                    sides.push(DropSide::Right);
                }
            }
            // Case 2: 2 px left or right border in `color`.
            if quad.border_color == color
                && (rect.left() - tab.left()).abs() <= px(3.)
                && (rect.right() - tab.right()).abs() <= px(3.)
            {
                if is_two_px(quad.border_widths.left)
                    && quad.border_widths.right == Default::default()
                {
                    sides.push(DropSide::Left);
                } else if is_two_px(quad.border_widths.right)
                    && quad.border_widths.left == Default::default()
                {
                    sides.push(DropSide::Right);
                }
            }
        }
        sides
    })
}

fn has_drop_background(visual: &mut VisualTestContext, tab: Bounds<Pixels>) -> bool {
    visual.update(|window, cx| {
        let color = yard_ui::palette(cx).drop_target;
        let scale = window.scale_factor();
        let center = tab.center().scale(scale);
        window.painted_quads().iter().any(|quad| {
            quad.bounds.contains(&center) && quad.background == gpui::Background::from(color)
        })
    })
}

fn start_drag(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    from: &str,
) {
    let start = bounds(visual, selector(format!("TAB-{from}"))).center();
    visual.simulate_mouse_move(start, None, Default::default());
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(
        point(start.x + px(8.), start.y),
        MouseButton::Left,
        Default::default(),
    );
    draw(window, cx);
    assert!(cx.update(|cx| cx.has_active_drag()), "drag must be active");
}

fn move_over(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    target: &str,
) -> Bounds<Pixels> {
    let rect = bounds(visual, selector(format!("TAB-{target}")));
    visual.simulate_mouse_move(rect.center(), MouseButton::Left, Default::default());
    draw(window, cx);
    rect
}

fn drop_on(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    target: &str,
) {
    let rect = bounds(visual, selector(format!("TAB-{target}")));
    visual.simulate_mouse_up(rect.center(), MouseButton::Left, Default::default());
    draw(window, cx);
}

fn setup_two_containers(cx: &mut TestAppContext) -> WindowHandle<Shell> {
    cx.update(|cx| {
        yard_ui::init(cx);
        bind_default_keys(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        ext.register(cx, "tour.card", &[], |node, _, _, cx| {
            cx.new(|_| Card {
                node: node.to_string(),
            })
            .into()
        });
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "left", "yard.tabs", "root", "children");
        ext.place(cx, "right", "yard.tabs", "root", "children");
        for name in ["a", "b", "c"] {
            ext.place(cx, name, "tour.card", "left", "children");
        }
        for name in ["x", "y"] {
            ext.place(cx, name, "tour.card", "right", "children");
        }
    });
    open_window(cx)
}

#[gpui::test]
fn line_shows_on_right_from_left_keeps_bounds_and_background_and_drops_there(
    cx: &mut TestAppContext,
) {
    let window = setup_two_containers(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let border_color = visual.read(|cx| yard_ui::color("drop_target_border", cx).unwrap());
    let before = bounds(&mut visual, "TAB-c");

    start_drag(window, cx, &mut visual, "a");
    let during = move_over(window, cx, &mut visual, "c");

    assert_eq!(during, before, "target tab bounds must not change");
    assert_eq!(
        painted_side_lines(&mut visual, during, border_color),
        [DropSide::Right],
        "dragging from the left must paint a 2 px drop_target_border line on the right"
    );
    assert!(
        has_drop_background(&mut visual, during),
        "drop background must stay as today"
    );

    drop_on(window, cx, &mut visual, "c");
    assert_eq!(direct_children(window, cx, "left"), ["b", "c", "a"]);
}

#[gpui::test]
fn line_shows_on_left_from_right_keeps_bounds_and_drops_there(cx: &mut TestAppContext) {
    let window = setup_two_containers(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let border_color = visual.read(|cx| yard_ui::color("drop_target_border", cx).unwrap());
    let before = bounds(&mut visual, "TAB-a");

    start_drag(window, cx, &mut visual, "c");
    let during = move_over(window, cx, &mut visual, "a");

    assert_eq!(during, before, "target tab bounds must not change");
    assert_eq!(
        painted_side_lines(&mut visual, during, border_color),
        [DropSide::Left],
        "dragging from the right must paint a 2 px drop_target_border line on the left"
    );

    drop_on(window, cx, &mut visual, "a");
    assert_eq!(direct_children(window, cx, "left"), ["c", "a", "b"]);
}

#[gpui::test]
fn line_shows_on_left_from_another_container_and_drops_there(cx: &mut TestAppContext) {
    let window = setup_two_containers(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let border_color = visual.read(|cx| yard_ui::color("drop_target_border", cx).unwrap());
    let before = bounds(&mut visual, "TAB-y");

    start_drag(window, cx, &mut visual, "a");
    let during = move_over(window, cx, &mut visual, "y");

    assert_eq!(during, before, "target tab bounds must not change");
    assert_eq!(
        painted_side_lines(&mut visual, during, border_color),
        [DropSide::Left],
        "dragging from another container must paint a 2 px drop_target_border line on the left"
    );

    drop_on(window, cx, &mut visual, "y");
    assert_eq!(direct_children(window, cx, "left"), ["b", "c"]);
    assert_eq!(direct_children(window, cx, "right"), ["x", "a", "y"]);
}

#[gpui::test]
fn no_line_shows_over_the_dragged_tab_itself(cx: &mut TestAppContext) {
    let window = setup_two_containers(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let border_color = visual.read(|cx| yard_ui::color("drop_target_border", cx).unwrap());

    start_drag(window, cx, &mut visual, "a");
    // Confirm the line does show over another tab before asserting its absence over `a`.
    let tab_c = move_over(window, cx, &mut visual, "c");
    assert_eq!(
        painted_side_lines(&mut visual, tab_c, border_color),
        [DropSide::Right]
    );

    let tab_a = move_over(window, cx, &mut visual, "a");
    assert!(
        painted_side_lines(&mut visual, tab_a, border_color).is_empty(),
        "no landing-side line may show over the dragged tab itself"
    );
    drop_on(window, cx, &mut visual, "a");
    assert_eq!(direct_children(window, cx, "left"), ["a", "b", "c"]);
}

#[gpui::test]
fn line_color_follows_live_drop_target_border_token_and_maps_to_highlight_text(
    cx: &mut TestAppContext,
) {
    assert_eq!(
        role_for("drop_target_border"),
        Some(SystemColorRole::HighlightText),
        "drop_target_border must map to HighlightText in forced colours"
    );

    let dir = tempfile::tempdir().unwrap();
    let settings_path = dir.path().join("settings.json");
    std::fs::write(
        &settings_path,
        r##"{"theme":{"mode":"dark","color_customizations":{"drop_target_border":"#ff00aa"}}}"##,
    )
    .unwrap();

    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings_path);
        yard_ui::init(cx);
        yard_ui::apply_theme_setting(cx);
        bind_default_keys(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        ext.register(cx, "tour.card", &[], |node, _, _, cx| {
            cx.new(|_| Card {
                node: node.to_string(),
            })
            .into()
        });
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place(cx, "a", "tour.card", "tabs", "children");
        ext.place(cx, "b", "tour.card", "tabs", "children");
    });
    let window = open_window(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let custom: Hsla = gpui::rgb(0xff00aa).into();
    assert_eq!(
        visual.read(|cx| yard_ui::color("drop_target_border", cx)),
        Some(custom)
    );

    start_drag(window, cx, &mut visual, "a");
    let tab_b = move_over(window, cx, &mut visual, "b");
    assert_eq!(
        painted_side_lines(&mut visual, tab_b, custom),
        [DropSide::Right],
        "landing-side line must paint with the live drop_target_border token colour"
    );
}
