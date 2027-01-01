#[allow(dead_code)]
#[path = "../../../crates/yard_ui/tests/support/a11y.rs"]
mod a11y;
#[path = "support/a11y_frames.rs"]
mod a11y_frames;

use a11y_frames::A11yFrames;
use gpui::{
    AppContext, ClipboardItem, Entity, Focusable, IntoElement, Styled, TestAppContext,
    VisualTestContext,
};
use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};
use yard_shell::{Extension, yard_http::NetworkSettings};
use yard_ui::TextInput;
const CREDENTIALS: &str = "http://jane:S3cret@proxy.example:8080";
const MASKED: &str = "http://•••@proxy.example:8080";
const REASON: &str = "network.proxy must not contain a username or password";
type Inputs = Rc<RefCell<Vec<Entity<TextInput>>>>;
#[cfg(target_os = "macos")]
const SELECT_ALL: &str = "cmd-a";
#[cfg(not(target_os = "macos"))]
const SELECT_ALL: &str = "ctrl-a";

#[cfg(target_os = "macos")]
const COPY: &str = "cmd-c";
#[cfg(not(target_os = "macos"))]
const COPY: &str = "ctrl-c";

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-settings-editor-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Card;

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().size_full()
    }
}

fn draw_frames(
    window: gpui::WindowHandle<yard_shell::Shell>,
    cx: &mut TestAppContext,
    frames: usize,
) {
    for _ in 0..frames {
        gpui::AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| {
                window.simulate_next_frame(cx);
                window.refresh();
                let _ = window.draw(cx);
            })
            .unwrap();
        cx.run_until_parked();
    }
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} has bounds"));
    visual.simulate_click(bounds.center(), gpui::Modifiers::default());
}

fn read_input_text(
    window: gpui::WindowHandle<yard_shell::Shell>,
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    selector: &'static str,
) -> String {
    cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
    click(visual, selector);
    draw_frames(window, cx, 1);
    visual.simulate_keystrokes(SELECT_ALL);
    visual.simulate_keystrokes(COPY);
    draw_frames(window, cx, 1);
    cx.read_from_clipboard()
        .and_then(|item| item.text())
        .unwrap_or_default()
}

struct Fixture {
    cx: TestAppContext,
    window: gpui::WindowHandle<yard_shell::Shell>,
    temp: TempDir,
    inputs: Inputs,
    recorder: RecordingTextSystem,
    a11y_frames: A11yFrames,
}
impl Fixture {
    fn new(saved: Option<&str>) -> Self {
        Self::with_locale(saved, "en")
    }

    fn with_locale(saved: Option<&str>, locale: &str) -> Self {
        let temp = TempDir::new();
        let path = temp.path().join("settings.json");
        fs::write(
            &path,
            serde_json::json!({"network": {"proxy": saved}, "language": {"locale": locale}})
                .to_string(),
        )
        .unwrap();
        let recorder = RecordingTextSystem::default();
        let cx = TestAppContext::build_with_text_system(
            gpui::TestDispatcher::new(0),
            None,
            Arc::new(recorder.clone()),
        );
        let inputs: Inputs = Rc::default();
        cx.update(|cx| {
            yard_settings::init(cx);
            yard_settings::load(cx, path);
            yard_settings::register_described::<NetworkSettings>(cx);
            yard_i18n::init(cx);
            yard_i18n::set_system_locale_for_tests(cx, Some("en"));
            yard_ui::init(cx);
            yard_shell::bind_default_keys(cx);
            yard_ui::bind_text_input_keys(cx);
            let editor = Extension::new(cx, "settings_editor").unwrap();
            settings_editor::init(cx, &editor);
            let host = Extension::new(cx, "host").unwrap();
            host.register(cx, "host.card", &[], |_, _, _, cx| cx.new(|_| Card).into());
            host.place_root(cx, "root", "host.card");
            let capture = inputs.clone();
            cx.observe_new::<TextInput>(move |_, _, cx| capture.borrow_mut().push(cx.entity()))
                .detach();
        });
        let window = {
            let __yard_open = cx
                .update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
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
        cx.simulate_window_resize(window.into(), gpui::size(gpui::px(1000.), gpui::px(800.)));
        let mut f = Self {
            cx,
            window,
            temp,
            inputs,
            recorder,
            a11y_frames: A11yFrames::default(),
        };
        f.visual().simulate_accessibility_activation();
        f.draw();
        f.visual().dispatch_action(settings_editor::Open);
        f.draw();
        click(&mut f.visual(), "settings-nav:network");
        f.draw();
        f
    }
    fn draw(&mut self) {
        let mut visual = self.visual();
        self.a11y_frames.draw(&mut visual, 2);
    }
    fn visual(&self) -> VisualTestContext {
        VisualTestContext::from_window(self.window.into(), &self.cx)
    }
    fn text(&mut self) -> String {
        let mut visual = self.visual();
        read_input_text(
            self.window,
            &mut self.cx,
            &mut visual,
            "field:network.proxy",
        )
    }
    fn bytes(&self) -> Vec<u8> {
        fs::read(self.temp.path().join("settings.json")).unwrap()
    }
    fn replace_text(&mut self, text: &str) {
        let mut visual = self.visual();
        click(&mut visual, "field:network.proxy");
        visual.simulate_keystrokes(SELECT_ALL);
        visual.simulate_keystrokes("backspace");
        if !text.is_empty() {
            visual.simulate_input(text);
        }
        self.draw();
    }
    fn commit(&mut self) {
        self.visual().simulate_keystrokes("enter");
        self.draw();
    }
    fn drawn_lines(&mut self) -> Vec<String> {
        self.recorder.clear(&self.cx);
        self.draw();
        self.recorder.snapshot()
    }
    fn proxy_input(&self) -> Entity<TextInput> {
        let focus = self.visual().update(|window, cx| {
            settings_editor::debug_control_focus(window, cx, "field:network.proxy")
                .expect("proxy control is rendered")
        });
        let inputs: Vec<_> = self
            .inputs
            .borrow()
            .iter()
            .filter(|input| self.cx.read(|cx| input.read(cx).focus_handle(cx) == focus))
            .cloned()
            .collect();
        assert_eq!(
            inputs.len(),
            1,
            "one retained input owns the proxy selector"
        );
        inputs[0].clone()
    }
    fn proxy_node(&self) -> gpui::accesskit::Node {
        let mut visual = self.visual();
        let tree = a11y::draw_tree(&mut visual);
        let bounds = visual
            .debug_bounds("field:network.proxy")
            .expect("proxy control is rendered");
        let scale = visual.update(|w, _| f64::from(w.scale_factor()));
        let x = f64::from(f32::from(bounds.center().x)) * scale;
        let y = f64::from(f32::from(bounds.center().y)) * scale;
        let matches: Vec<_> = tree
            .nodes
            .iter()
            .map(|(_, node)| node)
            .filter(|node| {
                node.role() == gpui::Role::TextInput
                    && node
                        .bounds()
                        .is_some_and(|b| b.x0 <= x && x <= b.x1 && b.y0 <= y && y <= b.y1)
            })
            .collect();
        assert_eq!(matches.len(), 1, "one drawn TextInput at network.proxy");
        matches[0].clone()
    }
    fn assert_inline_refusal(&self, reason: &str) {
        let node = self.proxy_node();
        assert!(node.description().is_some_and(|text| text.contains(reason)));
        assert_eq!(node.invalid(), Some(gpui::accesskit::Invalid::True));
    }
    fn refusal_announcements(&mut self) -> Vec<(gpui::accesskit::NodeId, String)> {
        self.a11y_frames.record_pending(&mut self.visual());
        let frames = self.a11y_frames.drain();
        let live_nodes: Vec<_> = frames
            .iter()
            .flat_map(|t| &t.nodes)
            .filter(|(_, n)| n.live().is_some())
            .collect();
        let rendered = format!("{live_nodes:?}");
        for secret in [CREDENTIALS, "jane", "S3cret", "my#pass", "a/b"] {
            assert!(!rendered.contains(secret), "refusal toast exposed a value");
        }
        assert_eq!(
            self.visual()
                .update(|window, cx| yard_shell::toast_waiting_count(window, cx)),
            0,
            "a refused write must not queue a duplicate announcement"
        );
        let announcements: Vec<_> = live_nodes
            .into_iter()
            .filter(|(_, node)| node.live() == Some(gpui::accesskit::Live::Polite))
            .map(|(id, node)| {
                (
                    *id,
                    node.label().or(node.value()).unwrap_or_default().to_owned(),
                )
            })
            .collect();
        for (id, _) in &announcements {
            let first = frames
                .iter()
                .position(|t| {
                    t.nodes.iter().any(|(candidate, n)| {
                        candidate == id && n.live() == Some(gpui::accesskit::Live::Polite)
                    })
                })
                .unwrap();
            assert!(frames[first + 1..].iter().any(|t| {
                t.nodes.iter().any(|(candidate, n)| {
                    candidate == id && n.live() == Some(gpui::accesskit::Live::Off)
                })
            }));
        }
        self.draw();
        let redraws = self.a11y_frames.drain();
        assert!(
            redraws
                .iter()
                .flat_map(|t| &t.nodes)
                .all(|(_, n)| n.live() != Some(gpui::accesskit::Live::Polite)),
            "redraw adds no second Polite frame"
        );
        for (id, _) in &announcements {
            assert!(
                redraws
                    .iter()
                    .flat_map(|t| &t.nodes)
                    .any(|(candidate, n)| candidate == id
                        && n.live() == Some(gpui::accesskit::Live::Off))
            );
        }
        announcements
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.cx.quit();
        self.cx.run_until_parked();
    }
}

#[test]
fn typed_proxy_credentials_show_refusal_and_write_nothing() {
    let mut f = Fixture::new(None);
    let before = f.bytes();
    let mut visual = f.visual();
    click(&mut visual, "field:network.proxy");
    visual.simulate_keystrokes(SELECT_ALL);
    visual.simulate_input(CREDENTIALS);
    visual.simulate_keystrokes("enter");
    f.draw();
    assert_eq!(
        f.bytes(),
        before,
        "credential refusal must leave every file byte intact"
    );
    assert_eq!(
        f.text(),
        CREDENTIALS,
        "keep refused text so the user can correct it"
    );
    let reason = english_credential_reason();
    f.assert_inline_refusal(&reason);
    let announcements = f.refusal_announcements();
    assert_eq!(announcements.len(), 1);
    assert_eq!(announcements[0].1, reason);
}

#[test]
fn saved_proxy_credentials_are_masked_in_field_and_accessible_value() {
    assert_saved_masked(CREDENTIALS, Some(MASKED));
}

fn assert_saved_masked(saved: &str, exact: Option<&str>) {
    let mut f = Fixture::new(Some(saved));
    let before = f.bytes();
    let field = f.text();
    assert_eq!(
        f.inputs.borrow().len(),
        3,
        "the page has a search input, the network.proxy field input, and the network.no_proxy field input"
    );
    let _input = f.proxy_input();
    // Read the drawn AccessKit node for the proxy input.
    let accessible = f.proxy_node().value().unwrap().to_owned();
    if let Some(exact) = exact {
        assert_eq!(field, exact);
        assert_eq!(accessible, exact);
    }
    for value in [&field, &accessible] {
        for secret in ["jane", "S3cret", "my#pass", "a/b"] {
            assert!(!value.contains(secret), "saved secret exposed: {value}");
        }
        assert!(value.contains("•••@proxy.example:8080"), "{value}");
    }
    assert_eq!(
        f.bytes(),
        before,
        "viewing a saved password must not rewrite settings"
    );
}

#[test]
fn saved_extra_slash_credentials_are_masked() {
    assert_saved_masked("http:///jane:S3cret@proxy.example:8080", None);
}

#[test]
fn saved_missing_slashes_credentials_are_masked() {
    assert_saved_masked("http:jane:S3cret@proxy.example:8080", None);
}

#[test]
fn saved_hash_in_password_is_masked() {
    assert_saved_masked("http://jane:my#pass@proxy.example:8080", None);
}

#[test]
fn saved_slash_in_password_is_masked() {
    assert_saved_masked("http://jane:a/b@proxy.example:8080", None);
}

#[test]
fn saved_backslash_credentials_are_masked() {
    assert_saved_masked(r"http:\\jane:S3cret@proxy.example:8080", None);
}

fn catalog_text(locale: &str, key: &str) -> Option<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("locales")
        .join(format!("{locale}.json"));
    let catalog: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    catalog[key].as_str().map(str::to_owned)
}

fn english_credential_reason() -> String {
    catalog_text("en", "error.proxy_credentials").unwrap_or_else(|| REASON.into())
}

fn assert_restoring_saved_text_clears_error(saved: Option<&str>, blur: bool) {
    let mut f = Fixture::new(saved);
    let before = f.bytes();
    f.replace_text(CREDENTIALS);
    f.commit();
    let reason = english_credential_reason();
    f.assert_inline_refusal(&reason);
    let announcements = f.refusal_announcements();
    assert_eq!(announcements.len(), 1, "one announcement per refused write");
    assert_eq!(announcements[0].1, reason);
    assert_eq!(f.bytes(), before);
    f.replace_text(saved.unwrap_or_default());
    if blur {
        f.visual().simulate_keystrokes("tab");
        f.draw();
    } else {
        f.commit();
    }
    assert_eq!(f.text(), saved.unwrap_or_default());
    assert_eq!(f.bytes(), before, "restoring saved text must not write");
    let node = f.proxy_node();
    assert!(
        node.description()
            .is_none_or(|text| !text.contains(&reason)),
        "stale inline refusal remains after restoring saved text: {node:?}"
    );
    assert_ne!(node.invalid(), Some(gpui::accesskit::Invalid::True));
    assert_eq!(
        f.refusal_announcements(),
        Vec::new(),
        "restoring or redrawing the field must not announce the refusal again"
    );
}

#[test]
fn restoring_saved_proxy_on_enter_clears_error_without_writing() {
    assert_restoring_saved_text_clears_error(Some("http://proxy.example:8080"), false);
}

#[test]
fn restoring_saved_proxy_on_blur_clears_error_without_writing() {
    assert_restoring_saved_text_clears_error(Some("http://proxy.example:8080"), true);
}

#[test]
fn clearing_absent_proxy_on_enter_clears_error_without_writing() {
    assert_restoring_saved_text_clears_error(None, false);
}

#[test]
fn clearing_absent_proxy_on_blur_clears_error_without_writing() {
    assert_restoring_saved_text_clears_error(None, true);
}

fn assert_vietnamese_refusal(value: &str, key: &str, english: &str) {
    let mut f = Fixture::with_locale(None, "vi");
    assert_eq!(f.cx.read(yard_i18n::locale).as_ref(), "vi");
    let before = f.bytes();
    f.replace_text(value);
    f.commit();
    assert_eq!(f.bytes(), before);
    let lines = f.drawn_lines();
    assert!(
        lines
            .iter()
            .all(|line| !line.contains(english) && !line.contains("network.proxy")),
        "refusal must be localized without an internal setting key: {lines:?}"
    );
    let expected = catalog_text("vi", key)
        .unwrap_or_else(|| panic!("Vietnamese catalog must define settings_editor.{key}"));
    assert_ne!(expected, english);
    assert!(
        lines.contains(&expected),
        "expected {expected:?}: {lines:?}"
    );
    if let Some(english_catalog) = catalog_text("en", key) {
        assert_ne!(expected, english_catalog);
        assert!(!lines.contains(&english_catalog));
    }
}

#[test]
fn credential_refusal_uses_vietnamese_catalog() {
    assert_vietnamese_refusal(CREDENTIALS, "error.proxy_credentials", REASON);
}

#[test]
fn invalid_proxy_refusal_uses_vietnamese_catalog() {
    assert_vietnamese_refusal(
        "not a proxy URL",
        "error.proxy_invalid",
        "invalid network.proxy URL",
    );
}
use gpui::{
    Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId, LineLayout, NoopTextSystem,
    Pixels, PlatformTextSystem, RenderGlyphParams, Result, Size, TextRenderingMode,
};
use std::borrow::Cow;
#[derive(Clone, Default)]
struct RecordingTextSystem {
    lines: RecordedLines,
}
type RecordedLines = Arc<Mutex<Vec<String>>>;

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
