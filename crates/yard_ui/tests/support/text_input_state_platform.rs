//! Minimal headless [`Platform`] and [`PlatformWindow`] stub with a deterministic
//! manual clock, built for tests that need to inspect every
//! [`TextInputStateChange`] forwarded by GPUI to the platform window.
//!
//! GPUI's `TestWindow::text_input_state_changes()` is `pub(crate)` at the
//! pinned revision (`ae35287`), so integration tests observe
//! `PlatformWindow::text_input_state_changed` through this stub instead,
//! following the precedent in `crates/yard_shell/tests/support/*_platform.rs`.

use futures::channel::oneshot;
use gpui::{
    A11yCallbacks, Action, ActivityGuard, AnyWindowHandle, Application, AsyncApp, Bounds, Capslock,
    ClipboardItem, CursorStyle, DispatchEventResult, ForegroundExecutor, GpuSpecs, HeadlessAtlas,
    KeyDownEvent, Keymap, Keystroke, MenuItem, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, NoopTextSystem, OperatingSystem, PathPromptOptions, Pixels,
    Platform, PlatformAtlas, PlatformDispatcher, PlatformDisplay, PlatformInfo, PlatformInput,
    PlatformInputHandler, PlatformKeyboardLayout, PlatformTarget, PlatformTextSystem,
    PlatformWindow, Point, Priority, PromptButton, PromptLevel, RequestFrameOptions,
    RunnableVariant, Scene, Size, Task, TextInputStateChange, ThermalState, WindowAppearance,
    WindowBackgroundAppearance, WindowBounds, WindowControlArea, WindowParams, WindowVisibility,
    accesskit::{Action as A11yAction, ActionRequest, NodeId, TreeId, TreeUpdate},
    px, size,
};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use std::{
    cell::RefCell,
    collections::VecDeque,
    ffi::OsString,
    future::Future,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

type InputCallback = Box<dyn FnMut(PlatformInput) -> DispatchEventResult>;

struct TimerEntry {
    deadline: Instant,
    seq: u64,
    runnable: RunnableVariant,
}

struct ClockState {
    now: Instant,
    next_seq: u64,
    timers: Vec<TimerEntry>,
}

/// Single-threaded dispatcher with a manual clock for deterministic timer tests.
pub struct ManualDispatcher {
    ui_thread: thread::ThreadId,
    main_queue: Mutex<VecDeque<RunnableVariant>>,
    idle_waiters: Mutex<VecDeque<oneshot::Sender<()>>>,
    clock: Mutex<ClockState>,
    next_id: AtomicU64,
}

impl ManualDispatcher {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            ui_thread: thread::current().id(),
            main_queue: Mutex::new(VecDeque::new()),
            idle_waiters: Mutex::new(VecDeque::new()),
            clock: Mutex::new(ClockState {
                now: Instant::now(),
                next_seq: 0,
                timers: Vec::new(),
            }),
            next_id: AtomicU64::new(0),
        })
    }

    fn drain_due_timers(&self) {
        let due = {
            let mut clock = self.clock.lock().unwrap_or_else(|e| e.into_inner());
            let now = clock.now;
            let mut ready = Vec::new();
            let mut remaining = Vec::new();
            for entry in clock.timers.drain(..) {
                if entry.deadline <= now {
                    ready.push(entry);
                } else {
                    remaining.push(entry);
                }
            }
            clock.timers = remaining;
            ready.sort_by_key(|entry| (entry.deadline, entry.seq));
            ready
        };
        let mut queue = self.main_queue.lock().unwrap_or_else(|e| e.into_inner());
        for entry in due {
            queue.push_back(entry.runnable);
        }
    }

    fn advance_clock(&self, duration: Duration) {
        {
            let mut clock = self.clock.lock().unwrap_or_else(|e| e.into_inner());
            clock.now += duration;
        }
        self.drain_due_timers();
    }

    fn wait_until_idle(&self) -> oneshot::Receiver<()> {
        let (tx, rx) = oneshot::channel();
        self.idle_waiters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push_back(tx);
        rx
    }

    fn pump_until(&self, done: &AtomicBool) {
        const RUN_TIMEOUT: Duration = Duration::from_secs(30);
        let deadline = Instant::now() + RUN_TIMEOUT;
        loop {
            assert!(
                Instant::now() < deadline,
                "text_input_state_platform timed out after {RUN_TIMEOUT:?}"
            );
            self.drain_due_timers();
            let next = self
                .main_queue
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .pop_front();
            if let Some(runnable) = next {
                let _ = runnable.run();
                continue;
            }
            let waiter = self
                .idle_waiters
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .pop_front();
            if let Some(tx) = waiter {
                let _ = tx.send(());
                continue;
            }
            if done.load(Ordering::Acquire) {
                return;
            }
            panic!("text_input_state_platform stalled with no queued runnables before completion");
        }
    }
}

impl PlatformDispatcher for ManualDispatcher {
    fn is_main_thread(&self) -> bool {
        thread::current().id() == self.ui_thread
    }

    fn dispatch(&self, runnable: RunnableVariant, _priority: Priority) {
        self.main_queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push_back(runnable);
    }

    fn dispatch_on_main_thread(&self, runnable: RunnableVariant, _priority: Priority) {
        self.main_queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push_back(runnable);
    }

    fn dispatch_after(&self, duration: Duration, runnable: RunnableVariant) {
        if duration.is_zero() {
            self.dispatch_on_main_thread(runnable, Priority::High);
            return;
        }
        let seq = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut clock = self.clock.lock().unwrap_or_else(|e| e.into_inner());
        let deadline = clock.now + duration;
        clock.next_seq += 1;
        clock.timers.push(TimerEntry {
            deadline,
            seq,
            runnable,
        });
    }

    fn spawn_realtime(&self, f: Box<dyn FnOnce() + Send>) {
        f();
    }

    fn now(&self) -> Instant {
        self.clock.lock().unwrap_or_else(|e| e.into_inner()).now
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

/// Shared handle to the stub window's recorded text-input state changes and
/// input dispatch hook.
#[derive(Clone)]
pub struct WindowProbe {
    state_changes: Arc<Mutex<Vec<TextInputStateChange>>>,
    input_callback: Rc<RefCell<Option<InputCallback>>>,
    frame_requested: Arc<AtomicBool>,
    dispatcher: Arc<ManualDispatcher>,
    mouse_position: Arc<Mutex<Point<Pixels>>>,
    modifiers: Arc<Mutex<Modifiers>>,
    a11y_callbacks: Arc<Mutex<Option<A11yCallbacks>>>,
    latest_tree: Arc<Mutex<Option<TreeUpdate>>>,
}

impl WindowProbe {
    /// Returns and clears every [`TextInputStateChange`] recorded since the last clear.
    pub fn take_state_changes(&self) -> Vec<TextInputStateChange> {
        let mut guard = self.state_changes.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *guard)
    }

    /// Clears recorded [`TextInputStateChange`] values without returning them.
    pub fn clear_state_changes(&self) {
        self.state_changes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }

    /// Sends a [`PlatformInput`] directly through the window's registered GPUI input handler.
    pub fn dispatch_input(&self, input: PlatformInput) -> DispatchEventResult {
        match &input {
            PlatformInput::MouseMove(event) => {
                *self
                    .mouse_position
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = event.position;
                *self.modifiers.lock().unwrap_or_else(|e| e.into_inner()) = event.modifiers;
            }
            PlatformInput::MouseDown(event) => {
                *self
                    .mouse_position
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = event.position;
                *self.modifiers.lock().unwrap_or_else(|e| e.into_inner()) = event.modifiers;
            }
            PlatformInput::MouseUp(event) => {
                *self
                    .mouse_position
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = event.position;
                *self.modifiers.lock().unwrap_or_else(|e| e.into_inner()) = event.modifiers;
            }
            PlatformInput::ModifiersChanged(event) => {
                *self.modifiers.lock().unwrap_or_else(|e| e.into_inner()) = event.modifiers;
            }
            _ => {}
        }
        let callback = self.input_callback.borrow_mut().take();
        let Some(mut callback) = callback else {
            panic!("stub window input callback was not registered by GPUI");
        };
        let result = callback(input);
        *self.input_callback.borrow_mut() = Some(callback);
        result
    }

    /// Sends a keystroke parsed with [`Keystroke::parse`].
    pub fn key(&self, spec: &'static str) {
        let keystroke =
            Keystroke::parse(spec).unwrap_or_else(|err| panic!("bad key {spec}: {err}"));
        let _ = self.dispatch_input(PlatformInput::KeyDown(KeyDownEvent {
            keystroke,
            is_held: false,
            prefer_character_input: false,
        }));
    }

    /// Sends a left mouse-down event at `position`.
    pub fn mouse_down(&self, position: Point<Pixels>, click_count: usize, modifiers: Modifiers) {
        let _ = self.dispatch_input(PlatformInput::MouseDown(MouseDownEvent {
            position,
            modifiers,
            button: MouseButton::Left,
            click_count,
            first_mouse: false,
        }));
    }

    /// Sends a mouse-move event at `position`.
    pub fn mouse_move(
        &self,
        position: Point<Pixels>,
        pressed_button: Option<MouseButton>,
        modifiers: Modifiers,
    ) {
        let _ = self.dispatch_input(PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button,
            modifiers,
        }));
    }

    /// Sends a left mouse-up event at `position`.
    pub fn mouse_up(&self, position: Point<Pixels>, click_count: usize, modifiers: Modifiers) {
        let _ = self.dispatch_input(PlatformInput::MouseUp(MouseUpEvent {
            position,
            modifiers,
            button: MouseButton::Left,
            click_count,
        }));
    }

    /// Yields until the main queue and all due timers are completely idle.
    pub async fn settle(&self, _cx: &AsyncApp) {
        let _ = self.dispatcher.wait_until_idle().await;
    }

    /// Advances the manual clock by `duration`, queues all due timers, and
    /// waits until those timers and any work they enqueue have run to idle.
    pub async fn advance_clock(&self, duration: Duration, _cx: &AsyncApp) {
        self.dispatcher.advance_clock(duration);
        let _ = self.dispatcher.wait_until_idle().await;
    }

    /// Activates GPUI's accessibility callbacks registered on the stub window.
    pub fn activate_a11y(&self) {
        let guard = self
            .a11y_callbacks
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let callbacks = guard
            .as_ref()
            .expect("a11y_init called when opening window");
        let _ = (callbacks.activation)();
    }

    /// Returns the most recent AccessKit [`TreeUpdate`] published by GPUI.
    pub fn a11y_tree(&self) -> TreeUpdate {
        self.latest_tree
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .expect("drawing with a11y active publishes an AccessKit TreeUpdate")
    }

    /// Sends an AccessKit [`ActionRequest`] through GPUI's real action callback.
    pub fn dispatch_a11y_action(&self, request: ActionRequest) {
        let guard = self
            .a11y_callbacks
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let callbacks = guard.as_ref().expect("a11y callbacks present");
        (callbacks.action)(request);
    }

    /// Sends an action without data to a node of the window's root tree.
    pub fn a11y_action(&self, action: A11yAction, target_node: NodeId) {
        self.dispatch_a11y_action(ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node,
            data: None,
        });
    }

    /// Returns whether the window requested a frame since the last check, clearing the flag.
    pub fn take_frame_requested(&self) -> bool {
        self.frame_requested.swap(false, Ordering::AcqRel)
    }
}

struct StubWindow {
    bounds: Bounds<Pixels>,
    sprite_atlas: Arc<dyn PlatformAtlas>,
    input_handler: Option<PlatformInputHandler>,
    state_changes: Arc<Mutex<Vec<TextInputStateChange>>>,
    input_callback: Rc<RefCell<Option<InputCallback>>>,
    frame_requested: Arc<AtomicBool>,
    mouse_position: Arc<Mutex<Point<Pixels>>>,
    modifiers: Arc<Mutex<Modifiers>>,
    a11y_callbacks: Arc<Mutex<Option<A11yCallbacks>>>,
    latest_tree: Arc<Mutex<Option<TreeUpdate>>>,
}

impl HasWindowHandle for StubWindow {
    fn window_handle(
        &self,
    ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        Err(raw_window_handle::HandleError::NotSupported)
    }
}

impl HasDisplayHandle for StubWindow {
    fn display_handle(
        &self,
    ) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        Err(raw_window_handle::HandleError::NotSupported)
    }
}

impl PlatformWindow for StubWindow {
    fn bounds(&self) -> Bounds<Pixels> {
        self.bounds
    }

    fn is_maximized(&self) -> bool {
        false
    }

    fn window_bounds(&self) -> WindowBounds {
        WindowBounds::Windowed(self.bounds)
    }

    fn content_size(&self) -> Size<Pixels> {
        self.bounds.size
    }

    fn resize(&mut self, new_size: Size<Pixels>) {
        self.bounds.size = new_size;
    }

    fn scale_factor(&self) -> f32 {
        1.0
    }

    fn appearance(&self) -> WindowAppearance {
        WindowAppearance::Light
    }

    fn display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        None
    }

    fn mouse_position(&self) -> Point<Pixels> {
        *self
            .mouse_position
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    fn modifiers(&self) -> Modifiers {
        *self.modifiers.lock().unwrap_or_else(|e| e.into_inner())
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

    fn text_input_state_changed(&self, change: TextInputStateChange) {
        self.state_changes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(change);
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

    fn activate(&self) {}

    fn is_active(&self) -> bool {
        true
    }

    fn visibility(&self) -> WindowVisibility {
        WindowVisibility::Visible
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
    fn zoom(&self) {}
    fn toggle_fullscreen(&self) {}

    fn is_fullscreen(&self) -> bool {
        false
    }

    fn frame_waker(&self) -> Option<Rc<dyn Fn()>> {
        let requested = self.frame_requested.clone();
        Some(Rc::new(move || {
            requested.store(true, Ordering::Release);
        }))
    }

    fn on_request_frame(&self, _callback: Box<dyn FnMut(RequestFrameOptions)>) {}

    fn on_input(&self, callback: Box<dyn FnMut(PlatformInput) -> DispatchEventResult>) {
        *self.input_callback.borrow_mut() = Some(callback);
    }

    fn on_active_status_change(&self, _callback: Box<dyn FnMut(bool)>) {}
    fn on_visibility_change(&self, _callback: Box<dyn FnMut(WindowVisibility)>) {}
    fn on_hover_status_change(&self, _callback: Box<dyn FnMut(bool)>) {}
    fn on_resize(&self, _callback: Box<dyn FnMut(Size<Pixels>, f32)>) {}
    fn on_moved(&self, _callback: Box<dyn FnMut()>) {}
    fn on_display_changed(&self, _callback: Box<dyn FnMut()>) {}
    fn on_should_close(&self, _callback: Box<dyn FnMut() -> bool>) {}
    fn on_hit_test_window_control(&self, _callback: Box<dyn FnMut() -> Option<WindowControlArea>>) {
    }
    fn on_close(&self, _callback: Box<dyn FnOnce()>) {}
    fn on_appearance_changed(&self, _callback: Box<dyn FnMut()>) {}
    fn draw(&self, _scene: &Scene) {}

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
    fn a11y_init(&self, callbacks: A11yCallbacks) {
        *self
            .a11y_callbacks
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(callbacks);
    }
    fn a11y_tree_update(&self, tree_update: TreeUpdate) {
        *self.latest_tree.lock().unwrap_or_else(|e| e.into_inner()) = Some(tree_update);
    }
}

struct StubPlatform {
    foreground_executor: ForegroundExecutor,
    text_system: Arc<dyn PlatformTextSystem>,
    dispatcher: Arc<ManualDispatcher>,
    done: Arc<AtomicBool>,
    active_window: RefCell<Option<AnyWindowHandle>>,
    state_changes: Arc<Mutex<Vec<TextInputStateChange>>>,
    input_callback: Rc<RefCell<Option<InputCallback>>>,
    frame_requested: Arc<AtomicBool>,
    mouse_position: Arc<Mutex<Point<Pixels>>>,
    modifiers: Arc<Mutex<Modifiers>>,
    a11y_callbacks: Arc<Mutex<Option<A11yCallbacks>>>,
    latest_tree: Arc<Mutex<Option<TreeUpdate>>>,
}

impl Platform for StubPlatform {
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

    fn foreground_executor(&self) -> ForegroundExecutor {
        self.foreground_executor.clone()
    }

    fn text_system(&self) -> Arc<dyn PlatformTextSystem> {
        self.text_system.clone()
    }

    fn run(&self, on_finish_launching: Box<dyn 'static + FnOnce()>) {
        on_finish_launching();
        self.dispatcher.pump_until(&self.done);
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
        Vec::new()
    }

    fn primary_display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        None
    }

    fn on_displays_changed(&self, _callback: Box<dyn FnMut()>) {}

    fn active_window(&self) -> Option<AnyWindowHandle> {
        *self.active_window.borrow()
    }

    fn open_window(
        &self,
        handle: AnyWindowHandle,
        options: WindowParams,
    ) -> gpui::Result<Box<dyn PlatformWindow>> {
        *self.active_window.borrow_mut() = Some(handle);
        let bounds = options.window_bounds.get_bounds();
        let bounds = if bounds.size.width > px(0.) && bounds.size.height > px(0.) {
            bounds
        } else {
            Bounds::new(Point::default(), size(px(640.), px(480.)))
        };
        Ok(Box::new(StubWindow {
            bounds,
            sprite_atlas: Arc::new(HeadlessAtlas::default()),
            input_handler: None,
            state_changes: self.state_changes.clone(),
            input_callback: self.input_callback.clone(),
            frame_requested: self.frame_requested.clone(),
            mouse_position: self.mouse_position.clone(),
            modifiers: self.modifiers.clone(),
            a11y_callbacks: self.a11y_callbacks.clone(),
            latest_tree: self.latest_tree.clone(),
        }))
    }

    fn window_appearance(&self) -> WindowAppearance {
        WindowAppearance::Light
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
        unimplemented!("StubPlatform has no app bundle path")
    }

    fn path_for_auxiliary_executable(&self, _name: &str) -> gpui::Result<PathBuf> {
        unimplemented!("StubPlatform has no auxiliary executables")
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

/// Runs `body` inside a headless GPUI application backed by [`StubPlatform`],
/// passing its [`WindowProbe`] so the test can dispatch input, advance timers,
/// and inspect every recorded [`TextInputStateChange`].
///
/// Any panic inside `body` is captured and re-thrown after the run loop exits.
pub fn run_with_text_input_probe<F, Fut>(init: impl FnOnce(&mut gpui::App) + 'static, body: F)
where
    F: FnOnce(WindowProbe, AsyncApp) -> Fut + 'static,
    Fut: Future<Output = ()> + 'static,
{
    let dispatcher = ManualDispatcher::new();
    let done = Arc::new(AtomicBool::new(false));
    let state_changes = Arc::new(Mutex::new(Vec::new()));
    let input_callback = Rc::new(RefCell::new(None));
    let frame_requested = Arc::new(AtomicBool::new(false));
    let mouse_position = Arc::new(Mutex::new(Point::default()));
    let modifiers = Arc::new(Mutex::new(Modifiers::none()));
    let a11y_callbacks = Arc::new(Mutex::new(None));
    let latest_tree = Arc::new(Mutex::new(None));
    let failure: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

    let probe = WindowProbe {
        state_changes: state_changes.clone(),
        input_callback: input_callback.clone(),
        frame_requested: frame_requested.clone(),
        dispatcher: dispatcher.clone(),
        mouse_position: mouse_position.clone(),
        modifiers: modifiers.clone(),
        a11y_callbacks: a11y_callbacks.clone(),
        latest_tree: latest_tree.clone(),
    };

    let platform = Rc::new(StubPlatform {
        foreground_executor: ForegroundExecutor::new(dispatcher.clone()),
        text_system: Arc::new(NoopTextSystem),
        dispatcher,
        done,
        active_window: RefCell::new(None),
        state_changes,
        input_callback,
        frame_requested,
        mouse_position,
        modifiers,
        a11y_callbacks,
        latest_tree,
    });

    let failure_out = failure.clone();
    Application::with_platform(platform).run(move |cx| {
        init(cx);
        let failure_inner = failure_out.clone();
        cx.spawn(async move |cx| {
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| body(probe, cx.clone())));
            match result {
                Ok(fut) => {
                    use futures::FutureExt as _;
                    if let Err(payload) = std::panic::AssertUnwindSafe(fut).catch_unwind().await {
                        let msg = payload
                            .downcast_ref::<&str>()
                            .copied()
                            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                            .unwrap_or("test panicked")
                            .to_owned();
                        *failure_inner.lock().unwrap_or_else(|e| e.into_inner()) = Some(msg);
                    }
                }
                Err(payload) => {
                    let msg = payload
                        .downcast_ref::<&str>()
                        .copied()
                        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                        .unwrap_or("test panicked")
                        .to_owned();
                    *failure_inner.lock().unwrap_or_else(|e| e.into_inner()) = Some(msg);
                }
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    });

    if let Some(message) = failure.lock().unwrap_or_else(|e| e.into_inner()).take() {
        panic!("{message}");
    }
}
