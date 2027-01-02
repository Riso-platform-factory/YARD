//! Integration tests for `examples/pocket_tasks` (`docs/src/development/builder-guides.md`, Part B).
//!
//! Assumed public items, selectors, and seams (minimal, production-only):
//! - Crate layout matching `tooling/xtask/templates/new-app/`:
//!   - `pocket_tasks::startup::application() -> yard_app::Application`
//!     (`product.name == "Pocket Tasks"`, `product.identifier == "vn.risotech.pockettasks"`,
//!     `url_scheme == "pockettasks"`)
//!   - `pocket_tasks::startup::EXTENSIONS: &[(&str, yard_app::Init)]`
//!   - `pocket_tasks::menus::{CATALOGS, register_catalogs, menus}`
//! - Catalog files and keys:
//!   - `locales/{en,vi}.json` (namespace `"app"`)
//!   - `extensions/tasks/locales/{en,vi}.json` (namespace `"tasks"`):
//!     - `"input.label"` (`"New task"` / `"Công việc mới"`)
//!     - `"delete"` (`"Delete task"` / `"Xóa việc"`)
//!     - `"delete_named"` (`"Delete {title}"` / `"Xóa {title}"`, placeholder `title`)
//!     - `"error.write"` (`"Could not save changes."` / `"Không thể lưu thay đổi."`)
//!     - `"close.message"` (`"Discard the unsaved task?"` / `"Bỏ bản nháp chưa lưu?"`)
//!     - `"close.discard"` (`"Discard"` / `"Bỏ bản nháp"`)
//!     - `"close.cancel"` (`"Cancel"` / `"Hủy"`, registered as `PromptButton::cancel`)
//! - SQLite table `"tasks.items"` with columns `(id, title, done, position, created)`
//!   created by one migration step; external `BEGIN IMMEDIATE` write lock on `<data>/data.sqlite`
//!   and `BEFORE INSERT` abort trigger `"tasks.test_fail_insert"` used as test seams.
//! - Settings section `"tasks"` with boolean `"show_done"` (default `true`), plus
//!   `"language.locale"` for switching between `"en"` and `"vi"`.
//! - UI debug selectors / element IDs:
//!   - `"tasks-input"`: clickable task title input box
//!   - `"tasks-add"`: Add button wrapper (and `Button` id `"tasks-add"`)
//!   - `"tasks-filter"`: filter `Dropdown` id (`0 = All`, `1 = Open`, `2 = Done`)
//!   - `"tasks-clear-done"`: Clear done button wrapper (and `Button` id `"tasks-clear-done"`,
//!     disabled when no tasks are done)
//!   - `"tasks-row-{index}"`: visible task row container in display order (`0..`)
//!   - `"tasks-toggle-{index}"`: display-order wrapper around the task-keyed `Checkbox`
//!   - `"tasks-delete-{index}"`: display-order wrapper around the task-keyed delete `IconButton`
//!     (`id = ("task-delete", id)`, `IconName::Trash`, concise tooltip, `aria_label` from `tasks.delete_named`)
//!   - `"tasks-status"`: error status container rendered via `yard_ui::feedback::Callout`
//!     (exposed via `yard_ui::feedback::debug_a11y_snapshot` as a live alert/status node)
//! - Close-guard prompt buttons: `"Discard"` / `"Cancel"` (EN), `"Bỏ bản nháp"` / `"Hủy"` (VI);
//!   tested via `yard_shell::install_prompt_renderer` where `PromptButton::cancel` resolves
//!   `escape` to `DEBUG "answered"` with `label` equal to the localized cancel label.
//! - Tray menu action items: `"Show Pocket Tasks"` / `"Hiện Pocket Tasks"` (`yard::ShowApp`)
//!   and `"Quit"` / `"Thoát"` (`yard::Quit`), from `yard_shell.tray.show` / `yard_shell.tray.quit`.
//! - Trace/log seams: `pocket-tasks-toggle{done}`, `pocket-tasks-delete`, `DEBUG "saved task changes"`
//!   with `affected`, `app-quit` `DEBUG "quitting"`, `yard_i18n` `TRACE "translated"` (`key`),
//!   and `yard_ui` `TRACE "rendering icon button"` (`id`).

#[allow(dead_code)]
mod support;

use gpui::{
    AnyWindowHandle,
    accesskit::{Live, Role},
};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use support::{
    FILTER_ALL, FILTER_DONE, FILTER_OPEN, RunningApp, SEL_ADD, SEL_CLEAR_DONE, SEL_INPUT,
    SEL_STATUS, assert_catalog_dir_exists, assert_titles_in_order, read_catalog,
};
use tempfile::TempDir;
use yard_shell::{TrayMenuItemSnapshot, install_prompt_renderer};
use yard_test::{Trace, TraceGroup, capture_logs};

fn clear_done_click_count(trace: &Trace) -> usize {
    trace
        .groups()
        .into_iter()
        .filter(|group| {
            (group.name == "button-click"
                && group.fields.get("id").map(String::as_str) == Some(SEL_CLEAR_DONE))
                || group.name == "pocket-tasks-clear-done"
        })
        .count()
}

fn completed_quit_count(trace: &Trace) -> usize {
    trace
        .groups()
        .iter()
        .filter(|group| {
            group.name == "app-quit"
                && trace.lines_in(group).last().is_some_and(|line| {
                    line.level == tracing::Level::DEBUG && line.message == "quitting"
                })
        })
        .count()
}

fn static_catalog_strings(catalog: &Map<String, Value>) -> Vec<(&str, &str)> {
    catalog
        .iter()
        .filter_map(|(key, value)| {
            let text = value.as_str()?;
            (!text.contains('{')).then_some((key.as_str(), text))
        })
        .collect()
}

fn assert_en_vi_catalog_complete(cx: &mut gpui::TestAppContext, namespace: &str, rel_dir: &str) {
    assert_catalog_dir_exists(rel_dir);
    let (en_path, en_source, en) = read_catalog(rel_dir, "en");
    let (vi_path, vi_source, vi) = read_catalog(rel_dir, "vi");

    cx.update(|cx| {
        yard_i18n::register(cx, namespace, "en", &en_source).unwrap_or_else(|err| {
            panic!("{} failed yard_i18n::register: {err}", en_path.display())
        });
        yard_i18n::register(cx, namespace, "vi", &vi_source).unwrap_or_else(|err| {
            panic!("{} failed yard_i18n::register: {err}", vi_path.display())
        });
    });

    assert!(
        !en.is_empty(),
        "{} must contain at least one translation key",
        en_path.display()
    );

    let en_keys: BTreeSet<&str> = en.keys().map(String::as_str).collect();
    let vi_keys: BTreeSet<&str> = vi.keys().map(String::as_str).collect();
    let missing_in_vi: Vec<&str> = en_keys.difference(&vi_keys).copied().collect();
    let extra_in_vi: Vec<&str> = vi_keys.difference(&en_keys).copied().collect();
    assert!(
        missing_in_vi.is_empty() && extra_in_vi.is_empty(),
        "{namespace} ({rel_dir}): en.json and vi.json keys differ (missing in vi: {missing_in_vi:?}, extra in vi: {extra_in_vi:?})"
    );

    for (key, en_value) in &en {
        let vi_value = &vi[key];
        match (en_value, vi_value) {
            (Value::String(en_text), Value::String(vi_text)) => {
                assert!(
                    !vi_text.trim().is_empty(),
                    "{namespace}.{key} in {} must not be empty",
                    vi_path.display()
                );
                if en_text != "Pocket Tasks" {
                    assert_ne!(
                        vi_text,
                        en_text,
                        "{namespace}.{key} in {} must be translated from English ({en_text:?})",
                        vi_path.display()
                    );
                }
            }
            (Value::Object(en_plural), Value::Object(vi_plural)) => {
                assert!(
                    en_plural.contains_key("other") && vi_plural.contains_key("other"),
                    "{namespace}.{key}: plural objects must include \"other\""
                );
                for (category, value) in vi_plural {
                    let text = value.as_str().unwrap_or_else(|| {
                        panic!("{namespace}.{key}.{category} in vi.json must be a string")
                    });
                    assert!(
                        !text.trim().is_empty(),
                        "{namespace}.{key}.{category} in vi.json must not be empty"
                    );
                }
            }
            _ => panic!(
                "{namespace}.{key}: en.json ({en_value:?}) and vi.json ({vi_value:?}) must have matching shapes"
            ),
        }
    }
}

#[test]
fn opens_one_window_with_product_identity_and_empty_state() {
    capture_logs(|trace| {
        let application = pocket_tasks::startup::application();
        assert_eq!(application.product.name, "Pocket Tasks");
        assert_eq!(application.product.identifier, "vn.risotech.pockettasks");
        assert_eq!(application.url_scheme, "pockettasks");

        let mut app = RunningApp::boot();
        assert_eq!(
            app.cx.windows().len(),
            1,
            "startup must open exactly one window"
        );

        let menus = app
            .cx
            .read(|cx| cx.get_menus().expect("GPUI test platform exposes menus"));
        let menu_names: Vec<&str> = menus.iter().map(|menu| menu.name.as_ref()).collect();
        assert_eq!(
            menu_names,
            ["Pocket Tasks", "File", "Edit", "View", "Window"],
            "startup menus must use Pocket Tasks identity and English labels"
        );

        assert_eq!(
            app.visible_row_count(),
            0,
            "fresh home starts with no task rows"
        );
        assert!(
            app.try_bounds(SEL_STATUS).is_none(),
            "fresh healthy boot shows no error status line"
        );

        let lines = app.rendered_lines();
        let (_, _, en_tasks) = read_catalog("extensions/tasks", "en");
        let rendered_en_strings: Vec<&str> = static_catalog_strings(&en_tasks)
            .into_iter()
            .filter_map(|(_, text)| lines.iter().any(|line| line == text).then_some(text))
            .collect();
        assert!(
            rendered_en_strings.len() >= 3,
            "empty view should render localized UI controls and empty-list message from extensions/tasks/locales/en.json; found {rendered_en_strings:?} in {lines:#?}"
        );

        // Clear done is disabled when nothing is done.
        let before_clicks = clear_done_click_count(trace);
        app.click_clear_done();
        app.settle_briefly();
        assert_eq!(
            clear_done_click_count(trace),
            before_clicks,
            "Clear done must be disabled when the list is empty"
        );

        app.quit_cleanly();
        trace.assert_no_errors();
    });
}

#[test]
fn add_by_button_and_enter_refuses_empty_and_whitespace_and_keeps_order() {
    capture_logs(|trace| {
        let mut app = RunningApp::boot();

        // Empty input is refused via both button and enter.
        app.click(SEL_ADD);
        app.focus_input();
        app.press_enter();
        app.settle_briefly();
        assert_eq!(app.visible_row_count(), 0);
        assert!(app.db_tasks().is_empty(), "empty title must not be saved");

        // Whitespace-only input is refused via both button and enter.
        app.type_input("   \t  ");
        app.click(SEL_ADD);
        app.settle_briefly();
        assert_eq!(app.visible_row_count(), 0);
        assert!(
            app.db_tasks().is_empty(),
            "whitespace-only title via Add button must be refused"
        );

        app.focus_input();
        app.press_enter();
        app.settle_briefly();
        assert_eq!(app.visible_row_count(), 0);
        assert!(
            app.db_tasks().is_empty(),
            "whitespace-only title via Enter must be refused"
        );

        // Clear any leftover whitespace before adding real tasks.
        app.clear_input();

        // Add via button, then Enter, then button; each appends to the end.
        app.add_by_button("Buy milk");
        app.wait_until("edited flag cleared after button add", |app| {
            !app.is_edited()
        });

        app.add_by_enter("Walk the dog");
        app.wait_until("edited flag cleared after enter add", |app| {
            !app.is_edited()
        });

        app.add_by_button("Read a book");
        assert_titles_in_order(&mut app, &["Buy milk", "Walk the dog", "Read a book"]);

        let stored = app.db_tasks();
        assert_eq!(stored.len(), 3);
        let titles: Vec<&str> = stored.iter().map(|task| task.title.as_str()).collect();
        assert_eq!(titles, ["Buy milk", "Walk the dog", "Read a book"]);
        assert!(stored.iter().all(|task| !task.done));
        assert!(
            stored
                .windows(2)
                .all(|pair| pair[0].position < pair[1].position),
            "tasks.items positions must strictly increase in insertion order: {stored:#?}"
        );
        assert!(
            stored.iter().all(|task| !task.created.trim().is_empty()),
            "tasks.items.created must be populated: {stored:#?}"
        );

        app.quit_cleanly();
        trace.assert_no_errors();
    });
}

#[test]
fn toggle_filter_delete_and_clear_done() {
    capture_logs(|trace| {
        let mut app = RunningApp::boot();
        app.add_by_button("First");
        app.add_by_enter("Second");
        app.add_by_button("Third");
        assert_titles_in_order(&mut app, &["First", "Second", "Third"]);

        // Clear done stays disabled while all tasks are open.
        let before_clicks = clear_done_click_count(trace);
        app.click_clear_done();
        app.settle_briefly();
        assert_eq!(
            clear_done_click_count(trace),
            before_clicks,
            "Clear done must be disabled when all tasks are open"
        );
        assert_titles_in_order(&mut app, &["First", "Second", "Third"]);

        // Toggle "Second" done: All keeps original order, Open and Done filter accurately.
        app.toggle_row_and_wait(1, "Second", true);
        assert_titles_in_order(&mut app, &["First", "Second", "Third"]);

        app.select_filter(FILTER_OPEN);
        assert_titles_in_order(&mut app, &["First", "Third"]);

        app.select_filter(FILTER_DONE);
        assert_titles_in_order(&mut app, &["Second"]);

        app.select_filter(FILTER_ALL);
        assert_titles_in_order(&mut app, &["First", "Second", "Third"]);

        // Toggle "Second" back to open: Done filter becomes empty and Clear done disables again.
        app.toggle_row_and_wait(1, "Second", false);
        app.select_filter(FILTER_DONE);
        assert_eq!(
            app.visible_row_count(),
            0,
            "Done filter must show no rows after unmarking the only done task"
        );
        app.select_filter(FILTER_ALL);

        let before_clicks = clear_done_click_count(trace);
        app.click_clear_done();
        app.settle_briefly();
        assert_eq!(
            clear_done_click_count(trace),
            before_clicks,
            "Clear done must be disabled again once nothing is done"
        );

        // Mark "First" and "Third" done, then Clear done removes both and keeps "Second".
        app.toggle_row_and_wait(0, "First", true);
        app.toggle_row_and_wait(2, "Third", true);
        app.clear_done_and_wait(1);
        assert_titles_in_order(&mut app, &["Second"]);

        // Clear done becomes disabled again after clearing all done tasks.
        let before_clicks = clear_done_click_count(trace);
        app.click_clear_done();
        app.settle_briefly();
        assert_eq!(
            clear_done_click_count(trace),
            before_clicks,
            "Clear done must disable immediately after clearing all done tasks"
        );

        // Append "Fourth", inspect delete trash icon + tooltip, and delete rows.
        app.add_by_enter("Fourth");
        assert_titles_in_order(&mut app, &["Second", "Fourth"]);
        assert!(
            app.try_bounds("ICON-Trash").is_some(),
            "each row delete button must use the built-in yard_ui::IconName::Trash icon"
        );

        let before_hover = app.rendered_lines();
        let after_hover = app.hover_past_tooltip_delay("tasks-delete-0");
        assert!(
            after_hover
                .iter()
                .any(|line| !line.trim().is_empty() && !before_hover.contains(line)),
            "hovering the delete button must show a tooltip; before={before_hover:#?}, after={after_hover:#?}"
        );

        app.delete_row_and_wait(0, "Second");
        assert_titles_in_order(&mut app, &["Fourth"]);

        app.delete_row_and_wait(0, "Fourth");
        assert_eq!(app.visible_row_count(), 0);
        assert!(app.db_tasks().is_empty());

        app.quit_cleanly();
        trace.assert_no_errors();
    });
}

#[test]
fn tasks_survive_restart_on_same_home() {
    capture_logs(|trace| {
        let home = TempDir::new().expect("create shared home directory");

        {
            let mut first = RunningApp::boot_on_home(&home);
            first.add_by_button("Keep open");
            first.add_by_enter("Keep done");
            first.add_by_button("Keep third");
            first.toggle_row_and_wait(1, "Keep done", true);
            assert_titles_in_order(&mut first, &["Keep open", "Keep done", "Keep third"]);
            first.quit_cleanly();
        }

        {
            let mut second = RunningApp::boot_on_home(&home);
            second.wait_until("persisted tasks loaded after restart", |app| {
                app.visible_row_count() == 3
                    && app.rendered_lines().iter().any(|line| line == "Keep third")
            });
            assert_titles_in_order(&mut second, &["Keep open", "Keep done", "Keep third"]);

            second.select_filter(FILTER_DONE);
            assert_titles_in_order(&mut second, &["Keep done"]);

            second.select_filter(FILTER_OPEN);
            assert_titles_in_order(&mut second, &["Keep open", "Keep third"]);

            second.quit_cleanly();
        }

        trace.assert_no_errors();
    });
}

#[test]
fn show_done_setting_hides_done_tasks_under_every_filter_live() {
    capture_logs(|trace| {
        let mut app = RunningApp::boot();
        app.add_by_button("Open item");
        app.add_by_enter("Done item");
        app.toggle_row_and_wait(1, "Done item", true);

        // Default `tasks.show_done` is true.
        assert_titles_in_order(&mut app, &["Open item", "Done item"]);
        app.select_filter(FILTER_DONE);
        assert_titles_in_order(&mut app, &["Done item"]);
        app.select_filter(FILTER_ALL);

        // Turning `tasks.show_done` off hides done tasks at once under every filter.
        app.write_settings(json!({ "tasks": { "show_done": false } }));
        assert_titles_in_order(&mut app, &["Open item"]);

        app.select_filter(FILTER_OPEN);
        assert_titles_in_order(&mut app, &["Open item"]);

        app.select_filter(FILTER_DONE);
        assert_eq!(
            app.visible_row_count(),
            0,
            "tasks.show_done = false must hide done tasks even under the Done filter"
        );
        assert!(
            !app.rendered_lines().iter().any(|line| line == "Done item"),
            "Done item must not be rendered while tasks.show_done is false"
        );

        // Turning `tasks.show_done` back on restores done tasks at once without restarting.
        app.write_settings(json!({ "tasks": { "show_done": true } }));
        assert_titles_in_order(&mut app, &["Done item"]);

        app.select_filter(FILTER_ALL);
        assert_titles_in_order(&mut app, &["Open item", "Done item"]);

        app.quit_cleanly();
        trace.assert_no_errors();
    });
}

#[test]
fn vietnamese_catalog_is_complete_and_used_in_ui_and_menus() {
    capture_logs(|trace| {
        let mut app = RunningApp::boot();

        // 1. Both app and extension Vietnamese catalogs are complete and valid.
        assert_en_vi_catalog_complete(&mut app.cx, "app", "");
        assert_en_vi_catalog_complete(&mut app.cx, "tasks", "extensions/tasks");

        // 2. Capture visible English UI strings from the tasks extension catalog.
        let (_, _, en_tasks) = read_catalog("extensions/tasks", "en");
        let (_, _, vi_tasks) = read_catalog("extensions/tasks", "vi");
        let en_lines = app.rendered_lines();
        assert!(
            !en_lines
                .iter()
                .any(|line| line.starts_with("tasks.") || line.starts_with("app.")),
            "no raw translation keys may appear in English UI: {en_lines:#?}"
        );

        let visible_translated_keys: Vec<(&str, &str, &str)> = static_catalog_strings(&en_tasks)
            .into_iter()
            .filter_map(|(key, en_text)| {
                let vi_text = vi_tasks.get(key)?.as_str()?;
                if vi_text != en_text && en_lines.iter().any(|line| line == en_text) {
                    Some((key, en_text, vi_text))
                } else {
                    None
                }
            })
            .collect();
        assert!(
            visible_translated_keys.len() >= 3,
            "expected at least 3 visible translatable extension strings in English UI; found {visible_translated_keys:?} in {en_lines:#?}"
        );

        // 3. Switch locale to Vietnamese via settings.json and verify menus + UI switch live.
        let warnings_before = trace.warnings().len();
        app.write_settings(json!({ "language": { "locale": "vi" } }));
        app.cx.read(|cx| {
            assert_eq!(yard_i18n::locale(cx).as_str(), "vi");
        });

        let vi_menus = app
            .cx
            .read(|cx| cx.get_menus().expect("GPUI test platform exposes menus"));
        let vi_menu_names: Vec<&str> = vi_menus.iter().map(|menu| menu.name.as_ref()).collect();
        #[cfg(target_os = "macos")]
        assert_eq!(
            vi_menu_names,
            ["Pocket Tasks", "Tệp", "Sửa", "Xem", "Window"],
            "Vietnamese menus must use locales/vi.json while keeping macOS \"Window\""
        );
        #[cfg(not(target_os = "macos"))]
        assert_eq!(
            vi_menu_names,
            ["Pocket Tasks", "Tệp", "Sửa", "Xem", "Cửa sổ"],
            "Vietnamese menus must use locales/vi.json"
        );

        let vi_lines = app.rendered_lines();
        assert!(
            !vi_lines
                .iter()
                .any(|line| line.starts_with("tasks.") || line.starts_with("app.")),
            "no raw translation keys may appear in Vietnamese UI: {vi_lines:#?}"
        );
        for (key, en_text, vi_text) in &visible_translated_keys {
            assert!(
                vi_lines.iter().any(|line| line == vi_text),
                "after switching to Vietnamese, tasks.{key} must render {vi_text:?} (replacing {en_text:?}); rendered: {vi_lines:#?}"
            );
        }

        let new_warnings = &trace.warnings()[warnings_before..];
        assert!(
            new_warnings.is_empty(),
            "switching to Vietnamese must not log missing-translation warnings: {new_warnings:#?}"
        );

        app.quit_cleanly();
        trace.assert_no_errors();
    });
}

#[test]
fn close_guard_prompts_only_with_unsaved_text_on_close_and_quit() {
    capture_logs(|trace| {
        // A. Without unsaved text: window is not marked edited and closes with no prompt.
        {
            let mut app = RunningApp::boot();
            assert!(!app.is_edited(), "fresh window must not be marked edited");
            app.request_close();
            assert!(
                !app.cx.has_pending_prompt(),
                "closing without unsaved text must not prompt"
            );
            assert!(
                app.cx.windows().is_empty(),
                "window must close immediately without unsaved text"
            );
            app.quit_cleanly();
        }

        // B. With unsaved text on close: window is marked edited, Cancel keeps it open,
        // Discard closes it.
        {
            let mut app = RunningApp::boot();
            app.type_input("Unsaved draft");
            assert!(
                app.is_edited(),
                "unsaved text in the input must mark the window edited"
            );

            app.request_close();
            assert!(
                app.cx.has_pending_prompt(),
                "closing with unsaved text must ask whether to discard it"
            );
            assert_eq!(app.cx.windows().len(), 1);

            app.answer_prompt("Keep Draft");
            assert!(!app.cx.has_pending_prompt());
            assert_eq!(
                app.cx.windows().len(),
                1,
                "cancelling the discard prompt must keep the window open"
            );
            assert!(app.is_edited());

            app.request_close();
            assert!(app.cx.has_pending_prompt());
            app.answer_prompt("Discard");
            assert!(!app.cx.has_pending_prompt());
            assert!(
                app.cx.windows().is_empty(),
                "discarding must allow the window to close"
            );
            app.quit_cleanly();
        }

        // C. Submitting the text clears the edited flag so closing asks no prompt.
        {
            let mut app = RunningApp::boot();
            app.type_input("Will submit");
            assert!(app.is_edited());
            app.press_enter();
            app.wait_until("submitted task saved and edited cleared", |app| {
                app.db_tasks().len() == 1 && !app.is_edited()
            });
            app.request_close();
            assert!(
                !app.cx.has_pending_prompt(),
                "closing after submitting the text must not prompt"
            );
            assert!(app.cx.windows().is_empty());
            app.quit_cleanly();
        }

        // D. With unsaved text on Quit: Cancel keeps the window open, Discard allows the quit.
        {
            let mut app = RunningApp::boot();
            app.type_input("Unsaved before quit");
            assert!(app.is_edited());
            let previous_quits = completed_quit_count(trace);

            app.dispatch_quit();
            assert!(
                app.cx.has_pending_prompt(),
                "quitting with unsaved text must ask whether to discard it"
            );
            assert_eq!(app.cx.windows().len(), 1);

            app.answer_prompt("Keep Draft");
            assert!(!app.cx.has_pending_prompt());
            assert_eq!(
                app.cx.windows().len(),
                1,
                "cancelling quit prompt must keep the window open"
            );
            assert_eq!(completed_quit_count(trace), previous_quits);

            app.dispatch_quit();
            assert!(app.cx.has_pending_prompt());
            app.answer_prompt("Discard");
            assert!(!app.cx.has_pending_prompt());
            // GPUI's test platform does not terminate the app or remove its windows on Quit.
            assert_eq!(
                completed_quit_count(trace),
                previous_quits + 1,
                "discarding on quit must let the shell commit the quit request"
            );
            app.quit_cleanly();
        }

        trace.assert_no_errors();
    });
}

#[test]
fn tray_sets_two_menu_items_and_show_reopens_closed_window() {
    capture_logs(|trace| {
        let mut app = RunningApp::boot();

        assert!(
            app.tray_backend.icon_size().is_some(),
            "Pocket Tasks must set a valid PNG tray icon on startup"
        );

        let snapshot = app.tray_backend.menu_snapshot();
        let actions: Vec<(usize, &str, &str, bool)> = snapshot
            .iter()
            .enumerate()
            .filter_map(|(index, item)| match item {
                TrayMenuItemSnapshot::Action {
                    label,
                    action_name,
                    disabled,
                    ..
                } => Some((index, label.as_str(), action_name.as_str(), *disabled)),
                _ => None,
            })
            .collect();
        assert_eq!(
            actions.len(),
            2,
            "tray menu must have exactly two action items (Show Pocket Tasks, Quit), got: {snapshot:#?}"
        );
        assert_eq!(actions[0].1, "Show Pocket Tasks");
        assert_eq!(actions[0].2, "yard::ShowApp");
        assert!(!actions[0].3, "\"Show Pocket Tasks\" must be enabled");
        assert_eq!(actions[1].1, "Quit");
        assert_eq!(actions[1].2, "yard::Quit");
        assert!(!actions[1].3, "\"Quit\" must be enabled");

        let show_index = actions[0].0;
        let quit_index = actions[1].0;

        // Add a task, close the window (app stays alive via keep-alive), then reopen via tray.
        app.add_by_button("Persisted across tray reopen");
        // TestPlatform retains a stale active window unless it is deactivated before closing.
        app.visual().deactivate_window();
        app.cx.run_until_parked();
        app.request_close();
        assert!(
            app.cx.windows().is_empty(),
            "closing the window leaves zero open windows while the tray keeps the app running"
        );

        app.tray_backend.simulate_menu(&[show_index]);
        app.cx.run_until_parked();
        assert_eq!(
            app.cx.windows().len(),
            1,
            "activating \"Show Pocket Tasks\" from the tray must reopen the window"
        );

        app.attach_reopened_window();
        app.wait_until("reopened window loads saved tasks", |app| {
            app.visible_row_count() == 1
                && app
                    .rendered_lines()
                    .iter()
                    .any(|line| line == "Persisted across tray reopen")
        });

        let previous_quits = completed_quit_count(trace);
        app.tray_backend.simulate_menu(&[quit_index]);
        app.cx.run_until_parked();
        assert_eq!(
            completed_quit_count(trace),
            previous_quits + 1,
            "activating \"Quit\" from the tray must let the shell commit the quit request"
        );

        app.quit_cleanly();
        trace.assert_no_errors();
    });
}

#[test]
fn failed_write_keeps_list_and_shows_status_line() {
    capture_logs(|trace| {
        let mut app = RunningApp::boot();
        app.add_by_button("Existing task");
        assert_titles_in_order(&mut app, &["Existing task"]);
        assert!(
            app.try_bounds(SEL_STATUS).is_none(),
            "no error status line should be shown before a failure"
        );

        app.install_fail_insert_trigger();
        let before_lines = app.rendered_lines();

        app.type_input("Will fail");
        app.click(SEL_ADD);
        app.wait_until("error status line shown after failed write", |app| {
            app.try_bounds(SEL_STATUS).is_some()
        });

        // Existing list stays intact, failed item is not added, and status shows an error.
        assert_titles_in_order(&mut app, &["Existing task"]);
        let stored = app.db_tasks();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].title, "Existing task");

        let after_lines = app.rendered_lines();
        assert!(
            after_lines.iter().any(|line| {
                !line.trim().is_empty() && line != "Will fail" && !before_lines.contains(line)
            }),
            "failed write must display an error message in the status line; before={before_lines:#?}, after={after_lines:#?}"
        );

        app.quit_cleanly();
        trace.assert_no_errors();
    });
}

fn groups_named(trace: &Trace, name: &str) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.name == name)
        .collect()
}

fn group_saved_affected(trace: &Trace, group: &TraceGroup) -> Option<String> {
    trace.lines_in(group).into_iter().find_map(|line| {
        (line.level == tracing::Level::DEBUG && line.message == "saved task changes")
            .then(|| line.fields.get("affected").cloned())
            .flatten()
    })
}

fn tray_actions(app: &RunningApp) -> Vec<(usize, String, String, bool)> {
    app.tray_backend
        .menu_snapshot()
        .into_iter()
        .enumerate()
        .filter_map(|(index, item)| match item {
            TrayMenuItemSnapshot::Action {
                label,
                action_name,
                disabled,
                ..
            } => Some((index, label, action_name, disabled)),
            _ => None,
        })
        .collect()
}

#[derive(Debug)]
struct StatusAnnouncement {
    role: Role,
    live: Option<Live>,
    atomic: bool,
    label: Option<String>,
    value: Option<String>,
}

fn status_announcement_nodes(tree: &gpui::accesskit::TreeUpdate) -> Vec<StatusAnnouncement> {
    tree.nodes
        .iter()
        .filter_map(|(_, node)| {
            let role = node.role();
            (role == Role::Alert || role == Role::Status).then(|| StatusAnnouncement {
                role,
                live: node.live(),
                atomic: node.is_live_atomic(),
                label: node.label().map(str::to_owned),
                value: node.value().map(str::to_owned),
            })
        })
        .collect()
}

#[test]
fn overlapping_changes_apply_in_order_without_dropping_any() {
    capture_logs(|trace| {
        let mut app = RunningApp::boot();

        // 1. Two rapid adds via Add button while the first write waits on the SQLite write lock.
        {
            let lock = app.hold_write_lock();
            app.type_input("Queued add one");
            app.click(SEL_ADD);
            app.type_input("Queued add two");
            app.click(SEL_ADD);
            assert!(
                app.db_tasks().is_empty(),
                "writes must stay blocked until the SQLite write lock is released"
            );
            lock.release();
        }
        app.wait_until("both queued button adds saved in order", |app| {
            app.db_tasks().len() == 2 && app.visible_row_count() == 2
        });
        assert_titles_in_order(&mut app, &["Queued add one", "Queued add two"]);

        // 2. Pressing Enter to submit a second task while an earlier write is still running.
        {
            let lock = app.hold_write_lock();
            app.type_input("Slow enter one");
            app.press_enter();
            app.type_input("Slow enter two");
            app.press_enter();
            assert_eq!(
                app.db_tasks().len(),
                2,
                "both Enter-submitted writes must still be pending while lock is held"
            );
            lock.release();
        }
        app.wait_until("both Enter-submitted tasks saved in order", |app| {
            app.db_tasks().len() == 4 && app.visible_row_count() == 4
        });
        assert_titles_in_order(
            &mut app,
            &[
                "Queued add one",
                "Queued add two",
                "Slow enter one",
                "Slow enter two",
            ],
        );
        let stored = app.db_tasks();
        assert!(
            stored
                .windows(2)
                .all(|pair| pair[0].position < pair[1].position),
            "queued adds must preserve strict insertion order: {stored:#?}"
        );
        assert!(
            !app.is_edited(),
            "input must be clear after both queued Enter submits finish"
        );

        // 3. Toggle then delete before the first write finishes: both apply in order.
        let toggles_before = groups_named(trace, "pocket-tasks-toggle").len();
        let deletes_before = groups_named(trace, "pocket-tasks-delete").len();
        {
            let lock = app.hold_write_lock();
            app.toggle_row(0);
            app.delete_row(0);
            assert_eq!(
                app.db_tasks().len(),
                4,
                "toggle and delete must wait on the held SQLite write lock"
            );
            lock.release();
        }
        app.wait_until("queued toggle then delete both applied", |app| {
            app.db_tasks().len() == 3
                && app.visible_row_count() == 3
                && groups_named(trace, "pocket-tasks-toggle")
                    .get(toggles_before)
                    .and_then(|group| group_saved_affected(trace, group))
                    .is_some()
                && groups_named(trace, "pocket-tasks-delete")
                    .get(deletes_before)
                    .and_then(|group| group_saved_affected(trace, group))
                    .is_some()
        });
        assert_titles_in_order(
            &mut app,
            &["Queued add two", "Slow enter one", "Slow enter two"],
        );
        let toggle_group = groups_named(trace, "pocket-tasks-toggle")
            .into_iter()
            .nth(toggles_before)
            .expect("toggle group emitted");
        let delete_group = groups_named(trace, "pocket-tasks-delete")
            .into_iter()
            .nth(deletes_before)
            .expect("delete group emitted");
        assert_eq!(
            toggle_group.fields.get("done").map(String::as_str),
            Some("true"),
            "toggle before delete must mark the task done first: {toggle_group:#?}"
        );
        assert_eq!(
            group_saved_affected(trace, &toggle_group).as_deref(),
            Some("1"),
            "toggle must run before delete so it updates the existing row: {toggle_group:#?}"
        );
        assert_eq!(
            group_saved_affected(trace, &delete_group).as_deref(),
            Some("1"),
            "delete must run after toggle and remove the row: {delete_group:#?}"
        );

        app.quit_cleanly();
        trace.assert_no_errors();
    });
}

#[test]
fn rapid_toggle_decides_next_state_from_current_state_when_applied() {
    capture_logs(|trace| {
        let mut app = RunningApp::boot();
        app.add_by_button("Flip twice");
        assert!(!app.db_tasks()[0].done);

        let toggles_before = groups_named(trace, "pocket-tasks-toggle").len();
        {
            let lock = app.hold_write_lock();
            // Both clicks fire while the UI still renders the task unchecked.
            app.toggle_row(0);
            app.toggle_row(0);
            assert!(
                !app.db_tasks()[0].done,
                "first toggle must still be blocked on the held SQLite write lock"
            );
            lock.release();
        }

        app.wait_until("both queued toggles completed", |_| {
            let groups = groups_named(trace, "pocket-tasks-toggle");
            groups.len() >= toggles_before + 2
                && group_saved_affected(trace, &groups[toggles_before]).is_some()
                && group_saved_affected(trace, &groups[toggles_before + 1]).is_some()
        });
        app.settle_briefly();

        let groups = groups_named(trace, "pocket-tasks-toggle");
        assert_eq!(
            groups[toggles_before]
                .fields
                .get("done")
                .map(String::as_str),
            Some("true"),
            "first queued toggle must flip open -> done: {:#?}",
            groups[toggles_before]
        );
        assert_eq!(
            groups[toggles_before + 1]
                .fields
                .get("done")
                .map(String::as_str),
            Some("false"),
            "second queued toggle must read the updated state and flip done -> open: {:#?}",
            groups[toggles_before + 1]
        );

        let stored = app.db_tasks();
        assert_eq!(stored.len(), 1);
        assert!(
            !stored[0].done,
            "two rapid toggles on an open task must end open, not stay done: {stored:#?}"
        );

        app.select_filter(FILTER_DONE);
        assert_eq!(
            app.visible_row_count(),
            0,
            "Done filter must be empty after two rapid toggles return the task to open"
        );
        app.select_filter(FILTER_OPEN);
        assert_titles_in_order(&mut app, &["Flip twice"]);

        app.quit_cleanly();
        trace.assert_no_errors();
    });
}

#[test]
fn failed_write_keeps_draft_and_clears_status_on_retry() {
    capture_logs(|trace| {
        let mut app = RunningApp::boot();
        app.add_by_button("Existing task");
        assert_titles_in_order(&mut app, &["Existing task"]);
        assert!(app.try_bounds(SEL_STATUS).is_none());

        app.install_fail_insert_trigger();
        app.type_input("Retry draft");
        app.click(SEL_ADD);
        app.wait_until("error status shown and draft restored", |app| {
            app.try_bounds(SEL_STATUS).is_some() && app.is_edited()
        });

        // Exact localized English status, kept draft in field, and unchanged DB contents.
        let en_lines = app.rendered_lines();
        assert!(
            en_lines
                .iter()
                .any(|line| line == "Could not save changes."),
            "failed write must show exact English status \"Could not save changes.\"; lines={en_lines:#?}"
        );
        assert!(
            en_lines.iter().any(|line| line == "Retry draft"),
            "failed write must keep the unsaved title in the input field; lines={en_lines:#?}"
        );
        assert!(
            app.is_edited(),
            "restored draft after failed write must mark the window edited"
        );
        assert_titles_in_order(&mut app, &["Existing task"]);
        let stored = app.db_tasks();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].title, "Existing task");

        // Exact localized Vietnamese status while the error is active.
        app.write_settings(json!({ "language": { "locale": "vi" } }));
        let vi_lines = app.rendered_lines();
        assert!(
            vi_lines
                .iter()
                .any(|line| line == "Không thể lưu thay đổi."),
            "failed write must show exact Vietnamese status \"Không thể lưu thay đổi.\"; lines={vi_lines:#?}"
        );
        app.write_settings(json!({ "language": { "locale": "en" } }));

        // Remove the failure trigger and retry without retyping; the kept draft saves and clears status.
        app.remove_fail_insert_trigger();
        app.click(SEL_ADD);
        app.wait_until("retry saves kept draft and clears error status", |app| {
            app.db_tasks().len() == 2 && app.try_bounds(SEL_STATUS).is_none()
        });

        assert_titles_in_order(&mut app, &["Existing task", "Retry draft"]);
        let stored = app.db_tasks();
        let titles: Vec<&str> = stored.iter().map(|task| task.title.as_str()).collect();
        assert_eq!(titles, ["Existing task", "Retry draft"]);
        assert!(
            !app.is_edited(),
            "successful retry must clear the input and edited flag"
        );
        let cleared_lines = app.rendered_lines();
        assert!(
            !cleared_lines
                .iter()
                .any(|line| line == "Could not save changes."),
            "successful retry must clear the error status message; lines={cleared_lines:#?}"
        );

        app.quit_cleanly();
        trace.assert_no_errors();
    });
}

#[test]
fn failed_write_status_is_exposed_to_accessibility() {
    capture_logs(|trace| {
        let mut app = RunningApp::boot();
        let initial_tree = app.a11y_feedback_snapshot();
        assert!(
            status_announcement_nodes(&initial_tree).is_empty(),
            "healthy boot must not expose an error alert/status node: {initial_tree:#?}"
        );

        app.install_fail_insert_trigger();
        app.type_input("Accessible failure");
        app.click(SEL_ADD);
        app.wait_until("error status rendered", |app| {
            app.try_bounds(SEL_STATUS).is_some()
        });

        let en_tree = app.a11y_feedback_snapshot();
        let en_nodes = status_announcement_nodes(&en_tree);
        assert!(
            en_nodes.iter().any(|node| {
                (node.role == Role::Alert || node.role == Role::Status)
                    && matches!(node.live, Some(Live::Assertive | Live::Polite))
                    && node.atomic
                    && node.label.as_deref() == Some("Could not save changes.")
                    && node.value.as_deref() == Some("Could not save changes.")
            }),
            "failed write status must be exposed as an atomic live Alert/Status node with exact English text; nodes={en_nodes:#?}, tree={en_tree:#?}"
        );

        // Switching locale updates the accessible announcement text as well.
        app.write_settings(json!({ "language": { "locale": "vi" } }));
        let vi_tree = app.a11y_feedback_snapshot();
        let vi_nodes = status_announcement_nodes(&vi_tree);
        assert!(
            vi_nodes.iter().any(|node| {
                (node.role == Role::Alert || node.role == Role::Status)
                    && matches!(node.live, Some(Live::Assertive | Live::Polite))
                    && node.atomic
                    && node.label.as_deref() == Some("Không thể lưu thay đổi.")
                    && node.value.as_deref() == Some("Không thể lưu thay đổi.")
            }),
            "failed write status must update its accessible Alert/Status text in Vietnamese; nodes={vi_nodes:#?}, tree={vi_tree:#?}"
        );

        // A successful retry removes the accessible alert/status node.
        app.remove_fail_insert_trigger();
        app.click(SEL_ADD);
        app.wait_until("retry clears error status", |app| {
            app.db_tasks().len() == 1 && app.try_bounds(SEL_STATUS).is_none()
        });
        let cleared_tree = app.a11y_feedback_snapshot();
        assert!(
            status_announcement_nodes(&cleared_tree).is_empty(),
            "clearing the error status on retry must remove the accessible alert/status node: {cleared_tree:#?}"
        );

        app.quit_cleanly();
        trace.assert_no_errors();
    });
}

#[test]
fn closing_last_window_and_quitting_wait_for_held_write_and_keep_window_on_failure() {
    capture_logs(|trace| {
        // A. Closing the last window waits for a held write (no discard prompt for a submitted task).
        {
            let mut app = RunningApp::boot();
            let lock = app.hold_write_lock();
            app.type_input("Commit before last close");
            app.click(SEL_ADD);
            assert!(
                !app.is_edited(),
                "a title already submitted must not be treated as an unsaved draft"
            );

            app.request_close();
            app.pump_while_locked();
            assert!(
                !app.cx.has_pending_prompt(),
                "submitted title must not trigger a discard prompt on close"
            );
            assert_eq!(
                app.cx.windows().len(),
                1,
                "closing the last window must wait while a write is still in flight"
            );
            assert!(app.db_tasks().is_empty());

            lock.release();
            app.wait_until("last window closes once held write commits", |app| {
                app.cx.windows().is_empty() && app.db_tasks().len() == 1
            });
            assert_eq!(app.db_tasks()[0].title, "Commit before last close");
            app.quit_cleanly();
        }

        // B. Quitting waits for a held write before committing quit.
        {
            let mut app = RunningApp::boot();
            app.add_by_button("Toggle before quit");
            let previous_quits = completed_quit_count(trace);

            let lock = app.hold_write_lock();
            app.toggle_row(0);
            app.dispatch_quit();
            app.pump_while_locked();
            assert!(!app.cx.has_pending_prompt());
            assert_eq!(
                completed_quit_count(trace),
                previous_quits,
                "quitting must wait while a queued write is still held"
            );
            assert!(!app.db_tasks()[0].done);

            lock.release();
            app.wait_until("quit commits once held write finishes", |app| {
                completed_quit_count(trace) == previous_quits + 1 && app.db_tasks()[0].done
            });
            app.quit_cleanly();
        }

        // C. Discarding a new unsaved draft while an earlier submitted write is held still waits
        // for the submitted write before closing.
        {
            let mut app = RunningApp::boot();
            let lock = app.hold_write_lock();
            app.type_input("Already submitted task");
            app.click(SEL_ADD);
            app.type_input("New unsaved draft");
            assert!(app.is_edited());

            app.request_close();
            assert!(app.cx.has_pending_prompt());
            app.answer_prompt("Discard");
            app.pump_while_locked();
            assert_eq!(
                app.cx.windows().len(),
                1,
                "discarding a new draft must still wait for the already-submitted write"
            );

            lock.release();
            app.wait_until(
                "window closes after submitted write commits while draft is discarded",
                |app| app.cx.windows().is_empty() && app.db_tasks().len() == 1,
            );
            assert_eq!(app.db_tasks()[0].title, "Already submitted task");
            app.quit_cleanly();
        }

        // D. A failed write during last-window close keeps the window open with its status and draft.
        {
            let mut app = RunningApp::boot();
            app.install_fail_insert_trigger();
            let lock = app.hold_write_lock();
            app.type_input("Fail on last close");
            app.press_enter();
            app.request_close();
            app.pump_while_locked();
            assert!(!app.cx.has_pending_prompt());
            assert_eq!(app.cx.windows().len(), 1);

            lock.release();
            app.wait_until("failed write shows error status during close", |app| {
                app.try_bounds(SEL_STATUS).is_some()
            });
            app.settle_briefly();

            assert_eq!(
                app.cx.windows().len(),
                1,
                "a failed write must keep the last window open"
            );
            assert!(app.is_edited(), "failed write must restore the draft");
            let lines = app.rendered_lines();
            assert!(
                lines.iter().any(|line| line == "Could not save changes."),
                "kept window must display the write error status: {lines:#?}"
            );
            assert!(
                lines.iter().any(|line| line == "Fail on last close"),
                "kept window must retain the unsaved draft: {lines:#?}"
            );
            assert!(app.db_tasks().is_empty());
            app.quit_cleanly();
        }

        // E. A failed write during Quit keeps the window open and does not commit quit.
        {
            let mut app = RunningApp::boot();
            app.install_fail_insert_trigger();
            let previous_quits = completed_quit_count(trace);
            let lock = app.hold_write_lock();
            app.type_input("Fail on quit");
            app.click(SEL_ADD);
            app.dispatch_quit();
            app.pump_while_locked();
            assert!(!app.cx.has_pending_prompt());
            assert_eq!(completed_quit_count(trace), previous_quits);

            lock.release();
            app.wait_until("failed write shows error status during quit", |app| {
                app.try_bounds(SEL_STATUS).is_some()
            });
            app.settle_briefly();

            assert_eq!(
                app.cx.windows().len(),
                1,
                "a failed write during quit must keep the window open"
            );
            assert_eq!(
                completed_quit_count(trace),
                previous_quits,
                "a failed write must abort quit instead of committing it"
            );
            assert!(app.is_edited());
            let lines = app.rendered_lines();
            assert!(
                lines.iter().any(|line| line == "Could not save changes."),
                "kept window after failed quit must show error status: {lines:#?}"
            );
            assert!(
                lines.iter().any(|line| line == "Fail on quit"),
                "kept window after failed quit must retain the draft: {lines:#?}"
            );
            assert!(app.db_tasks().is_empty());
            app.quit_cleanly();
        }

        trace.assert_no_errors();
    });
}

#[test]
fn close_prompt_wording_and_escape_cancel_work_in_english_and_vietnamese() {
    capture_logs(|trace| {
        let cases = [
            (
                "en",
                "New task",
                "Discard the unsaved task?",
                "Discard",
                "Keep Draft",
            ),
            (
                "vi",
                "Công việc mới",
                "Bỏ bản nháp chưa lưu?",
                "Bỏ bản nháp",
                "Giữ bản nháp",
            ),
        ];

        for (locale, expected_input_label, expected_message, expected_discard, expected_keep) in
            cases
        {
            let mut app = RunningApp::boot_with_settings(json!({
                "language": { "locale": locale }
            }));
            app.cx.update(install_prompt_renderer);

            let idle_lines = app.rendered_lines();
            assert!(
                idle_lines.iter().any(|line| line == expected_input_label),
                "locale {locale:?} must render input label {expected_input_label:?}; lines={idle_lines:#?}"
            );

            app.type_input("Draft to keep");
            assert!(app.is_edited());

            // 1. With no cancel-role answer, Escape dismisses the drawn prompt without an answer.
            app.request_close();
            assert!(
                app.has_active_prompt(),
                "close with draft must open rendered prompt in locale {locale:?}"
            );
            let prompt_lines = app.rendered_lines();
            for expected in [expected_message, expected_discard, expected_keep] {
                assert!(
                    prompt_lines.iter().any(|line| line == expected),
                    "prompt in locale {locale:?} must render {expected:?}; lines={prompt_lines:#?}"
                );
            }

            let before_escape = trace.lines().len();
            app.press_key_in(app.window, "escape");
            assert!(
                !app.has_active_prompt(),
                "escape must dismiss the close prompt in locale {locale:?}"
            );
            assert_eq!(
                app.cx.windows().len(),
                1,
                "escape must keep the window open in locale {locale:?}"
            );
            assert!(app.is_edited(), "escape must preserve the unsaved draft");
            assert!(
                trace.lines()[before_escape..].iter().any(|line| {
                    line.level == tracing::Level::INFO && line.message == "no answer"
                }),
                "escape in locale {locale:?} must dismiss the drawn prompt without an answer; lines={:#?}",
                &trace.lines()[before_escape..]
            );

            // 2. Dismissing the drawn quit prompt without an answer also cancels quit.
            let previous_quits = completed_quit_count(trace);
            app.dispatch_quit();
            assert!(
                app.has_active_prompt(),
                "quit with draft must open rendered prompt in locale {locale:?}"
            );
            let before_quit_escape = trace.lines().len();
            app.press_key_in(app.window, "escape");
            assert!(!app.has_active_prompt());
            assert_eq!(app.cx.windows().len(), 1);
            assert_eq!(
                completed_quit_count(trace),
                previous_quits,
                "escape on quit prompt must cancel quit in locale {locale:?}"
            );
            assert!(
                trace.lines()[before_quit_escape..].iter().any(|line| {
                    line.level == tracing::Level::INFO && line.message == "no answer"
                }),
                "escape on quit prompt in locale {locale:?} must dismiss without an answer; lines={:#?}",
                &trace.lines()[before_quit_escape..]
            );

            app.quit_cleanly();
        }

        trace.assert_no_errors();
    });
}

#[test]
fn tray_show_activates_live_window() {
    capture_logs(|trace| {
        let mut app = RunningApp::boot();
        app.add_by_button("Live tray task");

        let actions = tray_actions(&app);
        assert_eq!(actions.len(), 2);
        assert_eq!(actions[0].1, "Show Pocket Tasks");
        assert_eq!(actions[0].2, "yard::ShowApp");
        assert_eq!(actions[1].1, "Quit");
        assert_eq!(actions[1].2, "yard::Quit");
        let show_index = actions[0].0;

        let original_window: AnyWindowHandle = app.window.into();
        app.visual().deactivate_window();
        app.cx.run_until_parked();
        assert_eq!(
            app.cx.read(|cx| cx.active_window()),
            None,
            "window must be inactive before triggering tray Show"
        );
        assert_eq!(app.cx.windows().len(), 1);

        app.tray_backend.simulate_menu(&[show_index]);
        app.cx.run_until_parked();
        assert_eq!(
            app.cx.windows().len(),
            1,
            "tray Show with a live window must not open a duplicate window"
        );
        assert_eq!(
            app.cx.windows()[0],
            original_window,
            "tray Show must keep the existing live window"
        );
        assert_eq!(
            app.cx.read(|cx| cx.active_window()),
            Some(original_window),
            "tray Show must activate the live window via yard_shell::activate_window"
        );

        app.visual().deactivate_window();
        app.cx.run_until_parked();
        assert_eq!(
            app.cx.read(|cx| cx.active_window()),
            None,
            "window must be inactive before clicking the tray icon"
        );
        app.tray_backend.simulate_activate();
        app.cx.run_until_parked();
        assert_eq!(
            app.cx.windows().len(),
            1,
            "clicking the tray icon with a live window must not open a duplicate window"
        );
        assert_eq!(
            app.cx.windows()[0],
            original_window,
            "clicking the tray icon must keep the existing live window"
        );
        assert_eq!(
            app.cx.read(|cx| cx.active_window()),
            Some(original_window),
            "clicking the tray icon must show and activate the live window"
        );

        app.quit_cleanly();
        trace.assert_no_errors();
    });
}

#[test]
fn tray_show_reopens_when_no_window_is_open_and_labels_follow_locale() {
    capture_logs(|trace| {
        let mut app = RunningApp::boot();
        app.add_by_button("Reopened tray task");

        // Tray menu labels follow locale changes.
        app.write_settings(json!({ "language": { "locale": "vi" } }));
        let vi_actions = tray_actions(&app);
        assert_eq!(vi_actions.len(), 2);
        assert_eq!(vi_actions[0].1, "Hiện Pocket Tasks");
        assert_eq!(vi_actions[0].2, "yard::ShowApp");
        assert_eq!(vi_actions[1].1, "Thoát");
        assert_eq!(vi_actions[1].2, "yard::Quit");

        // Close the live window so zero windows remain, then reopen via tray Show.
        app.visual().deactivate_window();
        app.cx.run_until_parked();
        app.request_close();
        assert!(
            app.cx.windows().is_empty(),
            "closing the live window must leave zero windows"
        );

        app.tray_backend.simulate_menu(&[vi_actions[0].0]);
        app.cx.run_until_parked();
        assert_eq!(
            app.cx.windows().len(),
            1,
            "tray Show with zero windows must reopen a window"
        );
        app.attach_reopened_window();
        app.wait_until("reopened window displays persisted task", |app| {
            app.visible_row_count() == 1
                && app
                    .rendered_lines()
                    .iter()
                    .any(|line| line == "Reopened tray task")
        });

        app.quit_cleanly();
        trace.assert_no_errors();
    });
}

#[test]
fn focus_stays_on_task_checkbox_after_earlier_task_is_deleted() {
    capture_logs(|trace| {
        let mut app = RunningApp::boot();
        app.add_by_button("First task");
        app.add_by_button("Second task");
        app.add_by_button("Third task");
        assert_titles_in_order(&mut app, &["First task", "Second task", "Third task"]);

        let w1 = app.window;
        let w2 = app.open_second_window();

        // Focus "Second task"'s checkbox in w1 via Tab from the input field:
        // Input -> Add -> Filter (Clear done is disabled) -> Row 0 checkbox -> Row 0 delete -> Row 1 checkbox.
        app.activate_window(w1);
        app.click_in(w1, SEL_INPUT);
        for _ in 0..5 {
            app.press_key_in(w1, "tab");
        }
        let focused_before = app
            .focused_handle(w1)
            .expect("Second task checkbox must be focused in window 1");

        // Pressing Space proves focus is specifically on "Second task"'s checkbox.
        app.press_key_in(w1, "space");
        app.wait_until("Space toggles Second task done", |app| {
            let tasks = app.db_tasks();
            tasks.len() == 3 && !tasks[0].done && tasks[1].done && !tasks[2].done
        });

        // Delete the earlier row ("First task") from the second window.
        app.activate_window(w2);
        app.draw_window(w2);
        app.click_in(w2, "tasks-delete-0");
        app.wait_until("First task deleted from second window", |app| {
            let tasks = app.db_tasks();
            tasks.len() == 2 && tasks[0].title == "Second task" && tasks[1].title == "Third task"
        });

        // Redraw and reactivate w1: focus must stay on "Second task"'s checkbox even though its
        // visible index moved from 1 to 0.
        app.draw_window(w1);
        app.activate_window(w1);
        let focused_after = app
            .focused_handle(w1)
            .expect("focus must remain on a control after earlier row deletion");
        assert_eq!(
            focused_after, focused_before,
            "focus handle must stay on Second task's checkbox after First task is deleted"
        );

        // Pressing Space again must toggle "Second task" (not "Third task" or nothing).
        app.press_key_in(w1, "space");
        app.wait_until("Space toggles Second task back to open", |app| {
            let tasks = app.db_tasks();
            tasks.len() == 2 && !tasks[0].done && !tasks[1].done
        });

        app.quit_cleanly();
        trace.assert_no_errors();
    });
}

#[test]
fn delete_buttons_have_task_named_accessible_labels_and_short_tooltips() {
    capture_logs(|trace| {
        let mut app = RunningApp::boot();
        app.add_by_button("Buy milk");
        app.add_by_button("Walk the dog");
        let tasks = app.db_tasks();
        assert_eq!(tasks.len(), 2);
        let id_0 = tasks[0].id;
        let id_1 = tasks[1].id;
        let delete_id_0 = format!("task-delete-{id_0}");
        let delete_id_1 = format!("task-delete-{id_1}");

        // This test leaves AccessKit inactive, so it checks each delete button's
        // localized name through the tasks.delete_named translation lookup.
        AnyWindowHandle::from(app.window)
            .update(&mut app.cx, |_, window, _| {
                assert!(!window.is_a11y_active());
                assert!(window.debug_a11y_tree_json().is_none());
            })
            .expect("query window a11y state");

        for (locale, expected_tip, expected_name_0, expected_name_1) in [
            (
                "en",
                "Delete task",
                "Delete Buy milk",
                "Delete Walk the dog",
            ),
            ("vi", "Xóa việc", "Xóa Buy milk", "Xóa Walk the dog"),
        ] {
            app.write_settings(json!({ "language": { "locale": locale } }));
            app.park_pointer();

            let lines_before = trace.lines().len();
            let unhovered = app.rendered_lines();
            let render_trace = &trace.lines()[lines_before..];

            let lookup_positions: Vec<usize> = render_trace
                .iter()
                .enumerate()
                .filter_map(|(ix, line)| {
                    (line.level == tracing::Level::TRACE
                        && line.message == "translated"
                        && line.fields.get("key").map(String::as_str) == Some("tasks.delete_named"))
                    .then_some(ix)
                })
                .collect();
            assert_eq!(
                lookup_positions.len(),
                2,
                "unhovered render with 2 tasks in {locale:?} must look up tasks.delete_named once per row; trace={render_trace:#?}"
            );

            let button_positions: Vec<(usize, String)> = render_trace
                .iter()
                .enumerate()
                .filter_map(|(ix, line)| {
                    if line.level == tracing::Level::TRACE
                        && line.message == "rendering icon button"
                    {
                        let id = line.fields.get("id")?;
                        if id == &delete_id_0 || id == &delete_id_1 {
                            return Some((ix, id.clone()));
                        }
                    }
                    None
                })
                .collect();
            assert_eq!(
                button_positions.len(),
                2,
                "unhovered render in {locale:?} must render task-keyed delete IconButtons ({delete_id_0:?}, {delete_id_1:?}); trace={render_trace:#?}"
            );
            assert_eq!(button_positions[0].1, delete_id_0);
            assert_eq!(button_positions[1].1, delete_id_1);
            assert!(
                lookup_positions[0] < button_positions[0].0
                    && lookup_positions[1] < button_positions[1].0,
                "each row's tasks.delete_named lookup must precede rendering its delete IconButton in {locale:?}"
            );

            // Verify exact localized accessible names for each task title.
            app.cx.read(|cx| {
                assert_eq!(
                    yard_i18n::t_with(cx, "tasks.delete_named", &[("title", "Buy milk")]).as_str(),
                    expected_name_0,
                    "first delete button accessible name in {locale:?}"
                );
                assert_eq!(
                    yard_i18n::t_with(cx, "tasks.delete_named", &[("title", "Walk the dog")])
                        .as_str(),
                    expected_name_1,
                    "second delete button accessible name in {locale:?}"
                );
            });

            // Neither accessible names nor tooltip text should be visibly drawn while unhovered.
            for hidden in [
                expected_tip,
                expected_name_0,
                expected_name_1,
                "tasks.delete_named",
            ] {
                assert!(
                    !unhovered.iter().any(|line| line == hidden),
                    "unhovered draw in {locale:?} must not render {hidden:?}; lines={unhovered:#?}"
                );
            }

            // Hovering the first delete button shows the concise tooltip without the task title.
            let hovered = app.hover_past_tooltip_delay("tasks-delete-0");
            assert!(
                hovered.iter().any(|line| line == expected_tip),
                "hovering delete button in {locale:?} must show concise tooltip {expected_tip:?}; lines={hovered:#?}"
            );
            assert!(
                !hovered.iter().any(|line| line == expected_name_0),
                "delete button tooltip in {locale:?} must stay concise and omit the task title; lines={hovered:#?}"
            );
        }

        // Deleting the first task keeps the second task's delete button keyed by its task ID.
        app.write_settings(json!({ "language": { "locale": "en" } }));
        app.park_pointer();
        app.delete_row_and_wait(0, "Buy milk");
        let lines_before = trace.lines().len();
        let _ = app.rendered_lines();
        let render_trace = &trace.lines()[lines_before..];
        let remaining_delete_ids: Vec<&str> = render_trace
            .iter()
            .filter_map(|line| {
                (line.level == tracing::Level::TRACE && line.message == "rendering icon button")
                    .then(|| line.fields.get("id").map(String::as_str))
                    .flatten()
                    .filter(|id| id.starts_with("task-delete-"))
            })
            .collect();
        assert_eq!(
            remaining_delete_ids,
            [delete_id_1.as_str()],
            "surviving task's delete button must stay keyed by its database ID after earlier row deletion"
        );

        app.quit_cleanly();
        trace.assert_no_errors();
    });
}
