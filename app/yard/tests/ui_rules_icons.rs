#[allow(dead_code)]
#[path = "../../../crates/yard_ui/tests/support/a11y.rs"]
mod a11y;
mod window_bars_support;

use gpui::{
    AppContext, AssetSource, Context, FocusHandle, InteractiveElement, IntoElement, Modifiers,
    ParentElement, Render, Styled, TestAppContext, Window, div, point, px,
};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use window_bars_support::{
    TOGGLE_LEFT, TOGGLE_RIGHT, TextRecorder, both_open, click, large_app, populated,
};
use yard_test::TestApp;
use yard_ui::{
    Assets, IconId, IconName, Menu, NumberField, ProductIconTheme, clear_icon_draws_for_test,
    icon_draws_for_test, render_menu_overlay,
};

const CUSTOM_CHEVRON: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M5 3l6 5-6 5z"/></svg>"#;
const CUSTOM_CHECK: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M2 8l4 4 8-8z"/></svg>"#;
const CUSTOM_DASH: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="3" y="7" width="10" height="2"/></svg>"#;
const CUSTOM_PLUS: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M7 3h2v10H7zM3 7h10v2H3z"/></svg>"#;
#[cfg(feature = "dev")]
const CUSTOM_MENU: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="2" y="3" width="12" height="2"/><rect x="2" y="11" width="12" height="2"/></svg>"#;

#[cfg(feature = "dev")]
gpui::actions!(ui_rules_icons_tests, [MenuBarProbeAction]);

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the repository root exists")
        .to_path_buf()
}

fn icon_name_by_id(id: &str) -> Option<IconName> {
    IconName::ALL
        .iter()
        .copied()
        .find(|&name| IconId::from(name).as_str() == id)
}

struct MenuHost {
    focus: FocusHandle,
}

impl Render for MenuHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .relative()
            .track_focus(&self.focus)
            .child(render_menu_overlay(&self.focus, window, cx))
    }
}

#[gpui::test]
fn menu_submenu_and_checked_rows_draw_icons_not_text_glyphs(_cx: &mut TestAppContext) {
    let text = Arc::new(TextRecorder::default());
    let mut cx =
        TestAppContext::build_with_text_system(gpui::TestDispatcher::new(0), None, text.clone());
    let app = TestApp::builder()
        .extension("menu-icons", |cx, ext| {
            ext.register_product_icon_theme(
                cx,
                ProductIconTheme::new("Menu Icons")
                    .icon("yard.chevron_right", CUSTOM_CHEVRON)
                    .icon("yard.check", CUSTOM_CHECK),
            );
        })
        .settings(json!({"theme": {"product_icon_theme": "Menu Icons"}}))
        .boot(&mut cx);

    let mut visual = app.visual(&cx);
    visual.update(|window, cx| {
        window.replace_root(cx, |_, cx| MenuHost {
            focus: cx.focus_handle(),
        });
        window.refresh();
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();

    text.lines.lock().unwrap().clear();
    cx.update(clear_icon_draws_for_test);

    visual.update(|window, cx| {
        Menu::new("icon-rules-menu")
            .entry("Rename", |_, _| {})
            .check("Sort", true, |_, _| {})
            .check("Reverse", false, |_, _| {})
            .submenu("Share", |sub| sub.entry("Mail", |_, _| {}))
            .open(window, cx, point(px(20.), px(20.)));
        window.refresh();
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();

    assert!(
        visual.debug_bounds("menu-surface").is_some(),
        "menu must be open before inspecting its icons and text"
    );

    let shaped = text.lines.lock().unwrap().clone();
    assert!(
        shaped.iter().any(|line| line == "Sort") && shaped.iter().any(|line| line == "Share"),
        "TextRecorder must observe the open menu labels, got: {shaped:?}"
    );
    let glyph_text: Vec<_> = shaped
        .iter()
        .filter(|line| line.contains('›') || line.contains('✓'))
        .cloned()
        .collect();
    assert!(
        glyph_text.is_empty(),
        "menu rows must not draw text glyphs › or ✓, shaped: {glyph_text:?}"
    );

    cx.update(clear_icon_draws_for_test);
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let draws = cx.read(icon_draws_for_test);

    let chevrons: Vec<_> = draws
        .iter()
        .filter(|draw| draw.id == IconId::from(IconName::ChevronRight))
        .collect();
    assert_eq!(
        chevrons.len(),
        1,
        "submenu row must draw IconName::ChevronRight once; draws: {draws:?}"
    );
    assert_eq!(
        chevrons[0].bytes, CUSTOM_CHEVRON,
        "submenu IconName::ChevronRight must go through the product icon theme"
    );

    let checks: Vec<_> = draws
        .iter()
        .filter(|draw| draw.id == IconId::from(IconName::Check))
        .collect();
    assert_eq!(
        checks.len(),
        1,
        "checked row (and not the unchecked row) must draw IconName::Check once; draws: {draws:?}"
    );
    assert_eq!(
        checks[0].bytes, CUSTOM_CHECK,
        "checked row IconName::Check must go through the product icon theme"
    );
}

#[cfg(feature = "dev")]
#[gpui::test]
fn collapsed_menu_bar_draws_menu_icon_not_trigram_and_keeps_accessible_name(
    _cx: &mut TestAppContext,
) {
    let text = Arc::new(TextRecorder::default());
    let mut cx =
        TestAppContext::build_with_text_system(gpui::TestDispatcher::new(0), None, text.clone());
    let app = TestApp::builder()
        .extension("menu-bar-icons", |cx, ext| {
            ext.register_product_icon_theme(
                cx,
                ProductIconTheme::new("Menu Bar Icons").icon("yard.menu", CUSTOM_MENU),
            );
            cx.on_action(|_: &MenuBarProbeAction, _| {});
            yard_shell::force_menu_bar(cx, true);
        })
        .menus(|_, _| {
            vec![
                gpui::Menu::new("File")
                    .items(vec![gpui::MenuItem::action("New", MenuBarProbeAction)]),
                gpui::Menu::new("Edit")
                    .items(vec![gpui::MenuItem::action("Copy", MenuBarProbeAction)]),
                gpui::Menu::new("View")
                    .items(vec![gpui::MenuItem::action("Zoom", MenuBarProbeAction)]),
                gpui::Menu::new("Window")
                    .items(vec![gpui::MenuItem::action("Minimize", MenuBarProbeAction)]),
                gpui::Menu::new("Help")
                    .items(vec![gpui::MenuItem::action("About", MenuBarProbeAction)]),
            ]
        })
        .settings(json!({"theme": {"product_icon_theme": "Menu Bar Icons"}}))
        .boot(&mut cx);

    let mut visual = app.visual(&cx);
    cx.simulate_window_resize(app.window().into(), gpui::size(px(1000.), px(600.)));
    for _ in 0..2 {
        app.draw(&mut cx);
    }
    assert!(
        visual.debug_bounds("app-menu-0").is_some()
            && visual.debug_bounds("yard-menu-bar-overflow").is_none(),
        "wide window should start with an expanded menu bar"
    );

    text.lines.lock().unwrap().clear();
    cx.simulate_window_resize(app.window().into(), gpui::size(px(260.), px(600.)));
    for _ in 0..3 {
        app.draw(&mut cx);
    }
    assert!(
        visual.debug_bounds("yard-menu-bar-overflow").is_some(),
        "narrow window must collapse the menu bar into the overflow button"
    );

    let (_, root, items) = visual.update(|window, cx| {
        yard_shell::menu_bar_a11y_nodes(window, cx).expect("collapsed menu bar accessibility nodes")
    });
    assert_eq!(root.label(), Some("Application menu"));
    assert!(
        items
            .iter()
            .any(|(_, node)| node.label() == Some("Application menu")),
        "collapsed menu bar button must keep accessible name \"Application menu\": {items:?}"
    );

    let shaped = text.lines.lock().unwrap().clone();
    assert!(
        !shaped.iter().any(|line| line.contains('☰')),
        "collapsed menu bar button must not draw text glyph ☰; shaped: {shaped:?}"
    );

    cx.update(clear_icon_draws_for_test);
    app.draw(&mut cx);
    let draws = cx.read(icon_draws_for_test);
    let menu_icon = icon_name_by_id("yard.menu")
        .expect("IconName::Menu (id yard.menu, path icons/menu.svg) must exist in IconName::ALL");
    assert_eq!(menu_icon.path(), "icons/menu.svg");
    let menu_draws: Vec<_> = draws
        .iter()
        .filter(|draw| draw.id.as_str() == "yard.menu")
        .collect();
    assert_eq!(
        menu_draws.len(),
        1,
        "collapsed menu bar button must draw IconName::Menu once; draws: {draws:?}"
    );
    assert_eq!(
        menu_draws[0].bytes, CUSTOM_MENU,
        "collapsed menu bar IconName::Menu must go through the product icon theme"
    );
}

struct NumberFieldHost {
    field: gpui::Entity<NumberField>,
}

impl Render for NumberFieldHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(px(300.)).p_4().child(self.field.clone())
    }
}

#[gpui::test]
fn number_field_steppers_draw_dash_and_plus_through_product_icon_theme(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .extension("stepper-icons", |cx, ext| {
            ext.register_product_icon_theme(
                cx,
                ProductIconTheme::new("Stepper Icons")
                    .icon("yard.dash", CUSTOM_DASH)
                    .icon("yard.plus", CUSTOM_PLUS),
            );
        })
        .settings(json!({"theme": {"product_icon_theme": "Stepper Icons"}}))
        .boot(cx);

    let mut visual = app.visual(cx);
    visual.update(|window, cx| {
        window.replace_root(cx, |window, cx| NumberFieldHost {
            field: cx.new(|cx| {
                NumberField::new(window, cx)
                    .label("Count")
                    .range(0., 100.)
                    .value(50.)
            }),
        });
    });

    cx.update(clear_icon_draws_for_test);
    app.draw(cx);
    assert!(visual.debug_bounds("number-field-decrement").is_some());
    assert!(visual.debug_bounds("number-field-increment").is_some());

    let themed_draws = cx.read(icon_draws_for_test);
    let plus = themed_draws
        .iter()
        .find(|draw| draw.id == IconId::from(IconName::Plus))
        .unwrap_or_else(|| {
            panic!("NumberField increment must draw IconName::Plus; draws: {themed_draws:?}")
        });
    assert_eq!(
        plus.bytes, CUSTOM_PLUS,
        "NumberField increment IconName::Plus must go through the product icon theme"
    );

    let dash_icon = icon_name_by_id("yard.dash")
        .expect("IconName::Dash (id yard.dash, path icons/dash.svg) must exist in IconName::ALL");
    assert_eq!(dash_icon.path(), "icons/dash.svg");
    let dash = themed_draws
        .iter()
        .find(|draw| draw.id.as_str() == "yard.dash")
        .unwrap_or_else(|| {
            panic!("NumberField decrement must draw IconName::Dash; draws: {themed_draws:?}")
        });
    assert_eq!(
        dash.bytes, CUSTOM_DASH,
        "NumberField decrement IconName::Dash must go through the product icon theme"
    );

    cx.update(clear_icon_draws_for_test);
    app.write_settings(cx, json!({"theme": {"product_icon_theme": "Default"}}));
    app.draw(cx);
    let default_draws = cx.read(icon_draws_for_test);
    let bundled_dash = Assets
        .load("icons/dash.svg")
        .unwrap()
        .expect("icons/dash.svg bundled");
    let bundled_plus = Assets
        .load("icons/plus.svg")
        .unwrap()
        .expect("icons/plus.svg bundled");
    assert_eq!(
        default_draws
            .iter()
            .find(|draw| draw.id.as_str() == "yard.dash")
            .expect("default dash draw")
            .bytes,
        bundled_dash.as_ref()
    );
    assert_eq!(
        default_draws
            .iter()
            .find(|draw| draw.id == IconId::from(IconName::Plus))
            .expect("default plus draw")
            .bytes,
        bundled_plus.as_ref()
    );
}

#[gpui::test]
fn number_field_steppers_show_localized_tooltips_including_when_disabled_at_bounds(
    _cx: &mut TestAppContext,
) {
    const TOOLTIP_DELAY: Duration = Duration::from_millis(600);

    let text = Arc::new(TextRecorder::default());
    let mut cx =
        TestAppContext::build_with_text_system(gpui::TestDispatcher::new(0), None, text.clone());
    let app = TestApp::builder()
        .settings(json!({"language": {"locale": "en"}}))
        .boot(&mut cx);
    cx.simulate_window_resize(app.window().into(), gpui::size(px(800.), px(600.)));

    let mut visual = app.visual(&cx);
    let field = visual.update(|window, cx| {
        let field = cx.new(|cx| {
            NumberField::new(window, cx)
                .label("Count")
                .range(0., 10.)
                .step(1.)
                .value(5.)
        });
        let host_field = field.clone();
        window.replace_root(cx, move |_, _| NumberFieldHost { field: host_field });
        field
    });
    app.draw(&mut cx);

    let away = point(px(750.), px(550.));
    let flush_text = |cx: &TestAppContext| {
        text.lines.lock().unwrap().clear();
        cx.read(|cx| cx.text_system().add_fonts(vec![]).unwrap());
    };

    let mut tooltip_failures = Vec::new();

    for (locale, expected_dec, expected_inc, other_dec, other_inc) in [
        ("en", "Decrement", "Increment", "Giảm", "Tăng"),
        ("vi", "Giảm", "Tăng", "Decrement", "Increment"),
    ] {
        app.write_settings(&mut cx, json!({"language": {"locale": locale}}));
        visual.simulate_mouse_move(away, None, Modifiers::default());
        app.draw(&mut cx);
        cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), locale));

        for (case, value, dec_disabled, inc_disabled) in [
            ("in range", 5., false, false),
            ("at minimum bound", 0., true, false),
            ("at maximum bound", 10., false, true),
        ] {
            visual.update(|_, cx| {
                field.update(cx, |field, cx| field.set_value(value, cx));
            });
            visual.simulate_mouse_move(away, None, Modifiers::default());
            app.draw(&mut cx);

            let tree = a11y::draw_tree(&mut visual);
            let root = a11y::root_id(&tree);
            let (_, dec_node) = a11y::find_in(&tree, root, gpui::Role::Button, expected_dec);
            let (_, inc_node) = a11y::find_in(&tree, root, gpui::Role::Button, expected_inc);
            assert_eq!(
                dec_node.label(),
                Some(expected_dec),
                "{locale} ({case}): decrement accessible name"
            );
            assert_eq!(
                inc_node.label(),
                Some(expected_inc),
                "{locale} ({case}): increment accessible name"
            );
            assert_eq!(
                dec_node.is_disabled(),
                dec_disabled,
                "{locale} ({case}): decrement disabled state"
            );
            assert_eq!(
                inc_node.is_disabled(),
                inc_disabled,
                "{locale} ({case}): increment disabled state"
            );

            // Unhovered draw must not render either stepper's label as visible text.
            flush_text(&cx);
            app.draw(&mut cx);
            let unhovered = text.lines.lock().unwrap().clone();
            for forbidden in [
                expected_dec,
                expected_inc,
                other_dec,
                other_inc,
                "yard_ui.decrement",
                "yard_ui.increment",
            ] {
                assert!(
                    !unhovered.iter().any(|line| line == forbidden),
                    "{locale} ({case}): unhovered draw must not shape {forbidden:?}; shaped: {unhovered:?}"
                );
            }

            let dec_label = dec_node.label().expect("decrement label").to_owned();
            let inc_label = inc_node.label().expect("increment label").to_owned();

            for (selector, expected, unexpected, disabled) in [
                (
                    "number-field-decrement",
                    dec_label.as_str(),
                    expected_inc,
                    dec_disabled,
                ),
                (
                    "number-field-increment",
                    inc_label.as_str(),
                    expected_dec,
                    inc_disabled,
                ),
            ] {
                visual.simulate_mouse_move(away, None, Modifiers::default());
                app.draw(&mut cx);

                let center = visual
                    .debug_bounds(selector)
                    .unwrap_or_else(|| panic!("{locale} ({case}): {selector} bounds"))
                    .center();
                visual.simulate_mouse_move(center, None, Modifiers::default());
                cx.executor().advance_clock(TOOLTIP_DELAY);
                cx.run_until_parked();

                flush_text(&cx);
                app.draw(&mut cx);
                let shaped = text.lines.lock().unwrap().clone();
                if !shaped.iter().any(|line| line == expected) {
                    tooltip_failures.push(format!(
                        "{locale} ({case}): hovering {selector} (disabled={disabled}) must show tooltip {expected:?} matching its accessible name; shaped: {shaped:?}"
                    ));
                }
                for forbidden in [
                    unexpected,
                    other_dec,
                    other_inc,
                    "yard_ui.decrement",
                    "yard_ui.increment",
                ] {
                    if shaped.iter().any(|line| line == forbidden) {
                        tooltip_failures.push(format!(
                            "{locale} ({case}): hovering {selector} must not show {forbidden:?}; shaped: {shaped:?}"
                        ));
                    }
                }
            }
        }
    }

    assert!(
        tooltip_failures.is_empty(),
        "NumberField stepper buttons must show localized tooltips matching their accessible names (including when disabled at bounds):\n{}",
        tooltip_failures.join("\n")
    );
}

#[gpui::test]
fn side_bar_toggles_draw_zeds_threads_sidebar_icons(cx: &mut TestAppContext) {
    // Expected Zed IconNames and their asset paths (matching Zed's crates/icons/src/icons.rs):
    // - IconName::ThreadsSidebarLeftOpen   -> icons/threads_sidebar_left_open.svg
    // - IconName::ThreadsSidebarLeftClosed -> icons/threads_sidebar_left_closed.svg
    // - IconName::ThreadsSidebarRightOpen  -> icons/threads_sidebar_right_open.svg
    // - IconName::ThreadsSidebarRightClosed -> icons/threads_sidebar_right_closed.svg
    let expected_icons = [
        (
            "yard.threads_sidebar_left_open",
            "icons/threads_sidebar_left_open.svg",
        ),
        (
            "yard.threads_sidebar_left_closed",
            "icons/threads_sidebar_left_closed.svg",
        ),
        (
            "yard.threads_sidebar_right_open",
            "icons/threads_sidebar_right_open.svg",
        ),
        (
            "yard.threads_sidebar_right_closed",
            "icons/threads_sidebar_right_closed.svg",
        ),
    ];

    let app = large_app(cx, both_open(), populated);
    let mut visual = app.visual(cx);

    let states = [
        (
            "both open",
            [
                (
                    "yard.threads_sidebar_left_open",
                    "icons/threads_sidebar_left_open.svg",
                ),
                (
                    "yard.threads_sidebar_right_open",
                    "icons/threads_sidebar_right_open.svg",
                ),
            ],
        ),
        (
            "left closed, right open",
            [
                (
                    "yard.threads_sidebar_left_closed",
                    "icons/threads_sidebar_left_closed.svg",
                ),
                (
                    "yard.threads_sidebar_right_open",
                    "icons/threads_sidebar_right_open.svg",
                ),
            ],
        ),
        (
            "both closed",
            [
                (
                    "yard.threads_sidebar_left_closed",
                    "icons/threads_sidebar_left_closed.svg",
                ),
                (
                    "yard.threads_sidebar_right_closed",
                    "icons/threads_sidebar_right_closed.svg",
                ),
            ],
        ),
    ];

    for (index, (label, expected)) in states.into_iter().enumerate() {
        if index == 1 {
            click(&mut visual, TOGGLE_LEFT);
        } else if index == 2 {
            click(&mut visual, TOGGLE_RIGHT);
        }
        cx.update(clear_icon_draws_for_test);
        app.draw(cx);
        let draws = cx.read(icon_draws_for_test);

        let legacy: Vec<_> = draws
            .iter()
            .filter(|draw| draw.id.as_str().starts_with("yard.side_bar_"))
            .map(|draw| draw.id.as_str().to_owned())
            .collect();
        assert!(
            legacy.is_empty(),
            "{label}: side bar toggles must use Zed's threads_sidebar_* icons, not {legacy:?}"
        );

        for (expected_id, expected_path) in expected {
            let draw = draws
                .iter()
                .find(|draw| draw.id.as_str() == expected_id)
                .unwrap_or_else(|| {
                    panic!(
                        "{label}: expected side bar toggle to draw {expected_id} ({expected_path}); draws: {draws:?}"
                    )
                });
            let icon = icon_name_by_id(expected_id).unwrap_or_else(|| {
                panic!("{expected_id} must be a bundled IconName in IconName::ALL")
            });
            assert_eq!(icon.path(), expected_path, "{label}: {expected_id}");
            let asset_bytes = Assets
                .load(expected_path)
                .unwrap()
                .unwrap_or_else(|| panic!("missing bundled asset {expected_path}"));
            assert_eq!(
                draw.bytes,
                asset_bytes.as_ref(),
                "{label}: drawn bytes must match {expected_path}"
            );
        }
    }

    for (id, path) in expected_icons {
        let icon = icon_name_by_id(id)
            .unwrap_or_else(|| panic!("expected {id} ({path}) in IconName::ALL"));
        assert_eq!(icon.path(), path);
    }
}

const ICON_GLYPHS: &[char] = &['›', '✓', '✔', '×', '☰', '−', '…', '▸', '▾'];

fn is_test_file(path: &Path) -> bool {
    let name = path.file_name().unwrap().to_string_lossy();
    name == "tests.rs"
        || name == "testing.rs"
        || name.ends_with("_tests.rs")
        || path.components().any(|part| part.as_os_str() == "tests")
}

fn collect_rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rust_files(&path, out);
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs")
            && !is_test_file(&path)
        {
            out.push(path);
        }
    }
}

fn has_ui_rules_exemption(line: &str) -> bool {
    line.split_once("// ui-rules:")
        .is_some_and(|(_, reason)| !reason.trim().is_empty())
}

fn is_icon_glyph_literal(value: &str) -> bool {
    let trimmed = value.trim();
    !trimmed.is_empty() && trimmed.chars().all(|ch| ICON_GLYPHS.contains(&ch))
}

fn decode_escape(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Option<char> {
    match chars.next()? {
        '\\' => Some('\\'),
        '"' => Some('"'),
        '\'' => Some('\''),
        'n' => Some('\n'),
        'r' => Some('\r'),
        't' => Some('\t'),
        '0' => Some('\0'),
        'u' if chars.peek() == Some(&'{') => {
            chars.next();
            let mut hex = String::new();
            while let Some(&ch) = chars.peek() {
                chars.next();
                if ch == '}' {
                    break;
                }
                if ch != '_' {
                    hex.push(ch);
                }
            }
            u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32)
        }
        other => Some(other),
    }
}

fn scan_icon_glyph_literals(source: &str) -> Vec<(usize, String)> {
    let lines: Vec<&str> = source.lines().collect();
    let mut violations = Vec::new();
    let mut chars = source.chars().peekable();
    let mut line = 1usize;
    let mut prev = '\0';

    while let Some(ch) = chars.next() {
        if ch == '\n' {
            line += 1;
            prev = ch;
            continue;
        }
        // Line comment.
        if ch == '/' && chars.peek() == Some(&'/') {
            for c in chars.by_ref() {
                if c == '\n' {
                    line += 1;
                    break;
                }
            }
            prev = '\n';
            continue;
        }
        // Nested block comment.
        if ch == '/' && chars.peek() == Some(&'*') {
            chars.next();
            let mut depth = 1usize;
            while depth > 0 {
                let Some(c) = chars.next() else {
                    break;
                };
                if c == '\n' {
                    line += 1;
                } else if c == '/' && chars.peek() == Some(&'*') {
                    chars.next();
                    depth += 1;
                } else if c == '*' && chars.peek() == Some(&'/') {
                    chars.next();
                    depth -= 1;
                }
            }
            prev = '/';
            continue;
        }
        // Raw string literal: r"...", r#"..."#, br#"..."#, cr#"..."#.
        if ch == 'r' && (!prev.is_ascii_alphanumeric() && prev != '_' || prev == 'b' || prev == 'c')
        {
            let mut probe = chars.clone();
            let mut hashes = 0usize;
            while probe.peek() == Some(&'#') {
                probe.next();
                hashes += 1;
            }
            if probe.peek() == Some(&'"') {
                for _ in 0..=hashes {
                    chars.next();
                }
                let start_line = line;
                let mut value = String::new();
                while let Some(c) = chars.next() {
                    if c == '\n' {
                        line += 1;
                    }
                    if c == '"' {
                        let mut end_probe = chars.clone();
                        let mut matched = 0usize;
                        while matched < hashes && end_probe.peek() == Some(&'#') {
                            end_probe.next();
                            matched += 1;
                        }
                        if matched == hashes {
                            for _ in 0..hashes {
                                chars.next();
                            }
                            break;
                        }
                    }
                    value.push(c);
                }
                let source_line = lines.get(start_line - 1).copied().unwrap_or_default();
                if is_icon_glyph_literal(&value) && !has_ui_rules_exemption(source_line) {
                    violations.push((start_line, value));
                }
                prev = '"';
                continue;
            }
        }
        // Normal string literal.
        if ch == '"' {
            let start_line = line;
            let mut value = String::new();
            while let Some(c) = chars.next() {
                if c == '\\' {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                        line += 1;
                        continue;
                    }
                    if let Some(decoded) = decode_escape(&mut chars) {
                        value.push(decoded);
                    }
                } else if c == '"' {
                    break;
                } else {
                    if c == '\n' {
                        line += 1;
                    }
                    value.push(c);
                }
            }
            let source_line = lines.get(start_line - 1).copied().unwrap_or_default();
            if is_icon_glyph_literal(&value) && !has_ui_rules_exemption(source_line) {
                violations.push((start_line, value));
            }
            prev = '"';
            continue;
        }
        // Char literal (distinguished from lifetime tokens like 'a or 'static).
        if ch == '\'' {
            let mut probe = chars.clone();
            let char_lit = match probe.next() {
                Some('\\') => {
                    let decoded = decode_escape(&mut probe);
                    (probe.next() == Some('\'')).then_some(decoded).flatten()
                }
                Some(c) if c != '\'' && c != '\n' => (probe.next() == Some('\'')).then_some(c),
                _ => None,
            };
            if let Some(decoded) = char_lit {
                chars = probe;
                let source_line = lines.get(line - 1).copied().unwrap_or_default();
                if ICON_GLYPHS.contains(&decoded) && !has_ui_rules_exemption(source_line) {
                    violations.push((line, decoded.to_string()));
                }
                prev = '\'';
                continue;
            }
        }
        prev = ch;
    }

    violations
}

#[test]
fn source_has_no_icon_glyph_string_literals() {
    // Sanity-check the scanner's allow and refuse rules before scanning the workspace.
    let synthetic = concat!(
        "// comment with \"✓\" and '☰'\n",
        "let prose = \"Search…\";\n",
        "let dims = format!(\"{} × {}\", 1, 2);\n",
        "let allowed = \"☰\"; // ui-rules: platform fixture\n",
        "let empty_reason = \"×\"; // ui-rules:\n",
        "let bad_glyph = \"−\";\n",
        "let bad_escape = \"\\u{2713}\";\n",
        "let bad_char = '▾';\n",
    );
    assert_eq!(
        scan_icon_glyph_literals(synthetic),
        vec![
            (5, "×".to_owned()),
            (6, "−".to_owned()),
            (7, "✓".to_owned()),
            (8, "▾".to_owned()),
        ]
    );

    let root = repository();
    let mut scan_roots = vec![
        root.join("crates/yard_ui/src"),
        root.join("crates/yard_shell/src"),
    ];
    for group in ["extensions", "examples"] {
        let dir = root.join(group);
        for entry in fs::read_dir(&dir)
            .expect("workspace group exists")
            .flatten()
        {
            let src = entry.path().join("src");
            if src.is_dir() {
                scan_roots.push(src);
            }
        }
    }

    let mut files = Vec::new();
    for dir in &scan_roots {
        collect_rust_files(dir, &mut files);
    }
    files.sort();
    assert!(!files.is_empty(), "expected source files to scan");

    let mut violations = Vec::new();
    for path in files {
        let source = fs::read_to_string(&path).expect("read Rust source");
        let relative = path
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        for (line, literal) in scan_icon_glyph_literals(&source) {
            violations.push(format!("{relative}:{line}: icon-glyph literal {literal:?}"));
        }
    }

    assert!(
        violations.is_empty(),
        "drawing code must use yard_ui::Icon instead of icon-glyph literals \
         (mark documented exceptions with `// ui-rules: <reason>`):\n{}",
        violations.join("\n")
    );
}
