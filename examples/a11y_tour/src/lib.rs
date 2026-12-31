#![cfg(feature = "dev")]

use gpui::{
    App, AppContext, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, Render, Role, Styled, Window, div,
};
use std::path::{Path, PathBuf};
use yard_product::Product;
use yard_shell::{Bar, Extension, Item, Side};
use yard_ui::{
    ActionRow, Button, Card as TourCard, CardScroll, Headline, HeadlineSize, IconButton, IconName,
    Label, List, ListItem, Modal, ModalFooter, ModalHeader, ModalView, Section, SectionHeader,
    Space, Tab, TabBar, TextField, Toast, ToastKind, Tooltip, v_flex,
};

pub fn init(cx: &mut App, extension: &Extension, product: Product) {
    let owner = extension.clone();
    crate::tour_page::register(
        cx,
        extension,
        "a11y_tour",
        "Accessibility",
        "A11Y_TOUR",
        &["1"],
        move |_selected_case, _window, cx| {
            let extension = &owner;

            let _group = tracing::info_span!("a11y-tour-init").entered();
            let dump_path = yard_paths::Paths::from_env(&product)
                .logs_dir()
                .join("a11y-tree.json");
            let extension_for_card = extension.clone();
            let view: gpui::AnyView = {
                let card = cx.new(|cx| Card {
                    extension: extension_for_card.clone(),
                    dump_path: dump_path.clone(),
                    input: cx.new(|cx| {
                        let field = TextField::new(_window, cx).placeholder("Your name");
                        field
                            .input()
                            .update(cx, |input, cx| input.set_label("Name", cx));
                        field
                    }),
                    tab: 0,
                    details_open: true,
                    row: 0,
                });
                cx.new(|_| CardScroll::new(card).with_title(|_| "Accessibility".into()))
                    .into()
            };

            tracing::debug!("placed the accessibility tour card");
            extension.set_page_bars(
                _window,
                cx,
                "tour:a11y_tour",
                yard_shell::PageBars::new().status_bar(vec![
                    Item::new("a11y-tour-status")
                        .at(Bar::Status(Side::Left))
                        .text("Accessibility tour"),
                ]),
            );
            tracing::debug!("registered the accessibility tour status");
            Some(view)
        },
    );
}

struct Card {
    extension: Extension,
    dump_path: PathBuf,
    input: Entity<TextField>,
    tab: usize,
    details_open: bool,
    row: usize,
}

const ROWS: [&str; 3] = ["First choice", "Second choice", "Third choice"];

impl Render for Card {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = ["Overview", "Details"]
            .into_iter()
            .enumerate()
            .take(if self.details_open { 2 } else { 1 })
            .map(|(index, label)| {
                let view = cx.weak_entity();
                let close = view.clone();
                let tab = Tab::new(("tour-tab", index), label)
                    .selected(index == self.tab)
                    .on_click(move |_, cx| {
                        let _ = view.update(cx, |card, cx| {
                            card.tab = index;
                            cx.notify();
                        });
                    });
                if index == 1 {
                    tab.on_close(move |_, cx| {
                        let _ = close.update(cx, |card, cx| {
                            card.tab = 0;
                            card.details_open = false;
                            cx.notify();
                        });
                    })
                } else {
                    tab
                }
            })
            .collect();

        let rows = ROWS.into_iter().enumerate().map(|(index, label)| {
            let view = cx.weak_entity();
            ListItem::new(("tour-choice", index))
                .aria_role(Role::ListBoxOption)
                .aria_label(label)
                .aria_selected(index == self.row)
                .on_click(move |_, cx| {
                    let _ = view.update(cx, |card, cx| {
                        card.row = index;
                        cx.notify();
                    });
                })
                .child(Label::new(label))
        });

        let view = cx.weak_entity();
        let select_next = gpui::div()
            .flex()
            .self_start()
            .debug_selector(|| "next-choice".to_string())
            .child(
                Button::new("next-choice", "Select next choice").on_click(move |_, cx| {
                    let _ = view.update(cx, |card, cx| {
                        card.row = (card.row + 1) % ROWS.len();
                        cx.notify();
                    });
                }),
            )
            .into_any_element();
        let view = cx.weak_entity();
        let refresh = gpui::div()
            .flex()
            .self_start()
            .debug_selector(|| "refresh".to_string())
            .child(
                IconButton::new("refresh", IconName::GenericRestore)
                    .aria_label("Refresh")
                    .tooltip(Tooltip::text("Refresh"))
                    .on_click(move |_, cx| {
                        let _ = view.update(cx, |card, cx| {
                            card.tab = 0;
                            card.details_open = true;
                            card.row = 0;
                            cx.notify();
                        });
                    }),
            )
            .into_any_element();

        let extension = self.extension.clone();
        let dump_path = self.dump_path.clone();
        let about = gpui::div()
            .flex()
            .self_start()
            .debug_selector(|| "open-about".to_string())
            .child(
                Button::new("open-about", "Open About").on_click(move |window, cx| {
                    let dump_path = dump_path.clone();
                    extension.toggle_modal(window, cx, move |_, cx| About {
                        focus: cx.focus_handle(),
                        dump_path,
                    });
                }),
            )
            .into_any_element();
        let toast_buttons = [
            (
                "info-toast",
                "Show info toast",
                ToastKind::Info,
                "Information from the tour",
            ),
            (
                "error-toast",
                "Show error toast",
                ToastKind::Error,
                "Error from the tour",
            ),
        ]
        .map(|(id, label, kind, text)| {
            let extension = self.extension.clone();
            gpui::div()
                .flex()
                .self_start()
                .debug_selector(|| id.to_string())
                .child(Button::new(id, label).on_click(move |window, cx| {
                    extension.show_toast(Toast::new(kind, text), window, cx);
                }))
                .into_any_element()
        });

        TourCard::new()
            .debug_selector(|| "a11y-tour-card".into())
            .child(
                div()
                    .debug_selector(|| "a11y-tour-title".into())
                    .child(Headline::new("Accessibility").size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "a11y-tour-group-0".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Selection and input")
                            .debug_selector("a11y-tour-group-0-heading"),
                    )
                    .child(
                        ActionRow::new()
                            .child(CardScroll::focus_target(select_next))
                            .child(CardScroll::focus_target(refresh)),
                    )
                    .child(CardScroll::focus_target(self.input.clone()))
                    .child(CardScroll::focus_target(
                        TabBar::new("tour-tabs").tabs(tabs),
                    ))
                    .child(
                        List::new()
                            .id("tour-choices")
                            .children(rows.map(CardScroll::focus_target)),
                    ),
            ))
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "a11y-tour-group-1".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Dialogs and notifications")
                            .debug_selector("a11y-tour-group-1-heading"),
                    )
                    .child(
                        ActionRow::new()
                            .child(CardScroll::focus_target(about))
                            .children(toast_buttons.map(CardScroll::focus_target)),
                    ),
            ))
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "a11y-tour-group-2".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Diagnostics")
                            .debug_selector("a11y-tour-group-2-heading"),
                    )
                    .child(ActionRow::new().child(CardScroll::focus_target(dump_button(
                        self.dump_path.clone(),
                    )))),
            ))
    }
}

struct About {
    focus: FocusHandle,
    dump_path: PathBuf,
}

impl EventEmitter<DismissEvent> for About {}
impl ModalView for About {}

impl Focusable for About {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for About {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.weak_entity();
        Modal::new("a11y-tour-about")
            .track_focus(&self.focus)
            .header(
                ModalHeader::new()
                    .headline("About")
                    .on_dismiss(move |_, cx| {
                        let _ = view.update(cx, |_, cx| cx.emit(DismissEvent));
                    }),
            )
            .section(Section::new().child(Label::new("Accessibility tour")))
            .footer(ModalFooter::new().end_slot(dump_button(self.dump_path.clone())))
    }
}

fn dump_button(path: PathBuf) -> gpui::AnyElement {
    gpui::div()
        .flex()
        .self_start()
        .debug_selector(|| "dump-tree".to_string())
        .child(
            Button::new("dump-tree", "Dump tree")
                .on_click(move |window, _| dump_tree(window, &path)),
        )
        .into_any_element()
}

fn dump_tree(window: &Window, path: &Path) {
    let _group = tracing::info_span!("a11y-tour-dump").entered();
    let tree = window
        .is_a11y_active()
        .then(|| window.debug_a11y_tree_json())
        .flatten();
    let Some(tree) = tree else {
        tracing::info!(reason = "no assistive technology is active", "refused");
        return;
    };
    match yard_paths::write_atomic(path, tree.as_bytes()) {
        Ok(()) => tracing::debug!(path = %path.display(), "wrote tree"),
        Err(error) => tracing::error!(path = %path.display(), %error, "could not write tree"),
    }
}

#[path = "../../tour_page.rs"]
mod tour_page;
