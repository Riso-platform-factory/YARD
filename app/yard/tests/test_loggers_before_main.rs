//! Source check for YARD#199: every file with `#[gpui::test]` that installs a `log`
//! logger or calls `yard_test`'s capture helpers must install its logger before `main`.
//!
//! - Own-logger files call `log::set_logger` / `log::set_boxed_logger` only inside a
//!   `#[ctor::ctor(...)]` function.
//! - `yard_test` capture files contain `yard_test::install_before_main!();`.
//!
//! `PENDING` lists files not yet converted; later batches remove entries as they convert
//! them, and the test fails if an entry is stale so the list can only shrink.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

/// Special files exempted from this check, each with its reason.
const ALLOW: &[(&str, &str)] = &[
    (
        "crates/yard_shell/src/file_dialog/tests.rs",
        "unit test module in src/ that intentionally installs no process-wide log::set_logger per AGENTS.md",
    ),
    (
        "crates/yard_test/tests/logs_capture_logs_subscriber_conflict.rs",
        "intentionally installs a conflicting global tracing subscriber and log logger inside the test body",
    ),
    (
        "crates/yard_test/tests/logs_logger_conflict.rs",
        "intentionally installs a conflicting log logger inside the test body",
    ),
];

/// Sorted list of files not yet converted. Batches remove entries as they convert them.
const PENDING: &[&str] = &[
    "app/yard/tests/a11y_motion_text_logging.rs",
    "app/yard/tests/a11y_preferences_logging.rs",
    "app/yard/tests/cache_dir_logging.rs",
    "app/yard/tests/dev_inspector.rs",
    "app/yard/tests/dock_taskbar_startup.rs",
    "app/yard/tests/forced_colors_delivery.rs",
    "app/yard/tests/forced_colors_logging.rs",
    "app/yard/tests/forced_colors_theme.rs",
    "app/yard/tests/forced_colors_theme_logging.rs",
    "app/yard/tests/icon_registry_logging.rs",
    "app/yard/tests/language_settings_logging.rs",
    "app/yard/tests/page_tabs_caption.rs",
    "app/yard/tests/page_tabs_logging.rs",
    "app/yard/tests/page_tabs_review_logging.rs",
    "app/yard/tests/page_tabs_session.rs",
    "app/yard/tests/recent_documents_menus.rs",
    "app/yard/tests/standard_menus.rs",
    "app/yard/tests/system_events_startup.rs",
    "app/yard/tests/theme_colors_logging.rs",
    "app/yard/tests/tour_cards_text_a11y_ids.rs",
    "app/yard/tests/tour_tabs.rs",
    "app/yard/tests/tour_tabs_catalog_ui.rs",
    "app/yard/tests/tour_tabs_language.rs",
    "app/yard/tests/tour_tabs_lifecycle.rs",
    "app/yard/tests/tour_tabs_notification_cancel.rs",
    "app/yard/tests/tour_tabs_run.rs",
    "app/yard/tests/tour_tabs_session.rs",
    "app/yard/tests/tour_tabs_sidebar.rs",
    "app/yard/tests/tour_tabs_sidebar_logging.rs",
    "app/yard/tests/tour_tabs_tab_order.rs",
    "app/yard/tests/undo_stack_edit_menu.rs",
    "app/yard/tests/vscode_theme_bundled_logging.rs",
    "app/yard/tests/vscode_theme_extensions.rs",
    "app/yard/tests/vscode_theme_reload_logging.rs",
    "app/yard/tests/window_bars_accessibility.rs",
    "app/yard/tests/window_bars_arrangement.rs",
    "app/yard/tests/window_bars_chrome.rs",
    "app/yard/tests/window_bars_focus.rs",
    "app/yard/tests/window_bars_items_layout.rs",
    "app/yard/tests/window_bars_items_logging.rs",
    "app/yard/tests/window_bars_logging.rs",
    "app/yard/tests/window_bars_pages_bars.rs",
    "app/yard/tests/window_bars_pages_logging.rs",
    "app/yard/tests/window_bars_persistence.rs",
    "app/yard/tests/window_options_always_on_top_menus.rs",
    "app/yard/tests/window_options_fullscreen_menus.rs",
    "crates/yard_app/tests/app_lifecycle.rs",
    "crates/yard_app/tests/app_lifecycle_logging.rs",
    "crates/yard_app/tests/application_title_logging.rs",
    "crates/yard_app/tests/data_migrations_logging.rs",
    "crates/yard_app/tests/extension_toggle_invalid_settings.rs",
    "crates/yard_app/tests/extension_toggle_logging.rs",
    "crates/yard_app/tests/keyboard_layouts_user_logging.rs",
    "crates/yard_app/tests/managed_config_policy_file.rs",
    "crates/yard_app/tests/managed_config_startup_logging.rs",
    "crates/yard_app/tests/new_window_refused.rs",
    "crates/yard_app/tests/packaging_startup_logging.rs",
    "crates/yard_app/tests/session_restore_failure.rs",
    "crates/yard_app/tests/startup_logging.rs",
    "crates/yard_app/tests/window_sizes_logging.rs",
    "crates/yard_http/tests/policy_logging.rs",
    "crates/yard_i18n/tests/formats_logging.rs",
    "crates/yard_i18n/tests/logging.rs",
    "crates/yard_i18n/tests/try_t.rs",
    "crates/yard_keymap/tests/change_shortcut_logging.rs",
    "crates/yard_keymap/tests/keymap_reload_logging.rs",
    "crates/yard_keymap/tests/user_keymap_logging.rs",
    "crates/yard_settings/tests/live_reload_logging.rs",
    "crates/yard_settings/tests/no_values_in_logs.rs",
    "crates/yard_settings/tests/policy_logging.rs",
    "crates/yard_settings/tests/policy_readers_logging.rs",
    "crates/yard_settings/tests/round_four_duplicates.rs",
    "crates/yard_settings/tests/schema_logging.rs",
    "crates/yard_settings/tests/sections_logging.rs",
    "crates/yard_settings/tests/user_file_logging.rs",
    "crates/yard_settings/tests/write_baseline.rs",
    "crates/yard_settings/tests/write_logging.rs",
    "crates/yard_shell/tests/app_action_handler.rs",
    "crates/yard_shell/tests/app_menu_logging.rs",
    "crates/yard_shell/tests/autostart_logging.rs",
    "crates/yard_shell/tests/autostart_no_backend.rs",
    "crates/yard_shell/tests/background_jobs.rs",
    "crates/yard_shell/tests/background_jobs_logging.rs",
    "crates/yard_shell/tests/background_jobs_panic.rs",
    "crates/yard_shell/tests/background_jobs_quit.rs",
    "crates/yard_shell/tests/background_jobs_quit_logging.rs",
    "crates/yard_shell/tests/background_jobs_status.rs",
    "crates/yard_shell/tests/clipboard_logging.rs",
    "crates/yard_shell/tests/close_guard.rs",
    "crates/yard_shell/tests/close_guard_logging.rs",
    "crates/yard_shell/tests/close_guard_revision.rs",
    "crates/yard_shell/tests/close_guard_revision_logging.rs",
    "crates/yard_shell/tests/close_tab.rs",
    "crates/yard_shell/tests/close_tab_logging.rs",
    "crates/yard_shell/tests/component_sizes.rs",
    "crates/yard_shell/tests/component_sizes_logging.rs",
    "crates/yard_shell/tests/contexts.rs",
    "crates/yard_shell/tests/contexts_declarations.rs",
    "crates/yard_shell/tests/contexts_logging.rs",
    "crates/yard_shell/tests/data_store_no_file.rs",
    "crates/yard_shell/tests/dock_taskbar_attention_logging.rs",
    "crates/yard_shell/tests/empty_nodes.rs",
    "crates/yard_shell/tests/empty_nodes_logging.rs",
    "crates/yard_shell/tests/extension_actions_logging.rs",
    "crates/yard_shell/tests/extension_data_logging.rs",
    "crates/yard_shell/tests/extension_logging.rs",
    "crates/yard_shell/tests/extension_reserved_name.rs",
    "crates/yard_shell/tests/extension_sections_logging.rs",
    "crates/yard_shell/tests/extension_store.rs",
    "crates/yard_shell/tests/extension_store_logging.rs",
    "crates/yard_shell/tests/external_open_logging.rs",
    "crates/yard_shell/tests/file_dialogs_logging.rs",
    "crates/yard_shell/tests/file_watch_logging.rs",
    "crates/yard_shell/tests/file_watch_start_failure_logging.rs",
    "crates/yard_shell/tests/fixed_sizes.rs",
    "crates/yard_shell/tests/fixed_sizes_logging.rs",
    "crates/yard_shell/tests/focus_by_direction_logging.rs",
    "crates/yard_shell/tests/focused_node_logging.rs",
    "crates/yard_shell/tests/global_shortcuts_logging.rs",
    "crates/yard_shell/tests/global_shortcuts_portal_logging.rs",
    "crates/yard_shell/tests/global_shortcuts_windows_drain.rs",
    "crates/yard_shell/tests/http_client_no_client.rs",
    "crates/yard_shell/tests/http_client_set_twice.rs",
    "crates/yard_shell/tests/http_fake_transport_logging.rs",
    "crates/yard_shell/tests/http_proxy_settings.rs",
    "crates/yard_shell/tests/http_reserved_name.rs",
    "crates/yard_shell/tests/inspect.rs",
    "crates/yard_shell/tests/inspect_logging.rs",
    "crates/yard_shell/tests/instance_logging.rs",
    "crates/yard_shell/tests/instance_unreadable_file_urls_logging.rs",
    "crates/yard_shell/tests/item_slots.rs",
    "crates/yard_shell/tests/item_slots_logging.rs",
    "crates/yard_shell/tests/item_slots_rules.rs",
    "crates/yard_shell/tests/item_tabs.rs",
    "crates/yard_shell/tests/item_tabs_logging.rs",
    "crates/yard_shell/tests/layout_actions_logging.rs",
    "crates/yard_shell/tests/modal_layer_logging.rs",
    "crates/yard_shell/tests/named_layouts.rs",
    "crates/yard_shell/tests/named_layouts_logging.rs",
    "crates/yard_shell/tests/named_layouts_rules.rs",
    "crates/yard_shell/tests/new_window.rs",
    "crates/yard_shell/tests/new_window_logging.rs",
    "crates/yard_shell/tests/node_state.rs",
    "crates/yard_shell/tests/node_state_logging.rs",
    "crates/yard_shell/tests/node_state_rules.rs",
    "crates/yard_shell/tests/notifications_diagnostic.rs",
    "crates/yard_shell/tests/notifications_logging.rs",
    "crates/yard_shell/tests/notifications_privacy.rs",
    "crates/yard_shell/tests/open_files_logging.rs",
    "crates/yard_shell/tests/open_urls.rs",
    "crates/yard_shell/tests/open_urls_logging.rs",
    "crates/yard_shell/tests/operations_logging.rs",
    "crates/yard_shell/tests/page_on_close.rs",
    "crates/yard_shell/tests/page_tabs_no_root_logging.rs",
    "crates/yard_shell/tests/placement_order.rs",
    "crates/yard_shell/tests/placement_order_logging.rs",
    "crates/yard_shell/tests/printing_export_logging.rs",
    "crates/yard_shell/tests/printing_export_quit_logging.rs",
    "crates/yard_shell/tests/printing_print_logging.rs",
    "crates/yard_shell/tests/printing_print_portal_logging.rs",
    "crates/yard_shell/tests/printing_print_windows_logging.rs",
    "crates/yard_shell/tests/prompt_default_logging.rs",
    "crates/yard_shell/tests/prompts_logging.rs",
    "crates/yard_shell/tests/props.rs",
    "crates/yard_shell/tests/props_logging.rs",
    "crates/yard_shell/tests/props_own_listener_logging.rs",
    "crates/yard_shell/tests/recent_documents_logging.rs",
    "crates/yard_shell/tests/register_strings_logging.rs",
    "crates/yard_shell/tests/required_nodes.rs",
    "crates/yard_shell/tests/required_nodes_logging.rs",
    "crates/yard_shell/tests/rich_text_external_open_logging.rs",
    "crates/yard_shell/tests/save_on_change.rs",
    "crates/yard_shell/tests/save_on_change_logging.rs",
    "crates/yard_shell/tests/save_restore_logging.rs",
    "crates/yard_shell/tests/secrets_invalid_system_store.rs",
    "crates/yard_shell/tests/secrets_logging.rs",
    "crates/yard_shell/tests/secrets_no_store.rs",
    "crates/yard_shell/tests/secrets_set_twice.rs",
    "crates/yard_shell/tests/session.rs",
    "crates/yard_shell/tests/session_logging.rs",
    "crates/yard_shell/tests/session_rules.rs",
    "crates/yard_shell/tests/side_bars_show_view_at_first.rs",
    "crates/yard_shell/tests/sizes_as_props.rs",
    "crates/yard_shell/tests/sizes_as_props_logging.rs",
    "crates/yard_shell/tests/slot_count.rs",
    "crates/yard_shell/tests/slot_count_logging.rs",
    "crates/yard_shell/tests/snap_hide.rs",
    "crates/yard_shell/tests/snap_hide_logging.rs",
    "crates/yard_shell/tests/split_logging.rs",
    "crates/yard_shell/tests/split_on_drop.rs",
    "crates/yard_shell/tests/split_on_drop_logging.rs",
    "crates/yard_shell/tests/standard_menu_actions.rs",
    "crates/yard_shell/tests/standard_menu_actions_logging.rs",
    "crates/yard_shell/tests/status_bar_logging.rs",
    "crates/yard_shell/tests/system_events_keep_awake.rs",
    "crates/yard_shell/tests/system_events_keep_awake_logging.rs",
    "crates/yard_shell/tests/system_events_logging.rs",
    "crates/yard_shell/tests/tab_bar_items_logging.rs",
    "crates/yard_shell/tests/tab_overflow.rs",
    "crates/yard_shell/tests/tab_overflow_logging.rs",
    "crates/yard_shell/tests/title_bar_logging.rs",
    "crates/yard_shell/tests/titles.rs",
    "crates/yard_shell/tests/titles_logging.rs",
    "crates/yard_shell/tests/toasts_logging.rs",
    "crates/yard_shell/tests/toggle.rs",
    "crates/yard_shell/tests/toggle_logging.rs",
    "crates/yard_shell/tests/toggle_rules.rs",
    "crates/yard_shell/tests/tray_logging.rs",
    "crates/yard_shell/tests/tray_no_backend.rs",
    "crates/yard_shell/tests/undo_stack_menu_logging.rs",
    "crates/yard_shell/tests/undo_stack_saved_logging.rs",
    "crates/yard_shell/tests/unsaved_documents.rs",
    "crates/yard_shell/tests/unsaved_documents_logging.rs",
    "crates/yard_shell/tests/view_state.rs",
    "crates/yard_shell/tests/view_state_logging.rs",
    "crates/yard_shell/tests/view_state_rules.rs",
    "crates/yard_shell/tests/visibility_logging.rs",
    "crates/yard_shell/tests/websocket_lifetime_logging.rs",
    "crates/yard_shell/tests/window_bounds.rs",
    "crates/yard_shell/tests/window_bounds_logging.rs",
    "crates/yard_shell/tests/window_bounds_rules.rs",
    "crates/yard_shell/tests/window_options_always_on_top_logging.rs",
    "crates/yard_shell/tests/window_options_fullscreen_logging.rs",
    "crates/yard_shell/tests/window_options_title_logging.rs",
    "crates/yard_shell/tests/window_tree.rs",
    "crates/yard_shell/tests/window_tree_logging.rs",
    "crates/yard_shell/tests/zoom_logging.rs",
    "crates/yard_test/tests/external_open.rs",
    "crates/yard_test/tests/global_shortcuts.rs",
    "crates/yard_test/tests/harness_logging.rs",
    "crates/yard_test/tests/spellcheck.rs",
    "crates/yard_ui/tests/appearance_at_window_open.rs",
    "crates/yard_ui/tests/component_drag_logging.rs",
    "crates/yard_ui/tests/data_table_logging.rs",
    "crates/yard_ui/tests/date_picker_logging.rs",
    "crates/yard_ui/tests/date_range_picker_logging.rs",
    "crates/yard_ui/tests/density_logging.rs",
    "crates/yard_ui/tests/divider_logging.rs",
    "crates/yard_ui/tests/dropdown.rs",
    "crates/yard_ui/tests/file_drop_logging.rs",
    "crates/yard_ui/tests/markdown_logging.rs",
    "crates/yard_ui/tests/modal_logging.rs",
    "crates/yard_ui/tests/policy_logging.rs",
    "crates/yard_ui/tests/rich_text_logging.rs",
    "crates/yard_ui/tests/rich_text_selectable_logging.rs",
    "crates/yard_ui/tests/scroll_axes_logging.rs",
    "crates/yard_ui/tests/system_appearance_logging.rs",
    "crates/yard_ui/tests/text_area_grow_logging.rs",
    "crates/yard_ui/tests/text_area_logging.rs",
    "crates/yard_ui/tests/text_completion_logging.rs",
    "crates/yard_ui/tests/text_logging.rs",
    "crates/yard_ui/tests/text_menu_logging.rs",
    "crates/yard_ui/tests/theme_derived_colors.rs",
    "crates/yard_ui/tests/theme_list_logging.rs",
    "crates/yard_ui/tests/theme_setting_logging.rs",
    "crates/yard_ui/tests/theme_switch_logging.rs",
    "crates/yard_ui/tests/time_picker_logging.rs",
    "crates/yard_ui/tests/tree_view_b_logging.rs",
    "crates/yard_ui/tests/tree_view_logging.rs",
    "crates/yard_ui/tests/ui_font_logging.rs",
    "crates/yard_ui/tests/user_themes_logging.rs",
    "crates/yard_ui/tests/virtual_list_logging.rs",
    "crates/yard_ui/tests/virtual_list_part_c_logging.rs",
    "crates/yard_ui/tests/virtual_list_row_controls_logging.rs",
    "crates/yard_ui/tests/vscode_theme_logging.rs",
    "crates/yard_update/tests/check.rs",
    "crates/yard_update/tests/check_logging.rs",
    "crates/yard_update/tests/check_rules.rs",
    "crates/yard_update/tests/install.rs",
    "crates/yard_update/tests/install_logging.rs",
    "crates/yard_update/tests/install_rules.rs",
    "examples/markdown_tour/tests/tour.rs",
    "examples/ui_gallery/tests/gallery_logging.rs",
    "examples/window_tour/tests/title_bar_logging.rs",
    "extensions/command_palette/tests/catalog_action_labels.rs",
    "extensions/command_palette/tests/palette_kit.rs",
    "extensions/command_palette/tests/palette_logging.rs",
    "extensions/settings_editor/tests/editor_logging.rs",
    "extensions/settings_editor/tests/no_values_logged.rs",
    "extensions/settings_editor/tests/round_four_theme_privacy.rs",
    "extensions/settings_editor/tests/settings_groups_logging.rs",
    "extensions/settings_editor/tests/shortcuts_page.rs",
    "extensions/settings_editor/tests/shortcuts_page_logging.rs",
];

const CAPTURE_FNS: &[&str] = &[
    "capture_logs",
    "capture_trace",
    "capture_logs_on_all_threads",
];

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the repository root exists")
        .to_path_buf()
}

fn is_ident_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn is_word_boundary(bytes: &[u8], idx: usize) -> bool {
    idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric() && bytes[idx - 1] != b'_'
}

fn is_word_end(bytes: &[u8], idx: usize) -> bool {
    idx >= bytes.len() || !bytes[idx].is_ascii_alphanumeric() && bytes[idx] != b'_'
}

/// Strips comments and optionally replaces string/char literal contents with empty
/// quotes so plain-text checks ignore comments and string text while preserving offsets
/// of code outside literals.
fn strip_source(src: &str, keep_strings: bool) -> String {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0;

    while i < len {
        // Line comment.
        if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Nested block comment.
        if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            let mut depth = 1usize;
            i += 2;
            while i < len && depth > 0 {
                if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    if bytes[i] == b'\n' {
                        out.push('\n');
                    }
                    i += 1;
                }
            }
            continue;
        }
        // Raw string literal: r"...", r#"..."#, br#"..."#, cr#"..."#.
        let prev_is_ident = i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
        if !prev_is_ident {
            let mut j = i;
            if (bytes[i] == b'b' || bytes[i] == b'c') && i + 1 < len && bytes[i + 1] == b'r' {
                j += 2;
            } else if bytes[i] == b'r' {
                j += 1;
            }
            if j > i {
                let mut k = j;
                while k < len && bytes[k] == b'#' {
                    k += 1;
                }
                if k < len && bytes[k] == b'"' {
                    let hashes = k - j;
                    let mut end = None;
                    let mut p = k + 1;
                    while p < len {
                        if bytes[p] == b'"'
                            && p + hashes < len
                            && bytes[p + 1..=p + hashes].iter().all(|&b| b == b'#')
                        {
                            end = Some(p + 1 + hashes);
                            break;
                        }
                        p += 1;
                    }
                    if let Some(end) = end {
                        let raw = &src[i..end];
                        if keep_strings {
                            out.push_str(raw);
                        } else {
                            out.push_str("\"\"");
                            for _ in raw.bytes().filter(|&b| b == b'\n') {
                                out.push('\n');
                            }
                        }
                        i = end;
                        continue;
                    }
                }
            }
        }
        // Character literal (avoid lifetimes such as 'a or 'static).
        if bytes[i] == b'\'' {
            if i + 2 < len && bytes[i + 1] == b'\\' {
                if let Some(rel_end) = src[i + 2..].find('\'')
                    && rel_end <= 10
                {
                    let end = i + 2 + rel_end + 1;
                    if keep_strings {
                        out.push_str(&src[i..end]);
                    } else {
                        out.push_str("''");
                    }
                    i = end;
                    continue;
                }
            } else if i + 2 < len && bytes[i + 2] == b'\'' {
                if keep_strings {
                    out.push_str(&src[i..i + 3]);
                } else {
                    out.push_str("''");
                }
                i += 3;
                continue;
            } else if let Some(ch) = src[i + 1..].chars().next() {
                let end = i + 1 + ch.len_utf8();
                if end < len && bytes[end] == b'\'' {
                    if keep_strings {
                        out.push_str(&src[i..end + 1]);
                    } else {
                        out.push_str("''");
                    }
                    i = end + 1;
                    continue;
                }
            }
        }
        // Byte/C/regular string literal.
        if bytes[i] == b'"' {
            let mut j = i + 1;
            while j < len {
                if bytes[j] == b'\\' {
                    j = (j + 2).min(len);
                    continue;
                }
                if bytes[j] == b'"' {
                    j += 1;
                    break;
                }
                j += 1;
            }
            let lit = &src[i..j];
            if keep_strings {
                out.push_str(lit);
            } else {
                out.push_str("\"\"");
                for _ in lit.bytes().filter(|&b| b == b'\n') {
                    out.push('\n');
                }
            }
            i = j;
            continue;
        }
        let ch = src[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn collect_rs_recursive(
    dir: &Path,
    only_unit_tests: bool,
    repo: &Path,
    out: &mut BTreeSet<String>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rs_recursive(&path, only_unit_tests, repo, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if only_unit_tests && name != "tests.rs" && !name.ends_with("_tests.rs") {
                continue;
            }
            let rel = path
                .strip_prefix(repo)
                .expect("scanned path is inside repository")
                .to_string_lossy()
                .replace('\\', "/");
            out.insert(rel);
        }
    }
}

fn collect_files(repo: &Path) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for base in ["crates", "extensions", "examples", "app"] {
        let base_dir = repo.join(base);
        let Ok(members) = fs::read_dir(&base_dir) else {
            continue;
        };
        for member in members.flatten() {
            let mdir = member.path();
            if !mdir.is_dir() {
                continue;
            }
            collect_rs_recursive(&mdir.join("tests"), false, repo, &mut out);
            collect_rs_recursive(&mdir.join("src"), base != "examples", repo, &mut out);
        }
    }
    let nested = repo.join("examples/pocket_tasks/extensions");
    if let Ok(members) = fs::read_dir(nested) {
        for member in members.flatten() {
            let mdir = member.path();
            if !mdir.is_dir() {
                continue;
            }
            collect_rs_recursive(&mdir.join("tests"), false, repo, &mut out);
            collect_rs_recursive(&mdir.join("src"), true, repo, &mut out);
        }
    }
    out
}

fn has_gpui_test(ns: &str) -> bool {
    let bytes = ns.as_bytes();
    let mut pos = 0;
    while let Some(rel) = ns[pos..].find('#') {
        let mut i = pos + rel + 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'[' {
            let start = i + 1;
            if let Some(end_rel) = ns[start..].find(']') {
                let compact: String = ns[start..start + end_rel]
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect();
                if compact == "gpui::test" || compact.starts_with("gpui::test(") {
                    return true;
                }
            }
        }
        pos = i;
    }
    false
}

fn has_install_before_main(ns: &str) -> bool {
    let compact: String = ns.chars().filter(|c| !c.is_whitespace()).collect();
    compact.contains("yard_test::install_before_main!();")
}

/// Finds byte ranges of function bodies annotated with `#[ctor]`, `#[ctor(...)]`,
/// `#[ctor::ctor]`, or `#[ctor::ctor(...)]`.
fn ctor_fn_body_ranges(ns: &str) -> Vec<std::ops::Range<usize>> {
    let bytes = ns.as_bytes();
    let len = bytes.len();
    let mut ranges = Vec::new();
    let mut pos = 0;

    while let Some(rel) = ns[pos..].find('#') {
        let attr_hash = pos + rel;
        let mut i = attr_hash + 1;
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len || bytes[i] != b'[' {
            pos = attr_hash + 1;
            continue;
        }
        let Some(end_rel) = find_matching_delim(bytes, i, b'[', b']') else {
            break;
        };
        let inner: String = ns[i + 1..end_rel]
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        let is_ctor = inner == "ctor"
            || inner.starts_with("ctor(")
            || inner == "ctor::ctor"
            || inner.starts_with("ctor::ctor(");
        pos = end_rel + 1;
        if !is_ctor {
            continue;
        }

        // Skip any additional attributes and fn modifiers before `fn`.
        let mut cursor = end_rel + 1;
        loop {
            while cursor < len && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if cursor < len && bytes[cursor] == b'#' {
                let mut next = cursor + 1;
                while next < len && bytes[next].is_ascii_whitespace() {
                    next += 1;
                }
                if let Some(close) = find_matching_delim(bytes, next, b'[', b']') {
                    cursor = close + 1;
                    continue;
                }
            }
            break;
        }
        let Some(fn_offset) = ns[cursor..].find("fn") else {
            continue;
        };
        let fn_pos = cursor + fn_offset;
        if !is_word_boundary(bytes, fn_pos) || !is_word_end(bytes, fn_pos + 2) {
            continue;
        }
        let Some(brace_rel) = ns[fn_pos..].find('{') else {
            continue;
        };
        let brace = fn_pos + brace_rel;
        if let Some(close) = find_matching_delim(bytes, brace, b'{', b'}') {
            ranges.push(brace..close + 1);
            pos = close + 1;
        }
    }
    ranges
}

fn find_matching_delim(bytes: &[u8], start: usize, open: u8, close: u8) -> Option<usize> {
    if start >= bytes.len() || bytes[start] != open {
        return None;
    }
    let mut depth = 0usize;
    for (i, &b) in bytes.iter().enumerate().skip(start) {
        if b == open {
            depth += 1;
        } else if b == close {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

fn has_non_ctor_set_logger(ns: &str) -> bool {
    let bytes = ns.as_bytes();
    let ctor_ranges = ctor_fn_body_ranges(ns);
    for needle in ["log::set_logger", "log::set_boxed_logger"] {
        let mut pos = 0;
        while let Some(rel) = ns[pos..].find(needle) {
            let start = pos + rel;
            let end = start + needle.len();
            if is_word_boundary(bytes, start)
                && is_word_end(bytes, end)
                && !ctor_ranges.iter().any(|r| r.contains(&start))
            {
                return true;
            }
            pos = end;
        }
    }
    false
}

fn contains_call(ns: &str, name: &str) -> bool {
    let bytes = ns.as_bytes();
    let mut pos = 0;
    while let Some(rel) = ns[pos..].find(name) {
        let start = pos + rel;
        let end = start + name.len();
        if is_word_boundary(bytes, start) && is_word_end(bytes, end) {
            let mut k = end;
            while k < bytes.len() && bytes[k].is_ascii_whitespace() {
                k += 1;
            }
            if k < bytes.len() && bytes[k] == b'(' {
                return true;
            }
        }
        pos = end;
    }
    false
}

fn uses_yard_test_capture(ns: &str) -> bool {
    for fn_name in CAPTURE_FNS {
        let direct = format!("yard_test::{fn_name}");
        let logs_path = format!("yard_test::logs::{fn_name}");
        if contains_call(ns, &direct) || contains_call(ns, &logs_path) {
            return true;
        }
    }

    let mut imported = BTreeSet::new();
    let mut pos = 0;
    while let Some(rel) = ns[pos..].find("use") {
        let use_pos = pos + rel;
        let bytes = ns.as_bytes();
        if !is_word_boundary(bytes, use_pos) || !is_word_end(bytes, use_pos + 3) {
            pos = use_pos + 3;
            continue;
        }
        let Some(semi_rel) = ns[use_pos + 3..].find(';') else {
            break;
        };
        let stmt = &ns[use_pos + 3..use_pos + 3 + semi_rel];
        let compact: String = stmt.chars().filter(|c| !c.is_whitespace()).collect();
        if let Some(rest) = compact.strip_prefix("yard_test::") {
            if rest.contains('*') {
                for &fn_name in CAPTURE_FNS {
                    imported.insert(fn_name);
                }
            } else {
                for &fn_name in CAPTURE_FNS {
                    if contains_ident(stmt, fn_name) {
                        imported.insert(fn_name);
                    }
                }
            }
        }
        pos = use_pos + 3 + semi_rel + 1;
    }

    imported.into_iter().any(|name| contains_call(ns, name))
}

fn contains_ident(haystack: &str, ident: &str) -> bool {
    let bytes = haystack.as_bytes();
    let mut pos = 0;
    while let Some(rel) = haystack[pos..].find(ident) {
        let start = pos + rel;
        let end = start + ident.len();
        if is_word_boundary(bytes, start) && is_word_end(bytes, end) {
            return true;
        }
        pos = end;
    }
    false
}

/// Follows `mod <name>;` and `#[path = "..."] mod <name>;` one level relative to `rel`.
fn included_modules(repo: &Path, rel: &str, nc: &str) -> Vec<PathBuf> {
    let full = repo.join(rel);
    let Some(dir) = full.parent() else {
        return Vec::new();
    };
    let bytes = nc.as_bytes();
    let len = bytes.len();
    let mut found = Vec::new();
    let mut pos = 0;

    while let Some(offset) = nc[pos..].find("mod") {
        let mod_pos = pos + offset;
        pos = mod_pos + 3;
        if !is_word_boundary(bytes, mod_pos) || !is_word_end(bytes, mod_pos + 3) {
            continue;
        }
        let mut i = mod_pos + 3;
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let name_start = i;
        while i < len && is_ident_char(bytes[i] as char) {
            i += 1;
        }
        if i == name_start {
            continue;
        }
        let name = &nc[name_start..i];
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len || bytes[i] != b';' {
            continue;
        }

        // Check for an immediately preceding `#[path = "..."]` attribute.
        let before = nc[..mod_pos].trim_end();
        let path_override = before.rfind("#[").and_then(|hash_idx| {
            let attr = &before[hash_idx..];
            let close = find_matching_delim(attr.as_bytes(), 1, b'[', b']')?;
            if !before[hash_idx + close + 1..].trim().is_empty() {
                return None;
            }
            let inner = attr[2..close].trim();
            let rest = inner.strip_prefix("path")?.trim();
            let rest = rest.strip_prefix('=')?.trim();
            let rest = rest.strip_prefix('"')?;
            rest.strip_suffix('"')
        });

        if let Some(p) = path_override {
            let cand = dir.join(p);
            if cand.is_file() {
                found.push(cand);
            }
        } else {
            let direct = dir.join(format!("{name}.rs"));
            let mod_rs = dir.join(name).join("mod.rs");
            if direct.is_file() {
                found.push(direct);
            } else if mod_rs.is_file() {
                found.push(mod_rs);
            }
        }
    }
    found
}

fn check_file(repo: &Path, rel: &str) -> Vec<&'static str> {
    let Ok(raw) = fs::read_to_string(repo.join(rel)) else {
        return Vec::new();
    };
    let nc = strip_source(&raw, true);
    let ns = strip_source(&raw, false);
    if !has_gpui_test(&ns) {
        return Vec::new();
    }

    let mods = included_modules(repo, rel, &nc);
    let mut own_bad = has_non_ctor_set_logger(&ns);
    let mut yt_cap = uses_yard_test_capture(&ns);

    for mpath in mods {
        if let Ok(mraw) = fs::read_to_string(&mpath) {
            let mns = strip_source(&mraw, false);
            if has_non_ctor_set_logger(&mns) {
                own_bad = true;
            }
            if uses_yard_test_capture(&mns) {
                yt_cap = true;
            }
        }
    }

    let mut reasons = Vec::new();
    if own_bad {
        reasons.push("calls log::set_logger / log::set_boxed_logger outside #[ctor::ctor(...)]");
    }
    if yt_cap && !has_install_before_main(&ns) {
        reasons.push("uses yard_test capture_* without yard_test::install_before_main!()");
    }
    reasons
}

#[test]
fn test_loggers_are_installed_before_main() {
    let repo = repository();
    let allow: BTreeSet<&str> = ALLOW.iter().map(|(path, _)| *path).collect();
    for (path, reason) in ALLOW {
        assert!(!reason.is_empty(), "ALLOW entry {path} must have a reason");
        assert!(
            repo.join(path).is_file(),
            "ALLOW entry {path} does not exist"
        );
    }

    let mut pending_set = BTreeSet::new();
    for pair in PENDING.windows(2) {
        assert!(
            pair[0] < pair[1],
            "PENDING must be strictly sorted with no duplicates: {:?} >= {:?}",
            pair[0],
            pair[1]
        );
    }
    for &path in PENDING {
        assert!(
            !allow.contains(path),
            "PENDING entry {path} is also in ALLOW"
        );
        assert!(
            repo.join(path).is_file(),
            "PENDING entry {path} no longer exists; remove it from PENDING"
        );
        let reasons = check_file(&repo, path);
        assert!(
            !reasons.is_empty(),
            "PENDING entry {path} no longer violates the rule; remove it from PENDING"
        );
        pending_set.insert(path);
    }

    let mut violations = Vec::new();
    for rel in collect_files(&repo) {
        if allow.contains(rel.as_str()) || pending_set.contains(rel.as_str()) {
            continue;
        }
        let reasons = check_file(&repo, &rel);
        if !reasons.is_empty() {
            violations.push(format!("{rel}: {}", reasons.join("; ")));
        }
    }

    assert!(
        violations.is_empty(),
        "{} file(s) with #[gpui::test] do not install their logger before main:\n{}",
        violations.len(),
        violations.join("\n")
    );
}
