use crate::{
    Extension, Prompt,
    close_guard::{
        WindowCloseReady, install_window_check, is_window_edited, prompt_answer, window_edited,
    },
};
use gpui::{
    AnyWindowHandle, App, AsyncApp, Global, PromptButton, PromptLevel, SharedString, Task, Window,
    WindowId,
};
use std::{
    collections::BTreeMap,
    fmt,
    rc::Rc,
    sync::{Arc, Mutex, Weak},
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

struct Document {
    handle: TrackedDocument,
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
    #[allow(dead_code, reason = "used by the undo stack under review")]
    pub(crate) fn set_revision(&self, cx: &mut App, revision: u64, dirty: bool) {
        self.handle.change(cx, |documents| {
            if let Some(document) = documents.get_mut(&self.handle.id)
                && self.handle.ownership.as_ptr() == Arc::as_ptr(&document.ownership)
            {
                let ownership = document.ownership.lock().unwrap();
                if ownership.stack_owned && ownership.epoch == self.epoch {
                    document.revision = revision;
                    document.dirty = dirty;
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
    /// Marks a new edit and returns its revision.
    pub fn set_dirty(&self, cx: &mut App) -> DocumentRevision {
        let mut revision = DocumentRevision {
            document: self.id,
            epoch: 0,
            revision: 0,
        };
        let mut refused = false;
        self.change(cx, |documents| {
            if let Some(document) = documents.get_mut(&self.id) {
                let ownership = document.ownership.lock().unwrap();
                refused = ownership.stack_owned;
                if !refused {
                    document.revision += 1;
                    document.dirty = true;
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
        self.change(cx, |documents| {
            if let Some(document) = documents.get_mut(&self.id) {
                let ownership = document.ownership.lock().unwrap();
                refused = ownership.stack_owned;
                if !refused && document.revision_at(ownership.epoch) == revision {
                    document.dirty = false;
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
        self.change(cx, |documents| {
            documents.remove(&self.id);
        });
    }

    /// Reports whether the document has a pending edit.
    pub fn is_dirty(&self, cx: &App) -> bool {
        documents_in(self.window.window_id(), cx)
            .and_then(|documents| documents.get(&self.id))
            .is_some_and(|document| document.dirty)
    }

    /// Returns the document's current revision, or zero if it has been removed.
    pub fn revision(&self, cx: &App) -> u64 {
        documents_in(self.window.window_id(), cx)
            .and_then(|documents| documents.get(&self.id))
            .map_or(0, |document| document.revision)
    }

    /// Claims revision updates until the returned writer is dropped.
    #[allow(dead_code, reason = "used by the undo stack under review")]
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

    fn change(&self, cx: &mut App, change: impl FnOnce(&mut BTreeMap<u64, Document>)) {
        let id = self.window.window_id();
        let was_edited = window_edited(id, cx);
        if let Some(documents) = cx.global_mut::<UnsavedDocuments>().windows.get_mut(&id) {
            change(documents);
        }
        if was_edited != window_edited(id, cx) {
            let update = |_: gpui::AnyView, window: &mut Window, cx: &mut App| {
                window.set_window_edited(is_window_edited(window, cx));
            };
            if self.window.update(cx, update).is_err() {
                // A handle may be used inside a callback that already borrows the window.
                let handle = self.window;
                cx.defer(move |cx| {
                    let _ = handle.update(cx, update);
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
            let decision = WindowCloseReady {
                ready: Box::new(move |cx| {
                    documents_in(id, cx).is_none_or(|documents| {
                        documents.iter().all(|(id, document)| {
                            !document.dirty || shown.get(id) == Some(&document.revision_for_close())
                        })
                    })
                }),
                finish: Some(Box::new(move |committed| {
                    let outcome = if committed { "discarded" } else { "kept-open" };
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
