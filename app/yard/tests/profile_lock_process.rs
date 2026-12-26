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
    fs, io,
    os::unix::fs::MetadataExt as _,
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant, SystemTime},
};

type Snapshot = BTreeMap<PathBuf, (u32, Vec<u8>, SystemTime)>;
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
    let mut command = sample_command(home, stderr);
    for (name, value) in env {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    Running(command.spawn().expect("start built sample app"))
}

fn sample_command(home: &Path, stderr: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_yard"));
    command
        .env("YARD_HOME", home)
        .env("LANG", "en_US.UTF-8")
        .env("LC_ALL", "en_US.UTF-8")
        .env_remove("YARD_LIFECYCLE")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(fs::File::create(stderr).unwrap());
    command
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
    fn visit(root: &Path, folder: &Path, entries: fs::ReadDir, files: &mut Snapshot) {
        for entry in entries {
            let path = entry
                .unwrap_or_else(|error| panic!("read_dir {}: {error}", folder.display()))
                .path();
            let relative = path.strip_prefix(root).unwrap();
            if relative == Path::new("data/profile.lock") {
                continue;
            }
            // Include the transport directory and modes. Never try to read
            // a socket as a regular file or follow a link out of the profile.
            let metadata = match fs::symlink_metadata(&path) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => panic!("symlink_metadata {}: {error}", path.display()),
            };
            let bytes = if metadata.is_file() {
                match fs::read(&path) {
                    Ok(bytes) => bytes,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                    Err(error) => panic!("read {}: {error}", path.display()),
                }
            } else {
                Vec::new()
            };
            let modified = if metadata.is_dir() {
                let entries = match fs::read_dir(&path) {
                    Ok(entries) => entries,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                    Err(error) => panic!("read_dir {}: {error}", path.display()),
                };
                visit(root, &path, entries, files);
                SystemTime::UNIX_EPOCH
            } else {
                metadata.modified().unwrap()
            };
            files.insert(relative.to_owned(), (metadata.mode(), bytes, modified));
        }
    }
    let mut files = Snapshot::new();
    let entries =
        fs::read_dir(home).unwrap_or_else(|error| panic!("read_dir {}: {error}", home.display()));
    visit(home, home, entries, &mut files);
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
    let start = Instant::now();
    let mut second = launch(&home.0, &second_err);
    wait_for_already_running(&mut second.0, &second_err);
    assert!(
        start.elapsed() >= Duration::from_secs(2),
        "premature refusal"
    );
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
    let start = Instant::now();
    let mut contender = launch_with_env(
        &home.0,
        &stderr,
        &[
            ("DISPLAY", display),
            ("WAYLAND_DISPLAY", None),
            ("GPUI_HEADLESS", headless),
        ],
    );
    // exited has a ten-second deadline, and Running kills/reaps on a timeout panic.
    let status = exited(&mut contender.0);
    assert!(
        start.elapsed() >= Duration::from_secs(2),
        "premature refusal"
    );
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

#[test]
#[ignore = "starts the native sample app and needs a desktop session"]
fn a_start_during_the_previous_owners_shutdown_acquires_the_profile() {
    let home = Home::new();
    let diagnostics = Home::new();
    let paths = yard_paths::Paths::under(&home.0);
    // Model the interval between the old listener shutting down and the
    // process releasing the profile, without racing two GUI shutdowns.
    let owner = yard_paths::take_profile_lock(&paths).unwrap();
    let stderr = diagnostics.0.join("restart.stderr");
    let mut contender = launch(&home.0, &stderr);
    thread::sleep(Duration::from_millis(500));
    drop(owner);
    wait_for_start(&mut contender.0, &home.0, &stderr);
    assert!(
        !fs::read_to_string(stderr)
            .unwrap()
            .contains("is already running")
    );
}

#[cfg(target_os = "linux")]
mod competing_starts {
    use super::*;
    use std::os::unix::{fs::DirBuilderExt, net::UnixDatagram};

    const SECOND: &str = "file:///second.txt";
    const THIRD: &str = "file:///third.txt";

    fn start(home: &Home, stderr: &Path, argument: &str) -> Running {
        Running(
            sample_command(&home.0, stderr)
                .env("GPUI_HEADLESS", "1")
                .env("YARD_ALLOW_ROOT", "true")
                .env("YARD_LIFECYCLE", "debug")
                .arg(argument)
                .spawn()
                .unwrap(),
        )
    }

    // Wait for actual contention, even if a waiter no longer binds a socket.
    // A third start may already have handed its request to the waiter.
    fn waiting(child: &mut Child, stderr: &Path) -> bool {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            if child.try_wait().unwrap().is_some() {
                return false;
            }
            let log = fs::read(stderr).unwrap();
            let text = String::from_utf8_lossy(&log);
            if text
                .lines()
                .any(|line| line.contains("profile-lock") && line.contains("retry"))
            {
                return true;
            }
            assert!(Instant::now() < deadline, "no lock retry: {text}");
            thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn a_listener_that_appears_during_contention_receives_the_retry() {
        let home = Home::new();
        let diagnostics = Home::new();
        let paths = yard_paths::Paths::under(&home.0);
        let _owner = yard_paths::take_profile_lock(&paths).unwrap();
        let second_err = diagnostics.0.join("second.stderr");
        let third_err = diagnostics.0.join("third.stderr");
        let mut second = start(&home, &second_err, SECOND);
        assert!(waiting(&mut second.0, &second_err));
        let mut third = start(&home, &third_err, THIRD);
        // If the waiter accepted the datagram, the third process exits
        // successfully before takeover. Otherwise both are still waiting.
        let third_waiting = waiting(&mut third.0, &third_err);
        assert!(
            second.0.try_wait().unwrap().is_none(),
            "waiter already exited"
        );

        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(paths.instance_dir())
            .unwrap();
        let lock = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(paths.instance_lock())
            .unwrap();
        lock.lock().unwrap();
        let staging = paths.instance_dir().join("owner.sock");
        let listener = UnixDatagram::bind(&staging).unwrap();
        fs::rename(staging, paths.instance_socket()).unwrap();
        // Include the socket and lock we just installed for the owner.
        let before = snapshot(&home.0);
        drop(lock);

        for (child, stderr) in [(&mut second.0, second_err), (&mut third.0, third_err)] {
            let status = exited(child);
            let log = fs::read_to_string(stderr).unwrap();
            assert!(status.success(), "{status}: {log}");
            assert!(!log.contains("is already running"), "{log}");
        }

        // Both senders have exited. Check the complete queue for loss and duplication.
        listener.set_nonblocking(true).unwrap();
        let mut buffer = [0; 1024];
        let mut requests = Vec::new();
        loop {
            match listener.recv(&mut buffer) {
                Ok(n) => requests.push(yard_shell::decode_request(&buffer[..n]).unwrap()),
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(error) => panic!("receive: {error}"),
            }
        }
        requests.sort();
        assert_eq!(
            requests,
            [vec![SECOND], vec![THIRD]],
            "third still waiting at takeover: {third_waiting}"
        );
        assert_eq!(snapshot(&home.0), before);
    }

    fn assert_read_only_probe(existing: bool) {
        use std::os::unix::fs::PermissionsExt;

        let home = Home::new();
        let diagnostics = Home::new();
        let paths = yard_paths::Paths::under(&home.0);
        let _owner = yard_paths::take_profile_lock(&paths).unwrap();
        if existing {
            fs::create_dir(paths.instance_dir()).unwrap();
            fs::set_permissions(paths.instance_dir(), fs::Permissions::from_mode(0o755)).unwrap();
        }
        let before = snapshot(&home.0);
        let stderr = diagnostics.0.join("probe.stderr");
        let mut contender = start(&home, &stderr, SECOND);
        assert!(waiting(&mut contender.0, &stderr));
        let during = snapshot(&home.0);
        let status = exited(&mut contender.0);
        let log = fs::read_to_string(stderr).unwrap();
        assert_eq!(status.code(), Some(1), "{log}");
        assert!(log.contains("is already running"), "{log}");
        assert_eq!(during, before, "a waiting start modified the profile");
        assert_eq!(
            snapshot(&home.0),
            before,
            "a refused start modified the profile"
        );
    }

    #[test]
    fn waiting_and_refused_starts_do_not_create_an_instance_directory() {
        assert_read_only_probe(false);
    }

    #[test]
    fn waiting_and_refused_starts_do_not_chmod_the_instance_directory() {
        assert_read_only_probe(true);
    }

    #[test]
    fn an_oversized_retry_reports_the_permanent_refusal_once() {
        let home = Home::new();
        let diagnostics = Home::new();
        let paths = yard_paths::Paths::under(&home.0);
        let _owner = yard_paths::take_profile_lock(&paths).unwrap();
        let stderr = diagnostics.0.join("oversized.stderr");
        let argument = format!("file:///{}", "x".repeat(yard_shell::MAX_REQUEST_LEN));
        let reason = yard_shell::RequestError::TooLarge(argument.len() + 2).to_string();
        let mut contender = start(&home, &stderr, &argument);
        assert!(waiting(&mut contender.0, &stderr));
        // The peer appears only after the initial probe and a lock retry.
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(paths.instance_dir())
            .unwrap();
        let _listener = UnixDatagram::bind(paths.instance_socket()).unwrap();
        let status = exited(&mut contender.0);
        let log = fs::read_to_string(stderr).unwrap();
        assert_eq!(status.code(), Some(1), "{log}");
        let warnings: Vec<_> = log
            .lines()
            .filter(|line| line.contains("WARN") && line.contains(&reason))
            .collect();
        assert_eq!(warnings.len(), 1, "{log}");
        let refusals: Vec<_> = log
            .lines()
            .filter(|line| line.starts_with("yard is already running"))
            .collect();
        assert_eq!(refusals.len(), 1, "{log}");
        assert!(refusals[0].contains(&reason), "{log}");
        assert!(
            !log.lines()
                .any(|line| line.contains("profile-lock") && line.contains("] held")),
            "{log}"
        );
    }

    #[test]
    fn an_unavailable_profile_lock_warns_then_listens_and_receives_the_next_start() {
        let home = Home::new();
        let diagnostics = Home::new();
        let paths = yard_paths::Paths::under(&home.0);
        fs::create_dir_all(paths.data_dir().join("profile.lock")).unwrap();
        let first_err = diagnostics.0.join("unavailable.stderr");
        let mut first = start(&home, &first_err, SECOND);
        let wait_for = |child: &mut Child, matches: fn(&str) -> bool| {
            let deadline = Instant::now() + TIMEOUT;
            loop {
                let bytes = fs::read(&first_err).unwrap();
                let log = String::from_utf8_lossy(&bytes);
                assert!(child.try_wait().unwrap().is_none(), "owner exited: {log}");
                if log.lines().any(matches) {
                    return log.into_owned();
                }
                assert!(Instant::now() < deadline, "owner timed out: {log}");
                thread::sleep(Duration::from_millis(10));
            }
        };
        wait_for(&mut first.0, |line| {
            line.contains("instance-check") && line.contains("] listening")
        });
        let next_err = diagnostics.0.join("forwarded.stderr");
        let mut next = start(&home, &next_err, THIRD);
        assert!(
            exited(&mut next.0).success(),
            "{}",
            fs::read_to_string(next_err).unwrap()
        );
        let log = wait_for(&mut first.0, |line| {
            line.contains("instance-request")
                && line.contains("] received")
                && line.contains("paths=1")
        });
        let warnings: Vec<_> = log
            .lines()
            .filter(|line| line.contains("profile lock unavailable"))
            .collect();
        assert_eq!(warnings.len(), 1, "{log}");
        assert!(warnings[0].contains("WARN"), "{log}");
        assert!(
            log.find("profile lock unavailable").unwrap() < log.find("] listening").unwrap(),
            "{log}"
        );
    }

    #[test]
    fn a_waiter_that_ends_held_cannot_acknowledge_and_drop_a_third_start() {
        let home = Home::new();
        let diagnostics = Home::new();
        let paths = yard_paths::Paths::under(&home.0);
        let _owner = yard_paths::take_profile_lock(&paths).unwrap();
        let second_err = diagnostics.0.join("second.stderr");
        let third_err = diagnostics.0.join("third.stderr");
        let mut second = start(&home, &second_err, SECOND);
        assert!(waiting(&mut second.0, &second_err));
        let mut third = start(&home, &third_err, THIRD);
        // There is never an owner listener. Neither start was delivered.
        for (child, stderr) in [(&mut second.0, second_err), (&mut third.0, third_err)] {
            let status = exited(child);
            let log = fs::read_to_string(stderr).unwrap();
            assert_eq!(status.code(), Some(1), "undelivered start: {log}");
            assert!(log.contains("is already running"), "{log}");
        }
    }
}

#[test]
#[ignore = "requires an existing Unix test session with effective uid 0"]
fn root_is_refused_before_creating_the_home() {
    let uid = Command::new("id").arg("-u").output().unwrap();
    if !uid.status.success() || uid.stdout != b"0\n" {
        return;
    }
    let parent = Home::new();
    let home = parent.0.join("unused");
    let stderr = parent.0.join("root.stderr");
    let mut child = launch_with_env(
        &home,
        &stderr,
        &[("YARD_ALLOW_ROOT", None), ("YARD_LIFECYCLE", Some("trace"))],
    );
    let status = exited(&mut child.0);
    let text = fs::read_to_string(stderr).unwrap();
    assert_eq!(status.code(), Some(1), "{text}");
    assert_eq!(
        text.trim(),
        "yard cannot run as root. Set YARD_ALLOW_ROOT=true to allow it."
    );
    assert!(!home.try_exists().unwrap());
}
