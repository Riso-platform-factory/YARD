use super::{AppJobs, JobSnapshot, JobState, Progress, UiChanges, background_jobs_snapshot};
use crate::{
    Bar, Click, Extension, Item, Side,
    shell::{self, items},
};
use futures::{StreamExt, channel::mpsc};
use gpui::{
    App, AppContext, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Pixels, Render, RenderOnce,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, TextRun, TruncateFrom,
    WeakEntity, Window, WindowId,
    accesskit::{Live, Node, Role},
    div,
    prelude::FluentBuilder,
};
use std::{
    cell::Cell,
    collections::BTreeMap,
    rc::Rc,
    time::{Duration, Instant},
};
use yard_i18n::{t, t_with};
use yard_ui::{
    Button, ButtonSize, ButtonStyle, Headline, HeadlineSize, Icon, IconName, IconSize, Label,
    LabelSize, ListItem, Space, Toast, ToastKind,
    feedback::{
        EmptyState, Progress as BarProgress, ProgressBar, Spinner, copy_message_button,
        scrollable_message,
    },
    h_flex, raised_frame, v_flex,
};

mod debug;
pub use debug::{background_jobs_debug_a11y_snapshot, background_jobs_debug_visible_text};

gpui::actions!(yard, [ShowBackgroundJobs]);

const ID: &str = "background-jobs";
const ICON: IconName = IconName::LoadCircle;
const JOBS_NAME_KEY: &str = "yard_shell.background_jobs.name";
const STATUS_LABEL: &str = "background-jobs-status-label";
const HEADING: &str = "background-jobs-heading";
const CLEAR: &str = "background-jobs-clear-finished";
const SCROLL: &str = "background-jobs-scroll";

fn activates_control(event: &KeyDownEvent) -> bool {
    !event.keystroke.modifiers.modified()
        && matches!(event.keystroke.key.as_str(), "enter" | "space")
}

pub fn install_background_jobs_status(cx: &mut App) {
    crate::shell::init(cx);
    if cx.has_global::<JobNotifications>() {
        return;
    }
    super::quit::install(cx);
    let (changed, changes) = mpsc::unbounded();
    if let Some(jobs) = cx.try_global::<AppJobs>() {
        jobs.0.schedule.lock().unwrap().ui = Some(UiChanges::new(changed.clone()));
    }
    cx.set_global(JobNotifications(changed));
    observe(changes, cx);
    let shell = Extension::shell();
    shell.on_action(cx, |_: &ShowBackgroundJobs, window, cx| {
        items::show_shell_popup(ID, window, cx)
    });
    // The keymap deduplicates these shared bindings when the app configures bars.
    shell::register_shell_keys(
        cx,
        vec![
            ("f6", Box::new(shell::FocusNextRegion), None),
            ("shift-f6", Box::new(shell::FocusPreviousRegion), None),
            ("escape", Box::new(items::CloseItemPopup), Some("ItemPopup")),
        ],
    );
    shell.register_item(
        cx,
        Item::new(ID)
            .at(Bar::Status(Side::Right))
            .icon(ICON.into())
            .shell_content(items::ShellItemContent {
                visible,
                name: |cx| t(cx, JOBS_NAME_KEY),
                render: |focus, expanded, name, offered_width| {
                    StatusContent {
                        focus,
                        expanded,
                        name,
                        offered_width,
                    }
                    .into_any_element()
                },
                activates: activates_control,
                activation_changed,
            })
            .on_click(Click::popup(|window, cx| JobsList::open(window, cx).into())),
    );
}

fn visible(cx: &App) -> bool {
    cx.try_global::<AppJobs>().is_some_and(|jobs| {
        let schedule = jobs.0.schedule.lock().unwrap();
        !schedule.active.is_empty() || !schedule.finished.is_empty()
    })
}

fn active(state: JobState) -> bool {
    matches!(
        state,
        JobState::Queued | JobState::Running | JobState::Cancelling
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowButton {
    Cancel(u64),
    Copy(u64),
}

impl RowButton {
    fn for_job(job: &JobSnapshot) -> Option<Self> {
        match job.state {
            JobState::Queued | JobState::Running => Some(Self::Cancel(job.id)),
            JobState::Failed if job.failure_message.is_some() => Some(Self::Copy(job.id)),
            _ => None,
        }
    }
}

fn state_label(cx: &App, state: JobState) -> SharedString {
    t(
        cx,
        match state {
            JobState::Queued => "yard_shell.background_jobs.waiting",
            JobState::Running => "yard_shell.background_jobs.running",
            JobState::Cancelling => "yard_shell.background_jobs.cancelling",
            JobState::Succeeded => "yard_shell.background_jobs.succeeded",
            JobState::Failed => "yard_shell.background_jobs.failed",
            JobState::Cancelled => "yard_shell.background_jobs.cancelled",
        },
    )
}

fn truncate(
    text: SharedString,
    width: Pixels,
    size: LabelSize,
    window: &Window,
    cx: &App,
) -> SharedString {
    cx.text_system()
        .line_wrapper(
            yard_ui::ui_font(cx),
            size.rems().to_pixels(window.rem_size()),
        )
        .truncate_line(text, width, "…", &[], TruncateFrom::End) // ui-rules: text ellipsis for truncation
        .0
}

fn measure(text: SharedString, window: &Window, cx: &App) -> Pixels {
    let run = TextRun {
        len: text.len(),
        font: yard_ui::ui_font(cx),
        color: Default::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(
            text,
            LabelSize::Small.rems().to_pixels(window.rem_size()),
            &[run],
            None,
        )
        .width()
}

#[derive(IntoElement)]
struct StatusContent {
    focus: FocusHandle,
    expanded: bool,
    name: SharedString,
    offered_width: Option<Pixels>,
}

impl RenderOnce for StatusContent {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let jobs = background_jobs_snapshot(cx);
        let active_count = jobs.iter().take_while(|job| active(job.state)).count();
        let icon_size = if active_count > 1 {
            IconSize::XSmall
        } else {
            IconSize::Small
        };
        let chrome = icon_size.rems().to_pixels(window.rem_size())
            + Space::S4.px(window, cx)
            + Space::S6.px(window, cx) * 2.;
        let width = self
            .offered_width
            .unwrap_or(window.viewport_size().width / 2.)
            .min(Space::S48.px(window, cx) * 8.);
        let label_width = (width - chrome).max(Pixels::ZERO);
        let label = match active_count {
            0 => t(cx, JOBS_NAME_KEY),
            1 => {
                let job = &jobs[0];
                let state = match (job.state, job.progress) {
                    (JobState::Running, Progress::Determinate { completed, total }) => {
                        let percent = format!("{:.0}", completed / total * 100.);
                        t_with(
                            cx,
                            "yard_shell.background_jobs.percent",
                            &[("percent", &percent)],
                        )
                    }
                    _ => state_label(cx, job.state),
                };
                let summary = |title: &str| {
                    t_with(
                        cx,
                        "yard_shell.background_jobs.summary",
                        &[("title", title), ("state", &state)],
                    )
                };
                let title: SharedString = job
                    .title
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .into();
                let title_width =
                    (label_width - measure(summary(""), window, cx)).max(Pixels::ZERO);
                let title = truncate(title, title_width, LabelSize::Small, window, cx);
                let combined = summary(&title);
                if measure(combined.clone(), window, cx) <= label_width {
                    combined
                } else {
                    state
                }
            }
            count => t_with(
                cx,
                "yard_shell.background_jobs.count",
                &[("count", &count.to_string())],
            ),
        };
        let label = truncate(label, label_width, LabelSize::Small, window, cx);
        let mut node = named(Role::Button, &self.name);
        node.set_expanded(self.expanded);
        h_flex()
            .gap(Space::S4.rems(cx))
            .when(active_count > 1, |content| {
                content.child(
                    Spinner::new("background-jobs-status-spinner", label.clone())
                        .small()
                        .decorative(),
                )
            })
            .when(active_count <= 1, |content| {
                content.child(Icon::new(ICON).size(IconSize::Small))
            })
            .child(
                div()
                    .relative()
                    .debug_selector(|| STATUS_LABEL.into())
                    .child(Label::new(label.clone()).size(LabelSize::Small))
                    .child(debug::record(STATUS_LABEL, Some(label), None, None)),
            )
            .child(debug::record(ID, None, Some(node), Some(self.focus)))
    }
}

pub(super) enum JobEvent {
    CancelRequested { id: u64, title: SharedString },
    Ended(JobSnapshot),
}

impl JobEvent {
    fn announcement(&self, cx: &App) -> Announcement {
        let (id, ended, text) = match self {
            Self::CancelRequested { id, title } => (
                *id,
                false,
                t_with(
                    cx,
                    "yard_shell.background_jobs.cancel_requested",
                    &[("title", title)],
                ),
            ),
            Self::Ended(job) => (
                job.id,
                true,
                t_with(
                    cx,
                    "yard_shell.background_jobs.ended",
                    &[
                        ("title", &job.title),
                        ("state", &state_label(cx, job.state)),
                    ],
                ),
            ),
        };
        Announcement {
            key: format!("background-jobs-announcement-{id}-{ended}"),
            text,
            published: Rc::default(),
            keep_until: cx.background_executor().now() + Duration::from_millis(50),
        }
    }

    fn failed(&self) -> bool {
        matches!(self, Self::Ended(job) if job.state == JobState::Failed)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Delivery {
    #[default]
    Pending,
    Published,
    Toast,
}

struct Announcement {
    key: String,
    text: SharedString,
    published: Rc<Cell<Delivery>>,
    keep_until: Instant,
}

#[derive(Default)]
struct JobViews {
    lists: BTreeMap<WindowId, WeakEntity<JobsList>>,
    failures: Vec<Rc<Cell<Delivery>>>,
    failure_timer: bool,
    toast_ready: bool,
}

impl gpui::Global for JobViews {}

pub(super) struct JobNotifications(pub mpsc::UnboundedSender<()>);
impl gpui::Global for JobNotifications {}

fn observe(mut changes: mpsc::UnboundedReceiver<()>, cx: &mut App) {
    cx.spawn(async move |cx| {
        while changes.next().await.is_some() {
            cx.update(|cx| {
                let events = {
                    let mut schedule = cx.global::<AppJobs>().0.schedule.lock().unwrap();
                    let ui = schedule
                        .ui
                        .as_mut()
                        .expect("the shell installed job notifications");
                    ui.wake_pending = false;
                    std::mem::take(&mut ui.events)
                };
                update_views(events, cx);
            });
        }
    })
    .detach();
}

fn update_views(events: Vec<JobEvent>, cx: &mut App) {
    let lists = &mut cx.default_global::<JobViews>().lists;
    lists.retain(|_, list| list.upgrade().is_some());
    let mut messages = Vec::new();
    let mut failures = Vec::new();
    for event in events {
        let message = event.announcement(cx);
        if event.failed() {
            failures.push(message.published.clone());
        }
        messages.push(message);
    }
    if !messages.is_empty()
        && let Some(active) = cx.active_window()
    {
        // Fails only when the window has gone.
        active
            .update(cx, |_, window, cx| {
                if !window.is_window_active() || !items::shell_popup_open(ID, window, cx) {
                    return;
                }
                let Some(list) = cx
                    .global::<JobViews>()
                    .lists
                    .get(&active.window_id())
                    .cloned()
                else {
                    return;
                };
                // Fails only when the view has gone.
                list.update(cx, |list, cx| {
                    list.pending_announcements.extend(messages);
                    cx.notify();
                })
                .ok();
            })
            .ok();
    }
    if !failures.is_empty() {
        queue_failure_toast(failures, cx);
    }
    items::redraw_everywhere(cx);
}

fn queue_failure_toast(failures: Vec<Rc<Cell<Delivery>>>, cx: &mut App) {
    let views = cx.global_mut::<JobViews>();
    views.failures.extend(failures);
    if std::mem::replace(&mut views.failure_timer, true) {
        return;
    }
    let timer = cx.background_executor().timer(Duration::from_millis(150));
    cx.spawn(async move |cx| {
        timer.await;
        cx.update(|cx| {
            let views = cx.global_mut::<JobViews>();
            views.failure_timer = false;
            let failures = std::mem::take(&mut views.failures);
            for publication in failures {
                if publication.get() == Delivery::Pending {
                    publication.set(Delivery::Toast);
                    views.toast_ready = true;
                }
            }
            if views.toast_ready
                && let Some(window) = cx.active_window()
            {
                // Fails only when the window has gone.
                window
                    .update(cx, |_, window, cx| deliver_failure_toast(window, cx))
                    .ok();
            }
        });
    })
    .detach();
}

fn activation_changed(window: &mut Window, cx: &mut App) {
    let handle = window.window_handle();
    if window.is_window_active() {
        // The shell entity is still borrowed by its activation observer.
        cx.defer(move |cx| {
            // Fails only when the window has gone.
            handle
                .update(cx, |_, window, cx| deliver_failure_toast(window, cx))
                .ok();
        });
    } else if let Some(list) = cx
        .try_global::<JobViews>()
        .and_then(|views| views.lists.get(&handle.window_id()).cloned())
    {
        // Fails only when the view has gone.
        list.update(cx, |list, cx| {
            list.pending_announcements.clear();
            cx.notify();
        })
        .ok();
    }
}

fn deliver_failure_toast(window: &mut Window, cx: &mut App) {
    if !window.is_window_active() || window.root::<crate::Shell>().flatten().is_none() {
        return;
    }
    let Some(views) = cx.try_global::<JobViews>() else {
        return;
    };
    if !views.toast_ready {
        return;
    }
    cx.global_mut::<JobViews>().toast_ready = false;
    let toast = Toast::localized(ToastKind::Error, |cx| {
        t(cx, "yard_shell.background_jobs.failures")
    })
    .localized_action(debug::toast_action_label(window, cx), |window, cx| {
        let handle = window.window_handle();
        // The toast dismissal queues its focus restoration after this handler.
        // The second defer runs after that restoration.
        cx.defer(move |cx| {
            cx.defer(move |cx| {
                // Fails only when the window has gone.
                handle
                    .update(cx, |_, window, cx| items::show_shell_popup(ID, window, cx))
                    .ok();
            })
        });
    });
    Extension::shell().show_toast(toast, window, cx);
}

struct JobsList {
    heading: FocusHandle,
    clear: FocusHandle,
    buttons: Vec<(RowButton, FocusHandle)>,
    scroll: ScrollHandle,
    last_focused_row: Option<RowButton>,
    pending_announcements: Vec<Announcement>,
}

impl JobsList {
    fn open(window: &Window, cx: &mut App) -> Entity<Self> {
        let list = cx.new(|cx| Self {
            heading: cx.focus_handle(),
            clear: cx.focus_handle(),
            buttons: Vec::new(),
            scroll: ScrollHandle::new(),
            last_focused_row: None,
            pending_announcements: Vec::new(),
        });
        cx.default_global::<JobViews>()
            .lists
            .insert(window.window_handle().window_id(), list.downgrade());
        list
    }

    fn reconcile_focus(
        &mut self,
        jobs: &[JobSnapshot],
        window: &Window,
        cx: &mut App,
    ) -> Option<FocusHandle> {
        let position = |button| {
            jobs.iter()
                .position(|job| RowButton::for_job(job) == Some(button))
        };
        if let Some(index) = self
            .buttons
            .iter()
            .position(|(button, focus)| focus.is_focused(window) && position(*button).is_none())
        {
            // Finished rows follow completion order, which can differ from job ID order.
            let next = self.buttons[index + 1..]
                .iter()
                .find(|(button, _)| position(*button).is_some())
                .map_or(&self.heading, |(_, focus)| focus);
            return Some(defer_focus_change(&self.buttons[index].1, next, window, cx));
        }
        if !jobs.iter().any(|job| !active(job.state)) && self.clear.is_focused(window) {
            return Some(defer_focus_change(&self.clear, &self.heading, window, cx));
        }
        let focused = self
            .buttons
            .iter()
            .find_map(|(button, focus)| focus.is_focused(window).then_some(*button));
        if let Some(button) = focused
            && self.last_focused_row != focused
            && window.last_input_was_keyboard()
            && let Some(index) = position(button)
        {
            self.scroll.scroll_to_item(index);
        }
        self.last_focused_row = focused;
        None
    }
}

fn defer_focus_change(
    from: &FocusHandle,
    to: &FocusHandle,
    window: &Window,
    cx: &mut App,
) -> FocusHandle {
    let original = from.clone();
    let to = to.clone();
    window.defer(cx, move |window, cx| {
        if original.is_focused(window) && items::shell_popup_open(ID, window, cx) {
            to.focus(window, cx);
        }
    });
    from.clone().tab_stop(false)
}

impl Focusable for JobsList {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.heading.clone()
    }
}

impl EventEmitter<DismissEvent> for JobsList {}

impl Render for JobsList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let jobs = background_jobs_snapshot(cx);
        let retiring = self.reconcile_focus(&jobs, window, cx);
        let margin = window.rem_size() / 2.;
        let padding = Space::S12.px(window, cx);
        let viewport = window.viewport_size();
        let width =
            (Space::S48.px(window, cx) * 8.).min((viewport.width - margin * 2.).max(Pixels::ZERO));
        let name = t(cx, JOBS_NAME_KEY);
        let heading = debug::element(
            div()
                .id(HEADING)
                .relative()
                .debug_selector(|| HEADING.into())
                .track_focus(&self.heading)
                .role(Role::Heading)
                .aria_label(name.clone())
                .child(Headline::new(name.clone()).size(HeadlineSize::Small)),
            HEADING,
            Some(name),
            Some(self.heading.clone()),
        );

        let finished = jobs.iter().any(|job| !active(job.state));
        let previous = std::mem::take(&mut self.buttons);
        let rows = jobs
            .iter()
            .map(|job| {
                let focus = RowButton::for_job(job).map(|button| {
                    let focus = previous
                        .iter()
                        .find(|(old, _)| *old == button)
                        .map_or_else(|| cx.focus_handle(), |(_, focus)| focus.clone());
                    self.buttons.push((button, focus.clone()));
                    focus
                });
                row(job, focus, width - padding * 3., window, cx)
            })
            .collect::<Vec<_>>();
        let messages = if window.is_window_active() {
            self.pending_announcements
                .retain(|message| match message.published.get() {
                    Delivery::Pending => true,
                    Delivery::Published => cx.background_executor().now() < message.keep_until,
                    Delivery::Toast => false,
                });
            &self.pending_announcements[..]
        } else {
            self.pending_announcements.clear();
            &[]
        };
        raised_frame(v_flex(), cx)
            // Keep the shell's focus-lost fallback from taking focus before the deferred move.
            .when_some(retiring, |surface, focus| surface.track_focus(&focus))
            .relative()
            .w(width)
            .max_h((viewport.height - margin * 2.).max(Pixels::ZERO))
            .p(padding)
            .gap(Space::S8.rems(cx))
            .child(heading)
            .when(jobs.is_empty(), |surface| {
                surface.child(EmptyState::new(
                    "background-jobs-empty",
                    t(cx, "yard_shell.background_jobs.empty"),
                ))
            })
            .when(!jobs.is_empty(), |surface| {
                surface.child(
                    v_flex()
                        .id(SCROLL)
                        .debug_selector(|| SCROLL.into())
                        .track_scroll(&self.scroll)
                        .overflow_y_scroll()
                        .gap(Space::S4.rems(cx))
                        .children(rows),
                )
            })
            .when(finished, |surface| {
                let label = t(cx, "yard_shell.background_jobs.clear");
                surface.child(h_flex().flex_none().justify_end().child(action(
                    CLEAR.into(),
                    label.clone(),
                    label,
                    self.clear.clone(),
                    |_, cx| {
                        if let Some(registry) = cx.try_global::<AppJobs>() {
                            let finished =
                                std::mem::take(&mut registry.0.schedule.lock().unwrap().finished);
                            drop(finished);
                        }
                        update_views(Vec::new(), cx);
                    },
                )))
            })
            .children(messages.iter().map(|message| {
                let mut node = named(Role::Status, &message.text);
                node.set_live(Live::Polite);
                node.set_live_atomic();
                node.set_value(message.text.as_ref());
                div()
                    .id(SharedString::from(message.key.clone()))
                    .absolute()
                    .inset_0()
                    .role(Role::Group)
                    .a11y_synthetic_children({
                        let node = node.clone();
                        let published = message.published.clone();
                        move |builder| {
                            let id = builder.synthetic_node_id("job-announcement");
                            if published.get() == Delivery::Pending && builder.push_child(id, node)
                            {
                                published.set(Delivery::Published);
                            }
                        }
                    })
                    .child(debug::announcement(
                        &message.key,
                        node,
                        message.published.clone(),
                    ))
            }))
    }
}

fn row(
    job: &JobSnapshot,
    focus: Option<FocusHandle>,
    width: Pixels,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let id = job.id;
    let state = state_label(cx, job.state);
    let row_id = format!("background-jobs-row-{id}");
    let state_id = format!("background-jobs-state-{id}");
    let description = job
        .status
        .as_ref()
        .or(job.failure_message.as_ref())
        .map_or_else(
            || state.clone(),
            |detail| format!("{state}: {detail}").into(),
        );
    let spinning = active(job.state) && job.progress == Progress::Indeterminate;
    let title = truncate(job.title.clone(), width, LabelSize::Default, window, cx);
    let progress = match (active(job.state), job.progress) {
        (true, Progress::Determinate { completed, total }) => Some(ProgressBar::new(
            format!("background-jobs-progress-{id}"),
            title.clone(),
            BarProgress::Determinate {
                value: completed,
                max: total,
            },
        )),
        _ => None,
    };
    let details = v_flex()
        .w_full()
        .min_w_0()
        .gap(Space::S4.rems(cx))
        .py(Space::S4.rems(cx))
        .when(progress.is_none(), |details| {
            details.child(Label::new(title.clone()))
        })
        .children(progress)
        .child(
            h_flex()
                .gap(Space::S4.rems(cx))
                .when(spinning, |line| {
                    line.child(
                        Spinner::new(format!("background-jobs-spinner-{id}"), state.clone())
                            .small()
                            .decorative(),
                    )
                })
                .child(
                    div()
                        .relative()
                        .flex_none()
                        .debug_selector({
                            let state_id = state_id.clone();
                            move || state_id.clone()
                        })
                        .child(Label::caption(state.clone()))
                        .child(debug::record(state_id, Some(state.clone()), None, None)),
                )
                .children(job.status.as_ref().map(|status| {
                    let gap = Space::S4.px(window, cx);
                    let mut available = width - measure(state, window, cx) - gap;
                    if spinning {
                        available -= IconSize::XSmall.rems().to_pixels(window.rem_size()) + gap;
                    }
                    let line = status.replace(['\r', '\n'], " ").into();
                    let visible = truncate(
                        line,
                        available.max(Pixels::ZERO),
                        LabelSize::Small,
                        window,
                        cx,
                    );
                    let selector = format!("background-jobs-status-text-{id}");
                    div()
                        .id(SharedString::from(selector.clone()))
                        .debug_selector(|| selector.clone())
                        .relative()
                        .min_w_0()
                        .tooltip(private_tooltip(
                            format!("background-jobs-status-tooltip-{id}"),
                            status.clone(),
                        ))
                        .child(Label::caption(visible.clone()).truncate())
                        .child(debug::record(selector, Some(visible), None, None))
                })),
        )
        .children(focus.map(|focus| {
            if let Some(message) = &job.failure_message {
                return failure(id, message.clone(), focus, window, cx);
            }
            let label = t_with(
                cx,
                "yard_shell.background_jobs.cancel",
                &[("title", &job.title)],
            );
            let width = (width - Space::S24.px(window, cx)).max(Pixels::ZERO);
            let visible = truncate(label.clone(), width, LabelSize::Default, window, cx);
            h_flex().child(action(
                format!("background-jobs-cancel-{id}"),
                visible,
                label,
                focus,
                move |_, cx| {
                    if let Some(registry) = cx.try_global::<AppJobs>() {
                        registry.0.cancel(id);
                    }
                },
            ))
        }));
    debug::element(
        div()
            .id(SharedString::from(row_id.clone()))
            .relative()
            .debug_selector({
                let row_id = row_id.clone();
                move || row_id.clone()
            })
            .role(Role::Group)
            .when(title != job.title, |row| {
                row.tooltip(private_tooltip(
                    format!("background-jobs-title-tooltip-{id}"),
                    job.title.clone(),
                ))
            })
            .aria_label(job.title.clone())
            .aria_description(description)
            .child(ListItem::new(("job", id)).selectable(false).child(details)),
        row_id,
        None,
        None,
    )
}

fn failure(
    id: u64,
    message: SharedString,
    focus: FocusHandle,
    window: &mut Window,
    cx: &mut App,
) -> gpui::Div {
    let selector = format!("background-jobs-failure-{id}");
    let copy = format!("background-jobs-copy-{id}");
    let body = div().debug_selector(|| selector.clone()).child(
        div()
            .debug_selector(|| format!("background-jobs-failure-text-{id}"))
            .child(Label::caption(message.clone())),
    );
    h_flex()
        .items_start()
        .gap(Space::S4.rems(cx))
        .child(
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .child(scrollable_message(
                    ("job-failure", id).into(),
                    body,
                    4,
                    window,
                    cx,
                ))
                .child(debug::record(selector, Some(message.clone()), None, None)),
        )
        .child(
            div()
                .relative()
                .flex_none()
                .debug_selector(|| copy.clone())
                .child(copy_message_button(
                    ("job-copy", id).into(),
                    message,
                    focus.clone(),
                    window,
                    cx,
                ))
                .child(debug::record(
                    copy,
                    None,
                    Some(named(Role::Button, &t(cx, "yard_ui.copy_message"))),
                    Some(focus),
                )),
        )
}

fn action(
    id: String,
    text: SharedString,
    label: SharedString,
    focus: FocusHandle,
    callback: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let callback = Rc::new(callback);
    div()
        .id(SharedString::from(format!("{id}-control")))
        .debug_selector({
            let id = id.clone();
            move || id.clone()
        })
        .relative()
        .capture_key_down({
            let focus = focus.clone();
            let callback = callback.clone();
            move |event, window, cx| {
                if focus.is_focused(window) && activates_control(event) {
                    window.prevent_default();
                    cx.stop_propagation();
                    if !event.is_held {
                        callback(window, cx);
                    }
                }
            }
        })
        .child(
            Button::new(id.clone(), text.clone())
                .with_focus_handle(focus.clone())
                .size(ButtonSize::Compact)
                .style(ButtonStyle::Transparent)
                .aria_label(label.clone())
                .map(|button| {
                    if text != label {
                        button.tooltip(private_tooltip(
                            id.replacen(
                                "background-jobs-cancel-",
                                "background-jobs-cancel-tooltip-",
                                1,
                            ),
                            label.clone(),
                        ))
                    } else {
                        button
                    }
                })
                .on_click(move |window, cx| callback(window, cx)),
        )
        .child(debug::record(
            id,
            Some(text),
            Some(named(Role::Button, &label)),
            Some(focus),
        ))
}

fn private_tooltip(
    selector: String,
    text: SharedString,
) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView {
    move |_, cx| {
        cx.new(|_| JobTooltip {
            selector: selector.clone(),
            text: text.clone(),
        })
        .into()
    }
}

struct JobTooltip {
    selector: String,
    text: SharedString,
}

impl Render for JobTooltip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let selector = self.selector.clone();
        raised_frame(div(), cx)
            .id(SharedString::from(selector.clone()))
            .debug_selector({
                let selector = selector.clone();
                move || selector.clone()
            })
            .relative()
            .max_w(window.viewport_size().width * 0.75)
            .p(Space::S8.rems(cx))
            .child(Label::new(self.text.clone()))
            .child(debug::record(selector, Some(self.text.clone()), None, None))
    }
}

fn named(role: Role, label: &str) -> Node {
    let mut node = Node::new(role);
    node.set_label(label.to_owned());
    node
}
