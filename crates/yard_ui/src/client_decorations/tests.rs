use super::*;

const SHADOW: Pixels = px(10.);

fn window() -> gpui::Size<Pixels> {
    size(px(800.), px(600.))
}

fn edge(x: f32, y: f32) -> Option<ResizeEdge> {
    resize_edge(point(px(x), px(y)), SHADOW, window(), Tiling::default())
}

#[test]
fn the_middle_resizes_nothing() {
    assert_eq!(edge(400., 300.), None);
    // Just inside the band of one and a half shadows.
    assert_eq!(edge(16., 300.), None);
}

#[test]
fn each_edge_resizes_from_its_shadow() {
    assert_eq!(edge(400., 5.), Some(ResizeEdge::Top));
    assert_eq!(edge(400., 595.), Some(ResizeEdge::Bottom));
    assert_eq!(edge(5., 300.), Some(ResizeEdge::Left));
    assert_eq!(edge(795., 300.), Some(ResizeEdge::Right));
}

#[test]
fn each_corner_reaches_one_and_a_half_shadows_in() {
    assert_eq!(edge(2., 2.), Some(ResizeEdge::TopLeft));
    assert_eq!(edge(14., 14.), Some(ResizeEdge::TopLeft));
    assert_eq!(edge(798., 2.), Some(ResizeEdge::TopRight));
    assert_eq!(edge(786., 14.), Some(ResizeEdge::TopRight));
    assert_eq!(edge(2., 598.), Some(ResizeEdge::BottomLeft));
    assert_eq!(edge(14., 586.), Some(ResizeEdge::BottomLeft));
    assert_eq!(edge(798., 598.), Some(ResizeEdge::BottomRight));
    assert_eq!(edge(786., 586.), Some(ResizeEdge::BottomRight));
}

#[test]
fn between_the_shadow_and_the_corner_band_an_edge_resizes_nothing() {
    // Past the shadow, but inside the band of one and a half shadows.
    assert_eq!(edge(400., 12.), None);
    assert_eq!(edge(12., 300.), None);
}

#[test]
fn a_tiled_edge_does_not_resize() {
    let tiled = Tiling {
        top: true,
        left: true,
        right: false,
        bottom: false,
    };
    let at = |x: f32, y: f32| resize_edge(point(px(x), px(y)), SHADOW, window(), tiled);
    assert_eq!(at(400., 5.), None);
    assert_eq!(at(5., 300.), None);
    assert_eq!(at(2., 2.), None);
    // A corner on a tiled edge resizes from the edge that is not tiled.
    assert_eq!(at(798., 2.), Some(ResizeEdge::Right));
    assert_eq!(at(795., 300.), Some(ResizeEdge::Right));
    assert_eq!(at(2., 598.), Some(ResizeEdge::BottomLeft));
    let all = Tiling::tiled();
    for (x, y) in [(2., 2.), (400., 5.), (795., 300.), (798., 598.)] {
        assert_eq!(
            resize_edge(point(px(x), px(y)), SHADOW, window(), all),
            None
        );
    }
}

#[test]
fn background_for_is_transparent_only_for_x11() {
    assert_eq!(
        background_for("X11"),
        WindowBackgroundAppearance::Transparent
    );
    assert_eq!(
        background_for("Wayland"),
        WindowBackgroundAppearance::Opaque
    );
    assert_eq!(background_for(""), WindowBackgroundAppearance::Opaque);
    assert_eq!(background_for("other"), WindowBackgroundAppearance::Opaque);
}

#[test]
fn the_window_background_matches_compositor_on_linux_and_is_opaque_elsewhere() {
    let mut cx = gpui::HeadlessAppContext::with_asset_source(
        std::sync::Arc::new(gpui::NoopTextSystem),
        std::sync::Arc::new(crate::Assets),
    );
    cx.update(crate::init);
    let background = cx.update(|cx| window_background(cx));
    if Platform::CURRENT == Platform::Linux {
        assert_eq!(
            background,
            cx.update(|cx| background_for(cx.compositor_name()))
        );
    } else {
        assert_eq!(background, WindowBackgroundAppearance::Opaque);
    }
}

#[test]
fn resize_edge_regions_list_each_untiled_edge_and_corner_with_corners_last() {
    let regions = resize_edge_regions(window(), SHADOW, Tiling::default());
    let edges: Vec<ResizeEdge> = regions.iter().map(|(_, edge)| *edge).collect();
    assert_eq!(
        edges,
        vec![
            ResizeEdge::Top,
            ResizeEdge::Bottom,
            ResizeEdge::Left,
            ResizeEdge::Right,
            ResizeEdge::TopLeft,
            ResizeEdge::TopRight,
            ResizeEdge::BottomLeft,
            ResizeEdge::BottomRight,
        ]
    );
    let corner = size(SHADOW * 1.5, SHADOW * 1.5);
    assert_eq!(
        regions[0].0,
        Bounds::new(Point::default(), size(px(800.), SHADOW))
    );
    assert_eq!(
        regions[1].0,
        Bounds::new(point(px(0.), px(600.) - SHADOW), size(px(800.), SHADOW))
    );
    assert_eq!(
        regions[2].0,
        Bounds::new(Point::default(), size(SHADOW, px(600.)))
    );
    assert_eq!(
        regions[3].0,
        Bounds::new(point(px(800.) - SHADOW, px(0.)), size(SHADOW, px(600.)))
    );
    assert_eq!(regions[4].0, Bounds::new(Point::default(), corner));
    assert_eq!(
        regions[5].0,
        Bounds::new(point(px(800.) - corner.width, px(0.)), corner)
    );
    assert_eq!(
        regions[6].0,
        Bounds::new(point(px(0.), px(600.) - corner.height), corner)
    );
    assert_eq!(
        regions[7].0,
        Bounds::new(
            point(px(800.) - corner.width, px(600.) - corner.height),
            corner
        )
    );
}

#[test]
fn resize_edge_regions_omit_tiled_edges_and_corners() {
    let tiled = Tiling {
        top: true,
        left: true,
        right: false,
        bottom: false,
    };
    let edges: Vec<ResizeEdge> = resize_edge_regions(window(), SHADOW, tiled)
        .into_iter()
        .map(|(_, edge)| edge)
        .collect();
    assert_eq!(
        edges,
        vec![
            ResizeEdge::Bottom,
            ResizeEdge::Right,
            ResizeEdge::BottomLeft,
            ResizeEdge::BottomRight,
        ]
    );
    assert!(resize_edge_regions(window(), SHADOW, Tiling::tiled()).is_empty());
}

#[test]
fn resize_edge_regions_give_corners_priority_and_ignore_interior_and_outside() {
    let regions = resize_edge_regions(window(), SHADOW, Tiling::default());
    let lookup = |x: f32, y: f32| {
        let p = point(px(x), px(y));
        regions
            .iter()
            .rfind(|(bounds, _)| bounds.contains(&p))
            .map(|(_, edge)| *edge)
    };
    assert_eq!(lookup(2., 2.), Some(ResizeEdge::TopLeft));
    assert_eq!(lookup(798., 2.), Some(ResizeEdge::TopRight));
    assert_eq!(lookup(2., 598.), Some(ResizeEdge::BottomLeft));
    assert_eq!(lookup(798., 598.), Some(ResizeEdge::BottomRight));
    assert_eq!(lookup(400., 300.), None);
    assert_eq!(lookup(16., 300.), None);
    assert_eq!(lookup(-1., 5.), None);
    assert_eq!(lookup(5., -1.), None);
    assert_eq!(lookup(801., 300.), None);
    assert_eq!(lookup(400., 601.), None);
}

#[test]
fn resize_edge_matches_resize_edge_regions_on_a_grid() {
    let tilings = [
        Tiling::default(),
        Tiling {
            top: true,
            left: true,
            right: false,
            bottom: false,
        },
        Tiling {
            top: false,
            left: false,
            right: true,
            bottom: true,
        },
        Tiling::tiled(),
    ];
    let xs = [
        -5., 0., 2., 5., 12., 14., 16., 400., 784., 786., 795., 798., 805.,
    ];
    let ys = [
        -5., 0., 2., 5., 12., 14., 16., 300., 584., 586., 595., 598., 605.,
    ];
    for tiling in tilings {
        let regions = resize_edge_regions(window(), SHADOW, tiling);
        for x in xs {
            for y in ys {
                let pos = point(px(x), px(y));
                let from_regions = regions
                    .iter()
                    .rfind(|(bounds, _)| bounds.contains(&pos))
                    .map(|(_, edge)| *edge);
                assert_eq!(
                    resize_edge(pos, SHADOW, window(), tiling),
                    from_regions,
                    "tiling={tiling:?} pos=({x}, {y})"
                );
            }
        }
    }
}

struct DecoratedView {
    caption_resize: bool,
}

impl gpui::Render for DecoratedView {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        client_decorations_with_caption_resize(div().size_full(), window, cx, self.caption_resize)
    }
}

fn cursor_style_of(cx: &gpui::App) -> Option<String> {
    cx.debug_state()["windows"][0]["cursor_style"]
        .as_str()
        .map(str::to_owned)
}

#[gpui::test]
fn drawn_client_decorations_register_resize_hitboxes_and_clear_cursor_inside(
    cx: &mut gpui::TestAppContext,
) {
    for caption_resize in [false, true] {
        let mut app = cx.new_app();
        app.update(crate::init);
        let (_, visual) = app.add_window_view(|_, _| DecoratedView { caption_resize });
        let handle = visual.update(|window, _| window.window_handle());
        visual.simulate_window_resize(handle, window());
        visual.simulate_window_decorations_change(
            handle,
            Decorations::Client {
                tiling: Tiling::default(),
            },
        );
        visual.update(|window, cx| {
            window.simulate_mouse_move(point(px(400.), px(5.)), cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });

        let cases = [
            (400., 5., "ResizeUpDown"),
            (400., 595., "ResizeUpDown"),
            (5., 300., "ResizeLeftRight"),
            (795., 300., "ResizeLeftRight"),
            (2., 2., "ResizeUpLeftDownRight"),
            (798., 2., "ResizeUpRightDownLeft"),
            (2., 598., "ResizeUpRightDownLeft"),
            (798., 598., "ResizeUpLeftDownRight"),
            (400., 300., "Arrow"),
        ];
        // Move directly between every region and the interior without
        // requesting another frame: per-region hitboxes update the cursor
        // immediately instead of keeping a global edge from the last paint.
        for (x, y, expected) in cases {
            visual.update(|window, cx| {
                window.simulate_mouse_move(point(px(x), px(y)), cx);
            });
            let actual = visual.read(cursor_style_of);
            assert_eq!(
                actual.as_deref(),
                Some(expected),
                "caption_resize={caption_resize} pos=({x}, {y})"
            );
        }

        // Moving back onto a tiled frame clears those edges while keeping untiled ones.
        visual.simulate_window_decorations_change(
            handle,
            Decorations::Client {
                tiling: Tiling {
                    top: true,
                    left: true,
                    right: false,
                    bottom: false,
                },
            },
        );
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        for (x, y, expected) in [
            (400., 5., "Arrow"),
            (5., 300., "Arrow"),
            (2., 2., "Arrow"),
            (795., 300., "ResizeLeftRight"),
            (2., 598., "ResizeUpRightDownLeft"),
            (400., 300., "Arrow"),
        ] {
            visual.update(|window, cx| {
                window.simulate_mouse_move(point(px(x), px(y)), cx);
            });
            let actual = visual.read(cursor_style_of);
            assert_eq!(
                actual.as_deref(),
                Some(expected),
                "tiled caption_resize={caption_resize} pos=({x}, {y})"
            );
        }
    }
}
