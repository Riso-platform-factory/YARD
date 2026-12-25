use gpui::{
    App, AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement, Render,
    Styled, Subscription, Window, div,
};
use yard_shell::Extension;
use yard_ui::{
    ActionRow, Button, Card, CardScroll, CheckState, Checkbox, FormRow, Headline, HeadlineSize,
    NumberField, NumberFieldEvent, RadioGroup, SectionHeader, Slider, Space, StatusLine, Switch,
    TextField, TextInputEvent, ToggleButtonGroup, v_flex,
};

pub fn init(cx: &mut App, extension: &Extension) {
    let owner = extension.clone();
    crate::tour_page::register(
        cx,
        extension,
        "form_controls_tour",
        "Form controls",
        "FORM_CONTROLS_TOUR",
        &["1"],
        move |_selected_case, _window, cx| {
            let _extension = &owner;

            let _span = tracing::info_span!("form-controls-tour-init").entered();
            let view: gpui::AnyView = {
                let card = cx.new(|cx| Tour::new(_window, cx));
                cx.new(|_| CardScroll::new(card).with_title(|_| "Form controls".into()))
                    .into()
            };

            tracing::debug!("placed the form controls tour card");
            Some(view)
        },
    );
}

struct Tour {
    checks: [CheckState; 3],
    switches: [bool; 2],
    radios: [Option<usize>; 2],
    view: usize,
    status: [String; 4],
    fields: Fields,
    numbers: [Entity<NumberField>; 2],
    volume: f64,
    _number_events: [Subscription; 2],
}

struct Fields {
    name: Entity<TextField>,
    password: Entity<TextField>,
    code: Entity<TextField>,
    read_only: Entity<TextField>,
    disabled: Entity<TextField>,
    show_error: bool,
    _events: [Subscription; 5],
}

impl Tour {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| {
            TextField::new(window, cx)
                .label("Name")
                .placeholder("Jane Doe")
                .help("As it appears on invoices")
        });
        let password = cx.new(|cx| TextField::new(window, cx).label("Password").masked(true));
        let code = cx.new(|cx| TextField::new(window, cx).label("Code").max_length(6));
        let read_only = cx.new(|cx| {
            let mut field = TextField::new(window, cx)
                .label("Read-only")
                .read_only(true);
            field.set_text("You can select and copy this", cx);
            field
        });
        let disabled = cx.new(|cx| {
            let mut field = TextField::new(window, cx).label("Disabled").disabled(true);
            field.set_text("Unavailable", cx);
            field
        });
        let events = [
            ("Name", &name, 1),
            ("Password", &password, 1),
            ("Code", &code, 1),
            ("Read-only", &read_only, 3),
            ("Disabled", &disabled, 3),
        ]
        .map(|(label, field, group)| {
            let mut awaiting_initial_change = !field.read(cx).text().is_empty();
            cx.subscribe(field, move |card, _, event: &TextInputEvent, cx| {
                // GPUI delivers the prefill event after the tour subscribes.
                if *event == TextInputEvent::Changed && std::mem::take(&mut awaiting_initial_change)
                {
                    return;
                }
                card.status[group] = format!("{label}: {event:?}");
                cx.notify();
            })
        });

        let font_size = cx.new(|cx| {
            NumberField::new(window, cx)
                .label("Font size")
                .range(6., 72.)
                .step(1.)
                .precision(0)
                .value(14.)
        });
        let line_height = cx.new(|cx| {
            NumberField::new(window, cx)
                .label("Line height")
                .range(1., 3.)
                .step(0.1)
                .precision(1)
                .value(1.5)
        });
        let number_events =
            [("Font size", &font_size), ("Line height", &line_height)].map(|(label, number)| {
                cx.subscribe(number, move |card, _, event: &NumberFieldEvent, cx| {
                    card.status[2] = format!("{label}: {event:?}");
                    cx.notify();
                })
            });

        Self {
            numbers: [font_size, line_height],
            volume: 50.,
            _number_events: number_events,
            checks: [
                CheckState::Unchecked,
                CheckState::Checked,
                CheckState::Indeterminate,
            ],
            switches: [false, true],
            radios: [Some(0), None],
            view: 0,
            status: [(); 4].map(|_| "No changes yet".into()),
            fields: Fields {
                name,
                password,
                code,
                read_only,
                disabled,
                show_error: false,
                _events: events,
            },
        }
    }

    fn text_fields(&self, cx: &Context<Self>) -> impl IntoElement {
        let card = cx.entity().downgrade();
        let count = self.fields.code.read(cx).grapheme_count();
        CardScroll::reveal_group(
            v_flex()
                .debug_selector(|| "form-controls-tour-group-1".into())
                .gap(Space::S8.rems(cx))
                .child(
                    SectionHeader::new("Text fields")
                        .debug_selector("form-controls-tour-group-1-heading"),
                )
                .child(CardScroll::focus_target(self.fields.name.clone()))
                .child(ActionRow::new().child(CardScroll::focus_target(
                    Button::new("toggle-name-error", "Toggle required error").on_click(
                        move |_, cx| {
                            let _ = card.update(cx, |card, cx| {
                                card.fields.show_error = !card.fields.show_error;
                                card.fields.name.update(cx, |field, cx| {
                                    field.set_error(
                                        card.fields.show_error.then(|| "Required".into()),
                                        cx,
                                    );
                                });
                                cx.notify();
                            });
                        },
                    ),
                )))
                .child(CardScroll::focus_target(self.fields.password.clone()))
                .child(
                    v_flex()
                        .gap(Space::S4.rems(cx))
                        .child(CardScroll::focus_target(self.fields.code.clone()))
                        .child(StatusLine::new(format!("{count}/6 characters"))),
                )
                .child(self.group_status(1)),
        )
    }

    fn numeric_controls(&self, cx: &Context<Self>) -> impl IntoElement {
        let live = cx.entity().downgrade();
        let commit = live.clone();
        CardScroll::reveal_group(
            v_flex()
                .debug_selector(|| "form-controls-tour-group-2".into())
                .gap(Space::S8.rems(cx))
                .child(
                    SectionHeader::new("Numbers and sliders")
                        .debug_selector("form-controls-tour-group-2-heading"),
                )
                .children(self.numbers.iter().cloned().map(CardScroll::focus_target))
                .child(
                    v_flex()
                        .gap(Space::S4.rems(cx))
                        .child(StatusLine::new(format!("Volume: {:.0}", self.volume)))
                        .child(CardScroll::focus_target(
                            Slider::new("tour-volume", "Volume", self.volume)
                                .range(0., 100.)
                                .on_change(move |value, _, cx| {
                                    let _ = live.update(cx, |card, cx| {
                                        card.volume = value;
                                        card.status[2] = format!("Volume changed: {value:.0}");
                                        cx.notify();
                                    });
                                })
                                .on_change_end(move |value, _, cx| {
                                    let _ = commit.update(cx, |card, cx| {
                                        card.status[2] = format!("Volume committed: {value:.0}");
                                        cx.notify();
                                    });
                                }),
                        )),
                )
                .child(self.group_status(2)),
        )
    }

    fn checkbox(&self, index: usize, label: &'static str, cx: &Context<Self>) -> Checkbox {
        let card = cx.entity().downgrade();
        Checkbox::new(("tour-checkbox", index), label, self.checks[index]).on_change(
            move |next, _, cx| {
                let _ = card.update(cx, |card, cx| {
                    card.checks[index] = next;
                    let group = if index == 2 { 3 } else { 0 };
                    card.status[group] = format!("{label}: {next:?}");
                    cx.notify();
                });
            },
        )
    }

    fn choices(&self, cx: &Context<Self>) -> impl IntoElement {
        let card = cx.entity().downgrade();
        CardScroll::reveal_group(
            v_flex()
                .debug_selector(|| "form-controls-tour-group-0".into())
                .gap(Space::S8.rems(cx))
                .child(
                    SectionHeader::new("Choices")
                        .debug_selector("form-controls-tour-group-0-heading"),
                )
                .child(
                    ActionRow::new()
                        .child(
                            div()
                                .debug_selector(|| "form-controls-tour-row-item-0".into())
                                .child(CardScroll::focus_target(self.checkbox(
                                    0,
                                    "Wrap lines",
                                    cx,
                                ))),
                        )
                        .child(
                            div()
                                .debug_selector(|| "form-controls-tour-row-item-1".into())
                                .child(CardScroll::focus_target(self.checkbox(
                                    1,
                                    "Include headings",
                                    cx,
                                ))),
                        ),
                )
                .child(ActionRow::new().child(CardScroll::focus_target(self.switch(
                    0,
                    "Show whitespace",
                    true,
                    cx,
                ))))
                .children(["Appearance", "Density"].into_iter().enumerate().map(
                    |(index, label)| {
                        let card = card.clone();
                        let group = RadioGroup::new(("tour-radio", index), label)
                            .selected(self.radios[index])
                            .on_change(move |next, _, cx| {
                                let _ = card.update(cx, |card, cx| {
                                    card.radios[index] = Some(next);
                                    card.status[0] = format!("{label}: option {}", next + 1);
                                    cx.notify();
                                });
                            });
                        CardScroll::focus_target(if index == 0 {
                            group
                                .option("tour-light", "Light")
                                .option("tour-dark", "Dark")
                                .option_disabled("tour-system", "Follow the system")
                        } else {
                            group
                                .horizontal()
                                .option("tour-comfortable", "Comfortable")
                                .option("tour-compact", "Compact")
                        })
                    },
                ))
                .child(FormRow::new(
                    "View",
                    CardScroll::focus_target(
                        ToggleButtonGroup::new("tour-view", "View")
                            .option("tour-view-list", "List")
                            .option("tour-view-grid", "Grid")
                            .selected(self.view)
                            .on_change(move |next, _, cx| {
                                let _ = card.update(cx, |card, cx| {
                                    card.view = next;
                                    card.status[0] = format!("View: {}", ["List", "Grid"][next]);
                                    cx.notify();
                                });
                            }),
                    ),
                ))
                .child(self.group_status(0)),
        )
    }

    fn fixtures(&self, cx: &Context<Self>) -> impl IntoElement {
        CardScroll::reveal_group(
            v_flex()
                .debug_selector(|| "form-controls-tour-group-3".into())
                .gap(Space::S8.rems(cx))
                .child(
                    SectionHeader::new("State fixtures")
                        .debug_selector("form-controls-tour-group-3-heading"),
                )
                .child(
                    ActionRow::new()
                        .child(CardScroll::focus_target(self.checkbox(2, "Select all", cx)))
                        .child(CardScroll::focus_target(self.switch(
                            1,
                            "Notifications",
                            false,
                            cx,
                        )))
                        .child(
                            Checkbox::new(
                                "tour-checkbox-disabled",
                                "Locked",
                                CheckState::Unchecked,
                            )
                            .disabled(true),
                        )
                        .child(
                            Switch::new("tour-switch-disabled", "Sync disabled", true)
                                .show_label(true)
                                .disabled(true),
                        ),
                )
                .child(FormRow::new(
                    "Disabled view",
                    ToggleButtonGroup::new("tour-view-disabled", "Disabled view")
                        .option("tour-view-disabled-list", "List")
                        .option("tour-view-disabled-grid", "Grid")
                        .selected(1)
                        .disabled(true),
                ))
                .child(CardScroll::focus_target(self.fields.read_only.clone()))
                .child(self.fields.disabled.clone())
                .child(FormRow::new(
                    "Disabled slider",
                    Slider::new("tour-disabled-slider", "Disabled slider", 25.).disabled(true),
                ))
                .child(self.group_status(3)),
        )
    }

    fn switch(
        &self,
        index: usize,
        label: &'static str,
        show_label: bool,
        cx: &Context<Self>,
    ) -> Switch {
        let card = cx.entity().downgrade();
        Switch::new(("tour-switch", index), label, self.switches[index])
            .show_label(show_label)
            .on_toggle(move |next, _, cx| {
                let _ = card.update(cx, |card, cx| {
                    card.switches[index] = next;
                    let group = if show_label { 0 } else { 3 };
                    card.status[group] = format!("{label}: {}", if next { "On" } else { "Off" });
                    cx.notify();
                });
            })
    }

    fn group_status(&self, index: usize) -> impl IntoElement {
        div()
            .debug_selector(|| format!("form-controls-tour-group-{index}-status"))
            .child(StatusLine::new(self.status[index].clone()).id(("form-controls-status", index)))
    }
}

impl Render for Tour {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        Card::new()
            .id("form-controls-tour-card")
            .debug_selector(|| "form-controls-tour-card".into())
            .flex_none()
            .child(
                div()
                    .debug_selector(|| "form-controls-tour-title".into())
                    .child(Headline::new("Form controls").size(HeadlineSize::Small)),
            )
            .child(self.choices(cx))
            .child(self.text_fields(cx))
            .child(self.numeric_controls(cx))
            .child(self.fixtures(cx))
    }
}
