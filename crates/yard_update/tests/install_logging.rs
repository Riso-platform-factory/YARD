// The check and the install run only on macOS until the release-updates slice.
#![cfg(target_os = "macos")]

use gpui::TestAppContext;
use http_client::{AsyncBody, FakeHttpClient, Response};
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::Duration,
};
use yard_log_capture::{TraceGroup, group_and_descendants};
use yard_product::Product;
use yard_shell::Extension;

yard_log_capture::install_before_main!();

const NAME: &str = "yard-check";
const IDENTIFIER: &str = "vn.risotech.yard";
const URL: &str = "http://127.0.0.1:8765/latest.json";
// The path and query make it obvious when a log leaks them: only the host may
// appear in the logs.
const ZIP_URL: &str = "https://releases.example.com/download/yard-check-0.2.0.zip?channel=alpha";
const WRONG_SHA256: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const FIRST_CHECK: Duration = Duration::from_secs(5);
const NEXT_CHECK: Duration = Duration::from_secs(24 * 60 * 60);

fn in_group(groups: &[TraceGroup], group_id: Option<u64>, name: &str) -> bool {
    let Some(group_id) = group_id else {
        return false;
    };
    groups.iter().any(|group| {
        group.name == name && group_and_descendants(groups, group.id).contains(&group_id)
    })
}

fn in_update_group(groups: &[TraceGroup], group_id: Option<u64>) -> bool {
    in_group(groups, group_id, "update-download") || in_group(groups, group_id, "update-install")
}

fn product() -> Product {
    Product::new(NAME, "0.1.0", IDENTIFIER)
}

fn release(version: &str, sha256: &str) -> String {
    format!("{{\"version\":\"{version}\",\"url\":\"{ZIP_URL}\",\"sha256\":\"{sha256}\"}}")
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

fn run(command: &mut Command) {
    let status = command.status().unwrap();
    assert!(status.success(), "{command:?} failed: {status}");
}

fn make_bundle(dir: &Path, name: &str, identifier: &str, version: &str, marker: &str) -> PathBuf {
    let app = dir.join(format!("{name}.app"));
    let macos = app.join("Contents/MacOS");
    std::fs::create_dir_all(&macos).unwrap();
    std::fs::write(
        app.join("Contents/Info.plist"),
        info_plist(identifier, version, name),
    )
    .unwrap();
    let executable = macos.join(name);
    std::fs::write(&executable, format!("#!/bin/sh\n# {marker}\nexit 0\n")).unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
    run(Command::new("codesign")
        .args(["--force", "--deep", "--sign", "-"])
        .arg(&app));
    app
}

fn ditto_zip(source: &Path, zip: &Path) {
    run(Command::new("ditto")
        .args(["-c", "-k", "--keepParent"])
        .arg(source)
        .arg(zip));
}

fn sha256(file: &Path) -> String {
    let output = Command::new("shasum")
        .args(["-a", "256"])
        .arg(file)
        .output()
        .unwrap();
    assert!(output.status.success(), "shasum failed: {output:?}");
    String::from_utf8(output.stdout)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .to_owned()
}

fn release_zip(dir: &Path, identifier: &str, version: &str) -> (Vec<u8>, String) {
    let app = make_bundle(
        dir,
        NAME,
        identifier,
        version,
        &format!("version {version}"),
    );
    let zip = dir.join(format!("{NAME}-{version}.zip"));
    ditto_zip(&app, &zip);
    (std::fs::read(&zip).unwrap(), sha256(&zip))
}

fn client(body: Vec<u8>) -> Arc<http_client::HttpClientWithUrl> {
    FakeHttpClient::create(move |_request| {
        let body = body.clone();
        async move {
            Ok(Response::builder()
                .status(200)
                .body(AsyncBody::from(body))
                .unwrap())
        }
    })
}

fn client_with_release(json: String, zip: Vec<u8>) -> Arc<http_client::HttpClientWithUrl> {
    FakeHttpClient::create(move |request| {
        let uri = request.uri().to_string();
        let json = json.clone();
        let zip = zip.clone();
        async move {
            let body = if uri == URL {
                AsyncBody::from(json)
            } else {
                AsyncBody::from(zip)
            };
            Ok(Response::builder().status(200).body(body).unwrap())
        }
    })
}

fn advance(app: &mut TestAppContext, duration: Duration) {
    app.run_until_parked();
    app.executor().advance_clock(duration);
    app.run_until_parked();
}

#[gpui::test]
fn update_install_logging(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let bundle = make_bundle(
        temp.path(),
        NAME,
        IDENTIFIER,
        "0.1.0",
        "the running version",
    );
    let release_dir = tempfile::tempdir().unwrap();
    let (zip, sha256) = release_zip(release_dir.path(), IDENTIFIER, "0.2.0");

    let refused_dir = tempfile::tempdir().unwrap();
    let refused_bundle = make_bundle(
        refused_dir.path(),
        NAME,
        IDENTIFIER,
        "0.1.0",
        "the running version",
    );
    let refused_release = tempfile::tempdir().unwrap();
    let (refused_zip, _) = release_zip(refused_release.path(), IDENTIFIER, "0.2.0");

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
        let installed = futures::executor::block_on(yard_update::install(
            client(zip),
            bundle,
            NAME,
            IDENTIFIER,
            "0.2.0",
            ZIP_URL,
            &sha256,
        ));
        assert!(installed.is_ok(), "the release installs: {installed:?}");

        let groups = trace.groups();
        let lines = trace.lines();
        assert!(
            groups.iter().any(|group| {
                group.name == "update-download"
                    && group.fields.get("version").map(String::as_str) == Some("0.2.0")
                    && group.fields.get("host").map(String::as_str) == Some("releases.example.com")
            }),
            "`update-download{{version=0.2.0, host=releases.example.com}}`: {groups:#?}"
        );
        assert!(
            lines.iter().any(|line| {
                line.level == tracing::Level::DEBUG
                    && in_group(&groups, line.group, "update-download")
                    && line.message.contains("downloaded")
            }),
            "`downloaded` inside `update-download{{version=0.2.0, host}}`: {lines:#?}"
        );
        assert!(
            groups.iter().any(|group| {
                group.name == "update-install"
                    && group.fields.get("version").map(String::as_str) == Some("0.2.0")
            }),
            "`update-install{{version=0.2.0}}`: {groups:#?}"
        );
        assert!(
            lines.iter().any(|line| {
                line.level == tracing::Level::DEBUG
                    && in_group(&groups, line.group, "update-install")
                    && line.message.contains("installed")
            }),
            "`installed` inside `update-install{{version=0.2.0}}`: {lines:#?}"
        );

        let refused = futures::executor::block_on(yard_update::install(
            client(refused_zip),
            refused_bundle,
            NAME,
            IDENTIFIER,
            "0.2.0",
            ZIP_URL,
            WRONG_SHA256,
        ));
        assert!(refused.is_err(), "a wrong digest is refused");

        let groups = trace.groups();
        let lines = trace.lines();
        let records = trace.records();
        assert!(
            records
                .iter()
                .any(|record| record.level == log::Level::Warn
                    && in_update_group(&groups, record.group))
                || lines.iter().any(|line| {
                    line.level == tracing::Level::WARN && in_update_group(&groups, line.group)
                }),
            "the WARN inside its group: records={records:#?}, lines={lines:#?}"
        );

        let check = client_with_release(release("0.2.0", WRONG_SHA256), Vec::new());
        app.update(move |cx| yard_update::start(cx, &extension, product(), URL, check));
        advance(&mut app, FIRST_CHECK);
        advance(&mut app, NEXT_CHECK);

        let not_installable: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|line| {
                line.level == tracing::Level::DEBUG && line.message.contains("not installable")
            })
            .collect();
        assert_eq!(
            not_installable.len(),
            1,
            "`not installable {{reason}}` is logged once: {not_installable:#?}"
        );

        trace.assert_no_errors();

        // The release URL's host may appear; its path and query never do, in
        // the lines or in the groups' fields.
        trace.assert_absent(
            &["channel", "download/"],
            "the release URL path and query are never exposed",
        );
    });
}
