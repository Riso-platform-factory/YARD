#![allow(dead_code)]

use futures::{
    FutureExt as _, StreamExt as _,
    channel::{mpsc as async_mpsc, oneshot},
};
use gpui::{
    Action, ActivityGuard, AnyWindowHandle, App, Application, AsyncApp, BackgroundExecutor, Bounds,
    Capslock, ClipboardItem, CursorStyle, DispatchEventResult, DummyKeyboardMapper,
    ForegroundExecutor, GpuSpecs, HeadlessAtlas, Keymap, Menu, MenuItem, Modifiers, NoopTextSystem,
    OperatingSystem, PathPromptOptions, Pixels, Platform, PlatformAtlas, PlatformDispatcher,
    PlatformDisplay, PlatformInfo, PlatformInput, PlatformInputHandler, PlatformKeyboardLayout,
    PlatformKeyboardMapper, PlatformTarget, PlatformTextSystem, PlatformWindow, Point, Priority,
    PromptButton, PromptLevel, RequestFrameOptions, RunnableVariant, Scene, Size, Task,
    ThermalState, WindowAppearance, WindowBackgroundAppearance, WindowBounds, WindowControlArea,
    WindowHandle, WindowOptions, WindowParams, WindowVisibility, px, size,
};
use lopdf::{Document, ObjectId};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use yard_shell::{
    Extension, LastWindowPolicy, PdfChooser, PdfChooserOutcome, PdfDestination, PdfExportFailure,
    PdfExportResult, PdfTemporaryFile, PdfWriteError, PdfWriter, Shell, default_pdf_writer,
    new_shell,
};
use yard_ui::{
    RichText,
    print_layout::{PrintDocument, PrintOptions},
};

const REAL_WORKER_TIMEOUT: Duration = Duration::from_secs(15);
const WORKER_THREADS: usize = 4;

pub const JOBS_PROMPT_TITLE: &str = "Background jobs are still running";
pub const KEEP_OPEN: &str = "Keep Open";
pub const CANCEL_AND_QUIT: &str = "Cancel Jobs and Quit";
pub const WAIT_AND_QUIT: &str = "Wait and Quit";
pub const EXPORT_JOB_TITLE: &str = "Export PDF";

pub struct PendingPrompt {
    pub level: PromptLevel,
    pub message: String,
    pub detail: Option<String>,
    pub answers: Vec<PromptButton>,
    responder: Option<oneshot::Sender<usize>>,
}

impl PendingPrompt {
    pub fn labels(&self) -> Vec<String> {
        self.answers
            .iter()
            .map(|button| button.label().to_string())
            .collect()
    }

    pub fn answer_label(mut self, label: &str) {
        let index = self
            .answers
            .iter()
            .position(|button| button.label().as_ref() == label)
            .unwrap_or_else(|| {
                panic!(
                    "prompt {:?} has no button {:?}; buttons were {:?}",
                    self.message,
                    label,
                    self.labels()
                )
            });
        if let Some(tx) = self.responder.take() {
            let _ = tx.send(index);
        }
    }
}

#[derive(Clone, Debug)]
pub struct RecordedPrompt {
    pub level: PromptLevel,
    pub message: String,
    pub detail: Option<String>,
    pub labels: Vec<String>,
}

/// A two-thread synchronization gate backed by a `Condvar` whose release guard
/// always unblocks on `Drop`, so failing assertions or unexpected quits never
/// deadlock background worker threads during cleanup.
pub struct Gate {
    arrived: Mutex<Option<oneshot::Sender<()>>>,
    released: Mutex<bool>,
    condvar: Condvar,
}

impl Gate {
    pub fn new() -> (Arc<Self>, oneshot::Receiver<()>, GateRelease) {
        let (tx, rx) = oneshot::channel();
        let gate = Arc::new(Self {
            arrived: Mutex::new(Some(tx)),
            released: Mutex::new(false),
            condvar: Condvar::new(),
        });
        let release = GateRelease(gate.clone());
        (gate, rx, release)
    }

    pub fn wait(&self) {
        if let Some(tx) = self
            .arrived
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            let _ = tx.send(());
        }
        let mut released = self.released.lock().unwrap_or_else(|e| e.into_inner());
        while !*released {
            released = self
                .condvar
                .wait(released)
                .unwrap_or_else(|e| e.into_inner());
        }
    }

    pub fn release(&self) {
        let mut released = self.released.lock().unwrap_or_else(|e| e.into_inner());
        if !*released {
            *released = true;
            self.condvar.notify_all();
        }
    }
}

pub struct GateRelease(Arc<Gate>);

impl GateRelease {
    pub fn release(self) {
        self.0.release();
    }
}

impl Drop for GateRelease {
    fn drop(&mut self) {
        self.0.release();
    }
}

#[derive(Default)]
pub struct HookWriterState {
    pub write_gate_after: Option<Arc<Gate>>,
    pub commit_gate_before: Option<Arc<Gate>>,
    pub fail_commit: Option<PdfWriteError>,
    pub write_calls: AtomicUsize,
    pub commit_calls: AtomicUsize,
    pub remove_calls: AtomicUsize,
}

pub struct HookWriter {
    inner: Arc<dyn PdfWriter>,
    state: Arc<Mutex<HookWriterState>>,
}

impl HookWriter {
    pub fn new() -> (Arc<Self>, Arc<Mutex<HookWriterState>>) {
        let state = Arc::new(Mutex::new(HookWriterState::default()));
        let writer = Arc::new(Self {
            inner: default_pdf_writer(),
            state: state.clone(),
        });
        (writer, state)
    }
}

impl PdfWriter for HookWriter {
    fn write_temp(
        &self,
        temp: &mut PdfTemporaryFile,
        bytes: &[u8],
    ) -> Result<(), PdfExportFailure> {
        let write_gate_after = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.write_calls.fetch_add(1, Ordering::SeqCst);
            state.write_gate_after.take()
        };
        let result = self.inner.write_temp(temp, bytes);
        if let Some(gate) = write_gate_after {
            gate.wait();
        }
        result
    }

    fn commit_temp(
        &self,
        temp: &PdfTemporaryFile,
        target: &Path,
        overwrite: bool,
    ) -> Result<(), PdfWriteError> {
        let (gate, fail_commit) = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.commit_calls.fetch_add(1, Ordering::SeqCst);
            (state.commit_gate_before.take(), state.fail_commit.take())
        };
        if let Some(gate) = gate {
            gate.wait();
        }
        if let Some(error) = fail_commit {
            return Err(error);
        }
        self.inner.commit_temp(temp, target, overwrite)
    }

    fn remove_temp(&self, temp: &PdfTemporaryFile) -> Result<(), PdfExportFailure> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove_calls
            .fetch_add(1, Ordering::SeqCst);
        self.inner.remove_temp(temp)
    }
}

#[derive(Clone)]
pub struct ManualChooser {
    outcomes: Arc<Mutex<VecDeque<PdfChooserOutcome>>>,
    manual: Arc<AtomicBool>,
    pending_tx: async_mpsc::UnboundedSender<oneshot::Sender<PdfChooserOutcome>>,
    pending_rx:
        Arc<Mutex<Option<async_mpsc::UnboundedReceiver<oneshot::Sender<PdfChooserOutcome>>>>>,
    calls: Arc<AtomicUsize>,
}

impl ManualChooser {
    pub fn new(manual: bool) -> Self {
        let (pending_tx, pending_rx) = async_mpsc::unbounded();
        Self {
            outcomes: Arc::new(Mutex::new(VecDeque::new())),
            manual: Arc::new(AtomicBool::new(manual)),
            pending_tx,
            pending_rx: Arc::new(Mutex::new(Some(pending_rx))),
            calls: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub fn push(&self, outcome: PdfChooserOutcome) {
        self.outcomes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push_back(outcome);
    }

    pub fn set_manual(&self, manual: bool) {
        self.manual.store(manual, Ordering::Release);
    }

    pub fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    pub fn take_receiver(
        &self,
    ) -> async_mpsc::UnboundedReceiver<oneshot::Sender<PdfChooserOutcome>> {
        self.pending_rx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .expect("ManualChooser receiver taken once")
    }
}

impl PdfChooser for ManualChooser {
    fn choose(
        &self,
        _directory: &Path,
        _suggested_name: &str,
        _window: AnyWindowHandle,
        _cx: &mut App,
    ) -> oneshot::Receiver<PdfChooserOutcome> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        if self.manual.load(Ordering::Acquire) {
            let _ = self.pending_tx.unbounded_send(tx);
        } else if let Some(outcome) = self
            .outcomes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop_front()
        {
            let _ = tx.send(outcome);
        }
        rx
    }
}

type ShouldCloseCallbacks = Rc<RefCell<HashMap<AnyWindowHandle, Box<dyn FnMut() -> bool>>>>;
type OnQuitCallback = Rc<RefCell<Option<Box<dyn FnMut() -> bool>>>>;
type OnQuitHook = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;

#[derive(Clone)]
pub struct ExportQuitControl {
    done: Arc<AtomicBool>,
    quit_requested: Arc<AtomicBool>,
    quit_calls: Arc<AtomicUsize>,
    on_quit_hook: OnQuitHook,
    prompts_rx: Arc<Mutex<Option<async_mpsc::UnboundedReceiver<PendingPrompt>>>>,
    recorded_prompts: Arc<Mutex<Vec<RecordedPrompt>>>,
    should_close: ShouldCloseCallbacks,
    gates: Arc<Mutex<Vec<Arc<Gate>>>>,
}

impl ExportQuitControl {
    pub fn finish(&self) {
        self.release_all_gates();
        self.done.store(true, Ordering::Release);
    }

    pub fn quit_calls(&self) -> usize {
        self.quit_calls.load(Ordering::SeqCst)
    }

    pub fn on_platform_quit(&self, hook: impl FnOnce() + Send + 'static) {
        *self.on_quit_hook.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(hook));
    }

    pub fn register_gate(&self, gate: Arc<Gate>) {
        self.gates
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(gate);
    }

    fn release_all_gates(&self) {
        for gate in self
            .gates
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain(..)
        {
            gate.release();
        }
    }

    pub fn take_prompt_receiver(&self) -> async_mpsc::UnboundedReceiver<PendingPrompt> {
        self.prompts_rx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .expect("prompt receiver taken once")
    }

    pub fn recorded_prompts(&self) -> Vec<RecordedPrompt> {
        self.recorded_prompts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Invokes GPUI's registered `on_should_close` callback for `window`.
    /// Must be called on the UI thread outside any `cx.update` borrow.
    pub fn simulate_close(&self, window: AnyWindowHandle) -> bool {
        let mut callback = self
            .should_close
            .borrow_mut()
            .remove(&window)
            .expect("window has an on_should_close handler");
        let allow = callback();
        self.should_close.borrow_mut().insert(window, callback);
        allow
    }
}

struct MultiWorkerDispatcher {
    ui_thread: thread::ThreadId,
    bg_tx: Arc<(Mutex<Option<mpsc::Sender<RunnableVariant>>>, Condvar)>,
    main_tx: mpsc::Sender<RunnableVariant>,
    main_rx: Mutex<mpsc::Receiver<RunnableVariant>>,
}

impl MultiWorkerDispatcher {
    fn new() -> (Arc<Self>, Vec<thread::JoinHandle<()>>) {
        let ui_thread = thread::current().id();
        let (bg_tx, bg_rx) = mpsc::channel::<RunnableVariant>();
        let bg_rx = Arc::new(Mutex::new(bg_rx));
        let (main_tx, main_rx) = mpsc::channel::<RunnableVariant>();

        let dispatcher = Arc::new(Self {
            ui_thread,
            bg_tx: Arc::new((Mutex::new(Some(bg_tx)), Condvar::new())),
            main_tx,
            main_rx: Mutex::new(main_rx),
        });

        let mut handles = Vec::with_capacity(WORKER_THREADS);
        for index in 0..WORKER_THREADS {
            let rx = bg_rx.clone();
            handles.push(
                thread::Builder::new()
                    .name(format!("export-quit-worker-{index}"))
                    .spawn(move || {
                        loop {
                            let runnable = {
                                let guard = rx.lock().unwrap_or_else(|e| e.into_inner());
                                guard.recv()
                            };
                            match runnable {
                                Ok(runnable) => {
                                    let _ = runnable.run();
                                }
                                Err(_) => break,
                            }
                        }
                    })
                    .expect("spawn export-quit worker thread"),
            );
        }

        (dispatcher, handles)
    }

    fn close_workers(&self) {
        let (lock, wake) = &*self.bg_tx;
        lock.lock().unwrap_or_else(|e| e.into_inner()).take();
        wake.notify_all();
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
                "timed out waiting for export-quit real-worker GPUI run loop to finish"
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

impl PlatformDispatcher for MultiWorkerDispatcher {
    fn is_main_thread(&self) -> bool {
        thread::current().id() == self.ui_thread
    }

    fn dispatch(&self, runnable: RunnableVariant, _priority: Priority) {
        let (lock, _) = &*self.bg_tx;
        let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(tx) = guard.as_ref() {
            let _ = tx.send(runnable);
        }
    }

    fn dispatch_on_main_thread(&self, runnable: RunnableVariant, _priority: Priority) {
        let _ = self.main_tx.send(runnable);
    }

    fn dispatch_after(&self, duration: Duration, runnable: RunnableVariant) {
        let bg_tx = self.bg_tx.clone();
        thread::spawn(move || {
            let (lock, wake) = &*bg_tx;
            let deadline = Instant::now() + duration;
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            while guard.is_some() {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    if let Some(tx) = guard.as_ref() {
                        let _ = tx.send(runnable);
                    }
                    return;
                }
                let (next, _) = wake
                    .wait_timeout(guard, remaining)
                    .unwrap_or_else(|e| e.into_inner());
                guard = next;
            }
        });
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
    handle: AnyWindowHandle,
    bounds: Bounds<Pixels>,
    sprite_atlas: Arc<dyn PlatformAtlas>,
    input_handler: Option<PlatformInputHandler>,
    active_window: Arc<Mutex<Option<AnyWindowHandle>>>,
    prompts_tx: async_mpsc::UnboundedSender<PendingPrompt>,
    recorded_prompts: Arc<Mutex<Vec<RecordedPrompt>>>,
    should_close: ShouldCloseCallbacks,
}

impl StubPlatformWindow {
    fn new(
        handle: AnyWindowHandle,
        params: WindowParams,
        active_window: Arc<Mutex<Option<AnyWindowHandle>>>,
        prompts_tx: async_mpsc::UnboundedSender<PendingPrompt>,
        recorded_prompts: Arc<Mutex<Vec<RecordedPrompt>>>,
        should_close: ShouldCloseCallbacks,
    ) -> Self {
        let bounds = params.window_bounds.get_bounds();
        let bounds = if bounds.size.width > px(0.) && bounds.size.height > px(0.) {
            bounds
        } else {
            Bounds::new(Point::default(), size(px(800.), px(600.)))
        };
        *active_window.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
        Self {
            handle,
            bounds,
            sprite_atlas: Arc::new(HeadlessAtlas::default()),
            input_handler: None,
            active_window,
            prompts_tx,
            recorded_prompts,
            should_close,
        }
    }
}

impl Drop for StubPlatformWindow {
    fn drop(&mut self) {
        let mut active = self.active_window.lock().unwrap_or_else(|e| e.into_inner());
        if *active == Some(self.handle) {
            *active = None;
        }
        self.should_close.borrow_mut().remove(&self.handle);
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
        level: PromptLevel,
        msg: &str,
        detail: Option<&str>,
        answers: &[PromptButton],
    ) -> Option<oneshot::Receiver<usize>> {
        let (tx, rx) = oneshot::channel();
        self.recorded_prompts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(RecordedPrompt {
                level,
                message: msg.to_owned(),
                detail: detail.map(str::to_owned),
                labels: answers
                    .iter()
                    .map(|button| button.label().to_string())
                    .collect(),
            });
        let _ = self.prompts_tx.unbounded_send(PendingPrompt {
            level,
            message: msg.to_owned(),
            detail: detail.map(str::to_owned),
            answers: answers.to_vec(),
            responder: Some(tx),
        });
        Some(rx)
    }

    fn activate(&self) {
        *self.active_window.lock().unwrap_or_else(|e| e.into_inner()) = Some(self.handle);
    }

    fn is_active(&self) -> bool {
        *self.active_window.lock().unwrap_or_else(|e| e.into_inner()) == Some(self.handle)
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

    fn on_should_close(&self, callback: Box<dyn FnMut() -> bool>) {
        self.should_close.borrow_mut().insert(self.handle, callback);
    }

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

struct ExportQuitPlatform {
    background_executor: BackgroundExecutor,
    foreground_executor: ForegroundExecutor,
    text_system: Arc<dyn PlatformTextSystem>,
    dispatcher: Arc<MultiWorkerDispatcher>,
    done: Arc<AtomicBool>,
    quit_requested: Arc<AtomicBool>,
    quit_calls: Arc<AtomicUsize>,
    on_quit_callback: OnQuitCallback,
    on_quit_hook: OnQuitHook,
    active_window: Arc<Mutex<Option<AnyWindowHandle>>>,
    prompts_tx: async_mpsc::UnboundedSender<PendingPrompt>,
    recorded_prompts: Arc<Mutex<Vec<RecordedPrompt>>>,
    should_close: ShouldCloseCallbacks,
}

impl Platform for ExportQuitPlatform {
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
        if self.quit_requested.load(Ordering::Acquire) {
            let callback = self.on_quit_callback.borrow_mut().take();
            if let Some(mut callback) = callback {
                let _ = callback();
            }
        }
    }

    fn quit(&self) {
        self.quit_calls.fetch_add(1, Ordering::SeqCst);
        if let Some(hook) = self
            .on_quit_hook
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            hook();
        }
        self.quit_requested.store(true, Ordering::Release);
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
        *self.active_window.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn open_window(
        &self,
        handle: AnyWindowHandle,
        options: WindowParams,
    ) -> gpui::Result<Box<dyn PlatformWindow>> {
        Ok(Box::new(StubPlatformWindow::new(
            handle,
            options,
            self.active_window.clone(),
            self.prompts_tx.clone(),
            self.recorded_prompts.clone(),
            self.should_close.clone(),
        )))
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

    fn on_quit(&self, callback: Box<dyn FnMut() -> bool>) {
        *self.on_quit_callback.borrow_mut() = Some(callback);
    }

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
        unimplemented!("ExportQuitPlatform has no app bundle path")
    }

    fn path_for_auxiliary_executable(&self, _name: &str) -> gpui::Result<PathBuf> {
        unimplemented!("ExportQuitPlatform has no auxiliary executables")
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
    dispatcher: Arc<MultiWorkerDispatcher>,
    gates: Arc<Mutex<Vec<Arc<Gate>>>>,
    handles: Vec<thread::JoinHandle<()>>,
}

impl Drop for WorkerGuard {
    fn drop(&mut self) {
        for gate in self
            .gates
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain(..)
        {
            gate.release();
        }
        self.dispatcher.close_workers();
        for handle in self.handles.drain(..) {
            let _ = handle.join();
        }
    }
}

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
/// Runs a headless GPUI `Application` backed by real worker threads, a prompt
/// recording seam, `on_should_close` simulation, and GPUI's `on_quit` shutdown
/// hook.
pub fn run_app(body: impl FnOnce(&mut App, ExportQuitControl) + 'static) -> ExportQuitControl {
    let (dispatcher, handles) = MultiWorkerDispatcher::new();
    let done = Arc::new(AtomicBool::new(false));
    let quit_requested = Arc::new(AtomicBool::new(false));
    let quit_calls = Arc::new(AtomicUsize::new(0));
    let on_quit_hook: OnQuitHook = Arc::new(Mutex::new(None));
    let active_window = Arc::new(Mutex::new(None));
    let (prompts_tx, prompts_rx) = async_mpsc::unbounded();
    let recorded_prompts = Arc::new(Mutex::new(Vec::new()));
    let should_close: ShouldCloseCallbacks = Rc::new(RefCell::new(HashMap::new()));
    let gates = Arc::new(Mutex::new(Vec::new()));

    let control = ExportQuitControl {
        done: done.clone(),
        quit_requested: quit_requested.clone(),
        quit_calls: quit_calls.clone(),
        on_quit_hook: on_quit_hook.clone(),
        prompts_rx: Arc::new(Mutex::new(Some(prompts_rx))),
        recorded_prompts: recorded_prompts.clone(),
        should_close: should_close.clone(),
        gates: gates.clone(),
    };
    let _worker_guard = WorkerGuard {
        dispatcher: dispatcher.clone(),
        gates,
        handles,
    };

    let background_executor = BackgroundExecutor::new(dispatcher.clone());
    let foreground_executor = ForegroundExecutor::new(dispatcher.clone());
    let platform = Rc::new(ExportQuitPlatform {
        background_executor,
        foreground_executor,
        text_system: Arc::new(NoopTextSystem),
        dispatcher,
        done,
        quit_requested,
        quit_calls,
        on_quit_callback: Rc::new(RefCell::new(None)),
        on_quit_hook,
        active_window,
        prompts_tx,
        recorded_prompts,
        should_close,
    });

    let body_control = control.clone();
    Application::with_platform(platform).run(move |cx| {
        body(cx, body_control);
    });
    control
}

/// Initializes YARD shell, i18n (`en`), quit handling, background jobs, and the
/// production `last-window-closed` decision handler.
pub fn init_production_shell(cx: &mut App) -> Extension {
    yard_settings::init(cx);
    yard_i18n::init(cx);
    yard_i18n::set_system_locale_for_tests(cx, Some("en"));
    yard_ui::init(cx);
    yard_shell::bind_default_keys(cx);
    yard_shell::install_background_jobs_status(cx);
    yard_shell::handle_quit(cx);
    cx.set_quit_mode(gpui::QuitMode::Explicit);
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() || yard_shell::last_window_close_pending(cx) {
            cx.defer(last_window_closed);
        }
    })
    .detach();
    Extension::new(cx, "notes").unwrap()
}

fn last_window_closed(cx: &mut App) {
    if !cx.windows().is_empty() {
        yard_shell::finish_last_window_close(false, cx, |_| {});
        return;
    }
    let policy = yard_shell::last_window_policy(cx);
    let keep_alive = yard_shell::has_keep_alive(cx);
    let _group = tracing::info_span!("last-window-closed", ?policy, keep_alive).entered();
    let stay_alive = keep_alive
        || match policy {
            LastWindowPolicy::PlatformDefault => cfg!(target_os = "macos"),
            LastWindowPolicy::Quit => false,
            LastWindowPolicy::KeepAlive => true,
        };
    if !yard_shell::finish_last_window_close(!stay_alive, cx, |cx| {
        tracing::debug!("quitting");
        cx.quit();
    }) {
        tracing::debug!("staying alive");
    }
}

pub fn open_shell_window(cx: &mut App) -> gpui::Task<WindowHandle<Shell>> {
    let task = cx.open_window(WindowOptions::default(), new_shell);
    cx.spawn(async move |_| task.await.unwrap())
}

/// Yields to the foreground executor so every already-ready foreground task
/// (and tasks they wake) runs before this async task resumes.
pub async fn yield_foreground(cx: &AsyncApp, turns: usize) {
    let executor = cx.foreground_executor();
    for _ in 0..turns {
        executor.spawn(async {}).await;
    }
}

pub async fn next_prompt_with_timeout(
    prompts: &mut async_mpsc::UnboundedReceiver<PendingPrompt>,
    cx: &AsyncApp,
    timeout: Duration,
) -> Option<PendingPrompt> {
    let timer = cx.background_executor().timer(timeout);
    futures::select! {
        prompt = prompts.next().fuse() => prompt,
        _ = futures::FutureExt::fuse(timer) => None,
    }
}

pub async fn wait_with_timeout<T>(
    rx: oneshot::Receiver<T>,
    cx: &AsyncApp,
    timeout: Duration,
) -> Option<T> {
    let timer = cx.background_executor().timer(timeout);
    futures::select! {
        value = rx.fuse() => value.ok(),
        _ = futures::FutureExt::fuse(timer) => None,
    }
}

pub fn start_export(
    ext: &Extension,
    window: WindowHandle<Shell>,
    cx: &mut App,
    document: PrintDocument,
    options: PrintOptions,
    destination: PdfDestination,
) -> (
    Arc<Mutex<Vec<PdfExportResult>>>,
    oneshot::Receiver<PdfExportResult>,
) {
    let results = Arc::new(Mutex::new(Vec::new()));
    let sink = results.clone();
    let (tx, rx) = oneshot::channel();
    let mut tx = Some(tx);
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            ext.export_pdf(document, options, destination, window, cx, move |res, _| {
                sink.lock().unwrap_or_else(|e| e.into_inner()).push(res);
                if let Some(tx) = tx.take() {
                    let _ = tx.send(res);
                }
            });
        })
        .unwrap();
    (results, rx)
}

pub fn sample_document(marker: &str) -> PrintDocument {
    let rich = RichText::new()
        .bold(marker)
        .text("\nAcceptance fixture text for PDF export at quit.\n");
    PrintDocument::from_rich_text(&rich)
}

/// Builds a multi-page document with `paragraphs` distinct paragraphs so layout
/// exercises per-paragraph cancellation checks.
pub fn long_document(marker: &str, paragraphs: usize) -> PrintDocument {
    let mut rich = RichText::new().bold(marker);
    for idx in 1..=paragraphs {
        rich = rich.text(format!(
            "\n{marker} paragraph {idx:04}: cooperative cancellation stops long PDF layout between paragraphs without waiting for the entire document to paginate."
        ));
    }
    PrintDocument::from_rich_text(&rich)
}

pub fn dir_entries(dir: &Path) -> Vec<PathBuf> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .expect("read export directory")
        .map(|entry| entry.expect("dir entry").path())
        .collect();
    entries.sort();
    entries
}

pub fn has_staging_dir(dir: &Path) -> bool {
    dir_entries(dir).iter().any(|path| {
        path.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with(".yard-pdf-"))
    })
}

pub fn assert_reopens_with_lopdf(path: &Path, expected_pages: usize, expected_marker: &str) {
    let bytes = fs::read(path).expect("read exported PDF");
    assert!(bytes.starts_with(b"%PDF-"), "missing PDF header");
    let doc = Document::load_mem(&bytes).expect("reopen exported PDF with lopdf");
    let pages: Vec<(u32, ObjectId)> = doc.get_pages().into_iter().collect();
    assert_eq!(pages.len(), expected_pages);
    let mut text = String::new();
    for (page_num, _) in pages {
        text.push_str(&doc.extract_text(&[page_num]).expect("extract PDF text"));
    }
    assert!(
        text.contains(expected_marker),
        "PDF text must contain {expected_marker:?}, got:\n{text}"
    );
}
