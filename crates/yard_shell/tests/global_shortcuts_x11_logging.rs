#![cfg(target_os = "linux")]

//! All-threads X11 logging regression tests for `yard_shell/global_shortcuts` (#77 part B).
//!
//! Alone in its own integration test binary so it can install a process-wide
//! `tracing::Subscriber` that observes spans and events across BOTH the GPUI UI thread
//! and the X11 worker thread (`yard-global-shortcuts-x11`).
//!
//! Spawns an isolated private `Xvfb` server and skips cleanly when `Xvfb` is not installed.

use futures::FutureExt as _;
use gpui::TestAppContext;
use std::{
    collections::{BTreeMap, HashMap},
    fmt,
    io::{self, BufRead as _, BufReader},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    thread::{self, ThreadId},
    time::{Duration, Instant},
};
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use x11rb::{
    connection::Connection as _,
    errors::ReplyError,
    protocol::xproto::{ConnectionExt as _, GrabMode, ModMask},
    rust_connection::RustConnection,
};
use yard_shell::{
    Extension, GlobalShortcutBackend, GlobalShortcutError, set_global_shortcuts_backend,
};

const X11_BAD_ACCESS: u8 = 10;
const XK_F8: u32 = 0xffc5;
const XK_F10: u32 = 0xffc7;
const SHIFT_MASK: u16 = 1 << 0;
const LOCK_MASK: u16 = 1 << 1;
const CONTROL_MASK: u16 = 1 << 2;
const MOD1_MASK: u16 = 1 << 3;

static SERIAL: Mutex<()> = Mutex::new(());
static INSTALL_SUBSCRIBER: OnceLock<()> = OnceLock::new();
static NEXT_SPAN_ID: AtomicU64 = AtomicU64::new(1);
static CAPTURE: Mutex<Option<Arc<Mutex<CapturedTrace>>>> = Mutex::new(None);
type SpanHook = Box<dyn FnMut(&SpanRecord, ThreadId) + Send>;
static ON_ENTER_HOOK: Mutex<Option<SpanHook>> = Mutex::new(None);
static ON_EXIT_HOOK: Mutex<Option<SpanHook>> = Mutex::new(None);

#[derive(Clone, Debug)]
struct SpanRecord {
    id: u64,
    name: String,
    level: Level,
    fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
struct EventRecord {
    span: Option<u64>,
    level: Level,
    message: String,
    fields: BTreeMap<String, String>,
}

#[derive(Default)]
struct CapturedTrace {
    spans: BTreeMap<u64, SpanRecord>,
    events: Vec<EventRecord>,
    stacks: HashMap<ThreadId, Vec<u64>>,
}

#[derive(Default)]
struct FieldCollector(BTreeMap<String, String>);

impl Visit for FieldCollector {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.0.insert(
            field.name().to_owned(),
            format!("{value:?}").trim_matches('"').to_owned(),
        );
    }
}

struct AllThreadsSubscriber;

impl Subscriber for AllThreadsSubscriber {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::always()
    }

    fn enabled(&self, _: &Metadata<'_>) -> bool {
        CAPTURE.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    fn new_span(&self, attributes: &Attributes<'_>) -> Id {
        let id = NEXT_SPAN_ID.fetch_add(1, Ordering::Relaxed);
        let active = CAPTURE.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(trace) = active {
            let mut fields = FieldCollector::default();
            attributes.record(&mut fields);
            let record = SpanRecord {
                id,
                name: attributes.metadata().name().to_owned(),
                level: *attributes.metadata().level(),
                fields: fields.0,
            };
            trace
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .spans
                .insert(id, record);
        }
        Id::from_u64(id)
    }

    fn record(&self, span: &Id, values: &Record<'_>) {
        let active = CAPTURE.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(trace) = active {
            let mut fields = FieldCollector::default();
            values.record(&mut fields);
            let mut guard = trace.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(record) = guard.spans.get_mut(&span.into_u64()) {
                record.fields.extend(fields.0);
            }
        }
    }

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let active = CAPTURE.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(trace) = active {
            let mut fields = FieldCollector::default();
            event.record(&mut fields);
            let message = fields.0.remove("message").unwrap_or_default();
            let tid = thread::current().id();
            let mut guard = trace.lock().unwrap_or_else(|e| e.into_inner());
            let span = event.parent().map(Id::into_u64).or_else(|| {
                event
                    .is_contextual()
                    .then(|| {
                        guard
                            .stacks
                            .get(&tid)
                            .and_then(|stack| stack.last().copied())
                    })
                    .flatten()
            });
            guard.events.push(EventRecord {
                span,
                level: *event.metadata().level(),
                message,
                fields: fields.0,
            });
        }
    }

    fn enter(&self, span: &Id) {
        let tid = thread::current().id();
        let active = CAPTURE.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let record = active.and_then(|trace| {
            let mut guard = trace.lock().unwrap_or_else(|e| e.into_inner());
            guard.stacks.entry(tid).or_default().push(span.into_u64());
            guard.spans.get(&span.into_u64()).cloned()
        });
        if let Some(record) = record
            && let Some(hook) = ON_ENTER_HOOK
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_mut()
        {
            hook(&record, tid);
        }
    }

    fn exit(&self, span: &Id) {
        let tid = thread::current().id();
        let active = CAPTURE.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let record = active.and_then(|trace| {
            let mut guard = trace.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(stack) = guard.stacks.get_mut(&tid)
                && let Some(pos) = stack.iter().rposition(|&id| id == span.into_u64())
            {
                stack.remove(pos);
            }
            guard.spans.get(&span.into_u64()).cloned()
        });
        if let Some(record) = record
            && let Some(hook) = ON_EXIT_HOOK
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_mut()
        {
            hook(&record, tid);
        }
    }
}

fn with_all_threads_capture<R>(
    on_enter: Option<SpanHook>,
    on_exit: Option<SpanHook>,
    f: impl FnOnce(&Arc<Mutex<CapturedTrace>>) -> R,
) -> R {
    INSTALL_SUBSCRIBER.get_or_init(|| {
        tracing::subscriber::set_global_default(AllThreadsSubscriber)
            .expect("install all-threads tracing subscriber in dedicated X11 logging binary");
    });
    let trace = Arc::new(Mutex::new(CapturedTrace::default()));
    *CAPTURE.lock().unwrap_or_else(|e| e.into_inner()) = Some(trace.clone());
    *ON_ENTER_HOOK.lock().unwrap_or_else(|e| e.into_inner()) = on_enter;
    *ON_EXIT_HOOK.lock().unwrap_or_else(|e| e.into_inner()) = on_exit;

    let result = f(&trace);

    *ON_ENTER_HOOK.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *ON_EXIT_HOOK.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *CAPTURE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    result
}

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
                eprintln!("skipping Linux X11 logging test: Xvfb binary is not installed");
                return None;
            }
            Err(error) => panic!("failed to start private Xvfb: {error}"),
        };

        let stdout = child.stdout.take().expect("Xvfb -displayfd stdout pipe");
        let mut line = String::new();
        BufReader::new(stdout)
            .read_line(&mut line)
            .expect("read Xvfb display number from -displayfd");
        let display_num: u32 = line
            .trim()
            .parse()
            .expect("valid Xvfb display number on -displayfd");

        Some(Self {
            child: Some(child),
            display: format!(":{display_num}"),
        })
    }
}

impl Drop for PrivateXvfb {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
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
        let reply = self
            .conn
            .get_keyboard_mapping(min, max - min + 1)
            .expect("send GetKeyboardMapping")
            .reply()
            .expect("read GetKeyboardMapping");
        let per = usize::from(reply.keysyms_per_keycode);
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

    fn ungrab(&self, keycode: u8, mask: u16) {
        self.conn
            .ungrab_key(keycode, self.root, ModMask::from(mask))
            .expect("send UngrabKey")
            .check()
            .expect("UngrabKey check");
        self.conn.flush().expect("flush UngrabKey");
    }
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

#[gpui::test]
fn x11_worker_grabs_and_rollback_run_inside_register_group_across_threads(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let Some(xvfb) = PrivateXvfb::start() else {
        return;
    };
    cx.executor().allow_parking();

    let probe_peer = Arc::new(Mutex::new(X11Peer::connect(&xvfb.display)));
    let holder_peer = Arc::new(Mutex::new(X11Peer::connect(&xvfb.display)));
    let observer = X11Peer::connect(&xvfb.display);

    let base_mask = CONTROL_MASK | MOD1_MASK | SHIFT_MASK;
    let f8 = observer.keycode_for_keysym(XK_F8);
    let f10 = observer.keycode_for_keysym(XK_F10);
    let ui_thread = thread::current().id();

    let (ok_ext, conflict_ext) = cx.update(|cx| {
        set_global_shortcuts_backend(cx, GlobalShortcutBackend::x11_for_tests(&xvfb.display));
        (
            Extension::new(cx, "worker_ok").unwrap(),
            Extension::new(cx, "worker_conflict").unwrap(),
        )
    });

    // Track whether the worker entered global-shortcut-register BEFORE calling GrabKey:
    // - For `worker_ok`: at first worker enter, f8 must STILL be free; at worker exit, f8 is grabbed.
    // - For `worker_conflict`: at first worker enter, `holder` grabs f10's Caps Lock variant.
    //   If GrabKey ran BEFORE entering the span, holder's grab fails with BadAccess and YARD
    //   wrongly returns Ok instead of Conflict!
    let ok_free_at_worker_enter = Arc::new(Mutex::new(None::<bool>));
    let ok_grabbed_at_worker_exit = Arc::new(Mutex::new(None::<bool>));
    let conflict_holder_grabbed_at_enter = Arc::new(Mutex::new(None::<bool>));

    let probe_for_enter = probe_peer.clone();
    let holder_for_enter = holder_peer.clone();
    let ok_free_enter = ok_free_at_worker_enter.clone();
    let conflict_enter = conflict_holder_grabbed_at_enter.clone();

    let probe_for_exit = probe_peer.clone();
    let ok_grabbed_exit = ok_grabbed_at_worker_exit.clone();

    with_all_threads_capture(
        Some(Box::new(move |span, tid| {
            if span.name != "global-shortcut-register" || tid == ui_thread {
                return;
            }
            match span.fields.get("extension").map(String::as_str) {
                Some("worker_ok") => {
                    let mut slot = ok_free_enter.lock().unwrap();
                    if slot.is_none() {
                        let peer = probe_for_enter.lock().unwrap();
                        let was_free = peer.try_grab(f8, base_mask).is_ok();
                        if was_free {
                            peer.ungrab(f8, base_mask);
                        }
                        *slot = Some(was_free);
                    }
                }
                Some("worker_conflict") => {
                    let mut slot = conflict_enter.lock().unwrap();
                    if slot.is_none() {
                        let holder = holder_for_enter.lock().unwrap();
                        let claimed = holder.try_grab(f10, base_mask | LOCK_MASK).is_ok();
                        *slot = Some(claimed);
                    }
                }
                _ => {}
            }
        })),
        Some(Box::new(move |span, tid| {
            if span.name != "global-shortcut-register" || tid == ui_thread {
                return;
            }
            if span.fields.get("extension").map(String::as_str) == Some("worker_ok") {
                let peer = probe_for_exit.lock().unwrap();
                let grabbed = matches!(
                    peer.try_grab(f8, base_mask),
                    Err(ReplyError::X11Error(err)) if err.error_code == X11_BAD_ACCESS
                );
                if !grabbed {
                    let _ = peer
                        .conn
                        .ungrab_key(f8, peer.root, ModMask::from(base_mask));
                    let _ = peer.conn.flush();
                }
                *ok_grabbed_exit.lock().unwrap() = Some(grabbed);
            }
        })),
        |trace| {
            // 1. Successful X11 registration runs its grabs inside global-shortcut-register.
            let reg = resolve_async(
                cx.update(|cx| {
                    ok_ext.register_global_shortcut(cx, "ok-id", "ctrl-alt-shift-f8", |_| {})
                }),
                cx,
                Duration::from_secs(5),
            )
            .expect("worker_ok registration must succeed");

            assert_eq!(
                *ok_free_at_worker_enter.lock().unwrap(),
                Some(true),
                "X11 worker must enter global-shortcut-register BEFORE issuing GrabKey"
            );
            assert_eq!(
                *ok_grabbed_at_worker_exit.lock().unwrap(),
                Some(true),
                "X11 worker's GrabKey must have completed before exiting global-shortcut-register"
            );
            assert_eq!(
                resolve_async(reg.close(), cx, Duration::from_secs(5)),
                Ok(())
            );

            // 2. Partial-variant conflict + rollback runs inside global-shortcut-register.
            let conflict = resolve_async(
                cx.update(|cx| {
                    conflict_ext.register_global_shortcut(
                        cx,
                        "conflict-id",
                        "ctrl-alt-shift-f10",
                        |_| {},
                    )
                }),
                cx,
                Duration::from_secs(5),
            );
            assert_eq!(
                *conflict_holder_grabbed_at_enter.lock().unwrap(),
                Some(true),
                "X11 worker must enter global-shortcut-register BEFORE attempting conflicting grabs"
            );
            assert_eq!(
                conflict.expect_err("holder grabbed Caps Lock variant inside worker register span"),
                GlobalShortcutError::Conflict,
                "conflict injected upon worker entering register span must be seen by GrabKey"
            );

            // Rollback must have freed base_mask on f10.
            observer
                .try_grab(f10, base_mask)
                .expect("base variant of f10 must be rolled back after conflict");
            observer.ungrab(f10, base_mask);
            holder_peer
                .lock()
                .unwrap()
                .ungrab(f10, base_mask | LOCK_MASK);

            let guard = trace.lock().unwrap_or_else(|e| e.into_inner());
            let ok_span = guard
                .spans
                .values()
                .find(|s| {
                    s.name == "global-shortcut-register"
                        && s.fields.get("extension").map(String::as_str) == Some("worker_ok")
                })
                .expect("global-shortcut-register span for worker_ok");
            assert_eq!(ok_span.level, Level::INFO);
            assert_eq!(
                ok_span.fields.get("backend").map(String::as_str),
                Some("x11")
            );
            assert!(
                guard.events.iter().any(|ev| {
                    ev.span == Some(ok_span.id)
                        && ev.level == Level::DEBUG
                        && ev.fields.get("result").map(String::as_str) == Some("registered")
                }),
                "worker_ok register span must contain DEBUG result=registered"
            );

            let conflict_span = guard
                .spans
                .values()
                .find(|s| {
                    s.name == "global-shortcut-register"
                        && s.fields.get("extension").map(String::as_str) == Some("worker_conflict")
                })
                .expect("global-shortcut-register span for worker_conflict");
            assert!(
                guard.events.iter().any(|ev| {
                    ev.span == Some(conflict_span.id)
                        && ev.level == Level::INFO
                        && ev.fields.get("reason").map(String::as_str) == Some("conflict")
                }),
                "worker_conflict register span must contain INFO reason=conflict"
            );
            assert!(
                guard.events.iter().any(|ev| {
                    ev.span == Some(conflict_span.id)
                        && ev.level == Level::DEBUG
                        && ev.fields.get("result").map(String::as_str) == Some("conflict")
                }),
                "worker_conflict register span must contain DEBUG result=conflict"
            );

            let errors: Vec<_> = guard
                .events
                .iter()
                .filter(|ev| ev.level == Level::ERROR)
                .collect();
            assert!(errors.is_empty(), "unexpected ERROR events: {errors:#?}");
        },
    );

    cx.quit();
    cx.run_until_parked();
}

#[gpui::test]
fn x11_dropped_pending_request_without_grant_opens_no_unregister_group(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let Some(xvfb) = PrivateXvfb::start() else {
        return;
    };
    cx.executor().allow_parking();

    let holder = X11Peer::connect(&xvfb.display);
    let base_mask = CONTROL_MASK | MOD1_MASK | SHIFT_MASK;
    let f8 = holder.keycode_for_keysym(XK_F8);
    // Hold ctrl-alt-shift-f8 on a separate connection so YARD's grab is guaranteed to conflict (never granted).
    holder
        .try_grab(f8, base_mask)
        .expect("holder grabs ctrl-alt-shift-f8");

    let (cancel_ext, sentinel_ext) = cx.update(|cx| {
        set_global_shortcuts_backend(cx, GlobalShortcutBackend::x11_for_tests(&xvfb.display));
        (
            Extension::new(cx, "cancel_x11_ext").unwrap(),
            Extension::new(cx, "sentinel_x11_ext").unwrap(),
        )
    });

    with_all_threads_capture(None, None, |trace| {
        let req = cx.update(|cx| {
            cancel_ext.register_global_shortcut(cx, "canary-cancel-id", "ctrl-alt-shift-f8", |_| {})
        });
        // Drop the pending X11 request immediately before the worker replies.
        drop(req);

        // Register a sentinel shortcut on the same FIFO worker to wait until the worker
        // has finished processing cancel_x11_ext's queued command.
        let sentinel = resolve_async(
            cx.update(|cx| {
                sentinel_ext.register_global_shortcut(
                    cx,
                    "sentinel-id",
                    "ctrl-alt-shift-f10",
                    |_| {},
                )
            }),
            cx,
            Duration::from_secs(5),
        )
        .expect("sentinel X11 registration must succeed");

        let guard = trace.lock().unwrap_or_else(|e| e.into_inner());
        let spurious_unreg: Vec<_> = guard
            .spans
            .values()
            .filter(|s| {
                s.name == "global-shortcut-unregister"
                    && s.fields.get("extension").map(String::as_str) == Some("cancel_x11_ext")
            })
            .collect();
        assert!(
            spurious_unreg.is_empty(),
            "dropping an ungranted X11 request must open NO global-shortcut-unregister group, got: {spurious_unreg:#?}"
        );

        let cancel_reg_span = guard
            .spans
            .values()
            .find(|s| {
                s.name == "global-shortcut-register"
                    && s.fields.get("extension").map(String::as_str) == Some("cancel_x11_ext")
            })
            .expect("global-shortcut-register span for cancel_x11_ext");
        assert!(
            guard.events.iter().any(|ev| {
                ev.span == Some(cancel_reg_span.id)
                    && ev.level == Level::DEBUG
                    && ev.fields.get("result").map(String::as_str) == Some("cancelled")
            }),
            "dropped pending X11 request must log DEBUG result=cancelled"
        );

        let errors: Vec<_> = guard
            .events
            .iter()
            .filter(|ev| ev.level == Level::ERROR)
            .collect();
        assert!(errors.is_empty(), "unexpected ERROR events: {errors:#?}");
        drop(guard);

        assert_eq!(
            resolve_async(sentinel.close(), cx, Duration::from_secs(5)),
            Ok(())
        );
    });

    holder.ungrab(f8, base_mask);
    cx.quit();
    cx.run_until_parked();
}

#[gpui::test]
fn x11_switch_vt_refusals_log_info_conflict_and_debug_result(cx: &mut TestAppContext) {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let Some(xvfb) = PrivateXvfb::start() else {
        return;
    };
    cx.executor().allow_parking();
    let ext = cx.update(|cx| {
        set_global_shortcuts_backend(cx, GlobalShortcutBackend::x11_for_tests(&xvfb.display));
        Extension::new(cx, "switch_vt_logging").unwrap()
    });
    for (raw, expected, reason) in [
        ("ctrl-alt-f1", GlobalShortcutError::Conflict, "conflict"),
        ("ctrl-alt-f9", GlobalShortcutError::Conflict, "conflict"),
        (
            "ctrl-alt-f12",
            GlobalShortcutError::InvalidChord,
            "invalid-chord",
        ),
    ] {
        with_all_threads_capture(None, None, |trace| {
            let result = resolve_async(
                cx.update(|cx| ext.register_global_shortcut(cx, "vt", raw, |_| {})),
                cx,
                Duration::from_secs(5),
            );
            assert_eq!(result.expect_err("switch-VT chord"), expected);
            let trace = trace.lock().unwrap_or_else(|e| e.into_inner());
            let span = trace
                .spans
                .values()
                .find(|span| {
                    span.name == "global-shortcut-register"
                        && span.fields.get("extension").map(String::as_str)
                            == Some("switch_vt_logging")
                })
                .expect("register group");
            assert_eq!(span.fields.get("backend").map(String::as_str), Some("x11"));
            assert!(trace.events.iter().any(|event| event.span == Some(span.id)
                && event.level == Level::INFO
                && event.message == "global shortcut registration refused"
                && event.fields.get("reason").map(String::as_str) == Some(reason)));
            assert!(trace.events.iter().any(|event| event.span == Some(span.id)
                && event.level == Level::DEBUG
                && event.fields.get("result").map(String::as_str) == Some(reason)));
            assert!(
                !trace
                    .events
                    .iter()
                    .any(|event| event.level == Level::WARN || event.level == Level::ERROR)
            );
        });
    }
}
