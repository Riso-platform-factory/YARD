//! End-to-end acceptance tests for the headless GIF recorder running on the
//! small `recorder_fixture` view through `screenshot record`.
#![allow(unexpected_cfgs)]
#![cfg(feature = "record")]

#[path = "record_support/mod.rs"]
mod support;

use gif::Repeat;
use screenshot::record::{HEIGHT, MAX_GIF_BYTES, MAX_PALETTE_COLORS, WIDTH};
use std::fs;
use support::{
    composite_frames, decode_gif_file, diff_pixel_count, run_record_fixture, total_duration_ms,
    write_storyboard,
};

#[test]
fn records_960x600_at_scale_1_loops_forever_and_respects_palette_limit() {
    let folder = tempfile::tempdir().expect("tempdir creates");
    let storyboard = write_storyboard(
        folder.path(),
        "scale.toml",
        r#"
alt = "Fixture initial view and left click"
caption = "Click the fixture button."

[[step]]
hold = 2000

[[step]]
click = "fixture-click-button"
hold = 2500
"#,
    );
    let out = folder.path().join("scale.gif");
    let output = run_record_fixture(&storyboard, &out);
    let trace = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "recorder failed:\n{trace}");

    let raw_len = fs::metadata(&out).expect("GIF file written").len() as usize;
    assert!(
        raw_len > 0 && raw_len <= MAX_GIF_BYTES,
        "GIF byte size {raw_len} must be within 1..={MAX_GIF_BYTES}"
    );

    let gif = decode_gif_file(&out);
    assert_eq!(u32::from(gif.width), WIDTH);
    assert_eq!(u32::from(gif.height), HEIGHT);
    assert_eq!(gif.repeat, Repeat::Infinite);
    assert!(
        !gif.global_palette.is_empty() && gif.global_palette.len() <= MAX_PALETTE_COLORS * 3,
        "global palette must have 1..=128 entries, got {} bytes",
        gif.global_palette.len()
    );
    for (idx, frame) in gif.frames.iter().enumerate() {
        assert!(
            frame.palette.is_none(),
            "frame {idx} must use the global palette, not a local palette"
        );
    }
    assert_eq!(total_duration_ms(&gif), 4_500);

    // `recorder_fixture` places a distinct corner marker near bottom-right (880..940, 520..580).
    // If the window drew at scale 2 and cropped to (0..960, 0..600), that marker would be off-canvas.
    let snapshots = composite_frames(&gif);
    let width = usize::from(gif.width);
    let bg = snapshots[0][10 * width + 10];
    let mut corner_diff = 0usize;
    for y in 520..580 {
        for x in 880..940 {
            if snapshots[0][y * width + x] != bg {
                corner_diff += 1;
            }
        }
    }
    assert!(
        corner_diff > 100,
        "expected bottom-right scale-1 marker in (880..940, 520..580) to be visible (found {corner_diff} non-background pixels)"
    );
}

#[test]
fn click_hover_type_and_key_act_through_real_input_and_change_the_frame() {
    let folder = tempfile::tempdir().expect("tempdir creates");
    let storyboard = write_storyboard(
        folder.path(),
        "inputs.toml",
        r#"
alt = "Fixture exercising click, right click, hover, type and key steps"
caption = "Each step acts through real pointer or keyboard input."

[[step]]
hold = 1000

[[step]]
click = "fixture-click-button"
hold = 1000

[[step]]
click = "fixture-click-button"
button = "right"
hold = 1000

[[step]]
hover = "fixture-hover-target"
hold = 1000

[[step]]
click = "fixture-text-input"
hold = 1000

[[step]]
type = "Hello"
hold = 1000

[[step]]
click = "fixture-key-target"
hold = 1000

[[step]]
key = "down"
hold = 1000
"#,
    );
    let out = folder.path().join("inputs.gif");
    let output = run_record_fixture(&storyboard, &out);
    let trace = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "recorder failed:\n{trace}");

    let gif = decode_gif_file(&out);
    assert_eq!(total_duration_ms(&gif), 8_000);
    // At minimum, initial + left click + right click + hover + type + key must all change the frame.
    assert!(
        gif.frames.len() >= 6,
        "expected at least 6 distinct frames across click/right-click/hover/type/key, got {}",
        gif.frames.len()
    );

    let snapshots = composite_frames(&gif);
    for (idx, pair) in snapshots.windows(2).enumerate() {
        assert!(
            diff_pixel_count(&pair[0], &pair[1]) > 0,
            "consecutive kept frames {idx} and {} must visibly differ",
            idx + 1
        );
    }

    // Step 1 (default left click) and Step 2 (right click) must both change pixels
    // through the mouse handler and produce distinct states from each other and Frame 0.
    assert!(
        diff_pixel_count(&snapshots[0], &snapshots[1]) > 50,
        "left click must change the fixture via its mouse handler"
    );
    assert!(
        diff_pixel_count(&snapshots[1], &snapshots[2]) > 50,
        "right click must produce a distinct state from left click"
    );

    // Every frame after the first holds only a changed rectangle with a transparent index.
    for (idx, frame) in gif.frames.iter().enumerate().skip(1) {
        assert!(
            frame.width < gif.width || frame.height < gif.height,
            "frame {idx} should crop to the changed rectangle, got {}x{}",
            frame.width,
            frame.height
        );
        assert!(
            frame.transparent.is_some(),
            "frame {idx} must carry a transparent index for unchanged pixels"
        );
    }
}

#[test]
fn identical_frames_merge_and_wait_advances_clock_without_emitting_a_frame() {
    let folder = tempfile::tempdir().expect("tempdir creates");

    // Part A: static screen across `wait` produces identical frames that merge into one frame.
    let merge_board = write_storyboard(
        folder.path(),
        "merge.toml",
        r#"
alt = "Static fixture merging two identical frames"
caption = "Identical consecutive frames merge their holds."

[[step]]
hold = 2000

[[step]]
wait = 200

[[step]]
hold = 2500
"#,
    );
    let merge_out = folder.path().join("merge.gif");
    let output = run_record_fixture(&merge_board, &merge_out);
    let trace = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "merge recording failed:\n{trace}");

    let merged_gif = decode_gif_file(&merge_out);
    assert_eq!(
        merged_gif.frames.len(),
        1,
        "two identical frames separated only by an idle wait must merge into one frame"
    );
    assert_eq!(total_duration_ms(&merged_gif), 4_500);

    // Part B: `wait` advances the application's clock to fire a 1500 ms timer without taking a frame.
    let wait_board = write_storyboard(
        folder.path(),
        "wait.toml",
        r#"
alt = "Fixture timer firing after wait step"
caption = "Wait lets time pass without emitting a frame."

[[step]]
hold = 1500

[[step]]
click = "fixture-delayed-trigger"
hold = 1500

[[step]]
wait = 1600

[[step]]
hold = 1500
"#,
    );
    let wait_out = folder.path().join("wait.gif");
    let output = run_record_fixture(&wait_board, &wait_out);
    let trace = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "wait recording failed:\n{trace}");

    let wait_gif = decode_gif_file(&wait_out);
    assert_eq!(
        total_duration_ms(&wait_gif),
        4_500,
        "wait = 1600 must not emit a frame or add to GIF playback duration"
    );
    assert!(
        wait_gif.frames.len() >= 2,
        "delayed timer must change the frame after wait = 1600"
    );
    let snapshots = composite_frames(&wait_gif);
    let last = snapshots.len() - 1;
    assert!(
        diff_pixel_count(&snapshots[last - 1], &snapshots[last]) > 50,
        "the frame captured after wait = 1600 must reflect the completed 1500 ms timer"
    );
}

#[test]
fn appearance_defaults_to_light_and_supports_dark() {
    let folder = tempfile::tempdir().expect("tempdir creates");
    let light_board = write_storyboard(
        folder.path(),
        "light.toml",
        r#"
alt = "Default light appearance"
caption = "Light theme by default."

[[step]]
hold = 4000
"#,
    );
    let dark_board = write_storyboard(
        folder.path(),
        "dark.toml",
        r#"
alt = "Dark appearance"
caption = "Dark theme when requested."
appearance = "dark"

[[step]]
hold = 4000
"#,
    );

    let light_out = folder.path().join("light.gif");
    let light_run = run_record_fixture(&light_board, &light_out);
    let light_trace = String::from_utf8_lossy(&light_run.stderr);
    assert!(
        light_run.status.success(),
        "light recording failed:\n{light_trace}"
    );
    assert!(
        light_trace.contains("theme-apply{mode=light, theme=One Light}"),
        "default appearance must apply One Light, got:\n{light_trace}"
    );

    let dark_out = folder.path().join("dark.gif");
    let dark_run = run_record_fixture(&dark_board, &dark_out);
    let dark_trace = String::from_utf8_lossy(&dark_run.stderr);
    assert!(
        dark_run.status.success(),
        "dark recording failed:\n{dark_trace}"
    );
    assert!(
        dark_trace.contains("theme-apply{mode=dark, theme=One Dark}"),
        "dark appearance must apply One Dark, got:\n{dark_trace}"
    );

    let light_gif = decode_gif_file(&light_out);
    let dark_gif = decode_gif_file(&dark_out);
    let light_bg = composite_frames(&light_gif)[0][10 * usize::from(light_gif.width) + 10];
    let dark_bg = composite_frames(&dark_gif)[0][10 * usize::from(dark_gif.width) + 10];
    let light_luma = u16::from(light_bg[0]) + u16::from(light_bg[1]) + u16::from(light_bg[2]);
    let dark_luma = u16::from(dark_bg[0]) + u16::from(dark_bg[1]) + u16::from(dark_bg[2]);
    assert!(
        light_luma > dark_luma + 100,
        "light background {light_bg:?} should be clearly brighter than dark background {dark_bg:?}"
    );
}

#[test]
fn selector_matching_nothing_stops_names_step_index_and_writes_no_file() {
    let folder = tempfile::tempdir().expect("tempdir creates");
    let storyboard = write_storyboard(
        folder.path(),
        "missing-selector.toml",
        r#"
alt = "Missing selector refusal"
caption = "Step 1 references a selector that does not exist."

[[step]]
hold = 2000

[[step]]
click = "fixture-does-not-exist"
hold = 2500
"#,
    );
    let out = folder.path().join("missing.gif");
    let output = run_record_fixture(&storyboard, &out);
    let trace = String::from_utf8_lossy(&output.stderr);

    assert!(
        !output.status.success(),
        "recording with a missing selector must fail:\n{trace}"
    );
    assert!(
        !out.exists(),
        "no output file may be written when a selector matches nothing"
    );
    assert!(
        trace.contains("fixture-does-not-exist")
            && (trace.contains("step=1") || trace.contains("step 1") || trace.contains("index=1")),
        "refusal must name step index 1 and the missing selector, got:\n{trace}"
    );
}
