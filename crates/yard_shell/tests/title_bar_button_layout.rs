#[path = "support/window_state_platform.rs"]
mod platform;

use gpui::{AnyWindowHandle, Bounds, WindowBounds, WindowDecorations, point, px, size};
use platform::{PlatformConfig, run_with_window_platform};
use yard_shell::new_shell;
use yard_ui::parse_button_layout;

#[test]
fn button_layout_change_refreshes_and_redraws_the_title_bar() {
    let initial = parse_button_layout(":minimize,maximize,close").expect("valid right layout");
    let updated = parse_button_layout("close,minimize,maximize:").expect("valid left layout");
    let mut config = PlatformConfig::x11_with_client_decorations();
    config.button_layout = Some(initial);

    run_with_window_platform(config, move |cx, control| {
        yard_ui::init(cx);
        let options = gpui::WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(40.), px(40.)),
                size(px(800.), px(600.)),
            ))),
            window_decorations: Some(WindowDecorations::Client),
            ..Default::default()
        };
        let pending = cx.open_window(options, new_shell);
        cx.spawn(async move |cx| {
            let handle: AnyWindowHandle = pending.await.expect("open shell window").into();
            control.activate_window(handle);
            control.request_frame(handle);
            let draws_before = control.draw_count(handle);
            let sprites_before = control.top_sprite_xs(handle);

            control.simulate_button_layout_changed(handle, Some(updated));
            let dirty = cx.update(|cx| cx.debug_state()["windows"][0]["frame"]["dirty"].as_bool());
            assert_eq!(
                dirty,
                Some(true),
                "button layout callback must mark the shell window dirty without manual refresh"
            );
            control.request_frame_if_dirty(handle);
            assert!(
                control.draw_count(handle) > draws_before,
                "button layout callback must trigger a redraw of the window"
            );

            if cfg!(any(target_os = "linux", target_os = "freebsd")) {
                let sprites_after = control.top_sprite_xs(handle);
                assert!(
                    sprites_before.iter().any(|&x| x > 600.),
                    "expected initial right-side caption button icons, got {sprites_before:?}"
                );
                assert!(
                    sprites_after.iter().any(|&x| x < 160.),
                    "expected updated left-side caption button icons, got {sprites_after:?}"
                );
            }

            cx.update(|cx| {
                yard_shell::prepare_to_quit(cx, |cx| cx.quit());
            });
        })
        .detach();
    });
}
