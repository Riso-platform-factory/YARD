use std::fs;
use yard_paths::write_atomic_private;

#[test]
fn creates_parents_replaces_content_and_leaves_no_temporary_file() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("a/b/private.json");
    write_atomic_private(&path, b"one").unwrap();
    write_atomic_private(&path, b"two").unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"two");
    let names: Vec<_> = fs::read_dir(path.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["private.json"]);
}

#[cfg(unix)]
#[test]
fn file_is_owner_only_when_new_and_when_replacing_a_public_file() {
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().unwrap();
    let new_path = root.path().join("created.json");
    write_atomic_private(&new_path, b"first").unwrap();
    assert_eq!(fs::read(&new_path).unwrap(), b"first");
    assert_eq!(
        fs::metadata(&new_path).unwrap().permissions().mode() & 0o777,
        0o600
    );

    let existing_path = root.path().join("existing.json");
    fs::write(&existing_path, b"old").unwrap();
    fs::set_permissions(&existing_path, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(
        fs::metadata(&existing_path).unwrap().permissions().mode() & 0o777,
        0o644
    );

    write_atomic_private(&existing_path, b"new").unwrap();
    assert_eq!(fs::read(&existing_path).unwrap(), b"new");
    assert_eq!(
        fs::metadata(&existing_path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let mut names: Vec<_> = fs::read_dir(root.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    assert_eq!(names, ["created.json", "existing.json"]);
}

#[test]
fn a_failed_write_leaves_no_temporary_file_and_keeps_the_target() {
    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("taken");
    fs::create_dir_all(&target).unwrap();
    let kept = target.join("keep.txt");
    fs::write(&kept, b"kept").unwrap();

    assert!(write_atomic_private(&target, b"x").is_err());

    assert!(target.is_dir());
    assert_eq!(fs::read(&kept).unwrap(), b"kept");
    let root_names: Vec<_> = fs::read_dir(root.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(root_names, ["taken"]);
    let target_names: Vec<_> = fs::read_dir(&target)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(target_names, ["keep.txt"]);
}
