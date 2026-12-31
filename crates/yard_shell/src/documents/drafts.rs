use crate::{DataError, Db, Extension, data, rusqlite, shell};
use gpui::{App, AppContext as _, Global, Task};
use std::{
    cell::Cell,
    collections::{BTreeMap, btree_map::Entry},
    fmt,
};
use tracing::Instrument as _;

const MAX_BYTES: usize = 16 * 1024 * 1024;
const CREATE_TABLE: &str = r#"
    CREATE TABLE IF NOT EXISTS "yard.unsaved_drafts" (
        extension TEXT NOT NULL,
        key TEXT NOT NULL,
        title TEXT NOT NULL,
        contents BLOB NOT NULL,
        updated_at INTEGER NOT NULL,
        PRIMARY KEY (extension, key)
    )
"#;

type Handler = Box<dyn Fn(Vec<RecoveredDraft>, &mut App)>;

#[derive(Default)]
struct Drafts {
    schema_queued: Cell<bool>,
    recovery_started: bool,
    handlers: BTreeMap<String, Handler>,
}

impl Global for Drafts {}

/// A snapshot from a previous run. Delivery leaves it available across restarts.
pub struct RecoveredDraft {
    extension: String,
    key: String,
    title: String,
    bytes: Vec<u8>,
}

impl fmt::Debug for RecoveredDraft {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecoveredDraft")
            .field("extension", &self.extension)
            .field("bytes", &self.bytes.len())
            .finish_non_exhaustive()
    }
}

impl RecoveredDraft {
    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Removes this key from the extension's drafts.
    pub fn discard(self, cx: &mut App) {
        delete(cx, &self.extension, &self.key);
    }
}

impl Extension {
    /// Register during startup to receive this extension's drafts once, if any.
    pub fn on_recovered_drafts(
        &self,
        cx: &mut App,
        handler: impl Fn(Vec<RecoveredDraft>, &mut App) + 'static,
    ) {
        if !shell::extension_names(cx).contains(&self.name) {
            return;
        }
        let drafts = cx.default_global::<Drafts>();
        if drafts.recovery_started {
            log::error!(
                "extension {} registered a draft handler after startup",
                self.name
            );
            return;
        }
        match drafts.handlers.entry(self.name.clone()) {
            Entry::Vacant(entry) => {
                entry.insert(Box::new(handler));
            }
            Entry::Occupied(_) => {
                log::error!("extension {} already has a draft handler", self.name);
            }
        }
    }
}

fn data_error_reason(err: &DataError) -> &'static str {
    match err {
        DataError::Unavailable => "unavailable",
        DataError::Newer { .. } => "newer",
        DataError::Migration => "migration",
        DataError::Busy => "busy",
        DataError::Panicked => "panicked",
        DataError::Sql(_) => "sql",
    }
}

pub(super) fn prepare(cx: &mut App) {
    cx.default_global::<Drafts>();
    owner(cx);
}

fn owner(cx: &App) -> Extension {
    let owner = Extension::shell();
    if !cx.global::<Drafts>().schema_queued.replace(true) {
        let create = owner.write_data(cx, |db| db.execute_batch(CREATE_TABLE));
        cx.spawn(async move |cx| {
            if let Err(err) = create.await {
                log::warn!(
                    "could not create the document drafts table: {}",
                    data_error_reason(&err)
                );
                cx.update(|cx| cx.global::<Drafts>().schema_queued.set(false));
            }
        })
        .detach();
    }
    owner
}

pub(crate) fn recover_drafts(cx: &mut App) {
    let drafts = cx.default_global::<Drafts>();
    drafts.recovery_started = true;
    for (extension, handler) in std::mem::take(&mut drafts.handlers) {
        let group = tracing::info_span!(
            "document-drafts-recover",
            extension = extension.as_str(),
            count = tracing::field::Empty,
        );
        let Some(file) = data::data_file(cx) else {
            group.record("count", 0_u64);
            continue;
        };
        // Even a first read opens the database on the writer and can create the file.
        let exists = cx.background_spawn(
            async move {
                #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
                file.try_exists()
            }
            .instrument(group.clone()),
        );
        let recovery = group.clone();
        cx.spawn(async move |cx| {
            async move {
                match exists.await {
                    Ok(true) => {}
                    Ok(false) => {
                        recovery.record("count", 0_u64);
                        return;
                    }
                    Err(err) => {
                        log::warn!(
                            "could not check for the document drafts database: {:?}",
                            err.kind()
                        );
                        return;
                    }
                }
                let read = cx.update(|cx| {
                    Extension::shell().read_data(cx, move |db| read_drafts(db, &extension))
                });
                let drafts = match read.await {
                    Ok(drafts) => drafts,
                    Err(err) => {
                        log::warn!(
                            "could not recover document drafts: {}",
                            data_error_reason(&err)
                        );
                        return;
                    }
                };
                recovery.record("count", drafts.len());
                if !drafts.is_empty() {
                    cx.update(|cx| handler(drafts, cx));
                }
            }
            .instrument(group)
            .await;
        })
        .detach();
    }
}

fn read_drafts(db: &Db, extension: &str) -> rusqlite::Result<Vec<RecoveredDraft>> {
    let exists: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'yard.unsaved_drafts')",
        [],
        |row| row.get(0),
    )?;
    if !exists {
        return Ok(Vec::new());
    }
    let mut query = db.prepare(
        r#"SELECT key, title, contents FROM "yard.unsaved_drafts"
           WHERE extension = ?1 ORDER BY updated_at DESC, key"#,
    )?;
    query
        .query_map([extension], |row| {
            Ok(RecoveredDraft {
                extension: extension.to_owned(),
                key: row.get(0)?,
                title: row.get(1)?,
                bytes: row.get(2)?,
            })
        })?
        .collect()
}

pub(super) fn write(
    cx: &App,
    extension: &str,
    key: &str,
    title: &str,
    bytes: Vec<u8>,
) -> Task<bool> {
    let size = bytes.len();
    if size > MAX_BYTES {
        log::warn!("document draft exceeds the size limit ({size} bytes)");
        delete(cx, extension, key);
        return Task::ready(false);
    }
    let values = (
        extension.to_owned(),
        key.to_owned(),
        title.to_owned(),
        bytes,
    );
    // Enqueue during capture so a subsequent clean or discard always follows this write.
    let write = owner(cx).write_data(cx, move |db| {
        db.execute(
            r#"INSERT INTO "yard.unsaved_drafts" (extension, key, title, contents, updated_at)
               VALUES (?1, ?2, ?3, ?4, unixepoch())
               ON CONFLICT (extension, key) DO UPDATE SET
                 title = excluded.title, contents = excluded.contents, updated_at = excluded.updated_at"#,
            values,
        )
    });
    cx.background_spawn(
        async move {
            if let Err(err) = write.await {
                log::warn!(
                    "could not write document draft: {}",
                    data_error_reason(&err)
                );
                return false;
            }
            tracing::debug!("draft written");
            true
        }
        .in_current_span(),
    )
}

pub(super) fn delete(cx: &App, extension: &str, key: &str) {
    let group = tracing::info_span!("document-draft-delete", extension).entered();
    let values = (extension.to_owned(), key.to_owned());
    let delete = owner(cx).write_data(cx, move |db| {
        db.execute(
            r#"DELETE FROM "yard.unsaved_drafts" WHERE extension = ?1 AND key = ?2"#,
            values,
        )
    });
    cx.background_spawn(
        async move {
            match delete.await {
                Ok(count) => tracing::debug!(count, "draft deleted"),
                Err(err) => log::warn!(
                    "could not delete document draft: {}",
                    data_error_reason(&err)
                ),
            }
        }
        .instrument(group.exit()),
    )
    .detach();
}
