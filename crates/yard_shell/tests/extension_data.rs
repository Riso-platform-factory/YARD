#![cfg(feature = "dev")]

//! Integration tests for `documents` (#70) part D: a data folder per extension.
//!
//! Assumed APIs and test seams in `yard_shell` (kept intentionally small):
//! - `yard_shell::set_data_dir(cx: &mut App, dir: PathBuf)`:
//!   sets the application's data folder root (`yard_paths::Paths::data_dir().to_path_buf()`),
//!   called once at startup. Does not eagerly create `<data>`, `<data>/extensions`, or any
//!   extension folder.
//! - `Extension::data_dir(&self, cx: &App) -> gpui::Task<Result<PathBuf, yard_shell::DataDirError>>`:
//!   resolves `<data>/extensions/ext-<name>` off the UI thread (including on a real worker thread
//!   under `TestAppContext`), creating `<data>`, `<data>/extensions`, and `<data>/extensions/ext-<name>`
//!   lazily on first use. Refuses symlinks and Windows junctions at `<data>/extensions` or
//!   `<data>/extensions/ext-<name>` without following them or creating anything through them;
//!   refuses regular files in the way without touching them; never caches failures so a later call
//!   retries once fixed. There is no delete call in this slice.
//! - `yard_shell::DataDirError` (`Clone + Copy + Debug + Eq + PartialEq + Display + Error`):
//!   - `NotSet`: `set_data_dir` was not called.
//!   - `NotADirectory`: a non-directory, non-symlink entry (such as a regular file) occupies
//!     `<data>/extensions` or `<data>/extensions/ext-<name>`.
//!   - `Symlink`: a symlink or Windows directory junction occupies `<data>/extensions` or
//!     `<data>/extensions/ext-<name>`.
//!   - `Io(std::io::ErrorKind)`: an OS I/O error (such as `PermissionDenied`) occurred while
//!     inspecting or creating the folder.
//!     Both `Debug` and `Display` are redacted and never include paths, folder names, or OS error text.
//! - `yard_shell::set_data_dir_hook_for_tests(cx: &mut App, hook: impl Fn(&Path) -> Result<(), io::Error> + Send + Sync + 'static)`:
//!   hidden test-only seam (`#[doc(hidden)]`, gated by `cx.is_test()`) invoked on the background
//!   worker thread inside the `extension-data-dir` span immediately before filesystem resolution
//!   of `<data>/extensions/ext-<name>`. Returning `Err(error)` fails the call with
//!   `DataDirError::Io(error.kind())` without touching the filesystem or caching failure.

#[allow(dead_code)]
#[path = "support/extension_data_platform.rs"]
mod platform;

use gpui::{App, TestAppContext};
use std::{
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};
use yard_shell::{self as shell, DataDirError, Extension};

fn init_shell_base(cx: &mut App) {
    yard_settings::init(cx);
    yard_i18n::init(cx);
    yard_i18n::set_system_locale_for_tests(cx, Some("en"));
    yard_ui::init(cx);
    shell::init(cx);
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

#[cfg(unix)]
fn is_link_path(path: &Path) -> bool {
    fs::symlink_metadata(path).unwrap().file_type().is_symlink()
}

#[cfg(windows)]
fn is_link_path(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt as _;

    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    fs::symlink_metadata(path).unwrap().file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(unix)]
fn create_dir_link(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[cfg(windows)]
fn create_dir_link(target: &Path, link: &Path) {
    // Directory junctions (`mklink /J`) require no elevated privileges on Windows.
    let output = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .expect("run cmd /C mklink /J");
    assert!(
        output.status.success(),
        "failed to create Windows directory junction {} -> {}: {}{}",
        link.display(),
        target.display(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}

#[gpui::test]
async fn resolves_off_ui_thread_lazily_isolates_two_extensions_and_reuses_same_folder(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let data_root = yard_paths::Paths::under(home.path())
        .data_dir()
        .to_path_buf();
    assert_eq!(data_root, home.path().join("data"));

    let main_thread = thread::current().id();
    let app = cx.new_app();
    let executor = app.executor().clone();
    let calls: Arc<Mutex<Vec<(PathBuf, bool)>>> = Arc::new(Mutex::new(Vec::new()));

    let (notes, draw) = app.update(|cx| {
        init_shell_base(cx);
        shell::set_data_dir(cx, data_root.clone());
        let calls = calls.clone();
        let executor = executor.clone();
        shell::set_data_dir_hook_for_tests(cx, move |target| {
            let on_ui = thread::current().id() == main_thread && executor.is_main_thread();
            calls.lock().unwrap().push((target.to_path_buf(), on_ui));
            Ok(())
        });
        let notes = Extension::new(cx, "notes").unwrap();
        let draw = Extension::new(cx, "draw").unwrap();
        (notes, draw)
    });

    let extensions_root = data_root.join("extensions");
    let expected_notes = extensions_root.join("ext-notes");
    let expected_draw = extensions_root.join("ext-draw");
    assert!(
        !data_root.exists(),
        "startup and set_data_dir must not eagerly create <data>"
    );
    assert!(
        !extensions_root.exists(),
        "startup and set_data_dir must not eagerly create <data>/extensions"
    );
    assert!(!expected_notes.exists());
    assert!(!expected_draw.exists());

    // First call creates ext-notes off the UI thread and leaves ext-draw uncreated.
    let notes_dir = app.update(|cx| notes.data_dir(cx)).await.unwrap();
    assert_eq!(notes_dir, expected_notes);
    assert!(notes_dir.is_dir());
    assert!(
        !expected_draw.exists(),
        "creating one extension's folder must not create another extension's folder"
    );
    fs::write(notes_dir.join("state.bin"), b"notes-payload").unwrap();

    // Repeated calls from the same extension (and a cloned handle) return the same folder
    // with existing files preserved.
    let notes_clone = notes.clone();
    let notes_dir_again = app.update(|cx| notes.data_dir(cx)).await.unwrap();
    let notes_dir_clone = app.update(|cx| notes_clone.data_dir(cx)).await.unwrap();
    assert_eq!(notes_dir_again, expected_notes);
    assert_eq!(notes_dir_clone, expected_notes);
    assert_eq!(
        fs::read(notes_dir.join("state.bin")).unwrap(),
        b"notes-payload"
    );

    // Second extension gets its own separate, empty folder.
    let draw_dir = app.update(|cx| draw.data_dir(cx)).await.unwrap();
    assert_eq!(draw_dir, expected_draw);
    assert_ne!(draw_dir, notes_dir);
    assert!(draw_dir.is_dir());
    assert!(
        fs::read_dir(&draw_dir).unwrap().next().is_none(),
        "second extension's data folder must start empty"
    );
    fs::write(draw_dir.join("state.bin"), b"draw-payload").unwrap();
    assert_eq!(
        fs::read(notes_dir.join("state.bin")).unwrap(),
        b"notes-payload"
    );
    assert_eq!(
        fs::read(draw_dir.join("state.bin")).unwrap(),
        b"draw-payload"
    );

    // Every resolution ran off the UI thread.
    let recorded = calls.lock().unwrap().clone();
    assert_eq!(recorded.len(), 4);
    assert!(
        recorded.iter().all(|(_, on_ui)| !on_ui),
        "every ext.data_dir(cx) resolution must run off the UI thread: {recorded:#?}"
    );
    assert_eq!(
        recorded
            .iter()
            .map(|(path, _)| path.clone())
            .collect::<Vec<_>>(),
        vec![
            expected_notes.clone(),
            expected_notes.clone(),
            expected_notes,
            expected_draw,
        ]
    );

    app.quit();
    app.run_until_parked();
}

#[test]
fn production_dispatch_runs_on_real_worker_thread_distinct_from_ui_thread() {
    let home = tempfile::tempdir().unwrap();
    let data_root = yard_paths::Paths::under(home.path())
        .data_dir()
        .to_path_buf();
    let expected_notes = data_root.join("extensions").join("ext-notes");
    let observed_results: Arc<Mutex<Vec<(PathBuf, thread::ThreadId, bool)>>> =
        Arc::new(Mutex::new(Vec::new()));
    let observed_in_app = observed_results.clone();
    let data_root_in_app = data_root.clone();
    let expected_in_app = expected_notes.clone();

    let worker_runs =
        platform::run_with_real_worker(Some(expected_notes.clone()), true, move |cx, control| {
            init_shell_base(cx);
            shell::set_data_dir(cx, data_root_in_app.clone());
            let notes = Extension::new(cx, "notes").unwrap();

            assert!(
                !data_root_in_app.exists(),
                "set_data_dir and Extension::new must leave <data> absent"
            );
            assert_eq!(thread::current().id(), control.ui_thread());
            assert!(cx.background_executor().is_main_thread());

            // Start the first request while the worker thread is paused: no
            // filesystem creation may occur synchronously on the UI thread.
            let first_task = notes.data_dir(cx);
            assert!(
                !data_root_in_app.exists(),
                "ext.data_dir(cx) must not create <data> synchronously on the UI thread"
            );
            assert!(!expected_in_app.exists());
            control.release_worker();

            cx.spawn(async move |cx| {
                let first = first_task.await.expect("first production data_dir");
                assert_eq!(first, expected_in_app);
                assert!(first.is_dir());
                fs::write(first.join("marker.txt"), b"from-production-executor").unwrap();

                let (ui_thread_after_first, is_main_after_first, second_task) = cx.update(|cx| {
                    (
                        thread::current().id(),
                        cx.background_executor().is_main_thread(),
                        notes.data_dir(cx),
                    )
                });
                observed_in_app.lock().unwrap().push((
                    first,
                    ui_thread_after_first,
                    is_main_after_first,
                ));

                let second = second_task.await.expect("repeat production data_dir");
                assert_eq!(second, expected_in_app);
                assert_eq!(
                    fs::read(second.join("marker.txt")).unwrap(),
                    b"from-production-executor"
                );

                let (ui_thread_after_second, is_main_after_second) = cx.update(|cx| {
                    (
                        thread::current().id(),
                        cx.background_executor().is_main_thread(),
                    )
                });
                observed_in_app.lock().unwrap().push((
                    second,
                    ui_thread_after_second,
                    is_main_after_second,
                ));

                control.finish();
            })
            .detach();
        });

    let ui_thread = thread::current().id();
    let results = observed_results.lock().unwrap();
    assert_eq!(results.len(), 2);
    for (dir, continuation_thread, is_main) in results.iter() {
        assert_eq!(dir, &expected_notes);
        assert_eq!(*continuation_thread, ui_thread);
        assert!(*is_main);
    }

    assert!(
        worker_runs.len() >= 2,
        "expected both production data_dir calls to execute on the background worker: {worker_runs:#?}"
    );
    assert!(
        worker_runs
            .iter()
            .all(|run| run.thread_id != ui_thread && !run.is_main_thread),
        "every background worker run must execute on a thread distinct from the UI thread ({ui_thread:?}): {worker_runs:#?}"
    );
    assert!(
        worker_runs
            .iter()
            .any(|run| !run.target_existed_before && run.target_exists_after),
        "expected the background worker thread itself to create {expected_notes:?}: {worker_runs:#?}"
    );
    assert!(
        worker_runs
            .iter()
            .any(|run| run.target_existed_before && run.target_exists_after),
        "expected the repeat call to resolve the existing folder on the background worker: {worker_runs:#?}"
    );
}

#[gpui::test]
async fn configured_data_root_symlink_is_trusted_while_extension_links_are_still_refused(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();

    // Subcase A: <data> itself is a symlink (or Windows junction) -> existing real folder.
    // Trusted as configured; links at <data>/extensions/ext-<name> are still refused.
    {
        let home = tempfile::tempdir().unwrap();
        let target_home = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();

        let real_data_dir = target_home.path().join("real-data-root");
        fs::create_dir(&real_data_dir).unwrap();
        let linked_data_root = home.path().join("data");
        create_dir_link(&real_data_dir, &linked_data_root);

        let app = cx.new_app();
        let (notes, draw, linked) = app.update(|cx| {
            init_shell_base(cx);
            shell::set_data_dir(cx, linked_data_root.clone());
            (
                Extension::new(cx, "notes").unwrap(),
                Extension::new(cx, "draw").unwrap(),
                Extension::new(cx, "linked").unwrap(),
            )
        });

        let extensions_root = linked_data_root.join("extensions");
        assert!(
            !extensions_root.exists() && !real_data_dir.join("extensions").exists(),
            "set_data_dir must not eagerly create extensions under a symlinked data root"
        );

        let notes_dir = app.update(|cx| notes.data_dir(cx)).await.unwrap();
        assert_eq!(notes_dir, extensions_root.join("ext-notes"));
        assert!(notes_dir.is_dir());
        fs::write(notes_dir.join("marker.txt"), b"trusted-root-link").unwrap();
        assert_eq!(
            fs::read(
                real_data_dir
                    .join("extensions")
                    .join("ext-notes")
                    .join("marker.txt")
            )
            .unwrap(),
            b"trusted-root-link"
        );

        let notes_again = app.update(|cx| notes.data_dir(cx)).await.unwrap();
        assert_eq!(notes_again, notes_dir);
        assert_eq!(
            fs::read(notes_again.join("marker.txt")).unwrap(),
            b"trusted-root-link"
        );

        let outside_target = outside.path().join("escaped-under-linked-root");
        fs::create_dir(&outside_target).unwrap();
        let ext_link = extensions_root.join("ext-linked");
        create_dir_link(&outside_target, &ext_link);

        let err = app.update(|cx| linked.data_dir(cx)).await.unwrap_err();
        assert_eq!(err, DataDirError::Symlink);
        assert!(is_link_path(&ext_link));
        assert!(fs::read_dir(&outside_target).unwrap().next().is_none());

        let draw_dir = app.update(|cx| draw.data_dir(cx)).await.unwrap();
        assert_eq!(draw_dir, extensions_root.join("ext-draw"));
        assert!(draw_dir.is_dir());

        app.quit();
        app.run_until_parked();
    }

    // Subcase B: <data> itself is a symlink/junction, AND <data>/extensions is also a link.
    // The link at `extensions` is still refused and nothing is created through it.
    {
        let home = tempfile::tempdir().unwrap();
        let target_home = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();

        let real_data_dir = target_home.path().join("real-data-root-b");
        fs::create_dir(&real_data_dir).unwrap();
        let linked_data_root = home.path().join("data");
        create_dir_link(&real_data_dir, &linked_data_root);

        let outside_extensions = outside.path().join("escaped-extensions-under-linked-root");
        fs::create_dir(&outside_extensions).unwrap();
        let extensions_link = linked_data_root.join("extensions");
        create_dir_link(&outside_extensions, &extensions_link);

        let app = cx.new_app();
        let notes = app.update(|cx| {
            init_shell_base(cx);
            shell::set_data_dir(cx, linked_data_root);
            Extension::new(cx, "notes").unwrap()
        });

        let err = app.update(|cx| notes.data_dir(cx)).await.unwrap_err();
        assert_eq!(err, DataDirError::Symlink);
        assert!(is_link_path(&extensions_link));
        assert!(fs::read_dir(&outside_extensions).unwrap().next().is_none());

        app.quit();
        app.run_until_parked();
    }

    // Subcase C: an ancestor of <data> is a symlink/junction (such as macOS /var -> /private/var)
    // and <data> itself does not exist yet.
    {
        let home = tempfile::tempdir().unwrap();
        let target_home = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();

        let real_parent = target_home.path().join("real-parent");
        fs::create_dir(&real_parent).unwrap();
        let linked_parent = home.path().join("linked-parent");
        create_dir_link(&real_parent, &linked_parent);
        let data_root = linked_parent.join("app-data");

        let app = cx.new_app();
        let (notes, linked) = app.update(|cx| {
            init_shell_base(cx);
            shell::set_data_dir(cx, data_root.clone());
            (
                Extension::new(cx, "notes").unwrap(),
                Extension::new(cx, "linked").unwrap(),
            )
        });

        assert!(
            !data_root.exists() && !real_parent.join("app-data").exists(),
            "set_data_dir must not eagerly create <data> below a symlinked ancestor"
        );

        let notes_dir = app.update(|cx| notes.data_dir(cx)).await.unwrap();
        assert_eq!(notes_dir, data_root.join("extensions").join("ext-notes"));
        assert!(notes_dir.is_dir());
        assert!(
            real_parent
                .join("app-data")
                .join("extensions")
                .join("ext-notes")
                .is_dir()
        );

        let outside_target = outside.path().join("escaped-under-linked-ancestor");
        fs::create_dir(&outside_target).unwrap();
        let ext_link = data_root.join("extensions").join("ext-linked");
        create_dir_link(&outside_target, &ext_link);

        let err = app.update(|cx| linked.data_dir(cx)).await.unwrap_err();
        assert_eq!(err, DataDirError::Symlink);
        assert!(is_link_path(&ext_link));
        assert!(fs::read_dir(&outside_target).unwrap().next().is_none());

        app.quit();
        app.run_until_parked();
    }
}

#[gpui::test]
async fn not_set_returns_typed_error_without_creating_folders(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let app = cx.new_app();
    let notes = app.update(|cx| {
        init_shell_base(cx);
        Extension::new(cx, "notes").unwrap()
    });

    let err = app.update(|cx| notes.data_dir(cx)).await.unwrap_err();
    assert_eq!(err, DataDirError::NotSet);
    assert!(!format!("{err}").is_empty());
    assert!(!format!("{err:?}").is_empty());

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn absent_folder_removed_while_stopped_is_recreated_empty(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let data_root = yard_paths::Paths::under(home.path())
        .data_dir()
        .to_path_buf();
    let extensions_root = data_root.join("extensions");
    let expected_notes = extensions_root.join("ext-notes");

    // Run 1: create folder and store a file inside it.
    {
        let app = cx.new_app();
        let notes = app.update(|cx| {
            init_shell_base(cx);
            shell::set_data_dir(cx, data_root.clone());
            Extension::new(cx, "notes").unwrap()
        });
        let dir = app.update(|cx| notes.data_dir(cx)).await.unwrap();
        assert_eq!(dir, expected_notes);
        fs::write(dir.join("saved.txt"), b"persisted-across-restart").unwrap();
        app.quit();
        app.run_until_parked();
    }

    // Run 2: restarting without removal preserves the folder and its contents.
    {
        let app = cx.new_app();
        let notes = app.update(|cx| {
            init_shell_base(cx);
            shell::set_data_dir(cx, data_root.clone());
            Extension::new(cx, "notes").unwrap()
        });
        let dir = app.update(|cx| notes.data_dir(cx)).await.unwrap();
        assert_eq!(dir, expected_notes);
        assert_eq!(
            fs::read(dir.join("saved.txt")).unwrap(),
            b"persisted-across-restart"
        );
        app.quit();
        app.run_until_parked();
    }

    // Remove the extension's folder while the application is stopped.
    fs::remove_dir_all(&expected_notes).unwrap();
    assert!(!expected_notes.exists());

    // Run 3: asking for the folder recreates it empty.
    {
        let app = cx.new_app();
        let notes = app.update(|cx| {
            init_shell_base(cx);
            shell::set_data_dir(cx, data_root.clone());
            Extension::new(cx, "notes").unwrap()
        });
        assert!(!expected_notes.exists());
        let recreated = app.update(|cx| notes.data_dir(cx)).await.unwrap();
        assert_eq!(recreated, expected_notes);
        assert!(recreated.is_dir());
        assert!(
            fs::read_dir(&recreated).unwrap().next().is_none(),
            "recreated extension data folder must be empty"
        );
        app.quit();
        app.run_until_parked();
    }

    // Remove the entire <data>/extensions parent while stopped; Run 4 recreates both empty.
    fs::remove_dir_all(&extensions_root).unwrap();
    assert!(!extensions_root.exists());
    {
        let app = cx.new_app();
        let notes = app.update(|cx| {
            init_shell_base(cx);
            shell::set_data_dir(cx, data_root);
            Extension::new(cx, "notes").unwrap()
        });
        let recreated = app.update(|cx| notes.data_dir(cx)).await.unwrap();
        assert_eq!(recreated, expected_notes);
        assert!(recreated.is_dir());
        assert!(fs::read_dir(&recreated).unwrap().next().is_none());
        app.quit();
        app.run_until_parked();
    }
}

#[gpui::test]
async fn reserved_windows_names_are_prefixed_with_ext_on_every_system(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let data_root = yard_paths::Paths::under(home.path())
        .data_dir()
        .to_path_buf();
    let extensions_root = data_root.join("extensions");

    let reserved = ["con", "nul", "com1", "aux"];
    let app = cx.new_app();
    let handles: Vec<(&str, Extension)> = app.update(|cx| {
        init_shell_base(cx);
        shell::set_data_dir(cx, data_root.clone());
        reserved
            .iter()
            .map(|&name| (name, Extension::new(cx, name).unwrap()))
            .collect()
    });

    for (name, ext) in &handles {
        let dir = app.update(|cx| ext.data_dir(cx)).await.unwrap();
        let expected_folder_name = format!("ext-{name}");
        assert_eq!(dir, extensions_root.join(&expected_folder_name));
        assert_eq!(
            dir.file_name(),
            Some(OsStr::new(&expected_folder_name)),
            "reserved name {name:?} must receive the ext- prefix on every system"
        );
        assert!(dir.is_dir());

        let probe = dir.join("probe.txt");
        let payload = format!("payload-for-{name}");
        fs::write(&probe, payload.as_bytes()).unwrap();
        assert_eq!(fs::read_to_string(&probe).unwrap(), payload);
    }

    let mut entries: Vec<String> = fs::read_dir(&extensions_root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    entries.sort();
    assert_eq!(
        entries,
        vec!["ext-aux", "ext-com1", "ext-con", "ext-nul"],
        "only ext-prefixed folders must exist under <data>/extensions"
    );

    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn regular_file_in_the_way_returns_typed_error_and_leaves_file_untouched(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();

    // Subcase A: regular file at <data>/extensions/ext-notes.
    {
        let home = tempfile::tempdir().unwrap();
        let data_root = yard_paths::Paths::under(home.path())
            .data_dir()
            .to_path_buf();
        let extensions_root = data_root.join("extensions");
        fs::create_dir_all(&extensions_root).unwrap();

        let blocked_path = extensions_root.join("ext-notes");
        let original = b"do-not-touch-extension-file";
        fs::write(&blocked_path, original).unwrap();

        let app = cx.new_app();
        let (notes, draw) = app.update(|cx| {
            init_shell_base(cx);
            shell::set_data_dir(cx, data_root);
            (
                Extension::new(cx, "notes").unwrap(),
                Extension::new(cx, "draw").unwrap(),
            )
        });

        let err = app.update(|cx| notes.data_dir(cx)).await.unwrap_err();
        assert_eq!(err, DataDirError::NotADirectory);
        assert!(
            fs::symlink_metadata(&blocked_path)
                .unwrap()
                .file_type()
                .is_file(),
            "file in the way must remain a regular file"
        );
        assert_eq!(
            fs::read(&blocked_path).unwrap().as_slice(),
            original,
            "file in the way must be left untouched"
        );

        // A sibling extension still gets its own folder cleanly.
        let draw_dir = app.update(|cx| draw.data_dir(cx)).await.unwrap();
        assert_eq!(draw_dir, extensions_root.join("ext-draw"));
        assert!(draw_dir.is_dir());
        assert_eq!(fs::read(&blocked_path).unwrap().as_slice(), original);

        app.quit();
        app.run_until_parked();
    }

    // Subcase B: regular file at <data>/extensions itself.
    {
        let home = tempfile::tempdir().unwrap();
        let data_root = yard_paths::Paths::under(home.path())
            .data_dir()
            .to_path_buf();
        fs::create_dir_all(&data_root).unwrap();

        let extensions_file = data_root.join("extensions");
        let original = b"do-not-touch-extensions-parent";
        fs::write(&extensions_file, original).unwrap();

        let app = cx.new_app();
        let notes = app.update(|cx| {
            init_shell_base(cx);
            shell::set_data_dir(cx, data_root);
            Extension::new(cx, "notes").unwrap()
        });

        let err = app.update(|cx| notes.data_dir(cx)).await.unwrap_err();
        assert_eq!(err, DataDirError::NotADirectory);
        assert!(
            fs::symlink_metadata(&extensions_file)
                .unwrap()
                .file_type()
                .is_file()
        );
        assert_eq!(fs::read(&extensions_file).unwrap().as_slice(), original);

        app.quit();
        app.run_until_parked();
    }
}

#[gpui::test]
async fn symlink_or_junction_in_place_is_refused_and_nothing_is_followed_or_created(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();

    // Subcase A: symlink (or Windows junction) at <data>/extensions/ext-notes -> existing outside dir.
    {
        let home = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let data_root = yard_paths::Paths::under(home.path())
            .data_dir()
            .to_path_buf();
        let extensions_root = data_root.join("extensions");
        fs::create_dir_all(&extensions_root).unwrap();

        let outside_target = outside.path().join("escaped-ext-target");
        fs::create_dir(&outside_target).unwrap();
        let link_path = extensions_root.join("ext-notes");
        create_dir_link(&outside_target, &link_path);

        let app = cx.new_app();
        let (notes, draw) = app.update(|cx| {
            init_shell_base(cx);
            shell::set_data_dir(cx, data_root);
            (
                Extension::new(cx, "notes").unwrap(),
                Extension::new(cx, "draw").unwrap(),
            )
        });

        let err = app.update(|cx| notes.data_dir(cx)).await.unwrap_err();
        assert_eq!(err, DataDirError::Symlink);
        assert!(
            fs::symlink_metadata(&link_path)
                .unwrap()
                .file_type()
                .is_symlink(),
            "refused symlink/junction must remain untouched"
        );
        assert!(
            fs::read_dir(&outside_target).unwrap().next().is_none(),
            "nothing may be created inside the symlink/junction target"
        );

        // Sibling extension still resolves normally.
        let draw_dir = app.update(|cx| draw.data_dir(cx)).await.unwrap();
        assert_eq!(draw_dir, extensions_root.join("ext-draw"));
        assert!(draw_dir.is_dir());

        app.quit();
        app.run_until_parked();
    }

    // Subcase B (Unix): dangling symlink at <data>/extensions/ext-notes -> missing outside path.
    #[cfg(unix)]
    {
        let home = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let data_root = yard_paths::Paths::under(home.path())
            .data_dir()
            .to_path_buf();
        let extensions_root = data_root.join("extensions");
        fs::create_dir_all(&extensions_root).unwrap();

        let missing_target = outside.path().join("must-not-be-created");
        let link_path = extensions_root.join("ext-notes");
        create_dir_link(&missing_target, &link_path);

        let app = cx.new_app();
        let notes = app.update(|cx| {
            init_shell_base(cx);
            shell::set_data_dir(cx, data_root);
            Extension::new(cx, "notes").unwrap()
        });

        let err = app.update(|cx| notes.data_dir(cx)).await.unwrap_err();
        assert_eq!(err, DataDirError::Symlink);
        assert!(
            !missing_target.exists(),
            "dangling symlink target must never be created"
        );
        assert!(
            fs::symlink_metadata(&link_path)
                .unwrap()
                .file_type()
                .is_symlink()
        );

        app.quit();
        app.run_until_parked();
    }

    // Subcase C: symlink (or Windows junction) at <data>/extensions itself -> existing outside dir.
    {
        let home = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let data_root = yard_paths::Paths::under(home.path())
            .data_dir()
            .to_path_buf();
        fs::create_dir_all(&data_root).unwrap();

        let outside_extensions = outside.path().join("escaped-extensions-parent");
        fs::create_dir(&outside_extensions).unwrap();
        let extensions_link = data_root.join("extensions");
        create_dir_link(&outside_extensions, &extensions_link);

        let app = cx.new_app();
        let notes = app.update(|cx| {
            init_shell_base(cx);
            shell::set_data_dir(cx, data_root);
            Extension::new(cx, "notes").unwrap()
        });

        let err = app.update(|cx| notes.data_dir(cx)).await.unwrap_err();
        assert_eq!(err, DataDirError::Symlink);
        assert!(
            !outside_extensions.join("ext-notes").exists(),
            "ext-notes must not be created through a symlinked <data>/extensions"
        );
        assert!(
            fs::read_dir(&outside_extensions).unwrap().next().is_none(),
            "symlinked <data>/extensions target must remain empty"
        );
        assert!(
            fs::symlink_metadata(&extensions_link)
                .unwrap()
                .file_type()
                .is_symlink()
        );

        app.quit();
        app.run_until_parked();
    }

    // Subcase D (Unix): dangling symlink at <data>/extensions itself -> missing outside path.
    #[cfg(unix)]
    {
        let home = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let data_root = yard_paths::Paths::under(home.path())
            .data_dir()
            .to_path_buf();
        fs::create_dir_all(&data_root).unwrap();

        let missing_parent = outside.path().join("must-not-create-extensions-target");
        let extensions_link = data_root.join("extensions");
        create_dir_link(&missing_parent, &extensions_link);

        let app = cx.new_app();
        let notes = app.update(|cx| {
            init_shell_base(cx);
            shell::set_data_dir(cx, data_root);
            Extension::new(cx, "notes").unwrap()
        });

        let err = app.update(|cx| notes.data_dir(cx)).await.unwrap_err();
        assert_eq!(err, DataDirError::Symlink);
        assert!(!missing_parent.exists());
        assert!(!missing_parent.join("ext-notes").exists());
        assert!(
            fs::symlink_metadata(&extensions_link)
                .unwrap()
                .file_type()
                .is_symlink()
        );

        app.quit();
        app.run_until_parked();
    }
}

#[gpui::test]
async fn error_is_not_cached_and_next_call_succeeds_once_fixed(cx: &mut TestAppContext) {
    cx.executor().allow_parking();

    // Subcase A (cross-platform seam): first call fails with PermissionDenied, second succeeds.
    {
        let home = tempfile::tempdir().unwrap();
        let data_root = yard_paths::Paths::under(home.path())
            .data_dir()
            .to_path_buf();
        let expected = data_root.join("extensions").join("ext-notes");
        let attempts = Arc::new(AtomicUsize::new(0));

        let app = cx.new_app();
        let notes = app.update(|cx| {
            init_shell_base(cx);
            shell::set_data_dir(cx, data_root);
            let attempts = attempts.clone();
            shell::set_data_dir_hook_for_tests(cx, move |_| {
                if attempts.fetch_add(1, Ordering::SeqCst) == 0 {
                    Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "simulated permission denied",
                    ))
                } else {
                    Ok(())
                }
            });
            Extension::new(cx, "notes").unwrap()
        });

        let first = app.update(|cx| notes.data_dir(cx)).await.unwrap_err();
        assert_eq!(first, DataDirError::Io(io::ErrorKind::PermissionDenied));
        assert!(
            !expected.exists(),
            "failed first attempt must not leave a created folder behind"
        );

        let second = app.update(|cx| notes.data_dir(cx)).await.unwrap();
        assert_eq!(second, expected);
        assert!(second.is_dir());
        assert_eq!(attempts.load(Ordering::SeqCst), 2);

        app.quit();
        app.run_until_parked();
    }

    // Subcase B (real Unix permissions, no seam): read-only <data>/extensions fixed to writable.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;

        let home = tempfile::tempdir().unwrap();
        let data_root = yard_paths::Paths::under(home.path())
            .data_dir()
            .to_path_buf();
        let extensions_root = data_root.join("extensions");
        let expected = extensions_root.join("ext-notes");
        fs::create_dir_all(&extensions_root).unwrap();

        let _restore = RestorePermissions {
            path: extensions_root.clone(),
            mode: 0o755,
        };
        fs::set_permissions(&extensions_root, fs::Permissions::from_mode(0o555)).unwrap();

        // Only run the permission-denied assertion when the OS enforces 0o555 (non-root).
        let probe = extensions_root.join("ro-probe");
        if fs::create_dir(&probe).is_err() {
            let app = cx.new_app();
            let notes = app.update(|cx| {
                init_shell_base(cx);
                shell::set_data_dir(cx, data_root);
                Extension::new(cx, "notes").unwrap()
            });

            let first = app.update(|cx| notes.data_dir(cx)).await.unwrap_err();
            assert_eq!(first, DataDirError::Io(io::ErrorKind::PermissionDenied));
            assert!(!expected.exists());

            fs::set_permissions(&extensions_root, fs::Permissions::from_mode(0o755)).unwrap();

            let second = app.update(|cx| notes.data_dir(cx)).await.unwrap();
            assert_eq!(second, expected);
            assert!(second.is_dir());

            app.quit();
            app.run_until_parked();
        } else {
            let _ = fs::remove_dir(&probe);
        }
    }

    // Subcase C (real filesystem obstacle on every OS, no seam): file removed then retried.
    {
        let home = tempfile::tempdir().unwrap();
        let data_root = yard_paths::Paths::under(home.path())
            .data_dir()
            .to_path_buf();
        let extensions_root = data_root.join("extensions");
        let expected = extensions_root.join("ext-notes");
        fs::create_dir_all(&extensions_root).unwrap();
        fs::write(&expected, b"temporary-blocker").unwrap();

        let app = cx.new_app();
        let notes = app.update(|cx| {
            init_shell_base(cx);
            shell::set_data_dir(cx, data_root);
            Extension::new(cx, "notes").unwrap()
        });

        let first = app.update(|cx| notes.data_dir(cx)).await.unwrap_err();
        assert_eq!(first, DataDirError::NotADirectory);
        assert!(expected.is_file());

        fs::remove_file(&expected).unwrap();

        let second = app.update(|cx| notes.data_dir(cx)).await.unwrap();
        assert_eq!(second, expected);
        assert!(second.is_dir());

        app.quit();
        app.run_until_parked();
    }
}

#[gpui::test]
async fn disabling_extension_preserves_folder_and_module_has_no_delete_call(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let home = tempfile::tempdir().unwrap();
    let data_root = yard_paths::Paths::under(home.path())
        .data_dir()
        .to_path_buf();
    let expected_notes = data_root.join("extensions").join("ext-notes");
    let marker = expected_notes.join("journal.dat");

    // Run 1: extension `notes` enabled, creates its folder and writes data.
    {
        let app = cx.new_app();
        let notes = app.update(|cx| {
            init_shell_base(cx);
            shell::set_data_dir(cx, data_root.clone());
            let notes = Extension::new(cx, "notes").unwrap();
            shell::extensions_loaded(cx);
            notes
        });
        let dir = app.update(|cx| notes.data_dir(cx)).await.unwrap();
        assert_eq!(dir, expected_notes);
        fs::write(&marker, b"keep-across-disable").unwrap();
        app.quit();
        app.run_until_parked();
    }

    // Run 2: `notes` is disabled at startup while `draw` is enabled and uses its own folder.
    {
        let app = cx.new_app();
        let draw = app.update(|cx| {
            init_shell_base(cx);
            shell::set_data_dir(cx, data_root.clone());
            shell::set_extensions_off(cx, true);
            let _disabled_notes = Extension::new_for_startup(cx, "notes", false);
            let draw = Extension::new_for_startup(cx, "draw", true).unwrap();
            shell::extensions_loaded(cx);
            draw
        });

        let draw_dir = app.update(|cx| draw.data_dir(cx)).await.unwrap();
        assert_eq!(draw_dir, data_root.join("extensions").join("ext-draw"));
        assert!(
            expected_notes.is_dir(),
            "disabling an extension must not delete its data folder"
        );
        assert_eq!(fs::read(&marker).unwrap(), b"keep-across-disable");

        app.quit();
        app.run_until_parked();
    }
    assert!(expected_notes.is_dir());
    assert_eq!(fs::read(&marker).unwrap(), b"keep-across-disable");

    // Run 3: `notes` is enabled again and gets the exact same folder with its data intact.
    {
        let app = cx.new_app();
        let notes = app.update(|cx| {
            init_shell_base(cx);
            shell::set_data_dir(cx, data_root);
            let notes = Extension::new(cx, "notes").unwrap();
            shell::extensions_loaded(cx);
            notes
        });
        let dir = app.update(|cx| notes.data_dir(cx)).await.unwrap();
        assert_eq!(dir, expected_notes);
        assert_eq!(fs::read(&marker).unwrap(), b"keep-across-disable");
        app.quit();
        app.run_until_parked();
    }

    // Contract check: the `yard_shell/extension_data` part has no delete/remove API and never
    // removes files or directories.
    let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut module_files = Vec::new();
    for base in [src_dir.join("dev"), src_dir] {
        let single = base.join("extension_data.rs");
        if single.is_file() {
            module_files.push(single);
        }
        let nested = base.join("extension_data");
        if nested.is_dir() {
            collect_rs_files(&nested, &mut module_files);
        }
    }
    assert!(
        !module_files.is_empty(),
        "expected yard_shell/extension_data source files under src/dev/ or src/"
    );
    for file in module_files {
        let source = fs::read_to_string(&file).unwrap();
        let non_test = source.split("#[cfg(test)]").next().unwrap_or(&source);
        for forbidden in [
            "pub fn delete_",
            "pub fn remove_",
            "pub fn clear_",
            "remove_dir_all",
            "remove_dir(",
            "remove_file(",
        ] {
            assert!(
                !non_test.contains(forbidden),
                "{} must not contain {:?} in this slice",
                file.display(),
                forbidden
            );
        }
    }
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect_rs_files(&path, out);
        } else if path.extension() == Some(OsStr::new("rs")) {
            let name = path.file_name().and_then(OsStr::to_str).unwrap_or("");
            if name != "tests.rs" && !name.ends_with("_tests.rs") {
                out.push(path);
            }
        }
    }
}
