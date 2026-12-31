//! Settings page checks for `network.no_proxy`:
//! - the field appears under `network.proxy` with localized label and help in English
//!   and Vietnamese;
//! - editing writes `network.no_proxy` and resetting clears it;
//! - `network.no_proxy` remains editable while `network.proxy` is managed.

use gpui::{
    AppContext, Bounds, ClipboardItem, DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId,
    IntoElement, LineLayout, NoopTextSystem, Pixels, PlatformTextSystem, RenderGlyphParams, Result,
    Size, Styled, TestAppContext, TextRenderingMode, VisualTestContext,
};
use serde_json::{Value, json};
use std::{
    borrow::Cow,
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};
use yard_settings::{PolicyRead, PolicySource};
use yard_shell::{Extension, yard_http::NetworkSettings};

const MANAGED_PROXY: &str = "http://managed-proxy.internal:8473";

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
            "yard-settings-no-proxy-{}-{}-{nanos:x}",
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

struct ManagedProxySource;

impl PolicySource for ManagedProxySource {
    fn name(&self) -> &'static str {
        "fake-managed-proxy"
    }

    fn read(&self) -> PolicyRead {
        PolicyRead::Loaded(BTreeMap::from([("ProxyUrl".into(), json!(MANAGED_PROXY))]))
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

fn catalog_text(locale: &str, key: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("locales")
        .join(format!("{locale}.json"));
    let catalog: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    catalog[key]
        .as_str()
        .unwrap_or_else(|| panic!("{locale}.json must define {key:?}"))
        .to_owned()
}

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

struct Fixture {
    cx: TestAppContext,
    window: gpui::WindowHandle<yard_shell::Shell>,
    temp: TempDir,
    recorder: RecordingTextSystem,
}

impl Fixture {
    fn new(locale: &str, managed_proxy: bool) -> Self {
        let temp = TempDir::new();
        let path = temp.path().join("settings.json");
        fs::write(&path, json!({"language": {"locale": locale}}).to_string()).unwrap();
        let recorder = RecordingTextSystem::default();
        let cx = TestAppContext::build_with_text_system(
            gpui::TestDispatcher::new(0),
            None,
            Arc::new(recorder.clone()),
        );
        cx.update(|cx| {
            yard_settings::init(cx);
            if managed_proxy {
                yard_settings::load_policies(cx, &ManagedProxySource);
            }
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
            recorder,
        };
        f.visual().update(yard_ui::debug_enable_production_a11y);
        f.draw();
        f.visual().dispatch_action(settings_editor::Open);
        f.draw();
        click(&mut f.visual(), "settings-nav:network");
        f.draw();
        f
    }

    fn draw(&mut self) {
        draw_frames(self.window, &mut self.cx, 2);
    }

    fn visual(&self) -> VisualTestContext {
        VisualTestContext::from_window(self.window.into(), &self.cx)
    }

    fn drawn_lines(&mut self) -> Vec<String> {
        self.recorder.clear(&self.cx);
        self.draw();
        self.recorder.snapshot()
    }

    fn saved_json(&self) -> Value {
        let bytes = fs::read(self.temp.path().join("settings.json")).unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    fn set_no_proxy(&mut self, value: &str) {
        let mut visual = self.visual();
        click(&mut visual, "field:network.no_proxy");
        visual.simulate_keystrokes(SELECT_ALL);
        visual.simulate_keystrokes("backspace");
        if !value.is_empty() {
            visual.simulate_input(value);
        }
        visual.simulate_keystrokes("enter");
        self.draw();
    }

    fn no_proxy_text(&mut self) -> String {
        let mut visual = self.visual();
        read_input_text(
            self.window,
            &mut self.cx,
            &mut visual,
            "field:network.no_proxy",
        )
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.cx.quit();
        self.cx.run_until_parked();
    }
}

#[test]
fn network_no_proxy_field_has_en_and_vi_labels_and_writes_and_resets() {
    let en_label = catalog_text("en", "field.network.no_proxy");
    let vi_label = catalog_text("vi", "field.network.no_proxy");
    let en_help = catalog_text("en", "help.network.no_proxy");
    let vi_help = catalog_text("vi", "help.network.no_proxy");
    assert!(!en_label.is_empty() && !vi_label.is_empty() && en_label != vi_label);
    assert!(!en_help.is_empty() && !vi_help.is_empty() && en_help != vi_help);

    let mut f = Fixture::new("en", false);
    let proxy_bounds = f
        .visual()
        .debug_bounds("field:network.proxy")
        .expect("network.proxy field has bounds");
    let no_proxy_bounds = f
        .visual()
        .debug_bounds("field:network.no_proxy")
        .expect("network.no_proxy field has bounds");
    assert!(
        no_proxy_bounds.top() >= proxy_bounds.bottom(),
        "network.no_proxy ({no_proxy_bounds:?}) must sit below network.proxy ({proxy_bounds:?})"
    );
    let en_lines = f.drawn_lines();
    assert!(
        en_lines.iter().any(|line| line.contains(&en_label)),
        "expected English label {en_label:?}: {en_lines:?}"
    );
    assert!(
        en_lines.iter().any(|line| line.contains(&en_help)),
        "expected English help {en_help:?}: {en_lines:?}"
    );

    let sample = "localhost, *.internal.example, 10.0.0.0/8";
    f.set_no_proxy(sample);
    assert_eq!(f.saved_json()["network"]["no_proxy"], json!(sample));
    assert_eq!(f.no_proxy_text(), sample);

    click(&mut f.visual(), "reset:network.no_proxy");
    f.draw();
    let after_reset = &f.saved_json()["network"]["no_proxy"];
    assert!(
        after_reset.is_null(),
        "reset must clear network.no_proxy, got {after_reset:?}"
    );
    assert_eq!(f.no_proxy_text(), "");

    let mut vi = Fixture::new("vi", false);
    let vi_lines = vi.drawn_lines();
    assert!(
        vi_lines.iter().any(|line| line.contains(&vi_label)),
        "expected Vietnamese label {vi_label:?}: {vi_lines:?}"
    );
    assert!(
        vi_lines.iter().any(|line| line.contains(&vi_help)),
        "expected Vietnamese help {vi_help:?}: {vi_lines:?}"
    );
    assert!(
        !vi_lines.contains(&en_label),
        "Vietnamese page must not render English label {en_label:?}: {vi_lines:?}"
    );
}

#[test]
fn network_no_proxy_stays_editable_while_proxy_is_managed() {
    let mut f = Fixture::new("en", true);
    assert!(
        f.visual().debug_bounds("managed:network.proxy").is_some(),
        "managed proxy row must be shown"
    );
    assert!(
        f.visual()
            .debug_bounds("managed:network.no_proxy")
            .is_none(),
        "network.no_proxy must not be marked managed"
    );
    assert!(
        f.visual().debug_bounds("field:network.no_proxy").is_some(),
        "network.no_proxy field must remain rendered while proxy is managed"
    );

    f.set_no_proxy("internal.example");
    assert_eq!(
        f.saved_json()["network"]["no_proxy"],
        json!("internal.example")
    );
    assert_eq!(f.no_proxy_text(), "internal.example");
    assert!(
        f.cx.read(|cx| yard_settings::is_managed(cx, "network", "proxy")),
        "editing network.no_proxy must leave network.proxy managed"
    );
}
