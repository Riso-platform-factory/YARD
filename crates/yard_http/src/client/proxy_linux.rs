//! Linux desktop proxy sources, in desktop-specific order.
use super::failure;
use crate::HttpError;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const SHARED_READ_TTL: Duration = Duration::from_secs(5);

pub struct SharedRead<T, E = String> {
    last: Mutex<Option<(Instant, Result<T, E>)>>,
}

impl<T: Clone, E: Clone> Default for SharedRead<T, E> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Clone, E: Clone> SharedRead<T, E> {
    pub const fn new() -> Self {
        Self {
            last: Mutex::new(None),
        }
    }

    pub fn get(
        &self,
        now: impl Fn() -> Instant,
        read: impl FnOnce() -> Result<T, E>,
    ) -> Result<T, E> {
        let asked = now();
        let mut last = self.last.lock().unwrap_or_else(|error| error.into_inner());
        if let Some((ended, result)) = last.as_ref()
            && (*ended > asked
                || (result.is_ok() && asked.saturating_duration_since(*ended) < SHARED_READ_TTL))
        {
            return result.clone();
        }
        // Clear before reading so a panic leaves no stale answer for waiters.
        *last = None;
        let result = read();
        *last = Some((now(), result.clone()));
        result
    }
}

pub enum KdeRead<T> {
    Text(T),
    Missing,
    Unreadable,
}

pub enum Gsettings<T> {
    Output(T),
    ProgramMissing,
    NoSchema,
    TimedOut,
    Failed,
}

fn desktop_source<T: Into<String>>(
    desktop: &str,
    flatpak: bool,
    read_kde: impl FnOnce() -> KdeRead<T>,
    run_gsettings: impl FnOnce() -> Gsettings<T>,
) -> Result<Option<(&'static str, String)>, HttpError> {
    let desktop = desktop.to_ascii_lowercase();
    let kde = desktop.contains("kde");
    let supported = kde || desktop.contains("gnome");
    // Consult a secondary source only when the first is absent. A read
    // failure must not silently select another desktop's settings.
    let kde_file = || match read_kde() {
        KdeRead::Text(text) => Ok(Some(("kde", text.into()))),
        KdeRead::Unreadable if supported => Err(failure(super::KDE_UNREADABLE)),
        _ => Ok(None),
    };
    let gsettings = || match run_gsettings() {
        Gsettings::Output(text) => Ok(Some(("gnome", text.into()))),
        Gsettings::TimedOut if supported => Err(failure("gsettings timed out")),
        Gsettings::Failed if supported => Err(failure("gsettings failed")),
        _ => Ok(None),
    };
    let settings = if kde {
        match kde_file()? {
            Some(source) => Some(source),
            None => gsettings()?,
        }
    } else {
        match gsettings()? {
            Some(source) => Some(source),
            None => kde_file()?,
        }
    };
    if settings.is_none() && supported && flatpak {
        return Err(failure(
            "Flatpak sandbox has no desktop proxy settings source",
        ));
    }
    Ok(settings)
}

#[cfg(feature = "test-support")]
pub type KdeFile<'a> = KdeRead<&'a str>;
#[cfg(feature = "test-support")]
pub type GsettingsRun<'a> = Gsettings<&'a str>;

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub fn desktop_source_for_tests(
    desktop: &str,
    flatpak: bool,
    kde_file: KdeFile<'_>,
    gsettings: GsettingsRun<'_>,
) -> Result<Option<(&'static str, String)>, String> {
    desktop_source(desktop, flatpak, || kde_file, || gsettings).map_err(|error| error.to_string())
}

#[cfg(target_os = "linux")]
pub(super) fn desktop_settings() -> Result<Option<(&'static str, String)>, HttpError> {
    tracing::debug!("desktop proxy settings read");
    #[allow(
        clippy::disallowed_methods,
        reason = "Tokio blocking pool for proxy discovery"
    )]
    desktop_source(
        &std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default(),
        std::path::Path::new("/.flatpak-info").exists(),
        read_kde,
        || run_gsettings(std::path::Path::new("gsettings")),
    )
}

#[cfg(target_os = "linux")]
fn read_kde() -> KdeRead<String> {
    use std::path::PathBuf;
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
    let Some(base) = base else {
        return KdeRead::Missing;
    };
    #[allow(
        clippy::disallowed_methods,
        reason = "Tokio blocking pool for proxy discovery"
    )]
    match std::fs::read_to_string(base.join("kioslaverc")) {
        Ok(text) => KdeRead::Text(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => KdeRead::Missing,
        Err(_) => KdeRead::Unreadable,
    }
}

#[cfg(all(target_os = "linux", feature = "test-support"))]
#[doc(hidden)]
pub fn gsettings_program_for_tests(
    program: &std::path::Path,
) -> Result<Option<(&'static str, String)>, String> {
    desktop_source(
        "GNOME",
        false,
        || KdeRead::Missing,
        || run_gsettings(program),
    )
    .map_err(|error| error.to_string())
}

#[cfg(target_os = "linux")]
fn run_gsettings(program: &std::path::Path) -> Gsettings<String> {
    use rustix::process::{Pid, Signal, kill_process_group};
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    // Reserve half a second for cleanup and another half for the outer
    // resolver to return the specific failure before its connect timeout.
    let deadline = Instant::now() + super::super::CONNECT_TIMEOUT - Duration::from_secs(1);
    #[allow(
        clippy::disallowed_methods,
        reason = "Tokio blocking pool for proxy discovery"
    )]
    let mut child = match Command::new(program)
        .args(["list-recursively", "org.gnome.system.proxy"])
        .env("LC_ALL", "C")
        .process_group(0)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Gsettings::ProgramMissing;
        }
        Err(_) => return Gsettings::Failed,
    };
    let output = match gsettings_output(&mut child, deadline) {
        Ok(output) => output,
        Err(error) => {
            // The leader has not been reaped, so its group ID is still ours.
            // Stop any descendants that inherited a pipe as well.
            // The process group may already be gone; child.kill follows.
            kill_process_group(Pid::from_child(&child), Signal::KILL).ok();
            // The child may already have exited.
            child.kill().ok();
            if wait_until(&mut child, deadline + Duration::from_millis(500)).is_err() {
                // A child stuck in kernel I/O must not block the request.
                if std::thread::Builder::new()
                    .spawn(move || child.wait())
                    .is_err()
                {
                    log::warn!("could not start the timed-out proxy child reaper");
                }
            }
            return if error.kind() == std::io::ErrorKind::TimedOut {
                Gsettings::TimedOut
            } else {
                Gsettings::Failed
            };
        }
    };
    if output.status.success() {
        return match String::from_utf8(output.stdout) {
            Ok(text) => Gsettings::Output(text),
            Err(_) => Gsettings::Failed,
        };
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    if stderr.starts_with("No such schema") || stderr.starts_with("No schemas installed") {
        Gsettings::NoSchema
    } else {
        Gsettings::Failed
    }
}

/// Drain both pipes as the child writes. Even after the child exits, EOF
/// can be delayed indefinitely by a descendant holding a write end.
#[cfg(target_os = "linux")]
fn gsettings_output(
    child: &mut std::process::Child,
    deadline: std::time::Instant,
) -> std::io::Result<std::process::Output> {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use rustix::io::{Errno, read};
    use std::os::fd::{AsFd, AsRawFd};

    let out = child.stdout.take().expect("piped stdout");
    let err = child.stderr.take().expect("piped stderr");
    let mut pipes = vec![
        PollFd::new(&out, PollFlags::IN),
        PollFd::new(&err, PollFlags::IN),
    ];
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut buffer = [0; 16384];
    while !pipes.is_empty() {
        let remaining = deadline
            .checked_duration_since(std::time::Instant::now())
            .ok_or(std::io::ErrorKind::TimedOut)?;
        let timeout = Timespec::try_from(remaining).expect("short connect timeout");
        match poll(&mut pipes, Some(&timeout)) {
            Ok(0) => return Err(std::io::ErrorKind::TimedOut.into()),
            Err(Errno::INTR) => continue,
            Err(error) => return Err(error.into()),
            Ok(_) => {}
        }
        for index in (0..pipes.len()).rev() {
            let pipe = &pipes[index];
            if pipe.revents().is_empty() {
                continue;
            }
            // Only one reader per pipe. Read once per readiness event,
            // including on hangup, until all buffered bytes are consumed.
            match read(pipe, &mut buffer[..]) {
                Ok(0) => {
                    pipes.swap_remove(index);
                }
                Ok(n) if pipe.as_fd().as_raw_fd() == out.as_raw_fd() => {
                    stdout.extend_from_slice(&buffer[..n])
                }
                // Only the diagnostic prefix is used to detect a missing schema.
                Ok(n) => stderr.extend_from_slice(&buffer[..n.min(32 - stderr.len())]),
                Err(Errno::INTR) => continue,
                Err(error) => return Err(error.into()),
            }
        }
    }
    let status = wait_until(child, deadline)?;
    Ok(std::process::Output {
        status,
        stdout,
        stderr,
    })
}

#[cfg(target_os = "linux")]
fn wait_until(
    child: &mut std::process::Child,
    deadline: std::time::Instant,
) -> std::io::Result<std::process::ExitStatus> {
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or(std::io::ErrorKind::TimedOut)?;
        #[allow(
            clippy::disallowed_methods,
            reason = "Tokio blocking pool for proxy discovery"
        )]
        std::thread::sleep(remaining.min(Duration::from_millis(10)));
    }
}
