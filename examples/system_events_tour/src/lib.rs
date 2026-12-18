//! Exercises the dev system events and keep-awake APIs.
#![cfg(feature = "dev")]

use gpui::{
    App, AppContext as _, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Styled as _, Subscription, Task, Window, div,
};
use std::collections::VecDeque;
use yard_shell::{Extension, KeepAwake, NetworkStatus, PowerSource, SystemEvent, SystemReading};
use yard_ui::{
    ActionRow, Button, Card, CardScroll, Headline, HeadlineSize, SectionHeader, Space, StatusLine,
    Switch, v_flex,
};

const VARIABLE: &str = "SYSTEM_EVENTS_TOUR";
const RECENT_LIMIT: usize = 10;
const CLOSE_CARD: &str = "system-events-tour-close-card";
const KEEP_AWAKE_REASON: &str = "Keep the computer awake while the system events tour is active.";

#[derive(Clone, Copy)]
enum Case {
    Observe,
    KeepAwake,
}

pub fn init(cx: &mut App, extension: &Extension) {
    let owner = extension.clone();
    crate::tour_page::register_with(
        cx,
        extension,
        "system_events_tour",
        "System events",
        "SYSTEM_EVENTS_TOUR",
        &["observe", "keep-awake"],
        move |_selected_case, _window, cx| {
            let extension = &owner;

            let value = std::ffi::OsString::from(_selected_case);
            let _group = tracing::info_span!("system-events-tour-init").entered();
            let case = match value.to_str() {
                Some("observe") => Case::Observe,
                Some("keep-awake") => Case::KeepAwake,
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
                    .new(|_| CardScroll::new(card.clone()).with_title(|_| "System events".into()))
                    .into();
                (view, card)
            };

            tracing::debug!("placed the system events tour card");
            Some(crate::tour_page::Content::holding(
                view,
                card,
                |tour, _| tour.stop(),
                |tour, cx| tour.resume(cx),
            ))
        },
    );
}

enum Contents {
    Observe {
        recent: VecDeque<SystemEvent>,
        _subscription: Option<Subscription>,
    },
    KeepAwake(AwakeState),
    Closed,
}

enum AwakeState {
    Off,
    Asking { _task: Task<()> },
    Held { _token: KeepAwake },
    Unavailable,
}

impl AwakeState {
    fn is_on(&self) -> bool {
        matches!(self, Self::Asking { .. } | Self::Held { .. })
    }

    fn status(&self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Asking { .. } => "Asking",
            Self::Held { .. } => "Held",
            Self::Unavailable => "Unavailable",
        }
    }
}

struct Tour {
    extension: Extension,
    contents: Contents,
    resume_awake: bool,
}

impl Tour {
    fn new(case: Case, extension: Extension, cx: &mut Context<Self>) -> Self {
        let contents = match case {
            Case::Observe => {
                let view = cx.weak_entity();
                let subscription = extension.observe_system_events(cx, move |event, cx| {
                    let _ = view.update(cx, |tour, cx| {
                        if let Contents::Observe { recent, .. } = &mut tour.contents {
                            if recent.len() == RECENT_LIMIT {
                                recent.pop_back();
                            }
                            recent.push_front(event);
                            cx.notify();
                        }
                    });
                });
                Contents::Observe {
                    recent: VecDeque::with_capacity(RECENT_LIMIT),
                    _subscription: Some(subscription),
                }
            }
            Case::KeepAwake => {
                cx.on_app_quit(|tour, _| {
                    tour.contents = Contents::Closed;
                    async {}
                })
                .detach();
                Contents::KeepAwake(AwakeState::Off)
            }
        };
        Self {
            extension,
            contents,
            resume_awake: false,
        }
    }

    fn stop(&mut self) {
        match &mut self.contents {
            Contents::Observe { _subscription, .. } => {
                *_subscription = None;
            }
            Contents::KeepAwake(state) => {
                self.resume_awake = state.is_on();
                *state = AwakeState::Off;
            }
            Contents::Closed => {}
        }
    }

    fn resume(&mut self, cx: &mut Context<Self>) {
        if let Contents::Observe { _subscription, .. } = &mut self.contents {
            let view = cx.weak_entity();
            *_subscription = Some(self.extension.observe_system_events(cx, move |event, cx| {
                let _ = view.update(cx, |tour, cx| {
                    if let Contents::Observe { recent, .. } = &mut tour.contents {
                        if recent.len() == RECENT_LIMIT {
                            recent.pop_back();
                        }
                        recent.push_front(event);
                        cx.notify();
                    }
                });
            }));
        } else if self.resume_awake {
            self.toggle(true, cx);
        }
    }

    fn toggle(&mut self, on: bool, cx: &mut Context<Self>) {
        let Contents::KeepAwake(state) = &mut self.contents else {
            return;
        };
        if on == state.is_on() {
            return;
        }
        *state = if on {
            let request = self.extension.prevent_idle_sleep(KEEP_AWAKE_REASON, cx);
            AwakeState::Asking {
                _task: cx.spawn(async move |view, cx| {
                    let result = request.await;
                    let _ = view.update(cx, |tour, cx| {
                        if let Contents::KeepAwake(state @ AwakeState::Asking { .. }) =
                            &mut tour.contents
                        {
                            *state = match result {
                                Ok(token) => AwakeState::Held { _token: token },
                                Err(_) => AwakeState::Unavailable,
                            };
                            cx.notify();
                        }
                    });
                }),
            }
        } else {
            AwakeState::Off
        };
        cx.notify();
    }

    fn observe_card(&self, card: Card, recent: &VecDeque<SystemEvent>, cx: &App) -> Card {
        let state = self.extension.system_state(cx);
        let readings = [
            (
                "power-source",
                "Power source",
                reading(state.power_source, power_source),
            ),
            (
                "power-saver",
                "Power saver",
                reading(state.power_saver, on_off),
            ),
            ("network", "Network", reading(state.network, network)),
            (
                "sleep-events",
                "Sleep events",
                capability(state.sleep_events),
            ),
            (
                "display-events",
                "Display events",
                capability(state.display_events),
            ),
        ];
        let readings = v_flex()
            .gap(Space::S8.rems(cx))
            .debug_selector(|| "system-events-tour-group-0-status".into())
            .children(readings.map(|(field, label, value)| {
                div()
                    .debug_selector(move || format!("system-events-tour-{field}"))
                    .child(StatusLine::new(format!("{label}: {value}")).id(field))
            }));
        let events = group(1, "Recent events", cx).children(
            recent.iter().copied().enumerate().map(|(index, event)| {
                div()
                    .debug_selector(move || format!("system-events-tour-event-{index}"))
                    .child(StatusLine::new(event_text(event)).id(("system-event", index)))
            }),
        );
        let events = if recent.is_empty() {
            events.child(group_status(1, "No events yet"))
        } else {
            events
        };
        card.child(CardScroll::reveal_group(
            group(0, "Current readings", cx).child(readings),
        ))
        .child(CardScroll::reveal_group(events))
    }

    fn keep_awake_card(&self, card: Card, state: &AwakeState, cx: &Context<Self>) -> Card {
        let view = cx.weak_entity();
        let switch = Switch::new("system-events-tour-keep-awake", "Keep awake", state.is_on())
            .show_label(true)
            .on_toggle(move |on, _, cx| {
                let _ = view.update(cx, |tour, cx| tour.toggle(on, cx));
            });
        let view = cx.weak_entity();
        let close = Button::new(CLOSE_CARD, "Close the card").on_click(move |_, cx| {
            let _ = view.update(cx, |tour, cx| {
                let _group = tracing::info_span!("system-events-tour-close").entered();
                tour.contents = Contents::Closed;
                cx.notify();
                tracing::debug!("closed the system events tour card");
            });
        });
        card.child(CardScroll::reveal_group(
            group(0, "Idle sleep", cx)
                .child(
                    ActionRow::new()
                        .child(CardScroll::focus_target(switch))
                        .child(CardScroll::focus_target(
                            div().debug_selector(|| CLOSE_CARD.into()).child(close),
                        )),
                )
                .child(group_status(0, state.status())),
        ))
    }
}

impl Render for Tour {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let card = Card::new()
            .id("system-events-tour-card")
            .debug_selector(|| "system-events-tour-card".into())
            .child(
                div()
                    .debug_selector(|| "system-events-tour-title".into())
                    .child(Headline::new("System events").size(HeadlineSize::Small)),
            );
        match &self.contents {
            Contents::Observe { recent, .. } => {
                self.observe_card(card, recent, cx).into_any_element()
            }
            Contents::KeepAwake(state) => self.keep_awake_card(card, state, cx).into_any_element(),
            Contents::Closed => div().into_any_element(),
        }
    }
}

fn group(index: usize, heading: &'static str, cx: &App) -> Div {
    let heading_selector = [
        "system-events-tour-group-0-heading",
        "system-events-tour-group-1-heading",
    ][index];
    v_flex()
        .debug_selector(move || format!("system-events-tour-group-{index}"))
        .gap(Space::S8.rems(cx))
        .child(SectionHeader::new(heading).debug_selector(heading_selector))
}

fn group_status(index: usize, status: &'static str) -> Div {
    div()
        .debug_selector(move || format!("system-events-tour-group-{index}-status"))
        .child(StatusLine::new(status).id(("system-events-status", index)))
}

fn reading<T>(reading: SystemReading<T>, value: impl FnOnce(T) -> &'static str) -> &'static str {
    match reading {
        SystemReading::Pending => "waiting",
        SystemReading::Available(reading) => value(reading),
        SystemReading::Unavailable => "unavailable",
    }
}

fn capability(state: SystemReading<()>) -> &'static str {
    reading(state, |()| "available")
}

fn power_source(source: PowerSource) -> &'static str {
    match source {
        PowerSource::External => "external",
        PowerSource::Battery => "battery",
        PowerSource::Ups => "UPS",
        PowerSource::BatteryOrUps => "battery or UPS",
        PowerSource::NotOnBattery => "not on battery",
    }
}

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

fn network(status: NetworkStatus) -> &'static str {
    match status {
        NetworkStatus::Online => "online",
        NetworkStatus::Limited => "limited",
        NetworkStatus::Offline => "offline",
    }
}

fn event_text(event: SystemEvent) -> String {
    match event {
        SystemEvent::WillSleep => "System will sleep".into(),
        SystemEvent::DidWake => "System woke".into(),
        SystemEvent::DisplayAdded => "Display connected".into(),
        SystemEvent::DisplayRemoved => "Display removed".into(),
        SystemEvent::DisplayChanged(_) => "Display changed".into(),
        SystemEvent::PowerSourceChanged(value) => {
            format!("Power source changed to {}", reading(value, power_source))
        }
        SystemEvent::PowerSaverChanged(value) => {
            format!("Power saver changed to {}", reading(value, on_off))
        }
        SystemEvent::NetworkChanged(value) => {
            format!("Network changed to {}", reading(value, network))
        }
        SystemEvent::SleepEventsChanged(value) => {
            format!("Sleep events changed to {}", capability(value))
        }
        SystemEvent::DisplayEventsChanged(value) => {
            format!("Display events changed to {}", capability(value))
        }
    }
}

#[path = "../../tour_page.rs"]
mod tour_page;
