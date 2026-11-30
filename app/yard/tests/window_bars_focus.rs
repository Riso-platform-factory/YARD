mod window_bars_support;

use gpui::{AppContext, FocusHandle, Styled, TestAppContext, VisualTestContext, div, point, px};
use window_bars_support::*;
use yard_app::{Bars, Meet, SideBar, ViewIcons};
use yard_test::{Trace, capture_trace, press_key};

fn node_focus(visual: &mut VisualTestContext, id: &str) -> FocusHandle {
    visual
        .update(|_, cx| yard_shell::node_focus_handle(cx, id))
        .unwrap()
}

fn focus(visual: &mut VisualTestContext, handle: &FocusHandle) {
    visual.update(|window, cx| handle.focus(window, cx));
}

fn focused(visual: &mut VisualTestContext) -> FocusHandle {
    visual
        .update(|window, cx| window.focused(cx))
        .expect("a region has keyboard focus")
}

struct DisplayOnly;

impl gpui::Render for DisplayOnly {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        div().w(px(40.)).h(px(16.))
    }
}

fn bars_with_display_component(cx: &mut gpui::App, ext: &yard_shell::Extension) {
    with_bars(cx, ext);
    ext.register(cx, "probe.display-only", &[], |_, _, _, cx| {
        cx.new(|_| DisplayOnly).into()
    });
}

fn cycle(
    cx: &mut TestAppContext,
    app: &yard_test::TestApp,
    visual: &mut VisualTestContext,
    trace: &Trace,
    stops: &[(&str, Option<FocusHandle>)],
) {
    for (key, sequence) in [
        (
            "f6",
            (1..=stops.len())
                .map(|i| i % stops.len())
                .collect::<Vec<_>>(),
        ),
        ("shift-f6", (0..stops.len()).rev().collect()),
    ] {
        let mut last = focused(visual);
        for index in sequence {
            let (name, handle) = &stops[index];
            let mark = trace.groups().len();
            press_key(visual, key);
            app.draw(cx);
            let groups = trace.groups();
            let visits: Vec<_> = groups[mark..]
                .iter()
                .filter(|group| group.name == "window-focus-region")
                .map(|group| {
                    group.fields["region"]
                        .to_ascii_lowercase()
                        .replace(['-', '_'], "")
                })
                .collect();
            assert_eq!(visits, [*name], "{key}");
            let now = focused(visual);
            assert_ne!(now, last, "{key} moved to {name}");
            if let Some(expected) = handle {
                assert_eq!(&now, expected, "{key} landed on the control in {name}");
            }
            last = now;
        }
    }
}

#[gpui::test]
fn f6_and_shift_f6_visit_only_visible_regions_with_keyboard_stops(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let app = large_app(
            cx,
            both_open().title_bar(Meet::Joined).status_bar(Meet::Joined),
            bars_with_display_component,
        );
        let mut visual = app.visual(cx);
        let body = node_focus(&mut visual, "document");
        let status = node_focus(&mut visual, "probe-status-left");
        let title = node_focus(&mut visual, "probe-title-left");
        let (explorer, outline) = cx.read(|cx| {
            let views = cx.global::<Views>();
            (
                views.focus["explorer"].clone(),
                views.focus["outline"].clone(),
            )
        });
        // The Activity Bar holds a shell-owned icon, so use its focus-region
        // trace and require focus to move to a distinct handle.
        let stops = [
            ("titlebar", Some(title.clone())),
            ("activitybar", None),
            ("leftsidebar", Some(explorer)),
            ("body", Some(body.clone())),
            ("rightsidebar", Some(outline)),
            ("statusbar", Some(status)),
        ];
        focus(&mut visual, &title);
        app.draw(cx);
        cycle(cx, &app, &mut visual, trace, &stops);

        click(&mut visual, TOGGLE_LEFT);
        click(&mut visual, TOGGLE_RIGHT);
        visual.update(|_, cx| {
            let ext = cx.global::<Probe>().0.clone();
            for id in [
                "probe-status-left",
                "probe-status-center",
                "probe-status-right",
            ] {
                ext.remove(cx, id);
            }
        });
        app.draw(cx);
        absent(&mut visual, &[LEFT, RIGHT, STATUS]);
        focus(&mut visual, &title);
        app.draw(cx);
        cycle(
            cx,
            &app,
            &mut visual,
            trace,
            &[
                ("titlebar", Some(title.clone())),
                ("activitybar", None),
                ("body", Some(body.clone())),
            ],
        );
        visual.update(|window, cx| {
            let ext = cx.global::<Probe>().0.clone();
            ext.add(
                window,
                cx,
                "status-display",
                "probe.display-only",
                "status_bar",
                "center",
            );
        });
        app.draw(cx);
        bounds(&mut visual, STATUS);
        cycle(
            cx,
            &app,
            &mut visual,
            trace,
            &[
                ("titlebar", Some(title)),
                ("activitybar", None),
                ("body", Some(body)),
            ],
        );

        let mut other = cx.new_app();
        let app = large_app(
            &mut other,
            Bars::default().view_icons(SideBar::Left, ViewIcons::TitleBar),
            with_bars,
        );
        let mut visual = app.visual(&other);
        absent(&mut visual, &[ACTIVITY, LEFT, RIGHT]);
        let body = node_focus(&mut visual, "document");
        let title = node_focus(&mut visual, "probe-title-left");
        let status = node_focus(&mut visual, "probe-status-left");
        focus(&mut visual, &title);
        app.draw(&mut other);
        cycle(
            &mut other,
            &app,
            &mut visual,
            trace,
            &[
                ("titlebar", Some(title)),
                ("body", Some(body)),
                ("statusbar", Some(status)),
            ],
        );

        // Title Bar stays painted even without a focusable contribution.
        fn status_only(cx: &mut gpui::App, ext: &yard_shell::Extension) {
            root(cx, ext);
            ext.place(
                cx,
                "probe-status-left",
                "probe.surface",
                "status_bar",
                "left",
            );
        }

        let mut minimal = cx.new_app();
        let app = large_app(&mut minimal, Bars::default(), status_only);
        let mut visual = app.visual(&minimal);
        bounds(&mut visual, TITLE);
        let body = node_focus(&mut visual, "document");
        let status = node_focus(&mut visual, "probe-status-left");
        focus(&mut visual, &body);
        app.draw(&mut minimal);
        cycle(
            &mut minimal,
            &app,
            &mut visual,
            trace,
            &[("body", Some(body)), ("statusbar", Some(status))],
        );
    });
}

#[gpui::test]
fn blank_bar_space_leaves_keyboard_focus_in_the_body(cx: &mut TestAppContext) {
    for meet in [Meet::Plain, Meet::Joined] {
        let mut cx = cx.new_app();
        let app = large_app(
            &mut cx,
            both_open().title_bar(meet).status_bar(meet),
            with_bars,
        );
        let mut visual = app.visual(&cx);
        let document = node_focus(&mut visual, "document");
        focus(&mut visual, &document);
        app.draw(&mut cx);
        let title = bounds(&mut visual, TITLE);
        let status = bounds(&mut visual, STATUS);
        let activity = bounds(&mut visual, ACTIVITY);
        for (region, at) in [
            (
                TITLE,
                point(
                    bounds(&mut visual, "probe-title-center").left() - px(40.),
                    title.center().y,
                ),
            ),
            (
                STATUS,
                point(
                    bounds(&mut visual, "probe-status-center").left() - px(40.),
                    status.center().y,
                ),
            ),
            (
                ACTIVITY,
                point(activity.center().x, activity.bottom() - px(30.)),
            ),
        ] {
            assert!(bounds(&mut visual, region).contains(&at));
            for button in [
                gpui::MouseButton::Left,
                gpui::MouseButton::Right,
                gpui::MouseButton::Middle,
            ] {
                focus(&mut visual, &document);
                app.draw(&mut cx);
                visual.simulate_mouse_down(at, button, Default::default());
                app.draw(&mut cx);
                assert_eq!(
                    focused(&mut visual),
                    document,
                    "{button:?} press in {region}"
                );
                visual.simulate_mouse_up(at, button, Default::default());
                app.draw(&mut cx);
                assert_eq!(
                    focused(&mut visual),
                    document,
                    "{button:?} release in {region}"
                );
            }
        }
    }
}

struct WideDisplay;

impl gpui::Render for WideDisplay {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        div().w(px(600.)).h(px(16.)).flex_shrink_0()
    }
}

#[gpui::test]
fn f6_skips_the_status_bar_when_its_only_control_is_fully_clipped(cx: &mut TestAppContext) {
    fn clipped_status(cx: &mut gpui::App, ext: &yard_shell::Extension) {
        root(cx, ext);
        left_views(cx, ext);
        ext.register(cx, "probe.wide-display", &[], |_, _, _, cx| {
            cx.new(|_| WideDisplay).into()
        });
        ext.place(
            cx,
            "wide-display",
            "probe.wide-display",
            "status_bar",
            "left",
        );
        ext.place(cx, "clipped-control", "probe.surface", "status_bar", "left");
        ext.place(cx, "title-control", "probe.surface", "title_bar", "left");
    }
    let app = large_app(
        cx,
        Bars::default()
            .status_bar(Meet::Joined)
            .open_at_first(SideBar::Left),
        clipped_status,
    );
    resize(app.window().into(), cx, 640., 600.);
    let mut visual = app.visual(cx);
    let cut = bounds(&mut visual, LEFT).right();
    let clipped = bounds(&mut visual, "clipped-control");
    assert!(
        clipped.left() >= cut && clipped.size.width > px(0.),
        "{clipped:?} beyond {cut:?}"
    );
    let body = node_focus(&mut visual, "document");
    let title = node_focus(&mut visual, "title-control");
    let clipped_handle =
        visual.update(|_, cx| yard_shell::node_focus_handle(cx, "clipped-control"));
    focus(&mut visual, &body);
    app.draw(cx);
    press_key(&mut visual, "f6");
    app.draw(cx);
    let actual = focused(&mut visual);
    assert_ne!(
        Some(&actual),
        clipped_handle.as_ref(),
        "F6 landed on the fully clipped control"
    );
    assert_eq!(
        actual, title,
        "F6 skips the clipped status control and wraps to the title"
    );
}
