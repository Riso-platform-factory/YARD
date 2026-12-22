//! The Markdown tour.
#![cfg(feature = "dev")]

mod sample;
#[path = "../../tour_page.rs"]
mod tour_page;
use gpui::{
    App, AppContext, Context, Entity, Focusable, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Render, Styled, Task, Window, div,
};
use tracing::Instrument;
use yard_shell::Extension;
use yard_ui::{
    ActionRow, Button, Card, CardScroll, Headline, HeadlineSize, Markdown, SectionHeader, Space,
    StatusLine, v_flex,
};

pub fn init(cx: &mut App, ext: &Extension) {
    yard_ui::bind_rich_text_keys(cx);
    tour_page::register_with(
        cx,
        ext,
        "markdown_tour",
        "Markdown",
        "MARKDOWN_TOUR",
        &["1", "stream", "large"],
        |case, window, cx| {
            if !["1", "stream", "large"].contains(&case) {
                log::warn!("unknown Markdown tour case");
                tracing::warn!("unknown Markdown tour case");
                return None;
            }
            let card = cx.new(|cx| TourCard::new(case, window, cx));
            let view = cx
                .new(|_| CardScroll::new(card.clone()).with_title(|_| "Markdown".into()))
                .into();
            Some(tour_page::Content::holding(
                view,
                card,
                |this, _| {
                    this.stream = None;
                },
                |_, _| {},
            ))
        },
    );
}

struct TourCard {
    case: String,
    view: Entity<Markdown>,
    status: String,
    last_laid_out: usize,
    last_parses: usize,
    stream_start_parses: usize,
    metrics_shown: usize,
    stream: Option<Task<()>>,
    pending_metrics: Option<(usize, usize, usize)>,
}

impl TourCard {
    fn new(case: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let _group = tracing::info_span!("markdown-tour-init").entered();
        let view = cx.new(|cx| {
            Markdown::new(if case == "1" { sample::DOCUMENT } else { "" }, window, cx)
                .label("Markdown document")
        });
        let last_parses = view.read(cx).parses_run();
        if case == "stream" {
            cx.observe(&view, |this, view, cx| {
                let view = view.read(cx);
                let parses = view.parses_run();
                if parses <= this.last_parses {
                    return;
                }
                this.last_parses = parses;
                this.pending_metrics = Some((view.text().len(), this.last_laid_out, parses));
                cx.notify();
            })
            .detach();
        }
        Self {
            case: case.to_owned(),
            view,
            status: "Ready".to_owned(),
            last_laid_out: 0,
            last_parses,
            stream_start_parses: last_parses,
            metrics_shown: 0,
            stream: None,
            pending_metrics: None,
        }
    }
    fn start(&mut self, cx: &mut Context<Self>) {
        let span = tracing::info_span!("markdown-tour-stream");
        span.in_scope(|| self.view.update(cx, |view, cx| view.set_text("", cx)));
        self.stream_start_parses = self.view.read(cx).parses_run();
        self.last_parses = self.stream_start_parses;
        self.metrics_shown = self.stream_start_parses;
        self.pending_metrics = None;
        self.last_laid_out = self.view.read(cx).blocks_laid_out();
        self.status = "Bytes received: 0; parses run: 0; blocks laid out: 0".into();
        self.stream = Some(cx.spawn(async move |this, cx| {
            let stream_span = span.clone();
            let append_span = span.clone();
            async move {
                for chunk in sample::STREAM {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(50))
                        .await;
                    if this
                        .update(cx, |this, cx| {
                            let _stream = append_span.enter();
                            this.view.update(cx, |view, cx| view.append(chunk, cx));
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }
            .instrument(stream_span)
            .await
        }));
        cx.notify();
    }
    fn load(&mut self, cx: &mut Context<Self>) {
        let _group = tracing::info_span!("markdown-tour-large").entered();
        let mut report = String::with_capacity(103000);
        let mut section = 0;
        while report.len() < 100 * 1024 {
            report.push_str(&format!("## Report section {section}\n\nThe report records the progress of the platform. Select this text, copy it, and scroll to inspect the next section. Each paragraph remains readable at a narrow width.\n\n"));
            report.push_str("```rust\nlet section = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20];\n```\n\n| Measure | Value | Detail A | Detail B | Detail C |\n| --- | --- | --- | --- | --- |\n| Result | Ready | Wide report data in first column | Wide report data in second column | Wide report data in third column |\n\n");
            section += 1;
        }
        let bytes = report.len();
        self.view.update(cx, |view, cx| view.set_text(report, cx));
        self.status = format!("Loaded {bytes} bytes");
        cx.notify();
    }
}

impl Render for TourCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some((bytes, before, parses)) = self.pending_metrics.take() {
            let weak = cx.weak_entity();
            window.on_next_frame(move |_, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if parses != this.last_parses || parses <= this.metrics_shown {
                        return;
                    }
                    this.metrics_shown = parses;
                    let view = this.view.read(cx);
                    let laid_out = view.blocks_laid_out().saturating_sub(before);
                    let parses = view.parses_run().saturating_sub(this.stream_start_parses);
                    this.last_laid_out = view.blocks_laid_out();
                    this.status = format!(
                        "Bytes received: {bytes}; parses run: {parses}; blocks laid out: {laid_out}"
                    );
                    cx.notify();
                });
            });
        }
        let weak_stream = cx.weak_entity();
        let weak_load = cx.weak_entity();
        let mut group = v_flex()
            .debug_selector(|| "markdown-tour-group-0".into())
            .gap(Space::S8.rems(cx))
            .child(
                SectionHeader::new(match self.case.as_str() {
                    "stream" => "Stream a reply",
                    "large" => "A long report",
                    _ => "A sample document",
                })
                .debug_selector("markdown-tour-group-0-heading"),
            );
        if self.case == "stream" {
            group = group.child(
                ActionRow::new().child(CardScroll::focus_target(
                    div()
                        .debug_selector(|| "markdown-tour-stream-start".into())
                        .child(
                            Button::new("markdown-tour-stream-start", "Stream a reply").on_click(
                                move |_, cx| {
                                    let _ = weak_stream.update(cx, |this, cx| this.start(cx));
                                },
                            ),
                        ),
                )),
            );
        } else if self.case == "large" {
            group = group.child(
                ActionRow::new().child(CardScroll::focus_target(
                    div()
                        .debug_selector(|| "markdown-tour-large-load".into())
                        .child(
                            Button::new("markdown-tour-large-load", "Load 100 KB").on_click(
                                move |_, cx| {
                                    let _ = weak_load.update(cx, |this, cx| this.load(cx));
                                },
                            ),
                        ),
                )),
            );
        }
        Card::new()
            .debug_selector(|| "markdown-tour-card".into())
            .child(
                div().debug_selector(|| "markdown-tour-title".into()).child(
                    Headline::new("Markdown")
                        .id("markdown-tour-title")
                        .size(HeadlineSize::Small),
                ),
            )
            .child(CardScroll::reveal_group(
                group
                    .child(
                        div()
                            .debug_selector(|| "markdown-tour-group-0-status".into())
                            .child(
                                StatusLine::new(self.status.clone())
                                    .id("markdown-tour-group-0-status"),
                            ),
                    )
                    .child(
                        div()
                            .id("markdown-tour-view")
                            .debug_selector(|| "markdown-tour-view".into())
                            .w_full()
                            .min_w_0()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    this.view.focus_handle(cx).focus(window, cx);
                                    cx.stop_propagation();
                                }),
                            )
                            .child(CardScroll::focus_target(self.view.clone())),
                    ),
            ))
    }
}
