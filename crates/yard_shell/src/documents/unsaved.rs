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
use std::{collections::BTreeMap, fmt, rc::Rc};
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
    revision: u64,
}

/// A handle to a document registered in one window.
#[derive(Clone)]
pub struct TrackedDocument {
    window: AnyWindowHandle,
    id: u64,
}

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
    title: SharedString,
    save: Save,
    revision: u64,
    dirty: bool,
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
        documents
            .windows
            .entry(window.window_id())
            .or_default()
            .insert(
                id,
                Document {
                    title: title.into(),
                    save: Rc::new(save),
                    revision: 0,
                    dirty: false,
                },
            );
        TrackedDocument { window, id }
    }
}

impl TrackedDocument {
    /// Marks a new edit and returns its revision.
    pub fn set_dirty(&self, cx: &mut App) -> DocumentRevision {
        let mut revision = 0;
        self.change(cx, |documents| {
            if let Some(document) = documents.get_mut(&self.id) {
                document.revision += 1;
                document.dirty = true;
                revision = document.revision;
            }
        });
        DocumentRevision {
            document: self.id,
            revision,
        }
    }

    /// Marks the saved revision clean if no newer edit replaced it.
    pub fn set_clean(&self, cx: &mut App, revision: DocumentRevision) {
        self.change(cx, |documents| {
            if revision.document == self.id
                && let Some(document) = documents.get_mut(&self.id)
                && document.revision <= revision.revision
            {
                document.dirty = false;
            }
        });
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
        .map(|(&id, document)| (id, document.revision))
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
    shown: BTreeMap<u64, u64>,
    group: tracing::Span,
    cx: &mut AsyncApp,
) -> Option<WindowCloseReady> {
    let id = window.window_id();
    match prompt_answer(window, &Extension::shell(), prompt, cx).await {
        Some((0, _)) => {
            let mut saved = true;
            for &id in shown.keys() {
                saved &= save_document(TrackedDocument { window, id }, cx).await;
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
                            !document.dirty || shown.get(id) == Some(&document.revision)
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

async fn save_document(handle: TrackedDocument, cx: &mut AsyncApp) -> bool {
    let save = cx.update(|cx| {
        let document = documents_in(handle.window.window_id(), cx)?.get(&handle.id)?;
        document
            .dirty
            .then(|| (document.revision, document.save.clone()))
    });
    let Some((revision, save)) = save else {
        return true;
    };
    let Ok((task, group)) = handle.window.update(cx, |_, window, cx| {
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
                let revision = DocumentRevision {
                    document: handle.id,
                    revision,
                };
                cx.update(|cx| handle.set_clean(cx, revision));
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
