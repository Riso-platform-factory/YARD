#![cfg(feature = "dev")]
mod tour_tabs_support;
mod window_bars_support;
use gpui::{Role, TestAppContext};
use tour_tabs_support::*;
use yard_test::{capture_trace, press_key};

yard_test::install_before_main!();

#[gpui::test]
fn dev_starts_with_tours_sidebar_open_hint_root_and_no_open_tour(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        let mut visual = app.visual(cx);
        let left_state = visual
            .update(|window, cx| yard_shell::side_bar_state(window, cx, yard_app::SideBar::Left))
            .expect("plain dev must register the Tours left side bar view");
        assert!(left_state.open, "fresh dev window opens on the Tours view");
        assert_eq!(left_state.view.as_deref(), Some("tours"));
        assert!(visual.debug_bounds("yard-view-icon-tours").is_some());
        let left_bar = visual
            .debug_bounds("yard-left-side-bar")
            .expect("left side bar drawn");
        let list = visual
            .debug_bounds("tour-list")
            .expect("Tours list drawn in the side bar");
        assert_eq!(
            left_bar.intersect(&list),
            list,
            "tour-list must live inside the left side bar"
        );
        assert!(visual.debug_bounds("tour-search").is_some());
        let body = visual.debug_bounds("yard-body").expect("body drawn");
        let hint = visual
            .debug_bounds("tours-hint")
            .expect("dev root must show the tours-hint label");
        assert_eq!(
            body.intersect(&hint),
            hint,
            "tours-hint must sit inside the body"
        );
        assert!(visual.debug_bounds("page-tabs").is_none());
        assert!(visual.debug_bounds("window-title").is_some());
        assert!(
            visual
                .update(|window, cx| yard_shell::open_pages(window, cx))
                .is_empty()
        );
        assert_eq!(cx.windows().len(), 1);
        assert_eq!(
            cx.read(|cx| yard_shell::application_window_title(cx).map(ToString::to_string)),
            Some(yard::startup::application().product.name.to_owned())
        );
        let tree = nodes(&app, cx);
        assert!(
            tree.iter()
                .any(|(_, n)| n.role() == Role::List && n.label() == Some("Tours"))
        );
        assert!(
            tree.iter()
                .any(|(_, n)| n.label() == Some("Choose a tour in the Tours side bar"))
        );
        assert!(
            !trace
                .groups()
                .iter()
                .any(|g| g.name.ends_with("-tour-init")),
            "unopened tours must not initialize"
        );
    });
}

#[gpui::test]
fn search_folds_case_and_accents_hides_empty_groups_and_has_empty_state(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        click(&app, cx, "tour-search");
        let before = trace.groups().len();
        type_text(&mut app.visual(cx), "cÁcHé");
        app.draw(cx);
        let mut visual = app.visual(cx);
        assert!(visual.debug_bounds("tour-row:cache_tour").is_some());
        assert!(visual.debug_bounds("tour-row:websocket_tour").is_none());
        assert!(visual.debug_bounds("tour-group:accessibility").is_none());
        assert!(visual.debug_bounds("tour-group:data-and-files").is_some());
        #[cfg(target_os = "macos")]
        press_key(&mut visual, "cmd-a");
        #[cfg(not(target_os = "macos"))]
        press_key(&mut visual, "ctrl-a");
        type_text(&mut visual, "zzzz-no-such-tour");
        app.draw(cx);
        assert!(
            nodes(&app, cx)
                .iter()
                .any(|(_, n)| n.label() == Some("No tours match"))
        );
        assert!(
            !trace.groups()[before..]
                .iter()
                .any(|g| g.name.contains("search")),
            "search must not log"
        );
    });
}

#[gpui::test]
fn list_click_opens_one_tab_and_repeat_click_only_selects_it(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        click(&app, cx, "tour-search");
        type_text(&mut app.visual(cx), "Cache folder");
        app.draw(cx);
        click(&app, cx, "tour-row:cache_tour");
        assert_eq!(
            app.visual(cx)
                .update(|window, cx| yard_shell::open_pages(window, cx)),
            ["tour:cache_tour"]
        );
        selected(&app, cx, "Cache folder");
        let row_focus = app
            .visual(cx)
            .update(|window, cx| window.focused(cx))
            .expect("row keeps focus on click");
        group(
            trace,
            "tour-open",
            tracing::Level::INFO,
            &[("tour", "cache_tour"), ("via", "list")],
        );
        // A repeat click on the row selects the same tab without duplicating it and keeps row focus.
        click(&app, cx, "tour-row:cache_tour");
        assert_eq!(
            app.visual(cx)
                .update(|window, cx| yard_shell::open_pages(window, cx)),
            ["tour:cache_tour"]
        );
        assert_eq!(
            app.visual(cx).update(|window, cx| window.focused(cx)),
            Some(row_focus),
            "clicking a row keeps focus in the Tours view"
        );
        // A second public open must select the same page, without a duplicate tab.
        open(&app, cx, "cache_tour");
        assert_eq!(
            app.visual(cx)
                .update(|window, cx| yard_shell::open_pages(window, cx)),
            ["tour:cache_tour"]
        );
    });
}

#[gpui::test]
fn arrows_move_between_filtered_rows_and_enter_opens_the_highlighted_tour(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        click(&app, cx, "tour-search");
        type_text(&mut app.visual(cx), "icons");
        app.draw(cx);
        let mut visual = app.visual(cx);
        press_key(&mut visual, "down");
        press_key(&mut visual, "down");
        press_key(&mut visual, "up");
        press_key(&mut visual, "enter");
        app.draw(cx);
        assert_eq!(
            app.visual(cx)
                .update(|window, cx| yard_shell::open_pages(window, cx)),
            ["tour:icon_set_tour"],
            "Built-in icons precedes Product icons"
        );
    });
}

#[gpui::test]
fn command_palette_opens_tour_with_palette_provenance(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        let mut visual = app.visual(cx);
        #[cfg(target_os = "macos")]
        press_key(&mut visual, "cmd-shift-p");
        #[cfg(not(target_os = "macos"))]
        press_key(&mut visual, "ctrl-shift-p");
        type_text(&mut visual, "Tours: Open Cache folder");
        app.draw(cx);
        assert!(
            nodes(&app, cx)
                .iter()
                .any(|(_, n)| n.label() == Some("Tours: Open Cache folder")),
            "palette must expose the tour command"
        );
        press_key(&mut visual, "enter");
        app.draw(cx);
        assert_eq!(
            app.visual(cx)
                .update(|window, cx| yard_shell::open_pages(window, cx)),
            ["tour:cache_tour"]
        );
        group(
            trace,
            "tour-open",
            tracing::Level::INFO,
            &[("tour", "cache_tour"), ("via", "palette")],
        );
    });
}

#[gpui::test]
fn variables_open_tabs_in_catalog_order_select_requested_case_before_frame(
    cx: &mut TestAppContext,
) {
    capture_trace(|trace| {
        let _env = Environment::new(&[("VIRTUAL_LIST_TOUR", "chat"), ("WEBSOCKET_TOUR", "events")]);
        let app = boot(cx);
        let left_state = app
            .visual(cx)
            .update(|window, cx| yard_shell::side_bar_state(window, cx, yard_app::SideBar::Left))
            .expect("tours view registered with page tour variables");
        assert!(
            !left_state.open,
            "page tour variables start the left side bar closed"
        );
        assert!(
            app.visual(cx)
                .debug_bounds("yard-view-icon-tours")
                .is_some()
        );
        assert!(app.visual(cx).debug_bounds("yard-left-side-bar").is_none());
        assert_eq!(
            app.visual(cx)
                .update(|window, cx| yard_shell::open_pages(window, cx)),
            ["tour:virtual_list_tour", "tour:websocket_tour"]
        );
        selected(&app, cx, "WebSocket");
        assert!(
            app.visual(cx)
                .debug_bounds("websocket-tour-subscribe")
                .is_some()
        );
        for name in ["virtual_list_tour", "websocket_tour"] {
            group(
                trace,
                "tour-open",
                tracing::Level::INFO,
                &[("tour", name), ("via", "variable")],
            );
        }
    });
}

#[gpui::test]
fn own_window_variable_keeps_its_existing_root(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let _env = Environment::new(&[("LAYOUT_TOUR", "card")]);
        let app = boot(cx);
        let mut visual = app.visual(cx);
        assert!(
            visual
                .update(|window, cx| yard_shell::side_bar_state(
                    window,
                    cx,
                    yard_app::SideBar::Left
                ))
                .is_none(),
            "own-window tour registers no Tours side bar view"
        );
        assert!(visual.debug_bounds("yard-view-icon-tours").is_none());
        assert!(visual.debug_bounds("tour-list").is_none());
        assert!(visual.debug_bounds("tours-hint").is_none());
        assert!(
            visual
                .update(|window, cx| yard_shell::open_pages(window, cx))
                .is_empty()
        );
        assert!(
            visual
                .update(|window, cx| yard_shell::node_focus_handle(window, cx, "root"))
                .is_some(),
            "layout_tour keeps its root"
        );
    });
}

#[gpui::test]
fn refused_unknown_case_keeps_a_tab_and_warns(cx: &mut TestAppContext) {
    yard_test::capture_logs(|trace| {
        let _env = Environment::new(&[("WEBSOCKET_TOUR", "not-a-case")]);
        let app = boot(cx);
        assert_eq!(
            app.visual(cx)
                .update(|window, cx| yard_shell::open_pages(window, cx)),
            ["tour:websocket_tour"]
        );
        assert!(
            !trace.warnings().is_empty(),
            "a previously refused case still warns"
        );
        assert!(
            nodes(&app, cx).iter().any(|(_, n)| n
                .label()
                .is_some_and(|s| s.to_ascii_lowercase().contains("unknown")
                    || s.to_ascii_lowercase().contains("refused"))),
            "the tab explains the refusal"
        );
    });
}

#[gpui::test]
fn ignored_unknown_case_opens_the_first_case(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let _env = Environment::new(&[("A11Y_PREFS_TOUR", "not-on")]);
        let app = boot(cx);
        assert_eq!(
            app.visual(cx)
                .update(|window, cx| yard_shell::open_pages(window, cx)),
            ["tour:a11y_prefs_tour"]
        );
        selected(&app, cx, "Accessibility preferences");
        assert!(
            app.visual(cx)
                .debug_bounds("a11y-prefs-tour-card")
                .is_some()
        );
    });
}
