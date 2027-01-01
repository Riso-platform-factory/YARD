//! The product-derived dev policy file replaces the system source at startup.
//! Test contexts install a fake system source; no test reads a real policy location.
//! Dev-only tests cover counts, independent refusals, missing and unreadable sources.
//! The shared cross-feature test proves production ignores the variable.

// Also built without dev to prove the variable is ignored.
#![allow(dead_code, unused_imports)]

use gpui::{App, Menu, TestAppContext};
use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_app::{Application, Backends, OpenUrls};
use yard_log_capture::Trace;
use yard_paths::Paths;
use yard_product::Product;
#[cfg(feature = "dev")]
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

// Startup must prefer the product-derived dev variable over even an injected system source.
// Production builds compile this same test binary without policy APIs and ignore the variable.
struct Environment(String, Option<std::ffi::OsString>);
impl Environment {
    fn set(key: String, path: &Path) -> Self {
        let previous = std::env::var_os(&key);
        // SAFETY: yard_log_capture serializes captures; boot happens before background work.
        unsafe {
            std::env::set_var(&key, path);
        }
        Self(key, previous)
    }
}
impl Drop for Environment {
    fn drop(&mut self) {
        // SAFETY: app has quit before this guard drops.
        unsafe {
            match &self.1 {
                Some(value) => std::env::set_var(&self.0, value),
                None => std::env::remove_var(&self.0),
            }
        }
    }
}

#[cfg(feature = "dev")]
struct MustNotReadSystem;
#[cfg(feature = "dev")]
impl PolicySource for MustNotReadSystem {
    fn name(&self) -> &'static str {
        "fake-system"
    }
    fn read(&self) -> PolicyRead {
        panic!("dev policy file must replace the system source")
    }
}

fn boot(cx: &mut TestAppContext, paths: &Paths, product_name: &'static str) {
    cx.update(|cx| {
        #[cfg(feature = "dev")]
        set_policy_source(cx, Box::new(MustNotReadSystem));
        let mut application = test_app_config("");
        application.product.name = product_name;
        yard_app::init_with_backends(
            cx,
            application,
            paths,
            &[],
            empty_menus,
            &RefCell::new(OpenUrls::default()),
            memory_backends(),
        );
    });
}

#[gpui::test]
fn product_named_policy_file_is_a_dev_only_startup_source(cx: &mut TestAppContext) {
    // A renamed product must not consult YARD_POLICY_FILE or the original name.
    for name in ["Policy Lab 2", "Another-App"] {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let policy = temp.path().join("PRIVATE_POLICY_PATH.json");
        fs::write(&policy, r#"{"policies":{"ThemeMode":"dark","ProxyUrl":"http://file-canary-proxy.internal:8467","AutomaticUpdates":false}}"#).unwrap();
        let product = Product {
            name,
            version: "0",
            identifier: "test.policy.lab",
        };
        let _env = Environment::set(
            format!("{}_POLICY_FILE", product.environment_prefix()),
            &policy,
        );
        let mut app = cx.new_app();
        yard_log_capture::capture_logs(|trace| {
            boot(&mut app, &paths, name);
            assert_no_yard_errors(trace, "file startup");
            trace.assert_absent(
                &[
                    "PRIVATE_POLICY_PATH",
                    "file-canary-proxy",
                    "file-canary-proxy.internal:8467",
                ],
                "file startup",
            );
            let groups = trace.groups();
            #[cfg(feature = "dev")]
            assert!(groups.iter().any(|g| g.target.starts_with("yard_")
                && g.name == "managed-config-load"
                && g.fields.get("source").map(|v| text(v)) == Some("file")));
            #[cfg(not(feature = "dev"))]
            {
                let matching: Vec<_> = groups
                    .iter()
                    .filter(|g| g.target.starts_with("yard_") && g.name == "managed-config-load")
                    .collect();
                assert_eq!(matching.len(), 1, "one system-source load: {matching:?}");
                assert_eq!(
                    matching[0].fields.get("source").map(|v| text(v)),
                    Some("none")
                );
                assert!(
                    !matching
                        .iter()
                        .any(|g| g.fields.get("source").map(|v| text(v)) == Some("file"))
                );
            }
        });
        app.read(|cx| {
            #[cfg(feature = "dev")]
            {
                assert!(yard_settings::is_managed(cx, "theme", "mode"));
                assert!(yard_settings::is_managed(cx, "network", "proxy"));
                assert!(!yard_settings::get::<yard_update::UpdateSettings>(cx).automatic);
                assert_eq!(
                    yard_settings::get::<yard_shell::yard_http::NetworkSettings>(cx)
                        .proxy
                        .as_deref(),
                    Some("http://file-canary-proxy.internal:8467")
                );
                assert!(yard_ui::palette(cx).background.l < 0.5);
            }
            #[cfg(not(feature = "dev"))]
            {
                assert!(!yard_settings::is_managed(cx, "theme", "mode"));
                assert!(!yard_settings::is_managed(cx, "network", "proxy"));
                assert!(!yard_settings::is_managed(cx, "updates", "automatic"));
                assert!(yard_settings::get::<yard_update::UpdateSettings>(cx).automatic);
                assert!(
                    yard_settings::get::<yard_shell::yard_http::NetworkSettings>(cx)
                        .proxy
                        .is_none()
                );
                let theme = yard_settings::described_sections(cx)
                    .into_iter()
                    .find(|section| section.key == "theme")
                    .expect("theme section");
                assert_eq!(theme.value["mode"], theme.defaults["mode"]);
            }
        });
        app.quit();
        app.run_until_parked();
    }
}

#[cfg(feature = "dev")]
#[gpui::test]
fn file_refuses_entries_alone_and_reports_missing_and_unreadable(cx: &mut TestAppContext) {
    for (case, body, outcome, level) in [
        (
            "partial",
            Some(
                r#"{"policies":{"ThemeMode":"INVALID_VALUE_CANARY","UNKNOWN_NAME_CANARY":true,"AutomaticUpdates":false,"ProxyUrl":"http://valid-file-proxy.internal:8459"}}"#,
            ),
            "entries-refused",
            tracing::Level::WARN,
        ),
        ("missing", None, "missing", tracing::Level::DEBUG),
        (
            "unreadable",
            Some("{broken"),
            "unreadable",
            tracing::Level::WARN,
        ),
        ("directory", None, "unreadable", tracing::Level::WARN),
    ] {
        let temp = TempDir::new();
        let policy = temp.path().join("PRIVATE_POLICY_PATH");
        if let Some(body) = body {
            fs::write(&policy, body).unwrap();
        }
        if case == "directory" {
            fs::create_dir(&policy).unwrap();
        }
        let name = "Dev File Cases";
        let _env = Environment::set("DEV_FILE_CASES_POLICY_FILE".into(), &policy);
        let mut app = cx.new_app();
        yard_log_capture::capture_logs(|trace| {
            boot(&mut app, &Paths::under(temp.path()), name);
            assert_no_yard_errors(trace, case);
            trace.assert_absent(
                &[
                    "PRIVATE_POLICY_PATH",
                    "INVALID_VALUE_CANARY",
                    "UNKNOWN_NAME_CANARY",
                    "valid-file-proxy",
                    "valid-file-proxy.internal:8459",
                ],
                case,
            );
            let group = trace
                .groups()
                .into_iter()
                .find(|g| g.target.starts_with("yard_") && g.name == "managed-config-load")
                .expect("load group");
            assert_eq!(group.fields.get("source").map(|v| text(v)), Some("file"));
            if level == tracing::Level::WARN {
                let expected = if case == "partial" {
                    "managed-config-load outcome=entries-refused accepted=2 refused=2"
                } else {
                    "managed-config-load outcome=unreadable accepted=0"
                };
                let trace_warnings: Vec<_> = trace
                    .lines_in(&group)
                    .into_iter()
                    .filter(|e| e.target.starts_with("yard_") && e.level == level)
                    .collect();
                assert!(
                    trace_warnings.is_empty(),
                    "{case}: policy warning must not be duplicated in tracing: {trace_warnings:?}"
                );
                let diagnostics: Vec<_> = trace
                    .records()
                    .into_iter()
                    .filter(|d| d.target.starts_with("yard_") && d.level == log::Level::Warn)
                    .collect();
                assert_eq!(diagnostics.len(), 1, "{case}: exactly one diagnostic WARN");
                assert_eq!(diagnostics[0].message, expected);
                assert_eq!(diagnostics[0].group, Some(group.id));
            } else {
                let events = trace.lines_in(&group);
                assert!(
                    events.iter().any(|e| e.target.starts_with("yard_")
                        && e.level == level
                        && e.fields.get("outcome").map(|v| text(v)) == Some(outcome)
                        && e.fields.get("accepted").map(|v| text(v)) == Some("0")),
                    "{case}: {events:?}"
                );
                assert!(
                    !trace
                        .records()
                        .iter()
                        .any(|d| d.target.starts_with("yard_") && d.level == log::Level::Warn)
                );
            }
        });
        app.read(|cx| {
            assert!(!yard_settings::is_managed(cx, "theme", "mode"));
            assert_eq!(
                yard_settings::is_managed(cx, "network", "proxy"),
                case == "partial"
            );
            assert_eq!(
                yard_settings::is_managed(cx, "updates", "automatic"),
                case == "partial"
            );
            if case == "partial" {
                assert!(!yard_settings::get::<yard_update::UpdateSettings>(cx).automatic);
            }
        });
        app.quit();
        app.run_until_parked();
    }
}
