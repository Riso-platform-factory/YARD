#[path = "window_bars_support/pages.rs"]
mod pages;
#[path = "page_tabs_support/mod.rs"]
mod support;
mod window_bars_support;
use gpui::{App, TestAppContext, VisualTestContext};
use pages::*;
use std::{cell::RefCell, time::Duration};
use support::*;
use window_bars_support::*;
use yard_app::{Bars, Init};
use yard_shell::{AutostartBackend, Extension, SecretStore, TrayBackend};
use yard_test::{TestApp, capture_trace};

yard_test::install_before_main!();

fn restart(cx: &mut TestAppContext, home: &TestApp, extensions: &[(&'static str, Init)]) {
    cx.update(|cx| {
        let app = yard::startup::application().bars(Bars::default());
        yard_app::init_with_backends(
            cx,
            app,
            home.paths(),
            extensions,
            |_, _| Vec::new(),
            &RefCell::new(yard_app::OpenUrls::default()),
            yard_app::Backends {
                secret_store: Some(SecretStore::memory()),
                tray_backend: Some(TrayBackend::memory()),
                autostart_backend: Some(AutostartBackend::memory()),
            },
        );
        yard_app::open_initial_windows(cx, app, home.paths());
    });
    cx.run_until_parked();
}

fn settle(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
}

#[gpui::test]
fn restore_preserves_tab_order_and_a_selection_in_the_middle(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let home = builder(Bars::default(), pages).boot(cx);
        {
            let mut run = cx.new_app();
            restart(&mut run, &home, &[("probe", pages)]);
            let window = run.windows()[0];
            resize(window, &mut run, 1200., 900.);
            let mut visual = VisualTestContext::from_window(window, &run);
            for id in ["one", "two", "three"] {
                open(window, &mut run, id);
            }
            select(&mut visual, "two");
            draw(window, &mut run);
            settle(&mut run);
        }
        for (init, expected) in [
            (pages as Init, vec!["one", "two", "three"]),
            (without_one as Init, vec!["two", "three"]),
        ] {
            let mark = trace.groups().len();
            let mut run = cx.new_app();
            restart(&mut run, &home, &[("probe", init)]);
            let window = run.windows()[0];
            resize(window, &mut run, 1200., 900.);
            let mut visual = VisualTestContext::from_window(window, &run);
            assert_eq!(open_ids(window, &mut run), expected);
            assert_eq!(
                shown(&mut visual),
                Some("two"),
                "selection differs from the last tab"
            );
            assert_order(&mut visual, &expected);
            absent(&mut visual, &["page-tab:document", "window-title"]);
            assert!(
                trace.groups()[mark..]
                    .iter()
                    .any(|g| g.name == "page-select"
                        && g.level == tracing::Level::INFO
                        && g.fields.get("via").map(String::as_str) == Some("restore")
                        && g.fields.get("page").map(String::as_str) == Some("two")),
                "restore must log selection"
            );
        }
    });
}
fn without_one(cx: &mut App, ext: &Extension) {
    counted_root(cx, ext);
    for (id, title) in [("two", "Page Two"), ("three", "Page Three")] {
        register_page(cx, ext, id, title);
    }
}

#[gpui::test]
fn closing_restored_last_page_focuses_the_roots_first_control(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let home = builder(Bars::default(), split_pages).boot(cx);
        {
            let mut run = cx.new_app();
            restart(&mut run, &home, &[("probe", split_pages)]);
            let window = run.windows()[0];
            resize(window, &mut run, 1200., 900.);
            open(window, &mut run, "one");
            settle(&mut run);
        }
        let mut run = cx.new_app();
        restart(&mut run, &home, &[("probe", split_pages)]);
        let window = run.windows()[0];
        resize(window, &mut run, 1200., 900.);
        let mut visual = VisualTestContext::from_window(window, &run);
        assert_eq!(shown(&mut visual), Some("one"));
        let page = focus_of(window, &run, "one");
        visual.update(|window, cx| page.focus(window, cx));
        close(window, &mut run, "one");
        let first = visual
            .update(|window, cx| yard_shell::node_focus_handle(window, cx, "left-pane"))
            .expect("first root control");
        assert!(
            visual.update(|window, _| first.is_focused(window)),
            "a restored root with no focus history must focus its first control"
        );
    });
}

#[gpui::test]
fn closing_last_page_after_roots_remembered_control_was_removed_focuses_first(
    cx: &mut TestAppContext,
) {
    capture_trace(|_| {
        let (app, window) = app(cx, split_pages);
        let mut visual = app.visual(cx);
        let right = visual
            .update(|window, cx| yard_shell::node_focus_handle(window, cx, "right-pane"))
            .expect("second root control");
        visual.update(|window, cx| right.focus(window, cx));
        open(window, cx, "one");
        visual.update(|window, cx| ext(cx).remove(window, cx, "right-pane"));
        draw(window, cx);
        close(window, cx, "one");
        let first = visual
            .update(|window, cx| yard_shell::node_focus_handle(window, cx, "left-pane"))
            .expect("remaining root control");
        assert!(
            visual.update(|window, _| first.is_focused(window)),
            "a removed remembered control falls back to the first remaining root control"
        );
    });
}
