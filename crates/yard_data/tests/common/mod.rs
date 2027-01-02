use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};
use yard_data::{DataError, Database};

const REOPEN_TIMEOUT: Duration = Duration::from_secs(30);
const RETRY_INTERVAL: Duration = Duration::from_millis(10);

/// Opens `file` and runs `first` on the new `Database`, retrying only while the
/// answer is `DataError::Busy` (for example, while an earlier `Database` on the
/// same file is still closing its connections). Panics after 30 s.
pub fn reopen<T>(
    file: PathBuf,
    mut first: impl FnMut(&Database) -> Result<T, DataError>,
) -> (Database, Result<T, DataError>) {
    let db = Database::new(file.clone());
    let deadline = Instant::now() + REOPEN_TIMEOUT;
    loop {
        match first(&db) {
            Err(DataError::Busy) if Instant::now() < deadline => {
                thread::sleep(RETRY_INTERVAL);
            }
            Err(DataError::Busy) => {
                panic!(
                    "reopening {} stayed busy for more than {REOPEN_TIMEOUT:?}",
                    file.display()
                );
            }
            result => return (db, result),
        }
    }
}
