//! The rules that keep the check safe: a bounded answer, no redirects, the
//! host only in the logs, versions compared by precedence, and the timeout.

// The check and the install run only on macOS until the release-updates slice.
#![cfg(target_os = "macos")]

yard_log_capture::install_before_main!();

use gpui::TestAppContext;
use http_client::{AsyncBody, FakeHttpClient, Response};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use yard_log_capture::Trace;
use yard_product::Product;
use yard_shell::Extension;

const URL: &str = "http://127.0.0.1:8765/latest.json";
const FIRST_CHECK: Duration = Duration::from_secs(5);
const NEXT_CHECK: Duration = Duration::from_secs(24 * 60 * 60);
const TIMEOUT: Duration = Duration::from_secs(30);
const SHA256: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

fn warnings(trace: &Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| {
            record.target.starts_with("yard_update") && record.level == log::Level::Warn
        })
        .map(|record| record.message)
        .collect()
}

fn errors(trace: &Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| {
            record.target.starts_with("yard_update") && record.level == log::Level::Error
        })
        .map(|record| record.message)
        .collect()
}

fn product() -> Product {
    Product::new("yard-check", "0.1.0", "vn.risotech.yard")
}

fn release(version: &str) -> String {
    format!(
        "{{\"version\":\"{version}\",\"url\":\"https://releases.example.com/yard-check.tar.gz\",\"sha256\":\"{SHA256}\"}}"
    )
}

#[derive(Clone, Default)]
struct Requests(Arc<Mutex<Vec<String>>>);

impl Requests {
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

    fn client(&self, answers: Vec<(u16, String)>) -> Arc<dyn http_client::HttpClient> {
        let requests = self.clone();
        FakeHttpClient::create(move |request| {
            let index = requests.count().min(answers.len() - 1);
            requests.push(request.uri().to_string());
            let (status, body) = answers[index].clone();
            async move {
                Ok(Response::builder()
                    .status(status)
                    .body(AsyncBody::from(body))
                    .unwrap())
            }
        })
    }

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

    fn failing(&self) -> Arc<dyn http_client::HttpClient> {
        let requests = self.clone();
        FakeHttpClient::create(move |request| {
            let uri = request.uri().to_string();
            requests.push(uri.clone());
            async move {
                Err(std::io::Error::other(format!(
                    "error sending request for url ({uri}): connection refused"
                ))
                .into())
            }
        })
    }
}

fn open_app(cx: &mut TestAppContext) -> (Extension, gpui::WindowHandle<yard_shell::Shell>) {
    cx.update(yard_ui::init);
    let extension = cx.update(|cx| {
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

fn has_toast(window: gpui::WindowHandle<yard_shell::Shell>, cx: &mut TestAppContext) -> bool {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| yard_shell::has_toast(window, cx))
        .unwrap()
}

fn advance(cx: &mut TestAppContext, duration: Duration) {
    cx.run_until_parked();
    cx.executor().advance_clock(duration);
    cx.run_until_parked();
}

fn check_once(
    cx: &mut TestAppContext,
    client: Arc<dyn http_client::HttpClient>,
) -> gpui::WindowHandle<yard_shell::Shell> {
    let (extension, window) = open_app(cx);
    cx.update(move |cx| yard_update::start(cx, &extension, product(), URL, client));
    advance(cx, FIRST_CHECK);
    window
}

#[gpui::test]
fn an_answer_longer_than_64_kib_warns_and_shows_no_toast(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let requests = Requests::default();
        let body = format!("{}{}", release("0.2.0"), " ".repeat(100 * 1024));
        let window = check_once(cx, requests.client(vec![(200, body)]));
        assert_eq!(requests.count(), 1, "the check ran");
        assert!(!has_toast(window, cx), "a too long answer shows no toast");
        let warns = warnings(trace);
        assert_eq!(warns.len(), 1, "{warns:?}");
        assert!(warns[0].contains("64 KiB"), "{warns:?}");
        let errs = errors(trace);
        assert!(errs.is_empty(), "{errs:?}");
    });
}

#[gpui::test]
fn an_answer_of_64_kib_is_read(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let requests = Requests::default();
        let file = release("0.2.0");
        let body = format!("{file}{}", " ".repeat(64 * 1024 - file.len()));
        let window = check_once(cx, requests.client(vec![(200, body)]));
        assert!(has_toast(window, cx), "an answer of exactly 64 KiB is read");
        let warns = warnings(trace);
        assert!(warns.is_empty(), "{warns:?}");
    });
}

#[gpui::test]
fn a_redirect_is_not_followed_and_warns(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let requests = Requests::default();
        let window = check_once(cx, requests.client(vec![(302, release("0.2.0"))]));
        assert_eq!(requests.count(), 1, "the redirect was not followed");
        assert!(!has_toast(window, cx), "a redirect shows no toast");
        let warns = warnings(trace);
        assert_eq!(warns.len(), 1, "{warns:?}");
        assert!(warns[0].contains("302"), "{warns:?}");
        let errs = errors(trace);
        assert!(errs.is_empty(), "{errs:?}");
    });
}

#[gpui::test]
fn the_logs_name_the_host_and_never_the_path_or_query(cx: &mut TestAppContext) {
    let url = "http://127.0.0.1:8765/private/latest.json?token=secret";
    yard_log_capture::capture_logs(|trace| {
        let (extension, _window) = open_app(cx);
        let requests = Requests::default();
        let failing = requests.failing();
        let status = requests.client(vec![(500, release("0.2.0"))]);
        let newer = requests.client(vec![(200, release("0.2.0"))]);
        cx.update(|cx| {
            for client in [failing, status, newer] {
                yard_update::start(cx, &extension, product(), url, client);
            }
        });
        advance(cx, FIRST_CHECK);
        assert_eq!(requests.count(), 3, "every check ran");

        let warns = warnings(trace);
        assert_eq!(warns.len(), 2, "{warns:?}");
        for warning in &warns {
            assert!(
                warning.contains("127.0.0.1"),
                "the host is named: {warning}"
            );
        }
        assert!(!trace.lines().is_empty(), "the trace was captured");
        trace.assert_absent(&["secret", "private"], "update check host privacy");
    });
}

#[gpui::test]
fn build_metadata_does_not_make_a_version_newer(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let requests = Requests::default();
        let window = check_once(cx, requests.client(vec![(200, release("0.1.0+build.1"))]));
        assert_eq!(requests.count(), 1, "the check ran");
        assert!(
            !has_toast(window, cx),
            "0.1.0+build.1 is not newer than 0.1.0"
        );
        let warns = warnings(trace);
        assert!(warns.is_empty(), "{warns:?}");
    });
}

#[gpui::test]
fn a_pre_release_of_a_later_version_is_newer(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let requests = Requests::default();
        let window = check_once(cx, requests.client(vec![(200, release("0.2.0-beta"))]));
        assert!(has_toast(window, cx), "0.2.0-beta is newer than 0.1.0");
        let warns = warnings(trace);
        assert!(warns.is_empty(), "{warns:?}");
    });
}

#[gpui::test]
fn a_toast_is_not_shown_again_for_the_same_precedence(cx: &mut TestAppContext) {
    let requests = Requests::default();
    let window = check_once(
        cx,
        requests.client(vec![
            (200, release("0.2.0+build.1")),
            (200, release("0.2.0+build.2")),
        ]),
    );
    assert!(has_toast(window, cx), "the first check shows the toast");
    let handle = gpui::AnyWindowHandle::from(window);
    handle
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    handle
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    let toast_lifetime = Duration::from_secs(10);
    advance(cx, toast_lifetime);
    assert!(!has_toast(window, cx), "the first toast expired");
    advance(cx, NEXT_CHECK - toast_lifetime);
    assert_eq!(requests.count(), 2, "the next check ran");
    assert!(
        !has_toast(window, cx),
        "0.2.0+build.2 is the same version as 0.2.0+build.1"
    );
}

#[gpui::test]
fn a_check_without_an_answer_times_out_after_30_seconds(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let requests = Requests::default();
        let window = check_once(cx, requests.held());
        assert_eq!(requests.count(), 1, "the check is running");
        advance(cx, TIMEOUT - Duration::from_secs(1));
        let warns = warnings(trace);
        assert!(warns.is_empty(), "no timeout before 30 s: {warns:?}");
        advance(cx, Duration::from_secs(1));
        let warns = warnings(trace);
        assert_eq!(warns.len(), 1, "{warns:?}");
        assert!(warns[0].contains("30 s"), "{warns:?}");
        assert!(!has_toast(window, cx), "a timeout shows no toast");
        advance(cx, NEXT_CHECK - Duration::from_secs(1));
        assert_eq!(requests.count(), 1, "no next check before its time");
        advance(cx, Duration::from_secs(1));
        assert_eq!(requests.count(), 2, "the next check ran at its time");
        let errs = errors(trace);
        assert!(errs.is_empty(), "{errs:?}");
    });
}
