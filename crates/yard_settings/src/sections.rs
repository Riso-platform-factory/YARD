use crate::edit::{FieldAliases, former_names};
use futures::{
    FutureExt, StreamExt,
    channel::{mpsc, oneshot},
    future::{BoxFuture, Shared, select},
};
use gpui::{App, Global, Subscription, Task};
use serde_json::{Map, Value};
#[cfg(any(test, feature = "test-support"))]
use std::cell::RefCell;
use std::{
    cell::Cell,
    collections::BTreeSet,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};
use tracing::{Instrument, instrument::WithSubscriber};
use yard_paths::{FileCheck, FileState, read_file_state};

/// A section whose defaults provide every setting's initial value.
pub trait Settings: serde::de::DeserializeOwned + Default + 'static {
    const KEY: &'static str;

    /// Former and current JSON field names. The current name wins, followed by
    /// the first former name in declaration order that is present in the file.
    const FIELD_ALIASES: &'static [(&'static str, &'static str)] = &[];

    /// Checks the effective section before writing; loading does not call this.
    fn validate(&self) -> Result<(), &'static str> {
        Ok(())
    }
}

struct Section<T>(T);
impl<T: 'static> Global for Section<T> {}

struct Entry {
    key: &'static str,
    aliases: FieldAliases,
    applied: Option<Value>,
    defaults: Option<Value>,
    apply: fn(&Map<String, Value>, &mut App) -> Result<(), String>,
}

struct Store {
    entries: Vec<Entry>,
    warned_aliases: BTreeSet<(&'static str, &'static str)>,
    check: Option<FileCheck>,
    path: Option<PathBuf>,
    watcher: Option<Task<()>>,
    writes: WriteQueue,
    content: Map<String, Value>,
    loaded: bool,
    policies: Map<String, Value>,
    policies_loaded: bool,
}
impl Global for Store {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileProblem {
    Parse(crate::edit::ParseError),
    Unreadable,
}

impl FileProblem {
    /// One-based line and column, when the parser could locate the error.
    pub fn position(self) -> Option<(usize, usize)> {
        match self {
            Self::Parse(error) => error.line().zip(error.column()),
            Self::Unreadable => None,
        }
    }
}

/// Observe this global for changes to the file's error kind or position.
pub struct SettingsFileProblem(pub Option<FileProblem>);
impl Global for SettingsFileProblem {}

pub fn file_problem(cx: &App) -> Option<FileProblem> {
    cx.try_global::<SettingsFileProblem>()?.0
}

fn set_file_problem(cx: &mut App, problem: Option<FileProblem>) {
    if file_problem(cx) != problem {
        cx.set_global(SettingsFileProblem(problem));
    }
}

/// Creates the store once, before any section is registered.
pub fn init(cx: &mut App) {
    let _group = tracing::info_span!("settings-init").entered();
    assert!(!cx.has_global::<Store>(), "yard_settings::init runs once");
    let writes = WriteQueue::new(cx);
    cx.set_global(Store {
        writes,
        entries: Vec::new(),
        warned_aliases: BTreeSet::new(),
        check: None,
        path: None,
        watcher: None,
        content: Map::new(),
        loaded: false,
        policies: Map::new(),
        policies_loaded: false,
    });
    tracing::debug!("store created");
}

type Signal = Shared<oneshot::Receiver<()>>;

struct WriteQueue {
    jobs: mpsc::UnboundedSender<BoxFuture<'static, ()>>,
    shutdown: Signal,
    last: Option<Signal>,
    failed: Rc<Cell<bool>>,
    #[cfg(any(test, feature = "test-support"))]
    gate: Rc<RefCell<Option<Signal>>>,
}

impl WriteQueue {
    fn new(cx: &mut App) -> Self {
        let (jobs, mut requests) = mpsc::unbounded::<BoxFuture<'static, ()>>();
        let worker = cx.background_executor().spawn(async move {
            while let Some(request) = requests.next().await {
                request.await;
            }
        });
        let (quit, shutdown) = oneshot::channel();
        let mut drain = Some((quit, worker));
        cx.on_app_quit(move |cx| {
            // GPUI holds the App borrow throughout final shutdown. Finish disk
            // work even when foreground publication can no longer run.
            cx.global::<Store>().writes.jobs.close_channel();
            let drain = drain.take();
            async move {
                if let Some((quit, worker)) = drain {
                    // Fails only when the write worker has exited.
                    quit.send(()).ok();
                    worker.await;
                }
            }
        })
        .detach();
        Self {
            jobs,
            shutdown: shutdown.shared(),
            last: None,
            failed: Rc::default(),
            #[cfg(any(test, feature = "test-support"))]
            gate: Rc::default(),
        }
    }

    fn pending(&self) -> Option<Signal> {
        self.last
            .clone()
            .filter(|last| last.clone().now_or_never().is_none())
    }
}

/// Wait for publication and consume any I/O failure since the last completed drain.
/// A timeout drops the future without clearing the failure.
#[doc(hidden)]
pub fn pending_writes(cx: &App) -> Option<impl Future<Output = bool> + use<>> {
    let writes = &cx.try_global::<Store>()?.writes;
    let last = writes.pending();
    let failed = writes.failed.clone();
    (last.is_some() || failed.get()).then_some(async move {
        if let Some(last) = last {
            // A dropped sender means the write stopped; the failure flag is checked below.
            last.await.ok();
        }
        !failed.replace(false)
    })
}

pub(crate) fn record_write_failure(cx: &App) {
    cx.global::<Store>().writes.failed.set(true);
}

pub(crate) fn enqueue_write<R: Send + 'static>(
    cx: &mut App,
    span: tracing::Span,
    work: impl FnOnce() -> R + Send + 'static,
    complete: impl FnOnce(&mut App, R) -> crate::WriteOutcome + 'static,
) -> Task<crate::WriteOutcome> {
    enqueue(cx, span, work, complete, crate::WriteOutcome::Refused)
}

pub(crate) fn enqueue<R: Send + 'static, O: 'static>(
    cx: &mut App,
    span: tracing::Span,
    work: impl FnOnce() -> R + Send + 'static,
    complete: impl FnOnce(&mut App, R) -> O + 'static,
    refused: fn(crate::WriteRefusal) -> O,
) -> Task<O> {
    let stopped_write = move |failed: &Cell<bool>| {
        failed.set(true);
        log::warn!("settings write could not finish because the queue stopped");
        refused(crate::WriteRefusal::WriteFailed)
    };
    let queue = &mut cx.global_mut::<Store>().writes;
    #[cfg(any(test, feature = "test-support"))]
    let gate = queue.gate.borrow().clone();
    let shutdown = queue.shutdown.clone();
    let (send, result) = oneshot::channel();
    let (reply, outcome) = oneshot::channel();
    let (publish, published) = oneshot::channel();
    let published = published.shared();
    let last = published.clone();
    let failed = queue.failed.clone();
    let disk = async move {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(gate) = gate {
            // Dropping the test gate also unblocks the write.
            gate.await.ok();
        }
        work()
    }
    .instrument(span.clone())
    .with_current_subscriber();
    if queue
        .jobs
        .unbounded_send(
            async move {
                // The foreground may have gone away during shutdown.
                send.send(disk.await).ok();
                // Start the next request only after the previous snapshot is live.
                select(published, shutdown).await;
            }
            .boxed(),
        )
        .is_err()
    {
        return Task::ready(span.in_scope(|| stopped_write(&failed)));
    }
    queue.last = Some(last);

    let subscriber = tracing::dispatcher::get_default(Clone::clone);
    let completion_span = span.clone();
    let completion_failed = failed.clone();
    cx.spawn(async move |cx| {
        let saved = async move {
            match result.await {
                Ok(result) => cx.update(|cx| complete(cx, result)),
                Err(_) => stopped_write(&completion_failed),
            }
        }
        .instrument(completion_span)
        .with_subscriber(subscriber)
        .await;
        // The queue may have shut down and the caller may drop its task.
        publish.send(()).ok();
        reply.send(saved).ok();
    })
    .detach();
    cx.spawn(async move |_| {
        outcome
            .await
            .unwrap_or_else(|_| span.in_scope(|| stopped_write(&failed)))
    })
}

/// Holds writes submitted by a test until released or dropped.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub struct WriteGate {
    slot: Rc<RefCell<Option<Signal>>>,
    wait: Signal,
    _release: oneshot::Sender<()>,
}

#[cfg(any(test, feature = "test-support"))]
impl WriteGate {
    pub fn release(self, _cx: &mut App) {
        drop(self);
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Drop for WriteGate {
    fn drop(&mut self) {
        // Dropping the sender also releases jobs that cloned this signal.
        let mut slot = self.slot.borrow_mut();
        if slot
            .as_ref()
            .is_some_and(|current| current.ptr_eq(&self.wait))
        {
            *slot = None;
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn hold_writes(cx: &mut App) -> Option<WriteGate> {
    if !cx.is_test() || !is_initialized(cx) {
        return None;
    }
    let (send, wait) = oneshot::channel();
    let wait = wait.shared();
    let slot = cx.global::<Store>().writes.gate.clone();
    *slot.borrow_mut() = Some(wait.clone());
    Some(WriteGate {
        slot,
        wait,
        _release: send,
    })
}

/// Reads the user's settings file once, before sections are registered.
pub fn load(cx: &mut App, path: PathBuf) {
    let _group = tracing::info_span!("settings-load", path = %path.display()).entered();
    let store = cx.global_mut::<Store>();
    assert!(!store.loaded, "yard_settings::load runs once");
    store.loaded = true;
    let mut check = FileCheck::new(path.clone());
    let state = check
        .check()
        .expect("the first check always gives the state");
    store.path = Some(path);
    store.check = Some(check);
    let missing = matches!(state, FileState::Missing);
    if let Some(content) = read_content(cx, state) {
        if missing {
            tracing::debug!("no settings file");
        } else {
            tracing::debug!(sections = content.len(), "loaded");
        }
        cx.global_mut::<Store>().content = content;
    }
}

fn read_content(cx: &mut App, state: FileState) -> Option<Map<String, Value>> {
    let content = match state {
        FileState::Bytes(bytes) => match crate::edit::parse_object(&bytes) {
            Ok(content) => content,
            Err(reason) => {
                set_file_problem(cx, Some(FileProblem::Parse(reason)));
                log::warn!("the settings file cannot be read: {reason}");
                return None;
            }
        },
        FileState::Missing => Map::new(),
        FileState::Unreadable(reason) => {
            set_file_problem(cx, Some(FileProblem::Unreadable));
            log::warn!("the settings file cannot be read: {reason}");
            return None;
        }
    };
    set_file_problem(cx, None);
    Some(content)
}

#[cfg(test)]
fn read_file(path: &Path) -> Result<Option<Map<String, Value>>, String> {
    match std::fs::read(path) {
        Ok(bytes) => parse_content(&bytes).map(Some),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

pub(crate) fn parse_content(bytes: &[u8]) -> Result<Map<String, Value>, String> {
    crate::edit::parse_object(bytes).map_err(|error| error.to_string())
}

fn changed_sections(
    applied: &[(&'static str, Option<Value>)],
    content: &Map<String, Value>,
) -> Vec<(&'static str, Option<Value>)> {
    applied
        .iter()
        .filter(|(key, old)| content.get(*key) != old.as_ref())
        .map(|(key, _)| (*key, content.get(*key).cloned()))
        .collect()
}

fn apply<T: Settings>(content: &Map<String, Value>, cx: &mut App) -> Result<(), String> {
    warn_aliases::<T>(cx, content.get(T::KEY));
    let defaults = field_defaults(cx, T::KEY);
    let value = effective_section::<T>(content, cx, defaults)?.unwrap_or_default();
    cx.set_global(Section(value));
    cx.set_global(crate::schema::DescribedChanged);
    Ok(())
}

fn decode_section<T: Settings>(content: &Map<String, Value>) -> Result<Option<T>, String> {
    match content.get(T::KEY) {
        Some(value @ Value::Object(_)) => T::deserialize(value)
            .map(Some)
            .map_err(|_| "section fields do not match their expected types".into()),
        Some(_) => Err("the section is not a JSON object".into()),
        None => Ok(None),
    }
}

fn warn_aliases<T: Settings>(cx: &mut App, section: Option<&Value>) {
    let Some(fields) = section.and_then(Value::as_object) else {
        return;
    };
    for &(old, new) in T::FIELD_ALIASES {
        if fields.contains_key(old) {
            tracing::warn!(section = T::KEY, old, new, "deprecated settings field");
            if cx
                .global_mut::<Store>()
                .warned_aliases
                .insert((T::KEY, old))
            {
                log::warn!("section {} field {old} was renamed to {new}", T::KEY);
            }
        }
    }
}

fn current_name(aliases: FieldAliases, field: &str) -> &str {
    aliases
        .iter()
        .find_map(|&(old, new)| (old == field).then_some(new))
        .unwrap_or(field)
}

pub(crate) fn remove_aliases<T: Settings>(fields: &mut Map<String, Value>, field: &str) -> bool {
    let mut removed = false;
    for old in former_names(T::FIELD_ALIASES, field) {
        removed |= fields.shift_remove(old).is_some();
    }
    removed
}

/// Whether the startup snapshot locks this field. Safe before settings initialization.
pub fn is_managed(cx: &App, section: &str, field: &str) -> bool {
    cx.try_global::<Store>().is_some_and(|store| {
        let Some(locked) = store.policies.get(section).and_then(Value::as_object) else {
            return false;
        };
        let aliases = store
            .entries
            .iter()
            .find(|entry| entry.key == section)
            .map_or(&[][..], |entry| entry.aliases);
        locked.contains_key(current_name(aliases, field))
    })
}

/// Whether any field in the section is locked by the startup policy snapshot.
pub fn has_managed_fields(cx: &App, section: &str) -> bool {
    policy_fields(cx, section).is_some_and(|fields| !fields.is_empty())
}

// The loader lives in dev; the store and consumers use only this production seam.
#[allow(dead_code, reason = "the policy loader is under dev review")]
pub(crate) fn install_policies(cx: &mut App, policies: Map<String, Value>) -> bool {
    let store = cx.global_mut::<Store>();
    if store.policies_loaded {
        return false;
    }
    assert!(
        store.entries.is_empty(),
        "policies load before section registration"
    );
    store.policies_loaded = true;
    store.policies = policies;
    true
}

#[allow(dead_code, reason = "the policy loader is under dev review")]
pub(crate) fn policies_loaded(cx: &App) -> bool {
    cx.global::<Store>().policies_loaded
}

pub(crate) fn policy_fields(cx: &App, section: &str) -> Option<Map<String, Value>> {
    cx.try_global::<Store>()?
        .policies
        .get(section)
        .and_then(Value::as_object)
        .cloned()
}

// Check before cloning or invoking serde, which also recurse through the value.
fn bounded_value(value: &Value) -> bool {
    let mut pending = vec![(value, 0)];
    let mut steps = 4096usize;
    while let Some((value, depth)) = pending.pop() {
        if steps == 0 || depth > 128 {
            return false;
        }
        steps -= 1;
        match value {
            Value::Array(items) => {
                if items.len() > steps {
                    return false;
                }
                pending.extend(items.iter().map(|item| (item, depth + 1)));
            }
            Value::Object(items) => {
                if items.len() > steps {
                    return false;
                }
                pending.extend(items.values().map(|item| (item, depth + 1)));
            }
            _ => {}
        }
    }
    true
}

// Only sections opted in at first registration have defaults for per-field decoding.
pub(crate) fn field_defaults<'a>(cx: &'a App, key: &str) -> Option<&'a Value> {
    cx.try_global::<Store>()?
        .entries
        .iter()
        .find(|entry| entry.key == key)?
        .defaults
        .as_ref()
}

pub(crate) struct DecodedSection<T> {
    pub value: Result<T, ()>,
    pub invalid_fields: Vec<String>,
    // Over-budget fields are skipped, but cannot be diagnosed or repaired without serde.
    unbounded: Vec<String>,
}

impl<T> DecodedSection<T> {
    pub fn skipped(&self) -> impl Iterator<Item = &String> {
        self.invalid_fields.iter().chain(&self.unbounded)
    }
}

// Decode an effective copy. Only the caller's raw representation goes back to disk.
pub(crate) fn decode_with_policy<T: Settings>(
    fields: &Map<String, Value>,
    policy: Option<&Map<String, Value>>,
    defaults: Option<&Value>,
) -> DecodedSection<T> {
    let mut invalid_fields = Vec::new();
    let mut unbounded = Vec::new();
    let defaults = defaults
        .filter(|value| bounded_value(value))
        .and_then(Value::as_object);
    let mut base = defaults.cloned().unwrap_or_default();
    if let Some(policy) = policy {
        base.extend(policy.clone());
    }
    let mut merged = Value::Object(base);
    // Try fields independently against the same defaults, retaining their saved names for repair.
    let base = defaults.map(|_| merged.clone());
    for (saved, value) in fields {
        let key = current_name(T::FIELD_ALIASES, saved);
        if policy.is_some_and(|locked| locked.contains_key(key)) {
            continue;
        }
        if key != saved
            && (fields.contains_key(key)
                || former_names(T::FIELD_ALIASES, key).find(|old| fields.contains_key(*old))
                    != Some(saved.as_str()))
        {
            continue;
        }
        if let Some(base) = &base {
            if !bounded_value(value) {
                unbounded.push(saved.clone());
                continue;
            }
            let mut candidate = base.clone();
            candidate[key] = value.clone();
            if serde_json::from_value::<T>(candidate).is_err() {
                invalid_fields.push(saved.clone());
                continue;
            }
        }
        merged[key] = value.clone();
    }
    DecodedSection {
        value: serde_json::from_value(merged).map_err(|_| ()),
        invalid_fields,
        unbounded,
    }
}

fn effective_section<T: Settings>(
    content: &Map<String, Value>,
    cx: &App,
    defaults: Option<&Value>,
) -> Result<Option<T>, String> {
    let store = cx.global::<Store>();
    let policy = store.policies.get(T::KEY).and_then(Value::as_object);
    if defaults.is_none() && policy.is_none() && T::FIELD_ALIASES.is_empty() {
        return decode_section::<T>(content);
    }
    let empty = Map::new();
    let fields = match content.get(T::KEY) {
        Some(Value::Object(fields)) => fields,
        Some(_) => return Err("the section is not a JSON object".into()),
        None if policy.is_none() => return Ok(None),
        None => &empty,
    };
    let decoded = decode_with_policy::<T>(fields, policy, defaults);
    let skipped: Vec<_> = decoded.skipped().collect();
    if !skipped.is_empty() {
        log::warn!("section {} skipped fields: {skipped:?}", T::KEY);
    }
    decoded
        .value
        .map(Some)
        .map_err(|_| "section fields do not match their expected types".into())
}

/// Publishes a section's file value or defaults, keeping its first registration.
pub fn register<T: Settings>(cx: &mut App) {
    register_with_defaults::<T>(cx, None);
}

pub(crate) fn register_with_defaults<T: Settings>(cx: &mut App, defaults: Option<Value>) {
    let _group = tracing::info_span!("settings-register", section = T::KEY).entered();
    let store = cx
        .try_global::<Store>()
        .expect("yard_settings::init runs before a section is registered");
    let key = T::KEY;
    debug_assert!(
        T::FIELD_ALIASES
            .iter()
            .all(|&(_, target)| !T::FIELD_ALIASES.iter().any(|&(old, _)| old == target)),
        "section {key} has a chained or self-referencing field alias"
    );
    debug_assert!(
        T::FIELD_ALIASES
            .iter()
            .enumerate()
            .all(|(i, &(old, _))| !T::FIELD_ALIASES[..i]
                .iter()
                .any(|&(previous, _)| old == previous)),
        "section {key} has a duplicate former name"
    );
    if store.entries.iter().any(|entry| entry.key == key) {
        log::error!("section {key} is already registered");
        return;
    }
    let (value, from) = match effective_section::<T>(&store.content, cx, defaults.as_ref()) {
        Ok(Some(value)) => (value, "file"),
        Ok(None) => (T::default(), "defaults"),
        Err(reason) => {
            log::warn!("section {key} cannot be read: {reason}");
            // A malformed or inseparable section must still honor startup policy.
            let fallback = effective_section::<T>(&Map::new(), cx, defaults.as_ref())
                .ok()
                .flatten()
                .unwrap_or_default();
            (fallback, "defaults")
        }
    };
    let applied = store.content.get(key).cloned();
    warn_aliases::<T>(cx, applied.as_ref());
    cx.set_global(Section(value));
    cx.global_mut::<Store>().entries.push(Entry {
        key,
        aliases: T::FIELD_ALIASES,
        applied,
        defaults,
        apply: apply::<T>,
    });
    tracing::debug!(from, "registered");
}

/// Returns the published value of a registered section.
pub fn get<T: Settings>(cx: &App) -> &T {
    &cx.try_global::<Section<T>>()
        .unwrap_or_else(|| {
            panic!(
                "section {} is read before it is registered",
                std::any::type_name::<T>()
            )
        })
        .0
}

/// Returns a section only when its type has been registered.
pub fn try_get<T: Settings>(cx: &App) -> Option<&T> {
    cx.try_global::<Section<T>>().map(|section| &section.0)
}

/// Calls the callback whenever the section is published, until dropped.
pub fn observe<T: Settings>(
    cx: &mut App,
    on_change: impl FnMut(&mut App) + 'static,
) -> Subscription {
    cx.observe_global::<Section<T>>(on_change)
}

fn reload(cx: &mut App, path: &Path, state: FileState) {
    let _group = tracing::info_span!("settings-reload", path = %path.display()).entered();
    let Some(content) = read_content(cx, state) else {
        tracing::debug!(changed = 0, "reloaded");
        return;
    };
    apply_content(cx, content);
}

pub(crate) fn content_matches(cx: &App, content: &Map<String, Value>) -> bool {
    &cx.global::<Store>().content == content
}

pub(crate) fn apply_content(cx: &mut App, content: Map<String, Value>) {
    let applied: Vec<_> = cx
        .global::<Store>()
        .entries
        .iter()
        .map(|entry| (entry.key, entry.applied.clone()))
        .collect();
    let pending = changed_sections(&applied, &content);
    let mut changed = 0;
    for (key, value) in pending {
        let index = cx
            .global::<Store>()
            .entries
            .iter()
            .position(|entry| entry.key == key)
            .unwrap();
        let apply = cx.global::<Store>().entries[index].apply;
        let result = apply(&content, cx);
        let previous =
            std::mem::replace(&mut cx.global_mut::<Store>().entries[index].applied, value);
        match result {
            Ok(()) => {
                changed += 1;
                tracing::debug!(section = key, "changed");
            }
            Err(reason) => {
                let old = previous.as_ref().and_then(Value::as_object);
                let new = content.get(key).and_then(Value::as_object);
                let fields = old
                    .into_iter()
                    .chain(new)
                    .flat_map(Map::keys)
                    .filter(|name| {
                        old.and_then(|map| map.get(*name)) != new.and_then(|map| map.get(*name))
                    })
                    .map(String::as_str)
                    .collect::<BTreeSet<_>>();
                if fields.is_empty() {
                    log::warn!("section {key} cannot be read: {reason}");
                } else {
                    log::warn!(
                        "section {key} cannot be read: {reason} (changed fields: {fields:?})"
                    );
                }
            }
        }
    }
    cx.global_mut::<Store>().content = content;
    tracing::debug!(changed, "reloaded");
}

#[allow(dead_code, reason = "used by the write part while it is in dev")]
pub(crate) fn file_path(cx: &App) -> Option<PathBuf> {
    cx.try_global::<Store>()
        .and_then(|store| store.path.clone())
}

pub(crate) fn record_written_bytes(cx: &mut App, bytes: Vec<u8>) {
    #[cfg(any(test, feature = "test-support"))]
    {
        cx.default_global::<WriteCount>().0 += 1;
    }
    record_snapshot(cx, FileState::Bytes(bytes));
}

pub(crate) fn record_snapshot(cx: &mut App, state: FileState) {
    set_file_problem(cx, None);
    cx.global_mut::<Store>()
        .check
        .as_mut()
        .expect("the settings file is loaded before a write")
        .set_baseline(state);
}

#[allow(dead_code, reason = "used by the write part while it is in dev")]
pub(crate) fn is_registered(cx: &App, key: &str) -> bool {
    cx.try_global::<Store>()
        .is_some_and(|store| store.entries.iter().any(|entry| entry.key == key))
}

pub(crate) fn is_registered_type<T: Settings>(cx: &App) -> bool {
    cx.has_global::<Section<T>>()
}

/// Checks the loaded settings file once a second for the lifetime of the app.
pub fn watch(cx: &mut App) {
    let span = tracing::info_span!("settings-watch");
    let _group = span.enter();
    let store = cx.global_mut::<Store>();
    if store.watcher.is_some() {
        tracing::debug!("already watching");
        return;
    }
    let Some(path) = store.path.clone() else {
        tracing::debug!("no settings file to watch");
        return;
    };
    tracing::debug!("started");
    let task_span = span.clone();
    let watcher = cx.spawn(async move |cx| {
        async move {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let generation = cx.read_global::<Store, _>(|store, _| {
                    store
                        .check
                        .as_ref()
                        .expect("the settings file is loaded before watching")
                        .generation()
                });
                let read_path = path.clone();
                let state = cx
                    .background_executor()
                    .spawn(async move { read_file_state(&read_path) }.in_current_span())
                    .await;
                cx.update(|cx| {
                    // A check can finish between rename and publication.
                    if cx.global::<Store>().writes.pending().is_some() {
                        return;
                    }
                    let state = cx
                        .global_mut::<Store>()
                        .check
                        .as_mut()
                        .and_then(|check| check.commit_if_current(generation, state));
                    if let Some(state) = state {
                        reload(cx, &path, state);
                    }
                });
            }
        }
        .instrument(task_span)
        .await
    });
    cx.global_mut::<Store>().watcher = Some(watcher);
}

#[cfg(test)]
mod tests;

#[cfg(any(test, feature = "test-support"))]
#[derive(Default)]
struct WriteCount(usize);
#[cfg(any(test, feature = "test-support"))]
impl Global for WriteCount {}
/// Successful physical settings-file replacements in this application.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn debug_write_count(cx: &App) -> usize {
    cx.try_global::<WriteCount>().map_or(0, |count| count.0)
}
/// Saved user representation, independent of defaults and policy.
pub fn saved_section(cx: &App, section: &str) -> Option<Value> {
    saved_section_ref(cx, section).cloned()
}

pub(crate) fn saved_section_ref<'a>(cx: &'a App, section: &str) -> Option<&'a Value> {
    cx.global::<Store>().content.get(section)
}

/// Whether the application has initialized its settings store.
pub fn is_initialized(cx: &App) -> bool {
    cx.has_global::<Store>()
}
