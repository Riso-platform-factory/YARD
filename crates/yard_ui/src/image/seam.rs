pub(super) use imp::{CapturedA11y, TestHooks, TransportKey, Transports, record_paint};

#[cfg(any(test, feature = "test-support"))]
mod imp {
    use super::super::{
        Content, IconName, ImageElement, Prepared, Visible,
        decode::DecodeRefusal,
        remote::{RemoteTransport, RequestFn},
        test_support::{self, ImageProbe, ImageSnapshot, Paint},
    };
    use gpui::{App, Bounds, GlobalElementId, Pixels, Window, accesskit::Node};
    use sha2::{Digest, Sha256};
    use std::{
        path::Path,
        sync::{Arc, Weak},
    };

    #[derive(Clone, Default)]
    pub(in crate::image) struct TestHooks {
        transport: Option<RemoteTransport>,
        transport_id: Option<u64>,
        probe: Option<ImageProbe>,
        ticket: u64,
    }

    #[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
    pub(in crate::image) struct TransportKey(Option<u64>);

    #[derive(Default)]
    pub(in crate::image) struct Transports {
        entries: Vec<(Weak<RequestFn>, u64)>,
        next_id: u64,
    }

    #[derive(Default)]
    pub(in crate::image) struct CapturedA11y {
        observe: bool,
        node: Option<Node>,
    }

    impl TestHooks {
        pub fn set_transport(&mut self, transport: RemoteTransport) {
            self.transport = Some(transport);
        }

        pub fn same_transport(&self, other: &Self) -> bool {
            match (&self.transport, &other.transport) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
        }

        pub fn transport_key(&self) -> TransportKey {
            TransportKey(self.transport_id)
        }

        pub fn transport_or<'a>(&'a self, default: &'a RemoteTransport) -> &'a RemoteTransport {
            self.transport.as_ref().unwrap_or(default)
        }

        pub fn hash_transport(&self, hasher: &mut Sha256) {
            if let Some(id) = self.transport_id {
                hasher.update(id.to_le_bytes());
            }
        }

        pub fn for_job(&self, cx: &App, ticket: u64) -> Self {
            Self {
                transport: self.transport.clone(),
                transport_id: self.transport_id,
                probe: cx.try_global::<ImageProbe>().cloned(),
                ticket,
            }
        }

        pub fn record_refusal(&self, reason: DecodeRefusal) {
            if let Some(probe) = &self.probe {
                probe.record_refusal(reason);
            }
        }

        pub async fn before_load(&self) {
            if let Some(probe) = &self.probe {
                probe.before_load(self.ticket).await;
            }
        }

        pub async fn before_decode(&self, on_ui_thread: bool) {
            if let Some(probe) = &self.probe {
                probe.before_decode(self.ticket).await;
                probe.record_decode(on_ui_thread);
            }
        }

        pub async fn before_completion(&self) {
            if let Some(probe) = &self.probe {
                probe.before_completion(self.ticket).await;
            }
        }

        pub async fn before_cache_publication(&self, staging: &Path, final_path: &Path) {
            if let Some(probe) = &self.probe {
                probe
                    .before_cache_publication(
                        self.ticket,
                        staging.to_path_buf(),
                        final_path.to_path_buf(),
                    )
                    .await;
            }
        }
    }

    impl Transports {
        // A transport address can be reused while its disk entries still exist.
        pub fn attach(&mut self, hooks: &mut TestHooks) {
            let Some(transport) = &hooks.transport else {
                hooks.transport_id = None;
                return;
            };
            self.entries.retain(|(weak, _)| weak.strong_count() != 0);
            let weak = Arc::downgrade(transport);
            if let Some((_, id)) = self.entries.iter().find(|(other, _)| other.ptr_eq(&weak)) {
                hooks.transport_id = Some(*id);
                return;
            }
            let id = self.next_id;
            self.next_id += 1;
            self.entries.push((weak, id));
            hooks.transport_id = Some(id);
        }
    }

    impl CapturedA11y {
        pub fn observe(cx: &App) -> Self {
            Self {
                observe: cx.has_global::<ImageProbe>(),
                node: None,
            }
        }

        pub fn capture(&mut self, builder: &mut gpui::A11ySubtreeBuilder) {
            if self.observe {
                self.node = Some(builder.parent_node().clone());
            }
        }
    }

    pub(in crate::image) fn record_paint(
        id: Option<&GlobalElementId>,
        element: &ImageElement,
        bounds: Bounds<Pixels>,
        radius: Pixels,
        state: &mut Prepared,
        window: &Window,
        cx: &App,
    ) {
        if let (Some(probe), Some(id)) = (cx.try_global::<ImageProbe>(), id) {
            let paint = match &state.visible {
                Visible::Raster(decoded) => {
                    let image = &decoded.pixels;
                    let rgba_at_origin = image
                        .as_bytes(0)
                        .and_then(|bytes| bytes.first_chunk::<4>())
                        .map(|&[b, g, r, a]| [r, g, b, a])
                        .unwrap_or_default();
                    Paint::Raster {
                        bounds: element.fit.get_bounds(bounds, decoded.layout_size),
                        clip: bounds.intersect(&window.content_mask().bounds),
                        pixels: image.size(0),
                        rgba_at_origin,
                        frame_count: image.frame_count(),
                    }
                }
                Visible::Empty => Paint::Empty,
                Visible::Placeholder => Paint::Placeholder,
                Visible::Fallback => Paint::Fallback,
                Visible::CustomLoading => Paint::CustomLoading,
                Visible::CustomFallback => Paint::CustomFallback,
                Visible::Person => Paint::Icon(IconName::Person),
                Visible::Initials => match &element.content {
                    Content::Avatar { initials, .. } => Paint::Initials(initials.clone()),
                    Content::Image { .. } => unreachable!("only avatars paint initials"),
                },
            };
            probe.record_paint(
                id,
                ImageSnapshot {
                    bounds,
                    corner_radius: radius,
                    paint,
                    accessibility: test_support::accessibility(
                        element,
                        id,
                        state.accessibility.node.take(),
                    ),
                },
            );
        }
    }
}

#[cfg(not(any(test, feature = "test-support")))]
mod imp {
    use super::super::{ImageElement, Prepared, decode::DecodeRefusal, remote::RemoteTransport};
    use gpui::{App, Bounds, GlobalElementId, Pixels, Window};
    use sha2::Sha256;
    use std::path::Path;

    #[derive(Clone, Default)]
    pub(in crate::image) struct TestHooks {}

    #[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
    pub(in crate::image) struct TransportKey {}

    #[derive(Default)]
    pub(in crate::image) struct Transports {}

    #[derive(Default)]
    pub(in crate::image) struct CapturedA11y {}

    impl TestHooks {
        pub fn same_transport(&self, _: &Self) -> bool {
            true
        }

        pub fn transport_key(&self) -> TransportKey {
            TransportKey {}
        }

        pub fn transport_or<'a>(&'a self, default: &'a RemoteTransport) -> &'a RemoteTransport {
            default
        }

        pub fn hash_transport(&self, _: &mut Sha256) {}

        pub fn for_job(&self, _: &App, _: u64) -> Self {
            Self {}
        }

        pub fn record_refusal(&self, _: DecodeRefusal) {}

        pub async fn before_load(&self) {}

        pub async fn before_decode(&self, _: bool) {}

        pub async fn before_completion(&self) {}

        pub async fn before_cache_publication(&self, _: &Path, _: &Path) {}
    }

    impl Transports {
        pub fn attach(&mut self, _: &mut TestHooks) {}
    }

    impl CapturedA11y {
        pub fn observe(_: &App) -> Self {
            Self {}
        }

        pub fn capture(&mut self, _: &mut gpui::A11ySubtreeBuilder) {}
    }

    pub(in crate::image) fn record_paint(
        _: Option<&GlobalElementId>,
        _: &ImageElement,
        _: Bounds<Pixels>,
        _: Pixels,
        _: &mut Prepared,
        _: &Window,
        _: &App,
    ) {
    }
}
