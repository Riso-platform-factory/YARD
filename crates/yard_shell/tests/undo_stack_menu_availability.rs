#![cfg(feature = "dev")]
//! undo-stack (#73): action availability immediately after a stack entity change.
//!
//! Covers the native Edit menu validation and dispatch path (`window.is_action_available`,
//! `cx.is_action_available`, and `cx.dispatch_action`) right after a bound stack's entity
//! changes with no focus change, no other view notification, no manual `window.refresh()` /
//! `window.draw()`, and no clock advance.

mod undo_stack_support;

use gpui::{
    AnyWindowHandle, App, AppContext, Context, Entity, FocusHandle, Global, InteractiveElement,
    IntoElement, Modifiers, OsAction, ParentElement, Render, Styled, Subscription, TestAppContext,
    VisualTestContext, Window, WindowId, div, px, size,
};
use serde_json::json;
use std::collections::HashMap;
use undo_stack_support::{Doc, add, items};
use yard_shell::{Extension, Redo, Undo, UndoStack};
use yard_test::TestApp;
use yard_ui::{Button, CardScroll};

const APP_EN: &str = r#"{
  "menu.edit": "Edit",
  "menu.undo": "Undo",
  "menu.redo": "Redo"
}"#;

fn test_menus(_product: &yard_product::Product, cx: &App) -> Vec<gpui::Menu> {
    vec![
        gpui::Menu::new(yard_i18n::t(cx, "app.menu.edit")).items(vec![
            gpui::MenuItem::os_action(yard_i18n::t(cx, "app.menu.undo"), Undo, OsAction::Undo),
            gpui::MenuItem::os_action(yard_i18n::t(cx, "app.menu.redo"), Redo, OsAction::Redo),
        ]),
    ]
}

struct BoundView {
    scope: FocusHandle,
    child: FocusHandle,
    stack: Entity<UndoStack<Doc>>,
    _binding: Subscription,
}

impl Render for BoundView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let stack = self.stack.clone();
        div()
            .id("avail-scope")
            .track_focus(&self.scope)
            .size_full()
            .p_4()
            .child(
                div()
                    .id("avail-child")
                    .track_focus(&self.child)
                    .h(px(24.))
                    .w(px(120.))
                    .child("Bound child"),
            )
            .child(div().debug_selector(|| "avail-add-btn".into()).child(
                Button::new("avail-add", "Add").on_click(move |_, cx| {
                    stack.update(cx, |stack, cx| {
                        add(stack, "list.add_item", "clicked");
                        stack.sync(cx);
                        cx.notify();
                    });
                }),
            ))
    }
}

#[derive(Clone)]
struct Handles {
    child: FocusHandle,
    stack: Entity<UndoStack<Doc>>,
}

#[derive(Default)]
struct Mounted(HashMap<WindowId, Handles>);

impl Global for Mounted {}

fn avail_init(cx: &mut App, ext: &Extension) {
    let extension = ext.clone();
    ext.register(cx, "avail.view", &[], move |_, _, window, cx| {
        let scope = cx.focus_handle().tab_stop(true);
        let child = cx.focus_handle().tab_stop(true);
        let stack = cx.new(|_| UndoStack::new("document", Doc::default()));
        let binding = extension.bind_undo_target(window, cx, &scope, &stack);
        let view = cx.new(|_| BoundView {
            scope,
            child: child.clone(),
            stack: stack.clone(),
            _binding: binding,
        });
        cx.default_global::<Mounted>()
            .0
            .insert(window.window_handle().window_id(), Handles { child, stack });
        view.into()
    });
    ext.place_root(cx, "avail-root", "avail.view");
}

fn boot(cx: &mut TestAppContext) -> (TestApp, VisualTestContext, Handles) {
    cx.update(|cx| {
        yard_i18n::register(cx, "app", "en", APP_EN).unwrap();
    });
    let app = TestApp::builder()
        .extension("avail", avail_init)
        .menus(test_menus)
        .settings(json!({}))
        .boot(cx);
    let handle: AnyWindowHandle = app.window().into();
    cx.simulate_window_resize(handle, size(px(800.), px(600.)));
    let mut visual = app.visual(cx);
    visual.update(|window, _| window.activate_window());
    draw(&mut visual);
    let handles = cx.read(|cx| {
        cx.global::<Mounted>()
            .0
            .get(&handle.window_id())
            .cloned()
            .expect("avail view mounted")
    });
    visual.update(|window, cx| handles.child.focus(window, cx));
    draw(&mut visual);
    (app, visual, handles)
}

fn draw(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    for _ in 0..2 {
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
    }
}

fn stack_items(visual: &VisualTestContext, stack: &Entity<UndoStack<Doc>>) -> Vec<String> {
    stack.read_with(visual, |stack, _| {
        items(stack).into_iter().map(str::to_owned).collect()
    })
}

fn assert_available(
    cx: &TestAppContext,
    visual: &mut VisualTestContext,
    expected_undo: bool,
    expected_redo: bool,
    context: &str,
) {
    let (win_undo, win_redo) = visual.update(|window, cx| {
        (
            window.is_action_available(&Undo, cx),
            window.is_action_available(&Redo, cx),
        )
    });
    let (app_undo, app_redo) =
        cx.update(|cx| (cx.is_action_available(&Undo), cx.is_action_available(&Redo)));
    assert_eq!(
        (win_undo, win_redo),
        (expected_undo, expected_redo),
        "window.is_action_available mismatch: {context}"
    );
    assert_eq!(
        (app_undo, app_redo),
        (expected_undo, expected_redo),
        "cx.is_action_available mismatch: {context}"
    );
}

#[gpui::test]
fn first_edit_through_stack_entity_makes_undo_available_and_dispatchable_immediately(
    cx: &mut TestAppContext,
) {
    let (_app, mut visual, handles) = boot(cx);
    assert_available(cx, &mut visual, false, false, "empty stack before edit");

    // Edit through the stack's entity only: no focus change, no other notify, no manual draw.
    cx.update(|cx| {
        handles.stack.update(cx, |stack, cx| {
            add(stack, "list.add_item", "alpha");
            stack.sync(cx);
            cx.notify();
        });
    });
    visual.run_until_parked();

    assert!(
        visual.update(|window, _| handles.child.is_focused(window)),
        "focus stayed inside the bound part"
    );
    assert_available(
        cx,
        &mut visual,
        true,
        false,
        "after first edit through stack entity only",
    );

    // Dispatch Undo through the native-menu path (`cx.dispatch_action`).
    cx.update(|cx| cx.dispatch_action(&Undo));
    visual.run_until_parked();
    assert!(
        stack_items(&visual, &handles.stack).is_empty(),
        "native-menu Undo undid the edit"
    );
}

#[gpui::test]
fn redoing_to_the_end_makes_redo_unavailable_immediately(cx: &mut TestAppContext) {
    let (_app, mut visual, handles) = boot(cx);

    // Set up a stack with one undone entry (Undo unavailable, Redo available).
    cx.update(|cx| {
        handles.stack.update(cx, |stack, cx| {
            add(stack, "list.add_item", "alpha");
            assert!(stack.undo());
            stack.sync(cx);
            cx.notify();
        });
    });
    draw(&mut visual);
    assert_available(cx, &mut visual, false, true, "before redoing to the end");

    // Redo through the stack's entity only (no focus change, no other notify, no manual draw).
    cx.update(|cx| {
        handles.stack.update(cx, |stack, cx| {
            assert!(stack.redo());
            stack.sync(cx);
            cx.notify();
        });
    });
    visual.run_until_parked();

    assert_eq!(stack_items(&visual, &handles.stack), ["alpha"]);
    assert_available(
        cx,
        &mut visual,
        true,
        false,
        "after redoing to the end via stack entity",
    );

    // Also check redoing to the end through the native-menu dispatch path itself.
    cx.update(|cx| cx.dispatch_action(&Undo));
    visual.run_until_parked();
    assert!(stack_items(&visual, &handles.stack).is_empty());
    assert_available(
        cx,
        &mut visual,
        false,
        true,
        "after undoing to the start via native menu",
    );

    cx.update(|cx| cx.dispatch_action(&Redo));
    visual.run_until_parked();
    assert_eq!(stack_items(&visual, &handles.stack), ["alpha"]);
    assert_available(
        cx,
        &mut visual,
        true,
        false,
        "after redoing to the end via native menu",
    );
}

#[gpui::test]
fn undoing_to_the_start_makes_undo_unavailable_immediately(cx: &mut TestAppContext) {
    let (_app, mut visual, handles) = boot(cx);

    cx.update(|cx| {
        handles.stack.update(cx, |stack, cx| {
            add(stack, "list.add_item", "alpha");
            stack.sync(cx);
            cx.notify();
        });
    });
    draw(&mut visual);
    assert_available(cx, &mut visual, true, false, "before undoing to the start");

    // Undo to the start through the stack's entity only.
    cx.update(|cx| {
        handles.stack.update(cx, |stack, cx| {
            assert!(stack.undo());
            stack.sync(cx);
            cx.notify();
        });
    });
    visual.run_until_parked();

    assert!(stack_items(&visual, &handles.stack).is_empty());
    assert_available(
        cx,
        &mut visual,
        false,
        true,
        "after undoing to the start via stack entity",
    );

    // Dispatching Redo from the native-menu path still works, and then Undo via native menu
    // again clears Undo availability immediately.
    cx.update(|cx| cx.dispatch_action(&Redo));
    visual.run_until_parked();
    assert_eq!(stack_items(&visual, &handles.stack), ["alpha"]);
    assert_available(cx, &mut visual, true, false, "after native-menu redo");

    cx.update(|cx| cx.dispatch_action(&Undo));
    visual.run_until_parked();
    assert!(stack_items(&visual, &handles.stack).is_empty());
    assert_available(
        cx,
        &mut visual,
        false,
        true,
        "after native-menu undo back to the start",
    );
}

#[gpui::test]
fn background_task_updating_stack_entity_updates_availability_immediately(cx: &mut TestAppContext) {
    let (_app, mut visual, handles) = boot(cx);
    assert_available(cx, &mut visual, false, false, "empty stack before task");

    let stack = handles.stack.clone();
    let background = cx.background_executor.clone();
    cx.spawn(async move |cx| {
        let item = background
            .spawn(async { "from-background".to_owned() })
            .await;
        cx.update(|cx| {
            stack.update(cx, |stack, cx| {
                add(stack, "list.add_item", &item);
                stack.sync(cx);
                cx.notify();
            });
        });
    })
    .detach();
    visual.run_until_parked();

    assert_eq!(stack_items(&visual, &handles.stack), ["from-background"]);
    assert_available(
        cx,
        &mut visual,
        true,
        false,
        "after background task edited stack entity",
    );

    cx.update(|cx| cx.dispatch_action(&Undo));
    visual.run_until_parked();
    assert!(
        stack_items(&visual, &handles.stack).is_empty(),
        "native-menu Undo undid the background edit"
    );
    assert_available(
        cx,
        &mut visual,
        false,
        true,
        "after undoing background edit",
    );
}

#[gpui::test]
fn button_click_inside_bound_part_makes_undo_available_immediately(cx: &mut TestAppContext) {
    let (_app, mut visual, handles) = boot(cx);
    assert_available(cx, &mut visual, false, false, "before button click");

    let at = visual
        .debug_bounds("avail-add-btn")
        .expect("add button drawn")
        .center();
    visual.simulate_click(at, Modifiers::default());
    visual.run_until_parked();

    assert_eq!(stack_items(&visual, &handles.stack), ["clicked"]);
    assert_available(cx, &mut visual, true, false, "right after button click");

    cx.update(|cx| cx.dispatch_action(&Undo));
    visual.run_until_parked();
    assert!(stack_items(&visual, &handles.stack).is_empty());
}

#[gpui::test]
fn card_scroll_bound_stack_updates_availability_right_after_click_and_redo_to_end(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        yard_i18n::register(cx, "app", "en", APP_EN).unwrap();
    });

    struct TourLike {
        scope: FocusHandle,
        list_focus: FocusHandle,
        stack: Entity<UndoStack<Doc>>,
        _binding: Subscription,
    }

    impl Render for TourLike {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let count = self.stack.read(cx).state().items.len();
            let view = cx.weak_entity();
            div()
                .id("tour-like-scope")
                .track_focus(&self.scope)
                .child(CardScroll::reveal_group(
                    div()
                        .child(CardScroll::focus_target(
                            div().debug_selector(|| "tour-like-add".into()).child(
                                Button::new("tour-like-add-btn", "Add Item").on_click(
                                    move |window, cx| {
                                        let _ = view.update(cx, |this, cx| {
                                            if !this.scope.contains_focused(window, cx) {
                                                window.focus(&this.list_focus, cx);
                                            }
                                            this.stack.update(cx, |stack, cx| {
                                                add(stack, "list.add_item", "sample");
                                                stack.sync(cx);
                                                cx.notify();
                                            });
                                        });
                                    },
                                ),
                            ),
                        ))
                        .child(CardScroll::focus_target(
                            div()
                                .id("tour-like-list")
                                .track_focus(&self.list_focus)
                                .h(px(24.))
                                .w(px(120.))
                                .child(format!("{count} items")),
                        )),
                ))
        }
    }

    let app = TestApp::builder()
        .extension("tourlike", |cx, ext| {
            let owner = ext.clone();
            ext.register(cx, "tourlike.card", &[], move |_, _, window, cx| {
                let card = cx.new(|cx| {
                    let stack = cx.new(|_| UndoStack::new("tour", Doc::default()));
                    cx.observe(&stack, |_, _, cx| cx.notify()).detach();
                    let scope = cx.focus_handle();
                    let binding = owner.bind_undo_target(window, cx, &scope, &stack);
                    let list_focus = cx.focus_handle().tab_stop(true);
                    cx.default_global::<Mounted>().0.insert(
                        window.window_handle().window_id(),
                        Handles {
                            child: list_focus.clone(),
                            stack: stack.clone(),
                        },
                    );
                    TourLike {
                        scope,
                        list_focus,
                        stack,
                        _binding: binding,
                    }
                });
                cx.new(|_| CardScroll::new(card)).into()
            });
            ext.place_root(cx, "tourlike-root", "tourlike.card");
        })
        .menus(test_menus)
        .settings(json!({}))
        .boot(cx);

    let handle: AnyWindowHandle = app.window().into();
    cx.simulate_window_resize(handle, size(px(800.), px(600.)));
    let mut visual = app.visual(cx);
    visual.update(|window, _| window.activate_window());
    draw(&mut visual);
    let handles = cx.read(|cx| {
        cx.global::<Mounted>()
            .0
            .get(&handle.window_id())
            .cloned()
            .expect("tourlike mounted")
    });

    // Focus is initially on Shell (outside scope), just like opening examples/undo_stack_tour.
    assert_available(cx, &mut visual, false, false, "initial tour-like state");

    // First click moves focus into list_focus and adds an item; no manual draw afterwards.
    let at = visual
        .debug_bounds("tour-like-add")
        .expect("tour-like-add drawn")
        .center();
    visual.simulate_click(at, Modifiers::default());
    visual.run_until_parked();

    assert_eq!(stack_items(&visual, &handles.stack), ["sample"]);
    assert_available(cx, &mut visual, true, false, "right after first tour click");

    // Undo to the start via native menu path -> Undo becomes unavailable, Redo available.
    cx.update(|cx| cx.dispatch_action(&Undo));
    visual.run_until_parked();
    assert!(stack_items(&visual, &handles.stack).is_empty());
    assert_available(cx, &mut visual, false, true, "after native-menu undo");

    // Redo to the end via native menu path -> Redo becomes unavailable, Undo available.
    cx.update(|cx| cx.dispatch_action(&Redo));
    visual.run_until_parked();
    assert_eq!(stack_items(&visual, &handles.stack), ["sample"]);
    assert_available(
        cx,
        &mut visual,
        true,
        false,
        "after native-menu redo to the end",
    );
}

#[gpui::test]
fn visual_update_editing_stack_entity_updates_availability_immediately(cx: &mut TestAppContext) {
    let (_app, mut visual, handles) = boot(cx);
    assert_available(cx, &mut visual, false, false, "before visual update");

    visual.update(|_, cx| {
        handles.stack.update(cx, |stack, cx| {
            add(stack, "list.add_item", "via-visual");
            stack.sync(cx);
            cx.notify();
        });
    });
    visual.run_until_parked();

    assert_eq!(stack_items(&visual, &handles.stack), ["via-visual"]);
    assert_available(cx, &mut visual, true, false, "after visual update");
}
