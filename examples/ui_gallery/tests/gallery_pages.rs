//! Pins the 24 gallery pages, the stable `gallery-<page>-<variant>` selectors
//! on each new component page, single-page mode (`UI_GALLERY=<page>`) for every
//! page, and the deterministic open-surface baseline cases (`menu-open`,
//! `popover-open`, `dropdown-open`).

mod support;

use gpui::{
    AnyWindowHandle, Bounds, TestAppContext, WindowBounds, accesskit::Role, point, px, size,
};

yard_log_capture::install_before_main!();

const ALL_PAGES: &[(&str, &str)] = &[
    ("text", "TAB-text"),
    ("icon", "TAB-icon"),
    ("button", "TAB-button"),
    ("divider", "TAB-divider"),
    ("modal", "TAB-modal"),
    ("list", "TAB-list"),
    ("text-input", "TAB-text-input"),
    ("scroll", "TAB-scroll"),
    ("key-hint", "TAB-key-hint"),
    ("tooltip", "TAB-tooltip"),
    ("window-controls", "TAB-window-controls"),
    ("checkbox", "TAB-checkbox"),
    ("radio-group", "TAB-radio-group"),
    ("toggle-button-group", "TAB-toggle-button-group"),
    ("switch", "TAB-switch"),
    ("slider", "TAB-slider"),
    ("number-field", "TAB-number-field"),
    ("text-field", "TAB-text-field"),
    ("text-area", "TAB-text-area"),
    ("dropdown", "TAB-dropdown"),
    ("menu", "TAB-menu"),
    ("popover", "TAB-popover"),
    ("toast", "TAB-toast"),
    ("card", "TAB-card"),
];

const OPEN_SURFACE_CASES: &[&str] = &["menu-open", "popover-open", "dropdown-open"];

/// Required stable selectors (`gallery-<page>-<variant>`) for each new kit page.
const NEW_PAGE_SELECTORS: &[(&str, &str, &[&str])] = &[
    (
        "checkbox",
        "TAB-checkbox",
        &[
            "gallery-checkbox-unchecked",
            "gallery-checkbox-checked",
            "gallery-checkbox-mixed",
            "gallery-checkbox-description",
            "gallery-checkbox-disabled-unchecked",
            "gallery-checkbox-disabled-checked",
            "gallery-checkbox-disabled-mixed",
        ],
    ),
    (
        "radio-group",
        "TAB-radio-group",
        &[
            "gallery-radio-group-vertical",
            "gallery-radio-group-horizontal",
            "gallery-radio-group-disabled-option",
            "gallery-radio-group-disabled",
        ],
    ),
    (
        "toggle-button-group",
        "TAB-toggle-button-group",
        &[
            "gallery-toggle-button-group-text",
            "gallery-toggle-button-group-icons",
            "gallery-toggle-button-group-disabled-option",
            "gallery-toggle-button-group-disabled",
        ],
    ),
    (
        "switch",
        "TAB-switch",
        &[
            "gallery-switch-off",
            "gallery-switch-on",
            "gallery-switch-labeled",
            "gallery-switch-disabled-off",
            "gallery-switch-disabled-on",
        ],
    ),
    (
        "slider",
        "TAB-slider",
        &[
            "gallery-slider-default",
            "gallery-slider-min",
            "gallery-slider-max",
            "gallery-slider-stepped",
            "gallery-slider-disabled",
        ],
    ),
    (
        "number-field",
        "TAB-number-field",
        &[
            "gallery-number-field-default",
            "gallery-number-field-bounded",
            "gallery-number-field-error",
            "gallery-number-field-read-only",
            "gallery-number-field-disabled",
        ],
    ),
    (
        "text-field",
        "TAB-text-field",
        &[
            "gallery-text-field-default",
            "gallery-text-field-value",
            "gallery-text-field-focused",
            "gallery-text-field-error",
            "gallery-text-field-masked",
            "gallery-text-field-read-only",
            "gallery-text-field-disabled",
        ],
    ),
    (
        "text-area",
        "TAB-text-area",
        &[
            "gallery-text-area-placeholder",
            "gallery-text-area-multi-line",
            "gallery-text-area-wrapping",
            "gallery-text-area-focused",
            "gallery-text-area-selection",
            "gallery-text-area-read-only",
            "gallery-text-area-disabled",
        ],
    ),
    (
        "dropdown",
        "TAB-dropdown",
        &[
            "gallery-dropdown-selected",
            "gallery-dropdown-unselected",
            "gallery-dropdown-disabled",
        ],
    ),
    (
        "menu",
        "TAB-menu",
        &[
            "gallery-menu-basic",
            "gallery-menu-check",
            "gallery-menu-submenu",
            "gallery-menu-disabled",
        ],
    ),
    (
        "popover",
        "TAB-popover",
        &[
            "gallery-popover-default",
            "gallery-popover-actions",
            "gallery-popover-disabled",
        ],
    ),
    (
        "toast",
        "TAB-toast",
        &[
            "gallery-toast-info",
            "gallery-toast-warning",
            "gallery-toast-error",
            "gallery-toast-action",
        ],
    ),
    (
        "card",
        "TAB-card",
        &[
            "gallery-card-card",
            "gallery-card-section-header",
            "gallery-card-form-row",
            "gallery-card-action-row",
            "gallery-card-status-line",
        ],
    ),
];

fn run_child(test_name: &str, case: &str) -> Result<(), String> {
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test_name, "--nocapture"])
        .env("UI_GALLERY_PAGES_CHILD", case)
        .env("UI_GALLERY", case)
        .output()
        .unwrap();
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "UI_GALLERY={case} failed:\n{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

fn tab_selector_for(page: &str) -> Option<&'static str> {
    ALL_PAGES
        .iter()
        .find_map(|&(name, tab)| (name == page).then_some(tab))
}

fn selectors_for(page: &str) -> &'static [&'static str] {
    NEW_PAGE_SELECTORS
        .iter()
        .find_map(|&(name, _, selectors)| (name == page).then_some(selectors))
        .unwrap_or(&[])
}

#[gpui::test]
fn all_mode_places_24_tabs_and_every_new_page_variant(cx: &mut TestAppContext) {
    let Ok(mode) = std::env::var("UI_GALLERY_PAGES_CHILD") else {
        if let Err(err) = run_child("all_mode_places_24_tabs_and_every_new_page_variant", "all") {
            panic!("{err}");
        }
        return;
    };
    assert_eq!(mode, "all");

    cx.update(yard_ui::init);
    let mut issues = Vec::new();
    let (spans, _, _) = yard_log_capture::capture_trace(|trace| {
        cx.update(|cx| {
            let ext = yard_shell::Extension::new(cx, "ui_gallery").unwrap();
            ui_gallery::init(cx, &ext);
        });
        let options = gpui::WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(0.), px(0.)),
                size(px(3600.), px(1400.)),
            ))),
            ..gpui::WindowOptions::default()
        };
        let window = {
            let __yard_open = cx.update(|cx| cx.open_window(options, yard_shell::new_shell));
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
        let handle = AnyWindowHandle::from(window);
        handle
            .update(cx, |_, window, cx| {
                window.refresh();
                let _ = window.draw(cx);
            })
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(handle, cx);

        for &(_, tab) in ALL_PAGES {
            if visual.debug_bounds(tab).is_none() {
                issues.push(format!("missing tab {tab}"));
            }
        }

        for &(page, tab, selectors) in NEW_PAGE_SELECTORS {
            let Some(bounds) = visual.debug_bounds(tab) else {
                continue;
            };
            visual.simulate_click(bounds.center(), Default::default());
            handle
                .update(&mut visual, |_, window, cx| {
                    window.refresh();
                    let _ = window.draw(cx);
                })
                .unwrap();

            for &selector in selectors {
                match visual.debug_bounds(selector) {
                    None => issues.push(format!("{page}: missing selector {selector}")),
                    Some(b) if b.size.width <= px(0.) || b.size.height <= px(0.) => {
                        issues.push(format!(
                            "{page}: selector {selector} has non-positive bounds {b:?}"
                        ));
                    }
                    Some(_) => {}
                }
            }
        }
        support::collect_trace(trace)
    });

    let expected_span = format!("gallery-build pages={}", ALL_PAGES.len());
    if !spans.iter().any(|span| span == &expected_span) {
        issues.push(format!("expected span `{expected_span}`, got {spans:?}"));
    }

    assert!(
        issues.is_empty(),
        "UI_GALLERY=all failures ({}):\n{}",
        issues.len(),
        issues.join("\n")
    );
}

#[gpui::test]
fn every_page_renders_alone_without_tab_bar(cx: &mut TestAppContext) {
    let Ok(page) = std::env::var("UI_GALLERY_PAGES_CHILD") else {
        let mut failures = Vec::new();
        for &(page, _) in ALL_PAGES {
            if let Err(err) = run_child("every_page_renders_alone_without_tab_bar", page) {
                failures.push(err);
            }
        }
        assert!(
            failures.is_empty(),
            "{} of {} pages failed single-page mode:\n{}",
            failures.len(),
            ALL_PAGES.len(),
            failures.join("\n---\n")
        );
        return;
    };

    cx.update(yard_ui::init);
    let mut issues = Vec::new();
    let (spans, lines, _) = yard_log_capture::capture_trace(|trace| {
        cx.update(|cx| {
            let ext = yard_shell::Extension::new(cx, "ui_gallery").unwrap();
            ui_gallery::init(cx, &ext);
        });
        let options = gpui::WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(0.), px(0.)),
                size(px(1280.), px(1200.)),
            ))),
            ..gpui::WindowOptions::default()
        };
        let window = {
            let __yard_open = cx.update(|cx| cx.open_window(options, yard_shell::new_shell));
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
        let handle = AnyWindowHandle::from(window);
        handle
            .update(cx, |_, window, cx| {
                window.refresh();
                let _ = window.draw(cx);
            })
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(handle, cx);

        let own_tab = tab_selector_for(&page).and_then(|tab| visual.debug_bounds(tab));
        if own_tab.is_some() || visual.debug_bounds("TAB-text").is_some() {
            issues.push(format!("{page}: must render alone without a tab bar"));
        }

        for &selector in selectors_for(&page) {
            match visual.debug_bounds(selector) {
                None => issues.push(format!("{page}: missing selector {selector}")),
                Some(b) if b.size.width <= px(0.) || b.size.height <= px(0.) => {
                    issues.push(format!(
                        "{page}: selector {selector} has non-positive bounds {b:?}"
                    ));
                }
                Some(_) => {}
            }
        }
        support::collect_trace(trace)
    });

    if !spans.iter().any(|span| span == "gallery-build pages=1") {
        issues.push(format!(
            "{page}: expected span `gallery-build pages=1`, got {spans:?}"
        ));
    }
    let expected_placed = format!("gallery-build pages=1: DEBUG message=page placed page={page}");
    if !lines.iter().any(|line| line == &expected_placed) {
        issues.push(format!("{page}: expected `{expected_placed}` in {lines:?}"));
    }
    let expected_render = format!("page={page}");
    if !lines
        .iter()
        .any(|line| line.contains(": TRACE") && line.contains(&expected_render))
    {
        issues.push(format!(
            "{page}: expected TRACE render line with `{expected_render}` in {lines:?}"
        ));
    }

    assert!(
        issues.is_empty(),
        "single-page mode `{page}` failures:\n{}",
        issues.join("\n")
    );
}

#[gpui::test]
fn open_surface_cases_place_their_surfaces_on_first_frame(cx: &mut TestAppContext) {
    let Ok(case) = std::env::var("UI_GALLERY_PAGES_CHILD") else {
        let mut failures = Vec::new();
        for &case in OPEN_SURFACE_CASES {
            if let Err(err) = run_child(
                "open_surface_cases_place_their_surfaces_on_first_frame",
                case,
            ) {
                failures.push(err);
            }
        }
        assert!(
            failures.is_empty(),
            "{} of {} open-surface cases failed:\n{}",
            failures.len(),
            OPEN_SURFACE_CASES.len(),
            failures.join("\n---\n")
        );
        return;
    };

    cx.update(yard_ui::init);
    let mut issues = Vec::new();
    let (spans, _, _) = yard_log_capture::capture_trace(|trace| {
        cx.update(|cx| {
            let ext = yard_shell::Extension::new(cx, "ui_gallery").unwrap();
            ui_gallery::init(cx, &ext);
        });
        let options = gpui::WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(0.), px(0.)),
                size(px(1280.), px(800.)),
            ))),
            ..gpui::WindowOptions::default()
        };
        let window = {
            let __yard_open = cx.update(|cx| cx.open_window(options, yard_shell::new_shell));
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
        let handle = AnyWindowHandle::from(window);
        let mut visual = gpui::VisualTestContext::from_window(handle, cx);
        visual.update(|window, _| window.activate_window());
        // Settle the initial frames without clicking any trigger.
        for _ in 0..3 {
            visual.run_until_parked();
            visual.update(|window, cx| {
                window.refresh();
                let _ = window.draw(cx);
            });
            visual.run_until_parked();
        }

        for tab in ["TAB-text", "TAB-menu", "TAB-popover", "TAB-dropdown"] {
            if visual.debug_bounds(tab).is_some() {
                issues.push(format!(
                    "{case}: must render alone without a tab bar ({tab})"
                ));
            }
        }

        match case.as_str() {
            "menu-open" => {
                for selector in ["menu-surface", "menu-submenu"] {
                    match visual.debug_bounds(selector) {
                        None => issues.push(format!(
                            "menu-open: missing open surface selector `{selector}`"
                        )),
                        Some(b) if b.size.width <= px(0.) || b.size.height <= px(0.) => {
                            issues.push(format!(
                                "menu-open: selector `{selector}` has non-positive bounds {b:?}"
                            ));
                        }
                        Some(_) => {}
                    }
                }
                visual.update(|window, cx| {
                    match yard_ui::Menu::a11y_nodes(window, cx) {
                        None => issues.push(
                            "menu-open: expected an open main menu in Menu::a11y_nodes".into(),
                        ),
                        Some((_, root, rows)) => {
                            if root.role() != Role::Menu {
                                issues.push(format!(
                                    "menu-open: expected main menu Role::Menu, got {:?}",
                                    root.role()
                                ));
                            }
                            if !rows
                                .iter()
                                .any(|(_, node)| node.role() == Role::MenuItemCheckBox)
                            {
                                issues.push(
                                    "menu-open: expected a check row (Role::MenuItemCheckBox) in the open menu".into(),
                                );
                            }
                            if !rows.iter().any(|(_, node)| node.is_disabled()) {
                                issues.push(
                                    "menu-open: expected a disabled row in the open menu".into(),
                                );
                            }
                            if !rows.iter().any(|(_, node)| {
                                node.has_popup().is_some() && node.is_expanded() == Some(true)
                            }) {
                                issues.push(
                                    "menu-open: expected an expanded submenu row in the open menu"
                                        .into(),
                                );
                            }
                        }
                    }
                    match yard_ui::Menu::submenu_a11y_nodes(window, cx) {
                        None => issues.push(
                            "menu-open: expected an open submenu in Menu::submenu_a11y_nodes"
                                .into(),
                        ),
                        Some((_, sub_root, sub_rows)) => {
                            if sub_root.role() != Role::Menu || sub_rows.is_empty() {
                                issues.push(format!(
                                    "menu-open: expected non-empty Role::Menu submenu, got role={:?} rows={}",
                                    sub_root.role(),
                                    sub_rows.len()
                                ));
                            }
                        }
                    }
                });
            }
            "popover-open" => {
                let surface = ["gallery-popover-body", "popover-body", "yard-popover"]
                    .into_iter()
                    .find_map(|selector| visual.debug_bounds(selector).map(|b| (selector, b)));
                match surface {
                    None => issues.push(
                        "popover-open: expected open popover surface (`gallery-popover-body`, `popover-body`, or `yard-popover`)".into(),
                    ),
                    Some((selector, b)) if b.size.width <= px(0.) || b.size.height <= px(0.) => {
                        issues.push(format!(
                            "popover-open: surface `{selector}` has non-positive bounds {b:?}"
                        ));
                    }
                    Some(_) => {}
                }
            }
            "dropdown-open" => {
                match visual.debug_bounds("menu-surface") {
                    None => issues.push(
                        "dropdown-open: missing open dropdown popup selector `menu-surface`".into(),
                    ),
                    Some(b) if b.size.width <= px(0.) || b.size.height <= px(0.) => {
                        issues.push(format!(
                            "dropdown-open: `menu-surface` has non-positive bounds {b:?}"
                        ));
                    }
                    Some(_) => {}
                }
                visual.update(|window, cx| match yard_ui::Menu::a11y_nodes(window, cx) {
                    None => issues.push(
                        "dropdown-open: expected an open dropdown menu in Menu::a11y_nodes".into(),
                    ),
                    Some((_, root, rows)) => {
                        if root.role() != Role::Menu {
                            issues.push(format!(
                                "dropdown-open: expected Role::Menu, got {:?}",
                                root.role()
                            ));
                        }
                        if !rows
                            .iter()
                            .any(|(_, node)| node.role() == Role::MenuItemCheckBox)
                        {
                            issues.push(
                                "dropdown-open: expected dropdown option rows (Role::MenuItemCheckBox)"
                                    .into(),
                            );
                        }
                    }
                });
            }
            other => panic!("unexpected open-surface case {other}"),
        }
        support::collect_trace(trace)
    });

    if !spans.iter().any(|span| span == "gallery-build pages=1") {
        issues.push(format!(
            "{case}: expected span `gallery-build pages=1`, got {spans:?}"
        ));
    }

    assert!(
        issues.is_empty(),
        "open-surface case `{case}` failures:\n{}",
        issues.join("\n")
    );
}
