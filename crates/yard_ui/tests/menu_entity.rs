#[allow(dead_code)]
#[path = "support/spellcheck_menu.rs"]
mod spellcheck_support;
#[allow(dead_code)]
#[path = "support/menu.rs"]
mod support;

use gpui::{
    AppContext, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, Modifiers, ParentElement, Pixels, Render, StyleRefinement,
    Styled, TestAppContext, VisualTestContext, Window,
    accesskit::{HasPopup, NodeId, Role},
    div, point, px, size,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};
use support::Fixture;
use yard_ui::{Dropdown, Menu, ModalHideReason, ModalLayer, ModalView, Popover, TextInput};

struct CachedChild {
    renders: Rc<Cell<usize>>,
}

impl Render for CachedChild {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.renders.set(self.renders.get() + 1);
        div().size_full().child("Unrelated")
    }
}

fn draw_pending(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    visual.update(|window, cx| window.draw(cx).clear(cx));
    visual.run_until_parked();
}

fn selected_label(visual: &mut VisualTestContext, submenu: bool) -> Option<String> {
    let (_, root, rows) = visual.update(|window, cx| {
        if submenu {
            Menu::submenu_a11y_nodes(window, cx)
        } else {
            Menu::a11y_nodes(window, cx)
        }
        .expect("expected open menu")
    });
    let active = root.active_descendant()?;
    rows.iter()
        .find(|(id, _)| *id == active)
        .and_then(|(_, node)| node.label().map(str::to_owned))
}

fn send_key(visual: &mut VisualTestContext, key: &str, draw: impl FnOnce(&mut VisualTestContext)) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = gpui::Keystroke::parse_with_os(key, os)
        .unwrap()
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(gpui::KeyUpEvent { keystroke });
    draw(visual);
}

fn row_is_highlighted_visually(
    visual: &mut VisualTestContext,
    at: gpui::Point<Pixels>,
    allow_hover: bool,
) -> bool {
    visual.update(|window, cx| {
        use theme::ActiveTheme;
        let colors = cx.theme().colors();
        let selected = colors.ghost_element_selected.into();
        let hover = colors.ghost_element_hover.into();
        let scale = window.scale_factor();
        window.painted_quads().iter().any(|quad| {
            (quad.background == selected || (allow_hover && quad.background == hover))
                && quad
                    .bounds
                    .map(|pixel| px(pixel.as_f32() / scale))
                    .contains(&at)
        })
    })
}

fn open_cached_host(cx: &mut TestAppContext) -> (Fixture, Rc<Cell<usize>>) {
    let renders = Rc::new(Cell::new(0));
    let child_renders = renders.clone();
    let child_slot: Rc<RefCell<Option<Entity<CachedChild>>>> = Rc::default();
    let slot = child_slot.clone();
    let fixture = Fixture::open(cx, move |_, _, cx| {
        let child = slot
            .borrow_mut()
            .get_or_insert_with(|| {
                cx.new(|_| CachedChild {
                    renders: child_renders.clone(),
                })
            })
            .clone();
        let mut style = StyleRefinement::default();
        style.size.width = Some(px(120.).into());
        style.size.height = Some(px(40.).into());
        div()
            .absolute()
            .bottom(px(12.))
            .right(px(12.))
            .child(child.cached(style))
            .into_any_element()
    });
    (fixture, renders)
}

#[gpui::test]
fn moving_in_menu_redraws_only_the_menu(cx: &mut TestAppContext) {
    let (mut fixture, renders) = open_cached_host(cx);
    fixture.visual.update(|window, cx| {
        Menu::new("cached-menu")
            .entry("Alpha", |_, _| {})
            .entry("Beta", |_, _| {})
            .entry("Gamma", |_, _| {})
            .open(window, cx, point(px(20.), px(20.)));
    });
    draw_pending(&mut fixture.visual);

    let row0 = fixture.bounds("menu-row-0").center();
    let row1 = fixture.bounds("menu-row-1").center();
    let row2 = fixture.bounds("menu-row-2").center();

    // GPUI refreshes the window once when input switches between mouse and
    // keyboard (`last_input_modality`), so both redraw tests take `before`
    // after the first move of each kind and check the following moves.
    fixture
        .visual
        .simulate_mouse_move(row0, None, Modifiers::default());
    draw_pending(&mut fixture.visual);
    assert_eq!(
        selected_label(&mut fixture.visual, false).as_deref(),
        Some("Alpha")
    );
    assert!(row_is_highlighted_visually(&mut fixture.visual, row0, true));
    let before = renders.get();

    for (point, expected) in [(row1, "Beta"), (row2, "Gamma")] {
        fixture
            .visual
            .simulate_mouse_move(point, None, Modifiers::default());
        draw_pending(&mut fixture.visual);
        assert_eq!(
            selected_label(&mut fixture.visual, false).as_deref(),
            Some(expected)
        );
        assert!(row_is_highlighted_visually(
            &mut fixture.visual,
            point,
            true
        ));
        assert_eq!(
            renders.get(),
            before,
            "hovering {expected} redrew the unrelated cached view"
        );
    }

    send_key(&mut fixture.visual, "down", draw_pending);
    assert_eq!(
        selected_label(&mut fixture.visual, false).as_deref(),
        Some("Alpha")
    );
    assert!(row_is_highlighted_visually(
        &mut fixture.visual,
        row0,
        false
    ));
    let before = renders.get();

    for (key, point, expected, allow_hover) in
        [("up", row2, "Gamma", true), ("up", row1, "Beta", false)]
    {
        send_key(&mut fixture.visual, key, draw_pending);
        assert_eq!(
            selected_label(&mut fixture.visual, false).as_deref(),
            Some(expected)
        );
        assert!(row_is_highlighted_visually(
            &mut fixture.visual,
            point,
            allow_hover
        ));
        assert_eq!(
            renders.get(),
            before,
            "{key} key redrew the unrelated cached view"
        );
    }
}

#[gpui::test]
fn moving_in_submenu_redraws_only_the_menu(cx: &mut TestAppContext) {
    let (mut fixture, renders) = open_cached_host(cx);
    fixture.visual.update(|window, cx| {
        Menu::new("cached-submenu")
            .submenu("More", |menu| {
                menu.entry("One", |_, _| {})
                    .entry("Two", |_, _| {})
                    .entry("Three", |_, _| {})
            })
            .open(window, cx, point(px(20.), px(20.)));
    });
    draw_pending(&mut fixture.visual);
    fixture.key("down");
    fixture.key("right");

    let submenu = fixture.bounds("menu-submenu");
    let row_height = submenu.size.height / 3.;
    let row0 = point(submenu.center().x, submenu.top() + row_height * 0.5);
    let row1 = point(submenu.center().x, submenu.top() + row_height * 1.5);
    let row2 = point(submenu.center().x, submenu.top() + row_height * 2.5);

    fixture
        .visual
        .simulate_mouse_move(row1, None, Modifiers::default());
    draw_pending(&mut fixture.visual);
    assert_eq!(
        selected_label(&mut fixture.visual, true).as_deref(),
        Some("Two")
    );
    assert!(row_is_highlighted_visually(&mut fixture.visual, row1, true));
    let before = renders.get();

    for (point, expected) in [(row2, "Three"), (row0, "One")] {
        fixture
            .visual
            .simulate_mouse_move(point, None, Modifiers::default());
        draw_pending(&mut fixture.visual);
        assert_eq!(
            selected_label(&mut fixture.visual, true).as_deref(),
            Some(expected)
        );
        assert!(row_is_highlighted_visually(
            &mut fixture.visual,
            point,
            true
        ));
        assert_eq!(
            renders.get(),
            before,
            "hovering submenu row {expected} redrew the unrelated cached view"
        );
    }

    send_key(&mut fixture.visual, "down", draw_pending);
    assert_eq!(
        selected_label(&mut fixture.visual, true).as_deref(),
        Some("Two")
    );
    assert!(row_is_highlighted_visually(
        &mut fixture.visual,
        row1,
        false
    ));
    let before = renders.get();

    for (key, point, expected, allow_hover) in
        [("up", row0, "One", true), ("up", row2, "Three", false)]
    {
        send_key(&mut fixture.visual, key, draw_pending);
        assert_eq!(
            selected_label(&mut fixture.visual, true).as_deref(),
            Some(expected)
        );
        assert!(row_is_highlighted_visually(
            &mut fixture.visual,
            point,
            allow_hover
        ));
        assert_eq!(
            renders.get(),
            before,
            "{key} key in submenu redrew the unrelated cached view"
        );
    }
}

#[gpui::test]
fn hover_delay_cancels_on_leave_restarts_on_reenter_and_ignores_keys_and_close(
    cx: &mut TestAppContext,
) {
    let mut fixture = Fixture::open(cx, |_, _, _| div().into_any_element());
    let open = |fixture: &mut Fixture| {
        fixture.visual.update(|window, cx| {
            Menu::new("hover-delay")
                .submenu("More", |menu| menu.entry("Child", |_, _| {}))
                .entry("After", |_, _| {})
                .open(window, cx, point(px(20.), px(20.)));
        });
        fixture.draw();
    };
    let move_to = |fixture: &mut Fixture, at: gpui::Point<Pixels>| {
        fixture
            .visual
            .simulate_mouse_move(at, None, Modifiers::default());
        fixture.draw();
    };

    // Leave before 150 ms.
    open(&mut fixture);
    let sub_row = fixture.bounds("menu-row-0").center();
    let blank = point(px(400.), px(230.));
    move_to(&mut fixture, sub_row);
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    move_to(&mut fixture, blank);
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    fixture.draw();
    assert!(fixture.visual.debug_bounds("menu-submenu").is_none());

    // Enter, leave, enter again: opens once, 150 ms after the last entry.
    move_to(&mut fixture, sub_row);
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    move_to(&mut fixture, blank);
    cx.dispatcher.advance_clock(Duration::from_millis(50));
    move_to(&mut fixture, sub_row);
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    fixture.draw();
    assert!(
        fixture.visual.debug_bounds("menu-submenu").is_none(),
        "submenu opened before 150 ms from the second entry"
    );
    cx.dispatcher.advance_clock(Duration::from_millis(55));
    fixture.draw();
    fixture.bounds("menu-submenu");
    fixture.key("escape");
    fixture.key("escape");

    // Enter and press a key.
    open(&mut fixture);
    move_to(&mut fixture, sub_row);
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    fixture.key("down");
    assert_eq!(
        selected_label(&mut fixture.visual, false).as_deref(),
        Some("After")
    );
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    fixture.draw();
    assert!(fixture.visual.debug_bounds("menu-submenu").is_none());
    assert_eq!(
        selected_label(&mut fixture.visual, false).as_deref(),
        Some("After")
    );

    // Enter and close the menu.
    move_to(&mut fixture, sub_row);
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    fixture.key("escape");
    assert!(fixture.visual.debug_bounds("menu-surface").is_none());
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    fixture.draw();
    assert!(fixture.visual.debug_bounds("menu-surface").is_none());
    assert!(fixture.visual.debug_bounds("menu-submenu").is_none());
}

#[gpui::test]
fn hover_delay_cancelled_when_first_row_replaced_by_late_rows(cx: &mut TestAppContext) {
    use spellcheck_support::*;

    let backend = memory(&["en-US"]);
    backend.set_preferred_languages(&["en-US"]);
    backend.misspell("en-US", "speling", &["spelling", "spilling"]);
    let mut h = MenuHarness::open(cx, backend.clone(), |window, cx| {
        TextInput::new(window, cx)
            .spellcheck(language("en-US"))
            .extend_context_menu(|menu, _, _| {
                menu.submenu("More", |menu| menu.entry("Inner", |_, _| {}))
            })
    });
    h.focus_editor();
    wait_for_input_ready(&mut h, "en-US");
    h.update(|input, _, cx| input.set_text("speling", cx));
    advance_for_check(&mut h.view);
    wait_until_visual(&mut h.view, "underline", |view| {
        wavy_underlines(view).len() == 1
    });

    let pause = backend.pause_worker();
    h.open_via_keyboard();
    let before = h.menu_items();
    let more = before
        .iter()
        .find(|row| row.label == "More")
        .expect("More submenu row while loading");
    let more_point = h
        .view
        .debug_bounds(MENU_ROW_SELECTORS[more.index])
        .expect("More row bounds")
        .center();
    h.view
        .simulate_mouse_move(more_point, None, Modifiers::default());
    h.draw();
    cx.dispatcher.advance_clock(Duration::from_millis(100));

    // Late rows replace row 0 before the 150 ms hover timer completes.
    drop(pause);
    h.wait_for_menu_items("loaded suggestions", |items| {
        items.first().is_some_and(|row| row.label == "spelling")
    });
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    h.draw();

    assert!(
        h.view.debug_bounds("menu-submenu").is_none(),
        "stale hover timer opened submenu after first row was replaced"
    );
}

#[gpui::test]
fn pointer_crossing_other_rows_toward_open_submenu_keeps_it_open_and_click_runs_once(
    cx: &mut TestAppContext,
) {
    let hits = Rc::new(Cell::new(0u32));
    let child_hits = hits.clone();
    let mut fixture = Fixture::open(cx, |_, _, _| div().into_any_element());
    fixture.visual.update(|window, cx| {
        Menu::new("cross-rows")
            .entry("Top", |_, _| {})
            .submenu("More", move |menu| {
                menu.entry("First", |_, _| {}).entry("Second", move |_, _| {
                    child_hits.set(child_hits.get() + 1);
                })
            })
            .entry("Below one", |_, _| {})
            .entry("Below two", |_, _| {})
            .open(window, cx, point(px(16.), px(20.)));
    });
    fixture.draw();

    fixture.hover("menu-row-1");
    cx.dispatcher.advance_clock(Duration::from_millis(160));
    fixture.draw();
    let child = fixture.bounds("menu-submenu");
    let second = point(child.center().x, child.top() + child.size.height * 0.75);

    for at in [
        fixture.bounds("menu-row-2").center(),
        fixture.bounds("menu-row-3").center(),
        second,
    ] {
        fixture
            .visual
            .simulate_mouse_move(at, None, Modifiers::default());
        fixture.draw();
    }
    cx.dispatcher.advance_clock(Duration::from_millis(160));
    fixture.draw();
    fixture.bounds("menu-submenu");
    fixture.visual.simulate_click(second, Modifiers::default());
    fixture.draw();
    assert_eq!(hits.get(), 1);
    assert!(fixture.visual.debug_bounds("menu-surface").is_none());
}

#[gpui::test]
fn submenu_keys_route_access_keys_and_tab_and_restore_parent_selection(cx: &mut TestAppContext) {
    let hits = Rc::new(RefCell::new(Vec::<&'static str>::new()));
    let mut fixture = Fixture::open(cx, |host, _, _| {
        div()
            .id("origin-target")
            .track_focus(&host.target)
            .w(px(60.))
            .h(px(24.))
            .child("Origin")
            .into_any_element()
    });
    let origin = fixture.focused();
    assert!(origin.is_some());
    let open = |fixture: &mut Fixture, hits: &Rc<RefCell<Vec<&'static str>>>| {
        let parent_hit = hits.clone();
        let child_hit = hits.clone();
        fixture.visual.update(|window, cx| {
            Menu::new("submenu-routing")
                .entry("&Main", move |_, _| parent_hit.borrow_mut().push("main"))
                .submenu("&Share", move |menu| {
                    menu.entry("&Mail", move |_, _| child_hit.borrow_mut().push("mail"))
                        .entry("&Note", |_, _| {})
                })
                .with_access_keys()
                .open(window, cx, point(px(20.), px(20.)));
        });
        fixture.draw();
    };

    open(&mut fixture, &hits);
    assert_eq!(
        selected_label(&mut fixture.visual, false).as_deref(),
        Some("Main")
    );
    fixture.key("down");
    assert_eq!(
        selected_label(&mut fixture.visual, false).as_deref(),
        Some("Share")
    );
    fixture.key("right");
    fixture.bounds("menu-submenu");

    // 'm' belongs to both levels; with the submenu open it runs the submenu item.
    fixture.key("m");
    assert!(fixture.visual.debug_bounds("menu-surface").is_none());
    assert_eq!(*hits.borrow(), ["mail"]);

    // Left returns to the parent with Share selected; Tab inside submenu closes all.
    open(&mut fixture, &hits);
    fixture.key("end");
    fixture.key("right");
    fixture.bounds("menu-submenu");
    fixture.key("left");
    assert!(fixture.visual.debug_bounds("menu-submenu").is_none());
    assert_eq!(
        selected_label(&mut fixture.visual, false).as_deref(),
        Some("Share")
    );

    fixture.key("right");
    fixture.bounds("menu-submenu");
    fixture.key("tab");
    assert!(fixture.visual.debug_bounds("menu-submenu").is_none());
    assert!(fixture.visual.debug_bounds("menu-surface").is_none());
    assert_eq!(fixture.focused(), origin);
}

struct TestDialog(FocusHandle);
impl EventEmitter<DismissEvent> for TestDialog {}
impl Focusable for TestDialog {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.0.clone()
    }
}
impl ModalView for TestDialog {}
impl Render for TestDialog {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("menu-dialog")
            .debug_selector(|| "menu-dialog".into())
            .track_focus(&self.0)
            .w(px(180.))
            .h(px(80.))
            .child("Dialog")
    }
}

#[gpui::test]
fn menu_action_opening_another_menu_or_dialog_closes_first_and_focuses_second(
    cx: &mut TestAppContext,
) {
    let dialog_focus: Rc<RefCell<Option<FocusHandle>>> = Rc::default();
    let captured_dialog = dialog_focus.clone();
    let modal_slot: Rc<RefCell<Option<Entity<ModalLayer>>>> = Rc::default();
    let slot = modal_slot.clone();
    let second_hits = Rc::new(Cell::new(0u32));
    let runs = second_hits.clone();

    let mut fixture = Fixture::open(cx, move |_, _, cx| {
        let layer = slot
            .borrow_mut()
            .get_or_insert_with(|| cx.new(|_| ModalLayer::new()))
            .clone();
        div().size_full().child(layer).into_any_element()
    });
    let modal_layer = modal_slot.borrow().clone().unwrap();

    // Action opening a second menu.
    fixture.visual.update(|window, cx| {
        Menu::new("first-menu")
            .entry("Open second", move |window, cx| {
                let runs = runs.clone();
                Menu::new("second-menu")
                    .entry("Second only", move |_, _| runs.set(runs.get() + 1))
                    .open(window, cx, point(px(60.), px(60.)));
            })
            .open(window, cx, point(px(20.), px(20.)));
    });
    fixture.draw();
    fixture.key("down");
    fixture.key("enter");
    assert_eq!(
        selected_label(&mut fixture.visual, false).as_deref(),
        Some("Second only")
    );
    fixture.key("enter");
    assert_eq!(second_hits.get(), 1);
    assert!(fixture.visual.debug_bounds("menu-surface").is_none());

    // Action opening a dialog.
    fixture.visual.update(|window, cx| {
        Menu::new("opens-dialog")
            .entry("Show dialog", move |window, cx| {
                let captured = captured_dialog.clone();
                modal_layer.update(cx, |layer, cx| {
                    layer.toggle_modal::<TestDialog, _>(window, cx, move |_, cx| {
                        let handle = cx.focus_handle();
                        *captured.borrow_mut() = Some(handle.clone());
                        TestDialog(handle)
                    });
                });
            })
            .open(window, cx, point(px(20.), px(20.)));
    });
    fixture.draw();
    fixture.key("down");
    fixture.key("enter");
    assert!(fixture.visual.debug_bounds("menu-surface").is_none());
    fixture.bounds("menu-dialog");
    assert_eq!(fixture.focused(), dialog_focus.borrow().clone());

    fixture.visual.update(|window, cx| {
        modal_slot
            .borrow()
            .as_ref()
            .unwrap()
            .update(cx, |layer, cx| {
                layer.hide_modal(ModalHideReason::DismissEvent, window, cx);
            });
    });
    fixture.draw();
}

struct InputPopoverCard(FocusHandle, Entity<TextInput>);
impl EventEmitter<DismissEvent> for InputPopoverCard {}
impl Focusable for InputPopoverCard {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.0.clone()
    }
}
impl Render for InputPopoverCard {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("input-popover-card")
            .debug_selector(|| "input-popover-card".into())
            .track_focus(&self.0)
            .w(px(180.))
            .h(px(60.))
            .child(self.1.clone())
    }
}

#[gpui::test]
fn removing_popover_trigger_while_menu_is_open_above_it_closes_without_dead_focus(
    cx: &mut TestAppContext,
) {
    cx.update(yard_ui::register_text_menu_provider);
    let show = Rc::new(Cell::new(true));
    let show_in_render = show.clone();
    let input_slot: Rc<RefCell<Option<Entity<TextInput>>>> = Rc::default();
    let slot = input_slot.clone();
    let mut fixture = Fixture::open(cx, move |_, _, _| {
        let slot = slot.clone();
        div()
            .size_full()
            .children(show_in_render.get().then(|| {
                div()
                    .debug_selector(|| "removable-trigger".into())
                    .child(Popover::new(
                        "removable-popover",
                        yard_ui::Button::new("removable-button", "Open"),
                        move |window, cx| {
                            let input = cx.new(|cx| TextInput::new(window, cx));
                            *slot.borrow_mut() = Some(input.clone());
                            cx.new(|cx| InputPopoverCard(cx.focus_handle(), input))
                        },
                    ))
            }))
            .into_any_element()
    });
    let root = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.root.clone());
    fixture.click("removable-trigger");
    fixture.bounds("input-popover-card");
    let input_focus = input_slot
        .borrow()
        .as_ref()
        .unwrap()
        .read_with(&fixture.visual, |input, cx| input.focus_handle(cx));
    fixture.focus(&input_focus);
    fixture.key("shift-f10");
    fixture.bounds("menu-surface");
    fixture.bounds("input-popover-card");

    show.set(false);
    fixture.draw();
    assert!(fixture.visual.debug_bounds("removable-trigger").is_none());
    assert!(fixture.visual.debug_bounds("input-popover-card").is_none());
    assert!(fixture.visual.debug_bounds("menu-surface").is_none());
    if let Some(after) = fixture.focused() {
        assert_ne!(after, input_focus);
        assert!(
            fixture
                .visual
                .update(|window, _| root.contains(&after, window))
        );
    }
}

#[gpui::test]
fn two_windows_with_open_menus_stay_independent(cx: &mut TestAppContext) {
    let mut first = Fixture::open(cx, |_, _, _| div().into_any_element());
    let mut second = Fixture::open(cx, |_, _, _| div().into_any_element());

    for (fixture, prefix) in [(&mut first, "First"), (&mut second, "Second")] {
        fixture.visual.update(|window, cx| {
            Menu::new("win-menu")
                .entry(format!("{prefix} A"), |_, _| {})
                .entry(format!("{prefix} B"), |_, _| {})
                .entry(format!("{prefix} C"), |_, _| {})
                .open(window, cx, point(px(20.), px(20.)));
        });
        fixture.draw();
    }

    first.key("down");
    assert_eq!(
        selected_label(&mut first.visual, false).as_deref(),
        Some("First B")
    );
    assert_eq!(
        selected_label(&mut second.visual, false).as_deref(),
        Some("Second A")
    );

    first.hover("menu-row-2");
    assert_eq!(
        selected_label(&mut first.visual, false).as_deref(),
        Some("First C")
    );
    assert_eq!(
        selected_label(&mut second.visual, false).as_deref(),
        Some("Second A")
    );

    second.key("down");
    assert_eq!(
        selected_label(&mut second.visual, false).as_deref(),
        Some("Second B")
    );

    first.key("escape");
    assert!(first.visual.debug_bounds("menu-surface").is_none());
    second.bounds("menu-surface");
    assert_eq!(
        selected_label(&mut second.visual, false).as_deref(),
        Some("Second B")
    );
}

struct StandaloneDropdown {
    chosen: Rc<Cell<Option<usize>>>,
}

impl Render for StandaloneDropdown {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let chosen = self.chosen.clone();
        div().size_full().p(px(20.)).child(
            Dropdown::new(
                "standalone-choice",
                "Choice",
                vec!["One".into(), "Two".into(), "Three".into()],
                Some(0),
            )
            .on_select(move |index, _, _| chosen.set(Some(index))),
        )
    }
}

#[gpui::test]
fn standalone_dropdown_without_shell_root_opens_moves_and_closes(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let chosen = Rc::new(Cell::new(None));
    let chosen_for_view = chosen.clone();
    let window = cx.open_window(size(px(400.), px(280.)), move |_, _| StandaloneDropdown {
        chosen: chosen_for_view,
    });
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let step = |visual: &mut VisualTestContext| {
        visual.run_until_parked();
        visual.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
    };
    step(&mut visual);
    let trigger = visual.debug_bounds("standalone-choice").unwrap();
    visual.simulate_click(trigger.center(), Modifiers::default());
    step(&mut visual);
    step(&mut visual);
    assert!(visual.debug_bounds("MENU_ITEM-One").is_some());
    assert_eq!(selected_label(&mut visual, false).as_deref(), Some("One"));

    send_key(&mut visual, "down", step);
    assert_eq!(selected_label(&mut visual, false).as_deref(), Some("Two"));
    send_key(&mut visual, "enter", step);
    assert_eq!(chosen.get(), Some(1));
    assert!(visual.debug_bounds("MENU_ITEM-One").is_none());

    visual.simulate_click(trigger.center(), Modifiers::default());
    step(&mut visual);
    step(&mut visual);
    assert!(visual.debug_bounds("MENU_ITEM-Two").is_some());
    send_key(&mut visual, "escape", step);
    assert!(visual.debug_bounds("MENU_ITEM-Two").is_none());
}

#[allow(dead_code)]
#[path = "support/text_input_state_platform.rs"]
mod a11y_platform;

#[test]
fn submenu_accessibility_tree_and_expand_collapse_actions() {
    use gpui::{
        AnyWindowHandle, Bounds, Point, WindowBounds, WindowOptions,
        accesskit::{Action as A11yAction, TreeUpdate},
    };

    struct HostView(FocusHandle);
    impl Render for HostView {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .track_focus(&self.0)
                .child(yard_ui::render_menu_overlay(&self.0, window, cx))
        }
    }

    fn find_row(tree: &TreeUpdate, label: &str) -> (NodeId, gpui::accesskit::Node) {
        tree.nodes
            .iter()
            .find(|(_, node)| node.label() == Some(label))
            .map(|(id, node)| (*id, node.clone()))
            .unwrap_or_else(|| panic!("missing node {label:?} in {:?}", tree.nodes))
    }

    fn menus(tree: &TreeUpdate) -> Vec<&gpui::accesskit::Node> {
        tree.nodes
            .iter()
            .filter(|(_, node)| node.role() == Role::Menu)
            .map(|(_, node)| node)
            .collect()
    }

    fn node_label(tree: &TreeUpdate, id: NodeId) -> Option<&str> {
        tree.nodes
            .iter()
            .find(|(node_id, _)| *node_id == id)
            .and_then(|(_, node)| node.label())
    }

    a11y_platform::run_with_text_input_probe(
        |cx| {
            yard_settings::init(cx);
            yard_i18n::init(cx);
            yard_ui::init(cx);
        },
        |probe, cx| async move {
            let open = cx.update(|cx| {
                cx.open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            Point::default(),
                            size(px(430.), px(260.)),
                        ))),
                        ..Default::default()
                    },
                    |_, cx| cx.new(|cx| HostView(cx.focus_handle())),
                )
            });
            let handle = AnyWindowHandle::from(open.await.unwrap());
            probe.activate_a11y();

            let draw = async |handle: AnyWindowHandle| {
                for _ in 0..3 {
                    cx.update(|cx| {
                        handle
                            .update(cx, |_, window, cx| {
                                window.simulate_next_frame(cx);
                                window.refresh();
                                window.draw(cx).clear(cx);
                            })
                            .unwrap();
                    });
                    probe.settle(&cx).await;
                }
            };

            cx.update(|cx| {
                handle
                    .update(cx, |_, window, cx| {
                        Menu::new("a11y-submenu")
                            .entry("Rename", |_, _| {})
                            .submenu("Share", |menu| {
                                menu.entry("Mail", |_, _| {}).entry("Link", |_, _| {})
                            })
                            .open(window, cx, point(px(20.), px(20.)));
                    })
                    .unwrap();
            });
            draw(handle).await;

            let initial = probe.a11y_tree();
            assert_eq!(menus(&initial).len(), 1, "expected 1 menu before expand");
            let (share_id, share) = find_row(&initial, "Share");
            assert_eq!(share.has_popup(), Some(HasPopup::Menu));
            assert_eq!(share.is_expanded(), Some(false));

            // Expand via accessibility action.
            probe.a11y_action(A11yAction::Expand, share_id);
            probe.settle(&cx).await;
            draw(handle).await;
            let expanded = probe.a11y_tree();
            let open_menus = menus(&expanded);
            assert_eq!(open_menus.len(), 2, "expected 2 menus when expanded");
            let (share_open_id, share_open) = find_row(&expanded, "Share");
            assert_eq!(share_open.is_expanded(), Some(true));
            let active_labels: Vec<_> = open_menus
                .iter()
                .map(|menu| {
                    menu.active_descendant()
                        .and_then(|id| node_label(&expanded, id))
                })
                .collect();
            assert!(
                active_labels.contains(&Some("Share")) && active_labels.contains(&Some("Mail")),
                "unexpected active descendants: {active_labels:?}"
            );
            let _ = find_row(&expanded, "Mail");
            let _ = find_row(&expanded, "Link");

            // Collapse via accessibility action.
            probe.a11y_action(A11yAction::Collapse, share_open_id);
            probe.settle(&cx).await;
            draw(handle).await;
            let collapsed = probe.a11y_tree();
            assert_eq!(menus(&collapsed).len(), 1, "expected 1 menu after collapse");
            let (_, share_closed) = find_row(&collapsed, "Share");
            assert_eq!(share_closed.is_expanded(), Some(false));
            let parent_active = menus(&collapsed)[0]
                .active_descendant()
                .and_then(|id| node_label(&collapsed, id));
            assert_eq!(parent_active, Some("Share"));
        },
    );
}

#[gpui::test]
fn key_in_submenu_stops_parent_hover_delay(cx: &mut TestAppContext) {
    let hits = Rc::new(RefCell::new(Vec::<&'static str>::new()));
    let first_hits = hits.clone();
    let second_hits = hits.clone();
    let after_hits = hits.clone();
    let mut fixture = Fixture::open_sized(cx, size(px(640.), px(260.)), |_, _, _| {
        div().into_any_element()
    });
    fixture.visual.update(|window, cx| {
        Menu::new("submenu-key-cancels-parent-hover")
            .submenu("More", move |menu| {
                menu.entry("First", move |_, _| first_hits.borrow_mut().push("first"))
                    .entry("Second", move |_, _| {
                        second_hits.borrow_mut().push("second")
                    })
            })
            .entry("After", move |_, _| after_hits.borrow_mut().push("after"))
            .open(window, cx, point(px(20.), px(20.)));
    });
    fixture.draw();

    // Capture the parent row before the submenu renders its own `menu-row-1`.
    let after_row = fixture.bounds("menu-row-1").center();
    fixture.key("right");
    let sub_bounds = fixture.bounds("menu-submenu");
    assert!(
        !sub_bounds.contains(&after_row),
        "precondition: submenu {sub_bounds:?} must not cover parent row {after_row:?}"
    );

    fixture
        .visual
        .simulate_mouse_move(after_row, None, Modifiers::default());
    fixture.draw();
    assert_eq!(
        selected_label(&mut fixture.visual, false).as_deref(),
        Some("After"),
        "precondition: hovering After must select it in the parent menu"
    );
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    fixture.key("down");
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    fixture.draw();

    fixture.bounds("menu-submenu");
    assert_eq!(
        selected_label(&mut fixture.visual, true).as_deref(),
        Some("Second")
    );
    fixture.key("enter");
    assert_eq!(*hits.borrow(), ["second"]);
    assert!(fixture.visual.debug_bounds("menu-surface").is_none());
}

#[gpui::test]
fn click_on_row_with_open_submenu_keeps_keyboard_in_submenu(cx: &mut TestAppContext) {
    let hits = Rc::new(RefCell::new(Vec::<&'static str>::new()));
    let first_hits = hits.clone();
    let second_hits = hits.clone();
    let after_hits = hits.clone();
    let mut fixture = Fixture::open_sized(cx, size(px(640.), px(260.)), |_, _, _| {
        div().into_any_element()
    });
    fixture.visual.update(|window, cx| {
        Menu::new("click-open-submenu-row")
            .submenu("More", move |menu| {
                menu.entry("First", move |_, _| first_hits.borrow_mut().push("first"))
                    .entry("Second", move |_, _| {
                        second_hits.borrow_mut().push("second")
                    })
            })
            .entry("After", move |_, _| after_hits.borrow_mut().push("after"))
            .open(window, cx, point(px(20.), px(20.)));
    });
    fixture.draw();

    // Capture the parent row before the submenu renders its own `menu-row-0`.
    let more_center = fixture.bounds("menu-row-0").center();
    fixture
        .visual
        .simulate_mouse_move(more_center, None, Modifiers::default());
    fixture.draw();
    cx.dispatcher.advance_clock(Duration::from_millis(160));
    fixture.draw();
    fixture.bounds("menu-submenu");

    fixture
        .visual
        .simulate_click(more_center, Modifiers::default());
    fixture.draw();
    fixture.bounds("menu-submenu");

    fixture.key("down");
    fixture.key("enter");
    assert_eq!(*hits.borrow(), ["second"]);
    assert!(fixture.visual.debug_bounds("menu-surface").is_none());
}

#[test]
fn a11y_expand_on_open_submenu_row_brings_row_into_view() {
    use gpui::{
        AnyWindowHandle, Bounds, PlatformInput, Point, ScrollDelta, ScrollEvent, ScrollSource,
        TouchPhase, WindowBounds, WindowOptions,
        accesskit::{Action as A11yAction, TreeUpdate},
    };

    struct HostView(FocusHandle);
    impl Render for HostView {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .track_focus(&self.0)
                .child(yard_ui::render_menu_overlay(&self.0, window, cx))
        }
    }

    fn find_row(tree: &TreeUpdate, label: &str) -> (NodeId, gpui::accesskit::Node) {
        tree.nodes
            .iter()
            .find(|(_, node)| node.label() == Some(label))
            .map(|(id, node)| (*id, node.clone()))
            .unwrap_or_else(|| panic!("missing node {label:?} in {:?}", tree.nodes))
    }

    fn menus(tree: &TreeUpdate) -> Vec<&gpui::accesskit::Node> {
        tree.nodes
            .iter()
            .filter(|(_, node)| node.role() == Role::Menu)
            .map(|(_, node)| node)
            .collect()
    }

    a11y_platform::run_with_text_input_probe(
        |cx| {
            yard_settings::init(cx);
            yard_i18n::init(cx);
            yard_ui::init(cx);
        },
        |probe, cx| async move {
            let open = cx.update(|cx| {
                cx.open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            Point::default(),
                            size(px(430.), px(220.)),
                        ))),
                        ..Default::default()
                    },
                    |_, cx| cx.new(|cx| HostView(cx.focus_handle())),
                )
            });
            let handle = AnyWindowHandle::from(open.await.unwrap());
            probe.activate_a11y();

            let draw_refresh = async |handle: AnyWindowHandle| {
                for _ in 0..3 {
                    cx.update(|cx| {
                        handle
                            .update(cx, |_, window, cx| {
                                window.simulate_next_frame(cx);
                                window.refresh();
                                window.draw(cx).clear(cx);
                            })
                            .unwrap();
                    });
                    probe.settle(&cx).await;
                }
            };

            let draw_pending_only = async |handle: AnyWindowHandle| {
                cx.update(|cx| {
                    handle
                        .update(cx, |_, window, cx| {
                            window.draw(cx).clear(cx);
                        })
                        .unwrap();
                });
                probe.settle(&cx).await;
            };

            cx.update(|cx| {
                handle
                    .update(cx, |_, window, cx| {
                        let mut menu = Menu::new("a11y-expand-scroll").submenu("Share", |menu| {
                            menu.entry("Mail", |_, _| {}).entry("Link", |_, _| {})
                        });
                        for i in 1..=20 {
                            menu = menu.entry(format!("Item {i}"), |_, _| {});
                        }
                        menu.open(window, cx, point(px(20.), px(20.)));
                    })
                    .unwrap();
            });
            draw_refresh(handle).await;

            let initial = probe.a11y_tree();
            let (share_id, share) = find_row(&initial, "Share");
            let share_rect = share.bounds().expect("Share starts in view");

            // Open the submenu first so the row's submenu is already open.
            probe.a11y_action(A11yAction::Expand, share_id);
            probe.settle(&cx).await;
            draw_refresh(handle).await;
            let expanded = probe.a11y_tree();
            assert_eq!(menus(&expanded).len(), 2, "expected submenu open");
            let (share_open_id, _) = find_row(&expanded, "Share");

            // Scroll the parent menu down so the Share row is out of view.
            let scroll_pos = point(
                px(share_rect.x0 as f32 + 12.),
                px(share_rect.y0 as f32 + 12.),
            );
            probe.dispatch_input(PlatformInput::Scroll(ScrollEvent {
                position: scroll_pos,
                delta: ScrollDelta::Pixels(point(px(0.), px(-400.))),
                modifiers: Modifiers::default(),
                touch_phase: TouchPhase::Moved,
                source: ScrollSource::Pointer,
            }));
            probe.settle(&cx).await;
            draw_refresh(handle).await;
            let scrolled = probe.a11y_tree();
            let (share_scrolled_id, share_scrolled) = find_row(&scrolled, "Share");
            assert_eq!(share_scrolled_id, share_open_id);
            assert!(
                share_scrolled.bounds().is_none(),
                "precondition: Share must be scrolled out of view, got {:?}",
                share_scrolled.bounds()
            );

            // Expand the already-open submenu row; the next draw requested by
            // the code itself (no window.refresh() here) must bring it in view.
            probe.take_frame_requested();
            probe.a11y_action(A11yAction::Expand, share_scrolled_id);
            probe.settle(&cx).await;
            if probe.take_frame_requested() {
                draw_pending_only(handle).await;
            }
            let after = probe.a11y_tree();
            assert_eq!(menus(&after).len(), 2, "submenu must remain open");
            let (_, share_after) = find_row(&after, "Share");
            assert!(
                share_after.bounds().is_some(),
                "Expand on an already-open submenu row must request a redraw and scroll it back into view"
            );
        },
    );
}
