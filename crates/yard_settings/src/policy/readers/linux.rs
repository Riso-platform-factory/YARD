use super::*;
use std::{
    ffi::CString,
    fs::File,
    io::{self, Read},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::MetadataExt,
    },
    path::PathBuf,
};

pub const MAX_POLICY_FILE_BYTES: usize = 1024 * 1024;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinuxPolicyTarget {
    EtcDir,
    ProductDir,
    PolicyFile,
}
pub struct LinuxPolicySource {
    product: Product,
    root: PathBuf,
    owner_uid: Box<dyn Fn(LinuxPolicyTarget, u32) -> u32>,
}
impl LinuxPolicySource {
    pub fn new(product: Product) -> Self {
        Self::with_root_and_owner_check(product, PathBuf::from("/"), |_, uid| uid)
    }
    pub fn with_root_and_owner_check(
        product: Product,
        root: PathBuf,
        owner_uid: impl Fn(LinuxPolicyTarget, u32) -> u32 + 'static,
    ) -> Self {
        Self {
            product,
            root,
            owner_uid: Box::new(owner_uid),
        }
    }
    fn read_checked(&self) -> io::Result<BTreeMap<String, Value>> {
        let name = self.product.file_name();
        if name.is_empty() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        // The root is injected by tests; every path below it is opened relative
        // to a held directory descriptor to prevent replacement/symlink races.
        // TODO(foreground-blocking): The UI thread opens and reads policy files. Load them on a worker.
        // https://github.com/Riso-platform-factory/YARD/issues/223
        #[allow(
            clippy::disallowed_methods,
            reason = "TODO(foreground-blocking): Linux policy read"
        )]
        let root = File::open(&self.root)?;
        let etc = open_at(&root, "etc", true)?;
        self.validate(&etc, LinuxPolicyTarget::EtcDir, true)?;
        let dir = open_at(&etc, &name, true)?;
        self.validate(&dir, LinuxPolicyTarget::ProductDir, true)?;
        let file = open_at(&dir, "policies.json", false)?;
        self.validate(&file, LinuxPolicyTarget::PolicyFile, false)?;
        if file.metadata()?.len() > MAX_POLICY_FILE_BYTES as u64 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut bytes = Vec::new();
        file.take(MAX_POLICY_FILE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > MAX_POLICY_FILE_BYTES {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let value: Value =
            serde_json::from_slice(&bytes).map_err(|_| io::ErrorKind::InvalidData)?;
        let policies = value
            .as_object()
            .and_then(|v| v.get("policies"))
            .and_then(Value::as_object)
            .ok_or(io::ErrorKind::InvalidData)?;
        Ok(policies
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect())
    }
    fn validate(&self, file: &File, target: LinuxPolicyTarget, directory: bool) -> io::Result<()> {
        let m = file.metadata()?;
        if (self.owner_uid)(target, m.uid()) != 0
            || m.mode() & 0o022 != 0
            || if directory { !m.is_dir() } else { !m.is_file() }
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(())
    }
}
fn open_at(parent: &File, name: &str, directory: bool) -> io::Result<File> {
    let name = CString::new(name).map_err(|_| io::ErrorKind::InvalidInput)?;
    let flags = libc::O_RDONLY
        | libc::O_CLOEXEC
        | libc::O_NOFOLLOW
        | libc::O_NONBLOCK
        | if directory { libc::O_DIRECTORY } else { 0 };
    // SAFETY: parent and the nul-terminated name remain alive for openat.
    let fd = unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), flags) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: openat returned a fresh owned descriptor.
    Ok(unsafe { File::from_raw_fd(fd) })
}
impl PolicySource for LinuxPolicySource {
    fn name(&self) -> &'static str {
        "linux"
    }
    fn read(&self) -> PolicyRead {
        match self.read_checked() {
            Ok(entries) => PolicyRead::Loaded(entries),
            Err(e) if e.kind() == io::ErrorKind::NotFound => PolicyRead::Missing,
            Err(_) => PolicyRead::Unreadable("file"),
        }
    }
}
