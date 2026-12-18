//! Deterministic off-screen tour recording.
use image::RgbaImage;
use std::{borrow::Cow, collections::BTreeMap, path::Path};

mod runner;
pub use runner::cli;

pub const WIDTH: u32 = 960;
pub const HEIGHT: u32 = 600;
pub const MIN_DURATION_MS: u32 = 4_000;
pub const MAX_DURATION_MS: u32 = 20_000;
pub const DEFAULT_HOLD_MS: u32 = 1_000;
pub const MAX_PALETTE_COLORS: usize = 128;
pub const MAX_GIF_BYTES: usize = 800 * 1024;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Appearance {
    Light,
    Dark,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepAction {
    Capture,
    Click {
        selector: String,
        button: MouseButton,
    },
    Hover {
        selector: String,
    },
    Type {
        text: String,
    },
    Key {
        keystroke: String,
    },
    Wait {
        ms: u32,
    },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub action: StepAction,
    pub hold_ms: Option<u32>,
    pub wait_ms: u32,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Storyboard {
    pub alt: String,
    pub caption: String,
    pub case: Option<String>,
    pub appearance: Appearance,
    pub steps: Vec<Step>,
}
impl Storyboard {
    pub fn parse(input: &str) -> Result<Self, String> {
        let root: toml::Table = toml::from_str(input).map_err(|e| e.to_string())?;
        for key in root.keys() {
            if !["alt", "caption", "case", "appearance", "step"].contains(&key.as_str()) {
                return Err(format!("unknown key {key}"));
            }
        }
        fn string(t: &toml::Table, k: &str) -> Result<String, String> {
            t.get(k)
                .and_then(|v| v.as_str())
                .map(str::to_owned)
                .ok_or_else(|| format!("{k} must be text"))
        }
        fn number(t: &toml::Table, k: &str, default: u32) -> Result<u32, String> {
            match t.get(k) {
                None => Ok(default),
                Some(v) => v
                    .as_integer()
                    .and_then(|n| n.try_into().ok())
                    .ok_or_else(|| format!("invalid {k}: {v}")),
            }
        }
        let appearance = match root
            .get("appearance")
            .and_then(|v| v.as_str())
            .unwrap_or("light")
        {
            "light" => Appearance::Light,
            "dark" => Appearance::Dark,
            v => return Err(format!("invalid appearance {v}")),
        };
        if root.get("appearance").is_some_and(|v| !v.is_str()) {
            return Err("invalid appearance".into());
        }
        let mut board = Self {
            alt: string(&root, "alt")?,
            caption: string(&root, "caption")?,
            case: root
                .get("case")
                .map(|_| string(&root, "case"))
                .transpose()?,
            appearance,
            steps: Vec::new(),
        };
        if board.alt.trim().is_empty() || board.caption.trim().is_empty() {
            return Err("alt and caption must be nonempty text".into());
        }
        for (index, value) in root
            .get("step")
            .and_then(|v| v.as_array())
            .ok_or("missing step array")?
            .iter()
            .enumerate()
        {
            let parse_step = || -> Result<Step, String> {
                let t = value.as_table().ok_or("step must be a table")?;
                for key in t.keys() {
                    if !["click", "hover", "type", "key", "wait", "button", "hold"]
                        .contains(&key.as_str())
                    {
                        return Err(format!("unknown key {key}"));
                    }
                }
                let actions: Vec<_> = ["click", "hover", "type", "key"]
                    .into_iter()
                    .filter(|k| t.contains_key(*k))
                    .collect();
                if actions.len() > 1 {
                    return Err("multiple actions".into());
                }
                if t.contains_key("button") && !t.contains_key("click") {
                    return Err("button requires click".into());
                }
                let wait = number(t, "wait", 0)?;
                if actions.is_empty() && t.contains_key("wait") {
                    if t.contains_key("hold") {
                        return Err("standalone wait cannot have hold".into());
                    }
                    return Ok(Step {
                        action: StepAction::Wait { ms: wait },
                        hold_ms: None,
                        wait_ms: 0,
                    });
                }
                let hold = number(t, "hold", DEFAULT_HOLD_MS)?;
                if hold == 0 {
                    return Err("hold must be positive".into());
                }
                let action = match actions.first().copied() {
                    Some("click") => {
                        let button = match t
                            .get("button")
                            .map(|_| string(t, "button"))
                            .transpose()?
                            .as_deref()
                            .unwrap_or("left")
                        {
                            "left" => MouseButton::Left,
                            "right" => MouseButton::Right,
                            "middle" => MouseButton::Middle,
                            v => return Err(format!("invalid button {v}")),
                        };
                        StepAction::Click {
                            selector: string(t, "click")?,
                            button,
                        }
                    }
                    Some("hover") => StepAction::Hover {
                        selector: string(t, "hover")?,
                    },
                    Some("type") => StepAction::Type {
                        text: string(t, "type")?,
                    },
                    Some("key") => StepAction::Key {
                        keystroke: string(t, "key")?,
                    },
                    _ => StepAction::Capture,
                };
                Ok(Step {
                    action,
                    hold_ms: Some(hold),
                    wait_ms: wait,
                })
            };
            board
                .steps
                .push(parse_step().map_err(|e| format!("step {index}: {e}"))?);
        }
        let total = board
            .steps
            .iter()
            .try_fold(0u32, |n, s| n.checked_add(s.hold_ms.unwrap_or(0)))
            .ok_or("duration overflow")?;
        if !(MIN_DURATION_MS..=MAX_DURATION_MS).contains(&total) {
            return Err(format!("duration {total} must be 4000..=20000 ms"));
        }
        Ok(board)
    }
    pub fn total_ms(&self) -> u32 {
        self.steps.iter().map(|s| s.hold_ms.unwrap_or(0)).sum()
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapturedFrame {
    pub image: RgbaImage,
    pub hold_ms: u32,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncodedGifStats {
    pub frames: usize,
    pub bytes: usize,
    pub ms: u32,
}
pub fn merge_frames(frames: Vec<CapturedFrame>) -> Vec<CapturedFrame> {
    let mut merged: Vec<CapturedFrame> = Vec::new();
    for frame in frames {
        if let Some(last) = merged.last_mut().filter(|f| f.image == frame.image) {
            last.hold_ms += frame.hold_ms;
        } else {
            merged.push(frame);
        }
    }
    merged
}
pub fn encode_gif(frames: &[CapturedFrame]) -> Result<Vec<u8>, String> {
    let frames = merge_frames(frames.to_vec());
    let first = frames.first().ok_or("no frames")?;
    let (w, h) = first.image.dimensions();
    if w == 0
        || h == 0
        || w > u16::MAX.into()
        || h > u16::MAX.into()
        || frames.iter().any(|f| {
            f.image.dimensions() != (w, h)
                || f.hold_ms == 0
                || f.hold_ms.div_ceil(10) > u16::MAX.into()
        })
    {
        return Err("invalid frame geometry or duration".into());
    }
    let mut histogram = BTreeMap::<[u8; 3], usize>::new();
    for f in &frames {
        for p in f.image.pixels() {
            *histogram.entry([p[0], p[1], p[2]]).or_default() += 1;
        }
    }
    // Weighted median cuts provide one palette shared by every frame. Mapping is
    // nearest-color only: no error diffusion or position-dependent dithering.
    let mut buckets = vec![histogram.into_iter().collect::<Vec<_>>()];
    while buckets.len() < 127 {
        let Some((index, _)) = buckets
            .iter()
            .enumerate()
            .filter(|(_, b)| b.len() > 1)
            .max_by_key(|(_, b)| b.iter().map(|(_, n)| n).sum::<usize>())
        else {
            break;
        };
        let mut bucket = buckets.swap_remove(index);
        let channel = (0..3)
            .max_by_key(|&c| {
                bucket.iter().map(|(p, _)| p[c]).max().unwrap()
                    - bucket.iter().map(|(p, _)| p[c]).min().unwrap()
            })
            .unwrap();
        bucket.sort_by_key(|(p, _)| p[channel]);
        let half = bucket.iter().map(|(_, n)| n).sum::<usize>() / 2;
        let mut count = 0;
        let mut cut = 1;
        for (i, (_, n)) in bucket.iter().enumerate().take(bucket.len() - 1) {
            count += n;
            cut = i + 1;
            if count >= half {
                break;
            }
        }
        let right = bucket.split_off(cut);
        buckets.push(bucket);
        buckets.push(right);
    }
    let colors: Vec<[u8; 3]> = buckets
        .iter()
        .map(|b| {
            let n = b.iter().map(|(_, n)| n).sum::<usize>();
            std::array::from_fn(|c| {
                (b.iter().map(|(p, k)| p[c] as usize * k).sum::<usize>() / n) as u8
            })
        })
        .collect();
    let mut palette = vec![0, 0, 0];
    for c in &colors {
        palette.extend(c);
    }
    let mut mapping = BTreeMap::new();
    let mut indexed = Vec::new();
    for f in &frames {
        indexed.push(
            f.image
                .pixels()
                .map(|p| {
                    let rgb = [p[0], p[1], p[2]];
                    *mapping.entry(rgb).or_insert_with(|| {
                        (1 + colors
                            .iter()
                            .enumerate()
                            .min_by_key(|(_, c)| {
                                (0..3)
                                    .map(|i| (rgb[i] as i32 - c[i] as i32).pow(2))
                                    .sum::<i32>()
                            })
                            .unwrap()
                            .0) as u8
                    })
                })
                .collect::<Vec<_>>(),
        );
    }
    let mut bytes = Vec::new();
    {
        let mut encoder = gif::Encoder::new(&mut bytes, w as u16, h as u16, &palette)
            .map_err(|e| e.to_string())?;
        encoder
            .set_repeat(gif::Repeat::Infinite)
            .map_err(|e| e.to_string())?;
        for (i, pixels) in indexed.iter().enumerate() {
            let (mut left, mut top, mut right, mut bottom) = (0, 0, w - 1, h - 1);
            if i > 0 {
                left = w;
                top = h;
                right = 0;
                bottom = 0;
                for y in 0..h {
                    for x in 0..w {
                        let j = (y * w + x) as usize;
                        if pixels[j] != indexed[i - 1][j] {
                            left = left.min(x);
                            top = top.min(y);
                            right = right.max(x);
                            bottom = bottom.max(y);
                        }
                    }
                }
                if left == w {
                    left = 0;
                    top = 0;
                    right = 0;
                    bottom = 0;
                }
            }
            let mut buffer = Vec::new();
            for y in top..=bottom {
                for x in left..=right {
                    let j = (y * w + x) as usize;
                    buffer.push(if i > 0 && pixels[j] == indexed[i - 1][j] {
                        0
                    } else {
                        pixels[j]
                    });
                }
            }
            let frame = gif::Frame {
                left: left as u16,
                top: top as u16,
                width: (right - left + 1) as u16,
                height: (bottom - top + 1) as u16,
                delay: frames[i].hold_ms.div_ceil(10) as u16,
                dispose: gif::DisposalMethod::Keep,
                transparent: if i > 0 { Some(0) } else { None },
                buffer: Cow::Owned(buffer),
                ..Default::default()
            };
            encoder.write_frame(&frame).map_err(|e| e.to_string())?;
        }
    }
    if bytes.len() > MAX_GIF_BYTES {
        tracing::error!(bytes = bytes.len(), "GIF exceeds 800 KB");
        return Err(format!("GIF size {} exceeds {MAX_GIF_BYTES}", bytes.len()));
    }
    Ok(bytes)
}
pub fn write_gif(frames: &[CapturedFrame], out: &Path) -> Result<EncodedGifStats, String> {
    let bytes = encode_gif(frames)?;
    yard_paths::write_atomic(out, &bytes).map_err(|e| e.to_string())?;
    Ok(EncodedGifStats {
        frames: merge_frames(frames.to_vec()).len(),
        bytes: bytes.len(),
        ms: merge_frames(frames.to_vec())
            .iter()
            .map(|f| f.hold_ms.div_ceil(10) * 10)
            .sum(),
    })
}
