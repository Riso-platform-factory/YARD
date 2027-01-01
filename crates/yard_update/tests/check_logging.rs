// The check and the install run only on macOS until the release-updates slice.
#![cfg(target_os = "macos")]

use gpui::TestAppContext;
use http_client::{AsyncBody, FakeHttpClient, HttpClient, Response};
use std::{sync::Arc, time::Duration};
use yard_log_capture::{TraceGroup, group_and_descendants};
use yard_product::Product;
use yard_shell::Extension;

yard_log_capture::install_before_main!();

const URL: &str = "http://127.0.0.1:8765/latest.json";
const FIRST_CHECK: Duration = Duration::from_secs(5);
const NEXT_CHECK: Duration = Duration::from_secs(24 * 60 * 60);
const SHA256: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

fn in_check_group(groups: &[TraceGroup], group_id: Option<u64>) -> bool {
    let Some(group_id) = group_id else {
        return false;
    };
    groups.iter().any(|group| {
        group.name == "update-check"
            && group.fields.get("current").map(String::as_str) == Some("0.1.0")
            && group_and_descendants(groups, group.id).contains(&group_id)
    })
}

fn product() -> Product {
    Product::new("yard-check", "0.1.0", "vn.risotech.yard")
}

fn release(version: &str) -> String {
    format!(
        "{{\"version\":\"{version}\",\"url\":\"https://releases.example.com/yard-check-{version}.tar.gz\",\"sha256\":\"{SHA256}\"}}"
    )
}

fn client(status: u16, body: impl Into<String>) -> Arc<http_client::HttpClientWithUrl> {
    let body = body.into();
    FakeHttpClient::create(move |_request| {
        let body = body.clone();
        async move {
            Ok(Response::builder()
                .status(status)
                .body(AsyncBody::from(body))
                .unwrap())
        }
    })
}

fn advance(app: &mut TestAppContext, duration: Duration) {
    app.run_until_parked();
    app.executor().advance_clock(duration);
    app.run_until_parked();
}

#[gpui::test]
fn update_check_logging(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    app.update(yard_ui::init);
    let extension = app.update(|cx| {
        // The startup binds the default keys in `app-init`, before extensions run.
        yard_shell::bind_default_keys(cx);
        Extension::new(cx, "update").unwrap()
    });
    let window = {
        let open =
            app.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let out = slot.clone();
        app.update(|cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(open.await);
            })
            .detach();
        });
        app.run_until_parked();
        slot.borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    app.simulate_window_resize(window.into(), gpui::size(gpui::px(800.), gpui::px(600.)));

    yard_log_capture::capture_logs(|trace| {
        let client = client(200, release("0.2.0"));
        app.update(|cx| yard_update::start(cx, &extension, product(), URL, client.clone()));

        // A newer version: `update-check{current}` holding `newer {version}`,
        // and the toast's `toast shown {version}`.
        advance(&mut app, FIRST_CHECK);
        let groups = trace.groups();
        let lines = trace.lines();
        assert!(
            groups.iter().any(|group| {
                group.name == "update-check"
                    && group.fields.get("current").map(String::as_str) == Some("0.1.0")
            }),
            "the check opened `update-check{{current=0.1.0}}`: {groups:#?}"
        );
        assert!(
            lines.iter().any(|line| {
                in_check_group(&groups, line.group)
                    && line.level == tracing::Level::DEBUG
                    && line.message.contains("newer")
                    && line.fields.get("version").map(String::as_str) == Some("0.2.0")
            }),
            "`newer {{version=0.2.0}}` inside `update-check{{current=0.1.0}}`: {lines:#?}"
        );
        assert!(
            lines.iter().any(|line| {
                line.level == tracing::Level::DEBUG
                    && line.message.contains("toast shown")
                    && line.fields.get("version").map(String::as_str) == Some("0.2.0")
            }),
            "`toast shown {{version=0.2.0}}`: {lines:#?}"
        );

        // The same version at the next check is not shown again: `already shown {version}`.
        advance(&mut app, NEXT_CHECK);
        let lines = trace.lines();
        assert!(
            lines.iter().any(|line| {
                line.level == tracing::Level::DEBUG
                    && line.message.contains("already shown")
                    && line.fields.get("version").map(String::as_str) == Some("0.2.0")
            }),
            "`already shown {{version=0.2.0}}`: {lines:#?}"
        );

        // An equal version: `up to date {version}` inside `update-check`.
        client.as_fake().replace_handler(|_, _| async move {
            Ok(Response::builder()
                .status(200)
                .body(AsyncBody::from(release("0.1.0")))
                .unwrap())
        });
        advance(&mut app, NEXT_CHECK);
        let groups = trace.groups();
        let lines = trace.lines();
        assert!(
            lines.iter().any(|line| {
                in_check_group(&groups, line.group)
                    && line.level == tracing::Level::DEBUG
                    && line.message.contains("up to date")
                    && line.fields.get("version").map(String::as_str) == Some("0.1.0")
            }),
            "`up to date {{version=0.1.0}}` inside `update-check{{current=0.1.0}}`: {lines:#?}"
        );

        // A failure: the WARN with its reason inside `update-check`, and never an ERROR.
        client.as_fake().replace_handler(|_, _| async move {
            Ok(Response::builder()
                .status(500)
                .body(AsyncBody::from(release("0.2.0")))
                .unwrap())
        });
        advance(&mut app, NEXT_CHECK);
        let groups = trace.groups();
        let records = trace.records();
        let lines = trace.lines();
        assert!(
            records
                .iter()
                .any(|record| record.level == log::Level::Warn
                    && in_check_group(&groups, record.group))
                || lines.iter().any(|line| {
                    line.level == tracing::Level::WARN && in_check_group(&groups, line.group)
                }),
            "the WARN inside `update-check{{current=0.1.0}}`: records={records:#?}, lines={lines:#?}"
        );
        trace.assert_no_errors();
    });
}
