#[allow(dead_code)]
#[path = "../../../crates/yard_ui/tests/support/a11y.rs"]
mod a11y;

use gpui::{
    Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId, InputEvent, KeyDownEvent,
    KeyUpEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, NoopTextSystem,
    Pixels, PlatformDispatcher, PlatformTextSystem, RenderGlyphParams, Result, Role, Size,
    TestAppContext, TestDispatcher, TextRenderingMode, VisualTestContext, WindowOptions,
    accesskit::{Action, Invalid, Node, TreeUpdate},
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
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
};
use yard_shell::Extension;

const EN_UI_TITLE: &str = "UI font family";
const EN_CODE_TITLE: &str = "Code font family";
const EN_SYSTEM_FONT: &str = "System font";
const VI_UI_TITLE: &str = "Phông chữ giao diện";
const VI_SYSTEM_FONT: &str = "Phông chữ hệ thống";

#[derive(Clone)]
struct ControlledTextSystem {
    dispatcher: TestDispatcher,
    installed: Arc<Mutex<Vec<String>>>,
    calls: Arc<AtomicUsize>,
    on_main_thread: Arc<Mutex<Vec<bool>>>,
}

impl ControlledTextSystem {
    fn new(dispatcher: TestDispatcher, installed: &[&str]) -> Self {
        Self {
            dispatcher,
            installed: Arc::new(Mutex::new(
                installed.iter().map(|name| (*name).to_owned()).collect(),
            )),
            calls: Arc::new(AtomicUsize::new(0)),
            on_main_thread: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    fn on_main_thread(&self) -> Vec<bool> {
        self.on_main_thread
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

impl PlatformTextSystem for ControlledTextSystem {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        NoopTextSystem.add_fonts(fonts)
    }

    fn all_font_names(&self) -> Vec<String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.on_main_thread
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(self.dispatcher.is_main_thread());
        self.installed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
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
            "settings-editor-font-fields-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}

struct Fixture {
    _temp: TempDir,
    settings: PathBuf,
    fonts: ControlledTextSystem,
    calls_before_page_open: usize,
    visual: VisualTestContext,
}

impl Fixture {
    fn open(initial: &str, installed: &[&str], park_after_open: bool) -> Self {
        let temp = TempDir::new();
        let settings = temp.0.join("settings.json");
        fs::write(&settings, initial).unwrap();
        let dispatcher = TestDispatcher::new(0);
        let fonts = ControlledTextSystem::new(dispatcher.clone(), installed);
        let cx = TestAppContext::build_with_text_system(dispatcher, None, Arc::new(fonts.clone()));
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
        let calls_before_page_open = fonts.calls();
        let mut fixture = Self {
            _temp: temp,
            settings,
            fonts,
            calls_before_page_open,
            visual,
        };
        if park_after_open {
            fixture.visual.dispatch_action(settings_editor::Open);
            fixture.draw();
            fixture.click_raw("settings-nav:appearance", true);
        } else {
            fixture.visual.update(|window, cx| {
                window.dispatch_action(Box::new(settings_editor::Open), cx);
            });
            fixture.draw_no_park();
            fixture.click_no_park("settings-nav:appearance");
        }
        fixture
    }

    fn draw_no_park(&mut self) {
        for _ in 0..3 {
            self.visual.update(|window, cx| {
                window.simulate_next_frame(cx);
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
    }

    fn draw(&mut self) {
        self.visual.run_until_parked();
        for _ in 0..3 {
            self.visual.update(|window, cx| {
                window.simulate_next_frame(cx);
                window.refresh();
                window.draw(cx).clear(cx);
            });
            self.visual.run_until_parked();
        }
    }

    fn click_no_park(&mut self, selector: &'static str) {
        let bounds = self
            .visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing {selector}"));
        let position = bounds.center();
        self.visual.update(|window, cx| {
            window.dispatch_event(
                MouseDownEvent {
                    position,
                    button: MouseButton::Left,
                    click_count: 1,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            window.dispatch_event(
                MouseUpEvent {
                    position,
                    button: MouseButton::Left,
                    click_count: 1,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
        });
        self.draw_no_park();
    }

    fn press_key_no_park(&mut self, key: &'static str) {
        let os = self.visual.read(|cx| cx.platform_info().os);
        let keystroke = Keystroke::parse_with_os(key, os)
            .unwrap()
            .with_simulated_ime();
        self.visual.update(|window, cx| {
            window.dispatch_event(
                KeyDownEvent {
                    keystroke: keystroke.clone(),
                    is_held: false,
                    prefer_character_input: false,
                }
                .to_platform_input(),
                cx,
            );
            window.dispatch_event(KeyUpEvent { keystroke }.to_platform_input(), cx);
        });
        self.draw_no_park();
    }

    fn click_raw(&mut self, selector: &'static str, park: bool) {
        if !park {
            self.click_no_park(selector);
            return;
        }
        let bounds = self
            .visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing {selector}"));
        self.visual
            .simulate_click(bounds.center(), Modifiers::default());
        self.draw();
    }

    fn click(&mut self, selector: &'static str) {
        self.click_raw(selector, true);
    }

    fn tree(&mut self, park: bool) -> TreeUpdate {
        if park {
            self.draw();
        } else {
            self.draw_no_park();
        }
        a11y::draw_active_tree(&mut self.visual)
    }

    fn json(&self) -> Value {
        serde_json::from_str(&fs::read_to_string(&self.settings).unwrap()).unwrap()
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
}

fn combobox<'a>(tree: &'a TreeUpdate, label: &str) -> (gpui::accesskit::NodeId, &'a Node) {
    tree.nodes
        .iter()
        .find(|(_, n)| n.role() == Role::ComboBox && n.label() == Some(label))
        .map(|(id, n)| (*id, n))
        .unwrap_or_else(|| panic!("missing ComboBox {label:?} in {tree:?}"))
}

fn option_labels(tree: &TreeUpdate) -> Vec<String> {
    let (_, listbox) = tree
        .nodes
        .iter()
        .find(|(_, n)| {
            n.role() == Role::ListBox
                && n.children()
                    .iter()
                    .any(|id| a11y::node(tree, *id).position_in_set().is_some())
        })
        .expect("popup ListBox");
    let mut items: Vec<(usize, String)> = listbox
        .children()
        .iter()
        .map(|id| {
            let n = a11y::node(tree, *id);
            (
                n.position_in_set().expect("position_in_set"),
                n.label().expect("option label").to_owned(),
            )
        })
        .collect();
    items.sort_by_key(|(pos, _)| *pos);
    items.into_iter().map(|(_, l)| l).collect()
}

fn active_option_label(tree: &TreeUpdate) -> Option<String> {
    let id = tree.nodes.iter().find_map(|(_, n)| {
        if n.role() == Role::TextInput {
            n.active_descendant()
        } else {
            None
        }
    })?;
    a11y::node(tree, id).label().map(str::to_owned)
}

#[gpui::test]
fn font_fields_are_searchable_dropdowns_with_filtered_ordered_unique_options() {
    let installed = [
        ".AppleSystemUIFont",
        ".SF NS",
        "Helvetica",
        "IBM Plex Sans",
        "Lilex",
        "Menlo",
        "Menlo",
        "Zed Mono",
    ];
    let mut f = Fixture::open(
        r#"{"theme":{"ui_font_family":"Menlo","code_font_family":".SystemUIFont"}}"#,
        &installed,
        true,
    );

    let closed = f.tree(true);
    let (_, ui_combo) = combobox(&closed, EN_UI_TITLE);
    assert_eq!(ui_combo.value(), Some("Menlo"));
    assert!(ui_combo.supports_action(Action::Expand));
    let (_, code_combo) = combobox(&closed, EN_CODE_TITLE);
    assert_eq!(code_combo.value(), Some(EN_SYSTEM_FONT));

    // Open UI font family dropdown and check options order, dedup, dot filtering, and selection.
    f.click("field:theme.ui_font_family");
    let open = f.tree(true);
    assert_eq!(
        option_labels(&open),
        vec![
            EN_SYSTEM_FONT,
            "Helvetica",
            "IBM Plex Sans",
            "Lilex",
            "Menlo",
            "Zed Mono",
        ]
    );
    assert_eq!(active_option_label(&open), Some("Menlo".to_owned()));

    // Filter and choose "Helvetica".
    f.visual.simulate_input("hel");
    f.draw();
    f.visual.simulate_keystrokes("enter");
    f.draw();
    assert_eq!(f.json()["theme"]["ui_font_family"], "Helvetica");

    // Choosing System font stores ".SystemUIFont".
    f.click("field:theme.ui_font_family");
    f.visual.simulate_input("system");
    f.draw();
    f.visual.simulate_keystrokes("enter");
    f.draw();
    assert_eq!(f.json()["theme"]["ui_font_family"], ".SystemUIFont");

    // Switching language translates the System font label.
    let task = f
        .visual
        .update(|_, cx| yard_settings::write_value(cx, "language", "locale", json!("vi")));
    assert_eq!(f.settle(task), yard_settings::WriteOutcome::Written);
    let vi_tree = f.tree(true);
    assert_eq!(
        combobox(&vi_tree, VI_UI_TITLE).1.value(),
        Some(VI_SYSTEM_FONT)
    );

    // Choose another font, then choose the system font in Vietnamese by searching without accents.
    f.click("field:theme.ui_font_family");
    f.visual.simulate_input("menlo");
    f.draw();
    f.visual.simulate_keystrokes("enter");
    f.draw();
    assert_eq!(f.json()["theme"]["ui_font_family"], "Menlo");

    f.click("field:theme.ui_font_family");
    f.visual.simulate_input("phong chu");
    f.draw();
    f.visual.simulate_keystrokes("enter");
    f.draw();
    assert_eq!(f.json()["theme"]["ui_font_family"], ".SystemUIFont");
    let vi_after = f.tree(true);
    assert_eq!(
        combobox(&vi_after, VI_UI_TITLE).1.value(),
        Some(VI_SYSTEM_FONT)
    );
}

#[gpui::test]
fn uninstalled_configured_font_stays_on_trigger_and_first_in_list_with_warning() {
    let mut f = Fixture::open(
        r#"{"theme":{"ui_font_family":"Nope Sans"}}"#,
        &["Helvetica", "IBM Plex Sans", "Menlo"],
        true,
    );
    let closed = f.tree(true);
    let (_, ui_combo) = combobox(&closed, EN_UI_TITLE);
    assert_eq!(ui_combo.value(), Some("Nope Sans"));
    assert_eq!(ui_combo.invalid(), Some(Invalid::True));
    assert!(
        ui_combo
            .description()
            .unwrap_or_default()
            .contains("Nope Sans is not installed")
    );

    f.click("field:theme.ui_font_family");
    let open = f.tree(true);
    assert_eq!(
        option_labels(&open),
        vec![
            "Nope Sans",
            EN_SYSTEM_FONT,
            "Helvetica",
            "IBM Plex Sans",
            "Menlo",
        ]
    );
    assert_eq!(active_option_label(&open), Some("Nope Sans".to_owned()));

    // Closing with Escape leaves the uninstalled font intact.
    f.visual.simulate_keystrokes("escape");
    f.draw();
    assert_eq!(f.json()["theme"]["ui_font_family"], "Nope Sans");
}

#[gpui::test]
fn font_names_are_read_off_main_thread_and_control_opens_while_pending() {
    let mut f = Fixture::open(
        r#"{"theme":{"ui_font_family":"Helvetica","code_font_family":"Menlo"}}"#,
        &["Helvetica", "IBM Plex Sans", "Lilex", "Menlo", "Zed Mono"],
        false,
    );

    // Before parking, both controls can open with only the font in use and System font.
    let pending_closed = f.tree(false);
    let (_, code_combo) = combobox(&pending_closed, EN_CODE_TITLE);
    assert_eq!(code_combo.value(), Some("Menlo"));
    f.click_no_park("field:theme.code_font_family");
    let code_pending_open = f.tree(false);
    assert_eq!(
        option_labels(&code_pending_open),
        vec!["Menlo", EN_SYSTEM_FONT],
        "while font list is pending, code font options are font in use and system font"
    );
    f.press_key_no_park("escape");

    let pending_ui = f.tree(false);
    let (_, ui_combo) = combobox(&pending_ui, EN_UI_TITLE);
    assert_eq!(ui_combo.value(), Some("Helvetica"));
    f.click_no_park("field:theme.ui_font_family");
    let ui_pending_open = f.tree(false);
    assert_eq!(
        option_labels(&ui_pending_open),
        vec!["Helvetica", EN_SYSTEM_FONT],
        "while font list is pending, UI font options are font in use and system font"
    );

    // Park with the UI font popup still open: the page reads names once off the main thread
    // and keeps the popup open with the font in use selected.
    f.draw();
    assert_eq!(
        f.fonts.calls() - f.calls_before_page_open,
        1,
        "opening the settings page must read all_font_names once"
    );
    assert!(
        f.fonts.on_main_thread().iter().all(|&main| !main),
        "all_font_names must never run on the foreground thread: {:?}",
        f.fonts.on_main_thread()
    );
    let settled_open = f.tree(true);
    assert_eq!(
        combobox(&settled_open, EN_UI_TITLE).1.is_expanded(),
        Some(true),
        "popup stays open after the font list finishes loading"
    );
    assert_eq!(
        active_option_label(&settled_open),
        Some("Helvetica".to_owned())
    );

    // Close and reopen to see the full list without reading all_font_names again.
    let calls_after_open = f.fonts.calls();
    f.visual.simulate_keystrokes("escape");
    f.draw();
    f.click("field:theme.ui_font_family");
    let reopened = f.tree(true);
    assert_eq!(
        option_labels(&reopened),
        vec![
            EN_SYSTEM_FONT,
            "Helvetica",
            "IBM Plex Sans",
            "Lilex",
            "Menlo",
            "Zed Mono",
        ]
    );
    assert_eq!(active_option_label(&reopened), Some("Helvetica".to_owned()));
    assert_eq!(
        f.fonts.calls(),
        calls_after_open,
        "opening a font dropdown must reuse the list read by the page"
    );
}

#[gpui::test]
fn reset_clears_font_setting() {
    let mut f = Fixture::open(
        r#"{"theme":{"ui_font_family":"Menlo"}}"#,
        &["IBM Plex Sans", "Lilex", "Menlo"],
        true,
    );
    assert_eq!(f.json()["theme"]["ui_font_family"], "Menlo");
    f.click("reset:theme.ui_font_family");
    assert!(
        f.json()["theme"].get("ui_font_family").is_none(),
        "reset must clear ui_font_family: {:?}",
        f.json()
    );
}
