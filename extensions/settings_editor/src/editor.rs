use gpui::{
    AnyElement, App, AppContext, Context, DismissEvent, Entity, EventEmitter, FocusHandle,
    Focusable, Global, InteractiveElement, IntoElement, ParentElement, Render, RenderOnce, Role,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Subscription, Window, div,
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
use tracing::Instrument;
use yard_i18n::{t, t_with, try_t};
use yard_settings::{DescribedSection, WriteOutcome, WriteRefusal};
use yard_shell::Extension;
use yard_ui::{
    Button, Dropdown, Label, LabelSize, List, ListItem, ModalView, Switch, TextColor, TextInput,
    TextInputEvent, h_flex, v_flex,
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
mod shortcuts;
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

#[derive(Default)]
struct PendingWrites {
    latest: usize,
    remaining: usize,
}

/// The settings editor modal opened by [`Open`].
///
/// Element IDs and GPUI debug selectors use the same names.
/// Page selectors use `settings-nav:<page>`. Field controls use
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
    confirm_file_reset: bool,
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
    selected: Option<String>,
    shortcut_capture: Option<shortcuts::Capture>,
    shortcut_error: Option<(String, yard_keymap::ShortcutError)>,
    advanced: HashMap<String, AdvancedState>,
    field_values: HashMap<String, Value>,
    inputs: HashMap<Rc<str>, FieldInput>,
    errors: HashMap<Rc<str>, FieldError>,
    pending_writes: HashMap<String, PendingWrites>,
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
        let mut observe = yard_settings::observe_described_sections(cx, move |cx| {
            let _ = view.update(cx, |_, cx| cx.notify());
        });
        observe.push(
            cx.observe_global::<yard_keymap::KeymapProblems>(|this, cx| {
                if yard_keymap::keymap_problems(cx).file.is_some() {
                    this.shortcut_capture = None;
                }
                cx.notify();
            }),
        );
        observe.push(
            cx.observe_global::<yard_settings::SettingsFileProblem>(|this, cx| {
                this.confirm_file_reset = false;
                if yard_settings::file_problem(cx).is_none() {
                    this.errors.retain(|_, error| {
                        !matches!(error, FieldError::Write(WriteRefusal::UnreadableFile))
                    });
                }
                cx.notify();
            }),
        );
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
            confirm_file_reset: false,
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
            shortcut_capture: None,
            shortcut_error: None,
            selected: settings_pages(&sections, cx)
                .first()
                .map(SettingsPage::identity),
            advanced: HashMap::new(),
            field_values: HashMap::new(),
            inputs: HashMap::new(),
            errors: HashMap::new(),
            pending_writes: HashMap::new(),
            _observe: observe,
            _locale_subscription: locale_subscription,
            _theme_subscription: theme_subscription,
        }
    }

    fn discard_field_draft(&mut self, section: &str, field: &str, cx: &mut Context<Self>) {
        let base = format!("{section}.{field}");
        let belongs = |key: &str| {
            key == base
                || key.starts_with(&format!("{base}."))
                || key.starts_with(&format!("{base}:"))
        };
        self.errors.retain(|key, _| !belongs(key));
        if let Some(input) = self.inputs.get(base.as_str()) {
            input
                .input
                .update(cx, |text, cx| text.set_text(&input.published.text, cx));
        }
        self.drafts.retain(|key| !belongs(key));
        self.map_drafts.retain(|key, _| !belongs(key));
        self.structured_inputs.retain(|key, state| {
            let Some((kind, path)) = key.split_once(':') else {
                return true;
            };
            if !belongs(path) {
                return true;
            }
            if ["draft", "new-key", "new-value"].contains(&kind) {
                return false;
            }
            state
                .input
                .update(cx, |input, cx| input.set_text(&state.published, cx));
            true
        });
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
        if text == input.published.text
            && !clearing
            && !self.pending_writes.contains_key(&input_key)
        {
            if matches!(
                self.errors.get(input_key.as_str()),
                Some(FieldError::Write(WriteRefusal::Invalid(_)))
            ) {
                self.errors.remove(input_key.as_str());
                cx.notify();
            }
            return;
        }
        let span = tracing::info_span!("settings-editor-change", section, field);
        let _group = span.enter();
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
                let task = save(section, field, value, cx);
                drop(_group);
                self.await_write(input_key, task, span, cx, |_, _, _| {});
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

    fn await_write(
        &mut self,
        key: String,
        task: gpui::Task<WriteOutcome>,
        span: tracing::Span,
        cx: &mut Context<Self>,
        finish: impl FnOnce(&mut Self, WriteOutcome, &mut Context<Self>) + 'static,
    ) {
        let pending = self.pending_writes.entry(key.clone()).or_default();
        pending.latest += 1;
        pending.remaining += 1;
        let token = pending.latest;
        cx.spawn(async move |view, cx| {
            async move {
                let outcome = task.await;
                let _ = view.update(cx, |this, cx| {
                    this.record_outcome(&key, token, outcome, cx);
                    finish(this, outcome, cx);
                });
            }
            .instrument(span)
            .await
        })
        .detach();
    }

    fn reset_field(
        &mut self,
        section: &'static str,
        field: &str,
        task: gpui::Task<WriteOutcome>,
        cx: &mut Context<Self>,
    ) {
        let field = field.to_owned();
        self.await_write(
            format!("{section}.{field}"),
            task,
            tracing::Span::none(),
            cx,
            move |this, outcome, cx| {
                if !matches!(outcome, WriteOutcome::Refused(_)) {
                    this.discard_field_draft(section, &field, cx);
                    this.announce_reset(section, &field);
                    this.pending_focus = Some(format!("field:{section}.{field}"));
                }
            },
        );
    }

    fn record_outcome(
        &mut self,
        field: &str,
        token: usize,
        outcome: WriteOutcome,
        cx: &mut Context<Self>,
    ) {
        let pending = self
            .pending_writes
            .get_mut(field)
            .expect("write registered before completion");
        let latest = token == pending.latest;
        pending.remaining -= 1;
        if pending.remaining == 0 {
            self.pending_writes.remove(field);
        }
        // Scalar drafts supersede one another. Structured edits to the same
        // field can target different items, each with its own finish callback.
        if !latest && self.inputs.contains_key(field) {
            return;
        }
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
        let (focus, anchor) = scroll_focus(&row_id, index, &self.field_scroll, window, cx);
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
        let variant_description = matches!(&kind, FieldKind::Choice(_))
            .then(|| fields::choice_description(&section.schema, schema, value))
            .flatten();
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
                let span =
                    tracing::info_span!("settings-editor-change", section = key, field = %field);
                let task = span.in_scope(|| save(key, &field, value, cx));
                let _ = view.update(cx, |this, cx| {
                    this.await_write(format!("{key}.{field}"), task, span, cx, |_, _, _| {});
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
        let multiline = kind_for_layout(&kind, value);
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
                            let task = save(key, &field, None, cx);
                            let _ = view.update(cx, |this, cx| {
                                this.reset_field(key, &field, task, cx);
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
            .children(field_help(key, name, schema, cx).map(Label::caption))
            .children(variant_description.map(|description| {
                Label::caption(description)
                    .id(format!("choice-description:{key}.{name}"))
                    .color(TextColor::Muted)
            }));
        let content = if !multiline && !compact {
            h_flex()
                .w_full()
                .items_start()
                .gap_3()
                .child(labels.flex_1())
                .child(
                    div()
                        .min_w_0()
                        .w(relative(0.5))
                        .flex()
                        .justify_end()
                        .child(control),
                )
        } else {
            v_flex().w_full().gap_1().child(labels).child(control)
        };
        let row = v_flex()
            .id(row_id)
            .relative()
            .child(anchor)
            .role(Role::Group)
            .aria_label(localized_field_title(key, name, cx))
            .track_focus(&focus)
            .w_full()
            .gap_1()
            .child(content)
            .children(self.errors.get(input_key.as_str()).map(|error| {
                Label::new(error.message(self.inputs.get(input_key.as_str()), cx))
                    .id(format!("error:{key}.{name}"))
                    .color(TextColor::Error)
            }));
        yard_ui::production_a11y_element(row, |_, _, _, _| Vec::new()).into_any_element()
    }
}

fn kind_for_layout(kind: &FieldKind, value: &Value) -> bool {
    matches!(kind, FieldKind::FileOnly)
        || (matches!(kind, FieldKind::Text)
            && value
                .as_str()
                .is_some_and(|text| text.len() > 160 || text.contains('\n')))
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
        .w_full()
        .min_w_0()
        .gap_1()
        .items_start()
        .child(
            div()
                .min_w_0()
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

fn control_anchor(
    id: &str,
    focus: &FocusHandle,
    scroll: &ScrollHandle,
    window: &mut Window,
    cx: &mut App,
    first: bool,
) -> AnyElement {
    let state = window.use_keyed_state(SharedString::from(format!("reveal:{id}")), cx, |_, _| {
        (
            Cell::new(false),
            Rc::new(Cell::new(
                None::<(gpui::Bounds<gpui::Pixels>, gpui::Point<gpui::Pixels>)>,
            )),
        )
    });
    let (previous, bounds) = state.read(cx);
    let focused = window.last_input_was_keyboard() && focus.contains_focused(window, cx);
    let was_focused = previous.replace(focused);
    if focused
        && !was_focused
        && let Some((mut bounds, previous_offset)) = bounds.get()
    {
        bounds.origin += scroll.offset() - previous_offset;
        let viewport = scroll.bounds();
        if bounds.size.height <= viewport.size.height {
            let delta = if bounds.top() < viewport.top() {
                viewport.top() - bounds.top()
            } else if bounds.bottom() > viewport.bottom() {
                viewport.bottom() - bounds.bottom()
            } else {
                gpui::Pixels::ZERO
            };
            if delta != gpui::Pixels::ZERO {
                let mut offset = scroll.offset();
                if first {
                    offset = gpui::Point::default();
                } else {
                    offset.y += delta;
                }
                scroll.set_offset(offset);
            }
        }
    }
    let bounds = bounds.clone();
    let scroll = scroll.clone();
    gpui::canvas(
        move |current, _, _| {
            bounds.set(Some((current, scroll.offset())));
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

// Reveal only on keyboard entry; later redraws and manual scrolling retain their position.
fn scroll_focus(
    id: &str,
    index: usize,
    scroll: &ScrollHandle,
    window: &mut Window,
    cx: &mut App,
) -> (FocusHandle, AnyElement) {
    let state = window.use_keyed_state((SharedString::from(id.to_owned()), index), cx, |_, cx| {
        cx.focus_handle()
    });
    let focus = state.read(cx).clone();
    let marker = control_anchor(id, &focus, scroll, window, cx, index == 0);
    (focus, marker)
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

fn save(
    section: &str,
    field: &str,
    value: Option<Value>,
    cx: &mut App,
) -> gpui::Task<WriteOutcome> {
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
        // TODO(foreground-blocking): Opening settings can create its folder. Prepare it on a worker.
        // https://github.com/Riso-platform-factory/YARD/issues/223
        #[allow(
            clippy::disallowed_methods,
            reason = "TODO(foreground-blocking): settings directory"
        )]
        fs::create_dir_all(parent)?;
    }
    // TODO(foreground-blocking): Opening settings can create the file. Prepare it on a worker.
    // https://github.com/Riso-platform-factory/YARD/issues/223
    #[allow(
        clippy::disallowed_methods,
        reason = "TODO(foreground-blocking): settings file"
    )]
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

#[derive(Default)]
struct AdvancedState {
    expanded: bool,
    automatic: bool,
}

// Pages are independent of registration order; application sections retain theirs.
impl SettingsPage {
    fn identity(&self) -> String {
        if self.group == "app" {
            format!("app:{}", self.key)
        } else {
            self.key.into()
        }
    }
}
struct SettingsPage {
    key: &'static str,
    group: &'static str,
    icon: yard_ui::IconName,
    sections: Vec<&'static str>,
}

fn settings_pages(sections: &[DescribedSection], cx: &App) -> Vec<SettingsPage> {
    use yard_ui::IconName;
    let mut pages = Vec::new();
    for (key, group, icon, keys) in [
        (
            "general",
            "preferences",
            IconName::Settings,
            &["language", "updates"][..],
        ),
        (
            "appearance",
            "preferences",
            IconName::Palette,
            &["theme"][..],
        ),
        (
            "accessibility",
            "preferences",
            IconName::PersonArmsSpread,
            &["accessibility"][..],
        ),
        ("shortcuts", "preferences", IconName::Keyboard, &[][..]),
        ("network", "system", IconName::Globe, &["network"][..]),
        ("extensions", "system", IconName::Plug, &["extensions"][..]),
    ] {
        let registered: Vec<_> = keys
            .iter()
            .copied()
            .filter(|key| {
                sections.iter().any(|s| {
                    s.key == *key && s.schema["x-yard-application"].as_bool() != Some(true)
                })
            })
            .collect();
        if !registered.is_empty()
            || (key == "shortcuts" && yard_keymap::user_keymap_path(cx).is_some())
        {
            pages.push(SettingsPage {
                key,
                group,
                icon,
                sections: registered,
            });
        }
    }
    for section in sections {
        if section.schema["x-yard-application"].as_bool() == Some(true)
            || !pages
                .iter()
                .any(|page| page.sections.contains(&section.key))
        {
            pages.push(SettingsPage {
                key: section.key,
                group: "app",
                icon: IconName::Settings,
                sections: vec![section.key],
            });
        }
    }
    pages
}

fn page_title(page: &SettingsPage, sections: &[DescribedSection], cx: &App) -> SharedString {
    if page.group == "app" {
        section_title(sections.iter().find(|s| s.key == page.key).unwrap(), cx)
    } else {
        t(cx, &format!("settings_editor.page.{}.title", page.key))
    }
}

fn subgroup_for(section: &str, field: &str) -> &'static str {
    match section {
        "language" => "language",
        "updates" => "updates",
        "network" => "proxy",
        "extensions" => "extensions",
        "accessibility" => "accessibility",
        "theme" => match field {
            "ui_font_family" | "ui_font_size" | "ui_density" => "font",
            "color_customizations" => "advanced",
            _ => "theme",
        },
        _ => "",
    }
}

fn settings_heading(title: SharedString, window: &mut Window, cx: &mut App) -> AnyElement {
    let heading = yard_ui::SectionHeader::new(title)
        .render(window, cx)
        .into_element();
    yard_ui::production_a11y_element(heading, |_, _, _, _| Vec::new()).into_any_element()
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
        let compact = size.width < rems(40.).to_pixels(yard_ui::ui_font_size(cx));
        let query = fold_search(self.search.read(cx).text());
        let sections = yard_settings::described_sections(cx);
        for section in &sections {
            if let Some(properties) = section.schema["properties"].as_object() {
                for (field, schema) in properties {
                    let value = section.value.get(field).unwrap_or(&schema["default"]);
                    let key = format!("{}.{}", section.key, field);
                    if self
                        .field_values
                        .get(&key)
                        .is_some_and(|previous| previous != value)
                    {
                        self.discard_field_draft(section.key, field, cx);
                    }
                    self.field_values.insert(key, value.clone());
                }
            }
        }
        let pages = settings_pages(&sections, cx);
        if !pages
            .iter()
            .any(|p| Some(p.identity().as_str()) == self.selected.as_deref())
        {
            self.selected = pages.first().map(SettingsPage::identity);
        }
        let shortcuts_open = self.selected.as_deref() == Some("shortcuts");
        let search_settings = !shortcuts_open && !query.is_empty();
        let mut matched = std::collections::HashSet::new();
        for section in sections.iter().filter(|_| !shortcuts_open) {
            if let Some(properties) = section.schema["properties"].as_object() {
                for (name, schema) in properties {
                    if query.is_empty()
                        || fold_search(&format!(
                            "{}.{} {} {}",
                            section.key,
                            name,
                            localized_field_title(section.key, name, cx),
                            field_help(section.key, name, schema, cx).unwrap_or_default()
                        ))
                        .contains(&query)
                    {
                        matched.insert((section.key, name.as_str()));
                    }
                }
            }
        }
        tracing::trace!(count = matched.len(), "settings-search-matches");
        let matches = |section: &DescribedSection, name: &str, _: &Value, _: &App| {
            matched.contains(&(section.key, name))
        };
        let mut fields = Vec::new();
        fields.extend(self.file_repair_controls(window, cx));
        let mut result_count = 0;
        let mut row_index = 0;
        for page in &pages {
            if !search_settings && Some(page.identity().as_str()) != self.selected.as_deref() {
                continue;
            }
            if search_settings
                && !sections
                    .iter()
                    .filter(|section| page.sections.contains(&section.key))
                    .any(|section| {
                        section.schema["properties"]
                            .as_object()
                            .is_some_and(|properties| {
                                properties
                                    .iter()
                                    .any(|(name, schema)| matches(section, name, schema, cx))
                            })
                    })
            {
                continue;
            }
            let title = page_title(page, &sections, cx);
            if !search_settings {
                fields.push(
                    div()
                        .debug_selector(|| "settings-breadcrumb".into())
                        .child(
                            Label::caption(t_with(
                                cx,
                                "settings_editor.breadcrumb",
                                &[("page", &title)],
                            ))
                            .id("settings-breadcrumb-label"),
                        )
                        .into_any_element(),
                );
                fields.push(
                    div()
                        .debug_selector(|| "settings-page-title".into())
                        .child(
                            yard_ui::Headline::new(title.clone())
                                .id(format!("page-title:{}", page.key)),
                        )
                        .into_any_element(),
                );
                let description = if page.group == "app" {
                    sections
                        .iter()
                        .find(|s| s.key == page.key)
                        .and_then(|s| s.schema["description"].as_str())
                        .map(SharedString::from)
                } else {
                    Some(t(
                        cx,
                        &format!("settings_editor.page.{}.description", page.key),
                    ))
                };
                if let Some(description) = description {
                    fields.push(
                        div()
                            .debug_selector(|| "settings-page-description".into())
                            .child(Label::caption(description).id("settings-description-label"))
                            .into_any_element(),
                    );
                }
            }
            if shortcuts_open {
                result_count = self.render_shortcuts(&query, &mut fields, window, cx);
                break;
            }
            for section in sections.iter().filter(|s| page.sections.contains(&s.key)) {
                fields.extend(self.repair_controls(section, window, cx));
            }
            let subgroups: Vec<&str> = if page.group == "app" {
                vec![page.key]
            } else {
                match page.key {
                    "general" => vec!["language", "updates"],
                    "appearance" => vec!["theme", "font", "advanced"],
                    "accessibility" => vec!["accessibility"],
                    "network" => vec!["proxy"],
                    "extensions" => vec!["extensions"],
                    key => vec![key],
                }
            };
            for subgroup in subgroups {
                let mut members = Vec::new();
                for section in sections.iter().filter(|s| page.sections.contains(&s.key)) {
                    if let Some(properties) = section.schema["properties"].as_object() {
                        for (index, (name, schema)) in properties.iter().enumerate() {
                            if (page.group == "app" || subgroup_for(section.key, name) == subgroup)
                                && matches(section, name, schema, cx)
                            {
                                members.push((section, index, name, schema));
                            }
                        }
                    }
                }
                if members.is_empty() {
                    continue;
                }
                if page.key == "network" && subgroup == "proxy" {
                    members.sort_by_key(|(_, _, name, _)| name.as_str() != "proxy");
                } else if page.key == "appearance" && subgroup == "theme" {
                    members.sort_by_key(|(_, _, name, _)| {
                        ["mode", "light", "dark", "product_icon_theme"]
                            .iter()
                            .position(|field| field == name)
                            .unwrap_or(usize::MAX)
                    });
                }
                result_count += members.len();
                let key = format!("{}.{}", page.identity(), subgroup);
                let heading = if page.group == "app" {
                    title.clone()
                } else {
                    t(cx, &format!("settings_editor.subgroup.{key}"))
                };
                let heading = if query.is_empty() {
                    heading
                } else {
                    format!("{title} › {heading}").into()
                };
                let advanced = subgroup == "advanced" && page.key == "appearance";
                let auto_open = advanced
                    && members.iter().any(|(section, _, name, _)| {
                        !query.is_empty()
                            || self
                                .errors
                                .contains_key(format!("{}.{}", section.key, name).as_str())
                            || yard_settings::saved_section(cx, section.key)
                                .is_some_and(|v| v.get(*name).is_some())
                            || yard_settings::invalid_fields(cx, section.key)
                                .iter()
                                .any(|f| f == *name)
                    });
                let state = self.advanced.entry(key.clone()).or_default();
                if auto_open && !state.automatic {
                    state.expanded = true;
                    tracing::debug!(page = page.key, expanded = true, "advanced opened");
                }
                state.automatic = auto_open;
                let expanded = state.expanded;
                let mut rows = Vec::new();
                if advanced {
                    let id = format!("settings-advanced:{key}");
                    let focus = self
                        .button_handles
                        .entry(id.clone())
                        .or_insert_with(|| cx.focus_handle())
                        .clone();
                    self.controls.insert(id.clone(), focus.clone());
                    let anchor = control_anchor(&id, &focus, &self.field_scroll, window, cx, false);
                    let view = cx.weak_entity();
                    let toggle_key = key.clone();
                    let page_key = page.key;
                    rows.push(
                        div()
                            .relative()
                            .self_start()
                            .p(yard_ui::Space::S8.rems(cx))
                            .debug_selector(|| id.clone())
                            .child(anchor)
                            .child(
                                // TODO(atspi-expanded): Linux AT-SPI reports no expanded state for the Advanced button. Unblocked by an AccessKit release that maps expanded to AT-SPI, reached through a GPUI update.
                                // https://github.com/Riso-platform-factory/YARD/issues/85
                                Button::new(id, t(cx, "settings_editor.advanced"))
                                    .with_focus_handle(focus)
                                    .aria_expanded(expanded)
                                    .end_icon(if expanded {
                                        yard_ui::IconName::ChevronDown
                                    } else {
                                        yard_ui::IconName::ChevronRight
                                    })
                                    .on_click(move |_, cx| {
                                        let _ = view.update(cx, |this, cx| {
                                            let expanded = !expanded;
                                            this.advanced
                                                .entry(toggle_key.clone())
                                                .or_default()
                                                .expanded = expanded;
                                            tracing::debug!(
                                                page = page_key,
                                                expanded,
                                                "advanced toggled"
                                            );
                                            cx.notify();
                                        });
                                    }),
                            )
                            .into_any_element(),
                    );
                }
                if !advanced || expanded {
                    for (section, _index, name, schema) in members {
                        if !rows.is_empty() {
                            rows.push(
                                div()
                                    .h(gpui::px(1.))
                                    .w_full()
                                    .bg(yard_ui::color("border_variant", cx).unwrap())
                                    .into_any_element(),
                            );
                        }
                        let row = self.render_field(
                            section,
                            (row_index, name),
                            schema,
                            compact,
                            window,
                            cx,
                        );
                        row_index += 1;
                        // The outer row includes the managed treatment as well as editable controls.
                        rows.push(
                            div()
                                .debug_selector(|| format!("settings-row:{}.{}", section.key, name))
                                .w_full()
                                .p(yard_ui::Space::S8.rems(cx))
                                .child(row)
                                .into_any_element(),
                        );
                    }
                }
                let card_id = format!("settings-card:{key}");
                let card = yard_ui::raised_frame(v_flex(), cx)
                    .id(card_id.clone())
                    .debug_selector(|| card_id)
                    .w_full()
                    .children(rows);
                let group_id = format!("settings-subgroup:{key}");
                let group = v_flex()
                    .id(group_id.clone())
                    .debug_selector(|| group_id)
                    .role(Role::Group)
                    .aria_label(heading.clone())
                    .w_full()
                    .gap(yard_ui::Space::S8.rems(cx))
                    .child(settings_heading(heading, window, cx))
                    .child(card);
                fields.push(
                    yard_ui::production_a11y_element(group, |_, _, _, _| Vec::new())
                        .into_any_element(),
                );
            }
        }
        let mut groups = Vec::new();
        for group in ["preferences", "system", "app"] {
            let group_pages: Vec<_> = pages
                .iter()
                .enumerate()
                .filter(|(_, p)| p.group == group)
                .collect();
            if group_pages.is_empty() {
                continue;
            }
            let heading = if group == "app" {
                yard_shell::application_window_title(cx)
                    .cloned()
                    .unwrap_or_else(|| t(cx, "settings_editor.title"))
            } else {
                t(cx, &format!("settings_editor.group.{group}"))
            };
            let mut rows = Vec::new();
            for (index, page) in group_pages {
                let key = page.key;
                let title = page_title(page, &sections, cx);
                let id = format!("settings-nav:{}", page.identity());
                let (focus, anchor) = scroll_focus(&id, index, &self.section_scroll, window, cx);
                self.controls.insert(id.clone(), focus.clone());
                let identity = page.identity();
                let selected = Some(identity.as_str()) == self.selected.as_deref();
                let dimmed = search_settings
                    && !page.sections.is_empty()
                    && !sections
                        .iter()
                        .filter(|s| page.sections.contains(&s.key))
                        .any(|s| {
                            s.schema["properties"].as_object().is_some_and(|props| {
                                props.iter().any(|(n, v)| matches(s, n, v, cx))
                            })
                        });
                let view = cx.weak_entity();
                let row = ListItem::new(id.clone())
                    .track_focus(&focus)
                    .aria_role(Role::ListBoxOption)
                    .aria_label(title.clone())
                    .aria_selected(selected)
                    .toggle_state(selected)
                    .child(
                        h_flex()
                            .gap(yard_ui::Space::S8.rems(cx))
                            .child(yard_ui::Icon::new(page.icon).color(if dimmed {
                                TextColor::Disabled
                            } else {
                                TextColor::Default
                            }))
                            .when(!compact, |row| {
                                row.child(Label::new(title.clone()).color(if dimmed {
                                    TextColor::Disabled
                                } else {
                                    TextColor::Default
                                }))
                            }),
                    )
                    .on_click(move |window, cx| {
                        let _ = view.update(cx, |this, cx| {
                            let _group =
                                tracing::info_span!("settings-page-select", page = key).entered();
                            this.commit_focused(window, cx);
                            if !window.last_input_was_keyboard() {
                                focus.focus(window, cx);
                            }
                            if this.selected.as_deref() != Some(identity.as_str()) {
                                this.shortcut_capture = None;
                                this.shortcut_error = None;
                                this.field_scroll.set_offset(gpui::Point::default());
                                this.selected = Some(identity.clone());
                            }
                            cx.notify();
                        });
                    });
                rows.push(
                    div()
                        .id(format!("nav-wrapper:{key}"))
                        .relative()
                        .child(anchor)
                        .debug_selector(|| id)
                        .when(compact, |row| {
                            row.tooltip(yard_ui::Tooltip::text(title.clone()))
                        })
                        .child(row)
                        .into_any_element(),
                );
            }
            let id = format!("settings-group:{group}");
            let group = v_flex()
                .id(id.clone())
                .debug_selector(|| id)
                .role(Role::Group)
                .aria_label(heading.clone())
                .w_full()
                .gap(yard_ui::Space::S4.rems(cx))
                .when(!compact, |element| {
                    element.child(settings_heading(heading, window, cx))
                })
                .children(rows);
            groups.push(
                yard_ui::production_a11y_element(group, |_, _, _, _| Vec::new()).into_any_element(),
            );
        }
        if let Some(mut selector) = self.pending_focus.take() {
            let section = selector.strip_prefix("repair-page:").or_else(|| {
                selector
                    .strip_prefix("field:")
                    .and_then(|field| field.split('.').next())
            });
            let page = section
                .and_then(|section| pages.iter().find(|page| page.sections.contains(&section)));
            let fallback = page
                .map(|page| format!("settings-nav:{}", page.identity()))
                .or_else(|| {
                    if section.is_none() {
                        self.selected
                            .as_ref()
                            .map(|key| format!("settings-nav:{key}"))
                    } else {
                        None
                    }
                });
            if selector.starts_with("repair-page:")
                && let Some(target) = &fallback
            {
                selector = target.clone();
            }
            if let Some(focus) = self
                .controls
                .get(&selector)
                .or_else(|| {
                    if selector.starts_with("field:") {
                        let section = selector.strip_prefix("field:")?.split('.').next()?;
                        self.controls
                            .iter()
                            .filter(|(id, _)| {
                                page.map_or_else(
                                    || id.starts_with(&format!("field:{section}.")),
                                    |page| {
                                        page.sections.iter().any(|section| {
                                            id.starts_with(&format!("field:{section}."))
                                        })
                                    },
                                )
                            })
                            .min_by_key(|(id, _)| *id)
                            .map(|(_, focus)| focus)
                    } else {
                        None
                    }
                })
                .or_else(|| fallback.as_ref().and_then(|id| self.controls.get(id)))
                .cloned()
            {
                window.defer(cx, move |window, cx| focus.focus(window, cx));
            }
        }
        let height = (size.height - rems(5.).to_pixels(yard_ui::ui_font_size(cx)))
            .max(rems(6.).to_pixels(yard_ui::ui_font_size(cx)));
        let root = h_flex()
            .id("settings-editor")
            .role(Role::Pane)
            .aria_label(t(cx, "settings_editor.title"))
            .size_full()
            .p(yard_ui::Space::S16.rems(cx))
            .gap(yard_ui::Space::S16.rems(cx))
            .track_focus(&self.focus)
            .child(List::navigation(
                v_flex()
                    .id("settings-sidebar")
                    .debug_selector(|| "settings-sidebar".into())
                    .role(Role::ListBox)
                    .aria_label(t(cx, "settings_editor.sections"))
                    .w(if compact {
                        yard_ui::Space::S48.rems(cx)
                    } else {
                        yard_ui::Space::S48.rems(cx) * 5.
                    })
                    .flex_shrink_0()
                    .h(height)
                    .overflow_y_scroll()
                    .track_scroll(&self.section_scroll)
                    .gap(yard_ui::Space::S12.rems(cx))
                    .child(
                        div()
                            .debug_selector(|| "settings-search".into())
                            .min_w_0()
                            .w_full()
                            .child(
                                yard_ui::TextField::frame(
                                    self.search.focus_handle(cx).is_focused(window),
                                    cx,
                                )
                                .child(self.search.clone()),
                            ),
                    )
                    .children(groups),
                true,
            ))
            .child(
                v_flex()
                    .id("settings-fields")
                    .max_w(yard_ui::Space::S48.rems(cx) * 16.)
                    .h(height)
                    .min_w_0()
                    .flex_1()
                    .overflow_y_scroll()
                    .gap(yard_ui::Space::S16.rems(cx))
                    .pr_2()
                    .track_scroll(&self.field_scroll)
                    .children(fields)
                    .when(result_count == 0, |panel| {
                        let message = if shortcuts_open {
                            t(cx, "settings_editor.shortcuts.no_matches")
                        } else if query.is_empty() {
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
                    }),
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
#[cfg(any(test, feature = "test-support"))]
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
#[cfg(any(test, feature = "test-support"))]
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
