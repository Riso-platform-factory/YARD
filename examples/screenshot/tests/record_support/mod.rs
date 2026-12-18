//! Shared test helpers for `examples/screenshot` recorder acceptance tests.
#![allow(dead_code)]

use std::{
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use gif::{ColorOutput, DecodeOptions, DisposalMethod, Frame as GifFrame, Repeat};
use image::{Rgba, RgbaImage};
use screenshot::record::CapturedFrame;

/// A single decoded GIF frame with owned index buffer.
pub type DecodedFrame = GifFrame<'static>;

/// An RGB pixel triple `[r, g, b]`.
pub type RgbColor = [u8; 3];

/// A row-major flattened RGB canvas (`width * height` pixels).
pub type PixelGrid = Vec<RgbColor>;

/// A decoded indexed GIF image with its global header and frames.
pub struct DecodedGif {
    pub width: u16,
    pub height: u16,
    pub global_palette: Vec<u8>,
    pub repeat: Repeat,
    pub frames: Vec<DecodedFrame>,
}

/// Decodes raw GIF bytes in indexed mode so tests can inspect palettes,
/// changed rectangles, transparent indices, delays, and looping directly.
pub fn decode_gif_bytes(bytes: &[u8]) -> DecodedGif {
    let mut options = DecodeOptions::new();
    options.set_color_output(ColorOutput::Indexed);
    let mut decoder = options
        .read_info(Cursor::new(bytes))
        .expect("encoded output must decode as a valid GIF");
    let width = decoder.width();
    let height = decoder.height();
    let global_palette = decoder
        .global_palette()
        .map(<[u8]>::to_vec)
        .unwrap_or_default();
    let repeat = decoder.repeat();
    let mut frames = Vec::new();
    while let Some(frame) = decoder
        .read_next_frame()
        .expect("GIF frame must decode cleanly")
    {
        frames.push(frame.clone());
    }
    DecodedGif {
        width,
        height,
        global_palette,
        repeat,
        frames,
    }
}

/// Reads and decodes a GIF file from disk.
pub fn decode_gif_file(path: &Path) -> DecodedGif {
    let bytes = fs::read(path).unwrap_or_else(|err| {
        panic!(
            "expected GIF file at {} to be readable: {err}",
            path.display()
        )
    });
    decode_gif_bytes(&bytes)
}

/// Looks up an indexed palette entry as `[r, g, b]`.
pub fn palette_rgb(palette: &[u8], index: u8) -> RgbColor {
    let offset = usize::from(index) * 3;
    assert!(
        offset + 2 < palette.len(),
        "palette index {index} out of range for palette of {} colors",
        palette.len() / 3
    );
    [palette[offset], palette[offset + 1], palette[offset + 2]]
}

/// Replays every frame of `gif` onto a `width * height` RGB canvas, honoring
/// frame offsets, local/global palettes, transparent indices, and disposal.
pub fn composite_frames(gif: &DecodedGif) -> Vec<PixelGrid> {
    let width = usize::from(gif.width);
    let height = usize::from(gif.height);
    let mut canvas: PixelGrid = vec![[0, 0, 0]; width * height];
    let mut snapshots = Vec::with_capacity(gif.frames.len());

    for frame in &gif.frames {
        let before = canvas.clone();
        let palette = frame
            .palette
            .as_deref()
            .unwrap_or(gif.global_palette.as_slice());
        let fw = usize::from(frame.width);
        let fh = usize::from(frame.height);
        let left = usize::from(frame.left);
        let top = usize::from(frame.top);

        for fy in 0..fh {
            for fx in 0..fw {
                let idx = frame.buffer[fy * fw + fx];
                if frame.transparent == Some(idx) {
                    continue;
                }
                let cx = left + fx;
                let cy = top + fy;
                if cx < width && cy < height {
                    canvas[cy * width + cx] = palette_rgb(palette, idx);
                }
            }
        }
        snapshots.push(canvas.clone());

        match frame.dispose {
            DisposalMethod::Any | DisposalMethod::Keep => {}
            DisposalMethod::Background => {
                for fy in 0..fh {
                    for fx in 0..fw {
                        let cx = left + fx;
                        let cy = top + fy;
                        if cx < width && cy < height {
                            canvas[cy * width + cx] = [0, 0, 0];
                        }
                    }
                }
            }
            DisposalMethod::Previous => {
                canvas = before;
            }
        }
    }

    snapshots
}

/// Total GIF playback length in milliseconds (GIF delays are stored in 10 ms units).
pub fn total_duration_ms(gif: &DecodedGif) -> u32 {
    gif.frames
        .iter()
        .map(|frame| u32::from(frame.delay) * 10)
        .sum()
}

/// Counts pixels that differ between two RGB canvases of equal size.
pub fn diff_pixel_count(a: &[RgbColor], b: &[RgbColor]) -> usize {
    assert_eq!(a.len(), b.len(), "canvases must have matching pixel counts");
    a.iter().zip(b.iter()).filter(|(pa, pb)| pa != pb).count()
}

/// Writes a temporary storyboard TOML file inside `dir`.
pub fn write_storyboard(dir: &Path, name: &str, contents: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, contents).expect("temporary storyboard file can be written");
    path
}

/// Runs `screenshot record --storyboard <file> --fixture recorder_fixture --out <out>`.
pub fn run_record_fixture(storyboard: &Path, out: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_screenshot"))
        .args([
            "record",
            "--storyboard",
            storyboard.to_str().expect("UTF-8 storyboard path"),
            "--fixture",
            "recorder_fixture",
            "--out",
            out.to_str().expect("UTF-8 output path"),
        ])
        .env(
            yard::startup::application().product.lifecycle_variable(),
            "info,yard_ui=debug,screenshot=debug",
        )
        .output()
        .expect("screenshot binary runs in record mode")
}

/// Builds a solid-color `CapturedFrame` of size `width x height`.
pub fn solid_frame(width: u32, height: u32, rgba: [u8; 4], hold_ms: u32) -> CapturedFrame {
    let image = RgbaImage::from_pixel(width, height, Rgba(rgba));
    CapturedFrame { image, hold_ms }
}

/// Builds deterministic incompressible 960 × 600 frames over 100 distinct colors
/// whose encoded GIF is guaranteed to exceed `MAX_GIF_BYTES` (800 KB).
pub fn noisy_oversized_frames() -> Vec<CapturedFrame> {
    let palette: Vec<[u8; 4]> = (0..100u32)
        .map(|i| {
            let r = ((i * 53 + 17) % 256) as u8;
            let g = ((i * 97 + 71) % 256) as u8;
            let b = ((i * 151 + 131) % 256) as u8;
            [r, g, b, 255]
        })
        .collect();

    let width = screenshot::record::WIDTH;
    let height = screenshot::record::HEIGHT;
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut frames = Vec::with_capacity(3);

    for _ in 0..3 {
        let mut image = RgbaImage::new(width, height);
        for pixel in image.pixels_mut() {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let color = palette[(state as usize) % palette.len()];
            *pixel = Rgba(color);
        }
        frames.push(CapturedFrame {
            image,
            hold_ms: 1_500,
        });
    }

    frames
}

/// Extracts all unsigned decimal integers appearing in `text` (ignoring commas/underscores
/// inside formatted numbers such as `912,345` or `912_345`).
pub fn extract_numbers(text: &str) -> Vec<u64> {
    let mut numbers = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if ch.is_ascii_digit() {
            current.push(ch);
        } else if (ch == ',' || ch == '_') && !current.is_empty() {
            continue;
        } else if !current.is_empty() {
            if let Ok(value) = current.parse::<u64>() {
                numbers.push(value);
            }
            current.clear();
        }
    }
    if !current.is_empty()
        && let Ok(value) = current.parse::<u64>()
    {
        numbers.push(value);
    }
    numbers
}
