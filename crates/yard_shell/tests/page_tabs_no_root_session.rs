//! S47 acceptance tests for `yard_shell` page session restore, including pre-S47 sessions.

use gpui::{
    AnyWindowHandle, App, AppContext, Context, InteractiveElement, IntoElement, Render, Styled,
    TestAppContext, VisualTestContext, Window, div, px, size,
};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_shell::{
    Bars, Extension, Page, new_session_shell, open_pages, saved_session, track_session,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-shell-page-session-{}-{}-{nanos:x}",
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

struct Marker(&'static str);

impl Render for Marker {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let selector = self.0;
        div()
            .id(selector)
            .debug_selector(move || selector.into())
            .size_full()
    }
}

fn draw(window: AnyWindowHandle, cx: &mut TestAppContext) {
    cx.run_until_parked();
    window
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn init_shell(cx: &mut App, pages: &[(&'static str, &'static str, &'static str)]) -> Extension {
    yard_ui::init(cx);
    yard_shell::bind_default_keys(cx);
    yard_shell::configure_bars(cx, Bars::default());
    yard_shell::set_window_title(cx, "Workspace");
    let ext = Extension::new(cx, "probe").unwrap();
    ext.register(cx, "probe.root", &[], |_, _, _, cx| {
        cx.new(|_| Marker("root")).into()
    });
    ext.place_root(cx, "root", "probe.root");
    for &(id, title, selector) in pages {
        ext.register_page(cx, Page::new(id).title(title), move |_, cx| {
            cx.new(|_| Marker(selector)).into()
        });
    }
    ext
}

const THREE: &[(&str, &str, &str)] = &[
    ("one", "Page One", "page-one"),
    ("two", "Page Two", "page-two"),
    ("three", "Page Three", "page-three"),
];

fn restore_window(
    cx: &mut TestAppContext,
    file: &Path,
    pages: &[(&'static str, &'static str, &'static str)],
) -> (AnyWindowHandle, VisualTestContext) {
    let saved = cx.update(|cx| {
        init_shell(cx, pages);
        let windows = saved_session(cx, file).expect("saved session");
        assert_eq!(windows.len(), 1);
        windows.into_iter().next().unwrap()
    });
    let task = cx.update(|cx| {
        let saved = saved.clone();
        cx.open_window(gpui::WindowOptions::default(), move |window, cx| {
            new_session_shell(window, cx, &saved)
        })
    });
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let window: AnyWindowHandle = slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap()
        .into();
    cx.simulate_window_resize(window, size(px(1200.), px(800.)));
    draw(window, cx);
    let visual = VisualTestContext::from_window(window, cx);
    (window, visual)
}

#[gpui::test]
fn session_round_trips_open_pages_order_and_selection(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let file = temp.path().join("session.json");

    {
        let mut run = cx.new_app();
        let ext = run.update(|cx| {
            let ext = init_shell(cx, THREE);
            track_session(cx, file.clone());
            ext
        });
        let task =
            run.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let out = slot.clone();
        run.update(|cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(task.await);
            })
            .detach();
        });
        run.run_until_parked();
        let window: AnyWindowHandle = slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
            .into();
        run.simulate_window_resize(window, size(px(1200.), px(800.)));
        draw(window, &mut run);
        window
            .update(&mut run, |_, window, cx| {
                ext.open_page(window, cx, "one");
                ext.open_page(window, cx, "two");
                ext.open_page(window, cx, "three");
                ext.open_page(window, cx, "two");
            })
            .unwrap();
        draw(window, &mut run);
        run.executor().advance_clock(Duration::from_secs(1));
        run.run_until_parked();
    }

    let mut run = cx.new_app();
    let (_window, mut visual) = restore_window(&mut run, &file, THREE);
    assert_eq!(
        visual.update(|window, cx| open_pages(window, cx)),
        ["one", "two", "three"]
    );
    assert!(visual.debug_bounds("page-two").is_some());
    assert!(visual.debug_bounds("page-tabs").is_some());
    assert!(visual.debug_bounds("window-title").is_none());
    assert!(visual.debug_bounds("page-tab:root").is_none());
}

#[gpui::test]
fn pre_s47_session_with_root_selected_restores_pages_with_last_selected(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let file = temp.path().join("session.json");
    fs::write(
        &file,
        serde_json::to_vec_pretty(&json!({
            "version": 1,
            "windows": [{
                "bounds": {"state": "windowed", "x": 0, "y": 0, "width": 1200, "height": 800},
                "display": null,
                "layout": "yard.default",
                "layers": {},
                "side_bars": [null, null],
                "pages": ["one", "two", "three"],
                "selected_page": null
            }]
        }))
        .unwrap(),
    )
    .unwrap();

    // All three registered: restores with the last one in order ("three") selected.
    let mut run = cx.new_app();
    let (_window, mut visual) = restore_window(&mut run, &file, THREE);
    assert_eq!(
        visual.update(|window, cx| open_pages(window, cx)),
        ["one", "two", "three"]
    );
    assert!(
        visual.debug_bounds("page-three").is_some(),
        "a pre-S47 session with selected_page=null must select the last page in order"
    );
    assert!(visual.debug_bounds("root").is_none());
    assert!(visual.debug_bounds("page-tabs").is_some());
    assert!(visual.debug_bounds("window-title").is_none());

    // If the last remembered page is no longer registered, the last surviving page is selected.
    let mut partial = cx.new_app();
    let (_window, mut visual) = restore_window(&mut partial, &file, &THREE[..2]);
    assert_eq!(
        visual.update(|window, cx| open_pages(window, cx)),
        ["one", "two"]
    );
    assert!(
        visual.debug_bounds("page-two").is_some(),
        "when the last remembered page is unregistered, the last surviving page must be selected"
    );
}

#[gpui::test]
fn session_with_no_open_pages_restores_root_and_window_title(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let file = temp.path().join("session.json");
    fs::write(
        &file,
        serde_json::to_vec_pretty(&json!({
            "version": 1,
            "windows": [{
                "bounds": {"state": "windowed", "x": 0, "y": 0, "width": 1200, "height": 800},
                "display": null,
                "layout": "yard.default",
                "layers": {},
                "side_bars": [null, null],
                "pages": [],
                "selected_page": null
            }]
        }))
        .unwrap(),
    )
    .unwrap();

    let mut run = cx.new_app();
    let (_window, mut visual) = restore_window(&mut run, &file, THREE);
    assert!(
        visual
            .update(|window, cx| open_pages(window, cx))
            .is_empty()
    );
    assert!(visual.debug_bounds("root").is_some());
    assert!(visual.debug_bounds("page-tabs").is_none());
    assert!(visual.debug_bounds("window-title").is_some());
}
