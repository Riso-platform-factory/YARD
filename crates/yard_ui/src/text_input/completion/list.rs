//! Deferred suggestion rows, in window coordinates above their editor.
use super::*;

pub(crate) fn popup<H: Host>(host: &H, window: &Window, cx: &Context<H>) -> Option<AnyElement> {
    let state = host.completion_state();
    if !state.open() {
        return None;
    }
    let row_height = crate::menu::MenuRows::new(window, cx).entry;
    let mut rows = crate::v_flex()
        .id("completion-scroll")
        .w_full()
        .h_full()
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(&state.scroll);
    let margin = crate::Space::S8.px(window, cx);
    let font_size = crate::LabelSize::Default
        .rems()
        .to_pixels(window.rem_size());
    let measure = |text: SharedString| {
        let mut run = window.text_style().to_run(text.len());
        run.font = crate::ui_font(cx);
        window
            .text_system()
            .shape_line(text, font_size, &[run], None)
            .width()
    };
    let font = crate::ui_font(cx);
    let rem = window.rem_size();
    let has_icons = state.items.iter().any(|item| item.icon.is_some());
    let cached = state
        .width_cache
        .borrow()
        .as_ref()
        .filter(|(r, f, cached_font, _)| {
            *r == rem && *f == crate::theming::ui_density(cx) && *cached_font == font
        })
        .map(|v| v.3);
    let width = cached.unwrap_or_else(|| {
        let width = state
            .items
            .iter()
            .map(|item| {
                measure(item.label.clone())
                    + item
                        .detail
                        .as_ref()
                        .map_or(Pixels::ZERO, |detail| measure(detail.clone()) + margin)
                    + margin * 4.
                    + if has_icons {
                        crate::IconSize::Small.rems().to_pixels(window.rem_size()) + margin
                    } else {
                        Pixels::ZERO
                    }
            })
            .max()
            .unwrap_or_default();
        *state.width_cache.borrow_mut() =
            Some((rem, crate::theming::ui_density(cx), font.clone(), width));
        width
    });
    for (index, item) in state.items.iter().enumerate() {
        let view = cx.weak_entity();
        let row = crate::ListItem::new(("completion", index))
            .inset(false)
            .rounded()
            .height(relative(1.))
            .toggle_state(index == state.selected)
            .when(has_icons && item.icon.is_none(), |row| {
                row.start_slot(
                    div()
                        .w(crate::IconSize::Small.rems())
                        .h(crate::IconSize::Small.rems()),
                )
            })
            .when_some(item.icon.clone(), |row, icon| {
                row.start_slot(crate::Icon::new(icon).size(crate::IconSize::Small))
            })
            .child(crate::Label::new(item.label.clone()).truncate())
            .when_some(item.detail.clone(), |row, detail| {
                row.end_slot(
                    crate::Label::new(detail)
                        .color(crate::TextColor::Muted)
                        .truncate(),
                )
            });
        rows = rows.child(
            div()
                .id(("completion-row", index))
                .relative()
                .debug_selector(move || format!("yard-completion-item-{index}"))
                .h(row_height)
                .flex_none()
                .px(crate::Space::S4.rems(cx))
                .py(crate::Space::S2.rems(cx) * 0.5)
                .flex()
                .items_center()
                .cursor_pointer()
                .when(index == state.selected, |row| {
                    row.child(
                        div()
                            .absolute()
                            .inset_0()
                            .debug_selector(|| "yard-completion-item-selected".into()),
                    )
                })
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    // Fails only when the view or window has gone.
                    view.update(cx, |this, cx| State::accept(this, Some(index), window, cx))
                        .ok();
                })
                .child(row),
        );
    }
    let width = width
        .max(crate::menu::surface_min_width(window, cx))
        .min(rems(30.).to_pixels(window.rem_size()))
        .min((window.viewport_size().width - margin * 2.).max(Pixels::ZERO));
    let surface = div()
        .id("completion-root")
        .relative()
        .child(crate::raised_frame(div(), cx).absolute().inset_0())
        .child(
            div()
                .id("completion-list")
                .debug_selector(|| "yard-completion-list".into())
                .occlude()
                .font(crate::ui_font(cx))
                .w_full()
                .h_full()
                .overflow_hidden()
                .on_any_mouse_down(|_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .child(rows),
        )
        .w(width);
    Some(
        deferred(Popup {
            child: surface.into_any_element(),
            anchor: state.anchor.clone(),
            visible: state.visible.clone(),
            surface_bounds: state.surface_bounds.clone(),
            refresh: {
                let view = cx.weak_entity();
                Rc::new(move |cx| {
                    // Fails only when the view or window has gone.
                    view.update(cx, |_, cx| cx.notify()).ok();
                })
            },
            margin,
            width,
            row_height,
            count: state.items.len(),
        })
        .with_priority(5)
        .into_any_element(),
    )
}

struct Popup {
    refresh: Rc<dyn Fn(&mut App)>,
    width: Pixels,
    row_height: Pixels,
    count: usize,
    margin: Pixels,
    surface_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    child: AnyElement,
    anchor: Rc<Cell<Option<Bounds<Pixels>>>>,
    visible: Rc<Cell<bool>>,
}
impl Element for Popup {
    type RequestLayoutState = LayoutId;
    type PrepaintState = bool;
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, LayoutId) {
        let id = window.request_layout(
            Style {
                position: Position::Absolute,
                ..Default::default()
            },
            [],
            cx,
        );
        (id, id)
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _layout: &mut LayoutId,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let had_surface = self.surface_bounds.get().is_some();
        let Some(anchor) = self.anchor.get().filter(|_| self.visible.get()) else {
            self.surface_bounds.set(None);
            if had_surface {
                let refresh = self.refresh.clone();
                window.on_next_frame(move |_, cx| refresh(cx));
            }
            return false;
        };

        let viewport = window.viewport_size();
        let below = (viewport.height - anchor.bottom() - self.margin).max(Pixels::ZERO);
        let above = (anchor.top() - self.margin).max(Pixels::ZERO);
        let desired = self.row_height * self.count.min(8) as f32;
        let use_above = below < desired && above > below;
        let room = if use_above { above } else { below };
        let height = desired.min(room);
        if height < self.row_height || self.width <= Pixels::ZERO {
            self.surface_bounds.set(None);
            if had_surface {
                let refresh = self.refresh.clone();
                window.on_next_frame(move |_, cx| refresh(cx));
            }
            return false;
        }
        if let Some(root) = self.child.downcast_mut::<Stateful<Div>>() {
            root.style().size.height = Some(height.into());
        }
        let bounds = self.child.layout_as_root(
            size(
                AvailableSpace::Definite(self.width),
                AvailableSpace::Definite(height),
            ),
            window,
            cx,
        );
        let x = anchor
            .left()
            .min((viewport.width - bounds.width - self.margin).max(Pixels::ZERO))
            .max(Pixels::ZERO);
        let y = if use_above {
            anchor.top() - bounds.height
        } else {
            anchor.bottom()
        };
        self.surface_bounds
            .set(Some(Bounds::new(point(x, y), bounds)));
        if !had_surface {
            let refresh = self.refresh.clone();
            window.on_next_frame(move |_, cx| refresh(cx));
        }
        register_surface(self.surface_bounds.clone(), window, cx);
        window.with_content_mask(
            Some(ContentMask {
                bounds: Bounds::new(Point::default(), viewport),
            }),
            |window| {
                self.child.prepaint_at(point(x, y), window, cx);
            },
        );
        true
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut LayoutId,
        visible: &mut bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        if *visible {
            self.child.paint(window, cx);
        }
    }
}

type SurfaceBounds = std::rc::Weak<Cell<Option<Bounds<Pixels>>>>;
#[derive(Default)]
struct Surfaces(std::collections::HashMap<WindowId, Vec<SurfaceBounds>>);
impl Global for Surfaces {}
fn register_surface(surface: Rc<Cell<Option<Bounds<Pixels>>>>, window: &Window, cx: &mut App) {
    if !cx.has_global::<Surfaces>() {
        cx.set_global(Surfaces::default());
        cx.on_window_closed(|cx, id| {
            cx.global_mut::<Surfaces>().0.remove(&id);
        })
        .detach();
    }
    let surfaces = cx
        .default_global::<Surfaces>()
        .0
        .entry(window.window_handle().window_id())
        .or_default();
    surfaces.retain(|s| s.strong_count() > 0);
    if !surfaces.iter().any(|s| s.ptr_eq(&Rc::downgrade(&surface))) {
        surfaces.push(Rc::downgrade(&surface));
    }
}
pub(crate) fn contains_point(position: Point<Pixels>, window: &Window, cx: &App) -> bool {
    cx.try_global::<Surfaces>()
        .and_then(|s| s.0.get(&window.window_handle().window_id()))
        .is_some_and(|surfaces| {
            surfaces
                .iter()
                .filter_map(|s| s.upgrade())
                .any(|s| s.get().is_some_and(|bounds| bounds.contains(&position)))
        })
}
