//! Acceptance tests for inline text completion (`#85 text-completion`),
//! covering contract sections 2–5 on both `TextInput` and `TextArea`.

#[path = "support/forced_colors.rs"]
mod scene_support;

#[allow(dead_code)]
#[path = "support/text_area_text_system.rs"]
mod text_system;

use futures::channel::oneshot;
use gpui::{
    AccessibleAction, AnyElement, App, AppContext, Background, Bounds, ClipboardItem, Context,
    DismissEvent, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, Hsla,
    InteractiveElement, IntoElement, KeyBinding, KeyUpEvent, Keystroke, Modifiers, MouseButton,
    ParentElement, Pixels, Point, Render, ScrollDelta, ScrollEvent, ScrollHandle, Size,
    StatefulInteractiveElement, Styled, TestAppContext, TouchPhase, VisualTestContext, Window,
    accesskit::{ActionData, Role},
    div, point, px, size,
};
use std::{
    cell::{Cell, RefCell},
    ops::Range,
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use theme::ActiveTheme;
use yard_ui::{
    Button, CompletionItem, CompletionProvider, CompletionQuery, CompletionResult, IconName, Menu,
    Modal, ModalHideReason, ModalLayer, ModalView, Popover, Section, StaticCompletions, TextArea,
    TextInput, TextInputEvent, bind_text_area_keys, bind_text_input_keys, v_flex,
};

gpui::actions!(text_completion_tests, [NextField, PreviousField, Dismiss]);

const LIST_SELECTOR: &str = "yard-completion-list";
const SELECTED_SELECTOR: &str = "yard-completion-item-selected";
const FIELD_SELECTOR: &str = "completion-field";
const OUTSIDE_SELECTOR: &str = "completion-outside";
const DIALOG_SELECTOR: &str = "completion-dialog";
const DIALOG_FIELD_SELECTOR: &str = "completion-dialog-field";
const POPOVER_TRIGGER_SELECTOR: &str = "completion-popover-trigger";
const POPOVER_CARD_SELECTOR: &str = "completion-popover-card";
const POPOVER_FIELD_SELECTOR: &str = "completion-popover-field";
const SCROLL_PARENT_SELECTOR: &str = "completion-scroll-parent";

const ITEM_SELECTORS: [&str; 24] = [
    "yard-completion-item-0",
    "yard-completion-item-1",
    "yard-completion-item-2",
    "yard-completion-item-3",
    "yard-completion-item-4",
    "yard-completion-item-5",
    "yard-completion-item-6",
    "yard-completion-item-7",
    "yard-completion-item-8",
    "yard-completion-item-9",
    "yard-completion-item-10",
    "yard-completion-item-11",
    "yard-completion-item-12",
    "yard-completion-item-13",
    "yard-completion-item-14",
    "yard-completion-item-15",
    "yard-completion-item-16",
    "yard-completion-item-17",
    "yard-completion-item-18",
    "yard-completion-item-19",
    "yard-completion-item-20",
    "yard-completion-item-21",
    "yard-completion-item-22",
    "yard-completion-item-23",
];

#[cfg(target_os = "macos")]
const UNDO_KEY: &str = "cmd-z";
#[cfg(not(target_os = "macos"))]
const UNDO_KEY: &str = "ctrl-z";

#[cfg(target_os = "macos")]
const REDO_KEY: &str = "cmd-shift-z";
#[cfg(not(target_os = "macos"))]
const REDO_KEY: &str = "ctrl-shift-z";

#[cfg(target_os = "macos")]
const SELECT_ALL_KEY: &str = "cmd-a";
#[cfg(not(target_os = "macos"))]
const SELECT_ALL_KEY: &str = "ctrl-a";

#[cfg(target_os = "macos")]
const PASTE_KEY: &str = "cmd-v";
#[cfg(not(target_os = "macos"))]
const PASTE_KEY: &str = "ctrl-v";

#[cfg(target_os = "macos")]
const ROW_START_KEY: &str = "cmd-left";
#[cfg(not(target_os = "macos"))]
const ROW_START_KEY: &str = "home";

#[cfg(target_os = "macos")]
const ROW_END_KEY: &str = "cmd-right";
#[cfg(not(target_os = "macos"))]
const ROW_END_KEY: &str = "end";

type QueryLog = Rc<RefCell<Vec<(char, String)>>>;
type AcceptedLog = Rc<RefCell<Vec<(String, String)>>>;
type ShownLog = Rc<RefCell<Vec<Option<usize>>>>;
type ShapedLog = Arc<Mutex<Vec<String>>>;
type PendingRequest = (char, String, oneshot::Sender<Vec<CompletionItem>>);
type PendingQueue = Rc<RefCell<Vec<PendingRequest>>>;
type DropPendingEntry = (
    char,
    String,
    oneshot::Sender<Vec<CompletionItem>>,
    Arc<AtomicBool>,
);
type DropPendingQueue = Rc<RefCell<Vec<DropPendingEntry>>>;
type QueryHandler = Rc<dyn Fn(&CompletionQuery, &mut App) -> CompletionResult>;
type ProviderOpt = Option<Rc<dyn CompletionProvider>>;
type SharedInputSlot = Rc<RefCell<Option<Entity<TextInput>>>>;
type CallCounter = Rc<Cell<usize>>;
type TriggerCounterParts = (Rc<TriggerCountingProvider>, CallCounter, CallCounter);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FieldKind {
    Input,
    Area,
}

impl FieldKind {
    const BOTH: [Self; 2] = [Self::Input, Self::Area];
}

#[derive(Clone)]
enum FieldEntity {
    Input(Entity<TextInput>),
    Area(Entity<TextArea>),
}

impl FieldEntity {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self {
            Self::Input(entity) => entity.focus_handle(cx),
            Self::Area(entity) => entity.focus_handle(cx),
        }
    }

    fn text(&self, cx: &App) -> String {
        match self {
            Self::Input(entity) => entity.read(cx).text().to_owned(),
            Self::Area(entity) => entity.read(cx).text().to_owned(),
        }
    }

    fn set_text(&self, text: &str, cx: &mut App) {
        match self {
            Self::Input(entity) => entity.update(cx, |input, cx| input.set_text(text, cx)),
            Self::Area(entity) => entity.update(cx, |area, cx| area.set_text(text, cx)),
        }
    }

    fn set_completions(&self, provider: ProviderOpt, cx: &mut App) {
        match self {
            Self::Input(entity) => {
                entity.update(cx, |input, cx| input.set_completions(provider, cx))
            }
            Self::Area(entity) => entity.update(cx, |area, cx| area.set_completions(provider, cx)),
        }
    }

    fn set_read_only(&self, read_only: bool, cx: &mut App) {
        match self {
            Self::Input(entity) => {
                entity.update(cx, |input, cx| input.set_read_only(read_only, cx))
            }
            Self::Area(entity) => entity.update(cx, |area, cx| area.set_read_only(read_only, cx)),
        }
    }

    fn set_selected_utf16(&self, range: Range<usize>, window: &mut Window, cx: &mut App) {
        match self {
            Self::Input(entity) => {
                entity.update(cx, |input, cx| {
                    input.set_selected_text_range(range, window, cx)
                });
            }
            Self::Area(entity) => {
                entity.update(cx, |area, cx| {
                    area.set_selected_text_range(range, window, cx)
                });
            }
        }
    }

    fn selected_utf16(&self, window: &mut Window, cx: &mut App) -> Range<usize> {
        match self {
            Self::Input(entity) => {
                entity
                    .update(cx, |input, cx| input.selected_text_range(false, window, cx))
                    .expect("TextInput reports selection")
                    .range
            }
            Self::Area(entity) => {
                entity
                    .update(cx, |area, cx| area.selected_text_range(false, window, cx))
                    .expect("TextArea reports selection")
                    .range
            }
        }
    }

    fn mark(&self, text: &str, window: &mut Window, cx: &mut App) {
        let end = text.encode_utf16().count();
        match self {
            Self::Input(entity) => entity.update(cx, |input, cx| {
                input.replace_and_mark_text_in_range(None, text, Some(end..end), window, cx);
            }),
            Self::Area(entity) => entity.update(cx, |area, cx| {
                area.replace_and_mark_text_in_range(None, text, Some(end..end), window, cx);
            }),
        }
    }

    fn commit(&self, text: &str, window: &mut Window, cx: &mut App) {
        match self {
            Self::Input(entity) => entity.update(cx, |input, cx| {
                input.replace_text_in_range(None, text, window, cx);
            }),
            Self::Area(entity) => entity.update(cx, |area, cx| {
                area.replace_text_in_range(None, text, window, cx);
            }),
        }
    }

    fn unmark(&self, window: &mut Window, cx: &mut App) {
        match self {
            Self::Input(entity) => entity.update(cx, |input, cx| {
                input.unmark_text(window, cx);
            }),
            Self::Area(entity) => entity.update(cx, |area, cx| {
                area.unmark_text(window, cx);
            }),
        }
    }

    fn marked_utf16(&self, window: &mut Window, cx: &mut App) -> Option<Range<usize>> {
        match self {
            Self::Input(entity) => {
                entity.update(cx, |input, cx| input.marked_text_range(window, cx))
            }
            Self::Area(entity) => entity.update(cx, |area, cx| area.marked_text_range(window, cx)),
        }
    }

    fn replace_in_range(&self, range: Range<usize>, text: &str, window: &mut Window, cx: &mut App) {
        match self {
            Self::Input(entity) => entity.update(cx, |input, cx| {
                input.replace_text_in_range(Some(range), text, window, cx);
            }),
            Self::Area(entity) => entity.update(cx, |area, cx| {
                area.replace_text_in_range(Some(range), text, window, cx);
            }),
        }
    }

    fn a11y_set_value(&self, value: &str, window: &mut Window, cx: &mut App) {
        match self {
            Self::Input(entity) => {
                let handled = entity.update(cx, |input, cx| {
                    input.perform_a11y_action(
                        AccessibleAction::SetValue,
                        Some(ActionData::Value(value.into())),
                        window,
                        cx,
                    )
                });
                assert!(handled, "TextInput must handle AccessibleAction::SetValue");
            }
            Self::Area(_) => {
                panic!("TextArea has no public headless SetValue dispatch");
            }
        }
    }

    fn notify(&self, cx: &mut App) {
        match self {
            Self::Input(entity) => entity.update(cx, |_, cx| cx.notify()),
            Self::Area(entity) => entity.update(cx, |_, cx| cx.notify()),
        }
    }

    fn bounds_for_utf16(
        &self,
        range: Range<usize>,
        element_bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Bounds<Pixels> {
        match self {
            Self::Input(entity) => entity
                .update(cx, |input, cx| {
                    input.bounds_for_range(range, element_bounds, window, cx)
                })
                .expect("TextInput reports range bounds"),
            Self::Area(entity) => entity
                .update(cx, |area, cx| {
                    area.bounds_for_range(range, element_bounds, window, cx)
                })
                .expect("TextArea reports range bounds"),
        }
    }

    fn render_element(&self) -> AnyElement {
        match self {
            Self::Input(entity) => entity.clone().into_any_element(),
            Self::Area(entity) => entity.clone().into_any_element(),
        }
    }
}

struct RecordingProvider {
    triggers: Vec<char>,
    queries: QueryLog,
    accepted: AcceptedLog,
    handler: QueryHandler,
}

impl RecordingProvider {
    fn new(
        triggers: &[char],
        handler: impl Fn(&CompletionQuery, &mut App) -> CompletionResult + 'static,
    ) -> (Rc<Self>, QueryLog, AcceptedLog) {
        let queries: QueryLog = Rc::default();
        let accepted: AcceptedLog = Rc::default();
        let provider = Rc::new(Self {
            triggers: triggers.to_vec(),
            queries: queries.clone(),
            accepted: accepted.clone(),
            handler: Rc::new(handler),
        });
        (provider, queries, accepted)
    }

    fn static_people() -> (Rc<Self>, QueryLog, AcceptedLog) {
        Self::new(&['@', '#'], |query, _| {
            let items: Vec<CompletionItem> = match query.trigger {
                '@' => vec![
                    CompletionItem::new("ada", "Ada")
                        .detail("Engineer")
                        .icon(IconName::AtSign)
                        .insert("@ada"),
                    CompletionItem::new("alan", "Alan")
                        .detail("Research")
                        .icon(IconName::AtSign)
                        .insert("@alan"),
                    CompletionItem::new("grace", "Grace")
                        .detail("Compiler")
                        .icon(IconName::AtSign)
                        .insert("@grace"),
                ],
                '#' => vec![
                    CompletionItem::new("release-notes", "release-notes")
                        .detail("Thread")
                        .icon(IconName::Hash),
                    CompletionItem::new("login-bug", "login-bug")
                        .detail("Thread")
                        .icon(IconName::Hash),
                ],
                _ => Vec::new(),
            };
            let needle = query.text.to_lowercase();
            let filtered = items
                .into_iter()
                .filter(|item| item.label.to_lowercase().contains(&needle))
                .collect();
            CompletionResult::Ready(filtered)
        })
    }
}

impl CompletionProvider for RecordingProvider {
    fn triggers(&self) -> &[char] {
        &self.triggers
    }

    fn complete(&self, query: &CompletionQuery, cx: &mut App) -> CompletionResult {
        self.queries
            .borrow_mut()
            .push((query.trigger, query.text.clone()));
        (self.handler)(query, cx)
    }

    fn accepted(&self, item: &CompletionItem, _: &mut App) {
        self.accepted
            .borrow_mut()
            .push((item.id.to_string(), item.label.to_string()));
    }
}

struct PendingProvider {
    triggers: Vec<char>,
    pending: PendingQueue,
    accepted: AcceptedLog,
}

impl PendingProvider {
    fn new(triggers: &[char]) -> (Rc<Self>, PendingQueue, AcceptedLog) {
        let pending: PendingQueue = Rc::default();
        let accepted: AcceptedLog = Rc::default();
        let provider = Rc::new(Self {
            triggers: triggers.to_vec(),
            pending: pending.clone(),
            accepted: accepted.clone(),
        });
        (provider, pending, accepted)
    }
}

impl CompletionProvider for PendingProvider {
    fn triggers(&self) -> &[char] {
        &self.triggers
    }

    fn complete(&self, query: &CompletionQuery, cx: &mut App) -> CompletionResult {
        let (tx, rx) = oneshot::channel();
        self.pending
            .borrow_mut()
            .push((query.trigger, query.text.clone(), tx));
        CompletionResult::Pending(
            cx.background_executor()
                .spawn(async move { rx.await.unwrap_or_default() }),
        )
    }

    fn accepted(&self, item: &CompletionItem, _: &mut App) {
        self.accepted
            .borrow_mut()
            .push((item.id.to_string(), item.label.to_string()));
    }
}

struct PanickingProvider;

impl CompletionProvider for PanickingProvider {
    fn triggers(&self) -> &[char] {
        &['@']
    }

    fn complete(&self, _: &CompletionQuery, _: &mut App) -> CompletionResult {
        panic!("provider panic must not be caught");
    }
}

#[derive(Clone, Copy)]
enum Placement {
    Top {
        width: f32,
        left: f32,
    },
    Bottom {
        width: f32,
        left: f32,
    },
    ScrollParent {
        width: f32,
        viewport_height: f32,
        above: f32,
        below: f32,
    },
}

struct Host {
    root: FocusHandle,
    field: FieldEntity,
    before: FocusHandle,
    after: FocusHandle,
    outside: FocusHandle,
    placement: Placement,
    scroll: ScrollHandle,
    modal_layer: Entity<ModalLayer>,
    escaped: Rc<Cell<usize>>,
    middle_clicks: Rc<Cell<usize>>,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let outside = self.outside.clone();
        let escaped = self.escaped.clone();
        let middle_clicks = self.middle_clicks.clone();
        let modal_layer = self.modal_layer.clone();

        let field_box = |width: f32| {
            let middle_clicks = middle_clicks.clone();
            div()
                .debug_selector(|| FIELD_SELECTOR.into())
                .w(px(width))
                .on_mouse_down(MouseButton::Middle, move |_, _, _| {
                    middle_clicks.set(middle_clicks.get() + 1);
                })
                .child(self.field.render_element())
        };

        let body: AnyElement = match self.placement {
            Placement::Top { width, left } => v_flex()
                .size_full()
                .child(div().id("before").track_focus(&self.before).h(px(20.)))
                .child(div().pl(px(left)).child(field_box(width)))
                .child(div().id("after").track_focus(&self.after).h(px(20.)))
                .into_any_element(),
            Placement::Bottom { width, left } => v_flex()
                .size_full()
                .justify_end()
                .pb(px(12.))
                .child(div().pl(px(left)).child(field_box(width)))
                .into_any_element(),
            Placement::ScrollParent {
                width,
                viewport_height,
                above,
                below,
            } => v_flex()
                .size_full()
                .p(px(16.))
                .child(
                    div()
                        .id(SCROLL_PARENT_SELECTOR)
                        .debug_selector(|| SCROLL_PARENT_SELECTOR.into())
                        .w(px(width + 32.))
                        .h(px(viewport_height))
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .child(
                            v_flex()
                                .w_full()
                                .child(div().h(px(above)).flex_none())
                                .child(field_box(width))
                                .child(div().h(px(below)).flex_none()),
                        ),
                )
                .into_any_element(),
        };

        div()
            .size_full()
            .relative()
            .key_context("CompletionTestHost")
            .track_focus(&self.root)
            .on_action(|_: &NextField, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousField, window, cx| window.focus_prev(cx))
            .on_action(move |_: &Dismiss, window, cx| {
                let had_modal = modal_layer.read(cx).has_active_modal();
                if had_modal {
                    modal_layer.update(cx, |layer, cx| {
                        layer.hide_modal(ModalHideReason::Escape, window, cx);
                    });
                } else {
                    escaped.set(escaped.get() + 1);
                }
            })
            .child(body)
            .child(
                div()
                    .id(OUTSIDE_SELECTOR)
                    .debug_selector(|| OUTSIDE_SELECTOR.into())
                    .absolute()
                    .top(px(4.))
                    .right(px(4.))
                    .w(px(64.))
                    .h(px(20.))
                    .track_focus(&outside)
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        outside.focus(window, cx);
                    }),
            )
            .child(self.modal_layer.clone())
            .child(yard_ui::render_menu_overlay(&self.root, window, cx))
    }
}

/// Pumps only frames GPUI scheduled itself (executor tasks and `on_next_frame`
/// callbacks). Never calls `window.refresh()` or `window.draw(cx)`.
fn settle_scheduled(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    for _ in 0..16 {
        let ran = visual.update(|window, cx| window.simulate_next_frame(cx));
        visual.run_until_parked();
        if ran == 0 {
            break;
        }
    }
}

fn init_ui_and_keys(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_ui::init(cx);
        bind_text_input_keys(cx);
        bind_text_area_keys(cx);
        cx.bind_keys([
            KeyBinding::new("tab", NextField, Some("CompletionTestHost")),
            KeyBinding::new("shift-tab", PreviousField, Some("CompletionTestHost")),
            KeyBinding::new("escape", Dismiss, Some("CompletionTestHost")),
            KeyBinding::new("escape", Dismiss, Some("ModalLayer")),
        ]);
    });
}

fn send_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .unwrap()
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(KeyUpEvent { keystroke });
    settle_scheduled(visual);
}

fn click_at(visual: &mut VisualTestContext, at: Point<Pixels>) {
    let mods = Modifiers::default();
    visual.simulate_mouse_move(at, None, mods);
    visual.simulate_mouse_down(at, MouseButton::Left, mods);
    visual.simulate_mouse_up(at, MouseButton::Left, mods);
    settle_scheduled(visual);
}

struct Fixture {
    field: FieldEntity,
    after: FocusHandle,
    outside: FocusHandle,
    modal_layer: Entity<ModalLayer>,
    visual: VisualTestContext,
    changed: Rc<Cell<usize>>,
    confirmed: Rc<Cell<usize>>,
    escaped: Rc<Cell<usize>>,
    middle_clicks: Rc<Cell<usize>>,
}

impl Fixture {
    fn open(cx: &mut TestAppContext, kind: FieldKind, provider: ProviderOpt) -> Self {
        Self::open_custom(
            cx,
            kind,
            size(px(640.), px(480.)),
            Placement::Top {
                width: 320.,
                left: 16.,
            },
            provider,
            |input| input,
            |area| area,
        )
    }

    fn open_custom(
        cx: &mut TestAppContext,
        kind: FieldKind,
        window_size: Size<Pixels>,
        placement: Placement,
        provider: ProviderOpt,
        configure_input: impl FnOnce(TextInput) -> TextInput + 'static,
        configure_area: impl FnOnce(TextArea) -> TextArea + 'static,
    ) -> Self {
        init_ui_and_keys(cx);
        let escaped = Rc::new(Cell::new(0));
        let escaped_for_host = escaped.clone();
        let middle_clicks = Rc::new(Cell::new(0));
        let middle_clicks_for_host = middle_clicks.clone();
        let window = cx.open_window(window_size, move |window, cx| {
            let root = cx.focus_handle();
            let field = match kind {
                FieldKind::Input => FieldEntity::Input(cx.new(|cx| {
                    let mut input = TextInput::new(window, cx).label("Message");
                    if let Some(provider) = provider {
                        input = input.completions(provider);
                    }
                    configure_input(input)
                })),
                FieldKind::Area => FieldEntity::Area(cx.new(|cx| {
                    let mut area = TextArea::new(window, cx).label("Message").rows(4);
                    if let Some(provider) = provider {
                        area = area.completions(provider);
                    }
                    configure_area(area)
                })),
            };
            let modal_layer = cx.new(|_| ModalLayer::new().with_focus_fallback(&root));
            Host {
                root,
                field,
                before: cx.focus_handle().tab_stop(true),
                after: cx.focus_handle().tab_stop(true),
                outside: cx.focus_handle().tab_stop(true),
                placement,
                scroll: ScrollHandle::new(),
                modal_layer,
                escaped: escaped_for_host,
                middle_clicks: middle_clicks_for_host,
            }
        });
        let (field, after, outside, modal_layer) = window
            .read_with(cx, |host, _| {
                (
                    host.field.clone(),
                    host.after.clone(),
                    host.outside.clone(),
                    host.modal_layer.clone(),
                )
            })
            .unwrap();
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        let changed = Rc::new(Cell::new(0));
        let confirmed = Rc::new(Cell::new(0));
        let (ch, cf) = (changed.clone(), confirmed.clone());
        visual.update(|window, cx| {
            match &field {
                FieldEntity::Input(entity) => {
                    cx.subscribe(entity, move |_, event: &TextInputEvent, _| match event {
                        TextInputEvent::Changed => ch.set(ch.get() + 1),
                        TextInputEvent::Confirmed => cf.set(cf.get() + 1),
                    })
                    .detach();
                }
                FieldEntity::Area(entity) => {
                    cx.subscribe(entity, move |_, event: &TextInputEvent, _| match event {
                        TextInputEvent::Changed => ch.set(ch.get() + 1),
                        TextInputEvent::Confirmed => cf.set(cf.get() + 1),
                    })
                    .detach();
                }
            }
            window.activate_window();
            field.focus_handle(cx).focus(window, cx);
            yard_ui::debug_enable_production_a11y(window, cx);
        });
        settle_scheduled(&mut visual);
        Self {
            field,
            after,
            outside,
            modal_layer,
            visual,
            changed,
            confirmed,
            escaped,
            middle_clicks,
        }
    }

    fn focus_field(&mut self) {
        let field = self.field.clone();
        self.visual
            .update(|window, cx| field.focus_handle(cx).focus(window, cx));
        settle_scheduled(&mut self.visual);
    }

    fn focus_outside(&mut self) {
        let outside = self.outside.clone();
        self.visual.update(|window, cx| outside.focus(window, cx));
        settle_scheduled(&mut self.visual);
    }

    fn is_field_focused(&mut self) -> bool {
        let field = self.field.clone();
        self.visual
            .update(|window, cx| window.focused(cx) == Some(field.focus_handle(cx)))
    }

    fn text(&mut self) -> String {
        let field = self.field.clone();
        self.visual.read(|cx| field.text(cx))
    }

    fn set_text(&mut self, text: &str) {
        let field = self.field.clone();
        self.visual.update(|_, cx| field.set_text(text, cx));
        settle_scheduled(&mut self.visual);
    }

    fn set_completions(&mut self, provider: ProviderOpt) {
        let field = self.field.clone();
        self.visual
            .update(|_, cx| field.set_completions(provider, cx));
        settle_scheduled(&mut self.visual);
    }

    fn set_read_only(&mut self, read_only: bool) {
        let field = self.field.clone();
        self.visual
            .update(|_, cx| field.set_read_only(read_only, cx));
        settle_scheduled(&mut self.visual);
    }

    fn selected_utf16(&mut self) -> Range<usize> {
        let field = self.field.clone();
        self.visual
            .update(|window, cx| field.selected_utf16(window, cx))
    }

    fn set_selected_utf16(&mut self, range: Range<usize>) {
        let field = self.field.clone();
        self.visual
            .update(|window, cx| field.set_selected_utf16(range, window, cx));
        settle_scheduled(&mut self.visual);
    }

    fn caret_utf16(&mut self) -> usize {
        self.selected_utf16().end
    }

    fn type_text(&mut self, text: &str) {
        self.visual.simulate_input(text);
        settle_scheduled(&mut self.visual);
    }

    fn key(&mut self, key: &str) {
        send_key(&mut self.visual, key);
    }

    fn mark(&mut self, text: &str) {
        let field = self.field.clone();
        self.visual
            .update(|window, cx| field.mark(text, window, cx));
        settle_scheduled(&mut self.visual);
    }

    fn commit(&mut self, text: &str) {
        let field = self.field.clone();
        self.visual
            .update(|window, cx| field.commit(text, window, cx));
        settle_scheduled(&mut self.visual);
    }

    fn unmark(&mut self) {
        let field = self.field.clone();
        self.visual.update(|window, cx| field.unmark(window, cx));
        settle_scheduled(&mut self.visual);
    }

    fn marked_utf16(&mut self) -> Option<Range<usize>> {
        let field = self.field.clone();
        self.visual
            .update(|window, cx| field.marked_utf16(window, cx))
    }

    fn replace_in_range(&mut self, range: Range<usize>, text: &str) {
        let field = self.field.clone();
        self.visual
            .update(|window, cx| field.replace_in_range(range, text, window, cx));
        settle_scheduled(&mut self.visual);
    }

    fn a11y_set_value(&mut self, value: &str) {
        let field = self.field.clone();
        self.visual
            .update(|window, cx| field.a11y_set_value(value, window, cx));
        settle_scheduled(&mut self.visual);
    }

    fn paste(&mut self, text: &str) {
        self.visual
            .write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        self.key(PASTE_KEY);
    }

    fn key_without_settle(&mut self, key: &str) {
        let os = self.visual.read(|cx| cx.platform_info().os);
        let keystroke = Keystroke::parse_with_os(key, os)
            .unwrap()
            .with_simulated_ime();
        self.visual
            .update(|window, cx| window.dispatch_keystroke(keystroke, cx));
    }

    fn click_point(&mut self, at: Point<Pixels>) {
        click_at(&mut self.visual, at);
    }

    fn right_click_point(&mut self, at: Point<Pixels>) {
        let mods = Modifiers::default();
        self.visual.simulate_mouse_move(at, None, mods);
        self.visual
            .simulate_mouse_down(at, MouseButton::Right, mods);
        self.visual.simulate_mouse_up(at, MouseButton::Right, mods);
        settle_scheduled(&mut self.visual);
    }

    fn middle_click_point(&mut self, at: Point<Pixels>) {
        let mods = Modifiers::default();
        self.visual.simulate_mouse_move(at, None, mods);
        self.visual
            .simulate_mouse_down(at, MouseButton::Middle, mods);
        self.visual.simulate_mouse_up(at, MouseButton::Middle, mods);
        settle_scheduled(&mut self.visual);
    }

    fn hover_point(&mut self, at: Point<Pixels>) {
        self.visual
            .simulate_mouse_move(at, None, Modifiers::default());
        settle_scheduled(&mut self.visual);
    }

    fn painted_quads_with_bg(
        &mut self,
        within: Bounds<Pixels>,
        color: Hsla,
    ) -> Vec<Bounds<Pixels>> {
        self.visual.update(|window, _| {
            let scale = window.scale_factor();
            let expected = Background::from(color);
            let within = within.dilate(px(1.));
            window
                .painted_quads()
                .iter()
                .filter_map(|quad| {
                    let bounds = quad.bounds.map(|pixel| px(pixel.as_f32() / scale));
                    (quad.background == expected
                        && bounds.left() >= within.left()
                        && bounds.top() >= within.top()
                        && bounds.right() <= within.right()
                        && bounds.bottom() <= within.bottom())
                    .then_some(bounds)
                })
                .collect()
        })
    }

    fn bounds(&mut self, selector: &'static str) -> Bounds<Pixels> {
        self.visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("expected debug bounds for {selector:?}"))
    }

    fn list_bounds(&mut self) -> Option<Bounds<Pixels>> {
        self.visual.debug_bounds(LIST_SELECTOR)
    }

    fn is_list_open(&mut self) -> bool {
        self.list_bounds().is_some()
    }

    fn item_bounds(&mut self, index: usize) -> Option<Bounds<Pixels>> {
        self.visual.debug_bounds(ITEM_SELECTORS[index])
    }

    fn selected_index(&mut self) -> Option<usize> {
        let selected = self.visual.debug_bounds(SELECTED_SELECTOR)?;
        let center = selected.center();
        for (index, selector) in ITEM_SELECTORS.iter().enumerate() {
            if let Some(item) = self.visual.debug_bounds(selector)
                && (f32::from(item.center().y) - f32::from(center.y)).abs() <= 1.5
            {
                return Some(index);
            }
        }
        None
    }

    fn trigger_bounds(&mut self, utf16_offset: usize) -> Bounds<Pixels> {
        let field_bounds = self.bounds(FIELD_SELECTOR);
        let field = self.field.clone();
        self.visual.update(|window, cx| {
            field.bounds_for_utf16(utf16_offset..utf16_offset + 1, field_bounds, window, cx)
        })
    }

    fn listbox_option_labels(&mut self) -> Vec<String> {
        let update = self
            .visual
            .update(|window, cx| yard_ui::debug_production_a11y_snapshot(window, cx));
        let Some((_, listbox)) = update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::ListBox)
        else {
            return Vec::new();
        };
        listbox
            .children()
            .iter()
            .filter_map(|child_id| {
                update
                    .nodes
                    .iter()
                    .find(|(id, _)| id == child_id)
                    .and_then(|(_, node)| node.label().map(str::to_owned))
            })
            .collect()
    }
}

// ---------------------------------------------------------------------------
// 1. Opening
// ---------------------------------------------------------------------------

#[gpui::test]
fn opening_triggers_boundaries_empty_and_ime(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, queries, _) = RecordingProvider::static_people();
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        // Each trigger at start of text: '@' and '#'
        f.type_text("@");
        assert!(f.is_list_open(), "{kind:?}: '@' at start opens list");
        assert_eq!(f.selected_index(), Some(0));

        f.set_text("");
        assert!(!f.is_list_open(), "{kind:?}: set_text closes list");
        f.type_text("#");
        assert!(f.is_list_open(), "{kind:?}: '#' at start opens list");

        // Trigger after whitespace
        f.set_text("hello ");
        f.type_text("@");
        assert!(f.is_list_open(), "{kind:?}: '@' after space opens list");

        // Trigger after '(', '[', '{'
        for open_bracket in ["(", "[", "{"] {
            f.set_text(open_bracket);
            f.type_text("@");
            assert!(
                f.is_list_open(),
                "{kind:?}: '@' after {open_bracket:?} opens list"
            );
        }

        // Not inside a word ("a@")
        f.set_text("a");
        queries.borrow_mut().clear();
        f.type_text("@");
        assert!(
            !f.is_list_open(),
            "{kind:?}: '@' inside a word must not open list"
        );
        assert!(
            queries.borrow().is_empty(),
            "{kind:?}: '@' inside a word must not query provider"
        );

        // Not when followed directly by a space ("@ ")
        f.set_text("");
        f.type_text("@ ");
        assert!(
            !f.is_list_open(),
            "{kind:?}: trigger followed by space must not stay open"
        );

        // Nothing when provider returns no items
        f.set_text("");
        f.type_text("@zzz");
        assert!(
            !f.is_list_open(),
            "{kind:?}: empty result set must not open list"
        );

        // Not while composing (IME through EntityInputHandler)
        f.set_text("");
        queries.borrow_mut().clear();
        f.mark("@a");
        assert!(
            !f.is_list_open(),
            "{kind:?}: IME preedit must not open completion list"
        );
        assert!(
            queries.borrow().is_empty(),
            "{kind:?}: IME preedit must not query provider"
        );
        f.mark("@al");
        assert!(
            !f.is_list_open(),
            "{kind:?}: updated IME preedit must not open completion list"
        );
        assert!(
            queries.borrow().is_empty(),
            "{kind:?}: updated IME preedit must not query provider"
        );
        // Committing the composition re-reads the query and opens the list.
        f.commit("@al");
        assert!(
            f.is_list_open(),
            "{kind:?}: committing IME composition opens completion list"
        );
        assert_eq!(queries.borrow().last(), Some(&('@', "al".to_owned())));
    }
}

// ---------------------------------------------------------------------------
// 2. Query & StaticCompletions
// ---------------------------------------------------------------------------

#[gpui::test]
fn query_tracks_edits_backspace_widens_deleting_trigger_and_space_close(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, queries, _) = RecordingProvider::static_people();
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        f.type_text("hi @");
        assert!(f.is_list_open(), "{kind:?}: opens on '@'");
        assert_eq!(queries.borrow().last(), Some(&('@', String::new())));
        assert_eq!(f.listbox_option_labels(), vec!["Ada", "Alan", "Grace"]);

        // Narrowing asks the provider at each character.
        f.type_text("a");
        assert_eq!(queries.borrow().last(), Some(&('@', "a".to_owned())));
        f.type_text("l");
        assert_eq!(queries.borrow().last(), Some(&('@', "al".to_owned())));
        assert_eq!(f.listbox_option_labels(), vec!["Alan"]);

        // Backspace widens back to "a", then "".
        f.key("backspace");
        assert_eq!(queries.borrow().last(), Some(&('@', "a".to_owned())));
        assert_eq!(f.listbox_option_labels(), vec!["Ada", "Alan", "Grace"]);
        f.key("backspace");
        assert_eq!(queries.borrow().last(), Some(&('@', String::new())));

        // Deleting the trigger closes the list.
        f.key("backspace");
        assert!(
            !f.is_list_open(),
            "{kind:?}: deleting the trigger must close the list"
        );

        // Typing a space closes an open list.
        f.type_text("@a");
        assert!(f.is_list_open());
        f.type_text(" ");
        assert!(
            !f.is_list_open(),
            "{kind:?}: typing a space must close the list"
        );
    }
}

#[gpui::test]
fn static_completions_orders_prefix_before_contains_case_insensitively_in_given_order(
    cx: &mut TestAppContext,
) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let items = vec![
            CompletionItem::new("1", "c_al_one"),
            CompletionItem::new("2", "Beta"),
            CompletionItem::new("3", "Alan"),
            CompletionItem::new("4", "d_AL_two"),
            CompletionItem::new("5", "alice"),
        ];
        let provider: Rc<dyn CompletionProvider> = Rc::new(StaticCompletions::new('@', items));
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        // Empty query preserves given order.
        f.type_text("@");
        assert_eq!(
            f.listbox_option_labels(),
            vec!["c_al_one", "Beta", "Alan", "d_AL_two", "alice"],
            "{kind:?}: empty query must preserve given order"
        );

        // Mixed-case query puts prefix matches first (in given order), then contains matches (in given order).
        f.type_text("AL");
        assert_eq!(
            f.listbox_option_labels(),
            vec!["Alan", "alice", "c_al_one", "d_AL_two"],
            "{kind:?}: StaticCompletions must order prefix first, then contains, case-insensitively"
        );
        assert_eq!(
            f.selected_index(),
            Some(0),
            "{kind:?}: first item selected after new results"
        );

        // Default insert is trigger + label ("@Alan ").
        f.key("enter");
        assert_eq!(f.text(), "@Alan ");
    }
}

// ---------------------------------------------------------------------------
// 3. Keys, clicks, hover, closed-list fallback
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
#[gpui::test]
fn control_p_and_n_navigate_the_open_list_instead_of_the_field(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, _, _) = RecordingProvider::static_people();
        let mut f = Fixture::open(&mut app, kind, Some(provider));
        f.type_text("@");
        assert_eq!(f.selected_index(), Some(0));
        for (key, index) in [("ctrl-p", 2), ("ctrl-n", 0), ("ctrl-n", 1), ("ctrl-p", 0)] {
            f.key(key);
            assert_eq!(f.selected_index(), Some(index), "{kind:?} {key}");
            assert_eq!(f.selected_utf16(), 1..1, "{kind:?} {key}");
        }
    }
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn pending_completions_leave_vertical_keys_to_the_area_or_input_parent(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        for (key, target) in [("up", 1), ("ctrl-p", 1), ("down", 5), ("ctrl-n", 5)] {
            let mut app = cx.new_app();
            let (provider, pending, _) = PendingProvider::new(&['@']);
            let mut f = Fixture::open(&mut app, kind, Some(provider));
            app.update(|cx| {
                cx.bind_keys([KeyBinding::new(key, NextField, Some("CompletionTestHost"))]);
            });
            if kind == FieldKind::Area {
                f.set_text("x\n\nx");
                f.set_selected_utf16(2..2);
            }
            f.type_text("@");
            assert_eq!(pending.borrow().len(), 1);
            assert!(!f.is_list_open());
            f.key(key);
            match kind {
                FieldKind::Input => {
                    assert!(
                        f.visual.update(|window, _| f.after.is_focused(window)),
                        "{key}"
                    );
                    assert_eq!(f.selected_utf16(), 1..1, "{key}");
                }
                FieldKind::Area => {
                    assert!(f.is_field_focused(), "{key}");
                    assert_eq!(f.selected_utf16(), target..target, "{key}");
                }
            }
        }
    }
}

#[gpui::test]
fn keys_wrap_insert_escape_suppression_click_and_hover(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, _, accepted) = RecordingProvider::static_people();
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        // Down / Up wrap around [Ada, Alan, Grace].
        f.type_text("@");
        assert_eq!(f.selected_index(), Some(0));
        f.key("down");
        assert_eq!(f.selected_index(), Some(1));
        f.key("down");
        assert_eq!(f.selected_index(), Some(2));
        f.key("down");
        assert_eq!(f.selected_index(), Some(0), "{kind:?}: down wraps to first");
        f.key("up");
        assert_eq!(f.selected_index(), Some(2), "{kind:?}: up wraps to last");

        // Hover highlights without changing selection.
        let item_0 = f.item_bounds(0).expect("item 0 visible");
        f.hover_point(item_0.center());
        assert_eq!(
            f.selected_index(),
            Some(2),
            "{kind:?}: hovering item 0 must not change selected item 2"
        );

        // Enter inserts the selected item (Grace) and keeps focus.
        f.key("enter");
        assert!(!f.is_list_open());
        assert_eq!(f.text(), "@grace ");
        assert!(f.is_field_focused());
        assert_eq!(
            accepted.borrow().as_slice(),
            &[("grace".to_owned(), "Grace".to_owned())]
        );

        // Tab also inserts the selected item without moving focus away.
        f.type_text("@");
        f.key("down");
        assert_eq!(f.selected_index(), Some(1));
        f.key("tab");
        assert!(!f.is_list_open());
        assert_eq!(f.text(), "@grace @alan ");
        assert!(
            f.is_field_focused(),
            "{kind:?}: tab insert must keep focus in the field"
        );

        // Click inserts the clicked item without losing focus.
        f.type_text("@");
        let item_2 = f.item_bounds(2).expect("item 2 visible");
        f.click_point(item_2.center());
        assert!(!f.is_list_open());
        assert_eq!(f.text(), "@grace @alan @grace ");
        assert!(
            f.is_field_focused(),
            "{kind:?}: clicking an item must keep focus in the field"
        );
        // Typing right after click goes directly into the field.
        f.type_text("ok");
        assert_eq!(f.text(), "@grace @alan @grace ok");

        // Escape closes without changing text; continuing same query does not reopen; new trigger does.
        f.set_text("");
        f.type_text("@a");
        assert!(f.is_list_open());
        f.key("escape");
        assert!(!f.is_list_open());
        assert_eq!(f.text(), "@a");
        assert_eq!(
            f.escaped.get(),
            0,
            "{kind:?}: escape with list open must not bubble to host"
        );
        f.type_text("l");
        assert!(
            !f.is_list_open(),
            "{kind:?}: continuing escaped query must not reopen list"
        );
        f.key("backspace");
        assert!(
            !f.is_list_open(),
            "{kind:?}: widening escaped query must not reopen list"
        );
        f.type_text(" @a");
        assert!(
            f.is_list_open(),
            "{kind:?}: a new trigger after escape must reopen the list"
        );
    }
}

#[gpui::test]
fn closed_list_preserves_normal_enter_tab_and_escape_behavior(cx: &mut TestAppContext) {
    // TextArea: enter adds newline, up/down move lines, tab moves focus, escape reaches host.
    {
        let mut app = cx.new_app();
        let (provider, _, _) = RecordingProvider::static_people();
        let mut f = Fixture::open(&mut app, FieldKind::Area, Some(provider));
        f.type_text("hello");
        assert!(!f.is_list_open());
        f.key("enter");
        f.type_text("world");
        assert_eq!(f.text(), "hello\nworld");

        f.key("up");
        f.type_text("!");
        assert_eq!(
            f.text(),
            "hello!\nworld",
            "up moves to previous line when list is closed"
        );

        f.key("escape");
        assert_eq!(
            f.escaped.get(),
            1,
            "escape reaches host when list is closed"
        );

        f.key("tab");
        let after = f.after.clone();
        assert!(
            f.visual.update(|window, _| after.is_focused(window)),
            "tab moves focus to next control when list is closed"
        );
    }

    // TextInput: enter confirms, tab moves focus, escape reaches host.
    {
        let mut app = cx.new_app();
        let (provider, _, _) = RecordingProvider::static_people();
        let mut f = Fixture::open(&mut app, FieldKind::Input, Some(provider));
        f.type_text("hello");
        assert!(!f.is_list_open());
        f.key("enter");
        assert_eq!(f.confirmed.get(), 1, "enter confirms TextInput when closed");

        f.key("escape");
        assert_eq!(
            f.escaped.get(),
            1,
            "escape reaches host when list is closed"
        );

        f.key("tab");
        let after = f.after.clone();
        assert!(
            f.visual.update(|window, _| after.is_focused(window)),
            "tab moves focus to next control when list is closed"
        );
    }
}

// ---------------------------------------------------------------------------
// 4. Inserting: spacing, caret, undo, Changed, accepted, max_length, auto_height
// ---------------------------------------------------------------------------

#[gpui::test]
fn inserting_replaces_query_handles_trailing_space_undo_events_and_plain_backspace(
    cx: &mut TestAppContext,
) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, _, accepted) = RecordingProvider::static_people();
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        // 1. Adds trailing space at end of text; caret after it; Changed emitted; accepted once.
        f.type_text("hi @al");
        let changed_before = f.changed.get();
        f.key("enter");
        assert_eq!(f.text(), "hi @alan ");
        assert_eq!(f.caret_utf16(), "hi @alan ".len());
        assert_eq!(
            f.changed.get(),
            changed_before + 1,
            "{kind:?}: insert emits TextInputEvent::Changed"
        );
        assert_eq!(
            accepted.borrow().as_slice(),
            &[("alan".to_owned(), "Alan".to_owned())]
        );

        // 2. One undo step brings back the typed query ("hi @al").
        f.key(UNDO_KEY);
        assert_eq!(
            f.text(),
            "hi @al",
            "{kind:?}: single undo must restore the typed trigger and query"
        );

        // 3. Plain text: backspace deletes one character at a time.
        f.set_text("");
        f.type_text("hi @al");
        f.key("enter");
        assert_eq!(f.text(), "hi @alan ");
        f.key("backspace");
        assert_eq!(f.text(), "hi @alan");
        f.key("backspace");
        assert_eq!(f.text(), "hi @ala");

        // 4. Does not add a duplicate space when whitespace already follows.
        f.set_text("hi  there");
        for _ in 0.." there".len() {
            f.key("left");
        }
        f.type_text("@ad");
        assert!(f.is_list_open());
        f.key("enter");
        assert_eq!(
            f.text(),
            "hi @ada there",
            "{kind:?}: must not add duplicate space when whitespace already follows"
        );
        assert_eq!(f.caret_utf16(), "hi @ada".len());

        // 5. Adds a space when followed by non-whitespace.
        f.set_text("()");
        f.key("left");
        f.type_text("@ad");
        assert!(f.is_list_open());
        f.key("enter");
        assert_eq!(
            f.text(),
            "(@ada )",
            "{kind:?}: must add trailing space before non-whitespace"
        );
        assert_eq!(f.caret_utf16(), "(@ada ".len());
    }
}

#[gpui::test]
fn text_input_max_length_refuses_too_long_insert_and_allows_fitting_insert(
    cx: &mut TestAppContext,
) {
    let items = [
        CompletionItem::new("leonard", "leonard").insert("@leonard"),
        CompletionItem::new("ada", "ada").insert("@ada"),
    ];
    let (provider, _, accepted) = RecordingProvider::new(&['@'], move |query, _| {
        let needle = query.text.to_lowercase();
        CompletionResult::Ready(
            items
                .iter()
                .filter(|item| item.label.to_lowercase().contains(&needle))
                .cloned()
                .collect(),
        )
    });

    // max_length = 6 allows "@ada " (5 graphemes) but refuses "@leonard " (9 graphemes).
    let mut f = Fixture::open_custom(
        cx,
        FieldKind::Input,
        size(px(640.), px(480.)),
        Placement::Top {
            width: 320.,
            left: 16.,
        },
        Some(provider),
        |input| input.max_length(6),
        |area| area,
    );

    f.type_text("@l");
    assert!(f.is_list_open());
    let changed_before = f.changed.get();
    f.key("enter");
    assert_eq!(
        f.text(),
        "@l",
        "completion exceeding max_length must not be inserted"
    );
    assert_eq!(
        f.changed.get(),
        changed_before,
        "refused insert must not emit Changed"
    );
    assert!(
        accepted.borrow().is_empty(),
        "refused insert must not invoke accepted"
    );

    // A shorter item that fits succeeds.
    f.set_text("");
    f.type_text("@ad");
    assert!(f.is_list_open());
    f.key("enter");
    assert_eq!(f.text(), "@ada ");
    assert_eq!(
        accepted.borrow().as_slice(),
        &[("ada".to_owned(), "ada".to_owned())]
    );
}

#[gpui::test]
fn growing_text_area_grows_when_completion_insert_wraps(cx: &mut TestAppContext) {
    let long_handle = "@a-very-long-mention-handle-that-wraps-across-rows";
    let (provider, _, _) = RecordingProvider::new(&['@'], move |_, _| {
        CompletionResult::Ready(vec![
            CompletionItem::new("long", "Long handle").insert(long_handle),
        ])
    });

    let mut f = Fixture::open_custom(
        cx,
        FieldKind::Area,
        size(px(640.), px(480.)),
        Placement::Top {
            width: 120.,
            left: 16.,
        },
        Some(provider),
        |input| input,
        |area| area.auto_height(1, Some(6)),
    );

    let one_row_height = f.bounds("yard-text-area-viewport").size.height;
    f.type_text("@l");
    assert!(f.is_list_open());
    assert_eq!(
        f.bounds("yard-text-area-viewport").size.height,
        one_row_height
    );

    f.key("enter");
    assert!(!f.is_list_open());
    assert_eq!(f.text(), format!("{long_handle} "));

    let FieldEntity::Area(area) = &f.field else {
        unreachable!();
    };
    let rows = area.read_with(&f.visual, |area, _| area.visual_row_count());
    let grown_height = f.bounds("yard-text-area-viewport").size.height;
    assert!(
        rows >= 2,
        "wrapped completion insert must produce >= 2 visual rows, got {rows}"
    );
    assert!(
        grown_height > one_row_height,
        "auto_height TextArea must grow when completion insert wraps: before={one_row_height:?}, after={grown_height:?}"
    );
}

// ---------------------------------------------------------------------------
// 5. Closing & dynamic set_completions
// ---------------------------------------------------------------------------

#[gpui::test]
fn closing_on_click_elsewhere_left_home_end_selection_blur_set_text_and_composition(
    cx: &mut TestAppContext,
) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, _, _) = RecordingProvider::static_people();
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        // 1. Click elsewhere inside the field before the trigger closes the list.
        f.type_text("prefix @al");
        assert!(f.is_list_open());
        let prefix_pos = f.trigger_bounds(0).center();
        f.click_point(prefix_pos);
        assert!(
            !f.is_list_open(),
            "{kind:?}: clicking elsewhere in field must close list"
        );
        assert_eq!(f.text(), "prefix @al");

        // 2. Left past the trigger closes the list (staying inside query keeps it open).
        f.set_text("");
        f.type_text("hi @al");
        assert!(f.is_list_open());
        // Left once puts caret between 'a' and 'l' (still inside query) -> left twice puts right after '@' -> left thrice passes '@'.
        f.key("left");
        f.key("left");
        f.key("left");
        assert!(
            !f.is_list_open(),
            "{kind:?}: moving left past the trigger must close list"
        );

        // 3. Home / RowStart closes the list.
        f.set_text("");
        f.type_text("hi @al");
        assert!(f.is_list_open());
        f.key(ROW_START_KEY);
        assert!(
            !f.is_list_open(),
            "{kind:?}: moving to row start ({ROW_START_KEY}) must close list"
        );

        // On TextInput, literal "home" also moves to start on all platforms.
        if kind == FieldKind::Input {
            f.set_text("");
            f.type_text("hi @al");
            assert!(f.is_list_open());
            f.key("home");
            assert!(
                !f.is_list_open(),
                "TextInput: home must close completion list"
            );
        }

        // 4. End past the query closes the list.
        f.set_text("hi  tail");
        for _ in 0.." tail".len() {
            f.key("left");
        }
        f.type_text("@al");
        assert!(f.is_list_open());
        f.key(ROW_END_KEY);
        assert!(
            !f.is_list_open(),
            "{kind:?}: moving to row end ({ROW_END_KEY}) past query must close list"
        );

        // 5. Creating a selection closes the list.
        f.set_text("");
        f.type_text("hi @al");
        assert!(f.is_list_open());
        f.key("shift-left");
        assert!(
            !f.is_list_open(),
            "{kind:?}: creating a selection must close list"
        );

        // 6. Blur closes the list; clicking outside closes the list.
        f.set_text("");
        f.type_text("@a");
        assert!(f.is_list_open());
        f.focus_outside();
        assert!(!f.is_list_open(), "{kind:?}: blur must close list");

        // 7. set_text closes the list.
        f.focus_field();
        f.set_text("");
        f.type_text("@a");
        assert!(f.is_list_open());
        f.set_text("replaced");
        assert!(!f.is_list_open(), "{kind:?}: set_text must close list");

        // 8. Composition start closes an open list; committing re-evaluates.
        f.set_text("");
        f.type_text("@a");
        assert!(f.is_list_open());
        f.mark("l");
        assert!(
            !f.is_list_open(),
            "{kind:?}: starting IME composition must close open list"
        );
        // Keys while composing do not insert from the closed completion list.
        f.key("enter");
        assert!(!f.is_list_open());
        f.commit("l");
        assert!(
            f.is_list_open(),
            "{kind:?}: committing composition re-opens matching query"
        );

        // 9. After closing, typing a new trigger opens the list again.
        f.key("escape");
        assert!(!f.is_list_open());
        f.type_text(" #r");
        assert!(
            f.is_list_open(),
            "{kind:?}: new trigger '#' opens list after previous close"
        );
    }
}

#[gpui::test]
fn set_completions_enables_and_disables_provider_dynamically(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, _, _) = RecordingProvider::static_people();
        let mut f = Fixture::open(&mut app, kind, None);

        f.type_text("@");
        assert!(
            !f.is_list_open(),
            "{kind:?}: no list before set_completions(Some(..))"
        );

        f.set_completions(Some(provider));
        f.set_text("");
        f.type_text("@");
        assert!(
            f.is_list_open(),
            "{kind:?}: list opens after set_completions(Some(..))"
        );

        f.set_completions(None);
        assert!(
            !f.is_list_open(),
            "{kind:?}: set_completions(None) closes an open list"
        );
        f.set_text("");
        f.type_text("@");
        assert!(
            !f.is_list_open(),
            "{kind:?}: no list after set_completions(None)"
        );
    }
}

// ---------------------------------------------------------------------------
// 6. Pending tasks: ready, previous items kept, stale & post-close drops
// ---------------------------------------------------------------------------

#[gpui::test]
fn pending_shows_when_ready_keeps_previous_and_drops_stale_and_post_close_results(
    cx: &mut TestAppContext,
) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, pending, _) = PendingProvider::new(&['@']);
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        // 1. Initially closed while Pending tasks are in flight: '@' asks for "" then 'a' asks for "a".
        f.type_text("@a");
        assert!(
            !f.is_list_open(),
            "{kind:?}: list stays closed while first Pending task is running"
        );
        assert_eq!(pending.borrow().len(), 2);

        // The empty-query request from '@' is superseded by "a"; resolving it never shows its items.
        let (_, query_empty, tx_empty) = pending.borrow_mut().remove(0);
        assert_eq!(query_empty, "");
        let (_, query0, tx0) = pending.borrow_mut().remove(0);
        assert_eq!(query0, "a");
        let _ = tx_empty.send(vec![CompletionItem::new("stale-empty", "StaleEmpty")]);
        settle_scheduled(&mut f.visual);
        assert!(
            !f.is_list_open(),
            "{kind:?}: stale empty-query Pending result must be dropped"
        );

        // Resolve "a" query -> list opens with [Ada, Alan].
        tx0.send(vec![
            CompletionItem::new("ada", "Ada").insert("@ada"),
            CompletionItem::new("alan", "Alan").insert("@alan"),
        ])
        .unwrap();
        settle_scheduled(&mut f.visual);
        assert!(
            f.is_list_open(),
            "{kind:?}: list opens once Pending task resolves"
        );
        assert_eq!(f.listbox_option_labels(), vec!["Ada", "Alan"]);

        // 2. While the next query is Pending, previous items stay visible.
        f.type_text("l");
        assert_eq!(pending.borrow().len(), 1);
        assert!(
            f.is_list_open(),
            "{kind:?}: previous items must stay open while new Pending query runs"
        );
        assert_eq!(
            f.listbox_option_labels(),
            vec!["Ada", "Alan"],
            "{kind:?}: previous items stay unchanged while pending"
        );

        // 3. Starting an even newer query ("@ala") drops the older Pending task ("@al").
        let (_, query1, tx1) = pending.borrow_mut().remove(0);
        assert_eq!(query1, "al");
        f.type_text("a");
        assert_eq!(pending.borrow().len(), 1);
        assert!(
            tx1.is_canceled(),
            "{kind:?}: starting a newer query must drop the older Pending task"
        );

        // Resolve the newest query ("@ala") with [Alan].
        let (_, query2, tx2) = pending.borrow_mut().remove(0);
        assert_eq!(query2, "ala");
        tx2.send(vec![CompletionItem::new("alan", "Alan").insert("@alan")])
            .unwrap();
        // Attempting to deliver a late result on the older channel cannot overwrite.
        let _ = tx1.send(vec![CompletionItem::new("stale", "Stale")]);
        settle_scheduled(&mut f.visual);
        assert!(f.is_list_open());
        assert_eq!(
            f.listbox_option_labels(),
            vec!["Alan"],
            "{kind:?}: newest query result shown and older query dropped"
        );

        // 4. Result arriving after Escape close is dropped.
        f.set_text("");
        f.type_text("@x");
        assert_eq!(pending.borrow().len(), 2);
        let (_, query_esc_empty, tx_esc_empty) = pending.borrow_mut().remove(0);
        assert_eq!(query_esc_empty, "");
        let (_, query_esc, tx_esc) = pending.borrow_mut().remove(0);
        assert_eq!(query_esc, "x");
        let _ = tx_esc_empty.send(vec![CompletionItem::new("stale-empty", "StaleEmpty")]);
        settle_scheduled(&mut f.visual);
        assert!(
            !f.is_list_open(),
            "{kind:?}: stale empty-query Pending result must be dropped"
        );
        f.key("escape");
        let _ = tx_esc.send(vec![CompletionItem::new("x", "Xavier")]);
        settle_scheduled(&mut f.visual);
        assert!(
            !f.is_list_open(),
            "{kind:?}: Pending result after escape must be dropped"
        );

        // 5. Result arriving after blur is dropped.
        f.set_text("");
        f.type_text("@y");
        assert_eq!(pending.borrow().len(), 2);
        let (_, query_blur_empty, tx_blur_empty) = pending.borrow_mut().remove(0);
        assert_eq!(query_blur_empty, "");
        let (_, query_blur, tx_blur) = pending.borrow_mut().remove(0);
        assert_eq!(query_blur, "y");
        let _ = tx_blur_empty.send(vec![CompletionItem::new("stale-empty", "StaleEmpty")]);
        settle_scheduled(&mut f.visual);
        assert!(
            !f.is_list_open(),
            "{kind:?}: stale empty-query Pending result must be dropped"
        );
        f.focus_outside();
        let _ = tx_blur.send(vec![CompletionItem::new("y", "Yara")]);
        settle_scheduled(&mut f.visual);
        assert!(
            !f.is_list_open(),
            "{kind:?}: Pending result after blur must be dropped"
        );
    }
}

#[gpui::test]
fn pending_timer_task_opens_after_clock_advances(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, _, _) = RecordingProvider::new(&['#'], |_, cx| {
            let executor = cx.background_executor().clone();
            CompletionResult::Pending(executor.clone().spawn(async move {
                executor.timer(Duration::from_millis(300)).await;
                vec![CompletionItem::new("release-notes", "release-notes")]
            }))
        });
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        f.type_text("#");
        assert!(
            !f.is_list_open(),
            "{kind:?}: timer-delayed Pending list not open at 0 ms"
        );

        f.visual
            .executor()
            .advance_clock(Duration::from_millis(150));
        settle_scheduled(&mut f.visual);
        assert!(
            !f.is_list_open(),
            "{kind:?}: timer-delayed Pending list not open at 150 ms"
        );

        f.visual
            .executor()
            .advance_clock(Duration::from_millis(200));
        settle_scheduled(&mut f.visual);
        assert!(
            f.is_list_open(),
            "{kind:?}: timer-delayed Pending list opens after 300 ms"
        );
        assert_eq!(f.listbox_option_labels(), vec!["release-notes"]);
    }
}

// ---------------------------------------------------------------------------
// 7. Placement: below, above, right edge, trigger x, dialog, popover, scroll, 8 rows
// ---------------------------------------------------------------------------

#[gpui::test]
fn placement_below_with_room_above_at_bottom_inside_right_edge_and_at_trigger(
    cx: &mut TestAppContext,
) {
    for kind in FieldKind::BOTH {
        // 1. Below trigger's row when there is room, and left edge tracks trigger x.
        {
            let mut app = cx.new_app();
            let (provider, _, _) = RecordingProvider::static_people();
            let mut f = Fixture::open_custom(
                &mut app,
                kind,
                size(px(640.), px(480.)),
                Placement::Top {
                    width: 360.,
                    left: 16.,
                },
                Some(provider),
                |input| input,
                |area| area,
            );
            f.type_text("@");
            let list_0 = f.list_bounds().expect("list open at start");
            let trig_0 = f.trigger_bounds(0);
            assert!(
                list_0.top() >= trig_0.bottom() - px(1.),
                "{kind:?}: with room below, list ({list_0:?}) must open below trigger ({trig_0:?})"
            );
            assert!(
                (f32::from(list_0.left()) - f32::from(trig_0.left())).abs() <= 4.,
                "{kind:?}: list left ({:?}) must align with trigger left ({:?})",
                list_0.left(),
                trig_0.left()
            );

            // Moving trigger further right shifts list left edge to the new trigger x.
            f.set_text("");
            f.type_text("hello world @");
            let list_1 = f.list_bounds().expect("list open after prefix");
            let trig_1 = f.trigger_bounds("hello world ".len());
            assert!(
                trig_1.left() > trig_0.left() + px(20.),
                "{kind:?}: sanity check trigger shifted right"
            );
            assert!(
                (f32::from(list_1.left()) - f32::from(trig_1.left())).abs() <= 4.,
                "{kind:?}: list left ({:?}) must follow shifted trigger left ({:?})",
                list_1.left(),
                trig_1.left()
            );
            assert!(list_1.left() > list_0.left());
        }

        // 2. Above trigger's row when field sits at the bottom of the window.
        {
            let mut app = cx.new_app();
            let (provider, _, _) = RecordingProvider::static_people();
            let mut f = Fixture::open_custom(
                &mut app,
                kind,
                size(px(640.), px(360.)),
                Placement::Bottom {
                    width: 320.,
                    left: 16.,
                },
                Some(provider),
                |input| input,
                |area| area,
            );
            f.type_text("@");
            let list = f.list_bounds().expect("list open at bottom");
            let trig = f.trigger_bounds(0);
            assert!(
                list.bottom() <= trig.top() + px(1.),
                "{kind:?}: at window bottom, list ({list:?}) must open above trigger ({trig:?})"
            );
            assert!(
                list.top() >= px(0.),
                "{kind:?}: list opened above must stay inside window top: {list:?}"
            );
        }

        // 3. Kept inside the window's right edge when trigger is near the right edge.
        {
            let mut app = cx.new_app();
            let (provider, _, _) = RecordingProvider::static_people();
            let window_width = px(480.);
            let mut f = Fixture::open_custom(
                &mut app,
                kind,
                size(window_width, px(360.)),
                Placement::Top {
                    width: 140.,
                    left: 330.,
                },
                Some(provider),
                |input| input,
                |area| area,
            );
            f.type_text("hi @");
            let list = f.list_bounds().expect("list open near right edge");
            assert!(
                list.right() <= window_width + px(0.5),
                "{kind:?}: list ({list:?}) must stay inside window right edge ({window_width:?})"
            );
            assert!(
                list.left() >= px(0.),
                "{kind:?}: clamped list ({list:?}) must stay inside window left edge"
            );
        }
    }
}

struct CompletionDialog {
    input: Entity<TextInput>,
}

impl EventEmitter<DismissEvent> for CompletionDialog {}

impl Focusable for CompletionDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl ModalView for CompletionDialog {
    fn dims_background(&self) -> bool {
        true
    }
}

impl Render for CompletionDialog {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().debug_selector(|| DIALOG_SELECTOR.into()).child(
            Modal::new("completion-test-modal").section(
                Section::new().child(
                    div()
                        .debug_selector(|| DIALOG_FIELD_SELECTOR.into())
                        .w(px(280.))
                        .child(self.input.clone()),
                ),
            ),
        )
    }
}

#[gpui::test]
fn placement_above_dialog_clickable_and_escape_closes_list_before_dialog(cx: &mut TestAppContext) {
    let (provider, _, accepted) = RecordingProvider::static_people();
    let mut f = Fixture::open(cx, FieldKind::Input, None);

    let dialog_input: SharedInputSlot = Rc::default();
    let input_slot = dialog_input.clone();
    let modal_layer = f.modal_layer.clone();
    f.visual.update(|window, cx| {
        modal_layer.update(cx, |layer, cx| {
            layer.toggle_modal(window, cx, move |window, cx| {
                let input = cx.new(|cx| {
                    TextInput::new(window, cx)
                        .label("Dialog mention")
                        .completions(provider.clone())
                });
                *input_slot.borrow_mut() = Some(input.clone());
                CompletionDialog { input }
            });
        });
    });
    settle_scheduled(&mut f.visual);
    assert!(
        f.modal_layer
            .read_with(&f.visual, |l, _| l.has_active_modal())
    );
    let input = dialog_input.borrow().clone().expect("dialog input");

    // Typing '@' inside the dialog opens the completion list above the dialog.
    f.type_text("@");
    assert!(
        f.is_list_open(),
        "completion list must open above the dialog"
    );
    assert!(f.visual.debug_bounds(DIALOG_SELECTOR).is_some());

    // Clicking an item inserts into the dialog's TextInput and does NOT close the dialog.
    let item_1 = f.item_bounds(1).expect("item 1 clickable above dialog");
    f.click_point(item_1.center());
    assert!(!f.is_list_open());
    assert!(
        f.modal_layer
            .read_with(&f.visual, |l, _| l.has_active_modal()),
        "clicking a completion item must not dismiss the dialog"
    );
    assert_eq!(
        input.read_with(&f.visual, |i, _| i.text().to_owned()),
        "@alan "
    );
    assert_eq!(
        accepted.borrow().as_slice(),
        &[("alan".to_owned(), "Alan".to_owned())]
    );
    assert_eq!(
        f.visual.update(|window, cx| window.focused(cx)),
        Some(f.visual.read(|cx| input.focus_handle(cx))),
        "dialog TextInput keeps focus after clicking completion item"
    );

    // Reopen list: first Escape closes the list while dialog stays open; second Escape closes dialog.
    f.type_text("@");
    assert!(f.is_list_open());
    f.key("escape");
    assert!(
        !f.is_list_open(),
        "first escape closes completion list inside dialog"
    );
    assert!(
        f.modal_layer
            .read_with(&f.visual, |l, _| l.has_active_modal()),
        "first escape must NOT close the dialog"
    );

    f.key("escape");
    assert!(
        !f.modal_layer
            .read_with(&f.visual, |l, _| l.has_active_modal()),
        "second escape with list closed dismisses the dialog"
    );
}

struct CompletionPopoverCard {
    input: Entity<TextInput>,
}

impl EventEmitter<DismissEvent> for CompletionPopoverCard {}

impl Focusable for CompletionPopoverCard {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for CompletionPopoverCard {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id(POPOVER_CARD_SELECTOR)
            .debug_selector(|| POPOVER_CARD_SELECTOR.into())
            .w(px(260.))
            .p(px(8.))
            .child(
                div()
                    .debug_selector(|| POPOVER_FIELD_SELECTOR.into())
                    .child(self.input.clone()),
            )
    }
}

struct PopoverHost {
    root: FocusHandle,
    provider: Rc<dyn CompletionProvider>,
    input_slot: SharedInputSlot,
}

impl Render for PopoverHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let provider = self.provider.clone();
        let slot = self.input_slot.clone();
        div()
            .size_full()
            .relative()
            .track_focus(&self.root)
            .p(px(16.))
            .child(
                div()
                    .debug_selector(|| POPOVER_TRIGGER_SELECTOR.into())
                    .child(Popover::new(
                        "completion-popover",
                        Button::new("open-popover", "Open popover"),
                        move |window, cx| {
                            let input = cx.new(|cx| {
                                TextInput::new(window, cx)
                                    .label("Popover mention")
                                    .completions(provider.clone())
                            });
                            *slot.borrow_mut() = Some(input.clone());
                            cx.new(|_| CompletionPopoverCard { input })
                        },
                    )),
            )
            .child(yard_ui::render_menu_overlay(&self.root, window, cx))
    }
}

#[gpui::test]
fn placement_above_popover_clickable_and_escape_closes_list_before_popover(
    cx: &mut TestAppContext,
) {
    init_ui_and_keys(cx);
    let (provider, _, _) = RecordingProvider::static_people();
    let input_slot: SharedInputSlot = Rc::default();
    let slot_for_host = input_slot.clone();
    let window = cx.open_window(size(px(640.), px(480.)), move |_, cx| PopoverHost {
        root: cx.focus_handle(),
        provider: provider.clone(),
        input_slot: slot_for_host,
    });
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, _| window.activate_window());
    settle_scheduled(&mut visual);

    let trigger = visual
        .debug_bounds(POPOVER_TRIGGER_SELECTOR)
        .expect("popover trigger");
    click_at(&mut visual, trigger.center());
    assert!(
        visual.debug_bounds(POPOVER_CARD_SELECTOR).is_some(),
        "popover card opened"
    );

    visual.simulate_input("@");
    settle_scheduled(&mut visual);
    assert!(
        visual.debug_bounds(LIST_SELECTOR).is_some(),
        "completion list opens above popover"
    );

    // Click inserts into popover's TextInput without closing popover.
    let item_0 = visual
        .debug_bounds(ITEM_SELECTORS[0])
        .expect("item 0 clickable above popover");
    click_at(&mut visual, item_0.center());
    assert!(visual.debug_bounds(LIST_SELECTOR).is_none());
    assert!(
        visual.debug_bounds(POPOVER_CARD_SELECTOR).is_some(),
        "clicking completion item must not close the popover"
    );
    let input = input_slot.borrow().clone().expect("popover input");
    assert_eq!(
        input.read_with(&visual, |i, _| i.text().to_owned()),
        "@ada "
    );

    // Escape closes list first, popover second.
    visual.simulate_input("@");
    settle_scheduled(&mut visual);
    assert!(visual.debug_bounds(LIST_SELECTOR).is_some());
    send_key(&mut visual, "escape");
    assert!(
        visual.debug_bounds(LIST_SELECTOR).is_none(),
        "first escape closes completion list inside popover"
    );
    assert!(
        visual.debug_bounds(POPOVER_CARD_SELECTOR).is_some(),
        "first escape must not close the popover"
    );
    send_key(&mut visual, "escape");
    assert!(
        visual.debug_bounds(POPOVER_CARD_SELECTOR).is_none(),
        "second escape closes the popover"
    );
}

#[gpui::test]
fn placement_follows_scrolling_parent_and_hides_while_trigger_out_of_view(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, _, _) = RecordingProvider::static_people();
        let mut f = Fixture::open_custom(
            &mut app,
            kind,
            size(px(640.), px(480.)),
            Placement::ScrollParent {
                width: 300.,
                viewport_height: 220.,
                above: 80.,
                below: 400.,
            },
            Some(provider),
            |input| input,
            |area| area,
        );

        f.type_text("@");
        let list_before = f.list_bounds().expect("list open before scroll");
        let trig_before = f.trigger_bounds(0);
        let parent_bounds = f.bounds(SCROLL_PARENT_SELECTOR);
        let scroll_at = point(parent_bounds.right() - px(8.), parent_bounds.top() + px(8.));

        // Scroll parent slightly so the field moves upward but stays inside viewport.
        f.visual.simulate_event(ScrollEvent {
            position: scroll_at,
            delta: ScrollDelta::Pixels(point(px(0.), px(-40.))),
            touch_phase: TouchPhase::Moved,
            ..ScrollEvent::default()
        });
        settle_scheduled(&mut f.visual);

        let list_after = f
            .list_bounds()
            .expect("list must stay open and visible when field stays in viewport");
        let trig_after = f.trigger_bounds(0);
        assert!(
            trig_after.top() < trig_before.top() - px(10.),
            "{kind:?}: sanity check parent scrolled field upward"
        );
        let field_shift = f32::from(trig_before.top()) - f32::from(trig_after.top());
        let list_shift = f32::from(list_before.top()) - f32::from(list_after.top());
        assert!(
            (field_shift - list_shift).abs() <= 2.,
            "{kind:?}: list must follow scrolled field (field shifted {field_shift}px, list shifted {list_shift}px)"
        );

        // Scroll further so the trigger row leaves the parent's viewport: list is hidden (not closed).
        f.visual.simulate_event(ScrollEvent {
            position: scroll_at,
            delta: ScrollDelta::Pixels(point(px(0.), px(-260.))),
            touch_phase: TouchPhase::Moved,
            ..ScrollEvent::default()
        });
        settle_scheduled(&mut f.visual);
        assert!(
            !f.is_list_open(),
            "{kind:?}: completion list must be hidden while trigger row is scrolled out of view"
        );

        // Scroll back into view: the list reappears without re-typing.
        f.visual.simulate_event(ScrollEvent {
            position: scroll_at,
            delta: ScrollDelta::Pixels(point(px(0.), px(260.))),
            touch_phase: TouchPhase::Moved,
            ..ScrollEvent::default()
        });
        settle_scheduled(&mut f.visual);
        assert!(
            f.is_list_open(),
            "{kind:?}: completion list must reappear when trigger row scrolls back into view"
        );
    }
}

#[gpui::test]
fn placement_caps_visible_rows_at_eight_and_scrolls_selected_item_into_view(
    cx: &mut TestAppContext,
) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let items: Vec<CompletionItem> = (0..12)
            .map(|i| CompletionItem::new(format!("user-{i}"), format!("user-{i:02}")))
            .collect();
        let provider: Rc<dyn CompletionProvider> = Rc::new(StaticCompletions::new('@', items));
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        f.type_text("@");
        let list = f.list_bounds().expect("list open with 12 items");
        let row_0 = f.item_bounds(0).expect("row 0 visible");
        let row_h = row_0.size.height;
        assert!(row_h > px(0.));

        // List height fits at most 8 rows (plus small frame/vertical padding, strictly less than 9 rows).
        assert!(
            list.size.height < row_h * 8.9,
            "{kind:?}: list height ({:?}) must cap visible rows at 8 (row_h={row_h:?})",
            list.size.height
        );

        // Count rows whose center lies within the list bounds: at most 8.
        let fully_visible = (0..12)
            .filter(|&i| {
                f.item_bounds(i).is_some_and(|b| {
                    b.top() >= list.top() - px(1.) && b.bottom() <= list.bottom() + px(1.)
                })
            })
            .count();
        assert!(
            (1..=8).contains(&fully_visible),
            "{kind:?}: expected at most 8 visible rows, found {fully_visible}"
        );

        // Move selection down 10 times to index 10: row 10 must scroll into view inside list bounds.
        for _ in 0..10 {
            f.key("down");
        }
        assert_eq!(f.selected_index(), Some(10));
        let row_10 = f.item_bounds(10).expect("selected row 10 must be drawn");
        assert!(
            row_10.top() >= list.top() - px(1.) && row_10.bottom() <= list.bottom() + px(1.),
            "{kind:?}: selected row 10 ({row_10:?}) must be scrolled inside list ({list:?})"
        );

        // Wrap back to index 0 (2 more downs: 10 -> 11 -> 0): row 0 scrolls back into view.
        f.key("down");
        f.key("down");
        assert_eq!(f.selected_index(), Some(0));
        let row_0_again = f.item_bounds(0).expect("wrapped row 0 must be drawn");
        assert!(
            row_0_again.top() >= list.top() - px(1.)
                && row_0_again.bottom() <= list.bottom() + px(1.),
            "{kind:?}: wrapped row 0 ({row_0_again:?}) must be scrolled back inside list ({list:?})"
        );
    }
}

// ---------------------------------------------------------------------------
// 8. Fields without a provider & provider panic propagation
// ---------------------------------------------------------------------------

#[gpui::test]
fn fields_without_provider_preserve_keys_and_accessibility(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let mut f = Fixture::open(&mut app, kind, None);

        f.type_text("@ada");
        assert!(
            !f.is_list_open(),
            "{kind:?}: field without provider must not open list"
        );
        assert!(f.listbox_option_labels().is_empty());

        match kind {
            FieldKind::Area => {
                f.key("enter");
                assert_eq!(f.text(), "@ada\n");
            }
            FieldKind::Input => {
                f.key("enter");
                assert_eq!(f.confirmed.get(), 1);
            }
        }

        f.key("escape");
        assert_eq!(f.escaped.get(), 1);

        f.key("tab");
        let after = f.after.clone();
        assert!(f.visual.update(|window, _| after.is_focused(window)));
    }
}

#[gpui::test]
#[should_panic(expected = "provider panic must not be caught")]
fn provider_panic_is_not_caught(cx: &mut TestAppContext) {
    let mut f = Fixture::open(cx, FieldKind::Input, Some(Rc::new(PanickingProvider)));
    f.type_text("@");
}

// ---------------------------------------------------------------------------
// 9. Review findings (#85 tests 2)
// ---------------------------------------------------------------------------

struct TempThemeSettings(PathBuf);

impl TempThemeSettings {
    fn apply(visual: &mut VisualTestContext, density: &str, font: f32) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "yard-text-completion-theme-{}-{}.json",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        let settings = serde_json::json!({
            "theme": { "ui_density": density, "ui_font_size": font, "mode": "dark" }
        });
        std::fs::write(&path, settings.to_string()).unwrap();
        visual.update(|window, cx| {
            yard_settings::init(cx);
            yard_settings::load(cx, path.clone());
            yard_ui::apply_theme_setting(cx);
            let font_size = yard_ui::ui_font_size(cx);
            assert_eq!(font_size, px(font));
            window.set_rem_size(font_size);
            window.refresh();
        });
        settle_scheduled(visual);
        Self(path)
    }
}

impl Drop for TempThemeSettings {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

struct DropFlagGuard(Arc<AtomicBool>);

impl Drop for DropFlagGuard {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

struct DropTrackingPendingProvider {
    pending: DropPendingQueue,
}

impl DropTrackingPendingProvider {
    fn new() -> (Rc<Self>, DropPendingQueue) {
        let pending: DropPendingQueue = Rc::default();
        let provider = Rc::new(Self {
            pending: pending.clone(),
        });
        (provider, pending)
    }
}

impl CompletionProvider for DropTrackingPendingProvider {
    fn triggers(&self) -> &[char] {
        &['@']
    }

    fn complete(&self, query: &CompletionQuery, cx: &mut App) -> CompletionResult {
        if query.text == "ab" {
            return CompletionResult::Ready(vec![CompletionItem::new("bob", "Bob").insert("@bob")]);
        }
        let (tx, rx) = oneshot::channel();
        let dropped = Arc::new(AtomicBool::new(false));
        let guard = DropFlagGuard(dropped.clone());
        self.pending
            .borrow_mut()
            .push((query.trigger, query.text.clone(), tx, dropped));
        CompletionResult::Pending(cx.background_executor().spawn(async move {
            let _guard = guard;
            rx.await.unwrap_or_default()
        }))
    }
}

// Point 1: Only an edit opens the list.
#[gpui::test]
fn only_an_edit_opens_list_focus_click_and_arrows_do_not(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, queries, _) = RecordingProvider::new(&['@'], |query, _| {
            let items = [
                CompletionItem::new("ada", "Ada").insert("@ada"),
                CompletionItem::new("adam", "Adam").insert("@adam"),
            ];
            let needle = query.text.to_lowercase();
            CompletionResult::Ready(
                items
                    .into_iter()
                    .filter(|item| item.label.to_lowercase().contains(&needle))
                    .collect(),
            )
        });
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        f.focus_outside();
        f.set_text("hi @ada");
        queries.borrow_mut().clear();

        // Focusing a field whose text already contains a trigger opens nothing.
        f.focus_field();
        assert!(
            !f.is_list_open(),
            "{kind:?}: focusing field with existing '@ada' must not open list"
        );
        assert!(
            queries.borrow().is_empty(),
            "{kind:?}: focusing field with existing '@ada' must not query provider: {:?}",
            queries.borrow()
        );

        // Clicking after '@ada' opens nothing and does not ask the provider.
        let last_char = f.trigger_bounds("hi @ad".len());
        f.click_point(point(last_char.right() + px(4.), last_char.center().y));
        assert_eq!(f.caret_utf16(), "hi @ada".len());
        assert!(
            !f.is_list_open(),
            "{kind:?}: clicking after existing '@ada' must not open list"
        );
        assert!(
            queries.borrow().is_empty(),
            "{kind:?}: clicking after existing '@ada' must not query provider: {:?}",
            queries.borrow()
        );

        // Moving caret with left/right inside the query opens nothing.
        f.key("left");
        assert_eq!(f.caret_utf16(), "hi @ad".len());
        assert!(
            !f.is_list_open(),
            "{kind:?}: pressing left into existing query must not open list"
        );
        assert!(
            queries.borrow().is_empty(),
            "{kind:?}: pressing left into existing query must not query provider: {:?}",
            queries.borrow()
        );

        f.key("right");
        assert_eq!(f.caret_utf16(), "hi @ada".len());
        assert!(
            !f.is_list_open(),
            "{kind:?}: pressing right inside existing query must not open list"
        );
        assert!(
            queries.borrow().is_empty(),
            "{kind:?}: pressing right inside existing query must not query provider: {:?}",
            queries.borrow()
        );

        // Typing a character there is an edit and opens the list.
        f.type_text("m");
        assert!(
            f.is_list_open(),
            "{kind:?}: typing after existing '@ada' must open list"
        );
        assert_eq!(f.listbox_option_labels(), vec!["Adam"]);
        assert_eq!(queries.borrow().last(), Some(&('@', "adam".to_owned())));
    }
}

// Point 1: Deleting back into a query opens the list.
#[gpui::test]
fn deleting_back_into_query_opens_list(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, queries, _) = RecordingProvider::static_people();
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        // From set_text("@ad ") + backspace removing the space.
        f.set_text("@ad ");
        assert!(!f.is_list_open());
        queries.borrow_mut().clear();
        f.key("backspace");
        assert_eq!(f.text(), "@ad");
        assert!(
            f.is_list_open(),
            "{kind:?}: deleting space back into '@ad' from set_text must open list"
        );
        assert_eq!(f.listbox_option_labels(), vec!["Ada"]);
        assert_eq!(queries.borrow().last(), Some(&('@', "ad".to_owned())));

        // From typed "@ad " (closed on space) + backspace removing the space.
        f.set_text("");
        f.type_text("@ad ");
        assert!(!f.is_list_open());
        queries.borrow_mut().clear();
        f.key("backspace");
        assert_eq!(f.text(), "@ad");
        assert!(
            f.is_list_open(),
            "{kind:?}: deleting space back into typed '@ad' must open list"
        );
        assert_eq!(f.listbox_option_labels(), vec!["Ada"]);
        assert_eq!(queries.borrow().last(), Some(&('@', "ad".to_owned())));
    }
}

// Point 2: Select all closes an open list.
#[gpui::test]
fn select_all_closes_open_list(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, _, _) = RecordingProvider::static_people();
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        f.type_text("hi @a");
        assert!(f.is_list_open(), "{kind:?}: list open before select all");

        f.key(SELECT_ALL_KEY);
        assert!(
            !f.is_list_open(),
            "{kind:?}: select all ({SELECT_ALL_KEY}) must close open list"
        );
        assert_eq!(f.text(), "hi @a");
        assert_eq!(f.selected_utf16(), 0.."hi @a".len());
    }
}

// Point 2: A Pending result arriving while a selection exists is dropped.
#[gpui::test]
fn pending_result_arriving_while_selection_exists_is_dropped(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, pending, _) = PendingProvider::new(&['@']);
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        // Select all while a Pending result is in flight.
        f.type_text("@a");
        assert_eq!(pending.borrow().len(), 2);
        let (_, _, tx_empty) = pending.borrow_mut().remove(0);
        let (_, query_a, tx_a) = pending.borrow_mut().remove(0);
        assert_eq!(query_a, "a");
        let _ = tx_empty.send(Vec::new());
        settle_scheduled(&mut f.visual);

        f.key(SELECT_ALL_KEY);
        assert_eq!(f.selected_utf16(), 0..2);
        let _ = tx_a.send(vec![CompletionItem::new("ada", "Ada").insert("@ada")]);
        settle_scheduled(&mut f.visual);
        assert!(
            !f.is_list_open(),
            "{kind:?}: Pending result arriving after select all must be dropped"
        );

        // Shift-left selection while a Pending result is in flight.
        f.set_text("");
        f.type_text("@b");
        assert_eq!(pending.borrow().len(), 2);
        let (_, _, tx_empty2) = pending.borrow_mut().remove(0);
        let (_, query_b, tx_b) = pending.borrow_mut().remove(0);
        assert_eq!(query_b, "b");
        let _ = tx_empty2.send(Vec::new());
        settle_scheduled(&mut f.visual);

        f.key("shift-left");
        assert!(!f.selected_utf16().is_empty());
        let _ = tx_b.send(vec![CompletionItem::new("bob", "Bob").insert("@bob")]);
        settle_scheduled(&mut f.visual);
        assert!(
            !f.is_list_open(),
            "{kind:?}: Pending result arriving while shift-left selection exists must be dropped"
        );
    }
}

// Point 3: set_read_only(true) closes list and enter, tab, and click change nothing.
#[gpui::test]
fn set_read_only_closes_list_and_blocks_accept_keys_and_click(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, _, accepted) = RecordingProvider::static_people();
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        f.type_text("@a");
        assert!(f.is_list_open(), "{kind:?}: list open before read-only");
        let option_pos = f.item_bounds(0).expect("item 0 visible").center();
        let changed_before = f.changed.get();

        f.set_read_only(true);
        assert!(
            !f.is_list_open(),
            "{kind:?}: set_read_only(true) must close open list"
        );

        // Clicking where option 0 was changes nothing and does not invoke accepted.
        f.click_point(option_pos);
        assert_eq!(
            f.text(),
            "@a",
            "{kind:?}: click where option was must not edit read-only field"
        );
        assert_eq!(f.changed.get(), changed_before);
        assert!(
            accepted.borrow().is_empty(),
            "{kind:?}: accepted must not be called after read-only click"
        );

        // Enter changes nothing and does not invoke accepted.
        f.focus_field();
        f.key("enter");
        assert_eq!(
            f.text(),
            "@a",
            "{kind:?}: enter must not edit read-only field"
        );
        assert_eq!(f.changed.get(), changed_before);
        assert!(
            accepted.borrow().is_empty(),
            "{kind:?}: accepted must not be called after read-only enter"
        );

        // Tab changes nothing and does not invoke accepted.
        f.focus_field();
        f.key("tab");
        assert_eq!(
            f.text(),
            "@a",
            "{kind:?}: tab must not edit read-only field"
        );
        assert_eq!(f.changed.get(), changed_before);
        assert!(
            accepted.borrow().is_empty(),
            "{kind:?}: accepted must not be called after read-only tab"
        );
    }
}

// Point 4: Escape suppression persists for same query, cleared by select-all + retrigger.
#[gpui::test]
fn escape_suppression_persists_for_same_query_and_clears_on_select_all_retrigger(
    cx: &mut TestAppContext,
) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, _, _) = RecordingProvider::static_people();
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        f.type_text("@a");
        assert!(f.is_list_open());

        f.key("escape");
        assert!(!f.is_list_open());

        // Continuing the same escaped query still does not open the list.
        f.type_text("d");
        assert_eq!(f.text(), "@ad");
        assert!(
            !f.is_list_open(),
            "{kind:?}: typing more of the escaped query ('@ad') must not reopen list"
        );

        // Selecting all and typing '@' replaces the old trigger and opens the list again.
        f.key(SELECT_ALL_KEY);
        f.type_text("@");
        assert_eq!(f.text(), "@");
        assert!(
            f.is_list_open(),
            "{kind:?}: select all then typing '@' must clear escape suppression and open list"
        );
    }
}

// Point 4: set_completions with a new provider after escape clears suppression.
#[gpui::test]
fn set_completions_with_new_provider_clears_escape_suppression(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (first_provider, _, _) = RecordingProvider::static_people();
        let mut f = Fixture::open(&mut app, kind, Some(first_provider));

        f.type_text("@a");
        assert!(f.is_list_open());
        f.key("escape");
        assert!(!f.is_list_open());

        let (second_provider, second_queries, _) = RecordingProvider::static_people();
        f.set_completions(Some(second_provider));

        // Editing the query after replacing the provider must open with the new provider.
        f.type_text("d");
        assert_eq!(f.text(), "@ad");
        assert!(
            f.is_list_open(),
            "{kind:?}: set_completions with a new provider must clear escape suppression"
        );
        assert_eq!(
            second_queries.borrow().last(),
            Some(&('@', "ad".to_owned()))
        );
        assert_eq!(f.listbox_option_labels(), vec!["Ada"]);
    }
}

// Point 5: Placement in a short window (default and larger UI font).
#[gpui::test]
fn placement_in_short_window_shrinks_never_covers_trigger_picks_larger_side_and_scrolls(
    cx: &mut TestAppContext,
) {
    let make_items = || {
        (0..8)
            .map(|i| CompletionItem::new(format!("item-{i}"), format!("Item {i:02}")))
            .collect::<Vec<_>>()
    };

    for kind in FieldKind::BOTH {
        let mut row_heights = Vec::new();
        for (font, short_height) in [(16.0_f32, 150.0_f32), (24.0_f32, 225.0_f32)] {
            // Near the top of a short window: more room below -> opens below, fits ~3 rows, scrolls to last.
            {
                let mut app = cx.new_app();
                let provider: Rc<dyn CompletionProvider> =
                    Rc::new(StaticCompletions::new('@', make_items()));
                let mut f = Fixture::open_custom(
                    &mut app,
                    kind,
                    size(px(640.), px(short_height)),
                    Placement::Top {
                        width: 320.,
                        left: 16.,
                    },
                    Some(provider),
                    |input| input,
                    |area| area.rows(1),
                );
                let _theme = TempThemeSettings::apply(&mut f.visual, "default", font);

                f.type_text("@");
                let list = f.list_bounds().expect("short-window top list open");
                let trig = f.trigger_bounds(0);
                let row_0 = f.item_bounds(0).expect("row 0 visible");
                let row_h = row_0.size.height;
                row_heights.push(row_h);

                assert!(
                    list.top() >= px(0.)
                        && list.bottom() <= px(short_height) + px(0.5)
                        && list.left() >= px(0.)
                        && list.right() <= px(640.5),
                    "{kind:?} top font={font}: list ({list:?}) must lie entirely inside 640x{short_height}"
                );
                assert!(
                    list.size.height < row_h * 5.0,
                    "{kind:?} top font={font}: list height ({:?}) must be shorter than 8 rows (row_h={row_h:?})",
                    list.size.height
                );
                assert!(
                    list.top() >= trig.bottom() - px(1.),
                    "{kind:?} top font={font}: list ({list:?}) must open below trigger ({trig:?}) and never cover it"
                );

                // Down to the last item (index 7): selected option scrolls into the visible surface.
                for _ in 0..7 {
                    f.key("down");
                }
                assert_eq!(f.selected_index(), Some(7));
                let list_after = f.list_bounds().expect("list still open");
                let last = f.item_bounds(7).expect("last item must be visible");
                assert!(
                    last.top() >= list_after.top() - px(1.)
                        && last.bottom() <= list_after.bottom() + px(1.),
                    "{kind:?} top font={font}: selected last item ({last:?}) must be inside surface ({list_after:?})"
                );
            }

            // Near the bottom of a short window: more room above -> opens above, fits ~3 rows, scrolls to last.
            {
                let mut app = cx.new_app();
                let provider: Rc<dyn CompletionProvider> =
                    Rc::new(StaticCompletions::new('@', make_items()));
                let mut f = Fixture::open_custom(
                    &mut app,
                    kind,
                    size(px(640.), px(short_height)),
                    Placement::Bottom {
                        width: 320.,
                        left: 16.,
                    },
                    Some(provider),
                    |input| input,
                    |area| area.rows(1),
                );
                let _theme = TempThemeSettings::apply(&mut f.visual, "default", font);

                f.type_text("@");
                let list = f.list_bounds().expect("short-window bottom list open");
                let trig = f.trigger_bounds(0);
                let row_0 = f.item_bounds(0).expect("row 0 visible");
                let row_h = row_0.size.height;

                assert!(
                    list.top() >= px(0.)
                        && list.bottom() <= px(short_height) + px(0.5)
                        && list.left() >= px(0.)
                        && list.right() <= px(640.5),
                    "{kind:?} bottom font={font}: list ({list:?}) must lie entirely inside 640x{short_height}"
                );
                assert!(
                    list.size.height < row_h * 5.0,
                    "{kind:?} bottom font={font}: list height ({:?}) must be shorter than 8 rows (row_h={row_h:?})",
                    list.size.height
                );
                assert!(
                    list.bottom() <= trig.top() + px(1.),
                    "{kind:?} bottom font={font}: list ({list:?}) must open above trigger ({trig:?}) and never cover it"
                );

                for _ in 0..7 {
                    f.key("down");
                }
                assert_eq!(f.selected_index(), Some(7));
                let list_after = f.list_bounds().expect("list still open");
                let last = f.item_bounds(7).expect("last item must be visible");
                assert!(
                    last.top() >= list_after.top() - px(1.)
                        && last.bottom() <= list_after.bottom() + px(1.),
                    "{kind:?} bottom font={font}: selected last item ({last:?}) must be inside surface ({list_after:?})"
                );
            }
        }
        assert!(
            row_heights[1] > row_heights[0],
            "{kind:?}: larger UI font must increase row height: {row_heights:?}"
        );
    }
}

// Point 6: Horizontal clipping in a narrow TextInput hides list and sends keys to field.
#[gpui::test]
fn horizontal_clipping_hides_list_and_routes_keys_to_text_input(cx: &mut TestAppContext) {
    let (provider, _, accepted) = RecordingProvider::new(&['@'], |_, _| {
        CompletionResult::Ready(vec![
            CompletionItem::new("long", "Long").insert("@long"),
            CompletionItem::new("other", "Other").insert("@other"),
        ])
    });
    let mut f = Fixture::open_custom(
        cx,
        FieldKind::Input,
        size(px(640.), px(480.)),
        Placement::Top {
            width: 80.,
            left: 16.,
        },
        Some(provider),
        |input| input,
        |area| area,
    );

    f.type_text("@");
    assert!(f.is_list_open(), "list opens while '@' is in view");

    f.type_text("abcdefghijklmnopqrstuvwxyz");
    let field_bounds = f.bounds(FIELD_SELECTOR);
    let trig = f.trigger_bounds(0);
    assert!(
        trig.right() <= field_bounds.left(),
        "sanity check: '@' ({trig:?}) scrolled past left edge of narrow TextInput ({field_bounds:?})"
    );
    assert!(
        !f.is_list_open(),
        "completion list must be hidden when '@' is horizontally scrolled out of view"
    );

    let text_before = f.text();
    let caret_before = f.caret_utf16();
    let confirmed_before = f.confirmed.get();

    f.key("down");
    f.key("up");
    assert_eq!(f.text(), text_before);
    assert_eq!(f.caret_utf16(), caret_before);
    assert!(accepted.borrow().is_empty());

    f.key("enter");
    assert_eq!(
        f.confirmed.get(),
        confirmed_before + 1,
        "enter while horizontally hidden must confirm TextInput"
    );
    assert_eq!(
        f.text(),
        text_before,
        "enter while horizontally hidden must not insert completion"
    );
    assert_eq!(f.caret_utf16(), caret_before);
    assert!(accepted.borrow().is_empty());
}

// Point 6: Vertical clipping in a scrolled TextArea hides list and sends keys to field.
#[gpui::test]
fn vertical_clipping_hides_list_and_routes_keys_to_text_area(cx: &mut TestAppContext) {
    let lines = "line0\n\nline2\nline3\nline4\nline5\nline6\nline7\nline8\nline9";
    let setup_hidden = |app: &mut TestAppContext| {
        let (provider, _, accepted) = RecordingProvider::static_people();
        let mut f = Fixture::open_custom(
            app,
            FieldKind::Area,
            size(px(640.), px(480.)),
            Placement::Top {
                width: 320.,
                left: 16.,
            },
            Some(provider),
            |input| input,
            |area| area.rows(3),
        );
        f.set_text(lines);
        let row1 = "line0\n".len();
        f.set_selected_utf16(row1..row1);
        f.type_text("@a");
        assert!(f.is_list_open(), "list opens on row 1 before scrolling");

        let viewport_center = f.bounds("yard-text-area-viewport").center();
        f.visual.simulate_event(ScrollEvent {
            position: viewport_center,
            delta: ScrollDelta::Pixels(point(px(0.), px(-200.))),
            touch_phase: TouchPhase::Moved,
            ..ScrollEvent::default()
        });
        settle_scheduled(&mut f.visual);
        assert!(
            !f.is_list_open(),
            "list must be hidden when TextArea scrolls trigger row out of view"
        );
        (f, accepted)
    };

    // Down moves caret to line2 instead of navigating hidden list.
    {
        let mut app = cx.new_app();
        let (mut f, accepted) = setup_hidden(&mut app);
        let text_before = f.text();
        f.key("down");
        assert_eq!(f.text(), text_before);
        assert!(
            f.caret_utf16() >= "line0\n@a\n".len(),
            "down while vertically hidden must move caret onto line2, got caret={}",
            f.caret_utf16()
        );
        assert!(accepted.borrow().is_empty());
    }

    // Up moves caret to line0 instead of navigating hidden list.
    {
        let mut app = cx.new_app();
        let (mut f, accepted) = setup_hidden(&mut app);
        let text_before = f.text();
        f.key("up");
        assert_eq!(f.text(), text_before);
        assert!(
            f.caret_utf16() <= "line0".len(),
            "up while vertically hidden must move caret onto line0, got caret={}",
            f.caret_utf16()
        );
        assert!(accepted.borrow().is_empty());
    }

    // Enter inserts a newline instead of accepting from hidden list.
    {
        let mut app = cx.new_app();
        let (mut f, accepted) = setup_hidden(&mut app);
        f.key("enter");
        assert!(
            f.text().starts_with("line0\n@a\n\nline2"),
            "enter while vertically hidden must insert newline, got {:?}",
            f.text()
        );
        assert!(accepted.borrow().is_empty());
    }
}

// Point 7: Labels start at the same x across items with and without icons.
#[test]
fn rows_align_labels_when_some_items_have_icons_and_others_do_not() {
    for kind in FieldKind::BOTH {
        let provider: Rc<dyn CompletionProvider> = Rc::new(StaticCompletions::new(
            '@',
            vec![
                CompletionItem::new("with-icon", "WithIcon").icon(IconName::AtSign),
                CompletionItem::new("without-icon", "WithoutIcon"),
                CompletionItem::new("also-icon", "AlsoIcon").icon(IconName::Hash),
            ],
        ));
        let field_slot: Rc<RefCell<Option<FieldEntity>>> = Rc::default();
        let slot_for_body = field_slot.clone();
        let mut harness = scene_support::SceneHarness::open(
            "dark",
            size(px(640.), px(480.)),
            move |_, window, cx| {
                let field = slot_for_body
                    .borrow_mut()
                    .get_or_insert_with(|| match kind {
                        FieldKind::Input => FieldEntity::Input(cx.new(|cx| {
                            TextInput::new(window, cx)
                                .label("Message")
                                .completions(provider.clone())
                        })),
                        FieldKind::Area => FieldEntity::Area(cx.new(|cx| {
                            TextArea::new(window, cx)
                                .label("Message")
                                .rows(4)
                                .completions(provider.clone())
                        })),
                    })
                    .clone();
                div()
                    .w(px(320.))
                    .child(field.render_element())
                    .into_any_element()
            },
        );
        let field = field_slot.borrow().clone().expect("field created");
        harness.settle();
        harness.update_window(|window, cx| {
            field.focus_handle(cx).focus(window, cx);
            field.commit("@", window, cx);
        });
        let scene = harness.settle();

        let with_icon_x = scene.text_bounds("WithIcon").left();
        let without_icon_x = scene.text_bounds("WithoutIcon").left();
        let also_icon_x = scene.text_bounds("AlsoIcon").left();
        assert!(
            (f32::from(with_icon_x) - f32::from(without_icon_x)).abs() <= 0.5,
            "{kind:?}: iconless row label x ({without_icon_x:?}) must align with icon row label x ({with_icon_x:?})"
        );
        assert!(
            (f32::from(with_icon_x) - f32::from(also_icon_x)).abs() <= 0.5,
            "{kind:?}: icon rows must align ({with_icon_x:?} vs {also_icon_x:?})"
        );
    }
}

// Point 7: Rows are inset as context menu rows are at the same density.
#[gpui::test]
fn rows_match_context_menu_inset_and_row_bounds_at_same_density(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        for density in ["compact", "default", "comfortable"] {
            let mut app = cx.new_app();
            let (provider, _, _) = RecordingProvider::static_people();
            let mut f = Fixture::open(&mut app, kind, Some(provider));
            let _theme = TempThemeSettings::apply(&mut f.visual, density, 16.0);
            let selected_color = f
                .visual
                .read(|cx| cx.theme().colors().ghost_element_selected);

            // Measure a ContextMenu entry's selected background inset at this density.
            f.visual.update(|window, cx| {
                Menu::new("reference-menu")
                    .entry("Ada", |_, _| {})
                    .entry("Alan", |_, _| {})
                    .open(window, cx, point(px(30.), px(40.)));
            });
            settle_scheduled(&mut f.visual);
            f.visual.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
            let menu_row = f.bounds("menu-row-0");
            let menu_bg = f
                .painted_quads_with_bg(menu_row, selected_color)
                .into_iter()
                .next()
                .unwrap_or_else(|| {
                    panic!("{kind:?} {density}: expected selected quad in menu row {menu_row:?}")
                });
            let menu_inset_left = menu_bg.left() - menu_row.left();
            let menu_inset_right = menu_row.right() - menu_bg.right();
            let menu_inset_top = menu_bg.top() - menu_row.top();
            let menu_inset_bottom = menu_row.bottom() - menu_bg.bottom();
            assert!(
                menu_inset_left > px(0.) && menu_inset_right > px(0.),
                "{kind:?} {density}: sanity check menu row is inset: row={menu_row:?}, bg={menu_bg:?}"
            );
            f.key("escape");
            assert!(f.visual.debug_bounds("menu-surface").is_none());

            // Now measure the completion list's selected row background at the same density.
            f.focus_field();
            f.type_text("@");
            let comp_row = f.item_bounds(0).expect("completion row 0 visible");
            let comp_bg = f
                .painted_quads_with_bg(comp_row, selected_color)
                .into_iter()
                .next()
                .unwrap_or_else(|| {
                    panic!(
                        "{kind:?} {density}: expected selected quad in completion row {comp_row:?}"
                    )
                });
            let comp_inset_left = comp_bg.left() - comp_row.left();
            let comp_inset_right = comp_row.right() - comp_bg.right();
            let comp_inset_top = comp_bg.top() - comp_row.top();
            let comp_inset_bottom = comp_row.bottom() - comp_bg.bottom();

            assert_eq!(
                comp_row.size.height, menu_row.size.height,
                "{kind:?} {density}: completion row height must match menu entry height"
            );
            assert!(
                (f32::from(comp_inset_left) - f32::from(menu_inset_left)).abs() <= 1.0
                    && (f32::from(comp_inset_right) - f32::from(menu_inset_right)).abs() <= 1.0,
                "{kind:?} {density}: horizontal inset mismatch: completion=({comp_inset_left:?}, {comp_inset_right:?}) vs menu=({menu_inset_left:?}, {menu_inset_right:?})"
            );
            assert!(
                (f32::from(comp_inset_top) - f32::from(menu_inset_top)).abs() <= 1.0
                    && (f32::from(comp_inset_bottom) - f32::from(menu_inset_bottom)).abs() <= 1.0
                    && (f32::from(comp_bg.size.height) - f32::from(menu_bg.size.height)).abs()
                        <= 1.0,
                "{kind:?} {density}: vertical inset mismatch: completion top/bottom/h=({comp_inset_top:?}, {comp_inset_bottom:?}, {:?}) vs menu=({menu_inset_top:?}, {menu_inset_bottom:?}, {:?})",
                comp_bg.size.height,
                menu_bg.size.height
            );
        }
    }
}

// Point 7: Right-click and middle-click on the surface do not reach the field.
#[gpui::test]
fn right_click_and_middle_click_on_surface_do_not_reach_field(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, _, _) = RecordingProvider::static_people();
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        match kind {
            FieldKind::Input => {
                f.type_text("hi @a");
            }
            FieldKind::Area => {
                f.set_text("hi \nline 1 text here\nline 2 text here\nline 3 text here");
                f.set_selected_utf16(3..3);
                f.type_text("@a");
            }
        }
        assert!(f.is_list_open());
        let caret_before = f.caret_utf16();
        let list_bounds = f.list_bounds().expect("list visible");
        let item_0 = f.item_bounds(0).expect("item 0 visible");
        let probes = [
            item_0.center(),
            point(list_bounds.left() + px(2.), item_0.center().y),
        ];
        if kind == FieldKind::Area {
            let field_bounds = f.bounds(FIELD_SELECTOR);
            assert!(
                field_bounds.contains(&probes[0]),
                "sanity check: completion row ({:?}) overlaps TextArea ({field_bounds:?})",
                probes[0]
            );
        }

        for surface_point in probes {
            // Right-click on the completion surface must not open a context menu or move the caret.
            f.right_click_point(surface_point);
            assert!(
                f.visual.debug_bounds("menu-surface").is_none(),
                "{kind:?}: right-click on completion surface ({surface_point:?}) must not open field context menu"
            );
            assert_eq!(
                f.caret_utf16(),
                caret_before,
                "{kind:?}: right-click on completion surface ({surface_point:?}) must not move caret"
            );
            assert!(
                f.is_field_focused(),
                "{kind:?}: right-click on completion surface ({surface_point:?}) must keep field focused"
            );
            assert!(
                f.is_list_open(),
                "{kind:?}: right-click on completion surface ({surface_point:?}) must not close list via field"
            );

            // Middle-click on the completion surface must not reach the field or move the caret.
            f.middle_click_point(surface_point);
            assert!(
                f.visual.debug_bounds("menu-surface").is_none(),
                "{kind:?}: middle-click on completion surface ({surface_point:?}) must not open context menu"
            );
            assert_eq!(
                f.caret_utf16(),
                caret_before,
                "{kind:?}: middle-click on completion surface ({surface_point:?}) must not move caret"
            );
            assert!(
                f.is_field_focused(),
                "{kind:?}: middle-click on completion surface ({surface_point:?}) must keep field focused"
            );
            assert_eq!(
                f.middle_clicks.get(),
                0,
                "{kind:?}: middle-click on completion surface ({surface_point:?}) must not bubble to field container"
            );
            assert!(f.is_list_open());
        }
    }
}

// Point 8: Newer query drops the older Pending task's future so it stops.
#[gpui::test]
fn newer_query_drops_older_pending_task_future(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, pending) = DropTrackingPendingProvider::new();
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        f.type_text("@");
        assert_eq!(pending.borrow().len(), 1);
        let (_, query_0, tx_0, dropped_0) = pending.borrow_mut().remove(0);
        assert_eq!(query_0, "");
        assert!(
            !dropped_0.load(Ordering::SeqCst),
            "{kind:?}: first pending future stays alive while awaiting"
        );

        // A newer Pending query drops the older task's future immediately.
        f.type_text("a");
        assert_eq!(pending.borrow().len(), 1);
        let (_, query_1, tx_1, dropped_1) = pending.borrow_mut().remove(0);
        assert_eq!(query_1, "a");
        assert!(
            dropped_0.load(Ordering::SeqCst),
            "{kind:?}: newer query must drop older Pending task's future"
        );
        assert!(
            tx_0.send(vec![CompletionItem::new("stale", "Stale")])
                .is_err(),
            "{kind:?}: older Pending receiver must be dropped so send returns Err"
        );
        assert!(
            !dropped_1.load(Ordering::SeqCst),
            "{kind:?}: newer pending future stays alive"
        );

        // A newer Ready query also drops the older Pending task's future.
        f.type_text("b");
        assert!(
            dropped_1.load(Ordering::SeqCst),
            "{kind:?}: newer Ready query must drop older Pending task's future"
        );
        assert!(
            tx_1.send(vec![CompletionItem::new("stale", "Stale")])
                .is_err(),
            "{kind:?}: superseded Pending receiver must be dropped"
        );
        assert!(f.is_list_open());
        assert_eq!(f.listbox_option_labels(), vec!["Bob"]);

        // Escape also drops an in-flight Pending task's future.
        f.set_text("");
        f.type_text("@");
        let (_, _, tx_2, dropped_2) = pending.borrow_mut().remove(0);
        assert!(!dropped_2.load(Ordering::SeqCst));
        f.key("escape");
        assert!(
            dropped_2.load(Ordering::SeqCst),
            "{kind:?}: escape must drop in-flight Pending task's future"
        );
        assert!(
            tx_2.send(vec![CompletionItem::new("late", "Late")])
                .is_err()
        );
    }
}

struct ProbePopoverCard(FocusHandle);

impl EventEmitter<DismissEvent> for ProbePopoverCard {}

impl Focusable for ProbePopoverCard {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.0.clone()
    }
}

impl Render for ProbePopoverCard {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id(POPOVER_CARD_SELECTOR)
            .debug_selector(|| POPOVER_CARD_SELECTOR.into())
            .track_focus(&self.0)
            .w(px(140.))
            .h(px(40.))
            .child("Probe")
    }
}

struct RemovableFieldHost {
    root: FocusHandle,
    field: Option<FieldEntity>,
    show_field: bool,
}

impl Render for RemovableFieldHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .relative()
            .track_focus(&self.root)
            .p(px(16.))
            .children(
                self.show_field
                    .then(|| {
                        self.field
                            .as_ref()
                            .map(|field| div().w(px(240.)).child(field.render_element()))
                    })
                    .flatten(),
            )
            .child(
                div()
                    .absolute()
                    .top(px(16.))
                    .right(px(16.))
                    .debug_selector(|| POPOVER_TRIGGER_SELECTOR.into())
                    .child(Popover::new(
                        "probe-surface-popover",
                        Button::new("open-probe-popover", "Probe"),
                        |_, cx| cx.new(|cx| ProbePopoverCard(cx.focus_handle())),
                    )),
            )
            .child(yard_ui::render_menu_overlay(&self.root, window, cx))
    }
}

// Point 9: Removing or dropping the field while the list is open leaves no surface in the window.
#[gpui::test]
fn removing_or_dropping_field_while_list_open_clears_surface_without_panic(
    cx: &mut TestAppContext,
) {
    for kind in FieldKind::BOTH {
        for drop_entity in [false, true] {
            let mut app = cx.new_app();
            init_ui_and_keys(&mut app);
            let (provider, _, _) = RecordingProvider::static_people();
            let window = app.open_window(size(px(640.), px(480.)), move |window, cx| {
                let field = match kind {
                    FieldKind::Input => FieldEntity::Input(cx.new(|cx| {
                        TextInput::new(window, cx)
                            .label("Removable")
                            .completions(provider.clone())
                    })),
                    FieldKind::Area => FieldEntity::Area(cx.new(|cx| {
                        TextArea::new(window, cx)
                            .label("Removable")
                            .rows(2)
                            .completions(provider.clone())
                    })),
                };
                RemovableFieldHost {
                    root: cx.focus_handle(),
                    field: Some(field),
                    show_field: true,
                }
            });
            let host = window.entity(&app).unwrap();
            let mut visual = VisualTestContext::from_window(window.into(), &app);
            visual.update(|window, cx| {
                window.activate_window();
                let focus = host
                    .read(cx)
                    .field
                    .as_ref()
                    .expect("field present")
                    .focus_handle(cx);
                focus.focus(window, cx);
            });
            settle_scheduled(&mut visual);

            visual.simulate_input("@");
            settle_scheduled(&mut visual);
            let list_bounds = visual
                .debug_bounds(LIST_SELECTOR)
                .expect("completion list open");
            let old_surface_point = list_bounds.center();

            // Remove the field from the render tree (or drop the entity) while the list is open.
            host.update(&mut visual, |host, cx| {
                if drop_entity {
                    host.field = None;
                } else {
                    host.show_field = false;
                }
                cx.notify();
            });
            settle_scheduled(&mut visual);

            assert!(
                visual.debug_bounds(LIST_SELECTOR).is_none(),
                "{kind:?} drop_entity={drop_entity}: no completion surface may remain drawn"
            );

            // Open a popover elsewhere in the window and click where the completion surface used
            // to be: outside-click dismissal proves the surface registry no longer claims it.
            let trigger = visual
                .debug_bounds(POPOVER_TRIGGER_SELECTOR)
                .expect("popover trigger");
            click_at(&mut visual, trigger.center());
            let card_bounds = visual
                .debug_bounds(POPOVER_CARD_SELECTOR)
                .expect("probe popover opened");
            assert!(
                !card_bounds.contains(&old_surface_point) && !trigger.contains(&old_surface_point),
                "{kind:?} drop_entity={drop_entity}: probe {old_surface_point:?} must lie outside popover ({card_bounds:?})"
            );

            click_at(&mut visual, old_surface_point);
            assert!(
                visual.debug_bounds(POPOVER_CARD_SELECTOR).is_none(),
                "{kind:?} drop_entity={drop_entity}: surface registry must not retain old surface at {old_surface_point:?}"
            );
        }
    }
}

// Point 9: Unicode (Vietnamese diacritics + emoji) replaces query accurately and sets UTF-16 caret.
#[gpui::test]
fn unicode_vietnamese_and_emoji_before_trigger_replaces_query_and_sets_utf16_caret(
    cx: &mut TestAppContext,
) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, _, accepted) = RecordingProvider::static_people();
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        f.type_text("chào 👋 @ad");
        assert!(
            f.is_list_open(),
            "{kind:?}: list opens after Vietnamese text and emoji"
        );
        assert_eq!(f.listbox_option_labels(), vec!["Ada"]);

        f.key("enter");
        let expected = "chào 👋 @ada ";
        assert_eq!(f.text(), expected);
        assert_eq!(
            f.caret_utf16(),
            expected.encode_utf16().count(),
            "{kind:?}: UTF-16 caret must match {:?} ({} utf16 units, {} bytes)",
            expected,
            expected.encode_utf16().count(),
            expected.len()
        );
        assert_eq!(
            accepted.borrow().as_slice(),
            &[("ada".to_owned(), "Ada".to_owned())]
        );

        // Middle of Unicode text before existing whitespace: no duplicate space.
        f.set_text("chào 👋  tiếng Việt 🎉");
        let insert_at = "chào 👋 ".encode_utf16().count();
        f.set_selected_utf16(insert_at..insert_at);
        f.type_text("@ad");
        assert!(f.is_list_open());
        f.key("enter");
        assert_eq!(f.text(), "chào 👋 @ada tiếng Việt 🎉");
        assert_eq!(f.caret_utf16(), "chào 👋 @ada".encode_utf16().count());

        // Inside parentheses with surrounding Unicode: inserts trailing space.
        f.set_text("chào 👋 ()🎉");
        let inside_parens = "chào 👋 (".encode_utf16().count();
        f.set_selected_utf16(inside_parens..inside_parens);
        f.type_text("@ad");
        assert!(f.is_list_open());
        f.key("enter");
        assert_eq!(f.text(), "chào 👋 (@ada )🎉");
        assert_eq!(f.caret_utf16(), "chào 👋 (@ada ".encode_utf16().count());
    }
}

// Point 9: Redo after undo of an insert restores the insert.
#[gpui::test]
fn redo_after_undo_of_insert_restores_insert(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, _, _) = RecordingProvider::static_people();
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        f.type_text("hi @al");
        f.key("enter");
        assert_eq!(f.text(), "hi @alan ");

        f.key(UNDO_KEY);
        assert_eq!(f.text(), "hi @al");

        f.key(REDO_KEY);
        assert_eq!(
            f.text(),
            "hi @alan ",
            "{kind:?}: redo after undo must bring the completion insert back"
        );
        assert_eq!(f.caret_utf16(), "hi @alan ".encode_utf16().count());
        assert!(!f.is_list_open());
    }
}

// Point 9: Hovering a row draws its hover background without changing selection.
#[gpui::test]
fn hovering_row_paints_hover_background_without_changing_selection(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, _, accepted) = RecordingProvider::static_people();
        let mut f = Fixture::open(&mut app, kind, Some(provider));
        let (hover_color, selected_color) = f.visual.read(|cx| {
            let colors = cx.theme().colors();
            (colors.ghost_element_hover, colors.ghost_element_selected)
        });

        f.type_text("@");
        assert_eq!(f.selected_index(), Some(0));
        let item_0 = f.item_bounds(0).expect("item 0 visible");
        let item_1 = f.item_bounds(1).expect("item 1 visible");

        assert!(
            f.painted_quads_with_bg(item_1, hover_color).is_empty(),
            "{kind:?}: unselected row 1 has no hover background before pointer enters"
        );

        f.hover_point(item_1.center());
        // Force a paint after hover if hover state didn't schedule an animation frame.
        f.visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        assert_eq!(
            f.selected_index(),
            Some(0),
            "{kind:?}: hovering row 1 must not change selected item 0"
        );
        assert!(
            !f.painted_quads_with_bg(item_1, hover_color).is_empty(),
            "{kind:?}: hovered row 1 must paint ghost_element_hover background"
        );
        assert!(
            !f.painted_quads_with_bg(item_0, selected_color).is_empty(),
            "{kind:?}: selected row 0 must keep ghost_element_selected background"
        );

        f.key("enter");
        assert_eq!(
            f.text(),
            "@ada ",
            "{kind:?}: enter must insert selected row 0, not hovered row 1"
        );
        assert_eq!(
            accepted.borrow().as_slice(),
            &[("ada".to_owned(), "Ada".to_owned())]
        );
    }
}

// ---------------------------------------------------------------------------
// 10. Re-review findings (#85 tests 3)
// ---------------------------------------------------------------------------

fn any_query_provider(triggers: &[char]) -> (Rc<RecordingProvider>, QueryLog, AcceptedLog) {
    RecordingProvider::new(triggers, |query, _| {
        CompletionResult::Ready(vec![
            CompletionItem::new("first", "First")
                .detail("Detail")
                .insert(format!("{}first", query.trigger)),
            CompletionItem::new("second", "Second").insert(format!("{}second", query.trigger)),
        ])
    })
}

fn assert_all_triggers_valid(queries: &QueryLog, allowed: &[char], context: &str) {
    for (trigger, text) in queries.borrow().iter() {
        assert!(
            allowed.contains(trigger),
            "{context}: provider asked with trigger {trigger:?} (query {text:?}), not in {allowed:?}"
        );
    }
}

// Point 1: Undo of an insert and Redo leave the list closed and do not ask the provider.
#[gpui::test]
fn undo_and_redo_leave_list_closed_and_do_not_query_provider(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, queries, _) = RecordingProvider::static_people();
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        // Undo of an accepted insert brings back "hi @al" without opening or querying.
        f.type_text("hi @al");
        assert!(f.is_list_open());
        f.key("enter");
        assert_eq!(f.text(), "hi @alan ");
        assert!(!f.is_list_open());

        queries.borrow_mut().clear();
        f.key(UNDO_KEY);
        assert_eq!(f.text(), "hi @al");
        assert!(
            !f.is_list_open(),
            "{kind:?}: undo of completion insert back to \"hi @al\" must leave list closed"
        );
        assert!(
            queries.borrow().is_empty(),
            "{kind:?}: undo back to \"hi @al\" must not ask provider: {:?}",
            queries.borrow()
        );

        // Redo restores the insert and leaves the list closed without querying.
        queries.borrow_mut().clear();
        f.key(REDO_KEY);
        assert_eq!(f.text(), "hi @alan ");
        assert!(
            !f.is_list_open(),
            "{kind:?}: redo of completion insert must leave list closed"
        );
        assert!(
            queries.borrow().is_empty(),
            "{kind:?}: redo of completion insert must not ask provider: {:?}",
            queries.borrow()
        );

        // Redo restoring a typed "hi @al" query at the caret also leaves the list closed.
        f.set_text("");
        f.type_text("hi @al");
        assert!(f.is_list_open());
        f.key(UNDO_KEY);
        assert!(!f.is_list_open());
        assert_ne!(f.text(), "hi @al");

        queries.borrow_mut().clear();
        f.key(REDO_KEY);
        assert_eq!(f.text(), "hi @al");
        assert!(
            !f.is_list_open(),
            "{kind:?}: redo back to \"hi @al\" must leave list closed"
        );
        assert!(
            queries.borrow().is_empty(),
            "{kind:?}: redo back to \"hi @al\" must not ask provider: {:?}",
            queries.borrow()
        );
    }
}

// Point 1: A paste of "@ad" leaves the list closed and does not query the provider.
#[gpui::test]
fn paste_of_trigger_query_leaves_list_closed_and_does_not_query_provider(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, queries, _) = RecordingProvider::static_people();
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        queries.borrow_mut().clear();
        f.paste("@ad");
        assert_eq!(f.text(), "@ad");
        assert!(
            !f.is_list_open(),
            "{kind:?}: pasting \"@ad\" into an empty field must leave list closed"
        );
        assert!(
            queries.borrow().is_empty(),
            "{kind:?}: pasting \"@ad\" must not ask provider: {:?}",
            queries.borrow()
        );

        f.set_text("hi ");
        queries.borrow_mut().clear();
        f.paste("@ad");
        assert_eq!(f.text(), "hi @ad");
        assert!(
            !f.is_list_open(),
            "{kind:?}: pasting \"@ad\" after whitespace must leave list closed"
        );
        assert!(
            queries.borrow().is_empty(),
            "{kind:?}: pasting \"@ad\" after whitespace must not ask provider: {:?}",
            queries.borrow()
        );
    }
}

// Point 1: Accessibility SetValue to "@ad", and to "Ada" while "@a" was open, leaves the list
// closed, and the provider is never asked with a trigger not in its triggers().
#[gpui::test]
fn a11y_set_value_leaves_list_closed_and_never_queries_with_invalid_trigger(
    cx: &mut TestAppContext,
) {
    // TextInput supports headless AccessibleAction::SetValue via perform_a11y_action.
    {
        let mut app = cx.new_app();
        let (provider, queries, _) = any_query_provider(&['@', '#']);
        let mut f = Fixture::open(&mut app, FieldKind::Input, Some(provider));

        queries.borrow_mut().clear();
        f.a11y_set_value("@ad");
        assert_eq!(f.text(), "@ad");
        assert!(
            !f.is_list_open(),
            "TextInput: SetValue(\"@ad\") must leave list closed"
        );
        assert!(
            queries.borrow().is_empty(),
            "TextInput: SetValue(\"@ad\") must not query provider: {:?}",
            queries.borrow()
        );

        f.set_text("");
        f.type_text("@a");
        assert!(f.is_list_open());
        queries.borrow_mut().clear();

        f.a11y_set_value("Ada");
        assert_eq!(f.text(), "Ada");
        assert!(
            !f.is_list_open(),
            "TextInput: SetValue(\"Ada\") while \"@a\" was open must close list"
        );
        assert_all_triggers_valid(&queries, &['@', '#'], "TextInput SetValue(\"Ada\")");
        assert!(
            queries.borrow().is_empty(),
            "TextInput: SetValue(\"Ada\") must not query provider: {:?}",
            queries.borrow()
        );
    }

    // Both fields: replacing "@a" with "Ada" via an explicit range must close the list and
    // never ask the provider with a trigger outside triggers().
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, queries, _) = any_query_provider(&['@', '#']);
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        f.type_text("@a");
        assert!(f.is_list_open());
        queries.borrow_mut().clear();

        f.replace_in_range(0..2, "Ada");
        assert_eq!(f.text(), "Ada");
        assert!(
            !f.is_list_open(),
            "{kind:?}: replacing \"@a\" with \"Ada\" must close the list"
        );
        assert_all_triggers_valid(&queries, &['@', '#'], &format!("{kind:?} replace with Ada"));
        assert!(
            queries.borrow().is_empty(),
            "{kind:?}: replacing \"@a\" with \"Ada\" must not query provider: {:?}",
            queries.borrow()
        );
    }
}

// Point 1: mark_text("@ad") followed by unmark_text opens the list with query "ad".
#[gpui::test]
fn mark_text_followed_by_unmark_text_opens_list_with_query(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, queries, _) = RecordingProvider::static_people();
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        queries.borrow_mut().clear();
        f.mark("@ad");
        assert_eq!(f.text(), "@ad");
        assert!(
            !f.is_list_open(),
            "{kind:?}: marked \"@ad\" must stay closed while composing"
        );
        assert!(
            queries.borrow().is_empty(),
            "{kind:?}: marked \"@ad\" must not query provider: {:?}",
            queries.borrow()
        );

        f.unmark();
        assert_eq!(f.text(), "@ad");
        assert!(
            f.is_list_open(),
            "{kind:?}: unmark_text committing \"@ad\" must open completion list"
        );
        assert_eq!(
            queries.borrow().last(),
            Some(&('@', "ad".to_owned())),
            "{kind:?}: unmark_text must ask provider with trigger '@' and query \"ad\""
        );
        assert_eq!(f.listbox_option_labels(), vec!["Ada"]);
    }
}

// Point 2: Positions stay right after undo of a forward delete, SetValue, and explicit-range
// replace before the trigger; typing inside a trigger-free word never opens anything.
#[gpui::test]
fn positions_stay_right_after_undo_of_forward_delete_set_value_and_explicit_range_replace(
    cx: &mut TestAppContext,
) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, queries, _) = any_query_provider(&['@', '#']);
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        // 1. Undo of a forward delete before a trigger keeps trigger tracking accurate.
        f.type_text("x @a");
        assert!(f.is_list_open());
        f.key(ROW_START_KEY);
        assert_eq!(f.caret_utf16(), 0);
        f.key("delete");
        assert_eq!(f.text(), " @a");
        f.key(UNDO_KEY);
        assert_eq!(f.text(), "x @a");

        queries.borrow_mut().clear();
        f.key(ROW_END_KEY);
        f.type_text("d");
        assert_eq!(f.text(), "x @ad");
        assert_all_triggers_valid(
            &queries,
            &['@', '#'],
            &format!("{kind:?} undo forward delete"),
        );
        assert!(
            f.is_list_open(),
            "{kind:?}: editing existing query after undo of forward delete must open"
        );
        assert_eq!(queries.borrow().last(), Some(&('@', "ad".to_owned())));

        f.type_text(" #r");
        assert_all_triggers_valid(
            &queries,
            &['@', '#'],
            &format!("{kind:?} new trigger after undo forward delete"),
        );
        assert!(
            f.is_list_open(),
            "{kind:?}: typing a new trigger after undo of forward delete must open"
        );
        assert_eq!(queries.borrow().last(), Some(&('#', "r".to_owned())));

        // Forward-deleting the trigger itself and undoing still lets typing after it open.
        f.set_text("");
        f.type_text("hi @");
        f.key("left");
        f.key("delete");
        assert_eq!(f.text(), "hi ");
        f.key(UNDO_KEY);
        assert_eq!(f.text(), "hi @");
        queries.borrow_mut().clear();
        f.key("right");
        f.type_text("a");
        assert_eq!(f.text(), "hi @a");
        assert_all_triggers_valid(
            &queries,
            &['@', '#'],
            &format!("{kind:?} undo forward delete of trigger"),
        );
        assert!(
            f.is_list_open(),
            "{kind:?}: typing after restored trigger from undo of forward delete must open"
        );
        assert_eq!(queries.borrow().last(), Some(&('@', "a".to_owned())));

        // 2. Explicit-range replace (range before the trigger).
        f.set_text("");
        f.type_text("a @a");
        assert!(f.is_list_open());
        queries.borrow_mut().clear();
        f.replace_in_range(0..1, "hello ");
        assert_eq!(f.text(), "hello  @a");
        assert_all_triggers_valid(
            &queries,
            &['@', '#'],
            &format!("{kind:?} explicit range replace before trigger"),
        );
        f.key(ROW_END_KEY);
        f.type_text("d");
        assert_eq!(f.text(), "hello  @ad");
        assert_all_triggers_valid(
            &queries,
            &['@', '#'],
            &format!("{kind:?} edit after explicit range replace"),
        );
        assert!(
            f.is_list_open(),
            "{kind:?}: query after explicit-range replace before trigger must open"
        );
        assert_eq!(queries.borrow().last(), Some(&('@', "ad".to_owned())));
        f.type_text(" #r");
        assert!(f.is_list_open());
        assert_eq!(queries.borrow().last(), Some(&('#', "r".to_owned())));

        // Explicit-range replace replacing prefix with a trigger-free word: typing in that word
        // must never open anything, and a subsequent valid trigger opens with right query.
        f.set_text("");
        f.type_text("ab @a");
        assert!(f.is_list_open());
        f.replace_in_range(0..2, "hi word");
        assert_eq!(f.text(), "hi word @a");
        queries.borrow_mut().clear();
        f.type_text("s");
        assert_eq!(f.text(), "hi words @a");
        assert_all_triggers_valid(
            &queries,
            &['@', '#'],
            &format!("{kind:?} typing inside trigger-free word after explicit range replace"),
        );
        assert!(
            !f.is_list_open(),
            "{kind:?}: typing inside a trigger-free word must never open completion"
        );
        assert!(
            queries.borrow().is_empty(),
            "{kind:?}: typing inside a trigger-free word must not ask provider: {:?}",
            queries.borrow()
        );
        f.type_text(" #tag");
        assert!(f.is_list_open());
        assert_eq!(queries.borrow().last(), Some(&('#', "tag".to_owned())));

        // 3. Accessibility SetValue (TextInput) keeps positions right and never opens in
        // trigger-free words.
        if kind == FieldKind::Input {
            f.set_text("");
            f.type_text("@a");
            assert!(f.is_list_open());
            f.a11y_set_value("hello");
            assert!(!f.is_list_open());
            queries.borrow_mut().clear();

            f.type_text("x");
            assert_eq!(f.text(), "hellox");
            assert_all_triggers_valid(&queries, &['@', '#'], "TextInput typing after SetValue");
            assert!(
                !f.is_list_open(),
                "TextInput: typing inside trigger-free word after SetValue must not open"
            );
            assert!(
                queries.borrow().is_empty(),
                "TextInput: typing inside trigger-free word after SetValue must not query: {:?}",
                queries.borrow()
            );

            f.type_text(" @ad");
            assert!(f.is_list_open());
            assert_eq!(queries.borrow().last(), Some(&('@', "ad".to_owned())));

            f.set_text("");
            f.type_text("01234567 @a");
            f.a11y_set_value("hi");
            queries.borrow_mut().clear();
            f.type_text(" @abcdefg");
            assert_all_triggers_valid(
                &queries,
                &['@', '#'],
                "TextInput new trigger after shrinking SetValue",
            );
            assert!(f.is_list_open());
            assert_eq!(queries.borrow().last(), Some(&('@', "abcdefg".to_owned())));

            f.set_text("");
            f.type_text("0123456789");
            f.a11y_set_value("hi @a");
            assert!(!f.is_list_open());
            queries.borrow_mut().clear();
            f.type_text("d");
            assert_eq!(f.text(), "hi @ad");
            assert!(
                f.is_list_open(),
                "TextInput: typing after trigger introduced by SetValue must open"
            );
            assert_eq!(queries.borrow().last(), Some(&('@', "ad".to_owned())));
        }

        // 4. Plain typing inside a trigger-free word never opens anything.
        f.set_text("");
        queries.borrow_mut().clear();
        f.type_text("hello");
        f.key("left");
        f.key("left");
        f.type_text("xy");
        assert_eq!(f.text(), "helxylo");
        assert!(
            !f.is_list_open(),
            "{kind:?}: typing inside a trigger-free word must never open"
        );
        assert!(
            queries.borrow().is_empty(),
            "{kind:?}: typing inside a trigger-free word must not ask provider: {:?}",
            queries.borrow()
        );
    }
}

// Point 3: Inner triggers keep the first valid trigger in the word; "(@a" opens on '@'.
#[gpui::test]
fn inner_triggers_keep_first_valid_trigger_and_open_after_paren(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, queries, _) = any_query_provider(&['@', '#']);
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        // "@a@b" keeps the first '@' with query "a@b".
        f.type_text("@a@b");
        assert!(
            f.is_list_open(),
            "{kind:?}: \"@a@b\" must keep list open on the first '@'"
        );
        assert_eq!(
            queries.borrow().last(),
            Some(&('@', "a@b".to_owned())),
            "{kind:?}: \"@a@b\" must pass query \"a@b\" for trigger '@'"
        );
        f.key("enter");
        assert_eq!(
            f.text(),
            "@first ",
            "{kind:?}: accepting \"@a@b\" must replace the whole query from the first '@'"
        );

        // "#a@b" with both triggers keeps '#' with query "a@b".
        f.set_text("");
        queries.borrow_mut().clear();
        f.type_text("#a@b");
        assert!(
            f.is_list_open(),
            "{kind:?}: \"#a@b\" must keep list open on '#'"
        );
        assert_eq!(
            queries.borrow().last(),
            Some(&('#', "a@b".to_owned())),
            "{kind:?}: \"#a@b\" must pass query \"a@b\" for trigger '#'"
        );
        f.key("enter");
        assert_eq!(
            f.text(),
            "#first ",
            "{kind:?}: accepting \"#a@b\" must replace from '#'"
        );

        // "(@a" opens on '@'.
        f.set_text("");
        queries.borrow_mut().clear();
        f.type_text("(@a");
        assert!(
            f.is_list_open(),
            "{kind:?}: \"(@a\" must open completion on '@'"
        );
        assert_eq!(
            queries.borrow().last(),
            Some(&('@', "a".to_owned())),
            "{kind:?}: \"(@a\" must query trigger '@' with \"a\""
        );
        f.key("enter");
        assert_eq!(f.text(), "(@first ");
    }
}

// Point 4: A query of 256 characters is still asked; typing the 257th closes the list;
// then a space and a new '@' open again.
#[gpui::test]
fn query_up_to_256_chars_stays_open_257th_closes_and_next_trigger_reopens(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, queries, _) = any_query_provider(&['@']);
        // Wide field keeps '@' in view at 256 characters (no horizontal/vertical clipping).
        let mut f = Fixture::open_custom(
            &mut app,
            kind,
            size(px(3600.), px(480.)),
            Placement::Top {
                width: 3200.,
                left: 16.,
            },
            Some(provider),
            |input| input,
            |area| area,
        );

        f.type_text("@");
        assert!(f.is_list_open());

        // Bring query length to 255, then type the 256th character.
        let prefix = "a".repeat(255);
        f.commit(&prefix);
        assert!(
            f.is_list_open(),
            "{kind:?}: 255-character query must keep list open"
        );
        queries.borrow_mut().clear();

        f.type_text("z");
        let expected_256 = format!("{prefix}z");
        assert_eq!(expected_256.chars().count(), 256);
        assert!(
            f.is_list_open(),
            "{kind:?}: query of 256 characters must keep list open"
        );
        assert_eq!(
            queries.borrow().last(),
            Some(&('@', expected_256)),
            "{kind:?}: query of 256 characters must still be asked"
        );

        // Typing the 257th character closes the list and does not ask with 257 chars.
        queries.borrow_mut().clear();
        f.type_text("x");
        assert!(
            !f.is_list_open(),
            "{kind:?}: typing the 257th query character must close the list"
        );
        assert!(
            queries.borrow().is_empty(),
            "{kind:?}: 257-character query must not be asked: {:?}",
            queries.borrow()
        );

        // A space and a new '@' open again.
        f.type_text(" @");
        assert!(
            f.is_list_open(),
            "{kind:?}: a space and a new '@' after a >256-char word must open again"
        );
        assert_eq!(queries.borrow().last(), Some(&('@', String::new())));
    }
}

// Point 5: Escape stays closed while the caret stays in the query, and reopens after the caret
// leaves the query.
#[gpui::test]
fn escape_stays_closed_inside_query_and_reopens_after_caret_leaves(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, _, _) = RecordingProvider::static_people();
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        // 1. "x @a", escape, type 'd': still closed.
        f.type_text("x @a");
        assert!(f.is_list_open());
        f.key("escape");
        assert!(!f.is_list_open());
        f.type_text("d");
        assert_eq!(f.text(), "x @ad");
        assert!(
            !f.is_list_open(),
            "{kind:?}: typing 'd' into escaped \"x @a\" must stay closed"
        );

        // 2. "x @a", escape, home, type 'x', end, type 'd': opens again because caret left query.
        f.set_text("");
        f.type_text("x @a");
        assert!(f.is_list_open());
        f.key("escape");
        assert!(!f.is_list_open());
        f.key(ROW_START_KEY);
        assert_eq!(f.caret_utf16(), 0, "{kind:?}: row start moves caret to 0");
        f.type_text("x");
        assert_eq!(f.text(), "xx @a");
        f.key(ROW_END_KEY);
        assert_eq!(f.caret_utf16(), "xx @a".len());
        f.type_text("d");
        assert_eq!(f.text(), "xx @ad");
        assert!(
            f.is_list_open(),
            "{kind:?}: leaving escaped query (home, type 'x', end) then typing 'd' must reopen"
        );
        assert_eq!(f.listbox_option_labels(), vec!["Ada"]);

        // 2b. Leaving escaped query without shifting its offset (home, end, type 'd') also reopens.
        f.set_text("");
        f.type_text("x @a");
        assert!(f.is_list_open());
        f.key("escape");
        assert!(!f.is_list_open());
        f.key(ROW_START_KEY);
        assert_eq!(f.caret_utf16(), 0);
        f.key(ROW_END_KEY);
        assert_eq!(f.caret_utf16(), "x @a".len());
        f.type_text("d");
        assert_eq!(f.text(), "x @ad");
        assert!(
            f.is_list_open(),
            "{kind:?}: leaving escaped query (home, end) without changing offset then typing 'd' must reopen"
        );
        assert_eq!(f.listbox_option_labels(), vec!["Ada"]);

        // 3. "x @a", escape, left and right inside the query, type 'd': still closed.
        f.set_text("");
        f.type_text("x @a");
        assert!(f.is_list_open());
        f.key("escape");
        assert!(!f.is_list_open());
        f.key("left");
        assert_eq!(f.caret_utf16(), "x @".len());
        f.key("right");
        assert_eq!(f.caret_utf16(), "x @a".len());
        f.type_text("d");
        assert_eq!(f.text(), "x @ad");
        assert!(
            !f.is_list_open(),
            "{kind:?}: moving left/right inside escaped query then typing 'd' must stay closed"
        );

        // Also check left/right strictly between query characters ("x @al").
        f.set_text("");
        f.type_text("x @al");
        assert!(f.is_list_open());
        f.key("escape");
        assert!(!f.is_list_open());
        f.key("left");
        assert_eq!(f.caret_utf16(), "x @a".len());
        f.key("right");
        assert_eq!(f.caret_utf16(), "x @al".len());
        f.type_text("a");
        assert_eq!(f.text(), "x @ala");
        assert!(
            !f.is_list_open(),
            "{kind:?}: moving left/right between characters of escaped query must stay closed"
        );
    }
}

// Point 6: With a Ready(vec![]) provider, typing '@', 'a', 'b' asks exactly three times.
#[gpui::test]
fn empty_ready_provider_is_asked_once_per_edit(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, queries, _) =
            RecordingProvider::new(&['@'], |_, _| CompletionResult::Ready(Vec::new()));
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        queries.borrow_mut().clear();
        f.type_text("@");
        f.type_text("a");
        f.type_text("b");

        assert!(!f.is_list_open());
        assert_eq!(
            queries.borrow().as_slice(),
            &[
                ('@', String::new()),
                ('@', "a".to_owned()),
                ('@', "ab".to_owned()),
            ],
            "{kind:?}: Ready(vec![]) provider must be asked exactly once per edit (3 times), got {:?}",
            queries.borrow()
        );
    }
}

// Point 7: Open the list and send enter right after the first frame (without settle_scheduled).
#[gpui::test]
fn keys_accept_on_first_frame_when_list_opens(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, _, accepted) = RecordingProvider::static_people();
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        // Prime keyboard modality before the single-frame sequence.
        f.key("right");
        f.confirmed.set(0);

        // Typing '@' updates state and draws exactly one frame (no simulate_next_frame).
        f.key_without_settle("@");
        assert!(
            f.list_bounds().is_some(),
            "{kind:?}: completion list must already be drawn on the first frame"
        );

        // Sending Enter on that very first frame must accept the item, not submit or add newline.
        f.key_without_settle("enter");
        assert_eq!(
            f.text(),
            "@ada ",
            "{kind:?}: enter on first frame of open list must insert the selected item (no newline/submit)"
        );
        assert_eq!(
            f.confirmed.get(),
            0,
            "{kind:?}: enter on first frame of open list must not confirm TextInput"
        );
        assert_eq!(
            accepted.borrow().as_slice(),
            &[("ada".to_owned(), "Ada".to_owned())]
        );
    }
}

// Point 7: Hide the list by scrolling the trigger out of view, then send down and enter right
// after the one frame that hides it (without settle_scheduled). No key is lost.
#[gpui::test]
fn keys_reach_field_on_first_frame_when_list_hides(cx: &mut TestAppContext) {
    // 1. TextArea internal scroll hides the trigger: down and enter right after the single frame
    // that hides it act on the field with no key lost.
    let lines = "line0\n\nline2\nline3\nline4\nline5\nline6\nline7\nline8\nline9";
    let open_and_hide_one_frame = |app: &mut TestAppContext| {
        let (provider, _, accepted) = RecordingProvider::static_people();
        let mut f = Fixture::open_custom(
            app,
            FieldKind::Area,
            size(px(640.), px(480.)),
            Placement::Top {
                width: 320.,
                left: 16.,
            },
            Some(provider),
            |input| input,
            |area| area.rows(3),
        );
        f.set_text(lines);
        let row1 = "line0\n".len();
        f.set_selected_utf16(row1..row1);
        f.type_text("@a");
        assert!(f.is_list_open(), "list open before scroll");

        let viewport_center = f.bounds("yard-text-area-viewport").center();
        // Scroll triggers exactly one draw via flush_effects; do not call settle_scheduled.
        f.visual.simulate_event(ScrollEvent {
            position: viewport_center,
            delta: ScrollDelta::Pixels(point(px(0.), px(-200.))),
            touch_phase: TouchPhase::Moved,
            ..ScrollEvent::default()
        });
        assert!(
            f.list_bounds().is_none(),
            "list must be hidden after the single frame that scrolls the trigger out of view"
        );
        (f, accepted)
    };

    {
        let mut app = cx.new_app();
        let (mut f, accepted) = open_and_hide_one_frame(&mut app);
        let text_before = f.text();
        f.key_without_settle("down");
        assert_eq!(f.text(), text_before);
        assert!(
            f.caret_utf16() >= "line0\n@a\n".len(),
            "TextArea: down right after the single hiding frame must move caret onto line2, got caret={}",
            f.caret_utf16()
        );
        assert!(accepted.borrow().is_empty());
    }

    {
        let mut app = cx.new_app();
        let (mut f, accepted) = open_and_hide_one_frame(&mut app);
        f.key_without_settle("enter");
        assert!(
            f.text().starts_with("line0\n@a\n\nline2"),
            "TextArea: enter right after the single hiding frame must insert a newline, got {:?}",
            f.text()
        );
        assert!(accepted.borrow().is_empty());
    }

    // 2. Both fields inside a scrolled parent: enter right after the single frame that hides
    // the list acts on the field with no key lost.
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, _, accepted) = RecordingProvider::static_people();
        let mut f = Fixture::open_custom(
            &mut app,
            kind,
            size(px(640.), px(480.)),
            Placement::ScrollParent {
                width: 300.,
                viewport_height: 220.,
                above: 80.,
                below: 400.,
            },
            Some(provider),
            |input| input,
            |area| area,
        );
        f.type_text("@a");
        assert!(f.is_list_open());
        let parent_bounds = f.bounds(SCROLL_PARENT_SELECTOR);
        let scroll_at = point(parent_bounds.right() - px(8.), parent_bounds.top() + px(8.));

        // Scroll parent out of view without settle_scheduled (single frame).
        f.visual.simulate_event(ScrollEvent {
            position: scroll_at,
            delta: ScrollDelta::Pixels(point(px(0.), px(-260.))),
            touch_phase: TouchPhase::Moved,
            ..ScrollEvent::default()
        });
        assert!(
            f.list_bounds().is_none(),
            "{kind:?}: list must be hidden on the single parent-scroll frame"
        );

        let confirmed_before = f.confirmed.get();
        f.key_without_settle("enter");
        match kind {
            FieldKind::Input => {
                assert_eq!(
                    f.confirmed.get(),
                    confirmed_before + 1,
                    "TextInput: enter right after single hiding frame must confirm"
                );
                assert_eq!(f.text(), "@a");
            }
            FieldKind::Area => {
                assert_eq!(
                    f.text(),
                    "@a\n",
                    "TextArea: enter right after single hiding frame must insert newline"
                );
            }
        }
        assert!(accepted.borrow().is_empty());
    }
}

// Point 9: Drawing the open list again with the same items (caret blink or cx.notify())
// does not shape/measure the labels again.
#[gpui::test]
fn redrawing_open_list_on_caret_blink_or_notify_reuses_width_cache(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let shaped: ShapedLog = Arc::new(Mutex::new(Vec::new()));
        let backend = Arc::new(text_system::TestTextSystem::RecordShaping(shaped.clone()));
        let mut app = TestAppContext::build_with_text_system(cx.dispatcher.clone(), None, backend);
        let labels: Vec<String> = (0..8).map(|i| format!("WidthCacheLabel-{i}")).collect();
        let details: Vec<String> = (0..8).map(|i| format!("WidthCacheDetail-{i}")).collect();
        let items: Vec<CompletionItem> = labels
            .iter()
            .zip(details.iter())
            .enumerate()
            .map(|(i, (label, detail))| {
                CompletionItem::new(format!("wc-{i}"), label.as_str()).detail(detail.as_str())
            })
            .collect();
        let provider: Rc<dyn CompletionProvider> = Rc::new(StaticCompletions::new('@', items));
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        shaped.lock().unwrap().clear();
        f.type_text("@");
        assert!(f.is_list_open());

        let initial_shaped = shaped.lock().unwrap().clone();
        assert!(
            labels
                .iter()
                .all(|label| initial_shaped.iter().any(|s| s == label)),
            "{kind:?}: initial open must shape completion labels; got {initial_shaped:?}"
        );
        assert!(
            details
                .iter()
                .all(|detail| initial_shaped.iter().any(|s| s == detail)),
            "{kind:?}: initial open must shape completion details; got {initial_shaped:?}"
        );

        // Advance past a caret blink (500 ms) and also trigger explicit cx.notify() redraws.
        shaped.lock().unwrap().clear();
        f.visual
            .executor()
            .advance_clock(Duration::from_millis(500));
        settle_scheduled(&mut f.visual);
        for _ in 0..3 {
            let field = f.field.clone();
            f.visual.update(|_, cx| field.notify(cx));
            settle_scheduled(&mut f.visual);
        }
        assert!(f.is_list_open());

        let reshapes: Vec<String> = shaped
            .lock()
            .unwrap()
            .iter()
            .filter(|s| {
                labels.iter().any(|label| label == *s) || details.iter().any(|detail| detail == *s)
            })
            .cloned()
            .collect();
        assert!(
            reshapes.is_empty(),
            "{kind:?}: redrawing open list on caret blink or cx.notify() must not re-shape completion labels/details: {reshapes:?}"
        );
    }
}

struct ShownTrackingProvider {
    shown: ShownLog,
}

impl CompletionProvider for ShownTrackingProvider {
    fn triggers(&self) -> &[char] {
        &['@']
    }

    fn complete(&self, _: &CompletionQuery, _: &mut App) -> CompletionResult {
        CompletionResult::Ready(vec![
            CompletionItem::new("ada", "Ada").insert("@ada"),
            CompletionItem::new("alan", "Alan").insert("@alan"),
        ])
    }

    fn shown(&self, items: Option<usize>, _: &mut App) {
        self.shown.borrow_mut().push(items);
    }
}

struct SharedFieldHost {
    root: FocusHandle,
    field: FieldEntity,
}

impl Render for SharedFieldHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .relative()
            .track_focus(&self.root)
            .p(px(16.))
            .child(div().w(px(240.)).child(self.field.render_element()))
            .child(
                div()
                    .absolute()
                    .top(px(16.))
                    .right(px(16.))
                    .debug_selector(|| POPOVER_TRIGGER_SELECTOR.into())
                    .child(Popover::new(
                        "window-close-probe-popover",
                        Button::new("open-window-close-probe", "Probe"),
                        |_, cx| cx.new(|cx| ProbePopoverCard(cx.focus_handle())),
                    )),
            )
            .child(yard_ui::render_menu_overlay(&self.root, window, cx))
    }
}

// Point 10: Closing the window while a list is open closes completion and leaves no surface.
#[gpui::test]
fn closing_window_while_list_open_leaves_no_surface(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        init_ui_and_keys(&mut app);
        let shown: ShownLog = Rc::default();
        let provider: Rc<dyn CompletionProvider> = Rc::new(ShownTrackingProvider {
            shown: shown.clone(),
        });

        let window1 = app.open_window(size(px(640.), px(480.)), move |window, cx| {
            let field = match kind {
                FieldKind::Input => FieldEntity::Input(cx.new(|cx| {
                    TextInput::new(window, cx)
                        .label("Window1")
                        .completions(provider.clone())
                })),
                FieldKind::Area => FieldEntity::Area(cx.new(|cx| {
                    TextArea::new(window, cx)
                        .label("Window1")
                        .rows(2)
                        .completions(provider.clone())
                })),
            };
            SharedFieldHost {
                root: cx.focus_handle(),
                field,
            }
        });
        let field = window1
            .read_with(&app, |host, _| host.field.clone())
            .unwrap();
        let mut visual1 = VisualTestContext::from_window(window1.into(), &app);
        visual1.update(|window, cx| {
            window.activate_window();
            field.focus_handle(cx).focus(window, cx);
        });
        settle_scheduled(&mut visual1);

        visual1.simulate_input("@");
        settle_scheduled(&mut visual1);
        let old_surface_point = visual1
            .debug_bounds(LIST_SELECTOR)
            .expect("list open before closing window")
            .center();
        assert_eq!(shown.borrow().last(), Some(&Some(2)));

        // Close window 1 while the completion list is open.
        visual1.update(|window, _| window.remove_window());
        drop(visual1);
        app.update(|_| {});

        assert_eq!(
            shown.borrow().last(),
            Some(&None),
            "{kind:?}: closing the window while a list is open must notify shown(None): {:?}",
            shown.borrow()
        );

        // Mount the same field in a new window: no completion list or stale surface remains.
        let field_for_window2 = field.clone();
        let window2 = app.open_window(size(px(640.), px(480.)), move |_, cx| SharedFieldHost {
            root: cx.focus_handle(),
            field: field_for_window2,
        });
        let mut visual2 = VisualTestContext::from_window(window2.into(), &app);
        visual2.update(|window, _| window.activate_window());
        settle_scheduled(&mut visual2);

        assert!(
            visual2.debug_bounds(LIST_SELECTOR).is_none(),
            "{kind:?}: no completion surface may remain after window close"
        );

        let trigger = visual2
            .debug_bounds(POPOVER_TRIGGER_SELECTOR)
            .expect("probe popover trigger");
        click_at(&mut visual2, trigger.center());
        assert!(visual2.debug_bounds(POPOVER_CARD_SELECTOR).is_some());
        click_at(&mut visual2, old_surface_point);
        assert!(
            visual2.debug_bounds(POPOVER_CARD_SELECTOR).is_none(),
            "{kind:?}: clicking old surface coordinates in new window must dismiss popover"
        );
    }
}

// Point 11: In a window where room on both sides is less than one row, the list is not drawn,
// publishes no accessibility nodes, and keys go to the field.
#[gpui::test]
fn tiny_window_with_less_than_one_row_hides_list_omits_a11y_and_routes_keys_to_field(
    cx: &mut TestAppContext,
) {
    for kind in FieldKind::BOTH {
        // Measure one normal completion row height at the default theme.
        let row_height = {
            let mut ref_app = cx.new_app();
            let (provider, _, _) = RecordingProvider::static_people();
            let mut reference = Fixture::open(&mut ref_app, kind, Some(provider));
            reference.type_text("@");
            reference
                .item_bounds(0)
                .expect("reference item 0 drawn")
                .size
                .height
        };
        assert!(row_height > px(16.));

        let tiny_height = px(60.);
        let mut app = cx.new_app();
        let (provider, _, accepted) = RecordingProvider::static_people();
        let mut f = Fixture::open_custom(
            &mut app,
            kind,
            size(px(640.), tiny_height),
            Placement::Top {
                width: 320.,
                left: 16.,
            },
            Some(provider),
            |input| input,
            |area| area.rows(1),
        );

        f.type_text("@a");
        let trig = f.trigger_bounds(0);
        let room_above = trig.top();
        let room_below = tiny_height - trig.bottom();
        assert!(
            room_above > px(0.) && room_above < row_height,
            "{kind:?}: sanity check room above ({room_above:?}) must be in (0, {row_height:?}); trig={trig:?}"
        );
        assert!(
            room_below > px(0.) && room_below < row_height,
            "{kind:?}: sanity check room below ({room_below:?}) must be in (0, {row_height:?}); trig={trig:?}"
        );

        // 1. List is not drawn.
        assert!(
            f.list_bounds().is_none(),
            "{kind:?}: list must not be drawn when both sides have less than one row (above={room_above:?}, below={room_below:?}, row={row_height:?})"
        );

        // 2. No accessibility nodes, active_descendant, controls, or expanded state.
        let update = f
            .visual
            .update(|window, cx| yard_ui::debug_production_a11y_snapshot(window, cx));
        let expected_role = match kind {
            FieldKind::Input => Role::TextInput,
            FieldKind::Area => Role::MultilineTextInput,
        };
        let (_, field_node) = update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == expected_role)
            .expect("field accessibility node present");
        assert_eq!(
            field_node.active_descendant(),
            None,
            "{kind:?}: tiny-room hidden list must not set active_descendant"
        );
        assert!(
            field_node.controls().is_empty(),
            "{kind:?}: tiny-room hidden list must not set controls"
        );
        assert_ne!(
            field_node.is_expanded(),
            Some(true),
            "{kind:?}: tiny-room hidden list must not mark field expanded"
        );
        assert!(
            !update
                .nodes
                .iter()
                .any(|(_, node)| matches!(node.role(), Role::ListBox | Role::ListBoxOption)),
            "{kind:?}: tiny-room hidden list must publish no ListBox or ListBoxOption nodes"
        );

        // 3. Keys go to the field instead of the unshown list.
        let confirmed_before = f.confirmed.get();
        f.key("enter");
        match kind {
            FieldKind::Input => {
                assert_eq!(
                    f.confirmed.get(),
                    confirmed_before + 1,
                    "TextInput: enter in tiny window must confirm field"
                );
                assert_eq!(f.text(), "@a");
            }
            FieldKind::Area => {
                assert_eq!(
                    f.text(),
                    "@a\n",
                    "TextArea: enter in tiny window must insert newline"
                );
                f.key("up");
                assert!(
                    f.caret_utf16() <= "@a".len(),
                    "TextArea: up in tiny window must move caret to line 0"
                );
                f.key("down");
                assert_eq!(
                    f.caret_utf16(),
                    "@a\n".len(),
                    "TextArea: down in tiny window must move caret to line 1"
                );
            }
        }
        assert!(
            accepted.borrow().is_empty(),
            "{kind:?}: tiny-room keys must never accept a completion item"
        );

        // Re-type "@a" (in case TextArea enter closed query) and verify escape & tab go to host.
        f.set_text("");
        f.type_text("@a");
        assert!(f.list_bounds().is_none());
        let escaped_before = f.escaped.get();
        f.key("escape");
        assert_eq!(
            f.escaped.get(),
            escaped_before + 1,
            "{kind:?}: escape in tiny window must reach host"
        );

        f.set_text("");
        f.type_text("@a");
        assert!(f.list_bounds().is_none());
        f.key("tab");
        let after = f.after.clone();
        assert!(
            f.visual.update(|window, _| after.is_focused(window)),
            "{kind:?}: tab in tiny window must move focus to next control"
        );
        assert!(accepted.borrow().is_empty());
    }
}

// ---------------------------------------------------------------------------
// Last review findings (#85 tests 4): Points 1, 3, 4, 5, and 6
// (Point 2 keeps the round-3 first-frame tests above unchanged.)
// ---------------------------------------------------------------------------

// Point 1: Rebinding through the keymap (both fields).
// Loads a user keymap binding `ctrl-y` to `text_completion::Accept` in
// `TextCompletion` and unbinding `enter` there via `["zed::Unbind", "text_completion::Accept"]`.
#[gpui::test]
fn user_keymap_rebinds_accept_and_unbinds_enter_in_text_completion_context(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().expect("tempdir for user keymap");
    let keymap_path = dir.path().join("keymap.json");
    std::fs::write(
        &keymap_path,
        r#"[
            {
                "context": "TextCompletion",
                "bindings": {
                    "ctrl-y": "text_completion::Accept",
                    "enter": ["zed::Unbind", "text_completion::Accept"]
                }
            }
        ]"#,
    )
    .expect("write user keymap");

    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, _, accepted) = RecordingProvider::static_people();
        let mut f = Fixture::open(&mut app, kind, Some(provider));
        let bound = f
            .visual
            .update(|_, cx| yard_keymap::load_user_keymap(cx, &keymap_path));
        assert_eq!(
            bound, 2,
            "{kind:?}: user keymap must bind both ctrl-y and the enter unbind"
        );

        // With the list open, ctrl-y inserts the selected item.
        f.type_text("@a");
        assert!(f.is_list_open(), "{kind:?}: list must open for \"@a\"");
        f.key("down");
        assert_eq!(
            f.selected_index(),
            Some(1),
            "{kind:?}: down must select the second item (Alan)"
        );
        f.confirmed.set(0);
        f.key("ctrl-y");
        assert_eq!(
            f.text(),
            "@alan ",
            "{kind:?}: rebound ctrl-y must insert the selected item"
        );
        assert!(
            !f.is_list_open(),
            "{kind:?}: accepting via ctrl-y must close the list"
        );
        assert_eq!(
            accepted.borrow().as_slice(),
            &[("alan".to_owned(), "Alan".to_owned())]
        );
        assert_eq!(
            f.confirmed.get(),
            0,
            "{kind:?}: ctrl-y acceptance must not emit Confirmed"
        );

        // With the list open, unbound enter acts as when the list is closed and does not insert.
        f.set_text("");
        accepted.borrow_mut().clear();
        f.confirmed.set(0);
        f.type_text("@a");
        assert!(f.is_list_open(), "{kind:?}: list must reopen for \"@a\"");
        f.key("enter");
        assert!(
            accepted.borrow().is_empty(),
            "{kind:?}: unbound enter must not accept a completion item: {:?}",
            accepted.borrow()
        );
        match kind {
            FieldKind::Input => {
                assert_eq!(
                    f.text(),
                    "@a",
                    "TextInput: unbound enter must not insert a completion item"
                );
                assert_eq!(
                    f.confirmed.get(),
                    1,
                    "TextInput: unbound enter must submit/confirm the field"
                );
            }
            FieldKind::Area => {
                assert_eq!(
                    f.text(),
                    "@a\n",
                    "TextArea: unbound enter must insert a newline instead of accepting"
                );
            }
        }
    }
}

// Point 3: Empty paste over the trailing space of "@a " is a no-op (GPUI's
// `ClipboardItem::text()` returns `None` for an empty string), so "@a " stays
// unchanged, the list stays closed, and the provider is not asked.
#[gpui::test]
fn empty_paste_over_trailing_space_leaves_list_closed_and_does_not_ask_provider(
    cx: &mut TestAppContext,
) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, queries, _) = RecordingProvider::static_people();
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        f.set_text("@a ");
        assert_eq!(f.text(), "@a ");
        f.set_selected_utf16(2..3);
        assert_eq!(f.selected_utf16(), 2..3);
        queries.borrow_mut().clear();

        f.paste("");

        assert_eq!(
            f.text(),
            "@a ",
            "{kind:?}: empty paste over trailing space must be a no-op and leave \"@a \" unchanged"
        );
        assert!(
            !f.is_list_open(),
            "{kind:?}: empty paste must leave the completion list closed"
        );
        assert!(
            queries.borrow().is_empty(),
            "{kind:?}: empty paste must not ask the provider: {:?}",
            queries.borrow()
        );
    }
}

// Point 4: A new trigger by IME after `escape` opens with query "ad" through `unmark_text`.
#[gpui::test]
fn ime_new_trigger_after_escape_reopens_via_unmark_text(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, queries, _) = RecordingProvider::static_people();
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        f.type_text("@a");
        assert!(f.is_list_open(), "{kind:?}: list must open for \"@a\"");
        f.key("escape");
        assert!(!f.is_list_open(), "{kind:?}: escape must close list");
        f.key(SELECT_ALL_KEY);
        queries.borrow_mut().clear();

        f.mark("@ad");
        assert_eq!(f.text(), "@ad");
        assert_eq!(f.marked_utf16(), Some(0..3));
        assert!(
            !f.is_list_open(),
            "{kind:?}: list must stay closed while composing \"@ad\""
        );
        assert!(
            queries.borrow().is_empty(),
            "{kind:?}: provider must not be asked while composing \"@ad\""
        );

        f.unmark();
        assert_eq!(f.text(), "@ad");
        assert_eq!(f.marked_utf16(), None);
        assert!(
            f.is_list_open(),
            "{kind:?}: committing replaced trigger \"@ad\" via unmark_text after escape must open list"
        );
        assert_eq!(
            queries.borrow().last(),
            Some(&('@', "ad".to_owned())),
            "{kind:?}: unmark_text must open with query \"ad\""
        );
        assert_eq!(f.listbox_option_labels(), vec!["Ada"]);
    }
}

// Point 4: A new trigger by IME after `escape` opens with query "ad" through an explicit
// marked-range `replace_text_in_range`.
#[gpui::test]
fn ime_new_trigger_after_escape_reopens_via_marked_range_replace(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, queries, _) = RecordingProvider::static_people();
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        f.type_text("@a");
        assert!(f.is_list_open(), "{kind:?}: list must open for \"@a\"");
        f.key("escape");
        assert!(!f.is_list_open(), "{kind:?}: escape must close list");
        f.key(SELECT_ALL_KEY);
        queries.borrow_mut().clear();

        f.mark("@ad");
        assert_eq!(f.text(), "@ad");
        let marked = f
            .marked_utf16()
            .expect("marked range present while composing \"@ad\"");
        assert_eq!(marked, 0..3);
        assert!(
            !f.is_list_open(),
            "{kind:?}: list must stay closed while composing \"@ad\""
        );
        assert!(
            queries.borrow().is_empty(),
            "{kind:?}: provider must not be asked while composing \"@ad\""
        );

        f.replace_in_range(marked, "@ad");
        assert_eq!(f.text(), "@ad");
        assert_eq!(f.marked_utf16(), None);
        assert!(
            f.is_list_open(),
            "{kind:?}: committing replaced trigger \"@ad\" via explicit marked-range replace_text_in_range after escape must open list"
        );
        assert_eq!(
            queries.borrow().last(),
            Some(&('@', "ad".to_owned())),
            "{kind:?}: explicit marked-range commit must open with query \"ad\""
        );
        assert_eq!(f.listbox_option_labels(), vec!["Ada"]);
    }
}

// Point 4: Composing only characters after an escaped trigger keeps the list closed across
// every IME commit path.
#[gpui::test]
fn ime_continuing_escaped_trigger_keeps_list_closed(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, queries, _) = RecordingProvider::static_people();
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        // 1. Committed via unmark_text.
        f.type_text("@a");
        assert!(f.is_list_open());
        f.key("escape");
        assert!(!f.is_list_open());
        queries.borrow_mut().clear();

        f.mark("d");
        assert_eq!(f.text(), "@ad");
        assert_eq!(f.marked_utf16(), Some(2..3));
        f.unmark();
        assert_eq!(f.text(), "@ad");
        assert!(
            !f.is_list_open(),
            "{kind:?}: composing and unmarking 'd' after escaped \"@a\" must keep list closed"
        );
        assert!(
            queries.borrow().is_empty(),
            "{kind:?}: continuing escaped \"@a\" via unmark_text must not ask provider: {:?}",
            queries.borrow()
        );

        // 2. Committed via explicit marked-range replace_text_in_range.
        f.set_text("");
        f.type_text("@a");
        assert!(f.is_list_open());
        f.key("escape");
        assert!(!f.is_list_open());
        queries.borrow_mut().clear();

        f.mark("d");
        assert_eq!(f.text(), "@ad");
        let marked = f
            .marked_utf16()
            .expect("marked range present while composing 'd'");
        assert_eq!(marked, 2..3);
        f.replace_in_range(marked, "d");
        assert_eq!(f.text(), "@ad");
        assert!(
            !f.is_list_open(),
            "{kind:?}: composing and committing 'd' via marked-range replace after escaped \"@a\" must keep list closed"
        );
        assert!(
            queries.borrow().is_empty(),
            "{kind:?}: continuing escaped \"@a\" via marked-range replace must not ask provider: {:?}",
            queries.borrow()
        );

        // 3. Committed via replace_text_in_range(None, "d").
        f.set_text("");
        f.type_text("@a");
        assert!(f.is_list_open());
        f.key("escape");
        assert!(!f.is_list_open());
        queries.borrow_mut().clear();

        f.mark("d");
        assert_eq!(f.text(), "@ad");
        f.commit("d");
        assert_eq!(f.text(), "@ad");
        assert!(
            !f.is_list_open(),
            "{kind:?}: composing and committing 'd' after escaped \"@a\" must keep list closed"
        );
        assert!(
            queries.borrow().is_empty(),
            "{kind:?}: continuing escaped \"@a\" via commit must not ask provider: {:?}",
            queries.borrow()
        );
    }
}

// Point 5: A visible trigger in a window high enough for the popup but narrower than the
// popup's minimum plus its margins draws no list, publishes no controls/expanded/active_descendant,
// and routes enter to the field.
#[gpui::test]
fn narrow_window_with_visible_trigger_hides_list_omits_a11y_and_routes_enter_to_field(
    cx: &mut TestAppContext,
) {
    for kind in FieldKind::BOTH {
        let narrow_width = px(14.);
        let mut app = cx.new_app();
        let (provider, _, accepted) = RecordingProvider::static_people();
        let mut f = Fixture::open_custom(
            &mut app,
            kind,
            size(narrow_width, px(480.)),
            Placement::Top {
                width: 40.,
                left: 0.,
            },
            Some(provider),
            |input| input,
            |area| area.rows(1),
        );

        let margin = f
            .visual
            .update(|window, cx| yard_ui::Space::S8.px(window, cx));
        assert!(
            narrow_width < margin * 2.,
            "{kind:?}: sanity check narrow_width ({narrow_width:?}) must be narrower than popup margins ({:?})",
            margin * 2.
        );

        f.type_text("@a");
        let trig = f.trigger_bounds(0);
        assert!(
            trig.left() >= px(0.) && trig.left() < narrow_width,
            "{kind:?}: sanity check trigger ({trig:?}) must be visible inside narrow window width {narrow_width:?}"
        );

        // 1. List is not drawn.
        assert!(
            f.list_bounds().is_none(),
            "{kind:?}: list must not be drawn when window ({narrow_width:?}) is too narrow for popup"
        );

        // 2. Field accessibility node has no controls, expanded, or active_descendant.
        let update = f
            .visual
            .update(|window, cx| yard_ui::debug_production_a11y_snapshot(window, cx));
        let expected_role = match kind {
            FieldKind::Input => Role::TextInput,
            FieldKind::Area => Role::MultilineTextInput,
        };
        let (_, field_node) = update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == expected_role)
            .expect("field accessibility node present");
        assert!(
            field_node.controls().is_empty(),
            "{kind:?}: narrow-window hidden list must not set controls: {:?}",
            field_node.controls()
        );
        assert_ne!(
            field_node.is_expanded(),
            Some(true),
            "{kind:?}: narrow-window hidden list must not mark field expanded"
        );
        assert_eq!(
            field_node.active_descendant(),
            None,
            "{kind:?}: narrow-window hidden list must not set active_descendant"
        );
        assert!(
            !update
                .nodes
                .iter()
                .any(|(_, node)| matches!(node.role(), Role::ListBox | Role::ListBoxOption)),
            "{kind:?}: narrow-window hidden list must publish no ListBox or ListBoxOption nodes"
        );

        // 3. Enter goes to the field instead of accepting a completion item.
        let confirmed_before = f.confirmed.get();
        f.key("enter");
        match kind {
            FieldKind::Input => {
                assert_eq!(
                    f.confirmed.get(),
                    confirmed_before + 1,
                    "TextInput: enter in narrow window must confirm the field"
                );
                assert_eq!(f.text(), "@a");
            }
            FieldKind::Area => {
                assert_eq!(
                    f.text(),
                    "@a\n",
                    "TextArea: enter in narrow window must insert a newline"
                );
            }
        }
        assert!(
            accepted.borrow().is_empty(),
            "{kind:?}: enter in narrow window must never accept a completion item"
        );
    }
}

struct TriggerCountingProvider {
    triggers_calls: CallCounter,
    complete_calls: CallCounter,
}

impl TriggerCountingProvider {
    fn new() -> TriggerCounterParts {
        let triggers_calls: CallCounter = Rc::new(Cell::new(0));
        let complete_calls: CallCounter = Rc::new(Cell::new(0));
        let provider = Rc::new(Self {
            triggers_calls: triggers_calls.clone(),
            complete_calls: complete_calls.clone(),
        });
        (provider, triggers_calls, complete_calls)
    }
}

impl CompletionProvider for TriggerCountingProvider {
    fn triggers(&self) -> &[char] {
        self.triggers_calls.set(self.triggers_calls.get() + 1);
        &['@']
    }

    fn complete(&self, _: &CompletionQuery, _: &mut App) -> CompletionResult {
        self.complete_calls.set(self.complete_calls.get() + 1);
        CompletionResult::Ready(vec![CompletionItem::new("ada", "Ada").insert("@ada")])
    }
}

// Point 6: One completion sync per edit (comparing `provider.triggers()` calls on a single
// 1-char edit against a single caret-move sync over the exact same 1-char prefix).
#[gpui::test]
fn single_edit_syncs_completion_only_once(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let (provider, triggers_calls, complete_calls) = TriggerCountingProvider::new();
        let mut f = Fixture::open(&mut app, kind, Some(provider));

        // 1. Plain 1-char prefix ("a"): baseline from one caret move vs one backspace edit.
        f.set_text("a ");
        triggers_calls.set(0);
        f.key("left");
        let per_sync_plain = triggers_calls.get();

        f.set_text("a ");
        triggers_calls.set(0);
        complete_calls.set(0);
        f.key("backspace");
        let edit_plain = triggers_calls.get();
        assert_eq!(f.text(), "a");
        assert_eq!(complete_calls.get(), 0);
        assert!(
            edit_plain <= per_sync_plain,
            "{kind:?}: single backspace to \"a\" synced more than once (triggers() called {edit_plain} times vs {per_sync_plain} for one caret-move sync)"
        );

        // 2. Trigger 1-char prefix ("@"): baseline from one caret move vs one backspace edit.
        f.set_text("@ ");
        triggers_calls.set(0);
        f.key("left");
        let per_sync_trigger = triggers_calls.get();

        f.set_text("@ ");
        triggers_calls.set(0);
        complete_calls.set(0);
        f.key("backspace");
        let edit_trigger = triggers_calls.get();
        assert_eq!(f.text(), "@");
        assert!(f.is_list_open());
        assert_eq!(complete_calls.get(), 1);
        assert!(
            edit_trigger <= per_sync_trigger,
            "{kind:?}: single backspace to \"@\" synced more than once (triggers() called {edit_trigger} times vs {per_sync_trigger} for one caret-move sync)"
        );

        // 3. Unmarking a 1-char composition ("a"): must also sync at most once.
        f.set_text("");
        f.mark("a");
        triggers_calls.set(0);
        complete_calls.set(0);
        f.unmark();
        let unmark_plain = triggers_calls.get();
        assert_eq!(f.text(), "a");
        assert_eq!(complete_calls.get(), 0);
        assert!(
            unmark_plain <= per_sync_plain,
            "{kind:?}: unmark_text on \"a\" synced more than once (triggers() called {unmark_plain} times vs {per_sync_plain} for one caret-move sync)"
        );
    }
}
