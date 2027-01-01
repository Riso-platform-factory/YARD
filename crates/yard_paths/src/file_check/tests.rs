use super::*;

struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-paths-file-check-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // The temporary directory may already be gone.
        std::fs::remove_dir_all(&self.0).ok();
    }
}

#[test]
fn the_first_check_reports_the_state_of_the_path() {
    let temp = TempDir::new();

    let missing = temp.path().join("missing.json");
    let mut check = FileCheck::new(missing.clone());
    assert_eq!(check.check(), Some(FileState::Missing));
    assert!(!missing.exists());

    // `new` reads nothing: a file written after creation is still the first state seen.
    let path = temp.path().join("settings.json");
    let mut check = FileCheck::new(path.clone());
    std::fs::write(&path, br#"{"a": 1}"#).unwrap();
    assert_eq!(
        check.check(),
        Some(FileState::Bytes(br#"{"a": 1}"#.to_vec()))
    );
}

#[test]
fn an_unchanged_path_reports_nothing_after_the_first_check() {
    let temp = TempDir::new();

    let missing = temp.path().join("missing.json");
    let mut check = FileCheck::new(missing);
    assert_eq!(check.check(), Some(FileState::Missing));
    assert_eq!(check.check(), None);
    assert_eq!(check.check(), None);

    let path = temp.path().join("settings.json");
    std::fs::write(&path, br#"{"a": 1}"#).unwrap();
    let mut check = FileCheck::new(path);
    assert_eq!(
        check.check(),
        Some(FileState::Bytes(br#"{"a": 1}"#.to_vec()))
    );
    assert_eq!(check.check(), None);
    assert_eq!(check.check(), None);
}

#[test]
fn a_change_of_the_same_length_reports_the_new_bytes() {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    std::fs::write(&path, br#"{"a": 1}"#).unwrap();
    let mut check = FileCheck::new(path.clone());
    assert_eq!(
        check.check(),
        Some(FileState::Bytes(br#"{"a": 1}"#.to_vec()))
    );

    std::fs::write(&path, br#"{"b": 2}"#).unwrap();
    assert_eq!(
        check.check(),
        Some(FileState::Bytes(br#"{"b": 2}"#.to_vec()))
    );
    assert_eq!(check.check(), None);
}

#[test]
fn a_file_that_appears_then_disappears_reports_each_change() {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    let mut check = FileCheck::new(path.clone());
    assert_eq!(check.check(), Some(FileState::Missing));
    assert_eq!(check.check(), None);

    std::fs::write(&path, br#"{"a": 1}"#).unwrap();
    assert_eq!(
        check.check(),
        Some(FileState::Bytes(br#"{"a": 1}"#.to_vec()))
    );
    assert_eq!(check.check(), None);

    std::fs::remove_file(&path).unwrap();
    assert_eq!(check.check(), Some(FileState::Missing));
    assert_eq!(check.check(), None);
}

#[test]
fn an_unreadable_path_is_reported_once_while_its_reason_stays() {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    std::fs::create_dir(&path).unwrap();
    let mut check = FileCheck::new(path.clone());
    let Some(FileState::Unreadable(reason)) = check.check() else {
        panic!("a directory must report FileState::Unreadable");
    };
    assert!(!reason.trim().is_empty());
    assert_eq!(check.check(), None);
    assert_eq!(check.check(), None);

    // A different state after the unreadable one is a change again.
    std::fs::remove_dir(&path).unwrap();
    std::fs::write(&path, br#"{"b": 2}"#).unwrap();
    assert_eq!(
        check.check(),
        Some(FileState::Bytes(br#"{"b": 2}"#.to_vec()))
    );
    assert_eq!(check.check(), None);
}

#[test]
fn commit_if_current_discards_a_stale_read_after_set_baseline() {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    let bytes_a = br#"{"a": 1}"#.to_vec();
    let bytes_b = br#"{"b": 2}"#.to_vec();
    let bytes_x = br#"{"x": 9}"#.to_vec();
    std::fs::write(&path, &bytes_a).unwrap();

    let mut check = FileCheck::new(path.clone());
    assert_eq!(check.check(), Some(FileState::Bytes(bytes_a.clone())));
    let stale_generation = check.generation();

    // A background read observes external bytes X before an in-app write lands.
    std::fs::write(&path, &bytes_x).unwrap();
    let stale_read = read_file_state(&path);
    assert_eq!(stale_read, FileState::Bytes(bytes_x));

    // The in-app write replaces the baseline with B, advancing the generation.
    let written = FileState::Bytes(bytes_b);
    check.set_baseline(written.clone());
    let current_generation = check.generation();
    assert!(current_generation > stale_generation);

    // The stale read finishes after the write and must be discarded.
    assert_eq!(
        check.commit_if_current(stale_generation, stale_read.clone()),
        None
    );

    // The baseline stayed at B, so reading B again is unchanged.
    assert_eq!(check.commit_if_current(current_generation, written), None);

    // Restoring the exact pre-write bytes A is still reported as a change.
    let restored = FileState::Bytes(bytes_a);
    assert_eq!(
        check.commit_if_current(current_generation, restored.clone()),
        Some(restored)
    );

    // The generation moved on the accepted change, so an older read is discarded.
    assert_eq!(
        check.commit_if_current(current_generation, stale_read),
        None
    );
}

#[test]
fn commit_if_current_returns_the_state_only_when_it_changed() {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    let mut check = FileCheck::new(path.clone());

    // First commit reports Missing, then repeated Missing reports nothing.
    let missing = read_file_state(&path);
    assert_eq!(missing, FileState::Missing);
    assert_eq!(
        check.commit_if_current(check.generation(), missing),
        Some(FileState::Missing)
    );
    assert_eq!(
        check.commit_if_current(check.generation(), FileState::Missing),
        None
    );

    // Pure reads do not disturb the baseline or generation.
    let bytes_a = br#"{"a": 1}"#.to_vec();
    let bytes_b = br#"{"b": 2}"#.to_vec();
    let gen_before_read = check.generation();
    std::fs::write(&path, &bytes_a).unwrap();
    let read_a = read_file_state(&path);
    assert_eq!(read_a, FileState::Bytes(bytes_a));
    assert_eq!(check.generation(), gen_before_read);
    assert_eq!(
        check.commit_if_current(gen_before_read, FileState::Missing),
        None
    );

    // File appears: reported once, then unchanged equal bytes report nothing.
    assert_eq!(
        check.commit_if_current(check.generation(), read_a.clone()),
        Some(read_a.clone())
    );
    assert_eq!(check.commit_if_current(check.generation(), read_a), None);

    // Same-length change reports the new bytes.
    std::fs::write(&path, &bytes_b).unwrap();
    let read_b = read_file_state(&path);
    assert_eq!(read_b, FileState::Bytes(bytes_b));
    assert_eq!(
        check.commit_if_current(check.generation(), read_b.clone()),
        Some(read_b)
    );

    // Unreadable path is reported once while its reason stays the same.
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    let unreadable = read_file_state(&path);
    let FileState::Unreadable(ref reason) = unreadable else {
        panic!("a directory must report FileState::Unreadable");
    };
    assert!(!reason.trim().is_empty());
    assert_eq!(
        check.commit_if_current(check.generation(), unreadable.clone()),
        Some(unreadable.clone())
    );
    assert_eq!(
        check.commit_if_current(check.generation(), unreadable),
        None
    );

    // Removing the unreadable path transitions back to Missing.
    std::fs::remove_dir(&path).unwrap();
    let missing_again = read_file_state(&path);
    assert_eq!(missing_again, FileState::Missing);
    assert_eq!(
        check.commit_if_current(check.generation(), missing_again),
        Some(FileState::Missing)
    );
}

#[test]
fn the_generation_moves_on_baseline_replacement_and_accepted_change() {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    let bytes_a = br#"{"a": 1}"#.to_vec();
    let bytes_b = br#"{"b": 2}"#.to_vec();
    let bytes_c = br#"{"c": 3}"#.to_vec();
    std::fs::write(&path, &bytes_a).unwrap();

    let mut check = FileCheck::new(path.clone());
    let g0 = check.generation();

    // Accepted commit advances the generation.
    assert_eq!(
        check.commit_if_current(g0, FileState::Bytes(bytes_a.clone())),
        Some(FileState::Bytes(bytes_a.clone()))
    );
    let g1 = check.generation();
    assert!(g1 > g0);

    // Unchanged commit leaves the generation alone.
    assert_eq!(
        check.commit_if_current(g1, FileState::Bytes(bytes_a.clone())),
        None
    );
    assert_eq!(check.generation(), g1);

    // Stale commit leaves the generation alone.
    assert_eq!(
        check.commit_if_current(g0, FileState::Bytes(bytes_c.clone())),
        None
    );
    assert_eq!(check.generation(), g1);

    // Replacing the baseline moves the generation even for equal bytes.
    check.set_baseline(FileState::Bytes(bytes_a));
    let g2 = check.generation();
    assert!(g2 > g1);

    check.set_baseline(FileState::Bytes(bytes_b));
    let g3 = check.generation();
    assert!(g3 > g2);

    // An accepted synchronous check also advances the generation; an unchanged one does not.
    std::fs::write(&path, &bytes_c).unwrap();
    assert_eq!(check.check(), Some(FileState::Bytes(bytes_c)));
    let g4 = check.generation();
    assert!(g4 > g3);
    assert_eq!(check.check(), None);
    assert_eq!(check.generation(), g4);
}
