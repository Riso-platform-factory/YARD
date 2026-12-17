use super::*;

pub(super) struct StructuredInput {
    pub input: Entity<TextInput>,
    pub(super) published: String,
    _subscription: Subscription,
}

#[derive(Clone)]
enum Operation {
    At(String, Box<Operation>),
    Item(usize),
    Rename(String),
    Value(String),
    Path(String),
    DraftItem,
    DraftValue,
    Draft,
}

enum ScalarEdit {
    Text(String),
    Value(Value),
}

impl SettingsEditor {
    fn opaque_control_id(&mut self, selector: &str) -> gpui::ElementId {
        let next = self.control_ids.len();
        let index = *self.control_ids.entry(selector.to_owned()).or_insert(next);
        ("settings-control", index).into()
    }

    pub(super) fn structured_button(
        &mut self,
        selector: String,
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
        let focus = self
            .button_handles
            .entry(selector.clone())
            .or_insert_with(|| cx.focus_handle())
            .clone();
        let anchor =
            super::control_anchor(&selector, &focus, &self.field_scroll, window, cx, false);
        let control_id = self.opaque_control_id(&selector);
        let button = Button::new(control_id.clone(), label)
            .with_focus_handle(focus.clone())
            .on_click(move |window, cx| {
                let _ = view.update(cx, |this, cx| click_action(this, window, cx));
            });
        self.controls.insert(selector.clone(), focus.clone());
        let view = cx.weak_entity();
        div()
            .id((control_id, "keyboard"))
            .relative()
            .child(anchor)
            .track_focus(&focus)
            .on_key_down(move |event, window, cx| {
                if event.keystroke.key == "enter" || event.keystroke.key == "space" {
                    let _ = view.update(cx, |this, cx| action(this, window, cx));
                    cx.stop_propagation();
                }
            })
            .debug_selector(|| selector)
            .child(button)
            .into_any_element()
    }

    fn apply_structured(
        &mut self,
        section: &'static str,
        field: &str,
        edit: ScalarEdit,
        operation: &Operation,
        cx: &mut Context<Self>,
    ) {
        let schema = operation_schema(section, field, operation, cx);
        let (pointer, operation) = operation_target(operation);
        let base = format!("{section}.{field}{}", selector_suffix(pointer));
        let kind = match operation {
            Operation::At(_, _) => unreachable!("one collection target"),
            Operation::Item(_) | Operation::Value(_) | Operation::Path(_) => "item",
            Operation::Rename(_) => "rename",
            Operation::DraftItem => "add",
            Operation::Draft | Operation::DraftValue => "draft",
        };
        let _group = tracing::info_span!("settings-editor-change", kind).entered();
        let text = match &edit {
            ScalarEdit::Text(text) => text.as_str(),
            ScalarEdit::Value(_) => "",
        };
        let Some(value) = yard_settings::described_sections(cx)
            .into_iter()
            .find(|s| s.key == section)
            .map(|s| s.value[field].clone())
        else {
            return;
        };
        let Some(mut value) = value.pointer(pointer).cloned() else {
            return;
        };
        let parsed = match &edit {
            ScalarEdit::Value(value) => Ok(value.clone()),
            ScalarEdit::Text(text) => parse_scalar(text, &schema),
        };
        let parsed = match parsed {
            Ok(value) => value,
            Err(error) => {
                tracing::info!(kind = "number", count = 0, "refused");
                self.show_error(&format!("{section}.{field}"), FieldError::Number(error), cx);
                return;
            }
        };
        let mut save_value = true;
        match operation {
            Operation::At(_, _) => unreachable!("one collection target"),
            Operation::Item(index) => {
                if let Some(item) = value.as_array_mut().and_then(|items| items.get_mut(*index)) {
                    *item = parsed.clone();
                }
            }
            Operation::Value(key) => {
                if let Some(item) = value.get_mut(key) {
                    *item = parsed.clone();
                }
            }
            Operation::Path(path) => {
                if let Some(item) = value.pointer_mut(path) {
                    *item = parsed.clone();
                }
            }
            Operation::Rename(key) => {
                if text != *key && value.get(text).is_some() {
                    self.show_error(
                        &format!("{section}.{field}"),
                        FieldError::Write(WriteRefusal::Invalid(
                            "settings_editor.error.duplicate_key",
                        )),
                        cx,
                    );
                    return;
                }
                if let Some(map) = value.as_object_mut()
                    && let Some(item) = map.remove(key)
                {
                    map.insert(text.to_owned(), item);
                }
            }
            Operation::DraftItem => {
                if let Some(items) = value.as_array_mut() {
                    let item = parsed.clone();
                    items.push(item);
                }
            }
            Operation::DraftValue => {
                self.map_drafts.insert(base.clone(), parsed);
                save_value = false;
                cx.notify();
            }
            Operation::Draft => save_value = false,
        }
        if save_value {
            let outcome = save_at(section, field, pointer, value, cx);
            tracing::debug!(
                kind = outcome_kind(&outcome),
                count = 1,
                "structured commit completed"
            );
            if !matches!(outcome, WriteOutcome::Refused(_)) {
                self.drafts.remove(&base);
            }
            self.record_outcome(&format!("{section}.{field}"), outcome, cx);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn structured_input(
        &mut self,
        section: &'static str,
        field: &str,
        selector: String,
        text: String,
        operation: Operation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let draft_input = matches!(
            operation_target(&operation).1,
            Operation::Draft | Operation::DraftItem | Operation::DraftValue
        );
        let schema = operation_schema(section, field, &operation, cx);
        let title = operation_title(section, field, &operation, &schema, cx);
        let help = operation_help(section, field, &operation, &schema, cx);
        if !self.structured_inputs.contains_key(&selector) {
            let input = cx.new(|cx| {
                let mut input = TextInput::new(window, cx).label(title);
                input.set_text(&text, cx);
                input
            });
            let field = field.to_owned();
            let subscription = cx.subscribe_in(&input, window, move |this, input, event, _, cx| {
                if *event != TextInputEvent::Confirmed {
                    return;
                }
                let text = input.read(cx).text().to_owned();
                this.apply_structured(section, &field, ScalarEdit::Text(text), &operation, cx);
            });
            self.structured_inputs.insert(
                selector.clone(),
                StructuredInput {
                    input,
                    published: text.clone(),
                    _subscription: subscription,
                },
            );
        }
        let control_id = self.opaque_control_id(&selector);
        let state = self.structured_inputs.get_mut(&selector).unwrap();
        if !draft_input && state.published != text {
            state
                .input
                .update(cx, |input, cx| input.set_text(&text, cx));
            state.published = text;
        }
        let error = self
            .errors
            .get(format!("{section}.{field}").as_str())
            .map(|error| error.message(None, cx));
        let description = match (help, error.clone()) {
            (Some(help), Some(error)) => Some(format!("{help} {error}").into()),
            (help, error) => help.or(error),
        };
        state.input.update(cx, |input, cx| {
            input.set_field_accessibility(description, error.is_some(), cx)
        });
        self.controls
            .insert(selector.clone(), state.input.focus_handle(cx));
        let anchor = super::control_anchor(
            &selector,
            &state.input.focus_handle(cx),
            &self.field_scroll,
            window,
            cx,
            false,
        );
        div()
            .id((control_id, "anchor"))
            .relative()
            .child(anchor)
            .flex_1()
            .min_w(yard_ui::Space::S48.rems(cx) * 2.)
            .debug_selector(|| selector)
            .child(
                yard_ui::TextField::frame(state.input.focus_handle(cx).is_focused(window), cx)
                    .child(state.input.clone()),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn scalar_control(
        &mut self,
        section: &'static str,
        field: &str,
        selector: String,
        schema: &Value,
        value: &Value,
        operation: Operation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let kind = field_control(schema, schema);
        let title = operation_title(section, field, &operation, schema, cx);
        let help = operation_help(section, field, &operation, schema, cx);
        let error = self
            .errors
            .get(format!("{section}.{field}").as_str())
            .map(|error| error.message(None, cx));
        let description = match (help, error.clone()) {
            (Some(help), Some(error)) => Some(format!("{help} {error}").into()),
            (help, error) => help.or(error),
        };
        if kind.kind == FieldKind::Switch && !kind.nullable {
            let focus = self
                .button_handles
                .entry(selector.clone())
                .or_insert_with(|| cx.focus_handle())
                .clone();
            self.controls.insert(selector.clone(), focus.clone());
            let view = cx.weak_entity();
            let field_name = field.to_owned();
            let anchor =
                super::control_anchor(&selector, &focus, &self.field_scroll, window, cx, false);
            let control_id = self.opaque_control_id(&selector);
            let control = Switch::new(
                control_id.clone(),
                title.clone(),
                value.as_bool().unwrap_or(false),
            )
            .with_focus_handle(focus)
            .field_accessibility(
                description.clone(),
                self.errors
                    .contains_key(format!("{section}.{field}").as_str()),
            )
            .on_toggle(move |on, _, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.apply_structured(
                        section,
                        &field_name,
                        ScalarEdit::Value(Value::Bool(on)),
                        &operation,
                        cx,
                    )
                });
            });
            return div()
                .id((control_id, "anchor"))
                .relative()
                .child(anchor)
                .debug_selector(|| selector)
                .child(control)
                .into_any_element();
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
                        value_label(section, field, value, cx)
                    }
                })
                .collect();
            let selected = options.iter().position(|option| option == value);
            let focus = self
                .button_handles
                .entry(selector.clone())
                .or_insert_with(|| cx.focus_handle())
                .clone();
            self.controls.insert(selector.clone(), focus.clone());
            let view = cx.weak_entity();
            let invalid = self
                .errors
                .contains_key(format!("{section}.{field}").as_str());
            let anchor =
                super::control_anchor(&selector, &focus, &self.field_scroll, window, cx, false);
            let control_id = self.opaque_control_id(&selector);
            let field = field.to_owned();
            div()
                .id((control_id.clone(), "anchor"))
                .relative()
                .child(anchor)
                .debug_selector(|| selector.clone())
                .child(
                    Dropdown::new(control_id, title, labels, selected)
                        .with_focus_handle(focus)
                        .field_accessibility(description, invalid)
                        .on_select(move |index, _, cx| {
                            if let Some(value) = options.get(index) {
                                let _ = view.update(cx, |this, cx| {
                                    this.apply_structured(
                                        section,
                                        &field,
                                        ScalarEdit::Value(value.clone()),
                                        &operation,
                                        cx,
                                    )
                                });
                            }
                        }),
                )
                .into_any_element()
        } else {
            self.structured_input(
                section,
                field,
                selector,
                if matches!(operation_target(&operation).1, Operation::DraftItem) {
                    String::new()
                } else {
                    display(value)
                },
                operation,
                window,
                cx,
            )
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn nested_fields(
        &mut self,
        section: &'static str,
        field: &str,
        base: &str,
        pointer: &str,
        schema: &Value,
        value: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        if let Some(properties) = schema["properties"].as_object() {
            for (name, schema) in properties {
                let selector = format!("field:{base}.{name}");
                let path = format!("{pointer}/{}", name.replace('~', "~0").replace('/', "~1"));
                let value = &value[name];
                let plain_map = schema["type"] == "object"
                    && schema["additionalProperties"].is_object()
                    && schema["properties"]
                        .as_object()
                        .is_none_or(serde_json::Map::is_empty);
                let child = if plain_map {
                    self.render_structured_at(section, field, schema, value, &path, window, cx)
                } else if schema["type"] == "object" && schema["properties"].is_object() {
                    v_flex()
                        .gap_2()
                        .children(self.nested_fields(
                            section,
                            field,
                            &format!("{base}.{name}"),
                            &path,
                            schema,
                            value,
                            window,
                            cx,
                        ))
                        .into_any_element()
                } else if field_control(schema, schema).kind == FieldKind::FileOnly {
                    self.render_structured_at(section, field, schema, value, &path, window, cx)
                } else {
                    self.scalar_control(
                        section,
                        field,
                        selector,
                        schema,
                        value,
                        Operation::Path(path),
                        window,
                        cx,
                    )
                };
                rows.push(
                    v_flex()
                        .gap_1()
                        .child(Label::new(field_title(name)))
                        .child(child)
                        .into_any_element(),
                );
            }
        }
        rows
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_structured(
        &mut self,
        section: &'static str,
        field: &str,
        schema: &Value,
        value: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.render_structured_at(section, field, schema, value, "", window, cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_structured_at(
        &mut self,
        section: &'static str,
        field: &str,
        schema: &Value,
        value: &Value,
        pointer: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let base = format!("{section}.{field}{}", selector_suffix(pointer));
        let mut rows = Vec::new();
        if let Some(items) = value.as_array() {
            for (index, item) in items.iter().enumerate() {
                let input = self.scalar_control(
                    section,
                    field,
                    format!("item:{base}:{index}"),
                    &schema["items"],
                    item,
                    at(pointer, Operation::Item(index)),
                    window,
                    cx,
                );
                let mut row = h_flex().w_full().flex_wrap().gap_2().child(input);
                for (label, prefix, delta) in [
                    ("Move up", "move-up", -1_i32),
                    ("Move down", "move-down", 1),
                    ("Remove", "remove", 0),
                ] {
                    let pointer = pointer.to_owned();
                    let field = field.to_owned();
                    let button = self.structured_button(
                        format!("{prefix}:{base}:{index}"),
                        label,
                        window,
                        cx,
                        move |this, _, cx| {
                            let _group =
                                tracing::info_span!("settings-editor-change", kind = "list_action")
                                    .entered();
                            if let Some(mut value) = current_at(section, &field, &pointer, cx)
                                && let Some(items) = value.as_array_mut()
                            {
                                if delta == 0 {
                                    if index < items.len() {
                                        items.remove(index);
                                    }
                                } else {
                                    let other = index as i32 + delta;
                                    if other >= 0 && (other as usize) < items.len() {
                                        items.swap(index, other as usize);
                                    } else {
                                        return;
                                    }
                                }
                                let outcome = save_at(section, &field, &pointer, value, cx);
                                tracing::debug!(
                                    kind = outcome_kind(&outcome),
                                    count = 1,
                                    "structured commit completed"
                                );
                                this.record_outcome(&format!("{section}.{field}"), outcome, cx);
                            }
                        },
                    );
                    row = row.child(button);
                }
                rows.push(row.into_any_element());
            }
            if self.drafts.contains(&base) {
                rows.push(self.scalar_control(
                    section,
                    field,
                    format!("draft:{base}"),
                    &schema["items"],
                    &schema_initial(&schema["items"]),
                    at(pointer, Operation::DraftItem),
                    window,
                    cx,
                ));
            }
        } else if let Some(map) = value.as_object() {
            let is_map = schema
                .get("additionalProperties")
                .is_some_and(Value::is_object);
            if !is_map {
                rows.extend(
                    self.nested_fields(section, field, &base, pointer, schema, value, window, cx),
                );
                let prefix = format!("field:{base}.");
                if let Some((_, focus)) = self
                    .controls
                    .iter()
                    .filter(|(selector, _)| selector.starts_with(&prefix))
                    .min_by(|(left, _), (right, _)| left.cmp(right))
                {
                    self.controls.insert(format!("field:{base}"), focus.clone());
                }
                return div()
                    .debug_selector(|| format!("field:{base}"))
                    .child(v_flex().gap_2().children(rows))
                    .into_any_element();
            }
            for (key, item) in map {
                let mut row = h_flex().w_full().flex_wrap().gap_2();
                if is_map {
                    row = row.child(self.structured_input(
                        section,
                        field,
                        format!("key:{base}:{key}"),
                        key.clone(),
                        at(pointer, Operation::Rename(key.clone())),
                        window,
                        cx,
                    ));
                } else {
                    row = row.child(Label::new(field_title(key)));
                }
                row = row.child(self.scalar_control(
                    section,
                    field,
                    format!("value:{base}:{key}"),
                    &schema["additionalProperties"],
                    item,
                    if is_map {
                        at(pointer, Operation::Value(key.clone()))
                    } else {
                        Operation::Path(format!("/{}", key.replace('~', "~0").replace('/', "~1")))
                    },
                    window,
                    cx,
                ));
                let pointer = pointer.to_owned();
                let field = field.to_owned();
                let key = key.clone();
                row = row.child(self.structured_button(
                    format!("remove:{base}:{key}"),
                    "Remove",
                    window,
                    cx,
                    move |this, _, cx| {
                        if let Some(mut value) = current_at(section, &field, &pointer, cx)
                            && let Some(map) = value.as_object_mut()
                        {
                            let _group =
                                tracing::info_span!("settings-editor-change", kind = "remove")
                                    .entered();
                            map.remove(&key);
                            let outcome = save_at(section, &field, &pointer, value, cx);
                            tracing::debug!(
                                kind = outcome_kind(&outcome),
                                count = 1,
                                "structured commit completed"
                            );
                            this.record_outcome(&format!("{section}.{field}"), outcome, cx);
                        }
                    },
                ));
                rows.push(row.into_any_element());
            }
            if is_map && self.drafts.contains(&base) {
                rows.push(self.structured_input(
                    section,
                    field,
                    format!("new-key:{base}"),
                    String::new(),
                    Operation::Draft,
                    window,
                    cx,
                ));
                let draft_value = self
                    .map_drafts
                    .get(&base)
                    .cloned()
                    .unwrap_or_else(|| schema_initial(&schema["additionalProperties"]));
                rows.push(self.scalar_control(
                    section,
                    field,
                    format!("new-value:{base}"),
                    &schema["additionalProperties"],
                    &draft_value,
                    at(pointer, Operation::DraftValue),
                    window,
                    cx,
                ));
                let pointer = pointer.to_owned();
                let field = field.to_owned();
                let base = base.clone();
                let item_schema = schema["additionalProperties"].clone();
                rows.push(self.structured_button(
                    format!("confirm-add:{base}"),
                    "Add",
                    window,
                    cx,
                    move |this, _, cx| {
                        let text = |prefix| {
                            this.structured_inputs
                                .get(&format!("{prefix}:{base}"))
                                .map(|state| state.input.read(cx).text().to_owned())
                                .unwrap_or_default()
                        };
                        let _group =
                            tracing::info_span!("settings-editor-change", kind = "add").entered();
                        let key = text("new-key");
                        let text = text("new-value");
                        if let Some(mut value) = current_at(section, &field, &pointer, cx)
                            && let Some(map) = value.as_object_mut()
                        {
                            if map.contains_key(&key) {
                                this.show_error(
                                    &format!("{section}.{field}"),
                                    FieldError::Write(WriteRefusal::Invalid(
                                        "settings_editor.error.duplicate_key",
                                    )),
                                    cx,
                                );
                                return;
                            }
                            let parsed = if matches!(
                                field_control(&item_schema, &item_schema).kind,
                                FieldKind::Choice(_) | FieldKind::Switch
                            ) {
                                Ok(this
                                    .map_drafts
                                    .get(&base)
                                    .cloned()
                                    .unwrap_or_else(|| schema_initial(&item_schema)))
                            } else {
                                parse_scalar(&text, &item_schema)
                            };
                            let parsed = match parsed {
                                Ok(value) => value,
                                Err(error) => {
                                    tracing::info!(kind = "number", count = 0, "refused");
                                    this.show_error(
                                        &format!("{section}.{field}"),
                                        FieldError::Number(error),
                                        cx,
                                    );
                                    return;
                                }
                            };
                            map.insert(key, parsed);
                            let outcome = save_at(section, &field, &pointer, value, cx);
                            tracing::debug!(
                                kind = outcome_kind(&outcome),
                                count = 1,
                                "structured commit completed"
                            );
                            if !matches!(outcome, WriteOutcome::Refused(_)) {
                                this.drafts.remove(&base);
                                this.map_drafts.remove(&base);
                            }
                            this.record_outcome(&format!("{section}.{field}"), outcome, cx);
                        }
                    },
                ));
            }
        }
        let draft = base.clone();
        let array = value.is_array();
        rows.push(self.structured_button(
            format!("add:{base}"),
            "Add",
            window,
            cx,
            move |this, _, cx| {
                this.drafts.insert(draft.clone());
                this.map_drafts.remove(&draft);
                this.pending_focus = Some(if array {
                    format!("draft:{draft}")
                } else {
                    format!("new-key:{draft}")
                });
                cx.notify();
            },
        ));
        let selector = if value.is_array() && value.as_array().is_some_and(|v| !v.is_empty()) {
            format!("item:{base}:0")
        } else if let Some(key) = value.as_object().and_then(|v| v.keys().next()) {
            format!("value:{base}:{key}")
        } else {
            format!("add:{base}")
        };
        if let Some(focus) = self.controls.get(&selector).cloned() {
            self.controls.insert(format!("field:{base}"), focus);
        }
        div()
            .debug_selector(|| format!("field:{base}"))
            .child(v_flex().gap_2().children(rows))
            .into_any_element()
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
fn current_value(section: &str, field: &str, cx: &App) -> Option<Value> {
    yard_settings::described_sections(cx)
        .into_iter()
        .find(|s| s.key == section)
        .map(|s| s.value[field].clone())
}

impl SettingsEditor {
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
            let field = field.clone();
            controls.push(self.structured_button(
                format!("repair-field:{key}.{field}"),
                "Reset this field",
                window,
                cx,
                move |this, _, cx| {
                    let outcome = yard_settings::repair_value(cx, key, Some(&field));
                    let accepted = !matches!(outcome, WriteOutcome::Refused(_));
                    this.record_outcome(&format!("{key}.{field}"), outcome, cx);
                    if accepted {
                        this.discard_field_draft(key, &field, cx);
                        this.announce_reset(key, &field);
                        this.pending_focus = Some(format!("field:{key}.{field}"));
                    }
                },
            ));
        }
        let key = section.key;
        controls.push(self.structured_button(
            format!("repair-section:{key}"),
            "Reset this section",
            window,
            cx,
            move |this, _, cx| {
                this.repair_section = Some(key.into());
                cx.notify();
            },
        ));
        if self.repair_section.as_deref() == Some(key) {
            controls.push(self.structured_button(
                "repair-confirm".into(),
                "Confirm reset",
                window,
                cx,
                move |this, _, cx| {
                    let bad = yard_settings::invalid_fields(cx, key);
                    let fields = if bad.iter().any(|field| field == key) {
                        this.field_values
                            .keys()
                            .filter_map(|field| {
                                field.strip_prefix(&format!("{key}.")).map(str::to_owned)
                            })
                            .collect::<Vec<_>>()
                    } else {
                        bad
                    };
                    let outcome = yard_settings::repair_value(cx, key, None);
                    if !matches!(outcome, WriteOutcome::Refused(_)) {
                        for field in fields {
                            if !yard_settings::is_managed(cx, key, &field) {
                                this.discard_field_draft(key, &field, cx);
                            }
                        }
                        this.repair_section = None;
                        this.announcements.push(yard_ui::Toast::localized(
                            yard_ui::ToastKind::Info,
                            move |cx| {
                                t_with(
                                    cx,
                                    "settings_editor.announcement.repair",
                                    &[("title", &section_title_for_key(key, cx))],
                                )
                            },
                        ));
                        this.pending_focus = Some(format!("repair-page:{key}"));
                    }
                    this.record_outcome(key, outcome, cx);
                },
            ));
            controls.push(self.structured_button(
                "repair-cancel".into(),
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

fn operation_schema(section: &str, field: &str, operation: &Operation, cx: &App) -> Value {
    let root = yard_settings::described_sections(cx)
        .into_iter()
        .find(|s| s.key == section)
        .map(|s| s.schema)
        .unwrap_or(Value::Null);
    let mut schema = &root["properties"][field];
    let (pointer, operation) = operation_target(operation);
    for part in pointer.split('/').skip(1) {
        let name = part.replace("~1", "/").replace("~0", "~");
        schema = &schema["properties"][name];
    }
    match operation {
        Operation::Item(_) | Operation::DraftItem => schema = &schema["items"],
        Operation::Value(_) | Operation::DraftValue => schema = &schema["additionalProperties"],
        Operation::Path(path) => {
            for part in path.split('/').skip(1) {
                let name = part.replace("~1", "/").replace("~0", "~");
                schema = &schema["properties"][name];
            }
        }
        _ => {}
    }
    schema.clone()
}
fn operation_title(
    section: &str,
    field: &str,
    operation: &Operation,
    schema: &Value,
    cx: &App,
) -> SharedString {
    if let Operation::Path(path) | Operation::At(path, _) = operation {
        schema["title"]
            .as_str()
            .map(|s| s.to_owned().into())
            .unwrap_or_else(|| field_title(path.rsplit('/').next().unwrap_or(field)).into())
    } else {
        localized_field_title(section, field, cx)
    }
}
fn operation_help(
    section: &str,
    field: &str,
    operation: &Operation,
    schema: &Value,
    cx: &App,
) -> Option<SharedString> {
    if matches!(operation, Operation::Path(_)) {
        schema["description"].as_str().map(|s| s.to_owned().into())
    } else {
        let root = yard_settings::described_sections(cx)
            .into_iter()
            .find(|s| s.key == section)?;
        field_help(section, field, &root.schema["properties"][field], cx)
    }
}

fn outcome_kind(outcome: &WriteOutcome) -> &'static str {
    match outcome {
        WriteOutcome::Written => "written",
        WriteOutcome::Unchanged => "unchanged",
        WriteOutcome::Refused(_) => "refused",
    }
}

fn at(pointer: &str, operation: Operation) -> Operation {
    if pointer.is_empty() {
        operation
    } else {
        Operation::At(pointer.to_owned(), Box::new(operation))
    }
}
fn operation_target(operation: &Operation) -> (&str, &Operation) {
    if let Operation::At(pointer, operation) = operation {
        (pointer, operation)
    } else {
        ("", operation)
    }
}
fn selector_suffix(pointer: &str) -> String {
    pointer
        .split('/')
        .skip(1)
        .map(|part| format!(".{}", part.replace("~1", "/").replace("~0", "~")))
        .collect()
}
fn current_at(section: &str, field: &str, pointer: &str, cx: &App) -> Option<Value> {
    current_value(section, field, cx)?.pointer(pointer).cloned()
}
fn save_at(section: &str, field: &str, pointer: &str, value: Value, cx: &mut App) -> WriteOutcome {
    if pointer.is_empty() {
        return save(section, field, Some(value), cx);
    }
    let Some(mut root) = current_value(section, field, cx) else {
        return WriteOutcome::Refused(WriteRefusal::UnknownField);
    };
    let Some(target) = root.pointer_mut(pointer) else {
        return WriteOutcome::Refused(WriteRefusal::UnknownField);
    };
    *target = value;
    save(section, field, Some(root), cx)
}
