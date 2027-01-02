use gpui::{App, SharedString};
#[cfg(any(test, feature = "test-support"))]
use gpui::{Bounds, Global, Pixels, WindowOptions};
#[cfg(any(test, feature = "test-support"))]
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use tracing::Instrument as _;

use crate::startup::{
    Application, WindowDefaults, WindowOpenError, open_new_window, validate_window_sizes,
};
#[cfg(any(test, feature = "test-support"))]
use crate::startup::{VisibleAreaOverride, WindowCreationHook};

#[cfg(any(test, feature = "test-support"))]
type Observer = dyn Fn(&WindowOptions);

#[cfg(any(test, feature = "test-support"))]
#[derive(Default)]
struct CreationControls {
    observer: RefCell<Option<Box<Observer>>>,
    refuse: Cell<usize>,
    refuse_async: Cell<bool>,
}

#[cfg(any(test, feature = "test-support"))]
struct CreationControlsGlobal(Rc<CreationControls>);

#[cfg(any(test, feature = "test-support"))]
impl Global for CreationControlsGlobal {}

#[cfg(any(test, feature = "test-support"))]
fn creation_controls(cx: &mut App) -> Rc<CreationControls> {
    if let Some(controls) = cx.try_global::<CreationControlsGlobal>() {
        return controls.0.clone();
    }
    let controls = Rc::new(CreationControls::default());
    cx.set_global(CreationControlsGlobal(controls.clone()));
    cx.set_global(WindowCreationHook(Box::new({
        let controls = controls.clone();
        move |options| {
            if let Some(observer) = controls.observer.borrow().as_ref() {
                observer(options);
            }
            let remaining = controls.refuse.get();
            if remaining > 0 {
                controls.refuse.set(remaining - 1);
                return Err(WindowOpenError::Platform);
            }
            Ok(())
        }
    })));
    controls
}

/// Observes the options passed to GPUI immediately before a YARD window opens.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn observe_window_creation(cx: &mut App, observe: impl Fn(&WindowOptions) + 'static) {
    if cx.is_test() {
        *creation_controls(cx).observer.borrow_mut() = Some(Box::new(observe));
    }
}

/// Makes the next YARD window creation return a platform refusal.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn refuse_window_creation(cx: &mut App) {
    refuse_window_creations(cx, 1);
}

/// Makes the next `count` YARD window creations return a platform refusal.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn refuse_window_creations(cx: &mut App, count: usize) {
    if cx.is_test() {
        creation_controls(cx).refuse.set(count);
    }
}

/// Makes the next YARD window creation fail asynchronously after the builder
/// and synchronous `window-open` guard have dropped.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn refuse_next_window_creation_async(cx: &mut App) {
    if cx.is_test() {
        creation_controls(cx).refuse_async.set(true);
    }
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn take_async_window_refusal(cx: &mut App) -> bool {
    if !cx.is_test() {
        return false;
    }
    cx.try_global::<CreationControlsGlobal>()
        .is_some_and(|controls| controls.0.refuse_async.replace(false))
}

/// Supplies a visible area for exercising geometry independently of the platform.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn override_visible_area(cx: &mut App, area: Bounds<Pixels>) {
    if cx.is_test() {
        cx.set_global(VisibleAreaOverride(area));
    }
}

fn extension_error(error: WindowOpenError) -> yard_shell::WindowOpenError {
    match error {
        WindowOpenError::InvalidSize { field } => {
            yard_shell::WindowOpenError::InvalidSize { field }
        }
        WindowOpenError::Platform => yard_shell::WindowOpenError::Platform,
    }
}

/// Installs the staged window options opener for a review or test application.
pub fn install_options_opener(cx: &mut App, app: Application, paths: &yard_paths::Paths) {
    yard_shell::install_always_on_top(cx);
    let paths = paths.clone();
    yard_shell::set_window_options_opener(cx, move |cx, options| {
        let overrides = WindowDefaults {
            initial_size: options.initial_size,
            min_size: options.min_size,
        };
        validate_window_sizes(app.window, overrides, None).map_err(extension_error)?;
        let paths = paths.clone();
        let span = tracing::Span::current();
        Ok(yard_shell::with_main_window_reservation(
            cx,
            move |cx, main| {
                // Read the active window for cascading after the caller's update.
                cx.spawn(async move |cx| {
                    async move {
                        let task = cx.update(|cx| {
                            open_new_window(
                                cx,
                                app,
                                &paths,
                                main,
                                overrides,
                                options.title.map(SharedString::from),
                            )
                        });
                        let handle = task.await.map_err(extension_error)?;
                        if let Some(on) = options.always_on_top {
                            // Fails only when the newly opened window has closed.
                            handle
                                .update(cx, |_, window, cx| {
                                    yard_shell::apply_always_on_top(window, on, cx);
                                })
                                .ok();
                        }
                        Ok(handle)
                    }
                    .instrument(span)
                    .await
                })
            },
        ))
    });
}
