use super::{ImageSource, PLACEHOLDER_DELAY, decode::Job, test_support::ImageProbe};
use gpui::{
    App, AppContext, Entity, EntityId, Global, GlobalElementId, RenderImage, WeakEntity, Window,
};
use std::{collections::VecDeque, sync::Arc};
use tracing::Instrument;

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
            cx.on_release_in(window, |load: &mut Self, window, _| {
                if let Display::Loaded(image) = &load.display {
                    let _ = window.drop_image(image.clone());
                }
            })
            .detach();
            Self {
                source,
                display: Display::Empty,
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

        let queue = cx.default_global::<Queue>();
        let ticket = queue.next_ticket;
        queue.next_ticket += 1;
        queue.pending.push_back(Request {
            state: load.downgrade(),
            view,
            ticket,
        });
        Queue::start(cx);
        load
    }
}

struct Request {
    state: WeakEntity<Load>,
    view: EntityId,
    ticket: u64,
}

#[derive(Default)]
struct Queue {
    pending: VecDeque<Request>,
    running: usize,
    next_ticket: u64,
}

impl Global for Queue {}

impl Queue {
    fn start(cx: &mut App) {
        let queue = cx.global_mut::<Self>();
        if queue.running == CONCURRENT_LOADS {
            return;
        }
        let (request, load) = loop {
            let Some(request) = queue.pending.pop_front() else {
                return;
            };
            if let Some(load) = request.state.upgrade() {
                break (request, load);
            }
        };
        queue.running += 1;

        let source = load.read(cx).source.clone();
        let executor = cx.background_executor().clone();
        let probe = cx.try_global::<ImageProbe>().cloned();
        let assets = cx.asset_source().clone();
        let svg = cx.svg_renderer();
        cx.spawn(async move |cx| {
            let Request {
                state,
                view,
                ticket,
            } = request;
            let job = Job {
                ticket,
                probe: probe.clone(),
                executor: executor.clone(),
            };
            let span = Job::span(&source);
            let task_span = span.clone();
            let result = executor
                .spawn(
                    async move { job.load(source, assets, svg, &span).await }.instrument(task_span),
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
                // The old state is released when a different source takes its place.
                if state
                    .update(cx, |load, _| {
                        load.display = result.map_or(Display::Failed, Display::Loaded);
                    })
                    .is_ok()
                {
                    cx.notify(view);
                }
            });
        })
        .detach();
    }
}
