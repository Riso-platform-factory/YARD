#[allow(dead_code)]
#[path = "support/menu.rs"]
mod support;

#[cfg(target_os = "macos")]
use gpui::MouseButton;
use gpui::{
    InteractiveElement, IntoElement, Modifiers, ParentElement, StatefulInteractiveElement, Styled,
    TestAppContext,
    accesskit::{HasPopup, Node, NodeId, Role},
    div, point, px,
};
use std::{cell::RefCell, rc::Rc};
use support::Fixture;
use yard_ui::{ContextMenuExt, Dropdown, Menu, MenuButton};

fn a11y(fixture: &mut Fixture) -> (NodeId, Node, Vec<(NodeId, Node)>) {
    fixture
        .visual
        .update(|window, cx| Menu::a11y_nodes(window, cx).expect("open menu"))
}

fn active_label(fixture: &mut Fixture) -> Option<String> {
    let (_, root, rows) = a11y(fixture);
    let id = root.active_descendant()?;
    rows.iter()
        .find(|(row_id, _)| *row_id == id)
        .and_then(|(_, node)| node.label())
        .map(str::to_owned)
}

fn painted_selected_row(fixture: &mut Fixture) -> bool {
    const ROW_SELECTORS: &[&str] = &[
        "menu-row-0",
        "menu-row-1",
        "menu-row-2",
        "menu-row-3",
        "menu-row-4",
    ];
    let count = a11y(fixture).2.len();
    let row_bounds: Vec<_> = ROW_SELECTORS
        .iter()
        .take(count)
        .filter_map(|selector| fixture.visual.debug_bounds(selector))
        .collect();
    fixture.visual.update(|window, cx| {
        let selected =
            gpui::Background::from(yard_ui::color("ghost_element_selected", cx).unwrap());
        let scale = window.scale_factor();
        window.painted_quads().iter().any(|quad| {
            if quad.background != selected {
                return false;
            }
            let rect = quad.bounds.map(|pixel| px(pixel.as_f32() / scale));
            row_bounds.iter().any(|row| row.contains(&rect.center()))
        })
    })
}

fn assert_open(fixture: &mut Fixture) {
    fixture.bounds("menu-surface");
}

fn build_menu(hits: Rc<RefCell<Vec<&'static str>>>, first_submenu: bool) -> Menu {
    let alpha_hits = hits.clone();
    let beta_hits = hits.clone();
    let mut menu = Menu::new("opening-menu")
        .header("Section")
        .entry("Disabled", |_, _| {})
        .disabled(true);
    if first_submenu {
        let sub_hits = hits.clone();
        menu = menu.submenu("Share", move |sub| {
            sub.entry("Mail", move |_, _| sub_hits.borrow_mut().push("mail"))
        });
    } else {
        menu = menu.entry("Alpha", move |_, _| alpha_hits.borrow_mut().push("alpha"));
    }
    menu.entry("Beta", move |_, _| beta_hits.borrow_mut().push("beta"))
}

#[derive(Clone, Copy, Debug)]
enum OpenKind {
    RightClick,
    #[cfg(target_os = "macos")]
    ControlClick,
    MenuButtonClick,
    MenuButtonEnter,
    MenuButtonSpace,
    MenuButtonDown,
    ShiftF10,
    #[cfg(not(target_os = "macos"))]
    MenuKey,
    Accessibility,
    CodeOpen,
    DropdownClick,
}

impl OpenKind {
    fn expects_selection(self) -> bool {
        !matches!(self, Self::RightClick | Self::MenuButtonClick) && {
            #[cfg(target_os = "macos")]
            {
                !matches!(self, Self::ControlClick)
            }
            #[cfg(not(target_os = "macos"))]
            {
                true
            }
        }
    }

    fn is_dropdown(self) -> bool {
        matches!(self, Self::DropdownClick)
    }
}

fn open_via(fixture: &mut Fixture, kind: OpenKind, first_submenu: bool) {
    let hits = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.hits.clone());
    let target_focus = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.target.clone());
    match kind {
        OpenKind::RightClick => {
            let at = fixture.bounds("open-target").center();
            fixture.right_click(at, Modifiers::default());
        }
        #[cfg(target_os = "macos")]
        OpenKind::ControlClick => {
            let at = fixture.bounds("open-target").center();
            let control = Modifiers {
                control: true,
                ..Modifiers::default()
            };
            fixture
                .visual
                .simulate_mouse_down(at, MouseButton::Left, control);
            fixture
                .visual
                .simulate_mouse_up(at, MouseButton::Left, control);
            fixture.draw();
        }
        OpenKind::MenuButtonClick => {
            fixture.click("open-button");
        }
        OpenKind::MenuButtonEnter | OpenKind::MenuButtonSpace | OpenKind::MenuButtonDown => {
            fixture.focus(&target_focus);
            fixture.key("tab");
            fixture.visual.update(|window, cx| window.focus_next(cx));
            fixture.draw();
            assert_ne!(
                fixture.focused(),
                Some(target_focus),
                "precondition: focus moved to MenuButton"
            );
            let key = match kind {
                OpenKind::MenuButtonEnter => "enter",
                OpenKind::MenuButtonSpace => "space",
                OpenKind::MenuButtonDown => "down",
                _ => unreachable!(),
            };
            fixture.key(key);
        }
        OpenKind::ShiftF10 => {
            fixture.focus(&target_focus);
            fixture.key("shift-f10");
        }
        #[cfg(not(target_os = "macos"))]
        OpenKind::MenuKey => {
            fixture.focus(&target_focus);
            fixture.key("menu");
        }
        OpenKind::Accessibility => {
            fixture.focus(&target_focus);
            fixture.visual.update(|window, cx| {
                yard_ui::show_context_menu_for_element(&target_focus, window, cx);
            });
            fixture.draw();
        }
        OpenKind::CodeOpen => {
            fixture.visual.update(|window, cx| {
                build_menu(hits, first_submenu).open(window, cx, point(px(60.), px(60.)));
            });
            fixture.draw();
        }
        OpenKind::DropdownClick => {
            fixture.click("open-dropdown");
            for _ in 0..3 {
                fixture
                    .visual
                    .update(|window, cx| window.simulate_next_frame(cx));
                fixture.draw();
            }
        }
    }
    assert_open(fixture);
}

fn open_fixture(cx: &mut TestAppContext, first_submenu: bool) -> Fixture {
    Fixture::open(cx, move |host, _, _| {
        let target_focus = host.target.clone();
        let target_hits = host.hits.clone();
        let button_hits = host.hits.clone();
        let dropdown_hits = host.hits.clone();
        div()
            .size_full()
            .relative()
            .child(
                div()
                    .id("open-target")
                    .role(Role::Button)
                    .aria_label("Target")
                    .debug_selector(|| "open-target".into())
                    .absolute()
                    .top(px(55.))
                    .left(px(35.))
                    .w(px(120.))
                    .h(px(34.))
                    .track_focus(&target_focus)
                    .context_menu(move |_, _, _| build_menu(target_hits.clone(), first_submenu))
                    .child("Target"),
            )
            .child(
                div()
                    .absolute()
                    .top(px(12.))
                    .left(px(35.))
                    .debug_selector(|| "open-button".into())
                    .child(
                        MenuButton::new("opening-button", "Actions")
                            .menu(move |_, _| build_menu(button_hits.clone(), first_submenu)),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .top(px(12.))
                    .left(px(160.))
                    .debug_selector(|| "open-dropdown".into())
                    .child(
                        Dropdown::new(
                            "opening-dropdown",
                            "Choice",
                            vec!["Alpha".into(), "Beta".into()],
                            Some(1),
                        )
                        .on_select(move |index, _, _| {
                            let label = if index == 0 { "alpha" } else { "beta" };
                            dropdown_hits.borrow_mut().push(label);
                        }),
                    ),
            )
            .into_any_element()
    })
}

#[gpui::test]
fn opening_selection_depends_on_how_the_menu_was_opened(cx: &mut TestAppContext) {
    let cases: &[OpenKind] = &[
        OpenKind::RightClick,
        #[cfg(target_os = "macos")]
        OpenKind::ControlClick,
        OpenKind::MenuButtonClick,
        OpenKind::MenuButtonEnter,
        OpenKind::MenuButtonSpace,
        OpenKind::MenuButtonDown,
        OpenKind::ShiftF10,
        #[cfg(not(target_os = "macos"))]
        OpenKind::MenuKey,
        OpenKind::Accessibility,
        OpenKind::CodeOpen,
        OpenKind::DropdownClick,
    ];

    for &kind in cases {
        let mut fixture = open_fixture(cx, false);
        let origin = fixture
            .root
            .read_with(&fixture.visual, |host, _| host.target.clone());
        open_via(&mut fixture, kind, false);

        if kind.expects_selection() {
            let expected = if kind.is_dropdown() { "Beta" } else { "Alpha" };
            assert_eq!(
                active_label(&mut fixture).as_deref(),
                Some(expected),
                "{kind:?}: expected initial selection {expected:?}"
            );
            fixture.key("escape");
            assert!(fixture.visual.debug_bounds("menu-surface").is_none());
            continue;
        }

        assert_eq!(
            active_label(&mut fixture),
            None,
            "{kind:?}: pointer-opened menu must have no active descendant"
        );
        assert!(
            !painted_selected_row(&mut fixture),
            "{kind:?}: pointer-opened menu must not highlight any row"
        );
        assert_ne!(
            fixture.focused(),
            Some(origin),
            "{kind:?}: focus must move into the open menu"
        );

        // Enter, Space, and Right leave the menu open and run nothing when no row is selected.
        for noop in ["enter", "space", "right"] {
            fixture.key(noop);
            assert_open(&mut fixture);
            assert!(fixture.visual.debug_bounds("menu-submenu").is_none());
            assert_eq!(active_label(&mut fixture), None, "{kind:?} after {noop}");
            assert!(
                fixture
                    .root
                    .read_with(&fixture.visual, |host, _| host.hits.borrow().is_empty()),
                "{kind:?} after {noop} must run nothing"
            );
        }

        // Down selects the first selectable row, skipping the leading header and disabled row.
        fixture.key("down");
        assert_eq!(
            active_label(&mut fixture).as_deref(),
            Some("Alpha"),
            "{kind:?}: down selects first selectable row"
        );
        fixture.key("escape");

        // Up selects the last selectable row.
        open_via(&mut fixture, kind, false);
        assert_eq!(
            active_label(&mut fixture),
            None,
            "{kind:?}: reopened unselected"
        );
        fixture.key("up");
        assert_eq!(
            active_label(&mut fixture).as_deref(),
            Some("Beta"),
            "{kind:?}: up selects last selectable row"
        );
        fixture.key("escape");

        // Typing a letter searches from the first row.
        open_via(&mut fixture, kind, false);
        fixture.key("b");
        assert_eq!(
            active_label(&mut fixture).as_deref(),
            Some("Beta"),
            "{kind:?}: typing 'b' searches from the first row"
        );
        fixture.key("escape");
    }

    // With a submenu as the first selectable row, Right/Enter/Space must not open it either.
    let pointer_cases: &[OpenKind] = &[
        OpenKind::RightClick,
        #[cfg(target_os = "macos")]
        OpenKind::ControlClick,
        OpenKind::MenuButtonClick,
    ];
    for &kind in pointer_cases {
        let mut fixture = open_fixture(cx, true);
        open_via(&mut fixture, kind, true);
        assert_eq!(active_label(&mut fixture), None, "{kind:?} submenu menu");
        for noop in ["enter", "space", "right"] {
            fixture.key(noop);
            assert_open(&mut fixture);
            assert!(
                fixture.visual.debug_bounds("menu-submenu").is_none(),
                "{kind:?}: {noop} must not open a submenu when nothing is selected"
            );
        }
        fixture.key("down");
        assert_eq!(active_label(&mut fixture).as_deref(), Some("Share"));
        fixture.key("right");
        fixture.bounds("menu-submenu");
    }
}

#[gpui::test]
fn second_level_submenu_is_omitted_while_siblings_work(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |_, _, _| div().into_any_element());
    let hits = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.hits.clone());
    fixture.visual.update(|window, cx| {
        let before_hits = hits.clone();
        let after_hits = hits.clone();
        Menu::new("parent-menu")
            .submenu("Level one", move |sub| {
                sub.entry("Before", move |_, _| {
                    before_hits.borrow_mut().push("before")
                })
                .submenu("Nested", |deep| deep.entry("Deep", |_, _| {}))
                .entry("After", move |_, _| after_hits.borrow_mut().push("after"))
            })
            .open(window, cx, point(px(40.), px(40.)));
    });
    fixture.draw();
    fixture.key("right");
    fixture.bounds("menu-submenu");

    let (_, _, sub_rows) = fixture
        .visual
        .update(|window, cx| Menu::submenu_a11y_nodes(window, cx).expect("open submenu"));
    let labels: Vec<_> = sub_rows.iter().map(|(_, node)| node.label()).collect();
    assert_eq!(
        labels,
        [Some("Before"), Some("After")],
        "second-level submenu row must be omitted"
    );
    assert!(
        sub_rows
            .iter()
            .all(|(_, node)| node.has_popup() != Some(HasPopup::Menu)),
        "no submenu row may advertise a popup menu"
    );

    // Both surviving siblings still activate.
    fixture.key("enter");
    assert!(fixture.visual.debug_bounds("menu-surface").is_none());

    fixture.visual.update(|window, cx| {
        let before_hits = hits.clone();
        let after_hits = hits.clone();
        Menu::new("parent-menu")
            .submenu("Level one", move |sub| {
                sub.entry("Before", move |_, _| {
                    before_hits.borrow_mut().push("before")
                })
                .submenu("Nested", |deep| deep.entry("Deep", |_, _| {}))
                .entry("After", move |_, _| after_hits.borrow_mut().push("after"))
            })
            .open(window, cx, point(px(40.), px(40.)));
    });
    fixture.draw();
    fixture.key("right");
    fixture.key("down");
    fixture.key("enter");
    assert_eq!(
        fixture
            .root
            .read_with(&fixture.visual, |host, _| host.hits.borrow().clone()),
        ["before", "after"]
    );
}
