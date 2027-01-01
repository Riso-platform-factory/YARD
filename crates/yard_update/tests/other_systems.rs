//! On a system other than macOS, the check and the install do nothing, and
//! say why once, inside their groups.

// The check and the install run only on macOS until the release-updates slice.
#![cfg(not(target_os = "macos"))]

yard_log_capture::install_before_main!();

use gpui::TestAppContext;
use http_client::{AsyncBody, FakeHttpClient, Response};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use yard_product::Product;
use yard_shell::Extension;

const WHY: &str = "updates on this system come with the release-updates slice";

#[gpui::test]
fn the_check_and_the_install_do_nothing_and_say_why_once(cx: &mut TestAppContext) {
    yard_log_capture::capture_trace(|trace| {
        let app = cx.new_app();
        app.update(yard_ui::init);
        let extension = app.update(|cx| Extension::new(cx, "update").unwrap());
        let requests = Arc::new(Mutex::new(0));
        let client = FakeHttpClient::create({
            let requests = requests.clone();
            move |_| {
                *requests.lock().unwrap() += 1;
                async move {
                    Ok(Response::builder()
                        .status(200)
                        .body(AsyncBody::from("{}"))
                        .unwrap())
                }
            }
        });
        let product = Product::new("yard-check", "0.1.0", "vn.risotech.yard");
        app.update(|cx| {
            yard_update::start(
                cx,
                &extension,
                product,
                "http://127.0.0.1:8765/latest.json",
                client.clone(),
            )
        });
        app.run_until_parked();
        app.executor()
            .advance_clock(Duration::from_secs(2 * 24 * 60 * 60));
        app.run_until_parked();

        let installed = futures::executor::block_on(yard_update::install(
            client,
            std::env::temp_dir(),
            "yard-check",
            "vn.risotech.yard",
            "0.2.0",
            "https://releases.example.com/yard-check-0.2.0.zip",
            "00",
        ));
        assert_eq!(installed, Err(String::from(WHY)));
        assert_eq!(yard_update::running_bundle(), Err(String::from(WHY)));
        assert_eq!(*requests.lock().unwrap(), 0, "nothing is requested");

        let groups = trace.groups();
        let lines: Vec<String> = trace
            .lines()
            .into_iter()
            .filter(|line| line.target.starts_with("yard_update"))
            .map(|line| {
                let group = groups
                    .iter()
                    .find(|g| Some(g.id) == line.group)
                    .map(|g| {
                        let mut label = g.name.clone();
                        for (k, v) in &g.fields {
                            label.push_str(&format!(" {k}=\"{v}\""));
                        }
                        label
                    })
                    .unwrap_or_else(|| String::from("none"));
                format!("{group}: {} message={}", line.level, line.message)
            })
            .collect();
        assert_eq!(
            lines,
            [
                format!("update-check current=\"0.1.0\": DEBUG message={WHY}"),
                format!("update-install version=\"0.2.0\": DEBUG message={WHY}"),
            ],
            "{lines:#?}"
        );
    });
}
