#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;

use gpui::{
    AppContext, Entity, EntityInputHandler, Focusable, IntoElement, ParentElement, Styled,
    TestAppContext, VisualTestContext,
    accesskit::{Action, ActionData, Node, NodeId, TextPosition, TextSelection, TreeUpdate},
};
use std::{cell::Cell, rc::Rc};
use yard_ui::{TextInput, TextInputEvent};

struct Host(Entity<TextInput>);
impl gpui::Render for Host {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().w(gpui::px(500.)).child(self.0.clone())
    }
}
struct Fixture {
    input: Entity<TextInput>,
    visual: VisualTestContext,
    changed: Rc<Cell<usize>>,
    _subscription: gpui::Subscription,
}
impl Fixture {
    fn new(cx: &mut TestAppContext, text: &str, masked: bool) -> Self {
        cx.update(|cx| {
            yard_ui::init(cx);
            yard_ui::bind_text_input_keys(cx);
        });
        let window = cx.open_window(gpui::size(gpui::px(600.), gpui::px(180.)), |window, cx| {
            Host(cx.new(|cx| TextInput::new(window, cx).label("Name").masked(masked)))
        });
        let input = window
            .root(cx)
            .unwrap()
            .read_with(cx, |host, _| host.0.clone());
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        let changed = Rc::new(Cell::new(0));
        let events = changed.clone();
        let subscription = visual.update(|window, cx| {
            let subscription = cx.subscribe(&input, move |_, event: &TextInputEvent, _| {
                if matches!(event, TextInputEvent::Changed) {
                    events.set(events.get() + 1);
                }
            });
            input.update(cx, |input, cx| input.set_text(text, cx));
            window.focus(&input.focus_handle(cx), cx);
            subscription
        });
        let mut f = Self {
            input,
            visual,
            changed,
            _subscription: subscription,
        };
        f.visual.simulate_accessibility_activation();
        f.draw();
        f
    }
    fn draw(&mut self) {
        self.visual.update(|w, cx| {
            w.refresh();
            w.draw(cx).clear(cx);
        });
        self.visual.run_until_parked();
    }
    fn tree(&mut self) -> TreeUpdate {
        let full = self.visual.update(|w, _| a11y::last_tree(w));
        a11y::subtree(&full, full.focus)
    }
    fn keys(&mut self, keys: &str) {
        self.visual.simulate_keystrokes(keys);
        self.draw();
    }
    fn text(&self) -> String {
        self.input
            .read_with(&self.visual, |input, _| input.text().to_owned())
    }
    fn action(&mut self, action: Action, data: ActionData) {
        self.visual.update(|w, cx| {
            self.input.update(cx, |input, cx| {
                assert!(input.perform_a11y_action(action, Some(data), w, cx))
            })
        });
        self.draw();
    }
}
fn node(tree: &TreeUpdate, id: NodeId) -> &Node {
    &tree
        .nodes
        .iter()
        .find(|(candidate, _)| *candidate == id)
        .expect("referenced node")
        .1
}
fn run(tree: &TreeUpdate) -> (NodeId, &Node) {
    let parent = node(tree, tree.focus);
    let runs: Vec<_> = parent
        .children()
        .iter()
        .filter(|id| node(tree, **id).role() == gpui::Role::TextRun)
        .collect();
    assert_eq!(runs.len(), 1);
    let id = *runs[0];
    (id, node(tree, id))
}
fn selection(tree: &TreeUpdate) -> (usize, usize) {
    let (id, _) = run(tree);
    let selection = node(tree, tree.focus)
        .text_selection()
        .expect("parent selection");
    assert_eq!(selection.anchor.node, id);
    assert_eq!(selection.focus.node, id);
    (
        selection.anchor.character_index,
        selection.focus.character_index,
    )
}

fn long_grapheme() -> String {
    format!("a{}b", "\u{301}".repeat(200))
}

fn long_caret(cx: &mut TestAppContext, masked: bool) {
    let text = long_grapheme();
    let mut f = Fixture::new(cx, &text, masked);
    let tree = f.tree();
    let (_, run) = run(&tree);
    let end = run.character_lengths().len();
    assert_eq!(
        selection(&tree),
        (end, end),
        "caret uses published run slots"
    );
    assert_eq!(run.value(), Some(if masked { "••" } else { text.as_str() }));
}

fn long_roundtrip(cx: &mut TestAppContext, masked: bool) {
    let text = long_grapheme();
    let mut f = Fixture::new(cx, &text, masked);
    let tree = f.tree();
    let (id, child) = run(&tree);
    let end = child.character_lengths().len();
    let position = |index| TextPosition {
        node: id,
        character_index: index,
    };
    f.action(
        Action::SetTextSelection,
        ActionData::SetTextSelection(TextSelection {
            anchor: position(end),
            focus: position(end),
        }),
    );
    let selected = f.visual.update(|w, cx| {
        f.input.update(cx, |input, cx| {
            input.selected_text_range(false, w, cx).unwrap().range
        })
    });
    let utf16_end = text.encode_utf16().count();
    assert_eq!(selected, utf16_end..utf16_end);
    assert_eq!(selection(&f.tree()), (end, end));
    // The last slot is the final ASCII grapheme, even when the preceding
    // grapheme spans several u8-sized AccessKit character-length slots.
    f.action(
        Action::SetTextSelection,
        ActionData::SetTextSelection(TextSelection {
            anchor: position(end - 1),
            focus: position(end),
        }),
    );
    assert_eq!(selection(&f.tree()), (end - 1, end));
    let before = f.changed.get();
    f.action(Action::ReplaceSelectedText, ActionData::Value("z".into()));
    assert_eq!(f.text(), format!("{}z", &text[..text.len() - 1]));
    assert_eq!(f.changed.get(), before + 1);
    f.visual.dispatch_action(yard_ui::text_input::Undo);
    f.draw();
    assert_eq!(f.text(), text);
    assert_eq!(selection(&f.tree()), (end - 1, end));
    if masked {
        assert!(!format!("{:?}", f.tree()).contains('\u{301}'));
    }
}

#[gpui::test]
fn long_grapheme_caret_uses_final_run_slot(cx: &mut TestAppContext) {
    long_caret(cx, false);
}
#[gpui::test]
fn masked_long_grapheme_caret_uses_final_run_slot(cx: &mut TestAppContext) {
    long_caret(cx, true);
}
#[gpui::test]
fn long_grapheme_final_boundary_and_replacement_roundtrip(cx: &mut TestAppContext) {
    long_roundtrip(cx, false);
}
#[gpui::test]
fn masked_long_grapheme_final_boundary_and_replacement_roundtrip(cx: &mut TestAppContext) {
    long_roundtrip(cx, true);
}

#[gpui::test]
fn shaped_run_and_grapheme_selection_cover_ascii_combining_vietnamese_emoji_and_empty(
    cx: &mut TestAppContext,
) {
    for (text, lengths) in [
        ("abc", vec![1, 1, 1]),
        ("Vie\u{302}\u{323}t", vec![1, 1, 5, 1]),
        ("a👩🏽‍💻b", vec![1, 15, 1]),
        ("", vec![]),
    ] {
        let mut app = cx.new_app();
        let mut f = Fixture::new(&mut app, text, false);
        let tree = f.tree();
        assert!(node(&tree, tree.focus).supports_action(Action::SetTextSelection));
        assert!(node(&tree, tree.focus).supports_action(Action::ReplaceSelectedText));
        let (_, child) = run(&tree);
        assert_eq!(child.value(), Some(text));
        assert_eq!(child.character_lengths(), lengths);
        assert_eq!(
            child.character_positions().unwrap_or_default().len(),
            lengths.len()
        );
        assert_eq!(
            child.character_widths().unwrap_or_default().len(),
            lengths.len()
        );
        assert!(
            child
                .character_positions()
                .unwrap_or_default()
                .iter()
                .all(|v| v.is_finite())
        );
        assert!(
            child
                .character_widths()
                .unwrap_or_default()
                .iter()
                .all(|v| v.is_finite() && *v >= 0.)
        );
        assert!(
            child
                .character_positions()
                .unwrap_or_default()
                .windows(2)
                .all(|p| p[0] <= p[1])
        );
        // Compare geometry to the shaped input's native range geometry, not fabricated constants.
        let mut byte = 0;
        let mut first_x = None;
        for (i, length) in lengths.iter().enumerate() {
            let end = byte + usize::from(*length);
            let utf16_start = text[..byte].encode_utf16().count();
            let utf16_end = text[..end].encode_utf16().count();
            let bounds = f
                .visual
                .update(|w, cx| {
                    f.input.update(cx, |input, cx| {
                        input.bounds_for_range(
                            utf16_start..utf16_end,
                            gpui::Bounds::new(
                                gpui::point(gpui::px(0.), gpui::px(0.)),
                                gpui::size(gpui::px(500.), gpui::px(30.)),
                            ),
                            w,
                            cx,
                        )
                    })
                })
                .unwrap();
            let first_x = *first_x.get_or_insert(f32::from(bounds.origin.x));
            let positions = child.character_positions().unwrap_or_default();
            assert!(
                (positions[i] - positions[0] - (f32::from(bounds.origin.x) - first_x)).abs() < 0.01
            );
            assert!(
                (child.character_widths().unwrap_or_default()[i].max(1.)
                    - f32::from(bounds.size.width))
                .abs()
                    < 0.01
            );
            byte = end;
        }
        assert_eq!(selection(&tree), (lengths.len(), lengths.len()));
        for index in (0..lengths.len()).rev() {
            f.keys("left");
            assert_eq!(selection(&f.tree()), (index, index));
        }
        if !lengths.is_empty() {
            f.keys("shift-right");
            assert_eq!(selection(&f.tree()), (0, 1));
        }
        // Every grapheme boundary maps back to the input's UTF-16 API.
        for index in 0..=lengths.len() {
            let tree = f.tree();
            let (id, _) = run(&tree);
            let pos = TextPosition {
                node: id,
                character_index: index,
            };
            f.action(
                Action::SetTextSelection,
                ActionData::SetTextSelection(TextSelection {
                    anchor: pos,
                    focus: pos,
                }),
            );
            let utf16 = text[..lengths[..index].iter().map(|v| usize::from(*v)).sum()]
                .encode_utf16()
                .count();
            let actual = f.visual.update(|w, cx| {
                f.input.update(cx, |input, cx| {
                    input.selected_text_range(false, w, cx).unwrap().range
                })
            });
            assert_eq!(actual, utf16..utf16);
        }
    }
}

#[gpui::test]
fn accessibility_selection_and_replacement_share_keyboard_changes_and_undo(
    cx: &mut TestAppContext,
) {
    let mut f = Fixture::new(cx, "a👩🏽‍💻b", false);
    let before = f.changed.get();
    let tree = f.tree();
    let (id, _) = run(&tree);
    let anchor = TextPosition {
        node: id,
        character_index: 1,
    };
    let focus = TextPosition {
        node: id,
        character_index: 2,
    };
    f.action(
        Action::SetTextSelection,
        ActionData::SetTextSelection(TextSelection { anchor, focus }),
    );
    assert_eq!(selection(&f.tree()), (1, 2));
    assert_eq!(f.changed.get(), before);
    f.action(
        Action::ReplaceSelectedText,
        ActionData::Value("Việt".into()),
    );
    assert_eq!(f.text(), "aViệtb");
    assert_eq!(f.changed.get(), before + 1);
    f.visual.dispatch_action(yard_ui::text_input::Undo);
    f.draw();
    assert_eq!(f.text(), "a👩🏽‍💻b");
    assert_eq!(selection(&f.tree()), (1, 2));
    f.visual.simulate_input("Việt");
    f.draw();
    assert_eq!(f.text(), "aViệtb");
    f.visual.dispatch_action(yard_ui::text_input::Undo);
    f.draw();
    assert_eq!(f.text(), "a👩🏽‍💻b");
    // SetValue remains available and undoable.
    f.action(Action::SetValue, ActionData::Value("replacement".into()));
    assert_eq!(f.text(), "replacement");
    f.visual.dispatch_action(yard_ui::text_input::Undo);
    f.draw();
    assert_eq!(f.text(), "a👩🏽‍💻b");
}

#[gpui::test]
fn password_runs_and_all_node_strings_hide_real_text_while_allowing_replacement(
    cx: &mut TestAppContext,
) {
    let secret = "private-e\u{301}-👩🏽‍💻";
    let mut f = Fixture::new(cx, secret, true);
    let tree = f.tree();
    let (_, child) = run(&tree);
    assert_eq!(child.value(), Some("•••••••••••"));
    assert_eq!(node(&tree, tree.focus).value(), child.value());
    for (_, n) in &tree.nodes {
        for value in [n.value(), n.label(), n.description(), n.placeholder()]
            .into_iter()
            .flatten()
        {
            assert!(!value.contains("private"));
            assert!(!value.contains("👩"));
            assert!(!value.contains("e\u{301}"));
        }
    }
    let (id, _) = run(&tree);
    let pos = TextPosition {
        node: id,
        character_index: 0,
    };
    f.action(
        Action::SetTextSelection,
        ActionData::SetTextSelection(TextSelection {
            anchor: pos,
            focus: pos,
        }),
    );
    f.action(Action::ReplaceSelectedText, ActionData::Value("x".into()));
    assert_eq!(f.text(), format!("x{secret}"));
    assert!(!format!("{:?}", f.tree()).contains(secret));
}

#[gpui::test]
fn ime_run_contains_only_committed_text_and_caret_at_composition_start(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, "ab", false);
    f.keys("left");
    f.visual.update(|w, cx| {
        f.input.update(cx, |input, cx| {
            input.replace_and_mark_text_in_range(None, "PREEDIT_SECRET", None, w, cx)
        })
    });
    f.draw();
    let tree = f.tree();
    assert_eq!(run(&tree).1.value(), Some("ab"));
    assert_eq!(node(&tree, tree.focus).value(), Some("ab"));
    assert_eq!(selection(&tree), (1, 1));
    assert!(!format!("{tree:?}").contains("PREEDIT_SECRET"));
}

#[gpui::test]
fn accessibility_replacement_obeys_the_same_input_limit_as_typing(cx: &mut TestAppContext) {
    let mut a11y_app = cx.new_app();
    let mut a11y = Fixture::new(&mut a11y_app, "", false);
    a11y.input.update(&mut a11y.visual, |input, cx| {
        input.set_max_length(Some(2), cx)
    });
    a11y.draw();
    let before = a11y.changed.get();
    a11y.action(
        Action::ReplaceSelectedText,
        ActionData::Value("e\u{301}👩🏽‍💻tail".into()),
    );
    assert_eq!(a11y.text(), "e\u{301}👩🏽‍💻");
    assert_eq!(a11y.changed.get(), before + 1);
    let mut keyboard_app = cx.new_app();
    let mut keyboard = Fixture::new(&mut keyboard_app, "", false);
    keyboard.input.update(&mut keyboard.visual, |input, cx| {
        input.set_max_length(Some(2), cx)
    });
    keyboard.visual.simulate_input("e\u{301}👩🏽‍💻tail");
    keyboard.draw();
    assert_eq!(a11y.text(), keyboard.text());
    a11y.visual.dispatch_action(yard_ui::text_input::Undo);
    a11y.draw();
    assert_eq!(a11y.text(), "");
}
