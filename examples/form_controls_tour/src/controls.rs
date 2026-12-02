use gpui::{
    App, AppContext, Context, Entity, IntoElement, ParentElement, Render, Styled, Subscription,
    Window, div,
};
use yard_shell::Extension;
use yard_ui::{
    Button, CheckState, Checkbox, Label, LabelSize, NumberField, NumberFieldEvent, RadioGroup,
    Slider, Switch, TextField, TextInputEvent, h_flex, v_flex,
};

pub fn init(cx: &mut App, extension: &Extension) {
    if std::env::var("FORM_CONTROLS_TOUR").as_deref() != Ok("1") {
        return;
    }
    let _span = tracing::info_span!("form-controls-tour-init").entered();
    extension.register(cx, "form_controls_tour.card", &[], |_, _, window, cx| {
        cx.new(|cx| Card::new(window, cx)).into()
    });
    extension.place_root(cx, "form-controls-tour-card", "form_controls_tour.card");
    tracing::debug!("placed the form controls tour card");
}

struct Card {
    checks: [CheckState; 3],
    switches: [bool; 2],
    radios: [Option<usize>; 2],
    last_event: String,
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

impl Card {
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
            ("Name", &name),
            ("Password", &password),
            ("Code", &code),
            ("Read-only", &read_only),
            ("Disabled", &disabled),
        ]
        .map(|(label, field)| {
            cx.subscribe(field, move |card, _, event: &TextInputEvent, cx| {
                card.last_event = format!("{label}: {event:?}");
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
                    card.last_event = format!("{label}: {event:?}");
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
            last_event: "No changes yet".into(),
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
        v_flex()
            .gap_3()
            .child(self.fields.name.clone())
            .child(
                Button::new("toggle-name-error", "Toggle required error").on_click(move |_, cx| {
                    let _ = card.update(cx, |card, cx| {
                        card.fields.show_error = !card.fields.show_error;
                        card.fields.name.update(cx, |field, cx| {
                            field.set_error(card.fields.show_error.then(|| "Required".into()), cx);
                        });
                        cx.notify();
                    });
                }),
            )
            .child(self.fields.password.clone())
            .child(self.fields.code.clone())
            .child(Label::new(format!("{count}/6 characters")))
            .child(self.fields.read_only.clone())
            .child(self.fields.disabled.clone())
    }

    fn numeric_controls(&self, cx: &Context<Self>) -> impl IntoElement {
        let live = cx.entity().downgrade();
        let commit = live.clone();
        v_flex()
            .gap_3()
            .children(self.numbers.iter().cloned())
            .child(Label::new(format!("Volume: {:.0}", self.volume)))
            .child(
                Slider::new("tour-volume", "Volume", self.volume)
                    .range(0., 100.)
                    .on_change(move |value, _, cx| {
                        let _ = live.update(cx, |card, cx| {
                            card.volume = value;
                            card.last_event = format!("Volume changed: {value:.0}");
                            cx.notify();
                        });
                    })
                    .on_change_end(move |value, _, cx| {
                        let _ = commit.update(cx, |card, cx| {
                            card.last_event = format!("Volume committed: {value:.0}");
                            cx.notify();
                        });
                    }),
            )
            .child(Label::new("Disabled slider"))
            .child(Slider::new("tour-disabled-slider", "Disabled slider", 25.).disabled(true))
    }

    fn choices(&self, cx: &Context<Self>) -> impl IntoElement {
        let card = cx.entity().downgrade();
        v_flex()
            .gap_3()
            .children(
                ["Wrap lines", "Include headings", "Select all"]
                    .into_iter()
                    .enumerate()
                    .map(|(index, label)| {
                        let card = card.clone();
                        Checkbox::new(("tour-checkbox", index), label, self.checks[index])
                            .on_change(move |next, _, cx| {
                                let _ = card.update(cx, |card, cx| {
                                    card.checks[index] = next;
                                    card.last_event = format!("{label}: {next:?}");
                                    cx.notify();
                                });
                            })
                    }),
            )
            .child(
                Checkbox::new("tour-checkbox-disabled", "Locked", CheckState::Unchecked)
                    .disabled(true),
            )
            .children(
                ["Show whitespace", "Notifications"]
                    .into_iter()
                    .enumerate()
                    .map(|(index, label)| {
                        let card = card.clone();
                        Switch::new(("tour-switch", index), label, self.switches[index])
                            .show_label(index == 0)
                            .on_toggle(move |next, _, cx| {
                                let _ = card.update(cx, |card, cx| {
                                    card.switches[index] = next;
                                    card.last_event =
                                        format!("{label}: {}", if next { "On" } else { "Off" });
                                    cx.notify();
                                });
                            })
                    }),
            )
            .child(
                Switch::new("tour-switch-disabled", "Sync disabled", true)
                    .show_label(true)
                    .disabled(true),
            )
            .children(
                ["Appearance", "Density"]
                    .into_iter()
                    .enumerate()
                    .map(|(index, label)| {
                        let card = card.clone();
                        let group = RadioGroup::new(("tour-radio", index), label)
                            .selected(self.radios[index])
                            .on_change(move |next, _, cx| {
                                let _ = card.update(cx, |card, cx| {
                                    card.radios[index] = Some(next);
                                    card.last_event = format!("{label}: option {}", next + 1);
                                    cx.notify();
                                });
                            });
                        if index == 0 {
                            group
                                .option("tour-light", "Light")
                                .option("tour-dark", "Dark")
                                .option_disabled("tour-system", "Follow the system")
                        } else {
                            group
                                .horizontal()
                                .option("tour-comfortable", "Comfortable")
                                .option("tour-compact", "Compact")
                        }
                    }),
            )
    }
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .p_4()
            .gap_3()
            .child(Label::new("Form controls").size(LabelSize::Large))
            .child(
                h_flex()
                    .items_start()
                    .gap_6()
                    .child(div().flex_1().child(self.choices(cx)))
                    .child(div().flex_1().child(self.text_fields(cx)))
                    .child(div().flex_1().child(self.numeric_controls(cx))),
            )
            .child(Label::new(self.last_event.clone()))
    }
}
