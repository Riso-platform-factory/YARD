//! The cache-dir tour, loaded as `cache_tour` in `cargo run -p yard dev`.
//! Without `CACHE_TOUR` it contributes nothing. With `CACHE_TOUR=1` it writes
//! `hello.txt` into its cache folder and shows a card with the folder's path
//! and a button that reveals it.

#![cfg(feature = "dev")]

use gpui::{
    App, AppContext, Context, InteractiveElement, IntoElement, ParentElement, Render, Styled,
    Window, div,
};
use std::path::PathBuf;
use yard_shell::Extension;
use yard_ui::{
    ActionRow, Button, Card as TourCard, CardScroll, Headline, HeadlineSize, Label, SectionHeader,
    Space, StatusLine, v_flex,
};

pub fn init(cx: &mut App, ext: &Extension) {
    if std::env::var("CACHE_TOUR").as_deref() != Ok("1") {
        return;
    }
    let _group = tracing::info_span!("cache-tour-init").entered();
    let (dir, written) = match ext.cache_dir(cx) {
        Ok(dir) => {
            let file = dir.join("hello.txt");
            let written = match std::fs::write(&file, "Hello from the cache tour.\n") {
                Ok(()) => {
                    tracing::debug!(path = %file.display(), "wrote hello.txt");
                    "hello.txt written".to_owned()
                }
                Err(error) => {
                    log::warn!("could not write {}: {error}", file.display());
                    format!("hello.txt not written: {error}")
                }
            };
            (Some(dir), written)
        }
        // The shell already logged why; the card shows it.
        Err(error) => (None, format!("No cache folder: {error}")),
    };
    let extension = ext.clone();
    ext.register(cx, "cache_tour.card", &[], move |_, _, _, cx| {
        let card = cx.new(|_| Card {
            extension: extension.clone(),
            dir: dir.clone(),
            written: written.clone(),
            result: String::new(),
        });
        cx.new(|_| CardScroll::new(card).with_title(|_| "Cache folder".into()))
            .into()
    });
    ext.register_title::<CardScroll>(cx, "cache_tour.card");
    ext.place_root(cx, "cache-tour-card", "cache_tour.card");
    tracing::debug!("placed the cache tour card");
}

struct Card {
    extension: Extension,
    dir: Option<PathBuf>,
    written: String,
    result: String,
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.weak_entity();
        TourCard::new()
            .id("cache-tour")
            .debug_selector(|| "cache-tour-card".into())
            .child(
                div()
                    .debug_selector(|| "cache-tour-title".into())
                    .child(Headline::new("Cache folder").size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "cache-tour-group-0".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Sample file")
                            .debug_selector("cache-tour-group-0-heading"),
                    )
                    .children(
                        self.dir
                            .as_ref()
                            .map(|dir| Label::new(dir.display().to_string())),
                    )
                    .children(self.dir.is_some().then(|| {
                        ActionRow::new().child(CardScroll::focus_target(
                            Button::new("reveal-cache", "Reveal").on_click(move |_, cx| {
                                let _ = view.update(cx, |card, cx| {
                                    let Some(dir) = card.dir.clone() else {
                                        return;
                                    };
                                    card.result = match card.extension.reveal_path(&dir, cx) {
                                        Ok(()) => "revealed".into(),
                                        Err(error) => error.to_string(),
                                    };
                                    cx.notify();
                                });
                            }),
                        ))
                    }))
                    .child(
                        div()
                            .debug_selector(|| "cache-tour-group-0-status".into())
                            .child(StatusLine::new(self.written.clone())),
                    )
                    .children(
                        (!self.result.is_empty()).then(|| StatusLine::new(self.result.clone())),
                    ),
            ))
    }
}
