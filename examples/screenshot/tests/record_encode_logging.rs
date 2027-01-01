//! Dedicated logging test binary for GIF size-limit refusal.
#![allow(unexpected_cfgs)]
#![cfg(feature = "record")]

#[path = "record_support/mod.rs"]
mod support;

use screenshot::record::{MAX_GIF_BYTES, write_gif};
use support::{extract_numbers, noisy_oversized_frames};
use tracing::Level;

#[test]
fn oversized_gif_refusal_logs_error_with_size_and_writes_no_file() {
    let folder = tempfile::tempdir().expect("tempdir creates");
    let out = folder.path().join("oversized.gif");
    let frames = noisy_oversized_frames();

    let (result, lines) = yard_log_capture::capture_trace(|trace| {
        let _group = tracing::info_span!(
            "tour-record",
            tour = "recorder_fixture",
            case = "size-limit"
        )
        .entered();
        let result = write_gif(&frames, &out);
        (result, trace.lines())
    });

    let err = result.expect_err("oversized GIF must be refused");
    assert!(!out.exists(), "refused GIF must not create an output file");
    assert!(
        extract_numbers(&err)
            .into_iter()
            .any(|n| n > MAX_GIF_BYTES as u64),
        "error must name the oversized size, got: {err}"
    );

    let has_size_error = lines.iter().any(|ev| {
        if ev.level != Level::ERROR {
            return false;
        }
        std::iter::once(ev.message.as_str())
            .chain(ev.fields.values().map(String::as_str))
            .flat_map(extract_numbers)
            .any(|n| n > MAX_GIF_BYTES as u64)
    });
    assert!(
        has_size_error,
        "expected an ERROR event naming the oversized byte count (> {MAX_GIF_BYTES}), captured: {lines:?}"
    );
}
