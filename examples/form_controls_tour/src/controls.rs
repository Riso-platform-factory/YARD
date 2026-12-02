use gpui::{App, AppContext, Context, IntoElement, ParentElement, Render, Styled, Window};
use yard_shell::Extension;
use yard_ui::{CheckState, Checkbox, Label, LabelSize, RadioGroup, Switch, v_flex};

pub fn init(cx: &mut App, extension: &Extension) {
    if std::env::var("FORM_CONTROLS_TOUR").as_deref() != Ok("1") {
        return;
    }
    let _span = tracing::info_span!("form-controls-tour-init").entered();
    extension.register(cx, "form_controls_tour.card", &[], |_, _, _, cx| {
        cx.new(|_| Card::default()).into()
    });
    extension.place_root(cx, "form-controls-tour-card", "form_controls_tour.card");
    tracing::debug!("placed the form controls tour card");
}

struct Card {
    checks: [CheckState; 3],
    switches: [bool; 2],
    radios: [Option<usize>; 2],
    last_event: String,
}

impl Default for Card {
    fn default() -> Self {
        Self {
            checks: [
                CheckState::Unchecked,
                CheckState::Checked,
                CheckState::Indeterminate,
            ],
            switches: [false, true],
            radios: [Some(0), None],
            last_event: "No changes yet".into(),
        }
    }
}

impl Card {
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
            .child(self.choices(cx))
            .child(Label::new(self.last_event.clone()))
    }
}
