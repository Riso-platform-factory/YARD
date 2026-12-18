//! Review cases for the shell's window options.
#![cfg(feature = "dev")]

use gpui::{
    AnyWindowHandle, App, AppContext, Context, InteractiveElement, IntoElement, ParentElement,
    Render, Styled, Window, div, px, size,
};
use std::{cell::Cell, rc::Rc};
use yard_shell::{AlwaysOnTopState, Extension, ToggleFullScreen, WindowOptions};
use yard_ui::{
    ActionRow, Button, Card, CardScroll, Headline, HeadlineSize, SectionHeader, Space, StatusLine,
    v_flex,
};

const VARIABLE: &str = "WINDOW_OPTIONS_TOUR";

pub fn init(cx: &mut App, extension: &Extension) {
    let owner = extension.clone();
    crate::tour_page::register(
        cx,
        extension,
        "window_options_tour",
        "Window options",
        "WINDOW_OPTIONS_TOUR",
        &["sizes", "fullscreen", "topmost", "titles"],
        move |_selected_case, _window, cx| {
            let extension = &owner;

            let value = std::ffi::OsString::from(_selected_case);
            let _group = tracing::info_span!("window-options-tour-init").entered();
            let case = match value.to_str() {
                Some("sizes") => Case::Sizes,
                Some("fullscreen") => Case::Fullscreen,
                Some("topmost") => Case::Topmost,
                Some("titles") => Case::Titles,
                _ => {
                    log::warn!("Unknown {VARIABLE} case");
                    tracing::warn!(variable = VARIABLE, "unknown window options tour case");
                    return None;
                }
            };
            let owner = extension.clone();
            let titled_window = Rc::new(Cell::new(None));
            let view: gpui::AnyView = {
                let card = cx.new(|_| Tour {
                    owner: owner.clone(),
                    case,
                    titled_window: titled_window.clone(),
                    open_status: "No tour window opened",
                });
                cx.new(|_| CardScroll::new(card).with_title(|_| "Window options".into()))
                    .into()
            };

            tracing::debug!("placed the window options tour card");
            Some(view)
        },
    );
}

#[derive(Clone, Copy)]
enum Case {
    Sizes,
    Fullscreen,
    Topmost,
    Titles,
}

#[derive(Clone, Copy)]
enum Control {
    Small,
    Large,
    Fullscreen,
    Second,
    Topmost,
    Titled,
    Rename,
    Blank,
    Reset,
}

impl Control {
    fn label(self) -> (&'static str, &'static str) {
        match self {
            Self::Small => ("window-options-tour-open-small", "Open a small window"),
            Self::Large => ("window-options-tour-open-large", "Open a large window"),
            Self::Fullscreen => ("window-options-tour-fullscreen", "Enter full screen"),
            Self::Second => ("window-options-tour-open-second", "Open a second window"),
            Self::Topmost => ("window-options-tour-toggle-topmost", "Toggle always on top"),
            Self::Titled => ("window-options-tour-open-titled", "Open a titled window"),
            Self::Rename => ("window-options-tour-rename", "Rename"),
            Self::Blank => ("window-options-tour-blank-title", "Blank title"),
            Self::Reset => ("window-options-tour-reset-title", "Reset"),
        }
    }
}

struct Tour {
    owner: Extension,
    case: Case,
    titled_window: Rc<Cell<Option<AnyWindowHandle>>>,
    open_status: &'static str,
}

impl Tour {
    fn open(&mut self, options: WindowOptions, titled: bool, cx: &mut Context<Self>) {
        let task = match self.owner.open_window(cx, options) {
            Ok(task) => task,
            Err(_) => {
                self.open_status = "Could not open window";
                cx.notify();
                return;
            }
        };
        let titled_window = self.titled_window.clone();
        cx.spawn(async move |tour, cx| {
            let result = task.await;
            if titled && let Ok(window) = result {
                titled_window.set(Some(window));
            }
            let _ = tour.update(cx, |tour, cx| {
                tour.open_status = if result.is_ok() {
                    "Window opened"
                } else {
                    "Could not open window"
                };
                cx.notify();
                if titled {
                    cx.refresh_windows();
                }
            });
        })
        .detach();
    }

    fn activate(&mut self, control: Control, window: &mut Window, cx: &mut Context<Self>) {
        match control {
            Control::Small => self.open(
                WindowOptions {
                    // ui-rules: platform window geometry for the small sizes case.
                    initial_size: Some(size(px(480.), px(320.))),
                    // ui-rules: platform window geometry for the small sizes case.
                    min_size: Some(size(px(360.), px(240.))),
                    ..WindowOptions::default()
                },
                false,
                cx,
            ),
            Control::Large => self.open(
                WindowOptions {
                    // ui-rules: platform window geometry for the display-fitting case.
                    initial_size: Some(size(px(3000.), px(2000.))),
                    // ui-rules: platform window geometry for the display-fitting case.
                    min_size: Some(size(px(400.), px(300.))),
                    ..WindowOptions::default()
                },
                false,
                cx,
            ),
            Control::Fullscreen => window.dispatch_action(Box::new(ToggleFullScreen), cx),
            Control::Second => self.open(WindowOptions::default(), false, cx),
            Control::Topmost => {
                let state = self.owner.always_on_top(window, cx);
                if state != AlwaysOnTopState::Unavailable {
                    self.owner
                        .set_always_on_top(window, state == AlwaysOnTopState::Off, cx);
                    cx.notify();
                }
            }
            Control::Titled => self.open(
                WindowOptions {
                    title: Some("Tour: Notes".into()),
                    ..WindowOptions::default()
                },
                true,
                cx,
            ),
            Control::Rename | Control::Blank | Control::Reset => {
                if let Some(target) = self.titled_window.get() {
                    let edit = |window: &mut Window, cx: &mut App| match control {
                        Control::Rename => self.owner.set_window_title(window, "Tour: Draft", cx),
                        Control::Blank => self.owner.set_window_title(window, "", cx),
                        _ => self.owner.reset_window_title(window, cx),
                    };
                    if target == window.window_handle() {
                        edit(window, cx);
                    } else {
                        let _ = target.update(cx, |_, window, cx| edit(window, cx));
                    }
                }
            }
        }
    }
}

impl Render for Tour {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let topmost =
            matches!(self.case, Case::Topmost).then(|| self.owner.always_on_top(window, cx));
        let has_title_target = self
            .titled_window
            .get()
            .is_some_and(|target| cx.windows().contains(&target));
        let (heading, controls, status): (&str, &[Control], &str) = match self.case {
            Case::Sizes => (
                "Window sizes",
                &[Control::Small, Control::Large],
                self.open_status,
            ),
            Case::Fullscreen => (
                "Full screen",
                &[Control::Fullscreen],
                if window.is_fullscreen() {
                    "Full screen is on"
                } else {
                    "Full screen is off"
                },
            ),
            Case::Topmost => (
                "Always on top",
                &[Control::Second, Control::Topmost],
                match topmost {
                    Some(AlwaysOnTopState::On) => "Always on top is on",
                    Some(AlwaysOnTopState::Off) => "Always on top is off",
                    _ => "Always on top is unavailable",
                },
            ),
            Case::Titles => (
                "Window titles",
                &[
                    Control::Titled,
                    Control::Rename,
                    Control::Blank,
                    Control::Reset,
                ],
                if has_title_target {
                    "Titled window is open"
                } else {
                    self.open_status
                },
            ),
        };
        let controls = controls.iter().map(|&control| {
            let (id, label) = control.label();
            let disabled = match control {
                Control::Topmost => topmost == Some(AlwaysOnTopState::Unavailable),
                Control::Rename | Control::Blank | Control::Reset => !has_title_target,
                _ => false,
            };
            let tour = cx.weak_entity();
            CardScroll::focus_target(
                div().debug_selector(move || id.into()).child(
                    Button::new(id, label)
                        .disabled(disabled)
                        .on_click(move |window, cx| {
                            let _ = tour.update(cx, |tour, cx| tour.activate(control, window, cx));
                        }),
                ),
            )
        });
        Card::new()
            .id("window-options-tour-card")
            .debug_selector(|| "window-options-tour-card".into())
            .flex_none()
            .child(
                div()
                    .debug_selector(|| "window-options-tour-title".into())
                    .child(Headline::new("Window options").size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "window-options-tour-group-0".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new(heading)
                            .debug_selector("window-options-tour-group-0-heading"),
                    )
                    .child(ActionRow::new().children(controls))
                    .child(
                        div()
                            .debug_selector(|| "window-options-tour-group-0-status".into())
                            .child(StatusLine::new(status)),
                    ),
            ))
    }
}

#[path = "../../tour_page.rs"]
mod tour_page;
