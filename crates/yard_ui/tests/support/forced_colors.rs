//! Shared headless `Scene` capture harness, palettes, and WCAG 2.1 contrast
//! helpers for windows-forced-colors (#52) part C component tests.
//!
//! Captures painted `Quad`, `Shadow`, `Underline`, `MonochromeSprite` (both
//! text glyphs tagged with their shaped line string and SVG icons tagged with
//! their path), and `PolychromeSprite` (raster images with grayscale flag,
//! opacity, and pixel bytes) through GPUI's `PlatformHeadlessRenderer`.
#![allow(dead_code)]

#[path = "quads.rs"]
pub(super) mod quads;

use gpui::{
    AnyElement, App, AppContext, Bounds, Context, DevicePixels, FocusHandle, Font, FontId,
    FontMetrics, FontRun, GlyphId, HeadlessAppContext, Hsla, InteractiveElement, IntoElement,
    KeyDownEvent, Keystroke, LineLayout, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, NoopTextSystem, PaddedBool32, ParentElement, Pixels, PlatformAtlas,
    PlatformHeadlessRenderer, PlatformInput, PlatformTextSystem, Point, Render, RenderGlyphParams,
    Rgba, ScaledPixels, Scene, Size, Styled, TextRenderingMode, TileId, Window, WindowHandle,
    canvas, div, point, px, size,
};
use std::{
    borrow::Cow,
    cell::RefCell,
    collections::HashMap,
    fs,
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, AtomicU64, Ordering},
    },
};

#[cfg(feature = "test-support")]
use yard_ui::{
    A11yPreferences,
    forced_colors::{PaletteSource, SystemColorRole, decode_colorref},
    set_system_a11y_preferences_for_test, set_system_forced_colors_for_test,
};

/// One color per role as `0xRRGGBB`, in the order:
/// Window, WindowText, ButtonFace, ButtonText, Highlight, HighlightText, GrayText, Hotlight.
pub type Roles = [u32; 8];

/// Windows 11 built-in contrast theme "Aquatic" (`hcblack.theme`).
pub const AQUATIC: Roles = [
    0x202020, 0xFFFFFF, 0x202020, 0xFFFFFF, 0x8EE3F0, 0x263B50, 0xA6A6A6, 0x75E9FC,
];
/// Windows 11 built-in contrast theme "Desert" (`hcwhite.theme`).
pub const DESERT: Roles = [
    0xFFFAEF, 0x3D3D3D, 0xFFFAEF, 0x202020, 0x903909, 0xFFF5E3, 0x676767, 0x1C5E75,
];
/// Windows 11 built-in contrast theme "Dusk" (`hc1.theme`).
pub const DUSK: Roles = [
    0x2D3236, 0xFFFFFF, 0x2D3236, 0xB6F6F0, 0xA1BFDE, 0x212D3B, 0xA6A6A6, 0x70EBDE,
];
/// Windows 11 built-in contrast theme "Night sky" (`hc2.theme`).
pub const NIGHT_SKY: Roles = [
    0x000000, 0xFFFFFF, 0x000000, 0xFFEE32, 0xD6B4FD, 0x2B2B2B, 0xA6A6A6, 0x8080FF,
];
/// Custom contrast palette with distinct `ButtonFace != Window` and `ButtonText != WindowText`.
pub const CUSTOM: Roles = [
    0x0B1020, 0xF5F2E8, 0x141C33, 0xE2F4FF, 0xFFE066, 0x101010, 0x9AA4B2, 0x7CC6FE,
];
/// Valid high-contrast custom palette where `ButtonText == HighlightText` while
/// `ButtonFace != Highlight`. Used to ensure controls do not infer hover state
/// from color equality with `HighlightText`.
pub const CUSTOM_SHARED_BUTTON_AND_HIGHLIGHT_TEXT: Roles = [
    0x0B1020, 0xF5F2E8, 0x141C33, 0xFFE066, 0x103060, 0xFFE066, 0x9AA4B2, 0x7CC6FE,
];
/// Eight distinct opaque sentinel colors so any mismatched role fails immediately.
pub const SENTINELS: Roles = [
    0x112233, 0x445566, 0x778899, 0xAA3355, 0x22AA44, 0xEECC11, 0x8844CC, 0xDD6622,
];

/// The four built-in Windows 11 contrast themes, paired with human labels.
pub const BUILTIN_PALETTES: [(&str, Roles); 4] = [
    ("Aquatic", AQUATIC),
    ("Desert", DESERT),
    ("Dusk", DUSK),
    ("Night sky", NIGHT_SKY),
];

/// All palettes audited for contrast (the four built-in themes plus `CUSTOM`).
pub const AUDITED_PALETTES: [(&str, Roles); 5] = [
    ("Aquatic", AQUATIC),
    ("Desert", DESERT),
    ("Dusk", DUSK),
    ("Night sky", NIGHT_SKY),
    ("Custom", CUSTOM),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoleSlot {
    Window = 0,
    WindowText = 1,
    ButtonFace = 2,
    ButtonText = 3,
    Highlight = 4,
    HighlightText = 5,
    GrayText = 6,
    Hotlight = 7,
}

pub fn rgb_bytes(rgb: u32) -> [u8; 4] {
    let [_, r, g, b] = rgb.to_be_bytes();
    [r, g, b, 255]
}

pub fn role_bytes(roles: Roles, slot: RoleSlot) -> [u8; 4] {
    rgb_bytes(roles[slot as usize])
}

pub fn role_rgba(roles: Roles, slot: RoleSlot) -> Rgba {
    let [r, g, b, _] = role_bytes(roles, slot);
    Rgba {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a: 1.0,
    }
}

pub fn hsla_bytes(color: Hsla) -> [u8; 4] {
    let rgba = Rgba::from(color);
    [rgba.r, rgba.g, rgba.b, rgba.a].map(|channel| (channel * 255.0).round() as u8)
}

pub fn is_opaque(color: Hsla) -> bool {
    (color.a - 1.0).abs() <= 1e-3
}

pub fn is_transparent(color: Hsla) -> bool {
    color.a <= 1e-3
}

fn channels(color: Rgba) -> [f64; 3] {
    [color.r, color.g, color.b].map(f64::from)
}

fn luminance(rgb: [f64; 3]) -> f64 {
    let [r, g, b] = rgb.map(|channel| {
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn over(color: Rgba, background: [f64; 3]) -> [f64; 3] {
    let alpha = f64::from(color.a);
    let [r, g, b] = channels(color);
    let [br, bg, bb] = background;
    [
        r * alpha + br * (1.0 - alpha),
        g * alpha + bg * (1.0 - alpha),
        b * alpha + bb * (1.0 - alpha),
    ]
}

pub fn contrast_ratio(foreground: Rgba, surface: Rgba, root: Rgba) -> f64 {
    let background = over(surface, channels(root));
    let bg_lum = luminance(background);
    let fg_lum = luminance(over(foreground, background));
    (fg_lum.max(bg_lum) + 0.05) / (fg_lum.min(bg_lum) + 0.05)
}

pub fn assert_contrast(foreground: Hsla, surface: Hsla, root: Rgba, minimum: f64, label: &str) {
    let fg = Rgba::from(foreground);
    let bg = Rgba::from(surface);
    let ratio = contrast_ratio(fg, bg, root);
    assert!(
        ratio >= minimum,
        "{label}: contrast {ratio:.3} < {minimum} (fg={:?}, bg={:?})",
        hsla_bytes(foreground),
        hsla_bytes(surface),
    );
}

#[cfg(feature = "test-support")]
pub fn colorref(rgb: u32) -> u32 {
    let [_, r, g, b] = rgb.to_be_bytes();
    u32::from_le_bytes([r, g, b, 0])
}

#[cfg(feature = "test-support")]
fn sys_slot(role: SystemColorRole) -> usize {
    match role {
        SystemColorRole::Window => 0,
        SystemColorRole::WindowText => 1,
        SystemColorRole::ButtonFace => 2,
        SystemColorRole::ButtonText => 3,
        SystemColorRole::Highlight => 4,
        SystemColorRole::HighlightText => 5,
        SystemColorRole::GrayText => 6,
        SystemColorRole::Hotlight => 7,
    }
}

#[cfg(feature = "test-support")]
#[derive(Clone)]
pub struct FakePalette(Rc<RefCell<Roles>>);

#[cfg(feature = "test-support")]
impl FakePalette {
    pub fn new(roles: Roles) -> Self {
        Self(Rc::new(RefCell::new(roles)))
    }

    pub fn set(&self, roles: Roles) {
        *self.0.borrow_mut() = roles;
    }
}

#[cfg(feature = "test-support")]
impl PaletteSource for FakePalette {
    fn read_color(&mut self, role: SystemColorRole) -> Result<u32, &'static str> {
        let _ = decode_colorref(0);
        Ok(colorref(self.0.borrow()[sys_slot(role)]))
    }
}

const GLYPH_TAG_BASE: u32 = 1000;

/// Text system that wraps `NoopTextSystem` and provides non-empty glyph raster
/// bounds so GPUI emits `MonochromeSprite`s for every painted text glyph,
/// tagged with the shaped line text.
#[derive(Clone)]
pub struct RasterizingTextSystem {
    next_tag: Arc<AtomicU32>,
    texts: Arc<Mutex<HashMap<u32, String>>>,
}

impl Default for RasterizingTextSystem {
    fn default() -> Self {
        Self {
            next_tag: Arc::new(AtomicU32::new(GLYPH_TAG_BASE)),
            texts: Arc::default(),
        }
    }
}

impl RasterizingTextSystem {
    pub fn text_for(&self, glyph_id: GlyphId) -> Option<String> {
        self.texts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&glyph_id.0)
            .cloned()
    }
}

impl PlatformTextSystem for RasterizingTextSystem {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> gpui::Result<()> {
        NoopTextSystem.add_fonts(fonts)
    }

    fn all_font_names(&self) -> Vec<String> {
        NoopTextSystem.all_font_names()
    }

    fn font_id(&self, font: &Font) -> gpui::Result<FontId> {
        NoopTextSystem.font_id(font)
    }

    fn font_metrics(&self, font_id: FontId) -> FontMetrics {
        NoopTextSystem.font_metrics(font_id)
    }

    fn typographic_bounds(&self, font_id: FontId, glyph_id: GlyphId) -> gpui::Result<Bounds<f32>> {
        let normalized = if glyph_id.0 >= GLYPH_TAG_BASE {
            GlyphId(1)
        } else {
            glyph_id
        };
        NoopTextSystem.typographic_bounds(font_id, normalized)
    }

    fn advance(&self, font_id: FontId, glyph_id: GlyphId) -> gpui::Result<Size<f32>> {
        let normalized = if glyph_id.0 >= GLYPH_TAG_BASE {
            GlyphId(1)
        } else {
            glyph_id
        };
        NoopTextSystem.advance(font_id, normalized)
    }

    fn glyph_for_char(&self, font_id: FontId, ch: char) -> Option<GlyphId> {
        NoopTextSystem.glyph_for_char(font_id, ch)
    }

    fn glyph_raster_bounds(
        &self,
        _params: &RenderGlyphParams,
    ) -> gpui::Result<Bounds<DevicePixels>> {
        Ok(Bounds {
            origin: point(DevicePixels(0), DevicePixels(-8)),
            size: size(DevicePixels(6), DevicePixels(10)),
        })
    }

    fn rasterize_glyph(
        &self,
        _params: &RenderGlyphParams,
        raster_bounds: Bounds<DevicePixels>,
    ) -> gpui::Result<(Size<DevicePixels>, Vec<u8>)> {
        let count =
            (raster_bounds.size.width.0.max(0) * raster_bounds.size.height.0.max(0)) as usize;
        Ok((raster_bounds.size, vec![255; count]))
    }

    fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
        let mut layout = NoopTextSystem.layout_line(text, font_size, runs);
        let tag = self.next_tag.fetch_add(1, Ordering::Relaxed);
        for run in &mut layout.runs {
            let mut glyphs = std::mem::take(&mut run.glyphs).into_vec();
            for glyph in &mut glyphs {
                glyph.id = GlyphId(tag);
            }
            run.glyphs = gpui::ShapedGlyphs::from_vec(glyphs);
        }
        self.texts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(tag, text.to_owned());
        layout
    }

    fn recommended_rendering_mode(
        &self,
        _font_id: FontId,
        _font_size: Pixels,
    ) -> TextRenderingMode {
        TextRenderingMode::Grayscale
    }
}

#[derive(Clone, Debug)]
enum TileKind {
    Glyph(GlyphId),
    Svg(String),
    Image(Vec<u8>),
}

#[derive(Default)]
struct AtlasState {
    next_id: u32,
    by_key: HashMap<gpui::AtlasKey, gpui::AtlasTile>,
    by_tile: HashMap<u32, TileKind>,
}

#[derive(Default)]
struct RecordingAtlas {
    state: Mutex<AtlasState>,
}

impl RecordingAtlas {
    fn kind_of(&self, tile_id: TileId) -> Option<TileKind> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .by_tile
            .get(&tile_id.0)
            .cloned()
    }
}

impl PlatformAtlas for RecordingAtlas {
    fn get_or_insert_with<'a>(
        &self,
        key: gpui::AtlasKey,
        build: &mut dyn FnMut() -> gpui::Result<Option<(Size<DevicePixels>, Cow<'a, [u8]>)>>,
    ) -> gpui::Result<Option<gpui::AtlasTile>> {
        if let Some(tile) = self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .by_key
            .get(&key)
            .copied()
        {
            return Ok(Some(tile));
        }
        let Some((raster_size, bytes)) = build()? else {
            return Ok(None);
        };
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(tile) = state.by_key.get(&key).copied() {
            return Ok(Some(tile));
        }
        state.next_id += 1;
        let id = state.next_id;
        let tile = gpui::AtlasTile {
            texture_id: gpui::AtlasTextureId {
                index: 0,
                kind: key.texture_kind(),
            },
            tile_id: TileId(id),
            padding: 0,
            bounds: Bounds {
                origin: point(DevicePixels(0), DevicePixels(0)),
                size: raster_size,
            },
        };
        let kind = match &key {
            gpui::AtlasKey::Glyph(params) => TileKind::Glyph(params.glyph_id),
            gpui::AtlasKey::Svg(params) => TileKind::Svg(params.path.to_string()),
            gpui::AtlasKey::Image(_) => TileKind::Image(bytes.into_owned()),
        };
        state.by_tile.insert(id, kind);
        state.by_key.insert(key, tile);
        Ok(Some(tile))
    }

    fn remove(&self, key: &gpui::AtlasKey) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .by_key
            .remove(key);
    }

    fn remove_where(&self, predicate: &mut dyn FnMut(&gpui::AtlasKey) -> bool) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .by_key
            .retain(|key, _| !predicate(key));
    }

    fn texture_bytes(&self, _texture_id: gpui::AtlasTextureId) -> usize {
        0
    }

    fn take_glyphs_invalidated(&self) -> bool {
        false
    }

    fn contains(&self, key: &gpui::AtlasKey) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .by_key
            .contains_key(key)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaintedQuad {
    pub bounds: Bounds<Pixels>,
    pub background: Option<Hsla>,
    pub border_color: Hsla,
    pub border_widths: [f32; 4],
    pub border_style: gpui::BorderStyle,
    pub corner_radii: [f32; 4],
}

impl PaintedQuad {
    pub fn has_any_border(&self) -> bool {
        self.border_widths.iter().any(|&w| w > 0.0) && !is_transparent(self.border_color)
    }

    pub fn has_all_borders(&self) -> bool {
        self.border_widths.iter().all(|&w| w > 0.0) && !is_transparent(self.border_color)
    }

    pub fn max_border_width(&self) -> f32 {
        self.border_widths.into_iter().fold(0.0_f32, f32::max)
    }

    pub fn solid_bg(&self) -> Option<Hsla> {
        self.background.filter(|color| !is_transparent(*color))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaintedShadow {
    pub element_bounds: Bounds<Pixels>,
    pub blur_radius: f32,
    pub color: Hsla,
    pub inset: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaintedUnderline {
    pub bounds: Bounds<Pixels>,
    pub color: Hsla,
    pub thickness: f32,
    pub wavy: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaintedGlyph {
    pub text: String,
    pub bounds: Bounds<Pixels>,
    pub color: Hsla,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaintedIcon {
    pub svg_path: String,
    pub bounds: Bounds<Pixels>,
    pub color: Hsla,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaintedImage {
    pub bounds: Bounds<Pixels>,
    pub grayscale: bool,
    pub opacity: f32,
    pub pixels: Vec<u8>,
}

/// Complete painted primitives captured from one headless frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneSnapshot {
    pub quads: Vec<PaintedQuad>,
    pub shadows: Vec<PaintedShadow>,
    pub underlines: Vec<PaintedUnderline>,
    pub glyphs: Vec<PaintedGlyph>,
    pub icons: Vec<PaintedIcon>,
    pub images: Vec<PaintedImage>,
}

fn unscale_bounds(bounds: Bounds<ScaledPixels>, scale: f32) -> Bounds<Pixels> {
    bounds.map(|value| px(value.as_f32() / scale))
}

fn rects_overlap(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    a.left() < b.right() && b.left() < a.right() && a.top() < b.bottom() && b.top() < a.bottom()
}

fn contained_in(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    inner.left() >= outer.left()
        && inner.right() <= outer.right()
        && inner.top() >= outer.top()
        && inner.bottom() <= outer.bottom()
}

impl SceneSnapshot {
    pub fn quads_in(&self, region: Bounds<Pixels>) -> Vec<&PaintedQuad> {
        let padded = region.dilate(px(4.));
        self.quads
            .iter()
            .filter(|quad| contained_in(quad.bounds, padded))
            .collect()
    }

    pub fn border_quads_in(&self, region: Bounds<Pixels>) -> Vec<&PaintedQuad> {
        self.quads_in(region)
            .into_iter()
            .filter(|quad| quad.has_any_border())
            .collect()
    }

    pub fn fills_in(&self, region: Bounds<Pixels>) -> Vec<Hsla> {
        self.quads_in(region)
            .into_iter()
            .filter_map(|quad| quad.solid_bg())
            .collect()
    }

    pub fn glyphs_in(&self, region: Bounds<Pixels>) -> Vec<&PaintedGlyph> {
        self.glyphs
            .iter()
            .filter(|glyph| region.contains(&glyph.bounds.center()))
            .collect()
    }

    pub fn glyphs_named(&self, text: &str) -> Vec<&PaintedGlyph> {
        self.glyphs
            .iter()
            .filter(|glyph| glyph.text == text)
            .collect()
    }

    pub fn icons_in(&self, region: Bounds<Pixels>) -> Vec<&PaintedIcon> {
        self.icons
            .iter()
            .filter(|icon| region.contains(&icon.bounds.center()))
            .collect()
    }

    pub fn shadows_for(&self, region: Bounds<Pixels>) -> Vec<&PaintedShadow> {
        let padded = region.dilate(px(6.));
        self.shadows
            .iter()
            .filter(|shadow| rects_overlap(shadow.element_bounds, padded))
            .collect()
    }

    pub fn underlines_in(&self, region: Bounds<Pixels>) -> Vec<&PaintedUnderline> {
        self.underlines
            .iter()
            .filter(|underline| region.contains(&underline.bounds.center()))
            .collect()
    }

    pub fn images_in(&self, region: Bounds<Pixels>) -> Vec<&PaintedImage> {
        self.images
            .iter()
            .filter(|image| region.contains(&image.bounds.center()))
            .collect()
    }

    /// Bounding union of all glyphs matching `text`, useful for hovering or
    /// clicking a menu item by its rendered label.
    pub fn text_bounds(&self, text: &str) -> Bounds<Pixels> {
        let glyphs = self.glyphs_named(text);
        assert!(
            !glyphs.is_empty(),
            "expected rendered glyphs for text {text:?}, saw {:?}",
            self.glyphs
                .iter()
                .map(|g| g.text.as_str())
                .collect::<Vec<_>>()
        );
        glyphs
            .into_iter()
            .map(|glyph| glyph.bounds)
            .reduce(|acc, next| acc.union(&next))
            .unwrap()
    }
}

struct RecordingRenderer {
    atlas: Arc<RecordingAtlas>,
    text_system: Arc<RasterizingTextSystem>,
    scale: Arc<Mutex<f32>>,
    last: Arc<Mutex<SceneSnapshot>>,
}

impl PlatformHeadlessRenderer for RecordingRenderer {
    fn render_scene_to_image(
        &mut self,
        scene: &Scene,
        _size: Size<DevicePixels>,
    ) -> gpui::Result<gpui::BgraImage> {
        let scale = *self.scale.lock().unwrap_or_else(|e| e.into_inner());
        let quads = quads::reconstruct_quads(&scene.quads)
            .into_iter()
            .map(|quad| PaintedQuad {
                bounds: unscale_bounds(quad.bounds, scale),
                background: quad.background.as_solid(),
                border_color: quad.border_color,
                border_widths: [
                    quad.border_widths.top.as_f32() / scale,
                    quad.border_widths.right.as_f32() / scale,
                    quad.border_widths.bottom.as_f32() / scale,
                    quad.border_widths.left.as_f32() / scale,
                ],
                border_style: quad.border_style,
                corner_radii: [
                    quad.corner_radii.top_left.as_f32() / scale,
                    quad.corner_radii.top_right.as_f32() / scale,
                    quad.corner_radii.bottom_right.as_f32() / scale,
                    quad.corner_radii.bottom_left.as_f32() / scale,
                ],
            })
            .collect();
        let shadows = scene
            .shadows
            .iter()
            .map(|shadow| PaintedShadow {
                element_bounds: unscale_bounds(shadow.shape_bounds, scale),
                blur_radius: shadow.blur_radius.as_f32() / scale,
                color: shadow.color,
                inset: u32::from(shadow.inset.as_bool()),
            })
            .collect();
        let wavy_true = PaddedBool32::from(true);
        let underlines = scene
            .underlines
            .iter()
            .map(|underline| PaintedUnderline {
                bounds: unscale_bounds(underline.bounds, scale),
                color: underline.color,
                thickness: underline.thickness.as_f32() / scale,
                wavy: underline.wavy == wavy_true,
            })
            .collect();
        let mut glyphs = Vec::new();
        let mut icons = Vec::new();
        for sprite in &scene.monochrome_sprites {
            let bounds = unscale_bounds(sprite.bounds, scale);
            match self.atlas.kind_of(sprite.tile.tile_id) {
                Some(TileKind::Glyph(glyph_id)) => {
                    let text = self.text_system.text_for(glyph_id).unwrap_or_default();
                    glyphs.push(PaintedGlyph {
                        text,
                        bounds,
                        color: sprite.color,
                    });
                }
                Some(TileKind::Svg(svg_path)) => {
                    icons.push(PaintedIcon {
                        svg_path,
                        bounds,
                        color: sprite.color,
                    });
                }
                _ => {}
            }
        }
        for sprite in &scene.subpixel_sprites {
            let bounds = unscale_bounds(sprite.bounds, scale);
            if let Some(TileKind::Glyph(glyph_id)) = self.atlas.kind_of(sprite.tile.tile_id) {
                let text = self.text_system.text_for(glyph_id).unwrap_or_default();
                glyphs.push(PaintedGlyph {
                    text,
                    bounds,
                    color: sprite.color,
                });
            }
        }
        let grayscale_true = PaddedBool32::from(true);
        let images = scene
            .polychrome_sprites
            .iter()
            .map(|sprite| {
                let pixels = match self.atlas.kind_of(sprite.tile.tile_id) {
                    Some(TileKind::Image(bytes)) => bytes,
                    _ => Vec::new(),
                };
                PaintedImage {
                    bounds: unscale_bounds(sprite.bounds, scale),
                    grayscale: sprite.grayscale == grayscale_true,
                    opacity: sprite.opacity,
                    pixels,
                }
            })
            .collect();
        *self.last.lock().unwrap_or_else(|e| e.into_inner()) = SceneSnapshot {
            quads,
            shadows,
            underlines,
            glyphs,
            icons,
            images,
        };
        gpui::BgraImage::from_bgra(1, 1, vec![0; 4])
    }

    fn render_scene(&mut self, _: &Scene, _: Size<DevicePixels>) -> gpui::Result<()> {
        Ok(())
    }

    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.atlas.clone()
    }
}

pub type BoundsMap = Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>;

/// Wraps `element` in a container that records its laid-out bounds under `name`.
pub fn probe_box(
    map: &BoundsMap,
    name: &'static str,
    element: impl IntoElement,
) -> impl IntoElement {
    let map = map.clone();
    div().relative().flex_none().child(element).child(
        canvas(
            move |bounds, _, _| {
                map.borrow_mut().insert(name, bounds);
            },
            |_, (), _, _| {},
        )
        .absolute()
        .inset_0(),
    )
}

type RenderBody = Rc<dyn Fn(&BoundsMap, &mut Window, &mut App) -> AnyElement>;

struct Board {
    bounds: BoundsMap,
    root_focus: FocusHandle,
    body: RenderBody,
    set_root_text_color: bool,
}

impl Render for Board {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = (self.body)(&self.bounds, window, cx);
        let mut root = div()
            .id("forced-colors-board")
            .track_focus(&self.root_focus)
            .size_full()
            .bg(yard_ui::palette(cx).background)
            .p_4();
        if self.set_root_text_color {
            root = root.text_color(yard_ui::palette(cx).text);
        }
        root.child(content)
            .child(yard_ui::render_menu_overlay(&self.root_focus, window, cx))
    }
}

pub struct TempSettingsFile(PathBuf);

impl TempSettingsFile {
    pub fn write(mode: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "yard-fc-comp-{}-{}.json",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        let json = serde_json::json!({
            "theme": { "mode": mode },
            "accessibility": { "high_contrast": "system" },
        });
        fs::write(&path, json.to_string()).expect("write temp settings");
        Self(path)
    }

    pub fn path(&self) -> PathBuf {
        self.0.clone()
    }
}

impl Drop for TempSettingsFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub struct SceneHarness {
    pub cx: HeadlessAppContext,
    pub bounds: BoundsMap,
    pub root_focus: FocusHandle,
    window: WindowHandle<Board>,
    scale: Arc<Mutex<f32>>,
    last_scene: Arc<Mutex<SceneSnapshot>>,
    _settings: TempSettingsFile,
    #[cfg(feature = "test-support")]
    palette: Option<FakePalette>,
}

impl SceneHarness {
    pub fn open(
        mode: &str,
        viewport: Size<Pixels>,
        body: impl Fn(&BoundsMap, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        Self::open_with_options(mode, viewport, true, body)
    }

    fn open_with_options(
        mode: &str,
        viewport: Size<Pixels>,
        set_root_text_color: bool,
        body: impl Fn(&BoundsMap, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        let settings = TempSettingsFile::write(mode);
        let text_system = Arc::new(RasterizingTextSystem::default());
        let atlas = Arc::new(RecordingAtlas::default());
        let scale = Arc::new(Mutex::new(1.0_f32));
        let last_scene = Arc::new(Mutex::new(SceneSnapshot::default()));

        let r_atlas = atlas.clone();
        let r_text = text_system.clone();
        let r_scale = scale.clone();
        let r_scene = last_scene.clone();
        let mut cx =
            HeadlessAppContext::with_platform(text_system, Arc::new(yard_ui::Assets), move || {
                Ok(Some(Box::new(RecordingRenderer {
                    atlas: r_atlas.clone(),
                    text_system: r_text.clone(),
                    scale: r_scale.clone(),
                    last: r_scene.clone(),
                })))
            });
        cx.update(|cx| {
            yard_settings::init(cx);
            yard_settings::load(cx, settings.0.clone());
            yard_ui::init(cx);
            yard_ui::register_window_bar_colors(cx);
            yard_ui::register_theme_setting(cx);
            yard_ui::register_accessibility_setting(cx);
            yard_ui::bind_text_input_keys(cx);
            yard_ui::bind_text_area_keys(cx);
            yard_ui::finish_theme_startup(cx);
            cx.set_reduce_motion(true);
        });
        let bounds = BoundsMap::default();
        let board_bounds = bounds.clone();
        let body: RenderBody = Rc::new(body);
        let window = cx
            .open_window(viewport, |window, cx| {
                window.activate_window();
                window.set_rem_size(yard_ui::ui_font_size(cx));
                cx.new(|cx| Board {
                    bounds: board_bounds,
                    root_focus: cx.focus_handle(),
                    body,
                    set_root_text_color,
                })
            })
            .expect("open headless scene window");
        let root_focus = cx
            .update_window(window.into(), |board, _, cx| {
                board
                    .downcast::<Board>()
                    .unwrap()
                    .read(cx)
                    .root_focus
                    .clone()
            })
            .unwrap();
        let mut harness = Self {
            cx,
            bounds,
            root_focus,
            window,
            scale,
            last_scene,
            _settings: settings,
            #[cfg(feature = "test-support")]
            palette: None,
        };
        harness.draw();
        harness
    }

    #[cfg(feature = "test-support")]
    pub fn open_forced(
        roles: Roles,
        viewport: Size<Pixels>,
        body: impl Fn(&BoundsMap, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        let mut harness = Self::open("dark", viewport, body);
        harness.enable_forced_colors(roles);
        harness
    }

    /// Opens a forced-colors scene whose root container mirrors `Shell::render`
    /// by not injecting a test-only `.text_color(...)` override.
    #[cfg(feature = "test-support")]
    pub fn open_forced_without_root_text_color(
        roles: Roles,
        viewport: Size<Pixels>,
        body: impl Fn(&BoundsMap, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        let mut harness = Self::open_with_options("dark", viewport, false, body);
        harness.enable_forced_colors(roles);
        harness
    }

    #[cfg(feature = "test-support")]
    pub fn enable_forced_colors(&mut self, roles: Roles) {
        let palette = match &self.palette {
            Some(existing) => {
                existing.set(roles);
                existing.clone()
            }
            None => {
                let fake = FakePalette::new(roles);
                self.cx.update(|cx| {
                    set_system_forced_colors_for_test(cx, fake.clone());
                });
                self.palette = Some(fake.clone());
                fake
            }
        };
        let _ = palette;
        self.cx.update(|cx| {
            set_system_a11y_preferences_for_test(
                cx,
                A11yPreferences {
                    high_contrast: Some(true),
                    reduce_motion: Some(true),
                    ..Default::default()
                },
            );
        });
        self.draw();
    }

    #[cfg(feature = "test-support")]
    pub fn disable_forced_colors(&mut self) {
        self.cx.update(|cx| {
            set_system_a11y_preferences_for_test(
                cx,
                A11yPreferences {
                    high_contrast: Some(false),
                    reduce_motion: Some(true),
                    ..Default::default()
                },
            );
        });
        self.draw();
    }

    pub fn draw(&mut self) -> SceneSnapshot {
        self.bounds.borrow_mut().clear();
        let scale_slot = self.scale.clone();
        self.cx
            .update_window(self.window.into(), |_, window, cx| {
                *scale_slot.lock().unwrap_or_else(|e| e.into_inner()) = window.scale_factor();
                window.refresh();
                window.draw(cx).clear(cx);
                window.render_to_image().expect("capture headless scene");
            })
            .expect("draw window");
        self.last_scene
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn settle(&mut self) -> SceneSnapshot {
        self.draw();
        self.cx.run_until_parked();
        self.draw()
    }

    pub fn update_window<R>(&mut self, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        self.cx
            .update_window(self.window.into(), |_, window, cx| f(window, cx))
            .expect("update window")
    }

    pub fn box_bounds(&self, name: &'static str) -> Bounds<Pixels> {
        *self
            .bounds
            .borrow()
            .get(name)
            .unwrap_or_else(|| panic!("missing probed box {name:?}"))
    }

    pub fn hover_point(&mut self, position: Point<Pixels>) -> SceneSnapshot {
        self.update_window(|window, cx| {
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position,
                    ..Default::default()
                }),
                cx,
            );
        });
        self.draw()
    }

    pub fn hover_box(&mut self, name: &'static str) -> SceneSnapshot {
        let at = self.box_bounds(name).center();
        self.hover_point(at)
    }

    pub fn leave_hover(&mut self) -> SceneSnapshot {
        self.hover_point(point(px(2.), px(2.)))
    }

    pub fn mouse_down_at(&mut self, position: Point<Pixels>) -> SceneSnapshot {
        self.update_window(|window, cx| {
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position,
                    ..Default::default()
                }),
                cx,
            );
            window.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position,
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
        });
        self.draw()
    }

    pub fn mouse_up_at(&mut self, position: Point<Pixels>) -> SceneSnapshot {
        self.update_window(|window, cx| {
            window.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left,
                    position,
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
        });
        self.draw()
    }

    pub fn press_box(&mut self, name: &'static str) -> SceneSnapshot {
        let at = self.box_bounds(name).center();
        self.mouse_down_at(at)
    }

    pub fn release_box(&mut self, name: &'static str) -> SceneSnapshot {
        let at = self.box_bounds(name).center();
        self.mouse_up_at(at)
    }

    pub fn click_box(&mut self, name: &'static str) -> SceneSnapshot {
        let at = self.box_bounds(name).center();
        self.mouse_down_at(at);
        self.mouse_up_at(at)
    }

    /// Marks the window as keyboard-driven (`last_input_was_keyboard() == true`)
    /// and focuses `target`, returning the freshly captured scene.
    pub fn focus_via_keyboard(&mut self, target: &FocusHandle) -> SceneSnapshot {
        self.update_window(|window, cx| {
            window.dispatch_event(
                PlatformInput::KeyDown(KeyDownEvent {
                    keystroke: Keystroke {
                        key: "shift".into(),
                        modifiers: Modifiers::shift(),
                        ..Default::default()
                    },
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
            target.focus(window, cx);
        });
        self.draw()
    }

    pub fn dispatch_key(&mut self, key: &'static str) -> SceneSnapshot {
        let keystroke = Keystroke::parse(key).unwrap_or_else(|e| panic!("key {key:?}: {e}"));
        self.update_window(|window, cx| {
            window.dispatch_event(
                PlatformInput::KeyDown(KeyDownEvent {
                    keystroke,
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
        });
        self.draw()
    }
}

/// Asserts that `region` displays WinUI's two-stroke high-contrast focus visual:
/// an outer opaque `WindowText` border and a strictly inset inner opaque `Window`
/// border.
pub fn assert_two_stroke_focus_ring(
    scene: &SceneSnapshot,
    region: Bounds<Pixels>,
    roles: Roles,
    label: &str,
) {
    let expected_outer = role_bytes(roles, RoleSlot::WindowText);
    let expected_inner = role_bytes(roles, RoleSlot::Window);
    let borders: Vec<_> = scene
        .quads
        .iter()
        .filter(|quad| {
            quad.has_all_borders()
                && contained_in(quad.bounds, region.dilate(px(8.)))
                && quad.bounds.size.width >= region.size.width - px(6.)
                && quad.bounds.size.height >= region.size.height - px(6.)
        })
        .collect();
    let has_pair = borders.iter().any(|outer| {
        hsla_bytes(outer.border_color) == expected_outer
            && borders.iter().any(|inner| {
                hsla_bytes(inner.border_color) == expected_inner
                    && inner.bounds.left() > outer.bounds.left() + px(0.25)
                    && inner.bounds.right() < outer.bounds.right() - px(0.25)
                    && inner.bounds.top() > outer.bounds.top() + px(0.25)
                    && inner.bounds.bottom() < outer.bounds.bottom() - px(0.25)
            })
    });
    assert!(
        has_pair,
        "{label}: expected two-stroke focus visual (WindowText={expected_outer:?} outside, \
         Window={expected_inner:?} strictly inside) around {region:?}, found borders: {borders:#?}"
    );
}

/// Asserts that `region` displays only a single normal-theme focus stroke
/// (`border_focused`), without a forced-colors inner `Window` stroke.
pub fn assert_single_stroke_focus_ring(
    scene: &SceneSnapshot,
    region: Bounds<Pixels>,
    border_focused: Hsla,
    background: Hsla,
    label: &str,
) {
    let focused_bytes = hsla_bytes(border_focused);
    let bg_bytes = hsla_bytes(background);
    let borders: Vec<_> = scene
        .quads
        .iter()
        .filter(|quad| {
            quad.has_all_borders()
                && contained_in(quad.bounds, region.dilate(px(8.)))
                && quad.bounds.size.width >= region.size.width - px(6.)
                && quad.bounds.size.height >= region.size.height - px(6.)
        })
        .collect();
    let outer = borders
        .iter()
        .find(|quad| hsla_bytes(quad.border_color) == focused_bytes);
    assert!(
        outer.is_some(),
        "{label}: expected single border_focused stroke ({focused_bytes:?}) around {region:?}, got {borders:#?}"
    );
    let outer = outer.unwrap();
    let has_inner_bg_stroke = borders.iter().any(|inner| {
        hsla_bytes(inner.border_color) == bg_bytes
            && inner.bounds.left() > outer.bounds.left() + px(0.25)
            && inner.bounds.right() < outer.bounds.right() - px(0.25)
            && inner.bounds.top() > outer.bounds.top() + px(0.25)
            && inner.bounds.bottom() < outer.bounds.bottom() - px(0.25)
    });
    assert!(
        !has_inner_bg_stroke,
        "{label}: normal theme focus ring must not paint a forced-colors inner Window stroke: {borders:#?}"
    );
}

/// Asserts that every painted primitive inside `region` is either fully
/// transparent or fully opaque (no opacity fades on disabled controls).
pub fn assert_no_opacity_fade_in(scene: &SceneSnapshot, region: Bounds<Pixels>, label: &str) {
    for quad in scene.quads_in(region) {
        if let Some(bg) = quad.background {
            assert!(
                is_transparent(bg) || is_opaque(bg),
                "{label}: quad background must not fade opacity, got alpha={} ({quad:?})",
                bg.a
            );
        }
        if quad.has_any_border() {
            assert!(
                is_opaque(quad.border_color),
                "{label}: quad border must not fade opacity, got alpha={} ({quad:?})",
                quad.border_color.a
            );
        }
    }
    for glyph in scene.glyphs_in(region) {
        assert!(
            is_opaque(glyph.color),
            "{label}: text glyph {:?} must not fade opacity, got alpha={}",
            glyph.text,
            glyph.color.a
        );
    }
    for icon in scene.icons_in(region) {
        assert!(
            is_opaque(icon.color),
            "{label}: icon {:?} must not fade opacity, got alpha={}",
            icon.svg_path,
            icon.color.a
        );
    }
}

/// Asserts that a raised surface inside `region` paints an opaque `WindowText`
/// outline on all four sides and ZERO drop shadows while forced colors are on.
pub fn assert_raised_surface_forced(
    scene: &SceneSnapshot,
    region: Bounds<Pixels>,
    roles: Roles,
    label: &str,
) {
    let window_text = role_bytes(roles, RoleSlot::WindowText);
    let window_bg = role_bytes(roles, RoleSlot::Window);
    let shadows = scene.shadows_for(region);
    assert!(
        shadows.is_empty(),
        "{label}: raised surface must paint no shadow under forced colors, got {shadows:#?}"
    );
    let has_window_bg = scene.quads_in(region).iter().any(|quad| {
        quad.solid_bg()
            .is_some_and(|bg| hsla_bytes(bg) == window_bg)
    });
    assert!(
        has_window_bg,
        "{label}: raised surface must paint Window background ({window_bg:?}) in {region:?}"
    );
    let has_outline = scene.border_quads_in(region).iter().any(|quad| {
        quad.has_all_borders()
            && hsla_bytes(quad.border_color) == window_text
            && quad.bounds.size.width >= region.size.width - px(4.)
            && quad.bounds.size.height >= region.size.height - px(4.)
    });
    assert!(
        has_outline,
        "{label}: raised surface must paint a 4-sided WindowText ({window_text:?}) outline in {region:?}, got {:?}",
        scene.border_quads_in(region)
    );
}

/// Border signature used to confirm pressed/hover/resting shapes differ without
/// hardcoding specific pixel sizes or border styles.
#[derive(Clone, Debug, PartialEq)]
pub struct BorderSignature {
    pub widths_hundredths: [u32; 4],
    pub color: [u8; 4],
    pub style: gpui::BorderStyle,
    pub inset_x_hundredths: i32,
    pub inset_y_hundredths: i32,
}

pub fn border_signatures(scene: &SceneSnapshot, region: Bounds<Pixels>) -> Vec<BorderSignature> {
    scene
        .border_quads_in(region)
        .into_iter()
        .map(|quad| BorderSignature {
            widths_hundredths: quad.border_widths.map(|w| (w * 100.0).round() as u32),
            color: hsla_bytes(quad.border_color),
            style: quad.border_style,
            inset_x_hundredths: ((quad.bounds.left() - region.left()).as_f32() * 100.0).round()
                as i32,
            inset_y_hundredths: ((quad.bounds.top() - region.top()).as_f32() * 100.0).round()
                as i32,
        })
        .collect()
}

/// Color-blind geometry of one visible painted quad inside a region.
#[derive(Clone, Debug, PartialEq)]
pub struct QuadShape {
    pub left_hundredths: i32,
    pub top_hundredths: i32,
    pub width_hundredths: u32,
    pub height_hundredths: u32,
    pub has_fill: bool,
    pub border_widths_hundredths: [u32; 4],
    pub border_style: gpui::BorderStyle,
    pub corner_radii_hundredths: [u32; 4],
}

/// Color-blind shape signature of all painted primitives inside a region.
/// Two states that only swap colors keep the same `RegionShape`.
#[derive(Clone, Debug, PartialEq)]
pub struct RegionShape {
    pub quads: Vec<QuadShape>,
    pub icon_count: usize,
    pub underline_count: usize,
}

pub fn region_shape(scene: &SceneSnapshot, region: Bounds<Pixels>) -> RegionShape {
    let visible: Vec<&PaintedQuad> = scene
        .quads_in(region)
        .into_iter()
        .filter(|quad| quad.solid_bg().is_some() || quad.has_any_border())
        .collect();
    let to_shape = |quad: &PaintedQuad| QuadShape {
        left_hundredths: ((quad.bounds.left() - region.left()).as_f32() * 100.0).round() as i32,
        top_hundredths: ((quad.bounds.top() - region.top()).as_f32() * 100.0).round() as i32,
        width_hundredths: (quad.bounds.size.width.as_f32() * 100.0).round() as u32,
        height_hundredths: (quad.bounds.size.height.as_f32() * 100.0).round() as u32,
        has_fill: quad.solid_bg().is_some(),
        border_widths_hundredths: if quad.has_any_border() {
            quad.border_widths.map(|w| (w * 100.0).round() as u32)
        } else {
            [0; 4]
        },
        border_style: quad.border_style,
        corner_radii_hundredths: quad.corner_radii.map(|r| (r * 100.0).round() as u32),
    };
    let mut quads = Vec::with_capacity(visible.len());
    for (idx, quad) in visible.iter().enumerate() {
        let shape = to_shape(quad);
        // Drop a borderless fill quad that is completely occluded by a later
        // opaque quad with identical bounds and corner radii (for example a
        // redundant hover `.bg(Highlight)` painted underneath an opaque
        // `forced_indicator_surface` canvas of the exact same size and radius).
        let occluded_duplicate = !quad.has_any_border()
            && visible[idx + 1..].iter().any(|later| {
                later.solid_bg().is_some_and(is_opaque) && {
                    let later_shape = to_shape(later);
                    later_shape.left_hundredths == shape.left_hundredths
                        && later_shape.top_hundredths == shape.top_hundredths
                        && later_shape.width_hundredths == shape.width_hundredths
                        && later_shape.height_hundredths == shape.height_hundredths
                        && later_shape.corner_radii_hundredths == shape.corner_radii_hundredths
                }
            });
        if !occluded_duplicate {
            quads.push(shape);
        }
    }
    RegionShape {
        quads,
        icon_count: scene.icons_in(region).len(),
        underline_count: scene.underlines_in(region).len(),
    }
}
