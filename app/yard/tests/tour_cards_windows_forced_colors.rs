#![cfg(feature = "dev")]
//! Acceptance tests for windows-forced-colors (#52) part D: the tour extension
//! (`examples/windows_forced_colors_tour`) exercised through the running `yard`
//! application on the shared tour card template.
//!
//! Covers:
//! - Inertness when `WINDOWS_FORCED_COLORS_TOUR` is unset: no card, no shaped
//!   text added, no palette source or accessibility preference change.
//! - Unknown case: draws nothing and leaves any active palette source intact.
//! - Shared tour card template (`verify_tour_card_template_with_env`), card
//!   title, `Main` landmark label, and unique text accessibility IDs across all
//!   eight documented cases (`live`, `aquatic`, `desert`, `dusk`, `night-sky`,
//!   `custom`, `transition`, `unavailable`).
//! - `live`: reads the active system palette through the real part A delivery
//!   path without overwriting the palette source; shows all eight roles in
//!   swatches with role names only (never color values as text) and all eleven
//!   controls drawn with the resolved sentinel/live colors; updates live on
//!   palette switch and reports when no palette is active.
//! - `aquatic`, `desert`, `dusk`, `night-sky`, `custom`: feed their fixed
//!   documented palettes through part A's delivery path (`active_palette` and
//!   `forced_colors_active` both reflect the delivered palette), painting the
//!   eight swatches and all eleven controls with the resolved role colors while
//!   leaving raster image pixels untouched.
//! - `transition`: starts on the first palette (`AQUATIC`) and steps via the
//!   card's buttons through a second palette with the flag still on (`DUSK`), a
//!   duplicate notification, off (restoring the bundled theme), and back to the
//!   first palette; verifies one `a11y-apply` and one `color-snapshot` per real
//!   change and zero for the duplicate, under both `system` and `on` policies.
//! - `unavailable`: delivers no palette with contrast requested so today's
//!   bundled high-contrast theme (`Dark High Contrast` / `Light High Contrast`)
//!   is active without forced colors.
//!
//! Seams this file assumes (part D adds the tour crate and review wiring; until
//! then these tests fail because `windows_forced_colors_tour` is not registered
//! in `yard::dev::extensions()`):
//! - Crate & wiring: `examples/windows_forced_colors_tour` (package
//!   `windows_forced_colors_tour`), optional `dev` dependency of `app/yard`,
//!   registered exactly once in `app/yard/src/dev/review.rs` as
//!   `("windows_forced_colors_tour", windows_forced_colors_tour::init)`. Also
//!   add `"WINDOWS_FORCED_COLORS_TOUR"` to
//!   `app/yard/tests/tour_cards_support/mod.rs::ALL_TOUR_ENV_VARS`.
//! - Env var: `WINDOWS_FORCED_COLORS_TOUR` with cases `"live"`, `"aquatic"`,
//!   `"desert"`, `"dusk"`, `"night-sky"`, `"custom"`, `"transition"`, and
//!   `"unavailable"`. Unset or unknown draws nothing and never touches the
//!   palette source or OS contrast theme.
//! - Delivery path: fixed, `transition`, and `unavailable` cases feed palettes
//!   through part A's test delivery seam (`set_system_forced_colors_for_test`
//!   and `set_system_a11y_preferences_for_test`), never bypassing the theme
//!   overlay; `live` never replaces the palette source or preferences. Fixed
//!   palettes match `forced_colors_support::{AQUATIC, DESERT, DUSK, NIGHT_SKY,
//!   CUSTOM}`.
//! - Card template selectors & title:
//!   - Title (`HeadlineSize::Small` and `CardScroll::with_title` +
//!     `register_title::<CardScroll>`): `"Windows forced colors"`.
//!   - Prefix `"windows-forced-colors-tour"`: `windows-forced-colors-tour-card`,
//!     `windows-forced-colors-tour-title`, contiguous
//!     `windows-forced-colors-tour-group-<n>`,
//!     `windows-forced-colors-tour-group-<n>-heading`, and at least one
//!     `windows-forced-colors-tour-group-<n>-status` (`StatusLine`, each with a
//!     distinct `.id(...)`). Every group uses `CardScroll::reveal_group` and
//!     every focusable control uses `CardScroll::focus_target`.
//! - Eight swatch debug selectors (present whenever `active_palette` is `Some`,
//!   each painting a solid quad in that role's color and labeling with the role
//!   name `Window`, `WindowText`, `ButtonFace`, `ButtonText`, `Highlight`,
//!   `HighlightText`, `GrayText`, `Hotlight`, never color values as text):
//!   `windows-forced-colors-tour-swatch-window`,
//!   `windows-forced-colors-tour-swatch-window-text`,
//!   `windows-forced-colors-tour-swatch-button-face`,
//!   `windows-forced-colors-tour-swatch-button-text`,
//!   `windows-forced-colors-tour-swatch-highlight`,
//!   `windows-forced-colors-tour-swatch-highlight-text`,
//!   `windows-forced-colors-tour-swatch-gray-text`,
//!   `windows-forced-colors-tour-swatch-hotlight`.
//! - Eleven control selectors/IDs on the card (with `filled-button` as the
//!   card's sole `ButtonStyle::Filled` button, beside `subtle-button` in an
//!   `ActionRow`):
//!   - `windows-forced-colors-tour-filled-button` (`ButtonStyle::Filled`)
//!   - `windows-forced-colors-tour-subtle-button` (`ButtonStyle::Subtle`)
//!   - `windows-forced-colors-tour-selected-row` (`ListItem` `.selected(true)`)
//!   - `windows-forced-colors-tour-resting-row` (`ListItem` `.selected(false)`)
//!   - `windows-forced-colors-tour-switch` (`Switch` id; toggles on click)
//!   - `windows-forced-colors-tour-checkbox` (`Checkbox` id; toggles on click)
//!   - `windows-forced-colors-tour-text-input` (wrapper around `TextField` with
//!     non-empty text and an active non-empty selection)
//!   - `windows-forced-colors-tour-link` (`RichText` id containing a `Span::link`
//!     so `windows-forced-colors-tour-link/link/0` is the link hitbox)
//!   - `windows-forced-colors-tour-disabled-button` (disabled `Button`)
//!   - `windows-forced-colors-tour-callout` (`Callout` id;
//!     `windows-forced-colors-tour-callout/surface`)
//!   - `windows-forced-colors-tour-image` (`Image` id backed by embedded raster
//!     bytes; inspected through `yard_ui::image::test_support::ImageProbe`)
//! - Four `transition` step buttons (`ButtonStyle::Subtle`, in one `ActionRow`,
//!   each emitting a `windows-forced-colors-tour-step` span):
//!   - `windows-forced-colors-tour-step-first` (`AQUATIC`, flag `Some(true)`)
//!   - `windows-forced-colors-tour-step-second` (`DUSK`, flag `Some(true)`)
//!   - `windows-forced-colors-tour-step-duplicate` (re-notifies current palette
//!     with flag `Some(true)`)
//!   - `windows-forced-colors-tour-step-off` (flag `Some(false)`)

mod forced_colors_support;
mod tour_cards_support;
use tour_cards_support::a11y;

use forced_colors_support::{
    AQUATIC, CUSTOM, DESERT, DUSK, FakeColors, NIGHT_SKY, NORMAL, Roles, SENTINELS, hsla_bytes,
    install, notify, palette, role_bytes,
};
use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Context, FocusHandle, Hsla, InteractiveElement,
    IntoElement, ParentElement, Pixels, Quad, Render, Styled, TestAppContext, VisualTestContext,
    Window, div, point, px,
};
use serde_json::json;
use std::{
    collections::HashSet,
    ffi::OsString,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, OnceLock},
};
use tour_cards_support::{
    BootedTour, RenderTrace, TourSpec, contains_rect, focused_border_quads_in, lock_tests, quads,
    same_rect, verify_keyboard_reveal_in_overflowing_card, verify_tour_card_template_with_env,
    window_bars_support::{TextRecorder, bounds, click, draw, resize},
};
use yard_test::{TestApp, Trace, capture_trace, press_key};
use yard_ui::{
    Card, CardScroll, Headline, HeadlineSize, IconId, IconName, SectionHeader, active_theme,
    clear_icon_draws_for_test, color,
    forced_colors::{SystemColorRole, active_palette},
    forced_colors_active, high_contrast, icon_draws_for_test,
    image::test_support::{ImageProbe, Paint},
    v_flex,
};

const ENV: &str = "WINDOWS_FORCED_COLORS_TOUR";
const EXT: &str = "windows_forced_colors_tour";
const PREFIX: &str = "windows-forced-colors-tour";
const CARD: &str = "windows-forced-colors-tour-card";
const TITLE: &str = "Windows forced colors";

const FILLED_BUTTON: &str = "windows-forced-colors-tour-filled-button";
const SUBTLE_BUTTON: &str = "windows-forced-colors-tour-subtle-button";
const SELECTED_ROW: &str = "windows-forced-colors-tour-selected-row";
const RESTING_ROW: &str = "windows-forced-colors-tour-resting-row";
const SWITCH: &str = "windows-forced-colors-tour-switch";
const CHECKBOX: &str = "windows-forced-colors-tour-checkbox";
const TEXT_INPUT: &str = "windows-forced-colors-tour-text-input";
const LINK_HITBOX: &str = "windows-forced-colors-tour-link/link/0";
const DISABLED_BUTTON: &str = "windows-forced-colors-tour-disabled-button";
const CALLOUT_SURFACE: &str = "windows-forced-colors-tour-callout/surface";
const IMAGE_ID: &str = "windows-forced-colors-tour-image";

const STEP_FIRST: &str = "windows-forced-colors-tour-step-first";
const STEP_SECOND: &str = "windows-forced-colors-tour-step-second";
const STEP_DUPLICATE: &str = "windows-forced-colors-tour-step-duplicate";
const STEP_OFF: &str = "windows-forced-colors-tour-step-off";

const ALL_CASES: [&str; 8] = [
    "live",
    "aquatic",
    "desert",
    "dusk",
    "night-sky",
    "custom",
    "transition",
    "unavailable",
];

const EXTRA_CHILDREN: &[&str] = &[
    SELECTED_ROW,
    RESTING_ROW,
    SWITCH,
    CHECKBOX,
    TEXT_INPUT,
    LINK_HITBOX,
    DISABLED_BUTTON,
    CALLOUT_SURFACE,
];

struct SwatchSpec {
    role: SystemColorRole,
    selector: &'static str,
    label: &'static str,
}

const SWATCHES: [SwatchSpec; 8] = [
    SwatchSpec {
        role: SystemColorRole::Window,
        selector: "windows-forced-colors-tour-swatch-window",
        label: "Window",
    },
    SwatchSpec {
        role: SystemColorRole::WindowText,
        selector: "windows-forced-colors-tour-swatch-window-text",
        label: "WindowText",
    },
    SwatchSpec {
        role: SystemColorRole::ButtonFace,
        selector: "windows-forced-colors-tour-swatch-button-face",
        label: "ButtonFace",
    },
    SwatchSpec {
        role: SystemColorRole::ButtonText,
        selector: "windows-forced-colors-tour-swatch-button-text",
        label: "ButtonText",
    },
    SwatchSpec {
        role: SystemColorRole::Highlight,
        selector: "windows-forced-colors-tour-swatch-highlight",
        label: "Highlight",
    },
    SwatchSpec {
        role: SystemColorRole::HighlightText,
        selector: "windows-forced-colors-tour-swatch-highlight-text",
        label: "HighlightText",
    },
    SwatchSpec {
        role: SystemColorRole::GrayText,
        selector: "windows-forced-colors-tour-swatch-gray-text",
        label: "GrayText",
    },
    SwatchSpec {
        role: SystemColorRole::Hotlight,
        selector: "windows-forced-colors-tour-swatch-hotlight",
        label: "Hotlight",
    },
];

struct FixedPaletteCase {
    case: &'static str,
    roles: Roles,
}

const FIXED_CASES: [FixedPaletteCase; 5] = [
    FixedPaletteCase {
        case: "aquatic",
        roles: AQUATIC,
    },
    FixedPaletteCase {
        case: "desert",
        roles: DESERT,
    },
    FixedPaletteCase {
        case: "dusk",
        roles: DUSK,
    },
    FixedPaletteCase {
        case: "night-sky",
        roles: NIGHT_SKY,
    },
    FixedPaletteCase {
        case: "custom",
        roles: CUSTOM,
    },
];

#[derive(Clone, Debug)]
struct LogicalQuad {
    bounds: Bounds<Pixels>,
    background: Option<Hsla>,
    border_color: Hsla,
    border_widths: [f32; 4],
}

impl LogicalQuad {
    fn solid_bg(&self) -> Option<Hsla> {
        self.background.filter(|color| color.a > 1e-3)
    }

    fn has_all_borders(&self) -> bool {
        self.border_widths.iter().all(|&width| width > 0.0) && self.border_color.a > 1e-3
    }

    fn has_left_border(&self) -> bool {
        self.border_widths[3] > 0.0 && self.border_color.a > 1e-3
    }

    fn has_top_border(&self) -> bool {
        self.border_widths[0] > 0.0 && self.border_color.a > 1e-3
    }

    fn has_bottom_border(&self) -> bool {
        self.border_widths[2] > 0.0 && self.border_color.a > 1e-3
    }
}

struct EnvRestore {
    previous: Option<OsString>,
}

impl EnvRestore {
    fn set(value: Option<&str>) -> Self {
        let previous = std::env::var_os(ENV);
        // SAFETY: every test in this binary holds `lock_tests()` while mutating env vars.
        unsafe {
            match value {
                Some(val) => std::env::set_var(ENV, val),
                None => std::env::remove_var(ENV),
            }
        }
        Self { previous }
    }
}

impl Drop for EnvRestore {
    fn drop(&mut self) {
        // SAFETY: every test in this binary holds `lock_tests()` through drop.
        unsafe {
            match &self.previous {
                Some(val) => std::env::set_var(ENV, val),
                None => std::env::remove_var(ENV),
            }
        }
    }
}

struct BootOptions<'a> {
    case: Option<&'a str>,
    high_contrast_policy: &'a str,
    theme_mode: &'a str,
}

impl<'a> BootOptions<'a> {
    fn new(case: Option<&'a str>) -> Self {
        Self {
            case,
            high_contrast_policy: "system",
            theme_mode: "dark",
        }
    }

    fn policy(mut self, policy: &'a str) -> Self {
        self.high_contrast_policy = policy;
        self
    }
}

struct OpenTourResult {
    tour: BootedTour,
    probe: ImageProbe,
}

fn extensions() -> &'static [(&'static str, yard_app::Init)] {
    static EXTENSIONS: OnceLock<Vec<(&'static str, yard_app::Init)>> = OnceLock::new();
    EXTENSIONS.get_or_init(|| {
        let found: Vec<_> = yard::dev::extensions()
            .into_iter()
            .filter(|(name, _)| *name == EXT)
            .collect();
        assert_eq!(
            found.len(),
            1,
            "missing examples/windows_forced_colors_tour and its dev/review.rs registration"
        );
        found
    })
}

fn spec(case: &'static str) -> TourSpec {
    let base = TourSpec::simple(EXT, PREFIX, ENV, case, extensions())
        .with_expected_titles(&[TITLE])
        .with_extra_children(EXTRA_CHILDREN);
    if case == "transition" {
        base.with_control_selectors(&[STEP_FIRST, STEP_SECOND, STEP_DUPLICATE, STEP_OFF])
    } else {
        base.with_control_selectors(&[FILLED_BUTTON, SUBTLE_BUTTON])
    }
}

fn open_tour(options: BootOptions<'_>, before_boot: impl FnOnce(&mut App)) -> OpenTourResult {
    let _tour_env = EnvRestore::set(options.case);
    let _clear_others = tour_cards_support::EnvGuard::set(None);
    // Re-apply our variable after EnvGuard in case ALL_TOUR_ENV_VARS includes ENV.
    let _tour_env_active = EnvRestore::set(options.case);

    let text = Arc::new(TextRecorder::default());
    let mut cx =
        TestAppContext::build_with_text_system(gpui::TestDispatcher::new(0), None, text.clone());
    let probe = cx.update(|cx| {
        let probe = ImageProbe::install(cx);
        before_boot(cx);
        probe
    });
    let mut builder = TestApp::builder()
        .application(yard::startup::application())
        .menus(tour_cards_support::no_menus)
        .settings(json!({
            "theme": {
                "ui_font_size": 16.,
                "ui_density": "default",
                "mode": options.theme_mode,
            },
            "accessibility": {
                "high_contrast": options.high_contrast_policy,
                "scale_text": false,
            }
        }));
    for (name, init) in tour_cards_support::instrument_extensions(extensions()) {
        builder = builder.extension(name, init);
    }
    let app = builder.boot(&mut cx);
    tour_cards_support::open_requested_tour_pages(app.window().into(), &mut cx);
    let window: AnyWindowHandle = app.window().into();
    resize(window, &mut cx, 1400., 2400.);
    let mut tour = BootedTour { cx, app, text };
    settle(&mut tour);
    OpenTourResult { tour, probe }
}

fn settle(tour: &mut BootedTour) {
    tour.cx.run_until_parked();
    tour.redraw();
    tour.cx.run_until_parked();
    tour.redraw();
}

fn painted_quads(visual: &mut VisualTestContext) -> Vec<LogicalQuad> {
    visual.update(|window, cx| {
        clear_icon_draws_for_test(cx);
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let unscale = |value: gpui::ScaledPixels| px(value.as_f32() / scale);
        quads::reconstruct_quads(&window.painted_quads())
            .into_iter()
            .map(|quad: Quad| LogicalQuad {
                bounds: quad.bounds.map(unscale),
                background: quad.background.as_solid(),
                border_color: quad.border_color,
                border_widths: [
                    quad.border_widths.top.as_f32() / scale,
                    quad.border_widths.right.as_f32() / scale,
                    quad.border_widths.bottom.as_f32() / scale,
                    quad.border_widths.left.as_f32() / scale,
                ],
            })
            .collect()
    })
}

fn quads_in(quads: &[LogicalQuad], region: Bounds<Pixels>) -> Vec<&LogicalQuad> {
    let padded = region.dilate(px(2.));
    quads
        .iter()
        .filter(|quad| contains_rect(padded, quad.bounds))
        .collect()
}

fn has_fill_and_border(
    quads: &[&LogicalQuad],
    fill_color: [u8; 4],
    border_color: [u8; 4],
    border_shape: impl Fn(&LogicalQuad) -> bool,
) -> bool {
    quads.iter().any(|fill| {
        fill.solid_bg().map(hsla_bytes) == Some(fill_color)
            && quads.iter().any(|border| {
                border.bounds == fill.bounds
                    && border_shape(border)
                    && hsla_bytes(border.border_color) == border_color
            })
    })
}

fn count_groups(trace: &Trace, name: &str) -> usize {
    trace
        .groups()
        .iter()
        .filter(|group| group.name == name)
        .count()
}

fn forced_colors_fields(trace: &Trace, name: &str) -> Vec<String> {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.name == name)
        .map(|group| {
            group
                .fields
                .get("forced_colors")
                .map(|value| value.trim_matches('"').to_owned())
                .unwrap_or_else(|| panic!("missing forced_colors field on {group:?}"))
        })
        .collect()
}

fn has_hex_color_token(text: &str) -> bool {
    let bytes = text.as_bytes();
    for index in 0..bytes.len() {
        if bytes[index] == b'#' {
            let digits = bytes[index + 1..]
                .iter()
                .take_while(|byte| byte.is_ascii_hexdigit())
                .count();
            if matches!(digits, 3 | 6 | 8) {
                return true;
            }
        }
    }
    let lower = text.to_lowercase();
    lower.contains("0x")
        || lower.contains("rgb(")
        || lower.contains("rgba(")
        || lower.contains("hsl(")
        || lower.contains("hsla(")
}

fn assert_no_color_values_as_text(lines: &[String], roles: Roles, context: &str) {
    for line in lines {
        assert!(
            !has_hex_color_token(line),
            "{context}: card text must never display color values: {line:?}"
        );
        let lower = line.to_lowercase();
        for rgb in roles {
            let hex = format!("{rgb:06x}");
            assert!(
                !lower.contains(&hex),
                "{context}: card text leaked palette hex {hex:?} in {line:?}"
            );
        }
    }
}

fn assert_no_palette_message(lines: &[String], context: &str) {
    let joined = lines.join("\n").to_lowercase();
    assert!(
        joined.contains("palette")
            && (joined.contains("no ")
                || joined.contains("none")
                || joined.contains("inactive")
                || joined.contains("unavailable")),
        "{context}: expected card to report that no system palette is active, got {lines:?}"
    );
}

fn assert_swatches_match(tour: &mut BootedTour, roles: Roles, context: &str) {
    let lines = tour.shaped_lines();
    for swatch in &SWATCHES {
        assert!(
            lines.iter().any(|line| line.contains(swatch.label)),
            "{context}: missing swatch role label {:?} in {lines:?}",
            swatch.label
        );
    }
    assert_no_color_values_as_text(&lines, roles, context);

    let mut visual = tour.visual();
    let card = bounds(&mut visual, CARD);
    let quads = painted_quads(&mut visual);
    for swatch in &SWATCHES {
        let rect = bounds(&mut visual, swatch.selector);
        assert!(
            contains_rect(card, rect),
            "{context}: {} must sit inside {CARD}",
            swatch.selector
        );
        let expected = role_bytes(roles, swatch.role);
        let local = quads_in(&quads, rect);
        let has_fill = local
            .iter()
            .filter_map(|quad| quad.solid_bg())
            .any(|bg| hsla_bytes(bg) == expected);
        assert!(
            has_fill,
            "{context}: swatch {} must paint {:?}, got {:?}",
            swatch.selector,
            expected,
            local
                .iter()
                .filter_map(|quad| quad.solid_bg().map(hsla_bytes))
                .collect::<Vec<_>>()
        );
    }
}

fn assert_controls_match_palette(
    tour: &mut BootedTour,
    probe: &ImageProbe,
    roles: Roles,
    context: &str,
) -> [u8; 4] {
    let window_color = role_bytes(roles, SystemColorRole::Window);
    let window_text = role_bytes(roles, SystemColorRole::WindowText);
    let button_face = role_bytes(roles, SystemColorRole::ButtonFace);
    let button_text = role_bytes(roles, SystemColorRole::ButtonText);
    let highlight = role_bytes(roles, SystemColorRole::Highlight);
    let highlight_text = role_bytes(roles, SystemColorRole::HighlightText);
    let gray_text = role_bytes(roles, SystemColorRole::GrayText);
    let hotlight = role_bytes(roles, SystemColorRole::Hotlight);

    let mut visual = tour.visual();
    visual.simulate_mouse_move(point(px(2.), px(2.)), None, Default::default());
    let card = bounds(&mut visual, CARD);
    let quads = painted_quads(&mut visual);

    // 1. Filled button: ButtonFace fill + ButtonText outline.
    let filled_rect = bounds(&mut visual, FILLED_BUTTON);
    assert!(contains_rect(card, filled_rect), "{context}: filled button");
    let filled_quads = quads_in(&quads, filled_rect);
    assert!(
        has_fill_and_border(
            &filled_quads,
            button_face,
            button_text,
            LogicalQuad::has_all_borders
        ),
        "{context}: filled button must paint ButtonFace={button_face:?} with ButtonText={button_text:?} border, got {filled_quads:#?}"
    );

    // 2. Subtle button: Window surface (no Highlight fill, and no ButtonFace fill when distinct).
    let subtle_rect = bounds(&mut visual, SUBTLE_BUTTON);
    assert!(contains_rect(card, subtle_rect), "{context}: subtle button");
    let subtle_quads = quads_in(&quads, subtle_rect);
    assert!(
        subtle_quads
            .iter()
            .any(|quad| quad.solid_bg().map(hsla_bytes) == Some(window_color)),
        "{context}: subtle button must paint Window={window_color:?}, got {subtle_quads:#?}"
    );
    assert!(
        !subtle_quads
            .iter()
            .any(|quad| quad.solid_bg().map(hsla_bytes) == Some(highlight)),
        "{context}: resting subtle button must not paint Highlight"
    );
    if button_face != window_color {
        assert!(
            !subtle_quads
                .iter()
                .any(|quad| quad.solid_bg().map(hsla_bytes) == Some(button_face)),
            "{context}: subtle button must use Window rather than ButtonFace"
        );
    }

    // 3. Selected row: Highlight fill + HighlightText leading rail border.
    let selected_rect = bounds(&mut visual, SELECTED_ROW);
    assert!(
        contains_rect(card, selected_rect),
        "{context}: selected row"
    );
    let selected_quads = quads_in(&quads, selected_rect);
    assert!(
        has_fill_and_border(
            &selected_quads,
            highlight,
            highlight_text,
            LogicalQuad::has_left_border
        ),
        "{context}: selected row must paint Highlight={highlight:?} with HighlightText={highlight_text:?} rail, got {selected_quads:#?}"
    );

    // 4. Resting row: Window surface, no Highlight fill.
    let resting_rect = bounds(&mut visual, RESTING_ROW);
    assert!(contains_rect(card, resting_rect), "{context}: resting row");
    let resting_quads = quads_in(&quads, resting_rect);
    assert!(
        resting_quads
            .iter()
            .any(|quad| quad.solid_bg().map(hsla_bytes) == Some(window_color)),
        "{context}: resting row must paint Window={window_color:?}, got {resting_quads:#?}"
    );
    assert!(
        !resting_quads
            .iter()
            .any(|quad| quad.solid_bg().map(hsla_bytes) == Some(highlight)),
        "{context}: resting row must not paint Highlight"
    );

    // 5. Switch: WindowText track border + (Highlight/HighlightText when on or ButtonFace/ButtonText when off),
    //    and clicking toggles cleanly between those two pairs.
    let switch_rect = bounds(&mut visual, SWITCH);
    assert!(contains_rect(card, switch_rect), "{context}: switch");
    let switch_is_on = |quads: &[LogicalQuad]| -> bool {
        let local = quads_in(quads, switch_rect);
        let on_track = local.iter().any(|quad| {
            quad.solid_bg().map(hsla_bytes) == Some(highlight)
                && quad.has_all_borders()
                && hsla_bytes(quad.border_color) == window_text
        });
        let off_track = local.iter().any(|quad| {
            quad.solid_bg().map(hsla_bytes) == Some(button_face)
                && quad.has_all_borders()
                && hsla_bytes(quad.border_color) == window_text
        });
        let has_thumb = |expected: [u8; 4]| {
            local
                .iter()
                .any(|quad| quad.solid_bg().map(hsla_bytes) == Some(expected))
        };
        if on_track {
            assert!(
                has_thumb(highlight_text),
                "{context}: on switch must pair Highlight track with HighlightText thumb"
            );
            true
        } else if off_track {
            assert!(
                has_thumb(button_text),
                "{context}: off switch must pair ButtonFace track with ButtonText thumb"
            );
            false
        } else {
            panic!("{context}: switch track did not match forced-colors tokens: {local:#?}");
        }
    };
    let switch_before = switch_is_on(&quads);
    click(&mut visual, SWITCH);
    visual.simulate_mouse_move(point(px(2.), px(2.)), None, Default::default());
    let quads_after_switch = painted_quads(&mut visual);
    assert_ne!(
        switch_is_on(&quads_after_switch),
        switch_before,
        "{context}: clicking switch must toggle between on and off forced-colors pairs"
    );

    // 6. Checkbox: ButtonText indicator border + Highlight (checked, with HighlightText check icon)
    //    or ButtonFace (unchecked), toggling on click.
    let checkbox_rect = bounds(&mut visual, CHECKBOX);
    assert!(contains_rect(card, checkbox_rect), "{context}: checkbox");
    let checkbox_checked = |visual: &mut VisualTestContext| -> bool {
        let local_quads = painted_quads(visual);
        let local = quads_in(&local_quads, checkbox_rect);
        let icons = visual.read(icon_draws_for_test);
        let checked_box = local.iter().any(|quad| {
            quad.solid_bg().map(hsla_bytes) == Some(highlight)
                && quad.has_all_borders()
                && hsla_bytes(quad.border_color) == button_text
        });
        let unchecked_box = local.iter().any(|quad| {
            quad.solid_bg().map(hsla_bytes) == Some(button_face)
                && quad.has_all_borders()
                && hsla_bytes(quad.border_color) == button_text
        });
        if checked_box {
            assert!(
                icons.iter().any(|draw| {
                    draw.id == IconId::from(IconName::Check)
                        && hsla_bytes(draw.color) == highlight_text
                }),
                "{context}: checked checkbox must draw Check icon in HighlightText={highlight_text:?}, got {icons:?}"
            );
            true
        } else if unchecked_box {
            false
        } else {
            panic!("{context}: checkbox indicator did not match forced-colors tokens: {local:#?}");
        }
    };
    let checkbox_before = checkbox_checked(&mut visual);
    click(&mut visual, CHECKBOX);
    visual.simulate_mouse_move(point(px(2.), px(2.)), None, Default::default());
    assert_ne!(
        checkbox_checked(&mut visual),
        checkbox_before,
        "{context}: clicking checkbox must toggle between checked and unchecked forced-colors states"
    );

    // 7. Text input with selection: 1 px WindowText field frame + Highlight selection quad.
    let input_rect = bounds(&mut visual, TEXT_INPUT);
    assert!(contains_rect(card, input_rect), "{context}: text input");
    let field_box = bounds(&mut visual, "text-field-box");
    assert!(
        contains_rect(input_rect, field_box),
        "{context}: text-field-box must sit inside {TEXT_INPUT}"
    );
    let fresh_quads = painted_quads(&mut visual);
    let input_quads = quads_in(&fresh_quads, input_rect);
    assert!(
        input_quads
            .iter()
            .any(|quad| quad.has_all_borders() && hsla_bytes(quad.border_color) == window_text),
        "{context}: text input frame must paint WindowText={window_text:?} border, got {input_quads:#?}"
    );
    assert!(
        input_quads.iter().any(|quad| {
            quad.solid_bg().map(hsla_bytes) == Some(highlight)
                && quad.bounds.size.width > px(0.)
                && quad.bounds.size.height > px(0.)
        }),
        "{context}: text input must show a non-empty Highlight={highlight:?} selection quad, got {input_quads:#?}"
    );

    // 8. Link: RichText link hitbox inside card, Hotlight underline on hover.
    let link_rect = bounds(&mut visual, LINK_HITBOX);
    assert!(contains_rect(card, link_rect), "{context}: link hitbox");
    visual.simulate_mouse_move(link_rect.center(), None, Default::default());
    let hovered_quads = painted_quads(&mut visual);
    let link_quads = quads_in(&hovered_quads, link_rect);
    assert!(
        link_quads
            .iter()
            .any(|quad| quad.has_bottom_border() && hsla_bytes(quad.border_color) == hotlight),
        "{context}: hovering link must paint a Hotlight={hotlight:?} underline, got {link_quads:#?}"
    );
    visual.simulate_mouse_move(point(px(2.), px(2.)), None, Default::default());

    // 9. Disabled control: opaque GrayText border.
    let disabled_rect = bounds(&mut visual, DISABLED_BUTTON);
    assert!(
        contains_rect(card, disabled_rect),
        "{context}: disabled control"
    );
    let disabled_quads = quads_in(&fresh_quads, disabled_rect);
    assert!(
        disabled_quads
            .iter()
            .any(|quad| quad.has_all_borders() && hsla_bytes(quad.border_color) == gray_text),
        "{context}: disabled control must paint GrayText={gray_text:?} border, got {disabled_quads:#?}"
    );

    // 10. Status callout: Window background, WindowText top border and icon.
    let callout_rect = bounds(&mut visual, CALLOUT_SURFACE);
    assert!(
        contains_rect(card, callout_rect),
        "{context}: status callout"
    );
    let callout_frame_quads = painted_quads(&mut visual);
    let callout_quads = quads_in(&callout_frame_quads, callout_rect);
    let callout_icons = visual.read(icon_draws_for_test);
    assert!(
        has_fill_and_border(
            &callout_quads,
            window_color,
            window_text,
            LogicalQuad::has_top_border,
        ),
        "{context}: callout must paint Window={window_color:?} background with WindowText={window_text:?} top border, got {callout_quads:#?}"
    );
    assert!(
        callout_icons.iter().any(|draw| {
            draw.id == IconId::from(IconName::Info) && hsla_bytes(draw.color) == window_text
        }),
        "{context}: callout must draw Info icon in WindowText={window_text:?}, got {callout_icons:?}"
    );

    // 11. Image: real decoded raster pixels inside the card.
    let image_snapshot = probe
        .snapshot(IMAGE_ID)
        .unwrap_or_else(|| panic!("{context}: missing ImageProbe snapshot for {IMAGE_ID}"));
    assert!(
        contains_rect(card, image_snapshot.bounds),
        "{context}: image must sit inside {CARD}"
    );
    match image_snapshot.paint {
        Paint::Raster { rgba_at_origin, .. } => rgba_at_origin,
        other => panic!("{context}: expected decoded raster image for {IMAGE_ID}, got {other:?}"),
    }
}

#[test]
fn unset_is_inert_and_preserves_active_palette_source() {
    let _lock = lock_tests();
    let baseline = BootedTour::open_custom(&[], None, &[], 16., 1400., 2400.).shaped_lines();
    let colors = FakeColors::new(SENTINELS);
    let mut opened = open_tour(BootOptions::new(None), |cx| {
        install(cx, Some(true), &colors);
    });
    let render = RenderTrace::default();
    opened.tour.redraw_capturing(&render);
    assert_eq!(render.snapshot().cards, 0);
    assert!(opened.tour.visual().debug_bounds(CARD).is_none());
    assert_eq!(opened.tour.shaped_lines(), baseline);
    assert_eq!(
        opened.tour.cx.read(active_palette),
        Some(palette(SENTINELS)),
        "unset tour must not overwrite the active palette source"
    );
    assert_eq!(
        colors.reads(),
        8,
        "unset tour must not trigger extra system palette reads"
    );
}

#[test]
fn unknown_case_draws_one_refusal_card_and_leaves_palette_source_untouched() {
    let _lock = lock_tests();
    let baseline = BootedTour::open_custom(&[], None, &[], 16., 1400., 2400.).shaped_lines();
    let colors = FakeColors::new(SENTINELS);
    let mut opened = open_tour(BootOptions::new(Some("unknown-forced-colors-case")), |cx| {
        install(cx, Some(true), &colors);
    });
    let render = RenderTrace::default();
    opened.tour.redraw_capturing(&render);
    assert_eq!(render.snapshot().cards, 1);
    assert!(opened.tour.visual().debug_bounds(CARD).is_none());
    tour_cards_support::assert_refused_page(
        &mut opened.tour,
        &baseline,
        "windows_forced_colors_tour",
        true,
    );
    assert_eq!(
        opened.tour.cx.read(active_palette),
        Some(palette(SENTINELS)),
        "unknown tour case must not alter the active palette source"
    );
}

#[test]
fn every_case_uses_one_template_card_with_unique_a11y_text_ids() {
    let _lock = lock_tests();
    for case in ALL_CASES {
        let _clean = EnvRestore::set(None);
        verify_tour_card_template_with_env(spec(case), case);

        let mut opened = open_tour(BootOptions::new(Some(case)), |_| {});
        let render = RenderTrace::default();
        opened.tour.redraw_capturing(&render);
        assert_eq!(render.snapshot().cards, 1, "{case}: expected one Card");

        let tree = a11y::draw_tree(&mut opened.tour.visual());
        let landmark = a11y::main_landmark_label(&tree.nodes);
        assert_eq!(
            landmark,
            Some(TITLE),
            "{case}: main landmark must use the card title"
        );

        let nodes = opened
            .tour
            .visual()
            .update(|window, _| a11y::text_nodes(window));
        assert!(
            !nodes.is_empty(),
            "{case}: expected semantic text nodes for Headline/StatusLine"
        );
        let mut seen = HashSet::new();
        for node in &nodes {
            assert!(
                seen.insert(node.0),
                "{case}: duplicate text accessibility id {:?} in {nodes:#?}",
                node.0
            );
        }
    }
}

#[test]
fn live_case_reads_real_path_draws_eight_swatches_controls_and_handles_no_palette() {
    let _lock = lock_tests();

    // 1. Live with an active system palette (SENTINELS): reads through the real path.
    let colors = FakeColors::new(SENTINELS);
    let mut live_on = open_tour(BootOptions::new(Some("live")), |cx| {
        install(cx, Some(true), &colors);
    });
    assert_eq!(
        live_on.tour.cx.read(active_palette),
        Some(palette(SENTINELS)),
        "live case must read the active system palette without replacing it"
    );
    assert!(live_on.tour.cx.read(forced_colors_active));
    assert_swatches_match(&mut live_on.tour, SENTINELS, "live(SENTINELS)");
    let forced_pixels = assert_controls_match_palette(
        &mut live_on.tour,
        &live_on.probe,
        SENTINELS,
        "live(SENTINELS)",
    );

    // Live switch while open: SENTINELS -> DUSK.
    colors.show(DUSK);
    live_on.tour.cx.update(|cx| notify(cx, Some(true)));
    settle(&mut live_on.tour);
    assert_eq!(live_on.tour.cx.read(active_palette), Some(palette(DUSK)));
    assert_swatches_match(&mut live_on.tour, DUSK, "live(DUSK)");
    let dusk_pixels =
        assert_controls_match_palette(&mut live_on.tour, &live_on.probe, DUSK, "live(DUSK)");
    assert_eq!(
        dusk_pixels, forced_pixels,
        "raster image pixels must stay untouched across live palette changes"
    );

    // Turn off while open: card reports no active palette and raster pixels remain unchanged.
    colors.show(NORMAL);
    live_on.tour.cx.update(|cx| notify(cx, Some(false)));
    settle(&mut live_on.tour);
    assert_eq!(live_on.tour.cx.read(active_palette), None);
    assert!(!live_on.tour.cx.read(forced_colors_active));
    let off_lines = live_on.tour.shaped_lines();
    assert_no_palette_message(&off_lines, "live(turned off)");
    let off_pixels = match live_on
        .probe
        .snapshot(IMAGE_ID)
        .expect("image snapshot")
        .paint
    {
        Paint::Raster { rgba_at_origin, .. } => rgba_at_origin,
        other => panic!("expected raster image after turning forced colors off, got {other:?}"),
    };
    assert_eq!(
        off_pixels, forced_pixels,
        "raster image pixels under forced colors must match normal theme pixels"
    );

    // 2. Live with no system palette at startup: says so clearly.
    let mut live_off = open_tour(BootOptions::new(Some("live")), |cx| {
        notify(cx, Some(false));
    });
    assert_eq!(live_off.tour.cx.read(active_palette), None);
    assert!(!live_off.tour.cx.read(forced_colors_active));
    assert_eq!(live_off.tour.cx.read(active_theme), "One Dark");
    let lines = live_off.tour.shaped_lines();
    assert_no_palette_message(&lines, "live(no palette at startup)");
    let startup_off_pixels = match live_off
        .probe
        .snapshot(IMAGE_ID)
        .expect("image snapshot without palette")
        .paint
    {
        Paint::Raster { rgba_at_origin, .. } => rgba_at_origin,
        other => panic!("expected raster image without palette, got {other:?}"),
    };
    assert_eq!(
        startup_off_pixels, forced_pixels,
        "forced colors must not recolor the tour's raster image"
    );
}

#[test]
fn fixed_palette_cases_deliver_documented_palettes_through_part_a_and_color_controls() {
    let _lock = lock_tests();
    let mut reference_pixels: Option<[u8; 4]> = None;

    for fixed in &FIXED_CASES {
        let mut opened = open_tour(BootOptions::new(Some(fixed.case)), |_| {});
        assert_eq!(
            opened.tour.cx.read(active_palette),
            Some(palette(fixed.roles)),
            "{}: must deliver the documented palette through part A's delivery path",
            fixed.case
        );
        assert!(
            opened.tour.cx.read(forced_colors_active),
            "{}: forced_colors_active must be true",
            fixed.case
        );
        assert!(
            opened.tour.cx.read(high_contrast),
            "{}: high_contrast must be true",
            fixed.case
        );

        assert_swatches_match(&mut opened.tour, fixed.roles, fixed.case);
        let pixels =
            assert_controls_match_palette(&mut opened.tour, &opened.probe, fixed.roles, fixed.case);
        match reference_pixels {
            Some(expected) => assert_eq!(
                pixels, expected,
                "{}: raster image pixels must stay untouched across fixed palettes",
                fixed.case
            ),
            None => reference_pixels = Some(pixels),
        }
    }
}

fn step_and_measure(tour: &mut BootedTour, selector: &'static str) -> (usize, usize, Vec<String>) {
    capture_trace(|trace| {
        let mut visual = tour.visual();
        click(&mut visual, selector);
        drop(visual);
        settle(tour);
        (
            count_groups(trace, "a11y-apply"),
            count_groups(trace, "color-snapshot"),
            forced_colors_fields(trace, "a11y-apply"),
        )
    })
}

#[test]
fn transition_steps_through_two_palettes_duplicate_and_off_with_exact_apply_counts() {
    let _lock = lock_tests();

    // Baseline normal dark theme background for restoration check.
    let normal_bg = {
        let baseline = open_tour(BootOptions::new(None), |cx| {
            notify(cx, Some(false));
        });
        assert_eq!(baseline.tour.cx.read(active_theme), "One Dark");
        baseline
            .tour
            .cx
            .read(|cx| hsla_bytes(color("background", cx).expect("One Dark background")))
    };

    // 1. Default `system` policy: AQUATIC -> DUSK -> duplicate -> off (One Dark) -> AQUATIC.
    let mut opened = open_tour(BootOptions::new(Some("transition")), |_| {});
    assert_eq!(opened.tour.cx.read(active_palette), Some(palette(AQUATIC)));
    assert!(opened.tour.cx.read(forced_colors_active));
    assert_swatches_match(&mut opened.tour, AQUATIC, "transition(initial)");
    assert_controls_match_palette(
        &mut opened.tour,
        &opened.probe,
        AQUATIC,
        "transition(initial)",
    );

    let (applies, snapshots, fields) = step_and_measure(&mut opened.tour, STEP_SECOND);
    assert_eq!(applies, 1, "switching to second palette applies once");
    assert_eq!(snapshots, 1, "switching to second palette rebuilds once");
    assert_eq!(fields, vec!["true"]);
    assert_eq!(opened.tour.cx.read(active_palette), Some(palette(DUSK)));
    assert!(opened.tour.cx.read(forced_colors_active));
    assert_swatches_match(&mut opened.tour, DUSK, "transition(second)");
    assert_controls_match_palette(&mut opened.tour, &opened.probe, DUSK, "transition(second)");

    let (applies, snapshots, fields) = step_and_measure(&mut opened.tour, STEP_DUPLICATE);
    assert_eq!(applies, 0, "duplicate notification must not apply");
    assert_eq!(snapshots, 0, "duplicate notification must not rebuild");
    assert!(fields.is_empty());
    assert_eq!(opened.tour.cx.read(active_palette), Some(palette(DUSK)));
    assert!(opened.tour.cx.read(forced_colors_active));

    let (applies, snapshots, fields) = step_and_measure(&mut opened.tour, STEP_OFF);
    assert_eq!(applies, 1, "turning forced colors off applies once");
    assert_eq!(snapshots, 1, "turning forced colors off rebuilds once");
    assert_eq!(fields, vec!["false"]);
    assert_eq!(opened.tour.cx.read(active_palette), None);
    assert!(!opened.tour.cx.read(forced_colors_active));
    assert!(!opened.tour.cx.read(high_contrast));
    assert_eq!(opened.tour.cx.read(active_theme), "One Dark");
    let restored_bg = opened
        .tour
        .cx
        .read(|cx| hsla_bytes(color("background", cx).expect("restored background")));
    assert_eq!(
        restored_bg, normal_bg,
        "turning forced colors off must restore the bundled theme colors"
    );
    let off_lines = opened.tour.shaped_lines();
    assert_no_palette_message(&off_lines, "transition(off)");

    let (applies, snapshots, fields) = step_and_measure(&mut opened.tour, STEP_FIRST);
    assert_eq!(applies, 1, "returning to first palette applies once");
    assert_eq!(snapshots, 1, "returning to first palette rebuilds once");
    assert_eq!(fields, vec!["true"]);
    assert_eq!(opened.tour.cx.read(active_palette), Some(palette(AQUATIC)));
    assert!(opened.tour.cx.read(forced_colors_active));
    assert_swatches_match(&mut opened.tour, AQUATIC, "transition(first again)");

    // 2. Explicit `on` policy: stepping off restores today's bundled high-contrast theme.
    let mut forced_on = open_tour(BootOptions::new(Some("transition")).policy("on"), |_| {});
    assert_eq!(
        forced_on.tour.cx.read(active_palette),
        Some(palette(AQUATIC))
    );
    let (applies, snapshots, fields) = step_and_measure(&mut forced_on.tour, STEP_OFF);
    assert_eq!(applies, 1);
    assert_eq!(snapshots, 1);
    assert_eq!(fields, vec!["false"]);
    assert_eq!(forced_on.tour.cx.read(active_palette), None);
    assert!(!forced_on.tour.cx.read(forced_colors_active));
    assert!(forced_on.tour.cx.read(high_contrast));
    assert_eq!(forced_on.tour.cx.read(active_theme), "Dark High Contrast");
}

#[test]
fn unavailable_case_uses_bundled_high_contrast_theme_with_no_palette() {
    let _lock = lock_tests();
    let mut opened = open_tour(BootOptions::new(Some("unavailable")), |_| {});
    assert_eq!(opened.tour.cx.read(active_palette), None);
    assert!(!opened.tour.cx.read(forced_colors_active));
    assert!(opened.tour.cx.read(high_contrast));
    assert_eq!(opened.tour.cx.read(active_theme), "Dark High Contrast");

    let lines = opened.tour.shaped_lines();
    assert_no_palette_message(&lines, "unavailable");

    // Switching mode to light keeps the bundled high-contrast theme without forced colors.
    opened.tour.app.write_settings(
        &mut opened.tour.cx,
        json!({
            "theme": {
                "ui_font_size": 16.,
                "ui_density": "default",
                "mode": "light",
            },
            "accessibility": {
                "high_contrast": "system",
                "scale_text": false,
            }
        }),
    );
    settle(&mut opened.tour);
    assert_eq!(opened.tour.cx.read(active_palette), None);
    assert!(!opened.tour.cx.read(forced_colors_active));
    assert!(opened.tour.cx.read(high_contrast));
    assert_eq!(opened.tour.cx.read(active_theme), "Light High Contrast");
}

struct RinglessOverflowCard {
    focus: FocusHandle,
}

impl Render for RinglessOverflowCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let outline = color("border_focused", cx).expect("border_focused color");
        Card::new()
            .debug_selector(|| "ringless-card".into())
            .child(
                div()
                    .debug_selector(|| "ringless-title".into())
                    .child(Headline::new("Ringless fixture").size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "ringless-group-0".into())
                    .h(px(280.))
                    .child(
                        SectionHeader::new("Static outline")
                            .debug_selector("ringless-group-0-heading"),
                    )
                    .child(div().w(px(32.)).h(px(24.)).border_1().border_color(outline)),
            ))
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "ringless-group-1".into())
                    .h(px(280.))
                    .child(
                        SectionHeader::new("Missing focus ring")
                            .debug_selector("ringless-group-1-heading"),
                    )
                    .child(CardScroll::focus_target(
                        div()
                            .id("ringless-control")
                            .debug_selector(|| "ringless-control".into())
                            .track_focus(&self.focus)
                            .w(px(120.))
                            .h(px(28.))
                            .border_1()
                            .border_color(outline),
                    )),
            ))
    }
}

fn init_ringless_overflow_card(cx: &mut App, ext: &yard_shell::Extension) {
    ext.register(cx, "ringless_fixture.card", &[], |_, _, _, cx| {
        let view = cx.new(|cx| RinglessOverflowCard {
            focus: cx.focus_handle().tab_index(0).tab_stop(true),
        });
        cx.new(|_| CardScroll::new(view).with_title(|_| "Ringless fixture".into()))
            .into()
    });
    ext.register_title::<CardScroll>(cx, "ringless_fixture.card");
    ext.place_root(cx, "ringless-fixture", "ringless_fixture.card");
}

fn open_ringless_card(forced: bool) -> BootedTour {
    let _clear = tour_cards_support::EnvGuard::set(None);
    let text = Arc::new(TextRecorder::default());
    let mut cx =
        TestAppContext::build_with_text_system(gpui::TestDispatcher::new(0), None, text.clone());
    let colors = FakeColors::new(AQUATIC);
    cx.update(|cx| {
        if forced {
            install(cx, Some(true), &colors);
        } else {
            notify(cx, Some(false));
        }
    });
    let app = TestApp::builder()
        .application(yard::startup::application())
        .menus(tour_cards_support::no_menus)
        .settings(json!({
            "theme": {
                "ui_font_size": 16.,
                "ui_density": "default",
                "mode": "dark",
            },
            "accessibility": {
                "high_contrast": "system",
                "scale_text": false,
            }
        }))
        .extension("ringless_fixture", init_ringless_overflow_card)
        .boot(&mut cx);
    let window: AnyWindowHandle = app.window().into();
    resize(window, &mut cx, 1400., 2400.);
    let mut tour = BootedTour { cx, app, text };
    settle(&mut tour);
    tour
}

#[test]
fn focus_detector_ignores_outlines_and_catches_missing_focus_rings() {
    let _lock = lock_tests();

    // 1. Under forced colors (`aquatic`), blurred swatches and static borders produce no focus rings,
    //    and Tabbing identifies only the focused control's ring inside group 1 (never group 0).
    let mut aquatic = open_tour(BootOptions::new(Some("aquatic")), |_| {});
    let window: AnyWindowHandle = aquatic.tour.app.window().into();
    let mut visual = aquatic.tour.visual();
    visual.update(|window, cx| window.blur(cx));
    draw(window, &mut aquatic.tour.cx);
    let card = bounds(&mut visual, CARD);
    let group_0 = bounds(&mut visual, "windows-forced-colors-tour-group-0");
    let group_1 = bounds(&mut visual, "windows-forced-colors-tour-group-1");
    assert!(
        focused_border_quads_in(&mut visual, card).is_empty(),
        "blurred forced-colors card must report no focus rings despite WindowText swatch/control outlines",
    );

    visual.update(|window, _| window.activate_window());
    draw(window, &mut aquatic.tour.cx);
    let mut seen: Vec<FocusHandle> = Vec::new();
    let mut group_1_hits = 0usize;
    for _ in 0..40 {
        press_key(&mut visual, "tab");
        draw(window, &mut aquatic.tour.cx);
        let Some(handle) = visual.update(|window, cx| window.focused(cx)) else {
            continue;
        };
        if seen.contains(&handle) {
            break;
        }
        seen.push(handle);
        let rings = focused_border_quads_in(&mut visual, card);
        if let Some(&(ring, _)) = rings.first() {
            assert!(
                rings.iter().all(|(other, _)| same_rect(*other, ring)),
                "forced-colors focus detector must identify only the focused control's ring, got {rings:?}",
            );
            assert!(
                !contains_rect(group_0, ring),
                "swatch group must never be reported as a focus ring: {ring:?}",
            );
            assert!(
                contains_rect(group_1.dilate(px(3.)), ring),
                "focused ring {ring:?} must stay within group-1 ({group_1:?})",
            );
            group_1_hits += 1;
        }
    }
    assert_eq!(
        group_1_hits, 4,
        "expected keyboard focus rings for all 4 tabbable group-1 controls (Switch, Checkbox, TextField, Link) under forced colors",
    );
    drop(visual);

    // 2. Under forced colors (`transition`), Tabbing locates focus rings in both group 1 and group 2
    //    without ever unioning across groups.
    let mut transition = open_tour(BootOptions::new(Some("transition")), |_| {});
    let window: AnyWindowHandle = transition.tour.app.window().into();
    let mut visual = transition.tour.visual();
    visual.update(|window, cx| {
        window.blur(cx);
        window.activate_window();
    });
    draw(window, &mut transition.tour.cx);
    let card = bounds(&mut visual, CARD);
    let group_1 = bounds(&mut visual, "windows-forced-colors-tour-group-1");
    let group_2 = bounds(&mut visual, "windows-forced-colors-tour-group-2");
    let mut seen: Vec<FocusHandle> = Vec::new();
    let mut g1 = 0usize;
    let mut g2 = 0usize;
    for _ in 0..40 {
        press_key(&mut visual, "tab");
        draw(window, &mut transition.tour.cx);
        let Some(handle) = visual.update(|window, cx| window.focused(cx)) else {
            continue;
        };
        if seen.contains(&handle) {
            break;
        }
        seen.push(handle);
        let rings = focused_border_quads_in(&mut visual, card);
        if let Some(&(ring, _)) = rings.first() {
            assert!(
                rings.iter().all(|(other, _)| same_rect(*other, ring)),
                "transition card must report only the focused control's ring per Tab stop, got {rings:?}",
            );
            let in_g1 = contains_rect(group_1.dilate(px(3.)), ring);
            let in_g2 = contains_rect(group_2.dilate(px(3.)), ring);
            assert!(
                in_g1 ^ in_g2,
                "focused ring {ring:?} must belong to exactly one group (g1={group_1:?}, g2={group_2:?})",
            );
            if in_g1 {
                g1 += 1;
            } else {
                g2 += 1;
            }
        }
    }
    assert!(
        g1 == 4 && g2 == 4,
        "transition case must detect focus stops in both group-1 (expected 4, got {g1}) and group-2 (expected 4, got {g2})",
    );
    drop(visual);

    // 3. Missing focus rings must still fail detection in both normal themes and forced colors,
    //    even when static outlines share the border_focused / WindowText color.
    for forced in [false, true] {
        let mut ringless = open_ringless_card(forced);
        let window: AnyWindowHandle = ringless.app.window().into();
        let mut visual = ringless.visual();
        let card = bounds(&mut visual, "ringless-card");
        assert!(
            card.size.height > px(480.),
            "ringless fixture card must overflow 480 px (got {:?}, forced={forced})",
            card.size.height,
        );
        visual.update(|window, _| window.activate_window());
        draw(window, &mut ringless.cx);
        press_key(&mut visual, "tab");
        draw(window, &mut ringless.cx);
        assert!(
            visual.update(|window, cx| window.focused(cx)).is_some(),
            "ringless fixture control must be keyboard focusable (forced={forced})",
        );
        if forced {
            assert!(
                focused_border_quads_in(&mut visual, card).is_empty(),
                "single-stroke WindowText borders must not satisfy forced-colors focus ring detection",
            );
        }
        drop(visual);

        let result = catch_unwind(AssertUnwindSafe(|| {
            verify_keyboard_reveal_in_overflowing_card(
                "ringless_fixture",
                "ringless-card",
                &[
                    ("ringless-group-0", "ringless-group-0-heading", None),
                    ("ringless-group-1", "ringless-group-1-heading", None),
                ],
                &[],
                true,
                &mut ringless,
            );
        }));
        let err = result.expect_err("template focus check must catch a missing focus ring");
        let message = err
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| err.downcast_ref::<&str>().copied())
            .unwrap_or("");
        assert!(
            message.contains("must expose keyboard focus stops inside its groups"),
            "expected missing-focus-stop failure (forced={forced}), got {message:?}",
        );
    }
}

#[test]
fn hovering_resting_list_row_on_tour_card_adds_outline_without_highlight_fill() {
    let _lock = lock_tests();
    let mut failures = Vec::new();

    for fixed in &FIXED_CASES {
        let opened = open_tour(BootOptions::new(Some(fixed.case)), |_| {});
        let window_bg = role_bytes(fixed.roles, SystemColorRole::Window);
        let window_text = role_bytes(fixed.roles, SystemColorRole::WindowText);
        let highlight = role_bytes(fixed.roles, SystemColorRole::Highlight);
        let highlight_text = role_bytes(fixed.roles, SystemColorRole::HighlightText);

        let mut visual = opened.tour.visual();
        let resting_rect = bounds(&mut visual, RESTING_ROW);
        let selected_rect = bounds(&mut visual, SELECTED_ROW);

        visual.simulate_mouse_move(resting_rect.center(), None, Default::default());
        let quads = painted_quads(&mut visual);

        let resting_quads = quads_in(&quads, resting_rect);
        let resting_fills: Vec<[u8; 4]> = resting_quads
            .iter()
            .filter_map(|q| q.solid_bg().map(hsla_bytes))
            .collect();
        if resting_fills.contains(&highlight) {
            failures.push(format!(
                "{}: hovered resting row must not fill with Highlight ({highlight:?}), got fills {resting_fills:?}",
                fixed.case
            ));
        }
        if !resting_fills.contains(&window_bg) {
            failures.push(format!(
                "{}: hovered resting row must keep Window ({window_bg:?}) fill, got {resting_fills:?}",
                fixed.case
            ));
        }
        if !resting_quads
            .iter()
            .any(|q| q.has_all_borders() && hsla_bytes(q.border_color) == window_text)
        {
            failures.push(format!(
                "{}: hovered resting row must paint a 4-sided WindowText ({window_text:?}) hover outline, got {resting_quads:#?}",
                fixed.case
            ));
        }

        // Selected row stays Highlight with HighlightText leading rail.
        let selected_quads = quads_in(&quads, selected_rect);
        if !has_fill_and_border(
            &selected_quads,
            highlight,
            highlight_text,
            LogicalQuad::has_left_border,
        ) {
            failures.push(format!(
                "{}: selected row must keep Highlight ({highlight:?}) fill and HighlightText ({highlight_text:?}) rail",
                fixed.case
            ));
        }
    }

    assert!(
        failures.is_empty(),
        "hovered resting list row on tour card failures:\n{}",
        failures.join("\n"),
    );
}
