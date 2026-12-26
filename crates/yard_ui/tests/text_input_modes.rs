#[allow(dead_code)]
#[path = "support/form_text.rs"]
mod support;

#[allow(dead_code)]
#[path = "support/text_area_text_system.rs"]
mod text_system;

use accesskit_consumer::Tree as ConsumerTree;
// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
use gpui::{
    EntityInputHandler, Modifiers, TestAppContext,
    accesskit::{Action, NodeId, Role, Tree, TreeId, TreeUpdate},
    point, px,
};
use std::{
    ops::Range,
    sync::{Arc, Mutex},
};
use support::{Editor, WORD};
use yard_ui::TextInput;

fn populate_history(editor: &mut Editor<TextInput>) {
    editor.focus();
    editor.set_text("base");
    editor.view.simulate_input("a");
    editor.keys("left right");
    editor.view.simulate_input("b");
    editor.shortcut("z");
    assert_eq!(editor.text(), "basea");
}

fn set_value(editor: &mut Editor<TextInput>, text: &str) {
    editor.update(|input, window, cx| {
        input.set_value_from_assistive_technology(text.to_owned(), window, cx);
    });
}

fn assert_input_mutations_are_ignored(editor: &mut Editor<TextInput>) {
    let text = editor.text();
    let selection = editor.selection();
    let events = editor.events();
    assert!(!editor.update(|input, window, cx| input.accepts_text_input(window, cx)));
    editor.view.simulate_input("x");
    editor.paste("clipboard sentinel");
    editor.shortcut("x");
    assert_eq!(editor.clipboard().as_deref(), Some("clipboard sentinel"));
    editor.keys("backspace delete");
    for key in ["z", "shift-z"] {
        editor.shortcut(key);
        assert_eq!(editor.text(), text, "{key}");
    }
    editor.ime_mark("preedit");
    assert_eq!(
        editor.update(|input, window, cx| input.marked_text_range(window, cx)),
        None
    );
    editor.ime_commit("commit");
    set_value(editor, "accessibility replacement");
    assert_eq!(editor.text(), text);
    assert_eq!(editor.selection(), selection);
    assert_eq!(editor.events(), events);
}

#[gpui::test]
fn disabled_input_skips_tab_and_ignores_edit_selection_and_pointer(cx: &mut TestAppContext) {
    let mut editor = Editor::open(cx, |window, cx| TextInput::new(window, cx).disabled(false));
    populate_history(&mut editor);
    editor.keys("left shift-left");
    editor.update(|input, _, cx| input.set_disabled(true, cx));
    editor.draw();
    let node = editor.read(TextInput::a11y_node);
    assert!(node.is_disabled());
    assert!(!node.supports_action(Action::SetValue));
    assert_input_mutations_are_ignored(&mut editor);

    let selection = editor.selection();
    editor.keys("left shift-right home end");
    editor.shortcut("a");
    assert_eq!(editor.selection(), selection);
    let bounds = editor.view.debug_bounds("form-editor").unwrap();
    let start = point(bounds.left() + px(8.), bounds.center().y);
    editor.view.simulate_click(start, Modifiers::default());
    editor
        .view
        .simulate_click(bounds.center(), Modifiers::shift());
    assert_eq!(editor.selection(), selection);

    editor
        .view
        .update(|window, cx| window.focus(&editor.before, cx));
    editor.keys("tab");
    editor
        .view
        .update(|window, _| assert!(editor.after.is_focused(window)));
    editor.view.simulate_click(start, Modifiers::default());
    editor
        .view
        .update(|window, _| assert!(editor.after.is_focused(window)));
    assert_eq!(editor.selection(), selection);
}

#[gpui::test]
fn read_only_input_still_focuses_selects_copies_and_accepts_programmatic_text(
    cx: &mut TestAppContext,
) {
    let mut editor = Editor::open(cx, |window, cx| TextInput::new(window, cx).read_only(false));
    populate_history(&mut editor);
    editor.update(|input, _, cx| input.set_read_only(true, cx));
    editor.draw();
    let node = editor.read(TextInput::a11y_node);
    assert!(node.is_read_only());
    assert!(!node.is_disabled());
    assert!(!node.supports_action(Action::SetValue));
    editor
        .view
        .update(|window, cx| window.focus(&editor.before, cx));
    editor.keys("tab");
    editor.view.update(|window, cx| {
        use gpui::Focusable;
        assert!(editor.entity.focus_handle(cx).is_focused(window));
    });
    editor.keys("left shift-left");
    assert_eq!(editor.selection(), 3..4);
    editor.shortcut("c");
    assert_eq!(editor.clipboard().as_deref(), Some("e"));
    assert_input_mutations_are_ignored(&mut editor);
    editor.set_text("programmatic update");
    assert_eq!(editor.text(), "programmatic update");
}

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
#[gpui::test]
fn masking_shapes_one_bullet_per_grapheme_and_exposes_only_bullets(cx: &mut TestAppContext) {
    let lines = Arc::new(Mutex::new(Vec::new()));
    let mut headless = TestAppContext::build_with_text_system(
        cx.dispatcher.clone(),
        None,
        Arc::new(text_system::TestTextSystem::RecordShaping(lines.clone())),
    );
    let mut editor = Editor::open(&mut headless, |window, cx| {
        TextInput::new(window, cx).masked(true)
    });
    let value = "x👩🏽‍💻e\u{301}🇻🇳";
    editor.set_text(value);
    {
        let lines = lines.lock().unwrap();
        assert!(lines.iter().any(|line| line == "••••"), "{lines:?}");
        assert!(!lines.iter().any(|line| line.contains(value)));
    }
    let node = editor.read(TextInput::a11y_node);
    assert_eq!(node.role(), Role::PasswordInput);
    assert_eq!(node.value(), Some("••••"));
    let id = NodeId(1);
    let tree = ConsumerTree::new(
        TreeUpdate {
            nodes: vec![(id, node)],
            tree: Some(Tree::new(id)),
            tree_id: TreeId::ROOT,
            focus: id,
        },
        true,
    );
    assert_eq!(tree.state().root().value().as_deref(), Some("••••"));
    editor.update(|input, _, cx| input.set_masked(false, cx));
    editor.draw();
    assert!(lines.lock().unwrap().iter().any(|line| line == value));
    let node = editor.read(TextInput::a11y_node);
    assert_eq!(node.role(), Role::TextInput);
    assert_eq!(node.value(), Some(value));
}

#[gpui::test]
fn masked_clipboard_preserves_copy_and_cut_and_word_keys_treat_value_as_one_word(
    cx: &mut TestAppContext,
) {
    let mut editor = Editor::open(cx, |window, cx| TextInput::new(window, cx).masked(true));
    editor.focus();
    editor.set_text("hello world!");
    editor.shortcut("a");
    editor.write_clipboard("unchanged");
    editor.shortcut("c");
    editor.shortcut("x");
    assert_eq!(editor.clipboard().as_deref(), Some("unchanged"));
    assert_eq!(editor.text(), "hello world!");
    editor.paste("one two!");
    assert_eq!(editor.text(), "one two!");
    editor.keys(&format!("{WORD}-left"));
    assert_eq!(editor.selection(), 0..0);
    editor.keys(&format!("{WORD}-right"));
    assert_eq!(editor.selection(), 8..8);
    editor.keys(&format!("{WORD}-backspace"));
    assert_eq!(editor.text(), "");
}

#[gpui::test]
fn max_length_rejects_extra_typing_without_an_event_but_set_text_is_unlimited(
    cx: &mut TestAppContext,
) {
    let mut editor = Editor::open(cx, |window, cx| TextInput::new(window, cx).max_length(2));
    editor.focus();
    editor.view.simulate_input("abc");
    assert_eq!(editor.text(), "ab");
    assert_eq!(editor.events(), ["changed", "changed"]);
    editor.set_text("👩🏽‍💻e\u{301}🇻🇳");
    assert_eq!(editor.text(), "👩🏽‍💻e\u{301}🇻🇳");
    editor.update(|input, _, cx| input.set_max_length(None, cx));
    editor.view.simulate_input("x");
    assert_eq!(editor.text(), "👩🏽‍💻e\u{301}🇻🇳x");
}

#[gpui::test]
fn max_length_truncates_multigrapheme_paste_and_set_value_and_undo_restores_text(
    cx: &mut TestAppContext,
) {
    let mut editor = Editor::open(cx, |window, cx| TextInput::new(window, cx).max_length(3));
    editor.focus();
    let emoji = "👩🏽‍💻🇻🇳";
    let longer = format!("{emoji}e\u{301}x");
    editor.set_text("a");
    editor.paste(&longer);
    assert_eq!(editor.text(), format!("a{emoji}"));
    assert_eq!(editor.events(), ["changed", "changed"]);
    editor.shortcut("z");
    assert_eq!(editor.text(), "a");
    set_value(&mut editor, &longer);
    assert_eq!(editor.text(), format!("{emoji}e\u{301}"));
    assert_eq!(editor.events(), ["changed"; 4]);
}

#[gpui::test]
fn max_length_allows_long_preedit_and_truncates_only_its_commit(cx: &mut TestAppContext) {
    let mut editor = Editor::open(cx, |window, cx| TextInput::new(window, cx).max_length(2));
    editor.focus();
    editor.set_text("a");
    let longer = "👩🏽‍💻🇻🇳x";
    editor.ime_mark(longer);
    assert_eq!(editor.text(), format!("a{longer}"));
    assert!(
        editor
            .update(|input, window, cx| input.marked_text_range(window, cx))
            .is_some()
    );
    editor.ime_commit(longer);
    assert_eq!(editor.text(), "a👩🏽‍💻");
    assert_eq!(
        editor.update(|input, window, cx| input.marked_text_range(window, cx)),
        None
    );
    editor.shortcut("z");
    assert_eq!(editor.text(), "a");
}

#[gpui::test]
fn masked_input_hides_every_requested_range_but_preserves_utf16_selection(cx: &mut TestAppContext) {
    let mut editor = Editor::open(cx, |window, cx| TextInput::new(window, cx).masked(true));
    editor.focus();
    editor.set_text("a🚀e\u{301}");
    editor.keys("shift-left shift-left");
    assert_eq!(editor.selection(), 1..5);
    let mut exposed = Vec::new();
    for start in 0..=5 {
        for end in start..=5 {
            let range = start..end;
            let result = editor.update(|input, window, cx| {
                input.text_for_range(range.clone(), &mut None, window, cx)
            });
            if result.is_some_and(|text| !text.is_empty()) {
                exposed.push(range);
            }
        }
    }
    assert!(
        exposed.is_empty(),
        "password exposed for UTF-16 ranges {exposed:?}"
    );
}

#[gpui::test]
fn masked_input_does_not_change_until_ime_commit(cx: &mut TestAppContext) {
    let mut editor = Editor::open(cx, |window, cx| {
        TextInput::new(window, cx).masked(true).max_length(2)
    });
    editor.focus();
    editor.set_text("a");
    let before = editor.events();
    editor.ime_mark("🚀xy");
    let marked = editor.update(|input, window, cx| input.marked_text_range(window, cx));
    assert_eq!(
        (
            editor.text().as_str(),
            marked,
            editor.selection(),
            editor.events()
        ),
        ("a", None, 1..1, before)
    );

    editor.ime_commit("🚀");
    let marked = editor.update(|input, window, cx| input.marked_text_range(window, cx));
    assert_eq!(
        (editor.text().as_str(), marked, editor.selection()),
        ("a🚀", None, 3..3)
    );
    editor.shortcut("z");
    assert_eq!(editor.text(), "a");
}

fn ime_state(editor: &mut Editor<TextInput>) -> (String, Option<Range<usize>>, Vec<&'static str>) {
    let marked = editor.update(|input, window, cx| input.marked_text_range(window, cx));
    (editor.text(), marked, editor.events())
}

#[gpui::test]
fn masked_input_ignores_intermediate_ime_updates_and_emits_only_for_commit(
    cx: &mut TestAppContext,
) {
    let mut editor = Editor::open(cx, |window, cx| TextInput::new(window, cx).masked(true));
    editor.focus();
    editor.ime_mark("k");
    let first = ime_state(&mut editor);
    editor.ime_mark("か");
    let second = ime_state(&mut editor);
    editor.ime_commit("か");
    let committed = ime_state(&mut editor);
    assert_eq!(
        [first, second, committed],
        [
            (String::new(), None, vec![]),
            (String::new(), None, vec![]),
            ("か".into(), None, vec!["changed"])
        ]
    );
}

#[gpui::test]
fn masked_input_at_capacity_ignores_preedit_and_refuses_ime_commit(cx: &mut TestAppContext) {
    let mut editor = Editor::open(cx, |window, cx| {
        TextInput::new(window, cx).masked(true).max_length(1)
    });
    editor.focus();
    editor.set_text("a");
    let before = ime_state(&mut editor);
    editor.ime_mark("k");
    assert_eq!(ime_state(&mut editor), before);
    editor.ime_mark("か");
    assert_eq!(ime_state(&mut editor), before);
    editor.ime_commit("か");
    assert_eq!(ime_state(&mut editor), before);
}

#[gpui::test]
fn turning_on_a_mode_cancels_an_existing_composition(cx: &mut TestAppContext) {
    type EnableMode = fn(&mut TextInput, bool, &mut gpui::Context<TextInput>);
    let modes: [(&str, EnableMode, bool); 3] = [
        ("disabled", TextInput::set_disabled, true),
        ("read-only", TextInput::set_read_only, true),
        ("masked", TextInput::set_masked, false),
    ];
    let mut failures = Vec::new();
    for (mode, enable, refuses_commit) in modes {
        let mut editor = Editor::open(cx, |window, cx| TextInput::new(window, cx).max_length(2));
        editor.focus();
        editor.set_text("a");
        editor.ime_mark("xyz");
        assert_eq!(editor.text(), "axyz", "{mode}");
        assert_eq!(
            editor.update(|input, window, cx| input.marked_text_range(window, cx)),
            Some(1..4),
            "{mode}"
        );

        editor.update(|input, _, cx| enable(input, true, cx));
        let text_restored = editor.text() == "a";
        let marked_cleared = editor
            .update(|input, window, cx| input.marked_text_range(window, cx))
            .is_none();
        let commit_ignored = if refuses_commit {
            let before_commit = editor.text();
            editor.ime_commit("q");
            editor.text() == before_commit
        } else {
            true
        };
        if !(text_restored && marked_cleared && commit_ignored) {
            failures.push((mode, text_restored, marked_cleared, commit_ignored));
        }
    }
    assert!(
        failures.is_empty(),
        "mode, text restored, mark cleared, late commit ignored: {failures:?}"
    );
}

#[gpui::test]
fn paste_limit_counts_graphemes_joining_both_replacement_edges(cx: &mut TestAppContext) {
    let mut editor = Editor::open(cx, |window, cx| TextInput::new(window, cx).max_length(1));
    editor.focus();

    for (initial, at_start, paste, expected) in [
        ("e", false, "\u{301}x", "e\u{301}"),
        ("\u{301}", true, "ex", "e\u{301}"),
        ("👩\u{200d}", false, "💻x", "👩\u{200d}💻"),
        ("\u{200d}💻", true, "👩x", "👩\u{200d}💻"),
    ] {
        editor.set_text(initial);
        if at_start {
            editor.update(|input, window, cx| input.set_selected_text_range(0..0, window, cx));
        }
        editor.paste(paste);
        assert_eq!(
            editor.text(),
            expected,
            "initial {initial:?}, paste {paste:?}"
        );
    }
}
