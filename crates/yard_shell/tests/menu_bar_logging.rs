use gpui::{
    AppContext, IntoElement, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, ModifiersChangedEvent,
    PlatformInput, Render, Styled, SystemMenuType, TestAppContext, VisualTestContext, Window, div,
    px, size,
};
use std::{
    cell::Cell,
    collections::BTreeMap,
    rc::Rc,
    sync::{Arc, Mutex},
    time::Duration,
};
use tracing::{
    Level, Metadata, Subscriber,
    field::{Field, Visit},
    span,
    subscriber::Interest,
};
use yard_shell::{Bars, Extension, Shell};

gpui::actions!(menu_bar_logging_tests, [SecretRun, OtherRun]);

static TEST_LOCK: Mutex<()> = Mutex::new(());

struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

#[derive(Default)]
struct Fields(BTreeMap<String, String>);

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }
}

#[derive(Debug)]
struct Record {
    name: &'static str,
    level: Level,
    fields: BTreeMap<String, String>,
    spans: Vec<&'static str>,
}

impl Record {
    fn new(metadata: &Metadata<'static>, fields: Fields, spans: Vec<&'static str>) -> Self {
        Self {
            name: metadata.name(),
            level: *metadata.level(),
            fields: fields.0,
            spans,
        }
    }

    fn field(&self, key: &str) -> Option<&str> {
        self.fields.get(key).map(|value| value.trim_matches('"'))
    }
}

#[derive(Default)]
struct Capture {
    spans: Vec<Record>,
    events: Vec<Record>,
    entered: Vec<span::Id>,
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Capture>>);

impl Subscriber for Trace {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &span::Attributes<'_>) -> span::Id {
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        let mut capture = self.0.lock().unwrap();
        let active: Vec<_> = capture
            .entered
            .iter()
            .map(|id| capture.spans[id.into_u64() as usize - 1].name)
            .collect();
        capture
            .spans
            .push(Record::new(attributes.metadata(), fields, active));
        span::Id::from_u64(capture.spans.len() as u64)
    }

    fn record(&self, span: &span::Id, record: &span::Record<'_>) {
        let mut fields = Fields::default();
        record.record(&mut fields);
        self.0.lock().unwrap().spans[span.into_u64() as usize - 1]
            .fields
            .extend(fields.0);
    }

    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}

    fn enter(&self, span: &span::Id) {
        self.0.lock().unwrap().entered.push(span.clone());
    }

    fn exit(&self, span: &span::Id) {
        let mut capture = self.0.lock().unwrap();
        if let Some(pos) = capture.entered.iter().rposition(|id| id == span) {
            capture.entered.remove(pos);
        }
    }

    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        let mut capture = self.0.lock().unwrap();
        let active: Vec<_> = capture
            .entered
            .iter()
            .map(|id| capture.spans[id.into_u64() as usize - 1].name)
            .collect();
        capture
            .events
            .push(Record::new(event.metadata(), fields, active));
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

fn record_mentions(record: &Record, needle: &str) -> bool {
    let needle = needle.to_ascii_lowercase();
    record.name.to_ascii_lowercase().contains(&needle)
        || record.fields.iter().any(|(key, value)| {
            key.to_ascii_lowercase().contains(&needle)
                || value.to_ascii_lowercase().contains(&needle)
        })
}

#[gpui::test]
fn menu_bar_logs_build_open_and_run_without_menu_labels(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    const SECRET_MENU: &str = "private-menu-title-482910";
    const SECRET_ITEM: &str = "private-item-label-918273";
    const SECRET_SUBMENU: &str = "private-submenu-title-561234";
    const SECRET_SUB_ITEM: &str = "private-sub-item-label-774512";

    let ran = Rc::new(Cell::new(0usize));
    let (window, mut visual) = setup_window(cx, ran.clone());

    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();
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
    });

    let capture = trace.0.lock().unwrap();
    assert!(capture.entered.is_empty(), "unclosed spans remained");

    assert!(
        capture.spans.iter().any(|span| {
            span.name == "menu-bar-build"
                && span.level == Level::DEBUG
                && span.field("menus") == Some("2")
                && span.field("collapsed") == Some("false")
        }),
        "missing debug menu-bar-build{{menus=2, collapsed=false}} in {:#?}",
        capture.spans
    );
    assert!(
        capture.spans.iter().any(|span| {
            span.name == "menu-bar-build"
                && span.level == Level::DEBUG
                && span.field("menus") == Some("2")
                && span.field("collapsed") == Some("true")
        }),
        "missing debug menu-bar-build{{menus=2, collapsed=true}} in {:#?}",
        capture.spans
    );
    assert!(
        capture.spans.iter().any(|span| {
            span.name == "menu-open"
                && span.field("id") == Some("app-menu-0")
                && span.field("via") == Some("pointer")
        }),
        "missing menu-open{{id=app-menu-0, via=pointer}} in {:#?}",
        capture.spans
    );
    assert!(
        capture.spans.iter().any(|span| {
            span.name == "menu-open"
                && span.field("id") == Some("app-menu-1")
                && span.field("via") == Some("pointer")
        }),
        "missing menu-open{{id=app-menu-1, via=pointer}} in {:#?}",
        capture.spans
    );
    assert!(
        capture.spans.iter().any(|span| {
            span.name == "menu-run"
                && span.field("id") == Some("app-menu-0")
                && span.field("item") == Some("0")
        }),
        "missing menu-run{{id=app-menu-0, item=0}} in {:#?}",
        capture.spans
    );

    // Contract: no menu or item label appears in any log line throughout install and use.
    for record in capture.spans.iter().chain(&capture.events) {
        for secret in [SECRET_MENU, SECRET_ITEM, SECRET_SUBMENU, SECRET_SUB_ITEM] {
            assert!(
                !record_mentions(record, secret),
                "label {secret:?} leaked in {record:?}"
            );
        }
    }
}

#[gpui::test]
fn menu_bar_trace_nests_normalization_in_build_and_logs_enter_hover_and_leave(
    cx: &mut TestAppContext,
) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    let ran = Rc::new(Cell::new(0usize));
    let (_, mut visual) = setup_window(cx, ran.clone());

    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();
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
    });

    let capture = trace.0.lock().unwrap();
    assert!(capture.entered.is_empty(), "unclosed spans remained");

    assert!(
        capture.spans.iter().any(|span| {
            span.name == "menu-bar-enter"
                && span.level == Level::INFO
                && span.field("via") == Some("pointer")
        }),
        "missing INFO menu-bar-enter{{via=pointer}} in {:#?}",
        capture.spans
    );
    assert!(
        capture.spans.iter().any(|span| {
            span.name == "menu-open"
                && span.field("id") == Some("app-menu-0")
                && span.field("via") == Some("pointer")
                && span.spans.contains(&"menu-bar-enter")
        }),
        "expected initial menu-open to nest inside menu-bar-enter in {:#?}",
        capture.spans
    );
    assert!(
        !capture
            .spans
            .iter()
            .any(|span| span.name == "menu-bar-enter" && span.field("via") == Some("hover")),
        "hover switching while already in the bar must not open a new menu-bar-enter span: {:#?}",
        capture.spans
    );

    assert!(
        capture.events.iter().any(|event| {
            event.level == Level::TRACE
                && event.field("index") == Some("1")
                && event
                    .field("message")
                    .is_some_and(|message| message.to_ascii_lowercase().contains("menu"))
        }),
        "hover switching must log at trace in {:#?}",
        capture.events
    );

    let leave_events: Vec<&Record> = capture
        .events
        .iter()
        .filter(|event| {
            event.level == Level::DEBUG
                && event.field("reason").is_some()
                && event.field("message").is_some_and(|message| {
                    let message = message.to_ascii_lowercase();
                    message.contains("left") || message.contains("bar")
                })
        })
        .collect();
    assert!(
        leave_events
            .iter()
            .any(|event| event.field("reason") == Some("toggle")),
        "leaving the bar on toggle must log at debug with reason=toggle in {leave_events:#?}"
    );
    assert!(
        leave_events
            .iter()
            .any(|event| event.field("reason") == Some("run")),
        "leaving the bar on item run must log at debug with reason=run in {leave_events:#?}"
    );
    assert!(
        !leave_events
            .iter()
            .any(|event| event.field("reason") == Some("menu-bar-switch")),
        "switching menus on hover must not log leaving the bar: {leave_events:#?}"
    );

    let build_events: Vec<&Record> = capture
        .events
        .iter()
        .filter(|event| event.level == Level::DEBUG && event.spans.contains(&"menu-bar-build"))
        .collect();
    assert!(
        build_events
            .iter()
            .any(|event| record_mentions(event, "separator")),
        "separator normalization must log at debug inside menu-bar-build; got build events {build_events:#?}"
    );
    assert!(
        build_events
            .iter()
            .any(|event| record_mentions(event, "submenu")),
        "submenu normalization must log at debug inside menu-bar-build; got build events {build_events:#?}"
    );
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
        .0
        .lock()
        .unwrap()
        .spans
        .iter()
        .filter(|span| span.name == "menu-bar-enter")
        .map(|span| {
            assert_eq!(span.level, Level::INFO);
            span.field("via").expect("entry source").to_owned()
        })
        .collect()
}

#[gpui::test]
fn activation_alt_does_not_enter_bar_or_show_access_keys(cx: &mut TestAppContext) {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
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

    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();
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
            (entered, underlined, menu_bar_enter_vias(&trace)),
            (false, false, vec![]),
            "activation Alt must leave the bar idle with no access-key underlines or entry logs"
        );

        cx.executor().advance_clock(Duration::from_millis(249));
        tap_alt(&mut visual);
        visual.update(|window, cx| {
            let (_, root, _) = yard_shell::menu_bar_a11y_nodes(window, cx).expect("menu bar nodes");
            assert_eq!(root.active_descendant(), None);
        });
        assert!(menu_bar_enter_vias(&trace).is_empty());

        cx.executor().advance_clock(Duration::from_millis(1));
        tap_alt(&mut visual);
        visual.update(|window, cx| {
            let (_, root, items) =
                yard_shell::menu_bar_a11y_nodes(window, cx).expect("menu bar nodes");
            assert_eq!(root.active_descendant(), Some(items[0].0));
        });
        assert_eq!(menu_bar_enter_vias(&trace), ["alt"]);

        let (_, mut fresh_window) = open_window(cx);
        activate(&mut fresh_window);
        click(&mut fresh_window, "app-menu-0");
        assert_eq!(menu_bar_enter_vias(&trace), ["alt", "pointer"]);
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
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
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
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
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
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    const SECRET_MENU_A: &str = "PrivateFirst482910";
    const SECRET_MENU_B: &str = "PrivateSecond918273";
    const SECRET_ITEM_A: &str = "SecretAction561234";
    const SECRET_ITEM_B: &str = "SecretOther774512";

    let ran = Rc::new(Cell::new(0usize));
    let (_, mut visual) = setup_window(cx, ran.clone());

    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();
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
    });

    let capture = trace.0.lock().unwrap();
    assert!(capture.entered.is_empty(), "unclosed spans remained");

    for via in ["f10", "alt", "access-key"] {
        assert!(
            capture.spans.iter().any(|span| {
                span.name == "menu-bar-enter"
                    && span.level == Level::INFO
                    && span.field("via") == Some(via)
            }),
            "missing INFO menu-bar-enter{{via={via}}} in {:#?}",
            capture.spans
        );
    }

    assert!(
        capture.spans.iter().any(|span| {
            span.name == "menu-open"
                && span.field("id") == Some("app-menu-1")
                && span.spans.contains(&"menu-bar-enter")
        }),
        "expected access-key menu-open for app-menu-1 inside menu-bar-enter in {:#?}",
        capture.spans
    );

    assert!(
        capture.events.iter().any(|event| {
            event.level == Level::TRACE
                && event.field("index").is_some()
                && event
                    .field("message")
                    .is_some_and(|message| message.to_ascii_lowercase().contains("menu"))
        }),
        "key movement in the menu bar must log at trace in {:#?}",
        capture.events
    );

    let leave_events: Vec<&Record> = capture
        .events
        .iter()
        .filter(|event| {
            event.level == Level::DEBUG
                && event.field("reason").is_some()
                && event.field("message").is_some_and(|message| {
                    let message = message.to_ascii_lowercase();
                    message.contains("left") || message.contains("bar")
                })
        })
        .collect();
    assert!(
        leave_events
            .iter()
            .any(|event| event.field("reason") == Some("escape")),
        "leaving the bar via Escape must log at debug with reason=escape in {leave_events:#?}"
    );
    assert!(
        leave_events
            .iter()
            .any(|event| event.field("reason") == Some("run")),
        "leaving the bar on keyboard item run must log at debug with reason=run in {leave_events:#?}"
    );
    assert!(
        leave_events.len() >= 4,
        "expected at least 4 debug leave events (escape, alt, escape, run), got {leave_events:#?}"
    );

    assert_eq!(ran.get(), 1, "keyboard item run should execute SecretRun");

    // Contract: no menu or item label (raw or stripped) appears in any log line.
    for record in capture.spans.iter().chain(&capture.events) {
        for secret in [
            SECRET_MENU_A,
            SECRET_MENU_B,
            SECRET_ITEM_A,
            SECRET_ITEM_B,
            "482910",
            "918273",
            "561234",
            "774512",
        ] {
            assert!(
                !record_mentions(record, secret),
                "label {secret:?} leaked in {record:?}"
            );
        }
    }
}
