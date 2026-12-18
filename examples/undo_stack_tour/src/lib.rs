//! Exercises undo history, Edit menu routing, and the saved state.
#![cfg(feature = "dev")]

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, accesskit::Role, div,
    rems,
};
use std::{convert::Infallible, mem::size_of};
use tracing::Instrument as _;
use yard_shell::{Extension, SaveResult, TrackedDocument, UndoSize, UndoStack, WindowOptions};
use yard_ui::{
    ActionRow, Button, Card, CardScroll, Headline, HeadlineSize, Label, ListItem, SectionHeader,
    Space, StatusLine, TextField, focus_ring, h_flex, v_flex,
};

const VARIABLE: &str = "UNDO_STACK_TOUR";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    List,
    Groups,
    Saved,
}

pub fn init(cx: &mut App, extension: &Extension) {
    for (locale, catalog) in [
        ("en", include_str!("../locales/en.json")),
        ("vi", include_str!("../locales/vi.json")),
    ] {
        extension
            .register_strings(cx, locale, catalog)
            .expect("valid undo stack tour catalog");
    }
    let owner = extension.clone();
    crate::tour_page::register_with(
        cx,
        extension,
        "undo_stack_tour",
        "Undo stack",
        "UNDO_STACK_TOUR",
        &["list", "groups", "saved"],
        move |_selected_case, _window, cx| {
            let extension = &owner;

            let value = std::ffi::OsString::from(_selected_case);
            let _group = tracing::info_span!("undo-stack-tour-init").entered();
            let case = match value.to_str() {
                Some("list") => Case::List,
                Some("groups") => Case::Groups,
                Some("saved") => Case::Saved,
                _ => {
                    log::warn!("Unknown {VARIABLE} case");
                    tracing::warn!("Unknown {VARIABLE} case");
                    return None;
                }
            };
            let owner = extension.clone();
            let card = cx.new(|cx| Tour::new(case, owner.clone(), _window, cx));
            let view: gpui::AnyView = {
                cx.new(|_| CardScroll::new(card.clone()).with_title(|_| "Undo stack".into()))
                    .into()
            };

            tracing::debug!("placed the tour card");
            Some(crate::tour_page::Content::holding_window(
                view,
                card,
                |tour, cx| {
                    tour.retrack = tour.document.is_some();
                    if let Some(document) = tour.document.take() {
                        document.remove(cx);
                    }
                },
                |tour, window, cx| {
                    if tour.retrack {
                        let view = cx.weak_entity();
                        let document = tour.owner.track_document(
                            window,
                            cx,
                            "Tour list document",
                            move |_, cx| {
                                Task::ready(
                                    view.update(cx, |tour, cx| tour.save(cx))
                                        .map_or(SaveResult::Cancelled, |()| SaveResult::Saved),
                                )
                            },
                        );
                        tour.stack.update(cx, |stack, cx| {
                            stack.track(document.clone());
                            stack.sync(cx);
                        });
                        tour.document = Some(document);
                        tour.retrack = false;
                    }
                },
            ))
        },
    );
}

#[derive(Clone, Default, PartialEq, Eq)]
struct ItemList {
    items: Vec<String>,
    selected: usize,
}

impl UndoSize for ItemList {
    fn undo_size(&self) -> usize {
        size_of::<Self>()
            + self.items.capacity() * size_of::<String>()
            + self.items.iter().map(String::capacity).sum::<usize>()
    }
}

#[derive(Clone, Copy)]
enum Edit {
    Add,
    AddTwo,
    Rename,
    Move,
    Delete,
}

impl Edit {
    fn label(self) -> &'static str {
        match self {
            Self::Add => "add_item",
            Self::AddTwo => "add_two_items",
            Self::Rename => "rename_item",
            Self::Move => "move_item",
            Self::Delete => "delete_item",
        }
    }

    fn apply(self, list: &mut ItemList, next_item: &mut usize) -> Result<(), Infallible> {
        match self {
            Self::Add | Self::AddTwo => {
                let count = if matches!(self, Self::AddTwo) { 2 } else { 1 };
                for _ in 0..count {
                    list.items.push(format!("New sample {}", *next_item));
                    *next_item += 1;
                }
            }
            Self::Rename => {
                if let Some(first) = list.items.first_mut() {
                    if let Some(original) = first.strip_prefix("Renamed ") {
                        *first = original.to_owned();
                    } else {
                        *first = format!("Renamed {first}");
                    }
                }
            }
            Self::Move => {
                let next = list.selected + 1;
                if next < list.items.len() {
                    list.items.swap(list.selected, next);
                    list.selected = next;
                }
            }
            Self::Delete => {
                list.items.pop();
                list.selected = list.selected.min(list.items.len().saturating_sub(1));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Action {
    Edit(Edit),
    Save,
    OpenWindow,
    Close,
}

#[derive(Clone, Copy)]
struct Control(&'static str, &'static str, &'static str, Action);

const ADD: Control = Control(
    "undo-stack-tour-add-item",
    "undo-stack-tour-add",
    "Add Item",
    Action::Edit(Edit::Add),
);
const MOVE: Control = Control(
    "undo-stack-tour-move-down",
    "undo-stack-tour-move-down",
    "Move Down",
    Action::Edit(Edit::Move),
);

impl Case {
    fn controls(self) -> &'static [Control] {
        match self {
            Self::List => &[
                ADD,
                Control(
                    "undo-stack-tour-rename-first",
                    "undo-stack-tour-rename-first",
                    "Rename First",
                    Action::Edit(Edit::Rename),
                ),
                MOVE,
                Control(
                    "undo-stack-tour-delete-last",
                    "undo-stack-tour-delete-last",
                    "Delete Last",
                    Action::Edit(Edit::Delete),
                ),
            ],
            Self::Groups => &[
                Control(
                    "undo-stack-tour-add-two",
                    "undo-stack-tour-add-two",
                    "Add Two Items",
                    Action::Edit(Edit::AddTwo),
                ),
                MOVE,
                ADD,
            ],
            Self::Saved => &[
                ADD,
                Control(
                    "undo-stack-tour-save",
                    "undo-stack-tour-save",
                    "Save",
                    Action::Save,
                ),
                Control(
                    "undo-stack-tour-open-second-window",
                    "undo-stack-tour-open-second-window",
                    "Open a Second Window",
                    Action::OpenWindow,
                ),
            ],
        }
    }
}

struct Tour {
    case: Case,
    owner: Extension,
    stack: Entity<UndoStack<ItemList>>,
    binding: Option<Subscription>,
    document: Option<TrackedDocument>,
    retrack: bool,
    saved_snapshot: ItemList,
    scope: FocusHandle,
    list_focus: FocusHandle,
    text_field: Option<Entity<TextField>>,
    next_item: usize,
}

impl Tour {
    fn new(case: Case, owner: Extension, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let _group = tracing::info_span!("undo-stack-tour-open-card").entered();
        let initial = ItemList {
            items: if case == Case::Groups {
                ["Apricot tree", "Blue spruce", "Copper beech", "Douglas fir"]
                    .map(str::to_owned)
                    .into()
            } else {
                Vec::new()
            },
            selected: 0,
        };
        let executor = cx.background_executor().clone();
        let start = executor.now();
        let stack =
            cx.new(|_| UndoStack::with_clock("tour", initial, move || executor.now() - start));
        cx.observe(&stack, |_, _, cx| cx.notify()).detach();

        let scope = cx.focus_handle();
        let binding = owner.bind_undo_target(window, cx, &scope, &stack);
        let document = (case == Case::Saved).then(|| {
            let view = cx.weak_entity();
            let document = owner.track_document(window, cx, "Tour list document", move |_, cx| {
                Task::ready(
                    view.update(cx, |tour, cx| tour.save(cx))
                        .map_or(SaveResult::Cancelled, |()| SaveResult::Saved),
                )
            });
            stack.update(cx, |stack, cx| {
                stack.track(document.clone());
                stack.sync(cx);
            });
            document
        });
        let text_field = (case == Case::List)
            .then(|| cx.new(|cx| TextField::new(window, cx).label("Scratch text")));
        Self {
            case,
            owner,
            stack,
            binding: Some(binding),
            document,
            retrack: false,
            saved_snapshot: ItemList::default(),
            scope,
            list_focus: cx.focus_handle().tab_stop(true),
            text_field,
            next_item: 1,
        }
    }

    fn activate(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            Action::Edit(edit) => {
                // A pointer activation can leave focus where it was before the click.
                if !self.scope.contains_focused(window, cx)
                    || self
                        .text_field
                        .as_ref()
                        .is_some_and(|field| field.read(cx).focus_handle(cx).is_focused(window))
                {
                    window.focus(&self.list_focus, cx);
                }
                self.edit(edit, cx);
            }
            Action::Save => self.save(cx),
            Action::OpenWindow => self.open_window(cx),
            Action::Close => {
                let _group = tracing::info_span!("undo-stack-tour-close-card").entered();
                self.binding.take();
                if let Some(document) = self.document.take() {
                    document.remove(cx);
                }
                cx.notify();
            }
        }
    }

    fn edit(&mut self, edit: Edit, cx: &mut Context<Self>) {
        let _group = tracing::info_span!("undo-stack-tour-edit").entered();
        self.stack.update(cx, |stack, cx| {
            let apply = |draft: &mut ItemList| edit.apply(draft, &mut self.next_item);
            let result = if self.case == Case::Groups && matches!(edit, Edit::Move) {
                stack.edit_keyed(edit.label(), 0, apply)
            } else {
                stack.edit(edit.label(), apply)
            };
            let Ok(outcome) = result;
            tracing::debug!(?outcome);
            stack.sync(cx);
            cx.notify();
        });
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let _group = tracing::info_span!("undo-stack-tour-save").entered();
        self.stack.update(cx, |stack, cx| {
            let token = stack.begin_save();
            self.saved_snapshot.clone_from(stack.state());
            stack.saved(token);
            stack.sync(cx);
            cx.notify();
        });
        tracing::debug!("saved the current revision in memory");
    }

    fn open_window(&self, cx: &mut Context<Self>) {
        let group = tracing::info_span!("undo-stack-tour-open-window");
        let _entered = group.clone().entered();
        let Ok(open) = self.owner.open_window(cx, WindowOptions::default()) else {
            log::error!("Could not request a tour window");
            tracing::error!("Could not request a tour window");
            return;
        };
        let wait = async move {
            if open.await.is_ok() {
                tracing::debug!("opened a tour window");
            } else {
                log::error!("Could not open a tour window");
                tracing::error!("Could not open a tour window");
            }
        }
        .instrument(group);
        cx.spawn(async move |_, _| wait.await).detach();
    }

    fn control(Control(selector, id, label, action): Control, cx: &Context<Self>) -> AnyElement {
        let view = cx.weak_entity();
        CardScroll::focus_target(div().debug_selector(move || selector.into()).child(
            Button::new(id, label).on_click(move |window, cx| {
                let _ = view.update(cx, |tour, cx| tour.activate(action, window, cx));
            }),
        ))
        .into_any_element()
    }

    fn list(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let model = self.stack.read(cx).state();
        let list = v_flex()
            .id("undo-stack-tour-list")
            .debug_selector(|| "undo-stack-tour-list".into())
            .role(Role::List)
            .aria_label("Items")
            .relative()
            .track_focus(&self.list_focus)
            .min_h(Space::S24.rems(cx))
            .children(model.items.iter().enumerate().map(|(index, name)| {
                ListItem::new(("undo-stack-tour-row", index))
                    .aria_role(Role::ListItem)
                    .aria_label(name.clone())
                    .aria_selected(index == model.selected)
                    .child(Label::new(name.clone()))
            }));
        CardScroll::focus_target(if self.list_focus.is_focused(window) {
            list.child(focus_ring(cx))
        } else {
            list
        })
    }
}

impl Render for Tour {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.binding.is_none() {
            return div().into_any_element();
        }
        let stack = self.stack.read(cx);
        let (heading, status): (&str, SharedString) = match self.case {
            Case::List => (
                "List and text history",
                format!("{} items", stack.state().items.len()).into(),
            ),
            Case::Groups => (
                "Grouped edits",
                format!("{} undo steps", stack.undo_len()).into(),
            ),
            Case::Saved if stack.is_saved() => ("Saved state", "Saved".into()),
            Case::Saved => ("Saved state", "Unsaved".into()),
        };
        let actions = ActionRow::new()
            .children(
                self.case
                    .controls()
                    .iter()
                    .map(|&control| Self::control(control, cx)),
            )
            .child(Self::control(
                Control(
                    "undo-stack-tour-close-card",
                    "undo-stack-tour-close-card",
                    "Close the card",
                    Action::Close,
                ),
                cx,
            ));
        let editors = h_flex()
            .items_start()
            .flex_wrap()
            .gap(Space::S8.rems(cx))
            .child(div().w(rems(12.)).max_w_full().child(self.list(window, cx)))
            .children(self.text_field.iter().map(|field| {
                CardScroll::focus_target(
                    div()
                        .debug_selector(|| "undo-stack-tour-text-field".into())
                        .w(rems(12.))
                        .max_w_full()
                        .child(field.clone()),
                )
            }));
        let group = v_flex()
            .debug_selector(|| "undo-stack-tour-group-0".into())
            .gap(Space::S8.rems(cx))
            .child(SectionHeader::new(heading).debug_selector("undo-stack-tour-group-0-heading"))
            .child(actions)
            .child(editors)
            .child(
                div()
                    .debug_selector(|| "undo-stack-tour-group-0-status".into())
                    .child(StatusLine::new(status)),
            );
        Card::new()
            .id("undo-stack-tour-card")
            .debug_selector(|| "undo-stack-tour-card".into())
            .child(
                div()
                    .debug_selector(|| "undo-stack-tour-title".into())
                    .child(Headline::new("Undo stack").size(HeadlineSize::Small)),
            )
            .child(
                div()
                    .id("undo-stack-tour-scope")
                    .track_focus(&self.scope)
                    .child(CardScroll::reveal_group(group)),
            )
            .into_any_element()
    }
}

#[path = "../../tour_page.rs"]
mod tour_page;
