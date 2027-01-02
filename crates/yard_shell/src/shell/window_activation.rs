use std::collections::BTreeMap;

use gpui::{AnyWindowHandle, App, Context, Global, Subscription, Window, WindowId};

use super::Shell;

#[derive(Default)]
struct WindowActivation {
    window_observers: BTreeMap<WindowId, Subscription>,
    activation_history: Vec<AnyWindowHandle>,
}

impl Global for WindowActivation {}

fn remember_active_window(window: &Window, cx: &mut App) {
    if window.is_window_active() {
        let handle = window.window_handle();
        let history = &mut cx.global_mut::<WindowActivation>().activation_history;
        history.retain(|known| *known != handle);
        history.push(handle);
    }
}

fn observe_shell_window(window: &mut Window, cx: &mut Context<Shell>) {
    let id = window.window_handle().window_id();
    if cx
        .global::<WindowActivation>()
        .window_observers
        .contains_key(&id)
    {
        return;
    }
    remember_active_window(window, cx);
    let observer = cx.observe_window_activation(window, |_, window, cx| {
        remember_active_window(window, cx);
    });
    cx.global_mut::<WindowActivation>()
        .window_observers
        .insert(id, observer);
}

pub(crate) fn init(cx: &mut App) {
    if cx.has_global::<WindowActivation>() {
        return;
    }
    cx.default_global::<WindowActivation>();
    cx.observe_new::<Shell>(|_, window, cx| {
        if let Some(window) = window {
            observe_shell_window(window, cx);
        }
    })
    .detach();
    cx.on_window_closed(|cx, id| {
        let state = cx.global_mut::<WindowActivation>();
        state.window_observers.remove(&id);
        state
            .activation_history
            .retain(|window| window.window_id() != id);
    })
    .detach();
    // Include shells that already exist, after any current window update has finished.
    cx.defer(|cx| {
        for window in cx
            .windows()
            .iter()
            .filter_map(|window| window.downcast::<Shell>())
        {
            // Fails only when the window has gone.
            window
                .update(cx, |_, window, cx| observe_shell_window(window, cx))
                .ok();
        }
    });
}

pub(crate) fn choose_window(cx: &App) -> (Option<AnyWindowHandle>, &'static str) {
    let windows = cx.windows();
    #[allow(
        clippy::disallowed_methods,
        reason = "application reopen picks the active window before falling back"
    )]
    if let Some(window) = cx.active_window().filter(|window| windows.contains(window)) {
        (Some(window), "window")
    } else if let Some(&window) = cx
        .global::<WindowActivation>()
        .activation_history
        .iter()
        .rev()
        .find(|window| windows.contains(window))
    {
        (Some(window), "last active window")
    } else {
        (windows.first().copied(), "first window")
    }
}
