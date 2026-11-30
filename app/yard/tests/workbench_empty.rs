mod workbench_support;

use gpui::{
    Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId, LineLayout, NoopTextSystem,
    Pixels, PlatformTextSystem, RenderGlyphParams, Result, Size, TestAppContext, TestDispatcher,
    TextRenderingMode,
};
use serde_json::json;
use std::{
    borrow::Cow,
    sync::{Arc, Mutex},
};
use workbench_support::*;
use yard_test::capture_trace;

#[derive(Clone, Default)]
struct RecordingTextSystem {
    lines: Arc<Mutex<Vec<String>>>,
}

impl RecordingTextSystem {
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

    fn advance(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Size<f32>> {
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
    ) -> Result<(Size<DevicePixels>, Vec<u8>)> {
        NoopTextSystem.rasterize_glyph(params, raster_bounds)
    }

    fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
        self.lines
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(text.to_owned());
        NoopTextSystem.layout_line(text, font_size, runs)
    }

    fn recommended_rendering_mode(&self, font_id: FontId, font_size: Pixels) -> TextRenderingMode {
        NoopTextSystem.recommended_rendering_mode(font_id, font_size)
    }
}

#[test]
fn empty_anchors_and_editor_add_no_text_to_the_window() {
    let recording = RecordingTextSystem::default();
    let mut cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(recording.clone()),
    );
    let application = yard::startup::application();
    let app = yard_test::TestApp::builder()
        .application(application)
        .settings(json!({"theme":{"color_customizations":{"editor_background":"#456789"}}}))
        .boot(&mut cx);
    resize(app.window().into(), &mut cx, 1200., 900.);
    let text = recording.snapshot();
    assert!(
        text.iter()
            .all(|line| line.is_empty() || line == application.product.name),
        "the empty editor and anchors add no text beside the title: {text:?}"
    );
    app.visual(&cx).update(|window, _| {
        let background = gpui::Background::from(gpui::Hsla::from(gpui::rgb(0x456789)));
        assert!(
            window
                .painted_quads()
                .iter()
                .any(|quad| quad.background == background),
            "the empty editor paints its background"
        );
    });
}

fn add_files(visual: &mut gpui::VisualTestContext) {
    visual.update(|window, cx| {
        cx.global::<Probe>()
            .0
            .clone()
            .add(window, cx, "files", "probe.card", PRIMARY, "children");
    });
}

fn painted_frame_sashes(visual: &mut gpui::VisualTestContext) -> usize {
    visual.update(|window, cx| {
        let frame = yard_shell::node_bounds(cx, FRAME).expect("workbench bounds");
        let scale = window.scale_factor();
        let frame = frame.scale(scale);
        let width = gpui::px(1.).scale(scale);
        let color = gpui::Background::from(gpui::Hsla::from(gpui::rgb(0xd568ab)));
        window
            .painted_quads()
            .iter()
            .filter(|quad| {
                let vertical = quad.bounds.size.width == width
                    && quad.bounds.size.height == frame.size.height
                    && quad.bounds.top() == frame.top()
                    && quad.bounds.left() >= frame.left() - width
                    && quad.bounds.right() <= frame.right() + width;
                let horizontal = quad.bounds.size.height == width
                    && quad.bounds.size.width == frame.size.width
                    && quad.bounds.left() == frame.left()
                    && quad.bounds.top() >= frame.top() - width
                    && quad.bounds.bottom() <= frame.bottom() + width;
                quad.background == color && (vertical || horizontal)
            })
            .count()
    })
}

#[gpui::test]
fn an_empty_anchor_has_no_tab_bar_or_sash_and_remembers_size_when_refilled(
    cx: &mut TestAppContext,
) {
    let app = builder(root)
        .settings(json!({"theme":{"color_customizations":{"border":"#d568ab"}}}))
        .boot(cx);
    resize(app.window().into(), cx, 1200., 900.);
    let mut visual = app.visual(cx);
    // Eliminate the application split divider, leaving only the workbench sash.
    visual.update(|_, cx| cx.global::<Probe>().0.clone().remove(cx, "other-document"));
    app.draw(cx);
    let editor = bounds(&mut visual, EDITOR);
    assert_eq!(editor, bounds(&mut visual, FRAME));
    assert_eq!(painted_frame_sashes(&mut visual), 0);
    visual.update(|_, cx| {
        assert!(!yard_shell::is_hidden(cx, PRIMARY));
        assert!(yard_shell::node_bounds(cx, PRIMARY).is_none());
        assert!(yard_shell::node_bounds(cx, ACTIVITY).is_none());
    });
    assert!(
        visual
            .debug_bounds("TABBAR-yard-primary-side-bar")
            .is_none()
    );
    let layer = visual.update(|window, cx| yard_shell::window_user_layer_len(window, cx));
    let edge = gpui::point(editor.left() + gpui::px(1.), editor.center().y);
    drag(
        &mut visual,
        edge,
        gpui::point(edge.x + gpui::px(100.), edge.y),
    );
    app.draw(cx);
    assert_eq!(bounds(&mut visual, EDITOR), editor);
    assert_eq!(
        visual.update(|window, cx| yard_shell::window_user_layer_len(window, cx)),
        layer
    );

    add_files(&mut visual);
    app.draw(cx);
    assert!(
        visual
            .debug_bounds("TABBAR-yard-primary-side-bar")
            .is_some()
    );
    assert!(bounds(&mut visual, EDITOR).size.width < editor.size.width);
    assert_eq!(
        painted_frame_sashes(&mut visual),
        1,
        "the populated anchor paints a sash"
    );
    let from = sash(&mut visual, PRIMARY);
    let original = bounds(&mut visual, PRIMARY).size.width;
    drag(
        &mut visual,
        from,
        gpui::point(from.x + gpui::px(45.), from.y),
    );
    app.draw(cx);
    let remembered = bounds(&mut visual, PRIMARY).size.width;
    assert!(remembered > original);
    let sizes = visual.update(|_, cx| node(cx, FRAME).props["sizes"].clone());

    visual.update(|window, cx| {
        cx.global::<Probe>().0.clone().remove(cx, "files");
        window.refresh();
        let _ = window.draw(cx);
    });
    assert_eq!(bounds(&mut visual, EDITOR), bounds(&mut visual, FRAME));
    assert_eq!(painted_frame_sashes(&mut visual), 0);
    assert!(
        visual
            .debug_bounds("TABBAR-yard-primary-side-bar")
            .is_none()
    );
    visual.update(|_, cx| {
        assert!(yard_shell::node_bounds(cx, PRIMARY).is_none());
        assert!(!yard_shell::is_hidden(cx, PRIMARY));
        assert_eq!(node(cx, FRAME).props["sizes"], sizes);
    });

    add_files(&mut visual);
    app.draw(cx);
    assert_eq!(bounds(&mut visual, PRIMARY).size.width, remembered);
}

#[gpui::test]
fn toggling_an_empty_anchor_records_visibility_for_later_content(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let app = large_app(cx, root);
        let mut visual = app.visual(cx);
        let editor = bounds(&mut visual, EDITOR);
        let mark = trace.lines().len();
        dispatch(&mut visual, "yard::TogglePrimarySideBar");
        app.draw(cx);
        visual.update(|_, cx| {
            assert!(yard_shell::is_hidden(cx, PRIMARY));
            assert!(yard_shell::node_bounds(cx, PRIMARY).is_none());
        });
        assert_eq!(bounds(&mut visual, EDITOR), editor);
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(app.paths().layout_file()).unwrap()).unwrap();
        assert_eq!(saved["operations"], json!([{"op":"hide", "node":PRIMARY}]));
        let lines = trace.lines();
        assert!(
            lines[mark..]
                .iter()
                .any(|line| line.level == tracing::Level::INFO
                    && (line.message.contains("empty")
                        || line.fields.values().any(|value| value.contains("empty")))),
            "empty toggle emits INFO: {:?}",
            &lines[mark..]
        );

        add_files(&mut visual);
        app.draw(cx);
        visual.update(|_, cx| assert!(yard_shell::node_bounds(cx, PRIMARY).is_none()));
        assert!(visual.debug_bounds("TAB-files").is_none());
        dispatch(&mut visual, "yard::TogglePrimarySideBar");
        app.draw(cx);
        assert!(visual.debug_bounds("TAB-files").is_some());
        assert!(bounds(&mut visual, PRIMARY).size.width > gpui::px(0.));
    });
}

#[gpui::test]
fn the_command_palette_uses_translated_names_for_all_four_toggles(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let app = workbench_support::builder(root)
            .extension("command_palette", command_palette::init)
            .boot(cx);
        let mut visual = app.visual(cx);
        let mark = trace.lines().len();
        workbench_support::dispatch(&mut visual, "command_palette::Toggle");
        app.draw(cx);
        visual.update(|window, cx| assert!(yard_shell::has_modal(window, cx)));

        let translated_keys: Vec<_> = trace
            .lines()
            .into_iter()
            .skip(mark)
            .filter(|line| line.message == "translated")
            .filter_map(|line| line.fields.get("key").cloned())
            .collect();
        let labels = cx.read(|cx| {
            ["activitybar", "primarysidebar", "secondarysidebar", "panel"].map(|part| {
                translated_keys
                    .iter()
                    .find_map(|key| {
                        let label = yard_i18n::t(cx, key);
                        let normalized: String = label
                            .chars()
                            .filter(char::is_ascii_alphanumeric)
                            .flat_map(char::to_lowercase)
                            .collect();
                        (normalized.contains("toggle") && normalized.contains(part))
                            .then(|| (key.clone(), label))
                    })
                    .unwrap_or_else(|| panic!("palette has no translated label for {part}"))
            })
        });

        app.write_settings(cx, json!({"language":{"locale":"vi"}}));
        cx.read(|cx| {
            for (key, english) in labels {
                assert_ne!(
                    yard_i18n::t(cx, &key),
                    english,
                    "{key} falls back to English"
                );
            }
        });
    });
}

#[gpui::test]
fn removing_the_last_tab_ends_anchor_zoom_in_the_first_paint(cx: &mut TestAppContext) {
    let app = large_app(cx, root);
    let mut visual = app.visual(cx);
    add_files(&mut visual);
    app.draw(cx);
    visual.update(|_, cx| cx.global::<Probe>().0.clone().set_zoomed(cx, PRIMARY));
    app.draw(cx);
    visual.update(|_, cx| assert_eq!(yard_shell::zoomed(cx).as_deref(), Some(PRIMARY)));
    assert!(
        visual
            .debug_bounds("TABBAR-yard-primary-side-bar")
            .is_some()
    );

    let (zoom, editor, frame) = visual.update(|window, cx| {
        cx.global::<Probe>().0.clone().remove(cx, "files");
        // Draw within the same update, before GPUI can run deferred work.
        window.refresh();
        let _ = window.draw(cx);
        (
            yard_shell::zoomed(cx),
            yard_shell::node_bounds(cx, EDITOR),
            yard_shell::node_bounds(cx, FRAME),
        )
    });
    let tab_bar = visual.debug_bounds("TABBAR-yard-primary-side-bar");
    let document = visual.debug_bounds("CARD-document");
    assert!(
        zoom.is_none()
            && editor.is_some()
            && editor == frame
            && tab_bar.is_none()
            && document.is_some(),
        "first paint should restore the editor without the empty tab bar: zoom={zoom:?}, editor={editor:?}, frame={frame:?}, tab bar={tab_bar:?}, document={document:?}"
    );
}

#[gpui::test]
fn toggle_zoom_refuses_a_part_that_emptied_since_the_last_paint(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let app = large_app(cx, root);
        let mut visual = app.visual(cx);
        add_files(&mut visual);
        app.draw(cx);
        visual.update(|window, cx| {
            yard_shell::node_focus_handle(cx, PRIMARY)
                .expect("shown primary side bar")
                .focus(window, cx);
        });
        app.draw(cx);
        visual.update(|window, cx| {
            assert_eq!(
                yard_shell::focused_node(window, cx)
                    .as_ref()
                    .map(|node| node.as_str()),
                Some(PRIMARY)
            );
            // Queue the action for the rendered side-bar focus path. GPUI runs it
            // after the removal in this update.
            window.dispatch_action(cx.build_action("yard::ToggleZoom", None).unwrap(), cx);
            cx.global::<Probe>().0.clone().remove(cx, "files");
        });
        visual.update(|_, cx| assert_eq!(yard_shell::zoomed(cx), None));
        app.draw(cx);
        assert!(
            visual
                .debug_bounds("TABBAR-yard-primary-side-bar")
                .is_none()
        );
        assert!(
            trace
                .groups()
                .iter()
                .any(|group| group.name == "layout-action"
                    && group
                        .fields
                        .get("action")
                        .is_some_and(|action| action == "ToggleZoom")
                    && group.fields.get("node").is_some_and(|node| node == PRIMARY)),
            "the old focus path actually dispatches ToggleZoom to the side bar"
        );
        visual.update(|_, cx| {
            assert!(yard_shell::node_focus_handle(cx, ACTIVITY).is_none());
            assert!(yard_shell::node_bounds(cx, ACTIVITY).is_none());
        });
    });
}

#[gpui::test]
fn set_zoomed_refuses_empty_anchors_including_the_activity_bar(cx: &mut TestAppContext) {
    let app = large_app(cx, root);
    let mut visual = app.visual(cx);
    dispatch(&mut visual, "yard::TogglePanel");
    dispatch(&mut visual, "yard::ToggleSecondarySideBar");
    app.draw(cx);
    let accepted = visual.update(|_, cx| {
        let ext = cx.global::<Probe>().0.clone();
        let mut accepted = Vec::new();
        for part in [ACTIVITY, PRIMARY, PANEL, SECONDARY] {
            ext.set_zoomed(cx, part);
            if let Some(zoomed) = yard_shell::zoomed(cx) {
                accepted.push(zoomed);
                ext.zoom_out(cx);
            }
        }
        accepted
    });
    assert!(accepted.is_empty(), "empty anchors zoomed: {accepted:?}");
}
