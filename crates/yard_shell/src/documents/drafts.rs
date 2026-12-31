use crate::{DataError, Db, Extension, data, rusqlite, shell};
use gpui::{App, AppContext as _, Global, Task};
use std::{
    cell::RefCell,
    collections::{BTreeMap, btree_map::Entry},
    fmt,
    rc::Rc,
    time::Duration,
};
use tracing::Instrument as _;

const MAX_BYTES: usize = 16 * 1024 * 1024;
pub(super) const BUSY_RETRY_DELAY: Duration = Duration::from_secs(1);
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
type DraftKey = (String, String);

#[derive(Default)]
enum Schema {
    #[default]
    Missing,
    Queued,
    Ready,
}

#[derive(Default)]
struct Drafts {
    schema: Schema,
    // Only pending deletes have a token. Keep the key afterwards because a
    // recovery read may still hold the old row.
    touched: RefCell<BTreeMap<DraftKey, Option<Rc<()>>>>,
    recovery_started: bool,
    handlers: BTreeMap<String, Handler>,
}

impl Global for Drafts {}

/// A snapshot from a previous run. Delivery leaves it available across restarts.
pub struct RecoveredDraft {
    id: DraftKey,
    title: String,
    bytes: Vec<u8>,
}

impl fmt::Debug for RecoveredDraft {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecoveredDraft")
            .field("extension", &self.id.0)
            .field("bytes", &self.bytes.len())
            .finish_non_exhaustive()
    }
}

impl RecoveredDraft {
    pub fn key(&self) -> &str {
        &self.id.1
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Removes this key from the extension's drafts.
    pub fn discard(self, cx: &mut App) {
        delete(cx, &self.id.0, &self.id.1);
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
    let drafts = cx.default_global::<Drafts>();
    if !matches!(drafts.schema, Schema::Missing) {
        return;
    }
    drafts.schema = Schema::Queued;
    let group = tracing::info_span!("document-drafts-prepare").entered();
    let create = Extension::shell().write_data(cx, |db| db.execute_batch(CREATE_TABLE));
    let group = group.exit();
    cx.spawn(async move |cx| {
        async move {
            let schema = if let Err(err) = create.await {
                log::warn!(
                    "could not create the document drafts table: {}",
                    data_error_reason(&err)
                );
                if matches!(err, DataError::Busy) {
                    tracing::debug!("retrying table creation on the next draft change");
                }
                Schema::Missing
            } else {
                Schema::Ready
            };
            cx.update(|cx| {
                let drafts = cx.global_mut::<Drafts>();
                if matches!(drafts.schema, Schema::Queued) {
                    drafts.schema = schema;
                }
            });
        }
        .instrument(group)
        .await;
    })
    .detach();
}

fn change_draft(
    cx: &App,
    sql: &'static str,
    values: impl rusqlite::Params + Send + 'static,
) -> Task<Result<usize, DataError>> {
    let creating = !matches!(cx.global::<Drafts>().schema, Schema::Ready);
    let change = Extension::shell().write_data(cx, move |db| {
        // A queued CREATE can time out and the lock lift before this transaction starts.
        if creating {
            db.execute_batch(CREATE_TABLE)?;
        }
        db.execute(sql, values)
    });
    if !creating {
        return change;
    }
    cx.spawn(async move |cx| {
        let count = change.await?;
        cx.update(|cx| cx.global_mut::<Drafts>().schema = Schema::Ready);
        Ok(count)
    })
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
                let mut drafts = loop {
                    let extension = extension.clone();
                    let read = cx.update(|cx| {
                        Extension::shell().read_data(cx, move |db| read_drafts(db, &extension))
                    });
                    match read.await {
                        Ok(drafts) => break drafts,
                        Err(err) => {
                            log::warn!(
                                "could not recover document drafts: {}",
                                data_error_reason(&err)
                            );
                            if !matches!(err, DataError::Busy) {
                                return;
                            }
                            tracing::debug!("retrying draft recovery after delay");
                            cx.background_executor().timer(BUSY_RETRY_DELAY).await;
                        }
                    }
                };
                cx.update(|cx| {
                    {
                        let touched = cx.global::<Drafts>().touched.borrow();
                        drafts.retain(|draft| !touched.contains_key(&draft.id));
                    }
                    recovery.record("count", drafts.len());
                    if !drafts.is_empty() {
                        handler(drafts, cx);
                    }
                });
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
                id: (extension.to_owned(), row.get(0)?),
                title: row.get(1)?,
                bytes: row.get(2)?,
            })
        })?
        .collect()
}

pub(super) enum WriteOutcome {
    Written,
    Busy,
    Failed,
}

pub(super) fn write(
    cx: &App,
    extension: &str,
    key: &str,
    title: &str,
    bytes: Vec<u8>,
) -> Task<WriteOutcome> {
    let size = bytes.len();
    if size > MAX_BYTES {
        log::warn!("document draft exceeds the size limit ({size} bytes)");
        delete(cx, extension, key);
        return Task::ready(WriteOutcome::Failed);
    }
    let key = (extension.to_owned(), key.to_owned());
    cx.global::<Drafts>()
        .touched
        .borrow_mut()
        .insert(key.clone(), None);
    let values = (key.0, key.1, title.to_owned(), bytes);
    // Enqueue during capture so a subsequent clean or discard always follows this write.
    let write = change_draft(
        cx,
        r#"INSERT INTO "yard.unsaved_drafts" (extension, key, title, contents, updated_at)
               VALUES (?1, ?2, ?3, ?4, unixepoch())
               ON CONFLICT (extension, key) DO UPDATE SET
                 title = excluded.title, contents = excluded.contents, updated_at = excluded.updated_at"#,
        values,
    );
    cx.background_spawn(
        async move {
            if let Err(err) = write.await {
                log::warn!(
                    "could not write document draft: {}",
                    data_error_reason(&err)
                );
                return match err {
                    DataError::Busy => WriteOutcome::Busy,
                    _ => WriteOutcome::Failed,
                };
            }
            tracing::debug!("draft written");
            WriteOutcome::Written
        }
        .in_current_span(),
    )
}

pub(super) fn delete(cx: &App, extension: &str, key: &str) {
    let key = (extension.to_owned(), key.to_owned());
    let pending = {
        let mut touched = cx.global::<Drafts>().touched.borrow_mut();
        let delete = touched.entry(key.clone()).or_default();
        if delete.is_some() {
            return;
        }
        // A write cancels this request even if another delete follows for the same key.
        Rc::downgrade(delete.insert(Rc::new(())))
    };
    let group = tracing::info_span!("document-draft-delete", extension).entered();
    let mut delete = queue_delete(cx, &key);
    let group = group.exit();
    cx.spawn(async move |cx| {
        async move {
            loop {
                let err = match delete.await {
                    Ok(count) => {
                        tracing::debug!(count, "draft deleted");
                        break;
                    }
                    Err(err) => err,
                };
                log::warn!(
                    "could not delete document draft: {}",
                    data_error_reason(&err)
                );
                if !matches!(err, DataError::Busy) {
                    break;
                }
                cx.background_executor().timer(BUSY_RETRY_DELAY).await;
                if pending.upgrade().is_none() {
                    return;
                }
                tracing::debug!("retrying draft delete");
                delete = cx.update(|cx| queue_delete(cx, &key));
            }
            if pending.upgrade().is_some() {
                cx.update(|cx| {
                    cx.global::<Drafts>().touched.borrow_mut().insert(key, None);
                });
            }
        }
        .instrument(group)
        .await;
    })
    .detach();
}

fn queue_delete(cx: &App, key: &DraftKey) -> Task<Result<usize, DataError>> {
    change_draft(
        cx,
        r#"DELETE FROM "yard.unsaved_drafts" WHERE extension = ?1 AND key = ?2"#,
        key.clone(),
    )
}
