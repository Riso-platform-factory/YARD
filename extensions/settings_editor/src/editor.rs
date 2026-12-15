use gpui::{
    AnyElement, App, AppContext, Context, DismissEvent, Entity, EventEmitter, FocusHandle,
    Focusable, Global, InteractiveElement, IntoElement, ParentElement, Render, Role, ScrollHandle,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Window, div,
    prelude::FluentBuilder, px, relative, rems,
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
    Button, Dropdown, Label, LabelSize, List, ListItem, Modal, ModalHeader, ModalView, Section,
    Switch, TextColor, TextInput, TextInputEvent, h_flex, v_flex,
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
    ext.on_action::<Open>(cx, {
        let ext = ext.clone();
        move |_, window, cx| {
            let editor_ext = ext.clone();
            // TODO(settings-ui): Open settings in a separate window. Provide extension access to opening and managing a settings window.
            // https://github.com/Riso-platform-factory/YARD/issues/71
            ext.toggle_modal(window, cx, move |window, cx| {
                SettingsEditor::new(editor_ext, window, cx)
            });
        }
    });
}

mod fields;
mod labels;
use fields::{FieldControl, field_control};
pub use fields::{FieldKind, NumberError, field_kind, field_title, parse_number};
use labels::{field_help, localized_field_title, option_label, section_title, value_label};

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
                WriteRefusal::Invalid(reason) => try_t(cx, reason)
                    .unwrap_or_else(|| t(cx, "settings_editor.error.invalid_value")),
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
    section_scroll: ScrollHandle,
    field_scroll: ScrollHandle,
    selected: Option<&'static str>,
    inputs: HashMap<Rc<str>, FieldInput>,
    errors: HashMap<Rc<str>, FieldError>,
    rendered_rows: Vec<ManagedRow>,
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
        Self {
            ext,
            focus: cx.focus_handle(),
            section_scroll: ScrollHandle::new(),
            field_scroll: ScrollHandle::new(),
            selected: sections.first().map(|section| section.key),
            inputs: HashMap::new(),
            errors: HashMap::new(),
            rendered_rows: Vec::new(),
            _observe: observe,
            _locale_subscription: locale_subscription,
            _theme_subscription: theme_subscription,
        }
    }

    fn refresh_language(&mut self, cx: &mut Context<Self>) {
        if let Some(section) = self.selected {
            for (field, input) in &self.inputs {
                let title = localized_field_title(section, field, cx);
                input
                    .input
                    .update(cx, |input, cx| input.set_label(title, cx));
            }
        }
        cx.notify();
    }

    fn commit(&mut self, section: &'static str, field: &str, cx: &mut Context<Self>) {
        let Some(input) = self
            .inputs
            .get(field)
            .filter(|_| self.selected == Some(section))
        else {
            return;
        };
        let text = input.input.read(cx).text();
        let clearing = input.control.nullable && text.is_empty() && !input.published.is_null;
        if text == input.published.text && !clearing {
            if matches!(
                self.errors.get(field),
                Some(FieldError::Write(WriteRefusal::Invalid(_)))
            ) {
                self.errors.remove(field);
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
                self.record_outcome(field, outcome, cx);
            }
            Err(reason) => {
                tracing::info!(?reason, "refused");
                self.show_error(field, FieldError::Number(reason), cx);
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
        if let Some(section) = self.selected
            && let Some(field) = self.inputs.iter().find_map(|(field, input)| {
                input
                    .input
                    .focus_handle(cx)
                    .is_focused(window)
                    .then(|| field.clone())
            })
        {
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
        if let Some(input) = self.inputs.get_mut(field.as_ref()) {
            if input.published != published {
                input
                    .input
                    .update(cx, |input, cx| input.set_text(&published.text, cx));
                input.published = published;
                self.errors.remove(field.as_ref());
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
            move |this, _, event, _, cx| {
                if *event == TextInputEvent::Confirmed {
                    this.commit(section, &field, cx);
                } else if *event == TextInputEvent::Changed
                    && let Some(input) = this.inputs.get(field.as_ref())
                    && input.input.read(cx).text() == input.published.text
                    && matches!(
                        this.errors.get(field.as_ref()),
                        Some(FieldError::Write(WriteRefusal::Invalid(_)))
                    )
                {
                    this.errors.remove(field.as_ref());
                    cx.notify();
                }
            }
        });
        let blur = cx.on_blur(&focus, window, {
            let field = field.clone();
            move |this, _, cx| this.commit(section, &field, cx)
        });
        self.inputs.insert(
            field,
            FieldInput {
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
        let title = localized_field_title(key, name, cx);
        let field: Rc<str> = name.into();
        let id = format!("field:{key}.{name}");
        let row_id = format!("field-row:{key}.{name}");
        let focus = scroll_focus(&row_id, index, &self.field_scroll, window, cx);
        let value = &section.value[name];
        if yard_settings::is_managed(cx, key, name) {
            let message = t(cx, "settings_editor.managed");
            let value = display_text(&value_label(key, name, value, cx), schema);
            let row = ManagedRow {
                title: title.clone(),
                value: value.clone(),
                message: message.clone(),
            };
            self.rendered_rows.push(row.clone());
            let id = format!("managed:{key}.{name}");
            return v_flex()
                .id(id.clone())
                .debug_selector(|| id)
                .role(Role::Group)
                .a11y_synthetic_children(move |builder| {
                    let value = managed_row_semantics(&row, builder.parent_node());
                    let id = builder.synthetic_node_id("value");
                    builder.push_child(id, value);
                })
                .w_full()
                .gap_1()
                .child(Label::new(title))
                .child(Label::new(value))
                .child(
                    Label::new(message)
                        .size(LabelSize::Small)
                        .color(TextColor::Muted),
                )
                .into_any_element();
        }
        let modified = *value != section.defaults[name];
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
                let _ = view.update(cx, |this, cx| this.record_outcome(&field, outcome, cx));
            }
        };
        let control = match kind {
            FieldKind::Switch => {
                Switch::new(id, title.clone(), value.as_bool().unwrap_or_default())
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
            FieldKind::Text if language_choice => {
                language_dropdown(id, title.clone(), value.as_str(), change.clone(), cx)
                    .into_any_element()
            }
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
                    .child(input)
                    .into_any_element()
            }
            FieldKind::FileOnly => {
                // TODO(settings-ui): Edit objects and arrays in the editor. Add schema-driven controls that validate and save structured values.
                // https://github.com/Riso-platform-factory/YARD/issues/71
                let ext = self.ext.clone();
                let view = cx.weak_entity();
                div()
                    .debug_selector(|| id.clone())
                    .child(
                        Button::new(id, t(cx, "settings_editor.edit_file"))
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
                                            this.errors.remove(field.as_ref());
                                        } else {
                                            this.errors.insert(field.clone(), FieldError::OpenFile);
                                        }
                                        cx.notify();
                                    });
                                }
                            }),
                    )
                    .into_any_element()
            }
        };
        let reset = modified.then(|| {
            let id = format!("reset:{key}.{name}");
            div().debug_selector(|| id.clone()).child(
                Button::new(id, t(cx, "settings_editor.reset"))
                    .aria_label(t_with(
                        cx,
                        "settings_editor.reset_field",
                        &[("title", &title)],
                    ))
                    .on_click(move |_, cx| change(None, cx)),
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
                            Label::new(t(cx, "settings_editor.modified")).color(TextColor::Muted),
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
        v_flex()
            .id(row_id)
            .role(Role::Group)
            .track_focus(&focus)
            .w_full()
            .gap_1()
            .child(content)
            .children(self.errors.get(name).map(|error| {
                Label::new(error.message(self.inputs.get(name), cx)).color(TextColor::Error)
            }))
            .into_any_element()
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

fn language_dropdown(
    id: String,
    title: SharedString,
    configured: Option<&str>,
    change: impl Fn(Option<Value>, &mut App) + 'static,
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
                .child(Dropdown::new(id, title, labels, Some(selected)).on_select(
                    move |index, _, cx| {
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
                    },
                )),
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
        self.rendered_rows.clear();
    }
}

impl Render for SettingsEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.rendered_rows.clear();
        let owner = cx.weak_entity();
        cx.default_global::<RenderedEditors>()
            .0
            .insert(window.window_handle().window_id(), owner);
        let size = window.viewport_size();
        let modal_width = (size.width - px(32.)).clamp(px(1.), px(800.));
        let width = rems(modal_width / window.rem_size());
        let compact = modal_width < rems(40.).to_pixels(yard_ui::ui_font_size(cx));
        // TODO(settings-ui): Search across sections. Add a query that filters described fields by title and help across all sections.
        // https://github.com/Riso-platform-factory/YARD/issues/71
        let sections = yard_settings::described_sections(cx);
        let selected = sections
            .iter()
            .find(|section| Some(section.key) == self.selected);
        let fields = selected
            .and_then(|section| {
                section.schema["properties"]
                    .as_object()
                    .map(|fields| (section, fields))
            })
            .into_iter()
            .flat_map(|(section, fields)| {
                fields
                    .iter()
                    .map(move |(name, schema)| (section, name, schema))
            })
            .enumerate()
            .map(|(index, (section, name, schema))| {
                self.render_field(section, (index, name), schema, compact, window, cx)
            })
            .collect::<Vec<_>>();

        let view = cx.weak_entity();
        let empty = sections.is_empty();
        let rows = sections
            .into_iter()
            .enumerate()
            .map(|(index, section)| {
                let key = section.key;
                let id = format!("section:{key}");
                let focus = scroll_focus(&id, index, &self.section_scroll, window, cx);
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
        let height = (size.height - px(140.)).clamp(px(96.), px(600.));
        Modal::new("settings-editor")
            .width(width)
            .track_focus(&self.focus)
            .header(
                ModalHeader::new()
                    .headline(t(cx, "settings_editor.title"))
                    .on_dismiss({
                        let view = cx.weak_entity();
                        move |window, cx| {
                            let _ = view.update(cx, |this, cx| {
                                this.commit_focused(window, cx);
                                cx.emit(DismissEvent);
                            });
                        }
                    }),
            )
            .section(
                Section::new().child(
                    h_flex()
                        .w_full()
                        .h(height)
                        .items_start()
                        .gap_4()
                        .child(List::navigation(
                            v_flex()
                                .id("settings-sections")
                                .role(Role::ListBox)
                                .aria_label(t(cx, "settings_editor.sections"))
                                .w_1_4()
                                .h_full()
                                .overflow_y_scroll()
                                .track_scroll(&self.section_scroll)
                                .children(rows),
                            true,
                        ))
                        .child(
                            v_flex()
                                .id("settings-fields")
                                .h_full()
                                .min_w_0()
                                .flex_1()
                                .overflow_y_scroll()
                                .gap_3()
                                .pr_2()
                                .when(empty, |panel| {
                                    panel.child(Label::new(t(cx, "settings_editor.empty")))
                                })
                                .track_scroll(&self.field_scroll)
                                .children(fields),
                        ),
                ),
            )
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

/// Current editor semantics, shared with its accessibility attachments.
/// This headless seam does not represent the live AccessKit control subtree.
#[doc(hidden)]
pub fn debug_a11y_snapshot(window: &Window, cx: &App) -> Option<gpui::accesskit::TreeUpdate> {
    use gpui::accesskit::{Node, NodeId, Tree, TreeId, TreeUpdate};
    let editor = cx
        .try_global::<RenderedEditors>()?
        .0
        .get(&window.window_handle().window_id())?
        .upgrade()?;
    let rows = &editor.read(cx).rendered_rows;
    let mut root = Node::new(Role::Dialog);
    let mut nodes = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let id = NodeId(index as u64 * 2 + 2);
        let value_id = NodeId(id.0 + 1);
        root.push_child(id);
        let mut node = Node::new(Role::Group);
        let value = managed_row_semantics(row, &mut node);
        node.push_child(value_id);
        nodes.push((id, node));
        nodes.push((value_id, value));
    }
    nodes.push((NodeId(1), root));
    Some(TreeUpdate {
        nodes,
        tree: Some(Tree::new(NodeId(1))),
        tree_id: TreeId::ROOT,
        focus: NodeId(1),
    })
}
