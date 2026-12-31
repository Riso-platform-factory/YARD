#![allow(clippy::disallowed_methods, reason = "tour fixtures")]

//! Exercises the dev document APIs with fixtures in YARD_HOME.
#![cfg(feature = "dev")]

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, Focusable as _, Global,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Window, div,
};
use std::{
    cell::{Cell, RefCell},
    fs::{self, OpenOptions},
    io::{self, Write as _},
    path::{Path, PathBuf},
    rc::Rc,
};
use tracing::Instrument as _;
use yard_shell::{
    Extension, FileWatchEvent, FileWatchSubscription, RecoveredDraft, SaveResult, open_files,
    recent_documents,
};
use yard_ui::{
    ActionRow, Button, Card, CardScroll, Headline, HeadlineSize, SectionHeader, Space, StatusLine,
    TextArea, TextField, TextInputEvent, v_flex,
};

const VARIABLE: &str = "DOCUMENTS_TOUR";
const NEED_HOME: &str = "Set YARD_HOME to a temporary directory.";
const DATA_EXTENSION: &str = "ext-documents_tour";
const SAMPLES: &str = "document-samples";
const WATCH_SAMPLES: &str = "document-watch-samples";
const DRAFT_NOTE: &str = "draft.note";

struct Peer(Extension);
impl Global for Peer {}

pub fn peer(cx: &mut App, extension: &Extension) {
    cx.set_global(Peer(extension.clone()));
}

pub fn init(cx: &mut App, extension: &Extension) {
    let owner = extension.clone();
    let recovered = cx.new(|_| None);
    let incoming = recovered.clone();
    extension.on_recovered_drafts(cx, move |drafts, cx| {
        incoming.write(
            cx,
            drafts.into_iter().find(|draft| draft.key() == DRAFT_NOTE),
        );
    });
    let routes = Rc::new(RefCell::new(Vec::new()));
    let installed = Rc::new(Cell::new(false));
    crate::tour_page::register_with(
        cx,
        extension,
        "documents_tour",
        "Documents",
        "DOCUMENTS_TOUR",
        &["recent", "unsaved", "drafts", "watch", "data"],
        move |_selected_case, _window, cx| {
            let extension = &owner;

            let value = std::ffi::OsString::from(_selected_case);
            let _group = tracing::info_span!("documents-tour-init").entered();
            let home = std::env::var_os("YARD_HOME")
                .filter(|path| !path.is_empty())
                .and_then(|path| std::path::absolute(path).ok());
            let case = match value.to_str() {
                Some("recent") => Case::Recent(Recent::new(
                    extension,
                    home.as_deref(),
                    &routes,
                    &installed,
                    cx,
                )),
                Some("unsaved") => Case::Unsaved,
                Some("drafts") => Case::Drafts(recovered.clone()),
                Some("watch") => Case::Watch,
                Some("data") => Case::Data,
                _ => {
                    log::warn!("Unknown {VARIABLE} case");
                    return None;
                }
            };
            let owner = extension.clone();
            let (view, card): (gpui::AnyView, _) = {
                let card = cx.new(|cx| Tour::new(&case, owner.clone(), home.clone(), _window, cx));
                let view = cx
                    .new(|_| CardScroll::new(card.clone()).with_title(|_| "Documents".into()))
                    .into();
                (view, card)
            };

            tracing::debug!("placed the documents tour card");
            Some(crate::tour_page::Content::holding_window(
                view,
                card,
                |tour, cx| tour.stop(cx),
                |tour, window, cx| tour.resume(window, cx),
            ))
        },
    );
}

enum Case {
    Recent(Entity<Recent>),
    Unsaved,
    Drafts(Entity<Option<RecoveredDraft>>),
    Watch,
    Data,
}

struct Recent {
    path: Option<PathBuf>,
    status: String,
    active: bool,
    samples: Option<PathBuf>,
    task: Option<gpui::Task<()>>,
}

const RECENT_NOTES: [(&str, &str, &str); 3] = [
    ("morning", "notes.note", "Morning notes"),
    ("afternoon", "notes.note", "Afternoon notes"),
    ("scratchpad", "scratch.note", "Temporary notes"),
];

impl Recent {
    fn new(
        extension: &Extension,
        home: Option<&Path>,
        routes: &Rc<RefCell<Vec<gpui::WeakEntity<Recent>>>>,
        installed: &Cell<bool>,
        cx: &mut App,
    ) -> Entity<Self> {
        let recent = cx.new(|_| Self {
            path: None,
            status: home.map_or(NEED_HOME, |_| "No note opened yet").into(),
            active: true,
            samples: home.map(|home| home.join(SAMPLES)),
            task: None,
        });
        routes.borrow_mut().retain(|view| view.upgrade().is_some());
        routes.borrow_mut().push(recent.downgrade());
        if !installed.replace(true) {
            let routes = routes.clone();
            extension.on_open_files(cx, &["note"], move |paths, cx| {
                for view in routes.borrow().iter().filter_map(|view| view.upgrade()) {
                    if !view.read(cx).active {
                        continue;
                    }
                    let Some(samples) = view.read(cx).samples.clone() else {
                        continue;
                    };
                    for path in paths {
                        let Some((folder, _, _)) = RECENT_NOTES
                            .iter()
                            .find(|(folder, name, _)| samples.join(folder).join(name) == *path)
                        else {
                            continue;
                        };
                        let _group = tracing::info_span!("documents-tour-open-note").entered();
                        let result = existing_directory(&samples)
                            .and_then(|()| existing_directory(&samples.join(folder)))
                            .and_then(|()| read_fixture(path));
                        view.update(cx, |recent, cx| {
                            match result {
                                Ok(text) => {
                                    recent.path = Some(path.clone());
                                    recent.status = text;
                                    tracing::debug!("opened note");
                                }
                                Err(_) => {
                                    recent.path = None;
                                    recent.status = "Could not read the note".into();
                                    log::warn!("Could not read the tour note");
                                }
                            }
                            cx.notify();
                        });
                    }
                }
            });
        }
        recent
    }

    fn open(
        recent: &Entity<Self>,
        home: &Path,
        index: usize,
        owner: &Extension,
        cx: &mut App,
    ) -> io::Result<()> {
        let (folder, name, text) = RECENT_NOTES[index];
        let samples = home.join(SAMPLES);
        ensure_directory(&samples)?;
        let folder = samples.join(folder);
        ensure_directory(&folder)?;
        let path = folder.join(name);
        create_fixture(&path, text)?;
        open_files(cx, vec![path.clone()]);
        if recent.read(cx).path.as_ref() != Some(&path) {
            return Ok(());
        }
        owner.record_recent_document(cx, path.clone());
        if index == 2 {
            // The recent store reads the volume from the file when the write runs.
            // Keep the note there until the subsequent queued read sees the record.
            let recorded = recent_documents(cx);
            let recent = recent.downgrade();
            let closing = recent.clone();
            let group = tracing::Span::current();
            let task = cx.spawn(async move |cx| {
                async {
                    let recorded = recorded.await;
                    if !recent
                        .read_with(cx, |recent, _| recent.active)
                        .unwrap_or(false)
                    {
                        return;
                    }
                    let result = if recorded.iter().any(|entry| entry.path == path) {
                        existing_directory(&samples)
                            .and_then(|()| existing_directory(&folder))
                            .and_then(|()| fs::remove_file(&path))
                    } else {
                        Err(io::Error::other("recent record missing"))
                    };
                    let _ = recent.update(cx, |recent, cx| {
                        if result.is_err() {
                            log::warn!("Could not finish the missing-note fixture");
                        }
                        if recent.path.as_ref() == Some(&path) {
                            recent.status = if result.is_ok() {
                                "Opened and deleted the temporary note"
                            } else {
                                "Could not finish the missing-note fixture"
                            }
                            .into();
                            cx.notify();
                        }
                    });
                }
                .instrument(group)
                .await
            });
            let _ = closing.update(cx, |recent, _| recent.task = Some(task));
        }
        Ok(())
    }
}

struct Note {
    editor: Entity<TextArea>,
    _edits: Option<gpui::Subscription>,
    tracked: Option<yard_shell::TrackedDocument>,
    owner: Extension,
    title: &'static str,
    path: Option<PathBuf>,
    dirty: bool,
}

impl Note {
    fn stop(&mut self, cx: &mut App) {
        self._edits = None;
        if let Some(tracked) = self.tracked.take() {
            self.dirty = tracked.is_dirty(cx);
            tracked.remove(cx);
        }
    }

    fn resume(&mut self, fail: &Rc<Cell<bool>>, window: &mut Window, cx: &mut App) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let saved_text = Rc::new(Cell::new(Some(self.editor.read(cx).text().to_owned())));
        let input = self.editor.downgrade();
        let fail = fail.clone();
        let tracked = self
            .owner
            .track_document(window, cx, self.title, move |_, cx| {
                let Some(input) = input.upgrade() else {
                    return gpui::Task::ready(SaveResult::Cancelled);
                };
                let text = input.read(cx).text().to_owned();
                let path = path.clone();
                let fail = fail.replace(false);
                cx.background_spawn(async move {
                    let result = if fail {
                        OpenOptions::new()
                            .write(true)
                            .open(path.parent().unwrap())
                            .and_then(|mut file| file.write_all(text.as_bytes()))
                    } else {
                        existing_directory(path.parent().unwrap())
                            .and_then(|()| write_fixture(&path, &text))
                    };
                    match result {
                        Ok(()) => SaveResult::Saved,
                        Err(_) => SaveResult::Failed,
                    }
                })
            });
        if self.dirty {
            tracked.set_dirty(cx);
        }
        self.tracked = Some(tracked.clone());
        self._edits = Some(cx.subscribe(
            &self.editor,
            move |editor, event: &TextInputEvent, cx| {
                if *event == TextInputEvent::Changed
                    && saved_text.take().as_deref() != Some(editor.read(cx).text())
                {
                    tracked.set_dirty(cx);
                }
            },
        ));
    }
}

struct DraftNote {
    note: Note,
    recovered: Entity<Option<RecoveredDraft>>,
    saved: Option<Entity<bool>>,
}

impl DraftNote {
    fn new(
        home: Option<&Path>,
        owner: &Extension,
        recovered: Entity<Option<RecoveredDraft>>,
        window: &mut Window,
        cx: &mut Context<Tour>,
    ) -> Self {
        let title = "Draft note";
        let editor = cx.new(|cx| {
            TextArea::new(window, cx)
                .label(title)
                .rows(3)
                .read_only(true)
        });
        let note = Note {
            editor,
            _edits: None,
            tracked: None,
            owner: owner.clone(),
            title,
            path: None,
            dirty: false,
        };
        if let Some(home) = home {
            let samples = home.join(SAMPLES);
            let load = cx.background_spawn(
                async move {
                    let path = samples.join(DRAFT_NOTE);
                    ensure_directory(&samples)?;
                    create_fixture(&path, "New note")?;
                    read_fixture(&path).map(|text| (path, text))
                }
                .in_current_span(),
            );
            let group = tracing::Span::current();
            cx.spawn_in(window, async move |tour, cx| {
                let result = load.await;
                let _entered = group.enter();
                // The card or window may have closed while the note was loading.
                tour.update_in(cx, |tour, window, cx| {
                    let Contents::Drafts(draft) = &mut tour.contents else {
                        return;
                    };
                    if let Ok((path, text)) = result {
                        draft.open(path, text, window, cx);
                        tour.status = "Edit the note to save a draft.".into();
                    } else {
                        log::warn!("Could not open the draft tour note");
                        tour.status = "Could not open the note.".into();
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        cx.observe(&recovered, |tour, recovered, cx| {
            if let Contents::Drafts(draft) = &tour.contents {
                let read_only = draft.note.path.is_none() || recovered.read(cx).is_some();
                draft
                    .note
                    .editor
                    .update(cx, |editor, cx| editor.set_read_only(read_only, cx));
                cx.notify();
            }
        })
        .detach();
        cx.on_release(|tour, cx| {
            if let Contents::Drafts(draft) = &mut tour.contents {
                draft.note.stop(cx);
            }
        })
        .detach();
        Self {
            note,
            recovered,
            saved: None,
        }
    }

    fn open(&mut self, path: PathBuf, text: String, window: &mut Window, cx: &mut Context<Tour>) {
        self.note.path = Some(path);
        self.note.editor.update(cx, |editor, cx| {
            editor.set_text(&text, cx);
            editor.set_read_only(self.recovered.read(cx).is_some(), cx);
        });
        // Closing an untouched card must not remove a draft awaiting a decision.
        self.note._edits = Some(cx.subscribe_in(
            &self.note.editor,
            window,
            move |tour, editor, event: &TextInputEvent, window, cx| {
                if *event == TextInputEvent::Changed
                    && editor.read(cx).text() != text
                    && let Contents::Drafts(draft) = &mut tour.contents
                {
                    draft.start_editing(window, cx);
                }
            },
        ));
    }

    fn start_editing(&mut self, window: &mut Window, cx: &mut Context<Tour>) {
        self.note.dirty = true;
        self.note.resume(&Rc::new(Cell::new(false)), window, cx);
        let editor = self.note.editor.clone();
        let tracked = self.note.tracked.as_ref().unwrap();
        let saved = tracked.keep_drafts(cx, DRAFT_NOTE, move |cx| {
            editor.read(cx).text().as_bytes().to_vec()
        });
        cx.observe(&saved, |_, _, cx| cx.notify()).detach();
        self.saved = Some(saved);
        cx.notify();
    }

    fn resolve(&mut self, action: Action, window: &mut Window, cx: &mut Context<Tour>) {
        if self.note.path.is_none() {
            return;
        }
        let Some(draft) = self.recovered.update(cx, |slot, cx| {
            cx.notify();
            slot.take()
        }) else {
            return;
        };
        if matches!(action, Action::Restore) {
            let text = String::from_utf8_lossy(draft.bytes()).into_owned();
            if text == self.note.editor.read(cx).text() {
                self.start_editing(window, cx);
            } else {
                self.note
                    .editor
                    .update(cx, |editor, cx| editor.set_text(text, cx));
            }
        } else {
            draft.discard(cx);
        }
    }
}

struct Unsaved {
    notes: [Note; 2],
    fail_next_save: Rc<Cell<bool>>,
}

impl Unsaved {
    fn new(home: Option<&Path>, owner: &Extension, window: &mut Window, cx: &mut App) -> Self {
        let _group = tracing::info_span!("documents-tour-prepare-notes").entered();
        let peer = cx.global::<Peer>().0.clone();
        let fail_next_save = Rc::new(Cell::new(false));
        let notes = [
            (owner, "Travel plans", "travel.note", "Plan the route"),
            (&peer, "Reading list", "reading.note", "Choose a book"),
        ]
        .map(|(owner, title, name, initial)| {
            let fixture = home.and_then(|home| {
                let samples = home.join(SAMPLES);
                let path = samples.join(name);
                let result = ensure_directory(&samples)
                    .and_then(|()| create_fixture(&path, initial))
                    .and_then(|()| read_fixture(&path));
                match result {
                    Ok(text) => Some((path, text)),
                    Err(_) => {
                        log::warn!("Could not prepare an editable tour note");
                        None
                    }
                }
            });
            let editor = cx.new(|cx| {
                let mut editor = TextArea::new(window, cx).label(title).rows(2);
                let text = fixture.as_ref().map_or(initial, |(_, text)| text.as_str());
                editor.set_text(text, cx);
                editor
            });
            let mut note = Note {
                editor,
                _edits: None,
                tracked: None,
                owner: owner.clone(),
                title,
                path: fixture.map(|(path, _)| path),
                dirty: false,
            };
            note.resume(&fail_next_save, window, cx);
            note
        });
        tracing::debug!("prepared editable notes");
        Self {
            notes,
            fail_next_save,
        }
    }
}

#[derive(Clone, Copy)]
enum Action {
    Open(usize),
    FailSave,
    Restore,
    Discard,
    CloseWindow,
    Abort,
    Watch(bool),
    Change,
    Replace,
    Delete,
    Recreate,
    Rename,
    RemoveFolder,
    MakeFolder,
    Close,
    UseData,
    WriteMarker,
    ReadMarker,
    BlockData,
}

impl Action {
    fn control(self) -> (&'static str, &'static str) {
        match self {
            Self::Open(0) => ("documents-tour-open-first", "Open the first notes.note"),
            Self::Open(1) => ("documents-tour-open-second", "Open the second notes.note"),
            Self::Open(_) => ("documents-tour-open-missing", "Open a note, then delete it"),
            Self::FailSave => ("documents-tour-fail-next-save", "Make the next save fail"),
            Self::Restore => ("documents-tour-drafts-restore", "Restore"),
            Self::Discard => ("documents-tour-drafts-discard", "Discard"),
            Self::CloseWindow => ("documents-tour-drafts-close", "Close window"),
            Self::Abort => ("documents-tour-drafts-abort", "Abort the app"),
            Self::Watch(false) => ("documents-tour-watch-native", "Watch the note"),
            Self::Watch(true) => ("documents-tour-watch-polling", "Watch by polling"),
            Self::Change => ("documents-tour-watch-change", "Change"),
            Self::Replace => ("documents-tour-watch-replace", "Replace (atomic save)"),
            Self::Delete => ("documents-tour-watch-delete", "Delete"),
            Self::Recreate => ("documents-tour-watch-recreate", "Recreate"),
            Self::Rename => ("documents-tour-watch-rename", "Rename"),
            Self::RemoveFolder => ("documents-tour-watch-remove-folder", "Remove the folder"),
            Self::MakeFolder => ("documents-tour-watch-make-folder", "Make the folder again"),
            Self::Close => ("documents-tour-close-card", "Close the card"),
            Self::UseData => ("documents-tour-use-data-dir", "Use the data folder"),
            Self::WriteMarker => ("documents-tour-write-marker", "Write a marker"),
            Self::ReadMarker => ("documents-tour-read-marker", "Read the marker"),
            Self::BlockData => ("documents-tour-put-file-in-way", "Put a file in the way"),
        }
    }
}

enum Contents {
    Recent(Entity<Recent>),
    Unsaved(Box<Unsaved>),
    Drafts(Box<DraftNote>),
    Watch(Option<FileWatchSubscription>),
    Data,
    Closed,
}

struct Tour {
    owner: Extension,
    home: Option<PathBuf>,
    contents: Contents,
    status: String,
    fixture_status: String,
    observation: Option<gpui::Subscription>,
    watch_mode: Option<bool>,
    task: Option<gpui::Task<()>>,
}

impl Tour {
    fn new(
        case: &Case,
        owner: Extension,
        home: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut observation = None;
        let (contents, status) = match case {
            Case::Recent(recent) => {
                observation = Some(cx.observe(recent, |_, _, cx| cx.notify()));
                (Contents::Recent(recent.clone()), "")
            }
            Case::Unsaved => (
                Contents::Unsaved(Box::new(Unsaved::new(home.as_deref(), &owner, window, cx))),
                "The next save will write to disk.",
            ),
            Case::Drafts(recovered) => (
                Contents::Drafts(Box::new(DraftNote::new(
                    home.as_deref(),
                    &owner,
                    recovered.clone(),
                    window,
                    cx,
                ))),
                "Opening the note…",
            ),
            Case::Watch => (Contents::Watch(None), "No active watch"),
            Case::Data => (Contents::Data, "The folder is checked on demand."),
        };
        let status = if home.is_some() { status } else { NEED_HOME };
        Self {
            owner,
            home,
            contents,
            status: status.into(),
            fixture_status: "No events yet".into(),
            observation,
            watch_mode: None,
            task: None,
        }
    }

    fn stop(&mut self, cx: &mut App) {
        self.observation = None;
        self.task = None;
        match &mut self.contents {
            Contents::Recent(recent) => recent.update(cx, |recent, _| {
                recent.active = false;
                recent.task = None;
            }),
            Contents::Unsaved(edits) => {
                for note in &mut edits.notes {
                    note.stop(cx);
                }
            }
            Contents::Watch(subscription) => {
                subscription.take();
            }
            _ => {}
        }
    }

    fn resume(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &mut self.contents {
            Contents::Recent(recent) => {
                recent.update(cx, |recent, _| recent.active = true);
                self.observation = Some(cx.observe(recent, |_, _, cx| cx.notify()));
            }
            Contents::Unsaved(edits) => {
                for note in &mut edits.notes {
                    note.resume(&edits.fail_next_save, window, cx);
                }
            }
            Contents::Watch(_) => {
                if let (Some(home), Some(polling)) = (self.home.clone(), self.watch_mode) {
                    let status = self.status.clone();
                    let fixture_status = self.fixture_status.clone();
                    if self.watch(&home, polling, false, cx).is_ok()
                        && matches!(self.contents, Contents::Watch(Some(_)))
                    {
                        self.status = status;
                        self.fixture_status = fixture_status;
                    }
                }
            }
            _ => {}
        }
    }

    fn activate(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        let _group = tracing::info_span!("documents-tour-action").entered();
        if matches!(action, Action::Close) {
            self.stop(cx);
            self.contents = Contents::Closed;
            cx.notify();
            tracing::debug!("closed card");
            return;
        }
        let Some(home) = self.home.clone() else {
            return;
        };
        let result = match (&mut self.contents, action) {
            (Contents::Recent(recent), Action::Open(index)) => {
                let result = Recent::open(recent, &home, index, &self.owner, cx);
                if result.is_err() {
                    recent.update(cx, |recent, cx| {
                        recent.status = "Could not prepare the note".into();
                        cx.notify();
                    });
                }
                result
            }
            (Contents::Unsaved(edits), Action::FailSave) => {
                edits.fail_next_save.set(true);
                self.status = "Requested one save failure.".into();
                Ok(())
            }
            (Contents::Drafts(note), Action::Restore | Action::Discard) => {
                note.resolve(action, window, cx);
                Ok(())
            }
            (Contents::Drafts(_), Action::CloseWindow) => {
                window.dispatch_action(Box::new(yard_shell::CloseWindow), cx);
                Ok(())
            }
            (Contents::Drafts(_), Action::Abort) => std::process::abort(),
            (Contents::Watch(_), Action::Watch(polling)) => self.watch(&home, polling, true, cx),
            (Contents::Watch(_), mutation) => self.mutate_note(&home, mutation),
            (Contents::Data, Action::BlockData) => self.block_data(&home),
            (Contents::Data, data_action) => {
                self.use_data(home, data_action, cx);
                Ok(())
            }
            _ => return,
        };
        match result {
            Ok(()) => tracing::debug!("action complete"),
            Err(_) => log::warn!("Could not complete the documents tour action"),
        }
        cx.notify();
    }

    fn watch(
        &mut self,
        home: &Path,
        polling: bool,
        prepare: bool,
        cx: &mut Context<Self>,
    ) -> io::Result<()> {
        let folder = home.join(WATCH_SAMPLES);
        let path = folder.join("watched.note");
        let prepared = if prepare {
            ensure_directory(&folder).and_then(|()| create_fixture(&path, "Watch this note"))
        } else {
            Ok(())
        };
        if let Err(error) = prepared {
            self.status = "Could not prepare the watched note".into();
            return Err(error);
        }
        self.contents = Contents::Watch(None);
        let tour = cx.weak_entity();
        let receive = move |batch: &[FileWatchEvent], cx: &mut App| {
            let status = batch
                .iter()
                .map(|event| match event {
                    FileWatchEvent::Changed => "Changed",
                    FileWatchEvent::Removed => "Removed",
                    FileWatchEvent::Renamed { .. } => "Renamed",
                    FileWatchEvent::Rescan => "Rescan",
                    FileWatchEvent::FolderRemoved => "Folder removed",
                    FileWatchEvent::Refused(_) => "Watch refused",
                })
                .collect::<Vec<_>>()
                .join(", ");
            let _ = tour.update(cx, |tour, cx| {
                tour.fixture_status = status;
                cx.notify();
            });
        };
        let started = if polling {
            self.owner.watch_file_polling(cx, path, receive)
        } else {
            self.owner.watch_file(cx, path, receive)
        };
        match started {
            Ok(subscription) => {
                self.watch_mode = Some(polling);
                self.contents = Contents::Watch(Some(subscription));
                self.status = if polling {
                    "Watching by polling"
                } else {
                    "Watching for native events"
                }
                .into();
                self.fixture_status = "No events yet".into();
            }
            Err(_) => self.status = "Watch refused".into(),
        }
        Ok(())
    }

    fn mutate_note(&mut self, home: &Path, action: Action) -> io::Result<()> {
        let folder = home.join(WATCH_SAMPLES);
        let path = folder.join("watched.note");
        let result = (|| {
            if matches!(action, Action::MakeFolder) {
                ensure_directory(&folder)?;
                return create_fixture(&path, "Note in a new folder");
            }
            existing_directory(&folder)?;
            match action {
                Action::Change => {
                    regular_file(&path)?;
                    OpenOptions::new()
                        .append(true)
                        .open(&path)?
                        .write_all(b"\nChanged the note")
                }
                Action::Replace => {
                    let replacement = folder.join("replacement.note");
                    let mut file = OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&replacement)?;
                    let write = file.write_all(b"An atomic replacement");
                    drop(file);
                    let result = write.and_then(|()| fs::rename(&replacement, &path));
                    if result.is_err() {
                        let _ = fs::remove_file(replacement);
                    }
                    result
                }
                Action::Delete => fs::remove_file(path),
                Action::Recreate => create_fixture(&path, "Recreated note"),
                Action::Rename => fs::rename(path, folder.join("renamed.note")),
                Action::RemoveFolder => fs::remove_dir_all(folder),
                _ => unreachable!("watch mutation"),
            }
        })();
        if result.is_err() {
            self.fixture_status = "Could not change the watched note".into();
        }
        result
    }

    fn use_data(&mut self, home: PathBuf, action: Action, cx: &mut Context<Self>) {
        let root = home.join("data");
        match existing_directory(&root) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => {
                self.status = "The data root is unavailable".into();
                return;
            }
        }
        let expected = root.join("extensions").join(DATA_EXTENSION);
        let request = self.owner.data_dir(cx);
        self.status = "Checking the data folder".into();
        let group = tracing::Span::current();
        self.task = Some(cx.spawn(async move |tour, cx| {
            async {
                let status = match request.await {
                    Ok(folder) if folder == expected => {
                        let marker = folder.join("marker.txt");
                        match action {
                            Action::UseData => "The data folder is ready".into(),
                            Action::WriteMarker => {
                                match create_fixture(&marker, "Documents tour marker") {
                                    Ok(()) => "Marker written".into(),
                                    Err(_) => "Could not write the marker".into(),
                                }
                            }
                            Action::ReadMarker => match read_fixture(&marker) {
                                Ok(text) => format!("Marker reads: {text}"),
                                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                                    "No marker in the data folder".into()
                                }
                                Err(_) => "Could not read the marker".into(),
                            },
                            _ => unreachable!("data action"),
                        }
                    }
                    Ok(_) => "The data folder is outside the tour home".into(),
                    Err(error) => format!("Data folder refused: {error}"),
                };
                let _ = tour.update(cx, |tour, cx| {
                    tour.status = status;
                    cx.notify();
                });
            }
            .instrument(group)
            .await
        }));
    }

    fn block_data(&mut self, home: &Path) -> io::Result<()> {
        let root = home.join("data");
        let result = (|| {
            ensure_directory(&root)?;
            let extensions = root.join("extensions");
            ensure_directory(&extensions)?;
            let folder = extensions.join(DATA_EXTENSION);
            match fs::remove_dir(&folder) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(folder)?
                .write_all(b"Tour fixture blocking the data folder")
        })();
        self.fixture_status = if result.is_ok() {
            "A file occupies the extension folder path"
        } else {
            "Could not place the file. The extension folder must be empty."
        }
        .into();
        result
    }

    fn buttons(&self, actions: &[Action], cx: &Context<Self>) -> ActionRow {
        ActionRow::new().children(actions.iter().copied().map(|action| {
            let (id, label) = action.control();
            let disabled = matches!(
                (&self.contents, action),
                (
                    Contents::Watch(None),
                    Action::Change
                        | Action::Replace
                        | Action::Delete
                        | Action::Recreate
                        | Action::Rename
                        | Action::RemoveFolder
                        | Action::MakeFolder
                )
            ) && self.home.is_some();
            let tour = cx.weak_entity();
            CardScroll::focus_target(
                div().debug_selector(move || id.into()).child(
                    Button::new(id, label)
                        .disabled(disabled)
                        .on_click(move |window, cx| {
                            if let Some(tour) = tour.upgrade() {
                                tour.update(cx, |tour, cx| tour.activate(action, window, cx));
                            }
                        }),
                ),
            )
        }))
    }
}

impl Render for Tour {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use Action::*;
        let groups = match &self.contents {
            Contents::Recent(recent) => vec![group(
                0,
                "Recent notes",
                self.buttons(&[Open(0), Open(1), Open(2)], cx),
                &recent.read(cx).status,
                cx,
            )],
            Contents::Unsaved(edits) => {
                let editors = v_flex().gap(Space::S8.rems(cx)).children(
                    edits
                        .notes
                        .iter()
                        .zip(["documents-tour-note-one", "documents-tour-note-two"])
                        .map(|(note, id)| {
                            CardScroll::focus_target(
                                TextField::frame(
                                    note.editor.focus_handle(cx).is_focused(window),
                                    cx,
                                )
                                .debug_selector(move || id.into())
                                .child(note.editor.clone()),
                            )
                        }),
                );
                vec![
                    group(
                        0,
                        "Edit both notes",
                        editors,
                        "Close the window to check the edits.",
                        cx,
                    ),
                    group(
                        1,
                        "Save failure fixture",
                        self.buttons(&[FailSave], cx),
                        &self.status,
                        cx,
                    ),
                ]
            }
            Contents::Drafts(draft) => {
                let mut controls =
                    v_flex()
                        .gap(Space::S8.rems(cx))
                        .child(CardScroll::focus_target(
                            TextField::frame(
                                draft.note.editor.focus_handle(cx).is_focused(window),
                                cx,
                            )
                            .debug_selector(|| "documents-tour-drafts-note".into())
                            .child(draft.note.editor.clone()),
                        ));
                if let Some(recovered) = draft.recovered.read(cx) {
                    controls = controls
                        .child(yard_ui::Label::new(
                            String::from_utf8_lossy(recovered.bytes()).into_owned(),
                        ))
                        .child(self.buttons(&[Restore, Discard], cx));
                }
                vec![
                    group(
                        0,
                        "Note",
                        controls,
                        match &draft.saved {
                            Some(saved) if *saved.read(cx) => "Draft saved",
                            Some(_) => "Unsaved changes",
                            None => &self.status,
                        },
                        cx,
                    ),
                    group(
                        1,
                        "Crash recovery fixture",
                        self.buttons(&[CloseWindow, Abort], cx),
                        "Close and choose Save All, or abort after Draft saved and reopen with the same home.",
                        cx,
                    ),
                ]
            }
            Contents::Watch(subscription) => {
                // The subscription lives in the card until Close or a new Watch.
                let status = if subscription.is_none() && self.home.is_none() {
                    NEED_HOME
                } else {
                    &self.status
                };
                vec![
                    group(
                        0,
                        "File watching",
                        self.buttons(&[Watch(false), Watch(true), Close], cx),
                        status,
                        cx,
                    ),
                    group(
                        1,
                        "Watched note fixtures",
                        self.buttons(
                            &[
                                Change,
                                Replace,
                                Delete,
                                Recreate,
                                Rename,
                                RemoveFolder,
                                MakeFolder,
                            ],
                            cx,
                        ),
                        &self.fixture_status,
                        cx,
                    ),
                ]
            }
            Contents::Data => vec![
                group(
                    0,
                    "Extension data",
                    self.buttons(&[UseData, WriteMarker, ReadMarker], cx),
                    &self.status,
                    cx,
                ),
                group(
                    1,
                    "Data folder fixture",
                    self.buttons(&[BlockData], cx),
                    if self.fixture_status == "No events yet" {
                        "Use an empty extension folder."
                    } else {
                        &self.fixture_status
                    },
                    cx,
                ),
            ],
            Contents::Closed => return div().into_any_element(),
        };
        Card::new()
            .id("documents-tour-card")
            .debug_selector(|| "documents-tour-card".into())
            .child(
                div()
                    .debug_selector(|| "documents-tour-title".into())
                    .child(Headline::new("Documents").size(HeadlineSize::Small)),
            )
            .children(groups)
            .into_any_element()
    }
}

fn group(
    index: usize,
    heading: &'static str,
    controls: impl gpui::IntoElement,
    status: &str,
    cx: &App,
) -> AnyElement {
    let (id, heading_id, status_id) = [
        (
            "documents-tour-group-0",
            "documents-tour-group-0-heading",
            "documents-tour-group-0-status",
        ),
        (
            "documents-tour-group-1",
            "documents-tour-group-1-heading",
            "documents-tour-group-1-status",
        ),
    ][index];
    CardScroll::reveal_group(
        v_flex()
            .debug_selector(move || id.into())
            .gap(Space::S8.rems(cx))
            .child(SectionHeader::new(heading).debug_selector(heading_id))
            .child(controls)
            .child(
                div()
                    .debug_selector(move || status_id.into())
                    .child(StatusLine::new(status.to_owned()).id(status_id)),
            ),
    )
    .into_any_element()
}

fn existing_directory(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path)?.is_dir() {
        Ok(())
    } else {
        Err(io::ErrorKind::NotADirectory.into())
    }
}

fn ensure_directory(path: &Path) -> io::Result<()> {
    match fs::create_dir(path) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => existing_directory(path),
        result => result,
    }
}

fn regular_file(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path)?.is_file() {
        Ok(())
    } else {
        Err(io::Error::other("expected a regular fixture file"))
    }
}

fn create_fixture(path: &Path, text: &str) -> io::Result<()> {
    match OpenOptions::new().create_new(true).write(true).open(path) {
        Ok(mut file) => file.write_all(text.as_bytes()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => regular_file(path),
        Err(error) => Err(error),
    }
}

fn read_fixture(path: &Path) -> io::Result<String> {
    regular_file(path)?;
    fs::read_to_string(path)
}

fn write_fixture(path: &Path, text: &str) -> io::Result<()> {
    regular_file(path)?;
    fs::write(path, text)
}

#[path = "../../tour_page.rs"]
mod tour_page;
