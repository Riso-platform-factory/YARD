//! Acceptance tests for the keymap warning toast: broken files at startup,
//! skipped entries, and broken edits while running each show one warning toast
//! in English and Vietnamese; a good edit closes it; five broken edits in a row
//! never show two toasts.

use gpui::{
    AnyWindowHandle, App, Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId,
    LineLayout, Menu, NoopTextSystem, Pixels, PlatformTextSystem, RenderGlyphParams, Result, Size,
    TestAppContext, TestDispatcher, TextRenderingMode, VisualTestContext, px, size,
};
use serde_json::json;
use std::{
    borrow::Cow,
    cell::RefCell,
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, Once,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_app::{Application, Backends, OpenUrls};
use yard_paths::Paths;
use yard_product::Product;
use yard_shell::{AutostartBackend, SecretStore, TrayBackend};

const EN_UNREADABLE: &str = "keymap.json could not be read. Your last shortcuts are still in use.";
const EN_UNREADABLE_AT_START: &str =
    "keymap.json could not be read. Only the default shortcuts are in use.";
const EN_PROBLEMS_ONE_PREFIX: &str = "One entry in keymap.json was skipped: ";
const EN_PROBLEMS_TWO_PREFIX: &str = "2 entries in keymap.json were skipped. The first: ";
const EN_ACTION: &str = "Show folder";

const VI_UNREADABLE: &str = "Không đọc được keymap.json. Các phím tắt gần nhất vẫn được dùng.";
const VI_UNREADABLE_AT_START: &str =
    "Không đọc được keymap.json. Chỉ các phím tắt mặc định được dùng.";
const VI_PROBLEMS_ONE_PREFIX: &str = "Một mục trong keymap.json bị bỏ qua: ";
const VI_PROBLEMS_TWO_PREFIX: &str = "2 mục trong keymap.json bị bỏ qua. Mục đầu tiên: ";
const VI_ACTION: &str = "Mở thư mục";

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-app-keymap-notice-{}-{}-{nanos:x}",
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

#[derive(Default)]
struct ToastCaptured {
    next_id: u64,
    toast_shows: Vec<Option<String>>,
    toast_enqueues: usize,
    missing_translations: Vec<(String, String)>,
}

#[derive(Clone, Default)]
struct ToastTrace(Arc<Mutex<ToastCaptured>>);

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

impl tracing::Subscriber for ToastTrace {
    fn register_callsite(
        &self,
        _: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::sometimes()
    }

    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let mut fields = FieldMap::default();
        attributes.record(&mut fields);
        let mut captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        captured.next_id += 1;
        let id = captured.next_id;
        match attributes.metadata().name() {
            "toast-show" => captured.toast_shows.push(fields.0.get("kind").cloned()),
            "toast-enqueue" => captured.toast_enqueues += 1,
            _ => {}
        }
        tracing::span::Id::from_u64(id)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        if !event.metadata().target().starts_with("yard_i18n") {
            return;
        }
        let mut fields = FieldMap::default();
        event.record(&mut fields);
        let message = fields.0.get("message").map(String::as_str);
        let locale = fields.0.get("locale").cloned().unwrap_or_default();
        let key = fields.0.get("key").cloned().unwrap_or_default();
        let mut captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if message == Some("missing translation") {
            captured.missing_translations.push((locale, key));
        }
    }

    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

impl ToastTrace {
    fn toast_shows(&self) -> Vec<Option<String>> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .toast_shows
            .clone()
    }

    fn toast_enqueues(&self) -> usize {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .toast_enqueues
    }

    fn missing_translations(&self) -> Vec<(String, String)> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .missing_translations
            .clone()
    }
}

static TEST_LOCK: Mutex<()> = Mutex::new(());
static LOG_INIT: Once = Once::new();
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

fn lock() -> MutexGuard<'static, ()> {
    LOG_INIT.call_once(|| {
        log::set_logger(&I18nWarnings).unwrap();
        log::set_max_level(log::LevelFilter::Warn);
    });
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

fn test_app() -> Application {
    Application {
        product: Product {
            name: "North Star",
            version: "0.1.0",
            identifier: "test.yard.northstar",
        },
        url_scheme: "northstar",
        update_url: "",
        packaging: "",
        window_icon: None,
        bars: yard_app::Bars::default(),
        window: Default::default(),
    }
}

fn memory_backends() -> Backends {
    Backends {
        secret_store: Some(SecretStore::memory()),
        tray_backend: Some(TrayBackend::memory()),
        autostart_backend: Some(AutostartBackend::memory()),
    }
}

fn no_menus(_: &Product, _: &App) -> Vec<Menu> {
    Vec::new()
}

fn write_bytes(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, bytes).unwrap();
}

fn write_settings(paths: &Paths, locale: &str) {
    let settings = json!({
        "language": {
            "locale": locale,
        },
    });
    write_bytes(&paths.settings_file(), settings.to_string().as_bytes());
}

fn boot_and_draw(
    paths: &Paths,
) -> (
    TestAppContext,
    RecordingTextSystem,
    AnyWindowHandle,
    VisualTestContext,
    Vec<String>,
) {
    let recorder = RecordingTextSystem::default();
    let mut cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(recorder.clone()),
    );
    let cfg = test_app();
    let pending = RefCell::new(OpenUrls::default());
    cx.update(|cx| {
        cx.set_app_identity(cfg.product.identifier, cfg.product.name);
        yard_app::init_with_backends(cx, cfg, paths, &[], no_menus, &pending, memory_backends());
        yard_app::open_initial_windows(cx, cfg, paths);
    });
    cx.run_until_parked();

    let window = cx.read(|cx| *cx.windows().first().expect("startup opened a window"));
    cx.simulate_window_resize(window, size(px(900.), px(600.)));
    let _ = window.update(&mut cx, |_, window, _| window.activate_window());
    recorder.clear(&cx);
    window
        .update(&mut cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    cx.run_until_parked();

    let lines = recorder.snapshot();
    let visual = VisualTestContext::from_window(window, &cx);
    (cx, recorder, window, visual, lines)
}

fn reload_and_draw(
    cx: &mut TestAppContext,
    recorder: &RecordingTextSystem,
    window: AnyWindowHandle,
) -> Vec<String> {
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    recorder.clear(cx);
    window
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    cx.run_until_parked();
    recorder.snapshot()
}

fn assert_clean_i18n(trace: &ToastTrace) {
    assert!(
        trace.missing_translations().is_empty(),
        "missing translations: {:?}",
        trace.missing_translations(),
    );
    assert!(
        i18n_warnings().is_empty(),
        "unexpected yard_i18n warnings: {:?}",
        i18n_warnings(),
    );
}

#[test]
fn broken_keymap_at_startup_shows_one_toast_in_english_and_closes_on_good_edit() {
    let _guard = lock();
    let trace = ToastTrace::default();

    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();

        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        write_settings(&paths, "en");
        write_bytes(&paths.keymap_file(), b"not json");

        let (mut cx, recorder, window, mut visual, lines) = boot_and_draw(&paths);

        assert_eq!(trace.toast_shows(), vec![Some("warning".to_owned())]);
        assert_eq!(trace.toast_enqueues(), 0);
        assert!(visual.update(|window, cx| yard_shell::has_toast(window, cx)));
        assert_eq!(
            visual.update(|window, cx| yard_shell::toast_waiting_count(window, cx)),
            0
        );
        assert!(visual.debug_bounds("TOAST").is_some());
        assert!(visual.debug_bounds("TOAST-ACTION").is_some());
        assert!(
            lines.iter().any(|line| line == EN_UNREADABLE_AT_START),
            "expected {EN_UNREADABLE_AT_START:?} in {lines:#?}",
        );
        assert!(
            lines.iter().any(|line| line == EN_ACTION),
            "expected {EN_ACTION:?} in {lines:#?}",
        );
        assert_clean_i18n(&trace);

        write_bytes(&paths.keymap_file(), b"[]");
        reload_and_draw(&mut cx, &recorder, window);
        assert!(
            !visual.update(|window, cx| yard_shell::has_toast(window, cx)),
            "a good edit must close the keymap warning toast",
        );
        assert!(visual.debug_bounds("TOAST").is_none());
    });
}

#[test]
fn broken_keymap_at_startup_shows_one_toast_in_vietnamese() {
    let _guard = lock();
    let trace = ToastTrace::default();

    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();

        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        write_settings(&paths, "vi");
        write_bytes(&paths.keymap_file(), b"not json");

        let (_cx, _recorder, _window, mut visual, lines) = boot_and_draw(&paths);

        assert_eq!(trace.toast_shows(), vec![Some("warning".to_owned())]);
        assert_eq!(trace.toast_enqueues(), 0);
        assert!(visual.update(|window, cx| yard_shell::has_toast(window, cx)));
        assert!(visual.debug_bounds("TOAST").is_some());
        assert!(visual.debug_bounds("TOAST-ACTION").is_some());
        assert!(
            lines.iter().any(|line| line == VI_UNREADABLE_AT_START),
            "expected {VI_UNREADABLE_AT_START:?} in {lines:#?}",
        );
        assert!(
            lines.iter().any(|line| line == VI_ACTION),
            "expected {VI_ACTION:?} in {lines:#?}",
        );
        assert!(
            !lines.iter().any(|line| line == EN_UNREADABLE_AT_START),
            "Vietnamese toast must not fall back to English: {lines:#?}",
        );
        assert!(
            !lines.iter().any(|line| line.starts_with("yard_shell.")),
            "Vietnamese toast must not show raw catalog keys: {lines:#?}",
        );
        assert_clean_i18n(&trace);
    });
}

#[test]
fn skipped_entries_show_one_toast_in_english_and_vietnamese() {
    for (locale, one_prefix, two_prefix, action) in [
        (
            "en",
            EN_PROBLEMS_ONE_PREFIX,
            EN_PROBLEMS_TWO_PREFIX,
            EN_ACTION,
        ),
        (
            "vi",
            VI_PROBLEMS_ONE_PREFIX,
            VI_PROBLEMS_TWO_PREFIX,
            VI_ACTION,
        ),
    ] {
        let _guard = lock();
        let trace = ToastTrace::default();

        tracing::subscriber::with_default(trace.clone(), || {
            tracing::callsite::rebuild_interest_cache();

            let temp = TempDir::new();
            let paths = Paths::under(temp.path());
            write_settings(&paths, locale);
            write_bytes(&paths.keymap_file(), br#"["not an object"]"#);

            let (mut cx, recorder, window, mut visual, lines) = boot_and_draw(&paths);

            assert_eq!(trace.toast_enqueues(), 0);
            assert!(visual.update(|window, cx| yard_shell::has_toast(window, cx)));
            assert_eq!(
                visual.update(|window, cx| yard_shell::toast_waiting_count(window, cx)),
                0
            );
            assert!(
                lines.iter().any(|line| {
                    line.starts_with(one_prefix) && line.contains("not a JSON object")
                }),
                "locale {locale}: expected prefix {one_prefix:?} with reason in {lines:#?}",
            );
            assert!(
                lines.iter().any(|line| line == action),
                "locale {locale}: expected action {action:?} in {lines:#?}",
            );
            assert_clean_i18n(&trace);

            write_bytes(&paths.keymap_file(), br#"["first bad", "second bad"]"#);
            let lines = reload_and_draw(&mut cx, &recorder, window);
            assert_eq!(trace.toast_enqueues(), 0);
            assert!(visual.update(|window, cx| yard_shell::has_toast(window, cx)));
            assert_eq!(
                visual.update(|window, cx| yard_shell::toast_waiting_count(window, cx)),
                0
            );
            assert!(
                lines.iter().any(|line| {
                    line.starts_with(two_prefix) && line.contains("not a JSON object")
                }),
                "locale {locale}: expected prefix {two_prefix:?} with reason in {lines:#?}",
            );
            assert_clean_i18n(&trace);

            write_bytes(&paths.keymap_file(), b"[]");
            reload_and_draw(&mut cx, &recorder, window);
            assert!(!visual.update(|window, cx| yard_shell::has_toast(window, cx)));
        });
    }
}

#[test]
fn broken_edit_while_running_shows_one_toast_in_english_and_vietnamese_and_closes_on_good_edit() {
    for (locale, unreadable, action) in [
        ("en", EN_UNREADABLE, EN_ACTION),
        ("vi", VI_UNREADABLE, VI_ACTION),
    ] {
        let _guard = lock();
        let trace = ToastTrace::default();

        tracing::subscriber::with_default(trace.clone(), || {
            tracing::callsite::rebuild_interest_cache();

            let temp = TempDir::new();
            let paths = Paths::under(temp.path());
            write_settings(&paths, locale);
            write_bytes(&paths.keymap_file(), b"[]");

            let (mut cx, recorder, window, mut visual, _lines) = boot_and_draw(&paths);
            assert!(trace.toast_shows().is_empty());
            assert!(!visual.update(|window, cx| yard_shell::has_toast(window, cx)));

            write_bytes(&paths.keymap_file(), b"not json");
            let lines = reload_and_draw(&mut cx, &recorder, window);
            assert_eq!(trace.toast_shows(), vec![Some("warning".to_owned())]);
            assert_eq!(trace.toast_enqueues(), 0);
            assert!(visual.update(|window, cx| yard_shell::has_toast(window, cx)));
            assert_eq!(
                visual.update(|window, cx| yard_shell::toast_waiting_count(window, cx)),
                0
            );
            assert!(
                lines.iter().any(|line| line == unreadable),
                "locale {locale}: expected {unreadable:?} in {lines:#?}",
            );
            assert!(
                lines.iter().any(|line| line == action),
                "locale {locale}: expected {action:?} in {lines:#?}",
            );
            assert_clean_i18n(&trace);

            write_bytes(&paths.keymap_file(), b"[]");
            reload_and_draw(&mut cx, &recorder, window);
            assert!(
                !visual.update(|window, cx| yard_shell::has_toast(window, cx)),
                "locale {locale}: a good edit must close the keymap warning toast",
            );
            assert!(visual.debug_bounds("TOAST").is_none());
        });
    }
}

#[test]
fn five_broken_edits_in_a_row_never_show_two_toasts() {
    let _guard = lock();
    let trace = ToastTrace::default();

    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();

        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        write_settings(&paths, "en");
        write_bytes(&paths.keymap_file(), b"[]");

        let (mut cx, recorder, window, mut visual, _lines) = boot_and_draw(&paths);
        assert!(!visual.update(|window, cx| yard_shell::has_toast(window, cx)));

        for broken in [
            b"not json 1".as_slice(),
            b"{}".as_slice(),
            b"not json 2".as_slice(),
            b"42".as_slice(),
            b"{".as_slice(),
        ] {
            write_bytes(&paths.keymap_file(), broken);
            let lines = reload_and_draw(&mut cx, &recorder, window);
            assert!(visual.update(|window, cx| yard_shell::has_toast(window, cx)));
            assert_eq!(
                visual.update(|window, cx| yard_shell::toast_waiting_count(window, cx)),
                0,
                "broken edits must replace the single notice, never queue a second toast",
            );
            assert_eq!(
                trace.toast_enqueues(),
                0,
                "broken edits must never enqueue a waiting toast",
            );
            assert!(visual.debug_bounds("TOAST").is_some());
            assert!(
                lines.iter().any(|line| line == EN_UNREADABLE),
                "expected {EN_UNREADABLE:?} in {lines:#?}",
            );
        }

        write_bytes(&paths.keymap_file(), b"[]");
        reload_and_draw(&mut cx, &recorder, window);
        assert!(!visual.update(|window, cx| yard_shell::has_toast(window, cx)));
    });
}
