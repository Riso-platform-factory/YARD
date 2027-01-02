#[cfg(unix)]
#[path = "writer/unix.rs"]
mod platform;
#[cfg(windows)]
#[path = "writer/windows.rs"]
mod platform;

use std::{
    fs::File,
    hash::{BuildHasher, RandomState},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

use gpui::App;
#[cfg(any(test, feature = "test-support"))]
use gpui::Global;
use yard_ui::print_layout::{Pages, write_pdf};

use super::{PdfExportFailure, PdfExportRefused, PdfExportResult, Publication};
use platform::{Directory, FileIdentity, Staging};

pub struct PdfOverwriteApproval {
    path: PathBuf,
    directory: FileIdentity,
    file: FileIdentity,
    // Keeping the original file open prevents its identity being reused.
    _original: File,
}

impl PdfOverwriteApproval {
    pub fn capture(path: &Path) -> io::Result<Self> {
        let (directory, name) = open_target(path)?;
        let original = directory.open_file(name)?;
        if !original.metadata()?.is_file() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(Self {
            path: path.to_owned(),
            directory: directory.identity()?,
            file: platform::identity(&original)?,
            _original: original,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PdfWriteError {
    AlreadyExists,
    Failed(PdfExportFailure),
}

pub struct PdfTemporaryFile {
    file: Option<File>,
    staging: Staging,
    approval: Option<PdfOverwriteApproval>,
}

impl PdfTemporaryFile {
    #[cfg(any(test, feature = "test-support"))]
    pub fn path(&self) -> &Path {
        self.staging.path()
    }

    pub fn file(&mut self) -> &mut File {
        self.file
            .as_mut()
            .expect("temporary file is open for writing")
    }
}

pub trait PdfWriter: Send + Sync + 'static {
    fn write_temp(&self, temp: &mut PdfTemporaryFile, bytes: &[u8])
    -> Result<(), PdfExportFailure>;

    fn commit_temp(
        &self,
        temp: &PdfTemporaryFile,
        target: &Path,
        overwrite: bool,
    ) -> Result<(), PdfWriteError>;

    fn remove_temp(&self, temp: &PdfTemporaryFile) -> Result<(), PdfExportFailure>;
}

#[cfg(any(test, feature = "test-support"))]
struct ExportWriter(Arc<dyn PdfWriter>);
#[cfg(any(test, feature = "test-support"))]
impl Global for ExportWriter {}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn set_pdf_writer(cx: &mut App, writer: Arc<dyn PdfWriter>) {
    cx.set_global(ExportWriter(writer));
}

pub(super) fn pdf_writer(_cx: &App) -> Arc<dyn PdfWriter> {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(entry) = _cx.try_global::<ExportWriter>() {
        return entry.0.clone();
    }
    default_pdf_writer()
}

pub fn default_pdf_writer() -> Arc<dyn PdfWriter> {
    Arc::new(FileWriter)
}

struct FileWriter;

impl PdfWriter for FileWriter {
    fn write_temp(
        &self,
        temp: &mut PdfTemporaryFile,
        bytes: &[u8],
    ) -> Result<(), PdfExportFailure> {
        let file = temp.file();
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(|_| PdfExportFailure::Write)
    }

    fn commit_temp(
        &self,
        temp: &PdfTemporaryFile,
        target: &Path,
        overwrite: bool,
    ) -> Result<(), PdfWriteError> {
        if overwrite != temp.approval.is_some() {
            return Err(PdfWriteError::Failed(PdfExportFailure::Move));
        }
        let file = temp
            .file
            .as_ref()
            .ok_or(PdfWriteError::Failed(PdfExportFailure::Move))?;
        temp.staging
            .publish(file, target, temp.approval.as_ref())
            .map_err(|error| match error.kind() {
                io::ErrorKind::AlreadyExists if !overwrite => PdfWriteError::AlreadyExists,
                _ => PdfWriteError::Failed(PdfExportFailure::Move),
            })
    }

    fn remove_temp(&self, temp: &PdfTemporaryFile) -> Result<(), PdfExportFailure> {
        temp.staging
            .cleanup()
            .map_err(|_| PdfExportFailure::Cleanup)
    }
}

fn open_target(path: &Path) -> io::Result<(Directory, &std::ffi::OsStr)> {
    let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    Ok((Directory::open(parent)?, name))
}

fn verify_approval(
    directory: &Directory,
    target: &Path,
    approval: &PdfOverwriteApproval,
) -> io::Result<()> {
    let name = target.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    if approval.path.as_os_str() != target.as_os_str()
        || directory.identity()? != approval.directory
        || platform::identity(&directory.open_file(name)?)? != approval.file
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(())
}

pub(super) fn save_pdf(
    writer: &dyn PdfWriter,
    pages: &Pages,
    target: &Path,
    approval: Option<PdfOverwriteApproval>,
    chosen: bool,
    publication: &Publication,
) -> PdfExportResult {
    use PdfExportResult::{Cancelled, Failed, Refused, Saved};

    if publication.cancelled() {
        return Cancelled;
    }
    if target.file_name().is_none() {
        return Refused(PdfExportRefused::InvalidPath);
    }
    let Ok((directory, name)) = open_target(target) else {
        return Failed(if approval.is_some() {
            PdfExportFailure::Move
        } else {
            PdfExportFailure::Write
        });
    };
    if let Some(ref approval) = approval {
        if verify_approval(&directory, target, approval).is_err() {
            return Failed(PdfExportFailure::Move);
        }
    } else {
        match directory.exists(name) {
            Ok(true) => return conflict(chosen),
            Err(_) => return Failed(PdfExportFailure::Write),
            Ok(false) => {}
        }
    }

    let bytes = write_pdf(pages);
    if publication.cancelled() {
        return Cancelled;
    }
    let Ok((staging, file)) = Staging::create(directory) else {
        return Failed(PdfExportFailure::Write);
    };
    let overwrite = approval.is_some();
    let mut temp = PdfTemporaryFile {
        staging,
        file: Some(file),
        approval,
    };
    let result = match writer.write_temp(&mut temp, &bytes) {
        Err(error) => Failed(error),
        Ok(()) if !publication.begin() => Cancelled,
        Ok(()) => match writer.commit_temp(&temp, target, overwrite) {
            Ok(()) => Saved {
                pages: pages.page_count(),
            },
            Err(PdfWriteError::AlreadyExists) => conflict(chosen),
            Err(PdfWriteError::Failed(error)) => Failed(error),
        },
    };
    // A link fallback can publish successfully while leaving the staging
    // entry behind. Retain the anchor and retry cleanup before reporting.
    drop(temp.file.take());
    let cleanup = writer
        .remove_temp(&temp)
        .or_else(|_| writer.remove_temp(&temp));
    if let Err(error) = cleanup {
        return Failed(error);
    }
    if publication.cancelled() {
        Cancelled
    } else {
        result
    }
}

fn conflict(chosen: bool) -> PdfExportResult {
    if chosen {
        PdfExportResult::Failed(PdfExportFailure::Move)
    } else {
        PdfExportResult::Refused(PdfExportRefused::AlreadyExists)
    }
}

fn stage_name() -> String {
    format!(".yard-pdf-{:016x}", RandomState::new().hash_one("export"))
}
