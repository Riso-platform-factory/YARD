#[path = "support/groups.rs"]
mod support;
use gpui::{Role, TestAppContext, px, size};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use support::*;

#[derive(Default, Deserialize, Serialize, JsonSchema)]
#[schemars(title = "Application general")]
struct AppGeneral {
    enabled: bool,
}
impl yard_settings::Settings for AppGeneral {
    const KEY: &'static str = "general";
}
#[derive(Default, Deserialize, Serialize, JsonSchema)]
#[schemars(title = "Application accessibility")]
struct AppAccessibility {
    high_contrast: bool,
    reduce_motion: bool,
    text_scale: bool,
    application_only: bool,
}
impl yard_settings::Settings for AppAccessibility {
    const KEY: &'static str = "accessibility";
}

fn register_app<T: yard_settings::Settings + Serialize + JsonSchema>(cx: &mut gpui::App) {
    yard_shell::Extension::new(cx, T::KEY)
        .unwrap()
        .register_editable_settings::<T>(cx);
}

#[gpui::test]
fn app_general_and_platform_general_select_independently(cx: &mut TestAppContext) {
    let mut f = Fixture::with(cx, "{}", register_app::<AppGeneral>);
    f.open();
    for (selected, absent, card, absent_card) in [
        (
            "settings-nav:general",
            "settings-nav:app:general",
            "settings-card:general.language",
            "settings-card:app:general.general",
        ),
        (
            "settings-nav:app:general",
            "settings-nav:general",
            "settings-card:app:general.general",
            "settings-card:general.language",
        ),
    ] {
        bounds(&mut f, selected);
        bounds(&mut f, absent);
        click(&mut f, selected);
        bounds(&mut f, card);
        assert!(
            f.visual.debug_bounds(absent_card).is_none(),
            "one page drawn"
        );
        let tree = f.tree();
        assert_eq!(
            node_at(&mut f, &tree, selected, Role::ListBoxOption).is_selected(),
            Some(true)
        );
        assert_eq!(
            node_at(&mut f, &tree, absent, Role::ListBoxOption).is_selected(),
            Some(false)
        );
        assert_eq!(
            tree.nodes
                .iter()
                .filter(|(_, n)| n.role() == Role::ListBoxOption && n.is_selected() == Some(true))
                .count(),
            1
        );
    }
}

#[gpui::test]
fn app_accessibility_has_its_own_navigation_and_subgroup(cx: &mut TestAppContext) {
    let mut f = Fixture::with(cx, "{}", register_app::<AppAccessibility>);
    f.open();
    assert!(
        f.visual
            .debug_bounds("settings-nav:accessibility")
            .is_none(),
        "app-owned Accessibility must not create a platform page"
    );
    click(&mut f, "settings-nav:app:accessibility");
    bounds(&mut f, "settings-subgroup:app:accessibility.accessibility");
    bounds(&mut f, "settings-card:app:accessibility.accessibility");
    assert!(
        f.visual
            .debug_bounds("settings-card:accessibility.accessibility")
            .is_none()
    );
}

#[gpui::test]
fn keyboard_section_repair_moves_focus_to_a_remaining_control(cx: &mut TestAppContext) {
    let mut f = fixture(cx, r#"{"network":42}"#);
    f.open();
    click(&mut f, "settings-nav:network");
    f.focus("repair-section:network");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    f.focus("repair-confirm");
    let removed = f
        .visual
        .update(|w, cx| settings_editor::debug_control_focus(w, cx, "repair-confirm").unwrap());
    f.visual.simulate_keystrokes("enter");
    f.draw();
    assert!(f.json().get("network").is_none());
    assert!(f.visual.debug_bounds("repair-confirm").is_none());
    assert!(
        !f.visual.update(|w, _| removed.is_focused(w)),
        "focus left the removed confirmation"
    );
    contracts::assert_native_focus(&mut f, "settings-nav:network");
}

// Reach app pages through search so state regressions can be exercised before
// the independent app identity fix has been implemented.
fn sample_page(f: &mut Fixture) {
    f.search("sample.greeting");
    let at = f
        .visual
        .debug_bounds("settings-nav:app:sample")
        .or_else(|| f.visual.debug_bounds("settings-nav:sample"))
        .expect("sample navigation")
        .center();
    f.visual.simulate_click(at, Default::default());
    f.search("");
    f.draw();
}

#[gpui::test]
fn refused_scalar_keeps_draft_help_error_and_invalid_state_across_pages(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, "{}");
    f.open();
    sample_page(&mut f);
    f.edit("field:sample.greeting", "REFUSED_DRAFT_S44");
    let before = f.bytes();
    click(&mut f, "settings-nav:general");
    sample_page(&mut f);
    let tree = f.tree();
    let input = node_at(&mut f, &tree, "field:sample.greeting", Role::TextInput);
    assert_eq!(input.value(), Some("REFUSED_DRAFT_S44"));
    assert_eq!(input.invalid(), Some(gpui::accesskit::Invalid::True));
    let description = input.description().unwrap();
    assert!(description.starts_with(contracts::GREETING_HELP));
    assert!(description.contains(contracts::GREETING_ERROR));
    assert_eq!(f.bytes(), before);
    f.edit("field:sample.greeting", "accepted");
    let tree = f.tree();
    assert_eq!(
        node_at(&mut f, &tree, "field:sample.greeting", Role::TextInput).invalid(),
        None
    );
    f.edit("field:sample.greeting", "REFUSED_SECOND_DRAFT");
    click(&mut f, "settings-nav:general");
    sample_page(&mut f);
    let tree = f.tree();
    assert_eq!(
        node_at(&mut f, &tree, "field:sample.greeting", Role::TextInput).invalid(),
        Some(gpui::accesskit::Invalid::True)
    );
    f.click("reset:sample.greeting");
    let tree = f.tree();
    let input = node_at(&mut f, &tree, "field:sample.greeting", Role::TextInput);
    assert_eq!(input.value(), Some("hello"));
    assert_eq!(input.invalid(), None);
    assert!(f.json().get("sample").is_none());
}

fn tab_until_visible(f: &mut Fixture, target: &str) {
    let focus = f.visual.update(|w, cx| {
        settings_editor::debug_control_focus(w, cx, target).expect("target focus handle")
    });
    for _ in 0..160 {
        f.visual.simulate_keystrokes("tab");
        f.draw();
        if f.visual.update(|w, _| focus.is_focused(w)) {
            let b = bounds(f, target);
            let viewport = f.visual.update(|w, _| w.viewport_size());
            assert!(
                b.top() >= px(32.) && b.bottom() <= viewport.height,
                "focused {target} outside viewport: {b:?}, viewport={viewport:?}"
            );
            f.draw();
            assert_eq!(bounds(f, target), b, "redraw keeps focused row in view");
            return;
        }
    }
    panic!("Tab never reached {target}");
}

#[gpui::test]
fn tab_into_later_search_section_reveals_its_first_field(cx: &mut TestAppContext) {
    let bytes = serde_json::json!({"sample":{"folders":(0..18).map(|i| format!("folder{i}")).collect::<Vec<_>>()}}).to_string();
    let mut f = Fixture::with(cx, &bytes, register_app::<AppGeneral>);
    cx.simulate_window_resize(f.window.into(), size(px(1100.), px(340.)));
    f.open();
    // Both sections match through their common field help; all Sample fields precede General.
    f.visual.update(|_, cx| {
        yard_i18n::register(
            cx,
            "sample",
            "en",
            r#"{"settings.folders.help":"scrollneedle","settings.greeting.help":"scrollneedle"}"#,
        )
        .unwrap();
        yard_i18n::register(
            cx,
            "general",
            "en",
            r#"{"settings.enabled.help":"scrollneedle"}"#,
        )
        .unwrap();
    });
    f.search("scrollneedle");
    assert!(bounds(&mut f, "field:general.enabled").top() > px(340.));
    f.focus("settings-search");
    tab_until_visible(&mut f, "field:general.enabled");
}

#[gpui::test]
fn tab_into_long_page_fields_keeps_them_in_view(cx: &mut TestAppContext) {
    let bytes = serde_json::json!({"sample":{"folders":(0..18).map(|i| format!("folder{i}")).collect::<Vec<_>>()}}).to_string();
    let mut f = Fixture::new(cx, &bytes);
    cx.simulate_window_resize(f.window.into(), size(px(1100.), px(340.)));
    f.open();
    sample_page(&mut f);
    f.focus("settings-search");
    tab_until_visible(&mut f, "item:sample.folders:17");
    tab_until_visible(&mut f, "item:sample.folders:0");
}

#[derive(
    Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize, schemars::JsonSchema,
)]
#[serde(untagged)]
enum ColorEntry {
    Hex(String),
    Scope(std::collections::BTreeMap<String, String>),
}

#[derive(
    Clone, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize, schemars::JsonSchema,
)]
#[serde(default)]
#[schemars(extend("x-yard-page" = "appearance", "x-yard-groups" = [
    {"key": "advanced", "fields": ["color_customizations"], "collapsed": true}
]))]
struct TypedColorTheme {
    color_customizations: std::collections::BTreeMap<String, ColorEntry>,
}

impl yard_settings::Settings for TypedColorTheme {
    const KEY: &'static str = "theme";
}

fn assert_nested_invalid_color(cx: &mut TestAppContext, invalid: serde_json::Value) {
    let raw = serde_json::json!({"theme":{"color_customizations":invalid}}).to_string();
    let mut f = Fixture::with(cx, &raw, |cx| {
        cx.set_app_identity("test.settings.groups", "S44 Product");
        yard_shell::set_window_title(cx, "S44 Product");
        yard_settings::register_described::<TypedColorTheme>(cx);
    });
    f.open();
    click(&mut f, "settings-nav:appearance");
    let tree = f.tree();
    assert_eq!(
        node_at(
            &mut f,
            &tree,
            "settings-advanced:appearance.advanced",
            Role::Button
        )
        .is_expanded(),
        Some(true)
    );
    bounds(&mut f, "repair-field:theme.color_customizations");
}

#[gpui::test]
fn invalid_nested_color_opens_advanced_and_offers_repair(cx: &mut TestAppContext) {
    assert_nested_invalid_color(cx, serde_json::json!({"background":42}));
}

#[gpui::test]
fn invalid_theme_scope_opens_advanced_and_offers_repair(cx: &mut TestAppContext) {
    assert_nested_invalid_color(cx, serde_json::json!({"[One Dark]":42}));
}

#[gpui::test]
fn serde_valid_color_customizations_is_not_reported_invalid(cx: &mut TestAppContext) {
    let mut f = fixture(
        cx,
        &serde_json::json!({"theme":{"color_customizations":{"background":42}}}).to_string(),
    );
    f.open();
    click(&mut f, "settings-nav:appearance");
    f.visual.read(|cx| {
        assert!(
            yard_settings::invalid_fields(cx, "theme").is_empty(),
            "theme.color_customizations is serde_json::Value so serde accepts it (D2)"
        );
    });
    assert!(
        f.visual
            .debug_bounds("repair-field:theme.color_customizations")
            .is_none()
    );
}

#[gpui::test]
fn theme_color_customizations_schema_lists_content_keys_not_legacy_names(cx: &mut TestAppContext) {
    let f = fixture(cx, "{}");
    f.visual.read(|cx| {
        let schema = yard_settings::json_schema(cx);
        let field = &schema["properties"]["theme"]["properties"]["color_customizations"];
        let properties = field["properties"]
            .as_object()
            .expect("color_customizations.properties");
        assert!(properties.contains_key("content_background"));
        assert!(properties.contains_key("content_foreground"));
        assert!(!properties.contains_key("editor_background"));
        assert!(!properties.contains_key("editor_foreground"));

        let scope_props = field["patternProperties"][r"^\[[\s\S]+\]$"]["properties"]
            .as_object()
            .expect("scoped color_customizations properties");
        assert!(scope_props.contains_key("content_background"));
        assert!(scope_props.contains_key("content_foreground"));
        assert!(!scope_props.contains_key("editor_background"));
        assert!(!scope_props.contains_key("editor_foreground"));
        assert_eq!(field["additionalProperties"]["type"], "string");
    });
}

#[gpui::test]
fn legacy_editor_color_keys_remain_valid_and_editable_in_settings(cx: &mut TestAppContext) {
    let mut f = fixture(
        cx,
        &serde_json::json!({
            "theme": {
                "color_customizations": {
                    "editor_background": "#112233",
                    "editor_foreground": "#445566"
                }
            }
        })
        .to_string(),
    );
    f.open();
    click(&mut f, "settings-nav:appearance");
    f.visual.read(|cx| {
        assert!(
            yard_settings::invalid_fields(cx, "theme").is_empty(),
            "legacy editor_* keys must remain valid in theme.color_customizations"
        );
    });
    assert!(
        f.visual
            .debug_bounds("repair-field:theme.color_customizations")
            .is_none()
    );
    let tree = f.tree();
    assert_eq!(
        node_at(
            &mut f,
            &tree,
            "settings-advanced:appearance.advanced",
            Role::Button
        )
        .is_expanded(),
        Some(true),
        "Advanced auto-opens when color_customizations is set"
    );
    bounds(&mut f, "add:theme.color_customizations");
    bounds(&mut f, "key:theme.color_customizations:editor_background");
    bounds(&mut f, "value:theme.color_customizations:editor_background");
    bounds(&mut f, "key:theme.color_customizations:editor_foreground");
    bounds(&mut f, "value:theme.color_customizations:editor_foreground");
}

fn press_key(visual: &mut gpui::VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = gpui::Keystroke::parse_with_os(key, os)
        .expect("valid keystroke")
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(gpui::KeyUpEvent { keystroke });
}

fn page_scroll_viewport(f: &mut Fixture) -> Rect {
    let sidebar = bounds(f, "settings-sidebar");
    let crumb = bounds(f, "settings-breadcrumb");
    let (pad, max_w, window_w) = f.visual.update(|w, cx| {
        let rem = yard_ui::ui_font_size(cx);
        (
            yard_ui::Space::S16.rems(cx).to_pixels(rem),
            (yard_ui::Space::S48.rems(cx) * 16.).to_pixels(rem),
            w.viewport_size().width,
        )
    });
    let left = crumb.left();
    let right = (window_w - pad).min(left + max_w);
    gpui::Bounds::from_corners(
        gpui::point(left, sidebar.top()),
        gpui::point(right, sidebar.bottom()),
    )
}

fn is_control_focused(f: &mut Fixture, selector: &str) -> bool {
    f.visual.update(|w, cx| {
        settings_editor::debug_control_focus(w, cx, selector)
            .is_some_and(|handle| handle.is_focused(w))
    })
}

fn scroll_offset(f: &mut Fixture, initial_breadcrumb_top: gpui::Pixels) -> gpui::Pixels {
    initial_breadcrumb_top - bounds(f, "settings-breadcrumb").top()
}

fn tab_until_focused(
    f: &mut Fixture,
    key: &str,
    target: &str,
    initial_breadcrumb_top: gpui::Pixels,
) -> (gpui::Pixels, Rect, gpui::Pixels, Rect) {
    for _ in 0..80 {
        let scroll_before = scroll_offset(f, initial_breadcrumb_top);
        let before = bounds(f, target);
        f.visual.simulate_keystrokes(key);
        f.draw();
        if is_control_focused(f, target) {
            return (
                scroll_before,
                before,
                scroll_offset(f, initial_breadcrumb_top),
                bounds(f, target),
            );
        }
    }
    panic!("{key} never reached {target}");
}

fn assert_scrolled_down_just_enough(
    target: &str,
    viewport: Rect,
    row_pad: gpui::Pixels,
    before: Rect,
    after: Rect,
    scroll_before: gpui::Pixels,
    scroll_after: gpui::Pixels,
) {
    assert!(
        before.bottom() > viewport.bottom(),
        "{target} must start below the scroll viewport before Tab: {before:?} vs {viewport:?}"
    );
    contains(viewport, after);
    let needed = before.bottom() - viewport.bottom();
    let moved = scroll_after - scroll_before;
    assert!(
        moved >= needed - px(1.) && moved <= needed + row_pad + px(1.),
        "Tab onto {target} must scroll down only as much as needed: \
         moved={moved:?}, needed={needed:?}, row_pad={row_pad:?}, \
         scroll={scroll_before:?}->{scroll_after:?}, bounds={before:?}->{after:?}, viewport={viewport:?}"
    );
}

fn assert_scrolled_up_just_enough(
    target: &str,
    viewport: Rect,
    row_pad: gpui::Pixels,
    before: Rect,
    after: Rect,
    scroll_before: gpui::Pixels,
    scroll_after: gpui::Pixels,
) {
    assert!(
        before.top() < viewport.top(),
        "{target} must start above the scroll viewport before Shift-Tab: {before:?} vs {viewport:?}"
    );
    contains(viewport, after);
    let needed = viewport.top() - before.top();
    let moved = scroll_before - scroll_after;
    assert!(
        moved >= needed - px(1.) && moved <= needed + row_pad + px(1.),
        "Shift-Tab onto {target} must scroll up only as much as needed: \
         moved={moved:?}, needed={needed:?}, row_pad={row_pad:?}, \
         scroll={scroll_before:?}->{scroll_after:?}, bounds={before:?}->{after:?}, viewport={viewport:?}"
    );
    assert!(
        scroll_after > px(0.),
        "Shift-Tab onto non-first row {target} must not jump back to the top: \
         scroll={scroll_before:?}->{scroll_after:?}"
    );
}

#[gpui::test]
fn tab_into_appearance_advanced_and_its_field_scrolls_just_enough(cx: &mut TestAppContext) {
    let mut f = fixture(cx, "{}");
    cx.simulate_window_resize(f.window.into(), size(px(1024.), px(420.)));
    f.open();
    click(&mut f, "settings-nav:appearance");

    let viewport = page_scroll_viewport(&mut f);
    let initial_breadcrumb_top = bounds(&mut f, "settings-breadcrumb").top();
    assert!(
        (initial_breadcrumb_top - viewport.top()).abs() <= px(1.),
        "page starts at top of scroll viewport: breadcrumb={initial_breadcrumb_top:?}, viewport={viewport:?}"
    );
    let row_pad = f.visual.read(|cx| {
        yard_ui::Space::S8
            .rems(cx)
            .to_pixels(yard_ui::ui_font_size(cx))
    });

    let advanced = "settings-advanced:appearance.advanced";
    let advanced_initial = bounds(&mut f, advanced);
    assert!(
        advanced_initial.top() > viewport.bottom(),
        "Advanced must start below the fold: {advanced_initial:?} vs {viewport:?}"
    );

    // Tab into the first visible field leaves the header and scroll position untouched.
    f.visual.simulate_keystrokes("tab");
    f.draw();
    assert!(
        is_control_focused(&mut f, "field:theme.mode"),
        "first Tab from Appearance navigation enters theme.mode"
    );
    assert!(
        scroll_offset(&mut f, initial_breadcrumb_top).abs() <= px(1.),
        "Tab into an already-visible first field must not scroll"
    );

    // Tab forward until Advanced is focused: it must scroll just enough to enter the viewport.
    let (scroll_before, adv_before, scroll_after, adv_after) =
        tab_until_focused(&mut f, "tab", advanced, initial_breadcrumb_top);
    assert_scrolled_down_just_enough(
        advanced,
        viewport,
        row_pad,
        adv_before,
        adv_after,
        scroll_before,
        scroll_after,
    );
    f.draw();
    assert_eq!(
        bounds(&mut f, advanced),
        adv_after,
        "redraw keeps focused Advanced in view without jumping back to the top"
    );

    // Expand Advanced via keyboard; its first field starts below the fold.
    press_key(&mut f.visual, "enter");
    f.draw();
    let tree = f.tree();
    assert_eq!(
        node_at(&mut f, &tree, advanced, Role::Button).is_expanded(),
        Some(true)
    );
    let first_field = "field:theme.color_customizations";
    let field_before = bounds(&mut f, first_field);
    assert!(
        field_before.bottom() > viewport.bottom(),
        "first field under Advanced must start below the fold after expanding: {field_before:?} vs {viewport:?}"
    );

    // Tab into Advanced's first field scrolls just enough to show it.
    let scroll_before = scroll_offset(&mut f, initial_breadcrumb_top);
    f.visual.simulate_keystrokes("tab");
    f.draw();
    assert!(
        is_control_focused(&mut f, first_field),
        "Tab from expanded Advanced enters {first_field}"
    );
    let scroll_after = scroll_offset(&mut f, initial_breadcrumb_top);
    let field_after = bounds(&mut f, first_field);
    assert_scrolled_down_just_enough(
        first_field,
        viewport,
        row_pad,
        field_before,
        field_after,
        scroll_before,
        scroll_after,
    );
    let color_row_top = bounds(&mut f, "settings-row:theme.color_customizations").top() + row_pad;
    assert!(
        color_row_top >= viewport.top() - px(1.),
        "expanded field row header sits inside scroll viewport: top={color_row_top:?}, viewport={viewport:?}"
    );
    f.draw();
    assert_eq!(
        bounds(&mut f, first_field),
        field_after,
        "redraw keeps focused {first_field} in view"
    );

    // Shift-Tab back up through Advanced and every preceding Appearance field.
    let reverse_stops = [
        advanced,
        "field:theme.ui_density",
        "field:theme.ui_font_size",
        "add:theme.font_fallbacks",
        "field:theme.code_font_family",
        "field:theme.ui_font_family",
        "field:theme.product_icon_theme",
        "field:theme.dark",
        "field:theme.light",
        "field:theme.mode",
    ];
    let mut scrolled_up_non_first = 0usize;
    for target in reverse_stops {
        let row_selector = target
            .strip_prefix("field:")
            .or_else(|| target.strip_prefix("add:"))
            .map(|path| format!("settings-row:{path}"));
        let measured = row_selector.as_deref().unwrap_or(target);
        let measure = |f: &mut Fixture| match &row_selector {
            Some(row) => {
                // `settings-row` wraps the anchored field content with `row_pad` padding.
                let b = bounds(f, row);
                gpui::Bounds::from_corners(
                    gpui::point(b.left() + row_pad, b.top() + row_pad),
                    gpui::point(b.right() - row_pad, b.bottom() - row_pad),
                )
            }
            None => bounds(f, target),
        };
        let scroll_before = scroll_offset(&mut f, initial_breadcrumb_top);
        let before = measure(&mut f);
        f.visual.simulate_keystrokes("shift-tab");
        f.draw();
        assert!(
            is_control_focused(&mut f, target),
            "Shift-Tab must move focus up to {target}"
        );
        let scroll_after = scroll_offset(&mut f, initial_breadcrumb_top);
        let control_after = bounds(&mut f, target);
        let after = measure(&mut f);
        contains(viewport, control_after);
        contains(viewport, after);
        if target == "field:theme.mode" {
            assert!(
                scroll_after <= px(1.),
                "reaching the first row from below scrolls back to the top: scroll={scroll_after:?}"
            );
            assert!(
                bounds(&mut f, "settings-breadcrumb").top() >= viewport.top() - px(1.),
                "page header shows again when Shift-Tab returns to the first row"
            );
        } else if before.top() < viewport.top() - px(1.) {
            assert_scrolled_up_just_enough(
                measured,
                viewport,
                row_pad,
                before,
                after,
                scroll_before,
                scroll_after,
            );
            scrolled_up_non_first += 1;
        } else {
            assert!(
                (scroll_after - scroll_before).abs() <= px(1.),
                "Shift-Tab onto already-visible {measured} must not scroll: \
                 scroll={scroll_before:?}->{scroll_after:?}"
            );
        }
        f.draw();
        assert_eq!(
            bounds(&mut f, target),
            control_after,
            "redraw keeps {target} in view after Shift-Tab"
        );
    }
    assert!(
        scrolled_up_non_first > 0,
        "Shift-Tab must exercise upward minimal scrolling on off-screen rows"
    );

    // Populate color_customizations so tabbing to the bottom pushes Advanced above the viewport,
    // then verify Shift-Tab back up onto Advanced scrolls it up just enough without jumping to top.
    let task = f.visual.update(|_, cx| {
        yard_settings::write_value(
            cx,
            "theme",
            "color_customizations",
            serde_json::json!({
                "c1": "#111111",
                "c2": "#222222",
                "c3": "#333333",
                "c4": "#444444",
                "c5": "#555555",
                "c6": "#666666",
                "c7": "#777777",
                "c8": "#888888",
            }),
        )
    });
    let outcome = {
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let out = slot.clone();
        f.visual.update(|_, cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(task.await);
            })
            .detach();
        });
        f.visual.run_until_parked();
        slot.borrow_mut().take().expect("task did not complete")
    };
    assert!(matches!(outcome, yard_settings::WriteOutcome::Written));
    f.draw();

    tab_until_focused(
        &mut f,
        "tab",
        "add:theme.color_customizations",
        initial_breadcrumb_top,
    );
    assert!(
        bounds(&mut f, advanced).top() < viewport.top(),
        "Advanced must sit above the scroll viewport after tabbing to the end of color_customizations"
    );
    let (scroll_before, adv_before, scroll_after, adv_after) =
        tab_until_focused(&mut f, "shift-tab", advanced, initial_breadcrumb_top);
    assert_scrolled_up_just_enough(
        advanced,
        viewport,
        row_pad,
        adv_before,
        adv_after,
        scroll_before,
        scroll_after,
    );
    f.draw();
    assert_eq!(
        bounds(&mut f, advanced),
        adv_after,
        "redraw keeps Advanced in view after Shift-Tab scrolling up"
    );
}

#[derive(Default, Deserialize, Serialize, JsonSchema)]
struct OwnedAccessibility {
    application_only: String,
}
impl yard_settings::Settings for OwnedAccessibility {
    const KEY: &'static str = "accessibility";
}
#[derive(Default, Deserialize, Serialize, JsonSchema)]
struct OwnedNetwork {
    application_only: String,
}
impl yard_settings::Settings for OwnedNetwork {
    const KEY: &'static str = "network";
}

// The shell reserves network and extensions. Give their fields the same
// section metadata as the fixture's application registration.
fn use_app_metadata<T: yard_settings::Settings>(cx: &mut gpui::App) {
    let app = yard_settings::described_sections(cx)
        .into_iter()
        .find(|section| section.key == "sample")
        .unwrap();
    assert!(yard_settings::update_described_schema::<T>(cx, |schema| {
        let root = schema.as_object_mut().unwrap();
        root.retain(|key, _| !key.starts_with("x-yard-"));
        for (key, value) in app.schema.as_object().unwrap() {
            if key.starts_with("x-yard-") {
                root.insert(key.clone(), value.clone());
            }
        }
        true
    }));
}

fn owned(cx: &mut TestAppContext, key: &str) -> Fixture {
    Fixture::with(cx, "{}", |cx| match key {
        "accessibility" => yard_shell::Extension::new(cx, key)
            .unwrap()
            .register_editable_settings::<OwnedAccessibility>(cx),
        "network" => {
            yard_settings::register_described::<OwnedNetwork>(cx);
            use_app_metadata::<OwnedNetwork>(cx);
        }
        "extensions" => use_app_metadata::<yard_shell::ExtensionSettings>(cx),
        _ => unreachable!(),
    })
}

fn assert_owned(cx: &mut TestAppContext, key: &str, search: bool) {
    let mut f = owned(cx, key);
    f.open();
    let subgroup = match key {
        "network" => "proxy",
        "extensions" => "extensions",
        _ => "accessibility",
    };
    let field = if key == "extensions" {
        "sample"
    } else {
        "application_only"
    };
    if search {
        f.search(&format!("{key}.{field}"));
        let tree = f.tree();
        let role = if key == "extensions" {
            Role::Switch
        } else {
            Role::TextInput
        };
        let label = if key == "extensions" {
            "sample"
        } else {
            "Application only"
        };
        let controls: Vec<_> = tree
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == role && n.label() == Some(label))
            .collect();
        assert_eq!(
            controls.len(),
            1,
            "an owned field renders once in search, without duplicate control identities"
        );
        let ids: std::collections::HashSet<_> = tree.nodes.iter().map(|(id, _)| id).collect();
        assert_eq!(
            ids.len(),
            tree.nodes.len(),
            "production nodes have unique IDs"
        );
    } else {
        assert!(
            f.visual
                .debug_bounds(Box::leak(format!("settings-nav:{key}").into_boxed_str()))
                .is_none(),
            "owned section never creates a platform page"
        );
        click(&mut f, &format!("settings-nav:app:{key}"));
    }
    bounds(&mut f, &format!("settings-card:app:{key}.{key}"));
    assert!(
        f.visual
            .debug_bounds(Box::leak(
                format!("settings-card:{key}.{subgroup}").into_boxed_str()
            ))
            .is_none(),
        "owned section never also renders in a platform card"
    );
}

#[gpui::test]
fn app_accessibility_only_appears_on_its_app_page(cx: &mut TestAppContext) {
    assert_owned(cx, "accessibility", false);
}
#[gpui::test]
fn app_network_only_appears_on_its_app_page(cx: &mut TestAppContext) {
    assert_owned(cx, "network", false);
}
#[gpui::test]
fn app_extensions_only_appears_on_its_app_page(cx: &mut TestAppContext) {
    assert_owned(cx, "extensions", false);
}
#[gpui::test]
fn app_accessibility_search_has_one_control(cx: &mut TestAppContext) {
    assert_owned(cx, "accessibility", true);
}
#[gpui::test]
fn app_network_search_has_one_control(cx: &mut TestAppContext) {
    assert_owned(cx, "network", true);
}
#[gpui::test]
fn app_extensions_search_has_one_control(cx: &mut TestAppContext) {
    assert_owned(cx, "extensions", true);
}

fn repair_from_search(cx: &mut TestAppContext, app: bool) {
    let (bytes, query, section, entry) = if app {
        (
            r#"{"sample":42}"#,
            "sample.greeting",
            "sample",
            "settings-nav:app:sample",
        )
    } else {
        (
            r#"{"network":42}"#,
            "network.proxy",
            "network",
            "settings-nav:network",
        )
    };
    let mut f = fixture(cx, bytes);
    f.open();
    click(&mut f, "settings-nav:general");
    f.search(query);
    f.focus(&format!("repair-section:{section}"));
    f.visual.simulate_keystrokes("enter");
    f.draw();
    f.focus("repair-confirm");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    assert!(f.json().get(section).is_none());
    contracts::assert_native_focus(&mut f, entry);
}
#[gpui::test]
fn search_network_section_repair_focuses_network_entry(cx: &mut TestAppContext) {
    repair_from_search(cx, false);
}
#[gpui::test]
fn search_app_section_repair_focuses_its_app_entry(cx: &mut TestAppContext) {
    repair_from_search(cx, true);
}

#[gpui::test]
fn reset_equal_default_override_discards_refused_scalar_draft(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, r#"{"sample":{"greeting":"hello"}}"#);
    f.open();
    f.click("settings-nav:app:sample");
    f.edit("field:sample.greeting", "REFUSED_EQUAL_DEFAULT");
    let tree = f.tree();
    assert_eq!(
        node_at(&mut f, &tree, "field:sample.greeting", Role::TextInput).invalid(),
        Some(gpui::accesskit::Invalid::True)
    );
    f.click("reset:sample.greeting");
    assert!(f.json().get("sample").is_none());
    let tree = f.tree();
    let control = node_at(&mut f, &tree, "field:sample.greeting", Role::TextInput);
    assert_eq!(
        control.value(),
        Some("hello"),
        "reset replaces a refused draft even when the effective value is unchanged"
    );
    assert_eq!(control.invalid(), None);
    assert_eq!(control.description(), Some(contracts::GREETING_HELP));
}

#[gpui::test]
fn different_reloaded_list_drops_error_and_half_typed_entry(cx: &mut TestAppContext) {
    let mut f = Fixture::with(cx, "{}", yard_settings::watch);
    f.open();
    f.click("settings-nav:app:sample");
    f.edit_with_keyboard("item:sample.folders:0", " ");
    let tree = f.tree();
    assert_eq!(
        node_at(&mut f, &tree, "item:sample.folders:0", Role::TextInput).invalid(),
        Some(gpui::accesskit::Invalid::True)
    );
    f.focus("add:sample.folders");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    f.focus("draft:sample.folders");
    f.visual.simulate_input("half-typed pending entry");
    f.draw();
    f.click("settings-nav:general");
    let saved = serde_json::json!({"sample":{"folders":["externally replaced valid folder"]}});
    std::fs::write(&f.path, saved.to_string()).unwrap();
    f.visual
        .executor()
        .advance_clock(std::time::Duration::from_secs(2));
    f.visual.run_until_parked();
    f.draw();
    assert_eq!(
        f.visual
            .read(|cx| yard_settings::get::<contracts::Sample>(cx).folders.clone()),
        ["externally replaced valid folder"]
    );
    f.click("settings-nav:app:sample");
    let tree = f.tree();
    let control = node_at(&mut f, &tree, "item:sample.folders:0", Role::TextInput);
    assert_eq!(control.value(), Some("externally replaced valid folder"));
    assert_eq!(
        control.invalid(),
        None,
        "valid reload clears the old structured error"
    );
    assert_eq!(control.description(), Some(contracts::HELP));
    assert!(
        f.visual.debug_bounds("draft:sample.folders").is_none(),
        "reload closes the old add-entry draft"
    );
}
