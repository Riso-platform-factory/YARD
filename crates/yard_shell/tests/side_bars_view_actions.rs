//! Tests for `Extension::show_view`, `toggle_view`, and `focus_view`.

use gpui::{
    AnyWindowHandle, App, AppContext, Context, DismissEvent, EventEmitter, FocusHandle, Focusable,
    Global, InteractiveElement, IntoElement, MouseButton, ParentElement, Render, Styled,
    TestAppContext, VisualTestContext, Window, div, point, px, size,
};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc, time::Duration};
use yard_shell::{
    Bars, Extension, Region, SideBar, SideBarState, View, saved_session, side_bar_state,
    track_session,
};
use yard_test::press_key;

#[derive(Default)]
struct ViewRecords {
    handles: BTreeMap<(gpui::WindowId, &'static str), Vec<FocusHandle>>,
    events: RefCell<Vec<(gpui::WindowId, &'static str, bool)>>,
}

impl Global for ViewRecords {}

struct RootBody {
    focus: FocusHandle,
}

impl Render for RootBody {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("root-body")
            .debug_selector(|| "root-body".into())
            .track_focus(&self.focus)
            .size_full()
    }
}

struct ControlsView {
    id: &'static str,
    first: FocusHandle,
    second: FocusHandle,
}

impl Render for ControlsView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let first_id = format!("{}-first", self.id);
        let second_id = format!("{}-second", self.id);
        let first_selector = first_id.clone();
        let second_selector = second_id.clone();
        div()
            .id(self.id)
            .size_full()
            .child(
                div()
                    .id(first_id)
                    .debug_selector(move || first_selector.clone())
                    .track_focus(&self.first)
                    .w(px(120.))
                    .h(px(28.)),
            )
            .child(
                div()
                    .id(second_id)
                    .debug_selector(move || second_selector.clone())
                    .track_focus(&self.second)
                    .w(px(120.))
                    .h(px(28.)),
            )
    }
}

struct BareView(&'static str);

impl Render for BareView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let selector = self.0;
        div()
            .id(selector)
            .debug_selector(move || selector.into())
            .size_full()
    }
}

struct TestModal {
    focus: FocusHandle,
}

impl TestModal {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle().tab_index(0).tab_stop(true);
        focus.focus(window, cx);
        Self { focus }
    }
}

impl EventEmitter<DismissEvent> for TestModal {}

impl Focusable for TestModal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl yard_ui::ModalView for TestModal {}

impl Render for TestModal {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("test-modal")
            .debug_selector(|| "test-modal".into())
            .track_focus(&self.focus)
            .w(px(200.))
            .h(px(100.))
    }
}

struct Setup {
    owner: Extension,
    other: Extension,
}

fn init_app(cx: &mut TestAppContext, bars: Bars) -> Setup {
    cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_shell::configure_bars(cx, bars);
        yard_shell::set_window_title(cx, "Workspace");
        cx.set_global(ViewRecords::default());
        let owner = Extension::new(cx, "owner").unwrap();
        let other = Extension::new(cx, "other").unwrap();
        owner.register(cx, "owner.root", &[], |_, _, window, cx| {
            let focus = yard_shell::focus_handle(window, cx, "root")
                .expect("root node focus handle")
                .tab_index(0)
                .tab_stop(true);
            cx.new(|_| RootBody { focus }).into()
        });
        owner.place_root(cx, "root", "owner.root");
        Setup { owner, other }
    })
}

fn register_controls_view(
    cx: &mut App,
    ext: &Extension,
    id: &'static str,
    side: SideBar,
    order: i32,
) {
    ext.register_view(
        cx,
        View::new(id)
            .at(side)
            .title(id)
            .order(order)
            .on_visible(move |visible, window, cx| {
                let window_id = window.window_handle().window_id();
                cx.global::<ViewRecords>()
                    .events
                    .borrow_mut()
                    .push((window_id, id, visible));
            }),
        move |window, cx| {
            let first = cx.focus_handle().tab_index(0).tab_stop(true);
            let second = cx.focus_handle().tab_index(0).tab_stop(true);
            let window_id = window.window_handle().window_id();
            cx.global_mut::<ViewRecords>()
                .handles
                .insert((window_id, id), vec![first.clone(), second.clone()]);
            cx.new(|_| ControlsView { id, first, second }).into()
        },
    );
}

fn register_bare_view(cx: &mut App, ext: &Extension, id: &'static str, side: SideBar, order: i32) {
    ext.register_view(
        cx,
        View::new(id)
            .at(side)
            .title(id)
            .order(order)
            .on_visible(move |visible, window, cx| {
                let window_id = window.window_handle().window_id();
                cx.global::<ViewRecords>()
                    .events
                    .borrow_mut()
                    .push((window_id, id, visible));
            }),
        move |_, cx| cx.new(|_| BareView(id)).into(),
    );
}

fn register_default_views(cx: &mut TestAppContext, setup: &Setup) {
    cx.update(|cx| {
        register_controls_view(cx, &setup.owner, "controls", SideBar::Left, 0);
        register_bare_view(cx, &setup.owner, "bare", SideBar::Left, 10);
        register_controls_view(cx, &setup.other, "peer", SideBar::Left, 20);
        register_controls_view(cx, &setup.owner, "outline", SideBar::Right, 0);
        register_controls_view(cx, &setup.owner, "history", SideBar::Right, 10);
    });
}

fn draw(window: AnyWindowHandle, cx: &mut TestAppContext) {
    cx.run_until_parked();
    window
        .update(cx, |_, window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn open_window(cx: &mut TestAppContext) -> (AnyWindowHandle, VisualTestContext) {
    let task =
        cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let window: AnyWindowHandle = slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap()
        .into();
    cx.simulate_window_resize(window, size(px(1200.), px(900.)));
    draw(window, cx);
    let visual = VisualTestContext::from_window(window, cx);
    (window, visual)
}

fn state_of(visual: &mut VisualTestContext, side: SideBar) -> SideBarState {
    visual.update(|window, _| window.activate_window());
    visual
        .update(|window, cx| side_bar_state(window, cx, side))
        .expect("side bar state")
}

fn focused(visual: &mut VisualTestContext) -> FocusHandle {
    visual
        .update(|window, cx| window.focused(cx))
        .expect("window has focused control")
}

fn focus_root(visual: &mut VisualTestContext) -> FocusHandle {
    let handle = visual
        .update(|window, cx| yard_shell::node_focus_handle(window, cx, "root"))
        .expect("root focus handle");
    visual.update(|window, cx| handle.focus(window, cx));
    handle
}

fn drag_sash(
    visual: &mut VisualTestContext,
    window: AnyWindowHandle,
    cx: &mut TestAppContext,
    sash: &'static str,
    delta_rems: f32,
) {
    let rem = cx.read(yard_ui::ui_font_size);
    let from = visual
        .debug_bounds(sash)
        .unwrap_or_else(|| panic!("{sash} has no bounds"))
        .center();
    let to = point(from.x + rem * delta_rems, from.y);
    visual.simulate_mouse_move(from, None, Default::default());
    visual.simulate_mouse_down(from, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(to, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(to, MouseButton::Left, Default::default());
    draw(window, cx);
}

fn events_for(cx: &TestAppContext, window: AnyWindowHandle) -> Vec<(&'static str, bool)> {
    cx.read(|cx| {
        cx.global::<ViewRecords>()
            .events
            .borrow()
            .iter()
            .filter(|(id, _, _)| *id == window.window_id())
            .map(|(_, view, visible)| (*view, *visible))
            .collect()
    })
}

fn clear_events(cx: &TestAppContext) {
    cx.read(|cx| cx.global::<ViewRecords>().events.borrow_mut().clear());
}

fn settle_session(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
}

#[gpui::test]
fn show_view_opens_switches_and_preserves_focus_widths_other_side_and_other_window(
    cx: &mut TestAppContext,
) {
    let setup = init_app(cx, Bars::default().open_at_first(SideBar::Right));
    register_default_views(cx, &setup);

    let (first, mut first_visual) = open_window(cx);
    let (second, mut second_visual) = open_window(cx);
    let second_initial = [
        state_of(&mut second_visual, SideBar::Left),
        state_of(&mut second_visual, SideBar::Right),
    ];

    // Give the first window non-default widths on both sides and leave the left closed.
    first_visual.update(|window, _| window.activate_window());
    first
        .update(cx, |_, window, cx| {
            setup.owner.show_view(window, cx, "bare");
            setup.owner.show_view(window, cx, "history");
        })
        .unwrap();
    draw(first, cx);
    drag_sash(&mut first_visual, first, cx, "yard-sash-left", 6.);
    drag_sash(&mut first_visual, first, cx, "yard-sash-right", -4.);
    let left_width = state_of(&mut first_visual, SideBar::Left).width_rems;
    let right_width = state_of(&mut first_visual, SideBar::Right).width_rems;
    assert!(left_width > 16. && right_width > 16.);

    // Close left so the first show_view acts on a closed side bar whose remembered view is "bare".
    first
        .update(cx, |_, window, cx| {
            setup.owner.toggle_view(window, cx, "bare");
        })
        .unwrap();
    draw(first, cx);
    assert!(!state_of(&mut first_visual, SideBar::Left).open);
    clear_events(cx);

    let root = focus_root(&mut first_visual);
    draw(first, cx);

    // 1. show_view on a closed bar opens directly on "controls" without showing "bare" first.
    first
        .update(cx, |_, window, cx| {
            setup.owner.show_view(window, cx, "controls");
        })
        .unwrap();
    draw(first, cx);
    let left = state_of(&mut first_visual, SideBar::Left);
    let right = state_of(&mut first_visual, SideBar::Right);
    assert_eq!((left.open, left.view.as_deref()), (true, Some("controls")));
    assert_eq!(left.width_rems, left_width);
    assert_eq!((right.open, right.view.as_deref()), (true, Some("history")));
    assert_eq!(right.width_rems, right_width);
    assert_eq!(focused(&mut first_visual), root);
    assert_eq!(events_for(cx, first), [("controls", true)]);

    // 2. show_view on another view switches to it and leaves focus, width, and right unchanged.
    clear_events(cx);
    first
        .update(cx, |_, window, cx| {
            setup.owner.show_view(window, cx, "bare");
        })
        .unwrap();
    draw(first, cx);
    let left = state_of(&mut first_visual, SideBar::Left);
    let right = state_of(&mut first_visual, SideBar::Right);
    assert_eq!((left.open, left.view.as_deref()), (true, Some("bare")));
    assert_eq!(left.width_rems, left_width);
    assert_eq!((right.open, right.view.as_deref()), (true, Some("history")));
    assert_eq!(right.width_rems, right_width);
    assert_eq!(focused(&mut first_visual), root);
    assert_eq!(events_for(cx, first), [("controls", false), ("bare", true)]);

    // 3. show_view on the already-shown view does nothing.
    clear_events(cx);
    first
        .update(cx, |_, window, cx| {
            setup.owner.show_view(window, cx, "bare");
        })
        .unwrap();
    draw(first, cx);
    assert_eq!(state_of(&mut first_visual, SideBar::Left), left);
    assert_eq!(focused(&mut first_visual), root);
    assert!(events_for(cx, first).is_empty());

    // 4. show_view on the right side bar leaves the left side bar and its width unchanged.
    clear_events(cx);
    first
        .update(cx, |_, window, cx| {
            setup.owner.show_view(window, cx, "outline");
        })
        .unwrap();
    draw(first, cx);
    assert_eq!(state_of(&mut first_visual, SideBar::Left), left);
    let right = state_of(&mut first_visual, SideBar::Right);
    assert_eq!((right.open, right.view.as_deref()), (true, Some("outline")));
    assert_eq!(right.width_rems, right_width);
    assert_eq!(focused(&mut first_visual), root);
    assert_eq!(
        events_for(cx, first),
        [("history", false), ("outline", true)]
    );

    // 5. The second window stayed untouched throughout.
    assert_eq!(
        [
            state_of(&mut second_visual, SideBar::Left),
            state_of(&mut second_visual, SideBar::Right),
        ],
        second_initial
    );
    assert!(events_for(cx, second).is_empty());
}

#[gpui::test]
fn toggle_view_opens_switches_closes_and_moves_focus_like_toggle(cx: &mut TestAppContext) {
    let setup = init_app(cx, Bars::default().open_at_first(SideBar::Right));
    register_default_views(cx, &setup);

    let (first, mut first_visual) = open_window(cx);
    let (second, mut second_visual) = open_window(cx);
    let second_initial = [
        state_of(&mut second_visual, SideBar::Left),
        state_of(&mut second_visual, SideBar::Right),
    ];

    first_visual.update(|window, _| window.activate_window());
    first
        .update(cx, |_, window, cx| {
            setup.owner.show_view(window, cx, "controls");
        })
        .unwrap();
    draw(first, cx);
    drag_sash(&mut first_visual, first, cx, "yard-sash-left", 8.);
    let left_width = state_of(&mut first_visual, SideBar::Left).width_rems;
    assert!(left_width > 16.);
    let right_initial = state_of(&mut first_visual, SideBar::Right);

    // Close with focus inside the view: focus must return to the body like ToggleLeftSideBar.
    let root = focus_root(&mut first_visual);
    let first_control = cx
        .read(|cx| cx.global::<ViewRecords>().handles[&(first.window_id(), "controls")][0].clone());
    first_visual.update(|window, cx| first_control.focus(window, cx));
    draw(first, cx);
    assert_eq!(focused(&mut first_visual), first_control);

    first
        .update(cx, |_, window, cx| {
            setup.owner.toggle_view(window, cx, "controls");
        })
        .unwrap();
    draw(first, cx);
    let left = state_of(&mut first_visual, SideBar::Left);
    assert!(!left.open);
    assert_eq!(left.width_rems, left_width);
    assert_eq!(state_of(&mut first_visual, SideBar::Right), right_initial);
    assert_eq!(focused(&mut first_visual), root);

    // toggle_view on a closed bar opens directly on "bare" and leaves focus in the body.
    clear_events(cx);
    first
        .update(cx, |_, window, cx| {
            setup.owner.toggle_view(window, cx, "bare");
        })
        .unwrap();
    draw(first, cx);
    let left = state_of(&mut first_visual, SideBar::Left);
    assert_eq!((left.open, left.view.as_deref()), (true, Some("bare")));
    assert_eq!(left.width_rems, left_width);
    assert_eq!(state_of(&mut first_visual, SideBar::Right), right_initial);
    assert_eq!(focused(&mut first_visual), root);
    assert_eq!(events_for(cx, first), [("bare", true)]);

    // toggle_view on another view switches to it rather than closing.
    clear_events(cx);
    first
        .update(cx, |_, window, cx| {
            setup.owner.toggle_view(window, cx, "controls");
        })
        .unwrap();
    draw(first, cx);
    let left = state_of(&mut first_visual, SideBar::Left);
    assert_eq!((left.open, left.view.as_deref()), (true, Some("controls")));
    assert_eq!(left.width_rems, left_width);
    assert_eq!(focused(&mut first_visual), root);
    assert_eq!(events_for(cx, first), [("bare", false), ("controls", true)]);

    // Closing with focus outside the side bar leaves focus where it is.
    first
        .update(cx, |_, window, cx| {
            setup.owner.toggle_view(window, cx, "controls");
        })
        .unwrap();
    draw(first, cx);
    assert!(!state_of(&mut first_visual, SideBar::Left).open);
    assert_eq!(focused(&mut first_visual), root);

    assert_eq!(
        [
            state_of(&mut second_visual, SideBar::Left),
            state_of(&mut second_visual, SideBar::Right),
        ],
        second_initial
    );
    assert!(events_for(cx, second).is_empty());
}

#[gpui::test]
fn focus_view_matches_f6_keeps_inner_focus_handles_bare_and_respects_modals(
    cx: &mut TestAppContext,
) {
    let setup = init_app(cx, Bars::default().open_at_first(SideBar::Right));
    register_default_views(cx, &setup);

    let (first, mut first_visual) = open_window(cx);
    let (second, mut second_visual) = open_window(cx);
    let second_initial = [
        state_of(&mut second_visual, SideBar::Left),
        state_of(&mut second_visual, SideBar::Right),
    ];

    first_visual.update(|window, _| window.activate_window());
    let right_initial = state_of(&mut first_visual, SideBar::Right);
    let root = focus_root(&mut first_visual);
    draw(first, cx);
    clear_events(cx);

    // 1. focus_view on a closed bar opens it and moves focus to the control F6 would reach.
    first
        .update(cx, |_, window, cx| {
            setup.owner.focus_view(window, cx, "controls");
        })
        .unwrap();
    draw(first, cx);
    let focus_view_target = focused(&mut first_visual);
    let [first_control, second_control]: [FocusHandle; 2] = cx
        .read(|cx| cx.global::<ViewRecords>().handles[&(first.window_id(), "controls")].clone())
        .try_into()
        .unwrap();
    assert_eq!(focus_view_target, first_control);
    assert_eq!(state_of(&mut first_visual, SideBar::Right), right_initial);

    // Confirm shift-F6 from the body reaches that exact same control.
    focus_root(&mut first_visual);
    draw(first, cx);
    press_key(&mut first_visual, "shift-f6");
    draw(first, cx);
    assert_eq!(focused(&mut first_visual), focus_view_target);

    // 2. When focus is already inside the view on another control, it stays there.
    first_visual.update(|window, cx| second_control.focus(window, cx));
    draw(first, cx);
    assert_eq!(focused(&mut first_visual), second_control);
    first
        .update(cx, |_, window, cx| {
            setup.owner.focus_view(window, cx, "controls");
        })
        .unwrap();
    draw(first, cx);
    assert_eq!(focused(&mut first_visual), second_control);

    // 3. A view without focusable controls is shown and focus stays where it was.
    focus_root(&mut first_visual);
    draw(first, cx);
    first
        .update(cx, |_, window, cx| {
            setup.owner.focus_view(window, cx, "bare");
        })
        .unwrap();
    draw(first, cx);
    let left = state_of(&mut first_visual, SideBar::Left);
    assert_eq!((left.open, left.view.as_deref()), (true, Some("bare")));
    assert_eq!(focused(&mut first_visual), root);

    // 4. While a modal is open, focus_view shows the view and the modal keeps the focus.
    first
        .update(cx, |_, window, cx| {
            setup.owner.toggle_view(window, cx, "bare");
        })
        .unwrap();
    draw(first, cx);
    first
        .update(cx, |_, window, cx| {
            setup
                .owner
                .toggle_modal::<TestModal>(window, cx, TestModal::new);
        })
        .unwrap();
    draw(first, cx);
    let modal_focus = focused(&mut first_visual);
    assert_ne!(modal_focus, root);
    assert!(first_visual.debug_bounds("test-modal").is_some());

    first
        .update(cx, |_, window, cx| {
            setup.owner.focus_view(window, cx, "controls");
        })
        .unwrap();
    draw(first, cx);
    let left = state_of(&mut first_visual, SideBar::Left);
    assert_eq!((left.open, left.view.as_deref()), (true, Some("controls")));
    assert_eq!(focused(&mut first_visual), modal_focus);

    assert_eq!(
        [
            state_of(&mut second_visual, SideBar::Left),
            state_of(&mut second_visual, SideBar::Right),
        ],
        second_initial
    );
    assert!(events_for(cx, second).is_empty());
}

#[gpui::test]
fn calls_act_on_an_inactive_window_without_changing_the_active_window(cx: &mut TestAppContext) {
    let setup = init_app(cx, Bars::default());
    register_default_views(cx, &setup);

    let (inactive, mut inactive_visual) = open_window(cx);
    let (active, mut active_visual) = open_window(cx);

    active_visual.update(|window, _| window.activate_window());
    let active_root = focus_root(&mut active_visual);
    draw(active, cx);
    let active_initial = [
        state_of(&mut active_visual, SideBar::Left),
        state_of(&mut active_visual, SideBar::Right),
    ];
    assert!(active_visual.update(|window, _| window.is_window_active()));
    assert!(!inactive_visual.update(|window, _| window.is_window_active()));
    clear_events(cx);

    // show_view on inactive window.
    inactive
        .update(cx, |_, window, cx| {
            setup.owner.show_view(window, cx, "bare");
        })
        .unwrap();
    draw(inactive, cx);
    assert!(active_visual.update(|window, _| window.is_window_active()));
    assert!(!inactive_visual.update(|window, _| window.is_window_active()));
    assert!(inactive_visual.debug_bounds("yard-left-side-bar").is_some());
    assert!(inactive_visual.debug_bounds("bare").is_some());
    assert!(active_visual.debug_bounds("yard-left-side-bar").is_none());
    assert_eq!(events_for(cx, inactive), [("bare", true)]);
    assert!(events_for(cx, active).is_empty());

    // focus_view on inactive window switches to "controls".
    inactive
        .update(cx, |_, window, cx| {
            setup.owner.focus_view(window, cx, "controls");
        })
        .unwrap();
    draw(inactive, cx);
    assert!(active_visual.update(|window, _| window.is_window_active()));
    assert_eq!(focused(&mut active_visual), active_root);
    assert!(inactive_visual.debug_bounds("controls-first").is_some());
    assert!(active_visual.debug_bounds("yard-left-side-bar").is_none());

    // toggle_view on inactive window closes it.
    inactive
        .update(cx, |_, window, cx| {
            setup.owner.toggle_view(window, cx, "controls");
        })
        .unwrap();
    draw(inactive, cx);
    assert!(active_visual.update(|window, _| window.is_window_active()));
    assert!(inactive_visual.debug_bounds("yard-left-side-bar").is_none());
    assert_eq!(
        [
            state_of(&mut active_visual, SideBar::Left),
            state_of(&mut active_visual, SideBar::Right),
        ],
        active_initial
    );
    assert_eq!(focused(&mut active_visual), active_root);
    assert!(events_for(cx, active).is_empty());
}

#[gpui::test]
fn each_call_persists_one_session_state_without_intermediate_views(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let session_file = temp.path().join("session.json");
    let setup = init_app(cx, Bars::default());
    register_default_views(cx, &setup);
    cx.update(|cx| track_session(cx, session_file.clone()));

    let (window, mut visual) = open_window(cx);
    visual.update(|window, _| window.activate_window());
    // Ensure the default/first view on the left is "controls" (closed).
    assert_eq!(
        state_of(&mut visual, SideBar::Left),
        SideBarState {
            open: false,
            view: Some("controls".into()),
            width_rems: 16.,
        }
    );
    settle_session(cx);
    clear_events(cx);

    // Call show_view for "bare" (not the first view) on a closed side bar.
    window
        .update(cx, |_, window, cx| {
            setup.owner.show_view(window, cx, "bare");
        })
        .unwrap();
    draw(window, cx);
    assert_eq!(events_for(cx, window), [("bare", true)]);
    settle_session(cx);

    let saved = cx
        .update(|cx| saved_session(cx, &session_file))
        .expect("saved session");
    assert_eq!(saved.len(), 1);
    let raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&session_file).unwrap()).unwrap();
    assert_eq!(raw["windows"][0]["side_bars"][0]["open"], true);
    assert_eq!(raw["windows"][0]["side_bars"][0]["view"], "bare");

    // toggle_view on the closed right bar for "history" (not "outline") must not show "outline".
    clear_events(cx);
    window
        .update(cx, |_, window, cx| {
            setup.owner.toggle_view(window, cx, "history");
        })
        .unwrap();
    draw(window, cx);
    assert_eq!(events_for(cx, window), [("history", true)]);
    settle_session(cx);
    let raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&session_file).unwrap()).unwrap();
    assert_eq!(raw["windows"][0]["side_bars"][1]["open"], true);
    assert_eq!(raw["windows"][0]["side_bars"][1]["view"], "history");

    // focus_view switching from "bare" to "controls" emits only one transition pair.
    clear_events(cx);
    window
        .update(cx, |_, window, cx| {
            setup.owner.focus_view(window, cx, "controls");
        })
        .unwrap();
    draw(window, cx);
    assert_eq!(
        events_for(cx, window),
        [("bare", false), ("controls", true)]
    );
}

#[gpui::test]
fn unknown_unowned_and_excluded_side_bar_calls_are_refused_without_changes(
    cx: &mut TestAppContext,
) {
    let setup = init_app(cx, Bars::default().without(Region::RightSideBar));
    cx.update(|cx| {
        register_controls_view(cx, &setup.owner, "controls", SideBar::Left, 0);
        register_controls_view(cx, &setup.other, "peer", SideBar::Left, 10);
        register_controls_view(cx, &setup.owner, "excluded", SideBar::Right, 0);
    });

    let (window, mut visual) = open_window(cx);
    visual.update(|window, _| window.activate_window());
    let root = focus_root(&mut visual);
    draw(window, cx);
    let initial = state_of(&mut visual, SideBar::Left);
    assert!(
        visual
            .update(|window, cx| side_bar_state(window, cx, SideBar::Right))
            .is_none()
    );
    clear_events(cx);

    for id in ["unknown", "peer", "excluded"] {
        window
            .update(cx, |_, window, cx| {
                setup.owner.show_view(window, cx, id);
                setup.owner.toggle_view(window, cx, id);
                setup.owner.focus_view(window, cx, id);
            })
            .unwrap();
        draw(window, cx);
        assert_eq!(state_of(&mut visual, SideBar::Left), initial, "{id}");
        assert!(
            visual
                .update(|window, cx| side_bar_state(window, cx, SideBar::Right))
                .is_none(),
            "{id}"
        );
        assert_eq!(focused(&mut visual), root, "{id}");
        assert!(visual.debug_bounds("yard-left-side-bar").is_none(), "{id}");
        assert!(visual.debug_bounds("yard-right-side-bar").is_none(), "{id}");
        assert!(events_for(cx, window).is_empty(), "{id}");
    }

    // Valid owned view on an included side bar still works.
    window
        .update(cx, |_, window, cx| {
            setup.owner.show_view(window, cx, "controls");
        })
        .unwrap();
    draw(window, cx);
    let left = state_of(&mut visual, SideBar::Left);
    assert_eq!((left.open, left.view.as_deref()), (true, Some("controls")));
}

#[gpui::test]
fn focus_view_then_show_view_in_same_update_keeps_focus_where_it_was(cx: &mut TestAppContext) {
    let setup = init_app(cx, Bars::default());
    cx.update(|cx| {
        register_controls_view(cx, &setup.owner, "controls", SideBar::Left, 0);
        register_controls_view(cx, &setup.owner, "alt", SideBar::Left, 10);
    });

    let (window, mut visual) = open_window(cx);
    visual.update(|window, _| window.activate_window());
    let root = focus_root(&mut visual);
    draw(window, cx);
    assert_eq!(focused(&mut visual), root);

    window
        .update(cx, |_, window, cx| {
            setup.owner.focus_view(window, cx, "controls");
            setup.owner.show_view(window, cx, "alt");
        })
        .unwrap();
    draw(window, cx);

    let left = state_of(&mut visual, SideBar::Left);
    assert_eq!((left.open, left.view.as_deref()), (true, Some("alt")));
    assert_eq!(focused(&mut visual), root);
}
