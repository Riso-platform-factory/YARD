//! Review cases for inline feedback and the window's toast queue.
#![cfg(feature = "dev")]

use gpui::{
    App, AppContext, Context, InteractiveElement, IntoElement, ParentElement, Render, Styled,
    Window, div,
};
use yard_shell::Extension;
use yard_ui::{
    ActionRow, Button, ButtonStyle, Card, CardScroll, Headline, HeadlineSize, IconName,
    SectionHeader, Space, StatusLine, Toast, ToastKind,
    feedback::{Badge, Callout, EmptyState, Progress, ProgressBar, Severity, Spinner},
    v_flex,
};

const VARIABLE: &str = "FEEDBACK_TOUR";
const ADVANCE: &str = "feedback-tour-advance";
const SEND_THREE: &str = "feedback-tour-send-three";
const SEND_FOLLOW_UP: &str = "feedback-tour-send-follow-up";
const SEND_25: &str = "feedback-tour-send-25";
const SEND_PRIORITY: &str = "feedback-tour-send-priority";
const SEND_LONG: &str = "feedback-tour-send-long";
const SUMMARY: &str = "One of the selected files could not be read.";
const DETAILS: &str = "The import stopped while reading the selected archive.\n\
    The archive ends before the last file is complete.\n\
    No files were imported. Your existing files are unchanged.\n\
    Check that the download finished and that you have enough free space.\n\
    If you received the archive from someone else, ask them to send a new copy.\n\
    Select the complete archive and start the import again.";

#[derive(Clone, Copy)]
enum Case {
    Progress,
    Messages,
    Queue,
}

pub fn init(cx: &mut App, extension: &Extension) {
    let owner = extension.clone();
    crate::tour_page::register(
        cx,
        extension,
        "feedback_tour",
        "Feedback",
        "FEEDBACK_TOUR",
        &["progress", "messages", "queue"],
        move |_selected_case, _window, cx| {
            let extension = &owner;

            let value = std::ffi::OsString::from(_selected_case);
            let _span = tracing::info_span!("feedback-tour-init").entered();
            let case = match value.to_str() {
                Some("progress") => Case::Progress,
                Some("messages") => Case::Messages,
                Some("queue") => Case::Queue,
                _ => {
                    log::warn!("Unknown {VARIABLE} case {value:?}");
                    tracing::warn!(variable = VARIABLE, "unknown feedback tour case");
                    return None;
                }
            };
            let extension = extension.clone();
            let owner = extension.clone();
            let view: gpui::AnyView = {
                let tour = cx.new(|_| Tour {
                    case,
                    owner: owner.clone(),
                    completed: 0,
                    callout_action_ran: false,
                    show_details: false,
                    warning_dismissed: false,
                    first_use_started: false,
                });
                cx.new(|_| CardScroll::new(tour).with_title(|_| "Feedback".into()))
                    .into()
            };

            tracing::debug!("placed the feedback tour card");
            Some(view)
        },
    );
}

struct Tour {
    case: Case,
    owner: Extension,
    completed: u32,
    callout_action_ran: bool,
    show_details: bool,
    warning_dismissed: bool,
    first_use_started: bool,
}

fn group(
    index: usize,
    title: &'static str,
    content: impl IntoElement,
    cx: &App,
) -> impl IntoElement {
    let heading = [
        "feedback-tour-group-0-heading",
        "feedback-tour-group-1-heading",
        "feedback-tour-group-2-heading",
    ][index];
    CardScroll::reveal_group(
        v_flex()
            .debug_selector(move || format!("feedback-tour-group-{index}"))
            .gap(Space::S8.rems(cx))
            .child(SectionHeader::new(title).debug_selector(heading))
            .child(content),
    )
}

fn control(id: &'static str, button: Button) -> impl IntoElement {
    CardScroll::focus_target(div().debug_selector(move || id.into()).child(button))
}

fn status(index: usize, text: impl Into<gpui::SharedString>) -> impl IntoElement {
    div()
        .debug_selector(move || format!("feedback-tour-group-{index}-status"))
        .child(StatusLine::new(text).id(("feedback-status", index)))
}

impl Tour {
    fn progress(&self, cx: &Context<Self>) -> impl IntoElement {
        const TOTAL: u32 = 4;
        let tour = cx.weak_entity();
        let advance = Button::new(ADVANCE, "Advance")
            .style(ButtonStyle::Filled)
            .disabled(self.completed == TOTAL)
            .on_click(move |_, cx| {
                let _ = tour.update(cx, |tour, cx| {
                    tour.completed = (tour.completed + 1).min(TOTAL);
                    cx.notify();
                });
            });
        group(
            0,
            "Progress indicators",
            v_flex()
                .gap(Space::S8.rems(cx))
                .child(
                    ProgressBar::new(
                        "feedback-tour-determinate",
                        "Steps completed",
                        Progress::Determinate {
                            value: f64::from(self.completed),
                            max: f64::from(TOTAL),
                        },
                    )
                    .show_percentage(true),
                )
                .child(ActionRow::new().child(control(ADVANCE, advance)))
                .child(ProgressBar::new(
                    "feedback-tour-indeterminate",
                    "Waiting for a total",
                    Progress::Indeterminate,
                ))
                .child(
                    ActionRow::new()
                        .child(Spinner::new("feedback-tour-spinner", "Loading"))
                        .child(Spinner::new("feedback-tour-spinner-small", "Refreshing").small()),
                ),
            cx,
        )
    }

    fn messages(&self, cx: &Context<Self>) -> impl IntoElement {
        let tour = cx.weak_entity();
        let action =
            Button::new("feedback-tour-callout-action", "Run action").on_click(move |_, cx| {
                let _ = tour.update(cx, |tour, cx| {
                    tour.callout_action_ran = true;
                    cx.notify();
                });
            });
        let tour = cx.weak_entity();
        let warning = Callout::new(
            "feedback-tour-warning",
            Severity::Warning,
            "Storage is nearly full",
        )
        .body("Free up space before importing more files.")
        .on_dismiss(move |_, cx| {
            let _ = tour.update(cx, |tour, cx| {
                tour.warning_dismissed = true;
                cx.notify();
            });
        });
        let tour = cx.weak_entity();
        let start = Button::new("feedback-tour-start", "Start").on_click(move |_, cx| {
            let _ = tour.update(cx, |tour, cx| {
                tour.first_use_started = true;
                cx.notify();
            });
        });
        let info = Callout::new("feedback-tour-info", Severity::Info, "Review your files")
            .body("Take a moment to check the files you selected and confirm that they are ready to import.")
            .action(action)
            .announce_politely();
        let action_status = if self.callout_action_ran {
            "Callout action ran"
        } else {
            "Waiting for the callout action"
        };
        let tour = cx.weak_entity();
        let label = if self.show_details {
            "Hide details"
        } else {
            "Show details"
        };
        let details = Button::new("feedback-tour-details", label).on_click(move |_, cx| {
            if let Some(tour) = tour.upgrade() {
                tour.update(cx, |tour, cx| {
                    tour.show_details = !tour.show_details;
                    cx.notify();
                });
            }
        });
        let badges = [
            ("feedback-tour-badge-zero", 0),
            ("feedback-tour-badge-one", 1),
            ("feedback-tour-badge-limit", 99),
            ("feedback-tour-badge-over", 100),
        ];
        v_flex()
            .gap(Space::S12.rems(cx))
            .child(group(
                0,
                "Callouts",
                v_flex()
                    .gap(Space::S8.rems(cx))
                    .child(info)
                    .child(status(0, action_status))
                    .child(Callout::new(
                        "feedback-tour-success",
                        Severity::Success,
                        "Import complete",
                    ))
                    .children((!self.warning_dismissed).then_some(warning))
                    .child(
                        Callout::new("feedback-tour-error", Severity::Error, "Import failed")
                            .body(if self.show_details { DETAILS } else { SUMMARY })
                            .body_max_lines(3)
                            .copyable()
                            .action(details)
                            .announce_urgently(),
                    ),
                cx,
            ))
            .child(group(
                1,
                "Badges",
                ActionRow::new().children(
                    badges
                        .into_iter()
                        .map(|(id, count)| Badge::count(id, count, "items")),
                ),
                cx,
            ))
            .child(group(
                2,
                "Empty states",
                v_flex()
                    .gap(Space::S8.rems(cx))
                    .child(
                        EmptyState::new("feedback-tour-first-use", "Get started")
                            .icon(IconName::Plus)
                            .body("Start an import to add files here.")
                            .button(start),
                    )
                    .children(
                        self.first_use_started
                            .then(|| status(2, "First-use action ran")),
                    )
                    .child(
                        EmptyState::new("feedback-tour-no-results", "No results")
                            .body("Try another search."),
                    ),
                cx,
            ))
    }

    fn queue(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let batch = |id, label, count, error: Option<&'static str>| {
            let owner = self.owner.clone();
            control(
                id,
                Button::new(id, label).on_click(move |window, cx| {
                    let _span = tracing::info_span!("feedback-tour-send-batch", count).entered();
                    for number in 1..=count {
                        owner.show_toast(
                            Toast::new(ToastKind::Info, format!("Feedback toast {number}")),
                            window,
                            cx,
                        );
                    }
                    if let Some(error) = error {
                        owner.show_toast(Toast::new(ToastKind::Error, error), window, cx);
                    }
                }),
            )
        };
        let owner = self.owner.clone();
        let follow_up =
            Button::new(SEND_FOLLOW_UP, "Send with follow-up").on_click(move |window, cx| {
                let _span = tracing::info_span!("feedback-tour-send-with-follow-up").entered();
                let sender = owner.clone();
                owner.show_toast(
                    Toast::new(ToastKind::Info, "Feedback toast with follow-up").action(
                        "Send follow-up",
                        move |window, cx| {
                            let _span =
                                tracing::info_span!("feedback-tour-send-follow-up").entered();
                            sender.show_toast(
                                Toast::new(ToastKind::Info, "Feedback follow-up toast"),
                                window,
                                cx,
                            );
                        },
                    ),
                    window,
                    cx,
                );
            });
        let owner = self.owner.clone();
        let long = Button::new(SEND_LONG, "Send long error").on_click(move |window, cx| {
            let _span = tracing::info_span!("feedback-tour-send-long-error").entered();
            let sender = owner.clone();
            owner.show_toast(
                Toast::new(ToastKind::Error, DETAILS).action("Show summary", move |window, cx| {
                    sender.show_toast(Toast::new(ToastKind::Info, SUMMARY), window, cx);
                }),
                window,
                cx,
            );
        });
        let waiting = yard_shell::toast_waiting_count(window, cx);
        group(
            0,
            "Toast queue",
            v_flex()
                .gap(Space::S8.rems(cx))
                .child(
                    ActionRow::new()
                        .child(batch(SEND_THREE, "Send three", 3, None))
                        .child(control(SEND_FOLLOW_UP, follow_up))
                        .child(batch(SEND_25, "Send 25", 25, None))
                        .child(batch(
                            SEND_PRIORITY,
                            "Send 25 infos and an error",
                            25,
                            Some("Import failed"),
                        ))
                        .child(control(SEND_LONG, long)),
                )
                .child(status(0, format!("Waiting: {waiting}"))),
            cx,
        )
    }
}

impl Render for Tour {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match self.case {
            Case::Progress => self.progress(cx).into_any_element(),
            Case::Messages => self.messages(cx).into_any_element(),
            Case::Queue => self.queue(window, cx).into_any_element(),
        };
        Card::new()
            .id("feedback-tour-card")
            .debug_selector(|| "feedback-tour-card".into())
            .flex_none()
            .child(
                div()
                    .debug_selector(|| "feedback-tour-title".into())
                    .child(Headline::new("Feedback").size(HeadlineSize::Small)),
            )
            .child(content)
    }
}

#[path = "../../tour_page.rs"]
mod tour_page;
