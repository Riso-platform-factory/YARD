use gpui::{Action, App, TestAppContext};
use std::sync::Mutex;

yard_log_capture::install_before_main!();

// Serializes every test in this binary so log capture never races with callsites
// reached from another test thread.
static TEST_LOCK: Mutex<()> = Mutex::new(());

fn with_lock<R>(f: impl FnOnce() -> R) -> R {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    f()
}

gpui::actions!(hide_test, [Alpha, Beta]);

fn register_catalog(cx: &mut App, namespace: &str, locale: &str, json: &str) {
    yard_i18n::register(cx, namespace, locale, json).expect("register test catalog");
}

#[gpui::test]
fn action_label_follows_precedence_locale_fallback_and_snake_case(cx: &mut TestAppContext) {
    with_lock(|| {
        cx.update(|cx| {
            yard_settings::init(cx);
            yard_i18n::init(cx);
            yard_i18n::set_system_locale_for_tests(cx, Some("en"));

            register_catalog(
                cx,
                "notes",
                "en",
                r#"{
                    "action.open_http_tab": "Open HTTP Tab",
                    "action.format_html": "Format HTML",
                    "action.html_format": "HTML Format",
                    "action.open_url_in_browser": "Open URL in Browser"
                }"#,
            );
            register_catalog(
                cx,
                "notes",
                "vi",
                r#"{
                    "action.open_http_tab": "Mở thẻ HTTP"
                }"#,
            );
            register_catalog(
                cx,
                "yard_shell",
                "en",
                r#"{
                    "action.focus_next_region": "yard: focus next region"
                }"#,
            );
            register_catalog(
                cx,
                "yard_shell",
                "vi",
                r#"{
                    "action.focus_next_region": "yard: chuyển tiêu điểm sang vùng tiếp theo"
                }"#,
            );
            register_catalog(
                cx,
                "yard_ui",
                "en",
                r#"{
                    "action.notes.open_http_tab": "Fallback HTTP Tab",
                    "action.text_input.delete_word_backward": "text input: delete word backward",
                    "action.open": "Should Not Match Bare Name"
                }"#,
            );
            register_catalog(
                cx,
                "yard_ui",
                "vi",
                r#"{
                    "action.notes.open_http_tab": "Dự phòng HTTP",
                    "action.text_input.delete_word_backward": "ô nhập: xoá từ trước con trỏ"
                }"#,
            );
        });

        cx.read(|cx| {
            // The action's own catalog wins over yard_ui fallback.
            assert_eq!(
                yard_ui::action_label(cx, "notes::OpenHTTPTab").as_deref(),
                Some("Open HTTP Tab")
            );
            // Acronym boundaries convert cleanly to snake_case.
            assert_eq!(
                yard_ui::action_label(cx, "notes::FormatHTML").as_deref(),
                Some("Format HTML")
            );
            assert_eq!(
                yard_ui::action_label(cx, "notes::HTMLFormat").as_deref(),
                Some("HTML Format")
            );
            assert_eq!(
                yard_ui::action_label(cx, "notes::OpenURLInBrowser").as_deref(),
                Some("Open URL in Browser")
            );
            // yard::<Name> resolves to yard_shell.action.<snake>.
            assert_eq!(
                yard_ui::action_label(cx, "yard::FocusNextRegion").as_deref(),
                Some("yard: focus next region")
            );
            // Other namespaces fall back to yard_ui.action.<namespace>.<snake>.
            assert_eq!(
                yard_ui::action_label(cx, "text_input::DeleteWordBackward").as_deref(),
                Some("text input: delete word backward")
            );
            // Missing actions and names without `::` return None.
            assert_eq!(yard_ui::action_label(cx, "notes::Unknown"), None);
            assert_eq!(yard_ui::action_label(cx, "Open"), None);
            assert_eq!(yard_ui::action_label(cx, ""), None);
        });

        // Switch to Vietnamese: translated keys update, missing keys fall back to English.
        cx.update(|cx| yard_i18n::set_system_locale_for_tests(cx, Some("vi")));
        cx.read(|cx| {
            assert_eq!(
                yard_ui::action_label(cx, "notes::OpenHTTPTab").as_deref(),
                Some("Mở thẻ HTTP")
            );
            assert_eq!(
                yard_ui::action_label(cx, "notes::FormatHTML").as_deref(),
                Some("Format HTML")
            );
            assert_eq!(
                yard_ui::action_label(cx, "yard::FocusNextRegion").as_deref(),
                Some("yard: chuyển tiêu điểm sang vùng tiếp theo")
            );
            assert_eq!(
                yard_ui::action_label(cx, "text_input::DeleteWordBackward").as_deref(),
                Some("ô nhập: xoá từ trước con trỏ")
            );
            assert_eq!(yard_ui::action_label(cx, "notes::Unknown"), None);
            assert_eq!(yard_ui::action_label(cx, "Open"), None);
        });
    });
}

#[gpui::test]
fn action_label_never_logs(cx: &mut TestAppContext) {
    with_lock(|| {
        cx.update(|cx| {
            yard_settings::init(cx);
            yard_i18n::init(cx);
            yard_i18n::set_system_locale_for_tests(cx, Some("en"));
            register_catalog(cx, "notes", "en", r#"{"action.save": "Save"}"#);
            register_catalog(
                cx,
                "yard_shell",
                "en",
                r#"{"action.toggle_zoom": "yard: toggle zoom"}"#,
            );
            register_catalog(
                cx,
                "yard_ui",
                "en",
                r#"{"action.text_input.copy": "text input: copy"}"#,
            );
        });

        let (groups, lines, records) = yard_log_capture::capture_logs(|trace| {
            cx.read(|cx| {
                assert_eq!(
                    yard_ui::action_label(cx, "notes::Save").as_deref(),
                    Some("Save")
                );
                assert_eq!(
                    yard_ui::action_label(cx, "yard::ToggleZoom").as_deref(),
                    Some("yard: toggle zoom")
                );
                assert_eq!(
                    yard_ui::action_label(cx, "text_input::Copy").as_deref(),
                    Some("text input: copy")
                );
                assert_eq!(yard_ui::action_label(cx, "notes::Missing"), None);
                assert_eq!(yard_ui::action_label(cx, "BareName"), None);
            });
            (trace.groups(), trace.lines(), trace.records())
        });

        assert!(groups.is_empty(), "action_label opened groups: {groups:#?}");
        assert!(
            lines.is_empty(),
            "action_label emitted trace lines: {lines:#?}"
        );
        assert!(
            records.is_empty(),
            "action_label emitted diagnostic records: {records:#?}"
        );
    });
}

#[gpui::test]
fn hide_action_is_idempotent_and_can_hide_platform_actions(cx: &mut TestAppContext) {
    with_lock(|| {
        cx.update(|cx| {
            yard_ui::init(cx);

            assert!(!yard_ui::is_action_hidden(cx, Alpha::name_for_type()));
            assert!(!yard_ui::is_action_hidden(cx, Beta::name_for_type()));
            assert!(!yard_ui::is_action_hidden(
                cx,
                yard_ui::text_input::Copy::name_for_type()
            ));

            yard_ui::hide_action::<Alpha>(cx);
            assert!(yard_ui::is_action_hidden(cx, Alpha::name_for_type()));
            assert!(!yard_ui::is_action_hidden(cx, Beta::name_for_type()));

            // Hiding the same action twice is safe and keeps it hidden.
            yard_ui::hide_action::<Alpha>(cx);
            assert!(yard_ui::is_action_hidden(cx, Alpha::name_for_type()));

            // Platform actions can also be hidden.
            yard_ui::hide_action::<yard_ui::text_input::Copy>(cx);
            assert!(yard_ui::is_action_hidden(
                cx,
                yard_ui::text_input::Copy::name_for_type()
            ));
        });
    });
}

#[gpui::test]
fn ui_init_hides_default_internal_and_editing_actions(cx: &mut TestAppContext) {
    with_lock(|| {
        cx.update(|cx| {
            yard_ui::init(cx);
            yard_ui::bind_text_input_keys(cx);
            yard_ui::bind_text_area_keys(cx);
            yard_ui::bind_number_field_keys(cx);
            yard_ui::bind_rich_text_keys(cx);
        });

        cx.read(|cx| {
            let visible = [
                "text_input::Copy",
                "text_input::Cut",
                "text_input::Paste",
                "text_input::SelectAll",
                "text_area::Copy",
                "text_area::Cut",
                "text_area::Paste",
                "text_area::SelectAll",
                "yard_data_table::SelectAllTableRows",
                "yard_data_table::CopyTableRows",
                "yard::Undo",
                "yard::Redo",
            ];
            for name in visible {
                assert!(
                    !yard_ui::is_action_hidden(cx, name),
                    "{name} must stay visible by default"
                );
            }

            let hidden = [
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
                "rich_text::ClearSelection",
                "rich_text::CopySelectionFromMenu",
                "yard_picker::SelectNext",
                "yard_picker::SelectPrevious",
                "yard_picker::PageDown",
                "yard_picker::PageUp",
                "yard_tree_view::ActivateTreeNode",
                "yard_tree_view::SelectTreeNode",
                "yard_tree_view::ResetTreeSearch",
                "yard_tree_view::SelectAllTreeNodes",
                "yard_tree_view::MoveTreeCursor",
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
                "yard_ui::DismissDropdownOnTab",
                "yard_ui::DismissOpeningDropdown",
                "yard_data_table::SelectTableRow",
                "yard_data_table::ActivateTableCell",
                "yard_data_table::MoveTableCursor",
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
                "text_completion::Previous",
                "text_completion::Next",
                "text_completion::Accept",
                "text_completion::Complete",
                "text_completion::Close",
                "number_field::NumberIncrease",
                "number_field::NumberDecrease",
                "number_field::NumberLargeIncrease",
                "number_field::NumberLargeDecrease",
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
                "yard_date_picker::PickerKey",
            ];
            for name in hidden {
                assert!(
                    yard_ui::is_action_hidden(cx, name),
                    "{name} must be hidden by default"
                );
            }

            // Every registered action in the hidden namespaces follows the same rule.
            for &name in cx.all_action_names() {
                let expected_hidden = if let Some((namespace, _)) = name.rsplit_once("::") {
                    match namespace {
                        "text_input" => !matches!(
                            name,
                            "text_input::Copy"
                                | "text_input::Cut"
                                | "text_input::Paste"
                                | "text_input::SelectAll"
                        ),
                        "text_area" => !matches!(
                            name,
                            "text_area::Copy"
                                | "text_area::Cut"
                                | "text_area::Paste"
                                | "text_area::SelectAll"
                        ),
                        "rich_text" | "yard_picker" | "yard_tree_view" | "yard_context_menu"
                        | "yard_ui" | "menu" | "text_completion" | "number_field"
                        | "yard_virtual_list" | "yard_date_picker" => true,
                        "yard_data_table" => !matches!(
                            name,
                            "yard_data_table::SelectAllTableRows"
                                | "yard_data_table::CopyTableRows"
                        ),
                        _ => continue,
                    }
                } else {
                    continue;
                };
                assert_eq!(
                    yard_ui::is_action_hidden(cx, name),
                    expected_hidden,
                    "unexpected default hidden state for {name}"
                );
            }
        });
    });
}
