//! The labelled, bordered form field around a single-line editor.

use crate::{
    Label, Space, TextColor, TextInput, TextInputEvent, editor_spellcheck::FieldSpellcheck, v_flex,
};
use gpui::{
    AnyElement, App, AppContext, BorderStyle, Bounds, Context, Corners, Div, Element, ElementId,
    Entity, EventEmitter, FocusHandle, Focusable, GlobalElementId, Hsla, InspectorElementId,
    InteractiveElement, Interactivity, IntoElement, LayoutId, ParentElement, Pixels, Render,
    RenderOnce, SharedString, StatefulInteractiveElement, StyleRefinement, Styled, Subscription,
    Window, canvas, div, prelude::FluentBuilder, px, quad,
};
use std::cell::Cell;
use theme::ActiveTheme;
use unicode_segmentation::UnicodeSegmentation;

thread_local! {
    static FIELD_FRAME_FOCUSED: Cell<Option<bool>> = const { Cell::new(None) };
}

pub(crate) fn in_field_frame() -> bool {
    FIELD_FRAME_FOCUSED.get().is_some()
}

// Only a frame with its own editor focused replaces a keyboard focus ring.
// An independent popup can be focused while its owning field is not.
pub(crate) fn field_frame_has_focus() -> bool {
    FIELD_FRAME_FOCUSED.get() == Some(true)
}

// Cached descendants can render during prepaint. Keep the frame scope in
// every phase, restoring it before processing siblings or leaving nested frames.
fn with_field_frame<T>(focused: bool, f: impl FnOnce() -> T) -> T {
    struct Restore(Option<bool>);
    impl Drop for Restore {
        fn drop(&mut self) {
            FIELD_FRAME_FOCUSED.set(self.0);
        }
    }
    let _restore = Restore(FIELD_FRAME_FOCUSED.replace(Some(focused)));
    f()
}

/// The padded field frame, also usable around a multiline editor.
#[derive(IntoElement)]
pub struct TextFieldFrame(Div, bool);

impl InteractiveElement for TextFieldFrame {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.0.interactivity()
    }
}

impl Styled for TextFieldFrame {
    fn style(&mut self) -> &mut StyleRefinement {
        self.0.style()
    }
}

impl ParentElement for TextFieldFrame {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.0.extend(
            elements
                .into_iter()
                .map(|element| FramedEditor(element, self.1).into_any_element()),
        );
    }
}

impl RenderOnce for TextFieldFrame {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.0
    }
}

struct FramedEditor(AnyElement, bool);

impl IntoElement for FramedEditor {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for FramedEditor {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (
            with_field_frame(self.1, || self.0.request_layout(window, cx)),
            (),
        )
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        with_field_frame(self.1, || self.0.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        with_field_frame(self.1, || self.0.paint(window, cx));
    }
}

#[derive(Default)]
struct InputOptions {
    placeholder: Option<SharedString>,
    masked: bool,
    max_length: Option<usize>,
}

/// A single-line editor with a label and space for help or a validation error.
pub struct TextField {
    pub(crate) spelling: FieldSpellcheck,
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
            spelling: FieldSpellcheck::default(),
            _subscriptions: subscriptions,
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// The shared frame for text editors that provide their own editing surface.
    /// `focused` reflects the field editor, excluding independent popup content.
    pub fn frame(focused: bool, cx: &App) -> TextFieldFrame {
        TextFieldFrame(Self::frame_with_error(focused, false, false, cx), focused)
    }

    fn frame_with_error(focused: bool, invalid: bool, disabled: bool, cx: &App) -> Div {
        let theme = cx.theme();
        let colors = theme.colors();
        let border = if crate::forced_colors_active(cx) {
            if disabled {
                colors.text_disabled
            } else {
                colors.text
            }
        } else if invalid {
            theme.status().error_border
        } else if focused {
            colors.border_focused
        } else {
            colors.border
        };
        div()
            .relative()
            .w_full()
            .border_1()
            .px(Space::S8.rems(cx))
            .py(Space::S4.rems(cx))
            // ui-rules: 1 px field frame
            .child(control_surface(colors.editor_background, border, px(1.)))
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

    pub fn set_label(&mut self, label: Option<SharedString>, cx: &mut Context<Self>) {
        if self.label == label {
            return;
        }
        self.label = label.clone();
        self.input
            .update(cx, |input, cx| input.set_field_label(label, cx));
        tracing::trace!(id = ?cx.entity_id(), "text field label set");
        cx.notify();
    }

    pub fn set_help(&mut self, help: Option<SharedString>, cx: &mut Context<Self>) {
        if self.help == help {
            return;
        }
        self.help = help;
        tracing::trace!(id = ?cx.entity_id(), "text field help set");
        self.update_description(cx);
    }

    pub fn set_error(&mut self, error: Option<SharedString>, cx: &mut Context<Self>) {
        if self.error == error {
            return;
        }
        self.error = error;
        self.update_description(cx);
    }

    fn update_description(&self, cx: &mut Context<Self>) {
        let description = self.description();
        self.input.update(cx, |input, cx| {
            input.set_field_accessibility(description, self.error.is_some(), cx);
        });
        cx.notify();
    }

    pub fn set_disabled(&mut self, disabled: bool, cx: &mut Context<Self>) {
        if self.disabled == disabled {
            return;
        }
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

    pub(crate) fn configure_input(&mut self, cx: &mut Context<Self>) {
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
        self.spelling.apply(&self.input, cx);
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
        let frame = TextField::frame_with_error(
            focus.is_focused(window) && !disabled,
            error.is_some(),
            disabled,
            cx,
        )
        .id("text-field-box")
        .debug_selector(|| "text-field-box".into())
        .child(editor);
        let frame = crate::text_input::context_menu::field_padding(frame, input, menu, cx);
        let frame = frame.when(crate::forced_colors_active(cx), |frame| {
            frame.when(
                !disabled && focus.is_focused(window) && window.last_input_was_keyboard(),
                |frame| frame.child(crate::button::focus_ring(cx)),
            )
        });
        v_flex()
            .when(crate::forced_colors_active(cx), |field| {
                field.text_color(if disabled {
                    crate::color("text_disabled", cx).unwrap()
                } else {
                    crate::palette(cx).text
                })
            })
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

// Paint the fill and border together behind the editor or control. The parent
// reserves the border width, so the canvas extends to its outer edge.
pub(crate) fn control_surface(fill: Hsla, border: Hsla, width: Pixels) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let corners =
                Corners::from(window.rem_size() * 0.25).clamp_radii_for_quad_size(bounds.size);
            window.paint_quad(quad(
                bounds,
                corners,
                fill,
                width,
                border,
                BorderStyle::Solid,
            ));
        },
    )
    .absolute()
    .top(-width)
    .bottom(-width)
    .left(-width)
    .right(-width)
}
