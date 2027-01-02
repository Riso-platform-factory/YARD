use gpui::{
    App, AppContext, Context, InteractiveElement, IntoElement, ParentElement, PromptLevel, Render,
    Styled, Task, WeakEntity, Window, div,
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
    time::Duration,
};
use tracing::Instrument as _;
use yard_shell::{CloseDecision, CloseIntent, CloseOutcome, Extension, NewWindow, Prompt};
use yard_ui::{
    ActionRow, Button, Card as TourCard, CardScroll, Headline, HeadlineSize, SectionHeader, Space,
    StatusLine, v_flex,
};

pub fn init(cx: &mut App, ext: &Extension) {
    let cards = Rc::new(RefCell::new(
        BTreeMap::<gpui::WindowId, WeakEntity<Card>>::new(),
    ));
    let guard_registered = Cell::new(false);

    let owner = ext.clone();
    crate::tour_page::register_with(
        cx,
        ext,
        "close_tour",
        "Close protection",
        "CLOSE_TOUR",
        &["on", "cancel", "slow"],
        move |_selected_case, _window, cx| {
            let ext = &owner;
            let case = _selected_case.to_owned();
            let save_delay = match case.as_str() {
                "on" => Some(Duration::from_secs(1)),
                "slow" => Some(Duration::from_secs(20)),
                "cancel" => None,
                _ => return None,
            };
            let _group = tracing::info_span!("close-tour-init", case).entered();
            if !guard_registered.replace(true) {
                let guard_cards = cards.clone();
                ext.on_close_request(cx, move |intent, _window, cx| {
                    let card = guard_cards
                        .borrow()
                        .get(&_window.window_handle().window_id())
                        .and_then(WeakEntity::upgrade);
                    let Some(card) = card.filter(|card| card.read(cx).active) else {
                        return CloseDecision::Allow;
                    };
                    let _group = guard_group(intent, _window).entered();
                    let Some(delay) = card.read(cx).save_delay else {
                        tracing::info!("always cancelling");
                        return CloseDecision::Cancel;
                    };
                    if card.read(cx).status != Status::Edited {
                        tracing::debug!("no edits");
                        return CloseDecision::Allow;
                    }
                    let card = card.downgrade();
                    tracing::debug!("asking to save changes");
                    CloseDecision::prompt(
                        Prompt::new(
                            PromptLevel::Warning,
                            "Save changes?",
                            &["Save", "Don't Save", "Cancel"],
                        ),
                        move |answer, _window, cx| match answer {
                            Some(0) => {
                                CloseOutcome::Wait(save_before_close(card, delay, _window, cx))
                            }
                            Some(1) => {
                                let _group = tracing::info_span!("close-tour-discard").entered();
                                tracing::debug!("allowed without saving");
                                CloseOutcome::Allow
                            }
                            _ => {
                                let _group = tracing::info_span!("close-tour-cancel").entered();
                                tracing::info!("cancelled");
                                CloseOutcome::Cancel
                            }
                        },
                    )
                });
            }
            let extension = ext.clone();
            let cards_on_open = cards.clone();
            let card = cx.new(|_| Card {
                extension: extension.clone(),
                status: Status::Ready,
                active: true,
                save_delay,
            });
            cards_on_open
                .borrow_mut()
                .insert(_window.window_handle().window_id(), card.downgrade());
            let view: gpui::AnyView = {
                cx.new(|_| CardScroll::new(card.clone()).with_title(|_| "Close protection".into()))
                    .into()
            };

            let closing = card.downgrade();
            let handle = _window.window_handle();
            Some(crate::tour_page::Content::holding_window(
                view,
                card,
                move |card, cx| {
                    card.active = false;
                    let closing = closing.clone();
                    let extension = card.extension.clone();
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, window, cx| {
                            let edited = closing.upgrade().is_some_and(|card| {
                                let card = card.read(cx);
                                card.active && card.status == Status::Edited
                            });
                            extension.set_window_edited(window, edited, cx);
                        });
                    });
                },
                |card, window, cx| {
                    card.active = true;
                    card.extension
                        .set_window_edited(window, card.status == Status::Edited, cx);
                },
            ))
        },
    );
}

fn guard_group(intent: CloseIntent, window: &Window) -> tracing::Span {
    tracing::info_span!(
        "close-tour-guard",
        intent = ?intent,
        window = window.window_handle().window_id().as_u64()
    )
}

fn save_before_close(
    card: WeakEntity<Card>,
    delay: Duration,
    window: &Window,
    cx: &App,
) -> Task<bool> {
    let group = tracing::info_span!("close-tour-save", delayed = true);
    window.spawn(cx, async move |cx| {
        async move {
            tracing::debug!("saving");
            cx.background_executor().timer(delay).await;
            cx.update(|window, cx| {
                card.update(cx, |card, cx| card.set_status(Status::Saved, window, cx))
                    .is_ok()
            })
            .unwrap_or(false)
        }
        .instrument(group)
        .await
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Ready,
    Edited,
    Saved,
}

struct Card {
    extension: Extension,
    status: Status,
    active: bool,
    save_delay: Option<Duration>,
}

impl Card {
    fn set_status(&mut self, status: Status, window: &mut Window, cx: &mut Context<Self>) {
        self.extension
            .set_window_edited(window, status == Status::Edited, cx);
        self.status = status;
        tracing::debug!(status = self.label());
        cx.notify();
    }

    fn label(&self) -> &'static str {
        match self.status {
            Status::Ready => "ready",
            Status::Edited => "edited",
            Status::Saved => "saved",
        }
    }
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!("rendering close tour card");
        let edit = cx.weak_entity();
        let save = edit.clone();
        TourCard::new()
            .debug_selector(|| "close-tour-card".into())
            .child(
                div()
                    .debug_selector(|| "close-tour-title".into())
                    .child(Headline::new("Close protection").size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "close-tour-group-0".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Edit and close")
                            .debug_selector("close-tour-group-0-heading"),
                    )
                    .child(
                        ActionRow::new()
                            .child(CardScroll::focus_target(
                                gpui::div()
                                    .flex()
                                    .self_start()
                                    .debug_selector(|| "edit".to_string())
                                    .child(Button::new("edit", "Edit").on_click(
                                        move |window, cx| {
                                            let _group =
                                                tracing::info_span!("close-tour-edit").entered();
                                            let _ = edit.update(cx, |card, cx| {
                                                card.set_status(Status::Edited, window, cx);
                                            });
                                        },
                                    ))
                                    .into_any_element(),
                            ))
                            .child(CardScroll::focus_target(
                                gpui::div()
                                    .flex()
                                    .self_start()
                                    .debug_selector(|| "save".to_string())
                                    .child(Button::new("save", "Save").on_click(
                                        move |window, cx| {
                                            let _group = tracing::info_span!(
                                                "close-tour-save",
                                                delayed = false
                                            )
                                            .entered();
                                            let _ = save.update(cx, |card, cx| {
                                                card.set_status(Status::Saved, window, cx);
                                            });
                                        },
                                    ))
                                    .into_any_element(),
                            ))
                            .child(CardScroll::focus_target(
                                gpui::div()
                                    .flex()
                                    .self_start()
                                    .debug_selector(|| "new-window".to_string())
                                    .child(Button::new("new-window", "New window").on_click(
                                        |window, cx| {
                                            let _group =
                                                tracing::info_span!("close-tour-new-window")
                                                    .entered();
                                            tracing::debug!("requesting a window");
                                            window.dispatch_action(Box::new(NewWindow), cx);
                                        },
                                    ))
                                    .into_any_element(),
                            )),
                    )
                    .child(
                        div()
                            .debug_selector(|| "close-tour-group-0-status".into())
                            .child(StatusLine::new(self.label())),
                    ),
            ))
    }
}
