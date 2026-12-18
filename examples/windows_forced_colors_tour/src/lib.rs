//! Exercises system palettes through the accessibility provider without changing the OS.
#![cfg(feature = "dev")]

mod palettes;

use gpui::{
    App, AppContext, Context, Entity, EntityInputHandler, InteractiveElement, IntoElement,
    ParentElement, Render, Styled, Window, div,
};
use std::{cell::Cell, rc::Rc};
use yard_shell::Extension;
use yard_ui::{
    A11yPreferences, ActionRow, Button, ButtonStyle, Card, CardScroll, CheckState, Checkbox,
    Headline, HeadlineSize, Image, ImageSource, Label, ListItem, RichText, SectionHeader, Space,
    Span, StatusLine, Switch, TextField,
    feedback::{Callout, Severity},
    forced_colors::{PaletteSource, SystemColorRole, active_palette},
    set_system_a11y_preferences_for_test, set_system_forced_colors_for_test, v_flex,
};

#[derive(Clone)]
struct Fixture(Rc<Cell<Option<[u32; 8]>>>);

impl PaletteSource for Fixture {
    fn read_color(&mut self, role: SystemColorRole) -> Result<u32, &'static str> {
        let colors = self.0.get().ok_or("palette unavailable")?;
        let slot = SystemColorRole::ALL
            .iter()
            .position(|r| *r == role)
            .unwrap();
        let [_, r, g, b] = colors[slot].to_be_bytes();
        Ok(u32::from_le_bytes([r, g, b, 0]))
    }
}

fn deliver(cx: &mut App, on: bool) {
    set_system_a11y_preferences_for_test(
        cx,
        A11yPreferences {
            high_contrast: Some(on),
            ..Default::default()
        },
    );
}

pub fn init(cx: &mut App, ext: &Extension) {
    let owner = ext.clone();
    crate::tour_page::register_with(
        cx,
        ext,
        "windows_forced_colors_tour",
        "Windows forced colors",
        "WINDOWS_FORCED_COLORS_TOUR",
        &[
            "live",
            "aquatic",
            "desert",
            "dusk",
            "night-sky",
            "custom",
            "transition",
            "unavailable",
        ],
        move |_selected_case, _window, cx| {
            let _ext = &owner;

            let value = std::ffi::OsString::from(_selected_case);
            let case = match value.to_str() {
                Some("live") => "live",
                Some("aquatic") => "aquatic",
                Some("desert") => "desert",
                Some("dusk") => "dusk",
                Some("night-sky") => "night-sky",
                Some("custom") => "custom",
                Some("transition") => "transition",
                Some("unavailable") => "unavailable",
                _ => {
                    tracing::warn!("unknown forced colors tour case");
                    log::warn!("unknown forced colors tour case");
                    return None;
                }
            };
            let _group = tracing::info_span!("windows-forced-colors-tour-init", case).entered();
            let fixture = if case == "live" {
                None
            } else {
                let colors = match case {
                    "desert" => Some(palettes::DESERT),
                    "dusk" => Some(palettes::DUSK),
                    "night-sky" => Some(palettes::NIGHT_SKY),
                    "custom" => Some(palettes::CUSTOM),
                    "unavailable" => None,
                    _ => Some(palettes::AQUATIC),
                };
                let fixture = Fixture(Rc::new(Cell::new(colors)));
                Some(fixture)
            };
            let applied = Rc::new(Cell::new(false));
            let contrast = Rc::new(Cell::new(true));
            let view: gpui::AnyView = {
                let input = cx.new(|cx| {
                    let mut field = TextField::new(_window, cx).label("Selected text");
                    field.set_text("Selected text", cx);
                    field.input().update(cx, |input, cx| {
                        input.replace_and_mark_text_in_range(
                            Some(0..13),
                            "Selected text",
                            Some(0..8),
                            _window,
                            cx,
                        );
                        input.unmark_text(_window, cx);
                    });
                    field
                });
                let tour = cx.new(|_| Tour {
                    case,
                    fixture: fixture.clone(),
                    input,
                    on: true,
                    checked: CheckState::Checked,
                    applied: applied.clone(),
                    contrast: contrast.clone(),
                });
                cx.new(|_| CardScroll::new(tour).with_title(|_| "Windows forced colors".into()))
                    .into()
            };

            tracing::debug!("placed tour card");
            let action_applied = applied.clone();
            let resume_fixture = fixture.clone();
            Some(
                crate::tour_page::Content::case_action(view, restore_reader, move |cx| {
                    action_applied.set(true);
                    if let Some(fixture) = &fixture {
                        set_system_forced_colors_for_test(cx, fixture.clone());
                        deliver(cx, true);
                    } else {
                        restore_reader(cx);
                    }
                })
                .on_resume(move |cx| {
                    if applied.get() {
                        if let Some(fixture) = &resume_fixture {
                            set_system_forced_colors_for_test(cx, fixture.clone());
                            deliver(cx, contrast.get());
                        } else {
                            restore_reader(cx);
                        }
                    }
                }),
            )
        },
    );
}

struct Tour {
    case: &'static str,
    fixture: Option<Fixture>,
    input: Entity<TextField>,
    on: bool,
    checked: CheckState,
    applied: Rc<Cell<bool>>,
    contrast: Rc<Cell<bool>>,
}

fn control(id: &'static str, child: impl IntoElement) -> impl IntoElement {
    CardScroll::focus_target(div().debug_selector(move || id.into()).child(child))
}

fn group(
    index: usize,
    heading: &'static str,
    content: impl IntoElement,
    status: &'static str,
    cx: &App,
) -> impl IntoElement {
    let headings = [
        "windows-forced-colors-tour-group-0-heading",
        "windows-forced-colors-tour-group-1-heading",
        "windows-forced-colors-tour-group-2-heading",
    ];
    CardScroll::reveal_group(
        v_flex()
            .debug_selector(move || format!("windows-forced-colors-tour-group-{index}"))
            .gap(Space::S8.rems(cx))
            .child(SectionHeader::new(heading).debug_selector(headings[index]))
            .child(content)
            .child(
                div()
                    .debug_selector(move || {
                        format!("windows-forced-colors-tour-group-{index}-status")
                    })
                    .child(StatusLine::new(status).id(("windows-forced-colors-status", index))),
            ),
    )
}

impl Render for Tour {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active = active_palette(cx);
        let swatch_border =
            yard_ui::color("border", cx).unwrap_or_else(|| yard_ui::palette(cx).border);
        let mut swatches = ActionRow::new();
        if let Some(palette) = active {
            let colors: [gpui::Rgba; 8] = palette.into();
            for ((slug, label), color) in [
                ("window", "Window"),
                ("window-text", "WindowText"),
                ("button-face", "ButtonFace"),
                ("button-text", "ButtonText"),
                ("highlight", "Highlight"),
                ("highlight-text", "HighlightText"),
                ("gray-text", "GrayText"),
                ("hotlight", "Hotlight"),
            ]
            .into_iter()
            .zip(colors)
            {
                swatches = swatches.child(
                    v_flex()
                        .gap(Space::S4.rems(cx))
                        .child(
                            div()
                                .debug_selector(move || {
                                    format!("windows-forced-colors-tour-swatch-{slug}")
                                })
                                .w(Space::S32.rems(cx))
                                .h(Space::S24.rems(cx))
                                .border_1()
                                .border_color(swatch_border)
                                .bg(color),
                        )
                        .child(Label::new(label)),
                );
            }
        }
        let controls = v_flex()
            .gap(Space::S8.rems(cx))
            .child(
                ActionRow::new()
                    .child(control(
                        "windows-forced-colors-tour-filled-button",
                        Button::new("forced-filled", "Filled").style(ButtonStyle::Filled),
                    ))
                    .child(control(
                        "windows-forced-colors-tour-subtle-button",
                        Button::new("forced-subtle", "Subtle").style(ButtonStyle::Subtle),
                    )),
            )
            .child(control(
                "windows-forced-colors-tour-selected-row",
                ListItem::new("forced-selected")
                    .toggle_state(true)
                    .child(Label::new("Selected row")),
            ))
            .child(control(
                "windows-forced-colors-tour-resting-row",
                ListItem::new("forced-resting")
                    .toggle_state(false)
                    .child(Label::new("Resting row")),
            ))
            .child(CardScroll::focus_target(
                Switch::new("windows-forced-colors-tour-switch", "Switch", self.on).on_toggle({
                    let tour = cx.weak_entity();
                    move |on, _, cx| {
                        let _ = tour.update(cx, |tour, cx| {
                            tour.on = on;
                            cx.notify();
                        });
                    }
                }),
            ))
            .child(CardScroll::focus_target(
                Checkbox::new(
                    "windows-forced-colors-tour-checkbox",
                    "Checkbox",
                    self.checked,
                )
                .on_change({
                    let tour = cx.weak_entity();
                    move |checked, _, cx| {
                        let _ = tour.update(cx, |tour, cx| {
                            tour.checked = checked;
                            cx.notify();
                        });
                    }
                }),
            ))
            .child(control(
                "windows-forced-colors-tour-text-input",
                self.input.clone(),
            ))
            .child(CardScroll::focus_target(
                RichText::new()
                    .id("windows-forced-colors-tour-link")
                    .span(Span::new("Example link").link("https://example.org")),
            ))
            .child(ActionRow::new().child(control(
                "windows-forced-colors-tour-disabled-button",
                Button::new("forced-disabled", "Disabled").disabled(true),
            )))
            .child(Callout::new(
                "windows-forced-colors-tour-callout",
                Severity::Info,
                "Status keeps its icon and label",
            ))
            .child(
                Image::new(ImageSource::Bytes(
                    include_bytes!("../fixtures/sample.png").as_slice().into(),
                ))
                .id("windows-forced-colors-tour-image")
                .size(Space::S48, Space::S48)
                .alt("Raster fixture"),
            );
        let mut card = Card::new()
            .debug_selector(|| "windows-forced-colors-tour-card".into())
            .child(
                div()
                    .debug_selector(|| "windows-forced-colors-tour-title".into())
                    .child(Headline::new("Windows forced colors").size(HeadlineSize::Small)),
            )
            .child(group(
                0,
                "System palette",
                swatches,
                if active.is_some() {
                    "Active system palette"
                } else {
                    "No active palette"
                },
                cx,
            ))
            .child(group(
                1,
                "Control fixtures",
                controls,
                "Compare selection, disabled states, and unchanged image pixels.",
                cx,
            ));
        if self.case == "transition" {
            let mut steps = ActionRow::new();
            for (step, label, id) in [
                ("first", "First", "windows-forced-colors-tour-step-first"),
                ("second", "Second", "windows-forced-colors-tour-step-second"),
                (
                    "duplicate",
                    "Duplicate",
                    "windows-forced-colors-tour-step-duplicate",
                ),
                ("off", "Off", "windows-forced-colors-tour-step-off"),
            ] {
                let fixture = self.fixture.clone().unwrap();
                let applied = self.applied.clone();
                let contrast = self.contrast.clone();
                steps = steps.child(control(
                    id,
                    Button::new(id, label)
                        .style(ButtonStyle::Subtle)
                        .on_click(move |_, cx| {
                            let _group = tracing::info_span!(
                                "windows-forced-colors-tour-step",
                                case = "transition",
                                step
                            )
                            .entered();
                            match step {
                                "first" => fixture.0.set(Some(palettes::AQUATIC)),
                                "second" => fixture.0.set(Some(palettes::DUSK)),
                                _ => {}
                            }
                            applied.set(true);
                            contrast.set(step != "off");
                            set_system_forced_colors_for_test(cx, fixture.clone());
                            deliver(cx, step != "off");
                        }),
                ));
            }
            card = card.child(group(
                2,
                "Palette transition",
                steps,
                "Deliver a palette, repeat the notification, or turn contrast off.",
                cx,
            ));
        }
        card
    }
}

#[path = "../../tour_page.rs"]
mod tour_page;

fn restore_reader(cx: &mut App) {
    yard_ui::restore_system_a11y_preferences_after_test(cx);
}
