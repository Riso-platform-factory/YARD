#[allow(dead_code)]
#[path = "../../../crates/yard_ui/tests/support/a11y.rs"]
mod a11y;

use gpui::{
    Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId, Modifiers, NoopTextSystem,
    Pixels, PlatformTextSystem, RenderGlyphParams, Result, Role, Size, TestAppContext,
    TestDispatcher, TextRenderingMode, VisualTestContext, WindowOptions,
    accesskit::{Invalid, Node, TreeUpdate},
    px, size,
};
use serde_json::{Value, json};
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
    time::Duration,
};
use yard_shell::Extension;

#[cfg(target_os = "macos")]
const SELECT_ALL: &str = "cmd-a";
#[cfg(not(target_os = "macos"))]
const SELECT_ALL: &str = "ctrl-a";

const EN_UI_TITLE: &str = "UI font family";
const EN_CODE_TITLE: &str = "Code font family";
const EN_CODE_HELP: &str = "The font family used for code.";
const EN_CODE_MISSING: &str = "Nope Mono is not installed. Lilex is used instead.";
const EN_UI_MISSING: &str = "Nope Sans is not installed. IBM Plex Sans is used instead.";
#[cfg(unix)]
const EN_WRITE_ERROR: &str = "Could not save settings.json.";

const VI_CODE_TITLE: &str = "Phông chữ cho mã";
const VI_CODE_HELP: &str = "Phông chữ dùng cho mã.";
const VI_CODE_MISSING: &str = "Chưa cài Nope Mono. Đang dùng Lilex.";

#[derive(Clone)]
struct FontRecordingTextSystem {
    installed: Vec<String>,
    lines: Arc<Mutex<Vec<String>>>,
}

impl FontRecordingTextSystem {
    fn new(installed: &[&str]) -> Self {
        Self {
            installed: installed.iter().map(|name| (*name).to_owned()).collect(),
            lines: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn clear_lines(&self, cx: &mut VisualTestContext) {
        self.lines.lock().unwrap_or_else(|e| e.into_inner()).clear();
        cx.update(|_, cx| cx.text_system().add_fonts(vec![]).unwrap());
    }

    fn snapshot(&self) -> Vec<String> {
        self.lines.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl PlatformTextSystem for FontRecordingTextSystem {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        NoopTextSystem.add_fonts(fonts)
    }

    fn all_font_names(&self) -> Vec<String> {
        self.installed.clone()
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

    fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> gpui::LineLayout {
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

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "settings-editor-code-font-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
        }
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Fixture {
    #[cfg_attr(
        not(unix),
        expect(dead_code, reason = "dropping it deletes the folder")
    )]
    temp: TempDir,
    settings: PathBuf,
    recorder: FontRecordingTextSystem,
    visual: VisualTestContext,
}

impl Fixture {
    fn open(initial: &str, installed: &[&str]) -> Self {
        let temp = TempDir::new();
        let settings = temp.0.join("settings.json");
        fs::write(&settings, initial).unwrap();
        let recorder = FontRecordingTextSystem::new(installed);
        let cx = TestAppContext::build_with_text_system(
            TestDispatcher::new(0),
            None,
            Arc::new(recorder.clone()),
        );
        cx.update(|cx| {
            yard_settings::init(cx);
            yard_settings::load(cx, settings.clone());
            yard_settings::watch(cx);
            yard_i18n::init(cx);
            yard_i18n::set_system_locale_for_tests(cx, Some("en"));
            yard_ui::init(cx);
            yard_ui::apply_theme_setting(cx);
            yard_ui::describe_theme_settings(cx);
            yard_shell::bind_default_keys(cx);
            yard_ui::bind_text_input_keys(cx);
            let editor = Extension::new(cx, "settings_editor").unwrap();
            settings_editor::init(cx, &editor);
        });
        let open_task =
            cx.update(|cx| cx.open_window(WindowOptions::default(), yard_shell::new_shell));
        let slot = Rc::new(RefCell::new(None));
        let out = slot.clone();
        cx.update(|cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(open_task.await);
            })
            .detach();
        });
        cx.run_until_parked();
        let window = slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap();
        cx.simulate_window_resize(window.into(), size(px(1100.), px(900.)));
        let mut visual = VisualTestContext::from_window(window.into(), &cx);
        visual.simulate_accessibility_activation();
        visual.dispatch_action(settings_editor::Open);
        let mut fixture = Self {
            temp,
            settings,
            recorder,
            visual,
        };
        fixture.draw();
        fixture.click("settings-nav:appearance");
        fixture
    }

    fn draw(&mut self) {
        self.visual.run_until_parked();
        for _ in 0..3 {
            self.visual.update(|window, _| window.refresh());
            self.visual.run_until_parked();
        }
    }

    fn bounds(&mut self, selector: &'static str) -> Bounds<Pixels> {
        self.visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing {selector}"))
    }

    fn click(&mut self, selector: &'static str) {
        let bounds = self.bounds(selector);
        self.visual
            .simulate_click(bounds.center(), Modifiers::default());
        self.draw();
    }

    fn choose_font(&mut self, selector: &'static str, font: &str) {
        self.click(selector);
        self.visual.simulate_input(font);
        self.draw();
        self.visual.simulate_keystrokes("enter");
        self.draw();
    }

    fn edit(&mut self, selector: &'static str, text: &str) {
        self.click(selector);
        self.visual.simulate_keystrokes(SELECT_ALL);
        self.visual.simulate_input(text);
        self.visual.simulate_keystrokes("enter");
        self.draw();
    }

    fn write_settings(&mut self, content: &str) {
        fs::write(&self.settings, content).unwrap();
        self.visual
            .cx
            .executor()
            .advance_clock(Duration::from_secs(1));
        self.draw();
    }

    fn json(&self) -> Value {
        serde_json::from_str(&fs::read_to_string(&self.settings).unwrap()).unwrap()
    }

    fn rendered_lines(&mut self) -> Vec<String> {
        self.recorder.clear_lines(&mut self.visual);
        self.draw();
        self.recorder.snapshot()
    }

    fn settle<T: 'static>(&mut self, task: gpui::Task<T>) -> T {
        let slot = Rc::new(RefCell::new(None));
        let out = slot.clone();
        self.visual.update(|_, cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(task.await);
            })
            .detach();
        });
        self.draw();
        slot.borrow_mut().take().expect("task completed")
    }

    fn tree(&mut self) -> TreeUpdate {
        a11y::draw_tree(&mut self.visual)
    }

    fn font_control<'a>(&self, tree: &'a TreeUpdate, label: &str) -> &'a Node {
        &tree
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::ComboBox && node.label() == Some(label))
            .unwrap_or_else(|| panic!("missing ComboBox {label:?} in {tree:?}"))
            .1
    }
}

fn contains_text(lines: &[String], needle: &str) -> bool {
    lines.iter().any(|line| line.contains(needle))
}

#[test]
fn contract_texts_match_english_and_vietnamese_catalogs() {
    let en: Value = serde_json::from_str(include_str!("../locales/en.json")).unwrap();
    let vi: Value = serde_json::from_str(include_str!("../locales/vi.json")).unwrap();
    let expected = [
        (
            "field.theme.ui_font_family",
            "UI font family",
            "Phông chữ giao diện",
        ),
        (
            "field.theme.code_font_family",
            "Code font family",
            "Phông chữ cho mã",
        ),
        (
            "field.theme.font_fallbacks",
            "Fallback fonts",
            "Phông chữ dự phòng",
        ),
        (
            "field.theme.ui_font_size",
            "UI font size",
            "Cỡ chữ giao diện",
        ),
        ("field.theme.ui_density", "UI density", "Mật độ giao diện"),
        (
            "help.theme.code_font_family",
            "The font family used for code.",
            "Phông chữ dùng cho mã.",
        ),
        (
            "help.theme.font_fallbacks",
            "Fonts tried in this order for characters that the other fonts do not have.",
            "Các phông chữ được thử theo thứ tự này cho ký tự mà phông chữ khác không có.",
        ),
        (
            "field.theme.product_icon_theme",
            "Product icon theme",
            "Bộ biểu tượng",
        ),
        (
            "help.theme.product_icon_theme",
            "The shapes used for icons throughout the interface.",
            "Hình dạng biểu tượng dùng trong toàn bộ giao diện.",
        ),
    ];
    let mut mismatches = Vec::new();
    for (key, en_expected, vi_expected) in expected {
        if en[key].as_str() != Some(en_expected) {
            mismatches.push(format!(
                "en {key}: expected {en_expected:?}, got {:?}",
                en[key]
            ));
        }
        if vi[key].as_str() != Some(vi_expected) {
            mismatches.push(format!(
                "vi {key}: expected {vi_expected:?}, got {:?}",
                vi[key]
            ));
        }
    }
    assert!(
        mismatches.is_empty(),
        "catalog mismatches:\n{}",
        mismatches.join("\n")
    );
}

#[gpui::test]
fn font_and_spacing_group_renders_fields_in_contract_order() {
    let mut f = Fixture::open("{}", &["IBM Plex Sans", "Lilex"]);
    let rows = [
        "settings-row:theme.ui_font_family",
        "settings-row:theme.code_font_family",
        "settings-row:theme.font_fallbacks",
        "settings-row:theme.ui_font_size",
        "settings-row:theme.ui_density",
    ];
    let tops: Vec<Pixels> = rows.into_iter().map(|s| f.bounds(s).top()).collect();
    for pair in tops.windows(2).zip(rows.windows(2)) {
        let ((top_a, top_b), (row_a, row_b)) = ((pair.0[0], pair.0[1]), (pair.1[0], pair.1[1]));
        assert!(
            top_a < top_b,
            "{row_a} ({top_a:?}) must appear above {row_b} ({top_b:?})"
        );
    }
}

#[gpui::test]
fn missing_message_is_shown_only_on_code_font_field_and_never_on_ui_font_field() {
    for valid_settings in [
        "{}",
        r#"{"theme":{"code_font_family":"Lilex"}}"#,
        r#"{"theme":{"code_font_family":".SystemUIFont"}}"#,
        r#"{"theme":{"code_font_family":"Menlo"}}"#,
    ] {
        let mut f = Fixture::open(valid_settings, &["IBM Plex Sans", "Lilex", "Menlo"]);
        let lines = f.rendered_lines();
        assert!(
            !contains_text(&lines, "is not installed"),
            "unexpected missing message for {valid_settings}: {lines:?}"
        );
        let tree = f.tree();
        let code_input = f.font_control(&tree, EN_CODE_TITLE);
        assert_ne!(code_input.invalid(), Some(Invalid::True));
        assert_eq!(code_input.description(), Some(EN_CODE_HELP));
    }

    let mut f = Fixture::open(
        r#"{"theme":{"code_font_family":"Nope Mono"}}"#,
        &["IBM Plex Sans", "Lilex", "Menlo"],
    );
    let lines = f.rendered_lines();
    assert!(
        contains_text(&lines, EN_CODE_MISSING),
        "expected {EN_CODE_MISSING:?} in rendered lines: {lines:?}"
    );
    let tree = f.tree();
    let code_input = f.font_control(&tree, EN_CODE_TITLE);
    assert_eq!(code_input.invalid(), Some(Invalid::True));
    let code_desc = code_input.description().expect("code input description");
    assert!(
        code_desc.contains(EN_CODE_HELP) && code_desc.contains(EN_CODE_MISSING),
        "expected help and missing message on code font field, got {code_desc:?}"
    );
    let ui_input = f.font_control(&tree, EN_UI_TITLE);
    assert_ne!(
        ui_input.invalid(),
        Some(Invalid::True),
        "UI font field must not be marked invalid when only code font is missing"
    );
    let ui_desc = ui_input.description().unwrap_or_default();
    assert!(
        !ui_desc.contains("Nope Mono") && !ui_desc.contains("Lilex"),
        "UI font field must not show the code font's missing message: {ui_desc:?}"
    );
    assert_eq!(f.json()["theme"]["code_font_family"], "Nope Mono");
}

#[gpui::test]
fn both_missing_fonts_show_each_fields_own_message() {
    let mut f = Fixture::open(
        r#"{"theme":{"ui_font_family":"Nope Sans","code_font_family":"Nope Mono"}}"#,
        &["IBM Plex Sans", "Lilex"],
    );
    let lines = f.rendered_lines();
    assert!(contains_text(&lines, EN_UI_MISSING), "UI missing message");
    assert!(
        contains_text(&lines, EN_CODE_MISSING),
        "code missing message"
    );
    let tree = f.tree();
    let ui_desc = f
        .font_control(&tree, EN_UI_TITLE)
        .description()
        .expect("UI description");
    let code_desc = f
        .font_control(&tree, EN_CODE_TITLE)
        .description()
        .expect("code description");
    assert!(
        ui_desc.contains(EN_UI_MISSING)
            && !ui_desc.contains("Nope Mono")
            && !ui_desc.contains("Lilex")
    );
    assert!(
        code_desc.contains(EN_CODE_MISSING)
            && !code_desc.contains("Nope Sans")
            && !code_desc.contains("IBM Plex Sans")
    );
}

#[gpui::test]
fn missing_code_font_message_follows_english_and_vietnamese_on_live_language_change() {
    let mut f = Fixture::open(
        r#"{"language":{"locale":"en"},"theme":{"code_font_family":"Nope Mono"}}"#,
        &["IBM Plex Sans", "Lilex", "Menlo"],
    );

    assert!(contains_text(&f.rendered_lines(), EN_CODE_MISSING));
    let tree = f.tree();
    let input = f.font_control(&tree, EN_CODE_TITLE);
    assert_eq!(input.invalid(), Some(Invalid::True));
    assert!(
        input
            .description()
            .unwrap_or_default()
            .contains(EN_CODE_MISSING)
    );

    let task = f
        .visual
        .update(|_, cx| yard_settings::write_value(cx, "language", "locale", json!("vi")));
    assert_eq!(f.settle(task), yard_settings::WriteOutcome::Written);

    let lines = f.rendered_lines();
    assert!(
        contains_text(&lines, VI_CODE_MISSING),
        "expected Vietnamese missing code font message: {lines:?}"
    );
    assert!(!contains_text(&lines, "is not installed"));
    let tree = f.tree();
    let input = f.font_control(&tree, VI_CODE_TITLE);
    assert_eq!(input.invalid(), Some(Invalid::True));
    let desc = input.description().expect("Vietnamese description");
    assert!(desc.contains(VI_CODE_HELP) && desc.contains(VI_CODE_MISSING));

    let task = f
        .visual
        .update(|_, cx| yard_settings::write_value(cx, "language", "locale", json!("en")));
    assert_eq!(f.settle(task), yard_settings::WriteOutcome::Written);
    assert!(contains_text(&f.rendered_lines(), EN_CODE_MISSING));
}

#[gpui::test]
fn missing_code_font_message_clears_when_valid_by_page_and_by_file() {
    let mut f = Fixture::open(
        r#"{"theme":{"code_font_family":"Nope Mono"}}"#,
        &["IBM Plex Sans", "Lilex", "Menlo"],
    );
    assert!(contains_text(&f.rendered_lines(), EN_CODE_MISSING));

    f.choose_font("field:theme.code_font_family", "Menlo");
    assert!(!contains_text(&f.rendered_lines(), EN_CODE_MISSING));
    let tree = f.tree();
    let input = f.font_control(&tree, EN_CODE_TITLE);
    assert_ne!(input.invalid(), Some(Invalid::True));
    assert_eq!(input.description(), Some(EN_CODE_HELP));

    let mut f = Fixture::open(
        r#"{"theme":{"code_font_family":"Nope Mono"}}"#,
        &["IBM Plex Sans", "Lilex", "Menlo"],
    );
    assert!(contains_text(&f.rendered_lines(), EN_CODE_MISSING));

    f.write_settings(r#"{"theme":{"code_font_family":"Menlo"}}"#);
    assert!(!contains_text(&f.rendered_lines(), EN_CODE_MISSING));
    let tree = f.tree();
    let input = f.font_control(&tree, EN_CODE_TITLE);
    assert_ne!(input.invalid(), Some(Invalid::True));
    assert_eq!(input.description(), Some(EN_CODE_HELP));
}

#[cfg(unix)]
#[gpui::test]
fn field_own_error_replaces_missing_code_font_message() {
    use std::os::unix::fs::PermissionsExt;

    let mut f = Fixture::open(
        r#"{"theme":{"code_font_family":"Nope Mono"}}"#,
        &["IBM Plex Sans", "Lilex", "Menlo"],
    );
    assert!(contains_text(&f.rendered_lines(), EN_CODE_MISSING));

    fs::set_permissions(&f.temp.0, fs::Permissions::from_mode(0o555)).unwrap();
    f.choose_font("field:theme.code_font_family", "Menlo");

    let lines = f.rendered_lines();
    assert!(contains_text(&lines, EN_WRITE_ERROR));
    assert!(!contains_text(&lines, EN_CODE_MISSING));
    let tree = f.tree();
    let input = f.font_control(&tree, EN_CODE_TITLE);
    assert_eq!(input.invalid(), Some(Invalid::True));
    let desc = input.description().expect("input description");
    assert!(desc.contains(EN_WRITE_ERROR) && !desc.contains(EN_CODE_MISSING));

    fs::set_permissions(&f.temp.0, fs::Permissions::from_mode(0o755)).unwrap();
}

#[gpui::test]
fn font_fallbacks_list_can_be_added_reordered_edited_and_removed_on_the_page() {
    let mut f = Fixture::open("{}", &["IBM Plex Sans", "Lilex"]);

    f.click("add:theme.font_fallbacks");
    f.visual.simulate_input("Noto Sans CJK SC");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    assert_eq!(
        f.json()["theme"]["font_fallbacks"],
        json!(["Noto Sans CJK SC"])
    );

    f.click("add:theme.font_fallbacks");
    f.visual.simulate_input("Apple Color Emoji");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    assert_eq!(
        f.json()["theme"]["font_fallbacks"],
        json!(["Noto Sans CJK SC", "Apple Color Emoji"])
    );

    f.click("move-up:theme.font_fallbacks:1");
    assert_eq!(
        f.json()["theme"]["font_fallbacks"],
        json!(["Apple Color Emoji", "Noto Sans CJK SC"])
    );

    f.edit("item:theme.font_fallbacks:0", "Noto Color Emoji");
    assert_eq!(
        f.json()["theme"]["font_fallbacks"],
        json!(["Noto Color Emoji", "Noto Sans CJK SC"])
    );

    f.click("remove:theme.font_fallbacks:1");
    assert_eq!(
        f.json()["theme"]["font_fallbacks"],
        json!(["Noto Color Emoji"])
    );

    f.click("remove:theme.font_fallbacks:0");
    assert_eq!(f.json()["theme"]["font_fallbacks"], json!([]));
    f.visual.read(|cx| {
        assert_eq!(yard_ui::ui_font(cx).fallbacks, None);
        assert_eq!(yard_ui::code_font(cx).fallbacks, None);
    });
}
