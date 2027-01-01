use crate::Extension;
use futures::{StreamExt, channel::mpsc};
use gpui::{App, AppContext, Global, Task};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use yard_data::Database;

pub use yard_data::{DataError, Db, in_database_request, rusqlite};

struct AppDatabase {
    // Cancel the receiver before the database threads drop their last sender.
    _notice: Task<()>,
    database: Database,
    file: PathBuf,
}

impl Global for AppDatabase {}

static REQUESTED_WITHOUT_FILE: AtomicBool = AtomicBool::new(false);

/// Gives the shell the application's data file. Called once, before any extension's request.
pub fn set_data_file(cx: &mut App, file: PathBuf) {
    if cx.try_global::<AppDatabase>().is_some() || REQUESTED_WITHOUT_FILE.load(Ordering::Relaxed) {
        log::error!("the data file must be set once before any extension data request");
        return;
    }
    let data_dir = file.parent().map(PathBuf::from).unwrap_or_default();
    let (sender, mut receiver) = mpsc::unbounded();
    let database = Database::with_open_failure(file.clone(), move || {
        // Fails only when the notice receiver has gone.
        sender.unbounded_send(()).ok();
    });
    let notice = cx.spawn(async move |cx| {
        if receiver.next().await.is_some() {
            cx.update(|cx| crate::shell::data_file_unusable(cx, data_dir));
        }
    });
    cx.set_global(AppDatabase {
        _notice: notice,
        database: database.clone(),
        file,
    });
    cx.on_app_quit(move |cx| {
        // TODO(data-store-quit-timeout): Dock Quit, logout and shutdown still have only GPUI's 200 ms until native session-end hooks can run the drain.
        // https://github.com/Riso-platform-factory/YARD/issues/17
        if database.is_idle() {
            return Task::ready(());
        }
        let database = database.clone();
        cx.background_spawn(async move { database.flush() })
    })
    .detach();
}

pub(super) fn data_file(cx: &App) -> Option<PathBuf> {
    Some(cx.try_global::<AppDatabase>()?.file.clone())
}

pub(super) fn pending_database(cx: &App) -> Option<Database> {
    let db = &cx.try_global::<AppDatabase>()?.database;
    (!db.is_idle()).then(|| db.clone())
}

fn database(cx: &App) -> Option<&Database> {
    if let Some(app) = cx.try_global::<AppDatabase>() {
        return Some(&app.database);
    }
    if !REQUESTED_WITHOUT_FILE.swap(true, Ordering::Relaxed) {
        log::error!(
            "extension data is unavailable because the application did not set a data file"
        );
    }
    tracing::trace!("extension data request refused because no data file was set");
    None
}

impl Extension {
    pub fn migrate_data(&self, cx: &mut App, steps: &'static [&'static str]) {
        if let Some(database) = database(cx) {
            drop(database.migrate(&self.name, steps));
        }
    }

    pub fn read_data<T: Send + 'static>(
        &self,
        cx: &App,
        f: impl FnOnce(&Db) -> rusqlite::Result<T> + Send + 'static,
    ) -> Task<Result<T, DataError>> {
        let Some(database) = database(cx) else {
            return Task::ready(Err(DataError::Unavailable));
        };
        cx.background_spawn(database.read(&self.name, f))
    }

    pub fn write_data<T: Send + 'static>(
        &self,
        cx: &App,
        f: impl FnOnce(&Db) -> rusqlite::Result<T> + Send + 'static,
    ) -> Task<Result<T, DataError>> {
        let Some(database) = database(cx) else {
            return Task::ready(Err(DataError::Unavailable));
        };
        cx.background_spawn(database.write(&self.name, f))
    }
}
