use futures::channel::oneshot;
use gpui::{AnyWindowHandle, App, Global, Pixels, Size, Task};
use std::rc::Rc;

use crate::Extension;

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
    InvalidSize { field: &'static str },
    NoOpener,
    Platform,
}

impl std::fmt::Display for WindowOpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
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
#[doc(hidden)]
pub fn set_window_options_opener(
    cx: &mut App,
    open: impl Fn(&mut App, WindowOptions) -> Result<WindowOpenTask, WindowOpenError> + 'static,
) {
    cx.set_global(Opener(Rc::new(open)));
}

impl Extension {
    /// Validates and requests a window through the application opener.
    /// The returned task reports the outcome of the deferred creation.
    pub fn open_window(
        &self,
        cx: &mut App,
        options: WindowOptions,
    ) -> Result<WindowOpenTask, WindowOpenError> {
        let open = cx
            .try_global::<Opener>()
            .ok_or(WindowOpenError::NoOpener)?
            .0
            .clone();
        open(cx, options)
    }
}

/// Defers opening until GPUI can read the active window for cascading.
#[doc(hidden)]
pub fn defer_window_open(
    cx: &mut App,
    open: impl FnOnce(&mut App) -> Result<AnyWindowHandle, WindowOpenError> + 'static,
) -> WindowOpenTask {
    let (sender, receiver) = oneshot::channel();
    cx.defer(move |cx| {
        let _ = sender.send(open(cx));
    });
    cx.spawn(async move |_| receiver.await.unwrap_or(Err(WindowOpenError::Platform)))
}
