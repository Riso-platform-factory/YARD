//! Acceptance test for `LAYOUT_TOUR=tab-actions` (#82 `tabs-trailing-actions`).

use gpui::{AnyWindowHandle, Bounds, Pixels, TestAppContext, VisualTestContext, WindowHandle, px};
use yard_shell as shell;

const COUNT_ITEM: &str = "yard-item-tab-actions-count";
const OPTIONS_ITEM: &str = "yard-item-tab-actions-options";
const OPTIONS_POPUP: &str = "yard-popup-tab-actions-options";
const NOWHERE_ITEM: &str = "yard-item-tab-actions-nowhere";
const HIDE_COUNT_BTN: &str = "tab-actions-hide-count";
const SHOW_COUNT_BTN: &str = "tab-actions-show-count";

#[gpui::test]
fn tab_actions_tour_counts_and_toggles_count_from_options_popup(cx: &mut TestAppContext) {
    // Select the real extension case before GPUI starts threads in a child process.
    if std::env::var("LAYOUT_TOUR_TAB_ACTIONS_TEST_CHILD").as_deref() != Ok("1") {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "tab_actions_tour_counts_and_toggles_count_from_options_popup",
                "--nocapture",
            ])
            .env("LAYOUT_TOUR", "tab-actions")
            .env("LAYOUT_TOUR_TAB_ACTIONS_TEST_CHILD", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    cx.update(|cx| {
        yard_ui::init(cx);
        shell::bind_default_keys(cx);
        shell::configure_bars(cx, shell::Bars::default());
        let ext = shell::Extension::new(cx, "layout_tour").unwrap();
        layout_tour::init(cx, &ext);
    });
    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), shell::new_shell));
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
    cx.simulate_window_resize(window.into(), gpui::size(px(1000.), px(600.)));
    draw(window, cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    // Root `yard.tabs` `tabs` holds cards `a`, `b`, `c`, with `a` selected.
    for selector in ["TAB-a", "TAB-b", "TAB-c", "CARD-a"] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "missing {selector}"
        );
    }
    assert_eq!(
        visual
            .update(
                |window, cx| shell::selected_tab(window, cx, "tabs").map(|node| node.to_string())
            )
            .as_deref(),
        Some("a")
    );

    // Presence and placement: Count (icon-only, order 0) then Options (icon + text, order 1);
    // Nowhere (on absent node `nowhere`) never shows.
    let bar = tab_bar_rect(&mut visual, "tabs");
    let tab_c = bounds(&mut visual, "TAB-c");
    let count = bounds(&mut visual, COUNT_ITEM);
    let options = bounds(&mut visual, OPTIONS_ITEM);
    assert_inside(bar, count, "Count item inside tabs bar");
    assert_inside(bar, options, "Options item inside tabs bar");
    assert!(
        tab_c.right() <= count.left(),
        "Count item sits right of tabs: {count:?} vs {tab_c:?}"
    );
    assert!(
        count.right() <= options.left(),
        "Count (order 0) sits before Options (order 1): {count:?} vs {options:?}"
    );
    assert!(
        options.size.width > count.size.width,
        "Options (icon + text) must be wider than icon-only Count: {options:?} vs {count:?}"
    );
    assert!(
        visual.debug_bounds(NOWHERE_ITEM).is_none(),
        "Nowhere item on absent node must never draw"
    );

    // Clicking Count increments the count shown on card `a`.
    assert!(
        visual.debug_bounds("COUNT-a-0").is_some(),
        "card `a` starts at count 0"
    );
    click(&mut visual, COUNT_ITEM);
    draw(window, cx);
    assert!(
        visual.debug_bounds("COUNT-a-1").is_some(),
        "first Count click increments card `a` to 1"
    );
    click(&mut visual, COUNT_ITEM);
    draw(window, cx);
    assert!(
        visual.debug_bounds("COUNT-a-2").is_some(),
        "second Count click increments card `a` to 2"
    );

    // Clicking Options opens its popup with a Hide Count button that hides Count.
    click(&mut visual, OPTIONS_ITEM);
    draw(window, cx);
    let popup = bounds(&mut visual, OPTIONS_POPUP);
    assert!(
        (popup.top() - options.bottom()).abs() <= px(1.5),
        "Options popup opens below Options item: {popup:?} vs {options:?}"
    );
    bounds(&mut visual, HIDE_COUNT_BTN);
    assert!(
        visual.debug_bounds(SHOW_COUNT_BTN).is_none(),
        "Show Count must not appear while Count is visible"
    );

    click(&mut visual, HIDE_COUNT_BTN);
    draw(window, cx);
    assert!(
        visual.debug_bounds(COUNT_ITEM).is_none(),
        "Hide Count must hide the Count item"
    );
    bounds(&mut visual, OPTIONS_ITEM);

    // Reopen Options popup if clicking Hide Count closed it, then show Count again.
    if visual.debug_bounds(OPTIONS_POPUP).is_none() {
        click(&mut visual, OPTIONS_ITEM);
        draw(window, cx);
    }
    bounds(&mut visual, OPTIONS_POPUP);
    bounds(&mut visual, SHOW_COUNT_BTN);
    assert!(
        visual.debug_bounds(HIDE_COUNT_BTN).is_none(),
        "Hide Count must not appear while Count is hidden"
    );

    click(&mut visual, SHOW_COUNT_BTN);
    draw(window, cx);
    let count_again = bounds(&mut visual, COUNT_ITEM);
    let options_again = bounds(&mut visual, OPTIONS_ITEM);
    assert_inside(bar, count_again, "shown Count item returns inside tabs bar");
    assert!(
        count_again.right() <= options_again.left(),
        "shown Count item keeps order 0 before Options"
    );

    // Close Options popup if still open, then confirm Count still increments card `a`.
    if visual.debug_bounds(OPTIONS_POPUP).is_some() {
        click(&mut visual, OPTIONS_ITEM);
        draw(window, cx);
    }
    assert!(visual.debug_bounds(OPTIONS_POPUP).is_none());
    click(&mut visual, COUNT_ITEM);
    draw(window, cx);
    assert!(
        visual.debug_bounds("COUNT-a-3").is_some(),
        "Count click after showing again increments card `a` to 3"
    );
}

fn bounds(visual: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"))
}

fn tab_bar_rect(visual: &mut VisualTestContext, node: &str) -> Bounds<Pixels> {
    visual.update(|window, cx| {
        let tabs = shell::node_bounds(window, cx, node)
            .unwrap_or_else(|| panic!("missing node bounds for {node}"));
        let height = yard_ui::tab_bar_height(cx);
        Bounds::new(tabs.origin, gpui::size(tabs.size.width, height))
    })
}

fn assert_inside(outer: Bounds<Pixels>, inner: Bounds<Pixels>, label: &str) {
    assert!(
        inner.left() >= outer.left() - px(1.)
            && inner.top() >= outer.top() - px(1.)
            && inner.right() <= outer.right() + px(1.)
            && inner.bottom() <= outer.bottom() + px(2.),
        "{label}: {inner:?} is not inside {outer:?}"
    );
}

fn draw(window: WindowHandle<shell::Shell>, cx: &mut TestAppContext) {
    cx.run_until_parked();
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = bounds(visual, selector);
    visual.simulate_click(bounds.center(), Default::default());
    visual.run_until_parked();
}
