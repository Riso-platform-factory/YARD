//! An `Extension::http_client` handle taken before `set_http_client` refuses requests until
//! the client is installed, then succeeds and keeps the extension's caller tag in
//! `http-request{caller, method, host}`.

use gpui::TestAppContext;
use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use yard_shell::{
    self as shell,
    yard_http::{
        HttpClient, NetworkSettings,
        http_client::{AsyncBody, HttpClient as _, StatusCode},
        read_limited,
    },
};

yard_log_capture::install_before_main!();

struct LocalServer {
    addr: SocketAddr,
    hits: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl LocalServer {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_thread = Arc::clone(&hits);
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
                let hits_req = Arc::clone(&hits_thread);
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
                    hits_req.fetch_add(1, Ordering::SeqCst);
                    let _ = stream.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\nConnection: close\r\n\r\nshell-ok",
                    );
                    let _ = stream.flush();
                });
            }
        });
        Self {
            addr,
            hits,
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for LocalServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[gpui::test]
fn early_handle_works_once_http_client_is_set(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let server = LocalServer::start();
    let app = cx.new_app();
    let notes = app.update(|cx| shell::Extension::new(cx, "notes").unwrap());

    // Take the handle before `set_http_client` is called: its first request must fail.
    let early = app.read(move |cx| notes.http_client(cx));
    let url = format!("http://{}/early", server.addr);
    let before = futures::executor::block_on(early.get(&url, AsyncBody::empty(), true));
    assert!(
        before.is_err(),
        "request on early handle before set_http_client must fail, got {:?}",
        before.ok().map(|r| r.status())
    );
    assert_eq!(
        server.hits.load(Ordering::SeqCst),
        0,
        "failed request before set_http_client must not hit the server"
    );

    // Install the shared client; the same handle's next request must now succeed.
    app.update(|cx| {
        let shared = HttpClient::new("ShellEarlyTest/1.0", &NetworkSettings::default()).unwrap();
        shell::set_http_client(cx, shared);
    });

    let spans = yard_log_capture::capture_logs_on_all_threads(|trace| {
        let after = futures::executor::block_on(early.get(&url, AsyncBody::empty(), true))
            .expect("early handle taken before set_http_client must work once the client is set");
        assert_eq!(after.status(), StatusCode::OK);
        let body = futures::executor::block_on(read_limited(after, 1024)).unwrap();
        assert_eq!(body, b"shell-ok");
        assert_eq!(server.hits.load(Ordering::SeqCst), 1);

        trace
            .groups()
            .into_iter()
            .filter(|g| g.target.starts_with("yard_http"))
            .collect::<Vec<_>>()
    });
    assert!(
        spans.iter().any(|s| s.name == "http-request"
            && s.fields
                .get("caller")
                .is_some_and(|v| v.trim_matches('"') == "notes")),
        "early handle must keep extension caller tag after set_http_client: {spans:#?}"
    );

    app.quit();
    app.run_until_parked();
}
