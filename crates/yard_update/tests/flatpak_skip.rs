//! Acceptance test for `linux-flatpak` part B (YARD #39) in `yard_update`:
//! when the Flatpak sandbox marker (`/.flatpak-info` in production, injected
//! here via a path seam) exists, the update check stops early on any host
//! without making any HTTP request and logs a `DEBUG` line inside
//! `update-check{current}` stating that the check was skipped for Flatpak,
//! with no path (and no file contents) in any span or event line.
//!
//! Seams required by this test:
//! - In `yard_update` (available on every OS, without `#[cfg(feature = "dev")]`):
//!   - `yard_update::start_with_flatpak_marker(cx: &mut gpui::App, extension: &yard_shell::Extension, product: yard_product::Product, url: &str, client: std::sync::Arc<dyn http_client::HttpClient>, flatpak_marker: &std::path::Path)`
//!   - `yard_update::start(...)` delegates to `start_with_flatpak_marker` with
//!     `Path::new("/.flatpak-info")`.
//!
//! Alone in its binary: it captures `tracing` output with a scoped subscriber,
//! so no other test reaches the same callsites in parallel.

use gpui::TestAppContext;
use http_client::{AsyncBody, FakeHttpClient, Response};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_product::Product;
use yard_shell::Extension;

const URL: &str = "http://127.0.0.1:8765/latest.json";
const FIRST_CHECK: Duration = Duration::from_secs(5);
const NEXT_CHECK: Duration = Duration::from_secs(24 * 60 * 60);
const SHA256: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

const PLANTED_DIR: &str = "planted_flatpak_dir_7319";
const PLANTED_MARKER_FILE: &str = "planted_flatpak_marker_4821";
const PLANTED_MARKER_CONTENT_TOKEN: &str = "PLANTED_FLATPAK_INFO_SECRET_9941";

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-update-flatpak-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
struct Captured {
    spans: BTreeMap<u64, String>,
    entered: Vec<u64>,
    lines: Vec<(String, tracing::Level, String)>,
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Captured>>);

#[derive(Default)]
struct Fields(String);

impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        use std::fmt::Write;
        write!(self.0, " {}={value:?}", field.name()).unwrap();
    }
}

impl tracing::Subscriber for Trace {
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
        let mut captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let id = captured.spans.len() as u64 + 1;
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        captured
            .spans
            .insert(id, format!("{}{}", attributes.metadata().name(), fields.0));
        tracing::span::Id::from_u64(id)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        if !event.metadata().target().starts_with("yard_update") {
            return;
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        let mut captured = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let stack = if captured.entered.is_empty() {
            "none".to_owned()
        } else {
            captured
                .entered
                .iter()
                .map(|id| captured.spans[id].as_str())
                .collect::<Vec<_>>()
                .join(" > ")
        };
        captured
            .lines
            .push((stack, *event.metadata().level(), fields.0));
    }
    fn enter(&self, id: &tracing::span::Id) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entered
            .push(id.into_u64());
    }
    fn exit(&self, id: &tracing::span::Id) {
        assert_eq!(
            self.0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .entered
                .pop(),
            Some(id.into_u64())
        );
    }
}

fn advance(app: &mut TestAppContext, duration: Duration) {
    app.run_until_parked();
    app.executor().advance_clock(duration);
    app.run_until_parked();
}

fn fake_client(requests: Arc<Mutex<usize>>) -> Arc<dyn http_client::HttpClient> {
    let body = format!(
        "{{\"version\":\"0.2.0\",\"url\":\"https://releases.example.com/yard-check-0.2.0.tar.gz\",\"sha256\":\"{SHA256}\"}}"
    );
    FakeHttpClient::create(move |_| {
        *requests.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        let body = body.clone();
        async move {
            Ok(Response::builder()
                .status(200)
                .body(AsyncBody::from(body))
                .unwrap())
        }
    })
}

#[gpui::test]
fn flatpak_marker_skips_update_check_without_requests_and_logs_debug_without_path(
    cx: &mut TestAppContext,
) {
    let temp = TempDir::new();
    let marker_dir = temp.path().join(PLANTED_DIR);
    std::fs::create_dir_all(&marker_dir).unwrap();
    let marker_path = marker_dir.join(PLANTED_MARKER_FILE);
    std::fs::write(
        &marker_path,
        format!("[Application]\nname=org.yardtest.{PLANTED_MARKER_CONTENT_TOKEN}\n"),
    )
    .unwrap();
    let marker_path_str = marker_path.display().to_string();
    let temp_root_str = temp.path().display().to_string();

    // 1. Marker exists -> update check stops early, 0 HTTP requests, DEBUG line
    //    inside `update-check{current=0.1.0}` mentioning Flatpak skip, no path.
    let skip_trace = Trace::default();
    let skip_requests = Arc::new(Mutex::new(0usize));
    tracing::subscriber::with_default(skip_trace.clone(), || {
        let mut app = cx.new_app();
        app.update(yard_ui::init);
        let extension = app.update(|cx| {
            yard_shell::bind_default_keys(cx);
            Extension::new(cx, "update").unwrap()
        });
        let client = fake_client(skip_requests.clone());
        let product = Product::new("yard-check", "0.1.0", "vn.risotech.yard");
        let marker = marker_path.clone();
        app.update(move |cx| {
            yard_update::start_with_flatpak_marker(cx, &extension, product, URL, client, &marker);
        });
        advance(&mut app, FIRST_CHECK);
        advance(&mut app, NEXT_CHECK);
        advance(&mut app, NEXT_CHECK);
    });

    assert_eq!(
        *skip_requests.lock().unwrap(),
        0,
        "when the Flatpak marker exists, zero HTTP requests may be made"
    );

    let captured = skip_trace.0.lock().unwrap();
    assert!(captured.entered.is_empty(), "every span must be closed");
    assert!(
        captured
            .spans
            .values()
            .any(|s| s.replace('"', "").starts_with("update-check") && s.contains("0.1.0")),
        "expected an update-check span with current=0.1.0, saw: {:?}",
        captured.spans
    );
    assert!(
        captured
            .lines
            .iter()
            .all(|(_, level, _)| !matches!(*level, tracing::Level::WARN | tracing::Level::ERROR)),
        "Flatpak skip must not log WARN or ERROR: {:?}",
        captured.lines
    );

    let has_flatpak_skip_debug = captured.lines.iter().any(|(stack, level, fields)| {
        let stack_clean = stack.replace('"', "");
        let lower = fields.to_ascii_lowercase();
        *level == tracing::Level::DEBUG
            && stack_clean.contains("update-check")
            && stack_clean.contains("current=0.1.0")
            && lower.contains("flatpak")
            && lower.contains("skip")
    });
    assert!(
        has_flatpak_skip_debug,
        "expected a DEBUG line inside update-check{{current=0.1.0}} saying the check was skipped \
         for Flatpak; saw: {:?}",
        captured.lines
    );

    // Neither spans nor events may contain any path or marker file contents.
    let all_texts = captured
        .spans
        .values()
        .cloned()
        .chain(captured.lines.iter().map(|(_, _, fields)| fields.clone()));
    for text in all_texts {
        for forbidden in [
            marker_path_str.as_str(),
            temp_root_str.as_str(),
            PLANTED_DIR,
            PLANTED_MARKER_FILE,
            PLANTED_MARKER_CONTENT_TOKEN,
            "/.flatpak-info",
            ".flatpak-info",
            "/",
            "\\",
        ] {
            assert!(
                !text.contains(forbidden),
                "Flatpak updater log must not contain path/content token {forbidden:?}: {text:?}"
            );
        }
    }
    drop(captured);

    // 2. Marker does NOT exist -> normal platform behaviour resumes (proves the
    //    marker check is what suppressed the request in case 1).
    let missing_marker = temp.path().join("does-not-exist-flatpak-marker");
    let absent_trace = Trace::default();
    let absent_requests = Arc::new(Mutex::new(0usize));
    tracing::subscriber::with_default(absent_trace.clone(), || {
        let mut app = cx.new_app();
        app.update(yard_ui::init);
        let extension = app.update(|cx| {
            yard_shell::bind_default_keys(cx);
            Extension::new(cx, "update").unwrap()
        });
        let client = fake_client(absent_requests.clone());
        let product = Product::new("yard-check", "0.1.0", "vn.risotech.yard");
        let marker = missing_marker.clone();
        app.update(move |cx| {
            yard_update::start_with_flatpak_marker(cx, &extension, product, URL, client, &marker);
        });
        advance(&mut app, FIRST_CHECK);
    });

    #[cfg(target_os = "macos")]
    assert_eq!(
        *absent_requests.lock().unwrap(),
        1,
        "without the Flatpak marker on macOS, the update check must run and make its request"
    );

    #[cfg(not(target_os = "macos"))]
    {
        assert_eq!(
            *absent_requests.lock().unwrap(),
            0,
            "without the Flatpak marker on non-macOS, existing platform behaviour makes no request"
        );
        let absent = absent_trace.0.lock().unwrap();
        assert!(
            !absent
                .lines
                .iter()
                .any(|(_, _, fields)| fields.to_ascii_lowercase().contains("flatpak")),
            "without the Flatpak marker, the log must not claim Flatpak skip: {:?}",
            absent.lines
        );
    }

    assert!(
        absent_trace.0.lock().unwrap().entered.is_empty(),
        "every span must be closed"
    );
}
