use gpui::{
    AppContext as _, Bounds, Context, DevicePixels, Entity, Focusable as _, Font, FontId,
    FontMetrics, FontRun, GlyphId, InteractiveElement, IntoElement, LineLayout, Modifiers,
    NoopTextSystem, ParentElement, Pixels, PlatformTextSystem, Render, RenderGlyphParams, Result,
    Size, Styled, TestAppContext, TestDispatcher, TextRenderingMode, VisualTestContext, Window,
    div, px,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
use yard_shell::Extension;
use yard_test::TestApp;
use yard_ui::TextInput;

#[cfg(target_os = "macos")]
const TOGGLE_KEY: &str = "cmd-shift-p";
#[cfg(not(target_os = "macos"))]
const TOGGLE_KEY: &str = "ctrl-shift-p";

#[cfg(target_os = "macos")]
const SELECT_ALL: &str = "cmd-a";
#[cfg(not(target_os = "macos"))]
const SELECT_ALL: &str = "ctrl-a";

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
    fn add_fonts(&self, fonts: Vec<std::borrow::Cow<'static, [u8]>>) -> Result<()> {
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

/// Parses a flat JSON object (`{"key": "value", ...}`) without requiring `serde_json`.
fn parse_flat_json_object(source: &str) -> BTreeMap<String, String> {
    let bytes = source.as_bytes();
    let mut i = 0usize;

    let skip_ws = |i: &mut usize| {
        while *i < bytes.len() && bytes[*i].is_ascii_whitespace() {
            *i += 1;
        }
    };

    let parse_string = |i: &mut usize| -> String {
        assert_eq!(bytes.get(*i), Some(&b'"'), "expected '\"' in JSON catalog");
        *i += 1;
        let mut out = String::new();
        while *i < bytes.len() {
            let ch = source[*i..].chars().next().unwrap();
            *i += ch.len_utf8();
            match ch {
                '"' => return out,
                '\\' => {
                    let esc = source[*i..].chars().next().expect("unterminated escape");
                    *i += esc.len_utf8();
                    match esc {
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        '/' => out.push('/'),
                        'b' => out.push('\u{0008}'),
                        'f' => out.push('\u{000c}'),
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        'u' => {
                            let hex = &source[*i..*i + 4];
                            *i += 4;
                            let code = u32::from_str_radix(hex, 16).expect("valid \\uXXXX escape");
                            out.push(char::from_u32(code).expect("valid unicode scalar"));
                        }
                        other => panic!("unsupported JSON escape \\{other}"),
                    }
                }
                other => out.push(other),
            }
        }
        panic!("unterminated JSON string");
    };

    skip_ws(&mut i);
    assert_eq!(bytes.get(i), Some(&b'{'), "catalog must be a JSON object");
    i += 1;

    let mut map = BTreeMap::new();
    loop {
        skip_ws(&mut i);
        if bytes.get(i) == Some(&b'}') {
            break;
        }
        let key = parse_string(&mut i);
        skip_ws(&mut i);
        assert_eq!(bytes.get(i), Some(&b':'), "expected ':' after key {key:?}");
        i += 1;
        skip_ws(&mut i);
        if bytes.get(i) == Some(&b'"') {
            let value = parse_string(&mut i);
            map.insert(key, value);
        } else if bytes.get(i) == Some(&b'{') {
            // Skip nested plural object if any.
            let mut depth = 0usize;
            while i < bytes.len() {
                match bytes[i] {
                    b'"' => {
                        let _ = parse_string(&mut i);
                    }
                    b'{' => {
                        depth += 1;
                        i += 1;
                    }
                    b'}' => {
                        depth -= 1;
                        i += 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => i += 1,
                }
            }
        } else {
            panic!("unexpected JSON value for key {key:?}");
        }
        skip_ws(&mut i);
        if bytes.get(i) == Some(&b',') {
            i += 1;
        } else {
            assert_eq!(bytes.get(i), Some(&b'}'), "expected ',' or '}}' in JSON");
            break;
        }
    }
    map
}

fn load_catalog_pair_from(rel_dir: &str, en_candidates: &[&str]) -> (Vec<String>, Vec<String>) {
    let locales = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(rel_dir)
        .join("locales");
    let en = parse_flat_json_object(&fs::read_to_string(locales.join("en.json")).expect("en.json"));
    let vi = parse_flat_json_object(&fs::read_to_string(locales.join("vi.json")).expect("vi.json"));

    let mut matched_en = Vec::new();
    let mut matched_vi = Vec::new();
    for (key, en_val) in &en {
        if en_candidates.contains(&en_val.as_str()) {
            let vi_val = vi
                .get(key)
                .unwrap_or_else(|| panic!("{rel_dir}/locales/vi.json missing key {key:?}"))
                .clone();
            assert_ne!(
                vi_val, *en_val,
                "{rel_dir}.{key} must have a distinct Vietnamese translation"
            );
            matched_en.push(en_val.clone());
            matched_vi.push(vi_val);
        }
    }
    assert!(
        !matched_en.is_empty(),
        "{rel_dir}/locales/en.json must define one of {en_candidates:?}"
    );
    (matched_en, matched_vi)
}

fn load_catalog_pair(en_candidates: &[&str]) -> (Vec<String>, Vec<String>) {
    load_catalog_pair_from(".", en_candidates)
}

fn load_shell_catalog_pair(en_candidates: &[&str]) -> (Vec<String>, Vec<String>) {
    load_catalog_pair_from("../../crates/yard_shell", en_candidates)
}

fn load_ui_catalog_pair(en_candidates: &[&str]) -> (Vec<String>, Vec<String>) {
    load_catalog_pair_from("../../crates/yard_ui", en_candidates)
}

fn write_locale_setting(app: &TestApp, cx: &mut TestAppContext, locale: &str) {
    let json = format!("{{\"language\": {{\"locale\": \"{locale}\"}}}}\n");
    fs::write(app.paths().settings_file(), json).expect("write settings.json");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), locale));
}

#[test]
fn command_palette_placeholder_and_empty_message_follow_language_live() {
    let (en_placeholders, vi_placeholders) =
        load_catalog_pair(&["Execute a command...", "Execute a command…"]);
    let (en_empty, vi_empty) = load_catalog_pair(&["No matches"]);

    let recorder = RecordingTextSystem::default();
    let mut cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(recorder.clone()),
    );

    let app = TestApp::builder()
        .extension("command_palette", command_palette::init)
        .boot(&mut cx);
    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), "en"));

    let mut visual = app.visual(&cx);
    visual.simulate_keystrokes(TOGGLE_KEY);
    app.draw(&mut cx);
    assert!(
        visual.update(|window, cx| yard_shell::has_modal(window, cx)),
        "command palette opens"
    );

    // 1. Placeholder starts in English.
    recorder.clear(&cx);
    app.draw(&mut cx);
    let lines = recorder.snapshot();
    assert!(
        en_placeholders.iter().any(|en| lines.contains(en)),
        "open command palette must show English placeholder ({en_placeholders:?}), got {lines:?}"
    );
    assert!(
        vi_placeholders.iter().all(|vi| !lines.contains(vi)),
        "in English, command palette must not show Vietnamese placeholder, got {lines:?}"
    );

    // 2. Switching to Vietnamese while open updates the placeholder live without reopening.
    write_locale_setting(&app, &mut cx, "vi");
    assert!(
        visual.update(|window, cx| yard_shell::has_modal(window, cx)),
        "command palette remains open on live language switch"
    );
    recorder.clear(&cx);
    app.draw(&mut cx);
    let lines = recorder.snapshot();
    assert!(
        vi_placeholders.iter().any(|vi| lines.contains(vi)),
        "after switching live to vi, command palette must show Vietnamese placeholder ({vi_placeholders:?}), got {lines:?}"
    );
    assert!(
        en_placeholders.iter().all(|en| !lines.contains(en)),
        "after switching live to vi, command palette must not keep English placeholder, got {lines:?}"
    );

    // 3. Typing an unmatched query shows the empty message in Vietnamese.
    visual.simulate_input("zzzznomatch");
    app.draw(&mut cx);
    recorder.clear(&cx);
    app.draw(&mut cx);
    let lines = recorder.snapshot();
    assert!(
        vi_empty.iter().any(|vi| lines.contains(vi)),
        "unmatched query in vi must show Vietnamese empty message ({vi_empty:?}), got {lines:?}"
    );
    assert!(
        en_empty.iter().all(|en| !lines.contains(en)),
        "unmatched query in vi must not show English empty message, got {lines:?}"
    );

    // 4. Switching back to English while still showing the empty list updates the empty message live.
    write_locale_setting(&app, &mut cx, "en");
    assert!(
        visual.update(|window, cx| yard_shell::has_modal(window, cx)),
        "command palette remains open when switching back to en"
    );
    recorder.clear(&cx);
    app.draw(&mut cx);
    let lines = recorder.snapshot();
    assert!(
        en_empty.iter().any(|en| lines.contains(en)),
        "after switching live back to en, empty message must update to English ({en_empty:?}), got {lines:?}"
    );
    assert!(
        vi_empty.iter().all(|vi| !lines.contains(vi)),
        "after switching live back to en, empty message must not stay Vietnamese, got {lines:?}"
    );

    // 5. Clearing the query reveals the placeholder updated back to English.
    visual.simulate_keystrokes(SELECT_ALL);
    visual.simulate_keystrokes("backspace");
    app.draw(&mut cx);
    recorder.clear(&cx);
    app.draw(&mut cx);
    let lines = recorder.snapshot();
    assert!(
        en_placeholders.iter().any(|en| lines.contains(en)),
        "after clearing query in en, placeholder must be English ({en_placeholders:?}), got {lines:?}"
    );
    assert!(
        vi_placeholders.iter().all(|vi| !lines.contains(vi)),
        "after clearing query in en, placeholder must not be Vietnamese, got {lines:?}"
    );
}

fn collect_palette_lines(
    app: &TestApp,
    visual: &mut VisualTestContext,
    cx: &mut TestAppContext,
    recorder: &RecordingTextSystem,
    steps: usize,
) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    for step in 0..=steps {
        if step > 0 {
            visual.simulate_keystrokes("down");
        }
        recorder.clear(cx);
        app.draw(cx);
        seen.extend(recorder.snapshot());
    }
    seen
}

struct InputHost {
    input: Entity<TextInput>,
}

impl Render for InputHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(
            div()
                .debug_selector(|| "HOST-INPUT".into())
                .w(px(240.))
                .h(px(32.))
                .child(self.input.clone()),
        )
    }
}

fn init_input_host(cx: &mut gpui::App, ext: &Extension) {
    ext.register(cx, "input_host.view", &[], |_, _, window, cx| {
        let input = cx.new(|cx| TextInput::new(window, cx).label("Host input"));
        window.focus(&input.focus_handle(cx), cx);
        cx.new(|_| InputHost { input }).into()
    });
    ext.place_root(cx, "root", "input_host.view");
}

#[test]
fn command_palette_builtin_rows_switch_live() {
    let (en_new_window, vi_new_window) = load_shell_catalog_pair(&["yard: new window"]);

    let recorder = RecordingTextSystem::default();
    let mut cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(recorder.clone()),
    );

    let app = TestApp::builder()
        .extension("command_palette", command_palette::init)
        .boot(&mut cx);
    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), "en"));

    let mut visual = app.visual(&cx);
    let action_count = visual.update(|window, cx| window.available_actions(cx).len());
    visual.simulate_keystrokes(TOGGLE_KEY);
    app.draw(&mut cx);
    assert!(
        visual.update(|window, cx| yard_shell::has_modal(window, cx)),
        "command palette opens"
    );

    // 1. Open palette lists built-in commands in English.
    let en_lines = collect_palette_lines(&app, &mut visual, &mut cx, &recorder, action_count + 2);
    assert!(
        en_new_window.iter().any(|en| en_lines.contains(en)),
        "open command palette in en must show New Window ({en_new_window:?}), got {en_lines:?}"
    );
    assert!(
        en_lines.contains("yard: close window"),
        "open command palette in en must show Close Window (\"yard: close window\"), got {en_lines:?}"
    );
    assert!(
        vi_new_window.iter().all(|vi| !en_lines.contains(vi)),
        "in en, command palette must not show Vietnamese New Window, got {en_lines:?}"
    );

    // 2. Switching to Vietnamese while open updates built-in command rows live without reopening.
    write_locale_setting(&app, &mut cx, "vi");
    assert!(
        visual.update(|window, cx| yard_shell::has_modal(window, cx)),
        "command palette remains open on live language switch"
    );
    let vi_lines = collect_palette_lines(&app, &mut visual, &mut cx, &recorder, action_count + 2);
    assert!(
        vi_new_window.iter().any(|vi| vi_lines.contains(vi)),
        "after switching live to vi, command palette must show Vietnamese New Window ({vi_new_window:?}), got {vi_lines:?}"
    );
    assert!(
        en_new_window.iter().all(|en| !vi_lines.contains(en)),
        "after switching live to vi, command palette must not keep English New Window, got {vi_lines:?}"
    );
    assert!(
        !vi_lines.contains("yard: close window"),
        "after switching live to vi, command palette must not keep raw English \"yard: close window\", got {vi_lines:?}"
    );
    let (en_close_window, vi_close_window) = load_shell_catalog_pair(&["yard: close window"]);
    assert!(
        vi_close_window.iter().any(|vi| vi_lines.contains(vi)),
        "after switching live to vi, command palette must show Vietnamese Close Window ({vi_close_window:?}), got {vi_lines:?}"
    );

    // 3. Switching back to English while still open restores the English rows live.
    write_locale_setting(&app, &mut cx, "en");
    assert!(
        visual.update(|window, cx| yard_shell::has_modal(window, cx)),
        "command palette remains open when switching back to en"
    );
    let en_again = collect_palette_lines(&app, &mut visual, &mut cx, &recorder, action_count + 2);
    assert!(
        en_new_window.iter().any(|en| en_again.contains(en)),
        "after switching live back to en, command palette must restore English New Window, got {en_again:?}"
    );
    assert!(
        en_close_window.iter().any(|en| en_again.contains(en)),
        "after switching live back to en, command palette must restore English Close Window, got {en_again:?}"
    );
    assert!(
        vi_new_window.iter().all(|vi| !en_again.contains(vi)),
        "after switching live back to en, Vietnamese New Window must not remain, got {en_again:?}"
    );
    assert!(
        vi_close_window.iter().all(|vi| !en_again.contains(vi)),
        "after switching live back to en, Vietnamese Close Window must not remain, got {en_again:?}"
    );
}

#[test]
fn command_palette_in_vietnamese_never_shows_raw_english_platform_actions() {
    let (_, vi_new_window) = load_shell_catalog_pair(&["yard: new window"]);

    let recorder = RecordingTextSystem::default();
    let mut cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(recorder.clone()),
    );

    let app = TestApp::builder()
        .extension("command_palette", command_palette::init)
        .extension("input_host", init_input_host)
        .boot(&mut cx);
    write_locale_setting(&app, &mut cx, "vi");

    let mut visual = app.visual(&cx);
    let input_bounds = visual
        .debug_bounds("HOST-INPUT")
        .expect("host text input bounds");
    visual.simulate_click(input_bounds.center(), Modifiers::default());
    visual.simulate_input("first second");
    visual.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    app.draw(&mut cx);

    let platform_actions: BTreeSet<String> = visual.update(|window, cx| {
        window
            .available_actions(cx)
            .into_iter()
            .map(|action| action.name().to_owned())
            .filter(|name| {
                !yard_ui::is_action_hidden(cx, name)
                    && (name.starts_with("yard::")
                        || name.starts_with("text_input::")
                        || name.starts_with("settings_editor::")
                        || name.starts_with("command_palette::"))
            })
            .collect()
    });
    let required = vec![
        "yard::NewWindow",
        "yard::CloseWindow",
        "yard::Minimize",
        "yard::Zoom",
        "yard::Quit",
        "yard::ShowApp",
        "yard::ToggleZoom",
        "yard::Hide",
        "yard::SelectNextTab",
        "yard::SelectPreviousTab",
        "yard::FocusLeft",
        "yard::FocusRight",
        "yard::FocusUp",
        "yard::FocusDown",
        "yard::IncreaseInterfaceSize",
        "yard::DecreaseInterfaceSize",
        "yard::ResetInterfaceSize",
        "yard::ToggleThemeMode",
        "text_input::SelectAll",
        "text_input::Cut",
        "text_input::Copy",
        "text_input::Paste",
        "yard::Undo",
        "yard::Redo",
        #[cfg(target_os = "macos")]
        "yard::HideApp",
        #[cfg(target_os = "macos")]
        "yard::HideOthers",
        #[cfg(target_os = "macos")]
        "yard::ShowAll",
    ];

    for required in required {
        assert!(
            platform_actions.contains(required),
            "expected {required:?} in available platform actions before opening palette, got {platform_actions:?}"
        );
    }
    for hidden in ["text_input::Backspace", "text_input::Left"] {
        assert!(
            !platform_actions.contains(hidden),
            "expected hidden action {hidden:?} to be excluded from visible platform actions"
        );
    }

    visual.simulate_keystrokes(TOGGLE_KEY);
    app.draw(&mut cx);
    assert!(
        visual.update(|window, cx| yard_shell::has_modal(window, cx)),
        "command palette opens from focused TextInput"
    );

    let vi_lines = collect_palette_lines(
        &app,
        &mut visual,
        &mut cx,
        &recorder,
        platform_actions.len() + 4,
    );
    assert!(
        vi_new_window.iter().any(|vi| vi_lines.contains(vi)),
        "open command palette in vi must render translated commands ({vi_new_window:?}), got {vi_lines:?}"
    );

    let untranslated: Vec<(String, String)> = platform_actions
        .iter()
        .filter_map(|name| {
            let raw = yard_keymap::humanize_action_name(name);
            vi_lines.contains(&raw).then(|| (name.clone(), raw))
        })
        .collect();
    assert!(
        untranslated.is_empty(),
        "in vi, command palette must not show raw humanized English names for platform actions, found: {untranslated:#?}"
    );
}

#[test]
fn command_palette_shows_standard_menu_actions_in_en_and_vi() {
    let expected_actions: Vec<(&str, Vec<String>, Vec<String>)> = vec![
        (
            "yard::Minimize",
            load_shell_catalog_pair(&["yard: minimize", "yard: minimize window"]).0,
            load_shell_catalog_pair(&["yard: minimize", "yard: minimize window"]).1,
        ),
        (
            "yard::Zoom",
            load_shell_catalog_pair(&["yard: zoom", "yard: zoom window"]).0,
            load_shell_catalog_pair(&["yard: zoom", "yard: zoom window"]).1,
        ),
        (
            "yard::CloseWindow",
            load_shell_catalog_pair(&["yard: close window"]).0,
            load_shell_catalog_pair(&["yard: close window"]).1,
        ),
        ("yard::Undo", vec!["Undo".into()], vec!["Hoàn tác".into()]),
        ("yard::Redo", vec!["Redo".into()], vec!["Làm lại".into()]),
        (
            "text_input::Cut",
            load_ui_catalog_pair(&["text input: cut"]).0,
            load_ui_catalog_pair(&["text input: cut"]).1,
        ),
        (
            "text_input::Copy",
            load_ui_catalog_pair(&["text input: copy"]).0,
            load_ui_catalog_pair(&["text input: copy"]).1,
        ),
        (
            "text_input::Paste",
            load_ui_catalog_pair(&["text input: paste"]).0,
            load_ui_catalog_pair(&["text input: paste"]).1,
        ),
        (
            "text_input::SelectAll",
            load_ui_catalog_pair(&["text input: select all"]).0,
            load_ui_catalog_pair(&["text input: select all"]).1,
        ),
        #[cfg(target_os = "macos")]
        {
            let (en, vi) = load_shell_catalog_pair(&["yard: hide app", "yard: hide application"]);
            ("yard::HideApp", en, vi)
        },
        #[cfg(target_os = "macos")]
        {
            let (en, vi) = load_shell_catalog_pair(&[
                "yard: hide others",
                "yard: hide other apps",
                "yard: hide other applications",
            ]);
            ("yard::HideOthers", en, vi)
        },
        #[cfg(target_os = "macos")]
        {
            let (en, vi) = load_shell_catalog_pair(&[
                "yard: show all",
                "yard: show all apps",
                "yard: show all windows",
            ]);
            ("yard::ShowAll", en, vi)
        },
    ];

    let recorder = RecordingTextSystem::default();
    let mut cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(recorder.clone()),
    );

    let app = TestApp::builder()
        .extension("command_palette", command_palette::init)
        .extension("input_host", init_input_host)
        .boot(&mut cx);
    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), "en"));

    let mut visual = app.visual(&cx);
    let input_bounds = visual
        .debug_bounds("HOST-INPUT")
        .expect("host text input bounds");
    visual.simulate_click(input_bounds.center(), Modifiers::default());
    visual.simulate_input("first second");
    visual.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    app.draw(&mut cx);

    let action_count = visual.update(|window, cx| window.available_actions(cx).len());
    visual.simulate_keystrokes(TOGGLE_KEY);
    app.draw(&mut cx);
    assert!(
        visual.update(|window, cx| yard_shell::has_modal(window, cx)),
        "command palette opens from focused TextInput"
    );

    // 1. In English, every standard menu action shows its English label.
    let en_lines = collect_palette_lines(&app, &mut visual, &mut cx, &recorder, action_count + 4);
    for (action_name, en_labels, vi_labels) in &expected_actions {
        assert!(
            en_labels.iter().any(|label| en_lines.contains(label)),
            "in en, command palette must show {action_name} ({en_labels:?}), got {en_lines:?}"
        );
        assert!(
            vi_labels.iter().all(|label| !en_lines.contains(label)),
            "in en, command palette must not show Vietnamese {action_name} ({vi_labels:?}), got {en_lines:?}"
        );
    }

    // 2. Switching live to Vietnamese replaces every action label with its Vietnamese string.
    write_locale_setting(&app, &mut cx, "vi");
    assert!(
        visual.update(|window, cx| yard_shell::has_modal(window, cx)),
        "command palette stays open on live switch to vi"
    );
    let vi_lines = collect_palette_lines(&app, &mut visual, &mut cx, &recorder, action_count + 4);
    for (action_name, en_labels, vi_labels) in &expected_actions {
        assert!(
            vi_labels.iter().any(|label| vi_lines.contains(label)),
            "in vi, command palette must show translated {action_name} ({vi_labels:?}), got {vi_lines:?}"
        );
        assert!(
            en_labels.iter().all(|label| !vi_lines.contains(label)),
            "in vi, command palette must not keep English {action_name} ({en_labels:?}), got {vi_lines:?}"
        );
        let raw = yard_keymap::humanize_action_name(action_name);
        assert!(
            !vi_lines.contains(&raw),
            "in vi, command palette must not fall back to raw {raw:?} for {action_name}"
        );
    }

    // 3. Switching back to English restores every English label.
    write_locale_setting(&app, &mut cx, "en");
    let en_again = collect_palette_lines(&app, &mut visual, &mut cx, &recorder, action_count + 4);
    for (action_name, en_labels, vi_labels) in &expected_actions {
        assert!(
            en_labels.iter().any(|label| en_again.contains(label)),
            "after switching back to en, command palette must restore {action_name} ({en_labels:?}), got {en_again:?}"
        );
        assert!(
            vi_labels.iter().all(|label| !en_again.contains(label)),
            "after switching back to en, Vietnamese {action_name} ({vi_labels:?}) must not remain"
        );
    }
}

#[test]
fn command_palette_with_focused_text_input_hides_internal_markers_and_localizes_undo_redo() {
    let recorder = RecordingTextSystem::default();
    let mut cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(recorder.clone()),
    );

    let app = TestApp::builder()
        .extension("command_palette", command_palette::init)
        .extension("input_host", init_input_host)
        .boot(&mut cx);
    let mut visual = app.visual(&cx);
    let input_bounds = visual
        .debug_bounds("HOST-INPUT")
        .expect("host text input bounds");

    let assert_no_internal_marker = |visual: &mut VisualTestContext, lines: &BTreeSet<String>| {
        let leaked_actions: Vec<String> = visual.update(|window, cx| {
            window
                .available_actions(cx)
                .into_iter()
                .map(|action| action.name().to_owned())
                .filter(|name| {
                    name.starts_with("yard_ui::")
                        || name.to_lowercase().contains("texthistorytarget")
                })
                .collect()
        });
        assert!(
            leaked_actions.is_empty(),
            "internal marker actions must not appear in available_actions: {leaked_actions:?}"
        );
        let leaked_labels: Vec<&String> = lines
            .iter()
            .filter(|line| {
                let lower = line.to_lowercase();
                lower.contains("text history target") || lower.contains("yard ui:")
            })
            .collect();
        assert!(
            leaked_labels.is_empty(),
            "internal marker actions must not appear in Command Palette: {leaked_labels:?}"
        );
    };

    // 1. Empty TextInput: neither Undo/Redo nor any internal marker action is listed.
    visual.simulate_click(input_bounds.center(), Modifiers::default());
    app.draw(&mut cx);
    let empty_actions: BTreeSet<String> = visual.update(|window, cx| {
        window
            .available_actions(cx)
            .into_iter()
            .map(|action| action.name().to_owned())
            .collect()
    });
    assert!(
        !empty_actions.contains("yard::Undo") && !empty_actions.contains("yard::Redo"),
        "empty TextInput must not expose Undo/Redo: {empty_actions:?}"
    );
    visual.simulate_keystrokes(TOGGLE_KEY);
    app.draw(&mut cx);
    assert!(visual.update(|window, cx| yard_shell::has_modal(window, cx)));
    let empty_lines = collect_palette_lines(
        &app,
        &mut visual,
        &mut cx,
        &recorder,
        empty_actions.len() + 4,
    );
    assert_no_internal_marker(&mut visual, &empty_lines);
    assert!(
        !empty_lines.contains("Undo") && !empty_lines.contains("Redo"),
        "empty TextInput must not list Undo or Redo in Command Palette: {empty_lines:?}"
    );

    // Close palette and create both undo and redo history in TextInput.
    visual.simulate_keystrokes("escape");
    app.draw(&mut cx);
    assert!(!visual.update(|window, cx| yard_shell::has_modal(window, cx)));

    visual.simulate_click(input_bounds.center(), Modifiers::default());
    visual.simulate_input("first second");
    visual.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    app.draw(&mut cx);

    let active_actions: BTreeSet<String> = visual.update(|window, cx| {
        window
            .available_actions(cx)
            .into_iter()
            .map(|action| action.name().to_owned())
            .collect()
    });
    assert!(
        active_actions.contains("yard::Undo") && active_actions.contains("yard::Redo"),
        "TextInput with undo and redo history must expose yard::Undo and yard::Redo"
    );

    // 2. Open in English: Undo/Redo appear localized, no raw names or internal markers.
    visual.simulate_keystrokes(TOGGLE_KEY);
    app.draw(&mut cx);
    assert!(visual.update(|window, cx| yard_shell::has_modal(window, cx)));
    let en_lines = collect_palette_lines(
        &app,
        &mut visual,
        &mut cx,
        &recorder,
        active_actions.len() + 4,
    );
    assert_no_internal_marker(&mut visual, &en_lines);
    assert!(
        en_lines.contains("Undo") && en_lines.contains("Redo"),
        "English palette must show Undo and Redo, got {en_lines:?}"
    );
    assert!(
        !en_lines.contains("yard: undo") && !en_lines.contains("yard: redo"),
        "English palette must not show raw humanized yard: undo/redo, got {en_lines:?}"
    );

    // 3. Switch live to Vietnamese: Hoàn tác / Làm lại appear, no English or internal markers.
    write_locale_setting(&app, &mut cx, "vi");
    let vi_lines = collect_palette_lines(
        &app,
        &mut visual,
        &mut cx,
        &recorder,
        active_actions.len() + 4,
    );
    assert_no_internal_marker(&mut visual, &vi_lines);
    assert!(
        vi_lines.contains("Hoàn tác") && vi_lines.contains("Làm lại"),
        "Vietnamese palette must show Hoàn tác and Làm lại, got {vi_lines:?}"
    );
    assert!(
        !vi_lines.contains("Undo")
            && !vi_lines.contains("Redo")
            && !vi_lines.contains("yard: undo")
            && !vi_lines.contains("yard: redo"),
        "Vietnamese palette must not show English Undo/Redo or raw names, got {vi_lines:?}"
    );
}

fn page_action_uses_searchable_vietnamese_name(key: &str, action_name: &str) {
    let (en, vi) = if key.starts_with("action.") {
        (
            include_str!("../../../crates/yard_shell/locales/en.json"),
            include_str!("../../../crates/yard_shell/locales/vi.json"),
        )
    } else {
        (
            include_str!("../../../app/yard/locales/en.json"),
            include_str!("../../../app/yard/locales/vi.json"),
        )
    };
    let en = parse_flat_json_object(en);
    let vi = parse_flat_json_object(vi);
    let english = en.get(key).expect("English action label");
    let vietnamese = vi.get(key).expect("Vietnamese action label");
    assert_ne!(vietnamese, english);
    let recorder = RecordingTextSystem::default();
    let mut cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(recorder.clone()),
    );
    let app = TestApp::builder()
        .extension("command_palette", command_palette::init)
        .extension("input_host", init_input_host)
        .boot(&mut cx);
    write_locale_setting(&app, &mut cx, "vi");
    let mut visual = app.visual(&cx);
    let available = visual.update(|window, cx| window.available_actions(cx));
    assert!(
        available.iter().any(|action| action.name() == action_name),
        "{action_name} must be available before the modal opens"
    );
    visual.simulate_keystrokes(TOGGLE_KEY);
    app.draw(&mut cx);
    let labels = collect_palette_lines(&app, &mut visual, &mut cx, &recorder, available.len() + 4);
    assert!(
        labels.contains(vietnamese),
        "{action_name} must show the Vietnamese Window menu name {vietnamese:?}: {labels:?}"
    );
    assert!(
        !labels.contains(english),
        "{action_name} must not show English under vi"
    );
    visual.simulate_keystrokes(SELECT_ALL);
    visual.simulate_input(vietnamese);
    app.draw(&mut cx);
    recorder.clear(&cx);
    app.draw(&mut cx);
    let found = recorder.snapshot();
    assert!(
        found.contains(vietnamese),
        "searching the Vietnamese name must find {action_name}: {found:?}"
    );
    assert!(visual.debug_bounds("PICKER-ROW-0").is_some());
}
#[test]
fn next_page_has_a_searchable_vietnamese_name() {
    page_action_uses_searchable_vietnamese_name("menu.next_page", "yard::SelectNextPage");
}
#[test]
fn previous_page_has_a_searchable_vietnamese_name() {
    page_action_uses_searchable_vietnamese_name("menu.previous_page", "yard::SelectPreviousPage");
}
#[test]
fn close_page_has_a_searchable_vietnamese_name() {
    page_action_uses_searchable_vietnamese_name("action.close_page", "yard::ClosePage");
}

fn action_has_english_and_searchable_vietnamese_name(action_name: &str, english: &str) {
    let recorder = RecordingTextSystem::default();
    let mut cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(recorder.clone()),
    );
    let app = TestApp::builder()
        .extension("command_palette", command_palette::init)
        .extension("input_host", init_input_host)
        .boot(&mut cx);
    let mut visual = app.visual(&cx);
    let available = visual.update(|window, cx| window.available_actions(cx));
    assert!(
        available.iter().any(|action| action.name() == action_name),
        "{action_name} must be available before the modal opens"
    );

    visual.simulate_keystrokes(TOGGLE_KEY);
    app.draw(&mut cx);
    let en_lines =
        collect_palette_lines(&app, &mut visual, &mut cx, &recorder, available.len() + 4);
    assert!(
        en_lines.contains(english),
        "{action_name} must show {english:?} in English: {en_lines:?}"
    );
    visual.simulate_keystrokes(SELECT_ALL);
    visual.simulate_input(english);
    app.draw(&mut cx);
    recorder.clear(&cx);
    app.draw(&mut cx);
    assert!(
        recorder.snapshot().iter().any(|line| line == english),
        "searching {english:?} must find {action_name}"
    );
    assert!(visual.debug_bounds("PICKER-ROW-0").is_some());

    write_locale_setting(&app, &mut cx, "vi");
    visual.simulate_keystrokes(SELECT_ALL);
    visual.simulate_keystrokes("backspace");
    app.draw(&mut cx);
    let vi_lines =
        collect_palette_lines(&app, &mut visual, &mut cx, &recorder, available.len() + 4);
    assert!(
        !vi_lines.contains(english),
        "{action_name} must not stay English ({english:?}) under vi: {vi_lines:?}"
    );
    let raw = yard_keymap::humanize_action_name(action_name);
    assert!(
        !vi_lines.contains(&raw),
        "{action_name} must not fall back to raw {raw:?} under vi: {vi_lines:?}"
    );
}

#[test]
fn increase_interface_size_has_english_and_vietnamese_names() {
    action_has_english_and_searchable_vietnamese_name(
        "yard::IncreaseInterfaceSize",
        "Increase Interface Size",
    );
}

#[test]
fn decrease_interface_size_has_english_and_vietnamese_names() {
    action_has_english_and_searchable_vietnamese_name(
        "yard::DecreaseInterfaceSize",
        "Decrease Interface Size",
    );
}

#[test]
fn reset_interface_size_has_english_and_vietnamese_names() {
    action_has_english_and_searchable_vietnamese_name(
        "yard::ResetInterfaceSize",
        "Reset Interface Size",
    );
}

#[test]
fn toggle_theme_mode_has_english_and_vietnamese_names() {
    action_has_english_and_searchable_vietnamese_name(
        "yard::ToggleThemeMode",
        "Switch Between Light and Dark Theme",
    );
}
