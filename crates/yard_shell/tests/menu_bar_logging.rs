use gpui::{
    AppContext, IntoElement, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, ModifiersChangedEvent,
    PlatformInput, Render, Styled, SystemMenuType, TestAppContext, VisualTestContext, Window, div,
    px, size,
};
use std::{cell::Cell, collections::BTreeMap, rc::Rc, time::Duration};
use tracing::Level;
use yard_log_capture::{Trace, TraceGroup};
use yard_shell::{Bars, Extension, Shell};

yard_log_capture::install_before_main!();

gpui::actions!(menu_bar_logging_tests, [SecretRun, OtherRun]);

struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

fn field_of<'a>(fields: &'a BTreeMap<String, String>, key: &str) -> Option<&'a str> {
    fields.get(key).map(|value| value.trim_matches('"'))
}

fn ancestors<'a>(by_id: &BTreeMap<u64, &'a TraceGroup>, group: &TraceGroup) -> Vec<&'a str> {
    let mut names = Vec::new();
    let mut current = group.parent;
    while let Some(id) = current {
        let Some(parent) = by_id.get(&id) else {
            break;
        };
        names.push(parent.name.as_str());
        current = parent.parent;
    }
    names
}

fn line_ancestors<'a>(
    by_id: &BTreeMap<u64, &'a TraceGroup>,
    group_id: Option<u64>,
) -> Vec<&'a str> {
    let mut names = Vec::new();
    let mut current = group_id;
    while let Some(id) = current {
        let Some(parent) = by_id.get(&id) else {
            break;
        };
        names.push(parent.name.as_str());
        current = parent.parent;
    }
    names
}

fn fields_mention(name: &str, fields: &BTreeMap<String, String>, needle: &str) -> bool {
    let needle = needle.to_ascii_lowercase();
    name.to_ascii_lowercase().contains(&needle)
        || fields.iter().any(|(key, value)| {
            key.to_ascii_lowercase().contains(&needle)
                || value.to_ascii_lowercase().contains(&needle)
        })
}

fn assert_trace_absent_ci(trace: &Trace, secrets: &[&str]) {
    for group in trace.groups() {
        for secret in secrets {
            assert!(
                !fields_mention(&group.name, &group.fields, secret),
                "label {secret:?} leaked in {group:?}"
            );
        }
    }
    for line in trace.lines() {
        for secret in secrets {
            assert!(
                !fields_mention(&line.message, &line.fields, secret),
                "label {secret:?} leaked in {line:?}"
            );
        }
    }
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

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} was not drawn"));
    visual.simulate_click(bounds.center(), Modifiers::default());
    draw(visual);
}

fn hover(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} was not drawn"));
    visual.simulate_mouse_move(bounds.center(), None, Modifiers::default());
    draw(visual);
}

fn setup_window(
    cx: &mut TestAppContext,
    counter: Rc<Cell<usize>>,
) -> (gpui::WindowHandle<Shell>, VisualTestContext) {
    configure_shell(cx, counter);
    let (window, mut visual) = open_window(cx);
    activate(&mut visual);
    cx.executor().advance_clock(Duration::from_millis(250));
    (window, visual)
}

fn configure_shell(cx: &mut TestAppContext, counter: Rc<Cell<usize>>) {
    cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_shell::force_menu_bar(cx, true);
        yard_shell::configure_bars(cx, Bars::default());
        cx.on_action(move |_: &SecretRun, _| counter.set(counter.get() + 1));
        cx.on_action(|_: &OtherRun, _| {});
        let ext = Extension::new(cx, "menu-bar-logging-test").unwrap();
        ext.register(cx, "menu-bar-logging-test.blank", &[], |_, _, _, cx| {
            cx.new(|_| Blank).into()
        });
        ext.place_root(cx, "menu-bar-logging-root", "yard.row");
        ext.place(
            cx,
            "menu-bar-logging-blank",
            "menu-bar-logging-test.blank",
            "menu-bar-logging-root",
            "children",
        );
    });
}

fn open_window(cx: &mut TestAppContext) -> (gpui::WindowHandle<Shell>, VisualTestContext) {
    let window: gpui::WindowHandle<Shell> = {
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        cx.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        cx.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    cx.simulate_window_resize(window.into(), size(px(1000.), px(600.)));
    (window, VisualTestContext::from_window(window.into(), cx))
}

fn activate(visual: &mut VisualTestContext) {
    visual.update(|window, _| window.activate_window());
    draw(visual);
}

#[gpui::test]
fn menu_bar_logs_build_open_and_run_without_menu_labels(cx: &mut TestAppContext) {
    const SECRET_MENU: &str = "private-menu-title-482910";
    const SECRET_ITEM: &str = "private-item-label-918273";
    const SECRET_SUBMENU: &str = "private-submenu-title-561234";
    const SECRET_SUB_ITEM: &str = "private-sub-item-label-774512";

    let ran = Rc::new(Cell::new(0usize));
    let (window, mut visual) = setup_window(cx, ran.clone());

    yard_log_capture::capture_trace(|trace| {
        cx.update(|cx| {
            yard_shell::set_menus(
                cx,
                vec![
                    gpui::Menu::new(SECRET_MENU).items(vec![
                        gpui::MenuItem::action(SECRET_ITEM, SecretRun),
                        gpui::MenuItem::submenu(
                            gpui::Menu::new(SECRET_SUBMENU)
                                .items(vec![gpui::MenuItem::action(SECRET_SUB_ITEM, OtherRun)]),
                        ),
                    ]),
                    gpui::Menu::new("Edit").items(vec![gpui::MenuItem::action("Other", OtherRun)]),
                ],
            );
        });
        draw(&mut visual);

        click(&mut visual, "app-menu-0");
        click(&mut visual, "menu-row-0");
        assert_eq!(ran.get(), 1);

        click(&mut visual, "app-menu-1");
        hover(&mut visual, "app-menu-0");
        click(&mut visual, "app-menu-0");

        cx.simulate_window_resize(window.into(), size(px(260.), px(600.)));
        draw(&mut visual);

        let spans = trace.groups();

        assert!(
            spans.iter().any(|span| {
                span.name == "menu-bar-build"
                    && span.level == Level::DEBUG
                    && field_of(&span.fields, "menus") == Some("2")
                    && field_of(&span.fields, "collapsed") == Some("false")
            }),
            "missing debug menu-bar-build{{menus=2, collapsed=false}} in {spans:#?}"
        );
        assert!(
            spans.iter().any(|span| {
                span.name == "menu-bar-build"
                    && span.level == Level::DEBUG
                    && field_of(&span.fields, "menus") == Some("2")
                    && field_of(&span.fields, "collapsed") == Some("true")
            }),
            "missing debug menu-bar-build{{menus=2, collapsed=true}} in {spans:#?}"
        );
        assert!(
            spans.iter().any(|span| {
                span.name == "menu-open"
                    && field_of(&span.fields, "id") == Some("app-menu-0")
                    && field_of(&span.fields, "via") == Some("pointer")
            }),
            "missing menu-open{{id=app-menu-0, via=pointer}} in {spans:#?}"
        );
        assert!(
            spans.iter().any(|span| {
                span.name == "menu-open"
                    && field_of(&span.fields, "id") == Some("app-menu-1")
                    && field_of(&span.fields, "via") == Some("pointer")
            }),
            "missing menu-open{{id=app-menu-1, via=pointer}} in {spans:#?}"
        );
        assert!(
            spans.iter().any(|span| {
                span.name == "menu-run"
                    && field_of(&span.fields, "id") == Some("app-menu-0")
                    && field_of(&span.fields, "item") == Some("0")
            }),
            "missing menu-run{{id=app-menu-0, item=0}} in {spans:#?}"
        );

        // Contract: no menu or item label appears in any log line throughout install and use.
        assert_trace_absent_ci(
            trace,
            &[SECRET_MENU, SECRET_ITEM, SECRET_SUBMENU, SECRET_SUB_ITEM],
        );
    });
}

#[gpui::test]
fn menu_bar_trace_nests_normalization_in_build_and_logs_enter_hover_and_leave(
    cx: &mut TestAppContext,
) {
    let ran = Rc::new(Cell::new(0usize));
    let (_, mut visual) = setup_window(cx, ran.clone());

    yard_log_capture::capture_trace(|trace| {
        cx.update(|cx| {
            yard_shell::set_menus(
                cx,
                vec![
                    gpui::Menu::new("File").items(vec![
                        gpui::MenuItem::separator(),
                        gpui::MenuItem::os_submenu("Services", SystemMenuType::Services),
                        gpui::MenuItem::submenu(gpui::Menu::new("EmptySub")),
                        gpui::MenuItem::action("First", SecretRun),
                        gpui::MenuItem::separator(),
                        gpui::MenuItem::separator(),
                        gpui::MenuItem::submenu(
                            gpui::Menu::new("OnlySeparators")
                                .items(vec![gpui::MenuItem::separator()]),
                        ),
                        gpui::MenuItem::action("Second", OtherRun),
                        gpui::MenuItem::separator(),
                    ]),
                    gpui::Menu::new("Edit").items(vec![gpui::MenuItem::action("Other", OtherRun)]),
                ],
            );
        });
        draw(&mut visual);

        click(&mut visual, "app-menu-0");
        hover(&mut visual, "app-menu-1");
        click(&mut visual, "app-menu-1");

        click(&mut visual, "app-menu-0");
        click(&mut visual, "menu-row-0");
        assert_eq!(ran.get(), 1);

        let spans = trace.groups();
        let events = trace.lines();
        let by_id: BTreeMap<u64, &TraceGroup> = spans.iter().map(|g| (g.id, g)).collect();

        assert!(
            spans.iter().any(|span| {
                span.name == "menu-bar-enter"
                    && span.level == Level::INFO
                    && field_of(&span.fields, "via") == Some("pointer")
            }),
            "missing INFO menu-bar-enter{{via=pointer}} in {spans:#?}"
        );
        assert!(
            spans.iter().any(|span| {
                span.name == "menu-open"
                    && field_of(&span.fields, "id") == Some("app-menu-0")
                    && field_of(&span.fields, "via") == Some("pointer")
                    && ancestors(&by_id, span).contains(&"menu-bar-enter")
            }),
            "expected initial menu-open to nest inside menu-bar-enter in {spans:#?}"
        );
        assert!(
            !spans.iter().any(|span| span.name == "menu-bar-enter"
                && field_of(&span.fields, "via") == Some("hover")),
            "hover switching while already in the bar must not open a new menu-bar-enter span: {spans:#?}"
        );

        assert!(
            events.iter().any(|event| {
                event.level == Level::TRACE
                    && field_of(&event.fields, "index") == Some("1")
                    && event.message.to_ascii_lowercase().contains("menu")
            }),
            "hover switching must log at trace in {events:#?}"
        );

        let leave_events: Vec<_> = events
            .iter()
            .filter(|event| {
                event.level == Level::DEBUG && field_of(&event.fields, "reason").is_some() && {
                    let message = event.message.to_ascii_lowercase();
                    message.contains("left") || message.contains("bar")
                }
            })
            .collect();
        assert!(
            leave_events
                .iter()
                .any(|event| field_of(&event.fields, "reason") == Some("toggle")),
            "leaving the bar on toggle must log at debug with reason=toggle in {leave_events:#?}"
        );
        assert!(
            leave_events
                .iter()
                .any(|event| field_of(&event.fields, "reason") == Some("run")),
            "leaving the bar on item run must log at debug with reason=run in {leave_events:#?}"
        );
        assert!(
            !leave_events
                .iter()
                .any(|event| field_of(&event.fields, "reason") == Some("menu-bar-switch")),
            "switching menus on hover must not log leaving the bar: {leave_events:#?}"
        );

        let build_events: Vec<_> = events
            .iter()
            .filter(|event| {
                event.level == Level::DEBUG
                    && line_ancestors(&by_id, event.group).contains(&"menu-bar-build")
            })
            .collect();
        assert!(
            build_events.iter().any(|event| fields_mention(
                &event.message,
                &event.fields,
                "separator"
            )),
            "separator normalization must log at debug inside menu-bar-build; got build events {build_events:#?}"
        );
        assert!(
            build_events.iter().any(|event| fields_mention(
                &event.message,
                &event.fields,
                "submenu"
            )),
            "submenu normalization must log at debug inside menu-bar-build; got build events {build_events:#?}"
        );
    });
}

fn press_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .unwrap()
        .with_simulated_ime();
    visual.simulate_event(KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    visual.simulate_event(KeyUpEvent { keystroke });
    draw(visual);
}

fn tap_alt(visual: &mut VisualTestContext) {
    visual.simulate_modifiers_change(Modifiers::alt());
    draw(visual);
    visual.simulate_modifiers_change(Modifiers::default());
    draw(visual);
}

fn press_alt_char(visual: &mut VisualTestContext, key: &str, ch: &str) {
    visual.simulate_modifiers_change(Modifiers::alt());
    draw(visual);
    let keystroke = Keystroke {
        modifiers: Modifiers::alt(),
        key: key.to_owned(),
        key_char: Some(ch.to_owned()),
    };
    visual.simulate_event(KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    visual.simulate_event(KeyUpEvent { keystroke });
    visual.simulate_modifiers_change(Modifiers::default());
    draw(visual);
}

fn menu_bar_enter_vias(trace: &Trace) -> Vec<String> {
    trace
        .groups()
        .into_iter()
        .filter(|span| span.name == "menu-bar-enter")
        .map(|span| {
            assert_eq!(span.level, Level::INFO);
            field_of(&span.fields, "via")
                .expect("entry source")
                .to_owned()
        })
        .collect()
}

#[gpui::test]
fn activation_alt_does_not_enter_bar_or_show_access_keys(cx: &mut TestAppContext) {
    configure_shell(cx, Rc::new(Cell::new(0)));
    cx.update(|cx| {
        yard_shell::set_menu_bar_always_underline(cx, false);
        yard_shell::set_menus(
            cx,
            vec![gpui::Menu::new("&File").items(vec![gpui::MenuItem::action("Run", SecretRun)])],
        );
    });
    let (_, mut visual) = open_window(cx);
    draw(&mut visual);

    yard_log_capture::capture_trace(|trace| {
        visual.update(|window, cx| {
            assert!(!window.is_window_active());
            window.activate_window();
            // GPUI's Windows backend reports VK_MENU as modifier changes. Dispatch
            // before TestPlatform delivers the queued active-status callback.
            assert!(!window.is_window_active());
            for modifiers in [Modifiers::alt(), Modifiers::default()] {
                window.dispatch_event(
                    PlatformInput::ModifiersChanged(ModifiersChangedEvent {
                        modifiers,
                        capslock: Default::default(),
                    }),
                    cx,
                );
            }
        });
        draw(&mut visual);
        let bar = visual.debug_bounds("yard-menu-bar").expect("menu bar");
        let (entered, underlined) = visual.update(|window, cx| {
            assert!(window.is_window_active());
            let (_, root, _) = yard_shell::menu_bar_a11y_nodes(window, cx).expect("menu bar nodes");
            let scale = window.scale_factor();
            let underlined = window.painted_underlines().iter().any(|underline| {
                let rect = underline.bounds.map(|pixel| px(pixel.as_f32() / scale));
                rect.left() < bar.right()
                    && rect.right() > bar.left()
                    && rect.top() < bar.bottom()
                    && rect.bottom() > bar.top()
            });
            (root.active_descendant().is_some(), underlined)
        });
        assert_eq!(
            (entered, underlined, menu_bar_enter_vias(trace)),
            (false, false, vec![]),
            "activation Alt must leave the bar idle with no access-key underlines or entry logs"
        );

        cx.executor().advance_clock(Duration::from_millis(249));
        tap_alt(&mut visual);
        visual.update(|window, cx| {
            let (_, root, _) = yard_shell::menu_bar_a11y_nodes(window, cx).expect("menu bar nodes");
            assert_eq!(root.active_descendant(), None);
        });
        assert!(menu_bar_enter_vias(trace).is_empty());

        cx.executor().advance_clock(Duration::from_millis(1));
        tap_alt(&mut visual);
        visual.update(|window, cx| {
            let (_, root, items) =
                yard_shell::menu_bar_a11y_nodes(window, cx).expect("menu bar nodes");
            assert_eq!(root.active_descendant(), Some(items[0].0));
        });
        assert_eq!(menu_bar_enter_vias(trace), ["alt"]);

        let (_, mut fresh_window) = open_window(cx);
        activate(&mut fresh_window);
        click(&mut fresh_window, "app-menu-0");
        assert_eq!(menu_bar_enter_vias(trace), ["alt", "pointer"]);
    });
}

fn setup_alt_activation_window(cx: &mut TestAppContext) -> VisualTestContext {
    let (_, mut visual) = setup_window(cx, Rc::new(Cell::new(0)));
    cx.update(|cx| {
        yard_shell::set_menus(
            cx,
            vec![gpui::Menu::new("&File").items(vec![gpui::MenuItem::action("Run", SecretRun)])],
        );
    });
    draw(&mut visual);
    visual
}

fn assert_bar_idle(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        assert!(window.is_window_active());
        let (_, root, _) = yard_shell::menu_bar_a11y_nodes(window, cx).expect("menu bar nodes");
        assert_eq!(
            root.active_descendant(),
            None,
            "expected the menu bar to remain idle"
        );
    });
}

#[gpui::test]
fn instance_activation_guard_restarts_even_when_window_is_already_active(cx: &mut TestAppContext) {
    let mut visual = setup_alt_activation_window(cx);
    assert_bar_idle(&mut visual);

    let (send, receive) = futures::channel::mpsc::unbounded();
    cx.update(|cx| yard_shell::handle_instance_requests(cx, receive, "test"));
    send.unbounded_send(yard_shell::encode_request(&[]).unwrap())
        .unwrap();
    draw(&mut visual);

    // Reactivating the active test window produces no active-status callback.
    // Deliver the modifier pair that Windows GPUI sends for the handoff anyway.
    tap_alt(&mut visual);
    assert_bar_idle(&mut visual);
}

#[gpui::test]
fn alt_tap_is_disarmed_when_another_window_gets_focus(cx: &mut TestAppContext) {
    let mut first = setup_alt_activation_window(cx);
    let (_, mut second) = open_window(cx);
    assert_bar_idle(&mut first);

    first.simulate_modifiers_change(Modifiers::alt());
    draw(&mut first);
    activate(&mut second);
    assert_bar_idle(&mut second);
    second.simulate_modifiers_change(Modifiers::default());

    first.update(|window, cx| {
        assert!(!window.is_window_active());
        window.activate_window();
        // WM_ACTIVATE sends the current modifiers before GPUI reports A active.
        assert!(!window.is_window_active());
        window.dispatch_event(
            PlatformInput::ModifiersChanged(ModifiersChangedEvent::default()),
            cx,
        );
    });
    draw(&mut first);
    assert_bar_idle(&mut first);
}

#[gpui::test]
fn menu_bar_logs_keyboard_enter_via_movement_and_leave_without_labels(cx: &mut TestAppContext) {
    const SECRET_MENU_A: &str = "PrivateFirst482910";
    const SECRET_MENU_B: &str = "PrivateSecond918273";
    const SECRET_ITEM_A: &str = "SecretAction561234";
    const SECRET_ITEM_B: &str = "SecretOther774512";

    let ran = Rc::new(Cell::new(0usize));
    let (_, mut visual) = setup_window(cx, ran.clone());

    yard_log_capture::capture_trace(|trace| {
        cx.update(|cx| {
            yard_shell::set_menus(
                cx,
                vec![
                    gpui::Menu::new(format!("&{SECRET_MENU_A}")).items(vec![
                        gpui::MenuItem::action(format!("&{SECRET_ITEM_A}"), SecretRun),
                    ]),
                    gpui::Menu::new(format!("P&{}", &SECRET_MENU_B[1..])).items(vec![
                        gpui::MenuItem::action(format!("&{SECRET_ITEM_B}"), OtherRun),
                    ]),
                ],
            );
        });
        draw(&mut visual);

        // 1. Enter via F10, move between menus with keyboard, leave via Escape.
        press_key(&mut visual, "f10");
        press_key(&mut visual, "right");
        press_key(&mut visual, "left");
        press_key(&mut visual, "escape");

        // 2. Enter via lone Alt tap, leave via second Alt tap.
        tap_alt(&mut visual);
        tap_alt(&mut visual);

        // 3. Enter via Alt-<letter> access key ('r' for P&rivateSecond...), leave via two Escapes.
        press_alt_char(&mut visual, "r", "r");
        press_key(&mut visual, "escape");
        press_key(&mut visual, "escape");

        // 4. Enter via F10, open menu, run item.
        press_key(&mut visual, "f10");
        press_key(&mut visual, "down");
        press_key(&mut visual, "enter");

        let spans = trace.groups();
        let events = trace.lines();
        let by_id: BTreeMap<u64, &TraceGroup> = spans.iter().map(|g| (g.id, g)).collect();

        for via in ["f10", "alt", "access-key"] {
            assert!(
                spans.iter().any(|span| {
                    span.name == "menu-bar-enter"
                        && span.level == Level::INFO
                        && field_of(&span.fields, "via") == Some(via)
                }),
                "missing INFO menu-bar-enter{{via={via}}} in {spans:#?}"
            );
        }

        assert!(
            spans.iter().any(|span| {
                span.name == "menu-open"
                    && field_of(&span.fields, "id") == Some("app-menu-1")
                    && ancestors(&by_id, span).contains(&"menu-bar-enter")
            }),
            "expected access-key menu-open for app-menu-1 inside menu-bar-enter in {spans:#?}"
        );

        assert!(
            events.iter().any(|event| {
                event.level == Level::TRACE
                    && field_of(&event.fields, "index").is_some()
                    && event.message.to_ascii_lowercase().contains("menu")
            }),
            "key movement in the menu bar must log at trace in {events:#?}"
        );

        let leave_events: Vec<_> = events
            .iter()
            .filter(|event| {
                event.level == Level::DEBUG && field_of(&event.fields, "reason").is_some() && {
                    let message = event.message.to_ascii_lowercase();
                    message.contains("left") || message.contains("bar")
                }
            })
            .collect();
        assert!(
            leave_events
                .iter()
                .any(|event| field_of(&event.fields, "reason") == Some("escape")),
            "leaving the bar via Escape must log at debug with reason=escape in {leave_events:#?}"
        );
        assert!(
            leave_events
                .iter()
                .any(|event| field_of(&event.fields, "reason") == Some("run")),
            "leaving the bar on keyboard item run must log at debug with reason=run in {leave_events:#?}"
        );
        assert!(
            leave_events.len() >= 4,
            "expected at least 4 debug leave events (escape, alt, escape, run), got {leave_events:#?}"
        );

        assert_eq!(ran.get(), 1, "keyboard item run should execute SecretRun");

        // Contract: no menu or item label (raw or stripped) appears in any log line.
        assert_trace_absent_ci(
            trace,
            &[
                SECRET_MENU_A,
                SECRET_MENU_B,
                SECRET_ITEM_A,
                SECRET_ITEM_B,
                "482910",
                "918273",
                "561234",
                "774512",
            ],
        );
    });
}
