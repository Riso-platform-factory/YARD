#[path = "support/image_remote.rs"]
#[allow(dead_code)]
mod remote;
#[path = "support/image.rs"]
#[allow(dead_code)]
mod support;

use remote::{Clock, MIB, Remote, raster};
use std::{
    io::{BufRead, BufReader, ErrorKind, Write},
    net::TcpListener,
    thread,
    time::{Duration, Instant},
};
use yard_http::{
    HttpClient, NetworkSettings,
    http_client::{AsyncBody, HttpClient as _, HttpRequestExt, RedirectPolicy, Request, Response},
    read_limited,
};
use yard_ui::image::test_support::RemoteImageLimits;

#[test]
fn image_load_completes_a_real_http_round_trip_on_loopback() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let server = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(error)
                    if error.kind() == ErrorKind::WouldBlock && Instant::now() < deadline =>
                {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(error) => panic!("loopback image connection failed: {error}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        socket
            .set_write_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(&mut socket);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert_eq!(
            line,
            format!("GET http://{address}/image?variant=1 HTTP/1.1\r\n")
        );
        loop {
            line.clear();
            assert_ne!(reader.read_line(&mut line).unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            assert!(!line.to_ascii_lowercase().starts_with("cookie:"));
            assert!(!line.to_ascii_lowercase().starts_with("authorization:"));
        }
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            support::PNG.len(),
        ).unwrap();
        socket.write_all(support::PNG).unwrap();
    });

    // The client has no per-instance TLS root injection. Translate only at
    // the injected transport boundary; validation still sees HTTPS. An
    // explicit loopback proxy keeps all traffic off the environment's routes.
    let client = HttpClient::new(
        "ImageLoopback/1",
        &NetworkSettings {
            proxy: Some(format!("http://{address}")),
            ..Default::default()
        },
    )
    .unwrap();
    let mut remote = Remote::install(
        None,
        &Clock::default(),
        RemoteImageLimits::default(),
        move |req| {
            assert_eq!(req.uri().scheme_str(), Some("https"));
            assert_eq!(req.uri().authority().unwrap().as_str(), address.to_string());
            assert_eq!(
                req.uri().path_and_query().unwrap().as_str(),
                "/image?variant=1"
            );
            let request = Request::builder()
                .uri(format!(
                    "http://{address}{}",
                    req.uri().path_and_query().unwrap()
                ))
                .method(req.method().clone())
                .follow_redirects(RedirectPolicy::NoFollow)
                .timeout(Duration::from_secs(5))
                .body(req.into_body())
                .unwrap();
            // Finish the actual request and body on the HTTP runtime, then return
            // its response to the deterministic GPUI test executor.
            let result: gpui::Result<Response<AsyncBody>> = futures::executor::block_on(async {
                let (parts, body) = client.send(request).await?.into_parts();
                let mut response = Response::from_parts(parts, AsyncBody::empty());
                let bytes = read_limited(Response::new(body), 8 * MIB).await?;
                *response.body_mut() = bytes.into();
                Ok(response)
            });
            Box::pin(async move { result })
        },
    );
    let paint = remote.show(&format!("https://{address}/image?variant=1#local"));
    server.join().unwrap();
    raster(paint);
}
