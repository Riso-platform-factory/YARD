use gpui::{
    App, AppContext, Context, InteractiveElement, IntoElement, ParentElement, Render, Styled,
    Window, div,
};
use tracing::Instrument;
use yard_settings::{Settings, get};
use yard_ui::{
    Button, Card as TourCard, CardScroll, Headline, HeadlineSize, Label, SectionHeader, Space,
    StatusLine, h_flex, v_flex,
};

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(default)]
struct TourSettings {
    greeting: String,
    size: u32,
    enabled: bool,
}

impl Default for TourSettings {
    fn default() -> Self {
        Self {
            greeting: "hello".into(),
            size: 14,
            enabled: true,
        }
    }
}

impl Settings for TourSettings {
    const KEY: &'static str = "settings_tour";
    const FIELD_ALIASES: &'static [(&'static str, &'static str)] = &[("text_size", "size")];
}

pub fn init(cx: &mut App, ext: &yard_shell::Extension) {
    for (locale, catalog) in [
        ("en", include_str!("../locales/en.json")),
        ("vi", include_str!("../locales/vi.json")),
    ] {
        ext.register_strings(cx, locale, catalog)
            .expect("valid settings tour catalog");
    }
    ext.register_settings::<TourSettings>(cx);
    let owner = ext.clone();
    crate::tour_page::register_with(
        cx,
        ext,
        "settings_tour",
        "Settings",
        "SETTINGS_TOUR",
        &["card", "twice", "guest", "write", "themes", "broken"],
        move |selected_case, _window, cx| {
            let ext = &owner;
            let mut view = None;

            let case = selected_case.to_owned();
            if case.is_empty() {
                return view;
            }
            let _group = tracing::info_span!("settings-tour", case).entered();
            if selected_case == "themes" {
                return Some(crate::tour_page::Content::kept(
                    crate::themes::build(cx),
                    |_| {},
                    |_| {},
                ));
            }
            match case.as_str() {
                "card" | "guest" | "twice" | "write" | "broken" => {
                    let fixture = match case.as_str() {
                        "write" => Some(Fixture::Write),
                        "broken" => Some(Fixture::Broken),
                        _ => None,
                    };
                    view = Some({
                        let card = cx.new(|cx| {
                            let mut card = Card {
                                fixture,
                                _subscription: None,
                            };
                            card.resume(cx);
                            card
                        });
                        let view = cx
                            .new(|_| {
                                CardScroll::new(card.clone()).with_title(|_| "Settings".into())
                            })
                            .into();
                        crate::tour_page::Content::holding(
                            view,
                            card,
                            |card, _| {
                                card._subscription = None;
                            },
                            |card, cx| card.resume(cx),
                        )
                    });

                    if case == "twice" {
                        ext.register_settings::<TourSettings>(cx);
                    }
                    if case == "guest"
                        && let Some(guest) = cx.try_global::<Guest>().map(|guest| guest.0.clone())
                    {
                        let _group = tracing::info_span!("settings-guest", case).entered();
                        guest.register_settings::<TourSettings>(cx);
                    }
                }
                _ => log::warn!(
                    "unknown SETTINGS_TOUR case {case:?}; known cases: card, guest, twice, write, themes, broken"
                ),
            }

            view
        },
    );
}

struct Guest(yard_shell::Extension);
impl gpui::Global for Guest {}

pub fn guest_init(cx: &mut App, ext: &yard_shell::Extension) {
    cx.set_global(Guest(ext.clone()));
}

#[derive(Clone, Copy)]
enum Fixture {
    Write,
    Broken,
}

impl Fixture {
    fn control(self, cx: &App) -> (gpui::SharedString, &'static str, Button) {
        match self {
            Self::Write => (
                "Invalid write".into(),
                "wrong-type",
                Button::new("wrong-type", "wrong type").on_click(|_, cx| {
                    yard_settings::write::<TourSettings>(cx, "size", serde_json::json!("big"))
                        .detach();
                }),
            ),
            Self::Broken => {
                let path = yard_settings::settings_path(cx).expect("tour settings path");
                let file = path
                    .file_name()
                    .expect("settings file name")
                    .to_string_lossy();
                let label = yard_i18n::t_with(cx, "settings_tour.break_file", &[("file", &file)]);
                (
                    yard_i18n::t(cx, "settings_tour.broken_fixture"),
                    "settings-tour-break",
                    Button::new("settings-tour-break", label).on_click(move |_, cx| {
                        let path = path.clone();
                        cx.background_executor()
                            .spawn(
                                async move {
                                    #[allow(
                                        clippy::disallowed_methods,
                                        reason = "background tour fixture"
                                    )]
                                    match std::fs::write(path, b"{\n  \"a\": ?\n}") {
                                        Ok(()) => tracing::debug!("broken fixture written"),
                                        Err(error) => {
                                            log::error!("could not write settings fixture: {error}")
                                        }
                                    }
                                }
                                .instrument(tracing::info_span!("settings-tour-break")),
                            )
                            .detach();
                    }),
                )
            }
        }
    }
}

struct Card {
    fixture: Option<Fixture>,
    _subscription: Option<gpui::Subscription>,
}

impl Card {
    fn resume(&mut self, cx: &mut Context<Self>) {
        let card = cx.weak_entity();
        self._subscription = Some(yard_settings::observe::<TourSettings>(cx, move |cx| {
            let _ = card.update(cx, |_, cx| cx.notify());
        }));
    }
}
impl Render for Card {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!("rendering card");
        let settings = get::<TourSettings>(cx);
        TourCard::new()
            .debug_selector(|| "settings-tour-card".into())
            .child(
                div()
                    .debug_selector(|| "settings-tour-title".into())
                    .child(Headline::new("Settings").size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "settings-tour-group-0".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Values")
                            .debug_selector("settings-tour-group-0-heading"),
                    )
                    .child(Label::new(format!("greeting: {}", settings.greeting)))
                    .children(matches!(self.fixture, Some(Fixture::Write)).then(|| {
                        let size = settings.size;
                        h_flex().child(CardScroll::focus_target(
                            gpui::div()
                                .flex()
                                .self_start()
                                .debug_selector(|| "size-plus-one".to_string())
                                .child(Button::new("size-plus-one", "size +1").on_click(
                                    move |_, cx| {
                                        yard_settings::write::<TourSettings>(
                                            cx,
                                            "size",
                                            serde_json::json!(size + 1),
                                        )
                                        .detach();
                                    },
                                ))
                                .into_any_element(),
                        ))
                    }))
                    .child(
                        div()
                            .debug_selector(|| "settings-tour-group-0-status".into())
                            .child(StatusLine::new(format!("size: {}", settings.size))),
                    )
                    .child(StatusLine::new(format!("enabled: {}", settings.enabled))),
            ))
            .children(self.fixture.map(|fixture| {
                let (heading, selector, button) = fixture.control(cx);
                CardScroll::reveal_group(
                    v_flex()
                        .debug_selector(|| "settings-tour-group-1".into())
                        .gap(Space::S8.rems(cx))
                        .child(
                            SectionHeader::new(heading)
                                .debug_selector("settings-tour-group-1-heading"),
                        )
                        .child(
                            h_flex().child(CardScroll::focus_target(
                                gpui::div()
                                    .flex()
                                    .self_start()
                                    .debug_selector(|| selector.to_owned())
                                    .child(button)
                                    .into_any_element(),
                            )),
                        ),
                )
            }))
    }
}
