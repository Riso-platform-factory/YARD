//! Logging and privacy checks for managed-config startup wiring:
//! - `managed-config-load{source}` runs before settings registration, `http-configure`,
//!   and `theme-apply`;
//! - a policy-locked proxy never appears in `http-configure` at startup or on live reload
//!   reconfiguration (`proxy = "managed"`);
//! - unmanaged proxies retain existing `http-configure` diagnostics;
//! - missing vs unreadable startup policy sources log at `DEBUG` vs `WARN` (in both logs)
//!   with counts and fixed outcomes only;
//! - `AutomaticUpdates = false` by policy opens no `update-check` group.

use gpui::{App, Menu, TestAppContext};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_app::{Application, Backends, OpenUrls};
use yard_log_capture::Trace;
use yard_paths::Paths;
use yard_product::Product;
use yard_settings::{PolicyRead, PolicySource, set_policy_source};
use yard_shell::{AutostartBackend, SecretStore, TrayBackend};

yard_log_capture::install_before_main!();

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-app-managed-log-{}-{}-{nanos:x}",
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
                    .map(|(k, v)| (k.to_owned(), v))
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

    fn unreadable(name: &'static str, reason: &'static str) -> Self {
        Self {
            name,
            read: PolicyRead::Unreadable(reason),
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

fn test_app_config(update_url: &'static str) -> Application {
    Application {
        product: Product {
            name: "Managed Startup Log",
            version: "0.1.0",
            identifier: "test.yard.managed-startup-log",
        },
        url_scheme: "managed-log",
        update_url,
        packaging: "",
        window_icon: None,
        bars: yard_app::Bars::default(),
        window: Default::default(),
    }
}

fn empty_menus(_: &Product, _: &App) -> Vec<Menu> {
    Vec::new()
}

fn memory_backends() -> Backends {
    Backends {
        secret_store: Some(SecretStore::memory()),
        tray_backend: Some(TrayBackend::memory()),
        autostart_backend: Some(AutostartBackend::memory()),
    }
}

fn text(value: &str) -> &str {
    value
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(value)
}

fn assert_no_yard_errors(trace: &Trace, context: &str) {
    let diag_errors: Vec<_> = trace
        .records()
        .into_iter()
        .filter(|d| d.target.starts_with("yard_") && d.level == log::Level::Error)
        .collect();
    let trace_errors: Vec<_> = trace
        .lines()
        .into_iter()
        .filter(|e| e.target.starts_with("yard_") && e.level == tracing::Level::ERROR)
        .collect();
    assert!(
        diag_errors.is_empty() && trace_errors.is_empty(),
        "unexpected ERROR during {context}: diagnostics={diag_errors:?}, traces={trace_errors:?}"
    );
}

#[gpui::test]
fn startup_loads_policies_before_settings_and_redacts_managed_proxy_at_init_and_reconfigure(
    cx: &mut TestAppContext,
) {
    const PLANTED_HOST: &str = "corp-startup-proxy-6d4e.internal";
    const PLANTED_PORT: &str = "8443";
    const PLANTED_PROXY: &str = "http://corp-startup-proxy-6d4e.internal:8443";

    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    fs::create_dir_all(paths.settings_file().parent().unwrap()).unwrap();
    fs::write(paths.settings_file(), r#"{"theme":{"mode":"light"}}"#).unwrap();

    let source = FakePolicySource::loaded(
        "macos",
        [
            ("ThemeMode", json!("dark")),
            ("ProxyUrl", json!(PLANTED_PROXY)),
            ("AutomaticUpdates", json!(false)),
        ],
    );

    yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| {
            set_policy_source(cx, Box::new(source));
            yard_app::init_with_backends(
                cx,
                test_app_config(""),
                &paths,
                &[],
                empty_menus,
                &RefCell::new(OpenUrls::default()),
                memory_backends(),
            );
        });

        assert_no_yard_errors(trace, "managed startup");
        trace.assert_absent(&[PLANTED_HOST, PLANTED_PORT], "managed startup");

        let groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|g| g.target.starts_with("yard_"))
            .collect();
        let load_pos = groups
            .iter()
            .position(|g| g.name == "managed-config-load")
            .expect("managed-config-load must open at startup");
        let load_group = &groups[load_pos];
        assert_eq!(load_group.level, tracing::Level::INFO);
        assert!(load_group.entered, "`managed-config-load` must be entered");
        assert_eq!(
            load_group.fields.get("source").map(|v| text(v)),
            Some("macos")
        );

        let first_register_pos = groups
            .iter()
            .position(|g| g.name == "settings-register")
            .expect("settings-register must open at startup");
        assert!(
            load_pos < first_register_pos,
            "managed-config-load ({load_pos}) must precede first settings-register ({first_register_pos})"
        );

        let http_configure_pos = groups
            .iter()
            .position(|g| g.name == "http-configure")
            .expect("http-configure must open at startup");
        assert!(load_pos < http_configure_pos);
        let http_configure = &groups[http_configure_pos];
        assert_eq!(http_configure.level, tracing::Level::INFO);
        assert!(http_configure.entered, "`http-configure` must be entered");
        assert_eq!(
            http_configure.fields.get("proxy").map(|v| text(v)),
            Some("managed"),
            "managed proxy must log proxy=\"managed\" in http-configure at startup: {http_configure:?}"
        );

        let theme_apply_pos = groups
            .iter()
            .position(|g| g.name == "theme-apply")
            .expect("theme-apply must open at startup");
        assert!(load_pos < theme_apply_pos);
        let theme_apply = &groups[theme_apply_pos];
        assert_eq!(
            theme_apply.fields.get("mode").map(|v| text(v)),
            Some("managed"),
            "managed theme.mode must log mode=\"managed\" in theme-apply at startup: {theme_apply:?}"
        );
        assert_eq!(
            theme_apply.fields.get("theme").map(|v| text(v)),
            Some("managed"),
            "managed theme.mode must log theme=\"managed\" in theme-apply at startup: {theme_apply:?}"
        );
    });

    fs::write(
        paths.settings_file(),
        r#"{"network":{"proxy":"http://user-edit-9a1b.internal:3128"}}"#,
    )
    .unwrap();
    yard_log_capture::capture_logs(|trace| {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();

        assert_no_yard_errors(trace, "managed proxy reload reconfigure");
        trace.assert_absent(
            &[PLANTED_HOST, PLANTED_PORT],
            "managed proxy reload reconfigure",
        );
        let groups = trace.groups();
        let reload_configure = groups
            .iter()
            .find(|g| g.target.starts_with("yard_") && g.name == "http-configure")
            .expect("reload of network section must reconfigure the startup HTTP client");
        assert_eq!(reload_configure.level, tracing::Level::INFO);
        assert!(
            reload_configure.entered,
            "reload `http-configure` must be entered"
        );
        assert_eq!(
            reload_configure.fields.get("proxy").map(|v| text(v)),
            Some("managed"),
            "reconfigure of a managed proxy must still log proxy=\"managed\": {reload_configure:?}"
        );
    });
}

#[gpui::test]
fn startup_unmanaged_proxy_retains_http_configure_diagnostics(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    fs::create_dir_all(paths.settings_file().parent().unwrap()).unwrap();
    fs::write(
        paths.settings_file(),
        r#"{"network":{"proxy":"http://user-control-proxy.internal:3128"}}"#,
    )
    .unwrap();

    yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| {
            set_policy_source(cx, Box::new(FakePolicySource::missing("linux")));
            yard_app::init_with_backends(
                cx,
                test_app_config(""),
                &paths,
                &[],
                empty_menus,
                &RefCell::new(OpenUrls::default()),
                memory_backends(),
            );
        });

        assert_no_yard_errors(trace, "unmanaged startup");
        let groups = trace.groups();
        let http_configure = groups
            .iter()
            .find(|g| g.target.starts_with("yard_") && g.name == "http-configure")
            .expect("http-configure must open at startup");
        assert_eq!(
            http_configure.fields.get("proxy").map(|v| text(v)),
            Some("http://user-control-proxy.internal:3128")
        );
    });

    fs::write(
        paths.settings_file(),
        r#"{"network":{"proxy":"http://user-updated-proxy.internal:3129"}}"#,
    )
    .unwrap();
    yard_log_capture::capture_logs(|trace| {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        let groups = trace.groups();
        let reload_configure = groups
            .iter()
            .find(|g| g.target.starts_with("yard_") && g.name == "http-configure")
            .expect("http-configure must open on reload");
        assert_eq!(
            reload_configure.fields.get("proxy").map(|v| text(v)),
            Some("http://user-updated-proxy.internal:3129")
        );
    });
}

#[gpui::test]
fn startup_unreadable_policy_warns_in_both_logs_without_leaking_reason(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());

    yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| {
            set_policy_source(
                cx,
                Box::new(FakePolicySource::unreadable(
                    "windows",
                    "secret-internal-path-/etc/yard/policies.json",
                )),
            );
            yard_app::init_with_backends(
                cx,
                test_app_config(""),
                &paths,
                &[],
                empty_menus,
                &RefCell::new(OpenUrls::default()),
                memory_backends(),
            );
        });

        assert_no_yard_errors(trace, "unreadable startup policy");
        trace.assert_absent(
            &["secret-internal-path", "/etc/yard/policies.json"],
            "unreadable startup policy",
        );

        let load_group = trace
            .groups()
            .into_iter()
            .find(|g| g.target.starts_with("yard_") && g.name == "managed-config-load")
            .expect("managed-config-load must open");
        assert_eq!(
            load_group.fields.get("source").map(|v| text(v)),
            Some("windows")
        );
        let expected = "managed-config-load outcome=unreadable accepted=0";
        let trace_warnings: Vec<_> = trace
            .lines_in(&load_group)
            .into_iter()
            .filter(|e| e.target.starts_with("yard_") && e.level == tracing::Level::WARN)
            .collect();
        assert!(
            trace_warnings.is_empty(),
            "policy warning must not be duplicated in tracing: {trace_warnings:?}"
        );
        let diagnostics: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|d| d.target.starts_with("yard_") && d.level == log::Level::Warn)
            .collect();
        assert_eq!(
            diagnostics.len(),
            1,
            "exactly one diagnostic WARN: {diagnostics:?}"
        );
        assert_eq!(diagnostics[0].message, expected);
        assert_eq!(diagnostics[0].group, Some(load_group.id));
    });
}

#[gpui::test]
fn startup_default_test_context_uses_none_source_at_debug_without_warn(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());

    yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| {
            yard_app::init_with_backends(
                cx,
                test_app_config(""),
                &paths,
                &[],
                empty_menus,
                &RefCell::new(OpenUrls::default()),
                memory_backends(),
            );
        });

        assert_no_yard_errors(trace, "default test startup");
        let load_group = trace
            .groups()
            .into_iter()
            .find(|g| g.target.starts_with("yard_") && g.name == "managed-config-load")
            .expect("managed-config-load must open at startup");
        assert_eq!(
            load_group.fields.get("source").map(|v| text(v)),
            Some("none")
        );
        let events = trace.lines_in(&load_group);
        assert!(
            events.iter().any(|e| {
                e.target.starts_with("yard_")
                    && e.level == tracing::Level::DEBUG
                    && e.fields.get("outcome").map(|v| text(v)) == Some("missing")
                    && e.fields.get("accepted").map(|v| text(v)) == Some("0")
            }),
            "default test startup must log DEBUG outcome=missing: {events:?}"
        );
        assert!(
            !events
                .iter()
                .any(|e| e.target.starts_with("yard_") && e.level == tracing::Level::WARN),
            "missing policy must not warn in trace: {events:?}"
        );
        assert!(
            !trace.records().iter().any(|d| d.target.starts_with("yard_")
                && d.level == log::Level::Warn
                && d.message.contains("managed-config-load")),
            "missing policy must not warn in diagnostics: {:?}",
            trace.records()
        );
    });
}

#[gpui::test]
fn startup_automatic_updates_off_by_policy_opens_no_update_check_group(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());

    yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| {
            set_policy_source(
                cx,
                Box::new(FakePolicySource::loaded(
                    "macos",
                    [("AutomaticUpdates", json!(false))],
                )),
            );
            yard_app::init_with_backends(
                cx,
                test_app_config("http://127.0.0.1:9/latest.json"),
                &paths,
                &[],
                empty_menus,
                &RefCell::new(OpenUrls::default()),
                memory_backends(),
            );
        });
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(5));
        cx.run_until_parked();

        assert_no_yard_errors(trace, "updates off by policy");
        let groups = trace.groups();
        assert!(
            !groups.iter().any(|g| g.name == "update-check"),
            "AutomaticUpdates=false by policy must never open an update-check group: {groups:?}"
        );
    });
}
