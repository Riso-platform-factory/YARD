//! Logging and privacy checks for `yard_settings/policy` and policy-aware consumers
//! (`http-configure` and `theme-apply`).

#![cfg(feature = "dev")]

use gpui::TestAppContext;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_settings::{
    PolicyRead, PolicySource, Settings, get, init, is_managed, load, load_policies, register,
};

yard_log_capture::install_before_main!();

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-settings-policy-logging-{}-{}-{nanos:x}",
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

struct FakePolicySource {
    name: &'static str,
    read: PolicyRead,
}

impl FakePolicySource {
    fn loaded(
        name: &'static str,
        entries: impl IntoIterator<Item = (&'static str, Value)>,
    ) -> Self {
        Self {
            name,
            read: PolicyRead::Loaded(
                entries
                    .into_iter()
                    .map(|(key, value)| (key.to_owned(), value))
                    .collect(),
            ),
        }
    }

    fn missing(name: &'static str) -> Self {
        Self {
            name,
            read: PolicyRead::Missing,
        }
    }
}

impl PolicySource for FakePolicySource {
    fn name(&self) -> &'static str {
        self.name
    }

    fn read(&self) -> PolicyRead {
        self.read.clone()
    }
}

fn watched(target: &str) -> bool {
    target.starts_with("yard_settings")
        || target.starts_with("yard_http")
        || target.starts_with("yard_ui")
}

fn text(value: &str) -> &str {
    value
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(value)
}

fn assert_no_warnings_or_errors(trace: &yard_log_capture::Trace, context: &str) {
    let diag: Vec<_> = trace
        .records()
        .into_iter()
        .filter(|d| watched(&d.target) && matches!(d.level, log::Level::Warn | log::Level::Error))
        .collect();
    let lines: Vec<_> = trace
        .lines()
        .into_iter()
        .filter(|e| {
            watched(&e.target) && matches!(e.level, tracing::Level::WARN | tracing::Level::ERROR)
        })
        .collect();
    assert!(
        diag.is_empty() && lines.is_empty(),
        "unexpected WARN/ERROR during {context}: diagnostics={diag:?}, traces={lines:?}"
    );
}

use yard_http::{HttpClient, NetworkSettings};

#[gpui::test]
fn managed_consumer_logging(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    const PLANTED_VALID_PROXY_HOST: &str = "corp-proxy-7f3a.internal";
    const PLANTED_VALID_PROXY_PORT: &str = "8443";
    const PLANTED_VALID_PROXY: &str = "http://corp-proxy-7f3a.internal:8443";
    // `http-configure` stops logging proxy URL values when `network.proxy` is managed,
    // while still logging scheme://host:port for an unmanaged proxy.
    {
        let path = temp.path().join("http-managed.json");
        let source =
            FakePolicySource::loaded("fake-http", [("ProxyUrl", json!(PLANTED_VALID_PROXY))]);
        let app = cx.new_app();
        app.update(|cx| {
            init(cx);
            load(cx, path);
            load_policies(cx, &source);
            register::<NetworkSettings>(cx);
        });
        app.read(|cx| {
            assert!(is_managed(cx, NetworkSettings::KEY, "proxy"));
            assert_eq!(
                get::<NetworkSettings>(cx).proxy.as_deref(),
                Some(PLANTED_VALID_PROXY)
            );
        });

        yard_log_capture::capture_logs(|trace| {
            app.read(|cx| {
                let network = get::<NetworkSettings>(cx);
                let managed = is_managed(cx, NetworkSettings::KEY, "proxy");
                let client =
                    HttpClient::new_with_managed_proxy("PolicyLogTest/1.0", network, managed)
                        .unwrap();
                client.reconfigure_with_managed_proxy(network, managed);
            });

            let groups = trace.groups();
            let configure_spans: Vec<_> = groups
                .iter()
                .filter(|g| watched(&g.target) && g.name == "http-configure")
                .collect();
            assert_eq!(
                configure_spans.len(),
                2,
                "expected two http-configure groups (new + reconfigure): {configure_spans:#?}"
            );
            for span in &configure_spans {
                assert_eq!(span.level, tracing::Level::INFO);
                assert!(span.entered, "`http-configure` must be entered: {span:#?}");
            }
            assert_no_warnings_or_errors(trace, "managed http-configure");
            trace.assert_absent(
                &[PLANTED_VALID_PROXY_HOST, PLANTED_VALID_PROXY_PORT],
                "managed http-configure",
            );
        });

        // Control: unmanaged proxy still records scheme://host:port in `http-configure`.
        let unmanaged_path = temp.path().join("http-unmanaged.json");
        fs::write(
            &unmanaged_path,
            r#"{"network": {"proxy": "http://user-proxy-control.internal:3128"}}"#,
        )
        .unwrap();
        let unmanaged_app = cx.new_app();
        unmanaged_app.update(|cx| {
            init(cx);
            load(cx, unmanaged_path);
            load_policies(cx, &FakePolicySource::missing("fake-none"));
            register::<NetworkSettings>(cx);
        });
        yard_log_capture::capture_logs(|trace| {
            unmanaged_app.read(|cx| {
                let network = get::<NetworkSettings>(cx);
                let managed = is_managed(cx, NetworkSettings::KEY, "proxy");
                assert!(!managed);
                let _client =
                    HttpClient::new_with_managed_proxy("PolicyLogTest/1.0", network, managed)
                        .unwrap();
            });
            let groups = trace.groups();
            let control_span = groups
                .iter()
                .find(|g| watched(&g.target) && g.name == "http-configure")
                .expect("unmanaged http-configure span");
            assert!(
                control_span
                    .fields
                    .get("proxy")
                    .is_some_and(|proxy| text(proxy) == "http://user-proxy-control.internal:3128"),
                "unmanaged http-configure must retain existing proxy diagnostic: {control_span:?}"
            );
        });
    }
}
