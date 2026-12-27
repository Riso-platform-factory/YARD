#[path = "support/tree_view.rs"]
mod support;
#[path = "support/text_area_text_system.rs"]
#[allow(dead_code)]
mod text_system;
#[path = "support/virtual_list.rs"]
mod visual_support;

use gpui::{
    AppContext, Context, InteractiveElement, IntoElement, Modifiers, ParentElement, Pixels, Render,
    StatefulInteractiveElement, Styled, TestAppContext, VisualTestContext, Window, div, px, size,
};
use std::{
    cell::Cell,
    rc::Rc,
    sync::{Arc, Mutex},
};
use support::{TestTree, TreeEntity, branch, leaf, viewport};
use visual_support::{
    assert_near, bounds, draw, init_scale_settings, open, painted_bounds, set_scale,
    thumbs_at_right_edge, wheel,
};
use yard_ui::{CardScroll, Space, v_flex};

#[gpui::test]
fn disclosure_keeps_leaf_labels_aligned_and_toggles_without_bubbling(cx: &mut TestAppContext) {
    let clicks = Rc::new(Cell::new(0));
    let tree = cx.update(|cx| {
        yard_ui::init(cx);
        cx.new(|cx| {
            TestTree::new(
                "tree",
                vec![branch(10, vec![branch(11, vec![leaf(12)])]), leaf(20)],
                cx,
            )
            .unwrap()
        })
    });
    let rendered = tree.clone();
    let observed = clicks.clone();
    let mut visual = open(cx, 260., 250., move |_, _| {
        let observed = observed.clone();
        div()
            .id("row-click-observer")
            .on_click(move |_, _, _| observed.set(observed.get() + 1))
            .child(viewport(&rendered, 200.))
            .into_any_element()
    });
    let x = |visual: &mut VisualTestContext, selector| bounds(visual, selector).left();
    let root_x = x(&mut visual, "tree/label/0");
    assert_near(x(&mut visual, "tree/label/1"), root_x, 0.5, "leaf slot");
    assert!(visual.debug_bounds("tree/disclosure/1").is_none());

    let leaf_label = bounds(&mut visual, "tree/label/1");
    visual.simulate_click(leaf_label.center(), Modifiers::default());
    assert_eq!(
        clicks.replace(0),
        1,
        "ordinary row click reaches the observer"
    );

    let target = bounds(&mut visual, "tree/disclosure/0").center();
    for expanded in [true, false] {
        visual.simulate_click(target, Modifiers::default());
        draw(&mut visual);
        assert_eq!(visual.read(|cx| tree.read(cx).is_expanded(&10)), expanded);
        assert_eq!(clicks.get(), 0, "disclosure consumes the row click");
        if expanded {
            assert!(visual.debug_bounds("tree/disclosure/1").is_some());
            assert_near(
                x(&mut visual, "tree/label/2"),
                root_x,
                0.5,
                "next root alignment",
            );
        }
    }
}

#[gpui::test]
fn row_height_and_depth_use_the_live_scale_and_guides_can_be_hidden(cx: &mut TestAppContext) {
    let (settings, tree) = cx.update(|cx| {
        let settings = init_scale_settings(cx);
        let tree = cx.new(|cx| {
            let mut tree = TestTree::new(
                "tree",
                vec![branch(1, vec![branch(2, vec![leaf(3)]), leaf(4)]), leaf(5)],
                cx,
            )
            .unwrap();
            tree.expand(&1, cx);
            tree.expand(&2, cx);
            tree
        });
        (settings, tree)
    });
    let _settings = settings;
    let rendered = tree.clone();
    let mut visual = open(cx, 260., 310., move |_, _| {
        viewport(&rendered, 280.).into_any_element()
    });
    let mut metrics = Vec::new();
    for (density, font) in [
        ("compact", 16.),
        ("default", 16.),
        ("comfortable", 16.),
        ("default", 20.),
    ] {
        set_scale(&mut visual, density, font);
        draw(&mut visual);
        let (height, indent) =
            visual.update(|window, cx| (Space::S24.px(window, cx), Space::S16.px(window, cx)));
        let root = bounds(&mut visual, "tree/row/0");
        for selector in [
            "tree/row/0",
            "tree/row/1",
            "tree/row/2",
            "tree/row/3",
            "tree/row/4",
        ] {
            assert_near(
                bounds(&mut visual, selector).size.height,
                height,
                1.,
                selector,
            );
        }
        let x = bounds(&mut visual, "tree/label/0").left();
        assert_near(
            bounds(&mut visual, "tree/label/1").left() - x,
            indent,
            1.,
            "depth one",
        );
        assert_near(
            bounds(&mut visual, "tree/label/2").left() - x,
            indent * 2.,
            1.,
            "depth two",
        );
        metrics.push((
            root.size.height,
            bounds(&mut visual, "tree/label/1").left() - x,
        ));
    }
    for metric in [|(h, _): (Pixels, Pixels)| h, |(_, i)| i] {
        assert!(metric(metrics[0]) < metric(metrics[1]));
        assert!(metric(metrics[1]) < metric(metrics[2]));
        assert!(metric(metrics[1]) < metric(metrics[3]));
    }

    let first = bounds(&mut visual, "tree/row/0");
    let child = bounds(&mut visual, "tree/row/1");
    let deep = bounds(&mut visual, "tree/row/2");
    let next_root = bounds(&mut visual, "tree/row/4");
    let root_label = bounds(&mut visual, "tree/label/0");
    let child_label = bounds(&mut visual, "tree/label/1");
    let guides = |visual: &mut VisualTestContext| {
        painted_bounds(visual)
            .into_iter()
            .filter(|quad| {
                quad.size.width <= px(2.)
                    && quad.size.height >= child.size.height - px(1.)
                    && quad.left() >= first.left()
                    && quad.left() < child_label.left()
                    && quad.top() >= child.top() - px(1.)
                    && quad.bottom() <= next_root.top() + px(1.)
            })
            .collect::<Vec<_>>()
    };
    let shown = guides(&mut visual);
    assert!(
        shown.iter().any(|guide| {
            guide.left() < root_label.left()
                && guide.top() <= child.top() + px(1.)
                && guide.bottom() >= deep.bottom() - px(1.)
        }),
        "root guide below its open branch: {shown:?}"
    );
    assert!(
        shown.iter().any(|guide| {
            guide.left() >= root_label.left()
                && guide.top() <= deep.top() + px(1.)
                && guide.bottom() >= deep.bottom() - px(1.)
        }),
        "nested guide below its open branch: {shown:?}"
    );

    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.set_show_indent_guides(false, cx)));
    draw(&mut visual);
    assert!(guides(&mut visual).is_empty());
}

#[gpui::test]
fn narrow_viewport_preserves_disclosure_and_label_at_deep_levels(cx: &mut TestAppContext) {
    use std::cell::RefCell;

    macro_rules! row_selectors {
        ($($depth:literal),+ $(,)?) => {
            [$((
                concat!("tree/disclosure/", $depth),
                concat!("tree/label/", $depth),
            )),+]
        };
    }
    let selectors = row_selectors!(
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22,
    );
    let last_depth = selectors.len() - 1;
    let observed_depths = Rc::new(RefCell::new(vec![None; last_depth + 1]));
    let (settings, tree) = cx.update(|cx| {
        let settings = init_scale_settings(cx);
        let observed_depths = observed_depths.clone();
        let tree = cx.new(|cx| {
            let root = (0..last_depth)
                .rev()
                .fold(branch(last_depth, vec![]), |child, depth| {
                    branch(depth, vec![child])
                });
            let mut tree = TestTree::new("tree", vec![root], cx).unwrap().render_node(
                move |node, row, _, _| {
                    observed_depths.borrow_mut()[node.id] = Some(row.depth);
                    yard_ui::Label::new(node.label.clone()).into_any_element()
                },
            );
            for depth in 0..last_depth {
                tree.expand(&depth, cx);
            }
            tree
        });
        (settings, tree)
    });
    let _settings = settings;
    let mut visual = open(cx, 300., 950., move |_, _| {
        div()
            .debug_selector(|| "narrow-tree".into())
            .w(px(240.))
            .h(px(900.))
            .child(tree.clone())
            .into_any_element()
    });

    let mut violations = Vec::new();
    for font in [16., 20.] {
        observed_depths.borrow_mut().fill(None);
        set_scale(&mut visual, "default", font);
        draw(&mut visual);
        let viewport = bounds(&mut visual, "narrow-tree");
        let row_height = bounds(&mut visual, "tree/row/0").size.height;
        let mut disclosure_columns = Vec::new();
        for (depth, (disclosure, label)) in selectors.into_iter().enumerate() {
            assert_eq!(observed_depths.borrow()[depth], Some(depth));
            let disclosure = bounds(&mut visual, disclosure);
            let label = bounds(&mut visual, label);
            if disclosure.left() < viewport.left()
                || disclosure.right() > viewport.right()
                || label.left() < disclosure.right()
                || label.left() >= viewport.right()
                || label.size.width <= px(0.)
            {
                violations.push(format!(
                    "font {font}, level {depth}: disclosure {disclosure:?}, label {label:?}"
                ));
            }
            if disclosure_columns.last() != Some(&disclosure.left()) {
                disclosure_columns.push(disclosure.left());
            }
        }
        let guides: Vec<_> = painted_bounds(&mut visual)
            .into_iter()
            .filter(|quad| quad.size.width <= px(2.) && quad.size.height >= row_height - px(1.))
            .collect();
        assert!(!guides.is_empty(), "font {font}: expected indent guides");
        if guides.len() >= disclosure_columns.len()
            || guides
                .iter()
                .any(|guide| guide.left() < viewport.left() || guide.right() > viewport.right())
        {
            violations.push(format!(
                "font {font}: guides exceed the displayed indentation"
            ));
        }
    }
    assert!(violations.is_empty(), "{violations:#?}");
}

struct NestedCard(TreeEntity);

impl Render for NestedCard {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .w_full()
            .items_start()
            .child(div().h(px(100.)))
            .child(viewport(&self.0, 120.))
            .child(div().h(px(700.)))
    }
}

#[gpui::test]
fn wheel_chooses_one_axis_and_chains_only_at_tree_edges(cx: &mut TestAppContext) {
    let (tree, card) = cx.update(|cx| {
        yard_ui::init(cx);
        let tree = cx.new(|cx| {
            let roots = (0..40)
                .map(|id| support::TestNode {
                    label: "Long label ".repeat(100).into(),
                    ..leaf(id)
                })
                .collect();
            TestTree::new("tree", roots, cx).unwrap()
        });
        let card = cx.new(|_| NestedCard(tree.clone()));
        (tree, card)
    });
    let window = cx.open_window(size(px(400.), px(400.)), |_, _| CardScroll::new(card));
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|_, cx| cx.set_reduce_motion(true));
    draw(&mut visual);
    let offset = |visual: &VisualTestContext| visual.read(|cx| tree.read(cx).scroll_offset());
    let area = |visual: &mut VisualTestContext| bounds(visual, "TREE_VIEWPORT");
    let initial = area(&mut visual);
    let start = offset(&visual);
    assert_eq!(start, gpui::point(px(0.), px(0.)));

    wheel(&mut visual, initial.center(), -90., 0.);
    assert_eq!(offset(&visual), start);
    assert_eq!(area(&mut visual), initial);

    wheel(&mut visual, initial.center(), -30., -60.);
    let step = offset(&visual);
    assert_eq!(step.x, start.x);
    assert_eq!(step.y, px(-60.));
    assert_eq!(area(&mut visual), initial);

    // The tree can move up from here. CardScroll is already at its top edge.
    wheel(&mut visual, initial.center(), -90., 30.);
    assert_eq!(
        offset(&visual),
        step,
        "horizontal-dominant input does not fall back to the tree's vertical axis"
    );
    assert_eq!(area(&mut visual), initial);
    let painted = painted_bounds(&mut visual);
    assert!(
        !thumbs_at_right_edge(initial, &painted).is_empty(),
        "vertical thumb"
    );
    assert!(
        !painted.iter().any(|quad| {
            quad.size.height <= px(8.)
                && quad.size.width >= px(12.)
                && quad.top() >= initial.bottom() - px(12.)
                && quad.bottom() <= initial.bottom() + px(1.)
                && quad.left() >= initial.left()
                && quad.right() <= initial.right() + px(1.)
        }),
        "tree paints a horizontal thumb despite truncation"
    );

    wheel(&mut visual, initial.center(), 0., -100_000.);
    let bottom = offset(&visual);
    assert!(bottom.y < step.y);
    assert_eq!(visual.read(|cx| tree.read(cx).built_range().end), 40);
    assert_eq!(area(&mut visual), initial);

    wheel(&mut visual, initial.center(), 0., -60.);
    let parent_scrolled = area(&mut visual);
    assert!(parent_scrolled.top() < initial.top() - px(10.));
    assert_eq!(offset(&visual), bottom);

    wheel(&mut visual, parent_scrolled.center(), 0., 100_000.);
    assert_eq!(offset(&visual), start);
    assert_eq!(area(&mut visual), parent_scrolled);

    wheel(&mut visual, parent_scrolled.center(), 0., 60.);
    assert!(area(&mut visual).top() > parent_scrolled.top() + px(10.));
    assert_eq!(offset(&visual), start);
}

#[gpui::test]
fn default_labels_truncate_and_empty_text_follows_locale_until_replaced(cx: &mut TestAppContext) {
    let shaped = Arc::new(Mutex::new(Vec::new()));
    let mut app = TestAppContext::build_with_text_system(
        cx.dispatcher.clone(),
        None,
        Arc::new(text_system::TestTextSystem::RecordShaping(shaped.clone())),
    );
    let (settings, tree) = app.update(|cx| {
        let settings = init_scale_settings(cx);
        yard_i18n::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, None);
        let tree = cx.new(|cx| TestTree::new("tree", vec![], cx).unwrap());
        (settings, tree)
    });
    let _settings = settings;
    let rendered = tree.clone();
    let mut visual = open(&mut app, 260., 160., move |_, _| {
        viewport(&rendered, 120.).into_any_element()
    });
    draw(&mut visual);
    assert!(shaped.lock().unwrap().iter().any(|text| text == "No items"));

    shaped.lock().unwrap().clear();
    let task = visual.update(|_, cx| {
        yard_settings::write_value(cx, "language", "locale", serde_json::json!("vi"))
    });
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    visual.update(|_, cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    visual.run_until_parked();
    assert_eq!(
        slot.borrow_mut().take().expect("task did not complete"),
        yard_settings::WriteOutcome::Written
    );
    draw(&mut visual);
    assert!(
        shaped
            .lock()
            .unwrap()
            .iter()
            .any(|text| text == "Không có mục nào")
    );

    shaped.lock().unwrap().clear();
    visual.update(|_, cx| {
        tree.update(cx, |tree, cx| {
            tree.set_empty_text("Nothing in this folder", cx)
        });
    });
    draw(&mut visual);
    assert!(
        shaped
            .lock()
            .unwrap()
            .iter()
            .any(|text| text == "Nothing in this folder")
    );

    shaped.lock().unwrap().clear();
    let long = "Folder with a very long descriptive label ".repeat(30);
    visual.update(|_, cx| {
        tree.update(cx, |tree, cx| {
            tree.set_roots(
                vec![support::TestNode {
                    label: long.clone().into(),
                    ..leaf(1)
                }],
                cx,
            )
            .unwrap();
        });
    });
    draw(&mut visual);
    let lines = shaped.lock().unwrap();
    assert!(
        lines.iter().any(|text| {
            text.strip_suffix('…')
                .or_else(|| text.strip_suffix("..."))
                .is_some_and(|prefix| {
                    !prefix.is_empty() && prefix.len() < long.len() && long.starts_with(prefix)
                })
        }),
        "no shortened label ending in an ellipsis: {lines:?}"
    );
}
