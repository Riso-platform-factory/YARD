use super::drafts;
use crate::{
    Extension, Prompt,
    close_guard::{
        WindowCloseReady, install_window_check, is_window_edited, prompt_answer, window_edited,
    },
    save_queue::{OnQuit, SaveQueue},
};
use gpui::{
    AnyWindowHandle, App, AppContext as _, AsyncApp, BorrowAppContext as _, Entity, Global,
    PromptButton, PromptLevel, SharedString, Task, Window, WindowId,
};
use std::{
    collections::BTreeMap,
    fmt,
    rc::Rc,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tracing::Instrument as _;
use yard_i18n::t;

/// The result of an extension's save task.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SaveResult {
    Saved,
    Cancelled,
    Failed,
}

/// Identifies one edit to a tracked document.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct DocumentRevision {
    document: u64,
    epoch: u64,
    revision: u64,
}

/// A handle to a document registered in one window.
#[derive(Clone)]
pub struct TrackedDocument {
    window: AnyWindowHandle,
    id: u64,
    ownership: Weak<Mutex<DocumentOwnership>>,
}

const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<TrackedDocument>();
};

impl fmt::Debug for TrackedDocument {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("TrackedDocument")
            .field("window", &self.window.window_id())
            .field("id", &self.id)
            .finish()
    }
}

type Save = Rc<dyn Fn(&mut Window, &mut App) -> Task<SaveResult>>;

const DRAFT_DELAY: Duration = Duration::from_millis(500);
const DRAFT_MAX_WAIT: Duration = Duration::from_secs(5);

struct Draft {
    key: SharedString,
    queue: SaveQueue,
    saved: Entity<bool>,
}

struct Document {
    handle: TrackedDocument,
    extension: String,
    draft: Option<Draft>,
    ownership: Arc<Mutex<DocumentOwnership>>,
    title: SharedString,
    save: Save,
    revision: u64,
    dirty: bool,
}

#[derive(Default)]
struct DocumentOwnership {
    epoch: u64,
    stack_owned: bool,
}

impl DocumentOwnership {
    fn advance(&mut self, stack_owned: bool) {
        self.epoch = self
            .epoch
            .checked_add(1)
            .expect("document ownership epoch exhausted");
        self.stack_owned = stack_owned;
    }
}

impl Document {
    fn update_draft(&self, cx: &mut App) {
        if let Some(draft) = &self.draft {
            if *draft.saved.read(cx) {
                draft.saved.write(cx, false);
            }
            if self.dirty {
                draft.queue.changed(cx);
            } else {
                self.delete_draft(cx);
            }
        }
    }

    fn delete_draft(&self, cx: &App) {
        if let Some(draft) = &self.draft {
            draft.queue.cancel();
            drafts::delete(cx, &self.extension, &draft.key);
        }
    }

    fn revision_at(&self, epoch: u64) -> DocumentRevision {
        DocumentRevision {
            document: self.handle.id,
            epoch,
            revision: self.revision,
        }
    }

    fn revision_for_close(&self) -> DocumentRevision {
        self.revision_at(self.ownership.lock().unwrap().epoch)
    }
}

/// Releases the document's claim when its stack binding ends.
pub(crate) struct DocumentClaim {
    handle: TrackedDocument,
    epoch: u64,
}

impl Drop for DocumentClaim {
    fn drop(&mut self) {
        let Some(ownership) = self.handle.ownership.upgrade() else {
            return;
        };
        let mut ownership = ownership.lock().unwrap();
        if ownership.stack_owned && ownership.epoch == self.epoch {
            ownership.advance(false);
        }
    }
}

impl DocumentClaim {
    /// Updates the document only while this claim still owns it.
    pub(crate) fn set_revision(&self, cx: &mut App, revision: u64, dirty: bool) {
        self.handle.change(cx, |documents, cx| {
            if let Some(document) = documents.get_mut(&self.handle.id)
                && self.handle.ownership.as_ptr() == Arc::as_ptr(&document.ownership)
            {
                let ownership = document.ownership.lock().unwrap();
                if ownership.stack_owned
                    && ownership.epoch == self.epoch
                    && (document.revision != revision || document.dirty != dirty)
                {
                    document.revision = revision;
                    document.dirty = dirty;
                    document.update_draft(cx);
                }
            }
        });
    }
}

#[derive(Default)]
struct UnsavedDocuments {
    next_id: u64,
    windows: BTreeMap<WindowId, BTreeMap<u64, Document>>,
}

impl Global for UnsavedDocuments {}

impl Extension {
    /// Registers a clean document and its save callback in this window.
    pub fn track_document(
        &self,
        window: &mut Window,
        cx: &mut App,
        title: impl Into<SharedString>,
        save: impl Fn(&mut Window, &mut App) -> Task<SaveResult> + 'static,
    ) -> TrackedDocument {
        if !cx.has_global::<UnsavedDocuments>() {
            install_window_check(cx, begin_check, has_dirty_documents);
            cx.on_window_closed(|cx, id| {
                cx.global_mut::<UnsavedDocuments>().windows.remove(&id);
            })
            .detach();
            // GPUI clears all windows on app shutdown without calling their close observers.
            cx.on_app_quit(|cx| {
                cx.global_mut::<UnsavedDocuments>().windows.clear();
                std::future::ready(())
            })
            .detach();
        }
        let window = window.window_handle();
        let documents = cx.default_global::<UnsavedDocuments>();
        let id = documents.next_id;
        documents.next_id += 1;
        let ownership = Arc::new(Mutex::new(DocumentOwnership::default()));
        let handle = TrackedDocument {
            window,
            id,
            ownership: Arc::downgrade(&ownership),
        };
        documents
            .windows
            .entry(window.window_id())
            .or_default()
            .insert(
                id,
                Document {
                    handle: handle.clone(),
                    extension: self.name.clone(),
                    draft: None,
                    ownership,
                    title: title.into(),
                    save: Rc::new(save),
                    revision: 0,
                    dirty: false,
                },
            );
        handle
    }
}

impl TrackedDocument {
    /// Keep snapshots under a stable extension-local key. The returned flag
    /// becomes true when the current edit has reached the database.
    pub fn keep_drafts(
        &self,
        cx: &mut App,
        key: impl Into<SharedString>,
        snapshot: impl Fn(&mut App) -> Vec<u8> + 'static,
    ) -> Entity<bool> {
        let saved = cx.new(|_| false);
        let key = key.into();
        self.change(cx, |documents, cx| {
            let Some(document) = documents.get_mut(&self.id) else {
                return;
            };
            drafts::prepare(cx);
            let handle = self.clone();
            let queue = SaveQueue::new(
                cx,
                DRAFT_DELAY,
                Some(DRAFT_MAX_WAIT),
                OnQuit::Pending,
                move |cx, _| {
                    handle.capture_draft(cx, &snapshot);
                    None
                },
            );
            if document.dirty {
                queue.changed(cx);
            }
            document.draft = Some(Draft {
                key,
                queue,
                saved: saved.clone(),
            });
        });
        saved
    }

    fn capture_draft(&self, cx: &mut App, snapshot: &dyn Fn(&mut App) -> Vec<u8>) {
        let Some(document) = self.document(cx) else {
            return;
        };
        let revision = document.revision_for_close();
        let Some(draft) = &document.draft else { return };
        let saved = draft.saved.clone();
        let group = tracing::info_span!(
            "document-draft-write",
            extension = document.extension.as_str(),
            bytes = tracing::field::Empty
        )
        .entered();
        let bytes = snapshot(cx);
        group.record("bytes", bytes.len());
        // The extension may have saved, removed or edited the document during capture.
        let Some((document, draft)) = self.current_draft(cx, revision, &saved) else {
            return;
        };
        let write = drafts::write(cx, &document.extension, &draft.key, &document.title, bytes);
        let group = group.exit();
        let handle = self.clone();
        cx.spawn(async move |cx| {
            async move {
                let outcome = write.await;
                if matches!(outcome, drafts::WriteOutcome::Busy) {
                    // Re-arming the queue immediately would make quit drain the retry too.
                    cx.background_executor()
                        .timer(drafts::BUSY_RETRY_DELAY)
                        .await;
                }
                cx.update(|cx| {
                    let Some((_, draft)) = handle.current_draft(cx, revision, &saved) else {
                        return;
                    };
                    match outcome {
                        drafts::WriteOutcome::Written => saved.write(cx, true),
                        drafts::WriteOutcome::Busy => {
                            tracing::debug!("retrying draft write after the next snapshot");
                            draft.queue.changed(cx);
                        }
                        drafts::WriteOutcome::Failed => {}
                    }
                });
            }
            .instrument(group)
            .await;
        })
        .detach();
    }

    fn current_draft<'a>(
        &self,
        cx: &'a App,
        revision: DocumentRevision,
        saved: &Entity<bool>,
    ) -> Option<(&'a Document, &'a Draft)> {
        let document = self.document(cx)?;
        let draft = document.draft.as_ref()?;
        (document.dirty && document.revision_for_close() == revision && draft.saved == *saved)
            .then_some((document, draft))
    }

    fn document<'a>(&self, cx: &'a App) -> Option<&'a Document> {
        documents_in(self.window.window_id(), cx)?.get(&self.id)
    }

    /// Marks a new edit and returns its revision.
    pub fn set_dirty(&self, cx: &mut App) -> DocumentRevision {
        let mut revision = DocumentRevision {
            document: self.id,
            epoch: 0,
            revision: 0,
        };
        let mut refused = false;
        self.change(cx, |documents, cx| {
            if let Some(document) = documents.get_mut(&self.id) {
                let ownership = document.ownership.lock().unwrap();
                refused = ownership.stack_owned;
                if !refused {
                    document.revision += 1;
                    document.dirty = true;
                    document.update_draft(cx);
                }
                revision = document.revision_at(ownership.epoch);
            }
        });
        if refused {
            tracing::info!(reason = "stack-owned", "document edit refused");
        }
        revision
    }

    /// Marks the document clean if it is still at the saved revision.
    pub fn set_clean(&self, cx: &mut App, revision: DocumentRevision) {
        if self.clean_saved_revision(cx, revision) {
            tracing::info!(reason = "stack-owned", "document clean refused");
        }
    }

    /// Returns whether the document declined the operation because a stack owns it.
    fn clean_saved_revision(&self, cx: &mut App, revision: DocumentRevision) -> bool {
        let mut refused = false;
        self.change(cx, |documents, cx| {
            if let Some(document) = documents.get_mut(&self.id) {
                let ownership = document.ownership.lock().unwrap();
                refused = ownership.stack_owned;
                if !refused && document.revision_at(ownership.epoch) == revision {
                    document.dirty = false;
                    document.update_draft(cx);
                }
            }
        });
        refused
    }

    /// Updates the title shown in the close prompt.
    pub fn set_title(&self, cx: &mut App, title: impl Into<SharedString>) {
        if let Some(document) = cx
            .global_mut::<UnsavedDocuments>()
            .windows
            .get_mut(&self.window.window_id())
            .and_then(|documents| documents.get_mut(&self.id))
        {
            document.title = title.into();
        }
    }

    /// Unregisters the document.
    pub fn remove(&self, cx: &mut App) {
        self.change(cx, |documents, cx| {
            if let Some(document) = documents.remove(&self.id) {
                document.delete_draft(cx);
            }
        });
    }

    /// Reports whether the document has a pending edit.
    pub fn is_dirty(&self, cx: &App) -> bool {
        self.document(cx).is_some_and(|document| document.dirty)
    }

    /// Returns the document's current revision, or zero if it has been removed.
    pub fn revision(&self, cx: &App) -> u64 {
        self.document(cx).map_or(0, |document| document.revision)
    }

    /// Claims revision updates until the returned writer is dropped.
    pub(crate) fn mark_stack_owned(self) -> Option<impl Fn(&mut App, u64, bool)> {
        let ownership = self.ownership.upgrade()?;
        let mut ownership = ownership.lock().unwrap();
        ownership.advance(true);
        let claim = DocumentClaim {
            handle: self,
            epoch: ownership.epoch,
        };
        Some(move |cx: &mut App, revision, dirty| claim.set_revision(cx, revision, dirty))
    }

    fn change(&self, cx: &mut App, change: impl FnOnce(&mut BTreeMap<u64, Document>, &mut App)) {
        let id = self.window.window_id();
        let was_edited = window_edited(id, cx);
        cx.update_global::<UnsavedDocuments, _>(|state, cx| {
            if let Some(documents) = state.windows.get_mut(&id) {
                change(documents, cx);
            }
        });
        if was_edited != window_edited(id, cx) {
            let update = |_: gpui::AnyView, window: &mut Window, cx: &mut App| {
                window.set_window_edited(is_window_edited(window, cx));
            };
            if self.window.update(cx, update).is_err() {
                // A handle may be used inside a callback that already borrows the window.
                let handle = self.window;
                cx.defer(move |cx| {
                    // Fails only when the window has gone.
                    handle.update(cx, update).ok();
                });
            }
        }
    }
}

fn documents_in(id: WindowId, cx: &App) -> Option<&BTreeMap<u64, Document>> {
    cx.try_global::<UnsavedDocuments>()?.windows.get(&id)
}

fn has_dirty_documents(id: WindowId, cx: &App) -> bool {
    documents_in(id, cx).is_some_and(|documents| documents.values().any(|document| document.dirty))
}

fn pause_pending_drafts(
    id: WindowId,
    cx: &App,
) -> Vec<(TrackedDocument, DocumentRevision, Entity<bool>)> {
    let mut pending = Vec::new();
    for document in documents_in(id, cx)
        .into_iter()
        .flat_map(|docs| docs.values())
    {
        if document.dirty
            && let Some(draft) = &document.draft
            && draft.queue.waiting()
        {
            // Drain would otherwise capture the discarded edits before the close commits.
            draft.queue.cancel();
            pending.push((
                document.handle.clone(),
                document.revision_for_close(),
                draft.saved.clone(),
            ));
        }
    }
    pending
}

fn begin_check(window: AnyWindowHandle, cx: &mut App) -> Task<Option<WindowCloseReady>> {
    let id = window.window_id();
    let dirty: Vec<_> = documents_in(id, cx)
        .into_iter()
        .flatten()
        .filter(|(_, document)| document.dirty)
        .collect();
    let prompt = Prompt::with_buttons(
        PromptLevel::Warning,
        t(cx, "yard_shell.documents.close_title"),
        vec![
            PromptButton::new(t(cx, "yard_shell.documents.save_all")),
            PromptButton::new(t(cx, "yard_shell.documents.discard_all")),
            PromptButton::cancel(t(cx, "yard_shell.documents.cancel")),
        ],
    )
    .detail(
        dirty
            .iter()
            .map(|(_, document)| document.title.as_ref())
            .collect::<Vec<_>>()
            .join("\n"),
    );
    let group = tracing::info_span!("document-close-check", documents = dirty.len());
    let shown: BTreeMap<_, _> = dirty
        .into_iter()
        .map(|(&id, document)| (id, document.revision_for_close()))
        .collect();
    cx.spawn(async move |cx| {
        check(window, prompt, shown, group.clone(), cx)
            .instrument(group)
            .await
    })
}

async fn check(
    window: AnyWindowHandle,
    prompt: Prompt,
    shown: BTreeMap<u64, DocumentRevision>,
    group: tracing::Span,
    cx: &mut AsyncApp,
) -> Option<WindowCloseReady> {
    let id = window.window_id();
    match prompt_answer(window, &Extension::shell(), prompt, cx).await {
        Some((0, _)) => {
            let mut saved = true;
            for &id in shown.keys() {
                saved &= save_document(window, id, cx).await;
            }
            let allowed = saved && cx.update(|cx| !has_dirty_documents(id, cx));
            let outcome = if allowed { "saved" } else { "kept-open" };
            tracing::debug!(answer = "save-all", outcome, "finished");
            allowed.then(|| WindowCloseReady {
                ready: Box::new(move |cx| !has_dirty_documents(id, cx)),
                finish: None,
            })
        }
        Some((1, _)) => {
            let pending = cx.update(|cx| pause_pending_drafts(id, cx));
            let app = cx.clone();
            let decision = WindowCloseReady {
                ready: Box::new(move |cx| {
                    documents_in(id, cx).is_none_or(|documents| {
                        documents.iter().all(|(id, document)| {
                            !document.dirty || shown.get(id) == Some(&document.revision_for_close())
                        })
                    })
                }),
                finish: Some(Box::new(move |committed| {
                    let outcome = if let Some(cx) = committed {
                        for document in documents_in(id, cx)
                            .into_iter()
                            .flat_map(|docs| docs.values())
                        {
                            if document.dirty {
                                document.delete_draft(cx);
                            }
                        }
                        "discarded"
                    } else {
                        if !pending.is_empty() {
                            // Dropping a vetoed check can happen inside an App update.
                            app.spawn(async move |cx| {
                                cx.update(|cx| {
                                    for (handle, revision, saved) in pending {
                                        if let Some((_, draft)) =
                                            handle.current_draft(cx, revision, &saved)
                                        {
                                            draft.queue.changed(cx);
                                        }
                                    }
                                });
                            })
                            .detach();
                        }
                        "kept-open"
                    };
                    group.in_scope(|| tracing::debug!(answer = "discard-all", outcome, "finished"));
                })),
            };
            cx.update(|cx| (decision.ready)(cx)).then_some(decision)
        }
        _ => {
            tracing::debug!(answer = "cancel", outcome = "cancelled", "finished");
            None
        }
    }
}

async fn save_document(window: AnyWindowHandle, id: u64, cx: &mut AsyncApp) -> bool {
    let save = cx.update(|cx| {
        let document = documents_in(window.window_id(), cx)?.get(&id)?;
        document.dirty.then(|| {
            let ownership = document.ownership.lock().unwrap();
            (
                document.handle.clone(),
                (!ownership.stack_owned).then(|| document.revision_at(ownership.epoch)),
                document.save.clone(),
            )
        })
    });
    let Some((handle, revision, save)) = save else {
        return true;
    };
    let Ok((task, group)) = window.update(cx, |_, window, cx| {
        let group = tracing::info_span!("document-save");
        let task = group.in_scope(|| save(window, cx));
        (task, group)
    }) else {
        return true;
    };
    async {
        let result = task.await;
        let status = match result {
            SaveResult::Saved => {
                if let Some(revision) = revision {
                    cx.update(|cx| handle.clean_saved_revision(cx, revision));
                }
                "saved"
            }
            SaveResult::Cancelled => "cancelled",
            SaveResult::Failed => {
                log::warn!("document save failed: save-failed");
                "failed"
            }
        };
        tracing::debug!(result = status, "finished");
        result == SaveResult::Saved
    }
    .instrument(group)
    .await
}
