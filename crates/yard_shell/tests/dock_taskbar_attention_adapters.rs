#![cfg(feature = "dev")]

//! Cross-platform adapter tests for `yard_shell/dock_taskbar` (#72 part B:
//! attention) with injected fakes below each native adapter (macOS, Windows,
//! X11, and Wayland).
//!
//! All four attention adapters are exercised on every host OS through pure
//! functions and trait seams exposed under `yard_shell::dock_taskbar_adapters`
//! without breaking part A's existing adapter traits:
//!
//! - `macos`:
//!   - `type MacAttentionRequestId = isize`
//!   - `enum MacAttentionType { Informational }`
//!   - `trait MacAttentionApi` (`has_dock_tile`, `request_user_attention`,
//!     `cancel_user_attention_request`)
//!   - `MacAttentionAdapter<T>` (`new`, `api`, `api_mut`, `active_request_id`,
//!     `request`, `cancel`, `clear`)
//! - `windows`:
//!   - `WinFlashFlags(pub u32)` and constants `WIN_FLASHW_STOP`,
//!     `WIN_FLASHW_CAPTION`, `WIN_FLASHW_TRAY`, `WIN_FLASHW_ALL`,
//!     `WIN_FLASHW_TIMER`, `WIN_FLASHW_TIMERNOFG`
//!   - `WinFlashInfo { hwnd, flags, count, timeout_ms }` (redacted `Debug`)
//!   - `trait WinAttentionApi` (`is_window_alive`, `flash_window_ex`)
//!   - `WinAttentionAdapter<T>` (`new`, `api`, `api_mut`, `active_window`,
//!     `request`, `cancel`, `on_window_destroyed`, `clear`)
//! - `linux`:
//!   - X11 EWMH constants: `X11_ATOM_NET_SUPPORTED`, `X11_ATOM_NET_WM_STATE`,
//!     `X11_ATOM_NET_WM_STATE_DEMANDS_ATTENTION`, `X11_NET_WM_STATE_REMOVE`,
//!     `X11_NET_WM_STATE_ADD`, `X11_SOURCE_APPLICATION`
//!   - `type X11Window = u32`, `type X11Atom = u32`
//!   - `X11ClientMessage { window, message_type, data: [u32; 5] }` (redacted `Debug`)
//!   - `trait X11AttentionApi` (`intern_atom`, `net_supported`,
//!     `is_window_alive`, `send_root_client_message`)
//!   - `X11AttentionAdapter<T>` (`new`, `api`, `api_mut`, `active_window`,
//!     `request`, `cancel`, `on_window_closed`, `clear`)
//!   - Wayland launcher urgent mark:
//!     - `LauncherUrgentMessage { app_uri, urgent }` (redacted `Debug`) with
//!       `to_dbus_field(&self) -> (&'static str, LauncherEntryValue)`
//!     - `build_launcher_urgent_message(desktop_id: &str, urgent: bool) -> LauncherUrgentMessage`
//!     - `trait WaylandLauncherBus` (`has_launcher_owner`,
//!       `desktop_file_installed`, `emit_urgent`)
//!     - `WaylandAttentionAdapter<B>` (`new`, `bus`, `bus_mut`, `is_urgent`,
//!       `request`, `cancel`, `on_launcher_owner_changed`, `clear`)
//!     - Shared ordered Linux async publisher (`AsyncLinuxDockAdapter<B>`,
//!       `LinuxLauncherTransport` with `emit_update_with_urgent`,
//!       `recipient_alive`, `end_urgency`, `retry_urgency_cleanup`,
//!       `on_launcher_owner_changed`, `on_launcher_owner_lost`,
//!       `quit_clear_and_close`)

use futures::{FutureExt as _, channel::oneshot};
use gpui::TestAppContext;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, VecDeque},
    rc::Rc,
};
use yard_shell::{
    DockTaskbarFailure, DockTaskbarResult, DockTaskbarUnavailable, TaskbarProgress,
    dock_taskbar_adapters::{
        linux::{
            AsyncLinuxDockAdapter, LauncherEntryMessage, LauncherEntryProperties,
            LauncherEntryValue, LauncherUrgentMessage, LinuxLauncherTransport,
            WaylandAttentionAdapter, WaylandLauncherBus, X11_ATOM_NET_SUPPORTED,
            X11_ATOM_NET_WM_STATE, X11_ATOM_NET_WM_STATE_DEMANDS_ATTENTION, X11_NET_WM_STATE_ADD,
            X11_NET_WM_STATE_REMOVE, X11_SOURCE_APPLICATION, X11Atom, X11AttentionAdapter,
            X11AttentionApi, X11ClientMessage, X11Window, build_launcher_urgent_message,
        },
        macos::{MacAttentionAdapter, MacAttentionApi, MacAttentionRequestId, MacAttentionType},
        windows::{
            WIN_FLASHW_STOP, WIN_FLASHW_TIMER, WIN_FLASHW_TIMERNOFG, WIN_FLASHW_TRAY,
            WinAttentionAdapter, WinAttentionApi, WinFlashFlags, WinFlashInfo, WinHwnd,
        },
    },
};

// ---------------------------------------------------------------------------
// macOS attention adapter tests
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MacAttentionCall {
    Request(MacAttentionType),
    Cancel(MacAttentionRequestId),
}

struct FakeMacAttention {
    has_dock_tile: bool,
    next_id: MacAttentionRequestId,
    calls: Vec<MacAttentionCall>,
    fail_next_request: Option<DockTaskbarFailure>,
    fail_next_cancel: Option<DockTaskbarFailure>,
}

impl Default for FakeMacAttention {
    fn default() -> Self {
        Self {
            has_dock_tile: true,
            next_id: 100,
            calls: Vec::new(),
            fail_next_request: None,
            fail_next_cancel: None,
        }
    }
}

impl MacAttentionApi for FakeMacAttention {
    fn has_dock_tile(&self) -> bool {
        self.has_dock_tile
    }

    fn request_user_attention(
        &mut self,
        kind: MacAttentionType,
    ) -> Result<MacAttentionRequestId, DockTaskbarFailure> {
        self.calls.push(MacAttentionCall::Request(kind));
        if let Some(err) = self.fail_next_request.take() {
            return Err(err);
        }
        self.next_id += 1;
        Ok(self.next_id)
    }

    fn cancel_user_attention_request(
        &mut self,
        request_id: MacAttentionRequestId,
    ) -> Result<(), DockTaskbarFailure> {
        self.calls.push(MacAttentionCall::Cancel(request_id));
        if let Some(err) = self.fail_next_cancel.take() {
            return Err(err);
        }
        Ok(())
    }
}

#[test]
fn macos_requests_informational_attention_and_cancels_by_request_id() {
    let mut adapter = MacAttentionAdapter::new(FakeMacAttention::default());
    assert_eq!(adapter.active_request_id(), None);

    // Request informational attention and retain the native request id.
    let id1 = adapter
        .request()
        .expect("informational request with Dock tile must succeed");
    assert_eq!(id1, 101);
    assert_eq!(adapter.active_request_id(), Some(101));
    assert_eq!(
        adapter.api().calls,
        vec![MacAttentionCall::Request(MacAttentionType::Informational)],
        "macOS attention must always use InformationalRequest and never activate"
    );

    // Cancel explicitly by that exact request id.
    assert_eq!(adapter.cancel(id1), DockTaskbarResult::Submitted);
    assert_eq!(adapter.active_request_id(), None);
    assert_eq!(
        adapter.api().calls,
        vec![
            MacAttentionCall::Request(MacAttentionType::Informational),
            MacAttentionCall::Cancel(101),
        ]
    );

    // Second request produces a new id; cancelling the stale id1 must NOT cancel id2.
    adapter.api_mut().calls.clear();
    let id2 = adapter.request().expect("second request must succeed");
    assert_eq!(id2, 102);
    assert_eq!(adapter.active_request_id(), Some(102));

    assert_eq!(adapter.cancel(id1), DockTaskbarResult::Submitted);
    assert_eq!(
        adapter.active_request_id(),
        Some(102),
        "cancelling a stale macOS request id must never clear a newer request"
    );
    assert_eq!(
        adapter.api().calls,
        vec![MacAttentionCall::Request(MacAttentionType::Informational)],
        "stale request id must not issue cancelUserAttentionRequest"
    );

    // clear() on quit cancels the live id2; a second clear() is a no-op.
    assert_eq!(adapter.clear(), DockTaskbarResult::Submitted);
    assert_eq!(adapter.active_request_id(), None);
    assert_eq!(
        adapter.api().calls,
        vec![
            MacAttentionCall::Request(MacAttentionType::Informational),
            MacAttentionCall::Cancel(102),
        ]
    );

    adapter.api_mut().calls.clear();
    assert_eq!(adapter.clear(), DockTaskbarResult::Submitted);
    assert!(adapter.api().calls.is_empty());
}

#[test]
fn macos_handles_missing_dock_tile_and_failures() {
    let api = FakeMacAttention {
        has_dock_tile: false,
        ..Default::default()
    };
    let mut adapter = MacAttentionAdapter::new(api);

    assert_eq!(
        adapter.request(),
        Err(DockTaskbarResult::Unavailable(
            DockTaskbarUnavailable::NoSurface
        ))
    );
    assert!(adapter.api().calls.is_empty());
    assert_eq!(adapter.active_request_id(), None);

    // Restore Dock tile; request failure leaves no active request id.
    adapter.api_mut().has_dock_tile = true;
    adapter.api_mut().fail_next_request = Some(DockTaskbarFailure::Attention);
    assert_eq!(
        adapter.request(),
        Err(DockTaskbarResult::Failed(DockTaskbarFailure::Attention))
    );
    assert_eq!(adapter.active_request_id(), None);

    // Successful request followed by a failed cancel retains the request id so retry succeeds.
    let id = adapter.request().expect("request after recovery");
    adapter.api_mut().fail_next_cancel = Some(DockTaskbarFailure::Attention);
    assert_eq!(
        adapter.cancel(id),
        DockTaskbarResult::Failed(DockTaskbarFailure::Attention)
    );
    assert_eq!(
        adapter.active_request_id(),
        Some(id),
        "failed cancel must preserve the active request id for retry or quit clear"
    );

    assert_eq!(adapter.cancel(id), DockTaskbarResult::Submitted);
    assert_eq!(adapter.active_request_id(), None);
}

// ---------------------------------------------------------------------------
// Windows attention adapter tests
// ---------------------------------------------------------------------------

#[derive(Default)]
struct FakeWinAttention {
    alive: BTreeSet<WinHwnd>,
    flash_calls: Vec<WinFlashInfo>,
    next_results: VecDeque<Result<bool, DockTaskbarFailure>>,
}

impl WinAttentionApi for FakeWinAttention {
    fn is_window_alive(&self, hwnd: WinHwnd) -> bool {
        self.alive.contains(&hwnd)
    }

    fn flash_window_ex(&mut self, info: WinFlashInfo) -> Result<bool, DockTaskbarFailure> {
        self.flash_calls.push(info);
        self.next_results.pop_front().unwrap_or(Ok(false))
    }
}

#[test]
fn windows_flashes_bounded_tray_attention_and_stops_cleanly() {
    let hwnd: WinHwnd = 0x0044_0010;
    let mut api = FakeWinAttention::default();
    api.alive.insert(hwnd);
    // Win32 FlashWindowEx returns FALSE (0) when the window was inactive before the call.
    // That is normal and MUST NOT be treated as a failure.
    api.next_results.push_back(Ok(false));
    api.next_results.push_back(Ok(true));

    let mut adapter = WinAttentionAdapter::new(api);
    assert_eq!(adapter.active_window(), None);

    assert_eq!(
        adapter.request(hwnd),
        DockTaskbarResult::Submitted,
        "FlashWindowEx returning false for an inactive window must succeed"
    );
    assert_eq!(adapter.active_window(), Some(hwnd));
    assert_eq!(adapter.api().flash_calls.len(), 1);

    let start = adapter.api().flash_calls[0];
    assert_eq!(start.hwnd, hwnd);
    assert_eq!(
        start.flags, WIN_FLASHW_TRAY,
        "Windows attention must flash the taskbar button (FLASHW_TRAY)"
    );
    assert_eq!(
        start.flags.0 & WIN_FLASHW_TIMER.0,
        0,
        "Windows attention must not use unbounded FLASHW_TIMER"
    );
    assert_eq!(
        start.flags.0 & WIN_FLASHW_TIMERNOFG.0,
        0,
        "Windows attention must not use repeating FLASHW_TIMERNOFG"
    );
    assert!(
        (1..=5).contains(&start.count),
        "Windows attention flash count must be bounded and non-zero, got {}",
        start.count
    );
    assert_eq!(
        start.timeout_ms, 0,
        "Windows attention should use the default cursor blink rate (timeout = 0)"
    );

    // Stopping sends FLASHW_STOP with count 0 and timeout 0 on the same HWND.
    assert_eq!(adapter.cancel(hwnd), DockTaskbarResult::Submitted);
    assert_eq!(adapter.active_window(), None);
    assert_eq!(adapter.api().flash_calls.len(), 2);
    assert_eq!(
        adapter.api().flash_calls[1],
        WinFlashInfo {
            hwnd,
            flags: WIN_FLASHW_STOP,
            count: 0,
            timeout_ms: 0,
        }
    );

    // Second cancel is a no-op.
    adapter.api_mut().flash_calls.clear();
    assert_eq!(adapter.cancel(hwnd), DockTaskbarResult::Submitted);
    assert!(adapter.api().flash_calls.is_empty());
}

#[test]
fn windows_handles_dead_destroyed_stale_and_failing_windows() {
    let hwnd_a: WinHwnd = 0x0044_0020;
    let hwnd_b: WinHwnd = 0x0044_0021;
    let dead_hwnd: WinHwnd = 0x0044_0099;

    let mut api = FakeWinAttention::default();
    api.alive.insert(hwnd_a);
    api.alive.insert(hwnd_b);
    let mut adapter = WinAttentionAdapter::new(api);

    // Request on a dead/unknown window returns Unavailable(NoSurface) without flashing.
    assert_eq!(
        adapter.request(dead_hwnd),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::NoSurface)
    );
    assert!(adapter.api().flash_calls.is_empty());

    // Start attention on hwnd_a, then destroy hwnd_a: never flash a destroyed handle.
    assert_eq!(adapter.request(hwnd_a), DockTaskbarResult::Submitted);
    adapter.api_mut().flash_calls.clear();
    adapter.api_mut().alive.remove(&hwnd_a);
    adapter.on_window_destroyed(hwnd_a);
    assert_eq!(adapter.active_window(), None);
    assert!(
        adapter.api().flash_calls.is_empty(),
        "destroyed HWND must not receive FLASHW_STOP"
    );

    // Start attention on hwnd_b; stale cancel(hwnd_a) must never stop hwnd_b.
    assert_eq!(adapter.request(hwnd_b), DockTaskbarResult::Submitted);
    adapter.api_mut().flash_calls.clear();
    assert_eq!(adapter.cancel(hwnd_a), DockTaskbarResult::Submitted);
    assert_eq!(adapter.active_window(), Some(hwnd_b));
    assert!(adapter.api().flash_calls.is_empty());

    // clear() on quit stops the live hwnd_b.
    assert_eq!(adapter.clear(), DockTaskbarResult::Submitted);
    assert_eq!(adapter.active_window(), None);
    assert_eq!(
        adapter.api().flash_calls,
        vec![WinFlashInfo {
            hwnd: hwnd_b,
            flags: WIN_FLASHW_STOP,
            count: 0,
            timeout_ms: 0,
        }]
    );

    // Failure on request leaves no active window.
    adapter.api_mut().flash_calls.clear();
    adapter
        .api_mut()
        .next_results
        .push_back(Err(DockTaskbarFailure::Attention));
    assert_eq!(
        adapter.request(hwnd_b),
        DockTaskbarResult::Failed(DockTaskbarFailure::Attention)
    );
    assert_eq!(adapter.active_window(), None);

    // WinFlashInfo Debug must never leak the raw HWND.
    let info = WinFlashInfo {
        hwnd: 0xDEAD_BEEF_1337,
        flags: WinFlashFlags(WIN_FLASHW_TRAY.0),
        count: 3,
        timeout_ms: 0,
    };
    let rendered = format!("{info:?} {info:#?}");
    assert!(
        !rendered.contains("DEADBEEF")
            && !rendered.contains("deadbeef")
            && !rendered.contains("244837814047543"),
        "WinFlashInfo Debug must redact HWND: {rendered}"
    );
}

// ---------------------------------------------------------------------------
// X11 attention adapter tests (_NET_WM_STATE_DEMANDS_ATTENTION)
// ---------------------------------------------------------------------------

struct FakeX11Attention {
    atoms: BTreeMap<String, X11Atom>,
    next_atom: X11Atom,
    interned_names: Vec<String>,
    supported_atoms: Vec<X11Atom>,
    alive: BTreeSet<X11Window>,
    sent_messages: Vec<X11ClientMessage>,
    fail_intern: bool,
    fail_supported: bool,
    fail_next_send: Option<DockTaskbarFailure>,
}

impl FakeX11Attention {
    fn new(supports_demands_attention: bool) -> Self {
        let mut atoms = BTreeMap::new();
        atoms.insert(X11_ATOM_NET_SUPPORTED.to_owned(), 10);
        atoms.insert(X11_ATOM_NET_WM_STATE.to_owned(), 11);
        atoms.insert(X11_ATOM_NET_WM_STATE_DEMANDS_ATTENTION.to_owned(), 12);

        let supported_atoms = if supports_demands_attention {
            vec![11, 12]
        } else {
            vec![11]
        };

        Self {
            atoms,
            next_atom: 20,
            interned_names: Vec::new(),
            supported_atoms,
            alive: BTreeSet::new(),
            sent_messages: Vec::new(),
            fail_intern: false,
            fail_supported: false,
            fail_next_send: None,
        }
    }
}

impl X11AttentionApi for FakeX11Attention {
    fn intern_atom(&mut self, name: &str) -> Result<X11Atom, DockTaskbarFailure> {
        self.interned_names.push(name.to_owned());
        if self.fail_intern {
            return Err(DockTaskbarFailure::Attention);
        }
        if let Some(&atom) = self.atoms.get(name) {
            return Ok(atom);
        }
        let atom = self.next_atom;
        self.next_atom += 1;
        self.atoms.insert(name.to_owned(), atom);
        Ok(atom)
    }

    fn net_supported(&self) -> Result<Vec<X11Atom>, DockTaskbarFailure> {
        if self.fail_supported {
            return Err(DockTaskbarFailure::Attention);
        }
        Ok(self.supported_atoms.clone())
    }

    fn is_window_alive(&self, window: X11Window) -> bool {
        self.alive.contains(&window)
    }

    fn send_root_client_message(
        &mut self,
        message: X11ClientMessage,
    ) -> Result<(), DockTaskbarFailure> {
        self.sent_messages.push(message);
        if let Some(err) = self.fail_next_send.take() {
            return Err(err);
        }
        Ok(())
    }
}

#[test]
fn x11_adds_and_removes_net_wm_state_demands_attention_and_never_activates() {
    let win: X11Window = 0x0180_0007;
    let mut api = FakeX11Attention::new(true);
    api.alive.insert(win);
    let mut adapter = X11AttentionAdapter::new(api);

    assert_eq!(adapter.active_window(), None);
    assert_eq!(adapter.request(win), DockTaskbarResult::Submitted);
    assert_eq!(adapter.active_window(), Some(win));

    // Must never intern or send _NET_ACTIVE_WINDOW.
    assert!(
        !adapter
            .api()
            .interned_names
            .iter()
            .any(|name| name == "_NET_ACTIVE_WINDOW"),
        "X11 attention must never intern _NET_ACTIVE_WINDOW: {:?}",
        adapter.api().interned_names
    );

    assert_eq!(
        adapter.api().sent_messages,
        vec![X11ClientMessage {
            window: win,
            message_type: 11, // _NET_WM_STATE
            data: [
                X11_NET_WM_STATE_ADD,
                12, // _NET_WM_STATE_DEMANDS_ATTENTION
                0,
                X11_SOURCE_APPLICATION,
                0,
            ],
        }],
        "X11 request must send _NET_WM_STATE ADD for _NET_WM_STATE_DEMANDS_ATTENTION with application source"
    );

    // Cancel sends _NET_WM_STATE REMOVE for the same window and atom.
    assert_eq!(adapter.cancel(win), DockTaskbarResult::Submitted);
    assert_eq!(adapter.active_window(), None);
    assert_eq!(
        adapter.api().sent_messages.last(),
        Some(&X11ClientMessage {
            window: win,
            message_type: 11,
            data: [X11_NET_WM_STATE_REMOVE, 12, 0, X11_SOURCE_APPLICATION, 0],
        })
    );

    // Second cancel is a no-op.
    adapter.api_mut().sent_messages.clear();
    assert_eq!(adapter.cancel(win), DockTaskbarResult::Submitted);
    assert!(adapter.api().sent_messages.is_empty());
}

#[test]
fn x11_handles_unsupported_atom_closed_windows_stale_cancel_and_failures() {
    let win_a: X11Window = 0x0180_0011;
    let win_b: X11Window = 0x0180_0012;
    let dead_win: X11Window = 0x0180_0099;

    // 1. WM does not advertise _NET_WM_STATE_DEMANDS_ATTENTION in _NET_SUPPORTED.
    let mut unsupported_api = FakeX11Attention::new(false);
    unsupported_api.alive.insert(win_a);
    let mut unsupported = X11AttentionAdapter::new(unsupported_api);
    assert_eq!(
        unsupported.request(win_a),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::UnsupportedMode)
    );
    assert!(unsupported.api().sent_messages.is_empty());
    assert_eq!(unsupported.active_window(), None);

    // 2. Supported WM: dead window, closed window, stale cancel, and clear on quit.
    let mut api = FakeX11Attention::new(true);
    api.alive.insert(win_a);
    api.alive.insert(win_b);
    let mut adapter = X11AttentionAdapter::new(api);

    assert_eq!(
        adapter.request(dead_win),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::NoSurface)
    );
    assert!(adapter.api().sent_messages.is_empty());

    assert_eq!(adapter.request(win_a), DockTaskbarResult::Submitted);
    adapter.api_mut().sent_messages.clear();
    adapter.api_mut().alive.remove(&win_a);
    adapter.on_window_closed(win_a);
    assert_eq!(adapter.active_window(), None);
    assert!(
        adapter.api().sent_messages.is_empty(),
        "closed X11 window must not receive REMOVE"
    );

    // Request on win_b; stale cancel(win_a) must not affect win_b.
    assert_eq!(adapter.request(win_b), DockTaskbarResult::Submitted);
    adapter.api_mut().sent_messages.clear();
    assert_eq!(adapter.cancel(win_a), DockTaskbarResult::Submitted);
    assert_eq!(adapter.active_window(), Some(win_b));
    assert!(adapter.api().sent_messages.is_empty());

    // clear() on quit sends REMOVE for live win_b.
    assert_eq!(adapter.clear(), DockTaskbarResult::Submitted);
    assert_eq!(adapter.active_window(), None);
    assert_eq!(adapter.api().sent_messages.len(), 1);
    assert_eq!(
        adapter.api().sent_messages[0].data[0],
        X11_NET_WM_STATE_REMOVE
    );

    // Failure on send leaves no active window.
    adapter.api_mut().fail_next_send = Some(DockTaskbarFailure::Attention);
    assert_eq!(
        adapter.request(win_b),
        DockTaskbarResult::Failed(DockTaskbarFailure::Attention)
    );
    assert_eq!(adapter.active_window(), None);

    // X11ClientMessage Debug must never leak the raw X11 window handle.
    let msg = X11ClientMessage {
        window: 0x00C0_FFEE,
        message_type: 11,
        data: [X11_NET_WM_STATE_ADD, 12, 0, X11_SOURCE_APPLICATION, 0],
    };
    let rendered = format!("{msg:?} {msg:#?}");
    assert!(
        !rendered.contains("C0FFEE")
            && !rendered.contains("c0ffee")
            && !rendered.contains("12648430"),
        "X11ClientMessage Debug must redact window handle: {rendered}"
    );
}

// ---------------------------------------------------------------------------
// Wayland attention adapter tests (LauncherEntry `urgent` mark)
// ---------------------------------------------------------------------------

struct FakeWaylandLauncherBus {
    has_owner: bool,
    installed_desktops: BTreeSet<String>,
    emitted: Vec<LauncherUrgentMessage>,
    fail_next_emit: Option<DockTaskbarFailure>,
}

impl FakeWaylandLauncherBus {
    fn with_launcher(desktop_id: &str) -> Self {
        let mut installed_desktops = BTreeSet::new();
        installed_desktops.insert(desktop_id.to_owned());
        Self {
            has_owner: true,
            installed_desktops,
            emitted: Vec::new(),
            fail_next_emit: None,
        }
    }
}

impl WaylandLauncherBus for FakeWaylandLauncherBus {
    fn has_launcher_owner(&self) -> bool {
        self.has_owner
    }

    fn desktop_file_installed(&self, desktop_id: &str) -> bool {
        self.installed_desktops.contains(desktop_id)
    }

    fn emit_urgent(&mut self, message: &LauncherUrgentMessage) -> Result<(), DockTaskbarFailure> {
        if let Some(err) = self.fail_next_emit.take() {
            return Err(err);
        }
        self.emitted.push(message.clone());
        Ok(())
    }
}

#[test]
fn wayland_launcher_urgent_message_carries_app_uri_and_urgent_bool() {
    let on = build_launcher_urgent_message("org.riso.mail", true);
    assert_eq!(on.app_uri, "application://org.riso.mail.desktop");
    assert!(on.urgent);
    assert_eq!(
        on.to_dbus_field(),
        ("urgent", LauncherEntryValue::Bool(true))
    );

    let off = build_launcher_urgent_message("org.riso.mail", false);
    assert_eq!(off.app_uri, "application://org.riso.mail.desktop");
    assert!(!off.urgent);
    assert_eq!(
        off.to_dbus_field(),
        ("urgent", LauncherEntryValue::Bool(false))
    );

    // LauncherUrgentMessage Debug must redact app_uri / desktop id.
    let rendered = format!("{on:?} {on:#?}");
    assert!(
        !rendered.contains("application://") && !rendered.contains("org.riso.mail"),
        "LauncherUrgentMessage Debug must redact app_uri: {rendered}"
    );
}

#[test]
fn wayland_uses_launcher_urgent_mark_when_present_and_unavailable_otherwise() {
    let desktop_id = "org.riso.mail";
    let mut adapter = WaylandAttentionAdapter::new(
        desktop_id,
        FakeWaylandLauncherBus::with_launcher(desktop_id),
    );
    assert!(!adapter.is_urgent());

    // Request sets urgent = true on LauncherEntry.
    assert_eq!(adapter.request(), DockTaskbarResult::Submitted);
    assert!(adapter.is_urgent());
    assert_eq!(
        adapter.bus().emitted,
        vec![build_launcher_urgent_message(desktop_id, true)]
    );

    // Launcher restarts/reappears while urgent -> replays urgent = true.
    adapter.bus_mut().emitted.clear();
    adapter.on_launcher_owner_changed(false);
    assert!(adapter.bus().emitted.is_empty());
    adapter.on_launcher_owner_changed(true);
    assert_eq!(
        adapter.bus().emitted,
        vec![build_launcher_urgent_message(desktop_id, true)]
    );

    // Cancel clears urgent = false; a second cancel is a no-op.
    adapter.bus_mut().emitted.clear();
    assert_eq!(adapter.cancel(), DockTaskbarResult::Submitted);
    assert!(!adapter.is_urgent());
    assert_eq!(
        adapter.bus().emitted,
        vec![build_launcher_urgent_message(desktop_id, false)]
    );

    adapter.bus_mut().emitted.clear();
    assert_eq!(adapter.cancel(), DockTaskbarResult::Submitted);
    assert!(adapter.bus().emitted.is_empty());

    // Launcher appearing while not urgent does not emit anything.
    adapter.on_launcher_owner_changed(true);
    assert!(adapter.bus().emitted.is_empty());

    // Without a launcher on Wayland, attention is Unavailable(NoLauncher) — never activates.
    adapter.bus_mut().has_owner = false;
    assert_eq!(
        adapter.request(),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::NoLauncher)
    );
    assert!(!adapter.is_urgent());
    assert!(adapter.bus().emitted.is_empty());

    // With a launcher but without an installed desktop file, Unavailable(MissingDesktopFile).
    adapter.bus_mut().has_owner = true;
    adapter.bus_mut().installed_desktops.clear();
    assert_eq!(
        adapter.request(),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::MissingDesktopFile)
    );
    assert!(!adapter.is_urgent());
    assert!(adapter.bus().emitted.is_empty());
}

#[test]
fn wayland_handles_emit_failures_and_quit_clear() {
    let desktop_id = "org.riso.mail";
    let mut adapter = WaylandAttentionAdapter::new(
        desktop_id,
        FakeWaylandLauncherBus::with_launcher(desktop_id),
    );

    // Request failure preserves urgent = false.
    adapter.bus_mut().fail_next_emit = Some(DockTaskbarFailure::Attention);
    assert_eq!(
        adapter.request(),
        DockTaskbarResult::Failed(DockTaskbarFailure::Attention)
    );
    assert!(!adapter.is_urgent());

    // Request succeeds, then cancel fails -> preserves urgent = true so clear() still clears it.
    assert_eq!(adapter.request(), DockTaskbarResult::Submitted);
    assert!(adapter.is_urgent());
    adapter.bus_mut().fail_next_emit = Some(DockTaskbarFailure::Attention);
    assert_eq!(
        adapter.cancel(),
        DockTaskbarResult::Failed(DockTaskbarFailure::Attention)
    );
    assert!(adapter.is_urgent());

    // clear() on quit emits urgent = false and resets state.
    adapter.bus_mut().emitted.clear();
    assert_eq!(adapter.clear(), DockTaskbarResult::Submitted);
    assert!(!adapter.is_urgent());
    assert_eq!(
        adapter.bus().emitted,
        vec![build_launcher_urgent_message(desktop_id, false)]
    );

    // Idle clear() emits nothing.
    adapter.bus_mut().emitted.clear();
    assert_eq!(adapter.clear(), DockTaskbarResult::Submitted);
    assert!(adapter.bus().emitted.is_empty());
}

// ---------------------------------------------------------------------------
// Production async Linux LauncherEntry publisher tests (urgency + badge/progress)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum AsyncUrgentOp {
    Emit {
        owner: String,
        count: i64,
        count_visible: bool,
        progress: f64,
        progress_visible: bool,
        urgent: bool,
    },
    Close,
}

struct AsyncUrgentTransportState {
    owner: Option<String>,
    owner_responses: VecDeque<Result<Option<String>, DockTaskbarFailure>>,
    alive_recipients: BTreeSet<String>,
    recipient_alive_responses: VecDeque<Result<bool, DockTaskbarFailure>>,
    installed_desktop_files: BTreeSet<String>,
    emit_results: VecDeque<Result<(), DockTaskbarFailure>>,
    emit_gates: VecDeque<oneshot::Receiver<Result<(), DockTaskbarFailure>>>,
    emit_started: VecDeque<oneshot::Sender<()>>,
    owner_change_on_next_emit: Option<Option<String>>,
    ops: Vec<AsyncUrgentOp>,
    closed: bool,
    in_flight_emits: usize,
    max_concurrent_emits: usize,
    partial_frames: usize,
}

impl AsyncUrgentTransportState {
    fn new(desktop_file: &str, owner: Option<&str>) -> Rc<RefCell<Self>> {
        let mut installed_desktop_files = BTreeSet::new();
        installed_desktop_files.insert(desktop_file.to_owned());
        let mut alive_recipients = BTreeSet::new();
        if let Some(owner) = owner {
            alive_recipients.insert(owner.to_owned());
        }
        Rc::new(RefCell::new(Self {
            owner: owner.map(str::to_owned),
            owner_responses: VecDeque::new(),
            alive_recipients,
            recipient_alive_responses: VecDeque::new(),
            installed_desktop_files,
            emit_results: VecDeque::new(),
            emit_gates: VecDeque::new(),
            emit_started: VecDeque::new(),
            owner_change_on_next_emit: None,
            ops: Vec::new(),
            closed: false,
            in_flight_emits: 0,
            max_concurrent_emits: 0,
            partial_frames: 0,
        }))
    }
}

struct UrgentFrameGuard {
    state: Rc<RefCell<AsyncUrgentTransportState>>,
    finished: bool,
}

impl Drop for UrgentFrameGuard {
    fn drop(&mut self) {
        let mut state = self.state.borrow_mut();
        state.in_flight_emits = state.in_flight_emits.saturating_sub(1);
        if !self.finished {
            state.partial_frames += 1;
        }
    }
}

#[derive(Clone)]
struct FakeAsyncLinuxUrgentTransport(Rc<RefCell<AsyncUrgentTransportState>>);

impl LinuxLauncherTransport for FakeAsyncLinuxUrgentTransport {
    fn desktop_file_installed(&self, desktop_id: &str) -> bool {
        let filename = format!("{desktop_id}.desktop");
        self.0.borrow().installed_desktop_files.contains(&filename)
    }

    async fn launcher_owner(&mut self) -> Result<Option<String>, DockTaskbarFailure> {
        let mut state = self.0.borrow_mut();
        if let Some(scripted) = state.owner_responses.pop_front() {
            return scripted;
        }
        Ok(state.owner.clone())
    }

    async fn recipient_alive(&mut self, recipient: &str) -> Result<bool, DockTaskbarFailure> {
        let mut state = self.0.borrow_mut();
        if let Some(scripted) = state.recipient_alive_responses.pop_front() {
            return scripted;
        }
        Ok(state.alive_recipients.contains(recipient))
    }

    async fn emit_update(
        &mut self,
        _: &str,
        _: &LauncherEntryMessage,
    ) -> Result<(), DockTaskbarFailure> {
        panic!("shared async Linux publisher must use emit_update_with_urgent");
    }

    async fn emit_update_with_urgent(
        &mut self,
        owner: &str,
        message: &LauncherEntryMessage,
        urgent: bool,
    ) -> Result<(), DockTaskbarFailure> {
        let (gate, started, scripted_result) = {
            let mut state = self.0.borrow_mut();
            assert!(
                !state.closed,
                "must never emit after closing the D-Bus connection"
            );
            state.in_flight_emits += 1;
            state.max_concurrent_emits = state.max_concurrent_emits.max(state.in_flight_emits);
            if let Some(next_owner) = state.owner_change_on_next_emit.take() {
                if let Some(ref next) = next_owner {
                    state.alive_recipients.insert(next.clone());
                }
                state.owner = next_owner;
            }
            (
                state.emit_gates.pop_front(),
                state.emit_started.pop_front(),
                state.emit_results.pop_front(),
            )
        };

        let mut guard = UrgentFrameGuard {
            state: self.0.clone(),
            finished: false,
        };
        if let Some(started) = started {
            let _ = started.send(());
        }
        let outcome = if let Some(gate) = gate {
            gate.await.unwrap_or(Ok(()))
        } else {
            scripted_result.unwrap_or(Ok(()))
        };
        guard.finished = true;
        drop(guard);

        outcome?;
        let LauncherEntryProperties {
            count,
            count_visible,
            progress,
            progress_visible,
        } = message.properties;
        self.0.borrow_mut().ops.push(AsyncUrgentOp::Emit {
            owner: owner.to_owned(),
            count,
            count_visible,
            progress,
            progress_visible,
            urgent,
        });
        Ok(())
    }

    async fn close(&mut self) -> Result<(), DockTaskbarFailure> {
        let mut state = self.0.borrow_mut();
        assert_eq!(
            state.in_flight_emits, 0,
            "close must wait until any in-flight emit completes"
        );
        state.closed = true;
        state.ops.push(AsyncUrgentOp::Close);
        Ok(())
    }
}

#[gpui::test]
fn linux_async_post_send_owner_query_failure_clears_urgent_and_keeps_obligation_until_success(
    cx: &mut TestAppContext,
) {
    let state = AsyncUrgentTransportState::new("org.riso.mail.desktop", Some(":1.10"));
    let adapter = Rc::new(AsyncLinuxDockAdapter::new(
        "org.riso.mail",
        FakeAsyncLinuxUrgentTransport(state.clone()),
    ));

    // Confirm a badge count first so cleanup preserves badge state.
    let badge = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.set_badge(7).await
    });
    cx.run_until_parked();
    assert_eq!(badge.now_or_never(), Some(DockTaskbarResult::Submitted));

    // 1. Fake records urgent=true on :1.10 and then fails the post-send owner query:
    //    request returns Failed(Connection) and still ends with an ordered urgent=false clear.
    {
        let mut s = state.borrow_mut();
        s.ops.clear();
        s.owner_responses.push_back(Ok(Some(":1.10".to_owned())));
        s.owner_responses
            .push_back(Err(DockTaskbarFailure::Connection));
    }
    let failed_req = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.set_urgent(true).await
    });
    cx.run_until_parked();
    assert_eq!(
        failed_req.now_or_never(),
        Some(DockTaskbarResult::Failed(DockTaskbarFailure::Connection)),
        "post-send owner query failure must surface Failed(Connection)"
    );
    assert_eq!(
        state.borrow().ops,
        vec![
            AsyncUrgentOp::Emit {
                owner: ":1.10".to_owned(),
                count: 7,
                count_visible: true,
                progress: 0.0,
                progress_visible: false,
                urgent: true,
            },
            AsyncUrgentOp::Emit {
                owner: ":1.10".to_owned(),
                count: 7,
                count_visible: true,
                progress: 0.0,
                progress_visible: false,
                urgent: false,
            },
        ],
        "after recording urgent=true and failing the owner query, the adapter must still emit urgent=false"
    );

    // 2. When clear attempts fail transiently after a post-send owner-query failure,
    //    the cleanup obligation is kept until a later retry succeeds.
    {
        let mut s = state.borrow_mut();
        s.ops.clear();
        s.owner_responses.push_back(Ok(Some(":1.10".to_owned())));
        s.owner_responses
            .push_back(Err(DockTaskbarFailure::Connection));
        // 1st emit (urgent=true) succeeds; immediate clear and next retry fail transiently.
        s.emit_results.push_back(Ok(()));
        s.emit_results
            .push_back(Err(DockTaskbarFailure::Connection));
        s.emit_results
            .push_back(Err(DockTaskbarFailure::Connection));
    }
    let failed_req2 = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.set_urgent(true).await
    });
    cx.run_until_parked();
    assert_eq!(
        failed_req2.now_or_never(),
        Some(DockTaskbarResult::Failed(DockTaskbarFailure::Connection))
    );
    assert_eq!(
        state.borrow().ops,
        vec![AsyncUrgentOp::Emit {
            owner: ":1.10".to_owned(),
            count: 7,
            count_visible: true,
            progress: 0.0,
            progress_visible: false,
            urgent: true,
        }],
        "only urgent=true succeeded before transient clear failure"
    );

    // First retry fails on emit; obligation must remain.
    let retry1 = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.retry_urgency_cleanup().await
    });
    cx.run_until_parked();
    assert_eq!(
        retry1.now_or_never(),
        Some(DockTaskbarResult::Failed(DockTaskbarFailure::Attention))
    );

    // Second retry fails on recipient liveness check; obligation must still remain.
    state
        .borrow_mut()
        .recipient_alive_responses
        .push_back(Err(DockTaskbarFailure::Connection));
    let retry2 = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.set_urgent(false).await
    });
    cx.run_until_parked();
    assert_eq!(
        retry2.now_or_never(),
        Some(DockTaskbarResult::Failed(DockTaskbarFailure::Attention))
    );

    // Third retry emits urgent=false, then fails its post-clear recipient liveness confirmation:
    // obligation must still remain until confirmation succeeds.
    {
        let mut s = state.borrow_mut();
        s.recipient_alive_responses.push_back(Ok(true));
        s.recipient_alive_responses
            .push_back(Err(DockTaskbarFailure::Connection));
    }
    let retry2b = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.retry_urgency_cleanup().await
    });
    cx.run_until_parked();
    assert_eq!(
        retry2b.now_or_never(),
        Some(DockTaskbarResult::Failed(DockTaskbarFailure::Attention))
    );

    // Transport recovers: retry clears :1.10 with urgent=false and drops the obligation.
    let retry3 = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.retry_urgency_cleanup().await
    });
    cx.run_until_parked();
    assert_eq!(retry3.now_or_never(), Some(DockTaskbarResult::Submitted));
    assert_eq!(
        state.borrow().ops.last(),
        Some(&AsyncUrgentOp::Emit {
            owner: ":1.10".to_owned(),
            count: 7,
            count_visible: true,
            progress: 0.0,
            progress_visible: false,
            urgent: false,
        }),
        "retained obligation must emit urgent=false once the bus recovers"
    );

    // Once cleared, a further retry emits nothing.
    state.borrow_mut().ops.clear();
    let noop = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.retry_urgency_cleanup().await
    });
    cx.run_until_parked();
    assert_eq!(noop.now_or_never(), Some(DockTaskbarResult::Submitted));
    assert!(state.borrow().ops.is_empty());

    // 3. Generation safety: if a newer request succeeds while an old recipient was still tracked,
    //    cleanup retry must never clear the newer active urgent request.
    {
        let mut s = state.borrow_mut();
        s.owner_responses.push_back(Ok(Some(":1.10".to_owned())));
        s.owner_responses
            .push_back(Err(DockTaskbarFailure::Connection));
        s.emit_results.push_back(Ok(()));
        s.emit_results
            .push_back(Err(DockTaskbarFailure::Connection));
    }
    let failed_gen1 = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.set_urgent(true).await
    });
    cx.run_until_parked();
    assert_eq!(
        failed_gen1.now_or_never(),
        Some(DockTaskbarResult::Failed(DockTaskbarFailure::Connection))
    );

    let live_gen2 = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.set_urgent(true).await
    });
    cx.run_until_parked();
    assert_eq!(live_gen2.now_or_never(), Some(DockTaskbarResult::Submitted));

    state.borrow_mut().ops.clear();
    let retry_while_live = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.retry_urgency_cleanup().await
    });
    cx.run_until_parked();
    assert_eq!(
        retry_while_live.now_or_never(),
        Some(DockTaskbarResult::Submitted)
    );
    assert!(
        state.borrow().ops.is_empty(),
        "cleanup retry must not clear the current live urgent request"
    );

    let final_clear = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.set_urgent(false).await
    });
    cx.run_until_parked();
    assert_eq!(
        final_clear.now_or_never(),
        Some(DockTaskbarResult::Submitted)
    );
    assert_eq!(
        state.borrow().ops,
        vec![AsyncUrgentOp::Emit {
            owner: ":1.10".to_owned(),
            count: 7,
            count_visible: true,
            progress: 0.0,
            progress_visible: false,
            urgent: false,
        }]
    );

    // 4. If a post-send owner-query failure and transient clear failure are still pending when quit runs,
    //    quit still clears :1.10 with urgent=false before closing the connection.
    {
        let mut s = state.borrow_mut();
        s.ops.clear();
        s.owner_responses.push_back(Ok(Some(":1.10".to_owned())));
        s.owner_responses
            .push_back(Err(DockTaskbarFailure::Connection));
        s.emit_results.push_back(Ok(()));
        s.emit_results
            .push_back(Err(DockTaskbarFailure::Connection));
    }
    let failed_before_quit = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.set_urgent(true).await
    });
    cx.run_until_parked();
    assert_eq!(
        failed_before_quit.now_or_never(),
        Some(DockTaskbarResult::Failed(DockTaskbarFailure::Connection))
    );

    state.borrow_mut().ops.clear();
    let quit = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.quit_clear_and_close().await
    });
    cx.run_until_parked();
    assert_eq!(quit.now_or_never(), Some(DockTaskbarResult::Submitted));
    assert_eq!(
        state.borrow().ops,
        vec![
            AsyncUrgentOp::Emit {
                owner: ":1.10".to_owned(),
                count: 0,
                count_visible: false,
                progress: 0.0,
                progress_visible: false,
                urgent: false,
            },
            AsyncUrgentOp::Close,
        ],
        "quit must still clear a retained post-send-failure urgency obligation before closing"
    );
}

#[gpui::test]
fn linux_async_blocked_badge_and_queued_progress_clear_before_unstarted_writes_and_never_repeat_urgent(
    cx: &mut TestAppContext,
) {
    let state = AsyncUrgentTransportState::new("org.riso.mail.desktop", Some(":1.10"));
    let adapter = Rc::new(AsyncLinuxDockAdapter::new(
        "org.riso.mail",
        FakeAsyncLinuxUrgentTransport(state.clone()),
    ));

    // Start with urgency active on :1.10.
    let start = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.set_urgent(true).await
    });
    cx.run_until_parked();
    assert_eq!(start.now_or_never(), Some(DockTaskbarResult::Submitted));
    state.borrow_mut().ops.clear();

    // Pause a badge write mid-frame on the wire and queue two progress writes behind it.
    let (gate_tx, gate_rx) = oneshot::channel();
    let (started_tx, started_rx) = oneshot::channel();
    {
        let mut s = state.borrow_mut();
        s.emit_gates.push_back(gate_rx);
        s.emit_started.push_back(started_tx);
    }

    let in_flight_badge = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.set_badge(5).await
    });
    cx.run_until_parked();
    assert!(
        started_rx.now_or_never().is_some(),
        "badge write must be mid-frame on the wire"
    );
    assert_eq!(state.borrow().in_flight_emits, 1);

    let p1 = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.set_progress(TaskbarProgress::Normal(25)).await
    });
    let p2 = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.set_progress(TaskbarProgress::Normal(75)).await
    });
    cx.run_until_parked();
    assert!(!in_flight_badge.is_ready() && !p1.is_ready() && !p2.is_ready());

    // Urgency ends (e.g. activation or time limit) while the badge write is in flight.
    adapter.end_urgency();
    let clear = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.set_urgent(false).await
    });
    cx.run_until_parked();
    assert_eq!(
        state.borrow().partial_frames,
        0,
        "ending urgency must not cut the in-flight frame in half"
    );

    // Let the in-flight badge write finish; clear must run before queued progress writes,
    // and no later snapshot may repeat urgent=true.
    gate_tx.send(Ok(())).unwrap();
    cx.run_until_parked();
    assert_eq!(
        in_flight_badge.now_or_never(),
        Some(DockTaskbarResult::Submitted)
    );
    assert_eq!(p1.now_or_never(), Some(DockTaskbarResult::Submitted));
    assert_eq!(p2.now_or_never(), Some(DockTaskbarResult::Submitted));
    assert_eq!(clear.now_or_never(), Some(DockTaskbarResult::Submitted));
    assert_eq!(state.borrow().max_concurrent_emits, 1);
    assert_eq!(state.borrow().partial_frames, 0);

    assert_eq!(
        state.borrow().ops,
        vec![
            AsyncUrgentOp::Emit {
                owner: ":1.10".to_owned(),
                count: 5,
                count_visible: true,
                progress: 0.0,
                progress_visible: false,
                urgent: true,
            },
            AsyncUrgentOp::Emit {
                owner: ":1.10".to_owned(),
                count: 5,
                count_visible: true,
                progress: 0.0,
                progress_visible: false,
                urgent: false,
            },
            AsyncUrgentOp::Emit {
                owner: ":1.10".to_owned(),
                count: 5,
                count_visible: true,
                progress: 0.25,
                progress_visible: true,
                urgent: false,
            },
            AsyncUrgentOp::Emit {
                owner: ":1.10".to_owned(),
                count: 5,
                count_visible: true,
                progress: 0.75,
                progress_visible: true,
                urgent: false,
            },
        ],
        "clear must precede unstarted progress writes and no later snapshot may repeat urgent=true"
    );

    // A later owner-change replay must also never repeat urgent=true.
    {
        let mut s = state.borrow_mut();
        s.ops.clear();
        s.alive_recipients.insert(":1.20".to_owned());
        s.owner = Some(":1.20".to_owned());
    }
    let replay = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.on_launcher_owner_changed().await
    });
    cx.run_until_parked();
    assert_eq!(replay.now_or_never(), Some(DockTaskbarResult::Submitted));
    assert_eq!(
        state.borrow().ops,
        vec![AsyncUrgentOp::Emit {
            owner: ":1.20".to_owned(),
            count: 5,
            count_visible: true,
            progress: 0.75,
            progress_visible: true,
            urgent: false,
        }]
    );
}

#[gpui::test]
fn linux_async_live_old_launcher_and_replacement_owner_both_cleared_on_cancel_and_quit(
    cx: &mut TestAppContext,
) {
    // 1. Cancel clears both a still-live old launcher (:1.10) and its replacement owner (:1.20) by unique name.
    {
        let state = AsyncUrgentTransportState::new("org.riso.mail.desktop", Some(":1.10"));
        state
            .borrow_mut()
            .alive_recipients
            .insert(":1.20".to_owned());
        let adapter = Rc::new(AsyncLinuxDockAdapter::new(
            "org.riso.mail",
            FakeAsyncLinuxUrgentTransport(state.clone()),
        ));

        let req = cx.spawn({
            let adapter = adapter.clone();
            async move |_| adapter.set_urgent(true).await
        });
        cx.run_until_parked();
        assert_eq!(req.now_or_never(), Some(DockTaskbarResult::Submitted));

        // Ownership moves to :1.20 while :1.10 remains alive on the bus.
        // Fail the immediate clear of :1.10 during owner-change replay so BOTH :1.10 and :1.20 hold urgent=true.
        {
            let mut s = state.borrow_mut();
            s.ops.clear();
            s.owner = Some(":1.20".to_owned());
            s.emit_results
                .push_back(Err(DockTaskbarFailure::Connection));
            s.emit_results.push_back(Ok(()));
        }
        let switched = cx.spawn({
            let adapter = adapter.clone();
            async move |_| adapter.on_launcher_owner_changed().await
        });
        cx.run_until_parked();
        assert_eq!(switched.now_or_never(), Some(DockTaskbarResult::Submitted));
        assert_eq!(
            state.borrow().ops,
            vec![AsyncUrgentOp::Emit {
                owner: ":1.20".to_owned(),
                count: 0,
                count_visible: false,
                progress: 0.0,
                progress_visible: false,
                urgent: true,
            }]
        );

        // Cancel must clear BOTH :1.10 and :1.20 by unique name.
        state.borrow_mut().ops.clear();
        let cancel = cx.spawn({
            let adapter = adapter.clone();
            async move |_| adapter.set_urgent(false).await
        });
        cx.run_until_parked();
        assert_eq!(cancel.now_or_never(), Some(DockTaskbarResult::Submitted));

        let cleared_owners: BTreeSet<String> = state
            .borrow()
            .ops
            .iter()
            .map(|op| match op {
                AsyncUrgentOp::Emit {
                    owner,
                    urgent: false,
                    ..
                } => owner.clone(),
                other => panic!("expected urgent=false clear emit, got {other:?}"),
            })
            .collect();
        assert_eq!(
            cleared_owners,
            BTreeSet::from([":1.10".to_owned(), ":1.20".to_owned()]),
            "cancel must clear both the still-live old launcher and the replacement owner by unique name"
        );
    }

    // 2. Quit clears both a still-live old launcher (:1.10) and its replacement owner (:1.20) by unique name before close.
    {
        let state = AsyncUrgentTransportState::new("org.riso.mail.desktop", Some(":1.10"));
        state
            .borrow_mut()
            .alive_recipients
            .insert(":1.20".to_owned());
        let adapter = Rc::new(AsyncLinuxDockAdapter::new(
            "org.riso.mail",
            FakeAsyncLinuxUrgentTransport(state.clone()),
        ));

        let badge = cx.spawn({
            let adapter = adapter.clone();
            async move |_| adapter.set_badge(3).await
        });
        cx.run_until_parked();
        assert_eq!(badge.now_or_never(), Some(DockTaskbarResult::Submitted));

        let req = cx.spawn({
            let adapter = adapter.clone();
            async move |_| adapter.set_urgent(true).await
        });
        cx.run_until_parked();
        assert_eq!(req.now_or_never(), Some(DockTaskbarResult::Submitted));

        // Replacement owner :1.20 takes over while :1.10 remains alive; fail the intermediate :1.10 clear
        // so both :1.10 and :1.20 still hold urgency when quit arrives.
        {
            let mut s = state.borrow_mut();
            s.owner = Some(":1.20".to_owned());
            s.emit_results
                .push_back(Err(DockTaskbarFailure::Connection));
            s.emit_results.push_back(Ok(()));
        }
        let switched = cx.spawn({
            let adapter = adapter.clone();
            async move |_| adapter.on_launcher_owner_changed().await
        });
        cx.run_until_parked();
        assert_eq!(switched.now_or_never(), Some(DockTaskbarResult::Submitted));

        state.borrow_mut().ops.clear();
        let quit = cx.spawn({
            let adapter = adapter.clone();
            async move |_| adapter.quit_clear_and_close().await
        });
        cx.run_until_parked();
        assert_eq!(quit.now_or_never(), Some(DockTaskbarResult::Submitted));

        let ops = &state.borrow().ops;
        assert_eq!(
            ops.last(),
            Some(&AsyncUrgentOp::Close),
            "quit must close the bus connection after clearing every launcher"
        );
        let cleared_owners: BTreeSet<String> = ops[..ops.len() - 1]
            .iter()
            .map(|op| match op {
                AsyncUrgentOp::Emit {
                    owner,
                    count: 0,
                    count_visible: false,
                    progress,
                    progress_visible: false,
                    urgent: false,
                } if *progress == 0.0 => owner.clone(),
                other => panic!("expected clear snapshot on quit, got {other:?}"),
            })
            .collect();
        assert_eq!(
            cleared_owners,
            BTreeSet::from([":1.10".to_owned(), ":1.20".to_owned()]),
            "quit must clear both the live old launcher and the replacement owner by unique name before closing"
        );
    }

    // 3. A still-live old launcher that loses the well-known name (no replacement owner) is still cleared by unique name;
    //    a dead old launcher is skipped cleanly.
    {
        let state = AsyncUrgentTransportState::new("org.riso.mail.desktop", Some(":1.10"));
        let adapter = Rc::new(AsyncLinuxDockAdapter::new(
            "org.riso.mail",
            FakeAsyncLinuxUrgentTransport(state.clone()),
        ));

        let req = cx.spawn({
            let adapter = adapter.clone();
            async move |_| adapter.set_urgent(true).await
        });
        cx.run_until_parked();
        assert_eq!(req.now_or_never(), Some(DockTaskbarResult::Submitted));

        // :1.10 drops com.canonical.Unity while its unique name stays alive on the bus.
        {
            let mut s = state.borrow_mut();
            s.ops.clear();
            s.owner = None;
        }
        let lost = cx.spawn({
            let adapter = adapter.clone();
            async move |_| adapter.on_launcher_owner_lost(":1.10").await
        });
        cx.run_until_parked();
        assert_eq!(lost.now_or_never(), Some(DockTaskbarResult::Submitted));
        assert_eq!(
            state.borrow().ops,
            vec![AsyncUrgentOp::Emit {
                owner: ":1.10".to_owned(),
                count: 0,
                count_visible: false,
                progress: 0.0,
                progress_visible: false,
                urgent: false,
            }],
            "losing the well-known name while the old launcher stays alive must clear it by unique name"
        );

        // Now request on :1.30, then kill :1.30 (dead on bus): cancel must skip emitting to a dead name.
        {
            let mut s = state.borrow_mut();
            s.ops.clear();
            s.alive_recipients.insert(":1.30".to_owned());
            s.owner = Some(":1.30".to_owned());
        }
        let req2 = cx.spawn({
            let adapter = adapter.clone();
            async move |_| adapter.set_urgent(true).await
        });
        cx.run_until_parked();
        assert_eq!(req2.now_or_never(), Some(DockTaskbarResult::Submitted));

        {
            let mut s = state.borrow_mut();
            s.ops.clear();
            s.owner = None;
            s.alive_recipients.remove(":1.30");
        }
        let cancel_dead = cx.spawn({
            let adapter = adapter.clone();
            async move |_| adapter.set_urgent(false).await
        });
        cx.run_until_parked();
        assert_eq!(
            cancel_dead.now_or_never(),
            Some(DockTaskbarResult::Submitted)
        );
        assert!(
            state.borrow().ops.is_empty(),
            "dead launcher unique name must not receive a clear emit"
        );
    }
}
