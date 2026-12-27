use std::{
    any::Any,
    fs::File,
    future::Future,
    io::{self, Seek as _, Write as _},
    pin::pin,
    sync::Arc,
    time::Duration,
};

use futures::future::{BoxFuture, Either, select};
use gpui::{AnyWindowHandle, App, AppContext as _, AsyncApp};

#[cfg(target_os = "linux")]
use super::linux;
use super::{Completion, PrintJob, PrintOutcome, Printing};

const SETUP_TIMEOUT: Duration = Duration::from_secs(10);
const PARENT_TIMEOUT: Duration = Duration::from_secs(5);
const PREPARE_TIMEOUT: Duration = Duration::from_secs(300);
const PRINT_TIMEOUT: Duration = Duration::from_secs(60);

#[doc(hidden)]
#[derive(Clone)]
pub enum PortalResponse<T> {
    Success(T),
    Cancelled,
    Other,
}

#[doc(hidden)]
pub struct PortalError(pub String);

#[doc(hidden)]
pub trait PortalTransport: Send + Sync + 'static {
    fn has_print_service(&self) -> BoxFuture<'static, Result<bool, PortalError>>;
    fn prepare_print(
        &self,
        parent: Option<String>,
    ) -> BoxFuture<'static, Result<PortalResponse<u32>, PortalError>>;
    fn print(
        &self,
        parent: Option<String>,
        token: u32,
        pdf: File,
    ) -> BoxFuture<'static, Result<PortalResponse<()>, PortalError>>;
}

#[doc(hidden)]
pub struct ExportedParent {
    pub identifier: String,
    pub keep_alive: Box<dyn Any + Send>,
}

#[doc(hidden)]
pub trait ParentExporter: Send + Sync + 'static {
    fn export(&self, window: AnyWindowHandle) -> BoxFuture<'static, Option<ExportedParent>>;
}

#[derive(Clone, Default)]
pub(super) struct Configuration {
    transport: Option<Arc<dyn PortalTransport>>,
    exporter: Option<Arc<dyn ParentExporter>>,
}

#[doc(hidden)]
pub fn set_portal_transport(cx: &mut App, transport: Arc<dyn PortalTransport>) {
    cx.default_global::<Printing>().portal.transport = Some(transport);
}

#[doc(hidden)]
pub fn set_parent_exporter(cx: &mut App, exporter: Arc<dyn ParentExporter>) {
    cx.default_global::<Printing>().portal.exporter = Some(exporter);
}

pub(super) struct Ready {
    transport: Arc<dyn PortalTransport>,
    parent: ExportedParent,
}

pub(super) async fn prepare(window: AnyWindowHandle, cx: &AsyncApp) -> Result<Ready, PrintOutcome> {
    let config = cx.update(|cx| cx.default_global::<Printing>().portal.clone());
    #[cfg(target_os = "linux")]
    let transport = if let Some(transport) = config.transport {
        transport
    } else {
        if config.exporter.is_none() && !linux::has_native_parent(window, cx) {
            return Err(PrintOutcome::NoWindow);
        }
        deadline(cx, SETUP_TIMEOUT, linux::connect(cx)).await??
    };
    #[cfg(not(target_os = "linux"))]
    let transport = config.transport.ok_or(PrintOutcome::Unavailable)?;

    match deadline(cx, SETUP_TIMEOUT, transport.has_print_service()).await? {
        Ok(true) => {}
        Ok(false) => return Err(PrintOutcome::Unavailable),
        Err(_) => return Err(PrintOutcome::Failed),
    }
    let parent = if let Some(exporter) = config.exporter {
        deadline(cx, PARENT_TIMEOUT, exporter.export(window)).await?
    } else {
        #[cfg(target_os = "linux")]
        {
            deadline(cx, PARENT_TIMEOUT, linux::export_parent(window, cx)).await??
        }
        #[cfg(not(target_os = "linux"))]
        None
    };
    Ok(Ready {
        transport,
        parent: parent.ok_or(PrintOutcome::NoWindow)?,
    })
}

impl Ready {
    pub(super) async fn submit(
        self,
        job: PrintJob,
        completion: &Completion,
        cx: &AsyncApp,
    ) -> PrintOutcome {
        let result = self.print(job, cx).await;
        // This is the same poll in which the final portal reply was decoded.
        let outcome = result.map_or_else(|outcome| outcome, |()| PrintOutcome::HandedOff);
        completion.record(outcome.into());
        outcome
    }

    async fn print(&self, job: PrintJob, cx: &AsyncApp) -> Result<(), PrintOutcome> {
        let parent = Some(self.parent.identifier.clone());
        let token = response(
            deadline(
                cx,
                PREPARE_TIMEOUT,
                self.transport.prepare_print(parent.clone()),
            )
            .await?,
        )?;
        let file = cx
            .background_spawn(async move { private_pdf(&job.pdf) })
            .await
            .map_err(|_| PrintOutcome::Failed)?;
        response(deadline(cx, PRINT_TIMEOUT, self.transport.print(parent, token, file)).await?)
    }
}

async fn deadline<T>(
    cx: &AsyncApp,
    duration: Duration,
    operation: impl Future<Output = T>,
) -> Result<T, PrintOutcome> {
    match select(pin!(operation), cx.background_executor().timer(duration)).await {
        Either::Left((result, _)) => Ok(result),
        Either::Right(_) => Err(PrintOutcome::Incomplete),
    }
}

fn response<T>(result: Result<PortalResponse<T>, PortalError>) -> Result<T, PrintOutcome> {
    match result {
        Ok(PortalResponse::Success(value)) => Ok(value),
        Ok(PortalResponse::Cancelled) => Err(PrintOutcome::Cancelled),
        Ok(PortalResponse::Other) => Err(PrintOutcome::Incomplete),
        Err(_) => Err(PrintOutcome::Failed),
    }
}

fn private_pdf(pdf: &[u8]) -> io::Result<File> {
    let mut file = anonymous_file()?;
    file.write_all(pdf)?;
    file.rewind()?;
    Ok(file)
}

#[cfg(target_os = "linux")]
fn anonymous_file() -> io::Result<File> {
    use std::os::{fd::FromRawFd as _, unix::fs::PermissionsExt as _};

    // SAFETY: The name is NUL-terminated. A successful call yields a new FD.
    let fd = unsafe { libc::memfd_create(c"Document".as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: The successful memfd call transferred this descriptor to us.
    let file = unsafe { File::from_raw_fd(fd) };
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    Ok(file)
}

// The following platforms can only enter the portal flow with a test transport.
#[cfg(all(unix, not(target_os = "linux")))]
fn anonymous_file() -> io::Result<File> {
    use std::os::fd::FromRawFd as _;

    // SAFETY: tmpfile opens an unnamed temporary stream, possibly returning NULL.
    let stream = unsafe { libc::tmpfile() };
    if stream.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: The stream is live, under our ownership, and closed after duplication.
    unsafe {
        let fd = libc::fcntl(libc::fileno(stream), libc::F_DUPFD_CLOEXEC, 0);
        let result = if fd >= 0 {
            Ok(File::from_raw_fd(fd))
        } else {
            Err(io::Error::last_os_error())
        };
        libc::fclose(stream);
        result
    }
}

#[cfg(windows)]
fn anonymous_file() -> io::Result<File> {
    use std::{
        fs::OpenOptions,
        os::windows::fs::OpenOptionsExt as _,
        sync::atomic::{AtomicU64, Ordering},
    };
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_DELETE_ON_CLOSE, FILE_SHARE_NONE};

    static NEXT: AtomicU64 = AtomicU64::new(0);
    let pid = std::process::id();
    loop {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("yard-print-test-{pid}-{id}"));
        #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
        let result = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .share_mode(FILE_SHARE_NONE.0)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0)
            .open(path);
        if !matches!(&result, Err(error) if error.kind() == io::ErrorKind::AlreadyExists) {
            return result;
        }
    }
}

#[cfg(not(any(unix, windows)))]
fn anonymous_file() -> io::Result<File> {
    Err(io::ErrorKind::Unsupported.into())
}
