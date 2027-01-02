mod window_bars_support;

use gpui::{FocusHandle, TestAppContext, VisualTestContext, point, px};
use window_bars_support::*;
use yard_app::{Bar, Bars, Meet, Side, SideBar, ViewIcons};
use yard_test::{Trace, capture_trace, press_key};

yard_test::install_before_main!();

fn node_focus(visual: &mut VisualTestContext, id: &str) -> FocusHandle {
    visual
        .update(|window, cx| yard_shell::node_focus_handle(window, cx, id))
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
            with_bars,
        );
        let mut visual = app.visual(cx);
        let body = node_focus(&mut visual, "document");
        let status = control_focus(&mut visual, "yard-item-probe-status-left");
        let title = control_focus(&mut visual, "yard-item-probe-title-left");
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
                ext.set_item_hidden(cx, id, true);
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
        let mut other = cx.new_app();
        let app = large_app(
            &mut other,
            Bars::default().view_icons(SideBar::Left, ViewIcons::TitleBar),
            with_bars,
        );
        let mut visual = app.visual(&other);
        absent(&mut visual, &[ACTIVITY, LEFT, RIGHT]);
        let body = node_focus(&mut visual, "document");
        let title = control_focus(&mut visual, "yard-item-probe-title-left");
        let status = control_focus(&mut visual, "yard-item-probe-status-left");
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

        // A plain title bar with no page open and no items has no focusable controls.
        fn status_only(cx: &mut gpui::App, ext: &yard_shell::Extension) {
            root(cx, ext);
            text_item(
                cx,
                ext,
                "probe-status-left",
                Bar::Status(Side::Left),
                "Status",
            );
        }

        let mut minimal = cx.new_app();
        let app = large_app(&mut minimal, Bars::default(), status_only);
        let mut visual = app.visual(&minimal);
        bounds(&mut visual, TITLE);
        let body = node_focus(&mut visual, "document");
        let status = control_focus(&mut visual, "yard-item-probe-status-left");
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
        let activity = bounds(&mut visual, ACTIVITY);
        let blank_title = blank_bar_space(&mut visual, TITLE);
        let blank_status = blank_bar_space(&mut visual, STATUS);
        for (region, at) in [
            (TITLE, blank_title),
            (STATUS, blank_status),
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
                if region == STATUS && button == gpui::MouseButton::Right {
                    visual.simulate_mouse_up(at, button, Default::default());
                    app.draw(&mut cx);
                    assert!(
                        visual.update(|window, cx| yard_ui::Menu::a11y_nodes(window, cx).is_some()),
                        "{button:?} click in {region} ({meet:?}) opens the item menu"
                    );
                    press_key(&mut visual, "escape");
                    app.draw(&mut cx);
                    assert!(
                        visual.update(|window, cx| yard_ui::Menu::a11y_nodes(window, cx).is_none()),
                        "Escape closes the {region} item menu ({meet:?})"
                    );
                    assert_eq!(
                        focused(&mut visual),
                        document,
                        "Escape after {button:?} click in {region} ({meet:?}) returns focus to the document"
                    );
                    continue;
                }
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

#[gpui::test]
fn focus_skips_a_fully_clipped_status_item(cx: &mut TestAppContext) {
    fn clipped_status(cx: &mut gpui::App, ext: &yard_shell::Extension) {
        root(cx, ext);
        left_views(cx, ext);
        ext.register_item(
            cx,
            yard_app::Item::new("lead-display")
                .at(Bar::Status(Side::Left))
                .text("W".repeat(10))
                .order(-1),
        );
        ext.register_item(
            cx,
            yard_app::Item::new("wide-display")
                .at(Bar::Status(Side::Left))
                .text("W".repeat(40))
                .order(0),
        );
        ext.register_item(
            cx,
            yard_app::Item::new("clipped-control")
                .at(Bar::Status(Side::Left))
                .text("Clipped")
                .order(1),
        );
        text_item(cx, ext, "title-control", Bar::Title(Side::Left), "Title");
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
    let clipped = bounds(&mut visual, "yard-item-clipped-control");
    assert!(
        clipped.left() >= cut && clipped.size.width > px(0.),
        "{clipped:?} beyond {cut:?}"
    );
    let body = node_focus(&mut visual, "document");
    let title = control_focus(&mut visual, "yard-item-title-control");
    focus(&mut visual, &body);
    app.draw(cx);
    press_key(&mut visual, "f6");
    app.draw(cx);
    let status = focused(&mut visual);
    assert_ne!(status, body);
    assert_ne!(status, title);
    press_key(&mut visual, "tab");
    app.draw(cx);
    assert_ne!(focused(&mut visual), title);
    press_key(&mut visual, "tab");
    app.draw(cx);
    assert_eq!(
        focused(&mut visual),
        title,
        "Tab wraps past the fully clipped status item"
    );
}

gpui::actions!(probe, [SideBarPing]);

struct RemovableSideBarView {
    focus: FocusHandle,
    buttons: Vec<(&'static str, FocusHandle)>,
    pings: std::rc::Rc<std::cell::Cell<usize>>,
}

impl RemovableSideBarView {
    fn new(
        focus: FocusHandle,
        pings: std::rc::Rc<std::cell::Cell<usize>>,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        let buttons = ["side-btn-0", "side-btn-1"]
            .into_iter()
            .map(|id| (id, cx.focus_handle().tab_index(0).tab_stop(true)))
            .collect();
        Self {
            focus,
            buttons,
            pings,
        }
    }

    fn remove_first(&mut self, cx: &mut gpui::Context<Self>) {
        self.buttons.remove(0);
        cx.notify();
    }
}

impl gpui::Render for RemovableSideBarView {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{InteractiveElement, ParentElement, Styled};
        let pings = self.pings.clone();
        gpui::div()
            .id("removable-side-view")
            .key_context("RemovableSideBar")
            .track_focus(&self.focus)
            .size_full()
            .on_action(move |_: &SideBarPing, _, _| pings.set(pings.get() + 1))
            .children(self.buttons.iter().map(|(label, handle)| {
                let label = *label;
                let handle = handle.clone();
                gpui::div()
                    .id(label)
                    .track_focus(&handle)
                    .debug_selector(move || label.to_string())
                    .h(px(28.))
                    .w(px(120.))
                    .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                        handle.focus(window, cx);
                        cx.stop_propagation();
                    })
                    .child(label)
            }))
    }
}

#[derive(Default)]
struct RemovableSideBarState {
    entity: Option<gpui::Entity<RemovableSideBarView>>,
    focus: Option<FocusHandle>,
    pings: std::rc::Rc<std::cell::Cell<usize>>,
}
impl gpui::Global for RemovableSideBarState {}

#[gpui::test]
fn a_removed_control_in_a_side_bar_view_keeps_the_focus_in_the_view(cx: &mut TestAppContext) {
    fn fixture(cx: &mut gpui::App, ext: &yard_shell::Extension) {
        use gpui::AppContext;
        root(cx, ext);
        ext.bind_keys(cx, &[("f9", Box::new(SideBarPing), "RemovableSideBar")]);
        cx.set_global(RemovableSideBarState::default());
        ext.register_view(
            cx,
            yard_app::View::new("list")
                .at(SideBar::Left)
                .icon(yard_ui::IconName::Check.into())
                .title("List"),
            |_, cx| {
                let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                let pings = cx.global::<RemovableSideBarState>().pings.clone();
                let entity = cx.new(|cx| RemovableSideBarView::new(focus.clone(), pings, cx));
                let state = cx.global_mut::<RemovableSideBarState>();
                state.entity = Some(entity.clone());
                state.focus = Some(focus);
                entity.into()
            },
        );
    }

    let app = large_app(cx, Bars::default().open_at_first(SideBar::Left), fixture);
    let mut visual = app.visual(cx);
    let view_focus = cx.read(|cx| cx.global::<RemovableSideBarState>().focus.clone().unwrap());
    let btn0 = bounds(&mut visual, "side-btn-0").center();
    visual.simulate_mouse_down(btn0, gpui::MouseButton::Left, Default::default());
    visual.simulate_mouse_up(btn0, gpui::MouseButton::Left, Default::default());
    app.draw(cx);
    assert!(visual.update(|window, cx| {
        window
            .focused(cx)
            .is_some_and(|focused| focused != view_focus && view_focus.contains(&focused, window))
    }));

    let entity = cx.read(|cx| cx.global::<RemovableSideBarState>().entity.clone().unwrap());
    cx.update(|cx| entity.update(cx, |view, cx| view.remove_first(cx)));
    app.draw(cx);

    let stayed_in_view = visual.update(|window, cx| {
        window
            .focused(cx)
            .is_some_and(|focused| view_focus.contains(&focused, window))
    });
    assert!(
        stayed_in_view,
        "removing a focused control inside a side bar view must keep focus inside that view (not on the region handle or window root)"
    );
    press_key(&mut visual, "f9");
    app.draw(cx);
    assert_eq!(
        cx.read(|cx| cx.global::<RemovableSideBarState>().pings.get()),
        1,
        "the side bar view's key binding must still run after its focused control is removed"
    );
}
