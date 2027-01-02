use super::SpellcheckError;
use std::{
    collections::BTreeSet,
    fs::{self, OpenOptions},
    io,
    path::Path,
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
    yard_paths::write_atomic_private(&path, &bytes).map_err(storage)
}

fn storage(_: io::Error) -> SpellcheckError {
    SpellcheckError::Storage
}
