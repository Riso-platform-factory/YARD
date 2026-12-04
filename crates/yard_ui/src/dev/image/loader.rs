use super::{
    ImageSource, PLACEHOLDER_DELAY,
    decode::Job,
    remote::{self, RemoteImages},
    test_support::ImageProbe,
};
use gpui::{
    AnyWindowHandle, App, AppContext, Entity, EntityId, Global, GlobalElementId, ImageId,
    RenderImage, WeakEntity, Window, WindowId,
};
use std::{
    collections::{HashMap, VecDeque, hash_map::Entry},
    sync::Arc,
};
use tracing::Instrument;
use yard_http::http_client::Url;

const CONCURRENT_LOADS: usize = 3;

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
                _ => Self::begin(source.clone(), window, cx),
            };
            (load.read(cx).display.clone(), Some(load))
        })
    }

    fn begin(source: ImageSource, window: &Window, cx: &mut App) -> Entity<Self> {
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

        Queue::enqueue(&load, view, cx);
        load
    }
}

struct Waiter {
    state: WeakEntity<Load>,
    view: EntityId,
}

enum Target {
    Single(Waiter),
    Shared(Url),
}

struct Request {
    source: ImageSource,
    target: Target,
    ticket: u64,
}

#[derive(Default)]
struct Queue {
    pending: VecDeque<Request>,
    remote_waiters: HashMap<Url, Vec<Waiter>>,
    atlas_users: HashMap<(WindowId, ImageId), usize>,
    running: usize,
    next_ticket: u64,
}

impl Global for Queue {}

impl Queue {
    fn enqueue(load: &Entity<Load>, view: EntityId, cx: &mut App) {
        let source = load.read(cx).source.clone();
        let waiter = Waiter {
            state: load.downgrade(),
            view,
        };
        let queue = cx.default_global::<Self>();
        let target = match &source {
            ImageSource::Url(text) if let Some(url) = remote::parse_url(text) => {
                match queue.remote_waiters.entry(url.clone()) {
                    Entry::Occupied(mut active) => {
                        active.get_mut().push(waiter);
                        return;
                    }
                    Entry::Vacant(slot) => slot.insert(vec![waiter]),
                };
                Target::Shared(url)
            }
            _ => Target::Single(waiter),
        };
        let ticket = queue.next_ticket;
        queue.next_ticket += 1;
        queue.pending.push_back(Request {
            source,
            target,
            ticket,
        });
        Self::start(cx);
    }

    fn start(cx: &mut App) {
        let queue = cx.global_mut::<Self>();
        if queue.running == CONCURRENT_LOADS {
            return;
        }
        let Request {
            source,
            target,
            ticket,
        } = loop {
            let Some(request) = queue.pending.pop_front() else {
                return;
            };
            match &request.target {
                Target::Single(waiter) if waiter.state.upgrade().is_none() => {}
                Target::Shared(url)
                    if !queue.remote_waiters[url]
                        .iter()
                        .any(|waiter| waiter.state.upgrade().is_some()) =>
                {
                    queue.remote_waiters.remove(url);
                }
                _ => break request,
            }
        };
        queue.running += 1;

        let executor = cx.background_executor().clone();
        let probe = cx.try_global::<ImageProbe>().cloned();
        let remote = cx.try_global::<RemoteImages>().cloned();
        let assets = cx.asset_source().clone();
        let svg = cx.svg_renderer();
        let url = match &target {
            Target::Shared(url) => Some(url.clone()),
            Target::Single(_) => None,
        };
        cx.spawn(async move |cx| {
            let job = Job {
                ticket,
                probe: probe.clone(),
                executor: executor.clone(),
            };
            let span = Job::span(&source);
            let task_span = span.clone();
            let result = executor
                .spawn(
                    async move {
                        match source {
                            ImageSource::Url(_) => remote::load(&job, remote, url, &span).await,
                            _ => job.load(source, assets, svg, &span).await,
                        }
                    }
                    .instrument(task_span),
                )
                .await;

            cx.update(|cx| {
                cx.global_mut::<Self>().running -= 1;
                Self::start(cx);
            });
            if let Some(probe) = probe {
                probe.before_completion(ticket).await;
            }
            cx.update(|cx| {
                let waiters = match target {
                    Target::Shared(url) => {
                        cx.global_mut::<Self>().remote_waiters.remove(&url).unwrap()
                    }
                    Target::Single(waiter) => vec![waiter],
                };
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
        })
        .detach();
    }
}
