use gpui::{
    Bounds, DevicePixels, Entity, Font, FontId, FontMetrics, FontRun, GlyphId, LineLayout,
    NoopTextSystem, Pixels, PlatformTextSystem, RenderGlyphParams, Result, Size, TestAppContext,
    TestDispatcher, TextRenderingMode, VisualTestContext, px, size,
};
use std::{
    borrow::Cow,
    sync::{Arc, Mutex},
    time::Duration,
};
use yard_ui::{Toast, ToastHideReason, ToastKind, ToastLayer};

#[derive(Clone, Default)]
struct RecordingTextSystem {
    lines: Arc<Mutex<Vec<String>>>,
}

impl RecordingTextSystem {
    fn clear(&self, cx: &TestAppContext) {
        self.lines.lock().unwrap_or_else(|e| e.into_inner()).clear();
        cx.read(|cx| cx.text_system().add_fonts(vec![]).unwrap());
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

struct ToastHarness {
    app: TestAppContext,
    recorder: RecordingTextSystem,
    layer: Entity<ToastLayer>,
    visual: VisualTestContext,
}

impl ToastHarness {
    fn new(cx: &mut TestAppContext) -> Self {
        let _ = cx;
        let recorder = RecordingTextSystem::default();
        let mut app = TestAppContext::build_with_text_system(
            TestDispatcher::new(0),
            None,
            Arc::new(recorder.clone()),
        );
        app.update(yard_ui::init);
        let window = app.open_window(size(px(800.), px(600.)), |window, cx| {
            ToastLayer::for_window(window, cx)
        });
        let layer = window.root(&mut app).expect("toast layer root");
        let mut visual = VisualTestContext::from_window(window.into(), &app);
        visual.update(|window, _| window.activate_window());
        Self {
            app,
            recorder,
            layer,
            visual,
        }
    }

    fn draw(&mut self) -> Vec<String> {
        self.visual.run_until_parked();
        self.recorder.clear(&self.app);
        self.visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        self.visual.run_until_parked();
        self.recorder.snapshot()
    }

    fn show(&mut self, toast: Toast) {
        self.visual.update(|_, cx| {
            self.layer.update(cx, |layer, cx| {
                layer.show_toast(toast, cx);
            });
        });
    }

    fn hide_active(&mut self) {
        self.visual.update(|_, cx| {
            self.layer.update(cx, |layer, cx| {
                layer.hide_toast(ToastHideReason::HideToast, cx);
            });
        });
    }

    fn hide_key(&mut self, key: &'static str) {
        self.visual.update(|_, cx| {
            self.layer.update(cx, |layer, cx| {
                layer.hide_key(key, cx);
            });
        });
    }

    fn has_active(&self) -> bool {
        self.layer
            .read_with(&self.app, |layer, _| layer.has_active_toast())
    }

    fn waiting_count(&self) -> usize {
        self.layer
            .read_with(&self.app, |layer, _| layer.waiting_count())
    }

    fn advance(&mut self, duration: Duration) {
        self.app.executor().advance_clock(duration);
    }
}

#[gpui::test]
fn a_keyed_toast_replaces_the_visible_one(cx: &mut TestAppContext) {
    let mut harness = ToastHarness::new(cx);

    harness.show(Toast::new(ToastKind::Warning, "first").key("keymap"));
    let lines = harness.draw();
    assert!(
        lines.iter().any(|line| line == "first"),
        "expected first toast in {lines:?}"
    );
    assert_eq!(harness.waiting_count(), 0);

    // Partway through the first toast's 10 s lifetime, replace it with the same key.
    harness.advance(Duration::from_secs(6));
    harness.draw();
    assert!(harness.has_active());

    harness.show(Toast::new(ToastKind::Warning, "second").key("keymap"));
    let lines = harness.draw();
    assert!(
        lines.iter().any(|line| line == "second"),
        "expected second toast immediately in {lines:?}"
    );
    assert!(
        !lines.iter().any(|line| line == "first"),
        "first toast must be replaced, got {lines:?}"
    );
    assert_eq!(harness.waiting_count(), 0);

    // 5 s after replacement (11 s after the first toast): the replacement keeps
    // its full 10 s duration so it is still visible.
    harness.advance(Duration::from_secs(5));
    let lines = harness.draw();
    assert!(harness.has_active(), "replacement must still be visible");
    assert!(
        lines.iter().any(|line| line == "second"),
        "expected second toast to stay visible in {lines:?}"
    );

    // After the replacement's full 10 s duration, it closes.
    harness.advance(Duration::from_secs(6));
    harness.draw();
    assert!(!harness.has_active());
    assert_eq!(harness.waiting_count(), 0);
}

#[gpui::test]
fn a_keyed_toast_replaces_a_waiting_one(cx: &mut TestAppContext) {
    let mut harness = ToastHarness::new(cx);

    harness.show(Toast::new(ToastKind::Info, "visible").key("visible"));
    harness.show(Toast::new(ToastKind::Info, "waiting-a").key("a"));
    harness.show(Toast::new(ToastKind::Warning, "waiting-b").key("b"));
    harness.show(Toast::new(ToastKind::Info, "waiting-c").key("c"));
    assert_eq!(harness.waiting_count(), 3);

    harness.show(Toast::new(ToastKind::Warning, "waiting-b-updated").key("b"));
    assert_eq!(
        harness.waiting_count(),
        3,
        "replacing a waiting keyed toast must not grow the queue"
    );

    let lines = harness.draw();
    assert!(lines.iter().any(|line| line == "visible"));

    harness.hide_active();
    let lines = harness.draw();
    assert!(
        lines.iter().any(|line| line == "waiting-a"),
        "expected waiting-a first, got {lines:?}"
    );

    harness.hide_active();
    let lines = harness.draw();
    assert!(
        lines.iter().any(|line| line == "waiting-b-updated"),
        "replacement must keep b's place in the queue, got {lines:?}"
    );
    assert!(
        !lines.iter().any(|line| line == "waiting-b"),
        "old waiting-b must not appear, got {lines:?}"
    );

    harness.hide_active();
    let lines = harness.draw();
    assert!(
        lines.iter().any(|line| line == "waiting-c"),
        "expected waiting-c after updated b, got {lines:?}"
    );

    harness.hide_active();
    harness.draw();
    assert!(!harness.has_active());
    assert_eq!(harness.waiting_count(), 0);
}

#[gpui::test]
fn hiding_a_key_leaves_other_toasts(cx: &mut TestAppContext) {
    let mut harness = ToastHarness::new(cx);

    // Hide a waiting keyed toast and a missing key.
    harness.show(Toast::new(ToastKind::Info, "visible"));
    harness.show(Toast::new(ToastKind::Info, "keep-a").key("a"));
    harness.show(Toast::new(ToastKind::Warning, "drop-b").key("b"));
    harness.show(Toast::new(ToastKind::Info, "keep-c"));
    assert_eq!(harness.waiting_count(), 3);

    harness.hide_key("missing");
    assert!(harness.has_active());
    assert_eq!(harness.waiting_count(), 3);

    harness.hide_key("b");
    assert!(harness.has_active());
    assert_eq!(harness.waiting_count(), 2);

    let lines = harness.draw();
    assert!(lines.iter().any(|line| line == "visible"));

    harness.hide_active();
    let lines = harness.draw();
    assert!(lines.iter().any(|line| line == "keep-a"));

    harness.hide_active();
    let lines = harness.draw();
    assert!(
        lines.iter().any(|line| line == "keep-c"),
        "drop-b must have been removed, got {lines:?}"
    );
    assert!(!lines.iter().any(|line| line == "drop-b"));

    harness.hide_active();
    harness.draw();
    assert!(!harness.has_active());

    // Hide the visible keyed toast: the next waiting toast is promoted.
    harness.show(Toast::new(ToastKind::Warning, "shown-a").key("a"));
    harness.show(Toast::new(ToastKind::Info, "queued-b").key("b"));
    let lines = harness.draw();
    assert!(lines.iter().any(|line| line == "shown-a"));

    harness.hide_key("missing");
    assert!(harness.has_active());
    assert_eq!(harness.waiting_count(), 1);

    harness.hide_key("a");
    let lines = harness.draw();
    assert!(
        lines.iter().any(|line| line == "queued-b"),
        "hiding the visible keyed toast must promote the next one, got {lines:?}"
    );
    assert_eq!(harness.waiting_count(), 0);

    harness.hide_key("b");
    harness.draw();
    assert!(!harness.has_active());
}

#[gpui::test]
fn toasts_without_a_key_still_queue(cx: &mut TestAppContext) {
    let mut harness = ToastHarness::new(cx);

    harness.show(Toast::new(ToastKind::Info, "same"));
    harness.show(Toast::new(ToastKind::Info, "same"));
    harness.show(Toast::new(ToastKind::Warning, "different"));
    assert!(harness.has_active());
    assert_eq!(
        harness.waiting_count(),
        2,
        "toasts without a key must never merge"
    );

    let lines = harness.draw();
    assert!(lines.iter().any(|line| line == "same"));

    harness.hide_active();
    let lines = harness.draw();
    assert!(lines.iter().any(|line| line == "same"));
    assert_eq!(harness.waiting_count(), 1);

    harness.hide_active();
    let lines = harness.draw();
    assert!(lines.iter().any(|line| line == "different"));
    assert_eq!(harness.waiting_count(), 0);

    harness.hide_active();
    harness.draw();
    assert!(!harness.has_active());
}
