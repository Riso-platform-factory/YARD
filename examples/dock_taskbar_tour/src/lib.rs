//! Exercises the dev Dock and taskbar APIs.
#![cfg(feature = "dev")]

use gpui::{
    AnyElement, App, AppContext as _, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Task, Window, div,
};
use std::time::Duration;
use yard_shell::{
    DockAttentionRequest, DockAttentionResult, DockTaskbarResult, Extension, TaskbarProgress,
};
use yard_ui::{
    ActionRow, Button, Card, CardScroll, Headline, HeadlineSize, SectionHeader, Space, StatusLine,
    v_flex,
};

const VARIABLE: &str = "DOCK_TASKBAR_TOUR";
const ATTENTION_DELAY: Duration = Duration::from_secs(3);
const EXAMPLE_PROGRESS: u8 = 40;

#[derive(Clone, Copy)]
enum Case {
    Badge,
    Progress,
    Attention,
}

#[derive(Clone, Copy)]
enum Action {
    Badge(u32),
    Progress(TaskbarProgress),
    Attention,
    Close,
}

type Control = (&'static str, &'static str, Action);

impl Case {
    fn controls(self) -> (&'static str, &'static [Control]) {
        match self {
            Self::Badge => (
                "Badge",
                &[
                    ("dock-taskbar-tour-badge-clear", "0", Action::Badge(0)),
                    ("dock-taskbar-tour-badge-one", "1", Action::Badge(1)),
                    ("dock-taskbar-tour-badge-many", "120", Action::Badge(120)),
                ],
            ),
            Self::Progress => (
                "Progress",
                &[
                    (
                        "dock-taskbar-tour-progress-none",
                        "None",
                        Action::Progress(TaskbarProgress::None),
                    ),
                    (
                        "dock-taskbar-tour-progress-indeterminate",
                        "Indeterminate",
                        Action::Progress(TaskbarProgress::Indeterminate),
                    ),
                    (
                        "dock-taskbar-tour-progress-normal",
                        "40 %",
                        Action::Progress(TaskbarProgress::Normal(EXAMPLE_PROGRESS)),
                    ),
                    (
                        "dock-taskbar-tour-progress-error",
                        "Error",
                        Action::Progress(TaskbarProgress::Error(EXAMPLE_PROGRESS)),
                    ),
                    (
                        "dock-taskbar-tour-progress-paused",
                        "Paused",
                        Action::Progress(TaskbarProgress::Paused(EXAMPLE_PROGRESS)),
                    ),
                ],
            ),
            Self::Attention => (
                "Attention",
                &[(
                    "dock-taskbar-tour-attention-request",
                    "Request attention in 3 seconds",
                    Action::Attention,
                )],
            ),
        }
    }
}

pub fn init(cx: &mut App, extension: &Extension) {
    let owner = extension.clone();
    crate::tour_page::register_with(
        cx,
        extension,
        "dock_taskbar_tour",
        "Dock and taskbar",
        "DOCK_TASKBAR_TOUR",
        &["badge", "progress", "attention"],
        move |_selected_case, _window, cx| {
            let extension = &owner;

            let value = std::ffi::OsString::from(_selected_case);
            let _group = tracing::info_span!("dock-taskbar-tour-init").entered();
            let case = match value.to_str() {
                Some("badge") => Case::Badge,
                Some("progress") => Case::Progress,
                Some("attention") => Case::Attention,
                _ => {
                    log::warn!("Unknown {VARIABLE} case");
                    tracing::warn!("Unknown {VARIABLE} case");
                    return None;
                }
            };
            let owner = extension.clone();
            let (view, card): (gpui::AnyView, _) = {
                let card = cx.new(|cx| Tour::new(case, owner.clone(), cx));
                let view = cx
                    .new(|_| {
                        CardScroll::new(card.clone()).with_title(|_| "Dock and taskbar".into())
                    })
                    .into();
                (view, card)
            };

            tracing::debug!("placed the Dock and taskbar tour card");
            Some(crate::tour_page::Content::holding(
                view,
                card,
                |tour, cx| tour.close(cx),
                |tour, cx| tour.resume(cx),
            ))
        },
    );
}

struct Tour {
    case: Case,
    owner: Extension,
    closed: bool,
    generation: u64,
    indicator: Option<Action>,
    status: SharedString,
    may_have_indicator: bool,
    write_status: Option<Task<()>>,
    attention_timer: Option<Task<()>>,
    attention_request: Option<DockAttentionRequest>,
}

impl Tour {
    fn new(case: Case, owner: Extension, cx: &mut Context<Self>) -> Self {
        cx.on_release(Self::close).detach();
        cx.on_app_quit(|tour, _| {
            // The shell clears its slots and requests before shutting down the backend.
            tour.closed = true;
            tour.attention_timer = None;
            tour.write_status = None;
            async {}
        })
        .detach();
        Self {
            case,
            owner,
            closed: false,
            generation: 0,
            indicator: None,
            status: "No changes yet".into(),
            may_have_indicator: false,
            write_status: None,
            attention_timer: None,
            attention_request: None,
        }
    }

    fn close(&mut self, cx: &mut App) {
        if self.closed {
            return;
        }
        let _group = tracing::info_span!("dock-taskbar-tour-close").entered();
        self.closed = true;
        self.generation += 1;
        self.attention_timer = None;
        self.write_status = None;
        if self.may_have_indicator {
            // The shell queues this clear after any writes already submitted by the card.
            match self.case {
                Case::Badge => self.owner.set_dock_badge(0, cx).detach(),
                Case::Progress => self
                    .owner
                    .set_taskbar_progress(TaskbarProgress::None, cx)
                    .detach(),
                Case::Attention => {}
            }
        }
        if let Some(request) = self.attention_request.take() {
            self.owner.cancel_dock_attention(request, cx).detach();
        }
        tracing::debug!("closed the Dock and taskbar tour card");
    }

    fn resume(&mut self, cx: &mut Context<Self>) {
        self.closed = false;
        match self.indicator {
            Some(Action::Badge(count)) => {
                let write = self.owner.set_dock_badge(count, cx);
                self.show_write_result("Badge", count == 0, write, cx);
            }
            Some(Action::Progress(progress)) => {
                let write = self.owner.set_taskbar_progress(progress, cx);
                self.show_write_result("Progress", progress == TaskbarProgress::None, write, cx);
            }
            _ => {}
        }
    }

    fn show_write_result(
        &mut self,
        label: &'static str,
        clear: bool,
        write: Task<DockTaskbarResult>,
        cx: &mut Context<Self>,
    ) {
        // Keep cleanup armed while a write that could set the slot is in flight.
        self.may_have_indicator |= !clear;
        self.write_status = Some(cx.spawn(async move |view, cx| {
            let result = write.await;
            let _ = view.update(cx, |tour, cx| {
                let status = match result {
                    DockTaskbarResult::Submitted if clear => {
                        tour.may_have_indicator = false;
                        "cleared"
                    }
                    DockTaskbarResult::Submitted => "submitted",
                    DockTaskbarResult::Unavailable(_) => "unavailable",
                    DockTaskbarResult::AlreadyOwned => "already owned",
                    DockTaskbarResult::Failed(_) => "failed",
                    DockTaskbarResult::InvalidProgress => "invalid progress",
                };
                tour.status = format!("{label}: {status}").into();
                cx.notify();
            });
        }));
    }

    fn schedule_attention(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.attention_timer.is_some() {
            return;
        }
        let window = window.window_handle();
        let delay = cx.background_executor().timer(ATTENTION_DELAY);
        self.status = "Waiting to request attention".into();
        self.attention_timer = Some(cx.spawn(async move |view, cx| {
            delay.await;
            let _ = window.update(cx, |_, window, cx| {
                let _ = view.update(cx, |tour, cx| tour.request_attention(window, cx));
            });
        }));
    }

    fn request_attention(&self, window: &Window, cx: &mut Context<Self>) {
        let generation = self.generation;
        let result = self.owner.request_dock_attention(window, cx);
        let owner = self.owner.clone();
        // A submitted request may finish after the card closes. Keep its reply alive so
        // we can cancel the request as soon as the shell gives us its token.
        cx.spawn(async move |view, cx| {
            let (status, mut request) = match result.await {
                DockAttentionResult::Requested(request) => ("Attention requested", Some(request)),
                DockAttentionResult::AlreadyActive => ("Attention already active", None),
                DockAttentionResult::AlreadyOwned => ("Attention already owned", None),
                DockAttentionResult::Unavailable(_) => ("Attention unavailable", None),
                DockAttentionResult::Failed(_) => ("Attention failed", None),
            };
            let _ = view.update(cx, |tour, cx| {
                if !tour.closed && tour.generation == generation {
                    tour.attention_timer = None;
                    if let Some(request) = request.take() {
                        tour.attention_request = Some(request);
                    }
                    tour.status = status.into();
                    cx.notify();
                }
            });
            if let Some(request) = request {
                cx.update(|cx| owner.cancel_dock_attention(request, cx).detach());
            }
        })
        .detach();
    }

    fn control(
        id: &'static str,
        label: &'static str,
        action: Action,
        cx: &Context<Self>,
    ) -> AnyElement {
        let view = cx.weak_entity();
        CardScroll::focus_target(div().debug_selector(move || id.into()).child(
            Button::new(id, label).on_click(move |window, cx| {
                let _ = view.update(cx, |tour, cx| {
                    if tour.closed {
                        return;
                    }
                    match action {
                        Action::Badge(count) => {
                            tour.indicator = Some(action);
                            let write = tour.owner.set_dock_badge(count, cx);
                            tour.show_write_result(label, count == 0, write, cx);
                        }
                        Action::Progress(progress) => {
                            tour.indicator = Some(action);
                            let write = tour.owner.set_taskbar_progress(progress, cx);
                            tour.show_write_result(
                                label,
                                progress == TaskbarProgress::None,
                                write,
                                cx,
                            );
                        }
                        Action::Attention => tour.schedule_attention(window, cx),
                        Action::Close => tour.close(cx),
                    }
                    cx.notify();
                });
            }),
        ))
        .into_any_element()
    }
}

impl Render for Tour {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.closed {
            return div().into_any_element();
        }
        let (heading, controls) = self.case.controls();
        let actions = ActionRow::new()
            .children(
                controls
                    .iter()
                    .map(|&(id, label, action)| Self::control(id, label, action, cx)),
            )
            .child(Self::control(
                "dock-taskbar-tour-close-card",
                "Close the card",
                Action::Close,
                cx,
            ));
        let group = v_flex()
            .debug_selector(|| "dock-taskbar-tour-group-0".into())
            .gap(Space::S8.rems(cx))
            .child(SectionHeader::new(heading).debug_selector("dock-taskbar-tour-group-0-heading"))
            .child(actions)
            .child(
                div()
                    .debug_selector(|| "dock-taskbar-tour-group-0-status".into())
                    .child(StatusLine::new(self.status.clone())),
            );
        Card::new()
            .id("dock-taskbar-tour-card")
            .debug_selector(|| "dock-taskbar-tour-card".into())
            .child(
                div()
                    .debug_selector(|| "dock-taskbar-tour-title".into())
                    .child(Headline::new("Dock and taskbar").size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(group))
            .into_any_element()
    }
}

#[path = "../../tour_page.rs"]
mod tour_page;
