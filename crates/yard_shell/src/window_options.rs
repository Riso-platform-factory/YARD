use gpui::{AnyWindowHandle, App, Global, Pixels, SharedString, Size, Task, Window};
#[cfg(any(test, feature = "test-support"))]
use gpui::{Bounds, WindowId};
#[cfg(any(test, feature = "test-support"))]
use std::collections::BTreeMap;
use std::rc::Rc;

use tracing::Instrument as _;

mod always_on_top;
pub use always_on_top::*;

#[cfg(any(test, feature = "test-support"))]
use crate::shell::{FullscreenDriver, start_fullscreen_transition};
use crate::{Extension, shell::set_own_window_title};

/// Optional settings for a window opened by an extension.
#[derive(Clone, Debug, Default)]
pub struct WindowOptions {
    pub initial_size: Option<Size<Pixels>>,
    pub min_size: Option<Size<Pixels>>,
    pub title: Option<String>,
    pub always_on_top: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WindowOpenError {
    InvalidTitle,
    InvalidSize { field: &'static str },
    NoOpener,
    Platform,
}

impl std::fmt::Display for WindowOpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidTitle => f.write_str("window title contains a NUL character"),
            Self::InvalidSize { field } => write!(f, "invalid {field}"),
            Self::NoOpener => f.write_str("no window opener registered"),
            Self::Platform => f.write_str("the platform refused to open the window"),
        }
    }
}

impl std::error::Error for WindowOpenError {}

type WindowOpenTask = Task<Result<AnyWindowHandle, WindowOpenError>>;
type Open = dyn Fn(&mut App, WindowOptions) -> Result<WindowOpenTask, WindowOpenError>;

struct Opener(Rc<Open>);

impl Global for Opener {}

/// Registers the composition root's window opener.
pub fn set_window_options_opener(
    cx: &mut App,
    open: impl Fn(&mut App, WindowOptions) -> Result<WindowOpenTask, WindowOpenError> + 'static,
) {
    cx.set_global(Opener(Rc::new(open)));
}

impl Extension {
    /// Gives this window its own title. A blank title restores the application title.
    /// A title containing a NUL character is refused.
    pub fn set_window_title(
        &self,
        window: &mut Window,
        title: impl Into<SharedString>,
        cx: &mut App,
    ) {
        set_own_window_title(window, Some(title.into()), cx);
    }

    /// Restores this window's application title.
    pub fn reset_window_title(&self, window: &mut Window, cx: &mut App) {
        set_own_window_title(window, None, cx);
    }

    /// Validates and requests a window through the application opener.
    /// The returned task reports the outcome of the deferred creation.
    pub fn open_window(
        &self,
        cx: &mut App,
        options: WindowOptions,
    ) -> Result<WindowOpenTask, WindowOpenError> {
        if options
            .title
            .as_deref()
            .is_some_and(|title| title.contains('\0'))
        {
            return Err(WindowOpenError::InvalidTitle);
        }
        let open = cx
            .try_global::<Opener>()
            .ok_or(WindowOpenError::NoOpener)?
            .0
            .clone();
        let task = open(cx, options)?;
        let guard = crate::begin_window_open(cx);
        let span = tracing::Span::current();
        Ok(cx.spawn(async move |cx| {
            async move {
                let result = task.await;
                cx.update(|cx| guard.settle(cx));
                result
            }
            .instrument(span)
            .await
        }))
    }
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Default)]
struct FullscreenSimulation {
    deferred: bool,
    restore_sizes: BTreeMap<WindowId, Size<Pixels>>,
}

#[cfg(any(test, feature = "test-support"))]
impl Global for FullscreenSimulation {}

#[cfg(any(test, feature = "test-support"))]
fn toggle_simulated_fullscreen(window: &mut Window, cx: &mut App) {
    window.toggle_fullscreen();
    if !window.is_fullscreen()
        && let Some(size) = cx
            .default_global::<FullscreenSimulation>()
            .restore_sizes
            .remove(&window.window_handle().window_id())
    {
        window.resize(size);
    }
}

#[cfg(any(test, feature = "test-support"))]
fn install_fullscreen_simulation(cx: &mut App) {
    cx.default_global::<FullscreenSimulation>();
    cx.set_global(FullscreenDriver(|window, cx| {
        if !cx.global::<FullscreenSimulation>().deferred {
            toggle_simulated_fullscreen(window, cx);
        }
    }));
}

/// Makes fullscreen requests wait for explicit platform confirmation.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn defer_fullscreen_transitions(cx: &mut App, defer: bool) {
    if !cx.is_test() {
        return;
    }
    cx.default_global::<FullscreenSimulation>().deferred = defer;
    install_fullscreen_simulation(cx);
}

/// Confirms a held fullscreen transition.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn complete_fullscreen_transition(window: &mut Window, cx: &mut App) {
    if !cx.is_test() || cx.try_global::<FullscreenSimulation>().is_none() {
        return;
    }
    // GPUI defers dispatch_action, so settle after any request queued by the caller.
    window.defer(cx, |window, cx| {
        start_fullscreen_transition(window, cx, toggle_simulated_fullscreen);
    });
}

/// Resizes windowed bounds while the fullscreen flag is set.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn simulate_x11_fullscreen_bounds(window: &mut Window, bounds: Bounds<Pixels>, cx: &mut App) {
    if !cx.is_test() {
        return;
    }
    install_fullscreen_simulation(cx);
    // GPUI's test backend already reports Windowed and retains the origin on resize.
    // A queued entry must see the old size before the fullscreen configure arrives.
    window.defer(cx, move |window, cx| {
        if window.is_fullscreen() {
            cx.default_global::<FullscreenSimulation>()
                .restore_sizes
                .entry(window.window_handle().window_id())
                .or_insert_with(|| window.bounds().size);
            window.resize(bounds.size);
            window.bounds_changed(cx);
        }
    });
}
