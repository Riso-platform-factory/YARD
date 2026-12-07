#![cfg(feature = "dev")]

//! Startup tests for `dock_taskbar` (#72 part A) through `yard_app::init_with_backends`.
//!
//! Verifies that:
//! - an ordinary default-feature launch (`cx.is_test() == false`) with no
//!   review entry point installs no native dock-taskbar backend;
//! - test-context startup (`cx.is_test() == true`) installs the memory fake
//!   before extensions run without touching host OS services;
//! - a pre-installed backend (such as one installed by a review setup hook or
//!   a test fixture) is respected before extensions run.

#[allow(dead_code)]
#[path = "../../yard_shell/tests/support/extension_data_platform.rs"]
mod platform;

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
    self as shell, AutostartBackend, DockTaskbarBackend, DockTaskbarResult, DockTaskbarUnavailable,
    Extension, SecretStore, TaskbarProgress, TrayBackend,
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
            "yard-app-dock-taskbar-{}-{}-{nanos:x}",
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
            name: "Dock Taskbar Startup",
            version: "0.1.0",
            identifier: "test.yard.dock-taskbar-startup",
        },
        url_scheme: "dt-startup",
        update_url: "",
        window_icon: None,
        bars: yard_app::Bars::default(),
        window: Default::default(),
    }
}

fn empty_menus(_: &Product, _: &App) -> Vec<Menu> {
    Vec::new()
}

#[derive(Default)]
struct Probe {
    badge_result: Option<DockTaskbarResult>,
    progress_result: Option<DockTaskbarResult>,
}

impl Global for Probe {}

fn probe_extension(cx: &mut App, extension: &Extension) {
    let badge_task = extension.set_dock_badge(3, cx);
    let progress_task = extension.set_taskbar_progress(TaskbarProgress::Normal(40), cx);
    cx.spawn(async move |cx| {
        let badge_result = badge_task.await;
        let progress_result = progress_task.await;
        cx.update(|cx| {
            let probe = cx.default_global::<Probe>();
            probe.badge_result = Some(badge_result);
            probe.progress_result = Some(progress_result);
        });
    })
    .detach();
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

#[gpui::test]
fn preinstalled_fake_backend_is_ready_before_extensions_run(cx: &mut TestAppContext) {
    let _lock = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let app = test_app_config();
    let extensions: &[(&'static str, Init)] = &[("probe", probe_extension)];
    let open_urls = RefCell::new(OpenUrls::default());
    let backend = DockTaskbarBackend::memory();

    cx.update(|cx| {
        shell::set_dock_taskbar_backend(cx, backend.clone());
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

    assert_eq!(
        cx.read(|cx| cx.global::<Probe>().badge_result),
        Some(DockTaskbarResult::Submitted),
        "extension must be able to set the dock badge during init"
    );
    assert_eq!(
        cx.read(|cx| cx.global::<Probe>().progress_result),
        Some(DockTaskbarResult::Submitted),
        "extension must be able to set taskbar progress during init"
    );
    assert_eq!(
        backend.badge(),
        3,
        "startup must keep the pre-installed fake backend active for extensions"
    );
    assert_eq!(backend.progress(), TaskbarProgress::Normal(40));
}

#[gpui::test]
fn init_in_test_context_installs_memory_backend_before_extensions_without_touching_host(
    cx: &mut TestAppContext,
) {
    let _lock = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let app = test_app_config();
    let extensions: &[(&'static str, Init)] = &[("probe", probe_extension)];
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

    assert_eq!(
        cx.read(|cx| cx.global::<Probe>().badge_result),
        Some(DockTaskbarResult::Submitted),
        "test-context startup must install dock-taskbar backend before extensions run"
    );
    assert_eq!(
        cx.read(|cx| cx.global::<Probe>().progress_result),
        Some(DockTaskbarResult::Submitted)
    );

    let spans = trace.0.lock().unwrap_or_else(|e| e.into_inner());
    let badge_span = spans
        .iter()
        .find(|(name, _)| name == "dock-badge-set")
        .unwrap_or_else(|| {
            panic!("expected dock-badge-set span during extension init: {spans:#?}")
        });
    assert_eq!(
        badge_span.1.get("backend").map(String::as_str),
        Some("memory"),
        "test-context startup must install the memory fake rather than touching the host: {badge_span:#?}"
    );
}

#[test]
fn ordinary_default_feature_launch_without_review_installs_no_native_backend() {
    let _lock = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let observed_backend = Arc::new(Mutex::new(None::<Option<String>>));
    let observed_results = Arc::new(Mutex::new(
        None::<(Option<DockTaskbarResult>, Option<DockTaskbarResult>)>,
    ));
    let observed_backend_in_app = observed_backend.clone();
    let observed_results_in_app = observed_results.clone();

    platform::run_with_real_worker(None, false, move |cx, control| {
        assert!(
            !cx.is_test(),
            "ordinary launch regression must run with cx.is_test() == false"
        );
        let app = test_app_config();
        let extensions: &[(&'static str, Init)] = &[("probe", probe_extension)];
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
        let backend_debug = shell::dock_taskbar_backend(cx).map(|backend| format!("{backend:?}"));
        *observed_backend_in_app
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(backend_debug);

        cx.spawn(async move |cx| {
            // Yield once so probe_extension's spawned task records its immediate NoBackend results.
            cx.background_executor()
                .timer(std::time::Duration::from_millis(20))
                .await;
            let results = cx.update(|cx| {
                let probe = cx.try_global::<Probe>();
                (
                    probe.and_then(|p| p.badge_result),
                    probe.and_then(|p| p.progress_result),
                )
            });
            *observed_results_in_app
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(results);
            control.finish();
        })
        .detach();
    });

    assert_eq!(
        *observed_backend.lock().unwrap_or_else(|e| e.into_inner()),
        Some(None),
        "ordinary default-feature launch with no review must install no native dock-taskbar backend"
    );
    assert_eq!(
        *observed_results.lock().unwrap_or_else(|e| e.into_inner()),
        Some((
            Some(DockTaskbarResult::Unavailable(
                DockTaskbarUnavailable::NoBackend
            )),
            Some(DockTaskbarResult::Unavailable(
                DockTaskbarUnavailable::NoBackend
            )),
        )),
        "without a review backend installed, extension writes on an ordinary launch must report NoBackend"
    );
}

#[test]
fn review_setup_backend_is_preserved_on_non_test_launch() {
    let _lock = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let observed_backend = Arc::new(Mutex::new(None::<Option<String>>));
    let observed_results = Arc::new(Mutex::new(
        None::<(Option<DockTaskbarResult>, Option<DockTaskbarResult>)>,
    ));
    let observed_state = Arc::new(Mutex::new(None::<(u32, TaskbarProgress)>));
    let observed_backend_in_app = observed_backend.clone();
    let observed_results_in_app = observed_results.clone();
    let observed_state_in_app = observed_state.clone();

    platform::run_with_real_worker(None, false, move |cx, control| {
        assert!(
            !cx.is_test(),
            "review setup regression must run with cx.is_test() == false"
        );
        // Mirror `yard::dev::install_backends` running before `init_app`, using a memory fake
        // so the test never touches host OS services.
        let backend = DockTaskbarBackend::memory();
        shell::set_dock_taskbar_backend(cx, backend.clone());

        let app = test_app_config();
        let extensions: &[(&'static str, Init)] = &[("probe", probe_extension)];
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
        let backend_debug =
            shell::dock_taskbar_backend(cx).map(|installed| format!("{installed:?}"));
        *observed_backend_in_app
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(backend_debug);

        cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(20))
                .await;
            let results = cx.update(|cx| {
                let probe = cx.try_global::<Probe>();
                (
                    probe.and_then(|p| p.badge_result),
                    probe.and_then(|p| p.progress_result),
                )
            });
            *observed_results_in_app
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(results);
            *observed_state_in_app
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some((backend.badge(), backend.progress()));
            control.finish();
        })
        .detach();
    });

    assert_eq!(
        *observed_backend.lock().unwrap_or_else(|e| e.into_inner()),
        Some(Some(format!("{:?}", DockTaskbarBackend::memory()))),
        "a backend installed by the review setup hook before init_app must be preserved"
    );
    assert_eq!(
        *observed_results.lock().unwrap_or_else(|e| e.into_inner()),
        Some((
            Some(DockTaskbarResult::Submitted),
            Some(DockTaskbarResult::Submitted),
        )),
        "extension writes on a review launch with an installed backend must succeed"
    );
    assert_eq!(
        *observed_state.lock().unwrap_or_else(|e| e.into_inner()),
        Some((3, TaskbarProgress::Normal(40)))
    );
}
