//! TestApp backend installation through the production startup path.

use gpui::{App, Global, TestAppContext};
use yard_shell::{DockTaskbarResult, Extension, TaskbarProgress};
use yard_test::{TestApp, capture_logs_on_all_threads};

yard_test::install_before_main!();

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
