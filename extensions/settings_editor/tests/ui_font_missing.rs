#[allow(dead_code)]
#[path = "../../../crates/yard_ui/tests/support/a11y.rs"]
mod a11y;

use gpui::{
    Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId, LineLayout, Modifiers,
    NoopTextSystem, Pixels, PlatformTextSystem, RenderGlyphParams, Result, Role, Size,
    TestAppContext, TestDispatcher, TextRenderingMode, VisualTestContext, WindowOptions,
    accesskit::{Invalid, Node, TreeUpdate},
    px, size,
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
    time::Duration,
};
use yard_shell::Extension;

#[cfg(target_os = "macos")]
const SELECT_ALL: &str = "cmd-a";
#[cfg(not(target_os = "macos"))]
const SELECT_ALL: &str = "ctrl-a";

const EN_TITLE: &str = "Ui font family";
const EN_HELP: &str = "The font family used for the interface.";
const EN_MISSING: &str = "Nope Sans is not installed. IBM Plex Sans is used instead.";
#[cfg(unix)]
const EN_WRITE_ERROR: &str = "Could not save settings.json.";

const VI_TITLE: &str = "Phông chữ giao diện";
const VI_HELP: &str = "Phông chữ dùng cho giao diện.";
const VI_MISSING: &str = "Chưa cài Nope Sans. Đang dùng IBM Plex Sans.";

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

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "settings-editor-ui-font-{}-{}",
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

    fn click(&mut self, selector: &'static str) {
        let bounds = self
            .visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing {selector}"));
        self.visual
            .simulate_click(bounds.center(), Modifiers::default());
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

    fn font_input<'a>(&self, tree: &'a TreeUpdate, label: &str) -> &'a Node {
        &tree
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextInput && node.label() == Some(label))
            .unwrap_or_else(|| panic!("missing TextInput {label:?} in {tree:?}"))
            .1
    }
}

fn contains_text(lines: &[String], needle: &str) -> bool {
    lines.iter().any(|line| line.contains(needle))
}

#[gpui::test]
fn missing_message_is_shown_only_when_the_ui_font_is_missing() {
    for valid_settings in [
        "{}",
        r#"{"theme":{"ui_font_family":"IBM Plex Sans"}}"#,
        r#"{"theme":{"ui_font_family":".SystemUIFont"}}"#,
        r#"{"theme":{"ui_font_family":"Menlo"}}"#,
    ] {
        let mut f = Fixture::open(valid_settings, &["IBM Plex Sans", "Menlo"]);
        let lines = f.rendered_lines();
        assert!(
            !contains_text(&lines, "is not installed"),
            "unexpected missing message for {valid_settings}: {lines:?}"
        );
        let tree = f.tree();
        let input = f.font_input(&tree, EN_TITLE);
        assert_ne!(
            input.invalid(),
            Some(Invalid::True),
            "valid setting {valid_settings} must not be invalid"
        );
        assert_eq!(input.description(), Some(EN_HELP));
    }

    let mut f = Fixture::open(
        r#"{"theme":{"ui_font_family":"Nope Sans"}}"#,
        &["IBM Plex Sans", "Menlo"],
    );
    let lines = f.rendered_lines();
    assert!(
        contains_text(&lines, EN_MISSING),
        "expected {EN_MISSING:?} in rendered lines: {lines:?}"
    );
    let tree = f.tree();
    let input = f.font_input(&tree, EN_TITLE);
    assert_eq!(input.invalid(), Some(Invalid::True));
    let description = input.description().expect("input description");
    assert!(
        description.contains(EN_HELP) && description.contains(EN_MISSING),
        "expected help and missing message in description, got {description:?}"
    );
    let saved: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&f.settings).unwrap()).unwrap();
    assert_eq!(saved["theme"]["ui_font_family"], "Nope Sans");
}

#[gpui::test]
fn missing_message_follows_english_and_vietnamese_on_live_language_change() {
    let mut f = Fixture::open(
        r#"{"language":{"locale":"en"},"theme":{"ui_font_family":"Nope Sans"}}"#,
        &["IBM Plex Sans", "Menlo"],
    );

    let lines = f.rendered_lines();
    assert!(
        contains_text(&lines, EN_MISSING),
        "expected English missing message: {lines:?}"
    );
    assert!(!contains_text(&lines, "Chưa cài"));
    let tree = f.tree();
    let input = f.font_input(&tree, EN_TITLE);
    assert_eq!(input.invalid(), Some(Invalid::True));
    assert!(input.description().unwrap_or_default().contains(EN_MISSING));

    let task = f
        .visual
        .update(|_, cx| yard_settings::write_value(cx, "language", "locale", json!("vi")));
    let outcome = f.settle(task);
    assert_eq!(outcome, yard_settings::WriteOutcome::Written);

    let lines = f.rendered_lines();
    assert!(
        contains_text(&lines, VI_MISSING),
        "expected Vietnamese missing message: {lines:?}"
    );
    assert!(!contains_text(&lines, "is not installed"));
    let tree = f.tree();
    let input = f.font_input(&tree, VI_TITLE);
    assert_eq!(input.invalid(), Some(Invalid::True));
    let description = input.description().expect("Vietnamese input description");
    assert!(
        description.contains(VI_HELP) && description.contains(VI_MISSING),
        "expected Vietnamese help and missing message, got {description:?}"
    );

    let task = f
        .visual
        .update(|_, cx| yard_settings::write_value(cx, "language", "locale", json!("en")));
    let outcome = f.settle(task);
    assert_eq!(outcome, yard_settings::WriteOutcome::Written);

    let lines = f.rendered_lines();
    assert!(
        contains_text(&lines, EN_MISSING),
        "expected English missing message after switching back: {lines:?}"
    );
}

#[gpui::test]
fn missing_message_clears_when_font_becomes_valid_by_page_and_by_file() {
    let mut f = Fixture::open(
        r#"{"theme":{"ui_font_family":"Nope Sans"}}"#,
        &["IBM Plex Sans", "Menlo"],
    );
    assert!(contains_text(&f.rendered_lines(), EN_MISSING));
    let tree = f.tree();
    assert_eq!(f.font_input(&tree, EN_TITLE).invalid(), Some(Invalid::True));

    f.edit("field:theme.ui_font_family", "Menlo");
    let lines = f.rendered_lines();
    assert!(
        !contains_text(&lines, EN_MISSING),
        "missing message must clear after page edit: {lines:?}"
    );
    let tree = f.tree();
    let input = f.font_input(&tree, EN_TITLE);
    assert_ne!(input.invalid(), Some(Invalid::True));
    assert_eq!(input.description(), Some(EN_HELP));

    let mut f = Fixture::open(
        r#"{"theme":{"ui_font_family":"Nope Sans"}}"#,
        &["IBM Plex Sans", "Menlo"],
    );
    assert!(contains_text(&f.rendered_lines(), EN_MISSING));

    f.write_settings(r#"{"theme":{"ui_font_family":"Menlo"}}"#);
    let lines = f.rendered_lines();
    assert!(
        !contains_text(&lines, EN_MISSING),
        "missing message must clear after file edit: {lines:?}"
    );
    let tree = f.tree();
    let input = f.font_input(&tree, EN_TITLE);
    assert_ne!(input.invalid(), Some(Invalid::True));
    assert_eq!(input.description(), Some(EN_HELP));
}

#[cfg(unix)]
#[gpui::test]
fn field_own_error_replaces_missing_ui_font_message() {
    use std::os::unix::fs::PermissionsExt;

    let mut f = Fixture::open(
        r#"{"theme":{"ui_font_family":"Nope Sans"}}"#,
        &["IBM Plex Sans", "Menlo"],
    );
    assert!(contains_text(&f.rendered_lines(), EN_MISSING));

    fs::set_permissions(&f.temp.0, fs::Permissions::from_mode(0o555)).unwrap();
    f.edit("field:theme.ui_font_family", "Menlo");

    let lines = f.rendered_lines();
    assert!(
        contains_text(&lines, EN_WRITE_ERROR),
        "expected field write error {EN_WRITE_ERROR:?}, got {lines:?}"
    );
    assert!(
        !contains_text(&lines, EN_MISSING),
        "missing font message must yield to field's own error: {lines:?}"
    );
    let tree = f.tree();
    let input = f.font_input(&tree, EN_TITLE);
    assert_eq!(input.invalid(), Some(Invalid::True));
    let description = input.description().expect("input description");
    assert!(
        description.contains(EN_WRITE_ERROR) && !description.contains(EN_MISSING),
        "expected write error instead of missing message in description, got {description:?}"
    );

    fs::set_permissions(&f.temp.0, fs::Permissions::from_mode(0o755)).unwrap();
}
