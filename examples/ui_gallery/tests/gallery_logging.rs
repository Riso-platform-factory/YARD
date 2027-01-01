mod support;

use gpui::{AnyWindowHandle, Bounds, TestAppContext, WindowBounds, point, px, size};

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

fn tab_selector_for(page: &str) -> Option<&'static str> {
    ALL_PAGES
        .iter()
        .find_map(|&(name, tab)| (name == page).then_some(tab))
}

fn run_child(case: Option<&str>) {
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "gallery_builds_its_pages_and_logs_per_case",
            "--nocapture",
        ])
        .env("UI_GALLERY_TEST_CHILD", case.unwrap_or("unset"));
    match case {
        Some(value) => {
            command.env("UI_GALLERY", value);
        }
        None => {
            command.env_remove("UI_GALLERY");
        }
    }
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "child {case:?} failed:\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[gpui::test]
fn gallery_builds_its_pages_and_logs_per_case(cx: &mut TestAppContext) {
    let Ok(mode) = std::env::var("UI_GALLERY_TEST_CHILD") else {
        run_child(None);
        run_child(Some(""));
        run_child(Some("all"));
        run_child(Some("text"));
        run_child(Some("window-controls"));
        run_child(Some("checkbox"));
        run_child(Some("text-area"));
        run_child(Some("card"));
        run_child(Some("unknown"));
        return;
    };

    cx.update(yard_ui::init);

    let mut missing_tabs = Vec::new();
    let mut unexpected_tab_bar = false;
    let (spans, lines, diagnostics) = yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| {
            let ext = yard_shell::Extension::new(cx, "ui_gallery").unwrap();
            ui_gallery::init(cx, &ext);
        });
        let options = gpui::WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(0.), px(0.)),
                size(px(3600.), px(1200.)),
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
        if mode == "all" {
            for &(page, selector) in ALL_PAGES {
                let Some(bounds) = visual.debug_bounds(selector) else {
                    missing_tabs.push(selector);
                    continue;
                };
                if page != "text" {
                    visual.simulate_click(bounds.center(), Default::default());
                    handle
                        .update(&mut visual, |_, window, cx| {
                            window.refresh();
                            let _ = window.draw(cx);
                        })
                        .unwrap();
                }
            }
        } else if let Some(selector) = tab_selector_for(&mode)
            && (visual.debug_bounds(selector).is_some()
                || visual.debug_bounds("TAB-text").is_some())
        {
            unexpected_tab_bar = true;
        }
        support::collect_trace(trace)
    });
    match mode.as_str() {
        "unset" | "" => {
            assert!(
                !spans.iter().any(|span| span.starts_with("gallery-build")),
                "unexpected gallery-build span: {spans:?}"
            );
            assert!(lines.is_empty(), "unexpected lines: {lines:?}");
            assert!(
                diagnostics.is_empty(),
                "unexpected diagnostics: {diagnostics:?}"
            );
        }
        "all" => {
            assert!(
                missing_tabs.is_empty(),
                "missing gallery tabs in UI_GALLERY=all: {missing_tabs:?}"
            );
            let expected_span = format!("gallery-build pages={}", ALL_PAGES.len());
            assert!(
                spans.iter().any(|span| span == &expected_span),
                "expected {expected_span}, got {spans:?}"
            );
            let build_lines: Vec<_> = lines
                .iter()
                .filter(|line| !line.contains(": TRACE "))
                .cloned()
                .collect();
            let expected_build_lines: Vec<_> = ALL_PAGES
                .iter()
                .map(|(page, _)| format!("{expected_span}: DEBUG message=page placed page={page}"))
                .collect();
            assert_eq!(
                build_lines, expected_build_lines,
                "unexpected non-trace lines: {lines:?}"
            );
            for (name, _) in ALL_PAGES {
                let page = format!("page={name}");
                assert!(
                    lines
                        .iter()
                        .any(|line| line.contains(": TRACE") && line.contains(&page)),
                    "expected {page} render trace in {lines:?}"
                );
            }
            assert!(
                diagnostics.is_empty(),
                "unexpected diagnostics: {diagnostics:?}"
            );
        }
        "unknown" => {
            assert!(
                !spans.iter().any(|span| span.starts_with("gallery-build")),
                "unexpected gallery-build span: {spans:?}"
            );
            assert!(lines.is_empty(), "unexpected lines: {lines:?}");
            assert_eq!(
                diagnostics.len(),
                1,
                "expected one warning: {diagnostics:?}"
            );
            assert!(
                diagnostics[0].starts_with("WARN ") && diagnostics[0].contains("unknown"),
                "unexpected diagnostic: {}",
                diagnostics[0]
            );
        }
        page if tab_selector_for(page).is_some() => {
            assert!(
                !unexpected_tab_bar,
                "UI_GALLERY={page} must show the page alone without a tab bar"
            );
            let expected_span = "gallery-build pages=1";
            assert!(
                spans.iter().any(|span| span == expected_span),
                "UI_GALLERY={page}: expected {expected_span}, got {spans:?}"
            );
            let build_lines: Vec<_> = lines
                .iter()
                .filter(|line| !line.contains(": TRACE "))
                .cloned()
                .collect();
            assert_eq!(
                build_lines,
                vec![format!(
                    "{expected_span}: DEBUG message=page placed page={page}"
                )],
                "UI_GALLERY={page}: unexpected non-trace lines: {lines:?}"
            );
            assert!(
                lines
                    .iter()
                    .any(|line| line.contains(": TRACE") && line.contains(&format!("page={page}"))),
                "UI_GALLERY={page}: expected render trace in {lines:?}"
            );
            assert!(
                diagnostics.is_empty(),
                "UI_GALLERY={page}: unexpected diagnostics: {diagnostics:?}"
            );
        }
        other => panic!("unexpected mode {other}"),
    }
}
