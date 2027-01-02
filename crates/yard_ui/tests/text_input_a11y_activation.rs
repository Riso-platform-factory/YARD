#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;

use gpui::{
    AppContext, Entity, EntityInputHandler, Focusable, IntoElement, ParentElement, Styled,
    TestAppContext, VisualTestContext,
    accesskit::{
        Action, ActionData, Live, Node, NodeId, Role, TextPosition, TextSelection, TreeUpdate,
    },
};
use std::rc::Rc;
use yard_ui::{CompletionItem, NumberField, StaticCompletions, TextInput};

struct InputHost(Entity<TextInput>);
impl gpui::Render for InputHost {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().w(gpui::px(500.)).child(self.0.clone())
    }
}

struct NumberHost(Entity<NumberField>);
impl gpui::Render for NumberHost {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().w(gpui::px(500.)).child(self.0.clone())
    }
}

struct InputFixture {
    input: Entity<TextInput>,
    visual: VisualTestContext,
}

impl InputFixture {
    fn new(
        cx: &mut TestAppContext,
        configure: impl FnOnce(TextInput, &mut gpui::Context<TextInput>) -> TextInput,
        text: &str,
    ) -> Self {
        cx.update(|cx| {
            yard_ui::init(cx);
            yard_ui::bind_text_input_keys(cx);
        });
        let window = cx.open_window(gpui::size(gpui::px(600.), gpui::px(240.)), |window, cx| {
            InputHost(cx.new(|cx| configure(TextInput::new(window, cx), cx)))
        });
        let input = window
            .root(cx)
            .expect("input host root")
            .read_with(cx, |host, _| host.0.clone());
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        visual.update(|window, cx| {
            window.activate_window();
            input.update(cx, |input, cx| input.set_text(text, cx));
            window.focus(&input.focus_handle(cx), cx);
        });
        Self { input, visual }
    }

    fn draw_without_a11y(&mut self) {
        self.visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            assert!(!window.is_a11y_active(), "accessibility must stay inactive");
            assert!(
                window.last_a11y_tree_update().is_none(),
                "inactive window must not publish an accessibility tree"
            );
        });
        self.visual.run_until_parked();
    }

    fn activate_and_draw_tree(&mut self) -> TreeUpdate {
        let full = a11y::draw_tree(&mut self.visual);
        a11y::subtree(&full, full.focus)
    }

    fn redraw_tree(&mut self) -> TreeUpdate {
        let full = a11y::draw_active_tree(&mut self.visual);
        a11y::subtree(&full, full.focus)
    }

    fn selection_utf16(&mut self) -> std::ops::Range<usize> {
        self.visual.update(|window, cx| {
            self.input.update(cx, |input, cx| {
                input
                    .selected_text_range(false, window, cx)
                    .expect("selected range")
                    .range
            })
        })
    }

    fn text(&self) -> String {
        self.input
            .read_with(&self.visual, |input, _| input.text().to_owned())
    }

    fn perform(&mut self, action: Action, data: ActionData) -> bool {
        self.visual.update(|window, cx| {
            self.input.update(cx, |input, cx| {
                input.perform_a11y_action(action, Some(data), window, cx)
            })
        })
    }
}

fn text_run(tree: &TreeUpdate) -> (NodeId, &Node) {
    let parent = a11y::node(tree, tree.focus);
    let runs: Vec<_> = parent
        .children()
        .iter()
        .copied()
        .filter(|id| a11y::node(tree, *id).role() == Role::TextRun)
        .collect();
    assert_eq!(runs.len(), 1, "expected one TextRun child");
    (runs[0], a11y::node(tree, runs[0]))
}

fn tree_selection(tree: &TreeUpdate) -> (usize, usize) {
    let (run_id, _) = text_run(tree);
    let selection = a11y::node(tree, tree.focus)
        .text_selection()
        .expect("field text selection");
    assert_eq!(selection.anchor.node, run_id);
    assert_eq!(selection.focus.node, run_id);
    (
        selection.anchor.character_index,
        selection.focus.character_index,
    )
}

fn set_selection_data(run_id: NodeId, anchor: usize, focus: usize) -> ActionData {
    ActionData::SetTextSelection(TextSelection {
        anchor: TextPosition {
            node: run_id,
            character_index: anchor,
        },
        focus: TextPosition {
            node: run_id,
            character_index: focus,
        },
    })
}

fn open_number_fixture(cx: &mut TestAppContext) -> (Entity<NumberField>, VisualTestContext) {
    cx.update(|cx| {
        yard_ui::init(cx);
        yard_ui::bind_text_input_keys(cx);
        yard_ui::bind_number_field_keys(cx);
    });
    let window = cx.open_window(gpui::size(gpui::px(600.), gpui::px(240.)), |window, cx| {
        NumberHost(cx.new(|cx| {
            NumberField::new(window, cx)
                .label("Count")
                .range(0., 100.)
                .step(1.)
                .value(42.)
        }))
    });
    let field = window
        .root(cx)
        .expect("number host root")
        .read_with(cx, |host, _| host.0.clone());
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| {
        window.activate_window();
        window.focus(&field.focus_handle(cx), cx);
        let input = field.read(cx).input().clone();
        input.update(cx, |input, cx| {
            input.set_selected_text_range(0..0, window, cx);
        });
    });
    (field, visual)
}

#[gpui::test]
fn inactive_field_refuses_guessed_run_selection_but_allows_value_edits(cx: &mut TestAppContext) {
    // Learn the run id produced by an identically constructed field with a screen reader on.
    let mut probe_app = cx.new_app();
    let mut probe = InputFixture::new(
        &mut probe_app,
        |input, _| input.label("Name"),
        "hello world",
    );
    let probe_tree = probe.activate_and_draw_tree();
    let (guessed_run_id, _) = text_run(&probe_tree);

    let mut app = cx.new_app();
    let mut f = InputFixture::new(&mut app, |input, _| input.label("Name"), "hello world");
    f.visual.update(|window, cx| {
        f.input.update(cx, |input, cx| {
            input.set_selected_text_range(0..0, window, cx);
        });
    });
    f.draw_without_a11y();

    let accepted = f.perform(
        Action::SetTextSelection,
        set_selection_data(guessed_run_id, 0, 5),
    );
    assert!(
        !accepted,
        "SetTextSelection must be refused when drawn without a screen reader"
    );
    assert_eq!(f.selection_utf16(), 0..0, "refused selection must stay put");

    assert!(f.perform(Action::ReplaceSelectedText, ActionData::Value("hi ".into())));
    assert_eq!(f.text(), "hi hello world");

    assert!(f.perform(Action::SetValue, ActionData::Value("replaced".into())));
    assert_eq!(f.text(), "replaced");

    // Confirm the guessed id matches the real run id once accessibility is activated.
    let tree = f.activate_and_draw_tree();
    let (actual_run_id, _) = text_run(&tree);
    assert_eq!(
        actual_run_id, guessed_run_id,
        "guessed run id must match the drawn run id"
    );
}

#[gpui::test]
fn activating_accessibility_publishes_field_status_and_open_completion(cx: &mut TestAppContext) {
    let provider = Rc::new(StaticCompletions::new(
        '@',
        vec![
            CompletionItem::new("alice", "Alice"),
            CompletionItem::new("alan", "Alan"),
        ],
    ));
    let mut f = InputFixture::new(
        cx,
        move |mut input, _| {
            input.set_accessible_status(Some("2 results".into()));
            input.label("Search").completions(provider)
        },
        "",
    );
    f.draw_without_a11y();
    f.visual.simulate_input("@al");
    f.draw_without_a11y();
    // Completion visibility flips during prepaint and requests a follow-up frame.
    f.draw_without_a11y();

    let tree = f.activate_and_draw_tree();
    let field_id = tree.focus;
    let field = a11y::node(&tree, field_id);
    assert_eq!(field.role(), Role::TextInput);
    assert_eq!(field.label(), Some("Search"));
    assert_eq!(field.value(), Some("@al"));

    let (_, run) = text_run(&tree);
    assert_eq!(run.value(), Some("@al"));
    assert_eq!(run.character_lengths(), &[1, 1, 1]);
    assert_eq!(tree_selection(&tree), (3, 3));

    let (_, status) = a11y::find_in(&tree, field_id, Role::Status, "2 results");
    assert_eq!(status.live(), Some(Live::Polite));

    assert_eq!(field.is_expanded(), Some(true));
    let controlled = field.controls();
    assert_eq!(controlled.len(), 1);
    let list_id = controlled[0];
    let list = a11y::node(&tree, list_id);
    assert_eq!(list.role(), Role::ListBox);
    assert_eq!(list.children().len(), 2);

    let (_, active) = a11y::active_descendant(&tree, field_id).expect("active completion option");
    assert_eq!(active.role(), Role::ListBoxOption);
    assert_eq!(active.label(), Some("Alice"));

    f.visual.simulate_keystrokes("down");
    let tree = f.redraw_tree();
    let (_, active) = a11y::active_descendant(&tree, tree.focus).expect("updated active option");
    assert_eq!(active.label(), Some("Alan"));
}

#[gpui::test]
fn activating_accessibility_publishes_selection_and_accepts_selection_action(
    cx: &mut TestAppContext,
) {
    let mut f = InputFixture::new(cx, |input, _| input.label("Name"), "alpha beta");
    f.visual.update(|window, cx| {
        f.input.update(cx, |input, cx| {
            input.set_selected_text_range(2..5, window, cx);
        });
    });
    f.draw_without_a11y();

    let tree = f.activate_and_draw_tree();
    let field = a11y::node(&tree, tree.focus);
    assert_eq!(field.role(), Role::TextInput);
    assert_eq!(field.label(), Some("Name"));
    assert_eq!(field.value(), Some("alpha beta"));
    let (run_id, run) = text_run(&tree);
    assert_eq!(run.value(), Some("alpha beta"));
    assert_eq!(tree_selection(&tree), (2, 5));

    assert!(f.perform(Action::SetTextSelection, set_selection_data(run_id, 6, 10)));
    assert_eq!(f.selection_utf16(), 6..10);
    let tree = f.redraw_tree();
    assert_eq!(tree_selection(&tree), (6, 10));
}

#[gpui::test]
fn selection_after_activation_acts_on_masked_field(cx: &mut TestAppContext) {
    let mut f = InputFixture::new(
        cx,
        |input, _| input.label("Password").masked(true),
        "secret",
    );
    f.draw_without_a11y();

    let tree = f.activate_and_draw_tree();
    let field = a11y::node(&tree, tree.focus);
    assert_eq!(field.role(), Role::PasswordInput);
    assert_eq!(field.label(), Some("Password"));
    assert_eq!(field.value(), Some("••••••"));
    let (run_id, run) = text_run(&tree);
    assert_eq!(run.value(), Some("••••••"));
    assert!(!format!("{tree:?}").contains("secret"));

    assert!(f.perform(Action::SetTextSelection, set_selection_data(run_id, 1, 4)));
    assert_eq!(f.selection_utf16(), 1..4);
    let tree = f.redraw_tree();
    assert_eq!(tree_selection(&tree), (1, 4));
    assert!(!format!("{tree:?}").contains("secret"));
}

#[gpui::test]
fn selection_after_activation_acts_on_composing_field(cx: &mut TestAppContext) {
    let mut f = InputFixture::new(cx, |input, _| input.label("Name"), "abcd");
    f.visual.update(|window, cx| {
        f.input.update(cx, |input, cx| {
            input.set_selected_text_range(2..2, window, cx);
            input.replace_and_mark_text_in_range(None, "PREEDIT", None, window, cx);
        });
    });
    f.draw_without_a11y();

    let tree = f.activate_and_draw_tree();
    let (run_id, run) = text_run(&tree);
    assert_eq!(run.value(), Some("abcd"));
    assert_eq!(tree_selection(&tree), (2, 2));
    assert!(!format!("{tree:?}").contains("PREEDIT"));

    assert!(f.perform(Action::SetTextSelection, set_selection_data(run_id, 1, 3)));
    let marked = f.visual.update(|window, cx| {
        f.input
            .update(cx, |input, cx| input.marked_text_range(window, cx))
    });
    assert_eq!(marked, None, "selection must cancel active composition");
    assert_eq!(f.text(), "abcd");
    assert_eq!(f.selection_utf16(), 1..3);
    let tree = f.redraw_tree();
    assert_eq!(tree_selection(&tree), (1, 3));
}

#[gpui::test]
fn number_field_inner_input_follows_accessibility_activation(cx: &mut TestAppContext) {
    let mut probe_app = cx.new_app();
    let (_, mut probe_visual) = open_number_fixture(&mut probe_app);
    let probe_full = a11y::draw_tree(&mut probe_visual);
    let probe_tree = a11y::subtree(&probe_full, probe_full.focus);
    let (guessed_run_id, _) = text_run(&probe_tree);

    let mut app = cx.new_app();
    let (field, mut visual) = open_number_fixture(&mut app);
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        assert!(!window.is_a11y_active(), "accessibility must stay inactive");
        assert!(
            window.last_a11y_tree_update().is_none(),
            "inactive window must not publish an accessibility tree"
        );
    });
    visual.run_until_parked();

    let input = field.read_with(&visual, |field, _| field.input().clone());
    let accepted = visual.update(|window, cx| {
        input.update(cx, |input, cx| {
            input.perform_a11y_action(
                Action::SetTextSelection,
                Some(set_selection_data(guessed_run_id, 0, 2)),
                window,
                cx,
            )
        })
    });
    assert!(
        !accepted,
        "number field input must refuse SetTextSelection when drawn without a screen reader"
    );
    let selection = visual.update(|window, cx| {
        input.update(cx, |input, cx| {
            input
                .selected_text_range(false, window, cx)
                .expect("selected range")
                .range
        })
    });
    assert_eq!(selection, 0..0);

    let full = a11y::draw_tree(&mut visual);
    let tree = a11y::subtree(&full, full.focus);
    let node = a11y::node(&tree, tree.focus);
    assert_eq!(node.role(), Role::SpinButton);
    assert_eq!(node.label(), Some("Count"));
    assert_eq!(node.value(), Some("42"));
    assert_eq!(node.numeric_value(), Some(42.));
    assert_eq!(node.min_numeric_value(), Some(0.));
    assert_eq!(node.max_numeric_value(), Some(100.));
    assert_eq!(node.numeric_value_step(), Some(1.));
    let (run_id, run) = text_run(&tree);
    assert_eq!(run_id, guessed_run_id);
    assert_eq!(run.value(), Some("42"));
    assert_eq!(tree_selection(&tree), (0, 0));

    let accepted = visual.update(|window, cx| {
        input.update(cx, |input, cx| {
            input.perform_a11y_action(
                Action::SetTextSelection,
                Some(set_selection_data(run_id, 0, 2)),
                window,
                cx,
            )
        })
    });
    assert!(accepted);
    let selection = visual.update(|window, cx| {
        input.update(cx, |input, cx| {
            input
                .selected_text_range(false, window, cx)
                .expect("selected range")
                .range
        })
    });
    assert_eq!(selection, 0..2);
    let full = a11y::draw_active_tree(&mut visual);
    let tree = a11y::subtree(&full, full.focus);
    assert_eq!(tree_selection(&tree), (0, 2));
}
