use gpui::{App, Context, Task};
use std::{
    collections::VecDeque,
    future::poll_fn,
    task::{Poll, Waker},
};
use tracing::Instrument;
use yard_shell::{Db, Extension, rusqlite};

pub(super) const MIGRATIONS: &[&str] = &[r#"
    CREATE TABLE "tasks.items" (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        title TEXT NOT NULL,
        done INTEGER NOT NULL DEFAULT 0,
        position INTEGER NOT NULL,
        created TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
    )
"#];

pub(super) struct Item {
    pub id: i64,
    pub title: String,
    pub done: bool,
}

pub(super) enum Change {
    Add(String),
    Toggle(i64),
    Delete(i64),
    ClearDone,
}

impl Change {
    fn apply(self, db: &Db) -> rusqlite::Result<usize> {
        match self {
            Self::Add(title) => db.execute(
                r#"INSERT INTO "tasks.items" (title, position)
                   SELECT ?1, COALESCE(MAX(position), 0) + 1 FROM "tasks.items""#,
                [title],
            ),
            Self::Toggle(id) => db.execute(
                r#"UPDATE "tasks.items" SET done = NOT done WHERE id = ?1"#,
                [id],
            ),
            Self::Delete(id) => db.execute(r#"DELETE FROM "tasks.items" WHERE id = ?1"#, [id]),
            Self::ClearDone => db.execute(r#"DELETE FROM "tasks.items" WHERE done = 1"#, []),
        }
    }

    fn span(&self, list: &TaskList) -> tracing::Span {
        match self {
            Self::Add(_) => tracing::info_span!("pocket-tasks-add"),
            Self::Toggle(id) => {
                let done = list
                    .items
                    .iter()
                    .find(|item| item.id == *id)
                    .map(|item| !item.done);
                tracing::info_span!("pocket-tasks-toggle", done)
            }
            Self::Delete(_) => tracing::info_span!("pocket-tasks-delete"),
            Self::ClearDone => {
                tracing::info_span!("pocket-tasks-clear-done", count = list.done_count())
            }
        }
    }
}

fn read_items(db: &Db) -> rusqlite::Result<Vec<Item>> {
    db.prepare(r#"SELECT id, title, done FROM "tasks.items" ORDER BY position, id"#)?
        .query_map([], |row| {
            Ok(Item {
                id: row.get(0)?,
                title: row.get(1)?,
                done: row.get(2)?,
            })
        })?
        .collect()
}

type OnWrite = Box<dyn FnOnce(bool, &mut App)>;

struct Write {
    change: Change,
    on_write: OnWrite,
}

pub(super) struct TaskList {
    extension: Extension,
    pub items: Vec<Item>,
    pub status: Option<&'static str>,
    pending: bool,
    queue: VecDeque<Write>,
    failures: u64,
    idle_waiters: Vec<Waker>,
}

impl TaskList {
    pub fn new(extension: Extension, cx: &mut Context<Self>) -> Self {
        let span = tracing::info_span!("pocket-tasks-load");
        let task = span.in_scope(|| extension.read_data(cx, read_items));
        cx.spawn(async move |model, cx| {
            let result = async move {
                let result = task.await;
                match &result {
                    Ok(items) => tracing::debug!(count = items.len(), "loaded tasks"),
                    Err(_) => {
                        log::warn!("could not load tasks");
                        tracing::debug!("task load failed");
                    }
                }
                result
            }
            .instrument(span)
            .await;
            let _ = model.update(cx, |model, cx| {
                model.pending = false;
                match result {
                    Ok(items) => model.items = items,
                    Err(_) => model.status = Some("tasks.error.load"),
                }
                model.start_next(cx);
                cx.notify();
            });
        })
        .detach();

        Self {
            extension,
            items: Vec::new(),
            pending: true,
            status: None,
            queue: VecDeque::new(),
            failures: 0,
            idle_waiters: Vec::new(),
        }
    }

    pub fn done_count(&self) -> usize {
        self.items.iter().filter(|item| item.done).count()
    }

    pub fn write(
        &mut self,
        change: Change,
        on_write: impl FnOnce(bool, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.queue.push_back(Write {
            change,
            on_write: Box::new(on_write),
        });
        if !self.pending {
            self.start_next(cx);
        }
    }

    pub fn failures(&self) -> u64 {
        self.failures
    }

    pub fn wait_for_writes(
        &self,
        failures: u64,
        can_close: impl Fn(&App) -> bool + 'static,
        cx: &Context<Self>,
    ) -> Option<Task<bool>> {
        if !self.pending && self.failures == failures {
            return None;
        }
        Some(cx.spawn(async move |model, cx| {
            poll_fn(|poll_cx| {
                model
                    .update(cx, |model, cx| {
                        if model.pending {
                            let waker = poll_cx.waker();
                            if !model
                                .idle_waiters
                                .iter()
                                .any(|waiter| waiter.will_wake(waker))
                            {
                                model.idle_waiters.push(waker.clone());
                            }
                            Poll::Pending
                        } else if model.failures != failures {
                            // A later queued write may have cleared the error while closing.
                            model.status = Some("tasks.error.write");
                            cx.notify();
                            Poll::Ready(false)
                        } else {
                            Poll::Ready(can_close(cx))
                        }
                    })
                    .unwrap_or(Poll::Ready(false))
            })
            .await
        }))
    }

    fn start_next(&mut self, cx: &mut Context<Self>) {
        let Some(Write { change, on_write }) = self.queue.pop_front() else {
            for waiter in self.idle_waiters.drain(..) {
                waiter.wake();
            }
            return;
        };
        let span = change.span(self);
        let task = span.in_scope(|| {
            self.extension.write_data(cx, move |db| {
                let affected = change.apply(db)?;
                // Read the new list in the same transaction, before the write can commit.
                Ok((affected, read_items(db)?))
            })
        });
        self.pending = true;
        cx.spawn(async move |model, cx| {
            let result = async move {
                let result = task.await;
                match &result {
                    Ok((affected, _)) => tracing::debug!(affected, "saved task changes"),
                    Err(_) => {
                        log::warn!("could not save task changes");
                        tracing::warn!("could not save task changes");
                        tracing::debug!("task write failed");
                    }
                }
                result
            }
            .instrument(span)
            .await;
            let _ = model.update(cx, |model, cx| {
                model.pending = false;
                let saved = result.is_ok();
                match result {
                    Ok((_, items)) => {
                        model.items = items;
                        model.status = None;
                    }
                    Err(_) => {
                        model.failures += 1;
                        model.status = Some("tasks.error.write");
                    }
                }
                on_write(saved, cx);
                model.start_next(cx);
                cx.notify();
            });
        })
        .detach();
    }
}
