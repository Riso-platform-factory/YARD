#![cfg(feature = "dev")]

//! Dropping a WebSocket open during route setup (while a SOCKS proxy's hostname lookup
//! or connect is pending) opens no connection afterwards, and the open deadline covers
//! slow SOCKS route setup.
//!
//! Alone in its binary so any abandoned slow OS DNS lookup terminates cleanly on exit.

#[path = "support/websocket.rs"]
#[allow(dead_code)]
mod support;

use std::{
    future::Future,
    io::{ErrorKind, Read},
    net::{IpAddr, SocketAddr, TcpListener},
    sync::{Arc, mpsc},
    task::{Context, Poll, Wake, Waker},
    thread,
    time::{Duration, Instant},
};
use support::block_on;
use yard_http::{
    EventStreamOptions, HttpClient, NetworkSettings, WebSocketError, WebSocketOptions,
    http_client::Url,
};

struct ThreadWaker(thread::Thread);

impl Wake for ThreadWaker {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.unpark();
    }
}

fn bind_all_localhost_listeners() -> (u16, Vec<TcpListener>) {
    let resolved = Url::parse("socks5://localhost:0")
        .unwrap()
        .socket_addrs(|| Some(1080))
        .expect("localhost must resolve");
    let mut ips: Vec<IpAddr> = Vec::new();
    for addr in resolved {
        if !ips.contains(&addr.ip()) {
            ips.push(addr.ip());
        }
    }
    assert!(!ips.is_empty(), "localhost resolved to no addresses");

    for _ in 0..16 {
        let first = TcpListener::bind(SocketAddr::new(ips[0], 0)).unwrap();
        let port = first.local_addr().unwrap().port();
        first.set_nonblocking(true).unwrap();

        let mut listeners = vec![first];
        let mut all_bound = true;
        for &ip in &ips[1..] {
            match TcpListener::bind(SocketAddr::new(ip, port)) {
                Ok(listener) => {
                    listener.set_nonblocking(true).unwrap();
                    listeners.push(listener);
                }
                Err(_) => {
                    all_bound = false;
                    break;
                }
            }
        }
        if all_bound {
            return (port, listeners);
        }
    }
    panic!("could not bind a shared port across all resolved localhost addresses");
}

fn assert_no_accept_for(listeners: &[&TcpListener], duration: Duration, label: &str) {
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        for listener in listeners {
            match listener.accept() {
                Ok((_stream, peer)) => {
                    panic!(
                        "{label}: listener {} unexpectedly accepted a connection from {peer} after cancel",
                        listener.local_addr().unwrap()
                    );
                }
                Err(err) if err.kind() == ErrorKind::WouldBlock => {}
                Err(err) => panic!("{label}: unexpected accept error: {err}"),
            }
        }
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn dropping_open_during_socks_hostname_lookup_opens_no_connection_afterwards() {
    let (socks_port, socks_listeners) = bind_all_localhost_listeners();
    let origin_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin_addr = origin_listener.local_addr().unwrap();
    origin_listener.set_nonblocking(true).unwrap();

    let waker = Waker::from(Arc::new(ThreadWaker(thread::current())));
    let mut cx = Context::from_waker(&waker);

    // Repeat several times so a detached blocking lookup/probe cannot slip past unnoticed.
    for attempt in 0..5 {
        let client = HttpClient::new(
            "WsRouteCancelLookup/1.0",
            &NetworkSettings {
                proxy: Some(format!("socks5://localhost:{socks_port}")),
            },
        )
        .unwrap();
        {
            let mut fut = std::pin::pin!(client.upgrade_websocket(WebSocketOptions::new(format!(
                "wss://{origin_addr}/cancel-lookup-{attempt}"
            ))));
            // First poll starts the SOCKS hostname lookup and returns Pending.
            assert!(
                matches!(fut.as_mut().poll(&mut cx), Poll::Pending),
                "first poll of SOCKS hostname route setup must return Pending (attempt {attempt})"
            );
            // Leaving this block drops the pinned future while the hostname lookup is pending.
        }
    }

    let mut watched: Vec<&TcpListener> = socks_listeners.iter().collect();
    watched.push(&origin_listener);
    assert_no_accept_for(
        &watched,
        Duration::from_millis(400),
        "dropped SOCKS hostname lookup",
    );
}

#[test]
fn dropping_open_during_pending_socks_connect_and_slow_dns_opens_no_connection() {
    let origin_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin_addr = origin_listener.local_addr().unwrap();
    origin_listener.set_nonblocking(true).unwrap();

    let waker = Waker::from(Arc::new(ThreadWaker(thread::current())));
    let mut cx = Context::from_waker(&waker);

    // 1. Dropping while a slow `.local` SOCKS hostname lookup is pending returns immediately
    //    and never dials origin.
    let pid = std::process::id();
    let slow_socks = format!("socks5://yard-ws-cancel-{pid}-a.local:1080");
    let slow_client = HttpClient::new(
        "WsRouteCancelSlowDns/1.0",
        &NetworkSettings {
            proxy: Some(slow_socks),
        },
    )
    .unwrap();
    let drop_started = {
        let mut fut = std::pin::pin!(slow_client.upgrade_websocket(WebSocketOptions::new(
            format!("wss://{origin_addr}/slow-dns-cancel")
        )));
        assert!(matches!(fut.as_mut().poll(&mut cx), Poll::Pending));
        thread::sleep(Duration::from_millis(50));
        Instant::now()
    };
    assert!(
        drop_started.elapsed() < Duration::from_millis(200),
        "dropping a pending slow SOCKS DNS open must return promptly, took {:?}",
        drop_started.elapsed()
    );
    assert_no_accept_for(
        &[&origin_listener],
        Duration::from_millis(300),
        "dropped slow SOCKS DNS open",
    );

    // 2. The open deadline covers slow SOCKS route setup and returns `Timeout`, not `Proxy`.
    let slow_deadline_client = HttpClient::new(
        "WsRouteDeadlineSlowDns/1.0",
        &NetworkSettings {
            proxy: Some(format!("socks5://yard-ws-cancel-{pid}-b.local:1080")),
        },
    )
    .unwrap();
    let started = Instant::now();
    let err = block_on(
        slow_deadline_client.upgrade_websocket(
            WebSocketOptions::new(format!("wss://{origin_addr}/slow-dns-timeout"))
                .with_open_timeout_for_test(Duration::from_millis(250)),
        ),
    )
    .err()
    .expect("slow SOCKS route setup must time out at the open deadline");
    let elapsed = started.elapsed();
    assert_eq!(
        err,
        WebSocketError::Timeout,
        "open deadline during slow SOCKS route setup must report Timeout"
    );
    assert!(
        elapsed >= Duration::from_millis(200) && elapsed < Duration::from_secs(2),
        "slow SOCKS route deadline should expire near 250 ms, elapsed={elapsed:?}"
    );
    assert_no_accept_for(
        &[&origin_listener],
        Duration::from_millis(200),
        "timed-out slow SOCKS route setup",
    );

    // 3. Dropping while a SOCKS5 proxy handshake is stalled closes the proxy socket
    //    and opens no connection to origin.
    let stalling_socks = TcpListener::bind("127.0.0.1:0").unwrap();
    let stalling_socks_addr = stalling_socks.local_addr().unwrap();
    let (accepted_tx, accepted_rx) = mpsc::channel::<()>();
    let (closed_tx, closed_rx) = mpsc::channel::<bool>();
    let proxy_thread = thread::spawn(move || {
        let Ok((mut stream, _)) = stalling_socks.accept() else {
            let _ = closed_tx.send(false);
            return;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        // Read the SOCKS5 greeting so we know route setup has dialed the proxy, then stall.
        let mut greeting = [0u8; 3];
        if stream.read_exact(&mut greeting).is_err() {
            let _ = closed_tx.send(false);
            return;
        }
        let _ = accepted_tx.send(());

        let mut buf = [0u8; 64];
        let closed = loop {
            match stream.read(&mut buf) {
                Ok(0) => break true,
                Ok(_) => continue,
                Err(err)
                    if matches!(
                        err.kind(),
                        ErrorKind::ConnectionReset
                            | ErrorKind::ConnectionAborted
                            | ErrorKind::BrokenPipe
                            | ErrorKind::UnexpectedEof
                    ) =>
                {
                    break true;
                }
                Err(_) => break false,
            }
        };
        let _ = closed_tx.send(closed);
    });

    let stalling_client = HttpClient::new(
        "WsRouteCancelStallingSocks/1.0",
        &NetworkSettings {
            proxy: Some(format!("socks5://{stalling_socks_addr}")),
        },
    )
    .unwrap();
    {
        let mut fut = std::pin::pin!(stalling_client.upgrade_websocket(WebSocketOptions::new(
            format!("wss://{origin_addr}/stalling-socks-cancel")
        )));
        let wait_deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match fut.as_mut().poll(&mut cx) {
                Poll::Ready(res) => {
                    panic!(
                        "stalling SOCKS upgrade completed unexpectedly before cancel: {:?}",
                        res.err()
                    );
                }
                Poll::Pending => {}
            }
            if accepted_rx.try_recv().is_ok() {
                break;
            }
            assert!(
                Instant::now() < wait_deadline,
                "timed out waiting for SOCKS5 greeting at stalling proxy"
            );
            thread::park_timeout(Duration::from_millis(20));
        }
        // Drop while SOCKS5 handshake is pending.
    }

    let saw_close = closed_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("timed out waiting for stalling SOCKS proxy to observe client close");
    assert!(
        saw_close,
        "dropping open during pending SOCKS handshake must close the proxy socket"
    );
    proxy_thread.join().unwrap();

    assert_no_accept_for(
        &[&origin_listener],
        Duration::from_millis(300),
        "dropped stalling SOCKS handshake",
    );
}

#[test]
fn dropping_websocket_and_sse_open_during_socks5h_localhost_lookup_on_non_tokio_executor() {
    let (socks_port, socks_listeners) = bind_all_localhost_listeners();
    let origin_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin_addr = origin_listener.local_addr().unwrap();
    origin_listener.set_nonblocking(true).unwrap();

    let waker = Waker::from(Arc::new(ThreadWaker(thread::current())));
    let mut cx = Context::from_waker(&waker);
    let proxy_url = format!("socks5h://localhost:{socks_port}");

    // 1. Dropping `upgrade_websocket`, `connect_websocket`, and `open_event_stream` on a
    //    non-Tokio executor during cold `socks5h://localhost:<port>` lookup must not panic
    //    and must open no connection afterwards.
    for attempt in 0..5 {
        let ws_upgrade_client = HttpClient::new(
            "WsSocks5hCancelUpgrade/1.0",
            &NetworkSettings {
                proxy: Some(proxy_url.clone()),
            },
        )
        .unwrap();
        {
            let mut fut = std::pin::pin!(ws_upgrade_client.upgrade_websocket(
                WebSocketOptions::new(format!("wss://{origin_addr}/cancel-socks5h-up-{attempt}"))
            ));
            assert!(
                matches!(fut.as_mut().poll(&mut cx), Poll::Pending),
                "first poll of upgrade_websocket socks5h://localhost lookup must be Pending (attempt {attempt})"
            );
        }

        let ws_connect_client = HttpClient::new(
            "WsSocks5hCancelConnect/1.0",
            &NetworkSettings {
                proxy: Some(proxy_url.clone()),
            },
        )
        .unwrap();
        {
            let mut fut = std::pin::pin!(ws_connect_client.connect_websocket(
                WebSocketOptions::new(format!("wss://{origin_addr}/cancel-socks5h-conn-{attempt}"))
            ));
            assert!(
                matches!(fut.as_mut().poll(&mut cx), Poll::Pending),
                "first poll of connect_websocket socks5h://localhost lookup must be Pending (attempt {attempt})"
            );
        }

        let sse_client = HttpClient::new(
            "SseSocks5hCancelOpen/1.0",
            &NetworkSettings {
                proxy: Some(proxy_url.clone()),
            },
        )
        .unwrap();
        {
            let mut fut = std::pin::pin!(sse_client.open_event_stream(EventStreamOptions::new(
                format!("https://{origin_addr}/cancel-socks5h-sse-{attempt}")
            )));
            assert!(
                matches!(fut.as_mut().poll(&mut cx), Poll::Pending),
                "first poll of open_event_stream socks5h://localhost lookup must be Pending (attempt {attempt})"
            );
        }
    }

    let mut watched: Vec<&TcpListener> = socks_listeners.iter().collect();
    watched.push(&origin_listener);
    assert_no_accept_for(
        &watched,
        Duration::from_millis(400),
        "dropped socks5h://localhost lookup",
    );

    // 2. Dropping an SSE open while a slow `.local` `socks5h://` hostname lookup is pending
    //    on a non-Tokio executor returns promptly and opens no connection to origin.
    let pid = std::process::id();
    let slow_sse_client = HttpClient::new(
        "SseSocks5hCancelSlowDns/1.0",
        &NetworkSettings {
            proxy: Some(format!("socks5h://yard-sse-cancel-{pid}.local:1080")),
        },
    )
    .unwrap();
    let drop_started = {
        let mut fut = std::pin::pin!(slow_sse_client.open_event_stream(EventStreamOptions::new(
            format!("https://{origin_addr}/slow-sse-dns-cancel")
        )));
        assert!(matches!(fut.as_mut().poll(&mut cx), Poll::Pending));
        thread::sleep(Duration::from_millis(50));
        Instant::now()
    };
    assert!(
        drop_started.elapsed() < Duration::from_millis(200),
        "dropping a pending slow socks5h SSE open must return promptly, took {:?}",
        drop_started.elapsed()
    );
    assert_no_accept_for(
        &[&origin_listener],
        Duration::from_millis(300),
        "dropped slow socks5h SSE open",
    );
}
