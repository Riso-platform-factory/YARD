//! Wraps Zed's `ui` crate at revision
//! ddb90e5e89d346f21847281727e1644b8bb2cc37, licensed GPL-3.0-or-later.
//! Copyright Zed Industries, Inc.

use crate::{IconId, TextColor};
use gpui::{
    App, AssetSource, Hsla, IntoElement, Pixels, Rems, RenderOnce, SharedString, Styled, Svg,
    Transformation, Window, rems, svg,
};
use std::borrow::Cow;

struct IconEntry {
    id: &'static str,
    path: &'static str,
    bytes: &'static [u8],
}

// Keep the enum indices, iteration order and lookup table aligned from one list.
macro_rules! icon_catalog {
    (
        icons { $($variant:ident, $stem:literal, $dir:literal;)* }
        keycaps { $($keycap:literal;)* }
    ) => {
        /// The bundled icons.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u16)]
        pub enum IconName {
            $($variant,)*
        }

        impl IconName {
            pub const ALL: &[Self] = &[$(Self::$variant,)*];
        }

        pub(super) static ENTRIES: &[super::IconEntry] = &[
            $(super::IconEntry {
                id: concat!("yard.", $stem),
                path: concat!("icons/", $stem, ".svg"),
                bytes: include_bytes!(concat!("../../assets/", $dir, "/", $stem, ".svg")),
            },)*
        ];

        pub(super) static KEYCAPS: &[(&str, &[u8])] = &[
            $((
                concat!("icons/", $keycap, ".svg"),
                include_bytes!(concat!("../../assets/icons/", $keycap, ".svg")),
            ),)*
        ];
    };
}

mod catalog;
pub use catalog::IconName;
use catalog::{ENTRIES, KEYCAPS};

impl IconName {
    pub fn path(self) -> &'static str {
        ENTRIES[self as usize].path
    }

    pub(crate) fn id(self) -> &'static str {
        ENTRIES[self as usize].id
    }

    pub(crate) fn bytes(self) -> &'static [u8] {
        ENTRIES[self as usize].bytes
    }

    pub(crate) fn from_id(id: &str) -> Option<Self> {
        let index = ENTRIES.binary_search_by(|entry| entry.id.cmp(id)).ok()?;
        Some(Self::ALL[index])
    }

    /// Finds a built-in icon by its snake_case name, such as `arrow_down`.
    pub fn from_name(name: &str) -> Option<Self> {
        let index = ENTRIES
            .binary_search_by(|entry| entry.id["yard.".len()..].cmp(name))
            .ok()?;
        Some(Self::ALL[index])
    }
}

/// The size of an [`Icon`], in rems.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IconSize {
    Indicator,
    XSmall,
    Small,
    #[default]
    Medium,
    XLarge,
}

impl IconSize {
    pub fn rems(self) -> Rems {
        match self {
            Self::Indicator => rems(0.625),
            Self::XSmall => rems(0.75),
            Self::Small => rems(0.875),
            Self::Medium => rems(1.),
            Self::XLarge => rems(3.),
        }
    }

    pub(crate) fn zed(self) -> ui::IconSize {
        match self {
            Self::Indicator => ui::IconSize::Indicator,
            Self::XSmall => ui::IconSize::XSmall,
            Self::Small => ui::IconSize::Small,
            Self::Medium => ui::IconSize::Medium,
            Self::XLarge => ui::IconSize::XLarge,
        }
    }
}

/// A theme-tinted icon.
#[derive(IntoElement)]
pub struct Icon {
    id: IconId,
    size: IconSize,
    color: TextColor,
    tint: Option<Hsla>,
    transformation: Option<Transformation>,
}

impl Icon {
    pub fn new(id: impl Into<IconId>) -> Self {
        Self {
            id: id.into(),
            size: IconSize::default(),
            color: TextColor::default(),
            tint: None,
            transformation: None,
        }
    }

    pub fn size(mut self, size: IconSize) -> Self {
        self.size = size;
        self
    }

    pub fn color(mut self, color: TextColor) -> Self {
        self.color = color;
        self.tint = None;
        self
    }

    pub(crate) fn tint(mut self, color: Hsla) -> Self {
        self.tint = Some(color);
        self
    }

    /// Applies a paint transform to the icon, keeping its layout size.
    pub fn transform(mut self, transformation: Transformation) -> Self {
        self.transformation = Some(transformation);
        self
    }
}

impl RenderOnce for Icon {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let size = self.size.rems().to_pixels(window.rem_size());
        let color = self.tint.unwrap_or_else(|| self.color.hsla(cx));
        let bytes = self.id.bytes(cx);
        resolved_svg(
            self.id,
            bytes,
            size,
            color,
            self.tint.is_none().then_some((self.size, self.color)),
            move |svg| match self.transformation {
                Some(transform) => svg.with_transformation(transform),
                None => svg,
            },
        )
    }
}

pub(crate) fn resolved_svg<E>(
    id: IconId,
    bytes: &'static [u8],
    size: Pixels,
    color: Hsla,
    appearance: Option<(IconSize, TextColor)>,
    style: impl FnOnce(Svg) -> E,
) -> impl IntoElement
where
    E: gpui::Element<PrepaintState = Option<gpui::Hitbox>> + gpui::InteractiveElement,
{
    paint::IconSvg {
        svg: style(svg().data(bytes).size(size).flex_none().text_color(color)),
        id,
        appearance,
        #[cfg(feature = "test-support")]
        bytes,
    }
}

mod paint;

#[cfg(feature = "test-support")]
mod draw_record;
#[cfg(feature = "test-support")]
pub use draw_record::{IconDraw, clear_icon_draws_for_test, icon_draws_for_test};

/// The bundled icon files, given to GPUI by the startup.
pub struct Assets;

fn bundled(path: &str) -> Option<&'static [u8]> {
    if let Ok(index) = ENTRIES.binary_search_by(|entry| entry.path.cmp(path)) {
        return Some(ENTRIES[index].bytes);
    }
    let index = KEYCAPS
        .binary_search_by(|&(keycap, _)| keycap.cmp(path))
        .ok()?;
    Some(KEYCAPS[index].1)
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        match bundled(path) {
            Some(bytes) => {
                tracing::trace!(path, "asset loaded");
                Ok(Some(Cow::Borrowed(bytes)))
            }
            None => {
                if path.starts_with("icons/") {
                    log::warn!("asset {path} is not bundled");
                }
                Ok(None)
            }
        }
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        let icons = &ENTRIES[ENTRIES.partition_point(|entry| entry.path < path)..];
        let keycaps = &KEYCAPS[KEYCAPS.partition_point(|&(keycap, _)| keycap < path)..];
        Ok(icons
            .iter()
            .map(|entry| entry.path)
            .take_while(|bundled| bundled.starts_with(path))
            .chain(
                keycaps
                    .iter()
                    .map(|&(keycap, _)| keycap)
                    .take_while(|bundled| bundled.starts_with(path)),
            )
            .map(SharedString::new_static)
            .collect())
    }
}

#[cfg(test)]
mod tests;
