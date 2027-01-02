use gpui::{Action, App, Global, SharedString};
use std::collections::HashSet;

#[derive(Default)]
struct HiddenActions(HashSet<&'static str>);

impl Global for HiddenActions {}

const DEFAULT_HIDDEN_ACTIONS: &[&str] = &[
    // text_input (keeps Copy, Cut, Paste, SelectAll)
    "text_input::Backspace",
    "text_input::Delete",
    "text_input::DeleteWordBackward",
    "text_input::DeleteWordForward",
    "text_input::DeleteToLineStart",
    "text_input::DeleteToLineEnd",
    "text_input::Left",
    "text_input::Right",
    "text_input::WordLeft",
    "text_input::WordRight",
    "text_input::LineStart",
    "text_input::LineEnd",
    "text_input::SelectLeft",
    "text_input::SelectRight",
    "text_input::SelectWordLeft",
    "text_input::SelectWordRight",
    "text_input::SelectLineStart",
    "text_input::SelectLineEnd",
    "text_input::Enter",
    "text_input::Undo",
    "text_input::Redo",
    // text_area (keeps Copy, Cut, Paste, SelectAll)
    "text_area::Newline",
    "text_area::Confirm",
    "text_area::Left",
    "text_area::Right",
    "text_area::SelectLeft",
    "text_area::SelectRight",
    "text_area::WordLeft",
    "text_area::WordRight",
    "text_area::SelectWordLeft",
    "text_area::SelectWordRight",
    "text_area::Up",
    "text_area::Down",
    "text_area::SelectUp",
    "text_area::SelectDown",
    "text_area::PageUp",
    "text_area::PageDown",
    "text_area::SelectPageUp",
    "text_area::SelectPageDown",
    "text_area::RowStart",
    "text_area::RowEnd",
    "text_area::SelectRowStart",
    "text_area::SelectRowEnd",
    "text_area::TextStart",
    "text_area::TextEnd",
    "text_area::SelectTextStart",
    "text_area::SelectTextEnd",
    "text_area::ScrollToStart",
    "text_area::ScrollToEnd",
    "text_area::Backspace",
    "text_area::Delete",
    "text_area::DeleteWordBackward",
    "text_area::DeleteWordForward",
    "text_area::DeleteToLineStart",
    "text_area::DeleteToLineEnd",
    "text_area::Undo",
    "text_area::Redo",
    // rich_text
    "rich_text::ClearSelection",
    "rich_text::CopySelectionFromMenu",
    // yard_picker
    "yard_picker::SelectNext",
    "yard_picker::SelectPrevious",
    "yard_picker::PageDown",
    "yard_picker::PageUp",
    // yard_tree_view
    "yard_tree_view::ActivateTreeNode",
    "yard_tree_view::SelectTreeNode",
    "yard_tree_view::ResetTreeSearch",
    "yard_tree_view::SelectAllTreeNodes",
    "yard_tree_view::MoveTreeCursor",
    // yard_context_menu
    "yard_context_menu::MenuUp",
    "yard_context_menu::MenuDown",
    "yard_context_menu::MenuHome",
    "yard_context_menu::MenuEnd",
    "yard_context_menu::MenuRun",
    "yard_context_menu::MenuRight",
    "yard_context_menu::MenuLeft",
    "yard_context_menu::MenuEscape",
    "yard_context_menu::MenuTab",
    "yard_context_menu::OpenContextMenu",
    "yard_context_menu::OpenMenuButton",
    "yard_context_menu::AccessibleContextMenu",
    // yard_ui
    "yard_ui::DismissDropdownOnTab",
    "yard_ui::DismissOpeningDropdown",
    "yard_ui::DismissSearchableDropdownTab",
    "yard_ui::DismissSearchableDropdownShiftTab",
    "yard_ui::ToolbarArrowScope",
    "yard_ui::RowControlScope",
    // yard_data_table (keeps SelectAllTableRows, CopyTableRows)
    "yard_data_table::SelectTableRow",
    "yard_data_table::ActivateTableCell",
    "yard_data_table::MoveTableCursor",
    // menu
    "menu::Cancel",
    "menu::Confirm",
    "menu::Restart",
    "menu::SecondaryConfirm",
    "menu::SelectChild",
    "menu::SelectFirst",
    "menu::SelectLast",
    "menu::SelectNext",
    "menu::SelectParent",
    "menu::SelectPrevious",
    // text_completion
    "text_completion::Previous",
    "text_completion::Next",
    "text_completion::Accept",
    "text_completion::Complete",
    "text_completion::Close",
    // number_field
    "number_field::NumberIncrease",
    "number_field::NumberDecrease",
    "number_field::NumberLargeIncrease",
    "number_field::NumberLargeDecrease",
    // yard_virtual_list
    "yard_virtual_list::MoveUp",
    "yard_virtual_list::MoveDown",
    "yard_virtual_list::PageUp",
    "yard_virtual_list::PageDown",
    "yard_virtual_list::MoveFirst",
    "yard_virtual_list::MoveLast",
    "yard_virtual_list::Activate",
    "yard_virtual_list::ControlNext",
    "yard_virtual_list::ControlPrevious",
    "yard_virtual_list::ControlEscape",
    // yard_date_picker
    "yard_date_picker::PickerKey",
];

pub(crate) fn hide_defaults(cx: &mut App) {
    cx.default_global::<HiddenActions>()
        .0
        .extend(DEFAULT_HIDDEN_ACTIONS.iter().copied());
}

fn to_snake_case(name: &str) -> String {
    let mut snake = String::with_capacity(name.len() + 4);
    let mut chars = name.chars().peekable();
    let mut prev_lower = false;
    while let Some(ch) = chars.next() {
        if ch.is_uppercase()
            && !snake.is_empty()
            && (prev_lower || chars.peek().is_some_and(|next| next.is_lowercase()))
        {
            snake.push('_');
        }
        snake.extend(ch.to_lowercase());
        prev_lower = ch.is_lowercase();
    }
    snake
}

/// Looks up `namespace::Action` under `<namespace>.action.<snake>`, then `yard_shell.action.<snake>` for `yard` or `yard_ui.action.<namespace>.<snake>`.
pub fn action_label(cx: &App, name: &str) -> Option<SharedString> {
    let (namespace, action) = name.rsplit_once("::")?;
    if namespace.is_empty() || action.is_empty() {
        return None;
    }
    let snake = to_snake_case(action);
    if let Some(label) = yard_i18n::try_t(cx, &format!("{namespace}.action.{snake}")) {
        return Some(label);
    }
    let fallback = if namespace == "yard" {
        format!("yard_shell.action.{snake}")
    } else {
        format!("yard_ui.action.{namespace}.{snake}")
    };
    yard_i18n::try_t(cx, &fallback)
}

/// Hides an action from the command palette by its `Action::name_for_type` name.
pub fn hide_action<A: Action>(cx: &mut App) {
    cx.default_global::<HiddenActions>()
        .0
        .insert(A::name_for_type());
}

/// Reports whether an action name is hidden from the command palette.
pub fn is_action_hidden(cx: &App, name: &str) -> bool {
    cx.try_global::<HiddenActions>()
        .is_some_and(|hidden| hidden.0.contains(name))
}
