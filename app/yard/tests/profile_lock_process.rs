//! S10 real-binary acceptance. Linux no-display cases run without a desktop.
//! Run the ignored prompt test with a desktop session:
//! cargo test -p yard --test profile_lock_process -- --ignored --nocapture
//! Cargo builds and supplies the sample binary through CARGO_BIN_EXE_yard.
//! Linux needs X11/Wayland (Xvfb works) so the second start waits on its prompt.
//! macOS also needs a login session. Windows still needs a
//! fixture that makes its named-mutex/pipe instance check fall back to Alone.
#![cfg(unix)]

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant, SystemTime},
};

type Snapshot = BTreeMap<PathBuf, (Vec<u8>, SystemTime)>;
const TIMEOUT: Duration = Duration::from_secs(10);
static NEXT: AtomicU64 = AtomicU64::new(0);

struct Home(PathBuf);
impl Home {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let next = NEXT.fetch_add(1, Ordering::Relaxed);
        let home = Self(
            std::env::temp_dir().join(format!("yard-s10-{}-{nonce}-{next}", std::process::id())),
        );
        fs::create_dir(&home.0).unwrap();
        home
    }
}
impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Running(Child);
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn launch(home: &Path, stderr: &Path) -> Running {
    launch_with_env(home, stderr, &[])
}

fn launch_with_env(home: &Path, stderr: &Path, env: &[(&str, Option<&str>)]) -> Running {
    let mut command = Command::new(env!("CARGO_BIN_EXE_yard"));
    command
        .env("YARD_HOME", home)
        .env("LANG", "en_US.UTF-8")
        .env("LC_ALL", "en_US.UTF-8")
        .env_remove("YARD_LIFECYCLE")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(fs::File::create(stderr).unwrap());
    for (name, value) in env {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    Running(command.spawn().expect("start built sample app"))
}

fn signal(child: &Child, signal: &str) {
    assert!(
        Command::new("kill")
            .arg(signal)
            .arg(child.id().to_string())
            .status()
            .unwrap()
            .success()
    );
}

fn exited(child: &mut Child) -> ExitStatus {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        assert!(
            Instant::now() < deadline,
            "process {} did not exit within 10 seconds",
            child.id()
        );
        thread::sleep(Duration::from_millis(20));
    }
}

fn wait_for_already_running(child: &mut Child, stderr: &Path) {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        let stderr = fs::read_to_string(stderr).unwrap();
        assert!(
            child.try_wait().unwrap().is_none(),
            "second app exited before the profile check: {stderr}"
        );
        if stderr
            .lines()
            .any(|line| line.eq_ignore_ascii_case("yard is already running"))
        {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "second app did not report already running within 10 seconds: {stderr}"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

fn snapshot(home: &Path) -> Snapshot {
    fn visit(root: &Path, folder: &Path, files: &mut Snapshot) {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let relative = path.strip_prefix(root).unwrap();
            // Transport files are allowed to change in the preceding instance check.
            if relative.starts_with("data/instance") || relative == Path::new("data/profile.lock") {
                continue;
            }
            if path.is_dir() {
                // Include empty directories, but ignore directory mtimes changed
                // by the allowed instance transport and lock-file operations.
                files.insert(relative.to_owned(), (Vec::new(), SystemTime::UNIX_EPOCH));
                visit(root, &path, files);
            } else {
                files.insert(
                    relative.to_owned(),
                    (
                        fs::read(&path).unwrap(),
                        fs::metadata(&path).unwrap().modified().unwrap(),
                    ),
                );
            }
        }
    }
    let mut files = Snapshot::new();
    visit(home, home, &mut files);
    files
}

fn wait_for_start(child: &mut Child, home: &Path, stderr: &Path) {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        assert!(
            child.try_wait().unwrap().is_none(),
            "first/third app exited: {}",
            fs::read_to_string(stderr).unwrap()
        );
        if fs::metadata(home.join("logs/yard.log")).is_ok_and(|meta| meta.len() > 0) {
            // Allow startup's writers to finish before taking the baseline.
            let before = snapshot(home);
            thread::sleep(Duration::from_millis(500));
            if before == snapshot(home) {
                assert!(
                    child.try_wait().unwrap().is_none(),
                    "app exited during startup"
                );
                return;
            }
        }
        assert!(
            Instant::now() < deadline,
            "app did not reach a quiet startup within 10 seconds"
        );
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
#[ignore = "starts the native sample app and already-running prompt; needs a desktop session"]
fn second_start_cannot_write_the_profile_and_exit_releases_ownership() {
    let home = Home::new();
    let diagnostics = Home::new();
    fs::create_dir_all(home.0.join("config")).unwrap();
    fs::create_dir_all(home.0.join("data")).unwrap();
    fs::write(home.0.join("config/settings.json"), b"{}\n").unwrap();
    for file in ["session.json", "state.json"] {
        fs::write(
            home.0.join("data").join(file),
            b"{\"version\":1,\"windows\":[]}\n",
        )
        .unwrap();
    }
    #[cfg(target_os = "linux")]
    {
        // A regular file cannot be repaired into a private transport directory.
        // This forces Instance::Alone so the contender reaches the profile lock.
        fs::write(home.0.join("data/instance"), b"force Alone\n").unwrap();
    }
    let first_err = diagnostics.0.join("first.stderr");
    let mut first = launch(&home.0, &first_err);
    wait_for_start(&mut first.0, &home.0, &first_err);
    // Freeze the owner so its background saves cannot be blamed on the contender.
    signal(&first.0, "-STOP");
    thread::sleep(Duration::from_millis(100));
    let before = snapshot(&home.0);
    assert!(before.contains_key(Path::new("logs/yard.log")));
    assert!(before.contains_key(Path::new("config/settings.json")));
    assert!(before.contains_key(Path::new("data/session.json")));
    assert!(before.contains_key(Path::new("data/state.json")));
    let second_err = diagnostics.0.join("second.stderr");
    let mut second = launch(&home.0, &second_err);
    wait_for_already_running(&mut second.0, &second_err);
    // stderr precedes platform startup; allow the prompt to open before checking.
    thread::sleep(Duration::from_millis(500));
    assert_eq!(
        snapshot(&home.0),
        before,
        "second start changed profile bytes, modification times, or file membership (including session/state/database and log rotation)"
    );
    assert!(
        second.0.try_wait().unwrap().is_none(),
        "second app exited during the profile check"
    );
    // End the prompt without clicking OK; this cannot check its natural exit code.
    second.0.kill().unwrap();
    exited(&mut second.0);
    assert!(
        first.0.try_wait().unwrap().is_none(),
        "owner must survive refusal"
    );
    signal(&first.0, "-TERM");
    signal(&first.0, "-CONT");
    exited(&mut first.0);
    let third_err = diagnostics.0.join("third.stderr");
    let mut third = launch(&home.0, &third_err);
    wait_for_start(&mut third.0, &home.0, &third_err);
    assert!(
        !fs::read_to_string(&third_err)
            .unwrap()
            .contains("is already running")
    );
    signal(&third.0, "-TERM");
    exited(&mut third.0);
}

#[cfg(target_os = "linux")]
fn assert_no_display_refuses_profile(display: Option<&str>, headless: Option<&str>) {
    let home = Home::new();
    let diagnostics = Home::new();
    let paths = yard_paths::Paths::under(&home.0);
    let _owner = yard_paths::take_profile_lock(&paths).unwrap();
    // Bypass instance forwarding without launching an owner app or a desktop.
    fs::write(home.0.join("data/instance"), b"force Alone\n").unwrap();
    fs::create_dir(home.0.join("config")).unwrap();
    fs::write(home.0.join("config/settings.json"), b"{}\n").unwrap();
    fs::write(home.0.join("data/state.json"), b"{}\n").unwrap();
    let before = snapshot(&home.0);
    let stderr = diagnostics.0.join("contender.stderr");
    let mut contender = launch_with_env(
        &home.0,
        &stderr,
        &[
            ("DISPLAY", display),
            ("WAYLAND_DISPLAY", None),
            ("ZED_HEADLESS", headless),
        ],
    );
    // exited has a ten-second deadline, and Running kills/reaps on a timeout panic.
    let status = exited(&mut contender.0);
    let stderr = fs::read_to_string(stderr).unwrap();
    assert_eq!(status.code(), Some(1), "{stderr}");
    assert!(
        stderr
            .lines()
            .any(|line| line.eq_ignore_ascii_case("yard is already running")),
        "missing already-running line: {stderr}"
    );
    assert_eq!(
        snapshot(&home.0),
        before,
        "refused start wrote to the profile"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn no_display_exits_one_without_writing_the_profile() {
    assert_no_display_refuses_profile(None, None);
}

#[cfg(target_os = "linux")]
#[test]
fn empty_display_exits_one_without_writing_the_profile() {
    assert_no_display_refuses_profile(Some(""), None);
}

#[cfg(target_os = "linux")]
#[test]
fn headless_exits_one_without_writing_the_profile() {
    // A nonempty display makes this exercise the explicit headless override.
    assert_no_display_refuses_profile(Some(":99"), Some("1"));
}
