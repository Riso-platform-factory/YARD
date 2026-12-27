//! Acceptance tests for `yard_ui`'s localized strings in English and Vietnamese.
//!
//! GPUI's `TestPlatform` at `ddb90e5` never activates AccessKit
//! (`window.is_a11y_active() == false`, `window.debug_a11y_tree_json() == None`),
//! so shown text (`Dropdown` empty label, `List` empty message, `Tab` close
//! tooltip) is verified directly via a recording `PlatformTextSystem`, while
//! accessibility-only labels (`Modal` close button, `ToastLayer` dismiss button,
//! `Tab` close button `aria_label`, `WindowButtons`, and `WindowsWindowButtons`)
//! are verified by rendering each component in isolation and asserting the
//! `yard_i18n` `translated` trace events plus resolved catalog text.

use gpui::{
    AppContext as _, Bounds, Context, DevicePixels, Entity, Font, FontId, FontMetrics, FontRun,
    GlyphId, IntoElement, LineLayout, Modifiers, NoopTextSystem, ParentElement, Pixels,
    PlatformTextSystem, Render, RenderGlyphParams, Result, Size, Styled, TestAppContext,
    TestDispatcher, TextRenderingMode, VisualTestContext, Window, WindowControls, div, point, px,
    size,
};
use serde_json::{Map, Value, json};
use std::{
    borrow::Cow,
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_settings::WriteOutcome;
use yard_ui::{
    Dropdown, List, Modal, ModalHeader, Tab, Toast, ToastKind, ToastLayer, WindowButtons,
    WindowsWindowButtons, default_button_layout, h_flex, v_flex,
};

const ALL_WINDOW_CONTROLS: WindowControls = WindowControls {
    fullscreen: true,
    maximize: true,
    minimize: true,
    window_menu: true,
};

const TOOLTIP_DELAY: Duration = Duration::from_millis(600);

static TRACE_LOCK: Mutex<()> = Mutex::new(());

fn lock() -> MutexGuard<'static, ()> {
    TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-ui-i18n-{}-{}-{nanos:x}",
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

#[derive(Clone, Default)]
struct LookupTrace(Arc<Mutex<Vec<String>>>);

impl LookupTrace {
    fn clear(&self) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    fn snapshot(&self) -> Vec<String> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

#[derive(Default)]
struct FieldMap(BTreeMap<String, String>);

impl tracing::field::Visit for FieldMap {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.insert(
            field.name().to_owned(),
            format!("{value:?}").trim_matches('"').to_owned(),
        );
    }
}

impl tracing::Subscriber for LookupTrace {
    fn register_callsite(
        &self,
        _: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::sometimes()
    }

    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        if !event.metadata().target().starts_with("yard_i18n") {
            return;
        }
        let mut fields = FieldMap::default();
        event.record(&mut fields);
        if fields.0.get("message").map(String::as_str) == Some("translated")
            && let Some(key) = fields.0.get("key")
        {
            self.0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(key.clone());
        }
    }

    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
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

    /// Returns every `(full_key, en_value, vi_value)` whose English text matches one of `en_texts`.
    fn entries_matching(&self, en_texts: &[&str]) -> Vec<(String, String, String)> {
        let mut matches = Vec::new();
        for (key, en_val) in &self.en {
            let Some(en_str) = en_val.as_str() else {
                continue;
            };
            if en_texts.contains(&en_str) {
                let vi_str = self
                    .vi
                    .get(key)
                    .and_then(Value::as_str)
                    .unwrap_or_else(|| panic!("vi.json missing string for key {key:?}"))
                    .to_owned();
                assert_ne!(
                    vi_str, en_str,
                    "yard_ui.{key} must have a distinct Vietnamese translation"
                );
                matches.push((format!("yard_ui.{key}"), en_str.to_owned(), vi_str));
            }
        }
        assert!(
            !matches.is_empty(),
            "yard_ui/locales/en.json must define a key with one of {en_texts:?}"
        );
        matches
    }

    /// Finds single-placeholder templates whose substitution with `sample` produces `expected_en`.
    fn template_matching(
        &self,
        sample: &str,
        expected_en: &str,
    ) -> Vec<(String, String, String, String)> {
        let mut matches = Vec::new();
        for (key, en_val) in &self.en {
            let Some(en_str) = en_val.as_str() else {
                continue;
            };
            let Some((_, rest)) = en_str.split_once('{') else {
                continue;
            };
            let Some((placeholder, _)) = rest.split_once('}') else {
                continue;
            };
            let token = format!("{{{placeholder}}}");
            if en_str.replace(&token, sample) == expected_en {
                let vi_template = self
                    .vi
                    .get(key)
                    .and_then(Value::as_str)
                    .unwrap_or_else(|| panic!("vi.json missing string for key {key:?}"));
                let expected_vi = vi_template.replace(&token, sample);
                assert_ne!(
                    expected_vi, expected_en,
                    "yard_ui.{key} must translate {expected_en:?} into Vietnamese"
                );
                matches.push((
                    format!("yard_ui.{key}"),
                    placeholder.to_owned(),
                    expected_en.to_owned(),
                    expected_vi,
                ));
            }
        }
        assert!(
            !matches.is_empty(),
            "yard_ui/locales/en.json must define a template producing {expected_en:?} for {sample:?}"
        );
        matches
    }
}

fn new_context() -> (TestAppContext, RecordingTextSystem, TempDir) {
    let recorder = RecordingTextSystem::default();
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(recorder.clone()),
    );
    let dir = TempDir::new();
    let settings_path = dir.path().join("settings.json");
    fs::write(&settings_path, "{}\n").unwrap();
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings_path);
        yard_i18n::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, None);
        yard_ui::init(cx);
    });
    (cx, recorder, dir)
}

fn set_locale(cx: &mut TestAppContext, tag: &str) {
    let task = cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!(tag)));
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let outcome = slot.borrow_mut().take().expect("task did not complete");
    assert_eq!(outcome, WriteOutcome::Written);
    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), tag));
}

fn draw_frame(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

fn step_frames(visual: &mut VisualTestContext, frames: usize) {
    for _ in 0..frames {
        visual.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
}

fn assert_lookup_matches(
    cx: &TestAppContext,
    lookups: &[String],
    expected_locale: &str,
    candidates: &[(String, String, String)],
    description: &str,
) {
    let matched = candidates
        .iter()
        .find(|(full_key, _, _)| lookups.contains(full_key));
    let (key, expected_en, expected_vi) = matched.unwrap_or_else(|| {
        panic!(
            "{description}: expected yard_i18n lookup in {expected_locale:?} for one of {:?}, got {lookups:#?}",
            candidates.iter().map(|(k, _, _)| k).collect::<Vec<_>>()
        )
    });
    let expected = if expected_locale == "vi" {
        expected_vi.as_str()
    } else {
        expected_en.as_str()
    };
    cx.read(|cx| {
        assert_eq!(
            yard_i18n::t(cx, key).as_str(),
            expected,
            "{description}: key {key:?} must resolve to {expected:?} in {expected_locale:?}"
        );
    });
}

struct ModalViewHost;
impl Render for ModalViewHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex().size_full().child(
            Modal::new("i18n-modal")
                .header(ModalHeader::new().headline("Sample").on_dismiss(|_, _| {})),
        )
    }
}

struct ToastViewHost {
    layer: Entity<ToastLayer>,
}
impl Render for ToastViewHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().relative().size_full().child(self.layer.clone())
    }
}

struct TabViewHost;
impl Render for TabViewHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .items_start()
            .child(h_flex().child(Tab::new("notes", "Notes").on_close(|_, _| {})))
    }
}

struct WindowButtonsHost {
    maximized: bool,
    windows_layout: bool,
}
impl Render for WindowButtonsHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        if self.windows_layout {
            v_flex()
                .size_full()
                .child(WindowsWindowButtons::new("win-buttons").maximized(self.maximized))
        } else {
            v_flex().size_full().child(
                WindowButtons::new("linux-buttons", default_button_layout().right)
                    .supported(ALL_WINDOW_CONTROLS)
                    .maximized(self.maximized),
            )
        }
    }
}

struct DropdownAndListHost;
impl Render for DropdownAndListHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .child(
                Dropdown::new("empty-dropdown", "Choice", vec!["Alpha".into()], None)
                    .on_select(|_, _, _| {}),
            )
            .child(List::new())
    }
}

#[test]
fn dropdown_empty_label_and_list_empty_message_follow_language() {
    let _guard = lock();
    let catalogs = CatalogPair::load();
    let select_entries = catalogs.entries_matching(&["Select…", "Select..."]);
    let empty_entries = catalogs.entries_matching(&["No items"]);

    let (mut cx, recorder, _dir) = new_context();
    let window = cx.open_window(size(px(640.), px(480.)), |_, _| DropdownAndListHost);
    let mut visual = VisualTestContext::from_window(window.into(), &cx);

    set_locale(&mut cx, "vi");
    recorder.clear(&cx);
    draw_frame(&mut visual);
    let vi_lines = recorder.snapshot();
    assert!(
        select_entries
            .iter()
            .any(|(_, _, vi)| vi_lines.contains(vi)),
        "dropdown empty label must render in Vietnamese, got {vi_lines:?}"
    );
    assert!(
        select_entries
            .iter()
            .all(|(_, en, _)| !vi_lines.contains(en)),
        "dropdown empty label must not stay in English in vi, got {vi_lines:?}"
    );
    assert!(
        empty_entries.iter().any(|(_, _, vi)| vi_lines.contains(vi)),
        "list empty message must render in Vietnamese, got {vi_lines:?}"
    );
    assert!(
        empty_entries
            .iter()
            .all(|(_, en, _)| !vi_lines.contains(en)),
        "list empty message must not stay in English in vi, got {vi_lines:?}"
    );

    set_locale(&mut cx, "en");
    recorder.clear(&cx);
    draw_frame(&mut visual);
    let en_lines = recorder.snapshot();
    assert!(
        select_entries
            .iter()
            .any(|(_, en, _)| en_lines.contains(en)),
        "dropdown empty label must render in English, got {en_lines:?}"
    );
    assert!(
        select_entries
            .iter()
            .all(|(_, _, vi)| !en_lines.contains(vi)),
        "dropdown empty label must not stay in Vietnamese in en, got {en_lines:?}"
    );
    assert!(
        empty_entries.iter().any(|(_, en, _)| en_lines.contains(en)),
        "list empty message must render in English, got {en_lines:?}"
    );
    assert!(
        empty_entries
            .iter()
            .all(|(_, _, vi)| !en_lines.contains(vi)),
        "list empty message must not stay in Vietnamese in en, got {en_lines:?}"
    );
}

#[test]
fn modal_close_and_toast_dismiss_buttons_follow_language() {
    let _guard = lock();
    let catalogs = CatalogPair::load();
    let close_entries = catalogs.entries_matching(&["Close"]);
    let dismiss_entries = catalogs.entries_matching(&["Dismiss"]);

    let trace = LookupTrace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();
        let (mut cx, _recorder, _dir) = new_context();

        // Modal close button.
        let modal_window = cx.open_window(size(px(640.), px(480.)), |_, _| ModalViewHost);
        let mut modal_visual = VisualTestContext::from_window(modal_window.into(), &cx);
        for locale in ["vi", "en"] {
            set_locale(&mut cx, locale);
            trace.clear();
            draw_frame(&mut modal_visual);
            assert_lookup_matches(
                &cx,
                &trace.snapshot(),
                locale,
                &close_entries,
                "modal close button",
            );
        }

        // Toast dismiss button.
        let toast_layer = cx.new(|_| ToastLayer::new());
        toast_layer.update(&mut cx, |layer, cx| {
            layer.show_toast(Toast::new(ToastKind::Info, "Sample"), cx);
        });
        let layer_for_view = toast_layer.clone();
        let toast_window = cx.open_window(size(px(640.), px(480.)), move |_, _| ToastViewHost {
            layer: layer_for_view,
        });
        let mut toast_visual = VisualTestContext::from_window(toast_window.into(), &cx);
        for locale in ["vi", "en"] {
            set_locale(&mut cx, locale);
            trace.clear();
            draw_frame(&mut toast_visual);
            assert_lookup_matches(
                &cx,
                &trace.snapshot(),
                locale,
                &dismiss_entries,
                "toast dismiss button",
            );
        }
    });
}

#[test]
fn tab_close_button_aria_label_and_tooltip_follow_language() {
    let _guard = lock();
    let catalogs = CatalogPair::load();
    let close_tab_entries = catalogs.entries_matching(&["Close Tab"]);
    let close_named_entries = catalogs.template_matching("Notes", "Close Notes");

    let trace = LookupTrace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();
        let (mut cx, recorder, _dir) = new_context();
        let window = cx.open_window(size(px(640.), px(480.)), |_, _| TabViewHost);
        let mut visual = VisualTestContext::from_window(window.into(), &cx);

        for locale in ["vi", "en"] {
            // Park pointer away first so any previous tooltip closes cleanly.
            visual.simulate_mouse_move(point(px(600.), px(440.)), None, Modifiers::default());
            draw_frame(&mut visual);

            set_locale(&mut cx, locale);
            trace.clear();
            draw_frame(&mut visual);

            let lookups = trace.snapshot();
            let matched = close_named_entries
                .iter()
                .find(|(full_key, _, _, _)| lookups.contains(full_key));
            let (full_key, placeholder, expected_en, expected_vi) = matched.unwrap_or_else(|| {
                panic!(
                    "tab close aria_label: expected lookup in {locale:?} for one of {:?}, got {lookups:#?}",
                    close_named_entries
                        .iter()
                        .map(|(k, _, _, _)| k)
                        .collect::<Vec<_>>()
                )
            });
            let expected_aria = if locale == "vi" {
                expected_vi.as_str()
            } else {
                expected_en.as_str()
            };
            cx.read(|cx| {
                assert_eq!(
                    yard_i18n::t_with(cx, full_key, &[(placeholder.as_str(), "Notes")]).as_str(),
                    expected_aria,
                    "tab close aria_label must format cleanly in {locale:?}"
                );
            });

            // Hover the tab so the close button appears, then hover the close button for its tooltip.
            let tab_center = visual
                .debug_bounds("TAB-notes")
                .expect("tab bounds")
                .center();
            visual.simulate_mouse_move(tab_center, None, Modifiers::default());
            draw_frame(&mut visual);
            let close_center = visual
                .debug_bounds("CLOSE-notes")
                .expect("tab close button bounds")
                .center();
            visual.simulate_mouse_move(close_center, None, Modifiers::default());
            visual.executor().advance_clock(TOOLTIP_DELAY);
            visual.run_until_parked();

            recorder.clear(&cx);
            draw_frame(&mut visual);
            let lines = recorder.snapshot();
            if locale == "vi" {
                assert!(
                    close_tab_entries
                        .iter()
                        .any(|(_, _, vi)| lines.contains(vi)),
                    "tab close tooltip must render in Vietnamese, got {lines:?}"
                );
                assert!(
                    close_tab_entries
                        .iter()
                        .all(|(_, en, _)| !lines.contains(en)),
                    "tab close tooltip must not stay in English in vi, got {lines:?}"
                );
            } else {
                assert!(
                    close_tab_entries
                        .iter()
                        .any(|(_, en, _)| lines.contains(en)),
                    "tab close tooltip must render in English, got {lines:?}"
                );
                assert!(
                    close_tab_entries
                        .iter()
                        .all(|(_, _, vi)| !lines.contains(vi)),
                    "tab close tooltip must not stay in Vietnamese in en, got {lines:?}"
                );
            }
        }
    });
}

#[test]
fn linux_and_windows_window_buttons_follow_language() {
    let _guard = lock();
    let catalogs = CatalogPair::load();
    let minimize_entries = catalogs.entries_matching(&["Minimize"]);
    let maximize_entries = catalogs.entries_matching(&["Maximize"]);
    let restore_entries = catalogs.entries_matching(&["Restore"]);
    let close_entries = catalogs.entries_matching(&["Close"]);

    let trace = LookupTrace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();
        let (mut cx, _recorder, _dir) = new_context();

        for (layout_name, windows_layout) in [("linux", false), ("windows", true)] {
            for maximized in [false, true] {
                let window =
                    cx.open_window(size(px(400.), px(200.)), move |_, _| WindowButtonsHost {
                        maximized,
                        windows_layout,
                    });
                let mut visual = VisualTestContext::from_window(window.into(), &cx);

                for locale in ["vi", "en"] {
                    set_locale(&mut cx, locale);
                    trace.clear();
                    draw_frame(&mut visual);
                    let lookups = trace.snapshot();

                    assert_lookup_matches(
                        &cx,
                        &lookups,
                        locale,
                        &minimize_entries,
                        &format!("{layout_name} minimize button (maximized={maximized})"),
                    );
                    if maximized {
                        assert_lookup_matches(
                            &cx,
                            &lookups,
                            locale,
                            &restore_entries,
                            &format!("{layout_name} restore button"),
                        );
                    } else {
                        assert_lookup_matches(
                            &cx,
                            &lookups,
                            locale,
                            &maximize_entries,
                            &format!("{layout_name} maximize button"),
                        );
                    }
                    assert_lookup_matches(
                        &cx,
                        &lookups,
                        locale,
                        &close_entries,
                        &format!("{layout_name} close button (maximized={maximized})"),
                    );
                }
            }
        }
    });
}

struct OpenDropdownHost;
impl Render for OpenDropdownHost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex().size_full().child(
            Dropdown::new(
                "lang-dropdown",
                "Choice",
                vec![
                    yard_i18n::t(cx, "dropdown_i18n_test.first"),
                    yard_i18n::t(cx, "dropdown_i18n_test.second"),
                ],
                Some(0),
            )
            .on_select(|_, _, _| {}),
        )
    }
}

#[test]
fn open_dropdown_menu_closes_on_language_change() {
    let _guard = lock();
    let (mut cx, _recorder, _dir) = new_context();
    cx.update(|cx| {
        yard_i18n::register(
            cx,
            "dropdown_i18n_test",
            "en",
            r#"{"first": "First", "second": "Second"}"#,
        )
        .expect("register en dropdown test catalog");
        yard_i18n::register(
            cx,
            "dropdown_i18n_test",
            "vi",
            r#"{"first": "Thứ nhất", "second": "Thứ hai"}"#,
        )
        .expect("register vi dropdown test catalog");
    });

    let window = cx.open_window(size(px(640.), px(480.)), |_, _| OpenDropdownHost);
    let mut visual = VisualTestContext::from_window(window.into(), &cx);
    step_frames(&mut visual, 2);

    assert!(visual.debug_bounds("MENU_ITEM-First").is_none());
    assert!(visual.debug_bounds("MENU_ITEM-Second").is_none());

    // Open the dropdown menu in English.
    let trigger = visual
        .debug_bounds("lang-dropdown")
        .expect("dropdown trigger bounds");
    visual.simulate_click(trigger.center(), Modifiers::default());
    step_frames(&mut visual, 3);
    assert!(
        visual.debug_bounds("MENU_ITEM-First").is_some()
            && visual.debug_bounds("MENU_ITEM-Second").is_some(),
        "dropdown menu must open with English options"
    );

    // Changing the language while the menu is open closes it so old-language options disappear.
    set_locale(&mut cx, "vi");
    step_frames(&mut visual, 3);
    assert!(
        visual.debug_bounds("MENU_ITEM-First").is_none()
            && visual.debug_bounds("MENU_ITEM-Second").is_none(),
        "open dropdown menu must close on language change instead of keeping English options"
    );
    assert!(
        visual.debug_bounds("MENU_ITEM-Thứ nhất").is_none()
            && visual.debug_bounds("MENU_ITEM-Thứ hai").is_none(),
        "open dropdown menu must remain closed after language change until reopened"
    );

    // Reopening shows the options in Vietnamese, and switching back to English closes it again.
    let trigger = visual
        .debug_bounds("lang-dropdown")
        .expect("dropdown trigger bounds in vi");
    visual.simulate_click(trigger.center(), Modifiers::default());
    step_frames(&mut visual, 3);
    assert!(
        visual.debug_bounds("MENU_ITEM-Thứ nhất").is_some()
            && visual.debug_bounds("MENU_ITEM-Thứ hai").is_some(),
        "reopened dropdown menu must show Vietnamese options"
    );

    set_locale(&mut cx, "en");
    step_frames(&mut visual, 3);
    assert!(
        visual.debug_bounds("MENU_ITEM-Thứ nhất").is_none()
            && visual.debug_bounds("MENU_ITEM-Thứ hai").is_none()
            && visual.debug_bounds("MENU_ITEM-First").is_none()
            && visual.debug_bounds("MENU_ITEM-Second").is_none(),
        "open dropdown menu must close when switching back to English"
    );
}

#[test]
fn shown_localized_toast_updates_message_and_action_live_on_language_change() {
    let _guard = lock();
    let (mut cx, recorder, _dir) = new_context();
    cx.update(|cx| {
        yard_i18n::register(
            cx,
            "toast_i18n_test",
            "en",
            r#"{"message": "Update ready", "action": "Restart"}"#,
        )
        .expect("register en test catalog");
        yard_i18n::register(
            cx,
            "toast_i18n_test",
            "vi",
            r#"{"message": "Bản cập nhật đã sẵn sàng", "action": "Khởi động lại"}"#,
        )
        .expect("register vi test catalog");
    });

    let toast_layer = cx.new(|_| ToastLayer::new());
    let layer_for_view = toast_layer.clone();
    let window = cx.open_window(size(px(640.), px(480.)), move |_, _| ToastViewHost {
        layer: layer_for_view,
    });
    let mut visual = VisualTestContext::from_window(window.into(), &cx);

    // Show the localized toast in English before any language change.
    toast_layer.update(&mut cx, |layer, cx| {
        layer.show_toast(
            Toast::localized(ToastKind::Info, |cx| {
                yard_i18n::t(cx, "toast_i18n_test.message")
            })
            .localized_action(|cx| yard_i18n::t(cx, "toast_i18n_test.action"), |_, _| {}),
            cx,
        );
    });
    recorder.clear(&cx);
    draw_frame(&mut visual);
    let en_lines = recorder.snapshot();
    assert!(
        en_lines.iter().any(|line| line == "Update ready"),
        "shown toast must render English message before switch, got {en_lines:?}"
    );
    assert!(
        en_lines.iter().any(|line| line == "Restart"),
        "shown toast must render English action before switch, got {en_lines:?}"
    );
    assert!(
        !en_lines
            .iter()
            .any(|line| line == "Bản cập nhật đã sẵn sàng" || line == "Khởi động lại"),
        "in en, shown toast must not render Vietnamese text, got {en_lines:?}"
    );

    // Switch live to Vietnamese while the same toast remains on screen.
    set_locale(&mut cx, "vi");
    assert!(
        toast_layer.read_with(&cx, |layer, _| layer.has_active_toast()),
        "toast stays shown across live language change"
    );
    recorder.clear(&cx);
    draw_frame(&mut visual);
    let vi_lines = recorder.snapshot();
    assert!(
        vi_lines
            .iter()
            .any(|line| line == "Bản cập nhật đã sẵn sàng"),
        "after switching live to vi, shown toast message must update to Vietnamese, got {vi_lines:?}"
    );
    assert!(
        vi_lines.iter().any(|line| line == "Khởi động lại"),
        "after switching live to vi, shown toast action must update to Vietnamese, got {vi_lines:?}"
    );
    assert!(
        !vi_lines
            .iter()
            .any(|line| line == "Update ready" || line == "Restart"),
        "after switching live to vi, shown toast must not keep English message or action, got {vi_lines:?}"
    );

    // Switch live back to English while the same toast remains on screen.
    set_locale(&mut cx, "en");
    assert!(
        toast_layer.read_with(&cx, |layer, _| layer.has_active_toast()),
        "toast stays shown when switching back to en"
    );
    recorder.clear(&cx);
    draw_frame(&mut visual);
    let en_again = recorder.snapshot();
    assert!(
        en_again.iter().any(|line| line == "Update ready"),
        "after switching live back to en, shown toast message must update to English, got {en_again:?}"
    );
    assert!(
        en_again.iter().any(|line| line == "Restart"),
        "after switching live back to en, shown toast action must update to English, got {en_again:?}"
    );
    assert!(
        !en_again
            .iter()
            .any(|line| line == "Bản cập nhật đã sẵn sàng" || line == "Khởi động lại"),
        "after switching live back to en, shown toast must not keep Vietnamese text, got {en_again:?}"
    );
}
