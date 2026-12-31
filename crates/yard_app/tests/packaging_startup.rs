//! Acceptance tests for `windows-msix` part C (YARD #38): packaged run-time
//! detection and startup behavior in `yard_app`.
//!
//! Seams required in `yard_app` (defined in `crates/yard_app/src/startup.rs`,
//! re-exported at the `yard_app` crate root via `pub use startup::*;`):
//! - `Application::packaging: &'static str` (populated by `yard_app::application!()`
//!   from `env!("PRODUCT_PACKAGING")`, `"msix"` for MSIX builds or `""` otherwise).
//! - `yard_app::Packaging`:
//!   ```rust
//!   #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
//!   pub struct Packaging {
//!       pub marker: bool,
//!       pub identity: bool,
//!   }
//!   ```
//!   with:
//!   - `pub const fn is_packaged(self) -> bool` (`self.marker || self.identity`)
//!   - `pub fn detect(marker: &str) -> Self` (`marker == "msix"`, and host
//!     package-identity probe: Windows `GetCurrentPackageFullName`, always `false`
//!     on macOS and Linux)
//!   - `pub fn detect_with(marker: &str, has_package_identity: impl FnOnce() -> bool) -> Self`
//! - `#[doc(hidden)] pub fn yard_app::set_package_identity_probe(cx: &mut gpui::App, probe: impl Fn() -> bool + 'static)`:
//!   test-only override (effective when `cx.is_test()`) used by `init_app` /
//!   `init_with_backends` in place of the real OS package-identity probe.
//! - Startup behavior when `packaging.is_packaged()` is true (in `init_app`,
//!   shared by `run_application`, `init`, and `init_with_backends`):
//!   - **AppUserModelID:** `cx.set_app_identity` is NOT called (`cx.app_identity()`
//!     remains `None`); when not packaged, `init_app` calls
//!     `cx.set_app_identity(product.identifier, product.name)` (and
//!     `run_application` delegates this to `init_app` rather than calling it
//!     unconditionally beforehand).
//!   - **Updater:** does not start even when `app.update_url` is non-empty and
//!     `UpdateSettings::automatic` is `true`.
//!   - **Autostart:** when `backends.autostart_backend` is `None`, does not
//!     install `AutostartBackend::system` (the Windows Run-key backend); instead
//!     installs an unavailable backend reporting `Ok(AutostartStatus::NotSupported)`
//!     on `launch_at_login` and `Err(AutostartError::NotSupported)` (Display
//!     `"launch at login is not supported here"`) on `set_launch_at_login(true | false)`.
//!     An explicit `backends.autostart_backend: Some(...)` override is still honored.
//!   - **Paths:** settings, data, and cache keep their usual `paths` (Windows
//!     redirects them for packaged apps).
//!   - When not packaged: everything behaves as today.

use futures::FutureExt;
use gpui::{App, Global, Menu, Task, TestAppContext};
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
use yard_app::{Application, Backends, Init, OpenUrls, Packaging, set_package_identity_probe};
use yard_paths::Paths;
use yard_product::Product;
use yard_shell::{
    AutostartBackend, AutostartError, AutostartStatus, Extension, SecretStore, TrayBackend,
};

fn run_autostart(
    cx: &TestAppContext,
    task: Task<Result<AutostartStatus, AutostartError>>,
) -> Result<AutostartStatus, AutostartError> {
    cx.run_until_parked();
    task.now_or_never()
        .expect("autostart task must complete once the executor parks")
}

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
            "yard-app-packaging-{}-{}-{nanos:x}",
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

fn test_app(packaging: &'static str, update_url: &'static str) -> Application {
    Application {
        product: Product {
            name: "North Star",
            version: "1.0.0",
            identifier: "test.yard.msix",
        },
        url_scheme: "northstar",
        update_url,
        packaging,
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

struct CountingServer {
    addr: SocketAddr,
    hits: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl CountingServer {
    fn start(body: &'static str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind local test HTTP server");
        listener
            .set_nonblocking(true)
            .expect("set test server nonblocking");
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let thread_hits = hits.clone();
        let thread_stop = stop.clone();
        let handle = thread::spawn(move || {
            while !thread_stop.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
                        let mut buf = [0u8; 4096];
                        let _ = stream.read(&mut buf);
                        thread_hits.fetch_add(1, Ordering::AcqRel);
                        let response = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(response.as_bytes());
                        let _ = stream.flush();
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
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
        self.hits.load(Ordering::Acquire)
    }
}

impl Drop for CountingServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[derive(Clone)]
struct CapturedExtension(Extension);

impl Global for CapturedExtension {}

fn capture_extension(cx: &mut App, extension: &Extension) {
    cx.set_global(CapturedExtension(extension.clone()));
}

#[test]
fn packaging_truth_table_combines_marker_and_injected_identity_probe() {
    assert_eq!(
        Packaging::default(),
        Packaging {
            marker: false,
            identity: false,
        }
    );
    assert!(!Packaging::default().is_packaged());

    for (marker, identity, expected) in [
        (false, false, false),
        (true, false, true),
        (false, true, true),
        (true, true, true),
    ] {
        let p = Packaging { marker, identity };
        assert_eq!(
            p.is_packaged(),
            expected,
            "Packaging {{ marker: {marker}, identity: {identity} }}"
        );
    }

    for (marker_str, identity, expected_marker, expected_packaged) in [
        ("", false, false, false),
        ("msix", false, true, true),
        ("", true, false, true),
        ("msix", true, true, true),
        ("MSIX", false, false, false),
        ("inno", false, false, false),
        ("zip", false, false, false),
        (" msix ", false, false, false),
    ] {
        let detected = Packaging::detect_with(marker_str, || identity);
        assert_eq!(
            detected,
            Packaging {
                marker: expected_marker,
                identity,
            },
            "detect_with({marker_str:?}, {identity})"
        );
        assert_eq!(detected.is_packaged(), expected_packaged);
    }

    // Real host probe: never packaged on macOS/Linux, and unpackaged during `cargo test` on Windows.
    assert_eq!(
        Packaging::detect(""),
        Packaging {
            marker: false,
            identity: false,
        }
    );
    assert_eq!(
        Packaging::detect("msix"),
        Packaging {
            marker: true,
            identity: false,
        }
    );
    assert!(!Packaging::detect("").is_packaged());
    assert!(Packaging::detect("msix").is_packaged());
}

#[gpui::test]
fn packaged_startup_skips_app_identity_for_marker_identity_and_both(cx: &mut TestAppContext) {
    let cases = [
        ("unpackaged", "", false, true),
        ("marker-only", "msix", false, false),
        ("identity-only", "", true, false),
        ("marker-and-identity", "msix", true, false),
    ];

    for (label, marker, identity, expect_identity_set) in cases {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let app_cx = cx.new_app();
        assert_eq!(
            app_cx.app_identity(),
            None,
            "{label}: fresh TestAppContext starts with no app identity"
        );
        app_cx.update(|cx| {
            set_package_identity_probe(cx, move || identity);
            yard_app::init_with_backends(
                cx,
                test_app(marker, ""),
                &paths,
                &[],
                empty_menus,
                &RefCell::new(OpenUrls::default()),
                memory_backends(),
            );
        });

        let expected = expect_identity_set.then(|| ("test.yard.msix".into(), "North Star".into()));
        assert_eq!(
            app_cx.app_identity(),
            expected,
            "{label}: packaged startup must not set YARD's own AppUserModelID; unpackaged must set it"
        );
        app_cx.quit();
        app_cx.run_until_parked();
    }
}

#[gpui::test]
fn packaged_startup_does_not_start_updater_even_with_update_url(cx: &mut TestAppContext) {
    let release_server = CountingServer::start(r#"{"version":"1.0.0","url":"","sha256":""}"#);
    let update_url: &'static str = Box::leak(release_server.url("/latest.json").into_boxed_str());

    for (label, marker, identity) in [
        ("marker-only", "msix", false),
        ("identity-only", "", true),
        ("marker-and-identity", "msix", true),
    ] {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        fs::create_dir_all(paths.settings_file().parent().unwrap()).unwrap();
        fs::write(paths.settings_file(), r#"{"updates":{"automatic":true}}"#).unwrap();

        let packaged_app = cx.new_app();
        packaged_app.update(|cx| {
            set_package_identity_probe(cx, move || identity);
            yard_app::init_with_backends(
                cx,
                test_app(marker, update_url),
                &paths,
                &[],
                empty_menus,
                &RefCell::new(OpenUrls::default()),
                memory_backends(),
            );
        });
        packaged_app.run_until_parked();
        packaged_app.executor().advance_clock(FIRST_UPDATE_CHECK);
        packaged_app.run_until_parked();
        packaged_app.executor().advance_clock(NEXT_UPDATE_CHECK);
        packaged_app.run_until_parked();
        packaged_app.executor().advance_clock(NEXT_UPDATE_CHECK);
        packaged_app.run_until_parked();

        assert_eq!(
            release_server.hits(),
            0,
            "{label}: packaged startup must never start the updater even when update_url is set"
        );
        packaged_app.quit();
        packaged_app.run_until_parked();
    }

    // Control on macOS (where automatic updates run): unpackaged startup with the
    // same update_url DOES start the updater and requests the feed.
    #[cfg(target_os = "macos")]
    {
        use std::time::Instant;
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        fs::create_dir_all(paths.settings_file().parent().unwrap()).unwrap();
        fs::write(paths.settings_file(), r#"{"updates":{"automatic":true}}"#).unwrap();

        let control = cx.new_app();
        control.executor().allow_parking();
        control.update(|cx| {
            set_package_identity_probe(cx, || false);
            yard_app::init_with_backends(
                cx,
                test_app("", update_url),
                &paths,
                &[],
                empty_menus,
                &RefCell::new(OpenUrls::default()),
                memory_backends(),
            );
        });
        control.run_until_parked();
        control.executor().advance_clock(FIRST_UPDATE_CHECK);
        let deadline = Instant::now() + Duration::from_secs(5);
        while release_server.hits() == 0 && Instant::now() < deadline {
            control.run_until_parked();
            thread::sleep(Duration::from_millis(20));
        }
        assert!(
            release_server.hits() >= 1,
            "control unpackaged startup must start the updater on macOS"
        );
        control.quit();
        control.run_until_parked();
    }
}

#[gpui::test]
fn packaged_startup_disables_run_key_autostart_and_reports_not_supported(cx: &mut TestAppContext) {
    let extensions: &[(&'static str, Init)] = &[("probe", capture_extension)];

    for (label, marker, identity) in [
        ("marker-only", "msix", false),
        ("identity-only", "", true),
        ("marker-and-identity", "msix", true),
    ] {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let app_cx = cx.new_app();
        app_cx.update(|cx| {
            set_package_identity_probe(cx, move || identity);
            yard_app::init_with_backends(
                cx,
                test_app(marker, ""),
                &paths,
                extensions,
                empty_menus,
                &RefCell::new(OpenUrls::default()),
                Backends {
                    secret_store: Some(SecretStore::memory()),
                    tray_backend: Some(TrayBackend::memory()),
                    autostart_backend: None,
                },
            );
        });

        let (status_task, enable_task, disable_task) = app_cx.read(|cx| {
            let ext = &cx.global::<CapturedExtension>().0;
            (
                ext.launch_at_login(cx),
                ext.set_launch_at_login(true, cx),
                ext.set_launch_at_login(false, cx),
            )
        });
        assert_eq!(
            run_autostart(&app_cx, status_task),
            Ok(AutostartStatus::NotSupported),
            "{label}: packaged launch_at_login must report NotSupported without touching the Run key"
        );
        let enable_err = run_autostart(&app_cx, enable_task)
            .expect_err("packaged set_launch_at_login(true) must refuse");
        assert_eq!(enable_err, AutostartError::NotSupported, "{label}");
        assert_eq!(
            enable_err.to_string(),
            "launch at login is not supported here",
            "{label}: refusal must have a fixed reason with no path"
        );
        let disable_err = run_autostart(&app_cx, disable_task)
            .expect_err("packaged set_launch_at_login(false) must refuse");
        assert_eq!(disable_err, AutostartError::NotSupported, "{label}");
        app_cx.quit();
        app_cx.run_until_parked();
    }

    // Explicit backend override in Backends is still honored when supplied.
    {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let app_cx = cx.new_app();
        app_cx.update(|cx| {
            set_package_identity_probe(cx, || true);
            yard_app::init_with_backends(
                cx,
                test_app("msix", ""),
                &paths,
                extensions,
                empty_menus,
                &RefCell::new(OpenUrls::default()),
                memory_backends(),
            );
        });
        let initial_task = app_cx.read(|cx| cx.global::<CapturedExtension>().0.launch_at_login(cx));
        assert_eq!(
            run_autostart(&app_cx, initial_task),
            Ok(AutostartStatus::Disabled)
        );
        let enable_task = app_cx.read(|cx| {
            cx.global::<CapturedExtension>()
                .0
                .set_launch_at_login(true, cx)
        });
        assert_eq!(
            run_autostart(&app_cx, enable_task),
            Ok(AutostartStatus::Enabled)
        );
        app_cx.quit();
        app_cx.run_until_parked();
    }

    // Control unpackaged startup with `autostart_backend: None` installs the system backend.
    {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let app_cx = cx.new_app();
        app_cx.update(|cx| {
            set_package_identity_probe(cx, || false);
            yard_app::init_with_backends(
                cx,
                test_app("", ""),
                &paths,
                extensions,
                empty_menus,
                &RefCell::new(OpenUrls::default()),
                Backends {
                    secret_store: Some(SecretStore::memory()),
                    tray_backend: Some(TrayBackend::memory()),
                    autostart_backend: None,
                },
            );
        });
        let status_task = app_cx.read(|cx| cx.global::<CapturedExtension>().0.launch_at_login(cx));
        let status = run_autostart(&app_cx, status_task);
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        assert_eq!(
            status,
            Ok(AutostartStatus::Disabled),
            "unpackaged system autostart backend must report Disabled (not NotSupported) on Windows/Linux"
        );
        #[cfg(target_os = "macos")]
        assert!(
            status.is_ok(),
            "unpackaged system autostart backend on macOS must succeed without error: {status:?}"
        );
        app_cx.quit();
        app_cx.run_until_parked();
    }
}

#[gpui::test]
fn packaged_startup_keeps_usual_settings_data_and_cache_paths(cx: &mut TestAppContext) {
    let extensions: &[(&'static str, Init)] = &[("probe", capture_extension)];
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());

    cx.update(|cx| {
        set_package_identity_probe(cx, || true);
        yard_app::init_with_backends(
            cx,
            test_app("msix", ""),
            &paths,
            extensions,
            empty_menus,
            &RefCell::new(OpenUrls::default()),
            memory_backends(),
        );
    });

    let cache_dir = cx.update(|cx| {
        assert_eq!(
            yard_settings::settings_path(cx),
            Some(paths.settings_file().to_path_buf()),
            "packaged startup must keep the usual settings path"
        );
        let ext = cx.global::<CapturedExtension>().0.clone();
        ext.cache_dir(cx).expect("cache_dir should resolve")
    });
    assert!(
        cache_dir.starts_with(paths.cache_dir()),
        "packaged startup must keep the usual cache path: got {}, expected under {}",
        cache_dir.display(),
        paths.cache_dir().display()
    );

    let data_task = cx.read(|cx| cx.global::<CapturedExtension>().0.data_dir(cx));
    cx.run_until_parked();
    let data_dir = futures::executor::block_on(data_task).expect("data_dir should resolve");
    assert!(
        data_dir.starts_with(paths.data_dir()),
        "packaged startup must keep the usual data path: got {}, expected under {}",
        data_dir.display(),
        paths.data_dir().display()
    );
}
