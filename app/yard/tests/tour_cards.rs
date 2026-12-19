#![cfg(feature = "dev")]

mod tour_cards_support;

use gpui::{
    AnyWindowHandle, App, Background, Bounds, Element, FocusHandle, Hsla, IntoElement, Menu,
    Modifiers, Pixels, RenderOnce, TestAppContext, VisualTestContext,
    accesskit::{Node, Role},
    px,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tour_cards_support::window_bars_support::{BODY, TextRecorder, bounds, draw, resize};
use yard_product::Product;
use yard_test::{TestApp, press_key};
use yard_ui::{
    A11yPreferences, HeadlineSize, SectionHeader, TextColor, set_system_a11y_preferences_for_test,
};

const ALL_TOUR_ENV_VARS: [&str; 3] = [
    "CONTEXT_MENU_TOUR",
    "APP_MENU_BAR_TOUR",
    "FORM_CONTROLS_TOUR",
];

// Serializes env-var mutation and tracing capture across every test in this binary
// so no thread hits yard_ui tracing callsites without the active subscriber.
static TEST_LOCK: Mutex<()> = Mutex::new(());

struct EnvGuard;

impl EnvGuard {
    fn set(enabled: Option<&str>) -> Self {
        for var in ALL_TOUR_ENV_VARS {
            // SAFETY: every test in this binary holds TEST_LOCK while mutating tour env vars.
            unsafe { std::env::remove_var(var) };
        }
        if let Some(var) = enabled {
            // SAFETY: every test in this binary holds TEST_LOCK while mutating tour env vars.
            unsafe { std::env::set_var(var, "1") };
        }
        Self
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        for var in ALL_TOUR_ENV_VARS {
            // SAFETY: every test in this binary holds TEST_LOCK while mutating tour env vars.
            unsafe { std::env::remove_var(var) };
        }
    }
}

#[derive(Clone, Copy)]
struct TourSpec {
    name: &'static str,
    env_var: &'static str,
    init: yard_app::Init,
    menus: fn(&Product, &App) -> Vec<Menu>,
    card_selector: &'static str,
    title_selector: &'static str,
    group_selectors: &'static [&'static str],
    headings: &'static [(&'static str, &'static str)],
    row_item_selectors: &'static [&'static str],
    fallback_row_selectors: &'static [&'static str],
    extra_child_selectors: &'static [&'static str],
    title: &'static str,
    instruction_text: Option<&'static str>,
    status_text: &'static str,
    control_texts: &'static [&'static str],
}

fn no_menus(_: &Product, _: &App) -> Vec<Menu> {
    Vec::new()
}

fn app_menu_bar_menus(_: &Product, cx: &App) -> Vec<Menu> {
    let mut menus = Vec::new();
    app_menu_bar_tour::append_menus(cx, &mut menus);
    menus
}

const CONTEXT_MENU_TOUR: TourSpec = TourSpec {
    name: "context_menu_tour",
    env_var: "CONTEXT_MENU_TOUR",
    init: context_menu_tour::init,
    menus: no_menus,
    card_selector: "context-menu-tour-card",
    title_selector: "context-menu-tour-title",
    group_selectors: &[
        "context-menu-tour-group-0",
        "context-menu-tour-group-1",
        "context-menu-tour-group-2",
        "context-menu-tour-group-3",
        "context-menu-tour-group-4",
        "context-menu-tour-group-5",
    ],
    headings: &[
        ("context-menu-tour-group-0-heading", "File actions"),
        ("context-menu-tour-group-1-heading", "Text menu fixtures"),
    ],
    row_item_selectors: &[
        "context-menu-tour-row-item-0",
        "context-menu-tour-row-item-1",
        "context-menu-tour-row-item-2",
        "context-menu-tour-row-item-3",
        "context-menu-tour-row-item-4",
        "context-menu-tour-row-item-5",
    ],
    fallback_row_selectors: &[],
    extra_child_selectors: &[
        "context-menu-tour-target",
        "text-field-box",
        "yard-text-area",
    ],
    title: "Context menu",
    instruction_text: None,
    status_text: "No menu event",
    control_texts: &["Right-click for file actions", "Actions", "Preview"],
};

const APP_MENU_BAR_TOUR: TourSpec = TourSpec {
    name: "app_menu_bar_tour",
    env_var: "APP_MENU_BAR_TOUR",
    init: app_menu_bar_tour::init,
    menus: app_menu_bar_menus,
    card_selector: "app-menu-bar-tour-card",
    title_selector: "app-menu-bar-tour-title",
    group_selectors: &[
        "app-menu-bar-tour-group-0",
        "app-menu-bar-tour-group-1",
        "app-menu-bar-tour-group-2",
        "app-menu-bar-tour-group-3",
        "app-menu-bar-tour-group-4",
        "app-menu-bar-tour-group-5",
    ],
    headings: &[
        (
            "app-menu-bar-tour-group-0-heading",
            "Edit and language fixtures",
        ),
        ("app-menu-bar-tour-group-1-heading", "Sample commands"),
    ],
    row_item_selectors: &[
        "app-menu-bar-tour-row-item-0",
        "app-menu-bar-tour-row-item-1",
        "app-menu-bar-tour-row-item-2",
        "app-menu-bar-tour-row-item-3",
        "app-menu-bar-tour-row-item-4",
        "app-menu-bar-tour-row-item-5",
    ],
    fallback_row_selectors: &[],
    extra_child_selectors: &["app-menu-bar-tour-language", "text-field-box"],
    title: "App menu bar",
    instruction_text: Some("Focus the text field to enable Cut, Copy, and Paste in the Edit menu."),
    status_text: "Sample runs: 0",
    control_texts: &["Switch to Vietnamese", "Select and copy this text."],
};

const FORM_CONTROLS_TOUR: TourSpec = TourSpec {
    name: "form_controls_tour",
    env_var: "FORM_CONTROLS_TOUR",
    init: form_controls_tour::init,
    menus: no_menus,
    card_selector: "form-controls-tour-card",
    title_selector: "form-controls-tour-title",
    group_selectors: &[
        "form-controls-tour-group-0",
        "form-controls-tour-group-1",
        "form-controls-tour-group-2",
        "form-controls-tour-group-3",
        "form-controls-tour-group-4",
        "form-controls-tour-group-5",
        "form-controls-tour-group-6",
        "form-controls-tour-group-7",
    ],
    headings: &[
        ("form-controls-tour-group-0-heading", "Choices"),
        ("form-controls-tour-group-1-heading", "Text fields"),
        ("form-controls-tour-group-2-heading", "Numbers and sliders"),
        ("form-controls-tour-group-3-heading", "State fixtures"),
    ],
    row_item_selectors: &[
        "form-controls-tour-row-item-0",
        "form-controls-tour-row-item-1",
        "form-controls-tour-row-item-2",
        "form-controls-tour-row-item-3",
        "form-controls-tour-row-item-4",
        "form-controls-tour-row-item-5",
    ],
    fallback_row_selectors: &["tour-comfortable", "tour-compact"],
    extra_child_selectors: &[
        "tour-checkbox-disabled",
        "tour-switch-disabled",
        "tour-light",
        "tour-dark",
        "tour-system",
        "tour-comfortable",
        "tour-compact",
        "text-field-box",
        "slider",
        "number-field-decrement",
        "number-field-increment",
        "form-row-label",
    ],
    title: "Form controls",
    instruction_text: None,
    status_text: "No changes yet",
    control_texts: &["Wrap lines", "Toggle required error", "Name", "Font size"],
};

#[derive(Default)]
struct CapturedRender {
    cards: usize,
    status_lines: usize,
    headlines: Vec<String>,
    labels: Vec<(String, String)>,
    buttons: Vec<(String, String)>,
}

#[derive(Clone, Default)]
struct RenderTrace(Arc<Mutex<CapturedRender>>);

impl RenderTrace {
    fn clear(&self) {
        *self.0.lock().unwrap() = CapturedRender::default();
    }

    fn snapshot(&self) -> CapturedRender {
        let guard = self.0.lock().unwrap();
        CapturedRender {
            cards: guard.cards,
            status_lines: guard.status_lines,
            headlines: guard.headlines.clone(),
            labels: guard.labels.clone(),
            buttons: guard.buttons.clone(),
        }
    }
}

impl tracing::Subscriber for RenderTrace {
    fn register_callsite(
        &self,
        _: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::sometimes()
    }

    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        if !metadata.is_event() {
            return false;
        }
        let target = metadata.target();
        target == "yard_ui::text"
            || target == "yard_ui::button"
            || target == "yard_ui::dev::card"
            || target == "yard_ui::card"
    }

    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        #[derive(Default)]
        struct Fields {
            message: String,
            id: String,
            size: String,
            color: String,
            style: String,
        }

        impl tracing::field::Visit for Fields {
            fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                match field.name() {
                    "message" => self.message = value.to_owned(),
                    "id" => self.id = value.to_owned(),
                    "size" => self.size = value.to_owned(),
                    "color" => self.color = value.to_owned(),
                    "style" => self.style = value.to_owned(),
                    _ => {}
                }
            }

            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                let formatted = format!("{value:?}");
                let trimmed = formatted.trim_matches('"').to_owned();
                match field.name() {
                    "message" => self.message = trimmed,
                    "id" => self.id = trimmed,
                    "size" => self.size = trimmed,
                    "color" => self.color = trimmed,
                    "style" => self.style = trimmed,
                    _ => {}
                }
            }
        }

        let mut fields = Fields::default();
        event.record(&mut fields);
        let target = event.metadata().target();
        let mut captured = self.0.lock().unwrap();
        match target {
            "yard_ui::dev::card" | "yard_ui::card" => match fields.message.as_str() {
                "rendering card" => captured.cards += 1,
                "rendering status line" => captured.status_lines += 1,
                _ => {}
            },
            "yard_ui::text" => match fields.message.as_str() {
                "rendering headline" => captured.headlines.push(fields.size),
                "rendering label" => captured.labels.push((fields.size, fields.color)),
                _ => {}
            },
            "yard_ui::button" if !fields.id.is_empty() && !fields.style.is_empty() => {
                captured.buttons.push((fields.id, fields.style));
            }
            _ => {}
        }
    }
}

struct BootedTour {
    cx: TestAppContext,
    app: TestApp,
    text: Arc<TextRecorder>,
}

impl BootedTour {
    fn open(spec: TourSpec, enabled: bool, font_size: f32, width: f32, height: f32) -> Self {
        let _env = EnvGuard::set(enabled.then_some(spec.env_var));
        let text = Arc::new(TextRecorder::default());
        let mut cx = TestAppContext::build_with_text_system(
            gpui::TestDispatcher::new(0),
            None,
            text.clone(),
        );
        cx.update(|cx| {
            set_system_a11y_preferences_for_test(
                cx,
                A11yPreferences {
                    high_contrast: None,
                    reduce_motion: None,
                    text_scale: Some(1.0),
                },
            );
        });
        let app = TestApp::builder()
            .application(yard::startup::application())
            .extension(
                spec.name,
                tour_cards_support::instrument_initializer(spec.name, spec.init),
            )
            .menus(spec.menus)
            .settings(json!({
                "theme": {
                    "ui_font_size": font_size,
                    "ui_density": "default",
                    "mode": "dark"
                },
                "accessibility": {
                    "scale_text": false
                }
            }))
            .boot(&mut cx);
        tour_cards_support::open_requested_tour_pages(app.window().into(), &mut cx);
        assert_eq!(
            cx.read(yard_ui::ui_font_size),
            px(font_size),
            "{}: ui_font_size must match configured {font_size}",
            spec.name
        );
        let window: AnyWindowHandle = app.window().into();
        resize(window, &mut cx, width, height);
        Self { cx, app, text }
    }

    fn visual(&self) -> VisualTestContext {
        self.app.visual(&self.cx)
    }

    fn redraw_capturing(&mut self, trace: &RenderTrace) -> Vec<(String, Pixels)> {
        self.text.lines.lock().unwrap().clear();
        self.text.sized.lock().unwrap().clear();
        self.cx
            .read(|cx| cx.text_system().add_fonts(vec![]).unwrap());
        trace.clear();
        let window: AnyWindowHandle = self.app.window().into();
        tracing::subscriber::with_default(trace.clone(), || {
            tracing::callsite::rebuild_interest_cache();
            draw(window, &mut self.cx);
        });
        self.text.sized.lock().unwrap().clone()
    }

    fn resize_and_draw(&mut self, width: f32, height: f32) {
        let window: AnyWindowHandle = self.app.window().into();
        resize(window, &mut self.cx, width, height);
        draw(window, &mut self.cx);
    }
}

fn subtract_baseline(
    all: Vec<(String, Pixels)>,
    baseline: &[(String, Pixels)],
) -> Vec<(String, Pixels)> {
    let mut remaining_baseline: Vec<(String, Pixels)> = baseline.to_vec();
    let mut card_lines = Vec::new();
    for entry in all {
        if let Some(pos) = remaining_baseline
            .iter()
            .position(|base| base.0 == entry.0 && (base.1 - entry.1).abs() <= px(0.5))
        {
            remaining_baseline.remove(pos);
        } else if !entry.0.is_empty() {
            card_lines.push(entry);
        }
    }
    card_lines
}

fn subtract_baseline_labels(
    all: Vec<(String, String)>,
    baseline: &[(String, String)],
) -> Vec<(String, String)> {
    let mut remaining: Vec<(String, String)> = baseline.to_vec();
    let mut card_labels = Vec::new();
    for entry in all {
        if let Some(pos) = remaining.iter().position(|base| base == &entry) {
            remaining.remove(pos);
        } else {
            card_labels.push(entry);
        }
    }
    card_labels
}

fn approx(actual: Pixels, expected: Pixels) -> bool {
    (actual - expected).abs() <= px(0.5)
}

fn contains_rect(outer: Bounds<Pixels>, inner: Bounds<Pixels>) -> bool {
    inner.left() >= outer.left() - px(0.5)
        && inner.right() <= outer.right() + px(0.5)
        && inner.top() >= outer.top() - px(0.5)
        && inner.bottom() <= outer.bottom() + px(0.5)
}

fn find_1px_border_frame(
    visual: &mut VisualTestContext,
    target: Bounds<Pixels>,
    expected_color: Hsla,
    max_outset: Pixels,
) -> Option<Bounds<Pixels>> {
    visual.update(|window, _| {
        let scale = window.scale_factor();
        let to_px = |value: gpui::ScaledPixels| px(value.as_f32() / scale);
        window.painted_quads().into_iter().find_map(|quad| {
            if quad.border_color != expected_color {
                return None;
            }
            let widths = [
                to_px(quad.border_widths.top),
                to_px(quad.border_widths.right),
                to_px(quad.border_widths.bottom),
                to_px(quad.border_widths.left),
            ];
            if !widths.into_iter().all(|w| approx(w, px(1.))) {
                return None;
            }
            let rect = Bounds::new(quad.bounds.origin.map(to_px), quad.bounds.size.map(to_px));
            let wraps_target = rect.left() <= target.left() + px(1.)
                && rect.left() >= target.left() - max_outset
                && rect.top() <= target.top() + px(1.)
                && rect.top() >= target.top() - max_outset
                && rect.right() >= target.right() - px(1.)
                && rect.right() <= target.right() + max_outset
                && rect.bottom() >= target.bottom() - px(1.)
                && rect.bottom() <= target.bottom() + max_outset;
            wraps_target.then_some(rect)
        })
    })
}

fn focused_border_quads_in(
    visual: &mut VisualTestContext,
    within: Bounds<Pixels>,
) -> Vec<(Bounds<Pixels>, Bounds<Pixels>)> {
    visual.update(|window, cx| {
        let color = yard_ui::color("border_focused", cx).expect("border_focused color");
        let scale = window.scale_factor();
        let to_px = |value: gpui::ScaledPixels| px(value.as_f32() / scale);
        window
            .painted_quads()
            .into_iter()
            .filter_map(|quad| {
                if quad.border_color != color || quad.border_widths.top.as_f32() <= 0. {
                    return None;
                }
                let unclipped =
                    Bounds::new(quad.bounds.origin.map(to_px), quad.bounds.size.map(to_px));
                let clipped = quad.bounds.intersect(&quad.content_mask.bounds).map(to_px);
                (unclipped.size.width > px(0.)
                    && unclipped.size.height > px(0.)
                    && within.dilate(px(1.)).contains(&unclipped.center()))
                .then_some((unclipped, clipped))
            })
            .collect()
    })
}

fn collect_consecutive(
    visual: &mut VisualTestContext,
    selectors: &[&'static str],
) -> Vec<(&'static str, Bounds<Pixels>)> {
    let mut out = Vec::new();
    for &selector in selectors {
        match visual.debug_bounds(selector) {
            Some(rect) => out.push((selector, rect)),
            None => break,
        }
    }
    out
}

fn collect_row_items(
    spec: TourSpec,
    visual: &mut VisualTestContext,
) -> Vec<(&'static str, Bounds<Pixels>)> {
    let items = collect_consecutive(visual, spec.row_item_selectors);
    if items.len() >= 2 {
        return items;
    }
    spec.fallback_row_selectors
        .iter()
        .filter_map(|&selector| visual.debug_bounds(selector).map(|rect| (selector, rect)))
        .collect()
}

fn verify_env_gate_and_wide_card(spec: TourSpec) {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    // Env unset: tour must draw nothing.
    let trace = RenderTrace::default();
    let mut disabled = BootedTour::open(spec, false, 16., 1400., 1600.);
    let disabled_lines = disabled.redraw_capturing(&trace);
    let disabled_trace = trace.snapshot();
    let mut disabled_visual = disabled.visual();
    assert!(
        disabled_visual.debug_bounds(spec.card_selector).is_none(),
        "{}: {} must not exist when {} is unset",
        spec.name,
        spec.card_selector,
        spec.env_var,
    );
    assert!(
        disabled_visual.debug_bounds(spec.title_selector).is_none(),
        "{}: {} must not exist when {} is unset",
        spec.name,
        spec.title_selector,
        spec.env_var,
    );
    assert!(
        disabled_visual
            .debug_bounds(spec.group_selectors[0])
            .is_none(),
        "{}: {} must not exist when {} is unset",
        spec.name,
        spec.group_selectors[0],
        spec.env_var,
    );
    assert_eq!(
        disabled_trace.cards, 0,
        "{}: Card must not render when {} is unset",
        spec.name, spec.env_var,
    );
    assert!(
        disabled_trace.headlines.is_empty(),
        "{}: Headline must not render when {} is unset",
        spec.name,
        spec.env_var,
    );
    for forbidden in std::iter::once(spec.title)
        .chain(std::iter::once(spec.status_text))
        .chain(spec.control_texts.iter().copied())
    {
        assert!(
            !disabled_lines.iter().any(|(text, _)| text == forbidden),
            "{}: text {forbidden:?} must not be shaped when {} is unset; got {disabled_lines:?}",
            spec.name,
            spec.env_var,
        );
    }

    // Env enabled: card exists, is start-aligned, and is no wider than 576 px in a 1400 px window.
    let enabled = BootedTour::open(spec, true, 16., 1400., 1600.);
    let mut visual = enabled.visual();
    let body = bounds(&mut visual, BODY);
    let card = visual.debug_bounds(spec.card_selector).unwrap_or_else(|| {
        panic!(
            "{}: expected {} debug bounds when {}=1",
            spec.name, spec.card_selector, spec.env_var
        )
    });
    assert!(
        card.left() >= body.left() - px(0.5) && card.left() <= body.left() + px(16.5),
        "{}: card must be start-aligned at yard-body start plus at most 16 px region inset; body={body:?}, card={card:?}",
        spec.name,
    );
    assert!(
        card.size.width > px(0.) && card.size.width <= px(576.5),
        "{}: card width must be bounded at <= 576 px (36 rem) in a 1400 px window; got {:?}",
        spec.name,
        card.size.width,
    );
    tour_cards_support::verify_no_card_fill(spec.name, spec.card_selector, &mut visual, card);
}

fn verify_typography_and_filled_buttons(spec: TourSpec) {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let trace = RenderTrace::default();

    let mut baseline_tour = BootedTour::open(spec, false, 16., 1400., 2400.);
    let baseline_lines = baseline_tour.redraw_capturing(&trace);
    let baseline_render = trace.snapshot();

    let mut tour = BootedTour::open(spec, true, 16., 1400., 2400.);
    let all_lines = tour.redraw_capturing(&trace);
    let render = trace.snapshot();
    let card_lines = subtract_baseline(all_lines, &baseline_lines);
    let mut baseline_labels = baseline_render.labels.clone();
    // A page tour hides the title bar's window-title label that the empty baseline draws.
    if baseline_tour
        .visual()
        .debug_bounds("window-title")
        .is_some()
        && tour.visual().debug_bounds("window-title").is_none()
        && let Some(pos) = baseline_labels
            .iter()
            .position(|(size, color)| size == "Small" && color == "Muted")
    {
        baseline_labels.remove(pos);
    }
    let card_labels = subtract_baseline_labels(render.labels.clone(), &baseline_labels);

    assert!(
        render.cards >= 1,
        "{}: tour must draw its card with yard_ui::Card (observed {} Card renders)",
        spec.name,
        render.cards,
    );

    // Title is a small Headline and the first and largest text in the card.
    let headline_small = HeadlineSize::Small.rems().to_pixels(px(16.));
    assert_eq!(
        headline_small,
        px(16.),
        "HeadlineSize::Small at 16 px rem is 16 px"
    );
    assert!(
        !render.headlines.is_empty() && render.headlines.iter().all(|size| size == "Small"),
        "{}: tour card title must use Headline::size(HeadlineSize::Small); got {:?}",
        spec.name,
        render.headlines,
    );
    assert!(
        !card_lines.is_empty(),
        "{}: TextRecorder must observe shaped card text",
        spec.name,
    );
    let mut visual = tour.visual();
    let card_bounds = bounds(&mut visual, spec.card_selector);
    let title_bounds = bounds(&mut visual, spec.title_selector);
    let first_group_bounds = bounds(&mut visual, spec.group_selectors[0]);
    assert!(
        approx(title_bounds.top() - card_bounds.top(), px(16.))
            && title_bounds.bottom() <= first_group_bounds.top(),
        "{}: title must sit first at the top of the card above {}; card={card_bounds:?}, title={title_bounds:?}, first_group={first_group_bounds:?}",
        spec.name,
        spec.group_selectors[0],
    );
    // ActionRow probes its children's MaxContent layout during request_layout before
    // the window computes the card's root layout, so locate the title entry in card_lines.
    let title_idx = card_lines
        .iter()
        .rposition(|(text, _)| text == spec.title)
        .unwrap_or_else(|| {
            panic!(
                "{}: expected title {:?} in shaped card text; got {card_lines:?}",
                spec.name, spec.title
            )
        });
    assert!(
        approx(card_lines[title_idx].1, headline_small),
        "{}: title {:?} must be shaped at small Headline size ({headline_small:?}), got {:?}",
        spec.name,
        spec.title,
        card_lines[title_idx].1,
    );

    let max_size = card_lines
        .iter()
        .map(|(_, font_size)| *font_size)
        .max()
        .unwrap();
    assert!(
        max_size <= headline_small + px(0.5),
        "{}: title ({headline_small:?}) must be the largest text in the card; largest was {max_size:?} in {card_lines:?}",
        spec.name,
    );

    // Every shaped text inside the card must use one of the card type-scale sizes (12, 14, or 16 px).
    let off_scale: Vec<_> = card_lines
        .iter()
        .filter(|(_, font_size)| {
            ![px(12.), px(14.), px(16.)]
                .iter()
                .any(|&allowed| approx(*font_size, allowed))
        })
        .collect();
    assert!(
        off_scale.is_empty(),
        "{}: no text inside the card may be shaped outside the 12/14/16 px scale; off-scale: {off_scale:?}",
        spec.name,
    );

    // Title is the one largest line at 16 px; section headings are 12 px muted Labels (rule 2).
    let label_large_count = card_labels
        .iter()
        .filter(|(size, _)| size == "Large")
        .count();
    assert_eq!(
        label_large_count, 0,
        "{}: section headings must be small muted Labels (12 px), not LabelSize::Large; card_labels={card_labels:?}",
        spec.name,
    );

    let mut distinct_16: Vec<String> = Vec::new();
    for (text, font_size) in &card_lines {
        if approx(*font_size, px(16.)) && !distinct_16.contains(text) {
            distinct_16.push(text.clone());
        }
    }
    assert_eq!(
        distinct_16,
        vec![spec.title.to_owned()],
        "{}: title {:?} must be the only 16 px text in the card; 16 px texts={distinct_16:?}",
        spec.name,
        spec.title,
    );
    assert_ne!(
        spec.title, spec.name,
        "{}: card title must name the feature, not the crate name ({:?})",
        spec.name, spec.name,
    );
    assert!(
        spec.title.chars().count() > 1,
        "{}: card title {:?} must name the feature and be longer than one character",
        spec.name,
        spec.title,
    );

    for &(_, heading_text) in spec.headings {
        let found = card_lines
            .iter()
            .find(|(text, _)| text == heading_text)
            .unwrap_or_else(|| {
                panic!(
                    "{}: expected section heading {heading_text:?} in shaped card text; got {card_lines:?}",
                    spec.name,
                )
            });
        assert!(
            approx(found.1, px(12.)),
            "{}: section heading {heading_text:?} must be shaped at 12 px, got {:?}",
            spec.name,
            found.1,
        );
    }

    // Muted color (`text_muted`) for every small heading, instruction, and status label in the card.
    visual.update(|_, cx| {
        assert_eq!(
            TextColor::Muted.hsla(cx),
            yard_ui::color("text_muted", cx).expect("text_muted color"),
            "TextColor::Muted must resolve to text_muted",
        );
    });
    let non_muted_small: Vec<_> = card_labels
        .iter()
        .filter(|(size, color)| size == "Small" && color != "Muted")
        .collect();
    assert!(
        non_muted_small.is_empty(),
        "{}: every 12 px (Small) label in the card, including section headings, must use text_muted (TextColor::Muted); non-muted={non_muted_small:?}",
        spec.name,
    );
    let small_muted_count = card_labels
        .iter()
        .filter(|(size, color)| size == "Small" && color == "Muted")
        .count();
    let expected_small_muted =
        spec.headings.len() + render.status_lines + usize::from(spec.instruction_text.is_some());
    assert!(
        small_muted_count >= expected_small_muted,
        "{}: expected at least {expected_small_muted} Small Muted labels ({} headings + {} status lines + {} instruction), got {small_muted_count}; card_labels={card_labels:?}",
        spec.name,
        spec.headings.len(),
        render.status_lines,
        usize::from(spec.instruction_text.is_some()),
    );

    // Between the title and the first section heading, there is at most one instruction line, at 12 px.
    let first_heading_text = spec.headings[0].1;
    let first_heading_idx = card_lines
        .iter()
        .enumerate()
        .skip(title_idx + 1)
        .find(|(_, (text, _))| text == first_heading_text)
        .map(|(index, _)| index)
        .unwrap_or_else(|| {
            panic!(
                "{}: expected first section heading {first_heading_text:?} after the title; shaped={card_lines:?}",
                spec.name
            )
        });
    let mut header_intro: Vec<(String, Pixels)> = Vec::new();
    for (text, font_size) in &card_lines[title_idx + 1..first_heading_idx] {
        if !header_intro.iter().any(|(seen, _)| seen == text) {
            header_intro.push((text.clone(), *font_size));
        }
    }
    assert!(
        header_intro.len() <= 1,
        "{}: at most one instruction line may appear between title and first group heading; got {header_intro:?}",
        spec.name,
    );
    if let Some((intro_text, intro_size)) = header_intro.first() {
        assert!(
            approx(*intro_size, px(12.)),
            "{}: instruction line {intro_text:?} must be shaped at 12 px, got {intro_size:?}",
            spec.name,
        );
    }
    if let Some(expected_instruction) = spec.instruction_text {
        let instruction = card_lines
            .iter()
            .find(|(text, _)| text == expected_instruction)
            .unwrap_or_else(|| {
                panic!(
                    "{}: expected instruction text {expected_instruction:?} to be shaped; got {card_lines:?}",
                    spec.name
                )
            });
        assert!(
            approx(instruction.1, px(12.)),
            "{}: instruction line {expected_instruction:?} must be shaped at 12 px, got {:?}",
            spec.name,
            instruction.1,
        );
    }

    // Status lines use StatusLine (12 px muted) and known status text is shaped at 12 px.
    assert!(
        render.status_lines >= 1,
        "{}: tour card must render its result with yard_ui::StatusLine",
        spec.name,
    );
    assert!(
        render
            .labels
            .iter()
            .any(|(size, color)| size == "Small" && color == "Muted"),
        "{}: status/instruction text must draw a Small Muted Label; labels={:?}",
        spec.name,
        render.labels,
    );
    let status = card_lines
        .iter()
        .find(|(text, _)| text == spec.status_text)
        .unwrap_or_else(|| {
            panic!(
                "{}: expected status text {:?} to be shaped; got {card_lines:?}",
                spec.name, spec.status_text
            )
        });
    assert!(
        approx(status.1, px(12.)),
        "{}: status line {:?} must be shaped at 12 px, got {:?}",
        spec.name,
        spec.status_text,
        status.1,
    );

    // Known control labels are 14 px (LabelSize::Default), never raw 16 px text.
    for &control in spec.control_texts {
        let found = card_lines
            .iter()
            .find(|(text, _)| text == control)
            .unwrap_or_else(|| {
                panic!(
                    "{}: expected control text {control:?} to be shaped; got {card_lines:?}",
                    spec.name
                )
            });
        assert!(
            approx(found.1, px(14.)),
            "{}: control label {control:?} must be shaped at 14 px, got {:?}",
            spec.name,
            found.1,
        );
    }

    // At most one Filled button per tour.
    let is_shell_button = |id: &str| {
        id.starts_with("yard-")
            || id
                .strip_prefix("app-menu-")
                .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
    };
    let tour_buttons: Vec<_> = render
        .buttons
        .iter()
        .filter(|(id, _)| !is_shell_button(id))
        .collect();
    assert!(
        !tour_buttons.is_empty(),
        "{}: tracing must observe the tour's rendered buttons",
        spec.name,
    );
    let filled: Vec<_> = tour_buttons
        .iter()
        .filter(|(_, style)| style == "Filled")
        .collect();
    assert!(
        filled.len() <= 1,
        "{}: tour must have at most one ButtonStyle::Filled button; found {filled:?}",
        spec.name,
    );
}

fn verify_spacing_and_narrow_wrap(spec: TourSpec) {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut tour = BootedTour::open(spec, true, 16., 1400., 2400.);
    let mut visual = tour.visual();

    let card = visual
        .debug_bounds(spec.card_selector)
        .unwrap_or_else(|| panic!("{}: missing {} debug bounds", spec.name, spec.card_selector));
    let title = visual.debug_bounds(spec.title_selector).unwrap_or_else(|| {
        panic!(
            "{}: missing {} debug bounds",
            spec.name, spec.title_selector
        )
    });
    assert!(
        approx(title.left() - card.left(), px(16.)) && approx(title.top() - card.top(), px(16.)),
        "{}: card must have a 16 px inset at default density and 16 px rem; card={card:?}, title={title:?}",
        spec.name,
    );

    let groups = collect_consecutive(&mut visual, spec.group_selectors);
    assert!(
        groups.len() >= 2,
        "{}: expected at least 2 case groups ({}, ...); found {:?}",
        spec.name,
        spec.group_selectors[0],
        groups,
    );
    for pair in groups.windows(2) {
        let (first_sel, first) = pair[0];
        let (second_sel, second) = pair[1];
        let gap = second.top() - first.bottom();
        assert!(
            gap >= px(11.5) && gap <= px(16.5),
            "{}: vertical gap between {first_sel} and {second_sel} must be 12..=16 px, got {gap:?}",
            spec.name,
        );
    }

    let wide_row_items = collect_row_items(spec, &mut visual);
    assert!(
        wide_row_items.len() >= 2,
        "{}: expected at least 2 neighbouring controls in a horizontal row ({}, ...); found {:?}",
        spec.name,
        spec.row_item_selectors[0],
        wide_row_items,
    );
    for pair in wide_row_items.windows(2) {
        let (first_sel, first) = pair[0];
        let (second_sel, second) = pair[1];
        assert!(
            first.top() < second.bottom() && second.top() < first.bottom(),
            "{}: {first_sel} and {second_sel} must sit on one row in a 1400 px window; {first:?}, {second:?}",
            spec.name,
        );
        let gap = second.left() - first.right();
        assert!(
            approx(gap, px(8.)),
            "{}: horizontal gap between {first_sel} and {second_sel} must be 8 px, got {gap:?}",
            spec.name,
        );
    }
    let wide_row_span = wide_row_items.last().unwrap().1.right() - wide_row_items[0].1.left();
    drop(visual);

    // Narrow 360 px window: card fits inside window minus outer inset, and no child overflows right.
    tour.resize_and_draw(360., 2400.);
    let mut visual = tour.visual();
    let body = bounds(&mut visual, BODY);
    let narrow_card = bounds(&mut visual, spec.card_selector);
    let outer_inset = (narrow_card.left() - body.left()).max(px(0.));
    assert!(
        narrow_card.size.width <= px(360.) - outer_inset + px(0.5)
            && narrow_card.right() <= body.right() + px(0.5),
        "{}: in a 360 px window, card must be no wider than window minus its outer inset; body={body:?}, card={narrow_card:?}",
        spec.name,
    );

    let narrow_title = bounds(&mut visual, spec.title_selector);
    let narrow_groups = collect_consecutive(&mut visual, spec.group_selectors);
    let narrow_row_items = collect_row_items(spec, &mut visual);

    let mut checked_children: Vec<(&'static str, Bounds<Pixels>)> =
        vec![(spec.title_selector, narrow_title)];
    checked_children.extend(narrow_groups.iter().copied());
    checked_children.extend(narrow_row_items.iter().copied());
    for &selector in spec.extra_child_selectors {
        if let Some(rect) = visual.debug_bounds(selector) {
            checked_children.push((selector, rect));
        }
    }

    for (selector, child) in &checked_children {
        assert!(
            child.right() <= narrow_card.right() + px(0.5),
            "{}: in a 360 px window, {selector} right edge ({:?}) must not pass card right edge ({:?})",
            spec.name,
            child.right(),
            narrow_card.right(),
        );
    }

    // Also verify no visible painted quad inside the card overflows its right edge.
    let overflowing_quads: Vec<Bounds<Pixels>> = visual.update(|window, _| {
        let scale = window.scale_factor();
        window
            .painted_quads()
            .into_iter()
            .map(|quad| {
                quad.bounds
                    .intersect(&quad.content_mask.bounds)
                    .map(|pixel| px(pixel.as_f32() / scale))
            })
            .filter(|rect| {
                rect.size.width > px(0.)
                    && rect.size.height > px(0.)
                    && rect.left() >= narrow_card.left() - px(0.5)
                    && rect.top() >= narrow_card.top() - px(0.5)
                    && rect.top() < narrow_card.bottom()
                    && rect.right() > narrow_card.right() + px(0.5)
            })
            .collect()
    });
    assert!(
        overflowing_quads.is_empty(),
        "{}: in a 360 px window, no painted child quad may pass card right edge ({:?}); overflowing={overflowing_quads:?}",
        spec.name,
        narrow_card.right(),
    );

    if wide_row_span > narrow_card.size.width - px(32.) {
        let first_bottom = narrow_row_items[0].1.bottom();
        assert!(
            narrow_row_items
                .iter()
                .skip(1)
                .any(|(_, rect)| rect.top() >= first_bottom - px(0.5)),
            "{}: row wider than narrow inner card width ({wide_row_span:?} > {:?}) must wrap onto a second line; items={narrow_row_items:?}",
            spec.name,
            narrow_card.size.width - px(32.),
        );
    }
}

struct Metrics {
    left_inset: Pixels,
    top_inset: Pixels,
    group_gap: Pixels,
    row_gap: Pixels,
}

fn measure_metrics(spec: TourSpec, font_size: f32) -> Metrics {
    let tour = BootedTour::open(spec, true, font_size, 1400., 2400.);
    let mut visual = tour.visual();
    let card = visual.debug_bounds(spec.card_selector).unwrap_or_else(|| {
        panic!(
            "{}: missing {} debug bounds at ui_font_size={font_size}",
            spec.name, spec.card_selector
        )
    });
    let title = visual.debug_bounds(spec.title_selector).unwrap_or_else(|| {
        panic!(
            "{}: missing {} debug bounds at ui_font_size={font_size}",
            spec.name, spec.title_selector
        )
    });
    let groups = collect_consecutive(&mut visual, spec.group_selectors);
    assert!(
        groups.len() >= 2,
        "{}: expected at least 2 groups at ui_font_size={font_size}; got {groups:?}",
        spec.name,
    );
    let row_items = collect_row_items(spec, &mut visual);
    assert!(
        row_items.len() >= 2,
        "{}: expected at least 2 row items at ui_font_size={font_size}; got {row_items:?}",
        spec.name,
    );
    Metrics {
        left_inset: title.left() - card.left(),
        top_inset: title.top() - card.top(),
        group_gap: groups[1].1.top() - groups[0].1.bottom(),
        row_gap: row_items[1].1.left() - row_items[0].1.right(),
    }
}

fn verify_rem_scaling(spec: TourSpec) {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let at_16 = measure_metrics(spec, 16.);
    let at_20 = measure_metrics(spec, 20.);
    let ratio = 20. / 16.;

    for (label, m16, m20) in [
        ("left inset", at_16.left_inset, at_20.left_inset),
        ("top inset", at_16.top_inset, at_20.top_inset),
        ("group gap", at_16.group_gap, at_20.group_gap),
        ("row gap", at_16.row_gap, at_20.row_gap),
    ] {
        let expected = px(m16.as_f32() * ratio);
        assert!(
            m20 > m16 && approx(m20, expected),
            "{}: {label} must scale with rem from 16 ({m16:?}) to 20 (expected {expected:?}, got {m20:?})",
            spec.name,
        );
    }
}

fn verify_section_headings_divider_and_a11y(spec: TourSpec) {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tour = BootedTour::open(spec, true, 16., 1400., 2400.);
    let mut visual = tour.visual();
    let border_variant =
        visual.update(|_, cx| yard_ui::color("border_variant", cx).expect("border_variant color"));

    for (index, &(heading_selector, heading_text)) in spec.headings.iter().enumerate() {
        let group_selector = spec.group_selectors[index];
        let group_bounds = bounds(&mut visual, group_selector);
        let heading_bounds = visual.debug_bounds(heading_selector).unwrap_or_else(|| {
            panic!(
                "{}: missing section heading selector {heading_selector} for {heading_text:?}",
                spec.name,
            )
        });
        assert!(
            contains_rect(group_bounds, heading_bounds)
                && approx(heading_bounds.top(), group_bounds.top()),
            "{}: {heading_selector} must sit at the top inside {group_selector}; heading={heading_bounds:?}, group={group_bounds:?}",
            spec.name,
        );

        let divider = visual.update(|window, _| {
            let scale = window.scale_factor();
            let to_px = |value: gpui::ScaledPixels| px(value.as_f32() / scale);
            window.painted_quads().into_iter().find_map(|quad| {
                if quad.background != Background::from(border_variant) {
                    return None;
                }
                let rect = Bounds::new(quad.bounds.origin.map(to_px), quad.bounds.size.map(to_px));
                let is_horizontal_rule = rect.size.height >= px(0.5)
                    && rect.size.height <= px(1.5)
                    && rect.size.width >= heading_bounds.size.width - px(2.)
                    && rect.left() >= heading_bounds.left() - px(0.5)
                    && rect.right() <= heading_bounds.right() + px(0.5)
                    && rect.top() >= heading_bounds.top() + px(10.)
                    && rect.bottom() <= heading_bounds.bottom() + px(0.5);
                is_horizontal_rule.then_some(rect)
            })
        });
        assert!(
            divider.is_some(),
            "{}: {heading_selector} ({heading_text:?}) must draw a horizontal border_variant divider below the heading text inside {heading_bounds:?}",
            spec.name,
        );

        // Verify the heading accessibility node: Role::Heading with heading text as its name.
        visual.update(|window, cx| {
            let element = RenderOnce::render(SectionHeader::new(heading_text), window, cx)
                .into_element();
            assert!(
                element.id().is_some(),
                "{}: SectionHeader({heading_text:?}) must set an element id so GPUI publishes its accessibility node",
                spec.name,
            );
            assert_eq!(
                element.a11y_role(),
                Some(Role::Heading),
                "{}: SectionHeader({heading_text:?}) must expose Role::Heading",
                spec.name,
            );
            let mut node = Node::new(Role::Heading);
            element.write_a11y_info(&mut node);
            assert_eq!(
                node.label(),
                Some(heading_text),
                "{}: SectionHeader({heading_text:?}) accessibility node name must be {heading_text:?}",
                spec.name,
            );
            if let Some(tree_json) = window.debug_a11y_tree_json() {
                let tree: Value = serde_json::from_str(&tree_json).unwrap();
                let nodes = tree["nodes"].as_object().expect("AccessKit nodes");
                assert!(
                    nodes.values().any(|node| {
                        node["aria"]["role"] == "Heading" && node["aria"]["label"] == heading_text
                    }),
                    "{}: AccessKit tree must include Heading node named {heading_text:?}",
                    spec.name,
                );
            }
        });
    }
}

fn measure_reference_text_field_height() -> Pixels {
    let tour = BootedTour::open(FORM_CONTROLS_TOUR, true, 16., 1400., 2400.);
    let mut visual = tour.visual();
    bounds(&mut visual, "text-field-box").size.height
}

#[test]
fn context_menu_tour_env_gate_and_wide_card_bounds() {
    verify_env_gate_and_wide_card(CONTEXT_MENU_TOUR);
}

#[test]
fn context_menu_tour_typography_and_filled_button_limit() {
    verify_typography_and_filled_buttons(CONTEXT_MENU_TOUR);
}

#[test]
fn context_menu_tour_section_headings_have_divider_and_heading_role() {
    verify_section_headings_divider_and_a11y(CONTEXT_MENU_TOUR);
}

#[test]
fn context_menu_tour_spacing_and_narrow_wrap() {
    verify_spacing_and_narrow_wrap(CONTEXT_MENU_TOUR);
}

#[test]
fn context_menu_tour_inset_and_gaps_scale_with_rem() {
    verify_rem_scaling(CONTEXT_MENU_TOUR);
}

#[test]
fn context_menu_tour_text_entries_are_framed() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let shared_height = measure_reference_text_field_height();

    let mut tour = BootedTour::open(CONTEXT_MENU_TOUR, true, 16., 1400., 2400.);
    let mut visual = tour.visual();
    let (border, border_focused) = visual.update(|_, cx| {
        (
            yard_ui::color("border", cx).expect("border color"),
            yard_ui::color("border_focused", cx).expect("border_focused color"),
        )
    });
    let group_1 = bounds(&mut visual, "context-menu-tour-group-1");

    // Single-line fixture: framed TextField with shared height and border -> border_focused.
    let field_box = visual
        .debug_bounds("text-field-box")
        .expect("context_menu_tour: single-line fixture must draw text-field-box");
    assert!(
        contains_rect(group_1, field_box),
        "context_menu_tour: single-line text-field-box {field_box:?} must sit inside group-1 {group_1:?}",
    );
    assert!(
        approx(field_box.size.height, shared_height),
        "context_menu_tour: single-line field height ({:?}) must match shared TextField height ({shared_height:?})",
        field_box.size.height,
    );
    assert!(
        find_1px_border_frame(&mut visual, field_box, border, px(1.)).is_some(),
        "context_menu_tour: unfocused single-line text fixture must draw a 1 px `border` frame around {field_box:?}",
    );
    visual.simulate_click(field_box.center(), Modifiers::default());
    drop(visual);
    draw(tour.app.window().into(), &mut tour.cx);
    let mut visual = tour.visual();
    assert!(
        find_1px_border_frame(&mut visual, field_box, border_focused, px(1.)).is_some(),
        "context_menu_tour: focused single-line text fixture must draw a 1 px `border_focused` frame around {field_box:?}",
    );

    // Multi-line fixture (`yard-text-area`): framed with 1 px border unfocused -> border_focused when focused.
    let area = bounds(&mut visual, "yard-text-area");
    assert!(
        contains_rect(group_1, area),
        "context_menu_tour: multi-line yard-text-area {area:?} must sit inside group-1 {group_1:?}",
    );
    assert!(
        find_1px_border_frame(&mut visual, area, border, px(12.)).is_some(),
        "context_menu_tour: unfocused multi-line text fixture (yard-text-area {area:?}) must draw a 1 px `border` field frame",
    );
    visual.simulate_click(area.center(), Modifiers::default());
    drop(visual);
    draw(tour.app.window().into(), &mut tour.cx);
    let mut visual = tour.visual();
    assert!(
        find_1px_border_frame(&mut visual, area, border_focused, px(12.)).is_some(),
        "context_menu_tour: focused multi-line text fixture (yard-text-area {area:?}) must draw a 1 px `border_focused` field frame",
    );

    let card = bounds(&mut visual, CONTEXT_MENU_TOUR.card_selector);
    let window: AnyWindowHandle = tour.app.window().into();
    tour_cards_support::verify_text_entries_framed(
        CONTEXT_MENU_TOUR.name,
        &mut visual,
        window,
        &mut tour.cx,
        card,
    );
}

#[test]
fn app_menu_bar_tour_env_gate_and_wide_card_bounds() {
    verify_env_gate_and_wide_card(APP_MENU_BAR_TOUR);
}

#[test]
fn app_menu_bar_tour_typography_and_filled_button_limit() {
    verify_typography_and_filled_buttons(APP_MENU_BAR_TOUR);
}

#[test]
fn app_menu_bar_tour_section_headings_have_divider_and_heading_role() {
    verify_section_headings_divider_and_a11y(APP_MENU_BAR_TOUR);
}

#[test]
fn app_menu_bar_tour_spacing_and_narrow_wrap() {
    verify_spacing_and_narrow_wrap(APP_MENU_BAR_TOUR);
}

#[test]
fn app_menu_bar_tour_inset_and_gaps_scale_with_rem() {
    verify_rem_scaling(APP_MENU_BAR_TOUR);
}

#[test]
fn app_menu_bar_tour_text_entry_is_framed() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let shared_height = measure_reference_text_field_height();

    let mut tour = BootedTour::open(APP_MENU_BAR_TOUR, true, 16., 1400., 2400.);
    let mut visual = tour.visual();
    let (border, border_focused) = visual.update(|_, cx| {
        (
            yard_ui::color("border", cx).expect("border color"),
            yard_ui::color("border_focused", cx).expect("border_focused color"),
        )
    });
    let row_item = bounds(&mut visual, "app-menu-bar-tour-row-item-0");
    let field_box = visual.debug_bounds("text-field-box").unwrap_or_else(|| {
        panic!(
            "app_menu_bar_tour: text field must be framed via TextField (`text-field-box`), not a bare TextInput (row_item={row_item:?})"
        )
    });
    assert!(
        contains_rect(row_item, field_box),
        "app_menu_bar_tour: text-field-box {field_box:?} must sit inside app-menu-bar-tour-row-item-0 {row_item:?}",
    );
    assert!(
        approx(field_box.size.height, shared_height),
        "app_menu_bar_tour: single-line text field height ({:?}) must match shared TextField height ({shared_height:?})",
        field_box.size.height,
    );
    assert!(
        find_1px_border_frame(&mut visual, field_box, border, px(1.)).is_some(),
        "app_menu_bar_tour: unfocused text field must draw a 1 px `border` frame around {field_box:?}",
    );
    visual.simulate_click(field_box.center(), Modifiers::default());
    drop(visual);
    draw(tour.app.window().into(), &mut tour.cx);
    let mut visual = tour.visual();
    assert!(
        find_1px_border_frame(&mut visual, field_box, border_focused, px(1.)).is_some(),
        "app_menu_bar_tour: focused text field must draw a 1 px `border_focused` frame around {field_box:?}",
    );

    let card = bounds(&mut visual, APP_MENU_BAR_TOUR.card_selector);
    let window: AnyWindowHandle = tour.app.window().into();
    tour_cards_support::verify_text_entries_framed(
        APP_MENU_BAR_TOUR.name,
        &mut visual,
        window,
        &mut tour.cx,
        card,
    );
}

#[test]
fn form_controls_tour_env_gate_and_wide_card_bounds() {
    verify_env_gate_and_wide_card(FORM_CONTROLS_TOUR);
}

#[test]
fn form_controls_tour_typography_and_filled_button_limit() {
    verify_typography_and_filled_buttons(FORM_CONTROLS_TOUR);
}

#[test]
fn form_controls_tour_section_headings_have_divider_and_heading_role() {
    verify_section_headings_divider_and_a11y(FORM_CONTROLS_TOUR);
}

#[test]
fn form_controls_tour_spacing_and_narrow_wrap() {
    verify_spacing_and_narrow_wrap(FORM_CONTROLS_TOUR);
}

#[test]
fn form_controls_tour_inset_and_gaps_scale_with_rem() {
    verify_rem_scaling(FORM_CONTROLS_TOUR);
}

#[test]
fn form_controls_tour_text_entries_are_framed() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut tour = BootedTour::open(FORM_CONTROLS_TOUR, true, 16., 1400., 2400.);
    let window: AnyWindowHandle = tour.app.window().into();
    let mut visual = tour.visual();
    let card = bounds(&mut visual, FORM_CONTROLS_TOUR.card_selector);
    tour_cards_support::verify_text_entries_framed(
        FORM_CONTROLS_TOUR.name,
        &mut visual,
        window,
        &mut tour.cx,
        card,
    );
}

fn verify_overflowing_card_keyboard_reveal(spec: TourSpec) {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut tour = tour_cards_support::BootedTour::open_custom(
        &[(spec.name, spec.init)],
        Some((spec.env_var, "1")),
        &[],
        16.,
        1400.,
        2400.,
    );
    let mut visual = tour.visual();
    let groups: Vec<(&'static str, &'static str, Option<&'static str>)> = spec
        .headings
        .iter()
        .enumerate()
        .map(|(index, &(heading_sel, _))| {
            let group_sel = spec.group_selectors[index];
            let status_sel = spec
                .card_selector
                .strip_suffix("-card")
                .map(|prefix| format!("{prefix}-group-{index}-status"))
                .and_then(|sel| {
                    let leaked: &'static str = Box::leak(sel.into_boxed_str());
                    visual.debug_bounds(leaked).map(|_| leaked)
                });
            (group_sel, heading_sel, status_sel)
        })
        .collect();
    drop(visual);
    tour_cards_support::verify_keyboard_reveal_in_overflowing_card(
        spec.name,
        spec.card_selector,
        &groups,
        &[],
        true,
        &mut tour,
    );
}

#[test]
fn context_menu_tour_overflowing_card_keyboard_reveal() {
    verify_overflowing_card_keyboard_reveal(CONTEXT_MENU_TOUR);
}

#[test]
fn app_menu_bar_tour_overflowing_card_keyboard_reveal() {
    verify_overflowing_card_keyboard_reveal(APP_MENU_BAR_TOUR);
}

#[test]
fn form_controls_tour_overflowing_card_keyboard_reveal() {
    verify_overflowing_card_keyboard_reveal(FORM_CONTROLS_TOUR);
}

#[test]
fn section_header_exposes_heading_role_and_name() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tour = BootedTour::open(FORM_CONTROLS_TOUR, true, 16., 1400., 2400.);
    let mut visual = tour.visual();
    visual.update(|window, cx| {
        for &(_, heading_text) in FORM_CONTROLS_TOUR.headings {
            let element = RenderOnce::render(SectionHeader::new(heading_text), window, cx)
                .into_element();
            assert!(
                element.id().is_some(),
                "SectionHeader({heading_text:?}) must set an element id so GPUI publishes its accessibility node",
            );
            assert_eq!(
                element.a11y_role(),
                Some(Role::Heading),
                "SectionHeader({heading_text:?}) must expose Role::Heading",
            );
            let mut node = Node::new(Role::Heading);
            element.write_a11y_info(&mut node);
            assert_eq!(
                node.label(),
                Some(heading_text),
                "SectionHeader({heading_text:?}) accessibility node name must match heading text",
            );
        }
    });
}

#[test]
fn form_controls_tour_vertical_radio_options_have_8px_gap() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tour = BootedTour::open(FORM_CONTROLS_TOUR, true, 16., 1400., 2400.);
    let mut visual = tour.visual();

    let light = bounds(&mut visual, "tour-light");
    let dark = bounds(&mut visual, "tour-dark");
    let system = bounds(&mut visual, "tour-system");

    assert!(
        light.bottom() <= dark.top() && dark.bottom() <= system.top(),
        "form_controls_tour: Appearance radios must stack vertically; light={light:?}, dark={dark:?}, system={system:?}",
    );
    let gap_light_dark = dark.top() - light.bottom();
    let gap_dark_system = system.top() - dark.bottom();
    assert!(
        approx(gap_light_dark, px(8.)),
        "form_controls_tour: vertical gap between Light and Dark radio options must be 8 px at default density and rem 16, got {gap_light_dark:?} (light={light:?}, dark={dark:?})",
    );
    assert!(
        approx(gap_dark_system, px(8.)),
        "form_controls_tour: vertical gap between Dark and Follow the system radio options must be 8 px at default density and rem 16, got {gap_dark_system:?} (dark={dark:?}, system={system:?})",
    );

    // Radio options must not add invisible vertical padding/border bloat (currently 34.5 px tall,
    // creating a 26.5 px visual gap between the 16 px radio circles instead of an 8 px rhythm).
    for (name, rect) in [
        ("Light", light),
        ("Dark", dark),
        ("Follow the system", system),
    ] {
        assert!(
            rect.size.height <= px(24.5),
            "form_controls_tour: vertical radio option {name:?} height must stay <= 24.5 px at default density and rem 16 (got {:?}; option bounds={rect:?}, bounds gap={gap_light_dark:?})",
            rect.size.height,
        );
    }

    let find_radio_circle = |visual: &mut VisualTestContext, option: Bounds<Pixels>| {
        visual.update(|window, _| {
            let scale = window.scale_factor();
            let to_px = |value: gpui::ScaledPixels| px(value.as_f32() / scale);
            window.painted_quads().into_iter().find_map(|quad| {
                let rect = Bounds::new(quad.bounds.origin.map(to_px), quad.bounds.size.map(to_px));
                (contains_rect(option, rect)
                    && approx(rect.size.width, px(16.))
                    && approx(rect.size.height, px(16.)))
                .then_some(rect)
            })
        })
    };
    let light_circle = find_radio_circle(&mut visual, light).expect("Light radio circle");
    let dark_circle = find_radio_circle(&mut visual, dark).expect("Dark radio circle");
    let system_circle =
        find_radio_circle(&mut visual, system).expect("Follow the system radio circle");
    let circle_gap_1 = dark_circle.top() - light_circle.bottom();
    let circle_gap_2 = system_circle.top() - dark_circle.bottom();
    assert!(
        circle_gap_1 <= px(16.5) && circle_gap_2 <= px(16.5),
        "form_controls_tour: visual gap between neighbouring 16 px radio circles must not exceed 16.5 px (got {circle_gap_1:?} and {circle_gap_2:?})",
    );
}

struct FormControlsFocusStops {
    code_focus: FocusHandle,
    volume_focus: FocusHandle,
    code_offset: Pixels,
    volume_offset: Pixels,
    chrome_height: Pixels,
    group_1_height: Pixels,
    group_2_height: Pixels,
}

fn discover_form_controls_focus_stops(tour: &mut BootedTour) -> FormControlsFocusStops {
    let window: AnyWindowHandle = tour.app.window().into();
    let mut visual = tour.visual();
    let body_tall = bounds(&mut visual, BODY);
    let card = bounds(&mut visual, "form-controls-tour-card");
    let group_1 = bounds(&mut visual, "form-controls-tour-group-1");
    let group_2 = bounds(&mut visual, "form-controls-tour-group-2");
    let chrome_height = px(2400.) - body_tall.size.height;
    visual.update(|window, _| window.activate_window());

    let mut seen: Vec<FocusHandle> = Vec::new();
    let mut code: Option<(FocusHandle, Pixels)> = None;
    let mut volume: Option<(FocusHandle, Pixels)> = None;

    for _ in 0..40 {
        press_key(&mut visual, "tab");
        draw(window, &mut tour.cx);
        let Some(handle) = visual.update(|window, cx| window.focused(cx)) else {
            continue;
        };
        if seen.contains(&handle) {
            break;
        }
        seen.push(handle.clone());
        let quads = focused_border_quads_in(&mut visual, card);
        if let Some((unclipped, _)) = quads.first() {
            if contains_rect(group_1, *unclipped) {
                let offset = unclipped.top() - card.top();
                if code.as_ref().is_none_or(|(_, prev)| offset > *prev) {
                    code = Some((handle.clone(), offset));
                }
            } else if contains_rect(group_2, *unclipped) {
                let offset = unclipped.bottom() - card.top();
                if volume.as_ref().is_none_or(|(_, prev)| offset > *prev) {
                    volume = Some((handle.clone(), offset));
                }
            }
        }
    }
    let (code_focus, code_offset) =
        code.expect("form_controls_tour: could not locate Code field focus stop in group-1");
    let (volume_focus, volume_offset) =
        volume.expect("form_controls_tour: could not locate Volume slider focus stop in group-2");
    assert_ne!(code_focus, volume_focus);
    FormControlsFocusStops {
        code_focus,
        volume_focus,
        code_offset,
        volume_offset,
        chrome_height,
        group_1_height: group_1.size.height,
        group_2_height: group_2.size.height,
    }
}

fn tab_until_focused(
    visual: &mut VisualTestContext,
    window: AnyWindowHandle,
    cx: &mut TestAppContext,
    key: &str,
    target: &FocusHandle,
    max_steps: usize,
) -> bool {
    for _ in 0..max_steps {
        press_key(visual, key);
        draw(window, cx);
        if visual.update(|window, cx| window.focused(cx)).as_ref() == Some(target) {
            return true;
        }
    }
    false
}

#[test]
fn form_controls_tour_focus_reveal_scrolls_focused_control_into_view() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut tour = BootedTour::open(FORM_CONTROLS_TOUR, true, 16., 1400., 2400.);
    let window: AnyWindowHandle = tour.app.window().into();

    // Discover the Code (bottom-most tab stop in group-1) and Volume (bottom-most tab stop
    // in group-2) focus handles while the full card is unclipped.
    let stops = discover_form_controls_focus_stops(&mut tour);

    // Resize to a clipped window whose viewport height is smaller than one group and smaller
    // than the distance between Code and Volume, so focus reveal must fall back to revealing
    // the focused control itself in both scroll directions.
    let min_group_height = stops.group_1_height.min(stops.group_2_height);
    let target_viewport = (min_group_height - px(48.))
        .min(stops.volume_offset - stops.code_offset - px(24.))
        .max(px(160.));
    let clipped_height = (stops.chrome_height + target_viewport).as_f32();
    tour.resize_and_draw(1400., clipped_height);
    let mut visual = tour.visual();
    let body = bounds(&mut visual, BODY);
    let card = bounds(&mut visual, "form-controls-tour-card");
    assert!(
        card.size.height > body.size.height + px(100.),
        "form_controls_tour: card ({:?}) must be taller than body viewport ({:?}) at {clipped_height} px window height",
        card.size.height,
        body.size.height,
    );
    assert!(
        body.size.height < stops.group_1_height && body.size.height < stops.group_2_height,
        "form_controls_tour: body viewport ({:?}) must be smaller than both group-1 ({:?}) and group-2 ({:?}) for the control-fallback case",
        body.size.height,
        stops.group_1_height,
        stops.group_2_height,
    );
    assert!(
        stops.volume_offset - stops.code_offset > body.size.height,
        "form_controls_tour: distance from Code ({:?}) to Volume ({:?}) must exceed viewport height ({:?}) so both scroll directions are required",
        stops.code_offset,
        stops.volume_offset,
        body.size.height,
    );

    // Tab until Code has focus and verify Code is scrolled into the viewport.
    let reached_code_initially = visual.update(|window, cx| window.focused(cx)).as_ref()
        == Some(&stops.code_focus)
        || tab_until_focused(
            &mut visual,
            window,
            &mut tour.cx,
            "tab",
            &stops.code_focus,
            30,
        );
    assert!(
        reached_code_initially,
        "form_controls_tour: pressing Tab must reach the Code field",
    );

    // Tab forward from Code until Volume has focus.
    assert!(
        tab_until_focused(
            &mut visual,
            window,
            &mut tour.cx,
            "tab",
            &stops.volume_focus,
            20,
        ),
        "form_controls_tour: pressing Tab from Code must reach Volume",
    );

    let volume_quads = focused_border_quads_in(&mut visual, body);
    assert!(
        !volume_quads.is_empty(),
        "form_controls_tour: after Tabbing from Code to Volume in a {clipped_height} px window, Volume's focus ring must be painted inside the scroll viewport {body:?} (card bounds={:?}, volume_offset={:?})",
        bounds(&mut visual, "form-controls-tour-card"),
        stops.volume_offset,
    );
    let (volume_unclipped, volume_clipped) = volume_quads[0];
    assert!(
        volume_unclipped.top() >= body.top() - px(0.5)
            && volume_unclipped.bottom() <= body.bottom() + px(0.5)
            && approx(volume_clipped.size.height, volume_unclipped.size.height),
        "form_controls_tour: focused Volume bounds {volume_unclipped:?} (clipped {volume_clipped:?}) must lie fully inside scroll viewport {body:?}",
    );
    let card_at_volume = bounds(&mut visual, "form-controls-tour-card");
    assert!(
        card_at_volume.top() + stops.code_offset < body.top(),
        "form_controls_tour: when Volume is revealed at {clipped_height} px height, Code must have scrolled above viewport top ({:?} vs {:?})",
        card_at_volume.top() + stops.code_offset,
        body.top(),
    );

    // Shift-Tab back from Volume until Code has focus again, and verify Code is revealed inside viewport.
    assert!(
        tab_until_focused(
            &mut visual,
            window,
            &mut tour.cx,
            "shift-tab",
            &stops.code_focus,
            20,
        ),
        "form_controls_tour: pressing Shift-Tab from Volume must return to Code",
    );

    let code_quads = focused_border_quads_in(&mut visual, body);
    assert!(
        !code_quads.is_empty(),
        "form_controls_tour: after Shift-Tabbing back to Code in a {clipped_height} px window, Code's focused frame must be painted inside the scroll viewport {body:?} (card bounds={:?}, code_offset={:?})",
        bounds(&mut visual, "form-controls-tour-card"),
        stops.code_offset,
    );
    let (code_unclipped, code_clipped) = code_quads[0];
    assert!(
        code_unclipped.top() >= body.top() - px(0.5)
            && code_unclipped.bottom() <= body.bottom() + px(0.5)
            && approx(code_clipped.size.height, code_unclipped.size.height),
        "form_controls_tour: focused Code bounds {code_unclipped:?} (clipped {code_clipped:?}) must lie fully inside scroll viewport {body:?}",
    );
}

#[test]
fn form_controls_tour_focus_reveal_scrolls_focused_group_into_view() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let trace = RenderTrace::default();
    let mut tour = BootedTour::open(FORM_CONTROLS_TOUR, true, 16., 1400., 2400.);
    let window: AnyWindowHandle = tour.app.window().into();

    let stops = discover_form_controls_focus_stops(&mut tour);

    // Pick a window height where both "Numbers and sliders" (group-2) and "Text fields" (group-1)
    // fit completely in the scroll viewport, while the full card is much taller than the viewport.
    let group_viewport = stops.group_1_height.max(stops.group_2_height) + px(40.);
    let window_height = (stops.chrome_height + group_viewport).as_f32();
    tour.resize_and_draw(1400., window_height);

    let mut visual = tour.visual();
    let body = bounds(&mut visual, BODY);
    let card = bounds(&mut visual, "form-controls-tour-card");
    assert!(
        card.size.height > body.size.height + px(100.),
        "form_controls_tour: card ({:?}) must be taller than body viewport ({:?}) at {window_height} px window height",
        card.size.height,
        body.size.height,
    );
    assert!(
        stops.group_2_height <= body.size.height && stops.group_1_height <= body.size.height,
        "form_controls_tour: both group-1 ({:?}) and group-2 ({:?}) must fit inside body viewport ({:?})",
        stops.group_1_height,
        stops.group_2_height,
        body.size.height,
    );

    // Start from Code in "Text fields" (group-1) so "Numbers and sliders" (group-2) sits below the viewport.
    let reached_code_initially = visual.update(|window, cx| window.focused(cx)).as_ref()
        == Some(&stops.code_focus)
        || tab_until_focused(
            &mut visual,
            window,
            &mut tour.cx,
            "tab",
            &stops.code_focus,
            30,
        );
    assert!(
        reached_code_initially,
        "form_controls_tour: pressing Tab must reach the Code field",
    );
    let group_2_status_before = bounds(&mut visual, "form-controls-tour-group-2-status");
    assert!(
        group_2_status_before.bottom() > body.bottom() + px(0.5),
        "form_controls_tour: group-2 status ({group_2_status_before:?}) must start below viewport {body:?} before Tabbing to Volume",
    );

    // Tab down to Volume and adjust it with an arrow key.
    assert!(
        tab_until_focused(
            &mut visual,
            window,
            &mut tour.cx,
            "tab",
            &stops.volume_focus,
            20,
        ),
        "form_controls_tour: pressing Tab from Code must reach Volume",
    );
    press_key(&mut visual, "right");
    drop(visual);

    let after_volume_lines = tour.redraw_capturing(&trace);
    let numbers_heading_idx = after_volume_lines
        .iter()
        .position(|(text, _)| text == "Numbers and sliders")
        .expect("Numbers and sliders heading");
    let fixtures_heading_idx = after_volume_lines
        .iter()
        .enumerate()
        .skip(numbers_heading_idx + 1)
        .find(|(_, (text, _))| text == "State fixtures")
        .map(|(index, _)| index)
        .expect("State fixtures heading after Numbers and sliders");
    let volume_event_line = after_volume_lines[numbers_heading_idx..fixtures_heading_idx]
        .iter()
        .find(|(text, font_size)| {
            approx(*font_size, px(12.))
                && (text.starts_with("Volume committed:") || text.starts_with("Volume changed:"))
                && text.contains("51")
        });
    assert!(
        volume_event_line.is_some(),
        "form_controls_tour: pressing right on Volume must update group-2 status with the Volume event text (51); group-2 lines={:?}",
        &after_volume_lines[numbers_heading_idx..fixtures_heading_idx],
    );

    let mut visual = tour.visual();
    assert_eq!(
        visual.update(|window, cx| window.focused(cx)).as_ref(),
        Some(&stops.volume_focus),
        "form_controls_tour: Volume must keep keyboard focus after pressing right",
    );
    let volume_quads = focused_border_quads_in(&mut visual, body);
    assert!(
        !volume_quads.is_empty(),
        "form_controls_tour: focused Volume must paint its focus ring inside viewport {body:?}",
    );
    let (volume_unclipped, volume_clipped) = volume_quads[0];
    assert!(
        volume_unclipped.top() >= body.top() - px(0.5)
            && volume_unclipped.bottom() <= body.bottom() + px(0.5)
            && approx(volume_clipped.size.height, volume_unclipped.size.height),
        "form_controls_tour: focused Volume bounds {volume_unclipped:?} (clipped {volume_clipped:?}) must lie inside viewport {body:?}",
    );

    let group_2 = bounds(&mut visual, "form-controls-tour-group-2");
    let group_2_heading = bounds(&mut visual, "form-controls-tour-group-2-heading");
    let group_2_status = bounds(&mut visual, "form-controls-tour-group-2-status");
    assert!(
        contains_rect(body, group_2_status),
        "form_controls_tour: after Tabbing to Volume in a {window_height} px window where group-2 fits, form-controls-tour-group-2-status ({group_2_status:?}) must lie inside scroll viewport {body:?} (group-2={group_2:?})",
    );
    assert!(
        contains_rect(body, group_2_heading) && contains_rect(body, group_2),
        "form_controls_tour: after Tabbing to Volume in a {window_height} px window where group-2 fits, the whole Numbers and sliders group ({group_2:?}, heading={group_2_heading:?}, status={group_2_status:?}) must lie inside scroll viewport {body:?}",
    );

    let group_1_at_volume = bounds(&mut visual, "form-controls-tour-group-1");
    assert!(
        group_1_at_volume.top() < body.top(),
        "form_controls_tour: while Volume is revealed at {window_height} px height, group-1 ({group_1_at_volume:?}) must extend above viewport top ({:?}) so Shift-Tabbing back requires scrolling up",
        body.top(),
    );

    // Shift-Tab back to Code: the whole "Text fields" group (including its heading and status line)
    // must be scrolled into the viewport.
    assert!(
        tab_until_focused(
            &mut visual,
            window,
            &mut tour.cx,
            "shift-tab",
            &stops.code_focus,
            20,
        ),
        "form_controls_tour: pressing Shift-Tab from Volume must return to Code",
    );

    let code_quads = focused_border_quads_in(&mut visual, body);
    assert!(
        !code_quads.is_empty(),
        "form_controls_tour: after Shift-Tabbing back to Code in a {window_height} px window, Code's focused frame must be painted inside viewport {body:?}",
    );
    let (code_unclipped, code_clipped) = code_quads[0];
    assert!(
        code_unclipped.top() >= body.top() - px(0.5)
            && code_unclipped.bottom() <= body.bottom() + px(0.5)
            && approx(code_clipped.size.height, code_unclipped.size.height),
        "form_controls_tour: focused Code bounds {code_unclipped:?} (clipped {code_clipped:?}) must lie inside viewport {body:?}",
    );

    let group_1 = bounds(&mut visual, "form-controls-tour-group-1");
    let group_1_heading = bounds(&mut visual, "form-controls-tour-group-1-heading");
    let group_1_status = bounds(&mut visual, "form-controls-tour-group-1-status");
    assert!(
        contains_rect(body, group_1_status),
        "form_controls_tour: after Shift-Tabbing back to Code in a {window_height} px window where group-1 fits, form-controls-tour-group-1-status ({group_1_status:?}) must lie inside scroll viewport {body:?} (group-1={group_1:?})",
    );
    assert!(
        contains_rect(body, group_1_heading) && contains_rect(body, group_1),
        "form_controls_tour: after Shift-Tabbing back to Code in a {window_height} px window where group-1 fits, the whole Text fields group ({group_1:?}, heading={group_1_heading:?}, status={group_1_status:?}) must lie inside scroll viewport {body:?}",
    );
}

#[test]
fn form_controls_tour_status_line_sits_with_each_group() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let trace = RenderTrace::default();

    let mut baseline_tour = BootedTour::open(FORM_CONTROLS_TOUR, false, 16., 1400., 2400.);
    let baseline_lines = baseline_tour.redraw_capturing(&trace);

    let mut tour = BootedTour::open(FORM_CONTROLS_TOUR, true, 16., 1400., 2400.);
    let _ = tour.redraw_capturing(&trace);
    let render = trace.snapshot();
    let mut visual = tour.visual();

    let card = bounds(&mut visual, "form-controls-tour-card");
    let group_statuses = [
        (
            "form-controls-tour-group-0",
            "form-controls-tour-group-0-status",
        ),
        (
            "form-controls-tour-group-1",
            "form-controls-tour-group-1-status",
        ),
        (
            "form-controls-tour-group-2",
            "form-controls-tour-group-2-status",
        ),
        (
            "form-controls-tour-group-3",
            "form-controls-tour-group-3-status",
        ),
    ];
    for (group_sel, status_sel) in group_statuses {
        let group = bounds(&mut visual, group_sel);
        let status = visual.debug_bounds(status_sel).unwrap_or_else(|| {
            panic!("form_controls_tour: missing per-group status selector {status_sel} inside {group_sel}")
        });
        assert!(
            contains_rect(group, status),
            "form_controls_tour: {status_sel} {status:?} must sit inside {group_sel} {group:?}",
        );
    }
    assert!(
        render.status_lines >= group_statuses.len(),
        "form_controls_tour: each group must render its status with yard_ui::StatusLine (expected >= {}, got {})",
        group_statuses.len(),
        render.status_lines,
    );

    // No single trailing status line after the last group: only the card's 16 px bottom inset remains.
    let last_group = bounds(&mut visual, "form-controls-tour-group-3");
    assert!(
        approx(card.bottom() - last_group.bottom(), px(16.)),
        "form_controls_tour: card must not have a trailing status line after form-controls-tour-group-3; card.bottom={:?}, last_group.bottom={:?}",
        card.bottom(),
        last_group.bottom(),
    );

    // Toggle "Wrap lines" and verify the status inside "Choices" (group-0) updates, not after the last group.
    let wrap_lines = bounds(&mut visual, "form-controls-tour-row-item-0");
    visual.simulate_click(wrap_lines.center(), Modifiers::default());
    drop(visual);

    let after_lines = subtract_baseline(tour.redraw_capturing(&trace), &baseline_lines);
    let wrap_status_indices: Vec<usize> = after_lines
        .iter()
        .enumerate()
        .filter_map(|(index, (text, font_size))| {
            (approx(*font_size, px(12.)) && text.contains("Wrap lines")).then_some(index)
        })
        .collect();
    assert_eq!(
        wrap_status_indices.len(),
        1,
        "form_controls_tour: toggling Wrap lines must update only Choices' 12 px status line once; matched={:?}, lines={after_lines:?}",
        wrap_status_indices
            .iter()
            .map(|&i| &after_lines[i])
            .collect::<Vec<_>>(),
    );
    let choices_heading_idx = after_lines
        .iter()
        .position(|(text, _)| text == "Choices")
        .expect("Choices heading");
    let text_fields_heading_idx = after_lines
        .iter()
        .position(|(text, _)| text == "Text fields")
        .expect("Text fields heading");
    assert!(
        wrap_status_indices[0] > choices_heading_idx
            && wrap_status_indices[0] < text_fields_heading_idx,
        "form_controls_tour: updated Wrap lines status must sit inside the Choices group (between Choices@{choices_heading_idx} and Text fields@{text_fields_heading_idx}), got index {}; lines={after_lines:?}",
        wrap_status_indices[0],
    );
}

#[test]
fn form_controls_tour_labelless_switch_is_in_state_fixtures() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let trace = RenderTrace::default();

    let mut baseline_tour = BootedTour::open(FORM_CONTROLS_TOUR, false, 16., 1400., 2400.);
    let baseline_lines = baseline_tour.redraw_capturing(&trace);

    let mut tour = BootedTour::open(FORM_CONTROLS_TOUR, true, 16., 1400., 2400.);
    let card_lines = subtract_baseline(tour.redraw_capturing(&trace), &baseline_lines);
    let mut visual = tour.visual();

    let choices_group = bounds(&mut visual, "form-controls-tour-group-0");
    let fixtures_group = bounds(&mut visual, "form-controls-tour-group-3");
    let show_whitespace = bounds(&mut visual, "tour-switch-0");
    let notifications = bounds(&mut visual, "tour-switch-1");

    assert!(
        contains_rect(choices_group, show_whitespace),
        "form_controls_tour: labelled Show whitespace switch (tour-switch-0 {show_whitespace:?}) must sit in Choices ({choices_group:?})",
    );
    assert!(
        contains_rect(fixtures_group, notifications),
        "form_controls_tour: label-less Notifications switch (tour-switch-1 {notifications:?}) must sit inside State fixtures ({fixtures_group:?}), not next to Show whitespace ({show_whitespace:?})",
    );
    assert!(
        !contains_rect(choices_group, notifications),
        "form_controls_tour: label-less Notifications switch must not sit in Choices ({choices_group:?})",
    );
    assert!(
        !card_lines.iter().any(|(text, _)| text == "Notifications"),
        "form_controls_tour: Notifications fixture must remain shown without a visible label; lines={card_lines:?}",
    );
}
