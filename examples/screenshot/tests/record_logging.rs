//! Subprocess lifecycle logging acceptance tests for `screenshot record`.
//!
//! Each test spawns an isolated child process with `YARD_LIFECYCLE=info,screenshot=debug`,
//! avoiding shared process-wide tracing state per `AGENTS.md`.
#![allow(unexpected_cfgs)]
#![cfg(feature = "record")]

#[path = "record_support/mod.rs"]
mod support;

use std::fs;
use support::{decode_gif_file, run_record_fixture, total_duration_ms, write_storyboard};

#[test]
fn successful_recording_logs_tour_record_group_steps_at_debug_and_result_at_info() {
    let folder = tempfile::tempdir().expect("tempdir creates");
    let storyboard = write_storyboard(
        folder.path(),
        "logging.toml",
        r#"
alt = "Logging check"
caption = "Checks tour-record span, step DEBUG lines, and result INFO line."
case = "log-demo"

[[step]]
hold = 1000

[[step]]
click = "fixture-click-button"
hold = 1000

[[step]]
hover = "fixture-hover-target"
hold = 1000

[[step]]
key = "down"
hold = 1500
"#,
    );
    let out = folder.path().join("logging.gif");
    let output = run_record_fixture(&storyboard, &out);
    let trace = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "recording failed:\n{trace}");

    let raw_bytes = fs::metadata(&out).expect("GIF file exists").len();
    let gif = decode_gif_file(&out);
    let expected_frames = gif.frames.len();
    let expected_ms = total_duration_ms(&gif);

    // 1. `tour-record` group at INFO with `tour` and `case`.
    let group_open = trace.lines().any(|line| {
        line.contains("▶ [")
            && line.contains("tour-record{")
            && line.contains("tour=recorder_fixture")
            && line.contains("case=log-demo")
    });
    assert!(
        group_open,
        "expected `tour-record` group with `tour=recorder_fixture` and `case=log-demo`:\n{trace}"
    );

    // 2. Each step logged at DEBUG inside `tour-record` with `index` and `kind`.
    for (index, kind) in [(0, "capture"), (1, "click"), (2, "hover"), (3, "key")] {
        let index_field = format!("index={index}");
        let kind_field = format!("kind={kind}");
        let found = trace.lines().any(|line| {
            line.contains("DEBUG [")
                && line.contains("tour-record{")
                && line.contains(&index_field)
                && line.contains(&kind_field)
        });
        assert!(
            found,
            "expected DEBUG step line with `{index_field}` and `{kind_field}` inside `tour-record`:\n{trace}"
        );
    }

    // 3. Result logged at INFO inside `tour-record` with `frames`, `bytes`, and `ms`.
    let frames_field = format!("frames={expected_frames}");
    let bytes_field = format!("bytes={raw_bytes}");
    let ms_field = format!("ms={expected_ms}");
    let result_line = trace.lines().any(|line| {
        line.contains("INFO  [")
            && line.contains("tour-record{")
            && line.contains(&frames_field)
            && line.contains(&bytes_field)
            && line.contains(&ms_field)
    });
    assert!(
        result_line,
        "expected INFO result line inside `tour-record` with `{frames_field}`, `{bytes_field}`, `{ms_field}`:\n{trace}"
    );

    // 4. Group closes cleanly (no unknown errors).
    let closed_ok = trace.lines().any(|line| {
        (line.contains("✓ [") || line.contains("⚠ ["))
            && line.contains("tour-record{")
            && line.contains("tour=recorder_fixture")
    });
    assert!(
        closed_ok,
        "expected `tour-record` group to close cleanly:\n{trace}"
    );
    for line in trace.lines().filter(|line| line.contains(" ERROR ")) {
        assert!(
            line.contains("[known: "),
            "unexpected unknown ERROR during successful recording: {line}\n{trace}"
        );
    }
}

#[test]
fn refused_recording_logs_error_inside_tour_record_and_marks_group_failed() {
    let folder = tempfile::tempdir().expect("tempdir creates");
    let storyboard = write_storyboard(
        folder.path(),
        "refused.toml",
        r#"
alt = "Refused recording logging check"
caption = "Missing selector at step 1."
case = "bad-step"

[[step]]
hold = 2000

[[step]]
click = "no-such-selector"
hold = 2500
"#,
    );
    let out = folder.path().join("refused.gif");
    let output = run_record_fixture(&storyboard, &out);
    let trace = String::from_utf8_lossy(&output.stderr);

    assert!(
        !output.status.success(),
        "missing selector must exit non-zero:\n{trace}"
    );
    assert!(!out.exists(), "refused recording must write no file");

    let error_line = trace.lines().any(|line| {
        line.contains("ERROR [")
            && line.contains("tour-record{")
            && (line.contains("step=1") || line.contains("step 1") || line.contains("index=1"))
    });
    assert!(
        error_line,
        "expected ERROR line inside `tour-record` naming step 1:\n{trace}"
    );

    let failed_group = trace
        .lines()
        .any(|line| line.contains("✗ [") && line.contains("tour-record{"));
    assert!(
        failed_group,
        "expected `tour-record` group to close as failed (✗):\n{trace}"
    );
}

#[test]
fn invalid_storyboard_duration_logs_error_and_writes_no_file() {
    let folder = tempfile::tempdir().expect("tempdir creates");
    let storyboard = write_storyboard(
        folder.path(),
        "too-short.toml",
        r#"
alt = "Too short"
caption = "Under 4 seconds."

[[step]]
hold = 2000
"#,
    );
    let out = folder.path().join("too-short.gif");
    let output = run_record_fixture(&storyboard, &out);
    let trace = String::from_utf8_lossy(&output.stderr);

    assert!(
        !output.status.success(),
        "storyboard under 4 seconds must fail:\n{trace}"
    );
    assert!(!out.exists(), "invalid storyboard must write no file");
    assert!(
        trace.lines().any(|line| line.contains("ERROR [")),
        "expected refusal to log an ERROR line:\n{trace}"
    );
}
