#[cfg(unix)]
use yard_paths::{Paths, ProfileLockError, take_profile_lock};

#[cfg(unix)]
#[test]
fn a_fifo_is_unavailable_without_hanging() {
    use std::{
        process::Command,
        thread,
        time::{Duration, Instant},
    };
    const CHILD_HOME: &str = "YARD_PROFILE_LOCK_FIFO_CHILD";
    if let Some(home) = std::env::var_os(CHILD_HOME) {
        assert!(matches!(
            take_profile_lock(&Paths::under(home)),
            Err(ProfileLockError::Unavailable(_))
        ));
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let paths = Paths::under(home.path());
    std::fs::create_dir_all(paths.data_dir()).unwrap();
    assert!(
        Command::new("mkfifo")
            .arg(paths.data_dir().join("profile.lock"))
            .status()
            .unwrap()
            .success()
    );
    // An accidentally blocking open must not hang the test runner itself.
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "a_fifo_is_unavailable_without_hanging",
            "--nocapture",
        ])
        .env(CHILD_HOME, home.path())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success(), "FIFO lock child failed: {status}");
            break;
        }
        if Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("opening a FIFO as the profile lock hung for 10 seconds");
        }
        thread::sleep(Duration::from_millis(20));
    }
}
