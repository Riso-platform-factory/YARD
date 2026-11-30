use super::*;
use gpui::{
    App, AppContext, Decorations, Global, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, PlatformInput, Point, Render, Styled, Window, WindowButton, canvas, size,
};
use std::{
    cell::Cell,
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    time::Duration,
};
use yard_shell::{Extension, Shell, node_bounds};

thread_local! {
    static RESULT: Cell<Option<std::thread::Result<()>>> = const { Cell::new(None) };
    static CHECK: Cell<Option<fn(&mut Window, &mut App)>> = const { Cell::new(None) };
    static NARROW: Cell<bool> = const { Cell::new(false) };
    static INSET: Cell<bool> = const { Cell::new(false) };
}

#[derive(Default)]
struct InnerPresses(Cell<usize>);
impl Global for InnerPresses {}

struct InnerSurface;
impl Render for InnerSurface {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        canvas(
            |_, _, _| {},
            |_, (), window, _| {
                window.on_mouse_event(|_: &MouseDownEvent, phase, _, cx| {
                    if phase.bubble() {
                        let count = &cx.global::<InnerPresses>().0;
                        count.set(count.get() + 1);
                    }
                });
            },
        )
        .w(px(20.))
        .h(px(20.))
    }
}

fn native_probe(cx: &mut App, ext: &Extension) {
    if INSET.get() {
        with_bars(cx, ext);
    } else {
        root(cx, ext);
    }
    cx.set_global(InnerPresses::default());
    ext.register(cx, "probe.inner-surface", &[], |_, _, _, cx| {
        cx.new(|_| InnerSurface).into()
    });
    ext.place(cx, "inner-surface", "probe.inner-surface", TITLE, "center");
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
    // Window controls: drawn buttons sit at the desktop's side of the inset tab bar.
    assert!(matches!(
        window.window_decorations(),
        Decorations::Client { .. }
    ));
    let layout = cx.button_layout().expect("native caption button layout");
    let sides = [
        (PRIMARY, "files", layout.left, "yard::TogglePrimarySideBar"),
        (
            SECONDARY,
            "outline",
            layout.right,
            "yard::ToggleSecondarySideBar",
        ),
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

    toggle("yard::ToggleSecondarySideBar", window, cx);
    for shown in [true, false] {
        window.refresh();
        window.draw(cx).clear(cx);
        let title = node_bounds(cx, TITLE).expect("title bar");
        for (part, content, buttons, _) in sides {
            let count = button_count(buttons);
            if count == 0 {
                continue;
            }
            let flank = node_bounds(cx, part);
            let bar = if shown {
                let flank = flank.expect("shown flank");
                let content = node_bounds(cx, content).expect("shown tab content");
                assert!((content.top() - title.bottom()).abs() <= px(0.5));
                frame_rect(flank.left(), flank.top(), flank.right(), content.top())
            } else {
                title
            };
            for index in 0..count {
                let offset: Pixels = window.rem_size() * (1.375 + 2. * index as f32);
                let x = if part == PRIMARY {
                    bar.left() + offset
                } else {
                    bar.right() - offset
                };
                let cursor = point(x, title.center().y);
                assert!(bar.contains(&cursor));
                assert_eq!(title.contains(&cursor), !shown);
                // The Linux controls consume their left press. Sending just the
                // press checks hit testing without asking the compositor to act.
                assert!(
                    !press(window, cx, cursor),
                    "caption button at {cursor:?} for {part}, shown: {shown}"
                );
            }
        }
        if shown {
            for (_, _, _, action) in sides {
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
    let title = node_bounds(cx, TITLE).expect("title bar");
    let flank = node_bounds(cx, PRIMARY).expect("primary flank");
    assert_eq!(
        title.left(),
        flank.left(),
        "fallback title reaches the left edge"
    );
    assert_eq!(
        flank.top(),
        title.bottom(),
        "the flank stops at the full title"
    );
    assert!(node_bounds(cx, SECONDARY).is_none());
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

fn check_resize_routing(window: &mut Window, cx: &mut App, inset: bool) {
    window.refresh();
    window.draw(cx).clear(cx);
    let title = node_bounds(cx, TITLE).expect("title bar");
    let shadow = window.client_inset().expect("CSD shadow");
    assert_eq!(shadow, px(10.));
    let inner_corner = point(shadow + px(2.), shadow + px(2.));
    let outer_edge = point(shadow / 2., window.viewport_size().height / 2.);
    let inner_regular = point(title.center().x - px(100.), title.center().y);
    for (cursor, reaches_inner) in [
        (inner_regular, true),
        (inner_corner, !inset),
        (outer_edge, !inset),
    ] {
        let before = cx.global::<InnerPresses>().0.get();
        assert_eq!(
            press(window, cx, cursor),
            reaches_inner,
            "press at {cursor:?}, inset title: {inset}"
        );
        assert_eq!(
            cx.global::<InnerPresses>().0.get() > before,
            reaches_inner,
            "inner bubble at {cursor:?}, inset title: {inset}"
        );
    }
}

fn check_inset_resize(window: &mut Window, cx: &mut App) {
    check_resize_routing(window, cx, true);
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
    toggle("yard::ToggleSecondarySideBar", window, cx);
    window.refresh();
    window.draw(cx).clear(cx);
    let title = node_bounds(cx, TITLE).expect("title");
    let [left, right] = yard_ui::caption_footprint(window, cx);
    assert!(
        left > Pixels::ZERO || right > Pixels::ZERO,
        "the probe needs drawn controls"
    );
    for (part, reserve) in [(PRIMARY, left), (SECONDARY, right)] {
        if reserve == Pixels::ZERO {
            continue;
        }
        let flank = node_bounds(cx, part).expect("caption flank");
        // The control cluster has 0.75 rem of padding after the last button.
        let gap_midpoint = reserve - window.rem_size() * 0.375;
        let x = if part == PRIMARY {
            flank.left() + gap_midpoint
        } else {
            flank.right() - gap_midpoint
        };
        let from = point(x, title.center().y);
        let to = point(x, from.y + px(3.));
        assert!(flank.contains(&from) && !title.contains(&from));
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
            "blank clearance on {part} starts a window move"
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
    run_native(Some(inset_title()), false, check_caption_clearance_drag);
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
    // The right flank starts hidden. Hide the left flank too for the full-width baseline.
    toggle("yard::TogglePrimarySideBar", window, cx);
    for inset in [false, true] {
        if inset {
            toggle("yard::TogglePrimarySideBar", window, cx);
            toggle("yard::ToggleSecondarySideBar", window, cx);
        }
        window.refresh();
        window.draw(cx).clear(cx);
        let title = node_bounds(cx, TITLE).expect("title");
        for (part, reserve) in [(PRIMARY, left), (SECONDARY, right)] {
            if reserve == Pixels::ZERO {
                continue;
            }
            let bar = if inset {
                node_bounds(cx, part).expect("caption flank")
            } else {
                title
            };
            // The first button follows 0.75 rem of padding and is 1.25 rem wide.
            let offset = window.rem_size() * 1.375 + px(1.);
            let x = if part == PRIMARY {
                bar.left() + offset
            } else {
                bar.right() - offset
            };
            let cursor = point(x, title.center().y);
            assert!(bar.contains(&cursor));
            assert_eq!(title.contains(&cursor), !inset);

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
                "right press on the {part} caption button reaches the window menu (inset={inset})"
            );
        }
    }
}

#[test]
#[ignore = "requires Linux client decorations, drawn controls, window-menu support, and a fresh product home"]
fn linux_right_press_on_an_inset_caption_button_opens_the_window_menu() {
    run_native(Some(inset_title()), false, check_caption_button_window_menu);
}

fn check_rounded_flank_corner(window: &mut Window, cx: &mut App) {
    let Decorations::Client { tiling } = window.window_decorations() else {
        panic!("the probe requires client decorations");
    };
    assert_eq!(
        tiling,
        gpui::Tiling::default(),
        "the probe requires an untiled window"
    );
    window.refresh();
    window.draw(cx).clear(cx);
    let flank = node_bounds(cx, PRIMARY).expect("primary flank");
    assert!(flank.top() < node_bounds(cx, TITLE).unwrap().bottom());
    let scale = window.scale_factor();
    let quads = window.painted_quads();
    let opaque_at = |sample: Point<Pixels>| {
        let sample = sample.scale(scale);
        quads.iter().any(|quad| {
            if !quad.bounds.contains(&sample) || !quad.content_mask.bounds.contains(&sample) {
                return false;
            }
            let radius = quad.corner_radii.top_left.0;
            let x = (sample.x - quad.bounds.left()).0;
            let y = (sample.y - quad.bounds.top()).0;
            if x < radius && y < radius && (radius - x).hypot(radius - y) > radius {
                return false;
            }
            let border = quad.border_widths;
            let on_border = x < border.left.0 || y < border.top.0;
            (on_border && quad.border_color.a == 1.)
                || quad
                    .background
                    .as_solid()
                    .is_some_and(|color| color.a == 1.)
        })
    };
    let origin = flank.origin;
    assert!(
        opaque_at(origin + point(px(1.), px(14.))),
        "the flank paints inside the radius"
    );
    assert!(
        !opaque_at(origin + point(px(0.5), px(0.5))),
        "the flank tab row and surface must leave the outer corner transparent"
    );
}

#[test]
#[ignore = "requires an untiled Linux client-decorated window and a fresh test product home"]
fn linux_inset_flank_does_not_paint_outside_the_rounded_window_corner() {
    run_native(Some(inset_title()), false, check_rounded_flank_corner);
}

fn check_tab_bar_cut(window: &mut Window, cx: &mut App) {
    window.refresh();
    window.draw(cx).clear(cx);
    // Tabs still receive input beside the title, and the sash works below it.
    let title = node_bounds(cx, TITLE).unwrap();
    let cut = title.bottom();
    let flank = node_bounds(cx, PRIMARY).unwrap();
    assert!(flank.top() < cut);
    toggle("yard::FocusEditorArea", window, cx);
    let focused = |part, window: &Window, cx: &App| {
        yard_shell::node_focus_handle(cx, part)
            .unwrap()
            .is_focused(window)
    };
    assert!(focused(EDITOR, window, cx));
    let [left_controls, _] = yard_ui::caption_footprint(window, cx);
    let tab = point(flank.left() + left_controls + px(20.), title.center().y);
    let release = |position, window: &mut Window, cx: &mut App| {
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                position,
                button: MouseButton::Left,
                click_count: 1,
                modifiers: Default::default(),
            }),
            cx,
        );
    };
    press(window, cx, tab);
    assert!(
        focused(PRIMARY, window, cx),
        "the tab beside the title receives mouse down"
    );
    release(tab, window, cx);

    let from = point(flank.right(), cut + px(1.));
    let to = point(from.x + px(40.), from.y);
    press(window, cx, from);
    window.dispatch_event(
        PlatformInput::MouseMove(MouseMoveEvent {
            position: to,
            pressed_button: Some(MouseButton::Left),
            modifiers: Default::default(),
        }),
        cx,
    );
    release(to, window, cx);
    window.refresh();
    window.draw(cx).clear(cx);
    assert_eq!(node_bounds(cx, PRIMARY).unwrap().right(), to.x);
}

#[test]
#[ignore = "requires a Linux desktop with client decorations and a fresh test product home"]
fn linux_drawn_controls_take_presses_in_the_tab_bar_and_return_to_the_title() {
    run_native(Some(inset_title()), false, check_controls);
}

#[test]
#[ignore = "requires client-decorated Linux, right-side caption buttons, and a fresh test product home"]
fn linux_narrow_fallback_keeps_the_right_caption_controls_clickable() {
    run_native(Some(inset_title()), true, check_narrow_controls);
}

#[test]
#[ignore = "requires an untiled client-decorated Linux window and a fresh test product home"]
fn linux_resize_routing_without_workbench_matches_part_a() {
    run_native(None, false, |window, cx| {
        check_resize_routing(window, cx, false)
    });
}

#[test]
#[ignore = "requires an untiled client-decorated Linux window and a fresh test product home"]
fn linux_resize_routing_with_full_title_matches_part_a() {
    run_native(Some(Arrangement::default()), false, |window, cx| {
        check_resize_routing(window, cx, false)
    });
}

#[test]
#[ignore = "requires an untiled client-decorated Linux window and a fresh test product home"]
fn linux_resize_capture_applies_with_an_inset_title() {
    run_native(Some(inset_title()), false, check_inset_resize);
}

#[test]
#[ignore = "requires an untiled client-decorated Linux window and a fresh test product home"]
fn linux_client_decorations_route_the_inset_tab_row_and_sash_below_it() {
    run_native(Some(inset_title()), false, check_tab_bar_cut);
}

#[test]
#[ignore = "requires client-decorated Linux and a fresh test product home"]
fn linux_double_clicking_blank_tab_bar_space_maximizes_then_restores() {
    run_native_probe(Some(inset_title()), false, None);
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
    let title = node_bounds(cx, TITLE).expect("title bar");
    let flank = node_bounds(cx, PRIMARY).expect("primary flank");
    let content = node_bounds(cx, "files").expect("selected tab content");
    assert!((content.top() - title.bottom()).abs() <= px(0.5));
    let cursor = point(flank.right() - px(20.), title.center().y);
    assert!(flank.contains(&cursor) && !title.contains(&cursor));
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

fn run_native(workbench: Option<Arrangement>, narrow: bool, check: fn(&mut Window, &mut App)) {
    run_native_probe(workbench, narrow, Some(check));
}

fn run_native_probe(
    workbench: Option<Arrangement>,
    narrow: bool,
    check: Option<fn(&mut Window, &mut App)>,
) {
    CHECK.set(check);
    NARROW.set(narrow);
    INSET.set(workbench == Some(inset_title()));
    let mut app = yard_app::Application {
        workbench,
        ..yard::startup::application()
    };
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
