use super::{FileWatchBackend, FileWatchProbe, FileWatchRefusal, RawWatchEvent};
use notify::{
    EventKind, RecommendedWatcher, RecursiveMode, Watcher,
    event::{ModifyKind, RenameMode},
};
use std::{
    ffi::OsStr,
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    sync::Arc,
};

type Sink = dyn Fn(RawWatchEvent) + Send + Sync;

pub(super) struct Backend {
    test: Option<Arc<dyn FileWatchBackend>>,
    native: Option<RecommendedWatcher>,
    emit: Arc<Sink>,
}

impl Backend {
    pub(super) fn new(test: Option<Arc<dyn FileWatchBackend>>, emit: Arc<Sink>) -> Self {
        if let Some(backend) = &test {
            backend.start(emit.clone());
        }
        Self {
            test,
            native: None,
            emit,
        }
    }

    pub(super) fn watch(&mut self, folder: &Path) -> Result<(), FileWatchRefusal> {
        if let Some(backend) = &self.test {
            return backend.watch_folder(folder);
        }
        let watcher = match self.native.as_mut() {
            Some(watcher) => watcher,
            None => {
                let emit = self.emit.clone();
                let watcher = notify::recommended_watcher(move |event| translate(event, &*emit))
                    .map_err(|_| FileWatchRefusal::Unavailable)?;
                self.native.insert(watcher)
            }
        };
        watcher
            .watch(folder, RecursiveMode::NonRecursive)
            .map_err(|_| FileWatchRefusal::Unavailable)
    }

    pub(super) fn unwatch(&mut self, folder: &Path) {
        if let Some(backend) = &self.test {
            backend.unwatch_folder(folder);
        } else if let Some(watcher) = &mut self.native {
            // A backend may have already released a disappeared folder.
            watcher.unwatch(folder).ok();
        }
    }

    pub(super) fn release_native(&mut self) {
        self.native = None;
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(super) enum FolderKey {
    Identity(u64, u128),
    Path(PathBuf),
}

#[derive(Clone, PartialEq)]
pub(super) struct Folder {
    pub(super) key: FolderKey,
    pub(super) path: PathBuf,
    pub(super) case_sensitive: bool,
}

#[derive(PartialEq)]
pub(super) struct Target {
    pub(super) folder: Folder,
    pub(super) file: PathBuf,
}

pub(super) struct Check {
    pub(super) target: Option<Target>,
    pub(super) folder: Folder,
    pub(super) probe: FileWatchProbe,
}

pub(super) fn check(
    test: Option<&dyn FileWatchBackend>,
    path: &Path,
    registered: Option<&FolderKey>,
    polling: bool,
) -> Result<Check, FileWatchProbe> {
    let requested = path.parent().expect("absolute file path has a parent");
    let folder = if let Some(test) = test {
        let path = test.resolve_folder(requested);
        Folder {
            key: FolderKey::Path(path.clone()),
            case_sensitive: registered.is_none() && test.case_sensitive(&path),
            path,
        }
    } else {
        resolve_folder(requested, registered, polling)?
    };
    if registered.is_some_and(|key| *key != folder.key) {
        return Err(FileWatchProbe::FolderMissing);
    }
    let file = folder
        .path
        .join(path.file_name().expect("watch has a file name"));
    let (probe, target) = if let Some(test) = test {
        (test.probe(&file), None)
    } else {
        probe_file(file, polling)
    };
    match probe {
        FileWatchProbe::FolderMissing | FileWatchProbe::Unavailable => Err(probe),
        _ => Ok(Check {
            folder,
            probe,
            target,
        }),
    }
}

fn resolve_folder(
    requested: &Path,
    registered: Option<&FolderKey>,
    polling: bool,
) -> Result<Folder, FileWatchProbe> {
    let resolve = || {
        #[allow(clippy::disallowed_methods, reason = "yard-file-watch-check worker")]
        fs::canonicalize(requested)
            .map_err(|error| missing_or_unavailable(error, FileWatchProbe::FolderMissing))
    };
    // Resolve first so metadata and native registration refer to the same
    // path even when the caller retargets a symlink during registration.
    let canonical = registered.is_none().then(resolve).transpose()?;
    let (metadata, identity) = metadata_with_identity(canonical.as_deref().unwrap_or(requested))
        .map_err(|error| missing_or_unavailable(error, FileWatchProbe::FolderMissing))?;
    if !metadata.is_dir() {
        return Err(FileWatchProbe::FolderMissing);
    }
    // Established watches with an identity only need to stat the caller's parent.
    let path = match canonical {
        Some(path) => path,
        None if identity.is_some() => requested.to_owned(),
        None => resolve()?,
    };
    if !polling && cfg!(target_os = "macos") && path.to_str().is_none() {
        return Err(FileWatchProbe::Unavailable);
    }
    Ok(Folder {
        key: identity.map_or_else(
            || FolderKey::Path(path.clone()),
            |(device, id)| FolderKey::Identity(device, id),
        ),
        case_sensitive: registered.is_none() && case_sensitive(&path),
        path,
    })
}

#[allow(clippy::disallowed_methods, reason = "yard-file-watch-check worker")]
fn probe_file(mut file: PathBuf, polling: bool) -> (FileWatchProbe, Option<Target>) {
    const MAX_HOPS: usize = 8;
    let mut links = Vec::new();
    let probe = loop {
        let metadata = match fs::symlink_metadata(&file) {
            Ok(metadata) => metadata,
            Err(error) => break missing_or_unavailable(error, FileWatchProbe::Missing),
        };
        if !metadata.is_symlink() {
            #[cfg(unix)]
            let identity = unix_identity(&metadata);
            #[cfg(not(unix))]
            let (metadata, identity) = match metadata_with_identity(&file) {
                Ok(info) => info,
                Err(error) => break missing_or_unavailable(error, FileWatchProbe::Missing),
            };
            let len = metadata.len();
            let modified = metadata.modified().ok();
            break match identity {
                Some(identity) => FileWatchProbe::PresentWithIdentity {
                    len,
                    modified,
                    identity,
                },
                None => FileWatchProbe::Present { len, modified },
            };
        }
        if links.len() == MAX_HOPS || links.contains(&file) {
            return (FileWatchProbe::Missing, None);
        }
        let link = match fs::read_link(&file) {
            Ok(link) => link,
            Err(error) => return (missing_or_unavailable(error, FileWatchProbe::Missing), None),
        };
        let target = file.parent().expect("link has a parent").join(link);
        links.push(file);
        file = target;
    };
    let target = if !polling
        && !links.is_empty()
        && let Some(parent) = file.parent()
    {
        // A dangling link may still have a reachable target folder. If the
        // folder is missing too, the safety check will try again.
        resolve_folder(parent, None, false)
            .ok()
            .map(|folder| Target { folder, file })
    } else {
        None
    };
    (probe, target)
}

type Identity = (u64, u128);

#[cfg(unix)]
fn metadata_with_identity(path: &Path) -> io::Result<(fs::Metadata, Option<Identity>)> {
    #[allow(clippy::disallowed_methods, reason = "yard-file-watch-check worker")]
    let metadata = fs::metadata(path)?;
    let identity = unix_identity(&metadata);
    Ok((metadata, identity))
}

#[cfg(unix)]
fn unix_identity(metadata: &fs::Metadata) -> Option<Identity> {
    use std::os::unix::fs::MetadataExt;

    let id = metadata.ino();
    (id != 0).then(|| (metadata.dev(), u128::from(id)))
}

#[cfg(windows)]
fn open_metadata(path: &Path) -> io::Result<fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES};

    #[allow(clippy::disallowed_methods, reason = "yard-file-watch-check worker")]
    fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)
}

#[cfg(windows)]
fn metadata_with_identity(path: &Path) -> io::Result<(fs::Metadata, Option<Identity>)> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, FILE_ID_INFO, FileIdInfo, GetFileInformationByHandle,
            GetFileInformationByHandleEx,
        },
    };
    let file = open_metadata(path)?;
    let metadata = file.metadata()?;
    let handle = HANDLE(file.as_raw_handle());
    let mut info = FILE_ID_INFO::default();
    // SAFETY: The handle remains open and the buffer matches FileIdInfo.
    let identity = unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileIdInfo,
            (&mut info as *mut FILE_ID_INFO).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )
    }
    .ok()
    .map(|()| {
        (
            info.VolumeSerialNumber,
            u128::from_le_bytes(info.FileId.Identifier),
        )
    })
    .or_else(|| {
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: The handle is still open and info is writable.
        unsafe { GetFileInformationByHandle(handle, &mut info) }.ok()?;
        let id = (u128::from(info.nFileIndexHigh) << 32) | u128::from(info.nFileIndexLow);
        Some((u64::from(info.dwVolumeSerialNumber), id))
    })
    .filter(|(_, id)| *id != 0);
    Ok((metadata, identity))
}

#[cfg(not(any(unix, windows)))]
fn metadata_with_identity(path: &Path) -> io::Result<(fs::Metadata, Option<Identity>)> {
    #[allow(clippy::disallowed_methods, reason = "yard-file-watch-check worker")]
    Ok((fs::metadata(path)?, None))
}

#[cfg(target_os = "macos")]
fn case_sensitive(folder: &Path) -> bool {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};

    CString::new(folder.as_os_str().as_bytes()).is_ok_and(|path| {
        // SAFETY: path is NUL-terminated and lives through the call.
        unsafe { libc::pathconf(path.as_ptr(), libc::_PC_CASE_SENSITIVE) != 0 }
    })
}

#[cfg(windows)]
fn case_sensitive(folder: &Path) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            FILE_CASE_SENSITIVE_INFO, FileCaseSensitiveInfo, GetFileInformationByHandleEx,
        },
    };
    let Ok(file) = open_metadata(folder) else {
        return false;
    };
    let mut info = FILE_CASE_SENSITIVE_INFO::default();
    // SAFETY: The handle remains open and the buffer matches FileCaseSensitiveInfo.
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            FileCaseSensitiveInfo,
            (&mut info as *mut FILE_CASE_SENSITIVE_INFO).cast(),
            size_of::<FILE_CASE_SENSITIVE_INFO>() as u32,
        )
    }
    .is_ok()
        && info.Flags & 1 != 0
}

#[cfg(not(any(target_os = "macos", windows)))]
fn case_sensitive(_folder: &Path) -> bool {
    true
}

pub(super) fn same_name(left: &OsStr, right: &OsStr, case_sensitive: bool) -> bool {
    left == right || (!case_sensitive && same_name_ignoring_case(left, right))
}

#[cfg(target_os = "macos")]
fn same_name_ignoring_case(left: &OsStr, right: &OsStr) -> bool {
    use objc2_core_foundation::{CFComparisonResult, CFString, CFStringCompareFlags};
    match (left.to_str(), right.to_str()) {
        (Some(left), Some(right)) => {
            CFString::from_str(left).compare(
                Some(&CFString::from_str(right)),
                CFStringCompareFlags::CompareCaseInsensitive
                    | CFStringCompareFlags::CompareNonliteral,
            ) == CFComparisonResult::CompareEqualTo
        }
        _ => false,
    }
}

#[cfg(windows)]
fn same_name_ignoring_case(left: &OsStr, right: &OsStr) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};

    let left: Vec<_> = left.encode_wide().collect();
    let right: Vec<_> = right.encode_wide().collect();
    // SAFETY: Both slices remain valid through the call.
    unsafe { CompareStringOrdinal(&left, &right, true) == CSTR_EQUAL }
}

#[cfg(not(any(target_os = "macos", windows)))]
fn same_name_ignoring_case(left: &OsStr, right: &OsStr) -> bool {
    left.eq_ignore_ascii_case(right)
}

fn missing_or_unavailable(error: io::Error, missing: FileWatchProbe) -> FileWatchProbe {
    // ErrorKind::FilesystemLoop is unstable.
    #[cfg(unix)]
    if error.raw_os_error() == Some(libc::ELOOP) {
        return missing;
    }
    #[cfg(windows)]
    if error.raw_os_error()
        == Some(windows::Win32::Foundation::ERROR_CANT_RESOLVE_FILENAME.0 as i32)
    {
        return missing;
    }
    match error.kind() {
        ErrorKind::NotFound | ErrorKind::NotADirectory => missing,
        _ => FileWatchProbe::Unavailable,
    }
}

fn translate(event: notify::Result<notify::Event>, emit: &(dyn Fn(RawWatchEvent) + Send + Sync)) {
    let event = match event {
        Ok(event) => event,
        Err(error) => {
            emit(RawWatchEvent::BackendFailed { paths: error.paths });
            return;
        }
    };
    if event.need_rescan() {
        // The backend flags loss, but some backends cannot identify its scope.
        if event.paths.is_empty() || cfg!(target_os = "macos") {
            emit(RawWatchEvent::Rescan { folder: None });
        } else {
            for path in event.paths {
                emit(RawWatchEvent::Rescan { folder: Some(path) });
            }
        }
        return;
    }
    if let (EventKind::Modify(ModifyKind::Name(RenameMode::Both)), [from, to]) =
        (event.kind, event.paths.as_slice())
    {
        emit(RawWatchEvent::Renamed {
            from: from.clone(),
            to: to.clone(),
        });
        return;
    }
    for path in event.paths {
        let raw = match event.kind {
            EventKind::Modify(ModifyKind::Name(RenameMode::From)) => {
                RawWatchEvent::RenamedFrom(path)
            }
            EventKind::Modify(ModifyKind::Name(RenameMode::To)) => RawWatchEvent::RenamedTo(path),
            EventKind::Modify(ModifyKind::Name(_)) => RawWatchEvent::RenamedAny(path),
            EventKind::Create(_) | EventKind::Modify(_) => RawWatchEvent::Changed(path),
            EventKind::Remove(_) => RawWatchEvent::Removed(path),
            EventKind::Any | EventKind::Other => {
                emit(RawWatchEvent::Rescan { folder: Some(path) });
                continue;
            }
            EventKind::Access(_) => continue,
        };
        emit(raw);
    }
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub fn file_watch_translate_native_for_tests(
    event: notify::Result<notify::Event>,
) -> Vec<RawWatchEvent> {
    let events = std::sync::Mutex::new(Vec::new());
    translate(event, &|event| events.lock().unwrap().push(event));
    events.into_inner().unwrap()
}
