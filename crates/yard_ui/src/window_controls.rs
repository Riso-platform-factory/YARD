//! Adapts Zed's `platform_title_bar` crate at revision
//! ddb90e5e89d346f21847281727e1644b8bb2cc37, licensed GPL-3.0-or-later.
//! Copyright Zed Industries, Inc.
//!
//! `WindowsWindowButtons` adapts `WindowsWindowControls` and
//! `WindowsCaptionButton`, from `platforms/platform_windows.rs`.
//!
//! `parse_button_layout` adapts GPUI's `WindowButtonLayout::parse`, from the
//! same revision, licensed Apache-2.0. Copyright Zed Industries, Inc.

use crate::{IconId, IconName, IconSize, h_flex, icon::resolved_svg, icon_registry::replacement};
use gpui::{
    AccessibleAction, App, ClickEvent, Decorations, Div, ElementId, InteractiveElement,
    IntoElement, MAX_BUTTONS_PER_SIDE, MouseButton, ParentElement, Pixels, Point, Rems, RenderOnce,
    ResizeEdge, Role, Stateful, StatefulInteractiveElement, Styled, Window, WindowButton,
    WindowButtonLayout, WindowControlArea, WindowControls, div, prelude::FluentBuilder, px,
};
use theme::ActiveTheme;

gpui::actions!(yard, [CloseWindow]);

/// The buttons of one side of a title bar, in their order.
pub type ButtonSide = [Option<WindowButton>; MAX_BUTTONS_PER_SIDE];

/// The name announced for a window caption button.
fn window_button_a11y_label(button: WindowButton, maximized: bool, cx: &App) -> gpui::SharedString {
    match button {
        WindowButton::Minimize => yard_i18n::t(cx, "yard_ui.minimize"),
        WindowButton::Maximize if maximized => yard_i18n::t(cx, "yard_ui.restore"),
        WindowButton::Maximize => yard_i18n::t(cx, "yard_ui.maximize"),
        WindowButton::Close => yard_i18n::t(cx, "yard_ui.close"),
    }
}

/// The layout drawn when the desktop names none: minimize, maximize, and
/// close on the right, as GPUI's Linux default.
pub fn default_button_layout() -> WindowButtonLayout {
    WindowButtonLayout {
        left: [None; MAX_BUTTONS_PER_SIDE],
        right: [
            Some(WindowButton::Minimize),
            Some(WindowButton::Maximize),
            Some(WindowButton::Close),
        ],
    }
}

/// Parses a GNOME-style button layout, such as `close,minimize:maximize`:
/// the buttons before `:` go left, the others right. A name it does not know
/// is skipped, and so is a button already placed. `None` when the string
/// names buttons but none it knows.
pub fn parse_button_layout(layout: &str) -> Option<WindowButtonLayout> {
    fn index(button: WindowButton) -> usize {
        match button {
            WindowButton::Minimize => 0,
            WindowButton::Maximize => 1,
            WindowButton::Close => 2,
        }
    }

    fn parse_side(
        side: &str,
        seen: &mut [bool; MAX_BUTTONS_PER_SIDE],
        unknown: &mut usize,
    ) -> ButtonSide {
        let mut result = [None; MAX_BUTTONS_PER_SIDE];
        let mut next = 0;
        for name in side
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            let button = match name {
                "minimize" => WindowButton::Minimize,
                "maximize" => WindowButton::Maximize,
                "close" => WindowButton::Close,
                _ => {
                    *unknown += 1;
                    continue;
                }
            };
            if seen[index(button)] {
                continue;
            }
            if let Some(slot) = result.get_mut(next) {
                *slot = Some(button);
                seen[index(button)] = true;
                next += 1;
            }
        }
        result
    }

    let (left, right) = layout.split_once(':').unwrap_or(("", layout));
    let mut seen = [false; MAX_BUTTONS_PER_SIDE];
    let mut unknown = 0;
    let parsed = WindowButtonLayout {
        left: parse_side(left, &mut seen, &mut unknown),
        right: parse_side(right, &mut seen, &mut unknown),
    };
    let empty = parsed.left.iter().chain(&parsed.right).all(Option::is_none);
    (unknown == 0 || !empty).then_some(parsed)
}

/// The system YARD runs on, as far as the title bar cares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Platform {
    Mac,
    Linux,
    Windows,
}

impl Platform {
    pub(crate) const CURRENT: Platform = if cfg!(target_os = "macos") {
        Platform::Mac
    } else if cfg!(target_os = "windows") {
        Platform::Windows
    } else {
        Platform::Linux
    };
}

/// The buttons a title bar draws on each side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct DrawnSides {
    pub(crate) left: Option<ButtonSide>,
    pub(crate) right: Option<ButtonSide>,
}

/// The buttons a title bar draws: on Linux with client decorations, each side
/// of the desktop's layout that has a button, and nothing anywhere else.
pub(crate) fn drawn_sides(
    platform: Platform,
    decorations: Decorations,
    layout: Option<WindowButtonLayout>,
) -> DrawnSides {
    let client = matches!(decorations, Decorations::Client { .. });
    match layout {
        Some(layout) if platform == Platform::Linux && client => DrawnSides {
            left: layout.left[0].is_some().then_some(layout.left),
            right: layout.right[0].is_some().then_some(layout.right),
        },
        _ => DrawnSides::default(),
    }
}

/// Whether the title bar draws the Windows caption buttons: on Windows,
/// whenever the window is not fullscreen. Windows has no choice of
/// decorations, so they do not depend on it.
pub(crate) fn draws_windows_buttons(platform: Platform, fullscreen: bool) -> bool {
    platform == Platform::Windows && !fullscreen
}

/// The buttons of `side` that the platform supports, in order. Close is
/// always supported.
#[cfg(test)]
fn shown_buttons(side: &ButtonSide, supported: WindowControls) -> Vec<WindowButton> {
    shown_button_slots(side, supported)
        .map(|(_, button)| button)
        .collect()
}

fn shown_button_slots(
    side: &ButtonSide,
    supported: WindowControls,
) -> impl Iterator<Item = (usize, WindowButton)> + '_ {
    side.iter().enumerate().filter_map(move |(slot, button)| {
        let button = (*button)?;
        let shown = match button {
            WindowButton::Minimize => supported.minimize,
            WindowButton::Maximize => supported.maximize,
            WindowButton::Close => true,
        };
        shown.then_some((slot, button))
    })
}

const LINUX_BUTTON_SIZE: Rems = Rems(1.25);
const LINUX_BUTTON_SPACING: Rems = Rems(0.75);

pub(crate) fn linux_button_width(
    side: &ButtonSide,
    supported: WindowControls,
    rem: Pixels,
) -> Pixels {
    let count = shown_button_slots(side, supported).count() as f32;
    if count == 0. {
        return Pixels::ZERO;
    }
    rem * (LINUX_BUTTON_SIZE.0 * count + LINUX_BUTTON_SPACING.0 * (count + 1.))
}

/// What the title bar asks of the window. Each one runs in its own
/// `window-control{action}` group.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WindowControlAction {
    Minimize,
    Maximize,
    Restore,
    Close,
    /// Lets the window manager move the window with the pointer.
    Move,
    /// Lets the window manager resize the window from an edge or a corner.
    Resize(ResizeEdge),
    /// Opens the window manager's menu for the window, at a point in it.
    Menu(Point<Pixels>),
}

impl WindowControlAction {
    pub fn name(self) -> &'static str {
        match self {
            Self::Minimize => "minimize",
            Self::Maximize => "maximize",
            Self::Restore => "restore",
            Self::Close => "close",
            Self::Move => "move",
            Self::Resize(_) => "resize",
            Self::Menu(_) => "menu",
        }
    }

    /// Logs an action that the system does itself: on Windows a caption
    /// button is a control area of the window, so Windows minimizes,
    /// maximizes, restores, or closes it once the click ends.
    pub fn leave_to_system(self) {
        let _group = tracing::info_span!("window-control", action = self.name()).entered();
        tracing::debug!("left to the system");
    }

    /// Asks the window to do it.
    pub fn perform(self, window: &mut Window) {
        let _group = tracing::info_span!("window-control", action = self.name()).entered();
        match self {
            Self::Minimize => {
                tracing::debug!("minimizing");
                window.minimize_window();
            }
            Self::Maximize => {
                tracing::debug!("maximizing");
                window.zoom_window();
            }
            Self::Restore => {
                tracing::debug!("restoring");
                window.zoom_window();
            }
            Self::Close => {
                tracing::debug!("closing");
                window.remove_window();
            }
            Self::Move => {
                tracing::debug!("move started");
                window.start_window_move();
            }
            Self::Resize(edge) => {
                tracing::debug!(edge = ?edge, "resize started");
                window.start_window_resize(edge);
            }
            Self::Menu(position) => {
                tracing::debug!(
                    x = f32::from(position.x),
                    y = f32::from(position.y),
                    "window menu opened"
                );
                window.show_window_menu(position);
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Minimize,
    Restore,
    Maximize,
    Close,
}

impl Kind {
    fn icon(self) -> IconName {
        match self {
            Kind::Minimize => IconName::GenericMinimize,
            Kind::Restore => IconName::GenericRestore,
            Kind::Maximize => IconName::GenericMaximize,
            Kind::Close => IconName::GenericClose,
        }
    }

    fn activate(self, window: &mut Window, cx: &mut App) {
        let action = self.action();
        if action == WindowControlAction::Close {
            let _group = tracing::info_span!("window-control", action = action.name()).entered();
            tracing::debug!("closing");
            window.dispatch_action(Box::new(CloseWindow), cx);
        } else {
            action.perform(window);
        }
    }

    /// The element ID of the Windows caption button.
    fn windows_id(self) -> &'static str {
        match self {
            Kind::Minimize => "minimize",
            Kind::Restore => "restore",
            Kind::Maximize => "maximize",
            Kind::Close => "close",
        }
    }

    /// The glyph of the Windows caption button, in Segoe Fluent Icons and
    /// Segoe MDL2 Assets alike.
    fn glyph(self) -> &'static str {
        match self {
            Kind::Minimize => "\u{e921}",
            Kind::Restore => "\u{e923}",
            Kind::Maximize => "\u{e922}",
            Kind::Close => "\u{e8bb}",
        }
    }

    /// The part of the window that Windows hit-tests the caption button as.
    fn control_area(self) -> WindowControlArea {
        match self {
            Kind::Minimize => WindowControlArea::Min,
            Kind::Restore | Kind::Maximize => WindowControlArea::Max,
            Kind::Close => WindowControlArea::Close,
        }
    }

    fn action(self) -> WindowControlAction {
        match self {
            Kind::Minimize => WindowControlAction::Minimize,
            Kind::Restore => WindowControlAction::Restore,
            Kind::Maximize => WindowControlAction::Maximize,
            Kind::Close => WindowControlAction::Close,
        }
    }
}

/// Minimize, maximize or restore, and close buttons, drawn as Zed draws them
/// on Linux. By default it follows the window it is in; `maximized`,
/// `supported`, and `hovered` set the state it draws instead, so that it can
/// be shown in any window.
#[derive(IntoElement)]
pub struct WindowButtons {
    id: ElementId,
    fixed_width: bool,
    caption_hit_areas: bool,
    buttons: ButtonSide,
    maximized: Option<bool>,
    supported: Option<WindowControls>,
    hovered: Option<WindowButton>,
}

impl WindowButtons {
    pub(crate) fn fixed_width(mut self, fixed_width: bool) -> Self {
        self.fixed_width = fixed_width;
        self
    }

    pub(crate) fn caption_hit_areas(mut self) -> Self {
        self.caption_hit_areas = true;
        self
    }

    pub fn new(id: impl Into<ElementId>, buttons: ButtonSide) -> Self {
        Self {
            id: id.into(),
            fixed_width: false,
            caption_hit_areas: false,
            buttons,
            maximized: None,
            supported: None,
            hovered: None,
        }
    }

    /// Draws restore in place of maximize when `true`.
    pub fn maximized(mut self, maximized: bool) -> Self {
        self.maximized = Some(maximized);
        self
    }

    /// The buttons the platform supports; the others are not drawn.
    pub fn supported(mut self, supported: WindowControls) -> Self {
        self.supported = Some(supported);
        self
    }

    /// Draws `button` as if the pointer were on it.
    pub fn hovered(mut self, button: WindowButton) -> Self {
        self.hovered = Some(button);
        self
    }
}

/// Gives a client-decorated Linux caption target the system menu on right press.
pub(crate) fn window_menu_area(area: Stateful<Div>, window: &Window) -> Stateful<Div> {
    area.when(
        Platform::CURRENT == Platform::Linux
            && !window.is_fullscreen()
            && !window.is_simple_fullscreen()
            && matches!(window.window_decorations(), Decorations::Client { .. })
            && window.window_controls().window_menu,
        |area| {
            area.on_mouse_down(MouseButton::Right, |event, window, _| {
                WindowControlAction::Menu(event.position).perform(window);
            })
        },
    )
}

impl RenderOnce for WindowButtons {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let maximized = self.maximized.unwrap_or_else(|| window.is_maximized());
        let supported = self.supported.unwrap_or_else(|| window.window_controls());
        let shown = shown_button_slots(&self.buttons, supported);
        let colors = cx.theme().colors();
        let palette = crate::forced_colors::active_palette(cx);
        let forced = palette.is_some();
        let highlight_text = palette
            .map(|p| gpui::Hsla::from(p.highlight_text))
            .unwrap_or(colors.text);
        let (icon, icon_hover, icon_disabled, background_hover) = (
            colors.icon,
            if forced {
                highlight_text
            } else {
                colors.icon_muted
            },
            colors.icon_disabled,
            colors.ghost_element_hover,
        );
        let elements: Vec<_> = shown
            .map(|(slot, button)| {
                let kind = match button {
                    WindowButton::Minimize => Kind::Minimize,
                    WindowButton::Maximize if maximized => Kind::Restore,
                    WindowButton::Maximize => Kind::Maximize,
                    WindowButton::Close => Kind::Close,
                };
                let enabled = match kind {
                    Kind::Minimize => window.is_minimizable(),
                    Kind::Restore | Kind::Maximize => window.is_resizable(),
                    Kind::Close => true,
                };
                let hovered = enabled && self.hovered == Some(button);
                let color = match (enabled, hovered) {
                    (false, _) => icon_disabled,
                    (true, true) => icon_hover,
                    (true, false) => icon,
                };
                let id = IconId::from(kind.icon());
                let bytes = id.bytes(cx);
                let svg = resolved_svg(id, bytes, window.rem_size(), color, None, |svg| {
                    svg.when(enabled, |svg| {
                        svg.group_hover("window-button", |svg| svg.text_color(icon_hover))
                    })
                });
                h_flex()
                    .id((button.id(), slot))
                    .role(Role::Button)
                    .aria_label(window_button_a11y_label(button, maximized, cx))
                    .group("window-button")
                    .justify_center()
                    .content_center()
                    .rounded_2xl()
                    .w(LINUX_BUTTON_SIZE)
                    .h(LINUX_BUTTON_SIZE)
                    .when(forced, |b| {
                        b.text_color(if !enabled {
                            icon_disabled
                        } else if hovered {
                            highlight_text
                        } else {
                            icon
                        })
                        .when(hovered, |b| b.border_1().border_color(highlight_text))
                        .when(enabled, |b| {
                            b.group_hover("window-button", |s| {
                                s.text_color(highlight_text)
                                    .border_1()
                                    .border_color(highlight_text)
                            })
                            .group_active("window-button", |s| {
                                s.text_color(highlight_text)
                                    .border_b_2()
                                    .border_color(highlight_text)
                            })
                        })
                    })
                    .when(hovered, |this| this.bg(background_hover))
                    .when(enabled, |this| {
                        this.cursor_pointer()
                            .hover(|this| this.bg(background_hover))
                            .active(|this| this.bg(background_hover))
                    })
                    .when(self.caption_hit_areas, |button| {
                        window_menu_area(
                            button
                                .occlude()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                }),
                            window,
                        )
                    })
                    .child(svg)
                    .on_mouse_move(|_, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        if enabled {
                            kind.activate(window, cx);
                        }
                    })
            })
            .collect();

        tracing::trace!(
            buttons = elements.len(),
            maximized,
            "rendering window buttons"
        );
        h_flex()
            .id(self.id)
            .when(self.fixed_width, |buttons| buttons.flex_shrink_0())
            .when(!elements.is_empty(), |this| {
                this.gap(LINUX_BUTTON_SPACING)
                    .px(LINUX_BUTTON_SPACING)
                    .when(!self.caption_hit_areas, |cluster| {
                        cluster.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    })
                    .children(elements)
            })
    }
}

/// The Windows caption buttons, in order: minimize, maximize or restore, and
/// close.
fn windows_buttons(maximized: bool) -> [Kind; 3] {
    [
        Kind::Minimize,
        if maximized {
            Kind::Restore
        } else {
            Kind::Maximize
        },
        Kind::Close,
    ]
}

/// The height of Zed's title bar on Windows, which the caption buttons fill.
const WINDOWS_CAPTION_HEIGHT: Pixels = px(32.); // ui-rules: platform geometry for the Windows caption
const WINDOWS_BUTTON_WIDTH_PX: f32 = 36.;
const WINDOWS_BUTTON_WIDTH: Pixels = px(WINDOWS_BUTTON_WIDTH_PX); // ui-rules: native Windows caption button geometry
pub(crate) const WINDOWS_BUTTONS_WIDTH: Pixels = px(3. * WINDOWS_BUTTON_WIDTH_PX); // ui-rules: native Windows caption geometry

const FLUENT_ICONS: &str = "Segoe Fluent Icons";
#[cfg(any(target_os = "windows", test))]
const MDL2_ASSETS: &str = "Segoe MDL2 Assets";

/// The font of the caption glyphs for a Windows build: Segoe Fluent Icons
/// from Windows 11's build 22000, and Segoe MDL2 Assets before it, or when the
/// build is unknown.
#[cfg(any(target_os = "windows", test))]
fn caption_font_for(build: Option<u32>) -> &'static str {
    match build {
        Some(build) if build >= 22000 => FLUENT_ICONS,
        _ => MDL2_ASSETS,
    }
}

/// The font of the caption glyphs. Elsewhere than on Windows, where only the
/// gallery draws them, Segoe Fluent Icons, which may not be installed.
#[cfg(not(target_os = "windows"))]
fn caption_font() -> &'static str {
    FLUENT_ICONS
}

/// The font of the caption glyphs for the Windows YARD runs on, asked of
/// Windows once.
#[cfg(target_os = "windows")]
fn caption_font() -> &'static str {
    static FONT: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    FONT.get_or_init(|| {
        use windows::Wdk::System::SystemServices::RtlGetVersion;
        use windows::Win32::System::SystemInformation::OSVERSIONINFOW;

        // SAFETY: a zeroed `OSVERSIONINFOW` is valid; `RtlGetVersion` reads
        // its size and fills the rest.
        let mut version: OSVERSIONINFOW = unsafe { std::mem::zeroed() };
        version.dwOSVersionInfoSize = std::mem::size_of::<OSVERSIONINFOW>() as u32;
        let status = unsafe { RtlGetVersion(&mut version) };
        let build = if status.is_ok() {
            Some(version.dwBuildNumber)
        } else {
            tracing::debug!(
                status = status.0,
                "the Windows version is unknown, so the caption buttons fall back"
            );
            None
        };
        let font = caption_font_for(build);
        tracing::debug!(?build, font, "caption font chosen");
        font
    })
}

/// The control area of a caption button: none for a preview, which only
/// shows the button.
fn caption_control_area(kind: Kind, preview: bool) -> Option<WindowControlArea> {
    (!preview).then(|| kind.control_area())
}

/// Whether a click on a caption button is one that Windows acts on: a release
/// of the left button. Windows ignores the right button there, though GPUI
/// may end a left press with it.
fn windows_acts_on(event: &ClickEvent) -> bool {
    matches!(event, ClickEvent::Mouse(click) if click.up.button == MouseButton::Left)
}

/// Minimize, maximize or restore, and close, drawn as Zed draws them on
/// Windows. Each button is a control area of the window, so Windows does what
/// it asks, and shows Snap layouts on maximize; the button only logs the
/// click. By default it follows the window it is in; `maximized` and
/// `hovered` set the state it draws instead, and `preview` makes it inert, so
/// that it can be shown in any window.
#[derive(IntoElement)]
pub struct WindowsWindowButtons {
    id: ElementId,
    height: Pixels,
    fixed_width: bool,
    maximized: Option<bool>,
    hovered: Option<WindowButton>,
    preview: bool,
}

impl WindowsWindowButtons {
    pub(crate) fn fixed_width(mut self, fixed_width: bool) -> Self {
        self.fixed_width = fixed_width;
        self
    }

    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            height: WINDOWS_CAPTION_HEIGHT,
            fixed_width: false,
            maximized: None,
            hovered: None,
            preview: false,
        }
    }

    /// Sets the caption buttons' height, matching the title bar around them.
    pub fn height(mut self, height: Pixels) -> Self {
        self.height = height;
        self
    }

    /// Only shows the buttons, as a gallery does: they are no control area of
    /// the window, and a click logs nothing. They still draw the hover.
    pub fn preview(mut self) -> Self {
        self.preview = true;
        self
    }

    /// Draws restore in place of maximize when `true`.
    pub fn maximized(mut self, maximized: bool) -> Self {
        self.maximized = Some(maximized);
        self
    }

    /// Draws `button` as if the pointer were on it.
    pub fn hovered(mut self, button: WindowButton) -> Self {
        self.hovered = Some(button);
        self
    }
}

impl RenderOnce for WindowsWindowButtons {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let maximized = self.maximized.unwrap_or_else(|| window.is_maximized());
        let preview = self.preview;
        tracing::trace!(maximized, preview, "rendering windows caption buttons");
        let colors = cx.theme().colors();
        let palette = crate::forced_colors::active_palette(cx);
        let forced = palette.is_some();
        let highlight_text = palette
            .map(|p| gpui::Hsla::from(p.highlight_text))
            .unwrap_or(colors.text);
        let (button_hover, button_active, text, text_disabled) = (
            colors.ghost_element_hover,
            colors.ghost_element_active,
            colors.text,
            colors.text_disabled,
        );
        // ui-rules: native Windows close button red, as Zed draws it
        let close_hover: gpui::Hsla = gpui::Rgba {
            r: 232.0 / 255.0,
            g: 17.0 / 255.0,
            b: 32.0 / 255.0,
            a: 1.0,
        }
        .into();
        // ui-rules: white glyph on the native Windows close button red
        let close_fg = gpui::white();
        let buttons = windows_buttons(maximized)
            .into_iter()
            .enumerate()
            .map(|(slot, kind)| {
                let enabled = match kind {
                    Kind::Minimize => window.is_minimizable(),
                    Kind::Restore | Kind::Maximize => window.is_resizable(),
                    Kind::Close => true,
                };
                let (hover_bg, hover_fg, active_bg, active_fg) = if forced {
                    (button_hover, highlight_text, button_active, highlight_text)
                } else {
                    match kind {
                        Kind::Close => (
                            close_hover,
                            close_fg,
                            close_hover.opacity(0.8),
                            close_fg.opacity(0.8),
                        ),
                        _ => (button_hover, text, button_active, text),
                    }
                };
                let button = match kind {
                    Kind::Minimize => WindowButton::Minimize,
                    Kind::Restore | Kind::Maximize => WindowButton::Maximize,
                    Kind::Close => WindowButton::Close,
                };
                let hovered = enabled && self.hovered == Some(button);
                let id = IconId::from(kind.icon());
                let shape = replacement(cx, &id).map(|bytes| {
                    let color = match (enabled, hovered) {
                        (false, _) => text_disabled,
                        (true, true) => hover_fg,
                        (true, false) => window.text_style().color,
                    };
                    resolved_svg(
                        id,
                        bytes,
                        IconSize::Indicator.rems().to_pixels(window.rem_size()),
                        color,
                        None,
                        |svg| {
                            svg.id("caption-icon").when(enabled, |svg| {
                                svg.group_hover("caption-button", |style| {
                                    style.text_color(hover_fg)
                                })
                                .group_active("caption-button", |style| style.text_color(active_fg))
                            })
                        },
                    )
                });
                let custom_shape = shape.is_some();
                h_flex()
                    .id((kind.windows_id(), slot))
                    .when(custom_shape || forced, |style| {
                        style.group("caption-button")
                    })
                    .role(Role::Button)
                    .aria_label(window_button_a11y_label(button, maximized, cx))
                    .justify_center()
                    .content_center()
                    .occlude()
                    .w(WINDOWS_BUTTON_WIDTH)
                    .h_full()
                    // ui-rules: platform geometry for the native Windows caption glyph
                    .text_size(px(10.0))
                    .when(forced, |b| {
                        b.text_color(text)
                            .when(hovered, |b| b.border_1().border_color(highlight_text))
                            .when(enabled, |b| {
                                b.group_hover("caption-button", |s| {
                                    s.border_1().border_color(highlight_text)
                                })
                                .group_active("caption-button", |s| {
                                    s.border_b_2().border_color(highlight_text)
                                })
                            })
                    })
                    .when(!enabled, |style| style.text_color(text_disabled))
                    .when(hovered, |style| style.bg(hover_bg).text_color(hover_fg))
                    .when(enabled, |style| {
                        style
                            .hover(|style| style.bg(hover_bg).text_color(hover_fg))
                            .active(|style| style.bg(active_bg).text_color(active_fg))
                    })
                    .when(enabled && !preview, |style| {
                        // Windows still sends the press and the release here,
                        // and acts after them unless an element stops them, so
                        // this only logs.
                        style
                            .on_click(move |event, _, _| {
                                if windows_acts_on(event) {
                                    kind.action().leave_to_system();
                                }
                            })
                            // AccessKit actions bypass the native caption hit test.
                            .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
                                kind.activate(window, cx);
                            })
                    })
                    .when_some(caption_control_area(kind, preview), |style, area| {
                        style.window_control_area(area)
                    })
                    .children(shape)
                    .when(!custom_shape, |style| style.child(kind.glyph()))
            });

        div()
            .id(self.id)
            .when(self.fixed_width, |buttons| buttons.flex_shrink_0())
            .font_family(caption_font())
            .flex()
            .flex_row()
            .justify_center()
            .content_stretch()
            .h(self.height)
            .children(buttons)
    }
}

#[cfg(test)]
mod tests;
