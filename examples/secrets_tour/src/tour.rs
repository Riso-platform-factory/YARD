use gpui::{
    App, AppContext, Context, InteractiveElement, IntoElement, ParentElement, Render, Styled,
    Window, div,
};
use std::{cell::Cell, rc::Rc};
use tracing::Instrument as _;
use yard_shell::{Extension, MAX_SECRET_BYTES, SecretError};
use yard_ui::{
    ActionRow, Button, Card as TourCard, CardScroll, Headline, HeadlineSize, SectionHeader, Space,
    StatusLine, v_flex,
};

const KEY: &str = "tour-key";
const FIRST_VALUE: &[u8] = b"first tour value";
const SECOND_VALUE: &[u8] = b"replacement tour value";

pub fn init(cx: &mut App, ext: &Extension) {
    if std::env::var("SECRETS_TOUR").as_deref() != Ok("1") {
        return;
    }

    let span = tracing::info_span!("secrets-tour-init");
    let _group = span.enter();
    let cleanup = ext.delete_secret(KEY, cx);
    let extension = ext.clone();
    let wrote_secret = Rc::new(Cell::new(false));
    let wrote_before_quit = wrote_secret.clone();
    cx.on_app_quit(move |cx| {
        let cleanup = wrote_before_quit
            .get()
            .then(|| extension.delete_secret(KEY, cx));
        async move {
            if let Some(cleanup) = cleanup {
                let _ = cleanup.await;
            }
        }
    })
    .detach();

    let card = cx.new(|_| Card {
        extension: ext.clone(),
        wrote_secret,
        status: "Deleting any existing tour entry…".into(),
        pending: true,
        diagnostic: false,
    });
    let view = card.downgrade();
    ext.register(cx, "secrets_tour.card", &[], move |_, _, _, cx| {
        cx.new(|_| CardScroll::new(card.clone()).with_title(|_| "Secrets".into()))
            .into()
    });
    ext.register_title::<CardScroll>(cx, "secrets_tour.card");
    ext.place_root(cx, "secrets-tour-card", "secrets_tour.card");
    tracing::debug!("placed the secrets tour card");

    let init_group = span.clone();
    cx.spawn(async move |cx| {
        async move {
            let status = match cleanup.await {
                Ok(()) => String::new(),
                Err(error) => format!("Startup cleanup · {}", error_text(error)),
            };
            let _ = view.update(cx, |card, cx| card.finish(status, cx));
        }
        .instrument(init_group)
        .await;
    })
    .detach();
}

#[derive(Clone, Copy)]
enum Action {
    Set,
    Get,
    Overwrite,
    Delete,
    Oversized,
    InvalidKey,
}

impl Action {
    fn run(self, card: &mut Card, cx: &mut Context<Card>) {
        if card.pending {
            return;
        }
        card.pending = true;
        card.diagnostic = matches!(self, Self::Oversized | Self::InvalidKey);
        card.status = "Working…".into();
        cx.notify();

        let extension = &card.extension;
        if matches!(self, Self::Get) {
            let task = extension.get_secret(KEY, cx);
            cx.spawn(async move |view, cx| {
                let status = match task.await {
                    Ok(Some(secret)) => match secret.expose_str() {
                        Ok(text) => format!("{} bytes · {text}", secret.expose().len()),
                        Err(_) => format!("{} bytes · invalid UTF-8", secret.expose().len()),
                    },
                    Ok(None) => "no entry".into(),
                    Err(error) => error_text(error),
                };
                let _ = view.update(cx, |card, cx| card.finish(status, cx));
            })
            .detach();
            return;
        }

        let task = match self {
            Self::Set => extension.set_secret(KEY, FIRST_VALUE, cx),
            Self::Overwrite => extension.set_secret(KEY, SECOND_VALUE, cx),
            Self::Delete => extension.delete_secret(KEY, cx),
            Self::Oversized => extension.set_secret(KEY, &[b'x'; MAX_SECRET_BYTES + 1], cx),
            Self::InvalidKey => extension.set_secret("bad key!", FIRST_VALUE, cx),
            Self::Get => unreachable!(),
        };
        let wrote_secret = card.wrote_secret.clone();
        cx.spawn(async move |view, cx| {
            let status = match task.await {
                Ok(()) => {
                    match self {
                        Self::Set | Self::Overwrite => wrote_secret.set(true),
                        Self::Delete => wrote_secret.set(false),
                        _ => {}
                    }
                    "Ok".into()
                }
                Err(error) => error_text(error),
            };
            let _ = view.update(cx, |card, cx| card.finish(status, cx));
        })
        .detach();
    }
}

fn error_text(error: SecretError) -> String {
    format!("{error:?} · {error}")
}

struct Card {
    extension: Extension,
    wrote_secret: Rc<Cell<bool>>,
    status: String,
    pending: bool,
    diagnostic: bool,
}

impl Card {
    fn finish(&mut self, status: String, cx: &mut Context<Self>) {
        self.pending = false;
        self.status = status;
        cx.notify();
    }
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.weak_entity();
        let [set, get, overwrite, delete, oversized, invalid] = [
            ("secrets-tour-set", "Set", Action::Set),
            ("secrets-tour-get", "Get", Action::Get),
            ("secrets-tour-overwrite", "Overwrite", Action::Overwrite),
            ("secrets-tour-delete", "Delete", Action::Delete),
            (
                "secrets-tour-oversized",
                "Set 2561 bytes",
                Action::Oversized,
            ),
            (
                "secrets-tour-invalid",
                "Set invalid key",
                Action::InvalidKey,
            ),
        ]
        .map(|(id, label, action)| {
            let view = view.clone();
            Button::new(id, label)
                .disabled(self.pending)
                .on_click(move |_, cx| {
                    let _ = view.update(cx, |card, cx| action.run(card, cx));
                })
        });

        let storage = [set, get, overwrite, delete];
        let validation = [oversized, invalid];
        TourCard::new()
            .debug_selector(|| "secrets-tour-card".into())
            .child(
                div()
                    .debug_selector(|| "secrets-tour-title".into())
                    .child(Headline::new("Secrets").size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "secrets-tour-group-0".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Secret storage")
                            .debug_selector("secrets-tour-group-0-heading"),
                    )
                    .child(ActionRow::new().children(storage.map(CardScroll::focus_target)))
                    .children((!self.diagnostic).then(|| {
                        div()
                            .debug_selector(|| "secrets-tour-group-0-status".into())
                            .child(StatusLine::new(
                                if self.status.is_empty() {
                                    "Ready"
                                } else {
                                    &self.status
                                }
                                .to_owned(),
                            ))
                    })),
            ))
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "secrets-tour-group-1".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Validation")
                            .debug_selector("secrets-tour-group-1-heading"),
                    )
                    .child(ActionRow::new().children(validation.map(CardScroll::focus_target)))
                    .children(self.diagnostic.then(|| {
                        div()
                            .debug_selector(|| "secrets-tour-group-1-status".into())
                            .child(StatusLine::new(self.status.clone()))
                    })),
            ))
    }
}
