//! A chat composer with people and delayed thread suggestions.
use gpui::{prelude::*, *};
use std::{rc::Rc, time::Duration};
use yard_shell::Extension;
use yard_ui::{
    ActionRow, Button, Card, CardScroll, CompletionItem, CompletionProvider, CompletionQuery,
    CompletionResult, Headline, HeadlineSize, IconName, Modal, ModalHeader, ModalView, Section,
    SectionHeader, Space, StaticCompletions, StatusLine, TextArea, TextField, TextInput, v_flex,
};

struct Suggestions {
    card: WeakEntity<CompleteCard>,
    triggers: Vec<char>,
}
impl CompletionProvider for Suggestions {
    fn triggers(&self) -> &[char] {
        &self.triggers
    }
    fn complete(&self, query: &CompletionQuery, cx: &mut App) -> CompletionResult {
        let items = if query.trigger == '@' {
            [
                ("Ada", "Mathematician"),
                ("Alan", "Researcher"),
                ("Grace", "Compiler pioneer"),
                ("Linus", "Engineer"),
                ("Margaret", "Software engineer"),
                ("Barbara", "Computer scientist"),
                ("Ken", "Systems programmer"),
            ]
            .into_iter()
            .map(|(name, role)| {
                CompletionItem::new(format!("@{}", name.to_lowercase()), name)
                    .detail(role)
                    .icon(IconName::AtSign)
                    .insert(format!("@{}", name.to_lowercase()))
            })
            .collect()
        } else {
            ["release-notes", "login-bug", "design-review", "onboarding"]
                .into_iter()
                .map(|name| {
                    CompletionItem::new(format!("#{name}"), name)
                        .detail("Thread")
                        .icon(IconName::Hash)
                })
                .collect()
        };
        let CompletionResult::Ready(items) =
            StaticCompletions::new(query.trigger, items).complete(query, cx)
        else {
            unreachable!()
        };
        if query.trigger == '#' {
            let executor = cx.background_executor().clone();
            CompletionResult::Pending(executor.clone().spawn(async move {
                executor.timer(Duration::from_millis(300)).await;
                items
            }))
        } else {
            CompletionResult::Ready(items)
        }
    }
    fn accepted(&self, item: &CompletionItem, cx: &mut App) {
        let _ = self.card.update(cx, |card, cx| {
            card.accepted = Some(item.id.to_string());
            cx.notify();
        });
    }
    fn shown(&self, items: Option<usize>, cx: &mut App) {
        let _ = self.card.update(cx, |card, cx| {
            card.items = items;
            cx.notify();
        });
    }
}

pub(crate) struct CompleteCard {
    message: Entity<TextArea>,
    search: Entity<TextInput>,
    ext: Extension,
    accepted: Option<String>,
    items: Option<usize>,
}
impl CompleteCard {
    pub(crate) fn new(ext: Extension, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let provider = Rc::new(Suggestions {
            card: cx.weak_entity(),
            triggers: vec!['@', '#'],
        });
        let search_provider = Rc::new(Suggestions {
            card: cx.weak_entity(),
            triggers: vec!['#'],
        });
        let message = cx.new(|cx| {
            TextArea::new(window, cx)
                .label("Message")
                .auto_height(1, Some(6))
                .completions(provider)
        });
        let search = cx.new(|cx| {
            TextInput::new(window, cx)
                .label("Search")
                .completions(search_provider)
        });
        Self {
            message,
            search,
            ext,
            accepted: None,
            items: None,
        }
    }
}
impl Render for CompleteCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = format!(
            "{}{}",
            self.accepted
                .as_ref()
                .map_or(String::new(), |id| format!("Accepted: {id}; ")),
            self.items.map_or("closed".to_owned(), |n| format!(
                "{n} item{}",
                if n == 1 { "" } else { "s" }
            ))
        );
        let ext = self.ext.clone();
        let card = cx.weak_entity();
        Card::new()
            .debug_selector(|| "text-area-tour-card".into())
            .child(
                div()
                    .debug_selector(|| "text-area-tour-title".into())
                    .child(Headline::new("Text area").size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "text-area-tour-group-0".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Message")
                            .debug_selector("text-area-tour-group-0-heading"),
                    )
                    .child(CardScroll::focus_target(
                        div()
                            .debug_selector(|| "text-area-tour-complete-message-frame".into())
                            .child(
                                TextField::frame(
                                    self.message.focus_handle(cx).is_focused(window),
                                    cx,
                                )
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        this.message.focus_handle(cx).focus(window, cx);
                                    }),
                                )
                                .child(self.message.clone()),
                            ),
                    ))
                    .child(
                        div()
                            .debug_selector(|| "text-area-tour-group-0-status".into())
                            .child(StatusLine::new(status)),
                    ),
            ))
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "text-area-tour-group-1".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Search")
                            .debug_selector("text-area-tour-group-1-heading"),
                    )
                    .child(CardScroll::focus_target(
                        div()
                            .debug_selector(|| "text-area-tour-complete-search-frame".into())
                            .child(
                                TextField::frame(
                                    self.search.focus_handle(cx).is_focused(window),
                                    cx,
                                )
                                .debug_selector(|| "text-field-box".into())
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        this.search.focus_handle(cx).focus(window, cx);
                                    }),
                                )
                                .child(self.search.clone()),
                            ),
                    )),
            ))
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "text-area-tour-group-2".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("In a dialog")
                            .debug_selector("text-area-tour-group-2-heading"),
                    )
                    .child(
                        ActionRow::new().child(
                            div()
                                .debug_selector(|| "text-area-tour-complete-open-dialog".into())
                                .child(CardScroll::focus_target(
                                    Button::new("completion-dialog", "In a dialog").on_click(
                                        move |window, cx| {
                                            let card = card.clone();
                                            ext.toggle_modal(window, cx, move |window, cx| {
                                                let input = cx.new(|cx| {
                                                    TextInput::new(window, cx)
                                                        .label("Person")
                                                        .completions(Rc::new(Suggestions {
                                                            card,
                                                            triggers: vec!['@'],
                                                        }))
                                                });
                                                CompletionDialog { input }
                                            });
                                        },
                                    ),
                                )),
                        ),
                    ),
            ))
    }
}

struct CompletionDialog {
    input: Entity<TextInput>,
}
impl EventEmitter<DismissEvent> for CompletionDialog {}
impl ModalView for CompletionDialog {}
impl Focusable for CompletionDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}
impl Render for CompletionDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dismiss = cx.weak_entity();
        let input = self.input.clone();
        div()
            .debug_selector(|| "text-area-tour-complete-dialog".into())
            .child(
                Modal::new("completion-dialog")
                    .header(ModalHeader::new().headline("Mention a person").on_dismiss(
                        move |_, cx| {
                            let _ = dismiss.update(cx, |_, cx| cx.emit(DismissEvent));
                        },
                    ))
                    .section(
                        Section::new().child(
                            div()
                                .debug_selector(|| {
                                    "text-area-tour-complete-dialog-input-frame".into()
                                })
                                .child(
                                    TextField::frame(
                                        self.input.focus_handle(cx).is_focused(window),
                                        cx,
                                    )
                                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                        input.focus_handle(cx).focus(window, cx)
                                    })
                                    .child(self.input.clone()),
                                ),
                        ),
                    ),
            )
    }
}
