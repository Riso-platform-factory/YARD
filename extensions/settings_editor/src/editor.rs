use gpui::{
    AnyElement, App, AppContext, Context, DismissEvent, Entity, EventEmitter, FocusHandle,
    Focusable, Global, InteractiveElement, IntoElement, ParentElement, Render, RenderOnce, Role,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Subscription, Window, div,
    prelude::FluentBuilder, relative, rems,
};
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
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
        // register_strings reports catalog errors and reserved namespaces.
        ext.register_strings(cx, locale, catalog).ok();
    }
    yard_i18n::on_locale_change(cx, |cx| cx.set_global(LocaleChanged));
    ext.bind_keys(cx, &[(OPEN_KEY, Box::new(Open), "Shell")]);
    let page_editors: Rc<RefCell<HashMap<gpui::WindowId, gpui::WeakEntity<SettingsEditor>>>> =
        Default::default();
    ext.register_page(
        cx,
        yard_shell::Page::new("settings_editor.settings").title_key("settings_editor.title"),
        {
            let ext = ext.clone();
            let page_editors = page_editors.clone();
            move |window, cx| {
                let window_id = window.window_handle().window_id();
                let view = cx.new(|cx| {
                    let mut editor = SettingsEditor::new(ext.clone(), window, cx);
                    editor.page = true;
                    editor.search.focus_handle(cx).focus(window, cx);
                    let owner = cx.weak_entity();
                    let page_editors = page_editors.clone();
                    cx.on_release(move |_: &mut SettingsEditor, _| {
                        let mut editors = page_editors.borrow_mut();
                        if editors.get(&window_id) == Some(&owner) {
                            editors.remove(&window_id);
                        }
                    })
                    .detach();
                    editor
                });
                page_editors
                    .borrow_mut()
                    .insert(window_id, view.downgrade());
                view.into()
            }
        },
    );
    ext.on_action::<Open>(cx, {
        let ext = ext.clone();
        move |_, window, cx| {
            if !ext.request_modal_close(window, cx) {
                return;
            }
            ext.open_page(window, cx, "settings_editor.settings");
            let window_id = window.window_handle().window_id();
            let editor = page_editors
                .borrow()
                .get(&window_id)
                .and_then(|editor| editor.upgrade());
            if let Some(editor) = editor {
                #[cfg(any(test, feature = "test-support"))]
                cx.default_global::<TestEditors>()
                    .0
                    .insert(window_id, editor.downgrade());
                editor.read(cx).search.focus_handle(cx).focus(window, cx);
            }
        }
    });
}

mod fields;
mod labels;
mod shortcuts;
mod structured;
use fields::{FieldControl, FontRole, SYSTEM_FONT, TextControl, field_control};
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

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct FieldPath {
    pub(super) section: &'static str,
    pub(super) field: Rc<str>,
}

impl FieldPath {
    pub(super) fn new(section: &'static str, field: impl Into<Rc<str>>) -> Self {
        Self {
            section,
            field: field.into(),
        }
    }

    pub(super) fn selector(&self, prefix: &str) -> String {
        format!("{prefix}:{}.{}", self.section, self.field)
    }

    pub(super) fn part_base(&self, nested: &[Rc<str>]) -> String {
        let mut out = format!("{}.{}", self.section, self.field);
        for segment in nested {
            out.push('.');
            out.push_str(segment);
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct PartKey {
    pub(super) nested: Vec<Rc<str>>,
    pub(super) role: PartRole,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum PartRole {
    Property,
    Item(usize),
    MapKey(Rc<str>),
    MapValue(Rc<str>),
    NewItem,
    NewMapKey,
    NewMapValue,
}

impl PartRole {
    pub(super) fn is_new_entry(&self) -> bool {
        matches!(self, Self::NewItem | Self::NewMapKey | Self::NewMapValue)
    }

    pub(super) fn selector(&self, path: &FieldPath, nested: &[Rc<str>]) -> String {
        let base = path.part_base(nested);
        match self {
            Self::Property => format!("field:{base}"),
            Self::Item(index) => format!("item:{base}:{index}"),
            Self::MapKey(key) => format!("key:{base}:{key}"),
            Self::MapValue(key) => format!("value:{base}:{key}"),
            Self::NewItem => format!("draft:{base}"),
            Self::NewMapKey => format!("new-key:{base}"),
            Self::NewMapValue => format!("new-value:{base}"),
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

#[derive(Default)]
struct PendingWrites {
    latest: usize,
    remaining: usize,
    list_edits: usize,
    displayed: Option<Rc<Value>>,
}

#[derive(Default)]
struct FieldState {
    value: Option<Value>,
    input: Option<FieldInput>,
    error: Option<FieldError>,
    pending: PendingWrites,
    drafts: HashMap<Vec<Rc<str>>, Option<Value>>,
    parts: HashMap<PartKey, structured::StructuredInput>,
}

impl FieldState {
    fn discard_draft(&mut self, cx: &mut App) {
        self.error = None;
        if let Some(input) = &self.input {
            input
                .input
                .update(cx, |text, cx| text.set_text(&input.published.text, cx));
        }
        self.drafts.clear();
        self.parts.retain(|key, state| {
            if key.role.is_new_entry() {
                return false;
            }
            state
                .input
                .update(cx, |input, cx| input.set_text(&state.published, cx));
            true
        });
    }

    fn sync_parts(&mut self, value: &Value, changed: bool, pending: bool, cx: &mut App) {
        self.parts.retain(|key, state| {
            if key.role.is_new_entry() {
                return pending || !changed;
            }
            let Some(text) = structured::part_text(key, value) else {
                return pending;
            };
            let dirty = state.input.read(cx).text() != state.published;
            if (!pending && changed) || (!dirty && state.published != text) {
                state
                    .input
                    .update(cx, |input, cx| input.set_text(&text, cx));
                state.published = text;
            }
            true
        });
    }
}

enum FocusTarget {
    Field(FieldPath),
    SectionNav(&'static str),
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct GroupKey {
    page: String,
    group: String,
}

#[derive(PartialEq, Eq, Hash)]
enum ControlKey {
    Named(&'static str),
    Navigation(String),
    Advanced(GroupKey),
    Shortcut(&'static str, String, usize),
    Row(FieldPath),
    Part(FieldPath, PartKey),
    Action(FieldPath, Vec<Rc<str>>, PartAction),
    RepairField(FieldPath),
    RepairSection(&'static str),
}

#[derive(PartialEq, Eq, Hash)]
enum PartAction {
    List(&'static str, usize),
    Remove(Rc<str>),
    Add,
    ConfirmAdd,
}

impl ControlKey {
    fn property(path: &FieldPath, nested: &[Rc<str>]) -> Self {
        Self::Part(path.clone(), PartKey::at(nested, PartRole::Property))
    }

    fn selector(&self) -> String {
        match self {
            Self::Named(name) => (*name).into(),
            Self::Navigation(page) => format!("settings-nav:{page}"),
            Self::Advanced(key) => format!("settings-advanced:{}.{}", key.page, key.group),
            Self::Shortcut(verb, action, 0) => format!("shortcut-{verb}:{action}"),
            Self::Shortcut(verb, action, index) => format!("shortcut-{verb}:{action}:{index}"),
            Self::Row(path) => path.selector("field-row"),
            Self::Part(path, part) => part.role.selector(path, &part.nested),
            Self::Action(path, nested, action) => {
                let base = path.part_base(nested);
                match action {
                    PartAction::List(verb, index) => format!("{verb}:{base}:{index}"),
                    PartAction::Remove(key) => format!("remove:{base}:{key}"),
                    PartAction::Add => format!("add:{base}"),
                    PartAction::ConfirmAdd => format!("confirm-add:{base}"),
                }
            }
            Self::RepairField(path) => path.selector("repair-field"),
            Self::RepairSection(section) => format!("repair-section:{section}"),
        }
    }
}

struct ControlState {
    focus: FocusHandle,
    drawn: bool,
}

/// The settings editor opened by [`Open`].
pub struct SettingsEditor {
    ext: Extension,
    focus: FocusHandle,
    fields: HashMap<FieldPath, FieldState>,
    repair_section: Option<&'static str>,
    confirm_file_reset: bool,
    page: bool,
    search: Entity<TextInput>,
    controls: HashMap<ControlKey, ControlState>,
    focus_target: Option<FocusTarget>,
    _search_subscription: Subscription,
    section_scroll: ScrollHandle,
    field_scroll: ScrollHandle,
    selected: Option<String>,
    shortcut_capture: Option<shortcuts::Capture>,
    shortcut_error: Option<(String, yard_keymap::ShortcutError)>,
    advanced: HashMap<GroupKey, AdvancedState>,
    fonts: Option<Vec<SharedString>>,
    theme_preview: Option<yard_ui::ThemePreview>,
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
        let mut observe = vec![yard_settings::observe_described_sections(cx, move |cx| {
            // Fails only when the view has gone.
            view.update(cx, |this, cx| {
                this.sync_described(&yard_settings::described_sections(cx), cx);
                cx.notify();
            })
            .ok();
        })];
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
                    let sections = yard_settings::described_sections(cx);
                    for (path, state) in &mut this.fields {
                        if matches!(
                            state.error,
                            Some(FieldError::Write(WriteRefusal::UnreadableFile))
                        ) {
                            state.error = None;
                            sync_field_a11y(path, state, &sections, cx);
                        }
                    }
                    this.sync_advanced(&Screen::new(this, &sections, cx), cx);
                }
                cx.notify();
            }),
        );
        observe.push(cx.observe_global::<yard_ui::MissingFontChanged>(|_, cx| {
            cx.notify();
        }));
        let text_system = cx.text_system().clone();
        cx.spawn(async move |this, cx| {
            let names = cx
                .background_executor()
                .spawn(async move { clean_font_names(text_system.all_font_names()) })
                .await;
            // Fails only when the view has gone.
            this.update(cx, |this, cx| {
                this.fonts = Some(names);
                cx.notify();
            })
            .ok();
        })
        .detach();
        let locale_subscription = cx.observe_global::<LocaleChanged>(Self::refresh_language);
        let theme_subscription =
            cx.observe_global::<yard_ui::ThemeListChanged>(|_, cx| cx.notify());
        #[cfg(any(test, feature = "test-support"))]
        {
            let window_id = window.window_handle().window_id();
            let owner = cx.weak_entity();
            cx.default_global::<TestEditors>()
                .0
                .insert(window_id, owner.clone());
            cx.on_release(move |_: &mut Self, cx| unregister_test_editor(window_id, &owner, cx))
                .detach();
        }
        tracing::debug!(sections = sections.len(), "opened");
        let search = cx.new(|cx| {
            let search = t(cx, "settings_editor.search");
            TextInput::new(window, cx)
                .label(search.clone())
                .placeholder(search)
        });
        let search_subscription = cx.subscribe(&search, |this, _, _, cx| {
            let sections = yard_settings::described_sections(cx);
            this.sync_advanced(&Screen::new(this, &sections, cx), cx);
            cx.notify();
        });
        let mut editor = Self {
            search,
            fields: HashMap::new(),
            repair_section: None,
            confirm_file_reset: false,
            page: false,
            controls: HashMap::new(),
            focus_target: None,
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
            fonts: None,
            theme_preview: None,
            _observe: observe,
            _locale_subscription: locale_subscription,
            _theme_subscription: theme_subscription,
        };
        editor.sync_described(&sections, cx);
        editor
    }

    fn font_options(&self, current: &str) -> (Vec<String>, Option<usize>) {
        let mut values = Vec::new();
        match &self.fonts {
            None => {
                values.push(current.to_owned());
                if current != SYSTEM_FONT {
                    values.push(SYSTEM_FONT.to_owned());
                }
            }
            Some(installed) => {
                if current != SYSTEM_FONT && !installed.iter().any(|name| name.as_ref() == current)
                {
                    values.push(current.to_owned());
                }
                values.push(SYSTEM_FONT.to_owned());
                values.extend(installed.iter().map(|name| name.to_string()));
            }
        }
        let selected = values.iter().position(|name| name == current);
        (values, selected)
    }

    fn sync_described(&mut self, sections: &[DescribedSection], cx: &mut Context<Self>) {
        for section in sections {
            if let Some(properties) = section.schema["properties"].as_object() {
                for (field, schema) in properties {
                    let path = FieldPath::new(section.key, field.as_str());
                    sync_field(
                        &path,
                        self.fields.entry(path.clone()).or_default(),
                        section,
                        schema,
                        sections,
                        cx,
                    );
                }
            }
        }
        self.sync_advanced(&Screen::new(self, sections, cx), cx);
    }

    fn sync_advanced(&mut self, screen: &Screen<'_>, cx: &App) {
        for page in screen.shown_pages() {
            for group in page.groups.iter().filter(|g| g.collapsed) {
                let key = page.group_key(group);
                let auto_open = group.fields.iter().any(|(section, name, _)| {
                    !screen.query.is_empty()
                        || self
                            .fields
                            .get(&FieldPath::new(section.key, *name))
                            .is_some_and(|state| state.error.is_some())
                        || yard_settings::saved_section(cx, section.key)
                            .is_some_and(|v| v.get(*name).is_some())
                        || yard_settings::invalid_fields(cx, section.key)
                            .iter()
                            .any(|f| f == *name)
                });
                let state = self.advanced.entry(key).or_default();
                if auto_open && !state.automatic {
                    state.expanded = true;
                    tracing::debug!(page = page.key, expanded = true, "advanced opened");
                }
                state.automatic = auto_open;
            }
        }
    }

    fn sync_error_a11y(&mut self, path: &FieldPath, cx: &mut App) {
        let sections = yard_settings::described_sections(cx);
        if let Some(state) = self.fields.get(path) {
            sync_field_a11y(path, state, &sections, cx);
        }
        self.sync_advanced(&Screen::new(self, &sections, cx), cx);
    }

    fn discard_field_draft(&mut self, path: &FieldPath, cx: &mut Context<Self>) {
        if let Some(state) = self.fields.get_mut(path) {
            state.discard_draft(cx);
        }
        self.sync_error_a11y(path, cx);
    }

    fn refresh_language(&mut self, cx: &mut Context<Self>) {
        self.search.update(cx, |input, cx| {
            let search = t(cx, "settings_editor.search");
            input.set_label(search.clone(), cx);
            input.set_placeholder(search, cx);
        });
        let sections = yard_settings::described_sections(cx);
        for (path, state) in &self.fields {
            sync_field_a11y(path, state, &sections, cx);
        }
        cx.notify();
    }

    fn commit(&mut self, path: &FieldPath, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.fields.get_mut(path) else {
            return;
        };
        let Some(input) = &state.input else {
            return;
        };
        let text = input.input.read(cx).text();
        let clearing = input.control.nullable && text.is_empty() && !input.published.is_null;
        if text == input.published.text && !clearing && state.pending.remaining == 0 {
            if matches!(
                state.error,
                Some(FieldError::Write(WriteRefusal::Invalid(_)))
            ) {
                state.error = None;
                self.sync_error_a11y(path, cx);
                cx.notify();
            }
            return;
        }
        let span = tracing::info_span!(
            "settings-editor-change",
            section = path.section,
            field = %path.field
        );
        let _group = span.enter();
        let value = if clearing {
            Ok(None)
        } else {
            match &input.control.kind {
                kind @ FieldKind::Number { .. } => parse_number(text, kind).map(Some),
                _ => Ok(Some(Value::String(text.to_owned()))),
            }
        };
        match value {
            Ok(value) => {
                let task = save(path.section, &path.field, value, cx);
                drop(_group);
                self.await_write(path.clone(), task, span, window, cx, |_, _, _, _| {});
            }
            Err(reason) => {
                tracing::info!(?reason, "refused");
                self.show_error(path, FieldError::Number(reason), window, cx);
            }
        }
    }

    fn show_error(
        &mut self,
        path: &FieldPath,
        error: FieldError,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = self.fields.entry(path.clone()).or_default();
        if !matches!(error, FieldError::Write(WriteRefusal::Invalid(_)))
            && let Some(input) = &state.input
        {
            input
                .input
                .update(cx, |text, cx| text.set_text(&input.published.text, cx));
        }
        let kind = state.input.as_ref().map(|input| input.control.kind.clone());
        state.error = Some(error.clone());
        self.ext.show_toast(error_toast(error, kind), window, cx);
        self.sync_error_a11y(path, cx);
        cx.notify();
    }

    fn await_write(
        &mut self,
        path: FieldPath,
        task: gpui::Task<WriteOutcome>,
        span: tracing::Span,
        window: &mut Window,
        cx: &mut Context<Self>,
        finish: impl FnOnce(&mut Self, WriteOutcome, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let pending = &mut self.fields.entry(path.clone()).or_default().pending;
        pending.latest += 1;
        pending.remaining += 1;
        let token = pending.latest;
        cx.spawn_in(window, async move |view, cx| {
            async move {
                let outcome = task.await;
                // Fails only when the view or window has gone.
                view.update_in(cx, |this, window, cx| {
                    this.record_outcome(&path, token, outcome, window, cx);
                    finish(this, outcome, window, cx);
                })
                .ok();
            }
            .instrument(span)
            .await
        })
        .detach();
    }

    fn is_settings_visible(&self, window: &Window, cx: &App) -> bool {
        !self.page || yard_shell::page_is_visible(window, cx, "settings_editor.settings")
    }

    fn control_focus(&mut self, key: ControlKey, cx: &App) -> FocusHandle {
        let control = self.controls.entry(key).or_insert_with(|| ControlState {
            focus: cx.focus_handle(),
            drawn: true,
        });
        control.drawn = true;
        control.focus.clone()
    }

    fn register_focus(&mut self, key: ControlKey, focus: FocusHandle) {
        self.controls
            .insert(key, ControlState { focus, drawn: true });
    }

    fn drawn_focus(&self, key: &ControlKey) -> Option<&FocusHandle> {
        self.controls
            .get(key)
            .filter(|state| state.drawn)
            .map(|state| &state.focus)
    }

    fn resolve_focus(
        &self,
        target: &FocusTarget,
        screen: &Screen<'_>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let section = match target {
            FocusTarget::Field(path) => path.section,
            FocusTarget::SectionNav(section) => *section,
        };
        let Some(page) = screen.pages.iter().find(|p| p.sections.contains(&section)) else {
            return;
        };
        let handle = match target {
            FocusTarget::SectionNav(_) => None,
            FocusTarget::Field(path) => {
                let mut first = None;
                let mut found = None;
                if screen
                    .shown_pages()
                    .any(|p| p.identity() == page.identity())
                {
                    for group in &page.groups {
                        let hidden = group.collapsed
                            && screen.query.is_empty()
                            && !self
                                .advanced
                                .get(&page.group_key(group))
                                .is_some_and(|s| s.expanded);
                        if hidden {
                            continue;
                        }
                        for (section, name, _) in &group.fields {
                            let candidate = FieldPath::new(section.key, *name);
                            if let Some(handle) =
                                self.drawn_focus(&ControlKey::property(&candidate, &[]))
                            {
                                first.get_or_insert(handle);
                                if &candidate == path {
                                    found = Some(handle);
                                }
                            }
                        }
                    }
                }
                found.or(first)
            }
        }
        .or_else(|| self.drawn_focus(&ControlKey::Navigation(page.identity())))
        .cloned();
        if let Some(focus) = handle {
            window.defer(cx, move |window, cx| focus.focus(window, cx));
        }
    }

    fn reset_field(
        &mut self,
        path: FieldPath,
        task: gpui::Task<WriteOutcome>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = path.clone();
        self.await_write(
            path,
            task,
            tracing::Span::none(),
            window,
            cx,
            move |this, outcome, window, cx| {
                if !matches!(outcome, WriteOutcome::Refused(_)) {
                    this.discard_field_draft(&target, cx);
                    let section = target.section;
                    let field = target.field.clone();
                    this.ext.show_toast(
                        yard_ui::Toast::localized(yard_ui::ToastKind::Info, move |cx| {
                            let schema = structured::field_schema_for(
                                &FieldPath::new(section, field.clone()),
                                cx,
                            );
                            t_with(
                                cx,
                                "settings_editor.announcement.reset",
                                &[(
                                    "title",
                                    &localized_field_title(section, &field, &schema, cx),
                                )],
                            )
                        }),
                        window,
                        cx,
                    );
                    if this.is_settings_visible(window, cx) {
                        this.focus_target = Some(FocusTarget::Field(target));
                    }
                }
            },
        );
    }

    fn record_outcome(
        &mut self,
        path: &FieldPath,
        token: usize,
        outcome: WriteOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = self
            .fields
            .get_mut(path)
            .expect("write registered before completion");
        let latest = token == state.pending.latest;
        state.pending.remaining -= 1;
        let has_scalar_input = state.input.is_some();
        // Scalar drafts supersede one another. Structured edits to the same
        // field can target different items, each with its own finish callback.
        if !latest && has_scalar_input {
            return;
        }
        if let WriteOutcome::Refused(reason) = outcome {
            tracing::info!(?reason, "refused");
            self.show_error(path, FieldError::Write(reason), window, cx);
        } else {
            state.error = None;
            self.sync_error_a11y(path, cx);
            cx.notify();
        }
        if self
            .fields
            .get(path)
            .is_some_and(|state| state.pending.remaining == 0)
        {
            let sections = yard_settings::described_sections(cx);
            if let Some(section) = sections.iter().find(|s| s.key == path.section)
                && let Some(schema) = section.schema["properties"].get(path.field.as_ref())
            {
                sync_field(
                    path,
                    self.fields.entry(path.clone()).or_default(),
                    section,
                    schema,
                    &sections,
                    cx,
                );
            }
            self.sync_advanced(&Screen::new(self, &sections, cx), cx);
        }
    }

    fn commit_focused(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.fields.iter().find_map(|(path, state)| {
            state
                .input
                .as_ref()
                .is_some_and(|input| input.input.focus_handle(cx).is_focused(window))
                .then(|| path.clone())
        }) {
            self.commit(&path, window, cx);
        }
    }

    fn input(
        &mut self,
        path: &FieldPath,
        control: FieldControl,
        published: PublishedInput,
        (title, description, invalid): (SharedString, Option<SharedString>, bool),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextInput> {
        let state = self.fields.entry(path.clone()).or_default();
        if let Some(input) = &state.input {
            return input.input.clone();
        }
        let input = cx.new(|cx| {
            let mut input = TextInput::new(window, cx).label(title);
            input.set_text(&published.text, cx);
            input.set_field_accessibility(description, invalid, cx);
            input
        });
        let focus = input.focus_handle(cx);
        let confirm = cx.subscribe_in(&input, window, {
            let path = path.clone();
            move |this, _, event, window, cx| {
                if *event == TextInputEvent::Confirmed {
                    this.commit(&path, window, cx);
                } else if *event == TextInputEvent::Changed
                    && let Some(state) = this.fields.get_mut(&path)
                    && let Some(input) = &state.input
                    && input.input.read(cx).text() == input.published.text
                    && matches!(
                        state.error,
                        Some(FieldError::Write(WriteRefusal::Invalid(_)))
                    )
                {
                    state.error = None;
                    this.sync_error_a11y(&path, cx);
                    cx.notify();
                }
            }
        });
        let blur = cx.on_blur(&focus, window, {
            let path = path.clone();
            move |this, window, cx| this.commit(&path, window, cx)
        });
        self.fields.entry(path.clone()).or_default().input = Some(FieldInput {
            input: input.clone(),
            control,
            published,
            _confirm: confirm,
            _blur: blur,
        });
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
        let path = FieldPath::new(key, name);
        let title = localized_field_title(key, name, schema, cx);
        let focus = self.control_focus(ControlKey::Row(path.clone()), cx);
        let row_id = gpui::ElementId::from(&focus);
        let anchor = control_anchor(&focus, &self.field_scroll, window, cx, index == 0);
        let value = section.value.get(name).unwrap_or(&schema["default"]);
        if yard_settings::is_managed(cx, key, name) {
            let message = t(cx, "settings_editor.managed");
            let value = display_text(&value_label(key, name, value, cx), schema);
            let row = ManagedRow {
                title: title.clone(),
                value: value.clone(),
                message: message.clone(),
            };
            let element = v_flex()
                .id((row_id, "managed"))
                .debug_selector(|| path.selector("managed"))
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
        let FieldControl {
            mut kind,
            nullable,
            text_control,
        } = field_control(&section.schema, schema);
        let variant_description = matches!(&kind, FieldKind::Choice(_))
            .then(|| fields::choice_description(&section.schema, schema, value))
            .flatten();
        let language_choice = text_control == Some(TextControl::Language);
        let appearance = match text_control {
            Some(TextControl::Theme(appearance)) => Some(appearance),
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
            let path = path.clone();
            let view = view.clone();
            move |value, window: &mut Window, cx: &mut App| {
                let span = tracing::info_span!(
                    "settings-editor-change",
                    section = path.section,
                    field = %path.field
                );
                let task = span.in_scope(|| save(path.section, &path.field, value, cx));
                // Fails only when the view has gone.
                view.update(cx, |this, cx| {
                    let preview = this.theme_preview.take();
                    this.await_write(path.clone(), task, span, window, cx, move |_, _, _, _| {
                        drop(preview);
                    });
                })
                .ok();
            }
        };
        let error = field_error(self.fields.get(&path), text_control, cx);
        let invalid = error.is_some();
        let control_description =
            join_description(field_help(key, name, schema, cx), error.clone());
        let field_key = ControlKey::property(&path, &[]);
        let id = gpui::ElementId::from((row_id.clone(), "control"));
        let font_role = match text_control {
            Some(TextControl::Font(role)) => Some(role),
            _ => None,
        };
        let selectable = (matches!(kind, FieldKind::Switch | FieldKind::Choice(_))
            && !language_choice)
            || font_role.is_some();
        let multiline = !language_choice && font_role.is_none() && kind_for_layout(&kind, value);
        let control = match kind {
            _ if language_choice => language_dropdown(
                path.selector("field"),
                title.clone(),
                value.as_str(),
                change.clone(),
                self.control_focus(field_key, cx),
                control_description.clone(),
                invalid,
                cx,
            )
            .into_any_element(),
            _ if let Some(role) = font_role => {
                let current = value
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| role.default_family());
                let (values, selected) = self.font_options(current);
                let labels = values
                    .iter()
                    .map(|font| option_label(key, name, font, cx))
                    .collect();
                let change = change.clone();
                Dropdown::new(id, title.clone(), labels, selected)
                    .searchable()
                    .with_focus_handle(self.control_focus(field_key, cx))
                    .field_accessibility(control_description.clone(), invalid)
                    .on_select(move |index, window, cx| {
                        if selected != Some(index)
                            && let Some(font) = values.get(index)
                        {
                            change(Some(Value::String(font.clone())), window, cx);
                        }
                    })
                    .into_any_element()
            }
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
                .with_focus_handle(self.control_focus(field_key, cx))
                .field_accessibility(control_description.clone(), invalid)
                .on_select(move |index, window, cx| {
                    change(
                        Some(match index {
                            0 => Value::Bool(true),
                            1 => Value::Bool(false),
                            _ => Value::Null,
                        }),
                        window,
                        cx,
                    )
                })
                .into_any_element()
            }
            FieldKind::Switch => {
                Switch::new(id, title.clone(), value.as_bool().unwrap_or_default())
                    .with_focus_handle(self.control_focus(field_key, cx))
                    .field_accessibility(control_description.clone(), invalid)
                    .on_toggle({
                        let change = change.clone();
                        move |on, window, cx| change(Some(Value::Bool(on)), window, cx)
                    })
                    .into_any_element()
            }
            FieldKind::Choice(options) => {
                let selected = value
                    .as_str()
                    .and_then(|value| options.iter().position(|option| option == value))
                    .or_else(|| (nullable && value.is_null()).then_some(options.len()));
                let preserve_selection = theme_choices.is_some();
                let previews =
                    preserve_selection && appearance == Some(active_appearance(section, window));
                let highlight_view = previews.then(|| view.clone());
                let highlight_options = previews.then(|| options.clone());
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
                    .with_focus_handle(self.control_focus(field_key, cx))
                    .field_accessibility(control_description.clone(), invalid)
                    .dismiss_on_theme_list_change(preserve_selection)
                    .when_some(
                        highlight_view.zip(highlight_options),
                        |dropdown, (view, options)| {
                            dropdown.on_highlight(move |index, cx| {
                                // Create the new preview before dropping the old one so
                                // the configured theme does not flash between rows.
                                let next = index
                                    .and_then(|i| options.get(i))
                                    .map(|name| yard_ui::preview_theme(cx, name));
                                // Fails only when the view has gone.
                                view.update(cx, |this, _| {
                                    this.theme_preview = next;
                                })
                                .ok();
                            })
                        },
                    )
                    .on_select({
                        let change = change.clone();
                        move |index, window, cx| {
                            if preserve_selection && selected == Some(index) {
                                return;
                            }
                            if let Some(option) = options.get(index) {
                                if previews {
                                    let next = yard_ui::preview_theme(cx, option);
                                    // Fails only when the view has gone.
                                    view.update(cx, |this, _| {
                                        this.theme_preview = Some(next);
                                    })
                                    .ok();
                                }
                                change(Some(Value::String(option.clone())), window, cx);
                            } else if nullable && index == options.len() {
                                change(None, window, cx);
                            }
                        }
                    })
                    .into_any_element()
            }
            FieldKind::Text | FieldKind::Number { .. } => {
                let input = self.input(
                    &path,
                    FieldControl {
                        kind,
                        nullable,
                        text_control,
                    },
                    published_input(value, schema),
                    (title.clone(), control_description.clone(), invalid),
                    window,
                    cx,
                );
                self.register_focus(field_key, input.focus_handle(cx));
                div()
                    .id(id)
                    .debug_selector(|| path.selector("field"))
                    .w_full()
                    .child(
                        yard_ui::TextField::frame(input.focus_handle(cx).is_focused(window), cx)
                            .child(input),
                    )
                    .into_any_element()
            }
            FieldKind::FileOnly => {
                let displayed = self
                    .fields
                    .get(&path)
                    .and_then(|state| state.pending.displayed.clone());
                let value = displayed.as_deref().unwrap_or(value);
                if fields::supported_value(&section.schema, schema, value) {
                    self.render_structured_at(&path, schema, value, &[], window, cx)
                } else {
                    let ext = self.ext.clone();
                    let view = cx.weak_entity();
                    v_flex()
                        .debug_selector(|| path.selector("field"))
                        .gap_1()
                        .child(
                            Label::new(t(cx, "settings_editor.unsupported_shape"))
                                .id((&path, "unsupported")),
                        )
                        .child(
                            Button::new(id, t(cx, "settings_editor.edit_file"))
                                .with_focus_handle(self.control_focus(field_key, cx))
                                .aria_label(t_with(
                                    cx,
                                    "settings_editor.edit_field",
                                    &[("title", &title)],
                                ))
                                .on_click({
                                    let path = path.clone();
                                    move |_, cx| {
                                        let opened =
                                            yard_settings::settings_path(cx).is_some_and(|path| {
                                                ensure_settings_file(&path).is_ok()
                                                    && ext.open_path(&path, cx).is_ok()
                                            });
                                        // Fails only when the view has gone.
                                        view.update(cx, |this, cx| {
                                            let state =
                                                this.fields.entry(path.clone()).or_default();
                                            state.error = (!opened).then_some(FieldError::OpenFile);
                                            this.sync_error_a11y(&path, cx);
                                            cx.notify();
                                        })
                                        .ok();
                                    }
                                }),
                        )
                        .into_any_element()
                }
            }
        };
        let control = if selectable {
            div()
                .debug_selector(|| path.selector("field"))
                .child(control)
                .into_any_element()
        } else {
            control
        };
        let reset = modified.then(|| {
            div().debug_selector(|| path.selector("reset")).child(
                Button::new((row_id.clone(), "reset"), t(cx, "settings_editor.reset"))
                    .aria_label(t_with(
                        cx,
                        "settings_editor.reset_field",
                        &[("title", &title)],
                    ))
                    .on_click({
                        let view = cx.weak_entity();
                        let path = path.clone();
                        move |window, cx| {
                            let task = save(path.section, &path.field, None, cx);
                            // Fails only when the view has gone.
                            view.update(cx, |this, cx| {
                                this.reset_field(path.clone(), task, window, cx);
                            })
                            .ok();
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
                    .child(Label::new(title.clone()))
                    .when(modified, |row| {
                        row.child(
                            Label::new(t(cx, "settings_editor.modified"))
                                .id((&path, "modified"))
                                .color(TextColor::Muted),
                        )
                    })
                    .children(reset),
            )
            .children(field_help(key, name, schema, cx).map(Label::caption))
            .children(variant_description.map(|description| {
                Label::caption(description)
                    .id((&path, "choice-description"))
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
            .aria_label(title)
            .track_focus(&focus)
            .w_full()
            .gap_1()
            .child(content)
            .children(error.map(|message| {
                Label::new(message)
                    .id((&path, "error"))
                    .color(TextColor::Error)
            }));
        yard_ui::production_a11y_element(row, |_, _, _, _| Vec::new()).into_any_element()
    }
}

fn published_input(value: &Value, schema: &Value) -> PublishedInput {
    let text = if let Some(text) = value.as_str() {
        display_text(text, schema)
    } else if value.is_number() {
        value.to_string()
    } else {
        String::new()
    };
    PublishedInput {
        text,
        is_null: value.is_null(),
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
    selector: String,
    title: SharedString,
    configured: Option<&str>,
    change: impl Fn(Option<Value>, &mut Window, &mut App) + 'static,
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

    let current = configured.map(str::to_owned);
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
                .debug_selector(|| selector)
                .child(
                    Dropdown::new(&focus, title, labels, Some(selected))
                        .with_focus_handle(focus)
                        .field_accessibility(description, invalid)
                        .on_select(move |index, window, cx| {
                            if index == 0 {
                                change(None, window, cx);
                            } else if let Some(language) = languages.get(index - 1)
                                && !current
                                    .as_deref()
                                    .is_some_and(|tag| language.tag.eq_ignore_ascii_case(tag))
                            {
                                change(Some(Value::String(language.tag.to_string())), window, cx);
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

// Reveal only on keyboard entry; later redraws and manual scrolling retain their position.
fn control_anchor(
    focus: &FocusHandle,
    scroll: &ScrollHandle,
    window: &mut Window,
    cx: &mut App,
    first: bool,
) -> AnyElement {
    let state = window.use_keyed_state((gpui::ElementId::from(focus), "reveal"), cx, |_, _| {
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

fn active_appearance(section: &DescribedSection, window: &Window) -> yard_ui::ThemeAppearance {
    match section.value.get("mode").and_then(Value::as_str) {
        Some("dark") => yard_ui::ThemeAppearance::Dark,
        Some("light") => yard_ui::ThemeAppearance::Light,
        _ => match window.appearance() {
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark => {
                yard_ui::ThemeAppearance::Dark
            }
            gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight => {
                yard_ui::ThemeAppearance::Light
            }
        },
    }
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
        #[cfg(any(test, feature = "test-support"))]
        unregister_test_editor(window.window_handle().window_id(), &cx.weak_entity(), cx);
        #[cfg(not(any(test, feature = "test-support")))]
        let _ = (window, cx);
    }
}

#[derive(Default)]
struct AdvancedState {
    expanded: bool,
    automatic: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PageGroup {
    Preferences,
    System,
    App,
}

impl PageGroup {
    const ALL: [Self; 3] = [Self::Preferences, Self::System, Self::App];

    fn key(self) -> &'static str {
        match self {
            Self::Preferences => "preferences",
            Self::System => "system",
            Self::App => "app",
        }
    }
}

const PLATFORM_PAGES: &[(&str, PageGroup, yard_ui::IconName)] = &[
    (
        "general",
        PageGroup::Preferences,
        yard_ui::IconName::Settings,
    ),
    (
        "appearance",
        PageGroup::Preferences,
        yard_ui::IconName::Palette,
    ),
    (
        "accessibility",
        PageGroup::Preferences,
        yard_ui::IconName::PersonArmsSpread,
    ),
    (
        "shortcuts",
        PageGroup::Preferences,
        yard_ui::IconName::Keyboard,
    ),
    ("network", PageGroup::System, yard_ui::IconName::Globe),
    ("extensions", PageGroup::System, yard_ui::IconName::Plug),
];

// Pages are independent of registration order; application sections retain theirs.
struct SettingsPage<'a> {
    key: &'static str,
    group: PageGroup,
    icon: yard_ui::IconName,
    sections: Vec<&'static str>,
    groups: Vec<ScreenGroup<'a>>,
}

impl SettingsPage<'_> {
    fn group_key(&self, group: &ScreenGroup<'_>) -> GroupKey {
        GroupKey {
            page: self.identity(),
            group: group.key.to_owned(),
        }
    }

    fn identity(&self) -> String {
        if self.group == PageGroup::App {
            format!("app:{}", self.key)
        } else {
            self.key.into()
        }
    }
}

fn settings_pages<'a>(sections: &[DescribedSection], cx: &App) -> Vec<SettingsPage<'a>> {
    let mut pages = Vec::new();
    for &(key, group, icon) in PLATFORM_PAGES {
        if key == "shortcuts" {
            if yard_keymap::user_keymap_path(cx).is_some() {
                pages.push(SettingsPage {
                    key,
                    group,
                    icon,
                    sections: Vec::new(),
                    groups: Vec::new(),
                });
            }
            continue;
        }
        let mut registered: Vec<_> = sections
            .iter()
            .filter(|s| s.schema["x-yard-page"].as_str() == Some(key))
            .map(|s| s.key)
            .collect();
        if !registered.is_empty() {
            registered.sort_unstable();
            pages.push(SettingsPage {
                key,
                group,
                icon,
                sections: registered,
                groups: Vec::new(),
            });
        }
    }
    for section in sections {
        if !pages
            .iter()
            .any(|page| page.sections.contains(&section.key))
        {
            pages.push(SettingsPage {
                key: section.key,
                group: PageGroup::App,
                icon: yard_ui::IconName::Settings,
                sections: vec![section.key],
                groups: Vec::new(),
            });
        }
    }
    pages
}

fn page_title(page: &SettingsPage, sections: &[DescribedSection], cx: &App) -> SharedString {
    if page.group == PageGroup::App {
        section_title(sections.iter().find(|s| s.key == page.key).unwrap(), cx)
    } else {
        t(cx, &format!("settings_editor.page.{}.title", page.key))
    }
}

fn settings_heading(title: SharedString, window: &mut Window, cx: &mut App) -> AnyElement {
    let heading = yard_ui::SectionHeader::new(title)
        .render(window, cx)
        .into_element();
    yard_ui::production_a11y_element(heading, |_, _, _, _| Vec::new()).into_any_element()
}

type ScreenField<'a> = (&'a DescribedSection, &'a str, &'a Value);

struct ScreenGroup<'a> {
    key: &'a str,
    collapsed: bool,
    // Distinguishes declared groups from the fallback single card on app pages.
    declared: bool,
    fields: Vec<ScreenField<'a>>,
}

fn declared_groups<'a>(section: &'a DescribedSection) -> Vec<ScreenGroup<'a>> {
    let Some(properties) = section.schema["properties"].as_object() else {
        return Vec::new();
    };
    let mut groups: Vec<ScreenGroup<'a>> = Vec::new();
    let mut placed = std::collections::HashSet::new();
    if let Some(entries) = section.schema["x-yard-groups"].as_array() {
        for entry in entries {
            let Some(key) = entry
                .get("key")
                .and_then(Value::as_str)
                .filter(|k| !k.is_empty())
            else {
                continue;
            };
            let Some(names) = entry.get("fields").and_then(Value::as_array) else {
                continue;
            };
            let mut fields = Vec::new();
            for name in names.iter().filter_map(Value::as_str) {
                if let Some((field_name, schema)) = properties.get_key_value(name)
                    && placed.insert(field_name.as_str())
                {
                    fields.push((section, field_name.as_str(), schema));
                }
            }
            if !fields.is_empty() {
                groups.push(ScreenGroup {
                    key,
                    collapsed: entry
                        .get("collapsed")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    declared: true,
                    fields,
                });
            }
        }
    }
    if groups.is_empty() {
        let fields: Vec<_> = properties
            .iter()
            .map(|(name, schema)| (section, name.as_str(), schema))
            .collect();
        if !fields.is_empty() {
            groups.push(ScreenGroup {
                key: section.key,
                collapsed: false,
                declared: false,
                fields,
            });
        }
    } else {
        for (name, schema) in properties {
            if placed.insert(name.as_str()) {
                groups[0].fields.push((section, name.as_str(), schema));
            }
        }
    }
    groups
}

struct Screen<'a> {
    sections: &'a [DescribedSection],
    pages: Vec<SettingsPage<'a>>,
    query: String,
    selected: Option<usize>,
    shortcuts_open: bool,
    searching: bool,
    matched: std::collections::HashSet<(&'static str, &'a str)>,
}

impl<'a> Screen<'a> {
    fn new(editor: &SettingsEditor, sections: &'a [DescribedSection], cx: &App) -> Self {
        let mut pages = settings_pages(sections, cx);
        let query = fold_search(editor.search.read(cx).text());
        let selected = editor
            .selected
            .as_deref()
            .and_then(|id| pages.iter().position(|page| page.identity() == id))
            .or_else(|| (!pages.is_empty()).then_some(0));
        let shortcuts_open = selected.is_some_and(|i| pages[i].identity() == "shortcuts");
        let searching = !shortcuts_open && !query.is_empty();
        let mut matched = std::collections::HashSet::new();
        for section in sections.iter().filter(|_| !shortcuts_open) {
            if let Some(properties) = section.schema["properties"].as_object() {
                for (name, schema) in properties {
                    if query.is_empty()
                        || fold_search(&format!(
                            "{}.{} {} {}",
                            section.key,
                            name,
                            localized_field_title(section.key, name, schema, cx),
                            field_help(section.key, name, schema, cx).unwrap_or_default()
                        ))
                        .contains(&query)
                    {
                        matched.insert((section.key, name.as_str()));
                    }
                }
            }
        }
        for page in &mut pages {
            for key in &page.sections {
                if let Some(section) = sections.iter().find(|s| s.key == *key) {
                    for group in declared_groups(section) {
                        if let Some(existing) = page.groups.iter_mut().find(|g| g.key == group.key)
                        {
                            existing.collapsed |= group.collapsed;
                            existing.fields.extend(group.fields);
                        } else {
                            page.groups.push(group);
                        }
                    }
                }
            }
            page.groups.retain_mut(|group| {
                group
                    .fields
                    .retain(|(s, name, _)| matched.contains(&(s.key, *name)));
                !group.fields.is_empty()
            });
        }
        Self {
            sections,
            pages,
            query,
            selected,
            shortcuts_open,
            searching,
            matched,
        }
    }

    fn selected_page(&self) -> Option<&SettingsPage<'a>> {
        self.selected.map(|i| &self.pages[i])
    }

    fn shown_pages(&self) -> impl Iterator<Item = &SettingsPage<'a>> {
        self.pages.iter().enumerate().filter_map(move |(i, page)| {
            let show = if self.searching {
                !page.groups.is_empty()
            } else {
                Some(i) == self.selected
            };
            show.then_some(page)
        })
    }
}

impl SettingsEditor {
    fn render_sidebar(
        &mut self,
        screen: &Screen<'_>,
        (compact, height): (bool, gpui::Pixels),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected_id = screen.selected_page().map(SettingsPage::identity);
        let mut groups = Vec::new();
        for group in PageGroup::ALL {
            let group_pages: Vec<_> = screen
                .pages
                .iter()
                .enumerate()
                .filter(|(_, p)| p.group == group)
                .collect();
            if group_pages.is_empty() {
                continue;
            }
            let heading = if group == PageGroup::App {
                yard_shell::application_window_title(cx)
                    .cloned()
                    .unwrap_or_else(|| t(cx, "settings_editor.title"))
            } else {
                t(cx, &format!("settings_editor.group.{}", group.key()))
            };
            let mut rows = Vec::new();
            for (index, page) in group_pages {
                let key = page.key;
                let title = page_title(page, screen.sections, cx);
                let identity = page.identity();
                let control = ControlKey::Navigation(identity.clone());
                let id = control.selector();
                let focus = self.control_focus(control, cx);
                let anchor = control_anchor(&focus, &self.section_scroll, window, cx, index == 0);
                let selected = Some(identity.as_str()) == selected_id.as_deref();
                let dimmed =
                    screen.searching && !page.sections.is_empty() && page.groups.is_empty();
                let color = if dimmed {
                    TextColor::Disabled
                } else {
                    TextColor::Default
                };
                let view = cx.weak_entity();
                let nav_id = gpui::ElementId::from(&focus);
                let row = ListItem::new(nav_id.clone())
                    .track_focus(&focus)
                    .aria_role(Role::ListBoxOption)
                    .aria_label(title.clone())
                    .aria_selected(selected)
                    .toggle_state(selected)
                    .child(
                        h_flex()
                            .gap(yard_ui::Space::S8.rems(cx))
                            .child(yard_ui::Icon::new(page.icon).color(color))
                            .when(!compact, |row| {
                                row.child(Label::new(title.clone()).color(color))
                            }),
                    )
                    .on_click(move |window, cx| {
                        // Fails only when the view has gone.
                        view.update(cx, |this, cx| {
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
                                let sections = yard_settings::described_sections(cx);
                                this.sync_advanced(&Screen::new(this, &sections, cx), cx);
                            }
                            cx.notify();
                        })
                        .ok();
                    });
                rows.push(
                    div()
                        .id((nav_id, "nav-wrapper"))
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
            let id = format!("settings-group:{}", group.key());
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
        let gap = yard_ui::Space::S12.rems(cx);
        let sections = List::navigation(
            v_flex()
                .id("settings-sections")
                .role(Role::ListBox)
                .aria_label(t(cx, "settings_editor.sections"))
                .w_full()
                .flex_shrink_0()
                .gap(gap)
                .children(groups),
            true,
        );
        v_flex()
            .id("settings-sidebar")
            .debug_selector(|| "settings-sidebar".into())
            .w(if compact {
                yard_ui::Space::S48.rems(cx)
            } else {
                yard_ui::Space::S48.rems(cx) * 5.
            })
            .flex_shrink_0()
            .h(height)
            .overflow_y_scroll()
            .track_scroll(&self.section_scroll)
            .gap(gap)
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
            .child(sections)
            .into_any_element()
    }

    fn render_page(
        &mut self,
        screen: &Screen<'_>,
        page: &SettingsPage<'_>,
        compact: bool,
        fields: &mut Vec<AnyElement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> usize {
        let title = page_title(page, screen.sections, cx);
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
                .child(yard_ui::Headline::new(title).id(format!("page-title:{}", page.key)))
                .into_any_element(),
        );
        let description = if page.group == PageGroup::App {
            screen
                .sections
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
        if screen.shortcuts_open {
            return self.render_shortcuts(&screen.query, fields, window, cx);
        }
        let mut row_index = 0;
        let (subgroups, count) =
            self.render_page_subgroups(screen, page, compact, &mut row_index, window, cx);
        fields.extend(subgroups);
        count
    }

    fn render_search_results(
        &mut self,
        screen: &Screen<'_>,
        compact: bool,
        fields: &mut Vec<AnyElement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> usize {
        let mut result_count = 0;
        let mut row_index = 0;
        for page in screen.shown_pages() {
            let (subgroups, count) =
                self.render_page_subgroups(screen, page, compact, &mut row_index, window, cx);
            fields.extend(subgroups);
            result_count += count;
        }
        result_count
    }

    fn render_page_subgroups(
        &mut self,
        screen: &Screen<'_>,
        page: &SettingsPage<'_>,
        compact: bool,
        row_index: &mut usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Vec<AnyElement>, usize) {
        let title = page_title(page, screen.sections, cx);
        let mut groups = Vec::new();
        for section in screen
            .sections
            .iter()
            .filter(|s| page.sections.contains(&s.key))
        {
            groups.extend(self.repair_controls(section, window, cx));
        }
        let mut result_count = 0;
        for group in &page.groups {
            result_count += group.fields.len();
            let group_key = page.group_key(group);
            let key = format!("{}.{}", group_key.page, group_key.group);
            let heading = if page.group == PageGroup::App {
                if group.declared {
                    try_t(
                        cx,
                        &format!("{}.settings.group.{}.title", page.key, group.key),
                    )
                    .unwrap_or_else(|| field_title(group.key).into())
                } else {
                    title.clone()
                }
            } else {
                t(cx, &format!("settings_editor.subgroup.{key}"))
            };
            let heading = if screen.query.is_empty() {
                heading
            } else {
                format!("{title} › {heading}").into()
            };
            let expanded = self
                .advanced
                .get(&group_key)
                .is_some_and(|state| state.expanded);
            let mut rows = Vec::new();
            if group.collapsed {
                let control = ControlKey::Advanced(group_key.clone());
                let id = control.selector();
                let focus = self.control_focus(control, cx);
                let anchor = control_anchor(&focus, &self.field_scroll, window, cx, false);
                let view = cx.weak_entity();
                let toggle_key = group_key.clone();
                let page_key = page.key;
                rows.push(
                    div()
                        .relative()
                        .self_start()
                        .p(yard_ui::Space::S8.rems(cx))
                        .debug_selector(|| id)
                        .child(anchor)
                        .child(
                            // TODO(atspi-expanded): Linux AT-SPI reports no expanded state for the Advanced button. Unblocked by an AccessKit release that maps expanded to AT-SPI, reached through a GPUI update.
                            // https://github.com/Riso-platform-factory/YARD/issues/85
                            Button::new(&focus, t(cx, "settings_editor.advanced"))
                                .with_focus_handle(focus)
                                .aria_expanded(expanded)
                                .end_icon(if expanded {
                                    yard_ui::IconName::ChevronDown
                                } else {
                                    yard_ui::IconName::ChevronRight
                                })
                                .on_click(move |_, cx| {
                                    // Fails only when the view has gone.
                                    view.update(cx, |this, cx| {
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
                                    })
                                    .ok();
                                }),
                        )
                        .into_any_element(),
                );
            }
            if !group.collapsed || expanded {
                for &(section, name, schema) in &group.fields {
                    if !rows.is_empty() {
                        rows.push(
                            div()
                                .h(gpui::px(1.))
                                .w_full()
                                .bg(yard_ui::color("border_variant", cx).unwrap())
                                .into_any_element(),
                        );
                    }
                    let row =
                        self.render_field(section, (*row_index, name), schema, compact, window, cx);
                    *row_index += 1;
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
            let group_element =
                gpui::ElementId::from((gpui::ElementId::from(group_key.page), group_key.group));
            let card_id = format!("settings-card:{key}");
            let card = yard_ui::raised_frame(v_flex(), cx)
                .id((group_element.clone(), "card"))
                .debug_selector(|| card_id)
                .w_full()
                .children(rows);
            let group_id = format!("settings-subgroup:{key}");
            let group = v_flex()
                .id(group_element)
                .debug_selector(|| group_id)
                .role(Role::Group)
                .aria_label(heading.clone())
                .w_full()
                .gap(yard_ui::Space::S8.rems(cx))
                .child(settings_heading(heading, window, cx))
                .child(card);
            groups.push(
                yard_ui::production_a11y_element(group, |_, _, _, _| Vec::new()).into_any_element(),
            );
        }
        (groups, result_count)
    }
}

impl Render for SettingsEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for state in self.controls.values_mut() {
            state.drawn = false;
        }
        self.register_focus(
            ControlKey::Named("settings-search"),
            self.search.focus_handle(cx),
        );
        let size = window.viewport_size();
        let compact = size.width < rems(40.).to_pixels(yard_ui::ui_font_size(cx));
        let height = (size.height - rems(5.).to_pixels(yard_ui::ui_font_size(cx)))
            .max(rems(6.).to_pixels(yard_ui::ui_font_size(cx)));
        let sections = yard_settings::described_sections(cx);
        let screen = Screen::new(self, &sections, cx);
        tracing::trace!(count = screen.matched.len(), "settings-search-matches");
        let mut fields = Vec::new();
        fields.extend(self.file_repair_controls(window, cx));
        let result_count = if screen.searching {
            self.render_search_results(&screen, compact, &mut fields, window, cx)
        } else if let Some(selected) = screen.selected_page() {
            self.render_page(&screen, selected, compact, &mut fields, window, cx)
        } else {
            0
        };
        let sidebar = self.render_sidebar(&screen, (compact, height), window, cx);
        self.controls.retain(|_, state| state.drawn);
        if let Some(target) = self.focus_target.take() {
            self.resolve_focus(&target, &screen, window, cx);
        }
        let root = h_flex()
            .id("settings-editor")
            .role(Role::Pane)
            .aria_label(t(cx, "settings_editor.title"))
            .size_full()
            .p(yard_ui::Space::S16.rems(cx))
            .gap(yard_ui::Space::S16.rems(cx))
            .track_focus(&self.focus)
            .child(sidebar)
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
                        let message = if screen.shortcuts_open {
                            t(cx, "settings_editor.shortcuts.no_matches")
                        } else if screen.query.is_empty() {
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

fn sync_field(
    path: &FieldPath,
    state: &mut FieldState,
    section: &DescribedSection,
    schema: &Value,
    sections: &[DescribedSection],
    cx: &mut App,
) {
    let value = section
        .value
        .get(path.field.as_ref())
        .unwrap_or(&schema["default"]);
    if let Some(input) = &mut state.input {
        input.control = field_control(&section.schema, schema);
    }
    let pending = state.pending.remaining > 0;
    if pending {
        if state.pending.list_edits == 0 {
            state.sync_parts(value, false, true, cx);
        }
    } else {
        let changed = state
            .value
            .as_ref()
            .is_some_and(|previous| previous != value);
        if changed {
            state.error = None;
            state.drafts.clear();
        }
        if let Some(input) = &mut state.input {
            let published = published_input(value, schema);
            if changed || input.published != published {
                input
                    .input
                    .update(cx, |text, cx| text.set_text(&published.text, cx));
                input.published = published;
                state.error = None;
            }
        }
        state.sync_parts(value, changed, false, cx);
        state.value = Some(value.clone());
    }
    sync_field_a11y(path, state, sections, cx);
}

fn sync_field_a11y(
    path: &FieldPath,
    state: &FieldState,
    sections: &[DescribedSection],
    cx: &mut App,
) {
    if state.input.is_none() && state.parts.is_empty() {
        return;
    }
    let Some(schema) = sections
        .iter()
        .find(|s| s.key == path.section)
        .and_then(|s| s.schema["properties"].get(path.field.as_ref()))
    else {
        return;
    };
    let text_control = state
        .input
        .as_ref()
        .and_then(|input| input.control.text_control);
    let error = field_error(Some(state), text_control, cx);
    let invalid = error.is_some();
    if let Some(input) = &state.input {
        let title = localized_field_title(path.section, &path.field, schema, cx);
        let help = field_help(path.section, &path.field, schema, cx);
        let description = join_description(help, error.clone());
        input.input.update(cx, |input, cx| {
            input.set_label(title, cx);
            input.set_field_accessibility(description, invalid, cx);
        });
    }
    for (part_key, part) in &state.parts {
        let part_schema = structured::part_schema(schema, part_key);
        let title = structured::part_title(path, part_key, schema, part_schema, cx);
        let help = structured::part_help(path, part_key, schema, part_schema, cx);
        let description = join_description(help, error.clone());
        part.input.update(cx, |input, cx| {
            input.set_label(title, cx);
            input.set_field_accessibility(description, invalid, cx);
        });
    }
}

fn field_error(
    state: Option<&FieldState>,
    control: Option<TextControl>,
    cx: &App,
) -> Option<SharedString> {
    if let Some(state) = state
        && let Some(error) = &state.error
    {
        return Some(error.message(state.input.as_ref(), cx));
    }
    let TextControl::Font(role) = control? else {
        return None;
    };
    let (family, fallback) = match role {
        FontRole::Ui => (yard_ui::missing_ui_font(cx)?, role.default_family()),
        FontRole::Code => (yard_ui::missing_code_font(cx)?, role.default_family()),
    };
    Some(t_with(
        cx,
        "settings_editor.error.missing_font",
        &[("family", &family), ("fallback", fallback)],
    ))
}

fn clean_font_names(names: Vec<String>) -> Vec<SharedString> {
    let mut seen = HashSet::new();
    names
        .into_iter()
        .filter(|name| !name.starts_with('.') && seen.insert(name.clone()))
        .map(SharedString::from)
        .collect()
}

fn join_description(
    help: Option<SharedString>,
    error: Option<SharedString>,
) -> Option<SharedString> {
    match (help, error) {
        (Some(help), Some(error)) => Some(format!("{help} {error}").into()),
        (help, error) => help.or(error),
    }
}

fn error_toast(error: FieldError, kind: Option<FieldKind>) -> yard_ui::Toast {
    yard_ui::Toast::localized(yard_ui::ToastKind::Info, move |cx| match &error {
        FieldError::Number(error) => number_error_message(*error, kind.as_ref(), cx),
        error => error.message(None, cx),
    })
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Default)]
struct TestEditors(HashMap<gpui::WindowId, gpui::WeakEntity<SettingsEditor>>);
#[cfg(any(test, feature = "test-support"))]
impl Global for TestEditors {}

#[cfg(any(test, feature = "test-support"))]
fn unregister_test_editor(
    window_id: gpui::WindowId,
    owner: &gpui::WeakEntity<SettingsEditor>,
    cx: &mut App,
) {
    if cx
        .try_global::<TestEditors>()
        .and_then(|editors| editors.0.get(&window_id))
        == Some(owner)
    {
        cx.global_mut::<TestEditors>().0.remove(&window_id);
    }
}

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

/// Returns the handle used by the currently rendered production control.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn debug_control_focus(window: &Window, cx: &App, selector: &str) -> Option<FocusHandle> {
    let editor = cx
        .try_global::<TestEditors>()?
        .0
        .get(&window.window_handle().window_id())?
        .upgrade()?;
    let mut matches = editor
        .read(cx)
        .controls
        .iter()
        .filter(|(key, state)| state.drawn && key.selector() == selector);
    let (_, state) = matches.next()?;
    matches.next().is_none().then(|| state.focus.clone())
}

fn fold_search(text: &str) -> String {
    yard_i18n::search_key(text)
}
