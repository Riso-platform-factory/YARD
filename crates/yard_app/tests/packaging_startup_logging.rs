//! Logging and privacy acceptance tests for packaging startup.
//!
//! Seams required in `yard_app` (same seams as `packaging_startup.rs`, plus
//! startup logging):
//! - `Application::packaging: &'static str`, `yard_app::Packaging`, and
//!   `yard_app::set_package_identity_probe`.
//! - Inside `app-init` (which stays an `INFO` span with no fields), startup emits
//!   a `DEBUG` or `INFO` event with target starting with `"yard_app"` carrying
//!   ONLY the structured fields `packaged` (`true` | `false`) and `updates`
//!   (`"off"` | `"feed"`) (plus `message`), and NO path, package full name, or
//!   URL:
//!   - `packaged=true, updates="off"` whenever `packaging.is_packaged()` is true
//!     (marker only, identity only, or both), even with `update_url` configured.
//!   - `packaged=false, updates="feed"` when unpackaged, `update_url` is non-empty,
//!     and `UpdateSettings::automatic` is `true`.
//!   - `packaged=false, updates="off"` when unpackaged and either `update_url` is
//!     empty or `UpdateSettings::automatic` is `false`.
//! - When packaged: no `update-check` span opens; `"app identity set"` is not
//!   logged; when `backends.autostart_backend` is `None`, `"set the system
//!   autostart backend"` is not logged (whereas unpackaged logs it); no `ERROR`
//!   in either tracing or diagnostic logs; planted URL/token never appears.

use futures::FutureExt;
use gpui::{App, Global, Menu, TestAppContext};
use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_app::{Application, Backends, Init, OpenUrls, set_package_identity_probe};
use yard_log_capture::{Trace, TraceGroup, TraceLine};
use yard_paths::Paths;
use yard_product::Product;
use yard_shell::{AutostartError, AutostartStatus, Extension, SecretStore, TrayBackend};

yard_log_capture::install_before_main!();

const FIRST_UPDATE_CHECK: Duration = Duration::from_secs(5);
const NEXT_UPDATE_CHECK: Duration = Duration::from_secs(24 * 60 * 60);
const PLANTED_FEED_HOST: &str = "planted-feed-8841.example.invalid";
const PLANTED_FEED_TOKEN: &str = "secret-feed-token-8841";
const PLANTED_FEED_URL: &str =
    "https://planted-feed-8841.example.invalid/secret-feed-token-8841/latest.json";

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-app-pkg-log-{}-{}-{nanos:x}",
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

fn test_app(packaging: &'static str, update_url: &'static str) -> Application {
    Application {
        product: Product {
            name: "North Star",
            version: "1.0.0",
            identifier: "test.yard.msixlog",
        },
        url_scheme: "northstar",
        update_url,
        packaging,
        window_icon: None,
        bars: yard_app::Bars::default(),
        window: Default::default(),
    }
}

fn empty_menus(_: &Product, _: &App) -> Vec<Menu> {
    Vec::new()
}

#[derive(Clone)]
struct CapturedExtension(Extension);

impl Global for CapturedExtension {}

fn capture_extension(cx: &mut App, extension: &Extension) {
    cx.set_global(CapturedExtension(extension.clone()));
}

fn find_app_init(spans: &[TraceGroup]) -> &TraceGroup {
    let matches: Vec<&TraceGroup> = spans
        .iter()
        .filter(|span| span.name == "app-init" && span.target.starts_with("yard_app"))
        .collect();
    assert_eq!(
        matches.len(),
        1,
        "expected exactly one yard_app `app-init` span: {spans:#?}"
    );
    let span = matches[0];
    assert_eq!(span.level, tracing::Level::INFO);
    assert!(span.parent.is_none(), "`app-init` must be top-level");
    assert!(
        span.fields.is_empty(),
        "`app-init` span must stay fieldless: {:?}",
        span.fields
    );
    span
}

fn assert_packaging_event(
    label: &str,
    app_init_id: u64,
    events: &[TraceLine],
    expected_packaged: bool,
    expected_updates: &str,
    temp_root: &Path,
) {
    let matches: Vec<&TraceLine> = events
        .iter()
        .filter(|event| {
            event.group == Some(app_init_id)
                && event.target.starts_with("yard_app")
                && event.fields.contains_key("packaged")
                && event.fields.contains_key("updates")
        })
        .collect();
    assert_eq!(
        matches.len(),
        1,
        "{label}: expected exactly one startup packaging/updates event inside `app-init`, got {matches:#?}\nall app-init events: {:#?}",
        events
            .iter()
            .filter(|e| e.group == Some(app_init_id))
            .collect::<Vec<_>>()
    );
    let event = matches[0];
    assert!(
        matches!(event.level, tracing::Level::DEBUG | tracing::Level::INFO),
        "{label}: packaging/updates event must be DEBUG or INFO, got {:?}",
        event.level
    );
    let keys: Vec<&str> = event.fields.keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        ["packaged", "updates"],
        "{label}: startup packaging event must carry ONLY `packaged` and `updates` fields: {event:#?}"
    );
    assert_eq!(
        event.fields.get("packaged").map(String::as_str),
        Some(if expected_packaged { "true" } else { "false" }),
        "{label}: {event:#?}"
    );
    assert_eq!(
        event.fields.get("updates").map(String::as_str),
        Some(expected_updates),
        "{label}: {event:#?}"
    );

    let temp_str = temp_root.display().to_string();
    for text in
        std::iter::once(event.message.as_str()).chain(event.fields.values().map(String::as_str))
    {
        for forbidden in [
            temp_str.as_str(),
            PLANTED_FEED_URL,
            PLANTED_FEED_HOST,
            PLANTED_FEED_TOKEN,
            "http://",
            "https://",
            "/",
            "\\",
        ] {
            assert!(
                !text.contains(forbidden),
                "{label}: packaging event leaked {forbidden:?} in {event:#?}"
            );
        }
    }
}

fn assert_no_errors_or_planted_url(label: &str, trace: &Trace) {
    let events = trace.lines();
    let trace_errors: Vec<_> = events
        .iter()
        .filter(|event| event.level == tracing::Level::ERROR)
        .collect();
    assert!(
        trace_errors.is_empty(),
        "{label}: unexpected tracing ERRORs: {trace_errors:#?}"
    );
    let diag_errors: Vec<_> = trace
        .records()
        .into_iter()
        .filter(|record| {
            record.target.starts_with("yard")
                && matches!(record.level, log::Level::Error | log::Level::Warn)
        })
        .collect();
    assert!(
        diag_errors.is_empty(),
        "{label}: unexpected diagnostic WARN/ERRORs: {diag_errors:#?}"
    );
    trace.assert_absent(
        &[PLANTED_FEED_URL, PLANTED_FEED_HOST, PLANTED_FEED_TOKEN],
        label,
    );
}

#[gpui::test]
fn packaged_startup_logs_packaged_true_updates_off_and_redacts_url(cx: &mut TestAppContext) {
    let extensions: &[(&'static str, Init)] = &[("probe", capture_extension)];

    for (label, marker, identity) in [
        ("marker-only", "msix", false),
        ("identity-only", "", true),
        ("marker-and-identity", "msix", true),
    ] {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        fs::create_dir_all(paths.settings_file().parent().unwrap()).unwrap();
        fs::write(paths.settings_file(), r#"{"updates":{"automatic":true}}"#).unwrap();

        let app_cx = cx.new_app();
        yard_log_capture::capture_logs(|trace| {
            app_cx.update(|cx| {
                set_package_identity_probe(cx, move || identity);
                yard_app::init_with_backends(
                    cx,
                    test_app(marker, PLANTED_FEED_URL),
                    &paths,
                    extensions,
                    empty_menus,
                    &RefCell::new(OpenUrls::default()),
                    Backends {
                        secret_store: Some(SecretStore::memory()),
                        tray_backend: Some(TrayBackend::memory()),
                        autostart_backend: None,
                    },
                );
            });
            app_cx.run_until_parked();
            app_cx.executor().advance_clock(FIRST_UPDATE_CHECK);
            app_cx.run_until_parked();
            app_cx.executor().advance_clock(NEXT_UPDATE_CHECK);
            app_cx.run_until_parked();

            // Exercise packaged autostart refusal under tracing + diagnostics too:
            // must log no WARN or ERROR.
            let read_task =
                app_cx.read(|cx| cx.global::<CapturedExtension>().0.launch_at_login(cx));
            app_cx.run_until_parked();
            assert_eq!(
                read_task.now_or_never(),
                Some(Ok(AutostartStatus::NotSupported))
            );
            let set_task = app_cx.read(|cx| {
                cx.global::<CapturedExtension>()
                    .0
                    .set_launch_at_login(true, cx)
            });
            app_cx.run_until_parked();
            assert_eq!(
                set_task.now_or_never(),
                Some(Err(AutostartError::NotSupported))
            );
            app_cx.quit();
            app_cx.run_until_parked();

            let spans = trace.groups();
            let events = trace.lines();
            let app_init = find_app_init(&spans);
            assert_packaging_event(label, app_init.id, &events, true, "off", temp.path());
            assert_no_errors_or_planted_url(label, trace);

            assert!(
                !spans.iter().any(|span| span.name == "update-check"),
                "{label}: packaged startup must never open `update-check`: {spans:#?}"
            );
            assert!(
                !events
                    .iter()
                    .any(|e| e.target.starts_with("yard_app") && e.message == "app identity set"),
                "{label}: packaged startup must not log `app identity set`: {events:#?}"
            );
            assert!(
                !events.iter().any(|e| {
                    e.target.starts_with("yard_app")
                        && e.message == "set the system autostart backend"
                }),
                "{label}: packaged startup must not install or log the system autostart backend: {events:#?}"
            );
        });
    }
}

#[gpui::test]
fn unpackaged_startup_logs_packaged_false_and_feed_or_off(cx: &mut TestAppContext) {
    // 1. Unpackaged with update_url configured and automatic=true -> packaged=false, updates=feed.
    {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        fs::create_dir_all(paths.settings_file().parent().unwrap()).unwrap();
        fs::write(paths.settings_file(), r#"{"updates":{"automatic":true}}"#).unwrap();

        let app_cx = cx.new_app();
        yard_log_capture::capture_logs(|trace| {
            app_cx.update(|cx| {
                set_package_identity_probe(cx, || false);
                yard_app::init_with_backends(
                    cx,
                    test_app("", PLANTED_FEED_URL),
                    &paths,
                    &[],
                    empty_menus,
                    &RefCell::new(OpenUrls::default()),
                    Backends {
                        secret_store: Some(SecretStore::memory()),
                        tray_backend: Some(TrayBackend::memory()),
                        autostart_backend: None,
                    },
                );
            });
            app_cx.run_until_parked();
            app_cx.quit();
            app_cx.run_until_parked();

            let spans = trace.groups();
            let events = trace.lines();
            let app_init = find_app_init(&spans);
            assert_packaging_event(
                "unpackaged-feed",
                app_init.id,
                &events,
                false,
                "feed",
                temp.path(),
            );
            assert_no_errors_or_planted_url("unpackaged-feed", trace);
            assert!(
                events.iter().any(|e| {
                    e.group == Some(app_init.id)
                        && e.target.starts_with("yard_app")
                        && e.message == "set the system autostart backend"
                }),
                "unpackaged startup with autostart_backend=None must install the system autostart backend"
            );
            #[cfg(not(target_os = "macos"))]
            assert!(
                spans.iter().any(|span| span.name == "update-check"),
                "unpackaged startup with feed URL on non-macOS must reach yard_update::start (`update-check`): {spans:#?}"
            );
        });
    }

    // 2. Unpackaged with empty update_url -> packaged=false, updates=off.
    {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let app_cx = cx.new_app();
        yard_log_capture::capture_logs(|trace| {
            app_cx.update(|cx| {
                set_package_identity_probe(cx, || false);
                yard_app::init_with_backends(
                    cx,
                    test_app("", ""),
                    &paths,
                    &[],
                    empty_menus,
                    &RefCell::new(OpenUrls::default()),
                    Backends {
                        secret_store: Some(SecretStore::memory()),
                        tray_backend: Some(TrayBackend::memory()),
                        autostart_backend: Some(yard_shell::AutostartBackend::memory()),
                    },
                );
            });
            app_cx.run_until_parked();
            app_cx.quit();
            app_cx.run_until_parked();

            let spans = trace.groups();
            let events = trace.lines();
            let app_init = find_app_init(&spans);
            assert_packaging_event(
                "unpackaged-no-url",
                app_init.id,
                &events,
                false,
                "off",
                temp.path(),
            );
            assert_no_errors_or_planted_url("unpackaged-no-url", trace);
            assert!(!spans.iter().any(|span| span.name == "update-check"));
        });
    }

    // 3. Unpackaged with update_url set but updates.automatic=false -> packaged=false, updates=off.
    {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        fs::create_dir_all(paths.settings_file().parent().unwrap()).unwrap();
        fs::write(paths.settings_file(), r#"{"updates":{"automatic":false}}"#).unwrap();

        let app_cx = cx.new_app();
        yard_log_capture::capture_logs(|trace| {
            app_cx.update(|cx| {
                set_package_identity_probe(cx, || false);
                yard_app::init_with_backends(
                    cx,
                    test_app("", PLANTED_FEED_URL),
                    &paths,
                    &[],
                    empty_menus,
                    &RefCell::new(OpenUrls::default()),
                    Backends {
                        secret_store: Some(SecretStore::memory()),
                        tray_backend: Some(TrayBackend::memory()),
                        autostart_backend: Some(yard_shell::AutostartBackend::memory()),
                    },
                );
            });
            app_cx.run_until_parked();
            app_cx.executor().advance_clock(FIRST_UPDATE_CHECK);
            app_cx.run_until_parked();
            app_cx.quit();
            app_cx.run_until_parked();

            let spans = trace.groups();
            let events = trace.lines();
            let app_init = find_app_init(&spans);
            assert_packaging_event(
                "unpackaged-automatic-false",
                app_init.id,
                &events,
                false,
                "off",
                temp.path(),
            );
            assert_no_errors_or_planted_url("unpackaged-automatic-false", trace);
            assert!(!spans.iter().any(|span| span.name == "update-check"));
        });
    }
}
