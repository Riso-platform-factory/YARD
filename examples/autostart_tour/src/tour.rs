use gpui::{
    App, AppContext, Context, InteractiveElement, IntoElement, ParentElement, Render, Styled,
    Window, div,
};
use std::{cell::Cell, rc::Rc};
use yard_shell::{AutostartError, AutostartStatus, Extension};
use yard_ui::{
    ActionRow, Button, Card as TourCard, CardScroll, Headline, HeadlineSize, SectionHeader, Space,
    StatusLine, v_flex,
};

type Status = Result<AutostartStatus, AutostartError>;

pub fn init(cx: &mut App, ext: &Extension) {
    let enabled_during_run = Rc::new(Cell::new(false));
    let cleanup = enabled_during_run.clone();
    let extension = ext.clone();
    cx.on_app_quit(move |cx| {
        let disable = cleanup
            .get()
            .then(|| extension.set_launch_at_login(false, cx));
        async move {
            if let Some(disable) = disable
                && let Err(error) = disable.await
            {
                tracing::warn!(%error, "could not remove the tour login item");
            }
        }
    })
    .detach();

    let owner = ext.clone();
    crate::tour_page::register(
        cx,
        ext,
        "autostart_tour",
        "Autostart",
        "AUTOSTART_TOUR",
        &["1"],
        move |_selected_case, _window, cx| {
            let _group = tracing::info_span!("autostart-tour-init").entered();
            let card = cx.new(|_| Card {
                extension: owner.clone(),
                enabled_during_run: enabled_during_run.clone(),
                status: None,
            });
            card.update(cx, |card, cx| card.run(Command::Refresh, cx));
            let view = cx.new(|_| CardScroll::new(card).with_title(|_| "Autostart".into()));
            tracing::debug!("placed the autostart tour card");
            Some(view.into())
        },
    );
}

struct Card {
    extension: Extension,
    enabled_during_run: Rc<Cell<bool>>,
    status: Option<Status>,
}

#[derive(Clone, Copy)]
enum Command {
    Enable,
    Disable,
    Refresh,
}

impl Card {
    fn run(&mut self, command: Command, cx: &mut Context<Self>) {
        self.status = None;
        cx.notify();
        let extension = self.extension.clone();
        let cleanup = self.enabled_during_run.clone();
        let task = match command {
            Command::Enable | Command::Refresh => extension.launch_at_login(cx),
            Command::Disable => extension.set_launch_at_login(false, cx),
        };
        cx.spawn(async move |view, cx| {
            let mut status = task.await;
            if matches!(
                status,
                Ok(AutostartStatus::Disabled | AutostartStatus::PathMismatch)
            ) {
                cleanup.set(false);
            }
            if let (Command::Enable, Ok(before)) = (command, status) {
                // Quit can arrive while the write is pending. A repair belongs to the user.
                if before == AutostartStatus::Disabled {
                    cleanup.set(true);
                }
                status = cx
                    .update(|cx| extension.set_launch_at_login(true, cx))
                    .await;
                if before == AutostartStatus::Disabled
                    && !matches!(
                        status,
                        Ok(AutostartStatus::Enabled) | Err(AutostartError::NeedsApproval)
                    )
                {
                    cleanup.set(false);
                }
            }
            if let Some(view) = view.upgrade() {
                view.update(cx, |card, cx| {
                    card.status = Some(status);
                    cx.notify();
                });
            }
        })
        .detach();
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
                .child(
                    Button::new(id, label)
                        .disabled(self.status.is_none())
                        .on_click(move |_, cx| {
                            if let Some(view) = view.upgrade() {
                                view.update(cx, |card, cx| card.run(command, cx));
                            }
                        }),
                )
                .into_any_element()
        });
        let status = match self.status {
            Some(Ok(AutostartStatus::PathMismatch)) => {
                "PathMismatch · Click Enable to use this copy at login.".into()
            }
            Some(Ok(status)) => format!("Launch at login: {status:?}"),
            Some(Err(error)) => format!("Launch at login: {error:?} · {error}"),
            None => "Launch at login: checking".into(),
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
