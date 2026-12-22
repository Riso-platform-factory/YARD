//! S10: exclusive ownership lasts exactly as long as the returned handle.
use std::time::{Duration, Instant};
use yard_paths::{
    Paths, ProfileLock, ProfileLockError, take_profile_lock, take_profile_lock_waiting,
};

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

#[test]
fn a_lock_released_during_the_wait_is_taken() {
    let home = tempfile::tempdir().unwrap();
    let paths = Paths::under(home.path());
    let mut owner = Some(take_profile_lock(&paths).unwrap());
    let mut retries = Vec::new();
    let next = take_profile_lock_waiting(&paths, Duration::from_secs(2), || {
        retries.push(Instant::now());
        if retries.len() == 3 {
            drop(owner.take());
        }
        false
    })
    .expect("the previous owner quit");
    assert_eq!(retries.len(), 3);
    for pair in retries.windows(2) {
        let interval = pair[1].duration_since(pair[0]);
        assert!(
            (Duration::from_millis(45)..Duration::from_millis(150)).contains(&interval),
            "{interval:?}"
        );
    }
    assert!(matches!(
        take_profile_lock(&paths),
        Err(ProfileLockError::Held)
    ));
    drop(next);
    assert!(take_profile_lock(&paths).is_ok());
}

#[test]
fn a_lock_that_stays_held_is_refused_after_the_wait() {
    let home = tempfile::tempdir().unwrap();
    let paths = Paths::under(home.path());
    let _owner = take_profile_lock(&paths).unwrap();
    let wait = Duration::from_millis(200);
    let mut retries = 0;
    let start = Instant::now();
    let result = take_profile_lock_waiting(&paths, wait, || {
        retries += 1;
        false
    });
    let elapsed = start.elapsed();
    assert!(matches!(result, Err(ProfileLockError::Held)));
    assert!(
        elapsed >= wait && elapsed < Duration::from_secs(1),
        "{elapsed:?}"
    );
    assert!((1..=4).contains(&retries), "{retries} retries");
}

#[test]
fn forwarding_on_the_second_retry_ends_the_wait() {
    let home = tempfile::tempdir().unwrap();
    let paths = Paths::under(home.path());
    let _owner = take_profile_lock(&paths).unwrap();
    let mut retries = 0;
    let start = Instant::now();
    let result = take_profile_lock_waiting(&paths, Duration::from_secs(2), || {
        retries += 1;
        retries == 2
    });
    assert!(
        matches!(result, Err(ProfileLockError::Forwarded)),
        "{result:?}"
    );
    assert_eq!(retries, 2);
    assert!(start.elapsed() < Duration::from_secs(1));
}

#[test]
fn unavailable_does_not_wait_or_retry() {
    let home = tempfile::tempdir().unwrap();
    let paths = Paths::under(home.path());
    std::fs::create_dir_all(paths.data_dir().join("profile.lock")).unwrap();
    let start = Instant::now();
    let result = take_profile_lock_waiting(&paths, Duration::from_secs(2), || {
        panic!("unavailable lock retried")
    });
    assert!(matches!(result, Err(ProfileLockError::Unavailable(_))));
    assert!(start.elapsed() < Duration::from_millis(500));
}
