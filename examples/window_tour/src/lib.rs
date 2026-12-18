//! The window tour extension, loaded as `window_tour` in `cargo run dev`.
//! Without `WINDOW_TOUR`, it contributes nothing.
//! `WINDOW_TOUR=title-bar cargo run dev`: a root card, `window_tour` in `left`, and `ping` in `right`.
//! `WINDOW_TOUR=status-bar cargo run dev`: a root card with a visibility button and status bar items.
//! `WINDOW_TOUR=status-items cargo run dev`: status bar items only, for use beside the layout tour.
//! `WINDOW_TOUR=toasts cargo run dev`: a root card with information, warning, and error toast buttons.
//! `WINDOW_TOUR=modal-layer cargo run dev`: a root card with buttons opening a modal and a dimmed modal.
//! `WINDOW_TOUR=prompts cargo run dev`: a root card with buttons asking one or two questions.

use gpui::{
    AnyElement, AnyView, App, AppContext, Bounds, Context, DismissEvent, Div, Entity, EventEmitter,
    FocusHandle, Focusable, InteractiveElement, IntoElement, ParentElement, Pixels, Render, Size,
    Styled, WeakEntity, Window, canvas, div,
};
use yard_shell::{Bar, Click, Item, Side};
use yard_ui::{
    Button, ButtonStyle, ElevationIndex, Label, Modal, ModalFooter, ModalHeader, ModalView,
    Section, Space, v_flex,
};

use yard_ui::{
    ActionRow, Card as TourCard, CardScroll, Headline, HeadlineSize, SectionHeader, StatusLine,
};

pub fn init(cx: &mut App, ext: &yard_shell::Extension) {
    ext.on_action(cx, |_: &Ping, _, _| tracing::info!("ping"));
    let owner = ext.clone();
    crate::tour_page::register_with(
        cx,
        ext,
        "window_tour",
        "Window",
        "WINDOW_TOUR",
        &[
            "title-bar",
            "status-bar",
            "status-items",
            "modal-layer",
            "toasts",
            "prompts",
        ],
        move |selected_case, _window, cx| {
            let ext = &owner;
            let mut view: Option<AnyView> = None;

            let case = selected_case.to_owned();
            if case.is_empty() {
                return None;
            }
            let _group = tracing::info_span!("window-tour", case).entered();
            match case.as_str() {
                "title-bar" | "status-bar" | "status-items" => {
                    let status = case != "title-bar";
                    let card_ext = ext.clone();
                    view = Some({
                        let node = "root";

                        let card = cx.new(|_| Card {
                            status,
                            modals: false,
                            toasts: false,
                            prompts: false,
                            ext: card_ext.clone(),
                            node: node.to_string(),
                            size: Size::default(),
                        });
                        CardRegion::wrap(card, cx)
                    });

                    let bar = if status { Bar::Status } else { Bar::Title };
                    ext.register_item(
                        cx,
                        Item::new("title").at(bar(Side::Left)).text("window_tour"),
                    );
                    ext.register_item(
                        cx,
                        Item::new("ping")
                            .at(bar(Side::Right))
                            .text("ping")
                            .on_click(Click::action(Ping)),
                    );
                    ext.set_item_hidden(cx, "title", false);
                    ext.set_item_hidden(cx, "ping", false);
                    cx.set_global(StatusItemsHidden(false));
                }
                "modal-layer" | "toasts" => {
                    let modals = case == "modal-layer";
                    let toasts = case == "toasts";
                    let card_ext = ext.clone();
                    view = Some({
                        let node = "root";

                        let card = cx.new(|_| Card {
                            status: false,
                            modals,
                            toasts,
                            prompts: false,
                            ext: card_ext.clone(),
                            node: node.to_string(),
                            size: Size::default(),
                        });
                        CardRegion::wrap(card, cx)
                    });
                }
                "prompts" => {
                    let card_ext = ext.clone();
                    view = Some({
                        let node = "root";

                        let card = cx.new(|_| Card {
                            status: false,
                            modals: false,
                            toasts: false,
                            prompts: true,
                            ext: card_ext.clone(),
                            node: node.to_string(),
                            size: Size::default(),
                        });
                        CardRegion::wrap(card, cx)
                    });
                }
                _ => log::warn!(
                    "unknown WINDOW_TOUR case {case:?}; known cases: title-bar, status-bar, status-items, modal-layer, toasts, prompts"
                ),
            }

            view.map(|view| {
                let bars = matches!(case.as_str(), "title-bar" | "status-bar" | "status-items");
                let closing = ext.clone();
                let opening = ext.clone();
                crate::tour_page::Content::kept(
                    view,
                    move |cx| {
                        if bars {
                            closing.set_item_hidden(cx, "title", true);
                            closing.set_item_hidden(cx, "ping", true);
                        }
                    },
                    move |cx| {
                        if bars {
                            let hidden = cx
                                .try_global::<StatusItemsHidden>()
                                .is_some_and(|items| items.0);
                            opening.set_item_hidden(cx, "title", hidden);
                            opening.set_item_hidden(cx, "ping", hidden);
                        }
                    },
                )
            })
        },
    );
}

gpui::actions!(window_tour, [Ping]);

/// Whether the status-bar case hid its two items, shared by every window.
struct StatusItemsHidden(bool);

impl gpui::Global for StatusItemsHidden {}

struct TourModal {
    focus: FocusHandle,
}

impl TourModal {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
        }
    }
}

impl EventEmitter<DismissEvent> for TourModal {}

impl Focusable for TourModal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ModalView for TourModal {}

impl Render for TourModal {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dismiss_header = cx.entity().downgrade();
        let dismiss_done = cx.entity().downgrade();
        Modal::new("window-tour-modal")
            .track_focus(&self.focus)
            .header(
                ModalHeader::new()
                    .headline("window_tour")
                    .on_dismiss(move |_, cx| {
                        let _ = dismiss_header.update(cx, |_, cx| {
                            tracing::info!("modal closed");
                            cx.emit(DismissEvent);
                        });
                    }),
            )
            .section(Section::new().child(Label::new("Modal opened from window_tour.")))
            .footer(
                ModalFooter::new().end_slot(
                    div().debug_selector(|| "MODAL-DONE".into()).child(
                        Button::new("done", "Done")
                            .style(ButtonStyle::Filled)
                            .layer(ElevationIndex::ModalSurface)
                            .on_click(move |_, cx| {
                                let _ = dismiss_done.update(cx, |_, cx| {
                                    tracing::info!("modal closed");
                                    cx.emit(DismissEvent);
                                });
                            }),
                    ),
                ),
            )
    }
}

struct DimmedTourModal {
    focus: FocusHandle,
}

impl DimmedTourModal {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
        }
    }
}

impl EventEmitter<DismissEvent> for DimmedTourModal {}

impl Focusable for DimmedTourModal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ModalView for DimmedTourModal {
    fn dims_background(&self) -> bool {
        true
    }
}

impl Render for DimmedTourModal {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dismiss_header = cx.entity().downgrade();
        let dismiss_done = cx.entity().downgrade();
        Modal::new("window-tour-dimmed-modal")
            .track_focus(&self.focus)
            .header(
                ModalHeader::new()
                    .headline("window_tour")
                    .on_dismiss(move |_, cx| {
                        let _ = dismiss_header.update(cx, |_, cx| {
                            tracing::info!("modal closed");
                            cx.emit(DismissEvent);
                        });
                    }),
            )
            .section(Section::new().child(Label::new("Dimmed modal opened from window_tour.")))
            .footer(
                ModalFooter::new().end_slot(
                    div().debug_selector(|| "MODAL-DONE".into()).child(
                        Button::new("done", "Done")
                            .style(ButtonStyle::Filled)
                            .layer(ElevationIndex::ModalSurface)
                            .on_click(move |_, cx| {
                                let _ = dismiss_done.update(cx, |_, cx| {
                                    tracing::info!("modal closed");
                                    cx.emit(DismissEvent);
                                });
                            }),
                    ),
                ),
            )
    }
}

fn log_answer(answer: Option<usize>) {
    match answer {
        Some(index) => tracing::info!(answer = index as u64, "answered"),
        None => tracing::info!("no answer"),
    }
}

struct Card {
    status: bool,
    modals: bool,
    toasts: bool,
    prompts: bool,
    ext: yard_shell::Extension,
    node: String,
    size: Size<Pixels>,
}

impl Card {
    fn prepaint(
        entity: WeakEntity<Self>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let changed = entity
            .update(cx, |card, _| {
                if card.size == bounds.size {
                    return false;
                }
                tracing::trace!(
                    node = %card.node,
                    width = %bounds.size.width,
                    height = %bounds.size.height,
                    "card size changed"
                );
                card.size = bounds.size;
                true
            })
            .unwrap_or(false);
        if changed {
            // Prepaint invalidations do not schedule a redraw in GPUI.
            window.on_next_frame(move |_, cx| {
                let _ = entity.update(cx, |_, cx| cx.notify());
            });
        }
    }
}

impl Render for Card {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let size = format!("{} × {}", self.size.width, self.size.height);
        tracing::trace!(node = %self.node, size = %size, "rendering card");
        let focused = yard_shell::node_focus_handle(cx, &self.node)
            .is_some_and(|handle| handle.is_focused(window));
        let mut actions = Vec::new();
        if self.status {
            let hidden = cx
                .try_global::<StatusItemsHidden>()
                .is_some_and(|items| items.0);
            let ext = self.ext.clone();
            actions.push(
                div()
                    .debug_selector(|| "STATUS-VISIBILITY".into())
                    .self_start()
                    .child(
                        Button::new(
                            "status-visibility",
                            if hidden {
                                "show status items"
                            } else {
                                "hide status items"
                            },
                        )
                        .on_click(move |_, cx| {
                            ext.set_item_hidden(cx, "title", !hidden);
                            ext.set_item_hidden(cx, "ping", !hidden);
                            // Every window's card reads the shared state.
                            cx.set_global(StatusItemsHidden(!hidden));
                            cx.refresh_windows();
                        }),
                    ),
            );
        }
        if self.toasts {
            for (label, kind, text) in [
                ("info", yard_ui::ToastKind::Info, "An information message."),
                ("warning", yard_ui::ToastKind::Warning, "A warning message."),
                ("error", yard_ui::ToastKind::Error, "An error message."),
            ] {
                let ext = self.ext.clone();
                actions.push(
                    div()
                        .debug_selector(move || format!("SHOW-TOAST-{label}"))
                        .self_start()
                        .child(Button::new(label, label).on_click(move |window, cx| {
                            let mut toast = yard_ui::Toast::new(kind, text);
                            if kind == yard_ui::ToastKind::Error {
                                toast =
                                    toast.action("Retry", |_, _| tracing::info!("retry clicked"));
                            }
                            ext.show_toast(toast, window, cx);
                        })),
                );
            }
        }
        if self.modals {
            let open_ext = self.ext.clone();
            let dimmed_ext = self.ext.clone();
            actions.extend([
                div()
                    .debug_selector(|| "OPEN-MODAL".into())
                    .self_start()
                    .child(
                        Button::new("open-modal", "open modal").on_click(move |window, cx| {
                            open_ext.toggle_modal(window, cx, |_, cx| TourModal::new(cx));
                        }),
                    ),
                div()
                    .debug_selector(|| "OPEN-DIMMED-MODAL".into())
                    .self_start()
                    .child(
                        Button::new("open-dimmed-modal", "open dimmed modal").on_click(
                            move |window, cx| {
                                dimmed_ext
                                    .toggle_modal(window, cx, |_, cx| DimmedTourModal::new(cx));
                            },
                        ),
                    ),
            ]);
        }
        if self.prompts {
            let ask_ext = self.ext.clone();
            let twice_ext = self.ext.clone();
            actions.extend([
                div()
                    .debug_selector(|| "ASK-PROMPT".into())
                    .self_start()
                    .child(Button::new("ask", "ask").on_click(move |window, cx| {
                        const ANSWERS: &[&str] = &["Save", "Don't Save", "Cancel"];
                        ask_ext.prompt(
                            yard_shell::Prompt::new(
                                gpui::PromptLevel::Warning,
                                "Save changes?",
                                ANSWERS,
                            )
                            .detail("Your changes will be lost if you don't save them."),
                            window,
                            cx,
                            |answer, _| log_answer(answer),
                        );
                    })),
                div()
                    .debug_selector(|| "ASK-TWICE".into())
                    .self_start()
                    .child(
                        Button::new("ask-twice", "ask twice").on_click(move |window, cx| {
                            const FIRST: &[&str] = &["OK"];
                            const SECOND: &[&str] = &["Yes", "No"];
                            twice_ext.prompt(
                                yard_shell::Prompt::new(
                                    gpui::PromptLevel::Info,
                                    "First question",
                                    FIRST,
                                ),
                                window,
                                cx,
                                |answer, _| log_answer(answer),
                            );
                            twice_ext.prompt(
                                yard_shell::Prompt::new(
                                    gpui::PromptLevel::Info,
                                    "Second question",
                                    SECOND,
                                ),
                                window,
                                cx,
                                |answer, _| log_answer(answer),
                            );
                        }),
                    ),
            ]);
        }
        self.render_content(actions, size, focused, cx)
    }
}

impl Card {
    fn render_content(
        &self,
        actions: Vec<Div>,
        size: String,
        focused: bool,
        cx: &App,
    ) -> AnyElement {
        let heading = if self.toasts {
            "Toast actions"
        } else if self.modals {
            "Modal launchers"
        } else if self.prompts {
            "Prompt actions"
        } else {
            "Window details"
        };
        TourCard::new()
            .debug_selector(|| "window-tour-card".into())
            .child(
                div()
                    .debug_selector(|| "window-tour-title".into())
                    .child(Headline::new("Window").size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "window-tour-group-0".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new(heading).debug_selector("window-tour-group-0-heading"),
                    )
                    .children((!actions.is_empty()).then(|| {
                        ActionRow::new().children(actions.into_iter().map(CardScroll::focus_target))
                    }))
                    .child(Label::new(self.node.clone()))
                    .child(
                        div()
                            .debug_selector(|| "window-tour-group-0-status".into())
                            .child(StatusLine::new(size)),
                    )
                    .children(focused.then(|| Label::new("focused"))),
            ))
            .into_any_element()
    }
}

struct CardRegion {
    node: String,
    card: WeakEntity<Card>,
    content: AnyView,
}

impl CardRegion {
    fn wrap(card: Entity<Card>, cx: &mut App) -> AnyView {
        let node = card.read(cx).node.clone();
        let weak = card.downgrade();
        let content = cx.new(|_| CardScroll::new(card)).into();
        cx.new(|_| Self {
            node,
            card: weak,
            content,
        })
        .into()
    }
}

impl Render for CardRegion {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let entity = self.card.clone();
        v_flex()
            .debug_selector(|| format!("CARD-{}", self.node))
            .relative()
            .size_full()
            .child(self.content.clone())
            .child(
                canvas(
                    move |bounds, window, cx| Card::prepaint(entity, bounds, window, cx),
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
    }
}

impl yard_shell::Titled for CardRegion {
    fn title(&self, _: &App) -> gpui::SharedString {
        "Window".into()
    }
}

#[path = "../../tour_page.rs"]
mod tour_page;
