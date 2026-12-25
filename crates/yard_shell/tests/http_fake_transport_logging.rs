//! YARD#21: injected HTTP transport reaches an extension without loopback I/O.
//! capture_trace owns the binary's subscriber and serializes its captures.

use gpui::{App, Global, TestAppContext};
use std::sync::{Arc, Mutex};
use yard_shell::yard_http::http_client::{
    AsyncBody, FakeHttpClient, HttpClient as _, Response, StatusCode,
};
use yard_shell::{
    Extension,
    yard_http::{HttpClient, NetworkSettings, read_limited},
};
use yard_test::{TestApp, capture_trace};

yard_test::install_before_main!();

type Requests = Arc<Mutex<Vec<(String, String)>>>;
struct Handle(Extension);
impl Global for Handle {}
fn init(cx: &mut App, extension: &Extension) {
    cx.set_global(Handle(extension.clone()));
}

#[gpui::test]
fn fake_transport_preserves_extension_tags_user_agent_body_and_scheme_policy(
    cx: &mut TestAppContext,
) {
    let requests: Requests = Arc::new(Mutex::new(Vec::new()));
    let seen = requests.clone();
    let transport = FakeHttpClient::create(move |request| {
        seen.lock().unwrap().push((
            request.uri().to_string(),
            request
                .headers()
                .get("user-agent")
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned(),
        ));
        async {
            Ok(Response::builder()
                .status(200)
                .body(AsyncBody::from("fake streamed body"))
                .unwrap())
        }
    });
    let client =
        HttpClient::with_transport("fake-agent/1", &NetworkSettings::default(), transport).unwrap();
    let _app = TestApp::builder()
        .http_client(client)
        .extension("fake-network", init)
        .boot(cx);
    let client = cx.read(|cx| cx.global::<Handle>().0.http_client(cx));
    capture_trace(|trace| {
        futures::executor::block_on(async {
            let response = client
                .get("https://fake.invalid/fixture", AsyncBody::empty(), false)
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(
                read_limited(response, 1024).await.unwrap(),
                b"fake streamed body"
            );
            let refused = client
                .get("file:///private/fixture", AsyncBody::empty(), false)
                .await;
            assert!(
                refused.is_err(),
                "injection must preserve URL scheme policy"
            );
        });
        assert_eq!(
            *requests.lock().unwrap(),
            vec![(
                "https://fake.invalid/fixture".to_owned(),
                "fake-agent/1".to_owned()
            )]
        );
        let groups = trace.groups();
        assert!(
            groups.iter().any(|group| group.name == "http-request"
                && group.fields.get("caller").map(String::as_str) == Some("fake-network")),
            "{groups:#?}"
        );
    });
}
