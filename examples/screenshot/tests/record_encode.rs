//! Acceptance tests for frame merging, global 128-color palette without
//! dithering, changed-rectangle delta frames with transparency, infinite
//! looping, and the 800 KB size refusal.
#![allow(unexpected_cfgs)]
#![cfg(feature = "record")]

#[path = "record_support/mod.rs"]
mod support;

use gif::{DisposalMethod, Repeat};
use image::{Rgba, RgbaImage};
use screenshot::record::{
    CapturedFrame, HEIGHT, MAX_GIF_BYTES, MAX_PALETTE_COLORS, WIDTH, encode_gif, merge_frames,
    write_gif,
};
use std::collections::BTreeSet;
use support::{
    composite_frames, decode_gif_bytes, extract_numbers, noisy_oversized_frames, palette_rgb,
    solid_frame, total_duration_ms,
};

#[test]
fn merge_frames_adds_identical_consecutive_holds_and_keeps_distinct_or_nonadjacent_frames() {
    let gray = solid_frame(32, 32, [200, 200, 200, 255], 1_500);
    let gray_again = solid_frame(32, 32, [200, 200, 200, 255], 2_500);
    let gray_third = solid_frame(32, 32, [200, 200, 200, 255], 1_000);

    let merged = merge_frames(vec![gray.clone(), gray_again, gray_third]);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].hold_ms, 5_000);

    // A single changed pixel prevents merging.
    let mut one_pixel_diff = gray.clone();
    one_pixel_diff
        .image
        .put_pixel(15, 15, Rgba([201, 200, 200, 255]));
    one_pixel_diff.hold_ms = 1_200;

    // Non-adjacent identical frames `[A, B, A]` stay separate.
    let sequence = merge_frames(vec![gray.clone(), one_pixel_diff, gray]);
    assert_eq!(sequence.len(), 3);
    assert_eq!(sequence[0].hold_ms, 1_500);
    assert_eq!(sequence[1].hold_ms, 1_200);
    assert_eq!(sequence[2].hold_ms, 1_500);

    // `encode_gif` also merges consecutive identical frames before writing delays.
    let bytes = encode_gif(&[
        solid_frame(64, 64, [30, 60, 90, 255], 1_800),
        solid_frame(64, 64, [30, 60, 90, 255], 2_200),
    ])
    .expect("two identical frames encode cleanly");
    let decoded = decode_gif_bytes(&bytes);
    assert_eq!(decoded.frames.len(), 1);
    assert_eq!(total_duration_ms(&decoded), 4_000);
}

#[test]
fn global_palette_preserves_exact_colors_across_frames_without_local_palettes() {
    let mut f0 = RgbaImage::from_pixel(64, 32, Rgba([245, 245, 245, 255]));
    let mut f1 = f0.clone();

    let colors_f0 = [[220, 40, 40], [40, 170, 60], [30, 90, 210], [230, 180, 20]];
    for (idx, [r, g, b]) in colors_f0.iter().enumerate() {
        let x0 = (idx as u32) * 16;
        for y in 0..16 {
            for x in x0..x0 + 16 {
                f0.put_pixel(x, y, Rgba([*r, *g, *b, 255]));
                f1.put_pixel(x, y, Rgba([*r, *g, *b, 255]));
            }
        }
    }

    // Frame 1 introduces two new colors not present in Frame 0.
    let colors_f1_only = [[150, 45, 190], [20, 180, 190]];
    for (idx, [r, g, b]) in colors_f1_only.iter().enumerate() {
        let x0 = (idx as u32) * 16;
        for y in 16..32 {
            for x in x0..x0 + 16 {
                f1.put_pixel(x, y, Rgba([*r, *g, *b, 255]));
            }
        }
    }

    let bytes = encode_gif(&[
        CapturedFrame {
            image: f0.clone(),
            hold_ms: 2_000,
        },
        CapturedFrame {
            image: f1.clone(),
            hold_ms: 2_000,
        },
    ])
    .expect("two-frame exact-color GIF encodes");

    let decoded = decode_gif_bytes(&bytes);
    assert_eq!(MAX_PALETTE_COLORS, 128);
    assert!(
        !decoded.global_palette.is_empty()
            && decoded.global_palette.len() <= MAX_PALETTE_COLORS * 3,
        "global palette must have 1..=128 colors, got {} bytes",
        decoded.global_palette.len()
    );
    assert_eq!(decoded.repeat, Repeat::Infinite);
    assert_eq!(decoded.frames.len(), 2);
    for (i, frame) in decoded.frames.iter().enumerate() {
        assert!(
            frame.palette.is_none(),
            "frame {i} must use the single global palette, not a local color table"
        );
    }

    let composited = composite_frames(&decoded);
    for (frame_idx, expected) in [&f0, &f1].iter().enumerate() {
        for y in 0..32u32 {
            for x in 0..64u32 {
                let p = expected.get_pixel(x, y).0;
                assert_eq!(
                    composited[frame_idx][(y * 64 + x) as usize],
                    [p[0], p[1], p[2]],
                    "frame {frame_idx} pixel ({x}, {y}) must map to its exact palette color"
                );
            }
        }
    }
}

#[test]
fn palette_caps_at_128_colors_with_zero_dithering_on_200_color_input() {
    // 20 × 10 grid of solid 16×16 tiles = 200 distinct colors (> 128), forcing quantization.
    let cols = 20u32;
    let rows = 10u32;
    let tile = 16u32;
    let mut image = RgbaImage::new(cols * tile, rows * tile);
    let mut unique = BTreeSet::new();

    for row in 0..rows {
        for col in 0..cols {
            let idx = row * cols + col;
            let r = ((idx % 8) * 36) as u8;
            let g = (((idx / 8) % 5) * 60) as u8;
            let b = ((idx / 40) * 60) as u8;
            unique.insert([r, g, b]);
            for dy in 0..tile {
                for dx in 0..tile {
                    image.put_pixel(col * tile + dx, row * tile + dy, Rgba([r, g, b, 255]));
                }
            }
        }
    }
    assert_eq!(
        unique.len(),
        200,
        "fixture must contain 200 distinct colors"
    );

    let bytes = encode_gif(&[CapturedFrame {
        image,
        hold_ms: 4_000,
    }])
    .expect("200-color image must quantize and encode");

    let decoded = decode_gif_bytes(&bytes);
    let palette_entries = decoded.global_palette.len() / 3;
    assert!(
        palette_entries > 0 && palette_entries <= MAX_PALETTE_COLORS,
        "global palette must contain at most 128 colors, got {palette_entries}"
    );
    assert_eq!(decoded.frames.len(), 1);
    assert!(
        decoded.frames[0].palette.is_none(),
        "frame 0 must not carry a local palette"
    );

    // Without dithering, every pixel inside a uniform-color tile maps to the exact same
    // palette index (error diffusion or ordered dithering would speckle across multiple indices).
    let frame = &decoded.frames[0];
    let stride = usize::from(frame.width);
    for row in 0..rows {
        for col in 0..cols {
            let x0 = (col * tile) as usize;
            let y0 = (row * tile) as usize;
            let expected_index = frame.buffer[y0 * stride + x0];
            assert!(
                usize::from(expected_index) < palette_entries,
                "pixel index {expected_index} must refer to a valid global palette entry"
            );
            for dy in 0..tile as usize {
                for dx in 0..tile as usize {
                    let actual_index = frame.buffer[(y0 + dy) * stride + (x0 + dx)];
                    assert_eq!(
                        actual_index, expected_index,
                        "tile ({col}, {row}) had mixed palette indices ({expected_index} vs {actual_index}), indicating dithering"
                    );
                }
            }
        }
    }
}

#[test]
fn subsequent_frames_encode_only_the_changed_rectangle_with_transparent_unchanged_pixels() {
    assert_eq!(WIDTH, 960);
    assert_eq!(HEIGHT, 600);

    let bg = [240u8, 240, 240, 255];
    let red = [220u8, 40, 40, 255];
    let blue = [40u8, 120, 220, 255];

    let f0 = RgbaImage::from_pixel(WIDTH, HEIGHT, Rgba(bg));
    let mut f1 = f0.clone();
    // Paint two disjoint 10×10 patches so the tight changed bounding box is
    // x in 100..140 (width 40), y in 200..230 (height 30), with unchanged interior pixels.
    for y in 200..210 {
        for x in 100..110 {
            f1.put_pixel(x, y, Rgba(red));
        }
    }
    for y in 220..230 {
        for x in 130..140 {
            f1.put_pixel(x, y, Rgba(blue));
        }
    }

    let bytes = encode_gif(&[
        CapturedFrame {
            image: f0,
            hold_ms: 2_000,
        },
        CapturedFrame {
            image: f1.clone(),
            hold_ms: 2_500,
        },
    ])
    .expect("two-frame delta GIF encodes");

    let decoded = decode_gif_bytes(&bytes);
    assert_eq!(decoded.width, 960);
    assert_eq!(decoded.height, 600);
    assert_eq!(decoded.repeat, Repeat::Infinite);
    assert_eq!(decoded.frames.len(), 2);

    let frame0 = &decoded.frames[0];
    assert_eq!(
        (frame0.left, frame0.top, frame0.width, frame0.height),
        (0, 0, 960, 600)
    );
    assert_eq!(frame0.delay, 200);
    assert!(frame0.palette.is_none());
    assert!(
        matches!(frame0.dispose, DisposalMethod::Any | DisposalMethod::Keep),
        "frame 0 must preserve the canvas for frame 1's changed rectangle, got {:?}",
        frame0.dispose
    );

    let frame1 = &decoded.frames[1];
    assert_eq!(
        (frame1.left, frame1.top, frame1.width, frame1.height),
        (100, 200, 40, 30),
        "frame 1 must hold only the tight changed rectangle"
    );
    assert_eq!(frame1.delay, 250);
    assert!(frame1.palette.is_none());

    let transparent = frame1
        .transparent
        .expect("frame 1 must define a transparent index for unchanged pixels");
    assert!(
        usize::from(transparent) < decoded.global_palette.len() / 3,
        "transparent index {transparent} must be inside the global palette"
    );

    let stride = usize::from(frame1.width);
    // Unchanged interior pixel at canvas (120, 215) -> local (20, 15).
    assert_eq!(
        frame1.buffer[15 * stride + 20],
        transparent,
        "unchanged interior pixel inside the changed rectangle must use the transparent index"
    );

    // Changed pixels must not be transparent and must resolve to their exact colors.
    let red_idx = frame1.buffer[5 * stride + 5];
    assert_ne!(red_idx, transparent);
    assert_eq!(palette_rgb(&decoded.global_palette, red_idx), [220, 40, 40]);

    let blue_idx = frame1.buffer[25 * stride + 35];
    assert_ne!(blue_idx, transparent);
    assert_eq!(
        palette_rgb(&decoded.global_palette, blue_idx),
        [40, 120, 220]
    );

    // Compositing Frame 0 + Frame 1 reproduces Frame 1 exactly.
    let composited = composite_frames(&decoded);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let expected = f1.get_pixel(x, y).0;
            assert_eq!(
                composited[1][(y * WIDTH + x) as usize],
                [expected[0], expected[1], expected[2]],
                "composited pixel ({x}, {y}) mismatch"
            );
        }
    }
}

#[test]
fn refuses_gif_over_800_kb_names_its_size_and_writes_no_file() {
    assert_eq!(MAX_GIF_BYTES, 800 * 1024);

    let frames = noisy_oversized_frames();
    let err = encode_gif(&frames).expect_err("oversized GIF must be refused");
    assert!(
        extract_numbers(&err)
            .into_iter()
            .any(|n| n > MAX_GIF_BYTES as u64),
        "refusal message must name the oversized byte size (> {MAX_GIF_BYTES}), got: {err}"
    );

    let folder = tempfile::tempdir().expect("tempdir creates");
    let out = folder.path().join("too-large.gif");
    let err = write_gif(&frames, &out).expect_err("write_gif must refuse GIFs over 800 KB");
    assert!(
        extract_numbers(&err)
            .into_iter()
            .any(|n| n > MAX_GIF_BYTES as u64),
        "write_gif refusal must name the oversized byte size (> {MAX_GIF_BYTES}), got: {err}"
    );
    assert!(
        !out.exists(),
        "no file may be written when the GIF exceeds 800 KB"
    );
    let entries: Vec<_> = std::fs::read_dir(folder.path())
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert!(
        entries.is_empty(),
        "refused write must leave no temporary or partial files behind: {entries:?}"
    );
}
