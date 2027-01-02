#![allow(clippy::single_range_in_vec_init)] // A single misspelling is a one-element range list.
//! Words for `yard_ui/spellcheck` (#78 part A): Ignore per field and language
//! until the field is dropped; Learn writing the application's per-language word
//! list atomically in its data folder, surviving a restart, accepted and not
//! suggested; failed writes reported with nothing half-written; the system's
//! dictionary never touched.
//!
//! The assumed API and seams are listed in `support/spellcheck.rs`.

#[allow(dead_code)]
#[path = "support/spellcheck.rs"]
mod support;

use gpui::{TestAppContext, TestDispatcher};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use support::*;
use tempfile::TempDir;
use yard_ui::{SPELLCHECK_DELAY, SpellcheckBackend};

/// "vườnn" composed: v, ư, ờ, n, n (8 UTF-8 bytes).
const VUONN_NFC: &str = "v\u{1B0}\u{1EDD}nn";

fn new_app(seed: u64, backend: &SpellcheckBackend, data_dir: &Path) -> TestAppContext {
    let mut cx = TestAppContext::build(TestDispatcher::new(seed), None);
    install(&mut cx, backend, data_dir);
    cx
}

fn backend_with_words() -> SpellcheckBackend {
    let backend = memory(&["en-US", "vi-VN"]);
    backend.misspell("en-US", "speling", &["spelling"]);
    backend.misspell("en-US", "teh", &["the"]);
    backend.misspell("en-US", "flurb", &["blur"]);
    backend.misspell("en-US", "flurbb", &["blur"]);
    backend.misspell("en-US", "glorp", &["glory"]);
    backend.misspell("en-US", "wordone", &["word"]);
    backend.misspell("en-US", "wordtwo", &["word"]);
    backend.misspell("en-US", "wordthree", &["word"]);
    backend.misspell("vi-VN", "speling", &[]);
    backend.misspell("vi-VN", "flurb", &[]);
    backend.misspell("vi-VN", "teh", &[]);
    backend.misspell("vi-VN", VUONN_NFC, &["v\u{1B0}\u{1EDD}n"]);
    backend.misspell("en-US", VUONN_NFC, &[]);
    backend
}

/// Captures every regular file under `root` as `(relative_path, exact_bytes)`.
fn snapshot_files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries {
            let entry = entry.unwrap();
            let path = entry.path();
            let file_type = entry.file_type().unwrap();
            if file_type.is_dir() {
                walk(base, &path, out);
            } else if file_type.is_file() {
                let rel = path.strip_prefix(base).unwrap().to_path_buf();
                let bytes = fs::read(&path).unwrap();
                out.insert(rel, bytes);
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

#[cfg(unix)]
fn collect_dirs(root: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if entry.file_type().is_ok_and(|ft| ft.is_dir()) {
                    walk(&path, out);
                }
            }
        }
        out.push(dir.to_path_buf());
    }
    let mut out = Vec::new();
    walk(root, &mut out);
    out
}

#[cfg(unix)]
struct RestorePermissions(Vec<PathBuf>);

#[cfg(unix)]
impl Drop for RestorePermissions {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt as _;
        // Restore parent directories before children so children are accessible.
        for dir in self.0.iter().rev() {
            let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o755));
        }
    }
}

#[gpui::test]
fn ignore_accepts_a_word_in_that_field_only_and_writes_nothing(cx: &mut TestAppContext) {
    let backend = backend_with_words();
    let data = TempDir::new().unwrap();
    install(cx, &backend, data.path());

    let first = ready_field(cx, "en-US");
    let second = ready_field(cx, "en-US");
    set_text(cx, &first, "a speling teh");
    set_text(cx, &second, "a speling teh");
    cx.executor().advance_clock(SPELLCHECK_DELAY);
    wait_for_misspellings(cx, &first, &[2..9, 10..13]);
    wait_for_misspellings(cx, &second, &[2..9, 10..13]);

    ignore_word(cx, &first, 2..9);
    wait_for_misspellings(cx, &first, &[10..13]);
    settle(cx);

    assert_eq!(misspellings(cx, &first), vec![10..13]);
    assert_eq!(
        misspellings(cx, &second),
        vec![2..9, 10..13],
        "ignoring in one field must not affect another field"
    );

    // Subsequent edits in the first field keep accepting the ignored word.
    type_and_wait(cx, &first, "speling again teh");
    wait_for_misspellings(cx, &first, &[14..17]);

    assert!(
        snapshot_files(data.path()).is_empty(),
        "Ignore must stay in memory and write nothing to the data folder"
    );
    no_system_dictionary_call(&backend);
}

#[gpui::test]
fn ignore_is_scoped_to_the_language_and_ends_when_the_field_is_dropped(cx: &mut TestAppContext) {
    let backend = backend_with_words();
    let data = TempDir::new().unwrap();
    install(cx, &backend, data.path());

    let first = ready_field(cx, "en-US");
    type_and_wait(cx, &first, "speling");
    wait_for_misspellings(cx, &first, &[0..7]);

    ignore_word(cx, &first, 0..7);
    wait_for_misspellings(cx, &first, &[]);

    // Switching the same field to another language does not carry the ignore over.
    set_spellcheck(cx, &first, language("vi-VN"));
    wait_for_status(cx, &first, available("vi-VN"));
    cx.executor().advance_clock(SPELLCHECK_DELAY);
    wait_for_misspellings(cx, &first, &[0..7]);

    // Dropping the field ends its ignores for future fields in the original language.
    drop(first);
    cx.run_until_parked();

    let fresh = ready_field(cx, "en-US");
    type_and_wait(cx, &fresh, "speling");
    wait_for_misspellings(cx, &fresh, &[0..7]);
    no_system_dictionary_call(&backend);
}

#[test]
fn learn_writes_per_language_word_list_accepts_across_fields_and_survives_restart() {
    let data = TempDir::new().unwrap();

    {
        let backend = backend_with_words();
        let mut cx = new_app(0, &backend, data.path());

        let first_en = ready_field(&mut cx, "en-US");
        let second_en = ready_field(&mut cx, "en-US");
        let vietnamese = ready_field(&mut cx, "vi-VN");

        set_text(&mut cx, &first_en, "flurb teh");
        set_text(&mut cx, &second_en, "flurb teh");
        set_text(&mut cx, &vietnamese, "flurb teh");
        cx.executor().advance_clock(SPELLCHECK_DELAY);
        wait_for_misspellings(&mut cx, &first_en, &[0..5, 6..9]);
        wait_for_misspellings(&mut cx, &second_en, &[0..5, 6..9]);
        wait_for_misspellings(&mut cx, &vietnamese, &[0..5, 6..9]);

        learn_word(&mut cx, &first_en, 0..5).expect("learning into a writable data dir succeeds");
        wait_for_misspellings(&mut cx, &first_en, &[6..9]);
        wait_for_misspellings(&mut cx, &second_en, &[6..9]);
        settle(&mut cx);
        assert_eq!(
            misspellings(&mut cx, &vietnamese),
            vec![0..5, 6..9],
            "learning in en-US must not accept the word in vi-VN"
        );

        let files = snapshot_files(data.path());
        assert!(
            !files.is_empty(),
            "Learn must persist the application's word list in the data folder"
        );
        no_system_dictionary_call(&backend);
    }

    // Restart: fresh TestAppContext and fresh backend against the same data folder.
    {
        let backend = backend_with_words();
        let mut cx = new_app(1, &backend, data.path());

        let english = ready_field(&mut cx, "en-US");
        let vietnamese = ready_field(&mut cx, "vi-VN");
        set_text(&mut cx, &english, "flurb teh");
        set_text(&mut cx, &vietnamese, "flurb teh");
        cx.executor().advance_clock(SPELLCHECK_DELAY);

        wait_for_misspellings(&mut cx, &english, &[6..9]);
        wait_for_misspellings(&mut cx, &vietnamese, &[0..5, 6..9]);
        no_system_dictionary_call(&backend);
    }
}

#[test]
fn learned_words_are_accepted_in_vietnamese_and_never_injected_into_suggestions() {
    let data = TempDir::new().unwrap();

    {
        let backend = backend_with_words();
        let mut cx = new_app(2, &backend, data.path());

        let english = ready_field(&mut cx, "en-US");
        let vietnamese = ready_field(&mut cx, "vi-VN");

        type_and_wait(&mut cx, &english, "flurb flurbb");
        wait_for_misspellings(&mut cx, &english, &[0..5, 6..12]);
        learn_word(&mut cx, &english, 0..5).unwrap();
        wait_for_misspellings(&mut cx, &english, &[6..12]);

        // Learned words are accepted, never added to the system's suggestions.
        assert_eq!(suggestions(&mut cx, &english, 6..12), tags(&["blur"]));

        type_and_wait(&mut cx, &vietnamese, VUONN_NFC);
        wait_for_misspellings(&mut cx, &vietnamese, &[0..VUONN_NFC.len()]);
        learn_word(&mut cx, &vietnamese, 0..VUONN_NFC.len()).unwrap();
        wait_for_misspellings(&mut cx, &vietnamese, &[]);

        no_system_dictionary_call(&backend);
    }

    // Restart: Vietnamese learned word survives UTF-8 persistence and stays scoped to vi-VN.
    {
        let backend = backend_with_words();
        let mut cx = new_app(3, &backend, data.path());

        let vietnamese = ready_field(&mut cx, "vi-VN");
        let english = ready_field(&mut cx, "en-US");
        let text = format!("{VUONN_NFC} teh");
        set_text(&mut cx, &vietnamese, &text);
        set_text(&mut cx, &english, &text);
        cx.executor().advance_clock(SPELLCHECK_DELAY);

        let teh_start = VUONN_NFC.len() + 1;
        wait_for_misspellings(&mut cx, &vietnamese, &[teh_start..text.len()]);
        wait_for_misspellings(
            &mut cx,
            &english,
            &[0..VUONN_NFC.len(), teh_start..text.len()],
        );
        no_system_dictionary_call(&backend);
    }
}

#[gpui::test]
fn a_failed_learn_reports_error_hides_the_word_and_leaves_nothing_written(cx: &mut TestAppContext) {
    let backend = backend_with_words();
    let parent = TempDir::new().unwrap();
    // A regular file where the data directory is expected guarantees a write failure everywhere.
    let blocker = parent.path().join("blocked-data-dir");
    fs::write(&blocker, b"untouched").unwrap();
    install(cx, &backend, &blocker);

    let english = ready_field(cx, "en-US");
    type_and_wait(cx, &english, "flurb");
    wait_for_misspellings(cx, &english, &[0..5]);

    let error = learn_word(cx, &english, 0..5).expect_err("unwritable data dir must fail");
    assert!(
        !format!("{error}").contains("flurb") && !format!("{error:?}").contains("flurb"),
        "a learn error must not include the learned word: {error} / {error:?}"
    );

    settle(cx);
    assert_eq!(
        misspellings(cx, &english),
        vec![0..5],
        "a failed Learn must not accept the word"
    );
    assert_eq!(fs::read(&blocker).unwrap(), b"untouched");
    assert_eq!(
        snapshot_files(parent.path()).len(),
        1,
        "a failed Learn must leave no half-written or temporary file behind"
    );
    no_system_dictionary_call(&backend);
}

#[cfg(unix)]
#[test]
fn a_failed_update_leaves_the_previous_word_list_intact_and_atomic() {
    use std::os::unix::fs::PermissionsExt as _;

    let data = TempDir::new().unwrap();
    let snapshot_before_failure;

    {
        let backend = backend_with_words();
        let mut cx = new_app(4, &backend, data.path());
        let english = ready_field(&mut cx, "en-US");

        type_and_wait(&mut cx, &english, "wordone wordtwo wordthree");
        wait_for_misspellings(&mut cx, &english, &[0..7, 8..15, 16..25]);

        learn_word(&mut cx, &english, 0..7).unwrap();
        let after_first = snapshot_files(data.path());
        assert!(!after_first.is_empty());

        learn_word(&mut cx, &english, 8..15).unwrap();
        let after_second = snapshot_files(data.path());
        assert_eq!(
            after_second.len(),
            after_first.len(),
            "updating the same language's word list must replace atomically without leftover temp files: {after_second:?}"
        );
        for path in after_second.keys() {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            assert!(
                !name.ends_with(".tmp") && !name.ends_with(".part") && !name.starts_with('.'),
                "no temporary file should remain after an atomic write: {path:?}"
            );
        }
        snapshot_before_failure = after_second;

        let dirs = collect_dirs(data.path());
        let _restore = RestorePermissions(dirs.clone());
        for dir in &dirs {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o555)).unwrap();
        }
        if fs::File::create(data.path().join(".write-probe")).is_ok() {
            // Running as root bypasses POSIX 0o555; clean up probe and skip the chmod check.
            let _ = fs::remove_file(data.path().join(".write-probe"));
            return;
        }

        let error = learn_word(&mut cx, &english, 16..25)
            .expect_err("learning into a read-only word-list directory must fail");
        assert!(
            !format!("{error}").contains("wordthree")
                && !format!("{error:?}").contains("wordthree"),
            "a failed learn error must not include the learned word"
        );
        settle(&mut cx);
        assert_eq!(
            misspellings(&mut cx, &english),
            vec![16..25],
            "failed Learn must leave earlier learned words accepted and the failed word misspelled"
        );
        no_system_dictionary_call(&backend);
    }

    assert_eq!(
        snapshot_files(data.path()),
        snapshot_before_failure,
        "a failed write must leave the existing word list byte-for-byte intact with nothing half-written"
    );

    // Restart confirms the previous word list is intact and the failed word was never saved.
    {
        let backend = backend_with_words();
        let mut cx = new_app(5, &backend, data.path());
        let english = ready_field(&mut cx, "en-US");
        type_and_wait(&mut cx, &english, "wordone wordtwo wordthree");
        wait_for_misspellings(&mut cx, &english, &[16..25]);
        no_system_dictionary_call(&backend);
    }
}

#[test]
fn concurrent_learns_in_the_same_language_lose_no_words() {
    let data = TempDir::new().unwrap();

    {
        let backend = backend_with_words();
        let mut cx = new_app(6, &backend, data.path());
        let first = ready_field(&mut cx, "en-US");
        let second = ready_field(&mut cx, "en-US");

        set_text(&mut cx, &first, "flurb glorp");
        set_text(&mut cx, &second, "flurb glorp");
        cx.executor().advance_clock(SPELLCHECK_DELAY);
        wait_for_misspellings(&mut cx, &first, &[0..5, 6..11]);
        wait_for_misspellings(&mut cx, &second, &[0..5, 6..11]);

        let flurb_target = action_target(&mut cx, &first, 0..5).unwrap();
        let glorp_target = action_target(&mut cx, &second, 6..11).unwrap();
        let learn_flurb = first.update(&mut cx, |field, cx| field.learn_word(&flurb_target, cx));
        let learn_glorp = second.update(&mut cx, |field, cx| field.learn_word(&glorp_target, cx));

        resolve(&mut cx, learn_flurb).unwrap();
        resolve(&mut cx, learn_glorp).unwrap();
        wait_for_misspellings(&mut cx, &first, &[]);
        wait_for_misspellings(&mut cx, &second, &[]);
        no_system_dictionary_call(&backend);
    }

    {
        let backend = backend_with_words();
        let mut cx = new_app(7, &backend, data.path());
        let english = ready_field(&mut cx, "en-US");
        type_and_wait(&mut cx, &english, "flurb glorp teh");
        wait_for_misspellings(&mut cx, &english, &[12..15]);
        no_system_dictionary_call(&backend);
    }
}

#[test]
fn two_processes_learning_into_one_data_folder_keep_both_words() {
    const CHILD_DATA_DIR: &str = "YARD_SPELLCHECK_LEARN_CHILD_DATA_DIR";
    const CHILD_READY: &str = "YARD_SPELLCHECK_LEARN_CHILD_READY";
    const CHILD_GO: &str = "YARD_SPELLCHECK_LEARN_CHILD_GO";
    const ROUNDS: usize = 20;

    let parent_words: Vec<String> = (0..ROUNDS)
        .map(|i| format!("parentword{}", (b'a' + i as u8) as char))
        .collect();
    let child_words: Vec<String> = (0..ROUNDS)
        .map(|i| format!("childword{}", (b'a' + i as u8) as char))
        .collect();

    if let Some(data_dir) = std::env::var_os(CHILD_DATA_DIR) {
        let ready_path = PathBuf::from(std::env::var_os(CHILD_READY).expect("child ready path"));
        let go_path = PathBuf::from(std::env::var_os(CHILD_GO).expect("child go path"));
        let backend = memory(&["en-US"]);
        for word in &child_words {
            backend.misspell("en-US", word, &[]);
        }
        let mut cx = new_app(201, &backend, Path::new(&data_dir));
        let field = ready_field(&mut cx, "en-US");
        let text = child_words.join(" ");
        type_and_wait(&mut cx, &field, &text);
        wait_until(&mut cx, "child misspellings", |cx| {
            misspellings(cx, &field).len() == child_words.len()
        });

        fs::write(&ready_path, b"ready").unwrap();
        let deadline = std::time::Instant::now() + TIMEOUT;
        while !go_path.exists() {
            assert!(
                std::time::Instant::now() < deadline,
                "child timed out waiting for go signal"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }

        let mut offset = 0;
        for word in &child_words {
            let range = offset..offset + word.len();
            learn_word(&mut cx, &field, range).expect("child process Learn must succeed");
            offset += word.len() + 1;
        }
        return;
    }

    let data = TempDir::new().unwrap();
    let coord = TempDir::new().unwrap();
    let ready_path = coord.path().join("ready");
    let go_path = coord.path().join("go");

    let exe = std::env::current_exe().expect("test binary path");
    let mut child = std::process::Command::new(exe)
        .arg("--exact")
        .arg("two_processes_learning_into_one_data_folder_keep_both_words")
        .arg("--nocapture")
        .env(CHILD_DATA_DIR, data.path())
        .env(CHILD_READY, &ready_path)
        .env(CHILD_GO, &go_path)
        .spawn()
        .expect("spawn child test process");

    let backend = memory(&["en-US"]);
    for word in &parent_words {
        backend.misspell("en-US", word, &[]);
    }
    let mut cx = new_app(200, &backend, data.path());
    let field = ready_field(&mut cx, "en-US");
    let text = parent_words.join(" ");
    type_and_wait(&mut cx, &field, &text);
    wait_until(&mut cx, "parent misspellings", |cx| {
        misspellings(cx, &field).len() == parent_words.len()
    });

    let deadline = std::time::Instant::now() + TIMEOUT;
    while !ready_path.exists() {
        if let Some(status) = child.try_wait().expect("poll child process") {
            panic!("child exited before signaling ready: {status}");
        }
        assert!(
            std::time::Instant::now() < deadline,
            "parent timed out waiting for child ready signal"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    fs::write(&go_path, b"go").unwrap();

    let mut offset = 0;
    for word in &parent_words {
        let range = offset..offset + word.len();
        learn_word(&mut cx, &field, range).expect("parent process Learn must succeed");
        offset += word.len() + 1;
    }

    let status = child.wait().expect("wait for child process");
    assert!(status.success(), "child process failed: {status}");
    drop(cx);

    // Fresh process/app state against the same data folder must accept every word from both processes.
    let verify_backend = memory(&["en-US"]);
    for word in parent_words.iter().chain(child_words.iter()) {
        verify_backend.misspell("en-US", word, &[]);
    }
    verify_backend.misspell("en-US", "teh", &["the"]);
    let mut cx = new_app(202, &verify_backend, data.path());
    let english = ready_field(&mut cx, "en-US");
    let all_text = format!("{} {} teh", parent_words.join(" "), child_words.join(" "));
    let teh_start = all_text.len() - 3;
    type_and_wait(&mut cx, &english, &all_text);
    wait_for_checks(&mut cx, &verify_backend, 1);
    wait_until(&mut cx, "verification check marks", |cx| {
        !misspellings(cx, &english).is_empty()
    });
    let remaining = misspellings(&mut cx, &english);
    let lost: Vec<&str> = remaining
        .iter()
        .map(|range| &all_text[range.clone()])
        .filter(|word| *word != "teh")
        .collect();
    assert_eq!(
        remaining,
        vec![teh_start..all_text.len()],
        "two processes learning into one data folder lost word(s): {lost:?}"
    );
    no_system_dictionary_call(&verify_backend);
}

#[cfg(unix)]
#[test]
fn a_learned_word_list_is_owner_only_when_new_and_when_replacing_a_public_file() {
    use std::collections::BTreeSet;
    use std::os::unix::fs::PermissionsExt as _;

    let data = TempDir::new().unwrap();
    let backend = backend_with_words();
    let mut cx = new_app(8, &backend, data.path());
    let english = ready_field(&mut cx, "en-US");

    type_and_wait(&mut cx, &english, "flurb flurbb");
    wait_for_misspellings(&mut cx, &english, &[0..5, 6..12]);

    learn_word(&mut cx, &english, 0..5).unwrap();
    let list_path = data.path().join("spellcheck").join("en-US.json");
    assert_eq!(
        fs::metadata(&list_path).unwrap().permissions().mode() & 0o777,
        0o600
    );

    fs::set_permissions(&list_path, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(
        fs::metadata(&list_path).unwrap().permissions().mode() & 0o777,
        0o644
    );

    learn_word(&mut cx, &english, 6..12).unwrap();
    assert_eq!(
        fs::metadata(&list_path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let saved: BTreeSet<String> =
        serde_json::from_slice(&fs::read(&list_path).unwrap()).expect("valid JSON word list");
    assert!(saved.contains("flurb"));
    assert!(saved.contains("flurbb"));
    for entry in fs::read_dir(list_path.parent().unwrap()).unwrap() {
        let name = entry.unwrap().file_name();
        let name = name.to_str().unwrap_or("");
        assert!(
            !name.ends_with(".tmp") && !name.ends_with(".part") && !name.starts_with('.'),
            "no temporary file should remain in the spellcheck folder: {name}"
        );
    }
    no_system_dictionary_call(&backend);
}
