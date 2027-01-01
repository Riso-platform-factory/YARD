use super::{SettingsEditor, control_anchor, fold_search};
use gpui::{
    AnyElement, App, Context, FocusHandle, InteractiveElement, IntoElement, KeybindingKeystroke,
    Keystroke, KeystrokeEvent, ParentElement, RenderOnce, Role, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window, div,
};
use yard_i18n::{t, t_with, try_t};
use yard_keymap::{
    BindingSource, BindingSpec, Shortcut, ShortcutBinding, ShortcutChange, ShortcutError,
    change_shortcut, keymap_problems, shortcuts, user_keymap_path,
};
use yard_ui::{
    Button, Label, ListItem, Space, StatusLine, TextColor,
    feedback::{Callout, Severity},
    h_flex, production_a11y_element, v_flex,
};

pub(super) struct Capture {
    action: String,
    replacing: Option<ShortcutBinding>,
    keys: Vec<Keystroke>,
    _intercept: Subscription,
    _blur: Subscription,
}

enum Operation {
    Change(Option<ShortcutBinding>),
    Remove(ShortcutBinding),
    Restore,
}

fn status(line: StatusLine, window: &mut Window, cx: &mut App) -> AnyElement {
    production_a11y_element(line.render(window, cx).into_element(), |_, _, _, _| vec![])
        .into_any_element()
}

fn localized_title(action: &str, cx: &App) -> Option<SharedString> {
    let (namespace, name) = action.rsplit_once("::")?;
    let mut snake = String::new();
    let mut chars = name.chars().peekable();
    let mut previous_lower = false;
    while let Some(ch) = chars.next() {
        if ch.is_uppercase()
            && !snake.is_empty()
            && (previous_lower || chars.peek().is_some_and(|c| c.is_lowercase()))
        {
            snake.push('_');
        }
        snake.extend(ch.to_lowercase());
        previous_lower = ch.is_lowercase();
    }
    try_t(cx, &format!("{namespace}.action.{snake}"))
}

// Keep the declaration for editing, but display the keys on the current layout.
fn display_keys(
    action: &str,
    binding: &ShortcutBinding,
    specs: &[BindingSpec],
    cx: &App,
) -> String {
    let mapped = specs.iter().any(|spec| {
        spec.use_key_equivalents
            && spec.action_name == action
            && spec.source == binding.source
            && spec.context == binding.context
            && spec.keystrokes == binding.keys
    });
    let os = cx.platform_info().os;
    binding
        .keys
        .split_whitespace()
        .filter_map(|key| Keystroke::parse_with_os(key, os).ok())
        .map(|key| {
            KeybindingKeystroke::new_with_mapper(key, mapped, cx.keyboard_mapper().as_ref())
                .display(os)
                .to_string()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn source_label(source: &BindingSource, cx: &App) -> SharedString {
    match source {
        BindingSource::Shell => t(cx, "settings_editor.shortcuts.shell"),
        BindingSource::Ui => t(cx, "settings_editor.shortcuts.ui"),
        BindingSource::User => t(cx, "settings_editor.shortcuts.user"),
        BindingSource::Extension(name) => {
            t_with(cx, "settings_editor.shortcuts.extension", &[("name", name)])
        }
    }
}

fn refusal(error: &ShortcutError, cx: &App) -> SharedString {
    let key = match error {
        ShortcutError::Unreadable(_) => "settings_editor.shortcuts.read_error",
        ShortcutError::Write(_) => "settings_editor.shortcuts.write_error",
        ShortcutError::NeedsInput => "settings_editor.shortcuts.needs_input",
        ShortcutError::Changed => "settings_editor.shortcuts.changed",
    };
    t(cx, key)
}

impl SettingsEditor {
    fn save_shortcut(&mut self, action: &str, change: ShortcutChange, cx: &mut Context<Self>) {
        let Some(path) = user_keymap_path(cx) else {
            return;
        };
        self.shortcut_capture = None;
        self.shortcut_error = change_shortcut(cx, &path, change)
            .err()
            .map(|error| (action.to_owned(), error));
        cx.notify();
    }

    fn capture_shortcut(
        &mut self,
        action: String,
        replacing: Option<ShortcutBinding>,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        focus.focus(window, cx);
        let _blur = cx.on_blur(focus, window, |this, _, cx| {
            this.shortcut_capture = None;
            cx.notify();
        });
        let focus = focus.clone();
        let listener = cx.listener(move |this, event: &KeystrokeEvent, window, cx| {
            if !focus.is_focused(window) {
                return;
            }
            // Captured Enter and Space must not arm a button click on key release.
            window.prevent_default();
            cx.stop_propagation();
            let Some(capture) = &mut this.shortcut_capture else {
                return;
            };
            let key = &event.keystroke;
            match key.key.as_str() {
                "escape" if !key.modifiers.modified() => this.shortcut_capture = None,
                "enter" if !key.modifiers.modified() => {
                    if capture.keys.is_empty() {
                        return;
                    }
                    let action = capture.action.clone();
                    let os = cx.platform_info().os;
                    let keys = capture
                        .keys
                        .iter()
                        .map(|key| {
                            // Spell Mac combinations as in the keymap.json guide.
                            key.unparse(os).replace("alt-cmd-", "cmd-alt-")
                        })
                        .collect::<Vec<_>>()
                        .join(" ");
                    let change = ShortcutChange::Set {
                        action: action.clone(),
                        context: capture
                            .replacing
                            .as_ref()
                            .and_then(|binding| binding.context.clone()),
                        keys,
                        replacing: capture.replacing.take(),
                    };
                    this.save_shortcut(&action, change, cx);
                }
                _ if capture.keys.len() < 2 && !key.key.is_empty() && !key.is_modifier_key() => {
                    capture.keys.push(key.clone())
                }
                _ => return,
            }
            cx.notify();
        });
        self.shortcut_error = None;
        self.shortcut_capture = Some(Capture {
            action,
            replacing,
            keys: Vec::new(),
            _intercept: cx.intercept_keystrokes(listener),
            _blur,
        });
        cx.notify();
    }

    fn shortcut_button(
        &mut self,
        row: &Shortcut,
        index: usize,
        operation: Operation,
        disabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (verb, label) = match operation {
            Operation::Change(_) => ("change", "settings_editor.shortcuts.change"),
            Operation::Remove(_) => ("remove", "settings_editor.remove"),
            Operation::Restore => ("restore", "settings_editor.shortcuts.restore"),
        };
        let action = row.action.clone();
        let mut id = format!("shortcut-{verb}:{action}");
        if index > 0 {
            id.push_str(&format!(":{index}"));
        }
        let name = t_with(
            cx,
            &format!("settings_editor.shortcuts.{verb}_label"),
            &[("title", &row.title)],
        );
        let focus = self
            .button_handles
            .entry(id.clone())
            .or_insert_with(|| cx.focus_handle())
            .clone();
        self.controls.insert(id.clone(), focus.clone());
        let anchor = control_anchor(&id, &focus, &self.field_scroll, window, cx, false);
        let button = Button::new(id.clone(), t(cx, label))
            .with_focus_handle(focus.clone())
            .aria_label(name)
            .disabled(disabled);
        let view = cx.weak_entity();
        let button = button.on_click(move |window, cx| {
            // Fails only when the view has gone.
            view.update(cx, |this, cx| match &operation {
                Operation::Change(binding) => {
                    this.capture_shortcut(action.clone(), binding.clone(), &focus, window, cx)
                }
                Operation::Remove(binding) => this.save_shortcut(
                    &action,
                    ShortcutChange::Remove {
                        action: action.clone(),
                        binding: binding.clone(),
                    },
                    cx,
                ),
                Operation::Restore => this.save_shortcut(
                    &action,
                    ShortcutChange::Restore {
                        action: action.clone(),
                    },
                    cx,
                ),
            })
            .ok();
        });
        div()
            .relative()
            .debug_selector(|| id)
            .child(anchor)
            .child(button)
            .into_any_element()
    }

    fn shortcut_row(
        &mut self,
        row: Shortcut,
        keys: Vec<String>,
        disabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = format!("shortcut-row:{}", row.action);
        let mut content = v_flex().w_full().gap(Space::S4.rems(cx));
        let can_change = cx.build_action(&row.action, None).is_ok();
        let changed = !row.removed_defaults.is_empty()
            || row
                .bindings
                .iter()
                .any(|binding| binding.source == BindingSource::User);

        // Each binding is independently editable. Restore applies to the whole action.
        for index in 0..row.bindings.len().max(1) {
            let binding = row.bindings.get(index);
            let mut details = v_flex()
                .min_w_0()
                .flex_1()
                .flex_basis(Space::S48.rems(cx) * 3.)
                .gap(Space::S4.rems(cx));
            if index == 0 {
                details = details.child(Label::new(row.title.clone()).truncate());
            }
            if let Some(binding) = binding {
                let source = source_label(&binding.source, cx);
                let metadata = match &binding.context {
                    Some(context) => format!("{context} · {source}"),
                    None => source.to_string(),
                };
                details = details.child(
                    Label::caption(metadata)
                        .id((&id, index, "source"))
                        .truncate(),
                );
                for other in &binding.conflicts {
                    let title = localized_title(other, cx).unwrap_or_else(|| other.clone().into());
                    let warning = t_with(
                        cx,
                        "settings_editor.shortcuts.conflict",
                        &[("title", &title)],
                    );
                    details = details.child(
                        Label::caption(warning)
                            .id((&id, index, other))
                            .color(TextColor::Warning)
                            .truncate(),
                    );
                }
            }
            let mut line = h_flex()
                .w_full()
                .flex_wrap()
                .gap(Space::S8.rems(cx))
                .child(details);
            if let Some(keys) = keys.get(index) {
                line = line.child(Label::new(keys.clone()).id((&id, index, "keys")));
            }
            if can_change {
                line = line.child(self.shortcut_button(
                    &row,
                    index,
                    Operation::Change(binding.cloned()),
                    disabled,
                    window,
                    cx,
                ));
            }
            if let Some(binding) = binding {
                line = line.child(self.shortcut_button(
                    &row,
                    index,
                    Operation::Remove(binding.clone()),
                    disabled,
                    window,
                    cx,
                ));
            }
            if index == 0 && changed {
                line = line.child(self.shortcut_button(
                    &row,
                    index,
                    Operation::Restore,
                    disabled,
                    window,
                    cx,
                ));
            }
            content = content.child(line);
            if let Some(capture) = &self.shortcut_capture
                && capture.action == row.action
                && capture.replacing.as_ref() == binding
            {
                let prompt = if capture.keys.is_empty() {
                    t(cx, "settings_editor.shortcuts.capture")
                } else {
                    yard_ui::text_for_keystrokes(&capture.keys, cx).into()
                };
                let selector = format!("shortcut-capture:{}", row.action);
                content = content.child(
                    div().debug_selector(|| selector.clone()).child(status(
                        StatusLine::new(prompt)
                            .id(selector)
                            .color(TextColor::Accent),
                        window,
                        cx,
                    )),
                );
            }
        }
        if let Some((action, error)) = &self.shortcut_error
            && action == &row.action
        {
            content = content.child(status(
                StatusLine::new(refusal(error, cx))
                    .id(format!("shortcut-error:{action}"))
                    .color(TextColor::Error),
                window,
                cx,
            ));
        }
        div()
            .debug_selector(|| id.clone())
            .child(
                ListItem::new(id)
                    .selectable(false)
                    .aria_role(Role::ListItem)
                    .aria_label(row.title)
                    .child(content),
            )
            .into_any_element()
    }

    pub(super) fn render_shortcuts(
        &mut self,
        query: &str,
        fields: &mut Vec<AnyElement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> usize {
        let problem = keymap_problems(cx).file;
        let disabled = problem.is_some();
        if let Some(problem) = problem {
            let title = t(cx, "settings_editor.shortcuts.read_error");
            let callout = Callout::new("shortcut-file-error", Severity::Error, title.clone())
                .body(problem.clone())
                .render(window, cx)
                .into_element();
            fields.push(
                production_a11y_element(callout, move |_, node, _, _| {
                    node.set_label(title.as_str());
                    node.set_description(problem.as_str());
                    vec![]
                })
                .into_any_element(),
            );
        }
        let specs = yard_keymap::binding_specs(cx);
        let mut rows = Vec::new();
        // Show actions with localized titles first, then the humanized names.
        let mut actions: Vec<_> = shortcuts(cx)
            .into_iter()
            .map(|mut row| {
                let title = localized_title(&row.action, cx);
                let fallback = title.is_none();
                if let Some(title) = title {
                    row.title = title.to_string();
                }
                ((fallback, fold_search(&row.title)), row)
            })
            .collect();
        actions.sort_by(|a, b| a.0.cmp(&b.0));
        for ((_, title), mut row) in actions {
            // The most recently registered binding has highest precedence.
            row.bindings.reverse();
            let keys: Vec<_> = row
                .bindings
                .iter()
                .map(|binding| display_keys(&row.action, binding, &specs, cx))
                .collect();
            if !query.is_empty()
                && !title.contains(query)
                && !fold_search(&row.action).contains(query)
                && !row
                    .bindings
                    .iter()
                    .any(|binding| fold_search(&binding.keys).contains(query))
                && !keys.iter().any(|keys| fold_search(keys).contains(query))
            {
                continue;
            }
            rows.push(self.shortcut_row(row, keys, disabled, window, cx));
        }
        let count = rows.len();
        if count > 0 {
            let list = v_flex()
                .id("settings-shortcuts")
                .w_full()
                .role(Role::List)
                .gap(Space::S8.rems(cx))
                .children(rows);
            fields.push(production_a11y_element(list, |_, _, _, _| vec![]).into_any_element());
        }
        count
    }
}
