use gpui::{
    App, AppContext, Context, InteractiveElement, IntoElement, ParentElement, Render, Styled,
    SystemNotification, SystemNotificationAction, Window, div,
};
use std::{cell::RefCell, rc::Rc, time::Duration};
use tracing::Instrument;
use yard_shell::Extension;
use yard_ui::{
    ActionRow, Button, Card as TourCard, CardScroll, Headline, HeadlineSize, SectionHeader, Space,
    StatusLine, v_flex,
};

const CASES: &[&str] = &["simple", "actions", "replace", "dismiss", "away"];

#[derive(Default)]
struct State {
    count: u32,
    response: Option<String>,
    status: Option<String>,
    delayed: Option<gpui::Task<()>>,
    active: bool,
}

type Shared = Rc<RefCell<State>>;

pub fn init(cx: &mut App, ext: &Extension) {
    let owner = ext.clone();
    let target = Rc::new(RefCell::new(Vec::<std::rc::Weak<RefCell<State>>>::new()));
    let installed = Rc::new(std::cell::Cell::new(false));
    crate::tour_page::register_with(
        cx,
        ext,
        "notification_tour",
        "Notifications",
        "NOTIFICATION_TOUR",
        &["simple", "actions", "replace", "dismiss", "away"],
        move |_selected_case, _window, cx| {
            let ext = &owner;

            let case = _selected_case.to_owned();
            if case.is_empty() {
                return None;
            }
            let _group = tracing::info_span!("notification-tour", case).entered();
            let Some(&case) = CASES.iter().find(|known| **known == case) else {
                log::warn!(
                    "unknown NOTIFICATION_TOUR case {case:?}; known cases: {}",
                    CASES.join(", ")
                );
                return None;
            };
            let state = Shared::default();
            state.borrow_mut().active = true;
            target.borrow_mut().retain(|state| state.strong_count() > 0);
            target.borrow_mut().push(Rc::downgrade(&state));
            if !installed.replace(true) {
                let responses = target.clone();
                ext.on_notification_response(cx, move |response, cx| {
                    for state in responses
                        .borrow()
                        .iter()
                        .filter_map(|state| state.upgrade())
                    {
                        if !state.borrow().active {
                            continue;
                        }
                        let answer = response.action_id.as_deref().unwrap_or("body");
                        state.borrow_mut().response =
                            Some(format!("{answer}, tag {}", response.tag));
                    }
                    cx.refresh_windows();
                });
            }
            let card_ext = ext.clone();
            let view: gpui::AnyView = {
                let card = cx.new(|_| Card {
                    ext: card_ext.clone(),
                    case,
                    state: state.clone(),
                });
                cx.new(|_| CardScroll::new(card).with_title(|_| "Notifications".into()))
                    .into()
            };

            let closing = state.clone();
            let opening = state.clone();
            Some(crate::tour_page::Content::kept(
                view,
                move |_| {
                    let mut state = closing.borrow_mut();
                    state.active = false;
                    if state.delayed.take().is_some() {
                        state.status = Some("Cancelled".into());
                    }
                },
                move |_| {
                    opening.borrow_mut().active = true;
                },
            ))
        },
    );
}

struct Card {
    ext: Extension,
    case: &'static str,
    state: Shared,
}

impl Card {
    fn button(
        &self,
        id: &'static str,
        label: &'static str,
        press: fn(&Extension, &Shared, &mut App),
    ) -> gpui::AnyElement {
        let ext = self.ext.clone();
        let state = self.state.clone();
        gpui::div()
            .flex()
            .self_start()
            .debug_selector(|| id.to_string())
            .child(Button::new(id, label).on_click(move |_, cx| press(&ext, &state, cx)))
            .into_any_element()
    }

    fn buttons(&self) -> Vec<gpui::AnyElement> {
        match self.case {
            "simple" => vec![self.button("post", "Post", |ext, _, cx| {
                ext.show_notification(
                    notification("hello", "Hello", "From the notification tour", &[]),
                    cx,
                )
            })],
            "actions" => vec![self.button("post", "Post with buttons", |ext, _, cx| {
                ext.show_notification(
                    notification(
                        "message",
                        "New message",
                        "Reply, or mark it read",
                        &[("reply", "Reply"), ("read", "Mark read")],
                    ),
                    cx,
                )
            })],
            "replace" => vec![self.button("post", "Post count", |ext, state, cx| {
                let count = {
                    let mut state = state.borrow_mut();
                    state.count += 1;
                    state.count
                };
                ext.show_notification(
                    notification("counter", "Counter", &format!("Count {count}"), &[]),
                    cx,
                )
            })],
            "dismiss" => vec![
                self.button("post", "Post", |ext, _, cx| {
                    ext.show_notification(
                        notification(
                            "dismissable",
                            "Dismissable",
                            "Dismiss me from the tour",
                            &[],
                        ),
                        cx,
                    )
                }),
                self.button("dismiss", "Dismiss", |ext, _, cx| {
                    ext.dismiss_notification("dismissable", cx)
                }),
            ],
            _ => vec![self.button("post", "Post in five seconds", post_away)],
        }
    }
}

/// Posts after five seconds, only when no window of the application is in front.
fn post_away(ext: &Extension, state: &Shared, cx: &mut App) {
    let span = tracing::info_span!("notification-tour-away");
    let ext = ext.clone();
    let state = state.clone();
    state.borrow_mut().status = Some("waiting five seconds".into());
    cx.refresh_windows();
    let delayed_state = state.clone();
    let state = Rc::downgrade(&state);
    let task = cx.spawn(async move |cx| {
        async {
            cx.background_executor().timer(Duration::from_secs(5)).await;
            cx.update(|cx| {
                let Some(state) = state.upgrade() else {
                    return;
                };
                if !state.borrow().active {
                    return;
                }
                // On macOS `active_window` may stay set while the application is inactive.
                let in_front = cx.windows().into_iter().any(|handle| {
                    handle
                        .update(cx, |_, window, _| window.is_window_active())
                        .unwrap_or(false)
                });
                let status = if !in_front {
                    tracing::info!("posted: no window is in front");
                    ext.show_notification(
                        notification("away", "While you were away", "Posted from the tour", &[]),
                        cx,
                    );
                    "posted"
                } else {
                    tracing::info!("not posted: a window is in front");
                    "not posted: a window is in front"
                };
                state.borrow_mut().status = Some(status.into());
                cx.refresh_windows();
            });
        }
        .instrument(span)
        .await
    });
    delayed_state.borrow_mut().delayed = Some(task);
}

fn notification(
    tag: &'static str,
    title: &'static str,
    body: &str,
    actions: &[(&'static str, &'static str)],
) -> SystemNotification {
    SystemNotification {
        tag: tag.into(),
        title: title.into(),
        body: body.to_string().into(),
        actions: actions
            .iter()
            .map(|&(id, label)| SystemNotificationAction {
                id: id.into(),
                label: label.into(),
            })
            .collect(),
    }
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!("rendering notification card");
        let state = self.state.borrow();
        let response = state.response.as_deref().unwrap_or("none");
        TourCard::new()
            .debug_selector(|| "notification-tour-card".into())
            .child(
                div()
                    .debug_selector(|| "notification-tour-title".into())
                    .child(Headline::new("Notifications").size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "notification-tour-group-0".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("System notification")
                            .debug_selector("notification-tour-group-0-heading"),
                    )
                    .child(
                        ActionRow::new()
                            .children(self.buttons().into_iter().map(CardScroll::focus_target)),
                    )
                    .child(
                        div()
                            .debug_selector(|| "notification-tour-group-0-status".into())
                            .child(StatusLine::new(format!("last response: {response}"))),
                    )
                    .children(state.status.clone().map(StatusLine::new)),
            ))
    }
}
