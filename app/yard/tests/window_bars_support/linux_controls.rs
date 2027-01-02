use super::{register, root};
use gpui::{
    App, Decorations, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    PlatformInput, Point, Window, WindowButton, point, px, size,
};
use std::{
    cell::Cell,
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    time::Duration,
};
use yard_app::{Bars, Meet, SideBar};
use yard_shell::{Extension, Shell, node_bounds, side_bar_state};

type WindowCheck = fn(&mut Window, &mut App);

thread_local! {
    static RESULT: Cell<Option<std::thread::Result<()>>> = const { Cell::new(None) };
    static CHECK: Cell<Option<WindowCheck>> = const { Cell::new(None) };
    static NARROW: Cell<bool> = const { Cell::new(false) };
}

fn native_probe(cx: &mut App, ext: &Extension) {
    root(cx, ext);
    register(cx, ext, "explorer", SideBar::Left, "Explorer", 0);
    register(cx, ext, "outline", SideBar::Right, "Outline", 0);
    cx.observe_new::<Shell>(|_, _, cx| {
        cx.defer(|cx| {
            cx.windows()[0]
                .update(cx, |_, window, _| {
                    if NARROW.get() {
                        window.resize(size(px(500.), px(900.)));
                    }
                    window.on_next_frame(|window, cx| on_probe_frame(window, cx, 120));
                })
                .expect("native shell window");
        });
    })
    .detach();
}

fn on_probe_frame(window: &mut Window, cx: &mut App, retries: usize) {
    if NARROW.get() && window.viewport_size().width != px(500.) && retries > 0 {
        window.on_next_frame(move |window, cx| on_probe_frame(window, cx, retries - 1));
        return;
    }
    let Some(check) = CHECK.get() else {
        check_blank_maximize_restore(window, cx);
        return;
    };
    RESULT.set(Some(catch_unwind(AssertUnwindSafe(|| {
        assert!(matches!(
            window.window_decorations(),
            Decorations::Client { .. }
        ));
        check(window, cx);
    }))));
    cx.quit();
}

fn toggle(name: &str, window: &mut Window, cx: &mut App) {
    let action = cx.build_action(name, None).unwrap();
    window.dispatch_action(action, cx);
}

fn press(window: &mut Window, cx: &mut App, position: Point<Pixels>) -> bool {
    window
        .dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position,
                modifiers: Default::default(),
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        )
        .propagate
}

fn check_controls(window: &mut Window, cx: &mut App) {
    // Window controls: drawn buttons sit at the desktop's side of the title bar.
    assert!(matches!(
        window.window_decorations(),
        Decorations::Client { .. }
    ));
    let layout = cx.button_layout().expect("native caption button layout");
    let sides = [
        (SideBar::Left, layout.left, "yard::ToggleLeftSideBar"),
        (SideBar::Right, layout.right, "yard::ToggleRightSideBar"),
    ];
    let supported = window.window_controls();
    let button_count = |buttons: yard_ui::ButtonSide| {
        buttons
            .into_iter()
            .flatten()
            .filter(|button| match button {
                WindowButton::Minimize => supported.minimize,
                WindowButton::Maximize => supported.maximize,
                WindowButton::Close => true,
            })
            .count()
    };
    assert!(button_count(layout.left) + button_count(layout.right) > 0);

    for shown in [true, false] {
        window.refresh();
        window.draw(cx).clear(cx);
        let title = node_bounds(window, cx, "title_bar").expect("title bar");
        for (side, buttons, _) in sides {
            let count = button_count(buttons);
            assert_eq!(side_bar_state(window, cx, side).unwrap().open, shown);
            for index in 0..count {
                let offset: Pixels = window.rem_size() * (1.375 + 2. * index as f32);
                let x = if side == SideBar::Left {
                    title.left() + offset
                } else {
                    title.right() - offset
                };
                let cursor = point(x, title.center().y);
                assert!(title.contains(&cursor));
                // The Linux controls consume their left press. Sending just the
                // press checks hit testing without asking the compositor to act.
                assert!(
                    !press(window, cx, cursor),
                    "caption button at {cursor:?} for {side:?}, shown: {shown}"
                );
            }
        }
        if shown {
            for (_, _, action) in sides {
                toggle(action, window, cx);
            }
        }
    }
}

fn check_narrow_controls(window: &mut Window, cx: &mut App) {
    // Narrow fallback: the native controls stay reachable in the full title.
    window.refresh();
    window.draw(cx).clear(cx);
    assert_eq!(window.viewport_size().width, px(500.));
    let rem = yard_ui::ui_font_size(cx);
    assert_eq!(rem, px(60.));
    let supported = window.window_controls();
    assert!(supported.minimize && supported.maximize);
    let layout = cx.button_layout().expect("native button layout");
    assert_eq!(
        Some(layout),
        yard_ui::parse_button_layout(":minimize,maximize,close")
    );
    let title = node_bounds(window, cx, "title_bar").expect("title bar");
    assert!(side_bar_state(window, cx, SideBar::Left).unwrap().open);
    assert!(!side_bar_state(window, cx, SideBar::Right).unwrap().open);
    let client_inset = window.client_inset().unwrap();
    assert!(title.left() <= client_inset + px(1.));
    assert!(title.right() >= px(500.) - client_inset - px(1.));
    // Sample one pixel inside the four corners of each 1.25-rem caption control.
    for index in 0..3 {
        let center_x = title.right() - px(1.) - rem * (1.375 + 2. * index as f32);
        let half_hit_size = rem * 0.625 - px(1.);
        for (dx, dy) in [(-1., -1.), (-1., 1.), (1., -1.), (1., 1.)] {
            let cursor = point(
                center_x + half_hit_size * dx,
                title.center().y + half_hit_size * dy,
            );
            assert!(title.contains(&cursor));
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: cursor,
                    pressed_button: None,
                    modifiers: Default::default(),
                }),
                cx,
            );
            window.refresh();
            window.draw(cx).clear(cx);
            let scale = window.scale_factor();
            let button_size = (rem * 1.25).scale(scale);
            let hovered = window.painted_quads().into_iter().any(|quad| {
                quad.bounds.size == size(button_size, button_size)
                    && quad.bounds.contains(&cursor.scale(scale))
                    && quad.bounds.intersect(&quad.content_mask.bounds) == quad.bounds
            });
            assert!(hovered, "unclipped caption button hover at {cursor:?}");
            assert!(
                !press(window, cx, cursor),
                "drawn controls must receive a press at {cursor:?}"
            );
        }
    }
}

#[derive(Clone, Default)]
struct WindowControlTrace(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl tracing::Subscriber for WindowControlTrace {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        metadata.is_span() && metadata.name() == "window-control"
    }

    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, _: &tracing::Event<'_>) {}
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

fn check_caption_clearance_drag(window: &mut Window, cx: &mut App) {
    window.refresh();
    window.draw(cx).clear(cx);
    let title = node_bounds(window, cx, "title_bar").expect("title");
    let [left, right] = yard_ui::caption_footprint(window, cx);
    assert!(
        left > Pixels::ZERO || right > Pixels::ZERO,
        "the probe needs drawn controls"
    );
    for (side, reserve) in [(SideBar::Left, left), (SideBar::Right, right)] {
        if reserve == Pixels::ZERO {
            continue;
        }
        // The control cluster has 0.75 rem of padding after the last button.
        let gap_midpoint = reserve - window.rem_size() * 0.375;
        let x = if side == SideBar::Left {
            title.left() + gap_midpoint
        } else {
            title.right() - gap_midpoint
        };
        let from = point(x, title.center().y);
        let to = point(x, from.y + px(3.));
        assert!(title.contains(&from));
        press(window, cx, from);
        window.refresh();
        window.draw(cx).clear(cx);
        // Scope the trace to the held move, where the sole window control
        // action is Move. A synthetic press supplies no compositor serial.
        let trace = WindowControlTrace::default();
        tracing::subscriber::with_default(trace.clone(), || {
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: to,
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Default::default(),
                }),
                cx,
            );
        });
        assert!(
            trace.0.load(std::sync::atomic::Ordering::Relaxed),
            "blank clearance on {side:?} starts a window move"
        );
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                position: to,
                button: MouseButton::Left,
                click_count: 1,
                modifiers: Default::default(),
            }),
            cx,
        );
    }
}

#[test]
#[ignore = "requires a Linux desktop with drawn controls and a fresh test product home"]
fn linux_drag_from_blank_caption_clearance_starts_window_move() {
    run_native(false, check_caption_clearance_drag);
}

fn check_caption_button_window_menu(window: &mut Window, cx: &mut App) {
    assert!(
        window.window_controls().window_menu,
        "the probe needs window-menu support"
    );
    let [left, right] = yard_ui::caption_footprint(window, cx);
    assert!(
        left > Pixels::ZERO || right > Pixels::ZERO,
        "the probe needs drawn controls"
    );
    for joined_segment in [true, false] {
        window.refresh();
        window.draw(cx).clear(cx);
        let title = node_bounds(window, cx, "title_bar").expect("title");
        for (side, reserve) in [(SideBar::Left, left), (SideBar::Right, right)] {
            if reserve == Pixels::ZERO {
                continue;
            }
            // The first button follows 0.75 rem of padding and is 1.25 rem wide.
            let offset = window.rem_size() * 1.375 + px(1.);
            let x = if side == SideBar::Left {
                title.left() + offset
            } else {
                title.right() - offset
            };
            let cursor = point(x, title.center().y);
            assert!(title.contains(&cursor));

            let trace = WindowControlTrace::default();
            tracing::subscriber::with_default(trace.clone(), || {
                window.dispatch_event(
                    PlatformInput::MouseDown(MouseDownEvent {
                        position: cursor,
                        button: MouseButton::Right,
                        modifiers: Default::default(),
                        click_count: 1,
                        first_mouse: false,
                    }),
                    cx,
                );
            });
            assert!(
                trace.0.load(std::sync::atomic::Ordering::Relaxed),
                "right press on the {side:?} caption button reaches the window menu (joined segment={joined_segment})"
            );
        }
        if joined_segment {
            toggle("yard::ToggleLeftSideBar", window, cx);
            toggle("yard::ToggleRightSideBar", window, cx);
        }
    }
}

#[test]
#[ignore = "requires Linux client decorations, drawn controls, window-menu support, and a fresh product home"]
fn linux_right_press_on_a_caption_button_opens_the_window_menu() {
    run_native(false, check_caption_button_window_menu);
}

#[test]
#[ignore = "requires a Linux desktop with client decorations and a fresh test product home"]
fn linux_drawn_controls_take_presses_with_open_and_closed_side_bars() {
    run_native(false, check_controls);
}

#[test]
#[ignore = "requires client-decorated Linux, right-side caption buttons, and a fresh test product home"]
fn linux_narrow_windows_keep_the_right_caption_controls_clickable() {
    run_native(true, check_narrow_controls);
}

#[test]
#[ignore = "requires a client-decorated Linux window and a fresh test product home"]
fn linux_double_clicking_blank_joined_title_space_maximizes_then_restores() {
    run_native_probe(false, None);
}

fn check_blank_maximize_restore(window: &mut Window, cx: &mut App) {
    // Blank space is title area: the desktop processes both zoom transitions.
    window
        .spawn(cx, async move |cx| {
            let result: gpui::Result<std::thread::Result<()>> = async {
                for expected in [true, false] {
                    let input = cx.update(|window, cx| {
                        catch_unwind(AssertUnwindSafe(|| {
                            assert_eq!(window.is_maximized(), !expected);
                            double_click_blank(window, cx);
                        }))
                    })?;
                    if input.is_err() {
                        return Ok(input);
                    }
                    let mut maximized = !expected;
                    for _ in 0..100 {
                        cx.background_executor()
                            .timer(Duration::from_millis(20))
                            .await;
                        maximized = cx.update(|window, _| window.is_maximized())?;
                        if maximized == expected {
                            break;
                        }
                    }
                    if maximized != expected {
                        return gpui::Result::Ok(catch_unwind(|| {
                            assert_eq!(
                                maximized, expected,
                                "double-click should change maximized state"
                            );
                        }));
                    }
                }
                Ok(Ok(()))
            }
            .await;
            RESULT.set(Some(result.unwrap_or_else(|error| {
                catch_unwind(AssertUnwindSafe(|| panic!("native shell window: {error}")))
            })));
            cx.update(|_, cx| cx.quit()).expect("native shell window");
        })
        .detach();
}

fn double_click_blank(window: &mut Window, cx: &mut App) {
    window.refresh();
    window.draw(cx).clear(cx);
    let title = node_bounds(window, cx, "title_bar").expect("title bar");
    let left = side_bar_state(window, cx, SideBar::Left).expect("left side bar");
    assert!(left.open);
    let cursor = point(
        title.left() + window.rem_size() * (3. + left.width_rems) - px(20.),
        title.center().y,
    );
    assert!(title.contains(&cursor));
    window.dispatch_event(
        PlatformInput::MouseMove(MouseMoveEvent {
            position: cursor,
            pressed_button: None,
            modifiers: Default::default(),
        }),
        cx,
    );
    for count in [1, 2] {
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                position: cursor,
                button: MouseButton::Left,
                click_count: count,
                modifiers: Default::default(),
                first_mouse: false,
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                position: cursor,
                button: MouseButton::Left,
                click_count: count,
                modifiers: Default::default(),
            }),
            cx,
        );
    }
}

fn run_native(narrow: bool, check: WindowCheck) {
    run_native_probe(narrow, Some(check));
}

fn run_native_probe(narrow: bool, check: Option<WindowCheck>) {
    CHECK.set(check);
    NARROW.set(narrow);
    let mut bars = Bars::default()
        .title_bar(Meet::Joined)
        .open_at_first(SideBar::Left);
    if !narrow {
        bars = bars.open_at_first(SideBar::Right);
    }
    let mut app = yard::startup::application().bars(bars);
    app.product.name = "Yard Chrome Test";
    app.product.identifier = "test.yard.chrome";
    app.url_scheme = "yard-chrome-test";
    let variable = app.product.home_variable();
    let home = PathBuf::from(
        std::env::var_os(&variable)
            .unwrap_or_else(|| panic!("set {variable} to a new empty directory")),
    );
    assert!(
        std::fs::read_dir(&home).unwrap().next().is_none(),
        "{variable} must be empty"
    );
    if narrow {
        let config = home.join("config");
        std::fs::create_dir(&config).unwrap();
        std::fs::write(
            config.join("settings.json"),
            r#"{"theme":{"ui_font_size":60}}"#,
        )
        .unwrap();
    }

    // The shared fixture and InnerSurface register under probe.*.
    // GPUI's Linux quit stops the event loop and returns to libtest.
    yard_app::run(app, &[("probe", native_probe)], |_, _| Vec::new());
    if let Err(error) = RESULT.take().expect("ran the native window probe") {
        std::panic::resume_unwind(error);
    }
    if narrow && let Ok(bytes) = std::fs::read(home.join("data/layout.json")) {
        let layout: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(layout["operations"].as_array().unwrap().is_empty());
    }
}
