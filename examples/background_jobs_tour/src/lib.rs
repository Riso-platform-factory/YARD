//! Review cases for the shell's background jobs.
#![cfg(feature = "dev")]

use futures::{
    future::{Either, pending, select},
    pin_mut,
};
use gpui::{
    App, AppContext, BackgroundExecutor, Context, Global, InteractiveElement, IntoElement,
    ParentElement, Render, SharedString, Styled, Window, div,
};
use std::time::Duration;
use yard_shell::{Extension, JobContext, JobError, JobResult, JobSpec, Progress};
use yard_ui::{
    ActionRow, Button, Card, CardScroll, Headline, HeadlineSize, SectionHeader, Space, StatusLine,
    v_flex,
};

const VARIABLE: &str = "BACKGROUND_JOBS_TOUR";
const CANCELLATION_DELAY: Duration = Duration::from_millis(750);

struct Peer(Extension);
impl Global for Peer {}

#[derive(Default)]
struct Jobs(Vec<yard_shell::JobHandle>);
impl Global for Jobs {}

pub fn peer(cx: &mut App, extension: &Extension) {
    cx.set_global(Peer(extension.clone()));
}

pub fn init(cx: &mut App, extension: &Extension) {
    let owner = extension.clone();
    crate::tour_page::register_with(
        cx,
        extension,
        "background_jobs_tour",
        "Background jobs",
        "BACKGROUND_JOBS_TOUR",
        &["progress", "many", "failure", "quit"],
        move |_selected_case, _window, cx| {
            let extension = &owner;

            let value = std::ffi::OsString::from(_selected_case);
            let _span = tracing::info_span!("background-jobs-tour-init").entered();
            let groups: &[(&'static str, &[Action])] = match value.to_str() {
                Some("progress") => &[("Progress", &[Action::Known, Action::Unknown])],
                Some("many") => &[("Queue and cancellation", &[Action::Many])],
                Some("failure") => &[("Failure", &[Action::Failing])],
                Some("quit") => &[
                    ("Quitting with jobs", &[Action::Short, Action::Slow]),
                    ("Timeout", &[Action::Never]),
                ],
                _ => {
                    log::warn!("Unknown {VARIABLE} case");
                    tracing::warn!(variable = VARIABLE, "unknown background jobs tour case");
                    return None;
                }
            };
            let owner = extension.clone();
            let view: gpui::AnyView = {
                let card = cx.new(|_| Tour {
                    owner: owner.clone(),
                    groups: groups
                        .iter()
                        .map(|&(heading, actions)| Group {
                            heading,
                            actions,
                            status: "No jobs submitted".into(),
                        })
                        .collect(),
                });
                cx.new(|_| CardScroll::new(card).with_title(|_| "Background jobs".into()))
                    .into()
            };

            tracing::debug!("placed the background jobs tour card");
            Some(crate::tour_page::Content::case_action(
                view,
                |cx| {
                    for job in cx.default_global::<Jobs>().0.drain(..) {
                        job.cancel();
                    }
                },
                |_| {},
            ))
        },
    );
}

struct Tour {
    owner: Extension,
    groups: Vec<Group>,
}

struct Group {
    heading: &'static str,
    actions: &'static [Action],
    status: SharedString,
}

impl Render for Tour {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        Card::new()
            .id("background-jobs-tour-card")
            .debug_selector(|| "background-jobs-tour-card".into())
            .flex_none()
            .child(
                div()
                    .debug_selector(|| "background-jobs-tour-title".into())
                    .child(Headline::new("Background jobs").size(HeadlineSize::Small)),
            )
            .children(self.groups.iter().enumerate().map(|(index, group)| {
                let controls = group.actions.iter().map(|&action| {
                    let (id, label) = action.control();
                    let tour = cx.weak_entity();
                    CardScroll::focus_target(div().debug_selector(move || id.into()).child(
                        Button::new(id, label).on_click(move |_, cx| {
                            let _ = tour.update(cx, |tour, cx| {
                                tour.groups[index].status = action.submit(&tour.owner, cx);
                                cx.notify();
                            });
                        }),
                    ))
                });
                let heading_selector = [
                    "background-jobs-tour-group-0-heading",
                    "background-jobs-tour-group-1-heading",
                ][index];
                CardScroll::reveal_group(
                    v_flex()
                        .debug_selector(move || format!("background-jobs-tour-group-{index}"))
                        .gap(Space::S8.rems(cx))
                        .child(SectionHeader::new(group.heading).debug_selector(heading_selector))
                        .child(ActionRow::new().children(controls))
                        .child(
                            div()
                                .debug_selector(move || {
                                    format!("background-jobs-tour-group-{index}-status")
                                })
                                .child(
                                    StatusLine::new(group.status.clone())
                                        .id(("background-jobs-status", index)),
                                ),
                        ),
                )
            }))
    }
}

#[derive(Clone, Copy)]
enum Action {
    Known,
    Unknown,
    Many,
    Failing,
    Short,
    Slow,
    Never,
}

impl Action {
    fn control(self) -> (&'static str, &'static str) {
        match self {
            Self::Known => ("background-jobs-tour-start-known", "Start known progress"),
            Self::Unknown => (
                "background-jobs-tour-start-unknown",
                "Start unknown progress",
            ),
            Self::Many => ("background-jobs-tour-start-ten", "Start ten jobs"),
            Self::Failing => ("background-jobs-tour-start-failing", "Start a failing job"),
            Self::Short => ("background-jobs-tour-start-short", "Start a short job"),
            Self::Slow => (
                "background-jobs-tour-start-slow",
                "Start a slow-to-cancel job",
            ),
            Self::Never => (
                "background-jobs-tour-start-never",
                "Start a job that never stops",
            ),
        }
    }

    fn submit(self, owner: &Extension, cx: &mut App) -> SharedString {
        if matches!(self, Self::Many) {
            let Some(peer) = cx.try_global::<Peer>().map(|peer| peer.0.clone()) else {
                return "The second tour extension is unavailable".into();
            };
            for number in 1..=10 {
                let extension = if number % 2 == 1 { owner } else { &peer };
                let spec = JobSpec::new("burst", format!("Counting job {number}"));
                if let Err(error) = self.start(extension, cx, spec) {
                    let submitted = number - 1;
                    return format!("Submitted {submitted} of 10 jobs. {error}").into();
                }
            }
            return "Submitted 10 jobs".into();
        }

        let (operation, title) = match self {
            Self::Known => ("known-progress", "Known progress"),
            Self::Unknown => ("unknown-progress", "Unknown progress"),
            Self::Failing => ("read-report", "Failing job"),
            Self::Short => ("short", "Short job"),
            Self::Slow => ("slow-cancellation", "Slow-to-cancel job"),
            Self::Never => ("never-ending", "Job that never stops"),
            Self::Many => unreachable!("burst submitted separately"),
        };
        match self.start(owner, cx, JobSpec::new(operation, title)) {
            Ok(()) => "Submitted one job".into(),
            Err(error) => error.to_string().into(),
        }
    }

    fn start(self, owner: &Extension, cx: &mut App, spec: JobSpec) -> Result<(), JobError> {
        let executor = cx.background_executor().clone();
        let job = owner.start_job(cx, spec, move |job| self.run(job, executor))?;
        cx.default_global::<Jobs>().0.push(job.handle());
        Ok(())
    }

    async fn run(self, job: JobContext, executor: BackgroundExecutor) -> JobResult<()> {
        let (steps, interval) = match self {
            Self::Known => (10, Duration::from_millis(600)),
            Self::Unknown => (10, Duration::from_millis(800)),
            Self::Many => (15, Duration::from_secs(1)),
            Self::Failing => (1, Duration::from_millis(500)),
            Self::Short => (1, Duration::from_secs(8)),
            Self::Slow => (1, Duration::from_secs(5)),
            Self::Never => return pending().await,
        };
        let token = job.cancellation_token();
        for completed in 0..steps {
            if matches!(self, Self::Known) {
                job.status(format!("Completed {completed} of {steps} steps"));
                job.progress(Progress::Determinate {
                    completed: f64::from(completed),
                    total: f64::from(steps),
                });
            }
            let cancelled = token.cancelled();
            pin_mut!(cancelled);
            if let Either::Left(_) = select(cancelled, executor.timer(interval)).await {
                if matches!(self, Self::Many | Self::Slow) {
                    executor.timer(CANCELLATION_DELAY).await;
                }
                return JobResult::Cancelled;
            }
        }
        if matches!(self, Self::Failing) {
            let report = std::env::temp_dir()
                .join(format!("yard-background-jobs-tour-{}", std::process::id()))
                .join("report.txt");
            #[allow(
                clippy::disallowed_methods,
                reason = "runs on the job's background executor"
            )]
            if let Err(error) = std::fs::read(report) {
                job.failure_message(match error.kind() {
                    std::io::ErrorKind::NotFound => {
                        "Could not find report.txt. Check the file name and try again."
                    }
                    _ => "Could not read report.txt. Check that you have permission to open it.",
                });
                return JobResult::Failed(error.into());
            }
        }
        JobResult::Ok(())
    }
}

#[path = "../../tour_page.rs"]
mod tour_page;
