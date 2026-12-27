// The check and the install run only on macOS until the release-updates slice.
#![cfg(target_os = "macos")]

use gpui::{
    AnyWindowHandle, Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId, LineLayout,
    NoopTextSystem, Pixels, PlatformTextSystem, RenderGlyphParams, Result, Size, TestAppContext,
    TestDispatcher, TextRenderingMode, WindowHandle, WindowOptions, px, size,
};
use http_client::{AsyncBody, FakeHttpClient, Response};
use serde_json::{Map, Value, json};
use sha2::{Digest as _, Sha256};
use std::{
    borrow::Cow,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_product::Product;
use yard_settings::WriteOutcome;
use yard_shell::{Extension, Shell};

const NAME: &str = "yard-check";
const CURRENT_VERSION: &str = "0.1.0";
const NEXT_VERSION: &str = "0.2.0";
const IDENTIFIER: &str = "vn.risotech.yard";
const URL: &str = "http://127.0.0.1:8765/latest.json";
const ZIP_URL: &str = "https://releases.example.com/download/yard-check-0.2.0.zip";
const DUMMY_SHA256: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const FIRST_CHECK: Duration = Duration::from_secs(5);
const INSIDE_BUNDLE_LOCALE: &str = "YARD_UPDATE_I18N_BUNDLE_LOCALE";

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-update-i18n-{}-{}-{nanos:x}",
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

    fn vi_for_en(&self, en_text: &str) -> Vec<String> {
        let matches: Vec<String> = self
            .en
            .iter()
            .filter(|(_, value)| value.as_str() == Some(en_text))
            .map(|(key, _)| {
                let vi = self
                    .vi
                    .get(key)
                    .and_then(Value::as_str)
                    .unwrap_or_else(|| panic!("vi.json missing {key:?}"))
                    .to_owned();
                assert_ne!(
                    vi, en_text,
                    "yard_update.{key} must translate {en_text:?} into Vietnamese"
                );
                vi
            })
            .collect();
        assert!(
            !matches.is_empty(),
            "yard_update/locales/en.json must define a key for {en_text:?}"
        );
        matches
    }

    fn vi_for_name_version_template(
        &self,
        name: &str,
        version: &str,
        expected_en: &str,
    ) -> Vec<String> {
        let matches: Vec<String> = self
            .en
            .iter()
            .filter_map(|(key, value)| {
                let en_template = value.as_str()?;
                let rendered_en = en_template
                    .replace("{name}", name)
                    .replace("{version}", version);
                (rendered_en == expected_en).then(|| {
                    let vi_template = self
                        .vi
                        .get(key)
                        .and_then(Value::as_str)
                        .unwrap_or_else(|| panic!("vi.json missing {key:?}"));
                    let rendered_vi = vi_template
                        .replace("{name}", name)
                        .replace("{version}", version);
                    assert_ne!(
                        rendered_vi, expected_en,
                        "yard_update.{key} must translate {expected_en:?} into Vietnamese"
                    );
                    assert!(
                        rendered_vi.contains(name) && rendered_vi.contains(version),
                        "yard_update.{key} Vietnamese translation must interpolate name and version: {rendered_vi:?}"
                    );
                    rendered_vi
                })
            })
            .collect();
        assert!(
            !matches.is_empty(),
            "yard_update/locales/en.json must define a template producing {expected_en:?}"
        );
        matches
    }
}

fn product() -> Product {
    Product::new(NAME, CURRENT_VERSION, IDENTIFIER)
}

fn release_json(version: &str, sha256: &str) -> String {
    format!("{{\"version\":\"{version}\",\"url\":\"{ZIP_URL}\",\"sha256\":\"{sha256}\"}}")
}

fn open_app_in_locale(
    locale: &str,
) -> (
    TestAppContext,
    RecordingTextSystem,
    TempDir,
    Extension,
    WindowHandle<Shell>,
) {
    let recorder = RecordingTextSystem::default();
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(recorder.clone()),
    );
    let dir = TempDir::new();
    let settings_path = dir.path().join("settings.json");
    fs::write(&settings_path, "{}\n").unwrap();

    let extension = cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings_path);
        yard_i18n::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, None);
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        Extension::new(cx, "update").unwrap()
    });
    let task = cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!(locale)));
    let outcome = {
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let out = slot.clone();
        cx.update(|cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(task.await);
            })
            .detach();
        });
        cx.run_until_parked();
        slot.borrow_mut().take().expect("task did not complete")
    };
    assert_eq!(outcome, WriteOutcome::Written);

    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(WindowOptions::default(), yard_shell::new_shell));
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
    cx.simulate_window_resize(window.into(), size(px(800.), px(600.)));
    (cx, recorder, dir, extension, window)
}

fn draw(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}

fn has_toast(window: WindowHandle<Shell>, cx: &mut TestAppContext) -> bool {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| yard_shell::has_toast(window, cx))
        .unwrap()
}

fn advance(cx: &mut TestAppContext, duration: Duration) {
    cx.run_until_parked();
    cx.executor().advance_clock(duration);
    cx.run_until_parked();
}

fn wait_until(
    cx: &mut TestAppContext,
    mut condition: impl FnMut(&mut TestAppContext) -> bool,
) -> bool {
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_secs(30) {
        cx.run_until_parked();
        if condition(cx) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

#[test]
fn available_toast_shows_name_and_version_in_english_and_vietnamese() {
    let catalogs = CatalogPair::load();
    let en_expected = format!("{NAME} {NEXT_VERSION} is available");
    let vi_expected = catalogs.vi_for_name_version_template(NAME, NEXT_VERSION, &en_expected);

    for locale in ["en", "vi"] {
        let (mut cx, recorder, _dir, extension, window) = open_app_in_locale(locale);
        let body = release_json(NEXT_VERSION, DUMMY_SHA256);
        let client: Arc<dyn http_client::HttpClient> = FakeHttpClient::create(move |_| {
            let body = body.clone();
            async move {
                Ok(Response::builder()
                    .status(200)
                    .body(AsyncBody::from(body))
                    .unwrap())
            }
        });
        cx.update(move |cx| yard_update::start(cx, &extension, product(), URL, client));
        cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), locale));
        advance(&mut cx, FIRST_CHECK);
        assert!(
            has_toast(window, &mut cx),
            "available toast must appear in {locale:?}"
        );

        recorder.clear(&cx);
        draw(window, &mut cx);
        let lines = recorder.snapshot();
        if locale == "en" {
            assert!(
                lines.contains(&en_expected),
                "available toast in en must show {en_expected:?}, got {lines:?}"
            );
            assert!(
                vi_expected.iter().all(|vi| !lines.contains(vi)),
                "available toast in en must not show Vietnamese text, got {lines:?}"
            );
        } else {
            assert!(
                vi_expected.iter().any(|vi| lines.contains(vi)),
                "available toast in vi must show one of {vi_expected:?}, got {lines:?}"
            );
            assert!(
                !lines.contains(&en_expected),
                "available toast in vi must not show English text {en_expected:?}, got {lines:?}"
            );
        }
    }
}

fn info_plist(identifier: &str, version: &str, executable: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
         \t<key>CFBundleIdentifier</key>\n\
         \t<string>{identifier}</string>\n\
         \t<key>CFBundleShortVersionString</key>\n\
         \t<string>{version}</string>\n\
         \t<key>CFBundleExecutable</key>\n\
         \t<string>{executable}</string>\n\
         </dict>\n\
         </plist>\n"
    )
}

fn run_command(command: &mut Command) {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{command:?} failed ({}): {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
}

fn release_zip(folder: &Path, identifier: &str, version: &str) -> (Vec<u8>, String) {
    let source = folder.join("source");
    let app = source.join(format!("{NAME}.app"));
    let macos = app.join("Contents/MacOS");
    fs::create_dir_all(&macos).unwrap();
    fs::write(
        app.join("Contents/Info.plist"),
        info_plist(identifier, version, NAME),
    )
    .unwrap();
    let executable = macos.join(NAME);
    fs::write(&executable, format!("#!/bin/sh\necho {version}\n")).unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();
    run_command(
        Command::new("codesign")
            .args(["--force", "--deep", "--sign", "-"])
            .arg(&app),
    );
    let archive = folder.join(format!("{NAME}-{version}.zip"));
    run_command(
        Command::new("/usr/bin/ditto")
            .args(["-c", "-k", "--keepParent"])
            .arg(&app)
            .arg(&archive),
    );
    let bytes = fs::read(&archive).unwrap();
    let sha256 = Sha256::digest(&bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    (bytes, sha256)
}

#[test]
fn installed_toast_shows_name_version_and_restart_in_english_and_vietnamese() {
    for locale in ["en", "vi"] {
        let temp = tempfile::tempdir().unwrap();
        let app = temp.path().join(format!("{NAME}.app"));
        let macos = app.join("Contents/MacOS");
        fs::create_dir_all(&macos).unwrap();
        fs::write(
            app.join("Contents/Info.plist"),
            info_plist(IDENTIFIER, CURRENT_VERSION, NAME),
        )
        .unwrap();
        let executable = macos.join(NAME);
        fs::copy(std::env::current_exe().unwrap(), &executable).unwrap();
        run_command(
            Command::new("codesign")
                .args(["--force", "--deep", "--sign", "-"])
                .arg(&app),
        );
        let status = Command::new(&executable)
            .args([
                "--exact",
                "inside_bundle_installed_toast_matches_locale",
                "--nocapture",
            ])
            .env(INSIDE_BUNDLE_LOCALE, locale)
            .status()
            .unwrap();
        assert!(
            status.success(),
            "installed toast test in bundle failed for locale {locale:?}: {status}"
        );
    }
}

#[test]
fn inside_bundle_installed_toast_matches_locale() {
    let Ok(locale) = std::env::var(INSIDE_BUNDLE_LOCALE) else {
        return;
    };
    let catalogs = CatalogPair::load();
    let en_installed = format!("{NAME} {NEXT_VERSION} is installed");
    let vi_installed = catalogs.vi_for_name_version_template(NAME, NEXT_VERSION, &en_installed);
    let vi_restart = catalogs.vi_for_en("Restart");

    let (mut cx, recorder, _dir, extension, window) = open_app_in_locale(&locale);
    let _bundle = yard_update::running_bundle().expect("running inside fake .app bundle");
    let release_dir = tempfile::tempdir().unwrap();
    let (zip, sha256) = release_zip(release_dir.path(), IDENTIFIER, NEXT_VERSION);
    let release_body = release_json(NEXT_VERSION, &sha256);

    let client: Arc<dyn http_client::HttpClient> = FakeHttpClient::create(move |request| {
        let uri = request.uri().to_string();
        let body = if uri == URL {
            release_body.as_bytes().to_vec()
        } else {
            zip.clone()
        };
        async move {
            Ok(Response::builder()
                .status(200)
                .body(AsyncBody::from(body))
                .unwrap())
        }
    });

    cx.update(move |cx| yard_update::start(cx, &extension, product(), URL, client));
    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), locale.as_str()));
    advance(&mut cx, FIRST_CHECK);
    assert!(
        wait_until(&mut cx, |cx| has_toast(window, cx)),
        "installed toast must appear in {locale:?}"
    );

    recorder.clear(&cx);
    draw(window, &mut cx);
    let lines = recorder.snapshot();
    if locale == "en" {
        assert!(
            lines.contains(&en_installed),
            "installed toast in en must show {en_installed:?}, got {lines:?}"
        );
        assert!(
            lines.iter().any(|line| line == "Restart"),
            "installed toast in en must show Restart button, got {lines:?}"
        );
        assert!(
            vi_installed.iter().all(|vi| !lines.contains(vi)),
            "installed toast in en must not show Vietnamese text, got {lines:?}"
        );
    } else {
        assert!(
            vi_installed.iter().any(|vi| lines.contains(vi)),
            "installed toast in vi must show one of {vi_installed:?}, got {lines:?}"
        );
        assert!(
            vi_restart.iter().any(|vi| lines.contains(vi)),
            "installed toast in vi must show Vietnamese Restart button ({vi_restart:?}), got {lines:?}"
        );
        assert!(
            !lines.contains(&en_installed),
            "installed toast in vi must not show English text {en_installed:?}, got {lines:?}"
        );
        assert!(
            !lines.iter().any(|line| line == "Restart"),
            "installed toast in vi must not show English Restart button, got {lines:?}"
        );
    }
}
