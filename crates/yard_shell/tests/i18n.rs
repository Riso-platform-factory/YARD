//! Acceptance tests for `yard_shell`'s localized strings in English and Vietnamese.
//!
//! GPUI's `TestPlatform` at `ddb90e5` never activates AccessKit
//! (`window.is_a11y_active() == false`, `window.debug_a11y_tree_json() == None`),
//! so the item tabs `+` button's tooltip is verified directly via a recording
//! `PlatformTextSystem`, while its accessibility name (`aria_label`) is verified
//! via `yard_i18n` `translated` trace events during tab bar render plus the
//! resolved catalog text.

use futures::FutureExt as _;
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun,
    GlyphId, IntoElement, LineLayout, Modifiers, NoopTextSystem, Pixels, PlatformTextSystem,
    RenderGlyphParams, Result, SharedString, Size, Styled, TestAppContext, TestDispatcher,
    TextRenderingMode, VisualTestContext, WindowHandle, WindowOptions, point, px, size,
};
use serde_json::json;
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
use yard_shell as shell;

const TOOLTIP_DELAY: Duration = Duration::from_millis(600);

static TEST_LOCK: Mutex<()> = Mutex::new(());
static I18N_WARNINGS: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct I18nWarnings;

impl log::Log for I18nWarnings {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= log::Level::Warn && metadata.target().starts_with("yard_i18n")
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            I18N_WARNINGS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(record.args().to_string());
        }
    }

    fn flush(&self) {}
}

#[ctor::ctor(unsafe)]
fn install_logger() {
    log::set_logger(&I18nWarnings).unwrap();
    log::set_max_level(log::LevelFilter::Warn);
}

fn lock() -> MutexGuard<'static, ()> {
    let guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    I18N_WARNINGS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    guard
}

fn i18n_warnings() -> Vec<String> {
    I18N_WARNINGS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-shell-i18n-{}-{}-{nanos:x}",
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

#[derive(Clone, Debug, PartialEq, Eq)]
enum TraceEvent {
    Translated { key: String },
    IconButtonRendered { id: String },
}

#[derive(Clone, Default)]
struct RenderTrace(Arc<Mutex<Vec<TraceEvent>>>);

impl RenderTrace {
    fn clear(&self) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    fn snapshot(&self) -> Vec<TraceEvent> {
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

impl tracing::Subscriber for RenderTrace {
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
        let target = event.metadata().target();
        if !target.starts_with("yard_i18n") && !target.starts_with("yard_ui") {
            return;
        }
        let mut fields = FieldMap::default();
        event.record(&mut fields);
        if target.starts_with("yard_i18n")
            && fields.0.get("message").map(String::as_str) == Some("translated")
            && let Some(key) = fields.0.get("key")
        {
            self.0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(TraceEvent::Translated { key: key.clone() });
        } else if target.starts_with("yard_ui")
            && fields.0.get("message").map(String::as_str) == Some("rendering icon button")
            && let Some(id) = fields.0.get("id")
        {
            self.0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(TraceEvent::IconButtonRendered { id: id.clone() });
        }
    }

    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

struct Names {
    names: Vec<SharedString>,
}

impl shell::Items for Names {
    fn items(&self) -> Vec<SharedString> {
        self.names.clone()
    }
}

impl shell::ItemTabs for Names {
    fn close_item(
        &mut self,
        key: &SharedString,
        _: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.names.retain(|name| name != key);
        cx.notify();
    }

    fn new_item(&mut self, _: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
        self.names.push("extra".into());
        cx.notify();
    }
}

struct Card;

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().size_full()
    }
}

fn setup_item_tabs(cx: &mut gpui::App) {
    let host = shell::Extension::new(cx, "tour").unwrap();
    let model = cx.new(|_| Names {
        names: vec!["ada".into(), "bob".into()],
    });
    host.provide_window(cx, model);
    host.register(cx, "tour.card", &[], |_, _, _, cx| cx.new(|_| Card).into());
    host.place_root(cx, "root", "yard.row");
    host.place(cx, "tabs", "yard.tabs", "root", "children");
    host.item_tabs::<Names>(cx, "tabs");
    host.place(cx, "name", "tour.card", "tabs", "children");
}

fn draw(window: WindowHandle<shell::Shell>, cx: &mut TestAppContext) {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}

fn open_shell(cx: &mut TestAppContext) -> WindowHandle<shell::Shell> {
    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(WindowOptions::default(), shell::new_shell));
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
    cx.simulate_window_resize(window.into(), size(px(900.), px(600.)));
    draw(window, cx);
    window
}

fn set_locale(cx: &mut TestAppContext, tag: &str) {
    let task = cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!(tag)));
    cx.run_until_parked();
    assert_eq!(task.now_or_never(), Some(WriteOutcome::Written));
    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), tag));
}

fn hover_new_button_and_snapshot(
    window: WindowHandle<shell::Shell>,
    visual: &mut VisualTestContext,
    cx: &mut TestAppContext,
    recorder: &RecordingTextSystem,
) -> Vec<String> {
    // Move pointer away first so any previous tooltip closes cleanly.
    visual.simulate_mouse_move(point(px(850.), px(550.)), None, Modifiers::default());
    draw(window, cx);

    let button_center = visual
        .debug_bounds("NEW-tabs")
        .expect("item tabs new-item '+' button bounds")
        .center();
    visual.simulate_mouse_move(button_center, None, Modifiers::default());
    visual.executor().advance_clock(TOOLTIP_DELAY);
    visual.run_until_parked();

    recorder.clear(cx);
    draw(window, cx);
    recorder.snapshot()
}

#[test]
fn item_tabs_new_button_aria_label_and_tooltip_follow_language() {
    let _guard = lock();
    let trace = RenderTrace::default();

    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();

        let recorder = RecordingTextSystem::default();
        let mut cx = TestAppContext::build_with_text_system(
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
            shell::init(cx);
            setup_item_tabs(cx);
        });

        let window = open_shell(&mut cx);
        let mut visual = VisualTestContext::from_window(window.into(), &cx);

        // GPUI's TestPlatform at ddb90e5 never activates AccessKit, so the live
        // a11y tree is unavailable here; verify that invariant and check the
        // unhovered '+' button render trace plus resolved label and tooltip.
        visual.update(|window, _| {
            assert!(!window.is_a11y_active());
            assert!(window.debug_a11y_tree_json().is_none());
        });

        for (locale, expected, unexpected) in
            [("vi", "Mục mới", "New Item"), ("en", "New Item", "Mục mới")]
        {
            // Keep the pointer away so no tooltip renders during the unhovered draw.
            visual.simulate_mouse_move(point(px(850.), px(550.)), None, Modifiers::default());
            draw(window, &mut cx);

            set_locale(&mut cx, locale);
            trace.clear();
            recorder.clear(&cx);
            draw(window, &mut cx);

            let unhovered_lines = recorder.snapshot();
            assert!(
                !unhovered_lines.iter().any(|line| line == expected
                    || line == unexpected
                    || line == "yard_shell.new_item"),
                "unhovered draw in {locale:?} must not render the '+' tooltip, got {unhovered_lines:?}"
            );

            let events = trace.snapshot();
            let translated_index = events
                .iter()
                .position(|event| {
                    matches!(
                        event,
                        TraceEvent::Translated { key } if key == "yard_shell.new_item"
                    )
                })
                .unwrap_or_else(|| {
                    panic!(
                        "unhovered item tabs draw must look up yard_shell.new_item in {locale:?} for the '+' button, got {events:#?}"
                    )
                });
            let button_index = events
                .iter()
                .position(|event| {
                    matches!(
                        event,
                        TraceEvent::IconButtonRendered { id } if id == "new item"
                    )
                })
                .unwrap_or_else(|| {
                    panic!(
                        "unhovered item tabs draw must render the \"new item\" IconButton in {locale:?}, got {events:#?}"
                    )
                });
            assert!(
                translated_index < button_index,
                "yard_shell.new_item lookup (index {translated_index}) must precede rendering the \"new item\" IconButton (index {button_index}) in {locale:?}: {events:#?}"
            );
            cx.read(|cx| {
                assert_eq!(
                    yard_i18n::t(cx, "yard_shell.new_item").as_str(),
                    expected,
                    "yard_shell.new_item must resolve to {expected:?} in {locale:?}"
                );
            });

            let lines = hover_new_button_and_snapshot(window, &mut visual, &mut cx, &recorder);
            assert!(
                lines.iter().any(|line| line == expected),
                "item tabs '+' button tooltip must show {expected:?} in {locale:?}, got {lines:?}"
            );
            assert!(
                !lines
                    .iter()
                    .any(|line| line == unexpected || line == "yard_shell.new_item"),
                "item tabs '+' button tooltip in {locale:?} must not show {unexpected:?} or raw key, got {lines:?}"
            );
        }

        assert!(
            i18n_warnings().is_empty(),
            "no missing-translation warnings expected, got {:?}",
            i18n_warnings()
        );
    });
}

#[test]
fn non_item_tabs_do_not_render_new_item_button_or_lookup() {
    let _guard = lock();
    let trace = RenderTrace::default();

    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();

        let mut cx = TestAppContext::build(TestDispatcher::new(0), None);
        let dir = TempDir::new();
        let settings_path = dir.path().join("settings.json");
        fs::write(&settings_path, "{}\n").unwrap();

        cx.update(|cx| {
            yard_settings::init(cx);
            yard_settings::load(cx, settings_path);
            yard_i18n::init(cx);
            yard_i18n::set_system_locale_for_tests(cx, None);
            yard_ui::init(cx);
            shell::init(cx);

            let host = shell::Extension::new(cx, "tour").unwrap();
            host.register(cx, "tour.card", &[], |_, _, _, cx| cx.new(|_| Card).into());
            host.place_root(cx, "root", "yard.row");
            host.place(cx, "tabs", "yard.tabs", "root", "children");
            host.place(cx, "first", "tour.card", "tabs", "children");
        });

        let window = open_shell(&mut cx);
        let mut visual = VisualTestContext::from_window(window.into(), &cx);
        assert!(
            visual.debug_bounds("NEW-tabs").is_none(),
            "ordinary non-item tabs have no '+' button"
        );

        trace.clear();
        draw(window, &mut cx);
        let events = trace.snapshot();
        assert!(
            !events.iter().any(|event| {
                matches!(
                    event,
                    TraceEvent::Translated { key } if key == "yard_shell.new_item"
                )
            }),
            "non-item tabs must not look up yard_shell.new_item, got {events:#?}"
        );
        assert!(
            !events.iter().any(|event| {
                matches!(
                    event,
                    TraceEvent::IconButtonRendered { id } if id == "new item"
                )
            }),
            "non-item tabs must not render the \"new item\" IconButton, got {events:#?}"
        );
    });
}

#[test]
fn shell_without_yard_app_registers_yard_shell_catalogs() {
    let _guard = lock();

    // 1. Direct shell setup with yard_settings + yard_i18n + yard_ui (no yard_app, no shell::init).
    {
        let recorder = RecordingTextSystem::default();
        let mut cx = TestAppContext::build_with_text_system(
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
            setup_item_tabs(cx);
        });

        let window = open_shell(&mut cx);
        let mut visual = VisualTestContext::from_window(window.into(), &cx);

        for (locale, expected_new_item, expected_window) in
            [("en", "New Item", "Window"), ("vi", "Mục mới", "Cửa sổ")]
        {
            set_locale(&mut cx, locale);
            draw(window, &mut cx);
            cx.read(|cx| {
                assert_eq!(
                    yard_i18n::t(cx, "yard_shell.new_item").as_str(),
                    expected_new_item,
                    "yard_shell.new_item must be available without yard_app in {locale:?}"
                );
                assert_eq!(
                    yard_i18n::t(cx, "yard_shell.window").as_str(),
                    expected_window,
                    "yard_shell.window must be available without yard_app in {locale:?}"
                );
            });

            let lines = hover_new_button_and_snapshot(window, &mut visual, &mut cx, &recorder);
            assert!(
                lines.iter().any(|line| line == expected_new_item),
                "without yard_app, '+' button tooltip in {locale:?} must show {expected_new_item:?}, got {lines:?}"
            );
            assert!(
                !lines.iter().any(|line| line == "yard_shell.new_item"),
                "without yard_app, '+' button tooltip must not fall back to raw key, got {lines:?}"
            );
        }
    }

    // 2. Minimal shell setup (yard_ui::init + Extension + new_shell, matching item_tabs tests).
    {
        let recorder = RecordingTextSystem::default();
        let mut cx = TestAppContext::build_with_text_system(
            TestDispatcher::new(0),
            None,
            Arc::new(recorder.clone()),
        );
        cx.update(|cx| {
            yard_ui::init(cx);
            setup_item_tabs(cx);
        });
        let window = open_shell(&mut cx);
        let mut visual = VisualTestContext::from_window(window.into(), &cx);

        cx.read(|cx| {
            assert_eq!(
                yard_i18n::t(cx, "yard_shell.new_item").as_str(),
                "New Item",
                "minimal shell setup must register yard_shell English catalog"
            );
        });
        let lines = hover_new_button_and_snapshot(window, &mut visual, &mut cx, &recorder);
        assert!(
            lines.iter().any(|line| line == "New Item"),
            "minimal shell setup '+' button tooltip must show \"New Item\", got {lines:?}"
        );
    }

    assert!(
        i18n_warnings().is_empty(),
        "creating a shell without yard_app must not emit yard_i18n missing-key warnings, got {:?}",
        i18n_warnings()
    );
}
