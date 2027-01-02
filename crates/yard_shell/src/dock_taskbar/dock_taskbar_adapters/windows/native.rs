use super::{
    OverlayBitmap, WinAttentionAdapter, WinAttentionApi, WinEarlyMessageDelivery, WinFlashInfo,
    WinHwnd, WinIconHandle, WinTaskbarAdapter, WinTaskbarApi, WinTaskbarProgressState,
    resolve_overlay_colors,
};
use crate::{
    Shell,
    dock_taskbar::{
        Diagnostics, DockTaskbarFailure, DockTaskbarResult, DockTaskbarUnavailable, Write,
        attention::Scope,
    },
};
use DockTaskbarFailure::{Badge, Connection, Progress};
use DockTaskbarResult::{Failed, Submitted, Unavailable};
use futures::{
    StreamExt as _,
    channel::{mpsc, oneshot},
};
use gpui::{AnyWindowHandle, App, AsyncApp, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    cell::RefCell,
    collections::HashSet,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        Graphics::Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, COLOR_WINDOW, COLOR_WINDOWTEXT, CreateBitmap,
            CreateDIBSection, DIB_RGB_COLORS, DeleteObject, GetSysColor, HBITMAP,
        },
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize,
            },
            Threading::GetCurrentThreadId,
        },
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            HiDpi::GetDpiForWindow,
            Shell::{
                DefSubclassProc, ITaskbarList3, RemoveWindowSubclass, SetWindowSubclass,
                TBPF_ERROR, TBPF_INDETERMINATE, TBPF_NOPROGRESS, TBPF_NORMAL, TBPF_PAUSED,
                TaskbarList,
            },
            WindowsAndMessaging::{
                CWPSTRUCT, CallNextHookEx, CreateIconIndirect, DestroyIcon, FLASHWINFO,
                FLASHWINFO_FLAGS, FindWindowW, FlashWindowEx, GWL_EXSTYLE, GetWindowLongPtrW,
                GetWindowThreadProcessId, HHOOK, HICON, ICONINFO, IsWindow, IsWindowVisible, MSG,
                PM_REMOVE, RegisterWindowMessageW, SPI_GETHIGHCONTRAST,
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetWindowsHookExW, SystemParametersInfoW,
                UnhookWindowsHookEx, WH_CALLWNDPROC, WH_GETMESSAGE, WM_DPICHANGED, WM_NCDESTROY,
                WM_SETTINGCHANGE, WM_SHOWWINDOW, WM_STYLECHANGED, WM_SYSCOLORCHANGE,
                WM_WINDOWPOSCHANGED, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
            },
        },
    },
    core::{HSTRING, w},
};

enum Command {
    Register(WinHwnd),
    Ready(
        WinHwnd,
        Option<TaskbarIdentity>,
        Option<WinEarlyMessageDelivery>,
    ),
    Destroyed(WinHwnd),
    AppearanceChanged(WinHwnd),
    EligibilityChanged(WinHwnd),
    ButtonLost(WinHwnd),
    Write(Write, oneshot::Sender<DockTaskbarResult>),
    Attention(Option<WinHwnd>, oneshot::Sender<DockTaskbarResult>),
    Quit(tracing::Span, oneshot::Sender<DockTaskbarResult>),
}

type OverlayColors = ([u8; 4], [u8; 4]);
type TaskbarIdentity = (usize, u32);
type WorkerCommand = (Command, Option<OverlayColors>);

type Queue = mpsc::UnboundedSender<Command>;

#[derive(Clone)]
pub(in crate::dock_taskbar) struct System(Rc<State>);

struct State {
    queue: Option<Queue>,
    dispatch: Option<mpsc::UnboundedSender<WorkerCommand>>,
    hook: RefCell<Option<MessageHook>>,
    stopping: Arc<AtomicBool>,
    quit: RefCell<Option<oneshot::Receiver<DockTaskbarResult>>>,
}

impl System {
    pub(in crate::dock_taskbar) const NAME: &str = "windows";

    pub(in crate::dock_taskbar) fn new(
        _: &str,
        cx: &mut App,
        diagnostics: Arc<Diagnostics>,
    ) -> Self {
        let (queue, mut pending) = mpsc::unbounded();
        let (dispatch, incoming) = mpsc::unbounded();
        let hook = MessageHook::install(queue.clone());
        let stopping = Arc::new(AtomicBool::new(false));
        let worker_stopping = stopping.clone();
        let started = hook.is_some()
            && std::thread::Builder::new()
                .name("yard-taskbar".into())
                .spawn(move || run(incoming, &worker_stopping, diagnostics))
                .is_ok();
        if !started {
            return Self(Rc::new(State {
                queue: None,
                dispatch: None,
                hook: RefCell::new(None),
                stopping,
                quit: RefCell::new(None),
            }));
        }

        cx.spawn({
            let stopping = stopping.clone();
            let dispatch = dispatch.clone();
            async move |cx| {
                while let Some(command) = pending.next().await {
                    let colors = if stopping.load(Ordering::Acquire) {
                        None
                    } else {
                        Some(cx.update(|cx| {
                            resolve_overlay_colors(
                                cx,
                                system_high_contrast(),
                                system_overlay_colors(),
                            )
                        }))
                    };
                    if dispatch.unbounded_send((command, colors)).is_err() {
                        break;
                    }
                }
            }
        })
        .detach();

        cx.observe_new::<Shell>(|_, window, _| {
            if let Some(window) = window {
                register_shell(window);
            }
        })
        .detach();
        cx.defer(|cx| {
            for window in cx
                .windows()
                .into_iter()
                .filter_map(|window| window.downcast::<Shell>())
            {
                // Fails only when the window has gone.
                window
                    .update(cx, |_, window, _| register_shell(window))
                    .ok();
            }
        });

        Self(Rc::new(State {
            queue: Some(queue),
            dispatch: Some(dispatch),
            hook: RefCell::new(hook),
            stopping,
            quit: RefCell::new(None),
        }))
    }

    pub(in crate::dock_taskbar) async fn write(
        &self,
        write: Write,
        _: &mut AsyncApp,
    ) -> DockTaskbarResult {
        let Some(queue) = self.0.queue.as_ref() else {
            return Failed(Connection);
        };
        let (reply, result) = oneshot::channel();
        if queue.unbounded_send(Command::Write(write, reply)).is_err() {
            return Failed(Connection);
        }
        result.await.unwrap_or(Failed(Connection))
    }

    pub(in crate::dock_taskbar) fn start_quit(&self, span: tracing::Span) {
        self.0.stopping.store(true, Ordering::Release);
        if let Some(dispatch) = &self.0.dispatch {
            let (reply, result) = oneshot::channel();
            // Fails only when the worker receiver has gone.
            dispatch
                .unbounded_send((Command::Quit(span, reply), None))
                .ok();
            self.0.quit.replace(Some(result));
        }
    }

    pub(in crate::dock_taskbar) fn attention_scope(
        &self,
        _: &Window,
    ) -> Result<Scope, DockTaskbarUnavailable> {
        Ok(Scope::Window)
    }

    pub(in crate::dock_taskbar) async fn attention(
        &self,
        window: AnyWindowHandle,
        _: Scope,
        on: bool,
        cx: &mut AsyncApp,
    ) -> DockTaskbarResult {
        let Some(queue) = self.0.queue.as_ref() else {
            return Unavailable(DockTaskbarUnavailable::NoSurface);
        };
        let window = if on {
            let Ok(Some(window)) = window.update(cx, |_, window, _| native_hwnd(window)) else {
                return Unavailable(DockTaskbarUnavailable::NoSurface);
            };
            Some(window)
        } else {
            None
        };
        let (reply, result) = oneshot::channel();
        if queue
            .unbounded_send(Command::Attention(window, reply))
            .is_err()
        {
            return Failed(DockTaskbarFailure::Attention);
        }
        result
            .await
            .unwrap_or(Failed(DockTaskbarFailure::Attention))
    }

    pub(in crate::dock_taskbar) async fn quit(&self) -> DockTaskbarResult {
        self.0.hook.borrow_mut().take();
        let result = self.0.quit.borrow_mut().take();
        match result {
            Some(result) => result.await.unwrap_or(Failed(Connection)),
            None => Submitted,
        }
    }
}

fn run(
    mut incoming: mpsc::UnboundedReceiver<WorkerCommand>,
    stopping: &AtomicBool,
    diagnostics: Arc<Diagnostics>,
) {
    let com = Apartment::new();
    let mut adapter = WinTaskbarAdapter::with_diagnostics(
        Taskbar {
            interface: None,
            com_available: com.is_some(),
            colors: None,
        },
        diagnostics.clone(),
    );
    let mut registered = HashSet::new();
    let mut attention = WinAttentionAdapter::new(Flash);
    let mut shell = taskbar_identity();
    #[allow(clippy::disallowed_methods, reason = "yard-taskbar worker")]
    while let Some((command, colors)) = futures::executor::block_on(incoming.next()) {
        adapter.api_mut().colors = colors;
        let current_shell = taskbar_identity();
        if current_shell != shell {
            adapter.on_taskbar_disappeared();
            adapter.api_mut().interface = None;
            shell = current_shell;
        }
        let result = match command {
            Command::Quit(span, reply) => {
                let _group = span.enter();
                let attention_result = attention.clear();
                let result = adapter.clear();
                drop(adapter);
                drop(com);
                // Fails only when the caller stopped waiting.
                reply
                    .send(if attention_result == Submitted {
                        result
                    } else {
                        attention_result
                    })
                    .ok();
                return;
            }
            Command::Write(_, reply) | Command::Attention(_, reply)
                if stopping.load(Ordering::Acquire) =>
            {
                // Fails only when the caller stopped waiting.
                reply
                    .send(Unavailable(DockTaskbarUnavailable::ShuttingDown))
                    .ok();
                Ok(())
            }
            _ if stopping.load(Ordering::Acquire) => Ok(()),
            Command::Register(window) => {
                registered.insert(window);
                update_appearance(&mut adapter, window)
            }
            Command::Ready(_, observed, _) if observed.is_none() || observed != shell => Ok(()),
            Command::Ready(window, _, delivery) => {
                adapter.api_mut().interface = None;
                let result = if registered.contains(&window) {
                    update_appearance(&mut adapter, window)
                } else {
                    Ok(())
                };
                result.and_then(|()| match delivery {
                    Some(delivery) => adapter.early_taskbar_button_message(window, delivery),
                    None => adapter.taskbar_button_created(window),
                })
            }
            Command::Destroyed(window) => {
                registered.remove(&window);
                attention.on_window_destroyed(window);
                adapter.window_destroyed(window)
            }
            Command::AppearanceChanged(window) => {
                if registered.contains(&window) {
                    update_appearance(&mut adapter, window).and_then(|()| {
                        if window_is_eligible(window) {
                            adapter
                                .refresh_target(adapter.active_window() == Some(window))
                                .map(|_| ())
                        } else {
                            adapter.taskbar_button_lost(window)
                        }
                    })
                } else {
                    Ok(())
                }
            }
            Command::ButtonLost(window) => adapter.taskbar_button_lost(window),
            Command::EligibilityChanged(window) => {
                if registered.contains(&window) && !window_is_eligible(window) {
                    adapter.taskbar_button_lost(window)
                } else {
                    Ok(())
                }
            }
            Command::Write(write, reply) => {
                let result = match write {
                    Write::Badge(count) => adapter.set_badge(count),
                    Write::Progress(progress) => adapter.set_progress(progress),
                };
                // Fails only when the caller stopped waiting.
                reply.send(result).ok();
                Ok(())
            }
            Command::Attention(window, reply) => {
                let result = match window {
                    Some(window) if registered.contains(&window) && window_is_eligible(window) => {
                        attention.request(window)
                    }
                    Some(_) => Unavailable(DockTaskbarUnavailable::NoSurface),
                    None => attention.clear(),
                };
                // Fails only when the caller stopped waiting.
                reply.send(result).ok();
                Ok(())
            }
        };
        if let Err(failure) = result {
            diagnostics.failure(failure);
        }
    }
}

fn taskbar_identity() -> Option<TaskbarIdentity> {
    // SAFETY: The shell class name is a static string and the process ID has writable storage.
    unsafe {
        let window = FindWindowW(w!("Shell_TrayWnd"), None).ok()?;
        let mut process = 0;
        if GetWindowThreadProcessId(window, Some(&mut process)) == 0 {
            return None;
        }
        Some((window.0 as usize, process))
    }
}

fn window_is_eligible(window: WinHwnd) -> bool {
    // SAFETY: The queries tolerate stale handles.
    unsafe {
        let window = hwnd(window);
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE) as u32;
        IsWindowVisible(window).as_bool()
            && style & WS_EX_TOOLWINDOW.0 == 0
            && style & WS_EX_APPWINDOW.0 != 0
    }
}

fn update_appearance(
    adapter: &mut WinTaskbarAdapter<Taskbar>,
    window: WinHwnd,
) -> Result<(), DockTaskbarFailure> {
    // SAFETY: These queries accept a top-level window and tolerate a stale handle.
    let dpi = unsafe { GetDpiForWindow(hwnd(window)) };
    adapter.update_registration(window, dpi, false)
}

fn system_high_contrast() -> bool {
    let mut contrast = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    // SAFETY: SPI_GETHIGHCONTRAST fills a HIGHCONTRASTW with the given size.
    unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            Some((&raw mut contrast).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok()
        && contrast.dwFlags.contains(HCF_HIGHCONTRASTON)
}

struct Notifications {
    queue: Queue,
    registered: HashSet<WinHwnd>,
    ready_message: u32,
}

thread_local! {
    static NOTIFICATIONS: RefCell<Option<Notifications>> = const { RefCell::new(None) };
}

struct MessageHook {
    sent: HHOOK,
    posted: HHOOK,
}

impl MessageHook {
    fn install(queue: Queue) -> Option<Self> {
        if NOTIFICATIONS.with(|state| state.borrow().is_some()) {
            return None;
        }
        // SAFETY: These calls register a fixed message and a callback on the calling GUI thread.
        let (ready_message, sent, posted) = unsafe {
            let ready_message = RegisterWindowMessageW(w!("TaskbarButtonCreated"));
            if ready_message == 0 {
                return None;
            }
            let sent = SetWindowsHookExW(
                WH_CALLWNDPROC,
                Some(window_hook),
                None,
                GetCurrentThreadId(),
            )
            .ok()?;
            let posted = match SetWindowsHookExW(
                WH_GETMESSAGE,
                Some(posted_window_hook),
                None,
                GetCurrentThreadId(),
            ) {
                Ok(posted) => posted,
                Err(_) => {
                    if UnhookWindowsHookEx(sent).is_err() {
                        log::warn!("could not unhook sent window hook");
                    }
                    return None;
                }
            };
            (ready_message, sent, posted)
        };
        NOTIFICATIONS.with(|state| {
            state.replace(Some(Notifications {
                queue,
                ready_message,
                registered: HashSet::new(),
            }));
        });
        Some(Self { sent, posted })
    }
}

impl Drop for MessageHook {
    fn drop(&mut self) {
        // SAFETY: The hook and subclasses were installed on this UI thread.
        unsafe {
            // Fails only if the hook is already gone during teardown.
            UnhookWindowsHookEx(self.sent).ok();
            // Fails only if the hook is already gone during teardown.
            UnhookWindowsHookEx(self.posted).ok();
        }
        if let Some(state) = NOTIFICATIONS.with(|state| state.take()) {
            for window in state.registered {
                // SAFETY: The subclass ID matches the callback installed by register_shell.
                let _removed =
                    unsafe { RemoveWindowSubclass(hwnd(window), Some(window_subclass), 0) };
            }
        }
    }
}

fn native_hwnd(window: &Window) -> Option<WinHwnd> {
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return None;
    };
    Some(handle.hwnd.get() as WinHwnd)
}

fn register_shell(window: &Window) {
    let Some(window) = native_hwnd(window) else {
        return;
    };
    NOTIFICATIONS.with(|state| {
        let mut state = state.borrow_mut();
        let Some(state) = state.as_mut() else { return };
        if state.registered.contains(&window) {
            return;
        }
        // SAFETY: The subclass uses no pointer as context and is installed on the HWND's thread.
        if unsafe { SetWindowSubclass(hwnd(window), Some(window_subclass), 0, 0) }.as_bool() {
            state.registered.insert(window);
            // Fails only when the worker receiver has gone.
            state.queue.unbounded_send(Command::Register(window)).ok();
        }
    });
}

/// Reports the early readiness observed by the hooks for a private message-only window.
#[cfg(any(test, feature = "test-support"))]
pub fn probe_early_taskbar_button_message(
    delivery: WinEarlyMessageDelivery,
) -> windows::core::Result<Option<WinEarlyMessageDelivery>> {
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, HWND_MESSAGE, PM_NOREMOVE, PeekMessageW, PostMessageW,
        SendMessageW, WINDOW_EX_STYLE, WINDOW_STYLE,
    };
    use windows::{Win32::Foundation::E_FAIL, core::Error};

    let (queue, mut incoming) = mpsc::unbounded();
    let _hook = MessageHook::install(queue)
        .ok_or_else(|| Error::new(E_FAIL, "could not install taskbar message hooks"))?;
    let message = NOTIFICATIONS.with(|state| state.borrow().as_ref().unwrap().ready_message);
    // SAFETY: STATIC is a system class. The window is private to this thread,
    // has no subclass or user data, and is destroyed before the hook is removed.
    let window = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            w!(""),
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )?
    };
    let result = (|| {
        // SAFETY: The handle belongs to this thread and the test message carries no pointers.
        unsafe {
            match delivery {
                WinEarlyMessageDelivery::Sent => {
                    SendMessageW(window, message, None, None);
                }
                WinEarlyMessageDelivery::Posted { removed } => {
                    PostMessageW(Some(window), message, WPARAM(0), LPARAM(0))?;
                    let mut queued = MSG::default();
                    let mode = if removed { PM_REMOVE } else { PM_NOREMOVE };
                    if !PeekMessageW(&mut queued, Some(window), message, message, mode).as_bool() {
                        return Err(Error::new(E_FAIL, "posted taskbar message was not queued"));
                    }
                }
            }
        }
        let observed = match incoming.try_recv() {
            Ok(Command::Ready(handle, _, delivery)) if handle == window.0 as WinHwnd => delivery,
            _ => None,
        };
        if matches!(delivery, WinEarlyMessageDelivery::Posted { removed: false }) {
            // SAFETY: Remove the private message after recording what the peek did.
            let _removed = unsafe {
                PeekMessageW(
                    &mut MSG::default(),
                    Some(window),
                    message,
                    message,
                    PM_REMOVE,
                )
            };
        }
        Ok(observed)
    })();
    // SAFETY: This is the live message-only window created on the calling thread.
    unsafe { DestroyWindow(window) }?;
    result
}

unsafe extern "system" fn window_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        // SAFETY: WH_CALLWNDPROC provides a CWPSTRUCT for nonnegative hook codes.
        let message = unsafe { &*(lparam.0 as *const CWPSTRUCT) };
        early_message(message.hwnd, message.message, WinEarlyMessageDelivery::Sent);
    }
    // SAFETY: Pass through the original hook arguments.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn posted_window_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        // SAFETY: WH_GETMESSAGE provides an MSG for nonnegative hook codes.
        let message = unsafe { &*(lparam.0 as *const MSG) };
        early_message(
            message.hwnd,
            message.message,
            WinEarlyMessageDelivery::Posted {
                removed: wparam.0 == PM_REMOVE.0 as usize,
            },
        );
    }
    // SAFETY: Pass through the original hook arguments.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

fn early_message(window: HWND, message: u32, delivery: WinEarlyMessageDelivery) {
    if !delivery.is_delivered() {
        return;
    }
    let window = window.0 as WinHwnd;
    NOTIFICATIONS.with(|state| {
        let state = state.borrow();
        let Some(state) = state.as_ref() else { return };
        // GPUI can show the native window before it creates the Shell entity.
        if !state.registered.contains(&window) {
            let command = if message == state.ready_message {
                Some(Command::Ready(window, taskbar_identity(), Some(delivery)))
            } else if message == WM_NCDESTROY {
                Some(Command::Destroyed(window))
            } else {
                None
            };
            if let Some(command) = command {
                // Fails only when the worker receiver has gone.
                state.queue.unbounded_send(command).ok();
            }
        }
    });
}

unsafe extern "system" fn window_subclass(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    let handle = window.0 as WinHwnd;
    NOTIFICATIONS.with(|state| {
        let mut state = state.borrow_mut();
        let Some(state) = state.as_mut() else { return };
        let command = match message {
            WM_NCDESTROY => {
                state.registered.remove(&handle);
                Some(Command::Destroyed(handle))
            }
            WM_DPICHANGED | WM_SETTINGCHANGE | WM_SYSCOLORCHANGE => {
                Some(Command::AppearanceChanged(handle))
            }
            WM_SHOWWINDOW if wparam.0 == 0 => Some(Command::ButtonLost(handle)),
            WM_SHOWWINDOW | WM_STYLECHANGED | WM_WINDOWPOSCHANGED => {
                Some(Command::EligibilityChanged(handle))
            }
            _ if message == state.ready_message => {
                Some(Command::Ready(handle, taskbar_identity(), None))
            }
            _ => None,
        };
        if let Some(command) = command {
            // Fails only when the worker receiver has gone.
            state.queue.unbounded_send(command).ok();
        }
    });
    if message == WM_NCDESTROY {
        // SAFETY: This callback is currently the subclass with ID 0.
        let _removed = unsafe { RemoveWindowSubclass(window, Some(window_subclass), 0) };
    }
    // SAFETY: Forward all messages to the next subclass or GPUI's window procedure.
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

fn hwnd(window: WinHwnd) -> HWND {
    HWND(window as usize as *mut _)
}

struct Flash;

impl WinAttentionApi for Flash {
    fn is_window_alive(&self, window: WinHwnd) -> bool {
        // SAFETY: IsWindow accepts an HWND that may already be destroyed.
        unsafe { IsWindow(Some(hwnd(window))).as_bool() }
    }

    fn flash_window_ex(&mut self, info: WinFlashInfo) -> Result<bool, DockTaskbarFailure> {
        let info = FLASHWINFO {
            cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
            hwnd: hwnd(info.hwnd),
            dwFlags: FLASHWINFO_FLAGS(info.flags.0),
            uCount: info.count,
            dwTimeout: info.timeout_ms,
        };
        // SAFETY: The structure is fully initialized and valid for the call.
        Ok(unsafe { FlashWindowEx(&info).as_bool() })
    }
}

struct Apartment;

impl Apartment {
    fn new() -> Option<Self> {
        // SAFETY: The worker owns this thread, and Drop balances successful COM initialization.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
            .ok()
            .ok()?;
        Some(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: The worker releases the taskbar interface before this guard.
        unsafe { CoUninitialize() };
    }
}

struct Taskbar {
    interface: Option<ITaskbarList3>,
    com_available: bool,
    colors: Option<OverlayColors>,
}

impl Taskbar {
    fn interface(&mut self) -> Result<&ITaskbarList3, DockTaskbarFailure> {
        if self.interface.is_none() {
            if !self.com_available {
                return Err(Connection);
            }
            // SAFETY: COM was initialized on this worker thread, and the interface stays there.
            let interface: ITaskbarList3 =
                unsafe { CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER) }
                    .map_err(|_| Connection)?;
            // SAFETY: Initialize the fresh TaskbarList interface before using it.
            unsafe { interface.HrInit() }.map_err(|_| Connection)?;
            self.interface = Some(interface);
        }
        self.interface.as_ref().ok_or(Connection)
    }
}

impl WinTaskbarApi for Taskbar {
    fn set_progress_state(
        &mut self,
        window: WinHwnd,
        state: WinTaskbarProgressState,
    ) -> Result<(), DockTaskbarFailure> {
        let flag = match state {
            WinTaskbarProgressState::NoProgress => TBPF_NOPROGRESS,
            WinTaskbarProgressState::Indeterminate => TBPF_INDETERMINATE,
            WinTaskbarProgressState::Normal => TBPF_NORMAL,
            WinTaskbarProgressState::Error => TBPF_ERROR,
            WinTaskbarProgressState::Paused => TBPF_PAUSED,
        };
        // SAFETY: The adapter checks the registered window's liveness before calling COM.
        unsafe { self.interface()?.SetProgressState(hwnd(window), flag) }.map_err(|_| Progress)
    }

    fn set_progress_value(
        &mut self,
        window: WinHwnd,
        completed: u64,
        total: u64,
    ) -> Result<(), DockTaskbarFailure> {
        // SAFETY: The window is the live target and the adapter validates the percentage.
        unsafe {
            self.interface()?
                .SetProgressValue(hwnd(window), completed, total)
        }
        .map_err(|_| Progress)
    }

    fn create_overlay_icon(
        &mut self,
        bitmap: &OverlayBitmap,
    ) -> Result<WinIconHandle, DockTaskbarFailure> {
        create_icon(bitmap).map(|icon| icon.0 as WinIconHandle)
    }

    fn set_overlay_icon(
        &mut self,
        window: WinHwnd,
        icon: Option<WinIconHandle>,
        description: &str,
    ) -> Result<(), DockTaskbarFailure> {
        let icon = icon.map_or_else(HICON::default, |icon| HICON(icon as usize as *mut _));
        let description = HSTRING::from(description);
        // SAFETY: SetOverlayIcon copies the icon and description before returning.
        unsafe {
            self.interface()?
                .SetOverlayIcon(hwnd(window), icon, &description)
        }
        .map_err(|_| Badge)
    }

    fn destroy_icon(&mut self, icon: WinIconHandle) {
        // SAFETY: The adapter releases exactly the temporary icon it created.
        if unsafe { DestroyIcon(HICON(icon as usize as *mut _)) }.is_err() {
            log::warn!("could not destroy taskbar overlay icon");
        }
    }

    fn is_window_eligible(&self, window: WinHwnd) -> bool {
        window_is_eligible(window)
    }

    fn overlay_colors(&self, _: bool) -> OverlayColors {
        self.colors.unwrap_or_else(system_overlay_colors)
    }

    fn is_window_alive(&self, window: WinHwnd) -> bool {
        // SAFETY: IsWindow accepts any handle value.
        unsafe { IsWindow(Some(hwnd(window))).as_bool() }
    }
}

struct Bitmap(HBITMAP);

impl Drop for Bitmap {
    fn drop(&mut self) {
        // SAFETY: This is a GDI bitmap not selected into a device context.
        let _deleted = unsafe { DeleteObject(self.0.into()) };
    }
}

fn system_overlay_colors() -> OverlayColors {
    let rgba = |color: u32| {
        let [r, g, b, _] = color.to_le_bytes();
        [r, g, b, 255]
    };
    // SAFETY: Both indices are standard system colors and require no window handle.
    unsafe {
        (
            rgba(GetSysColor(COLOR_WINDOWTEXT)),
            rgba(GetSysColor(COLOR_WINDOW)),
        )
    }
}

fn create_icon(bitmap: &OverlayBitmap) -> Result<HICON, DockTaskbarFailure> {
    let width = bitmap.width as i32;
    let height = bitmap.height as i32;
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    // SAFETY: The header describes a top-down, 32-bit DIB with no color table.
    let color = Bitmap(
        unsafe { CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0) }
            .map_err(|_| Badge)?,
    );
    // SAFETY: CreateDIBSection allocated width * height 32-bit pixels in this layout.
    let destination =
        unsafe { std::slice::from_raw_parts_mut(bits.cast::<u8>(), bitmap.pixels.len()) };
    let (destination, _) = destination.as_chunks_mut::<4>();
    let (source, _) = bitmap.pixels.as_chunks::<4>();
    for (to, from) in destination.iter_mut().zip(source) {
        to.copy_from_slice(&[from[2], from[1], from[0], from[3]]);
    }
    // A monochrome mask has word-aligned rows. Preserve transparency if the shell
    // uses the mask as well as the color image's alpha channel.
    let mask_stride = bitmap.width.div_ceil(16) as usize * 2;
    let mut mask_bits = vec![0u8; mask_stride * bitmap.height as usize];
    for (index, rgba) in source.iter().enumerate() {
        if rgba[3] == 0 {
            let x = index % bitmap.width as usize;
            let y = index / bitmap.width as usize;
            mask_bits[y * mask_stride + x / 8] |= 0x80 >> (x % 8);
        }
    }
    // SAFETY: The monochrome bitmap reads the word-aligned rows prepared above.
    let mask =
        Bitmap(unsafe { CreateBitmap(width, height, 1, 1, Some(mask_bits.as_ptr().cast())) });
    if mask.0.is_invalid() {
        return Err(Badge);
    }
    // SAFETY: Both private GDI bitmaps are alive and CreateIconIndirect copies them.
    unsafe {
        CreateIconIndirect(&ICONINFO {
            fIcon: true.into(),
            hbmMask: mask.0,
            hbmColor: color.0,
            ..Default::default()
        })
    }
    .map_err(|_| Badge)
}
