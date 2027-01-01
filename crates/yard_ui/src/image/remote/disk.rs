use super::{DEFAULT_FRESHNESS, MAX_BODY_BYTES, STALE_GRACE, Times};
use crate::image::seam::TestHooks;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, FileTimes, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime},
};
use tracing::Instrument;

const MAGIC: &[u8; 8] = b"YARDIMG1";
const HEADER_BYTES: usize = 8 + 3 * 8 + 4 + 32;
const MAX_ENTRIES: usize = 4096;

pub(super) struct Cache {
    directory: PathBuf,
    max_bytes: usize,
    swept: Mutex<bool>,
}

pub(super) struct Entry {
    pub times: Times,
    pub bytes: Vec<u8>,
}

impl Cache {
    pub fn new(directory: PathBuf, max_bytes: usize) -> Self {
        Self {
            directory,
            max_bytes,
            swept: Mutex::new(false),
        }
    }

    pub fn read(&self, key: &str) -> Option<Entry> {
        let mut swept = self.swept.lock().unwrap();
        if !*swept {
            self.sweep(0, None);
            *swept = true;
        }
        let _span = tracing::info_span!("image-cache", operation = "read").entered();
        let entry = read_entry(&self.directory.join(key)).ok();
        tracing::debug!(hit = entry.is_some(), "read disk image cache");
        entry
    }

    pub fn touch(&self, key: &str, now: SystemTime) {
        let _guard = self.swept.lock().unwrap();
        let _span = tracing::info_span!("image-cache", operation = "read").entered();
        let path = self.directory.join(key);
        // Cache timestamps are best effort; the entry remains readable.
        touch_entry(&path, now).ok();
    }

    pub fn remove(&self, key: &str) {
        let _guard = self.swept.lock().unwrap();
        let _span = tracing::info_span!("image-cache", operation = "write").entered();
        #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
        // The file may already be gone; a later cache sweep also removes stale entries.
        fs::remove_file(self.directory.join(key)).ok();
    }

    pub async fn write(&self, key: &str, bytes: &[u8], times: Times, hooks: &TestHooks) {
        if HEADER_BYTES + bytes.len() > self.max_bytes {
            return;
        }
        let span = tracing::info_span!("image-cache", operation = "write");
        async {
            let staged = {
                let _guard = self.swept.lock().unwrap();
                // Reserve space for the staging file while leaving a previous
                // version of this key visible until the rename.
                if !self.sweep(HEADER_BYTES + bytes.len(), Some(key)) {
                    return;
                }
                match stage(&self.directory, bytes, times) {
                    Ok(staged) => staged,
                    Err(_) => {
                        log::warn!("could not stage image cache entry");
                        return;
                    }
                }
            };
            let path = self.directory.join(key);
            hooks.before_cache_publication(&staged.0, &path).await;

            let _guard = self.swept.lock().unwrap();
            #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
            if fs::rename(&staged.0, &path).is_err() {
                log::warn!("could not publish image cache entry");
                return;
            }
            // Cache timestamps are best effort; the entry remains readable.
            touch_entry(&path, times.stored).ok();
            self.sweep(0, Some(key));
        }
        .instrument(span)
        .await;
    }

    fn sweep(&self, incoming: usize, keep: Option<&str>) -> bool {
        let span = tracing::info_span!(
            "image-cache",
            operation = "sweep",
            evicted = tracing::field::Empty
        );
        let _entered = span.enter();
        let limit = self.max_bytes as u64;
        let mut entries = Vec::new();
        let mut reserved = incoming as u64;
        let mut reserved_count = usize::from(incoming > 0);
        #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
        for entry in fs::read_dir(&self.directory)
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if !metadata.is_file() {
                continue;
            }
            if name.starts_with(".pending-") {
                // Abandoned staging files can remain after process termination.
                let abandoned = metadata
                    .modified()
                    .ok()
                    .and_then(|time| time.elapsed().ok())
                    .is_some_and(|age| age > DEFAULT_FRESHNESS);
                if abandoned && fs::remove_file(entry.path()).is_ok() {
                    continue;
                }
            } else if name.len() != 64 || !name.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                continue;
            } else if keep != Some(name) {
                entries.push((
                    entry.path(),
                    metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                    metadata.len(),
                ));
                continue;
            }
            reserved = reserved.saturating_add(metadata.len());
            reserved_count += 1;
        }
        if reserved > limit || reserved_count > MAX_ENTRIES {
            span.record("evicted", 0);
            return false;
        }

        entries.sort_unstable_by_key(|(_, used, _)| *used);
        let mut bytes = entries.iter().map(|(_, _, size)| size).sum::<u64>();
        let mut remaining = entries.len();
        let fits = |bytes, remaining| {
            bytes <= limit - reserved && remaining <= MAX_ENTRIES - reserved_count
        };
        let mut evicted = 0;
        for (path, _, size) in entries {
            if fits(bytes, remaining) {
                break;
            }
            #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
            match fs::remove_file(path) {
                Ok(()) => evicted += 1,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(_) => continue,
            }
            bytes -= size;
            remaining -= 1;
        }
        span.record("evicted", evicted);
        fits(bytes, remaining)
    }
}

fn open_regular(path: &Path) -> io::Result<File> {
    #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
    if !path.symlink_metadata()?.is_file() {
        return Err(invalid());
    }
    #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
    File::open(path)
}

fn touch_entry(path: &Path, time: SystemTime) -> io::Result<()> {
    #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
    if !path.symlink_metadata()?.is_file() {
        return Err(invalid());
    }
    #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
    OpenOptions::new()
        .write(true)
        .open(path)?
        .set_times(FileTimes::new().set_modified(time))
}

fn read_entry(path: &Path) -> io::Result<Entry> {
    let mut file = open_regular(path)?;
    let len = file.metadata()?.len();
    if !(HEADER_BYTES as u64..=(HEADER_BYTES + MAX_BODY_BYTES) as u64).contains(&len) {
        return Err(invalid());
    }
    let mut header = [0; HEADER_BYTES];
    file.read_exact(&mut header)?;
    let [magic, stored, fresh_until, stale_until] =
        std::array::from_fn::<_, 4, _>(|index| header[index * 8..][..8].try_into().unwrap());
    let times = Times {
        stored: decode_time(stored)?,
        fresh_until: decode_time(fresh_until)?,
        stale_until: decode_time(stale_until)?,
    };
    let body_len = u32::from_le_bytes(header[32..36].try_into().unwrap()) as usize;
    if &magic != MAGIC
        || body_len as u64 + HEADER_BYTES as u64 != len
        || times
            .fresh_until
            .duration_since(times.stored)
            .ok()
            .is_none_or(|age| age > DEFAULT_FRESHNESS)
        || times
            .stale_until
            .duration_since(times.fresh_until)
            .ok()
            .is_none_or(|age| age > STALE_GRACE)
    {
        return Err(invalid());
    }
    let mut bytes = Vec::with_capacity(body_len);
    file.take(body_len as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() != body_len || Sha256::digest(&bytes)[..] != header[36..] {
        return Err(invalid());
    }
    Ok(Entry { times, bytes })
}

fn invalid() -> io::Error {
    io::Error::from(io::ErrorKind::InvalidData)
}

fn decode_time(bytes: [u8; 8]) -> io::Result<SystemTime> {
    SystemTime::UNIX_EPOCH
        .checked_add(Duration::from_millis(u64::from_le_bytes(bytes)))
        .ok_or_else(invalid)
}

fn encode_time(time: SystemTime) -> io::Result<[u8; 8]> {
    let millis = time
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_err(|_| invalid())?
        .as_millis();
    Ok(u64::try_from(millis).map_err(|_| invalid())?.to_le_bytes())
}

struct Staged(PathBuf);

impl Drop for Staged {
    fn drop(&mut self) {
        #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
        // The file may already be gone; a later cache sweep also removes stale entries.
        fs::remove_file(&self.0).ok();
    }
}

fn stage(directory: &Path, bytes: &[u8], times: Times) -> io::Result<Staged> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
    fs::create_dir_all(directory)?;
    let (staged, mut file) = loop {
        let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = directory.join(format!(".pending-{}-{sequence}", std::process::id()));
        #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
        match File::create_new(&path) {
            Ok(file) => break (Staged(path), file),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    };
    file.write_all(MAGIC)?;
    for time in [times.stored, times.fresh_until, times.stale_until] {
        file.write_all(&encode_time(time)?)?;
    }
    file.write_all(&(bytes.len() as u32).to_le_bytes())?;
    file.write_all(&Sha256::digest(bytes))?;
    file.write_all(bytes)?;
    drop(file);
    Ok(staged)
}
