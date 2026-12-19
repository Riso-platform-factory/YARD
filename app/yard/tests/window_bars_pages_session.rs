//! window-bars part C: the pages open above the root are saved per window and restored.
#[path = "window_bars_support/pages.rs"]
mod pages;
mod window_bars_support;

use gpui::{AnyWindowHandle, App, Global, TestAppContext, VisualTestContext};
use pages::*;
use serde_json::{Value, json};
use std::{cell::RefCell, fs, path::Path, time::Duration};
use window_bars_support::*;
use yard_app::{Bars, Init};
use yard_shell::{AutostartBackend, Extension, SecretStore, TrayBackend};
use yard_test::TestApp;

struct OptionalProbe(Extension);
impl Global for OptionalProbe {}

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

fn write(file: &Path, bytes: &[u8]) {
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, bytes).unwrap();
}

fn saved(file: &Path) -> Value {
    serde_json::from_slice(&fs::read(file).unwrap_or_else(|e| panic!("{}: {e}", file.display())))
        .unwrap()
}

fn activate(window: AnyWindowHandle, cx: &mut TestAppContext) -> VisualTestContext {
    resize(window, cx, 1200., 900.);
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.update(|window, _| window.activate_window());
    cx.run_until_parked();
    visual
}

fn without_two(cx: &mut App, ext: &Extension) {
    counted_root(cx, ext);
    register_page(cx, ext, "one", "Page One");
    register_page(cx, ext, "three", "Page Three");
}

fn only_the_root(cx: &mut App, ext: &Extension) {
    counted_root(cx, ext);
}

fn optional_page(cx: &mut App, ext: &Extension) {
    cx.set_global(OptionalProbe(ext.clone()));
    register_page(cx, ext, "optional", "Optional Page");
}

fn stack(cx: &mut TestAppContext, home: &TestApp, init: Init, ids: &[&str]) {
    let mut run = cx.new_app();
    restart(&mut run, home, &[("probe", init)]);
    let window = run.windows()[0];
    let _visual = activate(window, &mut run);
    for id in ids {
        open(window, &mut run, id);
    }
    settle(&mut run);
}

#[gpui::test]
fn tabs_round_trip_in_order_and_the_selected_page_shows(cx: &mut TestAppContext) {
    let home = builder(Bars::default(), pages).boot(cx);
    stack(cx, &home, pages, &["one", "two", "three", "one"]);

    let mut run = cx.new_app();
    restart(&mut run, &home, &[("probe", pages)]);
    let window = run.windows()[0];
    let mut visual = activate(window, &mut run);
    assert_eq!(open_ids(window, &mut run), ["one", "two", "three"]);
    assert_eq!(shown(&mut visual), Some("one"));
    assert_eq!(constructions(&run, "one"), 1);
    close(window, &mut run, "one");
    assert_eq!(
        shown(&mut visual),
        Some("two"),
        "closing the first restored tab with no prior history selects its right neighbour"
    );
    close(window, &mut run, "three");
    assert_eq!(shown(&mut visual), Some("two"));
    close(window, &mut run, "two");
    assert_eq!(shown(&mut visual), None);
}

#[gpui::test]
fn closing_a_page_is_saved(cx: &mut TestAppContext) {
    let home = builder(Bars::default(), pages).boot(cx);
    stack(cx, &home, pages, &["one", "two"]);
    {
        let mut run = cx.new_app();
        restart(&mut run, &home, &[("probe", pages)]);
        let window = run.windows()[0];
        let _visual = activate(window, &mut run);
        close(window, &mut run, "two");
        settle(&mut run);
    }
    let mut run = cx.new_app();
    restart(&mut run, &home, &[("probe", pages)]);
    let window = run.windows()[0];
    let mut visual = activate(window, &mut run);
    assert_eq!(open_ids(window, &mut run), ["one"]);
    assert_eq!(shown(&mut visual), Some("one"));
}

#[gpui::test]
fn a_remembered_page_that_is_not_registered_is_skipped(cx: &mut TestAppContext) {
    let home = builder(Bars::default(), pages).boot(cx);
    stack(cx, &home, pages, &["one", "two", "three"]);

    let mut run = cx.new_app();
    restart(&mut run, &home, &[("probe", without_two)]);
    let window = run.windows()[0];
    let mut visual = activate(window, &mut run);
    assert_eq!(open_ids(window, &mut run), ["one", "three"]);
    assert_eq!(shown(&mut visual), Some("three"));

    // Reopening one and two preserves tab order and changes only selection.
    // With two missing on restart, one shows and three keeps its place.
    drop(visual);
    drop(run);
    stack(cx, &home, pages, &["one", "two"]);
    let mut run = cx.new_app();
    restart(&mut run, &home, &[("probe", without_two)]);
    let window = run.windows()[0];
    let mut visual = activate(window, &mut run);
    assert_eq!(open_ids(window, &mut run), ["one", "three"]);
    assert_eq!(shown(&mut visual), Some("one"));

    // Nothing registered at all: only the root.
    drop(visual);
    drop(run);
    let mut run = cx.new_app();
    restart(&mut run, &home, &[("probe", only_the_root)]);
    let window = run.windows()[0];
    let mut visual = activate(window, &mut run);
    assert!(open_ids(window, &mut run).is_empty());
    assert_eq!(shown(&mut visual), None);
}

#[gpui::test]
fn a_page_of_an_extension_turned_off_is_skipped(cx: &mut TestAppContext) {
    let home = builder(Bars::default(), pages).boot(cx);
    let extensions: &[(&'static str, Init)] = &[("probe", pages), ("optional", optional_page)];
    {
        let mut run = cx.new_app();
        restart(&mut run, &home, extensions);
        let window = run.windows()[0];
        let _visual = activate(window, &mut run);
        open(window, &mut run, "one");
        window
            .update(&mut run, |_, window, cx| {
                let ext = cx.global::<OptionalProbe>().0.clone();
                ext.open_page(window, cx, "optional");
            })
            .unwrap();
        draw(window, &mut run);
        open(window, &mut run, "two");
        assert_eq!(open_ids(window, &mut run), ["one", "optional", "two"]);
        settle(&mut run);
    }
    home.write_settings(cx, json!({"extensions":{"optional":false}}));
    let mut run = cx.new_app();
    restart(&mut run, &home, extensions);
    let window = run.windows()[0];
    let mut visual = activate(window, &mut run);
    assert_eq!(open_ids(window, &mut run), ["one", "two"]);
    assert_eq!(shown(&mut visual), Some("two"));
    absent(&mut visual, &["page-optional"]);
}

#[gpui::test]
fn a_session_without_the_pages_entry_restores_with_only_the_root(cx: &mut TestAppContext) {
    let home = builder(Bars::default(), pages).boot(cx);
    write(
        &home.paths().session_file(),
        json!({"version":1, "windows":[{
            "bounds":{"state":"windowed","x":0,"y":0,"width":1200,"height":900},
            "display":null,"layout":"yard.default","layers":{}
        }]})
        .to_string()
        .as_bytes(),
    );
    let mut run = cx.new_app();
    restart(&mut run, &home, &[("probe", pages)]);
    let window = run.windows()[0];
    let mut visual = activate(window, &mut run);
    assert!(open_ids(window, &mut run).is_empty());
    assert_eq!(shown(&mut visual), None);
    // Saving again writes the file with its other entries intact.
    open(window, &mut run, "two");
    settle(&mut run);
    let after = saved(&home.paths().session_file());
    assert_eq!(after["windows"][0]["layout"], "yard.default");
}

#[gpui::test]
fn each_window_is_saved_with_its_own_pages(cx: &mut TestAppContext) {
    let home = builder(Bars::default(), pages).boot(cx);
    {
        let mut run = cx.new_app();
        restart(&mut run, &home, &[("probe", pages)]);
        let first = run.windows()[0];
        let mut visual = activate(first, &mut run);
        dispatch(&mut visual, "yard::NewWindow");
        run.run_until_parked();
        let second = run.windows().into_iter().find(|w| *w != first).unwrap();
        let _two = activate(second, &mut run);
        open(first, &mut run, "one");
        open(second, &mut run, "two");
        open(second, &mut run, "three");
        settle(&mut run);
        assert_eq!(
            saved(&home.paths().session_file())["windows"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
    }
    let mut run = cx.new_app();
    restart(&mut run, &home, &[("probe", pages)]);
    let windows = run.windows();
    assert_eq!(windows.len(), 2);
    let mut restored = Vec::new();
    for window in windows {
        let mut visual = activate(window, &mut run);
        let top = shown(&mut visual);
        restored.push((open_ids(window, &mut run), top));
    }
    restored.sort();
    assert_eq!(
        restored,
        [
            (vec!["one".to_owned()], Some("one")),
            (vec!["two".to_owned(), "three".to_owned()], Some("three")),
        ]
    );
}
