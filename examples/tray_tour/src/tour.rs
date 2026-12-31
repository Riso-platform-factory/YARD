use std::{cell::RefCell, io::Cursor, rc::Rc};

use gpui::{
    App, AppContext, Context, InteractiveElement, IntoElement, Menu, MenuItem, ParentElement,
    Render, Styled, Window, div,
};
use image::{ImageFormat, Rgba, RgbaImage};
use yard_shell::{Extension, NewWindow, Quit, Tray, TrayError, TrayIcon, TrayStatus};
use yard_ui::{
    ActionRow, Button, Card as TourCard, CardScroll, Headline, HeadlineSize, SectionHeader, Space,
    StatusLine, v_flex,
};

gpui::actions!(tray_tour, [SayHello, Inner, Again]);

#[derive(Default)]
struct State {
    hello: usize,
    inner: usize,
    activations: usize,
    tray_status: Option<TrayStatus>,
    result: String,
    invalid_result: String,
    held: Option<Command>,
}

pub fn init(cx: &mut App, ext: &Extension) {
    let state = Rc::new(RefCell::new(State::default()));
    let hello = state.clone();
    ext.on_action::<SayHello>(cx, move |_, _, cx| {
        let mut state = hello.borrow_mut();
        state.hello += 1;
        state.result = "Say hello".into();
        cx.refresh_windows();
    });
    let inner = state.clone();
    ext.on_action::<Inner>(cx, move |_, _, cx| {
        let mut state = inner.borrow_mut();
        state.inner += 1;
        state.result = "Inner".into();
        cx.refresh_windows();
    });
    let again = state.clone();
    ext.on_action::<Again>(cx, move |_, _, cx| {
        again.borrow_mut().result = "Again".into();
        cx.refresh_windows();
    });
    let activate = state.clone();
    ext.on_tray_activate(cx, move |cx| {
        let mut state = activate.borrow_mut();
        state.activations += 1;
        state.result = "Activated".into();
        cx.refresh_windows();
    });
    let status = state.clone();
    ext.on_tray_status(cx, move |tray_status, cx| {
        status.borrow_mut().tray_status = Some(tray_status);
        cx.refresh_windows();
    });

    let owner = ext.clone();
    crate::tour_page::register_with(
        cx,
        ext,
        "tray_tour",
        "System tray",
        "TRAY_TOUR",
        &["1"],
        move |_selected_case, _window, cx| {
            let ext = &owner;

            let _group = tracing::info_span!("tray-tour-init").entered();
            let [red, green, blue] = if cfg!(target_os = "macos") {
                [0, 0, 0]
            } else {
                [69, 140, 225]
            };
            let icon = RgbaImage::from_fn(36, 36, |x, y| {
                let distance = x.abs_diff(18) + y.abs_diff(18);
                let alpha = if (6..=14).contains(&distance) { 255 } else { 0 };
                Rgba([red, green, blue, alpha])
            });
            let mut png = Cursor::new(Vec::new());
            icon.write_to(&mut png, ImageFormat::Png)
                .expect("encode the generated tray tour icon");
            let png: Rc<[u8]> = png.into_inner().into();

            let extension = ext.clone();
            let card = cx.new(|_| Card {
                extension: extension.clone(),
                png: png.clone(),
                state: state.clone(),
            });
            let reopening = card.downgrade();
            let view: gpui::AnyView = {
                cx.new(|_| CardScroll::new(card).with_title(|_| "System tray".into()))
                    .into()
            };

            tracing::debug!("placed the tray tour card");
            let closing = ext.clone();
            Some(crate::tour_page::Content::kept(
                view,
                move |cx| closing.remove_tray(cx),
                move |cx| {
                    let _ = reopening.update(cx, |card, cx| {
                        let held = card.state.borrow().held;
                        if let Some(command) = held {
                            command.run(card, cx);
                        }
                    });
                },
            ))
        },
    );
}

#[derive(Clone, Copy)]
enum Command {
    Show,
    ChangeMenu,
    Remove,
    Invalid,
}

impl Command {
    fn run(self, card: &mut Card, cx: &mut Context<Card>) {
        let result: Result<&str, TrayError> = match self {
            Self::Show | Self::ChangeMenu => {
                let changed = matches!(self, Self::ChangeMenu);
                let mut menu = vec![
                    MenuItem::action("Say hello", SayHello),
                    MenuItem::separator(),
                    MenuItem::submenu(Menu::new("More").items([MenuItem::action("Inner", Inner)])),
                ];
                if changed {
                    menu.push(MenuItem::action("Again", Again));
                }
                menu.extend([
                    MenuItem::action("New Window", NewWindow),
                    MenuItem::action("Quit", Quit),
                ]);
                let tooltip = if changed {
                    "YARD tray tour updated"
                } else {
                    "YARD tray tour"
                };
                let tray = Tray::new(TrayIcon::png(&card.png).template(true))
                    .tooltip(tooltip)
                    .menu(menu);
                card.extension.set_tray(tray, cx).map(|()| {
                    if changed {
                        "Menu changed"
                    } else {
                        "Tray shown"
                    }
                })
            }
            Self::Remove => {
                card.extension.remove_tray(cx);
                Ok("Tray removed")
            }
            Self::Invalid => card
                .extension
                .set_tray(Tray::new(TrayIcon::png(b"invalid PNG")), cx)
                .map(|()| "Tray shown"),
        };
        let succeeded = result.is_ok();
        let status = match result {
            Ok(message) => message.into(),
            Err(error) => format!("{error:?} · {error}"),
        };
        let tray_status = if succeeded && matches!(self, Self::Show | Self::ChangeMenu) {
            card.extension.tray_status(cx)
        } else {
            None
        };
        let mut state = card.state.borrow_mut();
        if succeeded {
            match self {
                Self::Show | Self::ChangeMenu => {
                    state.held = Some(self);
                    state.tray_status = tray_status;
                }
                Self::Remove => {
                    state.held = None;
                    state.tray_status = None;
                }
                Self::Invalid => {}
            }
        }
        if matches!(self, Self::Invalid) {
            state.invalid_result = status;
        } else {
            state.result = status;
        }
        cx.refresh_windows();
    }
}

struct Card {
    extension: Extension,
    png: Rc<[u8]>,
    state: Rc<RefCell<State>>,
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.weak_entity();
        let [show, change_menu, remove, invalid] = [
            ("tray-tour-show", "Show tray", Command::Show),
            ("tray-tour-change", "Change menu", Command::ChangeMenu),
            ("tray-tour-remove", "Remove tray", Command::Remove),
            ("tray-tour-invalid", "Invalid icon", Command::Invalid),
        ]
        .map(|(id, label, command)| {
            let view = view.clone();
            gpui::div()
                .flex()
                .self_start()
                .debug_selector(|| id.to_string())
                .child(Button::new(id, label).on_click(move |_, cx| {
                    let _ = view.update(cx, |card, cx| command.run(card, cx));
                }))
                .into_any_element()
        });
        let state = self.state.borrow();
        TourCard::new()
            .debug_selector(|| "tray-tour-card".into())
            .child(
                div()
                    .debug_selector(|| "tray-tour-title".into())
                    .child(Headline::new("System tray").size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "tray-tour-group-0".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Tray and menu")
                            .debug_selector("tray-tour-group-0-heading"),
                    )
                    .child(
                        ActionRow::new()
                            .children([show, change_menu, remove].map(CardScroll::focus_target)),
                    )
                    .child(
                        div()
                            .debug_selector(|| "tray-tour-group-0-status".into())
                            .child(StatusLine::new(format!(
                                "Say hello: {} · Inner: {} · Activations: {}",
                                state.hello, state.inner, state.activations
                            ))),
                    )
                    .children(state.tray_status.map(|status| {
                        StatusLine::new(match status {
                            TrayStatus::Waiting => "Waiting for a tray",
                            TrayStatus::Shown => "Tray shown",
                            TrayStatus::Failed => "Tray failed",
                        })
                    }))
                    .children(
                        (!state.result.is_empty()).then(|| StatusLine::new(state.result.clone())),
                    ),
            ))
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "tray-tour-group-1".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Icon validation")
                            .debug_selector("tray-tour-group-1-heading"),
                    )
                    .child(ActionRow::new().child(CardScroll::focus_target(invalid)))
                    .children((!state.invalid_result.is_empty()).then(|| {
                        div()
                            .debug_selector(|| "tray-tour-group-1-status".into())
                            .child(StatusLine::new(state.invalid_result.clone()))
                    })),
            ))
    }
}
