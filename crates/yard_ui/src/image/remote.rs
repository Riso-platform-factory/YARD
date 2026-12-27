mod disk;

use super::decode::{Failure as DecodeFailure, Job};
use gpui::{App, BackgroundExecutor, Global, RenderImage};
use image::ImageFormat;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    future::{Future, poll_fn},
    path::PathBuf,
    pin::{Pin, pin},
    sync::{Arc, Mutex},
    task::Poll,
    time::{Duration, SystemTime},
};
use tracing::Instrument;
use yard_http::{
    HttpClient,
    http_client::{
        AsyncBody, HttpClient as _, HttpRequestExt, RedirectPolicy, Request, Response, StatusCode,
        Url,
        http::{HeaderMap, header},
    },
    read_limited,
};

const MAX_URL_BYTES: usize = 8 * 1024;
const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;
const MAX_REDIRECTS: usize = 5;
const TIMEOUT: Duration = Duration::from_secs(15);
const DEFAULT_FRESHNESS: Duration = Duration::from_secs(86_400);
const STALE_GRACE: Duration = Duration::from_secs(7 * 86_400);

pub type RemoteTransport = Arc<
    dyn Fn(
            Request<AsyncBody>,
        ) -> Pin<Box<dyn Future<Output = gpui::Result<Response<AsyncBody>>> + Send>>
        + Send
        + Sync,
>;

#[derive(Clone, Copy)]
pub struct RemoteImageLimits {
    pub disk_bytes: usize,
    pub memory_bytes: usize,
}

impl Default for RemoteImageLimits {
    fn default() -> Self {
        Self {
            disk_bytes: 128 * 1024 * 1024,
            memory_bytes: 64 * 1024 * 1024,
        }
    }
}

/// Installs the application's shared HTTP client for HTTPS images. When a cache
/// folder is provided, the image loader creates its own subdirectory on demand.
pub fn install_remote_images(cx: &mut App, client: HttpClient, cache_dir: Option<PathBuf>) {
    RemoteImages::install(
        cx,
        cache_dir,
        Arc::new(move |request| client.send(request)),
        Arc::new(SystemTime::now),
        RemoteImageLimits::default(),
    );
}

#[derive(Clone)]
pub(super) struct RemoteImages(Arc<Settings>);

impl Global for RemoteImages {}

struct Settings {
    transport: RemoteTransport,
    clock: Arc<dyn Fn() -> SystemTime + Send + Sync>,
    disk: Option<disk::Cache>,
    memory: Mutex<Memory>,
    memory_bytes: usize,
}

#[derive(Default)]
struct Memory {
    entries: HashMap<String, Decoded>,
    bytes: usize,
    next_use: u64,
}

struct Decoded {
    image: Arc<RenderImage>,
    fresh_until: SystemTime,
    bytes: usize,
    last_use: u64,
}

impl Memory {
    fn get(&mut self, key: &str, now: SystemTime) -> Option<Arc<RenderImage>> {
        let entry = self.entries.get_mut(key)?;
        if now >= entry.fresh_until {
            self.remove(key);
            return None;
        }
        entry.last_use = self.next_use;
        self.next_use += 1;
        Some(entry.image.clone())
    }

    fn remove(&mut self, key: &str) {
        if let Some(entry) = self.entries.remove(key) {
            self.bytes -= entry.bytes;
        }
    }

    fn insert(
        &mut self,
        key: String,
        image: Arc<RenderImage>,
        fresh_until: SystemTime,
        max: usize,
    ) {
        let bytes = image.as_bytes(0).map_or(0, <[u8]>::len);
        if bytes > max {
            return;
        }
        self.remove(&key);
        while self.bytes > max - bytes {
            let oldest = self.entries.iter().min_by_key(|(_, entry)| entry.last_use);
            let key = oldest.expect("nonempty cache with bytes").0.clone();
            self.remove(&key);
        }
        self.entries.insert(
            key,
            Decoded {
                image,
                fresh_until,
                bytes,
                last_use: self.next_use,
            },
        );
        self.next_use += 1;
        self.bytes += bytes;
    }
}

impl RemoteImages {
    pub(super) fn install(
        cx: &mut App,
        cache_dir: Option<PathBuf>,
        transport: RemoteTransport,
        clock: Arc<dyn Fn() -> SystemTime + Send + Sync>,
        limits: RemoteImageLimits,
    ) {
        cx.set_global(Self(Arc::new(Settings {
            transport,
            clock,
            // Raise the folder version if the anonymous GET ever sends different
            // request headers. Named Vary fields currently share one representation.
            disk: cache_dir
                .map(|root| disk::Cache::new(root.join("images").join("v1"), limits.disk_bytes)),
            memory: Mutex::default(),
            memory_bytes: limits.memory_bytes,
        })));
    }

    pub(super) fn cached(
        &self,
        url: &Url,
        executor: &BackgroundExecutor,
        source: &super::ImageSource,
    ) -> Option<Arc<RenderImage>> {
        let settings = &self.0;
        let key = format!("{:x}", Sha256::digest(url.as_str()));
        let now = (settings.clock)();
        let image = settings.memory.lock().unwrap().get(&key, now)?;
        let _span = Job::span(source).entered();
        if settings.disk.is_some() {
            let remote = self.clone();
            executor
                .spawn(
                    async move {
                        if let Some(disk) = &remote.0.disk {
                            disk.touch(&key, now);
                        }
                    }
                    .in_current_span(),
                )
                .detach();
        }
        tracing::debug!(result = "cached", "image load finished");
        Some(image)
    }

    async fn load(
        &self,
        url: Url,
        job: &Job,
        transport: Option<&RemoteTransport>,
    ) -> Result<Loaded, Failure> {
        let key = format!("{:x}", Sha256::digest(url.as_str()));
        let settings = &self.0;
        let disk_entry = if let Some(cache) = &settings.disk {
            let _read = job.slots.reads.acquire().await;
            cache.read(&key)
        } else {
            None
        };
        let now = (settings.clock)();
        let disk_entry = disk_entry.filter(|entry| now >= entry.times.stored);
        if let Some(entry) = &disk_entry
            && now < entry.times.fresh_until
            && let Some(image) = decode_entry(job, entry).await
        {
            if let Some(disk) = &settings.disk {
                disk.touch(&key, (settings.clock)());
            }
            self.remember(key, &image, entry.times);
            return Ok(Loaded {
                image,
                result: "cached",
            });
        }

        let transport = transport.unwrap_or(&settings.transport);
        let response = {
            let _request = job.slots.network.acquire().await;
            fetch(transport, url, &job.executor, &*settings.clock).await
        };
        match response {
            Ok(download) => {
                let times = download.times;
                if times.is_none()
                    && let Some(cache) = &settings.disk
                {
                    cache.remove(&key);
                }
                let image = job
                    .decode_raster(&download.bytes, download.format)
                    .await
                    .map_err(Failure::Decode)?;
                if let Some(times) = times {
                    if let Some(cache) = &settings.disk {
                        cache
                            .write(&key, &download.bytes, times, job.probe.as_ref(), job.ticket)
                            .await;
                    }
                    self.remember(key, &image, times);
                }
                Ok(Loaded {
                    image,
                    result: "loaded",
                })
            }
            Err(error) => {
                if let Failure::Transient(reason) | Failure::ReportedNetwork(reason) = error
                    && let Some(entry) = disk_entry
                    && now >= entry.times.fresh_until
                    && (settings.clock)() < entry.times.stale_until
                    && let Some(image) = decode_entry(job, &entry).await
                    && (settings.clock)() < entry.times.stale_until
                {
                    if matches!(error, Failure::ReportedNetwork(_)) {
                        tracing::debug!(reason, "using a stale image");
                    } else {
                        log::warn!("using a stale image: {reason}");
                    }
                    if let Some(disk) = &settings.disk {
                        disk.touch(&key, (settings.clock)());
                    }
                    return Ok(Loaded {
                        image,
                        result: "stale",
                    });
                }
                Err(error)
            }
        }
    }

    fn remember(&self, key: String, image: &Arc<RenderImage>, times: Times) {
        if (self.0.clock)() < times.fresh_until {
            self.0.memory.lock().unwrap().insert(
                key,
                image.clone(),
                times.fresh_until,
                self.0.memory_bytes,
            );
        }
    }
}

async fn decode_entry(job: &Job, entry: &disk::Entry) -> Option<Arc<RenderImage>> {
    let result = match image::guess_format(&entry.bytes) {
        Ok(format) => job.decode_raster(&entry.bytes, format).await,
        Err(_) => Err(DecodeFailure::Failed("image format")),
    };
    match result {
        Ok(image) => return Some(image),
        Err(DecodeFailure::Refused(reason)) => tracing::info!(?reason, "cached image refused"),
        Err(DecodeFailure::Failed(reason)) => log::warn!("cached image decode failed: {reason}"),
    }
    None
}

struct Loaded {
    image: Arc<RenderImage>,
    result: &'static str,
}

pub(super) async fn load(
    job: &Job,
    remote: Option<RemoteImages>,
    url: Option<Url>,
    transport: Option<&RemoteTransport>,
) -> Option<Arc<RenderImage>> {
    if let Some(probe) = &job.probe {
        probe.before_load(job.ticket).await;
    }
    let result = match (url, remote) {
        (None, _) => Err(Failure::Refused("invalid image URL")),
        (Some(url), Some(remote)) => remote.load(url, job, transport).await,
        (Some(_), None) => Err(Failure::Failed("remote images have no HTTP client")),
    };
    let (image, result) = match result {
        Ok(loaded) => (Some(loaded.image), loaded.result),
        Err(Failure::Refused(reason)) => {
            tracing::info!(reason, "remote image refused");
            (None, "refused")
        }
        Err(Failure::Decode(DecodeFailure::Refused(reason))) => {
            tracing::info!(?reason, "remote image decode refused");
            if let Some(probe) = &job.probe {
                probe.record_refusal(reason);
            }
            (None, "refused")
        }
        Err(Failure::ReportedNetwork(reason)) => {
            tracing::debug!(reason, "remote image load failed");
            (None, "failed")
        }
        Err(
            Failure::Failed(reason)
            | Failure::Transient(reason)
            | Failure::Decode(DecodeFailure::Failed(reason)),
        ) => {
            log::warn!("remote image load failed: {reason}");
            (None, "failed")
        }
    };
    tracing::debug!(result, "image load finished");
    image
}

enum Failure {
    Refused(&'static str),
    Failed(&'static str),
    Transient(&'static str),
    // yard_http already wrote the diagnostic warning for this failure.
    ReportedNetwork(&'static str),
    Decode(DecodeFailure),
}

fn valid_url_text(text: &str) -> bool {
    text.len() <= MAX_URL_BYTES
        && text.trim() == text
        && !text.contains('\\')
        && !text.chars().any(char::is_control)
}

pub(super) fn parse_url(text: &str) -> Option<Url> {
    if !valid_url_text(text) {
        return None;
    }
    let (scheme, path) = text.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let authority = path.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let mut url = Url::parse(text).ok()?;
    url.set_fragment(None);
    (url.host().is_some() && url.as_str().len() <= MAX_URL_BYTES).then_some(url)
}

fn redirect_url(from: &Url, location: &str) -> Option<Url> {
    if location.is_empty() || !valid_url_text(location) {
        return None;
    }
    if location.starts_with("//") {
        return parse_url(&format!("https:{location}"));
    }
    if location.split(['/', '?', '#']).next()?.contains(':') {
        return parse_url(location);
    }
    parse_url(from.join(location).ok()?.as_str())
}

struct Download {
    bytes: Vec<u8>,
    format: ImageFormat,
    times: Option<Times>,
}

async fn fetch(
    transport: &RemoteTransport,
    url: Url,
    executor: &BackgroundExecutor,
    clock: &(dyn Fn() -> SystemTime + Send + Sync),
) -> Result<Download, Failure> {
    let deadline = executor.now() + TIMEOUT;
    let mut timer = pin!(executor.timer(TIMEOUT));
    let mut download = pin!(fetch_before_deadline(transport, url, clock, || {
        deadline.saturating_duration_since(executor.now())
    }));
    poll_fn(|cx| {
        if timer.as_mut().poll(cx).is_ready() || executor.now() >= deadline {
            return Poll::Ready(Err(Failure::Transient("image request timed out")));
        }
        let result = download.as_mut().poll(cx);
        if result.is_ready() && executor.now() >= deadline {
            return Poll::Ready(Err(Failure::Transient("image request timed out")));
        }
        result
    })
    .await
}

async fn fetch_before_deadline(
    transport: &RemoteTransport,
    mut url: Url,
    clock: &(dyn Fn() -> SystemTime + Send + Sync),
    remaining: impl Fn() -> Duration,
) -> Result<Download, Failure> {
    let mut redirects = Vec::new();
    for hops in 0..=MAX_REDIRECTS {
        let timeout = remaining();
        if timeout.is_zero() {
            return Err(Failure::Transient("image request timed out"));
        }
        let request = Request::get(url.as_str())
            .follow_redirects(RedirectPolicy::NoFollow)
            .timeout(timeout)
            .body(AsyncBody::empty())
            .map_err(|_| Failure::Refused("invalid image request"))?;
        let response = transport(request)
            .await
            .map_err(|_| Failure::ReportedNetwork("image request failed"))?;
        let status = response.status();
        if matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308) {
            if hops == MAX_REDIRECTS {
                return Err(Failure::Refused("image redirect limit"));
            }
            let mut locations = response.headers().get_all(header::LOCATION).iter();
            url = locations
                .next()
                .filter(|_| locations.next().is_none())
                .and_then(|value| value.to_str().ok())
                .and_then(|location| redirect_url(&url, location))
                .ok_or(Failure::Refused("invalid image redirect"))?;
            redirects.push(cache_times(response.headers(), clock()));
            continue;
        }
        if status.is_server_error() {
            return Err(Failure::Transient("image server returned an error"));
        }
        if status != StatusCode::OK {
            return Err(Failure::Failed("unexpected image response status"));
        }
        let times = cache_times(response.headers(), clock()).and_then(|terminal| {
            redirects.into_iter().try_fold(terminal, |combined, hop| {
                let hop = hop?;
                // Earlier hops have already aged while the chain was followed.
                let stale_until = combined.stale_until.min(hop.stale_until);
                (stale_until > combined.stored).then_some(Times {
                    stored: combined.stored,
                    fresh_until: combined
                        .fresh_until
                        .min(hop.fresh_until)
                        .max(combined.stored),
                    stale_until,
                })
            })
        });
        return read_response(response, times).await;
    }
    unreachable!("the final hop returns a response or a refusal")
}

async fn read_response(
    response: Response<AsyncBody>,
    times: Option<Times>,
) -> Result<Download, Failure> {
    let headers = response.headers();
    let mut types = headers.get_all(header::CONTENT_TYPE).iter();
    let format = types
        .next()
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|_| types.next().is_none())
        .and_then(|mime| match mime.as_str() {
            "image/png" => Some(ImageFormat::Png),
            "image/jpeg" => Some(ImageFormat::Jpeg),
            "image/gif" => Some(ImageFormat::Gif),
            "image/webp" => Some(ImageFormat::WebP),
            _ => None,
        })
        .ok_or(Failure::Refused("unsupported image content type"))?;
    let mut lengths = headers.get_all(header::CONTENT_LENGTH).iter();
    let length = lengths
        .next()
        .map(|value| {
            value
                .to_str()
                .ok()
                .and_then(|value| value.parse::<u64>().ok())
                .ok_or(Failure::Failed("invalid image content length"))
        })
        .transpose()?;
    if lengths.next().is_some() {
        return Err(Failure::Failed("conflicting image content lengths"));
    }
    if length.is_some_and(|length| length > MAX_BODY_BYTES as u64) {
        return Err(Failure::Refused("image body exceeds size limit"));
    }
    let bytes = read_limited(response, MAX_BODY_BYTES)
        .await
        .map_err(|error| {
            // The HTTP client's bounded reader reports body I/O and size failures
            // with fixed messages. Only body I/O can qualify for stale reuse.
            if error.to_string() == "HTTP response body could not be read" {
                Failure::ReportedNetwork("image response body could not be read")
            } else {
                Failure::Refused("image body exceeds size limit")
            }
        })?;
    if length.is_some_and(|length| length != bytes.len() as u64) {
        return Err(Failure::Failed("image content length does not match body"));
    }
    let detected =
        image::guess_format(&bytes).map_err(|_| Failure::Failed("unrecognized image format"))?;
    if detected != format {
        return Err(Failure::Refused("image bytes do not match content type"));
    }
    Ok(Download {
        bytes,
        format,
        times,
    })
}

#[derive(Clone, Copy)]
struct Times {
    stored: SystemTime,
    fresh_until: SystemTime,
    stale_until: SystemTime,
}

fn cache_times(headers: &HeaderMap, now: SystemTime) -> Option<Times> {
    CachePolicy::from_headers(headers)?.times(now)
}

struct CachePolicy {
    freshness: Duration,
    age: Duration,
    stale_grace: Duration,
    date: Option<SystemTime>,
    expires: Option<SystemTime>,
}

impl CachePolicy {
    fn from_headers(headers: &HeaderMap) -> Option<Self> {
        for field in headers.get_all(header::VARY) {
            if field
                .as_bytes()
                .split(|&b| b == b',')
                .any(|name| name.trim_ascii() == b"*")
            {
                return None;
            }
        }
        let mut max_age = None::<Duration>;
        let mut stale_grace = STALE_GRACE;
        for field in headers.get_all(header::CACHE_CONTROL) {
            for directive in field.to_str().ok()?.split(',') {
                let (name, value) = directive
                    .trim()
                    .split_once('=')
                    .unwrap_or((directive.trim(), ""));
                let seconds =
                    || Duration::from_secs(value.trim().trim_matches('"').parse().unwrap_or(0));
                match name.trim().to_ascii_lowercase().as_str() {
                    "private" | "no-store" | "no-cache" => return None,
                    "must-revalidate" | "proxy-revalidate" => stale_grace = Duration::ZERO,
                    "stale-if-error" => stale_grace = stale_grace.min(seconds()),
                    "max-age" | "s-maxage" => {
                        max_age = Some(max_age.unwrap_or(DEFAULT_FRESHNESS).min(seconds()));
                    }
                    _ => {}
                }
            }
        }
        let date = headers
            .get(header::DATE)
            .and_then(|value| http_time(value.to_str().ok()?));
        let expires = match (max_age, headers.get(header::EXPIRES)) {
            (None, Some(value)) => Some(http_time(value.to_str().ok()?)?),
            _ => None,
        };
        let age = headers
            .get(header::AGE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse().ok())
            .map_or(Duration::ZERO, Duration::from_secs);
        Some(Self {
            freshness: max_age.unwrap_or(DEFAULT_FRESHNESS),
            age,
            stale_grace,
            date,
            expires,
        })
    }

    fn times(self, now: SystemTime) -> Option<Times> {
        let mut freshness = self.freshness;
        let reference = self.date.unwrap_or(now);
        if let Some(expires) = self.expires {
            freshness = freshness.min(expires.duration_since(reference).ok()?);
        }
        let age = self
            .age
            .max(now.duration_since(reference).unwrap_or_default());
        let fresh_for = freshness.saturating_sub(age);
        let stale_for = (freshness + self.stale_grace).saturating_sub(age);
        if stale_for.is_zero() {
            return None;
        }
        Some(Times {
            stored: now,
            fresh_until: now.checked_add(fresh_for)?,
            stale_until: now.checked_add(stale_for)?,
        })
    }
}

// Parse the HTTP date format emitted by current servers. An unrecognized
// Expires value cannot establish freshness.
fn http_time(value: &str) -> Option<SystemTime> {
    let mut fields = value.split_ascii_whitespace();
    let weekday = fields.next()?;
    let day: u64 = fields.next()?.parse().ok()?;
    let month_name = fields.next()?;
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .iter()
    .position(|name| *name == month_name)?;
    let year: u64 = fields.next()?.parse().ok()?;
    let mut clock = fields.next()?.split(':');
    let hours: u64 = clock.next()?.parse().ok()?;
    let minutes: u64 = clock.next()?.parse().ok()?;
    let seconds: u64 = clock.next()?.parse().ok()?;
    if weekday.len() != 4
        || !weekday.ends_with(',')
        || fields.next()? != "GMT"
        || fields.next().is_some()
        || clock.next().is_some()
        || !(1970..=9999).contains(&year)
        || hours > 23
        || minutes > 59
        || seconds > 59
    {
        return None;
    }
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let months = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if !(1..=months[month]).contains(&day) {
        return None;
    }
    let leap_days = |year: u64| year / 4 - year / 100 + year / 400;
    let days = (year - 1970) * 365 + leap_days(year - 1) - leap_days(1969)
        + months[..month].iter().sum::<u64>()
        + day
        - 1;
    SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(
        days * 86_400 + hours * 3600 + minutes * 60 + seconds,
    ))
}
