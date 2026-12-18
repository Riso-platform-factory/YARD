//! Pure-std helpers for `app/yard/tests/tour_gifs.rs`: SHA-256 hashing,
//! GIF87a/GIF89a binary inspection, storyboard TOML parsing, and HTML escaping.
#![allow(dead_code)]

use std::collections::BTreeSet;

/// A raw 32-byte SHA-256 digest.
pub type Sha256Digest = [u8; 32];

/// Parsed metadata of a GIF87a/GIF89a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GifInfo {
    pub width: u16,
    pub height: u16,
    pub global_palette_colors: usize,
    pub has_local_palette: bool,
    pub loops_forever: bool,
    pub frames: usize,
    pub total_ms: u64,
}

/// Parsed metadata and duration summary of a `storyboard.toml` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoryboardInfo {
    pub alt: String,
    pub caption: String,
    pub case: Option<String>,
    pub appearance: String,
    pub frame_steps: usize,
    pub total_ms: u64,
}

const SHA256_K: [u32; 64] = [
    0x428a_2f98,
    0x7137_4491,
    0xb5c0_fbcf,
    0xe9b5_dba5,
    0x3956_c25b,
    0x59f1_11f1,
    0x923f_82a4,
    0xab1c_5ed5,
    0xd807_aa98,
    0x1283_5b01,
    0x2431_85be,
    0x550c_7dc3,
    0x72be_5d74,
    0x80de_b1fe,
    0x9bdc_06a7,
    0xc19b_f174,
    0xe49b_69c1,
    0xefbe_4786,
    0x0fc1_9dc6,
    0x240c_a1cc,
    0x2de9_2c6f,
    0x4a74_84aa,
    0x5cb0_a9dc,
    0x76f9_88da,
    0x983e_5152,
    0xa831_c66d,
    0xb003_27c8,
    0xbf59_7fc7,
    0xc6e0_0bf3,
    0xd5a7_9147,
    0x06ca_6351,
    0x1429_2967,
    0x27b7_0a85,
    0x2e1b_2138,
    0x4d2c_6dfc,
    0x5338_0d13,
    0x650a_7354,
    0x766a_0abb,
    0x81c2_c92e,
    0x9272_2c85,
    0xa2bf_e8a1,
    0xa81a_664b,
    0xc24b_8b70,
    0xc76c_51a3,
    0xd192_e819,
    0xd699_0624,
    0xf40e_3585,
    0x106a_a070,
    0x19a4_c116,
    0x1e37_6c08,
    0x2748_774c,
    0x34b0_bcb5,
    0x391c_0cb3,
    0x4ed8_aa4a,
    0x5b9c_ca4f,
    0x682e_6ff3,
    0x748f_82ee,
    0x78a5_636f,
    0x84c8_7814,
    0x8cc7_0208,
    0x90be_fffa,
    0xa450_6ceb,
    0xbef9_a3f7,
    0xc671_78f2,
];

/// Computes the FIPS 180-4 SHA-256 digest of `data`.
pub fn sha256(data: &[u8]) -> Sha256Digest {
    let mut h: [u32; 8] = [
        0x6a09_e667,
        0xbb67_ae85,
        0x3c6e_f372,
        0xa54f_f53a,
        0x510e_527f,
        0x9b05_688c,
        0x1f83_d9ab,
        0x5be0_cd19,
    ];

    let bit_len = (data.len() as u64) * 8;
    let mut padded = Vec::with_capacity((data.len() + 9).div_ceil(64) * 64);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (slot, word) in w.iter_mut().zip(chunk.as_chunks::<4>().0) {
            *slot = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for (&k, &word) in SHA256_K.iter().zip(w.iter()) {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(k)
                .wrapping_add(word);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

/// Returns the lowercase 64-character hex SHA-256 digest of `data`.
pub fn sha256_hex(data: &[u8]) -> String {
    let digest = sha256(data);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

/// Parses a GIF87a/GIF89a byte stream without external dependencies.
pub fn parse_gif(bytes: &[u8]) -> Result<GifInfo, String> {
    if bytes.len() < 13 {
        return Err("GIF too short for header and logical screen descriptor".to_owned());
    }
    let header = &bytes[..6];
    if header != b"GIF89a" && header != b"GIF87a" {
        return Err(format!("invalid GIF header: {header:?}"));
    }

    let width = u16::from_le_bytes([bytes[6], bytes[7]]);
    let height = u16::from_le_bytes([bytes[8], bytes[9]]);
    let packed = bytes[10];
    let has_gct = (packed & 0x80) != 0;
    let global_palette_colors = if has_gct {
        1usize << (usize::from(packed & 0x07) + 1)
    } else {
        0
    };

    let mut pos = 13usize;
    if has_gct {
        let gct_bytes = global_palette_colors * 3;
        if pos + gct_bytes > bytes.len() {
            return Err("truncated global color table".to_owned());
        }
        pos += gct_bytes;
    }

    let mut has_local_palette = false;
    let mut loops_forever = false;
    let mut frames = 0usize;
    let mut total_ms = 0u64;
    let mut pending_delay_cs: Option<u16> = None;

    while pos < bytes.len() {
        let introducer = bytes[pos];
        pos += 1;
        match introducer {
            0x3B => {
                // Trailer: end of GIF stream.
                return Ok(GifInfo {
                    width,
                    height,
                    global_palette_colors,
                    has_local_palette,
                    loops_forever,
                    frames,
                    total_ms,
                });
            }
            0x21 => {
                // Extension block.
                if pos >= bytes.len() {
                    return Err("truncated GIF extension label".to_owned());
                }
                let label = bytes[pos];
                pos += 1;
                match label {
                    0xF9 => {
                        // Graphic Control Extension.
                        if pos + 6 > bytes.len() {
                            return Err("truncated Graphic Control Extension".to_owned());
                        }
                        let block_size = bytes[pos];
                        if block_size != 4 {
                            return Err(format!("unexpected GCE block size {block_size}"));
                        }
                        let delay_cs = u16::from_le_bytes([bytes[pos + 2], bytes[pos + 3]]);
                        if bytes[pos + 5] != 0 {
                            return Err("missing GCE block terminator".to_owned());
                        }
                        pending_delay_cs = Some(delay_cs);
                        pos += 6;
                    }
                    0xFF => {
                        // Application Extension.
                        if pos >= bytes.len() {
                            return Err("truncated Application Extension".to_owned());
                        }
                        let app_len = usize::from(bytes[pos]);
                        pos += 1;
                        if pos + app_len > bytes.len() {
                            return Err("truncated Application Extension identifier".to_owned());
                        }
                        let app_id = &bytes[pos..pos + app_len];
                        pos += app_len;
                        let sub_blocks = read_sub_blocks(bytes, &mut pos)?;
                        if (app_id == b"NETSCAPE2.0" || app_id == b"ANIMEXTS1.0")
                            && let Some(first) = sub_blocks.first()
                            && first.len() >= 3
                            && first[0] == 1
                        {
                            let count = u16::from_le_bytes([first[1], first[2]]);
                            if count == 0 {
                                loops_forever = true;
                            }
                        }
                    }
                    _ => {
                        // Plain Text, Comment, or other extension.
                        let _ = read_sub_blocks(bytes, &mut pos)?;
                    }
                }
            }
            0x2C => {
                // Image Descriptor (9 bytes after introducer).
                if pos + 9 > bytes.len() {
                    return Err("truncated Image Descriptor".to_owned());
                }
                let img_packed = bytes[pos + 8];
                pos += 9;
                if (img_packed & 0x80) != 0 {
                    has_local_palette = true;
                    let lct_colors = 1usize << (usize::from(img_packed & 0x07) + 1);
                    let lct_bytes = lct_colors * 3;
                    if pos + lct_bytes > bytes.len() {
                        return Err("truncated local color table".to_owned());
                    }
                    pos += lct_bytes;
                }
                // LZW minimum code size.
                if pos >= bytes.len() {
                    return Err("truncated LZW minimum code size".to_owned());
                }
                pos += 1;
                // Skip LZW data sub-blocks.
                let _ = read_sub_blocks(bytes, &mut pos)?;
                frames += 1;
                total_ms += u64::from(pending_delay_cs.take().unwrap_or(0)) * 10;
            }
            other => {
                return Err(format!(
                    "unexpected GIF block byte 0x{other:02x} at offset {}",
                    pos - 1
                ));
            }
        }
    }

    Err("GIF stream ended without trailer byte 0x3B".to_owned())
}

fn read_sub_blocks<'a>(bytes: &'a [u8], pos: &mut usize) -> Result<Vec<&'a [u8]>, String> {
    let mut blocks = Vec::new();
    loop {
        if *pos >= bytes.len() {
            return Err("truncated GIF sub-block".to_owned());
        }
        let len = usize::from(bytes[*pos]);
        *pos += 1;
        if len == 0 {
            return Ok(blocks);
        }
        if *pos + len > bytes.len() {
            return Err("truncated GIF sub-block payload".to_owned());
        }
        blocks.push(&bytes[*pos..*pos + len]);
        *pos += len;
    }
}

/// Parses and validates a `storyboard.toml` file without external TOML dependencies.
pub fn parse_storyboard(input: &str) -> Result<StoryboardInfo, String> {
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut alt: Option<String> = None;
    let mut caption: Option<String> = None;
    let mut case: Option<String> = None;
    let mut appearance: Option<String> = None;
    let mut steps: Vec<RawStep> = Vec::new();
    let mut in_step = false;

    for (line_no, raw_line) in input.lines().enumerate() {
        let line = strip_toml_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if line == "[[step]]" {
            in_step = true;
            steps.push(RawStep::default());
            continue;
        }
        if line.starts_with('[') {
            return Err(format!(
                "line {}: unexpected TOML section `{line}`",
                line_no + 1
            ));
        }

        let Some((raw_key, raw_value)) = line.split_once('=') else {
            return Err(format!("line {}: expected `key = value`", line_no + 1));
        };
        let key = raw_key.trim();
        let value = raw_value.trim();

        if !in_step {
            match key {
                "alt" => {
                    if alt.is_some() {
                        return Err(format!("line {}: duplicate `alt`", line_no + 1));
                    }
                    alt = Some(parse_toml_string(value, line_no + 1)?);
                }
                "caption" => {
                    if caption.is_some() {
                        return Err(format!("line {}: duplicate `caption`", line_no + 1));
                    }
                    caption = Some(parse_toml_string(value, line_no + 1)?);
                }
                "case" => {
                    if case.is_some() {
                        return Err(format!("line {}: duplicate `case`", line_no + 1));
                    }
                    case = Some(parse_toml_string(value, line_no + 1)?);
                }
                "appearance" => {
                    if appearance.is_some() {
                        return Err(format!("line {}: duplicate `appearance`", line_no + 1));
                    }
                    let parsed = parse_toml_string(value, line_no + 1)?;
                    if parsed != "light" && parsed != "dark" {
                        return Err(format!(
                            "line {}: invalid appearance `{parsed}`",
                            line_no + 1
                        ));
                    }
                    appearance = Some(parsed);
                }
                other => {
                    return Err(format!(
                        "line {}: unknown top-level key `{other}`",
                        line_no + 1
                    ));
                }
            }
        } else {
            let step_index = steps.len() - 1;
            let step = steps.last_mut().unwrap();
            if !step.seen_keys.insert(key.to_owned()) {
                return Err(format!("step {step_index}: duplicate key `{key}`"));
            }
            match key {
                "click" | "hover" | "type" | "key" => {
                    let _ = parse_toml_string(value, line_no + 1)?;
                    if step.action.is_some() {
                        return Err(format!("step {step_index}: multiple action keys"));
                    }
                    step.action = Some(key.to_owned());
                }
                "button" => {
                    let parsed = parse_toml_string(value, line_no + 1)?;
                    if parsed != "left" && parsed != "right" && parsed != "middle" {
                        return Err(format!("step {step_index}: invalid button `{parsed}`"));
                    }
                    step.button = Some(parsed);
                }
                "hold" => {
                    let ms = parse_toml_u64(value, line_no + 1)?;
                    if ms == 0 {
                        return Err(format!("step {step_index}: `hold` must be > 0"));
                    }
                    step.hold = Some(ms);
                }
                "wait" => {
                    let ms = parse_toml_u64(value, line_no + 1)?;
                    step.wait = Some(ms);
                }
                other => {
                    return Err(format!("step {step_index}: unknown key `{other}`"));
                }
            }
        }
    }

    let alt = alt.ok_or_else(|| "missing `alt`".to_owned())?;
    if alt.trim().is_empty() {
        return Err("`alt` must be non-empty".to_owned());
    }
    let caption = caption.ok_or_else(|| "missing `caption`".to_owned())?;
    if caption.trim().is_empty() {
        return Err("`caption` must be non-empty".to_owned());
    }
    let appearance = appearance.unwrap_or_else(|| "light".to_owned());

    let mut frame_steps = 0usize;
    let mut total_ms = 0u64;
    for (idx, step) in steps.iter().enumerate() {
        if step.button.is_some() && step.action.as_deref() != Some("click") {
            return Err(format!("step {idx}: `button` is only valid with `click`"));
        }
        if step.action.is_none() && step.wait.is_some() {
            if step.hold.is_some() {
                return Err(format!(
                    "step {idx}: standalone `wait` step must not also specify `hold`"
                ));
            }
            continue;
        }
        let hold = step.hold.unwrap_or(1_000);
        frame_steps += 1;
        total_ms += hold;
    }

    if frame_steps == 0 {
        return Err("storyboard has no frame-producing steps".to_owned());
    }
    if !(4_000..=20_000).contains(&total_ms) {
        return Err(format!(
            "storyboard total duration {total_ms} ms is outside 4000..=20000 ms"
        ));
    }

    Ok(StoryboardInfo {
        alt,
        caption,
        case,
        appearance,
        frame_steps,
        total_ms,
    })
}

#[derive(Default)]
struct RawStep {
    seen_keys: BTreeSet<String>,
    action: Option<String>,
    button: Option<String>,
    hold: Option<u64>,
    wait: Option<u64>,
}

fn strip_toml_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (idx, &b) in bytes.iter().enumerate() {
        if in_double {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_double = false;
            }
        } else if in_single {
            if b == b'\'' {
                in_single = false;
            }
        } else {
            match b {
                b'"' => in_double = true,
                b'\'' => in_single = true,
                b'#' => return &line[..idx],
                _ => {}
            }
        }
    }
    line
}

fn parse_toml_string(value: &str, line_no: usize) -> Result<String, String> {
    if let Some(inner) = value.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        return Ok(inner.to_owned());
    }
    let Some(inner) = value.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
        return Err(format!("line {line_no}: expected string, got `{value}`"));
    };
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        let Some(esc) = chars.next() else {
            return Err(format!("line {line_no}: trailing backslash in string"));
        };
        match esc {
            '"' => out.push('"'),
            '\\' => out.push('\\'),
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            'b' => out.push('\u{0008}'),
            'f' => out.push('\u{000c}'),
            'u' => {
                let hex: String = chars.by_ref().take(4).collect();
                let code = u32::from_str_radix(&hex, 16)
                    .map_err(|_| format!("line {line_no}: invalid \\u escape `{hex}`"))?;
                let decoded = char::from_u32(code)
                    .ok_or_else(|| format!("line {line_no}: invalid scalar {code}"))?;
                out.push(decoded);
            }
            'U' => {
                let hex: String = chars.by_ref().take(8).collect();
                let code = u32::from_str_radix(&hex, 16)
                    .map_err(|_| format!("line {line_no}: invalid \\U escape `{hex}`"))?;
                let decoded = char::from_u32(code)
                    .ok_or_else(|| format!("line {line_no}: invalid scalar {code}"))?;
                out.push(decoded);
            }
            other => {
                return Err(format!("line {line_no}: unknown escape `\\{other}`"));
            }
        }
    }
    Ok(out)
}

fn parse_toml_u64(value: &str, line_no: usize) -> Result<u64, String> {
    let cleaned = value.replace('_', "");
    cleaned
        .parse::<u64>()
        .map_err(|_| format!("line {line_no}: expected unsigned integer, got `{value}`"))
}

/// Escapes text for use inside a double-quoted HTML attribute (`alt="..."`).
pub fn html_escape_attr(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Escapes text for use inside HTML text content (`<sub>...</sub>`, `<b>...</b>`).
pub fn html_escape_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}
