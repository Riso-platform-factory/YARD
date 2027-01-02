//! Opt-in, local spelling for the visible text of an editor.

mod backend;
pub(crate) mod editor;
#[cfg(any(target_os = "linux", feature = "test-support"))]
mod hunspell;
#[cfg(any(target_os = "linux", feature = "test-support"))]
pub use hunspell::{hunspell_preferred_languages, hunspell_search_folders};
mod languages;
mod native;
mod ranges;
mod words;

pub use backend::SpellcheckBackend;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use backend::{PendingSpellcheckCheck, SpellcheckCall, SpellcheckOp};
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use native::collect_windows_spelling_errors;

use self::{languages::Language, ranges::Viewport, words::Words};
use futures::channel::oneshot;
use gpui::{App, Context, Global, SharedString, Subscription, Task, Window};
use std::{
    collections::{HashMap, VecDeque},
    fmt,
    ops::Range,
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicIsize, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tracing::Instrument as _;

/// How long the checker waits after the latest edit or scroll.
pub const SPELLCHECK_DELAY: Duration = Duration::from_millis(250);
/// How long continuous edits or scrolling can postpone a check.
pub const SPELLCHECK_MAX_WAIT: Duration = Duration::from_secs(1);
const CACHED_TEXTS: usize = 8;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Spellcheck {
    #[default]
    Off,
    AppLanguage,
    Language(SharedString),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpellcheckStatus {
    Off,
    Checking,
    Available { language: SharedString },
    Unavailable { reason: SpellcheckUnavailable },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpellcheckUnavailable {
    NoLanguage,
    UnsupportedSystem,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpellcheckError {
    Stale,
    Storage,
}

impl fmt::Display for SpellcheckError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Stale => "spelling target is no longer current",
            Self::Storage => "could not save the app's spelling word list",
        })
    }
}

impl std::error::Error for SpellcheckError {}

type ReportError = dyn Fn(SpellcheckError, &mut Window, &mut App);

struct ErrorHandler(Rc<ReportError>);
impl Global for ErrorHandler {}

/// Installs the application handler for spelling menu errors.
pub fn set_spellcheck_error_handler(
    cx: &mut App,
    handler: impl Fn(SpellcheckError, &mut Window, &mut App) + 'static,
) {
    cx.set_global(ErrorHandler(Rc::new(handler)));
}

fn report_error(error: SpellcheckError, window: &mut Window, cx: &mut App) {
    if let Some(handler) = cx
        .try_global::<ErrorHandler>()
        .map(|handler| handler.0.clone())
    {
        handler(error, window, cx);
    }
}

/// Initializes the system spell checker at startup. On macOS, call this on
/// the main thread after AppKit starts and before creating spellchecked fields.
pub fn init_spellcheck() -> Result<(), SpellcheckUnavailable> {
    native::init()
}

struct Service {
    backend: SpellcheckBackend,
    explicitly_installed: bool,
    data_dir: Option<PathBuf>,
}

impl Global for Service {}

impl Default for Service {
    fn default() -> Self {
        Self {
            backend: SpellcheckBackend::system(),
            explicitly_installed: false,
            data_dir: None,
        }
    }
}

#[derive(Default)]
struct Learned(HashMap<SharedString, Words>);
impl Global for Learned {}

struct AppLocale;
impl Global for AppLocale {}

/// Sets the app-owned data directory before fields are created.
pub fn set_spellcheck_data_dir(cx: &mut App, dir: PathBuf) {
    cx.default_global::<Service>().data_dir = Some(dir);
    cx.set_global(Learned::default());
}

/// Installs the application's spellcheck backend.
pub fn set_spellcheck_backend(cx: &mut App, backend: SpellcheckBackend) {
    let service = cx.default_global::<Service>();
    service.backend = backend;
    service.explicitly_installed = true;
}

/// Returns the explicitly installed spellcheck backend, if any.
pub fn spellcheck_backend(cx: &App) -> Option<&SpellcheckBackend> {
    let service = cx.try_global::<Service>()?;
    service.explicitly_installed.then_some(&service.backend)
}

/// Lists installed dictionary tags in the order reported by the system.
pub fn spellcheck_languages(
    cx: &mut App,
) -> Task<Result<Vec<SharedString>, SpellcheckUnavailable>> {
    let backend = cx.default_global::<Service>().backend.clone();
    cx.spawn(async move |_| backend.discover().await.map(|languages| languages.tags()))
}

struct Checked {
    language: SharedString,
    text: Arc<str>,
    marks: Vec<Range<usize>>,
}

/// Identifies one misspelling as it existed when a menu was opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpellcheckTarget {
    pub revision: u64,
    pub range: Range<usize>,
    pub language: SharedString,
    field: isize,
    language_revision: u64,
}

/// Owns spelling state for one editor. Give it text only while spelling can run,
/// and subscribe to entity notifications to repaint affected decorations.
pub struct SpellcheckField {
    option: Spellcheck,
    status: SpellcheckStatus,
    language: Option<Language>,
    viewport: Viewport,
    backend: SpellcheckBackend,
    document: isize,
    document_revision: u64,
    language_revision: u64,
    generation: Arc<AtomicU64>,
    action_generation: Arc<AtomicU64>,
    marks: Vec<Range<usize>>,
    cache: VecDeque<Checked>,
    ignored: HashMap<SharedString, Words>,
    learned: Words,
    words_ready: bool,
    burst_start: Option<Instant>,
    ready: bool,
    timer: Option<Task<()>>,
    check: Option<Task<()>>,
    discovery: Option<Task<()>>,
    _observers: [Subscription; 2],
}

impl SpellcheckField {
    pub fn new(option: Spellcheck, cx: &mut Context<Self>) -> Self {
        if !cx.has_global::<AppLocale>() {
            cx.set_global(AppLocale);
            yard_i18n::on_locale_change(cx, |cx| cx.set_global(AppLocale));
        }
        cx.default_global::<Learned>();
        static NEXT_DOCUMENT: AtomicIsize = AtomicIsize::new(1);
        let mut field = Self {
            option,
            status: SpellcheckStatus::Off,
            language: None,
            viewport: Viewport::default(),
            backend: cx.default_global::<Service>().backend.clone(),
            document: NEXT_DOCUMENT.fetch_add(1, Ordering::Relaxed),
            document_revision: 0,
            language_revision: 0,
            generation: Arc::default(),
            action_generation: Arc::default(),
            marks: Vec::new(),
            cache: VecDeque::new(),
            ignored: HashMap::new(),
            learned: Words::new(),
            words_ready: false,
            burst_start: None,
            ready: false,
            timer: None,
            check: None,
            discovery: None,
            _observers: [
                cx.observe_global::<AppLocale>(|field, cx| {
                    if field.option == Spellcheck::AppLanguage {
                        field.resolve_language(cx);
                    }
                }),
                cx.observe_global::<Learned>(Self::refresh_learned),
            ],
        };
        field.resolve_language(cx);
        field
    }

    pub fn status(&self) -> SpellcheckStatus {
        self.status.clone()
    }

    pub fn set_spellcheck(&mut self, option: Spellcheck, cx: &mut Context<Self>) {
        if option != self.option {
            self.option = option;
            self.resolve_language(cx);
        }
    }

    /// Sets the complete text of a visible slice. Marks are relative to that slice.
    pub fn set_text(&mut self, text: String, cx: &mut Context<Self>) {
        self.set_visible_text(
            &text,
            0..text.len(),
            self.document_revision.wrapping_add(1),
            cx,
        );
    }

    /// Checks the viewport, expanding its ends only to include complete words.
    /// Marks and suggestion ranges use byte offsets into the supplied document.
    /// Supply an empty viewport to suspend spelling, for example during IME composition.
    /// Pass the revision of all the document text, including any edits outside
    /// the viewport. Scrolling alone should keep the same document revision.
    pub fn set_visible_text(
        &mut self,
        text: &str,
        visible: Range<usize>,
        revision: u64,
        cx: &mut Context<Self>,
    ) {
        self.set_visible_ranges(text, &[visible], revision, cx);
    }

    fn set_visible_ranges(
        &mut self,
        text: &str,
        visible: &[Range<usize>],
        revision: u64,
        cx: &mut Context<Self>,
    ) {
        if revision != self.document_revision {
            self.document_revision = revision;
            self.action_generation.fetch_add(1, Ordering::Release);
        }
        let viewport = Viewport::new(text, visible);
        if self.viewport != viewport {
            self.viewport = viewport;
            self.invalidate(cx);
            self.schedule(cx);
        }
    }

    // The layout will supply a new viewport. Keep the debounce burst across edits.
    fn invalidate_document(&mut self, revision: u64, cx: &mut Context<Self>) {
        self.document_revision = revision;
        self.viewport = Viewport::default();
        self.invalidate(cx);
    }

    pub fn misspellings(&self) -> &[Range<usize>] {
        &self.marks
    }

    fn resolve_language(&mut self, cx: &mut Context<Self>) {
        self.language_revision = self.language_revision.wrapping_add(1);
        self.discovery = None;
        self.language = None;
        self.learned.clear();
        self.words_ready = false;
        self.burst_start = None;
        self.invalidate(cx);
        let requested = match &self.option {
            Spellcheck::Off => {
                self.status = SpellcheckStatus::Off;
                cx.notify();
                return;
            }
            Spellcheck::AppLanguage => yard_i18n::locale(cx),
            Spellcheck::Language(tag) => tag.clone(),
        };
        self.status = SpellcheckStatus::Checking;
        self.schedule(cx);
        cx.notify();
        let backend = self.backend.clone();
        let dir = cx.global::<Service>().data_dir.clone();
        let executor = cx.background_executor().clone();
        self.discovery = Some(cx.spawn(async move |field, cx| {
            let result = backend.resolve(requested.to_string()).await;
            let tag = field.update(cx, |field, cx| {
                let tag = match result {
                    Ok(language) => {
                        let tag = language.tag.clone();
                        field.status = SpellcheckStatus::Available {
                            language: tag.clone(),
                        };
                        field.language = Some(language);
                        field.words_ready = dir.is_none();
                        field.refresh_learned(cx);
                        field.start_check(cx);
                        Some(tag)
                    }
                    Err(reason) => {
                        field.status = SpellcheckStatus::Unavailable { reason };
                        field.burst_start = None;
                        field.invalidate(cx);
                        None
                    }
                };
                cx.notify();
                tag
            });
            if let (Ok(Some(tag)), Some(dir)) = (tag, dir) {
                let learned = executor
                    .spawn(async move {
                        words::load(&dir, &tag).unwrap_or_else(|_| {
                            tracing::debug!("spellcheck word list could not be read");
                            Words::new()
                        })
                    })
                    .await;
                // Fails only when the view or window has gone.
                field
                    .update(cx, |field, cx| {
                        field.words_ready = true;
                        field.learned.extend(learned);
                        field.start_check(cx);
                    })
                    .ok();
            }
        }));
    }

    fn invalidate(&mut self, cx: &mut Context<Self>) {
        self.generation.fetch_add(1, Ordering::Release);
        self.action_generation.fetch_add(1, Ordering::Release);
        self.timer = None;
        self.ready = false;
        if !self.marks.is_empty() {
            self.marks.clear();
            cx.notify();
        }
    }

    fn schedule(&mut self, cx: &mut Context<Self>) {
        if (self.language.is_none() && self.status != SpellcheckStatus::Checking)
            || self.viewport.text.is_empty()
        {
            self.burst_start = None;
            return;
        }
        let executor = cx.background_executor();
        let now = executor.now();
        let start = *self.burst_start.get_or_insert(now);
        let delay = SPELLCHECK_DELAY.min(SPELLCHECK_MAX_WAIT.saturating_sub(now - start));
        tracing::trace!("waiting to check spelling");
        let timer = executor.timer(delay);
        self.timer = Some(cx.spawn(async move |field, cx| {
            timer.await;
            // Fails only when the view or window has gone.
            field
                .update(cx, |field, cx| {
                    field.ready = true;
                    field.start_check(cx);
                })
                .ok();
        }));
    }

    fn start_check(&mut self, cx: &mut Context<Self>) {
        if self.check.is_some() || !self.ready || !self.words_ready {
            return;
        }
        let Some(language) = &self.language else {
            return;
        };
        self.burst_start = None;
        self.ready = false;
        let cached = self
            .cache
            .iter()
            .position(|entry| entry.language == language.tag && entry.text == self.viewport.text);
        if let Some(index) = cached {
            tracing::trace!("spellcheck cache hit");
            let entry = self.cache.remove(index).unwrap();
            self.publish_marks(&entry.marks, cx);
            self.cache.push_front(entry);
            return;
        }
        let backend = self.backend.clone();
        let document = self.document;
        let native = language.native.clone();
        let tag = language.tag.clone();
        let text = self.viewport.text.clone();
        let generation = self.generation.clone();
        let revision = generation.load(Ordering::Acquire);
        self.check = Some(cx.spawn(async move |field, cx| {
            let result = backend
                .check(document, native, text.clone(), generation, revision)
                .await;
            // Fails only when the view or window has gone.
            field
                .update(cx, |field, cx| {
                    field.check = None;
                    if field.generation.load(Ordering::Acquire) != revision {
                        tracing::trace!("dropped stale spellcheck result");
                    } else if let Some(Ok(ranges)) = result {
                        let marks = ranges::utf8_ranges(&text, ranges);
                        field.publish_marks(&marks, cx);
                        field.cache.push_front(Checked {
                            language: tag,
                            text,
                            marks,
                        });
                        field.cache.truncate(CACHED_TEXTS);
                    }
                    field.start_check(cx);
                })
                .ok();
        }));
    }

    fn publish_marks(&mut self, marks: &[Range<usize>], cx: &mut Context<Self>) {
        let language = &self.language.as_ref().unwrap().tag;
        let marks: Vec<_> = marks
            .iter()
            .filter(|range| !self.accepted(language, &self.viewport.text[(*range).clone()]))
            .filter_map(|range| self.viewport.source_range(range))
            .collect();
        if marks != self.marks {
            self.marks = marks;
            cx.notify();
        }
    }

    fn accepted(&self, language: &SharedString, word: &str) -> bool {
        self.learned.contains(word)
            || self
                .ignored
                .get(language)
                .is_some_and(|words| words.contains(word))
    }

    fn refresh_learned(&mut self, cx: &mut Context<Self>) {
        if let Some(language) = &self.language
            && let Some(words) = cx.global::<Learned>().0.get(&language.tag)
        {
            self.learned.extend(words.iter().cloned());
            self.filter_marks(cx);
        }
    }

    fn filter_marks(&mut self, cx: &mut Context<Self>) {
        let Some(language) = &self.language else {
            return;
        };
        let ignored = self.ignored.get(&language.tag);
        let before = self.marks.len();
        self.marks.retain(|range| {
            let bytes = self.viewport.packed_range(range).unwrap();
            let word = &self.viewport.text[bytes];
            !self.learned.contains(word) && !ignored.is_some_and(|words| words.contains(word))
        });
        if before != self.marks.len() {
            cx.notify();
        }
    }

    /// Captures a current misspelling for a menu or another delayed action.
    pub fn action_target(&self, range: Range<usize>) -> Option<SpellcheckTarget> {
        let language = self.language.as_ref()?;
        self.marks.contains(&range).then(|| SpellcheckTarget {
            revision: self.document_revision,
            range,
            language: language.tag.clone(),
            field: self.document,
            language_revision: self.language_revision,
        })
    }

    /// Checks whether the target can still be used, including before a replacement.
    pub fn is_current_target(&self, target: &SpellcheckTarget) -> bool {
        target.field == self.document
            && target.revision == self.document_revision
            && target.language_revision == self.language_revision
            && self
                .language
                .as_ref()
                .is_some_and(|language| language.tag == target.language)
            && self.marks.contains(&target.range)
    }

    fn target_word(&self, target: &SpellcheckTarget) -> Option<&str> {
        if !self.is_current_target(target) {
            return None;
        }
        self.viewport
            .text
            .get(self.viewport.packed_range(&target.range)?)
    }

    pub fn suggestions(
        &mut self,
        target: &SpellcheckTarget,
        cx: &mut Context<Self>,
    ) -> Task<Vec<SharedString>> {
        if !self.is_current_target(target) {
            tracing::trace!("dropped stale spellcheck suggestions");
            return Task::ready(Vec::new());
        }
        let bytes = self.viewport.packed_range(&target.range).unwrap();
        let range = ranges::utf16_range(&self.viewport.text, bytes);
        let backend = self.backend.clone();
        let document = self.document;
        let native = self.language.as_ref().unwrap().native.clone();
        let text = self.viewport.text.clone();
        let target = target.clone();
        let generation = self.action_generation.clone();
        let revision = generation.load(Ordering::Acquire);
        cx.spawn(async move |field, cx| {
            let suggestions = backend
                .suggest(document, native, text, range, generation.clone(), revision)
                .await;
            let current = field
                .update(cx, |field, _| {
                    generation.load(Ordering::Acquire) == revision
                        && field.is_current_target(&target)
                })
                .unwrap_or(false);
            if !current {
                tracing::trace!("dropped stale spellcheck suggestions");
                return Vec::new();
            }
            suggestions.into_iter().map(SharedString::from).collect()
        })
    }

    pub fn ignore_word(&mut self, target: &SpellcheckTarget, cx: &mut Context<Self>) {
        let Some(word) = self.target_word(target).map(str::to_owned) else {
            tracing::trace!("spellcheck word target is stale");
            return;
        };
        let span = tracing::info_span!("spellcheck-word", action = "ignore");
        let _guard = span.enter();
        self.ignored
            .entry(target.language.clone())
            .or_default()
            .insert(word);
        self.filter_marks(cx);
        tracing::debug!("spellcheck word ignored");
    }

    pub fn learn_word(
        &mut self,
        target: &SpellcheckTarget,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), SpellcheckError>> {
        let Some(word) = self.target_word(target) else {
            tracing::trace!("spellcheck word target is stale");
            return Task::ready(Err(SpellcheckError::Stale));
        };
        let language = target.language.clone();
        let word = word.to_owned();
        let dir = cx.global::<Service>().data_dir.clone();
        let executor = cx.background_executor().clone();
        let (reply, response) = oneshot::channel();
        let cx: &App = cx;
        cx.spawn(async move |cx| {
            let span = tracing::info_span!("spellcheck-word", action = "learn");
            async move {
                let write_dir = dir.clone();
                let write_language = language.clone();
                let write_word = word.clone();
                let result = executor
                    .spawn(
                        async move {
                            let dir = write_dir.ok_or(SpellcheckError::Storage)?;
                            words::learn(&dir, &write_language, &write_word)
                        }
                        .instrument(tracing::Span::current()),
                    )
                    .await;
                if result.is_ok() {
                    cx.update(|cx| {
                        if cx.global::<Service>().data_dir == dir {
                            cx.global_mut::<Learned>()
                                .0
                                .entry(language)
                                .or_default()
                                .insert(word);
                        }
                    });
                } else {
                    tracing::error!("spellcheck word list write failed");
                    log::error!("spellcheck word list write failed");
                }
                tracing::debug!(success = result.is_ok(), "spellcheck learn finished");
                // Fails only when the caller stopped waiting.
                reply.send(result).ok();
            }
            .instrument(span)
            .await;
        })
        .detach();
        cx.spawn(async move |_| response.await.unwrap_or(Err(SpellcheckError::Storage)))
    }
}

impl Drop for SpellcheckField {
    fn drop(&mut self) {
        self.generation.fetch_add(1, Ordering::Release);
        self.action_generation.fetch_add(1, Ordering::Release);
        self.backend.close_document(self.document);
    }
}
