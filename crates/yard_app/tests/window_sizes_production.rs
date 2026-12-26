#[allow(dead_code)]
#[path = "support/window_sizes.rs"]
mod support;

use futures::FutureExt as _;
use gpui::{Bounds, TestAppContext, WindowBounds, point, px};
use support::{application, dimensions};
use yard_app::{WindowDefaults, WindowOpenError, try_open_window};

#[gpui::test]
fn fallible_application_open_refuses_invalid_explicit_and_configured_sizes(
    cx: &mut TestAppContext,
) {
    let app = application();
    for bad in [0., -1., f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for size in [dimensions(bad, 500.), dimensions(500., bad)] {
            let explicit = WindowBounds::Windowed(Bounds::new(point(px(10.), px(20.)), size));
            let pending = cx.update(|cx| try_open_window(cx, app, None, Some(explicit)));
            cx.run_until_parked();
            assert!(matches!(
                pending.now_or_never().expect("window open completed"),
                Err(WindowOpenError::InvalidSize { .. })
            ));
            for (initial_size, min_size) in [(Some(size), None), (None, Some(size))] {
                let app = app.window_defaults(WindowDefaults {
                    initial_size,
                    min_size,
                });
                let pending = cx.update(|cx| try_open_window(cx, app, None, None));
                cx.run_until_parked();
                assert!(matches!(
                    pending.now_or_never().expect("window open completed"),
                    Err(WindowOpenError::InvalidSize { .. })
                ));
            }
        }
    }
    assert!(cx.windows().is_empty());
}
