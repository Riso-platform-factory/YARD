//! An injected transport must survive the boot-time network settings observer.
use gpui::{App, Global, TestAppContext};
use std::sync::{Arc, Mutex};
use yard_shell::yard_http::http_client::{AsyncBody, FakeHttpClient, HttpClient as _, Response};
use yard_shell::{
    Extension,
    yard_http::{HttpClient, NetworkSettings, read_limited},
};
use yard_test::TestApp;

type Requests = Arc<Mutex<Vec<String>>>;
struct Handle(Extension);
impl Global for Handle {}
fn init(cx: &mut App, extension: &Extension) {
    cx.set_global(Handle(extension.clone()));
}

#[gpui::test]
fn settings_reload_keeps_the_boot_injected_transport(cx: &mut TestAppContext) {
    let requests: Requests = Arc::new(Mutex::new(Vec::new()));
    let seen = requests.clone();
    let transport = FakeHttpClient::create(move |request| {
        seen.lock().unwrap().push(request.uri().to_string());
        async {
            Ok(Response::builder()
                .status(200)
                .body(AsyncBody::from("fake after reload"))
                .unwrap())
        }
    });
    let client =
        HttpClient::with_transport("reload-test/1", &NetworkSettings::default(), transport)
            .unwrap();
    let app = TestApp::builder()
        .http_client(client)
        .extension("reload-network", init)
        .boot(cx);
    // Keep any regression local and fail immediately rather than contacting an external host.
    app.write_settings(
        cx,
        serde_json::json!({"network": {"proxy": "http://127.0.0.1:1"}}),
    );
    cx.read(|cx| {
        assert_eq!(
            yard_settings::get::<NetworkSettings>(cx).proxy.as_deref(),
            Some("http://127.0.0.1:1")
        )
    });
    let client = cx.read(|cx| cx.global::<Handle>().0.http_client(cx));
    futures::executor::block_on(async {
        let response = client
            .get("http://127.0.0.1:0/fake", AsyncBody::empty(), false)
            .await;
        assert_eq!(
            *requests.lock().unwrap(),
            ["http://127.0.0.1:0/fake"],
            "settings reload discarded the fake transport"
        );
        assert_eq!(
            read_limited(response.unwrap(), 1024).await.unwrap(),
            b"fake after reload"
        );
    });
}
