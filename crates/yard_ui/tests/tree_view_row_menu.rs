use gpui::{
    AnyElement, App, AppContext, Bounds, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, Modifiers, MouseButton, ParentElement, Pixels, Point, ScrollDelta, ScrollEvent,
    Styled, Subscription, TestAppContext, VisualTestContext, Window, accesskit::Role, div, point,
    px, size,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    rc::Rc,
    time::Duration,
};
use yard_ui::{
    ContextMenuExt, Menu, Reveal, TreeChildren, TreeLoader, TreeNode, TreeSelectionMode, TreeView,
    TreeViewEvent, close_window_overlay, render_menu_overlay, show_context_menu_for_element,
};

type TestNode = TreeNode<usize, &'static str>;
type TestTree = TreeView<usize, &'static str>;
type TreeEntity = Entity<TestTree>;
type Events = Rc<RefCell<Vec<TreeViewEvent<usize>>>>;

#[derive(Clone, Debug, PartialEq, Eq)]
struct BuilderCall {
    row: usize,
    rows: HashSet<usize>,
    focused: bool,
    active: Option<usize>,
    selected: HashSet<usize>,
}

type Calls = Rc<RefCell<Vec<BuilderCall>>>;

fn init(cx: &mut App) {
    yard_settings::init(cx);
    yard_i18n::init(cx);
    yard_ui::init(cx);
    yard_i18n::set_system_locale_for_tests(cx, Some("en"));
}

fn leaf(id: usize) -> TestNode {
    TreeNode {
        id,
        label: format!("Node {id}").into(),
        data: "",
        children: TreeChildren::Leaf,
    }
}

fn branch(id: usize, children: Vec<TestNode>) -> TestNode {
    TestNode {
        children: TreeChildren::Loaded(children),
        ..leaf(id)
    }
}

fn lazy(id: usize) -> TestNode {
    TestNode {
        children: TreeChildren::Lazy,
        ..leaf(id)
    }
}

fn static_selector(selector: &str) -> &'static str {
    thread_local! {
        static SELECTORS: RefCell<HashSet<&'static str>> = RefCell::new(HashSet::new());
    }
    SELECTORS.with(|cache| {
        if let Some(&existing) = cache.borrow().get(selector) {
            return existing;
        }
        let leaked: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        cache.borrow_mut().insert(leaked);
        leaked
    })
}

fn draw(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    visual.run_until_parked();
}

fn bounds(visual: &mut VisualTestContext, selector: &str) -> Bounds<Pixels> {
    visual
        .debug_bounds(static_selector(selector))
        .unwrap_or_else(|| panic!("missing debug bounds for {selector}"))
}

fn press_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = gpui::Keystroke::parse_with_os(key, os)
        .unwrap()
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(gpui::KeyUpEvent { keystroke });
    draw(visual);
}

fn open_via_a11y(visual: &mut VisualTestContext, tree: &TreeEntity) {
    visual.update(|window, cx| {
        let focus = tree.read(cx).focus_handle(cx);
        show_context_menu_for_element(&focus, window, cx);
    });
    draw(visual);
}

fn right_click_at(visual: &mut VisualTestContext, position: Point<Pixels>) {
    let modifiers = Modifiers::default();
    visual.simulate_mouse_move(position, None, modifiers);
    visual.simulate_mouse_down(position, MouseButton::Right, modifiers);
    visual.simulate_mouse_up(position, MouseButton::Right, modifiers);
    draw(visual);
}

#[cfg(target_os = "macos")]
fn ctrl_click_at(visual: &mut VisualTestContext, position: Point<Pixels>) {
    let modifiers = Modifiers {
        control: true,
        ..Modifiers::default()
    };
    visual.simulate_mouse_move(position, None, modifiers);
    visual.simulate_mouse_down(position, MouseButton::Left, modifiers);
    visual.simulate_mouse_up(position, MouseButton::Left, modifiers);
    draw(visual);
}

fn click_row(visual: &mut VisualTestContext, index: usize, modifiers: Modifiers) {
    let position = bounds(visual, &format!("tree/row/{index}")).center();
    visual.simulate_mouse_move(position, None, modifiers);
    visual.simulate_mouse_down(position, MouseButton::Left, modifiers);
    visual.simulate_mouse_up(position, MouseButton::Left, modifiers);
    draw(visual);
}

fn click_selector(visual: &mut VisualTestContext, selector: &'static str) {
    let position = bounds(visual, selector).center();
    let modifiers = Modifiers::default();
    visual.simulate_mouse_move(position, None, modifiers);
    visual.simulate_mouse_down(position, MouseButton::Left, modifiers);
    visual.simulate_mouse_up(position, MouseButton::Left, modifiers);
    draw(visual);
}

fn open_window(
    cx: &mut TestAppContext,
    width: f32,
    height: f32,
    content: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
) -> VisualTestContext {
    struct Page<F>(F);

    impl<F: Fn(&mut Window, &mut App) -> AnyElement + 'static> gpui::Render for Page<F> {
        fn render(
            &mut self,
            window: &mut Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            (self.0)(window, cx)
        }
    }

    let window = cx.open_window(size(px(width), px(height)), |_, _| Page(content));
    VisualTestContext::from_window(window.into(), cx)
}

fn show_tree(
    cx: &mut TestAppContext,
    tree: &TreeEntity,
    window_size: (f32, f32),
    viewport_size: (f32, f32),
    inset: (f32, f32),
) -> VisualTestContext {
    let root = cx.update(|cx| cx.focus_handle());
    let tree = tree.clone();
    open_window(cx, window_size.0, window_size.1, move |window, cx| {
        div()
            .size_full()
            .relative()
            .track_focus(&root)
            .child(
                div().pl(px(inset.0)).pt(px(inset.1)).child(
                    div()
                        .debug_selector(|| "TREE_VIEWPORT".into())
                        .w(px(viewport_size.0))
                        .h(px(viewport_size.1))
                        .flex_none()
                        .child(tree.clone()),
                ),
            )
            .child(render_menu_overlay(&root, window, cx))
            .into_any_element()
    })
}

fn show_tree_with_parent_menu(
    cx: &mut TestAppContext,
    tree: &TreeEntity,
    parent_calls: Rc<Cell<usize>>,
) -> VisualTestContext {
    let root = cx.update(|cx| cx.focus_handle());
    let tree = tree.clone();
    open_window(cx, 360., 320., move |window, cx| {
        let calls = parent_calls.clone();
        div()
            .size_full()
            .relative()
            .track_focus(&root)
            .child(
                div()
                    .id("tree-parent")
                    .debug_selector(|| "TREE_VIEWPORT".into())
                    .w(px(240.))
                    .h(px(220.))
                    .context_menu(move |menu, _, _| {
                        calls.set(calls.get() + 1);
                        menu.entry("Parent action", |_, _| {})
                    })
                    .child(tree.clone()),
            )
            .child(render_menu_overlay(&root, window, cx))
            .into_any_element()
    })
}

fn subscribe(cx: &mut TestAppContext, tree: &TreeEntity) -> (Events, Subscription) {
    cx.update(|cx| {
        let events: Events = Rc::default();
        let observed = events.clone();
        let subscription = cx.subscribe(tree, move |_, event: &TreeViewEvent<usize>, _| {
            observed.borrow_mut().push(event.clone());
        });
        (events, subscription)
    })
}

fn menu_items(visual: &mut VisualTestContext) -> Vec<(Role, Option<String>, bool)> {
    let (_, menu, items) = visual
        .update(|window, cx| Menu::a11y_nodes(window, cx))
        .expect("tree context menu should be open");
    assert_eq!(menu.role(), Role::Menu);
    items
        .into_iter()
        .map(|(_, node)| {
            (
                node.role(),
                node.label().map(str::to_owned),
                node.is_disabled(),
            )
        })
        .collect()
}

fn assert_menu_closed(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        assert!(
            Menu::a11y_nodes(window, cx).is_none(),
            "menu should stay closed"
        );
    });
    assert!(
        visual.debug_bounds("menu-surface").is_none(),
        "menu surface should not be rendered"
    );
}

fn assert_menu_at_pointer(visual: &mut VisualTestContext, pointer: Point<Pixels>) {
    let menu = bounds(visual, "menu-surface");
    assert!(
        (menu.left() - pointer.x).abs() <= px(8.),
        "pointer={pointer:?}, menu={menu:?}"
    );
    assert!(
        (menu.top() - pointer.y).abs() <= px(8.),
        "pointer={pointer:?}, menu={menu:?}"
    );
}

fn assert_menu_under_row(
    visual: &mut VisualTestContext,
    row: Bounds<Pixels>,
    viewport: Bounds<Pixels>,
) {
    let menu = bounds(visual, "menu-surface");
    assert!(
        (menu.top() - row.bottom()).abs() <= px(8.),
        "row={row:?}, menu={menu:?}"
    );
    assert!(
        menu.left() >= viewport.left() - px(1.) && menu.left() <= viewport.right() + px(1.),
        "menu left must stay inside tree width: viewport={viewport:?}, menu={menu:?}"
    );
    assert!(
        (menu.left() - row.left()).abs() <= px(8.),
        "row={row:?}, menu={menu:?}"
    );
}

fn is_focused(visual: &mut VisualTestContext, tree: &TreeEntity) -> bool {
    visual.update(|window, cx| tree.read(cx).focus_handle(cx).is_focused(window))
}

fn active_id(visual: &VisualTestContext, tree: &TreeEntity) -> Option<usize> {
    visual.read(|cx| tree.read(cx).active_id().copied())
}

fn selected_ids(visual: &VisualTestContext, tree: &TreeEntity) -> HashSet<usize> {
    visual.read(|cx| tree.read(cx).selected_ids().clone())
}

fn scroll_offset(visual: &VisualTestContext, tree: &TreeEntity) -> Point<Pixels> {
    visual.read(|cx| tree.read(cx).scroll_offset())
}

fn set_of(ids: impl IntoIterator<Item = usize>) -> HashSet<usize> {
    ids.into_iter().collect()
}

fn open_keys() -> &'static [&'static str] {
    if cfg!(target_os = "macos") {
        &["shift-f10"]
    } else {
        &["shift-f10", "menu"]
    }
}

fn tree_with_recording_menu(
    cx: &mut TestAppContext,
    roots: Vec<TestNode>,
    mode: TreeSelectionMode,
    loader: Option<TreeLoader<usize, &'static str>>,
) -> (TreeEntity, Calls, Events, Subscription) {
    let calls: Calls = Rc::default();
    let recorded = calls.clone();
    let tree = cx.update(|cx| {
        init(cx);
        cx.new(|cx| {
            let weak = cx.weak_entity();
            let tree = TreeView::new("tree", roots, cx)
                .unwrap()
                .with_selection_mode(mode)
                .with_row_menu(move |menu, target, window, cx| {
                    let entity = weak.upgrade().expect("tree still alive");
                    let snapshot = {
                        let tree = entity.read(cx);
                        BuilderCall {
                            row: target.row,
                            rows: target.rows.iter().copied().collect(),
                            focused: tree.focus_handle(cx).is_focused(window),
                            active: tree.active_id().copied(),
                            selected: tree.selected_ids().clone(),
                        }
                    };
                    recorded.borrow_mut().push(snapshot);
                    assert!(
                        Menu::a11y_nodes(window, cx).is_none(),
                        "tree passes an empty menu before opening"
                    );
                    menu.entry("Rename", |_, _| {}).entry("Remove", |_, _| {})
                });
            match loader {
                Some(loader) => tree.with_loader(loader),
                None => tree,
            }
        })
    });
    let (events, sub) = subscribe(cx, &tree);
    (tree, calls, events, sub)
}

fn scripted_loader(
    replies: impl IntoIterator<Item = (Duration, Result<Vec<TestNode>, gpui::SharedString>)>,
) -> TreeLoader<usize, &'static str> {
    let replies = RefCell::new(
        replies
            .into_iter()
            .collect::<std::collections::VecDeque<_>>(),
    );
    Rc::new(move |_, cx| {
        let (delay, result) = replies.borrow_mut().pop_front().expect("unexpected load");
        let timer = cx.background_executor().timer(delay);
        cx.spawn(async move |_| {
            timer.await;
            result
        })
    })
}

fn advance(cx: &TestAppContext, visual: &mut VisualTestContext, duration: Duration) {
    cx.executor().advance_clock(duration);
    draw(visual);
}

#[gpui::test]
fn pointer_right_click_opens_menu_at_pointer_focuses_and_updates_active_and_selection(
    cx: &mut TestAppContext,
) {
    let (tree, calls, events, _sub) = tree_with_recording_menu(
        cx,
        vec![branch(1, vec![leaf(11)]), leaf(2), leaf(3)],
        TreeSelectionMode::Multiple,
        None,
    );
    let mut visual = show_tree(cx, &tree, (380., 320.), (240., 220.), (20., 20.));
    draw(&mut visual);

    let pointer = bounds(&mut visual, "tree/row/0").center();
    right_click_at(&mut visual, pointer);

    assert_eq!(
        menu_items(&mut visual),
        vec![
            (Role::MenuItem, Some("Rename".into()), false),
            (Role::MenuItem, Some("Remove".into()), false),
        ]
    );
    assert_menu_at_pointer(&mut visual, pointer);
    assert!(!is_focused(&mut visual, &tree));
    assert_eq!(active_id(&visual, &tree), Some(1));
    assert_eq!(selected_ids(&visual, &tree), set_of([1]));
    assert!(!visual.read(|cx| tree.read(cx).is_expanded(&1)));

    let recorded = calls.borrow();
    assert_eq!(
        recorded.as_slice(),
        &[BuilderCall {
            row: 1,
            rows: set_of([1]),
            focused: true,
            active: Some(1),
            selected: set_of([1]),
        }]
    );
    drop(recorded);
    assert!(
        events
            .borrow()
            .iter()
            .any(|event| matches!(event, TreeViewEvent::ActiveChanged { id: Some(1) }))
    );
    assert!(events.borrow().iter().any(|event| matches!(
        event,
        TreeViewEvent::SelectionChanged { selected_ids, active_id: Some(1) }
            if *selected_ids == set_of([1])
    )));
    assert!(!events.borrow().iter().any(|event| matches!(
        event,
        TreeViewEvent::ExpandedChanged { .. } | TreeViewEvent::Activated { .. }
    )));

    press_key(&mut visual, "escape");
    assert!(is_focused(&mut visual, &tree));

    #[cfg(target_os = "macos")]
    {
        calls.borrow_mut().clear();
        events.borrow_mut().clear();
        let leaf_pos = bounds(&mut visual, "tree/row/1").center();
        ctrl_click_at(&mut visual, leaf_pos);
        assert_eq!(
            menu_items(&mut visual),
            vec![
                (Role::MenuItem, Some("Rename".into()), false),
                (Role::MenuItem, Some("Remove".into()), false),
            ]
        );
        assert_menu_at_pointer(&mut visual, leaf_pos);
        assert_eq!(active_id(&visual, &tree), Some(2));
        assert_eq!(selected_ids(&visual, &tree), set_of([2]));
        assert_eq!(
            calls.borrow().as_slice(),
            &[BuilderCall {
                row: 2,
                rows: set_of([2]),
                focused: true,
                active: Some(2),
                selected: set_of([2]),
            }]
        );
        assert!(!events.borrow().iter().any(|event| matches!(
            event,
            TreeViewEvent::ExpandedChanged { .. } | TreeViewEvent::Activated { .. }
        )));
    }
}

#[gpui::test]
fn pointer_open_inside_and_outside_multi_selection_preserves_or_replaces(cx: &mut TestAppContext) {
    let (tree, calls, events, _sub) = tree_with_recording_menu(
        cx,
        vec![
            leaf(0),
            branch(1, vec![leaf(10)]),
            leaf(2),
            leaf(3),
            leaf(4),
        ],
        TreeSelectionMode::Multiple,
        None,
    );
    let mut visual = show_tree(cx, &tree, (380., 320.), (240., 220.), (20., 20.));
    draw(&mut visual);

    click_row(&mut visual, 0, Modifiers::default());
    click_row(
        &mut visual,
        2,
        Modifiers {
            shift: true,
            ..Modifiers::default()
        },
    );
    assert_eq!(selected_ids(&visual, &tree), set_of([0, 1, 2]));
    calls.borrow_mut().clear();
    events.borrow_mut().clear();

    // Right-click inside selection (branch row 1).
    let inside = bounds(&mut visual, "tree/row/1").center();
    right_click_at(&mut visual, inside);
    assert_eq!(active_id(&visual, &tree), Some(1));
    assert_eq!(selected_ids(&visual, &tree), set_of([0, 1, 2]));
    assert!(!visual.read(|cx| tree.read(cx).is_expanded(&1)));
    assert_eq!(
        calls.borrow().as_slice(),
        &[BuilderCall {
            row: 1,
            rows: set_of([0, 1, 2]),
            focused: true,
            active: Some(1),
            selected: set_of([0, 1, 2]),
        }]
    );
    assert!(
        !events
            .borrow()
            .iter()
            .any(|event| matches!(event, TreeViewEvent::SelectionChanged { .. })),
        "keeping the selection must not emit SelectionChanged"
    );
    assert!(
        events
            .borrow()
            .iter()
            .any(|event| matches!(event, TreeViewEvent::ActiveChanged { id: Some(1) }))
    );

    press_key(&mut visual, "escape");
    calls.borrow_mut().clear();
    events.borrow_mut().clear();

    // Right-click outside selection (row 4).
    let outside = bounds(&mut visual, "tree/row/4").center();
    right_click_at(&mut visual, outside);
    assert_eq!(active_id(&visual, &tree), Some(4));
    assert_eq!(selected_ids(&visual, &tree), set_of([4]));
    assert_eq!(
        calls.borrow().as_slice(),
        &[BuilderCall {
            row: 4,
            rows: set_of([4]),
            focused: true,
            active: Some(4),
            selected: set_of([4]),
        }]
    );
    assert!(events.borrow().iter().any(|event| matches!(
        event,
        TreeViewEvent::SelectionChanged { selected_ids, active_id: Some(4) }
            if *selected_ids == set_of([4])
    )));
}

#[gpui::test]
fn pointer_and_key_open_respect_each_tree_selection_mode(cx: &mut TestAppContext) {
    for mode in [
        TreeSelectionMode::None,
        TreeSelectionMode::Single,
        TreeSelectionMode::Multiple,
    ] {
        let mut app = cx.new_app();
        let (tree, calls, events, _sub) = tree_with_recording_menu(
            &mut app,
            vec![leaf(0), leaf(1), leaf(2), leaf(3)],
            mode,
            None,
        );
        let mut visual = show_tree(&mut app, &tree, (380., 320.), (240., 220.), (20., 20.));
        draw(&mut visual);

        if mode == TreeSelectionMode::Multiple {
            click_row(&mut visual, 0, Modifiers::default());
            click_row(
                &mut visual,
                1,
                Modifiers {
                    shift: true,
                    ..Modifiers::default()
                },
            );
        }
        calls.borrow_mut().clear();
        events.borrow_mut().clear();

        let pos = bounds(&mut visual, "tree/row/1").center();
        right_click_at(&mut visual, pos);
        let expected_selected = match mode {
            TreeSelectionMode::None => set_of([]),
            TreeSelectionMode::Single => set_of([1]),
            TreeSelectionMode::Multiple => set_of([0, 1]),
        };
        let expected_rows = match mode {
            TreeSelectionMode::Multiple => set_of([0, 1]),
            TreeSelectionMode::None | TreeSelectionMode::Single => set_of([1]),
        };
        assert_eq!(active_id(&visual, &tree), Some(1), "{mode:?}");
        assert_eq!(selected_ids(&visual, &tree), expected_selected, "{mode:?}");
        assert_eq!(
            calls.borrow().as_slice(),
            &[BuilderCall {
                row: 1,
                rows: expected_rows.clone(),
                focused: true,
                active: Some(1),
                selected: expected_selected.clone(),
            }],
            "{mode:?}"
        );
        if mode == TreeSelectionMode::None {
            assert!(
                !events
                    .borrow()
                    .iter()
                    .any(|event| matches!(event, TreeViewEvent::SelectionChanged { .. })),
                "TreeSelectionMode::None must never emit SelectionChanged"
            );
        }

        press_key(&mut visual, "escape");
        calls.borrow_mut().clear();

        // Move active to unselected row 3 without selecting it.
        visual.update(|_, cx| tree.update(cx, |tree, cx| tree.set_active(&3, Reveal::Keep, cx)));
        draw(&mut visual);
        for &key in open_keys() {
            calls.borrow_mut().clear();
            press_key(&mut visual, key);
            let expected_after_key = match mode {
                TreeSelectionMode::None => set_of([]),
                TreeSelectionMode::Single | TreeSelectionMode::Multiple => set_of([3]),
            };
            assert_eq!(
                selected_ids(&visual, &tree),
                expected_after_key,
                "{mode:?}/{key}"
            );
            assert_eq!(
                calls.borrow().as_slice(),
                &[BuilderCall {
                    row: 3,
                    rows: set_of([3]),
                    focused: true,
                    active: Some(3),
                    selected: expected_after_key,
                }],
                "{mode:?}/{key}"
            );
            press_key(&mut visual, "escape");
        }
    }
}

#[gpui::test]
fn pointer_open_does_not_scroll_or_toggle_or_activate(cx: &mut TestAppContext) {
    let mut roots: Vec<_> = (0..40).map(leaf).collect();
    roots[15] = branch(15, vec![leaf(100), leaf(101)]);
    let (tree, calls, events, _sub) =
        tree_with_recording_menu(cx, roots, TreeSelectionMode::Multiple, None);
    let mut visual = show_tree(cx, &tree, (380., 360.), (240., 120.), (20., 20.));
    draw(&mut visual);

    // Scroll by a fractional row so the top row is partially clipped.
    let viewport = bounds(&mut visual, "TREE_VIEWPORT");
    visual.simulate_event(ScrollEvent {
        position: viewport.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-346.))),
        ..Default::default()
    });
    draw(&mut visual);

    let offset_before = scroll_offset(&visual, &tree);
    let branch_bounds = bounds(&mut visual, "tree/row/15");
    right_click_at(&mut visual, branch_bounds.center());
    assert_eq!(scroll_offset(&visual, &tree), offset_before);
    assert!(!visual.read(|cx| tree.read(cx).is_expanded(&15)));
    assert_eq!(calls.borrow().len(), 1);
    assert!(!events.borrow().iter().any(|event| matches!(
        event,
        TreeViewEvent::ExpandedChanged { .. } | TreeViewEvent::Activated { .. }
    )));
    press_key(&mut visual, "escape");

    // Click the visible lower portion of the partially clipped top row.
    let top_visible_index = (0..40)
        .find(|&index| {
            visual
                .debug_bounds(static_selector(&format!("tree/row/{index}")))
                .is_some_and(|row| row.top() < viewport.top() && row.bottom() > viewport.top())
        })
        .expect("expected a partially clipped top row");
    let clipped = bounds(&mut visual, &format!("tree/row/{top_visible_index}"));
    let click_point = point(clipped.center().x, (viewport.top() + clipped.bottom()) / 2.);
    right_click_at(&mut visual, click_point);
    assert_eq!(scroll_offset(&visual, &tree), offset_before);
    assert_eq!(active_id(&visual, &tree), Some(top_visible_index));
}

#[gpui::test]
fn pointer_open_on_loading_error_and_empty_space_does_nothing(cx: &mut TestAppContext) {
    let loader = scripted_loader([
        (Duration::from_secs(60), Ok(vec![])),
        (Duration::from_secs(1), Err("load failed".into())),
    ]);
    let (tree, calls, events, _sub) = tree_with_recording_menu(
        cx,
        vec![leaf(0), lazy(1), lazy(2)],
        TreeSelectionMode::Multiple,
        Some(loader),
    );
    let mut visual = show_tree(cx, &tree, (380., 360.), (240., 240.), (20., 20.));
    draw(&mut visual);
    visual.update(|_, cx| {
        tree.update(cx, |tree, cx| {
            tree.expand(&1, cx);
            tree.expand(&2, cx);
        });
    });
    advance(cx, &mut visual, Duration::from_secs(1));

    // Visible rows: 0 (node 0), 1 (node 1), 2 (loading), 3 (node 2), 4 (error).
    click_row(&mut visual, 0, Modifiers::default());
    calls.borrow_mut().clear();
    events.borrow_mut().clear();

    let loading_pos = bounds(&mut visual, "tree/row/2").center();
    let error_pos = bounds(&mut visual, "tree/row/4").center();
    let viewport = bounds(&mut visual, "TREE_VIEWPORT");
    let empty_pos = point(viewport.center().x, viewport.bottom() - px(24.));

    for pos in [loading_pos, error_pos, empty_pos] {
        right_click_at(&mut visual, pos);
        assert_menu_closed(&mut visual);
        assert!(calls.borrow().is_empty());
        assert_eq!(active_id(&visual, &tree), Some(0));
        assert_eq!(selected_ids(&visual, &tree), set_of([0]));
        assert!(events.borrow().is_empty());
    }

    // Also test empty space in a completely empty tree.
    let mut empty_app = cx.new_app();
    let (empty_tree, empty_calls, empty_events, _sub2) =
        tree_with_recording_menu(&mut empty_app, vec![], TreeSelectionMode::Multiple, None);
    let mut empty_visual = show_tree(
        &mut empty_app,
        &empty_tree,
        (380., 320.),
        (240., 200.),
        (20., 20.),
    );
    draw(&mut empty_visual);
    let empty_viewport = bounds(&mut empty_visual, "TREE_VIEWPORT");
    right_click_at(&mut empty_visual, empty_viewport.center());
    assert_menu_closed(&mut empty_visual);
    assert!(empty_calls.borrow().is_empty());
    assert!(empty_events.borrow().is_empty());
}

#[gpui::test]
fn keyboard_and_a11y_open_menu_at_active_row_within_visible_width(cx: &mut TestAppContext) {
    let (tree, calls, _events, _sub) = tree_with_recording_menu(
        cx,
        vec![leaf(0), leaf(1), leaf(2), leaf(3)],
        TreeSelectionMode::Multiple,
        None,
    );
    let mut visual = show_tree(cx, &tree, (420., 360.), (240., 200.), (40., 20.));
    draw(&mut visual);

    click_row(&mut visual, 1, Modifiers::default());
    let viewport = bounds(&mut visual, "TREE_VIEWPORT");
    let row = bounds(&mut visual, "tree/row/1");

    for &key in open_keys() {
        calls.borrow_mut().clear();
        press_key(&mut visual, key);
        assert_eq!(
            menu_items(&mut visual),
            vec![
                (Role::MenuItem, Some("Rename".into()), false),
                (Role::MenuItem, Some("Remove".into()), false),
            ]
        );
        assert_menu_under_row(&mut visual, row, viewport);
        assert!(bounds(&mut visual, "menu-surface").right() <= viewport.right());
        assert_eq!(calls.borrow().len(), 1);
        assert_eq!(calls.borrow()[0].row, 1);
        assert_eq!(calls.borrow()[0].rows, set_of([1]));
        press_key(&mut visual, "escape");
        assert!(is_focused(&mut visual, &tree));
    }

    calls.borrow_mut().clear();
    open_via_a11y(&mut visual, &tree);
    assert_menu_under_row(&mut visual, row, viewport);
    assert!(bounds(&mut visual, "menu-surface").right() <= viewport.right());
    assert_eq!(calls.borrow().len(), 1);
    assert_eq!(calls.borrow()[0].row, 1);
    assert_eq!(calls.borrow()[0].rows, set_of([1]));
    press_key(&mut visual, "escape");
    assert!(is_focused(&mut visual, &tree));
}

#[gpui::test]
fn keyboard_open_reveals_active_row_scrolled_out_of_view_with_least_scroll(
    cx: &mut TestAppContext,
) {
    let (tree, calls, _events, _sub) = tree_with_recording_menu(
        cx,
        (0..60).map(leaf).collect(),
        TreeSelectionMode::Multiple,
        None,
    );
    // Viewport height 120px holds 5 rows of 24px; window has space below for the menu.
    let mut visual = show_tree(cx, &tree, (360., 360.), (240., 120.), (20., 20.));
    draw(&mut visual);
    let viewport = bounds(&mut visual, "TREE_VIEWPORT");

    // Active row above viewport.
    visual.update(|window, cx| {
        tree.read(cx).focus_handle(cx).focus(window, cx);
        tree.update(cx, |tree, cx| {
            tree.set_active(&5, Reveal::Keep, cx);
            tree.scroll_to_row(40, cx);
        });
    });
    draw(&mut visual);
    assert!(
        visual
            .debug_bounds("tree/row/5")
            .is_none_or(|row| row.bottom() <= viewport.top())
    );
    for &key in open_keys() {
        calls.borrow_mut().clear();
        press_key(&mut visual, key);
        let row = bounds(&mut visual, "tree/row/5");
        assert!(
            (row.top() - viewport.top()).abs() <= px(1.),
            "expected least scroll to top edge: row={row:?}, viewport={viewport:?}"
        );
        assert_menu_under_row(&mut visual, row, viewport);
        assert_eq!(calls.borrow()[0].row, 5);
        press_key(&mut visual, "escape");
        visual.update(|_, cx| tree.update(cx, |tree, cx| tree.scroll_to_row(40, cx)));
        draw(&mut visual);
    }

    // Active row below viewport, opened via accessibility action.
    visual.update(|_, cx| {
        tree.update(cx, |tree, cx| {
            tree.set_active(&40, Reveal::Keep, cx);
            tree.scroll_to_row(0, cx);
        });
    });
    draw(&mut visual);
    assert!(
        visual
            .debug_bounds("tree/row/40")
            .is_none_or(|row| row.top() >= viewport.bottom())
    );
    calls.borrow_mut().clear();
    open_via_a11y(&mut visual, &tree);
    let row = bounds(&mut visual, "tree/row/40");
    assert!(
        (row.bottom() - viewport.bottom()).abs() <= px(1.),
        "expected least scroll to bottom edge: row={row:?}, viewport={viewport:?}"
    );
    assert_menu_under_row(&mut visual, row, viewport);
    assert_eq!(calls.borrow()[0].row, 40);
    press_key(&mut visual, "escape");

    // Already visible active row must not move scroll offset.
    let offset_before = scroll_offset(&visual, &tree);
    press_key(&mut visual, "shift-f10");
    assert_eq!(scroll_offset(&visual, &tree), offset_before);
}

#[gpui::test]
fn keyboard_open_without_active_row_activates_first_row_and_skips_error_or_empty(
    cx: &mut TestAppContext,
) {
    // Non-empty tree with programmatic focus and no active row yet.
    let (tree, calls, _events, _sub) = tree_with_recording_menu(
        cx,
        vec![leaf(10), leaf(20)],
        TreeSelectionMode::Multiple,
        None,
    );
    let mut visual = show_tree(cx, &tree, (360., 320.), (240., 200.), (20., 20.));
    draw(&mut visual);
    visual.update(|window, cx| tree.read(cx).focus_handle(cx).focus(window, cx));
    draw(&mut visual);
    assert_eq!(active_id(&visual, &tree), None);

    press_key(&mut visual, "shift-f10");
    assert_eq!(active_id(&visual, &tree), Some(10));
    assert_eq!(selected_ids(&visual, &tree), set_of([10]));
    assert_eq!(calls.borrow().len(), 1);
    assert_eq!(calls.borrow()[0].row, 10);
    assert_eq!(calls.borrow()[0].rows, set_of([10]));
    let row = bounds(&mut visual, "tree/row/0");
    let viewport = bounds(&mut visual, "TREE_VIEWPORT");
    assert_menu_under_row(&mut visual, row, viewport);

    // Error row active: nothing opens and builder is not called.
    let mut err_app = cx.new_app();
    let loader = scripted_loader([(Duration::from_secs(1), Err("boom".into()))]);
    let (err_tree, err_calls, _events2, _sub2) = tree_with_recording_menu(
        &mut err_app,
        vec![lazy(1), leaf(2)],
        TreeSelectionMode::Multiple,
        Some(loader),
    );
    let mut err_visual = show_tree(
        &mut err_app,
        &err_tree,
        (360., 320.),
        (240., 200.),
        (20., 20.),
    );
    draw(&mut err_visual);
    err_visual.update(|window, cx| {
        err_tree.read(cx).focus_handle(cx).focus(window, cx);
        err_tree.update(cx, |tree, cx| tree.expand(&1, cx));
    });
    advance(&err_app, &mut err_visual, Duration::from_secs(1));
    press_key(&mut err_visual, "home");
    press_key(&mut err_visual, "down");
    assert_eq!(active_id(&err_visual, &err_tree), None);
    err_calls.borrow_mut().clear();

    for &key in open_keys() {
        press_key(&mut err_visual, key);
        assert_menu_closed(&mut err_visual);
        assert!(err_calls.borrow().is_empty());
    }
    open_via_a11y(&mut err_visual, &err_tree);
    assert_menu_closed(&mut err_visual);
    assert!(err_calls.borrow().is_empty());

    // Empty tree: nothing opens and builder is not called.
    let mut empty_app = cx.new_app();
    let (empty_tree, empty_calls, _events3, _sub3) =
        tree_with_recording_menu(&mut empty_app, vec![], TreeSelectionMode::Multiple, None);
    let mut empty_visual = show_tree(
        &mut empty_app,
        &empty_tree,
        (360., 320.),
        (240., 200.),
        (20., 20.),
    );
    draw(&mut empty_visual);
    empty_visual.update(|window, cx| empty_tree.read(cx).focus_handle(cx).focus(window, cx));
    draw(&mut empty_visual);
    for &key in open_keys() {
        press_key(&mut empty_visual, key);
        assert_menu_closed(&mut empty_visual);
        assert!(empty_calls.borrow().is_empty());
    }
    open_via_a11y(&mut empty_visual, &empty_tree);
    assert_menu_closed(&mut empty_visual);
    assert!(empty_calls.borrow().is_empty());
}

#[gpui::test]
fn builder_can_read_and_update_tree_and_runs_once_per_open(cx: &mut TestAppContext) {
    let run_count = Rc::new(Cell::new(0usize));
    let seen_expanded = Rc::new(RefCell::new(Vec::new()));
    let counter = run_count.clone();
    let seen = seen_expanded.clone();
    let tree = cx.update(|cx| {
        init(cx);
        cx.new(|cx| {
            let weak = cx.weak_entity();
            TreeView::new("tree", vec![branch(1, vec![leaf(11)]), leaf(2)], cx)
                .unwrap()
                .with_selection_mode(TreeSelectionMode::Multiple)
                .with_row_menu(move |menu, target, window, cx| {
                    let count = counter.get() + 1;
                    counter.set(count);
                    let entity = weak.upgrade().expect("tree still alive");
                    {
                        let tree = entity.read(cx);
                        assert!(tree.focus_handle(cx).is_focused(window));
                        assert_eq!(tree.active_id(), Some(&target.row));
                        assert_eq!(
                            tree.selected_ids(),
                            &target.rows.iter().copied().collect::<HashSet<_>>()
                        );
                        seen.borrow_mut().push(tree.is_expanded(&1));
                    }
                    if count == 1 {
                        entity.update(cx, |tree, cx| tree.expand(&target.row, cx));
                    }
                    menu.entry("Inspect", |_, _| {})
                })
        })
    });
    let mut visual = show_tree(cx, &tree, (360., 320.), (240., 220.), (20., 20.));
    draw(&mut visual);

    let position = bounds(&mut visual, "tree/row/0").center();
    right_click_at(&mut visual, position);
    assert_eq!(run_count.get(), 1);
    assert!(visual.read(|cx| tree.read(cx).is_expanded(&1)));
    assert_eq!(*seen_expanded.borrow(), vec![false]);

    press_key(&mut visual, "escape");
    press_key(&mut visual, "shift-f10");
    assert_eq!(run_count.get(), 2);
    assert_eq!(*seen_expanded.borrow(), vec![false, true]);
}

#[gpui::test]
fn builder_returning_empty_menu_opens_nothing(cx: &mut TestAppContext) {
    let calls: Calls = Rc::default();
    let recorded = calls.clone();
    let parent_calls = Rc::new(Cell::new(0usize));
    let tree = cx.update(|cx| {
        init(cx);
        cx.new(|cx| {
            let weak = cx.weak_entity();
            TreeView::new("tree", vec![leaf(0), leaf(1), leaf(2)], cx)
                .unwrap()
                .with_selection_mode(TreeSelectionMode::Multiple)
                .with_row_menu(move |menu, target, window, cx| {
                    let entity = weak.upgrade().expect("tree still alive");
                    let tree = entity.read(cx);
                    recorded.borrow_mut().push(BuilderCall {
                        row: target.row,
                        rows: target.rows.iter().copied().collect(),
                        focused: tree.focus_handle(cx).is_focused(window),
                        active: tree.active_id().copied(),
                        selected: tree.selected_ids().clone(),
                    });
                    menu
                })
        })
    });
    let mut visual = show_tree_with_parent_menu(cx, &tree, parent_calls.clone());
    draw(&mut visual);

    let position = bounds(&mut visual, "tree/row/1").center();
    right_click_at(&mut visual, position);
    assert_menu_closed(&mut visual);
    assert_eq!(parent_calls.get(), 0);
    assert!(is_focused(&mut visual, &tree));
    assert_eq!(active_id(&visual, &tree), Some(1));
    assert_eq!(selected_ids(&visual, &tree), set_of([1]));
    assert_eq!(calls.borrow().len(), 1);
    assert_eq!(calls.borrow()[0].row, 1);

    // Move active to unselected row 2 and open by key.
    press_key(&mut visual, "down");
    calls.borrow_mut().clear();
    press_key(&mut visual, "shift-f10");
    assert_menu_closed(&mut visual);
    assert_eq!(parent_calls.get(), 0);
    assert!(is_focused(&mut visual, &tree));
    assert_eq!(selected_ids(&visual, &tree), set_of([2]));
    assert_eq!(calls.borrow().len(), 1);
    assert_eq!(calls.borrow()[0].row, 2);

    calls.borrow_mut().clear();
    open_via_a11y(&mut visual, &tree);
    assert_menu_closed(&mut visual);
    assert_eq!(parent_calls.get(), 0);
    assert_eq!(calls.borrow().len(), 1);
}

#[gpui::test]
fn tree_without_hook_lets_context_menu_events_reach_parent(cx: &mut TestAppContext) {
    let parent_calls = Rc::new(Cell::new(0usize));
    let tree = cx.update(|cx| {
        init(cx);
        cx.new(|cx| {
            TreeView::new("tree", vec![leaf(0), leaf(1)], cx)
                .unwrap()
                .with_selection_mode(TreeSelectionMode::Multiple)
        })
    });
    let mut visual = show_tree_with_parent_menu(cx, &tree, parent_calls.clone());
    draw(&mut visual);

    let row_pos = bounds(&mut visual, "tree/row/1").center();
    right_click_at(&mut visual, row_pos);
    assert_eq!(
        menu_items(&mut visual),
        vec![(Role::MenuItem, Some("Parent action".into()), false)]
    );
    assert_eq!(parent_calls.get(), 1);
    assert_eq!(active_id(&visual, &tree), None);
    assert!(selected_ids(&visual, &tree).is_empty());
    press_key(&mut visual, "escape");

    #[cfg(target_os = "macos")]
    {
        ctrl_click_at(&mut visual, row_pos);
        assert_eq!(
            menu_items(&mut visual),
            vec![(Role::MenuItem, Some("Parent action".into()), false)]
        );
        assert_eq!(parent_calls.get(), 2);
        assert!(selected_ids(&visual, &tree).is_empty());
        press_key(&mut visual, "escape");
    }

    visual.update(|window, cx| tree.read(cx).focus_handle(cx).focus(window, cx));
    draw(&mut visual);
    for &key in open_keys() {
        let before = parent_calls.get();
        press_key(&mut visual, key);
        assert_eq!(
            menu_items(&mut visual),
            vec![(Role::MenuItem, Some("Parent action".into()), false)]
        );
        assert_eq!(parent_calls.get(), before + 1);
        press_key(&mut visual, "escape");
    }

    let before = parent_calls.get();
    open_via_a11y(&mut visual, &tree);
    assert_eq!(
        menu_items(&mut visual),
        vec![(Role::MenuItem, Some("Parent action".into()), false)]
    );
    assert_eq!(parent_calls.get(), before + 1);
}

#[gpui::test]
fn closing_menu_restores_focus_except_when_item_moves_focus(cx: &mut TestAppContext) {
    let other_focus: FocusHandle = cx.update(|cx| cx.focus_handle().tab_stop(true));
    let moved_target = other_focus.clone();
    let stayed_count = Rc::new(Cell::new(0usize));
    let moved_count = Rc::new(Cell::new(0usize));
    let stayed = stayed_count.clone();
    let moved = moved_count.clone();
    let tree = cx.update(|cx| {
        init(cx);
        cx.new(|cx| {
            TreeView::new("tree", vec![leaf(0), leaf(1)], cx)
                .unwrap()
                .with_selection_mode(TreeSelectionMode::Multiple)
                .with_row_menu(move |menu, _, _, _| {
                    let stayed = stayed.clone();
                    let moved = moved.clone();
                    let moved_target = moved_target.clone();
                    menu.entry("Stay", move |_, _| stayed.set(stayed.get() + 1))
                        .entry("Focus other", move |window, cx| {
                            moved.set(moved.get() + 1);
                            moved_target.focus(window, cx);
                        })
                })
        })
    });
    let root = cx.update(|cx| cx.focus_handle());
    let rendered_tree = tree.clone();
    let rendered_other = other_focus.clone();
    let mut visual = open_window(cx, 380., 320., move |window, cx| {
        div()
            .size_full()
            .relative()
            .track_focus(&root)
            .child(
                div()
                    .debug_selector(|| "TREE_VIEWPORT".into())
                    .w(px(240.))
                    .h(px(160.))
                    .child(rendered_tree.clone()),
            )
            .child(
                div()
                    .id("other-target")
                    .debug_selector(|| "OTHER_TARGET".into())
                    .h(px(24.))
                    .track_focus(&rendered_other),
            )
            .child(render_menu_overlay(&root, window, cx))
            .into_any_element()
    });
    draw(&mut visual);

    // Escape restores focus.
    let position = bounds(&mut visual, "tree/row/0").center();
    right_click_at(&mut visual, position);
    press_key(&mut visual, "escape");
    assert!(is_focused(&mut visual, &tree));

    // Tab restores focus.
    press_key(&mut visual, "shift-f10");
    press_key(&mut visual, "tab");
    assert!(is_focused(&mut visual, &tree));

    // Programmatic overlay close restores focus.
    press_key(&mut visual, "shift-f10");
    visual
        .update(|window, cx| close_window_overlay(window, cx, yard_ui::OverlayCloseReason::Escape));
    draw(&mut visual);
    assert!(is_focused(&mut visual, &tree));

    // Choosing an item that keeps focus restores focus to the tree.
    press_key(&mut visual, "shift-f10");
    click_selector(&mut visual, "menu-row-0");
    assert_eq!(stayed_count.get(), 1);
    assert!(is_focused(&mut visual, &tree));

    // Choosing an item that moves focus leaves the new target focused.
    press_key(&mut visual, "shift-f10");
    click_selector(&mut visual, "menu-row-1");
    assert_eq!(moved_count.get(), 1);
    assert!(visual.update(|window, _| other_focus.is_focused(window)));
    assert!(!is_focused(&mut visual, &tree));
}

#[gpui::test]
fn keyboard_open_places_menu_under_new_row_after_builder_expands_above(cx: &mut TestAppContext) {
    let run_count = Rc::new(Cell::new(0usize));
    let counter = run_count.clone();
    let tree = cx.update(|cx| {
        init(cx);
        cx.new(|cx| {
            let weak = cx.weak_entity();
            TreeView::new(
                "tree",
                vec![
                    branch(0, vec![leaf(10), leaf(11), leaf(12), leaf(13)]),
                    leaf(1),
                ],
                cx,
            )
            .unwrap()
            .with_selection_mode(TreeSelectionMode::Multiple)
            .with_row_menu(move |menu, _, _, cx| {
                let count = counter.get() + 1;
                counter.set(count);
                let entity = weak.upgrade().expect("tree still alive");
                entity.update(cx, |tree, cx| {
                    if count == 1 {
                        // Expanding branch 0 above active node 1 moves node 1 from row 1 to row 5.
                        tree.expand(&0, cx);
                    } else {
                        // Collapsing branch 0 moves node 1 back from row 5 to row 1.
                        tree.collapse(&0, cx);
                    }
                });
                menu.entry("Inspect", |_, _| {})
            })
        })
    });
    let mut visual = show_tree(cx, &tree, (360., 420.), (240., 240.), (20., 20.));
    draw(&mut visual);
    click_row(&mut visual, 1, Modifiers::default());
    let viewport = bounds(&mut visual, "TREE_VIEWPORT");
    let old_row = bounds(&mut visual, "tree/row/1");

    // Keyboard open: builder expands branch 0, pushing active node 1 down to row 5.
    press_key(&mut visual, "shift-f10");
    assert_eq!(run_count.get(), 1);
    assert_eq!(active_id(&visual, &tree), Some(1));
    assert_eq!(
        visual.read(|cx| tree.read(cx).visible_id_at(5).copied()),
        Some(1)
    );
    let moved_row = bounds(&mut visual, "tree/row/5");
    assert_ne!(moved_row.top(), old_row.top());
    assert_menu_under_row(&mut visual, moved_row, viewport);
    press_key(&mut visual, "escape");

    // Accessibility open: builder collapses branch 0, moving active node 1 back to row 1.
    open_via_a11y(&mut visual, &tree);
    assert_eq!(run_count.get(), 2);
    assert_eq!(active_id(&visual, &tree), Some(1));
    assert_eq!(
        visual.read(|cx| tree.read(cx).visible_id_at(1).copied()),
        Some(1)
    );
    let returned_row = bounds(&mut visual, "tree/row/1");
    assert_ne!(returned_row.top(), moved_row.top());
    assert_menu_under_row(&mut visual, returned_row, viewport);
}

#[gpui::test]
fn menu_open_keeps_anchor_inside_selection_and_moves_it_outside(cx: &mut TestAppContext) {
    let (tree, calls, _events, _sub) = tree_with_recording_menu(
        cx,
        (0..7).map(leaf).collect(),
        TreeSelectionMode::Multiple,
        None,
    );
    let mut visual = show_tree(cx, &tree, (360., 360.), (240., 240.), (20., 20.));
    draw(&mut visual);
    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };

    // Anchor at 1, extend selection to {1, 2, 3}.
    click_row(&mut visual, 1, Modifiers::default());
    click_row(&mut visual, 3, shift);
    assert_eq!(selected_ids(&visual, &tree), set_of([1, 2, 3]));

    // Pointer menu inside selection keeps the anchor at 1.
    let inside = bounds(&mut visual, "tree/row/2").center();
    right_click_at(&mut visual, inside);
    assert_eq!(calls.borrow().last().unwrap().row, 2);
    press_key(&mut visual, "escape");
    click_row(&mut visual, 4, shift);
    assert_eq!(selected_ids(&visual, &tree), set_of([1, 2, 3, 4]));

    // Pointer menu outside selection moves the anchor to 6.
    let outside = bounds(&mut visual, "tree/row/6").center();
    right_click_at(&mut visual, outside);
    assert_eq!(calls.borrow().last().unwrap().row, 6);
    press_key(&mut visual, "escape");
    click_row(&mut visual, 4, shift);
    assert_eq!(selected_ids(&visual, &tree), set_of([4, 5, 6]));

    // Keyboard menu inside selection keeps the anchor at 6.
    press_key(&mut visual, "down");
    press_key(&mut visual, "shift-f10");
    assert_eq!(calls.borrow().last().unwrap().row, 5);
    press_key(&mut visual, "escape");
    click_row(&mut visual, 3, shift);
    assert_eq!(selected_ids(&visual, &tree), set_of([3, 4, 5, 6]));
}

#[gpui::test]
fn builder_returning_only_header_or_separator_opens_nothing(cx: &mut TestAppContext) {
    for only_header in [true, false] {
        let mut app = cx.new_app();
        let calls: Calls = Rc::default();
        let recorded = calls.clone();
        let parent_calls = Rc::new(Cell::new(0usize));
        let tree = app.update(|cx| {
            init(cx);
            cx.new(|cx| {
                let weak = cx.weak_entity();
                TreeView::new("tree", vec![leaf(0), leaf(1), leaf(2)], cx)
                    .unwrap()
                    .with_selection_mode(TreeSelectionMode::Multiple)
                    .with_row_menu(move |menu, target, window, cx| {
                        let entity = weak.upgrade().expect("tree still alive");
                        let tree = entity.read(cx);
                        recorded.borrow_mut().push(BuilderCall {
                            row: target.row,
                            rows: target.rows.iter().copied().collect(),
                            focused: tree.focus_handle(cx).is_focused(window),
                            active: tree.active_id().copied(),
                            selected: tree.selected_ids().clone(),
                        });
                        if only_header {
                            menu.header("Heading")
                        } else {
                            menu.separator()
                        }
                    })
            })
        });
        let mut visual = show_tree_with_parent_menu(&mut app, &tree, parent_calls.clone());
        draw(&mut visual);

        let position = bounds(&mut visual, "tree/row/1").center();
        right_click_at(&mut visual, position);
        assert_menu_closed(&mut visual);
        assert_eq!(parent_calls.get(), 0, "only_header={only_header}");
        assert!(is_focused(&mut visual, &tree));
        assert_eq!(active_id(&visual, &tree), Some(1));
        assert_eq!(selected_ids(&visual, &tree), set_of([1]));
        assert_eq!(calls.borrow().len(), 1);

        press_key(&mut visual, "down");
        calls.borrow_mut().clear();
        press_key(&mut visual, "shift-f10");
        assert_menu_closed(&mut visual);
        assert_eq!(parent_calls.get(), 0, "only_header={only_header}");
        assert!(is_focused(&mut visual, &tree));
        assert_eq!(selected_ids(&visual, &tree), set_of([2]));
        assert_eq!(calls.borrow().len(), 1);
    }
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn macos_ctrl_click_on_chevron_and_retry_without_hook_opens_parent_menu_without_acting(
    cx: &mut TestAppContext,
) {
    let parent_calls = Rc::new(Cell::new(0usize));
    let load_count = Rc::new(Cell::new(0usize));
    let loads = load_count.clone();
    let loader: TreeLoader<usize, &'static str> = Rc::new(move |_, cx| {
        loads.set(loads.get() + 1);
        let timer = cx.background_executor().timer(Duration::from_secs(1));
        cx.spawn(async move |_| {
            timer.await;
            Err("load failed".into())
        })
    });
    let tree = cx.update(|cx| {
        init(cx);
        cx.new(|cx| {
            TreeView::new("tree", vec![branch(0, vec![leaf(10)]), lazy(1)], cx)
                .unwrap()
                .with_selection_mode(TreeSelectionMode::Multiple)
                .with_loader(loader)
        })
    });
    let mut visual = show_tree_with_parent_menu(cx, &tree, parent_calls.clone());
    draw(&mut visual);

    // Ctrl-click on a collapsed branch's chevron opens parent menu and leaves it collapsed.
    assert!(!visual.read(|cx| tree.read(cx).is_expanded(&0)));
    let chevron = bounds(&mut visual, "tree/disclosure/0").center();
    ctrl_click_at(&mut visual, chevron);
    assert_eq!(
        menu_items(&mut visual),
        vec![(Role::MenuItem, Some("Parent action".into()), false)]
    );
    assert_eq!(parent_calls.get(), 1);
    assert!(!visual.read(|cx| tree.read(cx).is_expanded(&0)));
    press_key(&mut visual, "escape");

    // Ctrl-click on an expanded branch's chevron opens parent menu and leaves it expanded.
    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&0, cx)));
    draw(&mut visual);
    let chevron = bounds(&mut visual, "tree/disclosure/0").center();
    ctrl_click_at(&mut visual, chevron);
    assert_eq!(
        menu_items(&mut visual),
        vec![(Role::MenuItem, Some("Parent action".into()), false)]
    );
    assert_eq!(parent_calls.get(), 2);
    assert!(visual.read(|cx| tree.read(cx).is_expanded(&0)));
    press_key(&mut visual, "escape");

    // Ctrl-click on a failed branch's retry row opens parent menu and does not reload.
    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&1, cx)));
    advance(cx, &mut visual, Duration::from_secs(1));
    assert_eq!(load_count.get(), 1);
    let retry = bounds(&mut visual, "tree/error/3").center();
    ctrl_click_at(&mut visual, retry);
    assert_eq!(
        menu_items(&mut visual),
        vec![(Role::MenuItem, Some("Parent action".into()), false)]
    );
    assert_eq!(parent_calls.get(), 3);
    assert_eq!(load_count.get(), 1);
    assert!(visual.debug_bounds("tree/error/3").is_some());
}
