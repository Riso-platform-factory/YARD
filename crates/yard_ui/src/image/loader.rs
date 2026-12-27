use super::{
    ImageSource, PLACEHOLDER_DELAY,
    decode::Job,
    remote::{self, RemoteImages, RemoteTransport},
    test_support::ImageProbe,
};
use futures::channel::oneshot;
use gpui::{
    AnyWindowHandle, App, AppContext, Entity, EntityId, Global, GlobalElementId, ImageId,
    RenderImage, Task, WeakEntity, Window, WindowId,
};
use std::{
    collections::{HashMap, VecDeque, hash_map::Entry},
    hash::{Hash, Hasher},
    sync::{Arc, Mutex},
};
use tracing::Instrument;

const CONCURRENT_REQUESTS: usize = 8;
const CONCURRENT_DECODES: usize = 3;

pub(super) struct Slots {
    pub network: Semaphore,
    pub reads: Semaphore,
    pub decodes: Semaphore,
    pub large_decode: Semaphore,
}

impl Default for Slots {
    fn default() -> Self {
        Self {
            network: Semaphore::new(CONCURRENT_REQUESTS),
            reads: Semaphore::new(CONCURRENT_DECODES),
            decodes: Semaphore::new(CONCURRENT_DECODES),
            large_decode: Semaphore::new(1),
        }
    }
}

pub(super) struct Semaphore(Arc<Mutex<State>>);

struct State {
    available: usize,
    waiting: VecDeque<oneshot::Sender<Permit>>,
}

pub(super) struct Permit(Option<Arc<Mutex<State>>>);

impl Semaphore {
    pub(super) fn new(available: usize) -> Self {
        Self(Arc::new(Mutex::new(State {
            available,
            waiting: VecDeque::new(),
        })))
    }

    pub(super) async fn acquire(&self) -> Permit {
        let receiver = {
            let mut state = self.0.lock().unwrap();
            if state.available > 0 {
                state.available -= 1;
                return Permit(Some(self.0.clone()));
            }
            let (tx, rx) = oneshot::channel();
            state.waiting.push_back(tx);
            rx
        };
        receiver
            .await
            .expect("the semaphore lives until acquisition")
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        // Hand the permit directly to the oldest waiter. If a waiter has
        // disappeared, keep passing it on without recursing through Drop.
        let Some(mut slots) = self.0.take() else {
            return;
        };
        loop {
            let next = {
                let mut state = slots.lock().unwrap();
                let Some(next) = state.waiting.pop_front() else {
                    state.available += 1;
                    return;
                };
                next
            };
            match next.send(Permit(Some(slots))) {
                Ok(()) => return,
                Err(mut unused) => slots = unused.0.take().unwrap(),
            }
        }
    }
}

#[derive(Clone)]
pub(super) enum Display {
    Empty,
    Delayed,
    Failed,
    Loaded(Arc<RenderImage>),
}

pub(super) struct Load {
    source: ImageSource,
    display: Display,
    window: AnyWindowHandle,
}

impl Load {
    pub fn display(
        id: &GlobalElementId,
        source: Option<&ImageSource>,
        transport: Option<&RemoteTransport>,
        window: &mut Window,
        cx: &mut App,
    ) -> Display {
        window.with_element_state(id, |active: Option<Option<Entity<Self>>>, window| {
            let active = active.flatten();
            let Some(source) = source else {
                return (Display::Empty, None);
            };
            let load = match active {
                Some(load) if load.read(cx).source == *source => load,
                _ => Self::begin(source.clone(), transport.cloned(), window, cx),
            };
            (load.read(cx).display.clone(), Some(load))
        })
    }

    fn begin(
        source: ImageSource,
        transport: Option<RemoteTransport>,
        window: &Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let view = window.current_view();
        let load = cx.new(|cx| {
            cx.on_release(|load: &mut Self, cx| {
                if let Display::Loaded(image) = &load.display {
                    let users = &mut cx.global_mut::<Queue>().atlas_users;
                    if let Entry::Occupied(mut entry) =
                        users.entry((load.window.window_id(), image.id))
                    {
                        *entry.get_mut() -= 1;
                        if *entry.get() == 0 {
                            entry.remove();
                            let _ = load
                                .window
                                .update(cx, |_, window, _| window.drop_image(image.clone()));
                        }
                    }
                }
            })
            .detach();
            Self {
                source,
                display: Display::Empty,
                window: window.window_handle(),
            }
        });

        Queue::enqueue(&load, view, transport, cx);
        if matches!(load.read(cx).display, Display::Loaded(_)) {
            return load;
        }
        let state = load.downgrade();
        let timer = cx.background_executor().timer(PLACEHOLDER_DELAY);
        cx.spawn(async move |cx| {
            timer.await;
            cx.update(|cx| {
                if state
                    .update(cx, |load, _| {
                        if matches!(load.display, Display::Empty) {
                            load.display = Display::Delayed;
                            true
                        } else {
                            false
                        }
                    })
                    .is_ok_and(|changed| changed)
                {
                    cx.notify(view);
                }
            });
        })
        .detach();

        load
    }
}

struct Waiter {
    state: WeakEntity<Load>,
    view: EntityId,
}

#[derive(Clone, PartialEq, Eq)]
struct SourceKey(ImageSource);

impl Hash for SourceKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        match &self.0 {
            // Avoid hashing multi-megabyte buffers on the UI thread. Equality
            // still checks the full contents when two samples match.
            ImageSource::Bytes(bytes) => {
                bytes.len().hash(state);
                let len = bytes.len().min(64);
                let middle = (bytes.len() - len) / 2;
                bytes[..len].hash(state);
                bytes[middle..middle + len].hash(state);
                bytes[bytes.len() - len..].hash(state);
            }
            ImageSource::File(path) => path.hash(state),
            ImageSource::Asset(name) | ImageSource::Url(name) => name.hash(state),
        }
    }
}

struct InFlight {
    waiters: Vec<Waiter>,
    _task: Task<()>,
}

#[derive(Default)]
struct Pending {
    loads: HashMap<SourceKey, InFlight>,
    slots: Arc<Slots>,
}

#[derive(Default)]
struct Queue {
    ordinary: Pending,
    with_test_transport: Pending,
    atlas_users: HashMap<(WindowId, ImageId), usize>,
    next_ticket: u64,
}

impl Global for Queue {}

impl Queue {
    fn pending(&mut self, with_test_transport: bool) -> &mut Pending {
        if with_test_transport {
            &mut self.with_test_transport
        } else {
            &mut self.ordinary
        }
    }

    fn enqueue(
        load: &Entity<Load>,
        view: EntityId,
        transport: Option<RemoteTransport>,
        cx: &mut App,
    ) {
        let source = load.read(cx).source.clone();
        let waiter = Waiter {
            state: load.downgrade(),
            view,
        };
        let with_test_transport = transport.is_some();
        let url = match &source {
            ImageSource::Url(text) => remote::parse_url(text),
            _ => None,
        };
        let remote = cx.try_global::<RemoteImages>().cloned();
        if let (Some(url), Some(remote)) = (&url, &remote)
            && let Some(image) = remote.cached(url, cx.background_executor(), &source)
        {
            let window = load.read(cx).window.window_id();
            *cx.default_global::<Self>()
                .atlas_users
                .entry((window, image.id))
                .or_default() += 1;
            load.update(cx, |load, _| load.display = Display::Loaded(image));
            return;
        }
        // Fragments and alternate spellings of the same URL share one request.
        let key = SourceKey(match &url {
            Some(url) => ImageSource::Url(url.as_str().to_owned().into()),
            None => source.clone(),
        });
        // Dropping the last view cancels queued work, including a request
        // still waiting for a network slot.
        let released_key = key.clone();
        cx.observe_release(load, move |load, cx| {
            if matches!(load.display, Display::Empty | Display::Delayed) {
                let pending = cx.global_mut::<Self>().pending(with_test_transport);
                if let Entry::Occupied(entry) = pending.loads.entry(released_key)
                    && !entry
                        .get()
                        .waiters
                        .iter()
                        .any(|waiter| waiter.state.is_upgradable())
                {
                    entry.remove();
                }
            }
        })
        .detach();
        let queue = cx.default_global::<Self>();
        let pending = queue.pending(with_test_transport);
        if let Some(active) = pending.loads.get_mut(&key) {
            active.waiters.push(waiter);
            return;
        }
        let slots = pending.slots.clone();
        let ticket = queue.next_ticket;
        queue.next_ticket += 1;

        let executor = cx.background_executor().clone();
        let probe = cx.try_global::<ImageProbe>().cloned();
        let assets = cx.asset_source().clone();
        let svg = cx.svg_renderer();
        let completed_key = key.clone();
        let task = cx.spawn(async move |cx| {
            let job = Job {
                slots,
                ticket,
                probe: probe.clone(),
                executor: executor.clone(),
            };
            let span = Job::span(&source);
            let result = executor
                .spawn(
                    async move {
                        match source {
                            ImageSource::Url(_) => {
                                remote::load(&job, remote, url, transport.as_ref()).await
                            }
                            _ => job.load(source, assets, svg).await,
                        }
                    }
                    .instrument(span),
                )
                .await;

            if let Some(probe) = probe {
                probe.before_completion(ticket).await;
            }
            cx.update(|cx| {
                let waiters = cx
                    .global_mut::<Self>()
                    .pending(with_test_transport)
                    .loads
                    .remove(&completed_key)
                    .unwrap()
                    .waiters;
                for waiter in waiters {
                    // The old state is released when a different source takes its place.
                    let updated = waiter.state.update(cx, |load, _| {
                        load.display = result.clone().map_or(Display::Failed, Display::Loaded);
                        load.window.window_id()
                    });
                    if let Ok(window) = updated {
                        if let Some(image) = &result {
                            *cx.global_mut::<Self>()
                                .atlas_users
                                .entry((window, image.id))
                                .or_default() += 1;
                        }
                        cx.notify(waiter.view);
                    }
                }
            });
        });
        cx.global_mut::<Self>()
            .pending(with_test_transport)
            .loads
            .insert(
                key,
                InFlight {
                    waiters: vec![waiter],
                    _task: task,
                },
            );
    }
}

#[cfg(test)]
mod tests;
