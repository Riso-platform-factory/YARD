#![cfg(feature = "dev")]

#[path = "support/image_remote.rs"]
#[allow(dead_code)]
mod remote;
#[path = "support/image.rs"]
#[allow(dead_code)]
mod support;

use remote::{Clock, Remote, Script, URL, cached_as, entries, fallback, png, raster, response};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Debug,
    sync::{Arc, Mutex},
    time::Duration,
};
use tracing::{
    Event, Level, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
};
use tracing_subscriber::{Layer, layer::Context, prelude::*, registry::LookupSpan};
use yard_ui::image::test_support::RemoteImageLimits;

#[derive(Debug, Default)]
struct Fields(BTreeMap<&'static str, String>);

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name(), value.to_owned());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.0.insert(field.name(), format!("{value:?}"));
    }
}

#[derive(Debug)]
struct Group {
    name: &'static str,
    level: Level,
    fields: Fields,
    entered: bool,
    events: Vec<(Level, Fields)>,
}

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<Group>>>);

struct GroupIndex(usize);

impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for Capture {
    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, cx: Context<'_, S>) {
        let name = attrs.metadata().name();
        if matches!(name, "image-load" | "image-cache") {
            let mut fields = Fields::default();
            attrs.record(&mut fields);
            let mut groups = self.0.lock().unwrap();
            cx.span(id)
                .unwrap()
                .extensions_mut()
                .insert(GroupIndex(groups.len()));
            groups.push(Group {
                name,
                level: *attrs.metadata().level(),
                fields,
                entered: false,
                events: Vec::new(),
            });
        }
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, cx: Context<'_, S>) {
        let span = cx.span(id).unwrap();
        // Lifecycle snapshots image-load fields at group entry. Keep the existing
        // image-cache eviction assertion, which also inspects recorded fields.
        if span.name() == "image-cache"
            && let Some(index) = span.extensions().get::<GroupIndex>()
        {
            values.record(&mut self.0.lock().unwrap()[index.0].fields);
        }
    }

    fn on_enter(&self, id: &Id, cx: Context<'_, S>) {
        let span = cx.span(id).unwrap();
        if let Some(index) = span.extensions().get::<GroupIndex>() {
            self.0.lock().unwrap()[index.0].entered = true;
        }
    }

    fn on_event(&self, event: &Event<'_>, cx: Context<'_, S>) {
        if let Some(scope) = cx.event_scope(event) {
            for span in scope {
                // The image contract leaves the shared HTTP groups alone.
                if matches!(span.name(), "http-request" | "http-read-limited") {
                    break;
                }
                if let Some(index) = span.extensions().get::<GroupIndex>() {
                    let mut fields = Fields::default();
                    event.record(&mut fields);
                    self.0.lock().unwrap()[index.0]
                        .events
                        .push((*event.metadata().level(), fields));
                    break;
                }
            }
        }
    }
}

#[test]
fn remote_load_and_cache_groups_capture_outcomes_without_private_data() {
    let capture = Capture::default();
    let cache = tempfile::Builder::new()
        .prefix("private-image-cache-root")
        .tempdir()
        .unwrap();
    let script = Script::default();
    let clock = Clock::default();
    let second = "https://image-origin-secret.invalid/second-image";
    let bad = "https://image-origin-secret.invalid/invalid-image";
    let refused = "http://image-origin-secret.invalid/refused-image";

    tracing::subscriber::with_default(tracing_subscriber::registry().with(capture.clone()), || {
        script.respond(cached_as("max-age=5"));
        let mut first = Remote::new(Some(cache.path()), &script, &clock);
        raster(first.show(URL));

        raster(Remote::new(Some(cache.path()), &script, &clock).show(URL));
        first.advance(Duration::from_secs(6));
        script.offline();
        raster(Remote::new(Some(cache.path()), &script, &clock).show(URL));

        script.respond(response(200, "image/png", b"private-response-body"));
        let mut failed = Remote::new(Some(cache.path()), &script, &clock);
        fallback(failed.show(bad));
        fallback(failed.show(refused));
    });

    let paths = entries(cache.path());
    assert_eq!(paths.len(), 1);
    let first_key = paths[0].file_stem().unwrap().to_str().unwrap().to_owned();
    let budget = paths[0].metadata().unwrap().len() as usize + 32;
    let transport = script.clone();
    script.respond(png());
    tracing::subscriber::with_default(tracing_subscriber::registry().with(capture.clone()), || {
        raster(
            Remote::install(
                Some(cache.path()),
                &clock,
                RemoteImageLimits {
                    disk_bytes: budget,
                    ..RemoteImageLimits::default()
                },
                move |req| transport.send(req),
            )
            .show(second),
        );
    });

    let groups = capture.0.lock().unwrap();
    assert!(
        groups
            .iter()
            .all(|group| group.entered && group.level == Level::INFO)
    );
    let mut results = BTreeSet::new();
    let mut operations = BTreeSet::new();
    let mut swept_entries = 0usize;
    for group in groups.iter() {
        if group.name == "image-load" {
            assert_eq!(group.fields.0["source"], "url");
            assert!(!group.fields.0.contains_key("result"));
            let (level, fields) = group.events.last().expect("missing load result line");
            assert_eq!(*level, Level::DEBUG);
            assert_eq!(
                group
                    .events
                    .iter()
                    .filter(|(_, fields)| fields.0.contains_key("result"))
                    .count(),
                1,
                "{group:?}",
            );
            let result = fields.0["result"].as_str();
            results.insert(result);
            if result == "refused" {
                assert!(group.events.iter().any(|(level, _)| *level == Level::INFO));
                assert!(
                    group
                        .events
                        .iter()
                        .all(|(level, _)| !matches!(*level, Level::WARN | Level::ERROR))
                );
            }
        } else {
            let operation = group.fields.0["operation"].as_str();
            operations.insert(operation);
            if operation == "sweep" {
                let evicted = group
                    .fields
                    .0
                    .get("evicted")
                    .or_else(|| {
                        group
                            .events
                            .iter()
                            .find_map(|(_, fields)| fields.0.get("evicted"))
                    })
                    .expect("sweep must report an evicted count");
                swept_entries += evicted.parse::<usize>().expect("numeric count");
            }
        }
    }
    assert_eq!(
        results,
        BTreeSet::from(["cached", "failed", "loaded", "refused", "stale"])
    );
    assert_eq!(operations, BTreeSet::from(["read", "sweep", "write"]));
    assert_eq!(swept_entries, 1);

    let lines = format!("{groups:?}");
    let remaining = entries(cache.path());
    assert_eq!(remaining.len(), 1);
    for secret in [
        URL,
        second,
        bad,
        refused,
        "image-origin-secret.invalid",
        "private-image",
        "private-query",
        "/second-image",
        "/invalid-image",
        "/refused-image",
        cache.path().to_str().unwrap(),
        &first_key,
        remaining[0].file_stem().unwrap().to_str().unwrap(),
        "private-response-body",
        "private-transport-error",
    ] {
        assert!(
            !lines.contains(secret),
            "image group exposed {secret:?}: {lines}"
        );
    }
}
