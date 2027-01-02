use std::{
    ffi::{CStr, CString, OsStr},
    fs::File,
    io,
    mem::MaybeUninit,
    os::{
        fd::{AsRawFd, FromRawFd, RawFd},
        unix::{ffi::OsStrExt as _, fs::MetadataExt as _},
    },
    path::{Path, PathBuf},
};

#[derive(PartialEq, Eq)]
pub(super) struct FileIdentity(u64, u64);

pub(super) fn identity(file: &File) -> io::Result<FileIdentity> {
    let metadata = file.metadata()?;
    Ok(FileIdentity(metadata.dev(), metadata.ino()))
}

pub(super) struct Directory {
    file: File,
    path: PathBuf,
}

impl Directory {
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        let file = open_at(
            libc::AT_FDCWD,
            &c_path(path.as_os_str())?,
            libc::O_RDONLY | libc::O_DIRECTORY,
            0,
        )?;
        Ok(Self {
            file,
            path: path.to_owned(),
        })
    }

    fn fd(&self) -> RawFd {
        self.file.as_raw_fd()
    }

    pub(super) fn identity(&self) -> io::Result<FileIdentity> {
        identity(&self.file)
    }

    pub(super) fn open_file(&self, name: &OsStr) -> io::Result<File> {
        open_at(
            self.fd(),
            &c_path(name)?,
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK,
            0,
        )
    }

    pub(super) fn exists(&self, name: &OsStr) -> io::Result<bool> {
        match entry_identity(self.fd(), &c_path(name)?) {
            Ok(_) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }
}

pub(super) struct Staging {
    directory: Directory,
    private: File,
    name: CString,
    #[cfg(any(test, feature = "test-support"))]
    path: PathBuf,
    owns_pdf: bool,
}

const PDF_NAME: &CStr = c"export.pdf";

impl Staging {
    pub(super) fn create(directory: Directory) -> io::Result<(Self, File)> {
        for _ in 0..16 {
            let name = super::stage_name();
            #[cfg(any(test, feature = "test-support"))]
            let path = directory.path.join(&name).join("export.pdf");
            let name = CString::new(name).expect("generated name contains no NUL");
            // The directory handle anchors this sibling even if its path moves.
            let created = unsafe { libc::mkdirat(directory.fd(), name.as_ptr(), 0o700) };
            if let Err(error) = syscall(created) {
                if error.kind() == io::ErrorKind::AlreadyExists {
                    continue;
                }
                return Err(error);
            }
            let private = match open_at(
                directory.fd(),
                &name,
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW,
                0,
            ) {
                Ok(private) => private,
                Err(error) => {
                    // Best-effort rollback after open_at failed; original error is returned below.
                    unlink(directory.fd(), &name, libc::AT_REMOVEDIR).ok();
                    return Err(error);
                }
            };
            let metadata = private.metadata()?;
            // The mkdir name is visible in the parent. Check that the
            // descriptor still names a directory controlled by this user.
            if metadata.uid() != unsafe { libc::geteuid() } || metadata.mode() & 0o077 != 0 {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            let mut staging = Self {
                directory,
                private,
                name,
                #[cfg(any(test, feature = "test-support"))]
                path,
                owns_pdf: false,
            };
            let file = open_at(
                staging.private.as_raw_fd(),
                PDF_NAME,
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW,
                0o600,
            )?;
            staging.owns_pdf = true;
            return Ok((staging, file));
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn publish(
        &self,
        file: &File,
        target: &Path,
        approval: Option<&super::PdfOverwriteApproval>,
    ) -> io::Result<()> {
        let source = self.private.as_raw_fd();
        let parent = self.directory.fd();
        let name = c_path(target.file_name().ok_or(io::ErrorKind::InvalidInput)?)?;
        if entry_identity(source, PDF_NAME)? != identity(file)?
            || Directory::open(&self.directory.path)?.identity()? != self.directory.identity()?
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }

        if let Some(approval) = approval {
            super::verify_approval(&self.directory, target, approval)?;
            // The identity check and replacement cannot be combined into a
            // single syscall. The confirmed path and directory are anchored.
            syscall(unsafe { libc::renameat(source, PDF_NAME.as_ptr(), parent, name.as_ptr()) })
        } else {
            move_new(source, PDF_NAME, parent, &name)
        }
    }

    pub(super) fn cleanup(&self) -> io::Result<()> {
        if self.owns_pdf {
            unlink(self.private.as_raw_fd(), PDF_NAME, 0)?;
        }
        match entry_identity(self.directory.fd(), &self.name) {
            Ok(id) if id == identity(&self.private)? => {
                unlink(self.directory.fd(), &self.name, libc::AT_REMOVEDIR)
            }
            Ok(_) => Err(io::ErrorKind::InvalidInput.into()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        // Best-effort staging cleanup during Drop; files may already be moved or removed.
        self.cleanup().ok();
    }
}

fn c_path(path: &OsStr) -> io::Result<CString> {
    CString::new(path.as_bytes()).map_err(Into::into)
}

fn open_at(dir: RawFd, name: &CStr, flags: libc::c_int, mode: libc::c_uint) -> io::Result<File> {
    // The caller owns any directory fd and the live C string for this call.
    let fd = unsafe { libc::openat(dir, name.as_ptr(), flags | libc::O_CLOEXEC, mode) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // A successful open returns one new owned fd.
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn entry_identity(dir: RawFd, name: &CStr) -> io::Result<FileIdentity> {
    let mut stat = MaybeUninit::<libc::stat>::uninit();
    // A successful fstatat initializes stat without following its last component.
    syscall(unsafe {
        libc::fstatat(
            dir,
            name.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    })?;
    let stat = unsafe { stat.assume_init() };
    #[cfg(target_os = "macos")]
    let device = stat.st_dev as u64;
    #[cfg(not(target_os = "macos"))]
    let device = stat.st_dev;
    Ok(FileIdentity(device, stat.st_ino))
}

fn unlink(dir: RawFd, name: &CStr, flags: libc::c_int) -> io::Result<()> {
    // The directory fd and C string stay live during the call.
    match syscall(unsafe { libc::unlinkat(dir, name.as_ptr(), flags) }) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn syscall(result: libc::c_int) -> io::Result<()> {
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(target_os = "macos")]
fn move_new(source: RawFd, from: &CStr, target: RawFd, to: &CStr) -> io::Result<()> {
    // The descriptor-relative form of renamex_np keeps both parents anchored.
    syscall(unsafe {
        libc::renameatx_np(
            source,
            from.as_ptr(),
            target,
            to.as_ptr(),
            libc::RENAME_EXCL,
        )
    })
}

#[cfg(target_os = "linux")]
fn move_new(source: RawFd, from: &CStr, target: RawFd, to: &CStr) -> io::Result<()> {
    // The filesystem may not support renameat2's flags.
    let rename = syscall(unsafe {
        libc::renameat2(
            source,
            from.as_ptr(),
            target,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    });
    match rename {
        Err(error)
            if matches!(
                error.raw_os_error(),
                Some(libc::ENOSYS | libc::ENOTSUP | libc::EINVAL)
            ) =>
        {
            link_new(source, from, target, to)
        }
        result => result,
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn move_new(source: RawFd, from: &CStr, target: RawFd, to: &CStr) -> io::Result<()> {
    link_new(source, from, target, to)
}

#[cfg(not(target_os = "macos"))]
fn link_new(source: RawFd, from: &CStr, target: RawFd, to: &CStr) -> io::Result<()> {
    // linkat atomically refuses an existing entry. Cleanup removes the source
    // name independently after publication and can retry against its anchor.
    syscall(unsafe { libc::linkat(source, from.as_ptr(), target, to.as_ptr(), 0) })
}
