//! S10: exclusive ownership lasts exactly as long as the returned handle.
use yard_paths::{Paths, ProfileLock, ProfileLockError, take_profile_lock};

#[test]
fn a_second_handle_is_held_until_the_first_drops() {
    let home = tempfile::tempdir().unwrap();
    let paths = Paths::under(home.path());
    let first: ProfileLock = take_profile_lock(&paths).expect("first take");
    assert!(paths.data_dir().join("profile.lock").is_file());
    assert!(matches!(
        take_profile_lock(&paths),
        Err(ProfileLockError::Held)
    ));
    drop(first);
    let _third = take_profile_lock(&paths).expect("dropping the handle releases the lock");
}

#[test]
fn different_data_folders_can_be_locked_at_once() {
    let home = tempfile::tempdir().unwrap();
    let _first = take_profile_lock(&Paths::under(home.path().join("one"))).unwrap();
    let _other = take_profile_lock(&Paths::under(home.path().join("other"))).unwrap();
}

#[cfg(unix)]
#[test]
fn a_read_only_data_folder_is_unavailable() {
    use std::os::unix::fs::PermissionsExt as _;
    let home = tempfile::tempdir().unwrap();
    let paths = Paths::under(home.path());
    std::fs::create_dir(paths.data_dir()).unwrap();
    let original = std::fs::metadata(paths.data_dir()).unwrap().permissions();
    std::fs::set_permissions(paths.data_dir(), std::fs::Permissions::from_mode(0o555)).unwrap();
    // Restore permissions before asserting, including on machines running as root.
    let probe = paths.data_dir().join("permission-probe");
    let cannot_write = std::fs::File::create(&probe).is_err();
    let result = take_profile_lock(&paths);
    std::fs::set_permissions(paths.data_dir(), original).unwrap();
    if !cannot_write {
        eprintln!("skipping read-only assertion: this user bypasses directory permissions");
        return;
    }
    assert!(matches!(result, Err(ProfileLockError::Unavailable(reason)) if !reason.is_empty()));
}

#[test]
fn a_directory_in_place_of_the_lock_is_unavailable() {
    let home = tempfile::tempdir().unwrap();
    let paths = Paths::under(home.path());
    std::fs::create_dir_all(paths.data_dir().join("profile.lock")).unwrap();
    assert!(matches!(
        take_profile_lock(&paths),
        Err(ProfileLockError::Unavailable(reason)) if !reason.is_empty()
    ));
}

#[cfg(unix)]
#[test]
fn a_symlink_is_unavailable_and_does_not_change_its_target() {
    use std::os::unix::fs::{PermissionsExt as _, symlink};
    let home = tempfile::tempdir().unwrap();
    let paths = Paths::under(home.path().join("profile"));
    std::fs::create_dir_all(paths.data_dir()).unwrap();
    let target = home.path().join("elsewhere");
    let contents = b"this file is not the profile lock\n";
    std::fs::write(&target, contents).unwrap();
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o640)).unwrap();
    let original_mode = std::fs::metadata(&target).unwrap().permissions().mode();
    symlink(&target, paths.data_dir().join("profile.lock")).unwrap();
    let result = take_profile_lock(&paths);
    assert_eq!(std::fs::read(&target).unwrap(), contents);
    assert_eq!(
        std::fs::metadata(&target).unwrap().permissions().mode(),
        original_mode
    );
    assert!(matches!(result, Err(ProfileLockError::Unavailable(_))));
}
