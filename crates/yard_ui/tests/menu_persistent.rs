#[allow(dead_code)]
#[path = "support/text_input_state_platform.rs"]
mod a11y_platform;
#[allow(dead_code)]
#[path = "support/menu.rs"]
mod support;

use gpui::{
    AppContext, Context, FocusHandle, InteractiveElement, IntoElement, Modifiers, MouseButton,
    MouseDownEvent, MouseUpEvent, ParentElement, PlatformInput, Render, Styled, TestAppContext,
    Window,
    accesskit::{Action, Node, NodeId, Role, Toggled, TreeUpdate},
    div, point, px,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use support::{Fixture, Rename, target};
use yard_ui::{Menu, MenuAccessibility, OverlayCloseReason, close_window_overlay};

fn host(cx: &mut TestAppContext) -> Fixture {
    Fixture::open(cx, |host, _, _| target(host, "Archive").into_any_element())
}

fn open(fixture: &mut Fixture, build: impl Fn(Menu) -> Menu + 'static) {
    fixture.visual.update(|window, cx| {
        Menu::persistent("columns", window, cx, move |menu, _, _| build(menu)).open(
            window,
            cx,
            point(px(170.), px(40.)),
        );
    });
    fixture.draw();
    nodes(fixture);
}

fn nodes(fixture: &mut Fixture) -> MenuAccessibility {
    fixture
        .visual
        .update(|window, cx| Menu::a11y_nodes(window, cx).expect("menu should stay open"))
}

fn row<'a>(rows: &'a [(NodeId, Node)], label: &str) -> &'a (NodeId, Node) {
    rows.iter()
        .find(|(_, node)| node.label() == Some(label))
        .unwrap_or_else(|| panic!("missing row {label}"))
}

fn selected(fixture: &mut Fixture, label: &str) -> NodeId {
    let (_, menu, rows) = nodes(fixture);
    let id = row(&rows, label).0;
    assert_eq!(
        menu.active_descendant(),
        Some(id),
        "expected selection on {label}"
    );
    id
}

fn assert_closed(fixture: &mut Fixture) {
    assert!(
        fixture
            .visual
            .update(|window, cx| Menu::a11y_nodes(window, cx).is_none())
    );
}

fn center(fixture: &mut Fixture, label: &str) -> gpui::Point<gpui::Pixels> {
    let bounds = row(&nodes(fixture).2, label)
        .1
        .bounds()
        .expect("visible row");
    let scale = fixture.visual.update(|window, _| window.scale_factor());
    point(
        px((bounds.x0 + bounds.x1) as f32 / (2. * scale)),
        px((bounds.y0 + bounds.y1) as f32 / (2. * scale)),
    )
}

const COLUMNS: [&str; 3] = ["Name", "Size", "Date"];
type Counts = Rc<Cell<[u32; 3]>>;

fn columns(mut menu: Menu, counts: &Counts) -> Menu {
    let [name, size, _] = counts.get();
    if name > size {
        menu = menu.entry("Extra", |_, _| panic!("wrong row activated"));
    }
    for (i, label) in COLUMNS.into_iter().enumerate() {
        let counts = counts.clone();
        let checked = (counts.get()[i] % 2 == 1) != (label == "Size");
        menu = menu.check(label, checked, move |_, _| {
            let mut next = counts.get();
            next[i] += 1;
            counts.set(next);
        });
    }
    menu
}

fn assert_columns(rows: &[(NodeId, Node)], counts: &Counts, choices: usize) {
    assert_eq!(counts.get(), [0, 1, 2].map(|i| u32::from(i < choices)));
    assert_eq!(
        rows.iter().any(|(_, node)| node.label() == Some("Extra")),
        choices == 1,
        "Extra should appear after Name and disappear after Size"
    );
    let marks = [
        [false, true, false],
        [true, true, false],
        [true, false, false],
        [true, false, true],
    ];
    for (label, checked) in COLUMNS.into_iter().zip(marks[choices]) {
        let (_, node) = row(rows, label);
        assert_eq!(node.role(), Role::MenuItemCheckBox);
        assert_eq!(
            node.toggled(),
            Some(if checked {
                Toggled::True
            } else {
                Toggled::False
            }),
            "{label}"
        );
    }
}

fn choose_three(cx: &mut TestAppContext, key: Option<&str>) {
    let mut fixture = host(cx);
    let counts = Counts::default();
    let state = counts.clone();
    open(&mut fixture, move |menu| columns(menu, &state));
    assert_columns(&nodes(&mut fixture).2, &counts, 0);
    for (i, label) in COLUMNS.into_iter().enumerate() {
        if let Some(key) = key {
            if i > 0 {
                fixture.key("down");
            }
            let id = selected(&mut fixture, label);
            fixture.key(key);
            assert_eq!(selected(&mut fixture, label), id);
        } else {
            let position = center(&mut fixture, label);
            fixture
                .visual
                .simulate_click(position, Modifiers::default());
            fixture.draw();
        }
        assert_columns(&nodes(&mut fixture).2, &counts, i + 1);
    }
}

#[gpui::test]
fn click_changes_three_checks_in_one_opening(cx: &mut TestAppContext) {
    choose_three(cx, None);
}

#[gpui::test]
fn enter_keeps_selection_as_rows_appear_and_disappear_above_it(cx: &mut TestAppContext) {
    choose_three(cx, Some("enter"));
}

#[gpui::test]
fn space_changes_three_checks_in_one_opening(cx: &mut TestAppContext) {
    choose_three(cx, Some("space"));
}

#[test]
fn screen_reader_click_updates_checks_and_preserves_the_focused_node() {
    fn focused(tree: &TreeUpdate) -> NodeId {
        let tree = accesskit_consumer::Tree::new(tree.clone(), true);
        tree.state()
            .focus()
            .expect("screen reader focus")
            .locate()
            .0
    }

    struct Host(FocusHandle);
    impl Render for Host {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .track_focus(&self.0)
                .child(yard_ui::render_menu_overlay(&self.0, window, cx))
        }
    }

    a11y_platform::run_with_text_input_probe(
        |cx| {
            yard_settings::init(cx);
            yard_i18n::init(cx);
            yard_ui::init(cx);
        },
        |probe, cx| async move {
            let handle = cx
                .update(|cx| {
                    cx.open_window(Default::default(), |_, cx| {
                        cx.new(|cx| Host(cx.focus_handle()))
                    })
                })
                .await
                .unwrap();
            let handle = gpui::AnyWindowHandle::from(handle);
            probe.activate_a11y();
            let counts = Counts::default();
            let state = counts.clone();
            cx.update(|cx| {
                handle
                    .update(cx, |_, window, cx| {
                        Menu::persistent("columns", window, cx, move |menu, _, _| {
                            columns(menu, &state)
                        })
                        .open(window, cx, point(px(20.), px(20.)));
                    })
                    .unwrap()
            });
            let draw = async || {
                probe.settle(&cx).await;
                cx.update(|cx| {
                    handle
                        .update(cx, |_, window, cx| {
                            window.refresh();
                            window.draw(cx).clear(cx);
                        })
                        .unwrap()
                });
                probe.settle(&cx).await;
                probe.a11y_tree()
            };

            let mut tree = draw().await;
            assert_columns(&tree.nodes, &counts, 0);
            for (i, label) in COLUMNS.into_iter().enumerate() {
                if i > 0 {
                    probe.key("down");
                    tree = draw().await;
                }
                let (id, node) = row(&tree.nodes, label);
                let id = *id;
                assert!(node.supports_action(Action::Click));
                assert_eq!(focused(&tree), id);
                probe.a11y_action(Action::Click, id);
                tree = draw().await;
                assert!(
                    tree.nodes.iter().any(|(_, node)| node.role() == Role::Menu),
                    "menu should stay open after Click"
                );
                assert_columns(&tree.nodes, &counts, i + 1);
                assert_eq!(row(&tree.nodes, label).0, id);
                assert_eq!(focused(&tree), id);
            }
        },
    );
}

#[gpui::test]
fn dismissal_returns_focus_to_the_trigger(cx: &mut TestAppContext) {
    for dismiss in ["escape", "tab", "outside", "inactive"] {
        let mut fixture = host(cx);
        let trigger = fixture.focused().unwrap();
        open(&mut fixture, |menu| {
            menu.check("Name", false, |_, _| panic!("unexpected choice"))
        });
        assert_ne!(fixture.focused(), Some(trigger.clone()));
        match dismiss {
            "outside" => fixture.click("context-target"),
            "inactive" => {
                fixture.visual.deactivate_window();
                fixture.draw();
            }
            key => fixture.key(key),
        }
        assert_closed(&mut fixture);
        assert_eq!(fixture.focused(), Some(trigger), "{dismiss}");
    }
}

#[gpui::test]
fn commands_and_ordinary_checks_run_once_and_close(cx: &mut TestAppContext) {
    for kind in ["entry", "rename", "ordinary check"] {
        let mut fixture = host(cx);
        let target = fixture.focused().unwrap();
        let hits = fixture
            .root
            .read_with(&fixture.visual, |host, _| host.hits.clone());
        let runs = hits.clone();
        match kind {
            "entry" => open(&mut fixture, move |menu| {
                let runs = runs.clone();
                menu.entry("Reset", move |_, _| runs.borrow_mut().push(kind))
            }),
            "rename" => open(&mut fixture, move |menu| {
                menu.action("Rename", Box::new(Rename), Some(target.clone()))
            }),
            _ => {
                fixture.visual.update(|window, cx| {
                    Menu::new("columns")
                        .check("Name", false, move |_, _| runs.borrow_mut().push(kind))
                        .open(window, cx, point(px(20.), px(20.)));
                });
                fixture.draw();
            }
        }
        fixture.key("enter");
        assert_eq!(*hits.borrow(), [kind]);
        assert_closed(&mut fixture);
    }
}

#[gpui::test]
fn removed_selection_moves_to_the_nearest_enabled_row_or_none(cx: &mut TestAppContext) {
    for expected in [Some("Previous"), Some("Next"), None] {
        let mut fixture = host(cx);
        let removed = Rc::new(Cell::new(false));
        open(&mut fixture, move |menu| {
            let mut menu = menu
                .entry("First", |_, _| {})
                .disabled(expected.is_none())
                .separator()
                .entry("Previous", |_, _| {})
                .disabled(expected != Some("Previous"));
            if !removed.get() {
                let removed = removed.clone();
                menu = menu.check("Hide", false, move |_, _| removed.set(true));
            }
            menu.separator()
                .header("Others")
                .entry("Next", |_, _| {})
                .disabled(expected.is_none())
                .entry("Last", |_, _| {})
                .disabled(expected.is_none())
        });
        fixture.key("h");
        selected(&mut fixture, "Hide");
        fixture.key("enter");
        let (_, menu, rows) = nodes(&mut fixture);
        assert!(!rows.iter().any(|(_, node)| node.label() == Some("Hide")));
        assert_eq!(
            menu.active_descendant(),
            expected.map(|label| row(&rows, label).0),
            "{expected:?}"
        );
    }
}

#[gpui::test]
fn checking_a_middle_row_keeps_the_scroll_position(cx: &mut TestAppContext) {
    let mut fixture = host(cx);
    let checked = Rc::new(Cell::new(false));
    open(&mut fixture, move |menu| {
        (0..41).fold(menu, |menu, i| {
            if i == 20 {
                let checked = checked.clone();
                menu.check("Middle", checked.get(), move |_, _| checked.set(true))
            } else {
                menu.entry(format!("Row {i}"), |_, _| {})
            }
        })
    });
    for key in ["m", "down", "down", "up", "up"] {
        fixture.key(key);
    }
    selected(&mut fixture, "Middle");
    let (_, _, before) = nodes(&mut fixture);
    assert!(before.first().unwrap().1.bounds().is_none());
    assert!(before.last().unwrap().1.bounds().is_none());
    for label in ["Row 19", "Middle", "Row 21"] {
        assert!(row(&before, label).1.bounds().is_some());
    }
    fixture.key("space");
    let (_, _, after) = nodes(&mut fixture);
    assert_eq!(row(&after, "Middle").1.toggled(), Some(Toggled::True));
    for label in ["Row 19", "Middle", "Row 21"] {
        let top = |rows: &[(NodeId, Node)]| row(rows, label).1.bounds().unwrap().y0;
        assert_eq!(top(&after), top(&before), "{label} shifted");
    }
}

#[gpui::test]
fn submenu_check_follows_its_parent_and_updates_in_place(cx: &mut TestAppContext) {
    let mut fixture = host(cx);
    let checked = Rc::new(Cell::new(false));
    open(&mut fixture, move |mut menu| {
        if checked.get() {
            menu = menu.entry("Extra", |_, _| {});
        }
        menu.submenu("Columns", |sub| {
            let checked = checked.clone();
            sub.check("Size", checked.get(), move |_, _| {
                checked.set(!checked.get())
            })
        })
    });
    fixture.key("right");
    for expected in [Toggled::True, Toggled::False] {
        fixture.key("space");
        selected(&mut fixture, "Columns");
        assert_eq!(
            row(&nodes(&mut fixture).2, "Columns").1.is_expanded(),
            Some(true)
        );
        let (_, _, rows) = fixture
            .visual
            .update(|window, cx| Menu::submenu_a11y_nodes(window, cx).expect("open submenu"));
        assert_eq!(row(&rows, "Size").1.toggled(), Some(expected));
    }
}

#[gpui::test]
fn lost_or_disabled_submenu_returns_keys_to_parent(cx: &mut TestAppContext) {
    for remove in [true, false] {
        let mut fixture = host(cx);
        let changed = Rc::new(Cell::new(false));
        open(&mut fixture, move |mut menu| {
            if !changed.get() || !remove {
                menu = menu
                    .submenu("Columns", |sub| {
                        let changed = changed.clone();
                        sub.check("Hide", false, move |_, _| changed.set(true))
                    })
                    .disabled(changed.get());
            }
            menu.entry("Reset", |_, _| {}).entry("Done", |_, _| {})
        });
        fixture.key("right");
        assert!(
            fixture
                .visual
                .update(|window, cx| Menu::submenu_a11y_nodes(window, cx).is_some())
        );
        fixture.key("enter");
        let (_, _, rows) = nodes(&mut fixture);
        let parent = rows
            .iter()
            .find(|(_, node)| node.label() == Some("Columns"));
        if remove {
            assert!(parent.is_none());
        } else {
            let (_, parent) = parent.unwrap();
            assert!(parent.is_disabled());
            assert_eq!(parent.is_expanded(), Some(false));
        }
        assert!(
            fixture
                .visual
                .update(|window, cx| Menu::submenu_a11y_nodes(window, cx).is_none())
        );
        selected(&mut fixture, "Reset");
        fixture.key("down");
        selected(&mut fixture, "Done");
    }
}

#[gpui::test]
fn choice_runs_before_the_next_build(cx: &mut TestAppContext) {
    let mut fixture = host(cx);
    let events = Rc::new(RefCell::new(Vec::new()));
    let log = events.clone();
    open(&mut fixture, move |menu| {
        log.borrow_mut().push("build");
        let log = log.clone();
        menu.check("Size", false, move |_, _| log.borrow_mut().push("choice"))
    });
    fixture.key("enter");
    assert_eq!(*events.borrow(), ["build", "choice", "build"]);
}

#[gpui::test]
fn closing_replacing_or_removing_the_window_skips_the_rebuild(cx: &mut TestAppContext) {
    for effect in ["close", "replace", "remove window"] {
        let mut fixture = host(cx);
        let events = Rc::new(RefCell::new(Vec::new()));
        let log = events.clone();
        open(&mut fixture, move |menu| {
            log.borrow_mut().push("build");
            let log = log.clone();
            menu.check("Size", false, move |window, cx| {
                log.borrow_mut().push("choice");
                match effect {
                    "close" => close_window_overlay(window, cx, OverlayCloseReason::Dismiss),
                    "replace" => Menu::new("columns").entry("Replacement", |_, _| {}).open(
                        window,
                        cx,
                        point(px(30.), px(30.)),
                    ),
                    _ => window.remove_window(),
                }
            })
        });
        // A key-up or draw would address a window the handler may have removed.
        let handle = fixture.visual.update(|window, cx| {
            let handle = window.window_handle();
            window.dispatch_keystroke(gpui::Keystroke::parse("enter").unwrap(), cx);
            handle
        });
        fixture.visual.run_until_parked();
        assert_eq!(*events.borrow(), ["build", "choice"], "{effect}");
        if effect == "remove window" {
            assert!(!cx.windows().contains(&handle));
        } else {
            fixture.draw();
            if effect == "close" {
                assert_closed(&mut fixture);
            } else {
                selected(&mut fixture, "Replacement");
            }
        }
    }
}

#[gpui::test]
fn two_clicks_before_redraw_run_the_original_rows_even_when_the_second_moves(
    cx: &mut TestAppContext,
) {
    let mut fixture = host(cx);
    let counts = Counts::default();
    let state = counts.clone();
    open(&mut fixture, move |menu| columns(menu, &state));
    let positions = ["Name", "Size"].map(|label| center(&mut fixture, label));
    fixture.visual.update(|window, cx| {
        for position in positions {
            window.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    position,
                    modifiers: Modifiers::default(),
                    button: MouseButton::Left,
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
            window.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    position,
                    modifiers: Modifiers::default(),
                    button: MouseButton::Left,
                    click_count: 1,
                }),
                cx,
            );
        }
    });
    fixture.draw();
    assert_eq!(counts.get(), [1, 1, 0]);
    assert_columns(&nodes(&mut fixture).2, &counts, 2);
}
