//! Acceptance tests for step 2 of `data-migrations`: the startup warning toast
//! shown on the first window when one or more saved files at startup are newer,
//! unreadable, or failed to migrate, localized in English and Vietnamese, and
//! absent when only a corrupt file or no files exist.
//!
//! Uses a recording `PlatformTextSystem` (as `crates/yard_shell/tests/i18n.rs`
//! does) to inspect the rendered toast message and "Show folder" button text.
//! Because GPUI's `TestPlatform::reveal_path` is `unimplemented!()` at rev
//! `ddb90e5`, clicking the action button is not simulated here.

use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun,
    Global, GlyphId, IntoElement, LineLayout, Menu, NoopTextSystem, Pixels, PlatformTextSystem,
    RenderGlyphParams, Result, Size, Styled, TestAppContext, TestDispatcher, TextRenderingMode,
    VisualTestContext, px, size,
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
    time::{SystemTime, UNIX_EPOCH},
};
use yard_app::{Application, Backends, OpenUrls};
use yard_paths::Paths;
use yard_product::Product;
use yard_shell::{AutostartBackend, Extension, SecretStore, TrayBackend};

const ENGLISH_TOAST_TEXT: &str =
    "Some saved files are from a newer version or could not be read. They were left untouched.";
const ENGLISH_ACTION_LABEL: &str = "Show folder";
const VIETNAMESE_TOAST_TEXT: &str =
    "Một số tệp đã lưu thuộc phiên bản mới hơn hoặc không đọc được. Chúng được giữ nguyên.";
const VIETNAMESE_ACTION_LABEL: &str = "Mở thư mục";

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-app-data-migrations-toast-{}-{}-{nanos:x}",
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
        if attributes.metadata().name() == "toast-show" {
            captured.toast_shows.push(fields.0.get("kind").cloned());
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

struct PlainCard;

impl gpui::Render for PlainCard {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().size_full()
    }
}

#[derive(Default)]
struct SecondWindowStoreProbe {
    reads: usize,
}

impl Global for SecondWindowStoreProbe {}

fn second_window_store_extension(cx: &mut App, ext: &Extension) {
    ext.register(cx, "tour.card", &[], |_, _, _, cx| {
        cx.new(|_| PlainCard).into()
    });
    let reader_ext = ext.clone();
    ext.register(cx, "tour.reader", &[], move |_, _, _, cx| {
        let _ = reader_ext.stored(cx, "count");
        cx.default_global::<SecondWindowStoreProbe>().reads += 1;
        cx.new(|_| PlainCard).into()
    });
    ext.place_root(cx, "root", "yard.row");
    ext.place(cx, "a", "tour.card", "root", "children");
    ext.named_layout(cx, "tour.second", |layout| {
        layout.add("reader", "tour.reader", "root", "children");
    });
}

type ExtensionRegistration = (&'static str, fn(&mut App, &Extension));

fn boot_and_draw_with_extensions(
    paths: &Paths,
    extensions: &[ExtensionRegistration],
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
        yard_app::init_with_backends(
            cx,
            cfg,
            paths,
            extensions,
            no_menus,
            &pending,
            memory_backends(),
        );
        yard_app::open_initial_windows(cx, cfg, paths);
    });
    cx.run_until_parked();

    let window = cx.read(|cx| *cx.windows().first().expect("startup opened a window"));
    cx.simulate_window_resize(window, size(px(900.), px(600.)));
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

fn boot_and_draw(
    paths: &Paths,
) -> (
    TestAppContext,
    RecordingTextSystem,
    AnyWindowHandle,
    VisualTestContext,
    Vec<String>,
) {
    boot_and_draw_with_extensions(paths, &[])
}

fn two_window_session_json() -> String {
    json!({
        "version": 1,
        "windows": [
            {
                "bounds": {
                    "state": "windowed",
                    "x": 0.0,
                    "y": 0.0,
                    "width": 900.0,
                    "height": 600.0,
                },
                "display": null,
                "layout": "yard.default",
                "layers": {},
            },
            {
                "bounds": {
                    "state": "windowed",
                    "x": 40.0,
                    "y": 40.0,
                    "width": 900.0,
                    "height": 600.0,
                },
                "display": null,
                "layout": "tour.second",
                "layers": {},
            },
        ],
    })
    .to_string()
}

#[test]
fn two_newer_files_show_one_warning_toast_in_english() {
    let _guard = lock();
    let trace = ToastTrace::default();

    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();

        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        write_settings(&paths, "en");
        write_bytes(&paths.state_file(), br#"{"version": 99, "windows": []}"#);
        write_bytes(
            &paths.layout_file(),
            br#"{"version": 99, "operations": []}"#,
        );

        let (cx, _recorder, window, mut visual, lines) = boot_and_draw(&paths);

        assert_eq!(
            cx.read(|cx| yard_i18n::locale(cx).as_str().to_owned()),
            "en"
        );
        assert_eq!(
            trace.toast_shows(),
            vec![Some("warning".to_owned())],
            "two newer files at startup must show exactly one warning toast",
        );
        assert!(
            visual.update(|window, cx| yard_shell::has_toast(window, cx)),
            "first window must show the warning toast",
        );
        assert!(
            visual.debug_bounds("TOAST").is_some(),
            "toast element must be rendered",
        );
        assert!(
            visual.debug_bounds("TOAST-ACTION").is_some(),
            "toast must include the Show folder action button",
        );
        assert!(
            lines.iter().any(|line| line == ENGLISH_TOAST_TEXT),
            "expected English toast text {ENGLISH_TOAST_TEXT:?} in rendered lines: {lines:#?}",
        );
        assert!(
            lines.iter().any(|line| line == ENGLISH_ACTION_LABEL),
            "expected English action label {ENGLISH_ACTION_LABEL:?} in rendered lines: {lines:#?}",
        );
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
        let _ = window;
    });
}

#[test]
fn two_newer_files_show_one_warning_toast_in_vietnamese() {
    let _guard = lock();
    let trace = ToastTrace::default();

    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();

        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        write_settings(&paths, "vi");
        write_bytes(&paths.session_file(), br#"{"version": 99, "windows": []}"#);
        write_bytes(
            &paths.window_file(),
            br#"{"version": 99, "display": "00000000-0000-0000-0000-000000000000"}"#,
        );

        let (cx, _recorder, _window, mut visual, lines) = boot_and_draw(&paths);

        assert_eq!(
            cx.read(|cx| yard_i18n::locale(cx).as_str().to_owned()),
            "vi"
        );
        assert_eq!(
            trace.toast_shows(),
            vec![Some("warning".to_owned())],
            "two newer files at startup must show exactly one warning toast in Vietnamese",
        );
        assert!(
            visual.update(|window, cx| yard_shell::has_toast(window, cx)),
            "first window must show the warning toast in Vietnamese",
        );
        assert!(
            visual.debug_bounds("TOAST").is_some(),
            "toast element must be rendered",
        );
        assert!(
            visual.debug_bounds("TOAST-ACTION").is_some(),
            "toast must include the localized Show folder action button",
        );
        assert!(
            trace.missing_translations().is_empty(),
            "missing Vietnamese translations: {:?}",
            trace.missing_translations(),
        );
        assert!(
            i18n_warnings().is_empty(),
            "unexpected yard_i18n warnings: {:?}",
            i18n_warnings(),
        );

        // Assert the literal Vietnamese toast message and action label, not catalog lookups.
        assert!(
            lines.iter().any(|line| line == VIETNAMESE_TOAST_TEXT),
            "expected Vietnamese toast text {VIETNAMESE_TOAST_TEXT:?} in rendered lines: {lines:#?}",
        );
        assert!(
            lines.iter().any(|line| line == VIETNAMESE_ACTION_LABEL),
            "expected Vietnamese action label {VIETNAMESE_ACTION_LABEL:?} in rendered lines: {lines:#?}",
        );
        assert!(
            !lines.iter().any(|line| line == ENGLISH_TOAST_TEXT),
            "Vietnamese toast must not fall back to English text: {lines:#?}",
        );
        assert!(
            !lines.iter().any(|line| line == ENGLISH_ACTION_LABEL),
            "Vietnamese action button must not fall back to English label: {lines:#?}",
        );
        assert!(
            !lines.iter().any(|line| line.starts_with("yard_shell.")),
            "Vietnamese toast must not render raw yard_shell catalog keys: {lines:#?}",
        );
    });
}

#[test]
fn unreadable_state_file_shows_warning_toast() {
    let _guard = lock();
    let trace = ToastTrace::default();

    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();

        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        write_settings(&paths, "en");
        // A directory at state.json's path produces LoadStatus::Unreadable.
        fs::create_dir_all(paths.state_file()).unwrap();

        let (_cx, _recorder, _window, mut visual, lines) = boot_and_draw(&paths);

        assert!(
            paths.state_file().is_dir(),
            "unreadable state.json directory must be left untouched",
        );
        assert_eq!(
            trace.toast_shows(),
            vec![Some("warning".to_owned())],
            "an unreadable saved file at startup must show one warning toast",
        );
        assert!(
            visual.update(|window, cx| yard_shell::has_toast(window, cx)),
            "first window must show the warning toast for an unreadable file",
        );
        assert!(
            visual.debug_bounds("TOAST").is_some(),
            "toast element must be rendered",
        );
        assert!(
            visual.debug_bounds("TOAST-ACTION").is_some(),
            "toast must include the Show folder action button",
        );
        assert!(
            lines.iter().any(|line| line == ENGLISH_TOAST_TEXT),
            "expected English toast text {ENGLISH_TOAST_TEXT:?} in rendered lines: {lines:#?}",
        );
        assert!(
            lines.iter().any(|line| line == ENGLISH_ACTION_LABEL),
            "expected English action label {ENGLISH_ACTION_LABEL:?} in rendered lines: {lines:#?}",
        );
    });
}

#[test]
fn newer_store_read_during_second_restored_window_shows_one_toast() {
    let _guard = lock();
    let trace = ToastTrace::default();

    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();

        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        write_settings(&paths, "en");
        write_bytes(&paths.session_file(), two_window_session_json().as_bytes());
        let store_file = paths.store_dir().join("tour.json");
        let newer_store = br#"{"version": 99, "values": {"count": 42}}"#;
        write_bytes(&store_file, newer_store);

        let (cx, _recorder, first_window, mut first_visual, lines) =
            boot_and_draw_with_extensions(&paths, &[("tour", second_window_store_extension)]);

        let windows = cx.read(|cx| cx.windows());
        assert_eq!(
            windows.len(),
            2,
            "the saved two-window session must restore both windows",
        );
        assert_eq!(windows[0], first_window);
        assert_eq!(
            cx.read(|cx| cx.global::<SecondWindowStoreProbe>().reads),
            1,
            "the second restored window must have triggered the first read of store/tour.json",
        );
        assert_eq!(
            fs::read(&store_file).unwrap(),
            newer_store,
            "newer store/tour.json must stay untouched",
        );
        assert_eq!(
            trace.toast_shows(),
            vec![Some("warning".to_owned())],
            "a newer store first read while building a later restored window must show exactly one warning toast",
        );
        assert!(
            first_visual.update(|window, cx| yard_shell::has_toast(window, cx)),
            "the first window must show the warning toast",
        );
        let mut second_visual = VisualTestContext::from_window(windows[1], &cx);
        assert!(
            !second_visual.update(|window, cx| yard_shell::has_toast(window, cx)),
            "only the first window may show the toast, not the second window",
        );
        assert!(
            first_visual.debug_bounds("TOAST").is_some(),
            "toast element must be rendered on the first window",
        );
        assert!(
            first_visual.debug_bounds("TOAST-ACTION").is_some(),
            "toast must include the Show folder action button",
        );
        assert!(
            lines.iter().any(|line| line == ENGLISH_TOAST_TEXT),
            "expected English toast text {ENGLISH_TOAST_TEXT:?} in rendered lines: {lines:#?}",
        );
        assert!(
            lines.iter().any(|line| line == ENGLISH_ACTION_LABEL),
            "expected English action label {ENGLISH_ACTION_LABEL:?} in rendered lines: {lines:#?}",
        );
    });
}

#[test]
fn newer_startup_file_and_newer_store_in_second_window_show_one_toast_total() {
    let _guard = lock();
    let trace = ToastTrace::default();

    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();

        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        write_settings(&paths, "en");
        write_bytes(&paths.session_file(), two_window_session_json().as_bytes());
        let newer_state = br#"{"version": 99, "windows": []}"#;
        write_bytes(&paths.state_file(), newer_state);
        let store_file = paths.store_dir().join("tour.json");
        let newer_store = br#"{"version": 99, "values": {"count": 42}}"#;
        write_bytes(&store_file, newer_store);

        let (cx, _recorder, first_window, mut first_visual, lines) =
            boot_and_draw_with_extensions(&paths, &[("tour", second_window_store_extension)]);

        let windows = cx.read(|cx| cx.windows());
        assert_eq!(
            windows.len(),
            2,
            "the saved two-window session must restore both windows",
        );
        assert_eq!(windows[0], first_window);
        assert_eq!(
            cx.read(|cx| cx.global::<SecondWindowStoreProbe>().reads),
            1,
            "the second restored window must have triggered the first read of store/tour.json",
        );
        assert_eq!(fs::read(paths.state_file()).unwrap(), newer_state);
        assert_eq!(fs::read(&store_file).unwrap(), newer_store);
        assert_eq!(
            trace.toast_shows(),
            vec![Some("warning".to_owned())],
            "newer files at startup and during the second restored window must still show one toast in total",
        );
        assert!(
            first_visual.update(|window, cx| yard_shell::has_toast(window, cx)),
            "the first window must show the warning toast",
        );
        let mut second_visual = VisualTestContext::from_window(windows[1], &cx);
        assert!(
            !second_visual.update(|window, cx| yard_shell::has_toast(window, cx)),
            "only the first window may show the toast",
        );
        assert!(lines.iter().any(|line| line == ENGLISH_TOAST_TEXT));
        assert!(lines.iter().any(|line| line == ENGLISH_ACTION_LABEL));
    });
}

#[test]
fn corrupt_file_alone_shows_no_toast() {
    let _guard = lock();
    let trace = ToastTrace::default();

    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();

        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        write_settings(&paths, "en");
        let corrupt = b"not valid json state";
        write_bytes(&paths.state_file(), corrupt);

        let (_cx, _recorder, _window, mut visual, _lines) = boot_and_draw(&paths);

        let mut backup = paths.state_file().into_os_string();
        backup.push(".corrupt.bak");
        assert_eq!(
            fs::read(PathBuf::from(backup)).unwrap(),
            corrupt,
            "corrupt state.json must be moved aside to state.json.corrupt.bak",
        );
        assert!(
            trace.toast_shows().is_empty(),
            "a corrupt file alone must not show a toast, got: {:?}",
            trace.toast_shows(),
        );
        assert!(
            !visual.update(|window, cx| yard_shell::has_toast(window, cx)),
            "first window must not show a toast for a corrupt file alone",
        );
        assert!(visual.debug_bounds("TOAST").is_none());
    });
}

#[test]
fn no_saved_files_show_no_toast() {
    let _guard = lock();
    let trace = ToastTrace::default();

    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();

        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        write_settings(&paths, "en");

        let (_cx, _recorder, _window, mut visual, _lines) = boot_and_draw(&paths);

        assert!(
            trace.toast_shows().is_empty(),
            "no saved files must not show a toast, got: {:?}",
            trace.toast_shows(),
        );
        assert!(
            !visual.update(|window, cx| yard_shell::has_toast(window, cx)),
            "first window must not show a toast when no saved files exist",
        );
        assert!(visual.debug_bounds("TOAST").is_none());
    });
}
