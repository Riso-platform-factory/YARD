//! Slice 2 contract tests for the prompt YARD draws (`yard_shell::install_prompt_renderer`).
//!
//! Selectors expected from `yard_shell/src/prompt.rs`:
//! - `yard-prompt`: the raised dialog panel
//! - `yard-prompt-backdrop`: the dim backdrop covering the window (inset from client shadow)
//! - `yard-prompt-answer-<position shown>`: each answer button in displayed order
//! - `yard-prompt-detail`: the selectable plain-text detail

#[path = "support/prompt_default.rs"]
mod support;

use gpui::{
    Bounds, ClipboardItem, Decorations, KeyDownEvent, Keystroke, Pixels, Point, PromptButton,
    PromptLevel, Role, ScrollDelta, ScrollEvent, TestAppContext, Tiling, TouchPhase,
    VisualTestContext, WindowHandle, point, px, size,
};
use std::{cell::RefCell, fs, rc::Rc};
use support::{ask, draw, setup};
use yard_shell::{Extension, Prompt, Shell};

#[cfg(target_os = "macos")]
const COPY_KEY: &str = "cmd-c";
#[cfg(not(target_os = "macos"))]
const COPY_KEY: &str = "ctrl-c";

const PANEL_SELECTOR: &str = "yard-prompt";
const BACKDROP_SELECTOR: &str = "yard-prompt-backdrop";
const DETAIL_SELECTOR: &str = "yard-prompt-detail";
const ANSWER_SELECTORS: [&str; 8] = [
    "yard-prompt-answer-0",
    "yard-prompt-answer-1",
    "yard-prompt-answer-2",
    "yard-prompt-answer-3",
    "yard-prompt-answer-4",
    "yard-prompt-answer-5",
    "yard-prompt-answer-6",
    "yard-prompt-answer-7",
];
const TWELVE_ANSWER_SELECTORS: [&str; 12] = [
    "yard-prompt-answer-0",
    "yard-prompt-answer-1",
    "yard-prompt-answer-2",
    "yard-prompt-answer-3",
    "yard-prompt-answer-4",
    "yard-prompt-answer-5",
    "yard-prompt-answer-6",
    "yard-prompt-answer-7",
    "yard-prompt-answer-8",
    "yard-prompt-answer-9",
    "yard-prompt-answer-10",
    "yard-prompt-answer-11",
];

fn setup_drawn(cx: &mut TestAppContext) -> (Extension, WindowHandle<Shell>) {
    let (ext, window) = setup(cx);
    cx.update(yard_shell::install_prompt_renderer);
    (ext, window)
}

fn draw_visual(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

fn open_prompt(
    ext: &Extension,
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    width: f32,
    height: f32,
    prompt: Prompt,
) -> (Rc<RefCell<Vec<Option<usize>>>>, VisualTestContext) {
    cx.simulate_window_resize(window.into(), size(px(width), px(height)));
    draw(window, cx);
    let answers = ask(ext, window, cx, prompt);
    draw(window, cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, _| {
        assert!(window.has_active_prompt(), "prompt must be active");
    });
    // Two frames let layout and client_inset settle before reading bounds.
    draw_visual(&mut visual);
    draw_visual(&mut visual);
    (answers, visual)
}

fn bounds(visual: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing debug selector `{selector}`"))
}

fn answer_bounds(visual: &mut VisualTestContext, index: usize) -> Bounds<Pixels> {
    bounds(visual, TWELVE_ANSWER_SELECTORS[index])
}

fn a11y_nodes(visual: &mut VisualTestContext) -> Vec<gpui::accesskit::Node> {
    visual.simulate_accessibility_activation();
    draw_visual(visual);
    visual.update(|window, _| {
        window
            .last_a11y_tree_update()
            .expect("accessibility tree update after activation")
            .nodes
            .iter()
            .map(|(_, node)| node.clone())
            .collect()
    })
}

fn heading_bounds(visual: &mut VisualTestContext, title: &str) -> Bounds<Pixels> {
    let scale = visual.update(|window, _| window.scale_factor());
    let nodes = a11y_nodes(visual);
    let node = nodes
        .iter()
        .find(|node| node.role() == Role::Heading && node.label() == Some(title))
        .unwrap_or_else(|| panic!("missing Heading a11y node for `{title}`"));
    let rect = node
        .bounds()
        .unwrap_or_else(|| panic!("Heading a11y node `{title}` has no bounds"));
    Bounds::from_corners(
        point(px(rect.x0 as f32 / scale), px(rect.y0 as f32 / scale)),
        point(px(rect.x1 as f32 / scale), px(rect.y1 as f32 / scale)),
    )
}

fn setup_drawn_with_font_size(
    cx: &mut TestAppContext,
    font_size: u32,
) -> (tempfile::TempDir, Extension, WindowHandle<Shell>) {
    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join("settings.json");
    fs::write(
        &settings,
        format!(r#"{{"theme": {{"ui_font_size": {font_size}}}}}"#),
    )
    .unwrap();
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings);
        yard_ui::init(cx);
        yard_ui::apply_theme_setting(cx);
        yard_shell::bind_default_keys(cx);
        yard_shell::install_prompt_renderer(cx);
    });
    let ext = cx.update(|cx| Extension::new(cx, "font-size-test").unwrap());
    let window = {
        let open = cx.update(|cx| cx.open_window(Default::default(), yard_shell::new_shell));
        let slot = Rc::new(RefCell::new(None));
        let out = slot.clone();
        cx.update(|cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(open.await);
            })
            .detach();
        });
        cx.run_until_parked();
        slot.borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    cx.read(|cx| assert_eq!(yard_ui::ui_font_size(cx), px(font_size as f32)));
    (dir, ext, window)
}

fn dispatch_key(visual: &mut VisualTestContext, key: &'static str, is_held: bool) {
    visual.simulate_event(KeyDownEvent {
        keystroke: Keystroke::parse(key).unwrap(),
        is_held,
        prefer_character_input: false,
    });
    visual.run_until_parked();
}

fn wheel(visual: &mut VisualTestContext, position: Point<Pixels>, delta_y: f32) {
    visual.simulate_event(ScrollEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(0.), px(delta_y))),
        touch_phase: TouchPhase::Moved,
        ..Default::default()
    });
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

fn drag(visual: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    visual.simulate_mouse_down(from, gpui::MouseButton::Left, Default::default());
    visual.simulate_mouse_move(to, Some(gpui::MouseButton::Left), Default::default());
    visual.simulate_mouse_up(to, gpui::MouseButton::Left, Default::default());
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

fn assert_inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>, label: &str) {
    assert!(
        inner.left() >= outer.left()
            && inner.right() <= outer.right()
            && inner.top() >= outer.top()
            && inner.bottom() <= outer.bottom(),
        "{label}: {inner:?} must stay inside {outer:?}"
    );
}

#[gpui::test]
fn long_title_wraps_inside_panel_and_panel_stays_within_margins(cx: &mut TestAppContext) {
    let (ext, window) = setup_drawn(cx);
    let margin = px(16.);
    let window_w = 320.;
    let window_h = 500.;
    let safe = Bounds::new(
        point(margin, margin),
        size(px(window_w) - margin * 2., px(window_h) - margin * 2.),
    );

    let (_, mut short_visual) = open_prompt(
        &ext,
        window,
        cx,
        window_w,
        window_h,
        Prompt::new(PromptLevel::Warning, "Save?", &["OK", "Cancel"]),
    );
    let short_panel = bounds(&mut short_visual, PANEL_SELECTOR);
    short_visual.simulate_keystrokes("escape");
    cx.run_until_parked();

    let long_title = "Save all unsaved changes in every open document across this entire workspace before closing the application window now?";
    let (_, mut visual) = open_prompt(
        &ext,
        window,
        cx,
        window_w,
        window_h,
        Prompt::new(PromptLevel::Warning, long_title, &["OK", "Cancel"]),
    );
    let panel = bounds(&mut visual, PANEL_SELECTOR);
    assert_inside(panel, safe, "long-title panel within 16px margins");
    assert!(
        panel.size.height > short_panel.size.height,
        "long title panel ({:?}) must wrap taller than short title panel ({:?})",
        panel.size.height,
        short_panel.size.height
    );
    for (idx, sel) in ANSWER_SELECTORS.iter().take(2).enumerate() {
        let answer = bounds(&mut visual, sel);
        assert_inside(answer, panel, &format!("answer {idx} inside panel"));
    }
}

#[gpui::test]
fn long_detail_in_low_window_keeps_answers_visible_clickable_and_scrolls(cx: &mut TestAppContext) {
    let (ext, window) = setup_drawn(cx);
    let window_w = 600.;
    let window_h = 320.;
    let safe = Bounds::new(
        point(px(16.), px(16.)),
        size(px(window_w - 32.), px(window_h - 32.)),
    );
    let detail = (1..=200)
        .map(|i| format!("Line {i:03} of the scrollable prompt detail"))
        .collect::<Vec<_>>()
        .join("\n");

    let (answers, mut visual) = open_prompt(
        &ext,
        window,
        cx,
        window_w,
        window_h,
        Prompt::new(
            PromptLevel::Warning,
            "Long detail",
            &["Save", "Discard", "Cancel"],
        )
        .detail(detail),
    );

    let panel = bounds(&mut visual, PANEL_SELECTOR);
    assert_inside(panel, safe, "200-line panel within 16px margins");
    let answers_before: Vec<_> = ANSWER_SELECTORS
        .iter()
        .take(3)
        .map(|sel| bounds(&mut visual, sel))
        .collect();
    for (idx, &answer) in answers_before.iter().enumerate() {
        assert_inside(answer, panel, &format!("answer {idx} visible inside panel"));
        assert_inside(answer, safe, &format!("answer {idx} visible inside window"));
    }

    // Drag across the bottom visible line of the scrollable body before wheeling.
    let drag_y = answers_before[0].top() - px(22.);
    let drag_left = panel.left() + px(18.);
    let drag_right = panel.right() - px(18.);
    visual.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into())));
    drag(
        &mut visual,
        point(drag_left, drag_y),
        point(drag_right, drag_y),
    );
    visual.simulate_keystrokes(COPY_KEY);
    let before_wheel_copy = visual
        .update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
        .unwrap_or_default();
    assert!(
        !before_wheel_copy.contains("Line 200"),
        "Line 200 should not be visible at the top of a 200-line detail in a 320px window, got {before_wheel_copy:?}"
    );

    // Wheel down over the detail text so the last line moves into view.
    let wheel_pos = point(
        panel.center().x,
        (panel.top() + answers_before[0].top()) / 2.,
    );
    for _ in 0..30 {
        wheel(&mut visual, wheel_pos, -400.);
    }
    let answers_after: Vec<_> = ANSWER_SELECTORS
        .iter()
        .take(3)
        .map(|sel| bounds(&mut visual, sel))
        .collect();
    assert_eq!(
        answers_after, answers_before,
        "answers must not move when scrolling the detail text"
    );

    visual.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into())));
    drag(
        &mut visual,
        point(drag_left, drag_y),
        point(drag_right, drag_y),
    );
    visual.simulate_keystrokes(COPY_KEY);
    let after_wheel_copy = visual
        .update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
        .unwrap_or_default();
    assert!(
        after_wheel_copy.contains("Line 200"),
        "wheeling down over the detail must bring Line 200 into view, got {after_wheel_copy:?}"
    );

    // Every answer remains clickable; click Discard (index 1).
    visual.simulate_click(answers_after[1].center(), Default::default());
    cx.run_until_parked();
    assert_eq!(*answers.borrow(), vec![Some(1)]);
}

#[gpui::test]
fn many_answers_wrap_to_more_rows_and_stay_visible(cx: &mut TestAppContext) {
    let (ext, window) = setup_drawn(cx);
    let window_w = 500.;
    let window_h = 400.;
    let safe = Bounds::new(
        point(px(16.), px(16.)),
        size(px(window_w - 32.), px(window_h - 32.)),
    );
    let labels = [
        "Answer One",
        "Answer Two",
        "Answer Three",
        "Answer Four",
        "Answer Five",
        "Answer Six",
        "Answer Seven",
        "Answer Eight",
    ];
    let (answers, mut visual) = open_prompt(
        &ext,
        window,
        cx,
        window_w,
        window_h,
        Prompt::new(PromptLevel::Info, "Pick one", &labels),
    );

    let panel = bounds(&mut visual, PANEL_SELECTOR);
    assert_inside(panel, safe, "many-answers panel within 16px margins");
    let answer_bounds: Vec<_> = ANSWER_SELECTORS
        .iter()
        .map(|sel| bounds(&mut visual, sel))
        .collect();
    for (idx, &rect) in answer_bounds.iter().enumerate() {
        assert_inside(rect, panel, &format!("answer {idx} inside panel"));
        assert_inside(rect, safe, &format!("answer {idx} inside window"));
    }
    let min_top = answer_bounds.iter().map(|b| b.top()).min().unwrap();
    let max_top = answer_bounds.iter().map(|b| b.top()).max().unwrap();
    assert!(
        max_top > min_top,
        "8 answers must wrap onto more than one row: {answer_bounds:?}"
    );

    visual.simulate_click(answer_bounds[7].center(), Default::default());
    cx.run_until_parked();
    assert_eq!(*answers.borrow(), vec![Some(7)]);
}

#[gpui::test]
fn short_prompt_keeps_its_content_height(cx: &mut TestAppContext) {
    let (ext, window) = setup_drawn(cx);
    let (_, mut no_detail_visual) = open_prompt(
        &ext,
        window,
        cx,
        800.,
        600.,
        Prompt::new(PromptLevel::Info, "Short?", &["OK", "Cancel"]),
    );
    let no_detail_panel = bounds(&mut no_detail_visual, PANEL_SELECTOR);
    no_detail_visual.simulate_keystrokes("escape");
    cx.run_until_parked();

    let (_, mut visual) = open_prompt(
        &ext,
        window,
        cx,
        800.,
        600.,
        Prompt::new(PromptLevel::Info, "Short?", &["OK", "Cancel"]).detail("One line."),
    );
    let panel = bounds(&mut visual, PANEL_SELECTOR);
    let answer = bounds(&mut visual, ANSWER_SELECTORS[0]);

    assert_eq!(panel.size.width, px(480.), "panel keeps 30 rem width");
    assert!(
        panel.size.height > no_detail_panel.size.height,
        "adding a detail line must grow the short prompt panel"
    );
    assert!(
        panel.size.height < px(200.),
        "short prompt must stay content-sized, got {:?}",
        panel.size.height
    );
    let bottom_pad = panel.bottom() - answer.bottom();
    assert!(
        bottom_pad >= px(15.) && bottom_pad <= px(20.),
        "panel bottom must hug answers with 16px padding, got {bottom_pad:?}"
    );
}

#[gpui::test]
fn client_decorations_backdrop_insets_match_tiling_and_server_decorations(cx: &mut TestAppContext) {
    let (ext, window) = setup_drawn(cx);
    let w = px(800.);
    let h = px(600.);
    let cases = [
        ("server", Decorations::Server, [false, false, false, false]),
        (
            "client-floating",
            Decorations::Client {
                tiling: Tiling::default(),
            },
            [true, true, true, true],
        ),
        (
            "client-top-left-tiled",
            Decorations::Client {
                tiling: Tiling {
                    top: true,
                    left: true,
                    bottom: false,
                    right: false,
                },
            },
            [false, true, false, true],
        ),
        (
            "client-bottom-right-tiled",
            Decorations::Client {
                tiling: Tiling {
                    top: false,
                    left: false,
                    bottom: true,
                    right: true,
                },
            },
            [true, false, true, false],
        ),
        (
            "client-all-tiled",
            Decorations::Client {
                tiling: Tiling {
                    top: true,
                    left: true,
                    bottom: true,
                    right: true,
                },
            },
            [false, false, false, false],
        ),
    ];

    for (name, decorations, [left, right, top, bottom]) in cases {
        cx.simulate_window_decorations_change(window.into(), decorations);
        let (_, mut visual) = open_prompt(
            &ext,
            window,
            cx,
            800.,
            600.,
            Prompt::new(PromptLevel::Info, "Decorations", &["OK"]),
        );
        let inset = visual.update(|window, _| window.client_inset().unwrap_or(px(0.)));
        if matches!(decorations, Decorations::Client { .. }) {
            assert!(
                inset > px(0.),
                "{name}: client decorations must set a positive client_inset"
            );
        }
        let expected = Bounds::from_corners(
            point(
                if left { inset } else { px(0.) },
                if top { inset } else { px(0.) },
            ),
            point(
                if right { w - inset } else { w },
                if bottom { h - inset } else { h },
            ),
        );
        let actual = bounds(&mut visual, BACKDROP_SELECTOR);
        assert_eq!(actual, expected, "{name}: backdrop bounds mismatch");
        visual.simulate_keystrokes("escape");
        cx.run_until_parked();
    }
}

#[gpui::test]
fn arrow_home_end_tab_and_modifiers_move_focus_and_return_caller_index(cx: &mut TestAppContext) {
    let (ext, window) = setup_drawn(cx);
    // With default_answer(2), shown order is [Gamma(2), Alpha(0), Beta(1), Delta(3)].
    let cases: &[(&[&str], usize)] = &[
        (&[], 2),
        (&["right"], 0),
        (&["down"], 0),
        (&["right", "right"], 1),
        (&["right", "down", "right"], 3),
        (&["right", "right", "right", "right"], 2),
        (&["left"], 3),
        (&["up"], 3),
        (&["left", "left"], 1),
        (&["up", "left", "up"], 0),
        (&["end"], 3),
        (&["end", "home"], 2),
        (&["tab"], 0),
        (&["tab", "tab", "tab", "tab"], 2),
        (&["shift-tab"], 3),
        (&["shift-right"], 2),
        (&["ctrl-right"], 2),
        (&["alt-right"], 2),
        (&["right", "shift-right"], 0),
        (&["right", "ctrl-left"], 0),
        (&["right", "alt-down"], 0),
        (&["right", "shift-home"], 0),
        (&["right", "ctrl-end"], 0),
    ];

    for (keys, expected_index) in cases {
        let (answers, mut visual) = open_prompt(
            &ext,
            window,
            cx,
            800.,
            600.,
            Prompt::new(
                PromptLevel::Warning,
                "Navigate",
                &["Alpha", "Beta", "Gamma", "Delta"],
            )
            .default_answer(2),
        );
        for key in *keys {
            visual.simulate_keystrokes(key);
        }
        visual.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(
            *answers.borrow(),
            vec![Some(*expected_index)],
            "keys {keys:?} should land on caller index {expected_index}"
        );
    }
}

#[gpui::test]
fn detail_drag_select_and_copy_preserves_literal_markdown(cx: &mut TestAppContext) {
    let (ext, window) = setup_drawn(cx);
    let raw = "Keep *bold* _italic_ [a](b) here";
    let (_, mut visual) = open_prompt(
        &ext,
        window,
        cx,
        800.,
        600.,
        Prompt::new(PromptLevel::Info, "File", &["OK"]).detail(raw),
    );
    let detail = bounds(&mut visual, DETAIL_SELECTOR);

    visual.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into())));
    drag(
        &mut visual,
        point(detail.left() + px(1.), detail.center().y),
        point(detail.right() - px(1.), detail.center().y),
    );
    visual.simulate_keystrokes(COPY_KEY);
    let copied = visual
        .update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
        .expect("Copy must write clipboard text");
    assert_eq!(
        copied, raw,
        "detail must show and copy Markdown signs literally"
    );

    visual.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into())));
    drag(
        &mut visual,
        point(detail.left() + px(1.), detail.center().y),
        point(detail.left() + px(80.), detail.center().y),
    );
    visual.simulate_keystrokes(COPY_KEY);
    let partial = visual
        .update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
        .expect("Copy of partial drag must write clipboard text");
    assert!(
        !partial.is_empty() && partial.len() < raw.len() && raw.starts_with(&partial),
        "partial drag must copy a strict non-empty prefix of {raw:?}, got {partial:?}"
    );
}

#[gpui::test]
fn detail_focus_keeps_home_end_for_text_tab_to_first_return_default_escape_cancels(
    cx: &mut TestAppContext,
) {
    let (ext, window) = setup_drawn(cx);
    // default_answer(1) -> shown order: Default(1), First(0), Cancel(2).
    let cases: &[(&[&str], Option<usize>)] = &[
        (&["end", "home", "enter"], Some(1)),
        (&["home", "end", "enter"], Some(1)),
        (&["right", "down", "left", "up", "enter"], Some(1)),
        (&["tab", "enter"], Some(1)),
        (&["tab", "tab", "enter"], Some(0)),
        (&["escape"], Some(2)),
    ];

    for (keys, expected) in cases {
        let (answers, mut visual) = open_prompt(
            &ext,
            window,
            cx,
            800.,
            600.,
            Prompt::with_buttons(
                PromptLevel::Warning,
                "Focus rules",
                vec![
                    PromptButton::new("First"),
                    PromptButton::ok("Default"),
                    PromptButton::cancel("Cancel"),
                ],
            )
            .detail("Keep *bold* _italic_ [a](b) here")
            .default_answer(1),
        );
        let detail = bounds(&mut visual, DETAIL_SELECTOR);
        visual.simulate_click(detail.center(), Default::default());
        for key in *keys {
            visual.simulate_keystrokes(key);
        }
        cx.run_until_parked();
        assert_eq!(
            *answers.borrow(),
            vec![*expected],
            "with detail focused, keys {keys:?} should yield {expected:?}"
        );
    }
}

#[gpui::test]
fn twelve_answers_in_small_window_scroll_separately_and_keep_message_visible(
    cx: &mut TestAppContext,
) {
    let (ext, window) = setup_drawn(cx);
    let window_w = 320.;
    let window_h = 220.;
    let safe = Bounds::new(
        point(px(16.), px(16.)),
        size(px(window_w - 32.), px(window_h - 32.)),
    );
    let title = "Choose one of these answers";
    let labels: Vec<String> = (1..=12).map(|i| format!("Answer {i:02}")).collect();
    let label_refs: Vec<&str> = labels.iter().map(String::as_str).collect();

    let (answers, mut visual) = open_prompt(
        &ext,
        window,
        cx,
        window_w,
        window_h,
        Prompt::new(PromptLevel::Info, title, &label_refs),
    );

    let panel = bounds(&mut visual, PANEL_SELECTOR);
    assert_inside(panel, safe, "12-answer panel within 16px margins");

    let heading = heading_bounds(&mut visual, title);
    let first = answer_bounds(&mut visual, 0);
    let last = answer_bounds(&mut visual, 11);
    assert!(
        heading.top() >= panel.top() && heading.bottom() > heading.top(),
        "part of the message must stay visible inside panel {panel:?}, got heading {heading:?}"
    );
    assert!(
        heading.top() < first.top(),
        "message ({heading:?}) must sit above the answers area (first answer {first:?})"
    );
    let answers_span = last.bottom() - first.top();
    assert!(
        answers_span > panel.size.height / 2.,
        "12 answers ({answers_span:?}) should need more than half the panel ({:?})",
        panel.size.height / 2.
    );
    assert_inside(first, panel, "initial focused answer 0 inside panel");
    assert!(
        last.bottom() > panel.bottom(),
        "12 answers must scroll in their own area rather than overflowing panel {panel:?}, last {last:?}"
    );

    // Navigate with End, Home, Tab, arrows and verify the focused answer scrolls fully into panel.
    let moves: &[(&str, usize)] = &[
        ("end", 11),
        ("home", 0),
        ("tab", 1),
        ("right", 2),
        ("down", 3),
        ("left", 2),
        ("up", 1),
        ("end", 11),
    ];
    for (key, expected_index) in moves {
        visual.simulate_keystrokes(key);
        draw_visual(&mut visual);
        let focused = answer_bounds(&mut visual, *expected_index);
        assert_inside(
            focused,
            panel,
            &format!("after `{key}`, focused answer {expected_index} must be fully inside panel"),
        );
        let heading_now = heading_bounds(&mut visual, title);
        assert!(
            heading_now.bottom() > panel.top() && heading_now.top() < panel.bottom(),
            "after `{key}`, part of the message must stay visible in panel {panel:?}, got {heading_now:?}"
        );
    }

    visual.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(*answers.borrow(), vec![Some(11)]);
}

#[gpui::test]
fn three_answers_at_large_ui_font_keep_message_visible_and_scroll_focused_answer(
    cx: &mut TestAppContext,
) {
    let (_dir, ext, window) = setup_drawn_with_font_size(cx, 24);
    let window_w = 480.;
    let window_h = 320.;
    let safe = Bounds::new(
        point(px(16.), px(16.)),
        size(px(window_w - 32.), px(window_h - 32.)),
    );
    let title = "Save all changes before closing?";
    let labels = ["Save Changes", "Discard Changes", "Keep Editing"];

    let (answers, mut visual) = open_prompt(
        &ext,
        window,
        cx,
        window_w,
        window_h,
        Prompt::new(PromptLevel::Warning, title, &labels),
    );

    let panel = bounds(&mut visual, PANEL_SELECTOR);
    assert_inside(panel, safe, "24px font panel within 16px margins");

    let heading = heading_bounds(&mut visual, title);
    let first = answer_bounds(&mut visual, 0);
    assert!(
        heading.bottom() > panel.top() && heading.top() < first.top(),
        "message ({heading:?}) must remain partially visible above answers (first {first:?}) in panel {panel:?}"
    );
    assert_inside(first, panel, "initial focused answer 0 inside panel");

    for (key, expected_index) in [("end", 2), ("home", 0), ("tab", 1), ("down", 2), ("up", 1)] {
        visual.simulate_keystrokes(key);
        draw_visual(&mut visual);
        let focused = answer_bounds(&mut visual, expected_index);
        assert_inside(
            focused,
            panel,
            &format!(
                "at 24px font after `{key}`, focused answer {expected_index} must be inside panel"
            ),
        );
        let heading_now = heading_bounds(&mut visual, title);
        assert!(
            heading_now.bottom() > panel.top() && heading_now.top() < panel.bottom(),
            "at 24px font after `{key}`, part of the message must stay visible in {panel:?}, got {heading_now:?}"
        );
    }

    visual.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(*answers.borrow(), vec![Some(1)]);
}

#[gpui::test]
fn modified_enter_space_and_escape_do_not_answer_or_dismiss(cx: &mut TestAppContext) {
    let (ext, window) = setup_drawn(cx);
    let modifiers = ["ctrl", "cmd", "alt", "shift"];
    let keys = ["enter", "space", "escape"];

    for focus_mode in ["answer", "detail", "neither"] {
        let (answers, mut visual) = open_prompt(
            &ext,
            window,
            cx,
            800.,
            600.,
            Prompt::with_buttons(
                PromptLevel::Warning,
                "Confirm action",
                vec![PromptButton::ok("Save"), PromptButton::cancel("Cancel")],
            )
            .detail("Unsaved changes"),
        );
        match focus_mode {
            "answer" => {}
            "detail" => {
                let detail = bounds(&mut visual, DETAIL_SELECTOR);
                visual.simulate_click(detail.center(), Default::default());
            }
            "neither" => {
                visual.update(|window, cx| {
                    let outside = cx.focus_handle();
                    window.focus(&outside, cx);
                });
                draw_visual(&mut visual);
            }
            _ => unreachable!(),
        }

        for modifier in modifiers {
            for key in keys {
                let chord = format!("{modifier}-{key}");
                visual.simulate_keystrokes(&chord);
                cx.run_until_parked();
                assert!(
                    visual.update(|window, _| window.has_active_prompt()),
                    "`{chord}` with focus on {focus_mode} must leave prompt open"
                );
                assert!(
                    answers.borrow().is_empty(),
                    "`{chord}` with focus on {focus_mode} must not answer or dismiss"
                );
            }
        }
        visual.simulate_keystrokes("ctrl-shift-escape");
        cx.run_until_parked();
        assert!(
            visual.update(|window, _| window.has_active_prompt()),
            "`ctrl-shift-escape` with focus on {focus_mode} must leave prompt open"
        );
        assert!(answers.borrow().is_empty());

        // Plain shift-tab still moves focus to the last answer, and plain escape cancels.
        visual.simulate_keystrokes("shift-tab");
        visual.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert_eq!(
            *answers.borrow(),
            vec![Some(1)],
            "plain escape with focus on {focus_mode} must still cancel"
        );
    }
}

#[gpui::test]
fn held_enter_space_and_escape_do_not_answer_or_dismiss(cx: &mut TestAppContext) {
    let (ext, window) = setup_drawn(cx);
    for (key, expected) in [("enter", 0), ("space", 0), ("escape", 1)] {
        let (answers, mut visual) = open_prompt(
            &ext,
            window,
            cx,
            800.,
            600.,
            Prompt::with_buttons(
                PromptLevel::Warning,
                "Close document?",
                vec![PromptButton::ok("Save"), PromptButton::cancel("Cancel")],
            ),
        );

        dispatch_key(&mut visual, key, true);
        assert!(
            visual.update(|window, _| window.has_active_prompt()),
            "held `{key}` must leave the prompt open"
        );
        assert!(
            answers.borrow().is_empty(),
            "held `{key}` must not answer or dismiss"
        );

        dispatch_key(&mut visual, key, false);
        assert_eq!(
            *answers.borrow(),
            vec![Some(expected)],
            "fresh non-held `{key}` must still work"
        );
    }
}

#[gpui::test]
fn detail_document_node_is_named_by_prompt_message(cx: &mut TestAppContext) {
    let (ext, window) = setup_drawn(cx);
    let title = "Unsaved changes";
    let (_, mut visual) = open_prompt(
        &ext,
        window,
        cx,
        800.,
        600.,
        Prompt::new(PromptLevel::Warning, title, &["Save", "Cancel"]).detail("notes.md has edits"),
    );

    let nodes = a11y_nodes(&mut visual);
    assert!(
        nodes
            .iter()
            .any(|node| node.role() == Role::Dialog && node.label() == Some(title)),
        "dialog must be named by the prompt message"
    );
    assert!(
        nodes
            .iter()
            .any(|node| node.role() == Role::Document && node.label() == Some(title)),
        "detail document node must be named by the prompt message `{title}`"
    );
}

#[gpui::test]
fn empty_detail_draws_no_detail_and_matches_no_detail_height(cx: &mut TestAppContext) {
    let (ext, window) = setup_drawn(cx);
    let (_, mut no_detail_visual) = open_prompt(
        &ext,
        window,
        cx,
        800.,
        600.,
        Prompt::new(PromptLevel::Info, "Short?", &["OK", "Cancel"]),
    );
    let no_detail_panel = bounds(&mut no_detail_visual, PANEL_SELECTOR);
    no_detail_visual.simulate_keystrokes("escape");
    cx.run_until_parked();

    let (_, mut empty_detail_visual) = open_prompt(
        &ext,
        window,
        cx,
        800.,
        600.,
        Prompt::new(PromptLevel::Info, "Short?", &["OK", "Cancel"]).detail(""),
    );
    let empty_detail_panel = bounds(&mut empty_detail_visual, PANEL_SELECTOR);
    assert!(
        empty_detail_visual.debug_bounds(DETAIL_SELECTOR).is_none(),
        "empty detail must not render yard-prompt-detail"
    );
    assert_eq!(
        empty_detail_panel.size.height, no_detail_panel.size.height,
        "empty detail must have the same panel height as no detail"
    );
}

#[gpui::test]
fn long_unbroken_answer_stays_inside_panel_and_keeps_full_a11y_name(cx: &mut TestAppContext) {
    let (ext, window) = setup_drawn(cx);
    let window_w = 320.;
    let window_h = 400.;
    let safe = Bounds::new(
        point(px(16.), px(16.)),
        size(px(window_w - 32.), px(window_h - 32.)),
    );
    let long_label = "A".repeat(120);

    let (_, mut visual) = open_prompt(
        &ext,
        window,
        cx,
        window_w,
        window_h,
        Prompt::new(PromptLevel::Info, "Long answer", &[long_label.as_str()]),
    );

    let panel = bounds(&mut visual, PANEL_SELECTOR);
    let answer = answer_bounds(&mut visual, 0);
    assert_inside(panel, safe, "panel within 16px margins");
    assert_inside(answer, panel, "long unbroken answer inside panel");

    let nodes = a11y_nodes(&mut visual);
    assert!(
        nodes
            .iter()
            .any(|node| node.role() == Role::Button && node.label() == Some(long_label.as_str())),
        "truncated long answer must retain its full accessible name"
    );
}
