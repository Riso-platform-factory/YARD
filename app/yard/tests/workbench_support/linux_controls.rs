use super::*;
use gpui::{
    App, AppContext, Decorations, Global, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, PlatformInput, Point, Render, Styled, Window, WindowButton, canvas, size,
};
use std::{
    cell::Cell,
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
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
    RESULT.set(Some(catch_unwind(AssertUnwindSafe(|| {
        assert!(matches!(
            window.window_decorations(),
            Decorations::Client { .. }
        ));
        CHECK.get().expect("native check")(window, cx);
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
    assert!(matches!(
        window.window_decorations(),
        Decorations::Client { .. }
    ));
    let layout = cx.button_layout().expect("native caption button layout");
    let sides = [
        (PRIMARY, layout.left, "yard::TogglePrimarySideBar"),
        (SECONDARY, layout.right, "yard::ToggleSecondarySideBar"),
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
        for (part, buttons, _) in sides {
            let count = button_count(buttons);
            if count == 0 {
                continue;
            }
            let flank = node_bounds(cx, part);
            let bar = if shown {
                flank.expect("shown flank")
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
            for (_, _, action) in sides {
                toggle(action, window, cx);
            }
        }
    }
}

fn check_narrow_controls(window: &mut Window, cx: &mut App) {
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

fn check_strip_cut(window: &mut Window, cx: &mut App) {
    window.refresh();
    window.draw(cx).clear(cx);
    let cut = node_bounds(cx, TITLE).unwrap().bottom();
    let flank = node_bounds(cx, PRIMARY).unwrap();
    assert!(flank.top() < cut);
    toggle("yard::FocusEditorArea", window, cx);
    let focused = |part, window: &Window, cx: &App| {
        yard_shell::node_focus_handle(cx, part)
            .unwrap()
            .is_focused(window)
    };
    assert!(focused(EDITOR, window, cx));
    let tab = point(flank.left() + px(20.), cut + px(1.));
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
        "the tab one pixel below the strip receives mouse down"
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
fn linux_drawn_controls_take_presses_in_the_strip_and_return_to_the_title() {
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
fn linux_client_decorations_route_the_first_tab_row_and_sash_below_the_strip() {
    run_native(Some(inset_title()), false, check_strip_cut);
}

fn run_native(workbench: Option<Arrangement>, narrow: bool, check: fn(&mut Window, &mut App)) {
    CHECK.set(Some(check));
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

    yard_app::run(app, &[("chrome-probe", native_probe)], |_, _| Vec::new());
    if let Err(error) = RESULT.take().expect("ran the native window probe") {
        std::panic::resume_unwind(error);
    }
    if narrow && let Ok(bytes) = std::fs::read(home.join("data/layout.json")) {
        let layout: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(layout["operations"].as_array().unwrap().is_empty());
    }
}
