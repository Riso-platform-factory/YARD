use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, DevicePixels, Element, Entity, Font, FontId,
    FontMetrics, FontRun, GlyphId, IntoElement, LineLayout, Modifiers, NoopTextSystem, Pixels,
    PlatformTextSystem, Render, RenderGlyphParams, Result, Role, Size, Styled, TestAppContext,
    TestDispatcher, TextRenderingMode, VisualTestContext, WindowHandle, WindowOptions, accesskit,
    px, size,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    borrow::Cow,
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
use yard_settings::{Settings, WriteOutcome};
use yard_shell::{Extension, Shell};
use yard_ui::TextInput;

#[cfg(target_os = "macos")]
const SELECT_ALL: &str = "cmd-a";
#[cfg(not(target_os = "macos"))]
const SELECT_ALL: &str = "ctrl-a";

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-settings-editor-i18n-{}-{}-{nanos:x}",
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

struct CatalogPair {
    en: Map<String, Value>,
    vi: Map<String, Value>,
}

impl CatalogPair {
    fn load() -> Self {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("locales");
        let en: Value =
            serde_json::from_str(&fs::read_to_string(root.join("en.json")).expect("en.json"))
                .expect("valid en.json");
        let vi: Value =
            serde_json::from_str(&fs::read_to_string(root.join("vi.json")).expect("vi.json"))
                .expect("valid vi.json");
        Self {
            en: en.as_object().expect("en.json object").clone(),
            vi: vi.as_object().expect("vi.json object").clone(),
        }
    }

    fn pair(&self, key: &str) -> (String, String) {
        let en = self
            .en
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("en.json missing string for {key:?}"))
            .to_owned();
        let vi = self
            .vi
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("vi.json missing string for {key:?}"))
            .to_owned();
        assert_ne!(
            vi, en,
            "settings_editor.{key} must have a distinct Vietnamese translation"
        );
        (en, vi)
    }

    fn vi_for_en(&self, en_text: &str) -> Vec<String> {
        let matches: Vec<String> = self
            .en
            .iter()
            .filter(|(_, value)| value.as_str() == Some(en_text))
            .map(|(key, _)| {
                let vi = self
                    .vi
                    .get(key)
                    .and_then(Value::as_str)
                    .unwrap_or_else(|| panic!("vi.json missing string for {key:?}"))
                    .to_owned();
                assert_ne!(
                    vi, en_text,
                    "settings_editor.{key} must have a distinct Vietnamese translation"
                );
                vi
            })
            .collect();
        assert!(
            !matches.is_empty(),
            "settings_editor/locales/en.json must define a key for {en_text:?}"
        );
        matches
    }

    fn vi_for_template(&self, sample: &str, expected_en: &str) -> Vec<String> {
        let matches: Vec<String> = self
            .en
            .iter()
            .filter_map(|(key, value)| {
                let en_str = value.as_str()?;
                let (_, rest) = en_str.split_once('{')?;
                let (placeholder, _) = rest.split_once('}')?;
                let token = format!("{{{placeholder}}}");
                (en_str.replace(&token, sample) == expected_en).then(|| {
                    let vi_template = self
                        .vi
                        .get(key)
                        .and_then(Value::as_str)
                        .unwrap_or_else(|| panic!("vi.json missing string for {key:?}"));
                    let rendered = vi_template.replace(&token, sample);
                    assert_ne!(
                        rendered, expected_en,
                        "settings_editor.{key} must translate {expected_en:?} into Vietnamese"
                    );
                    rendered
                })
            })
            .collect();
        assert!(
            !matches.is_empty(),
            "settings_editor/locales/en.json must define a template producing {expected_en:?} for {sample:?}"
        );
        matches
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Order {
    Name,
    Date,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Sample {
    /// Sort order (nullable so "Use default" is rendered directly on the dropdown trigger).
    sort: Option<Order>,
    /// Items per page (bounded so entering 0 shows a refusal message).
    #[schemars(range(min = 1, max = 100))]
    page_size: u32,
}

impl Default for Sample {
    fn default() -> Self {
        Self {
            sort: None,
            page_size: 10,
        }
    }
}

impl Settings for Sample {
    const KEY: &'static str = "sample";
}

struct Card;

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().size_full()
    }
}

fn draw_frames(window: WindowHandle<Shell>, cx: &mut TestAppContext, frames: usize) {
    for _ in 0..frames {
        AnyWindowHandle::from(window)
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
    visual.simulate_click(bounds.center(), Modifiers::default());
}

#[test]
fn settings_editor_opens_in_vietnamese_and_switches_live_to_english_without_reopening() {
    let catalogs = CatalogPair::load();
    let vi_title = catalogs.vi_for_en("Settings");
    let vi_modified = catalogs.vi_for_en("Modified");
    let vi_reset = catalogs.vi_for_en("Reset");
    let vi_use_default = catalogs.vi_for_en("Use default");
    let vi_refusal = catalogs.vi_for_template("1", "Enter a number of at least 1.");

    let temp = TempDir::new();
    let settings_path = temp.path().join("settings.json");
    fs::write(
        &settings_path,
        r#"{
  "language": { "locale": "vi" },
  "sample": { "page_size": 30 }
}
"#,
    )
    .unwrap();

    let recorder = RecordingTextSystem::default();
    let mut cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(recorder.clone()),
    );

    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings_path);
        yard_i18n::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, None);
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_ui::bind_text_input_keys(cx);

        let editor = Extension::new(cx, "settings_editor").unwrap();
        settings_editor::init(cx, &editor);

        let sample = Extension::new(cx, "sample").unwrap();
        sample.register_editable_settings::<Sample>(cx);
        sample.register(cx, "sample.card", &[], |_, _, _, cx| {
            cx.new(|_| Card).into()
        });
        sample.place_root(cx, "root", "sample.card");
    });

    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), "vi"));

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
    cx.simulate_window_resize(window.into(), size(px(1000.), px(800.)));
    draw_frames(window, &mut cx, 1);

    let mut visual = VisualTestContext::from_window(window.into(), &cx);
    visual.dispatch_action(settings_editor::Open);
    draw_frames(window, &mut cx, 2);
    assert!(
        visual.update(|window, cx| !yard_shell::has_modal(window, cx)
            && !yard_shell::open_pages(window, cx).is_empty()),
        "settings editor modal is open"
    );
    click(&mut visual, "settings-nav:app:sample");
    draw_frames(window, &mut cx, 1);

    // Enter 0 in page_size (min = 1) to trigger a refusal message while open in `vi`.
    click(&mut visual, "field:sample.page_size");
    draw_frames(window, &mut cx, 1);
    visual.simulate_keystrokes(SELECT_ALL);
    visual.simulate_input("0");
    visual.simulate_keystrokes("enter");
    draw_frames(window, &mut cx, 2);

    recorder.clear(&cx);
    draw_frames(window, &mut cx, 1);
    let vi_lines = recorder.snapshot();

    for (name, vi_candidates, en_text) in [
        ("title", &vi_title, "Settings"),
        ("Modified", &vi_modified, "Modified"),
        ("Reset", &vi_reset, "Reset"),
        ("Use default", &vi_use_default, "Use default"),
        (
            "refusal message",
            &vi_refusal,
            "Enter a number of at least 1.",
        ),
    ] {
        assert!(
            vi_candidates.iter().any(|vi| vi_lines.contains(vi)),
            "in vi, settings editor must show {name} in Vietnamese ({vi_candidates:?}), got {vi_lines:?}"
        );
        assert!(
            !vi_lines.iter().any(|line| line == en_text),
            "in vi, settings editor must not show English {name} ({en_text:?}), got {vi_lines:?}"
        );
    }

    // Switch to English while the settings editor stays open (without reopening).
    let task = cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!("en")));
    let outcome = settle(&cx, task);
    assert_eq!(outcome, WriteOutcome::Written);
    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), "en"));
    assert!(
        visual.update(|window, cx| !yard_shell::has_modal(window, cx)
            && !yard_shell::open_pages(window, cx).is_empty()),
        "settings editor remains open across live language change"
    );

    recorder.clear(&cx);
    draw_frames(window, &mut cx, 1);
    let en_lines = recorder.snapshot();

    for (name, vi_candidates, en_text) in [
        ("title", &vi_title, "Settings"),
        ("Modified", &vi_modified, "Modified"),
        ("Reset", &vi_reset, "Reset"),
        ("Use default", &vi_use_default, "Use default"),
        (
            "refusal message",
            &vi_refusal,
            "Enter a number of at least 1.",
        ),
    ] {
        assert!(
            en_lines.iter().any(|line| line == en_text),
            "after switching live to en, settings editor must show {name} ({en_text:?}), got {en_lines:?}"
        );
        assert!(
            vi_candidates.iter().all(|vi| !en_lines.contains(vi)),
            "after switching live to en, settings editor must not keep Vietnamese {name} ({vi_candidates:?}), got {en_lines:?}"
        );
    }
}

fn assert_lines_match_locale(
    lines: &[String],
    locale: &str,
    entries: &[(&str, (String, String))],
    context: &str,
) {
    for (key, (en, vi)) in entries {
        let (expected, unexpected) = if locale == "vi" {
            (vi.as_str(), en.as_str())
        } else {
            (en.as_str(), vi.as_str())
        };
        assert!(
            lines.iter().any(|line| line == expected),
            "{context} ({locale}): expected {key:?} ({expected:?}) to render, got {lines:?}"
        );
        assert!(
            !lines.iter().any(|line| line == unexpected),
            "{context} ({locale}): {key:?} must not show other language ({unexpected:?}), got {lines:?}"
        );
    }
}

#[test]
fn builtin_language_and_theme_sections_show_vietnamese_and_switch_live() {
    let catalogs = CatalogPair::load();
    let language_entries: Vec<(&str, (String, String))> = [
        "subgroup.general.language",
        "field.language.locale",
        "help.language.locale",
    ]
    .into_iter()
    .map(|key| (key, catalogs.pair(key)))
    .collect();
    let theme_entries: Vec<(&str, (String, String))> = [
        "subgroup.appearance.theme",
        "field.theme.mode",
        "field.theme.dark",
        "field.theme.light",
        "field.theme.product_icon_theme",
        "field.theme.ui_font_family",
        "field.theme.code_font_family",
        "field.theme.font_fallbacks",
        "field.theme.ui_font_size",
        "field.theme.ui_density",
        "help.theme.mode",
        "help.theme.dark",
        "help.theme.light",
        "help.theme.product_icon_theme",
        "help.theme.ui_font_family",
        "help.theme.code_font_family",
        "help.theme.font_fallbacks",
        "help.theme.ui_font_size",
        "help.theme.ui_density",
    ]
    .into_iter()
    .map(|key| (key, catalogs.pair(key)))
    .collect();

    let temp = TempDir::new();
    let settings_path = temp.path().join("settings.json");
    fs::write(&settings_path, "{\"language\": {\"locale\": \"vi\"}}\n").unwrap();

    let recorder = RecordingTextSystem::default();
    let mut cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(recorder.clone()),
    );

    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings_path);
        yard_i18n::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, None);
        yard_ui::init(cx);
        yard_ui::apply_theme_setting(cx);
        yard_ui::describe_theme_settings(cx);
        yard_shell::bind_default_keys(cx);
        yard_ui::bind_text_input_keys(cx);

        let editor = Extension::new(cx, "settings_editor").unwrap();
        settings_editor::init(cx, &editor);

        let host = Extension::new(cx, "host").unwrap();
        host.register(cx, "host.card", &[], |_, _, _, cx| cx.new(|_| Card).into());
        host.place_root(cx, "root", "host.card");
    });

    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), "vi"));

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
    cx.simulate_window_resize(window.into(), size(px(1000.), px(900.)));
    draw_frames(window, &mut cx, 1);

    let mut visual = VisualTestContext::from_window(window.into(), &cx);
    visual.dispatch_action(settings_editor::Open);
    draw_frames(window, &mut cx, 2);
    assert!(
        visual.update(|window, cx| !yard_shell::has_modal(window, cx)
            && !yard_shell::open_pages(window, cx).is_empty()),
        "settings editor modal is open"
    );

    // 1. Built-in `language` section renders in Vietnamese and switches live to English.
    click(&mut visual, "settings-nav:general");
    draw_frames(window, &mut cx, 1);

    recorder.clear(&cx);
    draw_frames(window, &mut cx, 1);
    assert_lines_match_locale(
        &recorder.snapshot(),
        "vi",
        &language_entries,
        "language section in vi",
    );

    let task = cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!("en")));
    let outcome = settle(&cx, task);
    assert_eq!(outcome, WriteOutcome::Written);
    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), "en"));
    assert!(
        visual.update(|window, cx| !yard_shell::has_modal(window, cx)
            && !yard_shell::open_pages(window, cx).is_empty()),
        "settings editor stays open across live switch on language section"
    );

    recorder.clear(&cx);
    draw_frames(window, &mut cx, 1);
    assert_lines_match_locale(
        &recorder.snapshot(),
        "en",
        &language_entries,
        "language section switched live to en",
    );

    // 2. Built-in `theme` section renders in Vietnamese and switches live to English.
    let task = cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!("vi")));
    let outcome = settle(&cx, task);
    assert_eq!(outcome, WriteOutcome::Written);
    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), "vi"));

    click(&mut visual, "settings-nav:appearance");
    draw_frames(window, &mut cx, 1);

    recorder.clear(&cx);
    draw_frames(window, &mut cx, 1);
    assert_lines_match_locale(
        &recorder.snapshot(),
        "vi",
        &theme_entries,
        "theme section in vi",
    );

    let task = cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!("en")));
    let outcome = settle(&cx, task);
    assert_eq!(outcome, WriteOutcome::Written);
    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), "en"));
    assert!(
        visual.update(|window, cx| !yard_shell::has_modal(window, cx)
            && !yard_shell::open_pages(window, cx).is_empty()),
        "settings editor stays open across live switch on theme section"
    );

    recorder.clear(&cx);
    draw_frames(window, &mut cx, 1);
    assert_lines_match_locale(
        &recorder.snapshot(),
        "en",
        &theme_entries,
        "theme section switched live to en",
    );
}

fn text_input_accessible_name(
    input: &Entity<TextInput>,
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
) -> String {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            input.update(cx, |input, cx| {
                let element = input.render(window, cx).into_element();
                assert_eq!(element.a11y_role(), Some(Role::TextInput));
                let mut node = accesskit::Node::new(Role::TextInput);
                element.write_a11y_info(&mut node);
                node.label()
                    .expect("TextInput writes an AccessKit accessible name")
                    .to_owned()
            })
        })
        .unwrap()
}

#[test]
fn retained_text_input_accessible_name_follows_live_language_switch() {
    #[derive(Default, Deserialize, Serialize, JsonSchema)]
    #[schemars(extend("x-yard-page" = "network", "x-yard-groups" = [
        {"key": "proxy", "fields": ["proxy"]}
    ]))]
    struct Network {
        proxy: Option<String>,
    }

    impl Settings for Network {
        const KEY: &'static str = "network";
    }

    let catalogs = CatalogPair::load();
    let (en_proxy, vi_proxy) = catalogs.pair("field.network.proxy");
    assert_eq!(vi_proxy, "Máy chủ proxy");
    assert_eq!(en_proxy, "Proxy");

    let temp = TempDir::new();
    let settings_path = temp.path().join("settings.json");
    let initial_proxy = "http://localhost:8080";
    let updated_proxy = "http://localhost:8081";
    fs::write(
        &settings_path,
        json!({"language": {"locale": "vi"}, "network": {"proxy": initial_proxy}}).to_string(),
    )
    .unwrap();

    let mut cx = TestAppContext::build(TestDispatcher::new(0), None);
    let created_inputs: Rc<RefCell<Vec<Entity<TextInput>>>> = Rc::default();

    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings_path);
        yard_settings::register_described::<Network>(cx);
        yard_i18n::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, None);
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_ui::bind_text_input_keys(cx);

        let editor = Extension::new(cx, "settings_editor").unwrap();
        settings_editor::init(cx, &editor);

        let host = Extension::new(cx, "host").unwrap();
        host.register(cx, "host.card", &[], |_, _, _, cx| cx.new(|_| Card).into());
        host.place_root(cx, "root", "host.card");

        let captured = Rc::clone(&created_inputs);
        cx.observe_new::<TextInput>(move |_, _, cx| {
            captured.borrow_mut().push(cx.entity());
        })
        .detach();
    });

    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), "vi"));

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
    cx.simulate_window_resize(window.into(), size(px(1000.), px(900.)));
    draw_frames(window, &mut cx, 1);

    let mut visual = VisualTestContext::from_window(window.into(), &cx);
    visual.dispatch_action(settings_editor::Open);
    draw_frames(window, &mut cx, 2);
    assert!(
        visual.update(|window, cx| !yard_shell::has_modal(window, cx)
            && !yard_shell::open_pages(window, cx).is_empty()),
        "settings editor modal is open"
    );

    click(&mut visual, "settings-nav:network");
    draw_frames(window, &mut cx, 1);

    assert_eq!(
        created_inputs.borrow().len(),
        2,
        "the page creates its search input and one field input for network.proxy"
    );
    let proxy_inputs: Vec<_> = created_inputs
        .borrow()
        .iter()
        .filter(|input| input.read_with(&cx, |input, _| input.text() == initial_proxy))
        .cloned()
        .collect();
    assert_eq!(
        proxy_inputs.len(),
        1,
        "exactly one input edits network.proxy"
    );
    let proxy_input = proxy_inputs[0].clone();
    proxy_input.read_with(&cx, |input, _| assert_eq!(input.text(), initial_proxy));
    assert_eq!(
        text_input_accessible_name(&proxy_input, window, &mut cx),
        vi_proxy,
        "in vi, retained TextInput accessible name must be Vietnamese"
    );

    // Switch live to English while the editor stays open and retains the same TextInput.
    let (proxy_task, locale_task) = cx.update(|cx| {
        (
            yard_settings::write_value(cx, "network", "proxy", json!(updated_proxy)),
            yard_settings::write_value(cx, "language", "locale", json!("en")),
        )
    });
    assert_eq!(settle(&cx, proxy_task), WriteOutcome::Written);
    assert_eq!(settle(&cx, locale_task), WriteOutcome::Written);
    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), "en"));
    draw_frames(window, &mut cx, 1);
    assert!(
        visual.update(|window, cx| !yard_shell::has_modal(window, cx)
            && !yard_shell::open_pages(window, cx).is_empty()),
        "settings editor stays open across live language switch"
    );
    assert_eq!(
        created_inputs.borrow().len(),
        2,
        "live language switch retains both search and field inputs instead of recreating them"
    );
    proxy_input.read_with(&cx, |input, _| assert_eq!(input.text(), updated_proxy));
    assert_eq!(
        text_input_accessible_name(&proxy_input, window, &mut cx),
        en_proxy,
        "after switching live to en, retained TextInput accessible name must update to English"
    );

    // Switch live back to Vietnamese to confirm repeated live updates on the same retained input.
    let task = cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!("vi")));
    assert_eq!(settle(&cx, task), WriteOutcome::Written);
    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), "vi"));
    draw_frames(window, &mut cx, 1);
    assert_eq!(
        created_inputs.borrow().len(),
        2,
        "second live language switch still retains both search and field inputs"
    );
    assert_eq!(
        text_input_accessible_name(&proxy_input, window, &mut cx),
        vi_proxy,
        "after switching live back to vi, retained TextInput accessible name must return to Vietnamese"
    );
}

fn settle<T: 'static>(cx: &TestAppContext, task: gpui::Task<T>) -> T {
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    slot.borrow_mut().take().expect("task did not complete")
}
