//! The labelled, bordered form field around a single-line editor.

use crate::{Label, TextColor, TextInput, TextInputEvent, v_flex};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window, div, prelude::FluentBuilder,
};
use theme::ActiveTheme;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Default)]
struct InputOptions {
    placeholder: Option<SharedString>,
    masked: bool,
    max_length: Option<usize>,
}

/// A single-line editor with a label and space for help or a validation error.
pub struct TextField {
    input: Entity<TextInput>,
    pub(crate) menu: crate::text_input::context_menu::Options,
    focus: FocusHandle,
    text: String,
    label: Option<SharedString>,
    help: Option<SharedString>,
    error: Option<SharedString>,
    disabled: bool,
    read_only: bool,
    initial_options: Option<InputOptions>,
    _subscriptions: [Subscription; 3],
}

impl EventEmitter<TextInputEvent> for TextField {}

impl Focusable for TextField {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl TextField {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let menu = crate::text_input::context_menu::Options::default();
        let input = cx.new(|cx| {
            TextInput::new(window, cx)
                .show_focus_ring(false)
                .with_menu(menu.clone())
        });
        let focus = input.focus_handle(cx);
        let subscriptions = [
            cx.subscribe(&input, |field, input, event: &TextInputEvent, cx| {
                if *event == TextInputEvent::Changed {
                    input.read(cx).text().clone_into(&mut field.text);
                }
                cx.emit(event.clone());
            }),
            cx.on_focus(&focus, window, |_, _, cx| cx.notify()),
            cx.on_blur(&focus, window, |_, _, cx| cx.notify()),
        ];
        Self {
            input,
            menu,
            focus,
            text: String::new(),
            label: None,
            help: None,
            error: None,
            disabled: false,
            read_only: false,
            initial_options: Some(InputOptions::default()),
            _subscriptions: subscriptions,
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.initial_options.get_or_insert_default().placeholder = Some(placeholder.into());
        self
    }

    pub fn help(mut self, help: impl Into<SharedString>) -> Self {
        self.help = Some(help.into());
        self
    }

    pub fn error(mut self, error: impl Into<SharedString>) -> Self {
        self.error = Some(error.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    pub fn masked(mut self, masked: bool) -> Self {
        self.initial_options.get_or_insert_default().masked = masked;
        self
    }

    pub fn max_length(mut self, max_length: usize) -> Self {
        self.initial_options.get_or_insert_default().max_length = Some(max_length);
        self
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Counts the value using the same grapheme boundaries as the editor limit.
    pub fn grapheme_count(&self) -> usize {
        self.text.graphemes(true).count()
    }

    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| {
            input.set_text(text, cx);
            input.text().clone_into(&mut self.text);
        });
    }

    pub fn input(&self) -> &Entity<TextInput> {
        &self.input
    }

    pub fn set_error(&mut self, error: Option<SharedString>, cx: &mut Context<Self>) {
        self.error = error;
        let description = self.description();
        self.input.update(cx, |input, cx| {
            input.set_field_accessibility(description, self.error.is_some(), cx);
        });
        cx.notify();
    }

    pub fn set_disabled(&mut self, disabled: bool, cx: &mut Context<Self>) {
        self.disabled = disabled;
        self.input
            .update(cx, |input, cx| input.set_disabled(disabled, cx));
        cx.notify();
    }

    pub fn set_read_only(&mut self, read_only: bool, cx: &mut Context<Self>) {
        self.read_only = read_only;
        self.input
            .update(cx, |input, cx| input.set_read_only(read_only, cx));
    }

    fn description(&self) -> Option<SharedString> {
        match (&self.error, &self.help) {
            (Some(error), Some(help)) => Some(format!("{error}. {help}").into()),
            (error, help) => error.clone().or_else(|| help.clone()),
        }
    }

    fn configure_input(&mut self, cx: &mut Context<Self>) {
        let Some(options) = self.initial_options.take() else {
            return;
        };
        let description = self.description();
        self.input.update(cx, |input, cx| {
            if let Some(label) = &self.label {
                input.set_label(label.clone(), cx);
            }
            if let Some(placeholder) = options.placeholder {
                input.set_placeholder(placeholder, cx);
            }
            input.set_disabled(self.disabled, cx);
            input.set_read_only(self.read_only, cx);
            input.set_masked(options.masked, cx);
            input.set_max_length(options.max_length, cx);
            input.set_field_accessibility(description, self.error.is_some(), cx);
        });
    }
}

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.configure_input(cx);
        FieldChrome {
            focus: &self.focus,
            menu: &self.menu,
            label: self.label.clone(),
            help: self.help.clone(),
            error: self.error.clone(),
            disabled: self.disabled,
        }
        .render(
            self.input.clone().into_any_element(),
            &self.input,
            window,
            cx,
        )
    }
}

pub(super) struct FieldChrome<'a> {
    pub(super) focus: &'a FocusHandle,
    pub(super) menu: &'a crate::text_input::context_menu::Options,
    pub(super) label: Option<SharedString>,
    pub(super) help: Option<SharedString>,
    pub(super) error: Option<SharedString>,
    pub(super) disabled: bool,
}

impl FieldChrome<'_> {
    pub(super) fn render(
        self,
        editor: AnyElement,
        input: &Entity<TextInput>,
        window: &Window,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let Self {
            focus,
            menu,
            label,
            help,
            error,
            disabled,
        } = self;
        let theme = cx.theme();
        let colors = theme.colors();
        let border = if error.is_some() {
            theme.status().error_border
        } else if focus.is_focused(window) && !disabled {
            colors.border_focused
        } else {
            colors.border
        };
        let frame = div()
            .id("text-field-box")
            .debug_selector(|| "text-field-box".into())
            .w_full()
            .rounded_sm()
            .border_1()
            .border_color(border)
            .bg(colors.editor_background)
            .px_2()
            .py_1()
            .child(editor);
        let frame = crate::text_input::context_menu::field_padding(frame, input, menu, cx);
        v_flex()
            .w_full()
            .gap_1()
            .when_some(label.clone(), |field, label| {
                let focus = focus.clone();
                field.child(
                    div()
                        .id("text-field-label")
                        .debug_selector(|| "text-field-label".into())
                        .child(Label::new(label))
                        .when(!disabled, |label| {
                            label.on_click(move |_, window, cx| focus.focus(window, cx))
                        }),
                )
            })
            .child(frame)
            .when_some(error.clone(), |field, error| {
                field.child(
                    div()
                        .debug_selector(|| "text-field-error".into())
                        .child(Label::new(error).color(TextColor::Error)),
                )
            })
            .when_some(help.clone().filter(|_| error.is_none()), |field, help| {
                field.child(
                    div()
                        .debug_selector(|| "text-field-help".into())
                        .child(Label::new(help).color(TextColor::Muted)),
                )
            })
    }
}
