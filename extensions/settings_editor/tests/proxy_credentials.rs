use gpui::{
    AppContext, ClipboardItem, Entity, IntoElement, Styled, TestAppContext, VisualTestContext,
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
        let window = cx.update(|cx| {
            cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell)
                .unwrap()
        });
        cx.simulate_window_resize(window.into(), gpui::size(gpui::px(1000.), gpui::px(800.)));
        let mut f = Self {
            cx,
            window,
            temp,
            inputs,
            recorder,
        };
        f.draw();
        f.visual().dispatch_action(settings_editor::Open);
        f.draw();
        click(&mut f.visual(), "section:network");
        f.draw();
        f
    }
    fn draw(&mut self) {
        draw_frames(self.window, &mut self.cx, 2);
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
    f.recorder.clear(&f.cx);
    f.draw();
    let lines = f.recorder.snapshot().join("\n");
    assert!(
        lines.contains(&english_credential_reason()),
        "refusal reason must be drawn under the field: {lines}"
    );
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
        1,
        "network.proxy is the editor's only text input"
    );
    let input = f.inputs.borrow()[0].clone();
    // This is the real retained editor TextInput's AccessKit value, not a fixture input.
    let accessible =
        f.cx.read(|cx| input.read(cx).a11y_node().value().unwrap().to_owned());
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
    assert!(f.drawn_lines().iter().any(|line| line.contains(&reason)));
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
    let lines = f.drawn_lines();
    assert!(
        lines.iter().all(|line| !line.contains(&reason)),
        "stale refusal remains after restoring saved text: {lines:?}"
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
