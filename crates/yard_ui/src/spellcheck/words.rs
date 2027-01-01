use super::SpellcheckError;
use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io::{self, Write as _},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

pub(super) type Words = BTreeSet<String>;

pub(super) fn load(dir: &Path, language: &str) -> Result<Words, SpellcheckError> {
    read(&dir.join("spellcheck").join(format!("{language}.json")))
}

fn read(path: &Path) -> Result<Words, SpellcheckError> {
    #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| SpellcheckError::Storage),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Words::new()),
        Err(_) => Err(SpellcheckError::Storage),
    }
}

pub(super) fn learn(dir: &Path, language: &str, word: &str) -> Result<(), SpellcheckError> {
    let dir = dir.join("spellcheck");
    #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
    fs::create_dir_all(&dir).map_err(storage)?;
    let path = dir.join(format!("{language}.json"));
    // Lock a separate, stable file because the word list itself is replaced on write.
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
    let lock = options.open(path.with_extension("lock")).map_err(storage)?;
    lock.lock().map_err(storage)?;
    let mut words = read(&path)?;
    if !words.insert(word.to_owned()) {
        return Ok(());
    }
    let bytes = serde_json::to_vec(&words).map_err(|_| SpellcheckError::Storage)?;
    write_atomic(&path, &bytes).map_err(storage)
}

fn storage(_: io::Error) -> SpellcheckError {
    SpellcheckError::Storage
}

fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let (file, temporary) = loop {
        let index = NEXT.fetch_add(1, Ordering::Relaxed);
        let temporary = path.with_extension(format!("{}.{}.tmp", std::process::id(), index));
        #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
        match options.open(&temporary) {
            Ok(file) => break (file, temporary),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    };
    #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
    let result = write_and_sync(file, bytes).and_then(|()| fs::rename(&temporary, path));
    if result.is_err() {
        #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
        // The caller reports the word-list write failure.
        fs::remove_file(&temporary).ok();
    }
    // The replacement already succeeded. Directory syncing is best-effort
    // because some filesystems do not support it.
    #[cfg(unix)]
    if result.is_ok()
        && let Some(dir) = path.parent()
    {
        #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
        // Some filesystems reject directory sync after the successful rename.
        File::open(dir).and_then(|dir| dir.sync_all()).ok();
    }
    result
}

fn write_and_sync(mut file: File, bytes: &[u8]) -> io::Result<()> {
    file.write_all(bytes)?;
    file.sync_all()
}
