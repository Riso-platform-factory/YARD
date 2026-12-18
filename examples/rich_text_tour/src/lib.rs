//! Review cases for styled, linked, and selectable rich text.

#![cfg(feature = "dev")]

use gpui::{
    App, AppContext, Context, Entity, Focusable, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Render, SharedString, Styled, Window, div,
};
use yard_shell::Extension;
use yard_ui::{
    Card, CardScroll, Headline, HeadlineSize, RichText, SectionHeader, SelectableRichText, Space,
    Span, StatusLine, TextColor, v_flex,
};

const VARIABLE: &str = "RICH_TEXT_TOUR";
const HTTPS: &str = "https://example.com/";
const MAILTO: &str = "mailto:yard-tour@example.com";

#[derive(Clone, Copy)]
enum Case {
    Spans,
    Links,
    Truncate,
    Selectable,
}

pub fn init(cx: &mut App, extension: &Extension) {
    let owner = extension.clone();
    crate::tour_page::register(
        cx,
        extension,
        "rich_text_tour",
        "Rich text",
        "RICH_TEXT_TOUR",
        &["spans", "links", "truncate", "selectable"],
        move |_selected_case, _window, cx| {
            let extension = &owner;

            let value = std::ffi::OsString::from(_selected_case);
            let case = match value.to_str() {
                Some("spans") => Case::Spans,
                Some("links") => Case::Links,
                Some("truncate") => Case::Truncate,
                Some("selectable") => Case::Selectable,
                _ => {
                    log::warn!("Unknown {VARIABLE} case");
                    tracing::warn!("unknown rich text tour case");
                    return None;
                }
            };

            let _group = tracing::info_span!("rich-text-tour-init").entered();
            let owner = extension.clone();
            let view: gpui::AnyView = {
                let card = cx.new(|cx| Tour::new(case, owner.clone(), _window, cx));
                cx.new(|_| CardScroll::new(card).with_title(|_| "Rich text".into()))
                    .into()
            };

            tracing::debug!("placed the rich text tour card");
            Some(view)
        },
    );
}

struct Tour {
    case: Case,
    extension: Extension,
    selectable: Option<Entity<SelectableRichText>>,
    status: [Option<SharedString>; 2],
}

impl Tour {
    fn new(case: Case, extension: Extension, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let selectable = matches!(case, Case::Selectable).then(|| {
            let tour = cx.weak_entity();
            let opener = extension.clone();
            cx.new(|cx| {
                SelectableRichText::new(selectable_content(), window, cx)
                    .label("Selectable sample")
                    .on_link(move |url, _, cx| {
                        let _ = opener.open_url(url, cx);
                    })
                    .on_copy(move |text, cx| {
                        let count = text.chars().count();
                        let status = match text.split_whitespace().next() {
                            Some(word) => {
                                let preview: String = word.chars().take(16).collect();
                                format!("Copied {count} characters. Starts with ‘{preview}’.")
                            }
                            None => format!("Copied {count} whitespace characters."),
                        };
                        let _ = tour.update(cx, |tour, cx| {
                            tour.status[0] = Some(status.into());
                            cx.notify();
                        });
                    })
            })
        });
        Self {
            case,
            extension,
            selectable,
            status: [None, None],
        }
    }

    fn link_sample(&self, text: RichText, group: usize, cx: &Context<Self>) -> RichText {
        let extension = self.extension.clone();
        let tour = cx.weak_entity();
        text.on_link(move |url, _, cx| {
            let status = match extension.open_url(url, cx) {
                Ok(()) if url == MAILTO => "Sent to the mail app.".into(),
                Ok(()) => "Sent to the browser.".into(),
                Err(error) => format!("Link refused ({error})."),
            };
            let _ = tour.update(cx, |tour, cx| {
                tour.status[group] = Some(status.into());
                cx.notify();
            });
        })
    }

    fn group(
        index: usize,
        heading: &'static str,
        sample: impl IntoElement,
        status: impl Into<SharedString>,
        cx: &App,
    ) -> impl IntoElement {
        let selector = format!("rich-text-tour-group-{index}");
        let heading_selector = [
            "rich-text-tour-group-0-heading",
            "rich-text-tour-group-1-heading",
            "rich-text-tour-group-2-heading",
        ][index];
        let status_selector = format!("{selector}-status");
        CardScroll::reveal_group(
            v_flex()
                .debug_selector(move || selector)
                .gap(Space::S8.rems(cx))
                .child(SectionHeader::new(heading).debug_selector(heading_selector))
                .child(CardScroll::focus_target(sample))
                .child(
                    div()
                        .debug_selector(move || status_selector)
                        .child(StatusLine::new(status).id(("rich-text-status", index))),
                ),
        )
    }

    fn links(&self, cx: &Context<Self>) -> [impl IntoElement; 2] {
        let allowed = RichText::new()
            .id("rich-text-tour-links-allowed")
            .link("Open website", HTTPS)
            .text(" or ")
            .link("Open email", MAILTO)
            .text(".");
        let refused = RichText::new()
            .id("rich-text-tour-links-refused")
            .link("JavaScript", "javascript:void(0)")
            .text(", ")
            .link("Local file", "file:///tmp/yard-rich/sample.txt")
            .text(", or ")
            .link("URL with credentials", "https://tour:sample@example.com/")
            .text(".");
        [
            Self::group(
                0,
                "Allowed links",
                self.link_sample(allowed, 0, cx),
                self.status[0].clone().unwrap_or("Choose a link.".into()),
                cx,
            ),
            Self::group(
                1,
                "Refused links",
                self.link_sample(refused, 1, cx),
                self.status[1].clone().unwrap_or("Choose a link.".into()),
                cx,
            ),
        ]
    }

    fn truncation(&self, cx: &Context<Self>) -> [impl IntoElement; 3] {
        let one_line = RichText::new()
            .id("rich-text-tour-truncate-one")
            .text("This release adds keyboard navigation to the settings editor, restores your open windows, and improves text spacing for compact layouts.")
            .truncate();
        let link = RichText::new()
            .id("rich-text-tour-truncate-link")
            .text("Read the ")
            .link(
                "guide to keyboard navigation, finding commands, arranging your workspace, restoring windows, choosing a theme, changing the display size, and making the most of your accessibility preferences across all your devices",
                HTTPS,
            )
            .text(" or ")
            .link("send feedback", MAILTO)
            .text(".")
            .max_lines(2);
        let opener = self.extension.clone();
        let link = link.on_link(move |url, _, cx| {
            let _ = opener.open_url(url, cx);
        });
        let code = RichText::new()
            .id("rich-text-tour-truncate-code")
            .text("Check the workspace with ")
            .code("cargo test --workspace --all-features --all-targets --no-fail-fast --exclude rich_text_tour --exclude data_table_tour --exclude external_open_tour --exclude keyboard_nav_tour --exclude keyboard_layout_tour")
            .text(".")
            .max_lines(3);
        [
            Self::group(0, "One line", one_line, "The text ends after one line.", cx),
            Self::group(
                1,
                "Two lines with a link",
                link,
                "Only the visible link can receive focus.",
                cx,
            ),
            Self::group(
                2,
                "Three lines with code",
                code,
                "The ellipsis uses the body font.",
                cx,
            ),
        ]
    }

    fn card() -> Card {
        Card::new()
            .id("rich-text-tour-card")
            .debug_selector(|| "rich-text-tour-card".into())
            .flex_none()
            .child(
                div()
                    .debug_selector(|| "rich-text-tour-title".into())
                    .child(Headline::new("Rich text").size(HeadlineSize::Small)),
            )
    }
}

impl Render for Tour {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let card = Self::card();
        match self.case {
            Case::Spans => card.child(Self::group(
                0,
                "Inline styles",
                spans(),
                "Spans follow the active theme and font size.",
                cx,
            )),
            Case::Links => card.children(self.links(cx)),
            Case::Truncate => card.children(self.truncation(cx)),
            Case::Selectable => card.child(Self::group(
                0,
                "Selectable text",
                div()
                    .w_full()
                    .debug_selector(|| "rich-text-tour-selectable".into())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            if let Some(text) = &this.selectable {
                                text.focus_handle(cx).focus(window, cx);
                                cx.stop_propagation();
                            }
                        }),
                    )
                    .children(self.selectable.clone()),
                self.status[0]
                    .clone()
                    .unwrap_or("Nothing copied yet.".into()),
                cx,
            )),
        }
    }
}

fn spans() -> RichText {
    RichText::new()
        .id("rich-text-tour-spans")
        .text("A sentence with ")
        .bold("bold")
        .text(", ")
        .italic("italic")
        .text(", ")
        .bold_italic("bold italic")
        .text(", and ")
        .strikethrough("struck-through")
        .text(" text. Run ")
        .code("cargo test")
        .text(" and look for ")
        .span(Span::new("success").color(TextColor::Success))
        .text(". Tiếng Việt, 中文, and 🦀.") // ui-rules: inline rich text emoji sample
}

fn selectable_content() -> RichText {
    RichText::new()
        .text("Drag across this ")
        .bold("release note")
        .text(" to select words in different styles or across wrapped lines. Run ")
        .code("cargo test")
        .text(" to check the workspace.\n\nRead the ")
        .link("sample guide", HTTPS)
        .text(" or ")
        .link("send feedback", MAILTO)
        .text(". Open the context menu on the selection to copy it, or on a link to copy its address.")
}

#[path = "../../tour_page.rs"]
mod tour_page;
