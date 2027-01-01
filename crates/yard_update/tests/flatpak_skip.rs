//! When the Flatpak sandbox marker (`/.flatpak-info` in production, injected
//! here via a path seam) exists, the update check stops early on any host
//! without making any HTTP request and logs a `DEBUG` line inside
//! `update-check{current}` stating that the check was skipped for Flatpak,
//! with no path (and no file contents) in any span or event line.

yard_log_capture::install_before_main!();

use gpui::TestAppContext;
use http_client::{AsyncBody, FakeHttpClient, Response};
use std::{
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

    let skip_requests = Arc::new(Mutex::new(0usize));
    yard_log_capture::capture_trace(|trace| {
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

        assert_eq!(
            *skip_requests.lock().unwrap(),
            0,
            "when the Flatpak marker exists, zero HTTP requests may be made"
        );

        let groups = trace.groups();
        let update_groups: Vec<_> = groups
            .iter()
            .filter(|group| {
                group.target.starts_with("yard_update")
                    && group.name == "update-check"
                    && group.fields.get("current").map(String::as_str) == Some("0.1.0")
            })
            .collect();
        assert!(
            !update_groups.is_empty(),
            "expected an update-check span with current=0.1.0, saw: {groups:?}"
        );
        let lines: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|line| line.target.starts_with("yard_update"))
            .collect();
        assert!(
            lines
                .iter()
                .all(|line| !matches!(line.level, tracing::Level::WARN | tracing::Level::ERROR)),
            "Flatpak skip must not log WARN or ERROR: {lines:?}"
        );

        let has_flatpak_skip_debug = lines.iter().any(|line| {
            let lower = line.message.to_ascii_lowercase();
            line.level == tracing::Level::DEBUG
                && update_groups.iter().any(|g| line.group == Some(g.id))
                && lower.contains("flatpak")
                && lower.contains("skip")
        });
        assert!(
            has_flatpak_skip_debug,
            "expected a DEBUG line inside update-check{{current=0.1.0}} saying the check was skipped \
             for Flatpak; saw: {lines:?}"
        );

        let forbidden = [
            marker_path_str.as_str(),
            temp_root_str.as_str(),
            PLANTED_DIR,
            PLANTED_MARKER_FILE,
            PLANTED_MARKER_CONTENT_TOKEN,
            "/.flatpak-info",
            ".flatpak-info",
            "/",
            "\\",
        ];
        for group in groups
            .iter()
            .filter(|g| g.target.starts_with("yard_update"))
        {
            for value in group.fields.values() {
                for token in forbidden {
                    assert!(
                        !value.contains(token),
                        "Flatpak updater span must not contain path/content token {token:?}: {group:?}"
                    );
                }
            }
        }
        for line in &lines {
            for value in std::iter::once(line.message.as_str())
                .chain(line.fields.values().map(String::as_str))
            {
                for token in forbidden {
                    assert!(
                        !value.contains(token),
                        "Flatpak updater log must not contain path/content token {token:?}: {line:?}"
                    );
                }
            }
        }
    });

    let missing_marker = temp.path().join("does-not-exist-flatpak-marker");
    let absent_requests = Arc::new(Mutex::new(0usize));
    yard_log_capture::capture_trace(|trace| {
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

        #[cfg(not(target_os = "macos"))]
        {
            assert!(
                !trace.lines().iter().any(|line| {
                    line.target.starts_with("yard_update")
                        && line.message.to_ascii_lowercase().contains("flatpak")
                }),
                "without the Flatpak marker, the log must not claim Flatpak skip: {:?}",
                trace.lines()
            );
        }
        let _ = trace;
    });

    #[cfg(target_os = "macos")]
    assert_eq!(
        *absent_requests.lock().unwrap(),
        1,
        "without the Flatpak marker on macOS, the update check must run and make its request"
    );

    #[cfg(not(target_os = "macos"))]
    assert_eq!(
        *absent_requests.lock().unwrap(),
        0,
        "without the Flatpak marker on non-macOS, existing platform behaviour makes no request"
    );
}
