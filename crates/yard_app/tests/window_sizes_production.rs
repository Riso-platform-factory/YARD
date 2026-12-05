#[allow(dead_code)]
#[path = "support/window_sizes.rs"]
mod support;

use gpui::{Bounds, TestAppContext, WindowBounds, point, px};
use support::{application, dimensions};
use yard_app::{WindowDefaults, WindowOpenError, try_open_window};

#[gpui::test]
fn fallible_application_open_refuses_invalid_explicit_and_configured_sizes(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        let app = application();
        for bad in [0., -1., f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            for size in [dimensions(bad, 500.), dimensions(500., bad)] {
                let explicit = WindowBounds::Windowed(Bounds::new(point(px(10.), px(20.)), size));
                assert!(matches!(
                    try_open_window(cx, app, None, Some(explicit)),
                    Err(WindowOpenError::InvalidSize { .. })
                ));
                for (initial_size, min_size) in [(Some(size), None), (None, Some(size))] {
                    let app = app.window_defaults(WindowDefaults {
                        initial_size,
                        min_size,
                    });
                    assert!(matches!(
                        try_open_window(cx, app, None, None),
                        Err(WindowOpenError::InvalidSize { .. })
                    ));
                }
            }
        }
    });
    assert!(cx.windows().is_empty());
}
