use std::{ffi::c_void, ptr::NonNull, time::Duration};

use gpui::AsyncApp;
use wayland_backend::client::{Backend, ObjectId, WaylandError};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop,
    protocol::{wl_callback, wl_registry, wl_surface::WlSurface},
};
use wayland_protocols::xdg::foreign::{
    zv1::client::{
        zxdg_exported_v1::{self, ZxdgExportedV1},
        zxdg_exporter_v1::ZxdgExporterV1,
    },
    zv2::client::{
        zxdg_exported_v2::{self, ZxdgExportedV2},
        zxdg_exporter_v2::ZxdgExporterV2,
    },
};

use super::PrintOutcome;

#[derive(Default)]
struct Events {
    globals_ready: bool,
    v1: Option<u32>,
    v2: Option<u32>,
    handle: Option<String>,
}

pub(super) struct Export {
    queue: EventQueue<Events>,
    registry: wl_registry::WlRegistry,
    surface: WlSurface,
    events: Events,
    exported: Option<Exported>,
}

enum Exported {
    V1(ZxdgExportedV1),
    V2(ZxdgExportedV2),
}

impl Export {
    /// Both handles must be live on this thread. The display must outlive this
    /// export, which the print's synchronous close and quit observers ensure.
    pub(super) unsafe fn new(surface: NonNull<c_void>, display: NonNull<c_void>) -> Option<Self> {
        // SAFETY: The caller holds the live GPUI surface and display.
        let id =
            unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.as_ptr().cast()) }.ok()?;
        let backend = unsafe { Backend::from_foreign_display(display.as_ptr().cast()) };
        let connection = Connection::from_backend(backend);
        let surface = WlSurface::from_id(&connection, id).ok()?;
        let queue = connection.new_event_queue();
        let registry = connection.display().get_registry(&queue.handle(), ());
        connection.display().sync(&queue.handle(), ());
        Some(Self {
            queue,
            registry,
            surface,
            events: Events::default(),
            exported: None,
        })
    }

    pub(super) async fn handle(&mut self, cx: &AsyncApp) -> Result<Option<String>, PrintOutcome> {
        loop {
            self.queue
                .dispatch_pending(&mut self.events)
                .map_err(|_| PrintOutcome::Failed)?;
            if let Some(handle) = self.events.handle.take() {
                return Ok(Some(handle));
            }
            if self.events.globals_ready && self.exported.is_none() {
                self.exported = self.export();
                if self.exported.is_none() {
                    return Ok(None);
                }
            }
            match self.queue.flush() {
                Ok(()) => {}
                Err(WaylandError::Io(error)) if error.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(_) => return Err(PrintOutcome::Failed),
            }
            // GPUI reads the shared socket. Poll just this queue for events
            // already read by GPUI, with no synchronous Wayland round trips.
            cx.background_executor()
                .timer(Duration::from_millis(10))
                .await;
        }
    }

    fn export(&self) -> Option<Exported> {
        let queue = self.queue.handle();
        if let Some(name) = self.events.v2 {
            let exporter = self
                .registry
                .bind::<ZxdgExporterV2, _, _>(name, 1, &queue, ());
            let object = exporter.export_toplevel(&self.surface, &queue, ());
            exporter.destroy();
            Some(Exported::V2(object))
        } else if let Some(name) = self.events.v1 {
            let exporter = self
                .registry
                .bind::<ZxdgExporterV1, _, _>(name, 1, &queue, ());
            let object = exporter.export(&self.surface, &queue, ());
            exporter.destroy();
            Some(Exported::V1(object))
        } else {
            None
        }
    }
}

impl Drop for Export {
    fn drop(&mut self) {
        match self.exported.take() {
            Some(Exported::V1(object)) => object.destroy(),
            Some(Exported::V2(object)) => object.destroy(),
            None => {}
        }
        // Fails only if the Wayland connection is already closed during Drop.
        self.queue.flush().ok();
    }
}

delegate_noop!(Events: ignore ZxdgExporterV1);
delegate_noop!(Events: ignore ZxdgExporterV2);

impl Dispatch<wl_registry::WlRegistry, ()> for Events {
    fn event(
        state: &mut Self,
        _: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name, interface, ..
            } => match interface.as_str() {
                "zxdg_exporter_v1" => state.v1 = Some(name),
                "zxdg_exporter_v2" => state.v2 = Some(name),
                _ => {}
            },
            wl_registry::Event::GlobalRemove { name } => {
                if state.v1 == Some(name) {
                    state.v1 = None;
                }
                if state.v2 == Some(name) {
                    state.v2 = None;
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_callback::WlCallback, ()> for Events {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.globals_ready = true;
    }
}

impl Dispatch<ZxdgExportedV1, ()> for Events {
    fn event(
        state: &mut Self,
        _: &ZxdgExportedV1,
        event: zxdg_exported_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zxdg_exported_v1::Event::Handle { handle } = event {
            state.handle = Some(handle);
        }
    }
}

impl Dispatch<ZxdgExportedV2, ()> for Events {
    fn event(
        state: &mut Self,
        _: &ZxdgExportedV2,
        event: zxdg_exported_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zxdg_exported_v2::Event::Handle { handle } = event {
            state.handle = Some(handle);
        }
    }
}
