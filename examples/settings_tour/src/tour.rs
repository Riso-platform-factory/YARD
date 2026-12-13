use gpui::{
    App, AppContext, Context, InteractiveElement, IntoElement, ParentElement, Render, Styled,
    Window, div,
};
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
}

pub fn init(cx: &mut App, ext: &yard_shell::Extension) {
    let case = std::env::var("SETTINGS_TOUR").unwrap_or_default();
    if case.is_empty() {
        return;
    }
    let _group = tracing::info_span!("settings-tour", case).entered();
    let show_card = matches!(case.as_str(), "card" | "guest" | "twice");
    let show_card = show_card || case == "write";
    match case.as_str() {
        _ if show_card => {
            ext.register_settings::<TourSettings>(cx);
            let write = case == "write";
            ext.register(cx, "settings_tour.card", &[], move |_, _, _, cx| {
                let card = cx.new(|cx| {
                    let card = cx.weak_entity();
                    let subscription = yard_settings::observe::<TourSettings>(cx, move |cx| {
                        let _ = card.update(cx, |_, cx| cx.notify());
                    });
                    Card {
                        write,
                        _subscription: subscription,
                    }
                });
                cx.new(|_| CardScroll::new(card).with_title(|_| "Settings".into()))
                    .into()
            });
            ext.register_title::<CardScroll>(cx, "settings_tour.card");
            if case == "twice" {
                ext.register_settings::<TourSettings>(cx);
            }
            ext.place_root(cx, "root", "settings_tour.card");
        }
        _ => log::warn!(
            "unknown SETTINGS_TOUR case {case:?}; known cases: card, guest, twice, write, themes"
        ),
    }
}

pub fn guest_init(cx: &mut App, ext: &yard_shell::Extension) {
    let case = std::env::var("SETTINGS_TOUR").unwrap_or_default();
    if case != "guest" {
        return;
    }
    let _group = tracing::info_span!("settings-guest", case).entered();
    ext.register_settings::<TourSettings>(cx);
}

struct Card {
    write: bool,
    _subscription: gpui::Subscription,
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
                    .children(self.write.then(|| {
                        let size = settings.size;
                        h_flex().child(CardScroll::focus_target(
                            Button::new("size-plus-one", "size +1").on_click(move |_, cx| {
                                yard_settings::write::<TourSettings>(
                                    cx,
                                    "size",
                                    serde_json::json!(size + 1),
                                );
                            }),
                        ))
                    }))
                    .child(
                        div()
                            .debug_selector(|| "settings-tour-group-0-status".into())
                            .child(StatusLine::new(format!("size: {}", settings.size))),
                    )
                    .child(StatusLine::new(format!("enabled: {}", settings.enabled))),
            ))
            .children(self.write.then(|| {
                CardScroll::reveal_group(
                    v_flex()
                        .debug_selector(|| "settings-tour-group-1".into())
                        .gap(Space::S8.rems(cx))
                        .child(
                            SectionHeader::new("Invalid write")
                                .debug_selector("settings-tour-group-1-heading"),
                        )
                        .child(h_flex().child(CardScroll::focus_target(
                            Button::new("wrong-type", "wrong type").on_click(|_, cx| {
                                yard_settings::write::<TourSettings>(
                                    cx,
                                    "size",
                                    serde_json::json!("big"),
                                );
                            }),
                        ))),
                )
            }))
    }
}
