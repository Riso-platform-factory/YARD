//! Discovery is part of opening a stream, and shares its 100 ms deadline.
#![cfg(feature = "test-support")]
#[path = "support/websocket.rs"]
#[allow(dead_code)]
mod support;

use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use yard_http::{
    EventStreamError, EventStreamOptions, HttpClient, NetworkSettings, WebSocketError,
    WebSocketOptions, http_client::Url,
};

type RouteResult = Result<Vec<String>, String>;
type ProxyResolver = Arc<dyn Fn(&Url) -> RouteResult + Send + Sync>;

fn slow_resolver_client() -> (HttpClient, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let observed = calls.clone();
    let resolver: ProxyResolver = Arc::new(move |_| {
        observed.fetch_add(1, Ordering::SeqCst);
        thread::sleep(Duration::from_secs(2));
        Err("OS proxy resolution failed after two seconds".into())
    });
    // Assumed test-support seam: replace only blocking automatic discovery on
    // this client, before the normal production route selection/open deadline.
    let client = HttpClient::new("StreamProxyDeadline/1.0", &NetworkSettings::default())
        .unwrap()
        .with_proxy_resolver_for_test(resolver);
    (client, calls)
}

fn assert_deadline(elapsed: Duration, calls: &AtomicUsize) {
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "must actually enter discovery"
    );
    assert!(
        elapsed >= Duration::from_millis(50),
        "returned before the open deadline: {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_secs(1),
        "100 ms open waited for the 2 s resolver: {elapsed:?}"
    );
}

#[test]
fn websocket_open_deadline_includes_proxy_discovery() {
    let (client, calls) = slow_resolver_client();
    let started = Instant::now();
    let result = support::block_on(
        client.upgrade_websocket(
            WebSocketOptions::new("wss://service.example/events")
                .with_open_timeout_for_test(Duration::from_millis(100)),
        ),
    );
    let elapsed = started.elapsed();
    assert_eq!(
        result.err(),
        Some(WebSocketError::Timeout),
        "elapsed={elapsed:?}"
    );
    assert_deadline(elapsed, &calls);
}

#[test]
fn sse_open_deadline_includes_proxy_discovery() {
    let (client, calls) = slow_resolver_client();
    let started = Instant::now();
    let result = support::block_on(
        client.open_event_stream(
            EventStreamOptions::new("https://service.example/events")
                .with_open_timeout_for_test(Duration::from_millis(100)),
        ),
    );
    let elapsed = started.elapsed();
    assert_eq!(
        result.err(),
        Some(EventStreamError::Timeout),
        "elapsed={elapsed:?}"
    );
    assert_deadline(elapsed, &calls);
}
