#![cfg(feature = "dev")]

use gpui::{
    App, AppContext, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, div,
};
use yard_shell::Extension;
use yard_ui::{
    ActionRow, Button, Card, CardScroll, ContextMenuExt, Headline, HeadlineSize, Label, Menu,
    MenuButton, Popover, SectionHeader, Space, StatusLine, TextArea, TextField, TextInput, v_flex,
};

gpui::actions!(context_menu_tour, [Rename]);

pub fn init(cx: &mut App, extension: &Extension) {
    let owner = extension.clone();
    crate::tour_page::register(
        cx,
        extension,
        "context_menu_tour",
        "Context menu",
        "CONTEXT_MENU_TOUR",
        &["1"],
        move |_selected_case, _window, cx| {
            let _extension = &owner;

            let _group = tracing::info_span!("context-menu-tour-init").entered();
            let view: gpui::AnyView = {
                let card = cx.new(|cx| Tour {
                    focus: cx.focus_handle().tab_stop(true),
                    last: "No menu event".into(),
                    by_date: false,
                    columns: [true; 3],
                    field: cx.new(|cx| TextField::new(_window, cx).placeholder("Single-line text")),
                    area: cx.new(|cx| TextArea::new(_window, cx).placeholder("Multi-line text")),
                });
                cx.new(|_| CardScroll::new(card).with_title(|_| "Context menu".into()))
                    .into()
            };

            tracing::debug!("placed the context menu tour card");
            Some(view)
        },
    );
}

const COLUMNS: [&str; 3] = ["Name", "Size", "Date"];

fn columns_status(columns: [bool; 3]) -> SharedString {
    let shown: Vec<&str> = COLUMNS
        .into_iter()
        .zip(columns)
        .filter_map(|(label, on)| on.then_some(label))
        .collect();
    if shown.is_empty() {
        "Columns: none".into()
    } else {
        format!("Columns: {}", shown.join(", ")).into()
    }
}

struct Tour {
    focus: FocusHandle,
    last: SharedString,
    by_date: bool,
    columns: [bool; 3],
    field: Entity<TextField>,
    area: Entity<TextArea>,
}

impl Render for Tour {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.clone();
        let by_date = self.by_date;
        let card = cx.entity().downgrade();
        let configure = {
            let card = card.clone();
            move |menu: Menu| {
                let name = card.clone();
                let date = card.clone();
                let mail = card.clone();
                menu.action("Rename", Box::new(Rename), Some(focus.clone()))
                    .action_disabled("Delete", Box::new(Rename), None, true)
                    .separator()
                    .header("Sort by")
                    .check("Name", !by_date, move |_, cx| {
                        name.update(cx, |tour, cx| {
                            tour.by_date = false;
                            tour.last = "Sorted by name".into();
                            cx.notify();
                        })
                        .ok();
                    })
                    .check("Date", by_date, move |_, cx| {
                        date.update(cx, |tour, cx| {
                            tour.by_date = true;
                            tour.last = "Sorted by date".into();
                            cx.notify();
                        })
                        .ok();
                    })
                    .submenu("Share", move |menu| {
                        menu.entry("Mail", move |_, cx| {
                            mail.update(cx, |tour, cx| {
                                tour.last = "Shared by mail".into();
                                cx.notify();
                            })
                            .ok();
                        })
                    })
            }
        };
        let target = div()
            .id("context-menu-tour-target")
            .debug_selector(|| "context-menu-tour-target".into())
            .role(gpui::accesskit::Role::Button)
            .aria_label("File actions")
            .px(Space::S8.rems(cx))
            .py(Space::S4.rems(cx))
            .track_focus(&self.focus)
            .on_action(cx.listener(|tour, _: &Rename, _, cx| {
                tour.last = "Renamed".into();
                cx.notify();
            }))
            .context_menu({
                let configure = configure.clone();
                move |menu, _, _| configure(menu)
            })
            .child(Label::new("Right-click for file actions"));
        let actions = MenuButton::new("context-tour-menu", "Actions")
            .menu(move |_, _| configure(Menu::new("context-tour-menu")));
        let preview = Popover::new(
            "context-tour-popover",
            Button::new("context-tour-preview", "Preview"),
            |window, cx| {
                cx.new(|cx| Preview {
                    focus: cx.focus_handle(),
                    input: cx.new(|cx| TextInput::new(window, cx).placeholder("Preview text")),
                })
            },
        );
        let columns = MenuButton::new("context-tour-columns", "Columns").menu({
            let card = card.clone();
            move |window, cx| {
                let card = card.clone();
                Menu::persistent(
                    "context-tour-columns",
                    window,
                    cx,
                    move |mut menu, _, cx| {
                        let shown = card
                            .read_with(cx, |tour, _| tour.columns)
                            .unwrap_or([true; 3]);
                        for (index, label) in COLUMNS.into_iter().enumerate() {
                            let card = card.clone();
                            menu = menu.check(label, shown[index], move |_, cx| {
                                card.update(cx, |tour, cx| {
                                    tour.columns[index] = !tour.columns[index];
                                    tour.last = columns_status(tour.columns);
                                    cx.notify();
                                })
                                .ok();
                            });
                        }
                        let reset = card.clone();
                        menu.separator().entry("Reset", move |_, cx| {
                            reset
                                .update(cx, |tour, cx| {
                                    tour.columns = [true; 3];
                                    tour.last = columns_status(tour.columns);
                                    cx.notify();
                                })
                                .ok();
                        })
                    },
                )
            }
        });
        Card::new()
            .id("context-menu-tour-card")
            .debug_selector(|| "context-menu-tour-card".into())
            .flex_none()
            .child(
                div()
                    .debug_selector(|| "context-menu-tour-title".into())
                    .child(Headline::new("Context menu").size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "context-menu-tour-group-0".into())
                    .gap(Space::S4.rems(cx))
                    .child(
                        SectionHeader::new("File actions")
                            .debug_selector("context-menu-tour-group-0-heading"),
                    )
                    .child(
                        ActionRow::new()
                            .child(
                                div()
                                    .debug_selector(|| "context-menu-tour-row-item-0".into())
                                    .child(CardScroll::focus_target(target)),
                            )
                            .child(
                                div()
                                    .debug_selector(|| "context-menu-tour-row-item-1".into())
                                    .child(CardScroll::focus_target(actions)),
                            )
                            .child(
                                div()
                                    .debug_selector(|| "context-menu-tour-row-item-2".into())
                                    .child(CardScroll::focus_target(preview)),
                            )
                            .child(
                                div()
                                    .debug_selector(|| "context-menu-tour-row-item-3".into())
                                    .child(CardScroll::focus_target(columns)),
                            ),
                    )
                    .child(StatusLine::new(self.last.clone())),
            ))
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "context-menu-tour-group-1".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Text menu fixtures")
                            .debug_selector("context-menu-tour-group-1-heading"),
                    )
                    .child(CardScroll::focus_target(self.field.clone()))
                    .child(CardScroll::focus_target(
                        TextField::frame(self.area.focus_handle(cx).is_focused(window), cx)
                            .debug_selector(|| "context-menu-tour-text-area-frame".into())
                            .child(self.area.clone()),
                    )),
            ))
    }
}

struct Preview {
    focus: FocusHandle,
    input: Entity<TextInput>,
}
impl EventEmitter<DismissEvent> for Preview {}
impl Focusable for Preview {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl Render for Preview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let preview = cx.entity().downgrade();
        v_flex()
            .id("context-tour-preview-card")
            .role(gpui::accesskit::Role::Dialog)
            .aria_label("Preview")
            .track_focus(&self.focus)
            .p(Space::S8.rems(cx))
            .gap(Space::S8.rems(cx))
            .child(self.input.clone())
            .child(
                ActionRow::new().child(Button::new("context-tour-done", "Done").on_click(
                    move |_, cx| {
                        preview.update(cx, |_, cx| cx.emit(DismissEvent)).ok();
                    },
                )),
            )
    }
}

#[path = "../../tour_page.rs"]
mod tour_page;
