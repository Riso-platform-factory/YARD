//! Lifecycle trace groups for `yard_http`:
//! - `http-configure{proxy}` on start and reconfigure, with credential-bearing proxies rejected;
//! - `http-request{caller, method, host}` with `status` and `elapsed_ms` at `debug`.

use std::{
    future::Future,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll, Wake, Waker},
    thread::{self, JoinHandle},
    time::Duration,
};
use yard_http::{
    HttpClient, NetworkSettings,
    http_client::{AsyncBody, HttpClient as _, StatusCode},
};
use yard_log_capture::capture_logs_on_all_threads;

fn block_on<F: Future>(future: F) -> F::Output {
    struct ThreadWaker(thread::Thread);

    impl Wake for ThreadWaker {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }

        fn wake_by_ref(self: &Arc<Self>) {
            self.0.unpark();
        }
    }

    let waker = Waker::from(Arc::new(ThreadWaker(thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(output) => return output,
            Poll::Pending => thread::park(),
        }
    }
}

struct SimpleServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl SimpleServer {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            for incoming in listener.incoming() {
                if stop_thread.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(mut stream) = incoming else {
                    break;
                };
                if stop_thread.load(Ordering::Relaxed) {
                    break;
                }
                thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 512];
                    loop {
                        match stream.read(&mut chunk) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => {
                                buf.extend_from_slice(&chunk[..n]);
                                if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                                    break;
                                }
                            }
                        }
                    }
                    let _ = stream.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    );
                    let _ = stream.flush();
                });
            }
        });
        Self {
            addr,
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for SimpleServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[test]
fn http_configure_and_http_request_groups() {
    let server = SimpleServer::start();

    // 1. A proxy containing credentials is invalid and never exposes them in logs.
    let proxy_with_creds = "http://alice:super-secret-pass@127.0.0.1:18080".to_owned();
    let client = capture_logs_on_all_threads(|trace| {
        let client = HttpClient::new(
            "GroupTest/1.0",
            &NetworkSettings {
                proxy: Some(proxy_with_creds),
                ..Default::default()
            },
        )
        .unwrap();

        let groups = trace.groups();
        let configures: Vec<_> = groups
            .iter()
            .filter(|g| g.name == "http-configure")
            .collect();
        assert_eq!(
            configures.len(),
            1,
            "expected one `http-configure` group on startup: {groups:#?}"
        );
        let cfg = configures[0];
        assert_eq!(cfg.level, tracing::Level::INFO);
        assert_eq!(
            cfg.fields.get("proxy").map(|v| v.trim_matches('"')),
            Some("invalid"),
            "`http-configure` missing proxy field: {cfg:?}"
        );
        let diagnostics: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|d| d.target.starts_with("yard_http"))
            .map(|d| (d.level, d.message))
            .collect();
        assert_eq!(
            diagnostics.as_slice(),
            &[(
                log::Level::Warn,
                "network.proxy must not contain a username or password".to_owned()
            )]
        );
        trace.assert_absent(
            &["alice", "super-secret-pass", "@"],
            "proxy credentials leaked",
        );
        client
    });

    // 2. Reconfigure to no proxy: emits another `http-configure` group.
    capture_logs_on_all_threads(|trace| {
        client.reconfigure(&NetworkSettings {
            proxy: None,
            ..Default::default()
        });
        let groups = trace.groups();
        let reconfigures: Vec<_> = groups
            .iter()
            .filter(|g| g.name == "http-configure")
            .collect();
        assert_eq!(
            reconfigures.len(),
            1,
            "expected one `http-configure` group on reconfigure: {groups:#?}"
        );
        assert!(
            reconfigures[0].fields.contains_key("proxy"),
            "`http-configure` on reconfigure missing proxy field: {:?}",
            reconfigures[0]
        );
    });

    // 3. Request tagged with caller: emits `http-request{caller, method, host}` with
    //    `status` and `elapsed_ms` at `debug`.
    capture_logs_on_all_threads(|trace| {
        let tagged = client.for_caller("notes");
        let url = format!("http://{}/hello", server.addr);
        let response = block_on(tagged.get(&url, AsyncBody::empty(), true)).unwrap();
        assert_eq!(response.status(), StatusCode::OK);

        let groups = trace.groups();
        let requests: Vec<_> = groups.iter().filter(|g| g.name == "http-request").collect();
        assert_eq!(
            requests.len(),
            1,
            "expected one `http-request` group: {groups:#?}"
        );
        let req_span = requests[0];
        assert_eq!(req_span.level, tracing::Level::INFO);
        assert_eq!(
            req_span.fields.get("caller").map(|v| v.trim_matches('"')),
            Some("notes"),
            "`http-request` missing caller: {req_span:?}"
        );
        assert_eq!(
            req_span.fields.get("method").map(|v| v.trim_matches('"')),
            Some("GET"),
            "`http-request` missing method: {req_span:?}"
        );
        assert_eq!(
            req_span.fields.get("host").map(|v| v.trim_matches('"')),
            Some("127.0.0.1"),
            "`http-request` missing host: {req_span:?}"
        );
        let lines = trace.lines_in(req_span);
        assert!(
            lines.iter().any(|e| {
                e.target.starts_with("yard_http")
                    && e.level == tracing::Level::DEBUG
                    && e.fields.get("status").map(|v| v.trim_matches('"')) == Some("200")
                    && e.fields.contains_key("elapsed_ms")
            }),
            "expected DEBUG event with `status=200` and `elapsed_ms` inside `http-request`: {lines:#?}"
        );
    });
}
