use gpui::{
    AppContext, Bounds, Hsla, IntoElement, KeyUpEvent, Keystroke, Pixels, Quad, Styled,
    TestAppContext, VisualTestContext, px, size,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_settings::Settings;
use yard_shell::Extension;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-settings-nav-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum SortOrder {
    #[default]
    Name,
    Date,
}

/// Alpha section
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct AlphaSettings {
    /// Greeting text.
    a_greeting: String,
    /// Show preview.
    b_preview: bool,
    /// Sort order.
    c_order: SortOrder,
}

impl Default for AlphaSettings {
    fn default() -> Self {
        Self {
            a_greeting: "hi".into(),
            b_preview: false,
            c_order: SortOrder::Name,
        }
    }
}

impl Settings for AlphaSettings {
    const KEY: &'static str = "alpha";
}

/// Beta section
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct BetaSettings {
    /// Enable beta.
    enabled: bool,
}

impl Settings for BetaSettings {
    const KEY: &'static str = "beta";
}

/// Gamma section
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct GammaSettings {
    /// Enable gamma.
    flag: bool,
}

impl Settings for GammaSettings {
    const KEY: &'static str = "gamma";
}

/// Long section with enough fields to overflow the settings viewport.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct LongSettings {
    f01: String,
    f02: bool,
    f03: String,
    f04: bool,
    f05: String,
    f06: bool,
    f07: String,
    f08: bool,
    f09: String,
    f10: bool,
    f11: String,
    f12: bool,
    f13: String,
    f14: String,
}

impl Settings for LongSettings {
    const KEY: &'static str = "long";
}

struct Card;

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().size_full()
    }
}

fn press_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .expect("valid keystroke")
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(KeyUpEvent { keystroke });
}

fn draw_frames(
    window: gpui::WindowHandle<yard_shell::Shell>,
    cx: &mut TestAppContext,
    frames: usize,
) {
    for _ in 0..frames {
        gpui::AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| {
                window.simulate_next_frame(cx);
                window.refresh();
                let _ = window.draw(cx);
            })
            .unwrap();
        cx.run_until_parked();
    }
}

fn has_border(quad: &Quad) -> bool {
    quad.border_widths.top.as_f32() > 0.
        || quad.border_widths.right.as_f32() > 0.
        || quad.border_widths.bottom.as_f32() > 0.
        || quad.border_widths.left.as_f32() > 0.
}

fn has_focus_ring_in(
    quads: &[Quad],
    bounds: Bounds<Pixels>,
    scale_factor: f32,
    border_focused: Hsla,
) -> bool {
    const TOLERANCE: f32 = 4.0;
    quads.iter().any(|quad| {
        if quad.border_color != border_focused || !has_border(quad) {
            return false;
        }
        let in_pixels = quad.bounds.map(|edge| px(edge.as_f32() / scale_factor));
        f32::from(in_pixels.left()) >= f32::from(bounds.left()) - TOLERANCE
            && f32::from(in_pixels.top()) >= f32::from(bounds.top()) - TOLERANCE
            && f32::from(in_pixels.right()) <= f32::from(bounds.right()) + TOLERANCE
            && f32::from(in_pixels.bottom()) <= f32::from(bounds.bottom()) + TOLERANCE
    })
}

fn ring_visible_on(visual: &mut VisualTestContext, selector: &'static str) -> bool {
    let Some(bounds) = visual.debug_bounds(selector) else {
        return false;
    };
    let (quads, scale, border_focused) = visual.update(|window, cx| {
        (
            window.painted_quads(),
            window.scale_factor(),
            yard_ui::palette(cx).border_focused,
        )
    });
    has_focus_ring_in(&quads, bounds, scale, border_focused)
}

fn focused_selector(
    visual: &mut VisualTestContext,
    candidates: &[&'static str],
) -> Option<&'static str> {
    candidates
        .iter()
        .copied()
        .find(|selector| ring_visible_on(visual, selector))
}

#[gpui::test]
fn tab_moves_through_section_list_and_fields_in_order(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let settings_path = temp.path().join("settings.json");
    // Modify `alpha.a_greeting` so its Reset button is visible in the field list.
    fs::write(
        &settings_path,
        "{\n  \"alpha\": { \"a_greeting\": \"custom\" }\n}\n",
    )
    .unwrap();

    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings_path.clone());
        yard_settings::watch(cx);
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_ui::bind_text_input_keys(cx);

        let editor = Extension::new(cx, "settings_editor").unwrap();
        settings_editor::init(cx, &editor);

        let alpha = Extension::new(cx, "alpha").unwrap();
        alpha.register_editable_settings::<AlphaSettings>(cx);
        let beta = Extension::new(cx, "beta").unwrap();
        beta.register_editable_settings::<BetaSettings>(cx);

        let sample = Extension::new(cx, "sample").unwrap();
        sample.register(cx, "sample.card", &[], |_, _, _, cx| {
            cx.new(|_| Card).into()
        });
        sample.place_root(cx, "root", "sample.card");
    });

    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        cx.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        cx.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    cx.simulate_window_resize(window.into(), size(px(1000.), px(800.)));
    draw_frames(window, cx, 1);

    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.dispatch_action(settings_editor::Open);
    draw_frames(window, cx, 2);
    assert!(
        visual.update(|window, cx| !yard_shell::has_modal(window, cx)
            && !yard_shell::open_pages(window, cx).is_empty())
    );

    let at = visual
        .debug_bounds("settings-nav:app:alpha")
        .expect("Alpha page")
        .center();
    visual.simulate_click(at, Default::default());
    draw_frames(window, cx, 2);
    visual.simulate_keystrokes("shift-tab");

    // Part B: the section list is a single Tab stop (roving focus), so Tab visits the
    // active section once and skips non-active section rows.
    let expected_tab_stops = [
        "settings-nav:app:alpha",
        "reset:alpha.a_greeting",
        "field:alpha.a_greeting",
        "field:alpha.b_preview",
        "field:alpha.c_order",
    ];
    for selector in expected_tab_stops {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "{selector} must be drawn in the open settings editor"
        );
    }
    assert!(
        visual.debug_bounds("settings-nav:app:beta").is_some(),
        "settings-nav:app:beta must be drawn in the open settings editor"
    );

    let tracked = [
        "settings-nav:app:alpha",
        "settings-nav:app:beta",
        "reset:alpha.a_greeting",
        "field:alpha.a_greeting",
        "field:alpha.b_preview",
        "field:alpha.c_order",
    ];

    // Walk one full Tab cycle through the settings editor and record the order
    // in which the section list and fields receive keyboard focus.
    let mut first_stop = None;
    let mut visited = Vec::new();
    for _ in 0..20 {
        visual.simulate_keystrokes("tab");
        draw_frames(window, cx, 1);
        let current = visual.update(|window, cx| window.focused(cx));
        if first_stop.is_none() {
            first_stop = current.clone();
        } else if current == first_stop {
            break;
        }
        if let Some(selector) = focused_selector(&mut visual, &tracked) {
            visited.push(selector);
        }
    }

    for selector in expected_tab_stops {
        assert_eq!(
            visited.iter().filter(|&&seen| seen == selector).count(),
            1,
            "{selector} must be visited once in one Tab cycle: {visited:#?}"
        );
    }
    assert!(
        !visited.contains(&"settings-nav:app:beta"),
        "section list must be a single Tab stop (Tab must not visit settings-nav:app:beta): {visited:#?}"
    );

    let pos = |selector: &str| {
        visited
            .iter()
            .position(|&seen| seen == selector)
            .unwrap_or_else(|| panic!("{selector} in {visited:#?}"))
    };

    // The section list comes first, followed by every field (and its Reset button) in order.
    assert!(
        pos("settings-nav:app:alpha") < pos("reset:alpha.a_greeting")
            && pos("settings-nav:app:alpha") < pos("field:alpha.a_greeting"),
        "section list precedes the open section's fields: {visited:#?}"
    );
    assert!(
        pos("reset:alpha.a_greeting") < pos("field:alpha.b_preview")
            && pos("field:alpha.a_greeting") < pos("field:alpha.b_preview"),
        "a_greeting and its Reset button precede b_preview: {visited:#?}"
    );
    assert!(
        pos("field:alpha.b_preview") < pos("field:alpha.c_order"),
        "b_preview precedes c_order: {visited:#?}"
    );

    // Tab to the Switch and toggle it via Space.
    let mut reached_switch = false;
    for _ in 0..20 {
        if ring_visible_on(&mut visual, "field:alpha.b_preview") {
            reached_switch = true;
            break;
        }
        visual.simulate_keystrokes("tab");
        draw_frames(window, cx, 1);
    }
    assert!(reached_switch, "Tab reaches field:alpha.b_preview");
    press_key(&mut visual, "space");
    draw_frames(window, cx, 2);
    cx.read(|cx| {
        assert!(
            yard_settings::get::<AlphaSettings>(cx).b_preview,
            "Space toggles the focused settings switch"
        );
    });

    // Tab to the Reset button and activate it via Enter.
    let mut reached_reset = false;
    for _ in 0..20 {
        if ring_visible_on(&mut visual, "reset:alpha.a_greeting") {
            reached_reset = true;
            break;
        }
        visual.simulate_keystrokes("tab");
        draw_frames(window, cx, 1);
    }
    assert!(reached_reset, "Tab reaches reset:alpha.a_greeting");
    press_key(&mut visual, "enter");
    draw_frames(window, cx, 2);
    cx.read(|cx| {
        assert_eq!(
            yard_settings::get::<AlphaSettings>(cx).a_greeting,
            "hi",
            "Enter on the focused Reset button restores the default value"
        );
    });
}

#[gpui::test]
fn section_list_arrows_move_and_change_shown_section(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let settings_path = temp.path().join("settings.json");
    fs::write(
        &settings_path,
        "{\n  \"alpha\": { \"a_greeting\": \"abcd\" }\n}\n",
    )
    .unwrap();

    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings_path.clone());
        yard_settings::watch(cx);
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_ui::bind_text_input_keys(cx);

        let editor = Extension::new(cx, "settings_editor").unwrap();
        settings_editor::init(cx, &editor);

        let alpha = Extension::new(cx, "alpha").unwrap();
        alpha.register_editable_settings::<AlphaSettings>(cx);
        let beta = Extension::new(cx, "beta").unwrap();
        beta.register_editable_settings::<BetaSettings>(cx);
        let gamma = Extension::new(cx, "gamma").unwrap();
        gamma.register_editable_settings::<GammaSettings>(cx);

        let sample = Extension::new(cx, "sample").unwrap();
        sample.register(cx, "sample.card", &[], |_, _, _, cx| {
            cx.new(|_| Card).into()
        });
        sample.place_root(cx, "root", "sample.card");
    });

    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        cx.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        cx.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    cx.simulate_window_resize(window.into(), size(px(1000.), px(800.)));
    draw_frames(window, cx, 1);

    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.dispatch_action(settings_editor::Open);
    draw_frames(window, cx, 2);
    assert!(
        visual.update(|window, cx| !yard_shell::has_modal(window, cx)
            && !yard_shell::open_pages(window, cx).is_empty())
    );
    let at = visual
        .debug_bounds("settings-nav:app:alpha")
        .expect("Alpha page")
        .center();
    visual.simulate_click(at, Default::default());
    draw_frames(window, cx, 2);
    assert!(visual.debug_bounds("field:alpha.a_greeting").is_some());
    assert!(visual.debug_bounds("field:beta.enabled").is_none());
    assert!(visual.debug_bounds("field:gamma.flag").is_none());

    // Tab into the section list (lands on settings-nav:app:alpha).
    let mut reached_sections = false;
    for _ in 0..10 {
        visual.simulate_keystrokes("tab");
        draw_frames(window, cx, 1);
        if ring_visible_on(&mut visual, "settings-nav:app:alpha") {
            reached_sections = true;
            break;
        }
    }
    assert!(
        reached_sections,
        "Tab enters the section list on settings-nav:app:alpha"
    );

    // Down moves to settings-nav:app:beta and switches the shown section to beta.
    visual.simulate_keystrokes("down");
    draw_frames(window, cx, 2);
    assert!(
        ring_visible_on(&mut visual, "settings-nav:app:beta"),
        "Down moves focus to settings-nav:app:beta"
    );
    assert!(
        visual.debug_bounds("field:beta.enabled").is_some()
            && visual.debug_bounds("field:alpha.a_greeting").is_none(),
        "Down in the settings section list must change the shown section to beta"
    );

    // Down moves to settings-nav:app:gamma and switches the shown section to gamma.
    visual.simulate_keystrokes("down");
    draw_frames(window, cx, 2);
    assert!(ring_visible_on(&mut visual, "settings-nav:app:gamma"));
    assert!(
        visual.debug_bounds("field:gamma.flag").is_some()
            && visual.debug_bounds("field:beta.enabled").is_none(),
        "Down in the settings section list must change the shown section to gamma"
    );

    // The last application page is Gamma; System precedes the application group.
    visual.simulate_keystrokes("down");
    draw_frames(window, cx, 1);
    assert!(ring_visible_on(&mut visual, "settings-nav:app:gamma"));
    // Up moves back to settings-nav:app:beta and switches the shown section back to beta.
    visual.simulate_keystrokes("up");
    draw_frames(window, cx, 2);
    assert!(ring_visible_on(&mut visual, "settings-nav:app:beta"));
    assert!(
        visual.debug_bounds("field:beta.enabled").is_some(),
        "Up in the settings section list must change the shown section back to beta"
    );

    // No General sections are registered here: Home reaches Extensions, then app pages.
    visual.simulate_keystrokes("home");
    draw_frames(window, cx, 2);
    assert!(ring_visible_on(&mut visual, "settings-nav:extensions"));
    assert!(
        visual.debug_bounds("field:extensions.alpha").is_some(),
        "Home jumps to Extensions, before application pages"
    );

    visual.simulate_keystrokes("end");
    draw_frames(window, cx, 2);
    assert!(ring_visible_on(&mut visual, "settings-nav:app:gamma"));
    assert!(
        visual.debug_bounds("field:gamma.flag").is_some(),
        "End jumps to the last application page (Gamma)"
    );

    // Tab leaves page navigation directly to Gamma's first field.
    visual.simulate_keystrokes("tab");
    draw_frames(window, cx, 1);
    assert!(
        ring_visible_on(&mut visual, "field:gamma.flag"),
        "Tab must leave the section list directly to the open section's first field"
    );

    // Switch back to alpha and verify arrows in alpha's TextInput do not leak to the section list.
    let at = visual
        .debug_bounds("settings-nav:app:alpha")
        .unwrap()
        .center();
    visual.simulate_click(at, Default::default());
    draw_frames(window, cx, 2);
    let mut reached_input = false;
    for _ in 0..10 {
        visual.simulate_keystrokes("tab");
        draw_frames(window, cx, 1);
        if ring_visible_on(&mut visual, "field:alpha.a_greeting") {
            reached_input = true;
            break;
        }
    }
    assert!(reached_input, "Tab reaches field:alpha.a_greeting");

    visual.simulate_keystrokes("end");
    visual.simulate_keystrokes("left");
    visual.simulate_keystrokes("left");
    visual.simulate_input("X");
    visual.simulate_keystrokes("right");
    visual.simulate_input("Y");
    visual.simulate_keystrokes("up");
    visual.simulate_keystrokes("down");
    visual.simulate_keystrokes("home");
    visual.simulate_input("^");
    visual.simulate_keystrokes("end");
    visual.simulate_input("$");
    press_key(&mut visual, "enter");
    draw_frames(window, cx, 2);

    assert!(
        visual.debug_bounds("field:alpha.a_greeting").is_some()
            && visual.debug_bounds("field:beta.enabled").is_none(),
        "arrows in a settings TextInput must not change the shown section"
    );
    cx.read(|cx| {
        assert_eq!(
            yard_settings::get::<AlphaSettings>(cx).a_greeting,
            "^abXcYd$",
            "arrows and Home/End in a settings TextInput must move the caret"
        );
    });
}

#[gpui::test]
fn tabbing_to_an_offscreen_field_scrolls_it_into_view(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let settings_path = temp.path().join("settings.json");
    fs::write(&settings_path, "{}\n").unwrap();

    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings_path.clone());
        yard_settings::watch(cx);
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_ui::bind_text_input_keys(cx);

        let editor = Extension::new(cx, "settings_editor").unwrap();
        settings_editor::init(cx, &editor);

        let long = Extension::new(cx, "long").unwrap();
        long.register_editable_settings::<LongSettings>(cx);
        long.register(cx, "long.card", &[], |_, _, _, cx| cx.new(|_| Card).into());
        long.place_root(cx, "root", "long.card");
    });

    let window_height = px(360.);
    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        cx.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        cx.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    cx.simulate_window_resize(window.into(), size(px(800.), window_height));
    draw_frames(window, cx, 1);

    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.dispatch_action(settings_editor::Open);
    draw_frames(window, cx, 2);
    assert!(
        visual.update(|window, cx| !yard_shell::has_modal(window, cx)
            && !yard_shell::open_pages(window, cx).is_empty())
    );

    let at = visual
        .debug_bounds("settings-nav:app:long")
        .expect("Long page")
        .center();
    visual.simulate_click(at, Default::default());
    draw_frames(window, cx, 2);
    let first_initial = visual
        .debug_bounds("field:long.f01")
        .expect("field:long.f01 drawn");
    let last_initial = visual
        .debug_bounds("field:long.f14")
        .expect("field:long.f14 drawn");
    assert!(
        last_initial.top() > window_height,
        "field:long.f14 must start below the visible viewport ({last_initial:?} vs {window_height:?})"
    );

    // Tab forward until the last field has keyboard focus.
    let mut reached_last = false;
    for _ in 0..30 {
        visual.simulate_keystrokes("tab");
        draw_frames(window, cx, 2);
        if ring_visible_on(&mut visual, "field:long.f14") {
            reached_last = true;
            break;
        }
    }
    assert!(reached_last, "Tab must reach field:long.f14");

    let last_after = visual
        .debug_bounds("field:long.f14")
        .expect("field:long.f14 drawn after scroll");
    assert!(
        last_after.top() < last_initial.top(),
        "focusing field:long.f14 must scroll the fields list down: {last_after:?} vs {last_initial:?}"
    );
    assert!(
        last_after.top() >= first_initial.top() - px(2.) && last_after.bottom() <= window_height,
        "focused field:long.f14 must sit inside the visible viewport ({last_after:?}, top >= {:?}, bottom <= {window_height:?})",
        first_initial.top()
    );

    // Shift+Tab back to the first field: it must scroll back into view.
    let mut reached_first = false;
    for _ in 0..30 {
        visual.simulate_keystrokes("shift-tab");
        draw_frames(window, cx, 2);
        if ring_visible_on(&mut visual, "field:long.f01") {
            reached_first = true;
            break;
        }
    }
    assert!(reached_first, "Shift+Tab must return to field:long.f01");

    let first_after = visual
        .debug_bounds("field:long.f01")
        .expect("field:long.f01 drawn after scrolling back");
    assert!(
        first_after.top() >= first_initial.top() - px(2.) && first_after.bottom() <= window_height,
        "focused field:long.f01 must scroll back into view: {first_after:?}"
    );
}
