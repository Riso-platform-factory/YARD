#![cfg(unix)]

use std::{fs, os::unix::fs::PermissionsExt};
use yard_paths::write_atomic_if_keeping_mode;

#[test]
fn a_checked_replacement_keeps_the_mode_and_cleans_up_after_a_conflict() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("private.json");
    fs::write(&path, b"old").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();

    let replaced = write_atomic_if_keeping_mode(&path, b"new", || {
        assert_eq!(fs::read(&path)?, b"old");
        assert_eq!(fs::read_dir(dir.path())?.count(), 2);
        fs::write(&path, b"editor")?;
        Ok(false)
    })
    .unwrap();
    assert!(!replaced);
    assert_eq!(fs::read(&path).unwrap(), b"editor");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);

    assert!(write_atomic_if_keeping_mode(&path, b"new", || Ok(true)).unwrap());
    assert_eq!(fs::read(&path).unwrap(), b"new");
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}
