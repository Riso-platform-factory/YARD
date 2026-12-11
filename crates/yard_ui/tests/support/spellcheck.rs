//! Shared helpers for the `yard_ui/spellcheck` tests (#78 part A).
//!
//! The service runs every system call on its own worker thread, so the tests
//! allow parking and wait in real time (bounded by [`TIMEOUT`]) for the worker,
//! while the debounce runs on GPUI's test clock.
//!
//! # Assumed public API and hidden test seams in `yard_ui`
//!
//! Public contract (re-exported from `yard_ui`, gated behind `dev` until promotion):
//! - `SPELLCHECK_DELAY: Duration` (250 ms trailing debounce)
//! - `SPELLCHECK_MAX_WAIT: Duration` (bounded max wait during continuous edits, > `SPELLCHECK_DELAY + 100 ms`)
//! - `Spellcheck` (`Default` = `Off`, `Clone`, `Debug`, `PartialEq`, `Eq`):
//!   `Off`, `AppLanguage`, `Language(SharedString)`
//! - `SpellcheckStatus` (`Clone`, `Debug`, `PartialEq`, `Eq`):
//!   `Off`, `Checking`, `Available { language: SharedString }`, `Unavailable { reason: SpellcheckUnavailable }`
//! - `SpellcheckUnavailable` (`Clone`, `Copy`, `Debug`, `PartialEq`, `Eq`):
//!   `NoLanguage`, `UnsupportedSystem`, `Failed`
//! - `SpellcheckError` (`Debug`, `Display`, `std::error::Error`; never includes plaintext words)
//! - `spellcheck_languages(cx: &mut App) -> Task<Result<Vec<SharedString>, SpellcheckUnavailable>>`
//! - `SpellcheckField` (GPUI entity):
//!   - `SpellcheckField::new(option: Spellcheck, cx: &mut Context<Self>) -> Self`
//!   - `status(&self) -> SpellcheckStatus`
//!   - `set_text(&mut self, text: String, cx: &mut Context<Self>)`
//!   - `set_visible_text(&mut self, text: &str, visible: Range<usize>, revision: u64, cx: &mut Context<Self>)`
//!   - `set_spellcheck(&mut self, option: Spellcheck, cx: &mut Context<Self>)`
//!   - `misspellings(&self) -> &[Range<usize>]`
//!   - `action_target(&self, range: Range<usize>) -> Option<SpellcheckTarget>`
//!   - `is_current_target(&self, target: &SpellcheckTarget) -> bool`
//!   - `suggestions(&mut self, target: &SpellcheckTarget, cx: &mut Context<Self>) -> Task<Vec<SharedString>>`
//!   - `ignore_word(&mut self, target: &SpellcheckTarget, cx: &mut Context<Self>)`
//!   - `learn_word(&mut self, target: &SpellcheckTarget, cx: &mut Context<Self>) -> Task<Result<(), SpellcheckError>>`
//!
//! Startup and hidden memory-fake seams (`#[doc(hidden)]`):
//! - `set_spellcheck_data_dir(cx: &mut App, dir: PathBuf)`
//! - `set_spellcheck_backend(cx: &mut App, backend: SpellcheckBackend)`
//! - `collect_windows_spelling_errors`
//! - `SpellcheckBackend` (`Clone`, `Debug`):
//!   - `system() -> Self`
//!   - `memory() -> Self`
//!   - `set_languages(&self, languages: &[&str])`
//!   - `set_preferred_languages(&self, languages: &[&str])`
//!   - `set_unordered_languages(&self, unordered: bool)`
//!   - `set_unavailable(&self, reason: Option<SpellcheckUnavailable>)`
//!   - `misspell(&self, language: &str, word: &str, suggestions: &[&str])`
//!   - `fail_next_check(&self)`
//!   - `set_manual(&self, manual: bool)`
//!   - `pause_worker(&self) -> mpsc::Sender<()>`
//!   - `take_pending_check(&self) -> Option<PendingSpellcheckCheck>`
//!   - `calls(&self) -> Vec<SpellcheckCall>` (`SpellcheckCall { op: SpellcheckOp, thread: ThreadId }`)
//! - `PendingSpellcheckCheck`: `text(&self) -> &str`, `reply_utf16(self, ranges: Vec<Range<usize>>)`
//! - `SpellcheckOp`:
//!   - `Check { language: String, text: String }`
//!   - `Suggest { language: String, text: String, range_utf16: Range<usize> }`
//!   - `SystemDictionary { .. }` (recorded if anything ever touches the OS dictionary)

use gpui::{AppContext as _, Entity, SharedString, Task, TestAppContext};
use std::{
    future::Future,
    ops::Range,
    path::Path,
    pin::pin,
    task::{Context, Poll},
    thread,
    time::{Duration, Instant},
};
use yard_ui::{
    PendingSpellcheckCheck, SPELLCHECK_DELAY, Spellcheck, SpellcheckBackend, SpellcheckError,
    SpellcheckField, SpellcheckOp, SpellcheckStatus, SpellcheckTarget, SpellcheckUnavailable,
    set_spellcheck_backend, set_spellcheck_data_dir,
};

pub const TIMEOUT: Duration = Duration::from_secs(10);

/// A memory backend with these installed languages (as the system spells them).
pub fn memory(languages: &[&str]) -> SpellcheckBackend {
    let backend = SpellcheckBackend::memory();
    backend.set_languages(languages);
    backend
}

/// Installs the backend and the data folder, as `yard_app` startup (and later `TestApp`) does.
pub fn install(cx: &mut TestAppContext, backend: &SpellcheckBackend, data_dir: &Path) {
    // The worker thread wakes foreground tasks; that is real concurrency.
    cx.executor().allow_parking();
    let backend = backend.clone();
    let data_dir = data_dir.to_path_buf();
    cx.update(|cx| {
        set_spellcheck_data_dir(cx, data_dir);
        set_spellcheck_backend(cx, backend);
    });
}

pub fn language(tag: &str) -> Spellcheck {
    Spellcheck::Language(SharedString::from(tag.to_owned()))
}

pub fn available(tag: &str) -> SpellcheckStatus {
    SpellcheckStatus::Available {
        language: SharedString::from(tag.to_owned()),
    }
}

pub fn unavailable(reason: SpellcheckUnavailable) -> SpellcheckStatus {
    SpellcheckStatus::Unavailable { reason }
}

pub fn tags(tags: &[&str]) -> Vec<SharedString> {
    tags.iter()
        .map(|tag| SharedString::from(tag.to_string()))
        .collect()
}

/// The installed languages, as a selector lists them.
pub fn languages(cx: &mut TestAppContext) -> Result<Vec<SharedString>, SpellcheckUnavailable> {
    let task = cx.update(yard_ui::spellcheck_languages);
    resolve(cx, task)
}

pub fn field(cx: &mut TestAppContext, option: Spellcheck) -> Entity<SpellcheckField> {
    cx.new(|cx| SpellcheckField::new(option, cx))
}

pub fn status(cx: &mut TestAppContext, field: &Entity<SpellcheckField>) -> SpellcheckStatus {
    field.read_with(cx, |field, _| field.status())
}

pub fn set_text(cx: &mut TestAppContext, field: &Entity<SpellcheckField>, text: &str) {
    let text = text.to_owned();
    field.update(cx, |field, cx| field.set_text(text, cx));
}

pub fn set_visible_text(
    cx: &mut TestAppContext,
    field: &Entity<SpellcheckField>,
    text: &str,
    visible: Range<usize>,
    revision: u64,
) {
    field.update(cx, |field, cx| {
        field.set_visible_text(text, visible, revision, cx)
    });
}

pub fn set_spellcheck(
    cx: &mut TestAppContext,
    field: &Entity<SpellcheckField>,
    option: Spellcheck,
) {
    field.update(cx, |field, cx| field.set_spellcheck(option, cx));
}

pub fn misspellings(cx: &mut TestAppContext, field: &Entity<SpellcheckField>) -> Vec<Range<usize>> {
    field.read_with(cx, |field, _| field.misspellings().to_vec())
}

pub fn action_target(
    cx: &mut TestAppContext,
    field: &Entity<SpellcheckField>,
    range: Range<usize>,
) -> Option<SpellcheckTarget> {
    field.read_with(cx, |field, _| field.action_target(range))
}

pub fn is_current_target(
    cx: &mut TestAppContext,
    field: &Entity<SpellcheckField>,
    target: &SpellcheckTarget,
) -> bool {
    field.read_with(cx, |field, _| field.is_current_target(target))
}

pub fn suggestions_for_target(
    cx: &mut TestAppContext,
    field: &Entity<SpellcheckField>,
    target: &SpellcheckTarget,
) -> Vec<SharedString> {
    let task = field.update(cx, |field, cx| field.suggestions(target, cx));
    resolve(cx, task)
}

pub fn suggestions(
    cx: &mut TestAppContext,
    field: &Entity<SpellcheckField>,
    range: Range<usize>,
) -> Vec<SharedString> {
    let Some(target) = action_target(cx, field, range) else {
        return Vec::new();
    };
    suggestions_for_target(cx, field, &target)
}

pub fn ignore_target(
    cx: &mut TestAppContext,
    field: &Entity<SpellcheckField>,
    target: &SpellcheckTarget,
) {
    field.update(cx, |field, cx| field.ignore_word(target, cx));
}

pub fn ignore_word(cx: &mut TestAppContext, field: &Entity<SpellcheckField>, range: Range<usize>) {
    let target = action_target(cx, field, range.clone())
        .unwrap_or_else(|| panic!("expected a current misspelling target for {range:?}"));
    ignore_target(cx, field, &target);
}

pub fn learn_target(
    cx: &mut TestAppContext,
    field: &Entity<SpellcheckField>,
    target: &SpellcheckTarget,
) -> Result<(), SpellcheckError> {
    let task = field.update(cx, |field, cx| field.learn_word(target, cx));
    resolve(cx, task)
}

pub fn learn_word(
    cx: &mut TestAppContext,
    field: &Entity<SpellcheckField>,
    range: Range<usize>,
) -> Result<(), SpellcheckError> {
    let target = action_target(cx, field, range.clone())
        .unwrap_or_else(|| panic!("expected a current misspelling target for {range:?}"));
    learn_target(cx, field, &target)
}

/// Runs foreground work and lets real time pass until `done` holds.
pub fn wait_until(
    cx: &mut TestAppContext,
    what: &str,
    mut done: impl FnMut(&mut TestAppContext) -> bool,
) {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(2));
    }
}

/// Lets the worker and the foreground run for a while without moving the test clock,
/// so a test can then check that nothing happened.
pub fn settle(cx: &mut TestAppContext) {
    for _ in 0..20 {
        cx.run_until_parked();
        thread::sleep(Duration::from_millis(3));
    }
    cx.run_until_parked();
}

/// Drives a task to completion, letting the worker thread run.
pub fn resolve<T: 'static>(cx: &mut TestAppContext, task: Task<T>) -> T {
    let mut task = pin!(task);
    let waker = futures::task::noop_waker();
    let deadline = Instant::now() + TIMEOUT;
    loop {
        cx.run_until_parked();
        if let Poll::Ready(value) = task.as_mut().poll(&mut Context::from_waker(&waker)) {
            return value;
        }
        assert!(Instant::now() < deadline, "timed out resolving a task");
        thread::sleep(Duration::from_millis(2));
    }
}

pub fn wait_for_status(
    cx: &mut TestAppContext,
    field: &Entity<SpellcheckField>,
    expected: SpellcheckStatus,
) {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        cx.run_until_parked();
        let current = status(cx, field);
        if current == expected {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "status stayed {current:?}, expected {expected:?}"
        );
        thread::sleep(Duration::from_millis(2));
    }
}

pub fn wait_for_misspellings(
    cx: &mut TestAppContext,
    field: &Entity<SpellcheckField>,
    expected: &[Range<usize>],
) {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        cx.run_until_parked();
        let current = misspellings(cx, field);
        if current == expected {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "misspellings stayed {current:?}, expected {expected:?}"
        );
        thread::sleep(Duration::from_millis(2));
    }
}

/// The texts the backend was asked to check, in order, with their language.
pub fn checks(backend: &SpellcheckBackend) -> Vec<(String, String)> {
    backend
        .calls()
        .into_iter()
        .filter_map(|call| match call.op {
            SpellcheckOp::Check { language, text, .. } => Some((language, text)),
            _ => None,
        })
        .collect()
}

pub fn wait_for_checks(cx: &mut TestAppContext, backend: &SpellcheckBackend, count: usize) {
    wait_until(cx, &format!("{count} backend check(s)"), |_| {
        checks(backend).len() >= count
    });
    assert_eq!(
        checks(backend).len(),
        count,
        "the backend ran more checks than expected"
    );
}

/// Waits for the worker to hand a held check to the memory backend (manual mode).
pub fn take_pending(
    cx: &mut TestAppContext,
    backend: &SpellcheckBackend,
) -> PendingSpellcheckCheck {
    let mut pending = None;
    wait_until(cx, "a held check", |_| {
        pending = backend.take_pending_check();
        pending.is_some()
    });
    pending.unwrap()
}

pub fn no_system_dictionary_call(backend: &SpellcheckBackend) {
    let touched: Vec<_> = backend
        .calls()
        .into_iter()
        .filter(|call| matches!(call.op, SpellcheckOp::SystemDictionary))
        .collect();
    assert!(
        touched.is_empty(),
        "the system's dictionary must never be touched: {touched:?}"
    );
}

/// A field in `tag` whose language has resolved.
pub fn ready_field(cx: &mut TestAppContext, tag: &str) -> Entity<SpellcheckField> {
    let field = field(cx, language(tag));
    wait_for_status(cx, &field, available(tag));
    field
}

/// Sets the text and lets the debounce elapse on the test clock.
pub fn type_and_wait(cx: &mut TestAppContext, field: &Entity<SpellcheckField>, text: &str) {
    set_text(cx, field, text);
    cx.run_until_parked();
    cx.executor().advance_clock(SPELLCHECK_DELAY);
    cx.run_until_parked();
}
