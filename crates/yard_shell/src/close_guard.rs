//! Extension policy for closing a window or quitting the application.

use crate::{Extension, LastWindowPolicy, Prompt, save_queue::Drain, shell::CloseRequestHook};
use futures::{
    FutureExt,
    channel::oneshot,
    future::{Either, Shared, select},
};
use gpui::{
    AnyWeakEntity, AnyWindowHandle, App, AsyncApp, Context, Entity, Global, Subscription, Task,
    Window, WindowId,
};
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
    future::Future,
    rc::Rc,
    time::{Duration, Instant},
};
use tracing::Instrument as _;
use yard_ui::{Toast, ToastKind};

const MAX_QUIT_ROUNDS: usize = 8;
const WAIT_TOAST: &str = "close-wait";

/// The operation that requested permission to close a window.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CloseIntent {
    CloseWindow,
    Quit,
}

type PromptAnswer = Box<dyn FnOnce(Option<usize>, &mut Window, &mut App) -> CloseOutcome>;
type GuardCallback = Box<dyn Fn(CloseIntent, &mut Window, &mut App) -> CloseDecision>;
type Revision = Box<dyn Fn(&mut Window, &mut App) -> u64>;

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
struct GuardKey {
    extension: usize,
    view: Option<usize>,
}

struct GuardView {
    window: WindowId,
    entity: AnyWeakEntity,
    _release: Subscription,
}

struct Guard {
    owner: Extension,
    view: Option<GuardView>,
    callback: GuardCallback,
    revision: Option<Revision>,
}

impl Guard {
    fn applies_to(&self, id: WindowId) -> bool {
        self.view
            .as_ref()
            .is_none_or(|view| view.window == id && view.entity.is_upgradable())
    }
}

#[derive(Default)]
struct Allowances(BTreeMap<WindowId, BTreeMap<GuardKey, Option<u64>>>);

impl Allowances {
    fn revalidate(&mut self, round: usize, cx: &mut App) {
        let windows = cx.windows();
        self.0.retain(|id, allowed| {
            let Some(window) = windows.iter().find(|window| window.window_id() == *id) else {
                return false;
            };
            allowed.retain(|key, revision| {
                let Some(guard) = cx.global::<CloseGuards>().guards.get(key).cloned() else {
                    return false;
                };
                if !guard.applies_to(*id) {
                    return false;
                }
                let Some(read) = &guard.revision else {
                    return true;
                };
                let unchanged = window
                    .update(cx, |_, window, cx| Some(read(window, cx)) == *revision)
                    .unwrap_or(false);
                if !unchanged {
                    tracing::debug!(
                        window = id.as_u64(),
                        extension = guard.owner.name.as_str(),
                        round,
                        "revision changed"
                    );
                }
                unchanged
            });
            true
        });
    }

    fn allows(&self, id: WindowId, key: &GuardKey) -> bool {
        self.0
            .get(&id)
            .is_some_and(|allowed| allowed.contains_key(key))
    }

    fn complete(&self, id: WindowId, cx: &App) -> bool {
        cx.global::<CloseGuards>()
            .for_window(id)
            .all(|(key, _)| self.allows(id, key))
    }
}

/// An extension's initial response to a close request.
pub enum CloseDecision {
    Allow,
    Cancel,
    Prompt {
        prompt: Prompt,
        on_answer: PromptAnswer,
    },
    /// Waits until the task resolves. True allows the request to continue.
    Wait(Task<bool>),
}

impl CloseDecision {
    /// Shows a prompt and calls the handler with the chosen button index.
    /// A dismissed prompt cancels the request.
    pub fn prompt(
        prompt: Prompt,
        on_answer: impl FnOnce(Option<usize>, &mut Window, &mut App) -> CloseOutcome + 'static,
    ) -> Self {
        Self::Prompt {
            prompt,
            on_answer: Box::new(on_answer),
        }
    }
}

/// An extension's response to a prompt answer.
pub enum CloseOutcome {
    Allow,
    Cancel,
    /// Waits until the task resolves. True allows the request to continue.
    Wait(Task<bool>),
}

#[derive(Default)]
enum ClosePhase {
    #[default]
    Checking,
    Prompting(crate::prompt::PromptReadiness),
    Answered,
    Waiting(Rc<GuardWait>),
}

struct GuardWait {
    extension: String,
    intent: CloseIntent,
    after_answer: bool,
    has_shown_toast: Cell<bool>,
    proceed: Cell<Option<oneshot::Sender<()>>>,
    group: tracing::Span,
}

impl GuardWait {
    fn show(self: &Rc<Self>, window: &mut Window, cx: &mut App) {
        self.has_shown_toast.set(true);
        let _group = self.group.enter();
        tracing::debug!(extension = self.extension.as_str(), "still waiting");
        let (message, action) = match self.intent {
            CloseIntent::CloseWindow => (
                "yard_shell.close_wait.close",
                "yard_shell.close_wait.close_now",
            ),
            CloseIntent::Quit => (
                "yard_shell.close_wait.quit",
                "yard_shell.close_wait.quit_now",
            ),
        };
        let extension = self.extension.clone();
        let wait = Rc::downgrade(self);
        let toast = Toast::localized(ToastKind::Warning, move |cx| {
            yard_i18n::t_with(cx, message, &[("extension", &extension)])
        })
        .key(WAIT_TOAST)
        .localized_action(
            move |cx| yard_i18n::t(cx, action),
            move |_, _| {
                if let Some(wait) = wait.upgrade()
                    && let Some(sender) = wait.proceed.take()
                {
                    sender.send(()).ok(); // The task can finish in the same frame.
                }
            },
        );
        Extension::shell().show_toast(toast, window, cx);
    }
}

#[derive(Default)]
struct CloseAttempt {
    phase: ClosePhase,
    replay: bool,
}

#[derive(Default)]
struct CloseGuards {
    guards: BTreeMap<GuardKey, Rc<Guard>>,
    next_view: usize,
    attempts: BTreeMap<WindowId, CloseAttempt>,
    quitting: bool,
    quit_phase: Option<(WindowId, ClosePhase)>,
}

impl Global for CloseGuards {}

impl CloseGuards {
    fn for_window(&self, id: WindowId) -> impl Iterator<Item = (&GuardKey, &Rc<Guard>)> {
        self.guards
            .iter()
            .filter(move |(_, guard)| guard.applies_to(id))
    }

    fn end_quit(&mut self) {
        self.quitting = false;
        self.quit_phase = None;
    }

    fn end_attempt(&mut self, id: WindowId) -> bool {
        self.attempts
            .remove(&id)
            .is_some_and(|attempt| attempt.replay)
    }

    fn phase(&self, id: WindowId) -> Option<&ClosePhase> {
        if let Some((host, phase)) = &self.quit_phase
            && *host == id
        {
            return Some(phase);
        }
        self.attempts.get(&id).map(|attempt| &attempt.phase)
    }

    fn set_phase(&mut self, id: WindowId, phase: ClosePhase) {
        if let Some(attempt) = self.attempts.get_mut(&id) {
            attempt.phase = phase;
        } else if self.quitting {
            self.quit_phase = match phase {
                ClosePhase::Checking | ClosePhase::Answered => None,
                _ => Some((id, phase)),
            };
        }
    }
}

fn activate_pending_window(requested: Option<AnyWindowHandle>, cx: &mut App) {
    // Close and Quit may still hold the window that dispatched the request.
    cx.defer(move |cx| {
        let guards = cx.global::<CloseGuards>();
        for handle in cx.windows() {
            if requested.is_some_and(|target| target != handle) {
                continue;
            }
            let wait = match guards.phase(handle.window_id()) {
                Some(ClosePhase::Prompting(prompt)) if !prompt.is_ready() => None,
                Some(ClosePhase::Waiting(wait)) => Some(wait.clone()),
                _ => continue,
            };
            handle
                .update(cx, |_, window, cx| {
                    crate::activate_window(window, cx);
                    if let Some(wait) = wait {
                        wait.show(window, cx);
                    }
                })
                .ok(); // The host may have closed before dispatch finished.
            break;
        }
    });
}

#[derive(Default)]
struct EditedWindows(BTreeMap<WindowId, BTreeSet<String>>);

impl Global for EditedWindows {}

/// A pending application-wide check and its admission hold through the commit.
pub(crate) struct QuitCheck {
    pub(crate) allowed: Option<Task<bool>>,
    pub(crate) ready: Box<dyn Fn() -> bool>,
    pub(crate) finish: Box<dyn FnOnce(bool)>,
}

struct QuitCommit {
    ready: Box<dyn Fn() -> bool>,
    finish: Box<dyn FnOnce(bool)>,
    host: Option<PromptHost>,
}

struct PromptHost {
    window: AnyWindowHandle,
    closed: Shared<oneshot::Receiver<()>>,
    _subscription: Subscription,
}

impl PromptHost {
    fn new(window: AnyWindowHandle, cx: &mut App) -> Self {
        let (sender, receiver) = oneshot::channel();
        let mut sender = Some(sender);
        let subscription = cx.on_window_closed(move |cx, id| {
            if id == window.window_id()
                && let Some(sender) = sender.take()
            {
                if cx.windows().is_empty() {
                    cx.set_global(LostLastWindowPrompt);
                }
                // Fails only when the caller stopped waiting.
                sender.send(()).ok();
            }
        });
        Self {
            window,
            closed: receiver.shared(),
            _subscription: subscription,
        }
    }
}

impl QuitCommit {
    async fn while_host_open<T>(&self, work: impl Future<Output = T>) -> Option<T> {
        match &self.host {
            Some(host) => match select(host.closed.clone(), Box::pin(work)).await {
                Either::Right((result, _)) => Some(result),
                Either::Left(_) => None,
            },
            None => Some(work.await),
        }
    }

    fn ready(&self, cx: &App) -> bool {
        self.host
            .as_ref()
            .is_none_or(|host| cx.windows().contains(&host.window))
            && (self.ready)()
    }
}

type BeginQuitCheck = fn(Option<AnyWindowHandle>, bool, &mut App) -> Option<QuitCheck>;

#[derive(Clone, Copy)]
struct QuitCheckHook {
    has_work: fn(&App) -> bool,
    begin: BeginQuitCheck,
}

impl Global for QuitCheckHook {}

#[allow(
    dead_code,
    reason = "the optional background jobs part installs this hook"
)]
pub(crate) fn install_quit_check(cx: &mut App, has_work: fn(&App) -> bool, begin: BeginQuitCheck) {
    cx.default_global::<CloseGuards>();
    cx.set_global(QuitCheckHook { has_work, begin });
    cx.set_global(CloseRequestHook { close_window, quit });
}

fn begin_quit_check(
    window: Option<AnyWindowHandle>,
    last_window: bool,
    cx: &mut App,
) -> Option<(Option<Task<bool>>, QuitCommit)> {
    let hook = *cx.try_global::<QuitCheckHook>()?;
    let QuitCheck {
        allowed,
        ready,
        finish,
    } = (hook.begin)(window, last_window, cx)?;
    let host = allowed
        .as_ref()
        .and(window)
        .map(|window| PromptHost::new(window, cx));
    Some((
        allowed,
        QuitCommit {
            ready,
            finish,
            host,
        },
    ))
}

fn has_quit_work(cx: &App) -> bool {
    cx.try_global::<QuitCheckHook>()
        .is_some_and(|hook| (hook.has_work)(cx))
}

// A window check can retain a snapshot until commit. Dropping it settles any veto.
type FinishWindowCheck = Box<dyn FnOnce(Option<&App>)>;

pub(crate) struct WindowCloseReady {
    pub(crate) ready: Box<dyn Fn(&App) -> bool>,
    pub(crate) finish: Option<FinishWindowCheck>,
}

impl WindowCloseReady {
    fn commit(mut self, cx: &App) {
        if let Some(finish) = self.finish.take() {
            finish(Some(cx));
        }
    }
}

impl Drop for WindowCloseReady {
    fn drop(&mut self) {
        if let Some(finish) = self.finish.take() {
            finish(None);
        }
    }
}

type BeginWindowCheck = fn(AnyWindowHandle, &mut App) -> Task<Option<WindowCloseReady>>;

#[derive(Clone, Copy)]
struct WindowCheckHook {
    begin: BeginWindowCheck,
    is_edited: fn(WindowId, &App) -> bool,
}

impl Global for WindowCheckHook {}

#[allow(dead_code, reason = "the optional documents part installs this hook")]
pub(crate) fn install_window_check(
    cx: &mut App,
    begin: BeginWindowCheck,
    is_edited: fn(WindowId, &App) -> bool,
) {
    cx.default_global::<CloseGuards>();
    cx.set_global(WindowCheckHook { begin, is_edited });
    cx.set_global(CloseRequestHook { close_window, quit });
}

fn check_window_edited(id: WindowId, cx: &App) -> bool {
    cx.try_global::<WindowCheckHook>()
        .is_some_and(|hook| (hook.is_edited)(id, cx))
}

fn window_close_ready(id: WindowId, ready: Option<&WindowCloseReady>, cx: &App) -> bool {
    match ready {
        Some(ready) => (ready.ready)(cx),
        None => !check_window_edited(id, cx),
    }
}

// The window drained while it was still a prompt host. A job hook may
// additionally hold admission until startup decides whether to quit.
struct PendingLastWindow {
    window: WindowId,
    commit: Option<QuitCommit>,
}

impl Global for PendingLastWindow {}

struct LostLastWindowPrompt;

impl Global for LostLastWindowPrompt {}

type OnWindowOpenSettled = Rc<dyn Fn(&mut App)>;

#[derive(Default)]
struct PendingWindowOpens {
    count: usize,
    main: std::sync::Arc<futures::lock::Mutex<()>>,
    on_settled: Option<OnWindowOpenSettled>,
    waiters: Vec<oneshot::Sender<()>>,
}

impl Global for PendingWindowOpens {}

/// Reserve main placement before yielding. Only windowless contenders wait,
/// and they recheck after the owner finishes its retries and fallback. The
/// lock is independent of the pending count, which includes the waiters.
#[doc(hidden)]
pub fn with_main_window_reservation<T: 'static>(
    cx: &mut App,
    open: impl FnOnce(&mut App, bool) -> Task<T> + 'static,
) -> Task<T> {
    if !cx.windows().is_empty() {
        return open(cx, false);
    }
    let pending = begin_window_open(cx);
    let span = tracing::Span::current();
    let lock = cx.global::<PendingWindowOpens>().main.clone();
    let start = match lock.try_lock_owned() {
        Some(reservation) => Ok((Some(reservation), open(cx, true))),
        None => Err(open),
    };
    cx.spawn(async move |cx| {
        async move {
            let (reservation, task) = match start {
                Ok(started) => started,
                Err(open) => {
                    let guard = lock.lock_owned().await;
                    cx.update(|cx| {
                        let main = cx.windows().is_empty();
                        (main.then_some(guard), open(cx, main))
                    })
                }
            };
            let result = task.await;
            drop(reservation);
            cx.update(|cx| pending.settle(cx));
            result
        }
        .instrument(span)
        .await
    })
}

/// Tracks one window open currently in flight so `last_window_closed` waits
/// until every YARD-initiated open has settled before deciding to quit.
pub struct PendingWindowOpen {
    settled: bool,
    app: AsyncApp,
}

impl PendingWindowOpen {
    /// Marks this window open settled immediately and notifies any waiting
    /// last-window decision once the count reaches zero.
    pub fn settle(mut self, cx: &mut App) {
        self.settled = true;
        settle_pending_window_open(cx);
    }
}

impl Drop for PendingWindowOpen {
    fn drop(&mut self) {
        if !self.settled {
            let span = tracing::Span::current();
            self.app
                .spawn(async move |cx| {
                    span.in_scope(|| cx.update(settle_pending_window_open));
                })
                .detach();
        }
    }
}

/// Registers one YARD-initiated window open as pending until the returned
/// guard is settled or dropped.
pub fn begin_window_open(cx: &mut App) -> PendingWindowOpen {
    let state = cx.default_global::<PendingWindowOpens>();
    state.count += 1;
    let pending = state.count;
    tracing::debug!(pending, "window open registered");
    PendingWindowOpen {
        settled: false,
        app: cx.to_async(),
    }
}

/// Whether at least one YARD-initiated window open is currently pending.
pub fn has_pending_window_open(cx: &App) -> bool {
    cx.try_global::<PendingWindowOpens>()
        .is_some_and(|state| state.count > 0)
}

/// Records that `last_window_closed` is waiting for pending window opens to
/// settle. Returns `true` when at least one open is pending (and `on_settled`
/// will be called once the last one settles).
pub fn wait_for_pending_window_open(cx: &mut App, on_settled: impl Fn(&mut App) + 'static) -> bool {
    let Some(state) = cx.try_global::<PendingWindowOpens>() else {
        return false;
    };
    if state.count == 0 {
        return false;
    }
    let state = cx.global_mut::<PendingWindowOpens>();
    state.on_settled = Some(Rc::new(on_settled));
    true
}

/// Returns a receiver that resolves once every currently pending window open
/// has settled, or `None` when no open is pending.
pub fn pending_window_opens_settled(cx: &mut App) -> Option<oneshot::Receiver<()>> {
    if !has_pending_window_open(cx) {
        return None;
    }
    let (tx, rx) = oneshot::channel();
    cx.global_mut::<PendingWindowOpens>().waiters.push(tx);
    Some(rx)
}

pub(crate) async fn wait_for_window_opens(cx: &mut AsyncApp) {
    while let Some(wait) = cx.update(pending_window_opens_settled) {
        // Fails only when the sender dropped before settling.
        wait.await.ok();
    }
}

fn settle_pending_window_open(cx: &mut App) {
    let Some(state) = cx.try_global::<PendingWindowOpens>() else {
        return;
    };
    if state.count == 0 {
        return;
    }
    let (notify, waiters) = {
        let state = cx.global_mut::<PendingWindowOpens>();
        state.count -= 1;
        let pending = state.count;
        tracing::debug!(pending, "window open settled");
        if pending == 0 {
            let waiters = std::mem::take(&mut state.waiters);
            (state.on_settled.take(), waiters)
        } else {
            (None, Vec::new())
        }
    };
    for waiter in waiters {
        // Fails only when the caller stopped waiting.
        waiter.send(()).ok();
    }
    if let Some(on_settled) = notify {
        on_settled(cx);
    }
}

/// Whether the startup close observer needs to settle a last-window attempt.
pub fn last_window_close_pending(cx: &App) -> bool {
    cx.has_global::<PendingLastWindow>()
}

pub(super) fn closing_after_drain(cx: &App, id: WindowId) -> bool {
    cx.try_global::<PendingLastWindow>()
        .is_some_and(|pending| pending.window == id)
}

/// Resolves the admission hold at the application's deferred last-window decision.
pub fn finish_last_window_close(
    will_quit: bool,
    cx: &mut App,
    quit: impl FnOnce(&mut App),
) -> bool {
    let host_lost = cx.has_global::<LostLastWindowPrompt>();
    if host_lost {
        cx.remove_global::<LostLastWindowPrompt>();
    }
    let will_quit = will_quit && !host_lost;
    if last_window_close_pending(cx) {
        let PendingLastWindow { commit, .. } = cx.remove_global();
        let allowed = will_quit
            && commit
                .as_ref()
                .map_or_else(|| !has_quit_work(cx), |commit| (commit.ready)());
        if allowed {
            quit(cx);
        } else {
            crate::session::layout_changed(cx);
        }
        if let Some(commit) = commit {
            (commit.finish)(allowed);
            cx.global_mut::<CloseGuards>().end_quit();
        }
        allowed
    } else {
        // A close may have begun under a resident policy, or a release callback
        // may have offered work before the application decided to exit.
        let allowed = will_quit && !has_quit_work(cx);
        if allowed {
            quit(cx);
        }
        allowed
    }
}

fn is_last_window_quit(window: AnyWindowHandle, cx: &App) -> bool {
    cx.windows() == [window] && last_window_policy_quits(cx)
}

/// Whether closing the last window currently requests an application quit.
pub fn last_window_policy_quits(cx: &App) -> bool {
    !crate::has_keep_alive(cx)
        && match crate::last_window_policy(cx) {
            LastWindowPolicy::PlatformDefault => !cfg!(target_os = "macos"),
            LastWindowPolicy::Quit => true,
            LastWindowPolicy::KeepAlive => false,
        }
}

impl Extension {
    /// Registers this extension's guard for window close and application quit.
    pub fn on_close_request(
        &self,
        cx: &mut App,
        guard: impl Fn(CloseIntent, &mut Window, &mut App) -> CloseDecision + 'static,
    ) {
        self.register_close_guard(cx, None, Box::new(guard));
    }

    /// Registers a guard whose allowance protects the revision read before it runs.
    /// The revision must change whenever the work protected by the guard changes.
    pub fn on_close_request_with_revision(
        &self,
        cx: &mut App,
        revision: impl Fn(&mut Window, &mut App) -> u64 + 'static,
        guard: impl Fn(CloseIntent, &mut Window, &mut App) -> CloseDecision + 'static,
    ) {
        self.register_close_guard(cx, Some(Box::new(revision)), Box::new(guard));
    }

    fn register_close_guard(
        &self,
        cx: &mut App,
        revision: Option<Revision>,
        callback: GuardCallback,
    ) {
        let extension = self.name.as_str();
        let _group = tracing::info_span!("close-guard-register", extension).entered();
        let key = GuardKey {
            extension: self.registration_order(cx),
            view: None,
        };
        let guards = cx.default_global::<CloseGuards>();
        if guards.guards.contains_key(&key) {
            log::error!("extension {extension} already has a close guard");
            return;
        }
        self.insert_close_guard(key, None, revision, callback, cx);
    }

    /// Asks this view before its window closes or the application quits.
    /// The guard ends with the view or its window.
    pub fn on_view_close_request<V: 'static>(
        &self,
        view: &Entity<V>,
        window: &mut Window,
        cx: &mut App,
        revision: impl Fn(&V, &App) -> u64 + 'static,
        guard: impl Fn(&mut V, CloseIntent, &mut Window, &mut Context<V>) -> CloseDecision + 'static,
    ) {
        let extension = self.name.as_str();
        let _group = tracing::info_span!("close-guard-register", extension, view = true).entered();
        let window = window.window_handle().window_id();
        let order = self.registration_order(cx);
        let guards = cx.default_global::<CloseGuards>();
        if guards.guards.values().any(|guard| {
            guard.view.as_ref().is_some_and(|registered| {
                registered.window == window && registered.entity.entity_id() == view.entity_id()
            })
        }) {
            log::error!("extension {extension} requested a second close guard for the same view");
            return;
        }
        let key = GuardKey {
            extension: order,
            view: Some(guards.next_view),
        };
        guards.next_view += 1;
        if guards.next_view == 1 {
            cx.on_window_closed(|cx, id| {
                cx.global_mut::<CloseGuards>()
                    .guards
                    .retain(|_, guard| guard.view.as_ref().is_none_or(|view| view.window != id));
            })
            .detach();
        }
        let registered = GuardView {
            window,
            entity: view.downgrade().into(),
            _release: cx.observe_release(view, move |_, cx| {
                cx.global_mut::<CloseGuards>().guards.remove(&key);
            }),
        };
        let reader = view.downgrade();
        let view = view.downgrade();
        self.insert_close_guard(
            key,
            Some(registered),
            Some(Box::new(move |_, cx| {
                reader
                    .upgrade()
                    .map_or(0, |view| revision(view.read(cx), cx))
            })),
            Box::new(move |intent, window, cx| {
                view.update(cx, |view, cx| guard(view, intent, window, cx))
                    .unwrap_or(CloseDecision::Allow)
            }),
            cx,
        );
    }

    fn insert_close_guard(
        &self,
        key: GuardKey,
        view: Option<GuardView>,
        revision: Option<Revision>,
        callback: GuardCallback,
        cx: &mut App,
    ) {
        let guards = cx.global_mut::<CloseGuards>();
        guards.guards.insert(
            key,
            Rc::new(Guard {
                owner: self.clone(),
                view,
                revision,
                callback,
            }),
        );
        tracing::debug!("registered");
        if guards.guards.len() == 1 {
            cx.set_global(CloseRequestHook { close_window, quit });
        }
    }

    /// Marks a window edited on behalf of this extension. The native
    /// indicator on macOS reflects the combined state of all extensions.
    pub fn set_window_edited(&self, window: &mut Window, edited: bool, cx: &mut App) {
        let id = window.window_handle().window_id();
        let extension = self.name.as_str();
        let _group =
            tracing::info_span!("window-edited", window = id.as_u64(), extension, edited).entered();
        let was_edited = is_window_edited(window, cx);
        if edited {
            if !cx.has_global::<EditedWindows>() {
                cx.on_window_closed(|cx, id| {
                    cx.global_mut::<EditedWindows>().0.remove(&id);
                })
                .detach();
            }
            cx.default_global::<EditedWindows>()
                .0
                .entry(id)
                .or_default()
                .insert(self.name.clone());
        } else if cx.has_global::<EditedWindows>()
            && let Entry::Occupied(mut entry) = cx.global_mut::<EditedWindows>().0.entry(id)
        {
            entry.get_mut().remove(extension);
            if entry.get().is_empty() {
                entry.remove();
            }
        }
        let window_edited = is_window_edited(window, cx);
        if window_edited == was_edited {
            tracing::trace!(window_edited, "unchanged");
        } else {
            window.set_window_edited(window_edited);
            tracing::debug!(window_edited, "changed");
        }
    }
}

/// Reads the combined edited state for a window.
pub fn is_window_edited(window: &Window, cx: &App) -> bool {
    window_edited(window.window_handle().window_id(), cx)
}

pub(crate) fn window_edited(id: WindowId, cx: &App) -> bool {
    cx.try_global::<EditedWindows>()
        .is_some_and(|windows| windows.0.contains_key(&id))
        || check_window_edited(id, cx)
}

fn window_group(window: AnyWindowHandle, intent: CloseIntent) -> tracing::Span {
    tracing::info_span!(
        "window-close-request",
        window = window.window_id().as_u64(),
        intent = ?intent
    )
}

pub(super) fn close_window(window: AnyWindowHandle, cx: &mut App) {
    cx.default_global::<CloseGuards>();
    let id = window.window_id();
    let intent = CloseIntent::CloseWindow;
    let guards = cx.global::<CloseGuards>();
    let mut guarded = guards.attempts.contains_key(&id)
        || guards.for_window(id).next().is_some()
        || check_window_edited(id, cx)
        || (is_last_window_quit(window, cx) && has_quit_work(cx));
    let group = if guarded {
        window_group(window, intent)
    } else {
        tracing::info_span!("window-close-request", window = id.as_u64())
    };
    let guards = cx.global_mut::<CloseGuards>();
    if guards.quitting {
        group.in_scope(|| tracing::info!("already in progress"));
        activate_pending_window(Some(window), cx);
        return;
    }
    if guarded {
        match guards.attempts.entry(id) {
            Entry::Vacant(entry) => {
                entry.insert(CloseAttempt::default());
            }
            Entry::Occupied(mut entry) => {
                let attempt = entry.get_mut();
                attempt.replay = match &attempt.phase {
                    ClosePhase::Checking => false,
                    ClosePhase::Prompting(prompt) => prompt.is_ready(),
                    ClosePhase::Answered => true,
                    ClosePhase::Waiting(wait) => wait.after_answer,
                };
                group.in_scope(|| tracing::info!("already in progress"));
                activate_pending_window(Some(window), cx);
                return;
            }
        }
    }
    group.in_scope(|| tracing::debug!("close requested"));
    cx.spawn(async move |cx| {
        async move {
            let mut allowances = Allowances::default();
            let mut check_finished: Option<QuitCommit> = None;
            let mut ready = None;
            for round in 1..=MAX_QUIT_ROUNDS {
                let result = if guarded {
                    run_guards(window, intent, &mut allowances, round, ready.take(), cx).await
                } else {
                    GuardResult::Allowed(None)
                };
                ready = match result {
                    GuardResult::Allowed(ready) => ready,
                    _ => break,
                };
                let mut drained = false;
                let check = loop {
                    let step = cx.update(|cx| {
                        allowances.revalidate(round, cx);
                        if !allowances.complete(id, cx) {
                            return QuitStep::CheckWindows(vec![window]);
                        }
                        if !window_close_ready(id, ready.as_ref(), cx) {
                            return QuitStep::Cancelled;
                        }
                        if is_last_window_quit(window, cx) {
                            if check_finished.is_none() && cx.global::<CloseGuards>().quitting {
                                return QuitStep::Cancelled;
                            }
                            if let Some(wait) = pending_window_opens_settled(cx) {
                                return QuitStep::WaitOpens(wait);
                            }
                            if check_finished.is_none()
                                && let Some((allowed, commit)) =
                                    begin_quit_check(Some(window), true, cx)
                            {
                                cx.global_mut::<CloseGuards>().quitting = true;
                                if let Some(allowed) = allowed {
                                    return QuitStep::CheckApp(allowed, commit);
                                }
                                check_finished = Some(commit);
                            }
                            if check_finished
                                .as_ref()
                                .is_some_and(|commit| !commit.ready(cx))
                            {
                                return QuitStep::Cancelled;
                            }
                            if !drained
                                && (check_finished.is_some() || crate::save_queue::has_saves(cx))
                            {
                                return QuitStep::Drain;
                            }
                        }
                        QuitStep::Committed
                    });
                    // Keep the last window available for prompts and recheck after each wait.
                    match step {
                        QuitStep::WaitOpens(wait) => {
                            // Fails only when the sender dropped before settling.
                            wait.await.ok();
                            drained = false;
                        }
                        QuitStep::CheckApp(allowed, commit) => {
                            let allowed = commit.while_host_open(allowed).await == Some(true);
                            check_finished = Some(commit);
                            if !allowed {
                                break QuitStep::Cancelled;
                            }
                        }
                        QuitStep::Drain => {
                            let Some(drain) = cx.update(Drain::begin) else {
                                break QuitStep::Cancelled;
                            };
                            // Even without a job hook, keep the last window available
                            // for Retry until the drain or its prompt settles.
                            let host = cx.update(|cx| {
                                cx.global_mut::<CloseGuards>().quitting = true;
                                PromptHost::new(window, cx)
                            });
                            let saved = matches!(
                                select(host.closed.clone(), Box::pin(drain.run(cx))).await,
                                Either::Right((true, _))
                            );
                            if check_finished.is_none() {
                                cx.update(|cx| cx.global_mut::<CloseGuards>().end_quit());
                            }
                            if !saved {
                                break QuitStep::Cancelled;
                            }
                            drained = true;
                        }
                        _ => break step,
                    }
                };
                if matches!(check, QuitStep::Cancelled) {
                    break;
                }
                let complete = cx.update(|cx| {
                    allowances.revalidate(round, cx);
                    if !allowances.complete(id, cx) {
                        if !guarded {
                            // A guard may arrive during the last-window drain, while this
                            // attempt already holds admission for background jobs.
                            let guards = cx.global_mut::<CloseGuards>();
                            let Entry::Vacant(entry) = guards.attempts.entry(id) else {
                                return true;
                            };
                            entry.insert(CloseAttempt::default());
                            guarded = true;
                        }
                        return false;
                    }
                    // Close observers may dispatch Quit as soon as the window is removed.
                    cx.global_mut::<CloseGuards>().end_attempt(id);
                    if let Some(commit) = check_finished.take() {
                        if commit.ready(cx) && window_close_ready(id, ready.as_ref(), cx) {
                            remove_last_window(window, ready.take(), Some(commit), cx);
                        } else {
                            (commit.finish)(false);
                            cx.global_mut::<CloseGuards>().end_quit();
                        }
                    } else if drained && is_last_window_quit(window, cx) {
                        remove_last_window(window, ready.take(), None, cx);
                    } else {
                        remove_window(window, ready.take(), cx);
                    }
                    true
                });
                if complete {
                    return;
                }
                if round == MAX_QUIT_ROUNDS {
                    tracing::info!("windows keep changing");
                }
            }
            cx.update(|cx| {
                let replay = cx.global_mut::<CloseGuards>().end_attempt(id);
                if let Some(commit) = check_finished {
                    (commit.finish)(false);
                    cx.global_mut::<CloseGuards>().end_quit();
                }
                if replay && !cx.global::<CloseGuards>().quitting && cx.windows().contains(&window)
                {
                    close_window(window, cx);
                }
            });
        }
        .instrument(group)
        .await;
    })
    .detach();
}

fn remove_last_window(
    window: AnyWindowHandle,
    ready: Option<WindowCloseReady>,
    mut commit: Option<QuitCommit>,
    cx: &mut App,
) {
    // The deliberate removal ends the host obligation. Startup owns the
    // admission hold until its deferred last-window decision.
    if let Some(commit) = &mut commit {
        commit.host = None;
    }
    cx.set_global(PendingLastWindow {
        window: window.window_id(),
        commit,
    });
    if !remove_window(window, ready, cx) {
        finish_last_window_close(false, cx, |_| {});
    }
}

fn remove_window(handle: AnyWindowHandle, ready: Option<WindowCloseReady>, cx: &mut App) -> bool {
    let removed = handle
        .update(cx, |_, window, cx| {
            tracing::debug!("removing the window");
            if let Some(ready) = ready {
                ready.commit(cx);
            }
            crate::shell::pages::close_window(window, cx);
            window.remove_window();
        })
        .is_ok();
    if !removed {
        tracing::debug!("already closed");
    }
    removed
}

fn quit(cx: &mut App) {
    let mut windows = cx.windows();
    let guards = cx.global::<CloseGuards>();
    if !guards.quitting
        && guards.attempts.is_empty()
        && !crate::save_queue::has_saves(cx)
        && !has_quit_work(cx)
        && !windows.iter().any(|window| {
            let id = window.window_id();
            guards.for_window(id).next().is_some() || check_window_edited(id, cx)
        })
    {
        // Release the dispatching window before visiting every window.
        cx.defer(|cx| crate::prepare_to_quit(cx, crate::shell::quit_after_saving));
        return;
    }
    let group = tracing::info_span!("app-quit", windows = windows.len());
    if guards.quitting {
        group.in_scope(|| tracing::info!("already in progress"));
        activate_pending_window(None, cx);
        return;
    }
    if !guards.attempts.is_empty() {
        group.in_scope(|| tracing::info!("a close is in progress"));
        activate_pending_window(None, cx);
        return;
    }
    let Some(drain) = Drain::begin(cx) else {
        group.in_scope(|| tracing::info!("already in progress"));
        return;
    };
    cx.global_mut::<CloseGuards>().quitting = true;
    #[allow(
        clippy::disallowed_methods,
        reason = "application quit checks windows starting with the active window"
    )]
    let active = cx.active_window();
    windows.sort_by_key(|&window| Some(window) != active);
    cx.spawn(async move |cx| {
        async move {
            let intent = CloseIntent::Quit;
            let mut checked = BTreeMap::new();
            let mut allowances = Allowances::default();
            let mut round = 1;
            let mut drained = false;
            let mut check_finished: Option<QuitCommit> = None;
            'pass: loop {
                tracing::debug!(round, windows = windows.len(), "checking windows");
                for window in windows {
                    // A started guard wait must finish even if the app prompt host closes.
                    let ready = checked.remove(&window.window_id()).flatten();
                    let result = run_guards(window, intent, &mut allowances, round, ready, cx)
                        .instrument(window_group(window, intent))
                        .await;
                    let ready = match result {
                        GuardResult::Allowed(ready) => ready,
                        GuardResult::WindowClosed => None,
                        _ => break 'pass,
                    };
                    checked.insert(window.window_id(), ready);
                }
                let next = cx.update(|cx| {
                    if let Some(wait) = pending_window_opens_settled(cx) {
                        return QuitStep::WaitOpens(wait);
                    }
                    let mut windows = cx.windows();
                    #[allow(
                        clippy::disallowed_methods,
                        reason = "application quit checks remaining windows starting with the active window"
                    )]
                    let active = cx.active_window();
                    windows.sort_by_key(|&window| Some(window) != active);
                    let host = windows.first().copied();
                    allowances.revalidate(round, cx);
                    checked.retain(|id, _| windows.iter().any(|window| window.window_id() == *id));
                    windows.retain(|window| {
                        !checked.contains_key(&window.window_id())
                            || !allowances.complete(window.window_id(), cx)
                    });
                    if !windows.is_empty() {
                        return QuitStep::CheckWindows(windows);
                    }
                    if !checked
                        .iter()
                        .all(|(&id, ready)| window_close_ready(id, ready.as_ref(), cx))
                    {
                        return QuitStep::Cancelled;
                    }
                    if check_finished.is_none()
                        && let Some((Some(allowed), commit)) = begin_quit_check(host, false, cx)
                    {
                        return QuitStep::CheckApp(allowed, commit);
                    }
                    if check_finished
                        .as_ref()
                        .is_some_and(|commit| !commit.ready(cx))
                    {
                        return QuitStep::Cancelled;
                    }
                    if !drained {
                        return QuitStep::Drain;
                    }
                    for ready in std::mem::take(&mut checked).into_values().flatten() {
                        ready.commit(cx);
                    }
                    crate::shell::quit_after_saving(cx);
                    if let Some(commit) = check_finished.take() {
                        (commit.finish)(true);
                    }
                    cx.global_mut::<CloseGuards>().end_quit();
                    QuitStep::Committed
                });
                match next {
                    QuitStep::Committed => return,
                    QuitStep::Cancelled => break,
                    QuitStep::Drain => {
                        if !drain.run(cx).await {
                            break;
                        }
                        drained = true;
                        windows = Vec::new();
                    }
                    QuitStep::CheckWindows(unchecked) => {
                        drained = false;
                        if round == MAX_QUIT_ROUNDS {
                            if unchecked
                                .iter()
                                .any(|window| checked.contains_key(&window.window_id()))
                            {
                                tracing::info!("windows keep changing");
                            } else {
                                tracing::info!("windows keep opening");
                            }
                            break;
                        }
                        round += 1;
                        windows = unchecked;
                    }
                    QuitStep::WaitOpens(wait) => {
                        // Fails only when the sender dropped before settling.
                        wait.await.ok();
                        drained = false;
                        windows = Vec::new();
                    }
                    QuitStep::CheckApp(allowed, commit) => {
                        let allowed = commit.while_host_open(allowed).await == Some(true);
                        check_finished = Some(commit);
                        if !allowed {
                            break;
                        }
                        drained = false;
                        // A new window may have opened while the app check was waiting.
                        windows = Vec::new();
                    }
                }
            }
            cx.update(|cx| {
                if let Some(QuitCommit { finish, .. }) = check_finished {
                    finish(false);
                }
                cx.global_mut::<CloseGuards>().end_quit();
                tracing::info!("cancelled");
            });
        }
        .instrument(group)
        .await;
    })
    .detach();
}

enum QuitStep {
    Drain,
    CheckWindows(Vec<AnyWindowHandle>),
    CheckApp(Task<bool>, QuitCommit),
    WaitOpens(oneshot::Receiver<()>),
    Committed,
    Cancelled,
}

enum GuardResult {
    Allowed(Option<WindowCloseReady>),
    Cancelled,
    WindowClosed,
}

async fn run_guards(
    window: AnyWindowHandle,
    intent: CloseIntent,
    allowances: &mut Allowances,
    round: usize,
    ready: Option<WindowCloseReady>,
    cx: &mut AsyncApp,
) -> GuardResult {
    let result = evaluate_guards(window, intent, allowances, round, ready, cx).await;
    if matches!(result, GuardResult::WindowClosed) {
        tracing::debug!("already closed");
    }
    result
}

async fn evaluate_guards(
    window: AnyWindowHandle,
    intent: CloseIntent,
    allowances: &mut Allowances,
    round: usize,
    ready: Option<WindowCloseReady>,
    cx: &mut AsyncApp,
) -> GuardResult {
    let check = cx.update(|cx| {
        if ready.is_some() {
            return None;
        }
        let hook = *cx.try_global::<WindowCheckHook>()?;
        (hook.is_edited)(window.window_id(), cx).then(|| (hook.begin)(window, cx))
    });
    let ready = if let Some(check) = check {
        let ready = check.await;
        cx.update(|cx| allowances.revalidate(round, cx));
        if !cx.update(|cx| cx.windows().contains(&window)) {
            return GuardResult::WindowClosed;
        }
        let Some(ready) = ready else {
            return GuardResult::Cancelled;
        };
        Some(ready)
    } else {
        ready
    };
    let id = window.window_id();
    // A guard can create another view. Leave those registrations to the next bounded round.
    let next_view = cx.update(|cx| cx.global::<CloseGuards>().next_view);
    let mut previous = None;
    loop {
        let Ok(next) = window.update(cx, |_, window, cx| {
            let (&key, guard) = cx.global::<CloseGuards>().for_window(id).find(|(key, _)| {
                Some(**key) > previous && key.view < Some(next_view) && !allowances.allows(id, key)
            })?;
            let guard = guard.clone();
            let revision = guard.revision.as_ref().map(|read| read(window, cx));
            let decision = (guard.callback)(intent, window, cx);
            Some((key, guard.owner.clone(), revision, decision))
        }) else {
            return GuardResult::WindowClosed;
        };
        let Some((key, owner, revision, decision)) = next else {
            break;
        };
        previous = Some(key);
        let extension = owner.name.as_str();
        let allowed = match decision.answer(
            window,
            owner.clone(),
            cx.clone(),
            Some(&mut |cx| allowances.revalidate(round, cx)),
        ) {
            Answer::Now(allowed) => allowed,
            Answer::Later(answer) => answer.await,
        };
        if !cx.update(|cx| cx.windows().contains(&window)) {
            return GuardResult::WindowClosed;
        }
        if !allowed {
            tracing::debug!(extension, "cancelled");
            tracing::info!(extension, "cancelled");
            return GuardResult::Cancelled;
        }
        allowances.0.entry(id).or_default().insert(key, revision);
        cx.update(|cx| allowances.revalidate(round, cx));
        tracing::debug!(extension, "allowed");
    }
    GuardResult::Allowed(ready)
}

pub(crate) enum Answer<F> {
    Now(bool),
    Later(F),
}

impl CloseDecision {
    pub(crate) fn answer(
        self,
        window: AnyWindowHandle,
        owner: Extension,
        mut cx: AsyncApp,
        mut revalidate: Option<&mut dyn FnMut(&mut App)>,
    ) -> Answer<impl Future<Output = bool>> {
        let pending = match self {
            Self::Allow => return Answer::Now(true),
            Self::Cancel => return Answer::Now(false),
            Self::Wait(task) => Either::Left(task),
            Self::Prompt { prompt, on_answer } => Either::Right((prompt, on_answer)),
        };
        Answer::Later(async move {
            let extension = owner.name.as_str();
            let task = match pending {
                Either::Left(task) => task,
                Either::Right((prompt, on_answer)) => {
                    tracing::debug!(extension, "prompted");
                    let outcome = answer_prompt(
                        window,
                        &owner,
                        prompt,
                        on_answer,
                        revalidate.is_some(),
                        &mut cx,
                    )
                    .await;
                    if let Some(check) = &mut revalidate {
                        cx.update(check);
                    }
                    match outcome {
                        CloseOutcome::Allow => return true,
                        CloseOutcome::Cancel => return false,
                        CloseOutcome::Wait(task) => task,
                    }
                }
            };
            tracing::debug!(extension, "waiting");
            let Some(check) = revalidate else {
                return task.await;
            };
            let allowed = wait_for_guard(window, extension, task, &mut cx).await;
            cx.update(check);
            allowed
        })
    }
}

async fn wait_for_guard(
    handle: AnyWindowHandle,
    extension: &str,
    task: Task<bool>,
    cx: &mut AsyncApp,
) -> bool {
    if handle.downcast::<crate::Shell>().is_none() {
        return task.await;
    }
    let id = handle.window_id();
    let (proceed, button) = oneshot::channel();
    let (wait, _subscription) = cx.update(|cx| {
        let guards = cx.global_mut::<CloseGuards>();
        let intent = if guards.attempts.contains_key(&id) {
            CloseIntent::CloseWindow
        } else {
            CloseIntent::Quit
        };
        let wait = Rc::new(GuardWait {
            extension: extension.to_owned(),
            intent,
            after_answer: matches!(guards.phase(id), Some(ClosePhase::Answered)),
            has_shown_toast: Cell::new(false),
            proceed: Cell::new(Some(proceed)),
            group: tracing::Span::current(),
        });
        let weak = Rc::downgrade(&wait);
        guards.set_phase(id, ClosePhase::Waiting(wait));
        let closing = weak.clone();
        let subscription = cx.on_window_closed(move |_, closed| {
            if closed == id
                && let Some(wait) = closing.upgrade()
            {
                wait.proceed.take();
            }
        });
        (weak, subscription)
    });
    let timer = cx.background_executor().timer(Duration::from_secs(5));
    let result = match select(select(task, button), timer).await {
        Either::Left((result, _)) => result,
        Either::Right(((), pending)) => {
            if let Some(wait) = wait.upgrade()
                && !wait.has_shown_toast.get()
            {
                handle
                    .update(cx, |_, window, cx| wait.show(window, cx))
                    .ok(); // The window may have closed.
            }
            pending.await
        }
    };
    cx.update(|cx| {
        if let Some(wait) = wait.upgrade() {
            let phase = if wait.after_answer {
                ClosePhase::Answered
            } else {
                ClosePhase::Checking
            };
            cx.global_mut::<CloseGuards>().set_phase(id, phase);
        }
        handle
            .update(cx, |_, window, cx| {
                Extension::shell().hide_toast_key(WAIT_TOAST, window, cx)
            })
            .ok(); // A save may outlive its window.
    });
    match result {
        Either::Left((allowed, _)) => allowed,
        Either::Right((Ok(()), task)) => {
            task.detach();
            tracing::info!(extension, "not waited for");
            true
        }
        Either::Right((Err(_), task)) => task.await,
    }
}

async fn answer_prompt(
    handle: AnyWindowHandle,
    owner: &Extension,
    prompt: Prompt,
    on_answer: PromptAnswer,
    closing_window: bool,
    cx: &mut AsyncApp,
) -> CloseOutcome {
    let answer = if closing_window {
        prompt_answer(handle, owner, prompt, cx)
            .await
            .map(|(index, _)| index)
    } else {
        // A tab prompt must not advance or reset a window's pending close attempt.
        let (send, receive) = oneshot::channel();
        if handle
            .update(cx, |_, window, cx| {
                owner.prompt(prompt, window, cx, move |answer, _| {
                    send.send(answer).ok(); // The request can outlive its window.
                });
            })
            .is_err()
        {
            return CloseOutcome::Cancel;
        }
        receive.await.unwrap_or(None)
    };
    if let Some(answer) = answer
        && let Ok(outcome) = handle.update(cx, |_, window, cx| on_answer(Some(answer), window, cx))
    {
        return outcome;
    }
    CloseOutcome::Cancel
}

pub(crate) async fn prompt_answer(
    handle: AnyWindowHandle,
    owner: &Extension,
    prompt: Prompt,
    cx: &mut AsyncApp,
) -> Option<(usize, Instant)> {
    let (sender, receiver) = oneshot::channel();
    let (closed, closed_signal) = oneshot::channel();
    let mut closed = Some(closed);
    let id = handle.window_id();
    let _subscription = handle
        .update(cx, |_, window, cx| {
            let subscription = cx.on_window_closed(move |_, closed_id| {
                if closed_id == id
                    && let Some(closed) = closed.take()
                {
                    // Fails only when the caller stopped waiting.
                    closed.send(()).ok();
                }
            });
            if let Some(attempt) = cx.default_global::<CloseGuards>().attempts.get_mut(&id) {
                *attempt = CloseAttempt::default();
            }
            crate::activate_window(window, cx);
            let readiness = owner.prompt_with_readiness(prompt, window, cx, move |answer, cx| {
                // Fails only when the caller stopped waiting.
                sender
                    .send(answer.map(|index| (index, cx.background_executor().now())))
                    .ok();
            });
            if let Some(readiness) = readiness {
                cx.global_mut::<CloseGuards>()
                    .set_phase(id, ClosePhase::Prompting(readiness));
            }
            subscription
        })
        .ok()?;
    let answer = select(closed_signal, receiver).await;
    cx.update(|cx| {
        cx.global_mut::<CloseGuards>()
            .set_phase(id, ClosePhase::Answered);
    });
    match answer {
        Either::Right((Ok(answer), _)) => answer,
        _ => None,
    }
}
