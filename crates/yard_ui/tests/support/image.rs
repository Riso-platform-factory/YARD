use gpui::{
    AnyElement, App, AppContext, Context, HeadlessAppContext, IntoElement, NoopTextSystem, Render,
    Window, WindowHandle, div, px, size,
};
use std::{sync::Arc, time::Duration};
use yard_ui::image::test_support::{ImageProbe, ImageSnapshot};
use yard_ui::{ImageSource, Space};

pub const PNG: &[u8] = include_bytes!("../fixtures/images/red.png");
pub const JPEG: &[u8] = include_bytes!("../fixtures/images/blue.jpg");
pub const SVG: &[u8] = include_bytes!("../fixtures/images/red.svg");
pub const ENCODED_LIMIT: usize = 32 * 1024 * 1024;

/// Builds a minimal valid-CRC32 PNG declaring `width` × `height` RGBA pixels with an empty `IDAT`.
pub fn png_header(width: u32, height: u32) -> Vec<u8> {
    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = u32::MAX;
        for &byte in bytes {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xedb8_8320 & mask);
            }
        }
        !crc
    }

    fn push_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let crc = crc32(&out[start..]);
        out.extend_from_slice(&crc.to_be_bytes());
    }

    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8; // bit depth
    ihdr[9] = 6; // RGBA

    let mut png = Vec::with_capacity(57);
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    push_chunk(&mut png, b"IHDR", &ihdr);
    push_chunk(&mut png, b"IDAT", &[]);
    push_chunk(&mut png, b"IEND", &[]);
    png
}

/// Encodes a solid-color RGB PNG of the given dimensions quickly for size-limit tests.
pub fn solid_png(width: u32, height: u32, rgb: [u8; 3]) -> Vec<u8> {
    use image::{
        ExtendedColorType, ImageEncoder,
        codecs::png::{CompressionType, FilterType, PngEncoder},
    };
    let pixel_count = (width as usize) * (height as usize);
    let mut raw = Vec::with_capacity(pixel_count * 3);
    for _ in 0..pixel_count {
        raw.extend_from_slice(&rgb);
    }
    let mut encoded = Vec::new();
    PngEncoder::new_with_quality(&mut encoded, CompressionType::Fast, FilterType::NoFilter)
        .write_image(&raw, width, height, ExtendedColorType::Rgb8)
        .expect("encode solid test PNG");
    encoded
}

pub fn bytes(data: &[u8]) -> ImageSource {
    ImageSource::Bytes(Arc::from(data))
}

type Draw = Box<dyn Fn(&mut Window, &mut App) -> AnyElement>;

pub struct Page(Option<Draw>);

impl Render for Page {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        match &self.0 {
            Some(draw) => draw(window, cx),
            None => div().into_any_element(),
        }
    }
}

pub struct Fixture {
    pub cx: HeadlessAppContext,
    pub probe: ImageProbe,
    window: WindowHandle<Page>,
}

impl Fixture {
    pub fn new(body: Draw) -> Self {
        Self::with_assets(body, Arc::new(yard_ui::Assets))
    }

    pub fn with_assets(body: Draw, assets: Arc<dyn gpui::AssetSource>) -> Self {
        let mut cx = HeadlessAppContext::with_asset_source(Arc::new(NoopTextSystem), assets);
        let probe = cx.update(|cx| {
            yard_ui::init(cx);
            ImageProbe::install(cx)
        });
        // GPUI draws once at open. Give each test time to configure its gates and scale.
        let window = cx
            .open_window(size(px(640.), px(480.)), |_, cx| cx.new(|_| Page(None)))
            .unwrap();
        let mut fixture = Self { cx, probe, window };
        fixture.replace(body);
        fixture
    }

    pub fn draw(&mut self) {
        self.cx
            .update_window(self.window.into(), |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .unwrap();
    }

    pub fn settle(&mut self) {
        self.draw();
        self.cx.run_until_parked();
        self.draw();
    }

    pub fn advance(&mut self, time: Duration) {
        self.cx.advance_clock(time);
        self.settle();
    }

    pub fn replace(&mut self, body: Draw) {
        self.cx.update(|cx| {
            self.window.entity(cx).unwrap().update(cx, |page, cx| {
                page.0 = Some(body);
                cx.notify();
            });
        });
    }

    pub fn snapshot(&self, id: &'static str) -> ImageSnapshot {
        self.probe.snapshot(id).expect("component painted")
    }

    pub fn configured_size(
        &mut self,
        width: Space,
        height: Space,
        density: &str,
        font: f32,
    ) -> gpui::Size<gpui::Pixels> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            serde_json::json!({
                "theme": { "ui_density": density, "ui_font_size": font, "mode": "dark" }
            })
            .to_string(),
        )
        .unwrap();
        self.cx
            .update_window(self.window.into(), |_, window, cx| {
                yard_settings::init(cx);
                yard_settings::load(cx, path);
                yard_ui::apply_theme_setting(cx);
                window.set_rem_size(yard_ui::ui_font_size(cx));
                size(width.px(window, cx), height.px(window, cx))
            })
            .unwrap()
    }
}
