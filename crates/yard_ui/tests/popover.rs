#[allow(dead_code)]
#[path = "support/menu.rs"]
mod support;

use gpui::{
    App, FocusHandle, InteractiveElement, IntoElement, ParentElement, SharedString, Styled,
    TestAppContext, Window, px,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{Arc, Mutex},
};
use support::{Card, Fixture, button, popover};
use yard_ui::{Dropdown, Menu, MenuButton, Popover, PopoverTrigger};

static TRACE_LOCK: Mutex<()> = Mutex::new(());

struct OpenSpan {
    name: &'static str,
    id: Option<String>,
}

#[derive(Clone, Default)]
struct OpenTrace {
    spans: Arc<Mutex<Vec<OpenSpan>>>,
}

#[derive(Default)]
struct IdVisitor(Option<String>);

impl tracing::field::Visit for IdVisitor {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "id" {
            self.0 = Some(value.to_owned());
        }
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "id" {
            self.0 = Some(format!("{value:?}").trim_matches('"').to_owned());
        }
    }
}

impl tracing::Subscriber for OpenTrace {
    fn register_callsite(
        &self,
        _: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::sometimes()
    }

    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let name = attributes.metadata().name();
        if matches!(name, "popover-open" | "menu-open") {
            let mut id = IdVisitor::default();
            attributes.record(&mut id);
            self.spans.lock().unwrap().push(OpenSpan { name, id: id.0 });
        }
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, _: &tracing::Event<'_>) {}
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

impl OpenTrace {
    fn opens(&self, name: &'static str) -> Vec<Option<String>> {
        self.spans
            .lock()
            .unwrap()
            .iter()
            .filter(|span| span.name == name)
            .map(|span| span.id.clone())
            .collect()
    }
}

fn step_frames(fixture: &mut Fixture, frames: usize) {
    for _ in 0..frames {
        fixture.visual.run_until_parked();
        fixture.visual.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });
        fixture.visual.run_until_parked();
    }
}

fn mount_and_trace<E: IntoElement + 'static>(
    cx: &mut TestAppContext,
    build: impl Fn() -> E + 'static,
) -> (Fixture, FocusHandle, OpenTrace) {
    let mounted = Rc::new(Cell::new(false));
    let flag = mounted.clone();
    let mut fixture = Fixture::open(cx, move |host, _, _| {
        let content = flag.get().then(|| {
            gpui::div()
                .absolute()
                .top(px(12.))
                .left(px(200.))
                .child(build())
        });
        gpui::div()
            .size_full()
            .relative()
            .child(support::target(host, "Archive"))
            .children(content)
            .into_any_element()
    });
    let initial_focus = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.target.clone());
    assert_eq!(fixture.focused(), Some(initial_focus.clone()));
    let trace = OpenTrace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();
        mounted.set(true);
        step_frames(&mut fixture, 4);
    });
    (fixture, initial_focus, trace)
}

fn close_fixture(cx: &mut TestAppContext, mut fixture: Fixture) {
    fixture.visual.update(|window, _| window.remove_window());
    drop(fixture);
    cx.update(|_| {});
}

struct ObservedTrigger {
    inner: yard_ui::Button,
    label: Rc<RefCell<Option<SharedString>>>,
    expanded: Rc<Cell<Option<bool>>>,
}

impl IntoElement for ObservedTrigger {
    type Element = <yard_ui::Button as IntoElement>::Element;

    fn into_element(self) -> Self::Element {
        self.inner.into_element()
    }
}

impl PopoverTrigger for ObservedTrigger {
    fn popover_label(&self) -> SharedString {
        self.inner.popover_label()
    }

    fn popover_focus(&self, window: &mut Window, cx: &mut App) -> FocusHandle {
        self.inner.popover_focus(window, cx)
    }

    fn render_popover_trigger(
        self,
        expanded: bool,
        open: impl Fn(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        *self.label.borrow_mut() = Some(self.inner.label());
        self.expanded.set(Some(expanded));
        self.inner
            .render_popover_trigger(expanded, open, window, cx)
    }
}

#[gpui::test]
fn popover_anchors_focuses_and_dismisses_for_escape_outside_click_and_view_event(
    cx: &mut TestAppContext,
) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    use gpui::AppContext;

    let card = Rc::new(RefCell::new(None));
    let rendered = card.clone();
    let observed_label = Rc::new(RefCell::new(None));
    let observed_expanded = Rc::new(Cell::new(None));
    let label_slot = observed_label.clone();
    let expanded_slot = observed_expanded.clone();
    let mut fixture = Fixture::open(cx, move |_, _, _| {
        let rendered = rendered.clone();
        let label_slot = label_slot.clone();
        let expanded_slot = expanded_slot.clone();
        gpui::div()
            .absolute()
            .top(px(12.))
            .left(px(235.))
            .debug_selector(|| "popover-trigger-host".into())
            .child(Popover::new(
                "preview-popover",
                ObservedTrigger {
                    inner: yard_ui::Button::new("preview-trigger", "Preview"),
                    label: label_slot,
                    expanded: expanded_slot,
                },
                move |_, cx| {
                    let entity = cx.new(|cx| Card(cx.focus_handle()));
                    *rendered.borrow_mut() = Some(entity.clone());
                    entity
                },
            ))
            .into_any_element()
    });
    let trigger = fixture.bounds("popover-trigger-host");
    assert_eq!(observed_label.borrow().as_deref(), Some("Preview"));
    assert_eq!(observed_expanded.get(), Some(false));
    fixture.click("popover-trigger-host");
    let first = card.borrow().as_ref().unwrap().clone();
    let content = fixture.bounds("popover-card");
    assert!((content.left() - trigger.left()).abs() <= px(20.));
    assert!(content.top() >= trigger.bottom());
    assert_eq!(
        fixture.focused(),
        Some(first.read_with(&fixture.visual, |card, _| card.0.clone()))
    );
    assert_eq!(observed_expanded.get(), Some(true));
    fixture.key("escape");
    assert!(fixture.visual.debug_bounds("popover-card").is_none());
    assert_eq!(observed_expanded.get(), Some(false));
    let returned_to = fixture.focused().expect("trigger was refocused");
    assert_ne!(
        returned_to,
        first.read_with(&fixture.visual, |card, _| card.0.clone())
    );

    fixture.click("popover-trigger-host");
    let current = card.borrow().as_ref().unwrap().clone();
    fixture
        .visual
        .update(|_, cx| current.update(cx, |_: &mut Card, cx| cx.emit(gpui::DismissEvent)));
    fixture.draw();
    assert!(fixture.visual.debug_bounds("popover-card").is_none());
    assert_eq!(fixture.focused(), Some(returned_to));
    assert_eq!(observed_expanded.get(), Some(false));

    fixture.click("popover-trigger-host");
    fixture.click("outside");
    assert!(fixture.visual.debug_bounds("popover-card").is_none());
    let outside = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.outside.clone());
    assert_eq!(fixture.focused(), Some(outside));
}

#[gpui::test]
fn opening_menu_and_popover_replaces_each_in_both_directions(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let card = Rc::new(RefCell::new(None));
    let mut fixture = Fixture::open(cx, move |host, _, _| {
        gpui::div()
            .size_full()
            .relative()
            .child(button(host))
            .child(popover(card.clone()))
            .into_any_element()
    });
    fixture.click("popover-trigger-host");
    fixture.bounds("popover-card");
    fixture.click("menu-button-host");
    fixture.bounds("menu-surface");
    assert!(fixture.visual.debug_bounds("popover-card").is_none());
    fixture.click("popover-trigger-host");
    fixture.bounds("popover-card");
    assert!(fixture.visual.debug_bounds("menu-surface").is_none());
}

#[gpui::test]
fn tab_crosses_popover_trigger_in_one_stop(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let card = Rc::new(RefCell::new(None));
    let mut fixture = Fixture::open(cx, move |host, _, _| {
        gpui::div()
            .size_full()
            .relative()
            .child(support::target(host, "Archive"))
            .child(popover(card.clone()))
            .into_any_element()
    });
    let outside = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.outside.clone());
    fixture.visual.update(|window, cx| window.focus_next(cx));
    fixture.draw();
    assert_ne!(
        fixture.focused(),
        Some(outside.clone()),
        "first stop is Preview"
    );
    fixture.visual.update(|window, cx| window.focus_next(cx));
    fixture.draw();
    assert_eq!(fixture.focused(), Some(outside), "second stop is Outside");
}

#[gpui::test]
fn closing_popover_refocuses_the_drawn_trigger(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let card = Rc::new(RefCell::new(None));
    let mut fixture = Fixture::open(cx, move |_, _, _| popover(card.clone()).into_any_element());
    fixture.click("popover-trigger-host");
    fixture.key("escape");
    assert!(
        fixture
            .visual
            .update(|window, _| window.last_input_was_keyboard())
    );
    assert!(
        fixture.ring("popover-trigger-host"),
        "refocused Preview button should draw the focus ring"
    );
}

#[gpui::test]
fn popover_trigger_does_not_open_on_down(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let card = Rc::new(RefCell::new(None));
    let mut fixture = Fixture::open(cx, move |_, _, _| popover(card.clone()).into_any_element());
    fixture.click("popover-trigger-host");
    fixture.key("escape");
    assert!(fixture.visual.debug_bounds("popover-card").is_none());
    fixture.key("down");
    assert!(fixture.visual.debug_bounds("popover-card").is_none());
}

struct CardWithChild {
    root: gpui::FocusHandle,
    child: gpui::FocusHandle,
}

impl gpui::EventEmitter<gpui::DismissEvent> for CardWithChild {}

impl gpui::Focusable for CardWithChild {
    fn focus_handle(&self, _: &gpui::App) -> gpui::FocusHandle {
        self.root.clone()
    }
}

impl gpui::Render for CardWithChild {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().id("card-root").track_focus(&self.root).child(
            gpui::div()
                .id("card-child")
                .track_focus(&self.child)
                .child("Child"),
        )
    }
}

#[gpui::test]
fn popover_preserves_child_focus_chosen_by_view_builder(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    use gpui::AppContext;

    let focused_child = Rc::new(RefCell::new(None));
    let observed = focused_child.clone();
    let mut fixture = Fixture::open(cx, move |_, _, _| {
        let observed = observed.clone();
        gpui::div()
            .absolute()
            .top(px(12.))
            .left(px(235.))
            .debug_selector(|| "child-focus-trigger".into())
            .child(Popover::new(
                "child-focus-popover",
                yard_ui::Button::new("child-focus-button", "Preview"),
                move |window, cx| {
                    cx.new(|cx| {
                        let child = cx.focus_handle().tab_stop(true);
                        child.focus(window, cx);
                        *observed.borrow_mut() = Some(child.clone());
                        CardWithChild {
                            root: cx.focus_handle(),
                            child,
                        }
                    })
                },
            ))
            .into_any_element()
    });
    fixture.click("child-focus-trigger");
    assert_eq!(fixture.focused(), focused_child.borrow().clone());
}

fn assert_popover_id_released_on_window_close(cx: &mut TestAppContext, open: bool) {
    use gpui::AppContext;
    use std::{path::Path, sync::Arc};

    let id: Arc<Path> = Arc::from(Path::new("preview/global-lifetime-test"));
    let weak_id = Arc::downgrade(&id);
    let mut fixture = Fixture::open(cx, move |_, _, _| {
        gpui::div()
            .absolute()
            .top(px(12.))
            .left(px(235.))
            .debug_selector(|| "lifetime-trigger".into())
            .child(Popover::new(
                id.clone(),
                yard_ui::Button::new("lifetime-preview", "Preview"),
                |_, cx| cx.new(|cx| Card(cx.focus_handle())),
            ))
            .into_any_element()
    });
    assert!(weak_id.upgrade().is_some());
    if open {
        fixture.click("lifetime-trigger");
        fixture.bounds("popover-card");
    }
    fixture.visual.update(|window, _| window.remove_window());
    drop(fixture);
    // Dropping `fixture.root` only queues `Host` in GPUI's `dropped_entity_ids`;
    // run an update to flush effects so `Host` (and its closure owning `id`) is dropped.
    cx.update(|_| {});
    cx.run_until_parked();
    assert!(cx.windows().is_empty());
    assert!(
        weak_id.upgrade().is_none(),
        "a closed window still owns the trigger id"
    );
}

#[gpui::test]
fn closing_window_releases_rendered_popover_trigger_ids(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    assert_popover_id_released_on_window_close(cx, false);
}

#[gpui::test]
fn closing_window_releases_open_popover_trigger_ids(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    assert_popover_id_released_on_window_close(cx, true);
}

#[gpui::test]
fn right_clicking_context_target_while_popover_is_open_restores_live_focus_on_escape(
    cx: &mut TestAppContext,
) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let card = Rc::new(RefCell::new(None));
    let mut fixture = Fixture::open(cx, move |host, _, _| {
        gpui::div()
            .size_full()
            .relative()
            .child(support::target(host, "Archive"))
            .child(popover(card.clone()))
            .into_any_element()
    });
    let target_focus = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.target.clone());

    // Focus the popover trigger first so pre-overlay focus and popover origin agree.
    fixture.click("popover-trigger-host");
    fixture.key("escape");
    let trigger_focus = fixture.focused().expect("popover trigger focused");

    fixture.click("popover-trigger-host");
    fixture.bounds("popover-card");
    let popover_focus = fixture.focused().expect("popover content focused");
    assert_ne!(popover_focus, trigger_focus);
    assert_ne!(popover_focus, target_focus);

    let at = fixture.bounds("context-target").center();
    fixture.right_click(at, gpui::Modifiers::default());
    assert!(fixture.visual.debug_bounds("popover-card").is_none());
    fixture.bounds("menu-surface");

    fixture.key("escape");
    assert!(fixture.visual.debug_bounds("menu-surface").is_none());
    let after = fixture
        .focused()
        .expect("focus must not be lost after closing context menu");
    assert_ne!(
        after, popover_focus,
        "focus landed on the closed popover's dead handle"
    );
    assert!(
        after == trigger_focus || after == target_focus,
        "expected focus on pre-popover trigger or right-clicked target, got {after:?}"
    );
}

struct InputCard {
    focus: gpui::FocusHandle,
    input: gpui::Entity<yard_ui::TextInput>,
    input_bounds: Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
}

impl gpui::EventEmitter<gpui::DismissEvent> for InputCard {}

impl gpui::Focusable for InputCard {
    fn focus_handle(&self, _: &gpui::App) -> gpui::FocusHandle {
        self.focus.clone()
    }
}

impl gpui::Render for InputCard {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let input_bounds = self.input_bounds.clone();
        gpui::div()
            .on_children_prepainted(move |children, _, _| {
                if let Some(first) = children.first() {
                    input_bounds.set(*first);
                }
            })
            .id("input-popover-card")
            .debug_selector(|| "input-popover-card".into())
            .track_focus(&self.focus)
            .p(px(8.))
            .child(self.input.clone())
            .child(yard_ui::Button::new("input-popover-done", "Done"))
    }
}

fn open_input_popover(
    cx: &mut TestAppContext,
    viewport: gpui::Size<gpui::Pixels>,
) -> (Fixture, Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>) {
    use gpui::AppContext;

    let input_bounds = Rc::new(std::cell::Cell::new(gpui::Bounds::default()));
    let observed = input_bounds.clone();
    let mut fixture = Fixture::open_sized(cx, viewport, move |_, _, _| {
        let observed = observed.clone();
        gpui::div()
            .absolute()
            .top(px(12.))
            .left(px(12.))
            .debug_selector(|| "input-popover-trigger".into())
            .child(Popover::new(
                "input-popover",
                yard_ui::Button::new("input-popover-button", "Preview"),
                move |window, cx| {
                    let observed = observed.clone();
                    cx.new(|cx| InputCard {
                        focus: cx.focus_handle(),
                        input: cx.new(|cx| {
                            yard_ui::TextInput::new(window, cx).placeholder("Preview text")
                        }),
                        input_bounds: observed,
                    })
                },
            ))
            .into_any_element()
    });
    fixture.click("input-popover-trigger");
    (fixture, input_bounds)
}

#[gpui::test]
fn popover_surface_enforces_menu_minimum_width_for_narrow_content_and_inputs(
    cx: &mut TestAppContext,
) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // Normal viewport: minimum width matches Menu's 200px floor, and the input
    // inside gets at least that floor minus the card's 16px horizontal padding.
    let (mut fixture, input_bounds) = open_input_popover(cx, gpui::size(px(430.), px(260.)));
    let surface = fixture.bounds("input-popover-card");
    let input = input_bounds.get();
    let expected_min = px(200.);
    assert!(
        surface.size.width >= expected_min,
        "popover surface collapsed to {:?}, expected at least {expected_min:?}",
        surface.size.width
    );
    assert!(
        input.size.width >= expected_min - px(16.),
        "TextInput inside popover collapsed to {:?}, expected at least {:?} (surface {:?})",
        input.size.width,
        expected_min - px(16.),
        surface.size.width
    );
    fixture.key("escape");

    // Narrow viewport: minimum width clamps to viewport width minus 16px margins,
    // matching Menu's `px(200.).min((viewport.width - px(16.)).max(px(1.)))`.
    let (mut narrow, narrow_input_bounds) = open_input_popover(cx, gpui::size(px(160.), px(260.)));
    let narrow_surface = narrow.bounds("input-popover-card");
    let narrow_input = narrow_input_bounds.get();
    let clamped_min = px(144.);
    assert_eq!(
        narrow_surface.size.width, clamped_min,
        "narrow-viewport popover width was {:?}, expected clamped minimum {clamped_min:?}",
        narrow_surface.size.width
    );
    assert!(
        narrow_surface.left() >= px(8.) && narrow_surface.right() <= px(152.),
        "narrow-viewport popover {narrow_surface:?} violated 8px horizontal margins"
    );
    assert!(
        narrow_input.size.width >= clamped_min - px(16.),
        "TextInput inside narrow-viewport popover was {:?}, expected at least {:?}",
        narrow_input.size.width,
        clamped_min - px(16.)
    );
}

struct WideCard(FocusHandle);
impl gpui::EventEmitter<gpui::DismissEvent> for WideCard {}
impl gpui::Focusable for WideCard {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.0.clone()
    }
}
impl gpui::Render for WideCard {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div()
            .debug_selector(|| "wide-popover-card".into())
            .track_focus(&self.0)
            .w(px(395.))
            .h(px(70.))
            .child("Wide popover")
    }
}

#[gpui::test]
fn wide_popover_stays_within_right_margin_using_measured_width(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    use gpui::AppContext;

    let mut fixture = Fixture::open_sized(cx, gpui::size(px(430.), px(260.)), |_, _, _| {
        gpui::div()
            .absolute()
            .top(px(12.))
            .left(px(30.))
            .debug_selector(|| "wide-popover-trigger".into())
            .child(Popover::new(
                "wide-popover",
                yard_ui::Button::new("wide-popover-button", "Preview"),
                |_, cx| cx.new(|cx| WideCard(cx.focus_handle())),
            ))
            .into_any_element()
    });
    fixture.click("wide-popover-trigger");
    let surface = fixture.bounds("wide-popover-card");
    assert!(
        surface.left() >= px(8.) && surface.right() <= px(422.),
        "395px popover at x=30 in 430px viewport landed at {surface:?}, violating 8px margins"
    );
}

struct MenuButtonCard(FocusHandle);
impl gpui::EventEmitter<gpui::DismissEvent> for MenuButtonCard {}
impl gpui::Focusable for MenuButtonCard {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.0.clone()
    }
}
impl gpui::Render for MenuButtonCard {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div()
            .debug_selector(|| "menu-button-popover-card".into())
            .track_focus(&self.0)
            .w(px(180.))
            .h(px(70.))
            .child(
                gpui::div()
                    .debug_selector(|| "nested-menu-button-host".into())
                    .child(
                        MenuButton::new("nested-menu-button", "Nested actions")
                            .menu(|_, _| Menu::new("nested-menu").entry("Run", |_, _| {})),
                    ),
            )
    }
}

#[gpui::test]
fn menu_button_inside_popover_restores_popover_origin_on_escape(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    use gpui::AppContext;

    let mut fixture = Fixture::open(cx, |_, _, _| {
        gpui::div()
            .absolute()
            .top(px(12.))
            .left(px(120.))
            .debug_selector(|| "host-popover-trigger".into())
            .child(Popover::new(
                "host-popover",
                yard_ui::Button::new("host-popover-button", "Open"),
                |_, cx| cx.new(|cx| MenuButtonCard(cx.focus_handle())),
            ))
            .into_any_element()
    });

    // Establish and capture the popover trigger's live focus handle.
    fixture.click("host-popover-trigger");
    fixture.key("escape");
    let trigger_focus = fixture.focused().expect("popover trigger focused");

    // Reopen popover, open nested MenuButton's menu, then press escape.
    fixture.click("host-popover-trigger");
    fixture.bounds("menu-button-popover-card");
    fixture.click("nested-menu-button-host");
    assert!(
        fixture
            .visual
            .debug_bounds("menu-button-popover-card")
            .is_none()
    );
    fixture.bounds("menu-surface");

    fixture.key("escape");
    assert!(fixture.visual.debug_bounds("menu-surface").is_none());
    assert_eq!(
        fixture.focused(),
        Some(trigger_focus),
        "escape should restore focus to the live popover trigger, not the disappeared MenuButton"
    );
}

#[gpui::test]
fn unmounted_popover_trigger_releases_its_id_while_window_stays_open(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    use gpui::AppContext;
    use std::{path::Path, sync::Arc};

    #[derive(Clone)]
    struct MountedIds {
        plain: Arc<Path>,
        trigger: Arc<Path>,
    }

    let plain_id: Arc<Path> = Arc::from(Path::new("preview/unmounted-plain-id"));
    let weak_plain = Arc::downgrade(&plain_id);
    let id: Arc<Path> = Arc::from(Path::new("preview/unmounted-trigger-test"));
    let weak_id = Arc::downgrade(&id);
    let slot = Rc::new(RefCell::new(Some(MountedIds {
        plain: plain_id,
        trigger: id,
    })));
    let rendered = slot.clone();
    let mut fixture = Fixture::open(cx, move |_, _, _| {
        if let Some(ids) = rendered.borrow().clone() {
            gpui::div()
                .absolute()
                .top(px(12.))
                .left(px(235.))
                .child(gpui::div().id(ids.plain))
                .child(Popover::new(
                    ids.trigger,
                    yard_ui::Button::new("ephemeral-preview", "Preview"),
                    |_, cx| cx.new(|cx| Card(cx.focus_handle())),
                ))
                .into_any_element()
        } else {
            gpui::div().into_any_element()
        }
    });
    assert!(weak_plain.upgrade().is_some());
    assert!(weak_id.upgrade().is_some());

    // Stop rendering both elements while keeping the window open.
    *slot.borrow_mut() = None;
    fixture.draw();
    fixture.draw();
    cx.update(|_| {});
    assert!(!cx.windows().is_empty());
    assert!(
        weak_plain.upgrade().is_none(),
        "plain unrendered element id should be released on redraw"
    );
    assert!(
        weak_id.upgrade().is_none(),
        "popover kept trigger id cached after the trigger stopped rendering"
    );
}

#[gpui::test]
fn tiny_or_zero_size_window_draws_no_popover_surface(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    use gpui::AppContext;

    struct FocusTrigger {
        inner: yard_ui::Button,
        focus: Rc<RefCell<Option<FocusHandle>>>,
    }

    impl IntoElement for FocusTrigger {
        type Element = <yard_ui::Button as IntoElement>::Element;

        fn into_element(self) -> Self::Element {
            self.inner.into_element()
        }
    }

    impl PopoverTrigger for FocusTrigger {
        fn popover_label(&self) -> SharedString {
            self.inner.popover_label()
        }

        fn popover_focus(&self, window: &mut Window, cx: &mut App) -> FocusHandle {
            let focus = self.inner.popover_focus(window, cx);
            *self.focus.borrow_mut() = Some(focus.clone());
            focus
        }

        fn render_popover_trigger(
            self,
            expanded: bool,
            open: impl Fn(&mut Window, &mut App) + 'static,
            window: &mut Window,
            cx: &mut App,
        ) -> impl IntoElement {
            self.inner
                .render_popover_trigger(expanded, open, window, cx)
        }
    }

    let open_in = |cx: &mut TestAppContext, viewport| {
        let trigger_focus = Rc::new(RefCell::new(None));
        let focus_slot = trigger_focus.clone();
        let mut fixture = Fixture::open_sized(cx, viewport, move |_, _, _| {
            gpui::div()
                .child(Popover::new(
                    "tiny-popover",
                    FocusTrigger {
                        inner: yard_ui::Button::new("tiny-preview-button", "Preview"),
                        focus: focus_slot.clone(),
                    },
                    |_, cx| cx.new(|cx| Card(cx.focus_handle())),
                ))
                .into_any_element()
        });
        let trigger = trigger_focus
            .borrow()
            .clone()
            .expect("popover trigger focus captured");
        fixture.focus(&trigger);
        let os = fixture.visual.read(|cx| cx.platform_info().os);
        let keystroke = gpui::Keystroke::parse_with_os("enter", os).unwrap();
        fixture.visual.simulate_event(gpui::KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        fixture
            .visual
            .simulate_event(gpui::KeyUpEvent { keystroke });
        fixture.draw();
        fixture
    };

    // Sanity check: the same keyboard activation opens the popover in a normal window.
    let mut normal = open_in(cx, gpui::size(px(430.), px(260.)));
    normal.bounds("popover-card");

    for viewport in [
        gpui::size(px(16.), px(260.)),
        gpui::size(px(260.), px(16.)),
        gpui::size(px(0.), px(0.)),
    ] {
        let mut fixture = open_in(cx, viewport);
        assert!(
            fixture.visual.debug_bounds("popover-card").is_none(),
            "viewport {viewport:?} drew popover surface {:?}",
            fixture.visual.debug_bounds("popover-card")
        );
    }
}

#[gpui::test]
fn popover_initially_open_skips_disabled_trigger_and_opens_enabled_trigger(
    cx: &mut TestAppContext,
) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    use gpui::AppContext;

    // Enabled trigger with `initially_open` still opens on mount, moves focus into
    // the popover content, and logs `popover-open`.
    let enabled_card = Rc::new(RefCell::new(None));
    let enabled_slot = enabled_card.clone();
    let (mut enabled, _, enabled_trace) = mount_and_trace(cx, move || {
        let enabled_slot = enabled_slot.clone();
        Popover::new(
            "enabled-initial-popover",
            yard_ui::Button::new("enabled-initial-button", "Preview"),
            move |_, cx| {
                let entity = cx.new(|cx| Card(cx.focus_handle()));
                *enabled_slot.borrow_mut() = Some(entity.clone());
                entity
            },
        )
        .initially_open()
    });
    let enabled_entity = enabled_card
        .borrow()
        .clone()
        .expect("enabled trigger with initially_open must build popover content");
    let enabled_bounds = enabled.bounds("popover-card");
    assert!(
        enabled_bounds.size.width > px(0.) && enabled_bounds.size.height > px(0.),
        "enabled trigger with initially_open must draw popover surface, got {enabled_bounds:?}"
    );
    assert_eq!(
        enabled.focused(),
        Some(enabled_entity.read_with(&enabled.visual, |card, _| card.0.clone())),
        "enabled trigger with initially_open must move focus into the popover"
    );
    assert_eq!(
        enabled_trace.opens("popover-open"),
        vec![Some("enabled-initial-popover".to_owned())],
        "enabled trigger with initially_open must log popover-open"
    );
    close_fixture(cx, enabled);

    // Disabled trigger with `initially_open` must not open, must not build content
    // or move focus, and must not log `popover-open`.
    let disabled_built = Rc::new(Cell::new(false));
    let disabled_flag = disabled_built.clone();
    let (mut disabled, initial_focus, disabled_trace) = mount_and_trace(cx, move || {
        let disabled_flag = disabled_flag.clone();
        Popover::new(
            "disabled-initial-popover",
            yard_ui::Button::new("disabled-initial-button", "Preview").disabled(true),
            move |_, cx| {
                disabled_flag.set(true);
                cx.new(|cx| Card(cx.focus_handle()))
            },
        )
        .initially_open()
    });
    assert!(
        disabled.visual.debug_bounds("popover-card").is_none(),
        "disabled trigger with initially_open must not open popover"
    );
    assert!(
        !disabled_built.get(),
        "disabled trigger with initially_open must not build popover content"
    );
    assert_eq!(
        disabled.focused(),
        Some(initial_focus),
        "disabled trigger with initially_open must not move focus"
    );
    assert!(
        disabled_trace.opens("popover-open").is_empty(),
        "disabled trigger with initially_open must not log popover-open, got {:?}",
        disabled_trace.opens("popover-open")
    );
    close_fixture(cx, disabled);
}

#[gpui::test]
fn dropdown_initially_open_skips_disabled_trigger_and_opens_enabled_trigger(
    cx: &mut TestAppContext,
) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    // Enabled dropdown (non-empty options and callback) opens on mount.
    let (mut enabled, initial_focus, enabled_trace) = mount_and_trace(cx, || {
        Dropdown::new(
            "enabled-initial-dropdown",
            "Sort",
            vec!["Name".into(), "Date".into()],
            Some(0),
        )
        .on_select(|_, _, _| {})
        .initially_open()
    });
    enabled.bounds("menu-surface");
    assert_ne!(
        enabled.focused(),
        Some(initial_focus),
        "enabled dropdown with initially_open must move focus into its menu"
    );
    assert_eq!(
        enabled_trace.opens("menu-open"),
        vec![Some("enabled-initial-dropdown".to_owned())],
        "enabled dropdown with initially_open must log menu-open"
    );
    close_fixture(cx, enabled);

    // Disabled dropdown (no on_select callback) must not open, move focus, or log.
    let (mut no_callback, initial_focus, no_callback_trace) = mount_and_trace(cx, || {
        Dropdown::new(
            "disabled-no-callback-dropdown",
            "Sort",
            vec!["Name".into(), "Date".into()],
            Some(0),
        )
        .initially_open()
    });
    assert!(
        no_callback.visual.debug_bounds("menu-surface").is_none(),
        "disabled dropdown without callback must not open on mount"
    );
    assert_eq!(
        no_callback.focused(),
        Some(initial_focus),
        "disabled dropdown without callback must not move focus"
    );
    assert!(
        no_callback_trace.opens("menu-open").is_empty(),
        "disabled dropdown without callback must not log menu-open, got {:?}",
        no_callback_trace.opens("menu-open")
    );
    close_fixture(cx, no_callback);

    // Disabled dropdown (empty options, even with callback) must not open, move focus, or log.
    let (mut empty, initial_focus, empty_trace) = mount_and_trace(cx, || {
        Dropdown::new("disabled-empty-dropdown", "Sort", Vec::new(), None)
            .on_select(|_, _, _| {})
            .initially_open()
    });
    assert!(
        empty.visual.debug_bounds("menu-surface").is_none(),
        "disabled dropdown with empty options must not open on mount"
    );
    assert_eq!(
        empty.focused(),
        Some(initial_focus),
        "disabled dropdown with empty options must not move focus"
    );
    assert!(
        empty_trace.opens("menu-open").is_empty(),
        "disabled dropdown with empty options must not log menu-open, got {:?}",
        empty_trace.opens("menu-open")
    );
    close_fixture(cx, empty);
}

#[gpui::test]
fn menu_button_initially_open_skips_trigger_without_menu_and_opens_with_menu(
    cx: &mut TestAppContext,
) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    // MenuButton with a menu opens on mount, moves focus into the menu, and logs `menu-open`.
    let (mut enabled, initial_focus, enabled_trace) = mount_and_trace(cx, || {
        MenuButton::new("enabled-initial-menu-button", "Actions")
            .menu(|_, _| Menu::new("enabled-initial-menu").entry("Run", |_, _| {}))
            .initially_open()
    });
    enabled.bounds("menu-surface");
    assert_ne!(
        enabled.focused(),
        Some(initial_focus),
        "enabled MenuButton with initially_open must move focus into its menu"
    );
    assert_eq!(
        enabled_trace.opens("menu-open"),
        vec![Some("enabled-initial-menu".to_owned())],
        "enabled MenuButton with initially_open must log menu-open"
    );
    close_fixture(cx, enabled);

    // MenuButton has no `.disabled(...)` builder; omitting `.menu(...)` is its inactive state
    // and must not open, move focus, or log `menu-open`.
    let (mut inactive, initial_focus, inactive_trace) = mount_and_trace(cx, || {
        MenuButton::new("inactive-initial-menu-button", "Actions").initially_open()
    });
    assert!(
        inactive.visual.debug_bounds("menu-surface").is_none(),
        "MenuButton without a menu must not open on mount"
    );
    assert_eq!(
        inactive.focused(),
        Some(initial_focus),
        "MenuButton without a menu must not move focus"
    );
    assert!(
        inactive_trace.opens("menu-open").is_empty(),
        "MenuButton without a menu must not log menu-open, got {:?}",
        inactive_trace.opens("menu-open")
    );
    close_fixture(cx, inactive);
}
