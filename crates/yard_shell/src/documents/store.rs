use super::Documents;
use crate::{DataError, Db, Extension, rusqlite};
use gpui::{App, AppContext, Task};
use std::{
    fmt,
    path::{Path, PathBuf},
};
use tracing::{Instrument as _, Span};

const LIMIT: i64 = 20;
const CREATE_TABLE: &str = r#"
    CREATE TABLE IF NOT EXISTS "yard.recent_documents" (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        extension TEXT NOT NULL,
        path BLOB NOT NULL UNIQUE,
        volume INTEGER
    )
"#;

/// One persisted document, identified independently of its position in the list.
#[derive(Clone)]
pub struct RecentDocument {
    pub id: u64,
    pub extension: String,
    pub path: PathBuf,
}

impl fmt::Debug for RecentDocument {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RecentDocument")
            .field("id", &self.id)
            .field("extension", &self.extension)
            .finish_non_exhaustive()
    }
}

fn database_owner(cx: &App) -> Option<Extension> {
    let documents = cx.try_global::<Documents>()?;
    let owner = Extension::shell();
    // yard_data enqueues immediately and runs requests in order on its own thread.
    if !documents.schema_queued.replace(true) {
        let create = owner.write_data(cx, |db| {
            db.execute_batch(CREATE_TABLE)?;
            let has_volume = db
                .prepare(r#"SELECT * FROM "yard.recent_documents" LIMIT 0"#)?
                .column_names()
                .any(|name| name == "volume");
            if !has_volume {
                db.execute_batch(
                    r#"ALTER TABLE "yard.recent_documents" ADD COLUMN volume INTEGER"#,
                )?;
            }
            Ok(())
        });
        cx.spawn(async move |cx| {
            if create.await.is_err() {
                cx.update(|cx| cx.global::<Documents>().schema_queued.set(false));
            }
        })
        .detach();
    }
    Some(owner)
}

pub(super) fn record(cx: &App, extension: String, path: PathBuf, group: Span) {
    let Some(owner) = database_owner(cx) else {
        return;
    };
    let worker_group = group.clone();
    let write = owner.write_data(cx, move |db| {
        let _entered = worker_group.enter();
        db.execute(
            r#"INSERT OR REPLACE INTO "yard.recent_documents" (extension, path, volume)
                VALUES (?1, ?2, ?3)"#,
            (extension, path_bytes(&path), super::volume(&path)),
        )?;
        db.execute(
            r#"DELETE FROM "yard.recent_documents" WHERE id IN (
                SELECT id FROM "yard.recent_documents" ORDER BY id DESC LIMIT -1 OFFSET ?1
            )"#,
            [LIMIT],
        )?;
        let count: i64 = db.query_row(
            r#"SELECT count(*) FROM "yard.recent_documents""#,
            [],
            |row| row.get(0),
        )?;
        tracing::debug!(count, "recorded");
        Ok(())
    });
    finish_write(cx, write, group);
}

pub(super) fn clear(cx: &App) {
    let group = tracing::info_span!("recent-clear");
    let Some(owner) = database_owner(cx) else {
        return;
    };
    let worker_group = group.clone();
    let write = owner.write_data(cx, move |db| {
        let _entered = worker_group.enter();
        let count = db.execute(r#"DELETE FROM "yard.recent_documents""#, [])?;
        tracing::debug!(count, "cleared");
        Ok(())
    });
    finish_write(cx, write, group);
}

pub(super) fn remove(cx: &App, id: u64) -> Task<Result<(), DataError>> {
    let Ok(id) = i64::try_from(id) else {
        return Task::ready(Err(DataError::Unavailable));
    };
    let Some(owner) = database_owner(cx) else {
        return Task::ready(Err(DataError::Unavailable));
    };
    let write = owner.write_data(cx, move |db| {
        db.execute(r#"DELETE FROM "yard.recent_documents" WHERE id = ?1"#, [id])?;
        Ok(())
    });
    settle_in_test(cx, write)
}

fn finish_write(cx: &App, write: Task<Result<(), DataError>>, group: Span) {
    cx.background_spawn(
        async move {
            if write.await.is_err() {
                log::warn!("could not update recent documents");
                tracing::warn!("recent documents update failed");
            }
        }
        .instrument(group),
    )
    .detach();
}

/// Reads the complete recent list, newest first, including entries hidden from the picker.
pub fn recent_documents(cx: &App) -> Task<Vec<RecentDocument>> {
    let result = read(cx, |db| {
        let mut statement = db.prepare(
            r#"SELECT id, extension, path FROM "yard.recent_documents" ORDER BY id DESC"#,
        )?;
        statement.query_map([], read_row)?.collect()
    });
    cx.background_spawn(async move { result.await.unwrap_or_default() })
}

pub(super) struct StoredRecentDocument {
    pub document: RecentDocument,
    pub volume: Option<i64>,
}

pub(super) fn entry(cx: &App, id: u64) -> Task<Result<Option<StoredRecentDocument>, DataError>> {
    use rusqlite::OptionalExtension as _;
    // SQLite row IDs are signed 64-bit integers.
    let Ok(id) = i64::try_from(id) else {
        return Task::ready(Ok(None));
    };
    read(cx, move |db| {
        db.query_row(
            r#"SELECT id, extension, path, volume FROM "yard.recent_documents" WHERE id = ?1"#,
            [id],
            |row| {
                Ok(StoredRecentDocument {
                    document: read_row(row)?,
                    volume: row.get(3)?,
                })
            },
        )
        .optional()
    })
}

fn read<T: Send + 'static>(
    cx: &App,
    query: impl FnOnce(&Db) -> rusqlite::Result<T> + Send + 'static,
) -> Task<Result<T, DataError>> {
    let Some(owner) = database_owner(cx) else {
        return Task::ready(Err(DataError::Unavailable));
    };
    let request = owner.read_data(cx, query);
    let result = async move {
        let result = request.await;
        if result.is_err() {
            log::warn!("could not read recent documents");
            tracing::warn!("recent documents read failed");
        }
        result
    }
    .instrument(Span::current());
    settle_in_test(cx, cx.background_spawn(result))
}

fn settle_in_test<T: 'static>(cx: &App, request: Task<T>) -> Task<T> {
    if cx.is_test() {
        // SQLite runs on a real worker, so it may still be busy when the
        // deterministic GPUI scheduler runs out of ready tasks.
        #[allow(
            clippy::disallowed_methods,
            reason = "only the test scheduler waits for SQLite"
        )]
        Task::ready(cx.foreground_executor().block_on(request))
    } else {
        request
    }
}

fn read_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RecentDocument> {
    let bytes: Vec<u8> = row.get(2)?;
    let id: i64 = row.get(0)?;
    Ok(RecentDocument {
        id: u64::try_from(id).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(0, id))?,
        extension: row.get(1)?,
        path: path_from_bytes(bytes).ok_or(rusqlite::Error::InvalidQuery)?,
    })
}

#[cfg(unix)]
fn path_bytes(path: &Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt as _;
    path.as_os_str().as_bytes().to_vec()
}

#[cfg(unix)]
fn path_from_bytes(bytes: Vec<u8>) -> Option<PathBuf> {
    use std::{ffi::OsString, os::unix::ffi::OsStringExt as _};
    Some(OsString::from_vec(bytes).into())
}

#[cfg(windows)]
fn path_bytes(path: &Path) -> Vec<u8> {
    use std::os::windows::ffi::OsStrExt as _;
    path.as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect()
}

#[cfg(windows)]
fn path_from_bytes(bytes: Vec<u8>) -> Option<PathBuf> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt as _};
    let (pairs, remainder) = bytes.as_chunks::<2>();
    if !remainder.is_empty() {
        return None;
    }
    let wide: Vec<_> = pairs.iter().copied().map(u16::from_le_bytes).collect();
    Some(OsString::from_wide(&wide).into())
}
