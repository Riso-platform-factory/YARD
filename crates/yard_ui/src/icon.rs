//! Wraps Zed's `ui` crate at revision
//! ddb90e5e89d346f21847281727e1644b8bb2cc37, licensed GPL-3.0-or-later.
//! Copyright Zed Industries, Inc.

use crate::{IconId, TextColor};
use gpui::{
    App, AssetSource, Hsla, IntoElement, Pixels, Rems, RenderOnce, SharedString, Styled, Svg,
    Transformation, Window, rems, svg,
};
use std::borrow::Cow;

/// The bundled icons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconName {
    ArrowDown,
    ArrowUp,
    Check,
    ChevronDown,
    ChevronRight,
    Close,
    Dash,
    GenericClose,
    GenericMaximize,
    GenericMinimize,
    GenericRestore,
    Image,
    Info,
    LoadCircle,
    Menu,
    Person,
    Plus,
    ThreadsSidebarLeftOpen,
    ThreadsSidebarLeftClosed,
    ThreadsSidebarRightOpen,
    ThreadsSidebarRightClosed,
    Warning,
    XCircle,
}

impl IconName {
    pub const ALL: &[IconName] = &[
        Self::ArrowDown,
        Self::ArrowUp,
        Self::Check,
        Self::ChevronDown,
        Self::ChevronRight,
        Self::Close,
        Self::Dash,
        Self::GenericClose,
        Self::GenericMaximize,
        Self::GenericMinimize,
        Self::GenericRestore,
        Self::Image,
        Self::Info,
        Self::LoadCircle,
        Self::Menu,
        Self::Person,
        Self::Plus,
        Self::ThreadsSidebarLeftOpen,
        Self::ThreadsSidebarLeftClosed,
        Self::ThreadsSidebarRightOpen,
        Self::ThreadsSidebarRightClosed,
        Self::Warning,
        Self::XCircle,
    ];

    pub fn path(self) -> &'static str {
        match self {
            Self::ArrowDown => "icons/arrow_down.svg",
            Self::ArrowUp => "icons/arrow_up.svg",
            Self::Check => "icons/check.svg",
            Self::ChevronDown => "icons/chevron_down.svg",
            Self::ChevronRight => "icons/chevron_right.svg",
            Self::Close => "icons/close.svg",
            Self::Dash => "icons/dash.svg",
            Self::GenericClose => "icons/generic_close.svg",
            Self::GenericMaximize => "icons/generic_maximize.svg",
            Self::GenericMinimize => "icons/generic_minimize.svg",
            Self::GenericRestore => "icons/generic_restore.svg",
            Self::Image => "icons/image.svg",
            Self::Info => "icons/info.svg",
            Self::LoadCircle => "icons/load_circle.svg",
            Self::Menu => "icons/menu.svg",
            Self::Person => "icons/person.svg",
            Self::Plus => "icons/plus.svg",
            Self::ThreadsSidebarLeftOpen => "icons/threads_sidebar_left_open.svg",
            Self::ThreadsSidebarLeftClosed => "icons/threads_sidebar_left_closed.svg",
            Self::ThreadsSidebarRightOpen => "icons/threads_sidebar_right_open.svg",
            Self::ThreadsSidebarRightClosed => "icons/threads_sidebar_right_closed.svg",
            Self::Warning => "icons/warning.svg",
            Self::XCircle => "icons/x_circle.svg",
        }
    }

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::ArrowDown => "yard.arrow_down",
            Self::ArrowUp => "yard.arrow_up",
            Self::Check => "yard.check",
            Self::ChevronDown => "yard.chevron_down",
            Self::ChevronRight => "yard.chevron_right",
            Self::Close => "yard.close",
            Self::Dash => "yard.dash",
            Self::GenericClose => "yard.generic_close",
            Self::GenericMaximize => "yard.generic_maximize",
            Self::GenericMinimize => "yard.generic_minimize",
            Self::GenericRestore => "yard.generic_restore",
            Self::Image => "yard.image",
            Self::Info => "yard.info",
            Self::LoadCircle => "yard.load_circle",
            Self::Menu => "yard.menu",
            Self::Person => "yard.person",
            Self::Plus => "yard.plus",
            Self::ThreadsSidebarLeftOpen => "yard.threads_sidebar_left_open",
            Self::ThreadsSidebarLeftClosed => "yard.threads_sidebar_left_closed",
            Self::ThreadsSidebarRightOpen => "yard.threads_sidebar_right_open",
            Self::ThreadsSidebarRightClosed => "yard.threads_sidebar_right_closed",
            Self::Warning => "yard.warning",
            Self::XCircle => "yard.x_circle",
        }
    }

    pub(crate) fn bytes(self) -> &'static [u8] {
        bundled(self.path()).expect("every IconName has a bundled SVG")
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

const FILES: &[(&str, &[u8])] = &[
    (
        "icons/arrow_down.svg",
        include_bytes!("../assets/icons/arrow_down.svg"),
    ),
    (
        "icons/arrow_left.svg",
        include_bytes!("../assets/icons/arrow_left.svg"),
    ),
    (
        "icons/arrow_right.svg",
        include_bytes!("../assets/icons/arrow_right.svg"),
    ),
    (
        "icons/arrow_up.svg",
        include_bytes!("../assets/icons/arrow_up.svg"),
    ),
    (
        "icons/backspace.svg",
        include_bytes!("../assets/icons/backspace.svg"),
    ),
    (
        "icons/command.svg",
        include_bytes!("../assets/icons/command.svg"),
    ),
    (
        "icons/control.svg",
        include_bytes!("../assets/icons/control.svg"),
    ),
    (
        "icons/delete.svg",
        include_bytes!("../assets/icons/delete.svg"),
    ),
    (
        "icons/escape.svg",
        include_bytes!("../assets/icons/escape.svg"),
    ),
    (
        "icons/option.svg",
        include_bytes!("../assets/icons/option.svg"),
    ),
    (
        "icons/page_down.svg",
        include_bytes!("../assets/icons/page_down.svg"),
    ),
    (
        "icons/page_up.svg",
        include_bytes!("../assets/icons/page_up.svg"),
    ),
    (
        "icons/return.svg",
        include_bytes!("../assets/icons/return.svg"),
    ),
    (
        "icons/shift.svg",
        include_bytes!("../assets/icons/shift.svg"),
    ),
    (
        "icons/space.svg",
        include_bytes!("../assets/icons/space.svg"),
    ),
    ("icons/tab.svg", include_bytes!("../assets/icons/tab.svg")),
    (
        "icons/check.svg",
        include_bytes!("../assets/icons/check.svg"),
    ),
    (
        "icons/chevron_down.svg",
        include_bytes!("../assets/icons/chevron_down.svg"),
    ),
    (
        "icons/chevron_right.svg",
        include_bytes!("../assets/icons/chevron_right.svg"),
    ),
    (
        "icons/close.svg",
        include_bytes!("../assets/icons/close.svg"),
    ),
    ("icons/dash.svg", include_bytes!("../assets/icons/dash.svg")),
    (
        "icons/generic_close.svg",
        include_bytes!("../assets/icons/generic_close.svg"),
    ),
    (
        "icons/generic_maximize.svg",
        include_bytes!("../assets/icons/generic_maximize.svg"),
    ),
    (
        "icons/generic_minimize.svg",
        include_bytes!("../assets/icons/generic_minimize.svg"),
    ),
    (
        "icons/generic_restore.svg",
        include_bytes!("../assets/icons/generic_restore.svg"),
    ),
    (
        "icons/image.svg",
        include_bytes!("../assets/icons/image.svg"),
    ),
    ("icons/info.svg", include_bytes!("../assets/icons/info.svg")),
    (
        "icons/load_circle.svg",
        include_bytes!("../assets/icons/load_circle.svg"),
    ),
    ("icons/menu.svg", include_bytes!("../assets/icons/menu.svg")),
    (
        "icons/person.svg",
        include_bytes!("../assets/icons/person.svg"),
    ),
    ("icons/plus.svg", include_bytes!("../assets/icons/plus.svg")),
    (
        "icons/threads_sidebar_left_open.svg",
        include_bytes!("../assets/icons/threads_sidebar_left_open.svg"),
    ),
    (
        "icons/threads_sidebar_left_closed.svg",
        include_bytes!("../assets/icons/threads_sidebar_left_closed.svg"),
    ),
    (
        "icons/threads_sidebar_right_open.svg",
        include_bytes!("../assets/icons/threads_sidebar_right_open.svg"),
    ),
    (
        "icons/threads_sidebar_right_closed.svg",
        include_bytes!("../assets/icons/threads_sidebar_right_closed.svg"),
    ),
    (
        "icons/warning.svg",
        include_bytes!("../assets/icons/warning.svg"),
    ),
    (
        "icons/x_circle.svg",
        include_bytes!("../assets/icons/x_circle.svg"),
    ),
];

fn bundled(path: &str) -> Option<&'static [u8]> {
    FILES
        .iter()
        .find_map(|&(bundled, bytes)| (bundled == path).then_some(bytes))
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
        Ok(FILES
            .iter()
            .filter(|(bundled, _)| bundled.starts_with(path))
            .map(|&(bundled, _)| SharedString::new_static(bundled))
            .collect())
    }
}

#[cfg(test)]
mod tests;
