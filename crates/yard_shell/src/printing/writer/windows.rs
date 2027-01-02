use std::{
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io,
    os::windows::{
        ffi::{OsStrExt as _, OsStringExt as _},
        fs::{MetadataExt as _, OpenOptionsExt as _},
        io::AsRawHandle as _,
    },
    path::{Path, PathBuf},
};

use windows::Win32::{
    Foundation::{HANDLE, HLOCAL, LocalFree},
    Security::{
        Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW, PSECURITY_DESCRIPTOR,
        SECURITY_ATTRIBUTES,
    },
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, CreateDirectoryW, DELETE, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_WRITE,
        FILE_READ_ATTRIBUTES, FILE_RENAME_INFO, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, FileRenameInfoEx, GetFileInformationByHandle, GetFinalPathNameByHandleW,
        MOVE_FILE_FLAGS, MoveFileExW, SetFileInformationByHandle, VOLUME_NAME_DOS,
    },
};
use windows_core::{PCWSTR, w};

#[derive(PartialEq, Eq)]
pub(super) struct FileIdentity(u32, u32, u32);

pub(super) fn identity(file: &File) -> io::Result<FileIdentity> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // The borrowed file owns the handle throughout the call.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
        .map_err(win_error)?;
    Ok(FileIdentity(
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    ))
}

pub(super) struct Directory {
    #[cfg(any(test, feature = "test-support"))]
    selected: PathBuf,
    file: File,
}

fn open_directory(path: &Path) -> io::Result<File> {
    #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
        .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(file)
}

impl Directory {
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
        let canonical = path.canonicalize()?;
        let file = open_directory(&canonical)?;
        Ok(Self {
            #[cfg(any(test, feature = "test-support"))]
            selected: path.to_owned(),
            file,
        })
    }

    pub(super) fn identity(&self) -> io::Result<FileIdentity> {
        identity(&self.file)
    }

    pub(super) fn open_file(&self, name: &OsStr) -> io::Result<File> {
        open_entry(&final_path(&self.file)?.join(name))
    }

    pub(super) fn exists(&self, name: &OsStr) -> io::Result<bool> {
        exists(&final_path(&self.file)?.join(name))
    }
}

fn open_entry(path: &Path) -> io::Result<File> {
    #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(file)
}

fn exists(path: &Path) -> io::Result<bool> {
    #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

pub(super) struct Staging {
    directory: Directory,
    private: PathBuf,
    lock: std::cell::RefCell<Option<File>>,
    id: FileIdentity,
    #[cfg(any(test, feature = "test-support"))]
    display_path: PathBuf,
    owns_pdf: bool,
}

impl Staging {
    pub(super) fn create(directory: Directory) -> io::Result<(Self, File)> {
        let parent = final_path(&directory.file)?;
        for _ in 0..16 {
            let name = super::stage_name();
            let private = parent.join(&name);
            #[cfg(any(test, feature = "test-support"))]
            let display_path = directory.selected.join(&name).join("export.pdf");
            match create_private_directory(&private) {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                other => other?,
            }
            let lock = match open_directory(&private) {
                Ok(lock) => lock,
                Err(error) => {
                    #[allow(
                        clippy::disallowed_methods,
                        reason = "runs on the background executor"
                    )]
                    // Best-effort rollback after open_directory failed; original error is returned below.
                    fs::remove_dir(&private).ok();
                    return Err(error);
                }
            };
            let path = private.join("export.pdf");
            let id = identity(&lock)?;
            let mut staging = Self {
                directory,
                private,
                lock: Some(lock).into(),
                id,
                #[cfg(any(test, feature = "test-support"))]
                display_path,
                owns_pdf: false,
            };
            #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
            let file = OpenOptions::new()
                .write(true)
                .access_mode((FILE_GENERIC_WRITE | DELETE).0)
                .create_new(true)
                .share_mode((FILE_SHARE_READ | FILE_SHARE_DELETE).0)
                .open(path)?;
            staging.owns_pdf = true;
            return Ok((staging, file));
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn path(&self) -> &Path {
        &self.display_path
    }

    pub(super) fn publish(
        &self,
        file: &File,
        target: &Path,
        approval: Option<&super::PdfOverwriteApproval>,
    ) -> io::Result<()> {
        let name = target.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        let lock = self.lock.borrow();
        let private = final_path(lock.as_ref().ok_or(io::ErrorKind::NotFound)?)?;
        let source = private.join("export.pdf");
        if identity(&open_entry(&source)?)? != identity(file)?
            || Directory::open(&self.directory.selected)?.identity()?
                != self.directory.identity()?
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let from = wide_path(&source)?;
        let to = wide_path(&final_path(&self.directory.file)?.join(name))?;
        if let Some(approval) = approval {
            super::verify_approval(&self.directory, target, approval)?;
            replace_open_file(file, &to)
        } else {
            // Paths stay live during the call. Zero flags preserve an existing target.
            unsafe {
                MoveFileExW(
                    PCWSTR(from.as_ptr()),
                    PCWSTR(to.as_ptr()),
                    MOVE_FILE_FLAGS(0),
                )
            }
            .map_err(win_error)
        }
    }

    pub(super) fn cleanup(&self) -> io::Result<()> {
        let mut lock = self.lock.borrow_mut();
        let parent = if let Some(directory) = lock.as_ref() {
            let path = final_path(directory)?;
            if self.owns_pdf {
                #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
                absent_ok(fs::remove_file(path.join("export.pdf")))?;
            }
            lock.take();
            path
        } else {
            let name = self
                .private
                .file_name()
                .ok_or(io::ErrorKind::InvalidInput)?;
            final_path(&self.directory.file)?.join(name)
        };
        match open_directory(&parent) {
            Ok(directory) if identity(&directory)? == self.id => drop(directory),
            Ok(_) => return Err(io::ErrorKind::InvalidInput.into()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        }
        #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
        absent_ok(fs::remove_dir(parent))
    }
}

fn replace_open_file(file: &File, target: &[u16]) -> io::Result<()> {
    // Approval retains an open handle to the old file to prevent identity reuse.
    // POSIX semantics let that handle survive an atomic replacement:
    // https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ntifs/ns-ntifs-_file_rename_information
    const REPLACE_IF_EXISTS: u32 = 0x1;
    const POSIX_SEMANTICS: u32 = 0x2;
    let name_bytes = std::mem::size_of_val(target);
    let size = std::mem::size_of::<FILE_RENAME_INFO>() + name_bytes;
    let size_u32 = u32::try_from(size).map_err(|_| io::ErrorKind::InvalidInput)?;
    // Allocate whole structures to provide the alignment required by the header,
    // with room for the variable-length, NUL-terminated UTF-16 name.
    let mut buffer =
        vec![FILE_RENAME_INFO::default(); size.div_ceil(std::mem::size_of::<FILE_RENAME_INFO>())];
    buffer[0].Anonymous.Flags = REPLACE_IF_EXISTS | POSIX_SEMANTICS;
    buffer[0].FileNameLength = (name_bytes - std::mem::size_of::<u16>()) as u32;
    // The aligned allocation contains the header and the complete target name;
    // FileNameLength excludes the terminator. The borrowed file owns the handle
    // (opened with DELETE access) throughout the rename.
    unsafe {
        let name = buffer
            .as_mut_ptr()
            .cast::<u8>()
            .add(std::mem::offset_of!(FILE_RENAME_INFO, FileName))
            .cast::<u16>();
        std::ptr::copy_nonoverlapping(target.as_ptr(), name, target.len());
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileRenameInfoEx,
            buffer.as_ptr().cast(),
            size_u32,
        )
    }
    .map_err(win_error)
}

fn final_path(file: &File) -> io::Result<PathBuf> {
    let handle = HANDLE(file.as_raw_handle());
    let mut buffer = vec![0; 512];
    loop {
        // The borrowed file owns the handle and the buffer is writable.
        let length =
            unsafe { GetFinalPathNameByHandleW(handle, &mut buffer, VOLUME_NAME_DOS) } as usize;
        if length == 0 {
            return Err(io::Error::last_os_error());
        }
        if length < buffer.len() {
            return Ok(std::ffi::OsString::from_wide(&buffer[..length]).into());
        }
        buffer.resize(length + 1, 0);
    }
}

fn create_private_directory(path: &Path) -> io::Result<()> {
    let path = wide_path(path)?;
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // A protected DACL grants access only to the directory owner and SYSTEM.
    // The inheritable entries also protect the temporary PDF inside it.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            w!("D:P(A;OICI;FA;;;OW)(A;OICI;FA;;;SY)"),
            1,
            &mut descriptor,
            None,
        )
        .map_err(win_error)?;
        let attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: false.into(),
        };
        let result = CreateDirectoryW(PCWSTR(path.as_ptr()), Some(&attributes));
        let _freed = LocalFree(Some(HLOCAL(descriptor.0)));
        result.map_err(win_error)
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        // Best-effort staging cleanup during Drop; files may already be moved or removed.
        self.cleanup().ok();
    }
}

fn wide_path(path: &Path) -> io::Result<Vec<u16>> {
    let mut path: Vec<u16> = path.as_os_str().encode_wide().collect();
    if path.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    path.push(0);
    Ok(path)
}

fn win_error(error: windows_core::Error) -> io::Error {
    let code = error.code().0 as u32;
    if code & 0xffff_0000 == 0x8007_0000 {
        io::Error::from_raw_os_error((code & 0xffff) as i32)
    } else {
        io::ErrorKind::Other.into()
    }
}

fn absent_ok(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}
