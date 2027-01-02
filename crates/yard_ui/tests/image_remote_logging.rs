#[path = "support/image_remote.rs"]
#[allow(dead_code)]
mod remote;
#[path = "support/image.rs"]
#[allow(dead_code)]
mod support;

use remote::{Clock, Remote, Script, URL, cached_as, entries, fallback, png, raster, response};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};
use tracing::Level;
yard_log_capture::install_before_main!();
use yard_ui::image::test_support::RemoteImageLimits;

#[derive(Debug)]
struct Group {
    name: String,
    level: Level,
    fields: BTreeMap<String, String>,
    entered: bool,
    events: Vec<(Level, BTreeMap<String, String>)>,
}
fn snapshot(trace: &yard_log_capture::Trace) -> Vec<Group> {
    let groups = trace.groups();
    groups
        .iter()
        .filter(|g| matches!(g.name.as_str(), "image-load" | "image-cache"))
        .map(|g| {
            let events = trace
                .lines()
                .into_iter()
                .filter(|line| {
                    let mut id = line.group;
                    while let Some(current) = id {
                        if current == g.id {
                            return true;
                        }
                        let Some(parent) = groups.iter().find(|group| group.id == current) else {
                            break;
                        };
                        if matches!(
                            parent.name.as_str(),
                            "http-request" | "http-read-limited" | "image-load" | "image-cache"
                        ) {
                            break;
                        }
                        id = parent.parent;
                    }
                    false
                })
                .map(|line| {
                    (line.level, {
                        let mut fields = line.fields;
                        fields.insert("message".into(), line.message);
                        fields
                    })
                })
                .collect();
            Group {
                name: g.name.clone(),
                level: g.level,
                fields: g.fields.clone(),
                entered: g.entered,
                events,
            }
        })
        .collect()
}
#[test]
fn remote_load_and_cache_groups_capture_outcomes_without_private_data() {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let cache = tempfile::Builder::new()
            .prefix("private-image-cache-root")
            .tempdir()
            .unwrap();
        let script = Script::default();
        let clock = Clock::default();
        let second = "https://image-origin-secret.invalid/second-image";
        let bad = "https://image-origin-secret.invalid/invalid-image";
        let refused = "http://image-origin-secret.invalid/refused-image";

        {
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
        };

        let paths = entries(cache.path());
        assert_eq!(paths.len(), 1);
        let first_key = paths[0].file_stem().unwrap().to_str().unwrap().to_owned();
        let budget = paths[0].metadata().unwrap().len() as usize + 32;
        let transport = script.clone();
        script.respond(png());
        {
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
        };

        let groups = snapshot(trace);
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
                assert_eq!(group.fields["source"], "url");
                assert!(!group.fields.contains_key("result"));
                let (level, fields) = group.events.last().expect("missing load result line");
                assert_eq!(*level, Level::DEBUG);
                assert_eq!(
                    group
                        .events
                        .iter()
                        .filter(|(_, fields)| fields.contains_key("result"))
                        .count(),
                    1,
                    "{group:?}",
                );
                let result = fields["result"].as_str();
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
                let operation = group.fields["operation"].as_str();
                operations.insert(operation);
                if operation == "sweep" {
                    let evicted = group
                        .fields
                        .get("evicted")
                        .or_else(|| {
                            group
                                .events
                                .iter()
                                .find_map(|(_, fields)| fields.get("evicted"))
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

        let lines = format!(
            "{:?} {:?} {:?}",
            trace.groups(),
            trace.lines(),
            trace.records()
        );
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
    });
}
