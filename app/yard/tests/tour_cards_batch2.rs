#![cfg(feature = "dev")]

mod tour_cards_support;

use gpui::{AnyWindowHandle, FocusHandle, Modifiers, px};
use serde_json::json;
use tour_cards_support::{
    BootedTour, RenderTrace, TourSpec, approx, contains_rect, focused_border_quads_in, lock_tests,
    verify_text_entries_framed, verify_tour_card_template, verify_tour_card_template_with_env,
    window_bars_support::{BODY, bounds, click, dispatch, draw},
};
use yard_test::press_key;

fn settle_secrets_tour(tour: &mut BootedTour) {
    click_named_button(tour, "Start clean");
    tour.cx.run_until_parked();
    tour.redraw();
}

fn click_named_button(tour: &mut BootedTour, name: &str) {
    tour.visual().update(yard_ui::debug_enable_production_a11y);
    tour.redraw();
    let frames = tour
        .visual()
        .update(yard_ui::debug_take_production_a11y_updates);
    let rect = frames
        .last()
        .expect("button AccessKit frame")
        .nodes
        .iter()
        .find(|(_, n)| n.role() == gpui::Role::Button && n.label() == Some(name))
        .and_then(|(_, n)| n.bounds())
        .unwrap_or_else(|| panic!("missing named button {name}"));
    let scale = tour.visual().update(|window, _| window.scale_factor()) as f64;
    tour.visual().simulate_click(
        gpui::point(
            gpui::px(((rect.x0 + rect.x1) / 2. / scale) as f32),
            gpui::px(((rect.y0 + rect.y1) / 2. / scale) as f32),
        ),
        Default::default(),
    );
    tour.cx.run_until_parked();
    tour.redraw();
}

fn open_workspace_page(tour: &mut BootedTour) {
    let mut visual = tour.visual();
    click(&mut visual, "yard-item-tour-activity");
    drop(visual);
    tour.redraw();
}

const KEYBOARD_NAV_TOUR: TourSpec = TourSpec::simple(
    "keyboard_nav_tour",
    "keyboard-nav-tour",
    "KEYBOARD_NAV_TOUR",
    "controls",
    &[("keyboard_nav_tour", keyboard_nav_tour::init)],
)
.min_groups(4)
.without_status()
.with_extra_children(&[
    "ICON-Plus",
    "tour-switch",
    "tour-dropdown",
    "text-field-box",
]);

const KEYS_TOUR: TourSpec = TourSpec::simple(
    "keys_tour",
    "keys-tour",
    "KEYS_TOUR",
    "all",
    &[("keys_tour", keys_tour::init)],
)
.with_regions(&["a", "b"])
.without_buttons()
.with_expected_titles(&["Key bindings: a", "Key bindings: b"]);

const NOTIFICATION_TOUR: TourSpec = TourSpec::simple(
    "notification_tour",
    "notification-tour",
    "NOTIFICATION_TOUR",
    "dismiss",
    &[("notification_tour", notification_tour::init)],
);

const SECRETS_TOUR: TourSpec = TourSpec::simple(
    "secrets_tour",
    "secrets-tour",
    "SECRETS_TOUR",
    "1",
    &[("secrets_tour", secrets_tour::init)],
)
.with_after_boot(settle_secrets_tour)
.min_groups(2);

const SETTINGS_TOUR: TourSpec = TourSpec::simple(
    "settings_tour",
    "settings-tour",
    "SETTINGS_TOUR",
    "write",
    &[("settings_tour", settings_tour::init)],
)
.min_groups(2)
.single_control()
.with_expected_titles(&["Settings"]);

const TEXT_AREA_TOUR: TourSpec = TourSpec::simple(
    "text_area_tour",
    "text-area-tour",
    "TEXT_AREA_TOUR",
    "1",
    &[("text_area_tour", text_area_tour::init)],
)
.min_groups(2)
.with_extra_children(&["yard-text-area"]);

const THEME_TOUR: TourSpec = TourSpec::simple(
    "theme_tour",
    "theme-tour",
    "THEME_TOUR",
    "card",
    &[("theme_tour", theme_tour::init)],
)
.without_buttons();

const THEMES_TOUR: TourSpec = TourSpec::simple(
    "themes_tour",
    "themes-tour",
    "THEMES_TOUR",
    "on",
    &[("themes_tour", themes_tour::init)],
)
.without_status()
.without_buttons();

const TOGGLE_TOUR: TourSpec = TourSpec::simple(
    "toggle_tour",
    "toggle-tour",
    "TOGGLE_TOUR",
    "on",
    &[
        ("toggle_host", toggle_tour::host),
        ("toggle_tour", toggle_tour::init),
    ],
)
.with_regions(&["toggle-card"])
.without_buttons()
.with_non_card_texts(&["Toggle note", "Hide aside"])
.with_non_card_buttons(&["hide-toggle-aside"]);

const TRAY_TOUR: TourSpec = TourSpec::simple(
    "tray_tour",
    "tray-tour",
    "TRAY_TOUR",
    "1",
    &[("tray_tour", tray_tour::init)],
)
.min_groups(2);

const WINDOW_BARS_TOUR: TourSpec = TourSpec::simple(
    "window_bars_tour",
    "window-bars-tour",
    "WINDOW_BARS_TOUR",
    "plain",
    &[("window_bars_tour", window_bars_tour::init)],
)
.with_after_boot(open_workspace_page)
.single_control()
.with_non_card_texts(&[
    "Title Bar · Left",
    "Title Bar · Middle",
    "Title Bar · Right",
    "Status Bar · Left",
    "Status Bar · Middle, a text that is too long for its place",
    "Status Bar · Right",
    "Workspace · a.rs",
    "a.rs",
    "b.rs",
    "c.rs",
    "3",
])
.with_bar_small_labels(8);

const WINDOW_TOUR: TourSpec = TourSpec::simple(
    "window_tour",
    "window-tour",
    "WINDOW_TOUR",
    "toasts",
    &[("window_tour", window_tour::init)],
)
.with_control_selectors(&["SHOW-TOAST-info", "SHOW-TOAST-warning", "SHOW-TOAST-error"]);

#[test]
fn batch2_keyboard_nav_tour() {
    let _lock = lock_tests();

    // Check 6: README Part A first case (`KEYBOARD_NAV_TOUR=controls`: Tab to Button, Enter shows toast).
    let mut tour = BootedTour::open(KEYBOARD_NAV_TOUR, true, 16., 1400., 1600.);
    let mut visual = tour.visual();
    assert!(
        visual.debug_bounds("ICON-Plus").is_some(),
        "keyboard_nav_tour: Add icon button (`ICON-Plus`) must remain drawn",
    );
    assert!(
        visual.debug_bounds("tour-switch").is_some(),
        "keyboard_nav_tour: Preview switch (`tour-switch`) must remain drawn",
    );
    assert!(
        visual.debug_bounds("tour-dropdown").is_some(),
        "keyboard_nav_tour: Choice dropdown (`tour-dropdown`) must remain drawn",
    );
    let body = bounds(&mut visual, BODY);
    drop(visual);
    tour.activate_nth_button_in(body, 0);
    let has_toast = tour
        .visual()
        .update(|window, cx| yard_shell::has_toast(window, cx));
    assert!(
        has_toast,
        "keyboard_nav_tour: pressing Enter on Button must display a toast",
    );
    let lines = tour.shaped_lines();
    assert!(
        lines.iter().any(|line| line.contains("Button: pressed")),
        "keyboard_nav_tour: toast must announce `Button: pressed`; got {lines:?}",
    );

    // Item 4: disabled control sits in its own fixture group, not in the text input group,
    // while keeping its disabled state, Tab skipping, and text input Enter confirmation.
    let trace = RenderTrace::default();
    let sized_lines = tour.redraw_capturing(&trace);
    let mut visual = tour.visual();
    let card = bounds(&mut visual, "keyboard-nav-tour-card");
    let group_2 = bounds(&mut visual, "keyboard-nav-tour-group-2");
    let group_3 = visual
        .debug_bounds("keyboard-nav-tour-group-3")
        .expect("keyboard_nav_tour: disabled control must sit in its own fixture group (`keyboard-nav-tour-group-3`), separate from the text input group");
    let heading_3 = visual
        .debug_bounds("keyboard-nav-tour-group-3-heading")
        .expect("keyboard_nav_tour: fixture group must expose `keyboard-nav-tour-group-3-heading`");
    assert!(
        contains_rect(group_3, heading_3) && group_3.bottom() - heading_3.bottom() >= px(22.),
        "keyboard_nav_tour: fixture group {group_3:?} must contain its disabled control below heading {heading_3:?}",
    );
    let field_box = visual
        .debug_bounds("text-field-box")
        .expect("keyboard_nav_tour: text input must sit in `text-field-box` inside group-2");
    assert!(
        contains_rect(group_2, field_box) && !contains_rect(group_3, field_box),
        "keyboard_nav_tour: text input ({field_box:?}) must sit in group-2 ({group_2:?}), not fixture group-3 ({group_3:?})",
    );
    assert!(
        !sized_lines
            .iter()
            .any(|(text, _)| text == "Text input and disabled control"),
        "keyboard_nav_tour: text input and disabled control must not share one combined heading; got {sized_lines:?}",
    );
    let input_idx = sized_lines
        .iter()
        .position(|(text, _)| text == "Type and press Enter")
        .expect("keyboard_nav_tour: expected `Type and press Enter` placeholder");
    let disabled_idx = sized_lines
        .iter()
        .position(|(text, _)| text == "Disabled")
        .expect("keyboard_nav_tour: expected `Disabled` button text");
    let (lo, hi) = if input_idx < disabled_idx {
        (input_idx, disabled_idx)
    } else {
        (disabled_idx, input_idx)
    };
    assert!(
        sized_lines[lo + 1..hi]
            .iter()
            .any(|(_, sz)| approx(*sz, px(12.))),
        "keyboard_nav_tour: `Disabled` and the text input must be separated by a 12 px section heading for the fixture group; got {sized_lines:?}",
    );

    // Tabbing skips the disabled fixture group and confirming the text input still shows its toast.
    let window: AnyWindowHandle = tour.app.window().into();
    visual.update(|window, cx| {
        window.blur(cx);
        window.activate_window();
    });
    draw(window, &mut tour.cx);
    let mut seen: Vec<FocusHandle> = Vec::new();
    let mut reached_text_input = false;
    for _ in 0..30 {
        press_key(&mut visual, "tab");
        draw(window, &mut tour.cx);
        let Some(handle) = visual.update(|window, cx| window.focused(cx)) else {
            continue;
        };
        if seen.contains(&handle) {
            break;
        }
        seen.push(handle);
        let rings = focused_border_quads_in(&mut visual, card);
        for (rect, _) in &rings {
            assert!(
                !contains_rect(group_3, *rect),
                "keyboard_nav_tour: Tab must skip the disabled control in fixture group-3 ({group_3:?}); landed on {rect:?}",
            );
        }
        let is_text_input = visual.update(|window, _| {
            window
                .context_stack()
                .iter()
                .any(|ctx| ctx.primary().is_some_and(|entry| entry.key == "TextInput"))
        });
        if is_text_input {
            reached_text_input = true;
            press_key(&mut visual, "enter");
            draw(window, &mut tour.cx);
        }
    }
    assert!(
        reached_text_input,
        "keyboard_nav_tour: Tab traversal must reach the text input in group-2",
    );
    drop(visual);
    let after_confirm = tour.shaped_lines();
    assert!(
        after_confirm
            .iter()
            .any(|line| line.contains("Text input:")),
        "keyboard_nav_tour: pressing Enter in the text input must still announce `Text input:`; got {after_confirm:?}",
    );
    drop(tour);

    // Composites mode text entry must also be framed.
    let mut composites =
        BootedTour::open_with_env(KEYBOARD_NAV_TOUR, Some("composites"), 16., 1400., 1600.);
    let window: AnyWindowHandle = composites.app.window().into();
    let mut visual = composites.visual();
    let card = bounds(&mut visual, "keyboard-nav-tour-card");
    verify_text_entries_framed(
        "keyboard_nav_tour(composites)",
        &mut visual,
        window,
        &mut composites.cx,
        card,
    );
    drop(visual);
    drop(composites);

    // Checks 1-5: tour card template.
    verify_tour_card_template(KEYBOARD_NAV_TOUR);
}

#[test]
fn batch2_keys_tour() {
    let _lock = lock_tests();

    // Check 6: README cases (`CARD-a` & `CARD-b`, focused `keys_tour::Increment` and window `keys_tour::Ping`).
    let mut tour = BootedTour::open(KEYS_TOUR, true, 16., 1400., 1600.);
    let mut visual = tour.visual();
    let card_a = visual
        .debug_bounds("CARD-a")
        .expect("keys_tour: `CARD-a` must remain drawn");
    assert!(
        visual.debug_bounds("CARD-b").is_some(),
        "keys_tour: `CARD-b` must remain drawn",
    );
    visual.simulate_click(card_a.center(), Modifiers::default());
    drop(visual);
    tour.redraw();
    let mut visual = tour.visual();
    dispatch(&mut visual, "keys_tour::Increment");
    dispatch(&mut visual, "keys_tour::Ping");
    drop(visual);
    let lines = tour.shaped_lines();
    assert!(
        lines.iter().any(|line| line.contains("count: 1"))
            && lines.iter().any(|line| line.contains("pings: 1")),
        "keys_tour: Increment on focused `CARD-a` and Ping must update counts; got {lines:?}",
    );
    drop(tour);

    // Checks 1-5: tour card template.
    verify_tour_card_template(KEYS_TOUR);
}

#[test]
fn batch2_notification_tour() {
    let _lock = lock_tests();

    // Check 6: README first case (`NOTIFICATION_TOUR=simple`: `last response: none`, click Post -> Hello notification).
    let mut simple =
        BootedTour::open_with_env(NOTIFICATION_TOUR, Some("simple"), 16., 1400., 1600.);
    let initial = simple.shaped_lines();
    assert!(
        initial.iter().any(|line| line.contains("none")),
        "notification_tour: initial card must show `none` for last response; got {initial:?}",
    );
    let mut visual = simple.visual();
    let body = bounds(&mut visual, BODY);
    drop(visual);
    simple.activate_nth_button_in(body, 0);
    let shown = simple.cx.shown_system_notifications();
    assert_eq!(
        shown.len(),
        1,
        "notification_tour: clicking Post in `simple` case must post one notification",
    );
    assert_eq!(shown[0].tag.as_ref(), "notification_tour/hello");
    assert_eq!(shown[0].title.as_ref(), "Hello");
    assert_eq!(shown[0].body.as_ref(), "From the notification tour");
    drop(simple);

    // Checks 1-5: tour card template (checked on `dismiss` so its 2 buttons verify 8 px neighbour spacing).
    verify_tour_card_template(NOTIFICATION_TOUR);
}

#[test]
fn batch2_secrets_tour() {
    let _lock = lock_tests();

    // Check 6: README first two rows (click Set -> `Ok`, click Get -> `16 bytes · first tour value`).
    let mut tour = BootedTour::open(SECRETS_TOUR, true, 16., 1400., 1600.);
    click_named_button(&mut tour, "Set");
    let after_set = tour.shaped_lines();
    assert!(
        after_set.iter().any(|line| line == "Ok"),
        "secrets_tour: clicking Set must report `Ok`; got {after_set:?}",
    );
    click_named_button(&mut tour, "Get");
    let after_get = tour.shaped_lines();
    assert!(
        after_get
            .iter()
            .any(|line| line.contains("16 bytes · first tour value")),
        "secrets_tour: clicking Get after Set must report `16 bytes · first tour value`; got {after_get:?}",
    );
    drop(tour);

    // Checks 1-5: tour card template.
    verify_tour_card_template(SECRETS_TOUR);
}

#[test]
fn batch2_settings_tour() {
    let _lock = lock_tests();

    // Check 6: README Feature 1 (`SETTINGS_TOUR=card` defaults) and Feature 5 (`write`: `size +1` -> `size: 15`).
    let trace = RenderTrace::default();
    let mut card_case = BootedTour::open_with_env(SETTINGS_TOUR, Some("card"), 16., 1400., 1600.);
    let defaults_sized = card_case.redraw_capturing(&trace);
    assert!(
        defaults_sized
            .iter()
            .any(|(text, sz)| text == "Settings" && approx(*sz, px(16.))),
        "settings_tour: `card` case title must be `Settings` at 16 px; got {defaults_sized:?}",
    );
    for expected in ["greeting: hello", "size: 14", "enabled: true"] {
        assert!(
            defaults_sized
                .iter()
                .any(|(line, _)| line.contains(expected)),
            "settings_tour: `card` case must display default {expected:?}; got {defaults_sized:?}",
        );
    }
    drop(card_case);

    let mut write_case = BootedTour::open(SETTINGS_TOUR, true, 16., 1400., 1600.);
    let write_sized = write_case.redraw_capturing(&trace);
    let mut visual = write_case.visual();
    let group_0 = bounds(&mut visual, "settings-tour-group-0");
    let group_1 = visual
        .debug_bounds("settings-tour-group-1")
        .expect("settings_tour: `wrong type` deliberately invalid write must sit in its own fixture group (`settings-tour-group-1`), not in `Values`");
    assert!(
        visual
            .debug_bounds("settings-tour-group-1-heading")
            .is_some(),
        "settings_tour: fixture group must expose `settings-tour-group-1-heading`",
    );
    let values_idx = write_sized
        .iter()
        .position(|(text, sz)| text == "Values" && approx(*sz, px(12.)))
        .expect("settings_tour: expected `Values` 12 px section heading");
    let wrong_type_idx = write_sized
        .iter()
        .position(|(text, _)| text == "wrong type")
        .expect("settings_tour: expected `wrong type` button");
    assert!(
        write_sized[values_idx + 1..wrong_type_idx]
            .iter()
            .any(|(text, sz)| approx(*sz, px(12.))
                && text != "Values"
                && !text.starts_with("size:")
                && !text.starts_with("enabled:")),
        "settings_tour: `wrong type` must appear under its own 12 px fixture heading after `Values`; got {write_sized:?}",
    );
    drop(visual);

    // `size +1` stays in group-0 ("Values") and writes size 15.
    write_case.activate_nth_button_in(group_0, 0);
    let updated = write_case.shaped_lines();
    assert!(
        updated.iter().any(|line| line.contains("size: 15")),
        "settings_tour: activating `size +1` in group-0 must update to `size: 15`; got {updated:?}",
    );

    // `wrong type` sits in group-1 (fixture group), not group-0, and activating it keeps size 15.
    let mut visual = write_case.visual();
    let window: AnyWindowHandle = write_case.app.window().into();
    visual.update(|window, cx| {
        window.blur(cx);
        window.activate_window();
    });
    draw(window, &mut write_case.cx);
    let mut seen: Vec<FocusHandle> = Vec::new();
    let mut group_0_stops = 0usize;
    let mut group_1_stops = 0usize;
    for _ in 0..20 {
        press_key(&mut visual, "tab");
        draw(window, &mut write_case.cx);
        let Some(handle) = visual.update(|window, cx| window.focused(cx)) else {
            continue;
        };
        if seen.contains(&handle) {
            break;
        }
        seen.push(handle);
        let card_bounds = bounds(&mut visual, "settings-tour-card");
        let rings = focused_border_quads_in(&mut visual, card_bounds);
        if rings.iter().any(|(rect, _)| contains_rect(group_0, *rect)) {
            group_0_stops += 1;
        }
        if rings.iter().any(|(rect, _)| contains_rect(group_1, *rect)) {
            group_1_stops += 1;
            press_key(&mut visual, "enter");
            draw(window, &mut write_case.cx);
        }
    }
    drop(visual);
    assert_eq!(
        group_0_stops, 1,
        "settings_tour: `Values` (group-0) must contain only `size +1` (1 tab stop), not `wrong type`",
    );
    assert_eq!(
        group_1_stops, 1,
        "settings_tour: fixture group (group-1) must contain `wrong type` (1 tab stop)",
    );
    let after_invalid = write_case.shaped_lines();
    assert!(
        after_invalid.iter().any(|line| line.contains("size: 15")),
        "settings_tour: activating `wrong type` must be refused and keep `size: 15`; got {after_invalid:?}",
    );
    drop(write_case);

    // Checks 1-5: tour card template (and verify `card` case also renders `settings-tour-card`).
    verify_tour_card_template(SETTINGS_TOUR);
    let card_only = BootedTour::open_with_env(SETTINGS_TOUR, Some("card"), 16., 1400., 1600.);
    assert!(
        card_only
            .visual()
            .debug_bounds("settings-tour-card")
            .is_some(),
        "settings_tour: `SETTINGS_TOUR=card` must also render `settings-tour-card`",
    );
}

#[test]
fn batch2_text_area_tour() {
    let _lock = lock_tests();

    // Check 6: README Notes `TextArea` (`yard-text-area`), `Changed: 0 · Confirmed: 0`, and `Load 100 KB (lines)`.
    let mut tour = BootedTour::open(TEXT_AREA_TOUR, true, 16., 1400., 1600.);
    let initial = tour.shaped_lines();
    assert!(
        initial
            .iter()
            .any(|line| line.contains("Changed: 0") && line.contains("Confirmed: 0")),
        "text_area_tour: initial card must show `Changed: 0 · Confirmed: 0`; got {initial:?}",
    );
    let mut visual = tour.visual();
    assert!(
        visual.debug_bounds("yard-text-area").is_some(),
        "text_area_tour: `yard-text-area` must remain drawn",
    );
    let body = bounds(&mut visual, BODY);
    drop(visual);
    tour.activate_nth_button_in(body, 0);
    let loaded = tour.shaped_lines();
    assert!(
        loaded
            .iter()
            .any(|line| line.contains("Changed: 1") && line.contains("Confirmed: 0")),
        "text_area_tour: activating `Load 100 KB (lines)` must increment Changed to 1; got {loaded:?}",
    );
    drop(tour);

    // Checks 1-5: tour card template.
    verify_tour_card_template(TEXT_AREA_TOUR);
    verify_tour_card_template_with_env(TEXT_AREA_TOUR, "grow");
    verify_tour_card_template_with_env(TEXT_AREA_TOUR.single_control(), "complete");
}

#[test]
fn batch2_theme_tour() {
    let _lock = lock_tests();

    // Check 6: README Feature 1 & 2 (`THEME_TOUR=card`: One Dark, palette swatches, font size, live switch to One Light).
    let mut tour = BootedTour::open(THEME_TOUR, true, 16., 1400., 1600.);
    let initial = tour.shaped_lines();
    for expected in [
        "One Dark",
        "background",
        "text",
        "border",
        "drop_target",
        "16",
    ] {
        assert!(
            initial.iter().any(|line| line.contains(expected)),
            "theme_tour: expected {expected:?} in shaped text; got {initial:?}",
        );
    }
    tour.app.write_settings(
        &mut tour.cx,
        json!({
            "theme": { "mode": "light", "ui_font_size": 16, "ui_density": "default" },
            "accessibility": { "scale_text": false }
        }),
    );
    let switched = tour.shaped_lines();
    assert!(
        switched.iter().any(|line| line.contains("One Light")),
        "theme_tour: switching theme.mode to light must update card to One Light; got {switched:?}",
    );
    drop(tour);

    // Checks 1-5: tour card template.
    verify_tour_card_template(THEME_TOUR);
}

#[test]
fn batch2_themes_tour() {
    let _lock = lock_tests();

    // Check 6: README first two rows (`themes_tour.swatch` registered & rendered; `Themes Tour VS Code` selectable).
    let mut tour = BootedTour::open(THEMES_TOUR, true, 16., 1400., 1600.);
    let lines = tour.shaped_lines();
    assert!(
        lines.iter().any(|line| line.contains("themes_tour.swatch")),
        "themes_tour: expected `themes_tour.swatch` label; got {lines:?}",
    );
    let default_swatch = tour
        .cx
        .read(|cx| yard_ui::color("themes_tour.swatch", cx))
        .expect("themes_tour.swatch color");
    tour.app.write_settings(
        &mut tour.cx,
        json!({
            "theme": {
                "mode": "dark",
                "dark": "Themes Tour VS Code",
                "ui_font_size": 16,
                "ui_density": "default"
            },
            "accessibility": { "scale_text": false }
        }),
    );
    tour.redraw();
    tour.cx.read(|cx| {
        assert_eq!(yard_ui::active_theme(cx), "Themes Tour VS Code");
        let themed_swatch = yard_ui::color("themes_tour.swatch", cx).unwrap();
        assert_ne!(
            themed_swatch, default_swatch,
            "themes_tour: `Themes Tour VS Code` must override `themes_tour.swatch` via `yard.colors`",
        );
    });
    drop(tour);

    // Checks 1-5: tour card template.
    verify_tour_card_template(THEMES_TOUR);
}

#[test]
fn batch2_toggle_tour() {
    let _lock = lock_tests();

    // Check 6: README first paragraph (`TOGGLE_TOUR=on`: Toggle note, Hide aside, Drop note here, Count action).
    let mut tour = BootedTour::open(TOGGLE_TOUR, true, 16., 1400., 1600.);
    let initial = tour.shaped_lines();
    for expected in ["Toggle note", "Hide aside", "Drop note here", "count: 0"] {
        assert!(
            initial.iter().any(|line| line.contains(expected)),
            "toggle_tour: expected {expected:?} in initial shaped text; got {initial:?}",
        );
    }
    let mut visual = tour.visual();
    dispatch(&mut visual, "toggle_tour::Count");
    drop(visual);
    let counted = tour.shaped_lines();
    assert!(
        counted.iter().any(|line| line.contains("count: 1")),
        "toggle_tour: firing `toggle_tour::Count` must increment count to 1; got {counted:?}",
    );
    drop(tour);

    // Checks 1-5: tour card template.
    verify_tour_card_template(TOGGLE_TOUR);
}

#[test]
fn batch2_tray_tour() {
    let _lock = lock_tests();

    // Check 6: README first row (click Show tray -> `Tray shown` and tray registered in backend).
    let mut tour = BootedTour::open(TRAY_TOUR, true, 16., 1400., 1600.);
    let initial = tour.shaped_lines();
    assert!(
        initial.iter().any(|line| line.contains("Say hello: 0")),
        "tray_tour: initial card must show action counters; got {initial:?}",
    );
    let mut visual = tour.visual();
    let body = bounds(&mut visual, BODY);
    drop(visual);
    tour.activate_nth_button_in(body, 0);
    let after_show = tour.shaped_lines();
    assert!(
        after_show.iter().any(|line| line.contains("Tray shown")),
        "tray_tour: clicking Show tray must report `Tray shown`; got {after_show:?}",
    );
    drop(tour);

    // Checks 1-5: tour card template.
    verify_tour_card_template(TRAY_TOUR);
}

#[test]
fn batch2_window_bars_tour() {
    let _lock = lock_tests();

    // Check 6: README Plain + Page cases (bar items registered, clicking `+` opens Workspace page, Close page closes it).
    let mut tour = BootedTour::open_custom(
        WINDOW_BARS_TOUR.extensions,
        Some(("WINDOW_BARS_TOUR", "plain")),
        &[],
        16.,
        1400.,
        1600.,
    );
    let mut visual = tour.visual();
    for item_sel in [
        "yard-item-tour-title-left",
        "yard-item-tour-status-left",
        "yard-item-tour-activity",
    ] {
        assert!(
            visual.debug_bounds(item_sel).is_some(),
            "window_bars_tour: bar item {item_sel} must be drawn when WINDOW_BARS_TOUR=plain",
        );
    }
    click(&mut visual, "yard-item-tour-activity");
    drop(visual);
    let page_lines = tour.shaped_lines();
    assert!(
        page_lines.iter().any(|line| line.contains("Tab: a.rs"))
            && page_lines.iter().any(|line| line == "Close page"),
        "window_bars_tour: opening Workspace page must show `Tab: a.rs` and `Close page`; got {page_lines:?}",
    );
    let mut visual = tour.visual();
    let body = bounds(&mut visual, BODY);
    drop(visual);
    tour.activate_nth_button_in(body, 0);
    let closed_lines = tour.shaped_lines();
    assert!(
        !closed_lines.iter().any(|line| line == "Close page"),
        "window_bars_tour: clicking `Close page` must close the Workspace page; got {closed_lines:?}",
    );
    drop(tour);

    // Checks 1-5: tour card template on the Workspace page card.
    verify_tour_card_template(WINDOW_BARS_TOUR);
}

#[test]
fn batch2_window_tour() {
    let _lock = lock_tests();

    // Each bar case has a page-local card region. The tour must leave
    // application-root placement to its host (this fixture has no root).
    let title_bar = BootedTour::open_with_env(WINDOW_TOUR, Some("title-bar"), 16., 1400., 1600.);
    let mut visual = title_bar.visual();
    assert!(
        visual.debug_bounds("window-tour-card").is_some(),
        "window_tour: `title-bar` case must show its page card",
    );
    assert!(
        visual.debug_bounds("yard-item-title").is_some()
            && visual.debug_bounds("yard-item-ping").is_some(),
        "window_tour: `title-bar` case must register `title` and `ping` bar items",
    );
    click(&mut visual, "yard-item-ping");
    drop(visual);
    drop(title_bar);

    let status_items =
        BootedTour::open_with_env(WINDOW_TOUR, Some("status-items"), 16., 1400., 1600.);
    let mut visual = status_items.visual();
    assert!(
        visual.debug_bounds("yard-item-ping").is_some(),
        "window_tour: `status-items` must register status bar items",
    );
    assert!(
        visual.debug_bounds("CARD-root").is_some()
            && visual.debug_bounds("window-tour-card").is_some(),
        "window_tour: `status-items` must show its page card and keep the application root",
    );
    drop(visual);
    assert!(
        status_items
            .cx
            .read(|cx| yard_shell::node_focus_handle(cx, "root"))
            .is_none(),
        "the page tour must not place an application root"
    );
    drop(status_items);

    // Checks 1-5: tour card template (and verify `title-bar` also renders `window-tour-card`).
    verify_tour_card_template(WINDOW_TOUR);
    let title_bar_card =
        BootedTour::open_with_env(WINDOW_TOUR, Some("title-bar"), 16., 1400., 1600.);
    assert!(
        title_bar_card
            .visual()
            .debug_bounds("window-tour-card")
            .is_some(),
        "window_tour: `WINDOW_TOUR=title-bar` must also render `window-tour-card`",
    );
}
