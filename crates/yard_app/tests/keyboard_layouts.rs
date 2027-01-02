#[allow(dead_code)]
#[path = "support/keyboard_layouts.rs"]
mod support;

use gpui::{
    App, Context, FocusHandle, InteractiveElement, IntoElement, KeyBinding,
    KeyBindingContextPredicate, Render, TestAppContext, Window,
};
use std::{fs, rc::Rc, time::Duration};
use support::{
    Binding, First, Late, Survivor, TestPaths, assert_menu_installed, bindings, first, second,
    start,
};
use yard_keymap::{BindingSource, BindingSpec, binding_specs, rebuild_bindings, register_bindings};
use yard_shell::{Extension, ToggleZoom};

type Key = (&'static str, &'static str, Option<&'static str>);
type Spec = (
    &'static str,
    String,
    Option<&'static str>,
    Source<'static>,
    bool,
);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source<'a> {
    Shell,
    Ui,
    Extension(&'a str),
    User,
}

fn shell_keys() -> Vec<Key> {
    #[cfg(target_os = "macos")]
    let layout = [
        ("shift-escape", "ToggleZoom"),
        ("cmd-}", "SelectNextTab"),
        ("alt-cmd-right", "SelectNextTab"),
        ("cmd-{", "SelectPreviousTab"),
        ("alt-cmd-left", "SelectPreviousTab"),
        ("cmd-k cmd-left", "FocusLeft"),
        ("cmd-k cmd-right", "FocusRight"),
        ("cmd-k cmd-up", "FocusUp"),
        ("cmd-k cmd-down", "FocusDown"),
        ("cmd-k left", "SplitLeft"),
        ("cmd-k right", "SplitRight"),
        ("cmd-k up", "SplitUp"),
        ("cmd-k down", "SplitDown"),
        ("cmd-k shift-left", "MoveTabLeft"),
        ("cmd-k shift-right", "MoveTabRight"),
        ("cmd-k shift-up", "MoveTabUp"),
        ("cmd-k shift-down", "MoveTabDown"),
    ];
    #[cfg(not(target_os = "macos"))]
    let layout = [
        ("shift-escape", "ToggleZoom"),
        ("ctrl-pagedown", "SelectNextTab"),
        ("ctrl-pageup", "SelectPreviousTab"),
        ("ctrl-k ctrl-left", "FocusLeft"),
        ("ctrl-k ctrl-right", "FocusRight"),
        ("ctrl-k ctrl-up", "FocusUp"),
        ("ctrl-k ctrl-down", "FocusDown"),
        ("ctrl-k left", "SplitLeft"),
        ("ctrl-k right", "SplitRight"),
        ("ctrl-k up", "SplitUp"),
        ("ctrl-k down", "SplitDown"),
        ("ctrl-k shift-left", "MoveTabLeft"),
        ("ctrl-k shift-right", "MoveTabRight"),
        ("ctrl-k shift-up", "MoveTabUp"),
        ("ctrl-k shift-down", "MoveTabDown"),
    ];
    let pane_sizes = [
        ("ctrl-alt-=", "GrowPaneWidth"),
        ("ctrl-alt--", "ShrinkPaneWidth"),
        ("ctrl-alt-+", "GrowPaneHeight"),
        ("ctrl-alt-_", "ShrinkPaneHeight"),
        ("ctrl-alt-0", "ResetPaneSizes"),
    ];

    let mut keys: Vec<_> = layout
        .into_iter()
        .chain(pane_sizes)
        .map(|(key, action)| (key, action, Some("Shell")))
        .collect();
    #[cfg(target_os = "macos")]
    keys.extend([
        ("cmd-=", "IncreaseInterfaceSize", Some("Shell")),
        ("cmd-+", "IncreaseInterfaceSize", Some("Shell")),
        ("cmd--", "DecreaseInterfaceSize", Some("Shell")),
        ("cmd-0", "ResetInterfaceSize", Some("Shell")),
    ]);
    #[cfg(not(target_os = "macos"))]
    keys.extend([
        ("ctrl-=", "IncreaseInterfaceSize", Some("Shell")),
        ("ctrl-+", "IncreaseInterfaceSize", Some("Shell")),
        ("ctrl--", "DecreaseInterfaceSize", Some("Shell")),
        ("ctrl-0", "ResetInterfaceSize", Some("Shell")),
    ]);
    keys.extend([
        ("tab", "FocusNext", Some("Shell")),
        ("shift-tab", "FocusPrevious", Some("Shell")),
        ("escape", "Dismiss", Some("ModalLayer")),
    ]);
    #[cfg(target_os = "macos")]
    keys.extend([
        ("cmd-q", "Quit", None),
        ("cmd-shift-n", "NewWindow", Some("Shell")),
        ("cmd-shift-w", "CloseWindow", Some("Shell")),
        ("cmd-m", "Minimize", Some("Shell")),
        ("cmd-h", "HideApp", None),
        ("alt-cmd-h", "HideOthers", None),
        ("ctrl-cmd-f", "ToggleFullScreen", Some("Shell")),
    ]);
    #[cfg(not(target_os = "macos"))]
    keys.extend([
        ("ctrl-q", "Quit", None),
        ("ctrl-shift-n", "NewWindow", Some("Shell")),
        ("ctrl-shift-w", "CloseWindow", Some("Shell")),
        ("f11", "ToggleFullScreen", Some("Shell")),
    ]);
    #[cfg(target_os = "macos")]
    keys.extend([
        ("cmd-z", "Undo", Some("Shell")),
        ("cmd-shift-z", "Redo", Some("Shell")),
    ]);
    #[cfg(not(target_os = "macos"))]
    keys.extend([
        ("ctrl-z", "Undo", Some("Shell")),
        ("ctrl-y", "Redo", Some("Shell")),
        ("ctrl-shift-z", "Redo", Some("Shell")),
    ]);
    // The page navigation keys belong to the shell alongside its layout keys.
    keys.extend([
        ("ctrl-tab", "SelectNextPage", Some("Shell")),
        ("ctrl-shift-tab", "SelectPreviousPage", Some("Shell")),
        (
            if cfg!(target_os = "macos") {
                "cmd-w"
            } else {
                "ctrl-w"
            },
            "CloseTab",
            Some("Shell"),
        ),
        (
            if cfg!(target_os = "macos") {
                "cmd-shift-t"
            } else {
                "ctrl-shift-t"
            },
            "ReopenClosedTab",
            Some("Shell"),
        ),
    ]);
    keys.extend([
        ("f6", "FocusNextRegion", None),
        ("shift-f6", "FocusPreviousRegion", None),
        (
            if cfg!(target_os = "macos") {
                "cmd-b"
            } else {
                "ctrl-b"
            },
            "ToggleLeftSideBar",
            None,
        ),
        (
            if cfg!(target_os = "macos") {
                "cmd-alt-b"
            } else {
                "ctrl-alt-b"
            },
            "ToggleRightSideBar",
            None,
        ),
        ("escape", "CloseItemPopup", Some("ItemPopup")),
    ]);
    keys
}

fn text_input_keys() -> Vec<(&'static str, &'static str)> {
    let mut keys = vec![
        ("shift-backspace", "Backspace"),
        ("backspace", "Backspace"),
        ("delete", "Delete"),
        ("left", "Left"),
        ("right", "Right"),
        ("home", "LineStart"),
        ("end", "LineEnd"),
        ("shift-left", "SelectLeft"),
        ("shift-right", "SelectRight"),
        ("shift-home", "SelectLineStart"),
        ("shift-end", "SelectLineEnd"),
        ("enter", "Enter"),
    ];
    #[cfg(target_os = "macos")]
    keys.extend([
        ("alt-backspace", "DeleteWordBackward"),
        ("alt-delete", "DeleteWordForward"),
        ("cmd-backspace", "DeleteToLineStart"),
        ("cmd-delete", "DeleteToLineEnd"),
        ("ctrl-k", "DeleteToLineEnd"),
        ("ctrl-h", "Backspace"),
        ("ctrl-d", "Delete"),
        ("ctrl-b", "Left"),
        ("ctrl-f", "Right"),
        ("alt-left", "WordLeft"),
        ("alt-right", "WordRight"),
        ("cmd-left", "LineStart"),
        ("cmd-right", "LineEnd"),
        ("ctrl-a", "LineStart"),
        ("ctrl-e", "LineEnd"),
        ("ctrl-shift-b", "SelectLeft"),
        ("ctrl-shift-f", "SelectRight"),
        ("alt-shift-left", "SelectWordLeft"),
        ("alt-shift-right", "SelectWordRight"),
        ("cmd-shift-left", "SelectLineStart"),
        ("cmd-shift-right", "SelectLineEnd"),
        ("ctrl-shift-a", "SelectLineStart"),
        ("ctrl-shift-e", "SelectLineEnd"),
        ("cmd-a", "SelectAll"),
        ("cmd-c", "Copy"),
        ("cmd-x", "Cut"),
        ("cmd-v", "Paste"),
        ("cmd-z", "Undo"),
        ("cmd-shift-z", "Redo"),
    ]);
    #[cfg(not(target_os = "macos"))]
    keys.extend([
        ("ctrl-backspace", "DeleteWordBackward"),
        ("ctrl-delete", "DeleteWordForward"),
        ("ctrl-left", "WordLeft"),
        ("ctrl-right", "WordRight"),
        ("ctrl-shift-left", "SelectWordLeft"),
        ("ctrl-shift-right", "SelectWordRight"),
        ("ctrl-a", "SelectAll"),
        ("ctrl-insert", "Copy"),
        ("shift-delete", "Cut"),
        ("shift-insert", "Paste"),
        ("ctrl-c", "Copy"),
        ("ctrl-x", "Cut"),
        ("ctrl-v", "Paste"),
        ("ctrl-z", "Undo"),
        ("ctrl-shift-z", "Redo"),
        ("ctrl-y", "Redo"),
    ]);
    keys
}

fn text_area_keys() -> Vec<(&'static str, &'static str)> {
    let mut keys = vec![
        ("enter", "Newline"),
        ("shift-enter", "Newline"),
        ("left", "Left"),
        ("right", "Right"),
        ("shift-left", "SelectLeft"),
        ("shift-right", "SelectRight"),
        ("up", "Up"),
        ("down", "Down"),
        ("shift-up", "SelectUp"),
        ("shift-down", "SelectDown"),
        ("pageup", "PageUp"),
        ("pagedown", "PageDown"),
        ("shift-pageup", "SelectPageUp"),
        ("shift-pagedown", "SelectPageDown"),
        ("shift-backspace", "Backspace"),
        ("backspace", "Backspace"),
        ("delete", "Delete"),
    ];
    #[cfg(target_os = "macos")]
    keys.extend([
        ("cmd-enter", "Confirm"),
        ("ctrl-b", "Left"),
        ("ctrl-f", "Right"),
        ("ctrl-shift-b", "SelectLeft"),
        ("ctrl-shift-f", "SelectRight"),
        ("ctrl-p", "Up"),
        ("ctrl-n", "Down"),
        ("ctrl-shift-p", "SelectUp"),
        ("ctrl-shift-n", "SelectDown"),
        ("alt-left", "WordLeft"),
        ("alt-right", "WordRight"),
        ("alt-shift-left", "SelectWordLeft"),
        ("alt-shift-right", "SelectWordRight"),
        ("cmd-left", "RowStart"),
        ("cmd-right", "RowEnd"),
        ("ctrl-a", "RowStart"),
        ("ctrl-e", "RowEnd"),
        ("cmd-shift-left", "SelectRowStart"),
        ("cmd-shift-right", "SelectRowEnd"),
        ("ctrl-shift-a", "SelectRowStart"),
        ("ctrl-shift-e", "SelectRowEnd"),
        ("cmd-up", "TextStart"),
        ("cmd-down", "TextEnd"),
        ("cmd-shift-up", "SelectTextStart"),
        ("cmd-shift-down", "SelectTextEnd"),
        ("home", "ScrollToStart"),
        ("end", "ScrollToEnd"),
        ("alt-backspace", "DeleteWordBackward"),
        ("alt-delete", "DeleteWordForward"),
        ("cmd-backspace", "DeleteToLineStart"),
        ("cmd-delete", "DeleteToLineEnd"),
        ("ctrl-k", "DeleteToLineEnd"),
        ("ctrl-h", "Backspace"),
        ("ctrl-d", "Delete"),
        ("cmd-a", "SelectAll"),
        ("cmd-c", "Copy"),
        ("cmd-x", "Cut"),
        ("cmd-v", "Paste"),
        ("cmd-z", "Undo"),
        ("cmd-shift-z", "Redo"),
    ]);
    #[cfg(not(target_os = "macos"))]
    keys.extend([
        ("ctrl-enter", "Confirm"),
        ("ctrl-left", "WordLeft"),
        ("ctrl-right", "WordRight"),
        ("ctrl-shift-left", "SelectWordLeft"),
        ("ctrl-shift-right", "SelectWordRight"),
        ("home", "RowStart"),
        ("end", "RowEnd"),
        ("shift-home", "SelectRowStart"),
        ("shift-end", "SelectRowEnd"),
        ("ctrl-home", "TextStart"),
        ("ctrl-end", "TextEnd"),
        ("ctrl-shift-home", "SelectTextStart"),
        ("ctrl-shift-end", "SelectTextEnd"),
        ("ctrl-backspace", "DeleteWordBackward"),
        ("ctrl-delete", "DeleteWordForward"),
        ("ctrl-a", "SelectAll"),
        ("ctrl-insert", "Copy"),
        ("shift-delete", "Cut"),
        ("shift-insert", "Paste"),
        ("ctrl-c", "Copy"),
        ("ctrl-x", "Cut"),
        ("ctrl-v", "Paste"),
        ("ctrl-z", "Undo"),
        ("ctrl-y", "Redo"),
        ("ctrl-shift-z", "Redo"),
    ]);
    keys
}

fn rich_text_selection_keys() -> Vec<(&'static str, &'static str)> {
    let mut keys = vec![
        ("shift-left", "SelectLeft"),
        ("shift-right", "SelectRight"),
        ("shift-up", "SelectUp"),
        ("shift-down", "SelectDown"),
    ];
    #[cfg(target_os = "macos")]
    keys.extend([
        ("alt-shift-left", "SelectWordLeft"),
        ("alt-shift-right", "SelectWordRight"),
        ("cmd-shift-left", "SelectRowStart"),
        ("cmd-shift-right", "SelectRowEnd"),
        ("ctrl-shift-a", "SelectRowStart"),
        ("ctrl-shift-e", "SelectRowEnd"),
        ("cmd-shift-up", "SelectTextStart"),
        ("cmd-shift-down", "SelectTextEnd"),
        ("cmd-a", "SelectAll"),
        ("cmd-c", "Copy"),
    ]);
    #[cfg(not(target_os = "macos"))]
    keys.extend([
        ("ctrl-shift-left", "SelectWordLeft"),
        ("ctrl-shift-right", "SelectWordRight"),
        ("shift-home", "SelectRowStart"),
        ("shift-end", "SelectRowEnd"),
        ("ctrl-shift-home", "SelectTextStart"),
        ("ctrl-shift-end", "SelectTextEnd"),
        ("ctrl-a", "SelectAll"),
        ("ctrl-c", "Copy"),
    ]);
    keys
}

fn virtual_list_keys() -> Vec<(&'static str, &'static str)> {
    let mut keys = vec![
        ("tab", "ControlNext"),
        ("shift-tab", "ControlPrevious"),
        ("escape", "ControlEscape"),
        ("up", "MoveUp"),
        ("down", "MoveDown"),
        ("pageup", "PageUp"),
        ("pagedown", "PageDown"),
        ("home", "MoveFirst"),
        ("end", "MoveLast"),
        ("ctrl-home", "MoveFirst"),
        ("ctrl-end", "MoveLast"),
    ];
    #[cfg(target_os = "macos")]
    keys.extend([("cmd-up", "MoveFirst"), ("cmd-down", "MoveLast")]);
    keys.extend([("enter", "Activate"), ("space", "Activate")]);
    keys
}

fn tree_view_keys() -> Vec<(&'static str, &'static str)> {
    let mut keys = vec![
        ("up", "MoveTreeCursor"),
        ("down", "MoveTreeCursor"),
        ("shift-up", "MoveTreeCursor"),
        ("shift-down", "MoveTreeCursor"),
        ("left", "MoveTreeCursor"),
        ("right", "MoveTreeCursor"),
        ("pageup", "MoveTreeCursor"),
        ("pagedown", "MoveTreeCursor"),
        ("shift-pageup", "MoveTreeCursor"),
        ("shift-pagedown", "MoveTreeCursor"),
        ("home", "MoveTreeCursor"),
        ("end", "MoveTreeCursor"),
        ("shift-home", "MoveTreeCursor"),
        ("shift-end", "MoveTreeCursor"),
        ("ctrl-home", "MoveTreeCursor"),
        ("ctrl-end", "MoveTreeCursor"),
    ];
    #[cfg(target_os = "macos")]
    keys.extend([("cmd-up", "MoveTreeCursor"), ("cmd-down", "MoveTreeCursor")]);
    keys.extend([
        ("enter", "ActivateTreeNode"),
        ("space", "SelectTreeNode"),
        ("escape", "ResetTreeSearch"),
        (
            if cfg!(target_os = "macos") {
                "cmd-a"
            } else {
                "ctrl-a"
            },
            "SelectAllTreeNodes",
        ),
    ]);
    keys
}

fn expected_specs() -> Vec<Spec> {
    use Source::{Extension, Shell, Ui, User};

    let mut specs = Vec::new();
    let mut extend = |keys: &[Key], namespace, source| {
        specs.extend(keys.iter().map(|&(key, action, context)| {
            let namespace = if matches!(action, "Undo" | "Redo") {
                "yard"
            } else {
                namespace
            };
            (key, format!("{namespace}::{action}"), context, source, true)
        }));
    };

    extend(&shell_keys(), "yard", Shell);
    extend(
        &[
            ("escape", "Cancel", Some("menu")),
            ("down", "SelectNext", Some("menu")),
            ("up", "SelectPrevious", Some("menu")),
            ("enter", "Confirm", Some("menu")),
            ("space", "Confirm", Some("menu")),
            ("home", "SelectFirst", Some("menu")),
            ("end", "SelectLast", Some("menu")),
        ],
        "menu",
        Ui,
    );
    extend(
        &[
            ("up", "MenuUp", Some("Menu")),
            ("down", "MenuDown", Some("Menu")),
            ("home", "MenuHome", Some("Menu")),
            ("end", "MenuEnd", Some("Menu")),
            ("enter", "MenuRun", Some("Menu")),
            ("space", "MenuRun", Some("Menu")),
            ("right", "MenuRight", Some("Menu")),
            ("left", "MenuLeft", Some("Menu")),
            ("escape", "MenuEscape", Some("YardOverlay")),
            ("tab", "MenuTab", Some("Menu")),
            ("shift-tab", "MenuTab", Some("Menu")),
            ("enter", "OpenMenuButton", Some("YardMenuButton")),
            ("space", "OpenMenuButton", Some("YardMenuButton")),
            ("down", "OpenMenuButton", Some("YardMenuButton")),
            ("shift-f10", "OpenContextMenu", None),
        ],
        "yard_context_menu",
        Ui,
    );
    #[cfg(not(target_os = "macos"))]
    extend(
        &[("menu", "OpenContextMenu", None)],
        "yard_context_menu",
        Ui,
    );
    extend(
        &[
            ("tab", "DismissDropdownOnTab", Some("Dropdown")),
            ("shift-tab", "DismissDropdownOnTab", Some("Dropdown")),
            ("escape", "DismissOpeningDropdown", Some("Dropdown")),
            (
                "tab",
                "DismissSearchableDropdownTab",
                Some("SearchableDropdown"),
            ),
            (
                "shift-tab",
                "DismissSearchableDropdownShiftTab",
                Some("SearchableDropdown"),
            ),
        ],
        "yard_ui",
        Ui,
    );
    let mut table_keys = vec![
        ("up", "MoveTableCursor"),
        ("down", "MoveTableCursor"),
        ("left", "MoveTableCursor"),
        ("right", "MoveTableCursor"),
        ("shift-up", "MoveTableCursor"),
        ("shift-down", "MoveTableCursor"),
        ("shift-left", "MoveTableCursor"),
        ("shift-right", "MoveTableCursor"),
        ("pageup", "MoveTableCursor"),
        ("pagedown", "MoveTableCursor"),
        ("home", "MoveTableCursor"),
        ("end", "MoveTableCursor"),
        ("ctrl-home", "MoveTableCursor"),
        ("ctrl-end", "MoveTableCursor"),
    ];
    #[cfg(target_os = "macos")]
    table_keys.extend([
        ("cmd-up", "MoveTableCursor"),
        ("cmd-down", "MoveTableCursor"),
    ]);
    table_keys.extend([
        ("space", "SelectTableRow"),
        ("enter", "ActivateTableCell"),
        (
            if cfg!(target_os = "macos") {
                "cmd-a"
            } else {
                "ctrl-a"
            },
            "SelectAllTableRows",
        ),
        (
            if cfg!(target_os = "macos") {
                "cmd-c"
            } else {
                "ctrl-c"
            },
            "CopyTableRows",
        ),
    ]);
    extend(
        &table_keys
            .into_iter()
            .map(|(key, action)| (key, action, Some("YardDataTable")))
            .collect::<Vec<_>>(),
        "yard_data_table",
        Ui,
    );
    extend(
        &[("escape", "ClearSelection", Some("RichText"))],
        "rich_text",
        Ui,
    );
    extend(
        &rich_text_selection_keys()
            .into_iter()
            .map(|(keys, action)| (keys, action, Some("RichText")))
            .collect::<Vec<_>>(),
        "text_area",
        Ui,
    );
    extend(
        &virtual_list_keys()
            .into_iter()
            .map(|(keys, action)| (keys, action, Some("YardVirtualList")))
            .collect::<Vec<_>>(),
        "yard_virtual_list",
        Ui,
    );
    extend(
        &tree_view_keys()
            .into_iter()
            .map(|(keys, action)| (keys, action, Some("YardTreeView")))
            .collect::<Vec<_>>(),
        "yard_tree_view",
        Ui,
    );
    extend(
        &[
            ("up", "SelectPrevious", Some("YardPicker")),
            ("down", "SelectNext", Some("YardPicker")),
            ("ctrl-p", "SelectPrevious", Some("YardPicker")),
            ("ctrl-n", "SelectNext", Some("YardPicker")),
            ("pageup", "PageUp", Some("YardPicker")),
            ("pagedown", "PageDown", Some("YardPicker")),
        ],
        "yard_picker",
        Ui,
    );
    for (context, keys) in [
        (
            "YardDateSegments",
            &["left", "right", "up", "down", "enter", "escape"][..],
        ),
        (
            "YardTimeSegments",
            &["left", "right", "up", "down", "enter", "escape"][..],
        ),
        ("YardDateTrigger", &["enter", "space", "down"][..]),
        (
            "YardDateCalendar",
            &[
                "left",
                "right",
                "up",
                "down",
                "home",
                "end",
                "pageup",
                "pagedown",
                "shift-pageup",
                "shift-pagedown",
                "enter",
                "space",
                "escape",
                "tab",
                "shift-tab",
            ][..],
        ),
    ] {
        for &key in keys {
            extend(&[(key, "PickerKey", Some(context))], "yard_date_picker", Ui);
        }
    }
    extend(
        &[
            ("up", "Previous", Some("TextCompletion")),
            ("down", "Next", Some("TextCompletion")),
            ("enter", "Accept", Some("TextCompletion")),
            ("tab", "Complete", Some("TextCompletion")),
            ("escape", "Close", Some("TextCompletion")),
            #[cfg(target_os = "macos")]
            ("ctrl-p", "Previous", Some("TextCompletion")),
            #[cfg(target_os = "macos")]
            ("ctrl-n", "Next", Some("TextCompletion")),
            ("escape", "Close", Some("TextCompletionPending")),
        ],
        "text_completion",
        Ui,
    );
    extend(
        &text_input_keys()
            .into_iter()
            .map(|(keys, action)| {
                let context = if matches!(action, "Undo" | "Redo") {
                    "TextInput && !Shell"
                } else {
                    "TextInput"
                };
                (keys, action, Some(context))
            })
            .collect::<Vec<_>>(),
        "text_input",
        Ui,
    );
    extend(
        &text_area_keys()
            .into_iter()
            .map(|(keys, action)| {
                let context = if matches!(action, "Undo" | "Redo") {
                    "TextArea && !Shell"
                } else {
                    "TextArea"
                };
                (keys, action, Some(context))
            })
            .collect::<Vec<_>>(),
        "text_area",
        Ui,
    );
    extend(
        &[
            ("up", "NumberIncrease", Some("NumberField")),
            ("down", "NumberDecrease", Some("NumberField")),
            ("pageup", "NumberLargeIncrease", Some("NumberField")),
            ("pagedown", "NumberLargeDecrease", Some("NumberField")),
        ],
        "number_field",
        Ui,
    );
    extend(
        &[("ctrl-alt-i", "First", Some("Shell"))],
        "layout_probe",
        Extension("layout_probe"),
    );
    extend(
        &[("ctrl-alt-j", "Second", Some("Shell"))],
        "layout_other",
        Extension("layout_other"),
    );
    specs.extend([
        (
            "ctrl-alt-i",
            "layout_other::Second".into(),
            Some("Shell"),
            User,
            false,
        ),
        ("ctrl-alt-j", "layout_probe::First".into(), None, User, true),
    ]);
    specs
}

fn assert_specs_and_bindings(cx: &App) -> Vec<Binding> {
    let specs = binding_specs(cx);
    let expected = expected_specs();
    let live = bindings(cx);
    assert_eq!(specs.len(), expected.len(), "kept binding count");
    assert_eq!(live.len(), expected.len(), "installed binding count");

    for (index, ((spec, live), (keys, action, context, source, use_equivalents))) in
        specs.iter().zip(&live).zip(expected).enumerate()
    {
        assert_eq!(spec.keystrokes, keys, "spec {index} raw keys");
        assert_eq!(spec.action_name, action.as_str(), "spec {index} action");
        let raw_context = spec.context.as_ref().map(|context| context.to_string());
        assert_eq!(raw_context.as_deref(), context, "spec {index} context");
        let actual_source = match &spec.source {
            BindingSource::Shell => Source::Shell,
            BindingSource::Ui => Source::Ui,
            BindingSource::Extension(name) => Source::Extension(name.as_ref()),
            BindingSource::User => Source::User,
        };
        assert_eq!(actual_source, source, "spec {index} source");
        assert_eq!(
            spec.use_key_equivalents, use_equivalents,
            "spec {index} mapping policy"
        );

        let data = if action == "yard_data_table::MoveTableCursor" {
            let (movement, extend) = match keys {
                "up" => ("up", false),
                "down" => ("down", false),
                "left" | "shift-left" => ("left", false),
                "right" | "shift-right" => ("right", false),
                "shift-up" => ("up", true),
                "shift-down" => ("down", true),
                "pageup" => ("page_up", false),
                "pagedown" => ("page_down", false),
                "home" => ("row_start", false),
                "end" => ("row_end", false),
                "ctrl-home" | "cmd-up" => ("first_cell", false),
                "ctrl-end" | "cmd-down" => ("last_cell", false),
                _ => panic!("unexpected table cursor binding {keys}"),
            };
            Some(serde_json::json!({ "movement": movement, "extend": extend }))
        } else if action == "yard_tree_view::MoveTreeCursor" {
            let (key, extend) = keys
                .strip_prefix("shift-")
                .map_or((keys, false), |key| (key, true));
            let movement = match key {
                "up" | "down" | "left" | "right" => key,
                "pageup" => "page_up",
                "pagedown" => "page_down",
                "home" | "ctrl-home" | "cmd-up" => "first",
                "end" | "ctrl-end" | "cmd-down" => "last",
                _ => panic!("unexpected tree cursor binding {key}"),
            };
            Some(serde_json::json!({ "movement": movement, "extend": extend }))
        } else {
            None
        };
        let expected_action = if action == "yard_date_picker::PickerKey" {
            // PickerKey is internal and cannot be constructed through the action registry.
            spec.action.boxed_clone()
        } else {
            let expected_action = cx.build_action(&action, data).unwrap();
            assert!(
                spec.action.partial_eq(expected_action.as_ref()),
                "spec {index} action payload for {keys}"
            );
            expected_action
        };
        let parsed = KeyBinding::load(
            keys,
            expected_action,
            context.map(|text| Rc::new(KeyBindingContextPredicate::parse(text).unwrap())),
            use_equivalents,
            None,
            cx,
        )
        .unwrap();
        assert_eq!(live.keys, parsed.keystrokes(), "binding {index} keys");
        assert_eq!(live.action, action, "binding {index} action");
        assert_eq!(live.context.as_deref(), context, "binding {index} context");
    }
    live
}

#[gpui::test]
fn startup_and_rebuild_keep_every_binding_in_precedence_order(cx: &mut TestAppContext) {
    let test = TestPaths::with_keymap(
        r#"[
            {"context":"Shell","bindings":{"ctrl-alt-i":"layout_other::Second"}},
            {"use_key_equivalents":true,"bindings":{"ctrl-alt-j":"layout_probe::First"}}
        ]"#,
    );

    cx.update(|cx| {
        start(
            cx,
            &test.paths,
            &[("layout_probe", first), ("layout_other", second)],
        );
        assert_menu_installed(cx);
        let initial = assert_specs_and_bindings(cx);
        let version = cx.key_bindings().borrow().version();

        rebuild_bindings(cx);

        assert!(cx.key_bindings().borrow().version() != version);
        assert_eq!(assert_specs_and_bindings(cx), initial);
    });
}

struct ActionProbe {
    focus: FocusHandle,
    handled: Rc<std::cell::RefCell<Vec<&'static str>>>,
}

impl Render for ActionProbe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let shell = self.handled.clone();
        let extension = self.handled.clone();
        let user = self.handled.clone();
        let foreign = self.handled.clone();
        gpui::div()
            .key_context("Shell")
            .track_focus(&self.focus)
            .on_action(move |_: &ToggleZoom, _, _| shell.borrow_mut().push("shell"))
            .on_action(move |_: &First, _, _| extension.borrow_mut().push("extension"))
            .on_action(move |_: &Survivor, _, _| user.borrow_mut().push("user"))
            .on_action(move |_: &Late, _, _| foreign.borrow_mut().push("foreign"))
    }
}

fn last_action(cx: &mut TestAppContext, keys: &str) -> Vec<&'static str> {
    let (probe, visual) = cx.add_window_view(|_, cx| ActionProbe {
        focus: cx.focus_handle(),
        handled: Rc::default(),
    });
    visual.update(|window, cx| {
        window.activate_window();
        window.focus(&probe.read(cx).focus.clone(), cx);
        window.draw(cx).clear(cx);
    });
    visual.simulate_keystrokes(keys);
    visual.update(|_, cx| probe.read(cx).handled.borrow().clone())
}

#[gpui::test]
fn an_extension_wins_even_when_registered_before_shell_in_a_batch(cx: &mut TestAppContext) {
    cx.update(|cx| {
        register_bindings(
            cx,
            vec![
                BindingSpec::new(
                    "shift-escape",
                    Box::new(First),
                    Some("Shell"),
                    BindingSource::Extension("layout_probe".into()),
                ),
                BindingSpec::new(
                    "shift-escape",
                    Box::new(ToggleZoom),
                    Some("Shell"),
                    BindingSource::Shell,
                ),
            ],
        );
    });
    assert_eq!(last_action(cx, "shift-escape"), ["extension"]);
}

#[gpui::test]
fn a_user_binding_wins_over_extension_and_shell_at_equal_depth(cx: &mut TestAppContext) {
    fn override_zoom(cx: &mut App, extension: &Extension) {
        register_bindings(
            cx,
            vec![BindingSpec::new(
                "ctrl-alt-f12",
                Box::new(ToggleZoom),
                Some("Shell"),
                BindingSource::Shell,
            )],
        );
        extension.bind_keys(
            cx,
            &[
                ("shift-escape", Box::new(First), "Shell"),
                ("ctrl-alt-f12", Box::new(First), "Shell"),
            ],
        );
    }
    let test = TestPaths::with_keymap(
        r#"[{"context":"Shell","bindings":{"shift-escape":"layout_probe::Survivor"}}]"#,
    );
    cx.update(|cx| start(cx, &test.paths, &[("layout_probe", override_zoom)]));
    // The first key has all three sources. The second has only the extension
    // and shell, at the same context depth.
    assert_eq!(
        last_action(cx, "shift-escape ctrl-alt-f12"),
        ["user", "extension"]
    );
}

fn with_foreign_binding(cx: &mut TestAppContext) -> TestPaths {
    let test = TestPaths::with_keymap(r#"[{"bindings":{"ctrl-alt-k":"layout_probe::First"}}]"#);
    cx.update(|cx| {
        start(cx, &test.paths, &[("layout_probe", first)]);
        cx.bind_keys([KeyBinding::new("ctrl-alt-k", Late, Some("Shell"))]);
    });
    cx.run_until_parked();
    test
}

fn assert_foreign_before_user(cx: &App, user_key: &str) {
    let all = bindings(cx);
    let foreign: Vec<_> = all
        .iter()
        .enumerate()
        .filter(|(_, binding)| binding.action == "layout_late::Late")
        .collect();
    assert_eq!(foreign.len(), 1, "foreign binding count");
    let (foreign_index, binding) = foreign[0];
    let original = KeyBinding::new("ctrl-alt-k", Late, Some("Shell"));
    assert_eq!(binding.keys, original.keystrokes());
    assert_eq!(binding.context.as_deref(), Some("Shell"));
    assert_eq!(
        foreign_index + 2,
        all.len(),
        "foreign binding directly precedes the user keymap"
    );
    assert_eq!(all[foreign_index + 1].action, "layout_probe::First");
    assert_eq!(all[foreign_index + 1].keys[0].key(), user_key);
}

#[gpui::test]
fn a_reload_keeps_foreign_bindings_before_the_user_keymap(cx: &mut TestAppContext) {
    let test = with_foreign_binding(cx);
    fs::write(
        test.paths.keymap_file(),
        r#"[{"bindings":{"ctrl-alt-o":"layout_probe::First"}}]"#,
    )
    .unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    cx.update(|cx| assert_foreign_before_user(cx, "o"));
}

#[gpui::test]
fn a_layout_change_keeps_foreign_bindings_before_the_user_keymap(cx: &mut TestAppContext) {
    let _test = with_foreign_binding(cx);
    cx.update(|cx| {
        support::simulate_layout_change(cx);
        assert_foreign_before_user(cx, "k");
    });
}

#[gpui::test]
fn a_late_extension_keeps_foreign_bindings_before_the_user_keymap(cx: &mut TestAppContext) {
    let _test = with_foreign_binding(cx);
    cx.update(|cx| {
        let extension = Extension::new(cx, "layout_other").unwrap();
        second(cx, &extension);
        assert_foreign_before_user(cx, "k");
        let all = bindings(cx);
        assert_eq!(all[all.len() - 3].action, "layout_other::Second");
    });
}

#[gpui::test]
fn foreign_binding_wins_before_and_after_rebuild_without_a_user_keymap(cx: &mut TestAppContext) {
    fn bind_foreign(cx: &mut App, _: &Extension) {
        cx.bind_keys([KeyBinding::new("ctrl-alt-i", Late, Some("Shell"))]);
    }

    let test = TestPaths::with_keymap("[]");
    fs::remove_file(test.paths.keymap_file()).unwrap();
    cx.update(|cx| {
        start(
            cx,
            &test.paths,
            &[("layout_late", bind_foreign), ("layout_probe", first)],
        );
    });
    let before = last_action(cx, "ctrl-alt-i");
    cx.update(rebuild_bindings);
    let after = last_action(cx, "ctrl-alt-i");

    assert_eq!(
        (before.as_slice(), after.as_slice()),
        (&["foreign"][..], &["foreign"][..]),
        "dispatch after extension registration and after a full rebuild"
    );
}

#[gpui::test]
fn configuring_bars_again_does_not_duplicate_binding_specs(cx: &mut TestAppContext) {
    let test = TestPaths::with_keymap("[]");
    cx.update(|cx| {
        start(cx, &test.paths, &[]);
        yard_shell::configure_bars(cx, yard_app::Bars::default());
        let specs = binding_specs(cx);
        let bar_actions = [
            "yard::FocusNextRegion",
            "yard::FocusPreviousRegion",
            "yard::ToggleLeftSideBar",
            "yard::ToggleRightSideBar",
            "yard::CloseItemPopup",
        ];
        let counts =
            bar_actions.map(|name| specs.iter().filter(|spec| spec.action_name == name).count());
        assert_eq!(counts, [1; 5], "one spec for each bar binding");
    });
}

#[gpui::test]
fn registering_the_same_spec_twice_keeps_one_binding(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let spec = BindingSpec::new(
            "ctrl-alt-i",
            Box::new(First),
            Some("Shell"),
            BindingSource::Extension("layout_probe".into()),
        );
        register_bindings(cx, vec![spec.clone()]);
        register_bindings(cx, vec![spec]);
        assert_eq!(binding_specs(cx).len(), 1);
        assert_eq!(bindings(cx).len(), 1);
    });
}
