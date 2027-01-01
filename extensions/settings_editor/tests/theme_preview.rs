use gpui::{Hsla, Modifiers, Rgba, TestAppContext, VisualTestContext, WindowOptions, px, size};
use serde_json::Value;
use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_shell::Extension;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "settings-editor-theme-preview-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // Best-effort cleanup of the temporary test directory.
        fs::remove_dir_all(&self.0).ok();
    }
}

const PREVIEW_THEMES: &str = r##"{
    "name": "Settings Preview Fixtures",
    "author": "yard tests",
    "themes": [
        {"name": "One Dusk", "appearance": "dark", "style": {"background": "#1a2430ff"}},
        {"name": "One Evening", "appearance": "dark", "style": {"background": "#223344ff"}},
        {"name": "One Late", "appearance": "light", "style": {"background": "#eeddccff"}}
    ]
}"##;

struct Fixture {
    _temp: TempDir,
    settings: PathBuf,
    visual: VisualTestContext,
}

impl Fixture {
    fn open(cx: &mut TestAppContext) -> Self {
        let temp = TempDir::new();
        let settings = temp.0.join("settings.json");
        let themes_dir = temp.0.join("themes");
        fs::create_dir_all(&themes_dir).unwrap();
        fs::write(
            &settings,
            r#"{"theme": {"mode": "dark", "dark": "One Dark", "light": "One Light"}}"#,
        )
        .unwrap();
        fs::write(themes_dir.join("preview.json"), PREVIEW_THEMES).unwrap();

        cx.update(|cx| {
            yard_settings::init(cx);
            yard_settings::load(cx, settings.clone());
            yard_i18n::init(cx);
            yard_i18n::set_system_locale_for_tests(cx, Some("en"));
            yard_ui::init(cx);
            assert_eq!(yard_ui::load_user_themes(cx, &themes_dir), 3);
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
        cx.simulate_window_resize(window.into(), size(px(1000.), px(800.)));

        let mut visual = VisualTestContext::from_window(window.into(), cx);
        pump_frames(&mut visual);
        visual.dispatch_action(settings_editor::Open);
        pump_frames(&mut visual);
        let mut fixture = Self {
            _temp: temp,
            settings,
            visual,
        };
        fixture.click("settings-nav:appearance");
        fixture
    }

    fn click(&mut self, selector: &'static str) {
        let bounds = self
            .visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing {selector}"));
        self.visual
            .simulate_click(bounds.center(), Modifiers::default());
        pump_frames(&mut self.visual);
    }

    fn key(&mut self, key: &str) {
        self.visual.simulate_keystrokes(key);
        pump_frames(&mut self.visual);
    }

    fn active_theme(&self) -> String {
        self.visual.read(yard_ui::active_theme)
    }

    fn write_count(&self) -> usize {
        self.visual.read(yard_settings::debug_write_count)
    }

    fn bytes(&self) -> Vec<u8> {
        fs::read(&self.settings).unwrap()
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.bytes()).unwrap()
    }
}

// Pumps scheduled frames without calling window.refresh().
fn pump_frames(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    for _ in 0..3 {
        visual.update(|window, cx| {
            window.simulate_next_frame(cx);
        });
        visual.run_until_parked();
    }
}

fn rgba_bytes(color: Hsla) -> [u8; 4] {
    let rgba = Rgba::from(color);
    [rgba.r, rgba.g, rgba.b, rgba.a].map(|channel| (channel * 255.).round() as u8)
}

#[track_caller]
fn assert_paints_rgba(visual: &mut VisualTestContext, expected: [u8; 4], label: &str) {
    let matched = visual.update(|window, _| {
        window.painted_quads().into_iter().any(|quad| {
            quad.background.as_solid().is_some_and(|color| {
                rgba_bytes(color)
                    .iter()
                    .zip(expected)
                    .all(|(a, e)| a.abs_diff(e) <= 1)
            })
        })
    });
    assert!(
        matched,
        "{label}: expected painted background {expected:02x?}"
    );
}

#[track_caller]
fn assert_paints_color(visual: &mut VisualTestContext, expected: u32, label: &str) {
    assert_paints_rgba(visual, expected.to_be_bytes(), label);
}

#[track_caller]
fn assert_paints_theme_background(visual: &mut VisualTestContext, label: &str) {
    let expected = visual.read(|cx| rgba_bytes(yard_ui::palette(cx).background));
    assert_paints_rgba(visual, expected, label);
}

#[gpui::test]
fn settings_dark_mode_previews_dark_list_skips_light_list_and_restores_on_escape(
    cx: &mut TestAppContext,
) {
    let mut f = Fixture::open(cx);
    let before_bytes = f.bytes();
    let before_writes = f.write_count();
    assert_eq!(f.active_theme(), "One Dark");

    // Moving through the dark theme list previews each highlighted theme,
    // and Escape brings the configured theme back with no write.
    f.click("field:theme.dark");
    assert!(f.visual.debug_bounds("MENU_ITEM-One Dusk").is_some());
    assert_eq!(f.active_theme(), "One Dark");

    f.key("down");
    assert_eq!(f.active_theme(), "One Dusk");
    assert_paints_color(&mut f.visual, 0x1a24_30ff, "preview One Dusk");

    f.key("down");
    assert_eq!(f.active_theme(), "One Evening");
    assert_paints_color(&mut f.visual, 0x2233_44ff, "preview One Evening");

    f.key("escape");
    assert!(f.visual.debug_bounds("MENU_ITEM-One Evening").is_none());
    assert_eq!(f.active_theme(), "One Dark");
    assert_paints_theme_background(&mut f.visual, "restored One Dark");
    assert_eq!(f.write_count(), before_writes);
    assert_eq!(f.bytes(), before_bytes);

    // With mode dark, moving through the light theme list previews nothing.
    f.click("field:theme.light");
    assert!(f.visual.debug_bounds("MENU_ITEM-One Late").is_some());
    for key in ["home", "down", "up", "escape"] {
        f.key(key);
        assert_eq!(f.active_theme(), "One Dark");
    }
    assert_eq!(f.write_count(), before_writes);
    assert_eq!(f.bytes(), before_bytes);
}

#[gpui::test]
fn settings_confirm_writes_once_without_flashing_old_theme_and_reverts_when_refused(
    cx: &mut TestAppContext,
) {
    let mut f = Fixture::open(cx);
    let before_writes = f.write_count();
    assert_eq!(f.active_theme(), "One Dark");

    // Track the theme observed when settings publish.
    let published_themes = Rc::new(RefCell::new(Vec::new()));
    let seen = published_themes.clone();
    let _observer = f.visual.update(|_, cx| {
        yard_settings::observe_described_sections(cx, move |cx| {
            seen.borrow_mut().push(yard_ui::active_theme(cx));
        })
    });

    f.click("field:theme.dark");
    f.key("down");
    assert_eq!(f.active_theme(), "One Dusk");

    // Hold the write so the menu closes and frames run before the setting publishes.
    let gate = f
        .visual
        .update(|_, cx| yard_settings::hold_writes(cx).expect("write gate"));
    f.visual.simulate_keystrokes("enter");
    assert_eq!(f.active_theme(), "One Dusk");
    for step in 0..3 {
        f.visual.run_until_parked();
        f.visual.update(|window, cx| {
            window.simulate_next_frame(cx);
        });
        assert_eq!(
            f.active_theme(),
            "One Dusk",
            "frame {step} between Enter and published setting showed the old theme"
        );
        assert_paints_color(&mut f.visual, 0x1a24_30ff, "held after Enter");
    }
    assert_eq!(f.write_count(), before_writes);

    drop(gate);
    pump_frames(&mut f.visual);
    assert_eq!(f.write_count(), before_writes + 1);
    assert_eq!(f.json()["theme"]["dark"], "One Dusk");
    assert_eq!(f.active_theme(), "One Dusk");
    assert!(
        !published_themes
            .borrow()
            .iter()
            .any(|name| name == "One Dark"),
        "published theme flashed back to One Dark: {:?}",
        published_themes.borrow()
    );

    // Refused write (unparseable settings file) brings the configured theme back.
    let broken = b"{ not json";
    fs::write(Path::new(&f.settings), broken).unwrap();
    f.click("field:theme.dark");
    f.key("down");
    assert_eq!(f.active_theme(), "One Evening");

    let gate = f
        .visual
        .update(|_, cx| yard_settings::hold_writes(cx).expect("write gate"));
    f.visual.simulate_keystrokes("enter");
    pump_frames(&mut f.visual);
    assert_eq!(f.active_theme(), "One Evening");

    drop(gate);
    pump_frames(&mut f.visual);
    assert_eq!(f.bytes(), broken);
    assert_eq!(f.active_theme(), "One Dusk");
    assert_paints_theme_background(&mut f.visual, "reverted after refused write");
}
