//! Tests for `View::on_visible` callbacks and view construction timing.

use gpui::{
    AnyWindowHandle, App, AppContext, Context, EntityId, Global, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Render, Styled, TestAppContext, VisualTestContext, Window,
    WindowId, canvas, div, point, px, size,
};
use serde_json::json;
use std::{cell::RefCell, collections::BTreeMap, fs, rc::Rc};
use yard_shell::{
    Bars, Extension, Page, SideBar, SideBarState, View, new_session_shell, open_pages,
    saved_session, side_bar_state,
};
use yard_test::press_key;

#[derive(Clone, Debug, PartialEq)]
struct VisibleEvent {
    window: WindowId,
    id: &'static str,
    visible: bool,
    state: Option<SideBarState>,
    factory_calls: usize,
}

#[derive(Default)]
struct Records {
    events: RefCell<Vec<VisibleEvent>>,
    factory_calls: RefCell<BTreeMap<(WindowId, &'static str), usize>>,
    entity_ids: RefCell<BTreeMap<(WindowId, &'static str), EntityId>>,
    frame_saw_view: RefCell<BTreeMap<WindowId, bool>>,
    frames: RefCell<BTreeMap<WindowId, Vec<bool>>>,
}

impl Global for Records {}

struct TrackedView {
    window: WindowId,
    id: &'static str,
    drops: Rc<RefCell<BTreeMap<(WindowId, &'static str), usize>>>,
}

impl Render for TrackedView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let id = self.id;
        let window_id = self.window;
        div()
            .id(id)
            .debug_selector(move || format!("view-{id}"))
            .size_full()
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, (), _, cx| {
                        cx.global::<Records>()
                            .frame_saw_view
                            .borrow_mut()
                            .insert(window_id, true);
                    },
                )
                .absolute()
                .size_0(),
            )
    }
}

impl Drop for TrackedView {
    fn drop(&mut self) {
        *self
            .drops
            .borrow_mut()
            .entry((self.window, self.id))
            .or_default() += 1;
    }
}

struct RootView;

impl Render for RootView {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let window_id = window.window_handle().window_id();
        div().id("root").size_full().child(
            canvas(
                |_, _, _| (),
                move |_, (), _, cx| {
                    let records = cx.global::<Records>();
                    let saw_view = records
                        .frame_saw_view
                        .borrow_mut()
                        .insert(window_id, false)
                        .unwrap_or(false);
                    records
                        .frames
                        .borrow_mut()
                        .entry(window_id)
                        .or_default()
                        .push(saw_view);
                },
            )
            .absolute()
            .size_0(),
        )
    }
}

struct CallerState {
    last: &'static str,
}

#[derive(Default)]
struct DropTracker(Rc<RefCell<BTreeMap<(WindowId, &'static str), usize>>>);

impl Global for DropTracker {}

fn init_app(cx: &mut TestAppContext, bars: Bars) -> Extension {
    cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_shell::configure_bars(cx, bars);
        yard_shell::set_window_title(cx, "Workspace");
        cx.set_global(Records::default());
        cx.set_global(DropTracker::default());
        let ext = Extension::new(cx, "owner").unwrap();
        ext.register(cx, "owner.root", &[], |_, _, _, cx| {
            cx.new(|_| RootView).into()
        });
        ext.place_root(cx, "root", "owner.root");
        ext
    })
}

fn register_tracked_view(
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
                let state = side_bar_state(window, cx, side);
                let records = cx.global::<Records>();
                let factory_calls = records
                    .factory_calls
                    .borrow()
                    .get(&(window_id, id))
                    .copied()
                    .unwrap_or(0);
                records.events.borrow_mut().push(VisibleEvent {
                    window: window_id,
                    id,
                    visible,
                    state,
                    factory_calls,
                });
            }),
        move |window, cx| {
            let window_id = window.window_handle().window_id();
            let drops = cx.global::<DropTracker>().0.clone();
            let entity = cx.new(|_| TrackedView {
                window: window_id,
                id,
                drops,
            });
            let records = cx.global::<Records>();
            *records
                .factory_calls
                .borrow_mut()
                .entry((window_id, id))
                .or_default() += 1;
            records
                .entity_ids
                .borrow_mut()
                .insert((window_id, id), entity.entity_id());
            entity.into()
        },
    );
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

fn open_window_without_draw(cx: &mut TestAppContext) -> AnyWindowHandle {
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
    slot.borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap()
        .into()
}

fn open_window(cx: &mut TestAppContext) -> (AnyWindowHandle, VisualTestContext) {
    let window = open_window_without_draw(cx);
    cx.simulate_window_resize(window, size(px(1200.), px(900.)));
    draw(window, cx);
    let visual = VisualTestContext::from_window(window, cx);
    (window, visual)
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let at = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} has no bounds"))
        .center();
    visual.simulate_click(at, Default::default());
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

fn double_click_sash(
    visual: &mut VisualTestContext,
    window: AnyWindowHandle,
    cx: &mut TestAppContext,
    sash: &'static str,
) {
    let at = visual
        .debug_bounds(sash)
        .unwrap_or_else(|| panic!("{sash} has no bounds"))
        .center();
    visual.simulate_click(at, Default::default());
    visual.simulate_event(gpui::MouseDownEvent {
        position: at,
        button: MouseButton::Left,
        click_count: 2,
        modifiers: Default::default(),
        first_mouse: false,
    });
    visual.simulate_event(gpui::MouseUpEvent {
        position: at,
        button: MouseButton::Left,
        click_count: 2,
        modifiers: Default::default(),
    });
    draw(window, cx);
}

fn events(cx: &TestAppContext) -> Vec<VisibleEvent> {
    cx.read(|cx| cx.global::<Records>().events.borrow().clone())
}

fn clear_events(cx: &TestAppContext) {
    cx.read(|cx| cx.global::<Records>().events.borrow_mut().clear());
}

fn pairs(cx: &TestAppContext, window: AnyWindowHandle) -> Vec<(&'static str, bool)> {
    events(cx)
        .into_iter()
        .filter(|event| event.window == window.window_id())
        .map(|event| (event.id, event.visible))
        .collect()
}

fn factory_calls(cx: &TestAppContext, window: AnyWindowHandle, id: &'static str) -> usize {
    cx.read(|cx| {
        cx.global::<Records>()
            .factory_calls
            .borrow()
            .get(&(window.window_id(), id))
            .copied()
            .unwrap_or(0)
    })
}

fn entity_id(cx: &TestAppContext, window: AnyWindowHandle, id: &'static str) -> EntityId {
    cx.read(|cx| cx.global::<Records>().entity_ids.borrow()[&(window.window_id(), id)])
}

fn drop_count(cx: &TestAppContext, window: AnyWindowHandle, id: &'static str) -> usize {
    cx.read(|cx| {
        cx.global::<DropTracker>()
            .0
            .borrow()
            .get(&(window.window_id(), id))
            .copied()
            .unwrap_or(0)
    })
}

#[gpui::test]
fn on_visible_fires_for_each_cause_in_order_with_the_new_state(cx: &mut TestAppContext) {
    let ext = init_app(cx, Bars::default().open_at_first(SideBar::Left));
    cx.update(|cx| {
        register_tracked_view(cx, &ext, "alpha", SideBar::Left, 0);
        register_tracked_view(cx, &ext, "beta", SideBar::Left, 10);
    });

    // 1. Fresh window opening with the left side bar open.
    let (window, mut visual) = open_window(cx);
    let initial = events(cx);
    assert_eq!(initial.len(), 1);
    assert_eq!(initial[0].window, window.window_id());
    assert_eq!(initial[0].id, "alpha");
    assert!(initial[0].visible);
    assert_eq!(initial[0].factory_calls, 1);
    assert_eq!(
        initial[0].state,
        Some(SideBarState {
            open: true,
            view: Some("alpha".into()),
            width_rems: 16.,
        })
    );

    // 2. show_view switching from alpha to beta: alpha goes false first, both read the new state.
    clear_events(cx);
    window
        .update(cx, |_, window, cx| {
            ext.show_view(window, cx, "beta");
        })
        .unwrap();
    draw(window, cx);
    let switch = events(cx);
    assert_eq!(switch.len(), 2);
    assert_eq!(
        (switch[0].id, switch[0].visible),
        ("alpha", false),
        "outgoing view is told first"
    );
    assert_eq!((switch[1].id, switch[1].visible), ("beta", true));
    for event in &switch {
        assert_eq!(
            event.state,
            Some(SideBarState {
                open: true,
                view: Some("beta".into()),
                width_rems: 16.,
            })
        );
    }
    assert_eq!(switch[1].factory_calls, 1);

    // 3. toggle_view closing beta.
    clear_events(cx);
    window
        .update(cx, |_, window, cx| {
            ext.toggle_view(window, cx, "beta");
        })
        .unwrap();
    draw(window, cx);
    let closed = events(cx);
    assert_eq!(closed.len(), 1);
    assert_eq!((closed[0].id, closed[0].visible), ("beta", false));
    assert_eq!(
        closed[0]
            .state
            .as_ref()
            .map(|s| (s.open, s.view.as_deref())),
        Some((false, Some("beta")))
    );

    // 4. focus_view opening alpha.
    clear_events(cx);
    window
        .update(cx, |_, window, cx| {
            ext.focus_view(window, cx, "alpha");
        })
        .unwrap();
    draw(window, cx);
    assert_eq!(pairs(cx, window), [("alpha", true)]);

    // 5. Clicking a view icon in the Activity Bar.
    clear_events(cx);
    click(&mut visual, "yard-view-icon-beta");
    draw(window, cx);
    assert_eq!(pairs(cx, window), [("alpha", false), ("beta", true)]);

    // 6. Clicking the toggle button closes the bar.
    clear_events(cx);
    click(&mut visual, "yard-toggle-left");
    draw(window, cx);
    assert_eq!(pairs(cx, window), [("beta", false)]);

    // 7. Pressing the toggle key shortcut reopens the bar.
    clear_events(cx);
    let toggle_key = if cfg!(target_os = "macos") {
        "cmd-b"
    } else {
        "ctrl-b"
    };
    press_key(&mut visual, toggle_key);
    draw(window, cx);
    assert_eq!(pairs(cx, window), [("beta", true)]);

    // 8. Dragging the sash closed hides the view.
    clear_events(cx);
    drag_sash(&mut visual, window, cx, "yard-sash-left", -8.);
    assert_eq!(pairs(cx, window), [("beta", false)]);

    // 9. Opening a second window notifies only the second window.
    clear_events(cx);
    let (second, _) = open_window(cx);
    assert_eq!(pairs(cx, second), [("alpha", true)]);
    assert!(pairs(cx, window).is_empty());
}

#[gpui::test]
fn on_visible_fires_for_restored_window_show_view_at_first_and_late_view_takeover(
    cx: &mut TestAppContext,
) {
    let temp = tempfile::tempdir().unwrap();
    let session_file = temp.path().join("session.json");
    fs::write(
        &session_file,
        json!({
            "version": 1,
            "windows": [{
                "bounds": {"state": "windowed", "x": 0, "y": 0, "width": 1200, "height": 900},
                "display": null,
                "layout": "yard.default",
                "layers": {},
                "side_bars": [
                    {"open": true, "view": "late", "width_rems": 20.0},
                    null
                ]
            }]
        })
        .to_string(),
    )
    .unwrap();

    let ext = init_app(cx, Bars::default());
    cx.update(|cx| {
        register_tracked_view(cx, &ext, "alpha", SideBar::Left, 0);
        register_tracked_view(cx, &ext, "beta", SideBar::Left, 10);
    });
    let saved = cx
        .update(|cx| saved_session(cx, &session_file))
        .expect("saved session")
        .into_iter()
        .next()
        .unwrap();

    let task = cx.update(|cx| {
        let saved = saved.clone();
        cx.open_window(gpui::WindowOptions::default(), move |window, cx| {
            new_session_shell(window, cx, &saved)
        })
    });
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let restored: AnyWindowHandle = slot.borrow_mut().take().unwrap().unwrap().into();
    cx.simulate_window_resize(restored, size(px(1200.), px(900.)));
    draw(restored, cx);

    // Restored window falls back to "alpha" until "late" is registered.
    let initial = events(cx);
    assert_eq!(initial.len(), 1);
    assert_eq!(initial[0].window, restored.window_id());
    assert_eq!((initial[0].id, initial[0].visible), ("alpha", true));
    assert_eq!(initial[0].factory_calls, 1);
    assert_eq!(
        initial[0].state,
        Some(SideBarState {
            open: true,
            view: Some("alpha".into()),
            width_rems: 20.,
        })
    );

    // Registering "late" later takes over from "alpha".
    clear_events(cx);
    cx.update(|cx| register_tracked_view(cx, &ext, "late", SideBar::Left, 20));
    draw(restored, cx);
    let takeover = events(cx);
    assert_eq!(takeover.len(), 2);
    assert_eq!((takeover[0].id, takeover[0].visible), ("alpha", false));
    assert_eq!((takeover[1].id, takeover[1].visible), ("late", true));
    assert_eq!(takeover[1].factory_calls, 1);
    for event in &takeover {
        assert_eq!(
            event.state,
            Some(SideBarState {
                open: true,
                view: Some("late".into()),
                width_rems: 20.,
            })
        );
    }

    // show_view_at_first notifies the fresh window that opens afterwards.
    clear_events(cx);
    cx.update(|cx| ext.show_view_at_first(cx, "beta"));
    let (fresh, _) = open_window(cx);
    assert_eq!(pairs(cx, fresh), [("beta", true)]);
    assert!(pairs(cx, restored).is_empty());
}

#[gpui::test]
fn on_visible_skips_resize_repeat_undone_update_and_window_close(cx: &mut TestAppContext) {
    let ext = init_app(
        cx,
        Bars::default()
            .open_at_first(SideBar::Left)
            .open_at_first(SideBar::Right),
    );
    cx.update(|cx| {
        register_tracked_view(cx, &ext, "alpha", SideBar::Left, 0);
        register_tracked_view(cx, &ext, "beta", SideBar::Left, 10);
        register_tracked_view(cx, &ext, "outline", SideBar::Right, 0);
    });

    let (window, mut visual) = open_window(cx);
    assert_eq!(pairs(cx, window).len(), 2);
    clear_events(cx);

    // Resize without closing and double-click reset do not fire on_visible.
    drag_sash(&mut visual, window, cx, "yard-sash-left", 5.);
    assert!(events(cx).is_empty());
    double_click_sash(&mut visual, window, cx, "yard-sash-left");
    assert!(events(cx).is_empty());

    // Repeated show_view on already-shown view does not fire.
    window
        .update(cx, |_, window, cx| {
            ext.show_view(window, cx, "alpha");
        })
        .unwrap();
    draw(window, cx);
    assert!(events(cx).is_empty());

    // Clicking the already-selected right side bar icon in the title bar does not fire.
    click(&mut visual, "yard-view-icon-outline");
    draw(window, cx);
    assert!(events(cx).is_empty());

    // Toggling closed and back open within the same update fires nothing.
    window
        .update(cx, |_, window, cx| {
            ext.toggle_view(window, cx, "alpha");
            ext.toggle_view(window, cx, "alpha");
        })
        .unwrap();
    draw(window, cx);
    assert!(events(cx).is_empty());

    // Switching to another view and back within the same update fires nothing.
    window
        .update(cx, |_, window, cx| {
            ext.show_view(window, cx, "beta");
            ext.show_view(window, cx, "alpha");
        })
        .unwrap();
    draw(window, cx);
    assert!(events(cx).is_empty());

    // Closing the window drops its views without calling on_visible(false).
    assert_eq!(drop_count(cx, window, "alpha"), 0);
    window
        .update(cx, |_, window, _| {
            window.remove_window();
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(drop_count(cx, window, "alpha"), 1);
    assert_eq!(drop_count(cx, window, "outline"), 1);
    assert!(events(cx).is_empty());
}

#[gpui::test]
fn view_is_created_without_a_draw_before_callback_and_reused_as_the_same_entity(
    cx: &mut TestAppContext,
) {
    let ext = init_app(cx, Bars::default());
    cx.update(|cx| {
        register_tracked_view(cx, &ext, "alpha", SideBar::Left, 0);
    });

    // Open the window and never draw it during this test.
    let window = open_window_without_draw(cx);
    assert_eq!(factory_calls(cx, window, "alpha"), 0);
    assert!(events(cx).is_empty());

    window
        .update(cx, |_, window, cx| {
            ext.show_view(window, cx, "alpha");
        })
        .unwrap();
    cx.run_until_parked();

    // Created and notified before any draw.
    assert_eq!(factory_calls(cx, window, "alpha"), 1);
    let first_entity = entity_id(cx, window, "alpha");
    let shown = events(cx);
    assert_eq!(shown.len(), 1);
    assert_eq!((shown[0].id, shown[0].visible), ("alpha", true));
    assert_eq!(shown[0].factory_calls, 1);

    // Hide and show again: factory is not called a second time and the entity is reused.
    clear_events(cx);
    window
        .update(cx, |_, window, cx| {
            ext.toggle_view(window, cx, "alpha");
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |_, window, cx| {
            ext.show_view(window, cx, "alpha");
        })
        .unwrap();
    cx.run_until_parked();

    assert_eq!(factory_calls(cx, window, "alpha"), 1);
    assert_eq!(entity_id(cx, window, "alpha"), first_entity);
    assert_eq!(pairs(cx, window), [("alpha", false), ("alpha", true)]);
}

#[gpui::test]
fn on_visible_callback_may_toggle_view_update_caller_and_open_page(cx: &mut TestAppContext) {
    let ext = init_app(cx, Bars::default());
    let caller = cx.update(|cx| cx.new(|_| CallerState { last: "initial" }));
    let caller_for_callback = caller.clone();
    let ext_for_callback = ext.clone();

    cx.update(|cx| {
        ext.register_page(cx, Page::new("details").title("Details"), |_, cx| {
            cx.new(|_| RootView).into()
        });
        register_tracked_view(cx, &ext, "sidekick", SideBar::Right, 0);
        ext.register_view(
            cx,
            View::new("trigger")
                .at(SideBar::Left)
                .title("Trigger")
                .on_visible(move |visible, window, cx| {
                    if visible {
                        ext_for_callback.toggle_view(window, cx, "sidekick");
                        caller_for_callback.update(cx, |state, _| {
                            state.last = "updated-by-callback";
                        });
                        ext_for_callback.open_page(window, cx, "details");
                    }
                }),
            |_, cx| cx.new(|_| RootView).into(),
        );
    });

    let (window, mut visual) = open_window(cx);
    visual.update(|window, _| window.activate_window());
    window
        .update(cx, |_, window, cx| {
            caller.update(cx, |state, cx| {
                state.last = "during-call";
                ext.show_view(window, cx, "trigger");
            });
        })
        .unwrap();
    draw(window, cx);

    assert_eq!(cx.read(|cx| caller.read(cx).last), "updated-by-callback");
    assert_eq!(
        visual
            .update(|window, cx| side_bar_state(window, cx, SideBar::Right))
            .map(|state| (state.open, state.view)),
        Some((true, Some("sidekick".into())))
    );
    assert_eq!(pairs(cx, window), [("sidekick", true)]);
    assert_eq!(
        visual.update(|window, cx| open_pages(window, cx)),
        vec!["details"]
    );
}

fn frames_for(cx: &TestAppContext, window: AnyWindowHandle) -> Vec<bool> {
    cx.read(|cx| {
        cx.global::<Records>()
            .frames
            .borrow()
            .get(&window.window_id())
            .cloned()
            .unwrap_or_default()
    })
}

#[gpui::test]
fn fresh_window_draws_its_open_side_bar_view_in_the_first_frame(cx: &mut TestAppContext) {
    let ext = init_app(cx, Bars::default().open_at_first(SideBar::Left));
    cx.update(|cx| {
        register_tracked_view(cx, &ext, "alpha", SideBar::Left, 0);
    });

    let (window, _) = open_window(cx);
    let frames = frames_for(cx, window);
    assert!(!frames.is_empty(), "window drew at least one frame");
    assert_eq!(
        frames.first().copied(),
        Some(true),
        "first frame must already draw the open side bar view; frames: {frames:?}"
    );
}

#[gpui::test]
fn restored_window_draws_its_open_side_bar_view_in_the_first_frame(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let session_file = temp.path().join("session.json");
    fs::write(
        &session_file,
        json!({
            "version": 1,
            "windows": [{
                "bounds": {"state": "windowed", "x": 0, "y": 0, "width": 1200, "height": 900},
                "display": null,
                "layout": "yard.default",
                "layers": {},
                "side_bars": [
                    {"open": true, "view": "alpha", "width_rems": 20.0},
                    null
                ]
            }]
        })
        .to_string(),
    )
    .unwrap();

    let ext = init_app(cx, Bars::default());
    cx.update(|cx| {
        register_tracked_view(cx, &ext, "alpha", SideBar::Left, 0);
    });
    let saved = cx
        .update(|cx| saved_session(cx, &session_file))
        .expect("saved session")
        .into_iter()
        .next()
        .unwrap();

    let task = cx.update(|cx| {
        let saved = saved.clone();
        cx.open_window(gpui::WindowOptions::default(), move |window, cx| {
            new_session_shell(window, cx, &saved)
        })
    });
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let restored: AnyWindowHandle = slot.borrow_mut().take().unwrap().unwrap().into();
    cx.simulate_window_resize(restored, size(px(1200.), px(900.)));
    draw(restored, cx);

    let frames = frames_for(cx, restored);
    assert!(
        !frames.is_empty(),
        "restored window drew at least one frame"
    );
    assert_eq!(
        frames.first().copied(),
        Some(true),
        "first frame must already draw the restored open side bar view; frames: {frames:?}"
    );
}
