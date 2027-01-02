#![allow(dead_code)]

use futures::channel::oneshot;
use gpui::{
    Action, ActivityGuard, AnyWindowHandle, App, Application, Bounds, Capslock, ClipboardItem,
    CursorStyle, Decorations, DispatchEventResult, ForegroundExecutor, GpuSpecs, HeadlessAtlas,
    Keymap, MenuItem, Modifiers, NoopTextSystem, OperatingSystem, PathPromptOptions, Pixels,
    Platform, PlatformAtlas, PlatformDispatcher, PlatformDisplay, PlatformInfo, PlatformInput,
    PlatformInputHandler, PlatformKeyboardLayout, PlatformTarget, PlatformTextSystem,
    PlatformWindow, Point, Priority, PromptButton, PromptLevel, RequestFrameOptions,
    RunnableVariant, Scene, Size, Task, TestAppContext, ThermalState, Tiling, WindowAppearance,
    WindowBackgroundAppearance, WindowBounds, WindowButtonLayout, WindowControlArea,
    WindowDecorations, WindowParams, WindowVisibility, point, px, size,
};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use std::{
    cell::RefCell,
    collections::HashMap,
    ffi::OsString,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

const RUN_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone, Debug, PartialEq)]
pub enum WindowEvent {
    OpenWindow { window_bounds: WindowBounds },
    Show,
    Activate,
    Zoom,
}

#[derive(Clone, Debug)]
pub struct PlatformConfig {
    pub compositor_name: &'static str,
    /// When true, `window_decorations()` reports `Decorations::Client` and
    /// `set_client_inset` updates per-edge insets like GPUI's X11 backend.
    pub client_decorations: bool,
    /// When true, opening with `WindowBounds::Maximized(_)` makes
    /// `is_maximized()` true immediately. When false, it models Windows (#229)
    /// and X11 (#227) where the window opens unmaximized despite the request.
    pub honor_maximized_on_open: bool,
    /// When true, a maximized window reports the screen rectangle in
    /// `WindowBounds::Maximized(_)` instead of the pre-maximize restore rect
    /// (modeling GPUI's X11 backend, #234).
    pub x11_screen_maximized_bounds: bool,
    /// When true, a window opened with `WindowBounds::Maximized(_)` starts
    /// hidden while reporting `is_maximized() == true`, and becomes windowed
    /// when first shown (modeling GPUI's Windows backend, #229).
    pub maximized_hidden_windowed_when_shown: bool,
    /// When true, a fullscreen window reports ordinary `WindowBounds::Windowed`
    /// bounds while `is_fullscreen()` is true (modeling X11).
    pub x11_ordinary_fullscreen_bounds: bool,
    /// Outer screen size used when entering fullscreen.
    pub fullscreen_size: Size<Pixels>,
    /// Initial desktop window button layout reported by `Platform::button_layout`.
    pub button_layout: Option<WindowButtonLayout>,
}

impl Default for PlatformConfig {
    fn default() -> Self {
        Self {
            compositor_name: "",
            client_decorations: false,
            honor_maximized_on_open: false,
            x11_screen_maximized_bounds: false,
            maximized_hidden_windowed_when_shown: false,
            x11_ordinary_fullscreen_bounds: false,
            fullscreen_size: size(px(1920.), px(1080.)),
            button_layout: None,
        }
    }
}

impl PlatformConfig {
    pub fn x11_with_client_decorations() -> Self {
        Self {
            compositor_name: "X11",
            client_decorations: true,
            honor_maximized_on_open: false,
            x11_screen_maximized_bounds: false,
            maximized_hidden_windowed_when_shown: false,
            x11_ordinary_fullscreen_bounds: true,
            fullscreen_size: size(px(1920.), px(1080.)),
            button_layout: None,
        }
    }

    pub fn x11_without_insets() -> Self {
        Self {
            compositor_name: "X11",
            client_decorations: false,
            honor_maximized_on_open: false,
            x11_screen_maximized_bounds: false,
            maximized_hidden_windowed_when_shown: false,
            x11_ordinary_fullscreen_bounds: true,
            fullscreen_size: size(px(1920.), px(1080.)),
            button_layout: None,
        }
    }
}

type ResizeCallback = Box<dyn FnMut(Size<Pixels>, f32)>;

#[derive(Default)]
struct WindowState {
    outer_bounds: Bounds<Pixels>,
    normal_bounds: Bounds<Pixels>,
    maximized: bool,
    fullscreen: bool,
    visible: bool,
    pending_show: bool,
    decorations: WindowDecorations,
    tiling: Tiling,
    /// `[left, right, top, bottom]` matching GPUI's X11 `last_insets`.
    last_insets: [Pixels; 4],
    active: bool,
    on_request_frame: Option<Box<dyn FnMut(RequestFrameOptions)>>,
    on_resize: Option<ResizeCallback>,
    on_moved: Option<Box<dyn FnMut()>>,
    on_active_status_change: Option<Box<dyn FnMut(bool)>>,
    on_visibility_change: Option<Box<dyn FnMut(WindowVisibility)>>,
    on_should_close: Option<Box<dyn FnMut() -> bool>>,
    on_button_layout_changed: Option<Box<dyn FnMut()>>,
    draw_count: usize,
    top_sprite_xs: Vec<f32>,
}

struct SharedState {
    config: PlatformConfig,
    display: Rc<dyn PlatformDisplay>,
    events: Mutex<Vec<WindowEvent>>,
    decoration_requests: Mutex<Vec<(AnyWindowHandle, WindowDecorations)>>,
    windows: RefCell<HashMap<AnyWindowHandle, Rc<RefCell<WindowState>>>>,
    active_window: Mutex<Option<AnyWindowHandle>>,
    button_layout: Mutex<Option<WindowButtonLayout>>,
}

#[derive(Clone)]
pub struct WindowStateControl {
    shared: Rc<SharedState>,
    done: Arc<AtomicBool>,
}

impl WindowStateControl {
    pub fn finish(&self) {
        self.done.store(true, Ordering::Release);
    }

    pub fn display_uuid(&self) -> String {
        self.shared
            .display
            .uuid()
            .expect("test display UUID")
            .to_string()
    }

    pub fn events(&self) -> Vec<WindowEvent> {
        self.shared
            .events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn clear_events(&self) {
        self.shared
            .events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }

    pub fn decoration_requests(&self) -> Vec<(AnyWindowHandle, WindowDecorations)> {
        self.shared
            .decoration_requests
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn clear_decoration_requests(&self) {
        self.shared
            .decoration_requests
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }

    pub fn outer_bounds(&self, handle: AnyWindowHandle) -> Bounds<Pixels> {
        self.window_state(handle).borrow().outer_bounds
    }

    pub fn insets(&self, handle: AnyWindowHandle) -> [Pixels; 4] {
        self.window_state(handle).borrow().last_insets
    }

    pub fn is_maximized(&self, handle: AnyWindowHandle) -> bool {
        self.window_state(handle).borrow().maximized
    }

    pub fn draw_count(&self, handle: AnyWindowHandle) -> usize {
        self.window_state(handle).borrow().draw_count
    }

    pub fn top_sprite_xs(&self, handle: AnyWindowHandle) -> Vec<f32> {
        self.window_state(handle).borrow().top_sprite_xs.clone()
    }

    /// Invokes the window's registered frame callback without forcing a render,
    /// so GPUI draws only when the window was invalidated (for example by
    /// `window.refresh()`).
    pub fn request_frame_if_dirty(&self, handle: AnyWindowHandle) {
        let state = self.window_state(handle);
        let mut callback = state.borrow_mut().on_request_frame.take();
        if let Some(callback) = callback.as_mut() {
            callback(RequestFrameOptions {
                require_presentation: false,
                force_render: false,
                signal_at: None,
                signal_source: gpui::FrameRequestSource::LocalSchedule,
            });
        }
        state.borrow_mut().on_request_frame = callback;
    }

    /// Updates the desktop window button layout and notifies `handle`.
    pub fn simulate_button_layout_changed(
        &self,
        handle: AnyWindowHandle,
        layout: Option<WindowButtonLayout>,
    ) {
        *self
            .shared
            .button_layout
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = layout;
        let state = self.window_state(handle);
        let mut callback = state.borrow_mut().on_button_layout_changed.take();
        if let Some(callback) = callback.as_mut() {
            callback();
        }
        state.borrow_mut().on_button_layout_changed = callback;
    }

    /// Invokes the window's registered frame callback so `Shell::render` runs
    /// and `yard_ui::client_decorations` calls `set_client_inset`.
    pub fn request_frame(&self, handle: AnyWindowHandle) {
        let state = self.window_state(handle);
        let mut callback = state.borrow_mut().on_request_frame.take();
        if let Some(callback) = callback.as_mut() {
            callback(RequestFrameOptions {
                require_presentation: false,
                force_render: true,
                signal_at: None,
                signal_source: gpui::FrameRequestSource::LocalSchedule,
            });
        }
        state.borrow_mut().on_request_frame = callback;
    }

    /// Marks `handle` active and notifies GPUI if its active state changed.
    pub fn activate_window(&self, handle: AnyWindowHandle) {
        let previous = self
            .shared
            .active_window
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .replace(handle);
        if let Some(previous) = previous
            && previous != handle
            && let Some(prev_state) = self.shared.windows.borrow().get(&previous).cloned()
        {
            prev_state.borrow_mut().active = false;
            let mut cb = prev_state.borrow_mut().on_active_status_change.take();
            if let Some(cb) = cb.as_mut() {
                cb(false);
            }
            prev_state.borrow_mut().on_active_status_change = cb;
        }
        let state = self.window_state(handle);
        state.borrow_mut().active = true;
        let mut cb = state.borrow_mut().on_active_status_change.take();
        if let Some(cb) = cb.as_mut() {
            cb(true);
        }
        state.borrow_mut().on_active_status_change = cb;
    }

    /// Marks `handle` inactive and notifies GPUI if it was active.
    pub fn deactivate_window(&self, handle: AnyWindowHandle) {
        {
            let mut active = self
                .shared
                .active_window
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if *active == Some(handle) {
                *active = None;
            }
        }
        let state = self.window_state(handle);
        state.borrow_mut().active = false;
        let mut cb = state.borrow_mut().on_active_status_change.take();
        if let Some(cb) = cb.as_mut() {
            cb(false);
        }
        state.borrow_mut().on_active_status_change = cb;
    }

    /// Completes the deferred first show of a hidden window (modeling Windows
    /// `show_initially()`). When `maximized_hidden_windowed_when_shown` is set,
    /// the window becomes windowed as it is shown.
    pub fn show_window(&self, handle: AnyWindowHandle) {
        let state = self.window_state(handle);
        let (new_size, mut on_vis, mut on_resize) = {
            let mut borrowed = state.borrow_mut();
            if !borrowed.pending_show {
                return;
            }
            borrowed.pending_show = false;
            borrowed.visible = true;
            if self.shared.config.maximized_hidden_windowed_when_shown {
                borrowed.maximized = false;
            }
            (
                borrowed.outer_bounds.size,
                borrowed.on_visibility_change.take(),
                borrowed.on_resize.take(),
            )
        };
        self.shared
            .events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(WindowEvent::Show);
        if let Some(cb) = on_vis.as_mut() {
            cb(WindowVisibility::Visible);
        }
        state.borrow_mut().on_visibility_change = on_vis;
        if let Some(cb) = on_resize.as_mut() {
            cb(new_size, 1.0);
        }
        state.borrow_mut().on_resize = on_resize;
    }

    /// Simulates the window manager entering/leaving maximization and firing
    /// `on_resize`. When `outer_bounds` is supplied on un-maximize, the
    /// platform reports that rectangle instead of the stored `normal_bounds`.
    pub fn simulate_maximized(
        &self,
        handle: AnyWindowHandle,
        maximized: bool,
        outer_bounds: Option<Bounds<Pixels>>,
    ) {
        let screen_size = self.shared.config.fullscreen_size;
        let x11_screen = self.shared.config.x11_screen_maximized_bounds;
        let state = self.window_state(handle);
        let (new_size, mut cb) = {
            let mut borrowed = state.borrow_mut();
            if borrowed.maximized != maximized {
                borrowed.maximized = maximized;
                if maximized {
                    borrowed.normal_bounds = borrowed.outer_bounds;
                    borrowed.last_insets = [px(0.); 4];
                    if x11_screen {
                        borrowed.outer_bounds = Bounds::new(Point::default(), screen_size);
                    }
                } else {
                    let restored = outer_bounds.unwrap_or(borrowed.normal_bounds);
                    borrowed.outer_bounds = restored;
                    borrowed.normal_bounds = restored;
                }
            }
            (borrowed.outer_bounds.size, borrowed.on_resize.take())
        };
        if let Some(cb) = cb.as_mut() {
            cb(new_size, 1.0);
        }
        state.borrow_mut().on_resize = cb;
    }

    /// Models the system updating a maximized window's restore rectangle and
    /// maximized outer frame (e.g. Win+Shift+Arrow to another monitor or a DPI
    /// change) while the window stays maximized.
    pub fn simulate_restore_bounds_moved(
        &self,
        handle: AnyWindowHandle,
        new_normal: Bounds<Pixels>,
        new_outer: Bounds<Pixels>,
    ) {
        let state = self.window_state(handle);
        let (resized, mut on_resize, mut on_moved) = {
            let mut borrowed = state.borrow_mut();
            assert!(
                borrowed.maximized,
                "simulate_restore_bounds_moved requires a maximized window"
            );
            let resized = borrowed.outer_bounds.size != new_outer.size;
            borrowed.normal_bounds = new_normal;
            borrowed.outer_bounds = new_outer;
            if resized {
                (true, borrowed.on_resize.take(), None)
            } else {
                (false, None, borrowed.on_moved.take())
            }
        };
        if resized {
            if let Some(cb) = on_resize.as_mut() {
                cb(new_outer.size, 1.0);
            }
            state.borrow_mut().on_resize = on_resize;
        } else {
            if let Some(cb) = on_moved.as_mut() {
                cb();
            }
            state.borrow_mut().on_moved = on_moved;
        }
    }

    /// Updates the outer size and delivers `on_resize`, triggering
    /// `BoundsTracker::bounds_changed` and `session::bounds_changed`.
    pub fn simulate_resize(&self, handle: AnyWindowHandle, new_outer_size: Size<Pixels>) {
        let state = self.window_state(handle);
        let mut cb = {
            let mut borrowed = state.borrow_mut();
            borrowed.outer_bounds.size = new_outer_size;
            if !borrowed.fullscreen && !borrowed.maximized {
                borrowed.normal_bounds.size = new_outer_size;
            }
            borrowed.on_resize.take()
        };
        if let Some(cb) = cb.as_mut() {
            cb(new_outer_size, 1.0);
        }
        state.borrow_mut().on_resize = cb;
    }

    /// Delivers `on_moved` without changing outer bounds.
    pub fn simulate_moved(&self, handle: AnyWindowHandle) {
        let state = self.window_state(handle);
        let mut cb = state.borrow_mut().on_moved.take();
        if let Some(cb) = cb.as_mut() {
            cb();
        }
        state.borrow_mut().on_moved = cb;
    }

    /// Simulates the window manager entering/leaving fullscreen (updating
    /// `fullscreen`, `outer_bounds`, `last_insets`, and firing `on_resize`).
    pub fn simulate_fullscreen(&self, handle: AnyWindowHandle, fullscreen: bool) {
        let screen_size = self.shared.config.fullscreen_size;
        let state = self.window_state(handle);
        let (new_size, mut cb) = {
            let mut borrowed = state.borrow_mut();
            if borrowed.fullscreen != fullscreen {
                borrowed.fullscreen = fullscreen;
                if fullscreen {
                    borrowed.normal_bounds = borrowed.outer_bounds;
                    borrowed.outer_bounds = Bounds::new(Point::default(), screen_size);
                    borrowed.last_insets = [px(0.); 4];
                } else {
                    borrowed.outer_bounds = borrowed.normal_bounds;
                }
            }
            (borrowed.outer_bounds.size, borrowed.on_resize.take())
        };
        if let Some(cb) = cb.as_mut() {
            cb(new_size, 1.0);
        }
        state.borrow_mut().on_resize = cb;
    }

    fn window_state(&self, handle: AnyWindowHandle) -> Rc<RefCell<WindowState>> {
        self.shared
            .windows
            .borrow()
            .get(&handle)
            .cloned()
            .expect("window handle registered with WindowStatePlatform")
    }
}

struct WorkerDispatcher {
    ui_thread: thread::ThreadId,
    bg_tx: Mutex<Option<mpsc::Sender<RunnableVariant>>>,
    main_tx: mpsc::Sender<RunnableVariant>,
    main_rx: Mutex<mpsc::Receiver<RunnableVariant>>,
}

impl WorkerDispatcher {
    fn new() -> (Arc<Self>, thread::JoinHandle<()>) {
        let ui_thread = thread::current().id();
        let (bg_tx, bg_rx) = mpsc::channel::<RunnableVariant>();
        let (main_tx, main_rx) = mpsc::channel::<RunnableVariant>();

        let dispatcher = Arc::new(Self {
            ui_thread,
            bg_tx: Mutex::new(Some(bg_tx)),
            main_tx,
            main_rx: Mutex::new(main_rx),
        });

        let handle = thread::Builder::new()
            .name("window-state-test-worker".to_owned())
            .spawn(move || {
                while let Ok(runnable) = bg_rx.recv() {
                    let _ = runnable.run();
                }
            })
            .expect("spawn window-state test worker thread");

        (dispatcher, handle)
    }

    fn close_worker(&self) {
        self.bg_tx.lock().unwrap_or_else(|e| e.into_inner()).take();
    }

    fn pump_main_until(&self, done: &AtomicBool) {
        let deadline = Instant::now() + RUN_TIMEOUT;
        let rx = self.main_rx.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            while let Ok(runnable) = rx.try_recv() {
                let _ = runnable.run();
            }
            if done.load(Ordering::Acquire) {
                while let Ok(runnable) = rx.try_recv() {
                    let _ = runnable.run();
                }
                return;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(
                !remaining.is_zero(),
                "timed out waiting for window-state test run loop to finish"
            );
            let wait = remaining.min(Duration::from_millis(10));
            match rx.recv_timeout(wait) {
                Ok(runnable) => {
                    let _ = runnable.run();
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

impl PlatformDispatcher for WorkerDispatcher {
    fn is_main_thread(&self) -> bool {
        thread::current().id() == self.ui_thread
    }

    fn dispatch(&self, runnable: RunnableVariant, _priority: Priority) {
        let guard = self.bg_tx.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(tx) = guard.as_ref() {
            let _ = tx.send(runnable);
        }
    }

    fn dispatch_on_main_thread(&self, runnable: RunnableVariant, _priority: Priority) {
        let _ = self.main_tx.send(runnable);
    }

    fn dispatch_after(&self, duration: Duration, runnable: RunnableVariant) {
        let tx = self.bg_tx.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(tx) = tx {
            thread::spawn(move || {
                let (_cancel_tx, cancel_rx) = mpsc::channel::<()>();
                let _ = cancel_rx.recv_timeout(duration);
                let _ = tx.send(runnable);
            });
        }
    }

    fn spawn_realtime(&self, f: Box<dyn FnOnce() + Send>) {
        thread::spawn(f);
    }
}

struct DummyKeyboardLayout;

impl PlatformKeyboardLayout for DummyKeyboardLayout {
    fn id(&self) -> &str {
        "yard.test.keyboard"
    }

    fn name(&self) -> &str {
        "yard.test.keyboard"
    }
}

struct WindowStateStubWindow {
    handle: AnyWindowHandle,
    shared: Rc<SharedState>,
    state: Rc<RefCell<WindowState>>,
    sprite_atlas: Arc<dyn PlatformAtlas>,
    input_handler: Option<PlatformInputHandler>,
}

impl WindowStateStubWindow {
    fn new(handle: AnyWindowHandle, shared: Rc<SharedState>, params: WindowParams) -> Self {
        let requested_bounds = params.window_bounds.get_bounds();
        let outer_bounds =
            if requested_bounds.size.width > px(0.) && requested_bounds.size.height > px(0.) {
                requested_bounds
            } else {
                Bounds::new(point(px(90.), px(74.)), size(px(840.), px(540.)))
            };
        let (maximized, fullscreen, visible, pending_show) = match params.window_bounds {
            WindowBounds::Maximized(_) if shared.config.maximized_hidden_windowed_when_shown => {
                (true, false, false, true)
            }
            WindowBounds::Maximized(_) => {
                (shared.config.honor_maximized_on_open, false, true, false)
            }
            WindowBounds::Fullscreen(_) => (false, true, true, false),
            WindowBounds::Windowed(_) => (false, false, true, false),
        };
        let decorations = if shared.config.client_decorations {
            WindowDecorations::Client
        } else {
            WindowDecorations::Server
        };
        let screen_bounds = Bounds::new(Point::default(), shared.config.fullscreen_size);
        let initial_outer =
            if fullscreen || (maximized && shared.config.x11_screen_maximized_bounds) {
                screen_bounds
            } else {
                outer_bounds
            };
        let state = Rc::new(RefCell::new(WindowState {
            outer_bounds: initial_outer,
            normal_bounds: outer_bounds,
            maximized,
            fullscreen,
            visible,
            pending_show,
            decorations,
            tiling: Tiling::default(),
            last_insets: [px(0.); 4],
            active: false,
            on_request_frame: None,
            on_resize: None,
            on_moved: None,
            on_active_status_change: None,
            on_visibility_change: None,
            on_should_close: None,
            on_button_layout_changed: None,
            draw_count: 0,
            top_sprite_xs: Vec::new(),
        }));
        shared
            .windows
            .borrow_mut()
            .insert(handle, Rc::clone(&state));
        shared
            .events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(WindowEvent::OpenWindow {
                window_bounds: params.window_bounds,
            });
        Self {
            handle,
            shared,
            state,
            sprite_atlas: Arc::new(HeadlessAtlas::default()),
            input_handler: None,
        }
    }
}

impl HasWindowHandle for WindowStateStubWindow {
    fn window_handle(
        &self,
    ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        Err(raw_window_handle::HandleError::NotSupported)
    }
}

impl HasDisplayHandle for WindowStateStubWindow {
    fn display_handle(
        &self,
    ) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        Err(raw_window_handle::HandleError::NotSupported)
    }
}

impl PlatformWindow for WindowStateStubWindow {
    fn bounds(&self) -> Bounds<Pixels> {
        self.state.borrow().outer_bounds
    }

    fn is_maximized(&self) -> bool {
        self.state.borrow().maximized
    }

    fn window_bounds(&self) -> WindowBounds {
        let state = self.state.borrow();
        if state.fullscreen {
            if self.shared.config.x11_ordinary_fullscreen_bounds {
                WindowBounds::Windowed(state.outer_bounds)
            } else {
                WindowBounds::Fullscreen(state.normal_bounds)
            }
        } else if state.maximized {
            if self.shared.config.x11_screen_maximized_bounds {
                WindowBounds::Maximized(state.outer_bounds)
            } else {
                WindowBounds::Maximized(state.normal_bounds)
            }
        } else {
            WindowBounds::Windowed(state.outer_bounds)
        }
    }

    fn inner_window_bounds(&self) -> WindowBounds {
        let state = self.state.borrow();
        if state.maximized {
            let bounds = if self.shared.config.x11_screen_maximized_bounds {
                state.outer_bounds
            } else {
                state.normal_bounds
            };
            return WindowBounds::Maximized(bounds);
        }
        let [left, right, top, bottom] = state.last_insets;
        let outer = state.outer_bounds;
        let inner = Bounds::new(
            point(outer.origin.x + left, outer.origin.y + top),
            size(
                outer.size.width - left - right,
                outer.size.height - top - bottom,
            ),
        );
        WindowBounds::Windowed(inner)
    }

    fn content_size(&self) -> Size<Pixels> {
        self.state.borrow().outer_bounds.size
    }

    fn resize(&mut self, new_size: Size<Pixels>) {
        let mut state = self.state.borrow_mut();
        state.outer_bounds.size = new_size;
        if !state.fullscreen && !state.maximized {
            state.normal_bounds.size = new_size;
        }
    }

    fn scale_factor(&self) -> f32 {
        1.0
    }

    fn appearance(&self) -> WindowAppearance {
        WindowAppearance::Light
    }

    fn display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        Some(Rc::clone(&self.shared.display))
    }

    fn mouse_position(&self) -> Point<Pixels> {
        Point::default()
    }

    fn modifiers(&self) -> Modifiers {
        Modifiers::none()
    }

    fn capslock(&self) -> Capslock {
        Capslock::default()
    }

    fn set_input_handler(&mut self, input_handler: PlatformInputHandler) {
        self.input_handler = Some(input_handler);
    }

    fn take_input_handler(&mut self) -> Option<PlatformInputHandler> {
        self.input_handler.take()
    }

    fn prompt(
        &self,
        _level: PromptLevel,
        _msg: &str,
        _detail: Option<&str>,
        _answers: &[PromptButton],
    ) -> Option<oneshot::Receiver<usize>> {
        None
    }

    fn activate(&self) {
        self.shared
            .events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(WindowEvent::Activate);
        *self
            .shared
            .active_window
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(self.handle);
        self.state.borrow_mut().active = true;
    }

    fn is_active(&self) -> bool {
        self.state.borrow().active
    }

    fn visibility(&self) -> WindowVisibility {
        if self.state.borrow().visible {
            WindowVisibility::Visible
        } else {
            WindowVisibility::Hidden
        }
    }

    fn is_hovered(&self) -> bool {
        false
    }

    fn background_appearance(&self) -> WindowBackgroundAppearance {
        WindowBackgroundAppearance::Opaque
    }

    fn set_title(&mut self, _title: &str) {}

    fn set_background_appearance(&self, _background_appearance: WindowBackgroundAppearance) {}

    fn minimize(&self) {}

    fn zoom(&self) {
        self.shared
            .events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(WindowEvent::Zoom);
        let mut state = self.state.borrow_mut();
        if !state.maximized {
            state.normal_bounds = state.outer_bounds;
            state.maximized = true;
            state.last_insets = [px(0.); 4];
            if self.shared.config.x11_screen_maximized_bounds {
                state.outer_bounds =
                    Bounds::new(Point::default(), self.shared.config.fullscreen_size);
            }
        }
    }

    fn toggle_fullscreen(&self) {
        let mut state = self.state.borrow_mut();
        let next = !state.fullscreen;
        state.fullscreen = next;
        if next {
            state.normal_bounds = state.outer_bounds;
            state.outer_bounds = Bounds::new(Point::default(), self.shared.config.fullscreen_size);
            state.last_insets = [px(0.); 4];
        } else {
            state.outer_bounds = state.normal_bounds;
        }
    }

    fn is_fullscreen(&self) -> bool {
        self.state.borrow().fullscreen
    }

    fn request_decorations(&self, decorations: WindowDecorations) {
        self.state.borrow_mut().decorations = decorations;
        self.shared
            .decoration_requests
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((self.handle, decorations));
    }

    fn window_decorations(&self) -> Decorations {
        let state = self.state.borrow();
        if self.shared.config.client_decorations && state.decorations == WindowDecorations::Client {
            Decorations::Client {
                tiling: state.tiling,
            }
        } else {
            Decorations::Server
        }
    }

    fn set_client_inset(&self, inset: Pixels) {
        let mut state = self.state.borrow_mut();
        if !self.shared.config.client_decorations || state.fullscreen || state.maximized {
            state.last_insets = [px(0.); 4];
            return;
        }
        let tiling = state.tiling;
        state.last_insets = [
            if tiling.left { px(0.) } else { inset },
            if tiling.right { px(0.) } else { inset },
            if tiling.top { px(0.) } else { inset },
            if tiling.bottom { px(0.) } else { inset },
        ];
    }

    fn on_request_frame(&self, callback: Box<dyn FnMut(RequestFrameOptions)>) {
        self.state.borrow_mut().on_request_frame = Some(callback);
    }

    fn on_input(&self, _callback: Box<dyn FnMut(PlatformInput) -> DispatchEventResult>) {}

    fn on_active_status_change(&self, callback: Box<dyn FnMut(bool)>) {
        self.state.borrow_mut().on_active_status_change = Some(callback);
    }

    fn on_visibility_change(&self, callback: Box<dyn FnMut(WindowVisibility)>) {
        self.state.borrow_mut().on_visibility_change = Some(callback);
    }

    fn on_hover_status_change(&self, _callback: Box<dyn FnMut(bool)>) {}

    fn on_resize(&self, callback: Box<dyn FnMut(Size<Pixels>, f32)>) {
        self.state.borrow_mut().on_resize = Some(callback);
    }

    fn on_moved(&self, callback: Box<dyn FnMut()>) {
        self.state.borrow_mut().on_moved = Some(callback);
    }

    fn on_display_changed(&self, _callback: Box<dyn FnMut()>) {}

    fn on_should_close(&self, callback: Box<dyn FnMut() -> bool>) {
        self.state.borrow_mut().on_should_close = Some(callback);
    }

    fn on_hit_test_window_control(&self, _callback: Box<dyn FnMut() -> Option<WindowControlArea>>) {
    }

    fn on_close(&self, _callback: Box<dyn FnOnce()>) {}

    fn on_appearance_changed(&self, _callback: Box<dyn FnMut()>) {}

    fn on_button_layout_changed(&self, callback: Box<dyn FnMut()>) {
        self.state.borrow_mut().on_button_layout_changed = Some(callback);
    }

    fn draw(&self, scene: &Scene) {
        let mut state = self.state.borrow_mut();
        state.draw_count += 1;
        state.top_sprite_xs = scene
            .monochrome_sprites
            .iter()
            .filter(|sprite| sprite.bounds.origin.y.as_f32() < 50.)
            .map(|sprite| sprite.bounds.origin.x.as_f32())
            .collect();
    }

    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.sprite_atlas.clone()
    }

    fn is_subpixel_rendering_supported(&self) -> bool {
        false
    }

    #[cfg(target_os = "windows")]
    fn get_raw_handle(&self) -> windows::Win32::Foundation::HWND {
        windows::Win32::Foundation::HWND(std::ptr::null_mut())
    }

    fn gpu_specs(&self) -> Option<GpuSpecs> {
        None
    }

    fn update_ime_position(&self, _bounds: Bounds<Pixels>) {}
}

struct WindowStatePlatform {
    foreground_executor: ForegroundExecutor,
    text_system: Arc<dyn PlatformTextSystem>,
    dispatcher: Arc<WorkerDispatcher>,
    shared: Rc<SharedState>,
    done: Arc<AtomicBool>,
}

impl Platform for WindowStatePlatform {
    fn platform_info(&self) -> PlatformInfo {
        let os = if cfg!(target_os = "macos") {
            OperatingSystem::Mac
        } else if cfg!(target_os = "windows") {
            OperatingSystem::Windows
        } else if cfg!(target_os = "freebsd") {
            OperatingSystem::FreeBsd
        } else {
            OperatingSystem::Linux
        };
        PlatformInfo {
            os,
            target: PlatformTarget::Native,
        }
    }

    fn compositor_name(&self) -> &'static str {
        self.shared.config.compositor_name
    }

    fn foreground_executor(&self) -> ForegroundExecutor {
        self.foreground_executor.clone()
    }

    fn text_system(&self) -> Arc<dyn PlatformTextSystem> {
        self.text_system.clone()
    }

    fn run(&self, on_finish_launching: Box<dyn 'static + FnOnce()>) {
        on_finish_launching();
        self.dispatcher.pump_main_until(&self.done);
    }

    fn quit(&self) {
        self.done.store(true, Ordering::Release);
    }

    fn restart(&self, _binary_path: Option<PathBuf>, _arguments: Vec<OsString>) {}

    fn activate(&self, _ignoring_other_apps: bool) {}

    fn hide(&self) {}

    fn hide_other_apps(&self) {}

    fn unhide_other_apps(&self) {}

    fn displays(&self) -> Vec<Rc<dyn PlatformDisplay>> {
        vec![Rc::clone(&self.shared.display)]
    }

    fn primary_display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        Some(Rc::clone(&self.shared.display))
    }

    fn on_displays_changed(&self, _callback: Box<dyn FnMut()>) {}

    fn active_window(&self) -> Option<AnyWindowHandle> {
        *self
            .shared
            .active_window
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    fn open_window(
        &self,
        handle: AnyWindowHandle,
        options: WindowParams,
    ) -> gpui::Result<Box<dyn PlatformWindow>> {
        Ok(Box::new(WindowStateStubWindow::new(
            handle,
            Rc::clone(&self.shared),
            options,
        )))
    }

    fn window_appearance(&self) -> WindowAppearance {
        WindowAppearance::Light
    }

    fn button_layout(&self) -> Option<WindowButtonLayout> {
        *self
            .shared
            .button_layout
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    fn open_url(&self, _url: &str) {}

    fn on_open_urls(&self, _callback: Box<dyn FnMut(Vec<String>)>) {}

    fn register_url_scheme(&self, _url: &str) -> Task<gpui::Result<()>> {
        Task::ready(Ok(()))
    }

    fn prompt_for_paths(
        &self,
        _options: PathPromptOptions,
    ) -> oneshot::Receiver<gpui::Result<Option<Vec<PathBuf>>>> {
        oneshot::channel().1
    }

    fn prompt_for_new_path(
        &self,
        _directory: &Path,
        _suggested_name: Option<&str>,
    ) -> oneshot::Receiver<gpui::Result<Option<PathBuf>>> {
        oneshot::channel().1
    }

    fn can_select_mixed_files_and_dirs(&self) -> bool {
        true
    }

    fn reveal_path(&self, _path: &Path) {}

    fn open_with_system(&self, _path: &Path) {}

    fn on_quit(&self, _callback: Box<dyn FnMut() -> bool>) {}

    fn on_reopen(&self, _callback: Box<dyn FnMut()>) {}

    fn on_system_sleep(&self, _callback: Box<dyn FnMut()>) {}

    fn on_system_wake(&self, _callback: Box<dyn FnMut()>) {}

    fn set_dock_menu(&self, _menu: Vec<MenuItem>, _keymap: &Keymap) {}

    fn on_app_menu_action(&self, _callback: Box<dyn FnMut(&dyn Action)>) {}

    fn on_will_open_app_menu(&self, _callback: Box<dyn FnMut()>) {}

    fn on_validate_app_menu_command(&self, _callback: Box<dyn FnMut(&dyn Action) -> bool>) {}

    fn thermal_state(&self) -> ThermalState {
        ThermalState::Nominal
    }

    fn on_thermal_state_change(&self, _callback: Box<dyn FnMut()>) {}

    fn prevent_idle_sleep(&self, _reason: &str) -> Task<gpui::Result<ActivityGuard>> {
        Task::ready(Ok(ActivityGuard::noop()))
    }

    fn app_path(&self) -> gpui::Result<PathBuf> {
        unimplemented!("WindowStatePlatform has no app bundle path")
    }

    fn path_for_auxiliary_executable(&self, _name: &str) -> gpui::Result<PathBuf> {
        unimplemented!("WindowStatePlatform has no auxiliary executables")
    }

    fn set_cursor_style(&self, _style: CursorStyle) {}

    fn hide_cursor_until_mouse_moves(&self) {}

    fn is_cursor_visible(&self) -> bool {
        true
    }

    fn should_auto_hide_scrollbars(&self) -> bool {
        false
    }

    fn read_from_clipboard(&self) -> Option<ClipboardItem> {
        None
    }

    fn write_to_clipboard(&self, _item: ClipboardItem) {}

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn read_from_primary(&self) -> Option<ClipboardItem> {
        None
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn write_to_primary(&self, _item: ClipboardItem) {}

    #[cfg(target_os = "macos")]
    fn read_from_find_pasteboard(&self) -> Option<ClipboardItem> {
        None
    }

    #[cfg(target_os = "macos")]
    fn write_to_find_pasteboard(&self, _item: ClipboardItem) {}

    fn write_credentials(
        &self,
        _url: &str,
        _username: &str,
        _password: &[u8],
    ) -> Task<gpui::Result<()>> {
        Task::ready(Ok(()))
    }

    fn read_credentials(&self, _url: &str) -> Task<gpui::Result<Option<(String, Vec<u8>)>>> {
        Task::ready(Ok(None))
    }

    fn delete_credentials(&self, _url: &str) -> Task<gpui::Result<()>> {
        Task::ready(Ok(()))
    }

    fn keyboard_layout(&self) -> Box<dyn PlatformKeyboardLayout> {
        Box::new(DummyKeyboardLayout)
    }

    fn on_keyboard_layout_change(&self, _callback: Box<dyn FnMut()>) {}
}

struct WorkerGuard {
    dispatcher: Arc<WorkerDispatcher>,
    handle: Option<thread::JoinHandle<()>>,
}

impl Drop for WorkerGuard {
    fn drop(&mut self) {
        self.dispatcher.close_worker();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Obtains a standalone `Rc<dyn PlatformDisplay>` (1920x1080 with a stable UUID)
/// from GPUI's `TestDisplay` without taking a direct `uuid` dependency.
fn test_display() -> Rc<dyn PlatformDisplay> {
    let cx = TestAppContext::single();
    cx.update(|cx| cx.primary_display().expect("test primary display"))
}

/// Runs a GPUI `Application` backed by a non-test worker thread (`cx.is_test() == false`)
/// and a controllable `PlatformWindow` double modeling client insets, maximization,
/// and fullscreen transitions.
pub fn run_with_window_platform(
    config: PlatformConfig,
    body: impl FnOnce(&mut App, WindowStateControl) + 'static,
) {
    let display = test_display();
    let (dispatcher, handle) = WorkerDispatcher::new();
    let done = Arc::new(AtomicBool::new(false));
    let button_layout = config.button_layout;
    let shared = Rc::new(SharedState {
        config,
        display,
        events: Mutex::new(Vec::new()),
        decoration_requests: Mutex::new(Vec::new()),
        windows: RefCell::new(HashMap::new()),
        active_window: Mutex::new(None),
        button_layout: Mutex::new(button_layout),
    });
    let control = WindowStateControl {
        shared: Rc::clone(&shared),
        done: done.clone(),
    };
    let _worker_guard = WorkerGuard {
        dispatcher: dispatcher.clone(),
        handle: Some(handle),
    };

    let foreground_executor = ForegroundExecutor::new(dispatcher.clone());
    let platform = Rc::new(WindowStatePlatform {
        foreground_executor,
        text_system: Arc::new(NoopTextSystem),
        dispatcher,
        shared,
        done,
    });

    Application::with_platform(platform).run(move |cx| {
        assert!(
            !cx.is_test(),
            "window-state platform must execute the production branch (cx.is_test() == false)"
        );
        body(cx, control);
    });
}
