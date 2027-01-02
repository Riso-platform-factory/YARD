//! Integration tests for `documents` (#70) part A: recent documents and Open Recent.
//!
//! Assumed APIs and test seams in `yard_shell` (kept intentionally small):
//! - `yard_shell::install_recent_documents_for_tests(cx: &mut App)`: hidden test-only
//!   installer (`#[doc(hidden)]`, gated by `cx.is_test()`) enabling the `documents` part
//!   without turning it on automatically in `yard_shell::init`.
//! - `Extension::record_recent_document(&self, cx: &mut App, path: PathBuf)`:
//!   the sole entry point that records a document in the application's recent list
//!   (absolute path of a type claimed by this extension; cap of 20, newest first,
//!   exact duplicates collapse to newest, persisted in `data.sqlite` under the `"yard"`
//!   namespace, raw non-UTF-8 Unix paths preserved verbatim).
//! - `yard_shell::OpenRecent` (`gpui::actions!(yard, [OpenRecent])`, action name
//!   `"yard::OpenRecent"`): File -> Open Recent… and macOS Dock menu action; opens the
//!   Open Recent picker modal (opening a window first if none is open).
//! - `yard_shell::install_dock_menu(cx: &mut App)`: installs the static macOS Dock menu
//!   containing `"Open Recent…"` (`yard::OpenRecent`) via GPUI's `set_dock_menu` (or the
//!   recording seam); no-op on non-macOS.
//! - `yard_shell::recent_documents(cx: &App) -> gpui::Task<Vec<yard_shell::RecentDocument>>`
//!   with `RecentDocument { pub id: u64, pub extension: String, pub path: PathBuf }`:
//!   reads the persisted recent list in newest-first order through the same serialized
//!   database queue as record/clear/remove.
//! - `yard_shell::recent_picker_snapshot(window: &Window, cx: &App) -> Option<RecentPickerSnapshot>`
//!   with `RecentPickerSnapshot { pub items: Vec<RecentPickerItem>, pub clear_label: String }`
//!   and `RecentPickerItem { pub id: u64, pub label: String, pub parent_hint: Option<String> }`,
//!   plus debug selectors `"PICKER-ROW-{index}"` and `"RECENT-PICKER-CLEAR"` on the picker.
//! - `yard_shell::open_recent_document(cx: &mut App, id: u64)` and
//!   `yard_shell::clear_recent_documents(cx: &mut App)`: shell entry points invoked by the
//!   picker (used directly for stale-ID selection, disabled-extension hidden opens,
//!   windowless reopen, and clear-vs-open race tests).
//! - `yard_shell::set_recent_file_checker(cx: &mut App, checker)` with
//!   `RecentFileCheck::{Available, Missing, Unavailable}`: test seam overriding the
//!   off-UI-thread availability check with an async `Fn(PathBuf) -> Pin<Box<dyn Future<Output = RecentFileCheck> + Send>> + Send + Sync + 'static`.
//! - `yard_shell::set_dock_menu_recorder(cx: &mut App, recorder: impl Fn(&[gpui::MenuItem]) + 'static)`:
//!   test seam recording every `set_dock_menu` call made by `yard_shell`.
//! - `yard_shell::set_system_recent_recorder(cx: &mut App, recorder: impl Fn(SystemRecentCall) + 'static)`
//!   with `SystemRecentCall::{Add(PathBuf), Clear}`: test seam recording any call to a system
//!   recent list (including GPUI's `add_recent_document`); must stay empty in this slice.

use futures::channel::oneshot;
use gpui::{
    Action, AnyWindowHandle, App, Menu, MenuItem, PathPromptOptions, TestAppContext,
    VisualTestContext, WindowHandle, WindowOptions, px, size,
};
use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};
use yard_shell::{
    self as shell, DataError, Extension, OpenRecent, RecentFileCheck, RecentPickerSnapshot, Shell,
    SystemRecentCall, rusqlite,
};

type OpenedCalls = Rc<RefCell<Vec<(&'static str, Vec<PathBuf>)>>>;
type DockMenuCalls = Rc<RefCell<Vec<Vec<(String, &'static str)>>>>;
type WindowedDeliveries = Rc<RefCell<Vec<(usize, Vec<PathBuf>)>>>;

fn init_shell_app_without_documents(cx: &mut App, data_file: PathBuf) {
    yard_settings::init(cx);
    yard_i18n::init(cx);
    yard_i18n::set_system_locale_for_tests(cx, Some("en"));
    yard_ui::init(cx);
    yard_ui::bind_text_input_keys(cx);
    shell::init(cx);
    shell::bind_default_keys(cx);
    shell::set_data_file(cx, data_file);
}

fn init_shell_app(cx: &mut App, data_file: PathBuf) {
    init_shell_app_without_documents(cx, data_file);
    shell::install_recent_documents_for_tests(cx);
}

fn register_file_extension(
    cx: &mut App,
    name: &'static str,
    file_types: &[&str],
    calls: &OpenedCalls,
) -> Extension {
    let ext = Extension::new(cx, name).unwrap();
    let calls = calls.clone();
    ext.on_open_files(cx, file_types, move |paths, _| {
        calls.borrow_mut().push((name, paths.to_vec()));
    });
    ext
}

fn draw(window: WindowHandle<Shell>, app: &mut TestAppContext) {
    AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    app.run_until_parked();
}

fn open_window(app: &mut TestAppContext) -> WindowHandle<Shell> {
    let window = {
        let __yard_open =
            app.update(|cx| cx.open_window(WindowOptions::default(), shell::new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        app.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        app.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    app.simulate_window_resize(window.into(), size(px(800.), px(600.)));
    window
        .update(app, |_, window, _| window.activate_window())
        .unwrap();
    draw(window, app);
    window
}

fn open_picker(window: WindowHandle<Shell>, app: &mut TestAppContext) -> RecentPickerSnapshot {
    window
        .update(app, |_, window, cx| {
            window.dispatch_action(Box::new(OpenRecent), cx);
        })
        .unwrap();
    app.run_until_parked();
    draw(window, app);
    app.run_until_parked();
    draw(window, app);
    window
        .update(app, |_, window, cx| {
            shell::recent_picker_snapshot(window, cx)
        })
        .unwrap()
        .expect("OpenRecent must open the Recent Documents picker")
}

fn picker_snapshot(
    window: WindowHandle<Shell>,
    app: &mut TestAppContext,
) -> Option<RecentPickerSnapshot> {
    window
        .update(app, |_, window, cx| {
            shell::recent_picker_snapshot(window, cx)
        })
        .unwrap()
}

fn click_selector(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing debug selector {selector}"));
    visual.simulate_click(bounds.center(), gpui::Modifiers::default());
}

fn press_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = gpui::Keystroke::parse_with_os(key, os)
        .expect("valid keystroke")
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(gpui::KeyUpEvent { keystroke });
}

fn row_selector(index: usize) -> &'static str {
    Box::leak(format!("PICKER-ROW-{index}").into_boxed_str())
}

fn a11y_tree(visual: &mut VisualTestContext) -> gpui::accesskit::TreeUpdate {
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        window.last_a11y_tree_update().expect("a11y update").clone()
    })
}

fn a11y_node(
    tree: &gpui::accesskit::TreeUpdate,
    id: gpui::accesskit::NodeId,
) -> &gpui::accesskit::Node {
    tree.nodes
        .iter()
        .find_map(|(candidate, node)| (*candidate == id).then_some(node))
        .unwrap_or_else(|| panic!("missing AccessKit node {id:?}"))
}

fn a11y_descendants(
    tree: &gpui::accesskit::TreeUpdate,
    parent: gpui::accesskit::NodeId,
) -> Vec<(gpui::accesskit::NodeId, &gpui::accesskit::Node)> {
    let mut out = Vec::new();
    let mut stack: Vec<_> = a11y_node(tree, parent)
        .children()
        .iter()
        .rev()
        .copied()
        .collect();
    while let Some(id) = stack.pop() {
        let current = a11y_node(tree, id);
        out.push((id, current));
        stack.extend(current.children().iter().rev().copied());
    }
    out
}

fn picker_dialog(
    tree: &gpui::accesskit::TreeUpdate,
) -> (gpui::accesskit::NodeId, &gpui::accesskit::Node) {
    let dialogs: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == gpui::accesskit::Role::Dialog)
        .collect();
    assert_eq!(dialogs.len(), 1, "expected one open dialog: {dialogs:?}");
    (dialogs[0].0, &dialogs[0].1)
}

fn picker_input(
    tree: &gpui::accesskit::TreeUpdate,
) -> (gpui::accesskit::NodeId, &gpui::accesskit::Node) {
    let (dialog_id, _) = picker_dialog(tree);
    let inputs: Vec<_> = a11y_descendants(tree, dialog_id)
        .into_iter()
        .filter(|(_, node)| node.role() == gpui::accesskit::Role::TextInput)
        .collect();
    assert_eq!(
        inputs.len(),
        1,
        "expected one query TextInput in the recent documents dialog: {inputs:?}"
    );
    inputs[0]
}

fn picker_option_labels(tree: &gpui::accesskit::TreeUpdate) -> Vec<String> {
    let (dialog_id, _) = picker_dialog(tree);
    let listboxes: Vec<_> = a11y_descendants(tree, dialog_id)
        .into_iter()
        .filter(|(_, node)| node.role() == gpui::accesskit::Role::ListBox)
        .collect();
    if listboxes.is_empty() {
        return Vec::new();
    }
    assert_eq!(listboxes.len(), 1, "expected one listbox in the dialog");
    let (_, listbox) = listboxes[0];
    let mut options: Vec<(usize, String)> = listbox
        .children()
        .iter()
        .map(|id| {
            let option = a11y_node(tree, *id);
            assert_eq!(option.role(), gpui::accesskit::Role::ListBoxOption);
            (
                option.position_in_set().expect("option position_in_set"),
                option.label().expect("option label").to_owned(),
            )
        })
        .collect();
    options.sort_by_key(|(pos, _)| *pos);
    options.into_iter().map(|(_, label)| label).collect()
}

fn picker_selected_option(tree: &gpui::accesskit::TreeUpdate) -> Option<(usize, String)> {
    let (_, input) = picker_input(tree);
    let active_id = input.active_descendant()?;
    let option = a11y_node(tree, active_id);
    assert_eq!(option.role(), gpui::accesskit::Role::ListBoxOption);
    assert_eq!(option.is_selected(), Some(true));
    Some((
        option.position_in_set().expect("selected position_in_set"),
        option.label().expect("selected label").to_owned(),
    ))
}

fn dialog_contains_text(tree: &gpui::accesskit::TreeUpdate, text: &str) -> bool {
    let (dialog_id, dialog) = picker_dialog(tree);
    if dialog.label() == Some(text) || dialog.value() == Some(text) {
        return true;
    }
    a11y_descendants(tree, dialog_id)
        .into_iter()
        .any(|(_, node)| node.label() == Some(text) || node.value() == Some(text))
}

fn clear_button<'a>(
    tree: &'a gpui::accesskit::TreeUpdate,
    label: &str,
) -> (gpui::accesskit::NodeId, &'a gpui::accesskit::Node) {
    let (dialog_id, _) = picker_dialog(tree);
    a11y_descendants(tree, dialog_id)
        .into_iter()
        .find(|(_, node)| {
            node.role() == gpui::accesskit::Role::Button && node.label() == Some(label)
        })
        .unwrap_or_else(|| panic!("missing Clear button labeled {label:?}"))
}

fn replace_query(visual: &mut VisualTestContext, text: &str) {
    let select_all = if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    };
    visual.simulate_keystrokes(select_all);
    visual.simulate_keystrokes("backspace");
    if !text.is_empty() {
        visual.simulate_input(text);
    }
}

fn open_picker_no_pump(window: WindowHandle<Shell>, app: &mut TestAppContext) -> VisualTestContext {
    let mut visual = VisualTestContext::from_window(window.into(), app);
    visual.simulate_accessibility_activation();
    window
        .update(app, |_, window, cx| {
            window.dispatch_action(Box::new(OpenRecent), cx);
        })
        .unwrap();
    // Flush foreground effects (window.defer) without pumping background tasks.
    let _ = a11y_tree(&mut visual);
    let _ = a11y_tree(&mut visual);
    visual
}

fn write_file(path: &Path) -> PathBuf {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, b"document body").unwrap();
    path.to_path_buf()
}

fn lock_database_exclusively(data_file: &Path) -> rusqlite::Connection {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let locker = rusqlite::Connection::open(data_file).unwrap();
    locker
        .busy_timeout(std::time::Duration::from_millis(100))
        .unwrap();
    loop {
        // Leaving WAL mode does not honor SQLite's busy_timeout if the previous app's
        // `yard-data` thread has not finished closing its WAL connection yet.
        let problem = match locker.query_row("PRAGMA journal_mode = DELETE", [], |row| {
            row.get::<_, String>(0)
        }) {
            Ok(mode) if mode.eq_ignore_ascii_case("delete") => {
                match locker.execute_batch("BEGIN EXCLUSIVE;") {
                    Ok(()) => return locker,
                    Err(error)
                        if matches!(
                            error.sqlite_error_code(),
                            Some(
                                rusqlite::ErrorCode::DatabaseBusy
                                    | rusqlite::ErrorCode::DatabaseLocked
                            )
                        ) =>
                    {
                        error.to_string()
                    }
                    Err(error) => {
                        panic!("unexpected SQLite error acquiring exclusive lock: {error}")
                    }
                }
            }
            Ok(mode) => format!("journal_mode stayed {mode:?}"),
            Err(error)
                if matches!(
                    error.sqlite_error_code(),
                    Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
                ) =>
            {
                error.to_string()
            }
            Err(error) => panic!("unexpected SQLite error leaving WAL mode: {error}"),
        };

        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting to exclusively lock {}: {problem}",
            data_file.display()
        );
        thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn menu_signature(menus: &[Menu]) -> Vec<(String, Vec<(String, &'static str)>)> {
    menus
        .iter()
        .map(|menu| {
            let items = menu
                .items
                .iter()
                .map(|item| match item {
                    MenuItem::Action { name, action, .. } => (name.to_string(), action.name()),
                    MenuItem::Separator => (String::new(), "separator"),
                    MenuItem::Submenu(sub) => (sub.name.to_string(), "submenu"),
                    MenuItem::SystemMenu(sys) => (sys.name.to_string(), "system"),
                })
                .collect();
            (menu.name.to_string(), items)
        })
        .collect()
}

fn dock_items_signature(items: &[MenuItem]) -> Vec<(String, &'static str)> {
    items
        .iter()
        .map(|item| match item {
            MenuItem::Action { name, action, .. } => (name.to_string(), action.name()),
            MenuItem::Separator => (String::new(), "separator"),
            MenuItem::Submenu(sub) => (sub.name.to_string(), "submenu"),
            MenuItem::SystemMenu(sys) => (sys.name.to_string(), "system"),
        })
        .collect()
}

fn file_menus() -> Vec<Menu> {
    vec![Menu::new("File").items(vec![
        MenuItem::action("New Window", shell::NewWindow),
        MenuItem::action("Open Recent…", OpenRecent),
        MenuItem::action("Close Window", shell::CloseWindow),
    ])]
}

fn install_window_opener(cx: &mut App, opened: Rc<RefCell<Vec<WindowHandle<Shell>>>>) {
    let opener_list = opened.clone();
    shell::set_window_opener(cx, move |cx| {
        let opener_list = opener_list.clone();
        let task = cx.open_window(WindowOptions::default(), shell::new_shell);
        cx.spawn(async move |cx| {
            let window = task.await.unwrap();
            cx.update(shell::files_ready);
            opener_list.borrow_mut().push(window);
        })
        .detach();
    });
    shell::set_reopen_handler(cx, move |cx| {
        let opened = opened.clone();
        let guard = shell::begin_window_open(cx);
        let task = cx.open_window(WindowOptions::default(), shell::new_shell);
        cx.spawn(async move |cx| {
            let window = task.await.unwrap();
            cx.update(|cx| {
                shell::files_ready(cx);
                guard.settle(cx);
            });
            opened.borrow_mut().push(window);
        })
        .detach();
    });
}

#[gpui::test]
async fn only_explicit_recording_adds_entries(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let docs = tempfile::tempdir().unwrap();
    let dispatched = write_file(&docs.path().join("dispatched.note"));
    let failed_read = write_file(&docs.path().join("failed-read.note"));
    let imported = write_file(&docs.path().join("imported.note"));
    let sensitive = write_file(&docs.path().join("sensitive.note"));
    let recorded = write_file(&docs.path().join("opened.note"));

    let mut app = cx.new_app();
    let calls = OpenedCalls::default();
    let notes = app.update(|cx| {
        init_shell_app(cx, yard_paths::Paths::under(home.path()).data_file());
        let notes = register_file_extension(cx, "notes", &["note"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
        notes
    });
    let _window = open_window(&mut app);

    // 1. Dispatching through `open_files` where the handler does NOT record
    //    (e.g., failed read, import, or sensitive file) must add nothing.
    app.update(|cx| {
        shell::open_files(
            cx,
            vec![dispatched.clone(), failed_read.clone(), sensitive.clone()],
        );
    });
    app.run_until_parked();
    assert_eq!(
        calls.borrow().len(),
        1,
        "handler must have received the dispatched batch"
    );

    // 2. Picking a file via `choose_paths` (e.g., an import dialog) without calling
    //    `record_recent_document` must add nothing.
    type PickedPaths = Option<Result<Option<Vec<PathBuf>>, yard_shell::FileDialogError>>;
    let chosen: Rc<RefCell<PickedPaths>> = Rc::new(RefCell::new(None));
    app.update({
        let chosen = chosen.clone();
        let notes = notes.clone();
        move |cx| {
            notes.choose_paths(
                PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: None,
                },
                cx,
                move |paths, _| *chosen.borrow_mut() = Some(paths),
            );
        }
    });
    let imported_reply = imported.clone();
    app.simulate_path_prompt_response(move |_| Some(vec![imported_reply]));
    app.run_until_parked();
    assert_eq!(*chosen.borrow(), Some(Ok(Some(vec![imported]))));

    let before = app.read(shell::recent_documents).await;
    assert!(
        before.is_empty(),
        "YARD must never record a document on dispatch, dialog pick, or failed read: {before:?}"
    );

    // 3. Only `ext.record_recent_document(cx, path)` adds an entry.
    app.update(|cx| notes.record_recent_document(cx, recorded.clone()));
    let after = app.read(shell::recent_documents).await;
    assert_eq!(
        after
            .iter()
            .map(|entry| entry.path.clone())
            .collect::<Vec<_>>(),
        vec![recorded]
    );
    assert_eq!(after[0].extension, "notes");

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn record_rejects_relative_and_unclaimed_paths(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let docs = tempfile::tempdir().unwrap();
    let unclaimed = write_file(&docs.path().join("plain.txt"));
    let no_ext = write_file(&docs.path().join("README"));
    let other_ext = write_file(&docs.path().join("canvas.sketch"));
    let uppercase = write_file(&docs.path().join("UPPER.NOTE"));

    let app = cx.new_app();
    let calls = OpenedCalls::default();
    let (notes, _draw) = app.update(|cx| {
        init_shell_app(cx, yard_paths::Paths::under(home.path()).data_file());
        let notes = register_file_extension(cx, "notes", &["note"], &calls);
        let draw = register_file_extension(cx, "draw", &["sketch"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
        (notes, draw)
    });

    app.update(|cx| {
        notes.record_recent_document(cx, PathBuf::from("relative/doc.note"));
        notes.record_recent_document(cx, PathBuf::from("./local.note"));
        notes.record_recent_document(cx, unclaimed);
        notes.record_recent_document(cx, no_ext);
        notes.record_recent_document(cx, other_ext);
    });
    let rejected = app.read(shell::recent_documents).await;
    assert!(
        rejected.is_empty(),
        "relative paths, extensionless paths, and types not claimed by the caller must be rejected: {rejected:?}"
    );

    // Case-insensitive extension match against the caller's claimed type succeeds and keeps the path verbatim.
    app.update(|cx| notes.record_recent_document(cx, uppercase.clone()));
    let kept = app.read(shell::recent_documents).await;
    assert_eq!(
        kept.iter()
            .map(|entry| entry.path.clone())
            .collect::<Vec<_>>(),
        vec![uppercase]
    );

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn cap_of_twenty_newest_first_and_exact_duplicate_collapse(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let docs = tempfile::tempdir().unwrap();
    let paths: Vec<PathBuf> = (1..=25)
        .map(|index| write_file(&docs.path().join(format!("doc-{index:02}.note"))))
        .collect();

    let app = cx.new_app();
    let calls = OpenedCalls::default();
    let notes = app.update(|cx| {
        init_shell_app(cx, yard_paths::Paths::under(home.path()).data_file());
        let notes = register_file_extension(cx, "notes", &["note"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
        notes
    });

    app.update(|cx| {
        for path in &paths {
            notes.record_recent_document(cx, path.clone());
        }
    });

    let capped = app.read(shell::recent_documents).await;
    let expected_capped: Vec<PathBuf> = paths[5..25].iter().rev().cloned().collect();
    assert_eq!(capped.len(), 20, "recent list must be capped at 20");
    assert_eq!(
        capped
            .iter()
            .map(|entry| entry.path.clone())
            .collect::<Vec<_>>(),
        expected_capped,
        "20 most recent entries must be ordered newest first"
    );

    // Re-recording the oldest surviving entry collapses the duplicate to index 0
    // without shrinking the list below 20.
    let promoted = paths[5].clone();
    app.update(|cx| notes.record_recent_document(cx, promoted.clone()));
    let after_dup = app.read(shell::recent_documents).await;
    assert_eq!(after_dup.len(), 20);
    let mut expected_dup = vec![promoted];
    expected_dup.extend(paths[6..25].iter().rev().cloned());
    assert_eq!(
        after_dup
            .iter()
            .map(|entry| entry.path.clone())
            .collect::<Vec<_>>(),
        expected_dup,
        "exact duplicate must collapse to the newest slot"
    );

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn shared_across_windows_and_extensions(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let docs = tempfile::tempdir().unwrap();
    let first_note = write_file(&docs.path().join("first.note"));
    let first_sketch = write_file(&docs.path().join("board.sketch"));
    let second_note = write_file(&docs.path().join("second.note"));

    let mut app = cx.new_app();
    let calls = OpenedCalls::default();
    let (notes, draw_ext) = app.update(|cx| {
        init_shell_app(cx, yard_paths::Paths::under(home.path()).data_file());
        let notes = register_file_extension(cx, "notes", &["note"], &calls);
        let draw_ext = register_file_extension(cx, "draw", &["sketch"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
        (notes, draw_ext)
    });
    let window_a = open_window(&mut app);
    let window_b = open_window(&mut app);

    app.update(|cx| {
        notes.record_recent_document(cx, first_note.clone());
        draw_ext.record_recent_document(cx, first_sketch.clone());
        notes.record_recent_document(cx, second_note.clone());
    });

    let snap_a = open_picker(window_a, &mut app);
    let snap_b = open_picker(window_b, &mut app);
    let labels = |snap: &RecentPickerSnapshot| {
        snap.items
            .iter()
            .map(|item| item.label.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        labels(&snap_a),
        vec!["second.note", "board.sketch", "first.note"]
    );
    assert_eq!(
        labels(&snap_b),
        labels(&snap_a),
        "both windows must share the same recent list across extensions"
    );

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn persisted_in_data_sqlite_under_shell_namespace_across_restart(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let paths = yard_paths::Paths::under(home.path());
    let data_file = paths.data_file();
    assert_eq!(data_file, home.path().join("data/data.sqlite"));

    let docs = tempfile::tempdir().unwrap();
    let first = write_file(&docs.path().join("alpha.note"));
    let second = write_file(&docs.path().join("beta.sketch"));

    // Run 1: record across two extensions and quit.
    {
        let app = cx.new_app();
        let calls = OpenedCalls::default();
        let (notes, draw_ext) = app.update(|cx| {
            init_shell_app(cx, data_file.clone());
            let notes = register_file_extension(cx, "notes", &["note"], &calls);
            let draw_ext = register_file_extension(cx, "draw", &["sketch"], &calls);
            shell::extensions_loaded(cx);
            shell::files_ready(cx);
            (notes, draw_ext)
        });
        app.update(|cx| {
            notes.record_recent_document(cx, first.clone());
            draw_ext.record_recent_document(cx, second.clone());
        });
        let recorded = app.read(shell::recent_documents).await;
        assert_eq!(recorded.len(), 2);
        app.quit();
        app.run_until_parked();
    }

    // Verify the entries live in `data.sqlite` under the shell's `yard.` namespace.
    let raw = rusqlite::Connection::open(&data_file).expect("data.sqlite must exist");
    let yard_tables: Vec<String> = raw
        .prepare(
            "SELECT name FROM sqlite_master \
             WHERE type = 'table' AND name LIKE 'yard.%' AND name != 'yard.migrations'",
        )
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert!(
        !yard_tables.is_empty(),
        "recent documents must be persisted in a `yard.*` shell-namespace table in data.sqlite"
    );
    drop(raw);

    // Run 2: restart with the same YARD_HOME (`data.sqlite`).
    let mut restart = cx.new_app();
    let calls = OpenedCalls::default();
    let notes = restart.update(|cx| {
        init_shell_app(cx, data_file.clone());
        let notes = register_file_extension(cx, "notes", &["note"], &calls);
        let _draw_ext = register_file_extension(cx, "draw", &["sketch"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
        notes
    });

    // An ordinary extension cannot read the shell's recent documents table directly.
    let shell_table = yard_tables[0].clone();
    let denied = restart
        .read(|cx| {
            notes.read_data(cx, move |db| {
                db.prepare(&format!(r#"SELECT * FROM "{shell_table}""#))?;
                Ok(())
            })
        })
        .await;
    assert!(
        matches!(
            denied,
            Err(DataError::Sql(rusqlite::Error::SqliteFailure(ffi, _)))
                if ffi.code == rusqlite::ErrorCode::AuthorizationForStatementDenied
        ),
        "extensions must not be able to read the shell's recent-documents table: {denied:?}"
    );

    let restored = restart.read(shell::recent_documents).await;
    assert_eq!(
        restored
            .iter()
            .map(|entry| (entry.extension.as_str(), entry.path.clone()))
            .collect::<Vec<_>>(),
        vec![("draw", second), ("notes", first)]
    );

    let window = open_window(&mut restart);
    let snap = open_picker(window, &mut restart);
    assert_eq!(
        snap.items
            .iter()
            .map(|item| item.label.as_str())
            .collect::<Vec<_>>(),
        vec!["beta.sketch", "alpha.note"]
    );

    restart.quit();
    restart.run_until_parked();
}

#[cfg(unix)]
#[gpui::test]
async fn non_utf8_path_is_kept_as_given_across_restart_and_reopen(cx: &mut TestAppContext) {
    use std::ffi::OsString;
    use std::os::unix::ffi::{OsStrExt, OsStringExt};

    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let data_file = yard_paths::Paths::under(home.path()).data_file();
    let docs = tempfile::tempdir().unwrap();
    let raw_name = OsString::from_vec(b"draft-\xff-\xfe.note".to_vec());
    let raw_path = docs.path().join(raw_name);
    assert!(
        raw_path.to_str().is_none(),
        "test fixture path must be non-UTF-8 on Unix"
    );

    // Run 1: record the non-UTF-8 path and quit.
    {
        let app = cx.new_app();
        let calls = OpenedCalls::default();
        let notes = app.update(|cx| {
            init_shell_app(cx, data_file.clone());
            let notes = register_file_extension(cx, "notes", &["note"], &calls);
            shell::extensions_loaded(cx);
            shell::files_ready(cx);
            notes
        });
        app.update(|cx| notes.record_recent_document(cx, raw_path.clone()));
        let entries = app.read(shell::recent_documents).await;
        assert_eq!(entries.len(), 1);
        assert_eq!(
            entries[0].path.as_os_str().as_bytes(),
            raw_path.as_os_str().as_bytes(),
            "non-UTF-8 path must be preserved byte-for-byte in memory"
        );
        app.quit();
        app.run_until_parked();
    }

    // Run 2: restart from data.sqlite, inspect picker, and reopen through the handler.
    let mut restart = cx.new_app();
    let calls = OpenedCalls::default();
    restart.update(|cx| {
        init_shell_app(cx, data_file);
        // Some Unix filesystems reject non-UTF-8 names, so simulate availability.
        let available = raw_path.clone();
        shell::set_recent_file_checker(cx, move |path| {
            let result = if path == available {
                RecentFileCheck::Available
            } else {
                RecentFileCheck::Missing
            };
            Box::pin(async move { result })
        });
        let _notes = register_file_extension(cx, "notes", &["note"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
    });
    let entries = restart.read(shell::recent_documents).await;
    assert_eq!(entries.len(), 1);
    assert_eq!(
        entries[0].path.as_os_str().as_bytes(),
        raw_path.as_os_str().as_bytes(),
        "non-UTF-8 path must survive data.sqlite persistence byte-for-byte"
    );

    let window = open_window(&mut restart);
    let snap = open_picker(window, &mut restart);
    assert_eq!(snap.items.len(), 1);
    assert!(
        !snap.items[0].label.is_empty(),
        "picker must display a readable lossy label for a non-UTF-8 file name"
    );

    let id = snap.items[0].id;
    restart.update(|cx| shell::open_recent_document(cx, id));
    restart.run_until_parked();

    let delivered = calls.borrow();
    assert_eq!(delivered.len(), 1);
    assert_eq!(delivered[0].0, "notes");
    assert_eq!(delivered[0].1.len(), 1);
    assert_eq!(
        delivered[0].1[0].as_os_str().as_bytes(),
        raw_path.as_os_str().as_bytes(),
        "reopening must pass the original raw non-UTF-8 path to the extension handler"
    );

    restart.quit();
    restart.run_until_parked();
}

#[gpui::test]
async fn open_recent_action_picker_labels_parent_hints_and_clear(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    assert_eq!(OpenRecent.name(), "yard::OpenRecent");

    let home = tempfile::tempdir().unwrap();
    let docs = tempfile::tempdir().unwrap();
    let unique = write_file(&docs.path().join("alpha/unique.note"));
    let work_dup = write_file(&docs.path().join("work/report.note"));
    let personal_dup = write_file(&docs.path().join("personal/report.note"));

    let mut app = cx.new_app();
    let calls = OpenedCalls::default();
    let notes = app.update(|cx| {
        init_shell_app(cx, yard_paths::Paths::under(home.path()).data_file());
        let notes = register_file_extension(cx, "notes", &["note"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
        notes
    });
    let window = open_window(&mut app);

    app.update(|cx| {
        notes.record_recent_document(cx, unique.clone());
        notes.record_recent_document(cx, work_dup.clone());
        notes.record_recent_document(cx, personal_dup.clone());
    });
    let _ = app.read(shell::recent_documents).await;

    let snap = open_picker(window, &mut app);
    assert!(
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::has_modal(window, cx))
            .unwrap(),
        "OpenRecent must open a modal picker"
    );
    assert_eq!(snap.clear_label, "Clear Recent Documents");
    assert_eq!(snap.items.len(), 3);

    // Duplicate file names get a short parent folder hint (not the full absolute path).
    assert_eq!(snap.items[0].label, "report.note");
    assert_eq!(snap.items[0].parent_hint.as_deref(), Some("personal"));
    assert_eq!(snap.items[1].label, "report.note");
    assert_eq!(snap.items[1].parent_hint.as_deref(), Some("work"));
    // Unique file names get NO parent folder hint.
    assert_eq!(snap.items[2].label, "unique.note");
    assert_eq!(snap.items[2].parent_hint, None);

    // Escape dismisses the picker without running anything.
    let mut visual = VisualTestContext::from_window(window.into(), &app);
    visual.simulate_keystrokes("escape");
    draw(window, &mut app);
    assert!(picker_snapshot(window, &mut app).is_none());
    assert!(calls.borrow().is_empty());

    // Reopen picker and click Clear Recent Documents.
    let _ = open_picker(window, &mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);
    click_selector(&mut visual, "RECENT-PICKER-CLEAR");
    app.run_until_parked();
    draw(window, &mut app);

    let after_clear = app.read(shell::recent_documents).await;
    assert!(
        after_clear.is_empty(),
        "clicking Clear Recent Documents must empty the recent list"
    );

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn file_menu_and_macos_dock_menu_stay_static_as_list_changes(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let docs = tempfile::tempdir().unwrap();
    let first = write_file(&docs.path().join("one.note"));
    let second = write_file(&docs.path().join("two.note"));
    let missing = write_file(&docs.path().join("gone.note"));

    let mut app = cx.new_app();
    let calls = OpenedCalls::default();
    let dock_calls = DockMenuCalls::default();
    let notes = app.update(|cx| {
        init_shell_app(cx, yard_paths::Paths::under(home.path()).data_file());
        let recorded = dock_calls.clone();
        shell::set_dock_menu_recorder(cx, move |items| {
            recorded.borrow_mut().push(dock_items_signature(items));
        });
        shell::set_menus(cx, file_menus());
        shell::install_dock_menu(cx);
        let notes = register_file_extension(cx, "notes", &["note"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
        notes
    });
    let window = open_window(&mut app);

    let initial_menus = menu_signature(&app.read(|cx| cx.get_menus().unwrap()));
    assert_eq!(
        initial_menus,
        vec![(
            "File".to_owned(),
            vec![
                ("New Window".to_owned(), "yard::NewWindow"),
                ("Open Recent…".to_owned(), "yard::OpenRecent"),
                ("Close Window".to_owned(), "yard::CloseWindow"),
            ]
        )]
    );

    #[cfg(target_os = "macos")]
    {
        let recorded = dock_calls.borrow();
        assert_eq!(
            recorded.len(),
            1,
            "install_dock_menu must call set_dock_menu once on macOS"
        );
        assert!(
            recorded[0]
                .iter()
                .any(|(label, action)| label == "Open Recent…" && *action == "yard::OpenRecent"),
            "macOS Dock menu must contain Open Recent… (`yard::OpenRecent`): {:?}",
            recorded[0]
        );
    }

    let initial_dock = dock_calls.borrow().clone();

    // Mutate the list thoroughly: record, reopen, remove missing, clear.
    app.update(|cx| {
        notes.record_recent_document(cx, first.clone());
        notes.record_recent_document(cx, second.clone());
        notes.record_recent_document(cx, missing.clone());
    });
    let entries = app.read(shell::recent_documents).await;
    let first_id = entries.iter().find(|e| e.path == first).unwrap().id;
    let missing_id = entries.iter().find(|e| e.path == missing).unwrap().id;

    app.update(|cx| shell::open_recent_document(cx, first_id));
    app.run_until_parked();
    fs::remove_file(&missing).unwrap();
    app.update(|cx| shell::open_recent_document(cx, missing_id));
    app.run_until_parked();
    app.update(shell::clear_recent_documents);
    let _ = app.read(shell::recent_documents).await;
    draw(window, &mut app);

    assert_eq!(
        menu_signature(&app.read(|cx| cx.get_menus().unwrap())),
        initial_menus,
        "File menu items must never change as the recent list changes"
    );
    assert_eq!(
        *dock_calls.borrow(),
        initial_dock,
        "Dock menu must never be rebuilt or changed as the recent list changes"
    );

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn choosing_entry_checks_off_ui_thread_and_reopens_through_file_handler(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let docs = tempfile::tempdir().unwrap();
    let note_path = write_file(&docs.path().join("journal.note"));
    let sketch_path = write_file(&docs.path().join("diagram.sketch"));

    let mut app = cx.new_app();
    let calls = OpenedCalls::default();
    let checked = Arc::new(Mutex::new(Vec::<(PathBuf, bool)>::new()));
    let main_thread = thread::current().id();
    let executor = app.executor().clone();

    let (notes, draw_ext) = app.update(|cx| {
        init_shell_app(cx, yard_paths::Paths::under(home.path()).data_file());
        let checked = checked.clone();
        let executor = executor.clone();
        shell::set_recent_file_checker(cx, move |path| {
            let checked = checked.clone();
            let executor = executor.clone();
            Box::pin(async move {
                let on_ui = thread::current().id() == main_thread && executor.is_main_thread();
                checked.lock().unwrap().push((path, on_ui));
                RecentFileCheck::Available
            })
        });
        let notes = register_file_extension(cx, "notes", &["note"], &calls);
        let draw_ext = register_file_extension(cx, "draw", &["sketch"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
        (notes, draw_ext)
    });
    let window = open_window(&mut app);

    app.update(|cx| {
        notes.record_recent_document(cx, note_path.clone());
        draw_ext.record_recent_document(cx, sketch_path.clone());
    });
    let _ = app.read(shell::recent_documents).await;

    // Picker lists [diagram.sketch, journal.note]; click row 1 (journal.note).
    let snap = open_picker(window, &mut app);
    assert_eq!(snap.items[0].label, "diagram.sketch");
    assert_eq!(snap.items[1].label, "journal.note");

    let mut visual = VisualTestContext::from_window(window.into(), &app);
    click_selector(&mut visual, row_selector(1));
    app.run_until_parked();
    draw(window, &mut app);

    assert!(
        picker_snapshot(window, &mut app).is_none(),
        "choosing an entry must close the picker"
    );
    assert_eq!(
        *checked.lock().unwrap(),
        vec![(note_path.clone(), false)],
        "file availability check must run off the UI thread"
    );
    assert_eq!(*calls.borrow(), vec![("notes", vec![note_path])]);
    assert!(
        !AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::has_toast(window, cx))
            .unwrap(),
        "a successful reopen must not show an error toast"
    );

    // Also verify keyboard navigation (Enter opens the first row, diagram.sketch).
    let _ = open_picker(window, &mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);
    visual.simulate_keystrokes("enter");
    app.run_until_parked();
    draw(window, &mut app);
    assert_eq!(calls.borrow().len(), 2);
    assert_eq!(calls.borrow()[1], ("draw", vec![sketch_path]));

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn reopening_and_open_recent_action_open_a_window_first_when_windowless(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let docs = tempfile::tempdir().unwrap();
    let note_path = write_file(&docs.path().join("resident.note"));

    let mut app = cx.new_app();
    let opened_windows: Rc<RefCell<Vec<WindowHandle<Shell>>>> = Rc::new(RefCell::new(Vec::new()));
    let deliveries = WindowedDeliveries::default();
    let (check_started_tx, check_started_rx) = oneshot::channel::<()>();
    let (release_check_tx, release_check_rx) = oneshot::channel::<RecentFileCheck>();
    let check_started_tx = Arc::new(Mutex::new(Some(check_started_tx)));
    let release_check_rx = Arc::new(Mutex::new(Some(release_check_rx)));

    let notes = app.update(|cx| {
        init_shell_app(cx, yard_paths::Paths::under(home.path()).data_file());
        install_window_opener(cx, opened_windows.clone());
        let check_started_tx = check_started_tx.clone();
        let release_check_rx = release_check_rx.clone();
        shell::set_recent_file_checker(cx, move |_| {
            let check_started_tx = check_started_tx.clone();
            let release_check_rx = release_check_rx.clone();
            Box::pin(async move {
                if let Some(tx) = check_started_tx.lock().unwrap().take() {
                    let _ = tx.send(());
                }
                let rx = release_check_rx.lock().unwrap().take();
                match rx {
                    Some(rx) => rx.await.unwrap_or(RecentFileCheck::Available),
                    None => RecentFileCheck::Available,
                }
            })
        });
        let notes = Extension::new(cx, "notes").unwrap();
        let deliveries = deliveries.clone();
        notes.on_open_files(cx, &["note"], move |paths, cx| {
            deliveries
                .borrow_mut()
                .push((cx.windows().len(), paths.to_vec()));
        });
        shell::extensions_loaded(cx);
        notes
    });

    // 1. With no window open, dispatching `yard::OpenRecent` (e.g., from the macOS Dock menu)
    //    must open a window first and show the picker inside it.
    assert!(app.read(|cx| cx.windows().is_empty()));
    app.update(|cx| notes.record_recent_document(cx, note_path.clone()));
    let entries = app.read(shell::recent_documents).await;
    assert_eq!(entries.len(), 1);
    let id = entries[0].id;

    app.update(|cx| shell::dispatch_action(cx, &OpenRecent));
    app.run_until_parked();
    assert_eq!(
        app.read(|cx| cx.windows().len()),
        1,
        "OpenRecent with no open window must open a window first"
    );
    let first_window = opened_windows.borrow()[0];
    draw(first_window, &mut app);
    app.run_until_parked();
    draw(first_window, &mut app);
    assert!(
        picker_snapshot(first_window, &mut app).is_some(),
        "the newly opened window must display the Open Recent picker"
    );

    // 2. Start opening the entry, then close the window while the off-UI-thread check is in flight.
    app.update(|cx| shell::open_recent_document(cx, id));
    check_started_rx.await.unwrap();
    AnyWindowHandle::from(first_window)
        .update(&mut app, |_, window, _| window.remove_window())
        .unwrap();
    app.run_until_parked();
    assert!(
        app.read(|cx| cx.windows().is_empty()),
        "window must be closed before the check completes"
    );

    // Release the check: shell must open a window BEFORE invoking the file handler.
    release_check_tx.send(RecentFileCheck::Available).unwrap();
    app.run_until_parked();

    let delivered = deliveries.borrow();
    assert_eq!(delivered.len(), 1);
    assert!(
        delivered[0].0 >= 1,
        "at least one window must be open before the file handler runs, saw {} windows",
        delivered[0].0
    );
    assert_eq!(delivered[0].1, vec![note_path]);

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn missing_file_is_removed_with_short_message_and_never_reaches_handler(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let data_file = yard_paths::Paths::under(home.path()).data_file();
    let docs = tempfile::tempdir().unwrap();
    let keep = write_file(&docs.path().join("keep.note"));
    let gone = write_file(&docs.path().join("gone.note"));

    {
        let mut app = cx.new_app();
        let calls = OpenedCalls::default();
        let notes = app.update(|cx| {
            init_shell_app(cx, data_file.clone());
            let notes = register_file_extension(cx, "notes", &["note"], &calls);
            shell::extensions_loaded(cx);
            shell::files_ready(cx);
            notes
        });
        let window = open_window(&mut app);

        app.update(|cx| {
            notes.record_recent_document(cx, keep.clone());
            notes.record_recent_document(cx, gone.clone());
        });
        let _ = app.read(shell::recent_documents).await;

        // Delete the file on disk (exercising the real off-UI-thread check).
        fs::remove_file(&gone).unwrap();

        let snap = open_picker(window, &mut app);
        assert_eq!(snap.items[0].label, "gone.note");
        let mut visual = VisualTestContext::from_window(window.into(), &app);
        click_selector(&mut visual, row_selector(0));
        app.run_until_parked();
        draw(window, &mut app);

        assert!(
            calls.borrow().is_empty(),
            "a confirmed missing file must never reach the extension's file handler"
        );
        assert!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::has_toast(window, cx))
                .unwrap(),
            "removing a missing recent document must show a short message (toast)"
        );

        let remaining = app.read(shell::recent_documents).await;
        assert_eq!(
            remaining
                .iter()
                .map(|entry| entry.path.clone())
                .collect::<Vec<_>>(),
            vec![keep.clone()],
            "missing file must be removed from the recent list"
        );

        app.quit();
        app.run_until_parked();
    }

    // Confirm removal persisted in data.sqlite across restart.
    let restart = cx.new_app();
    let calls = OpenedCalls::default();
    restart.update(|cx| {
        init_shell_app(cx, data_file);
        let _notes = register_file_extension(cx, "notes", &["note"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
    });
    let restored = restart.read(shell::recent_documents).await;
    assert_eq!(
        restored
            .iter()
            .map(|entry| entry.path.clone())
            .collect::<Vec<_>>(),
        vec![keep]
    );

    restart.quit();
    restart.run_until_parked();
}

#[gpui::test]
async fn unavailable_file_stays_and_can_be_retried(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let docs = tempfile::tempdir().unwrap();
    let remote = write_file(&docs.path().join("mounted.note"));

    let mut app = cx.new_app();
    let calls = OpenedCalls::default();
    let available = Arc::new(AtomicBool::new(false));
    let notes = app.update(|cx| {
        init_shell_app(cx, yard_paths::Paths::under(home.path()).data_file());
        let available = available.clone();
        shell::set_recent_file_checker(cx, move |_| {
            let available = available.clone();
            Box::pin(async move {
                if available.load(Ordering::SeqCst) {
                    RecentFileCheck::Available
                } else {
                    RecentFileCheck::Unavailable
                }
            })
        });
        let notes = register_file_extension(cx, "notes", &["note"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
        notes
    });
    let window = open_window(&mut app);

    app.update(|cx| notes.record_recent_document(cx, remote.clone()));
    let _ = app.read(shell::recent_documents).await;

    // 1. Unmounted drive / permission denied: handler is not called and the entry stays.
    let snap = open_picker(window, &mut app);
    assert_eq!(snap.items.len(), 1);
    let mut visual = VisualTestContext::from_window(window.into(), &app);
    click_selector(&mut visual, row_selector(0));
    app.run_until_parked();
    draw(window, &mut app);

    assert!(
        calls.borrow().is_empty(),
        "an unavailable file must not reach the extension's file handler"
    );
    let kept = app.read(shell::recent_documents).await;
    assert_eq!(
        kept.iter()
            .map(|entry| entry.path.clone())
            .collect::<Vec<_>>(),
        vec![remote.clone()],
        "an unavailable file (unmounted drive or denied permission) must stay in the list"
    );

    // 2. Once the drive/permission is back, retrying opens it through the handler.
    available.store(true, Ordering::SeqCst);
    let snap = open_picker(window, &mut app);
    assert_eq!(snap.items.len(), 1);
    let mut visual = VisualTestContext::from_window(window.into(), &app);
    click_selector(&mut visual, row_selector(0));
    app.run_until_parked();
    draw(window, &mut app);

    assert_eq!(*calls.borrow(), vec![("notes", vec![remote])]);

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn disabled_extension_entries_are_hidden_not_removed_and_reappear_on_reenable(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let data_file = yard_paths::Paths::under(home.path()).data_file();
    let docs = tempfile::tempdir().unwrap();
    let note_a = write_file(&docs.path().join("a.note"));
    let sketch = write_file(&docs.path().join("canvas.sketch"));
    let note_b = write_file(&docs.path().join("b.note"));

    // Run 1: both extensions enabled; record one note and one sketch.
    {
        let app = cx.new_app();
        let calls = OpenedCalls::default();
        let (notes, draw_ext) = app.update(|cx| {
            init_shell_app(cx, data_file.clone());
            let notes = register_file_extension(cx, "notes", &["note"], &calls);
            let draw_ext = register_file_extension(cx, "draw", &["sketch"], &calls);
            shell::extensions_loaded(cx);
            shell::files_ready(cx);
            (notes, draw_ext)
        });
        app.update(|cx| {
            notes.record_recent_document(cx, note_a.clone());
            draw_ext.record_recent_document(cx, sketch.clone());
        });
        let _ = app.read(shell::recent_documents).await;
        app.quit();
        app.run_until_parked();
    }

    // Run 2: `draw` is disabled at startup.
    {
        let mut app = cx.new_app();
        let calls = OpenedCalls::default();
        let notes = app.update(|cx| {
            init_shell_app(cx, data_file.clone());
            shell::set_extensions_off(cx, true);
            let notes = register_file_extension(cx, "notes", &["note"], &calls);
            let _disabled_draw = Extension::new_for_startup(cx, "draw", false);
            shell::extensions_loaded(cx);
            shell::files_ready(cx);
            notes
        });
        let window = open_window(&mut app);

        let snap = open_picker(window, &mut app);
        assert_eq!(
            snap.items
                .iter()
                .map(|item| item.label.as_str())
                .collect::<Vec<_>>(),
            vec!["a.note"],
            "entries for a disabled extension must be hidden in the picker"
        );

        // Attempting to open the hidden entry by its persisted ID neither opens nor removes it.
        let all_entries = app.read(shell::recent_documents).await;
        let hidden_id = all_entries.iter().find(|e| e.path == sketch).unwrap().id;
        app.update(|cx| shell::open_recent_document(cx, hidden_id));
        app.run_until_parked();
        assert!(calls.borrow().is_empty());

        // Recording a new `notes` file preserves the hidden `draw` entry underneath.
        app.update(|cx| notes.record_recent_document(cx, note_b.clone()));
        let _ = app.read(shell::recent_documents).await;

        app.quit();
        app.run_until_parked();
    }

    // Run 3: `draw` is enabled again; its entry reappears in the picker.
    let mut app = cx.new_app();
    let calls = OpenedCalls::default();
    app.update(|cx| {
        init_shell_app(cx, data_file);
        let _notes = register_file_extension(cx, "notes", &["note"], &calls);
        let _draw_ext = register_file_extension(cx, "draw", &["sketch"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
    });
    let window = open_window(&mut app);
    let snap = open_picker(window, &mut app);
    assert_eq!(
        snap.items
            .iter()
            .map(|item| item.label.as_str())
            .collect::<Vec<_>>(),
        vec!["b.note", "canvas.sketch", "a.note"],
        "hidden entry must reappear when its extension is re-enabled"
    );

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn stale_picker_entry_is_handled_without_opening_wrong_file(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let docs = tempfile::tempdir().unwrap();
    let first = write_file(&docs.path().join("first.note"));
    let second = write_file(&docs.path().join("second.note"));
    let replacement = write_file(&docs.path().join("replacement.note"));

    let mut app = cx.new_app();
    let calls = OpenedCalls::default();
    let notes = app.update(|cx| {
        init_shell_app(cx, yard_paths::Paths::under(home.path()).data_file());
        let notes = register_file_extension(cx, "notes", &["note"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
        notes
    });
    let window = open_window(&mut app);

    app.update(|cx| {
        notes.record_recent_document(cx, second.clone());
        notes.record_recent_document(cx, first.clone());
    });
    let _ = app.read(shell::recent_documents).await;

    // Window opens picker and captures the opaque ID of `first.note` (index 0).
    let snap = open_picker(window, &mut app);
    assert_eq!(snap.items[0].label, "first.note");
    let stale_id = snap.items[0].id;

    // Meanwhile, the list is cleared and `replacement.note` takes position 0.
    app.update(|cx| {
        shell::clear_recent_documents(cx);
        notes.record_recent_document(cx, replacement.clone());
    });
    let current = app.read(shell::recent_documents).await;
    assert_eq!(current.len(), 1);
    assert_eq!(current[0].path, replacement);
    assert_ne!(
        current[0].id, stale_id,
        "entry IDs must be opaque and never recycled to another path"
    );

    // Selecting the stale ID must NOT open `first.note` or `replacement.note`.
    app.update(|cx| shell::open_recent_document(cx, stale_id));
    app.run_until_parked();
    assert!(
        calls.borrow().is_empty(),
        "stale picker entry ID must never open a different document: {:?}",
        *calls.borrow()
    );

    // If the picker is still showing its pre-mutation snapshot, clicking row 0 must also
    // resolve by opaque ID (never opening `first.note` when removed meanwhile).
    let fresh_window = open_window(&mut app);
    let _ = open_picker(fresh_window, &mut app);
    app.update(shell::clear_recent_documents);
    let _ = app.read(shell::recent_documents).await;
    let mut visual = VisualTestContext::from_window(fresh_window.into(), &app);
    if visual.debug_bounds(row_selector(0)).is_some() {
        click_selector(&mut visual, row_selector(0));
        app.run_until_parked();
    }
    assert!(
        calls.borrow().is_empty(),
        "clicking a stale row removed meanwhile must not open any document"
    );

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn clear_removes_visible_and_hidden_entries_persistently(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let data_file = yard_paths::Paths::under(home.path()).data_file();
    let docs = tempfile::tempdir().unwrap();
    let note = write_file(&docs.path().join("visible.note"));
    let sketch = write_file(&docs.path().join("hidden.sketch"));

    // Run 1: record entries for both extensions.
    {
        let app = cx.new_app();
        let calls = OpenedCalls::default();
        let (notes, draw_ext) = app.update(|cx| {
            init_shell_app(cx, data_file.clone());
            let notes = register_file_extension(cx, "notes", &["note"], &calls);
            let draw_ext = register_file_extension(cx, "draw", &["sketch"], &calls);
            shell::extensions_loaded(cx);
            shell::files_ready(cx);
            (notes, draw_ext)
        });
        app.update(|cx| {
            notes.record_recent_document(cx, note.clone());
            draw_ext.record_recent_document(cx, sketch.clone());
        });
        let _ = app.read(shell::recent_documents).await;
        app.quit();
        app.run_until_parked();
    }

    // Run 2: `draw` is disabled (`hidden.sketch` is hidden); clear via the picker.
    {
        let mut app = cx.new_app();
        let calls = OpenedCalls::default();
        app.update(|cx| {
            init_shell_app(cx, data_file.clone());
            shell::set_extensions_off(cx, true);
            let _notes = register_file_extension(cx, "notes", &["note"], &calls);
            let _disabled_draw = Extension::new_for_startup(cx, "draw", false);
            shell::extensions_loaded(cx);
            shell::files_ready(cx);
        });
        let window = open_window(&mut app);
        let snap = open_picker(window, &mut app);
        assert_eq!(snap.items.len(), 1);

        let mut visual = VisualTestContext::from_window(window.into(), &app);
        click_selector(&mut visual, "RECENT-PICKER-CLEAR");
        app.run_until_parked();
        draw(window, &mut app);
        assert!(app.read(shell::recent_documents).await.is_empty());

        app.quit();
        app.run_until_parked();
    }

    // Run 3: re-enable both extensions; hidden entry must also be gone.
    let mut app = cx.new_app();
    let calls = OpenedCalls::default();
    app.update(|cx| {
        init_shell_app(cx, data_file);
        let _notes = register_file_extension(cx, "notes", &["note"], &calls);
        let _draw_ext = register_file_extension(cx, "draw", &["sketch"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
    });
    assert!(
        app.read(shell::recent_documents).await.is_empty(),
        "Clear must remove hidden entries too"
    );
    let window = open_window(&mut app);
    let snap = open_picker(window, &mut app);
    assert!(snap.items.is_empty());

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn clear_racing_in_flight_open_and_queued_records_resurrects_nothing(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let data_file = yard_paths::Paths::under(home.path()).data_file();
    let docs = tempfile::tempdir().unwrap();
    let racing = write_file(&docs.path().join("racing.note"));
    let burst: Vec<PathBuf> = (0..5)
        .map(|i| write_file(&docs.path().join(format!("queued-{i}.note"))))
        .collect();

    // Run 1: pause an in-flight open check, clear while paused, then release the check.
    {
        let mut app = cx.new_app();
        let calls = OpenedCalls::default();
        let (started_tx, started_rx) = oneshot::channel::<()>();
        let (release_tx, release_rx) = oneshot::channel::<RecentFileCheck>();
        let started_tx = Arc::new(Mutex::new(Some(started_tx)));
        let release_rx = Arc::new(Mutex::new(Some(release_rx)));

        let notes = app.update(|cx| {
            init_shell_app(cx, data_file.clone());
            let started_tx = started_tx.clone();
            let release_rx = release_rx.clone();
            shell::set_recent_file_checker(cx, move |_| {
                let started_tx = started_tx.clone();
                let release_rx = release_rx.clone();
                Box::pin(async move {
                    if let Some(tx) = started_tx.lock().unwrap().take() {
                        let _ = tx.send(());
                    }
                    let rx = release_rx.lock().unwrap().take();
                    match rx {
                        Some(rx) => rx.await.unwrap_or(RecentFileCheck::Available),
                        None => RecentFileCheck::Available,
                    }
                })
            });
            let notes = Extension::new(cx, "notes").unwrap();
            let handler_ext = notes.clone();
            let calls = calls.clone();
            notes.on_open_files(cx, &["note"], move |paths, cx| {
                calls.borrow_mut().push(("notes", paths.to_vec()));
                for path in paths {
                    handler_ext.record_recent_document(cx, path.clone());
                }
            });
            shell::extensions_loaded(cx);
            shell::files_ready(cx);
            notes
        });
        let _window = open_window(&mut app);

        app.update(|cx| notes.record_recent_document(cx, racing.clone()));
        let entries = app.read(shell::recent_documents).await;
        assert_eq!(entries.len(), 1);
        let id = entries[0].id;

        // Start opening; wait until the off-UI-thread check is paused in flight.
        app.update(|cx| shell::open_recent_document(cx, id));
        started_rx.await.unwrap();

        // Clear while the open is in flight, then release the paused check.
        app.update(shell::clear_recent_documents);
        let _ = app.read(shell::recent_documents).await;
        release_tx.send(RecentFileCheck::Available).unwrap();
        app.run_until_parked();

        assert!(
            calls.borrow().is_empty(),
            "an in-flight open superseded by Clear must not invoke the file handler"
        );
        assert!(
            app.read(shell::recent_documents).await.is_empty(),
            "nothing cleared may come back from an in-flight open"
        );

        // Also race a burst of queued records immediately followed by Clear.
        app.update(|cx| {
            for path in &burst {
                notes.record_recent_document(cx, path.clone());
            }
            shell::clear_recent_documents(cx);
        });
        assert!(
            app.read(shell::recent_documents).await.is_empty(),
            "queued records before Clear must not resurrect after Clear"
        );

        app.quit();
        app.run_until_parked();
    }

    // Restart with the same data.sqlite: still completely empty.
    let restart = cx.new_app();
    let calls = OpenedCalls::default();
    restart.update(|cx| {
        init_shell_app(cx, data_file);
        let _notes = register_file_extension(cx, "notes", &["note"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
    });
    assert!(
        restart.read(shell::recent_documents).await.is_empty(),
        "cleared entries must remain absent after restart"
    );

    restart.quit();
    restart.run_until_parked();
}

#[gpui::test]
async fn no_system_recent_list_is_ever_called(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let docs = tempfile::tempdir().unwrap();
    let available_doc = write_file(&docs.path().join("alive.note"));
    let missing_doc = write_file(&docs.path().join("missing.note"));
    let unavailable_doc = write_file(&docs.path().join("offline.note"));

    let mut app = cx.new_app();
    let calls = OpenedCalls::default();
    let system_calls: Rc<RefCell<Vec<SystemRecentCall>>> = Rc::new(RefCell::new(Vec::new()));
    let unavailable_target = unavailable_doc.clone();

    let notes = app.update(|cx| {
        init_shell_app(cx, yard_paths::Paths::under(home.path()).data_file());
        let recorded = system_calls.clone();
        shell::set_system_recent_recorder(cx, move |call| {
            recorded.borrow_mut().push(call);
        });
        shell::set_recent_file_checker(cx, move |path| {
            let unavailable_target = unavailable_target.clone();
            Box::pin(async move {
                if path == unavailable_target {
                    RecentFileCheck::Unavailable
                } else if path.exists() {
                    RecentFileCheck::Available
                } else {
                    RecentFileCheck::Missing
                }
            })
        });
        let notes = register_file_extension(cx, "notes", &["note"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
        notes
    });
    let window = open_window(&mut app);

    // Exercise every Part A operation.
    app.update(|cx| {
        shell::open_files(cx, vec![available_doc.clone()]);
        notes.record_recent_document(cx, available_doc.clone());
        notes.record_recent_document(cx, missing_doc.clone());
        notes.record_recent_document(cx, unavailable_doc.clone());
    });
    let entries = app.read(shell::recent_documents).await;
    let alive_id = entries.iter().find(|e| e.path == available_doc).unwrap().id;
    let missing_id = entries.iter().find(|e| e.path == missing_doc).unwrap().id;
    let offline_id = entries
        .iter()
        .find(|e| e.path == unavailable_doc)
        .unwrap()
        .id;

    let _ = open_picker(window, &mut app);
    fs::remove_file(&missing_doc).unwrap();
    app.update(|cx| {
        shell::open_recent_document(cx, alive_id);
        shell::open_recent_document(cx, missing_id);
        shell::open_recent_document(cx, offline_id);
    });
    app.run_until_parked();
    app.update(shell::clear_recent_documents);
    let _ = app.read(shell::recent_documents).await;

    assert!(
        system_calls.borrow().is_empty(),
        "no system recent list (including GPUI's add_recent_document) may be called in this slice: {:?}",
        *system_calls.borrow()
    );

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn shell_init_alone_does_not_install_recent_documents(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let docs = tempfile::tempdir().unwrap();
    let doc = write_file(&docs.path().join("plain.note"));

    let mut app = cx.new_app();
    let calls = OpenedCalls::default();
    let notes = app.update(|cx| {
        init_shell_app_without_documents(cx, yard_paths::Paths::under(home.path()).data_file());
        let notes = register_file_extension(cx, "notes", &["note"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
        notes
    });
    let window = open_window(&mut app);

    app.update(|cx| notes.record_recent_document(cx, doc));
    assert!(
        app.read(shell::recent_documents).await.is_empty(),
        "shell::init alone must not install recent documents"
    );

    window
        .update(&mut app, |_, window, cx| {
            window.dispatch_action(Box::new(OpenRecent), cx);
        })
        .unwrap();
    app.run_until_parked();
    draw(window, &mut app);
    assert!(
        picker_snapshot(window, &mut app).is_none(),
        "OpenRecent must not open a picker before install_recent_documents_for_tests"
    );

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn clear_after_dispatch_drops_async_handler_recording(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let data_file = yard_paths::Paths::under(home.path()).data_file();
    let docs = tempfile::tempdir().unwrap();
    let racing = write_file(&docs.path().join("async-racing.note"));
    let fresh = write_file(&docs.path().join("after-clear.note"));

    {
        let mut app = cx.new_app();
        let (dispatched_tx, dispatched_rx) = oneshot::channel::<PathBuf>();
        let (finish_read_tx, finish_read_rx) = oneshot::channel::<()>();
        let (recorded_done_tx, recorded_done_rx) = oneshot::channel::<()>();
        let dispatched_tx = Arc::new(Mutex::new(Some(dispatched_tx)));
        let finish_read_rx = Arc::new(Mutex::new(Some(finish_read_rx)));
        let recorded_done_tx = Arc::new(Mutex::new(Some(recorded_done_tx)));

        let notes = app.update(|cx| {
            init_shell_app(cx, data_file.clone());
            let notes = Extension::new(cx, "notes").unwrap();
            let handler_ext = notes.clone();
            let dispatched_tx = dispatched_tx.clone();
            let finish_read_rx = finish_read_rx.clone();
            let recorded_done_tx = recorded_done_tx.clone();
            notes.on_open_files(cx, &["note"], move |paths, cx| {
                let path = paths[0].clone();
                if let Some(tx) = dispatched_tx.lock().unwrap().take() {
                    let _ = tx.send(path.clone());
                }
                let rx = finish_read_rx.lock().unwrap().take();
                let done = recorded_done_tx.lock().unwrap().take();
                let ext = handler_ext.clone();
                cx.spawn(async move |cx| {
                    if let Some(rx) = rx {
                        let _ = rx.await;
                    }
                    cx.update(|cx| ext.record_recent_document(cx, path));
                    if let Some(tx) = done {
                        let _ = tx.send(());
                    }
                })
                .detach();
            });
            shell::extensions_loaded(cx);
            shell::files_ready(cx);
            notes
        });
        let _window = open_window(&mut app);

        app.update(|cx| notes.record_recent_document(cx, racing.clone()));
        let entries = app.read(shell::recent_documents).await;
        assert_eq!(entries.len(), 1);
        let id = entries[0].id;

        // Open the entry and wait until the file handler has been dispatched.
        app.update(|cx| shell::open_recent_document(cx, id));
        let dispatched_path = dispatched_rx.await.unwrap();
        assert_eq!(dispatched_path, racing);

        // Clear AFTER dispatch and BEFORE the handler's async read finishes.
        app.update(shell::clear_recent_documents);
        assert!(app.read(shell::recent_documents).await.is_empty());

        // Now let the handler finish reading and call record_recent_document.
        finish_read_tx.send(()).unwrap();
        recorded_done_rx.await.unwrap();
        app.run_until_parked();

        assert!(
            app.read(shell::recent_documents).await.is_empty(),
            "a recording from a reopen dispatched before Clear must be dropped"
        );

        // Subsequent unrelated recordings still work normally.
        app.update(|cx| notes.record_recent_document(cx, fresh.clone()));
        let after = app.read(shell::recent_documents).await;
        assert_eq!(
            after
                .iter()
                .map(|entry| entry.path.clone())
                .collect::<Vec<_>>(),
            vec![fresh.clone()]
        );

        app.quit();
        app.run_until_parked();
    }

    // Confirm across restart that the pre-clear entry stayed absent.
    let restart = cx.new_app();
    let calls = OpenedCalls::default();
    restart.update(|cx| {
        init_shell_app(cx, data_file);
        let _notes = register_file_extension(cx, "notes", &["note"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
    });
    let restored = restart.read(shell::recent_documents).await;
    assert_eq!(
        restored
            .iter()
            .map(|entry| entry.path.clone())
            .collect::<Vec<_>>(),
        vec![fresh]
    );

    restart.quit();
    restart.run_until_parked();
}

#[cfg(unix)]
struct RestorePermissions {
    path: PathBuf,
    mode: u32,
}

#[cfg(unix)]
impl Drop for RestorePermissions {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = fs::set_permissions(&self.path, fs::Permissions::from_mode(self.mode));
    }
}

#[gpui::test]
async fn real_probe_keeps_volume_mismatch_permission_denied_and_broken_symlink_but_removes_same_volume_missing(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let data_file = yard_paths::Paths::under(home.path()).data_file();
    let docs = tempfile::tempdir().unwrap();

    let absent_same_vol = write_file(&docs.path().join("same-volume/absent.note"));
    let different_vol = write_file(&docs.path().join("mountpoint/unmounted.note"));
    #[cfg(unix)]
    let denied_file = write_file(&docs.path().join("denied-file/secret.note"));
    #[cfg(unix)]
    let denied_dir_file = write_file(&docs.path().join("denied-dir/hidden.note"));
    #[cfg(unix)]
    let symlink_target_dir = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    let symlink_target = write_file(&symlink_target_dir.path().join("target.note"));
    #[cfg(unix)]
    let symlink_path = docs.path().join("links/dangling.note");
    #[cfg(unix)]
    {
        fs::create_dir_all(symlink_path.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&symlink_target, &symlink_path).unwrap();
    }

    // Run 1: record all files while they are reachable on disk so their real volumes are captured.
    let (absent_id, different_vol_id);
    #[cfg(unix)]
    let (denied_file_id, denied_dir_id, symlink_id);
    {
        let app = cx.new_app();
        let calls = OpenedCalls::default();
        let notes = app.update(|cx| {
            init_shell_app(cx, data_file.clone());
            let notes = register_file_extension(cx, "notes", &["note"], &calls);
            shell::extensions_loaded(cx);
            shell::files_ready(cx);
            notes
        });
        app.update(|cx| {
            notes.record_recent_document(cx, absent_same_vol.clone());
            notes.record_recent_document(cx, different_vol.clone());
            #[cfg(unix)]
            {
                notes.record_recent_document(cx, denied_file.clone());
                notes.record_recent_document(cx, denied_dir_file.clone());
                notes.record_recent_document(cx, symlink_path.clone());
            }
        });
        let entries = app.read(shell::recent_documents).await;
        absent_id = entries
            .iter()
            .find(|e| e.path == absent_same_vol)
            .unwrap()
            .id;
        different_vol_id = entries.iter().find(|e| e.path == different_vol).unwrap().id;
        #[cfg(unix)]
        {
            denied_file_id = entries.iter().find(|e| e.path == denied_file).unwrap().id;
            denied_dir_id = entries
                .iter()
                .find(|e| e.path == denied_dir_file)
                .unwrap()
                .id;
            symlink_id = entries.iter().find(|e| e.path == symlink_path).unwrap().id;
        }
        app.quit();
        app.run_until_parked();
    }

    // Simulate a mountpoint whose volume went away: the folder stays reachable on disk
    // and the file is absent, but the folder's current volume differs from the recorded volume.
    {
        let raw = rusqlite::Connection::open(&data_file).unwrap();
        let changed = raw
            .execute(
                r#"UPDATE "yard.recent_documents" SET volume = COALESCE(volume, 0) + 1 WHERE id = ?1"#,
                [i64::try_from(different_vol_id).unwrap()],
            )
            .unwrap();
        assert_eq!(changed, 1);
    }
    fs::remove_file(&different_vol).unwrap();

    // Remove the file on the same reachable volume.
    fs::remove_file(&absent_same_vol).unwrap();

    // Make the symlink dangle into an unreachable place while its parent folder stays reachable.
    #[cfg(unix)]
    drop(symlink_target_dir);

    // Run 2: exercise the REAL probe (no set_recent_file_checker override!).
    let mut app = cx.new_app();
    let calls = OpenedCalls::default();
    app.update(|cx| {
        init_shell_app(cx, data_file);
        let _notes = register_file_extension(cx, "notes", &["note"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
    });
    let window = open_window(&mut app);

    // 1. Folder whose volume changed: absent file stays as unavailable.
    app.update(|cx| shell::open_recent_document(cx, different_vol_id));
    app.run_until_parked();
    draw(window, &mut app);
    assert!(calls.borrow().is_empty());
    let after_vol = app.read(shell::recent_documents).await;
    assert!(
        after_vol.iter().any(|e| e.id == different_vol_id),
        "an entry whose parent folder is on a different volume must stay as unavailable"
    );

    // 2. Symlink pointing into an unreachable place: stays as unavailable.
    #[cfg(unix)]
    {
        app.update(|cx| shell::open_recent_document(cx, symlink_id));
        app.run_until_parked();
        draw(window, &mut app);
        assert!(calls.borrow().is_empty());
        let after_symlink = app.read(shell::recent_documents).await;
        assert!(
            after_symlink.iter().any(|e| e.id == symlink_id),
            "a symlink into an unreachable target must stay as unavailable"
        );
    }

    // 3. Permission denied on the file and on its parent folder: both stay as unavailable.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;

        let _restore_file = RestorePermissions {
            path: denied_file.clone(),
            mode: 0o644,
        };
        fs::set_permissions(&denied_file, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::File::open(&denied_file).is_err() {
            app.update(|cx| shell::open_recent_document(cx, denied_file_id));
            app.run_until_parked();
            draw(window, &mut app);
            assert!(calls.borrow().is_empty());
            let after_denied_file = app.read(shell::recent_documents).await;
            assert!(
                after_denied_file.iter().any(|e| e.id == denied_file_id),
                "a permission-denied file must stay as unavailable"
            );
        }

        let denied_dir = denied_dir_file.parent().unwrap().to_path_buf();
        let _restore_dir = RestorePermissions {
            path: denied_dir.clone(),
            mode: 0o755,
        };
        fs::set_permissions(&denied_dir, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read_dir(&denied_dir).is_err() {
            app.update(|cx| shell::open_recent_document(cx, denied_dir_id));
            app.run_until_parked();
            draw(window, &mut app);
            assert!(calls.borrow().is_empty());
            let after_denied_dir = app.read(shell::recent_documents).await;
            assert!(
                after_denied_dir.iter().any(|e| e.id == denied_dir_id),
                "an entry in a permission-denied folder must stay as unavailable"
            );
        }
    }

    // 4. File absent from a reachable folder on the SAME volume: removed as missing.
    app.update(|cx| shell::open_recent_document(cx, absent_id));
    app.run_until_parked();
    draw(window, &mut app);
    assert!(calls.borrow().is_empty());
    assert!(
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::has_toast(window, cx))
            .unwrap(),
        "removing a confirmed missing entry must show a toast"
    );
    let after_missing = app.read(shell::recent_documents).await;
    assert!(
        after_missing.iter().all(|e| e.id != absent_id),
        "a file absent from a reachable folder on the same volume must be removed as missing"
    );

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn picker_keyboard_navigation_moves_focus_and_reaches_clear(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let docs = tempfile::tempdir().unwrap();
    let first = write_file(&docs.path().join("first.note"));
    let second = write_file(&docs.path().join("second.note"));
    let third = write_file(&docs.path().join("third.note"));

    let mut app = cx.new_app();
    let calls = OpenedCalls::default();
    let notes = app.update(|cx| {
        init_shell_app(cx, yard_paths::Paths::under(home.path()).data_file());
        let notes = register_file_extension(cx, "notes", &["note"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
        notes
    });
    let window = open_window(&mut app);

    app.update(|cx| {
        notes.record_recent_document(cx, first.clone());
        notes.record_recent_document(cx, second.clone());
        notes.record_recent_document(cx, third.clone());
    });
    let _ = app.read(shell::recent_documents).await;

    let snap = open_picker(window, &mut app);
    assert_eq!(
        snap.items
            .iter()
            .map(|item| item.label.as_str())
            .collect::<Vec<_>>(),
        vec!["third.note", "second.note", "first.note"]
    );

    let mut visual = VisualTestContext::from_window(window.into(), &app);
    visual.simulate_accessibility_activation();

    let focused = |window: WindowHandle<Shell>, app: &mut TestAppContext| {
        AnyWindowHandle::from(window)
            .update(app, |_, window, cx| window.focused(cx))
            .unwrap()
    };

    // Focus stays on the query field while arrow keys and ctrl-n/ctrl-p move selection.
    let initial_tree = a11y_tree(&mut visual);
    let (input_id, _) = picker_input(&initial_tree);
    assert_eq!(initial_tree.focus, input_id);
    assert_eq!(
        picker_selected_option(&initial_tree),
        Some((0, "third.note".into()))
    );
    let query_focus =
        focused(window, &mut app).expect("opening the picker must focus the query field");

    visual.simulate_keystrokes("down");
    app.run_until_parked();
    let after_down = a11y_tree(&mut visual);
    assert_eq!(focused(window, &mut app), Some(query_focus.clone()));
    assert_eq!(after_down.focus, input_id);
    assert_eq!(
        picker_selected_option(&after_down),
        Some((1, "second.note".into()))
    );

    visual.simulate_keystrokes("down");
    app.run_until_parked();
    let after_second_down = a11y_tree(&mut visual);
    assert_eq!(focused(window, &mut app), Some(query_focus.clone()));
    assert_eq!(
        picker_selected_option(&after_second_down),
        Some((2, "first.note".into()))
    );

    visual.simulate_keystrokes("up");
    app.run_until_parked();
    let after_up = a11y_tree(&mut visual);
    assert_eq!(focused(window, &mut app), Some(query_focus.clone()));
    assert_eq!(
        picker_selected_option(&after_up),
        Some((1, "second.note".into()))
    );

    visual.simulate_keystrokes("ctrl-n");
    app.run_until_parked();
    assert_eq!(
        picker_selected_option(&a11y_tree(&mut visual)),
        Some((2, "first.note".into()))
    );
    visual.simulate_keystrokes("ctrl-p");
    app.run_until_parked();
    assert_eq!(
        picker_selected_option(&a11y_tree(&mut visual)),
        Some((1, "second.note".into()))
    );

    // Pressing Enter opens the selected row (`second.note`), not row 0 (`third.note`).
    visual.simulate_keystrokes("enter");
    app.run_until_parked();
    draw(window, &mut app);
    assert!(picker_snapshot(window, &mut app).is_none());
    assert_eq!(*calls.borrow(), vec![("notes", vec![second])]);

    // Reopen picker, Tab to Clear Recent Documents, and activate with Space.
    let _ = open_picker(window, &mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);
    visual.simulate_accessibility_activation();
    let tree = a11y_tree(&mut visual);
    let clear_label = app.read(|cx| yard_i18n::t(cx, "yard_shell.recent.clear").to_string());
    let (clear_id, _) = clear_button(&tree, &clear_label);
    let mut reached = false;
    for _ in 0..8 {
        visual.simulate_keystrokes("tab");
        draw(window, &mut app);
        if a11y_tree(&mut visual).focus == clear_id {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab must reach the Clear Recent Documents button");
    press_key(&mut visual, "space");
    app.run_until_parked();
    draw(window, &mut app);
    assert!(
        app.read(shell::recent_documents).await.is_empty(),
        "Space on Clear Recent Documents must empty the recent list"
    );
    assert!(
        picker_snapshot(window, &mut app).is_none(),
        "activating Clear with Space must close the picker"
    );

    // Record again, reopen picker, Tab to Clear Recent Documents, and activate with Enter.
    app.update(|cx| notes.record_recent_document(cx, first));
    let _ = app.read(shell::recent_documents).await;
    let _ = open_picker(window, &mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);
    visual.simulate_accessibility_activation();
    let tree = a11y_tree(&mut visual);
    let (clear_id, _) = clear_button(&tree, &clear_label);
    let mut reached = false;
    for _ in 0..8 {
        visual.simulate_keystrokes("tab");
        draw(window, &mut app);
        if a11y_tree(&mut visual).focus == clear_id {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab must reach the Clear Recent Documents button");
    press_key(&mut visual, "enter");
    app.run_until_parked();
    draw(window, &mut app);
    assert!(
        app.read(shell::recent_documents).await.is_empty(),
        "Enter on Clear Recent Documents must empty the recent list"
    );
    assert!(
        picker_snapshot(window, &mut app).is_none(),
        "activating Clear with Enter must close the picker"
    );

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn picker_page_keys_move_selection_across_many_documents(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let docs = tempfile::tempdir().unwrap();
    let paths: Vec<PathBuf> = (1..=20)
        .map(|i| write_file(&docs.path().join(format!("doc-{i:02}.note"))))
        .collect();

    let mut app = cx.new_app();
    let calls = OpenedCalls::default();
    let notes = app.update(|cx| {
        init_shell_app(cx, yard_paths::Paths::under(home.path()).data_file());
        let notes = register_file_extension(cx, "notes", &["note"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
        notes
    });
    let window = open_window(&mut app);
    app.simulate_window_resize(window.into(), size(px(800.), px(420.)));
    draw(window, &mut app);

    app.update(|cx| {
        for path in &paths {
            notes.record_recent_document(cx, path.clone());
        }
    });
    let _ = app.read(shell::recent_documents).await;

    let _ = open_picker(window, &mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);
    visual.simulate_accessibility_activation();

    let initial = a11y_tree(&mut visual);
    let (input_id, _) = picker_input(&initial);
    assert_eq!(picker_selected_option(&initial).map(|(p, _)| p), Some(0));

    visual.simulate_keystrokes("pagedown");
    app.run_until_parked();
    let after_pd = a11y_tree(&mut visual);
    assert_eq!(after_pd.focus, input_id);
    let pd_pos = picker_selected_option(&after_pd)
        .expect("selected option after pagedown")
        .0;
    assert!(
        pd_pos > 1,
        "pagedown must advance selection by more than one row, moved to {pd_pos}"
    );

    visual.simulate_keystrokes("pageup");
    app.run_until_parked();
    let after_pu = a11y_tree(&mut visual);
    assert_eq!(after_pu.focus, input_id);
    let pu_pos = picker_selected_option(&after_pu)
        .expect("selected option after pageup")
        .0;
    assert!(
        pu_pos < pd_pos,
        "pageup must move selection back up (from {pd_pos} to {pu_pos})"
    );

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn picker_search_filters_by_name_folder_space_case_and_accents(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let docs = tempfile::tempdir().unwrap();
    let cafe_note = write_file(&docs.path().join("Kế hoạch/Báo cáo quý.note"));
    let space_note = write_file(&docs.path().join("archive/meeting notes.note"));
    let other_note = write_file(&docs.path().join("scratch/plain.note"));

    let mut app = cx.new_app();
    let calls = OpenedCalls::default();
    let notes = app.update(|cx| {
        init_shell_app(cx, yard_paths::Paths::under(home.path()).data_file());
        let notes = register_file_extension(cx, "notes", &["note"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
        notes
    });
    let window = open_window(&mut app);

    app.update(|cx| {
        notes.record_recent_document(cx, cafe_note.clone());
        notes.record_recent_document(cx, space_note.clone());
        notes.record_recent_document(cx, other_note.clone());
    });
    let _ = app.read(shell::recent_documents).await;

    let _ = open_picker(window, &mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);
    visual.simulate_accessibility_activation();

    // Space is a letter of the query, never opening the selected row.
    press_key(&mut visual, "space");
    app.run_until_parked();
    assert!(
        picker_snapshot(window, &mut app).is_some(),
        "pressing Space must keep the dialog open"
    );
    assert!(
        calls.borrow().is_empty(),
        "pressing Space must not open a document"
    );
    assert_eq!(picker_input(&a11y_tree(&mut visual)).1.value(), Some(" "));

    // Searching by space-containing name filters to that document.
    replace_query(&mut visual, "meeting notes");
    app.run_until_parked();
    assert_eq!(
        picker_option_labels(&a11y_tree(&mut visual)),
        ["meeting notes.note"]
    );

    // Folder name (not in file name or parent hint) finds the document, ignoring case and accents.
    for query in ["ke hoach", "KE HOACH", "bao cao", "BAO CAO QUY", "Kế hoạch"] {
        replace_query(&mut visual, query);
        app.run_until_parked();
        assert_eq!(
            picker_option_labels(&a11y_tree(&mut visual)),
            ["Báo cáo quý.note"],
            "query {query:?} must find the document by name or folder regardless of case and accents"
        );
    }

    // Enter opens the filtered document and closes the dialog.
    replace_query(&mut visual, "cao quy");
    app.run_until_parked();
    assert_eq!(
        picker_option_labels(&a11y_tree(&mut visual)),
        ["Báo cáo quý.note"]
    );
    visual.simulate_keystrokes("enter");
    app.run_until_parked();
    draw(window, &mut app);
    assert!(picker_snapshot(window, &mut app).is_none());
    assert_eq!(*calls.borrow(), vec![("notes", vec![cafe_note])]);

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn picker_focuses_query_while_loading_filters_when_loaded_and_shows_right_empty_message(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let docs = tempfile::tempdir().unwrap();
    let alpha = write_file(&docs.path().join("alpha.note"));
    let beta = write_file(&docs.path().join("beta.note"));

    let mut app = cx.new_app();
    let calls = OpenedCalls::default();
    let notes = app.update(|cx| {
        init_shell_app(cx, yard_paths::Paths::under(home.path()).data_file());
        let notes = register_file_extension(cx, "notes", &["note"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
        notes
    });
    let window = open_window(&mut app);

    let (empty_recent, no_matches) = app.read(|cx| {
        (
            yard_i18n::t(cx, "yard_shell.recent.empty").to_string(),
            yard_i18n::t(cx, "yard_ui.no_items").to_string(),
        )
    });

    // Case 1: with zero documents, no empty message appears until loading completes.
    let mut visual = open_picker_no_pump(window, &mut app);
    assert!(
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::has_modal(window, cx))
            .unwrap(),
        "OpenRecent must open the modal before the list finishes loading"
    );
    assert!(
        picker_snapshot(window, &mut app).is_none(),
        "recent list must still be loading before background tasks run"
    );
    let loading_empty = a11y_tree(&mut visual);
    let (input_id, _) = picker_input(&loading_empty);
    assert_eq!(loading_empty.focus, input_id);
    assert!(!dialog_contains_text(&loading_empty, &empty_recent));
    assert!(!dialog_contains_text(&loading_empty, &no_matches));

    app.run_until_parked();
    let loaded_empty = a11y_tree(&mut visual);
    assert!(picker_snapshot(window, &mut app).is_some());
    assert!(
        dialog_contains_text(&loaded_empty, &empty_recent),
        "empty recent list must show {empty_recent:?}"
    );
    assert!(
        !dialog_contains_text(&loaded_empty, &no_matches),
        "empty recent list must not show the no-match message {no_matches:?}"
    );

    visual.simulate_keystrokes("escape");
    draw(window, &mut app);
    assert!(picker_snapshot(window, &mut app).is_none());

    // Case 2: with documents, query keeps focus while loading, filters once loaded,
    // and shows the shared no-match message when nothing matches.
    app.update(|cx| {
        notes.record_recent_document(cx, alpha);
        notes.record_recent_document(cx, beta);
    });
    let _ = app.read(shell::recent_documents).await;

    let mut visual = open_picker_no_pump(window, &mut app);
    assert!(
        picker_snapshot(window, &mut app).is_none(),
        "recent list must still be loading before background tasks run"
    );
    let loading = a11y_tree(&mut visual);
    let (input_id, _) = picker_input(&loading);
    assert_eq!(loading.focus, input_id);
    assert!(!dialog_contains_text(&loading, &empty_recent));
    assert!(!dialog_contains_text(&loading, &no_matches));

    // Type the older document's name while the list is still being read.
    visual.simulate_input("alpha");
    let still_loading = a11y_tree(&mut visual);
    assert_eq!(picker_input(&still_loading).1.value(), Some("alpha"));
    assert!(!dialog_contains_text(&still_loading, &empty_recent));
    assert!(!dialog_contains_text(&still_loading, &no_matches));

    app.run_until_parked();
    let loaded = a11y_tree(&mut visual);
    assert!(picker_snapshot(window, &mut app).is_some());
    assert_eq!(
        picker_option_labels(&loaded),
        ["alpha.note"],
        "text typed while loading must filter the list once it arrives"
    );

    // Query with no matches shows the shared no-match message, not "No recent documents".
    replace_query(&mut visual, "zzzz");
    app.run_until_parked();
    let unmatched = a11y_tree(&mut visual);
    assert!(picker_option_labels(&unmatched).is_empty());
    assert!(
        dialog_contains_text(&unmatched, &no_matches),
        "non-matching query with documents must show {no_matches:?}"
    );
    assert!(
        !dialog_contains_text(&unmatched, &empty_recent),
        "non-matching query with documents must not show {empty_recent:?}"
    );

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn picker_enter_twice_opens_once(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let docs = tempfile::tempdir().unwrap();
    let only = write_file(&docs.path().join("only.note"));

    let mut app = cx.new_app();
    let calls = OpenedCalls::default();
    let notes = app.update(|cx| {
        init_shell_app(cx, yard_paths::Paths::under(home.path()).data_file());
        let notes = register_file_extension(cx, "notes", &["note"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
        notes
    });
    let window = open_window(&mut app);

    app.update(|cx| notes.record_recent_document(cx, only.clone()));
    let _ = app.read(shell::recent_documents).await;

    let _ = open_picker(window, &mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);
    visual.simulate_keystrokes("enter");
    visual.simulate_keystrokes("enter");
    app.run_until_parked();
    draw(window, &mut app);

    assert!(picker_snapshot(window, &mut app).is_none());
    assert_eq!(
        *calls.borrow(),
        vec![("notes", vec![only])],
        "pressing Enter twice must open the document only once"
    );

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn picker_language_change_updates_all_texts_and_keeps_query(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let docs = tempfile::tempdir().unwrap();
    let doc = write_file(&docs.path().join("alpha.note"));

    let mut app = cx.new_app();
    let calls = OpenedCalls::default();
    let notes = app.update(|cx| {
        init_shell_app(cx, yard_paths::Paths::under(home.path()).data_file());
        let notes = register_file_extension(cx, "notes", &["note"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
        notes
    });
    let window = open_window(&mut app);

    // First verify the empty-list message switches live.
    let _ = open_picker(window, &mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);
    visual.simulate_accessibility_activation();

    let (en_title, en_clear, en_empty, en_no_matches) = app.read(|cx| {
        (
            yard_i18n::t(cx, "yard_shell.recent.title").to_string(),
            yard_i18n::t(cx, "yard_shell.recent.clear").to_string(),
            yard_i18n::t(cx, "yard_shell.recent.empty").to_string(),
            yard_i18n::t(cx, "yard_ui.no_items").to_string(),
        )
    });
    let before_empty = a11y_tree(&mut visual);
    assert_eq!(
        picker_dialog(&before_empty).1.label(),
        Some(en_title.as_str())
    );
    assert!(dialog_contains_text(&before_empty, &en_empty));

    app.update(|cx| yard_i18n::set_system_locale_for_tests(cx, Some("vi")));
    app.run_until_parked();
    let (vi_title, vi_clear, vi_empty, vi_no_matches) = app.read(|cx| {
        (
            yard_i18n::t(cx, "yard_shell.recent.title").to_string(),
            yard_i18n::t(cx, "yard_shell.recent.clear").to_string(),
            yard_i18n::t(cx, "yard_shell.recent.empty").to_string(),
            yard_i18n::t(cx, "yard_ui.no_items").to_string(),
        )
    });
    assert_ne!(vi_title, en_title);
    assert_ne!(vi_clear, en_clear);
    assert_ne!(vi_empty, en_empty);
    assert_ne!(vi_no_matches, en_no_matches);

    let after_empty = a11y_tree(&mut visual);
    assert_eq!(
        picker_dialog(&after_empty).1.label(),
        Some(vi_title.as_str())
    );
    assert!(dialog_contains_text(&after_empty, &vi_clear));
    assert!(dialog_contains_text(&after_empty, &vi_empty));
    assert!(!dialog_contains_text(&after_empty, &en_empty));

    visual.simulate_keystrokes("escape");
    draw(window, &mut app);

    // Next verify query preservation and live updates of title, clear, input label/placeholder,
    // and no-match message with documents present.
    app.update(|cx| {
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
        notes.record_recent_document(cx, doc);
    });
    let _ = app.read(shell::recent_documents).await;

    let _ = open_picker(window, &mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);
    visual.simulate_accessibility_activation();
    visual.simulate_input("zzzzzzzzzz");
    app.run_until_parked();

    let en_tree = a11y_tree(&mut visual);
    assert_eq!(picker_dialog(&en_tree).1.label(), Some(en_title.as_str()));
    assert!(dialog_contains_text(&en_tree, &en_clear));
    assert!(dialog_contains_text(&en_tree, &en_no_matches));
    let en_input_label = picker_input(&en_tree).1.label().map(str::to_owned);
    let en_input_placeholder = picker_input(&en_tree).1.placeholder().map(str::to_owned);
    assert_eq!(picker_input(&en_tree).1.value(), Some("zzzzzzzzzz"));

    app.update(|cx| yard_i18n::set_system_locale_for_tests(cx, Some("vi")));
    app.run_until_parked();

    let vi_tree = a11y_tree(&mut visual);
    assert_eq!(picker_dialog(&vi_tree).1.label(), Some(vi_title.as_str()));
    assert!(dialog_contains_text(&vi_tree, &vi_clear));
    assert!(dialog_contains_text(&vi_tree, &vi_no_matches));
    assert!(!dialog_contains_text(&vi_tree, &en_no_matches));
    assert_eq!(
        picker_input(&vi_tree).1.value(),
        Some("zzzzzzzzzz"),
        "language change must keep the query"
    );
    if let Some(en_label) = en_input_label {
        assert_ne!(
            picker_input(&vi_tree).1.label(),
            Some(en_label.as_str()),
            "query field accessible label must update on language change"
        );
    }
    if let Some(en_placeholder) = en_input_placeholder {
        assert_ne!(
            picker_input(&vi_tree).1.placeholder(),
            Some(en_placeholder.as_str()),
            "query field placeholder must update on language change"
        );
    }
    assert_eq!(
        picker_snapshot(window, &mut app).unwrap().clear_label,
        vi_clear
    );

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn public_types_debug_formatting_redacts_paths_names_and_parents(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    const CANARY_ROOT: &str = "debug-canary-root-8f12";
    const CANARY_PARENT: &str = "debug-canary-parent-3a94";
    const CANARY_FILE: &str = "debug-canary-secret-7c51.note";

    let home = tempfile::tempdir().unwrap();
    let docs = tempfile::tempdir().unwrap();
    let planted_path = write_file(
        &docs
            .path()
            .join(CANARY_ROOT)
            .join(CANARY_PARENT)
            .join(CANARY_FILE),
    );

    let app = cx.new_app();
    let calls = OpenedCalls::default();
    let notes = app.update(|cx| {
        init_shell_app(cx, yard_paths::Paths::under(home.path()).data_file());
        let notes = register_file_extension(cx, "notes", &["note"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
        notes
    });
    app.update(|cx| notes.record_recent_document(cx, planted_path.clone()));
    let entries = app.read(shell::recent_documents).await;
    assert_eq!(entries.len(), 1);

    let system_add = SystemRecentCall::Add(planted_path.clone());
    let formatted = [
        format!("{:?}", entries[0]),
        format!("{:#?}", entries[0]),
        format!("{:?}", system_add),
        format!("{:#?}", system_add),
        format!("{:?}", SystemRecentCall::Clear),
        format!("{:?}", RecentFileCheck::Available),
        format!("{:?}", RecentFileCheck::Missing),
        format!("{:?}", RecentFileCheck::Unavailable),
        format!("{:?}", OpenRecent),
    ]
    .join("\n");

    let full_path = planted_path.display().to_string();
    for secret in [full_path.as_str(), CANARY_ROOT, CANARY_PARENT, CANARY_FILE] {
        assert!(
            !formatted.contains(secret),
            "Debug formatting of public documents types leaked {secret:?}:\n{formatted}"
        );
    }

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn picker_disambiguates_equal_nested_parent_names(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let docs = tempfile::tempdir().unwrap();
    let two_deep_a = write_file(&docs.path().join("alpha/shared/report.note"));
    let two_deep_b = write_file(&docs.path().join("beta/shared/report.note"));
    let three_deep_a = write_file(&docs.path().join("org-a/team/leaf/notes.note"));
    let three_deep_b = write_file(&docs.path().join("org-b/team/leaf/notes.note"));

    let mut app = cx.new_app();
    let calls = OpenedCalls::default();
    let notes = app.update(|cx| {
        init_shell_app(cx, yard_paths::Paths::under(home.path()).data_file());
        let notes = register_file_extension(cx, "notes", &["note"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
        notes
    });
    let window = open_window(&mut app);

    app.update(|cx| {
        notes.record_recent_document(cx, two_deep_a.clone());
        notes.record_recent_document(cx, two_deep_b.clone());
        notes.record_recent_document(cx, three_deep_a.clone());
        notes.record_recent_document(cx, three_deep_b.clone());
    });
    let _ = app.read(shell::recent_documents).await;

    let snap = open_picker(window, &mut app);
    assert_eq!(snap.items.len(), 4);

    let expected_three_b = PathBuf::from("org-b")
        .join("team")
        .join("leaf")
        .to_string_lossy()
        .into_owned();
    let expected_three_a = PathBuf::from("org-a")
        .join("team")
        .join("leaf")
        .to_string_lossy()
        .into_owned();
    let expected_two_b = PathBuf::from("beta")
        .join("shared")
        .to_string_lossy()
        .into_owned();
    let expected_two_a = PathBuf::from("alpha")
        .join("shared")
        .to_string_lossy()
        .into_owned();

    assert_eq!(snap.items[0].label, "notes.note");
    assert_eq!(
        snap.items[0].parent_hint.as_deref(),
        Some(expected_three_b.as_str())
    );
    assert_eq!(snap.items[1].label, "notes.note");
    assert_eq!(
        snap.items[1].parent_hint.as_deref(),
        Some(expected_three_a.as_str())
    );
    assert_eq!(snap.items[2].label, "report.note");
    assert_eq!(
        snap.items[2].parent_hint.as_deref(),
        Some(expected_two_b.as_str())
    );
    assert_eq!(snap.items[3].label, "report.note");
    assert_eq!(
        snap.items[3].parent_hint.as_deref(),
        Some(expected_two_a.as_str())
    );

    app.quit();
    app.run_until_parked();
}

#[cfg(unix)]
#[gpui::test]
async fn picker_tells_apart_non_utf8_siblings_and_non_utf8_parents_with_same_lossy_display(
    cx: &mut TestAppContext,
) {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt as _;

    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let docs = tempfile::tempdir().unwrap();

    // Two sibling files in the exact same directory whose lossy UTF-8 display is identical.
    let sib_a = docs
        .path()
        .join("same-dir")
        .join(OsString::from_vec(b"note-\x80.note".to_vec()));
    let sib_b = docs
        .path()
        .join("same-dir")
        .join(OsString::from_vec(b"note-\x81.note".to_vec()));
    assert_eq!(
        sib_a.file_name().unwrap().to_string_lossy(),
        sib_b.file_name().unwrap().to_string_lossy()
    );

    // Two files with the same name in distinct non-UTF-8 sibling parent directories whose
    // lossy UTF-8 display is identical.
    let parent_a = docs
        .path()
        .join(OsString::from_vec(b"dir-\x80".to_vec()))
        .join("report.note");
    let parent_b = docs
        .path()
        .join(OsString::from_vec(b"dir-\x81".to_vec()))
        .join("report.note");
    assert_eq!(
        parent_a.parent().unwrap().to_string_lossy(),
        parent_b.parent().unwrap().to_string_lossy()
    );

    let mut app = cx.new_app();
    let calls = OpenedCalls::default();
    let notes = app.update(|cx| {
        init_shell_app(cx, yard_paths::Paths::under(home.path()).data_file());
        let notes = register_file_extension(cx, "notes", &["note"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
        notes
    });
    let window = open_window(&mut app);

    app.update(|cx| {
        notes.record_recent_document(cx, sib_a);
        notes.record_recent_document(cx, sib_b);
        notes.record_recent_document(cx, parent_a);
        notes.record_recent_document(cx, parent_b);
    });
    let _ = app.read(shell::recent_documents).await;

    let snap = open_picker(window, &mut app);
    assert_eq!(snap.items.len(), 4);

    // Non-UTF-8 parent collision: `report.note` rows must be told apart by escaped parent bytes.
    let parent_item_b = &snap.items[0];
    let parent_item_a = &snap.items[1];
    assert_eq!(parent_item_b.label, "report.note");
    assert_eq!(parent_item_a.label, "report.note");
    assert_ne!(
        parent_item_b.parent_hint, parent_item_a.parent_hint,
        "non-UTF-8 parent folders with identical lossy display must be told apart"
    );
    assert!(
        parent_item_b
            .parent_hint
            .as_deref()
            .is_some_and(|hint| hint.contains("\\x81")),
        "expected escaped byte \\x81 in parent hint, got {:?}",
        parent_item_b.parent_hint
    );
    assert!(
        parent_item_a
            .parent_hint
            .as_deref()
            .is_some_and(|hint| hint.contains("\\x80")),
        "expected escaped byte \\x80 in parent hint, got {:?}",
        parent_item_a.parent_hint
    );

    // Non-UTF-8 sibling name collision: rows must be told apart by escaped filename bytes.
    let sib_item_b = &snap.items[2];
    let sib_item_a = &snap.items[3];
    assert_ne!(
        (&sib_item_b.label, &sib_item_b.parent_hint),
        (&sib_item_a.label, &sib_item_a.parent_hint),
        "non-UTF-8 sibling names with identical lossy display must be told apart"
    );
    assert!(
        sib_item_b.label.contains("\\x81"),
        "expected escaped byte \\x81 in sibling label, got {:?}",
        sib_item_b.label
    );
    assert!(
        sib_item_a.label.contains("\\x80"),
        "expected escaped byte \\x80 in sibling label, got {:?}",
        sib_item_a.label
    );

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn missing_file_notice_appears_in_next_window_when_last_window_closes_during_check(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let docs = tempfile::tempdir().unwrap();
    let gone = write_file(&docs.path().join("vanished.note"));

    let mut app = cx.new_app();
    let calls = OpenedCalls::default();
    let (started_tx, started_rx) = oneshot::channel::<()>();
    let (release_tx, release_rx) = oneshot::channel::<RecentFileCheck>();
    let started_tx = Arc::new(Mutex::new(Some(started_tx)));
    let release_rx = Arc::new(Mutex::new(Some(release_rx)));

    let notes = app.update(|cx| {
        init_shell_app(cx, yard_paths::Paths::under(home.path()).data_file());
        let started_tx = started_tx.clone();
        let release_rx = release_rx.clone();
        shell::set_recent_file_checker(cx, move |_| {
            let started_tx = started_tx.clone();
            let release_rx = release_rx.clone();
            Box::pin(async move {
                if let Some(tx) = started_tx.lock().unwrap().take() {
                    let _ = tx.send(());
                }
                let rx = release_rx.lock().unwrap().take();
                match rx {
                    Some(rx) => rx.await.unwrap_or(RecentFileCheck::Missing),
                    None => RecentFileCheck::Missing,
                }
            })
        });
        let notes = register_file_extension(cx, "notes", &["note"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
        notes
    });
    let first_window = open_window(&mut app);

    app.update(|cx| notes.record_recent_document(cx, gone));
    let entries = app.read(shell::recent_documents).await;
    assert_eq!(entries.len(), 1);
    let id = entries[0].id;

    // Choose the entry, wait for the check to start, then close the last window before it finishes.
    app.update(|cx| shell::open_recent_document(cx, id));
    started_rx.await.unwrap();
    AnyWindowHandle::from(first_window)
        .update(&mut app, |_, window, _| window.remove_window())
        .unwrap();
    app.run_until_parked();
    assert!(app.read(|cx| cx.windows().is_empty()));

    // Finish the check as Missing while zero windows are open.
    release_tx.send(RecentFileCheck::Missing).unwrap();
    app.run_until_parked();

    assert!(calls.borrow().is_empty());
    assert!(
        app.read(shell::recent_documents).await.is_empty(),
        "missing entry must still be removed when the last window closed during the check"
    );

    // Open the next window: the saved missing-file notice must appear there.
    let next_window = open_window(&mut app);
    app.run_until_parked();
    draw(next_window, &mut app);
    assert!(
        AnyWindowHandle::from(next_window)
            .update(&mut app, |_, window, cx| shell::has_toast(window, cx))
            .unwrap(),
        "missing-file notice must appear in the next window when the last window closed mid-check"
    );

    // Opening another window afterward must not replay the already-shown notice.
    let third_window = open_window(&mut app);
    app.run_until_parked();
    draw(third_window, &mut app);
    assert!(
        !AnyWindowHandle::from(third_window)
            .update(&mut app, |_, window, cx| shell::has_toast(window, cx))
            .unwrap(),
        "missing-file notice must be delivered once, not repeated in subsequent windows"
    );

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn failed_database_lookup_on_open_keeps_entry_and_shows_unavailable_notice(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let data_file = yard_paths::Paths::under(home.path()).data_file();
    let docs = tempfile::tempdir().unwrap();
    let kept = write_file(&docs.path().join("kept-on-db-fail.note"));

    // Run 1: record the entry cleanly and quit.
    let id = {
        let app = cx.new_app();
        let calls = OpenedCalls::default();
        let notes = app.update(|cx| {
            init_shell_app(cx, data_file.clone());
            let notes = register_file_extension(cx, "notes", &["note"], &calls);
            shell::extensions_loaded(cx);
            shell::files_ready(cx);
            notes
        });
        app.update(|cx| notes.record_recent_document(cx, kept.clone()));
        let entries = app.read(shell::recent_documents).await;
        assert_eq!(entries.len(), 1);
        let id = entries[0].id;
        app.quit();
        app.run_until_parked();
        id
    };

    // Hold an exclusive lock on data.sqlite so the next app's database lookup fails with Busy.
    let locker = lock_database_exclusively(&data_file);

    // Run 2: open the entry while the database lookup fails.
    let mut app = cx.new_app();
    let calls = OpenedCalls::default();
    app.update(|cx| {
        init_shell_app(cx, data_file);
        let _notes = register_file_extension(cx, "notes", &["note"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
    });
    let window = open_window(&mut app);

    app.update(|cx| shell::open_recent_document(cx, id));
    app.run_until_parked();
    draw(window, &mut app);

    assert!(
        calls.borrow().is_empty(),
        "failed database lookup must not invoke the file handler"
    );
    assert!(
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::has_toast(window, cx))
            .unwrap(),
        "failed database lookup on open must show the unavailable notice"
    );

    // Release the lock: the entry must still be intact and retryable.
    locker.execute_batch("ROLLBACK;").unwrap();
    drop(locker);

    let remaining = app.read(shell::recent_documents).await;
    assert_eq!(
        remaining
            .iter()
            .map(|entry| (entry.id, entry.path.clone()))
            .collect::<Vec<_>>(),
        vec![(id, kept.clone())],
        "failed database lookup must keep the entry in the list"
    );

    app.update(|cx| shell::open_recent_document(cx, id));
    app.run_until_parked();
    assert_eq!(
        *calls.borrow(),
        vec![("notes", vec![kept])],
        "after database recovers, retrying the kept entry must succeed"
    );

    app.quit();
    app.run_until_parked();
}
