#[path = "support/image_remote.rs"]
#[allow(dead_code)]
mod remote;
#[path = "support/image.rs"]
#[allow(dead_code)]
mod support;

use futures::{channel::oneshot, io::AsyncRead};
use remote::*;
use std::{
    fs, io,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context, Poll},
    time::Duration,
};
use yard_http::http_client::{AsyncBody, Response};
use yard_ui::image::test_support::{Paint, RemoteImageLimits};

#[test]
fn invalid_urls_show_fallback_without_a_request() {
    let cache = tempfile::tempdir().unwrap();
    let script = Script::default();
    let long = format!("https://origin.invalid/{}", "x".repeat(8192));
    let mut remote = Remote::new(Some(cache.path()), &script, &Clock::default());
    for url in [
        "http://origin.invalid/a",
        "file:///tmp/red.png",
        "data:image/png;base64,AAAA",
        "ftp://origin.invalid/a",
        "https://user:secret@origin.invalid/a",
        "https://@origin.invalid/a",
        "https:///missing-host.png",
        "https://",
        "https://origin.invalid/a\tb",
        "https://origin.invalid/a\u{7f}b",
        "https://origin.invalid/a\\b",
        &long,
    ] {
        fallback(remote.show(url));
    }
    assert!(script.hits().is_empty());
    assert!(entries(cache.path()).is_empty());
}

#[test]
fn anonymous_get_strips_fragment_and_uses_fragmentless_identity() {
    let script = Script::default();
    script.respond(png());
    let mut remote = Remote::new(None, &script, &Clock::default());
    raster(remote.show(&format!("{URL}#first")));
    raster(remote.show(&format!("{URL}#second")));
    assert_eq!(script.hits(), [URL]);
    assert_eq!(script.timeouts(), [Duration::from_secs(15)]);
}

#[test]
fn accepts_https_at_the_url_length_limit() {
    let prefix = "https://origin.invalid/";
    let url = format!("{prefix}{}", "x".repeat(8192 - prefix.len()));
    let script = Script::default();
    script.respond(png());
    let mut remote = Remote::new(None, &script, &Clock::default());
    raster(remote.show(&url));
    assert_eq!(script.hits(), [url]);
}

#[test]
fn redirect_does_not_forward_cookies_to_another_host() {
    let script = Script::default();
    let destination = "https://other-image-origin.invalid/target?q=2";
    let mut reply = redirect(&format!("{destination}#fragment"));
    reply.headers_mut().insert(
        "set-cookie",
        "session=private-cookie; Path=/; Secure".parse().unwrap(),
    );
    script.respond(reply);
    script.respond(png());
    raster(Remote::new(None, &script, &Clock::default()).show(URL));
    assert_eq!(script.hits(), [URL, destination]);
}

#[test]
fn redirect_no_store_prevents_memory_and_disk_reuse() {
    assert_redirect_is_not_cached("max-age=86400, no-store");
}

#[test]
fn redirect_private_prevents_memory_and_disk_reuse() {
    assert_redirect_is_not_cached("private, max-age=86400");
}

fn assert_redirect_is_not_cached(directive: &str) {
    let cache = tempfile::tempdir().unwrap();
    let script = Script::default();
    let clock = Clock::default();
    let intermediate = "https://image-origin-secret.invalid/intermediate";
    let destination = "https://image-origin-secret.invalid/final";
    script.respond(redirect_with_cache_control(intermediate, "max-age=86400"));
    script.respond(redirect_with_cache_control(destination, directive));
    script.respond(cached_as("max-age=86400"));

    let mut first = Remote::new(Some(cache.path()), &script, &clock);
    raster(first.show(URL));
    assert!(entries(cache.path()).is_empty(), "{directive}");

    // A change of source releases the displayed image so showing the URL again
    // exercises the cache instead of retaining the old element's load state.
    fallback(first.show("http://invalid.example/"));
    script.offline();
    fallback(first.show(URL));
    script.offline();
    fallback(Remote::new(Some(cache.path()), &script, &clock).show(URL));
    assert_eq!(script.hits(), [URL, intermediate, destination, URL, URL]);
}

#[test]
fn redirect_shortest_freshness_expires_memory_and_disk_entries() {
    let cache = tempfile::tempdir().unwrap();
    let script = Script::default();
    let clock = Clock::default();
    let intermediate = "https://image-origin-secret.invalid/intermediate";
    let destination = "https://image-origin-secret.invalid/final";
    script.respond(redirect_with_cache_control(intermediate, "max-age=60"));
    script.respond(redirect_with_cache_control(destination, "max-age=86400"));
    script.respond(cached_as("max-age=86400"));

    let mut first = Remote::new(Some(cache.path()), &script, &clock);
    raster(first.show(URL));
    assert_eq!(entries(cache.path()).len(), 1);
    first.advance(Duration::from_secs(59));
    raster(Remote::new(Some(cache.path()), &script, &clock).show(URL));
    assert_eq!(script.hits(), [URL, intermediate, destination]);

    first.advance(Duration::from_secs(1));
    fallback(first.show("http://invalid.example/"));
    script.offline();
    raster(first.show(URL));
    assert_eq!(script.hits(), [URL, intermediate, destination, URL]);

    script.offline();
    raster(Remote::new(Some(cache.path()), &script, &clock).show(URL));
    assert_eq!(script.hits(), [URL, intermediate, destination, URL, URL]);
}

fn redirect_with_cache_control(location: &str, directive: &str) -> Response<AsyncBody> {
    let mut reply = redirect(location);
    reply
        .headers_mut()
        .insert("cache-control", directive.parse().unwrap());
    reply
}

#[test]
fn redirects_are_checked_at_each_hop_and_allow_exactly_five() {
    for count in [5, 6] {
        let script = Script::default();
        for hop in 1..=count {
            script.respond(redirect(&format!("/hop/{hop}#strip")));
        }
        if count == 5 {
            script.respond(png());
        }
        let mut remote = Remote::new(None, &script, &Clock::default());
        let paint = remote.show("https://origin.invalid/hop/0");
        if count == 5 {
            raster(paint);
        } else {
            fallback(paint);
        }
        assert_eq!(
            script.hits(),
            (0..=5)
                .map(|hop| format!("https://origin.invalid/hop/{hop}"))
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn redirects_cannot_bypass_url_validation() {
    let long = format!("/{}", "x".repeat(8192));
    for target in [
        "http://origin.invalid/a",
        "file:///tmp/red.png",
        "data:image/png;base64,AAAA",
        "//user:secret@origin.invalid/a",
        "https:///missing-host.png",
        "/dir\\image.png",
        &long,
    ] {
        let script = Script::default();
        script.respond(redirect("/intermediate"));
        script.respond(redirect(target));
        let mut remote = Remote::new(None, &script, &Clock::default());
        fallback(remote.show(URL));
        assert_eq!(
            script.hits(),
            [URL, "https://image-origin-secret.invalid/intermediate"]
        );
    }
}

#[test]
fn total_deadline_covers_redirects_and_a_pending_body() {
    let cache = tempfile::tempdir().unwrap();
    let script = Script::default();
    let (unblock, first) = oneshot::channel();
    script.enqueue(Box::pin(async move { Ok(first.await.unwrap()) }));
    let polls = Arc::new(AtomicUsize::new(0));
    let stalled = StalledBody(polls.clone());
    script.respond(
        Response::builder()
            .header("content-type", "image/png")
            .body(AsyncBody::from_reader(stalled))
            .unwrap(),
    );
    let mut remote = Remote::new(Some(cache.path()), &script, &Clock::default());
    remote.show(URL);
    assert_eq!(script.hits(), [URL]);
    remote.advance(Duration::from_secs(10));
    assert!(unblock.send(redirect("/slow-body")).is_ok());
    remote.fixture.settle();
    assert_eq!(script.hits().len(), 2);
    assert_eq!(
        script.timeouts(),
        [Duration::from_secs(15), Duration::from_secs(5)]
    );
    assert!(polls.load(Ordering::Relaxed) > 0);
    remote.advance(Duration::from_millis(4999));
    assert!(matches!(
        remote.fixture.snapshot("remote").paint,
        Paint::Placeholder
    ));
    remote.advance(Duration::from_millis(1));
    fallback(remote.fixture.snapshot("remote").paint);
    assert!(entries(cache.path()).is_empty());
}

struct StalledBody(Arc<AtomicUsize>);

impl AsyncRead for StalledBody {
    fn poll_read(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        _: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Poll::Pending
    }
}

#[test]
fn accepts_only_the_four_matching_raster_formats() {
    for (mime, bytes) in [
        ("image/png", support::PNG),
        ("image/jpeg", support::JPEG),
        (
            "image/gif",
            include_bytes!("fixtures/images/two-frames.gif").as_slice(),
        ),
        (
            "image/webp",
            include_bytes!("fixtures/images/two-frames.webp").as_slice(),
        ),
    ] {
        let script = Script::default();
        let cache = tempfile::tempdir().unwrap();
        script.respond(response(200, mime, bytes));
        let clock = Clock::default();
        raster(Remote::new(Some(cache.path()), &script, &clock).show(URL));
        raster(Remote::new(Some(cache.path()), &script, &clock).show(URL));
        assert_eq!(script.hits(), [URL]);
        assert_eq!(entries(cache.path()).len(), 1);
    }
}

#[test]
fn bad_responses_show_fallback_and_do_not_enter_disk_cache() {
    let missing_type = Response::new(AsyncBody::from(support::PNG.to_vec()));
    for reply in [
        response(201, "image/png", support::PNG),
        response(206, "image/png", support::PNG),
        response(404, "image/png", support::PNG),
        response(500, "image/png", support::PNG),
        missing_type,
        response(200, "text/plain", support::PNG),
        response(200, "image/jpeg", support::PNG),
        response(200, "image/svg+xml", support::SVG),
        response(200, "image/png", &support::PNG[..16]),
    ] {
        let cache = tempfile::tempdir().unwrap();
        let script = Script::default();
        script.respond(reply);
        fallback(Remote::new(Some(cache.path()), &script, &Clock::default()).show(URL));
        assert!(entries(cache.path()).is_empty());
    }
}

struct OversizedBody {
    read: Arc<AtomicUsize>,
}

impl AsyncRead for OversizedBody {
    fn poll_read(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buf: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        let start = self.read.load(Ordering::Relaxed);
        let size = buf.len().min((9 * MIB).saturating_sub(start));
        buf[..size].fill(0);
        let prefix = size.min(support::PNG.len().saturating_sub(start));
        if prefix != 0 {
            buf[..prefix].copy_from_slice(&support::PNG[start..start + prefix]);
        }
        self.read.fetch_add(size, Ordering::Relaxed);
        Poll::Ready(Ok(size))
    }
}

#[test]
fn streamed_body_is_bounded_with_missing_or_false_content_length() {
    for length in [None, Some("128"), Some("33554432")] {
        let cache = tempfile::tempdir().unwrap();
        let script = Script::default();
        let read = Arc::new(AtomicUsize::new(0));
        let mut builder = Response::builder().header("content-type", "image/png");
        if let Some(length) = length {
            builder = builder.header("content-length", length);
        }
        script.respond(
            builder
                .body(AsyncBody::from_reader(OversizedBody { read: read.clone() }))
                .unwrap(),
        );
        fallback(Remote::new(Some(cache.path()), &script, &Clock::default()).show(URL));
        let read = read.load(Ordering::Relaxed);
        // read_limited may consume one extra byte to distinguish EOF at the limit.
        assert!(
            read <= 8 * MIB + 1,
            "{read} bytes read with length {length:?}"
        );
        if length != Some("33554432") {
            assert!(read >= 8 * MIB, "the streaming limit was never exercised");
        }
        assert!(entries(cache.path()).is_empty());
    }
}

#[test]
fn fresh_disk_entries_survive_restart_and_stale_entries_have_a_cutoff() {
    for (directive, fresh) in [
        (None, DAY),
        (Some("max-age=60"), Duration::from_secs(60)),
        (Some("max-age=172800"), DAY),
    ] {
        let cache = tempfile::tempdir().unwrap();
        let script = Script::default();
        let clock = Clock::default();
        script.respond(directive.map_or_else(png, cached_as));
        let mut first = Remote::new(Some(cache.path()), &script, &clock);
        raster(first.show(URL));
        first.advance(fresh - Duration::from_secs(1));
        let mut warm = Remote::new(Some(cache.path()), &script, &clock);
        raster(warm.show(URL));
        assert_eq!(script.hits(), [URL], "{directive:?}");

        warm.advance(Duration::from_secs(1));
        script.offline();
        let mut stale = Remote::new(Some(cache.path()), &script, &clock);
        raster(stale.show(URL));
        assert_eq!(script.hits(), [URL, URL], "{directive:?}");

        stale.advance(DAY * 5);
        script.offline();
        let mut within_grace = Remote::new(Some(cache.path()), &script, &clock);
        raster(within_grace.show(URL));

        within_grace.advance(DAY * 3);
        script.offline();
        fallback(Remote::new(Some(cache.path()), &script, &clock).show(URL));
        assert_eq!(script.hits(), [URL, URL, URL, URL]);
    }
}

#[test]
fn stale_cache_is_a_fallback_for_5xx_but_not_4xx() {
    for status in [503, 404] {
        let cache = tempfile::tempdir().unwrap();
        let script = Script::default();
        let clock = Clock::default();
        script.respond(cached_as("max-age=0"));
        let mut first = Remote::new(Some(cache.path()), &script, &clock);
        raster(first.show(URL));
        first.advance(Duration::from_secs(1));
        script.respond(response(status, "image/png", support::PNG));
        let paint = Remote::new(Some(cache.path()), &script, &clock).show(URL);
        if status == 503 {
            raster(paint);
        } else {
            fallback(paint);
        }
        assert_eq!(script.hits(), [URL, URL]);
    }
}

#[test]
fn private_no_store_and_disabled_disk_cache_do_not_persist() {
    for (cache_enabled, directive) in [
        (true, "max-age=3600, no-store"),
        (true, "private, max-age=3600"),
        (false, "max-age=3600"),
    ] {
        let cache = tempfile::tempdir().unwrap();
        let path = cache_enabled.then_some(cache.path());
        let script = Script::default();
        let clock = Clock::default();
        script.respond(cached_as(directive));
        raster(Remote::new(path, &script, &clock).show(URL));
        assert!(entries(cache.path()).is_empty());
        script.offline();
        fallback(Remote::new(path, &script, &clock).show(URL));
        assert_eq!(script.hits(), [URL, URL]);
    }
}

#[test]
fn incomplete_disk_entry_is_missed_and_replaced() {
    let cache = tempfile::tempdir().unwrap();
    let script = Script::default();
    let clock = Clock::default();
    script.respond(png());
    raster(Remote::new(Some(cache.path()), &script, &clock).show(URL));
    let paths = entries(cache.path());
    assert_eq!(paths.len(), 1);
    fs::OpenOptions::new()
        .write(true)
        .open(&paths[0])
        .unwrap()
        .set_len(1)
        .unwrap();
    script.respond(response(200, "image/jpeg", support::JPEG));
    let paint = Remote::new(Some(cache.path()), &script, &clock).show(URL);
    assert!(matches!(paint, Paint::Raster { rgba_at_origin: [r, _, b, _], .. } if b > r));
    assert_eq!(script.hits(), [URL, URL]);
    raster(Remote::new(Some(cache.path()), &script, &clock).show(URL));
    assert_eq!(script.hits(), [URL, URL]);
}

#[test]
fn disk_entry_is_named_by_hash_and_published_atomically() {
    let cache = tempfile::tempdir().unwrap();
    let script = Script::default();
    let clock = Clock::default();
    script.respond(png());
    let mut remote = Remote::new(Some(cache.path()), &script, &clock);
    remote.fixture.probe.pause_cache_publications();
    remote.show(URL);
    let publications = remote.fixture.probe.waiting_cache_publications();
    assert_eq!(publications.len(), 1);
    let (staging, final_path) = &publications[0];
    assert_eq!(staging.parent(), final_path.parent());
    assert!(
        staging.is_file(),
        "fully staged file must exist before publication"
    );
    assert!(
        !final_path.exists(),
        "entry became visible before publication"
    );
    #[cfg(unix)]
    let staged_inode = {
        use std::os::unix::fs::MetadataExt;
        staging.metadata().unwrap().ino()
    };
    remote.fixture.probe.resume_cache_publications();
    remote.fixture.settle();
    raster(remote.fixture.snapshot("remote").paint);
    assert!(!staging.exists());
    assert_eq!(entries(cache.path()), std::slice::from_ref(final_path));
    assert_eq!(final_path.parent().unwrap(), cache.path().join("images/v1"));
    let name = final_path.file_name().unwrap().to_str().unwrap();
    let hash = name.split('.').next().unwrap();
    assert_eq!(
        hash,
        "08e16e3fb10e35de2141ee93338ce3c7809bfa195d0372383fedd3bb3308c2f3"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(final_path.metadata().unwrap().ino(), staged_inode);
    }
    raster(Remote::new(Some(cache.path()), &script, &clock).show(URL));
    assert_eq!(script.hits(), [URL]);
}

#[test]
fn simultaneous_views_wait_for_one_request_and_share_one_decode() {
    let script = Script::default();
    let (release, pending) = oneshot::channel();
    script.enqueue(Box::pin(async move { Ok(pending.await.unwrap()) }));
    let mut remote = Remote::new(None, &script, &Clock::default());
    remote.show_pair(URL, Some(URL));
    assert_eq!(script.hits(), [URL]);
    assert!(release.send(png()).is_ok());
    remote.fixture.settle();
    raster(remote.fixture.snapshot("remote").paint);
    raster(remote.fixture.snapshot("other").paint);
    assert_eq!(remote.fixture.probe.decode_starts().len(), 1);
}

#[test]
fn disk_cache_evicts_least_recently_used_entry() {
    let cache = tempfile::tempdir().unwrap();
    let script = Script::default();
    let clock = Clock::default();
    let default_limits = RemoteImageLimits::default();
    assert_eq!(default_limits.disk_bytes, 128 * MIB);
    assert_eq!(default_limits.memory_bytes, 64 * MIB);
    script.respond(png());
    let mut first = Remote::new(Some(cache.path()), &script, &clock);
    raster(first.show(URL));
    let a = entries(cache.path()).pop().unwrap();
    let entry_size = a.metadata().unwrap().len() as usize;
    let load = |url: &str| {
        let transport = script.clone();
        Remote::install(
            Some(cache.path()),
            &clock,
            RemoteImageLimits {
                disk_bytes: entry_size * 2,
                ..RemoteImageLimits::default()
            },
            move |req| transport.send(req),
        )
        .show(url)
    };
    let b_url = "https://image-origin-secret.invalid/private-image?token=other-query";
    let c_url = "https://image-origin-secret.invalid/private-image?token=third-query";
    first.advance(Duration::from_secs(1));
    script.respond(png());
    raster(load(b_url));
    let b = entries(cache.path())
        .into_iter()
        .find(|path| path != &a)
        .unwrap();
    first.advance(Duration::from_secs(1));
    raster(load(URL));
    first.advance(Duration::from_secs(1));
    script.respond(png());
    raster(load(c_url));
    assert_eq!(script.hits(), [URL, b_url, c_url]);
    assert!(a.is_file());
    assert!(!b.exists());
    let paths = entries(cache.path());
    assert_eq!(paths.len(), 2);
    assert!(
        paths
            .iter()
            .map(|path| path.metadata().unwrap().len())
            .sum::<u64>()
            <= (entry_size * 2) as u64
    );
}

#[test]
fn decoded_memory_cache_evicts_least_recently_used_and_does_not_retry_while_mounted() {
    let script = Script::default();
    let transport = script.clone();
    let mut remote = Remote::install(
        None,
        &Clock::default(),
        RemoteImageLimits {
            memory_bytes: 2 * 4 * 2 * 4,
            ..RemoteImageLimits::default()
        },
        move |req| transport.send(req),
    );
    let b = "https://origin.invalid/b";
    let c = "https://origin.invalid/c";
    script.respond(png());
    script.respond(png());
    raster(remote.show(URL));
    raster(remote.show(b));
    raster(remote.show(URL));
    assert_eq!(remote.fixture.probe.decode_starts().len(), 2);
    script.respond(png());
    raster(remote.show(c));
    raster(remote.show(URL));
    script.offline();
    fallback(remote.show(b));
    for _ in 0..10 {
        remote.fixture.settle();
        fallback(remote.fixture.snapshot("remote").paint);
    }
    assert_eq!(script.hits(), [URL, b, c, b]);
}

#[test]
fn url_memory_cache_misses_when_clock_steps_backward() {
    use gpui::{IntoElement, div};
    use std::time::SystemTime;
    use support::Fixture;
    use yard_ui::{Image, ImageSource, image::test_support::install_remote_images_for_test};

    let t0 = SystemTime::UNIX_EPOCH + DAY * 20_000;
    let clock = Arc::new(Mutex::new(t0));
    let cache = tempfile::tempdir().unwrap();
    let script = Script::default();
    script.respond(cached_as("max-age=60"));

    let mut fixture = Fixture::new(Box::new(|_, _| div().into_any_element()));
    let transport = script.clone();
    let time = clock.clone();
    fixture.cx.update(|cx| {
        install_remote_images_for_test(
            cx,
            Some(cache.path().to_owned()),
            Arc::new(move |req| transport.send(req)),
            Arc::new(move || *time.lock().unwrap()),
            RemoteImageLimits::default(),
        );
    });
    let show = |fixture: &mut Fixture, url: &'static str| {
        fixture.replace(Box::new(move |_, _| {
            Image::new(ImageSource::Url(url.into()))
                .decorative()
                .id("remote")
                .into_any_element()
        }));
        fixture.settle();
        fixture.snapshot("remote").paint
    };

    raster(show(&mut fixture, URL));
    assert_eq!(script.hits(), [URL]);

    // Unmount and step the wall clock backward before the entry's stored time.
    fallback(show(&mut fixture, "http://invalid.example/"));
    *clock.lock().unwrap() = t0 - Duration::from_secs(10);
    script.respond(response(200, "image/jpeg", support::JPEG));
    let paint = show(&mut fixture, URL);
    assert!(
        matches!(paint, Paint::Raster { rgba_at_origin: [r, _, b, _], .. } if b > r),
        "expected server reload after clock stepped backward, got {paint:?}"
    );
    assert_eq!(script.hits(), [URL, URL]);
}

#[test]
fn url_disk_entry_stored_in_the_future_is_missed() {
    use gpui::{IntoElement, div};
    use std::time::SystemTime;
    use support::Fixture;
    use yard_ui::{Image, ImageSource, image::test_support::install_remote_images_for_test};

    let t0 = SystemTime::UNIX_EPOCH + DAY * 20_000;
    let cache = tempfile::tempdir().unwrap();
    let script = Script::default();
    script.respond(cached_as("max-age=60"));

    // Seed disk entry at t0.
    {
        let mut fixture = Fixture::new(Box::new(|_, _| div().into_any_element()));
        let transport = script.clone();
        fixture.cx.update(|cx| {
            install_remote_images_for_test(
                cx,
                Some(cache.path().to_owned()),
                Arc::new(move |req| transport.send(req)),
                Arc::new(move || t0),
                RemoteImageLimits::default(),
            );
        });
        fixture.replace(Box::new(|_, _| {
            Image::new(ImageSource::Url(URL.into()))
                .decorative()
                .id("remote")
                .into_any_element()
        }));
        fixture.settle();
        raster(fixture.snapshot("remote").paint);
    }
    assert_eq!(entries(cache.path()).len(), 1);
    assert_eq!(script.hits(), [URL]);

    // Fresh instance with clock behind the stored entry's timestamp.
    let earlier = t0 - Duration::from_secs(10);
    script.respond(response(200, "image/jpeg", support::JPEG));
    let mut fixture = Fixture::new(Box::new(|_, _| div().into_any_element()));
    let transport = script.clone();
    fixture.cx.update(|cx| {
        install_remote_images_for_test(
            cx,
            Some(cache.path().to_owned()),
            Arc::new(move |req| transport.send(req)),
            Arc::new(move || earlier),
            RemoteImageLimits::default(),
        );
    });
    fixture.replace(Box::new(|_, _| {
        Image::new(ImageSource::Url(URL.into()))
            .decorative()
            .id("remote")
            .into_any_element()
    }));
    fixture.settle();
    let paint = fixture.snapshot("remote").paint;
    assert!(
        matches!(paint, Paint::Raster { rgba_at_origin: [r, _, b, _], .. } if b > r),
        "expected disk miss for future-dated entry, got {paint:?}"
    );
    assert_eq!(script.hits(), [URL, URL]);
}

#[test]
fn corrupt_no_store_response_keeps_expired_disk_entry_for_offline_fallback() {
    let cache = tempfile::tempdir().unwrap();
    let script = Script::default();
    let clock = Clock::default();
    script.respond(cached_as("max-age=0"));
    let mut first = Remote::new(Some(cache.path()), &script, &clock);
    raster(first.show(URL));
    let initial = entries(cache.path());
    assert_eq!(initial.len(), 1);

    first.advance(Duration::from_secs(2));
    let mut corrupt = response(200, "image/png", &support::PNG[..16]);
    corrupt
        .headers_mut()
        .insert("cache-control", "no-store".parse().unwrap());
    script.respond(corrupt);
    fallback(Remote::new(Some(cache.path()), &script, &clock).show(URL));

    assert_eq!(
        entries(cache.path()),
        initial,
        "a corrupt no-store body must not remove the existing expired disk entry"
    );

    script.offline();
    let paint = Remote::new(Some(cache.path()), &script, &clock).show(URL);
    assert!(
        matches!(paint, Paint::Raster { rgba_at_origin: [r, _, b, _], .. } if r > b),
        "expected old stale image after server became unreachable, got {paint:?}"
    );
    assert_eq!(script.hits(), [URL, URL, URL]);
}

struct TruncatedBody {
    sent: bool,
}

impl AsyncRead for TruncatedBody {
    fn poll_read(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buf: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        if !this.sent {
            this.sent = true;
            let prefix = &support::PNG[..16];
            buf[..prefix.len()].copy_from_slice(prefix);
            Poll::Ready(Ok(prefix.len()))
        } else {
            Poll::Ready(Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "connection closed mid-body",
            )))
        }
    }
}

#[test]
fn stale_entry_is_shown_when_new_body_breaks_mid_read() {
    let cache = tempfile::tempdir().unwrap();
    let script = Script::default();
    let clock = Clock::default();
    script.respond(cached_as("max-age=0"));
    let mut first = Remote::new(Some(cache.path()), &script, &clock);
    raster(first.show(URL));
    let initial = entries(cache.path());
    assert_eq!(initial.len(), 1);

    first.advance(Duration::from_secs(1));
    script.respond(
        Response::builder()
            .header("content-type", "image/png")
            .body(AsyncBody::from_reader(TruncatedBody { sent: false }))
            .unwrap(),
    );
    let paint = Remote::new(Some(cache.path()), &script, &clock).show(URL);
    assert!(
        matches!(paint, Paint::Raster { rgba_at_origin: [r, _, b, _], .. } if r > b),
        "expected stale image when replacement body breaks mid-read, got {paint:?}"
    );
    assert_eq!(script.hits(), [URL, URL]);
    assert_eq!(entries(cache.path()), initial);
}

#[test]
fn stale_entry_is_not_shown_when_new_body_exceeds_limit_without_content_length() {
    let cache = tempfile::tempdir().unwrap();
    let script = Script::default();
    let clock = Clock::default();
    script.respond(cached_as("max-age=0"));
    let mut first = Remote::new(Some(cache.path()), &script, &clock);
    raster(first.show(URL));
    assert_eq!(entries(cache.path()).len(), 1);

    first.advance(Duration::from_secs(1));
    let read = Arc::new(AtomicUsize::new(0));
    script.respond(
        Response::builder()
            .header("content-type", "image/png")
            .body(AsyncBody::from_reader(OversizedBody { read: read.clone() }))
            .unwrap(),
    );
    fallback(Remote::new(Some(cache.path()), &script, &clock).show(URL));
    assert!(read.load(Ordering::Relaxed) >= 8 * MIB);
    assert_eq!(script.hits(), [URL, URL]);
}

struct SampleAsset;

impl gpui::AssetSource for SampleAsset {
    fn load(&self, path: &str) -> gpui::Result<Option<std::borrow::Cow<'static, [u8]>>> {
        if path.starts_with("icons/") {
            return yard_ui::Assets.load(path);
        }
        Ok((path == "sample/red.png").then_some(std::borrow::Cow::Borrowed(support::PNG)))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<gpui::SharedString>> {
        Ok(Vec::new())
    }
}

#[test]
fn hanging_network_images_do_not_block_an_asset_image() {
    use gpui::{IntoElement, ParentElement, div};
    use support::Fixture;
    use yard_ui::{Image, ImageSource, image::test_support::install_remote_images_for_test};

    let script = Script::default();
    let mut senders = Vec::new();
    for _ in 0..3 {
        let (tx, rx) = oneshot::channel();
        senders.push(tx);
        script.enqueue(Box::pin(async move {
            rx.await
                .map_err(|_| std::io::Error::other("cancelled").into())
        }));
    }

    let mut fixture = Fixture::with_assets(
        Box::new(|_, _| div().into_any_element()),
        Arc::new(SampleAsset),
    );
    let transport = script.clone();
    fixture.cx.update(|cx| {
        install_remote_images_for_test(
            cx,
            None,
            Arc::new(move |req| transport.send(req)),
            Arc::new(|| std::time::SystemTime::UNIX_EPOCH + DAY * 20_000),
            RemoteImageLimits::default(),
        );
    });

    let hanging = [
        "https://origin.invalid/hang/0",
        "https://origin.invalid/hang/1",
        "https://origin.invalid/hang/2",
    ];
    fixture.replace(Box::new(move |_, _| {
        div()
            .children(hanging.into_iter().enumerate().map(|(index, url)| {
                Image::new(ImageSource::Url(url.into()))
                    .decorative()
                    .id(("hang", index))
            }))
            .into_any_element()
    }));
    fixture.settle();
    assert_eq!(script.hits().len(), 3);

    fixture.replace(Box::new(move |_, _| {
        div()
            .children(hanging.into_iter().enumerate().map(|(index, url)| {
                Image::new(ImageSource::Url(url.into()))
                    .decorative()
                    .id(("hang", index))
            }))
            .child(
                Image::new(ImageSource::Asset("sample/red.png".into()))
                    .decorative()
                    .id("asset"),
            )
            .into_any_element()
    }));
    fixture.settle();

    let snapshot = fixture.snapshot("asset");
    assert!(
        matches!(
            snapshot.paint,
            Paint::Raster {
                rgba_at_origin: [255, 0, 0, 255],
                ..
            }
        ),
        "asset image blocked by hanging URLs: {:?}",
        snapshot.paint
    );
    assert_eq!(script.hits().len(), 3);
    drop(senders);
}

fn response_with_vary(cache_control: &str, vary: &str) -> Response<AsyncBody> {
    let mut reply = cached_as(cache_control);
    reply.headers_mut().insert("vary", vary.parse().unwrap());
    reply
}

fn redirect_with_vary(location: &str, cache_control: &str, vary: &str) -> Response<AsyncBody> {
    let mut reply = redirect_with_cache_control(location, cache_control);
    reply.headers_mut().insert("vary", vary.parse().unwrap());
    reply
}

fn assert_vary_is_cached(vary: &str) {
    // Memory cache reuse.
    let script = Script::default();
    let clock = Clock::default();
    script.respond(response_with_vary("max-age=3600", vary));
    script.respond(png());
    let mut memory = Remote::new(None, &script, &clock);
    raster(memory.show(URL));
    fallback(memory.show("http://invalid.example/"));
    raster(memory.show(URL));
    assert_eq!(
        script.hits(),
        [URL],
        "Vary: {vary} should hit memory cache on second mount"
    );

    // Disk cache reuse in a fresh Remote instance.
    let cache = tempfile::tempdir().unwrap();
    let script = Script::default();
    script.respond(response_with_vary("max-age=3600", vary));
    script.respond(png());
    raster(Remote::new(Some(cache.path()), &script, &clock).show(URL));
    assert_eq!(
        entries(cache.path()).len(),
        1,
        "Vary: {vary} should be written to disk cache"
    );
    raster(Remote::new(Some(cache.path()), &script, &clock).show(URL));
    assert_eq!(
        script.hits(),
        [URL],
        "Vary: {vary} should hit disk cache in a fresh instance"
    );
}

#[test]
fn vary_accept_encoding_is_cached_in_memory_and_on_disk() {
    assert_vary_is_cached("Accept-Encoding");
}

#[test]
fn vary_authorization_is_cached_in_memory_and_on_disk() {
    assert_vary_is_cached("Authorization");
}

#[test]
fn vary_star_is_not_cached() {
    for vary in ["*", "Accept-Encoding, *"] {
        let cache = tempfile::tempdir().unwrap();
        let script = Script::default();
        let clock = Clock::default();
        script.respond(response_with_vary("max-age=86400", vary));

        let mut first = Remote::new(Some(cache.path()), &script, &clock);
        raster(first.show(URL));
        assert!(entries(cache.path()).is_empty(), "Vary: {vary}");

        fallback(first.show("http://invalid.example/"));
        script.offline();
        fallback(first.show(URL));
        script.offline();
        fallback(Remote::new(Some(cache.path()), &script, &clock).show(URL));
        assert_eq!(script.hits(), [URL, URL, URL], "Vary: {vary}");
    }
}

#[test]
fn redirect_with_vary_star_is_not_cached() {
    let cache = tempfile::tempdir().unwrap();
    let script = Script::default();
    let clock = Clock::default();
    let intermediate = "https://image-origin-secret.invalid/intermediate";
    let destination = "https://image-origin-secret.invalid/final";
    script.respond(redirect_with_vary(intermediate, "max-age=86400", "*"));
    script.respond(redirect_with_cache_control(destination, "max-age=86400"));
    script.respond(cached_as("max-age=86400"));

    let mut first = Remote::new(Some(cache.path()), &script, &clock);
    raster(first.show(URL));
    assert!(entries(cache.path()).is_empty());

    fallback(first.show("http://invalid.example/"));
    script.offline();
    fallback(first.show(URL));
    script.offline();
    fallback(Remote::new(Some(cache.path()), &script, &clock).show(URL));
    assert_eq!(script.hits(), [URL, intermediate, destination, URL, URL]);
}

#[test]
fn disk_entry_is_not_deleted_by_non_star_vary() {
    for vary in ["Accept-Encoding", "Authorization"] {
        let cache = tempfile::tempdir().unwrap();
        let script = Script::default();
        let clock = Clock::default();
        script.respond(cached_as("max-age=60"));
        let mut first = Remote::new(Some(cache.path()), &script, &clock);
        raster(first.show(URL));
        let initial = entries(cache.path());
        assert_eq!(initial.len(), 1, "Vary: {vary}");

        first.advance(Duration::from_secs(61));
        script.respond(response_with_vary("max-age=3600", vary));
        raster(Remote::new(Some(cache.path()), &script, &clock).show(URL));
        assert_eq!(
            entries(cache.path()).len(),
            1,
            "Vary: {vary} must not delete the existing disk entry"
        );
        assert!(
            initial[0].is_file(),
            "Vary: {vary} deleted the existing disk entry"
        );

        script.offline();
        raster(Remote::new(Some(cache.path()), &script, &clock).show(URL));
        assert_eq!(script.hits(), [URL, URL], "Vary: {vary}");
    }
}

#[test]
fn memory_hit_paints_on_the_first_frame_without_background_work() {
    use gpui::IntoElement;
    use yard_ui::{Image, ImageSource};
    let script = Script::default();
    script.respond(png());
    let mut remote = Remote::new(None, &script, &Clock::default());
    raster(remote.show(URL));
    fallback(remote.show("http://invalid.example/"));
    remote.fixture.probe.pause_loads();
    remote.fixture.replace(Box::new(|_, _| {
        Image::new(ImageSource::Url(URL.into()))
            .decorative()
            .id("cached")
            .into_any_element()
    }));
    remote.fixture.draw();
    raster(remote.fixture.snapshot("cached").paint);
    remote.fixture.advance(yard_ui::image::PLACEHOLDER_DELAY);
    raster(remote.fixture.snapshot("cached").paint);
    assert_eq!(script.hits(), [URL]);
    assert_eq!(remote.fixture.probe.decode_starts().len(), 1);
}

fn mount_stalled(remote: &mut Remote, count: usize, include_cached: bool) {
    use gpui::{IntoElement, ParentElement, div};
    use yard_ui::{Image, ImageSource};
    remote.fixture.replace(Box::new(move |_, _| {
        let mut row = div().children((0..count).map(|index| {
            // Spread across four hosts so the per-host cap (4) does not hide
            // the total network request cap (8).
            Image::new(ImageSource::Url(
                format!("https://origin-{}.invalid/stall/{index}", index % 4).into(),
            ))
            .decorative()
            .id(("stall", index))
        }));
        if include_cached {
            row = row.child(
                Image::new(ImageSource::Url(URL.into()))
                    .decorative()
                    .id("cached"),
            );
        }
        row.into_any_element()
    }));
    remote.fixture.settle();
}

#[test]
fn disk_hit_does_not_wait_for_twenty_stalled_urls() {
    let cache = tempfile::tempdir().unwrap();
    let clock = Clock::default();
    let seed = Script::default();
    seed.respond(png());
    raster(Remote::new(Some(cache.path()), &seed, &clock).show(URL));
    let script = Script::default();
    for _ in 0..20 {
        script.enqueue(Box::pin(std::future::pending()));
    }
    let mut remote = Remote::new(Some(cache.path()), &script, &clock);
    mount_stalled(&mut remote, 20, false);
    assert_eq!(script.hits().len(), 8);
    mount_stalled(&mut remote, 20, true);
    raster(remote.fixture.snapshot("cached").paint);
    assert_eq!(script.hits().len(), 8);
    assert!(!script.hits().iter().any(|hit| hit == URL));
}

#[test]
fn eight_network_requests_run_and_unmounting_frees_the_slots() {
    let script = Script::default();
    let (tx, rx) = oneshot::channel();
    script.enqueue(Box::pin(async { Ok(rx.await.unwrap()) }));
    for _ in 1..9 {
        script.enqueue(Box::pin(std::future::pending()));
    }
    let mut remote = Remote::new(None, &script, &Clock::default());
    mount_stalled(&mut remote, 12, false);
    assert_eq!(script.hits().len(), 8);
    assert!(tx.send(png()).is_ok());
    remote.fixture.settle();
    assert_eq!(script.hits().len(), 9);
    // First unmount the queued views. Only then release the active slots, so
    // the scheduler cannot start a waiter halfway through tearing down the row.
    let active = script.hits();
    remote.fixture.replace(Box::new(move |_, _| {
        use gpui::{IntoElement, ParentElement, div};
        use yard_ui::{Image, ImageSource};
        div()
            .children(active.iter().map(|url| {
                let index = url.rsplit('/').next().unwrap().parse::<usize>().unwrap();
                Image::new(ImageSource::Url(url.clone().into()))
                    .decorative()
                    .id(("stall", index))
            }))
            .into_any_element()
    }));
    remote.fixture.settle();
    mount_stalled(&mut remote, 0, false);
    script.respond(png());
    raster(remote.show(URL));
    assert_eq!(script.hits().len(), 10);
}
