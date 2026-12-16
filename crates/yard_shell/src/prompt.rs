use futures::{FutureExt as _, channel::oneshot, future::poll_fn};
use gpui::{App, PromptButton, PromptLevel, SharedString, Window};
use std::{cell::RefCell, rc::Rc, task::Poll};
use tracing::Instrument;

struct NativeAnswer {
    receiver: oneshot::Receiver<usize>,
    received: Option<Result<usize, oneshot::Canceled>>,
}

#[derive(Clone)]
pub(crate) struct PromptReadiness(Rc<RefCell<NativeAnswer>>);

impl PromptReadiness {
    pub(crate) fn is_ready(&self) -> bool {
        let mut answer = self.0.borrow_mut();
        if answer.received.is_none() {
            answer.received = match answer.receiver.try_recv() {
                Ok(Some(index)) => Some(Ok(index)),
                Ok(None) => None,
                Err(error) => Some(Err(error)),
            };
        }
        answer.received.is_some()
    }
}

/// A question drawn by the OS, with its level, its message, an optional detail,
/// and its buttons.
pub struct Prompt {
    level: PromptLevel,
    message: SharedString,
    detail: Option<SharedString>,
    answers: Vec<PromptButton>,
    default: Option<usize>,
}

impl Prompt {
    /// A question with its level, its message, and its buttons, in order.
    pub fn new(level: PromptLevel, message: impl Into<SharedString>, answers: &[&str]) -> Self {
        Self {
            level,
            message: message.into(),
            detail: None,
            default: None,
            answers: answers.iter().copied().map(PromptButton::from).collect(),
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
            default: None,
            answers,
        }
    }

    /// Selects the answer initially activated by Return, showing it first.
    /// Callbacks still receive the original answer index. An out-of-range or
    /// cancel-role default is refused without showing a prompt.
    pub fn default_answer(mut self, index: usize) -> Self {
        self.default = Some(index);
        self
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
        self.prompt_with_readiness(prompt, window, cx, on_answer);
    }

    pub(crate) fn prompt_with_readiness(
        &self,
        mut prompt: Prompt,
        window: &mut Window,
        cx: &mut App,
        on_answer: impl FnOnce(Option<usize>, &mut App) + 'static,
    ) -> Option<PromptReadiness> {
        let level = match prompt.level {
            PromptLevel::Info => "info",
            PromptLevel::Warning => "warning",
            PromptLevel::Critical => "critical",
        };
        let buttons = prompt.answers.len() as u64;
        let default = prompt.default.unwrap_or(0);
        let span = tracing::info_span!("prompt", level, buttons, default = default as u64);
        if let Some(index) = prompt.default {
            let reason = match prompt.answers.get(index) {
                None => Some("out-of-range"),
                // TODO(prompt-cancel-default): a cancel-role default answer. Unblocked by a GPUI prompt that takes its default separately from its cancel button.
                // https://github.com/Riso-platform-factory/YARD/issues/70
                Some(button) if button.is_cancel() => Some("cancel-default"),
                Some(_) => None,
            };
            if let Some(reason) = reason {
                span.in_scope(|| {
                    log::error!("prompt default refused: {reason}");
                    tracing::error!(reason, "prompt default refused");
                    on_answer(None, cx);
                });
                return None;
            }
        }
        // Windows uses one native ID per role. Keep the first in caller order
        // so reordering the default cannot change which answer retains a role.
        let mut seen_ok = false;
        let mut seen_cancel = false;
        for button in &mut prompt.answers {
            match button {
                PromptButton::Ok(_) if !seen_ok => seen_ok = true,
                PromptButton::Cancel(_) if !seen_cancel => seen_cancel = true,
                PromptButton::Ok(label) | PromptButton::Cancel(label) => {
                    *button = PromptButton::new(label.clone());
                }
                PromptButton::Other(_) => {}
            }
        }
        let mut original_indices: Vec<_> = (0..prompt.answers.len()).collect();
        if prompt.default.is_some() {
            let answer = prompt.answers.remove(default);
            prompt.answers.insert(0, answer);
            let index = original_indices.remove(default);
            original_indices.insert(0, index);
        }
        let receiver = span.in_scope(|| {
            window.prompt(
                prompt.level,
                &prompt.message,
                prompt.detail.as_deref(),
                &prompt.answers,
                cx,
            )
        });
        let answer = Rc::new(RefCell::new(NativeAnswer {
            receiver,
            received: None,
        }));
        let readiness = PromptReadiness(answer.clone());
        cx.spawn(async move |cx| {
            async move {
                let result = poll_fn(|cx| {
                    let mut answer = answer.borrow_mut();
                    if let Some(result) = answer.received.take() {
                        Poll::Ready(result)
                    } else {
                        answer.receiver.poll_unpin(cx)
                    }
                })
                .await;
                match result {
                    Ok(ix) if ix != DISMISSED => {
                        let ix = original_indices.get(ix).copied().unwrap_or(ix);
                        tracing::debug!(answer = ix as u64, "answered");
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
        Some(readiness)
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
