#[cfg(any(test, feature = "test-support"))]
use gpui::Global;
use gpui::{App, Window};
#[cfg(any(test, feature = "test-support"))]
use std::rc::Rc;

use crate::{Extension, shell::AlwaysOnTopActions};

#[cfg(target_os = "macos")]
mod appkit;
#[cfg(windows)]
mod win32;
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
mod x11;

/// The current native always-on-top state of a window.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AlwaysOnTopState {
    Off,
    On,
    Unavailable,
}

/// The outcome of a request to set a window's always-on-top state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AlwaysOnTopResult {
    On,
    Off,
    Unavailable,
    Failed,
}

/// Window operations supplied by the native platform or a test backend.
pub trait AlwaysOnTopBackend {
    fn state(&self, window: &Window, cx: &App) -> AlwaysOnTopState;
    fn set(&self, window: &mut Window, on: bool, cx: &mut App) -> AlwaysOnTopResult;
}

#[cfg(any(test, feature = "test-support"))]
struct BackendOverride(Rc<dyn AlwaysOnTopBackend>);

#[cfg(any(test, feature = "test-support"))]
impl Global for BackendOverride {}

/// Installs a backend for this application and connects it to the shell action and menu.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn set_always_on_top_backend(cx: &mut App, backend: Box<dyn AlwaysOnTopBackend>) {
    if cx.is_test() {
        cx.set_global(BackendOverride(Rc::from(backend)));
        install_always_on_top(cx);
    }
}

/// Enables always-on-top integration for the staged application entry point.
pub fn install_always_on_top(cx: &mut App) {
    cx.set_global(AlwaysOnTopActions {
        state: |window, cx| match state(window, cx) {
            AlwaysOnTopState::Off => Some(false),
            AlwaysOnTopState::On => Some(true),
            AlwaysOnTopState::Unavailable => None,
        },
        toggle: |window, cx| {
            let on = state(window, cx) != AlwaysOnTopState::On;
            apply_always_on_top(window, on, cx);
        },
    });
    crate::shell::refresh_always_on_top_menus(cx, None);
    cx.refresh_windows();
}

impl Extension {
    /// Reads the current native always-on-top state of the specified window.
    pub fn always_on_top(&self, window: &Window, cx: &App) -> AlwaysOnTopState {
        state(window, cx)
    }

    /// Sets always-on-top for the specified window for its lifetime.
    pub fn set_always_on_top(
        &self,
        window: &mut Window,
        on: bool,
        cx: &mut App,
    ) -> AlwaysOnTopResult {
        apply_always_on_top(window, on, cx)
    }
}

fn state(window: &Window, cx: &App) -> AlwaysOnTopState {
    #[cfg(any(test, feature = "test-support"))]
    if cx.is_test()
        && let Some(backend) = cx.try_global::<BackendOverride>()
    {
        return backend.0.state(window, cx);
    }
    let _ = cx;
    match native(window, None) {
        AlwaysOnTopResult::On => AlwaysOnTopState::On,
        AlwaysOnTopResult::Off => AlwaysOnTopState::Off,
        AlwaysOnTopResult::Unavailable | AlwaysOnTopResult::Failed => AlwaysOnTopState::Unavailable,
    }
}

/// Applies an explicit request from the composition root's staged window opener.
pub fn apply_always_on_top(window: &mut Window, on: bool, cx: &mut App) -> AlwaysOnTopResult {
    let id = window.window_handle().window_id().as_u64();
    let _group = tracing::info_span!("window-always-on-top", window = id, on).entered();
    #[cfg(any(test, feature = "test-support"))]
    let backend = cx
        .is_test()
        .then(|| {
            cx.try_global::<BackendOverride>()
                .map(|backend| backend.0.clone())
        })
        .flatten();
    #[cfg(any(test, feature = "test-support"))]
    let result = if let Some(backend) = backend {
        backend.set(window, on, cx)
    } else {
        native(window, Some(on))
    };
    #[cfg(not(any(test, feature = "test-support")))]
    let result = native(window, Some(on));
    let result = match (on, result) {
        (false, AlwaysOnTopResult::On) | (true, AlwaysOnTopResult::Off) => {
            AlwaysOnTopResult::Failed
        }
        (_, result) => result,
    };
    let outcome = match result {
        AlwaysOnTopResult::On => "on",
        AlwaysOnTopResult::Off => "off",
        AlwaysOnTopResult::Unavailable => "unavailable",
        AlwaysOnTopResult::Failed => {
            log::warn!("Always-on-top request failed for window {id}");
            tracing::warn!("native always-on-top request failed");
            "failed"
        }
    };
    crate::shell::refresh_always_on_top_menus(cx, Some(window));
    tracing::debug!(result = outcome, "always-on-top request finished");
    result
}

#[cfg(target_os = "macos")]
use appkit::native;
#[cfg(windows)]
use win32::native;
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
use x11::native;

#[cfg(not(any(
    target_os = "macos",
    windows,
    target_os = "linux",
    target_os = "freebsd"
)))]
fn native(_: &Window, _: Option<bool>) -> AlwaysOnTopResult {
    AlwaysOnTopResult::Unavailable
}

impl From<bool> for AlwaysOnTopResult {
    fn from(on: bool) -> Self {
        if on { Self::On } else { Self::Off }
    }
}

pub fn always_on_top_appkit_level(on: bool) -> isize {
    const NS_NORMAL_WINDOW_LEVEL: isize = 0;
    const NS_FLOATING_WINDOW_LEVEL: isize = 3;
    if on {
        NS_FLOATING_WINDOW_LEVEL
    } else {
        NS_NORMAL_WINDOW_LEVEL
    }
}

pub fn always_on_top_from_appkit_level(level: isize) -> bool {
    level >= always_on_top_appkit_level(true)
}

pub fn always_on_top_win32_pos(on: bool) -> (isize, u32) {
    const HWND_TOPMOST: isize = -1;
    const HWND_NOTOPMOST: isize = -2;
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOACTIVATE: u32 = 0x0010;
    let insert_after = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
    (insert_after, SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE)
}

pub fn always_on_top_from_win32_ex_style(ex_style: u32) -> bool {
    const WS_EX_TOPMOST: u32 = 0x0000_0008;
    ex_style & WS_EX_TOPMOST != 0
}

pub fn always_on_top_ewmh_message(above_atom: u32, on: bool) -> [u32; 5] {
    [u32::from(on), above_atom, 0, 1, 0]
}

pub fn always_on_top_ewmh_supported(
    supported_atoms: &[u32],
    net_wm_state_atom: u32,
    above_atom: u32,
    allowed_actions: Option<&[u32]>,
    action_above_atom: u32,
) -> bool {
    supported_atoms.contains(&net_wm_state_atom)
        && supported_atoms.contains(&above_atom)
        && (!supported_atoms.contains(&action_above_atom)
            || allowed_actions.is_none_or(|atoms| atoms.contains(&action_above_atom)))
}

pub fn always_on_top_from_ewmh_state(state_atoms: &[u32], above_atom: u32) -> bool {
    state_atoms.contains(&above_atom)
}
