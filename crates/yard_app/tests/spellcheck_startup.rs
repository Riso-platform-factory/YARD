//! Startup tests for `spellcheck` (#78 part B) through `yard_app::init_with_backends`.
//!
//! Verifies that:
//! - an ordinary launch (`cx.is_test() == false`) on the main thread initializes
//!   AppKit `NSSpellChecker` on macOS (`yard_ui::init_spellcheck`), installs
//!   `SpellcheckBackend::system()` before extensions run, and never touches the
//!   system's dictionary;
//! - an ordinary launch preserves a pre-installed backend while still installing
//!   `paths.data_dir()` for the app's word list before extensions run;
//! - test-context startup (`cx.is_test() == true`) installs the memory fake and
//!   `paths.data_dir()` before extensions run without touching host OS services.
//!
//! Assumed seam in `yard_ui`:
//! - `#[doc(hidden)] pub fn spellcheck_backend(cx: &App) -> Option<&SpellcheckBackend>`

#[allow(dead_code)]
#[path = "../../yard_shell/tests/support/extension_data_platform.rs"]
mod platform;

fn main() {
    scenarios::run();
}

mod scenarios {
    use super::platform;
    use gpui::{
        App, AppContext as _, Entity, Global, Menu, SharedString, Task, TestAppContext,
        TestDispatcher,
    };

    const CHILD_ENV: &str = "YARD_SPELLCHECK_STARTUP_CHILD";
    const CHILD_PREINSTALLED_SYSTEM: &str = "preinstalled_system";

    pub(super) fn run() {
        if let Ok(child) = std::env::var(CHILD_ENV) {
            match child.as_str() {
                CHILD_PREINSTALLED_SYSTEM => {
                    preinstalled_system_backend_child();
                    return;
                }
                other => panic!("unknown {CHILD_ENV} scenario: {other:?}"),
            }
        }
        let scenarios: [(&str, fn()); 4] = [
            (
                "ordinary_launch_installs_system_backend_and_initializes_appkit_on_main_thread",
                ordinary_launch_installs_system_backend_and_initializes_appkit_on_main_thread,
            ),
            (
                "ordinary_launch_with_preinstalled_system_backend_initializes_appkit_in_fresh_process",
                ordinary_launch_with_preinstalled_system_backend_initializes_appkit_in_fresh_process,
            ),
            (
                "ordinary_launch_preserves_preinstalled_backend_and_installs_data_dir",
                ordinary_launch_preserves_preinstalled_backend_and_installs_data_dir,
            ),
            (
                "init_in_test_context_installs_memory_backend_and_data_dir_before_extensions",
                || {
                    let mut cx = TestAppContext::build(TestDispatcher::new(0), None);
                    init_in_test_context_installs_memory_backend_and_data_dir_before_extensions(
                        &mut cx,
                    );
                },
            ),
        ];
        for (name, run) in scenarios {
            println!("test {name}");
            run();
            println!("test {name} ... ok");
        }
    }
    use std::{
        cell::RefCell,
        collections::BTreeMap,
        fs,
        future::Future,
        path::{Path, PathBuf},
        pin::pin,
        sync::{
            Arc, Mutex,
            atomic::{AtomicU64, Ordering},
        },
        task::{Context as TaskContext, Poll},
        thread,
        time::{Duration, Instant, SystemTime, UNIX_EPOCH},
    };
    use yard_app::{Application, Backends, Init, OpenUrls};
    use yard_paths::Paths;
    use yard_product::Product;
    use yard_shell::{AutostartBackend, Extension, SecretStore, TrayBackend};
    use yard_ui::{
        SPELLCHECK_DELAY, Spellcheck, SpellcheckBackend, SpellcheckError, SpellcheckField,
        SpellcheckOp, SpellcheckStatus, SpellcheckUnavailable, set_spellcheck_backend,
        spellcheck_backend, spellcheck_languages,
    };

    const TIMEOUT: Duration = Duration::from_secs(10);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |since| since.as_nanos());
            let path = std::env::temp_dir().join(format!(
                "yard-app-spellcheck-{}-{}-{nanos:x}",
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
                name: "Spellcheck Startup",
                version: "0.1.0",
                identifier: "test.yard.spellcheck-startup",
            },
            url_scheme: "sc-startup",
            update_url: "",
            packaging: "",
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
    struct SystemProbe {
        backend_debug: Option<String>,
        discover_task: Option<Task<Result<Vec<SharedString>, SpellcheckUnavailable>>>,
    }

    impl Global for SystemProbe {}

    fn probe_system_extension(cx: &mut App, _: &Extension) {
        let backend_debug = spellcheck_backend(cx).map(|backend| format!("{backend:?}"));
        let discover_task = Some(spellcheck_languages(cx));
        let probe = cx.default_global::<SystemProbe>();
        probe.backend_debug = backend_debug;
        probe.discover_task = discover_task;
    }

    #[derive(Default)]
    struct MemoryProbe {
        backend_debug: Option<String>,
        field: Option<Entity<SpellcheckField>>,
    }

    impl Global for MemoryProbe {}

    fn probe_memory_extension(cx: &mut App, _: &Extension) {
        let backend_debug = spellcheck_backend(cx).map(|backend| format!("{backend:?}"));
        if let Some(backend) = spellcheck_backend(cx).cloned() {
            backend.set_languages(&["en-US"]);
            backend.misspell("en-US", "speling", &["spelling"]);
        }
        let field = cx.new(|cx| SpellcheckField::new(Spellcheck::Language("en-US".into()), cx));
        let probe = cx.default_global::<MemoryProbe>();
        probe.backend_debug = backend_debug;
        probe.field = Some(field);
    }

    fn expected_system_backend_name() -> &'static str {
        if cfg!(target_os = "macos") {
            "macos"
        } else if cfg!(target_os = "windows") {
            "windows"
        } else if cfg!(target_os = "linux") {
            "linux"
        } else {
            "unsupported"
        }
    }

    fn resolve_test_task<T: 'static>(cx: &mut TestAppContext, task: Task<T>) -> T {
        let mut task = pin!(task);
        let waker = futures::task::noop_waker();
        let deadline = Instant::now() + TIMEOUT;
        loop {
            cx.run_until_parked();
            if let Poll::Ready(value) = task.as_mut().poll(&mut TaskContext::from_waker(&waker)) {
                return value;
            }
            assert!(Instant::now() < deadline, "timed out resolving task");
            thread::sleep(Duration::from_millis(2));
        }
    }

    fn wait_until(
        cx: &mut TestAppContext,
        what: &str,
        mut done: impl FnMut(&mut TestAppContext) -> bool,
    ) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            thread::sleep(Duration::from_millis(2));
        }
    }

    fn ordinary_launch_installs_system_backend_and_initializes_appkit_on_main_thread() {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let trace = StartupTrace::default();
        let observed_backend = Arc::new(Mutex::new(None::<String>));
        let observed_languages = Arc::new(Mutex::new(
            None::<Result<Vec<SharedString>, SpellcheckUnavailable>>,
        ));
        let observed_backend_in_app = observed_backend.clone();
        let observed_languages_in_app = observed_languages.clone();

        tracing::subscriber::with_default(trace.clone(), || {
            platform::run_with_real_worker(None, false, move |cx, control| {
                assert!(
                    !cx.is_test(),
                    "ordinary launch test must run with cx.is_test() == false"
                );
                let app = test_app_config();
                let extensions: &[(&'static str, Init)] = &[("probe", probe_system_extension)];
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

                let (backend_debug, discover_task) = {
                    let probe = cx.global_mut::<SystemProbe>();
                    (probe.backend_debug.take(), probe.discover_task.take())
                };
                *observed_backend_in_app
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = backend_debug;

                cx.spawn(async move |_| {
                    let result = discover_task.expect("extension started discovery").await;
                    *observed_languages_in_app
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()) = Some(result);
                    control.finish();
                })
                .detach();
            });
        });

        let expected_name = expected_system_backend_name();
        let backend_debug = observed_backend
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .expect("ordinary startup must install the spellcheck backend before extensions run");
        assert!(
            backend_debug.contains(expected_name) && !backend_debug.contains("memory"),
            "expected system backend ({expected_name}) on ordinary launch, got {backend_debug:?}"
        );

        let result = observed_languages
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .expect("discovery task must complete");
        if cfg!(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux"
        )) {
            assert!(
                result.is_ok(),
                "ordinary main-thread startup must initialize the native spell checker (macOS AppKit NSSpellChecker / Windows ISpellChecker / Linux Hunspell), got {result:?}"
            );
        } else {
            assert_eq!(result, Err(SpellcheckUnavailable::UnsupportedSystem));
        }

        let spans = trace.0.lock().unwrap_or_else(|e| e.into_inner());
        let discover_span = spans
            .iter()
            .find(|(name, _)| name == "spellcheck-discover")
            .unwrap_or_else(|| {
                panic!("expected spellcheck-discover span during ordinary launch: {spans:#?}")
            });
        assert_eq!(
            discover_span.1.get("backend").map(String::as_str),
            Some(expected_name),
            "ordinary launch must route discovery through the system backend: {discover_span:#?}"
        );
    }

    fn ordinary_launch_with_preinstalled_system_backend_initializes_appkit_in_fresh_process() {
        let exe = std::env::current_exe().expect("current test binary path");
        let output = std::process::Command::new(exe)
            .env(CHILD_ENV, CHILD_PREINSTALLED_SYSTEM)
            .output()
            .expect("spawn fresh process for preinstalled system backend scenario");
        assert!(
            output.status.success(),
            "fresh-process preinstalled system backend scenario failed (status={}):\n--- stdout ---\n{}\n--- stderr ---\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
    }

    fn preinstalled_system_backend_child() {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let trace = StartupTrace::default();
        let observed_backend = Arc::new(Mutex::new(None::<String>));
        let observed_languages = Arc::new(Mutex::new(
            None::<Result<Vec<SharedString>, SpellcheckUnavailable>>,
        ));
        let observed_check_suggest = Arc::new(Mutex::new(
            None::<(Vec<std::ops::Range<usize>>, Vec<SharedString>)>,
        ));
        let observed_backend_in_app = observed_backend.clone();
        let observed_languages_in_app = observed_languages.clone();
        let observed_check_suggest_in_app = observed_check_suggest.clone();

        tracing::subscriber::with_default(trace.clone(), || {
            platform::run_with_real_worker(None, false, move |cx, control| {
                assert!(
                    !cx.is_test(),
                    "preinstalled system backend scenario must run with cx.is_test() == false"
                );
                set_spellcheck_backend(cx, SpellcheckBackend::system());
                let app = test_app_config();
                let extensions: &[(&'static str, Init)] = &[("probe", probe_system_extension)];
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

                let (backend_debug, discover_task) = {
                    let probe = cx.global_mut::<SystemProbe>();
                    (probe.backend_debug.take(), probe.discover_task.take())
                };
                *observed_backend_in_app
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = backend_debug;

                cx.spawn(async move |cx| {
                    let result = discover_task.expect("extension started discovery").await;
                    let english = result.as_ref().ok().and_then(|langs| {
                        langs
                            .iter()
                            .find(|tag| {
                                tag.as_ref() == "en-US"
                                    || tag.as_ref() == "en_US"
                                    || tag.as_ref() == "en"
                                    || tag.starts_with("en-")
                                    || tag.starts_with("en_")
                            })
                            .cloned()
                    });
                    *observed_languages_in_app
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()) = Some(result);

                    // Check and suggest only — never learn or touch the system dictionary.
                    if cfg!(any(target_os = "macos", target_os = "windows"))
                        && let Some(tag) = english
                    {
                        let field = cx.update(|cx| {
                            cx.new(|cx| SpellcheckField::new(Spellcheck::Language(tag), cx))
                        });
                        let deadline = Instant::now() + TIMEOUT;
                        loop {
                            let ready = cx.update(|cx| {
                                matches!(
                                    field.read(cx).status(),
                                    SpellcheckStatus::Available { .. }
                                )
                            });
                            if ready {
                                break;
                            }
                            assert!(
                                Instant::now() < deadline,
                                "timed out waiting for preinstalled system backend field to resolve English"
                            );
                            cx.background_executor()
                                .timer(Duration::from_millis(5))
                                .await;
                        }

                        cx.update(|cx| {
                            field.update(cx, |f, cx| f.set_text("speling".to_owned(), cx))
                        });
                        cx.background_executor()
                            .timer(SPELLCHECK_DELAY + Duration::from_millis(50))
                            .await;

                        let (marks, target) = loop {
                            let state = cx.update(|cx| {
                                let f = field.read(cx);
                                (f.misspellings().to_vec(), f.action_target(0..7))
                            });
                            if let Some(target) = state.1 {
                                break (state.0, target);
                            }
                            assert!(
                                Instant::now() < deadline,
                                "timed out waiting for native check of 'speling'"
                            );
                            cx.background_executor()
                                .timer(Duration::from_millis(5))
                                .await;
                        };
                        let suggest_task =
                            cx.update(|cx| field.update(cx, |f, cx| f.suggestions(&target, cx)));
                        let suggestions = suggest_task.await;
                        *observed_check_suggest_in_app
                            .lock()
                            .unwrap_or_else(|e| e.into_inner()) = Some((marks, suggestions));
                    }

                    control.finish();
                })
                .detach();
            });
        });

        let expected_name = expected_system_backend_name();
        let backend_debug = observed_backend
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .expect("preinstalled system backend must remain installed for extensions");
        assert!(
            backend_debug.contains(expected_name) && !backend_debug.contains("memory"),
            "expected preinstalled system backend ({expected_name}) to be preserved, got {backend_debug:?}"
        );

        let result = observed_languages
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .expect("discovery task must complete");
        if cfg!(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux"
        )) {
            assert!(
                result.is_ok(),
                "ordinary main-thread startup must initialize the native spell checker even when SpellcheckBackend::system() was preinstalled, got {result:?}"
            );
            if let Some((marks, suggestions)) = observed_check_suggest
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
            {
                assert_eq!(
                    marks,
                    vec![0..7],
                    "preinstalled system backend must flag 'speling' at 0..7"
                );
                assert!(
                    suggestions
                        .iter()
                        .any(|s| s.as_ref().eq_ignore_ascii_case("spelling")),
                    "preinstalled system backend suggestions for 'speling' must include 'spelling', got {suggestions:?}"
                );
            }
        } else {
            assert_eq!(result, Err(SpellcheckUnavailable::UnsupportedSystem));
        }

        let spans = trace.0.lock().unwrap_or_else(|e| e.into_inner());
        let discover_span = spans
            .iter()
            .find(|(name, _)| name == "spellcheck-discover")
            .unwrap_or_else(|| {
                panic!(
                    "expected spellcheck-discover span for preinstalled system backend: {spans:#?}"
                )
            });
        assert_eq!(
            discover_span.1.get("backend").map(String::as_str),
            Some(expected_name),
            "preinstalled system backend must route discovery through {expected_name}: {discover_span:#?}"
        );
    }

    fn ordinary_launch_preserves_preinstalled_backend_and_installs_data_dir() {
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let paths_in_app = paths.clone();
        let trace = StartupTrace::default();
        let backend = SpellcheckBackend::memory();
        let backend_in_app = backend.clone();
        let observed_backend = Arc::new(Mutex::new(None::<String>));
        let observed_learn = Arc::new(Mutex::new(None::<Result<(), SpellcheckError>>));
        let observed_backend_in_app = observed_backend.clone();
        let observed_learn_in_app = observed_learn.clone();

        tracing::subscriber::with_default(trace.clone(), || {
            platform::run_with_real_worker(None, false, move |cx, control| {
                assert!(!cx.is_test());
                set_spellcheck_backend(cx, backend_in_app.clone());
                let app = test_app_config();
                let extensions: &[(&'static str, Init)] = &[("probe", probe_memory_extension)];
                let open_urls = RefCell::new(OpenUrls::default());
                yard_app::init_with_backends(
                    cx,
                    app,
                    &paths_in_app,
                    extensions,
                    empty_menus,
                    &open_urls,
                    Backends {
                        secret_store: Some(SecretStore::memory()),
                        tray_backend: Some(TrayBackend::memory()),
                        autostart_backend: Some(AutostartBackend::memory()),
                    },
                );

                let (backend_debug, field) = {
                    let probe = cx.global_mut::<MemoryProbe>();
                    (probe.backend_debug.take(), probe.field.clone().unwrap())
                };
                *observed_backend_in_app
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = backend_debug;

                cx.spawn(async move |cx| {
                    let deadline = Instant::now() + TIMEOUT;
                    loop {
                        let ready = cx.update(|cx| {
                            field.read(cx).status()
                                == SpellcheckStatus::Available {
                                    language: "en-US".into(),
                                }
                        });
                        if ready {
                            break;
                        }
                        assert!(
                            Instant::now() < deadline,
                            "timed out waiting for field status"
                        );
                        cx.background_executor()
                            .timer(Duration::from_millis(5))
                            .await;
                    }
                    cx.update(|cx| field.update(cx, |f, cx| f.set_text("speling".to_owned(), cx)));
                    cx.background_executor()
                        .timer(SPELLCHECK_DELAY + Duration::from_millis(50))
                        .await;
                    let target = loop {
                        let target = cx.update(|cx| field.read(cx).action_target(0..7));
                        if let Some(target) = target {
                            break target;
                        }
                        assert!(
                            Instant::now() < deadline,
                            "timed out waiting for misspelling"
                        );
                        cx.background_executor()
                            .timer(Duration::from_millis(5))
                            .await;
                    };
                    let learn_task =
                        cx.update(|cx| field.update(cx, |f, cx| f.learn_word(&target, cx)));
                    let result = learn_task.await;
                    *observed_learn_in_app
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()) = Some(result);
                    control.finish();
                })
                .detach();
            });
        });

        let backend_debug = observed_backend
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .expect("pre-installed backend must be visible to extensions");
        assert!(
            backend_debug.contains("memory"),
            "startup must preserve pre-installed memory backend even on non-test launch: {backend_debug:?}"
        );
        assert_eq!(
            *observed_learn.lock().unwrap_or_else(|e| e.into_inner()),
            Some(Ok(())),
            "startup must install paths.data_dir() so Learn succeeds"
        );

        let word_list = paths.data_dir().join("spellcheck").join("en-US.json");
        let contents = fs::read_to_string(&word_list)
            .unwrap_or_else(|err| panic!("expected app word list at {word_list:?}: {err}"));
        assert!(
            contents.contains("speling"),
            "app word list under paths.data_dir() must contain the learned word: {contents:?}"
        );
        assert!(
            backend
                .calls()
                .iter()
                .all(|call| !matches!(call.op, SpellcheckOp::SystemDictionary)),
            "learning must never touch the system dictionary"
        );

        let spans = trace.0.lock().unwrap_or_else(|e| e.into_inner());
        let discover_span = spans
            .iter()
            .find(|(name, _)| name == "spellcheck-discover")
            .unwrap_or_else(|| panic!("expected spellcheck-discover span: {spans:#?}"));
        assert_eq!(
            discover_span.1.get("backend").map(String::as_str),
            Some("memory"),
            "pre-installed memory backend must handle discovery: {discover_span:#?}"
        );
    }

    fn init_in_test_context_installs_memory_backend_and_data_dir_before_extensions(
        cx: &mut TestAppContext,
    ) {
        cx.executor().allow_parking();
        let temp = TempDir::new();
        let paths = Paths::under(temp.path());
        let app = test_app_config();
        let extensions: &[(&'static str, Init)] = &[("probe", probe_memory_extension)];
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

            let backend_debug = cx
            .read(|cx| cx.global::<MemoryProbe>().backend_debug.clone())
            .expect(
                "test-context startup must install the spellcheck backend before extensions run",
            );
            assert!(
                backend_debug.contains("memory"),
                "test-context startup must install the memory backend, got {backend_debug:?}"
            );

            let langs_task = cx.update(spellcheck_languages);
            assert_eq!(
                resolve_test_task(cx, langs_task),
                Ok(vec![SharedString::from("en-US")])
            );

            let field = cx.read(|cx| cx.global::<MemoryProbe>().field.clone().unwrap());
            wait_until(cx, "en-US status", |cx| {
                field.read_with(cx, |f, _| f.status())
                    == SpellcheckStatus::Available {
                        language: "en-US".into(),
                    }
            });
            field.update(cx, |f, cx| f.set_text("speling".to_owned(), cx));
            cx.run_until_parked();
            cx.executor().advance_clock(SPELLCHECK_DELAY);
            wait_until(cx, "misspelling", |cx| {
                field.read_with(cx, |f, _| f.misspellings() == std::slice::from_ref(&(0..7)))
            });
            let target = field
                .read_with(cx, |f, _| f.action_target(0..7))
                .expect("target for speling");
            let learn_task = field.update(cx, |f, cx| f.learn_word(&target, cx));
            assert_eq!(resolve_test_task(cx, learn_task), Ok(()));
        });

        let word_list = paths.data_dir().join("spellcheck").join("en-US.json");
        let contents = fs::read_to_string(&word_list)
            .unwrap_or_else(|err| panic!("expected app word list at {word_list:?}: {err}"));
        assert!(contents.contains("speling"));

        let spans = trace.0.lock().unwrap_or_else(|e| e.into_inner());
        let discover_span = spans
            .iter()
            .find(|(name, _)| name == "spellcheck-discover")
            .unwrap_or_else(|| panic!("expected spellcheck-discover span: {spans:#?}"));
        assert_eq!(
            discover_span.1.get("backend").map(String::as_str),
            Some("memory"),
            "test-context startup must route discovery through the memory fake: {discover_span:#?}"
        );
    }
}
