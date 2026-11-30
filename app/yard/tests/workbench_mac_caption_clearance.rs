#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
mod workbench_support;

#[cfg(target_os = "macos")]
fn main() {
    probe::run();
}

#[cfg(target_os = "macos")]
mod probe {
    use super::workbench_support::*;
    use gpui::{
        App, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, Window, px,
        size,
    };
    use std::{
        panic::{AssertUnwindSafe, catch_unwind},
        path::PathBuf,
        time::{Duration, Instant},
    };
    use yard_app::{Arrangement, BarSpan, Span};
    use yard_shell::{Extension, Shell, node_bounds};

    fn fail(message: &str) -> ! {
        eprintln!("macOS caption probe failed: {message}");
        // AppKit's normal quit terminates the process with status zero.
        std::process::exit(1);
    }

    fn probe(cx: &mut App, ext: &Extension) {
        with_bars(cx, ext);
        cx.observe_new::<Shell>(|_, _, cx| {
            cx.defer(|cx| {
                let Some(window) = cx.windows().first().copied() else {
                    fail("no native shell window");
                };
                let setup = catch_unwind(AssertUnwindSafe(|| {
                    window
                        .update(cx, |_, window, _| {
                            // Fit the sidebar at a 28 px UI font and leave height for zoom.
                            window.resize(size(px(1200.), px(650.)));
                            let deadline = Instant::now() + Duration::from_secs(3);
                            window.on_next_frame(move |window, cx| check(window, cx, deadline));
                        })
                        .expect("native shell window");
                }));
                if setup.is_err() {
                    fail("could not set up the native shell window");
                }
            });
        })
        .detach();
    }

    fn check(window: &mut Window, cx: &mut App, deadline: Instant) {
        let result = catch_unwind(AssertUnwindSafe(|| {
            window.refresh();
            window.draw(cx).clear(cx);
            let title = node_bounds(cx, TITLE);
            let flank = node_bounds(cx, PRIMARY);
            let files = node_bounds(cx, "files");
            let inset = title.zip(flank).filter(|(title, flank)| {
                files.is_some() && flank.left() < title.left() && flank.top() < title.bottom()
            });
            let Some((title, flank)) = inset else {
                if Instant::now() >= deadline {
                    fail(&format!(
                        "timed out waiting for a populated inset primary flank (title={title:?}, primary={flank:?}, files={files:?})"
                    ));
                }
                return None;
            };
            assert!(!window.is_maximized());
            let before = window.viewport_size();
            let [reserve, _] = yard_ui::caption_footprint(window, cx);
            let cursor = mac_caption_clearance_cursor(title, flank, reserve);
            assert!(reserve > px(8.) && flank.contains(&cursor) && !title.contains(&cursor));
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: cursor,
                    pressed_button: None,
                    modifiers: Default::default(),
                }),
                cx,
            );
            for click_count in [1, 2] {
                window.dispatch_event(
                    PlatformInput::MouseDown(MouseDownEvent {
                        position: cursor,
                        button: MouseButton::Left,
                        modifiers: Default::default(),
                        click_count,
                        first_mouse: false,
                    }),
                    cx,
                );
                window.dispatch_event(
                    PlatformInput::MouseUp(MouseUpEvent {
                        position: cursor,
                        button: MouseButton::Left,
                        modifiers: Default::default(),
                        click_count,
                    }),
                    cx,
                );
            }
            Some(before)
        }));
        let before = match result {
            Ok(Some(before)) => before,
            Ok(None) => {
                window.on_next_frame(move |window, cx| check(window, cx, deadline));
                return;
            }
            Err(_) => fail("could not dispatch the double-click"),
        };
        window
            .spawn(cx, async move |cx| {
                for _ in 0..100 {
                    cx.background_executor()
                        .timer(Duration::from_millis(20))
                        .await;
                    let Ok(zoomed) = cx.update(|window, _| {
                        let after = window.viewport_size();
                        after.width > before.width || after.height > before.height
                    }) else {
                        fail("native shell window closed before zoom was observed");
                    };
                    if zoomed {
                        std::process::exit(0);
                    }
                }
                fail("double-clicking blank traffic-light clearance did not zoom the window");
            })
            .detach();
    }

    pub(super) fn run() {
        // On a macOS desktop configured to Zoom on title double-click, run from the workspace root:
        // YARD_MAC_CAPTION_TEST_HOME="$(mktemp -d)" cargo test -p yard --test workbench_mac_caption_clearance
        // Without this opt-in, ordinary workspace tests skip the native probe.
        let mut app = yard::startup::application()
            .workbench_with(Arrangement::default().title_bar(BarSpan::both(Span::Inset)));
        app.product.name = "Yard Mac Caption Test";
        app.product.identifier = "test.yard.mac-caption";
        app.url_scheme = "yard-mac-caption-test";
        let variable = app.product.home_variable();
        let Some(home) = std::env::var_os(&variable).map(PathBuf::from) else {
            return;
        };

        // The fake platform has no titlebar_double_click, and AppKit needs the main thread.
        let setting = std::process::Command::new("defaults")
            .args(["read", "-g", "AppleActionOnDoubleClick"])
            .output()
            .expect("read macOS title-bar double-click preference");
        assert!(
            !setting.status.success()
                || String::from_utf8_lossy(&setting.stdout).trim() == "Maximize",
            "macOS must be configured to Zoom on title-bar double-click"
        );
        assert!(std::fs::read_dir(&home).unwrap().next().is_none());
        std::fs::create_dir(home.join("config")).unwrap();
        std::fs::write(
            home.join("config/settings.json"),
            r#"{"theme":{"ui_font_size":28}}"#,
        )
        .unwrap();

        // The shared fixture registers components and layouts under probe.*.
        yard_app::run(app, &[("probe", probe)], |_, _| Vec::new());
        fail("the application returned before the probe completed");
    }
}
