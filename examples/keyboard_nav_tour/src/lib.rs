#![cfg(feature = "dev")]

use gpui::{
    App, AppContext, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, Render, Styled, Window, div,
};
use yard_shell::Extension;
use yard_ui::{
    ActionRow, Button, Card, CardScroll, Dropdown, Headline, HeadlineSize, IconButton, IconName,
    Label, List, ListItem, Modal, ModalFooter, ModalHeader, ModalView, Section, SectionHeader,
    Space, Switch, Tab, TabBar, TextField, TextInputEvent, Toast, ToastKind, Toolbar, Tooltip,
    v_flex,
};

pub fn init(cx: &mut App, ext: &Extension) {
    let owner = ext.clone();
    crate::tour_page::register(
        cx,
        ext,
        "keyboard_nav_tour",
        "Keyboard navigation",
        "KEYBOARD_NAV_TOUR",
        &["controls", "modal", "composites"],
        move |_selected_case, _window, cx| {
            let ext = &owner;

            let mode = match _selected_case {
                "controls" => "controls",
                "modal" => "modal",
                "composites" => "composites",
                _ => return None,
            };
            let _group = tracing::info_span!("keyboard-nav-tour-init", mode).entered();
            let tour = ext.clone();
            let view: gpui::AnyView = {
                let card: gpui::AnyView = match mode {
                    "controls" => cx.new(|cx| Controls::new(tour.clone(), _window, cx)).into(),
                    "composites" => cx
                        .new(|cx| Composites::new(tour.clone(), _window, cx))
                        .into(),
                    _ => cx.new(|_| ModalLaunchers(tour.clone())).into(),
                };
                cx.new(|_| CardScroll::new(card).with_title(|_| "Keyboard navigation".into()))
                    .into()
            };

            tracing::debug!("placed the keyboard navigation tour page");
            Some(view)
        },
    );
}

fn activated(
    ext: &Extension,
    control: &'static str,
    detail: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let _group = tracing::info_span!("keyboard-nav-tour-activate", control).entered();
    tracing::debug!(detail, "activated");
    // This toast reports the latest control activity in the tour.
    ext.hide_toast(window, cx);
    ext.show_toast(
        Toast::new(ToastKind::Info, format!("{control}: {detail}")),
        window,
        cx,
    );
}

fn tour_card() -> Card {
    Card::new()
        .debug_selector(|| "keyboard-nav-tour-card".into())
        .child(
            div()
                .debug_selector(|| "keyboard-nav-tour-title".into())
                .child(Headline::new("Keyboard navigation").size(HeadlineSize::Small)),
        )
}

struct Controls {
    ext: Extension,
    on: bool,
    choice: usize,
    input: Entity<TextField>,
}

impl Controls {
    fn new(ext: Extension, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            let field = TextField::new(window, cx).placeholder("Type and press Enter");
            field
                .input()
                .update(cx, |input, cx| input.set_label("Tour input", cx));
            field
        });
        cx.subscribe_in(&input, window, |this, input, event, window, cx| {
            if matches!(event, TextInputEvent::Confirmed) {
                let text = input.read(cx).text().to_owned();
                activated(&this.ext, "Text input", &text, window, cx);
            }
        })
        .detach();
        Self {
            ext,
            on: false,
            choice: 0,
            input,
        }
    }
}

const OPTIONS: [&str; 3] = ["Alpha", "Beta", "Gamma"];

struct Composites {
    ext: Extension,
    selected: usize,
    rows: [FocusHandle; 5],
    input: Entity<TextField>,
}

impl Composites {
    fn new(ext: Extension, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            ext,
            selected: 0,
            rows: std::array::from_fn(|_| cx.focus_handle()),
            input: cx.new(|cx| {
                let field = TextField::new(window, cx);
                field
                    .input()
                    .update(cx, |input, cx| input.set_label("Tour input", cx));
                field
            }),
        }
    }
}

impl Render for Composites {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!("rendering keyboard navigation composites");
        let tabs = TabBar::new("tour-tabs").tabs(
            OPTIONS
                .into_iter()
                .enumerate()
                .map(|(index, label)| {
                    let view = cx.weak_entity();
                    Tab::new(index, label)
                        .selected(index == self.selected)
                        .on_click(move |_, cx| {
                            let _ = view.update(cx, |this, cx| {
                                this.selected = index;
                                cx.notify();
                            });
                        })
                })
                .collect(),
        );
        let list = List::new()
            .id("tour-list")
            .children(self.rows.iter().enumerate().map(|(index, focus)| {
                let ext = self.ext.clone();
                let label = format!("Row {}", index + 1);
                CardScroll::focus_target(
                    ListItem::new(index)
                        .track_focus(focus)
                        .child(Label::new(label.clone()))
                        .on_click(move |window, cx| activated(&ext, "List", &label, window, cx)),
                )
            }));
        let toolbar = Toolbar::new("tour-toolbar")
            .aria_label("Tour toolbar")
            .children(["One", "Two", "Three"].map(|label| {
                let ext = self.ext.clone();
                CardScroll::focus_target(
                    Button::new(label, label)
                        .on_click(move |window, cx| activated(&ext, "Toolbar", label, window, cx)),
                )
            }));
        // Prefix each region's tab-index path so nested groups follow visual order.
        let region = |index, heading, heading_selector| {
            v_flex()
                .tab_index(index)
                .tab_stop(false)
                .tab_group()
                .w_full()
                .gap(Space::S8.rems(cx))
                .debug_selector(move || format!("keyboard-nav-tour-group-{index}"))
                .child(SectionHeader::new(heading).debug_selector(heading_selector))
        };
        tour_card()
            .child(CardScroll::reveal_group(
                region(0, "Tabs", "keyboard-nav-tour-group-0-heading")
                    .child(CardScroll::focus_target(tabs)),
            ))
            .child(CardScroll::reveal_group(
                region(1, "List", "keyboard-nav-tour-group-1-heading").child(list),
            ))
            .child(CardScroll::reveal_group(
                region(2, "Toolbar", "keyboard-nav-tour-group-2-heading").child(toolbar),
            ))
            .child(CardScroll::reveal_group(
                region(3, "Text input", "keyboard-nav-tour-group-3-heading")
                    .child(CardScroll::focus_target(self.input.clone())),
            ))
    }
}

impl Render for Controls {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!("rendering keyboard navigation controls");
        let button = self.ext.clone();
        let icon = self.ext.clone();
        let button = Button::new("tour-button", "Button").on_click(move |window, cx| {
            activated(&button, "Button", "pressed", window, cx);
        });
        let icon = IconButton::new("tour-icon", IconName::Plus)
            .aria_label("Add")
            .tooltip(Tooltip::text("Add"))
            .on_click(move |window, cx| {
                activated(&icon, "Icon button", "pressed", window, cx);
            });
        let preview = Switch::new("tour-switch", "Preview", self.on).on_toggle({
            let view = cx.weak_entity();
            move |on, window, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.on = on;
                    activated(
                        &this.ext,
                        "Switch",
                        if on { "on" } else { "off" },
                        window,
                        cx,
                    );
                    cx.notify();
                });
            }
        });
        let choice = Dropdown::new(
            "tour-dropdown",
            "Choice",
            OPTIONS.map(Into::into).to_vec(),
            Some(self.choice),
        )
        .on_select({
            let view = cx.weak_entity();
            move |choice, window, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.choice = choice;
                    activated(&this.ext, "Dropdown", OPTIONS[choice], window, cx);
                    cx.notify();
                });
            }
        });
        tour_card()
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "keyboard-nav-tour-group-0".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Buttons")
                            .debug_selector("keyboard-nav-tour-group-0-heading"),
                    )
                    .child(
                        ActionRow::new()
                            .child(CardScroll::focus_target(button))
                            .child(CardScroll::focus_target(icon)),
                    ),
            ))
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "keyboard-nav-tour-group-1".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Switch and dropdown")
                            .debug_selector("keyboard-nav-tour-group-1-heading"),
                    )
                    .child(
                        ActionRow::new()
                            .child(CardScroll::focus_target(preview))
                            .child(CardScroll::focus_target(choice)),
                    ),
            ))
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "keyboard-nav-tour-group-2".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Text input")
                            .debug_selector("keyboard-nav-tour-group-2-heading"),
                    )
                    .child(CardScroll::focus_target(self.input.clone())),
            ))
            .child(
                v_flex()
                    .debug_selector(|| "keyboard-nav-tour-group-3".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Disabled control fixture")
                            .debug_selector("keyboard-nav-tour-group-3-heading"),
                    )
                    .child(
                        ActionRow::new()
                            .child(Button::new("tour-disabled", "Disabled").disabled(true)),
                    ),
            )
    }
}

struct ModalLaunchers(Extension);

impl Render for ModalLaunchers {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!("rendering keyboard navigation modal launchers");
        let launchers = [
            ("tour-open-fields", "Open modal with fields", true),
            ("tour-open-empty", "Open modal without controls", false),
        ]
        .map(|(id, label, with_fields)| {
            let ext = self.0.clone();
            Button::new(id, label).on_click(move |window, cx| {
                ext.toggle_modal(window, cx, move |window, cx| TourModal {
                    focus: cx.focus_handle(),
                    fields: with_fields.then(|| {
                        std::array::from_fn(|i| {
                            let label = match i {
                                0 => "First field".to_owned(),
                                1 => "Second field".to_owned(),
                                _ => format!("Field {}", i + 1),
                            };
                            cx.new(|cx| TextField::new(window, cx).label(label))
                        })
                    }),
                });
            })
        });
        tour_card().child(CardScroll::reveal_group(
            v_flex()
                .debug_selector(|| "keyboard-nav-tour-group-0".into())
                .gap(Space::S8.rems(cx))
                .child(
                    SectionHeader::new("Modal launchers")
                        .debug_selector("keyboard-nav-tour-group-0-heading"),
                )
                .child(ActionRow::new().children(launchers.map(CardScroll::focus_target))),
        ))
    }
}

struct TourModal {
    focus: FocusHandle,
    fields: Option<[Entity<TextField>; 20]>,
}

impl EventEmitter<DismissEvent> for TourModal {}
impl ModalView for TourModal {}
impl Focusable for TourModal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TourModal {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!("rendering keyboard navigation modal");
        let modal = Modal::new("tour-modal").track_focus(&self.focus);
        if let Some(fields) = &self.fields {
            let view = cx.weak_entity();
            modal
                .header(ModalHeader::new().headline("Modal with fields"))
                .section(Section::new().children(fields.iter().cloned()))
                .footer(ModalFooter::new().end_slot(
                    Button::new("tour-modal-done", "Done").on_click(move |_, cx| {
                        if let Some(view) = view.upgrade() {
                            view.update(cx, |_, cx| cx.emit(DismissEvent));
                        }
                    }),
                ))
        } else {
            modal
                .aria_label("Modal without controls")
                .section(Section::new().child(Label::new(
                    "This modal has no controls. Press Escape to close.",
                )))
        }
    }
}

#[path = "../../tour_page.rs"]
mod tour_page;
