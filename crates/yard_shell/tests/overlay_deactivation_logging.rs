use gpui::{
    App, AppContext, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyUpEvent, Keystroke, Modifiers, ParentElement, Render,
    StatefulInteractiveElement, Styled, TestAppContext, VisualTestContext, Window, div, point, px,
    size,
};
use std::{cell::RefCell, rc::Rc, time::Duration};
use yard_shell::{Bar, Bars, Click, Extension, Item, Page, PageBars, Side};
use yard_test::Trace;
use yard_ui::{Button, ContextMenuExt, Dropdown, Menu, MenuButton, Popover, TextInput};

yard_test::install_before_main!();

gpui::actions!(
    overlay_deactivation_logging_tests,
    [AppFileNew, AppRecentItem]
);

const SECRET_ITEM_TEXT: &str = "secret-overlay-item-label-918273";
const SECRET_TYPED_TEXT: &str = "secret-overlay-typed-text-465728";
const NORMAL_SIZE: gpui::Size<gpui::Pixels> = size(px(900.), px(600.));
const NO_ROOM_SIZE: gpui::Size<gpui::Pixels> = size(px(16.), px(16.));

struct Modal {
    focus: FocusHandle,
}

impl EventEmitter<DismissEvent> for Modal {}
impl Focusable for Modal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl yard_ui::ModalView for Modal {}
impl Render for Modal {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("log-modal")
            .track_focus(&self.focus)
            .w(px(200.))
            .h(px(100.))
            .child("Modal")
    }
}

struct InputSurface {
    selector: &'static str,
    focus: FocusHandle,
    input: Entity<TextInput>,
}

impl EventEmitter<DismissEvent> for InputSurface {}
impl Focusable for InputSurface {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl Render for InputSurface {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id(self.selector)
            .debug_selector(|| self.selector.to_owned())
            .track_focus(&self.focus)
            .p(px(8.))
            .w(px(220.))
            .child(self.input.clone())
    }
}

struct SimplePage(&'static str);
impl Render for SimplePage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0)
    }
}

struct Body {
    target: FocusHandle,
    outside: FocusHandle,
    popover_card: Rc<RefCell<Option<Entity<InputSurface>>>>,
}

impl Render for Body {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let card_slot = self.popover_card.clone();
        div()
            .size_full()
            .relative()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .id("log-context-target")
                    .debug_selector(|| "log-context-target".into())
                    .role(gpui::accesskit::Role::Button)
                    .track_focus(&self.target)
                    .w(px(120.))
                    .h(px(30.))
                    .context_menu(|menu, _, _| {
                        menu.entry(SECRET_ITEM_TEXT, |_, _| {})
                            .submenu("Sub", |sub| sub.entry("Child", |_, _| {}))
                    })
                    .child("Target"),
            )
            .child(
                div()
                    .debug_selector(|| "log-outside".into())
                    .id("log-outside")
                    .absolute()
                    .top(px(12.))
                    .right(px(12.))
                    .track_focus(&self.outside)
                    .w(px(120.))
                    .h(px(30.))
                    .child("Outside"),
            )
            .child(
                div().debug_selector(|| "log-menu-button".into()).child(
                    MenuButton::new("log-menu-btn", "Actions")
                        .menu(|_, _| Menu::new("log-btn-menu").entry(SECRET_ITEM_TEXT, |_, _| {})),
                ),
            )
            .child(
                div().debug_selector(|| "log-dropdown".into()).child(
                    Dropdown::new(
                        "log-sort",
                        "Sort",
                        vec![SECRET_ITEM_TEXT.into(), "Other".into()],
                        Some(0),
                    )
                    .on_select(|_, _, _| {}),
                ),
            )
            .child(
                div()
                    .debug_selector(|| "log-popover-trigger".into())
                    .child(Popover::new(
                        "log-popover",
                        Button::new("log-popover-btn", "Preview"),
                        move |window, cx| {
                            let entity = cx.new(|cx| {
                                let input = cx.new(|cx| TextInput::new(window, cx));
                                let focus = input.focus_handle(cx);
                                focus.focus(window, cx);
                                InputSurface {
                                    selector: "log-popover-surface",
                                    focus: cx.focus_handle(),
                                    input,
                                }
                            });
                            *card_slot.borrow_mut() = Some(entity.clone());
                            entity
                        },
                    )),
            )
    }
}

struct Harness {
    ext: Extension,
    visual: VisualTestContext,
    body: Entity<Body>,
    popup_slot: Rc<RefCell<Option<Entity<InputSurface>>>>,
}

fn next_frame(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    visual.update(|window, cx| {
        window.simulate_next_frame(cx);
        window.refresh();
        window.draw(cx).clear(cx);
    });
    visual.run_until_parked();
}

fn settle_frames(visual: &mut VisualTestContext, count: usize) {
    for _ in 0..count {
        next_frame(visual);
    }
}

fn draw_only(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} was not drawn"));
    visual.simulate_click(bounds.center(), Modifiers::default());
    settle_frames(visual, 2);
}

fn press_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .unwrap()
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(KeyUpEvent { keystroke });
    settle_frames(visual, 2);
}

fn setup(
    cx: &mut TestAppContext,
    popup_slot: Rc<RefCell<Option<Entity<InputSurface>>>>,
) -> Harness {
    let body_slot: Rc<RefCell<Option<Entity<Body>>>> = Rc::default();
    let capture_body = body_slot.clone();
    let captured_popup = popup_slot.clone();
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        yard_ui::bind_text_input_keys(cx);
        yard_shell::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_shell::force_menu_bar(cx, true);
        yard_shell::configure_bars(cx, Bars::default());
        cx.on_action(|_: &AppFileNew, _| {});
        cx.on_action(|_: &AppRecentItem, _| {});
        yard_shell::set_menus(
            cx,
            vec![gpui::Menu::new("&File").items(vec![
                gpui::MenuItem::action(SECRET_ITEM_TEXT, AppFileNew),
                gpui::MenuItem::submenu(
                    gpui::Menu::new("&Recent")
                        .items(vec![gpui::MenuItem::action("&Report", AppRecentItem)]),
                ),
            ])],
        );
        let ext = Extension::new(cx, "overlay-deactivation-log-test").unwrap();
        let popover_card: Rc<RefCell<Option<Entity<InputSurface>>>> = Rc::default();
        ext.register(
            cx,
            "overlay-deactivation-log-test.body",
            &[],
            move |_, _, _, cx| {
                let entity = cx.new(|cx| Body {
                    target: cx.focus_handle().tab_stop(true),
                    outside: cx.focus_handle().tab_stop(true),
                    popover_card: popover_card.clone(),
                });
                *capture_body.borrow_mut() = Some(entity.clone());
                entity.into()
            },
        );
        ext.place_root(cx, "deact-log-root", "yard.row");
        ext.place(
            cx,
            "deact-log-body",
            "overlay-deactivation-log-test.body",
            "deact-log-root",
            "children",
        );
        let captured = captured_popup.clone();
        ext.register_item(
            cx,
            Item::new("log-popup")
                .at(Bar::Status(Side::Left))
                .text(SECRET_ITEM_TEXT)
                .on_click(Click::popup(move |window, cx| {
                    let entity = cx.new(|cx| {
                        let input = cx.new(|cx| TextInput::new(window, cx));
                        let focus = input.focus_handle(cx);
                        focus.focus(window, cx);
                        InputSurface {
                            selector: "log-bar-popup-surface",
                            focus: cx.focus_handle(),
                            input,
                        }
                    });
                    *captured.borrow_mut() = Some(entity.clone());
                    entity.into()
                })),
        );
        ext.register_page(cx, Page::new("lp1").title("LogPage1"), |_, cx| {
            cx.new(|_| SimplePage("One")).into()
        });
        ext.register_page(cx, Page::new("lp2").title("LogPage2"), |_, cx| {
            cx.new(|_| SimplePage("Two")).into()
        });
        ext
    });
    let window = {
        let open_task =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
        let slot = Rc::new(RefCell::new(None));
        let out = slot.clone();
        cx.update(|cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(open_task.await);
            })
            .detach();
        });
        cx.run_until_parked();
        slot.borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    cx.simulate_window_resize(window.into(), NORMAL_SIZE);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, _| window.activate_window());
    settle_frames(&mut visual, 2);
    cx.executor().advance_clock(Duration::from_millis(250));
    let body = body_slot.borrow().clone().expect("body mounted");
    Harness {
        ext,
        visual,
        body,
        popup_slot,
    }
}

fn overlay_close_reasons(trace: &Trace) -> Vec<(String, String)> {
    trace
        .lines()
        .into_iter()
        .filter(|line| {
            line.level == tracing::Level::DEBUG
                && ((line.target.starts_with("yard_ui")
                    && matches!(line.message.as_str(), "closed menu" | "closed popover"))
                    || (line.target.starts_with("yard_shell")
                        && line.message == "closed"
                        && line
                            .group
                            .and_then(|id| {
                                trace
                                    .groups()
                                    .into_iter()
                                    .find(|group| group.id == id)
                                    .map(|group| group.name)
                            })
                            .as_deref()
                            == Some("item-popup")))
        })
        .map(|line| {
            let reason = line
                .fields
                .get("reason")
                .map(|value| value.trim_matches('"').to_owned())
                .unwrap_or_default();
            (line.message, reason)
        })
        .collect()
}

fn assert_no_secrets(trace: &Trace) {
    for group in trace.groups() {
        assert!(!group.name.contains(SECRET_ITEM_TEXT));
        assert!(!group.name.contains(SECRET_TYPED_TEXT));
        for (key, value) in &group.fields {
            assert!(
                !key.contains(SECRET_ITEM_TEXT)
                    && !value.contains(SECRET_ITEM_TEXT)
                    && !key.contains(SECRET_TYPED_TEXT)
                    && !value.contains(SECRET_TYPED_TEXT),
                "secret leaked in group {} field {key}: {value}",
                group.name
            );
        }
    }
    for line in trace.lines() {
        assert!(!line.message.contains(SECRET_ITEM_TEXT));
        assert!(!line.message.contains(SECRET_TYPED_TEXT));
        for (key, value) in &line.fields {
            assert!(
                !key.contains(SECRET_ITEM_TEXT)
                    && !value.contains(SECRET_ITEM_TEXT)
                    && !key.contains(SECRET_TYPED_TEXT)
                    && !value.contains(SECRET_TYPED_TEXT),
                "secret leaked in line {:?} field {key}: {value}",
                line.message
            );
        }
    }
}

fn reset_focus_and_size(harness: &mut Harness) {
    harness.visual.update(|window, _| window.activate_window());
    harness.visual.simulate_resize(NORMAL_SIZE);
    let target = harness
        .body
        .read_with(&harness.visual, |body, _| body.target.clone());
    harness.visual.update(|window, cx| target.focus(window, cx));
    settle_frames(&mut harness.visual, 2);
}

fn check_case(
    harness: &mut Harness,
    label: &str,
    open: impl FnOnce(&mut Harness),
    close: impl FnOnce(&mut Harness),
    expected_reason: &str,
) {
    reset_focus_and_size(harness);
    open(harness);
    let reasons = yard_test::capture_trace(|trace| {
        close(harness);
        assert_no_secrets(trace);
        overlay_close_reasons(trace)
    });
    assert_eq!(
        reasons.len(),
        1,
        "{label}: expected exactly one close line, got {reasons:?}"
    );
    assert_eq!(
        reasons[0].1, expected_reason,
        "{label}: expected reason {expected_reason:?}, got {reasons:?}"
    );
}

fn check_bar_popup(
    harness: &mut Harness,
    label: &str,
    close: impl FnOnce(&mut Harness),
    expected_reason: &str,
) {
    reset_focus_and_size(harness);
    click(&mut harness.visual, "yard-item-log-popup");
    harness.visual.simulate_input(SECRET_TYPED_TEXT);
    next_frame(&mut harness.visual);
    harness
        .visual
        .debug_bounds("log-bar-popup-surface")
        .expect("bar popup open");
    let reasons = yard_test::capture_trace(|trace| {
        close(harness);
        assert_no_secrets(trace);
        overlay_close_reasons(trace)
    });
    assert_eq!(
        reasons.len(),
        1,
        "{label}: expected exactly one close line, got {reasons:?}"
    );
    assert_eq!(
        reasons[0].1, expected_reason,
        "{label}: expected reason {expected_reason:?}, got {reasons:?}"
    );
}

fn assert_redraws_silent(harness: &mut Harness, label: &str, selector: &'static str) {
    let reasons = yard_test::capture_trace(|trace| {
        for _ in 0..5 {
            draw_only(&mut harness.visual);
        }
        overlay_close_reasons(trace)
    });
    assert!(
        reasons.is_empty(),
        "{label}: redrawing an open overlay must not close it, got {reasons:?}"
    );
    assert!(
        harness.visual.debug_bounds(selector).is_some(),
        "{label}: overlay must stay open across redraws"
    );
}

#[gpui::test]
fn context_menu_window_inactive_logs_once_with_reason(cx: &mut TestAppContext) {
    let mut harness = setup(cx, Rc::default());
    check_case(
        &mut harness,
        "context-menu-window-inactive",
        |h| {
            press_key(&mut h.visual, "shift-f10");
            press_key(&mut h.visual, "down");
            press_key(&mut h.visual, "right");
            h.visual.debug_bounds("menu-submenu").expect("submenu open");
        },
        |h| {
            h.visual.deactivate_window();
            next_frame(&mut h.visual);
        },
        "window-inactive",
    );
}

#[gpui::test]
fn menu_button_window_inactive_logs_once_with_reason(cx: &mut TestAppContext) {
    let mut harness = setup(cx, Rc::default());
    check_case(
        &mut harness,
        "menu-button-window-inactive",
        |h| {
            click(&mut h.visual, "log-menu-button");
            h.visual.debug_bounds("menu-surface").expect("menu open");
        },
        |h| {
            h.visual.deactivate_window();
            next_frame(&mut h.visual);
        },
        "window-inactive",
    );
}

#[gpui::test]
fn dropdown_window_inactive_logs_once_with_reason(cx: &mut TestAppContext) {
    let mut harness = setup(cx, Rc::default());
    check_case(
        &mut harness,
        "dropdown-window-inactive",
        |h| {
            click(&mut h.visual, "log-dropdown");
            settle_frames(&mut h.visual, 3);
            h.visual
                .debug_bounds("menu-surface")
                .expect("dropdown open");
        },
        |h| {
            h.visual.deactivate_window();
            next_frame(&mut h.visual);
        },
        "window-inactive",
    );
}

#[gpui::test]
fn app_menu_window_inactive_logs_once_with_reason(cx: &mut TestAppContext) {
    let mut harness = setup(cx, Rc::default());
    check_case(
        &mut harness,
        "app-menu-window-inactive",
        |h| {
            press_key(&mut h.visual, "f10");
            press_key(&mut h.visual, "down");
            h.visual
                .debug_bounds("menu-surface")
                .expect("app menu open");
        },
        |h| {
            h.visual.deactivate_window();
            next_frame(&mut h.visual);
        },
        "window-inactive",
    );
}

#[gpui::test]
fn menu_and_popover_close_reasons_log_once_with_expected_words_and_no_secrets(
    cx: &mut TestAppContext,
) {
    let mut harness = setup(cx, Rc::default());
    let (target, outside) = harness.body.read_with(&harness.visual, |body, _| {
        (body.target.clone(), body.outside.clone())
    });

    // no-room: menu
    check_case(
        &mut harness,
        "menu-no-room",
        |h| {
            h.visual.update(|window, cx| {
                Menu::new("no-room-log")
                    .entry(SECRET_ITEM_TEXT, |_, _| {})
                    .open(window, cx, point(px(40.), px(40.)));
            });
            next_frame(&mut h.visual);
        },
        |h| {
            h.visual.simulate_resize(NO_ROOM_SIZE);
            settle_frames(&mut h.visual, 2);
        },
        "no-room",
    );

    // no-room: popover (with typed secret text)
    check_case(
        &mut harness,
        "popover-no-room",
        |h| {
            click(&mut h.visual, "log-popover-trigger");
            h.visual.simulate_input(SECRET_TYPED_TEXT);
            next_frame(&mut h.visual);
        },
        |h| {
            h.visual.simulate_resize(NO_ROOM_SIZE);
            settle_frames(&mut h.visual, 2);
        },
        "no-room",
    );

    // no-room: menu with open submenu
    check_case(
        &mut harness,
        "submenu-no-room",
        |h| {
            press_key(&mut h.visual, "shift-f10");
            press_key(&mut h.visual, "down");
            press_key(&mut h.visual, "right");
            h.visual.debug_bounds("menu-submenu").expect("submenu open");
        },
        |h| {
            h.visual.simulate_resize(NO_ROOM_SIZE);
            settle_frames(&mut h.visual, 2);
        },
        "no-room",
    );

    // outside
    check_case(
        &mut harness,
        "menu-outside",
        |h| press_key(&mut h.visual, "shift-f10"),
        |h| click(&mut h.visual, "log-outside"),
        "outside",
    );

    // escape
    check_case(
        &mut harness,
        "menu-escape",
        |h| press_key(&mut h.visual, "shift-f10"),
        |h| press_key(&mut h.visual, "escape"),
        "escape",
    );

    // run
    check_case(
        &mut harness,
        "menu-run",
        |h| press_key(&mut h.visual, "shift-f10"),
        |h| press_key(&mut h.visual, "enter"),
        "run",
    );

    // tab
    check_case(
        &mut harness,
        "menu-tab",
        |h| press_key(&mut h.visual, "shift-f10"),
        |h| press_key(&mut h.visual, "tab"),
        "tab",
    );

    // toggle
    check_case(
        &mut harness,
        "menu-button-toggle",
        |h| click(&mut h.visual, "log-menu-button"),
        |h| click(&mut h.visual, "log-menu-button"),
        "toggle",
    );

    // replaced
    check_case(
        &mut harness,
        "menu-replaced",
        |h| press_key(&mut h.visual, "shift-f10"),
        |h| {
            h.visual.update(|window, cx| {
                Menu::new("replacement").entry("Other", |_, _| {}).open(
                    window,
                    cx,
                    point(px(120.), px(120.)),
                );
            });
            next_frame(&mut h.visual);
        },
        "replaced",
    );
    // Clean up replacement menu.
    press_key(&mut harness.visual, "escape");

    // focus-out
    check_case(
        &mut harness,
        "menu-focus-out",
        |h| {
            h.visual.update(|window, cx| target.focus(window, cx));
            next_frame(&mut h.visual);
            press_key(&mut h.visual, "shift-f10");
        },
        |h| {
            h.visual.update(|window, cx| outside.focus(window, cx));
            next_frame(&mut h.visual);
        },
        "focus-out",
    );
}

#[gpui::test]
fn bar_popup_close_reasons_log_once_with_present_words_and_no_secrets(cx: &mut TestAppContext) {
    let popup_slot: Rc<RefCell<Option<Entity<InputSurface>>>> = Rc::default();
    let mut harness = setup(cx, popup_slot);

    check_bar_popup(
        &mut harness,
        "bar-popup-escape",
        |h| press_key(&mut h.visual, "escape"),
        "escape",
    );
    check_bar_popup(
        &mut harness,
        "bar-popup-item-clicked",
        |h| click(&mut h.visual, "yard-item-log-popup"),
        "item clicked",
    );
    check_bar_popup(
        &mut harness,
        "bar-popup-click-outside",
        |h| click(&mut h.visual, "log-outside"),
        "click outside",
    );
    check_bar_popup(
        &mut harness,
        "bar-popup-focus-left",
        |h| {
            let outside = h.body.read_with(&h.visual, |body, _| body.outside.clone());
            h.visual.update(|window, cx| outside.focus(window, cx));
            next_frame(&mut h.visual);
        },
        "focus left",
    );
    check_bar_popup(
        &mut harness,
        "bar-popup-dismissed-by-view",
        |h| {
            let entity = h.popup_slot.borrow().clone().expect("bar popup entity");
            h.visual
                .update(|_, cx| entity.update(cx, |_, cx| cx.emit(DismissEvent)));
            next_frame(&mut h.visual);
        },
        "dismissed by its view",
    );
    check_bar_popup(
        &mut harness,
        "bar-popup-replaced",
        |h| {
            h.visual.update(|window, cx| {
                Menu::new("bar-popup-replacement")
                    .entry("Other", |_, _| {})
                    .open(window, cx, point(px(120.), px(120.)));
            });
            next_frame(&mut h.visual);
        },
        "replaced",
    );
    press_key(&mut harness.visual, "escape");
    check_bar_popup(
        &mut harness,
        "bar-popup-modal-opened",
        |h| {
            let ext = h.ext.clone();
            h.visual.update(|window, cx| {
                ext.toggle_modal::<Modal>(window, cx, |_, cx| Modal {
                    focus: cx.focus_handle().tab_stop(true),
                });
            });
            settle_frames(&mut h.visual, 2);
            h.visual.update(|window, cx| ext.hide_modal(window, cx));
            settle_frames(&mut h.visual, 2);
        },
        "modal opened",
    );
    check_bar_popup(
        &mut harness,
        "bar-popup-item-updated-inactive",
        |h| {
            h.visual.deactivate_window();
            next_frame(&mut h.visual);
            h.visual.update(|_, cx| {
                // Moving the item to another bar closes its open popup.
                h.ext
                    .update_item(cx, "log-popup", |item| item.at(Bar::Title(Side::Right)));
            });
            settle_frames(&mut h.visual, 2);
        },
        "item updated",
    );
    harness.visual.update(|_, cx| {
        harness
            .ext
            .update_item(cx, "log-popup", |item| item.at(Bar::Status(Side::Left)));
    });
    settle_frames(&mut harness.visual, 2);
    check_bar_popup(
        &mut harness,
        "bar-popup-item-hidden-inactive",
        |h| {
            h.visual.deactivate_window();
            next_frame(&mut h.visual);
            h.visual.update(|_, cx| {
                h.ext.set_item_hidden(cx, "log-popup", true);
            });
            settle_frames(&mut h.visual, 2);
        },
        "item hidden",
    );

    // Page item no longer shown when leaving page while inactive.
    reset_focus_and_size(&mut harness);
    let ext = harness.ext.clone();
    harness.visual.update(|window, cx| {
        ext.open_page(window, cx, "lp1");
        ext.set_page_bars(
            window,
            cx,
            "lp1",
            PageBars::new().status_bar([Item::new("log-page-popup")
                .text(SECRET_ITEM_TEXT)
                .on_click(Click::popup(|window, cx| {
                    cx.new(|cx| {
                        let input = cx.new(|cx| TextInput::new(window, cx));
                        let focus = input.focus_handle(cx);
                        focus.focus(window, cx);
                        InputSurface {
                            selector: "log-page-popup-surface",
                            focus: cx.focus_handle(),
                            input,
                        }
                    })
                    .into()
                }))]),
        );
    });
    settle_frames(&mut harness.visual, 2);
    click(&mut harness.visual, "yard-item-log-page-popup");
    harness.visual.deactivate_window();
    next_frame(&mut harness.visual);
    let reasons = yard_test::capture_trace(|trace| {
        harness.visual.update(|window, cx| {
            ext.open_page(window, cx, "lp2");
        });
        settle_frames(&mut harness.visual, 2);
        assert_no_secrets(trace);
        overlay_close_reasons(trace)
    });
    assert_eq!(
        reasons.len(),
        1,
        "bar-popup-page-left: expected exactly one close line, got {reasons:?}"
    );
    assert_eq!(reasons[0].1, "item no longer shown");
}

#[gpui::test]
fn bar_popup_control_moving_focus_outside_logs_focus_left(cx: &mut TestAppContext) {
    let mut harness = setup(cx, Rc::default());
    let outside = harness
        .body
        .read_with(&harness.visual, |body, _| body.outside.clone());
    let ext = harness.ext.clone();
    let target = outside.clone();
    harness.visual.update(|_, cx| {
        struct MoveFocusPopup {
            focus: FocusHandle,
            button_focus: FocusHandle,
            outside: FocusHandle,
        }
        impl EventEmitter<DismissEvent> for MoveFocusPopup {}
        impl Focusable for MoveFocusPopup {
            fn focus_handle(&self, _: &App) -> FocusHandle {
                self.focus.clone()
            }
        }
        impl Render for MoveFocusPopup {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let outside = self.outside.clone();
                div()
                    .id("log-move-focus-popup")
                    .debug_selector(|| "log-move-focus-popup".into())
                    .track_focus(&self.focus)
                    .w(px(180.))
                    .h(px(60.))
                    .child(
                        div()
                            .id("log-move-focus-btn")
                            .debug_selector(|| "log-move-focus-btn".into())
                            .role(gpui::accesskit::Role::Button)
                            .track_focus(&self.button_focus)
                            .on_click(move |_, window, cx| {
                                outside.focus(window, cx);
                            })
                            .child("Move focus"),
                    )
            }
        }
        ext.register_item(
            cx,
            Item::new("log-action-popup")
                .at(Bar::Status(Side::Left))
                .text(SECRET_ITEM_TEXT)
                .on_click(Click::popup(move |window, cx| {
                    let outside = target.clone();
                    cx.new(|cx| {
                        let button_focus = cx.focus_handle().tab_stop(true);
                        button_focus.focus(window, cx);
                        MoveFocusPopup {
                            focus: cx.focus_handle(),
                            button_focus,
                            outside,
                        }
                    })
                    .into()
                })),
        );
    });
    settle_frames(&mut harness.visual, 2);
    click(&mut harness.visual, "yard-item-log-action-popup");
    harness
        .visual
        .debug_bounds("log-move-focus-popup")
        .expect("action popup open");
    let reasons = yard_test::capture_trace(|trace| {
        click(&mut harness.visual, "log-move-focus-btn");
        assert_no_secrets(trace);
        overlay_close_reasons(trace)
    });
    assert!(
        harness
            .visual
            .debug_bounds("log-move-focus-popup")
            .is_none(),
        "popup should close when its control moves focus outside"
    );
    assert_eq!(
        harness.visual.update(|window, cx| window.focused(cx)),
        Some(outside),
        "focus must remain on outside control"
    );
    assert_eq!(
        reasons.len(),
        1,
        "expected exactly one close line, got {reasons:?}"
    );
    assert_eq!(reasons[0].1, "focus left");
}

// Zooming another node while a Bar::tabs item's popup is open logs
// "item no longer shown" once (in both active and inactive windows).
#[gpui::test]
fn zooming_other_node_logs_item_no_longer_shown(cx: &mut TestAppContext) {
    struct Pane(String);
    impl Render for Pane {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.0.clone())
        }
    }
    struct Popup(FocusHandle);
    impl EventEmitter<DismissEvent> for Popup {}
    impl Focusable for Popup {
        fn focus_handle(&self, _: &App) -> FocusHandle {
            self.0.clone()
        }
    }
    impl Render for Popup {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .id("zoom-log-popup")
                .debug_selector(|| "zoom-log-popup".into())
                .track_focus(&self.0)
                .w(px(120.))
                .h(px(60.))
                .child("P")
        }
    }

    for inactive in [false, true] {
        let app = cx.new_app();
        let ext = app.update(|cx| {
            yard_ui::init(cx);
            yard_shell::init(cx);
            yard_shell::bind_default_keys(cx);
            yard_shell::configure_bars(cx, Bars::default());
            let ext = Extension::new(cx, "zoom-log-test").unwrap();
            ext.register(cx, "zoom-log-test.pane", &[], |node, _, _, cx| {
                let label = node.to_string();
                cx.new(|_| Pane(label)).into()
            });
            ext.place_root(cx, "zoom-log-root", "yard.row");
            ext.place(
                cx,
                "zoom-log-tabs",
                "yard.tabs",
                "zoom-log-root",
                "children",
            );
            ext.place(
                cx,
                "zoom-log-tab-a",
                "zoom-log-test.pane",
                "zoom-log-tabs",
                "children",
            );
            ext.place(
                cx,
                "zoom-log-other",
                "zoom-log-test.pane",
                "zoom-log-root",
                "children",
            );
            ext.register_item(
                cx,
                Item::new("zoom-log-tabs-popup")
                    .at(Bar::tabs("zoom-log-tabs"))
                    .text(SECRET_ITEM_TEXT)
                    .on_click(Click::popup(|_, cx| {
                        cx.new(|cx| Popup(cx.focus_handle())).into()
                    })),
            );
            ext
        });
        let window = {
            let open_task = app
                .update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
            let slot = Rc::new(RefCell::new(None));
            let out = slot.clone();
            app.update(|cx| {
                cx.spawn(async move |_| {
                    *out.borrow_mut() = Some(open_task.await);
                })
                .detach();
            });
            app.run_until_parked();
            slot.borrow_mut()
                .take()
                .expect("window open task completed")
                .unwrap()
        };
        app.simulate_window_resize(window.into(), NORMAL_SIZE);
        let mut visual = VisualTestContext::from_window(window.into(), &app);
        visual.update(|window, _| window.activate_window());
        settle_frames(&mut visual, 2);
        click(&mut visual, "yard-item-zoom-log-tabs-popup");
        visual
            .debug_bounds("zoom-log-popup")
            .expect("zoom log popup open");
        if inactive {
            visual.deactivate_window();
            next_frame(&mut visual);
        }
        let reasons = yard_test::capture_trace(|trace| {
            visual.update(|window, cx| ext.set_zoomed(window, cx, "zoom-log-other"));
            settle_frames(&mut visual, 3);
            assert_no_secrets(trace);
            overlay_close_reasons(trace)
        });
        assert!(
            visual.debug_bounds("zoom-log-popup").is_none(),
            "tabs popup must close when another node is zoomed (inactive={inactive})"
        );
        assert_eq!(
            reasons.len(),
            1,
            "expected exactly one close line when zooming other node (inactive={inactive}), got {reasons:?}"
        );
        assert_eq!(reasons[0].1, "item no longer shown");
    }
}

#[gpui::test]
fn rendering_unchanged_overlays_emits_no_close_in_trace(cx: &mut TestAppContext) {
    let mut harness = setup(cx, Rc::default());

    // Context menu
    reset_focus_and_size(&mut harness);
    press_key(&mut harness.visual, "shift-f10");
    assert_redraws_silent(&mut harness, "context-menu", "menu-surface");
    press_key(&mut harness.visual, "escape");

    // Menu button
    reset_focus_and_size(&mut harness);
    click(&mut harness.visual, "log-menu-button");
    assert_redraws_silent(&mut harness, "menu-button", "menu-surface");
    press_key(&mut harness.visual, "escape");

    // Dropdown
    reset_focus_and_size(&mut harness);
    click(&mut harness.visual, "log-dropdown");
    settle_frames(&mut harness.visual, 3);
    assert_redraws_silent(&mut harness, "dropdown", "menu-surface");
    press_key(&mut harness.visual, "escape");

    // Popover
    reset_focus_and_size(&mut harness);
    click(&mut harness.visual, "log-popover-trigger");
    assert_redraws_silent(&mut harness, "popover", "log-popover-surface");
    press_key(&mut harness.visual, "escape");

    // Bar popup
    reset_focus_and_size(&mut harness);
    click(&mut harness.visual, "yard-item-log-popup");
    assert_redraws_silent(&mut harness, "bar-popup", "log-bar-popup-surface");
    press_key(&mut harness.visual, "escape");

    // Application menu
    reset_focus_and_size(&mut harness);
    click(&mut harness.visual, "app-menu-0");
    assert_redraws_silent(&mut harness, "app-menu", "menu-surface");
}
