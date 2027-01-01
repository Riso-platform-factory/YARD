#![cfg(feature = "test-support")]

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Barrier, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use yard_http::SharedReadForTests as SharedRead;

const TTL: Duration = Duration::from_secs(5);
const HANG_TIMEOUT: Duration = Duration::from_secs(15);

struct FakeClock {
    base: Instant,
    elapsed: Mutex<Duration>,
}

impl FakeClock {
    fn new() -> Self {
        Self {
            base: Instant::now(),
            elapsed: Mutex::new(Duration::ZERO),
        }
    }

    fn now(&self) -> Instant {
        self.base + *self.elapsed.lock().unwrap()
    }

    fn advance(&self, delta: Duration) {
        *self.elapsed.lock().unwrap() += delta;
    }
}

fn recv_or_timeout<T>(rx: &mpsc::Receiver<T>, label: &str) -> T {
    rx.recv_timeout(HANG_TIMEOUT)
        .unwrap_or_else(|error| panic!("timed out waiting for {label}: {error}"))
}

#[test]
fn const_new_works_in_a_static() {
    static SHARED: SharedRead<String> = SharedRead::new();
    let clock = FakeClock::new();
    let result = SHARED.get(|| clock.now(), || Ok(String::from("from-static")));
    assert_eq!(result, Ok(String::from("from-static")));
}

#[test]
fn keeps_a_good_read_until_five_seconds_after_it_ends() {
    let shared: SharedRead<(&'static str, String)> = SharedRead::new();
    let clock = FakeClock::new();
    let reads = AtomicUsize::new(0);

    // Advance the clock inside the read so expiry is measured from when the
    // read finishes, not from when the call began.
    let first = shared.get(
        || clock.now(),
        || {
            reads.fetch_add(1, Ordering::SeqCst);
            clock.advance(Duration::from_secs(2));
            Ok(("gnome", String::from("first")))
        },
    );
    assert_eq!(first, Ok(("gnome", String::from("first"))));
    assert_eq!(reads.load(Ordering::SeqCst), 1);

    // Just under 5 seconds after the read ended (nearly 7 seconds after start).
    clock.advance(TTL - Duration::from_nanos(1));
    let cached = shared.get(
        || clock.now(),
        || {
            reads.fetch_add(1, Ordering::SeqCst);
            Ok(("gnome", String::from("unexpected")))
        },
    );
    assert_eq!(cached, Ok(("gnome", String::from("first"))));
    assert_eq!(reads.load(Ordering::SeqCst), 1);

    // Exactly 5 seconds after the read ended: reads again and keeps the new value.
    clock.advance(Duration::from_nanos(1));
    let refreshed = shared.get(
        || clock.now(),
        || {
            reads.fetch_add(1, Ordering::SeqCst);
            Ok(("gnome", String::from("second")))
        },
    );
    assert_eq!(refreshed, Ok(("gnome", String::from("second"))));
    assert_eq!(reads.load(Ordering::SeqCst), 2);

    // Just under 5 seconds after the second read ended: still cached.
    clock.advance(TTL - Duration::from_nanos(1));
    let cached_second = shared.get(
        || clock.now(),
        || {
            reads.fetch_add(1, Ordering::SeqCst);
            Ok(("gnome", String::from("unexpected")))
        },
    );
    assert_eq!(cached_second, Ok(("gnome", String::from("second"))));
    assert_eq!(reads.load(Ordering::SeqCst), 2);

    // After 5 seconds have passed: reads again.
    clock.advance(Duration::from_secs(2));
    let third = shared.get(
        || clock.now(),
        || {
            reads.fetch_add(1, Ordering::SeqCst);
            Ok(("gnome", String::from("third")))
        },
    );
    assert_eq!(third, Ok(("gnome", String::from("third"))));
    assert_eq!(reads.load(Ordering::SeqCst), 3);
}

#[test]
fn concurrent_callers_share_one_successful_read() {
    const FOLLOWERS: usize = 8;

    let shared = Arc::new(SharedRead::<String>::new());
    let clock = Arc::new(FakeClock::new());
    let reads = Arc::new(AtomicUsize::new(0));
    let (leader_entered_tx, leader_entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let (arrived_tx, arrived_rx) = mpsc::channel();
    let start_followers = Arc::new(Barrier::new(FOLLOWERS + 1));

    let leader = {
        let shared = Arc::clone(&shared);
        let clock = Arc::clone(&clock);
        let reads = Arc::clone(&reads);
        thread::spawn(move || {
            shared.get(
                || clock.now(),
                || {
                    let n = reads.fetch_add(1, Ordering::SeqCst) + 1;
                    leader_entered_tx.send(()).unwrap();
                    recv_or_timeout(&release_rx, "leader release");
                    // Advance after release so any follower stalled between now()
                    // and acquiring the lock still precedes the end of this read.
                    clock.advance(Duration::from_secs(1));
                    Ok(format!("answer-{n}"))
                },
            )
        })
    };

    recv_or_timeout(&leader_entered_rx, "leader entering read");

    let mut followers = Vec::with_capacity(FOLLOWERS);
    for _ in 0..FOLLOWERS {
        let shared = Arc::clone(&shared);
        let clock = Arc::clone(&clock);
        let reads = Arc::clone(&reads);
        let arrived_tx = arrived_tx.clone();
        let start_followers = Arc::clone(&start_followers);
        followers.push(thread::spawn(move || {
            start_followers.wait();
            shared.get(
                || {
                    let now = clock.now();
                    let _ = arrived_tx.send(());
                    now
                },
                || {
                    let n = reads.fetch_add(1, Ordering::SeqCst) + 1;
                    Ok(format!("unexpected-follower-{n}"))
                },
            )
        }));
    }
    drop(arrived_tx);

    start_followers.wait();
    for index in 0..FOLLOWERS {
        recv_or_timeout(&arrived_rx, &format!("follower {index} entering get"));
    }

    release_tx.send(()).unwrap();

    let leader_result = leader.join().unwrap();
    assert_eq!(leader_result, Ok(String::from("answer-1")));
    for (index, follower) in followers.into_iter().enumerate() {
        assert_eq!(
            follower.join().unwrap(),
            Ok(String::from("answer-1")),
            "follower {index} must receive the leader's answer"
        );
    }
    assert_eq!(reads.load(Ordering::SeqCst), 1);
}

#[test]
fn concurrent_callers_share_one_failed_read() {
    const FOLLOWERS: usize = 8;

    let shared = Arc::new(SharedRead::<String>::new());
    let clock = Arc::new(FakeClock::new());
    let reads = Arc::new(AtomicUsize::new(0));
    let (leader_entered_tx, leader_entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let (arrived_tx, arrived_rx) = mpsc::channel();
    let start_followers = Arc::new(Barrier::new(FOLLOWERS + 1));

    let leader = {
        let shared = Arc::clone(&shared);
        let clock = Arc::clone(&clock);
        let reads = Arc::clone(&reads);
        thread::spawn(move || {
            shared.get(
                || clock.now(),
                || {
                    let n = reads.fetch_add(1, Ordering::SeqCst) + 1;
                    leader_entered_tx.send(()).unwrap();
                    recv_or_timeout(&release_rx, "leader release");
                    // Advance after release so any follower stalled between now()
                    // and acquiring the lock still precedes the end of this read.
                    clock.advance(Duration::from_secs(1));
                    Err(format!("failure-{n}"))
                },
            )
        })
    };

    recv_or_timeout(&leader_entered_rx, "leader entering failed read");

    let mut followers = Vec::with_capacity(FOLLOWERS);
    for _ in 0..FOLLOWERS {
        let shared = Arc::clone(&shared);
        let clock = Arc::clone(&clock);
        let reads = Arc::clone(&reads);
        let arrived_tx = arrived_tx.clone();
        let start_followers = Arc::clone(&start_followers);
        followers.push(thread::spawn(move || {
            start_followers.wait();
            shared.get(
                || {
                    let now = clock.now();
                    let _ = arrived_tx.send(());
                    now
                },
                || {
                    let n = reads.fetch_add(1, Ordering::SeqCst) + 1;
                    Err(format!("unexpected-follower-failure-{n}"))
                },
            )
        }));
    }
    drop(arrived_tx);

    start_followers.wait();
    for index in 0..FOLLOWERS {
        recv_or_timeout(&arrived_rx, &format!("follower {index} entering get"));
    }

    release_tx.send(()).unwrap();

    let leader_result = leader.join().unwrap();
    assert_eq!(leader_result, Err(String::from("failure-1")));
    for (index, follower) in followers.into_iter().enumerate() {
        assert_eq!(
            follower.join().unwrap(),
            Err(String::from("failure-1")),
            "follower {index} must receive the leader's failure"
        );
    }
    assert_eq!(reads.load(Ordering::SeqCst), 1);
}

#[test]
fn failure_is_not_kept_and_the_next_good_read_is_kept() {
    let shared = SharedRead::<String>::new();
    let clock = FakeClock::new();
    let reads = AtomicUsize::new(0);

    let failed = shared.get(
        || clock.now(),
        || {
            reads.fetch_add(1, Ordering::SeqCst);
            Err(String::from("temporary"))
        },
    );
    assert_eq!(failed, Err(String::from("temporary")));
    assert_eq!(reads.load(Ordering::SeqCst), 1);

    // At the exact same instant, a new call must read again.
    let recovered = shared.get(
        || clock.now(),
        || {
            reads.fetch_add(1, Ordering::SeqCst);
            clock.advance(Duration::from_secs(1));
            Ok(String::from("recovered"))
        },
    );
    assert_eq!(recovered, Ok(String::from("recovered")));
    assert_eq!(reads.load(Ordering::SeqCst), 2);

    // The good read is kept for 5 seconds after it ended.
    clock.advance(TTL - Duration::from_nanos(1));
    let cached = shared.get(
        || clock.now(),
        || {
            reads.fetch_add(1, Ordering::SeqCst);
            Ok(String::from("unexpected"))
        },
    );
    assert_eq!(cached, Ok(String::from("recovered")));
    assert_eq!(reads.load(Ordering::SeqCst), 2);

    clock.advance(Duration::from_nanos(1));
    let refreshed = shared.get(
        || clock.now(),
        || {
            reads.fetch_add(1, Ordering::SeqCst);
            Ok(String::from("refreshed"))
        },
    );
    assert_eq!(refreshed, Ok(String::from("refreshed")));
    assert_eq!(reads.load(Ordering::SeqCst), 3);
}

#[test]
fn panicking_read_does_not_block_or_poison_later_calls() {
    let shared = Arc::new(SharedRead::<String>::new());
    let clock = Arc::new(FakeClock::new());

    // A single panicking call followed by normal calls.
    let panicked = catch_unwind(AssertUnwindSafe(|| {
        shared.get(|| clock.now(), || panic!("boom"))
    }));
    assert!(panicked.is_err(), "panic must propagate to the leader");

    let after = shared.get(|| clock.now(), || Ok(String::from("after-panic")));
    assert_eq!(after, Ok(String::from("after-panic")));

    clock.advance(TTL - Duration::from_nanos(1));
    let cached = shared.get(|| clock.now(), || Ok(String::from("unexpected")));
    assert_eq!(cached, Ok(String::from("after-panic")));

    // A panicking leader with a concurrent waiter must wake the waiter without blocking or poisoning.
    clock.advance(Duration::from_nanos(1));
    let (leader_entered_tx, leader_entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let (arrived_tx, arrived_rx) = mpsc::channel();
    let (leader_done_tx, leader_done_rx) = mpsc::channel();
    let (waiter_done_tx, waiter_done_rx) = mpsc::channel();

    let leader = {
        let shared = Arc::clone(&shared);
        let clock = Arc::clone(&clock);
        thread::spawn(move || {
            let outcome = catch_unwind(AssertUnwindSafe(|| {
                shared.get(
                    || clock.now(),
                    || {
                        leader_entered_tx.send(()).unwrap();
                        recv_or_timeout(&release_rx, "panic leader release");
                        panic!("boom with waiter");
                    },
                )
            }));
            let _ = leader_done_tx.send(outcome.is_err());
        })
    };

    recv_or_timeout(&leader_entered_rx, "panic leader entering read");

    let waiter = {
        let shared = Arc::clone(&shared);
        let clock = Arc::clone(&clock);
        thread::spawn(move || {
            let result = shared.get(
                || {
                    let now = clock.now();
                    let _ = arrived_tx.send(());
                    now
                },
                || Ok(String::from("waiter-recovered")),
            );
            let _ = waiter_done_tx.send(result);
        })
    };

    recv_or_timeout(&arrived_rx, "waiter entering get");
    release_tx.send(()).unwrap();

    assert!(
        recv_or_timeout(&leader_done_rx, "panic leader finishing"),
        "leader must have panicked"
    );
    let waiter_result = recv_or_timeout(&waiter_done_rx, "waiter unblocking after panic");
    leader.join().unwrap();
    waiter.join().unwrap();
    // Waiter must finish without blocking or panicking; its own return value is unconstrained.
    drop(waiter_result);

    clock.advance(TTL);
    let final_read = shared.get(|| clock.now(), || Ok(String::from("still-usable")));
    assert_eq!(final_read, Ok(String::from("still-usable")));
}
