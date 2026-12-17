use gpui::{
    AnyElement, App, AppContext, Context, DismissEvent, Entity, EventEmitter, FocusHandle,
    Focusable, Global, InteractiveElement, IntoElement, ParentElement, Render, Role, ScrollHandle,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Window, div,
    prelude::FluentBuilder, relative, rems,
};
use serde_json::Value;
use std::{
    cell::Cell,
    collections::HashMap,
    fs,
    io::{self, Write},
    path::Path,
    rc::Rc,
};
use yard_i18n::{t, t_with, try_t};
use yard_settings::{DescribedSection, WriteOutcome, WriteRefusal};
use yard_shell::Extension;
use yard_ui::{
    Button, Dropdown, Label, LabelSize, List, ListItem, ModalView, Section, Switch, TextColor,
    TextInput, TextInputEvent, h_flex, v_flex,
};

gpui::actions!(settings_editor, [Open]);

#[cfg(target_os = "macos")]
const OPEN_KEY: &str = "cmd-,";
#[cfg(not(target_os = "macos"))]
const OPEN_KEY: &str = "ctrl-,";

struct LocaleChanged;
impl Global for LocaleChanged {}

/// Registers the settings editor action and key bindings.
pub fn init(cx: &mut App, ext: &Extension) {
    for (locale, catalog) in [
        ("en", include_str!("../locales/en.json")),
        ("vi", include_str!("../locales/vi.json")),
    ] {
        let _ = ext.register_strings(cx, locale, catalog);
    }
    yard_i18n::on_locale_change(cx, |cx| cx.set_global(LocaleChanged));
    ext.bind_keys(cx, &[(OPEN_KEY, Box::new(Open), "Shell")]);
    ext.register_page(
        cx,
        yard_shell::Page::new("settings_editor.settings").title_key("settings_editor.title"),
        {
            let ext = ext.clone();
            move |window, cx| {
                cx.new(|cx| {
                    let mut editor = SettingsEditor::new(ext.clone(), window, cx);
                    editor.page = true;
                    editor.search.focus_handle(cx).focus(window, cx);
                    editor
                })
                .into()
            }
        },
    );
    ext.on_action::<Open>(cx, {
        let ext = ext.clone();
        move |_, window, cx| {
            ext.open_page(window, cx, "settings_editor.settings");
            if let Some(editor) = cx
                .try_global::<RenderedEditors>()
                .and_then(|editors| editors.0.get(&window.window_handle().window_id()))
                .and_then(|editor| editor.upgrade())
            {
                editor.read(cx).search.focus_handle(cx).focus(window, cx);
            }
        }
    });
}

mod fields;
mod labels;
mod structured;
use fields::{FieldControl, field_control};
pub use fields::{FieldKind, NumberError, field_kind, field_title, parse_number};
use labels::{field_help, localized_field_title, option_label, section_title, value_label};

#[derive(Clone)]
enum FieldError {
    Number(NumberError),
    Write(WriteRefusal),
    OpenFile,
}

fn number_error_message(error: NumberError, kind: Option<&FieldKind>, cx: &App) -> SharedString {
    match (error, kind) {
        (NumberError::NotAnInteger, _) => t(cx, "settings_editor.error.whole"),
        (
            NumberError::BelowMinimum,
            Some(FieldKind::Number {
                minimum: Some(bound),
                ..
            }),
        ) => t_with(
            cx,
            "settings_editor.error.minimum",
            &[("bound", &bound.to_string())],
        ),
        (
            NumberError::AboveMaximum,
            Some(FieldKind::Number {
                maximum: Some(bound),
                ..
            }),
        ) => t_with(
            cx,
            "settings_editor.error.maximum",
            &[("bound", &bound.to_string())],
        ),
        (NumberError::BelowMinimum | NumberError::AboveMaximum, _) => {
            t(cx, "settings_editor.error.range")
        }
        _ => t(cx, "settings_editor.error.number"),
    }
}

impl FieldError {
    fn message(&self, input: Option<&FieldInput>, cx: &App) -> SharedString {
        match self {
            Self::Number(reason) => {
                number_error_message(*reason, input.map(|input| &input.control.kind), cx)
            }
            Self::Write(reason) => match reason {
                WriteRefusal::Managed => t(cx, "settings_editor.managed"),
                WriteRefusal::UnknownSection
                | WriteRefusal::UnknownField
                | WriteRefusal::TypeMismatch => t(cx, "settings_editor.error.unavailable"),
                WriteRefusal::NonObjectSection => t(cx, "settings_editor.error.non_object"),
                WriteRefusal::Invalid(reason) => {
                    try_t(cx, reason).unwrap_or_else(|| (*reason).into())
                }
                WriteRefusal::InvalidValue => t(cx, "settings_editor.error.invalid_value"),
                WriteRefusal::UnreadableFile => t(cx, "settings_editor.error.read"),
                WriteRefusal::WriteFailed => t(cx, "settings_editor.error.write"),
                WriteRefusal::ConcurrentChange => t(cx, "settings_editor.error.concurrent"),
            },
            Self::OpenFile => t(cx, "settings_editor.error.open"),
        }
    }
}

struct FieldInput {
    section: &'static str,
    field: Rc<str>,
    input: Entity<TextInput>,
    control: FieldControl,
    published: PublishedInput,
    _confirm: Subscription,
    _blur: Subscription,
}

#[derive(PartialEq)]
struct PublishedInput {
    text: String,
    is_null: bool,
}

/// The settings editor modal opened by [`Open`].
///
/// Element IDs and GPUI debug selectors use the same names.
/// Section selectors use `section:<section>`. Field controls use
/// `field:<section>.<field>`. Zed's context menu exposes its options by
/// their labels through `MENU_ITEM-<label>` debug selectors.
/// Reset buttons use `reset:<section>.<field>`.
pub struct SettingsEditor {
    ext: Extension,
    focus: FocusHandle,
    structured_inputs: HashMap<String, structured::StructuredInput>,
    drafts: std::collections::HashSet<String>,
    map_drafts: HashMap<String, Value>,
    repair_section: Option<String>,
    page: bool,
    search: Entity<TextInput>,
    controls: HashMap<String, FocusHandle>,
    button_handles: HashMap<String, FocusHandle>,
    control_ids: HashMap<String, usize>,
    pending_focus: Option<String>,
    announcements: Vec<yard_ui::Toast>,
    _search_subscription: Subscription,
    section_scroll: ScrollHandle,
    field_scroll: ScrollHandle,
    selected: Option<&'static str>,
    inputs: HashMap<Rc<str>, FieldInput>,
    errors: HashMap<Rc<str>, FieldError>,
    _locale_subscription: Subscription,
    _theme_subscription: Subscription,
    _observe: Vec<Subscription>,
}

impl SettingsEditor {
    /// Creates the view for use with [`Extension::toggle_modal`].
    pub fn new(ext: Extension, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let _group = tracing::info_span!("settings-editor-open").entered();
        let sections = yard_settings::described_sections(cx);
        let view = cx.weak_entity();
        let observe = yard_settings::observe_described_sections(cx, move |cx| {
            let _ = view.update(cx, |_, cx| cx.notify());
        });
        let locale_subscription = cx.observe_global::<LocaleChanged>(Self::refresh_language);
        let theme_subscription =
            cx.observe_global::<yard_ui::ThemeListChanged>(|_, cx| cx.notify());
        let window_id = window.window_handle().window_id();
        let owner = cx.weak_entity();
        cx.on_release(move |_: &mut Self, cx| {
            if cx
                .try_global::<RenderedEditors>()
                .and_then(|editors| editors.0.get(&window_id))
                == Some(&owner)
            {
                cx.global_mut::<RenderedEditors>().0.remove(&window_id);
            }
        })
        .detach();
        tracing::debug!(sections = sections.len(), "opened");
        let search = cx.new(|cx| {
            let search = t(cx, "settings_editor.search");
            TextInput::new(window, cx)
                .label(search.clone())
                .placeholder(search)
        });
        let search_subscription = cx.subscribe(&search, |_, _, _, cx| cx.notify());
        Self {
            search,
            structured_inputs: HashMap::new(),
            drafts: std::collections::HashSet::new(),
            map_drafts: HashMap::new(),
            repair_section: None,
            page: false,
            controls: HashMap::new(),
            button_handles: HashMap::new(),
            control_ids: HashMap::new(),
            pending_focus: None,
            announcements: Vec::new(),
            _search_subscription: search_subscription,
            ext,
            focus: cx.focus_handle(),
            section_scroll: ScrollHandle::new(),
            field_scroll: ScrollHandle::new(),
            selected: sections.first().map(|section| section.key),
            inputs: HashMap::new(),
            errors: HashMap::new(),
            _observe: observe,
            _locale_subscription: locale_subscription,
            _theme_subscription: theme_subscription,
        }
    }

    fn announce_reset(&mut self, section: &'static str, field: &str) {
        let field = field.to_owned();
        self.announcements.push(yard_ui::Toast::localized(
            yard_ui::ToastKind::Info,
            move |cx| {
                t_with(
                    cx,
                    "settings_editor.announcement.reset",
                    &[("title", &localized_field_title(section, &field, cx))],
                )
            },
        ));
    }

    fn field_description(
        &self,
        key: &str,
        name: &str,
        schema: &Value,
        cx: &App,
    ) -> Option<SharedString> {
        let input_key = format!("{key}.{name}");
        let help = field_help(key, name, schema, cx);
        let error = self
            .errors
            .get(input_key.as_str())
            .map(|error| error.message(self.inputs.get(input_key.as_str()), cx));
        match (help, error) {
            (Some(help), Some(error)) => Some(format!("{help} {error}").into()),
            (help, error) => help.or(error),
        }
    }

    fn refresh_language(&mut self, cx: &mut Context<Self>) {
        self.search.update(cx, |input, cx| {
            let search = t(cx, "settings_editor.search");
            input.set_label(search.clone(), cx);
            input.set_placeholder(search, cx);
        });
        {
            for input in self.inputs.values() {
                let title = localized_field_title(input.section, &input.field, cx);
                input
                    .input
                    .update(cx, |input, cx| input.set_label(title, cx));
            }
        }
        cx.notify();
    }

    fn commit(&mut self, section: &'static str, field: &str, cx: &mut Context<Self>) {
        let input_key = format!("{section}.{field}");
        let Some(input) = self.inputs.get(input_key.as_str()) else {
            return;
        };
        let text = input.input.read(cx).text();
        let clearing = input.control.nullable && text.is_empty() && !input.published.is_null;
        if text == input.published.text && !clearing {
            if matches!(
                self.errors.get(input_key.as_str()),
                Some(FieldError::Write(WriteRefusal::Invalid(_)))
            ) {
                self.errors.remove(input_key.as_str());
                cx.notify();
            }
            return;
        }
        let _group = tracing::info_span!("settings-editor-change", section, field).entered();
        let value = if clearing {
            Ok(None)
        } else {
            match &input.control.kind {
                FieldKind::Text => Ok(Some(Value::String(text.to_owned()))),
                kind => parse_number(text, kind).map(Some),
            }
        };
        match value {
            Ok(value) => {
                let outcome = save(section, field, value, cx);
                self.record_outcome(&input_key, outcome, cx);
            }
            Err(reason) => {
                tracing::info!(?reason, "refused");
                self.show_error(&input_key, FieldError::Number(reason), cx);
            }
        }
    }

    fn show_error(&mut self, field: &str, error: FieldError, cx: &mut Context<Self>) {
        if !matches!(error, FieldError::Write(WriteRefusal::Invalid(_)))
            && let Some(input) = self.inputs.get(field)
        {
            input
                .input
                .update(cx, |text, cx| text.set_text(&input.published.text, cx));
        }
        let announcement = error.clone();
        let kind = self
            .inputs
            .get(field)
            .map(|input| input.control.kind.clone());
        self.announcements.push(yard_ui::Toast::localized(
            yard_ui::ToastKind::Info,
            move |cx| match &announcement {
                FieldError::Number(error) => number_error_message(*error, kind.as_ref(), cx),
                error => error.message(None, cx),
            },
        ));
        self.errors.insert(field.into(), error);
        cx.notify();
    }

    fn record_outcome(&mut self, field: &str, outcome: WriteOutcome, cx: &mut Context<Self>) {
        if let WriteOutcome::Refused(reason) = outcome {
            tracing::info!(?reason, "refused");
            self.show_error(field, FieldError::Write(reason), cx);
        } else {
            self.errors.remove(field);
            cx.notify();
        }
    }

    fn commit_focused(&mut self, window: &Window, cx: &mut Context<Self>) {
        if let Some((section, field)) = self.inputs.values().find_map(|input| {
            input
                .input
                .focus_handle(cx)
                .is_focused(window)
                .then(|| (input.section, input.field.clone()))
        }) {
            self.commit(section, &field, cx);
        }
    }

    fn input(
        &mut self,
        section: &'static str,
        field: Rc<str>,
        control: FieldControl,
        published: PublishedInput,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextInput> {
        let input_key: Rc<str> = format!("{section}.{field}").into();
        if let Some(input) = self.inputs.get_mut(input_key.as_ref()) {
            if input.published != published {
                input
                    .input
                    .update(cx, |input, cx| input.set_text(&published.text, cx));
                input.published = published;
                self.errors.remove(input_key.as_ref());
            }
            return input.input.clone();
        }
        let title = localized_field_title(section, &field, cx);
        let input = cx.new(|cx| {
            let mut input = TextInput::new(window, cx).label(title);
            input.set_text(&published.text, cx);
            input
        });
        let focus = input.focus_handle(cx);
        let confirm = cx.subscribe_in(&input, window, {
            let field = field.clone();
            let input_key = input_key.clone();
            move |this, _, event, _, cx| {
                if *event == TextInputEvent::Confirmed {
                    this.commit(section, &field, cx);
                } else if *event == TextInputEvent::Changed
                    && let Some(input) = this.inputs.get(input_key.as_ref())
                    && input.input.read(cx).text() == input.published.text
                    && matches!(
                        this.errors.get(input_key.as_ref()),
                        Some(FieldError::Write(WriteRefusal::Invalid(_)))
                    )
                {
                    this.errors.remove(input_key.as_ref());
                    cx.notify();
                }
            }
        });
        let blur = cx.on_blur(&focus, window, {
            let field = field.clone();
            move |this, _, cx| this.commit(section, &field, cx)
        });
        self.inputs.insert(
            input_key,
            FieldInput {
                section,
                field,
                input: input.clone(),
                control,
                published,
                _confirm: confirm,
                _blur: blur,
            },
        );
        input
    }

    fn render_field(
        &mut self,
        section: &DescribedSection,
        field: (usize, &str),
        schema: &Value,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (index, name) = field;
        let key = section.key;
        let input_key = format!("{key}.{name}");
        let title = localized_field_title(key, name, cx);
        let field: Rc<str> = name.into();
        let id = format!("field:{key}.{name}");
        let row_id = format!("field-row:{key}.{name}");
        let focus = scroll_focus(&row_id, index, &self.field_scroll, window, cx);
        let value = section.value.get(name).unwrap_or(&schema["default"]);
        if yard_settings::is_managed(cx, key, name) {
            let message = t(cx, "settings_editor.managed");
            let value = display_text(&value_label(key, name, value, cx), schema);
            let row = ManagedRow {
                title: title.clone(),
                value: value.clone(),
                message: message.clone(),
            };
            let id = format!("managed:{key}.{name}");
            let element = v_flex()
                .id(id.clone())
                .debug_selector(|| id)
                .role(Role::Group)
                .w_full()
                .gap_1()
                .child(Label::new(title))
                .child(Label::new(value))
                .child(
                    Label::new(message)
                        .size(LabelSize::Small)
                        .color(TextColor::Muted),
                )
                .into_element();
            return yard_ui::production_a11y_element(element, move |id, node, _, _| {
                let value = managed_row_semantics(&row, node);
                // GPUI uses this same documented synthetic-child identity.
                use std::hash::{Hash, Hasher};
                let mut hash = std::hash::DefaultHasher::new();
                id.0.hash(&mut hash);
                "value".hash(&mut hash);
                vec![(gpui::accesskit::NodeId(hash.finish()), value)]
            })
            .into_any_element();
        }
        let modified =
            yard_settings::saved_section(cx, key).is_some_and(|saved| saved.get(name).is_some());
        let FieldControl { mut kind, nullable } = field_control(&section.schema, schema);
        let language_choice = (key, name) == ("language", "locale") && kind == FieldKind::Text;
        let appearance = match (key, name) {
            ("theme", "dark") => Some(yard_ui::ThemeAppearance::Dark),
            ("theme", "light") => Some(yard_ui::ThemeAppearance::Light),
            _ => None,
        };
        let theme_choices = appearance
            .zip(value.as_str())
            .map(|(appearance, selected)| {
                let choices = yard_ui::theme_choices(cx, appearance, selected);
                kind =
                    FieldKind::Choice(choices.iter().map(|entry| entry.name.to_string()).collect());
                choices
            });
        let view = cx.weak_entity();
        let change = {
            let field = field.clone();
            move |value, cx: &mut App| {
                let _group =
                    tracing::info_span!("settings-editor-change", section = key, field = %field)
                        .entered();
                let outcome = save(key, &field, value, cx);
                let _ = view.update(cx, |this, cx| {
                    this.record_outcome(&format!("{key}.{field}"), outcome, cx)
                });
            }
        };
        let control_description = self.field_description(key, name, schema, cx);
        let invalid = self.errors.contains_key(input_key.as_str());
        let control_focus = self
            .button_handles
            .entry(id.clone())
            .or_insert_with(|| cx.focus_handle())
            .clone();
        self.controls.insert(id.clone(), control_focus.clone());
        let control = match kind {
            FieldKind::Switch if nullable => {
                let change = change.clone();
                Dropdown::new(
                    id,
                    title.clone(),
                    vec![
                        t(cx, "settings_editor.value.on"),
                        t(cx, "settings_editor.value.off"),
                        t(cx, "settings_editor.follow_system"),
                    ],
                    Some(if value.is_null() {
                        2
                    } else if value.as_bool() == Some(true) {
                        0
                    } else {
                        1
                    }),
                )
                .with_focus_handle(control_focus.clone())
                .field_accessibility(control_description.clone(), invalid)
                .on_select(move |index, _, cx| {
                    change(
                        Some(match index {
                            0 => Value::Bool(true),
                            1 => Value::Bool(false),
                            _ => Value::Null,
                        }),
                        cx,
                    )
                })
                .into_any_element()
            }
            FieldKind::Switch => {
                Switch::new(id, title.clone(), value.as_bool().unwrap_or_default())
                    .with_focus_handle(control_focus.clone())
                    .field_accessibility(control_description.clone(), invalid)
                    .on_toggle({
                        let change = change.clone();
                        move |on, _, cx| change(Some(Value::Bool(on)), cx)
                    })
                    .into_any_element()
            }
            FieldKind::Choice(options) => {
                let selected = value
                    .as_str()
                    .and_then(|value| options.iter().position(|option| option == value))
                    .or_else(|| (nullable && value.is_null()).then_some(options.len()));
                let preserve_selection = theme_choices.is_some();
                let labels = if let Some(choices) = theme_choices {
                    choices.iter().map(|entry| entry.label(cx)).collect()
                } else {
                    options
                        .iter()
                        .map(|option| option_label(key, name, option, cx))
                        .chain(nullable.then(|| default_choice_label(&options, cx)))
                        .collect()
                };
                Dropdown::new(id, title.clone(), labels, selected)
                    .with_focus_handle(control_focus.clone())
                    .field_accessibility(control_description.clone(), invalid)
                    .dismiss_on_theme_list_change(preserve_selection)
                    .on_select({
                        let change = change.clone();
                        move |index, _, cx| {
                            if preserve_selection && selected == Some(index) {
                                return;
                            }
                            if let Some(option) = options.get(index) {
                                change(Some(Value::String(option.clone())), cx);
                            } else if nullable && index == options.len() {
                                change(None, cx);
                            }
                        }
                    })
                    .into_any_element()
            }
            FieldKind::Text if language_choice => language_dropdown(
                id,
                title.clone(),
                value.as_str(),
                change.clone(),
                control_focus.clone(),
                control_description.clone(),
                invalid,
                cx,
            )
            .into_any_element(),
            FieldKind::Text | FieldKind::Number { .. } => {
                let published = if let Some(text) = value.as_str() {
                    display_text(text, schema)
                } else if value.is_number() {
                    value.to_string()
                } else {
                    String::new()
                };
                let input = self.input(
                    key,
                    field.clone(),
                    FieldControl { kind, nullable },
                    PublishedInput {
                        text: published,
                        is_null: value.is_null(),
                    },
                    window,
                    cx,
                );
                div()
                    .id(id.clone())
                    .debug_selector(|| id)
                    .w_full()
                    .child(
                        yard_ui::TextField::frame(input.focus_handle(cx).is_focused(window), cx)
                            .child(input),
                    )
                    .into_any_element()
            }
            FieldKind::FileOnly => {
                if fields::supported_value(&section.schema, schema, value) {
                    self.controls.remove(&id);
                    self.render_structured(key, name, schema, value, window, cx)
                } else {
                    let ext = self.ext.clone();
                    let view = cx.weak_entity();
                    v_flex()
                        .debug_selector(|| id.clone())
                        .gap_1()
                        .child(
                            Label::new(t(cx, "settings_editor.unsupported_shape"))
                                .id(format!("unsupported:{key}.{name}")),
                        )
                        .child(
                            Button::new(id, t(cx, "settings_editor.edit_file"))
                                .with_focus_handle(control_focus.clone())
                                .aria_label(t_with(
                                    cx,
                                    "settings_editor.edit_field",
                                    &[("title", &title)],
                                ))
                                .on_click({
                                    let field = field.clone();
                                    move |_, cx| {
                                        let opened =
                                            yard_settings::settings_path(cx).is_some_and(|path| {
                                                ensure_settings_file(&path).is_ok()
                                                    && ext.open_path(&path, cx).is_ok()
                                            });
                                        let _ = view.update(cx, |this, cx| {
                                            if opened {
                                                this.errors
                                                    .remove(format!("{key}.{field}").as_str());
                                            } else {
                                                this.errors.insert(
                                                    format!("{key}.{field}").into(),
                                                    FieldError::OpenFile,
                                                );
                                            }
                                            cx.notify();
                                        });
                                    }
                                }),
                        )
                        .into_any_element()
                }
            }
        };
        let description = control_description;
        if let Some(input) = self.inputs.get(input_key.as_str()) {
            input.input.update(cx, |input, cx| {
                input.set_field_accessibility(
                    description.clone(),
                    self.errors.contains_key(input_key.as_str()),
                    cx,
                )
            });
            self.controls
                .insert(format!("field:{key}.{name}"), input.input.focus_handle(cx));
        }
        let reset = modified.then(|| {
            let id = format!("reset:{key}.{name}");
            div().debug_selector(|| id.clone()).child(
                Button::new(id, t(cx, "settings_editor.reset"))
                    .aria_label(t_with(
                        cx,
                        "settings_editor.reset_field",
                        &[("title", &title)],
                    ))
                    .on_click({
                        let view = cx.weak_entity();
                        let field = field.clone();
                        move |_, cx| {
                            let outcome = save(key, &field, None, cx);
                            let _ = view.update(cx, |this, cx| {
                                let accepted = !matches!(outcome, WriteOutcome::Refused(_));
                                this.record_outcome(&format!("{key}.{field}"), outcome, cx);
                                if accepted {
                                    this.announce_reset(key, &field);
                                }
                                this.pending_focus = Some(format!("field:{key}.{field}"));
                            });
                        }
                    }),
            )
        });
        let labels = v_flex()
            .min_w_0()
            .gap_1()
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .when(language_choice, |row| row.flex_wrap())
                    .child(Label::new(title))
                    .when(modified, |row| {
                        row.child(
                            Label::new(t(cx, "settings_editor.modified"))
                                .id(format!("modified:{key}.{name}"))
                                .color(TextColor::Muted),
                        )
                    })
                    .children(reset),
            )
            .children(field_help(key, name, schema, cx).map(|help| {
                let help = Label::new(help).color(TextColor::Muted);
                if language_choice {
                    help.size(LabelSize::Small)
                } else {
                    help
                }
            }));
        let content = if language_choice && !compact {
            h_flex()
                .w_full()
                .items_start()
                .gap_3()
                .child(labels.flex_1())
                .child(div().min_w_0().max_w(relative(0.55)).child(control))
        } else {
            v_flex().w_full().gap_1().child(labels).child(control)
        };
        let row = v_flex()
            .id(row_id)
            .role(Role::Group)
            .aria_label(localized_field_title(key, name, cx))
            .track_focus(&focus)
            .w_full()
            .gap_1()
            .child(content)
            .children(self.errors.get(input_key.as_str()).map(|error| {
                Label::new(error.message(self.inputs.get(input_key.as_str()), cx))
                    .color(TextColor::Error)
            }));
        yard_ui::production_a11y_element(row, |_, _, _, _| Vec::new()).into_any_element()
    }
}

// Mask before putting saved text into TextInput so accessibility and copy agree.
fn display_text(value: &str, schema: &Value) -> String {
    if schema["x-yard-url-credentials"].as_str() == Some("hide")
        && let Some(at) = value.rfind('@')
    {
        let prefix_end = value
            .find(':')
            .filter(|colon| {
                let scheme = &value[..*colon];
                scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                    && scheme
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
            })
            .map_or(0, |colon| {
                colon
                    + 1
                    + value[colon + 1..]
                        .bytes()
                        .take_while(|b| matches!(b, b'/' | b'\\'))
                        .count()
            });
        return format!("{}•••{}", &value[..prefix_end.min(at)], &value[at..]);
    }
    value.to_owned()
}

#[allow(clippy::too_many_arguments)]
fn language_dropdown(
    id: String,
    title: SharedString,
    configured: Option<&str>,
    change: impl Fn(Option<Value>, &mut App) + 'static,
    focus: FocusHandle,
    description: Option<SharedString>,
    invalid: bool,
    cx: &App,
) -> impl IntoElement {
    let languages = yard_i18n::catalog_languages(cx);
    let follow_system = t(cx, "settings_editor.language.follow_system");
    let mut name_counts = HashMap::new();
    for language in &languages {
        *name_counts.entry(language.endonym.as_str()).or_insert(0) += 1;
    }
    let mut labels = vec![follow_system.clone()];
    labels.extend(languages.iter().map(|language| {
        if language.endonym == follow_system || name_counts[language.endonym.as_str()] > 1 {
            format!("{} ({})", language.endonym, language.tag).into()
        } else {
            language.endonym.clone()
        }
    }));
    let mut fallback = false;
    let selected = match configured {
        None => 0,
        Some(tag) => languages
            .iter()
            .position(|language| language.tag.eq_ignore_ascii_case(tag))
            .map_or_else(
                || {
                    let selected = labels.len();
                    let blank = tag.trim().is_empty();
                    labels.push(if blank {
                        t(cx, "settings_editor.language.empty_tag")
                    } else {
                        tag.into()
                    });
                    fallback = blank || yard_i18n::locale(cx).as_str() == "en";
                    selected
                },
                |index| index + 1,
            ),
    };

    v_flex()
        .gap_1()
        .items_start()
        .child(
            div()
                .max_w(relative(1.))
                .whitespace_nowrap()
                .text_ellipsis()
                .child(
                    Dropdown::new(id, title, labels, Some(selected))
                        .with_focus_handle(focus)
                        .field_accessibility(description, invalid)
                        .on_select(move |index, _, cx| {
                            if index == 0 {
                                change(None, cx);
                            } else if let Some(language) = languages.get(index - 1) {
                                let current =
                                    &yard_settings::get::<yard_i18n::LanguageSettings>(cx).locale;
                                if !current
                                    .as_deref()
                                    .is_some_and(|tag| language.tag.eq_ignore_ascii_case(tag))
                                {
                                    change(Some(Value::String(language.tag.to_string())), cx);
                                }
                            }
                        }),
                ),
        )
        .when(fallback, |row| {
            row.child(
                Label::new(t(cx, "settings_editor.language.english_fallback"))
                    .size(LabelSize::Small)
                    .color(TextColor::Muted),
            )
        })
}

// Scroll on entry so a focused row stays reachable without pinning manual scrolling.
fn scroll_focus(
    id: &str,
    index: usize,
    scroll: &ScrollHandle,
    window: &mut Window,
    cx: &mut App,
) -> FocusHandle {
    let id = SharedString::from(id.to_owned());
    let state = window.use_keyed_state((id, index), cx, |_, cx| {
        (cx.focus_handle(), Cell::new(false))
    });
    let (focus, was_focused) = state.read(cx);
    let focused = window.last_input_was_keyboard() && focus.contains_focused(window, cx);
    if focused && !was_focused.get() {
        scroll.scroll_to_item(index);
    }
    was_focused.set(focused);
    focus.clone()
}

fn default_choice_label(options: &[String], cx: &App) -> SharedString {
    for label in [
        t(cx, "settings_editor.use_default"),
        t(cx, "settings_editor.use_default_setting"),
    ] {
        if !options.iter().any(|option| option == label.as_str()) {
            return label;
        }
    }
    // An enum may contain both labels. Keep the reset entry distinct.
    (2..)
        .map(|index| {
            t_with(
                cx,
                "settings_editor.use_default_numbered",
                &[("index", &index.to_string())],
            )
        })
        .find(|label| !options.iter().any(|option| option == label.as_str()))
        .expect("finite option list")
}

fn save(section: &str, field: &str, value: Option<Value>, cx: &mut App) -> WriteOutcome {
    match value {
        Some(value) => yard_settings::write_value(cx, section, field, value),
        None => yard_settings::reset_value(cx, section, field),
    }
}

fn ensure_settings_file(path: &Path) -> io::Result<()> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
        Ok(mut file) => file.write_all(b"{}\n"),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error),
    }
}

impl EventEmitter<DismissEvent> for SettingsEditor {}

impl Focusable for SettingsEditor {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ModalView for SettingsEditor {
    fn on_hide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // This cleanup runs exactly once after the current update if the window
        // stays open. Closing it before the deferred hook runs skips this cleanup;
        // window-close cleanup must not rely on it. Registry cleanup also runs
        // when the editor is released.
        let window_id = window.window_handle().window_id();
        if cx
            .try_global::<RenderedEditors>()
            .and_then(|editors| editors.0.get(&window_id))
            == Some(&cx.weak_entity())
        {
            cx.global_mut::<RenderedEditors>().0.remove(&window_id);
        }
    }
}

impl Render for SettingsEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.controls.clear();
        for announcement in std::mem::take(&mut self.announcements) {
            self.ext.show_toast(announcement, window, cx);
        }
        self.controls
            .insert("settings-search".into(), self.search.focus_handle(cx));
        let owner = cx.weak_entity();
        cx.default_global::<RenderedEditors>()
            .0
            .insert(window.window_handle().window_id(), owner);
        let size = window.viewport_size();
        let modal_width = size.width;
        let compact = modal_width < rems(40.).to_pixels(yard_ui::ui_font_size(cx));
        let query = fold_search(self.search.read(cx).text());
        let sections = yard_settings::described_sections(cx);
        let matches = |section: &DescribedSection, name: &str, schema: &Value, cx: &App| {
            query.is_empty()
                || fold_search(&format!(
                    "{}.{} {} {}",
                    section.key,
                    name,
                    localized_field_title(section.key, name, cx),
                    field_help(section.key, name, schema, cx).unwrap_or_default()
                ))
                .contains(&query)
        };
        let sections: Vec<_> = sections
            .into_iter()
            .filter(|section| {
                query.is_empty()
                    || section.schema["properties"]
                        .as_object()
                        .is_some_and(|fields| {
                            fields
                                .iter()
                                .any(|(name, schema)| matches(section, name, schema, cx))
                        })
            })
            .collect();
        let mut fields = Vec::new();
        for section in &sections {
            if (query.is_empty() && Some(section.key) != self.selected)
                || section.schema["properties"].as_object().is_none()
            {
                continue;
            }
            fields.extend(self.repair_controls(section, window, cx));
            for (index, (name, schema)) in section.schema["properties"]
                .as_object()
                .unwrap()
                .iter()
                .enumerate()
            {
                if matches(section, name, schema, cx) {
                    fields.push(self.render_field(
                        section,
                        (index, name),
                        schema,
                        compact,
                        window,
                        cx,
                    ));
                }
            }
        }
        let view = cx.weak_entity();
        let empty = sections.is_empty();
        let rows = sections
            .into_iter()
            .enumerate()
            .map(|(index, section)| {
                let key = section.key;
                let id = format!("section:{key}");
                let focus = scroll_focus(&id, index, &self.section_scroll, window, cx);
                self.controls.insert(id.clone(), focus.clone());
                let selected = Some(key) == self.selected;
                let title = section_title(&section, cx);
                let view = view.clone();
                div().debug_selector(|| id.clone()).child(
                    ListItem::new(id)
                        .track_focus(&focus)
                        .aria_role(Role::ListBoxOption)
                        .aria_label(title.clone())
                        .aria_selected(selected)
                        .toggle_state(selected)
                        .child(Label::new(title))
                        .on_click(move |window, cx| {
                            let _ = view.update(cx, |this, cx| {
                                if this.selected != Some(key) {
                                    this.commit_focused(window, cx);
                                    if !window.last_input_was_keyboard() {
                                        focus.focus(window, cx);
                                    }
                                    this.field_scroll.set_offset(gpui::Point::default());
                                    this.selected = Some(key);
                                    this.inputs.clear();
                                    this.errors.clear();
                                    cx.notify();
                                }
                            });
                        }),
                )
            })
            .collect::<Vec<_>>();
        if let Some(selector) = self.pending_focus.take() {
            let fallback = self.selected.map(|section| format!("section:{section}"));
            if let Some(focus) = self
                .controls
                .get(&selector)
                .or_else(|| {
                    fallback
                        .as_ref()
                        .and_then(|selector| self.controls.get(selector))
                })
                .cloned()
            {
                window.defer(cx, move |window, cx| focus.focus(window, cx));
            }
        }
        let height = (size.height - rems(8.).to_pixels(yard_ui::ui_font_size(cx)))
            .max(rems(6.).to_pixels(yard_ui::ui_font_size(cx)));
        let root = v_flex()
            .id("settings-editor")
            .role(Role::Pane)
            .aria_label(t(cx, "settings_editor.title"))
            .size_full()
            .p(yard_ui::Space::S16.rems(cx))
            .gap(yard_ui::Space::S12.rems(cx))
            .track_focus(&self.focus)
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        yard_ui::Headline::new(t(cx, "settings_editor.title"))
                            .size(yard_ui::HeadlineSize::Small),
                    )
                    .child(
                        div()
                            .debug_selector(|| "settings-search".into())
                            .flex_1()
                            .child(
                                yard_ui::TextField::frame(
                                    self.search.focus_handle(cx).is_focused(window),
                                    cx,
                                )
                                .child(self.search.clone()),
                            ),
                    )
                    .when(!self.page, |root| {
                        root.child(div().debug_selector(|| "settings-close".into()).child(
                            Button::new("settings-close", t(cx, "settings_editor.close")).on_click(
                                {
                                    let view = cx.weak_entity();
                                    move |window, cx| {
                                        let _ = view.update(cx, |this, cx| {
                                            this.commit_focused(window, cx);
                                            if this.page {
                                                this.ext.close_page(
                                                    window,
                                                    cx,
                                                    "settings_editor.settings",
                                                );
                                            } else {
                                                cx.emit(DismissEvent);
                                            }
                                        });
                                    }
                                },
                            ),
                        ))
                    }),
            )
            .child(
                Section::new().child(
                    h_flex()
                        .w_full()
                        .h(height)
                        .when(compact, |body| body.flex_col())
                        .items_start()
                        .gap_4()
                        .child(List::navigation(
                            v_flex()
                                .id("settings-sections")
                                .role(Role::ListBox)
                                .aria_label(t(cx, "settings_editor.sections"))
                                .w_1_4()
                                .h_full()
                                .when(compact, |nav| {
                                    nav.w_full().h(yard_ui::Space::S48.rems(cx) * 3.)
                                })
                                .overflow_y_scroll()
                                .track_scroll(&self.section_scroll)
                                .children(rows),
                            true,
                        ))
                        .child(
                            v_flex()
                                .id("settings-fields")
                                .max_w(yard_ui::Space::S48.rems(cx) * 16.)
                                .h_full()
                                .when(compact, |fields| fields.w_full().h_0())
                                .min_w_0()
                                .flex_1()
                                .overflow_y_scroll()
                                .gap_3()
                                .pr_2()
                                .when(empty, |panel| {
                                    let message = if query.is_empty() {
                                        t(cx, "settings_editor.empty")
                                    } else {
                                        t(cx, "settings_editor.no_matches")
                                    };
                                    panel.child(yard_ui::production_a11y_element(
                                        div()
                                            .id("settings-no-matches")
                                            .debug_selector(|| "settings-no-matches".into())
                                            .role(Role::Label)
                                            .aria_label(message.clone())
                                            .aria_value(message.clone())
                                            .child(Label::new(message)),
                                        |_, _, _, _| Vec::new(),
                                    ))
                                })
                                .track_scroll(&self.field_scroll)
                                .children(fields),
                        ),
                ),
            );
        yard_ui::production_a11y_element(root, |_, _, _, _| Vec::new())
    }
}

#[derive(Default)]
struct RenderedEditors(HashMap<gpui::WindowId, gpui::WeakEntity<SettingsEditor>>);
impl Global for RenderedEditors {}

#[derive(Clone)]
struct ManagedRow {
    title: SharedString,
    value: String,
    message: SharedString,
}

fn managed_row_semantics(
    row: &ManagedRow,
    node: &mut gpui::accesskit::Node,
) -> gpui::accesskit::Node {
    node.set_label(row.title.to_string());
    node.set_description(row.message.to_string());
    let mut value = gpui::accesskit::Node::new(Role::Label);
    value.set_value(row.value.clone());
    value
}

/// Latest nodes supplied by yard_ui's production producer.
/// GPUI's window root, tree focus and assembled parent links are unavailable.
#[doc(hidden)]
pub fn debug_a11y_snapshot(window: &Window, cx: &App) -> Option<gpui::accesskit::TreeUpdate> {
    let editor = cx
        .try_global::<RenderedEditors>()?
        .0
        .get(&window.window_handle().window_id())?
        .upgrade()?;
    if editor.read(cx).page && !yard_shell::page_is_visible(window, cx, "settings_editor.settings")
    {
        return None;
    }
    Some(yard_ui::debug_production_a11y_snapshot(window, cx))
}

/// Returns the handle used by the currently rendered production control.
#[doc(hidden)]
pub fn debug_control_focus(window: &Window, cx: &App, selector: &str) -> Option<FocusHandle> {
    let editor = cx
        .try_global::<RenderedEditors>()?
        .0
        .get(&window.window_handle().window_id())?
        .upgrade()?;
    editor.read(cx).controls.get(selector).cloned()
}

fn fold_search(text: &str) -> String {
    yard_i18n::search_key(text)
}
