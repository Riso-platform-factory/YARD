use std::{
    fs, io,
    path::{Path, PathBuf},
};

/// The last observed state of a file.
#[derive(Clone, Debug, PartialEq)]
pub enum FileState {
    Missing,
    Bytes(Vec<u8>),
    Unreadable(String),
}

/// Reads a snapshot without changing any check's baseline.
pub fn read_file_state(path: &Path) -> FileState {
    // TODO(foreground-blocking): Startup reads settings and keymaps on the UI thread. Load both on a worker.
    // https://github.com/Riso-platform-factory/YARD/issues/223
    #[allow(
        clippy::disallowed_methods,
        reason = "TODO(foreground-blocking): initial file reads"
    )]
    let state = match fs::read(path) {
        Ok(bytes) => FileState::Bytes(bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => FileState::Missing,
        Err(error) => FileState::Unreadable(error.to_string()),
    };
    tracing::trace!(path = %path.display(), "checked");
    state
}

/// Compares a file's complete bytes with its previous state.
pub struct FileCheck {
    path: PathBuf,
    last: Option<FileState>,
    generation: u64,
}

impl FileCheck {
    /// Creates a check without reading the path.
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            last: None,
            generation: 0,
        }
    }

    /// Capture this before starting a background read.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Discards outstanding reads while keeping the last observed state.
    pub fn invalidate_pending_reads(&mut self) {
        self.generation += 1;
    }

    /// Uses a known file state as the baseline for subsequent checks.
    pub fn set_baseline(&mut self, state: FileState) {
        self.last = Some(state);
        self.invalidate_pending_reads();
    }

    /// Records a change only if the read is still current.
    pub fn commit_if_current(&mut self, generation: u64, state: FileState) -> Option<FileState> {
        if generation != self.generation || self.last.as_ref() == Some(&state) {
            return None;
        }
        self.set_baseline(state.clone());
        Some(state)
    }

    /// Returns the state only on the first check or when it changes.
    pub fn check(&mut self) -> Option<FileState> {
        self.commit_if_current(self.generation(), read_file_state(&self.path))
    }
}

#[cfg(test)]
mod tests;
