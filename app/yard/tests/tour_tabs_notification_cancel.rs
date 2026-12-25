#![cfg(feature = "dev")]
mod tour_tabs_support;
mod window_bars_support;

use gpui::TestAppContext;
use std::time::Duration;
use tour_tabs_support::*;

yard_test::install_before_main!();

#[gpui::test]
fn inactive_window_notifications_post_unless_the_tab_or_case_stopped_them(cx: &mut TestAppContext) {
    yard_test::capture_trace(|_| {
        let _env = Environment::new(&[]);
        for _ in 0..20 {
            let mut isolated = cx.new_app();
            let cx = &mut isolated;
            let app = boot(cx);
            open(&app, cx, "notification_tour");
            for switch in [false, true] {
                activate_case(&app, cx, "away");
                click_named(&app, cx, "Post in five seconds");
                app.visual(cx).deactivate_window();
                if switch {
                    activate_case(&app, cx, "simple");
                } else {
                    close(&app, cx, "notification_tour");
                }
                app.visual(cx).deactivate_window();
                cx.executor().advance_clock(Duration::from_secs(6));
                cx.run_until_parked();
                assert!(cx.shown_system_notifications().is_empty());
                if !switch {
                    open(&app, cx, "notification_tour");
                }
            }
            // Without either stop operation the same timer must really post.
            activate_case(&app, cx, "away");
            click_named(&app, cx, "Post in five seconds");
            app.visual(cx).deactivate_window();
            cx.executor().advance_clock(Duration::from_secs(6));
            cx.run_until_parked();
            assert_eq!(cx.shown_system_notifications().len(), 1);
        }
    });
}
