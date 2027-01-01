use crate::Extension;
use gpui::{App, Global, Window, WindowId};
use std::collections::HashMap;
use yard_http::{HttpClient, StreamScope};

#[derive(Default)]
struct WindowStreams(HashMap<WindowId, StreamScope>);

impl Global for WindowStreams {}

/// Installs stream teardown on committed quit, after the shared HTTP client is set.
pub fn install_http_streams(cx: &mut App) {
    if cx.has_global::<WindowStreams>() {
        return;
    }
    let app = Extension::shell().http_client(cx).app_stream_scope();
    cx.set_global(WindowStreams::default());
    cx.on_window_closed(|cx, id| {
        if let Some(scope) = cx.global_mut::<WindowStreams>().0.remove(&id) {
            drop(scope.cancel());
        }
    })
    .detach();
    cx.on_app_quit(move |_| app.cancel()).detach();
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn window_stream_scope_count_for_test(cx: &App) -> usize {
    cx.try_global::<WindowStreams>()
        .map_or(0, |streams| streams.0.len())
}

impl Extension {
    /// Gives an extension the shared client with streams owned by this window.
    pub fn http_client_for_window(&self, window: &Window, cx: &mut App) -> HttpClient {
        if !cx.has_global::<WindowStreams>() {
            return HttpClient::unavailable().for_caller(&self.name);
        }
        let id = window.window_handle().window_id();
        let owner = cx
            .global_mut::<WindowStreams>()
            .0
            .entry(id)
            .or_default()
            .clone();
        self.http_client(cx).with_stream_scope(owner)
    }
}
