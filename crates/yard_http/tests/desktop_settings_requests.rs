//! End-to-end Linux desktop proxy discovery sharing across HTTP requests,
//! redirects, SSE opens, and `ignore-hosts` exceptions.
//!
//! Each case runs in an isolated child process with `XDG_CURRENT_DESKTOP=GNOME`,
//! no proxy environment variables, empty `XDG_CONFIG_HOME`/`HOME`, and a `PATH`
//! containing only a fake `gsettings` script that records every invocation.
#![cfg(all(target_os = "linux", feature = "test-support"))]

#[path = "support/websocket.rs"]
#[allow(dead_code)]
mod support;
#[path = "support/websocket_tls.rs"]
#[allow(dead_code)]
mod tls_support;

use std::{
    fs,
    io::{self, Write},
    net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc, Barrier, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use support::{WsServer, block_on, read_http_request, write_http_response};
use tls_support::{TEST_ROOT_CA_DER, TlsWsServer};
use yard_http::{
    EventStreamError, EventStreamOptions, HttpClient, NetworkSettings,
    http_client::{AsyncBody, HttpClient as _, StatusCode},
    read_limited,
};

const CASE_ENV: &str = "YARD_TEST_DESKTOP_SETTINGS_REQUESTS_CASE";
const DIR_ENV: &str = "YARD_TEST_DESKTOP_SETTINGS_REQUESTS_DIR";
const TEST_NAME: &str = "gnome_requests_share_one_read_and_do_not_keep_failures";
const CACHE_TTL: Duration = Duration::from_secs(5);
const MAX_SHARED_ROUNDS: usize = 5;
const SLOW_ROUND: &str = "YARD_TEST_SLOW_ROUND";
const PROXY_ENV_VARS: &[&str] = &[
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
    "REQUEST_METHOD",
];

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "yard-desktop-settings-requests-{}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(path.join("bin")).unwrap();
        fs::create_dir_all(path.join("config")).unwrap();
        Self(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Origin bound to one shared port on every address that `localhost` resolves to.
struct LocalhostOrigin {
    port: u16,
    hits: Arc<AtomicUsize>,
    addrs: Vec<SocketAddr>,
    stop: Arc<AtomicBool>,
    handles: Vec<JoinHandle<()>>,
}

impl LocalhostOrigin {
    fn start(body: &'static [u8]) -> Self {
        let mut ips: Vec<IpAddr> = Vec::new();
        for addr in ("localhost", 0)
            .to_socket_addrs()
            .expect("localhost must resolve")
        {
            if !ips.contains(&addr.ip()) {
                ips.push(addr.ip());
            }
        }
        assert!(!ips.is_empty(), "localhost resolved to no addresses");

        let listeners = (0..16)
            .find_map(|_| {
                let first = TcpListener::bind(SocketAddr::new(ips[0], 0)).unwrap();
                let port = first.local_addr().unwrap().port();
                let mut listeners = vec![first];
                for &ip in &ips[1..] {
                    match TcpListener::bind(SocketAddr::new(ip, port)) {
                        Ok(listener) => listeners.push(listener),
                        Err(_) => return None,
                    }
                }
                Some(listeners)
            })
            .expect("could not bind a shared port across all resolved localhost addresses");

        let addrs: Vec<SocketAddr> = listeners.iter().map(|l| l.local_addr().unwrap()).collect();
        let port = addrs[0].port();
        let hits = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let mut handles = Vec::with_capacity(listeners.len());
        for listener in listeners {
            let hits_thread = Arc::clone(&hits);
            let stop_thread = Arc::clone(&stop);
            handles.push(thread::spawn(move || {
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
                    let hits_conn = Arc::clone(&hits_thread);
                    thread::spawn(move || {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                        if read_http_request(&mut stream).is_some() {
                            hits_conn.fetch_add(1, Ordering::SeqCst);
                            write_http_response(&mut stream, "200 OK", &[], body);
                        }
                    });
                }
            }));
        }
        Self {
            port,
            hits,
            addrs,
            stop,
            handles,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://localhost:{}{path}", self.port)
    }
}

impl Drop for LocalhostOrigin {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for &addr in &self.addrs {
            let _ = TcpStream::connect(addr);
        }
        for handle in self.handles.drain(..) {
            let _ = handle.join();
        }
    }
}

fn relay_bidirectional(mut client: TcpStream, upstream: TcpStream) -> io::Result<()> {
    let mut client_read = client.try_clone()?;
    let mut upstream_write = upstream.try_clone()?;
    let relay = thread::spawn(move || {
        let _ = io::copy(&mut client_read, &mut upstream_write);
        let _ = upstream_write.shutdown(Shutdown::Write);
    });
    let mut upstream_read = upstream;
    let _ = io::copy(&mut upstream_read, &mut client);
    let _ = client.shutdown(Shutdown::Write);
    let _ = relay.join();
    Ok(())
}

/// Loopback HTTP proxy handling both absolute-form HTTP requests and `CONNECT` tunnels.
struct DesktopProxy {
    addr: SocketAddr,
    hits: Arc<AtomicUsize>,
    seen_targets: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl DesktopProxy {
    fn start(redirect_location: String) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let seen_targets = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let hits_thread = Arc::clone(&hits);
        let seen_thread = Arc::clone(&seen_targets);
        let stop_thread = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            for incoming in listener.incoming() {
                if stop_thread.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(mut client) = incoming else {
                    break;
                };
                if stop_thread.load(Ordering::Relaxed) {
                    break;
                }
                let hits_conn = Arc::clone(&hits_thread);
                let seen_conn = Arc::clone(&seen_thread);
                let redirect_location = redirect_location.clone();
                thread::spawn(move || {
                    let _ = client.set_read_timeout(Some(Duration::from_secs(5)));
                    let _ = client.set_write_timeout(Some(Duration::from_secs(5)));
                    let Some(req) = read_http_request(&mut client) else {
                        return;
                    };
                    hits_conn.fetch_add(1, Ordering::SeqCst);
                    if req.method == "CONNECT" {
                        seen_conn.lock().unwrap().push(req.request_line.clone());
                        let Ok(upstream) = TcpStream::connect(&req.target) else {
                            write_http_response(&mut client, "502 Bad Gateway", &[], b"");
                            return;
                        };
                        let _ = client.set_read_timeout(None);
                        let _ = upstream.set_read_timeout(None);
                        if client
                            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                            .is_ok()
                            && client.flush().is_ok()
                        {
                            let _ = relay_bidirectional(client, upstream);
                        }
                        return;
                    }
                    seen_conn.lock().unwrap().push(req.target.clone());
                    if req.target.ends_with("/redirect") {
                        write_http_response(
                            &mut client,
                            "302 Found",
                            &[("Location", redirect_location.as_str())],
                            b"",
                        );
                    } else if req.target.ends_with("/landed") {
                        write_http_response(&mut client, "200 OK", &[], b"landed-via-proxy");
                    } else {
                        write_http_response(&mut client, "200 OK", &[], b"via-proxy");
                    }
                });
            }
        });
        Self {
            addr,
            hits,
            seen_targets,
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for DesktopProxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn tls_sse_origin() -> TlsWsServer {
    TlsWsServer::start_with_alpn(vec![b"http/1.1".to_vec()], |_req, stream| {
        write_http_response(
            stream,
            "200 OK",
            &[("Content-Type", "text/event-stream")],
            b"data: via-proxy\n\n",
        );
    })
}

fn sh_quote(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', "'\\''"))
}

fn write_gsettings_script(dir: &Path, proxy_port: u16, calls_path: &Path, fail_flag: &Path) {
    let script = format!(
        "#!/bin/sh\n\
         [ \"$#\" = 2 ] && [ \"$1\" = list-recursively ] && [ \"$2\" = org.gnome.system.proxy ] && [ \"$LC_ALL\" = C ] || {{ echo 'unexpected call' >&2; exit 64; }}\n\
         echo call >> {}\n\
         if [ -f {} ]; then\n\
             echo 'dconf: unable to open settings' >&2\n\
             exit 1\n\
         fi\n\
         printf '%s\\n' \\\n\
             \"org.gnome.system.proxy mode 'manual'\" \\\n\
             \"org.gnome.system.proxy use-same-proxy false\" \\\n\
             \"org.gnome.system.proxy ignore-hosts ['localhost']\" \\\n\
             \"org.gnome.system.proxy.http host '127.0.0.1'\" \\\n\
             \"org.gnome.system.proxy.http port {proxy_port}\"\n",
        sh_quote(calls_path),
        sh_quote(fail_flag),
    );
    let path = dir.join("bin").join("gsettings");
    fs::write(&path, script).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn call_count(calls_path: &Path) -> usize {
    match fs::read_to_string(calls_path) {
        Ok(text) => text.lines().count(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
        Err(error) => panic!("cannot read calls file: {error}"),
    }
}

fn get_body(client: &HttpClient, url: &str) -> anyhow::Result<Vec<u8>> {
    let response = block_on(client.get(url, AsyncBody::empty(), true))?;
    assert_eq!(response.status(), StatusCode::OK);
    block_on(read_limited(response, 4096))
}

fn shared_child(dir: &Path) {
    let calls_path = dir.join("calls");
    let fail_flag = dir.join("fail");
    let proxied_origin = WsServer::start(|_, stream| {
        write_http_response(stream, "200 OK", &[], b"direct-proxied-origin");
    });
    let sse_origin = tls_sse_origin();
    let direct_origin = LocalhostOrigin::start(b"direct-localhost");
    let proxy = DesktopProxy::start(proxied_origin.http_url("/landed"));
    write_gsettings_script(dir, proxy.addr.port(), &calls_path, &fail_flag);

    let client = HttpClient::new("DesktopSettingsShared/1.0", &NetworkSettings::default())
        .unwrap()
        .with_stream_root_for_test(TEST_ROOT_CA_DER);
    let concurrent_gets = 4usize;
    let barrier = Arc::new(Barrier::new(concurrent_gets + 3));
    let mut handles = Vec::new();
    let started = Instant::now();

    for index in 0..concurrent_gets {
        let client = client.clone();
        let barrier = Arc::clone(&barrier);
        let url = proxied_origin.http_url(&format!("/item/{index}"));
        handles.push(thread::spawn(move || {
            barrier.wait();
            let body = get_body(&client, &url).unwrap();
            assert_eq!(body, b"via-proxy");
        }));
    }

    {
        let client = client.clone();
        let barrier = Arc::clone(&barrier);
        let url = proxied_origin.http_url("/redirect");
        handles.push(thread::spawn(move || {
            barrier.wait();
            let body = get_body(&client, &url).unwrap();
            assert_eq!(body, b"landed-via-proxy");
        }));
    }

    {
        let client = client.clone();
        let barrier = Arc::clone(&barrier);
        let url = sse_origin.https_url("/events");
        handles.push(thread::spawn(move || {
            barrier.wait();
            let stream = block_on(client.open_event_stream(EventStreamOptions::new(url)))
                .expect("SSE open must succeed through the desktop proxy");
            drop(stream);
        }));
    }

    {
        let client = client.clone();
        let barrier = Arc::clone(&barrier);
        let url = direct_origin.url("/direct");
        handles.push(thread::spawn(move || {
            barrier.wait();
            let body = get_body(&client, &url).unwrap();
            assert_eq!(body, b"direct-localhost");
        }));
    }

    for handle in handles {
        handle.join().unwrap();
    }

    if started.elapsed() >= CACHE_TTL {
        println!("{SLOW_ROUND}");
        return;
    }

    assert_eq!(
        call_count(&calls_path),
        1,
        "concurrent requests, redirect hop, SSE open, and ignore-hosts request must share one gsettings read"
    );
    assert_eq!(
        proxied_origin.hits.load(Ordering::SeqCst),
        0,
        "loopback address outside ignore-hosts must go through the proxy"
    );
    assert_eq!(
        sse_origin.tcp_accepts.load(Ordering::SeqCst),
        1,
        "SSE origin must be reached once through the proxy tunnel"
    );
    assert_eq!(
        direct_origin.hits.load(Ordering::SeqCst),
        1,
        "address matching ignore-hosts must go direct"
    );

    let seen = proxy.seen_targets.lock().unwrap();
    let expected = [
        proxied_origin.http_url("/item/0"),
        proxied_origin.http_url("/item/1"),
        proxied_origin.http_url("/item/2"),
        proxied_origin.http_url("/item/3"),
        proxied_origin.http_url("/redirect"),
        proxied_origin.http_url("/landed"),
        format!("CONNECT {} HTTP/1.1", sse_origin.addr),
    ];
    assert_eq!(
        proxy.hits.load(Ordering::SeqCst),
        expected.len(),
        "every proxied request must hit the proxy: {seen:?}"
    );
    for target in expected {
        assert!(
            seen.iter().any(|entry| entry == &target),
            "missing proxied target {target} in {seen:?}"
        );
    }
}

fn failure_child(dir: &Path) {
    let calls_path = dir.join("calls");
    let fail_flag = dir.join("fail");
    let proxied_origin = WsServer::start(|_, stream| {
        write_http_response(stream, "200 OK", &[], b"direct-proxied-origin");
    });
    let sse_origin = tls_sse_origin();
    let proxy = DesktopProxy::start(proxied_origin.http_url("/landed"));
    write_gsettings_script(dir, proxy.addr.port(), &calls_path, &fail_flag);
    fs::write(&fail_flag, b"fail").unwrap();

    let client = HttpClient::new("DesktopSettingsFailure/1.0", &NetworkSettings::default())
        .unwrap()
        .with_stream_root_for_test(TEST_ROOT_CA_DER);

    for path in ["/fail-1", "/fail-2"] {
        let error = get_body(&client, &proxied_origin.http_url(path))
            .expect_err("failed gsettings must fail requests closed");
        let message = error.to_string().to_ascii_lowercase();
        assert!(
            message.contains("gsettings failed") && message.contains("set network.proxy"),
            "unexpected failure message for {path}: {message}"
        );
    }

    let sse_error = block_on(
        client.open_event_stream(EventStreamOptions::new(sse_origin.https_url("/fail-sse"))),
    )
    .expect_err("failed gsettings must fail SSE open closed");
    assert_eq!(sse_error, EventStreamError::Proxy);

    assert_eq!(proxied_origin.hits.load(Ordering::SeqCst), 0);
    assert_eq!(sse_origin.tcp_accepts.load(Ordering::SeqCst), 0);
    assert_eq!(proxy.hits.load(Ordering::SeqCst), 0);
    assert_eq!(
        call_count(&calls_path),
        3,
        "a failed gsettings read must not be kept for later requests"
    );

    fs::remove_file(&fail_flag).unwrap();

    let body = get_body(&client, &proxied_origin.http_url("/recovered"))
        .expect("next request must succeed once gsettings works again");
    assert_eq!(body, b"via-proxy");
    assert_eq!(proxied_origin.hits.load(Ordering::SeqCst), 0);
    assert_eq!(sse_origin.tcp_accepts.load(Ordering::SeqCst), 0);
    assert_eq!(proxy.hits.load(Ordering::SeqCst), 1);
    assert_eq!(call_count(&calls_path), 4);
}

#[test]
fn gnome_requests_share_one_read_and_do_not_keep_failures() {
    let Some(case) = std::env::var_os(CASE_ENV) else {
        let run_case = |case: &str, folder_name: &str| {
            let folder = Folder::new(folder_name);
            let mut command = Command::new(std::env::current_exe().unwrap());
            command
                .args(["--exact", TEST_NAME, "--nocapture"])
                .env(CASE_ENV, case)
                .env(DIR_ENV, &folder.0)
                .env("XDG_CURRENT_DESKTOP", "GNOME")
                .env("XDG_CONFIG_HOME", folder.0.join("config"))
                .env("HOME", folder.0.join("config"))
                .env("PATH", folder.0.join("bin"));
            for var in PROXY_ENV_VARS {
                command.env_remove(var);
            }
            command.output().unwrap()
        };

        let mut failures = Vec::new();
        let mut shared_too_slow = true;
        for round in 0..MAX_SHARED_ROUNDS {
            let output = run_case("shared", &format!("shared-{round}"));
            let stdout = String::from_utf8_lossy(&output.stdout);
            if !output.status.success() {
                failures.push(format!(
                    "shared: {stdout}{}",
                    String::from_utf8_lossy(&output.stderr)
                ));
                shared_too_slow = false;
                break;
            }
            if !stdout.lines().any(|line| line.ends_with(SLOW_ROUND)) {
                shared_too_slow = false;
                break;
            }
        }
        if shared_too_slow {
            failures.push(format!(
                "shared: machine was too slow to run all seven requests within {CACHE_TTL:?} in {MAX_SHARED_ROUNDS} rounds"
            ));
        }

        let output = run_case("failure", "failure");
        if !output.status.success() {
            failures.push(format!(
                "failure: {}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
        return;
    };

    let dir = PathBuf::from(std::env::var_os(DIR_ENV).expect("child directory"));
    match case.to_str() {
        Some("shared") => shared_child(&dir),
        Some("failure") => failure_child(&dir),
        other => panic!("unknown child case: {other:?}"),
    }
}
