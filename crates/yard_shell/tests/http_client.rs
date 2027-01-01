//! After `set_http_client`, `Extension::http_client` performs requests through the shared
//! client and tags each request with the extension's name in `http-request{caller, method, host}`.

use gpui::TestAppContext;
use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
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
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl LocalServer {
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
                        b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\nConnection: close\r\n\r\nshell-ok",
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
fn extension_http_client_works_and_tags_caller_with_extension_name(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let server = LocalServer::start();
    let app = cx.new_app();
    let (notes, reader) = app.update(move |cx| {
        let shared = HttpClient::new("ShellTest/1.0", &NetworkSettings::default()).unwrap();
        shell::set_http_client(cx, shared);
        let notes = shell::Extension::new(cx, "notes").unwrap();
        let reader = shell::Extension::new(cx, "reader").unwrap();
        (notes, reader)
    });

    let notes_http = app.read(move |cx| notes.http_client(cx));
    let reader_http = app.read(move |cx| reader.http_client(cx));
    let url = format!("http://{}/items", server.addr);

    let spans = yard_log_capture::capture_logs_on_all_threads(|trace| {
        let resp =
            futures::executor::block_on(notes_http.get(&url, AsyncBody::empty(), true)).unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = futures::executor::block_on(read_limited(resp, 1024)).unwrap();
        assert_eq!(body, b"shell-ok");

        let resp2 =
            futures::executor::block_on(reader_http.get(&url, AsyncBody::empty(), true)).unwrap();
        assert_eq!(resp2.status(), StatusCode::OK);
        let body2 = futures::executor::block_on(read_limited(resp2, 1024)).unwrap();
        assert_eq!(body2, b"shell-ok");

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
        "expected `http-request` tagged with `caller=notes`: {spans:#?}"
    );
    assert!(
        spans.iter().any(|s| s.name == "http-request"
            && s.fields
                .get("caller")
                .is_some_and(|v| v.trim_matches('"') == "reader")),
        "expected `http-request` tagged with `caller=reader`: {spans:#?}"
    );

    app.quit();
    app.run_until_parked();
}
