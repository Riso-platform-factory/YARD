#![cfg(feature = "dev")]
mod tour_tabs_support;
mod window_bars_support;
use gpui::{Role, TestAppContext};
use tour_tabs_support::*;
use yard_test::{capture_trace, press_key};

#[gpui::test]
fn dev_root_is_the_tour_list_with_no_open_tour(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        assert!(
            app.visual(cx).debug_bounds("tour-list").is_some(),
            "plain dev must show the Tours root"
        );
        assert!(app.visual(cx).debug_bounds("tour-search").is_some());
        assert!(cx.read(yard_shell::open_pages).is_empty());
        assert_eq!(cx.windows().len(), 1);
        assert_eq!(
            cx.read(|cx| yard_shell::application_window_title(cx).map(ToString::to_string)),
            Some(yard::startup::application().product.name.to_owned())
        );
        assert!(
            nodes(&app, cx)
                .iter()
                .any(|(_, n)| n.role() == Role::List && n.label() == Some("Tours"))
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
        assert_eq!(cx.read(yard_shell::open_pages), ["tour:cache_tour"]);
        selected(&app, cx, "Cache folder");
        group(
            trace,
            "tour-open",
            tracing::Level::INFO,
            &[("tour", "cache_tour"), ("via", "list")],
        );
        // A second public open must select the same page, without a duplicate tab.
        open(&app, cx, "cache_tour");
        assert_eq!(cx.read(yard_shell::open_pages), ["tour:cache_tour"]);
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
            cx.read(yard_shell::open_pages),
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
        assert_eq!(cx.read(yard_shell::open_pages), ["tour:cache_tour"]);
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
        assert_eq!(
            cx.read(yard_shell::open_pages),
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
        assert!(app.visual(cx).debug_bounds("tour-list").is_none());
        assert!(cx.read(yard_shell::open_pages).is_empty());
        assert!(
            cx.read(|cx| yard_shell::node_focus_handle(cx, "root"))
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
        assert_eq!(cx.read(yard_shell::open_pages), ["tour:websocket_tour"]);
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
        assert_eq!(cx.read(yard_shell::open_pages), ["tour:a11y_prefs_tour"]);
        selected(&app, cx, "Accessibility preferences");
        assert!(
            app.visual(cx)
                .debug_bounds("a11y-prefs-tour-card")
                .is_some()
        );
    });
}
