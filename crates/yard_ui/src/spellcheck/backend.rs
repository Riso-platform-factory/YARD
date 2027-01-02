#[cfg(any(test, feature = "test-support"))]
use super::ranges::{MAX_RESULTS, utf8_char_range, utf16_range};
use super::{
    SpellcheckUnavailable,
    languages::{Language, Languages},
    native,
};
use futures::channel::oneshot;
#[cfg(any(not(target_os = "macos"), test, feature = "test-support"))]
use std::sync::Mutex;
#[cfg(any(test, feature = "test-support"))]
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::MutexGuard,
    thread::ThreadId,
};
use std::{
    fmt,
    ops::Range,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
};
use tracing::Span;
#[cfg(any(test, feature = "test-support"))]
use unicode_segmentation::UnicodeSegmentation as _;

type Result<T> = std::result::Result<T, SpellcheckUnavailable>;
type CheckResult = Result<Vec<Range<usize>>>;
type CheckReply = oneshot::Sender<CheckResult>;
type Job = Box<dyn FnOnce(&mut Driver) + Send>;

/// The platform checker, or a controllable in-memory checker for headless tests.
#[derive(Clone)]
pub struct SpellcheckBackend(Arc<Backend>);

struct Backend {
    #[cfg(any(target_os = "linux", feature = "test-support"))]
    hunspell: Option<(Vec<std::path::PathBuf>, Vec<String>)>,
    #[cfg(any(test, feature = "test-support"))]
    memory: Option<Arc<Mutex<Memory>>>,
    worker: OnceLock<Result<mpsc::Sender<Job>>>,
    warned: AtomicBool,
}

enum Driver {
    #[cfg(any(target_os = "linux", feature = "test-support"))]
    Hunspell(super::hunspell::Native),
    #[cfg(any(test, feature = "test-support"))]
    Memory(Arc<Mutex<Memory>>),
    System(Result<native::Native>),
}

impl fmt::Debug for SpellcheckBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SpellcheckBackend")
            .field("kind", &self.name())
            .finish()
    }
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct SpellcheckCall {
    pub op: SpellcheckOp,
    pub thread: ThreadId,
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
#[derive(Clone)]
pub enum SpellcheckOp {
    Discover,
    Check {
        language: String,
        text: String,
        document_tag: isize,
    },
    Suggest {
        language: String,
        text: String,
        range_utf16: Range<usize>,
        document_tag: isize,
    },
    CloseDocument {
        document_tag: isize,
    },
    SystemDictionary,
}

#[cfg(any(test, feature = "test-support"))]
impl fmt::Debug for SpellcheckOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Discover => "Discover",
            Self::Check { .. } => "Check",
            Self::Suggest { .. } => "Suggest",
            Self::CloseDocument { .. } => "CloseDocument",
            Self::SystemDictionary => "SystemDictionary",
        })
    }
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Default)]
struct Memory {
    installed: Vec<String>,
    preferred: Vec<String>,
    unordered: bool,
    unavailable: Option<SpellcheckUnavailable>,
    words: HashMap<String, HashMap<String, Vec<String>>>,
    fail_check: bool,
    manual: bool,
    pending: VecDeque<PendingSpellcheckCheck>,
    documents: HashSet<isize>,
    calls: Vec<SpellcheckCall>,
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub struct PendingSpellcheckCheck {
    text: Arc<str>,
    reply: CheckReply,
}

#[cfg(any(test, feature = "test-support"))]
impl PendingSpellcheckCheck {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn reply_utf16(self, ranges: Vec<Range<usize>>) {
        // Fails only when the caller stopped waiting.
        self.reply.send(Ok(ranges)).ok();
    }
}

impl SpellcheckBackend {
    #[cfg(target_os = "macos")]
    pub fn system() -> Self {
        static SYSTEM: OnceLock<SpellcheckBackend> = OnceLock::new();
        SYSTEM.get_or_init(Self::new).clone()
    }

    #[cfg(not(target_os = "macos"))]
    pub fn system() -> Self {
        use std::sync::Weak;
        static SYSTEM: Mutex<Weak<Backend>> = Mutex::new(Weak::new());
        let mut system = SYSTEM.lock().unwrap();
        if let Some(backend) = system.upgrade() {
            return Self(backend);
        }
        let backend = Self::new();
        *system = Arc::downgrade(&backend.0);
        backend
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn memory() -> Self {
        let mut backend = Self::new();
        Arc::get_mut(&mut backend.0).unwrap().memory = Some(Arc::default());
        backend
    }

    fn new() -> Self {
        Self(Arc::new(Backend {
            #[cfg(any(test, feature = "test-support"))]
            memory: None,
            #[cfg(any(target_os = "linux", feature = "test-support"))]
            hunspell: None,
            worker: OnceLock::new(),
            warned: AtomicBool::new(false),
        }))
    }

    #[cfg(any(target_os = "linux", feature = "test-support"))]
    pub fn hunspell(folders: Vec<std::path::PathBuf>, preferred: &[&str]) -> Self {
        let mut backend = Self::new();
        Arc::get_mut(&mut backend.0).unwrap().hunspell =
            Some((folders, preferred.iter().map(|s| (*s).to_owned()).collect()));
        backend
    }

    #[cfg(any(test, feature = "test-support"))]
    fn memory_state(&self) -> MutexGuard<'_, Memory> {
        self.0
            .memory
            .as_ref()
            .expect("memory spellcheck backend")
            .lock()
            .unwrap()
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn set_languages(&self, languages: &[&str]) {
        self.memory_state().installed = languages.iter().map(|tag| (*tag).to_owned()).collect();
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn set_preferred_languages(&self, languages: &[&str]) {
        self.memory_state().preferred = languages.iter().map(|tag| (*tag).to_owned()).collect();
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn set_unordered_languages(&self, unordered: bool) {
        self.memory_state().unordered = unordered;
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn set_unavailable(&self, reason: Option<SpellcheckUnavailable>) {
        self.memory_state().unavailable = reason;
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn misspell(&self, language: &str, word: &str, suggestions: &[&str]) {
        let language = super::languages::canonical(language).unwrap_or_else(|| language.to_owned());
        self.memory_state()
            .words
            .entry(language)
            .or_default()
            .insert(
                word.to_owned(),
                suggestions.iter().map(|word| (*word).to_owned()).collect(),
            );
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn fail_next_check(&self) {
        self.memory_state().fail_check = true;
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn set_manual(&self, manual: bool) {
        self.memory_state().manual = manual;
    }

    /// Pauses queued memory operations until the sender is signaled or dropped.
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn pause_worker(&self) -> mpsc::Sender<()> {
        assert!(self.0.memory.is_some(), "memory spellcheck backend");
        let (resume, paused) = mpsc::channel();
        self.queue(move |_| {
            // Fails only when the test gate sender has gone.
            paused.recv().ok();
        })
        .expect("queue spellcheck worker pause");
        resume
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn take_pending_check(&self) -> Option<PendingSpellcheckCheck> {
        let mut memory = self.memory_state();
        memory.pending.retain(|check| !check.reply.is_canceled());
        memory.pending.pop_front()
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn calls(&self) -> Vec<SpellcheckCall> {
        self.memory_state().calls.clone()
    }

    /// Reports whether this backend uses the operating system's spell checker.
    pub fn is_system(&self) -> bool {
        #[cfg(any(test, feature = "test-support"))]
        {
            self.0.memory.is_none()
        }
        #[cfg(not(any(test, feature = "test-support")))]
        {
            true
        }
    }

    fn name(&self) -> &'static str {
        if !self.is_system() {
            "memory"
        } else if self.is_hunspell() {
            "linux"
        } else if cfg!(target_os = "macos") {
            "macos"
        } else if cfg!(target_os = "windows") {
            "windows"
        } else {
            "unsupported"
        }
    }

    fn is_hunspell(&self) -> bool {
        #[cfg(any(target_os = "linux", feature = "test-support"))]
        if self.0.hunspell.is_some() {
            return true;
        }
        cfg!(target_os = "linux") && self.is_system()
    }

    fn queue(&self, job: impl FnOnce(&mut Driver) + Send + 'static) -> Result<()> {
        #[cfg(target_os = "macos")]
        if self.is_system() && !self.is_hunspell() {
            native::ensure_initialized()?;
        }
        let worker = self
            .0
            .worker
            .get_or_init(|| {
                #[cfg(any(test, feature = "test-support"))]
                let memory = self.0.memory.clone();
                #[cfg(any(target_os = "linux", feature = "test-support"))]
                let hunspell = self.0.hunspell.clone();
                let (sender, receiver) = mpsc::channel::<Job>();
                thread::Builder::new()
                    .name("yard-spellcheck".into())
                    .spawn(move || {
                        let system = || {
                            #[cfg(any(test, feature = "test-support"))]
                            if let Some(memory) = memory {
                                return Driver::Memory(memory);
                            }
                            Driver::System(native::Native::new())
                        };
                        #[cfg(any(target_os = "linux", feature = "test-support"))]
                        let mut driver = match hunspell {
                            Some((folders, preferred)) => Driver::Hunspell(
                                super::hunspell::Native::with_folders(folders, preferred),
                            ),
                            None => system(),
                        };
                        #[cfg(not(any(target_os = "linux", feature = "test-support")))]
                        let mut driver = system();
                        for job in receiver {
                            job(&mut driver);
                        }
                    })
                    .map_err(|_| SpellcheckUnavailable::Failed)?;
                Ok(sender)
            })
            .as_ref()
            .map_err(|reason| *reason)?;
        let span = Span::current();
        let dispatch = tracing::dispatcher::get_default(Clone::clone);
        worker
            .send(Box::new(move |driver| {
                tracing::dispatcher::with_default(&dispatch, || span.in_scope(|| job(driver)));
            }))
            .map_err(|_| SpellcheckUnavailable::Failed)
    }

    fn report<T>(&self, result: &Result<T>) {
        match result {
            Err(SpellcheckUnavailable::Failed) => {
                if self.is_hunspell() {
                    tracing::info!("spellcheck language unavailable after load failure");
                    return;
                }
                tracing::warn!("spellcheck provider failed");
                if !self.0.warned.swap(true, Ordering::Relaxed) {
                    log::warn!("spellcheck provider failed");
                }
            }
            Err(reason) => tracing::info!(?reason, "spellcheck unavailable"),
            Ok(_) => {}
        }
    }

    pub(super) async fn discover(self) -> Result<Languages> {
        self.discover_with(|_, languages| Ok(languages)).await
    }

    pub(super) async fn resolve(self, requested: String) -> Result<Language> {
        self.discover_with(move |driver, languages| {
            let language = languages
                .resolve(&requested)
                .ok_or(SpellcheckUnavailable::NoLanguage)?;
            match driver {
                Driver::System(native) => {
                    native
                        .as_mut()
                        .map_err(|reason| *reason)?
                        .resolve(&language.native)?;
                }
                #[cfg(any(target_os = "linux", feature = "test-support"))]
                Driver::Hunspell(native) => {
                    native.resolve(&language.native)?;
                }
                #[cfg(any(test, feature = "test-support"))]
                Driver::Memory(_) => {}
            }
            Ok(language)
        })
        .await
    }

    async fn discover_with<T: Send + 'static>(
        self,
        resolve: impl FnOnce(&mut Driver, Languages) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let (reply, response) = oneshot::channel();
        let backend = self.clone();
        if let Err(reason) = self.queue(move |driver| {
            if reply.is_canceled() {
                tracing::trace!("dropped queued spellcheck discovery");
                return;
            }
            let span = tracing::info_span!("spellcheck-discover", backend = backend.name());
            let _guard = span.enter();
            let languages = driver.languages();
            tracing::debug!(
                count = languages
                    .as_ref()
                    .map_or(0, |languages| languages.installed.len()),
                "spellcheck discovery finished"
            );
            let result = languages.and_then(|languages| resolve(driver, languages));
            backend.report(&result);
            // Fails only when the caller stopped waiting.
            reply.send(result).ok();
        }) {
            let result = Err(reason);
            self.report(&result);
            return result;
        }
        response.await.unwrap_or(Err(SpellcheckUnavailable::Failed))
    }

    pub(super) async fn check(
        self,
        field: isize,
        language: String,
        text: Arc<str>,
        generation: Arc<AtomicU64>,
        revision: u64,
    ) -> Option<CheckResult> {
        let (reply, response) = oneshot::channel();
        let backend = self.clone();
        let current = generation.clone();
        if let Err(reason) = self.queue(move |driver| {
            if reply.is_canceled() || generation.load(Ordering::Acquire) != revision {
                tracing::trace!("dropped queued spellcheck check");
                return;
            }
            let span = tracing::info_span!("spellcheck-check", backend = backend.name());
            let _guard = span.enter();
            if let Some((reply, result)) = driver.check(field, &language, text, reply) {
                backend.report(&result);
                tracing::debug!(
                    count = result.as_ref().map_or(0, Vec::len),
                    "spellcheck check finished"
                );
                // Fails only when the caller stopped waiting.
                reply.send(result).ok();
            }
        }) {
            let result = Err(reason);
            self.report(&result);
            return Some(result);
        }
        match response.await {
            Ok(result) => Some(result),
            Err(_) if current.load(Ordering::Acquire) != revision => None,
            Err(_) => Some(Err(SpellcheckUnavailable::Failed)),
        }
    }

    pub(super) async fn suggest(
        self,
        field: isize,
        language: String,
        text: Arc<str>,
        range: Range<usize>,
        generation: Arc<AtomicU64>,
        revision: u64,
    ) -> Vec<String> {
        let (reply, response) = oneshot::channel();
        let backend = self.clone();
        if let Err(reason) = self.queue(move |driver| {
            if reply.is_canceled() || generation.load(Ordering::Acquire) != revision {
                tracing::trace!("dropped queued spellcheck suggestions");
                return;
            }
            let span = tracing::info_span!("spellcheck-suggest", backend = backend.name());
            let _guard = span.enter();
            let result = driver.suggest(field, &language, &text, range);
            backend.report(&result);
            let mut ranked = Vec::new();
            for word in result.unwrap_or_default() {
                if !ranked.contains(&word) {
                    ranked.push(word);
                }
                if ranked.len() == 5 {
                    break;
                }
            }
            tracing::debug!(count = ranked.len(), "spellcheck suggestions finished");
            // Fails only when the caller stopped waiting.
            reply.send(ranked).ok();
        }) {
            self.report::<()>(&Err(reason));
            return Vec::new();
        }
        response.await.unwrap_or_default()
    }

    pub(super) fn close_document(&self, field: isize) {
        if self.0.worker.get().is_some()
            && (cfg!(target_os = "macos") || !self.is_system())
            && self
                .queue(move |driver| driver.close_document(field))
                .is_err()
        {
            log::warn!("could not queue spellcheck document close");
        }
    }
}

impl Driver {
    fn close_document(&mut self, field: isize) {
        #[cfg(not(any(target_os = "macos", test, feature = "test-support")))]
        let _ = field;
        match self {
            #[cfg(target_os = "macos")]
            Self::System(Ok(native)) => native.close_document(field),
            Self::System(_) => (),
            #[cfg(any(target_os = "linux", feature = "test-support"))]
            Self::Hunspell(_) => (),
            #[cfg(any(test, feature = "test-support"))]
            Self::Memory(memory) => {
                let mut memory = memory.lock().unwrap();
                if memory.documents.remove(&field) {
                    memory.record(SpellcheckOp::CloseDocument {
                        document_tag: field,
                    });
                }
            }
        }
    }

    fn languages(&mut self) -> Result<Languages> {
        match self {
            Self::System(native) => native.as_mut().map_err(|reason| *reason)?.languages(),
            #[cfg(any(target_os = "linux", feature = "test-support"))]
            Self::Hunspell(native) => native.languages(),
            #[cfg(any(test, feature = "test-support"))]
            Self::Memory(memory) => {
                let mut memory = memory.lock().unwrap();
                memory.record(SpellcheckOp::Discover);
                if let Some(reason) = memory.unavailable {
                    return Err(reason);
                }
                Ok(Languages {
                    installed: memory.installed.clone(),
                    preferred: memory.preferred.clone(),
                    ordered: !memory.unordered,
                })
            }
        }
    }

    fn check(
        &mut self,
        field: isize,
        language: &str,
        text: Arc<str>,
        reply: CheckReply,
    ) -> Option<(CheckReply, CheckResult)> {
        let result = match self {
            #[cfg(any(target_os = "linux", feature = "test-support"))]
            Self::Hunspell(native) => native.check(field, language, &text),
            Self::System(native) => native
                .as_mut()
                .map_err(|reason| *reason)
                .and_then(|native| native.check(field, language, &text)),
            #[cfg(any(test, feature = "test-support"))]
            Self::Memory(memory) => {
                let mut memory = memory.lock().unwrap();
                memory.documents.insert(field);
                memory.record(SpellcheckOp::Check {
                    language: language.to_owned(),
                    text: text.to_string(),
                    document_tag: field,
                });
                if std::mem::take(&mut memory.fail_check) {
                    Err(SpellcheckUnavailable::Failed)
                } else if let Some(reason) = memory.unavailable {
                    Err(reason)
                } else if memory.manual {
                    memory.pending.retain(|check| !check.reply.is_canceled());
                    memory
                        .pending
                        .push_back(PendingSpellcheckCheck { text, reply });
                    return None;
                } else {
                    let words = memory.words_for(language);
                    Ok(text
                        .unicode_word_indices()
                        .filter(|(_, word)| words.is_some_and(|words| words.contains_key(*word)))
                        .take(MAX_RESULTS)
                        .map(|(start, word)| utf16_range(&text, start..start + word.len()))
                        .collect())
                }
            }
        };
        Some((reply, result))
    }

    fn suggest(
        &mut self,
        field: isize,
        language: &str,
        text: &str,
        range: Range<usize>,
    ) -> Result<Vec<String>> {
        match self {
            #[cfg(any(target_os = "linux", feature = "test-support"))]
            Self::Hunspell(native) => native.suggest(field, language, text, range),
            Self::System(native) => native
                .as_mut()
                .map_err(|reason| *reason)?
                .suggest(field, language, text, range),
            #[cfg(any(test, feature = "test-support"))]
            Self::Memory(memory) => {
                let mut memory = memory.lock().unwrap();
                memory.record(SpellcheckOp::Suggest {
                    language: language.to_owned(),
                    text: text.to_owned(),
                    range_utf16: range.clone(),
                    document_tag: field,
                });
                Ok(utf8_char_range(text, range)
                    .and_then(|word| memory.words_for(language)?.get(word))
                    .cloned()
                    .unwrap_or_default())
            }
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Memory {
    fn record(&mut self, op: SpellcheckOp) {
        self.calls.push(SpellcheckCall {
            op,
            thread: thread::current().id(),
        });
    }

    fn words_for(&self, language: &str) -> Option<&HashMap<String, Vec<String>>> {
        self.words.get(&super::languages::canonical(language)?)
    }
}
