#![cfg(feature = "dev")]

use gpui::TestAppContext;
use http_client::{AsyncBody, FakeHttpClient, Response};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_product::Product;
use yard_settings::{
    PolicyRead, PolicySource, WriteOutcome, WriteRefusal, get, init, is_managed, load,
    load_policies, register_described, reset_value, write_value,
};
use yard_shell::Extension;
use yard_update::UpdateSettings;

const URL: &str = "http://127.0.0.1:8765/latest.json";
const FIRST_CHECK: Duration = Duration::from_secs(5);
const NEXT_CHECK: Duration = Duration::from_secs(24 * 60 * 60);
#[cfg(target_os = "macos")]
const SHA256: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-update-managed-{}-{}-{nanos:x}",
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

struct FakePolicySource(PolicyRead);

impl FakePolicySource {
    fn loaded(entries: impl IntoIterator<Item = (&'static str, Value)>) -> Self {
        Self(PolicyRead::Loaded(
            entries
                .into_iter()
                .map(|(key, value)| (key.to_owned(), value))
                .collect(),
        ))
    }

    fn missing() -> Self {
        Self(PolicyRead::Missing)
    }
}

impl PolicySource for FakePolicySource {
    fn name(&self) -> &'static str {
        "fake"
    }

    fn read(&self) -> PolicyRead {
        self.0.clone()
    }
}

#[derive(Clone, Default)]
struct Requests(Arc<Mutex<Vec<String>>>);

impl Requests {
    fn client(&self, status: u16, body: impl Into<String>) -> Arc<dyn http_client::HttpClient> {
        let requests = self.clone();
        let body = body.into();
        FakeHttpClient::create(move |request| {
            requests
                .0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(request.uri().to_string());
            let body = body.clone();
            async move {
                Ok(Response::builder()
                    .status(status)
                    .body(AsyncBody::from(body))
                    .unwrap())
            }
        })
    }

    fn count(&self) -> usize {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}

fn product() -> Product {
    Product::new("yard-check", "0.1.0", "vn.risotech.yard")
}

#[cfg(target_os = "macos")]
fn release(version: &str) -> String {
    format!(
        "{{\"version\":\"{version}\",\"url\":\"https://releases.example.com/yard-check-{version}.tar.gz\",\"sha256\":\"{SHA256}\"}}"
    )
}

fn advance(cx: &mut TestAppContext, duration: Duration) {
    cx.run_until_parked();
    cx.executor().advance_clock(duration);
    cx.run_until_parked();
}

#[cfg(target_os = "macos")]
fn has_toast(window: gpui::WindowHandle<yard_shell::Shell>, cx: &mut TestAppContext) -> bool {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| yard_shell::has_toast(window, cx))
        .unwrap()
}

fn setup_update_app(
    cx: &mut TestAppContext,
    settings_path: PathBuf,
    source: &FakePolicySource,
) -> (Extension, gpui::WindowHandle<yard_shell::Shell>) {
    cx.update(|cx| {
        init(cx);
        load(cx, settings_path);
        load_policies(cx, source);
        register_described::<UpdateSettings>(cx);
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
    });
    let extension = cx.update(|cx| Extension::new(cx, "update").unwrap());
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

#[gpui::test]
fn update_settings_defaults_on_and_policy_locks_it(cx: &mut TestAppContext) {
    assert!(
        UpdateSettings::default().automatic,
        "updates.automatic must default to true"
    );

    let temp = TempDir::new();
    let absent_path = temp.path().join("absent.json");
    let default_app = cx.new_app();
    default_app.update(|cx| {
        init(cx);
        load(cx, absent_path);
        load_policies(cx, &FakePolicySource::missing());
        register_described::<UpdateSettings>(cx);
    });
    default_app.read(|cx| {
        assert!(get::<UpdateSettings>(cx).automatic);
        assert!(!is_managed(cx, "updates", "automatic"));
    });

    let path = temp.path().join("settings.json");
    fs::write(&path, r#"{"updates": {"automatic": true}}"#).unwrap();

    let source = FakePolicySource::loaded([("AutomaticUpdates", json!(false))]);
    cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        load_policies(cx, &source);
        register_described::<UpdateSettings>(cx);
    });

    cx.read(|cx| {
        assert!(!get::<UpdateSettings>(cx).automatic);
        assert!(is_managed(cx, "updates", "automatic"));
    });

    let task = cx.update(|cx| write_value(cx, "updates", "automatic", json!(true)));
    assert_eq!(
        settle(cx, task),
        WriteOutcome::Refused(WriteRefusal::Managed)
    );
    let task = cx.update(|cx| reset_value(cx, "updates", "automatic"));
    assert_eq!(
        settle(cx, task),
        WriteOutcome::Refused(WriteRefusal::Managed)
    );

    // Policy `true` overrides user `false` and locks the field.
    let path_off = temp.path().join("user-off.json");
    fs::write(&path_off, r#"{"updates": {"automatic": false}}"#).unwrap();
    let on_source = FakePolicySource::loaded([("AutomaticUpdates", json!(true))]);
    let app = cx.new_app();
    app.update(|cx| {
        init(cx);
        load(cx, path_off);
        load_policies(cx, &on_source);
        register_described::<UpdateSettings>(cx);
    });
    app.read(|cx| {
        assert!(get::<UpdateSettings>(cx).automatic);
        assert!(is_managed(cx, "updates", "automatic"));
    });
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn automatic_updates_off_by_policy_keeps_updater_from_starting(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    // Even if the user explicitly enabled updates, policy `false` keeps the updater from starting.
    fs::write(&path, r#"{"updates": {"automatic": true}}"#).unwrap();

    let source = FakePolicySource::loaded([("AutomaticUpdates", json!(false))]);
    let (extension, window) = setup_update_app(cx, path, &source);
    let requests = Requests::default();
    let client = requests.client(200, release("0.2.0"));

    cx.update(move |cx| yard_update::start(cx, &extension, product(), URL, client));
    advance(cx, FIRST_CHECK);
    advance(cx, NEXT_CHECK);
    advance(cx, NEXT_CHECK);

    assert_eq!(
        requests.count(),
        0,
        "AutomaticUpdates=false must keep the updater from starting"
    );
    assert!(!has_toast(window, cx));
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn automatic_updates_off_by_user_keeps_updater_from_starting(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    fs::write(&path, r#"{"updates": {"automatic": false}}"#).unwrap();

    let source = FakePolicySource::missing();
    let (extension, window) = setup_update_app(cx, path, &source);
    let requests = Requests::default();
    let client = requests.client(200, release("0.2.0"));

    cx.update(move |cx| yard_update::start(cx, &extension, product(), URL, client));
    advance(cx, FIRST_CHECK);
    advance(cx, NEXT_CHECK);

    assert_eq!(
        requests.count(),
        0,
        "updates.automatic=false in user settings must keep the updater from starting"
    );
    assert!(!has_toast(window, cx));
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn automatic_updates_on_by_policy_starts_with_url_and_never_without_url(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let on_source = FakePolicySource::loaded([("AutomaticUpdates", json!(true))]);

    // 1. Policy `true` overrides user `false` and starts checks when the build has an update URL.
    let path_with_url = temp.path().join("with-url.json");
    fs::write(&path_with_url, r#"{"updates": {"automatic": false}}"#).unwrap();
    let mut app_with_url = cx.new_app();
    let (extension, _window) = setup_update_app(&mut app_with_url, path_with_url, &on_source);
    let requests = Requests::default();
    let client = requests.client(200, release("0.1.0"));
    app_with_url.update(move |cx| yard_update::start(cx, &extension, product(), URL, client));
    advance(&mut app_with_url, FIRST_CHECK);
    assert_eq!(
        requests.count(),
        1,
        "AutomaticUpdates=true must allow checks when the build has an update URL"
    );

    // 2. Policy `true` never enables updates where the build has no update URL.
    let path_no_url = temp.path().join("no-url.json");
    let mut app_no_url = cx.new_app();
    let (extension, window) = setup_update_app(&mut app_no_url, path_no_url, &on_source);
    let no_url_requests = Requests::default();
    let no_url_client = no_url_requests.client(200, release("0.2.0"));
    app_no_url.update(move |cx| yard_update::start(cx, &extension, product(), "", no_url_client));
    advance(&mut app_no_url, FIRST_CHECK);
    advance(&mut app_no_url, NEXT_CHECK);
    assert_eq!(
        no_url_requests.count(),
        0,
        "AutomaticUpdates=true must never enable updates when the build has no update URL"
    );
    assert!(!has_toast(window, &mut app_no_url));
}

#[cfg(not(target_os = "macos"))]
#[gpui::test]
fn automatic_updates_on_by_policy_never_enables_updates_on_unsupported_system(
    cx: &mut TestAppContext,
) {
    let temp = TempDir::new();
    let path = temp.path().join("unsupported.json");
    let on_source = FakePolicySource::loaded([("AutomaticUpdates", json!(true))]);
    let (extension, _window) = setup_update_app(cx, path, &on_source);
    let requests = Requests::default();
    let client = requests.client(200, "{}");

    cx.update(move |cx| {
        yard_update::start(cx, &extension, product(), URL, client.clone());
        yard_update::start(cx, &extension, product(), "", client);
    });
    advance(cx, FIRST_CHECK);
    advance(cx, NEXT_CHECK);
    assert_eq!(
        requests.count(),
        0,
        "AutomaticUpdates=true must never enable updates on a system that has none"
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
