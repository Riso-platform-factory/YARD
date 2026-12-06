#![cfg(feature = "dev")]

use gpui::{AppContext as _, TestAppContext, VisualTestContext, WindowOptions, px, size};
use yard_shell::{Extension, Page, PageBars, Tab, Tabs};

fn setup(cx: &mut TestAppContext) -> Extension {
    cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::set_window_title(cx, "Notes");
        Extension::new(cx, "title-probe").unwrap()
    })
}

fn open(cx: &mut TestAppContext) -> VisualTestContext {
    let window = cx.update(|cx| {
        cx.open_window(WindowOptions::default(), yard_shell::new_shell)
            .unwrap()
    });
    VisualTestContext::from_window(window.into(), cx)
}

fn draw(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    visual.update(|window, cx| {
        window.refresh();
        let _ = window.draw(cx);
    });
}

fn assert_title(visual: &mut VisualTestContext, expected: &str, selector: &'static str) {
    draw(visual);
    assert_eq!(visual.window_title().as_deref(), Some(expected));
    assert!(
        visual.debug_bounds(selector).is_some(),
        "{expected:?} is drawn in the title bar"
    );
}

#[gpui::test]
fn overrides_and_fallbacks_follow_each_windows_latest_call(cx: &mut TestAppContext) {
    let ext = setup(cx);
    let other_ext = cx.update(|cx| Extension::new(cx, "other-title-probe").unwrap());
    let mut first = open(cx);
    let mut second = open(cx);
    assert_title(&mut first, "Notes", "WINDOW-TITLE-Notes");
    assert_title(&mut second, "Notes", "WINDOW-TITLE-Notes");

    first.update(|window, cx| ext.set_window_title(window, "Draft", cx));
    assert_title(&mut first, "Draft", "WINDOW-TITLE-Draft");
    assert_title(&mut second, "Notes", "WINDOW-TITLE-Notes");

    cx.update(|cx| yard_shell::set_window_title(cx, "Projects"));
    assert_title(&mut first, "Draft", "WINDOW-TITLE-Draft");
    assert_title(&mut second, "Projects", "WINDOW-TITLE-Projects");

    second.update(|window, cx| ext.set_window_title(window, "Agenda", cx));
    first.update(|window, cx| {
        ext.set_window_title(window, "Earlier", cx);
        ext.reset_window_title(window, cx);
        other_ext.set_window_title(window, "Latest", cx);
    });
    assert_title(&mut first, "Latest", "WINDOW-TITLE-Latest");
    assert_title(&mut second, "Agenda", "WINDOW-TITLE-Agenda");

    first.update(|window, cx| {
        ext.set_window_title(window, "Before reset", cx);
        ext.reset_window_title(window, cx);
    });
    assert_title(&mut first, "Projects", "WINDOW-TITLE-Projects");
    assert_title(&mut second, "Agenda", "WINDOW-TITLE-Agenda");

    for fallback in ["", " \t\u{2003}"] {
        first.update(|window, cx| ext.set_window_title(window, "Draft", cx));
        assert_title(&mut first, "Draft", "WINDOW-TITLE-Draft");
        first.update(|window, cx| ext.set_window_title(window, fallback, cx));
        assert_title(&mut first, "Projects", "WINDOW-TITLE-Projects");
    }
    cx.update(|cx| yard_shell::set_window_title(cx, "Calendar"));
    assert_title(&mut first, "Calendar", "WINDOW-TITLE-Calendar");
    assert_title(&mut second, "Agenda", "WINDOW-TITLE-Agenda");
}

#[gpui::test]
fn a_title_with_a_nul_never_reaches_the_native_window(cx: &mut TestAppContext) {
    let ext = setup(cx);
    let mut owned = open(cx);
    let mut inherited = open(cx);
    owned.update(|window, cx| ext.set_window_title(window, "Draft", cx));
    assert_title(&mut owned, "Draft", "WINDOW-TITLE-Draft");
    assert_title(&mut inherited, "Notes", "WINDOW-TITLE-Notes");

    // A native-only sentinel detects even a redundant native write of the prior title.
    owned.update(|window, _| window.set_window_title("Native sentinel"));
    inherited.update(|window, _| window.set_window_title("Inherited sentinel"));
    for invalid in ["Private\0suffix", "\0", " \0 "] {
        owned.update(|window, cx| ext.set_window_title(window, invalid, cx));
        inherited.update(|window, cx| ext.set_window_title(window, invalid, cx));
    }
    cx.update(|cx| yard_shell::set_window_title(cx, "App\0suffix"));
    draw(&mut owned);
    draw(&mut inherited);
    assert_eq!(owned.window_title().as_deref(), Some("Native sentinel"));
    assert_eq!(
        inherited.window_title().as_deref(),
        Some("Inherited sentinel")
    );
    assert!(owned.debug_bounds("WINDOW-TITLE-Draft").is_some());
    assert!(inherited.debug_bounds("WINDOW-TITLE-Notes").is_some());
}

#[gpui::test]
fn a_narrow_bar_keeps_the_full_native_title(cx: &mut TestAppContext) {
    const TITLE: &str = "MMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMM";
    const SELECTOR: &str =
        "WINDOW-TITLE-MMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMM";

    let ext = setup(cx);
    let mut visual = open(cx);
    visual.update(|window, cx| ext.set_window_title(window, TITLE, cx));
    visual.simulate_resize(size(px(1600.), px(600.)));
    assert_title(&mut visual, TITLE, SELECTOR);
    let full = visual.debug_bounds(SELECTOR).unwrap();

    visual.simulate_resize(size(px(220.), px(600.)));
    assert_title(&mut visual, TITLE, SELECTOR);
    let middle = visual.debug_bounds("yard-title-middle").unwrap();
    assert!(middle.size.width > px(0.));
    assert!(
        middle.size.width < full.size.width,
        "the clipping region must be narrower than the title was in the wide window"
    );
}

#[gpui::test]
fn a_page_claims_the_drawn_centre_without_renaming_its_window(cx: &mut TestAppContext) {
    let ext = setup(cx);
    cx.update(|cx| {
        ext.register_page(
            cx,
            Page::new("preview").title("Document preview"),
            |_, cx| cx.new(|_| gpui::Empty).into(),
        );
    });
    let mut visual = open(cx);
    visual.update(|window, cx| ext.set_window_title(window, "Draft", cx));
    assert_title(&mut visual, "Draft", "WINDOW-TITLE-Draft");

    visual.update(|window, cx| {
        ext.open_page(window, cx, "preview");
        ext.set_page_bars(
            window,
            cx,
            "preview",
            PageBars::new().title_bar(Tabs::new([Tab::new("preview-tab", "Preview")])),
        );
    });
    draw(&mut visual);
    assert_eq!(visual.window_title().as_deref(), Some("Draft"));
    assert!(visual.debug_bounds("yard-tab-preview-tab").is_some());
    assert!(visual.debug_bounds("WINDOW-TITLE-Draft").is_none());

    visual.update(|window, cx| ext.set_window_title(window, "Revised", cx));
    draw(&mut visual);
    assert_eq!(visual.window_title().as_deref(), Some("Revised"));
    assert!(visual.debug_bounds("yard-tab-preview-tab").is_some());
    assert!(visual.debug_bounds("WINDOW-TITLE-Draft").is_none());
    assert!(visual.debug_bounds("WINDOW-TITLE-Revised").is_none());

    visual.update(|window, cx| ext.close_page(window, cx, "preview"));
    assert_title(&mut visual, "Revised", "WINDOW-TITLE-Revised");
    assert!(visual.debug_bounds("yard-title-zone").is_none());
}
