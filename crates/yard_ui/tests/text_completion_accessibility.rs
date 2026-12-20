//! Acceptance tests for inline text completion accessibility (`#85 text-completion`),
//! covering contract section 6 for both `TextInput` and `TextArea`.

use gpui::{
    AnyElement, App, AppContext, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, KeyUpEvent, Keystroke, ParentElement, Pixels, Render, Size, Styled,
    TestAppContext, VisualTestContext, Window,
    accesskit::{Node, NodeId, Role, TreeUpdate},
    div, px, size,
};
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};
use yard_ui::{
    CompletionItem, CompletionProvider, StaticCompletions, TextArea, TextInput,
    bind_text_area_keys, bind_text_input_keys, v_flex,
};

type ProviderOpt = Option<Rc<dyn CompletionProvider>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FieldKind {
    Input,
    Area,
}

impl FieldKind {
    const BOTH: [Self; 2] = [Self::Input, Self::Area];

    fn expected_role(self) -> Role {
        match self {
            Self::Input => Role::TextInput,
            Self::Area => Role::MultilineTextInput,
        }
    }
}

#[derive(Clone)]
enum FieldEntity {
    Input(Entity<TextInput>),
    Area(Entity<TextArea>),
}

impl FieldEntity {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self {
            Self::Input(entity) => entity.focus_handle(cx),
            Self::Area(entity) => entity.focus_handle(cx),
        }
    }

    fn render_element(&self) -> AnyElement {
        match self {
            Self::Input(entity) => entity.clone().into_any_element(),
            Self::Area(entity) => entity.clone().into_any_element(),
        }
    }
}

struct Host {
    root: FocusHandle,
    field: FieldEntity,
    outside: FocusHandle,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .relative()
            .track_focus(&self.root)
            .p(px(16.))
            .child(div().w(px(320.)).child(self.field.render_element()))
            .child(div().id("outside").track_focus(&self.outside).h(px(20.)))
            .child(yard_ui::render_menu_overlay(&self.root, window, cx))
    }
}

/// Pumps only frames GPUI scheduled itself without calling `window.refresh()`.
fn settle_scheduled(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    for _ in 0..16 {
        let ran = visual.update(|window, cx| window.simulate_next_frame(cx));
        visual.run_until_parked();
        if ran == 0 {
            break;
        }
    }
}

struct A11yFixture {
    kind: FieldKind,
    field: FieldEntity,
    outside: FocusHandle,
    visual: VisualTestContext,
}

impl A11yFixture {
    fn open(cx: &mut TestAppContext, kind: FieldKind, provider: ProviderOpt) -> Self {
        Self::open_sized(cx, kind, provider, size(px(640.), px(480.)), 4)
    }

    fn open_sized(
        cx: &mut TestAppContext,
        kind: FieldKind,
        provider: ProviderOpt,
        window_size: Size<Pixels>,
        area_rows: usize,
    ) -> Self {
        cx.update(|cx| {
            yard_ui::init(cx);
            bind_text_input_keys(cx);
            bind_text_area_keys(cx);
        });
        let window = cx.open_window(window_size, move |window, cx| {
            let root = cx.focus_handle();
            let field = match kind {
                FieldKind::Input => FieldEntity::Input(cx.new(|cx| {
                    let mut input = TextInput::new(window, cx).label("Message");
                    if let Some(provider) = provider {
                        input = input.completions(provider);
                    }
                    input
                })),
                FieldKind::Area => FieldEntity::Area(cx.new(|cx| {
                    let mut area = TextArea::new(window, cx).label("Message").rows(area_rows);
                    if let Some(provider) = provider {
                        area = area.completions(provider);
                    }
                    area
                })),
            };
            Host {
                root,
                field,
                outside: cx.focus_handle().tab_stop(true),
            }
        });
        let (field, outside) = window
            .read_with(cx, |host, _| (host.field.clone(), host.outside.clone()))
            .unwrap();
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        visual.update(|window, cx| {
            window.activate_window();
            field.focus_handle(cx).focus(window, cx);
            yard_ui::debug_enable_production_a11y(window, cx);
        });
        settle_scheduled(&mut visual);
        Self {
            kind,
            field,
            outside,
            visual,
        }
    }

    fn take_all_updates(&mut self) -> Vec<TreeUpdate> {
        self.visual
            .update(yard_ui::debug_take_production_a11y_updates)
    }

    fn take_latest_update(&mut self) -> TreeUpdate {
        self.take_all_updates()
            .pop()
            .expect("expected a live production accessibility update")
    }

    fn focus_outside(&mut self) {
        let outside = self.outside.clone();
        self.visual.update(|window, cx| outside.focus(window, cx));
        settle_scheduled(&mut self.visual);
    }

    fn type_text(&mut self, text: &str) {
        self.visual.simulate_input(text);
        settle_scheduled(&mut self.visual);
    }

    fn key(&mut self, key: &str) {
        let os = self.visual.read(|cx| cx.platform_info().os);
        let keystroke = Keystroke::parse_with_os(key, os)
            .unwrap()
            .with_simulated_ime();
        self.visual
            .update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
        self.visual.simulate_event(KeyUpEvent { keystroke });
        settle_scheduled(&mut self.visual);
    }

    fn assert_field_focused(&mut self) {
        let expected = self.visual.read(|cx| self.field.focus_handle(cx));
        let actual = self.visual.update(|window, cx| window.focused(cx));
        assert_eq!(
            actual,
            Some(expected),
            "{:?}: keyboard focus must stay on the text field",
            self.kind
        );
    }
}

fn node(tree: &TreeUpdate, id: NodeId) -> &Node {
    &tree
        .nodes
        .iter()
        .find(|(candidate, _)| *candidate == id)
        .unwrap_or_else(|| panic!("missing referenced accessibility node {id:?}"))
        .1
}

fn field_node(tree: &TreeUpdate, kind: FieldKind) -> (NodeId, &Node) {
    let expected = kind.expected_role();
    let matches: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == expected)
        .collect();
    assert_eq!(
        matches.len(),
        1,
        "{kind:?}: expected exactly one {expected:?} node, got {}",
        matches.len()
    );
    (matches[0].0, &matches[0].1)
}

fn field_runs_text(tree: &TreeUpdate, field: &Node) -> String {
    let runs: Vec<&Node> = field
        .children()
        .iter()
        .map(|id| node(tree, *id))
        .filter(|child| child.role() == Role::TextRun)
        .collect();
    assert!(
        !runs.is_empty(),
        "field must keep its TextRun children while completion is open or closed"
    );
    runs.into_iter()
        .map(|run| run.value().unwrap_or_default())
        .collect()
}

fn assert_closed_a11y(tree: &TreeUpdate, kind: FieldKind, expected_value: &str) -> NodeId {
    let (field_id, field) = field_node(tree, kind);
    assert_eq!(field.role(), kind.expected_role());
    assert_eq!(field.value(), Some(expected_value));
    assert_eq!(field_runs_text(tree, field), expected_value);
    assert_eq!(
        field.active_descendant(),
        None,
        "{kind:?}: active_descendant must be cleared when completion list is closed"
    );
    assert!(
        field.controls().is_empty(),
        "{kind:?}: controls must not reference a missing listbox when closed: {:?}",
        field.controls()
    );
    assert_ne!(
        field.is_expanded(),
        Some(true),
        "{kind:?}: field must not be marked expanded when list is closed"
    );
    assert!(
        !tree.nodes.iter().any(|(_, n)| n.role() == Role::ListBox),
        "{kind:?}: closed completion must publish no ListBox node"
    );
    assert!(
        !tree
            .nodes
            .iter()
            .any(|(_, n)| n.role() == Role::ListBoxOption),
        "{kind:?}: closed completion must publish no ListBoxOption node"
    );
    field_id
}

fn assert_open_a11y(
    tree: &TreeUpdate,
    kind: FieldKind,
    expected_value: &str,
    expected_labels: &[&str],
    expected_selected: usize,
) -> (NodeId, NodeId) {
    let (field_id, field) = field_node(tree, kind);
    assert_eq!(field.role(), kind.expected_role());
    assert_eq!(field.value(), Some(expected_value));
    assert_eq!(field_runs_text(tree, field), expected_value);

    let listboxes: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == Role::ListBox)
        .collect();
    assert_eq!(
        listboxes.len(),
        1,
        "{kind:?}: open completion must publish exactly one ListBox"
    );
    let (listbox_id, listbox) = (listboxes[0].0, &listboxes[0].1);
    assert_ne!(field_id, listbox_id);
    assert_eq!(
        listbox.size_of_set(),
        Some(expected_labels.len()),
        "{kind:?}: ListBox must report set size"
    );
    assert_eq!(
        listbox.children().len(),
        expected_labels.len(),
        "{kind:?}: ListBox children count must match set size"
    );
    assert!(
        field.controls().contains(&listbox_id),
        "{kind:?}: field controls ({:?}) must include ListBox id {listbox_id:?}",
        field.controls()
    );
    assert_eq!(
        field.is_expanded(),
        Some(true),
        "{kind:?}: field must be marked expanded while list is open"
    );

    let options: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == Role::ListBoxOption)
        .collect();
    assert_eq!(
        options.len(),
        expected_labels.len(),
        "{kind:?}: expected {} ListBoxOption nodes, got {}",
        expected_labels.len(),
        options.len()
    );

    let mut seen_ids = HashSet::new();
    for (position, (&child_id, &expected_label)) in listbox
        .children()
        .iter()
        .zip(expected_labels.iter())
        .enumerate()
    {
        assert!(
            seen_ids.insert(child_id),
            "{kind:?}: duplicate ListBoxOption node id at position {position}"
        );
        assert!(
            !field.children().contains(&child_id),
            "{kind:?}: ListBoxOption must belong to the ListBox, not the text field"
        );
        let option = node(tree, child_id);
        assert_eq!(option.role(), Role::ListBoxOption);
        assert_eq!(option.label(), Some(expected_label));
        assert_eq!(
            option.position_in_set(),
            Some(position),
            "{kind:?}: option {expected_label:?} must report position_in_set={position}"
        );
        if position == expected_selected {
            assert_eq!(
                option.is_selected(),
                Some(true),
                "{kind:?}: option {position} ({expected_label:?}) must be marked selected"
            );
        } else {
            assert_ne!(
                option.is_selected(),
                Some(true),
                "{kind:?}: unselected option {position} ({expected_label:?}) must not be marked selected"
            );
        }
    }

    let active_id = field
        .active_descendant()
        .expect("open completion must set field's active_descendant");
    let expected_active_id = listbox.children()[expected_selected];
    assert_eq!(
        active_id, expected_active_id,
        "{kind:?}: active_descendant must reference selected ListBoxOption {expected_selected}"
    );
    let active_option = node(tree, active_id);
    assert_eq!(active_option.role(), Role::ListBoxOption);
    assert_eq!(
        active_option.label(),
        Some(expected_labels[expected_selected])
    );
    assert_eq!(active_option.position_in_set(), Some(expected_selected));
    assert_eq!(active_option.is_selected(), Some(true));

    (field_id, active_id)
}

#[gpui::test]
fn open_navigation_filter_and_close_update_active_descendant_listbox_and_field_state(
    cx: &mut TestAppContext,
) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let items = vec![
            CompletionItem::new("ada", "Ada").detail("Engineer"),
            CompletionItem::new("alan", "Alan").detail("Research"),
            CompletionItem::new("grace", "Grace").detail("Compiler"),
        ];
        let provider: Rc<dyn CompletionProvider> = Rc::new(StaticCompletions::new('@', items));
        let mut f = A11yFixture::open(&mut app, kind, Some(provider));

        // 1. Closed initially: no listbox, no active descendant, role and empty value intact.
        let initial = f.take_latest_update();
        let field_id = assert_closed_a11y(&initial, kind, "");

        // 2. Open with "hi @": active descendant points to option 0 ("Ada") on the first frame.
        f.type_text("hi @");
        f.assert_field_focused();
        let opened = f.take_latest_update();
        let (open_field_id, opt_0) =
            assert_open_a11y(&opened, kind, "hi @", &["Ada", "Alan", "Grace"], 0);
        assert_eq!(open_field_id, field_id, "{kind:?}: field node id is stable");

        // 3. Down moves active descendant to option 1 ("Alan"), then 2 ("Grace"), then wraps to 0.
        f.key("down");
        f.assert_field_focused();
        let down_1 = f.take_latest_update();
        let (_, opt_1) = assert_open_a11y(&down_1, kind, "hi @", &["Ada", "Alan", "Grace"], 1);
        assert_ne!(opt_1, opt_0);

        f.key("down");
        let down_2 = f.take_latest_update();
        let (_, opt_2) = assert_open_a11y(&down_2, kind, "hi @", &["Ada", "Alan", "Grace"], 2);
        assert_ne!(opt_2, opt_1);

        f.key("down");
        let wrapped = f.take_latest_update();
        assert_open_a11y(&wrapped, kind, "hi @", &["Ada", "Alan", "Grace"], 0);

        f.key("up");
        let wrapped_up = f.take_latest_update();
        assert_open_a11y(&wrapped_up, kind, "hi @", &["Ada", "Alan", "Grace"], 2);

        // 4. Typing narrows the set, updates field value, and resets active descendant to 0.
        f.type_text("g");
        f.assert_field_focused();
        let narrowed = f.take_latest_update();
        assert_open_a11y(&narrowed, kind, "hi @g", &["Grace"], 0);

        // 5. Escape closes list and clears active descendant; field value & role stay intact.
        f.key("escape");
        f.assert_field_focused();
        let after_escape = f.take_latest_update();
        let closed_id = assert_closed_a11y(&after_escape, kind, "hi @g");
        assert_eq!(closed_id, field_id);

        // 6. Reopen with a new trigger and accept via Enter: active descendant cleared and value updated.
        f.type_text(" @a");
        let reopened = f.take_latest_update();
        assert_open_a11y(&reopened, kind, "hi @g @a", &["Ada", "Alan", "Grace"], 0);

        f.key("enter");
        f.assert_field_focused();
        let after_accept = f.take_latest_update();
        let accepted_id = assert_closed_a11y(&after_accept, kind, "hi @g @Ada ");
        assert_eq!(accepted_id, field_id);
    }
}

#[gpui::test]
fn long_list_publishes_all_options_positions_set_size_and_moves_active_descendant_past_eight(
    cx: &mut TestAppContext,
) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let owned_labels: Vec<String> = (0..12).map(|i| format!("user-{i:02}")).collect();
        let items: Vec<CompletionItem> = owned_labels
            .iter()
            .enumerate()
            .map(|(i, label)| CompletionItem::new(format!("id-{i}"), label.as_str()))
            .collect();
        let expected_refs: Vec<&str> = owned_labels.iter().map(String::as_str).collect();
        let provider: Rc<dyn CompletionProvider> = Rc::new(StaticCompletions::new('@', items));
        let mut f = A11yFixture::open(&mut app, kind, Some(provider));
        let _ = f.take_latest_update();

        f.type_text("@");
        let opened = f.take_latest_update();
        assert_open_a11y(&opened, kind, "@", &expected_refs, 0);

        for _ in 0..10 {
            f.key("down");
        }
        let scrolled = f.take_latest_update();
        assert_open_a11y(&scrolled, kind, "@", &expected_refs, 10);
    }
}

#[gpui::test]
fn fields_without_provider_publish_no_completion_accessibility_nodes(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let mut f = A11yFixture::open(&mut app, kind, None);
        let initial = f.take_latest_update();
        let field_id = assert_closed_a11y(&initial, kind, "");

        f.type_text("@ada");
        let after = f.take_latest_update();
        let after_id = assert_closed_a11y(&after, kind, "@ada");
        assert_eq!(after_id, field_id);
    }
}

// ---------------------------------------------------------------------------
// Review findings (#85 tests 2): Points 9d and 10
// ---------------------------------------------------------------------------

struct TwoFieldsHost {
    root: FocusHandle,
    first: FieldEntity,
    second: FieldEntity,
}

impl Render for TwoFieldsHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .relative()
            .track_focus(&self.root)
            .p(px(16.))
            .gap(px(12.))
            .child(div().w(px(320.)).child(self.first.render_element()))
            .child(div().w(px(320.)).child(self.second.render_element()))
            .child(yard_ui::render_menu_overlay(&self.root, window, cx))
    }
}

// Point 9: Two fields with lists in one window give different listbox and option node ids.
#[gpui::test]
fn two_fields_in_one_window_publish_distinct_listbox_and_option_node_ids(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        app.update(|cx| {
            yard_ui::init(cx);
            bind_text_input_keys(cx);
            bind_text_area_keys(cx);
        });
        let make_provider = || -> Rc<dyn CompletionProvider> {
            Rc::new(StaticCompletions::new(
                '@',
                vec![
                    CompletionItem::new("ada", "Ada").detail("Engineer"),
                    CompletionItem::new("alan", "Alan").detail("Research"),
                ],
            ))
        };
        let window = app.open_window(size(px(640.), px(480.)), move |window, cx| {
            let root = cx.focus_handle();
            let make_field = |label: &'static str, window: &mut Window, cx: &mut App| match kind {
                FieldKind::Input => FieldEntity::Input(cx.new(|cx| {
                    TextInput::new(window, cx)
                        .label(label)
                        .completions(make_provider())
                })),
                FieldKind::Area => FieldEntity::Area(cx.new(|cx| {
                    TextArea::new(window, cx)
                        .label(label)
                        .rows(2)
                        .completions(make_provider())
                })),
            };
            TwoFieldsHost {
                root,
                first: make_field("First", window, cx),
                second: make_field("Second", window, cx),
            }
        });
        let (first, second) = window
            .read_with(&app, |host, _| (host.first.clone(), host.second.clone()))
            .unwrap();
        let mut visual = VisualTestContext::from_window(window.into(), &app);
        visual.update(|window, cx| {
            window.activate_window();
            first.focus_handle(cx).focus(window, cx);
            yard_ui::debug_enable_production_a11y(window, cx);
        });
        settle_scheduled(&mut visual);
        let _ = visual.update(yard_ui::debug_take_production_a11y_updates);

        // Open list in first field.
        visual.simulate_input("@");
        settle_scheduled(&mut visual);
        let first_update = visual
            .update(yard_ui::debug_take_production_a11y_updates)
            .pop()
            .expect("first field open update");
        let (first_listbox_id, first_listbox) = first_update
            .nodes
            .iter()
            .find(|(_, n)| n.role() == Role::ListBox)
            .expect("first field ListBox");
        let first_options: HashSet<NodeId> = first_listbox.children().iter().copied().collect();
        assert_eq!(first_options.len(), 2);

        // Focus second field and open its list.
        visual.update(|window, cx| second.focus_handle(cx).focus(window, cx));
        settle_scheduled(&mut visual);
        visual.simulate_input("@");
        settle_scheduled(&mut visual);
        let second_update = visual
            .update(yard_ui::debug_take_production_a11y_updates)
            .pop()
            .expect("second field open update");
        let (second_listbox_id, second_listbox) = second_update
            .nodes
            .iter()
            .find(|(_, n)| n.role() == Role::ListBox)
            .expect("second field ListBox");
        let second_options: HashSet<NodeId> = second_listbox.children().iter().copied().collect();
        assert_eq!(second_options.len(), 2);

        assert_ne!(
            first_listbox_id, second_listbox_id,
            "{kind:?}: two fields in one window must publish distinct ListBox node ids"
        );
        assert!(
            first_options.is_disjoint(&second_options),
            "{kind:?}: two fields in one window must publish distinct ListBoxOption node ids: first={first_options:?}, second={second_options:?}"
        );
    }
}

// Point 10: Option node id changes when a different item is shown at the selected index.
#[gpui::test]
fn option_node_id_changes_when_different_item_replaces_selected_index(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let items = vec![
            CompletionItem::new("ada", "Ada").detail("Engineer"),
            CompletionItem::new("alan", "Alan").detail("Research"),
            CompletionItem::new("grace", "Grace").detail("Compiler"),
        ];
        let provider: Rc<dyn CompletionProvider> = Rc::new(StaticCompletions::new('@', items));
        let mut f = A11yFixture::open(&mut app, kind, Some(provider));
        let _ = f.take_all_updates();

        // '@' puts "Ada" at selected index 0.
        f.type_text("@");
        let open_all = f.take_latest_update();
        let (_, ada_active_id) =
            assert_open_a11y(&open_all, kind, "@", &["Ada", "Alan", "Grace"], 0);

        // Typing 'g' puts "Grace" at selected index 0: option node id must change so AT announces it.
        f.type_text("g");
        let filtered = f.take_latest_update();
        let (_, grace_active_id) = assert_open_a11y(&filtered, kind, "@g", &["Grace"], 0);
        assert_ne!(
            grace_active_id, ada_active_id,
            "{kind:?}: selected option node id must change when index 0 changes from Ada to Grace"
        );

        // Backspacing 'g' restores "Ada" at index 0: active_descendant must change again.
        f.key("backspace");
        let widened = f.take_latest_update();
        let (_, ada_again_id) = assert_open_a11y(&widened, kind, "@", &["Ada", "Alan", "Grace"], 0);
        assert_ne!(
            ada_again_id, grace_active_id,
            "{kind:?}: selected option node id must change when index 0 changes back from Grace to Ada"
        );
    }
}

// Point 10: An item's detail is published as the option's accessible description.
#[gpui::test]
fn item_detail_is_published_as_option_description(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let items = vec![
            CompletionItem::new("ada", "Ada").detail("Engineer"),
            CompletionItem::new("alan", "Alan").detail("Research"),
            CompletionItem::new("grace", "Grace"),
        ];
        let provider: Rc<dyn CompletionProvider> = Rc::new(StaticCompletions::new('@', items));
        let mut f = A11yFixture::open(&mut app, kind, Some(provider));
        let _ = f.take_all_updates();

        f.type_text("@");
        let opened = f.take_latest_update();
        assert_open_a11y(&opened, kind, "@", &["Ada", "Alan", "Grace"], 0);

        let (_, listbox) = opened
            .nodes
            .iter()
            .find(|(_, n)| n.role() == Role::ListBox)
            .expect("open ListBox");
        let expected_details = [Some("Engineer"), Some("Research"), None];
        for ((&option_id, expected_detail), label) in listbox
            .children()
            .iter()
            .zip(expected_details)
            .zip(["Ada", "Alan", "Grace"])
        {
            let option = node(&opened, option_id);
            assert_eq!(
                option.description(),
                expected_detail,
                "{kind:?}: option {label:?} description must match item.detail ({expected_detail:?}), got {:?}",
                option.description()
            );
        }
    }
}

fn prune_detached(live: &mut HashMap<NodeId, Node>, detached: Vec<NodeId>) {
    let mut stack = detached;
    while let Some(id) = stack.pop() {
        let still_referenced = live.values().any(|node| node.children().contains(&id));
        if !still_referenced && let Some(removed) = live.remove(&id) {
            stack.extend(removed.children().iter().copied());
        }
    }
}

fn validate_update_sequence(
    live: &mut HashMap<NodeId, Node>,
    field_id: NodeId,
    updates: Vec<TreeUpdate>,
    kind: FieldKind,
    phase: &str,
) -> TreeUpdate {
    assert!(
        !updates.is_empty(),
        "{kind:?} {phase}: expected at least one recorded TreeUpdate"
    );
    let mut last = None;
    for (step, update) in updates.into_iter().enumerate() {
        let update_ids: HashSet<NodeId> = update.nodes.iter().map(|(id, _)| *id).collect();
        assert_eq!(
            update_ids.len(),
            update.nodes.len(),
            "{kind:?} {phase} update #{step}: duplicate NodeId in single TreeUpdate"
        );

        let mut detached = Vec::new();
        for (id, next_node) in &update.nodes {
            if let Some(prev_node) = live.get(id) {
                for old_child in prev_node.children() {
                    if !next_node.children().contains(old_child) {
                        detached.push(*old_child);
                    }
                }
            }
        }
        for (id, node) in &update.nodes {
            live.insert(*id, node.clone());
        }
        prune_detached(live, detached);

        for (id, node) in &update.nodes {
            for child_id in node.children() {
                assert!(
                    live.contains_key(child_id),
                    "{kind:?} {phase} update #{step}: child {child_id:?} of {id:?} missing from tree"
                );
            }
            for ctrl_id in node.controls() {
                let controlled = live.get(ctrl_id).unwrap_or_else(|| {
                    panic!(
                        "{kind:?} {phase} update #{step}: controls references missing node {ctrl_id:?} (update ids: {update_ids:?})"
                    )
                });
                assert_eq!(
                    controlled.role(),
                    Role::ListBox,
                    "{kind:?} {phase} update #{step}: controlled node {ctrl_id:?} must be ListBox"
                );
            }
            if let Some(ad_id) = node.active_descendant() {
                let active = live.get(&ad_id).unwrap_or_else(|| {
                    panic!(
                        "{kind:?} {phase} update #{step}: active_descendant references missing node {ad_id:?} (update ids: {update_ids:?})"
                    )
                });
                assert_eq!(
                    active.role(),
                    Role::ListBoxOption,
                    "{kind:?} {phase} update #{step}: active_descendant {ad_id:?} must be ListBoxOption"
                );
                if *id == field_id {
                    assert!(
                        node.controls()
                            .iter()
                            .filter_map(|ctrl_id| live.get(ctrl_id))
                            .any(|lb| lb.children().contains(&ad_id)),
                        "{kind:?} {phase} update #{step}: active_descendant {ad_id:?} not in field's controlled ListBox"
                    );
                }
            }
        }
        last = Some(update);
    }
    last.expect("updates non-empty")
}

// Point 10: Every recorded TreeUpdate across open, selection move, and close has valid references.
#[gpui::test]
fn every_recorded_tree_update_has_valid_controls_and_active_descendant_references(
    cx: &mut TestAppContext,
) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let items = vec![
            CompletionItem::new("ada", "Ada").detail("Engineer"),
            CompletionItem::new("alan", "Alan").detail("Research"),
            CompletionItem::new("grace", "Grace").detail("Compiler"),
        ];
        let provider: Rc<dyn CompletionProvider> = Rc::new(StaticCompletions::new('@', items));
        let mut f = A11yFixture::open(&mut app, kind, Some(provider));

        let initial_updates = f.take_all_updates();
        assert!(!initial_updates.is_empty());
        let (field_id, _) = field_node(&initial_updates[0], kind);
        let mut live: HashMap<NodeId, Node> = HashMap::new();
        validate_update_sequence(&mut live, field_id, initial_updates, kind, "initial");

        // Open
        f.type_text("@");
        let opened =
            validate_update_sequence(&mut live, field_id, f.take_all_updates(), kind, "open");
        assert_open_a11y(&opened, kind, "@", &["Ada", "Alan", "Grace"], 0);

        // Selection moves
        f.key("down");
        let moved_down =
            validate_update_sequence(&mut live, field_id, f.take_all_updates(), kind, "down");
        assert_open_a11y(&moved_down, kind, "@", &["Ada", "Alan", "Grace"], 1);

        f.key("up");
        let moved_up =
            validate_update_sequence(&mut live, field_id, f.take_all_updates(), kind, "up");
        assert_open_a11y(&moved_up, kind, "@", &["Ada", "Alan", "Grace"], 0);

        // Narrow
        f.type_text("g");
        let narrowed =
            validate_update_sequence(&mut live, field_id, f.take_all_updates(), kind, "filter");
        assert_open_a11y(&narrowed, kind, "@g", &["Grace"], 0);

        // Close via escape
        f.key("escape");
        let closed_escape = validate_update_sequence(
            &mut live,
            field_id,
            f.take_all_updates(),
            kind,
            "close-escape",
        );
        assert_closed_a11y(&closed_escape, kind, "@g");
        assert!(
            !live
                .values()
                .any(|n| matches!(n.role(), Role::ListBox | Role::ListBoxOption)),
            "{kind:?}: live tree must not retain ListBox/ListBoxOption after escape"
        );

        // Reopen and close via enter
        f.type_text(" @");
        let reopened = validate_update_sequence(
            &mut live,
            field_id,
            f.take_all_updates(),
            kind,
            "reopen-for-enter",
        );
        assert_open_a11y(&reopened, kind, "@g @", &["Ada", "Alan", "Grace"], 0);

        f.key("enter");
        let closed_enter = validate_update_sequence(
            &mut live,
            field_id,
            f.take_all_updates(),
            kind,
            "close-enter",
        );
        assert_closed_a11y(&closed_enter, kind, "@g @Ada ");
        assert!(
            !live
                .values()
                .any(|n| matches!(n.role(), Role::ListBox | Role::ListBoxOption)),
            "{kind:?}: live tree must not retain ListBox/ListBoxOption after enter"
        );

        // Reopen and close via blur
        f.type_text("@");
        let reopened_blur = validate_update_sequence(
            &mut live,
            field_id,
            f.take_all_updates(),
            kind,
            "reopen-for-blur",
        );
        assert_open_a11y(
            &reopened_blur,
            kind,
            "@g @Ada @",
            &["Ada", "Alan", "Grace"],
            0,
        );

        f.focus_outside();
        let closed_blur = validate_update_sequence(
            &mut live,
            field_id,
            f.take_all_updates(),
            kind,
            "close-blur",
        );
        assert_closed_a11y(&closed_blur, kind, "@g @Ada @");
        assert!(
            !live
                .values()
                .any(|n| matches!(n.role(), Role::ListBox | Role::ListBoxOption)),
            "{kind:?}: live tree must not retain ListBox/ListBoxOption after blur"
        );
    }
}

// ---------------------------------------------------------------------------
// Re-review findings (#85 tests 3): Point 11
// ---------------------------------------------------------------------------

// Point 11: A window where the room on both sides is less than one row publishes no
// completion accessibility nodes (no ListBox, ListBoxOption, active_descendant, controls, expanded).
#[gpui::test]
fn tiny_window_with_less_than_one_row_publishes_no_completion_a11y_nodes(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let items = vec![
            CompletionItem::new("ada", "Ada").detail("Engineer"),
            CompletionItem::new("alan", "Alan").detail("Research"),
            CompletionItem::new("grace", "Grace").detail("Compiler"),
        ];
        let provider: Rc<dyn CompletionProvider> = Rc::new(StaticCompletions::new('@', items));
        let mut f =
            A11yFixture::open_sized(&mut app, kind, Some(provider), size(px(640.), px(56.)), 1);

        let initial = f.take_latest_update();
        let field_id = assert_closed_a11y(&initial, kind, "");

        f.type_text("@a");
        let latest = f.take_latest_update();
        let after_id = assert_closed_a11y(&latest, kind, "@a");
        assert_eq!(after_id, field_id);
        assert!(
            f.visual.debug_bounds("yard-completion-list").is_none(),
            "{kind:?}: list must not be drawn when room on both sides is less than one row"
        );
    }
}

// ---------------------------------------------------------------------------
// Last review findings (#85 tests 4): Point 5
// ---------------------------------------------------------------------------

struct NarrowHost {
    root: FocusHandle,
    field: FieldEntity,
}

impl Render for NarrowHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .relative()
            .track_focus(&self.root)
            .child(div().w(px(40.)).child(self.field.render_element()))
            .child(yard_ui::render_menu_overlay(&self.root, window, cx))
    }
}

// Point 5: A visible trigger in a window high enough for the popup but narrower than the
// popup's minimum plus its margins publishes no completion accessibility nodes (no controls,
// expanded, active_descendant, ListBox, or ListBoxOption).
#[gpui::test]
fn narrow_window_too_narrow_for_popup_publishes_no_completion_a11y_nodes(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        app.update(|cx| {
            yard_ui::init(cx);
            bind_text_input_keys(cx);
            bind_text_area_keys(cx);
        });
        let items = vec![
            CompletionItem::new("ada", "Ada").detail("Engineer"),
            CompletionItem::new("alan", "Alan").detail("Research"),
            CompletionItem::new("grace", "Grace").detail("Compiler"),
        ];
        let provider: Rc<dyn CompletionProvider> = Rc::new(StaticCompletions::new('@', items));
        let narrow_width = px(14.);
        let window = app.open_window(size(narrow_width, px(480.)), move |window, cx| {
            let root = cx.focus_handle();
            let field = match kind {
                FieldKind::Input => FieldEntity::Input(cx.new(|cx| {
                    TextInput::new(window, cx)
                        .label("Message")
                        .completions(provider)
                })),
                FieldKind::Area => FieldEntity::Area(cx.new(|cx| {
                    TextArea::new(window, cx)
                        .label("Message")
                        .rows(1)
                        .completions(provider)
                })),
            };
            NarrowHost { root, field }
        });
        let field = window
            .read_with(&app, |host, _| host.field.clone())
            .unwrap();
        let mut visual = VisualTestContext::from_window(window.into(), &app);
        visual.update(|window, cx| {
            window.activate_window();
            field.focus_handle(cx).focus(window, cx);
            yard_ui::debug_enable_production_a11y(window, cx);
        });
        settle_scheduled(&mut visual);

        let initial = visual
            .update(yard_ui::debug_take_production_a11y_updates)
            .pop()
            .expect("initial live accessibility update");
        let field_id = assert_closed_a11y(&initial, kind, "");

        visual.simulate_input("@a");
        settle_scheduled(&mut visual);
        let latest = visual
            .update(yard_ui::debug_take_production_a11y_updates)
            .pop()
            .expect("live accessibility update after typing @a");
        let after_id = assert_closed_a11y(&latest, kind, "@a");
        assert_eq!(after_id, field_id);
        assert!(
            visual.debug_bounds("yard-completion-list").is_none(),
            "{kind:?}: list must not be drawn when window ({narrow_width:?}) is too narrow for popup"
        );
    }
}
