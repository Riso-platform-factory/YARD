#[allow(dead_code)]
#[path = "../../../crates/yard_ui/tests/support/a11y.rs"]
mod a11y;
use gpui::{
    Action, AppContext, InteractiveElement, IntoElement, Styled, TestAppContext, VisualTestContext,
};
use std::{cell::RefCell, rc::Rc};
use yard_shell::Extension;

/// The palette's key, per the contract: `cmd-shift-p` on macOS and
/// `ctrl-shift-p` elsewhere.
#[cfg(target_os = "macos")]
const TOGGLE_KEY: &str = "cmd-shift-p";
#[cfg(not(target_os = "macos"))]
const TOGGLE_KEY: &str = "ctrl-shift-p";

// The test card's own actions. The query `qe` matches all four, and the
// contract's ranking decides their order alone: `quest` and `quiet` match at
// the start of a word (`quest` with one gap, `quiet` with two), while
// `banquet` and `bequest` match inside a word with one gap each and so tie,
// ordered by name.
gpui::actions!(palette_test, [Banquet, Bequest, Quest, Quiet]);

/// The `(action, node)` pairs the card handlers record: `node` is what
/// `focused_node` reports while the handler runs.
type Runs = Rc<RefCell<Vec<(&'static str, Option<String>)>>>;

fn record(runs: &Runs, action: &'static str, window: &gpui::Window, cx: &gpui::App) {
    let node = yard_shell::focused_node(window, cx).map(|node| node.to_string());
    runs.borrow_mut().push((action, node));
}

struct Card {
    node: String,
    runs: Runs,
}

impl gpui::Render for Card {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl IntoElement {
        let mut card = gpui::div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full();
        // The element handling the card's actions tracks the node's own
        // handle: they are available only while this card has the focus.
        if let Some(handle) = yard_shell::focus_handle(window, cx, &self.node) {
            card = card
                .track_focus(&handle)
                .key_context("palette_test")
                .on_action({
                    let runs = self.runs.clone();
                    move |_: &Banquet, window, cx| record(&runs, "banquet", window, cx)
                })
                .on_action({
                    let runs = self.runs.clone();
                    move |_: &Bequest, window, cx| record(&runs, "bequest", window, cx)
                })
                .on_action({
                    let runs = self.runs.clone();
                    move |_: &Quest, window, cx| record(&runs, "quest", window, cx)
                })
                .on_action({
                    let runs = self.runs.clone();
                    move |_: &Quiet, window, cx| record(&runs, "quiet", window, cx)
                });
        }
        card
    }
}

fn draw(window: gpui::WindowHandle<yard_shell::Shell>, cx: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}

/// The node the dev shell says has the focus, if any.
fn focused(visual: &mut VisualTestContext) -> Option<String> {
    visual.update(|window, cx| yard_shell::focused_node(window, cx).map(|node| node.to_string()))
}

/// Whether the dev shell's layer shows a modal.
fn has_modal(visual: &mut VisualTestContext) -> bool {
    visual.update(|window, cx| yard_shell::has_modal(window, cx))
}

/// Clicks the center of the element with `selector`.
fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} has bounds"));
    visual.simulate_click(bounds.center(), gpui::Modifiers::default());
}

/// The `&'static` selector of palette row `index`; `debug_bounds` wants
/// `&'static str`, so the string is leaked.
fn row(index: usize) -> &'static str {
    Box::leak(format!("PICKER-ROW-{index}").into_boxed_str())
}

/// The number of palette rows drawn in the last frame.
fn rows(visual: &mut VisualTestContext) -> usize {
    let mut index = 0;
    while visual.debug_bounds(row(index)).is_some() {
        index += 1;
    }
    index
}

/// Available commands, excluding the palette toggle and internal markers.
fn available_commands(visual: &mut VisualTestContext) -> Vec<String> {
    visual.update(|window, cx| {
        let mut names: Vec<String> = window
            .available_actions(cx)
            .iter()
            .map(|action| action.name().to_string())
            .collect();
        names.retain(|name| {
            let name = name.as_str();
            name != command_palette::Toggle::name_for_type()
                && !name.ends_with("::NoAction")
                && !name.ends_with("::Unbind")
        });
        names.sort();
        names.dedup();
        names
    })
}

/// Find the target in the palette's actual displayed order, including translations.
fn click_command(
    window: gpui::WindowHandle<yard_shell::Shell>,
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    label: &str,
) {
    visual.simulate_accessibility_activation();
    draw(window, cx);
    assert!(visual.update(|window, cx| yard_shell::has_modal(window, cx)));
    let tree = visual.update(|window, _| a11y::last_tree(window));
    let matches: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == gpui::Role::ListBoxOption && node.label() == Some(label))
        .collect();
    assert_eq!(matches.len(), 1, "one displayed command named {label:?}");
    let index = matches[0]
        .1
        .position_in_set()
        .expect("row position in the displayed list");
    // A command may be outside the virtualized viewport until scrolled into view.
    for _ in 0..=index {
        if visual.debug_bounds(row(index)).is_some() {
            break;
        }
        visual.simulate_keystrokes("down");
        draw(window, cx);
    }
    click(visual, row(index));
}

/// The runs recorded so far.
fn recorded(runs: &Runs) -> Vec<(&'static str, Option<String>)> {
    runs.borrow().clone()
}

/// Opens a window over a row of cards `a` and `b`, after running the
/// palette's `init` on its own extension, as the startup runs every
/// extension's.
fn open_cards_app(cx: &mut TestAppContext, runs: Runs) -> gpui::WindowHandle<yard_shell::Shell> {
    cx.update(yard_ui::init);
    cx.update(|cx| {
        // The startup binds the default keys in `app-init`, before extensions run.
        yard_shell::bind_default_keys(cx);
        yard_ui::bind_text_input_keys(cx);
        let palette = Extension::new(cx, "command_palette").unwrap();
        command_palette::init(cx, &palette);
        let test = Extension::new(cx, "palette_test").unwrap();
        test.register(cx, "palette_test.card", &[], move |node, _, _, cx| {
            cx.new(|_| Card {
                node: node.to_string(),
                runs: runs.clone(),
            })
            .into()
        });
        test.place_root(cx, "root", "yard.row");
        for node in ["a", "b"] {
            test.place(cx, node, "palette_test.card", "root", "children");
        }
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
    cx.simulate_window_resize(window.into(), gpui::size(gpui::px(800.), gpui::px(600.)));
    draw(window, cx);
    window
}

/// Opens the palette, types `qe`, presses `keys` (a keystroke sequence, ""
/// for none), then `enter`, and checks the one command that ran and where.
fn enter_runs(
    window: gpui::WindowHandle<yard_shell::Shell>,
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    runs: &Runs,
    keys: &str,
    action: &'static str,
) {
    visual.simulate_keystrokes(TOGGLE_KEY);
    draw(window, cx);
    visual.simulate_input("qe");
    draw(window, cx);
    if !keys.is_empty() {
        visual.simulate_keystrokes(keys);
    }
    visual.simulate_keystrokes("enter");
    draw(window, cx);
    let runs_of_a = recorded(runs);
    let last = runs_of_a.last().expect("`enter` ran a command");
    assert_eq!(last.0, action, "`enter` ran `{action}`");
    assert_eq!(
        last.1.as_deref(),
        Some("a"),
        "`{action}` ran with card `a` focused"
    );
    assert!(!has_modal(visual), "`enter` closed the palette");
    assert_eq!(
        focused(visual).as_deref(),
        Some("a"),
        "the focus is back on the card"
    );
}

#[gpui::test]
fn the_key_opens_the_palette_on_the_input_and_again_closes_it(cx: &mut TestAppContext) {
    let window = open_cards_app(cx, Runs::default());
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    click(&mut visual, "CARD-a");
    draw(window, cx);
    assert_eq!(focused(&mut visual).as_deref(), Some("a"));
    visual.simulate_keystrokes(TOGGLE_KEY);
    draw(window, cx);
    assert!(
        has_modal(&mut visual),
        "the palette is a modal of the window's modal layer"
    );
    assert_eq!(
        focused(&mut visual),
        None,
        "the palette holds the focus: no node is focused"
    );
    // The palette's input has the focus: typing reaches it and narrows the list.
    visual.simulate_input("qe");
    draw(window, cx);
    assert_eq!(
        rows(&mut visual),
        4,
        "typing into the palette's input narrowed the list to the four matches"
    );
    visual.simulate_keystrokes(TOGGLE_KEY);
    draw(window, cx);
    assert!(
        !has_modal(&mut visual),
        "the same key again closed the palette"
    );
    assert_eq!(
        focused(&mut visual).as_deref(),
        Some("a"),
        "the focus is back on the card"
    );
}

#[gpui::test]
fn the_list_holds_the_cards_and_the_shells_actions_by_readable_name(cx: &mut TestAppContext) {
    let runs = Runs::default();
    let window = open_cards_app(cx, runs.clone());
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    click(&mut visual, "CARD-a");
    draw(window, cx);
    let expected = available_commands(&mut visual);
    for name in [
        "palette_test::Banquet",
        "palette_test::Bequest",
        "palette_test::Quest",
        "palette_test::Quiet",
        "yard::FocusDown",
        "yard::FocusLeft",
        "yard::FocusRight",
        "yard::FocusUp",
        "yard::Hide",
        "yard::SelectNextTab",
        "yard::SelectPreviousTab",
        "yard::ToggleZoom",
    ] {
        assert!(
            expected.iter().any(|candidate| candidate == name),
            "{name} is available where the focus is"
        );
    }
    visual.simulate_keystrokes(TOGGLE_KEY);
    draw(window, cx);
    click_command(
        window,
        cx,
        &mut visual,
        &command_palette::humanize_action_name("palette_test::Banquet"),
    );
    draw(window, cx);
    assert_eq!(
        recorded(&runs),
        [("banquet", Some(String::from("a")))],
        "the first row by name ran `palette_test::Banquet` on the focused card"
    );
    // The shell's own actions are listed at their place in the name order:
    // `yard: focus right` moves the focus from `a` to `b`.
    visual.simulate_keystrokes(TOGGLE_KEY);
    draw(window, cx);
    let label = cx.read(|cx| yard_i18n::t(cx, "command_palette.action.focus_right"));
    click_command(window, cx, &mut visual, &label);
    draw(window, cx);
    assert_eq!(
        focused(&mut visual).as_deref(),
        Some("b"),
        "the listed `yard: focus right` ran where the focus was"
    );
    click(&mut visual, "CARD-a");
    draw(window, cx);
    // Search for the palette's own action by its full readable name.
    visual.simulate_keystrokes(TOGGLE_KEY);
    draw(window, cx);
    visual.simulate_input("command palette: toggle");
    draw(window, cx);
    assert!(has_modal(&mut visual));
    assert_eq!(
        rows(&mut visual),
        0,
        "`command_palette::Toggle` is excluded from the palette"
    );
    visual.simulate_keystrokes(TOGGLE_KEY);
    draw(window, cx);
    visual.simulate_keystrokes(TOGGLE_KEY);
    draw(window, cx);
    visual.simulate_input("yard: toggle zoom");
    draw(window, cx);
    visual.simulate_keystrokes("enter");
    draw(window, cx);
    assert!(!has_modal(&mut visual));
    assert_eq!(
        visual
            .update(|window, cx| yard_shell::zoomed(window, cx))
            .as_deref(),
        Some("a"),
        "the `yard: toggle zoom` match ran `yard::ToggleZoom` on `a`"
    );
}

#[gpui::test]
fn typing_narrows_the_list_and_an_empty_match_shows_no_matches(cx: &mut TestAppContext) {
    let runs = Runs::default();
    let window = open_cards_app(cx, runs.clone());
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    click(&mut visual, "CARD-a");
    draw(window, cx);
    visual.simulate_keystrokes(TOGGLE_KEY);
    draw(window, cx);
    visual.simulate_input("qe");
    draw(window, cx);
    assert_eq!(
        rows(&mut visual),
        4,
        "`qe` matches the four commands whose names hold it as a subsequence"
    );
    visual.simulate_input("q");
    draw(window, cx);
    assert_eq!(
        rows(&mut visual),
        0,
        "`qeq` matches nothing: the palette shows `No matches`"
    );
    assert!(
        has_modal(&mut visual),
        "the palette stays open, showing `No matches`"
    );
    visual.simulate_keystrokes("enter");
    draw(window, cx);
    assert!(recorded(&runs).is_empty(), "nothing is selected to run");
    assert!(
        has_modal(&mut visual),
        "enter on an empty match ran nothing: the palette stays open"
    );
    visual.simulate_keystrokes("backspace");
    draw(window, cx);
    assert_eq!(
        rows(&mut visual),
        4,
        "back to `qe`: the four matches return"
    );
    visual.simulate_keystrokes("escape");
    draw(window, cx);
    assert!(!has_modal(&mut visual));
    assert_eq!(focused(&mut visual).as_deref(), Some("a"));
    assert!(recorded(&runs).is_empty(), "escape ran nothing");
}

#[gpui::test]
fn down_and_up_move_the_selection_wrapping_and_enter_runs_it(cx: &mut TestAppContext) {
    let runs = Runs::default();
    let window = open_cards_app(cx, runs.clone());
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    click(&mut visual, "CARD-a");
    draw(window, cx);
    // `qe` ranks the four commands `quest`, `quiet`, `banquet`, `bequest`:
    // word-start matches come before inside-word matches, fewer gaps before
    // more, and equal ranks order by name.
    enter_runs(window, cx, &mut visual, &runs, "", "quest");
    enter_runs(window, cx, &mut visual, &runs, "down", "quiet");
    enter_runs(window, cx, &mut visual, &runs, "up", "bequest");
    enter_runs(window, cx, &mut visual, &runs, "down up", "quest");
    enter_runs(
        window,
        cx,
        &mut visual,
        &runs,
        "down down down down",
        "quest",
    );
    assert_eq!(
        recorded(&runs).len(),
        5,
        "each `enter` ran the selection exactly once"
    );
}

#[gpui::test]
fn a_click_on_a_row_runs_it_and_escape_runs_nothing(cx: &mut TestAppContext) {
    let runs = Runs::default();
    let window = open_cards_app(cx, runs.clone());
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    click(&mut visual, "CARD-a");
    draw(window, cx);
    visual.simulate_keystrokes(TOGGLE_KEY);
    draw(window, cx);
    click_command(
        window,
        cx,
        &mut visual,
        &command_palette::humanize_action_name("palette_test::Bequest"),
    );
    draw(window, cx);
    assert_eq!(
        recorded(&runs),
        [("bequest", Some(String::from("a")))],
        "the clicked row ran `palette_test::Bequest` once, with `a` focused"
    );
    assert!(!has_modal(&mut visual), "the click closed the palette");
    assert_eq!(focused(&mut visual).as_deref(), Some("a"));
    // In the narrowed list, row 2 is `banquet`: after the two word-start
    // matches, the inside-word matches order by name.
    visual.simulate_keystrokes(TOGGLE_KEY);
    draw(window, cx);
    visual.simulate_input("qe");
    draw(window, cx);
    click(&mut visual, row(2));
    draw(window, cx);
    assert_eq!(
        recorded(&runs),
        [
            ("bequest", Some(String::from("a"))),
            ("banquet", Some(String::from("a"))),
        ],
        "row 2 of the `qe` matches ran `palette_test::Banquet`"
    );
    assert!(!has_modal(&mut visual));
    assert_eq!(focused(&mut visual).as_deref(), Some("a"));
    visual.simulate_keystrokes(TOGGLE_KEY);
    draw(window, cx);
    visual.simulate_keystrokes("escape");
    draw(window, cx);
    assert!(!has_modal(&mut visual), "escape closed the palette");
    assert_eq!(focused(&mut visual).as_deref(), Some("a"));
    assert_eq!(recorded(&runs).len(), 2, "escape ran nothing");
}

#[gpui::test]
fn focus_toast_is_searchable_and_runs_from_the_palette(cx: &mut TestAppContext) {
    let window = open_cards_app(cx, Runs::default());
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    click(&mut visual, "CARD-a");
    let ran = Rc::new(std::cell::Cell::new(false));
    let clicked = ran.clone();
    visual.update(|window, cx| {
        let ext = Extension::new(cx, "toast_test").unwrap();
        ext.show_toast(
            yard_ui::Toast::new(yard_ui::ToastKind::Info, "Saved")
                .action("Undo", move |_, _| clicked.set(true)),
            window,
            cx,
        );
    });
    draw(window, cx);
    assert_eq!(focused(&mut visual).as_deref(), Some("a"));
    visual.simulate_keystrokes(TOGGLE_KEY);
    draw(window, cx);
    visual.simulate_input("Focus Toast");
    draw(window, cx);
    assert_eq!(rows(&mut visual), 1);
    visual.simulate_keystrokes("enter");
    draw(window, cx);
    assert!(!has_modal(&mut visual));
    assert!(
        !ran.get(),
        "the command focuses the action without running it"
    );
    visual.simulate_keystrokes("enter");
    draw(window, cx);
    assert!(ran.get());
    assert!(!visual.update(|window, cx| yard_shell::has_toast(window, cx)));
    assert_eq!(focused(&mut visual).as_deref(), Some("a"));
}

#[cfg(feature = "dev")]
#[gpui::test]
fn show_background_jobs_runs_from_the_palette_with_a_hidden_or_clipped_item(
    cx: &mut TestAppContext,
) {
    use gpui::px;
    use yard_shell::{Bar, Item, JobResult, JobSpec, Side};

    for clipped in [false, true] {
        let mut app = cx.new_app();
        app.update(yard_shell::install_background_jobs_status);
        let window = open_cards_app(&mut app, Runs::default());
        let mut visual = VisualTestContext::from_window(window.into(), &app);
        visual.update(|window, _| window.activate_window());
        if clipped {
            let ext = app.update(|cx| {
                let ext = Extension::new(cx, "status_fixture").unwrap();
                ext.start_job(
                    cx,
                    JobSpec::new("palette-test", "Completed work"),
                    |_| async { JobResult::Ok(()) },
                )
                .unwrap();
                ext
            });
            app.run_until_parked();
            draw(window, &mut app);
            assert!(visual.debug_bounds("yard-item-background-jobs").is_some());
            app.update(|cx| {
                // Each bar item's text is capped at 15 rem, so several items are
                // needed to push the jobs item past the 800 px viewport edge.
                for index in 0..5 {
                    ext.register_item(
                        cx,
                        Item::new(format!("oversized-{index}"))
                            .at(Bar::Status(Side::Right))
                            .order(i32::MIN + index)
                            .text("Wide status text ".repeat(20)),
                    );
                }
            });
            draw(window, &mut app);
            let group = visual.debug_bounds("yard-status-right");
            assert!(
                visual
                    .debug_bounds("yard-item-background-jobs")
                    .is_none_or(|item| {
                        let viewport = gpui::Bounds::new(
                            gpui::point(px(0.), px(0.)),
                            gpui::size(px(800.), px(600.)),
                        );
                        let clip = group.map_or(viewport, |group| group.intersect(&viewport));
                        item.intersect(&clip).size.width <= px(0.)
                    }),
                "fixture fully clips the jobs item"
            );
        } else {
            assert!(visual.debug_bounds("yard-item-background-jobs").is_none());
        }

        click(&mut visual, "CARD-a");
        assert_eq!(focused(&mut visual).as_deref(), Some("a"));
        visual.simulate_keystrokes(TOGGLE_KEY);
        draw(window, &mut app);
        assert!(has_modal(&mut visual));
        visual.simulate_input("show background jobs");
        draw(window, &mut app);
        assert_eq!(rows(&mut visual), 1);
        visual.simulate_keystrokes("enter");
        app.run_until_parked();
        draw(window, &mut app);
        assert!(!has_modal(&mut visual));
        assert!(visual.debug_bounds("background-jobs-heading").is_some());
        visual.simulate_keystrokes("escape");
        draw(window, &mut app);
        assert!(visual.debug_bounds("background-jobs-heading").is_none());
        assert_eq!(focused(&mut visual).as_deref(), Some("a"));
    }
}

#[cfg(feature = "dev")]
#[gpui::test]
fn show_background_jobs_is_searchable_in_vietnamese(cx: &mut TestAppContext) {
    let app = yard_test::TestApp::builder()
        .extension("command_palette", command_palette::init)
        .boot(cx);
    cx.update(|cx| {
        yard_i18n::set_system_locale_for_tests(cx, Some("vi"));
        yard_shell::install_background_jobs_status(cx);
        assert_eq!(yard_i18n::locale(cx).as_ref(), "vi");
    });
    let mut visual = app.visual(cx);
    visual.simulate_keystrokes(TOGGLE_KEY);
    app.draw(cx);
    assert!(has_modal(&mut visual));
    visual.simulate_input("hiện tác vụ nền");
    app.draw(cx);
    assert_eq!(rows(&mut visual), 1);
    visual.simulate_keystrokes("enter");
    app.draw(cx);
    assert!(!has_modal(&mut visual));
    assert!(visual.debug_bounds("background-jobs-heading").is_some());
}

// YARD#142: the search ignores case, accents, word order and spacing, takes
// `_` and `::` as spaces, and searches both the label in the current language
// and the readable English action name.

/// The labels of the palette's rows, in the order shown.
fn shown_commands(
    window: gpui::WindowHandle<yard_shell::Shell>,
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
) -> Vec<String> {
    visual.simulate_accessibility_activation();
    draw(window, cx);
    assert!(visual.update(|window, cx| yard_shell::has_modal(window, cx)));
    let tree = visual.update(|window, _| a11y::last_tree(window));
    let mut options: Vec<(usize, String)> = tree
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == gpui::Role::ListBoxOption)
        .map(|(_, node)| {
            (
                node.position_in_set().expect("row position in the list"),
                node.label().expect("row label").to_owned(),
            )
        })
        .collect();
    options.sort();
    options.into_iter().map(|(_, label)| label).collect()
}

#[gpui::test]
fn a_trailing_space_a_keymap_name_and_any_word_order_find_the_command(cx: &mut TestAppContext) {
    let runs = Runs::default();
    let window = open_cards_app(cx, runs.clone());
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    click(&mut visual, "CARD-a");
    draw(window, cx);
    // `quiet` is in one command's name only. Every spelling finds that command.
    let queries = [
        "quiet",
        "quiet ",
        "  quiet  ",
        "palette test quiet",
        "quiet  palette",
        "QUIET Test",
        "palette_test::Quiet",
        "palette_test::quiet",
        "Palette_Test::QUIET",
    ];
    for (ran_before, query) in queries.into_iter().enumerate() {
        visual.simulate_keystrokes(TOGGLE_KEY);
        draw(window, cx);
        visual.simulate_input(query);
        draw(window, cx);
        assert_eq!(
            shown_commands(window, cx, &mut visual),
            ["palette test: quiet"],
            "{query:?} finds `palette test: quiet` alone"
        );
        visual.simulate_keystrokes("enter");
        draw(window, cx);
        assert!(
            !has_modal(&mut visual),
            "`enter` ran the match of {query:?}"
        );
        let ran = recorded(&runs);
        assert_eq!(ran.len(), ran_before + 1, "{query:?} ran one command");
        assert_eq!(
            ran.last(),
            Some(&("quiet", Some(String::from("a")))),
            "{query:?} ran `palette_test::Quiet` on the focused card"
        );
    }
    // `quest` is also inside `bequest`: the keymap name finds both, and the
    // match at a word start stays first.
    visual.simulate_keystrokes(TOGGLE_KEY);
    draw(window, cx);
    visual.simulate_input("palette_test::Quest");
    draw(window, cx);
    assert_eq!(
        shown_commands(window, cx, &mut visual),
        ["palette test: quest", "palette test: bequest"],
        "`palette_test::Quest` finds `quest` first, then `bequest`"
    );
    visual.simulate_keystrokes("escape");
    draw(window, cx);
    // A word that no name holds empties the list, whatever the other words match.
    visual.simulate_keystrokes(TOGGLE_KEY);
    draw(window, cx);
    visual.simulate_input("quiet zzz");
    draw(window, cx);
    assert_eq!(rows(&mut visual), 0, "`quiet zzz`: every word must match");
    assert!(has_modal(&mut visual));
}

/// The Vietnamese label of `yard::CloseWindow`, the contract's example.
#[cfg(feature = "dev")]
const CLOSE_WINDOW_VI: &str = "yard: đóng cửa sổ";
/// The Vietnamese label of `yard::ShowBackgroundJobs`.
#[cfg(feature = "dev")]
const BACKGROUND_JOBS_VI: &str = "yard: hiện tác vụ nền";

/// Switches the application's language while it runs, through its settings file.
#[cfg(feature = "dev")]
fn write_locale_setting(app: &yard_test::TestApp, cx: &mut TestAppContext, locale: &str) {
    let json = format!("{{\"language\": {{\"locale\": \"{locale}\"}}}}\n");
    std::fs::write(app.paths().settings_file(), json).expect("write settings.json");
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_ref(), locale));
}

#[cfg(feature = "dev")]
#[gpui::test]
fn vietnamese_names_are_found_without_accents_and_by_english_name(cx: &mut TestAppContext) {
    let app = yard_test::TestApp::builder()
        .extension("command_palette", command_palette::init)
        .boot(cx);
    cx.update(|cx| {
        yard_i18n::set_system_locale_for_tests(cx, Some("vi"));
        yard_shell::install_background_jobs_status(cx);
        assert_eq!(yard_i18n::locale(cx).as_ref(), "vi");
    });
    let mut visual = app.visual(cx);
    for (query, label) in [
        // The label as written: found before this change too.
        ("đóng cửa sổ", CLOSE_WINDOW_VI),
        // Without accents, in any case and word order.
        ("dong cua so", CLOSE_WINDOW_VI),
        ("DONG CUA SO", CLOSE_WINDOW_VI),
        ("so cua dong", CLOSE_WINDOW_VI),
        ("dong cua so ", CLOSE_WINDOW_VI),
        // By the readable English action name, and as a keymap writes it.
        ("close window", CLOSE_WINDOW_VI),
        ("yard: close window", CLOSE_WINDOW_VI),
        ("yard::CloseWindow", CLOSE_WINDOW_VI),
        ("close_window", CLOSE_WINDOW_VI),
        ("hien tac vu nen", BACKGROUND_JOBS_VI),
        ("show background jobs", BACKGROUND_JOBS_VI),
        ("yard::ShowBackgroundJobs", BACKGROUND_JOBS_VI),
    ] {
        visual.simulate_keystrokes(TOGGLE_KEY);
        app.draw(cx);
        assert!(has_modal(&mut visual), "the palette opens for {query:?}");
        visual.simulate_input(query);
        app.draw(cx);
        assert_eq!(
            shown_commands(app.window(), cx, &mut visual),
            [label],
            "in Vietnamese, {query:?} finds `{label}` alone"
        );
        visual.simulate_keystrokes("escape");
        app.draw(cx);
        assert!(!has_modal(&mut visual));
    }
    // The match runs: the unaccented query opens the background jobs.
    visual.simulate_keystrokes(TOGGLE_KEY);
    app.draw(cx);
    visual.simulate_input("hien tac vu nen");
    app.draw(cx);
    visual.simulate_keystrokes("enter");
    app.draw(cx);
    assert!(!has_modal(&mut visual));
    assert!(visual.debug_bounds("background-jobs-heading").is_some());
}

#[cfg(feature = "dev")]
#[gpui::test]
fn changing_the_language_reindexes_both_names(cx: &mut TestAppContext) {
    let app = yard_test::TestApp::builder()
        .extension("command_palette", command_palette::init)
        .boot(cx);
    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_ref(), "en"));
    let mut visual = app.visual(cx);
    visual.simulate_keystrokes(TOGGLE_KEY);
    app.draw(cx);
    assert!(has_modal(&mut visual));
    visual.simulate_input("close window");
    app.draw(cx);
    assert_eq!(
        shown_commands(app.window(), cx, &mut visual),
        ["yard: close window"],
        "in English, `close window` finds the command by its label"
    );
    // The query stays typed while the language changes: the row is still
    // found, now through its English action name, and shows its new label.
    write_locale_setting(&app, cx, "vi");
    app.draw(cx);
    assert!(has_modal(&mut visual), "the palette stays open");
    assert_eq!(
        shown_commands(app.window(), cx, &mut visual),
        [CLOSE_WINDOW_VI],
        "in Vietnamese, the typed `close window` still finds the command, by its English name"
    );
    visual.simulate_keystrokes("escape");
    app.draw(cx);

    // The other way: a Vietnamese query matches the Vietnamese label only.
    visual.simulate_keystrokes(TOGGLE_KEY);
    app.draw(cx);
    visual.simulate_input("dong cua so");
    app.draw(cx);
    assert_eq!(
        shown_commands(app.window(), cx, &mut visual),
        [CLOSE_WINDOW_VI],
        "in Vietnamese, `dong cua so` finds the command by its label"
    );
    write_locale_setting(&app, cx, "en");
    app.draw(cx);
    assert!(has_modal(&mut visual), "the palette stays open");
    assert_eq!(
        rows(&mut visual),
        0,
        "back in English no name holds `dong cua so`: the Vietnamese label is not kept"
    );
    // Deleting the query lists the commands again, with English labels.
    for _ in 0.."dong cua so".len() {
        visual.simulate_keystrokes("backspace");
    }
    app.draw(cx);
    let all = shown_commands(app.window(), cx, &mut visual);
    assert!(
        all.iter().any(|label| label == "yard: close window")
            && !all.iter().any(|label| label == CLOSE_WINDOW_VI),
        "the English labels are back: {all:?}"
    );
}

#[gpui::test]
fn page_down_and_page_up_move_through_palette_rows_and_stop_at_the_ends(cx: &mut TestAppContext) {
    let window = open_cards_app(cx, Runs::default());
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    click(&mut visual, "CARD-a");
    draw(window, cx);
    visual.simulate_accessibility_activation();
    visual.simulate_keystrokes(TOGGLE_KEY);
    draw(window, cx);

    let all = shown_commands(window, cx, &mut visual);
    let count = all.len();
    assert!(
        count > 12,
        "palette should have more rows than one page: {count}"
    );
    assert!(
        visual.debug_bounds(row(count - 1)).is_none(),
        "palette list must exceed its visible height"
    );

    let selected_pos = |visual: &mut VisualTestContext| {
        let tree = visual.update(|window, _| a11y::last_tree(window));
        let input = tree
            .nodes
            .iter()
            .find(|(_, node)| node.role() == gpui::Role::TextInput)
            .expect("palette input");
        let active_id = input.1.active_descendant().expect("selected option");
        a11y::node(&tree, active_id)
            .position_in_set()
            .expect("selected position")
    };

    assert_eq!(selected_pos(&mut visual), 0);
    visual.simulate_keystrokes("pagedown");
    draw(window, cx);
    let after_pd = selected_pos(&mut visual);
    assert!(
        after_pd > 1,
        "pagedown must advance more than one row: {after_pd}"
    );
    assert!(
        visual.debug_bounds(row(after_pd)).is_some(),
        "selected row {after_pd} must be in view"
    );

    for _ in 0..count {
        visual.simulate_keystrokes("pagedown");
    }
    draw(window, cx);
    assert_eq!(selected_pos(&mut visual), count - 1);

    for _ in 0..count {
        visual.simulate_keystrokes("pageup");
    }
    draw(window, cx);
    assert_eq!(selected_pos(&mut visual), 0);
}

type RecordedLines = Vec<(String, Vec<String>)>;

#[derive(Clone, Default)]
struct RunRecordingTextSystem {
    lines: std::sync::Arc<std::sync::Mutex<RecordedLines>>,
}

impl RunRecordingTextSystem {
    fn clear(&self, cx: &TestAppContext) {
        self.lines.lock().unwrap().clear();
        cx.read(|cx| cx.text_system().add_fonts(vec![]).unwrap());
    }

    fn runs_for(&self, text: &str) -> Option<Vec<String>> {
        self.lines
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|(recorded, _)| recorded == text)
            .map(|(_, runs)| runs.clone())
    }
}

impl gpui::PlatformTextSystem for RunRecordingTextSystem {
    fn add_fonts(&self, fonts: Vec<std::borrow::Cow<'static, [u8]>>) -> gpui::Result<()> {
        gpui::NoopTextSystem.add_fonts(fonts)
    }

    fn all_font_names(&self) -> Vec<String> {
        gpui::NoopTextSystem.all_font_names()
    }

    fn font_id(&self, font: &gpui::Font) -> gpui::Result<gpui::FontId> {
        gpui::NoopTextSystem.font_id(font)
    }

    fn font_metrics(&self, font_id: gpui::FontId) -> gpui::FontMetrics {
        gpui::NoopTextSystem.font_metrics(font_id)
    }

    fn typographic_bounds(
        &self,
        font_id: gpui::FontId,
        glyph_id: gpui::GlyphId,
    ) -> gpui::Result<gpui::Bounds<f32>> {
        gpui::NoopTextSystem.typographic_bounds(font_id, glyph_id)
    }

    fn advance(
        &self,
        font_id: gpui::FontId,
        glyph_id: gpui::GlyphId,
    ) -> gpui::Result<gpui::Size<f32>> {
        gpui::NoopTextSystem.advance(font_id, glyph_id)
    }

    fn glyph_for_char(&self, font_id: gpui::FontId, ch: char) -> Option<gpui::GlyphId> {
        gpui::NoopTextSystem.glyph_for_char(font_id, ch)
    }

    fn glyph_raster_bounds(
        &self,
        params: &gpui::RenderGlyphParams,
    ) -> gpui::Result<gpui::Bounds<gpui::DevicePixels>> {
        gpui::NoopTextSystem.glyph_raster_bounds(params)
    }

    fn rasterize_glyph(
        &self,
        params: &gpui::RenderGlyphParams,
        bounds: gpui::Bounds<gpui::DevicePixels>,
    ) -> gpui::Result<(gpui::Size<gpui::DevicePixels>, Vec<u8>)> {
        gpui::NoopTextSystem.rasterize_glyph(params, bounds)
    }

    fn layout_line(
        &self,
        text: &str,
        font_size: gpui::Pixels,
        runs: &[gpui::FontRun],
    ) -> gpui::LineLayout {
        let mut offset = 0usize;
        let mut slices = Vec::with_capacity(runs.len());
        for run in runs {
            let end = (offset + run.len).min(text.len());
            if end > offset && text.is_char_boundary(offset) && text.is_char_boundary(end) {
                slices.push(text[offset..end].to_owned());
            }
            offset = end;
        }
        self.lines.lock().unwrap().push((text.to_owned(), slices));
        gpui::NoopTextSystem.layout_line(text, font_size, runs)
    }

    fn recommended_rendering_mode(
        &self,
        font_id: gpui::FontId,
        size: gpui::Pixels,
    ) -> gpui::TextRenderingMode {
        gpui::NoopTextSystem.recommended_rendering_mode(font_id, size)
    }
}

#[test]
fn matching_characters_in_a_palette_row_are_marked_while_its_accessible_name_stays_plain() {
    let recorder = RunRecordingTextSystem::default();
    let mut cx = TestAppContext::build_with_text_system(
        gpui::TestDispatcher::new(0),
        None,
        std::sync::Arc::new(recorder.clone()),
    );
    let window = open_cards_app(&mut cx, Runs::default());
    let mut visual = VisualTestContext::from_window(window.into(), &cx);
    click(&mut visual, "CARD-a");
    draw(window, &mut cx);
    visual.simulate_keystrokes(TOGGLE_KEY);
    draw(window, &mut cx);
    visual.simulate_input("banquet");
    recorder.clear(&cx);
    draw(window, &mut cx);

    let expected_label = "palette test: banquet";
    assert_eq!(
        shown_commands(window, &mut cx, &mut visual),
        [expected_label]
    );
    let actual_runs = recorder
        .runs_for(expected_label)
        .expect("matching palette row must be drawn");
    assert_eq!(
        actual_runs,
        ["palette test: ", "banquet"],
        "matching query text must be drawn as a marked run"
    );
}

#[gpui::test]
fn empty_and_blank_or_separator_only_queries_list_every_command_by_label(cx: &mut TestAppContext) {
    let window = open_cards_app(cx, Runs::default());
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    click(&mut visual, "CARD-a");
    draw(window, cx);
    visual.simulate_keystrokes(TOGGLE_KEY);
    draw(window, cx);

    let initial = shown_commands(window, cx, &mut visual);
    let mut expected = initial.clone();
    expected.sort();
    assert_eq!(
        initial, expected,
        "an empty query lists every command sorted by label"
    );

    let select_all = if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    };
    for query in [" ", "   ", "::", "_", " :: _ "] {
        visual.simulate_keystrokes(select_all);
        visual.simulate_keystrokes("backspace");
        visual.simulate_input(query);
        draw(window, cx);
        assert_eq!(
            shown_commands(window, cx, &mut visual),
            expected,
            "query {query:?} lists every command sorted by label"
        );
    }
}
