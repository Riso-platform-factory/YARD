#![cfg(feature = "dev")]

//! Startup tests for `system_events` (#71 part A) through `yard_app::init_with_backends`.
//!
//! Verifies that the system-events service is installed before extensions run,
//! that a pre-installed fake backend is respected without touching the host,
//! and that test-context startup defaults to the memory backend rather than
//! touching host OS services.

use gpui::{App, Global, Menu, Subscription, TestAppContext};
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
    self as shell, AutostartBackend, Extension, NetworkStatus, PowerSource, SecretStore,
    SystemEvent, SystemEventsBackend, SystemReading, SystemState, TrayBackend,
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
            "yard-app-system-events-{}-{}-{nanos:x}",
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
            name: "System Events Startup",
            version: "0.1.0",
            identifier: "test.yard.system-events-startup",
        },
        url_scheme: "se-startup",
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
    state_at_init: Option<SystemState>,
    events: Vec<SystemEvent>,
    _subscription: Option<Subscription>,
}

impl Global for Probe {}

fn probe_extension(cx: &mut App, extension: &Extension) {
    let state = extension.system_state(cx);
    let sub = extension.observe_system_events(cx, |event, cx| {
        cx.default_global::<Probe>().events.push(event);
    });
    let probe = cx.default_global::<Probe>();
    probe.state_at_init = Some(state);
    probe._subscription = Some(sub);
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
fn preinstalled_fake_service_is_ready_before_extensions_run(cx: &mut TestAppContext) {
    let _lock = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let app = test_app_config();
    let extensions: &[(&'static str, Init)] = &[("probe", probe_extension)];
    let open_urls = RefCell::new(OpenUrls::default());

    let initial = SystemState {
        power_source: SystemReading::Available(PowerSource::Battery),
        power_saver: SystemReading::Available(true),
        network: SystemReading::Available(NetworkStatus::Online),
        sleep_events: SystemReading::Available(()),
        display_events: SystemReading::Available(()),
    };
    let backend = SystemEventsBackend::memory().with_initial_state(initial);

    cx.update(|cx| {
        shell::set_system_events_backend(cx, backend.clone());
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
        assert_eq!(
            cx.global::<Probe>().state_at_init,
            Some(initial),
            "extension must observe the installed system-events state during init"
        );
    });

    backend.emit_power_source(SystemReading::Available(PowerSource::External));
    backend.emit_will_sleep();
    cx.run_until_parked();

    assert_eq!(
        cx.read(|cx| cx.global::<Probe>().events.clone()),
        vec![
            SystemEvent::PowerSourceChanged(SystemReading::Available(PowerSource::External)),
            SystemEvent::WillSleep,
        ],
        "startup must keep the pre-installed fake backend active for observers registered in init"
    );
}

#[gpui::test]
fn init_in_test_context_installs_memory_service_before_extensions_without_touching_host(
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
            assert!(
                cx.global::<Probe>().state_at_init.is_some(),
                "extension init must succeed reading system_state"
            );
        });
    });

    let spans = trace.0.lock().unwrap_or_else(|e| e.into_inner());
    let start_pos = spans
        .iter()
        .position(|(name, _)| name == "system-events-start")
        .unwrap_or_else(|| panic!("expected system-events-start span during init: {spans:#?}"));
    let ext_pos = spans
        .iter()
        .position(|(name, _)| name == "extension-init")
        .unwrap_or_else(|| panic!("expected extension-init span during init: {spans:#?}"));

    assert!(
        start_pos < ext_pos,
        "system-events-start (index {start_pos}) must run before extension-init (index {ext_pos}): {spans:#?}"
    );
    assert_eq!(
        spans[start_pos].1.get("backend").map(String::as_str),
        Some("memory"),
        "test-context startup must install the memory fake rather than touching the host: {:#?}",
        spans[start_pos]
    );
}
