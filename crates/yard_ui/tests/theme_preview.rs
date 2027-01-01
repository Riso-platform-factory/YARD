use gpui::{
    App, Hsla, IntoElement, Render, Rgba, Styled, TestAppContext, VisualTestContext, Window, div,
    px, size,
};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use theme::{ActiveTheme, Appearance, SystemAppearance};
use yard_ui::{
    active_theme, apply_theme_setting, choose_theme, follow_appearance, load_user_themes,
    preview_theme,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-ui-theme-preview-{}-{}-{nanos:x}",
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
        // Best-effort cleanup of the temporary test directory.
        fs::remove_dir_all(&self.0).ok();
    }
}

const PREVIEW_THEMES: &str = r##"{
    "name": "Preview Fixtures",
    "author": "yard tests",
    "themes": [
        {"name": "One Evening", "appearance": "dark", "style": {"background": "#223344ff"}},
        {"name": "One Late", "appearance": "light", "style": {"background": "#eeddccff"}}
    ]
}"##;

const EXTRA_THEMES: &str = r##"{
    "name": "Extra Fixture",
    "author": "yard tests",
    "themes": [
        {"name": "One Night", "appearance": "dark", "style": {"background": "#101820ff"}}
    ]
}"##;

struct ThemeCanvas;

impl Render for ThemeCanvas {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        div().size_full().bg(cx.theme().colors().background)
    }
}

fn write_themes(temp: &TempDir, files: &[(&str, &str)]) -> PathBuf {
    let dir = temp.path().join("themes");
    fs::create_dir_all(&dir).unwrap();
    for (name, content) in files {
        fs::write(dir.join(name), content).unwrap();
    }
    dir
}

fn startup(cx: &mut App, settings: &Path, content: &str, appearance: Appearance, watch: bool) {
    fs::write(settings, content).unwrap();
    yard_settings::init(cx);
    yard_settings::load(cx, settings.to_path_buf());
    if watch {
        yard_settings::watch(cx);
    }
    yard_ui::init(cx);
    SystemAppearance::global_mut(cx).0 = appearance;
    apply_theme_setting(cx);
}

fn open_canvas(cx: &mut TestAppContext) -> VisualTestContext {
    let window = cx.open_window(size(px(400.), px(300.)), |_, _| ThemeCanvas);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    pump_frames(&mut visual);
    visual
}

// Pumps scheduled frames without calling window.refresh(), so only work that
// invalidated the windows causes a redraw.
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
fn assert_paints_active_background(visual: &mut VisualTestContext, label: &str) {
    let expected = visual.read(|cx| rgba_bytes(cx.theme().colors().background));
    assert_paints_rgba(visual, expected, label);
}

fn set_fixed_mtime(path: &Path) {
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000))
        .unwrap();
}

#[gpui::test]
fn preview_shows_in_every_window_without_changing_settings_and_restores_on_drop(
    cx: &mut TestAppContext,
) {
    let temp = TempDir::new();
    let settings = temp.path().join("settings.json");
    let dir = write_themes(&temp, &[("preview.json", PREVIEW_THEMES)]);
    cx.update(|cx| {
        startup(
            cx,
            &settings,
            r#"{"theme": {"mode": "dark", "dark": "One Dark", "light": "One Light"}}"#,
            Appearance::Light,
            false,
        );
        assert_eq!(load_user_themes(cx, &dir), 2);
    });
    set_fixed_mtime(&settings);
    let before_bytes = fs::read(&settings).unwrap();
    let before_mtime = fs::metadata(&settings).unwrap().modified().unwrap();
    let before_setting: Option<Value> = cx.read(|cx| yard_settings::saved_section(cx, "theme"));
    let configured_bg = cx.read(|cx| rgba_bytes(cx.theme().colors().background));

    let mut first = open_canvas(cx);
    let mut second = open_canvas(cx);
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
    assert_paints_active_background(&mut first, "initial first window");
    assert_paints_active_background(&mut second, "initial second window");

    let preview = cx.update(|cx| preview_theme(cx, "One Evening"));
    cx.read(|cx| assert_eq!(active_theme(cx), "One Evening"));
    pump_frames(&mut first);
    pump_frames(&mut second);
    assert_paints_color(&mut first, 0x2233_44ff, "preview first window");
    assert_paints_color(&mut second, 0x2233_44ff, "preview second window");

    // Neither the settings file nor the published setting changes during preview.
    assert_eq!(fs::read(&settings).unwrap(), before_bytes);
    assert_eq!(
        fs::metadata(&settings).unwrap().modified().unwrap(),
        before_mtime
    );
    assert_eq!(
        cx.read(|cx| yard_settings::saved_section(cx, "theme")),
        before_setting
    );

    // Dropping the preview restores the configured theme in every window.
    drop(preview);
    pump_frames(&mut first);
    pump_frames(&mut second);
    cx.read(|cx| {
        assert_eq!(active_theme(cx), "One Dark");
        assert_eq!(rgba_bytes(cx.theme().colors().background), configured_bg);
    });
    assert_paints_active_background(&mut first, "restored first window");
    assert_paints_active_background(&mut second, "restored second window");
}

#[gpui::test]
fn overlapping_and_unregistered_previews_follow_the_newest_valid_one(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let settings = temp.path().join("settings.json");
    let dir = write_themes(&temp, &[("preview.json", PREVIEW_THEMES)]);
    cx.update(|cx| {
        startup(
            cx,
            &settings,
            r#"{"theme": {"mode": "dark", "dark": "One Dark"}}"#,
            Appearance::Light,
            false,
        );
        assert_eq!(load_user_themes(cx, &dir), 2);
    });
    let mut visual = open_canvas(cx);

    let older = cx.update(|cx| preview_theme(cx, "One Evening"));
    pump_frames(&mut visual);
    cx.read(|cx| assert_eq!(active_theme(cx), "One Evening"));
    assert_paints_color(&mut visual, 0x2233_44ff, "older preview");

    let newer = cx.update(|cx| preview_theme(cx, "One Late"));
    pump_frames(&mut visual);
    cx.read(|cx| assert_eq!(active_theme(cx), "One Late"));
    assert_paints_color(&mut visual, 0xeedd_ccff, "newer preview");

    // Dropping the older handle leaves the newer preview in place.
    drop(older);
    pump_frames(&mut visual);
    cx.read(|cx| assert_eq!(active_theme(cx), "One Late"));
    assert_paints_color(&mut visual, 0xeedd_ccff, "after dropping older");

    // Dropping the newer handle restores the configured theme.
    drop(newer);
    pump_frames(&mut visual);
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
    assert_paints_active_background(&mut visual, "after dropping newer");

    // An unregistered name leaves the configured theme untouched.
    let missing = cx.update(|cx| preview_theme(cx, "No Such Theme"));
    pump_frames(&mut visual);
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
    assert_paints_active_background(&mut visual, "unregistered preview");
    drop(missing);
    pump_frames(&mut visual);
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
}

#[gpui::test]
fn held_preview_survives_setting_appearance_and_theme_list_changes_then_resolves_latest(
    cx: &mut TestAppContext,
) {
    let temp = TempDir::new();
    let settings = temp.path().join("settings.json");
    let dir = write_themes(&temp, &[("preview.json", PREVIEW_THEMES)]);
    cx.update(|cx| {
        startup(
            cx,
            &settings,
            r#"{"theme": {"mode": "system", "dark": "One Dark", "light": "One Light"}}"#,
            Appearance::Dark,
            true,
        );
        assert_eq!(load_user_themes(cx, &dir), 2);
    });
    let mut visual = open_canvas(cx);
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));

    let preview = cx.update(|cx| preview_theme(cx, "One Evening"));
    pump_frames(&mut visual);
    cx.read(|cx| assert_eq!(active_theme(cx), "One Evening"));

    // 1. Settings change while the preview is held.
    fs::write(
        &settings,
        r#"{"theme": {"mode": "system", "dark": "One Dark", "light": "One Late"}}"#,
    )
    .unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    pump_frames(&mut visual);
    cx.read(|cx| {
        assert_eq!(
            yard_settings::saved_section(cx, "theme").unwrap()["light"],
            json!("One Late"),
            "settings change must have published while preview is held"
        );
        assert_eq!(active_theme(cx), "One Evening");
    });

    // 2. System appearance change while the preview is held (test windows report Light).
    let appearance_window = cx.add_window(|window, cx| {
        follow_appearance(window, cx);
        ThemeCanvas
    });
    let mut appearance_visual = VisualTestContext::from_window(appearance_window.into(), cx);
    pump_frames(&mut visual);
    pump_frames(&mut appearance_visual);
    cx.read(|cx| {
        assert_eq!(SystemAppearance::global(cx).0, Appearance::Light);
        assert_eq!(active_theme(cx), "One Evening");
    });

    // 3. Theme list change while the preview is held.
    fs::write(dir.join("extra.json"), EXTRA_THEMES).unwrap();
    cx.update(|cx| assert_eq!(load_user_themes(cx, &dir), 3));
    pump_frames(&mut visual);
    cx.read(|cx| assert_eq!(active_theme(cx), "One Evening"));
    assert_paints_color(&mut visual, 0x2233_44ff, "held through all changes");

    // Dropping the preview resolves to what settings and system appearance select now.
    drop(preview);
    pump_frames(&mut visual);
    pump_frames(&mut appearance_visual);
    cx.read(|cx| assert_eq!(active_theme(cx), "One Late"));
    assert_paints_color(&mut visual, 0xeedd_ccff, "resolved after drop");
    assert_paints_color(
        &mut appearance_visual,
        0xeedd_ccff,
        "second window after drop",
    );
}

#[gpui::test]
fn choose_theme_shows_before_the_write_ends_and_reverts_when_refused(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let settings = temp.path().join("settings.json");
    cx.update(|cx| {
        startup(
            cx,
            &settings,
            r#"{"theme": {"mode": "dark", "dark": "One Dark", "light": "One Light"}}"#,
            Appearance::Light,
            false,
        );
    });
    let mut visual = open_canvas(cx);
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));

    // Successful write: the chosen theme shows before the background write completes.
    cx.update(|cx| choose_theme(cx, "One Light"));
    cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&settings).unwrap()).unwrap()["theme"]["mode"],
        json!("dark"),
        "expected the queued write not to have finished on disk yet"
    );
    cx.run_until_parked();
    pump_frames(&mut visual);
    cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&settings).unwrap()).unwrap()["theme"]["mode"],
        json!("light")
    );

    // Refused write: the chosen theme previews while pending, then reverts on refusal.
    let broken = b"{ not json";
    fs::write(&settings, broken).unwrap();
    cx.update(|cx| choose_theme(cx, "One Dark"));
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
    cx.run_until_parked();
    pump_frames(&mut visual);
    assert_eq!(fs::read(&settings).unwrap(), broken);
    cx.read(|cx| assert_eq!(active_theme(cx), "One Light"));
    assert_paints_active_background(&mut visual, "reverted after refused choose_theme");
}
