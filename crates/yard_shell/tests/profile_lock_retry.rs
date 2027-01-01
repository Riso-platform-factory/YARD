//! The profile wait owns the retry clock. A transport miss is a single probe.
#[path = "support/retry_time.rs"]
mod retry_time;

use std::time::{Duration, Instant};
use yard_paths::{Paths, ProfileLockError, take_profile_lock, take_profile_lock_waiting};

#[cfg(target_os = "linux")]
#[test]
fn touching_the_listening_socket_does_not_forward_to_our_own_queue() {
    use std::{ffi::CString, fs, os::unix::ffi::OsStrExt};
    use yard_shell::{Instance, check_instance, retry_instance};

    let home = tempfile::tempdir_in("/tmp").unwrap();
    let paths = Paths::under(home.path());
    let first = check_instance(&paths, "test.sample", &[]);
    let Instance::Listening(listener) = first else {
        panic!("{first:?}")
    };
    let arguments = (vec!["sample://self".to_owned()], vec![]);
    let probe = || {
        retry_instance(
            &paths,
            "test.sample",
            &arguments,
            Some(&listener),
            Instant::now() + Duration::from_secs(2),
        )
    };
    assert!(probe().is_none());

    let socket = paths.instance_socket();
    let before = fs::metadata(&socket).unwrap().modified().unwrap();
    let name = CString::new(socket.as_os_str().as_bytes()).unwrap();
    let times = [libc::timeval {
        tv_sec: 1,
        tv_usec: 0,
    }; 2];
    // SAFETY: name is NUL-terminated and times holds both timestamps.
    assert_eq!(unsafe { libc::utimes(name.as_ptr(), times.as_ptr()) }, 0);
    assert_ne!(fs::metadata(&socket).unwrap().modified().unwrap(), before);
    assert!(
        probe().is_none(),
        "a timestamp change sent the retry to its own listener"
    );
}

fn check_schedule(paths: &Paths, mut probe: impl FnMut(Instant) -> bool) {
    let _owner = take_profile_lock(paths).unwrap();
    yard_test::capture_logs(|trace| {
        let wait = Duration::from_secs(2);
        let start = Instant::now();
        let mut attempts = Vec::new();
        let mut probe_time = Duration::ZERO;
        let outcome = take_profile_lock_waiting(paths, wait, || {
            let now = Instant::now();
            attempts.push(now.duration_since(start));
            let forwarded = probe(start + wait);
            probe_time += now.elapsed();
            forwarded
        });
        let elapsed = start.elapsed();
        assert!(
            matches!(outcome, Err(ProfileLockError::Held)),
            "{outcome:?}"
        );
        // The scheduler can wake the lock loop late. Only time inside the
        // transport probe counts toward a second wait on every miss.
        assert!(
            elapsed >= wait && elapsed < wait + Duration::from_millis(200),
            "{elapsed:?}"
        );
        assert!(!attempts.is_empty(), "the missing peer was never probed");
        let second_wait = Duration::from_millis(50) * attempts.len() as u32;
        assert!(
            probe_time < second_wait.min(Duration::from_millis(300)),
            "time inside probes: {probe_time:?}, retries: {attempts:?}"
        );
        let mut previous = Duration::ZERO;
        for &at in &attempts[..attempts.len() - 1] {
            assert!(at - previous >= Duration::from_millis(45), "{attempts:?}");
            previous = at;
        }

        // The only timeout is the terminal profile-lock INFO held. A missing
        // pipe must not emit a separate two-second timeout on each probe.
        let group = trace.group("profile-lock").unwrap();
        let lines = trace.lines_in(&group);
        let (last, retries) = lines.split_last().unwrap();
        assert_eq!(last.level, tracing::Level::INFO);
        assert_eq!(last.message, "held");
        assert_eq!(
            retries
                .iter()
                .filter(|line| line.message == "retry")
                .count(),
            attempts.len()
        );
        assert_eq!(
            lines.iter().filter(|line| line.message == "held").count(),
            1
        );
        assert!(trace.warnings().is_empty(), "{:?}", trace.warnings());
        trace.assert_no_errors();
    });
}

#[cfg(not(windows))]
#[test]
fn a_missing_peer_gets_one_retry_schedule_until_the_deadline() {
    let home = tempfile::tempdir().unwrap();
    let paths = Paths::under(home.path());
    check_schedule(&paths, |_| false);
}

#[cfg(target_os = "linux")]
#[test]
fn a_failed_receiver_cannot_acknowledge_a_request_during_spawn() {
    use yard_shell::{Instance, check_instance_with_spawn, retry_instance};

    let home = tempfile::tempdir_in("/tmp").unwrap();
    let paths = Paths::under(home.path());
    let _owner = take_profile_lock(&paths).unwrap();
    let arguments = (vec!["sample://during-spawn".to_owned()], vec![]);
    let mut during_spawn = None;
    let owner = check_instance_with_spawn(&paths, &[], |bound| {
        // Probe while the bound socket is still alive, before any thread
        // can read its queue. This particular receiver will never start.
        let result = retry_instance(
            &paths,
            "test.sample",
            &arguments,
            None,
            Instant::now() + Duration::from_secs(2),
        );
        during_spawn = Some(result);
        drop(bound);
        Err(std::io::Error::other("injected receiver failure"))
    });
    assert!(
        matches!(&owner, Instance::Alone(reason) if reason.contains("injected receiver failure")),
        "{owner:?}"
    );
    let result = during_spawn.expect("receiver spawn was not attempted");
    assert!(
        result.is_none(),
        "request lost by failed receiver: {result:?}"
    );
    assert!(!paths.instance_socket().exists());
}

#[cfg(unix)]
mod publication {
    use super::*;
    use std::{
        fs,
        os::unix::{fs::symlink, net::UnixDatagram},
        path::Path,
    };
    use yard_shell::{Instance, check_instance_with_spawn};

    fn publish(paths: &Paths, during_spawn: impl FnOnce()) -> (Instance, UnixDatagram) {
        let mut receiver = None;
        let result = check_instance_with_spawn(paths, &[], |bound| {
            during_spawn();
            let (tx, rx) = futures::channel::mpsc::unbounded();
            receiver = Some((bound, tx));
            Ok(rx)
        });
        (
            result,
            receiver.expect("receiver spawn was not attempted").0,
        )
    }

    fn check_late_entry(link: bool) {
        let home = tempfile::tempdir_in("/tmp").unwrap();
        let paths = Paths::under(home.path());
        let _owner = take_profile_lock(&paths).unwrap();
        let entry = &paths.instance_socket();
        let (result, bound) = publish(&paths, || {
            if link {
                symlink("missing", entry).unwrap();
            } else {
                fs::write(entry, b"late file").unwrap();
            }
        });
        let kind = fs::symlink_metadata(entry)
            .expect("replacement deleted")
            .file_type();
        if link {
            assert!(kind.is_symlink(), "symlink replaced by {kind:?}");
            assert_eq!(fs::read_link(entry).unwrap(), Path::new("missing"));
        } else {
            assert!(kind.is_file(), "file replaced by {kind:?}");
            assert_eq!(fs::read(entry).unwrap(), b"late file");
        }
        assert!(matches!(result, Instance::Alone(_)), "{result:?}");
        let staging = bound.local_addr().unwrap();
        assert_eq!(
            fs::symlink_metadata(staging.as_pathname().unwrap())
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::NotFound
        );
    }

    #[test]
    fn publication_preserves_a_late_file() {
        check_late_entry(false);
    }

    #[test]
    fn publication_preserves_a_late_symlink() {
        check_late_entry(true);
    }

    #[test]
    fn publication_keeps_a_live_instance_new_reachable() {
        let home = tempfile::tempdir_in("/tmp").unwrap();
        let paths = Paths::under(home.path());
        let _owner = take_profile_lock(&paths).unwrap();
        fs::create_dir(paths.instance_dir()).unwrap();
        let old = paths.instance_dir().join("instance.new");
        let existing = UnixDatagram::bind(&old).unwrap();
        let sender = UnixDatagram::unbound().unwrap();
        // Resolve the name again for each send, even if the original socket is still open.
        let deliver = |path: &Path, listener: &UnixDatagram, message: &str| {
            listener
                .set_read_timeout(Some(Duration::from_secs(1)))
                .unwrap();
            sender
                .send_to(message.as_bytes(), path)
                .unwrap_or_else(|error| panic!("send {message:?} to {}: {error}", path.display()));
            let mut buf = [0; 16];
            let len = listener.recv(&mut buf).unwrap();
            assert_eq!(&buf[..len], message.as_bytes());
        };
        deliver(&old, &existing, "before");
        let (owner, bound) = publish(&paths, || {});
        assert!(matches!(owner, Instance::Listening(_)), "{owner:?}");
        deliver(&paths.instance_socket(), &bound, "published");
        deliver(&old, &existing, "after");
    }
}

#[cfg(any(target_os = "linux", windows))]
#[test]
fn an_encoding_error_with_a_peer_is_a_terminal_refusal() {
    use yard_shell::{Instance, RequestError, retry_instance};

    let home = tempfile::tempdir().unwrap();
    let paths = Paths::under(home.path());
    let _owner = take_profile_lock(&paths).unwrap();
    let listener = yard_shell::check_instance(&paths, "test.sample", &[]);
    assert!(matches!(listener, Instance::Listening(_)), "{listener:?}");
    // NUL cannot be passed in a process argument. Feed it straight to
    // the encoder through the same retry used by startup.
    let arguments = (vec!["sample://bad\0argument".to_owned()], vec![]);
    yard_test::capture_logs(|trace| {
        let result = retry_instance(
            &paths,
            "test.sample",
            &arguments,
            None,
            Instant::now() + Duration::from_secs(2),
        );
        let Some(Instance::Refused(reason)) = result else {
            panic!("expected a terminal refusal, got {result:?}")
        };
        assert!(reason.contains(&RequestError::Nul.to_string()), "{reason}");
        assert_eq!(trace.warnings(), [reason]);
    });
}

#[cfg(windows)]
mod windows_retry {
    use super::*;
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows::{
        Win32::{
            Foundation::{ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND},
            Storage::FileSystem::{
                FILE_FLAGS_AND_ATTRIBUTES, PIPE_ACCESS_INBOUND, PIPE_ACCESS_OUTBOUND,
            },
            System::{
                Pipes::{
                    CreateNamedPipeW, NMPWAIT_NOWAIT, PIPE_READMODE_MESSAGE, PIPE_TYPE_MESSAGE,
                    PIPE_WAIT, WaitNamedPipeW,
                },
                RemoteDesktop::ProcessIdToSessionId,
                Threading::CreateMutexW,
            },
        },
        core::HSTRING,
    };
    use yard_shell::{Instance, MAX_REQUEST_LEN, retry_instance};

    const ID: &str = "test.sample";

    fn live_mutex(paths: &Paths) -> OwnedHandle {
        let name = HSTRING::from(format!(r"Local\{}", yard_shell::instance_name(paths, ID)));
        // SAFETY: the name lives through the call. Ownership of the new
        // handle passes to OwnedHandle once.
        unsafe {
            let mutex = CreateMutexW(None, false, &name).unwrap();
            OwnedHandle::from_raw_handle(mutex.0)
        }
    }

    #[test]
    fn a_live_mutex_without_a_pipe_gets_one_retry_schedule_until_the_deadline() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::under(home.path());
        let _mutex = live_mutex(&paths);
        let arguments = (vec!["sample://retry".to_owned()], vec![]);
        check_schedule(&paths, |deadline| {
            retry_instance(&paths, ID, &arguments, None, deadline).is_some()
        });
    }

    fn pipe_name(paths: &Paths) -> HSTRING {
        let mut session = 0;
        // SAFETY: session is writable and this process is still alive.
        unsafe { ProcessIdToSessionId(std::process::id(), &mut session) }.unwrap();
        HSTRING::from(format!(
            r"\\.\pipe\{}-{session}",
            yard_shell::instance_name(paths, ID)
        ))
    }

    fn pipe(paths: &Paths, access: FILE_FLAGS_AND_ATTRIBUTES) -> OwnedHandle {
        let name = pipe_name(paths);
        // SAFETY: name is valid for the call, and the returned handle is
        // checked before it is given to OwnedHandle.
        unsafe {
            let pipe = CreateNamedPipeW(
                &name,
                access,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT,
                1,
                0,
                1,
                0,
                None,
            );
            assert!(!pipe.is_invalid());
            OwnedHandle::from_raw_handle(pipe.0)
        }
    }

    #[test]
    fn receiver_setup_failures_never_expose_a_pipe_or_acknowledge_a_sender() {
        use yard_shell::check_instance_with_receiver_setup;

        for fail_event in [true, false] {
            let home = tempfile::tempdir().unwrap();
            let paths = Paths::under(home.path());
            let _owner = take_profile_lock(&paths).unwrap();
            let peer = paths.clone();
            let fail = move || {
                let name = pipe_name(&peer);
                // SAFETY: name is valid for the call. Check before the sender connects.
                let available = unsafe { WaitNamedPipeW(&name, NMPWAIT_NOWAIT) }.ok();
                let deadline = Instant::now() + Duration::from_secs(1);
                let result = retry_instance(&peer, ID, &(vec![], vec![]), None, deadline);
                assert!(result.is_none(), "receiver not ready: {result:?}");
                assert_eq!(
                    available.unwrap_err().code(),
                    ERROR_FILE_NOT_FOUND.to_hresult()
                );
                Err(std::io::Error::other("injected setup failure"))
            };
            let owner = if fail_event {
                check_instance_with_receiver_setup(&paths, ID, fail, || Ok(()))
            } else {
                check_instance_with_receiver_setup(&paths, ID, || Ok(()), fail)
            };
            assert!(
                matches!(&owner, Instance::Alone(reason) if reason.contains("injected setup failure")),
                "{owner:?}"
            );
        }
    }

    #[test]
    fn an_outbound_only_pipe_refuses_the_retry_once() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::under(home.path());
        let _mutex = live_mutex(&paths);
        // The server only writes, so the client's request for write access fails.
        let _pipe = pipe(&paths, PIPE_ACCESS_OUTBOUND);
        yard_test::capture_logs(|trace| {
            let deadline = Instant::now() + Duration::from_secs(1);
            let result = retry_instance(&paths, ID, &(vec![], vec![]), None, deadline);
            let Some(Instance::Refused(reason)) = result else {
                panic!("permanent pipe error: {result:?}")
            };
            let denied = windows::core::Error::from_hresult(ERROR_ACCESS_DENIED.to_hresult());
            assert!(
                reason.contains("pipe cannot be opened") && reason.contains(&denied.to_string()),
                "{reason}"
            );
            assert_eq!(trace.warnings(), [reason]);
        });
    }

    #[test]
    fn disconnect_caps_the_final_exit_poll_at_one_millisecond() {
        use std::cell::Cell;
        let left = Cell::new(Duration::from_millis(21));
        let mut waits = Vec::new();
        let gone = yard_shell::wait_for_instance_exit_with(
            || true,
            || left.get(),
            |delay| {
                assert!(
                    !delay.is_zero() && delay <= left.get(),
                    "{delay:?} with {left:?} left"
                );
                waits.push(delay);
                left.set(left.get() - delay);
            },
        );
        assert!(!gone);
        assert_eq!(waits, [Duration::from_millis(20), Duration::from_millis(1)]);
    }

    #[test]
    fn a_stalled_retry_uses_the_remaining_deadline_and_is_terminal() {
        let mut retries = super::retry_time::RetryBudget::standard();
        loop {
            let home = tempfile::tempdir().unwrap();
            let paths = Paths::under(home.path());
            let _owner = take_profile_lock(&paths).unwrap();
            let _mutex = live_mutex(&paths);
            // The one-byte inbound buffer fills and the server never reads.
            let _pipe = pipe(&paths, PIPE_ACCESS_INBOUND);
            let arguments = (vec!["a".repeat(MAX_REQUEST_LEN - 2)], vec![]);
            let elapsed = yard_test::capture_logs(|trace| {
                // Only the tail of the lock wait remains. Neither another
                // 50 ms probe interval nor a new two-second timeout is correct.
                let remaining = Duration::from_millis(300);
                let start = Instant::now();
                let result = retry_instance(&paths, ID, &arguments, None, start + remaining);
                let elapsed = start.elapsed();
                assert!(
                    elapsed >= Duration::from_millis(275),
                    "retry returned before its remaining deadline: {elapsed:?}: {result:?}"
                );
                // Cancellation may still be pending. Returning None here would
                // authorize another send even though the first may be delivered.
                let Some(Instance::Refused(reason)) = result else {
                    panic!("indeterminate write must end retries: {result:?}")
                };
                assert!(reason.contains("did not take the request"), "{reason}");
                assert!(!reason.contains("within 2 seconds"), "{reason}");
                assert_eq!(trace.warnings(), [reason]);
                elapsed
            });
            if elapsed < Duration::from_millis(500) {
                return;
            }
            retries.fail_or_retry(format_args!(
                "stalled retry exceeded 500ms upper bound: {elapsed:?}"
            ));
        }
    }
}
