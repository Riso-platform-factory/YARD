#[allow(dead_code)]
#[path = "../../yard_ui/tests/support/a11y.rs"]
mod a11y;
use futures::FutureExt as _;
use gpui::{
    AppContext, Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId,
    HeadlessAppContext, HeadlessAtlas, InteractiveElement, LineLayout, Modifiers, NoopTextSystem,
    PlatformHeadlessRenderer, PlatformTextSystem, RenderGlyphParams, Result, Role, Scene,
    SharedString, Styled, TestAppContext, TestDispatcher, TextRenderingMode, VisualTestContext,
    Window, WindowHandle, WindowOptions, point, px, size,
};
use serde_json::json;
use std::{
    borrow::Cow,
    cell::RefCell,
    fs,
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_layout::NodeId;
use yard_shell::{Extension, Shell, Titled};

type A11yNodes = Vec<(gpui::accesskit::NodeId, gpui::accesskit::Node)>;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-shell-zoom-card-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone, Default)]
struct RecordingTextSystem {
    lines: Arc<Mutex<Vec<String>>>,
}

impl RecordingTextSystem {
    fn clear(&self) {
        self.lines.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    fn snapshot(&self) -> Vec<String> {
        self.lines.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl PlatformTextSystem for RecordingTextSystem {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        NoopTextSystem.add_fonts(fonts)
    }

    fn all_font_names(&self) -> Vec<String> {
        NoopTextSystem.all_font_names()
    }

    fn font_id(&self, descriptor: &Font) -> Result<FontId> {
        NoopTextSystem.font_id(descriptor)
    }

    fn font_metrics(&self, font_id: FontId) -> FontMetrics {
        NoopTextSystem.font_metrics(font_id)
    }

    fn typographic_bounds(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Bounds<f32>> {
        NoopTextSystem.typographic_bounds(font_id, glyph_id)
    }

    fn advance(&self, font_id: FontId, glyph_id: GlyphId) -> Result<gpui::Size<f32>> {
        NoopTextSystem.advance(font_id, glyph_id)
    }

    fn glyph_for_char(&self, font_id: FontId, ch: char) -> Option<GlyphId> {
        NoopTextSystem.glyph_for_char(font_id, ch)
    }

    fn glyph_raster_bounds(&self, params: &RenderGlyphParams) -> Result<Bounds<DevicePixels>> {
        NoopTextSystem.glyph_raster_bounds(params)
    }

    fn rasterize_glyph(
        &self,
        params: &RenderGlyphParams,
        raster_bounds: Bounds<DevicePixels>,
    ) -> Result<(gpui::Size<DevicePixels>, Vec<u8>)> {
        NoopTextSystem.rasterize_glyph(params, raster_bounds)
    }

    fn layout_line(&self, text: &str, font_size: gpui::Pixels, runs: &[FontRun]) -> LineLayout {
        self.lines
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(text.to_string());
        NoopTextSystem.layout_line(text, font_size, runs)
    }

    fn recommended_rendering_mode(
        &self,
        font_id: FontId,
        font_size: gpui::Pixels,
    ) -> TextRenderingMode {
        NoopTextSystem.recommended_rendering_mode(font_id, font_size)
    }
}

#[derive(Clone, Default)]
struct RecordShadows {
    shadows: Rc<RefCell<Vec<gpui::Shadow>>>,
    atlas: Arc<HeadlessAtlas>,
}

impl PlatformHeadlessRenderer for RecordShadows {
    fn render_scene_to_image(
        &mut self,
        scene: &Scene,
        _: gpui::Size<DevicePixels>,
    ) -> Result<gpui::BgraImage> {
        self.shadows.replace(scene.shadows.clone());
        gpui::BgraImage::from_bgra(1, 1, vec![0; 4])
    }

    fn render_scene(&mut self, _: &Scene, _: gpui::Size<DevicePixels>) -> Result<()> {
        Ok(())
    }

    fn sprite_atlas(&self) -> Arc<dyn gpui::PlatformAtlas> {
        self.atlas.clone()
    }
}

struct TitledCard {
    node: String,
    title: SharedString,
}

impl gpui::Render for TitledCard {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
        gpui::div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full()
    }
}

impl Titled for TitledCard {
    fn title(&self, _: &gpui::App) -> SharedString {
        self.title.clone()
    }
}

fn id(name: &str) -> NodeId {
    NodeId::parse(name).unwrap()
}

fn draw(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}

fn register_titled_cards(cx: &mut gpui::App) -> Extension {
    let ext = Extension::new(cx, "tour").unwrap();
    ext.register(cx, "tour.card", &[], |node, _, _, cx| {
        let title: SharedString = match node.as_str() {
            "a" => "Inspector".into(),
            "b" => "Preview".into(),
            other => other.to_string().into(),
        };
        cx.new(|_| TitledCard {
            node: node.to_string(),
            title,
        })
        .into()
    });
    ext.register_title::<TitledCard>(cx, "tour.card");
    ext
}

fn open_window(
    cx: &mut TestAppContext,
    place: impl FnOnce(&mut gpui::App, &Extension),
) -> (Extension, WindowHandle<Shell>, VisualTestContext) {
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::init(cx);
        let ext = register_titled_cards(cx);
        place(cx, &ext);
        ext
    });
    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(WindowOptions::default(), yard_shell::new_shell));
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
    cx.simulate_window_resize(window.into(), size(px(800.), px(600.)));
    draw(window, cx);
    let visual = VisualTestContext::from_window(window.into(), cx);
    (ext, window, visual)
}

fn a11y_nodes(visual: &mut VisualTestContext) -> A11yNodes {
    a11y::draw_tree(visual).nodes
}

fn find_zoom_out_button(
    visual: &mut VisualTestContext,
    label: &str,
) -> Option<Bounds<gpui::Pixels>> {
    let tree = a11y_nodes(visual);
    let scale = visual.update(|window, _| window.scale_factor());
    tree.into_iter().find_map(|(_, node)| {
        if node.role() != Role::Button || node.label() != Some(label) {
            return None;
        }
        let rect = node.bounds()?;
        Some(Bounds::new(
            point(px(rect.x0 as f32 / scale), px(rect.y0 as f32 / scale)),
            size(
                px((rect.x1 - rect.x0) as f32 / scale),
                px((rect.y1 - rect.y0) as f32 / scale),
            ),
        ))
    })
}

fn assert_inside(outer: Bounds<gpui::Pixels>, inner: Bounds<gpui::Pixels>, label: &str) {
    let tol = px(1.);
    assert!(
        inner.left() >= outer.left() - tol
            && inner.top() >= outer.top() - tol
            && inner.right() <= outer.right() + tol
            && inner.bottom() <= outer.bottom() + tol,
        "{label}: {inner:?} must sit inside {outer:?}"
    );
}

fn expected_card_content_bounds(
    visual: &mut VisualTestContext,
    with_strip: bool,
) -> (Bounds<gpui::Pixels>, Bounds<gpui::Pixels>, gpui::Pixels) {
    let body = visual
        .update(|window, cx| yard_shell::node_bounds(window, cx, "body"))
        .expect("body bounds");
    let (margin, strip) = visual.update(|window, cx| {
        (
            yard_ui::Space::S8.px(window, cx),
            yard_ui::tab_bar_height(cx),
        )
    });
    let border = px(1.);
    let top_extra = if with_strip { strip } else { px(0.) };
    let expected = Bounds::new(
        point(
            body.origin.x + margin + border,
            body.origin.y + margin + border + top_extra,
        ),
        size(
            body.size.width - (margin + border) * 2.,
            body.size.height - (margin + border) * 2. - top_extra,
        ),
    );
    (body, expected, strip)
}

fn has_focus_ring_on(visual: &mut VisualTestContext, target: Bounds<gpui::Pixels>) -> bool {
    visual.update(|window, cx| {
        let color = yard_ui::palette(cx).border_focused;
        let scale = window.scale_factor();
        window.painted_quads().iter().any(|quad| {
            let bordered = quad.border_widths.top.as_f32() > 0.
                || quad.border_widths.right.as_f32() > 0.
                || quad.border_widths.bottom.as_f32() > 0.
                || quad.border_widths.left.as_f32() > 0.;
            if quad.border_color != color || !bordered {
                return false;
            }
            let ring = quad.bounds.map(|edge| px(edge.as_f32() / scale));
            (f32::from(ring.left() - target.left())).abs() <= 4.
                && (f32::from(ring.right() - target.right())).abs() <= 4.
                && (f32::from(ring.top() - target.top())).abs() <= 4.
                && (f32::from(ring.bottom() - target.bottom())).abs() <= 4.
        })
    })
}

fn set_locale(cx: &mut TestAppContext, tag: &str) {
    let task = cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!(tag)));
    cx.run_until_parked();
    assert_eq!(
        task.now_or_never(),
        Some(yard_settings::WriteOutcome::Written)
    );
    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), tag));
}

#[test]
fn a_zoomed_card_has_a_strip_with_its_title_and_a_zoom_out_button() {
    let recorder = RecordingTextSystem::default();
    let mut cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(recorder.clone()),
    );
    let (ext, window, mut visual) = open_window(&mut cx, |cx, ext| {
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "tour.card", "root", "children");
        ext.place(cx, "b", "tour.card", "root", "children");
    });

    let card_a = visual
        .debug_bounds("CARD-a")
        .expect("CARD-a bounds")
        .center();
    visual.simulate_click(card_a, Modifiers::default());
    draw(window, &mut cx);
    assert_eq!(
        visual.update(|window, cx| yard_shell::focused_node(window, cx)),
        Some(id("a"))
    );

    recorder.clear();
    gpui::AnyWindowHandle::from(window)
        .update(&mut cx, |_, window, cx| ext.set_zoomed(window, cx, "a"))
        .unwrap();
    draw(window, &mut cx);

    let lines = recorder.snapshot();
    assert!(
        lines.iter().any(|line| line == "Inspector"),
        "the strip must render the zoomed card's title, got {lines:?}"
    );

    let (body, expected_node, strip_h) = expected_card_content_bounds(&mut visual, true);
    let node_a = visual
        .update(|window, cx| yard_shell::node_bounds(window, cx, "a"))
        .expect("zoomed node bounds");
    assert_eq!(node_a, expected_node);

    let button = find_zoom_out_button(&mut visual, "Zoom Out")
        .expect("zoomed card must show a Zoom Out button");
    let margin = visual.update(|window, cx| yard_ui::Space::S8.px(window, cx));
    let strip = Bounds::new(
        point(
            body.origin.x + margin + px(1.),
            body.origin.y + margin + px(1.),
        ),
        size(body.size.width - (margin + px(1.)) * 2., strip_h),
    );
    assert_inside(strip, button, "Zoom Out button sits in the strip");
    assert!(
        button.center().x > strip.center().x,
        "Zoom Out button sits at the end of the strip: {button:?} in {strip:?}"
    );
    assert!(
        visual.debug_bounds("ICON-Minimize").is_some(),
        "Zoom Out button uses IconName::Minimize"
    );

    visual.simulate_click(button.center(), Modifiers::default());
    draw(window, &mut cx);
    assert_eq!(
        gpui::AnyWindowHandle::from(window)
            .update(&mut cx, |_, window, cx| yard_shell::zoomed(window, cx))
            .unwrap(),
        None
    );
    assert!(
        visual
            .update(|window, cx| yard_shell::node_bounds(window, cx, "b"))
            .is_some(),
        "clicking Zoom Out restores the full layout"
    );
    assert_eq!(
        visual.update(|window, cx| yard_shell::focused_node(window, cx)),
        Some(id("a")),
        "focus must stay in the node after zooming out"
    );
}

#[gpui::test]
fn a_zoomed_tabs_container_has_the_button_in_its_bar_and_no_strip(cx: &mut TestAppContext) {
    let (ext, window, mut visual) = open_window(cx, |cx, ext| {
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "side", "tour.card", "root", "children");
        ext.place(cx, "tabs", "yard.tabs", "root", "children");
        ext.place(cx, "a", "tour.card", "tabs", "children");
        ext.place(cx, "b", "tour.card", "tabs", "children");
    });

    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| ext.set_zoomed(window, cx, "tabs"))
        .unwrap();
    draw(window, cx);

    let (_, expected_tabs, _) = expected_card_content_bounds(&mut visual, false);
    let tabs_bounds = visual
        .update(|window, cx| yard_shell::node_bounds(window, cx, "tabs"))
        .expect("zoomed tabs bounds");
    assert_eq!(
        tabs_bounds, expected_tabs,
        "a zoomed tabs container has no extra strip above its bar"
    );

    let bar = visual.update(|_, cx| {
        Bounds::new(
            tabs_bounds.origin,
            size(tabs_bounds.size.width, yard_ui::tab_bar_height(cx)),
        )
    });
    let button = find_zoom_out_button(&mut visual, "Zoom Out")
        .expect("zoomed tabs container must have a Zoom Out button");
    assert_inside(bar, button, "Zoom Out button sits inside the tab bar");
    assert!(
        button.center().x > bar.center().x,
        "Zoom Out button sits at the end of the tab bar: {button:?} in {bar:?}"
    );
    assert!(
        visual.debug_bounds("ICON-Minimize").is_some(),
        "Zoom Out button uses IconName::Minimize"
    );
}

#[gpui::test]
fn an_unzoomed_layout_has_no_zoom_out_button(cx: &mut TestAppContext) {
    let (_, _, mut visual) = open_window(cx, |cx, ext| {
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "tour.card", "root", "children");
        ext.place(cx, "tabs", "yard.tabs", "root", "children");
        ext.place(cx, "b", "tour.card", "tabs", "children");
    });

    assert_eq!(
        visual.update(|window, cx| yard_shell::zoomed(window, cx)),
        None
    );
    assert_eq!(find_zoom_out_button(&mut visual, "Zoom Out"), None);
    assert_eq!(visual.debug_bounds("ICON-Minimize"), None);
}

#[gpui::test]
fn a_restored_zoom_shows_the_card(cx: &mut TestAppContext) {
    let dir = TempDir::new();
    let state_file = dir.0.join("state.json");
    let session_file = dir.0.join("session.json");
    fs::write(
        &session_file,
        json!({
            "version": 1,
            "windows": [{
                "display": null,
                "bounds": {"state": "windowed", "x": 0., "y": 0., "width": 800., "height": 600.},
                "layout": "yard.default",
                "layers": {"yard.default": []},
            }],
        })
        .to_string(),
    )
    .unwrap();

    // First run saves a zoom on card `a`.
    let mut first_app = cx.new_app();
    let (ext, first_window, _) = open_window(&mut first_app, |cx, ext| {
        yard_shell::set_state_file(cx, state_file.clone());
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "tour.card", "root", "children");
        ext.place(cx, "b", "tour.card", "root", "children");
    });
    gpui::AnyWindowHandle::from(first_window)
        .update(&mut first_app, |_, window, cx| {
            ext.set_zoomed(window, cx, "a")
        })
        .unwrap();
    draw(first_window, &mut first_app);
    first_app.run_until_parked();
    first_app
        .executor()
        .advance_clock(Duration::from_millis(400));
    first_app.run_until_parked();

    // Second run restores the zoom from state.json.
    let mut restart = cx.new_app();
    let saved = restart.update(|cx| {
        yard_ui::init(cx);
        yard_shell::init(cx);
        yard_shell::set_state_file(cx, state_file);
        let ext = register_titled_cards(cx);
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "tour.card", "root", "children");
        ext.place(cx, "b", "tour.card", "root", "children");
        yard_shell::saved_session(cx, &session_file).expect("saved session")
    });
    let second_window = {
        let __yard_open = restart.update(|cx| {
            let saved = saved[0].clone();
            cx.open_window(
                WindowOptions {
                    window_bounds: saved.bounds,
                    display_id: saved.display,
                    ..Default::default()
                },
                move |window, cx| yard_shell::new_session_shell(window, cx, &saved),
            )
        });
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        restart.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        restart.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    restart.simulate_window_resize(second_window.into(), size(px(800.), px(600.)));
    draw(second_window, &mut restart);
    let mut visual = VisualTestContext::from_window(second_window.into(), &restart);

    assert_eq!(
        visual
            .update(|window, cx| yard_shell::zoomed(window, cx))
            .as_deref(),
        Some("a")
    );
    let (_, expected_node, _) = expected_card_content_bounds(&mut visual, true);
    assert_eq!(
        visual.update(|window, cx| yard_shell::node_bounds(window, cx, "a")),
        Some(expected_node),
        "a restored zoom must draw the card inset inside the body"
    );
    assert!(
        find_zoom_out_button(&mut visual, "Zoom Out").is_some(),
        "a restored zoom must show the Zoom Out button"
    );
}

#[gpui::test]
fn the_zoom_out_button_is_reached_by_tab_and_named_in_english_and_vietnamese(
    cx: &mut TestAppContext,
) {
    let dir = TempDir::new();
    let settings_path = dir.0.join("settings.json");
    fs::write(&settings_path, "{}\n").unwrap();

    let (ext, window, mut visual) = {
        let ext = cx.update(|cx| {
            yard_settings::init(cx);
            yard_settings::load(cx, settings_path);
            yard_i18n::init(cx);
            yard_i18n::set_system_locale_for_tests(cx, None);
            yard_ui::init(cx);
            yard_shell::init(cx);
            yard_shell::bind_default_keys(cx);
            let ext = register_titled_cards(cx);
            ext.place_root(cx, "root", "yard.row");
            ext.place(cx, "a", "tour.card", "root", "children");
            ext.place(cx, "b", "tour.card", "root", "children");
            ext
        });
        let window = {
            let __yard_open =
                cx.update(|cx| cx.open_window(WindowOptions::default(), yard_shell::new_shell));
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
        cx.simulate_window_resize(window.into(), size(px(800.), px(600.)));
        draw(window, cx);
        let visual = VisualTestContext::from_window(window.into(), cx);
        (ext, window, visual)
    };

    visual.update(|window, cx| ext.set_zoomed(window, cx, "a"));
    draw(window, cx);

    set_locale(cx, "en");
    draw(window, cx);
    let en_button = find_zoom_out_button(&mut visual, "Zoom Out")
        .expect("Zoom Out button must be named 'Zoom Out' in English");

    set_locale(cx, "vi");
    draw(window, cx);
    assert!(
        find_zoom_out_button(&mut visual, "Thu nhỏ").is_some(),
        "Zoom Out button must be named 'Thu nhỏ' in Vietnamese"
    );

    // Tabbing from the zoomed card reaches the Zoom Out button.
    let card_a = visual
        .debug_bounds("CARD-a")
        .expect("CARD-a bounds")
        .center();
    visual.simulate_click(card_a, Modifiers::default());
    draw(window, cx);

    let mut reached = false;
    for _ in 0..8 {
        visual.simulate_keystrokes("tab");
        draw(window, cx);
        if has_focus_ring_on(&mut visual, en_button) {
            reached = true;
            break;
        }
    }
    assert!(
        reached,
        "pressing Tab must reach the Zoom Out button at {en_button:?}"
    );
}

#[test]
fn the_zoomed_card_has_a_margin_border_and_shadow() {
    let recorder = RecordShadows::default();
    let capture = recorder.clone();
    let mut cx =
        HeadlessAppContext::with_platform(Arc::new(NoopTextSystem), Arc::new(()), move || {
            Ok(Some(Box::new(capture.clone())))
        });
    cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::init(cx);
        let ext = register_titled_cards(cx);
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "tour.card", "root", "children");
        ext.place(cx, "b", "tour.card", "root", "children");
    });
    let window = cx
        .open_window(size(px(800.), px(600.)), yard_shell::new_shell)
        .unwrap();
    gpui::AnyWindowHandle::from(window)
        .update(&mut cx, |_, window, cx| {
            Extension::new(cx, "zoom_probe")
                .unwrap()
                .set_zoomed(window, cx, "a");
        })
        .unwrap();

    let (body, margin, strip, node_a, quads, scale) = gpui::AnyWindowHandle::from(window)
        .update(&mut cx, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            window.render_to_image().unwrap();
            let body = yard_shell::node_bounds(window, cx, "body").expect("body bounds");
            let margin = yard_ui::Space::S8.px(window, cx);
            let strip = yard_ui::tab_bar_height(cx);
            let node_a = yard_shell::node_bounds(window, cx, "a").expect("zoomed node bounds");
            let quads = window.painted_quads();
            let scale = window.scale_factor();
            (body, margin, strip, node_a, quads, scale)
        })
        .unwrap();

    let border = px(1.);
    let expected_node = Bounds::new(
        point(
            body.origin.x + margin + border,
            body.origin.y + margin + border + strip,
        ),
        size(
            body.size.width - (margin + border) * 2.,
            body.size.height - (margin + border) * 2. - strip,
        ),
    );
    assert_eq!(node_a, expected_node, "zoomed node is inset from body");

    let card_box = Bounds::new(
        point(body.origin.x + margin, body.origin.y + margin),
        size(
            body.size.width - margin * 2.,
            body.size.height - margin * 2.,
        ),
    );
    let matches_card = |b: Bounds<gpui::Pixels>| {
        (f32::from(b.left() - card_box.left())).abs() <= 2.
            && (f32::from(b.top() - card_box.top())).abs() <= 2.
            && (f32::from(b.right() - card_box.right())).abs() <= 2.
            && (f32::from(b.bottom() - card_box.bottom())).abs() <= 2.
    };

    let has_background = quads.iter().any(|quad| {
        let bounds = quad.bounds.map(|edge| px(edge.as_f32() / scale));
        matches_card(bounds) && !quad.background.is_transparent()
    });
    assert!(
        has_background,
        "zoomed card must paint a theme background over {card_box:?}"
    );

    let has_border = quads.iter().any(|quad| {
        let bounds = quad.bounds.map(|edge| px(edge.as_f32() / scale));
        matches_card(bounds)
            && [
                quad.border_widths.top,
                quad.border_widths.right,
                quad.border_widths.bottom,
                quad.border_widths.left,
            ]
            .into_iter()
            .all(|w| (w.as_f32() / scale - 1.).abs() <= 0.01)
            && quad.border_color.a > 0.
    });
    assert!(
        has_border,
        "zoomed card must paint a 1 px border over {card_box:?}"
    );

    let has_shadow = recorder.shadows.borrow().iter().any(|shadow| {
        let outer = shadow.shape_bounds.map(|edge| px(edge.as_f32() / scale));
        !shadow.inset.as_bool()
            && shadow.color.a > 0.
            && outer.left() <= card_box.left() + px(2.)
            && outer.top() <= card_box.top() + px(2.)
            && outer.right() >= card_box.right() - px(2.)
            && outer.bottom() >= card_box.bottom() - px(2.)
    });
    assert!(
        has_shadow,
        "zoomed card must paint a shadow over {card_box:?}"
    );
}
