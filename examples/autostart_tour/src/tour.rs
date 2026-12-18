use gpui::{
    App, AppContext, Context, InteractiveElement, IntoElement, ParentElement, Render, Styled,
    Window, div,
};
use std::{cell::RefCell, rc::Rc};
use yard_shell::{AutostartError, AutostartStatus, Extension};
use yard_ui::{
    ActionRow, Button, Card as TourCard, CardScroll, Headline, HeadlineSize, SectionHeader, Space,
    StatusLine, v_flex,
};

type Status = Result<AutostartStatus, AutostartError>;

struct State {
    status: Status,
    enabled_during_run: bool,
}

pub fn init(cx: &mut App, ext: &Extension) {
    let owner = ext.clone();
    crate::tour_page::register(
        cx,
        ext,
        "autostart_tour",
        "Autostart",
        "AUTOSTART_TOUR",
        &["1"],
        move |_selected_case, _window, cx| {
            let ext = &owner;

            let _group = tracing::info_span!("autostart-tour-init").entered();
            let state = Rc::new(RefCell::new(State {
                status: ext.launch_at_login(cx),
                enabled_during_run: false,
            }));
            let quit_state = state.clone();
            let extension = ext.clone();
            cx.on_app_quit(move |cx| {
                if quit_state.borrow().enabled_during_run {
                    let _ = extension.set_launch_at_login(false, cx);
                }
                async {}
            })
            .detach();

            let extension = ext.clone();
            let view: gpui::AnyView = {
                let card = cx.new(|_| Card {
                    extension: extension.clone(),
                    state: state.clone(),
                });
                cx.new(|_| CardScroll::new(card).with_title(|_| "Autostart".into()))
                    .into()
            };

            tracing::debug!("placed the autostart tour card");
            Some(view)
        },
    );
}

struct Card {
    extension: Extension,
    state: Rc<RefCell<State>>,
}

#[derive(Clone, Copy)]
enum Command {
    Enable,
    Disable,
    Refresh,
}

impl Card {
    fn run(&mut self, command: Command, cx: &mut Context<Self>) {
        let mut state = self.state.borrow_mut();
        state.status = match command {
            Command::Enable => self.extension.launch_at_login(cx).and_then(|before| {
                let status = self.extension.set_launch_at_login(true, cx)?;
                if before == AutostartStatus::Disabled
                    && matches!(
                        status,
                        AutostartStatus::Enabled | AutostartStatus::NeedsApproval
                    )
                {
                    state.enabled_during_run = true;
                }
                Ok(status)
            }),
            Command::Disable => self
                .extension
                .set_launch_at_login(false, cx)
                .inspect(|status| {
                    if *status == AutostartStatus::Disabled {
                        state.enabled_during_run = false;
                    }
                }),
            Command::Refresh => self.extension.launch_at_login(cx),
        };
        cx.refresh_windows();
    }
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.weak_entity();
        let buttons = [
            ("autostart-tour-enable", "Enable", Command::Enable),
            ("autostart-tour-disable", "Disable", Command::Disable),
            ("autostart-tour-refresh", "Refresh", Command::Refresh),
        ]
        .map(|(id, label, command)| {
            let view = view.clone();
            gpui::div()
                .flex()
                .self_start()
                .debug_selector(|| id.to_string())
                .child(Button::new(id, label).on_click(move |_, cx| {
                    let _ = view.update(cx, |card, cx| card.run(command, cx));
                }))
                .into_any_element()
        });
        let status = match self.state.borrow().status {
            Ok(status) => format!("Launch at login: {status:?}"),
            Err(error) => format!("Launch at login: {error:?} · {error}"),
        };
        TourCard::new()
            .debug_selector(|| "autostart-tour-card".into())
            .child(
                div()
                    .debug_selector(|| "autostart-tour-title".into())
                    .child(Headline::new("Autostart").size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "autostart-tour-group-0".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Launch at login")
                            .debug_selector("autostart-tour-group-0-heading"),
                    )
                    .child(ActionRow::new().children(buttons.map(CardScroll::focus_target)))
                    .child(
                        div()
                            .debug_selector(|| "autostart-tour-group-0-status".into())
                            .child(StatusLine::new(status)),
                    ),
            ))
    }
}
