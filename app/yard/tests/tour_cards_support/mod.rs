#![allow(dead_code)]

#[path = "../../../../crates/yard_ui/tests/support/quads.rs"]
pub(super) mod quads;

#[path = "../window_bars_support/mod.rs"]
pub mod window_bars_support;

#[path = "../tour_tabs_support/driver.rs"]
pub mod driver;
#[allow(unused_imports)]
pub use driver::{instrument_extensions, instrument_initializer};

use gpui::{
    AnyWindowHandle, App, Background, Bounds, Element, FocusHandle, Hsla, IntoElement, Menu,
    Pixels, Quad, RenderOnce, TestAppContext, VisualTestContext,
    accesskit::{Node, Role},
    px,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex, MutexGuard},
};
use window_bars_support::{BODY, TextRecorder, bounds, draw, resize};
use yard_product::Product;
use yard_test::{TestApp, press_key};
use yard_ui::{
    A11yPreferences, ButtonSize, HeadlineSize, SectionHeader, Space, TextColor,
    set_system_a11y_preferences_for_test,
};

pub const ALL_TOUR_ENV_VARS: &[&str] = &[
    "WINDOWS_FORCED_COLORS_TOUR",
    "CONTEXT_MENU_TOUR",
    "APP_MENU_BAR_TOUR",
    "FORM_CONTROLS_TOUR",
    "A11Y_PREFS_TOUR",
    "A11Y_TOUR",
    "AUTOSTART_TOUR",
    "MANAGED_CONFIG_TOUR",
    "CACHE_TOUR",
    "CLOSE_TOUR",
    "COLORS_TOUR",
    "DATA_TOUR",
    "DATA_TABLE_TOUR",
    "DATE_PICKERS_TOUR",
    "DOCK_TASKBAR_TOUR",
    "DOCUMENTS_TOUR",
    "EXTERNAL_OPEN_TOUR",
    "FILE_DIALOG_TOUR",
    "GLOBAL_SHORTCUTS_TOUR",
    "HTTP_TOUR",
    "I18N_TOUR",
    "ICONS_TOUR",
    "ICON_SET_TOUR",
    "IMAGES_TOUR",
    "KEYBOARD_LAYOUT_TOUR",
    "KEYBOARD_NAV_TOUR",
    "KEYS_TOUR",
    "LAYOUT_TOUR",
    "LOCALE_FORMATS_TOUR",
    "MARKDOWN_TOUR",
    "NOTIFICATION_TOUR",
    "PRINTING_TOUR",
    "RICH_TEXT_TOUR",
    "SECRETS_TOUR",
    "SETTINGS_TOUR",
    "SPELLCHECK_TOUR",
    "SYSTEM_EVENTS_TOUR",
    "TEXT_AREA_TOUR",
    "THEME_TOUR",
    "THEMES_TOUR",
    "TOGGLE_TOUR",
    "TRAY_TOUR",
    "TREE_VIEW_TOUR",
    "UNDO_STACK_TOUR",
    "VIRTUAL_LIST_TOUR",
    "WEBSOCKET_TOUR",
    "WINDOW_BARS_TOUR",
    "WINDOW_OPTIONS_TOUR",
    "WINDOW_TOUR",
    "BACKGROUND_JOBS_TOUR",
    "FILE_OPEN_TOUR",
    "LIFECYCLE_TOUR",
    "LOG_TOUR",
    "MIGRATE_TOUR",
    "SETTINGS_EDITOR_TOUR",
];

// Serializes env-var mutation and tracing capture across every test in each binary
// so no thread hits yard_ui tracing callsites without the active subscriber.
static TEST_LOCK: Mutex<()> = Mutex::new(());

pub fn lock_tests() -> MutexGuard<'static, ()> {
    TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

static SELECTORS: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());

fn intern_selector(selector: String) -> &'static str {
    let mut set = SELECTORS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(&existing) = set.get(selector.as_str()) {
        return existing;
    }
    let leaked: &'static str = Box::leak(selector.into_boxed_str());
    set.insert(leaked);
    leaked
}

pub struct EnvGuard {
    extra: Vec<&'static str>,
}

impl EnvGuard {
    pub fn set(enabled: Option<(&str, &str)>) -> Self {
        Self::set_with_extra(enabled, &[])
    }

    pub fn set_with_extra(
        enabled: Option<(&str, &str)>,
        extra: &[(&'static str, &'static str)],
    ) -> Self {
        for &var in ALL_TOUR_ENV_VARS {
            // SAFETY: every test in this binary holds TEST_LOCK while mutating tour env vars.
            unsafe { std::env::remove_var(var) };
        }
        if let Some((var, value)) = enabled {
            // SAFETY: every test in this binary holds TEST_LOCK while mutating tour env vars.
            unsafe { std::env::set_var(var, value) };
        }
        let mut keys = Vec::with_capacity(extra.len());
        for &(var, value) in extra {
            // SAFETY: every test in this binary holds TEST_LOCK while mutating tour env vars.
            unsafe { std::env::set_var(var, value) };
            keys.push(var);
        }
        Self { extra: keys }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        for &var in ALL_TOUR_ENV_VARS {
            // SAFETY: every test in this binary holds TEST_LOCK while mutating tour env vars.
            unsafe { std::env::remove_var(var) };
        }
        for var in &self.extra {
            // SAFETY: every test in this binary holds TEST_LOCK while mutating tour env vars.
            unsafe { std::env::remove_var(var) };
        }
    }
}

pub fn no_menus(_: &Product, _: &App) -> Vec<Menu> {
    Vec::new()
}

#[derive(Clone, Copy)]
pub struct TourSpec {
    pub name: &'static str,
    pub card_prefix: &'static str,
    pub env_var: &'static str,
    pub env_value: &'static str,
    pub extensions: &'static [(&'static str, yard_app::Init)],
    pub after_boot: Option<fn(&mut BootedTour)>,
    pub region_candidates: &'static [&'static str],
    pub min_groups: usize,
    pub expects_status: bool,
    pub expects_buttons: bool,
    pub expects_neighbour_pair: bool,
    pub control_selectors: &'static [&'static str],
    pub extra_child_selectors: &'static [&'static str],
    pub non_card_texts: &'static [&'static str],
    pub non_card_button_ids: &'static [&'static str],
    pub non_card_small_default_labels: usize,
    pub expected_titles: &'static [&'static str],
}

impl TourSpec {
    pub const fn simple(
        name: &'static str,
        card_prefix: &'static str,
        env_var: &'static str,
        env_value: &'static str,
        extensions: &'static [(&'static str, yard_app::Init)],
    ) -> Self {
        Self {
            name,
            card_prefix,
            env_var,
            env_value,
            extensions,
            after_boot: None,
            region_candidates: &[],
            min_groups: 1,
            expects_status: true,
            expects_buttons: true,
            expects_neighbour_pair: true,
            control_selectors: &[],
            extra_child_selectors: &[],
            non_card_texts: &[],
            non_card_button_ids: &[],
            non_card_small_default_labels: 0,
            expected_titles: &[],
        }
    }

    pub const fn with_after_boot(mut self, hook: fn(&mut BootedTour)) -> Self {
        self.after_boot = Some(hook);
        self
    }

    pub const fn with_regions(mut self, regions: &'static [&'static str]) -> Self {
        self.region_candidates = regions;
        self
    }

    pub const fn min_groups(mut self, min_groups: usize) -> Self {
        self.min_groups = min_groups;
        self
    }

    pub const fn without_status(mut self) -> Self {
        self.expects_status = false;
        self
    }

    pub const fn without_buttons(mut self) -> Self {
        self.expects_buttons = false;
        self.expects_neighbour_pair = false;
        self
    }

    pub const fn single_control(mut self) -> Self {
        self.expects_neighbour_pair = false;
        self
    }

    pub const fn with_control_selectors(mut self, selectors: &'static [&'static str]) -> Self {
        self.control_selectors = selectors;
        self
    }

    pub const fn with_extra_children(mut self, selectors: &'static [&'static str]) -> Self {
        self.extra_child_selectors = selectors;
        self
    }

    pub const fn with_non_card_texts(mut self, texts: &'static [&'static str]) -> Self {
        self.non_card_texts = texts;
        self
    }

    pub const fn with_non_card_buttons(mut self, ids: &'static [&'static str]) -> Self {
        self.non_card_button_ids = ids;
        self
    }

    pub const fn with_bar_small_labels(mut self, count: usize) -> Self {
        self.non_card_small_default_labels = count;
        self
    }

    pub const fn with_expected_titles(mut self, titles: &'static [&'static str]) -> Self {
        self.expected_titles = titles;
        self
    }

    pub fn card_selector(&self) -> &'static str {
        intern_selector(format!("{}-card", self.card_prefix))
    }

    pub fn title_selector(&self) -> &'static str {
        intern_selector(format!("{}-title", self.card_prefix))
    }

    pub fn group_selector(&self, index: usize) -> &'static str {
        intern_selector(format!("{}-group-{index}", self.card_prefix))
    }

    pub fn heading_selector(&self, index: usize) -> &'static str {
        intern_selector(format!("{}-group-{index}-heading", self.card_prefix))
    }

    pub fn status_selector(&self, index: usize) -> &'static str {
        intern_selector(format!("{}-group-{index}-status", self.card_prefix))
    }

    pub fn row_item_selector(&self, index: usize) -> &'static str {
        intern_selector(format!("{}-row-item-{index}", self.card_prefix))
    }
}

#[derive(Default, Clone)]
pub struct CapturedRender {
    pub cards: usize,
    pub status_lines: usize,
    pub dividers: usize,
    pub headlines: Vec<String>,
    pub labels: Vec<(String, String)>,
    pub buttons: Vec<(String, String)>,
}

#[derive(Clone, Default)]
pub struct RenderTrace(Arc<Mutex<CapturedRender>>);

impl RenderTrace {
    pub fn clear(&self) {
        *self.0.lock().unwrap() = CapturedRender::default();
    }

    pub fn snapshot(&self) -> CapturedRender {
        self.0.lock().unwrap().clone()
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
            || target == "yard_ui::divider"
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
            direction: String,
        }

        impl tracing::field::Visit for Fields {
            fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                match field.name() {
                    "message" => self.message = value.to_owned(),
                    "id" => self.id = value.to_owned(),
                    "size" => self.size = value.to_owned(),
                    "color" => self.color = value.to_owned(),
                    "style" => self.style = value.to_owned(),
                    "direction" => self.direction = value.to_owned(),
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
                    "direction" => self.direction = trimmed,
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
            "yard_ui::divider"
                if fields.message == "rendering divider" && fields.direction == "Horizontal" =>
            {
                captured.dividers += 1;
            }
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

pub struct BootedTour {
    pub cx: TestAppContext,
    pub app: TestApp,
    pub text: Arc<TextRecorder>,
}

impl BootedTour {
    pub fn open_custom(
        extensions: &[(&'static str, yard_app::Init)],
        env: Option<(&str, &str)>,
        extra_env: &[(&'static str, &'static str)],
        font_size: f32,
        width: f32,
        height: f32,
    ) -> Self {
        let _env = EnvGuard::set_with_extra(env, extra_env);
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
        let mut builder = TestApp::builder()
            .application(yard::startup::application())
            .menus(no_menus)
            .settings(json!({
                "theme": {
                    "ui_font_size": font_size,
                    "ui_density": "default",
                    "mode": "dark"
                },
                "accessibility": {
                    "scale_text": false
                }
            }));
        for (ext_name, init) in instrument_extensions(extensions) {
            builder = builder.extension(ext_name, init);
        }
        let app = builder.boot(&mut cx);
        if let Some((variable, _)) = env {
            let name = if variable == "CLIPBOARD_TOUR" {
                "clipboard_dnd_tour".to_owned()
            } else {
                variable.to_ascii_lowercase()
            };
            // Own-window fixtures keep their variable-driven roots. A page fixture
            // registers at init; selecting its page is now what constructs its card.
            if extensions.iter().any(|(n, _)| *n == name)
                && !matches!(
                    name.as_str(),
                    "layout_tour"
                        | "keys_tour"
                        | "toggle_tour"
                        | "app_menu_bar_tour"
                        | "window_bars_tour"
                        | "lifecycle_tour"
                        | "log_tour"
                        | "migrate_tour"
                        | "managed_config_tour"
                        | "file_open_tour"
                        | "settings_editor_tour"
                )
            {
                open_tour_page(&app, &mut cx, &name);
            }
        }
        assert_eq!(
            cx.read(yard_ui::ui_font_size),
            px(font_size),
            "ui_font_size must match configured {font_size}",
        );
        let window: AnyWindowHandle = app.window().into();
        resize(window, &mut cx, width, height);
        Self { cx, app, text }
    }

    pub fn open_with_env(
        spec: TourSpec,
        env_value: Option<&str>,
        font_size: f32,
        width: f32,
        height: f32,
    ) -> Self {
        let mut booted = Self::open_custom(
            spec.extensions,
            env_value.map(|val| (spec.env_var, val)),
            &[],
            font_size,
            width,
            height,
        );
        if env_value.is_some()
            && let Some(hook) = spec.after_boot
        {
            hook(&mut booted);
        }
        booted
    }

    pub fn open(spec: TourSpec, enabled: bool, font_size: f32, width: f32, height: f32) -> Self {
        Self::open_with_env(
            spec,
            enabled.then_some(spec.env_value),
            font_size,
            width,
            height,
        )
    }

    pub fn visual(&self) -> VisualTestContext {
        self.app.visual(&self.cx)
    }

    pub fn redraw(&mut self) {
        let window: AnyWindowHandle = self.app.window().into();
        draw(window, &mut self.cx);
    }

    pub fn shaped_lines(&mut self) -> Vec<String> {
        self.text.lines.lock().unwrap().clear();
        self.text.sized.lock().unwrap().clear();
        self.cx
            .read(|cx| cx.text_system().add_fonts(vec![]).unwrap());
        self.redraw();
        self.text.lines.lock().unwrap().clone()
    }

    pub fn redraw_capturing(&mut self, trace: &RenderTrace) -> Vec<(String, Pixels)> {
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

    pub fn resize_and_draw(&mut self, width: f32, height: f32) {
        let window: AnyWindowHandle = self.app.window().into();
        resize(window, &mut self.cx, width, height);
    }

    /// Tabs forward `steps` times (activating the window first) and presses Enter.
    pub fn activate_nth_tab_stop(&mut self, index: usize) {
        let window: AnyWindowHandle = self.app.window().into();
        let mut visual = self.visual();
        visual.update(|window, _| window.activate_window());
        for _ in 0..=index {
            press_key(&mut visual, "tab");
            draw(window, &mut self.cx);
        }
        press_key(&mut visual, "enter");
        drop(visual);
        draw(window, &mut self.cx);
    }

    /// Tabs until a default-height (`22 px`) button focus ring appears inside `within`
    /// at index `button_index` among such stops, then presses Enter.
    pub fn activate_nth_button_in(&mut self, within: Bounds<Pixels>, button_index: usize) {
        let window: AnyWindowHandle = self.app.window().into();
        let mut visual = self.visual();
        visual.update(|window, cx| {
            window.blur(cx);
            window.activate_window();
        });
        draw(window, &mut self.cx);
        let blurred_baseline: Vec<Bounds<Pixels>> = focused_border_quads_in(&mut visual, within)
            .into_iter()
            .map(|(rect, _)| relative_rect(rect, within))
            .collect();
        let expected_h = ButtonSize::Default.rems().to_pixels(px(16.));
        let mut seen_handles: Vec<FocusHandle> = Vec::new();
        let mut matched = 0usize;
        for _ in 0..40 {
            press_key(&mut visual, "tab");
            draw(window, &mut self.cx);
            let Some(handle) = visual.update(|window, cx| window.focused(cx)) else {
                continue;
            };
            if seen_handles.contains(&handle) {
                break;
            }
            seen_handles.push(handle);
            let rings = exclude_baseline_quads(
                focused_border_quads_in(&mut visual, within),
                within,
                &blurred_baseline,
            );
            if rings
                .iter()
                .any(|(rect, _)| approx(rect.size.height, expected_h))
            {
                if matched == button_index {
                    press_key(&mut visual, "enter");
                    drop(visual);
                    draw(window, &mut self.cx);
                    return;
                }
                matched += 1;
            }
        }
        panic!("could not find button focus stop #{button_index} inside {within:?}");
    }
}

/// Select a registered tour through the public page API in isolated card fixtures.
pub fn open_tour_page(app: &TestApp, cx: &mut TestAppContext, name: &str) {
    driver::open_page(app.window().into(), cx, name);
    app.draw(cx);
    if name == "windows_forced_colors_tour" {
        apply_forced_colors_case(app.window().into(), cx);
    }
}

/// Isolated fixtures do not load the dev tour list, so reproduce its variable
/// selection through the public page API after initialization has completed.
pub fn open_requested_tour_pages(window: AnyWindowHandle, cx: &mut TestAppContext) {
    for variable in ALL_TOUR_ENV_VARS {
        if std::env::var_os(variable).is_none() {
            continue;
        }
        let name = if *variable == "CLIPBOARD_TOUR" {
            "clipboard_dnd_tour".into()
        } else {
            variable.to_ascii_lowercase()
        };
        if matches!(
            name.as_str(),
            "layout_tour"
                | "keys_tour"
                | "toggle_tour"
                | "app_menu_bar_tour"
                | "window_bars_tour"
                | "lifecycle_tour"
                | "log_tour"
                | "migrate_tour"
                | "managed_config_tour"
                | "file_open_tour"
                | "settings_editor_tour"
        ) {
            continue;
        }
        driver::open_page(window, cx, &name);
        if name == "windows_forced_colors_tour" {
            apply_forced_colors_case(window, cx);
        }
    }
    draw(window, cx);
}

fn apply_forced_colors_case(window: AnyWindowHandle, cx: &mut TestAppContext) {
    let case = std::env::var("WINDOWS_FORCED_COLORS_TOUR").unwrap_or_default();
    if !matches!(
        case.as_str(),
        "aquatic" | "desert" | "dusk" | "night-sky" | "custom" | "transition" | "unavailable"
    ) {
        return;
    }
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.update(yard_ui::debug_enable_production_a11y);
    draw(window, cx);
    let frames = visual.update(yard_ui::debug_take_production_a11y_updates);
    let rect = frames
        .last()
        .expect("case AccessKit frame")
        .nodes
        .iter()
        .find(|(_, n)| n.role() == gpui::Role::Tab && n.label() == Some(case.as_str()))
        .and_then(|(_, n)| n.bounds())
        .expect("fixed palette must be applied by its case button");
    let scale = visual.update(|window, _| window.scale_factor()) as f64;
    visual.simulate_click(
        gpui::point(
            px(((rect.x0 + rect.x1) / 2. / scale) as f32),
            px(((rect.y0 + rect.y1) / 2. / scale) as f32),
        ),
        Default::default(),
    );
    draw(window, cx);
}

pub fn subtract_baseline(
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

pub fn subtract_baseline_labels(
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

pub fn approx(actual: Pixels, expected: Pixels) -> bool {
    (actual - expected).abs() <= px(0.5)
}

pub fn same_rect(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    approx(a.left(), b.left())
        && approx(a.top(), b.top())
        && approx(a.right(), b.right())
        && approx(a.bottom(), b.bottom())
}

pub fn contains_rect(outer: Bounds<Pixels>, inner: Bounds<Pixels>) -> bool {
    inner.left() >= outer.left() - px(0.5)
        && inner.right() <= outer.right() + px(0.5)
        && inner.top() >= outer.top() - px(0.5)
        && inner.bottom() <= outer.bottom() + px(0.5)
}

pub fn one_px_border_quads_in(
    visual: &mut VisualTestContext,
    within: Bounds<Pixels>,
    expected_color: Hsla,
) -> Vec<Bounds<Pixels>> {
    visual.update(|window, _| {
        let scale = window.scale_factor();
        let to_px = |value: gpui::ScaledPixels| px(value.as_f32() / scale);
        quads::reconstruct_quads(&window.painted_quads())
            .into_iter()
            .filter_map(|quad| {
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
                (rect.size.width > px(0.)
                    && rect.size.height > px(0.)
                    && contains_rect(within.dilate(px(1.)), rect))
                .then_some(rect)
            })
            .collect()
    })
}

pub fn verify_no_card_fill(
    name: &str,
    card_sel: &str,
    visual: &mut VisualTestContext,
    card: Bounds<Pixels>,
) {
    let card_fills: Vec<(Bounds<Pixels>, Background)> = visual.update(|window, _| {
        let scale = window.scale_factor();
        let to_px = |value: gpui::ScaledPixels| px(value.as_f32() / scale);
        quads::reconstruct_quads(&window.painted_quads())
            .into_iter()
            .filter_map(|quad| {
                let has_fill = quad.background.as_solid().is_none_or(|color| color.a > 0.);
                if !has_fill {
                    return None;
                }
                let rect = Bounds::new(quad.bounds.origin.map(to_px), quad.bounds.size.map(to_px));
                same_rect(rect, card).then_some((rect, quad.background))
            })
            .collect()
    });
    assert!(
        card_fills.is_empty(),
        "{name}: {card_sel} must paint no background fill (any fill demo belongs to a labelled fixture group, not the card); found {card_fills:?}",
    );
}

pub fn verify_text_entries_framed(
    name: &str,
    visual: &mut VisualTestContext,
    window: AnyWindowHandle,
    cx: &mut TestAppContext,
    card: Bounds<Pixels>,
) {
    let (border, border_focused) = visual.update(|_, cx| {
        (
            yard_ui::color("border", cx).expect("border color"),
            yard_ui::color("border_focused", cx).expect("border_focused color"),
        )
    });

    visual.update(|window, cx| window.blur(cx));
    draw(window, cx);
    let unfocused_frames = one_px_border_quads_in(visual, card, border);
    let has_text_area_selector = visual
        .debug_bounds("yard-text-area")
        .is_some_and(|rect| contains_rect(card, rect));

    visual.update(|window, _| window.activate_window());
    draw(window, cx);

    let mut seen_handles: Vec<FocusHandle> = Vec::new();
    let mut visited_text_areas = 0usize;

    for step in 0..60 {
        press_key(visual, "tab");
        draw(window, cx);
        let Some(handle) = visual.update(|window, cx| window.focused(cx)) else {
            continue;
        };
        if seen_handles.contains(&handle) {
            break;
        }
        seen_handles.push(handle);

        let (is_text_input, is_text_area) = visual.update(|window, _| {
            let stack = window.context_stack();
            let text_input = stack
                .iter()
                .any(|ctx| ctx.primary().is_some_and(|entry| entry.key == "TextInput"));
            let text_area = stack
                .iter()
                .any(|ctx| ctx.primary().is_some_and(|entry| entry.key == "TextArea"));
            (text_input, text_area)
        });
        if !is_text_input && !is_text_area {
            continue;
        }
        if is_text_area {
            visited_text_areas += 1;
        }
        let kind = if is_text_area {
            "TextArea"
        } else {
            "TextInput"
        };

        let focused_1px = one_px_border_quads_in(visual, card, border_focused);
        let all_focused = focused_border_quads_in(visual, card);
        assert!(
            !focused_1px.is_empty(),
            "{name}: {kind} (tab stop #{step}) inside card must sit inside the shared 1 px field frame (`border_focused` when focused); found no 1 px focused border quad inside {card:?} (all focused border quads: {all_focused:?})",
        );
        assert!(
            focused_1px
                .iter()
                .any(|frame| unfocused_frames.iter().any(|u| same_rect(*u, *frame))),
            "{name}: {kind} (tab stop #{step}) must draw a 1 px `border` frame when unfocused at the same bounds as its focused 1 px frame {focused_1px:?}; unfocused 1 px border quads in card: {unfocused_frames:?}",
        );
        if is_text_input {
            let field_box = visual.debug_bounds("text-field-box");
            assert!(
                field_box.is_some_and(|rect| contains_rect(card, rect)),
                "{name}: TextInput (tab stop #{step}) must use yard_ui::TextField's shared frame (selector `text-field-box`) inside card {card:?}; got {field_box:?}",
            );
        }
    }

    if has_text_area_selector {
        assert!(
            visited_text_areas >= 1,
            "{name}: card draws `yard-text-area` but Tab traversal visited no TextArea stop",
        );
    }

    visual.update(|window, cx| window.blur(cx));
    draw(window, cx);
}

pub fn tab_until_focused(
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

fn relative_rect(rect: Bounds<Pixels>, reference: Bounds<Pixels>) -> Bounds<Pixels> {
    Bounds::new(rect.origin - reference.origin, rect.size)
}

fn exclude_baseline_quads(
    quads: Vec<(Bounds<Pixels>, Bounds<Pixels>)>,
    reference: Bounds<Pixels>,
    baseline: &[Bounds<Pixels>],
) -> Vec<(Bounds<Pixels>, Bounds<Pixels>)> {
    if baseline.is_empty() {
        return quads;
    }
    quads
        .into_iter()
        .filter(|(rect, _)| {
            let rel = relative_rect(*rect, reference);
            !baseline.iter().any(|base| same_rect(*base, rel))
        })
        .collect()
}

fn union_quad_pair(
    quads: &[(Bounds<Pixels>, Bounds<Pixels>)],
) -> Option<(Bounds<Pixels>, Bounds<Pixels>)> {
    let mut iter = quads.iter().copied();
    let (mut unclipped, mut clipped) = iter.next()?;
    for (u, c) in iter {
        unclipped = unclipped.union(&u);
        if c.size.width > px(0.) && c.size.height > px(0.) {
            clipped = if clipped.size.width > px(0.) && clipped.size.height > px(0.) {
                clipped.union(&c)
            } else {
                c
            };
        }
    }
    Some((unclipped, clipped))
}

fn union_quads_in_group(
    quads: &[(Bounds<Pixels>, Bounds<Pixels>)],
    group_rect: Bounds<Pixels>,
) -> Option<(Bounds<Pixels>, Bounds<Pixels>)> {
    let in_group: Vec<_> = quads
        .iter()
        .copied()
        .filter(|(unclipped, _)| contains_rect(group_rect, *unclipped))
        .collect();
    union_quad_pair(&in_group)
}

fn focused_stop_in_groups(
    quads: &[(Bounds<Pixels>, Bounds<Pixels>)],
    groups: &[Bounds<Pixels>],
) -> Option<(usize, Bounds<Pixels>, Bounds<Pixels>)> {
    let mut matched: Option<(usize, Bounds<Pixels>, Bounds<Pixels>)> = None;
    for (group_idx, &group_rect) in groups.iter().enumerate() {
        if let Some((unclipped, clipped)) = union_quads_in_group(quads, group_rect) {
            if matched.is_some() {
                return None;
            }
            matched = Some((group_idx, unclipped, clipped));
        }
    }
    matched
}

#[derive(Clone)]
struct CardFocusStop {
    handle: FocusHandle,
    group_idx: usize,
    offset_bottom: Pixels,
    height: Pixels,
}

pub fn verify_keyboard_reveal_in_overflowing_card(
    name: &str,
    card_sel: &'static str,
    group_selectors: &[(&'static str, &'static str, Option<&'static str>)],
    region_candidates: &'static [&'static str],
    expects_interactive: bool,
    tour: &mut BootedTour,
) {
    let window: AnyWindowHandle = tour.app.window().into();
    tour.resize_and_draw(1400., 2400.);
    let mut visual = tour.visual();
    visual.update(|window, cx| window.blur(cx));
    draw(window, &mut tour.cx);

    let body_tall = bounds(&mut visual, BODY);
    let card_tall = bounds(&mut visual, card_sel);
    if card_tall.size.height <= px(480.) {
        return;
    }

    let resolve = |cx: &TestAppContext, body: Bounds<Pixels>, card: Bounds<Pixels>| {
        for &node in region_candidates {
            if let Some(rect) = cx.read(|cx| yard_shell::node_bounds(cx, node))
                && card.center().x >= rect.left() - px(1.)
                && card.center().x <= rect.right() + px(1.)
            {
                return rect;
            }
        }
        // Cases (32px) and its 8px gap reserve space above the card scroller.
        let cases = format!("tour-cases:{name}");
        let mut visual = VisualTestContext::from_window(window, cx);
        if let Some(tabs) = visual.debug_bounds(Box::leak(cases.into_boxed_str())) {
            let top = tabs.bottom() + px(8.);
            return Bounds::new(
                gpui::point(body.left(), top),
                gpui::size(body.size.width, body.bottom() - top),
            );
        }
        body
    };
    let region_tall = resolve(&tour.cx, body_tall, card_tall);
    let chrome_height = px(2400.) - region_tall.size.height;
    let groups_tall: Vec<Bounds<Pixels>> = group_selectors
        .iter()
        .map(|&(group_sel, _, _)| bounds(&mut visual, group_sel))
        .collect();
    let blurred_baseline: Vec<Bounds<Pixels>> = focused_border_quads_in(&mut visual, card_tall)
        .into_iter()
        .map(|(rect, _)| relative_rect(rect, card_tall))
        .collect();

    visual.update(|window, _| window.activate_window());
    draw(window, &mut tour.cx);

    let mut seen_handles: Vec<FocusHandle> = Vec::new();
    let mut stops: Vec<CardFocusStop> = Vec::new();
    for _ in 0..60 {
        press_key(&mut visual, "tab");
        draw(window, &mut tour.cx);
        let Some(handle) = visual.update(|window, cx| window.focused(cx)) else {
            continue;
        };
        if seen_handles.contains(&handle) {
            break;
        }
        seen_handles.push(handle.clone());
        let quads = exclude_baseline_quads(
            focused_border_quads_in(&mut visual, card_tall),
            card_tall,
            &blurred_baseline,
        );
        if let Some((group_idx, stop_rect, _)) = focused_stop_in_groups(&quads, &groups_tall) {
            stops.push(CardFocusStop {
                handle,
                group_idx,
                offset_bottom: stop_rect.bottom() - card_tall.top(),
                height: stop_rect.size.height,
            });
        }
    }

    if stops.is_empty() {
        assert!(
            !expects_interactive,
            "{name}: overflowing card ({:?} tall) must expose keyboard focus stops inside its groups",
            card_tall.size.height,
        );
        visual.update(|window, cx| window.blur(cx));
        draw(window, &mut tour.cx);
        return;
    }

    // 1. Short-viewport whole-group reveal: viewport shorter than the card, tall enough for
    //    the target stop's group, with that stop starting below the fold.
    let whole_group_candidate = stops.iter().rev().find_map(|stop| {
        let group_rect = groups_tall[stop.group_idx];
        let min_vp = group_rect.size.height + px(24.);
        let max_vp = (card_tall.size.height - px(24.)).min(stop.offset_bottom - px(8.));
        (min_vp <= max_vp).then(|| (stop.clone(), min_vp.min(px(480.)).min(max_vp)))
    });
    if let Some((target, vp_height)) = whole_group_candidate {
        visual.update(|window, cx| window.blur(cx));
        draw(window, &mut tour.cx);
        drop(visual);

        let window_height = (chrome_height + vp_height).as_f32();
        tour.resize_and_draw(1400., window_height);
        let mut visual = tour.visual();
        let short_body = bounds(&mut visual, BODY);
        let short_card = bounds(&mut visual, card_sel);
        let short_region = resolve(&tour.cx, short_body, short_card);
        let (group_sel, heading_sel, status_sel) = group_selectors[target.group_idx];
        let group_before = bounds(&mut visual, group_sel);
        assert!(
            short_card.size.height > short_region.size.height + px(16.),
            "{name}: short-viewport case must overflow card ({:?} vs viewport {:?})",
            short_card.size.height,
            short_region.size.height,
        );
        assert!(
            group_before.bottom() > short_region.bottom() + px(0.5),
            "{name}: {group_sel} ({group_before:?}) must start below the fold of viewport {short_region:?} before Tabbing",
        );

        visual.update(|window, _| window.activate_window());
        assert!(
            tab_until_focused(&mut visual, window, &mut tour.cx, "tab", &target.handle, 60),
            "{name}: pressing Tab in a {window_height} px window must reach target focus stop in {group_sel}",
        );

        let short_card_after = bounds(&mut visual, card_sel);
        let group_after = bounds(&mut visual, group_sel);
        let focused_quads = exclude_baseline_quads(
            focused_border_quads_in(&mut visual, short_region),
            short_card_after,
            &blurred_baseline,
        );
        let (unclipped, clipped) = union_quads_in_group(&focused_quads, group_after)
            .unwrap_or_else(|| {
                panic!(
                    "{name}: after Tabbing to a control below the fold in {group_sel} at {window_height} px height, its focus border must be painted inside viewport {short_region:?} and group {group_after:?}",
                )
            });
        assert!(
            unclipped.top() >= short_region.top() - px(0.5)
                && unclipped.bottom() <= short_region.bottom() + px(0.5)
                && approx(clipped.size.height, unclipped.size.height),
            "{name}: focused control {unclipped:?} (clipped {clipped:?}) in {group_sel} must lie fully inside viewport {short_region:?}",
        );

        let heading_after = bounds(&mut visual, heading_sel);
        assert!(
            contains_rect(short_region, heading_after) && contains_rect(short_region, group_after),
            "{name}: Tabbing to a control below the fold in {group_sel} at {window_height} px height (where {group_sel} fits) must reveal the whole group ({group_after:?}, heading={heading_after:?}) inside viewport {short_region:?}",
        );
        if let Some(status_sel) = status_sel {
            let status_after = bounds(&mut visual, status_sel);
            assert!(
                contains_rect(short_region, status_after),
                "{name}: Tabbing to a control in {group_sel} at {window_height} px height must also reveal {status_sel} ({status_after:?}) inside viewport {short_region:?}",
            );
        }
        drop(visual);
    } else {
        drop(visual);
    }

    // 2. Control-only fallback: viewport shorter than the target stop's group, taller than
    //    the focused control itself, with the control starting below the fold.
    tour.resize_and_draw(1400., 2400.);
    let mut visual = tour.visual();
    visual.update(|window, cx| window.blur(cx));
    draw(window, &mut tour.cx);
    drop(visual);

    let fallback_candidate = stops.iter().rev().find_map(|stop| {
        let group_rect = groups_tall[stop.group_idx];
        let min_vp = stop.height + px(24.);
        let max_vp = (group_rect.size.height - px(16.))
            .min(stop.offset_bottom - px(8.))
            .min(px(480.));
        (min_vp <= max_vp).then(|| (stop.clone(), max_vp))
    });
    assert!(
        fallback_candidate.is_some(),
        "{name}: overflowing card ({:?} tall) must allow a viewport shorter than one group for the control-only fallback check (groups={groups_tall:?})",
        card_tall.size.height,
    );
    let (target, vp_height) = fallback_candidate.unwrap();
    let window_height = (chrome_height + vp_height).as_f32();
    tour.resize_and_draw(1400., window_height);
    let mut visual = tour.visual();
    let tiny_body = bounds(&mut visual, BODY);
    let tiny_card = bounds(&mut visual, card_sel);
    let tiny_region = resolve(&tour.cx, tiny_body, tiny_card);
    let (group_sel, _, _) = group_selectors[target.group_idx];
    let group_height = groups_tall[target.group_idx].size.height;
    assert!(
        tiny_region.size.height < group_height,
        "{name}: fallback viewport ({:?}) must be shorter than {group_sel} ({group_height:?})",
        tiny_region.size.height,
    );

    visual.update(|window, _| window.activate_window());
    assert!(
        tab_until_focused(&mut visual, window, &mut tour.cx, "tab", &target.handle, 60),
        "{name}: pressing Tab in a {window_height} px fallback window must reach target focus stop in {group_sel}",
    );
    let tiny_card_after = bounds(&mut visual, card_sel);
    let group_after = bounds(&mut visual, group_sel);
    let focused_quads = exclude_baseline_quads(
        focused_border_quads_in(&mut visual, tiny_region),
        tiny_card_after,
        &blurred_baseline,
    );
    let (unclipped, clipped) =
        union_quads_in_group(&focused_quads, group_after).unwrap_or_else(|| {
            panic!(
                "{name}: at {window_height} px height (shorter than {group_sel}), Tabbing to a control below the fold must fall back to revealing the control inside viewport {tiny_region:?} and group {group_after:?}",
            )
        });
    assert!(
        unclipped.top() >= tiny_region.top() - px(0.5)
            && unclipped.bottom() <= tiny_region.bottom() + px(0.5)
            && approx(clipped.size.height, unclipped.size.height),
        "{name}: control-only fallback bounds {unclipped:?} (clipped {clipped:?}) must lie fully inside viewport {tiny_region:?}",
    );

    visual.update(|window, cx| window.blur(cx));
    draw(window, &mut tour.cx);
    drop(visual);
    tour.resize_and_draw(1400., 2400.);
}

fn all_sides_bordered(quad: &Quad) -> bool {
    quad.border_widths.top.as_f32() > 0.
        && quad.border_widths.right.as_f32() > 0.
        && quad.border_widths.bottom.as_f32() > 0.
        && quad.border_widths.left.as_f32() > 0.
}

fn is_transparent_background(background: &Background) -> bool {
    background.as_solid().is_some_and(|color| color.a <= 1e-3)
}

pub fn focused_border_quads_in(
    visual: &mut VisualTestContext,
    within: Bounds<Pixels>,
) -> Vec<(Bounds<Pixels>, Bounds<Pixels>)> {
    visual.update(|window, cx| {
        let scale = window.scale_factor();
        let to_px = |value: gpui::ScaledPixels| px(value.as_f32() / scale);
        let quads = quads::reconstruct_quads(&window.painted_quads());

        if yard_ui::forced_colors_active(cx) {
            // Under forced colors, border/border_focused/text all resolve to WindowText, so
            // matching border_color alone mistakes static outlines (swatches, switches, text
            // frames, callouts) for focus rings. Identify the two-stroke focus shape drawn
            // by yard_ui::focus_ring: an outer WindowText stroke paired with a strictly inset
            // inner Window stroke, both transparent-filled.
            let palette = yard_ui::palette(cx);
            let outer_color = palette.text;
            let inner_color = palette.background;
            let max_inset = Space::S2.rems(cx).to_pixels(window.rem_size()) + px(2.5);

            let inner_rects: Vec<Bounds<Pixels>> = quads
                .iter()
                .filter_map(|quad| {
                    if quad.border_color != inner_color
                        || !all_sides_bordered(quad)
                        || !is_transparent_background(&quad.background)
                    {
                        return None;
                    }
                    let rect =
                        Bounds::new(quad.bounds.origin.map(to_px), quad.bounds.size.map(to_px));
                    (rect.size.width > px(0.) && rect.size.height > px(0.)).then_some(rect)
                })
                .collect();

            return quads
                .into_iter()
                .filter_map(|quad| {
                    if quad.border_color != outer_color
                        || !all_sides_bordered(&quad)
                        || !is_transparent_background(&quad.background)
                    {
                        return None;
                    }
                    let unclipped =
                        Bounds::new(quad.bounds.origin.map(to_px), quad.bounds.size.map(to_px));
                    if unclipped.size.width <= px(0.)
                        || unclipped.size.height <= px(0.)
                        || !within.dilate(px(1.)).contains(&unclipped.center())
                    {
                        return None;
                    }
                    let has_inner_stroke = inner_rects.iter().any(|inner| {
                        let dl = inner.left() - unclipped.left();
                        let dr = unclipped.right() - inner.right();
                        let dt = inner.top() - unclipped.top();
                        let db = unclipped.bottom() - inner.bottom();
                        dl > px(0.25)
                            && dl <= max_inset
                            && dr > px(0.25)
                            && dr <= max_inset
                            && dt > px(0.25)
                            && dt <= max_inset
                            && db > px(0.25)
                            && db <= max_inset
                            && (dl - dr).abs() <= px(1.5)
                            && (dt - db).abs() <= px(1.5)
                            && (dl - dt).abs() <= px(1.5)
                    });
                    if !has_inner_stroke {
                        return None;
                    }
                    let clipped = quad.bounds.intersect(&quad.content_mask.bounds).map(to_px);
                    Some((unclipped, clipped))
                })
                .collect();
        }

        let color: Hsla = yard_ui::color("border_focused", cx).expect("border_focused color");
        quads
            .into_iter()
            .filter_map(|quad| {
                if quad.border_color != color || !all_sides_bordered(&quad) {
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

fn resolve_card_region(
    spec: TourSpec,
    cx: &TestAppContext,
    body: Bounds<Pixels>,
    card: Bounds<Pixels>,
) -> Bounds<Pixels> {
    for &node in spec.region_candidates {
        if let Some(rect) = cx.read(|cx| yard_shell::node_bounds(cx, node))
            && card.center().x >= rect.left() - px(1.)
            && card.center().x <= rect.right() + px(1.)
        {
            return rect;
        }
    }
    body
}

fn collect_groups(
    spec: TourSpec,
    visual: &mut VisualTestContext,
) -> Vec<(&'static str, Bounds<Pixels>)> {
    let mut out = Vec::new();
    for index in 0..16 {
        let selector = spec.group_selector(index);
        match visual.debug_bounds(selector) {
            Some(rect) => out.push((selector, rect)),
            None => break,
        }
    }
    out
}

fn collect_neighbour_controls_in_tour(
    spec: TourSpec,
    tour: &mut BootedTour,
    font_size: f32,
    card: Bounds<Pixels>,
    groups: &[(&'static str, Bounds<Pixels>)],
) -> Vec<(usize, String, Bounds<Pixels>)> {
    let mut visual = tour.visual();
    // 1. Explicit `<tour>-row-item-<n>` selectors if the tour provides them.
    let mut explicit_row = Vec::new();
    for index in 0..16 {
        let selector = spec.row_item_selector(index);
        match visual.debug_bounds(selector) {
            Some(rect) => {
                let group_idx = groups
                    .iter()
                    .position(|(_, g)| contains_rect(*g, rect))
                    .unwrap_or(0);
                explicit_row.push((group_idx, selector.to_owned(), rect));
            }
            None => break,
        }
    }
    if explicit_row.len() >= 2 {
        return explicit_row;
    }

    // 2. Tour-specific existing control selectors, if provided.
    let mut custom = Vec::new();
    for &selector in spec.control_selectors {
        if let Some(rect) = visual.debug_bounds(selector)
            && contains_rect(card, rect)
        {
            let group_idx = groups
                .iter()
                .position(|(_, g)| contains_rect(*g, rect))
                .unwrap_or(0);
            custom.push((group_idx, selector.to_owned(), rect));
        }
    }
    if custom.len() >= 2 {
        return custom;
    }

    // 3. Auto-discover exact-bounds (`with_focus_ring`) button/icon-button/dropdown stops via Tab.
    let expected_h = ButtonSize::Default.rems().to_pixels(px(font_size));
    let toolbar_bounds = visual.debug_bounds("tour-toolbar");
    let tab_bar_bounds = visual.debug_bounds("tour-tabs");
    let window: AnyWindowHandle = tour.app.window().into();
    visual.update(|window, cx| {
        window.blur(cx);
        window.activate_window();
    });
    draw(window, &mut tour.cx);
    let blurred_baseline: Vec<Bounds<Pixels>> = focused_border_quads_in(&mut visual, card)
        .into_iter()
        .map(|(rect, _)| relative_rect(rect, card))
        .collect();

    let mut seen_handles: Vec<FocusHandle> = Vec::new();
    let mut discovered = Vec::new();
    for step in 0..40 {
        press_key(&mut visual, "tab");
        draw(window, &mut tour.cx);
        let Some(handle) = visual.update(|window, cx| window.focused(cx)) else {
            continue;
        };
        if seen_handles.contains(&handle) {
            break;
        }
        seen_handles.push(handle);
        let rings = exclude_baseline_quads(
            focused_border_quads_in(&mut visual, card),
            card,
            &blurred_baseline,
        );
        if let Some(&(rect, _)) = rings
            .iter()
            .find(|(rect, _)| approx(rect.size.height, expected_h))
        {
            if toolbar_bounds.is_some_and(|tb| contains_rect(tb, rect))
                || tab_bar_bounds.is_some_and(|tb| contains_rect(tb, rect))
            {
                continue;
            }
            if let Some(group_idx) = groups.iter().position(|(_, g)| contains_rect(*g, rect)) {
                discovered.push((group_idx, format!("tab-stop-{step}"), rect));
            }
        }
    }
    discovered
}

pub fn verify_tour_card_template(spec: TourSpec) {
    verify_tour_card_template_with_env(spec, spec.env_value);
}

pub fn verify_tour_card_template_with_env(spec: TourSpec, env_value: &str) {
    let trace = RenderTrace::default();
    let card_sel = spec.card_selector();
    let title_sel = spec.title_selector();
    let group_0_sel = spec.group_selector(0);

    // Baseline empty shell (no tour extensions) to prove env-unset draws nothing at all.
    let mut empty_shell = BootedTour::open_custom(&[], None, &[], 16., 1400., 2400.);
    let empty_shell_lines = empty_shell.redraw_capturing(&trace);

    // 1a. Env unset: tour must contribute nothing.
    let mut disabled = BootedTour::open_with_env(spec, None, 16., 1400., 2400.);
    let disabled_lines = disabled.redraw_capturing(&trace);
    let disabled_trace = trace.snapshot();
    let mut disabled_visual = disabled.visual();
    assert!(
        disabled_visual.debug_bounds(card_sel).is_none(),
        "{}: {card_sel} must not exist when {} is unset",
        spec.name,
        spec.env_var,
    );
    assert!(
        disabled_visual.debug_bounds(title_sel).is_none(),
        "{}: {title_sel} must not exist when {} is unset",
        spec.name,
        spec.env_var,
    );
    assert!(
        disabled_visual.debug_bounds(group_0_sel).is_none(),
        "{}: {group_0_sel} must not exist when {} is unset",
        spec.name,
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
    let leaked_when_disabled = subtract_baseline(disabled_lines.clone(), &empty_shell_lines);
    assert!(
        leaked_when_disabled.is_empty(),
        "{}: tour must draw nothing when {} is unset, but shaped: {leaked_when_disabled:?}",
        spec.name,
        spec.env_var,
    );
    drop(disabled_visual);

    // 1b. Env set in a 1400 px window: one `<tour>-card`, start-aligned in its region, <= 576 px wide.
    let mut tour = BootedTour::open_with_env(spec, Some(env_value), 16., 1400., 2400.);
    let all_lines = tour.redraw_capturing(&trace);
    let render = trace.snapshot();

    let mut visual = tour.visual();
    let body = bounds(&mut visual, BODY);
    let card = visual.debug_bounds(card_sel).unwrap_or_else(|| {
        panic!(
            "{}: expected {card_sel} debug bounds when {}={env_value}",
            spec.name, spec.env_var,
        )
    });
    assert!(
        render.cards >= 1,
        "{}: tour must draw its card with yard_ui::Card (observed {} Card renders)",
        spec.name,
        render.cards,
    );
    let region = resolve_card_region(spec, &tour.cx, body, card);
    assert!(
        card.left() >= region.left() - px(0.5) && card.left() <= region.left() + px(16.5),
        "{}: {card_sel} must be start-aligned at its region start plus at most 16 px inset; region={region:?}, card={card:?}",
        spec.name,
    );
    assert!(
        card.size.width > px(0.) && card.size.width <= px(576.5),
        "{}: {card_sel} width must be bounded at <= 576 px (36 rem) in a 1400 px window; got {:?}",
        spec.name,
        card.size.width,
    );
    verify_no_card_fill(spec.name, card_sel, &mut visual, card);

    // 2. `<tour>-title` small Headline (largest text in the card) + at most one 12 px muted instruction line.
    let title_bounds = visual.debug_bounds(title_sel).unwrap_or_else(|| {
        panic!(
            "{}: expected {title_sel} debug bounds inside {card_sel}",
            spec.name,
        )
    });
    let groups = collect_groups(spec, &mut visual);
    assert!(
        groups.len() >= spec.min_groups,
        "{}: expected at least {} case group(s) ({group_0_sel}, ...); found {groups:?}",
        spec.name,
        spec.min_groups,
    );
    let skipped_sel = spec.group_selector(groups.len());
    assert!(
        visual.debug_bounds(skipped_sel).is_none(),
        "{}: group indices must be contiguous from 0 ({skipped_sel} present without preceding index)",
        spec.name,
    );
    let group_0_bounds = groups[0].1;
    assert!(
        approx(title_bounds.left() - card.left(), px(16.))
            && approx(title_bounds.top() - card.top(), px(16.)),
        "{}: card must have a 16 px inset at default density and 16 px rem; card={card:?}, title={title_bounds:?}",
        spec.name,
    );
    assert!(
        title_bounds.bottom() <= group_0_bounds.top(),
        "{}: {title_sel} ({title_bounds:?}) must sit above {group_0_sel} ({group_0_bounds:?})",
        spec.name,
    );

    let headline_small = HeadlineSize::Small.rems().to_pixels(px(16.));
    assert_eq!(headline_small, px(16.));
    assert!(
        !render.headlines.is_empty() && render.headlines.iter().all(|size| size == "Small"),
        "{}: {title_sel} must use Headline::size(HeadlineSize::Small); got {:?}",
        spec.name,
        render.headlines,
    );

    let card_lines: Vec<(String, Pixels)> = subtract_baseline(all_lines, &disabled_lines)
        .into_iter()
        .filter(|(text, _)| !spec.non_card_texts.contains(&text.as_str()))
        .collect();
    let mut baseline_labels = disabled_trace.labels.clone();
    // A page tour hides the title bar's window-title label that the empty baseline draws.
    if disabled.visual().debug_bounds("window-title").is_some()
        && visual.debug_bounds("window-title").is_none()
        && let Some(pos) = baseline_labels
            .iter()
            .position(|(size, color)| size == "Small" && color == "Muted")
    {
        baseline_labels.remove(pos);
    }
    let card_labels = subtract_baseline_labels(render.labels.clone(), &baseline_labels);
    assert!(
        !card_lines.is_empty(),
        "{}: TextRecorder must observe shaped card text",
        spec.name,
    );

    let title_idx = card_lines
        .iter()
        .position(|(_, sz)| approx(*sz, headline_small))
        .unwrap_or_else(|| {
            panic!(
                "{}: expected small Headline (16 px) title in shaped card text; got {card_lines:?}",
                spec.name,
            )
        });
    let mut title_texts: Vec<&str> = Vec::new();
    for (text, sz) in &card_lines {
        if approx(*sz, headline_small) && !title_texts.contains(&text.as_str()) {
            title_texts.push(text.as_str());
        }
    }
    for &title in &title_texts {
        assert_ne!(
            title, spec.name,
            "{}: card title must name the feature, not the crate name ({:?})",
            spec.name, spec.name,
        );
        assert!(
            title.chars().count() > 1,
            "{}: card title {title:?} must name the feature and be longer than one character",
            spec.name,
        );
    }
    if !spec.expected_titles.is_empty() {
        let mut actual_sorted = title_texts.clone();
        actual_sorted.sort_unstable();
        let mut expected_sorted: Vec<&str> = spec.expected_titles.to_vec();
        expected_sorted.sort_unstable();
        assert_eq!(
            actual_sorted, expected_sorted,
            "{}: expected card title(s) {:?}, got {title_texts:?}",
            spec.name, spec.expected_titles,
        );
    }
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

    let label_large_count = card_labels
        .iter()
        .filter(|(size, _)| size == "Large")
        .count();
    assert_eq!(
        label_large_count, 0,
        "{}: card must not use LabelSize::Large (only HeadlineSize::Small is 16 px); card_labels={card_labels:?}",
        spec.name,
    );

    let off_scale: Vec<_> = card_lines
        .iter()
        .filter(|(_, font_size)| {
            ![px(10.), px(12.), px(14.), px(16.)]
                .iter()
                .any(|&allowed| approx(*font_size, allowed))
        })
        .collect();
    assert!(
        off_scale.is_empty(),
        "{}: card text must stay on the 10/12/14/16 px type scale; off-scale: {off_scale:?}",
        spec.name,
    );

    // At most one 12 px muted instruction line between `<tour>-title` and `<tour>-group-0`.
    let header_to_group_gap = group_0_bounds.top() - title_bounds.bottom();
    assert!(
        header_to_group_gap >= px(11.5) && header_to_group_gap <= px(42.5),
        "{}: space between {title_sel} and {group_0_sel} must hold either 0 instruction lines (12..16 px gap) or at most one 12 px instruction line (<= 42 px); got {header_to_group_gap:?}",
        spec.name,
    );
    let has_instruction_line = header_to_group_gap > px(16.5);
    if has_instruction_line {
        let intro = card_lines.get(title_idx + 1).unwrap_or_else(|| {
            panic!(
                "{}: expected 12 px instruction text after title; shaped={card_lines:?}",
                spec.name,
            )
        });
        assert!(
            approx(intro.1, px(12.)),
            "{}: instruction line {:?} must be shaped at 12 px, got {:?}",
            spec.name,
            intro.0,
            intro.1,
        );
    }

    visual.update(|_, cx| {
        assert_eq!(
            TextColor::Muted.hsla(cx),
            yard_ui::color("text_muted", cx).expect("text_muted color"),
        );
    });
    let non_muted_small: Vec<_> = card_labels
        .iter()
        .filter(|(size, color)| {
            size == "Small"
                && !matches!(
                    color.as_str(),
                    "Muted" | "Error" | "Warning" | "Success" | "Disabled"
                )
        })
        .collect();
    assert!(
        non_muted_small.len() <= spec.non_card_small_default_labels,
        "{}: every 12 px (Small) label in the card (headings, instructions, status) must use text_muted; non-muted={non_muted_small:?} (allowed bar labels={})",
        spec.name,
        spec.non_card_small_default_labels,
    );

    // 3. Each case group has `<tour>-group-<n>-heading` (12 px muted label, divider, Heading role)
    //    and, when reporting results, `<tour>-group-<n>-status` StatusLine inside the group.
    let border_variant =
        visual.update(|_, cx| yard_ui::color("border_variant", cx).expect("border_variant color"));
    let mut status_selectors_found = 0usize;

    for (index, (group_sel, group_bounds)) in groups.iter().enumerate() {
        assert!(
            contains_rect(card, *group_bounds),
            "{}: {group_sel} ({group_bounds:?}) must sit inside {card_sel} ({card:?})",
            spec.name,
        );
        let heading_sel = spec.heading_selector(index);
        let heading_bounds = visual.debug_bounds(heading_sel).unwrap_or_else(|| {
            panic!(
                "{}: missing section heading selector {heading_sel} inside {group_sel}",
                spec.name,
            )
        });
        assert!(
            contains_rect(*group_bounds, heading_bounds)
                && approx(heading_bounds.top(), group_bounds.top()),
            "{}: {heading_sel} ({heading_bounds:?}) must sit at the top inside {group_sel} ({group_bounds:?})",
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
            "{}: {heading_sel} must draw a horizontal 1 px border_variant divider below its 12 px muted label inside {heading_bounds:?}",
            spec.name,
        );

        let status_sel = spec.status_selector(index);
        if let Some(status_bounds) = visual.debug_bounds(status_sel) {
            assert!(
                contains_rect(*group_bounds, status_bounds),
                "{}: {status_sel} ({status_bounds:?}) must sit inside {group_sel} ({group_bounds:?})",
                spec.name,
            );
            status_selectors_found += 1;
        }
    }

    assert!(
        render.dividers >= groups.len(),
        "{}: each group heading must render a SectionHeader horizontal Divider (expected >= {}, got {})",
        spec.name,
        groups.len(),
        render.dividers,
    );

    // Verify SectionHeader exposes Role::Heading and accessible label (and live AccessKit tree if active).
    visual.update(|window, cx| {
        let probe_label = format!("{} section", spec.name);
        let element =
            RenderOnce::render(SectionHeader::new(probe_label.clone()), window, cx).into_element();
        assert!(element.id().is_some());
        assert_eq!(element.a11y_role(), Some(Role::Heading));
        let mut node = Node::new(Role::Heading);
        element.write_a11y_info(&mut node);
        assert_eq!(node.label(), Some(probe_label.as_str()));
        if let Some(tree_json) = window.debug_a11y_tree_json() {
            let tree: Value = serde_json::from_str(&tree_json).unwrap();
            let nodes = tree["nodes"].as_object().expect("AccessKit nodes");
            let heading_count = nodes
                .values()
                .filter(|node| node["aria"]["role"] == "Heading")
                .count();
            assert!(
                heading_count >= groups.len(),
                "{}: AccessKit tree must expose at least {} Heading node(s), got {heading_count}",
                spec.name,
                groups.len(),
            );
        }
    });

    if spec.expects_status {
        assert!(
            status_selectors_found >= 1,
            "{}: tour reports results and must expose at least one `{}-group-<n>-status` selector inside its group",
            spec.name,
            spec.card_prefix,
        );
    }
    assert!(
        render.status_lines >= status_selectors_found,
        "{}: every `<tour>-group-<n>-status` must render a yard_ui::StatusLine (selectors={status_selectors_found}, StatusLine renders={})",
        spec.name,
        render.status_lines,
    );
    if spec.expects_status {
        assert!(
            render.status_lines >= 1,
            "{}: tour must render results with yard_ui::StatusLine",
            spec.name,
        );
    }

    let small_muted_count = card_labels
        .iter()
        .filter(|(size, color)| size == "Small" && color == "Muted")
        .count();
    let expected_min_small_muted =
        groups.len() + status_selectors_found + usize::from(has_instruction_line);
    assert!(
        small_muted_count >= expected_min_small_muted,
        "{}: expected at least {expected_min_small_muted} Small Muted labels ({} headings + {} group statuses + {} instruction), got {small_muted_count}; card_labels={card_labels:?}",
        spec.name,
        groups.len(),
        status_selectors_found,
        usize::from(has_instruction_line),
    );

    // GPUI caches identical `(text, font_size)` line layouts within a frame (for example
    // repeated `"No changes yet"` status lines), so `small_muted_count` checks exact
    // Label render count while `card_lines` checks that 12 px lines were shaped.
    let shaped_12_count = card_lines
        .iter()
        .filter(|(_, sz)| approx(*sz, px(12.)))
        .count();
    assert!(
        shaped_12_count >= 1,
        "{}: expected shaped 12 px lines for section headings/status lines, got {shaped_12_count}; card_lines={card_lines:?}",
        spec.name,
    );

    // No dangling status line after the last group: card bottom inset is 16 px.
    let last_group = groups.last().unwrap().1;
    assert!(
        approx(card.bottom() - last_group.bottom(), px(16.)),
        "{}: nothing may trail after {} outside a group (expected 16 px bottom inset; card.bottom={:?}, last_group.bottom={:?})",
        spec.name,
        groups.last().unwrap().0,
        card.bottom(),
        last_group.bottom(),
    );

    // 4a. At most one Filled button.
    let is_shell_or_excluded_button = |id: &str| {
        id.starts_with("yard-")
            || spec.non_card_button_ids.contains(&id)
            || id
                .strip_prefix("app-menu-")
                .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
    };
    let tour_buttons: Vec<_> = render
        .buttons
        .iter()
        .filter(|(id, _)| !is_shell_or_excluded_button(id))
        .collect();
    if spec.expects_buttons {
        assert!(
            !tour_buttons.is_empty(),
            "{}: tracing must observe the tour's rendered buttons",
            spec.name,
        );
    }
    let filled: Vec<_> = tour_buttons
        .iter()
        .filter(|(_, style)| style == "Filled")
        .collect();
    assert!(
        filled.len() <= 1,
        "{}: tour must have at most one ButtonStyle::Filled button; found {filled:?}",
        spec.name,
    );

    // 4b. Groups 12–16 px apart.
    for pair in groups.windows(2) {
        let (ref first_sel, first) = pair[0];
        let (ref second_sel, second) = pair[1];
        let gap = second.top() - first.bottom();
        assert!(
            gap >= px(11.5) && gap <= px(16.5),
            "{}: vertical gap between {first_sel} and {second_sel} must be 12..=16 px, got {gap:?}",
            spec.name,
        );
    }
    let group_reveal_selectors: Vec<(&'static str, &'static str, Option<&'static str>)> = groups
        .iter()
        .enumerate()
        .map(|(index, &(group_sel, _))| {
            let status_sel = spec.status_selector(index);
            let status = visual.debug_bounds(status_sel).map(|_| status_sel);
            (group_sel, spec.heading_selector(index), status)
        })
        .collect();
    drop(visual);

    // 4d. Every TextInput / TextArea inside `<tour>-card` sits inside the shared 1 px field frame.
    {
        let window: AnyWindowHandle = tour.app.window().into();
        let mut visual = tour.visual();
        verify_text_entries_framed(spec.name, &mut visual, window, &mut tour.cx, card);
    }

    // 4e. Keyboard reveal in overflowing cards (cards taller than a 480 px viewport).
    verify_keyboard_reveal_in_overflowing_card(
        spec.name,
        card_sel,
        &group_reveal_selectors,
        spec.region_candidates,
        spec.expects_buttons,
        &mut tour,
    );

    // 4c. Neighbouring controls 8 px apart.
    let controls = collect_neighbour_controls_in_tour(spec, &mut tour, 16., card, &groups);
    let mut neighbour_pairs_checked = 0usize;
    for pair in controls.windows(2) {
        let (g1, ref s1, r1) = pair[0];
        let (g2, ref s2, r2) = pair[1];
        if g1 != g2 {
            continue;
        }
        let same_row = r1.top() < r2.bottom() && r2.top() < r1.bottom();
        if same_row {
            let gap = r2.left() - r1.right();
            assert!(
                approx(gap, px(8.)),
                "{}: horizontal gap between neighbouring controls {s1} ({r1:?}) and {s2} ({r2:?}) must be 8 px, got {gap:?}",
                spec.name,
            );
            neighbour_pairs_checked += 1;
        } else if r2.top() >= r1.bottom() - px(0.5) {
            let gap = r2.top() - r1.bottom();
            // Direct vertical neighbours in a group use 8 px gap (unless separated by an intermediate caption/label).
            if gap <= px(20.) {
                assert!(
                    approx(gap, px(8.)),
                    "{}: vertical gap between stacked neighbouring controls {s1} ({r1:?}) and {s2} ({r2:?}) must be 8 px, got {gap:?}",
                    spec.name,
                );
                neighbour_pairs_checked += 1;
            }
        }
    }
    if spec.expects_neighbour_pair {
        assert!(
            neighbour_pairs_checked >= 1,
            "{}: expected at least 2 neighbouring controls 8 px apart in one group; discovered controls={controls:?}",
            spec.name,
        );
    }

    // Also verify card inset and group rhythm scale proportionally with rem (16 -> 20).
    {
        let tour_20 = BootedTour::open_with_env(spec, Some(env_value), 20., 1400., 2400.);
        let mut visual_20 = tour_20.visual();
        let card_20 = bounds(&mut visual_20, card_sel);
        let title_20 = bounds(&mut visual_20, title_sel);
        assert!(
            approx(title_20.left() - card_20.left(), px(20.))
                && approx(title_20.top() - card_20.top(), px(20.)),
            "{}: card inset must scale with rem to 20 px at ui_font_size=20; card={card_20:?}, title={title_20:?}",
            spec.name,
        );
        let groups_20 = collect_groups(spec, &mut visual_20);
        if groups.len() >= 2 && groups_20.len() >= 2 {
            let gap_16 = groups[1].1.top() - groups[0].1.bottom();
            let gap_20 = groups_20[1].1.top() - groups_20[0].1.bottom();
            let expected_20 = px(gap_16.as_f32() * (20. / 16.));
            assert!(
                gap_20 > gap_16 && approx(gap_20, expected_20),
                "{}: group gap must scale with rem from {gap_16:?} to {expected_20:?}, got {gap_20:?}",
                spec.name,
            );
        }
    }

    // 5. Narrow 360 px window: nothing passes the card's right edge.
    tour.resize_and_draw(360., 2400.);
    let mut visual = tour.visual();
    let narrow_body = bounds(&mut visual, BODY);
    let narrow_card = bounds(&mut visual, card_sel);
    let narrow_region = resolve_card_region(spec, &tour.cx, narrow_body, narrow_card);
    let outer_inset = (narrow_card.left() - narrow_region.left()).max(px(0.));
    assert!(
        narrow_card.size.width <= narrow_region.size.width - outer_inset + px(0.5)
            && narrow_card.right() <= narrow_region.right() + px(0.5)
            && narrow_card.right() <= narrow_body.right() + px(0.5),
        "{}: in a 360 px window, {card_sel} must fit within its region and window; body={narrow_body:?}, region={narrow_region:?}, card={narrow_card:?}",
        spec.name,
    );

    let narrow_title = bounds(&mut visual, title_sel);
    let narrow_groups = collect_groups(spec, &mut visual);
    let mut checked_children: Vec<(&'static str, Bounds<Pixels>)> = vec![(title_sel, narrow_title)];
    for (index, &(group_sel, group_rect)) in narrow_groups.iter().enumerate() {
        checked_children.push((group_sel, group_rect));
        let heading_sel = spec.heading_selector(index);
        if let Some(rect) = visual.debug_bounds(heading_sel) {
            checked_children.push((heading_sel, rect));
        }
        let status_sel = spec.status_selector(index);
        if let Some(rect) = visual.debug_bounds(status_sel) {
            checked_children.push((status_sel, rect));
        }
    }
    for index in 0..16 {
        let row_sel = spec.row_item_selector(index);
        match visual.debug_bounds(row_sel) {
            Some(rect) => checked_children.push((row_sel, rect)),
            None => break,
        }
    }
    for &selector in spec
        .control_selectors
        .iter()
        .chain(spec.extra_child_selectors)
    {
        if let Some(rect) = visual.debug_bounds(selector)
            && rect.left() >= narrow_card.left() - px(0.5)
            && rect.top() >= narrow_card.top() - px(0.5)
            && rect.top() < narrow_card.bottom()
        {
            checked_children.push((selector, rect));
        }
    }

    for (selector, child) in &checked_children {
        assert!(
            child.right() <= narrow_card.right() + px(0.5),
            "{}: in a 360 px window, {selector} right edge ({:?}) must not pass {card_sel} right edge ({:?})",
            spec.name,
            child.right(),
            narrow_card.right(),
        );
    }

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
                    && rect.left() < narrow_card.right() - px(0.5)
                    && rect.top() >= narrow_card.top() - px(0.5)
                    && rect.top() < narrow_card.bottom()
                    && rect.right() > narrow_card.right() + px(0.5)
            })
            .collect()
    });
    assert!(
        overflowing_quads.is_empty(),
        "{}: in a 360 px window, no painted child quad may pass {card_sel} right edge ({:?}); overflowing={overflowing_quads:?}",
        spec.name,
        narrow_card.right(),
    );
}

pub fn assert_refused_text(lines: Vec<String>, baseline: &[String], name: &str, refused: bool) {
    let mut expected = baseline.to_vec();
    if refused {
        // Opening the refused tour page hides the baseline's window-title label.
        let window_title = yard::startup::application().product.name;
        if let Some(pos) = expected.iter().position(|line| line == window_title) {
            expected.remove(pos);
        }
        let entry = yard::dev::tours::catalog()
            .iter()
            .find(|e| e.name == name)
            .unwrap();
        // On Windows the title bar shapes its items before the caption buttons,
        // so the caption glyphs come after the page tab.
        let caption = if cfg!(windows) {
            let caption = expected.split_off(expected.len() - 3);
            assert_eq!(caption, ["\u{e921}", "\u{e922}", "\u{e8bb}"]);
            caption
        } else {
            Vec::new()
        };
        expected.push(entry.title.to_string());
        if entry.cases.len() > 1 {
            expected.extend(entry.cases.iter().map(|case| case.to_string()));
        }
        expected.extend(caption);
        expected.push("Unknown or refused tour case".to_string());
    }
    assert_eq!(lines, expected);
}
pub fn assert_refused_page(tour: &mut BootedTour, baseline: &[String], name: &str, refused: bool) {
    assert_refused_text(tour.shaped_lines(), baseline, name, refused);
    if refused {
        let entry = yard::dev::tours::catalog()
            .iter()
            .find(|e| e.name == name)
            .unwrap();
        assert!(
            tour.cx
                .read(yard_shell::open_pages)
                .contains(&format!("tour:{name}"))
        );
        tour.visual().update(yard_ui::debug_enable_production_a11y);
        tour.redraw();
        let frames = tour
            .visual()
            .update(yard_ui::debug_take_production_a11y_updates);
        let nodes = &frames.last().unwrap().nodes;
        let refusal = nodes
            .iter()
            .find(|(_, node)| node.label() == Some("Unknown or refused tour case"))
            .expect("visible refusal")
            .1
            .bounds()
            .expect("refusal bounds");
        let main = nodes
            .iter()
            .find(|(_, node)| node.role() == Role::Main)
            .expect("tour main landmark")
            .1
            .bounds()
            .expect("main bounds");
        let scale = tour.visual().update(|window, _| window.scale_factor()) as f64;
        assert_eq!(
            (refusal.x0 - main.x0) / scale,
            16.,
            "template card has a 16px inset"
        );
        assert!(
            (refusal.x1 - refusal.x0) / scale <= 36. * 16. - 32.,
            "refusal remains bounded by the card template"
        );
        assert!(
            frames
                .last()
                .unwrap()
                .nodes
                .iter()
                .any(|(_, n)| n.role() == Role::Tab
                    && n.label() == Some(entry.title)
                    && n.is_selected() == Some(true))
        );
    }
}
