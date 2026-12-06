use gpui::{App, Bounds, Global, Pixels, SharedString, WindowOptions};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use crate::startup::{
    Application, ApplicationAssets, Init, Product, VisibleAreaOverride, WindowCreationHook,
    WindowDefaults, WindowOpenError, open_new_window, run_application, validate_window_sizes,
};

type Observer = dyn Fn(&WindowOptions);

#[derive(Default)]
struct CreationControls {
    observer: RefCell<Option<Box<Observer>>>,
    refuse: Cell<bool>,
}

struct CreationControlsGlobal(Rc<CreationControls>);

impl Global for CreationControlsGlobal {}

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
            if controls.refuse.replace(false) {
                return Err(WindowOpenError::Platform);
            }
            Ok(())
        }
    })));
    controls
}

/// Observes the options passed to GPUI immediately before a YARD window opens.
pub fn observe_window_creation(cx: &mut App, observe: impl Fn(&WindowOptions) + 'static) {
    *creation_controls(cx).observer.borrow_mut() = Some(Box::new(observe));
}

/// Makes the next YARD window creation return a platform refusal.
pub fn refuse_window_creation(cx: &mut App) {
    creation_controls(cx).refuse.set(true);
}

/// Supplies a visible area for exercising geometry independently of the platform.
pub fn override_visible_area(cx: &mut App, area: Bounds<Pixels>) {
    cx.set_global(VisibleAreaOverride(area));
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
        Ok(yard_shell::defer_window_open(cx, move |cx| {
            let handle = open_new_window(
                cx,
                app,
                &paths,
                overrides,
                options.title.map(SharedString::from),
            )
            .map_err(extension_error)?;
            if let Some(on) = options.always_on_top {
                let _ = handle.update(cx, |_, window, cx| {
                    yard_shell::apply_always_on_top(window, on, cx);
                });
            }
            Ok(handle)
        }))
    });
}

/// Runs the review application with its explicit startup setup.
pub fn run_review_with_assets(
    app: Application,
    extensions: &[(&'static str, Init)],
    menus: fn(&Product, &App) -> Vec<gpui::Menu>,
    catalogs: &[(&'static str, &'static str)],
    assets: ApplicationAssets,
    configure: fn(&mut App, Application, &yard_paths::Paths),
) {
    run_application(app, extensions, menus, catalogs, |_| {}, assets, configure);
}
