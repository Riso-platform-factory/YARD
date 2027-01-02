#![cfg(feature = "dev")]
mod tour_tabs_support;
mod window_bars_support;

use gpui::{Bounds, FocusHandle, Hsla, Pixels, Quad, Role, TestAppContext, px};
use tour_tabs_support::*;
use yard_test::{TestApp, capture_trace, press_key};

yard_test::install_before_main!();

const PAGE_TAB: &str = "Keyboard navigation";
const CASES_TAB: &str = "controls";
const CARD_CONTROLS: [&str; 5] = ["Button", "Add", "Preview", "Choice", "Tour input"];

fn all_sides_bordered(quad: &Quad) -> bool {
    quad.border_widths.top.as_f32() > 0.
        && quad.border_widths.right.as_f32() > 0.
        && quad.border_widths.bottom.as_f32() > 0.
        && quad.border_widths.left.as_f32() > 0.
}

fn control_bounds(app: &TestApp, cx: &mut TestAppContext) -> Vec<(&'static str, Bounds<Pixels>)> {
    let scale = app.visual(cx).update(|window, _| window.scale_factor()) as f64;
    let tree = nodes(app, cx);
    let specs: &[(&'static str, Role)] = &[
        (PAGE_TAB, Role::Tab),
        (CASES_TAB, Role::Tab),
        ("Button", Role::Button),
        ("Preview", Role::Switch),
        ("Choice", Role::ComboBox),
        ("Tour input", Role::TextInput),
    ];
    let mut result = Vec::with_capacity(specs.len() + 1);
    for &(label, role) in specs {
        let matches: Vec<_> = tree
            .iter()
            .filter(|(_, node)| node.role() == role && node.label() == Some(label))
            .collect();
        assert_eq!(
            matches.len(),
            1,
            "expected exactly one {role:?} node named {label:?}, found {}",
            matches.len()
        );
        let rect = matches[0]
            .1
            .bounds()
            .unwrap_or_else(|| panic!("missing bounds for {role:?} {label:?}"));
        let bounds = window_bars_support::rect(
            px((rect.x0 / scale) as f32),
            px((rect.y0 / scale) as f32),
            px((rect.x1 / scale) as f32),
            px((rect.y1 / scale) as f32),
        );
        result.push((label, bounds));
    }
    let add = app
        .visual(cx)
        .debug_bounds("ICON-Plus")
        .expect("Add icon button bounds");
    result.push(("Add", add));
    assert!(
        tree.iter()
            .any(|(_, node)| node.role() == Role::Button && node.label() == Some("Disabled")),
        "disabled fixture button must remain drawn"
    );
    result
}

fn bounds_of(targets: &[(&'static str, Bounds<Pixels>)], name: &str) -> Bounds<Pixels> {
    targets
        .iter()
        .find(|(label, _)| *label == name)
        .unwrap_or_else(|| panic!("missing target bounds for {name:?}"))
        .1
}

fn assert_visual_drawing_order(
    app: &TestApp,
    cx: &mut TestAppContext,
    targets: &[(&'static str, Bounds<Pixels>)],
) {
    let cases_bar = app
        .visual(cx)
        .debug_bounds("tour-cases:keyboard_nav_tour")
        .expect("Cases tab bar bounds");
    let page_tab = bounds_of(targets, PAGE_TAB);
    let cases_tab = bounds_of(targets, CASES_TAB);
    let button = bounds_of(targets, "Button");
    let add = bounds_of(targets, "Add");
    let preview = bounds_of(targets, "Preview");
    let choice = bounds_of(targets, "Choice");
    let input = bounds_of(targets, "Tour input");

    assert!(page_tab.bottom() <= cases_bar.top());
    assert!(cases_bar.dilate(px(2.)).contains(&cases_tab.center()));
    assert!(cases_tab.bottom() <= button.top());
    assert!(button.right() <= add.left());
    assert!(button.bottom() <= preview.top());
    assert!(preview.right() <= choice.left());
    assert!(preview.bottom() <= input.top());
}

fn focused_control(
    app: &TestApp,
    cx: &mut TestAppContext,
    targets: &[(&'static str, Bounds<Pixels>)],
) -> (&'static str, FocusHandle) {
    let mut visual = app.visual(cx);
    let (handle, quads, scale, border_focused): (Option<FocusHandle>, Vec<Quad>, f32, Hsla) =
        visual.update(|window, cx| {
            (
                window.focused(cx),
                window.painted_quads(),
                window.scale_factor(),
                yard_ui::color("border_focused", cx).expect("border_focused color"),
            )
        });
    let handle = handle.expect("a control must be focused");
    let to_px = |value: gpui::ScaledPixels| px(value.as_f32() / scale);
    let rings: Vec<Bounds<Pixels>> = quads
        .into_iter()
        .filter_map(|quad| {
            if quad.border_color != border_focused || !all_sides_bordered(&quad) {
                return None;
            }
            let rect = Bounds::new(quad.bounds.origin.map(to_px), quad.bounds.size.map(to_px));
            (rect.size.width > px(0.) && rect.size.height > px(0.)).then_some(rect)
        })
        .collect();
    assert!(
        !rings.is_empty(),
        "keyboard focus must paint a border_focused ring"
    );

    let mut matched: Vec<&'static str> = Vec::new();
    for ring in &rings {
        let center = ring.center();
        for &(label, bounds) in targets {
            if bounds.dilate(px(4.)).contains(&center) && !matched.contains(&label) {
                matched.push(label);
            }
        }
    }
    assert_eq!(
        matched.len(),
        1,
        "expected focus ring {rings:?} to identify exactly one control in {targets:?}, matched {matched:?}"
    );
    (matched[0], handle)
}

fn step_focus(
    app: &TestApp,
    cx: &mut TestAppContext,
    key: &str,
    targets: &[(&'static str, Bounds<Pixels>)],
) -> (&'static str, FocusHandle) {
    let mut visual = app.visual(cx);
    press_key(&mut visual, key);
    drop(visual);
    app.draw(cx);
    focused_control(app, cx, targets)
}

#[gpui::test]
fn tour_cases_tab_precedes_card_controls_in_tab_and_shift_tab_order(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let _env = Environment::new(&[("KEYBOARD_NAV_TOUR", "controls")]);
        let app = boot(cx);
        assert_eq!(
            app.visual(cx)
                .update(|window, cx| yard_shell::open_pages(window, cx)),
            ["tour:keyboard_nav_tour"]
        );
        selected(&app, cx, PAGE_TAB);
        selected(&app, cx, CASES_TAB);

        let targets = control_bounds(&app, cx);
        assert_visual_drawing_order(&app, cx, &targets);
        assert!(
            app.visual(cx).debug_bounds("yard-toggle-left").is_some(),
            "Tours left side bar toggle must be in the title bar"
        );
        assert!(
            app.visual(cx)
                .debug_bounds("yard-view-icon-tours")
                .is_some(),
            "Tours Activity Bar icon must be present"
        );

        // Start from the beginning of the window: Tab visits the left side bar toggle,
        // the active page tab, the Tours Activity Bar icon, then the tour page start.
        app.visual(cx).update(|window, cx| {
            window.blur(cx);
            window.activate_window();
        });
        app.draw(cx);

        press_key(&mut app.visual(cx), "tab");
        app.draw(cx);
        let toggle_handle = app
            .visual(cx)
            .update(|window, cx| window.focused(cx))
            .expect("first Tab stop must be the left side bar toggle");

        let (first_label, page_tab_handle) = step_focus(&app, cx, "tab", &targets);
        assert_eq!(
            first_label, PAGE_TAB,
            "second Tab stop must be the active page tab"
        );
        assert_ne!(page_tab_handle, toggle_handle);

        press_key(&mut app.visual(cx), "tab");
        app.draw(cx);
        let tours_icon_handle = app
            .visual(cx)
            .update(|window, cx| window.focused(cx))
            .expect("third Tab stop must be the Tours Activity Bar icon");
        assert_ne!(tours_icon_handle, toggle_handle);
        assert_ne!(tours_icon_handle, page_tab_handle);

        let expected_page_order: Vec<&str> =
            std::iter::once(CASES_TAB).chain(CARD_CONTROLS).collect();
        let mut forward_labels = Vec::with_capacity(expected_page_order.len());
        let mut forward_handles = Vec::with_capacity(expected_page_order.len());
        for _ in 0..expected_page_order.len() {
            let (label, handle) = step_focus(&app, cx, "tab", &targets);
            forward_labels.push(label);
            forward_handles.push(handle);
        }

        // One more Tab wraps back to the left side bar toggle, proving no extra stops exist.
        press_key(&mut app.visual(cx), "tab");
        app.draw(cx);
        assert_eq!(
            app.visual(cx).update(|window, cx| window.focused(cx)),
            Some(toggle_handle.clone()),
            "Tab past the last card control wraps back to the left side bar toggle"
        );

        // Shift-Tab from the toggle walks the page in exact reverse order, then back through chrome.
        let mut reverse_labels = Vec::with_capacity(expected_page_order.len());
        let mut reverse_handles = Vec::with_capacity(expected_page_order.len());
        for _ in 0..expected_page_order.len() {
            let (label, handle) = step_focus(&app, cx, "shift-tab", &targets);
            reverse_labels.push(label);
            reverse_handles.push(handle);
        }
        press_key(&mut app.visual(cx), "shift-tab");
        app.draw(cx);
        assert_eq!(
            app.visual(cx).update(|window, cx| window.focused(cx)),
            Some(tours_icon_handle),
            "Shift-Tab from Cases returns to the Tours Activity Bar icon"
        );
        let (back_to_page_tab, back_handle) = step_focus(&app, cx, "shift-tab", &targets);
        assert_eq!(back_to_page_tab, PAGE_TAB);
        assert_eq!(back_handle, page_tab_handle);
        press_key(&mut app.visual(cx), "shift-tab");
        app.draw(cx);
        assert_eq!(
            app.visual(cx).update(|window, cx| window.focused(cx)),
            Some(toggle_handle)
        );

        let expected_reverse_of_forward: Vec<&str> = forward_labels.iter().copied().rev().collect();
        let expected_reverse_handles: Vec<FocusHandle> =
            forward_handles.iter().cloned().rev().collect();
        assert_eq!(
            reverse_labels, expected_reverse_of_forward,
            "Shift-Tab must reverse forward Tab order"
        );
        assert_eq!(reverse_handles, expected_reverse_handles);

        assert_eq!(
            forward_labels, expected_page_order,
            "Tab from the tour page start must visit the Cases tab stop before the card's controls in drawing order"
        );
        let expected_reverse: Vec<&str> = expected_page_order.iter().copied().rev().collect();
        assert_eq!(
            reverse_labels, expected_reverse,
            "Shift-Tab must reverse the tour page's drawing order back through the Cases tab stop"
        );
    });
}

#[gpui::test]
fn opening_tour_tab_starts_page_focus_on_cases_before_card_controls(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        click(&app, cx, "tour-search");
        type_text(&mut app.visual(cx), "Keyboard navigation");
        app.draw(cx);
        // Clicking the row opens the tab while keeping focus on the row in the Tours view.
        click(&app, cx, "tour-row:keyboard_nav_tour");
        app.draw(cx);
        selected(&app, cx, PAGE_TAB);
        selected(&app, cx, CASES_TAB);
        let row_focus = app
            .visual(cx)
            .update(|window, cx| window.focused(cx))
            .expect("clicking a tour row keeps focus on that row");

        // Pressing Enter on the row moves focus into the page, starting on Cases.
        press_key(&mut app.visual(cx), "enter");
        app.draw(cx);

        let targets = control_bounds(&app, cx);
        assert_visual_drawing_order(&app, cx, &targets);

        let initial_focus = app
            .visual(cx)
            .update(|window, cx| window.focused(cx))
            .expect("Enter on a tour row must focus the page's first control");
        assert_ne!(
            initial_focus, row_focus,
            "Enter must move focus out of the Tours row into the page"
        );

        let mut forward = Vec::with_capacity(CARD_CONTROLS.len());
        let mut forward_handles = Vec::with_capacity(CARD_CONTROLS.len());
        for _ in 0..CARD_CONTROLS.len() {
            let (label, handle) = step_focus(&app, cx, "tab", &targets);
            forward.push(label);
            forward_handles.push(handle);
        }

        let mut reverse = Vec::with_capacity(CARD_CONTROLS.len());
        let mut reverse_handles = Vec::with_capacity(CARD_CONTROLS.len());
        for _ in 0..CARD_CONTROLS.len() {
            let (label, handle) = step_focus(&app, cx, "shift-tab", &targets);
            reverse.push(label);
            reverse_handles.push(handle);
        }

        // Shift-Tab must always reverse the steps taken forward, returning to initial_focus.
        assert_eq!(
            reverse_handles.last(),
            Some(&initial_focus),
            "Shift-Tab back the same number of stops must return to initial page focus"
        );
        assert_eq!(
            &reverse[..CARD_CONTROLS.len() - 1],
            forward[..CARD_CONTROLS.len() - 1]
                .iter()
                .copied()
                .rev()
                .collect::<Vec<_>>()
                .as_slice()
        );
        assert_eq!(
            &reverse_handles[..CARD_CONTROLS.len() - 1],
            forward_handles[..CARD_CONTROLS.len() - 1]
                .iter()
                .cloned()
                .rev()
                .collect::<Vec<_>>()
                .as_slice()
        );

        assert_eq!(
            forward, CARD_CONTROLS,
            "after opening the tour tab on the Cases stop, Tab must visit the card's controls in drawing order"
        );
        let expected_reverse: Vec<&str> = CARD_CONTROLS[..CARD_CONTROLS.len() - 1]
            .iter()
            .copied()
            .rev()
            .chain(std::iter::once(CASES_TAB))
            .collect();
        assert_eq!(
            reverse, expected_reverse,
            "Shift-Tab from the last card control must reverse through the card back to the Cases tab stop"
        );
    });
}
