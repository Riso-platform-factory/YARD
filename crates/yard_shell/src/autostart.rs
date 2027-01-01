use crate::Extension;
use futures::{FutureExt, channel::oneshot, future::Shared};
use gpui::{App, AppContext, Global, Task};
#[cfg(any(test, feature = "test-support"))]
use std::sync::Mutex;
use std::{
    cell::RefCell,
    collections::HashMap,
    fmt,
    rc::{Rc, Weak},
    sync::Arc,
};

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
use std::path::Path;

#[cfg(any(test, target_os = "linux"))]
mod linux;
#[cfg(test)]
use linux::linux_autostart;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutostartStatus {
    Enabled,
    Disabled,
    PathMismatch,
    NeedsApproval,
    NotSupported,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutostartError {
    NotSupported,
    NeedsApproval,
    Failed,
}

impl fmt::Display for AutostartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotSupported => "launch at login is not supported here",
            Self::NeedsApproval => {
                "launch at login needs the user's approval in the system settings"
            }
            Self::Failed => "launch at login failed",
        })
    }
}

impl std::error::Error for AutostartError {}

#[derive(Clone)]
pub struct AutostartBackend {
    kind: BackendKind,
}

#[derive(Clone)]
enum BackendKind {
    System(Arc<SystemBackend>),
    Unsupported,
    #[cfg(any(test, feature = "test-support"))]
    Memory(Arc<Mutex<Memory>>),
}

struct SystemBackend {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    exe: Result<std::path::PathBuf, OperationError>,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    identifier: String,
    #[cfg(target_os = "linux")]
    product_name: String,
}

#[cfg(any(test, feature = "test-support"))]
struct Memory {
    status: AutostartStatus,
    failure: Option<AutostartError>,
}

type Operation = Result<AutostartStatus, OperationError>;

#[derive(Clone, Copy)]
struct OperationError {
    error: AutostartError,
    system_status: Option<i64>,
}

impl From<AutostartError> for OperationError {
    fn from(error: AutostartError) -> Self {
        Self {
            error,
            system_status: None,
        }
    }
}

impl OperationError {
    #[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
    fn io(error: std::io::Error) -> Self {
        Self {
            error: AutostartError::Failed,
            system_status: error.raw_os_error().map(i64::from),
        }
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn system(status: impl Into<i64>) -> Self {
        Self {
            error: AutostartError::Failed,
            system_status: Some(status.into()),
        }
    }
}

impl AutostartBackend {
    pub fn system(_identifier: &str, _product_name: &str) -> Self {
        Self {
            kind: BackendKind::System(Arc::new(SystemBackend {
                // After an in-place update Linux may append " (deleted)" to current_exe.
                #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
                exe: std::env::current_exe().map_err(OperationError::io),
                #[cfg(any(target_os = "linux", target_os = "windows"))]
                identifier: _identifier.into(),
                #[cfg(target_os = "linux")]
                product_name: _product_name.into(),
            })),
        }
    }

    pub fn unsupported() -> Self {
        Self {
            kind: BackendKind::Unsupported,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn memory() -> Self {
        Self {
            kind: BackendKind::Memory(Arc::new(Mutex::new(Memory {
                status: AutostartStatus::Disabled,
                failure: None,
            }))),
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_status(&self, status: AutostartStatus) {
        if let BackendKind::Memory(memory) = &self.kind {
            memory.lock().unwrap().status = status;
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn fail_next(&self, error: AutostartError) {
        if let BackendKind::Memory(memory) = &self.kind {
            memory.lock().unwrap().failure = Some(error);
        }
    }

    fn operate(&self, enabled: Option<bool>) -> Operation {
        match &self.kind {
            BackendKind::System(system) => system.operate(enabled),
            BackendKind::Unsupported => match enabled {
                Some(_) => Err(AutostartError::NotSupported.into()),
                None => Ok(AutostartStatus::NotSupported),
            },
            #[cfg(any(test, feature = "test-support"))]
            BackendKind::Memory(memory) => {
                let mut memory = memory.lock().unwrap();
                if let Some(error) = memory.failure.take() {
                    return Err(error.into());
                }
                if let Some(enabled) = enabled {
                    memory.status = match (memory.status, enabled) {
                        (AutostartStatus::NotSupported, _) => {
                            return Err(AutostartError::NotSupported.into());
                        }
                        (AutostartStatus::NeedsApproval, true) => {
                            return Err(AutostartError::NeedsApproval.into());
                        }
                        (_, true) => AutostartStatus::Enabled,
                        (_, false) => AutostartStatus::Disabled,
                    };
                }
                Ok(memory.status)
            }
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
impl SystemBackend {
    fn operate(&self, enabled: Option<bool>) -> Operation {
        match enabled {
            Some(_) => Err(AutostartError::NotSupported.into()),
            None => Ok(AutostartStatus::NotSupported),
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
impl SystemBackend {
    fn exe(&self) -> Result<&Path, OperationError> {
        self.exe.as_deref().map_err(|error| *error)
    }
}

struct InstalledBackend {
    backend: AutostartBackend,
    tail: Rc<RefCell<Shared<Task<()>>>>,
}

impl Global for InstalledBackend {}

pub fn set_autostart_backend(cx: &mut App, backend: AutostartBackend) {
    if cx.has_global::<InstalledBackend>() {
        log::error!("autostart backend was already set");
        return;
    }
    cx.set_global(InstalledBackend {
        backend,
        tail: Rc::new(RefCell::new(Task::ready(()).shared())),
    });
    cx.on_app_quit(|cx| {
        let tail = cx.global::<InstalledBackend>().tail.clone();
        async move {
            // GPUI polls this future after all quit handlers have queued their changes.
            let last = tail.borrow().clone();
            last.await;
        }
    })
    .detach();
}

impl Extension {
    pub fn launch_at_login(&self, cx: &App) -> Task<Result<AutostartStatus, AutostartError>> {
        let span = tracing::info_span!("autostart-status", extension = self.name.as_str());
        Self::autostart(None, span, cx)
    }

    pub fn set_launch_at_login(
        &self,
        enabled: bool,
        cx: &App,
    ) -> Task<Result<AutostartStatus, AutostartError>> {
        let span = tracing::info_span!("autostart-set", extension = self.name.as_str(), enabled);
        Self::autostart(Some(enabled), span, cx)
    }

    fn autostart(
        enabled: Option<bool>,
        span: tracing::Span,
        cx: &App,
    ) -> Task<Result<AutostartStatus, AutostartError>> {
        let Some(queue) = cx.try_global::<InstalledBackend>() else {
            let _group = span.enter();
            tracing::warn!("autostart backend has not been set");
            missing_backend(cx);
            return Task::ready(Err(AutostartError::Failed));
        };
        let backend = queue.backend.clone();
        let previous = queue.tail.borrow().clone();
        let (send, receive) = oneshot::channel();
        // The application owns the work so dropping a caller's reply cannot cancel a change.
        let work = cx.background_spawn(async move {
            previous.await;
            let result = span.in_scope(|| backend.run(enabled));
            send.send(result).ok(); // The caller may have dropped its task.
        });
        *queue.tail.borrow_mut() = work.shared();
        cx.background_spawn(async move { receive.await.unwrap_or(Err(AutostartError::Failed)) })
    }
}

impl AutostartBackend {
    fn run(&self, enabled: Option<bool>) -> Result<AutostartStatus, AutostartError> {
        match self.operate(enabled) {
            Ok(status) => {
                if enabled.is_some() {
                    tracing::debug!(?status, "updated");
                } else {
                    tracing::debug!(?status, "checked");
                }
                Ok(status)
            }
            Err(OperationError {
                error,
                system_status,
            }) => {
                match error {
                    AutostartError::Failed => {
                        tracing::warn!(reason = %error, system_status, "launch at login failed");
                        if let Some(status) = system_status {
                            log::warn!("{error} (system status {status})");
                        } else {
                            log::warn!("{error}");
                        }
                    }
                    _ if enabled.is_some() => tracing::info!(reason = %error, "refused"),
                    _ => {}
                }
                Err(error)
            }
        }
    }
}

fn missing_backend(cx: &App) {
    thread_local! {
        static REPORTED: RefCell<HashMap<*const App, Weak<()>>> = RefCell::new(HashMap::new());
    }
    let first = REPORTED.with_borrow_mut(|reported| {
        reported.retain(|_, marker| marker.strong_count() != 0);
        let std::collections::hash_map::Entry::Vacant(entry) = reported.entry(cx) else {
            return false;
        };
        // The operations have only &App. Keep the marker in an app-owned observer
        // so a later app can reuse the same address without inheriting the report.
        let marker = Rc::new(());
        entry.insert(Rc::downgrade(&marker));
        cx.on_app_lifecycle(move |_, _| {
            let _marker = &marker;
        })
        .detach();
        true
    });
    if first {
        log::error!("autostart backend has not been set");
    }
}

#[cfg(any(test, target_os = "linux"))]
fn desktop_entry(product_name: &str, exe: &Path) -> String {
    fn escape(value: &str) -> String {
        value
            .replace('\\', "\\\\")
            .replace('\n', "\\n")
            .replace('\r', "\\r")
            .replace('\t', "\\t")
    }

    let without_leading = product_name.trim_start_matches(' ');
    let trimmed = without_leading.trim_end_matches(' ');
    let leading = product_name.len() - without_leading.len();
    let trailing = without_leading.len() - trimmed.len();
    let name = escape(trimmed);
    let name = format!("{}{name}{}", "\\s".repeat(leading), "\\s".repeat(trailing));
    let command = exe
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('`', "\\`")
        .replace('$', "\\$")
        .replace('%', "%%");
    let command = escape(&command);
    format!(
        "[Desktop Entry]\nType=Application\nName={name}\nExec=\"{command}\"\nX-GNOME-Autostart-enabled=true\n"
    )
}

#[cfg(test)]
fn desktop_entry_enabled(text: &str) -> bool {
    matches!(parse_desktop_entry(text), Some(DesktopEntry::Program(_)))
}

#[cfg(any(test, target_os = "linux"))]
enum DesktopEntry {
    Off,
    Program(String),
}

#[cfg(any(test, target_os = "linux"))]
fn exec_program(value: &str) -> Option<String> {
    // Desktop Entry string escapes are decoded before Exec quoting and field codes.
    let mut chars = value.chars().peekable();
    let mut decoded = std::iter::from_fn(|| {
        let ch = chars.next()?;
        if ch != '\\' {
            return Some(ch);
        }
        let escape = match chars.peek() {
            Some('s') => ' ',
            Some('n') => '\n',
            Some('r') => '\r',
            Some('t') => '\t',
            Some('\\') => '\\',
            _ => return Some(ch),
        };
        chars.next();
        Some(escape)
    })
    .peekable();
    let mut program = String::new();
    let mut quoted = false;
    let mut first = true;
    while let Some(ch) = decoded.next() {
        let ch = match ch {
            '"' => {
                quoted = !quoted;
                continue;
            }
            '\\' if quoted && matches!(decoded.peek(), Some('"' | '`' | '$' | '\\')) => {
                decoded.next()?
            }
            ch if !quoted && ch.is_ascii_whitespace() => {
                first = false;
                continue;
            }
            ch => ch,
        };
        if first {
            program.push(ch);
        }
    }
    (!quoted && !program.is_empty()).then(|| program.replace("%%", "%"))
}

#[cfg(any(test, target_os = "linux"))]
fn parse_desktop_entry(text: &str) -> Option<DesktopEntry> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut group = None;
    let mut found_entry = false;
    let mut entry_type = None;
    let mut program = None;
    let mut off = false;
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(header) = line.strip_prefix('[') {
            let name = header.strip_suffix(']')?;
            if name.is_empty() || name.contains(['[', ']']) {
                return None;
            }
            if name == "Desktop Entry" {
                if found_entry {
                    return None;
                }
                found_entry = true;
            }
            group = Some(name);
            continue;
        }
        let (key, value) = line.split_once('=')?;
        let key = key.trim();
        let value = value.trim();
        let name = if let Some((name, suffix)) = key.split_once('[') {
            let locale = suffix.strip_suffix(']')?;
            if locale.is_empty()
                || !locale
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_.@-".contains(&byte))
            {
                return None;
            }
            name
        } else {
            key
        };
        if group.is_none()
            || name.is_empty()
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return None;
        }
        if key == "Exec" {
            let executable = exec_program(value)?;
            if group == Some("Desktop Entry") && program.replace(executable).is_some() {
                return None;
            }
        }
        if group == Some("Desktop Entry") {
            match (key, value) {
                ("Type", value) if entry_type.is_none() => entry_type = Some(value),
                ("Type", _) => return None,
                ("Hidden", "true") | ("X-GNOME-Autostart-enabled", "false") => off = true,
                _ => {}
            }
        }
    }
    if entry_type != Some("Application") {
        return None;
    }
    let program = program?;
    Some(if off {
        DesktopEntry::Off
    } else {
        DesktopEntry::Program(program)
    })
}

#[cfg(any(test, target_os = "windows"))]
fn windows_run_command(exe: &Path) -> Option<String> {
    // A Windows executable filename cannot contain quotes or end in a separator.
    let path = exe.to_str()?;
    (path.encode_utf16().count() + 2 <= 260).then(|| format!("\"{path}\""))
}

#[cfg(any(test, target_os = "windows"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WindowsRun {
    Missing,
    Matches,
    Mismatch,
}

#[cfg(any(test, target_os = "windows"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WindowsAction {
    None,
    Write,
    Remove,
}

#[cfg(any(test, target_os = "windows"))]
fn windows_run_matches(value: Option<&str>, exe: &Path) -> bool {
    let (Some(value), Some(exe)) = (value, exe.to_str()) else {
        return false;
    };
    let mut program = String::new();
    let mut quoted = false;
    for ch in value.trim_start_matches([' ', '\t']).chars() {
        match ch {
            '"' => quoted = !quoted,
            ' ' | '\t' if !quoted => break,
            _ => program.push(ch),
        }
    }
    !quoted && !program.is_empty() && program.to_lowercase() == exe.to_lowercase()
}

#[cfg(any(test, target_os = "windows"))]
fn windows_outcome(
    enabled: Option<bool>,
    run: WindowsRun,
    approval_disabled: bool,
) -> (WindowsAction, Result<AutostartStatus, AutostartError>) {
    let run_present = run != WindowsRun::Missing;
    let action = match enabled {
        Some(true) if !run_present || (run == WindowsRun::Mismatch && !approval_disabled) => {
            WindowsAction::Write
        }
        Some(false) if run_present => WindowsAction::Remove,
        _ => WindowsAction::None,
    };
    let status = match enabled {
        Some(false) => Ok(AutostartStatus::Disabled),
        Some(true) if approval_disabled => Err(AutostartError::NeedsApproval),
        Some(true) => Ok(AutostartStatus::Enabled),
        None if !run_present => Ok(AutostartStatus::Disabled),
        None if approval_disabled => Ok(AutostartStatus::NeedsApproval),
        None if run == WindowsRun::Mismatch => Ok(AutostartStatus::PathMismatch),
        None => Ok(AutostartStatus::Enabled),
    };
    (action, status)
}

#[cfg(any(test, target_os = "windows"))]
fn startup_approved_disabled(bytes: &[u8]) -> bool {
    bytes.first().is_some_and(|byte| byte & 1 != 0)
}

#[cfg(any(test, target_os = "macos"))]
fn macos_status(raw: isize) -> Option<AutostartStatus> {
    match raw {
        0 | 3 => Some(AutostartStatus::Disabled),
        1 => Some(AutostartStatus::Enabled),
        2 => Some(AutostartStatus::NeedsApproval),
        _ => None,
    }
}

#[cfg(any(test, target_os = "macos"))]
fn in_app_bundle(exe: &Path) -> bool {
    let mut components = exe.components().rev();
    matches!(
        (components.next(), components.next(), components.next(), components.next()),
        (
            Some(std::path::Component::Normal(_)),
            Some(std::path::Component::Normal(macos)),
            Some(std::path::Component::Normal(contents)),
            Some(std::path::Component::Normal(bundle)),
        ) if macos == "MacOS" && contents == "Contents" && Path::new(bundle).extension().is_some_and(|ext| ext == "app")
    )
}

#[cfg(test)]
mod tests;
