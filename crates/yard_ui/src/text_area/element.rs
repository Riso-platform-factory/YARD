//! The text area's painted element: the wrapped text, the selection, and the
//! caret, clipped to the viewport. Only logical lines with a visible row are
//! painted.

use super::{
    CARET_WIDTH, TextArea,
    layout::{Layout, LayoutKey},
};
use crate::Space;
use gpui::{
    App, Bounds, ContentMask, CursorStyle, Element, ElementId, ElementInputHandler, Entity,
    GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId, IntoElement, LayoutId,
    MouseMoveEvent, PaintQuad, Pixels, Point, Size, Style, TextAlign, Window, point, relative,
};
use std::{ops::Range, rc::Rc};
use theme::ActiveTheme;

pub(super) struct TextAreaElement {
    pub(super) area: Entity<TextArea>,
    pub(super) padding: Size<Pixels>,
}

/// What a frame paints, worked out in prepaint.
pub(super) struct Frame {
    pub(super) layout: Option<Rc<Layout>>,
    /// The top-left of the first row in window coordinates, with the scroll
    /// applied.
    pub(super) origin: Point<Pixels>,
    /// The on-screen viewport without its padding: everything is clipped to it.
    pub(super) clip: Bounds<Pixels>,
    pub(super) visible_rows: Range<usize>,
    pub(super) selection: Vec<PaintQuad>,
    pub(super) caret: Option<PaintQuad>,
    /// Where the pointer shows the text cursor.
    pub(super) hitbox: Option<Hitbox>,
}

impl IntoElement for TextAreaElement {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for TextAreaElement {
    type RequestLayoutState = ();
    type PrepaintState = Frame;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        if self.area.read(cx).auto_height.is_some() {
            let area = self.area.clone();
            let padding = self.padding;
            let text_style = window.text_style();
            let font = text_style.font();
            let font_size = text_style.font_size.to_pixels(window.rem_size());
            let line_height = window.line_height();
            let id = window.request_measured_layout(style, move |known, available, window, cx| {
                let width = known
                    .width
                    .or(match available.width {
                        gpui::AvailableSpace::Definite(width) => Some(width),
                        _ => None,
                    })
                    .unwrap_or_default();
                area.update(cx, |area, cx| {
                    let (min, max) = area.auto_height.unwrap();
                    // Intrinsic probes must not replace the definite-width layout.
                    if !matches!(available.width, gpui::AvailableSpace::Definite(_)) {
                        return gpui::size(
                            width,
                            known
                                .height
                                .unwrap_or(line_height * min as f32 + padding.height * 2.),
                        );
                    }
                    let colors = cx.theme().colors();
                    // Snapping the outer width down is conservative for either
                    // snapped origin, with at most one device pixel of slack.
                    let scale = window.scale_factor();
                    let outer_width = (width * scale).floor() / scale;
                    let minimum_width = Space::S2.px(window, cx);
                    let wrap_width =
                        (outer_width - padding.width * 2. - CARET_WIDTH).max(minimum_width);
                    area.measured_wrap_width = Some(wrap_width);
                    let key = LayoutKey {
                        revision: area.revision,
                        width: wrap_width,
                        font: font.clone(),
                        font_size,
                        line_height,
                        color: if area.disabled {
                            colors.text_disabled
                        } else {
                            colors.editor_foreground
                        },
                        marked: area.editing.marked(),
                    };
                    // Taffy can probe with a definite zero width while sizing
                    // content. Measure it faithfully without replacing the
                    // final-width cache on every unchanged frame.
                    let narrow = wrap_width == minimum_width;
                    if narrow {
                        std::mem::swap(&mut area.layout, &mut area.narrow_layout);
                    }
                    let layout = area.cached_layout(key, window);
                    if narrow {
                        std::mem::swap(&mut area.layout, &mut area.narrow_layout);
                    }
                    let rows = layout
                        .map_or(min, |layout| layout.row_count())
                        .max(min)
                        .min(max.unwrap_or(usize::MAX));
                    gpui::size(
                        width,
                        known
                            .height
                            .unwrap_or(line_height * rows as f32 + padding.height * 2.),
                    )
                })
            });
            (id, ())
        } else {
            style.size.height = relative(1.).into();
            (window.request_layout(style, [], cx), ())
        }
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Frame {
        // The text style is only known while this element is laid out.
        let text_style = window.text_style();
        let font = text_style.font();
        let font_size = text_style.font_size.to_pixels(window.rem_size());
        let line_height = window.line_height();
        let clip = window.content_mask().bounds;
        let mut frame = self.area.update(cx, |area, cx| {
            area.prepare_frame(
                bounds,
                clip,
                (font, font_size, line_height),
                self.padding,
                window,
                cx,
            )
        });
        self.area.update(cx, |area, cx| {
            let clip = frame.clip.intersect(&clip);
            let was_visible = area.completion.visible.get();
            area.completion.visible.set(false);
            area.completion.anchor.set(None);
            if let Some(start) = area.completion.start()
                && let Some(layout) = &frame.layout
            {
                let row = layout.row_of(start, super::Affinity::Downstream);
                let anchor = area.caret_bounds(layout, row, start);
                area.completion.anchor.set(Some(anchor));
                area.completion.visible.set(
                    clip.size.width > Pixels::ZERO
                        && clip.size.height > Pixels::ZERO
                        && anchor.intersects(&clip)
                        && crate::text_input::completion_room(anchor, window, cx),
                );
            }
            if was_visible != area.completion.visible.get() {
                let view = cx.weak_entity();
                window.on_next_frame(move |_, cx| {
                    let _ = view.update(cx, |_, cx| cx.notify());
                });
            }
        });
        if !self.area.read(cx).disabled {
            frame.hitbox = Some(window.insert_hitbox(bounds, HitboxBehavior::Normal));
        }
        frame
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        frame: &mut Frame,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(hitbox) = &frame.hitbox {
            let area = self.area.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase == gpui::DispatchPhase::Bubble {
                    area.update(cx, |area, cx| area.drag(event, window, cx));
                }
            });
            let focus = self.area.read(cx).focus.clone();
            window.handle_input(
                &focus,
                ElementInputHandler::new(bounds, self.area.clone()),
                cx,
            );
            window.set_cursor_style(CursorStyle::IBeam, hitbox);
        }
        let Some(layout) = frame.layout.clone() else {
            return;
        };
        let line_height = layout.line_height();
        // GPUI paints a whole logical line and skips glyphs outside the clip;
        // at this pin `WrappedLine` has no way to paint only some of its rows.
        let clip = frame.clip;
        window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
            for quad in frame.selection.drain(..) {
                window.paint_quad(quad);
            }
            for (line, first_row) in layout.lines_in(frame.visible_rows.clone()) {
                let origin = point(
                    frame.origin.x,
                    frame.origin.y + line_height * first_row as f32,
                );
                if let Err(error) =
                    line.paint(origin, line_height, TextAlign::Left, None, window, cx)
                {
                    // The backend's error may carry the text: it is not logged.
                    let _ = error;
                    self.area.read(cx).failed.report("paint");
                }
            }
            self.area.read(cx).spelling.paint(window, cx, |range| {
                layout.spelling_fragments(frame.origin, range, frame.visible_rows.clone())
            });
            if let Some(caret) = frame.caret.take() {
                window.paint_quad(caret);
            }
        });
    }
}
