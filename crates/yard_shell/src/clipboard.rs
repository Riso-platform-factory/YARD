//! Explicit clipboard operations for extensions.

use crate::Extension;
use gpui::{App, ClipboardEntry, ClipboardItem, ExternalPaths, Global, Image, ImageFormat};
use std::{path::PathBuf, sync::Arc};

const MAX_TEXT_BYTES: usize = 4 * 1024 * 1024;
const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;
const MAX_IMAGE_SIDE: u32 = 8192;
const MAX_IMAGE_PIXELS: u32 = 16 * 1024 * 1024;
const MAX_PATHS: usize = 256;

/// The type of clipboard data an extension wants to read.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClipboardKind {
    Text,
    Image,
    Files,
}

impl ClipboardKind {
    fn label(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Image => "image",
            Self::Files => "files",
        }
    }
}

/// Clipboard data transferred by an extension.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ClipboardValue {
    Text(String),
    /// Encoded PNG.
    Image(Arc<[u8]>),
    /// Ordered local paths.
    Files(Vec<PathBuf>),
}

impl ClipboardValue {
    fn kind(&self) -> ClipboardKind {
        match self {
            Self::Text(_) => ClipboardKind::Text,
            Self::Image(_) => ClipboardKind::Image,
            Self::Files(_) => ClipboardKind::Files,
        }
    }

    fn into_item(self) -> Result<ClipboardItem, ClipboardRefusal> {
        match self {
            Self::Text(text) => {
                check_limit(text.len(), MAX_TEXT_BYTES)?;
                Ok(ClipboardItem::new_string(text))
            }
            Self::Image(bytes) => {
                check_png(&bytes)?;
                Ok(Image::from_bytes(ImageFormat::Png, bytes.to_vec()).into())
            }
            Self::Files(paths) => {
                check_paths(&paths, 0)?;
                Ok(
                    ClipboardEntry::ExternalPaths(ExternalPaths(paths.into_iter().collect()))
                        .into(),
                )
            }
        }
    }
}

/// A fixed reason returned when a clipboard operation is refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClipboardRefusal {
    Unavailable,
    TooLarge,
    Invalid,
}

impl ClipboardRefusal {
    fn label(self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
            Self::TooLarge => "too-large",
            Self::Invalid => "invalid",
        }
    }
}

/// The clipboard transport used by the extension handle.
pub trait ClipboardAdapter: 'static {
    fn supports_write(&self, kind: ClipboardKind) -> bool;
    fn read(&self, cx: &App) -> Result<Option<ClipboardItem>, ClipboardRefusal>;
    /// A refusal must leave the previous clipboard item intact.
    fn write(&self, cx: &App, item: ClipboardItem) -> Result<(), ClipboardRefusal>;
}

struct InstalledClipboard(Box<dyn ClipboardAdapter>);
impl Global for InstalledClipboard {}

/// Installs a clipboard transport for this application.
pub fn set_clipboard_adapter(cx: &mut App, adapter: Box<dyn ClipboardAdapter>) {
    cx.set_global(InstalledClipboard(adapter));
}

struct SystemClipboard;

impl ClipboardAdapter for SystemClipboard {
    fn supports_write(&self, kind: ClipboardKind) -> bool {
        // TODO(clipboard-files): file-list writes on every platform, file-list
        // reads on Linux, and Linux image writes. An upstream GPUI change unblocks it.
        // https://github.com/Riso-platform-factory/YARD/issues/52
        match kind {
            ClipboardKind::Text => true,
            ClipboardKind::Image => cfg!(any(target_os = "macos", target_os = "windows")),
            ClipboardKind::Files => false,
        }
    }

    fn read(&self, cx: &App) -> Result<Option<ClipboardItem>, ClipboardRefusal> {
        // TODO(clipboard-typed-reads): request a specific representation from
        // the native clipboard. An upstream GPUI change unblocks it.
        // https://github.com/Riso-platform-factory/YARD/issues/53
        // TODO(clipboard-bounded-reads): enforce limits during native clipboard
        // acquisition. An upstream GPUI change unblocks it.
        // https://github.com/Riso-platform-factory/YARD/issues/54
        // TODO(gpui-drop-clipboard-private-log): GPUI logs unknown clipboard format names and
        // raw native errors before YARD can redact them. Upstream source redaction or a
        // reviewed maintained GPUI patch unblocks private logs.
        // https://github.com/Riso-platform-factory/YARD/issues/33
        Ok(cx.read_from_clipboard())
    }

    fn write(&self, cx: &App, item: ClipboardItem) -> Result<(), ClipboardRefusal> {
        cx.write_to_clipboard(item);
        Ok(())
    }
}

fn adapter(cx: &App) -> &dyn ClipboardAdapter {
    cx.try_global::<InstalledClipboard>()
        .map_or(&SystemClipboard as &dyn ClipboardAdapter, |installed| {
            installed.0.as_ref()
        })
}

impl Extension {
    /// Reads the requested type in response to a user's Paste action.
    pub fn read_clipboard(
        &self,
        cx: &App,
        kind: ClipboardKind,
    ) -> Result<Option<ClipboardValue>, ClipboardRefusal> {
        let _group = tracing::info_span!("clipboard-read", kind = kind.label()).entered();
        let result = adapter(cx).read(cx).and_then(|item| match item {
            Some(item) => read_value(kind, item),
            None => Ok(None),
        });
        log_result(
            result
                .as_ref()
                .map(|value| if value.is_some() { "ok" } else { "empty" }),
        );
        result
    }

    /// Copies a validated value in response to a user's Copy action.
    pub fn write_clipboard(
        &self,
        cx: &mut App,
        value: ClipboardValue,
    ) -> Result<(), ClipboardRefusal> {
        let kind = value.kind();
        let _group = tracing::info_span!("clipboard-write", kind = kind.label()).entered();
        let adapter = adapter(cx);
        let result = if adapter.supports_write(kind) {
            value.into_item().and_then(|item| adapter.write(cx, item))
        } else {
            Err(ClipboardRefusal::Unavailable)
        };
        log_result(result.as_ref().map(|()| "ok"));
        result
    }
}

fn log_result(result: Result<&'static str, &ClipboardRefusal>) {
    let result = match result {
        Ok(result) => result,
        Err(reason) => {
            tracing::info!(reason = reason.label(), "clipboard operation refused");
            "refused"
        }
    };
    tracing::debug!(result, "clipboard operation finished");
}

fn read_value(
    kind: ClipboardKind,
    item: ClipboardItem,
) -> Result<Option<ClipboardValue>, ClipboardRefusal> {
    let mut text: Option<String> = None;
    let mut paths: Option<Vec<PathBuf>> = None;
    for entry in item.into_entries() {
        match (kind, entry) {
            (ClipboardKind::Text, ClipboardEntry::String(entry)) => {
                let text = text.get_or_insert_with(String::new);
                check_limit(entry.text.len(), MAX_TEXT_BYTES - text.len())?;
                text.push_str(&entry.text);
            }
            (ClipboardKind::Files, ClipboardEntry::ExternalPaths(entry)) => {
                let paths = paths.get_or_insert_with(Vec::new);
                check_paths(&entry.0, paths.len())?;
                paths.extend(entry.0);
            }
            (ClipboardKind::Image, ClipboardEntry::Image(image)) => {
                return read_image(image).map(Some);
            }
            _ => {}
        }
    }
    Ok(text
        .map(ClipboardValue::Text)
        .or_else(|| paths.map(ClipboardValue::Files)))
}

fn read_image(image: Image) -> Result<ClipboardValue, ClipboardRefusal> {
    if image.format != ImageFormat::Png {
        return Err(ClipboardRefusal::Unavailable);
    }
    check_png(&image.bytes)?;
    Ok(ClipboardValue::Image(image.bytes.into()))
}

fn check_png(bytes: &[u8]) -> Result<(), ClipboardRefusal> {
    check_limit(bytes.len(), MAX_IMAGE_BYTES)?;
    let header = bytes
        .strip_prefix(b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR")
        .and_then(|rest| rest.first_chunk::<17>())
        .ok_or(ClipboardRefusal::Invalid)?;
    let (width, rest) = header.split_first_chunk::<4>().unwrap();
    let (height, rest) = rest.split_first_chunk::<4>().unwrap();
    let width = u32::from_be_bytes(*width);
    let height = u32::from_be_bytes(*height);
    let (fields, checksum) = rest.split_first_chunk::<5>().unwrap();
    let [depth, color, compression, filter, interlace] = *fields;
    if width == 0
        || height == 0
        || !matches!(
            (color, depth),
            (0, 1 | 2 | 4 | 8 | 16) | (2 | 4 | 6, 8 | 16) | (3, 1 | 2 | 4 | 8)
        )
        || compression != 0
        || filter != 0
        || interlace > 1
        || png_crc(&bytes[12..29]).to_be_bytes().as_slice() != checksum
    {
        return Err(ClipboardRefusal::Invalid);
    }
    if width > MAX_IMAGE_SIDE
        || height > MAX_IMAGE_SIDE
        || u64::from(width) * u64::from(height) > u64::from(MAX_IMAGE_PIXELS)
    {
        return Err(ClipboardRefusal::TooLarge);
    }
    Ok(())
}

fn png_crc(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let polynomial = if crc & 1 == 0 { 0 } else { 0xedb8_8320 };
            crc = (crc >> 1) ^ polynomial;
        }
    }
    !crc
}

fn check_paths(paths: &[PathBuf], previous_count: usize) -> Result<(), ClipboardRefusal> {
    check_limit(paths.len(), MAX_PATHS - previous_count)?;
    for path in paths {
        if !path.is_absolute() || path.as_os_str().as_encoded_bytes().contains(&0) {
            return Err(ClipboardRefusal::Invalid);
        }
        #[cfg(windows)]
        if !matches!(
            path.components().next(),
            Some(std::path::Component::Prefix(prefix))
                if matches!(prefix.kind(), std::path::Prefix::Disk(_))
        ) {
            return Err(ClipboardRefusal::Invalid);
        }
    }
    Ok(())
}

fn check_limit(size: usize, limit: usize) -> Result<(), ClipboardRefusal> {
    if size > limit {
        Err(ClipboardRefusal::TooLarge)
    } else {
        Ok(())
    }
}
