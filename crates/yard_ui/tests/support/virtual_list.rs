#![cfg(feature = "dev")]
#![allow(dead_code)]

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, Entity, GlobalElementId, InspectorElementId,
    InteractiveElement, IntoElement, LayoutId, Modifiers, MouseButton, ParentElement, Pixels,
    Point, ScrollDelta, ScrollEvent, Styled, TestAppContext, TouchPhase, VisualTestContext, Window,
    div, point, px, size,
};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};
use yard_ui::{VirtualList, v_flex};

/// Opens a headless window of `width` x `height` logical pixels hosting `content`.
/// Note: GPUI's `App::open_window` draws the initial frame synchronously.
pub fn open(
    app: &mut TestAppContext,
    width: f32,
    height: f32,
    content: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
) -> VisualTestContext {
    struct Page<F>(F);

    impl<F: Fn(&mut Window, &mut App) -> AnyElement + 'static> gpui::Render for Page<F> {
        fn render(
            &mut self,
            window: &mut Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            (self.0)(window, cx)
        }
    }

    let window = app.open_window(size(px(width), px(height)), |_, _| Page(content));
    VisualTestContext::from_window(window.into(), app)
}

/// Opens a bounded container (`LIST`) of `width` x `height` hosting `list`.
pub fn open_list(
    app: &mut TestAppContext,
    list: Entity<VirtualList>,
    width: f32,
    height: f32,
) -> VisualTestContext {
    open(app, width + 40., height + 40., move |_, _| {
        v_flex()
            .size_full()
            .items_start()
            .child(
                div()
                    .debug_selector(|| "LIST".into())
                    .w(px(width))
                    .h(px(height))
                    .child(list.clone()),
            )
            .into_any_element()
    })
}

/// Draws exactly one frame without running extra deferred work.
pub fn draw_once(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

/// Draws a frame and drains any deferred tasks (e.g. deferred follow-state events).
pub fn draw(visual: &mut VisualTestContext) {
    draw_once(visual);
    visual.run_until_parked();
}

pub fn bounds(visual: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing debug bounds for {selector:?}"))
}

pub fn assert_near(actual: Pixels, expected: Pixels, tolerance: f32, message: &str) {
    assert!(
        (f32::from(actual) - f32::from(expected)).abs() <= tolerance,
        "{message}: actual {actual:?} vs expected {expected:?} (tol {tolerance})"
    );
}

pub fn wheel(visual: &mut VisualTestContext, position: Point<Pixels>, dx: f32, dy: f32) {
    visual.simulate_event(ScrollEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
        touch_phase: TouchPhase::Moved,
        ..Default::default()
    });
    draw(visual);
}

/// Painted quad bounds converted from device pixels back to logical pixels.
pub fn painted_bounds(visual: &mut VisualTestContext) -> Vec<Bounds<Pixels>> {
    let (quads, scale_factor) =
        visual.update(|window, _| (window.painted_quads(), window.scale_factor()));
    quads
        .iter()
        .map(|quad| quad.bounds.map(|edge| px(edge.as_f32() / scale_factor)))
        .collect()
}

/// Narrow vertical scrollbar thumb quads inside `area`'s right-edge track strip.
pub fn thumbs_at_right_edge(
    area: Bounds<Pixels>,
    painted: &[Bounds<Pixels>],
) -> Vec<Bounds<Pixels>> {
    painted
        .iter()
        .copied()
        .filter(|bounds| {
            bounds.size.width <= px(14.)
                && bounds.size.height >= px(10.)
                && bounds.origin.x >= area.right() - px(15.)
                && bounds.origin.x + bounds.size.width <= area.right() + px(0.5)
                && bounds.origin.y >= area.top() - px(0.5)
                && bounds.origin.y + bounds.size.height <= area.bottom() + px(0.5)
        })
        .collect()
}

/// Temporary `settings.json` directory initialized once for tests that change UI scale.
pub struct ScaleSettings {
    dir: std::path::PathBuf,
}

impl Drop for ScaleSettings {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Initializes `yard_settings` and `yard_ui` theme settings once for an `App` so
/// subsequent calls to [`set_scale`] update density and UI font size through
/// `yard_settings::write_value`.
pub fn init_scale_settings(cx: &mut App) -> ScaleSettings {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "yard-virtual-list-scale-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed),
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("settings.json");
    let initial = serde_json::json!({
        "theme": { "ui_density": "default", "ui_font_size": 16., "mode": "dark" }
    });
    std::fs::write(&path, format!("{initial}\n")).unwrap();
    yard_settings::init(cx);
    yard_settings::load(cx, path);
    yard_ui::init(cx);
    yard_ui::apply_theme_setting(cx);
    yard_ui::describe_theme_settings(cx);
    ScaleSettings { dir }
}

/// Updates UI density and UI font size through `yard_settings::write_value` and
/// `window.set_rem_size` on an `App` initialized with [`init_scale_settings`].
pub fn set_scale(visual: &mut VisualTestContext, density: &str, font: f32) {
    visual.update(|_, cx| {
        let density_outcome =
            yard_settings::write_value(cx, "theme", "ui_density", serde_json::json!(density));
        assert!(
            !matches!(density_outcome, yard_settings::WriteOutcome::Refused(_)),
            "writing theme.ui_density={density:?} failed: {density_outcome:?}"
        );
        let font_outcome =
            yard_settings::write_value(cx, "theme", "ui_font_size", serde_json::json!(font));
        assert!(
            !matches!(font_outcome, yard_settings::WriteOutcome::Refused(_)),
            "writing theme.ui_font_size={font} failed: {font_outcome:?}"
        );
    });
    visual.run_until_parked();
    visual.update(|window, cx| {
        assert_eq!(yard_ui::ui_font_size(cx), px(font));
        window.set_rem_size(px(font));
    });
}

/// Deterministic mixed row heights: one-line (24px), several-line (72px), and tall (180px).
pub fn mixed_height(index: usize) -> f32 {
    if index.is_multiple_of(5) {
        180.
    } else if index.is_multiple_of(3) {
        72.
    } else {
        24.
    }
}

/// Recorded `(row_index, global_element_id_path)` entries captured by [`IdProbe`].
pub type ProbedPaths = Rc<RefCell<Vec<(usize, Vec<ElementId>)>>>;

/// Child element that records its `GlobalElementId` path during `prepaint`,
/// letting tests verify that `VirtualList` attaches the `ElementId` returned by `item_id`.
pub struct IdProbe {
    index: usize,
    recorded: ProbedPaths,
    child: AnyElement,
}

impl IdProbe {
    pub fn new(index: usize, recorded: ProbedPaths, child: impl IntoElement) -> Self {
        Self {
            index,
            recorded,
            child: child.into_any_element(),
        }
    }
}

impl IntoElement for IdProbe {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for IdProbe {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some("virtual-list-id-probe".into())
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
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(global_id) = global_id {
            self.recorded
                .borrow_mut()
                .push((self.index, global_id.to_vec()));
        }
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

/// Child element that stores a `u64` token in GPUI's per-element state keyed by
/// its `GlobalElementId`, proving whether a row keeps its GPUI element identity
/// across index shifts (e.g. `splice(0..0, k)`).
pub struct StateProbe {
    initial_token: u64,
    observed: Rc<RefCell<Vec<(usize, u64)>>>,
    index: usize,
    child: AnyElement,
}

impl StateProbe {
    pub fn new(
        index: usize,
        initial_token: u64,
        observed: Rc<RefCell<Vec<(usize, u64)>>>,
        child: impl IntoElement,
    ) -> Self {
        Self {
            initial_token,
            observed,
            index,
            child: child.into_any_element(),
        }
    }
}

impl IntoElement for StateProbe {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for StateProbe {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some("virtual-list-state-probe".into())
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
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(global_id) = global_id {
            let initial = self.initial_token;
            let token = window.with_element_state(global_id, |state: Option<u64>, _| {
                let token = state.unwrap_or(initial);
                (token, token)
            });
            self.observed.borrow_mut().push((self.index, token));
        }
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

/// Drags the vertical scrollbar thumb from `start` to `end`, drawing between steps
/// so GPUI's scrollbar enters drag-capture mode reliably.
pub fn drag_thumb(visual: &mut VisualTestContext, start: Point<Pixels>, end: Point<Pixels>) {
    visual.simulate_mouse_move(start, None, Modifiers::default());
    visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    draw(visual);
    visual.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
    draw(visual);
    visual.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    draw(visual);
}

/// Recorded `(row_index, prepainted_bounds)` entries captured by [`BoundsProbe`].
pub type RecordedBounds = Rc<RefCell<Vec<(usize, Bounds<Pixels>)>>>;

/// Child element that records its laid-out bounds during `prepaint`.
pub struct BoundsProbe {
    index: usize,
    recorded: RecordedBounds,
    child: AnyElement,
}

impl BoundsProbe {
    pub fn new(index: usize, recorded: RecordedBounds, child: impl IntoElement) -> Self {
        Self {
            index,
            recorded,
            child: child.into_any_element(),
        }
    }
}

impl IntoElement for BoundsProbe {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for BoundsProbe {
    type RequestLayoutState = ();
    type PrepaintState = ();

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
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.recorded.borrow_mut().push((self.index, bounds));
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}
