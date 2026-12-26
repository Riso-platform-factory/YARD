use gpui::{AppContext as _, TestAppContext, VisualTestContext, WindowOptions, px, size};
use yard_shell::{Extension, Page};

fn setup(cx: &mut TestAppContext) -> Extension {
    cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::set_window_title(cx, "Notes");
        Extension::new(cx, "title-probe").unwrap()
    })
}

fn open(cx: &mut TestAppContext) -> VisualTestContext {
    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(WindowOptions::default(), yard_shell::new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        cx.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        cx.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    VisualTestContext::from_window(window.into(), cx)
}

fn draw(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    visual.update(|window, cx| {
        window.refresh();
        let _ = window.draw(cx);
    });
}

fn assert_title(visual: &mut VisualTestContext, expected: &str) {
    visual.update(yard_ui::debug_enable_production_a11y);
    draw(visual);
    assert_eq!(visual.window_title().as_deref(), Some(expected));
    assert!(
        visual.debug_bounds("page-tabs").is_none(),
        "no tab list when no page is open"
    );
    assert!(
        visual.debug_bounds("window-title").is_some(),
        "the title bar must draw window-title"
    );
    let frames = visual.update(yard_ui::debug_take_production_a11y_updates);
    let frame = frames.last().expect("production AccessKit frame");
    assert!(
        frame
            .nodes
            .iter()
            .any(|(_, node)| node.role() == gpui::Role::Label && node.label() == Some(expected)),
        "the title label carries {expected:?}"
    );
    assert!(
        !frame
            .nodes
            .iter()
            .any(|(_, node)| node.role() == gpui::Role::Tab),
        "no root tab when no page is open"
    );
}

#[gpui::test]
fn overrides_and_fallbacks_follow_each_windows_latest_call(cx: &mut TestAppContext) {
    let ext = setup(cx);
    let other_ext = cx.update(|cx| Extension::new(cx, "other-title-probe").unwrap());
    let mut first = open(cx);
    let mut second = open(cx);
    assert_title(&mut first, "Notes");
    assert_title(&mut second, "Notes");

    first.update(|window, cx| ext.set_window_title(window, "Draft", cx));
    assert_title(&mut first, "Draft");
    assert_title(&mut second, "Notes");

    cx.update(|cx| yard_shell::set_window_title(cx, "Projects"));
    assert_title(&mut first, "Draft");
    assert_title(&mut second, "Projects");

    second.update(|window, cx| ext.set_window_title(window, "Agenda", cx));
    first.update(|window, cx| {
        ext.set_window_title(window, "Earlier", cx);
        ext.reset_window_title(window, cx);
        other_ext.set_window_title(window, "Latest", cx);
    });
    assert_title(&mut first, "Latest");
    assert_title(&mut second, "Agenda");

    first.update(|window, cx| {
        ext.set_window_title(window, "Before reset", cx);
        ext.reset_window_title(window, cx);
    });
    assert_title(&mut first, "Projects");
    assert_title(&mut second, "Agenda");

    for fallback in ["", " \t\u{2003}"] {
        first.update(|window, cx| ext.set_window_title(window, "Draft", cx));
        assert_title(&mut first, "Draft");
        first.update(|window, cx| ext.set_window_title(window, fallback, cx));
        assert_title(&mut first, "Projects");
    }
    cx.update(|cx| yard_shell::set_window_title(cx, "Calendar"));
    assert_title(&mut first, "Calendar");
    assert_title(&mut second, "Agenda");
}

#[gpui::test]
fn a_title_with_a_nul_never_reaches_the_native_window(cx: &mut TestAppContext) {
    let ext = setup(cx);
    let mut owned = open(cx);
    let mut inherited = open(cx);
    owned.update(|window, cx| ext.set_window_title(window, "Draft", cx));
    assert_title(&mut owned, "Draft");
    assert_title(&mut inherited, "Notes");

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
    assert!(owned.debug_bounds("window-title").is_some());
    assert!(inherited.debug_bounds("window-title").is_some());
    assert!(owned.debug_bounds("page-tabs").is_none());
    assert!(inherited.debug_bounds("page-tabs").is_none());
}

#[gpui::test]
fn a_narrow_bar_keeps_the_full_native_title(cx: &mut TestAppContext) {
    const TITLE: &str = "MMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMMM";

    let ext = setup(cx);
    let mut visual = open(cx);
    visual.update(|window, cx| ext.set_window_title(window, TITLE, cx));
    visual.simulate_resize(size(px(1600.), px(600.)));
    assert_title(&mut visual, TITLE);
    let full = visual.debug_bounds("window-title").unwrap();

    visual.simulate_resize(size(px(220.), px(600.)));
    assert_title(&mut visual, TITLE);
    let middle = visual.debug_bounds("yard-title-middle").unwrap();
    assert!(middle.size.width > px(0.));
    assert!(
        middle.size.width < full.size.width,
        "the clipping region must be narrower than the title was in the wide window"
    );
}

#[gpui::test]
fn a_selected_page_hides_the_drawn_title_without_renaming_the_window(cx: &mut TestAppContext) {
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
    assert_title(&mut visual, "Draft");

    visual.update(|window, cx| {
        ext.open_page(window, cx, "preview");
    });
    draw(&mut visual);
    assert_eq!(visual.window_title().as_deref(), Some("Draft"));
    assert!(visual.debug_bounds("page-tabs").is_some());
    assert!(visual.debug_bounds("page-tab:preview").is_some());
    assert!(visual.debug_bounds("window-title").is_none());

    visual.update(|window, cx| ext.set_window_title(window, "Revised", cx));
    draw(&mut visual);
    assert_eq!(visual.window_title().as_deref(), Some("Revised"));
    assert!(visual.debug_bounds("page-tab:preview").is_some());
    assert!(visual.debug_bounds("window-title").is_none());

    visual.update(|window, cx| ext.close_page(window, cx, "preview"));
    assert_title(&mut visual, "Revised");
    assert!(visual.debug_bounds("page-tabs").is_none());
}
