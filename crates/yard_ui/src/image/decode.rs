use super::test_support::{DecodeRefusal, ImageProbe};
use super::{
    ImageSource, SvgTarget,
    loader::{Loaded, Slots, Validity},
};
use gpui::{
    AssetSource, BackgroundExecutor, Bounds, DevicePixels, ImageFrame, RenderImage, Size,
    SvgRenderer, SvgSize, size,
};
use image::{
    DynamicImage, ImageDecoder, ImageFormat, Limits, Rgba,
    codecs::{gif::GifDecoder, jpeg::JpegDecoder, png::PngDecoder, webp::WebPDecoder},
};
use std::{
    borrow::Cow,
    fs::File,
    io::{Cursor, Read},
    path::Path,
    sync::{Arc, Weak},
    time::Duration,
};
use tracing::Span;

const MAX_SIDE: u32 = 4096;
const MAX_DECODE_PIXELS: u64 = 64_000_000;
const MAX_RESULT_BYTES: u64 = 32 * 1024 * 1024;
const MAX_ENCODED_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone)]
pub(super) struct Decoded {
    pub pixels: Arc<RenderImage>,
    pub layout_size: Size<DevicePixels>,
}

impl Decoded {
    fn raster(pixels: Arc<RenderImage>) -> Self {
        Self {
            layout_size: pixels.size(0),
            pixels,
        }
    }
}

impl SvgTarget {
    fn raster_size(self, layout: Size<DevicePixels>) -> (u32, u32) {
        let bounds = Bounds::new(Default::default(), self.size);
        let fitted = self.fit.get_bounds(bounds, layout);
        let scale = f32::from_bits(self.scale_bits);
        // Fit arithmetic can land one representable float above an integer.
        let pixels = fitted
            .size
            .map(|side| (f32::from(side) * scale).next_down().ceil() as u32);
        (pixels.width, pixels.height)
    }
}

pub(super) struct Job {
    pub target: Option<SvgTarget>,
    pub slots: Arc<Slots>,
    pub ticket: u64,
    pub probe: Option<ImageProbe>,
    pub executor: BackgroundExecutor,
}

impl Job {
    pub fn span(source: &ImageSource) -> Span {
        let kind = match source {
            ImageSource::File(_) => "file",
            ImageSource::Bytes(_) => "bytes",
            ImageSource::Asset(_) => "asset",
            ImageSource::Url(_) => "url",
        };
        tracing::info_span!("image-load", source = kind)
    }

    pub async fn load(
        &self,
        source: ImageSource,
        assets: Arc<dyn AssetSource>,
        svg: SvgRenderer,
        file: Option<(Validity, Weak<RenderImage>)>,
    ) -> Option<Loaded> {
        let trusted = matches!(source, ImageSource::Asset(_));
        let _encoded = match source {
            ImageSource::Bytes(_) => None,
            _ => Some(self.slots.encoded.acquire().await),
        };
        let input = {
            let _read = self.slots.reads.acquire().await;
            read(&source, &*assets, file)
        };
        let result = match input {
            Ok(Input::Cached(image, validity)) => Ok(Loaded {
                image: Decoded::raster(image),
                validity,
                result: "cached",
            }),
            Ok(Input::Bytes(bytes, validity)) => {
                self.decode(&bytes, trusted, svg).await.map(|image| Loaded {
                    image,
                    validity,
                    result: "loaded",
                })
            }
            Err(error) => Err(error),
        };
        let (result, image) = match result {
            Ok(loaded) => (loaded.result, Some(loaded)),
            Err(Failure::Refused(reason)) => {
                tracing::info!(?reason, "image refused");
                if let Some(probe) = &self.probe {
                    probe.record_refusal(reason);
                }
                ("refused", None)
            }
            Err(Failure::Failed(reason)) => {
                log::warn!("image load failed: {reason}");
                ("failed", None)
            }
        };
        tracing::debug!(result, "image load finished");
        image
    }

    async fn decode(
        &self,
        bytes: &[u8],
        trusted: bool,
        svg: SvgRenderer,
    ) -> Result<Decoded, Failure> {
        match image::guess_format(bytes) {
            Ok(format) => self.decode_raster(bytes, format).await,
            Err(_) => {
                let text =
                    std::str::from_utf8(bytes).map_err(|_| Failure::Failed("image format"))?;
                let document = roxmltree::Document::parse(text)
                    .map_err(|_| Failure::Failed("image format"))?;
                let root = document.root_element();
                if root.tag_name().name() != "svg" {
                    return Err(Failure::Failed("image format"));
                }
                if !trusted {
                    return Err(Failure::Refused(DecodeRefusal::SvgSource));
                }
                if has_svg_resource_references(&document) {
                    return Err(Failure::Refused(DecodeRefusal::SvgReference));
                }
                let (width, height) = svg_dimensions(root)?;
                let _decode = self.slots.decodes.acquire().await;
                let parsed = svg
                    .parse_svg(bytes)
                    .map_err(|_| Failure::Failed("svg parse"))?;
                self.before_decode().await;
                let _span = tracing::info_span!("image-decode", width, height).entered();
                let layout_size = size(DevicePixels(width as i32), DevicePixels(height as i32));
                let (width, height) = self
                    .target
                    .map_or((width, height), |target| target.raster_size(layout_size));
                let (raster_width, raster_height) = result_size(width, height);
                tracing::debug!(raster_width, raster_height, "rasterizing SVG");
                let pixels = svg
                    .render_parsed(
                        &parsed,
                        SvgSize::ExactSize(size(
                            DevicePixels(raster_width as i32),
                            DevicePixels(raster_height as i32),
                        )),
                    )
                    .map_err(|_| Failure::Failed("svg raster"))?;
                Ok(Decoded {
                    pixels,
                    layout_size,
                })
            }
        }
    }

    pub(super) async fn decode_raster(
        &self,
        bytes: &[u8],
        format: ImageFormat,
    ) -> Result<Decoded, Failure> {
        let cursor = Cursor::new(bytes);
        match format {
            ImageFormat::Png => {
                // Read the IHDR dimensions before the PNG constructor processes further chunks.
                if let Some((width, height)) = png_dimensions(bytes) {
                    check_size(width, height)?;
                }
                let decoder = PngDecoder::with_limits(cursor, limits())?;
                self.raster(decoder, 0).await
            }
            ImageFormat::Jpeg => self.raster(JpegDecoder::new(cursor)?, 0).await,
            ImageFormat::Gif => {
                let decoder = GifDecoder::new(cursor)?;
                let (width, height) = gif_frame_size(bytes).ok_or(Failure::Failed("gif header"))?;
                let frame_pixels = check_size(width, height)?;
                // GifDecoder::read_image composites the first frame on the logical screen.
                self.raster(decoder, frame_pixels).await
            }
            ImageFormat::WebP => {
                let mut decoder = WebPDecoder::new(cursor)?;
                let dimensions = decoder.dimensions();
                check_size(dimensions.0, dimensions.1)?;
                check_webp_bitstream(bytes, dimensions, decoder.has_animation())?;
                if decoder.has_animation() {
                    decoder.set_background_color(Rgba([0, 0, 0, 0]))?;
                }
                // WebPDecoder::read_image returns only frame zero for animated input.
                self.raster(decoder, 0).await
            }
            _ => Err(Failure::Failed("unsupported format")),
        }
    }

    async fn raster(
        &self,
        mut decoder: impl ImageDecoder,
        frame_pixels: u64,
    ) -> Result<Decoded, Failure> {
        let (width, height) = decoder.dimensions();
        let pixels = check_size(width, height)?.max(frame_pixels);
        decoder.set_limits(limits())?;
        // Wait for the large allocation first so small images can still use the
        // other two decoders while a photo is being decoded and reduced.
        let _large = if pixels * u64::from(decoder.color_type().bytes_per_pixel().max(4))
            > MAX_RESULT_BYTES
        {
            Some(self.slots.large_decode.acquire().await)
        } else {
            None
        };
        let _decode = self.slots.decodes.acquire().await;
        self.before_decode().await;
        let _span = tracing::info_span!("image-decode", width, height).entered();
        let orientation = decoder.orientation()?;
        let mut pixels = DynamicImage::from_decoder(decoder)?;
        let result = result_size(width, height);
        if result != (width, height) {
            pixels = pixels.thumbnail_exact(result.0, result.1);
        }
        pixels.apply_orientation(orientation);
        let mut pixels = pixels.into_rgba8();
        for pixel in pixels.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        let (width, height) = pixels.dimensions();
        let frame = ImageFrame::from_bgra(width, height, pixels.into_raw(), Duration::ZERO)
            .map_err(|_| Failure::Refused(DecodeRefusal::Dimensions))?;
        Ok(Decoded::raster(Arc::new(RenderImage::from_frames([frame]))))
    }

    async fn before_decode(&self) {
        if let Some(probe) = &self.probe {
            probe.before_decode(self.ticket).await;
            probe.record_decode(self.executor.is_main_thread());
        }
    }
}

enum Input<'a> {
    Cached(Arc<RenderImage>, Validity),
    Bytes(Cow<'a, [u8]>, Validity),
}

fn read<'a>(
    source: &'a ImageSource,
    assets: &dyn AssetSource,
    file: Option<(Validity, Weak<RenderImage>)>,
) -> Result<Input<'a>, Failure> {
    let bytes = match source {
        ImageSource::File(path) => return read_file(path, file),
        ImageSource::Bytes(bytes) => Ok(Cow::Borrowed(bytes.as_ref())),
        // The icon namespace belongs to YARD and has its own lookup and logging rules.
        ImageSource::Asset(name) if !name.starts_with("icons/") => assets
            .load(name)
            .map_err(|_| Failure::Failed("asset read"))?
            .ok_or(Failure::Failed("asset missing")),
        ImageSource::Asset(_) => Err(Failure::Failed("asset namespace")),
        ImageSource::Url(_) => unreachable!("remote images are read by the remote loader"),
    }?;
    if bytes.len() > MAX_ENCODED_BYTES {
        return Err(Failure::Refused(DecodeRefusal::EncodedSize));
    }
    Ok(Input::Bytes(bytes, Validity::Permanent))
}

fn file_validity(file: &File) -> Result<Validity, Failure> {
    let metadata = file.metadata().map_err(|_| Failure::Failed("file read"))?;
    if !metadata.is_file() {
        return Err(Failure::Failed("not a regular file"));
    }
    if metadata.len() > MAX_ENCODED_BYTES as u64 {
        return Err(Failure::Refused(DecodeRefusal::EncodedSize));
    }
    Ok(match metadata.modified() {
        Ok(modified) => Validity::File {
            modified,
            len: metadata.len(),
        },
        Err(_) => Validity::Uncached,
    })
}

#[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
fn read_file(
    path: &Path,
    cached: Option<(Validity, Weak<RenderImage>)>,
) -> Result<Input<'static>, Failure> {
    let mut bytes = Vec::new();
    let read_error = |_| Failure::Failed("file read");
    let result = (|| {
        // Opening a FIFO can block indefinitely, including through a symlink.
        if !std::fs::metadata(path).map_err(read_error)?.is_file() {
            return Err(Failure::Failed("not a regular file"));
        }
        let mut file = File::open(path).map_err(read_error)?;
        let validity = file_validity(&file)?;
        if let Some((previous, image)) = cached
            && previous == validity
            && let Some(image) = image.upgrade()
        {
            return Ok((validity, Some(image)));
        }
        file.by_ref()
            .take(MAX_ENCODED_BYTES as u64)
            .read_to_end(&mut bytes)
            .map_err(read_error)?;
        if file_validity(&file)? != validity {
            return Ok((Validity::Uncached, None));
        }
        Ok((validity, None))
    })();
    tracing::debug!(
        encoded_file_bytes_read = bytes.len(),
        "read encoded image file"
    );
    result.map(|(validity, image)| match image {
        Some(image) => Input::Cached(image, validity),
        None => Input::Bytes(Cow::Owned(bytes), validity),
    })
}

pub(super) enum Failure {
    Refused(DecodeRefusal),
    Failed(&'static str),
}

impl From<image::ImageError> for Failure {
    fn from(error: image::ImageError) -> Self {
        use image::error::LimitErrorKind;
        match error {
            image::ImageError::Limits(limit) => match limit.kind() {
                LimitErrorKind::DimensionError => Self::Refused(DecodeRefusal::Dimensions),
                LimitErrorKind::InsufficientMemory => Self::Refused(DecodeRefusal::DecodedSize),
                _ => Self::Failed("decoder limit"),
            },
            _ => Self::Failed("raster decode"),
        }
    }
}

fn limits() -> Limits {
    let mut limits = Limits::default();
    // PNG may contain four 16-bit channels. The pixel limit applies to every format.
    limits.max_alloc = Some(MAX_DECODE_PIXELS * 8);
    limits
}

fn check_size(width: u32, height: u32) -> Result<u64, Failure> {
    if width == 0 || height == 0 {
        return Err(Failure::Refused(DecodeRefusal::Dimensions));
    }
    let pixels = u64::from(width) * u64::from(height);
    if pixels > MAX_DECODE_PIXELS {
        return Err(Failure::Refused(DecodeRefusal::DecodedSize));
    }
    Ok(pixels)
}

fn result_size(width: u32, height: u32) -> (u32, u32) {
    let bytes = f64::from(width) * f64::from(height) * 4.;
    let scale = (f64::from(MAX_SIDE) / f64::from(width.max(height)))
        .min((MAX_RESULT_BYTES as f64 / bytes).sqrt())
        .min(1.);
    // Round down to stay within budget. For extreme ratios such as 1 × 100,000,
    // clamp the short side to one pixel so the output remains drawable.
    let scaled = |side| ((f64::from(side) * scale) as u32).max(1);
    (scaled(width), scaled(height))
}

fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.get(12..16)? != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes(bytes.get(16..20)?.try_into().ok()?);
    let height = u32::from_be_bytes(bytes.get(20..24)?.try_into().ok()?);
    Some((width, height))
}

// GIF's frame descriptor can declare a larger allocation than the logical screen.
fn gif_frame_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let flags = *bytes.get(10)?;
    let table_len = if flags & 0x80 == 0 {
        0
    } else {
        3 << ((flags & 7) + 1)
    };
    let mut blocks = bytes.get(13 + table_len..)?;
    loop {
        match blocks.first()? {
            0x2c => {
                let width = u16::from_le_bytes(blocks.get(5..7)?.try_into().ok()?);
                let height = u16::from_le_bytes(blocks.get(7..9)?.try_into().ok()?);
                return Some((width.into(), height.into()));
            }
            0x21 => {
                blocks = blocks.get(2..)?;
                loop {
                    let length = usize::from(*blocks.first()?);
                    blocks = blocks.get(1 + length..)?;
                    if length == 0 {
                        break;
                    }
                }
            }
            _ => return None,
        }
    }
}

// A lossy WebP bitstream has its own dimensions. The decoder may allocate from
// those dimensions before comparing them with the extended canvas or frame.
fn check_webp_bitstream(bytes: &[u8], canvas: (u32, u32), animated: bool) -> Result<(), Failure> {
    let invalid = || Failure::Failed("webp bitstream");
    let mut chunks = bytes.get(12..).ok_or_else(invalid)?;
    let (expected, kind, payload) = if animated {
        let (_, frame) = find_webp_chunk(chunks, |kind| kind == b"ANMF").ok_or_else(invalid)?;
        let frame_dimension = |offset| u24(frame, offset).map(|value| value + 1);
        let (width, height) = frame_dimension(6)
            .zip(frame_dimension(9))
            .ok_or_else(invalid)?;
        check_size(width, height)?;
        let (left, top) = u24(frame, 0).zip(u24(frame, 3)).ok_or_else(invalid)?;
        if left * 2 + width > canvas.0 || top * 2 + height > canvas.1 {
            return Err(invalid());
        }

        chunks = frame.get(16..).ok_or_else(invalid)?;
        let (mut kind, mut payload) = next_webp_chunk(&mut chunks).ok_or_else(invalid)?;
        if kind == b"ALPH" {
            (kind, payload) = next_webp_chunk(&mut chunks).ok_or_else(invalid)?;
            if kind != b"VP8 " {
                return Err(invalid());
            }
        }
        ((width, height), kind, payload)
    } else {
        let (kind, payload) = find_webp_chunk(chunks, |kind| matches!(kind, b"VP8 " | b"VP8L"))
            .ok_or_else(invalid)?;
        (canvas, kind, payload)
    };
    match kind {
        b"VP8L" => Ok(()),
        b"VP8 " => {
            let header = payload.get(6..10).ok_or_else(invalid)?;
            let width = u32::from(u16::from_le_bytes([header[0], header[1]]) & 0x3fff);
            let height = u32::from(u16::from_le_bytes([header[2], header[3]]) & 0x3fff);
            check_size(width, height)?;
            if (width, height) != expected {
                return Err(Failure::Failed("webp dimensions"));
            }
            Ok(())
        }
        _ => Err(invalid()),
    }
}

fn u24(bytes: &[u8], offset: usize) -> Option<u32> {
    let [a, b, c] = *bytes.get(offset..)?.first_chunk::<3>()?;
    Some(u32::from_le_bytes([a, b, c, 0]))
}

fn find_webp_chunk(
    mut chunks: &[u8],
    matches: impl Fn(&[u8; 4]) -> bool,
) -> Option<(&[u8; 4], &[u8])> {
    std::iter::from_fn(|| next_webp_chunk(&mut chunks)).find(|(kind, _)| matches(kind))
}

fn next_webp_chunk<'a>(chunks: &mut &'a [u8]) -> Option<(&'a [u8; 4], &'a [u8])> {
    let (kind, body) = chunks.split_first_chunk()?;
    let (length, body) = body.split_first_chunk()?;
    let length = u32::from_le_bytes(*length) as usize;
    let (payload, remaining) = body.split_at_checked(length)?;
    *chunks = remaining.get(length % 2..)?;
    Some((kind, payload))
}

fn has_svg_resource_references(document: &roxmltree::Document<'_>) -> bool {
    document.descendants().any(|node| {
        if node.pi().is_some_and(|pi| pi.target == "xml-stylesheet") {
            return true;
        }
        if !node.is_element() {
            return false;
        }
        // GPUI's renderer can send an unresolved feImage fragment to its file resolver.
        if matches!(node.tag_name().name(), "image" | "feImage") {
            return true;
        }
        node.attributes().any(|attribute| {
            let value = attribute.value();
            match attribute.name() {
                "href" | "src" => !value.trim().starts_with('#'),
                "base" if attribute.namespace() == Some("http://www.w3.org/XML/1998/namespace") => {
                    !value.trim().is_empty()
                }
                _ => has_external_css_reference(value),
            }
        }) || (node.has_tag_name("style")
            && has_external_css_reference(
                &node
                    .children()
                    .filter_map(|child| child.text())
                    .collect::<String>(),
            ))
    })
}

fn has_external_css_reference(value: &str) -> bool {
    // See both presentation attributes and CSS. Refuse escaped tokens and imports
    // so they cannot hide a URI from the preflight.
    let value = value.to_ascii_lowercase();
    value.contains('\\')
        || value.contains("@import")
        || value.match_indices("url(").any(|(start, token)| {
            let Some((target, _)) = value[start + token.len()..].split_once(')') else {
                return true;
            };
            let target = target.trim();
            let target = target
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .or_else(|| target.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
                .unwrap_or(target);
            !target.starts_with('#')
        })
}

fn svg_dimensions(root: roxmltree::Node<'_, '_>) -> Result<(u32, u32), Failure> {
    // GPUI exposes explicit raster output dimensions but keeps the parsed SVG's
    // intrinsic size private. Resolve the root viewport before raster allocation.
    let view_box = root.attribute("viewBox").and_then(|value| {
        let mut values = value
            .split(|c: char| c.is_ascii_whitespace() || c == ',')
            .filter(|value| !value.is_empty());
        let width = values.nth(2)?.parse::<f64>().ok()?;
        let height = values.next()?.parse::<f64>().ok()?;
        Some((width, height))
    });
    let (view_width, view_height) = view_box.unwrap_or((100., 100.));
    let width = svg_length(root.attribute("width"), view_width)?;
    let height = svg_length(root.attribute("height"), view_height)?;
    check_size(width, height)?;
    Ok((width, height))
}

fn svg_length(length: Option<&str>, relative: f64) -> Result<u32, Failure> {
    let Some(length) = length.map(str::trim) else {
        return Ok(relative.ceil() as u32);
    };
    let units = [
        ("%", relative / 100.),
        ("px", 1.),
        ("in", 96.),
        ("cm", 96. / 2.54),
        ("mm", 96. / 25.4),
        ("pt", 96. / 72.),
        ("pc", 16.),
        ("em", 12.),
        ("ex", 6.),
    ];
    let (value, scale) = units
        .iter()
        .find_map(|(unit, scale)| length.strip_suffix(unit).map(|value| (value, *scale)))
        .unwrap_or((length, 1.));
    let value = value
        .parse::<f64>()
        .map_err(|_| Failure::Failed("svg viewport"))?;
    Ok((value * scale).ceil() as u32)
}
