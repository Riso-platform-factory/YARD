//! One instance of the application: a second start hands its arguments to the
//! instance already running, then exits. The running instance opens the
//! URLs and files and brings its main window to the front.
//!
//! The request format and its handling are the same on every system; only the
//! transport differs. On Linux it is a Unix datagram socket in a private
//! folder, as in Zed's `listen_for_cli_connections`. On Windows it is a named
//! mutex and a named pipe, as in Zed's `windows_only_instance`. Other systems
//! run without one instance.

use futures::{Stream as _, StreamExt as _};
use gpui::App;
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};
use url::Url;

/// The first byte of every request, which says how the rest is written.
pub const REQUEST_VERSION: u8 = 1;

/// The largest request, in bytes, version included.
pub const MAX_REQUEST_LEN: usize = 64 * 1024;

/// Why a request cannot be written or read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestError {
    /// The request holds more bytes than [`MAX_REQUEST_LEN`].
    TooLarge(usize),
    /// The request has no version byte.
    Empty,
    /// The request is written in a version this build does not read.
    Version(u8),
    /// The last argument has no NUL after it.
    Unterminated,
    /// An argument is not UTF-8.
    NotUtf8,
    /// An argument holds a NUL, which ends arguments in a request.
    Nul,
}

impl std::fmt::Display for RequestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLarge(len) => write!(
                f,
                "the request is {len} bytes, more than the {MAX_REQUEST_LEN} the running instance reads"
            ),
            Self::Empty => write!(f, "the request is empty"),
            Self::Version(version) => write!(
                f,
                "the request is version {version}, and this build reads version {REQUEST_VERSION}"
            ),
            Self::Unterminated => write!(f, "the request's last argument is not terminated"),
            Self::NotUtf8 => write!(f, "an argument of the request is not UTF-8"),
            Self::Nul => write!(f, "an argument holds a NUL"),
        }
    }
}

impl std::error::Error for RequestError {}

/// Writes the arguments as one request: [`REQUEST_VERSION`], then each
/// argument in UTF-8 followed by a NUL.
pub fn encode_request(arguments: &[String]) -> Result<Vec<u8>, RequestError> {
    let len = 1 + arguments
        .iter()
        .map(|argument| argument.len() + 1)
        .sum::<usize>();
    if len > MAX_REQUEST_LEN {
        return Err(RequestError::TooLarge(len));
    }
    let mut request = Vec::with_capacity(len);
    request.push(REQUEST_VERSION);
    for argument in arguments {
        if argument.contains('\0') {
            return Err(RequestError::Nul);
        }
        request.extend_from_slice(argument.as_bytes());
        request.push(0);
    }
    Ok(request)
}

/// Reads the arguments of a request that [`encode_request`] wrote.
pub fn decode_request(request: &[u8]) -> Result<Vec<String>, RequestError> {
    if request.len() > MAX_REQUEST_LEN {
        return Err(RequestError::TooLarge(request.len()));
    }
    let (&version, rest) = request.split_first().ok_or(RequestError::Empty)?;
    if version != REQUEST_VERSION {
        return Err(RequestError::Version(version));
    }
    if rest.is_empty() {
        return Ok(Vec::new());
    }
    let rest = rest.strip_suffix(&[0]).ok_or(RequestError::Unterminated)?;
    rest.split(|&byte| byte == 0)
        .map(|argument| String::from_utf8(argument.to_vec()).map_err(|_| RequestError::NotUtf8))
        .collect()
}

/// The arguments that are URLs of the product's own `scheme`, in any case:
/// only those reach an extension's `on_open_url`, as on macOS. The others
/// are counted in the log, never shown, since they may hold secrets.
pub fn argument_urls(arguments: &[String], scheme: &str) -> Vec<String> {
    let urls: Vec<String> = arguments
        .iter()
        .filter(|argument| is_url(argument, scheme))
        .cloned()
        .collect();
    let ignored = arguments.len() - urls.len();
    if ignored > 0 {
        tracing::debug!(ignored, "not a URL, ignored");
    }
    urls
}

fn is_url(argument: &str, scheme: &str) -> bool {
    !scheme.is_empty()
        && argument
            .split_once(':')
            .is_some_and(|(prefix, _)| prefix.eq_ignore_ascii_case(scheme))
}

fn is_file_url(argument: &str) -> bool {
    const PREFIX: &str = "file://";
    argument
        .get(..PREFIX.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(PREFIX))
}

fn file_url_path(argument: &str) -> Option<PathBuf> {
    let url = Url::parse(argument).ok()?;
    // The URL parser permits malformed percent escapes. A system file URL
    // must represent a local path and every escape must name a byte.
    if url.host_str().is_some_and(|host| host != "localhost")
        || url.path().match_indices('%').any(|(index, _)| {
            !url.path()
                .as_bytes()
                .get(index + 1..index + 3)
                .is_some_and(|escape| escape.iter().all(u8::is_ascii_hexdigit))
        })
    {
        return None;
    }
    let path = url.to_file_path().ok()?;
    (path.is_absolute() && !path.as_os_str().as_encoded_bytes().contains(&0)).then_some(path)
}

/// Splits system file URLs from the rest of an incoming URL batch.
pub fn split_file_urls(arguments: Vec<String>) -> (Vec<String>, Vec<PathBuf>) {
    let mut urls = Vec::new();
    let mut paths = Vec::new();
    let mut unreadable = 0;
    for argument in arguments {
        if is_file_url(&argument) {
            if let Some(path) = file_url_path(&argument) {
                paths.push(path);
            } else {
                unreadable += 1;
            }
        } else {
            urls.push(argument);
        }
    }
    log_unreadable_file_urls(unreadable);
    (urls, paths)
}

fn log_unreadable_file_urls(count: usize) {
    if count > 0 {
        tracing::info!(count, "could not resolve file URLs");
    }
}

/// Reads launch arguments after the executable, resolving relative paths
/// against the launching process's current folder.
pub fn classify_arguments(
    arguments: impl IntoIterator<Item = OsString>,
    scheme: &str,
    cwd: &Path,
) -> (Vec<String>, Vec<PathBuf>) {
    let _group = tracing::info_span!("instance-arguments").entered();
    let mut urls = Vec::new();
    let mut paths = Vec::new();
    let mut options = true;
    let mut non_utf8 = 0;
    let mut invalid = 0;
    let mut unreadable = 0;
    for (index, argument) in arguments.into_iter().enumerate() {
        let bytes = argument.as_encoded_bytes();
        if bytes.is_empty() || (index == 0 && bytes == b"dev") {
            continue;
        }
        if options && bytes.starts_with(b"-") {
            options = bytes != b"--";
            continue;
        }
        let Some(argument) = argument.to_str() else {
            non_utf8 += 1;
            continue;
        };
        let drive_path = cfg!(windows)
            && matches!(bytes, [letter, b':', b'\\' | b'/', ..] if letter.is_ascii_alphabetic());
        let path = if is_file_url(argument) {
            let Some(path) = file_url_path(argument) else {
                unreadable += 1;
                continue;
            };
            Some(path)
        } else if !drive_path && is_url(argument, scheme) {
            urls.push(argument.to_owned());
            continue;
        } else {
            let path = cwd.join(argument);
            if cfg!(windows) && !path.is_absolute() {
                std::path::absolute(path).ok()
            } else {
                Some(path)
            }
        };
        match path {
            Some(path) if !path.is_absolute() => invalid += 1,
            Some(path) if path.to_str().is_some() => paths.push(path),
            Some(_) => non_utf8 += 1,
            None => invalid += 1,
        }
    }
    if non_utf8 > 0 {
        log::warn!("dropped {non_utf8} non-UTF-8 paths");
    }
    if invalid > 0 {
        tracing::info!(count = invalid, "could not resolve paths");
    }
    log_unreadable_file_urls(unreadable);
    (urls, paths)
}

/// The name of the one instance's mutex and pipe on Windows: the
/// installer's [`yard_product::instance_name`] when the directories are the
/// platform's, and otherwise that name with a hash of the data folder, so
/// that a run with a home of its own never meets the installed app, nor a
/// run with another home.
pub fn instance_name(paths: &yard_paths::Paths, identifier: &str) -> String {
    let name = yard_product::instance_name(identifier);
    if paths.origin() == yard_paths::Origin::Platform {
        return name;
    }
    // FNV-1a, which gives the same hash in every build.
    let hash = paths
        .data_dir()
        .as_os_str()
        .as_encoded_bytes()
        .iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, &byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("{name}-{hash:016x}")
}

/// What [`check_instance`] found.
#[derive(Debug)]
pub enum Instance {
    /// The running instance took the arguments; this start exits.
    Forwarded,
    /// An instance runs but did not take the arguments, for the reason
    /// given; this start exits with an error.
    Refused(String),
    /// This start is the one instance, and listens for the next.
    Listening(InstanceListener),
    /// This start runs without one instance, for the reason given.
    Alone(String),
}

/// What the one instance listens on, until [`serve_instance_requests`]
/// receives from it.
#[derive(Debug)]
pub struct InstanceListener {
    #[cfg(unix)]
    inner: unix::Listener,
    #[cfg(windows)]
    inner: windows::Listener,
    #[cfg(not(any(unix, windows)))]
    never: std::convert::Infallible,
}

/// Hands command-line URLs and files to the running instance or returns
/// them for this start to open. Windows names the instance from the product's
/// `identifier`, as [`instance_name`] does.
pub fn start_instance(
    paths: &yard_paths::Paths,
    identifier: &str,
    arguments: impl IntoIterator<Item = OsString>,
    scheme: &str,
) -> (Instance, (Vec<String>, Vec<PathBuf>)) {
    let _group = tracing::info_span!("instance-start").entered();
    let (request, batch) = read_arguments(arguments, scheme);
    let instance = check_instance(paths, identifier, &request);
    log_forwarded(&instance, request.len(), &batch);
    (instance, batch)
}

/// The first half of [`start_instance`], for a start that does not own the
/// profile yet: hands the arguments to an instance that already listens, and
/// never listens itself, so that a start still waiting for the profile holds
/// no request that it could lose. `None` when no instance listens; then
/// [`listen_instance`] looks again once the profile is this start's.
pub fn forward_instance(
    paths: &yard_paths::Paths,
    identifier: &str,
    arguments: impl IntoIterator<Item = OsString>,
    scheme: &str,
) -> (Option<Instance>, (Vec<String>, Vec<PathBuf>)) {
    let _group = tracing::info_span!("instance-start").entered();
    let (request, batch) = read_arguments(arguments, scheme);
    let instance = find_instance(paths, identifier, &request);
    if let Some(instance) = &instance {
        log_forwarded(instance, request.len(), &batch);
    }
    (instance, batch)
}

/// The second half, once the profile is this start's: makes it the one
/// instance, unless one that holds no profile lock listens by now.
pub fn listen_instance(
    paths: &yard_paths::Paths,
    identifier: &str,
    arguments: &(Vec<String>, Vec<PathBuf>),
) -> Instance {
    let _group = tracing::info_span!("instance-start").entered();
    let request = instance_arguments(&arguments.0, &arguments.1);
    let instance = check_instance(paths, identifier, &request);
    log_forwarded(&instance, request.len(), arguments);
    instance
}

/// The request for the command line's `arguments`, and the URLs and files
/// this start opens itself if it goes on.
fn read_arguments(
    arguments: impl IntoIterator<Item = OsString>,
    scheme: &str,
) -> (Vec<String>, (Vec<String>, Vec<PathBuf>)) {
    let cwd = std::env::current_dir().unwrap_or_default();
    let (urls, files) = classify_arguments(arguments, scheme, &cwd);
    let request = instance_arguments(&urls, &files);
    let encoded_paths = request.len() - urls.len();
    if encoded_paths != files.len() {
        log::warn!(
            "could not encode {} file paths",
            files.len() - encoded_paths
        );
    }
    (request, (urls, files))
}

fn log_forwarded(instance: &Instance, sent: usize, (urls, _): &(Vec<String>, Vec<PathBuf>)) {
    if matches!(instance, Instance::Forwarded) {
        tracing::debug!(urls = urls.len(), paths = sent - urls.len(), "forwarded");
    }
}

/// Only probes for a peer during a lock retry, and changes nothing: the
/// profile's wait owns the retry schedule, and `deadline` is its end, which no
/// try outlasts. `None` leaves the start to try again; [`Instance::Forwarded`]
/// and [`Instance::Refused`] are final, and a refusal is already logged. A
/// start never probes the `listener` it holds, which would take its own
/// request.
#[cfg(any(target_os = "linux", windows))]
pub fn retry_instance(
    paths: &yard_paths::Paths,
    identifier: &str,
    arguments: &(Vec<String>, Vec<PathBuf>),
    listener: Option<&InstanceListener>,
    deadline: std::time::Instant,
) -> Option<Instance> {
    #[cfg(target_os = "linux")]
    {
        // A datagram is taken at once or not at all.
        let _ = (identifier, deadline);
        if listener.is_some_and(|current| current.inner.owns_socket()) {
            return None;
        }
        let request = encode_request(&instance_arguments(&arguments.0, &arguments.1));
        unix::retry(&paths.instance_dir(), &paths.instance_socket(), &request)
    }
    #[cfg(windows)]
    {
        // The Windows listener thread holds the unique instance mutex.
        if listener.is_some_and(|current| !current.inner.thread.is_finished()) {
            return None;
        }
        let names = windows::Names::new(&instance_name(paths, identifier)).ok()?;
        let request = encode_request(&instance_arguments(&arguments.0, &arguments.1));
        windows::retry(&names, &request, deadline)
    }
}

fn instance_arguments(urls: &[String], files: &[PathBuf]) -> Vec<String> {
    let mut request = urls.to_vec();
    request.extend(
        files
            .iter()
            .filter_map(|path| Url::from_file_path(path).ok().map(String::from)),
    );
    request
}

/// Hands the arguments to the instance already running, or, when none runs,
/// makes this start the one instance.
pub fn check_instance(
    paths: &yard_paths::Paths,
    identifier: &str,
    arguments: &[String],
) -> Instance {
    #[cfg(windows)]
    {
        // The group names the pipe, as it names the socket on Linux.
        let name = instance_name(paths, identifier);
        match windows::Names::new(&name) {
            Ok(names) => {
                let _group = tracing::info_span!("instance-check", socket = %names.pipe).entered();
                windows::check(&names, arguments)
            }
            Err(reason) => {
                let _group = tracing::info_span!("instance-check", socket = %name).entered();
                windows::alone(reason)
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = identifier;
        let socket = paths.instance_socket();
        let _group = tracing::info_span!("instance-check", socket = %socket.display()).entered();
        #[cfg(target_os = "linux")]
        {
            unix::check(
                &paths.instance_dir(),
                &socket,
                &paths.instance_lock(),
                arguments,
            )
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = arguments;
            let reason = "no single instance on this system";
            tracing::debug!(reason);
            Instance::Alone(reason.into())
        }
    }
}

/// The Unix socket's [`check_instance`] with the receiver's `spawn` given, so
/// that a test can fail it.
#[cfg(all(unix, feature = "test-support"))]
#[doc(hidden)]
pub fn check_instance_with_spawn(
    paths: &yard_paths::Paths,
    arguments: &[String],
    spawn: impl FnOnce(
        std::os::unix::net::UnixDatagram,
    ) -> std::io::Result<futures::channel::mpsc::UnboundedReceiver<Vec<u8>>>,
) -> Instance {
    let socket = paths.instance_socket();
    let _group = tracing::info_span!("instance-check", socket = %socket.display()).entered();
    unix::check_with(
        &paths.instance_dir(),
        &socket,
        &paths.instance_lock(),
        arguments,
        spawn,
    )
}

/// [`check_instance`] on Windows with a step run before the listener's event,
/// and one before its thread, is made, so that a test can fail either.
#[cfg(all(windows, feature = "test-support"))]
#[doc(hidden)]
pub fn check_instance_with_receiver_setup(
    paths: &yard_paths::Paths,
    identifier: &str,
    before_event: impl FnOnce() -> std::io::Result<()> + Send + 'static,
    before_spawn: impl FnOnce() -> std::io::Result<()> + Send + 'static,
) -> Instance {
    let names = match windows::Names::new(&instance_name(paths, identifier)) {
        Ok(names) => names,
        Err(reason) => return windows::alone(reason),
    };
    let _group = tracing::info_span!("instance-check", socket = %names.pipe).entered();
    windows::check_with(&names, &[], before_event, before_spawn)
}

/// The wait for an instance that disconnected to exit, with its looks, its
/// clock, and its sleeps given, so that a test can count them.
#[cfg(all(windows, feature = "test-support"))]
#[doc(hidden)]
pub fn wait_for_instance_exit_with(
    mutex_exists: impl FnMut() -> bool,
    remaining: impl FnMut() -> std::time::Duration,
    sleep: impl FnMut(std::time::Duration),
) -> bool {
    windows::wait_for_exit(mutex_exists, remaining, sleep)
}

/// As [`check_instance`], without ever listening or changing the data folder.
fn find_instance(
    paths: &yard_paths::Paths,
    identifier: &str,
    arguments: &[String],
) -> Option<Instance> {
    #[cfg(windows)]
    {
        let name = instance_name(paths, identifier);
        match windows::Names::new(&name) {
            Ok(names) => {
                let _group = tracing::info_span!("instance-check", socket = %names.pipe).entered();
                windows::forward(&names, arguments)
            }
            Err(reason) => {
                let _group = tracing::info_span!("instance-check", socket = %name).entered();
                Some(windows::alone(reason))
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        let _ = identifier;
        let socket = paths.instance_socket();
        let _group = tracing::info_span!("instance-check", socket = %socket.display()).entered();
        unix::forward(&paths.instance_dir(), &socket, arguments)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = (paths, identifier, arguments);
        None
    }
}

/// Receives the requests of later starts off the main thread and handles
/// each on it, as [`handle_instance_requests`] does. The socket is removed
/// when the app quits, if it is still this instance's.
pub fn serve_instance_requests(cx: &mut App, listener: InstanceListener, scheme: &str) {
    #[cfg(unix)]
    unix::serve(cx, listener.inner, scheme);
    #[cfg(windows)]
    windows::serve(cx, listener.inner, scheme);
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (cx, scheme);
        match listener.never {}
    }
}

/// Handles each request a transport receives, on the main thread, in the
/// group `instance-request`. Product URLs and files go to their handlers,
/// then the main window comes to the front. A request that cannot be read
/// is refused.
pub fn handle_instance_requests(
    cx: &mut App,
    mut requests: futures::channel::mpsc::UnboundedReceiver<Vec<u8>>,
    scheme: &str,
) {
    let scheme = scheme.to_owned();
    cx.spawn(async move |cx| {
        // The transport already provides a FIFO. Finish each delivery in its
        // own update so a deferred close runs before choosing the next host.
        let mut refused = 0;
        while let Some(request) = requests.next().await {
            let group = tracing::info_span!("instance-request");
            let dropped = refused > 0;
            if dropped {
                refused -= 1;
            }
            let Some((urls, paths)) = group.in_scope(|| request_payload(&request, &scheme)) else {
                continue;
            };
            if dropped {
                group.in_scope(warn_reopen_failed);
                continue;
            }
            // Another open can supply the host, but its failure cannot
            // spend this launch's own reopen attempt.
            let needs_host = cx.update(|cx| {
                cx.windows().is_empty()
                    && (crate::shell::has_reopen_handler(cx) || crate::has_pending_window_open(cx))
            });
            if needs_host {
                crate::wait_for_window_opens(cx).await;
            }
            let activate = cx.update(|cx| !cx.windows().is_empty());
            if needs_host && !activate {
                group.in_scope(|| cx.update(crate::reopen));
                crate::wait_for_window_opens(cx).await;
                if cx.update(|cx| cx.windows().is_empty()) {
                    // Only requests already waiting share this failed attempt.
                    // Later launches get a fresh attempt, even after refusal.
                    refused = requests.size_hint().0;
                    group.in_scope(warn_reopen_failed);
                    continue;
                }
            }
            cx.update(|cx| {
                group.in_scope(|| {
                    if !urls.is_empty() {
                        crate::open_urls(cx, urls);
                    }
                    if !paths.is_empty() {
                        crate::open_files(cx, paths);
                    }
                    if activate {
                        activate_main_window(cx);
                    }
                })
            });
        }
    })
    .detach();
}

fn warn_reopen_failed() {
    tracing::warn!("could not reopen a window for the instance request");
}

fn request_payload(request: &[u8], scheme: &str) -> Option<(Vec<String>, Vec<PathBuf>)> {
    let arguments = match decode_request(request) {
        Ok(arguments) => arguments,
        Err(error) => {
            log::warn!("a request from another start was refused: {error}");
            return None;
        }
    };
    let (arguments, paths) = split_file_urls(arguments);
    let urls = argument_urls(&arguments, scheme);
    tracing::debug!(urls = urls.len(), paths = paths.len(), "received");
    Some((urls, paths))
}

/// Asks the system to bring to the front the window the user last used, or
/// else the first.
fn activate_main_window(cx: &mut App) {
    let windows = cx.windows();
    #[allow(
        clippy::disallowed_methods,
        reason = "second-instance handoff activates the active window before falling back"
    )]
    let Some(window) = cx
        .active_window()
        .filter(|window| windows.contains(window))
        .or_else(|| windows.first().copied())
    else {
        tracing::debug!("no window to activate");
        return;
    };
    if window
        .update(cx, |_, window, cx| crate::activate_window(window, cx))
        .is_err()
    {
        tracing::debug!("the main window closed meanwhile");
        return;
    }
    // GPUI's `App::activate` does nothing on Linux or Windows. There,
    // `activate_window` alone asks for the focus. On Windows it restores a
    // minimized window and asks for the foreground. The later start called
    // `AllowSetForegroundWindow` for this process, and Windows may still
    // refuse it.
    // TODO(linux-app-activate): gpui_platform_linux/src/linux/platform.rs still
    // ignores Platform::activate. Revisit when GPUI supports app activation.
    // PlatformWindow::activate in x11/window.rs sends _NET_ACTIVE_WINDOW.
    // In wayland/window.rs it requests a token even without the recent input
    // serial the compositor needs to grant focus.
    // https://github.com/Riso-platform-factory/YARD/issues/13
    cx.activate(true);
    tracing::debug!("activation requested");
}

#[cfg(unix)]
// Only Linux checks for the instance; the rest is built on every Unix so
// that its tests run there too.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod unix {
    use super::{
        Instance, InstanceListener, MAX_REQUEST_LEN, RequestError, encode_request,
        handle_instance_requests,
    };
    use futures::channel::mpsc::UnboundedReceiver;
    use gpui::App;
    use std::{
        fs,
        hash::{BuildHasher as _, RandomState},
        io::ErrorKind,
        os::unix::{
            fs::{
                DirBuilderExt as _, FileTypeExt as _, MetadataExt as _, OpenOptionsExt as _,
                PermissionsExt as _,
            },
            net::{SocketAddr, UnixDatagram},
        },
        path::{Path, PathBuf},
        time::Duration,
    };

    /// How long a second start waits for a full queue of the running
    /// instance before it gives up.
    const SEND_TIMEOUT: Duration = Duration::from_secs(2);

    #[derive(Debug)]
    pub(super) struct Listener {
        requests: UnboundedReceiver<Vec<u8>>,
        cleanup: SocketCleanup,
    }

    #[derive(Debug)]
    struct SocketCleanup {
        path: PathBuf,
        lock: PathBuf,
        id: SocketId,
    }

    impl Drop for SocketCleanup {
        fn drop(&mut self) {
            remove_own_socket(&self.path, &self.lock, self.id);
        }
    }

    impl Listener {
        /// Whether the socket at the instance path is this listener's. Only
        /// device and inode say so: the receiving thread keeps the socket
        /// open, so no other gets its inode, while anyone who may write the
        /// socket may change its modification time.
        pub(super) fn owns_socket(&self) -> bool {
            #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
            fs::symlink_metadata(&self.cleanup.path).is_ok_and(|metadata| {
                (metadata.dev(), metadata.ino()) == (self.cleanup.id.dev, self.cleanup.id.ino)
            })
        }

        #[cfg(test)]
        pub(super) fn requests_for_tests(&mut self) -> &mut UnboundedReceiver<Vec<u8>> {
            &mut self.requests
        }
    }

    /// What tells one socket at the instance path from another: its device
    /// and inode, which Linux reuses as soon as a socket is removed, and the
    /// modification time [`mark_socket`] gave it.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) struct SocketId {
        dev: u64,
        ino: u64,
        mtime: i64,
        mtime_nsec: i64,
    }

    impl SocketId {
        pub(super) fn of(metadata: &fs::Metadata) -> Self {
            Self {
                dev: metadata.dev(),
                ino: metadata.ino(),
                mtime: metadata.mtime(),
                mtime_nsec: metadata.mtime_nsec(),
            }
        }
    }

    /// Gives the socket at `path` a modification time of its own, which no
    /// other socket bound there gets, even with the same inode within the
    /// same clock tick, and returns its identity.
    pub(super) fn mark_socket(path: &Path) -> std::io::Result<SocketId> {
        use std::os::unix::ffi::OsStrExt as _;
        static MARKS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let mark = MARKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let nanos = now
            .subsec_nanos()
            .wrapping_add(std::process::id().wrapping_mul(2_654_435_761))
            .wrapping_add(mark.wrapping_mul(7_919))
            % 1_000_000_000;
        let times = [
            libc::timespec {
                tv_sec: 0,
                tv_nsec: libc::UTIME_OMIT,
            },
            libc::timespec {
                tv_sec: now.as_secs() as libc::time_t,
                tv_nsec: nanos as _,
            },
        ];
        let path_c = std::ffi::CString::new(path.as_os_str().as_bytes())?;
        // SAFETY: `path_c` is NUL-terminated and `times` holds two values.
        let result = unsafe {
            libc::utimensat(
                libc::AT_FDCWD,
                path_c.as_ptr(),
                times.as_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if result != 0 {
            return Err(std::io::Error::last_os_error());
        }
        #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
        fs::symlink_metadata(path).map(|metadata| SocketId::of(&metadata))
    }

    /// The user this process runs as.
    pub(super) fn own_uid() -> u32 {
        // SAFETY: `geteuid` has no preconditions and cannot fail.
        unsafe { libc::geteuid() }
    }

    /// Looks for the instance on `socket` and hands it the arguments, or,
    /// when none listens, receives on a thread of its own and puts its socket
    /// there. The lock is held from the second look to the end, so two starts
    /// never both listen, and none removes the socket of another that just
    /// did.
    pub(super) fn check(dir: &Path, socket: &Path, lock: &Path, arguments: &[String]) -> Instance {
        check_with(dir, socket, lock, arguments, receive)
    }

    /// The first look of [`check`]: hands the arguments to the instance on
    /// `socket`, or returns `None` when none listens there. It only reads, so
    /// a start that does not own the profile yet may call it.
    pub(super) fn forward(dir: &Path, socket: &Path, arguments: &[String]) -> Option<Instance> {
        let uid = own_uid();
        if let Err(error) = SocketAddr::from_pathname(socket) {
            return Some(alone(format!(
                "the instance socket's path cannot be used ({error})"
            )));
        }
        match may_look_in(dir, uid) {
            Ok(true) => send(socket, &encode_request(arguments), uid, false),
            Ok(false) => None,
            Err(reason) => Some(alone(reason)),
        }
    }

    /// One try to hand the request over, which only reads and never waits:
    /// `None` while no instance can be reached.
    pub(super) fn retry(
        dir: &Path,
        socket: &Path,
        request: &Result<Vec<u8>, RequestError>,
    ) -> Option<Instance> {
        let uid = own_uid();
        if !matches!(may_look_in(dir, uid), Ok(true)) {
            return None;
        }
        send(socket, request, uid, true)
            .filter(|instance| matches!(instance, Instance::Forwarded | Instance::Refused(_)))
    }

    /// Whether a socket may be looked for in `dir`, judged without changing
    /// anything: `Ok(false)` while there is no folder that only `uid` may
    /// write to, which [`private_folder`] later makes.
    fn may_look_in(dir: &Path, uid: u32) -> Result<bool, String> {
        #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
        let metadata = match fs::symlink_metadata(dir) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(format!("the instance folder cannot be read ({error})")),
        };
        if let Some(parent) = dir.parent() {
            parent_is_safe(parent, uid)?;
        }
        is_own_folder(&metadata, uid)?;
        Ok(metadata.mode() & 0o022 == 0)
    }

    pub(super) fn check_with(
        dir: &Path,
        socket: &Path,
        lock: &Path,
        arguments: &[String],
        spawn: impl FnOnce(UnixDatagram) -> std::io::Result<UnboundedReceiver<Vec<u8>>>,
    ) -> Instance {
        if let Some(instance) = forward(dir, socket, arguments) {
            return instance;
        }
        let uid = own_uid();
        if let Err(reason) = private_folder(dir, uid) {
            return alone(reason);
        }
        let request = encode_request(arguments);
        let _lock = match take_lock(lock, uid) {
            Ok(lock) => lock,
            Err(reason) => return alone(reason),
        };
        // Another start may have bound the socket while this one waited.
        if let Some(instance) = send(socket, &request, uid, false) {
            return instance;
        }
        #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
        match fs::symlink_metadata(socket) {
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => {
                return alone(format!("the instance socket cannot be read ({error})"));
            }
            Ok(metadata) if !is_own_socket(&metadata, uid) => {
                return alone(
                    "the instance socket's path holds something else, left as it is".into(),
                );
            }
            Ok(_) => {
                #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
                if let Err(error) = fs::remove_file(socket) {
                    return alone(format!(
                        "the stale instance socket cannot be removed ({error})"
                    ));
                }
                tracing::debug!("stale socket removed");
            }
        }
        // Bound under a name of this start's own and published only once it
        // is read, so that no start has a request taken that no one will read.
        // The name is no longer than the socket's, so a path that fits the one
        // fits the other.
        let own = RandomState::new().hash_one(std::process::id()) as u32;
        let staging = socket.with_file_name(format!("new.{own:08x}"));
        let listener = match UnixDatagram::bind(&staging) {
            Ok(listener) => listener,
            Err(error) => return alone(format!("the instance socket cannot be bound ({error})")),
        };
        #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
        let id = match fs::set_permissions(&staging, fs::Permissions::from_mode(0o600))
            .and_then(|()| mark_socket(&staging))
        {
            Ok(id) => id,
            Err(error) => {
                drop(listener);
                #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
                // Best-effort rollback after socket setup failed; caller reports the error.
                fs::remove_file(&staging).ok();
                return alone(format!(
                    "the instance socket cannot be made private ({error})"
                ));
            }
        };
        let requests = match spawn(listener) {
            Ok(requests) => requests,
            Err(error) => {
                remove_staging(&staging, id);
                let reason = format!("the instance listener did not start ({error})");
                log::error!("{reason}; running without a single instance");
                return Instance::Alone(reason);
            }
        };
        // A second name for the socket, since a rename would replace what was
        // put at the path meanwhile.
        #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
        let published = fs::hard_link(&staging, socket);
        remove_staging(&staging, id);
        if let Err(error) = published {
            return alone(format!("the instance socket cannot be published ({error})"));
        }
        tracing::debug!("listening");
        Instance::Listening(InstanceListener {
            inner: Listener {
                requests,
                cleanup: SocketCleanup {
                    path: socket.to_owned(),
                    lock: lock.to_owned(),
                    id,
                },
            },
        })
    }

    /// Removes the socket `id` from `staging`, and nothing that took its
    /// place there.
    fn remove_staging(staging: &Path, id: SocketId) {
        #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
        if fs::symlink_metadata(staging).is_ok_and(|metadata| SocketId::of(&metadata) == id) {
            #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
            // Best-effort cleanup of the verified staging socket.
            fs::remove_file(staging).ok();
        }
    }

    fn alone(reason: String) -> Instance {
        log::warn!("{reason}; running without a single instance");
        Instance::Alone(reason)
    }

    /// Opens and takes the lock at `path`, which must be a file of `uid`.
    /// It never follows a link, and never waits on a FIFO left there.
    pub(super) fn take_lock(path: &Path, uid: u32) -> Result<fs::File, String> {
        // TODO(foreground-blocking): Quit opens the instance lock on the UI thread. Move socket cleanup to a worker.
        // https://github.com/Riso-platform-factory/YARD/issues/223
        #[allow(
            clippy::disallowed_methods,
            reason = "TODO(foreground-blocking): startup before the event loop, UI thread at quit"
        )]
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .map_err(|error| format!("the instance lock cannot be opened ({error})"))?;
        let metadata = lock
            .metadata()
            .map_err(|error| format!("the instance lock cannot be read ({error})"))?;
        if !metadata.is_file() || metadata.uid() != uid {
            return Err("the instance lock's path holds something else".into());
        }
        // TODO(foreground-blocking): Quit can wait for the startup lock. Take it on the cleanup worker.
        // https://github.com/Riso-platform-factory/YARD/issues/223
        lock.lock()
            .map_err(|error| format!("the instance lock cannot be taken ({error})"))?;
        Ok(lock)
    }

    /// Sends the request to the instance listening on `socket`, and says
    /// what came of it, or `None` when no instance listens there, or one
    /// may be starting.
    pub(super) fn send(
        socket: &Path,
        request: &Result<Vec<u8>, RequestError>,
        uid: u32,
        nonblocking: bool,
    ) -> Option<Instance> {
        #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
        match fs::symlink_metadata(socket) {
            Err(error) if error.kind() == ErrorKind::NotFound => return None,
            Err(error) => {
                return Some(alone(format!(
                    "the instance socket cannot be read ({error})"
                )));
            }
            // URLs may hold secrets: they go only to this user's socket.
            Ok(metadata) if !is_own_socket(&metadata, uid) => {
                return Some(alone(
                    "the instance socket's path holds something else, left as it is".into(),
                ));
            }
            Ok(_) => {}
        }
        let sender = match UnixDatagram::unbound().and_then(|sender| {
            if nonblocking {
                sender.set_nonblocking(true)?;
            } else {
                sender.set_write_timeout(Some(SEND_TIMEOUT))?;
            }
            Ok(sender)
        }) {
            Ok(sender) => sender,
            Err(error) => {
                return Some(alone(format!(
                    "no socket to reach another instance ({error})"
                )));
            }
        };
        match sender.connect(socket) {
            Ok(()) => {}
            // Refused: a stale socket. Denied: a socket that is not writable
            // yet, so its instance is starting.
            Err(error)
                if matches!(
                    error.kind(),
                    ErrorKind::ConnectionRefused
                        | ErrorKind::NotFound
                        | ErrorKind::PermissionDenied
                ) =>
            {
                return None;
            }
            Err(error) => {
                return Some(alone(format!(
                    "the instance socket cannot be reached ({error})"
                )));
            }
        }
        let request = match request {
            Ok(request) => request,
            Err(error) => return Some(refused(error.to_string())),
        };
        match sender.send(request) {
            Ok(_) => {
                tracing::debug!(bytes = request.len(), "sent to the running instance");
                Some(Instance::Forwarded)
            }
            Err(error) if error.kind() == ErrorKind::ConnectionRefused => None,
            Err(error) if nonblocking && error.kind() == ErrorKind::WouldBlock => None,
            Err(error) => Some(refused(error.to_string())),
        }
    }

    fn refused(error: String) -> Instance {
        let reason = format!("the running instance was not reached: {error}");
        log::warn!("{reason}");
        Instance::Refused(reason)
    }

    /// Whether `metadata` is a socket that belongs to `uid`.
    pub(super) fn is_own_socket(metadata: &fs::Metadata, uid: u32) -> bool {
        metadata.file_type().is_socket() && metadata.uid() == uid
    }

    /// The group this process runs as.
    pub(super) fn own_egid() -> u32 {
        // SAFETY: `getegid` has no preconditions and cannot fail.
        unsafe { libc::getegid() }
    }

    /// Whether no one but `uid` can swap what the data folder holds: it
    /// belongs to `uid`, others may not write to it, and its group may write
    /// to it only when that group is `egid`, a group of the user's own as
    /// Ubuntu gives each user.
    pub(super) fn data_folder_is_safe(
        mode: u32,
        owner: u32,
        group: u32,
        uid: u32,
        egid: u32,
    ) -> Result<(), String> {
        if owner != uid {
            return Err("the data folder belongs to another user".into());
        }
        if mode & 0o002 != 0 {
            return Err("others may write to the data folder".into());
        }
        if mode & 0o020 != 0 && group != egid {
            return Err("another group may write to the data folder".into());
        }
        Ok(())
    }

    fn parent_is_safe(parent: &Path, uid: u32) -> Result<(), String> {
        #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
        let metadata = fs::metadata(parent)
            .map_err(|error| format!("the data folder cannot be read ({error})"))?;
        data_folder_is_safe(
            metadata.mode(),
            metadata.uid(),
            metadata.gid(),
            uid,
            own_egid(),
        )
    }

    fn is_own_folder(metadata: &fs::Metadata, uid: u32) -> Result<(), String> {
        if !metadata.is_dir() {
            return Err("the instance folder's path is not a folder".into());
        }
        if metadata.uid() != uid {
            return Err("the instance folder belongs to another user".into());
        }
        Ok(())
    }

    /// Makes `dir` a folder of `uid` that only `uid` may enter, in a folder
    /// of `uid` that no one else may write to, so no one can swap it.
    pub(super) fn private_folder(dir: &Path, uid: u32) -> Result<(), String> {
        if let Some(parent) = dir.parent() {
            #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
            if !parent.exists() {
                // A data folder this start makes is private whatever the
                // umask, so a fresh install never has it group-writable.
                #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
                fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(parent)
                    .and_then(|()| fs::set_permissions(parent, fs::Permissions::from_mode(0o700)))
                    .map_err(|error| format!("the data folder cannot be created ({error})"))?;
            }
            parent_is_safe(parent, uid)?;
        }
        #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
        match fs::DirBuilder::new().mode(0o700).create(dir) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(format!("the instance folder cannot be created ({error})"));
            }
        }
        #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
        let metadata = fs::symlink_metadata(dir)
            .map_err(|error| format!("the instance folder cannot be read ({error})"))?;
        is_own_folder(&metadata, uid)?;
        if metadata.mode() & 0o077 != 0 {
            #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
                .map_err(|error| format!("the instance folder cannot be made private ({error})"))?;
            tracing::debug!("instance folder made private");
        }
        Ok(())
    }

    pub(super) fn serve(cx: &mut App, listener: Listener, scheme: &str) {
        let Listener { requests, cleanup } = listener;
        handle_instance_requests(cx, requests, scheme);
        let mut cleanup = Some(cleanup);
        cx.on_app_quit(move |_| {
            drop(cleanup.take());
            async {}
        })
        .detach();
    }

    /// Removes the socket at `path` if it is still the one with `id`, under
    /// the lock, so that no start binds it between the check and the removal.
    pub(super) fn remove_own_socket(path: &Path, lock: &Path, id: SocketId) {
        let _lock = match take_lock(lock, own_uid()) {
            Ok(lock) => lock,
            Err(reason) => {
                log::warn!("the instance socket was left: {reason}");
                return;
            }
        };
        // TODO(foreground-blocking): Quit checks socket ownership on the UI thread. Check it on the cleanup worker.
        // https://github.com/Riso-platform-factory/YARD/issues/223
        #[allow(
            clippy::disallowed_methods,
            reason = "TODO(foreground-blocking): socket check at quit"
        )]
        match fs::symlink_metadata(path) {
            Ok(metadata) if SocketId::of(&metadata) == id => {
                // TODO(foreground-blocking): Quit removes the socket on the UI thread. Remove it on the cleanup worker.
                // https://github.com/Riso-platform-factory/YARD/issues/223
                #[allow(
                    clippy::disallowed_methods,
                    reason = "TODO(foreground-blocking): socket removal at quit"
                )]
                if let Err(error) = fs::remove_file(path) {
                    log::warn!("the instance socket was not removed: {error}");
                }
            }
            Ok(_) => tracing::debug!("the instance socket is another's, left"),
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => log::warn!("the instance socket cannot be read: {error}"),
        }
    }

    /// Receives each datagram on a thread of its own, and sends it on.
    pub(super) fn receive(socket: UnixDatagram) -> std::io::Result<UnboundedReceiver<Vec<u8>>> {
        let (tx, rx) = futures::channel::mpsc::unbounded();
        std::thread::Builder::new()
            .name("instance-listener".into())
            .spawn(move || {
                // One byte more than a request may hold shows a request that
                // is too large, which the datagram would cut.
                let mut buffer = vec![0; MAX_REQUEST_LEN + 1];
                loop {
                    match socket.recv(&mut buffer) {
                        Ok(len) => {
                            if tx.unbounded_send(buffer[..len].to_vec()).is_err() {
                                return;
                            }
                        }
                        Err(error) if error.kind() == ErrorKind::Interrupted => {}
                        Err(error) => {
                            log::warn!(
                                "the instance socket stopped receiving ({error}); later starts run on their own"
                            );
                            return;
                        }
                    }
                }
            })?;
        Ok(rx)
    }
}

#[cfg(windows)]
mod windows {
    use super::{
        Instance, InstanceListener, MAX_REQUEST_LEN, RequestError, encode_request,
        handle_instance_requests,
    };
    use ::windows::{
        Win32::{
            Foundation::{
                CloseHandle, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_BROKEN_PIPE,
                ERROR_FILE_NOT_FOUND, ERROR_IO_PENDING, ERROR_MORE_DATA, ERROR_NO_DATA,
                ERROR_OPERATION_ABORTED, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED,
                ERROR_PIPE_NOT_CONNECTED, GetLastError, HANDLE, HLOCAL, LocalFree, WAIT_OBJECT_0,
                WAIT_TIMEOUT, WIN32_ERROR,
            },
            Security::{
                Authorization::{
                    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
                    SDDL_REVISION_1,
                },
                GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
                TOKEN_USER, TokenUser,
            },
            Storage::FileSystem::{
                CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED,
                FILE_GENERIC_WRITE, FILE_READ_ATTRIBUTES, FILE_SHARE_NONE, OPEN_EXISTING,
                PIPE_ACCESS_INBOUND, ReadFile, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
                WriteFile,
            },
            System::{
                IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
                Pipes::{
                    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe,
                    GetNamedPipeServerProcessId, PIPE_READMODE_MESSAGE, PIPE_REJECT_REMOTE_CLIENTS,
                    PIPE_TYPE_MESSAGE, PIPE_WAIT, WaitNamedPipeW,
                },
                RemoteDesktop::ProcessIdToSessionId,
                Threading::{
                    CreateEventW, CreateMutexW, GetCurrentProcess, GetCurrentProcessId, OpenMutexW,
                    OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
                    SYNCHRONIZATION_SYNCHRONIZE, WaitForSingleObject,
                },
            },
            UI::WindowsAndMessaging::AllowSetForegroundWindow,
        },
        core::{HSTRING, PWSTR},
    };
    use futures::channel::mpsc::UnboundedReceiver;
    use gpui::App;
    use std::time::{Duration, Instant};

    /// How long a second start waits for the running instance's pipe before
    /// it gives up.
    const SEND_TIMEOUT: Duration = Duration::from_secs(2);

    /// How long a second start waits before it looks again for a pipe that
    /// the starting instance has not created yet.
    const RETRY: Duration = Duration::from_millis(50);

    /// How long a second start waits before it looks again for the mutex of
    /// an instance that closed its pipe.
    const EXIT_POLL: Duration = Duration::from_millis(20);

    /// The names of the instance's mutex and pipe.
    #[derive(Debug, Clone)]
    pub(super) struct Names {
        /// The mutex, per logon session, that the installer looks for too.
        pub(super) mutex: String,
        /// The pipe, named with the session, since pipe names are shared by
        /// every user of the machine.
        pub(super) pipe: String,
    }

    impl Names {
        pub(super) fn new(name: &str) -> Result<Self, String> {
            let mut session = 0;
            // SAFETY: `session` is a valid place for the id, and the process
            // id is this process's.
            unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) }
                .map_err(|error| format!("this process's session is unknown ({error})"))?;
            Ok(Self {
                mutex: format!(r"Local\{name}"),
                pipe: format!(r"\\.\pipe\{name}-{session}"),
            })
        }
    }

    #[derive(Debug)]
    pub(super) struct Listener {
        pub(super) requests: UnboundedReceiver<Vec<u8>>,
        pub(super) thread: std::thread::JoinHandle<()>,
    }

    /// A handle this module opened, closed when dropped.
    pub(super) struct Handle(pub(super) HANDLE);

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: the handle was opened by this module and is closed once.
            // Fails only if the kernel handle is already invalid during Drop.
            unsafe { CloseHandle(self.0) }.ok();
        }
    }

    // SAFETY: a kernel handle may be used and closed from any thread, and each
    // `Handle` has one owner.
    unsafe impl Send for Handle {}

    /// The server end of the instance pipe, which the listener's thread owns.
    pub(super) struct Pipe(Handle);

    fn is(error: &::windows::core::Error, code: WIN32_ERROR) -> bool {
        error.code() == code.to_hresult()
    }

    /// Whether `error` says the other end of the pipe closed it.
    fn is_disconnected(error: &::windows::core::Error) -> bool {
        is(error, ERROR_NO_DATA)
            || is(error, ERROR_BROKEN_PIPE)
            || is(error, ERROR_PIPE_NOT_CONNECTED)
    }

    /// Creates the instance mutex: if it is new, this start is the one
    /// instance and listens on the pipe; if it exists, an instance runs, and
    /// this start hands it the arguments. If that instance ends before it
    /// is reached, the mutex is created again, within the same
    /// [`SEND_TIMEOUT`].
    pub(super) fn check(names: &Names, arguments: &[String]) -> Instance {
        check_with(names, arguments, || Ok(()), || Ok(()))
    }

    /// [`check`], with the steps [`start_listener`] takes before it makes its
    /// event and its thread.
    pub(super) fn check_with(
        names: &Names,
        arguments: &[String],
        before_event: impl FnOnce() -> std::io::Result<()>,
        before_spawn: impl FnOnce() -> std::io::Result<()>,
    ) -> Instance {
        let request = encode_request(arguments);
        let deadline = Instant::now() + SEND_TIMEOUT;
        let mutex_name = HSTRING::from(&names.mutex);
        loop {
            // SAFETY: the name is a valid string, alive until after the
            // last error is read, and the mutex takes the default security
            // of this process.
            let created = unsafe { CreateMutexW(None, false, &mutex_name) };
            // SAFETY: reads the error `CreateMutexW` left on this thread.
            let status = unsafe { GetLastError() };
            let sent = match created {
                Ok(mutex) if status != ERROR_ALREADY_EXISTS => {
                    return listen(names, Handle(mutex), before_event, before_spawn);
                }
                Ok(mutex) => {
                    drop(Handle(mutex));
                    send(&names.pipe, &mutex_name, &request, deadline)
                }
                // A mutex of a process this one may not open, such as the
                // same user's elevated instance: it runs, so the pipe is
                // tried.
                Err(error) if is(&error, ERROR_ACCESS_DENIED) => {
                    send(&names.pipe, &mutex_name, &request, deadline)
                }
                Err(error) => {
                    return alone(format!("the instance mutex cannot be created ({error})"));
                }
            };
            match sent {
                Sent::Done(instance) => return instance,
                Sent::Gone => tracing::debug!("the running instance ended, looking again"),
            }
        }
    }

    /// Hands the arguments to the running instance, or returns `None` when
    /// none runs. It creates neither the mutex nor the pipe.
    pub(super) fn forward(names: &Names, arguments: &[String]) -> Option<Instance> {
        let mutex = HSTRING::from(&names.mutex);
        if !mutex_exists(&mutex) {
            return None;
        }
        let request = encode_request(arguments);
        match send(&names.pipe, &mutex, &request, Instant::now() + SEND_TIMEOUT) {
            Sent::Done(instance) => Some(instance),
            Sent::Gone => None,
        }
    }

    /// Makes this start, which created `mutex`, the one instance. The pipe is
    /// made only once the listener's thread waits for it, so that no start
    /// can write to a pipe that nothing will read.
    fn listen(
        names: &Names,
        mutex: Handle,
        before_event: impl FnOnce() -> std::io::Result<()>,
        before_spawn: impl FnOnce() -> std::io::Result<()>,
    ) -> Instance {
        let (expose, inner) = match start_listener(before_event, before_spawn) {
            Ok(started) => started,
            Err(error) => {
                drop(mutex);
                tracing::debug!("instance mutex released");
                let reason = format!("the instance listener did not start ({error})");
                log::error!("{reason}; running without a single instance");
                return Instance::Alone(reason);
            }
        };
        let pipe = match create_pipe(&names.pipe) {
            Ok(pipe) => pipe,
            Err(reason) => {
                // Without a pipe the mutex would only make later starts wait
                // for nothing.
                drop(mutex);
                tracing::debug!("instance mutex released");
                return alone(reason);
            }
        };
        // The listener's thread holds the mutex while it listens, which is
        // as long as this process runs unless the pipe fails, so that the
        // installer's `AppMutex` sees the app. It waits until this send or
        // the sender's drop, so the send reaches it.
        // Fails only when the listener thread already exited.
        expose.send((pipe, mutex)).ok();
        tracing::debug!("listening");
        Instance::Listening(InstanceListener { inner })
    }

    pub(super) fn alone(reason: String) -> Instance {
        log::warn!("{reason}; running without a single instance");
        Instance::Alone(reason)
    }

    fn refused(error: String) -> Instance {
        let reason = format!("the running instance was not reached: {error}");
        log::warn!("{reason}");
        Instance::Refused(reason)
    }

    /// The user `process` runs as, as a SID string.
    fn user_of(process: HANDLE) -> ::windows::core::Result<String> {
        let mut token = HANDLE::default();
        // SAFETY: `process` may be queried, and `token` receives a handle
        // that is closed below.
        unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }?;
        let token = Handle(token);
        let mut len = 0;
        // SAFETY: asks only for the size, which fails with that size.
        // Expected ERROR_INSUFFICIENT_BUFFER; the second call validates the result.
        unsafe { GetTokenInformation(token.0, TokenUser, None, 0, &mut len) }.ok();
        // `u64`s, so the `TOKEN_USER` at the start is aligned.
        let mut buffer = vec![0_u64; (len as usize).div_ceil(8)];
        // SAFETY: `buffer` holds at least `len` writable bytes.
        unsafe {
            GetTokenInformation(
                token.0,
                TokenUser,
                Some(buffer.as_mut_ptr().cast()),
                len,
                &mut len,
            )
        }?;
        // SAFETY: `GetTokenInformation` wrote a `TOKEN_USER` at the start of
        // `buffer`, whose SID points into `buffer`, still alive below.
        let sid = unsafe { (*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid };
        let mut string = PWSTR::null();
        // SAFETY: `sid` is valid, and `string` receives a string freed below.
        unsafe { ConvertSidToStringSidW(sid, &mut string) }?;
        // SAFETY: `ConvertSidToStringSidW` wrote a NUL-terminated string.
        let user = String::from_utf16_lossy(unsafe { string.as_wide() });
        // SAFETY: `ConvertSidToStringSidW` allocated the string with
        // `LocalAlloc`, and nothing uses it after this.
        unsafe { LocalFree(Some(HLOCAL(string.0.cast()))) };
        Ok(user)
    }

    /// The user this process runs as.
    fn own_user() -> ::windows::core::Result<String> {
        // SAFETY: `GetCurrentProcess` returns a pseudo handle, which needs no
        // closing.
        user_of(unsafe { GetCurrentProcess() })
    }

    /// Creates the first and only instance of the pipe, which only this
    /// user and the system may open, and no other machine.
    pub(super) fn create_pipe(name: &str) -> Result<Pipe, String> {
        let user = own_user()
            .map_err(|error| format!("the instance pipe cannot be made private ({error})"))?;
        // A protected DACL, so that nothing is inherited into it.
        let sddl = HSTRING::from(format!("D:P(A;;GA;;;{user})(A;;GA;;;SY)"));
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: `sddl` is a valid string, and `descriptor` receives memory
        // freed below.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                &sddl,
                SDDL_REVISION_1,
                &mut descriptor,
                None,
            )
        }
        .map_err(|error| format!("the instance pipe cannot be made private ({error})"))?;
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: false.into(),
        };
        let name = HSTRING::from(name);
        // SAFETY: the name is a valid string, alive until after the last
        // error is read, and `attributes` points to a descriptor alive until
        // after the call.
        let pipe = unsafe {
            CreateNamedPipeW(
                &name,
                PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                0,
                MAX_REQUEST_LEN as u32,
                0,
                Some(&attributes),
            )
        };
        let error = ::windows::core::Error::from_thread();
        // SAFETY: the descriptor was allocated with `LocalAlloc`, and the
        // pipe keeps a copy of its own.
        unsafe { LocalFree(Some(HLOCAL(descriptor.0))) };
        if pipe.is_invalid() {
            return Err(format!("the instance pipe cannot be created ({error})"));
        }
        Ok(Pipe(Handle(pipe)))
    }

    /// What came of [`send`].
    pub(super) enum Sent {
        Done(Instance),
        /// The mutex is gone: the instance ended before it took the
        /// request.
        Gone,
    }

    /// Whether the mutex named `name` exists.
    fn mutex_exists(name: &HSTRING) -> bool {
        // SAFETY: the name is a valid string, and the handle is closed when
        // dropped.
        match unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, name) } {
            Ok(mutex) => {
                drop(Handle(mutex));
                true
            }
            Err(error) => !is(&error, ERROR_FILE_NOT_FOUND),
        }
    }

    fn timed_out(busy: Option<&str>, tries: u32) -> Instance {
        let seconds = SEND_TIMEOUT.as_secs();
        refused(match busy {
            Some(error) => format!(
                "it did not answer within {seconds} seconds, after {tries} tries (the pipe stayed busy: {error})"
            ),
            None => format!("it did not answer within {seconds} seconds, after {tries} tries"),
        })
    }

    /// The tries to open the pipe again.
    #[derive(Default)]
    struct Tries {
        count: u32,
        last: Option<&'static str>,
    }

    impl Tries {
        /// Counts one more try, logged at `trace`, and logs its reason at
        /// `debug` too when it first comes, or comes back after another.
        fn again(&mut self, reason: &'static str) {
            self.count += 1;
            tracing::trace!(tries = self.count, "{reason}");
            if self.last != Some(reason) {
                tracing::debug!(tries = self.count, "{reason}");
                self.last = Some(reason);
            }
        }
    }

    /// One try to hand the request over before `deadline`: a missing or busy
    /// pipe is left to the caller's next try, without a wait or a line in the
    /// log, and no other failure to open it is. Once the pipe opens, what
    /// comes of it is final, since a write that did not end may still be
    /// delivered.
    pub(super) fn retry(
        names: &Names,
        request: &Result<Vec<u8>, RequestError>,
        deadline: Instant,
    ) -> Option<Instance> {
        let mutex = HSTRING::from(&names.mutex);
        if Instant::now() >= deadline || !mutex_exists(&mutex) {
            return None;
        }
        let request = match request {
            Ok(request) => request,
            Err(error) => return Some(refused(error.to_string())),
        };
        let client = match open_pipe(&HSTRING::from(&names.pipe)) {
            Ok(client) => client,
            Err(error) if is(&error, ERROR_FILE_NOT_FOUND) || is(&error, ERROR_PIPE_BUSY) => {
                return None;
            }
            Err(error) => {
                return Some(refused(format!("the pipe cannot be opened ({error})")));
            }
        };
        match hand_over(client, &mutex, request, deadline) {
            Sent::Done(instance) => Some(instance),
            Sent::Gone => None,
        }
    }

    /// Opens the instance pipe for writing, once.
    fn open_pipe(name: &HSTRING) -> ::windows::core::Result<Handle> {
        // SAFETY: the name is a valid string, and the handle is closed when
        // dropped. The server may only identify this process, never act as
        // it.
        unsafe {
            CreateFileW(
                name,
                (FILE_GENERIC_WRITE | FILE_READ_ATTRIBUTES).0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION | FILE_FLAG_OVERLAPPED,
                None,
            )
        }
        .map(Handle)
    }

    /// Hands the request to the instance listening on `pipe` before
    /// `deadline`: opening the pipe, while it does not exist yet or is busy,
    /// checking its user, and writing.
    pub(super) fn send(
        pipe: &str,
        mutex: &HSTRING,
        request: &Result<Vec<u8>, RequestError>,
        deadline: Instant,
    ) -> Sent {
        let request = match request {
            Ok(request) => request,
            Err(error) => return Sent::Done(refused(error.to_string())),
        };
        let name = HSTRING::from(pipe);
        let mut busy: Option<String> = None;
        let mut tries = Tries::default();
        let client = loop {
            if Instant::now() >= deadline {
                return Sent::Done(timed_out(busy.as_deref(), tries.count));
            }
            let opened = open_pipe(&name);
            let remaining = deadline.saturating_duration_since(Instant::now());
            match opened {
                Ok(client) => break client,
                Err(error) if is(&error, ERROR_FILE_NOT_FOUND) => {
                    if !mutex_exists(mutex) {
                        return Sent::Gone;
                    }
                    tries.again("no pipe yet, the instance may be starting");
                    #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
                    std::thread::sleep(RETRY.min(remaining));
                }
                Err(error) if is(&error, ERROR_PIPE_BUSY) => {
                    tries.again("the pipe is busy with another start");
                    let wait = remaining.as_millis().clamp(1, u32::MAX as u128) as u32;
                    // SAFETY: the name is a valid string.
                    if let Err(error) = unsafe { WaitNamedPipeW(&name, wait) }.ok() {
                        let error = error.to_string();
                        if busy.as_ref() != Some(&error) {
                            tracing::debug!("the pipe stayed busy ({error})");
                        }
                        busy = Some(error);
                    }
                }
                Err(error) => {
                    return Sent::Done(refused(format!("the pipe cannot be opened ({error})")));
                }
            }
        };
        if tries.count > 0 {
            tracing::debug!(tries = tries.count, "the pipe opened");
        }
        hand_over(client, mutex, request, deadline)
    }

    /// Looks until the mutex is gone, which is `true`, or until no time
    /// remains, which is `false`. No sleep is longer than what remains.
    pub(super) fn wait_for_exit(
        mut exists: impl FnMut() -> bool,
        mut remaining: impl FnMut() -> Duration,
        mut sleep: impl FnMut(Duration),
    ) -> bool {
        while exists() {
            let left = remaining();
            if left.is_zero() {
                return false;
            }
            sleep(EXIT_POLL.min(left));
        }
        true
    }

    /// Checks that the server of `client` runs as this user, lets it take
    /// the foreground, and writes the request, all before `deadline`. If the
    /// server cannot be looked up, or the write is refused at once, and the
    /// mutex is gone, the instance ended before it took the request.
    pub(super) fn hand_over(
        client: Handle,
        mutex: &HSTRING,
        request: &[u8],
        deadline: Instant,
    ) -> Sent {
        // An instance that disconnected may be exiting: the system closes
        // its handles in any order, so its mutex may outlive its pipe for a
        // moment, and is waited for until the deadline.
        let ended = |reason: String, disconnected: bool| {
            let remaining = || {
                if disconnected {
                    deadline.saturating_duration_since(Instant::now())
                } else {
                    Duration::ZERO
                }
            };
            #[allow(clippy::disallowed_methods, reason = "startup, before the event loop")]
            if wait_for_exit(|| mutex_exists(mutex), remaining, std::thread::sleep) {
                Sent::Gone
            } else {
                Sent::Done(refused(reason))
            }
        };
        let mut server = 0;
        // SAFETY: `client` is an open pipe, and `server` a valid place.
        if let Err(error) = unsafe { GetNamedPipeServerProcessId(client.0, &mut server) } {
            let disconnected = is_disconnected(&error);
            return ended(
                format!("the pipe's process is unknown ({error})"),
                disconnected,
            );
        }
        // URLs may hold secrets: they go only to a process of this user.
        let own = match own_user() {
            Ok(own) => own,
            Err(error) => {
                return Sent::Done(refused(format!("this process's user is unknown ({error})")));
            }
        };
        match server_user(server) {
            Ok(user) if user == own => {}
            Ok(_) => return Sent::Done(refused("the pipe belongs to another user".into())),
            // An elevated process, for one, does not let others read its
            // token; a process that ended cannot be looked up.
            Err(error) => {
                return ended(
                    format!("the pipe's owner could not be checked ({error})"),
                    false,
                );
            }
        }
        // Windows lets a process take the foreground only from the one that
        // has it, or one that this allowed, and may refuse it even then.
        // SAFETY: takes a process id only.
        if let Err(error) = unsafe { AllowSetForegroundWindow(server) } {
            tracing::debug!("the running instance may not take the foreground ({error})");
        }
        match write(client, request, deadline) {
            Written::Whole(written) if written == request.len() => {
                tracing::debug!(bytes = request.len(), "sent to the running instance");
                Sent::Done(Instance::Forwarded)
            }
            Written::Whole(written) => Sent::Done(refused(format!(
                "only {written} of {} bytes were sent",
                request.len()
            ))),
            Written::NotStarted {
                reason,
                disconnected,
            } => ended(reason, disconnected),
            Written::Failed(reason) => Sent::Done(refused(reason)),
        }
    }

    /// What came of [`write`].
    enum Written {
        /// The write ended, with this many bytes.
        Whole(usize),
        /// Nothing was handed to the pipe; `disconnected` when the instance
        /// had closed it.
        NotStarted { reason: String, disconnected: bool },
        /// The write started, and failed or did not end in time.
        Failed(String),
    }

    /// An overlapped write, with what it uses kept together on the heap, so
    /// that a write still pending at the deadline can be left to the system.
    struct Write {
        overlapped: OVERLAPPED,
        buffer: Vec<u8>,
        event: Handle,
    }

    /// Writes `request` to `client`, opened for overlapped writes, as one
    /// message, and gives up at `deadline`, so that an instance that does
    /// not read never holds this start up.
    fn write(client: Handle, request: &[u8], deadline: Instant) -> Written {
        let not_in_time = || "the running instance did not take the request in time".to_owned();
        // SAFETY: a manual-reset event without a name, closed when dropped.
        let event = match unsafe { CreateEventW(None, true, false, None) } {
            Ok(event) => Handle(event),
            Err(error) => {
                return Written::NotStarted {
                    reason: format!("no event to wait on ({error})"),
                    disconnected: false,
                };
            }
        };
        let mut write = Box::new(Write {
            overlapped: OVERLAPPED {
                hEvent: event.0,
                ..Default::default()
            },
            buffer: request.to_vec(),
            event,
        });
        let wait = |deadline: Instant| {
            let remaining = deadline.saturating_duration_since(Instant::now());
            remaining.as_millis().min(u32::MAX as u128) as u32
        };
        if Instant::now() >= deadline {
            return Written::NotStarted {
                reason: not_in_time(),
                disconnected: false,
            };
        }
        // Why the wait ended early, kept for a cancel that ends the write.
        let mut cancelled = None;
        // SAFETY: `write` holds the buffer and the `OVERLAPPED` until the
        // write ends, or for ever if it may not have ended.
        let started = unsafe {
            WriteFile(
                client.0,
                Some(&write.buffer),
                None,
                Some(&raw mut write.overlapped),
            )
        };
        match started {
            Ok(()) => {}
            Err(error) if is(&error, ERROR_IO_PENDING) => {
                // SAFETY: the event is a valid handle.
                let waited = unsafe { WaitForSingleObject(write.event.0, wait(deadline)) };
                if waited != WAIT_OBJECT_0 {
                    let reason = if waited == WAIT_TIMEOUT {
                        not_in_time()
                    } else {
                        let error = ::windows::core::Error::from_thread();
                        format!("the write could not be waited for ({error})")
                    };
                    // SAFETY: cancels only this write.
                    // Fails only if the write already completed; WaitForSingleObject checks below.
                    unsafe { CancelIoEx(client.0, Some(&raw const write.overlapped)) }.ok();
                    // The deadline has passed, so the cancel is not waited
                    // for. Unless the write ended already, the system may
                    // still use the buffer and the `OVERLAPPED`: they and
                    // both handles are leaked on purpose, in a start that is
                    // about to exit.
                    // SAFETY: the event is a valid handle.
                    if unsafe { WaitForSingleObject(write.event.0, 0) } != WAIT_OBJECT_0 {
                        Box::leak(write);
                        std::mem::forget(client);
                        return Written::Failed(reason);
                    }
                    // A write that ended during the cancel was delivered,
                    // and counts.
                    cancelled = Some(reason);
                }
            }
            // Refused at once: nothing reached the pipe.
            Err(error) => {
                return Written::NotStarted {
                    disconnected: is_disconnected(&error),
                    reason: error.to_string(),
                };
            }
        }
        let mut written = 0;
        // SAFETY: the write has ended, and `written` is a valid place.
        match unsafe { GetOverlappedResult(client.0, &write.overlapped, &mut written, false) } {
            Ok(()) => Written::Whole(written as usize),
            Err(error) if is(&error, ERROR_OPERATION_ABORTED) => {
                Written::Failed(cancelled.unwrap_or_else(not_in_time))
            }
            Err(error) => Written::Failed(error.to_string()),
        }
    }

    /// The user the process `id` runs as.
    fn server_user(id: u32) -> ::windows::core::Result<String> {
        // SAFETY: opens the process for queries only; closed when dropped.
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id) }?;
        let process = Handle(process);
        user_of(process.0)
    }

    pub(super) fn serve(cx: &mut App, listener: Listener, scheme: &str) {
        handle_instance_requests(cx, listener.requests, scheme);
    }

    /// How long the running instance waits for a start that connected to
    /// send its request.
    const READ_TIMEOUT: Duration = SEND_TIMEOUT;

    /// The listener's thread owns what it uses: the pipe, its event, and
    /// the instance mutex.
    struct Listening {
        pipe: Pipe,
        event: Handle,
        /// Held only to be closed when the listener ends.
        _mutex: Handle,
    }

    /// Receives each message on the pipe on a thread of its own, and sends
    /// it on, each in the group `instance-receive`; the main thread then
    /// handles it in `instance-request`, as on Linux. A message larger than a
    /// request may be, or one that does not come in time, is refused there.
    /// The thread holds `mutex`, the instance's, for as long as it listens:
    /// if the pipe fails for good, it closes the mutex, so that later starts
    /// run on their own instead of waiting for it.
    #[cfg(test)]
    pub(super) fn receive(
        pipe: Pipe,
        mutex: Handle,
    ) -> std::io::Result<UnboundedReceiver<Vec<u8>>> {
        let (expose, listener) = start_listener(|| Ok(()), || Ok(()))?;
        expose
            .send((pipe, mutex))
            .map_err(|_| std::io::Error::other("the listener's thread ended"))?;
        Ok(listener.requests)
    }

    /// Starts the listener's thread, which receives on the pipe sent to it
    /// with the instance mutex, and ends if the sender is dropped instead.
    fn start_listener(
        before_event: impl FnOnce() -> std::io::Result<()>,
        before_spawn: impl FnOnce() -> std::io::Result<()>,
    ) -> std::io::Result<(std::sync::mpsc::Sender<(Pipe, Handle)>, Listener)> {
        before_event()?;
        // SAFETY: a manual-reset event without a name, closed when dropped.
        let event = unsafe { CreateEventW(None, true, false, None) }
            .map(Handle)
            .map_err(std::io::Error::other)?;
        let (expose, exposed) = std::sync::mpsc::channel();
        let (tx, rx) = futures::channel::mpsc::unbounded();
        before_spawn()?;
        let thread = std::thread::Builder::new()
            .name("instance-listener".into())
            .spawn(move || {
                let Ok((pipe, mutex)) = exposed.recv() else {
                    return;
                };
                let listening = Listening {
                    pipe,
                    event,
                    _mutex: mutex,
                };
                let handle = (listening.pipe.0).0;
                let event = &listening.event;
                let stopped = |error: &dyn std::fmt::Display| {
                    log::warn!(
                        "the instance pipe stopped receiving ({error}); later starts run on their own"
                    );
                };
                let mut buffer = vec![0; MAX_REQUEST_LEN];
                loop {
                    if let Err(error) = connect(handle, event) {
                        // Whatever state the pipe is in, disconnecting
                        // makes it ready to listen again.
                        // SAFETY: `handle` is the server end of the pipe,
                        // which only this thread uses.
                        if let Err(error) = unsafe { DisconnectNamedPipe(handle) } {
                            // Dropping `listening` closes the mutex.
                            return stopped(&error);
                        }
                        log::warn!("a start could not connect to the instance pipe ({error})");
                        #[allow(clippy::disallowed_methods, reason = "instance-listener thread")]
                        std::thread::sleep(RETRY);
                        continue;
                    }
                    let _group = tracing::info_span!("instance-receive").entered();
                    let request = read_request(handle, event, &mut buffer);
                    // SAFETY: as above.
                    if let Err(error) = unsafe { DisconnectNamedPipe(handle) } {
                        return stopped(&error);
                    }
                    match request {
                        Ok(Some(request)) => {
                            tracing::debug!(bytes = request.len(), "read");
                            if tx.unbounded_send(request).is_err() {
                                return;
                            }
                        }
                        Ok(None) => {}
                        Err(reason) => {
                            log::warn!("a request from another start was refused: {reason}");
                        }
                    }
                }
            })?;
        let listener = Listener {
            requests: rx,
            thread,
        };
        Ok((expose, listener))
    }

    /// Waits for the next start to connect. A start that connected, and
    /// even one that wrote and closed, before this call counts as connected:
    /// what it wrote is still there to read.
    fn connect(pipe: HANDLE, event: &Handle) -> ::windows::core::Result<()> {
        let mut overlapped = OVERLAPPED {
            hEvent: event.0,
            ..Default::default()
        };
        // SAFETY: `overlapped` stays alive until the connection is made,
        // which is waited for below.
        match unsafe { ConnectNamedPipe(pipe, Some(&raw mut overlapped)) } {
            Ok(()) => Ok(()),
            Err(error) if is(&error, ERROR_PIPE_CONNECTED) || is(&error, ERROR_NO_DATA) => Ok(()),
            Err(error) if is(&error, ERROR_IO_PENDING) => {
                let mut transferred = 0;
                // SAFETY: waits until the connection is made.
                unsafe { GetOverlappedResult(pipe, &overlapped, &mut transferred, true) }
            }
            Err(error) => Err(error),
        }
    }

    /// Reads one message within [`READ_TIMEOUT`], or `None` when the start
    /// closed the pipe without writing. A message larger than `buffer`,
    /// which holds the largest request, is refused; disconnecting drops the
    /// rest of it.
    fn read_request(
        pipe: HANDLE,
        event: &Handle,
        buffer: &mut [u8],
    ) -> Result<Option<Vec<u8>>, String> {
        let mut overlapped = OVERLAPPED {
            hEvent: event.0,
            ..Default::default()
        };
        // SAFETY: `buffer` and `overlapped` stay alive until the read ends,
        // which is waited for below, also after a cancel.
        let started = unsafe { ReadFile(pipe, Some(buffer), None, Some(&raw mut overlapped)) };
        match started {
            Ok(()) => {}
            Err(error) if is(&error, ERROR_IO_PENDING) => {
                let wait = READ_TIMEOUT.as_millis() as u32;
                // SAFETY: the event is a valid handle.
                if unsafe { WaitForSingleObject(event.0, wait) } != WAIT_OBJECT_0 {
                    // The end of the cancel is waited for without a limit,
                    // since the system may use `buffer` and `overlapped`
                    // until then. This is the listener's own thread: it only
                    // holds up later starts, which give up after their own
                    // two seconds.
                    // SAFETY: cancels only this read, whose end is waited
                    // for below.
                    // Fails only if the read already completed; GetOverlappedResult reports it.
                    unsafe { CancelIoEx(pipe, Some(&raw const overlapped)) }.ok();
                }
            }
            Err(error) => return read_error(error),
        }
        let mut len = 0;
        // SAFETY: waits until the read ends, then reads its result.
        match unsafe { GetOverlappedResult(pipe, &overlapped, &mut len, true) } {
            Ok(()) => Ok(Some(buffer[..len as usize].to_vec())),
            Err(error) if is(&error, ERROR_OPERATION_ABORTED) => Err(format!(
                "nothing came within {} seconds",
                READ_TIMEOUT.as_secs()
            )),
            Err(error) => read_error(error),
        }
    }

    fn read_error(error: ::windows::core::Error) -> Result<Option<Vec<u8>>, String> {
        if is(&error, ERROR_BROKEN_PIPE) || is(&error, ERROR_NO_DATA) {
            Ok(None)
        } else if is(&error, ERROR_MORE_DATA) {
            Err(format!(
                "the request is more than the {MAX_REQUEST_LEN} bytes the running instance reads"
            ))
        } else {
            Err(format!("the request cannot be read ({error})"))
        }
    }
}

#[cfg(all(test, unix))]
mod tests;

#[cfg(all(test, windows))]
mod windows_tests;
