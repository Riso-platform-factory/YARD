use crate::support::Fixture;
use futures::future::BoxFuture;
use gpui::{IntoElement, ParentElement, div};
use std::{
    collections::VecDeque,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};
use yard_http::http_client::{
    AsyncBody, Method, RedirectPolicy, Request, RequestTimeout, Response,
};
use yard_ui::{
    Image, ImageSource,
    image::test_support::{Paint, RemoteImageLimits, install_remote_images_for_test},
};

pub const URL: &str = "https://image-origin-secret.invalid/private-image?token=private-query";
pub const MIB: usize = 1024 * 1024;
pub const DAY: Duration = Duration::from_secs(86_400);
pub type Reply = BoxFuture<'static, gpui::Result<Response<AsyncBody>>>;

#[derive(Debug)]
pub struct Hit {
    pub url: String,
    pub timeout: Duration,
}

#[derive(Clone, Default)]
pub struct Script(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    hits: Vec<Hit>,
    replies: VecDeque<Reply>,
}

impl Script {
    pub fn enqueue(&self, reply: Reply) {
        self.0.lock().unwrap().replies.push_back(reply);
    }

    pub fn respond(&self, response: Response<AsyncBody>) {
        self.enqueue(Box::pin(async move { Ok(response) }));
    }

    pub fn offline(&self) {
        self.enqueue(Box::pin(async {
            Err(std::io::Error::other("private-transport-error").into())
        }));
    }

    pub fn send(&self, request: Request<AsyncBody>) -> Reply {
        assert_eq!(request.method(), Method::GET);
        assert!(matches!(
            &request.body().0,
            yard_http::http_client::Inner::Empty
        ));
        assert!(request.headers().is_empty(), "{:?}", request.headers());
        assert_eq!(
            request.extensions().get::<RedirectPolicy>(),
            Some(&RedirectPolicy::NoFollow)
        );
        let timeout = request.extensions().get::<RequestTimeout>().unwrap().0;
        let mut state = self.0.lock().unwrap();
        state.hits.push(Hit {
            url: request.uri().to_string(),
            timeout,
        });
        state
            .replies
            .pop_front()
            .unwrap_or_else(|| panic!("unexpected image request to {}", request.uri()))
    }

    pub fn hits(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap()
            .hits
            .iter()
            .map(|hit| hit.url.clone())
            .collect()
    }

    pub fn timeouts(&self) -> Vec<Duration> {
        self.0
            .lock()
            .unwrap()
            .hits
            .iter()
            .map(|hit| hit.timeout)
            .collect()
    }
}

pub fn response(status: u16, mime: &str, body: &[u8]) -> Response<AsyncBody> {
    Response::builder()
        .status(status)
        .header("content-type", mime)
        .body(AsyncBody::from(body.to_vec()))
        .unwrap()
}

pub fn png() -> Response<AsyncBody> {
    response(200, "image/png", crate::support::PNG)
}

pub fn cached_as(directive: &str) -> Response<AsyncBody> {
    let mut reply = png();
    reply
        .headers_mut()
        .insert("cache-control", directive.parse().unwrap());
    reply
}

pub fn redirect(location: &str) -> Response<AsyncBody> {
    Response::builder()
        .status(302)
        .header("location", location)
        .body(AsyncBody::empty())
        .unwrap()
}

#[derive(Clone)]
pub struct Clock(Arc<Mutex<SystemTime>>);

impl Default for Clock {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(SystemTime::UNIX_EPOCH + DAY * 20_000)))
    }
}

pub struct Remote {
    pub fixture: Fixture,
    clock: Clock,
}

impl Remote {
    pub fn new(cache: Option<&Path>, script: &Script, clock: &Clock) -> Self {
        let script = script.clone();
        Self::install(cache, clock, RemoteImageLimits::default(), move |req| {
            script.send(req)
        })
    }

    pub fn install(
        cache: Option<&Path>,
        clock: &Clock,
        limits: RemoteImageLimits,
        transport: impl Fn(Request<AsyncBody>) -> Reply + Send + Sync + 'static,
    ) -> Self {
        let mut fixture = Fixture::new(Box::new(|_, _| div().into_any_element()));
        let time = clock.0.clone();
        fixture.cx.update(|cx| {
            install_remote_images_for_test(
                cx,
                cache.map(Path::to_owned),
                Arc::new(transport),
                Arc::new(move || *time.lock().unwrap()),
                limits,
            );
        });
        Self {
            fixture,
            clock: clock.clone(),
        }
    }

    pub fn show(&mut self, url: &str) -> Paint {
        self.show_pair(url, None);
        self.fixture.snapshot("remote").paint
    }

    pub fn show_pair(&mut self, url: &str, second: Option<&str>) {
        let url = url.to_owned();
        let second = second.map(str::to_owned);
        self.fixture.replace(Box::new(move |_, _| {
            let mut row = div().child(image(&url, "remote"));
            if let Some(second) = &second {
                row = row.child(image(second, "other"));
            }
            row.into_any_element()
        }));
        self.fixture.settle();
    }

    pub fn advance(&mut self, elapsed: Duration) {
        *self.clock.0.lock().unwrap() += elapsed;
        self.fixture.advance(elapsed);
    }
}

fn image(url: &str, id: &'static str) -> Image {
    Image::new(ImageSource::Url(url.to_owned().into()))
        .decorative()
        .id(id)
}

pub fn raster(paint: Paint) {
    assert!(matches!(paint, Paint::Raster { .. }), "{paint:?}");
}

pub fn fallback(paint: Paint) {
    assert!(matches!(paint, Paint::Fallback), "{paint:?}");
}

pub fn entries(root: &Path) -> Vec<PathBuf> {
    match fs::read_dir(root.join("images/v1")) {
        Ok(entries) => entries.map(|entry| entry.unwrap().path()).collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => panic!("{error}"),
    }
}
