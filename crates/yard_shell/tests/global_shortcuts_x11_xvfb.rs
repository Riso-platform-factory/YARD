#![cfg(target_os = "linux")]

//! Linux X11 protocol integration tests for `yard_shell/global_shortcuts` (#77 part B)
//! against an isolated private `Xvfb` server.
//!
//! Spawns `Xvfb -displayfd 1 -nolisten tcp -screen 0 640x480x24 +extension XTEST -noreset`
//! on a free display and never touches the host display or mutates process environment
//! variables. When the `Xvfb` binary is not installed, each test prints a skip line and
//! returns without failing.
//!
//! Delivery cases use Ctrl+Alt+Shift with F-keys: without Shift, the default
//! XKB map consumes Ctrl+Alt+F1–F12 as server SwitchScreen actions before grabs.
//!
//! Assumed hidden seams on `yard_shell::GlobalShortcutBackend` (`#[cfg(target_os = "linux")]`):
//! - `#[doc(hidden)] pub fn x11_for_tests(display: &str) -> Self`
//!   (mirrors `SystemEventsBackend::linux_bus_for_tests(&str)` — starts the real X11
//!   worker on a private `x11rb` connection to `display` without consulting process env).
//! - `#[doc(hidden)] pub fn x11_worker_wakeups(&self) -> u64`
//!   (monotonic count of X11 worker event-loop wakeups from its blocking wait).
//! - `#[doc(hidden)] pub fn x11_worker_running(&self) -> bool`
//!   (true while the X11 worker thread is alive; false once it has exited).

#[path = "support/retry_time.rs"]
mod retry_time;

use futures::FutureExt as _;
use gpui::TestAppContext;
use std::{
    cell::Cell,
    io::{self, BufRead as _, BufReader, IoSlice},
    process::{Child, Command, Stdio},
    rc::Rc,
    thread,
    time::{Duration, Instant},
};
use x11rb::{
    COPY_DEPTH_FROM_PARENT, COPY_FROM_PARENT, CURRENT_TIME,
    connection::{Connection as _, RequestConnection as _},
    errors::ReplyError,
    protocol::{
        Event,
        xproto::{
            ConnectionExt as _, CreateWindowAux, EventMask, GrabMode, GrabStatus, InputFocus,
            KEY_PRESS_EVENT, KEY_RELEASE_EVENT, MappingStatus, ModMask, WindowClass,
        },
    },
    rust_connection::RustConnection,
};
use yard_shell::{
    Extension, GlobalShortcutBackend, GlobalShortcutError, GlobalShortcutUnavailable,
    set_global_shortcuts_backend,
};

const X11_BAD_ACCESS: u8 = 10;
const XTEST_FAKE_INPUT_OPCODE: u8 = 2;

const XK_NUM_LOCK: u32 = 0xff7f;
const XK_CAPS_LOCK: u32 = 0xffe5;
const XK_F8: u32 = 0xffc5;
const XK_F9: u32 = 0xffc6;
const XK_F10: u32 = 0xffc7;
const XK_SHIFT_L: u32 = 0xffe1;
const XK_CONTROL_L: u32 = 0xffe3;
const XK_ALT_L: u32 = 0xffe9;

const LOCK_MASK: u16 = 1 << 1; // Caps Lock
const CONTROL_MASK: u16 = 1 << 2;
const MOD1_MASK: u16 = 1 << 3; // Default Alt
const MOD3_MASK: u16 = 1 << 5; // Non-default Alt target
const SHIFT_MASK: u16 = 1 << 0;

struct PrivateXvfb {
    child: Option<Child>,
    display: String,
}

impl PrivateXvfb {
    fn start() -> Option<Self> {
        let mut child = match Command::new("Xvfb")
            .args([
                "-displayfd",
                "1",
                "-nolisten",
                "tcp",
                "-screen",
                "0",
                "640x480x24",
                "+extension",
                "XTEST",
                "-noreset",
            ])
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("XDG_SESSION_TYPE")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => child,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                eprintln!("skipping Linux X11 Xvfb test: Xvfb binary is not installed");
                return None;
            }
            Err(error) => panic!("failed to start private Xvfb: {error}"),
        };

        let stdout = child.stdout.take().expect("Xvfb -displayfd stdout pipe");
        let mut line = String::new();
        BufReader::new(stdout)
            .read_line(&mut line)
            .expect("read Xvfb display number from -displayfd");
        let trimmed = line.trim();
        assert!(
            !trimmed.is_empty(),
            "Xvfb exited without reporting a display number on -displayfd"
        );
        let display_num: u32 = trimmed
            .parse()
            .unwrap_or_else(|err| panic!("unexpected Xvfb display number {trimmed:?}: {err}"));

        Some(Self {
            child: Some(child),
            display: format!(":{display_num}"),
        })
    }

    fn kill(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for PrivateXvfb {
    fn drop(&mut self) {
        self.kill();
    }
}

struct X11Peer {
    conn: RustConnection,
    root: u32,
}

impl X11Peer {
    fn connect(display: &str) -> Self {
        let (conn, screen_num) =
            RustConnection::connect(Some(display)).expect("connect peer to private Xvfb");
        let root = conn.setup().roots[screen_num].root;
        Self { conn, root }
    }

    fn keycode_for_keysym(&self, target_keysym: u32) -> u8 {
        let min = self.conn.setup().min_keycode;
        let max = self.conn.setup().max_keycode;
        let count = max - min + 1;
        let reply = self
            .conn
            .get_keyboard_mapping(min, count)
            .expect("send GetKeyboardMapping")
            .reply()
            .expect("read GetKeyboardMapping");
        let per = usize::from(reply.keysyms_per_keycode);
        assert!(per > 0, "X server returned 0 keysyms per keycode");

        // Prefer column 0 (base unshifted keysym), then fall back to any column.
        for (idx, chunk) in reply.keysyms.chunks_exact(per).enumerate() {
            if chunk[0] == target_keysym {
                return min + idx as u8;
            }
        }
        for (idx, chunk) in reply.keysyms.chunks_exact(per).enumerate() {
            if chunk.contains(&target_keysym) {
                return min + idx as u8;
            }
        }
        panic!("keysym 0x{target_keysym:x} not found in Xvfb keymap");
    }

    fn num_lock_mask(&self) -> u16 {
        let mod_map = self
            .conn
            .get_modifier_mapping()
            .expect("send GetModifierMapping")
            .reply()
            .expect("read GetModifierMapping");
        let per = usize::from(mod_map.keycodes_per_modifier());
        if per == 0 {
            return 0;
        }
        let min = self.conn.setup().min_keycode;
        let max = self.conn.setup().max_keycode;
        let kb = self
            .conn
            .get_keyboard_mapping(min, max - min + 1)
            .expect("send GetKeyboardMapping")
            .reply()
            .expect("read GetKeyboardMapping");
        let syms_per = usize::from(kb.keysyms_per_keycode);
        for slot in 3..8usize {
            let start = slot * per;
            let end = start + per;
            if let Some(codes) = mod_map.keycodes.get(start..end) {
                for &kc in codes {
                    if kc >= min && kc <= max {
                        let offset = usize::from(kc - min) * syms_per;
                        if kb.keysyms[offset..offset + syms_per].contains(&XK_NUM_LOCK) {
                            return 1u16 << slot;
                        }
                    }
                }
            }
        }
        0
    }

    fn try_grab(&self, keycode: u8, mask: u16) -> Result<(), ReplyError> {
        let res = self
            .conn
            .grab_key(
                false,
                self.root,
                ModMask::from(mask),
                keycode,
                GrabMode::ASYNC,
                GrabMode::ASYNC,
            )
            .expect("send GrabKey")
            .check();
        self.conn.flush().expect("flush GrabKey");
        res
    }

    fn assert_grab_conflicts(&self, keycode: u8, mask: u16, label: &str) {
        match self.try_grab(keycode, mask) {
            Err(ReplyError::X11Error(err)) if err.error_code == X11_BAD_ACCESS => {}
            other => panic!(
                "expected BadAccess ({X11_BAD_ACCESS}) for {label} (keycode={keycode}, mask=0x{mask:04x}), got {other:?}"
            ),
        }
    }

    fn ungrab(&self, keycode: u8, mask: u16) {
        self.conn
            .ungrab_key(keycode, self.root, ModMask::from(mask))
            .expect("send UngrabKey")
            .check()
            .expect("UngrabKey check");
        self.conn.flush().expect("flush UngrabKey");
    }

    fn send_xtest_key(&self, event_type: u8, keycode: u8) {
        let ext = self
            .conn
            .query_extension(b"XTEST")
            .expect("query XTEST")
            .reply()
            .expect("XTEST reply");
        assert!(ext.present, "private Xvfb must have XTEST enabled");

        let mut request = [0u8; 36];
        request[0] = ext.major_opcode;
        request[1] = XTEST_FAKE_INPUT_OPCODE;
        request[2..4].copy_from_slice(&9u16.to_ne_bytes());
        request[4] = event_type;
        request[5] = keycode;

        let slices = [IoSlice::new(&request)];
        self.conn
            .send_request_without_reply(&slices, Vec::new())
            .expect("send XTestFakeInput")
            .check()
            .expect("XTestFakeInput check");
        self.conn.flush().expect("flush XTestFakeInput");
    }

    fn press_and_release_chord(&self, modifier_keysyms: &[u32], key_keysym: u32) {
        let mod_codes: Vec<u8> = modifier_keysyms
            .iter()
            .map(|&ks| self.keycode_for_keysym(ks))
            .collect();
        let key_code = self.keycode_for_keysym(key_keysym);

        for &mc in &mod_codes {
            self.send_xtest_key(KEY_PRESS_EVENT, mc);
        }
        self.send_xtest_key(KEY_PRESS_EVENT, key_code);
        self.send_xtest_key(KEY_RELEASE_EVENT, key_code);
        for &mc in mod_codes.iter().rev() {
            self.send_xtest_key(KEY_RELEASE_EVENT, mc);
        }
        // Round-trip sync so Xvfb has processed every synthetic event.
        self.sync();
    }

    fn sync(&self) {
        let _ = self
            .conn
            .get_input_focus()
            .expect("send GetInputFocus")
            .reply()
            .expect("sync GetInputFocus");
    }

    fn press_key(&self, keysym: u32) {
        let keycode = self.keycode_for_keysym(keysym);
        self.send_xtest_key(KEY_PRESS_EVENT, keycode);
        self.sync();
    }

    fn release_key(&self, keysym: u32) {
        let keycode = self.keycode_for_keysym(keysym);
        self.send_xtest_key(KEY_RELEASE_EVENT, keycode);
        self.sync();
    }

    fn tap_key(&self, keysym: u32) {
        let keycode = self.keycode_for_keysym(keysym);
        self.send_xtest_key(KEY_PRESS_EVENT, keycode);
        self.send_xtest_key(KEY_RELEASE_EVENT, keycode);
        self.sync();
    }

    fn modifier_mask_for_keysym(&self, target_keysym: u32) -> u16 {
        let mod_map = self
            .conn
            .get_modifier_mapping()
            .expect("send GetModifierMapping")
            .reply()
            .expect("read GetModifierMapping");
        let per = usize::from(mod_map.keycodes_per_modifier());
        if per == 0 {
            return 0;
        }
        let min = self.conn.setup().min_keycode;
        let max = self.conn.setup().max_keycode;
        let kb = self
            .conn
            .get_keyboard_mapping(min, max - min + 1)
            .expect("send GetKeyboardMapping")
            .reply()
            .expect("read GetKeyboardMapping");
        let syms_per = usize::from(kb.keysyms_per_keycode);
        let mut mask = 0u16;
        for slot in 0..8usize {
            let start = slot * per;
            let end = start + per;
            if let Some(codes) = mod_map.keycodes.get(start..end) {
                for &kc in codes {
                    if kc >= min && kc <= max {
                        let offset = usize::from(kc - min) * syms_per;
                        if kb.keysyms[offset..offset + syms_per].contains(&target_keysym) {
                            mask |= 1u16 << slot;
                        }
                    }
                }
            }
        }
        mask
    }

    fn remap_alt_from_mod1_to_mod3(&self) {
        let mod_map = self
            .conn
            .get_modifier_mapping()
            .expect("send GetModifierMapping")
            .reply()
            .expect("read GetModifierMapping");
        let per = usize::from(mod_map.keycodes_per_modifier());
        assert!(per > 0, "Xvfb modifier map must be non-empty");
        assert_eq!(
            self.modifier_mask_for_keysym(XK_ALT_L),
            MOD1_MASK,
            "expected default Xvfb keymap to place Alt_L on Mod1"
        );
        let mut keycodes = mod_map.keycodes.clone();
        let mod1_start = 3 * per;
        let mod3_start = 5 * per;
        for offset in 0..per {
            keycodes.swap(mod1_start + offset, mod3_start + offset);
        }
        let reply = self
            .conn
            .set_modifier_mapping(&keycodes)
            .expect("send SetModifierMapping")
            .reply()
            .expect("read SetModifierMapping");
        assert_eq!(
            reply.status,
            MappingStatus::SUCCESS,
            "SetModifierMapping moving Alt from Mod1 to Mod3 must succeed"
        );
        self.sync();
        assert_eq!(
            self.modifier_mask_for_keysym(XK_ALT_L),
            MOD3_MASK,
            "Alt_L must now map to Mod3 on the private Xvfb server"
        );
    }

    fn create_focused_key_window(&self) -> u32 {
        let wid = self.conn.generate_id().expect("generate X11 window id");
        self.conn
            .create_window(
                COPY_DEPTH_FROM_PARENT,
                wid,
                self.root,
                0,
                0,
                100,
                100,
                0,
                WindowClass::INPUT_OUTPUT,
                COPY_FROM_PARENT,
                &CreateWindowAux::new().event_mask(EventMask::KEY_PRESS),
            )
            .expect("send CreateWindow")
            .check()
            .expect("CreateWindow check");
        self.conn
            .map_window(wid)
            .expect("send MapWindow")
            .check()
            .expect("MapWindow check");
        self.conn
            .set_input_focus(InputFocus::POINTER_ROOT, wid, CURRENT_TIME)
            .expect("send SetInputFocus")
            .check()
            .expect("SetInputFocus check");
        self.sync();
        // Drain any pre-existing events on this connection.
        while self
            .conn
            .poll_for_event()
            .expect("poll initial client events")
            .is_some()
        {}
        wid
    }

    fn try_grab_keyboard(&self) -> GrabStatus {
        self.conn
            .grab_keyboard(
                false,
                self.root,
                CURRENT_TIME,
                GrabMode::ASYNC,
                GrabMode::ASYNC,
            )
            .expect("send GrabKeyboard")
            .reply()
            .expect("read GrabKeyboard")
            .status
    }

    fn ungrab_keyboard(&self) {
        self.conn
            .ungrab_keyboard(CURRENT_TIME)
            .expect("send UngrabKeyboard")
            .check()
            .expect("UngrabKeyboard check");
        self.conn.flush().expect("flush UngrabKeyboard");
    }

    fn wait_for_key_press(&self, expected_keycode: u8, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            while let Some(event) = self.conn.poll_for_event().expect("poll client events") {
                if let Event::KeyPress(ev) = event
                    && ev.detail == expected_keycode
                {
                    return true;
                }
            }
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

fn lock_variants(base: u16, num_lock: u16) -> Vec<u16> {
    let mut variants = vec![base, base | LOCK_MASK];
    if num_lock != 0 && num_lock != LOCK_MASK {
        variants.push(base | num_lock);
        variants.push(base | LOCK_MASK | num_lock);
    }
    variants
}

fn resolve_async<F: Future>(future: F, cx: &mut TestAppContext, timeout: Duration) -> F::Output {
    let mut future = std::pin::pin!(future);
    let deadline = Instant::now() + timeout;
    loop {
        cx.run_until_parked();
        if let Some(output) = future.as_mut().now_or_never() {
            return output;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for X11 global-shortcut future to resolve"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn wait_until(cx: &mut TestAppContext, timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        cx.run_until_parked();
        if pred() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn setup_x11_backend_and_extension(
    cx: &mut TestAppContext,
    display: &str,
    name: &str,
) -> (GlobalShortcutBackend, Extension) {
    cx.executor().allow_parking();
    let backend = GlobalShortcutBackend::x11_for_tests(display);
    let ext = cx.update(|cx| {
        set_global_shortcuts_backend(cx, backend.clone());
        Extension::new(cx, name).unwrap()
    });
    (backend, ext)
}

fn setup_x11_extension(cx: &mut TestAppContext, display: &str, name: &str) -> Extension {
    setup_x11_backend_and_extension(cx, display, name).1
}

#[gpui::test]
fn x11_checked_grab_lock_variants_xtest_press_and_release_reclaim(cx: &mut TestAppContext) {
    let Some(xvfb) = PrivateXvfb::start() else {
        return;
    };
    let peer = X11Peer::connect(&xvfb.display);
    let ext = setup_x11_extension(cx, &xvfb.display, "quick_capture");

    let base_mask = CONTROL_MASK | MOD1_MASK | SHIFT_MASK;
    let num_lock = peer.num_lock_mask();
    let f9 = peer.keycode_for_keysym(XK_F9);

    // 1. Checked grab succeeds and reserves the chord + every Caps/Num Lock variant on Xvfb.
    let hits = Rc::new(Cell::new(0usize));
    let hits_cb = hits.clone();
    let reg = resolve_async(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "capture", "ctrl-alt-shift-f9", move |_| {
                hits_cb.set(hits_cb.get() + 1);
            })
        }),
        cx,
        Duration::from_secs(5),
    )
    .expect("checked X11 grab must succeed on private Xvfb");

    for variant in lock_variants(base_mask, num_lock) {
        peer.assert_grab_conflicts(f9, variant, "lock variant grabbed by YARD");
    }

    // 2. Pressing through XTEST reaches the callback exactly once (release does not fire again).
    peer.press_and_release_chord(&[XK_CONTROL_L, XK_ALT_L, XK_SHIFT_L], XK_F9);
    assert!(
        wait_until(cx, Duration::from_secs(3), || hits.get() >= 1),
        "XTEST press must deliver to the registered callback"
    );
    // Give any stray release/duplicate event time to arrive.
    thread::sleep(Duration::from_millis(50));
    cx.run_until_parked();
    assert_eq!(
        hits.get(),
        1,
        "a single press-and-release through XTEST must invoke the callback once"
    );

    // 3. Releasing the registration ungrabs every variant so another connection can take it.
    let close_result = resolve_async(reg.close(), cx, Duration::from_secs(5));
    assert_eq!(close_result, Ok(()));

    for variant in lock_variants(base_mask, num_lock) {
        peer.try_grab(f9, variant).unwrap_or_else(|err| {
            panic!(
                "another X11 connection must be able to grab released variant 0x{variant:04x}: {err:?}"
            )
        });
        peer.ungrab(f9, variant);
    }

    // Pressing again after release must not invoke the retired callback.
    peer.press_and_release_chord(&[XK_CONTROL_L, XK_ALT_L, XK_SHIFT_L], XK_F9);
    thread::sleep(Duration::from_millis(50));
    cx.run_until_parked();
    assert_eq!(
        hits.get(),
        1,
        "press after release must never reach the callback"
    );
}

#[gpui::test]
fn x11_conflict_from_second_connection_and_partial_lock_variant_rollback(cx: &mut TestAppContext) {
    let Some(xvfb) = PrivateXvfb::start() else {
        return;
    };
    let holder = X11Peer::connect(&xvfb.display);
    let observer = X11Peer::connect(&xvfb.display);
    let ext = setup_x11_extension(cx, &xvfb.display, "quick_capture");

    let base_mask = CONTROL_MASK | MOD1_MASK | SHIFT_MASK;
    let num_lock = holder.num_lock_mask();
    let f8 = holder.keycode_for_keysym(XK_F8);
    let f10 = holder.keycode_for_keysym(XK_F10);

    // 1. Direct conflict: another connection holds the base chord.
    holder
        .try_grab(f8, base_mask)
        .expect("holder grabs ctrl-alt-shift-f8");
    let conflict = resolve_async(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "direct-conflict", "ctrl-alt-shift-f8", |_| {})
        }),
        cx,
        Duration::from_secs(5),
    );
    assert_eq!(
        conflict.expect_err("a second X11 connection already holds the chord"),
        GlobalShortcutError::Conflict,
        "chord held by a second X11 connection must report Conflict"
    );
    holder.ungrab(f8, base_mask);

    // 2. Partial-variant rollback: another connection holds ONLY the Caps Lock variant
    //    (base_mask | LOCK_MASK), leaving base_mask and Num Lock variants free.
    //    YARD must fail with Conflict AND roll back every other variant it grabbed.
    let blocked_variant = base_mask | LOCK_MASK;
    holder
        .try_grab(f10, blocked_variant)
        .expect("holder grabs only the Caps Lock variant of ctrl-alt-shift-f10");

    let partial_conflict = resolve_async(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "partial-conflict", "ctrl-alt-shift-f10", |_| {})
        }),
        cx,
        Duration::from_secs(5),
    );
    assert_eq!(
        partial_conflict.expect_err("the Caps Lock variant is already held"),
        GlobalShortcutError::Conflict,
        "conflict on a Caps Lock variant must fail the registration with Conflict"
    );

    // Every unblocked variant MUST be free for a third connection, proving full rollback.
    for variant in lock_variants(base_mask, num_lock) {
        if variant == blocked_variant {
            observer.assert_grab_conflicts(f10, variant, "holder still owns blocked variant");
        } else {
            observer.try_grab(f10, variant).unwrap_or_else(|err| {
                panic!(
                    "variant 0x{variant:04x} leaked after partial lock-variant failure (missing rollback): {err:?}"
                )
            });
            observer.ungrab(f10, variant);
        }
    }

    // Once holder releases the blocked variant, YARD can claim the chord cleanly.
    holder.ungrab(f10, blocked_variant);
    let recovered = resolve_async(
        cx.update(|cx| ext.register_global_shortcut(cx, "recovered", "ctrl-alt-shift-f10", |_| {})),
        cx,
        Duration::from_secs(5),
    )
    .expect("registration must succeed once conflicting client releases its variant");
    drop(recovered);
    cx.run_until_parked();
}

#[gpui::test]
fn x11_lost_connection_turns_later_requests_unavailable(cx: &mut TestAppContext) {
    let Some(mut xvfb) = PrivateXvfb::start() else {
        return;
    };
    let ext = setup_x11_extension(cx, &xvfb.display, "quick_capture");

    let active = resolve_async(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "before-loss", "ctrl-alt-shift-f8", |_| {})
        }),
        cx,
        Duration::from_secs(5),
    )
    .expect("initial registration must succeed before Xvfb exits");

    // Kill the private Xvfb server to drop the X11 connection.
    xvfb.kill();

    let after_loss = resolve_async(
        cx.update(|cx| ext.register_global_shortcut(cx, "after-loss", "ctrl-alt-shift-f9", |_| {})),
        cx,
        Duration::from_secs(5),
    );
    assert_eq!(
        after_loss.expect_err("the X11 server has disconnected"),
        GlobalShortcutError::Unavailable(GlobalShortcutUnavailable::NoService),
        "lost X11 connection must turn later registration requests into Unavailable(NoService)"
    );

    // Dropping the prior registration after connection loss must finish cleanly without panic.
    drop(active);
    cx.run_until_parked();
}

#[gpui::test]
fn x11_registers_and_delivers_letters_and_digits(cx: &mut TestAppContext) {
    let Some(xvfb) = PrivateXvfb::start() else {
        return;
    };
    let peer = X11Peer::connect(&xvfb.display);
    let ext = setup_x11_extension(cx, &xvfb.display, "quick_capture");
    let base_mask = CONTROL_MASK | MOD1_MASK;

    // Every ASCII letter a..=z and digit 0..=9 must resolve to its US physical keycode and grab.
    for key_byte in (b'a'..=b'z').chain(b'0'..=b'9') {
        let ch = key_byte as char;
        let chord = format!("ctrl-alt-{ch}");
        let keysym = u32::from(key_byte);
        let keycode = peer.keycode_for_keysym(keysym);

        let reg = resolve_async(
            cx.update(|cx| ext.register_global_shortcut(cx, &format!("key-{ch}"), &chord, |_| {})),
            cx,
            Duration::from_secs(5),
        )
        .unwrap_or_else(|err| panic!("X11 registration for {chord:?} failed: {err:?}"));

        peer.assert_grab_conflicts(keycode, base_mask, &chord);
        assert_eq!(
            resolve_async(reg.close(), cx, Duration::from_secs(5)),
            Ok(())
        );
    }

    // Representative letters (including layout-sensitive US positions) and digits deliver via XTEST.
    for (ch, keysym) in [
        ('a', u32::from(b'a')),
        ('q', u32::from(b'q')),
        ('k', u32::from(b'k')),
        ('z', u32::from(b'z')),
        ('0', u32::from(b'0')),
        ('5', u32::from(b'5')),
        ('9', u32::from(b'9')),
    ] {
        let chord = format!("ctrl-alt-{ch}");
        let hits = Rc::new(Cell::new(0usize));
        let hits_cb = hits.clone();
        let reg = resolve_async(
            cx.update(|cx| {
                ext.register_global_shortcut(cx, &format!("deliver-{ch}"), &chord, move |_| {
                    hits_cb.set(hits_cb.get() + 1);
                })
            }),
            cx,
            Duration::from_secs(5),
        )
        .unwrap_or_else(|err| panic!("X11 registration for {chord:?} failed: {err:?}"));

        peer.press_and_release_chord(&[XK_CONTROL_L, XK_ALT_L], keysym);
        assert!(
            wait_until(cx, Duration::from_secs(3), || hits.get() >= 1),
            "XTEST press for {chord:?} must deliver to the callback"
        );
        thread::sleep(Duration::from_millis(40));
        cx.run_until_parked();
        assert_eq!(
            hits.get(),
            1,
            "single XTEST press-and-release for {chord:?} must invoke callback once"
        );
        assert_eq!(
            resolve_async(reg.close(), cx, Duration::from_secs(5)),
            Ok(())
        );
    }
}

#[gpui::test]
fn x11_held_key_does_not_repeat_on_consecutive_key_press_events(cx: &mut TestAppContext) {
    let Some(xvfb) = PrivateXvfb::start() else {
        return;
    };
    let peer = X11Peer::connect(&xvfb.display);
    let ext = setup_x11_extension(cx, &xvfb.display, "quick_capture");

    let hits = Rc::new(Cell::new(0usize));
    let hits_cb = hits.clone();
    let _reg = resolve_async(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "no-repeat", "ctrl-alt-shift-f8", move |_| {
                hits_cb.set(hits_cb.get() + 1);
            })
        }),
        cx,
        Duration::from_secs(5),
    )
    .expect("register ctrl-alt-shift-f8");

    // Hold Ctrl+Alt+Shift+F8 and send consecutive KeyPress events before KeyRelease.
    peer.press_key(XK_CONTROL_L);
    peer.press_key(XK_ALT_L);
    peer.press_key(XK_SHIFT_L);
    peer.press_key(XK_F8);
    assert!(
        wait_until(cx, Duration::from_secs(3), || hits.get() >= 1),
        "initial KeyPress must fire callback"
    );
    peer.press_key(XK_F8);
    peer.press_key(XK_F8);
    thread::sleep(Duration::from_millis(60));
    cx.run_until_parked();
    assert_eq!(
        hits.get(),
        1,
        "repeated KeyPress events while the key is held before KeyRelease must not repeat"
    );
    peer.release_key(XK_F8);
    peer.release_key(XK_SHIFT_L);
    peer.release_key(XK_ALT_L);
    peer.release_key(XK_CONTROL_L);

    // After releasing the key, a fresh press must deliver again.
    peer.press_and_release_chord(&[XK_CONTROL_L, XK_ALT_L, XK_SHIFT_L], XK_F8);
    assert!(
        wait_until(cx, Duration::from_secs(3), || hits.get() >= 2),
        "fresh press after release must deliver a second callback"
    );
    assert_eq!(hits.get(), 2);
}

#[gpui::test]
fn x11_two_shortcuts_held_overlapping_both_deliver(cx: &mut TestAppContext) {
    let Some(xvfb) = PrivateXvfb::start() else {
        return;
    };
    let peer = X11Peer::connect(&xvfb.display);
    let ext = setup_x11_extension(cx, &xvfb.display, "quick_capture");

    let hits_f8 = Rc::new(Cell::new(0usize));
    let hits_f8_cb = hits_f8.clone();
    let _reg_f8 = resolve_async(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "first", "ctrl-alt-shift-f8", move |_| {
                hits_f8_cb.set(hits_f8_cb.get() + 1);
            })
        }),
        cx,
        Duration::from_secs(5),
    )
    .expect("register ctrl-alt-shift-f8");

    let hits_f9 = Rc::new(Cell::new(0usize));
    let hits_f9_cb = hits_f9.clone();
    let _reg_f9 = resolve_async(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "second", "ctrl-alt-shift-f9", move |_| {
                hits_f9_cb.set(hits_f9_cb.get() + 1);
            })
        }),
        cx,
        Duration::from_secs(5),
    )
    .expect("register ctrl-alt-shift-f9");

    // Hold F8 down, press F9 while F8 is still held, then release both.
    peer.press_key(XK_CONTROL_L);
    peer.press_key(XK_ALT_L);
    peer.press_key(XK_SHIFT_L);
    peer.press_key(XK_F8);
    assert!(
        wait_until(cx, Duration::from_secs(3), || hits_f8.get() >= 1),
        "first held shortcut must fire"
    );

    peer.press_key(XK_F9);
    assert!(
        wait_until(cx, Duration::from_secs(3), || hits_f9.get() >= 1),
        "second shortcut pressed while first is still held must also deliver"
    );

    peer.release_key(XK_F9);
    peer.release_key(XK_F8);
    peer.release_key(XK_SHIFT_L);
    peer.release_key(XK_ALT_L);
    peer.release_key(XK_CONTROL_L);

    thread::sleep(Duration::from_millis(50));
    cx.run_until_parked();
    assert_eq!(hits_f8.get(), 1);
    assert_eq!(hits_f9.get(), 1);
}

#[gpui::test]
fn x11_missed_key_release_does_not_block_later_shortcut_press(cx: &mut TestAppContext) {
    let Some(xvfb) = PrivateXvfb::start() else {
        return;
    };
    let peer = X11Peer::connect(&xvfb.display);
    let ext = setup_x11_extension(cx, &xvfb.display, "quick_capture");

    let hits_f8 = Rc::new(Cell::new(0usize));
    let hits_f8_cb = hits_f8.clone();
    let _reg_f8 = resolve_async(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "missed-release", "ctrl-alt-shift-f8", move |_| {
                hits_f8_cb.set(hits_f8_cb.get() + 1);
            })
        }),
        cx,
        Duration::from_secs(5),
    )
    .expect("register ctrl-alt-shift-f8");

    let hits_f9 = Rc::new(Cell::new(0usize));
    let hits_f9_cb = hits_f9.clone();
    let _reg_f9 = resolve_async(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "later-chord", "ctrl-alt-shift-f9", move |_| {
                hits_f9_cb.set(hits_f9_cb.get() + 1);
            })
        }),
        cx,
        Duration::from_secs(5),
    )
    .expect("register ctrl-alt-shift-f9");

    // Press F8 without sending its KeyRelease, then release modifiers and press F9.
    peer.press_key(XK_CONTROL_L);
    peer.press_key(XK_ALT_L);
    peer.press_key(XK_SHIFT_L);
    peer.press_key(XK_F8);
    assert!(
        wait_until(cx, Duration::from_secs(3), || hits_f8.get() >= 1),
        "initial F8 press must deliver"
    );
    peer.release_key(XK_SHIFT_L);
    peer.release_key(XK_ALT_L);
    peer.release_key(XK_CONTROL_L);

    peer.press_and_release_chord(&[XK_CONTROL_L, XK_ALT_L, XK_SHIFT_L], XK_F9);
    assert!(
        wait_until(cx, Duration::from_secs(3), || hits_f9.get() >= 1),
        "a missed KeyRelease on one shortcut must never block pressing another shortcut"
    );

    peer.press_and_release_chord(&[XK_CONTROL_L, XK_ALT_L, XK_SHIFT_L], XK_F9);
    assert!(
        wait_until(cx, Duration::from_secs(3), || hits_f9.get() >= 2),
        "subsequent presses of another shortcut must continue delivering"
    );

    peer.release_key(XK_F8);
    assert_eq!(hits_f8.get(), 1);
    assert_eq!(hits_f9.get(), 2);
}

#[gpui::test]
fn x11_delivers_presses_with_caps_lock_and_num_lock_active(cx: &mut TestAppContext) {
    let Some(xvfb) = PrivateXvfb::start() else {
        return;
    };
    let peer = X11Peer::connect(&xvfb.display);
    let num_lock = peer.num_lock_mask();
    assert_ne!(
        num_lock, 0,
        "private Xvfb keymap must expose a non-zero Num Lock modifier mask"
    );
    let ext = setup_x11_extension(cx, &xvfb.display, "quick_capture");

    let hits = Rc::new(Cell::new(0usize));
    let hits_cb = hits.clone();
    let _reg = resolve_async(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "locks", "ctrl-alt-shift-f9", move |_| {
                hits_cb.set(hits_cb.get() + 1);
            })
        }),
        cx,
        Duration::from_secs(5),
    )
    .expect("register ctrl-alt-shift-f9");

    // 1. Caps Lock ON.
    peer.tap_key(XK_CAPS_LOCK);
    peer.press_and_release_chord(&[XK_CONTROL_L, XK_ALT_L, XK_SHIFT_L], XK_F9);
    let caps_ok = wait_until(cx, Duration::from_secs(3), || hits.get() >= 1);
    peer.tap_key(XK_CAPS_LOCK);
    assert!(caps_ok, "shortcut must deliver with Caps Lock active");

    // 2. Num Lock ON.
    peer.tap_key(XK_NUM_LOCK);
    peer.press_and_release_chord(&[XK_CONTROL_L, XK_ALT_L, XK_SHIFT_L], XK_F9);
    let num_ok = wait_until(cx, Duration::from_secs(3), || hits.get() >= 2);
    peer.tap_key(XK_NUM_LOCK);
    assert!(num_ok, "shortcut must deliver with Num Lock active");

    // 3. Both Caps Lock and Num Lock ON.
    peer.tap_key(XK_CAPS_LOCK);
    peer.tap_key(XK_NUM_LOCK);
    peer.press_and_release_chord(&[XK_CONTROL_L, XK_ALT_L, XK_SHIFT_L], XK_F9);
    let both_ok = wait_until(cx, Duration::from_secs(3), || hits.get() >= 3);
    peer.tap_key(XK_NUM_LOCK);
    peer.tap_key(XK_CAPS_LOCK);
    assert!(
        both_ok,
        "shortcut must deliver with both Caps Lock and Num Lock active"
    );
    assert_eq!(hits.get(), 3);
}

#[gpui::test]
fn x11_rollback_when_last_lock_variant_fails(cx: &mut TestAppContext) {
    let Some(xvfb) = PrivateXvfb::start() else {
        return;
    };
    let holder = X11Peer::connect(&xvfb.display);
    let observer = X11Peer::connect(&xvfb.display);
    let num_lock = holder.num_lock_mask();
    assert_ne!(
        num_lock, 0,
        "private Xvfb keymap must expose a non-zero Num Lock modifier mask"
    );
    let ext = setup_x11_extension(cx, &xvfb.display, "quick_capture");

    let base_mask = CONTROL_MASK | MOD1_MASK | SHIFT_MASK;
    let variants = lock_variants(base_mask, num_lock);
    assert_eq!(
        variants.len(),
        4,
        "expected 4 lock variants (none, Caps, Num, Caps+Num)"
    );
    let last_variant = *variants.last().unwrap();
    let f10 = holder.keycode_for_keysym(XK_F10);

    // Block ONLY the very last variant (base | Caps Lock | Num Lock).
    holder
        .try_grab(f10, last_variant)
        .expect("holder grabs only the last lock variant");

    let result = resolve_async(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "last-variant", "ctrl-alt-shift-f10", |_| {})
        }),
        cx,
        Duration::from_secs(5),
    );
    assert_eq!(
        result.expect_err("conflict on the last lock variant must fail registration"),
        GlobalShortcutError::Conflict
    );

    // All three earlier variants must have been rolled back cleanly.
    for &variant in &variants[..3] {
        observer.try_grab(f10, variant).unwrap_or_else(|err| {
            panic!(
                "earlier lock variant 0x{variant:04x} leaked when the last variant failed: {err:?}"
            )
        });
        observer.ungrab(f10, variant);
    }
    observer.assert_grab_conflicts(f10, last_variant, "holder still owns last lock variant");
    holder.ungrab(f10, last_variant);
}

#[gpui::test]
fn x11_non_default_modifier_map_maps_alt_to_server_mod3_mask(cx: &mut TestAppContext) {
    let Some(xvfb) = PrivateXvfb::start() else {
        return;
    };
    let peer = X11Peer::connect(&xvfb.display);
    // Remap Alt from Mod1 to Mod3 BEFORE starting the YARD X11 backend.
    peer.remap_alt_from_mod1_to_mod3();

    let ext = setup_x11_extension(cx, &xvfb.display, "quick_capture");
    let num_lock = peer.num_lock_mask();
    let f9 = peer.keycode_for_keysym(XK_F9);

    let hits = Rc::new(Cell::new(0usize));
    let hits_cb = hits.clone();
    let reg = resolve_async(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "alt-mod3", "ctrl-alt-shift-f9", move |_| {
                hits_cb.set(hits_cb.get() + 1);
            })
        }),
        cx,
        Duration::from_secs(5),
    )
    .expect("register ctrl-alt-shift-f9 with Alt mapped to Mod3");

    // Server's Mod3 variants must be grabbed; default Mod1 must NOT be grabbed.
    for variant in lock_variants(CONTROL_MASK | MOD3_MASK | SHIFT_MASK, num_lock) {
        peer.assert_grab_conflicts(
            f9,
            variant,
            "ctrl-alt-shift-f9 must grab server's Mod3 mask",
        );
    }
    peer.try_grab(f9, CONTROL_MASK | MOD1_MASK | SHIFT_MASK)
        .expect("YARD must not assume Mod1 for Alt when server maps Alt to Mod3");
    peer.ungrab(f9, CONTROL_MASK | MOD1_MASK | SHIFT_MASK);

    // Pressing Ctrl + Alt_L + Shift_L + F9 via XTEST activates the shortcut through Mod3.
    peer.press_and_release_chord(&[XK_CONTROL_L, XK_ALT_L, XK_SHIFT_L], XK_F9);
    assert!(
        wait_until(cx, Duration::from_secs(3), || hits.get() >= 1),
        "XTEST press with Alt on Mod3 must deliver to callback"
    );
    assert_eq!(hits.get(), 1);
    assert_eq!(
        resolve_async(reg.close(), cx, Duration::from_secs(5)),
        Ok(())
    );
}

#[gpui::test]
fn x11_release_while_key_is_held_ends_active_keyboard_grab(cx: &mut TestAppContext) {
    let Some(xvfb) = PrivateXvfb::start() else {
        return;
    };
    let peer = X11Peer::connect(&xvfb.display);
    let client = X11Peer::connect(&xvfb.display);
    let _focused_window = client.create_focused_key_window();
    let ext = setup_x11_extension(cx, &xvfb.display, "quick_capture");

    let hits = Rc::new(Cell::new(0usize));
    let hits_cb = hits.clone();
    let reg = resolve_async(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "release-while-held", "ctrl-alt-shift-f9", move |_| {
                hits_cb.set(hits_cb.get() + 1);
            })
        }),
        cx,
        Duration::from_secs(5),
    )
    .expect("register ctrl-alt-shift-f9");

    // Hold Ctrl+Alt+Shift+F9 down without releasing F9.
    peer.press_key(XK_CONTROL_L);
    peer.press_key(XK_ALT_L);
    peer.press_key(XK_SHIFT_L);
    peer.press_key(XK_F9);
    assert!(
        wait_until(cx, Duration::from_secs(3), || hits.get() >= 1),
        "shortcut must fire while F9 is held"
    );

    // Close the registration while F9 is STILL physically held.
    assert_eq!(
        resolve_async(reg.close(), cx, Duration::from_secs(5)),
        Ok(())
    );

    // While F9 is still held, the active keyboard grab must already be gone:
    // 1. A second client can grab the keyboard immediately.
    assert_eq!(
        client.try_grab_keyboard(),
        GrabStatus::SUCCESS,
        "closing a held X11 shortcut must end the active keyboard grab so another client can grab the keyboard"
    );
    client.ungrab_keyboard();

    // 2. Unrelated keystrokes reach the focused second client while F9 is still held.
    peer.release_key(XK_SHIFT_L);
    peer.release_key(XK_ALT_L);
    peer.release_key(XK_CONTROL_L);
    let key_a = u32::from(b'a');
    let keycode_a = client.keycode_for_keysym(key_a);
    peer.tap_key(key_a);
    assert!(
        client.wait_for_key_press(keycode_a, Duration::from_secs(2)),
        "focused second client must receive unrelated keystrokes while released trigger key is still held"
    );

    peer.release_key(XK_F9);
}

#[gpui::test]
fn x11_connection_loss_retires_active_entries_and_same_chord_returns_unavailable(
    cx: &mut TestAppContext,
) {
    let Some(mut xvfb) = PrivateXvfb::start() else {
        return;
    };
    let ext = setup_x11_extension(cx, &xvfb.display, "quick_capture");

    let active = resolve_async(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "before-loss", "ctrl-alt-shift-f8", |_| {})
        }),
        cx,
        Duration::from_secs(5),
    )
    .expect("initial registration must succeed before Xvfb exits");

    // Drop the X11 server connection and allow the worker disconnect notification to propagate.
    xvfb.kill();
    thread::sleep(Duration::from_millis(80));
    cx.run_until_parked();

    // Requesting a DIFFERENT id on the EXACT SAME chord that was active must return
    // Unavailable(NoService), NEVER AlreadyRegistered against a dead entry.
    let same_chord = resolve_async(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "after-loss-same-chord", "ctrl-alt-shift-f8", |_| {})
        }),
        cx,
        Duration::from_secs(5),
    );
    assert_eq!(
        same_chord.expect_err("lost X11 connection must retire active entries"),
        GlobalShortcutError::Unavailable(GlobalShortcutUnavailable::NoService),
        "new request for a chord that was active at connection loss must be Unavailable(NoService), not AlreadyRegistered"
    );

    // Reusing the prior id after connection loss must also return Unavailable(NoService),
    // never DuplicateId against a dead entry.
    let same_id = resolve_async(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "before-loss", "ctrl-alt-shift-f9", |_| {})
        }),
        cx,
        Duration::from_secs(5),
    );
    assert_eq!(
        same_id.expect_err("lost X11 connection must retire active ids"),
        GlobalShortcutError::Unavailable(GlobalShortcutUnavailable::NoService),
        "new request reusing an id that was active at connection loss must be Unavailable(NoService), not DuplicateId"
    );

    drop(active);
    cx.run_until_parked();
}

#[gpui::test]
fn x11_cancelling_request_in_flight_leaves_no_grab_and_allows_reregister(cx: &mut TestAppContext) {
    let Some(xvfb) = PrivateXvfb::start() else {
        return;
    };
    let peer = X11Peer::connect(&xvfb.display);
    let ext = setup_x11_extension(cx, &xvfb.display, "quick_capture");
    let num_lock = peer.num_lock_mask();
    let base_mask = CONTROL_MASK | MOD1_MASK | SHIFT_MASK;
    let f9 = peer.keycode_for_keysym(XK_F9);

    let cancelled_hits = Rc::new(Cell::new(0usize));
    let cancelled_hits_cb = cancelled_hits.clone();
    let in_flight = cx.update(|cx| {
        ext.register_global_shortcut(cx, "in-flight", "ctrl-alt-shift-f9", move |_| {
            cancelled_hits_cb.set(cancelled_hits_cb.get() + 1);
        })
    });
    // Drop the request immediately while the X11 worker is handling it in flight.
    drop(in_flight);

    // Await a sentinel registration on the same FIFO worker to ensure the cancelled
    // request and any resulting ungrab have completely settled.
    let sentinel = resolve_async(
        cx.update(|cx| ext.register_global_shortcut(cx, "sentinel", "ctrl-alt-shift-f10", |_| {})),
        cx,
        Duration::from_secs(5),
    )
    .expect("sentinel registration must succeed");
    assert_eq!(
        resolve_async(sentinel.close(), cx, Duration::from_secs(5)),
        Ok(())
    );

    for variant in lock_variants(base_mask, num_lock) {
        peer.try_grab(f9, variant).unwrap_or_else(|err| {
            panic!("cancelled in-flight request leaked grab on variant 0x{variant:04x}: {err:?}")
        });
        peer.ungrab(f9, variant);
    }

    peer.press_and_release_chord(&[XK_CONTROL_L, XK_ALT_L, XK_SHIFT_L], XK_F9);
    thread::sleep(Duration::from_millis(50));
    cx.run_until_parked();
    assert_eq!(
        cancelled_hits.get(),
        0,
        "cancelled in-flight callback must never fire"
    );

    // Re-registering the same id and chord must succeed and deliver cleanly.
    let fresh_hits = Rc::new(Cell::new(0usize));
    let fresh_hits_cb = fresh_hits.clone();
    let fresh = resolve_async(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "in-flight", "ctrl-alt-shift-f9", move |_| {
                fresh_hits_cb.set(fresh_hits_cb.get() + 1);
            })
        }),
        cx,
        Duration::from_secs(5),
    )
    .expect("re-registering cancelled chord must succeed");

    peer.press_and_release_chord(&[XK_CONTROL_L, XK_ALT_L, XK_SHIFT_L], XK_F9);
    assert!(
        wait_until(cx, Duration::from_secs(3), || fresh_hits.get() >= 1),
        "fresh registration after in-flight cancel must deliver"
    );
    assert_eq!(cancelled_hits.get(), 0);
    assert_eq!(fresh_hits.get(), 1);
    assert_eq!(
        resolve_async(fresh.close(), cx, Duration::from_secs(5)),
        Ok(())
    );
}

#[gpui::test]
fn x11_quit_ungrabs_and_stops_worker_within_bounded_time(cx: &mut TestAppContext) {
    let mut retries = retry_time::RetryBudget::standard();
    loop {
        let Some(xvfb) = PrivateXvfb::start() else {
            return;
        };
        let peer = X11Peer::connect(&xvfb.display);
        let mut app = cx.new_app();
        let (backend, ext) =
            setup_x11_backend_and_extension(&mut app, &xvfb.display, "quick_capture");
        let num_lock = peer.num_lock_mask();
        let base_mask = CONTROL_MASK | MOD1_MASK | SHIFT_MASK;
        let f8 = peer.keycode_for_keysym(XK_F8);
        let f9 = peer.keycode_for_keysym(XK_F9);

        let _reg_f8 = resolve_async(
            app.update(|cx| {
                ext.register_global_shortcut(cx, "quit-f8", "ctrl-alt-shift-f8", |_| {})
            }),
            &mut app,
            Duration::from_secs(5),
        )
        .expect("register ctrl-alt-shift-f8");
        let _reg_f9 = resolve_async(
            app.update(|cx| {
                ext.register_global_shortcut(cx, "quit-f9", "ctrl-alt-shift-f9", |_| {})
            }),
            &mut app,
            Duration::from_secs(5),
        )
        .expect("register ctrl-alt-shift-f9");

        assert!(
            backend.x11_worker_running(),
            "X11 worker must be running while registrations are active"
        );
        peer.assert_grab_conflicts(f8, base_mask, "f8 grabbed before quit");
        peer.assert_grab_conflicts(f9, base_mask, "f9 grabbed before quit");

        let started = Instant::now();
        app.quit();
        app.run_until_parked();
        let elapsed = started.elapsed();

        assert!(
            wait_until(&mut app, Duration::from_secs(30), || {
                !backend.x11_worker_running()
            }),
            "X11 worker thread must stop promptly on quit"
        );

        for (label, keycode) in [("f8", f8), ("f9", f9)] {
            for variant in lock_variants(base_mask, num_lock) {
                peer.try_grab(keycode, variant).unwrap_or_else(|err| {
                    panic!(
                        "quit must ungrab {label} variant 0x{variant:04x} so another client can claim it: {err:?}"
                    )
                });
                peer.ungrab(keycode, variant);
            }
        }

        if elapsed < Duration::from_secs(2) {
            return;
        }
        retries.fail_or_retry(format_args!(
            "quit with active X11 shortcuts must finish within a bounded time, took {elapsed:?}"
        ));
    }
}

#[gpui::test]
fn x11_idle_worker_does_not_wake_on_timer(cx: &mut TestAppContext) {
    let Some(xvfb) = PrivateXvfb::start() else {
        return;
    };
    let peer = X11Peer::connect(&xvfb.display);
    let (backend, ext) = setup_x11_backend_and_extension(cx, &xvfb.display, "quick_capture");

    let hits = Rc::new(Cell::new(0usize));
    let hits_cb = hits.clone();
    let _reg = resolve_async(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "idle-check", "ctrl-alt-shift-f9", move |_| {
                hits_cb.set(hits_cb.get() + 1);
            })
        }),
        cx,
        Duration::from_secs(5),
    )
    .expect("register ctrl-alt-shift-f9");

    // Let registration settle, then measure wakeups across one quiet second.
    thread::sleep(Duration::from_millis(50));
    cx.run_until_parked();
    let wakeups_before = backend.x11_worker_wakeups();
    thread::sleep(Duration::from_secs(1));
    let wakeups_after = backend.x11_worker_wakeups();
    assert_eq!(
        wakeups_after,
        wakeups_before,
        "idle X11 worker must block on the connection/wake signal without timer wakeups (woke {} times in 1s)",
        wakeups_after - wakeups_before
    );

    // A real press must wake the worker and increment the wakeup counter.
    peer.press_and_release_chord(&[XK_CONTROL_L, XK_ALT_L, XK_SHIFT_L], XK_F9);
    assert!(
        wait_until(cx, Duration::from_secs(3), || hits.get() >= 1),
        "shortcut must still deliver after idle wait"
    );
    assert!(
        backend.x11_worker_wakeups() > wakeups_after,
        "wakeup seam must observe real wakeups when X11 events arrive"
    );

    cx.quit();
    cx.run_until_parked();
}

// Additional required hidden seam: GlobalShortcutBackend::x11_next_native_id() -> u64.
// It must read (without advancing) the connected System ID counter, so these
// refusals cannot silently consume IDs before the worker rejects the chord.
#[gpui::test]
fn x11_switch_vt_refusal_precedes_grabs_and_native_id_allocation(cx: &mut TestAppContext) {
    let Some(xvfb) = PrivateXvfb::start() else {
        return;
    };
    let peer = X11Peer::connect(&xvfb.display);
    let (backend, ext) = setup_x11_backend_and_extension(cx, &xvfb.display, "switch_vt");
    let next_id = backend.x11_next_native_id();
    for (raw, keysym, expected) in [
        ("ctrl-alt-f1", 0xffbe, GlobalShortcutError::Conflict),
        ("ctrl-alt-f9", XK_F9, GlobalShortcutError::Conflict),
        ("ctrl-alt-f12", 0xffc9, GlobalShortcutError::InvalidChord),
    ] {
        let result = resolve_async(
            cx.update(|cx| ext.register_global_shortcut(cx, "vt", raw, |_| {})),
            cx,
            Duration::from_secs(5),
        );
        assert_eq!(
            result.expect_err("X server switch-VT key must be refused"),
            expected,
            "{raw}"
        );
        assert_eq!(
            backend.x11_next_native_id(),
            next_id,
            "{raw} must use no native id"
        );
        let keycode = peer.keycode_for_keysym(keysym);
        for mask in lock_variants(CONTROL_MASK | MOD1_MASK, peer.num_lock_mask()) {
            peer.try_grab(keycode, mask)
                .expect("refused VT chord must leave no server grab");
            peer.ungrab(keycode, mask);
        }
    }
    for raw in ["ctrl-alt-shift-f9", "ctrl-f9", "alt-f9"] {
        let registration = resolve_async(
            cx.update(|cx| ext.register_global_shortcut(cx, "allowed", raw, |_| {})),
            cx,
            Duration::from_secs(5),
        )
        .expect("non-VT chord must still register");
        assert_eq!(
            resolve_async(registration.close(), cx, Duration::from_secs(5)),
            Ok(())
        );
    }
}
