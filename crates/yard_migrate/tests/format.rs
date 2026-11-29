#![cfg(feature = "dev")]
//! Acceptance tests for `Format`'s invariant: `steps.len() == current - 1`
//! panics in debug builds through `yard_migrate::load`.

use serde_json::Value;
use yard_migrate::{Format, LoadStatus, MigrationStep, load};

fn noop_step(_: &mut Value) -> Result<(), String> {
    Ok(())
}

const ONE_STEP: &[MigrationStep] = &[noop_step];
const TWO_STEPS: &[MigrationStep] = &[noop_step, noop_step];

#[test]
fn valid_formats_do_not_panic() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("missing.json");

    let valid_formats = [
        Format {
            name: "v1",
            current: 1,
            steps: &[],
        },
        Format {
            name: "v2",
            current: 2,
            steps: ONE_STEP,
        },
        Format {
            name: "v3",
            current: 3,
            steps: TWO_STEPS,
        },
    ];

    for format in &valid_formats {
        let loaded = load(&path, format, Ok);
        assert!(matches!(loaded.status, LoadStatus::Missing));
        assert!(loaded.writable);
    }
}

#[cfg(debug_assertions)]
#[test]
#[should_panic]
fn current_zero_panics_in_debug_builds() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("missing.json");
    let invalid = Format {
        name: "bad-zero",
        current: 0,
        steps: &[],
    };
    let _ = load(&path, &invalid, Ok);
}

#[cfg(debug_assertions)]
#[test]
#[should_panic]
fn too_few_steps_panics_in_debug_builds() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("missing.json");
    let invalid = Format {
        name: "too-few",
        current: 3,
        steps: ONE_STEP,
    };
    let _ = load(&path, &invalid, Ok);
}

#[cfg(debug_assertions)]
#[test]
#[should_panic]
fn too_many_steps_panics_in_debug_builds() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("missing.json");
    let invalid = Format {
        name: "too-many",
        current: 1,
        steps: ONE_STEP,
    };
    let _ = load(&path, &invalid, Ok);
}

#[cfg(debug_assertions)]
#[test]
#[should_panic]
fn mismatch_panics_even_with_existing_file_in_debug_builds() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("existing.json");
    std::fs::write(&path, br#"{"version": 2}"#).unwrap();
    let invalid = Format {
        name: "existing-mismatch",
        current: 2,
        steps: TWO_STEPS,
    };
    let _ = load(&path, &invalid, Ok);
}
