use gpui::{
    App, AppContext, Context, InteractiveElement, IntoElement, ParentElement, Render, Styled,
    Window, div,
};
use std::time::Instant;
use tracing::Instrument as _;
use yard_shell::{
    Extension,
    yard_http::{
        http_client::{AsyncBody, HttpClient as _},
        read_limited,
    },
};
use yard_ui::{
    ActionRow, Button, Card as TourCard, CardScroll, Headline, HeadlineSize, SectionHeader, Space,
    StatusLine, v_flex,
};

pub fn init(cx: &mut App, ext: &Extension) {
    let owner = ext.clone();
    crate::tour_page::register_with(
        cx,
        ext,
        "http_tour",
        "HTTP",
        "HTTP_TOUR",
        &[
            "https://example.com/",
            "https://httpbin.org/redirect-to?url=http%3A%2F%2Fexample.com%2F",
            "http://127.0.0.1:8000/",
        ],
        move |_selected_case, _window, cx| {
            let ext = &owner;

            let url = _selected_case.to_owned();
            if url.is_empty() {
                return None;
            }
            let _group = tracing::info_span!("http-tour-init").entered();
            let extension = ext.clone();
            let (view, card): (gpui::AnyView, _) = {
                let card = cx.new(|_| Card {
                    extension: extension.clone(),
                    url: url.clone(),
                    status: String::new(),
                    pending: false,
                    request: None,
                });
                let view = cx
                    .new(|_| CardScroll::new(card.clone()).with_title(|_| "HTTP".into()))
                    .into();
                (view, card)
            };

            tracing::debug!("placed the HTTP tour card");
            Some(crate::tour_page::Content::holding(
                view,
                card,
                |card, _| {
                    card.request = None;
                    if card.pending {
                        card.status = "Cancelled".into();
                    }
                    card.pending = false;
                },
                |_, _| {},
            ))
        },
    );
}

struct Card {
    extension: Extension,
    url: String,
    status: String,
    pending: bool,
    request: Option<gpui::Task<()>>,
}

impl Card {
    fn fetch(&mut self, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        let span = tracing::info_span!("http-tour-fetch");
        let _group = span.enter();
        let http = self.extension.http_client(cx);
        let url = self.url.clone();
        self.status = "Fetching…".into();
        self.pending = true;
        cx.notify();

        let task = cx.background_spawn(
            async move {
                let started = Instant::now();
                let result = async {
                    let response = http.get(&url, AsyncBody::empty(), true).await?;
                    let status = response.status();
                    read_limited(response, 1 << 20)
                        .await
                        .map(|body| (status, body.len()))
                }
                .await;
                let elapsed_ms = started.elapsed().as_millis();
                tracing::debug!(ok = result.is_ok(), "fetch finished");
                match result {
                    Ok((status, bytes)) => format!("{status} · {bytes} bytes · {elapsed_ms} ms"),
                    Err(error) => format!("{error} · {elapsed_ms} ms"),
                }
            }
            .instrument(span.clone()),
        );
        self.request = Some(cx.spawn(async move |view, cx| {
            let status = task.await;
            let _ = view.update(cx, |card, cx| {
                card.pending = false;
                card.status = status;
                cx.notify();
            });
        }));
    }
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.weak_entity();
        TourCard::new()
            .debug_selector(|| "http-tour-card".into())
            .child(
                div()
                    .debug_selector(|| "http-tour-title".into())
                    .child(Headline::new("HTTP").size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "http-tour-group-0".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Request").debug_selector("http-tour-group-0-heading"),
                    )
                    .child(
                        ActionRow::new().child(CardScroll::focus_target(
                            div()
                                .flex()
                                .self_start()
                                .debug_selector(|| "http-tour-fetch".into())
                                .child(
                                    Button::new("http-tour-fetch", "Fetch")
                                        .disabled(self.pending)
                                        .on_click(move |_, cx| {
                                            let _ = view.update(cx, |card, cx| card.fetch(cx));
                                        }),
                                ),
                        )),
                    )
                    .child(
                        div()
                            .debug_selector(|| "http-tour-group-0-status".into())
                            .child(StatusLine::new(
                                if self.status.is_empty() {
                                    "Ready to fetch"
                                } else {
                                    self.status.as_str()
                                }
                                .to_owned(),
                            )),
                    ),
            ))
    }
}
