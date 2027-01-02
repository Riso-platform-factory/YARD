#![cfg(feature = "dev")]
mod tour_tabs_support;
use tour_tabs_support::a11y;
mod window_bars_support;
use gpui::TestAppContext;
use std::{cell::RefCell, time::Duration};
use tour_tabs_support::*;
use yard_shell::{AutostartBackend, SecretStore, TrayBackend};
use yard_test::{TestApp, capture_trace};

yard_test::install_before_main!();

fn restart(cx: &mut TestAppContext, home: &TestApp) {
    cx.update(|cx| {
        let application = yard::startup::application();
        let extensions = driver::instrument_extensions(&yard::dev::extensions());
        yard_app::init_with_backends(
            cx,
            application,
            home.paths(),
            &extensions,
            |_, _| Vec::new(),
            &RefCell::new(yard_app::OpenUrls::default()),
            yard_app::Backends {
                secret_store: Some(SecretStore::memory()),
                tray_backend: Some(TrayBackend::memory()),
                autostart_backend: Some(AutostartBackend::memory()),
            },
        );
        yard_app::open_initial_windows(cx, application, home.paths());
    });
    cx.run_until_parked();
}
fn save(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
}
#[gpui::test]
fn session_restores_order_and_selection_but_does_not_start_unselected_tours(
    cx: &mut TestAppContext,
) {
    capture_trace(|trace| {
        let _env = Environment::new(&[]);
        let home = boot(cx);
        let mut tracked = cx.new_app();
        let cx = &mut tracked;
        restart(cx, &home);
        let home_window = cx.windows()[0];
        driver::open_page(home_window, cx, "cache_tour");
        window_bars_support::draw(home_window, cx);
        driver::open_page(home_window, cx, "a11y_prefs_tour");
        window_bars_support::draw(home_window, cx);
        save(cx);
        let mut run = cx.new_app();
        let mark = trace.groups().len();
        restart(&mut run, &home);
        let window = run.windows()[0];
        assert_eq!(
            window
                .update(&mut run, |_, window, cx| yard_shell::open_pages(window, cx))
                .unwrap(),
            ["tour:cache_tour", "tour:a11y_prefs_tour"]
        );
        let groups = trace.groups();
        assert!(
            !groups[mark..].iter().any(|g| g.name == "cache-tour-init"),
            "restoring an unselected tab must not start it"
        );
        for name in ["cache_tour", "a11y_prefs_tour"] {
            assert!(groups[mark..].iter().any(|g| g.name == "tour-open"
                && g.level == tracing::Level::INFO
                && g.fields.get("tour").map(String::as_str) == Some(name)
                && g.fields.get("via").map(String::as_str) == Some("restore")));
        }
        let window = run.windows()[0];
        let mut visual = gpui::VisualTestContext::from_window(window, &run);
        visual.simulate_accessibility_activation();
        window_bars_support::draw(window, &mut run);
        let tree = visual.update(|window, _| a11y::last_tree(window));
        assert!(tree.nodes.iter().any(|(_, n)| n.role() == gpui::Role::Tab
            && n.label() == Some("Accessibility preferences")
            && n.is_selected() == Some(true)));
    });
}
#[gpui::test]
fn any_tour_variable_suppresses_remembered_tour_tabs(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let _env = Environment::new(&[]);
        let home = boot(cx);
        let mut tracked = cx.new_app();
        let cx = &mut tracked;
        restart(cx, &home);
        let home_window = cx.windows()[0];
        driver::open_page(home_window, cx, "cache_tour");
        window_bars_support::draw(home_window, cx);
        let pending =
            cx.update(|cx| yard_app::open_window(cx, yard::startup::application(), None, None));
        cx.run_until_parked();
        let other = futures::FutureExt::now_or_never(pending).expect("window open completed");
        driver::open_page(other, cx, "a11y_tour");
        window_bars_support::draw(other, cx);
        save(cx);
        let _variable = Environment::new(&[("A11Y_PREFS_TOUR", "on")]);
        let mark = trace.groups().len();
        let mut run = cx.new_app();
        restart(&mut run, &home);
        assert_eq!(run.windows().len(), 2);
        let mut restored = Vec::new();
        for window in run.windows() {
            restored.push(
                window
                    .update(&mut run, |_, window, cx| {
                        window.activate_window();
                        yard_shell::open_pages(window, cx)
                    })
                    .unwrap(),
            );
        }
        assert_eq!(
            restored
                .iter()
                .filter(|pages| pages.as_slice() == ["tour:a11y_prefs_tour"])
                .count(),
            1
        );
        assert_eq!(restored.iter().filter(|pages| pages.is_empty()).count(), 1);
        assert!(
            !trace.groups()[mark..].iter().any(|g| g.name == "tour-open"
                && g.fields.get("via").map(String::as_str) == Some("restore"))
        );
        assert!(
            !trace.groups()[mark..]
                .iter()
                .any(|group| group.name == "page-select"
                    && group.fields.get("via").map(String::as_str) == Some("restore")
                    && matches!(
                        group.fields.get("page").map(String::as_str),
                        Some("tour:cache_tour" | "tour:a11y_tour")
                    )),
            "skipped session tabs must emit no selection span"
        );
    });
}

#[gpui::test]
fn an_own_window_variable_also_suppresses_remembered_tour_tabs(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let _env = Environment::new(&[]);
        let home = boot(cx);
        let mut tracked = cx.new_app();
        let cx = &mut tracked;
        restart(cx, &home);
        let home_window = cx.windows()[0];
        driver::open_page(home_window, cx, "cache_tour");
        window_bars_support::draw(home_window, cx);
        save(cx);
        let _variable = Environment::new(&[("LAYOUT_TOUR", "card")]);
        let mut run = cx.new_app();
        restart(&mut run, &home);
        let window = run.windows()[0];
        assert!(
            window
                .update(&mut run, |_, window, cx| yard_shell::open_pages(window, cx))
                .unwrap()
                .is_empty()
        );
        assert!(
            window
                .update(&mut run, |_, window, cx| yard_shell::node_focus_handle(
                    window, cx, "root"
                ))
                .unwrap()
                .is_some()
        );
    });
}

#[gpui::test]
fn restore_spans_wrap_each_tab_in_its_own_window_selection(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let _env = Environment::new(&[]);
        let home = boot(cx);
        let mut tracked = cx.new_app();
        restart(&mut tracked, &home);
        let first = tracked.windows()[0];
        driver::open_page(first, &mut tracked, "cache_tour");
        window_bars_support::draw(first, &mut tracked);
        let pending = tracked
            .update(|cx| yard_app::open_window(cx, yard::startup::application(), None, None));
        tracked.run_until_parked();
        let second = futures::FutureExt::now_or_never(pending).expect("window open completed");
        driver::open_page(second, &mut tracked, "a11y_prefs_tour");
        window_bars_support::draw(second, &mut tracked);
        save(&mut tracked);
        let mark = trace.groups().len();
        let mut run = cx.new_app();
        restart(&mut run, &home);
        assert_eq!(run.windows().len(), 2);
        let groups = trace.groups();
        let restored: Vec<_> = groups[mark..]
            .iter()
            .filter(|group| {
                group.name == "tour-open"
                    && group.fields.get("via").map(String::as_str) == Some("restore")
            })
            .collect();
        assert_eq!(restored.len(), 2);
        for name in ["cache_tour", "a11y_prefs_tour"] {
            let span = restored
                .iter()
                .find(|group| group.fields.get("tour").map(String::as_str) == Some(name))
                .unwrap();
            let parent = groups
                .iter()
                .find(|group| Some(group.id) == span.parent)
                .expect("restore insertion parent");
            assert_eq!(parent.name, "page-select");
            assert_eq!(parent.fields.get("page"), Some(&format!("tour:{name}")));
            assert!(
                trace
                    .lines()
                    .iter()
                    .any(|line| line.group == Some(span.id) && line.message == "restored page tab")
            );
        }
    });
}
