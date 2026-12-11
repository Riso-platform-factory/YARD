#![cfg(feature = "dev")]

//! Startup tests for `global_shortcuts` (#77 part B) through `yard_app::init_with_backends`.
//!
//! Verifies that:
//! - an ordinary launch (`cx.is_test() == false`) installs the system backend before
//!   extensions run (its `backend` field in `global-shortcut-register` is neither
//!   `"memory"` nor `"none"`), tested with an invalid chord so no real OS shortcut is
//!   ever registered;
//! - test-context startup (`cx.is_test() == true`) installs the memory fake before
//!   extensions run without touching host OS services;
//! - startup preserves a pre-installed backend even on non-test launch.

#[allow(dead_code)]
#[path = "../../yard_shell/tests/support/extension_data_platform.rs"]
mod platform;

use futures::FutureExt as _;
use gpui::{App, Global, Menu, TestAppContext};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};
use yard_app::{Application, Backends, Init, OpenUrls};
use yard_paths::Paths;
use yard_product::Product;
use yard_shell::{
    self as shell, AutostartBackend, Extension, GlobalShortcutBackend, GlobalShortcutChord,
    GlobalShortcutError, GlobalShortcutRegistration, SecretStore, TrayBackend,
};

static SERIAL: Mutex<()> = Mutex::new(());

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-app-global-shortcuts-{}-{}-{nanos:x}",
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

fn test_app_config() -> Application {
    Application {
        product: Product {
            name: "Global Shortcuts Startup",
            version: "0.1.0",
            identifier: "test.yard.global-shortcuts-startup",
        },
        url_scheme: "gs-startup",
        update_url: "",
        window_icon: None,
        bars: yard_app::Bars::default(),
        window: Default::default(),
    }
}

fn empty_menus(_: &Product, _: &App) -> Vec<Menu> {
    Vec::new()
}

type StartupSpan = (String, BTreeMap<String, String>);

#[derive(Clone, Default)]
struct StartupTrace(Arc<Mutex<Vec<StartupSpan>>>);

#[derive(Default)]
struct FieldMap(BTreeMap<String, String>);

impl tracing::field::Visit for FieldMap {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_bool(&mut self, field: &tracing::field::Field, value: bool) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.insert(
            field.name().to_owned(),
            format!("{value:?}").trim_matches('"').to_owned(),
        );
    }
}

impl tracing::Subscriber for StartupTrace {
    fn register_callsite(
        &self,
        _: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::sometimes()
    }

    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let mut fields = FieldMap::default();
        attributes.record(&mut fields);
        let mut spans = self.0.lock().unwrap_or_else(|e| e.into_inner());
        spans.push((attributes.metadata().name().to_owned(), fields.0));
        tracing::span::Id::from_u64(spans.len() as u64)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, _: &tracing::Event<'_>) {}
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

#[derive(Default)]
struct Probe {
    backend_present: bool,
    invalid_chord_result: Option<Result<GlobalShortcutRegistration, GlobalShortcutError>>,
    registration: Option<GlobalShortcutRegistration>,
    hits: usize,
}

impl Global for Probe {}

fn probe_system_without_registering(cx: &mut App, extension: &Extension) {
    let backend_present = shell::global_shortcuts_backend(cx).is_some();
    // An invalid chord opens `global-shortcut-register{extension, backend}` and refuses
    // before touching the OS, so no real global shortcut is ever registered on the host.
    let request = extension.register_global_shortcut(cx, "probe", "shift-f9", |_| {});
    let result = std::pin::pin!(request).now_or_never();
    let probe = cx.default_global::<Probe>();
    probe.backend_present = backend_present;
    probe.invalid_chord_result = result;
}

fn probe_memory_register(cx: &mut App, extension: &Extension) {
    let backend_present = shell::global_shortcuts_backend(cx).is_some();
    cx.default_global::<Probe>().backend_present = backend_present;
    let request = extension.register_global_shortcut(cx, "probe", "ctrl-alt-shift-f9", |cx| {
        cx.default_global::<Probe>().hits += 1;
    });
    cx.spawn(async move |cx| {
        if let Ok(reg) = request.await {
            cx.update(|cx| {
                cx.default_global::<Probe>().registration = Some(reg);
            });
        }
    })
    .detach();
}

#[test]
fn ordinary_launch_installs_system_backend_before_extensions_run() {
    let _lock = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let trace = StartupTrace::default();
    let observed_present = Arc::new(Mutex::new(false));
    let observed_err = Arc::new(Mutex::new(None));
    let observed_present_in_app = observed_present.clone();
    let observed_err_in_app = observed_err.clone();

    tracing::subscriber::with_default(trace.clone(), || {
        platform::run_with_real_worker(None, false, move |cx, control| {
            assert!(
                !cx.is_test(),
                "ordinary launch test must run with cx.is_test() == false"
            );
            let app = test_app_config();
            let extensions: &[(&'static str, Init)] =
                &[("probe", probe_system_without_registering)];
            let open_urls = RefCell::new(OpenUrls::default());
            yard_app::init_with_backends(
                cx,
                app,
                &paths,
                extensions,
                empty_menus,
                &open_urls,
                Backends {
                    secret_store: Some(SecretStore::memory()),
                    tray_backend: Some(TrayBackend::memory()),
                    autostart_backend: Some(AutostartBackend::memory()),
                },
            );
            let probe = cx.global::<Probe>();
            *observed_present_in_app
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = probe.backend_present;
            *observed_err_in_app
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = probe
                .invalid_chord_result
                .as_ref()
                .map(|res| res.as_ref().err().copied());
            control.finish();
        });
    });

    assert!(
        *observed_present.lock().unwrap_or_else(|e| e.into_inner()),
        "ordinary startup must install the system global-shortcuts backend before extensions run"
    );
    assert_eq!(
        *observed_err.lock().unwrap_or_else(|e| e.into_inner()),
        Some(Some(GlobalShortcutError::InvalidChord)),
        "invalid-chord probe must be refused before registering anything with the OS"
    );

    let spans = trace.0.lock().unwrap_or_else(|e| e.into_inner());
    let register_span = spans
        .iter()
        .find(|(name, _)| name == "global-shortcut-register")
        .unwrap_or_else(|| {
            panic!("expected global-shortcut-register span during extension init: {spans:#?}")
        });
    assert_eq!(
        register_span.1.get("extension").map(String::as_str),
        Some("probe"),
        "unexpected extension field on global-shortcut-register: {register_span:#?}"
    );
    let backend = register_span
        .1
        .get("backend")
        .map(String::as_str)
        .expect("global-shortcut-register must carry a backend field");
    assert!(
        !backend.is_empty() && backend != "memory" && backend != "none",
        "ordinary startup must install a non-memory system backend, got backend={backend:?} ({register_span:#?})"
    );
}

#[gpui::test]
fn init_in_test_context_installs_memory_backend_before_extensions(cx: &mut TestAppContext) {
    let _lock = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let app = test_app_config();
    let extensions: &[(&'static str, Init)] = &[("probe", probe_memory_register)];
    let open_urls = RefCell::new(OpenUrls::default());
    let trace = StartupTrace::default();

    tracing::subscriber::with_default(trace.clone(), || {
        cx.update(|cx| {
            yard_app::init_with_backends(
                cx,
                app,
                &paths,
                extensions,
                empty_menus,
                &open_urls,
                Backends {
                    secret_store: Some(SecretStore::memory()),
                    tray_backend: Some(TrayBackend::memory()),
                    autostart_backend: Some(AutostartBackend::memory()),
                },
            );
        });
        cx.run_until_parked();
    });

    assert!(
        cx.read(|cx| cx.global::<Probe>().backend_present),
        "test-context startup must install the global-shortcuts backend before extensions run"
    );
    assert!(
        cx.read(|cx| cx.global::<Probe>().registration.is_some()),
        "extension registration must succeed against the installed memory backend"
    );

    let backend = cx.read(|cx| {
        shell::global_shortcuts_backend(cx)
            .expect("global-shortcuts backend installed")
            .clone()
    });
    backend.press_chord("ctrl-alt-shift-f9");
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| cx.global::<Probe>().hits), 1);

    let spans = trace.0.lock().unwrap_or_else(|e| e.into_inner());
    let register_span = spans
        .iter()
        .find(|(name, _)| name == "global-shortcut-register")
        .unwrap_or_else(|| {
            panic!("expected global-shortcut-register span during extension init: {spans:#?}")
        });
    assert_eq!(
        register_span.1.get("backend").map(String::as_str),
        Some("memory"),
        "test-context startup must install the memory fake rather than touching the host: {register_span:#?}"
    );
}

#[test]
fn preinstalled_memory_backend_is_preserved_on_non_test_launch() {
    let _lock = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let trace = StartupTrace::default();
    let backend = GlobalShortcutBackend::memory();
    let backend_in_app = backend.clone();
    let observed_active = Arc::new(Mutex::new(Vec::new()));
    let observed_active_in_app = observed_active.clone();
    let observed_hits = Arc::new(Mutex::new(0usize));
    let observed_hits_in_app = observed_hits.clone();

    tracing::subscriber::with_default(trace.clone(), || {
        platform::run_with_real_worker(None, false, move |cx, control| {
            assert!(!cx.is_test());
            shell::set_global_shortcuts_backend(cx, backend_in_app.clone());
            let app = test_app_config();
            let extensions: &[(&'static str, Init)] = &[("probe", probe_memory_register)];
            let open_urls = RefCell::new(OpenUrls::default());
            yard_app::init_with_backends(
                cx,
                app,
                &paths,
                extensions,
                empty_menus,
                &open_urls,
                Backends {
                    secret_store: Some(SecretStore::memory()),
                    tray_backend: Some(TrayBackend::memory()),
                    autostart_backend: Some(AutostartBackend::memory()),
                },
            );

            cx.spawn(async move |cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(20))
                    .await;
                *observed_active_in_app
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = backend_in_app.active_chords();
                backend_in_app.press_chord("ctrl-alt-shift-f9");
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(20))
                    .await;
                let hits = cx.update(|cx| cx.global::<Probe>().hits);
                *observed_hits_in_app
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = hits;
                control.finish();
            })
            .detach();
        });
    });

    assert_eq!(
        *observed_active.lock().unwrap_or_else(|e| e.into_inner()),
        vec![GlobalShortcutChord::parse("ctrl-alt-shift-f9").unwrap()],
        "startup must keep the pre-installed memory backend active"
    );
    assert!(
        backend.active_chords().is_empty(),
        "dropping the app must release the active shortcut"
    );
    assert_eq!(
        *observed_hits.lock().unwrap_or_else(|e| e.into_inner()),
        1,
        "pressing through the pre-installed memory backend must reach the callback"
    );

    let spans = trace.0.lock().unwrap_or_else(|e| e.into_inner());
    let register_span = spans
        .iter()
        .find(|(name, _)| name == "global-shortcut-register")
        .unwrap_or_else(|| {
            panic!("expected global-shortcut-register span during extension init: {spans:#?}")
        });
    assert_eq!(
        register_span.1.get("backend").map(String::as_str),
        Some("memory"),
        "pre-installed memory backend must remain active even on non-test launch: {register_span:#?}"
    );
}
