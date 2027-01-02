// The check and the install run only on macOS until the release-updates slice.
#![cfg(target_os = "macos")]

use gpui::TestAppContext;
use http_client::{AsyncBody, FakeHttpClient, Response};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use yard_product::Product;
use yard_shell::Extension;

const URL: &str = "http://127.0.0.1:8765/latest.json";
const FIRST_CHECK: Duration = Duration::from_secs(5);
const NEXT_CHECK: Duration = Duration::from_secs(24 * 60 * 60);
const SHA256: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

yard_log_capture::install_before_main!();

fn records(trace: &yard_log_capture::Trace) -> Vec<(log::Level, String)> {
    trace
        .records()
        .into_iter()
        .filter(|r| r.target.starts_with("yard_update"))
        .map(|r| (r.level, r.message))
        .collect()
}
fn warnings(trace: &yard_log_capture::Trace) -> Vec<String> {
    records(trace)
        .into_iter()
        .filter(|(level, _)| *level == log::Level::Warn)
        .map(|(_, message)| message)
        .collect()
}
fn errors(trace: &yard_log_capture::Trace) -> Vec<String> {
    records(trace)
        .into_iter()
        .filter(|(level, _)| *level == log::Level::Error)
        .map(|(_, message)| message)
        .collect()
}
fn product() -> Product {
    Product::new("yard-check", "0.1.0", "vn.risotech.yard")
}

// A release file for `version`, with the `url` and `sha256` fields that must
// be present even though this feature reads `version` only.
fn release(version: &str) -> String {
    format!(
        "{{\"version\":\"{version}\",\"url\":\"https://releases.example.com/yard-check-{version}.tar.gz\",\"sha256\":\"{SHA256}\"}}"
    )
}

// The addresses the fake clients have been asked for, in order.
#[derive(Clone, Default)]
struct Requests(Arc<Mutex<Vec<String>>>);

impl Requests {
    // A client that answers every request with `status` and `body`.
    fn client(&self, status: u16, body: impl Into<String>) -> Arc<dyn http_client::HttpClient> {
        let requests = self.clone();
        let body = body.into();
        FakeHttpClient::create(move |request| {
            requests.push(request.uri().to_string());
            let body = body.clone();
            async move {
                Ok(Response::builder()
                    .status(status)
                    .body(AsyncBody::from(body))
                    .unwrap())
            }
        })
    }

    // A client whose answer never comes: the request stays in flight.
    fn held(&self) -> Arc<dyn http_client::HttpClient> {
        let requests = self.clone();
        FakeHttpClient::create(move |request| {
            requests.push(request.uri().to_string());
            async move {
                std::future::pending::<()>().await;
                Ok(Response::builder()
                    .status(200)
                    .body(AsyncBody::from(release("0.2.0")))
                    .unwrap())
            }
        })
    }

    fn push(&self, uri: String) {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(uri);
    }

    fn count(&self) -> usize {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .len()
    }

    fn uris(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }
}

// Opens an 800×600 dev-shell window, and the `update` extension handle the
// startup gives the check.
fn open_app(cx: &mut TestAppContext) -> (Extension, gpui::WindowHandle<yard_shell::Shell>) {
    cx.update(yard_ui::init);
    let extension = cx.update(|cx| {
        // The startup binds the default keys in `app-init`, before extensions run.
        yard_shell::bind_default_keys(cx);
        Extension::new(cx, "update").unwrap()
    });
    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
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
    cx.simulate_window_resize(window.into(), gpui::size(gpui::px(800.), gpui::px(600.)));
    (extension, window)
}

fn draw(window: gpui::WindowHandle<yard_shell::Shell>, cx: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}

fn has_toast(window: gpui::WindowHandle<yard_shell::Shell>, cx: &mut TestAppContext) -> bool {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| yard_shell::has_toast(window, cx))
        .unwrap()
}

// Advances the test clock by `duration` and runs everything it unblocks. The
// first park lets a just-spawned timer register its deadline before the clock
// moves.
fn advance(cx: &mut TestAppContext, duration: Duration) {
    cx.run_until_parked();
    cx.executor().advance_clock(duration);
    cx.run_until_parked();
}

#[gpui::test]
fn a_newer_version_shows_one_toast(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let (extension, window) = open_app(cx);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        let requests = Requests::default();
        let client = requests.client(200, release("0.2.0"));
        cx.update(move |cx| yard_update::start(cx, &extension, product(), URL, client));
        advance(cx, FIRST_CHECK);
        draw(window, cx);
        assert!(
            has_toast(window, cx),
            "the toast `yard-check 0.2.0 is available` is shown"
        );
        assert!(visual.debug_bounds("TOAST").is_some(), "the toast is drawn");
        assert_eq!(
            requests.uris(),
            vec![URL.to_string()],
            "the check asked the update address"
        );
        assert!(warnings(trace).is_empty(), "{:?}", warnings(trace));
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

#[gpui::test]
fn the_same_and_an_older_version_show_no_toast(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let (extension, window) = open_app(cx);
        let requests = Requests::default();
        let same = requests.client(200, release("0.1.0"));
        let older = requests.client(200, release("0.0.9"));
        cx.update(move |cx| {
            yard_update::start(cx, &extension, product(), URL, same);
            yard_update::start(cx, &extension, product(), URL, older);
        });
        advance(cx, FIRST_CHECK);
        assert_eq!(requests.count(), 2, "both checks ran");
        assert!(
            !has_toast(window, cx),
            "no toast for the same or an older version"
        );
        assert!(warnings(trace).is_empty(), "{:?}", warnings(trace));
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

#[gpui::test]
fn a_second_check_of_the_same_version_does_not_show_the_toast_again(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let (extension, window) = open_app(cx);
        let requests = Requests::default();
        let client = requests.client(200, release("0.2.0"));
        cx.update(move |cx| yard_update::start(cx, &extension, product(), URL, client));
        advance(cx, FIRST_CHECK);
        assert!(has_toast(window, cx), "the first check shows the toast");
        gpui::AnyWindowHandle::from(window)
            .update(cx, |_, window, _| window.activate_window())
            .unwrap();
        cx.run_until_parked();
        draw(window, cx);
        let toast_lifetime = Duration::from_secs(10);
        advance(cx, toast_lifetime);
        assert!(!has_toast(window, cx), "the first toast expired");
        advance(cx, NEXT_CHECK - toast_lifetime);
        assert_eq!(requests.count(), 2, "the next check ran at 24 h");
        assert!(
            !has_toast(window, cx),
            "the toast is not shown again for the same version"
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

#[gpui::test]
fn a_failure_status_warns_and_shows_no_toast(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let (extension, window) = open_app(cx);
        let requests = Requests::default();
        let client = requests.client(500, release("0.2.0"));
        cx.update(move |cx| yard_update::start(cx, &extension, product(), URL, client));
        advance(cx, FIRST_CHECK);
        assert_eq!(requests.count(), 1, "the check ran");
        assert!(!has_toast(window, cx), "a failure status shows no toast");
        assert_eq!(
            warnings(trace).len(),
            1,
            "a failure status warns once: {:?}",
            warnings(trace)
        );
        assert!(
            errors(trace).is_empty(),
            "never an ERROR: {:?}",
            errors(trace)
        );
        advance(cx, NEXT_CHECK);
        assert_eq!(
            requests.count(),
            2,
            "the next check ran at its time despite the failure"
        );
        assert_eq!(
            warnings(trace).len(),
            2,
            "the next check warns the same way: {:?}",
            warnings(trace)
        );
    });
}

#[gpui::test]
fn a_broken_release_file_warns_and_shows_no_toast(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let (extension, window) = open_app(cx);
        let requests = Requests::default();
        let client = requests.client(200, "this is not a release file");
        cx.update(move |cx| yard_update::start(cx, &extension, product(), URL, client));
        advance(cx, FIRST_CHECK);
        assert_eq!(requests.count(), 1, "the check ran");
        assert!(!has_toast(window, cx), "a broken file shows no toast");
        assert_eq!(
            warnings(trace).len(),
            1,
            "a broken file warns once: {:?}",
            warnings(trace)
        );
        assert!(
            errors(trace).is_empty(),
            "never an ERROR: {:?}",
            errors(trace)
        );
    });
}

#[gpui::test]
fn a_release_file_missing_url_or_sha256_warns_and_shows_no_toast(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let (extension, window) = open_app(cx);
        let requests = Requests::default();
        let missing_url = requests.client(
            200,
            format!("{{\"version\":\"0.2.0\",\"sha256\":\"{SHA256}\"}}"),
        );
        let missing_sha256 = requests.client(
        200,
        "{\"version\":\"0.2.0\",\"url\":\"https://releases.example.com/yard-check-0.2.0.tar.gz\"}",
    );
        cx.update(move |cx| {
            yard_update::start(cx, &extension, product(), URL, missing_url);
            yard_update::start(cx, &extension, product(), URL, missing_sha256);
        });
        advance(cx, FIRST_CHECK);
        assert_eq!(requests.count(), 2, "both checks ran");
        assert!(
            !has_toast(window, cx),
            "a file missing `url` or `sha256` shows no toast"
        );
        assert_eq!(
            warnings(trace).len(),
            2,
            "each missing field warns once: {:?}",
            warnings(trace)
        );
        assert!(
            errors(trace).is_empty(),
            "never an ERROR: {:?}",
            errors(trace)
        );
    });
}

#[gpui::test]
fn an_unreadable_version_warns_and_shows_no_toast(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let (extension, window) = open_app(cx);
        let requests = Requests::default();
        let client = requests.client(
        200,
        format!(
            "{{\"version\":\"latest\",\"url\":\"https://releases.example.com/yard-check-latest.tar.gz\",\"sha256\":\"{SHA256}\"}}"
        ),
    );
        cx.update(move |cx| yard_update::start(cx, &extension, product(), URL, client));
        advance(cx, FIRST_CHECK);
        assert_eq!(requests.count(), 1, "the check ran");
        assert!(
            !has_toast(window, cx),
            "an unreadable version shows no toast"
        );
        assert_eq!(
            warnings(trace).len(),
            1,
            "an unreadable version warns once: {:?}",
            warnings(trace)
        );
        assert!(
            errors(trace).is_empty(),
            "never an ERROR: {:?}",
            errors(trace)
        );
    });
}

#[gpui::test]
fn the_first_check_waits_five_seconds_and_the_next_twenty_four_hours(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let (extension, _window) = open_app(cx);
        let requests = Requests::default();
        let client = requests.client(200, release("0.1.0"));
        cx.update(move |cx| yard_update::start(cx, &extension, product(), URL, client));
        advance(cx, FIRST_CHECK - Duration::from_secs(1));
        assert_eq!(requests.count(), 0, "no check before 5 s");
        advance(cx, Duration::from_secs(1));
        assert_eq!(requests.count(), 1, "the first check ran at 5 s");
        advance(cx, NEXT_CHECK - Duration::from_secs(1));
        assert_eq!(requests.count(), 1, "no next check before 24 h");
        advance(cx, Duration::from_secs(1));
        assert_eq!(requests.count(), 2, "the next check ran at 24 h");
        assert_eq!(
            requests.uris(),
            vec![URL.to_string(), URL.to_string()],
            "every check asks the update address"
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

#[gpui::test]
fn no_check_runs_while_one_is_running(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let (extension, _window) = open_app(cx);
        let requests = Requests::default();
        let client = requests.held();
        cx.update(move |cx| yard_update::start(cx, &extension, product(), URL, client));
        advance(cx, FIRST_CHECK);
        assert_eq!(requests.count(), 1, "the first check is running");
        // Inside the check's own 30 s failure window no other check can start.
        advance(cx, Duration::from_secs(20));
        assert_eq!(
            requests.count(),
            1,
            "no second check runs while the first is in flight"
        );
        advance(cx, Duration::from_secs(5));
        assert_eq!(
            requests.count(),
            1,
            "the running check is still the only one"
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

#[gpui::test]
fn quitting_the_app_stops_periodic_checks(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        // Quitting before the first check prevents any feed request, even after
        // advancing past the first-check and next-check timers.
        let mut quit_before_first = cx.new_app();
        let (extension, _window) = open_app(&mut quit_before_first);
        let before_first_requests = Requests::default();
        let client = before_first_requests.client(200, release("0.1.0"));
        quit_before_first
            .update(move |cx| yard_update::start(cx, &extension, product(), URL, client));
        quit_before_first.run_until_parked();
        quit_before_first.quit();
        quit_before_first.run_until_parked();
        advance(&mut quit_before_first, FIRST_CHECK);
        advance(&mut quit_before_first, NEXT_CHECK);
        assert_eq!(
            before_first_requests.count(),
            0,
            "quitting before the first check must prevent any feed request"
        );

        // Without quitting, the first check makes its feed request; quitting after
        // it prevents subsequent periodic checks.
        let mut quit_after_first = cx.new_app();
        let (extension, _window) = open_app(&mut quit_after_first);
        let after_first_requests = Requests::default();
        let client = after_first_requests.client(200, release("0.1.0"));
        quit_after_first
            .update(move |cx| yard_update::start(cx, &extension, product(), URL, client));
        advance(&mut quit_after_first, FIRST_CHECK);
        assert_eq!(
            after_first_requests.count(),
            1,
            "without quitting, the first feed request is made at 5 s"
        );
        quit_after_first.quit();
        quit_after_first.run_until_parked();
        advance(&mut quit_after_first, NEXT_CHECK);
        advance(&mut quit_after_first, NEXT_CHECK);
        assert_eq!(
            after_first_requests.count(),
            1,
            "quitting after the first check must prevent subsequent feed requests"
        );
        assert_eq!(
            before_first_requests.count(),
            0,
            "a quit app's updater must not fire when a later app advances the shared executor"
        );

        assert!(warnings(trace).is_empty(), "{:?}", warnings(trace));
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// 9. The updater's Restart button drains pending saves and database writes before calling restart.
#[test]
fn restart_button_drains_pending_saves_before_restarting() {
    yard_log_capture::capture_logs_on_all_threads(|_trace| {
        use std::os::unix::fs::PermissionsExt as _;
        use std::process::Command;

        const NAME: &str = "yard-check";
        const IDENTIFIER: &str = "vn.risotech.yard";
        const INSIDE_BUNDLE: &str = "YARD_UPDATE_CHECK_RESTART_DRAIN_INSIDE_BUNDLE";

        let temp = tempfile::tempdir().unwrap();
        let app = temp.path().join(format!("{NAME}.app"));
        let macos = app.join("Contents/MacOS");
        std::fs::create_dir_all(&macos).unwrap();
        std::fs::write(
        app.join("Contents/Info.plist"),
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\">\n\
             <dict>\n\
             \t<key>CFBundleIdentifier</key>\n\
             \t<string>{IDENTIFIER}</string>\n\
             \t<key>CFBundleShortVersionString</key>\n\
             \t<string>0.1.0</string>\n\
             \t<key>CFBundleExecutable</key>\n\
             \t<string>{NAME}</string>\n\
             </dict>\n\
             </plist>\n"
        ),
    )
    .unwrap();
        let executable = macos.join(NAME);
        std::fs::copy(std::env::current_exe().unwrap(), &executable).unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
        let signed = Command::new("codesign")
            .args(["--force", "--deep", "--sign", "-"])
            .arg(&app)
            .status()
            .unwrap();
        assert!(signed.success(), "codesign failed: {signed}");

        let status = Command::new(&executable)
            .args([
                "--exact",
                "inside_a_bundle_restart_button_drains_before_restarting",
                "--nocapture",
            ])
            .env(INSIDE_BUNDLE, "1")
            .status()
            .unwrap();
        assert!(status.success(), "bundle child test failed: {status}");
    });
}

#[gpui::test]
fn inside_a_bundle_restart_button_drains_before_restarting(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs_on_all_threads(|_trace| {
        use std::os::unix::fs::PermissionsExt as _;
        use std::process::Command;
        use std::sync::mpsc;

        const NAME: &str = "yard-check";
        const IDENTIFIER: &str = "vn.risotech.yard";
        const ZIP_URL: &str = "https://releases.example.com/download/yard-check-0.2.0.zip";
        const INSIDE_BUNDLE: &str = "YARD_UPDATE_CHECK_RESTART_DRAIN_INSIDE_BUNDLE";
        const NOTES_STEPS: &[&str] =
            &[r#"CREATE TABLE "notes.items" (id INTEGER PRIMARY KEY, text TEXT NOT NULL)"#];

        if std::env::var_os(INSIDE_BUNDLE).is_none() {
            return;
        }
        cx.executor().allow_parking();

        let data_dir = tempfile::tempdir().unwrap();
        let data_file = data_dir.path().join("data.sqlite");
        let store_dir = data_dir.path().join("store");
        let (extension, window) = open_app(cx);
        let notes = cx.update(|cx| {
            yard_shell::set_data_file(cx, data_file.clone());
            yard_shell::set_store_dir(cx, store_dir.clone());
            let ext = Extension::new(cx, "notes").unwrap();
            ext.migrate_data(cx, NOTES_STEPS);
            ext
        });

        // Build a signed 0.2.0 release zip matching `install.rs`.
        let rel_dir = tempfile::tempdir().unwrap();
        let rel_app = rel_dir.path().join(format!("{NAME}.app"));
        let rel_macos = rel_app.join("Contents/MacOS");
        std::fs::create_dir_all(&rel_macos).unwrap();
        std::fs::write(
        rel_app.join("Contents/Info.plist"),
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\">\n\
             <dict>\n\
             \t<key>CFBundleIdentifier</key>\n\
             \t<string>{IDENTIFIER}</string>\n\
             \t<key>CFBundleShortVersionString</key>\n\
             \t<string>0.2.0</string>\n\
             \t<key>CFBundleExecutable</key>\n\
             \t<string>{NAME}</string>\n\
             </dict>\n\
             </plist>\n"
        ),
    )
    .unwrap();
        let rel_exe = rel_macos.join(NAME);
        std::fs::write(&rel_exe, b"#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&rel_exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(
            Command::new("codesign")
                .args(["--force", "--deep", "--sign", "-"])
                .arg(&rel_app)
                .status()
                .unwrap()
                .success()
        );
        let zip_path = rel_dir.path().join(format!("{NAME}-0.2.0.zip"));
        assert!(
            Command::new("ditto")
                .args(["-c", "-k", "--keepParent"])
                .arg(&rel_app)
                .arg(&zip_path)
                .status()
                .unwrap()
                .success()
        );
        let zip_bytes = std::fs::read(&zip_path).unwrap();
        let sha_out = Command::new("shasum")
            .args(["-a", "256"])
            .arg(&zip_path)
            .output()
            .unwrap();
        assert!(sha_out.status.success());
        let sha256 = String::from_utf8(sha_out.stdout)
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .to_owned();
        let release_json =
            format!("{{\"version\":\"0.2.0\",\"url\":\"{ZIP_URL}\",\"sha256\":\"{sha256}\"}}");
        let client = FakeHttpClient::create(move |request| {
            let uri = request.uri().to_string();
            let release_json = release_json.clone();
            let zip_bytes = zip_bytes.clone();
            async move {
                if uri == ZIP_URL {
                    Ok(Response::builder()
                        .status(200)
                        .body(AsyncBody::from(zip_bytes))
                        .unwrap())
                } else {
                    Ok(Response::builder()
                        .status(200)
                        .body(AsyncBody::from(release_json))
                        .unwrap())
                }
            }
        });

        cx.update(move |cx| yard_update::start(cx, &extension, product(), URL, client));
        advance(cx, FIRST_CHECK);
        let mut toast_ready = false;
        for _ in 0..200 {
            cx.run_until_parked();
            if has_toast(window, cx) {
                toast_ready = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(toast_ready, "expected installed toast with Restart button");

        // Hold both a file save and a database write before clicking Restart.
        let gate = cx
            .update(yard_shell::hold_save_writes)
            .expect("save write gate in test");
        let (db_started_tx, db_started_rx) = mpsc::channel();
        let (db_release_tx, db_release_rx) = mpsc::channel();
        cx.update(|cx| {
            notes.store(cx, "pending", serde_json::json!(42));
            notes
                .write_data(cx, move |db: &yard_shell::Db| {
                    db_started_tx
                        .send(())
                        .expect("notify database write started");
                    db_release_rx.recv().expect("release database write");
                    db.execute(
                        r#"INSERT INTO "notes.items" (text) VALUES (?1)"#,
                        ["before-restart"],
                    )?;
                    Ok(())
                })
                .detach();
        });
        db_started_rx.recv_timeout(Duration::from_secs(5)).unwrap();

        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        draw(window, cx);
        let action = visual
            .debug_bounds("TOAST-ACTION")
            .expect("the toast offers `Restart`");
        let mut restarted = cx.expect_restart();
        visual.simulate_click(action.center(), gpui::Modifiers::none());
        cx.run_until_parked();

        assert!(
            matches!(restarted.try_recv(), Ok(None)),
            "Restart must wait for pending saves and database writes before calling restart"
        );

        db_release_tx.send(()).expect("release database write");
        cx.update(|cx| gate.release(cx));
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut restart_requested = false;
        loop {
            cx.run_until_parked();
            match restarted.try_recv() {
                Ok(Some(_)) => {
                    restart_requested = true;
                    break;
                }
                Ok(None) => {}
                Err(error) => {
                    panic!("restart channel closed before restart was requested: {error}")
                }
            }
            if std::time::Instant::now() >= deadline {
                break;
            }
            std::thread::yield_now();
        }
        assert!(
            restart_requested,
            "Restart must proceed once pending saves and database writes finish draining"
        );

        let store_json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(store_dir.join("notes.json")).unwrap()).unwrap();
        assert_eq!(store_json["values"]["pending"], serde_json::json!(42));

        let raw = yard_shell::rusqlite::Connection::open(&data_file).unwrap();
        let rows: Vec<String> = raw
            .prepare(r#"SELECT text FROM "notes.items" ORDER BY id"#)
            .unwrap()
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<yard_shell::rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(rows, vec!["before-restart".to_owned()]);
    });
}
