use super::{
    ImageSource, PLACEHOLDER_DELAY, SvgTarget,
    decode::{Decoded, Job},
    remote::{self, RemoteImageLimits, RemoteImages, RemoteTransport},
    test_support::ImageProbe,
};
use futures::channel::oneshot;
use gpui::{
    AnyWindowHandle, App, AppContext, Entity, EntityId, Global, GlobalElementId, ImageId, Task,
    WeakEntity, Window, WindowId,
};
use std::{
    collections::{HashMap, VecDeque, hash_map::Entry},
    hash::{Hash, Hasher},
    sync::{Arc, Mutex, Weak},
    time::SystemTime,
};
use tracing::Instrument;

const CONCURRENT_REQUESTS: usize = 8;
const CONCURRENT_DECODES: usize = 3;

// Take encoded then read, or host then network. Release read before waiting
// for large (if needed) then decode. Release all permits before switching
// between disk and network, including on stale fallback.
pub(super) struct Slots {
    hosts: Mutex<HashMap<String, Weak<Host>>>,
    pub encoded: Semaphore,
    pub network: Semaphore,
    pub reads: Semaphore,
    pub decodes: Semaphore,
    pub large_decode: Semaphore,
}

impl Default for Slots {
    fn default() -> Self {
        Self {
            hosts: Mutex::default(),
            encoded: Semaphore::new(8),
            network: Semaphore::new(CONCURRENT_REQUESTS),
            reads: Semaphore::new(CONCURRENT_DECODES),
            decodes: Semaphore::new(CONCURRENT_DECODES),
            large_decode: Semaphore::new(1),
        }
    }
}

pub(super) struct Host {
    name: String,
    slots: Arc<Slots>,
    pub requests: Semaphore,
}

impl Slots {
    pub fn host(self: &Arc<Self>, name: &str) -> Arc<Host> {
        let mut hosts = self.hosts.lock().unwrap();
        if let Some(host) = hosts.get(name).and_then(Weak::upgrade) {
            return host;
        }
        let host = Arc::new(Host {
            name: name.to_owned(),
            slots: self.clone(),
            requests: Semaphore::new(4),
        });
        hosts.insert(host.name.clone(), Arc::downgrade(&host));
        host
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let mut hosts = self.slots.hosts.lock().unwrap();
        // A new request can replace the weak entry before this drop gets the lock.
        if hosts
            .get(&self.name)
            .is_some_and(|host| std::ptr::eq(host.as_ptr(), self))
        {
            hosts.remove(&self.name);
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
    Loaded(Decoded),
}

pub(super) struct Load {
    source: ImageSource,
    target: Option<SvgTarget>,
    transport: Option<RemoteTransport>,
    display: Display,
    window: AnyWindowHandle,
}

impl Load {
    pub fn display(
        id: &GlobalElementId,
        source: Option<&ImageSource>,
        target: Option<SvgTarget>,
        transport: Option<&RemoteTransport>,
        retry: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> Display {
        type Mounted = Option<(Entity<Load>, usize)>;
        window.with_element_state(id, |active: Option<Mounted>, window| {
            let Some(source) = source else {
                return (Display::Empty, None);
            };
            let mut shown = None;
            if let Some((load, previous)) = active.flatten() {
                let state = load.read(cx);
                let same_transport = match (&state.transport, transport) {
                    (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                    (None, None) => true,
                    _ => false,
                };
                if state.source == *source && same_transport {
                    if state.target == target
                        && (previous == retry || !matches!(state.display, Display::Failed))
                    {
                        return (state.display.clone(), Some((load, retry)));
                    }
                    if let Display::Loaded(image) = &state.display {
                        shown = Some(image.clone());
                    }
                }
            }
            let load = Self::begin(
                source.clone(),
                target,
                transport.cloned(),
                shown,
                window,
                cx,
            );
            (load.read(cx).display.clone(), Some((load, retry)))
        })
    }

    fn begin(
        source: ImageSource,
        target: Option<SvgTarget>,
        transport: Option<RemoteTransport>,
        shown: Option<Decoded>,
        window: &Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let view = window.current_view();
        let load = cx.new(|cx| {
            cx.on_release(Self::release_image).detach();
            Self {
                source,
                target,
                transport,
                display: Display::Empty,
                window: window.window_handle(),
            }
        });

        Queue::enqueue(&load, view, cx);
        if matches!(load.read(cx).display, Display::Loaded(_)) {
            return load;
        }
        if let Some(image) = shown {
            load.update(cx, |load, cx| load.finish(Some(image), cx));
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

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    source: SourceKey,
    target: Option<SvgTarget>,
    transport: Option<u64>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Validity {
    Permanent,
    File {
        modified: SystemTime,
        len: u64,
    },
    Until {
        stored: SystemTime,
        fresh_until: SystemTime,
    },
    Uncached,
}

pub(super) struct Loaded {
    pub image: Decoded,
    pub validity: Validity,
    pub result: &'static str,
}

struct Cached {
    image: Decoded,
    validity: Validity,
    bytes: usize,
    last_use: u64,
}

struct InFlight {
    waiters: Vec<Waiter>,
    _task: Task<()>,
}

#[derive(Default)]
struct Picture {
    cached: Option<Cached>,
    running: Option<InFlight>,
}

#[derive(Default)]
struct Queue {
    pictures: HashMap<Key, Picture>,
    transports: Vec<(Weak<remote::RequestFn>, u64)>,
    next_transport_id: u64,
    limits: RemoteImageLimits,
    slots: Arc<Slots>,
    atlas_users: HashMap<(WindowId, ImageId), usize>,
    bytes: usize,
    sequence: u64,
}

impl Global for Queue {}

pub(super) fn set_limits(cx: &mut App, limits: RemoteImageLimits) {
    let queue = cx.default_global::<Queue>();
    queue.limits = limits;
    queue.trim(limits.memory_bytes);
}

impl Load {
    fn release_image(&mut self, cx: &mut App) {
        let Display::Loaded(image) = &self.display else {
            return;
        };
        let users = &mut cx.global_mut::<Queue>().atlas_users;
        if let Entry::Occupied(mut entry) = users.entry((self.window.window_id(), image.pixels.id))
        {
            *entry.get_mut() -= 1;
            if *entry.get() == 0 {
                entry.remove();
                // The window may already be closed.
                self.window
                    .update(cx, |_, window, _| window.drop_image(image.pixels.clone()))
                    .ok();
            }
        }
    }

    fn finish(&mut self, image: Option<Decoded>, cx: &mut App) {
        self.release_image(cx);
        self.display = match image {
            Some(image) => {
                *cx.global_mut::<Queue>()
                    .atlas_users
                    .entry((self.window.window_id(), image.pixels.id))
                    .or_default() += 1;
                Display::Loaded(image)
            }
            None => Display::Failed,
        };
    }
}

impl Queue {
    // A transport address can be reused while its disk entries still exist.
    fn transport_id(&mut self, transport: &RemoteTransport) -> u64 {
        self.transports.retain(|(weak, _)| weak.strong_count() != 0);
        let weak = Arc::downgrade(transport);
        if let Some((_, id)) = self
            .transports
            .iter()
            .find(|(other, _)| other.ptr_eq(&weak))
        {
            return *id;
        }
        let id = self.next_transport_id;
        self.next_transport_id += 1;
        self.transports.push((weak, id));
        id
    }

    fn evict(&mut self, key: &Key) {
        let entry = self.pictures.get_mut(key).unwrap();
        self.bytes -= entry.cached.take().unwrap().bytes;
        if entry.running.is_none() {
            self.pictures.remove(key);
        }
    }

    fn remember(&mut self, key: Key, loaded: &Loaded) {
        let limit = self.limits.memory_bytes;
        let bytes = loaded.image.pixels.as_bytes(0).map_or(0, <[u8]>::len)
            + match &key.source.0 {
                ImageSource::Bytes(bytes) => bytes.len(),
                _ => 0,
            };
        if bytes > limit || loaded.validity == Validity::Uncached {
            return;
        }
        self.trim(limit - bytes);
        self.sequence += 1;
        self.bytes += bytes;
        self.pictures.entry(key).or_default().cached = Some(Cached {
            image: loaded.image.clone(),
            validity: loaded.validity,
            bytes,
            last_use: self.sequence,
        });
    }

    fn trim(&mut self, budget: usize) {
        while self.bytes > budget {
            let (_, oldest) = self
                .pictures
                .iter()
                .filter_map(|(key, entry)| Some((entry.cached.as_ref()?.last_use, key)))
                .min_by_key(|(used, _)| *used)
                .expect("nonempty cache with bytes");
            self.evict(&oldest.clone());
        }
    }

    fn enqueue(load: &Entity<Load>, view: EntityId, cx: &mut App) {
        let source = load.read(cx).source.clone();
        let target = load.read(cx).target;
        let transport = load.read(cx).transport.clone();
        let url = match &source {
            ImageSource::Url(text) => remote::parse_url(text),
            _ => None,
        };
        let remote = cx.try_global::<RemoteImages>().cloned();
        let executor = cx.background_executor().clone();
        let queue = cx.default_global::<Self>();
        let transport_id = transport.as_ref().map(|t| queue.transport_id(t));
        let key = Key {
            target,
            source: SourceKey(match &url {
                Some(url) => ImageSource::Url(url.as_str().to_owned().into()),
                None => source.clone(),
            }),
            transport: transport_id,
        };
        queue.sequence += 1;
        let ticket = queue.sequence;
        let mut file = None;
        if let Some(cached) = queue
            .pictures
            .get_mut(&key)
            .and_then(|entry| entry.cached.as_mut())
        {
            match cached.validity {
                Validity::File { .. } => {
                    // Revalidation must not pin an evicted picture in the background queue.
                    file = Some((cached.validity, Arc::downgrade(&cached.image.pixels)));
                }
                Validity::Until {
                    stored,
                    fresh_until,
                } if remote
                    .as_ref()
                    .is_none_or(|r| !(stored..fresh_until).contains(&r.now())) =>
                {
                    queue.evict(&key);
                }
                _ => {
                    cached.last_use = ticket;
                    let image = cached.image.clone();
                    let _span = Job::span(&source).entered();
                    if let (Some(url), Some(remote)) = (&url, &remote) {
                        remote.touch(url, transport_id, &executor);
                    }
                    load.update(cx, |load, cx| load.finish(Some(image), cx));
                    tracing::debug!(result = "cached", "image load finished");
                    return;
                }
            }
        }

        let released_key = key.clone();
        cx.observe_release(load, move |_, cx| {
            if let Entry::Occupied(mut entry) = cx.global_mut::<Self>().pictures.entry(released_key)
                && let Some(running) = &mut entry.get_mut().running
            {
                running
                    .waiters
                    .retain(|waiter| waiter.state.is_upgradable());
                if running.waiters.is_empty() {
                    entry.get_mut().running = None;
                    if entry.get().cached.is_none() {
                        entry.remove();
                    }
                }
            }
        })
        .detach();
        let waiter = Waiter {
            state: load.downgrade(),
            view,
        };
        let queue = cx.global_mut::<Self>();
        if let Some(running) = queue
            .pictures
            .get_mut(&key)
            .and_then(|entry| entry.running.as_mut())
        {
            running.waiters.push(waiter);
            return;
        }
        let slots = queue.slots.clone();
        let probe = cx.try_global::<ImageProbe>().cloned();
        let assets = cx.asset_source().clone();
        let svg = cx.svg_renderer();
        let completed_key = key.clone();
        let task = cx.spawn(async move |cx| {
            let job = Job {
                target,
                slots,
                ticket,
                probe: probe.clone(),
                executor: executor.clone(),
            };
            let span = Job::span(&source);
            let result = executor
                .spawn(
                    async move {
                        if let Some(probe) = &job.probe {
                            probe.before_load(ticket).await;
                        }
                        match source {
                            ImageSource::Url(_) => {
                                remote::load(
                                    &job,
                                    remote,
                                    url,
                                    transport.as_ref().zip(transport_id),
                                )
                                .await
                            }
                            _ => job.load(source, assets, svg, file).await,
                        }
                    }
                    .instrument(span),
                )
                .await;

            if let Some(probe) = probe {
                probe.before_completion(ticket).await;
            }
            cx.update(|cx| {
                let queue = cx.global_mut::<Self>();
                let entry = queue.pictures.remove(&completed_key).unwrap();
                if let Some(old) = entry.cached {
                    queue.bytes -= old.bytes;
                }
                if let Some(loaded) = &result {
                    queue.remember(completed_key, loaded);
                }
                for waiter in entry.running.unwrap().waiters {
                    if waiter
                        .state
                        .update(cx, |load, cx| {
                            load.finish(result.as_ref().map(|r| r.image.clone()), cx);
                        })
                        .is_ok()
                    {
                        cx.notify(waiter.view);
                    }
                }
            });
        });
        let entry = cx.global_mut::<Self>().pictures.entry(key).or_default();
        entry.running = Some(InFlight {
            waiters: vec![waiter],
            _task: task,
        });
    }
}

#[cfg(test)]
mod tests;
