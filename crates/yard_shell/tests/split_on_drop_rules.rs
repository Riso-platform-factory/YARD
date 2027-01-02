#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{AppContext, IntoElement, ParentElement, Styled, TestAppContext, px};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
use yard_log_capture::Trace;
use yard_shell as shell;

yard_log_capture::install_before_main!();

fn collect_lines(trace: &Trace) -> Vec<String> {
    trace_text::collect_lines(
        trace,
        &trace_text::LineOptions {
            targets: &["yard_shell", "yard_layout"],
            min_level: tracing::Level::DEBUG,
            group: trace_text::GroupFormat::NAME,
            fields: trace_text::FieldFormat::KEEP,
            message_quotes: trace_text::Quotes::Keep,
            records: None,
        },
    )
}

type Cards = Rc<RefCell<BTreeMap<String, gpui::Entity<Card>>>>;

struct Card {
    count: usize,
    slots: shell::Slots,
}

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().size_full().children(self.slots.views("body"))
    }
}

struct SavedLayout {
    path: std::path::PathBuf,
    _dir: tempfile::TempDir,
}

impl SavedLayout {
    fn new() -> Self {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("layout.json");
        Self { path, _dir: dir }
    }
}

struct Project;

fn setup(cx: &mut TestAppContext) -> (shell::Extension, Cards) {
    let cards = Cards::default();
    let created = cards.clone();
    let extension = cx.update(|cx| {
        yard_ui::init(cx);
        let extension = shell::Extension::new(cx, "rules").unwrap();
        for component in ["rules.card", "rules.provider", "rules.needs", "rules.frame"] {
            let created = created.clone();
            extension.register(cx, component, &["body"], move |node, slots, _, cx| {
                let card = cx.new(|_| Card { count: 0, slots });
                created.borrow_mut().insert(node.to_string(), card.clone());
                card.into()
            });
        }
        extension.provide::<Project>(cx, "rules.provider", |_, cx| cx.new(|_| Project));
        extension.require_context::<Project>(cx, "rules.needs");
        extension.slot_for_one(cx, "rules.frame", "body");
        extension.place_root(cx, "root", "yard.row");
        extension.place(cx, "provider", "rules.provider", "root", "children");
        extension.place(cx, "left", "yard.tabs", "provider", "body");
        extension.place(cx, "a", "rules.card", "left", "children");
        extension.place(cx, "b", "rules.needs", "left", "children");
        extension.place(cx, "right", "yard.tabs", "root", "children");
        extension.place(cx, "c", "rules.card", "right", "children");
        extension.place(cx, "d", "rules.card", "right", "children");
        extension.place(cx, "frame", "rules.frame", "root", "children");
        extension.place(cx, "inside", "yard.tabs", "frame", "body");
        extension.place(cx, "e", "rules.card", "inside", "children");
        extension
    });
    (extension, cards)
}

fn draw(window: gpui::WindowHandle<shell::Shell>, cx: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}

fn drag(
    window: gpui::WindowHandle<shell::Shell>,
    cx: &mut TestAppContext,
    from: &'static str,
    target: &str,
    zone: &str,
) {
    let bounds = gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| shell::node_bounds(window, cx, target))
        .unwrap()
        .unwrap();
    let end = match zone {
        "top" => gpui::point(bounds.center().x, bounds.top() + px(8.)),
        "right" => gpui::point(bounds.right() - px(8.), bounds.center().y),
        "bottom" => gpui::point(bounds.center().x, bounds.bottom() - px(8.)),
        _ => bounds.center(),
    };
    let mut visual = gpui::VisualTestContext::from_window(window.into(), &*cx);
    let start = visual.debug_bounds(from).unwrap().center();
    visual.simulate_mouse_move(start, None, Default::default());
    visual.simulate_mouse_down(start, gpui::MouseButton::Left, Default::default());
    visual.simulate_mouse_move(
        gpui::point(start.x + px(5.), start.y),
        gpui::MouseButton::Left,
        Default::default(),
    );
    draw(window, cx);
    visual.simulate_mouse_move(end, gpui::MouseButton::Left, Default::default());
    draw(window, cx);
    if zone == "center" && from.strip_prefix("TAB-") == Some(target) {
        // Under c5-tab-moves, overlay highlights match accepted drops only;
        // dropping the selected tab onto the center of its own container is refused.
        assert!(visual.debug_bounds("DROP-OVERLAY-center").is_none());
    }
    visual.simulate_mouse_up(end, gpui::MouseButton::Left, Default::default());
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            let _ = window.draw(cx);
        })
        .unwrap();
    for zone in [
        "DROP-OVERLAY-left",
        "DROP-OVERLAY-right",
        "DROP-OVERLAY-top",
        "DROP-OVERLAY-bottom",
        "DROP-OVERLAY-center",
    ] {
        assert!(
            visual.debug_bounds(zone).is_none(),
            "overlay remains: {zone}"
        );
    }
}

#[gpui::test]
fn refusals_preserve_prior_layer_file_selection_and_views(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let (extension, cards) = setup(cx);
        let saved = SavedLayout::new();
        let path = &saved.path;
        cx.update(|cx| shell::set_layout_file(cx, path.clone()));
        let window = {
            let __yard_open = cx.update(|cx| cx.open_window(Default::default(), shell::new_shell));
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
        cx.simulate_window_resize(window.into(), gpui::size(px(1200.), px(800.)));
        draw(window, cx);
        // Preserve an existing recorded layer and a selected requiring tab.
        gpui::AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| {
                extension.set_hidden(window, cx, "d", true);
                cards.borrow()["b"].update(cx, |card, _| card.count = 7);
            })
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &*cx);
        let tab = visual.debug_bounds("TAB-b").unwrap().center();
        visual.simulate_click(tab, Default::default());
        draw(window, cx);
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(150));
        let before = std::fs::read(path).unwrap();
        let b = cards.borrow()["b"].clone();
        let source = gpui::AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| shell::node_bounds(window, cx, "b"))
            .unwrap()
            .unwrap();
        let target = gpui::AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| shell::node_bounds(window, cx, "c"))
            .unwrap()
            .unwrap();
        // The fourth operation lacks the model supplied only by provider.
        let mark = collect_lines(trace).len();
        drag(window, cx, "TAB-b", "c", "top");
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(cx, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            1
        );
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(150));
        assert_eq!(std::fs::read(path).unwrap(), before);
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(cx, |_, window, cx| shell::selected_tab(window, cx, "left"))
                .unwrap()
                .unwrap()
                .as_str(),
            "b"
        );
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(cx, |_, window, cx| shell::node_bounds(window, cx, "b"))
                .unwrap()
                .unwrap(),
            source
        );
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(cx, |_, window, cx| shell::node_bounds(window, cx, "c"))
                .unwrap()
                .unwrap(),
            target
        );
        assert_eq!(cx.update(|cx| b.read(cx).count), 7);
        assert_eq!(cards.borrow()["b"].entity_id(), b.entity_id());
        assert!(
            gpui::AnyWindowHandle::from(window)
                .update(cx, |_, window, cx| shell::node_bounds(
                    window, cx, "split-1"
                ))
                .unwrap()
                .is_none()
        );
        assert_split_refused(
            &collect_lines(trace)[mark..],
            "b requires a Project model, and none is above tabs-1",
        );
        let mark = collect_lines(trace).len();
        // The very first add is refused in frame's slot for one.
        drag(window, cx, "TAB-a", "e", "bottom");
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(cx, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            1
        );
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(150));
        assert_eq!(std::fs::read(path).unwrap(), before);
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(cx, |_, window, cx| shell::selected_tab(
                    window, cx, "inside"
                ))
                .unwrap()
                .unwrap()
                .as_str(),
            "e"
        );
        assert_split_refused(
            &collect_lines(trace)[mark..],
            "frame.body holds one node, and already holds inside",
        );
        // Dropping the selected tab onto the center of its own container is
        // refused; splitting it onto an edge is accepted when another shown
        // tab remains (covered by `split_selected_tab.rs`).
        drag(window, cx, "TAB-b", "b", "center");
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(cx, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            1
        );
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(150));
        assert_eq!(std::fs::read(path).unwrap(), before);
    });
}

#[gpui::test]
fn required_target_splits_with_equal_shares_despite_preferred_size(cx: &mut TestAppContext) {
    let (extension, _) = setup(cx);
    cx.update(|cx| {
        extension.require(cx, "rules.card");
        extension.size_hints(
            cx,
            "rules.card",
            shell::SizeHints {
                min: gpui::size(gpui::rems(1.), gpui::rems(1.)),
                preferred: gpui::size(None, Some(gpui::rems(8.))),
            },
        );
        extension.place(cx, "plain", "rules.card", "root", "children");
        extension.place(cx, "inner", "yard.column", "a", "body");
        extension.place(cx, "pad", "rules.card", "inner", "children");
    });
    let window = {
        let __yard_open = cx.update(|cx| cx.open_window(Default::default(), shell::new_shell));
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
    cx.simulate_window_resize(window.into(), gpui::size(px(1600.), px(900.)));
    draw(window, cx);
    // An inner split-child center blocks an outer tabs-center drop.
    drag(window, cx, "TAB-b", "pad", "center");
    assert_eq!(
        gpui::AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| shell::user_layer_len(window, cx))
            .unwrap(),
        0
    );
    assert_eq!(
        gpui::AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| shell::selected_tab(window, cx, "left"))
            .unwrap()
            .unwrap()
            .as_str(),
        "a"
    );
    drag(window, cx, "TAB-a", "plain", "bottom");
    let split = gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            shell::node_bounds(window, cx, "split-1")
        })
        .unwrap()
        .unwrap();
    let plain = gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| shell::node_bounds(window, cx, "plain"))
        .unwrap()
        .unwrap();
    let tabs = gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| shell::node_bounds(window, cx, "tabs-1"))
        .unwrap()
        .unwrap();
    assert!((f32::from(plain.size.height - split.size.height / 2.)).abs() <= 1.);
    assert!((f32::from(tabs.size.height - split.size.height / 2.)).abs() <= 1.);
    assert!(tabs.center().y > plain.center().y);
    assert_eq!(
        gpui::AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| shell::user_layer_len(window, cx))
            .unwrap(),
        4
    );
}

fn assert_split_refused(lines: &[String], reason: &str) {
    let refusals: Vec<_> = lines
        .iter()
        .filter(|line| line.contains(": INFO"))
        .collect();
    assert_eq!(refusals.len(), 1, "{refusals:?}");
    assert!(
        refusals[0].starts_with("split-on-drop") && refusals[0].contains(reason),
        "expected INFO {reason:?} inside split-on-drop, got: {}",
        refusals[0]
    );
    for forbidden in [
        "node added",
        "node moved",
        "recorded",
        "split created",
        "tabs created",
        "view dropped",
        "split on drop undone",
    ] {
        assert!(
            !lines.iter().any(|line| line.contains(forbidden)),
            "unexpected {forbidden:?} in refused split: {lines:#?}"
        );
    }
}

#[gpui::test]
fn center_context_refusal_records_nothing(cx: &mut TestAppContext) {
    let (extension, _) = setup(cx);
    let saved = SavedLayout::new();
    cx.update(|cx| {
        shell::set_layout_file(cx, saved.path.clone());
    });
    let window = {
        let __yard_open = cx.update(|cx| cx.open_window(Default::default(), shell::new_shell));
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
    cx.simulate_window_resize(window.into(), gpui::size(px(1200.), px(800.)));
    draw(window, cx);
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            extension.set_hidden(window, cx, "d", true)
        })
        .unwrap();
    draw(window, cx);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(150));
    let before = std::fs::read(&saved.path).unwrap();
    let bounds = ["a", "c", "left", "right"].map(|node| {
        gpui::AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| shell::node_bounds(window, cx, node))
            .unwrap()
    });
    drag(window, cx, "TAB-b", "c", "center");
    assert_eq!(
        gpui::AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| shell::user_layer_len(window, cx))
            .unwrap(),
        1
    );
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(150));
    assert_eq!(std::fs::read(&saved.path).unwrap(), before);
    assert_eq!(
        gpui::AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| shell::selected_tab(window, cx, "left"))
            .unwrap()
            .unwrap()
            .as_str(),
        "a"
    );
    assert_eq!(
        gpui::AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| shell::selected_tab(window, cx, "right"))
            .unwrap()
            .unwrap()
            .as_str(),
        "c"
    );
    assert_eq!(
        bounds,
        ["a", "c", "left", "right"].map(|node| gpui::AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| shell::node_bounds(window, cx, node))
            .unwrap())
    );
}

#[gpui::test]
fn tabs_on_own_child_edge_is_refused_before_operations(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let (extension, _) = setup(cx);
        cx.update(|cx| {
            extension.place(cx, "nested", "yard.tabs", "right", "children");
            extension.place(cx, "leaf", "rules.card", "nested", "children");
        });
        let saved = SavedLayout::new();
        cx.update(|cx| shell::set_layout_file(cx, saved.path.clone()));
        let window = {
            let __yard_open = cx.update(|cx| cx.open_window(Default::default(), shell::new_shell));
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
        cx.simulate_window_resize(window.into(), gpui::size(px(1200.), px(800.)));
        draw(window, cx);
        gpui::AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| {
                extension.set_hidden(window, cx, "d", true)
            })
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &*cx);
        let tab = visual.debug_bounds("TAB-nested").unwrap().center();
        visual.simulate_click(tab, Default::default());
        draw(window, cx);
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(150));
        let before = std::fs::read(&saved.path).unwrap();
        let nodes = [
            "root", "provider", "left", "a", "right", "nested", "leaf", "frame", "inside", "e",
        ];
        let bounds = nodes.map(|node| {
            gpui::AnyWindowHandle::from(window)
                .update(cx, |_, window, cx| shell::node_bounds(window, cx, node))
                .unwrap()
        });
        let lines_mark = collect_lines(trace).len();
        let groups_mark = trace.groups().len();
        drag(window, cx, "TAB-nested", "leaf", "top");
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(cx, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            1
        );
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(150));
        assert_eq!(std::fs::read(&saved.path).unwrap(), before);
        assert_eq!(
            bounds,
            nodes.map(|node| gpui::AnyWindowHandle::from(window)
                .update(cx, |_, window, cx| shell::node_bounds(window, cx, node))
                .unwrap())
        );
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(cx, |_, window, cx| shell::selected_tab(window, cx, "right"))
                .unwrap()
                .unwrap()
                .as_str(),
            "nested"
        );
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(cx, |_, window, cx| shell::selected_tab(
                    window, cx, "nested"
                ))
                .unwrap()
                .unwrap()
                .as_str(),
            "leaf"
        );
        let lines = collect_lines(trace);
        let infos: Vec<_> = lines[lines_mark..]
            .iter()
            .filter(|line| line.contains(": INFO"))
            .collect();
        assert_eq!(infos.len(), 1, "{infos:?}");
        assert!(
            infos[0].contains("moving a node onto itself would make a cycle"),
            "{infos:?}"
        );
        let groups = trace.groups();
        assert!(
            !groups[groups_mark..]
                .iter()
                .any(|group| group.name == "layout-op" || group.name == "split-on-drop"),
            "{groups:?}"
        );
    });
}
