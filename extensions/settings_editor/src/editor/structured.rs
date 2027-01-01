use super::*;
use yard_settings::{FileProblem, FileResetOutcome};
use yard_ui::{
    Space, Toast, ToastKind,
    feedback::{Callout, Severity},
};

pub(super) struct StructuredInput {
    pub input: Entity<TextInput>,
    pub(super) published: String,
    _subscription: Subscription,
}

enum ScalarEdit {
    Text(String),
    Value(Value),
}

enum DraftChange {
    Added(Vec<Rc<str>>),
    List {
        nested: Vec<Rc<str>>,
        index: usize,
        swap_with: Option<usize>,
    },
}

impl FieldState {
    fn list_value(path: &FieldPath, cx: &App) -> Option<Value> {
        let mut section = yard_settings::described_sections(cx)
            .into_iter()
            .find(|section| section.key == path.section)?;
        Some(section.value[path.field.as_ref()].take())
    }

    fn move_list_inputs(&mut self, nested: &[Rc<str>], index: usize, swap_with: Option<usize>) {
        self.parts = std::mem::take(&mut self.parts)
            .into_iter()
            .filter_map(|(mut key, input)| {
                if key.nested == nested
                    && let PartRole::Item(row) = &mut key.role
                {
                    if *row == index {
                        *row = swap_with?;
                    } else if swap_with == Some(*row) {
                        *row = index;
                    } else if swap_with.is_none() && *row > index {
                        *row -= 1;
                    }
                }
                Some((key, input))
            })
            .collect();
    }
}

impl PartKey {
    pub(super) fn at(nested: &[Rc<str>], role: PartRole) -> Self {
        Self {
            nested: nested.to_vec(),
            role,
        }
    }
}

impl SettingsEditor {
    fn structured_button(
        &mut self,
        key: ControlKey,
        label: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let label = match label {
            "Add" => t(cx, "settings_editor.add"),
            "Remove" => t(cx, "settings_editor.remove"),
            "Move up" => t(cx, "settings_editor.move_up"),
            "Move down" => t(cx, "settings_editor.move_down"),
            "Reset this field" => t(cx, "settings_editor.repair_field"),
            "Reset this section" => t(cx, "settings_editor.repair_section"),
            "Confirm reset" => t(cx, "settings_editor.repair_confirm"),
            "Cancel" => t(cx, "settings_editor.cancel"),
            _ => label.to_owned().into(),
        };
        let view = cx.weak_entity();
        let action = Rc::new(action);
        let click_action = action.clone();
        let selector = key.selector();
        let focus = self.control_focus(key, cx);
        let anchor = control_anchor(&focus, &self.field_scroll, window, cx, false);
        let control_id = gpui::ElementId::from(&focus);
        let button = Button::new(control_id.clone(), label)
            .with_focus_handle(focus)
            .on_click(move |window, cx| {
                // Fails only when the view has gone.
                view.update(cx, |this, cx| click_action(this, window, cx))
                    .ok();
            });
        let view = cx.weak_entity();
        div()
            .id((control_id, "keyboard"))
            .relative()
            .child(anchor)
            .on_key_down(move |event, window, cx| {
                if event.keystroke.key == "enter" || event.keystroke.key == "space" {
                    // Fails only when the view has gone.
                    view.update(cx, |this, cx| action(this, window, cx)).ok();
                    cx.stop_propagation();
                }
            })
            .debug_selector(|| selector)
            .child(button)
            .into_any_element()
    }

    fn apply_structured(
        &mut self,
        path: &FieldPath,
        edit: ScalarEdit,
        part: &PartKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let schema = part_schema(&field_schema_for(path, cx), part).clone();
        let kind = match &part.role {
            PartRole::Item(_) | PartRole::MapValue(_) | PartRole::Property => "item",
            PartRole::MapKey(_) => "rename",
            PartRole::NewItem => "add",
            PartRole::NewMapKey | PartRole::NewMapValue => "draft",
        };
        let span = tracing::info_span!("settings-editor-change", kind);
        let _group = span.enter();
        let parsed = match &edit {
            ScalarEdit::Value(value) => Ok(value.clone()),
            ScalarEdit::Text(text) => parse_scalar(text, &schema),
        };
        let parsed = match parsed {
            Ok(value) => value,
            Err(error) => {
                tracing::info!(kind = "number", count = 0, "refused");
                self.show_error(path, FieldError::Number(error), window, cx);
                return;
            }
        };
        match part.role {
            PartRole::NewMapValue => {
                self.fields
                    .entry(path.clone())
                    .or_default()
                    .drafts
                    .insert(part.nested.clone(), Some(parsed));
                cx.notify();
                return;
            }
            PartRole::NewMapKey => return,
            _ => {}
        }
        let task = match &part.role {
            PartRole::Property => {
                let pointer = json_pointer(&part.nested);
                save_at(path, &[], cx, move |value| {
                    *value
                        .pointer_mut(&pointer)
                        .ok_or(WriteRefusal::ConcurrentChange)? = parsed.clone();
                    Ok(())
                })
            }
            PartRole::Item(index) => {
                let index = *index;
                save_at(path, &part.nested, cx, move |value| {
                    *value.get_mut(index).ok_or(WriteRefusal::ConcurrentChange)? = parsed.clone();
                    Ok(())
                })
            }
            PartRole::MapValue(key) => {
                let key = key.to_string();
                save_at(path, &part.nested, cx, move |value| {
                    *value.get_mut(&key).ok_or(WriteRefusal::ConcurrentChange)? = parsed.clone();
                    Ok(())
                })
            }
            PartRole::MapKey(key) => {
                let ScalarEdit::Text(text) = edit else {
                    return;
                };
                let key = key.to_string();
                save_at(path, &part.nested, cx, move |value| {
                    let missing = WriteRefusal::ConcurrentChange;
                    let map = value.as_object_mut().ok_or(missing)?;
                    if text != key && map.contains_key(&text) {
                        return Err(WriteRefusal::Invalid("settings_editor.error.duplicate_key"));
                    }
                    let item = map.remove(&key).ok_or(missing)?;
                    map.insert(text.clone(), item);
                    Ok(())
                })
            }
            PartRole::NewItem => {
                if !self
                    .fields
                    .get(path)
                    .is_some_and(|state| state.drafts.contains_key(&part.nested))
                {
                    tracing::info!(reason = "draft is gone", "refused");
                    return;
                }
                save_at(path, &part.nested, cx, move |value| {
                    value
                        .as_array_mut()
                        .ok_or(WriteRefusal::ConcurrentChange)?
                        .push(parsed.clone());
                    Ok(())
                })
            }
            PartRole::NewMapValue | PartRole::NewMapKey => unreachable!(),
        };
        let draft =
            (part.role == PartRole::NewItem).then(|| DraftChange::Added(part.nested.clone()));
        drop(_group);
        self.finish_structured(path.clone(), task, span, draft, window, cx);
    }

    fn finish_structured(
        &mut self,
        path: FieldPath,
        task: gpui::Task<WriteOutcome>,
        span: tracing::Span,
        draft: Option<DraftChange>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = path.clone();
        // The settings observer can draw a shorter list before the write callback
        // moves the inputs, briefly dropping the focused row from the window.
        if matches!(draft, Some(DraftChange::List { .. })) {
            let state = self.fields.entry(target.clone()).or_default();
            if state.pending.list_edits == 0 {
                state.pending.displayed = FieldState::list_value(&target, cx).map(Rc::new);
            }
            state.pending.list_edits += 1;
        }
        self.await_write(path, task, span, window, cx, move |this, outcome, _, cx| {
            tracing::debug!(
                kind = match &outcome {
                    WriteOutcome::Written => "written",
                    WriteOutcome::Unchanged => "unchanged",
                    WriteOutcome::Refused(_) => "refused",
                },
                count = 1,
                "structured commit completed"
            );
            let Some(state) = this.fields.get_mut(&target) else {
                return;
            };
            let accepted = !matches!(outcome, WriteOutcome::Refused(_));
            match draft {
                Some(DraftChange::Added(nested)) if accepted => {
                    state.drafts.remove(&nested);
                    state
                        .parts
                        .retain(|key, _| !(key.nested == nested && key.role.is_new_entry()));
                }
                Some(DraftChange::List {
                    nested,
                    index,
                    swap_with,
                }) => {
                    state.pending.list_edits -= 1;
                    state.pending.displayed = None;
                    if accepted && state.pending.remaining > 0 {
                        state.move_list_inputs(&nested, index, swap_with);
                    }
                    if state.pending.remaining > 0
                        && let Some(value) = FieldState::list_value(&target, cx)
                    {
                        state.sync_parts(&value, false, true, cx);
                        if state.pending.list_edits > 0 {
                            state.pending.displayed = Some(Rc::new(value));
                        }
                    }
                }
                _ => {}
            }
        });
    }

    fn ensure_structured_input(
        &mut self,
        path: &FieldPath,
        text: String,
        part: PartKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> FocusHandle {
        if let Some(state) = self
            .fields
            .get(path)
            .and_then(|state| state.parts.get(&part))
        {
            return state.input.focus_handle(cx);
        }
        let field_schema = field_schema_for(path, cx);
        let schema = part_schema(&field_schema, &part);
        let (title, description, invalid) = self.part_a11y(path, &part, &field_schema, schema, cx);
        let input = cx.new(|cx| {
            let mut input = TextInput::new(window, cx).label(title);
            input.set_text(&text, cx);
            input.set_field_accessibility(description, invalid, cx);
            input
        });
        let focus = input.focus_handle(cx);
        let path_for_sub = path.clone();
        let subscription =
            cx.subscribe_in(&input, window, move |this, input, event, window, cx| {
                if *event != TextInputEvent::Confirmed {
                    return;
                }
                // A row can move between creating the input and confirming its text.
                let Some(part) = this.fields[&path_for_sub]
                    .parts
                    .iter()
                    .find_map(|(key, state)| (&state.input == input).then(|| key.clone()))
                else {
                    return;
                };
                let text = input.read(cx).text().to_owned();
                this.apply_structured(&path_for_sub, ScalarEdit::Text(text), &part, window, cx);
            });
        self.fields.entry(path.clone()).or_default().parts.insert(
            part,
            StructuredInput {
                input,
                published: text,
                _subscription: subscription,
            },
        );
        focus
    }

    fn structured_input(
        &mut self,
        path: &FieldPath,
        text: String,
        part: PartKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let focus = self.ensure_structured_input(path, text, part.clone(), window, cx);
        let input_entity = self.fields[path].parts[&part].input.clone();
        let key = ControlKey::Part(path.clone(), part);
        let selector = key.selector();
        let control_id = gpui::ElementId::from(&focus);
        let anchor = control_anchor(&focus, &self.field_scroll, window, cx, false);
        self.register_focus(key, focus.clone());
        div()
            .id((control_id, "anchor"))
            .relative()
            .child(anchor)
            .flex_1()
            .min_w(yard_ui::Space::S48.rems(cx) * 2.)
            .debug_selector(|| selector)
            .child(yard_ui::TextField::frame(focus.is_focused(window), cx).child(input_entity))
            .into_any_element()
    }

    fn part_a11y(
        &self,
        path: &FieldPath,
        part: &PartKey,
        field_schema: &Value,
        schema: &Value,
        cx: &App,
    ) -> (SharedString, Option<SharedString>, bool) {
        let title = part_title(path, part, field_schema, schema, cx);
        let help = part_help(path, part, field_schema, schema, cx);
        let error = self
            .fields
            .get(path)
            .and_then(|s| s.error.as_ref().map(|e| e.message(s.input.as_ref(), cx)));
        let invalid = error.is_some();
        (title, join_description(help, error), invalid)
    }

    fn anchor_control(
        &mut self,
        key: ControlKey,
        window: &mut Window,
        cx: &mut Context<Self>,
        build: impl FnOnce(gpui::ElementId, FocusHandle) -> AnyElement,
    ) -> AnyElement {
        let selector = key.selector();
        let focus = self.control_focus(key, cx);
        let anchor = control_anchor(&focus, &self.field_scroll, window, cx, false);
        let control_id = gpui::ElementId::from(&focus);
        let control = build(control_id.clone(), focus);
        div()
            .id((control_id, "anchor"))
            .relative()
            .child(anchor)
            .debug_selector(|| selector)
            .child(control)
            .into_any_element()
    }

    fn scalar_control(
        &mut self,
        path: &FieldPath,
        schema: &Value,
        value: &Value,
        part: PartKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let kind = field_control(schema, schema);
        let field_schema = field_schema_for(path, cx);
        let (title, description, invalid) = self.part_a11y(path, &part, &field_schema, schema, cx);
        if kind.kind == FieldKind::Switch && !kind.nullable {
            let view = cx.weak_entity();
            let path = path.clone();
            let key = ControlKey::Part(path.clone(), part.clone());
            let on = value.as_bool().unwrap_or(false);
            return self.anchor_control(key, window, cx, |control_id, focus| {
                Switch::new(control_id, title, on)
                    .with_focus_handle(focus)
                    .field_accessibility(description, invalid)
                    .on_toggle(move |on, window, cx| {
                        // Fails only when the view has gone.
                        view.update(cx, |this, cx| {
                            this.apply_structured(
                                &path,
                                ScalarEdit::Value(Value::Bool(on)),
                                &part,
                                window,
                                cx,
                            )
                        })
                        .ok();
                    })
                    .into_any_element()
            });
        }
        let options = match &kind.kind {
            FieldKind::Choice(options) => Some(
                options
                    .iter()
                    .map(|value| Value::String(value.clone()))
                    .collect::<Vec<_>>(),
            ),
            FieldKind::Switch => Some(vec![Value::Bool(true), Value::Bool(false)]),
            _ => None,
        };
        if let Some(mut options) = options {
            if kind.nullable {
                options.push(Value::Null);
            }
            let labels = options
                .iter()
                .map(|value| {
                    if value.is_null() {
                        t(cx, "settings_editor.follow_system")
                    } else {
                        value_label(path.section, &path.field, value, cx)
                    }
                })
                .collect();
            let selected = options.iter().position(|option| option == value);
            let view = cx.weak_entity();
            let path = path.clone();
            let key = ControlKey::Part(path.clone(), part.clone());
            self.anchor_control(key, window, cx, |control_id, focus| {
                Dropdown::new(control_id, title, labels, selected)
                    .with_focus_handle(focus)
                    .field_accessibility(description, invalid)
                    .on_select(move |index, window, cx| {
                        if let Some(value) = options.get(index) {
                            // Fails only when the view has gone.
                            view.update(cx, |this, cx| {
                                this.apply_structured(
                                    &path,
                                    ScalarEdit::Value(value.clone()),
                                    &part,
                                    window,
                                    cx,
                                )
                            })
                            .ok();
                        }
                    })
                    .into_any_element()
            })
        } else {
            self.structured_input(
                path,
                if part.role == PartRole::NewItem {
                    String::new()
                } else {
                    display(value)
                },
                part,
                window,
                cx,
            )
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn nested_fields(
        &mut self,
        path: &FieldPath,
        nested: &[Rc<str>],
        schema: &Value,
        value: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Vec<AnyElement>, Option<FocusHandle>) {
        let mut rows = Vec::new();
        let mut first_focus = None;
        if let Some(properties) = schema["properties"].as_object() {
            for (name, schema) in properties {
                let mut child_nested = nested.to_vec();
                let segment: Rc<str> = name.as_str().into();
                child_nested.push(segment.clone());
                let value = &value[name];
                let plain_map = schema["type"] == "object"
                    && schema["additionalProperties"].is_object()
                    && schema["properties"]
                        .as_object()
                        .is_none_or(serde_json::Map::is_empty);
                let child = if plain_map {
                    self.render_structured_at(path, schema, value, &child_nested, window, cx)
                } else if schema["type"] == "object" && schema["properties"].is_object() {
                    let (children, inner_focus) =
                        self.nested_fields(path, &child_nested, schema, value, window, cx);
                    if first_focus.is_none() {
                        first_focus = inner_focus;
                    }
                    v_flex().gap_2().children(children).into_any_element()
                } else if field_control(schema, schema).kind == FieldKind::FileOnly {
                    self.render_structured_at(path, schema, value, &child_nested, window, cx)
                } else {
                    self.scalar_control(
                        path,
                        schema,
                        value,
                        PartKey::at(&child_nested, PartRole::Property),
                        window,
                        cx,
                    )
                };
                if first_focus.is_none() {
                    first_focus = self
                        .drawn_focus(&ControlKey::property(path, &child_nested))
                        .cloned();
                }
                rows.push(
                    v_flex()
                        .gap_1()
                        .child(Label::new(field_title(name)))
                        .child(child)
                        .into_any_element(),
                );
            }
        }
        (rows, first_focus)
    }

    pub(super) fn render_structured_at(
        &mut self,
        path: &FieldPath,
        schema: &Value,
        value: &Value,
        nested: &[Rc<str>],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let property = ControlKey::property(path, nested);
        let mut rows = Vec::new();
        if let Some(items) = value.as_array() {
            for (index, item) in items.iter().enumerate() {
                let input = self.scalar_control(
                    path,
                    &schema["items"],
                    item,
                    PartKey::at(nested, PartRole::Item(index)),
                    window,
                    cx,
                );
                let mut row = h_flex().w_full().flex_wrap().gap_2().child(input);
                for (label, prefix, swap_with) in [
                    ("Move up", "move-up", Some(index.saturating_sub(1))),
                    ("Move down", "move-down", Some(index + 1)),
                    ("Remove", "remove", None),
                ] {
                    let at_boundary = swap_with == Some(index) || swap_with == Some(items.len());
                    let nested = nested.to_vec();
                    let path = path.clone();
                    let button = self.structured_button(
                        ControlKey::Action(
                            path.clone(),
                            nested.clone(),
                            PartAction::List(prefix, index),
                        ),
                        label,
                        window,
                        cx,
                        move |this, window, cx| {
                            if at_boundary {
                                return;
                            }
                            let span =
                                tracing::info_span!("settings-editor-change", kind = "list_action");
                            let task = span.in_scope(|| {
                                save_at(&path, &nested, cx, move |value| {
                                    let items = value
                                        .as_array_mut()
                                        .ok_or(WriteRefusal::ConcurrentChange)?;
                                    if index >= items.len()
                                        || swap_with.is_some_and(|other| other >= items.len())
                                    {
                                        return Err(WriteRefusal::ConcurrentChange);
                                    }
                                    if let Some(other) = swap_with {
                                        items.swap(index, other);
                                    } else {
                                        items.remove(index);
                                    }
                                    Ok(())
                                })
                            });
                            let change = DraftChange::List {
                                nested: nested.clone(),
                                index,
                                swap_with,
                            };
                            this.finish_structured(
                                path.clone(),
                                task,
                                span,
                                Some(change),
                                window,
                                cx,
                            );
                        },
                    );
                    row = row.child(button);
                }
                rows.push(row.into_any_element());
            }
            if self
                .fields
                .get(path)
                .is_some_and(|state| state.drafts.contains_key(nested))
            {
                rows.push(self.scalar_control(
                    path,
                    &schema["items"],
                    &schema_initial(&schema["items"]),
                    PartKey::at(nested, PartRole::NewItem),
                    window,
                    cx,
                ));
            }
        } else if let Some(map) = value.as_object() {
            let is_map = schema
                .get("additionalProperties")
                .is_some_and(Value::is_object);
            if !is_map {
                let (children, first_focus) =
                    self.nested_fields(path, nested, schema, value, window, cx);
                rows.extend(children);
                if let Some(focus) = first_focus {
                    self.register_focus(property, focus);
                }
                return div()
                    .debug_selector(|| format!("field:{}", path.part_base(nested)))
                    .child(v_flex().gap_2().children(rows))
                    .into_any_element();
            }
            for (key, item) in map {
                let key: Rc<str> = key.as_str().into();
                let mut row = h_flex().w_full().flex_wrap().gap_2();
                row = row.child(self.structured_input(
                    path,
                    key.to_string(),
                    PartKey::at(nested, PartRole::MapKey(key.clone())),
                    window,
                    cx,
                ));
                row = row.child(self.scalar_control(
                    path,
                    &schema["additionalProperties"],
                    item,
                    PartKey::at(nested, PartRole::MapValue(key.clone())),
                    window,
                    cx,
                ));
                let nested = nested.to_vec();
                let path = path.clone();
                let remove_key = key.clone();
                row = row.child(self.structured_button(
                    ControlKey::Action(path.clone(), nested.clone(), PartAction::Remove(key)),
                    "Remove",
                    window,
                    cx,
                    move |this, window, cx| {
                        let span = tracing::info_span!("settings-editor-change", kind = "remove");
                        let key = remove_key.to_string();
                        let task = span.in_scope(|| {
                            save_at(&path, &nested, cx, move |value| {
                                value
                                    .as_object_mut()
                                    .ok_or(WriteRefusal::ConcurrentChange)?
                                    .remove(&key);
                                Ok(())
                            })
                        });
                        this.finish_structured(path.clone(), task, span, None, window, cx);
                    },
                ));
                rows.push(row.into_any_element());
            }
            let draft_value = self
                .fields
                .get(path)
                .and_then(|state| state.drafts.get(nested));
            if let Some(draft_value) = draft_value {
                let draft_value = draft_value
                    .clone()
                    .unwrap_or_else(|| schema_initial(&schema["additionalProperties"]));
                rows.push(self.structured_input(
                    path,
                    String::new(),
                    PartKey::at(nested, PartRole::NewMapKey),
                    window,
                    cx,
                ));
                rows.push(self.scalar_control(
                    path,
                    &schema["additionalProperties"],
                    &draft_value,
                    PartKey::at(nested, PartRole::NewMapValue),
                    window,
                    cx,
                ));
                let nested_for_add = nested.to_vec();
                let path_for_add = path.clone();
                let item_schema = schema["additionalProperties"].clone();
                rows.push(self.structured_button(
                    ControlKey::Action(path.clone(), nested.to_vec(), PartAction::ConfirmAdd),
                    "Add",
                    window,
                    cx,
                    move |this, window, cx| {
                        let span = tracing::info_span!("settings-editor-change", kind = "add");
                        let _group = span.enter();
                        let state = this.fields.get(&path_for_add);
                        if !state.is_some_and(|state| state.drafts.contains_key(&nested_for_add)) {
                            tracing::info!(reason = "draft is gone", "refused");
                            return;
                        }
                        let part_text = |role| {
                            state
                                .and_then(|state| {
                                    state.parts.get(&PartKey {
                                        nested: nested_for_add.clone(),
                                        role,
                                    })
                                })
                                .map(|state| state.input.read(cx).text().to_owned())
                        };
                        let Some(key) = part_text(PartRole::NewMapKey) else {
                            tracing::info!(reason = "draft key is missing", "refused");
                            return;
                        };
                        let parsed = if matches!(
                            field_control(&item_schema, &item_schema).kind,
                            FieldKind::Choice(_) | FieldKind::Switch
                        ) {
                            Ok(state
                                .and_then(|state| state.drafts.get(&nested_for_add))
                                .and_then(Clone::clone)
                                .unwrap_or_else(|| schema_initial(&item_schema)))
                        } else {
                            let Some(text) = part_text(PartRole::NewMapValue) else {
                                tracing::info!(reason = "draft value is missing", "refused");
                                return;
                            };
                            parse_scalar(&text, &item_schema)
                        };
                        let parsed = match parsed {
                            Ok(value) => value,
                            Err(error) => {
                                tracing::info!(kind = "number", count = 0, "refused");
                                this.show_error(
                                    &path_for_add,
                                    FieldError::Number(error),
                                    window,
                                    cx,
                                );
                                return;
                            }
                        };
                        let task = save_at(&path_for_add, &nested_for_add, cx, move |value| {
                            let map = value
                                .as_object_mut()
                                .ok_or(WriteRefusal::ConcurrentChange)?;
                            if map.contains_key(&key) {
                                return Err(WriteRefusal::Invalid(
                                    "settings_editor.error.duplicate_key",
                                ));
                            }
                            map.insert(key.clone(), parsed.clone());
                            Ok(())
                        });
                        drop(_group);
                        this.finish_structured(
                            path_for_add.clone(),
                            task,
                            span,
                            Some(DraftChange::Added(nested_for_add.clone())),
                            window,
                            cx,
                        );
                    },
                ));
            }
        }
        let draft_nested = nested.to_vec();
        let draft_path = path.clone();
        let array = value.is_array();
        let item_is_button = array
            && matches!(
                field_control(&schema["items"], &schema["items"]).kind,
                FieldKind::Choice(_) | FieldKind::Switch
            );
        rows.push(self.structured_button(
            ControlKey::Action(path.clone(), nested.to_vec(), PartAction::Add),
            "Add",
            window,
            cx,
            move |this, window, cx| {
                this.fields
                    .entry(draft_path.clone())
                    .or_default()
                    .drafts
                    .insert(draft_nested.clone(), None);
                if this.is_settings_visible(window, cx) {
                    let part = PartKey::at(
                        &draft_nested,
                        if array {
                            PartRole::NewItem
                        } else {
                            PartRole::NewMapKey
                        },
                    );
                    let focus = if item_is_button {
                        this.control_focus(ControlKey::Part(draft_path.clone(), part), cx)
                    } else {
                        this.ensure_structured_input(&draft_path, String::new(), part, window, cx)
                    };
                    window.defer(cx, move |window, cx| focus.focus(window, cx));
                }
                cx.notify();
            },
        ));
        let first = if value.as_array().is_some_and(|v| !v.is_empty()) {
            ControlKey::Part(path.clone(), PartKey::at(nested, PartRole::Item(0)))
        } else if let Some(key) = value.as_object().and_then(|v| v.keys().next()) {
            ControlKey::Part(
                path.clone(),
                PartKey::at(nested, PartRole::MapValue(key.as_str().into())),
            )
        } else {
            ControlKey::Action(path.clone(), nested.to_vec(), PartAction::Add)
        };
        if let Some(focus) = self.drawn_focus(&first).cloned() {
            self.register_focus(property, focus);
        }
        div()
            .debug_selector(|| format!("field:{}", path.part_base(nested)))
            .child(v_flex().gap_2().children(rows))
            .into_any_element()
    }
}

pub(super) fn part_text(key: &PartKey, root: &Value) -> Option<String> {
    let mut current = root;
    for segment in &key.nested {
        match current.get(segment.as_ref()) {
            Some(next) => current = next,
            None if key.role == PartRole::Property => return Some(display(&Value::Null)),
            None => return None,
        }
    }
    match &key.role {
        PartRole::Property => Some(display(current)),
        PartRole::Item(index) => current.as_array()?.get(*index).map(display),
        PartRole::MapKey(name) => current
            .as_object()?
            .contains_key(name.as_ref())
            .then(|| name.to_string()),
        PartRole::MapValue(name) => current.as_object()?.get(name.as_ref()).map(display),
        PartRole::NewItem | PartRole::NewMapKey | PartRole::NewMapValue => None,
    }
}

fn display(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}
fn parse_scalar(text: &str, schema: &Value) -> Result<Value, fields::NumberError> {
    let control = field_control(schema, schema);
    Ok(match control.kind {
        FieldKind::Number { .. } => return fields::parse_number(text, &control.kind),
        FieldKind::Text | FieldKind::Choice(_) => Value::String(text.into()),
        _ => serde_json::from_str(text).unwrap_or(Value::String(text.into())),
    })
}
impl SettingsEditor {
    pub(super) fn file_repair_controls(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let problem = yard_settings::file_problem(cx)?;
        let path = yard_settings::settings_path(cx)?;
        let file = path.file_name()?.to_string_lossy().into_owned();
        let title = match problem {
            FileProblem::Parse(_) => "settings_editor.file.error",
            FileProblem::Unreadable => "settings_editor.file.unreadable",
        };
        let title = t_with(cx, title, &[("file", &file)]);
        let body = match problem.position() {
            Some((line, column)) => t_with(
                cx,
                "settings_editor.file.position",
                &[("line", &line.to_string()), ("column", &column.to_string())],
            ),
            None => t(cx, "settings_editor.file.description"),
        };
        let ext = self.ext.clone();
        let name = file.clone();
        let open = Button::new("settings-file-open", t(cx, "settings_editor.file.open")).on_click(
            move |window, cx| {
                if ext.open_path(&path, cx).is_err() {
                    let name = name.clone();
                    ext.show_toast(
                        Toast::localized(ToastKind::Error, move |cx| {
                            t_with(cx, "settings_editor.file.open_failed", &[("file", &name)])
                        }),
                        window,
                        cx,
                    );
                }
            },
        );
        let callout = Callout::new("settings-file-problem", Severity::Warning, title.clone())
            .body(body.clone())
            .announce_politely()
            .action(open)
            .debug_action_selector("settings-file-open")
            .render(window, cx)
            .into_element();
        let mut group = v_flex()
            .gap(Space::S8.rems(cx))
            .w_full()
            .debug_selector(|| "settings-file-problem".into())
            .child(yard_ui::production_a11y_element(
                callout,
                move |_, node, _, _| {
                    node.set_label(title.as_ref());
                    node.set_description(body.as_ref());
                    Vec::new()
                },
            ))
            .child(self.structured_button(
                ControlKey::Named("settings-file-reset"),
                &t(cx, "settings_editor.file.reset"),
                window,
                cx,
                |this, _, cx| {
                    this.confirm_file_reset = true;
                    cx.notify();
                },
            ));
        if self.confirm_file_reset {
            group = group
                .child(
                    Label::caption(t(cx, "settings_editor.file.backup")).id("settings-file-backup"),
                )
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap(Space::S8.rems(cx))
                        .child(self.structured_button(
                            ControlKey::Named("settings-file-reset-confirm"),
                            "Confirm reset",
                            window,
                            cx,
                            move |this, window, cx| this.reset_file(file.clone(), window, cx),
                        ))
                        .child(self.structured_button(
                            ControlKey::Named("settings-file-reset-cancel"),
                            "Cancel",
                            window,
                            cx,
                            |this, window, cx| {
                                this.confirm_file_reset = false;
                                if let Some(focus) =
                                    this.drawn_focus(&ControlKey::Named("settings-file-reset"))
                                {
                                    focus.focus(window, cx);
                                }
                                cx.notify();
                            },
                        )),
                );
        }
        Some(group.into_any_element())
    }

    fn reset_file(&mut self, file: String, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_file_reset = false;
        cx.notify();
        let task = yard_settings::reset_file(cx);
        cx.spawn_in(window, async move |view, cx| {
            let outcome = task.await;
            let refused = matches!(outcome, FileResetOutcome::Refused(_));
            let kind = if refused {
                ToastKind::Error
            } else {
                ToastKind::Info
            };
            let toast = Toast::localized(kind, move |cx| match &outcome {
                FileResetOutcome::Reset { backup } => t_with(
                    cx,
                    "settings_editor.file.reset_done",
                    &[("file", &file), ("backup", backup)],
                ),
                FileResetOutcome::Unchanged => {
                    t_with(cx, "settings_editor.file.unchanged", &[("file", &file)])
                }
                FileResetOutcome::Refused(_) => {
                    t_with(cx, "settings_editor.file.failed", &[("file", &file)])
                }
            });
            // The user may have closed Settings while the write was pending.
            view.update_in(cx, |this, window, cx| {
                this.ext.show_toast(toast, window, cx);
                let focus = if !this.is_settings_visible(window, cx) {
                    None
                } else if refused {
                    this.drawn_focus(&ControlKey::Named("settings-file-reset"))
                } else {
                    let sections = yard_settings::described_sections(cx);
                    Screen::new(this, &sections, cx)
                        .selected_page()
                        .and_then(|selected| {
                            this.drawn_focus(&ControlKey::Navigation(selected.identity()))
                        })
                };
                if let Some(focus) = focus {
                    focus.focus(window, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn repair_controls(
        &mut self,
        section: &DescribedSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let bad = yard_settings::invalid_fields(cx, section.key);
        if bad.is_empty() {
            return Vec::new();
        }
        let warning = t_with(
            cx,
            "settings_editor.invalid_keys",
            &[("keys", &bad.join(", "))],
        );
        let mut controls = vec![
            Label::new(warning)
                .id(format!("repair-warning:{}", section.key))
                .into_any_element(),
        ];
        let scalar =
            yard_settings::saved_section(cx, section.key).is_some_and(|value| !value.is_object());
        if scalar && yard_settings::has_managed_fields(cx, section.key) {
            return controls;
        }
        let bad: Vec<_> = bad
            .into_iter()
            .filter(|field| scalar || !yard_settings::is_managed(cx, section.key, field))
            .collect();
        if bad.is_empty() {
            return controls;
        }
        for field in bad
            .iter()
            .filter(|field| !scalar || field.as_str() != section.key)
        {
            let key = section.key;
            let field_path = FieldPath::new(key, field.as_str());
            controls.push(self.structured_button(
                ControlKey::RepairField(field_path.clone()),
                "Reset this field",
                window,
                cx,
                move |this, window, cx| {
                    let task = yard_settings::repair_value(cx, key, Some(&field_path.field));
                    this.reset_field(field_path.clone(), task, window, cx);
                },
            ));
        }
        let key = section.key;
        controls.push(self.structured_button(
            ControlKey::RepairSection(key),
            "Reset this section",
            window,
            cx,
            move |this, _, cx| {
                this.repair_section = Some(key);
                cx.notify();
            },
        ));
        if self.repair_section == Some(key) {
            controls.push(self.structured_button(
                ControlKey::Named("repair-confirm"),
                "Confirm reset",
                window,
                cx,
                move |this, window, cx| {
                    let bad = yard_settings::invalid_fields(cx, key);
                    let fields = if bad.iter().any(|field| field == key) {
                        this.fields
                            .keys()
                            .filter(|path| path.section == key)
                            .cloned()
                            .collect::<Vec<_>>()
                    } else {
                        bad.into_iter()
                            .map(|field| FieldPath::new(key, field))
                            .collect()
                    };
                    let task = yard_settings::repair_value(cx, key, None);
                    cx.spawn_in(window, async move |view, cx| {
                        let outcome = task.await;
                        // Fails only when the view or window has gone.
                        view.update_in(cx, |this, window, cx| {
                            if let WriteOutcome::Refused(reason) = outcome {
                                tracing::info!(?reason, "refused");
                                this.ext.show_toast(
                                    error_toast(FieldError::Write(reason), None),
                                    window,
                                    cx,
                                );
                                cx.notify();
                                return;
                            }
                            for path in fields {
                                if !yard_settings::is_managed(cx, key, &path.field) {
                                    this.discard_field_draft(&path, cx);
                                }
                            }
                            this.repair_section = None;
                            this.ext.show_toast(
                                yard_ui::Toast::localized(yard_ui::ToastKind::Info, move |cx| {
                                    t_with(
                                        cx,
                                        "settings_editor.announcement.repair",
                                        &[("title", &section_title_for_key(key, cx))],
                                    )
                                }),
                                window,
                                cx,
                            );
                            if this.is_settings_visible(window, cx) {
                                this.focus_target = Some(FocusTarget::SectionNav(key));
                            }
                            cx.notify();
                        })
                        .ok();
                    })
                    .detach();
                },
            ));
            controls.push(self.structured_button(
                ControlKey::Named("repair-cancel"),
                "Cancel",
                window,
                cx,
                |this, _, cx| {
                    this.repair_section = None;
                    cx.notify();
                },
            ));
        }
        controls
    }
}
fn section_title_for_key(key: &str, cx: &App) -> SharedString {
    yard_settings::described_sections(cx)
        .iter()
        .find(|s| s.key == key)
        .map_or_else(|| field_title(key).into(), |s| section_title(s, cx))
}

fn schema_initial(schema: &Value) -> Value {
    schema
        .get("default")
        .cloned()
        .or_else(|| {
            schema["enum"]
                .as_array()
                .and_then(|options| options.first())
                .cloned()
        })
        .unwrap_or_else(|| match schema["type"].as_str() {
            Some("boolean") => Value::Bool(false),
            Some("integer" | "number") => Value::from(0),
            _ => Value::String(String::new()),
        })
}

pub(super) fn part_schema<'a>(field_schema: &'a Value, key: &PartKey) -> &'a Value {
    let mut schema = field_schema;
    for name in &key.nested {
        schema = &schema["properties"][name.as_ref()];
    }
    match key.role {
        PartRole::Item(_) | PartRole::NewItem => &schema["items"],
        PartRole::MapValue(_) | PartRole::NewMapValue => &schema["additionalProperties"],
        PartRole::Property | PartRole::MapKey(_) | PartRole::NewMapKey => schema,
    }
}

pub(super) fn part_title(
    path: &FieldPath,
    key: &PartKey,
    field_schema: &Value,
    schema: &Value,
    cx: &App,
) -> SharedString {
    if let Some(last) = key.nested.last() {
        schema["title"]
            .as_str()
            .map(|s| s.to_owned().into())
            .unwrap_or_else(|| field_title(last).into())
    } else {
        localized_field_title(path.section, &path.field, field_schema, cx)
    }
}

pub(super) fn part_help(
    path: &FieldPath,
    key: &PartKey,
    field_schema: &Value,
    schema: &Value,
    cx: &App,
) -> Option<SharedString> {
    if key.role == PartRole::Property {
        schema["description"].as_str().map(|s| s.to_owned().into())
    } else {
        field_help(path.section, &path.field, field_schema, cx)
    }
}

pub(super) fn field_schema_for(path: &FieldPath, cx: &App) -> Value {
    yard_settings::described_sections(cx)
        .into_iter()
        .find(|s| s.key == path.section)
        .map(|s| s.schema["properties"][path.field.as_ref()].clone())
        .unwrap_or(Value::Null)
}

fn json_pointer(path: &[Rc<str>]) -> String {
    let mut out = String::new();
    for segment in path {
        out.push('/');
        for ch in segment.chars() {
            match ch {
                '~' => out.push_str("~0"),
                '/' => out.push_str("~1"),
                _ => out.push(ch),
            }
        }
    }
    out
}

// Resolve the pointer against the root read by the queued operation. A
// second edit can be submitted before the first one has published.
fn save_at(
    path: &FieldPath,
    nested: &[Rc<str>],
    cx: &mut App,
    edit: impl Fn(&mut Value) -> Result<(), WriteRefusal> + Send + 'static,
) -> gpui::Task<WriteOutcome> {
    let pointer = json_pointer(nested);
    yard_settings::update_value(cx, path.section, &path.field, move |root| {
        edit(
            root.pointer_mut(&pointer)
                .ok_or(WriteRefusal::ConcurrentChange)?,
        )
    })
}
