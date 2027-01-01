#[path = "../../yard_shell/tests/support/window_state_platform.rs"]
mod platform;
#[allow(dead_code)]
#[path = "support/window_sizes.rs"]
mod support;

use gpui::{AnyWindowHandle, App, WindowBounds, px, size};
use platform::{PlatformConfig, WindowEvent, run_with_window_platform};
use std::{cell::RefCell, rc::Rc};
use support::{Fixture, application, dimensions, rect};
use yard_app::{WindowDefaults, open_window};
use yard_shell::{
    DockTaskbarBackend, GlobalShortcutBackend, WindowOptions, set_dock_taskbar_backend,
    set_global_shortcuts_backend,
};
use yard_ui::{SpellcheckBackend, set_spellcheck_backend};

fn init_memory_backends(
    cx: &mut App,
    fixture: &Fixture,
    app: yard_app::Application,
) -> yard_shell::Extension {
    set_dock_taskbar_backend(cx, DockTaskbarBackend::memory());
    set_global_shortcuts_backend(cx, GlobalShortcutBackend::memory());
    set_spellcheck_backend(cx, SpellcheckBackend::memory());
    fixture.init(cx, app)
}

#[test]
fn new_window_from_maximized_active_window_inherits_maximized_and_restore_size() {
    let config = PlatformConfig {
        honor_maximized_on_open: true,
        ..PlatformConfig::default()
    };
    let observed: Rc<RefCell<Vec<Option<WindowBounds>>>> = Rc::default();
    let captured = observed.clone();
    run_with_window_platform(config, move |cx, control| {
        let fixture = Fixture::new();
        let app = application().window_defaults(WindowDefaults {
            initial_size: Some(dimensions(800., 600.)),
            min_size: Some(dimensions(640., 480.)),
        });
        let extension = init_memory_backends(cx, &fixture, app);
        let restored = rect(100., 120., 920., 680.);
        let first_task = open_window(cx, app, None, Some(WindowBounds::Maximized(restored)));
        cx.spawn(async move |cx| {
            let first: AnyWindowHandle = first_task.await;
            control.activate_window(first);
            assert!(control.is_maximized(first));

            // No explicit, saved, or per-window size: inherits Maximized with restored size.
            let second_task = cx.update(|cx| open_window(cx, app, None, None));
            let _second = second_task.await;

            // With an explicit per-window size: stays windowed even while active is maximized.
            let third_task = cx.update(|cx| {
                extension
                    .open_window(
                        cx,
                        WindowOptions {
                            initial_size: Some(size(px(640.), px(480.))),
                            min_size: None,
                            title: None,
                            always_on_top: None,
                        },
                    )
                    .unwrap()
            });
            let _third = third_task.await.unwrap();

            *captured.borrow_mut() = control
                .events()
                .into_iter()
                .filter_map(|event| match event {
                    WindowEvent::OpenWindow { window_bounds } => Some(Some(window_bounds)),
                    _ => None,
                })
                .collect();

            cx.update(|cx| {
                yard_shell::prepare_to_quit(cx, |cx| cx.quit());
            });
        })
        .detach();
    });

    let seen = observed.borrow();
    assert_eq!(seen.len(), 3, "{seen:?}");
    match seen[1] {
        Some(WindowBounds::Maximized(bounds)) => {
            assert_eq!(bounds.size, dimensions(920., 680.));
        }
        other => {
            panic!("expected second window to open maximized with restored size, got {other:?}")
        }
    }
    match seen[2] {
        Some(WindowBounds::Windowed(bounds)) => {
            assert_eq!(bounds.size, dimensions(640., 480.));
        }
        other => panic!("expected per-window sized window to stay windowed, got {other:?}"),
    }
}

#[test]
fn new_window_from_fullscreen_active_window_opens_windowed() {
    for app in [
        application().window_defaults(WindowDefaults {
            initial_size: Some(dimensions(800., 600.)),
            min_size: Some(dimensions(640., 480.)),
        }),
        application(),
    ] {
        let config = PlatformConfig {
            honor_maximized_on_open: true,
            ..PlatformConfig::default()
        };
        let observed: Rc<RefCell<Vec<Option<WindowBounds>>>> = Rc::default();
        let captured = observed.clone();
        run_with_window_platform(config, move |cx, control| {
            let fixture = Fixture::new();
            init_memory_backends(cx, &fixture, app);
            let restored = rect(100., 120., 920., 680.);
            let first_task = open_window(cx, app, None, Some(WindowBounds::Fullscreen(restored)));
            cx.spawn(async move |cx| {
                let first: AnyWindowHandle = first_task.await;
                control.activate_window(first);
                let second_task = cx.update(|cx| open_window(cx, app, None, None));
                let _second = second_task.await;
                *captured.borrow_mut() = control
                    .events()
                    .into_iter()
                    .filter_map(|event| match event {
                        WindowEvent::OpenWindow { window_bounds } => Some(Some(window_bounds)),
                        _ => None,
                    })
                    .collect();
                cx.update(|cx| {
                    yard_shell::prepare_to_quit(cx, |cx| cx.quit());
                });
            })
            .detach();
        });

        let seen = observed.borrow();
        assert_eq!(seen.len(), 2, "{seen:?}");
        match seen[1] {
            Some(WindowBounds::Windowed(bounds)) => {
                assert_eq!(bounds.size, dimensions(920., 680.));
            }
            other => panic!(
                "expected new window from fullscreen active window to open windowed, got {other:?}"
            ),
        }
    }
}
