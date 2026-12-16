//! Exercises system-wide shortcuts with three fixed chords.
#![cfg(feature = "dev")]

use gpui::{
    App, AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Subscription, Task, Window, div,
};
use yard_shell::{
    Extension, GlobalShortcutError, GlobalShortcutRegistration, GlobalShortcutUnavailable,
};
use yard_ui::{
    ActionRow, Button, ButtonStyle, Card, CardScroll, Headline, HeadlineSize, RadioGroup,
    SectionHeader, Space, StatusLine, v_flex,
};

const VARIABLE: &str = "GLOBAL_SHORTCUTS_TOUR";
const PREFIX: &str = "global-shortcuts-tour";
const CARD: &str = "global-shortcuts-tour-card";
const REGISTER: &str = "global-shortcuts-tour-register";
const RELEASE: &str = "global-shortcuts-tour-release";
const CHOICES: [(&str, &str); 3] = [
    ("global-shortcuts-tour-choice-0", "ctrl-alt-shift-f8"),
    ("global-shortcuts-tour-choice-1", "ctrl-alt-shift-f9"),
    ("global-shortcuts-tour-choice-2", "ctrl-alt-shift-f10"),
];

pub fn init(cx: &mut App, extension: &Extension) {
    let Some(case) = std::env::var_os(VARIABLE) else {
        return;
    };
    if !matches!(case.to_str(), Some("active" | "conflict" | "unavailable")) {
        log::warn!("Unknown {VARIABLE} case");
        tracing::warn!("Unknown {VARIABLE} case");
        return;
    }

    let _group = tracing::info_span!("global-shortcuts-tour-init").entered();
    let handle = extension.clone();
    extension.register(
        cx,
        "global_shortcuts_tour.card",
        &[],
        move |_, _, window, cx| {
            let window_id = window.window_handle().window_id();
            let card = cx.new(|cx: &mut Context<Tour>| {
                let card = cx.weak_entity();
                let on_close = cx.on_window_closed(move |cx, closed| {
                    if closed == window_id {
                        let _ = card.update(cx, |tour, _| tour.state = State::Idle);
                    }
                });
                Tour {
                    extension: handle.clone(),
                    selected: 0,
                    presses: 0,
                    state: State::Idle,
                    _on_close: on_close,
                }
            });
            cx.new(|_| CardScroll::new(card).with_title(|_| "Global shortcuts".into()))
                .into()
        },
    );
    extension.register_title::<CardScroll>(cx, "global_shortcuts_tour.card");
    extension.place_root(cx, PREFIX, "global_shortcuts_tour.card");
    tracing::debug!("placed the tour card");
}

enum State {
    Idle,
    Registering { _task: Task<()> },
    Registered(GlobalShortcutRegistration),
    Refused(GlobalShortcutError),
    Releasing { _task: Task<()> },
    ReleaseFailed,
}

impl State {
    fn status(&self) -> SharedString {
        match self {
            Self::Idle => "Not registered",
            Self::Registering { .. } => "Registering",
            Self::Registered(_) => "Registered",
            Self::Refused(GlobalShortcutError::Conflict) => "Taken by another application",
            Self::Refused(GlobalShortcutError::AlreadyRegistered) => "Taken by this application",
            Self::Refused(GlobalShortcutError::Unavailable(reason)) => {
                let reason = match reason {
                    GlobalShortcutUnavailable::Declined => "Declined",
                    GlobalShortcutUnavailable::NoBackend => "No backend",
                    GlobalShortcutUnavailable::ShuttingDown => "Shutting down",
                    GlobalShortcutUnavailable::Wayland => "Wayland session",
                    GlobalShortcutUnavailable::UnknownSession => "Unknown session",
                    GlobalShortcutUnavailable::NoService => "No service",
                    GlobalShortcutUnavailable::UnsupportedPlatform => "Unsupported platform",
                };
                return format!("Unavailable ({reason})").into();
            }
            Self::Refused(_) => "Registration failed",
            Self::Releasing { .. } => "Releasing",
            Self::ReleaseFailed => "Release failed",
        }
        .into()
    }
}

struct Tour {
    extension: Extension,
    selected: usize,
    presses: usize,
    state: State,
    _on_close: Subscription,
}

impl Tour {
    fn can_register(&self) -> bool {
        matches!(
            self.state,
            State::Idle | State::Refused(_) | State::ReleaseFailed
        )
    }

    fn can_release(&self) -> bool {
        matches!(self.state, State::Registering { .. } | State::Registered(_))
    }

    fn select(&mut self, choice: usize, cx: &mut Context<Self>) {
        self.selected = choice;
        match self.state {
            State::Registered(_) => {
                self.state = State::Idle;
                self.register(cx);
            }
            State::Registering { .. } | State::Refused(_) => self.state = State::Idle,
            _ => {}
        }
        cx.notify();
    }

    fn register(&mut self, cx: &mut Context<Self>) {
        if !self.can_register() {
            return;
        }
        let card = cx.weak_entity();
        let request = self.extension.register_global_shortcut(
            cx,
            "tour-shortcut",
            CHOICES[self.selected].1,
            move |cx| {
                let _ = card.update(cx, |tour, cx| {
                    tour.presses += 1;
                    cx.notify();
                });
            },
        );
        self.state = State::Registering {
            _task: cx.spawn(async move |card, cx| {
                let result = request.await;
                let _ = card.update(cx, |tour, cx| {
                    tour.state = match result {
                        Ok(registration) => State::Registered(registration),
                        Err(error) => State::Refused(error),
                    };
                    cx.notify();
                });
            }),
        };
        cx.notify();
    }

    fn release(&mut self, cx: &mut Context<Self>) {
        if !self.can_release() {
            return;
        }
        if let State::Registered(registration) = std::mem::replace(&mut self.state, State::Idle) {
            let release = registration.close();
            self.state = State::Releasing {
                _task: cx.spawn(async move |card, cx| {
                    let result = release.await;
                    let _ = card.update(cx, |tour, cx| {
                        tour.state = if result.is_ok() {
                            State::Idle
                        } else {
                            State::ReleaseFailed
                        };
                        cx.notify();
                    });
                }),
            };
        }
        cx.notify();
    }
}

impl Render for Tour {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let select = cx.weak_entity();
        let register = select.clone();
        let release = select.clone();
        let choices = CHOICES
            .into_iter()
            .fold(
                RadioGroup::new("tour-shortcut-choice", "Shortcut"),
                |group, (id, chord)| group.option(id, chord),
            )
            .show_label(false)
            .selected(Some(self.selected))
            .on_change(move |choice, _, cx| {
                let _ = select.update(cx, |tour, cx| tour.select(choice, cx));
            });
        Card::new()
            .id(CARD)
            .debug_selector(|| CARD.into())
            .child(
                div()
                    .debug_selector(|| format!("{PREFIX}-title"))
                    .child(Headline::new("Global shortcuts").size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| format!("{PREFIX}-group-0"))
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Shortcut")
                            .debug_selector("global-shortcuts-tour-group-0-heading"),
                    )
                    .child(CardScroll::focus_target(choices))
                    .child(
                        ActionRow::new()
                            .child(CardScroll::focus_target(
                                div().debug_selector(|| REGISTER.into()).child(
                                    Button::new(REGISTER, "Register")
                                        .style(ButtonStyle::Filled)
                                        .disabled(!self.can_register())
                                        .on_click(move |_, cx| {
                                            let _ = register.update(cx, Tour::register);
                                        }),
                                ),
                            ))
                            .child(CardScroll::focus_target(
                                div().debug_selector(|| RELEASE.into()).child(
                                    Button::new(RELEASE, "Release")
                                        .disabled(!self.can_release())
                                        .on_click(move |_, cx| {
                                            let _ = release.update(cx, Tour::release);
                                        }),
                                ),
                            )),
                    )
                    .child(
                        div()
                            .debug_selector(|| format!("{PREFIX}-group-0-status"))
                            .child(StatusLine::new(self.state.status())),
                    )
                    .child(
                        div()
                            .debug_selector(|| format!("{PREFIX}-press-count"))
                            .child(StatusLine::new(format!("Presses: {}", self.presses))),
                    ),
            ))
    }
}
