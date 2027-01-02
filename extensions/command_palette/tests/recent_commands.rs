#[allow(dead_code)]
#[path = "../../../crates/yard_ui/tests/support/a11y.rs"]
mod a11y;

use gpui::{
    App, AppContext, Context, Global, InteractiveElement, IntoElement, Modifiers, Render, Role,
    Styled, TestAppContext, VisualTestContext, Window, WindowOptions, accesskit::TreeUpdate, div,
};
use std::{cell::RefCell, rc::Rc, time::Duration};
use yard_shell::Extension;
use yard_test::TestApp;

yard_test::install_before_main!();

#[cfg(target_os = "macos")]
const TOGGLE_KEY: &str = "cmd-shift-p";
#[cfg(not(target_os = "macos"))]
const TOGGLE_KEY: &str = "ctrl-shift-p";

#[cfg(target_os = "macos")]
const SELECT_ALL: &str = "cmd-a";
#[cfg(not(target_os = "macos"))]
const SELECT_ALL: &str = "ctrl-a";

const BRAVO_KEY: &str = "ctrl-alt-b";
const LIMIT: usize = 50;

// `BoxOnly` is available only on card `a`, and `Concealed` is hidden.
gpui::actions!(
    recent_test,
    [
        Alpha,
        Bravo,
        Charlie,
        CloseTablet,
        OpenTab,
        BoxOnly,
        Concealed
    ]
);
gpui::actions!(paint_test, [Azure, Beige, Crimson, Violet]);

const ALPHA: &str = "recent test: alpha";
const BRAVO: &str = "recent test: bravo";
const CHARLIE: &str = "recent test: charlie";
const CLOSE_TABLET: &str = "recent test: close tablet";
const OPEN_TAB: &str = "recent test: open tab";
const BOX_ONLY: &str = "recent test: box only";

/// The palette's own extension, kept to read the value it stores.
struct Palette(Extension);
impl Global for Palette {}

/// JSON the store holds before the palette starts, as an earlier run left it.
struct Saved(String);
impl Global for Saved {}

#[derive(Default)]
struct Runs(Vec<&'static str>);
impl Global for Runs {}

fn init_palette(cx: &mut App, ext: &Extension) {
    if let Some(Saved(json)) = cx.try_global::<Saved>() {
        let value = json.parse().expect("saved JSON");
        ext.store(cx, "recent_commands", value);
    }
    cx.set_global(Palette(ext.clone()));
    command_palette::init(cx, ext);
}

fn init_commands(cx: &mut App, ext: &Extension) {
    cx.default_global::<Runs>();
    ext.on_action::<Alpha>(cx, |_, _, cx| cx.global_mut::<Runs>().0.push("alpha"));
    ext.on_action::<Bravo>(cx, |_, _, cx| cx.global_mut::<Runs>().0.push("bravo"));
    ext.on_action::<Charlie>(cx, |_, _, cx| cx.global_mut::<Runs>().0.push("charlie"));
    ext.on_action::<CloseTablet>(cx, |_, _, _| {});
    ext.on_action::<OpenTab>(cx, |_, _, _| {});
    ext.on_action::<Concealed>(cx, |_, _, _| {});
    ext.hide_action::<Concealed>(cx);
    ext.bind_keys(cx, &[(BRAVO_KEY, Box::new(Bravo), "Shell")]);
}

fn init_paint(cx: &mut App, ext: &Extension) {
    for (locale, catalog) in [
        (
            "en",
            r#"{"action.azure":"Paint azure","action.beige":"Paint beige",
                "action.crimson":"Paint crimson","action.violet":"Paint violet"}"#,
        ),
        (
            "vi",
            r#"{"action.azure":"Tô xanh","action.beige":"Tô be",
                "action.crimson":"Tô hồng","action.violet":"Tô tím"}"#,
        ),
    ] {
        ext.register_strings(cx, locale, catalog).unwrap();
    }
    ext.on_action::<Azure>(cx, |_, _, _| {});
    ext.on_action::<Beige>(cx, |_, _, _| {});
    ext.on_action::<Crimson>(cx, |_, _, _| {});
    ext.on_action::<Violet>(cx, |_, _, _| {});
}

struct Card {
    node: String,
}

impl Render for Card {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut card = div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full();
        if let Some(handle) = yard_shell::focus_handle(window, cx, &self.node) {
            card = card.track_focus(&handle);
        }
        if self.node == "a" {
            card = card.on_action(|_: &BoxOnly, _, _| {});
        }
        card
    }
}

fn init_cards(cx: &mut App, ext: &Extension) {
    ext.register(cx, "cards.card", &[], |node, _, _, cx| {
        cx.new(|_| Card {
            node: node.to_string(),
        })
        .into()
    });
    ext.place_root(cx, "root", "yard.row");
    for node in ["a", "b"] {
        ext.place(cx, node, "cards.card", "root", "children");
    }
}

fn boot(cx: &mut TestAppContext) -> TestApp {
    TestApp::builder()
        .extension("command_palette", init_palette)
        .extension("recent_test", init_commands)
        .boot(cx)
}

fn boot_with_saved(cx: &mut TestAppContext, json: impl Into<String>) -> TestApp {
    let json = json.into();
    cx.update(|cx| cx.set_global(Saved(json)));
    boot(cx)
}

fn settle(visual: &mut VisualTestContext) -> TreeUpdate {
    visual.run_until_parked();
    a11y::draw_tree(visual)
}

fn has_modal(visual: &mut VisualTestContext) -> bool {
    visual.update(|window, cx| yard_shell::has_modal(window, cx))
}

fn open(visual: &mut VisualTestContext) {
    assert!(!has_modal(visual), "the palette is closed");
    visual.simulate_keystrokes(TOGGLE_KEY);
    settle(visual);
    assert!(has_modal(visual), "the palette is open");
}

fn close(visual: &mut VisualTestContext) {
    visual.simulate_keystrokes("escape");
    settle(visual);
    assert!(!has_modal(visual), "the palette is closed");
}

fn search(visual: &mut VisualTestContext, query: &str) {
    visual.simulate_keystrokes(SELECT_ALL);
    visual.simulate_keystrokes("backspace");
    visual.simulate_input(query);
    settle(visual);
}

/// Every label in the palette's list, in the order shown.
fn shown(visual: &mut VisualTestContext) -> Vec<String> {
    let tree = settle(visual);
    let (list, _) = a11y::find_by_role(&tree, Role::ListBox);
    let mut options: Vec<(usize, String)> = a11y::descendants(&tree, list)
        .into_iter()
        .filter(|(_, node)| node.role() == Role::ListBoxOption)
        .map(|(_, node)| {
            (
                node.position_in_set().expect("row position"),
                node.label().expect("row label").to_owned(),
            )
        })
        .collect();
    options.sort();
    options.into_iter().map(|(_, label)| label).collect()
}

/// The labels shown that start with `prefix`, in the order shown.
fn shown_of(visual: &mut VisualTestContext, prefix: &str) -> Vec<String> {
    let mut labels = shown(visual);
    labels.retain(|label| label.starts_with(prefix));
    labels
}

fn selected(visual: &mut VisualTestContext) -> String {
    let tree = settle(visual);
    let (_, input) = a11y::find_by_role(&tree, Role::TextInput);
    let active = input.active_descendant().expect("a selected row");
    a11y::node(&tree, active).label().unwrap().to_owned()
}

/// Checks the whole list: `recent` first, then every other command by name.
fn assert_recent_first(visual: &mut VisualTestContext, recent: &[&str]) {
    let labels = shown(visual);
    assert!(labels.len() > recent.len(), "other commands follow");
    let (first, others) = labels.split_at(recent.len());
    assert_eq!(first, recent, "the recent commands come first: {labels:?}");
    assert!(
        others.is_sorted(),
        "the others stay in order of their names: {others:?}"
    );
    for label in recent {
        assert!(
            !others.iter().any(|other| other == label),
            "{label:?} is listed once"
        );
    }
    assert_eq!(selected(visual), labels[0], "the first row is selected");
}

/// Finds `label` in the open palette and runs it with Enter.
fn run_shown(visual: &mut VisualTestContext, label: &str) {
    search(visual, label);
    assert_eq!(selected(visual), label);
    visual.simulate_keystrokes("enter");
    settle(visual);
    assert!(!has_modal(visual), "Enter ran {label:?}");
}

fn run(visual: &mut VisualTestContext, label: &str) {
    open(visual);
    run_shown(visual, label);
}

/// The value the palette keeps, as compact JSON.
fn stored(cx: &mut TestAppContext) -> Option<String> {
    cx.update(|cx| {
        let ext = cx.global::<Palette>().0.clone();
        ext.stored(cx, "recent_commands")
            .map(|value| value.to_string())
    })
}

/// A JSON array of action names.
fn json<S: AsRef<str>>(names: &[S]) -> String {
    let names: Vec<_> = names
        .iter()
        .map(|name| format!("\"{}\"", name.as_ref()))
        .collect();
    format!("[{}]", names.join(","))
}

fn palette_warnings(trace: &yard_test::Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| {
            record.level == log::Level::Warn && record.target.starts_with("command_palette")
        })
        .map(|record| record.message)
        .collect()
}

#[gpui::test]
fn commands_run_with_enter_or_a_click_come_first_newest_first(cx: &mut TestAppContext) {
    let app = boot(cx);
    let mut visual = app.visual(cx);
    open(&mut visual);
    assert_recent_first(&mut visual, &[]);
    let mut all = shown(&mut visual);
    close(&mut visual);

    run(&mut visual, ALPHA);
    open(&mut visual);
    assert_recent_first(&mut visual, &[ALPHA]);

    search(&mut visual, BRAVO);
    let row = visual.debug_bounds("PICKER-ROW-0").expect("row 0");
    visual.simulate_click(row.center(), Modifiers::default());
    settle(&mut visual);
    assert!(!has_modal(&mut visual), "the click ran the command");
    open(&mut visual);
    assert_recent_first(&mut visual, &[BRAVO, ALPHA]);

    // A query of separators alone counts as empty.
    for query in [" ", "::"] {
        search(&mut visual, query);
        assert_recent_first(&mut visual, &[BRAVO, ALPHA]);
    }
    let mut now = shown(&mut visual);
    all.sort();
    now.sort();
    assert_eq!(now, all, "remembering adds and removes no row");
    close(&mut visual);
    assert_eq!(
        cx.read(|cx| cx.global::<Runs>().0.clone()),
        ["alpha", "bravo"]
    );
}

#[gpui::test]
fn a_command_run_again_moves_to_the_front_and_is_kept_once(cx: &mut TestAppContext) {
    let app = boot(cx);
    let mut visual = app.visual(cx);
    for label in [ALPHA, BRAVO, CHARLIE, ALPHA] {
        run(&mut visual, label);
    }
    open(&mut visual);
    assert_recent_first(&mut visual, &[ALPHA, CHARLIE, BRAVO]);
    assert_eq!(
        stored(cx).as_deref(),
        Some(r#"["recent_test::Alpha","recent_test::Charlie","recent_test::Bravo"]"#)
    );
}

#[gpui::test]
fn the_fifty_most_recent_commands_are_kept(cx: &mut TestAppContext) {
    let mut names: Vec<String> = (1..LIMIT)
        .map(|i| format!("gone_test::Item{i:02}"))
        .collect();
    names.push("recent_test::Bravo".into());
    assert_eq!(names.len(), LIMIT);
    let app = boot_with_saved(cx, json(&names));
    let mut visual = app.visual(cx);

    // A command already in a full list pushes nothing out.
    run(&mut visual, BRAVO);
    names.rotate_right(1);
    assert_eq!(stored(cx), Some(json(&names)));

    // A new one pushes out the oldest.
    run(&mut visual, ALPHA);
    names.pop();
    names.insert(0, "recent_test::Alpha".into());
    assert_eq!(names.len(), LIMIT);
    assert_eq!(stored(cx), Some(json(&names)));
    open(&mut visual);
    assert_recent_first(&mut visual, &[ALPHA, BRAVO]);
}

#[gpui::test]
fn with_a_query_recency_decides_only_between_equal_matches(cx: &mut TestAppContext) {
    let app = boot(cx);
    let mut visual = app.visual(cx);
    run(&mut visual, CLOSE_TABLET);
    run(&mut visual, BRAVO);
    open(&mut visual);

    // Every row matches `recent test` equally well.
    search(&mut visual, "recent test");
    assert_eq!(
        shown(&mut visual),
        [BRAVO, CLOSE_TABLET, ALPHA, CHARLIE, OPEN_TAB]
    );
    assert_eq!(selected(&mut visual), BRAVO);

    // A better match stays above a recent command.
    search(&mut visual, "tab");
    assert_eq!(
        shown_of(&mut visual, "recent test: "),
        [OPEN_TAB, CLOSE_TABLET]
    );
}

#[gpui::test]
fn an_unavailable_command_is_not_shown_and_keeps_its_place(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .extension("command_palette", init_palette)
        .extension("recent_test", init_commands)
        .extension("cards", init_cards)
        .boot(cx);
    let mut visual = app.visual(cx);
    let focus = |visual: &mut VisualTestContext, card: &'static str| {
        let bounds = visual.debug_bounds(card).expect("card bounds");
        visual.simulate_click(bounds.center(), Modifiers::default());
        settle(visual);
    };
    focus(&mut visual, "CARD-a");
    for label in [ALPHA, BOX_ONLY, BRAVO] {
        run(&mut visual, label);
    }

    focus(&mut visual, "CARD-b");
    open(&mut visual);
    assert_recent_first(&mut visual, &[BRAVO, ALPHA]);
    assert!(!shown(&mut visual).iter().any(|label| label == BOX_ONLY));
    run_shown(&mut visual, CHARLIE);

    focus(&mut visual, "CARD-a");
    open(&mut visual);
    assert_recent_first(&mut visual, &[CHARLIE, BRAVO, BOX_ONLY, ALPHA]);
}

#[gpui::test]
fn hidden_and_removed_commands_are_not_shown_and_keep_their_place(cx: &mut TestAppContext) {
    let app = boot_with_saved(
        cx,
        r#"["gone_test::Removed","recent_test::Concealed","recent_test::Bravo"]"#,
    );
    let mut visual = app.visual(cx);
    open(&mut visual);
    for query in ["concealed", "removed"] {
        search(&mut visual, query);
        assert!(shown(&mut visual).is_empty(), "{query:?} finds nothing");
    }
    close(&mut visual);
    open(&mut visual);
    assert_recent_first(&mut visual, &[BRAVO]);
    run_shown(&mut visual, ALPHA);
    assert_eq!(
        stored(cx).as_deref(),
        Some(
            r#"["recent_test::Alpha","gone_test::Removed","recent_test::Concealed","recent_test::Bravo"]"#
        )
    );
}

#[gpui::test]
fn the_recent_commands_are_there_after_a_restart(cx: &mut TestAppContext) {
    let mut first = cx.new_app();
    let app = boot(&mut first);
    let mut visual = app.visual(&first);
    run(&mut visual, ALPHA);
    run(&mut visual, BRAVO);
    let names = r#"["recent_test::Bravo","recent_test::Alpha"]"#;
    assert_eq!(stored(&mut first).as_deref(), Some(names));

    // The file holds the action names and nothing else: no query, no label.
    first.executor().advance_clock(Duration::from_secs(1));
    first.run_until_parked();
    let file = app.paths().store_dir().join("command_palette.json");
    let text: String = std::fs::read_to_string(&file)
        .expect("the palette's store is saved")
        .split_whitespace()
        .collect();
    assert!(
        text.ends_with(&format!(r#""values":{{"recent_commands":{names}}}}}"#)),
        "{text}"
    );

    let mut second = cx.new_app();
    let app = boot_with_saved(&mut second, names);
    let mut visual = app.visual(&second);
    open(&mut visual);
    assert_recent_first(&mut visual, &[BRAVO, ALPHA]);
}

#[gpui::test]
fn every_window_shows_the_same_recent_commands(cx: &mut TestAppContext) {
    let app = boot(cx);
    let opened = Rc::new(RefCell::new(None));
    let slot = opened.clone();
    cx.update(|cx| {
        let window = cx.open_window(WindowOptions::default(), yard_shell::new_shell);
        cx.spawn(async move |_| *slot.borrow_mut() = Some(window.await))
            .detach();
    });
    cx.run_until_parked();
    let second = opened.borrow_mut().take().expect("window opened").unwrap();
    let mut first = app.visual(cx);
    let mut second = VisualTestContext::from_window(second.into(), cx);

    run(&mut first, ALPHA);
    open(&mut second);
    assert_recent_first(&mut second, &[ALPHA]);
    run_shown(&mut second, BRAVO);
    open(&mut first);
    assert_recent_first(&mut first, &[BRAVO, ALPHA]);
}

#[gpui::test]
fn a_stored_value_that_is_not_an_array_of_names_counts_as_empty_with_one_warning(
    cx: &mut TestAppContext,
) {
    for saved in [
        r#""recent_test::Bravo""#,
        r#"{"recent_test::Bravo":1}"#,
        "7",
        "null",
        r#"["recent_test::Bravo",3]"#,
    ] {
        let mut cx = cx.new_app();
        yard_test::capture_logs(|trace| {
            let app = boot_with_saved(&mut cx, saved);
            let mut visual = app.visual(&cx);
            open(&mut visual);
            assert_recent_first(&mut visual, &[]);
            let warnings = palette_warnings(trace);
            assert_eq!(warnings.len(), 1, "one WARN for {saved}: {warnings:?}");

            run_shown(&mut visual, CHARLIE);
            assert_eq!(
                stored(&mut cx).as_deref(),
                Some(r#"["recent_test::Charlie"]"#),
                "the palette still remembers after {saved}"
            );
            open(&mut visual);
            assert_recent_first(&mut visual, &[CHARLIE]);
            let warnings = palette_warnings(trace);
            assert_eq!(
                warnings.len(),
                1,
                "no second WARN for {saved}: {warnings:?}"
            );
            trace.assert_no_errors();
        });
    }
}

#[gpui::test]
fn a_missing_or_valid_stored_value_logs_no_warning(cx: &mut TestAppContext) {
    for saved in [None, Some("[]"), Some(r#"["recent_test::Bravo"]"#)] {
        let mut cx = cx.new_app();
        yard_test::capture_logs(|trace| {
            let app = match saved {
                Some(json) => boot_with_saved(&mut cx, json),
                None => boot(&mut cx),
            };
            let mut visual = app.visual(&cx);
            run(&mut visual, ALPHA);
            open(&mut visual);
            let warnings = palette_warnings(trace);
            assert!(warnings.is_empty(), "{saved:?}: {warnings:?}");
        });
    }
}

#[gpui::test]
fn closing_the_palette_or_using_a_key_remembers_nothing(cx: &mut TestAppContext) {
    let app = boot(cx);
    let mut visual = app.visual(cx);
    run(&mut visual, ALPHA);
    let remembered = Some(r#"["recent_test::Alpha"]"#);
    assert_eq!(stored(cx).as_deref(), remembered);

    open(&mut visual);
    search(&mut visual, CHARLIE);
    close(&mut visual);
    assert_eq!(stored(cx).as_deref(), remembered, "after Escape");

    open(&mut visual);
    search(&mut visual, CHARLIE);
    visual.simulate_keystrokes(TOGGLE_KEY);
    settle(&mut visual);
    assert!(!has_modal(&mut visual));
    assert_eq!(stored(cx).as_deref(), remembered, "after the palette's key");

    visual.simulate_keystrokes(BRAVO_KEY);
    settle(&mut visual);
    assert_eq!(
        cx.read(|cx| cx.global::<Runs>().0.clone()),
        ["alpha", "bravo"]
    );
    assert_eq!(stored(cx).as_deref(), remembered, "after the command's key");

    open(&mut visual);
    assert_recent_first(&mut visual, &[ALPHA]);
}

#[gpui::test]
fn a_live_language_change_reorders_the_names_and_keeps_the_recency(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .extension("command_palette", init_palette)
        .extension("paint_test", init_paint)
        .boot(cx);
    let mut visual = app.visual(cx);
    run(&mut visual, "Paint beige");
    run(&mut visual, "Paint violet");
    open(&mut visual);
    for (locale, recent, others) in [
        (
            "en",
            ["Paint violet", "Paint beige"],
            ["Paint azure", "Paint crimson"],
        ),
        ("vi", ["Tô tím", "Tô be"], ["Tô hồng", "Tô xanh"]),
        (
            "en",
            ["Paint violet", "Paint beige"],
            ["Paint azure", "Paint crimson"],
        ),
    ] {
        visual.update(|_, cx| yard_i18n::set_system_locale_for_tests(cx, Some(locale)));
        assert_recent_first(&mut visual, &recent);
        let prefix = if locale == "en" { "Paint " } else { "Tô " };
        assert_eq!(
            shown_of(&mut visual, prefix),
            [recent, others].concat(),
            "{locale}"
        );
    }
    close(&mut visual);
    assert_eq!(
        stored(cx).as_deref(),
        Some(r#"["paint_test::Violet","paint_test::Beige"]"#)
    );
}
