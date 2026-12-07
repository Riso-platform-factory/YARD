//! Startup and backend-policy tests for `dock_taskbar` (#72 part A) through
//! `TestApp`, `yard::dev::review_dock_taskbar_backend`, and production-only
//! (`--no-default-features`) startup.

#[cfg(feature = "dev")]
mod dev_startup {
    use gpui::{App, Global, TestAppContext};
    use yard_shell::{DockTaskbarBackend, DockTaskbarResult, Extension, TaskbarProgress};
    use yard_test::{TestApp, capture_logs_on_all_threads};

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

    #[gpui::test]
    fn test_app_installs_fake_before_extensions_and_never_touches_host(cx: &mut TestAppContext) {
        let app = capture_logs_on_all_threads(|trace| {
            let app = TestApp::builder()
                .extension("probe", probe_extension)
                .boot(cx);

            let badge_group = trace.group("dock-badge-set").unwrap_or_else(|| {
                panic!(
                    "expected dock-badge-set group during extension init: {:#?}",
                    trace.groups()
                )
            });
            assert_eq!(
                badge_group.fields.get("backend").map(String::as_str),
                Some("memory"),
                "TestApp must install the memory fake backend so no test touches the host: {badge_group:#?}"
            );
            trace.assert_no_errors();
            app
        });

        assert_eq!(
            cx.read(|cx| cx.global::<Probe>().badge_result),
            Some(DockTaskbarResult::Submitted)
        );
        assert_eq!(
            cx.read(|cx| cx.global::<Probe>().progress_result),
            Some(DockTaskbarResult::Submitted)
        );
        assert_eq!(app.dock_taskbar_backend().badge(), 3);
        assert_eq!(
            app.dock_taskbar_backend().progress(),
            TaskbarProgress::Normal(40)
        );
    }

    #[test]
    fn review_backend_policy_selects_memory_in_tests_and_native_in_review() {
        let identifier = yard::startup::application().product.identifier;

        // Test context (`is_test = true`) selects the memory fake backend.
        let test_backend = yard::dev::review_dock_taskbar_backend(true, identifier)
            .expect("review backend policy must select memory backend in tests");
        assert_eq!(
            format!("{test_backend:?}"),
            format!("{:?}", DockTaskbarBackend::memory()),
            "test policy must select the memory backend"
        );
        assert_eq!(
            test_backend.badge(),
            0,
            "test policy backend must be an initialized memory fake"
        );

        // Review entry point (`cargo run -p yard dev`, `is_test = false`) always
        // selects the native system backend regardless of UNDER_REVIEW.
        let review_backend = yard::dev::review_dock_taskbar_backend(false, identifier)
            .expect("review entry point must always install the native dock-taskbar backend");
        let expected_system = DockTaskbarBackend::system(identifier);
        assert_eq!(
            format!("{review_backend:?}"),
            format!("{expected_system:?}"),
            "review entry point must install the native system backend"
        );
        assert_ne!(
            format!("{review_backend:?}"),
            format!("{:?}", DockTaskbarBackend::memory()),
            "review entry point must not downgrade a real run to the memory backend"
        );
    }
}

#[cfg(not(feature = "dev"))]
mod production_startup {
    use gpui::{App, Global, TestAppContext};
    use yard_shell::Extension;
    use yard_test::{TestApp, capture_logs_on_all_threads};

    #[derive(Default)]
    struct Probe {
        ran: bool,
    }

    impl Global for Probe {}

    fn probe_extension(cx: &mut App, _: &Extension) {
        cx.default_global::<Probe>().ran = true;
    }

    #[gpui::test]
    fn production_only_startup_is_unchanged_and_emits_no_dock_taskbar_groups(
        cx: &mut TestAppContext,
    ) {
        capture_logs_on_all_threads(|trace| {
            let _app = TestApp::builder()
                .extension("probe", probe_extension)
                .boot(cx);

            assert!(
                cx.read(|cx| cx.global::<Probe>().ran),
                "extension must still initialize normally in production-only mode"
            );
            assert!(
                trace.groups().iter().all(|group| {
                    !group.name.starts_with("dock-") && !group.name.starts_with("taskbar-")
                }),
                "production-only (--no-default-features) startup must not touch dev dock-taskbar: {:#?}",
                trace.groups()
            );
            trace.assert_no_errors();
        });
    }
}
