//! Images and avatars with a fixed layout across load states.

mod decode;
mod loader;
mod remote;
pub use remote::install_remote_images;
#[doc(hidden)]
pub mod test_support;

use crate::{Icon, IconName, IconSize, Label, LabelSize, Space};
use gpui::{
    AnyElement, App, AvailableSpace, Bounds, ContentMask, Corners, DevicePixels, Edges, Element,
    ElementId, GlobalElementId, InspectorElementId, IntoElement, LayoutId, ObjectFit,
    ParentElement, Pixels, RenderOnce, Role, SharedString, Size, Style, Styled, Window,
    accesskit::Node, div, fill, px, quad, size,
};
use loader::Load;
use std::{panic::Location, path::PathBuf, sync::Arc, time::Duration};
use test_support::{ImageProbe, ImageSnapshot, Paint};
use theme::ActiveTheme;
use unicode_segmentation::UnicodeSegmentation;

pub const PLACEHOLDER_DELAY: Duration = Duration::from_millis(150);

/// Encoded bytes, a local file, an application asset, or an HTTPS URL.
#[derive(Clone, PartialEq, Eq)]
pub enum ImageSource {
    Bytes(Arc<[u8]>),
    File(PathBuf),
    Asset(SharedString),
    Url(SharedString),
}

type Factory = Box<dyn FnOnce() -> AnyElement>;

// GPUI's ObjectFit is neither Copy nor hashable. Keep its choice in the cache
// key and let GPUI compute the same bounds for decoding and painting.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Fit {
    Contain,
    Cover,
    Fill,
    ScaleDown,
    None,
}

impl Fit {
    fn get_bounds(self, bounds: Bounds<Pixels>, layout: Size<DevicePixels>) -> Bounds<Pixels> {
        match self {
            Self::Contain => ObjectFit::Contain,
            Self::Cover => ObjectFit::Cover,
            Self::Fill => ObjectFit::Fill,
            Self::ScaleDown => ObjectFit::ScaleDown,
            Self::None => ObjectFit::None,
        }
        .get_bounds(bounds, layout)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct SvgTarget {
    size: Size<Pixels>,
    fit: Fit,
    scale_bits: u32,
}

/// An image in a fixed box, with optional loading and fallback content.
pub struct Image<Accessibility = Option<SharedString>> {
    id: ElementId,
    source: ImageSource,
    size: (Space, Space),
    fit: Fit,
    accessibility: Accessibility,
    loading: Option<Factory>,
    fallback: Option<Factory>,
    transport: Option<remote::RemoteTransport>,
    retry: usize,
}

impl Image {
    /// Starts an image. Choose its accessibility with [Image::alt] or [Image::decorative].
    #[track_caller]
    #[allow(
        clippy::new_ret_no_self,
        reason = "only an image with a chosen accessibility treatment can be drawn"
    )]
    pub fn new(source: ImageSource) -> Image<()> {
        Image {
            id: Location::caller().into(),
            source,
            size: (Space::S32, Space::S32),
            fit: Fit::Contain,
            accessibility: (),
            loading: None,
            fallback: None,
            transport: None,
            retry: 0,
        }
    }
}

impl<Accessibility> Image<Accessibility> {
    /// Assigns a stable, sibling-unique ID for images created at the same call site.
    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = id.into();
        self
    }

    pub fn size(mut self, width: Space, height: Space) -> Self {
        self.size = (width, height);
        self
    }

    pub fn fit(mut self, fit: ObjectFit) -> Self {
        self.fit = match fit {
            ObjectFit::Contain => Fit::Contain,
            ObjectFit::Cover => Fit::Cover,
            ObjectFit::Fill => Fit::Fill,
            ObjectFit::ScaleDown => Fit::ScaleDown,
            ObjectFit::None => Fit::None,
        };
        self
    }

    pub fn alt(self, text: impl Into<SharedString>) -> Image {
        self.with_accessibility(Some(text.into()))
    }

    pub fn decorative(self) -> Image {
        self.with_accessibility(None)
    }

    fn with_accessibility(self, accessibility: Option<SharedString>) -> Image {
        Image {
            id: self.id,
            source: self.source,
            size: self.size,
            fit: self.fit,
            accessibility,
            loading: self.loading,
            fallback: self.fallback,
            transport: self.transport,
            retry: self.retry,
        }
    }

    pub fn with_loading(mut self, factory: impl FnOnce() -> AnyElement + 'static) -> Self {
        self.loading = Some(Box::new(factory));
        self
    }

    pub fn with_fallback(mut self, factory: impl FnOnce() -> AnyElement + 'static) -> Self {
        self.fallback = Some(Box::new(factory));
        self
    }

    /// Raise this count in the event that requests a retry. A changed count
    /// reloads a failed image once. Loading and loaded images ignore it.
    pub fn retry(mut self, count: usize) -> Self {
        self.retry = count;
        self
    }
}

impl IntoElement for Image {
    type Element = gpui::ViewElement<Self>;

    #[track_caller]
    fn into_element(self) -> Self::Element {
        gpui::ViewElement::new(self)
    }
}

impl RenderOnce for Image {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let blank_alt = self
            .accessibility
            .as_ref()
            .is_some_and(|text| text.trim().is_empty());
        ImageElement {
            id: self.id,
            source: Some(self.source),
            size: self.size,
            fit: self.fit,
            name: self.accessibility.filter(|_| !blank_alt),
            blank_alt,
            transport: self.transport,
            retry: self.retry,
            content: Content::Image {
                loading: self.loading,
                fallback: self.fallback,
            },
        }
    }
}

/// Named avatar sizes use the same scale as the rest of YARD's layout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AvatarSize {
    Small,
    #[default]
    Medium,
    Large,
}

impl AvatarSize {
    fn space(self) -> Space {
        match self {
            Self::Small => Space::S16,
            Self::Medium => Space::S24,
            Self::Large => Space::S32,
        }
    }

    fn label_size(self) -> LabelSize {
        match self {
            Self::Small => LabelSize::XSmall,
            Self::Medium => LabelSize::Small,
            Self::Large => LabelSize::Default,
        }
    }

    fn icon_size(self) -> IconSize {
        match self {
            Self::Small => IconSize::Indicator,
            Self::Medium => IconSize::XSmall,
            Self::Large => IconSize::Medium,
        }
    }
}

/// A circular portrait with initials or a person icon while no photo is available.
#[derive(IntoElement)]
pub struct Avatar {
    id: ElementId,
    name: SharedString,
    source: Option<ImageSource>,
    size: AvatarSize,
    retry: usize,
    border: bool,
    decorative: bool,
}

impl Avatar {
    #[track_caller]
    pub fn new(name: impl Into<SharedString>) -> Self {
        Self {
            id: Location::caller().into(),
            name: name.into(),
            source: None,
            size: AvatarSize::default(),
            retry: 0,
            border: false,
            decorative: false,
        }
    }

    /// Assigns a stable, sibling-unique ID for avatars created at the same call site.
    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = id.into();
        self
    }

    pub fn image(mut self, source: ImageSource) -> Self {
        self.source = Some(source);
        self
    }

    pub fn size(mut self, size: AvatarSize) -> Self {
        self.size = size;
        self
    }

    pub fn with_border(mut self) -> Self {
        self.border = true;
        self
    }

    pub fn decorative(mut self) -> Self {
        self.decorative = true;
        self
    }

    /// Raise this count in the event that requests a retry. A changed count
    /// reloads a failed image once. Loading and loaded images ignore it.
    pub fn retry(mut self, count: usize) -> Self {
        self.retry = count;
        self
    }
}

impl RenderOnce for Avatar {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let mut initials = String::new();
        for grapheme in self
            .name
            .split_whitespace()
            .take(2)
            .filter_map(|word| word.graphemes(true).next())
        {
            let uppercase = grapheme.to_uppercase();
            // Some case mappings expand one grapheme into several characters.
            if uppercase.graphemes(true).count() == 1 {
                initials.push_str(&uppercase);
            } else {
                initials.push_str(grapheme);
            }
        }
        ImageElement {
            id: self.id,
            source: self.source,
            size: (self.size.space(), self.size.space()),
            fit: Fit::Cover,
            name: (!self.decorative && !self.name.trim().is_empty()).then_some(self.name),
            blank_alt: false,
            transport: None,
            retry: self.retry,
            content: Content::Avatar {
                initials: initials.into(),
                size: self.size,
                border: self.border,
            },
        }
    }
}

enum Content {
    Image {
        loading: Option<Factory>,
        fallback: Option<Factory>,
    },
    Avatar {
        initials: SharedString,
        size: AvatarSize,
        border: bool,
    },
}

struct ImageElement {
    id: ElementId,
    source: Option<ImageSource>,
    size: (Space, Space),
    fit: Fit,
    name: Option<SharedString>,
    blank_alt: bool,
    transport: Option<remote::RemoteTransport>,
    retry: usize,
    content: Content,
}

enum Visible {
    Empty,
    Placeholder,
    Fallback,
    CustomLoading,
    CustomFallback,
    Initials(SharedString),
    Person,
    Raster(decode::Decoded),
}

struct Prepared {
    visible: Visible,
    child: Option<AnyElement>,
    accessibility: Option<Node>,
    observe_accessibility: bool,
}

struct BlankAlt(bool);

impl Element for ImageElement {
    type RequestLayoutState = ();
    type PrepaintState = Prepared;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let dimensions = size(self.size.0.px(window, cx), self.size.1.px(window, cx));
        let style = Style {
            size: dimensions.map(Into::into),
            flex_shrink: 0.,
            ..Default::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Prepared {
        let id = id.expect("image ID");
        window.with_element_state(id, |previous: Option<BlankAlt>, _| {
            if self.blank_alt && !previous.is_some_and(|previous| previous.0) {
                log::warn!("image has blank alt text and will be decorative");
            }
            ((), BlankAlt(self.blank_alt))
        });
        let target = match &self.source {
            Some(ImageSource::Asset(name))
                if name
                    .rsplit_once('.')
                    .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("svg")) =>
            {
                Some(SvgTarget {
                    size: bounds.size,
                    fit: self.fit,
                    scale_bits: window.scale_factor().to_bits(),
                })
            }
            _ => None,
        };
        let display = Load::display(
            id,
            self.source.as_ref(),
            target,
            self.transport.as_ref(),
            self.retry,
            window,
            cx,
        );
        let (visible, mut child) = self.content.prepare(display, cx);
        if let Some(child) = &mut child {
            child.prepaint_as_root(
                bounds.origin,
                bounds.size.map(AvailableSpace::Definite),
                window,
                cx,
            );
        }
        Prepared {
            visible,
            child,
            accessibility: None,
            observe_accessibility: cx.has_global::<ImageProbe>(),
        }
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        state: &mut Prepared,
        window: &mut Window,
        cx: &mut App,
    ) {
        let radius = if matches!(&self.content, Content::Avatar { .. }) {
            bounds.size.width / 2.
        } else {
            Pixels::ZERO
        };
        let clip = bounds.intersect(&window.content_mask().bounds);
        let paint = match &state.visible {
            Visible::Raster(decoded) => {
                let image_bounds = self.fit.get_bounds(bounds, decoded.layout_size);
                let image = &decoded.pixels;
                if window
                    .paint_image(
                        bounds,
                        image_bounds,
                        Corners::all(radius),
                        image.clone(),
                        0,
                        false,
                    )
                    .is_err()
                {
                    tracing::debug!("image paint failed");
                }
                let rgba_at_origin = image
                    .as_bytes(0)
                    .and_then(|bytes| bytes.first_chunk::<4>())
                    .map(|&[b, g, r, a]| [r, g, b, a])
                    .unwrap_or_default();
                Paint::Raster {
                    bounds: image_bounds,
                    clip,
                    pixels: image.size(0),
                    rgba_at_origin,
                    frame_count: image.frame_count(),
                }
            }
            Visible::Empty => Paint::Empty,
            Visible::Placeholder => {
                window.paint_quad(fill(bounds, cx.theme().colors().element_disabled));
                Paint::Placeholder
            }
            Visible::Fallback => Paint::Fallback,
            Visible::CustomLoading => Paint::CustomLoading,
            Visible::CustomFallback => Paint::CustomFallback,
            Visible::Person => Paint::Icon(IconName::Person),
            Visible::Initials(text) => Paint::Initials(text.clone()),
        };

        if let Some(child) = &mut state.child {
            if matches!(state.visible, Visible::Initials(_) | Visible::Person) {
                window.paint_quad(
                    fill(bounds, cx.theme().colors().element_disabled)
                        .corner_radii(Corners::all(radius)),
                );
            }
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                child.paint(window, cx)
            });
        }
        if matches!(&self.content, Content::Avatar { border: true, .. }) {
            window.paint_quad(quad(
                bounds,
                Corners::all(radius),
                gpui::transparent_black(), // ui-rules: transparent fill for the border overlay
                Edges::all(px(1.)),        // ui-rules: 1 px avatar outline
                cx.theme().colors().border_variant,
                Default::default(),
            ));
        }
        if let (Some(probe), Some(id)) = (cx.try_global::<ImageProbe>(), id) {
            probe.record_paint(
                id,
                ImageSnapshot {
                    bounds,
                    corner_radius: radius,
                    paint,
                    accessibility: test_support::accessibility(
                        self,
                        id,
                        state.accessibility.take(),
                    ),
                },
            );
        }
    }

    fn a11y_role(&self) -> Option<Role> {
        self.name.as_ref().map(|_| Role::Image)
    }

    fn write_a11y_info(&self, node: &mut Node) {
        if let Some(name) = &self.name {
            node.set_label(name.to_string());
        }
    }

    fn a11y_synthetic_children(
        &mut self,
        state: &mut Prepared,
        builder: &mut gpui::A11ySubtreeBuilder,
    ) {
        if state.observe_accessibility {
            state.accessibility = Some(builder.parent_node().clone());
        }
    }
}

impl Content {
    fn prepare(&mut self, display: loader::Display, cx: &App) -> (Visible, Option<AnyElement>) {
        use loader::Display;
        if let Display::Loaded(image) = display {
            return (Visible::Raster(image), None);
        }
        let center = || div().size_full().flex().items_center().justify_center();
        let (visible, child) = match self {
            Self::Avatar { initials, size, .. } if initials.is_empty() => (
                Visible::Person,
                center().child(
                    Icon::new(IconName::Person)
                        .size(size.icon_size())
                        .tint(cx.theme().colors().icon_muted),
                ),
            ),
            Self::Avatar { initials, size, .. } => (
                Visible::Initials(initials.clone()),
                center().child(Label::new(initials.clone()).size(size.label_size())),
            ),
            Self::Image { loading, .. } if matches!(display, Display::Delayed) => {
                return match loading.take() {
                    Some(factory) => (
                        Visible::CustomLoading,
                        Some(center().child(factory()).into_any_element()),
                    ),
                    None => (Visible::Placeholder, None),
                };
            }
            Self::Image { fallback, .. } if matches!(display, Display::Failed) => {
                if let Some(factory) = fallback.take() {
                    return (
                        Visible::CustomFallback,
                        Some(center().child(factory()).into_any_element()),
                    );
                }
                (
                    Visible::Fallback,
                    center().bg(cx.theme().colors().element_disabled).child(
                        Icon::new(IconName::Image)
                            .size(IconSize::XSmall)
                            .tint(cx.theme().colors().icon_muted),
                    ),
                )
            }
            Self::Image { .. } => return (Visible::Empty, None),
        };
        (visible, Some(child.into_any_element()))
    }
}
