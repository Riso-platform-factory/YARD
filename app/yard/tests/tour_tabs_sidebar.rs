//! S47 acceptance tests for `app/yard`: the Tours list lives in a left side bar view.
#![cfg(feature = "dev")]

mod tour_tabs_support;
mod window_bars_support;

use gpui::{Bounds, Pixels, Role, TestAppContext, VisualTestContext, accesskit::Toggled, px};
use std::{cell::RefCell, time::Duration};
use tour_tabs_support::*;
use window_bars_support::{
    ACTIVITY, BODY, LEFT, bounds as rect_bounds, draw, resize, state as side_bar,
};
use yard_app::SideBar;
use yard_shell::{AutostartBackend, ClosePage, SecretStore, TrayBackend};
use yard_test::{TestApp, capture_trace, press_key};

yard_test::install_before_main!();

type RowPaint = Vec<(gpui::Background, gpui::Hsla)>;

fn assert_inside(outer: Bounds<Pixels>, inner: Bounds<Pixels>, label: &str) {
    assert!(
        inner.left() >= outer.left() - px(1.)
            && inner.top() >= outer.top() - px(1.)
            && inner.right() <= outer.right() + px(1.)
            && inner.bottom() <= outer.bottom() + px(1.),
        "{label}: {inner:?} is not inside {outer:?}"
    );
}

fn selected_list_items(app: &TestApp, cx: &mut TestAppContext) -> Vec<String> {
    nodes(app, cx)
        .into_iter()
        .filter_map(|(_, node)| {
            (node.role() == Role::ListItem && node.is_selected() == Some(true))
                .then(|| node.label().unwrap_or_default().to_owned())
        })
        .collect()
}

fn check_tours_icon_toggled(
    app: &TestApp,
    cx: &mut TestAppContext,
    expected: Toggled,
    context: &str,
    failures: &mut Vec<String>,
) {
    let tree = nodes(app, cx);
    let mut visual = app.visual(cx);
    let target = rect_bounds(&mut visual, "yard-view-icon-tours");
    let scale = visual.update(|window, _| window.scale_factor()) as f64;
    let icon = tree
        .iter()
        .find_map(|(_, node)| {
            if node.role() != Role::Button {
                return None;
            }
            let rect = node.bounds()?;
            let tol = 2.0;
            let matches = ((rect.x0 / scale) as f32 - f32::from(target.left())).abs() <= tol
                && ((rect.y0 / scale) as f32 - f32::from(target.top())).abs() <= tol
                && ((rect.x1 / scale) as f32 - f32::from(target.right())).abs() <= tol
                && ((rect.y1 / scale) as f32 - f32::from(target.bottom())).abs() <= tol;
            matches.then_some(node)
        })
        .unwrap_or_else(|| panic!("{context}: missing Role::Button node for yard-view-icon-tours"));
    assert_eq!(
        icon.label(),
        Some("Tours"),
        "{context}: Tours view icon label"
    );
    if icon.toggled() != Some(expected) {
        failures.push(format!(
            "{context}: Tours view icon toggled state: got {:?}, expected Some({expected:?})",
            icon.toggled()
        ));
    }
}

fn row_paint(visual: &mut VisualTestContext, selector: &'static str) -> RowPaint {
    let row = rect_bounds(visual, selector);
    visual.update(|window, _| {
        let scale = window.scale_factor();
        window
            .painted_quads()
            .into_iter()
            .filter_map(|quad| {
                let rect = quad.bounds.map(|edge| px(edge.as_f32() / scale));
                let overlap = rect.intersect(&row).size;
                (overlap.width > px(0.)
                    && overlap.height > px(0.)
                    && rect.size.height <= row.size.height + px(2.))
                .then_some((quad.background, quad.border_color))
            })
            .collect()
    })
}

fn restart_dev(cx: &mut TestAppContext, home: &TestApp) {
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

#[gpui::test]
fn fresh_window_without_variables_opens_tours_sidebar_with_activity_icon_and_hint_root(
    cx: &mut TestAppContext,
) {
    capture_trace(|_| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        let mut visual = app.visual(cx);

        // Left side bar is open on `tours` with its Activity Bar icon.
        let left_state = visual
            .update(|window, cx| yard_shell::side_bar_state(window, cx, SideBar::Left))
            .expect("tours view must register in the left side bar");
        assert!(left_state.open, "fresh dev window opens the left side bar");
        assert_eq!(left_state.view.as_deref(), Some("tours"));

        let activity = rect_bounds(&mut visual, ACTIVITY);
        let icon = rect_bounds(&mut visual, "yard-view-icon-tours");
        assert_inside(activity, icon, "Tours icon inside Activity Bar");

        let left_bar = rect_bounds(&mut visual, LEFT);
        let list = rect_bounds(&mut visual, "tour-list");
        let search = rect_bounds(&mut visual, "tour-search");
        assert_inside(left_bar, list, "tour-list inside left side bar");
        assert_inside(left_bar, search, "tour-search inside left side bar");

        // Rows fill the side bar's width (no card around the list).
        let row = rect_bounds(&mut visual, "tour-row:app_menu_bar_tour");
        assert_inside(left_bar, row, "tour row inside left side bar");
        assert!(
            row.size.width >= left_bar.size.width * 0.75,
            "side bar row must fill the side bar width: row={row:?}, side_bar={left_bar:?}"
        );

        // Root shows only the centered hint label; no page is open and no tab strip exists.
        let body = rect_bounds(&mut visual, BODY);
        let hint = rect_bounds(&mut visual, "tours-hint");
        assert_inside(body, hint, "tours-hint inside body");
        assert!(
            (hint.center().x - body.center().x).abs() <= px(4.)
                && (hint.center().y - body.center().y).abs() <= px(4.),
            "tours-hint must be centered in the body: hint={hint:?}, body={body:?}"
        );
        assert!(
            visual
                .update(|window, cx| yard_shell::open_pages(window, cx))
                .is_empty()
        );
        assert!(visual.debug_bounds("page-tabs").is_none());
        assert!(visual.debug_bounds("window-title").is_some());

        // Accessibility: Activity Bar icon, left side bar, list, and hint.
        let mut toggled_failures = Vec::new();
        let tree = nodes(&app, cx);
        assert!(
            tree.iter()
                .any(|(_, n)| n.role() == Role::Group && n.label() == Some("Tours"))
        );
        assert!(
            tree.iter()
                .any(|(_, n)| n.role() == Role::List && n.label() == Some("Tours"))
        );
        assert!(
            tree.iter()
                .any(|(_, n)| n.label() == Some("Choose a tour in the Tours side bar"))
        );
        check_tours_icon_toggled(
            &app,
            cx,
            Toggled::True,
            "fresh open Tours side bar",
            &mut toggled_failures,
        );

        // Clicking the Activity Bar icon closes and reopens the Tours view.
        click(&app, cx, "yard-view-icon-tours");
        let mut visual = app.visual(cx);
        assert!(!side_bar(&mut visual, SideBar::Left).open);
        assert!(visual.debug_bounds(LEFT).is_none());
        assert!(visual.debug_bounds("tour-list").is_none());
        assert!(visual.debug_bounds("yard-view-icon-tours").is_some());
        assert!(visual.debug_bounds("tours-hint").is_some());
        check_tours_icon_toggled(
            &app,
            cx,
            Toggled::False,
            "after clicking icon to close",
            &mut toggled_failures,
        );

        click(&app, cx, "yard-view-icon-tours");
        let mut visual = app.visual(cx);
        let reopened = side_bar(&mut visual, SideBar::Left);
        assert!(reopened.open);
        assert_eq!(reopened.view.as_deref(), Some("tours"));
        assert!(visual.debug_bounds("tour-list").is_some());
        check_tours_icon_toggled(
            &app,
            cx,
            Toggled::True,
            "after clicking icon to reopen",
            &mut toggled_failures,
        );

        // Toggling the left side bar with the platform shortcut keeps the icon state in sync.
        let toggle_key = if cfg!(target_os = "macos") {
            "cmd-b"
        } else {
            "ctrl-b"
        };
        press_key(&mut app.visual(cx), toggle_key);
        app.draw(cx);
        assert!(!side_bar(&mut app.visual(cx), SideBar::Left).open);
        check_tours_icon_toggled(
            &app,
            cx,
            Toggled::False,
            "after shortcut closes side bar",
            &mut toggled_failures,
        );

        press_key(&mut app.visual(cx), toggle_key);
        app.draw(cx);
        assert!(side_bar(&mut app.visual(cx), SideBar::Left).open);
        check_tours_icon_toggled(
            &app,
            cx,
            Toggled::True,
            "after shortcut reopens side bar",
            &mut toggled_failures,
        );

        assert!(
            toggled_failures.is_empty(),
            "Tours Activity Bar icon toggled mismatches:\n{}",
            toggled_failures.join("\n")
        );
    });
}

#[gpui::test]
fn click_keeps_focus_in_view_second_click_selects_and_enter_focuses_page(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        resize(app.window().into(), cx, 1400., 16000.);

        // Click opens the tab and keeps focus on the row in the Tours view.
        click(&app, cx, "tour-row:cache_tour");
        assert_eq!(
            app.visual(cx)
                .update(|window, cx| yard_shell::open_pages(window, cx)),
            ["tour:cache_tour"]
        );
        selected(&app, cx, "Cache folder");
        assert!(app.visual(cx).debug_bounds("tours-hint").is_none());
        let clicked_focus = app
            .visual(cx)
            .update(|window, cx| window.focused(cx))
            .expect("clicked row keeps focus");

        // Pressing Down from that focus stays in the Tours view and moves to the next row.
        press_key(&mut app.visual(cx), "down");
        app.draw(cx);
        let after_down = app
            .visual(cx)
            .update(|window, cx| window.focused(cx))
            .expect("down moves to neighbour row in Tours view");
        assert_ne!(
            after_down, clicked_focus,
            "arrow key after clicking a row must browse rows in the Tours view"
        );
        // Pressing Up returns to the exact clicked row handle.
        press_key(&mut app.visual(cx), "up");
        app.draw(cx);
        assert_eq!(
            app.visual(cx).update(|window, cx| window.focused(cx)),
            Some(clicked_focus.clone()),
            "focus remained in the Tours view's row list after click"
        );

        // Open a second tour by click, then click the first tour again: only selects, no duplicate.
        click(&app, cx, "tour-row:keyboard_nav_tour");
        assert_eq!(
            app.visual(cx)
                .update(|window, cx| yard_shell::open_pages(window, cx)),
            ["tour:cache_tour", "tour:keyboard_nav_tour"]
        );
        selected(&app, cx, "Keyboard navigation");
        click(&app, cx, "tour-row:cache_tour");
        assert_eq!(
            app.visual(cx)
                .update(|window, cx| yard_shell::open_pages(window, cx)),
            ["tour:cache_tour", "tour:keyboard_nav_tour"],
            "second click must not open a duplicate tab"
        );
        selected(&app, cx, "Cache folder");
        assert_eq!(
            app.visual(cx).update(|window, cx| window.focused(cx)),
            Some(clicked_focus.clone()),
            "second click keeps focus on the row in the Tours view"
        );

        // Enter on a row opens/selects the tab AND moves focus into the page.
        press_key(&mut app.visual(cx), "enter");
        app.draw(cx);
        let page_focus = app
            .visual(cx)
            .update(|window, cx| window.focused(cx))
            .expect("Enter must move focus into the page");
        assert_ne!(
            page_focus, clicked_focus,
            "Enter must move focus out of the Tours row into the page"
        );

        // Also test Enter opening a brand-new tour from search.
        click(&app, cx, "tour-search");
        type_text(&mut app.visual(cx), "Accessibility preferences");
        app.draw(cx);
        let mut visual = app.visual(cx);
        press_key(&mut visual, "down");
        app.draw(cx);
        let row_focus = app
            .visual(cx)
            .update(|window, cx| window.focused(cx))
            .expect("row focused before Enter");
        press_key(&mut visual, "enter");
        app.draw(cx);
        assert!(
            app.visual(cx)
                .update(|window, cx| yard_shell::open_pages(window, cx))
                .contains(&"tour:a11y_prefs_tour".to_owned())
        );
        selected(&app, cx, "Accessibility preferences");
        let opened_page_focus = app
            .visual(cx)
            .update(|window, cx| window.focused(cx))
            .expect("Enter on an unopened tour must focus the page");
        assert_ne!(opened_page_focus, row_focus);
    });
}

#[gpui::test]
fn selected_row_follows_selection_ctrl_tab_close_and_non_tour_pages(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        resize(app.window().into(), cx, 1400., 16000.);

        // With no page open, no row is selected even after moving arrow focus.
        assert!(selected_list_items(&app, cx).is_empty());
        click(&app, cx, "tour-search");
        press_key(&mut app.visual(cx), "down");
        app.draw(cx);
        assert!(
            selected_list_items(&app, cx).is_empty(),
            "arrow focus alone must not mark a tour row selected when no page is open"
        );

        let unselected_paint = row_paint(&mut app.visual(cx), "tour-row:cache_tour");

        // Click cache_tour -> only Cache folder row is selected (a11y and paint).
        click(&app, cx, "tour-row:cache_tour");
        assert_eq!(selected_list_items(&app, cx), ["Cache folder"]);
        // Move mouse away so hover does not confound selected paint.
        let body_center = rect_bounds(&mut app.visual(cx), BODY).center();
        app.visual(cx)
            .simulate_mouse_move(body_center, None, Default::default());
        app.draw(cx);
        let selected_paint = row_paint(&mut app.visual(cx), "tour-row:cache_tour");
        assert_ne!(
            selected_paint, unselected_paint,
            "the selected tour's row must be drawn selected"
        );

        // Click a11y_prefs_tour -> selected row moves to Accessibility preferences.
        click(&app, cx, "tour-row:a11y_prefs_tour");
        assert_eq!(selected_list_items(&app, cx), ["Accessibility preferences"]);

        // ctrl-tab / ctrl-shift-tab cycle pages only and move selected row in sync.
        press_key(&mut app.visual(cx), "ctrl-tab");
        app.draw(cx);
        assert_eq!(selected_list_items(&app, cx), ["Cache folder"]);
        press_key(&mut app.visual(cx), "ctrl-shift-tab");
        app.draw(cx);
        assert_eq!(selected_list_items(&app, cx), ["Accessibility preferences"]);

        // Opening a non-tour page (Settings) clears tour row selection; closing restores it.
        app.visual(cx).dispatch_action(settings_editor::Open);
        app.draw(cx);
        assert!(
            selected_list_items(&app, cx).is_empty(),
            "with a non-tour page selected, no tour row may be selected"
        );
        app.visual(cx).dispatch_action(ClosePage);
        app.draw(cx);
        assert_eq!(selected_list_items(&app, cx), ["Accessibility preferences"]);

        // Closing a11y_prefs_tour returns selection to Cache folder.
        close(&app, cx, "a11y_prefs_tour");
        assert_eq!(selected_list_items(&app, cx), ["Cache folder"]);

        // Closing the last tour shows the hint root and clears all row selection.
        close(&app, cx, "cache_tour");
        assert!(
            app.visual(cx)
                .update(|window, cx| yard_shell::open_pages(window, cx))
                .is_empty()
        );
        assert!(app.visual(cx).debug_bounds("tours-hint").is_some());
        assert!(selected_list_items(&app, cx).is_empty());
    });
}

#[gpui::test]
fn search_and_empty_state_work_inside_the_tours_sidebar_view(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        let left_bar = rect_bounds(&mut app.visual(cx), LEFT);

        click(&app, cx, "tour-search");
        let before = trace.groups().len();
        type_text(&mut app.visual(cx), "cÁcHé");
        app.draw(cx);

        let mut visual = app.visual(cx);
        let cache_row = rect_bounds(&mut visual, "tour-row:cache_tour");
        let data_group = rect_bounds(&mut visual, "tour-group:data-and-files");
        assert_inside(left_bar, cache_row, "filtered row inside left side bar");
        assert_inside(left_bar, data_group, "filtered group inside left side bar");
        assert!(visual.debug_bounds("tour-row:websocket_tour").is_none());
        assert!(visual.debug_bounds("tour-group:accessibility").is_none());

        #[cfg(target_os = "macos")]
        press_key(&mut visual, "cmd-a");
        #[cfg(not(target_os = "macos"))]
        press_key(&mut visual, "ctrl-a");
        type_text(&mut visual, "zzzz-no-such-tour");
        app.draw(cx);

        let scale = app.visual(cx).update(|window, _| window.scale_factor()) as f64;
        let empty = nodes(&app, cx)
            .into_iter()
            .find(|(_, n)| n.label() == Some("No tours match"))
            .expect("empty state label inside Tours view");
        let rect = empty.1.bounds().expect("empty state bounds");
        let empty_bounds = window_bars_support::rect(
            px((rect.x0 / scale) as f32),
            px((rect.y0 / scale) as f32),
            px((rect.x1 / scale) as f32),
            px((rect.y1 / scale) as f32),
        );
        assert_inside(left_bar, empty_bounds, "empty state inside left side bar");
        assert!(
            !trace.groups()[before..]
                .iter()
                .any(|g| g.name.contains("search")),
            "search must not log"
        );
    });
}

#[gpui::test]
fn page_tour_variable_starts_sidebar_closed_with_icon_and_selected_tab(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let _env = Environment::new(&[("A11Y_PREFS_TOUR", "on")]);
        let app = boot(cx);
        let mut visual = app.visual(cx);

        let left_state = visual
            .update(|window, cx| yard_shell::side_bar_state(window, cx, SideBar::Left))
            .expect("tours view stays registered with a page tour variable");
        assert!(
            !left_state.open,
            "page tour variable must start the left side bar closed"
        );
        assert_eq!(left_state.view.as_deref(), Some("tours"));
        assert!(visual.debug_bounds(LEFT).is_none());
        assert!(visual.debug_bounds("tour-list").is_none());
        assert!(visual.debug_bounds("yard-view-icon-tours").is_some());
        assert!(visual.debug_bounds("window-title").is_none());
        assert!(visual.debug_bounds("tours-hint").is_none());

        let mut toggled_failures = Vec::new();
        assert_eq!(
            app.visual(cx)
                .update(|window, cx| yard_shell::open_pages(window, cx)),
            ["tour:a11y_prefs_tour"]
        );
        selected(&app, cx, "Accessibility preferences");
        check_tours_icon_toggled(
            &app,
            cx,
            Toggled::False,
            "closed Tours side bar at start",
            &mut toggled_failures,
        );

        // Opening the side bar from its Activity Bar icon shows the active tour row selected.
        click(&app, cx, "yard-view-icon-tours");
        resize(app.window().into(), cx, 1400., 16000.);
        assert!(side_bar(&mut app.visual(cx), SideBar::Left).open);
        assert!(app.visual(cx).debug_bounds("tour-list").is_some());
        assert_eq!(selected_list_items(&app, cx), ["Accessibility preferences"]);
        check_tours_icon_toggled(
            &app,
            cx,
            Toggled::True,
            "after opening Tours side bar",
            &mut toggled_failures,
        );
        assert!(
            toggled_failures.is_empty(),
            "Tours Activity Bar icon toggled mismatches:\n{}",
            toggled_failures.join("\n")
        );
    });
}

#[gpui::test]
fn own_window_variable_registers_no_tours_view_and_owns_root(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let _env = Environment::new(&[("LAYOUT_TOUR", "card")]);
        let app = boot(cx);
        let mut visual = app.visual(cx);

        assert!(
            visual
                .update(|window, cx| yard_shell::side_bar_state(window, cx, SideBar::Left))
                .is_none(),
            "own-window tour variable must register no Tours view"
        );
        assert!(visual.debug_bounds("yard-view-icon-tours").is_none());
        assert!(visual.debug_bounds(LEFT).is_none());
        assert!(visual.debug_bounds("tour-list").is_none());
        assert!(visual.debug_bounds("tours-hint").is_none());
        assert!(visual.debug_bounds("page-tabs").is_none());
        assert!(visual.debug_bounds("window-title").is_some());
        assert!(
            visual
                .update(|window, cx| yard_shell::open_pages(window, cx))
                .is_empty()
        );
        assert!(
            visual
                .update(|window, cx| yard_shell::node_focus_handle(window, cx, "root"))
                .is_some(),
            "layout_tour owns the root"
        );
    });
}

#[gpui::test]
fn restored_window_keeps_saved_tours_sidebar_state(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let _env = Environment::new(&[]);
        let home = boot(cx);

        // First tracked run: starts open on tours; user closes it and saves session.
        {
            let mut tracked = cx.new_app();
            restart_dev(&mut tracked, &home);
            let window = tracked.windows()[0];
            resize(window, &mut tracked, 1400., 900.);
            let mut visual = VisualTestContext::from_window(window, &tracked);
            let initial = side_bar(&mut visual, SideBar::Left);
            assert!(initial.open && initial.view.as_deref() == Some("tours"));
            let icon = rect_bounds(&mut visual, "yard-view-icon-tours").center();
            visual.simulate_click(icon, Default::default());
            draw(window, &mut tracked);
            assert!(!side_bar(&mut visual, SideBar::Left).open);
            tracked.executor().advance_clock(Duration::from_secs(1));
            tracked.run_until_parked();
        }

        // Restored run: stays closed instead of forcing Tours open again.
        {
            let mut restored = cx.new_app();
            restart_dev(&mut restored, &home);
            let window = restored.windows()[0];
            resize(window, &mut restored, 1400., 900.);
            let mut visual = VisualTestContext::from_window(window, &restored);
            let state = side_bar(&mut visual, SideBar::Left);
            assert!(
                !state.open,
                "a restored window must keep its saved closed side bar state"
            );
            assert_eq!(state.view.as_deref(), Some("tours"));
            assert!(visual.debug_bounds(LEFT).is_none());
            assert!(visual.debug_bounds("yard-view-icon-tours").is_some());

            // Reopen, save, and verify restored open state too.
            let icon = rect_bounds(&mut visual, "yard-view-icon-tours").center();
            visual.simulate_click(icon, Default::default());
            draw(window, &mut restored);
            assert!(side_bar(&mut visual, SideBar::Left).open);
            restored.executor().advance_clock(Duration::from_secs(1));
            restored.run_until_parked();
        }

        let mut reopened = cx.new_app();
        restart_dev(&mut reopened, &home);
        let window = reopened.windows()[0];
        resize(window, &mut reopened, 1400., 900.);
        let mut visual = VisualTestContext::from_window(window, &reopened);
        let state = side_bar(&mut visual, SideBar::Left);
        assert!(state.open && state.view.as_deref() == Some("tours"));
        assert!(visual.debug_bounds("tour-list").is_some());
    });
}

#[gpui::test]
fn tours_view_and_hint_strings_are_localized_in_en_and_vi(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let _env = Environment::new(&[]);
        for locale in ["en", "vi"] {
            let mut run = cx.new_app();
            let app = builder(locale).boot(&mut run);
            resize(app.window().into(), &mut run, 1400., 900.);
            let mut visual = app.visual(&run);
            let body = rect_bounds(&mut visual, BODY);
            let hint_bounds = rect_bounds(&mut visual, "tours-hint");
            assert_inside(body, hint_bounds, "tours-hint inside body");

            let tree = nodes(&app, &mut run);
            let expected_view_title =
                run.read(|cx| yard_i18n::t(cx, "tour_list.title").to_string());
            if locale == "en" {
                assert_eq!(expected_view_title, "Tours");
            } else {
                assert!(!expected_view_title.trim().is_empty());
                assert_ne!(expected_view_title, "Tours");
                assert_ne!(expected_view_title, "tour_list.title");
            }

            // Activity Bar icon, left side bar group, and Tours list all use the localized title.
            assert!(
                tree.iter().any(|(_, n)| n.role() == Role::Button
                    && n.label() == Some(expected_view_title.as_str())),
                "{locale}: Activity Bar icon must be named {expected_view_title:?}"
            );
            assert!(
                tree.iter().any(|(_, n)| n.role() == Role::Group
                    && n.label() == Some(expected_view_title.as_str())),
                "{locale}: left side bar group must be named {expected_view_title:?}"
            );
            assert!(
                tree.iter().any(|(_, n)| n.role() == Role::List
                    && n.label() == Some(expected_view_title.as_str())),
                "{locale}: Tours list must be named {expected_view_title:?}"
            );

            // Root hint text: exact English sentence in en, translated Vietnamese text in vi.
            let scale = app.visual(&run).update(|window, _| window.scale_factor()) as f64;
            let hint_node = tree
                .iter()
                .find(|(_, n)| {
                    n.role() == Role::Label
                        && n.bounds().is_some_and(|b| {
                            let cx_px = ((b.x0 + b.x1) / 2. / scale) as f32;
                            let cy_px = ((b.y0 + b.y1) / 2. / scale) as f32;
                            hint_bounds
                                .dilate(px(2.))
                                .contains(&gpui::point(px(cx_px), px(cy_px)))
                        })
                })
                .unwrap_or_else(|| panic!("{locale}: missing accessible label for tours-hint"));
            let hint_label = hint_node.1.label().expect("tours-hint accessible label");
            if locale == "en" {
                assert_eq!(hint_label, "Choose a tour in the Tours side bar");
            } else {
                assert!(!hint_label.trim().is_empty());
                assert_ne!(hint_label, "Choose a tour in the Tours side bar");
                assert!(!hint_label.starts_with("tour_list."));
            }
        }
    });
}
