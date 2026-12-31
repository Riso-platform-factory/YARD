//! Deterministic checkpoints and paint observations for headless integration tests.

use super::{Image, ImageElement, remote::RemoteImages};
use gpui::{
    App, BackgroundExecutor, Bounds, DevicePixels, ElementId, Global, GlobalElementId, Pixels,
    Size,
    accesskit::{Node, NodeId},
};
use std::{
    collections::{BTreeMap, HashMap},
    future::poll_fn,
    hash::{DefaultHasher, Hash, Hasher},
    path::PathBuf,
    sync::{Arc, Mutex},
    task::{Poll, Waker},
    time::SystemTime,
};

pub use super::{
    PLACEHOLDER_DELAY,
    remote::{RemoteImageLimits, RemoteTransport},
};

pub fn install_remote_images_for_test(
    cx: &mut App,
    cache_dir: Option<PathBuf>,
    transport: RemoteTransport,
    clock: Arc<dyn Fn() -> SystemTime + Send + Sync>,
    limits: RemoteImageLimits,
) {
    super::remote::RemoteImages::install(cx, cache_dir, transport, clock, limits);
}

/// Supplies the normal loader when a review case is mounted in a minimal test app.
pub fn ensure_remote_images_for_test(
    cx: &mut App,
    client: yard_http::HttpClient,
    cache_dir: Option<PathBuf>,
) {
    if !cx.has_global::<RemoteImages>() {
        super::install_remote_images(cx, client, cache_dir);
    }
}

/// Use this transport for a single image, including its redirect chain.
pub fn with_remote_transport_for_test<A>(
    mut image: Image<A>,
    transport: RemoteTransport,
) -> Image<A> {
    image.transport = Some(transport);
    image
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeRefusal {
    EncodedSize,
    Dimensions,
    DecodedSize,
    SvgSource,
    SvgReference,
}

#[derive(Clone, Debug)]
pub struct DecodeStart {
    pub on_ui_thread: bool,
}

#[derive(Clone, Debug)]
pub enum Paint {
    Empty,
    Placeholder,
    Fallback,
    CustomLoading,
    CustomFallback,
    Icon(crate::IconName),
    Initials(gpui::SharedString),
    Raster {
        bounds: Bounds<Pixels>,
        clip: Bounds<Pixels>,
        pixels: Size<DevicePixels>,
        rgba_at_origin: [u8; 4],
        frame_count: usize,
    },
}

#[derive(Clone, Debug)]
pub struct ImageSnapshot {
    pub bounds: Bounds<Pixels>,
    pub corner_radius: Pixels,
    pub paint: Paint,
    pub accessibility: Option<(NodeId, Node)>,
}

type Ticket = u64;

#[derive(Default)]
struct Gate {
    paused: bool,
    waiting: BTreeMap<Ticket, Option<Waker>>,
}

impl Gate {
    fn resume(&mut self) {
        self.paused = false;
        for waker in std::mem::take(&mut self.waiting).into_values().flatten() {
            waker.wake();
        }
    }

    fn release(&mut self, ticket: Ticket) {
        if let Some(waker) = self.waiting.get_mut(&ticket).and_then(Option::take) {
            waker.wake();
        }
    }
}

#[derive(Default)]
struct State {
    loads: Gate,
    decodes: Gate,
    completions: Gate,
    publications: Gate,
    publication_paths: BTreeMap<Ticket, (PathBuf, PathBuf)>,
    refusals: Vec<DecodeRefusal>,
    starts: Vec<DecodeStart>,
    images: HashMap<ElementId, ImageSnapshot>,
}

#[derive(Clone)]
pub struct ImageProbe(Arc<Mutex<State>>, BackgroundExecutor);

impl Global for ImageProbe {}

impl ImageProbe {
    pub fn install(cx: &mut App) -> Self {
        let probe = Self(Arc::default(), cx.background_executor().clone());
        cx.set_global(probe.clone());
        probe
    }

    pub fn snapshot(&self, id: impl Into<ElementId>) -> Option<ImageSnapshot> {
        self.0.lock().unwrap().images.get(&id.into()).cloned()
    }

    pub fn pause_loads(&self) {
        self.0.lock().unwrap().loads.paused = true;
    }

    pub fn resume_loads(&self) {
        self.0.lock().unwrap().loads.resume();
        // Publish ready work before a fixture's next explicit draw.
        if let Some(scheduler) = self.1.scheduler_executor().scheduler().as_test() {
            scheduler.run();
        }
    }

    pub fn pause_decodes(&self) {
        self.0.lock().unwrap().decodes.paused = true;
    }

    pub fn resume_decodes(&self) {
        self.0.lock().unwrap().decodes.resume();
    }

    pub fn pause_completions(&self) {
        self.0.lock().unwrap().completions.paused = true;
    }

    pub fn waiting_decodes(&self) -> Vec<Ticket> {
        self.0
            .lock()
            .unwrap()
            .decodes
            .waiting
            .keys()
            .copied()
            .collect()
    }

    pub fn waiting_completions(&self) -> Vec<Ticket> {
        self.0
            .lock()
            .unwrap()
            .completions
            .waiting
            .keys()
            .copied()
            .collect()
    }

    pub fn release_decode(&self, ticket: Ticket) {
        self.0.lock().unwrap().decodes.release(ticket);
    }

    pub fn release_completion(&self, ticket: Ticket) {
        self.0.lock().unwrap().completions.release(ticket);
    }

    pub fn pause_cache_publications(&self) {
        self.0.lock().unwrap().publications.paused = true;
    }

    pub fn waiting_cache_publications(&self) -> Vec<(PathBuf, PathBuf)> {
        self.0
            .lock()
            .unwrap()
            .publication_paths
            .values()
            .cloned()
            .collect()
    }

    pub fn resume_cache_publications(&self) {
        self.0.lock().unwrap().publications.resume();
    }

    pub(super) async fn before_cache_publication(
        &self,
        ticket: Ticket,
        staging: PathBuf,
        final_path: PathBuf,
    ) {
        let paths = (staging, final_path);
        poll_fn(|cx| {
            let mut state = self.0.lock().unwrap();
            if state.publications.paused {
                state
                    .publication_paths
                    .entry(ticket)
                    .or_insert_with(|| paths.clone());
                state
                    .publications
                    .waiting
                    .insert(ticket, Some(cx.waker().clone()));
                Poll::Pending
            } else {
                state.publication_paths.remove(&ticket);
                Poll::Ready(())
            }
        })
        .await;
    }

    pub fn refusals(&self) -> Vec<DecodeRefusal> {
        self.0.lock().unwrap().refusals.clone()
    }

    pub fn decode_starts(&self) -> Vec<DecodeStart> {
        self.0.lock().unwrap().starts.clone()
    }

    pub(super) fn record_refusal(&self, reason: DecodeRefusal) {
        self.0.lock().unwrap().refusals.push(reason);
    }

    pub(super) fn record_decode(&self, on_ui_thread: bool) {
        self.0
            .lock()
            .unwrap()
            .starts
            .push(DecodeStart { on_ui_thread });
    }

    pub(super) async fn before_load(&self, ticket: Ticket) {
        self.wait(ticket, |state| &mut state.loads).await;
    }

    pub(super) async fn before_decode(&self, ticket: Ticket) {
        self.wait(ticket, |state| &mut state.decodes).await;
    }

    pub(super) async fn before_completion(&self, ticket: Ticket) {
        self.wait(ticket, |state| &mut state.completions).await;
    }

    async fn wait(&self, ticket: Ticket, gate: fn(&mut State) -> &mut Gate) {
        // A cancelled load drops this future without polling it again.
        struct Waiting<'a> {
            state: &'a Mutex<State>,
            gate: fn(&mut State) -> &mut Gate,
            ticket: Ticket,
        }
        impl Drop for Waiting<'_> {
            fn drop(&mut self) {
                (self.gate)(&mut self.state.lock().unwrap())
                    .waiting
                    .remove(&self.ticket);
            }
        }
        let _waiting = Waiting {
            state: &self.0,
            gate,
            ticket,
        };
        poll_fn(|cx| {
            let mut state = self.0.lock().unwrap();
            let gate = gate(&mut state);
            if !gate.paused || matches!(gate.waiting.get(&ticket), Some(None)) {
                Poll::Ready(())
            } else {
                gate.waiting.insert(ticket, Some(cx.waker().clone()));
                Poll::Pending
            }
        })
        .await;
    }

    pub(super) fn record_paint(&self, id: &GlobalElementId, snapshot: ImageSnapshot) {
        if let Some(id) = id.last() {
            self.0.lock().unwrap().images.insert(id.clone(), snapshot);
        }
    }
}

// The probe records the node specification in headless windows, where GPUI
// does not activate the platform accessibility adapter.
pub(super) fn accessibility(
    element: &ImageElement,
    id: &GlobalElementId,
    recorded: Option<Node>,
) -> Option<(NodeId, Node)> {
    use gpui::Element;
    element.a11y_role().map(|role| {
        let node = recorded.unwrap_or_else(|| {
            let mut node = Node::new(role);
            element.write_a11y_info(&mut node);
            node
        });
        let mut hasher = DefaultHasher::new();
        id.hash(&mut hasher);
        (NodeId(hasher.finish()), node)
    })
}
