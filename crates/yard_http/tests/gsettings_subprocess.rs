//! YARD#140, review 1. The `gsettings` subprocess itself, on Linux: a fake
//! `gsettings` (a shell script) is run by the production code, with its
//! production deadline, through the seam
//!
//! ```ignore
//! /// The settings source of a GNOME session outside a Flatpak, with no
//! /// `kioslaverc`, where `gsettings` is `program`: what
//! /// `desktop_source_for_tests("GNOME", false, KdeFile::Missing, <the run>)`
//! /// returns for the real run of `program`.
//! #[cfg(all(target_os = "linux", feature = "test-support"))]
//! pub fn gsettings_program_for_tests(
//!     program: &std::path::Path,
//! ) -> Result<Option<(&'static str, String)>, String>
//! ```
//!
//! The settings are read within the request's open deadline, 10 seconds.
#![cfg(all(target_os = "linux", feature = "test-support"))]

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

/// The request's open deadline: the settings are read within it.
const DEADLINE: Duration = Duration::from_secs(10);

/// The lines every fake starts with: it is run as `gsettings` is, or it
/// exits with a status no case expects.
const CHECK_ARGUMENTS: &str = "#!/bin/sh\n[ \"$#\" = 2 ] && [ \"$1\" = list-recursively ] && [ \"$2\" = org.gnome.system.proxy ] && [ \"$LC_ALL\" = C ] || { echo 'unexpected call' >&2; exit 64; }\n";

/// One test at a time: a script is written and then run, and a process
/// started by another test in between would hold it open for writing.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// A folder of this test, removed when dropped.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("yard-gsettings-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    /// Writes a fake `gsettings` that checks how it is called, then runs `body`.
    fn gsettings(&self, body: &str) -> PathBuf {
        let path = self.0.join("gsettings");
        fs::write(&path, format!("{CHECK_ARGUMENTS}{body}")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// What the seam returns: the settings' kind and text, no source, or a refusal.
type SourceResult = Result<Option<(&'static str, String)>, String>;

/// Runs the production source decision with `program` as `gsettings`, and
/// gives the result with the time it took.
fn run(program: &Path) -> (SourceResult, Duration) {
    let started = Instant::now();
    let result = yard_http::gsettings_program_for_tests(program);
    (result, started.elapsed())
}

/// Whether `text` is a proxy error that names `network.proxy` and holds
/// none of `private`.
fn is_proxy_error(text: &str, private: &[&str]) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("proxy")
        && lower.contains("set network.proxy")
        && !private
            .iter()
            .any(|value| lower.contains(&value.to_ascii_lowercase()))
}

// Fails before the fix: the output is read only after the program exits, so
// a program that prints more than a pipe holds never exits, and the read
// times out.
#[test]
fn a_gsettings_answer_larger_than_a_pipe_is_read_in_full() {
    let _one = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let folder = Folder::new("large");
    // More than 128 KB, as a long bypass list makes it.
    let mut dump = String::from(
        "org.gnome.system.proxy mode 'manual'\norg.gnome.system.proxy.https host 'large.example'\norg.gnome.system.proxy.https port 8443\norg.gnome.system.proxy ignore-hosts [",
    );
    for index in 0..8000 {
        dump.push_str(&format!("'host-{index:05}.bypass.example', "));
    }
    dump.push_str("'localhost']\norg.gnome.system.proxy use-same-proxy false\n");
    assert!(dump.len() > 128 * 1024, "{}", dump.len());
    let dump_path = folder.0.join("dump.txt");
    fs::write(&dump_path, &dump).unwrap();
    let program = folder.gsettings(&format!("cat '{}'\n", dump_path.display()));

    let (result, elapsed) = run(&program);
    match &result {
        Ok(Some((kind, text))) => {
            assert_eq!(*kind, "gnome");
            assert_eq!(text.len(), dump.len(), "the whole answer is read");
            assert!(*text == dump, "the answer is read as printed");
        }
        other => panic!(
            "a {} byte answer is read in full, not refused: {other:?} after {elapsed:?}",
            dump.len()
        ),
    }
    assert!(
        elapsed < DEADLINE,
        "the answer is read within the deadline: {elapsed:?}"
    );
}

// An orphan can stay a zombie until PID 1 reaps it. It has already exited
// and closed its pipes in that state.
fn holder_exited(pid: u32) -> bool {
    match fs::read_to_string(format!("/proc/{pid}/status")) {
        Ok(status) => status.lines().any(|line| line.starts_with("State:\tZ")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
        Err(error) => panic!("cannot check holder {pid}: {error}"),
    }
}

// Fails before the fix: once the program has exited, its output is read to
// the end with no deadline, and the end comes only when the last process
// holding the pipe closes it.
#[test]
fn a_gsettings_that_exits_with_its_output_held_open_fails_closed_within_the_deadline() {
    let _one = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let folder = Folder::new("held-open");
    assert!(
        Path::new("/proc/self/status").exists(),
        "checking the holder requires procfs"
    );
    let pid_path = folder.0.join("holder.pid");
    // Only the holder writes the marker. exec keeps its PID and both pipes
    // open after the fake gsettings exits.
    let program = folder.gsettings(
        r#"echo "org.gnome.system.proxy mode 'manual'"
echo "org.gnome.system.proxy.https host 'held.example'"
echo 'org.gnome.system.proxy.https port 8443'
sh -c 'echo "$$" > "$1" && exec sleep 20' sh "${0%/*}/holder.pid" &
exit 0
"#,
    );

    let started = Instant::now();
    let result = yard_http::gsettings_program_for_tests(&program);
    let pid: u32 = fs::read_to_string(pid_path)
        .expect("the pipe holder must have started")
        .trim()
        .parse()
        .expect("the holder wrote its PID");
    // Group termination can reach the leader first. Give the holder a
    // short grace period within the same budget. Its sleep is bounded, so
    // the test never needs to signal a potentially reused PID.
    let budget = DEADLINE - Duration::from_millis(250);
    let grace = (Instant::now() + Duration::from_millis(200)).min(started + budget);
    while !holder_exited(pid) {
        assert!(
            Instant::now() < grace,
            "pipe holder {pid} survived the timeout"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let elapsed = started.elapsed();
    assert!(
        elapsed < budget,
        "the read and holder shutdown must leave time before the deadline: {elapsed:?}, {result:?}"
    );
    assert_eq!(
        result,
        Err(String::from(
            "HTTP proxy: gsettings timed out; set network.proxy"
        )),
        "an answer whose end was never seen must time out"
    );
}

// Guard: passes before the fix. What the program's end means, through the
// real subprocess: an absent program or schema is no source, a failure
// fails closed, an answer is the settings.
#[test]
fn the_gsettings_program_is_run_and_its_end_understood() {
    let _one = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let folder = Folder::new("end");

    // No such program: no settings source, so no proxy is configured.
    let (result, _) = run(&folder.0.join("no-such-gsettings"));
    assert_eq!(result, Ok(None), "no `gsettings` program");

    // The schema is not installed: the same.
    for message in [
        "No such schema \\342\\200\\234org.gnome.system.proxy\\342\\200\\235",
        "No schemas installed",
    ] {
        let program = folder.gsettings(&format!("printf '{message}\\n' >&2\nexit 1\n"));
        let (result, _) = run(&program);
        assert_eq!(result, Ok(None), "{message}");
    }

    // Any other failure fails closed, and tells nothing of what was printed.
    let program = folder.gsettings(
        "echo \"org.gnome.system.proxy.https host 'failed.example'\"\necho 'dconf: unable to open /run/user/1000/dconf/user' >&2\nexit 1\n",
    );
    let (result, elapsed) = run(&program);
    match &result {
        Err(text) if is_proxy_error(text, &["failed.example", "dconf", "/"]) => {}
        other => panic!("a failed `gsettings` fails closed: {other:?}"),
    }
    assert!(elapsed < DEADLINE, "{elapsed:?}");

    // An answer is the GNOME settings, as printed. The fake also checks that
    // it is called as `gsettings list-recursively org.gnome.system.proxy`
    // with `LC_ALL=C`.
    let answer = "org.gnome.system.proxy mode 'manual'\norg.gnome.system.proxy.https host 'small.example'\norg.gnome.system.proxy.https port 8443\n";
    let program = folder.gsettings(
        "echo \"org.gnome.system.proxy mode 'manual'\"\necho \"org.gnome.system.proxy.https host 'small.example'\"\necho 'org.gnome.system.proxy.https port 8443'\n",
    );
    let (result, elapsed) = run(&program);
    assert_eq!(result, Ok(Some(("gnome", answer.to_owned()))));
    assert!(elapsed < DEADLINE, "{elapsed:?}");
}
