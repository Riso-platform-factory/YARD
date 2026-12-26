use gpui::{
    Action, ActivityGuard, AnyWindowHandle, App, Application, BackgroundExecutor, ClipboardItem,
    CursorStyle, DummyKeyboardMapper, ForegroundExecutor, Keymap, Menu, MenuItem, NoopTextSystem,
    OperatingSystem, PathPromptOptions, Platform, PlatformDispatcher, PlatformDisplay,
    PlatformInfo, PlatformKeyboardLayout, PlatformKeyboardMapper, PlatformTarget,
    PlatformTextSystem, PlatformWindow, Priority, RunnableVariant, Task, ThermalState,
    WindowAppearance, WindowParams,
};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

const REAL_WORKER_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug)]
pub struct WorkerRun {
    pub thread_id: thread::ThreadId,
    pub is_main_thread: bool,
    pub target_existed_before: bool,
    pub target_exists_after: bool,
}

#[derive(Clone)]
pub struct RealWorkerControl {
    ui_thread: thread::ThreadId,
    gate: Arc<(Mutex<bool>, Condvar)>,
    done: Arc<AtomicBool>,
}

impl RealWorkerControl {
    pub fn ui_thread(&self) -> thread::ThreadId {
        self.ui_thread
    }

    pub fn release_worker(&self) {
        let (lock, cvar) = &*self.gate;
        let mut paused = lock.lock().unwrap_or_else(|e| e.into_inner());
        *paused = false;
        cvar.notify_all();
    }

    pub fn finish(&self) {
        self.done.store(true, Ordering::Release);
    }
}

struct RealWorkerDispatcher {
    ui_thread: thread::ThreadId,
    bg_tx: Mutex<Option<mpsc::Sender<RunnableVariant>>>,
    main_tx: mpsc::Sender<RunnableVariant>,
    main_rx: Mutex<mpsc::Receiver<RunnableVariant>>,
}

impl RealWorkerDispatcher {
    fn new(
        probe_path: Option<PathBuf>,
        gate: Arc<(Mutex<bool>, Condvar)>,
    ) -> (
        Arc<Self>,
        Arc<Mutex<Vec<WorkerRun>>>,
        thread::JoinHandle<()>,
    ) {
        let ui_thread = thread::current().id();
        let (bg_tx, bg_rx) = mpsc::channel::<RunnableVariant>();
        let (main_tx, main_rx) = mpsc::channel::<RunnableVariant>();
        let runs = Arc::new(Mutex::new(Vec::new()));

        let dispatcher = Arc::new(Self {
            ui_thread,
            bg_tx: Mutex::new(Some(bg_tx)),
            main_tx,
            main_rx: Mutex::new(main_rx),
        });

        let worker_dispatcher = dispatcher.clone();
        let worker_runs = runs.clone();
        let handle = thread::Builder::new()
            .name("extension-data-real-worker".to_owned())
            .spawn(move || {
                while let Ok(runnable) = bg_rx.recv() {
                    let (lock, cvar) = &*gate;
                    let mut paused = lock.lock().unwrap_or_else(|e| e.into_inner());
                    while *paused {
                        paused = cvar.wait(paused).unwrap_or_else(|e| e.into_inner());
                    }
                    drop(paused);

                    let target_existed_before =
                        probe_path.as_ref().is_some_and(|path| path.exists());
                    let _ = runnable.run();
                    let target_exists_after = probe_path.as_ref().is_some_and(|path| path.exists());

                    worker_runs
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push(WorkerRun {
                            thread_id: thread::current().id(),
                            is_main_thread: worker_dispatcher.is_main_thread(),
                            target_existed_before,
                            target_exists_after,
                        });
                }
            })
            .expect("spawn extension-data real worker thread");

        (dispatcher, runs, handle)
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
                "timed out waiting for real-worker GPUI run loop to finish"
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

struct RealWorkerPlatform {
    background_executor: BackgroundExecutor,
    foreground_executor: ForegroundExecutor,
    text_system: Arc<dyn PlatformTextSystem>,
    dispatcher: Arc<RealWorkerDispatcher>,
    done: Arc<AtomicBool>,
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

    fn background_executor(&self) -> BackgroundExecutor {
        self.background_executor.clone()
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
        _options: WindowParams,
    ) -> gpui::Result<Box<dyn PlatformWindow>> {
        unimplemented!("RealWorkerPlatform does not open windows")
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
    ) -> futures::channel::oneshot::Receiver<gpui::Result<Option<Vec<PathBuf>>>> {
        futures::channel::oneshot::channel().1
    }

    fn prompt_for_new_path(
        &self,
        _directory: &Path,
        _suggested_name: Option<&str>,
    ) -> futures::channel::oneshot::Receiver<gpui::Result<Option<PathBuf>>> {
        futures::channel::oneshot::channel().1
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

    fn set_menus(&self, _menus: Vec<Menu>, _keymap: &Keymap) {}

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

    fn keyboard_mapper(&self) -> Rc<dyn PlatformKeyboardMapper> {
        Rc::new(DummyKeyboardMapper)
    }

    fn on_keyboard_layout_change(&self, _callback: Box<dyn FnMut()>) {}
}

struct WorkerGuard {
    dispatcher: Arc<RealWorkerDispatcher>,
    gate: Arc<(Mutex<bool>, Condvar)>,
    handle: Option<thread::JoinHandle<()>>,
}

impl Drop for WorkerGuard {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.gate;
        *lock.lock().unwrap_or_else(|e| e.into_inner()) = false;
        cvar.notify_all();
        self.dispatcher.close_worker();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
/// Runs a GPUI `Application` backed by a real non-test OS worker thread
/// (`cx.is_test() == false`) so production `cx.background_spawn` dispatch is
/// exercised directly.
pub fn run_with_real_worker(
    probe_path: Option<PathBuf>,
    pause_worker: bool,
    body: impl FnOnce(&mut App, RealWorkerControl) + 'static,
) -> Vec<WorkerRun> {
    let gate = Arc::new((Mutex::new(pause_worker), Condvar::new()));
    let (dispatcher, runs, handle) = RealWorkerDispatcher::new(probe_path, gate.clone());
    let done = Arc::new(AtomicBool::new(false));
    let control = RealWorkerControl {
        ui_thread: dispatcher.ui_thread,
        gate: gate.clone(),
        done: done.clone(),
    };
    let worker_guard = WorkerGuard {
        dispatcher: dispatcher.clone(),
        gate,
        handle: Some(handle),
    };

    let background_executor = BackgroundExecutor::new(dispatcher.clone());
    let foreground_executor = ForegroundExecutor::new(dispatcher.clone());
    let platform = Rc::new(RealWorkerPlatform {
        background_executor,
        foreground_executor,
        text_system: Arc::new(NoopTextSystem),
        dispatcher,
        done,
    });

    Application::with_platform(platform).run(move |cx| {
        assert!(
            !cx.is_test(),
            "real-worker platform must execute the production branch (cx.is_test() == false)"
        );
        body(cx, control);
    });

    // A task can wake its UI waiter before the worker records the final probe.
    drop(worker_guard);
    runs.lock().unwrap_or_else(|e| e.into_inner()).clone()
}
