#![allow(dead_code)]

use futures::channel::oneshot;
use gpui::{
    Action, ActivityGuard, AnyWindowHandle, App, Application, Bounds, Capslock, ClipboardItem,
    CursorStyle, DispatchEventResult, ForegroundExecutor, GpuSpecs, HeadlessAtlas, Keymap,
    MenuItem, Modifiers, NoopTextSystem, OperatingSystem, PathPromptOptions, Pixels, Platform,
    PlatformAtlas, PlatformDispatcher, PlatformDisplay, PlatformInfo, PlatformInput,
    PlatformInputHandler, PlatformKeyboardLayout, PlatformTarget, PlatformTextSystem,
    PlatformWindow, Point, Priority, PromptButton, PromptLevel, RequestFrameOptions,
    RunnableVariant, Scene, Size, Task, ThermalState, WindowAppearance, WindowBackgroundAppearance,
    WindowBounds, WindowControlArea, WindowParams, WindowVisibility, px, size,
};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use std::{
    collections::VecDeque,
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

const REAL_WORKER_TIMEOUT: Duration = Duration::from_secs(15);

type OpenDialogResults = Arc<Mutex<VecDeque<Option<gpui::Result<Option<Vec<PathBuf>>>>>>>;
type SaveDialogResults = Arc<Mutex<VecDeque<Option<gpui::Result<Option<PathBuf>>>>>>;
type SaveDialogCalls = Arc<Mutex<Vec<(PathBuf, Option<String>)>>>;

#[derive(Clone)]
pub struct RealWorkerControl {
    ui_thread: thread::ThreadId,
    done: Arc<AtomicBool>,
    open_dialog_results: OpenDialogResults,
    open_dialog_calls: Arc<Mutex<usize>>,
    save_dialog_results: SaveDialogResults,
    save_dialog_calls: SaveDialogCalls,
}

impl RealWorkerControl {
    pub fn ui_thread(&self) -> thread::ThreadId {
        self.ui_thread
    }

    pub fn finish(&self) {
        self.done.store(true, Ordering::Release);
    }

    pub fn push_open_dialog_result(&self, result: gpui::Result<Option<Vec<PathBuf>>>) {
        self.open_dialog_results
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push_back(Some(result));
    }

    pub fn drop_next_open_dialog(&self) {
        self.open_dialog_results
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push_back(None);
    }

    pub fn open_dialog_calls(&self) -> usize {
        *self
            .open_dialog_calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    pub fn push_save_dialog_result(&self, result: gpui::Result<Option<PathBuf>>) {
        self.save_dialog_results
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push_back(Some(result));
    }

    pub fn drop_next_save_dialog(&self) {
        self.save_dialog_results
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push_back(None);
    }

    pub fn save_dialog_calls(&self) -> Vec<(PathBuf, Option<String>)> {
        self.save_dialog_calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

struct RealWorkerDispatcher {
    ui_thread: thread::ThreadId,
    bg_tx: Mutex<Option<mpsc::Sender<RunnableVariant>>>,
    main_tx: mpsc::Sender<RunnableVariant>,
    main_rx: Mutex<mpsc::Receiver<RunnableVariant>>,
}

impl RealWorkerDispatcher {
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
            .name("printing-real-worker".to_owned())
            .spawn(move || {
                while let Ok(runnable) = bg_rx.recv() {
                    let _ = runnable.run();
                }
            })
            .expect("spawn printing real worker thread");

        (dispatcher, handle)
    }

    fn close_worker(&self) {
        self.bg_tx.lock().unwrap_or_else(|e| e.into_inner()).take();
    }

    fn pump_main_until(&self, done: &AtomicBool) {
        let deadline = Instant::now() + REAL_WORKER_TIMEOUT;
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
                "timed out waiting for printing real-worker GPUI run loop to finish"
            );
            let wait = remaining.min(Duration::from_millis(20));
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

impl PlatformDispatcher for RealWorkerDispatcher {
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
                thread::sleep(duration);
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

struct StubPlatformWindow {
    bounds: Bounds<Pixels>,
    sprite_atlas: Arc<dyn PlatformAtlas>,
    input_handler: Option<PlatformInputHandler>,
}

impl StubPlatformWindow {
    fn new(params: WindowParams) -> Self {
        let bounds = params.window_bounds.get_bounds();
        let bounds = if bounds.size.width > px(0.) && bounds.size.height > px(0.) {
            bounds
        } else {
            Bounds::new(Point::default(), size(px(640.), px(480.)))
        };
        Self {
            bounds,
            sprite_atlas: Arc::new(HeadlessAtlas::default()),
            input_handler: None,
        }
    }
}

impl HasWindowHandle for StubPlatformWindow {
    fn window_handle(
        &self,
    ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        Err(raw_window_handle::HandleError::NotSupported)
    }
}

impl HasDisplayHandle for StubPlatformWindow {
    fn display_handle(
        &self,
    ) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        Err(raw_window_handle::HandleError::NotSupported)
    }
}

impl PlatformWindow for StubPlatformWindow {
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

    fn on_request_frame(&self, _callback: Box<dyn FnMut(RequestFrameOptions)>) {}

    fn on_input(&self, _callback: Box<dyn FnMut(PlatformInput) -> DispatchEventResult>) {}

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
}

struct RealWorkerPlatform {
    foreground_executor: ForegroundExecutor,
    text_system: Arc<dyn PlatformTextSystem>,
    dispatcher: Arc<RealWorkerDispatcher>,
    done: Arc<AtomicBool>,
    open_dialog_results: OpenDialogResults,
    open_dialog_calls: Arc<Mutex<usize>>,
    save_dialog_results: SaveDialogResults,
    save_dialog_calls: SaveDialogCalls,
}

impl Platform for RealWorkerPlatform {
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
        Vec::new()
    }

    fn primary_display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        None
    }

    fn on_displays_changed(&self, _callback: Box<dyn FnMut()>) {}

    fn active_window(&self) -> Option<AnyWindowHandle> {
        None
    }

    fn open_window(
        &self,
        _handle: AnyWindowHandle,
        options: WindowParams,
    ) -> gpui::Result<Box<dyn PlatformWindow>> {
        Ok(Box::new(StubPlatformWindow::new(options)))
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
        *self
            .open_dialog_calls
            .lock()
            .unwrap_or_else(|e| e.into_inner()) += 1;
        let (tx, rx) = oneshot::channel();
        if let Some(Some(result)) = self
            .open_dialog_results
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop_front()
        {
            let _ = tx.send(result);
        }
        rx
    }

    fn prompt_for_new_path(
        &self,
        directory: &Path,
        suggested_name: Option<&str>,
    ) -> oneshot::Receiver<gpui::Result<Option<PathBuf>>> {
        self.save_dialog_calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((directory.to_path_buf(), suggested_name.map(str::to_owned)));
        let (tx, rx) = oneshot::channel();
        if let Some(Some(result)) = self
            .save_dialog_results
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop_front()
        {
            let _ = tx.send(result);
        }
        rx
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
        unimplemented!("RealWorkerPlatform has no app bundle path")
    }

    fn path_for_auxiliary_executable(&self, _name: &str) -> gpui::Result<PathBuf> {
        unimplemented!("RealWorkerPlatform has no auxiliary executables")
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
    dispatcher: Arc<RealWorkerDispatcher>,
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

/// Runs a GPUI `Application` backed by a real non-test OS worker thread and a
/// stub `PlatformWindow`, so `cx.background_spawn` executes on a genuine
/// background thread and `Platform::prompt_for_new_path` can inject native errors.
pub fn run_with_real_worker(body: impl FnOnce(&mut App, RealWorkerControl) + 'static) {
    let (dispatcher, handle) = RealWorkerDispatcher::new();
    let done = Arc::new(AtomicBool::new(false));
    let open_dialog_results = Arc::new(Mutex::new(VecDeque::new()));
    let open_dialog_calls = Arc::new(Mutex::new(0));
    let save_dialog_results = Arc::new(Mutex::new(VecDeque::new()));
    let save_dialog_calls = Arc::new(Mutex::new(Vec::new()));
    let control = RealWorkerControl {
        ui_thread: dispatcher.ui_thread,
        done: done.clone(),
        open_dialog_results: open_dialog_results.clone(),
        open_dialog_calls: open_dialog_calls.clone(),
        save_dialog_results: save_dialog_results.clone(),
        save_dialog_calls: save_dialog_calls.clone(),
    };
    let _worker_guard = WorkerGuard {
        dispatcher: dispatcher.clone(),
        handle: Some(handle),
    };

    let foreground_executor = ForegroundExecutor::new(dispatcher.clone());
    let platform = Rc::new(RealWorkerPlatform {
        foreground_executor,
        text_system: Arc::new(NoopTextSystem),
        dispatcher,
        done,
        open_dialog_results,
        open_dialog_calls,
        save_dialog_results,
        save_dialog_calls,
    });

    Application::with_platform(platform).run(move |cx| {
        assert!(
            !cx.is_test(),
            "real-worker platform must execute the production branch (cx.is_test() == false)"
        );
        body(cx, control);
    });
}
