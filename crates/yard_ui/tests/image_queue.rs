#[path = "support/image_remote.rs"]
#[allow(dead_code)]
mod remote;
#[path = "support/image.rs"]
#[allow(dead_code)]
mod support;

use futures::channel::oneshot;
use gpui::{AssetSource, IntoElement, ParentElement, SharedString, div};
use image::{
    ExtendedColorType, ImageEncoder,
    codecs::png::{CompressionType, FilterType, PngEncoder},
};
use std::{
    borrow::Cow,
    fs, io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, SystemTime},
};
use support::{Fixture, JPEG, PNG};
yard_log_capture::install_before_main!();
use yard_ui::{
    Image, ImageSource,
    image::test_support::{
        Paint, RemoteImageLimits, RemoteTransport, install_remote_images_for_test,
        with_remote_transport_for_test,
    },
};

fn is_red(rgba: [u8; 4]) -> bool {
    rgba[0] > 245 && rgba[1] < 10 && rgba[2] < 10 && rgba[3] == 255
}

fn is_blue(rgba: [u8; 4]) -> bool {
    rgba[0] < 10 && rgba[1] < 10 && rgba[2] > 245 && rgba[3] == 255
}

fn pixel(paint: &Paint) -> [u8; 4] {
    match paint {
        Paint::Raster { rgba_at_origin, .. } => *rgba_at_origin,
        other => panic!("expected raster paint, got {other:?}"),
    }
}

fn install_remote(
    fixture: &mut Fixture,
    cache_dir: Option<&std::path::Path>,
    script: &remote::Script,
    clock: Arc<Mutex<SystemTime>>,
) {
    let transport = script.clone();
    fixture.cx.update(|cx| {
        install_remote_images_for_test(
            cx,
            cache_dir.map(std::path::Path::to_owned),
            Arc::new(move |req| transport.send(req)),
            Arc::new(move || *clock.lock().unwrap()),
            RemoteImageLimits::default(),
        );
    });
}

fn transport(script: &remote::Script) -> RemoteTransport {
    let script = script.clone();
    Arc::new(move |req| script.send(req))
}

struct CountingAssets {
    calls: AtomicUsize,
}

impl CountingAssets {
    fn new() -> Self {
        Self {
            calls: AtomicUsize::new(0),
        }
    }

    fn count(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl AssetSource for CountingAssets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if path.starts_with("icons/") {
            return yard_ui::Assets.load(path);
        }
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(path.starts_with("sample/").then_some(Cow::Borrowed(PNG)))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

fn large_l8_png() -> Vec<u8> {
    // 2897 × 2897 = 8,392,609 pixels; at 4 bytes/pixel that is 33,570,436 bytes (> 32 MiB),
    // so the decoder takes the single large-decode slot while staying compact on disk/wire.
    let mut data = Vec::new();
    PngEncoder::new_with_quality(&mut data, CompressionType::Fast, FilterType::NoFilter)
        .write_image(&vec![255; 2897 * 2897], 2897, 2897, ExtendedColorType::L8)
        .unwrap();
    data
}

fn file_reads(trace: &yard_log_capture::Trace) -> usize {
    trace
        .lines()
        .iter()
        .filter(|line| line.fields.contains_key("encoded_file_bytes_read"))
        .count()
}
fn disk_hits(trace: &yard_log_capture::Trace) -> usize {
    trace
        .lines()
        .iter()
        .filter(|line| {
            line.message.contains("read disk image cache")
                && line.fields.get("hit").is_some_and(|hit| hit == "true")
        })
        .count()
}
#[test]
fn ordinary_and_injected_transports_share_the_limit_of_eight_requests() {
    yard_log_capture::capture_logs_on_all_threads(|_trace| {
        let ordinary = remote::Script::default();
        let injected = remote::Script::default();
        let mut senders = Vec::new();
        for script in [&ordinary, &injected] {
            for _ in 0..6 {
                let (tx, rx) = oneshot::channel();
                senders.push(tx);
                script.enqueue(Box::pin(async move { Ok(rx.await.unwrap()) }));
            }
        }

        let clock = Arc::new(Mutex::new(SystemTime::UNIX_EPOCH + remote::DAY * 20_000));
        let mut fixture = Fixture::new(Box::new(|_, _| div().into_any_element()));
        install_remote(&mut fixture, None, &ordinary, clock);
        let inj = transport(&injected);

        // 6 ordinary across hosts a/b + 6 injected across hosts c/d = 12 total (at most 3 per host).
        fixture.replace(Box::new(move |_, _| {
            div()
                .children((0usize..6).map(|i| {
                    let host = if i % 2 == 0 { "a" } else { "b" };
                    Image::new(ImageSource::Url(
                        format!("https://{host}.invalid/{i}").into(),
                    ))
                    .decorative()
                    .id(("ord", i))
                }))
                .children((0usize..6).map(|i| {
                    let host = if i % 2 == 0 { "c" } else { "d" };
                    with_remote_transport_for_test(
                        Image::new(ImageSource::Url(
                            format!("https://{host}.invalid/{i}").into(),
                        ))
                        .decorative()
                        .id(("inj", i)),
                        inj.clone(),
                    )
                }))
                .into_any_element()
        }));
        fixture.settle();

        let started = ordinary.hits().len() + injected.hits().len();
        assert_eq!(
            started,
            8,
            "ordinary ({}) + injected ({}) must share the cap of 8",
            ordinary.hits().len(),
            injected.hits().len()
        );

        drop(senders);
    });
}

#[test]
fn host_cap_of_four_preserves_order_unblocks_on_drop_and_leaves_room_for_other_hosts_and_locals() {
    yard_log_capture::capture_logs_on_all_threads(|_trace| {
        let dir = tempfile::tempdir().unwrap();
        let local_file = dir.path().join("local.png");
        fs::write(&local_file, PNG).unwrap();

        let assets = Arc::new(CountingAssets::new());
        let script = remote::Script::default();
        let mut stalled = Vec::new();
        for i in 0..8 {
            // The fast host makes the fifth request, before any slow slot is freed.
            if i == 4 {
                script.respond(remote::response(200, "image/jpeg", JPEG));
            }
            let (tx, rx) = oneshot::channel();
            stalled.push(tx);
            script.enqueue(Box::pin(async move { Ok(rx.await.unwrap()) }));
        }

        let clock = Arc::new(Mutex::new(SystemTime::UNIX_EPOCH + remote::DAY * 20_000));
        let mut fixture = Fixture::with_assets(Box::new(|_, _| div().into_any_element()), assets);
        install_remote(&mut fixture, None, &script, clock);

        let mount_slow = |fixture: &mut Fixture, start: usize, extras: bool| {
            let file = local_file.clone();
            fixture.replace(Box::new(move |_, _| {
                let mut row = div().children((start..8).map(|i| {
                    Image::new(ImageSource::Url(format!("https://slow.invalid/{i}").into()))
                        .decorative()
                        .id(("slow", i))
                }));
                if extras {
                    row = row
                        .child(
                            Image::new(ImageSource::Url("https://fast.invalid/0".into()))
                                .decorative()
                                .id("fast"),
                        )
                        .child(
                            Image::new(ImageSource::Asset("sample/red.png".into()))
                                .decorative()
                                .id("asset"),
                        )
                        .child(
                            Image::new(ImageSource::File(file.clone()))
                                .decorative()
                                .id("file"),
                        );
                }
                row.into_any_element()
            }));
            fixture.settle();
        };

        mount_slow(&mut fixture, 0, false);
        let mut initial = script.hits();
        initial.sort();
        assert_eq!(
            initial,
            [
                "https://slow.invalid/0",
                "https://slow.invalid/1",
                "https://slow.invalid/2",
                "https://slow.invalid/3",
            ]
        );

        // While all four slow.invalid requests stall, another host and local images still load.
        mount_slow(&mut fixture, 0, true);
        assert!(is_blue(pixel(&fixture.snapshot("fast").paint)));
        assert!(is_red(pixel(&fixture.snapshot("asset").paint)));
        assert!(is_red(pixel(&fixture.snapshot("file").paint)));
        assert_eq!(script.hits().len(), 5);
        assert_eq!(
            script.hits().last().map(String::as_str),
            Some("https://fast.invalid/0")
        );

        // Dropping stalled images one by one starts the queued images in FIFO order.
        for (start, expected_next) in [(1, 4), (2, 5), (3, 6), (4, 7)] {
            mount_slow(&mut fixture, start, true);
            let hits = script.hits();
            assert_eq!(hits.len(), 5 + start);
            assert_eq!(
                hits.last().map(String::as_str),
                Some(format!("https://slow.invalid/{expected_next}").as_str())
            );
        }

        drop(stalled);
    });
}

#[test]
fn ordinary_and_injected_transports_share_the_per_host_cap_of_four() {
    yard_log_capture::capture_logs_on_all_threads(|_trace| {
        let ordinary = remote::Script::default();
        let injected = remote::Script::default();
        let mut senders = Vec::new();
        for script in [&ordinary, &injected] {
            for _ in 0..3 {
                let (tx, rx) = oneshot::channel();
                senders.push(tx);
                script.enqueue(Box::pin(async move { Ok(rx.await.unwrap()) }));
            }
        }

        let clock = Arc::new(Mutex::new(SystemTime::UNIX_EPOCH + remote::DAY * 20_000));
        let mut fixture = Fixture::new(Box::new(|_, _| div().into_any_element()));
        install_remote(&mut fixture, None, &ordinary, clock);
        let inj = transport(&injected);

        fixture.replace(Box::new(move |_, _| {
            div()
                .children((0usize..3).map(|i| {
                    Image::new(ImageSource::Url(
                        format!("https://shared.invalid/ord/{i}").into(),
                    ))
                    .decorative()
                    .id(("ord", i))
                }))
                .children((0usize..3).map(|i| {
                    with_remote_transport_for_test(
                        Image::new(ImageSource::Url(
                            format!("https://shared.invalid/inj/{i}").into(),
                        ))
                        .decorative()
                        .id(("inj", i)),
                        inj.clone(),
                    )
                }))
                .into_any_element()
        }));
        fixture.settle();

        assert_eq!(
            ordinary.hits().len() + injected.hits().len(),
            4,
            "ordinary ({}) + injected ({}) must share the per-host cap of 4",
            ordinary.hits().len(),
            injected.hits().len()
        );
        drop(senders);
    });
}

#[test]
fn paused_decodes_keep_delivered_url_requests_bounded_at_eight_until_resumed() {
    yard_log_capture::capture_logs_on_all_threads(|_trace| {
        let script = remote::Script::default();
        for _ in 0..12 {
            script.respond(remote::png());
        }
        let clock = Arc::new(Mutex::new(SystemTime::UNIX_EPOCH + remote::DAY * 20_000));
        let mut fixture = Fixture::new(Box::new(|_, _| div().into_any_element()));
        install_remote(&mut fixture, None, &script, clock);
        fixture.probe.pause_decodes();

        fixture.replace(Box::new(|_, _| {
            div()
                .children((0usize..12).map(|i| {
                    Image::new(ImageSource::Url(
                        format!("https://h{}.invalid/img/{i}", i % 4).into(),
                    ))
                    .decorative()
                    .id(("url", i))
                }))
                .into_any_element()
        }));
        fixture.settle();

        assert_eq!(
            script.hits().len(),
            8,
            "a network slot must stay held until its body is decoded or dropped"
        );
        assert_eq!(fixture.probe.waiting_decodes().len(), 3);

        fixture.probe.resume_decodes();
        fixture.settle();
        assert_eq!(script.hits().len(), 12);
        for i in 0usize..12 {
            assert!(is_red(pixel(
                &fixture.probe.snapshot(("url", i)).unwrap().paint
            )));
        }
    });
}

#[test]
fn paused_decodes_keep_asset_loads_bounded_at_eight_until_resumed() {
    yard_log_capture::capture_logs_on_all_threads(|_trace| {
        let assets = Arc::new(CountingAssets::new());
        let mut fixture =
            Fixture::with_assets(Box::new(|_, _| div().into_any_element()), assets.clone());
        fixture.probe.pause_decodes();

        fixture.replace(Box::new(|_, _| {
            div()
                .children((0usize..12).map(|i| {
                    Image::new(ImageSource::Asset(format!("sample/{i}.png").into()))
                        .decorative()
                        .id(("asset", i))
                }))
                .into_any_element()
        }));
        fixture.settle();

        assert_eq!(
            assets.count(),
            8,
            "expected exactly 8 asset loads held before decode"
        );
        assert_eq!(fixture.probe.waiting_decodes().len(), 3);

        fixture.probe.resume_decodes();
        fixture.settle();
        assert_eq!(assets.count(), 12);
        for i in 0usize..12 {
            assert!(is_red(pixel(
                &fixture.probe.snapshot(("asset", i)).unwrap().paint
            )));
        }
    });
}

fn seed_expired_entry(
    cache_dir: &std::path::Path,
    url: &str,
    reply: yard_http::http_client::Response<yard_http::http_client::AsyncBody>,
    t0: SystemTime,
) -> std::path::PathBuf {
    let script = remote::Script::default();
    script.respond(reply);
    let clock = Arc::new(Mutex::new(t0));
    let mut fixture = Fixture::new(Box::new(|_, _| div().into_any_element()));
    install_remote(&mut fixture, Some(cache_dir), &script, clock);
    let u = url.to_owned();
    fixture.replace(Box::new(move |_, _| {
        Image::new(ImageSource::Url(u.clone().into()))
            .decorative()
            .id("seed")
            .into_any_element()
    }));
    fixture.settle();
    assert!(matches!(
        fixture.snapshot("seed").paint,
        Paint::Raster { .. }
    ));
    remote::entries(cache_dir)
        .into_iter()
        .next()
        .expect("seeded disk entry")
}

#[test]
fn expired_disk_entry_rereads_after_failure_and_reflects_deletion_replacement_or_presence() {
    yard_log_capture::capture_logs_on_all_threads(|_trace| {
        let t0 = SystemTime::UNIX_EPOCH + remote::DAY * 20_000;
        let t1 = t0 + Duration::from_secs(2);

        // 1. Deleted while request waits -> fails (bytes were not kept).
        {
            let cache = tempfile::tempdir().unwrap();
            let entry = seed_expired_entry(
                cache.path(),
                remote::URL,
                remote::cached_as("max-age=0"),
                t0,
            );
            let script = remote::Script::default();
            let (tx, rx) = oneshot::channel::<gpui::Result<_>>();
            script.enqueue(Box::pin(async move { rx.await.unwrap() }));

            let mut fixture = Fixture::new(Box::new(|_, _| div().into_any_element()));
            install_remote(
                &mut fixture,
                Some(cache.path()),
                &script,
                Arc::new(Mutex::new(t1)),
            );
            fixture.replace(Box::new(|_, _| {
                Image::new(ImageSource::Url(remote::URL.into()))
                    .decorative()
                    .id("img")
                    .into_any_element()
            }));
            fixture.settle();
            assert_eq!(script.hits(), [remote::URL]);

            fs::remove_file(&entry).unwrap();
            assert!(tx.send(Err(io::Error::other("offline").into())).is_ok());
            fixture.settle();
            assert!(matches!(fixture.snapshot("img").paint, Paint::Fallback));
        }

        // 2. Not deleted while request waits -> stale picture shows as today.
        {
            let cache = tempfile::tempdir().unwrap();
            let _entry = seed_expired_entry(
                cache.path(),
                remote::URL,
                remote::cached_as("max-age=0"),
                t0,
            );
            let script = remote::Script::default();
            let (tx, rx) = oneshot::channel::<gpui::Result<_>>();
            script.enqueue(Box::pin(async move { rx.await.unwrap() }));

            let mut fixture = Fixture::new(Box::new(|_, _| div().into_any_element()));
            install_remote(
                &mut fixture,
                Some(cache.path()),
                &script,
                Arc::new(Mutex::new(t1)),
            );
            fixture.replace(Box::new(|_, _| {
                Image::new(ImageSource::Url(remote::URL.into()))
                    .decorative()
                    .id("img")
                    .into_any_element()
            }));
            fixture.settle();
            assert_eq!(script.hits(), [remote::URL]);

            assert!(tx.send(Err(io::Error::other("offline").into())).is_ok());
            fixture.settle();
            assert!(is_red(pixel(&fixture.snapshot("img").paint)));
        }

        // 3. Replaced while request waits -> replacement picture shows.
        {
            let cache = tempfile::tempdir().unwrap();
            let other_cache = tempfile::tempdir().unwrap();
            let entry = seed_expired_entry(
                cache.path(),
                remote::URL,
                remote::cached_as("max-age=0"),
                t0,
            );
            let mut blue_reply = remote::response(200, "image/jpeg", JPEG);
            blue_reply
                .headers_mut()
                .insert("cache-control", "max-age=0".parse().unwrap());
            let replacement = seed_expired_entry(other_cache.path(), remote::URL, blue_reply, t0);

            let script = remote::Script::default();
            let (tx, rx) = oneshot::channel::<gpui::Result<_>>();
            script.enqueue(Box::pin(async move { rx.await.unwrap() }));

            let mut fixture = Fixture::new(Box::new(|_, _| div().into_any_element()));
            install_remote(
                &mut fixture,
                Some(cache.path()),
                &script,
                Arc::new(Mutex::new(t1)),
            );
            fixture.replace(Box::new(|_, _| {
                Image::new(ImageSource::Url(remote::URL.into()))
                    .decorative()
                    .id("img")
                    .into_any_element()
            }));
            fixture.settle();
            assert_eq!(script.hits(), [remote::URL]);

            fs::copy(&replacement, &entry).unwrap();
            assert!(tx.send(Err(io::Error::other("offline").into())).is_ok());
            fixture.settle();
            assert!(is_blue(pixel(&fixture.snapshot("img").paint)));
        }
    });
}

#[test]
fn mixed_expired_entries_files_large_photos_and_small_images_all_finish() {
    yard_log_capture::capture_logs_on_all_threads(|_trace| {
        const EXPIRED: usize = 100;
        const FILES: usize = 12;
        const PHOTOS: usize = 3;
        const SMALL_ASSETS: usize = 12;

        let t0 = SystemTime::UNIX_EPOCH + remote::DAY * 20_000;
        let t1 = t0 + Duration::from_secs(2);
        let cache = tempfile::tempdir().unwrap();
        let files_dir = tempfile::tempdir().unwrap();
        let large = large_l8_png();

        let urls: Vec<String> = (0..EXPIRED)
            .map(|i| format!("https://exp-{}.invalid/item/{i}", i % 10))
            .collect();

        // Seed all 100 expired disk entries in one fixture.
        {
            let script = remote::Script::default();
            for _ in 0..EXPIRED {
                script.respond(remote::cached_as("max-age=0"));
            }
            let mut seed = Fixture::new(Box::new(|_, _| div().into_any_element()));
            install_remote(
                &mut seed,
                Some(cache.path()),
                &script,
                Arc::new(Mutex::new(t0)),
            );
            let seed_urls = urls.clone();
            seed.replace(Box::new(move |_, _| {
                div()
                    .children(seed_urls.iter().enumerate().map(|(i, url)| {
                        Image::new(ImageSource::Url(url.clone().into()))
                            .decorative()
                            .id(("seed", i))
                    }))
                    .into_any_element()
            }));
            seed.settle();
            assert_eq!(remote::entries(cache.path()).len(), EXPIRED);
        }

        let file_paths: Vec<_> = (0..FILES)
            .map(|i| {
                let p = files_dir.path().join(format!("small-{i}.jpg"));
                fs::write(&p, JPEG).unwrap();
                p
            })
            .collect();
        let photo_paths: Vec<_> = (0..PHOTOS)
            .map(|i| {
                let p = files_dir.path().join(format!("photo-{i}.png"));
                fs::write(&p, &large).unwrap();
                p
            })
            .collect();

        let script = remote::Script::default();
        for i in 0..EXPIRED {
            if i % 2 == 0 {
                script.offline();
            } else if i == 1 || i == 3 {
                script.respond(remote::response(200, "image/png", &large));
            } else {
                script.respond(remote::png());
            }
        }

        let assets = Arc::new(CountingAssets::new());
        let mut fixture = Fixture::with_assets(Box::new(|_, _| div().into_any_element()), assets);
        install_remote(
            &mut fixture,
            Some(cache.path()),
            &script,
            Arc::new(Mutex::new(t1)),
        );

        fixture.replace(Box::new(move |_, _| {
            div()
                .children(urls.iter().enumerate().map(|(i, url)| {
                    Image::new(ImageSource::Url(url.clone().into()))
                        .decorative()
                        .id(("exp", i))
                }))
                .children(file_paths.iter().enumerate().map(|(i, p)| {
                    Image::new(ImageSource::File(p.clone()))
                        .decorative()
                        .id(("file", i))
                }))
                .children(photo_paths.iter().enumerate().map(|(i, p)| {
                    Image::new(ImageSource::File(p.clone()))
                        .decorative()
                        .id(("photo", i))
                }))
                .children((0..SMALL_ASSETS).map(|i| {
                    Image::new(ImageSource::Asset(format!("sample/{i}.png").into()))
                        .decorative()
                        .id(("asset", i))
                }))
                .into_any_element()
        }));
        fixture.settle();

        assert_eq!(script.hits().len(), EXPIRED);
        assert!(fixture.probe.waiting_decodes().is_empty());
        for i in 0..EXPIRED {
            assert!(
                matches!(
                    fixture.probe.snapshot(("exp", i)).unwrap().paint,
                    Paint::Raster { .. }
                ),
                "expired image {i} did not finish"
            );
        }
        for i in 0..FILES {
            assert!(
                matches!(
                    fixture.probe.snapshot(("file", i)).unwrap().paint,
                    Paint::Raster { .. }
                ),
                "file {i} did not finish"
            );
        }
        for i in 0..PHOTOS {
            assert!(
                matches!(
                    fixture.probe.snapshot(("photo", i)).unwrap().paint,
                    Paint::Raster { .. }
                ),
                "photo {i} did not finish"
            );
        }
        for i in 0..SMALL_ASSETS {
            assert!(
                matches!(
                    fixture.probe.snapshot(("asset", i)).unwrap().paint,
                    Paint::Raster { .. }
                ),
                "asset {i} did not finish"
            );
        }
    });
}

#[cfg(unix)]
fn run_fifo_test(use_symlink: bool) {
    use std::{fs::OpenOptions, os::unix::fs::symlink, process::Command, sync::mpsc, thread};

    let dir = tempfile::tempdir().unwrap();
    let fifo = dir.path().join("pipe");
    let status = Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .expect("run mkfifo");
    assert!(status.success(), "mkfifo failed: {status}");

    let target = if use_symlink {
        let link = dir.path().join("pipe-link");
        symlink(&fifo, &link).unwrap();
        link
    } else {
        fifo.clone()
    };

    let good = dir.path().join("good.png");
    fs::write(&good, PNG).unwrap();

    let (tx, rx) = mpsc::channel();
    let target_for_thread = target.clone();
    let handle = thread::spawn(move || {
        let mut fixture = Fixture::new(Box::new(|_, _| div().into_any_element()));
        let first = target_for_thread.clone();
        fixture.replace(Box::new(move |_, _| {
            Image::new(ImageSource::File(first.clone()))
                .decorative()
                .id("fifo")
                .into_any_element()
        }));
        fixture.settle();
        assert!(matches!(fixture.snapshot("fifo").paint, Paint::Fallback));

        let good_path = good.clone();
        fixture.replace(Box::new(move |_, _| {
            div()
                .child(
                    Image::new(ImageSource::File(target_for_thread.clone()))
                        .decorative()
                        .id("fifo"),
                )
                .child(
                    Image::new(ImageSource::File(good_path.clone()))
                        .decorative()
                        .id("after"),
                )
                .into_any_element()
        }));
        fixture.settle();
        assert!(matches!(fixture.snapshot("fifo").paint, Paint::Fallback));
        assert!(is_red(pixel(&fixture.snapshot("after").paint)));
        // The receiver may time out while diagnosing a blocked file read.
        tx.send(()).ok();
    });

    if rx.recv_timeout(Duration::from_secs(5)).is_err() {
        // Open read+write so POSIX wakes any blocked O_RDONLY opener without
        // blocking itself if no reader is waiting.
        for _ in 0..10 {
            OpenOptions::new().read(true).write(true).open(&fifo).ok();
            if rx.recv_timeout(Duration::from_millis(200)).is_ok() {
                break;
            }
        }
        let joined = handle.join();
        panic!(
            "FIFO file load timed out (use_symlink={use_symlink}); cleanup join ok={}",
            joined.is_ok()
        );
    }
    handle.join().expect("FIFO test worker panicked");
}

#[cfg(unix)]
#[test]
fn file_source_fifo_fails_without_blocking_later_files() {
    yard_log_capture::capture_logs_on_all_threads(|_trace| {
        run_fifo_test(false);
    });
}

#[cfg(unix)]
#[test]
fn file_source_symlink_to_fifo_fails_without_blocking_later_files() {
    yard_log_capture::capture_logs_on_all_threads(|_trace| {
        run_fifo_test(true);
    });
}

#[test]
fn paused_decodes_keep_file_reads_bounded_at_eight_until_resumed() {
    yard_log_capture::capture_logs_on_all_threads(|_trace| {
        let dir = tempfile::tempdir().unwrap();
        let paths: Vec<_> = (0..12)
            .map(|i| {
                let p = dir.path().join(format!("file-{i}.png"));
                fs::write(&p, PNG).unwrap();
                p
            })
            .collect();

        let mut fixture = Fixture::new(Box::new(|_, _| div().into_any_element()));
        fixture.probe.pause_decodes();

        {
            fixture.replace(Box::new(move |_, _| {
                div()
                    .children(paths.iter().enumerate().map(|(i, p)| {
                        Image::new(ImageSource::File(p.clone()))
                            .decorative()
                            .id(("file", i))
                    }))
                    .into_any_element()
            }));
            fixture.settle();

            assert_eq!(
                file_reads(_trace),
                8,
                "expected exactly 8 file reads held before decode"
            );
            assert_eq!(fixture.probe.waiting_decodes().len(), 3);

            fixture.probe.resume_decodes();
            fixture.settle();
        };

        assert_eq!(file_reads(_trace), 12);
        for i in 0usize..12 {
            assert!(is_red(pixel(
                &fixture.probe.snapshot(("file", i)).unwrap().paint
            )));
        }
    });
}

#[test]
fn paused_decodes_keep_disk_cached_url_reads_bounded_at_eight_until_resumed() {
    yard_log_capture::capture_logs_on_all_threads(|_trace| {
        let t0 = SystemTime::UNIX_EPOCH + remote::DAY * 20_000;
        let cache = tempfile::tempdir().unwrap();
        let urls: Vec<String> = (0..12)
            .map(|i| format!("https://disk-{}.invalid/item/{i}", i % 4))
            .collect();

        // Seed 12 fresh disk entries.
        {
            let script = remote::Script::default();
            for _ in 0..12 {
                script.respond(remote::png());
            }
            let mut seed = Fixture::new(Box::new(|_, _| div().into_any_element()));
            install_remote(
                &mut seed,
                Some(cache.path()),
                &script,
                Arc::new(Mutex::new(t0)),
            );
            let seed_urls = urls.clone();
            seed.replace(Box::new(move |_, _| {
                div()
                    .children(seed_urls.iter().enumerate().map(|(i, url)| {
                        Image::new(ImageSource::Url(url.clone().into()))
                            .decorative()
                            .id(("seed", i))
                    }))
                    .into_any_element()
            }));
            seed.settle();
            assert_eq!(remote::entries(cache.path()).len(), 12);
        }

        let script = remote::Script::default();
        let mut fixture = Fixture::new(Box::new(|_, _| div().into_any_element()));
        install_remote(
            &mut fixture,
            Some(cache.path()),
            &script,
            Arc::new(Mutex::new(t0)),
        );
        fixture.probe.pause_decodes();

        {
            fixture.replace(Box::new(move |_, _| {
                div()
                    .children(urls.iter().enumerate().map(|(i, url)| {
                        Image::new(ImageSource::Url(url.clone().into()))
                            .decorative()
                            .id(("disk", i))
                    }))
                    .into_any_element()
            }));
            fixture.settle();

            assert_eq!(
                disk_hits(_trace),
                8,
                "expected exactly 8 disk-cached URL reads held before decode"
            );
            assert_eq!(fixture.probe.waiting_decodes().len(), 3);
            assert!(script.hits().is_empty());

            fixture.probe.resume_decodes();
            fixture.settle();
        };

        assert_eq!(disk_hits(_trace), 12);
        assert!(script.hits().is_empty());
        for i in 0usize..12 {
            assert!(is_red(pixel(
                &fixture.probe.snapshot(("disk", i)).unwrap().paint
            )));
        }
    });
}

#[test]
fn paused_network_keeps_no_encoded_slot_for_twelve_expired_disk_entries() {
    yard_log_capture::capture_logs_on_all_threads(|_trace| {
        let t0 = SystemTime::UNIX_EPOCH + remote::DAY * 20_000;
        let t1 = t0 + Duration::from_secs(2);
        let cache = tempfile::tempdir().unwrap();
        let files_dir = tempfile::tempdir().unwrap();
        let urls: Vec<String> = (0..12)
            .map(|i| format!("https://exp-{}.invalid/item/{i}", i % 4))
            .collect();

        // Seed 12 expired disk entries across 4 hosts (3 per host).
        {
            let script = remote::Script::default();
            for _ in 0..12 {
                script.respond(remote::cached_as("max-age=0"));
            }
            let mut seed = Fixture::new(Box::new(|_, _| div().into_any_element()));
            install_remote(
                &mut seed,
                Some(cache.path()),
                &script,
                Arc::new(Mutex::new(t0)),
            );
            let seed_urls = urls.clone();
            seed.replace(Box::new(move |_, _| {
                div()
                    .children(seed_urls.iter().enumerate().map(|(i, url)| {
                        Image::new(ImageSource::Url(url.clone().into()))
                            .decorative()
                            .id(("seed", i))
                    }))
                    .into_any_element()
            }));
            seed.settle();
            assert_eq!(remote::entries(cache.path()).len(), 12);
        }

        let file_paths: Vec<_> = (0..8)
            .map(|i| {
                let p = files_dir.path().join(format!("local-{i}.png"));
                fs::write(&p, PNG).unwrap();
                p
            })
            .collect();

        let script = remote::Script::default();
        let mut senders = Vec::new();
        for _ in 0..12 {
            let (tx, rx) = oneshot::channel();
            senders.push(tx);
            script.enqueue(Box::pin(async move { Ok(rx.await.unwrap()) }));
        }

        let mut fixture = Fixture::new(Box::new(|_, _| div().into_any_element()));
        install_remote(
            &mut fixture,
            Some(cache.path()),
            &script,
            Arc::new(Mutex::new(t1)),
        );

        {
            let urls_initial = urls.clone();
            fixture.replace(Box::new(move |_, _| {
                div()
                    .children(urls_initial.iter().enumerate().map(|(i, url)| {
                        Image::new(ImageSource::Url(url.clone().into()))
                            .decorative()
                            .id(("exp", i))
                    }))
                    .into_any_element()
            }));
            fixture.settle();

            assert_eq!(script.hits().len(), 8);
            assert_eq!(
                disk_hits(_trace),
                12,
                "all 12 expired disk entries must release their encoded slot before waiting on the network"
            );

            // With 8 expired requests still paused on the network, all 8 encoded slots
            // must still be available to local files while decodes are paused.
            fixture.probe.pause_decodes();
            let urls_with_files = urls.clone();
            let files = file_paths.clone();
            fixture.replace(Box::new(move |_, _| {
                div()
                    .children(urls_with_files.iter().enumerate().map(|(i, url)| {
                        Image::new(ImageSource::Url(url.clone().into()))
                            .decorative()
                            .id(("exp", i))
                    }))
                    .children(files.iter().enumerate().map(|(i, p)| {
                        Image::new(ImageSource::File(p.clone()))
                            .decorative()
                            .id(("file", i))
                    }))
                    .into_any_element()
            }));
            fixture.settle();

            assert_eq!(
                file_reads(_trace),
                8,
                "waiting network requests must hold zero encoded slots"
            );
            assert_eq!(fixture.probe.waiting_decodes().len(), 3);
            assert_eq!(disk_hits(_trace), 12);

            fixture.probe.resume_decodes();
            for tx in senders.drain(..4) {
                assert!(tx.send(remote::png()).is_ok());
            }
            fixture.settle();
            assert_eq!(
                script.hits().len(),
                12,
                "all 12 expired disk entries must reach the network once slots open"
            );

            for tx in senders {
                assert!(tx.send(remote::png()).is_ok());
            }
            fixture.settle();
        };

        for i in 0usize..12 {
            assert!(is_red(pixel(
                &fixture.probe.snapshot(("exp", i)).unwrap().paint
            )));
        }
        for i in 0usize..8 {
            assert!(is_red(pixel(
                &fixture.probe.snapshot(("file", i)).unwrap().paint
            )));
        }
    });
}
