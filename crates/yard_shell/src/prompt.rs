use gpui::{App, PromptButton, PromptLevel, SharedString, Window};
use tracing::Instrument;

/// A question drawn by the OS, with its level, its message, an optional detail,
/// and its buttons.
pub struct Prompt {
    level: PromptLevel,
    message: SharedString,
    detail: Option<SharedString>,
    answers: Vec<PromptButton>,
    labels: Vec<SharedString>,
}

impl Prompt {
    /// A question with its level, its message, and its buttons, in order.
    pub fn new(level: PromptLevel, message: impl Into<SharedString>, answers: &[&str]) -> Self {
        Self {
            level,
            message: message.into(),
            detail: None,
            answers: answers.iter().copied().map(PromptButton::from).collect(),
            labels: answers
                .iter()
                .map(|&label| SharedString::from(label.to_owned()))
                .collect(),
        }
    }

    /// A question whose buttons have explicit roles.
    pub fn with_buttons(
        level: PromptLevel,
        message: impl Into<SharedString>,
        answers: Vec<PromptButton>,
    ) -> Self {
        Self {
            level,
            message: message.into(),
            detail: None,
            labels: answers
                .iter()
                .map(|button| button.label().clone())
                .collect(),
            answers,
        }
    }

    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }
}

impl crate::Extension {
    /// Asks `prompt` in `window`. `on_answer` gets the index of the chosen
    /// button, or `None` if the question went away without an answer.
    pub fn prompt(
        &self,
        prompt: Prompt,
        window: &mut Window,
        cx: &mut App,
        on_answer: impl FnOnce(Option<usize>, &mut App) + 'static,
    ) {
        let level = match prompt.level {
            PromptLevel::Info => "info",
            PromptLevel::Warning => "warning",
            PromptLevel::Critical => "critical",
        };
        let buttons = prompt.answers.len() as u64;
        let span = tracing::info_span!("prompt", level, buttons);
        let receiver = span.in_scope(|| {
            window.prompt(
                prompt.level,
                &prompt.message,
                prompt.detail.as_deref(),
                &prompt.answers,
                cx,
            )
        });
        let labels = prompt.labels;
        cx.spawn(async move |cx| {
            async move {
                match receiver.await {
                    Ok(ix) if ix != DISMISSED => {
                        let label = labels.get(ix).map_or("", SharedString::as_ref);
                        tracing::debug!(answer = ix as u64, label, "answered");
                        cx.update(|cx| on_answer(Some(ix), cx));
                    }
                    _ => {
                        tracing::info!("no answer");
                        cx.update(|cx| on_answer(None, cx));
                    }
                }
            }
            .instrument(span)
            .await
        })
        .detach();
    }
}

/// Installs the YARD renderer for platforms without a native prompt dialog.
pub fn install_prompt_renderer(cx: &mut App) {
    cx.set_prompt_builder(renderer::build);
}

// GPUI removes a rendered prompt through PromptResponse, which carries only an
// index. A value outside the button list represents dismissal.
const DISMISSED: usize = usize::MAX;

mod renderer {
    use super::DISMISSED;
    use gpui::{
        App, AppContext, Context, EventEmitter, FocusHandle, Focusable, InteractiveElement,
        IntoElement, MouseButton, ParentElement, PromptButton, PromptHandle, PromptLevel,
        PromptResponse, Render, RenderablePromptHandle, Role, SharedString,
        StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, relative, rems,
    };
    use yard_ui::{
        Button, ButtonStyle, Headline, Icon, IconName, Label, Space, TextColor, focus_ring, h_flex,
        palette, raised_frame, v_flex,
    };

    pub(super) fn build(
        level: PromptLevel,
        message: &str,
        detail: Option<&str>,
        buttons: &[PromptButton],
        handle: PromptHandle,
        window: &mut Window,
        cx: &mut App,
    ) -> RenderablePromptHandle {
        let view = cx.new(|cx| PromptView {
            level,
            message: message.to_owned().into(),
            detail: detail.map(|detail| detail.to_owned().into()),
            buttons: buttons
                .iter()
                .map(|button| (button.label().clone(), cx.focus_handle()))
                .collect(),
            cancel: buttons
                .iter()
                .position(PromptButton::is_cancel)
                .unwrap_or(DISMISSED),
            fallback: cx.focus_handle(),
        });
        handle.with_view(view, window, cx)
    }

    struct PromptView {
        level: PromptLevel,
        message: SharedString,
        detail: Option<SharedString>,
        buttons: Vec<(SharedString, FocusHandle)>,
        cancel: usize,
        fallback: FocusHandle,
    }

    impl EventEmitter<PromptResponse> for PromptView {}

    impl Focusable for PromptView {
        fn focus_handle(&self, _: &App) -> FocusHandle {
            self.buttons
                .first()
                .map_or(&self.fallback, |(_, focus)| focus)
                .clone()
        }
    }

    impl Render for PromptView {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let icon = match self.level {
                PromptLevel::Info => None,
                PromptLevel::Warning => {
                    Some(Icon::new(IconName::Warning).color(TextColor::Warning))
                }
                PromptLevel::Critical => Some(Icon::new(IconName::XCircle).color(TextColor::Error)),
            };
            let mut backdrop = palette(cx).background;
            backdrop.fade_out(0.2);
            let view = cx.entity();
            let buttons = self
                .buttons
                .iter()
                .enumerate()
                .map(|(index, (label, focus))| {
                    let view = view.clone();
                    div()
                        .id(("prompt-button-focus", index))
                        .relative()
                        .track_focus(focus)
                        .child(
                            Button::new(("prompt-button", index), label.clone())
                                .style(if index == 0 {
                                    ButtonStyle::Filled
                                } else {
                                    ButtonStyle::Subtle
                                })
                                .on_click(move |_, cx| {
                                    view.update(cx, |_, cx| cx.emit(PromptResponse(index)))
                                }),
                        )
                        .when(focus.is_focused(window), |element| {
                            element.child(focus_ring(cx))
                        })
                });
            let panel = raised_frame(
                v_flex()
                    .id("yard-prompt")
                    .role(Role::Dialog)
                    .aria_label(self.message.clone())
                    .w(rems(30.))
                    .max_w(relative(1.))
                    .gap(Space::S12.rems(cx))
                    .p(Space::S16.rems(cx))
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
                            .gap(Space::S8.rems(cx))
                            .children(icon)
                            .child(Headline::new(self.message.clone())),
                    )
                    .children(self.detail.clone().map(Label::new))
                    .child(
                        h_flex()
                            .flex_wrap()
                            .justify_end()
                            .gap(Space::S8.rems(cx))
                            .children(buttons),
                    ),
                cx,
            );
            div()
                .id("yard-prompt-backdrop")
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p(Space::S16.rems(cx))
                .bg(backdrop)
                .occlude()
                .when(self.buttons.is_empty(), |element| {
                    element.track_focus(&self.fallback)
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        cx.emit(PromptResponse(this.cancel));
                    }),
                )
                .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                    let count = this.buttons.len();
                    let focused = this
                        .buttons
                        .iter()
                        .position(|(_, focus)| focus.contains_focused(window, cx))
                        .unwrap_or(0);
                    match event.keystroke.key.as_str() {
                        "escape" => cx.emit(PromptResponse(this.cancel)),
                        "enter" | "space" if count > 0 => cx.emit(PromptResponse(focused)),
                        "tab" if count > 0 => {
                            let step = if event.keystroke.modifiers.shift {
                                count - 1
                            } else {
                                1
                            };
                            this.buttons[(focused + step) % count].1.focus(window, cx);
                        }
                        _ => return,
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                }))
                .child(panel)
        }
    }
}
