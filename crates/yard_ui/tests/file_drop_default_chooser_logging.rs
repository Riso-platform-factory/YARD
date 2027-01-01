//! Runs `FileDropTarget`'s default chooser against a stub `Platform` whose
//! `prompt_for_paths` returns real GPUI errors (GPUI's `TestPlatform` only
//! supports `Option<Vec<PathBuf>>`, not `Err`).

use futures::channel::oneshot;
use gpui::{
    A11yCallbacks, Action, ActivityGuard, AnyWindowHandle, AppContext as _, Application, Bounds,
    Capslock, ClipboardItem, Context, CursorStyle, DispatchEventResult, ForegroundExecutor,
    GpuSpecs, HeadlessAtlas, IntoElement, Keymap, MenuItem, Modifiers, NoopTextSystem,
    OperatingSystem, ParentElement, PathPromptOptions, Pixels, Platform, PlatformAtlas,
    PlatformDispatcher, PlatformDisplay, PlatformInfo, PlatformInput, PlatformInputHandler,
    PlatformKeyboardLayout, PlatformTarget, PlatformTextSystem, PlatformWindow, Point, Priority,
    PromptButton, PromptLevel, Render, RequestFrameOptions, Role, RunnableVariant, Scene, Size,
    Styled, Task, ThermalState, Window, WindowAppearance, WindowBackgroundAppearance, WindowBounds,
    WindowControlArea, WindowOptions, WindowParams, WindowVisibility,
    accesskit::{Action as A11yAction, ActionRequest, Live, TreeId, TreeUpdate},
    div, px, size,
};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use std::{
    cell::RefCell,
    collections::VecDeque,
    ffi::OsString,
    fmt, fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use yard_ui::drag_drop::{FileDropTarget, FilesDropped};

const NO_PORTAL: &str =
    "Couldn't open file picker due to missing xdg-desktop-portal implementation.";
const DBUS_SERVICE_UNKNOWN: &str = "ZBus Error: org.freedesktop.DBus.Error.ServiceUnknown: The name org.freedesktop.portal.Desktop was not provided by any .service files";
const UNAVAILABLE_EN: &str = "No file chooser is available. On Linux, install xdg-desktop-portal and the backend for your desktop.";
const FAILED_EN: &str = "The file chooser could not be opened.";
const CANCELLED_EN: &str = "File selection cancelled";
const LOG_MSG: &str = "could not show file drop chooser";

#[derive(Debug)]
struct WrappedError(std::io::Error);

impl fmt::Display for WrappedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("drop-outer-wrap /tmp/yard-private-drop-wrap/secret.png")
    }
}

impl std::error::Error for WrappedError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

struct InlineDispatcher {
    ui_thread: thread::ThreadId,
    main_queue: Mutex<VecDeque<RunnableVariant>>,
    timers: Mutex<Vec<(Instant, RunnableVariant)>>,
}

impl InlineDispatcher {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            ui_thread: thread::current().id(),
            main_queue: Mutex::new(VecDeque::new()),
            timers: Mutex::new(Vec::new()),
        })
    }

    fn drain_due_timers(&self) {
        let now = Instant::now();
        let mut timers = self.timers.lock().unwrap();
        let mut due = Vec::new();
        let mut pending = Vec::new();
        for (deadline, runnable) in timers.drain(..) {
            if deadline <= now {
                due.push(runnable);
            } else {
                pending.push((deadline, runnable));
            }
        }
        *timers = pending;
        drop(timers);
        let mut queue = self.main_queue.lock().unwrap();
        queue.extend(due);
    }

    fn drain(&self) {
        loop {
            self.drain_due_timers();
            let next = self.main_queue.lock().unwrap().pop_front();
            match next {
                Some(runnable) => {
                    let _ = runnable.run();
                }
                None => return,
            }
        }
    }
}

impl PlatformDispatcher for InlineDispatcher {
    fn is_main_thread(&self) -> bool {
        thread::current().id() == self.ui_thread
    }

    fn dispatch(&self, runnable: RunnableVariant, _priority: Priority) {
        self.main_queue.lock().unwrap().push_back(runnable);
    }

    fn dispatch_on_main_thread(&self, runnable: RunnableVariant, _priority: Priority) {
        self.main_queue.lock().unwrap().push_back(runnable);
    }

    fn dispatch_after(&self, duration: Duration, runnable: RunnableVariant) {
        self.timers
            .lock()
            .unwrap()
            .push((Instant::now() + duration, runnable));
    }

    fn spawn_realtime(&self, f: Box<dyn FnOnce() + Send>) {
        f();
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

type SharedCallbacks = Arc<Mutex<Option<A11yCallbacks>>>;
type SharedTree = Arc<Mutex<Option<TreeUpdate>>>;

struct StubWindow {
    bounds: Bounds<Pixels>,
    atlas: Arc<dyn PlatformAtlas>,
    a11y_callbacks: SharedCallbacks,
    latest_tree: SharedTree,
    input_handler: Option<PlatformInputHandler>,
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
        Point::default()
    }
    fn modifiers(&self) -> Modifiers {
        Modifiers::none()
    }
    fn capslock(&self) -> Capslock {
        Capslock::default()
    }
    fn set_input_handler(&mut self, handler: PlatformInputHandler) {
        self.input_handler = Some(handler);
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
        self.atlas.clone()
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

type PromptQueue = Arc<Mutex<VecDeque<Option<gpui::Result<Option<Vec<PathBuf>>>>>>>;

struct StubPlatform {
    foreground_executor: ForegroundExecutor,
    text_system: Arc<dyn PlatformTextSystem>,
    dispatcher: Arc<InlineDispatcher>,
    done: Arc<AtomicBool>,
    a11y_callbacks: SharedCallbacks,
    latest_tree: SharedTree,
    prompts: PromptQueue,
    prompt_calls: Arc<Mutex<usize>>,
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
        self.dispatcher.drain();
        assert!(
            self.done.load(Ordering::Acquire),
            "test body did not complete"
        );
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
        let bounds = options.window_bounds.get_bounds();
        let bounds = if bounds.size.width > px(0.) && bounds.size.height > px(0.) {
            bounds
        } else {
            Bounds::new(Point::default(), size(px(460.), px(280.)))
        };
        Ok(Box::new(StubWindow {
            bounds,
            atlas: Arc::new(HeadlessAtlas::default()),
            a11y_callbacks: self.a11y_callbacks.clone(),
            latest_tree: self.latest_tree.clone(),
            input_handler: None,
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
        *self.prompt_calls.lock().unwrap() += 1;
        let (tx, rx) = oneshot::channel();
        if let Some(Some(result)) = self.prompts.lock().unwrap().pop_front() {
            let _ = tx.send(result);
        }
        rx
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
        unimplemented!()
    }
    fn path_for_auxiliary_executable(&self, _name: &str) -> gpui::Result<PathBuf> {
        unimplemented!()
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

struct Host(gpui::Entity<FileDropTarget>);

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

#[test]
fn default_drop_chooser_distinguishes_portal_unavailable_from_failed_and_logs_without_paths() {
    let fixture = tempfile::tempdir().unwrap();
    let valid_file = fixture.path().join("picture.png");
    fs::write(&valid_file, []).unwrap();

    let dispatcher = InlineDispatcher::new();
    let done = Arc::new(AtomicBool::new(false));
    let a11y_callbacks: SharedCallbacks = Arc::new(Mutex::new(None));
    let latest_tree: SharedTree = Arc::new(Mutex::new(None));
    let prompts: PromptQueue = Arc::new(Mutex::new(VecDeque::new()));
    let prompt_calls = Arc::new(Mutex::new(0usize));

    let platform = Rc::new(StubPlatform {
        foreground_executor: ForegroundExecutor::new(dispatcher.clone()),
        text_system: Arc::new(NoopTextSystem),
        dispatcher: dispatcher.clone(),
        done: done.clone(),
        a11y_callbacks: a11y_callbacks.clone(),
        latest_tree: latest_tree.clone(),
        prompts: prompts.clone(),
        prompt_calls: prompt_calls.clone(),
    });

    let failures: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let failures_out = failures.clone();
    type CaseOutcome = (&'static str, Option<log::Level>, String);
    let case_outcomes: Arc<Mutex<Vec<CaseOutcome>>> = Arc::new(Mutex::new(Vec::new()));
    let case_outcomes_run = case_outcomes.clone();

    let all_cases: Vec<(&'static str, Option<log::Level>)> = vec![
        ("direct-portal", Some(log::Level::Warn)),
        ("wrapped-portal", Some(log::Level::Warn)),
        ("dbus-service-unknown", Some(log::Level::Warn)),
        ("resembles-portal", Some(log::Level::Error)),
        ("generic-error", Some(log::Level::Error)),
        ("cancelled", None),
        ("no-answer", None),
        ("accepted-after-failure", None),
    ];

    yard_log_capture::capture_logs(|trace| {
        Application::with_platform(platform).run(move |cx| {
            yard_settings::init(cx);
            yard_i18n::init(cx);
            yard_ui::init(cx);

            let target = cx.new(|_| FileDropTarget::new("artwork", "Import artwork"));
            let batches: Rc<RefCell<Vec<Vec<PathBuf>>>> = Rc::new(RefCell::new(Vec::new()));
            let batches_cb = batches.clone();
            cx.subscribe(&target, move |_, event: &FilesDropped, _| {
                batches_cb.borrow_mut().push(event.paths.clone());
            })
            .detach();

            let host_target = target.clone();
            let open_task = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Point::default(),
                        size(px(460.), px(280.)),
                    ))),
                    ..Default::default()
                },
                move |_, cx| cx.new(|_| Host(host_target.clone())),
            );
            let done_for_task = done.clone();
            cx.spawn(async move |cx| {
                let window = open_task.await.unwrap();
                let any_window = AnyWindowHandle::from(window);
                let draw = |cx: &mut gpui::AsyncApp| {
                    cx.update(|cx| {
                        any_window
                            .update(cx, |_, window, cx| {
                                window.refresh();
                                let _ = window.draw(cx);
                            })
                            .unwrap();
                    });
                };
                let status = |cx: &mut gpui::AsyncApp| {
                    cx.update(|cx| {
                        any_window
                            .update(cx, |_, window, _| {
                                let update = window
                                    .last_a11y_tree_update()
                                    .expect("AccessKit tree update");
                                let (_, node) = update
                                    .nodes
                                    .iter()
                                    .find(|(_, node)| node.role() == Role::Status)
                                    .expect("accessible status node");
                                assert_eq!(node.live(), Some(Live::Polite));
                                assert_eq!(node.label(), node.value());
                                node.label().unwrap().to_owned()
                            })
                            .unwrap()
                    })
                };
                let settle = async |cx: &mut gpui::AsyncApp| {
                    for _ in 0..16 {
                        let (tx, rx) = oneshot::channel();
                        cx.update(|cx| {
                            cx.foreground_executor()
                                .spawn(async move {
                                    let _ = tx.send(());
                                })
                                .detach();
                        });
                        let _ = rx.await;
                    }
                };

                draw(cx);
                // Activate AccessKit so GPUI builds the button node and wires Action::Click.
                {
                    let guard = a11y_callbacks.lock().unwrap_or_else(|e| e.into_inner());
                    let callbacks = guard
                        .as_ref()
                        .expect("a11y_init called when opening window");
                    let _ = (callbacks.activation)();
                }
                draw(cx);
                let button_node_id = latest_tree
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_ref()
                    .expect("AccessKit tree published after activation and draw")
                    .nodes
                    .iter()
                    .find_map(|(id, node)| {
                        (node.role() == Role::Button && node.label() == Some("Choose files"))
                            .then_some(*id)
                    })
                    .expect("Choose files button node present in AccessKit tree");

                type ChooserCase = (
                    &'static str,
                    Option<gpui::Result<Option<Vec<PathBuf>>>>,
                    &'static str,
                    Option<log::Level>,
                    Vec<Vec<PathBuf>>,
                );
                let cases: Vec<ChooserCase> = vec![
                    (
                        "direct-portal",
                        Some(Err(std::io::Error::other(NO_PORTAL).into())),
                        UNAVAILABLE_EN,
                        Some(log::Level::Warn),
                        vec![],
                    ),
                    (
                        "wrapped-portal",
                        Some(Err(WrappedError(std::io::Error::other(NO_PORTAL)).into())),
                        UNAVAILABLE_EN,
                        Some(log::Level::Warn),
                        vec![],
                    ),
                    (
                        "dbus-service-unknown",
                        Some(Err(std::io::Error::other(DBUS_SERVICE_UNKNOWN).into())),
                        UNAVAILABLE_EN,
                        Some(log::Level::Warn),
                        vec![],
                    ),
                    (
                        "resembles-portal",
                        Some(Err(std::io::Error::other(
                            "Prefix: Couldn't open file picker due to missing xdg-desktop-portal implementation.",
                        )
                        .into())),
                        FAILED_EN,
                        Some(log::Level::Error),
                        vec![],
                    ),
                    (
                        "generic-error",
                        Some(Err(std::io::Error::other(
                            "native-drop-detail-99: /tmp/yard-private-drop-99/secret.png",
                        )
                        .into())),
                        FAILED_EN,
                        Some(log::Level::Error),
                        vec![],
                    ),
                    ("cancelled", Some(Ok(None)), CANCELLED_EN, None, vec![]),
                    ("no-answer", None, CANCELLED_EN, None, vec![]),
                    (
                        "accepted-after-failure",
                        Some(Ok(Some(vec![valid_file.clone()]))),
                        "Files accepted",
                        None,
                        vec![vec![valid_file.clone()]],
                    ),
                ];

                for (index, (name, answer, expected_status, expected_level, expected_batches)) in
                    cases.into_iter().enumerate()
                {
                    log::info!(target: "test_marker", "start:{name}");
                    tracing::info!(target: "test_marker", "start:{name}");
                    prompts.lock().unwrap().push_back(answer);
                    {
                        let guard = a11y_callbacks.lock().unwrap_or_else(|e| e.into_inner());
                        let callbacks = guard.as_ref().expect("a11y callbacks present");
                        (callbacks.action)(ActionRequest {
                            action: A11yAction::Click,
                            target_tree: TreeId::ROOT,
                            target_node: button_node_id,
                            data: None,
                        });
                    }
                    settle(cx).await;
                    draw(cx);
                    settle(cx).await;
                    log::info!(target: "test_marker", "end:{name}");
                    tracing::info!(target: "test_marker", "end:{name}");

                    let calls = *prompt_calls.lock().unwrap();
                    if calls != index + 1 {
                        failures_out.lock().unwrap().push(format!(
                            "{name}: expected {0} prompt_for_paths calls, got {calls}",
                            index + 1
                        ));
                        continue;
                    }
                    let actual_status = status(cx);
                    if actual_status != expected_status {
                        failures_out.lock().unwrap().push(format!(
                            "{name}: expected status {expected_status:?}, got {actual_status:?}"
                        ));
                    }
                    if *batches.borrow() != expected_batches {
                        failures_out.lock().unwrap().push(format!(
                            "{name}: expected batches {expected_batches:?}, got {:?}",
                            *batches.borrow()
                        ));
                    }
                    case_outcomes_run
                        .lock()
                        .unwrap()
                        .push((name, expected_level, actual_status));
                }
                done_for_task.store(true, Ordering::Release);
            })
            .detach();
        });

        let records = trace.records();
        let lines = trace.lines();
        let groups = trace.groups();
        let outcomes = case_outcomes.lock().unwrap();
        let needles = [
            "native-drop-detail-99",
            "yard-private-drop-99",
            "drop-outer-wrap",
            "yard-private-drop-wrap",
            "secret.png",
            "Couldn't open file picker",
            "org.freedesktop.DBus.Error",
            "ZBus Error",
        ];

        for (name, expected_level) in all_cases {
            let Some((_, expected_lvl, actual_status)) =
                outcomes.iter().find(|(n, _, _)| *n == name)
            else {
                continue;
            };
            assert_eq!(*expected_lvl, expected_level);

            let start_msg = format!("start:{name}");
            let end_msg = format!("end:{name}");

            let diag_start = records
                .iter()
                .position(|r| r.target == "test_marker" && r.message == start_msg)
                .unwrap_or_else(|| panic!("missing diagnostic start marker for {name}"));
            let diag_end = records[diag_start + 1..]
                .iter()
                .position(|r| r.target == "test_marker" && r.message == end_msg)
                .map(|rel| diag_start + 1 + rel)
                .unwrap_or_else(|| panic!("missing diagnostic end marker for {name}"));
            let diagnostics: Vec<_> = records[diag_start + 1..diag_end]
                .iter()
                .filter(|r| r.target.starts_with("yard"))
                .collect();

            let line_start = lines
                .iter()
                .position(|l| l.target == "test_marker" && l.message == start_msg)
                .unwrap_or_else(|| panic!("missing trace start marker for {name}"));
            let line_end = lines[line_start + 1..]
                .iter()
                .position(|l| l.target == "test_marker" && l.message == end_msg)
                .map(|rel| line_start + 1 + rel)
                .unwrap_or_else(|| panic!("missing trace end marker for {name}"));
            let traced: Vec<_> = lines[line_start + 1..line_end]
                .iter()
                .filter(|l| l.target.starts_with("yard_ui") && l.level != tracing::Level::TRACE)
                .collect();

            match expected_level {
                Some(level) => {
                    let matching: Vec<_> = diagnostics
                        .iter()
                        .filter(|r| r.level == level && r.message.contains(LOG_MSG))
                        .collect();
                    if matching.len() != 1 {
                        failures.lock().unwrap().push(format!(
                            "{name}: expected one {level} {LOG_MSG:?}, got diagnostics={diagnostics:?}"
                        ));
                    }
                }
                None => {
                    if diagnostics
                        .iter()
                        .any(|r| matches!(r.level, log::Level::Warn | log::Level::Error))
                    {
                        failures.lock().unwrap().push(format!(
                            "{name}: expected no WARN/ERROR diagnostics, got diagnostics={diagnostics:?}"
                        ));
                    }
                }
            }
            for needle in needles {
                if actual_status.contains(needle) {
                    failures.lock().unwrap().push(format!(
                        "{name}: status leaked {needle:?}: {actual_status:?}"
                    ));
                }
                if diagnostics.iter().any(|r| r.message.contains(needle)) {
                    failures.lock().unwrap().push(format!(
                        "{name}: diagnostic log leaked {needle:?}: {diagnostics:?}"
                    ));
                }
                if traced.iter().any(|line| {
                    line.message.contains(needle) || format!("{:?}", line.fields).contains(needle)
                }) {
                    failures.lock().unwrap().push(format!(
                        "{name}: tracing event leaked {needle:?}: {traced:?}"
                    ));
                }
            }
        }
        for needle in needles {
            for group in &groups {
                let text = format!("{} {} {:?}", group.target, group.name, group.fields);
                if text.contains(needle) {
                    failures
                        .lock()
                        .unwrap()
                        .push(format!("tracing group leaked {needle:?}: {text}"));
                }
            }
            for line in &lines {
                if line.target != "test_marker" {
                    let text = format!("{} {} {:?}", line.target, line.message, line.fields);
                    if text.contains(needle) {
                        failures
                            .lock()
                            .unwrap()
                            .push(format!("tracing line leaked {needle:?}: {text}"));
                    }
                }
            }
            for record in &records {
                if record.target != "test_marker" {
                    let text = format!("{} {}", record.target, record.message);
                    if text.contains(needle) {
                        failures
                            .lock()
                            .unwrap()
                            .push(format!("diagnostic record leaked {needle:?}: {text}"));
                    }
                }
            }
        }
    });

    let failures = failures.lock().unwrap();
    assert!(
        failures.is_empty(),
        "default drop chooser contract mismatches:\n{}",
        failures.join("\n")
    );
}
