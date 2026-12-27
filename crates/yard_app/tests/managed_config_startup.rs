//! Startup tests for managed-config (#36 part B) through `yard_app::init_with_backends`.
//!
//! Verifies that startup:
//! - reads the policy source once, before the first setting is used;
//! - applies policies so the theme, shared HTTP client, and `UpdateSettings` already see them;
//! - routes the shared HTTP client through a policy-locked proxy at start and after reload;
//! - keeps ordinary user settings when the policy source is unreadable;
//! - keeps the updater from starting in the real startup path when `AutomaticUpdates` is off.
//!
//! Assumed seams:
//! - `yard_settings::set_policy_source(cx: &mut gpui::App, source: Box<dyn PolicySource>)`
//!   (under `feature = "dev"`), consumed once by `yard_app` startup; absent an override,
//!   test contexts (`cx.is_test()`) use `NoPolicySource` without reading `/Library`, `HKLM`,
//!   or `/etc`.
//! - `yard_app::init_with_backends` loads policies once before section registration,
//!   registers `yard_update::UpdateSettings`, creates and reconfigures `HttpClient` with the
//!   managed proxy flag, and runs `start_update_check` when `!app.update_url.is_empty()`
//!   (skipping the updater when `!UpdateSettings::automatic`).

use gpui::{App, Global, Menu, TestAppContext};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    fs,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_app::{Application, Backends, Init, OpenUrls};
use yard_paths::Paths;
use yard_product::Product;
use yard_settings::{
    PolicyRead, PolicySource, WriteOutcome, WriteRefusal, described_sections, get, is_managed,
    set_policy_source, try_get, write, write_value,
};
use yard_shell::{
    AutostartBackend, Extension, SecretStore, TrayBackend,
    yard_http::{
        HttpClient, NetworkSettings,
        http_client::{AsyncBody, HttpClient as _, StatusCode},
        read_limited,
    },
};
use yard_update::UpdateSettings;

const FIRST_UPDATE_CHECK: Duration = Duration::from_secs(5);
const NEXT_UPDATE_CHECK: Duration = Duration::from_secs(24 * 60 * 60);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-app-managed-config-{}-{}-{nanos:x}",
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

#[derive(Clone)]
struct FakePolicySource {
    name: &'static str,
    read: PolicyRead,
    reads: Arc<AtomicUsize>,
}

impl FakePolicySource {
    fn loaded(entries: impl IntoIterator<Item = (&'static str, Value)>) -> Self {
        let map = entries
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect();
        Self {
            name: "fake-startup",
            read: PolicyRead::Loaded(map),
            reads: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn unreadable(reason: &'static str) -> Self {
        Self {
            name: "fake-startup",
            read: PolicyRead::Unreadable(reason),
            reads: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn read_count(&self) -> usize {
        self.reads.load(Ordering::SeqCst)
    }
}

impl PolicySource for FakePolicySource {
    fn name(&self) -> &'static str {
        self.name
    }

    fn read(&self) -> PolicyRead {
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.read.clone()
    }
}

fn test_app_config(update_url: &'static str) -> Application {
    Application {
        product: Product {
            name: "Managed Startup",
            version: "0.1.0",
            identifier: "test.yard.managed-startup",
        },
        url_scheme: "managed-startup",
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

#[derive(Default)]
struct StartupProbe {
    theme_managed_at_init: bool,
    updates_managed_at_init: bool,
    updates_automatic_at_init: Option<bool>,
    network_proxy_at_init: Option<String>,
    http_client: Option<HttpClient>,
}

impl Global for StartupProbe {}

fn probe_extension(cx: &mut App, extension: &Extension) {
    let theme_managed = is_managed(cx, "theme", "mode");
    let updates_managed = is_managed(cx, "updates", "automatic");
    let updates_automatic = try_get::<UpdateSettings>(cx).map(|s| s.automatic);
    let network_proxy = get::<NetworkSettings>(cx).proxy.clone();
    let http_client = extension.http_client(cx);
    cx.set_global(StartupProbe {
        theme_managed_at_init: theme_managed,
        updates_managed_at_init: updates_managed,
        updates_automatic_at_init: updates_automatic,
        network_proxy_at_init: network_proxy,
        http_client: Some(http_client),
    });
}

struct LocalHttpServer {
    addr: SocketAddr,
    hits: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl LocalHttpServer {
    fn start(body: &'static str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_thread = Arc::clone(&hits);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            for incoming in listener.incoming() {
                if stop_thread.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(mut stream) = incoming else {
                    break;
                };
                if stop_thread.load(Ordering::Relaxed) {
                    break;
                }
                let hits_req = Arc::clone(&hits_thread);
                thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 512];
                    loop {
                        match stream.read(&mut chunk) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => {
                                buf.extend_from_slice(&chunk[..n]);
                                if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                                    break;
                                }
                            }
                        }
                    }
                    hits_req.fetch_add(1, Ordering::SeqCst);
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(response.as_bytes());
                    let _ = stream.flush();
                });
            }
        });
        Self {
            addr,
            hits,
            stop,
            handle: Some(handle),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    fn hits(&self) -> usize {
        self.hits.load(Ordering::SeqCst)
    }
}

impl Drop for LocalHttpServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[gpui::test]
fn startup_reads_policies_once_before_first_setting_and_applies_theme_and_updates(
    cx: &mut TestAppContext,
) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    fs::create_dir_all(paths.settings_file().parent().unwrap()).unwrap();
    let user_bytes = r#"{"theme":{"mode":"light"},"updates":{"automatic":true}}"#;
    fs::write(paths.settings_file(), user_bytes).unwrap();

    let source = FakePolicySource::loaded([
        ("ThemeMode", json!("dark")),
        ("AutomaticUpdates", json!(false)),
    ]);
    let extensions: &[(&'static str, Init)] = &[("probe", probe_extension)];
    let open_urls = RefCell::new(OpenUrls::default());

    cx.update(|cx| {
        set_policy_source(cx, Box::new(source.clone()));
        yard_app::init_with_backends(
            cx,
            test_app_config(""),
            &paths,
            extensions,
            empty_menus,
            &open_urls,
            memory_backends(),
        );
    });

    assert_eq!(
        source.read_count(),
        1,
        "startup must read the policy source exactly once"
    );

    cx.read(|cx| {
        let probe = cx.global::<StartupProbe>();
        assert!(
            probe.theme_managed_at_init,
            "theme.mode must already be managed during extension init"
        );
        assert!(
            probe.updates_managed_at_init,
            "updates.automatic must already be managed during extension init"
        );
        assert_eq!(
            probe.updates_automatic_at_init,
            Some(false),
            "UpdateSettings must be registered and policy-overridden before extensions run"
        );

        assert!(is_managed(cx, "theme", "mode"));
        assert!(is_managed(cx, "updates", "automatic"));
        assert!(!get::<UpdateSettings>(cx).automatic);

        // Theme consumer already applied the dark policy over the user's light choice.
        assert!(
            yard_ui::palette(cx).background.l < 0.5,
            "managed ThemeMode=dark must produce a dark active theme palette"
        );
        let theme_section = described_sections(cx)
            .into_iter()
            .find(|section| section.key == "theme")
            .expect("theme section is described at startup");
        assert_eq!(theme_section.value["mode"], json!("dark"));
    });

    // Writes to locked fields are refused without touching the user file.
    let task = cx.update(|cx| write_value(cx, "theme", "mode", json!("light")));
    assert_eq!(
        settle(cx, task),
        WriteOutcome::Refused(WriteRefusal::Managed)
    );
    let task = cx.update(|cx| write::<UpdateSettings>(cx, "automatic", json!(true)));
    let _ = settle(cx, task);
    cx.read(|cx| assert!(!get::<UpdateSettings>(cx).automatic));
    assert_eq!(
        fs::read_to_string(paths.settings_file()).unwrap(),
        user_bytes
    );

    // Control: without policy, the same user file produces a light active theme.
    let control_temp = TempDir::new();
    let control_paths = Paths::under(control_temp.path());
    fs::create_dir_all(control_paths.settings_file().parent().unwrap()).unwrap();
    fs::write(control_paths.settings_file(), user_bytes).unwrap();
    let control_app = cx.new_app();
    control_app.update(|cx| {
        yard_app::init_with_backends(
            cx,
            test_app_config(""),
            &control_paths,
            &[],
            empty_menus,
            &RefCell::new(OpenUrls::default()),
            memory_backends(),
        );
    });
    control_app.read(|cx| {
        assert!(!is_managed(cx, "theme", "mode"));
        assert!(
            yard_ui::palette(cx).background.l > 0.5,
            "control run with user theme.mode=light must produce a light palette"
        );
        assert!(get::<UpdateSettings>(cx).automatic);
    });
}

#[gpui::test]
async fn startup_routes_http_client_through_managed_proxy_and_keeps_it_across_reload(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();

    let proxy = LocalHttpServer::start("via-managed-proxy");
    let origin = LocalHttpServer::start("direct-origin");
    let proxy_url = format!("http://{}", proxy.addr);

    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    fs::create_dir_all(paths.settings_file().parent().unwrap()).unwrap();
    fs::write(paths.settings_file(), r#"{"network":{"proxy":null}}"#).unwrap();

    let source = FakePolicySource::loaded([("ProxyUrl", json!(proxy_url))]);
    let extensions: &[(&'static str, Init)] = &[("probe", probe_extension)];
    let open_urls = RefCell::new(OpenUrls::default());

    let client = cx.update(|cx| {
        set_policy_source(cx, Box::new(source.clone()));
        yard_app::init_with_backends(
            cx,
            test_app_config(""),
            &paths,
            extensions,
            empty_menus,
            &open_urls,
            memory_backends(),
        );
        assert!(is_managed(cx, "network", "proxy"));
        assert_eq!(
            cx.global::<StartupProbe>().network_proxy_at_init.as_deref(),
            Some(proxy_url.as_str())
        );
        cx.global::<StartupProbe>()
            .http_client
            .clone()
            .expect("probe extension captured HTTP client")
    });
    assert_eq!(source.read_count(), 1);

    // 1. At startup, the shared HTTP client already routes through the policy proxy.
    let response = client
        .get(&origin.url("/at-start"), AsyncBody::empty(), true)
        .await
        .expect("managed proxy request succeeds at start");
    assert_eq!(response.status(), StatusCode::OK);
    let body = read_limited(response, 1024).await.unwrap();
    assert_eq!(body, b"via-managed-proxy");
    assert_eq!(proxy.hits(), 1);
    assert_eq!(origin.hits(), 0);

    // 2. An external edit to settings.json triggers watcher reload + HTTP client reconfigure,
    //    yet the managed proxy stays locked and active.
    fs::write(paths.settings_file(), r#"{"network":{"proxy":""}}"#).unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();

    let response = client
        .get(&origin.url("/after-reload"), AsyncBody::empty(), true)
        .await
        .expect("managed proxy request still routes through policy proxy after reload");
    assert_eq!(response.status(), StatusCode::OK);
    let body = read_limited(response, 1024).await.unwrap();
    assert_eq!(body, b"via-managed-proxy");
    assert_eq!(proxy.hits(), 2);
    assert_eq!(origin.hits(), 0);
    assert_eq!(source.read_count(), 1);
}

#[gpui::test]
fn startup_unreadable_policy_starts_with_ordinary_user_settings(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    fs::create_dir_all(paths.settings_file().parent().unwrap()).unwrap();
    fs::write(
        paths.settings_file(),
        r#"{"theme":{"mode":"light"},"updates":{"automatic":false}}"#,
    )
    .unwrap();

    let source = FakePolicySource::unreadable("simulated-unreadable");
    cx.update(|cx| {
        set_policy_source(cx, Box::new(source.clone()));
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

    assert_eq!(source.read_count(), 1);
    cx.read(|cx| {
        assert!(!is_managed(cx, "theme", "mode"));
        assert!(!is_managed(cx, "network", "proxy"));
        assert!(!is_managed(cx, "updates", "automatic"));
        assert!(yard_ui::palette(cx).background.l > 0.5);
        assert!(!get::<UpdateSettings>(cx).automatic);
    });
}

#[gpui::test]
fn startup_automatic_updates_off_by_policy_keeps_updater_from_starting(cx: &mut TestAppContext) {
    cx.executor().allow_parking();

    let release_json = r#"{"version":"0.1.0","url":"https://releases.example.test/app.zip","sha256":"000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f"}"#;
    let release_server = LocalHttpServer::start(release_json);
    let update_url: &'static str = Box::leak(release_server.url("/latest.json").into_boxed_str());

    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    fs::create_dir_all(paths.settings_file().parent().unwrap()).unwrap();
    fs::write(paths.settings_file(), r#"{"updates":{"automatic":true}}"#).unwrap();

    let source = FakePolicySource::loaded([("AutomaticUpdates", json!(false))]);
    let off_app = cx.new_app();
    off_app.executor().allow_parking();
    off_app.update(|cx| {
        set_policy_source(cx, Box::new(source.clone()));
        yard_app::init_with_backends(
            cx,
            test_app_config(update_url),
            &paths,
            &[],
            empty_menus,
            &RefCell::new(OpenUrls::default()),
            memory_backends(),
        );
    });
    off_app.read(|cx| {
        assert!(is_managed(cx, "updates", "automatic"));
        assert!(!get::<UpdateSettings>(cx).automatic);
    });

    off_app.run_until_parked();
    off_app.executor().advance_clock(FIRST_UPDATE_CHECK);
    off_app.run_until_parked();
    off_app.executor().advance_clock(NEXT_UPDATE_CHECK);
    off_app.run_until_parked();
    off_app.executor().advance_clock(NEXT_UPDATE_CHECK);
    off_app.run_until_parked();

    assert_eq!(
        release_server.hits(),
        0,
        "AutomaticUpdates=false by policy must keep the updater from starting in the real startup path"
    );
    off_app.quit();
    off_app.run_until_parked();

    // Control on macOS (where automatic updates run): without the policy, the same real
    // startup path starts the updater and requests `update_url` after `FIRST_UPDATE_CHECK`.
    #[cfg(target_os = "macos")]
    {
        use std::time::Instant;
        let on_temp = TempDir::new();
        let on_paths = Paths::under(on_temp.path());
        fs::create_dir_all(on_paths.settings_file().parent().unwrap()).unwrap();
        fs::write(
            on_paths.settings_file(),
            r#"{"updates":{"automatic":true}}"#,
        )
        .unwrap();

        let on_app = cx.new_app();
        on_app.executor().allow_parking();
        on_app.update(|cx| {
            yard_app::init_with_backends(
                cx,
                test_app_config(update_url),
                &on_paths,
                &[],
                empty_menus,
                &RefCell::new(OpenUrls::default()),
                memory_backends(),
            );
        });
        on_app.run_until_parked();
        on_app.executor().advance_clock(FIRST_UPDATE_CHECK);
        let deadline = Instant::now() + Duration::from_secs(5);
        while release_server.hits() == 0 && Instant::now() < deadline {
            on_app.run_until_parked();
            thread::sleep(Duration::from_millis(20));
        }
        assert!(
            release_server.hits() >= 1,
            "control startup without policy must start the updater on macOS"
        );
        on_app.quit();
        on_app.run_until_parked();
    }
}

#[gpui::test]
fn startup_without_override_in_test_context_registers_update_settings_default_on(
    cx: &mut TestAppContext,
) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());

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

    cx.read(|cx| {
        let updates = try_get::<UpdateSettings>(cx)
            .expect("UpdateSettings must be registered during startup");
        assert!(updates.automatic);
        assert!(!is_managed(cx, "updates", "automatic"));
    });
}

#[gpui::test]
fn startup_describes_updates_automatic_for_the_settings_editor(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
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
    cx.read(|cx| {
        let updates = described_sections(cx)
            .into_iter()
            .find(|section| section.key == "updates")
            .expect("startup must describe updates for the settings editor");
        assert_eq!(updates.schema["properties"]["automatic"]["type"], "boolean");
        assert_eq!(updates.defaults["automatic"], true);
        assert_eq!(updates.value["automatic"], true);
    });
}

#[gpui::test]
fn startup_writes_updates_automatic_into_settings_schema(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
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
    cx.run_until_parked();
    let schema: Value = serde_json::from_slice(
        &fs::read(paths.settings_file().with_file_name("settings.schema.json"))
            .expect("startup must write settings.schema.json"),
    )
    .unwrap();
    assert_eq!(
        schema["properties"]["updates"]["properties"]["automatic"]["type"], "boolean",
        "startup schema must include updates.automatic"
    );
}

fn settle<T: 'static>(cx: &TestAppContext, task: gpui::Task<T>) -> T {
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    slot.borrow_mut().take().expect("task did not complete")
}
