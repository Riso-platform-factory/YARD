//! Lifecycle trace tests for `c5-tab-moves`.
//!
//! Alone in this binary so `yard_test::capture_trace` sees every callsite.

use gpui::{
    AnyWindowHandle, App, AppContext, Context, InteractiveElement, IntoElement, MouseButton,
    Render, SharedString, Styled, TestAppContext, VisualTestContext, Window, WindowHandle,
    WindowOptions, div, point, px, size,
};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc, time::Duration};
use yard_shell::{self as shell, Emptiable, Extension, Shell, Titled};
use yard_test::capture_trace;

yard_test::install_before_main!();

const TITLES: [(&str, &str); 5] = [
    ("a", "SecretTitleAlpha"),
    ("b", "SecretTitleBeta"),
    ("c", "SecretTitleGamma"),
    ("d", "SecretTitleDelta"),
    ("other", "SecretTitleOther"),
];

type Cards = Rc<RefCell<BTreeMap<String, gpui::Entity<Card>>>>;

struct Card {
    node: String,
    title: SharedString,
    empty: bool,
}

impl Titled for Card {
    fn title(&self, _: &App) -> SharedString {
        self.title.clone()
    }
}

impl Emptiable for Card {
    fn is_empty(&self, _: &App) -> bool {
        self.empty
    }
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        div()
            .id(SharedString::from(format!("card-{node}")))
            .debug_selector(move || format!("CARD-{node}"))
            .size_full()
    }
}

fn title_for(node: &str) -> SharedString {
    TITLES
        .iter()
        .find_map(|(id, title)| (*id == node).then_some(*title))
        .unwrap_or("SecretTitleFallback")
        .into()
}

fn draw(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    cx.run_until_parked();
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn open_window(cx: &mut TestAppContext) -> WindowHandle<Shell> {
    let open = cx.update(|cx| cx.open_window(WindowOptions::default(), shell::new_shell));
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(open.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let window = slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap();
    cx.simulate_window_resize(window.into(), size(px(1200.), px(800.)));
    draw(window, cx);
    window
}

fn flush_saves(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_millis(150));
    cx.run_until_parked();
}

fn assert_no_titles(trace: &yard_test::Trace, context: &str) {
    for (_, title) in TITLES {
        for group in trace.groups() {
            assert!(
                !group.fields.values().any(|value| value.contains(title)),
                "{context}: group {} leaked title {title:?}: {:?}",
                group.name,
                group.fields
            );
        }
        for line in trace.lines() {
            assert!(
                !line.message.contains(title)
                    && !line.fields.values().any(|value| value.contains(title)),
                "{context}: line leaked title {title:?}: {line:?}"
            );
        }
    }
}

fn assert_no_warn_or_error(trace: &yard_test::Trace, context: &str) {
    let bad: Vec<_> = trace
        .lines()
        .into_iter()
        .filter(|line| line.level <= tracing::Level::WARN)
        .collect();
    assert!(bad.is_empty(), "{context}: unexpected WARN/ERROR: {bad:#?}");
}

fn inside_group(trace: &yard_test::Trace, mut group_id: Option<u64>, ancestor_id: u64) -> bool {
    let groups: BTreeMap<u64, Option<u64>> = trace
        .groups()
        .into_iter()
        .map(|group| (group.id, group.parent))
        .collect();
    while let Some(id) = group_id {
        if id == ancestor_id {
            return true;
        }
        group_id = groups.get(&id).copied().flatten();
    }
    false
}

fn drag_tab_to(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    from: &'static str,
    to: gpui::Point<gpui::Pixels>,
) {
    let mut visual = VisualTestContext::from_window(window.into(), &*cx);
    let start = visual.debug_bounds(from).unwrap().center();
    visual.simulate_mouse_move(start, None, Default::default());
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(
        point(start.x + px(5.), start.y),
        MouseButton::Left,
        Default::default(),
    );
    draw(window, cx);
    visual.simulate_mouse_move(to, MouseButton::Left, Default::default());
    draw(window, cx);
    visual.simulate_mouse_up(to, MouseButton::Left, Default::default());
    draw(window, cx);
}

#[gpui::test]
fn tab_moves_lifecycle_logging(cx: &mut TestAppContext) {
    selection_after_close_logged_once_inside_user_change(cx);
    refused_only_and_hidden_empty_tab_split_logged_once_at_info(cx);
    valid_split_saves_once(cx);
    removed_pane_logged_once_inside_user_change_and_saves_once(cx);
}

fn selection_after_close_logged_once_inside_user_change(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    app.update(|cx| {
        yard_ui::init(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        ext.register(cx, "tour.card", &[], |node, _, _, cx| {
            let title = title_for(node.as_str());
            cx.new(|_| Card {
                node: node.to_string(),
                title,
                empty: false,
            })
            .into()
        });
        ext.register_title::<Card>(cx, "tour.card");
        ext.place_root(cx, "tabs", "yard.tabs");
        for node in ["a", "b", "c", "d"] {
            ext.place(cx, node, "tour.card", "tabs", "children");
        }
    });
    let window = open_window(&mut app);
    let mut visual = VisualTestContext::from_window(window.into(), &app);

    for selector in ["TAB-d", "TAB-c"] {
        let at = visual.debug_bounds(selector).unwrap().center();
        visual.simulate_click(at, Default::default());
        draw(window, &mut app);
    }

    let tab_c = visual.debug_bounds("TAB-c").unwrap().center();
    visual.simulate_mouse_move(tab_c, None, Default::default());
    draw(window, &mut app);
    let close_c = visual.debug_bounds("CLOSE-c").unwrap().center();

    capture_trace(|trace| {
        visual.simulate_click(close_c, Default::default());
        draw(window, &mut app);

        assert_no_warn_or_error(trace, "close selection");
        assert_no_titles(trace, "close selection");

        let remove_group = trace
            .groups()
            .into_iter()
            .find(|group| {
                group.name == "layout-op"
                    && group.fields.get("op").map(String::as_str) == Some("remove")
                    && group.fields.get("node").map(String::as_str) == Some("c")
            })
            .expect("remove layout-op group for c");

        let selections: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|line| {
                line.message.contains("tab selected")
                    && line.fields.get("tabs").map(String::as_str) == Some("tabs")
                    && line.fields.get("tab").map(String::as_str) == Some("d")
            })
            .collect();
        assert_eq!(
            selections.len(),
            1,
            "expected one tab selected line for d inside close group: {:#?}",
            trace.lines()
        );
        assert!(
            inside_group(trace, selections[0].group, remove_group.id),
            "selection after close must be logged inside the user's remove group: {:?} vs {:?}",
            selections[0],
            remove_group
        );
    });
}

fn refused_only_and_hidden_empty_tab_split_logged_once_at_info(cx: &mut TestAppContext) {
    for (label, sibling_hidden, sibling_empty) in [
        ("only tab", false, false),
        ("hidden sibling", true, false),
        ("empty sibling", false, true),
    ] {
        let mut app = cx.new_app();
        let cards = Cards::default();
        let ext = app.update(|cx| {
            yard_ui::init(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            let created = cards.clone();
            ext.register(cx, "tour.card", &[], move |node, _, _, cx| {
                let title = title_for(node.as_str());
                let card = cx.new(|_| Card {
                    node: node.to_string(),
                    title,
                    empty: false,
                });
                created.borrow_mut().insert(node.to_string(), card.clone());
                card.into()
            });
            ext.register_title::<Card>(cx, "tour.card");
            ext.register_empty::<Card>(cx, "tour.card");
            ext.place_root(cx, "root", "yard.row");
            ext.place(cx, "nested", "yard.tabs", "root", "children");
            if sibling_hidden || sibling_empty {
                ext.place(cx, "a", "tour.card", "nested", "children");
            }
            ext.place(cx, "b", "tour.card", "nested", "children");
            ext.place(cx, "other", "tour.card", "root", "children");
            ext
        });
        let window = open_window(&mut app);
        if sibling_hidden {
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| {
                    ext.set_hidden(window, cx, "a", true)
                })
                .unwrap();
        }
        if sibling_empty {
            let a = cards.borrow()["a"].clone();
            app.update(|cx| {
                a.update(cx, |card, cx| {
                    card.empty = true;
                    cx.notify();
                });
            });
        }
        draw(window, &mut app);
        let b = AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                shell::node_bounds(window, cx, "b")
            })
            .unwrap()
            .unwrap();
        let target = point(b.right() - px(8.), b.center().y);

        capture_trace(|trace| {
            drag_tab_to(window, &mut app, "TAB-b", target);

            assert_no_warn_or_error(trace, label);
            assert_no_titles(trace, label);

            let split_group = trace
                .groups()
                .into_iter()
                .find(|group| group.name == "split-on-drop")
                .unwrap_or_else(|| panic!("{label}: expected split-on-drop group"));
            let infos: Vec<_> = trace
                .lines()
                .into_iter()
                .filter(|line| line.level == tracing::Level::INFO)
                .collect();
            assert_eq!(
                infos.len(),
                1,
                "{label}: expected one INFO refusal: {infos:#?}"
            );
            assert!(
                inside_group(trace, infos[0].group, split_group.id),
                "{label}: refusal INFO must be inside split-on-drop: {:?}",
                infos[0]
            );
            for forbidden in [
                "node added",
                "node moved",
                "recorded",
                "split created",
                "tabs created",
            ] {
                assert!(
                    !trace
                        .lines()
                        .iter()
                        .any(|line| line.message.contains(forbidden)),
                    "{label}: unexpected {forbidden:?} in refused split"
                );
            }
        });
    }
}

fn valid_split_saves_once(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    let mut app = cx.new_app();
    app.update(|cx| {
        yard_ui::init(cx);
        shell::set_layout_file(cx, file);
        let ext = Extension::new(cx, "tour").unwrap();
        ext.register(cx, "tour.card", &[], |node, _, _, cx| {
            let title = title_for(node.as_str());
            cx.new(|_| Card {
                node: node.to_string(),
                title,
                empty: false,
            })
            .into()
        });
        ext.register_title::<Card>(cx, "tour.card");
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "nested", "yard.tabs", "root", "children");
        ext.place(cx, "a", "tour.card", "nested", "children");
        ext.place(cx, "b", "tour.card", "nested", "children");
        ext.place(cx, "other", "tour.card", "root", "children");
    });
    let window = open_window(&mut app);
    {
        let mut visual = VisualTestContext::from_window(window.into(), &app);
        let tab_b = visual.debug_bounds("TAB-b").unwrap().center();
        visual.simulate_click(tab_b, Default::default());
        draw(window, &mut app);
    }
    let b = AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            shell::node_bounds(window, cx, "b")
        })
        .unwrap()
        .unwrap();
    let target = point(b.right() - px(8.), b.center().y);

    capture_trace(|trace| {
        drag_tab_to(window, &mut app, "TAB-b", target);
        flush_saves(&mut app);

        assert_no_warn_or_error(trace, "valid split");
        assert_no_titles(trace, "valid split");
        let split_groups = trace
            .groups()
            .into_iter()
            .filter(|group| group.name == "split-on-drop")
            .count();
        assert_eq!(split_groups, 1, "expected one split-on-drop group");
        let save_groups = trace
            .groups()
            .into_iter()
            .filter(|group| group.name == "layout-save")
            .count();
        assert_eq!(save_groups, 1, "expected one layout-save group");
    });
}

fn removed_pane_logged_once_inside_user_change_and_saves_once(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("layout.json");
    let mut app = cx.new_app();
    app.update(|cx| {
        yard_ui::init(cx);
        shell::set_layout_file(cx, file);
        let ext = Extension::new(cx, "tour").unwrap();
        ext.register(cx, "tour.card", &[], |node, _, _, cx| {
            let title = title_for(node.as_str());
            cx.new(|_| Card {
                node: node.to_string(),
                title,
                empty: false,
            })
            .into()
        });
        ext.register_title::<Card>(cx, "tour.card");
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "left", "yard.tabs", "root", "children");
        ext.place(cx, "right", "yard.tabs", "root", "children");
        ext.place(cx, "a", "tour.card", "left", "children");
        ext.place(cx, "b", "tour.card", "left", "children");
        ext.place(cx, "c", "tour.card", "right", "children");
    });
    let window = open_window(&mut app);
    let right = AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            shell::node_bounds(window, cx, "right")
        })
        .unwrap()
        .unwrap();
    drag_tab_to(
        window,
        &mut app,
        "TAB-b",
        point(right.center().x, right.bottom() - px(8.)),
    );
    flush_saves(&mut app);
    assert!(
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::node_bounds(
                window, cx, "tabs-1"
            ))
            .unwrap()
            .is_some()
    );
    assert!(
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::node_bounds(
                window, cx, "split-1"
            ))
            .unwrap()
            .is_some()
    );

    let close_b = {
        let mut visual = VisualTestContext::from_window(window.into(), &app);
        let tab_b = visual.debug_bounds("TAB-b").unwrap().center();
        visual.simulate_mouse_move(tab_b, None, Default::default());
        draw(window, &mut app);
        visual.debug_bounds("CLOSE-b").unwrap().center()
    };

    capture_trace(|trace| {
        let mut visual = VisualTestContext::from_window(window.into(), &app);
        visual.simulate_click(close_b, Default::default());
        draw(window, &mut app);
        flush_saves(&mut app);

        assert_no_warn_or_error(trace, "prune pane");
        assert_no_titles(trace, "prune pane");

        let remove_group = trace
            .groups()
            .into_iter()
            .find(|group| {
                group.name == "layout-op"
                    && group.fields.get("op").map(String::as_str) == Some("remove")
                    && group.fields.get("node").map(String::as_str) == Some("b")
            })
            .expect("remove layout-op group for b");

        for pruned in ["tabs-1", "split-1"] {
            let lines: Vec<_> = trace
                .lines()
                .into_iter()
                .filter(|line| {
                    line.message.contains("node removed")
                        && line.fields.get("node").map(String::as_str) == Some(pruned)
                })
                .collect();
            assert_eq!(
                lines.len(),
                1,
                "expected {pruned} removal logged once: {:#?}",
                trace.lines()
            );
            assert!(
                inside_group(trace, lines[0].group, remove_group.id),
                "{pruned} removal must be inside the user's remove group: {:?} vs {:?}",
                lines[0],
                remove_group
            );
        }

        let save_groups = trace
            .groups()
            .into_iter()
            .filter(|group| group.name == "layout-save")
            .count();
        assert_eq!(
            save_groups, 1,
            "expected one layout-save group for close + prune"
        );
    });
}
