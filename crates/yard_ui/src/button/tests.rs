use super::*;
use crate::{Assets, IconName, IconSize, TextColor, v_flex};
use gpui::{AppContext, InteractiveElement, IntoElement, ParentElement, Styled, div};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
};

type ClickLog = Rc<RefCell<Vec<&'static str>>>;
type RecordedModifiers = Rc<RefCell<Vec<gpui::Modifiers>>>;

const STYLES: [ButtonStyle; 8] = [
    ButtonStyle::Filled,
    ButtonStyle::Tinted(TintColor::Accent),
    ButtonStyle::Tinted(TintColor::Error),
    ButtonStyle::Tinted(TintColor::Warning),
    ButtonStyle::Tinted(TintColor::Success),
    ButtonStyle::Outlined,
    ButtonStyle::Subtle,
    ButtonStyle::Transparent,
];
const SIZES: [ButtonSize; 5] = [
    ButtonSize::Large,
    ButtonSize::Medium,
    ButtonSize::Default,
    ButtonSize::Compact,
    ButtonSize::None,
];
const SHAPES: [IconButtonShape; 2] = [IconButtonShape::Square, IconButtonShape::Wide];

#[test]
fn the_defaults_are_subtle_accent_default_and_wide() {
    assert_eq!(ButtonStyle::default(), ButtonStyle::Subtle);
    assert_eq!(TintColor::default(), TintColor::Accent);
    assert_eq!(ButtonSize::default(), ButtonSize::Default);
    assert_eq!(IconButtonShape::default(), IconButtonShape::Wide);
}

#[test]
fn every_button_size_gives_the_contracts_rems() {
    assert_eq!(ButtonSize::Large.rems(), gpui::rems(2.));
    assert_eq!(ButtonSize::Medium.rems(), gpui::rems(1.75));
    assert_eq!(ButtonSize::Default.rems(), gpui::rems(1.375));
    assert_eq!(ButtonSize::Compact.rems(), gpui::rems(1.125));
    assert_eq!(ButtonSize::None.rems(), gpui::rems(1.));
}

// A window whose app has the bundled assets, so each icon's file is really
// loaded when an icon button paints.
fn draw_in_a_window_with_assets(view: impl gpui::Render + 'static) {
    let mut cx = gpui::HeadlessAppContext::with_asset_source(
        Arc::new(gpui::NoopTextSystem),
        Arc::new(Assets),
    );
    cx.update(crate::init);
    let window = cx
        .open_window(gpui::size(gpui::px(1024.), gpui::px(768.)), |_, cx| {
            cx.new(|_| view)
        })
        .unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        window.refresh();
        let _ = window.draw(cx);
    })
    .unwrap();
}

struct Buttons;

impl gpui::Render for Buttons {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let mut children = Vec::new();
        let mut id = 0usize;
        for style in STYLES {
            for size in SIZES {
                for icons in 0..4 {
                    let button = Button::new(("button", id), "Label").style(style).size(size);
                    id += 1;
                    children.push(
                        match icons {
                            0 => button,
                            1 => button.start_icon(IconName::Check),
                            2 => button.end_icon(IconName::Plus),
                            _ => button.start_icon(IconName::Check).end_icon(IconName::Plus),
                        }
                        .into_any_element(),
                    );
                }
            }
            children.push(
                Button::new(("disabled", id), "Label")
                    .style(style)
                    .disabled(true)
                    .into_any_element(),
            );
            id += 1;
            children.push(
                Button::new(("toggled", id), "Label")
                    .toggle_state(true)
                    .selected_style(style)
                    .into_any_element(),
            );
            id += 1;
        }
        v_flex().children(children)
    }
}

#[test]
fn every_style_size_and_state_of_button_draws_in_a_window_with_assets() {
    draw_in_a_window_with_assets(Buttons);
}

struct IconButtons;

impl gpui::Render for IconButtons {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let mut children = Vec::new();
        let mut id = 0usize;
        for shape in SHAPES {
            for style in STYLES {
                for size in SIZES {
                    children.push(
                        IconButton::new(("icon_button", id), IconName::Check)
                            .shape(shape)
                            .style(style)
                            .size(size)
                            .into_any_element(),
                    );
                    id += 1;
                }
            }
        }
        children.push(
            IconButton::new("disabled", IconName::Warning)
                .disabled(true)
                .into_any_element(),
        );
        children.push(
            IconButton::new("toggled", IconName::Check)
                .toggle_state(true)
                .selected_style(ButtonStyle::Tinted(TintColor::Accent))
                .into_any_element(),
        );
        children.push(
            IconButton::new("sized", IconName::Info)
                .shape(IconButtonShape::Square)
                .icon_size(IconSize::XLarge)
                .icon_color(TextColor::Warning)
                .into_any_element(),
        );
        v_flex().children(children)
    }
}

#[test]
fn every_shape_style_and_state_of_icon_button_draws_in_a_window_with_assets() {
    draw_in_a_window_with_assets(IconButtons);
}

// Draws a frame so `debug_bounds` sees the wrapped element, then clicks its center.
fn click_center(cx: &mut gpui::VisualTestContext, selector: &'static str) {
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let bounds = cx.debug_bounds(selector).expect(selector);
    cx.simulate_click(bounds.center(), gpui::Modifiers::default());
}

struct Clicker {
    clicks: Rc<Cell<usize>>,
}

impl gpui::Render for Clicker {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let clicks = self.clicks.clone();
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .debug_selector(|| "CLICKER".into())
            .child(Button::new("clicker", "Click me").on_click(move |_, _| {
                clicks.set(clicks.get() + 1);
            }))
    }
}

#[gpui::test]
fn a_click_on_a_button_calls_on_click_once(cx: &mut gpui::TestAppContext) {
    cx.update(crate::init);
    let clicks = Rc::new(Cell::new(0));
    let counted = clicks.clone();
    let (_view, cx) = cx.add_window_view(move |_, _| Clicker { clicks: counted });
    click_center(cx, "CLICKER");
    assert_eq!(clicks.get(), 1);
}

struct IconClicker {
    clicks: Rc<Cell<usize>>,
}

impl gpui::Render for IconClicker {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let clicks = self.clicks.clone();
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .debug_selector(|| "ICON_CLICKER".into())
            .child(
                IconButton::new("icon_clicker", IconName::Check).on_click(move |_, _| {
                    clicks.set(clicks.get() + 1);
                }),
            )
    }
}

#[gpui::test]
fn a_click_on_an_icon_button_calls_on_click_once(cx: &mut gpui::TestAppContext) {
    cx.update(crate::init);
    let clicks = Rc::new(Cell::new(0));
    let counted = clicks.clone();
    let (_view, cx) = cx.add_window_view(move |_, _| IconClicker { clicks: counted });
    click_center(cx, "ICON_CLICKER");
    assert_eq!(clicks.get(), 1);
}

struct Disabled {
    clicks: Rc<Cell<usize>>,
}

impl gpui::Render for Disabled {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let button = self.clicks.clone();
        let icon = self.clicks.clone();
        v_flex()
            .size_full()
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .debug_selector(|| "DISABLED_BUTTON".into())
                    .child(
                        Button::new("disabled_button", "Nope")
                            .disabled(true)
                            .on_click(move |_, _| {
                                button.set(button.get() + 1);
                            }),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .debug_selector(|| "DISABLED_ICON".into())
                    .child(
                        IconButton::new("disabled_icon", IconName::Check)
                            .disabled(true)
                            .on_click(move |_, _| {
                                icon.set(icon.get() + 1);
                            }),
                    ),
            )
    }
}

#[gpui::test]
fn a_click_on_a_disabled_button_calls_nothing(cx: &mut gpui::TestAppContext) {
    cx.update(crate::init);
    let clicks = Rc::new(Cell::new(0));
    let counted = clicks.clone();
    let (_view, cx) = cx.add_window_view(move |_, _| Disabled { clicks: counted });
    click_center(cx, "DISABLED_BUTTON");
    click_center(cx, "DISABLED_ICON");
    assert_eq!(clicks.get(), 0);
}

struct Toggle {
    on: bool,
    handle: gpui::WeakEntity<Toggle>,
}

impl gpui::Render for Toggle {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let handle = self.handle.clone();
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .debug_selector(|| "TOGGLE".into())
            .child(
                IconButton::new("toggle", IconName::Check)
                    .toggle_state(self.on)
                    .on_click(move |_, cx| {
                        handle
                            .update(cx, |this, cx| {
                                this.on = !this.on;
                                cx.notify();
                            })
                            .unwrap();
                    }),
            )
    }
}

#[gpui::test]
fn a_view_toggling_an_icon_button_sees_its_state_flip(cx: &mut gpui::TestAppContext) {
    cx.update(crate::init);
    let (view, cx) = cx.add_window_view(|_, cx| Toggle {
        on: false,
        handle: cx.weak_entity(),
    });
    click_center(cx, "TOGGLE");
    assert!(view.read_with(cx, |this, _| this.on));
    click_center(cx, "TOGGLE");
    assert!(!view.read_with(cx, |this, _| this.on));
}

struct Blank;

impl gpui::Render for Blank {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
    }
}

#[derive(Default)]
struct TraceFields(String);

impl tracing::field::Visit for TraceFields {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        use std::fmt::Write;
        write!(self.0, " {}={value}", field.name()).unwrap();
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        use std::fmt::Write;
        write!(self.0, " {}={value:?}", field.name()).unwrap();
    }
}

// The callback-order test also clicks a loading button without a subscriber.
static TRACE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Default)]
struct TraceCapture(Arc<Mutex<Vec<String>>>);

impl tracing::Subscriber for TraceCapture {
    fn register_callsite(
        &self,
        _: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::sometimes()
    }

    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = TraceFields::default();
        event.record(&mut fields);
        self.0
            .lock()
            .unwrap()
            .push(format!("{}{}", event.metadata().level(), fields.0));
    }

    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

// YARD#165 item 5a: accessibility Click part of test 3 (kept in-crate so Button needs no
// public test API; expects `#[cfg(test)] pub(crate) fn a11y_click_for_test(&self, &mut Window, &mut App)`).
#[gpui::test]
fn a_loading_buttons_accessibility_click_does_nothing_and_logs_refusal(
    cx: &mut gpui::TestAppContext,
) {
    let _guard = TRACE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    cx.update(crate::init);
    let clicks = Rc::new(Cell::new(0usize));
    let counted = clicks.clone();
    let button = Button::new("loading-a11y", "Saving…")
        .loading(true)
        .on_click(move |_, _| {
            counted.set(counted.get() + 1);
        });
    let trace = TraceCapture::default();
    let (_view, cx) = cx.add_window_view(|_, _| Blank);
    tracing::subscriber::with_default(trace.clone(), || {
        cx.update(|window, cx| {
            button.a11y_click_for_test(window, cx);
        });
    });
    assert_eq!(
        clicks.get(),
        0,
        "accessibility Click on a loading button must not call on_click"
    );
    let lines = trace.0.lock().unwrap();
    assert!(
        lines.iter().any(|line| {
            line.starts_with("TRACE ")
                && line.contains("button action refused")
                && (line.contains("reason=loading") || line.contains("reason=\"loading\""))
        }),
        "expected TRACE 'button action refused' with reason=\"loading\", got: {lines:?}"
    );
}

fn click_center_with(
    cx: &mut gpui::VisualTestContext,
    selector: &'static str,
    modifiers: gpui::Modifiers,
) {
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let bounds = cx.debug_bounds(selector).expect(selector);
    cx.simulate_click(bounds.center(), modifiers);
}

fn press_key(cx: &mut gpui::VisualTestContext, key: &str) {
    let os = cx.read(|cx| cx.platform_info().os);
    let keystroke = gpui::Keystroke::parse_with_os(key, os)
        .unwrap_or_else(|err| panic!("invalid keystroke {key:?}: {err}"))
        .with_simulated_ime();
    cx.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    cx.simulate_event(gpui::KeyUpEvent { keystroke });
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

struct EventClicker {
    focus: FocusHandle,
    modifiers: RecordedModifiers,
}

impl gpui::Render for EventClicker {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let modifiers = self.modifiers.clone();
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div().debug_selector(|| "EVENT_CLICKER".into()).child(
                    Button::new("event-clicker", "Run")
                        .with_focus_handle(self.focus.clone())
                        .on_click_event(move |event, _, _| {
                            modifiers.borrow_mut().push(event.modifiers());
                        }),
                ),
            )
    }
}

#[gpui::test]
fn on_click_event_reports_the_modifiers(cx: &mut gpui::TestAppContext) {
    cx.update(crate::init);
    let modifiers: RecordedModifiers = Rc::new(RefCell::new(Vec::new()));
    let recorded = modifiers.clone();
    let (view, cx) = cx.add_window_view(move |_, cx| EventClicker {
        focus: cx.focus_handle().tab_stop(true),
        modifiers: recorded,
    });
    let focus = view.read_with(cx, |this, _| this.focus.clone());

    // Pointer click with Shift reports shift == true.
    let shift = gpui::Modifiers {
        shift: true,
        ..gpui::Modifiers::default()
    };
    click_center_with(cx, "EVENT_CLICKER", shift);
    assert_eq!(modifiers.borrow().as_slice(), &[shift]);

    // Keyboard Enter and Space report default modifiers.
    cx.update(|window, cx| {
        window.activate_window();
        focus.focus(window, cx);
        window.refresh();
        window.draw(cx).clear(cx);
    });
    press_key(cx, "enter");
    assert_eq!(
        modifiers.borrow().as_slice(),
        &[shift, gpui::Modifiers::default()]
    );
    press_key(cx, "space");
    assert_eq!(
        modifiers.borrow().as_slice(),
        &[
            shift,
            gpui::Modifiers::default(),
            gpui::Modifiers::default()
        ]
    );

    // Accessibility Click via a11y_click_for_test passes a default ClickEvent.
    let a11y_modifiers = modifiers.clone();
    let button = Button::new("event-a11y", "Run").on_click_event(move |event, _, _| {
        a11y_modifiers.borrow_mut().push(event.modifiers());
    });
    cx.update(|window, cx| {
        button.a11y_click_for_test(window, cx);
    });
    assert_eq!(
        modifiers.borrow().as_slice(),
        &[
            shift,
            gpui::Modifiers::default(),
            gpui::Modifiers::default(),
            gpui::Modifiers::default(),
        ]
    );
}

struct LegacyClicker {
    focus: FocusHandle,
    clicks: Rc<Cell<usize>>,
}

impl gpui::Render for LegacyClicker {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let clicks = self.clicks.clone();
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div().debug_selector(|| "LEGACY_CLICKER".into()).child(
                    Button::new("legacy-clicker", "Apply")
                        .with_focus_handle(self.focus.clone())
                        .on_click(move |_, _| {
                            clicks.set(clicks.get() + 1);
                        }),
                ),
            )
    }
}

#[gpui::test]
fn the_old_on_click_still_works(cx: &mut gpui::TestAppContext) {
    cx.update(crate::init);
    let clicks = Rc::new(Cell::new(0usize));
    let counted = clicks.clone();
    let (view, cx) = cx.add_window_view(move |_, cx| LegacyClicker {
        focus: cx.focus_handle().tab_stop(true),
        clicks: counted,
    });
    let focus = view.read_with(cx, |this, _| this.focus.clone());

    click_center(cx, "LEGACY_CLICKER");
    assert_eq!(clicks.get(), 1);

    cx.update(|window, cx| {
        window.activate_window();
        focus.focus(window, cx);
        window.refresh();
        window.draw(cx).clear(cx);
    });
    press_key(cx, "enter");
    assert_eq!(clicks.get(), 2);

    let a11y_clicks = clicks.clone();
    let button = Button::new("legacy-a11y", "Apply").on_click(move |_, _| {
        a11y_clicks.set(a11y_clicks.get() + 1);
    });
    cx.update(|window, cx| {
        button.a11y_click_for_test(window, cx);
    });
    assert_eq!(clicks.get(), 3);
}

struct BothCallbacks {
    log: ClickLog,
}

impl gpui::Render for BothCallbacks {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let first_old = self.log.clone();
        let first_event = self.log.clone();
        let second_event = self.log.clone();
        let second_old = self.log.clone();
        let loading_old = self.log.clone();
        let loading_event = self.log.clone();
        let disabled_event = self.log.clone();
        let disabled_old = self.log.clone();
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_2()
            .child(
                div().debug_selector(|| "EVENT_LAST".into()).child(
                    Button::new("event-last", "Event last")
                        .on_click(move |_, _| first_old.borrow_mut().push("old"))
                        .on_click_event(move |_, _, _| first_event.borrow_mut().push("event")),
                ),
            )
            .child(
                div().debug_selector(|| "OLD_LAST".into()).child(
                    Button::new("old-last", "Old last")
                        .on_click_event(move |_, _, _| second_event.borrow_mut().push("event"))
                        .on_click(move |_, _| second_old.borrow_mut().push("old")),
                ),
            )
            .child(
                div().debug_selector(|| "LOADING_BOTH".into()).child(
                    Button::new("loading-both", "Loading")
                        .on_click(move |_, _| loading_old.borrow_mut().push("loading-old"))
                        .on_click_event(move |_, _, _| {
                            loading_event.borrow_mut().push("loading-event");
                        })
                        .loading(true),
                ),
            )
            .child(
                div().debug_selector(|| "DISABLED_BOTH".into()).child(
                    Button::new("disabled-both", "Disabled")
                        .on_click_event(move |_, _, _| {
                            disabled_event.borrow_mut().push("disabled-event");
                        })
                        .on_click(move |_, _| disabled_old.borrow_mut().push("disabled-old"))
                        .disabled(true),
                ),
            )
    }
}

#[gpui::test]
fn the_last_click_callback_set_is_the_one_called(cx: &mut gpui::TestAppContext) {
    let _guard = TRACE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    cx.update(crate::init);
    let log: ClickLog = Rc::new(RefCell::new(Vec::new()));
    let view_log = log.clone();
    let (_view, cx) = cx.add_window_view(move |_, _| BothCallbacks { log: view_log });

    click_center(cx, "EVENT_LAST");
    assert_eq!(log.borrow().as_slice(), &["event"]);
    log.borrow_mut().clear();

    click_center(cx, "OLD_LAST");
    assert_eq!(log.borrow().as_slice(), &["old"]);
    log.borrow_mut().clear();

    click_center(cx, "LOADING_BOTH");
    click_center(cx, "DISABLED_BOTH");
    assert!(
        log.borrow().is_empty(),
        "loading and disabled buttons must call neither callback: {:?}",
        log.borrow()
    );

    let event_last_old = log.clone();
    let event_last_event = log.clone();
    let event_last = Button::new("event-last-a11y", "Event last")
        .on_click(move |_, _| event_last_old.borrow_mut().push("old"))
        .on_click_event(move |_, _, _| event_last_event.borrow_mut().push("event"));

    let old_last_event = log.clone();
    let old_last_old = log.clone();
    let old_last = Button::new("old-last-a11y", "Old last")
        .on_click_event(move |_, _, _| old_last_event.borrow_mut().push("event"))
        .on_click(move |_, _| old_last_old.borrow_mut().push("old"));

    let loading_old = log.clone();
    let loading_event = log.clone();
    let loading = Button::new("loading-both-a11y", "Loading")
        .on_click(move |_, _| loading_old.borrow_mut().push("loading-old"))
        .on_click_event(move |_, _, _| loading_event.borrow_mut().push("loading-event"))
        .loading(true);

    let disabled_event = log.clone();
    let disabled_old = log.clone();
    let disabled = Button::new("disabled-both-a11y", "Disabled")
        .on_click_event(move |_, _, _| disabled_event.borrow_mut().push("disabled-event"))
        .on_click(move |_, _| disabled_old.borrow_mut().push("disabled-old"))
        .disabled(true);

    cx.update(|window, cx| {
        event_last.a11y_click_for_test(window, cx);
        old_last.a11y_click_for_test(window, cx);
        loading.a11y_click_for_test(window, cx);
        disabled.a11y_click_for_test(window, cx);
    });
    assert_eq!(log.borrow().as_slice(), &["event", "old"]);
}
