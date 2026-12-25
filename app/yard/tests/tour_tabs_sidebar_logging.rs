//! S47 logging acceptance tests for `app/yard`: `tour-list-view` and `tour-open` (`via=list`).
#![cfg(feature = "dev")]

mod tour_tabs_support;
mod window_bars_support;

use gpui::TestAppContext;
use tour_tabs_support::*;
use tracing::Level;
use window_bars_support::resize;
use yard_test::{capture_logs, press_key};

yard_test::install_before_main!();

#[gpui::test]
fn tour_list_view_and_tour_open_via_list_log_with_expected_levels_and_fields(
    cx: &mut TestAppContext,
) {
    capture_logs(|trace| {
        // 1. Fresh dev window without variables: `tour-list-view` (DEBUG, no fields) runs once
        //    when the view's body is created; toggling closed/open does not recreate it.
        {
            let _env = Environment::new(&[]);
            let mut run = cx.new_app();
            let mark = trace.groups().len();
            let app = boot(&mut run);
            resize(app.window().into(), &mut run, 1400., 16000.);

            let groups = trace.groups();
            let view_groups: Vec<_> = groups[mark..]
                .iter()
                .filter(|g| g.name == "tour-list-view")
                .collect();
            assert_eq!(
                view_groups.len(),
                1,
                "opening the Tours view in a fresh window must log tour-list-view once: {:?}",
                &groups[mark..]
            );
            assert_eq!(view_groups[0].level, Level::DEBUG);
            assert!(
                view_groups[0].fields.is_empty(),
                "tour-list-view has no fields: {:?}",
                view_groups[0].fields
            );

            // Closing and reopening reuses the cached view entity without another `tour-list-view`.
            let after_create = trace.groups().len();
            click(&app, &mut run, "yard-view-icon-tours");
            click(&app, &mut run, "yard-view-icon-tours");
            assert!(
                !trace.groups()[after_create..]
                    .iter()
                    .any(|g| g.name == "tour-list-view"),
                "reopening a cached Tours view must not recreate it"
            );

            // Clicking a row opens the tour with `tour-open{tour, via=list}` at INFO.
            let click_mark = trace.groups().len();
            click(&app, &mut run, "tour-row:cache_tour");
            assert!(
                trace.groups()[click_mark..]
                    .iter()
                    .any(|g| g.name == "tour-open"
                        && g.level == Level::INFO
                        && g.fields.get("tour").map(String::as_str) == Some("cache_tour")
                        && g.fields.get("via").map(String::as_str) == Some("list")),
                "clicking a row must log INFO tour-open{{tour=cache_tour, via=list}}: {:?}",
                &trace.groups()[click_mark..]
            );

            // Search is not logged; pressing Enter on a row also logs `tour-open{via=list}`.
            let search_mark = trace.groups().len();
            click(&app, &mut run, "tour-search");
            type_text(&mut app.visual(&run), "Accessibility preferences");
            app.draw(&mut run);
            assert!(
                !trace.groups()[search_mark..]
                    .iter()
                    .any(|g| g.name.contains("search")),
                "search must not log"
            );

            let enter_mark = trace.groups().len();
            let mut visual = app.visual(&run);
            press_key(&mut visual, "down");
            press_key(&mut visual, "enter");
            app.draw(&mut run);
            assert!(
                trace.groups()[enter_mark..]
                    .iter()
                    .any(|g| g.name == "tour-open"
                        && g.level == Level::INFO
                        && g.fields.get("tour").map(String::as_str) == Some("a11y_prefs_tour")
                        && g.fields.get("via").map(String::as_str) == Some("list")),
                "Enter on a row must log INFO tour-open{{tour=a11y_prefs_tour, via=list}}: {:?}",
                &trace.groups()[enter_mark..]
            );
        }

        // 2. With a page tour variable set: side bar starts closed so `tour-list-view` is deferred
        //    until the user opens the Tours view via its Activity Bar icon.
        {
            let _env = Environment::new(&[("A11Y_PREFS_TOUR", "on")]);
            let mut run = cx.new_app();
            let mark = trace.groups().len();
            let app = boot(&mut run);
            assert!(
                !trace.groups()[mark..]
                    .iter()
                    .any(|g| g.name == "tour-list-view"),
                "closed Tours side bar must not build its view at startup"
            );

            let open_mark = trace.groups().len();
            click(&app, &mut run, "yard-view-icon-tours");
            let groups = trace.groups();
            let created: Vec<_> = groups[open_mark..]
                .iter()
                .filter(|g| g.name == "tour-list-view")
                .collect();
            assert_eq!(
                created.len(),
                1,
                "opening the Tours view logs tour-list-view"
            );
            assert_eq!(created[0].level, Level::DEBUG);
            assert!(created[0].fields.is_empty());
        }

        // 3. With an own-window tour variable set: no Tours view is registered or built.
        {
            let _env = Environment::new(&[("LAYOUT_TOUR", "card")]);
            let mut run = cx.new_app();
            let mark = trace.groups().len();
            let _app = boot(&mut run);
            assert!(
                !trace.groups()[mark..]
                    .iter()
                    .any(|g| g.name == "tour-list-view"),
                "own-window tour must never build a Tours view"
            );
        }

        trace.assert_no_errors();
    });
}
