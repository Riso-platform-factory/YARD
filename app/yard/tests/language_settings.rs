//! Integration tests for `locale-formats` (#74), part B:
//! the settings editor's Language dropdown (endonyms, sorting, keyboard selection,
//! `settings.json` persistence, live UI and formatted-value redraw, custom/private-use
//! configured tags with fallback notes, and late-registered catalogs).

#[allow(dead_code)]
#[path = "../../../crates/yard_ui/tests/support/a11y.rs"]
mod a11y;
use gpui::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, DevicePixels, Font, FontId,
    FontMetrics, FontRun, GlyphId, Hsla, IntoElement, LineLayout, Modifiers, NoopTextSystem,
    ParentElement, Pixels, PlatformTextSystem, Quad, Render, RenderGlyphParams, Result, Size,
    Styled, TestAppContext, TestDispatcher, TextRenderingMode, VisualTestContext, Window,
    WindowHandle,
    accesskit::{Role as A11yRole, Toggled},
    div, px, size,
};
use serde_json::{Value, json};
use std::{
    borrow::Cow,
    collections::BTreeSet,
    fs,
    path::Path,
    sync::{Arc, Mutex},
};
use yard_shell::{Extension, Shell};
use yard_test::{TestApp, press_key};
use yard_ui::{Label, Menu, v_flex};

/// Assumed catalog metadata key by which a catalog JSON gives its language's endonym
/// (matching YARD's Flutter-ARB-inspired JSON catalog design).
const ENDONYM_KEY: &str = "@language";

#[derive(Clone, Default)]
struct RecordingTextSystem {
    lines: Arc<Mutex<Vec<String>>>,
}

impl RecordingTextSystem {
    fn clear(&self, cx: &TestAppContext) {
        self.lines.lock().unwrap_or_else(|e| e.into_inner()).clear();
        // Flush GPUI's shaped-line cache so the next frame re-shapes every visible label.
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

struct ProbeCard;

impl Render for ProbeCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = v_flex()
            .size_full()
            .child(Label::new(yard_i18n::t(cx, "probe.greeting")))
            .child(Label::new(yard_i18n::format_number(cx, 1_234_567)));
        div().size_full().child(content)
    }
}

fn catalog_json(endonym: Option<&str>, greeting: &str) -> String {
    let mut object = serde_json::Map::new();
    if let Some(name) = endonym {
        object.insert(ENDONYM_KEY.into(), json!(name));
    }
    object.insert("greeting".into(), json!(greeting));
    Value::Object(object).to_string()
}

fn init_probe_with_fixtures(cx: &mut App, ext: &Extension) {
    // Do not set `@language` on `en` or `vi`: English and Tiếng Việt come from YARD's
    // own catalogs. Register `fi` ("Suomi") before `hu` ("Magyar") so neither
    // registration order nor BCP-47 tag order matches the expected endonym sort order.
    ext.register_strings(cx, "en", &catalog_json(None, "Hello from probe"))
        .unwrap();
    ext.register_strings(cx, "vi", &catalog_json(None, "Xin chào từ probe"))
        .unwrap();
    ext.register_strings(cx, "fi", &catalog_json(Some("Suomi"), "Hei kokeesta"))
        .unwrap();
    ext.register_strings(cx, "hu", &catalog_json(Some("Magyar"), "Helló a próbából"))
        .unwrap();
    ext.register_strings(cx, "zu", &catalog_json(None, "Sawubona"))
        .unwrap();
    ext.register(cx, "probe.card", &[], |_, _, _, cx| {
        cx.new(|_| ProbeCard).into()
    });
    ext.place_root(cx, "root", "probe.card");
}

fn init_probe_minimal(cx: &mut App, ext: &Extension) {
    ext.register_strings(cx, "en", &catalog_json(None, "Hello from probe"))
        .unwrap();
    ext.register_strings(cx, "vi", &catalog_json(None, "Xin chào từ probe"))
        .unwrap();
    ext.register(cx, "probe.card", &[], |_, _, _, cx| {
        cx.new(|_| ProbeCard).into()
    });
    ext.place_root(cx, "root", "probe.card");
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

fn has_border(quad: &Quad) -> bool {
    quad.border_widths.top.as_f32() > 0.
        || quad.border_widths.right.as_f32() > 0.
        || quad.border_widths.bottom.as_f32() > 0.
        || quad.border_widths.left.as_f32() > 0.
}

fn has_focus_ring_in(
    quads: &[Quad],
    bounds: Bounds<Pixels>,
    scale_factor: f32,
    border_focused: Hsla,
) -> bool {
    const TOLERANCE: f32 = 4.0;
    quads.iter().any(|quad| {
        if quad.border_color != border_focused || !has_border(quad) {
            return false;
        }
        let in_pixels = quad.bounds.map(|edge| px(edge.as_f32() / scale_factor));
        f32::from(in_pixels.left()) >= f32::from(bounds.left()) - TOLERANCE
            && f32::from(in_pixels.top()) >= f32::from(bounds.top()) - TOLERANCE
            && f32::from(in_pixels.right()) <= f32::from(bounds.right()) + TOLERANCE
            && f32::from(in_pixels.bottom()) <= f32::from(bounds.bottom()) + TOLERANCE
    })
}

fn ring_visible_on(visual: &mut VisualTestContext, selector: &'static str) -> bool {
    let Some(bounds) = visual.debug_bounds(selector) else {
        return false;
    };
    let (quads, scale, border_focused) = visual.update(|window, cx| {
        (
            window.painted_quads(),
            window.scale_factor(),
            yard_ui::palette(cx).border_focused,
        )
    });
    has_focus_ring_in(&quads, bounds, scale, border_focused)
}

fn focus_language_dropdown(
    visual: &mut VisualTestContext,
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
) {
    for _ in 0..20 {
        if ring_visible_on(visual, "field:language.locale") {
            return;
        }
        visual.simulate_keystrokes("tab");
        draw_frames(window, cx, 1);
    }
    panic!("Tab must reach field:language.locale");
}

fn open_language_section(
    app: &TestApp,
    cx: &mut TestAppContext,
) -> (WindowHandle<Shell>, VisualTestContext) {
    let window = app.window();
    cx.simulate_window_resize(window.into(), size(px(1000.), px(800.)));
    draw_frames(window, cx, 1);

    let mut visual = app.visual(cx);
    visual.simulate_accessibility_activation();
    visual.dispatch_action(settings_editor::Open);
    draw_frames(window, cx, 2);
    assert!(
        visual
            .update(|window, cx| yard_shell::open_pages(window, cx))
            .contains(&"settings_editor.settings".to_owned()),
        "settings_editor::Open opens the Settings page"
    );
    click(&mut visual, "settings-nav:general");
    draw_frames(window, cx, 1);
    assert!(
        visual.debug_bounds("field:language.locale").is_some(),
        "language section draws field:language.locale"
    );
    (window, visual)
}

fn capture_lines(
    recorder: &RecordingTextSystem,
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
) -> Vec<String> {
    recorder.clear(cx);
    draw_frames(window, cx, 1);
    recorder.snapshot()
}

// Settings occupies the body; inspect the previous page after returning to it,
// then reopen Settings so the next interaction keeps exercising the same flow.
fn capture_both_pages(
    recorder: &RecordingTextSystem,
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
) -> Vec<String> {
    let mut lines = capture_lines(recorder, window, cx);
    visual.dispatch_action(yard_shell::ClosePage);
    draw_frames(window, cx, 2);
    assert!(
        !visual
            .update(|window, cx| yard_shell::open_pages(window, cx))
            .contains(&"settings_editor.settings".to_owned())
    );
    lines.extend(capture_lines(recorder, window, cx));
    visual.dispatch_action(settings_editor::Open);
    draw_frames(window, cx, 2);
    click(visual, "settings-nav:general");
    draw_frames(window, cx, 1);
    lines
}

const MENU_ROWS: &[&str] = &[
    "menu-row-0",
    "menu-row-1",
    "menu-row-2",
    "menu-row-3",
    "menu-row-4",
    "menu-row-5",
    "menu-row-6",
    "menu-row-7",
    "menu-row-8",
    "menu-row-9",
    "menu-row-10",
    "menu-row-11",
];

fn assert_dropdown_rows(visual: &mut VisualTestContext, expected_items: &[&'static str]) {
    let mut previous_top = None;
    for (index, item_selector) in expected_items.iter().copied().enumerate() {
        let row_selector = MENU_ROWS[index];
        let row_bounds = visual
            .debug_bounds(row_selector)
            .unwrap_or_else(|| panic!("expected {row_selector} for {item_selector:?}"));
        let item_bounds = visual
            .debug_bounds(item_selector)
            .unwrap_or_else(|| panic!("expected dropdown option {item_selector:?}"));
        assert!(
            row_bounds.intersect(&item_bounds) == item_bounds,
            "row {index} must be {item_selector:?} (row={row_bounds:?}, item={item_bounds:?})"
        );
        if let Some(prev) = previous_top {
            assert!(
                row_bounds.top() > prev,
                "row {index} ({item_selector:?}) must sit below row {} ({:?} > {:?})",
                index - 1,
                row_bounds.top(),
                prev
            );
        }
        previous_top = Some(row_bounds.top());
    }
    let extra = MENU_ROWS[expected_items.len()];
    assert!(
        visual.debug_bounds(extra).is_none(),
        "dropdown must contain exactly {} rows (unexpected {extra})",
        expected_items.len()
    );
}

fn find_menu_row_index(
    visual: &mut VisualTestContext,
    item_selector: &'static str,
    max_rows: usize,
) -> usize {
    let item_bounds = visual
        .debug_bounds(item_selector)
        .unwrap_or_else(|| panic!("expected dropdown option {item_selector:?}"));
    for (index, &row_selector) in MENU_ROWS.iter().take(max_rows).enumerate() {
        if visual
            .debug_bounds(row_selector)
            .is_some_and(|row_bounds| row_bounds.intersect(&item_bounds) == item_bounds)
        {
            return index;
        }
    }
    panic!("could not find row index for {item_selector:?} among {max_rows} rows");
}

fn read_json(path: &Path) -> Value {
    let bytes = fs::read(path).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn build_app_with_recorder(
    settings: Value,
    probe: fn(&mut App, &Extension),
) -> (RecordingTextSystem, TestAppContext, TestApp) {
    let recorder = RecordingTextSystem::default();
    let mut cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(recorder.clone()),
    );
    let app = TestApp::builder()
        .settings(settings)
        .extension("settings_editor", settings_editor::init)
        .extension("probe", probe)
        .boot(&mut cx);
    (recorder, cx, app)
}

#[test]
fn language_dropdown_lists_follow_system_first_then_sorted_endonyms_and_tag_fallback() {
    let (recorder, mut cx, app) = build_app_with_recorder(json!({}), init_probe_with_fixtures);
    cx.update(|cx| yard_i18n::set_system_locale_for_tests(cx, Some("en")));

    let (window, mut visual) = open_language_section(&app, &mut cx);

    // Trigger displays "Follow system" when `language.locale` is unset.
    let collapsed_en = capture_lines(&recorder, window, &mut cx);
    assert!(
        collapsed_en.iter().any(|line| line == "Follow system"),
        "collapsed trigger must show 'Follow system' in English, got {collapsed_en:?}"
    );

    // Open the Language dropdown and check the exact order:
    // Follow system first, then endonyms sorted by name, with a catalog-without-endonym
    // falling back to its tag (`zu`).
    click(&mut visual, "field:language.locale");
    draw_frames(window, &mut cx, 3);
    assert_dropdown_rows(
        &mut visual,
        &[
            "MENU_ITEM-Follow system",
            "MENU_ITEM-English",
            "MENU_ITEM-Magyar",
            "MENU_ITEM-Suomi",
            "MENU_ITEM-Tiếng Việt",
            "MENU_ITEM-zu",
        ],
    );

    // Close the dropdown and switch system locale to Vietnamese while still following system.
    visual.simulate_keystrokes("escape");
    draw_frames(window, &mut cx, 2);
    cx.update(|cx| yard_i18n::set_system_locale_for_tests(cx, Some("vi")));
    draw_frames(window, &mut cx, 2);
    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), "vi"));

    // "Follow system" must be localized into Vietnamese, not remain English.
    let collapsed_vi = capture_lines(&recorder, window, &mut cx);
    assert!(
        !collapsed_vi.iter().any(|line| line == "Follow system"),
        "in vi, 'Follow system' must be localized, got {collapsed_vi:?}"
    );
    assert!(
        collapsed_vi.iter().any(|line| line == "Cài đặt")
            && collapsed_vi.iter().any(|line| line == "Ngôn ngữ"),
        "settings editor must render in Vietnamese, got {collapsed_vi:?}"
    );

    // Reopen in Vietnamese: row 0 is localized Follow system (no English "Follow system"),
    // while rows 1..5 keep each language's own endonym (or tag) in the same sorted order.
    click(&mut visual, "field:language.locale");
    draw_frames(window, &mut cx, 3);
    assert!(
        visual.debug_bounds("MENU_ITEM-Follow system").is_none(),
        "in vi, row 0 must not use the English 'Follow system' label"
    );
    let row0 = visual
        .debug_bounds("menu-row-0")
        .expect("localized Follow system row 0 exists");
    let mut previous_top = row0.top();
    for (index, item_selector) in [
        "MENU_ITEM-English",
        "MENU_ITEM-Magyar",
        "MENU_ITEM-Suomi",
        "MENU_ITEM-Tiếng Việt",
        "MENU_ITEM-zu",
    ]
    .into_iter()
    .enumerate()
    {
        let row_selector = MENU_ROWS[index + 1];
        let row_bounds = visual
            .debug_bounds(row_selector)
            .unwrap_or_else(|| panic!("expected {row_selector} for {item_selector:?} in vi"));
        let item_bounds = visual
            .debug_bounds(item_selector)
            .unwrap_or_else(|| panic!("expected {item_selector:?} in vi"));
        assert_eq!(row_bounds.intersect(&item_bounds), item_bounds);
        assert!(row_bounds.top() > previous_top);
        previous_top = row_bounds.top();
    }
    assert!(visual.debug_bounds("menu-row-6").is_none());
}

#[test]
fn choosing_each_language_and_follow_system_from_keyboard_writes_settings_and_redraws_ui() {
    let base_settings = json!({"theme": {"mode": "dark"}});
    let (recorder, mut cx, app) =
        build_app_with_recorder(base_settings.clone(), init_probe_with_fixtures);
    let settings_path = app.paths().settings_file();
    cx.update(|cx| yard_i18n::set_system_locale_for_tests(cx, Some("en")));

    let (window, mut visual) = open_language_section(&app, &mut cx);
    assert!(visual.debug_bounds("reset:language.locale").is_none());

    // Starting on Follow system (row 0), step through every language strictly from the keyboard:
    // index 1 = English ("en"), 2 = Magyar ("hu"), 3 = Suomi ("fi"),
    // 4 = Tiếng Việt ("vi"), 5 = zu ("zu").
    let steps = [
        ("en", "English", "Hello from probe", "space"),
        ("hu", "Magyar", "Helló a próbából", "enter"),
        ("fi", "Suomi", "Hei kokeesta", "enter"),
        ("vi", "Tiếng Việt", "Xin chào từ probe", "space"),
        ("zu", "zu", "Sawubona", "enter"),
    ];

    for (tag, endonym, greeting, open_key) in steps {
        focus_language_dropdown(&mut visual, window, &mut cx);
        press_key(&mut visual, open_key);
        draw_frames(window, &mut cx, 3);
        assert!(
            visual.debug_bounds("MENU_ITEM-English").is_some(),
            "{open_key} must open the focused language dropdown before choosing {tag:?}"
        );

        // Opening highlights the currently selected item, so one `down` advances to the next row.
        visual.simulate_keystrokes("down enter");
        draw_frames(window, &mut cx, 3);
        assert!(
            visual.debug_bounds("MENU_ITEM-English").is_none(),
            "Enter must close the language dropdown after choosing {tag:?}"
        );
        assert!(
            visual
                .update(|window, cx| yard_shell::open_pages(window, cx))
                .contains(&"settings_editor.settings".to_owned()),
            "choosing {tag:?} must keep the settings editor open"
        );

        // Updated value in `settings.json`, with untouched `theme` bytes preserved.
        let expected_json = json!({
            "theme": {"mode": "dark"},
            "language": {"locale": tag}
        });
        let raw = fs::read_to_string(&settings_path).unwrap();
        assert!(
            raw.starts_with("{\n  \"theme\": {\n    \"mode\": \"dark\"\n  }"),
            "bytes before the language section changed: {raw}"
        );
        assert_eq!(
            serde_json::from_str::<Value>(&raw).unwrap(),
            expected_json,
            "choosing {endonym:?} must write language.locale = {tag:?} to settings.json"
        );
        cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), tag));
        assert!(
            visual.debug_bounds("reset:language.locale").is_some(),
            "explicit language {tag:?} marks language.locale modified"
        );

        // UI redraws in the chosen language, including a formatted value from part A.
        let lines = capture_both_pages(&recorder, window, &mut cx, &mut visual);
        assert!(
            lines.iter().any(|line| line == greeting),
            "after choosing {tag:?}, probe greeting {greeting:?} must redraw, got {lines:?}"
        );
        assert!(
            lines.iter().any(|line| line == endonym),
            "after choosing {tag:?}, trigger must show {endonym:?}, got {lines:?}"
        );
        if tag == "vi" {
            assert!(
                lines.iter().any(|line| line == "Cài đặt")
                    && !lines.iter().any(|line| line == "Settings"),
                "after choosing vi, settings editor labels must redraw in Vietnamese, got {lines:?}"
            );
        } else if tag == "en" {
            assert!(
                lines.iter().any(|line| line == "Settings"),
                "after choosing en, settings editor labels must redraw in English, got {lines:?}"
            );
        }
        {
            let expected_number = yard_i18n::format_number_for(tag, 1_234_567);
            if tag == "en" {
                assert_eq!(expected_number.as_str(), "1,234,567");
            } else if tag == "vi" {
                assert_eq!(expected_number.as_str(), "1.234.567");
            }
            assert!(
                lines.iter().any(|line| line == expected_number.as_str()),
                "after choosing {tag:?}, formatted number {expected_number:?} must redraw, got {lines:?}"
            );
            if tag == "vi" {
                assert!(
                    !lines.iter().any(|line| line == "1,234,567"),
                    "after choosing vi, stale English formatted number must not remain, got {lines:?}"
                );
            }
        }
    }

    // From row 5 (`zu`), choose Follow system (row 0) strictly from the keyboard using Up + Enter.
    // With system locale set to `vi`, following system must remove `language.locale` from
    // `settings.json` and redraw both labels and formatted values in Vietnamese.
    cx.update(|cx| yard_i18n::set_system_locale_for_tests(cx, Some("vi")));
    focus_language_dropdown(&mut visual, window, &mut cx);
    press_key(&mut visual, "enter");
    draw_frames(window, &mut cx, 3);
    visual.simulate_keystrokes("up up up up up enter");
    draw_frames(window, &mut cx, 3);

    let raw = fs::read_to_string(&settings_path).unwrap();
    assert!(
        raw.starts_with("{\n  \"theme\": {\n    \"mode\": \"dark\"\n  }"),
        "bytes before the removed language section changed: {raw}"
    );
    assert_eq!(
        serde_json::from_str::<Value>(&raw).unwrap(),
        base_settings,
        "choosing Follow system must remove language.locale from settings.json"
    );
    assert!(
        !raw.contains("\"locale\"") && !raw.contains("\"language\""),
        "settings.json bytes must not keep language.locale after Follow system: {raw}"
    );
    assert!(
        visual.debug_bounds("reset:language.locale").is_none(),
        "Follow system returns language.locale to default"
    );
    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), "vi"));

    let lines = capture_both_pages(&recorder, window, &mut cx, &mut visual);
    assert!(
        lines.iter().any(|line| line == "Xin chào từ probe")
            && lines.iter().any(|line| line == "Cài đặt"),
        "Follow system with system locale vi must redraw in Vietnamese, got {lines:?}"
    );
    assert!(
        lines.iter().any(|line| line == "1.234.567"),
        "Follow system with system locale vi must redraw formatted number as 1.234.567, got {lines:?}"
    );
}

fn baseline_english_language_section_lines() -> BTreeSet<String> {
    let (recorder, mut cx, app) =
        build_app_with_recorder(json!({"language": {"locale": "en"}}), init_probe_minimal);
    let (window, _) = open_language_section(&app, &mut cx);
    capture_lines(&recorder, window, &mut cx)
        .into_iter()
        .collect()
}

#[test]
fn configured_unknown_and_private_use_tags_show_selected_with_fallback_note_and_never_rewrite() {
    let english_baseline = baseline_english_language_section_lines();

    // Both `fr-CA` (no French catalog) and a private-use tag fall back to English:
    // each shows as selected with a fallback note, and opening or re-confirming it
    // never rewrites `settings.json`.
    for configured_tag in ["fr-CA", "qaa-x-custom"] {
        let initial = json!({"language": {"locale": configured_tag}});
        let (recorder, mut cx, app) = build_app_with_recorder(initial.clone(), init_probe_minimal);
        let settings_path = app.paths().settings_file();
        let original_bytes = fs::read(&settings_path).unwrap();

        cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), "en"));

        let (window, mut visual) = open_language_section(&app, &mut cx);

        assert_eq!(
            fs::read(&settings_path).unwrap(),
            original_bytes,
            "opening settings editor for {configured_tag:?} must never rewrite settings.json"
        );

        let lines = capture_lines(&recorder, window, &mut cx);
        let tag_lines: Vec<&String> = lines
            .iter()
            .filter(|line| line.contains(configured_tag))
            .collect();
        assert!(
            !tag_lines.is_empty(),
            "configured tag {configured_tag:?} must show as selected on the language control, got {lines:?}"
        );

        // A fallback note must appear either inline on the selected label (e.g. "fr-CA (…)")
        // or as an additional note line absent when `en` is selected.
        let has_inline_note = tag_lines
            .iter()
            .any(|line| line.trim() != configured_tag && line.len() > configured_tag.len());
        let extra_note_lines: Vec<&String> = lines
            .iter()
            .filter(|line| {
                !english_baseline.contains(line.as_str()) && line.trim() != configured_tag
            })
            .collect();
        assert!(
            has_inline_note || !extra_note_lines.is_empty(),
            "configured tag {configured_tag:?} falling back to English must display a fallback note (tag_lines={tag_lines:?}, extra={extra_note_lines:?}, all={lines:?})"
        );

        // Open the dropdown: with only `en` and `vi` catalogs registered, the list has
        // 4 items (Follow system, English, Tiếng Việt, plus the configured tag).
        focus_language_dropdown(&mut visual, window, &mut cx);
        press_key(&mut visual, "enter");
        draw_frames(window, &mut cx, 3);
        assert!(
            visual.debug_bounds("menu-row-3").is_some()
                && visual.debug_bounds("menu-row-4").is_none(),
            "dropdown for {configured_tag:?} must include the configured tag as a 4th item"
        );

        // Confirming the initially highlighted (checked) option must keep the exact bytes.
        visual.simulate_keystrokes("enter");
        draw_frames(window, &mut cx, 3);
        assert_eq!(
            fs::read(&settings_path).unwrap(),
            original_bytes,
            "confirming the already-selected {configured_tag:?} must not rewrite settings.json"
        );

        // Opening and pressing Escape must also keep the exact bytes.
        focus_language_dropdown(&mut visual, window, &mut cx);
        press_key(&mut visual, "enter");
        draw_frames(window, &mut cx, 3);
        visual.simulate_keystrokes("escape");
        draw_frames(window, &mut cx, 2);
        assert_eq!(
            fs::read(&settings_path).unwrap(),
            original_bytes,
            "dismissing the dropdown for {configured_tag:?} must not rewrite settings.json"
        );

        // Choosing a real catalog language (`Tiếng Việt`) replaces the custom tag and removes it
        // from the dropdown afterwards.
        focus_language_dropdown(&mut visual, window, &mut cx);
        press_key(&mut visual, "enter");
        draw_frames(window, &mut cx, 3);
        let vi_index = find_menu_row_index(&mut visual, "MENU_ITEM-Tiếng Việt", 4);
        visual.simulate_keystrokes("home");
        for _ in 0..vi_index {
            visual.simulate_keystrokes("down");
        }
        visual.simulate_keystrokes("enter");
        draw_frames(window, &mut cx, 3);

        assert_eq!(read_json(&settings_path)["language"]["locale"], json!("vi"));
        focus_language_dropdown(&mut visual, window, &mut cx);
        press_key(&mut visual, "enter");
        draw_frames(window, &mut cx, 3);
        assert!(
            visual.debug_bounds("menu-row-2").is_some()
                && visual.debug_bounds("menu-row-3").is_none(),
            "after switching away from {configured_tag:?}, dropdown returns to 3 rows"
        );
    }

    // Contrast case: `vi-VN` has no `vi-VN` catalog, but its parent `vi` catalog matches,
    // so it does NOT fall back to English. It still shows as selected without rewriting `vi-VN`
    // and without a fallback-to-English note.
    let (recorder, mut cx, app) =
        build_app_with_recorder(json!({"language": {"locale": "vi-VN"}}), init_probe_minimal);
    let settings_path = app.paths().settings_file();
    let original_bytes = fs::read(&settings_path).unwrap();

    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), "vi"));
    let (window, mut visual) = open_language_section(&app, &mut cx);
    assert_eq!(
        fs::read(&settings_path).unwrap(),
        original_bytes,
        "opening settings editor for vi-VN must never rewrite settings.json"
    );

    let vi_lines = capture_lines(&recorder, window, &mut cx);
    assert!(
        vi_lines.iter().any(|line| line == "vi-VN"),
        "vi-VN (matching parent vi, no fallback to English) must display as bare 'vi-VN', got {vi_lines:?}"
    );
    focus_language_dropdown(&mut visual, window, &mut cx);
    press_key(&mut visual, "enter");
    draw_frames(window, &mut cx, 3);
    assert!(
        visual.debug_bounds("MENU_ITEM-vi-VN").is_some(),
        "vi-VN dropdown entry must not attach a fallback-to-English note"
    );
    assert!(
        visual.debug_bounds("menu-row-3").is_some() && visual.debug_bounds("menu-row-4").is_none()
    );
    visual.simulate_keystrokes("enter");
    draw_frames(window, &mut cx, 3);
    assert_eq!(
        fs::read(&settings_path).unwrap(),
        original_bytes,
        "re-confirming vi-VN must keep settings.json byte-for-byte unchanged"
    );
}

#[test]
fn catalog_registered_after_editor_opens_appears_in_language_list() {
    let (recorder, mut cx, app) = build_app_with_recorder(json!({}), init_probe_minimal);
    let settings_path = app.paths().settings_file();
    cx.update(|cx| yard_i18n::set_system_locale_for_tests(cx, Some("en")));

    let (window, mut visual) = open_language_section(&app, &mut cx);

    // Initially only Follow system, English, and Tiếng Việt exist.
    click(&mut visual, "field:language.locale");
    draw_frames(window, &mut cx, 3);
    assert_dropdown_rows(
        &mut visual,
        &[
            "MENU_ITEM-Follow system",
            "MENU_ITEM-English",
            "MENU_ITEM-Tiếng Việt",
        ],
    );
    assert!(visual.debug_bounds("MENU_ITEM-Deutsch").is_none());
    assert!(visual.debug_bounds("MENU_ITEM-pl").is_none());

    visual.simulate_keystrokes("escape");
    draw_frames(window, &mut cx, 2);

    // Register two new catalogs while the settings editor remains open:
    // `de` with an endonym ("Deutsch", sorting before "English") and `pl` without one.
    cx.update(|cx| {
        yard_i18n::register(
            cx,
            "probe",
            "de",
            &catalog_json(Some("Deutsch"), "Hallo spät"),
        )
        .unwrap();
        yard_i18n::register(cx, "probe", "pl", &catalog_json(None, "Cześć")).unwrap();
    });
    draw_frames(window, &mut cx, 2);
    assert!(
        visual
            .update(|window, cx| yard_shell::open_pages(window, cx))
            .contains(&"settings_editor.settings".to_owned()),
        "settings editor stays open across late catalog registration"
    );

    // Reopen the dropdown without reopening the editor: both new languages appear in sorted order.
    click(&mut visual, "field:language.locale");
    draw_frames(window, &mut cx, 3);
    assert_dropdown_rows(
        &mut visual,
        &[
            "MENU_ITEM-Follow system",
            "MENU_ITEM-Deutsch",
            "MENU_ITEM-English",
            "MENU_ITEM-pl",
            "MENU_ITEM-Tiếng Việt",
        ],
    );

    // Choose the late-registered `de` catalog from the keyboard and confirm live redraw.
    visual.simulate_keystrokes("home down enter");
    draw_frames(window, &mut cx, 3);
    assert_eq!(read_json(&settings_path)["language"]["locale"], json!("de"));
    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), "de"));

    let lines = capture_both_pages(&recorder, window, &mut cx, &mut visual);
    assert!(
        lines.iter().any(|line| line == "Hallo spät"),
        "choosing late-registered German catalog must redraw UI, got {lines:?}"
    );
    assert!(
        lines.iter().any(|line| line == "Deutsch"),
        "trigger must show 'Deutsch' after choosing late-registered catalog, got {lines:?}"
    );
}

const EN_FOLLOW_SYSTEM: &str = "Follow system";
const VI_FOLLOW_SYSTEM: &str = "Theo ngôn ngữ hệ thống";
const EN_EMPTY_TAG: &str = "Empty language tag";
const VI_EMPTY_TAG: &str = "Mã ngôn ngữ trống";
const EN_FALLBACK_NOTE: &str = "Using English for this language setting.";
const VI_FALLBACK_NOTE: &str = "Đang dùng tiếng Anh cho cài đặt ngôn ngữ này.";
const EN_FIELD_TITLE: &str = "Locale";
const VI_FIELD_TITLE: &str = "Mã ngôn ngữ";

fn assert_menu_a11y_rows(
    visual: &mut VisualTestContext,
    expected_labels: &[&str],
    checked_index: usize,
) {
    visual.update(|window, cx| {
        let (_, root, rows) =
            Menu::a11y_nodes(window, cx).expect("open language dropdown exposes AccessKit menu");
        assert_eq!(root.role(), A11yRole::Menu);
        assert_eq!(
            rows.len(),
            expected_labels.len(),
            "menu AccessKit row count mismatch: got {:?}",
            rows.iter()
                .map(|(_, node)| node.label())
                .collect::<Vec<_>>()
        );
        for (index, ((_, node), expected_label)) in
            rows.iter().zip(expected_labels.iter()).enumerate()
        {
            assert_eq!(
                node.role(),
                A11yRole::MenuItemCheckBox,
                "row {index} ({expected_label:?}) must have MenuItemCheckBox role"
            );
            assert_eq!(
                node.label(),
                Some(*expected_label),
                "row {index} accessible name must be {expected_label:?}"
            );
            let expected_toggled = if index == checked_index {
                Toggled::True
            } else {
                Toggled::False
            };
            assert_eq!(
                node.toggled(),
                Some(expected_toggled),
                "row {index} ({expected_label:?}) checked state mismatch"
            );
        }
        assert_eq!(
            root.active_descendant(),
            Some(rows[checked_index].0),
            "open dropdown must set active_descendant to the checked row {checked_index}"
        );
    });
}

fn assert_combobox_a11y_if_active(
    visual: &mut VisualTestContext,
    expected_name: &str,
    expected_value: &str,
) {
    let tree = visual.update(|window, _| a11y::last_tree(window));
    let combo_boxes: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, node)| {
            node.role() == A11yRole::ComboBox && node.label() == Some(expected_name)
        })
        .collect();
    assert_eq!(
        combo_boxes.len(),
        1,
        "one ComboBox named {expected_name:?}: {tree:?}"
    );
    assert_eq!(combo_boxes[0].1.value(), Some(expected_value));
}

fn page_horizontal_bounds(viewport_width: f32) -> (Pixels, Pixels) {
    (px(0.), px(viewport_width))
}

#[test]
fn endonym_precedence_prefers_app_over_aardvark_in_both_orders_and_over_builtin() {
    // Verify both registration orders: extension `aardvark` (alphabetically ahead of `app`)
    // registered before `app`, and `app` registered before `aardvark`.
    for aardvark_first in [true, false] {
        let (_, mut cx, app) = build_app_with_recorder(json!({}), init_probe_minimal);
        cx.update(|cx| {
            yard_i18n::set_system_locale_for_tests(cx, Some("en"));
            let register_aardvark = |cx: &mut App| {
                yard_i18n::register(
                    cx,
                    "aardvark",
                    "en",
                    &catalog_json(Some("English (aardvark)"), "Hello from aardvark"),
                )
                .unwrap();
                yard_i18n::register(
                    cx,
                    "aardvark",
                    "fr",
                    &catalog_json(Some("Français (aardvark)"), "Bonjour aardvark"),
                )
                .unwrap();
            };
            let register_app = |cx: &mut App| {
                yard_i18n::register(
                    cx,
                    "app",
                    "en",
                    &catalog_json(Some("English (Acme)"), "Hello from app"),
                )
                .unwrap();
                yard_i18n::register(
                    cx,
                    "app",
                    "fr",
                    &catalog_json(Some("Français (Acme)"), "Bonjour app"),
                )
                .unwrap();
            };
            if aardvark_first {
                register_aardvark(cx);
                register_app(cx);
            } else {
                register_app(cx);
                register_aardvark(cx);
            }
            // Extension-only languages: `aardvark` beats `zebra` in namespace order
            // regardless of registration order.
            yard_i18n::register(
                cx,
                "zebra",
                "de",
                &catalog_json(Some("Deutsch (zebra)"), "Hallo zebra"),
            )
            .unwrap();
            yard_i18n::register(
                cx,
                "aardvark",
                "de",
                &catalog_json(Some("Deutsch (aardvark)"), "Hallo aardvark"),
            )
            .unwrap();
        });

        cx.read(|cx| {
            let languages: Vec<(String, String)> = yard_i18n::catalog_languages(cx)
                .into_iter()
                .map(|lang| (lang.tag.to_string(), lang.endonym.to_string()))
                .collect();
            assert_eq!(
                languages,
                vec![
                    ("de".into(), "Deutsch (aardvark)".into()),
                    ("en".into(), "English (Acme)".into()),
                    ("fr".into(), "Français (Acme)".into()),
                    ("vi".into(), "Tiếng Việt".into()),
                ],
                "aardvark_first={aardvark_first}: app must override aardvark and YARD built-in"
            );
        });

        let (window, mut visual) = open_language_section(&app, &mut cx);
        click(&mut visual, "field:language.locale");
        draw_frames(window, &mut cx, 3);
        assert_dropdown_rows(
            &mut visual,
            &[
                "MENU_ITEM-Follow system",
                "MENU_ITEM-Deutsch (aardvark)",
                "MENU_ITEM-English (Acme)",
                "MENU_ITEM-Français (Acme)",
                "MENU_ITEM-Tiếng Việt",
            ],
        );
        assert_menu_a11y_rows(
            &mut visual,
            &[
                EN_FOLLOW_SYSTEM,
                "Deutsch (aardvark)",
                "English (Acme)",
                "Français (Acme)",
                "Tiếng Việt",
            ],
            0,
        );
    }

    // Without an `app` endonym for `en` (even when `app` registers messages for `en`),
    // YARD's built-in "English" still beats extension `aardvark`.
    let (_, mut cx, app) = build_app_with_recorder(json!({}), init_probe_minimal);
    cx.update(|cx| {
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
        yard_i18n::register(cx, "app", "en", &catalog_json(None, "Hello from app")).unwrap();
        yard_i18n::register(
            cx,
            "aardvark",
            "en",
            &catalog_json(Some("English (aardvark)"), "Hello from aardvark"),
        )
        .unwrap();
    });
    let (window, mut visual) = open_language_section(&app, &mut cx);
    click(&mut visual, "field:language.locale");
    draw_frames(window, &mut cx, 3);
    assert_menu_a11y_rows(&mut visual, &[EN_FOLLOW_SYSTEM, "English", "Tiếng Việt"], 0);
}

#[test]
fn follow_system_resets_explicit_null_and_reloaded_unsupported_tag_while_popup_is_open() {
    // 1. Explicit `{"language":{"locale":null}}` on disk: choosing Follow system removes
    //    both the `locale` field and the empty `language` section (byte-exact `{}\n`).
    let (_, mut cx, app) =
        build_app_with_recorder(json!({"language": {"locale": null}}), init_probe_minimal);
    let settings_path = app.paths().settings_file();
    cx.update(|cx| yard_i18n::set_system_locale_for_tests(cx, Some("en")));

    let initial_raw = fs::read_to_string(&settings_path).unwrap();
    assert!(
        initial_raw.contains("\"language\"") && initial_raw.contains("\"locale\": null"),
        "precondition: settings.json starts with explicit null, got {initial_raw}"
    );

    let (window, mut visual) = open_language_section(&app, &mut cx);
    click(&mut visual, "field:language.locale");
    draw_frames(window, &mut cx, 3);
    assert_menu_a11y_rows(&mut visual, &[EN_FOLLOW_SYSTEM, "English", "Tiếng Việt"], 0);

    // Follow system is already checked (row 0); choosing it must still run the reset path.
    visual.simulate_keystrokes("enter");
    draw_frames(window, &mut cx, 3);

    let raw = fs::read_to_string(&settings_path).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&raw).unwrap(),
        json!({}),
        "choosing Follow system with explicit null must remove locale and empty language section"
    );
    assert!(
        !raw.contains("\"locale\"") && !raw.contains("\"language\""),
        "Follow system must remove language.locale and empty language section: {raw}"
    );

    // 2. Unset locale -> open popup -> external file reload writes an unsupported tag whose
    //    resolved language stays English -> choosing Follow system while the popup is still open
    //    resets `settings.json` back to `{}\n`.
    let (_, mut cx, app) = build_app_with_recorder(json!({}), init_probe_minimal);
    let settings_path = app.paths().settings_file();
    cx.update(|cx| yard_i18n::set_system_locale_for_tests(cx, Some("en")));

    let (window, mut visual) = open_language_section(&app, &mut cx);
    click(&mut visual, "field:language.locale");
    draw_frames(window, &mut cx, 3);
    assert!(
        visual.update(|window, cx| Menu::a11y_nodes(window, cx).is_some()),
        "popup must be open before external settings reload"
    );

    app.write_settings(&mut cx, json!({"language": {"locale": "fr-CA"}}));
    draw_frames(window, &mut cx, 2);
    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), "en"));
    assert_eq!(
        read_json(&settings_path)["language"]["locale"],
        json!("fr-CA"),
        "external reload wrote unsupported tag while popup was open"
    );
    assert!(
        visual.update(|window, cx| Menu::a11y_nodes(window, cx).is_some()),
        "same-language reload keeps the open dropdown popup alive"
    );

    // Choose Follow system (row 0, still highlighted) from the already-open popup.
    visual.simulate_keystrokes("enter");
    draw_frames(window, &mut cx, 3);
    let raw = fs::read_to_string(&settings_path).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&raw).unwrap(),
        json!({}),
        "choosing Follow system after a same-language reload to an unsupported tag must reset"
    );
    assert!(
        !raw.contains("\"locale\"") && !raw.contains("\"language\""),
        "Follow system must remove language.locale and empty language section: {raw}"
    );
    assert!(
        visual.debug_bounds("reset:language.locale").is_none(),
        "resetting the reloaded unsupported tag clears the modified state"
    );
}

#[test]
fn blank_configured_tags_show_empty_language_tag_accessible_names_and_preserve_bytes() {
    for blank_tag in ["", "   "] {
        let (recorder, mut cx, app) = build_app_with_recorder(
            json!({"language": {"locale": blank_tag}}),
            init_probe_minimal,
        );
        let settings_path = app.paths().settings_file();
        let original_bytes = fs::read(&settings_path).unwrap();
        cx.update(|cx| yard_i18n::set_system_locale_for_tests(cx, Some("en")));

        let (window, mut visual) = open_language_section(&app, &mut cx);
        assert_eq!(
            fs::read(&settings_path).unwrap(),
            original_bytes,
            "opening settings editor for {blank_tag:?} must not rewrite settings.json"
        );

        let lines = capture_lines(&recorder, window, &mut cx);
        assert!(
            lines.iter().any(|line| line == EN_EMPTY_TAG),
            "blank tag {blank_tag:?} must show {EN_EMPTY_TAG:?} on the trigger, got {lines:?}"
        );
        assert!(
            lines.iter().any(|line| line == EN_FALLBACK_NOTE),
            "blank tag {blank_tag:?} must show fallback note {EN_FALLBACK_NOTE:?}, got {lines:?}"
        );
        assert_combobox_a11y_if_active(&mut visual, EN_FIELD_TITLE, EN_EMPTY_TAG);

        // Open the dropdown: checked row has a non-empty accessible name ("Empty language tag").
        focus_language_dropdown(&mut visual, window, &mut cx);
        press_key(&mut visual, "enter");
        draw_frames(window, &mut cx, 3);
        assert_dropdown_rows(
            &mut visual,
            &[
                "MENU_ITEM-Follow system",
                "MENU_ITEM-English",
                "MENU_ITEM-Tiếng Việt",
                "MENU_ITEM-Empty language tag",
            ],
        );
        assert_menu_a11y_rows(
            &mut visual,
            &[EN_FOLLOW_SYSTEM, "English", "Tiếng Việt", EN_EMPTY_TAG],
            3,
        );

        // Confirming the checked blank-tag row keeps the original bytes verbatim.
        visual.simulate_keystrokes("enter");
        draw_frames(window, &mut cx, 3);
        assert_eq!(
            fs::read(&settings_path).unwrap(),
            original_bytes,
            "confirming {blank_tag:?} must preserve original bytes"
        );

        // Reopening the settings editor and confirming again still keeps the original bytes.
        visual.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-w"
        } else {
            "ctrl-w"
        });
        draw_frames(window, &mut cx, 2);
        assert!(
            !visual
                .update(|window, cx| yard_shell::open_pages(window, cx))
                .contains(&"settings_editor.settings".to_owned()),
            "The close-page key closes the Settings tab"
        );
        visual.dispatch_action(settings_editor::Open);
        draw_frames(window, &mut cx, 2);
        click(&mut visual, "settings-nav:general");
        draw_frames(window, &mut cx, 1);
        focus_language_dropdown(&mut visual, window, &mut cx);
        press_key(&mut visual, "enter");
        draw_frames(window, &mut cx, 3);
        assert_menu_a11y_rows(
            &mut visual,
            &[EN_FOLLOW_SYSTEM, "English", "Tiếng Việt", EN_EMPTY_TAG],
            3,
        );
        visual.simulate_keystrokes("enter");
        draw_frames(window, &mut cx, 3);
        assert_eq!(
            fs::read(&settings_path).unwrap(),
            original_bytes,
            "reopening and confirming {blank_tag:?} must keep original bytes"
        );
    }

    // Verify the Vietnamese translation for Empty language tag is registered and exact.
    let (_, cx, _app) =
        build_app_with_recorder(json!({"language": {"locale": "vi"}}), init_probe_minimal);
    cx.read(|cx| {
        assert_eq!(yard_i18n::locale(cx).as_str(), "vi");
        assert_eq!(
            yard_i18n::t(cx, "settings_editor.language.empty_tag").as_str(),
            VI_EMPTY_TAG
        );
        assert_eq!(
            yard_i18n::t(cx, "settings_editor.language.english_fallback").as_str(),
            VI_FALLBACK_NOTE
        );
    });
}

#[test]
fn duplicate_endonyms_and_follow_system_collision_are_qualified_with_tags() {
    let (_, mut cx, app) = build_app_with_recorder(json!({}), init_probe_minimal);
    let settings_path = app.paths().settings_file();
    cx.update(|cx| {
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
        yard_i18n::register(
            cx,
            "app",
            "en-GB",
            &catalog_json(Some("English"), "Hello UK"),
        )
        .unwrap();
        yard_i18n::register(
            cx,
            "app",
            "en-US",
            &catalog_json(Some("English"), "Hello US"),
        )
        .unwrap();
        yard_i18n::register(
            cx,
            "app",
            "eo",
            &catalog_json(Some(EN_FOLLOW_SYSTEM), "Saluton"),
        )
        .unwrap();
        yard_i18n::register(
            cx,
            "app",
            "ia",
            &catalog_json(Some(VI_FOLLOW_SYSTEM), "Salute"),
        )
        .unwrap();
    });

    let (window, mut visual) = open_language_section(&app, &mut cx);
    click(&mut visual, "field:language.locale");
    draw_frames(window, &mut cx, 3);

    // Every colliding endonym (`en`, `en-GB`, `en-US`) and the catalog whose endonym matches
    // the localized Follow system label (`eo`) are qualified with their tag; unique names are not.
    assert_dropdown_rows(
        &mut visual,
        &[
            "MENU_ITEM-Follow system",
            "MENU_ITEM-English (en)",
            "MENU_ITEM-English (en-GB)",
            "MENU_ITEM-English (en-US)",
            "MENU_ITEM-Follow system (eo)",
            "MENU_ITEM-Theo ngôn ngữ hệ thống",
            "MENU_ITEM-Tiếng Việt",
        ],
    );
    assert_menu_a11y_rows(
        &mut visual,
        &[
            EN_FOLLOW_SYSTEM,
            "English (en)",
            "English (en-GB)",
            "English (en-US)",
            "Follow system (eo)",
            VI_FOLLOW_SYSTEM,
            "Tiếng Việt",
        ],
        0,
    );

    // Selecting `English (en-GB)` writes `"en-GB"`, and reopening marks only `en-GB` checked.
    click(&mut visual, "MENU_ITEM-English (en-GB)");
    draw_frames(window, &mut cx, 3);
    assert_eq!(
        read_json(&settings_path)["language"]["locale"],
        json!("en-GB")
    );
    assert_combobox_a11y_if_active(&mut visual, EN_FIELD_TITLE, "English (en-GB)");

    click(&mut visual, "field:language.locale");
    draw_frames(window, &mut cx, 3);
    assert_menu_a11y_rows(
        &mut visual,
        &[
            EN_FOLLOW_SYSTEM,
            "English (en)",
            "English (en-GB)",
            "English (en-US)",
            "Follow system (eo)",
            VI_FOLLOW_SYSTEM,
            "Tiếng Việt",
        ],
        2,
    );

    // Selecting `English (en-US)` writes `"en-US"`.
    click(&mut visual, "MENU_ITEM-English (en-US)");
    draw_frames(window, &mut cx, 3);
    assert_eq!(
        read_json(&settings_path)["language"]["locale"],
        json!("en-US")
    );

    // Selecting the catalog named like Follow system writes its tag `"eo"` instead of resetting.
    click(&mut visual, "field:language.locale");
    draw_frames(window, &mut cx, 3);
    click(&mut visual, "MENU_ITEM-Follow system (eo)");
    draw_frames(window, &mut cx, 3);
    assert_eq!(read_json(&settings_path)["language"]["locale"], json!("eo"));

    // Switching to Vietnamese qualifies the catalog matching the Vietnamese Follow system label.
    click(&mut visual, "field:language.locale");
    draw_frames(window, &mut cx, 3);
    click(&mut visual, "MENU_ITEM-Tiếng Việt");
    draw_frames(window, &mut cx, 3);
    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), "vi"));

    click(&mut visual, "field:language.locale");
    draw_frames(window, &mut cx, 3);
    assert_menu_a11y_rows(
        &mut visual,
        &[
            VI_FOLLOW_SYSTEM,
            "English (en)",
            "English (en-GB)",
            "English (en-US)",
            EN_FOLLOW_SYSTEM,
            "Theo ngôn ngữ hệ thống (ia)",
            "Tiếng Việt",
        ],
        6,
    );
}

#[test]
fn language_sorting_is_case_and_accent_insensitive_with_tag_tie_breaker() {
    let (_, mut cx, app) = build_app_with_recorder(json!({}), init_probe_minimal);
    cx.update(|cx| {
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
        // Register deliberately out of order to pin case-insensitive, accent-insensitive sorting
        // plus BCP-47 tag tie-breaking.
        yard_i18n::register(cx, "app", "zu", &catalog_json(Some("Zulu"), "Sawubona")).unwrap();
        yard_i18n::register(cx, "app", "ee", &catalog_json(Some("Éwé"), "Woezɔ")).unwrap();
        yard_i18n::register(cx, "app", "cy", &catalog_json(Some("cymraeg"), "Helo")).unwrap();
        yard_i18n::register(cx, "app", "ab", &catalog_json(None, "Бзиа збаша")).unwrap();
        yard_i18n::register(
            cx,
            "app",
            "en-US",
            &catalog_json(Some("English"), "Hello US"),
        )
        .unwrap();
        yard_i18n::register(
            cx,
            "app",
            "en-GB",
            &catalog_json(Some("English"), "Hello UK"),
        )
        .unwrap();
        yard_i18n::register(
            cx,
            "app",
            "fr-FR",
            &catalog_json(Some("Français"), "Bonjour FR"),
        )
        .unwrap();
        yard_i18n::register(
            cx,
            "app",
            "fr-CA",
            &catalog_json(Some("français"), "Bonjour CA"),
        )
        .unwrap();
    });

    cx.read(|cx| {
        let sorted: Vec<(String, String)> = yard_i18n::catalog_languages(cx)
            .into_iter()
            .map(|lang| (lang.tag.to_string(), lang.endonym.to_string()))
            .collect();
        assert_eq!(
            sorted,
            vec![
                ("ab".into(), "ab".into()),
                ("cy".into(), "cymraeg".into()),
                ("en".into(), "English".into()),
                ("en-GB".into(), "English".into()),
                ("en-US".into(), "English".into()),
                ("ee".into(), "Éwé".into()),
                ("fr-CA".into(), "français".into()),
                ("fr-FR".into(), "Français".into()),
                ("vi".into(), "Tiếng Việt".into()),
                ("zu".into(), "Zulu".into()),
            ],
            "catalog_languages must sort case- and accent-insensitively with tag tie-breakers"
        );
    });

    let (window, mut visual) = open_language_section(&app, &mut cx);
    click(&mut visual, "field:language.locale");
    draw_frames(window, &mut cx, 3);
    assert_dropdown_rows(
        &mut visual,
        &[
            "MENU_ITEM-Follow system",
            "MENU_ITEM-ab",
            "MENU_ITEM-cymraeg",
            "MENU_ITEM-English (en)",
            "MENU_ITEM-English (en-GB)",
            "MENU_ITEM-English (en-US)",
            "MENU_ITEM-Éwé",
            "MENU_ITEM-français",
            "MENU_ITEM-Français",
            "MENU_ITEM-Tiếng Việt",
            "MENU_ITEM-Zulu",
        ],
    );
    assert_menu_a11y_rows(
        &mut visual,
        &[
            EN_FOLLOW_SYSTEM,
            "ab",
            "cymraeg",
            "English (en)",
            "English (en-GB)",
            "English (en-US)",
            "Éwé",
            "français",
            "Français",
            "Tiếng Việt",
            "Zulu",
        ],
        0,
    );
}

#[test]
fn language_row_layout_is_horizontal_at_normal_width_stacks_narrow_and_fits_large_font() {
    // 1. Normal width (1000 px): label block (containing `reset:language.locale`) sits on the
    //    leading side and the dropdown sits on the trailing side of one horizontal row.
    let (_, mut cx, app) =
        build_app_with_recorder(json!({"language": {"locale": "vi"}}), init_probe_minimal);
    let (window, mut visual) = open_language_section(&app, &mut cx);

    let section_wide = visual
        .debug_bounds("settings-nav:general")
        .expect("settings-nav:general bounds");
    let reset_wide = visual
        .debug_bounds("reset:language.locale")
        .expect("reset:language.locale bounds inside label block");
    let dropdown_wide = visual
        .debug_bounds("field:language.locale")
        .expect("field:language.locale bounds");
    let (_, page_right_wide) = page_horizontal_bounds(1000.);

    assert!(
        reset_wide.right() <= dropdown_wide.left(),
        "at normal width, label block must sit on the leading side of the dropdown (reset={reset_wide:?}, dropdown={dropdown_wide:?})"
    );
    assert!(
        dropdown_wide.top() < reset_wide.bottom() && reset_wide.top() < dropdown_wide.bottom(),
        "at normal width, label block and dropdown must share one horizontal row (reset={reset_wide:?}, dropdown={dropdown_wide:?})"
    );
    assert!(
        dropdown_wide.left() >= section_wide.right() && dropdown_wide.right() <= page_right_wide,
        "at normal width, dropdown must fit inside the fields column (section={section_wide:?}, dropdown={dropdown_wide:?}, page_right={page_right_wide:?})"
    );

    // 2. Narrow width (560 px): label block and dropdown stack vertically.
    cx.simulate_window_resize(window.into(), size(px(560.), px(800.)));
    draw_frames(window, &mut cx, 2);

    let section_narrow = visual
        .debug_bounds("settings-nav:general")
        .expect("settings-nav:general bounds at narrow width");
    let reset_narrow = visual
        .debug_bounds("reset:language.locale")
        .expect("reset:language.locale bounds at narrow width");
    let dropdown_narrow = visual
        .debug_bounds("field:language.locale")
        .expect("field:language.locale bounds at narrow width");
    let (_, page_right_narrow) = page_horizontal_bounds(560.);

    assert!(
        dropdown_narrow.top() >= reset_narrow.bottom(),
        "at narrow width, dropdown must stack below the label block (reset={reset_narrow:?}, dropdown={dropdown_narrow:?})"
    );
    assert!(
        dropdown_narrow.left() < reset_narrow.left(),
        "when stacked, dropdown starts on the leading edge of the fields column (reset={reset_narrow:?}, dropdown={dropdown_narrow:?})"
    );
    assert!(
        dropdown_narrow.left() >= section_narrow.left()
            && dropdown_narrow.left() >= section_narrow.right()
            && dropdown_narrow.right() <= page_right_narrow,
        "at narrow width, stacked dropdown must fit inside the page (section={section_narrow:?}, dropdown={dropdown_narrow:?}, page_right={page_right_narrow:?})"
    );

    // 3. Long configured tag (with English fallback note) and large UI font fit without
    //    overlapping the label block or overflowing the page at both normal and narrow widths.
    let long_tag = "qaa-x-very-long-constructed-language-tag-for-layout-fit-verification";
    let (recorder, mut cx, app) = build_app_with_recorder(
        json!({
            "language": {"locale": long_tag},
            "theme": {"ui_font_size": 24}
        }),
        init_probe_minimal,
    );
    let (window, mut visual) = open_language_section(&app, &mut cx);

    for viewport_width in [1000.0_f32, 560.0_f32] {
        cx.simulate_window_resize(window.into(), size(px(viewport_width), px(800.)));
        draw_frames(window, &mut cx, 2);

        let section = visual
            .debug_bounds("settings-nav:general")
            .expect("settings-nav:general bounds");
        let reset = visual
            .debug_bounds("reset:language.locale")
            .expect("reset:language.locale bounds");
        let dropdown = visual
            .debug_bounds("field:language.locale")
            .expect("field:language.locale bounds");
        let (_, page_right) = page_horizontal_bounds(viewport_width);

        assert!(
            dropdown.size.width > px(0.) && dropdown.size.height > px(0.),
            "large font ({viewport_width}px): dropdown must have non-zero size: {dropdown:?}"
        );
        assert!(
            (dropdown.left() >= section.right() || dropdown.top() >= section.bottom())
                && dropdown.right() <= page_right,
            "large font ({viewport_width}px): long language dropdown must fit within page (section={section:?}, dropdown={dropdown:?}, page_right={page_right:?})"
        );
        assert!(
            dropdown.bottom() <= px(800.),
            "large font ({viewport_width}px): dropdown must stay inside viewport height: {dropdown:?}"
        );
        assert!(
            dropdown.left() >= reset.right() || dropdown.top() >= reset.bottom(),
            "large font ({viewport_width}px): dropdown must not overlap label block (reset={reset:?}, dropdown={dropdown:?})"
        );

        let lines = capture_lines(&recorder, window, &mut cx);
        assert!(
            lines.iter().any(|line| line == EN_FALLBACK_NOTE),
            "large font ({viewport_width}px): fallback note {EN_FALLBACK_NOTE:?} must be rendered, got {lines:?}"
        );

        // The dropdown trigger stays reachable and opens its popup at large UI font and narrow width.
        click(&mut visual, "field:language.locale");
        draw_frames(window, &mut cx, 3);
        assert_menu_a11y_rows(
            &mut visual,
            &[EN_FOLLOW_SYSTEM, "English", "Tiếng Việt", long_tag],
            3,
        );
        visual.simulate_keystrokes("escape");
        draw_frames(window, &mut cx, 2);
    }

    // Also verify a long registered endonym with a 20 px UI font (side-by-side at 1000 px).
    let long_endonym = "Constructed Language With An Extraordinarily Long Endonym Name";
    let (_, mut cx, app) = build_app_with_recorder(
        json!({
            "language": {"locale": "art"},
            "theme": {"ui_font_size": 20}
        }),
        init_probe_minimal,
    );
    cx.update(|cx| {
        yard_i18n::register(
            cx,
            "app",
            "art",
            &catalog_json(Some(long_endonym), "Hello art"),
        )
        .unwrap();
    });
    let (window, mut visual) = open_language_section(&app, &mut cx);
    draw_frames(window, &mut cx, 2);
    let reset = visual
        .debug_bounds("reset:language.locale")
        .expect("reset bounds");
    let dropdown = visual
        .debug_bounds("field:language.locale")
        .expect("dropdown bounds");
    let (_, page_right) = page_horizontal_bounds(1000.);
    assert!(
        dropdown.right() <= page_right,
        "20px UI font with long endonym must fit within page (dropdown={dropdown:?}, page_right={page_right:?})"
    );
    assert!(
        dropdown.left() >= reset.right() || dropdown.top() >= reset.bottom(),
        "20px UI font with long endonym must not overlap label block (reset={reset:?}, dropdown={dropdown:?})"
    );
}

#[test]
fn language_settings_exact_localized_strings_and_accessible_menu_rows() {
    let (recorder, mut cx, app) = build_app_with_recorder(json!({}), init_probe_minimal);
    cx.update(|cx| yard_i18n::set_system_locale_for_tests(cx, Some("en")));

    let (window, mut visual) = open_language_section(&app, &mut cx);
    let en_lines = capture_lines(&recorder, window, &mut cx);
    assert!(
        en_lines.iter().any(|line| line == EN_FIELD_TITLE)
            && en_lines.iter().any(|line| line == EN_FOLLOW_SYSTEM),
        "English language section must show exact field title {EN_FIELD_TITLE:?} and trigger {EN_FOLLOW_SYSTEM:?}, got {en_lines:?}"
    );
    assert_combobox_a11y_if_active(&mut visual, EN_FIELD_TITLE, EN_FOLLOW_SYSTEM);

    click(&mut visual, "field:language.locale");
    draw_frames(window, &mut cx, 3);
    assert_menu_a11y_rows(&mut visual, &[EN_FOLLOW_SYSTEM, "English", "Tiếng Việt"], 0);

    // Choose Tiếng Việt -> row 2 becomes the sole checked item and Vietnamese strings are exact.
    click(&mut visual, "MENU_ITEM-Tiếng Việt");
    draw_frames(window, &mut cx, 3);
    let vi_selected_lines = capture_lines(&recorder, window, &mut cx);
    assert!(
        vi_selected_lines.iter().any(|line| line == VI_FIELD_TITLE)
            && vi_selected_lines.iter().any(|line| line == "Tiếng Việt"),
        "Vietnamese language section must show exact field title {VI_FIELD_TITLE:?} and trigger 'Tiếng Việt', got {vi_selected_lines:?}"
    );
    assert_combobox_a11y_if_active(&mut visual, VI_FIELD_TITLE, "Tiếng Việt");

    click(&mut visual, "field:language.locale");
    draw_frames(window, &mut cx, 3);
    assert_menu_a11y_rows(&mut visual, &[VI_FOLLOW_SYSTEM, "English", "Tiếng Việt"], 2);

    // Follow system with system locale `vi` shows exact Vietnamese Follow system label.
    cx.update(|cx| yard_i18n::set_system_locale_for_tests(cx, Some("vi")));
    click(&mut visual, "MENU_ITEM-Theo ngôn ngữ hệ thống");
    draw_frames(window, &mut cx, 3);
    let vi_follow_lines = capture_lines(&recorder, window, &mut cx);
    assert!(
        vi_follow_lines.iter().any(|line| line == VI_FOLLOW_SYSTEM),
        "Follow system in vi must show exact {VI_FOLLOW_SYSTEM:?}, got {vi_follow_lines:?}"
    );
    assert_combobox_a11y_if_active(&mut visual, VI_FIELD_TITLE, VI_FOLLOW_SYSTEM);

    // Reload to an unsupported tag (`fr-CA`) -> exact English fallback string and checked row.
    app.write_settings(&mut cx, json!({"language": {"locale": "fr-CA"}}));
    draw_frames(window, &mut cx, 2);
    let fallback_lines = capture_lines(&recorder, window, &mut cx);
    assert!(
        fallback_lines.iter().any(|line| line == EN_FALLBACK_NOTE),
        "unsupported tag falling back to English must show exact {EN_FALLBACK_NOTE:?}, got {fallback_lines:?}"
    );
    assert_combobox_a11y_if_active(&mut visual, EN_FIELD_TITLE, "fr-CA");

    click(&mut visual, "field:language.locale");
    draw_frames(window, &mut cx, 3);
    assert_menu_a11y_rows(
        &mut visual,
        &[EN_FOLLOW_SYSTEM, "English", "Tiếng Việt", "fr-CA"],
        3,
    );
}

#[test]
fn catalog_registered_while_popup_is_open_appears_after_closing_and_reopening() {
    let (recorder, mut cx, app) = build_app_with_recorder(json!({}), init_probe_minimal);
    let settings_path = app.paths().settings_file();
    cx.update(|cx| yard_i18n::set_system_locale_for_tests(cx, Some("en")));

    let (window, mut visual) = open_language_section(&app, &mut cx);

    // Open the dropdown popup and keep it open during catalog registration.
    click(&mut visual, "field:language.locale");
    draw_frames(window, &mut cx, 3);
    assert_menu_a11y_rows(&mut visual, &[EN_FOLLOW_SYSTEM, "English", "Tiếng Việt"], 0);

    // Register a new catalog (`de`) while the popup is open and the resolved language stays `en`.
    cx.update(|cx| {
        yard_i18n::register(
            cx,
            "probe",
            "de",
            &catalog_json(Some("Deutsch"), "Hallo während offen"),
        )
        .unwrap();
    });
    draw_frames(window, &mut cx, 2);
    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), "en"));
    assert!(
        visual.update(|window, cx| Menu::a11y_nodes(window, cx).is_some()),
        "popup remains open when late catalog registration does not change resolved language"
    );

    // Close and reopen the popup (keeping the settings editor open): `Deutsch` now appears.
    visual.simulate_keystrokes("escape");
    draw_frames(window, &mut cx, 2);
    assert!(
        visual.update(|window, cx| Menu::a11y_nodes(window, cx).is_none()),
        "Escape closes the popup"
    );
    click(&mut visual, "field:language.locale");
    draw_frames(window, &mut cx, 3);
    assert_dropdown_rows(
        &mut visual,
        &[
            "MENU_ITEM-Follow system",
            "MENU_ITEM-Deutsch",
            "MENU_ITEM-English",
            "MENU_ITEM-Tiếng Việt",
        ],
    );
    assert_menu_a11y_rows(
        &mut visual,
        &[EN_FOLLOW_SYSTEM, "Deutsch", "English", "Tiếng Việt"],
        0,
    );

    // Select the newly registered catalog and confirm persistence + redraw.
    click(&mut visual, "MENU_ITEM-Deutsch");
    draw_frames(window, &mut cx, 3);
    assert_eq!(read_json(&settings_path)["language"]["locale"], json!("de"));
    let lines = capture_both_pages(&recorder, window, &mut cx, &mut visual);
    assert!(
        lines.iter().any(|line| line == "Hallo während offen"),
        "choosing catalog registered while popup was open must redraw UI, got {lines:?}"
    );
}
