#[allow(dead_code)]
#[path = "support/menu.rs"]
mod support;

use accesskit_consumer::Tree as ConsumerTree;
// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
use gpui::{
    InteractiveElement, IntoElement, Modifiers, MouseButton, ParentElement, Styled, TestAppContext,
    accesskit::{Action, HasPopup, Node, NodeId, Role, Toggled, Tree, TreeId, TreeUpdate},
    div, point,
    prelude::FluentBuilder,
    px,
};
use std::time::Duration;
use support::{Fixture, button, target};
use yard_ui::{ContextMenuExt, Menu, MenuButton};

fn open(cx: &mut TestAppContext) -> Fixture {
    Fixture::open(cx, |host, _, _| target(host, "Archive").into_any_element())
}

fn nodes(fixture: &mut Fixture) -> (NodeId, Node, Vec<(NodeId, Node)>) {
    fixture
        .visual
        .update(|window, cx| Menu::a11y_nodes(window, cx).expect("open menu"))
}

#[gpui::test]
fn menu_row_exposes_its_accessible_description(cx: &mut TestAppContext) {
    let mut fixture = open(cx);
    fixture.visual.update(|window, cx| {
        Menu::new("described-menu")
            .entry("Always on Top", |_, _| {})
            .description("Always on top is unavailable")
            .disabled(true)
            .open(window, cx, point(px(30.), px(40.)));
    });
    fixture.draw();

    let (_, _, rows) = nodes(&mut fixture);
    assert_eq!(rows[0].1.label(), Some("Always on Top"));
    assert_eq!(
        rows[0].1.description(),
        Some("Always on top is unavailable")
    );
}

fn selected(fixture: &mut Fixture) -> String {
    let (_, root, items) = nodes(fixture);
    let id = root.active_descendant().expect("selected item");
    items
        .iter()
        .find(|(item, _)| *item == id)
        .unwrap()
        .1
        .label()
        .unwrap()
        .to_owned()
}

fn assert_closed(fixture: &mut Fixture) {
    assert!(fixture.visual.debug_bounds("menu-surface").is_none());
}

#[gpui::test]
fn menu_keys_wrap_skip_and_restore_focus_after_run_escape_or_tab(cx: &mut TestAppContext) {
    let mut fixture = open(cx);
    let origin = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.target.clone());
    fixture.key("shift-f10");
    assert_ne!(fixture.focused(), Some(origin.clone()));
    for (key, label) in [
        ("home", "Rename"),
        ("up", "Archive"),
        ("down", "Rename"),
        ("down", "Sort"),
        ("end", "Archive"),
        ("s", "Sort"),
        ("s", "Share"),
    ] {
        fixture.key(key);
        assert_eq!(selected(&mut fixture), label, "{key}");
    }
    fixture.key("home");
    fixture.key("enter");
    assert_closed(&mut fixture);
    assert_eq!(fixture.focused(), Some(origin.clone()));
    fixture.key("shift-f10");
    fixture.key("s");
    fixture.key("space");
    assert_closed(&mut fixture);
    assert_eq!(fixture.focused(), Some(origin.clone()));
    assert_eq!(
        fixture
            .root
            .read_with(&fixture.visual, |host, _| host.hits.borrow().clone()),
        ["rename", "sort"]
    );

    for key in ["escape", "tab"] {
        fixture.key("shift-f10");
        fixture.key(key);
        assert_closed(&mut fixture);
        assert_eq!(fixture.focused(), Some(origin.clone()), "{key}");
    }
}

#[gpui::test]
fn submenu_keys_open_navigate_back_and_run_the_child(cx: &mut TestAppContext) {
    let mut fixture = open(cx);
    fixture.key("shift-f10");
    fixture.key("end");
    fixture.key("up");
    assert_eq!(selected(&mut fixture), "Share");
    fixture.key("right");
    fixture.bounds("menu-submenu");
    let (_, _, rows) = nodes(&mut fixture);
    assert_eq!(
        rows.iter()
            .find(|(_, row)| row.label() == Some("Share"))
            .unwrap()
            .1
            .is_expanded(),
        Some(true)
    );
    fixture.key("left");
    assert!(fixture.visual.debug_bounds("menu-submenu").is_none());
    assert_eq!(selected(&mut fixture), "Share");
    fixture.key("enter");
    fixture.bounds("menu-submenu");
    fixture.key("escape");
    assert!(fixture.visual.debug_bounds("menu-submenu").is_none());
    fixture.bounds("menu-surface");
    fixture.key("right");
    fixture.key("enter");
    assert_closed(&mut fixture);
    assert_eq!(
        fixture
            .root
            .read_with(&fixture.visual, |host, _| host.hits.borrow().clone()),
        ["mail"]
    );
}

#[gpui::test]
fn pointer_hover_selects_and_opens_submenu_and_outside_click_reaches_its_target(
    cx: &mut TestAppContext,
) {
    let mut fixture = open(cx);
    let at = fixture.bounds("context-target").center();
    fixture.right_click(at, Modifiers::default());
    fixture.hover("menu-row-4");
    assert_eq!(selected(&mut fixture), "Sort");
    fixture.click("menu-row-4");
    assert_closed(&mut fixture);
    assert_eq!(
        fixture
            .root
            .read_with(&fixture.visual, |host, _| host.hits.borrow().clone()),
        ["sort"]
    );

    fixture.right_click(at, Modifiers::default());
    fixture.hover("menu-row-5");
    cx.dispatcher.advance_clock(Duration::from_secs(1));
    fixture.draw();
    fixture.bounds("menu-submenu");
    fixture.click("outside");
    assert_closed(&mut fixture);
    let (outside, clicks) = fixture.root.read_with(&fixture.visual, |host, _| {
        (host.outside.clone(), host.outside_clicks.get())
    });
    assert_eq!(clicks, 1);
    assert_eq!(fixture.focused(), Some(outside));
}

#[gpui::test]
fn context_target_opens_from_pointer_keyboard_and_accessibility(cx: &mut TestAppContext) {
    let mut fixture = open(cx);
    let target = fixture.bounds("context-target");
    let at = target.center();
    fixture.right_click(at, Modifiers::default());
    let pointer_menu = fixture.bounds("menu-surface");
    assert!(!pointer_menu.contains(&at));
    assert!((pointer_menu.left() - at.x).abs() <= px(8.));
    assert!((pointer_menu.top() - at.y).abs() <= px(8.));
    fixture.key("escape");

    #[cfg(target_os = "macos")]
    {
        // Exercise the raw GPUI Control-left path in addition to the right-button path.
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
        fixture.bounds("menu-surface");
        fixture.key("escape");
    }

    fixture.key("shift-f10");
    let keyboard_menu = fixture.bounds("menu-surface");
    assert!((keyboard_menu.left() - target.left()).abs() <= px(8.));
    assert!((keyboard_menu.top() - target.bottom()).abs() <= px(8.));
    fixture.key("escape");
    #[cfg(not(target_os = "macos"))]
    {
        fixture.key("menu");
        fixture.bounds("menu-surface");
        fixture.key("escape");
    }

    let focus = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.target.clone());
    fixture.visual.update(|window, cx| {
        yard_ui::show_context_menu_for_element(&focus, window, cx);
    });
    fixture.draw();
    fixture.bounds("menu-surface");
}

#[gpui::test]
fn menu_button_opens_from_click_and_each_activation_key(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |host, _, _| button(host).into_any_element());
    fixture.click("menu-button-host");
    fixture.bounds("menu-surface");
    let read = |fixture: &mut Fixture| {
        fixture
            .visual
            .update(|window, cx| MenuButton::new("menu-button", "Actions").a11y_node(window, cx))
    };
    let expanded = read(&mut fixture);
    assert_eq!(expanded.role(), Role::Button);
    assert_eq!(expanded.label(), Some("Actions"));
    assert_eq!(expanded.has_popup(), Some(HasPopup::Menu));
    assert_eq!(expanded.is_expanded(), Some(true));
    fixture.key("escape");
    let collapsed = read(&mut fixture);
    assert_eq!(collapsed.has_popup(), Some(HasPopup::Menu));
    assert_eq!(collapsed.is_expanded(), Some(false));
    let trigger = fixture.focused().expect("focus returned to button");
    for key in ["enter", "space", "down"] {
        fixture.key(key);
        assert_ne!(fixture.focused(), Some(trigger.clone()));
        fixture.bounds("menu-surface");
        fixture.key("escape");
        assert_eq!(fixture.focused(), Some(trigger.clone()));
    }
}

#[gpui::test]
fn placement_flips_independently_at_the_right_and_bottom_edges(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |_, _, _| gpui::div().into_any_element());
    for (at, left, above) in [
        (point(px(428.), px(35.)), true, false),
        (point(px(55.), px(258.)), false, true),
        (point(px(428.), px(258.)), true, true),
    ] {
        fixture.visual.update(|window, cx| {
            Menu::new("edge")
                .entry("Wide menu row", |_, _| {})
                .open(window, cx, at)
        });
        fixture.draw();
        let menu = fixture.bounds("menu-surface");
        assert!(menu.left() >= px(8.) && menu.top() >= px(8.));
        assert!(menu.right() <= px(422.) && menu.bottom() <= px(252.));
        assert!(if left {
            menu.right() <= at.x
        } else {
            menu.left() >= at.x
        });
        assert!(if above {
            menu.bottom() <= at.y
        } else {
            menu.top() >= at.y
        });
        assert!(!menu.contains(&at));
        fixture.key("escape");
    }
}

#[gpui::test]
fn long_menu_scrolls_selected_row_into_the_viewport(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |_, _, _| gpui::div().into_any_element());
    fixture.visual.update(|window, cx| {
        let menu = (0..62).fold(Menu::new("long"), |menu, index| {
            menu.entry(format!("Line {index}"), |_, _| {})
        });
        menu.open(window, cx, point(px(40.), px(30.)));
    });
    fixture.draw();
    let viewport = fixture.bounds("menu-surface");
    assert!(viewport.top() >= px(8.) && viewport.bottom() <= px(252.));
    let first = fixture.bounds("menu-row-0");
    assert!(viewport.contains(&first.center()));
    fixture.key("end");
    assert_eq!(selected(&mut fixture), "Line 61");
    let viewport = fixture.bounds("menu-surface");
    let last = fixture.bounds("menu-row-61");
    assert!(
        viewport.contains(&last.center()),
        "{last:?} outside {viewport:?}"
    );
    fixture.key("home");
    assert_eq!(selected(&mut fixture), "Line 0");
    let first = fixture.bounds("menu-row-0");
    assert!(fixture.bounds("menu-surface").contains(&first.center()));
}

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
#[gpui::test]
fn open_menu_exposes_roles_labels_states_shortcut_and_active_descendant(cx: &mut TestAppContext) {
    let mut fixture = open(cx);
    fixture.key("shift-f10");
    fixture.key("home");
    let (id, root, rows) = nodes(&mut fixture);
    assert_eq!(root.role(), Role::Menu);
    let row = |label: &str| {
        rows.iter()
            .find(|(_, row)| row.label() == Some(label))
            .unwrap()
    };
    assert_eq!(row("Rename").1.role(), Role::MenuItem);
    assert_eq!(
        row("Rename")
            .1
            .keyboard_shortcut()
            .map(str::to_lowercase)
            .as_deref(),
        Some("f2")
    );
    assert_eq!(root.active_descendant(), Some(row("Rename").0));
    assert_eq!(row("Sort").1.role(), Role::MenuItemCheckBox);
    assert_eq!(row("Sort").1.toggled(), Some(Toggled::True));
    assert!(row("Remove").1.is_disabled());
    assert!(row("Share").1.has_popup().is_some());
    assert_eq!(row("Share").1.is_expanded(), Some(false));

    let mut nodes = vec![(id, root)];
    nodes.extend(rows);
    let tree = ConsumerTree::new(
        TreeUpdate {
            nodes,
            tree: Some(Tree::new(id)),
            tree_id: TreeId::ROOT,
            focus: id,
        },
        true,
    );
    assert_eq!(tree.state().root().role(), Role::Menu);
    assert_eq!(
        tree.state().focus().unwrap().label().as_deref(),
        Some("Rename")
    );
}

fn long_menu(menu: Menu) -> Menu {
    (0..20).fold(menu, |menu, index| {
        menu.entry(format!("Line {index}"), |_, _| {})
    })
}

fn tall_target(cx: &mut TestAppContext) -> Fixture {
    Fixture::open(cx, |host, _, _| {
        div()
            .id("tall-context-target")
            .debug_selector(|| "tall-context-target".into())
            .absolute()
            .top(px(12.))
            .bottom(px(12.))
            .left(px(35.))
            .w(px(120.))
            .track_focus(&host.target)
            .context_menu(|menu, _, _| long_menu(menu))
            .into_any_element()
    })
}

fn assert_first_menu_row_is_visible(fixture: &mut Fixture) {
    let menu = fixture.bounds("menu-surface");
    let row = fixture.bounds("menu-row-0");
    assert!(
        menu.top() <= row.top() && menu.bottom() >= row.bottom(),
        "{row:?} is clipped by {menu:?}"
    );
}

#[gpui::test]
fn keyboard_context_menu_fits_a_row_on_a_tall_target(cx: &mut TestAppContext) {
    let mut fixture = tall_target(cx);
    fixture.key("shift-f10");
    assert_first_menu_row_is_visible(&mut fixture);
}

#[gpui::test]
fn accessible_context_menu_fits_a_row_on_a_tall_target(cx: &mut TestAppContext) {
    let mut fixture = tall_target(cx);
    let focus = fixture.focused().unwrap();
    fixture.visual.update(|window, cx| {
        yard_ui::show_context_menu_for_element(&focus, window, cx);
    });
    fixture.draw();
    assert_first_menu_row_is_visible(&mut fixture);
}

#[gpui::test]
fn long_pointer_menu_preserves_both_margins_near_the_top(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |_, _, _| {
        div()
            .id("edge-target")
            .size_full()
            .context_menu(|menu, _, _| long_menu(menu))
            .into_any_element()
    });
    let at = point(px(45.), px(2.));
    fixture.right_click(at, Modifiers::default());
    let menu = fixture.bounds("menu-surface");
    assert!(
        menu.top() >= px(8.) && menu.bottom() <= px(252.),
        "{menu:?}"
    );
    assert!(!menu.contains(&at));
}

#[gpui::test]
fn menu_button_at_right_edge_keeps_menu_attached(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |_, _, _| {
        div()
            .absolute()
            .top(px(40.))
            .left(px(310.))
            .debug_selector(|| "right-trigger".into())
            .child(
                MenuButton::new("right-menu", "More actions")
                    .menu(|_, _| Menu::new("right-edge").entry("Open", |_, _| {})),
            )
            .into_any_element()
    });
    let trigger = fixture.bounds("right-trigger");
    fixture.click("right-trigger");
    let menu = fixture.bounds("menu-surface");
    assert!(
        menu.left() < trigger.right() && menu.right() > trigger.left(),
        "menu {menu:?} is detached from trigger {trigger:?}"
    );
    assert!(menu.right() <= px(422.));
}

#[gpui::test]
fn tall_submenu_uses_window_height_beside_parent(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |_, _, _| div().into_any_element());
    fixture.visual.update(|window, cx| {
        Menu::new("tall-submenu")
            .entry("First", |_, _| {})
            .submenu("More", long_menu)
            .open(window, cx, point(px(16.), px(90.)));
    });
    fixture.draw();
    fixture.key("end");
    fixture.key("right");
    let parent = fixture.bounds("menu-surface");
    let child = fixture.bounds("menu-submenu");
    assert!(
        child.left() >= parent.right(),
        "{child:?} overlaps {parent:?}"
    );
    assert!(
        child.top() >= px(8.) && child.bottom() <= px(252.),
        "{child:?}"
    );
    assert!(child.size.height >= px(224.), "submenu only got {child:?}");
}

#[gpui::test]
fn clicking_open_menu_button_closes_its_menu(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |host, _, _| button(host).into_any_element());
    fixture.click("menu-button-host");
    fixture.bounds("menu-surface");
    fixture.click("menu-button-host");
    assert_closed(&mut fixture);
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn control_click_opens_when_control_is_released_before_mouse_up(cx: &mut TestAppContext) {
    let mut fixture = open(cx);
    let at = fixture.bounds("context-target").center();
    // gpui_macos translates the down to Right, but the up has no Control to translate.
    fixture
        .visual
        .simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
    fixture
        .visual
        .simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
    fixture.draw();
    fixture.bounds("menu-surface");
}

#[gpui::test]
fn crossing_a_parent_row_into_submenu_header_keeps_submenu_open(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |_, _, _| div().into_any_element());
    fixture.visual.update(|window, cx| {
        Menu::new("hover-submenu")
            .submenu("More", |menu| {
                menu.header("Options").entry("Open", |_, _| {})
            })
            .entry("Other", |_, _| {})
            .open(window, cx, point(px(16.), px(45.)));
    });
    fixture.draw();
    fixture.hover("menu-row-0");
    cx.dispatcher.advance_clock(Duration::from_millis(160));
    fixture.draw();
    let parent = fixture.bounds("menu-surface");
    let child = fixture.bounds("menu-submenu");
    let across_parent = point(parent.right() - px(2.), parent.top() + px(31.));
    let into_header = point(child.left() + px(2.), child.top() + px(26.));
    for at in [across_parent, into_header] {
        fixture
            .visual
            .simulate_mouse_move(at, None, Modifiers::default());
        fixture.draw();
    }
    fixture.bounds("menu-submenu");
    cx.dispatcher.advance_clock(Duration::from_millis(160));
    fixture.draw();
    fixture.bounds("menu-submenu");
}

#[gpui::test]
fn menu_button_draws_a_focus_ring_after_keyboard_navigation(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |host, _, _| {
        div()
            .size_full()
            .relative()
            .child(target(host, "Archive"))
            .child(button(host))
            .into_any_element()
    });
    let origin = fixture.focused();
    fixture.key("tab");
    fixture.visual.update(|window, cx| window.focus_next(cx));
    fixture.draw();
    assert_ne!(fixture.focused(), origin);
    assert!(
        fixture
            .visual
            .update(|window, _| window.last_input_was_keyboard())
    );
    assert!(
        fixture.ring("menu-button-host"),
        "keyboard-focused menu button has no painted focus ring"
    );
}

#[gpui::test]
fn submenu_near_bottom_clamps_while_staying_beside_its_row(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |_, _, _| div().into_any_element());
    fixture.visual.update(|window, cx| {
        Menu::new("low-submenu")
            .entry("First", |_, _| {})
            .submenu("More", |menu| {
                menu.entry("One", |_, _| {})
                    .entry("Two", |_, _| {})
                    .entry("Three", |_, _| {})
            })
            .open(window, cx, point(px(16.), px(194.)));
    });
    fixture.draw();
    fixture.key("end");
    let row = fixture.bounds("menu-row-1");
    fixture.key("right");
    let child = fixture.bounds("menu-submenu");
    assert_eq!(child.size.height, px(84.));
    assert!(child.bottom() <= px(252.));
    assert!(
        child.left() >= row.right() && child.top() < row.bottom() && child.bottom() > row.top(),
        "submenu {child:?} is detached from its parent row {row:?}"
    );
}

#[gpui::test]
fn keyboard_focus_and_selection_follow_into_the_submenu(cx: &mut TestAppContext) {
    use theme::ActiveTheme;

    let mut fixture = Fixture::open(cx, |_, _, _| div().into_any_element());
    fixture.visual.update(|window, cx| {
        Menu::new("submenu-focus")
            .submenu("Share", |menu| {
                menu.entry("Mail", |_, _| {}).entry("Copy link", |_, _| {})
            })
            .open(window, cx, point(px(16.), px(45.)));
    });
    fixture.draw();
    let root_focus = fixture.focused().expect("focus on the main menu");

    fixture.key("right");
    let submenu = fixture.bounds("menu-submenu");
    let focused_submenu = fixture.focused().expect("focus with the submenu open");
    let selected_at = |fixture: &mut Fixture, y| {
        fixture.visual.update(|window, cx| {
            let at = point(submenu.center().x, submenu.top() + px(y));
            let selected = cx.theme().colors().element_selected.into();
            window.painted_quads().iter().any(|quad| {
                quad.background == selected
                    && quad
                        .bounds
                        .map(|pixel| px(pixel.as_f32() / window.scale_factor()))
                        .contains(&at)
            })
        })
    };
    assert!(selected_at(&mut fixture, 14.), "Mail starts selected");
    fixture.key("down");
    assert!(!selected_at(&mut fixture, 14.), "Mail lost its selection");
    assert!(selected_at(&mut fixture, 42.), "Copy link became selected");
    assert_eq!(fixture.focused(), Some(focused_submenu.clone()));
    fixture.key("left");
    assert_eq!(fixture.focused(), Some(root_focus.clone()));
    assert_ne!(
        focused_submenu, root_focus,
        "focus never left the main menu"
    );
}

fn tall_target_600(cx: &mut TestAppContext) -> Fixture {
    Fixture::open_sized(cx, gpui::size(px(390.), px(600.)), |host, _, _| {
        div()
            .id("tall-context-target-600")
            .debug_selector(|| "tall-context-target-600".into())
            .absolute()
            .top(px(12.))
            .bottom(px(12.))
            .left(px(12.))
            .right(px(12.))
            .track_focus(&host.target)
            .context_menu(|menu, _, _| {
                (0..25).fold(menu, |menu, index| {
                    menu.entry(format!("Line {index}"), |_, _| {})
                })
            })
            .into_any_element()
    })
}

fn assert_tall_window_rows_fit(fixture: &mut Fixture) {
    let menu = fixture.bounds("menu-surface");
    assert!(
        menu.top() >= px(8.) && menu.bottom() <= px(592.),
        "menu {menu:?} violated 8px margins in 600px window"
    );
    // 600 - 16 = 584px available -> 20 full 28px rows (560px) fit.
    assert!(
        menu.size.height >= px(560.),
        "menu on tall target only got height {:?} instead of filling available window height",
        menu.size.height
    );
    let first = fixture.bounds("menu-row-0");
    let twentieth = fixture.bounds("menu-row-19");
    assert!(
        menu.top() <= first.top() && menu.bottom() >= twentieth.bottom(),
        "expected rows 0..20 to fit inside {menu:?}, got row 0 {first:?} and row 19 {twentieth:?}"
    );
}

#[gpui::test]
fn keyboard_context_menu_on_tall_target_uses_window_height_without_covering_pointer(
    cx: &mut TestAppContext,
) {
    let mut fixture = tall_target_600(cx);
    // Verify pointer-opened menus on the same tall target stay clear of the pointer,
    // including at x=200 where horizontal clamping overlaps at.x.
    for at in [
        point(px(200.), px(300.)),
        point(px(200.), px(16.)),
        point(px(200.), px(584.)),
    ] {
        fixture.right_click(at, Modifiers::default());
        let menu = fixture.bounds("menu-surface");
        assert!(
            menu.top() >= px(8.) && menu.bottom() <= px(592.),
            "pointer menu {menu:?} violated 8px margins"
        );
        assert!(
            !menu.contains(&at),
            "pointer menu {menu:?} landed under pointer {at:?}"
        );
        fixture.key("escape");
    }

    let target = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.target.clone());
    fixture.focus(&target);
    fixture.key("shift-f10");
    assert_tall_window_rows_fit(&mut fixture);
}

#[gpui::test]
fn accessible_context_menu_on_tall_target_uses_window_height(cx: &mut TestAppContext) {
    let mut fixture = tall_target_600(cx);
    let focus = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.target.clone());
    fixture.visual.update(|window, cx| {
        yard_ui::show_context_menu_for_element(&focus, window, cx);
    });
    fixture.draw();
    assert_tall_window_rows_fit(&mut fixture);
}

#[gpui::test]
fn right_clicking_target_while_menu_is_open_restores_live_focus_on_escape(cx: &mut TestAppContext) {
    let mut fixture = open(cx);
    let (target_focus, outside) = fixture.root.read_with(&fixture.visual, |host, _| {
        (host.target.clone(), host.outside.clone())
    });
    let at = fixture.bounds("context-target").center();

    // Case 1: keyboard menu open on target, then right-click target and press escape.
    fixture.key("shift-f10");
    let first_menu_focus = fixture.focused().expect("first menu focused");
    assert_ne!(first_menu_focus, target_focus);
    fixture.right_click(at, Modifiers::default());
    fixture.bounds("menu-surface");
    let second_menu_focus = fixture.focused().expect("second menu focused");
    assert_ne!(second_menu_focus, first_menu_focus);
    fixture.key("escape");
    assert_closed(&mut fixture);
    let after = fixture
        .focused()
        .expect("focus must not be lost after closing second menu");
    assert_ne!(
        after, first_menu_focus,
        "focus landed on the first closed menu's dead handle"
    );
    assert_eq!(after, target_focus);

    // Case 2: outside focused -> menu open -> right-click target -> escape.
    fixture.focus(&outside);
    fixture.visual.update(|window, cx| {
        Menu::new("other")
            .entry("Other", |_, _| {})
            .open(window, cx, point(px(220.), px(120.)));
    });
    fixture.draw();
    let other_menu_focus = fixture.focused().expect("other menu focused");
    assert_ne!(other_menu_focus, outside);
    fixture.right_click(at, Modifiers::default());
    fixture.bounds("menu-surface");
    fixture.key("escape");
    assert_closed(&mut fixture);
    let after = fixture
        .focused()
        .expect("focus must not be lost after closing replacement menu");
    assert_ne!(
        after, other_menu_focus,
        "focus landed on the replaced menu's dead handle"
    );
    assert!(
        after == outside || after == target_focus,
        "expected focus on prior origin or right-clicked target, got {after:?}"
    );
}

#[gpui::test]
fn focus_leaving_menu_closes_it(cx: &mut TestAppContext) {
    let mut fixture = open(cx);
    let outside = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.outside.clone());
    fixture.key("shift-f10");
    fixture.bounds("menu-surface");
    fixture.focus(&outside);
    assert_closed(&mut fixture);
    assert_eq!(fixture.focused(), Some(outside));
}

#[gpui::test]
fn menu_button_keeps_content_width_in_a_flex_column(cx: &mut TestAppContext) {
    use gpui::{Bounds, Pixels};
    use std::{cell::RefCell, rc::Rc};

    let column_bounds: Rc<RefCell<Vec<Bounds<Pixels>>>> = Rc::default();
    let fit_bounds: Rc<RefCell<Vec<Bounds<Pixels>>>> = Rc::default();
    let column_out = column_bounds.clone();
    let fit_out = fit_bounds.clone();
    let _fixture = Fixture::open(cx, move |_, _, _| {
        let column_out = column_out.clone();
        let fit_out = fit_out.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .w(px(400.))
                    .flex()
                    .flex_col()
                    .on_children_prepainted(move |children, _, _| {
                        *column_out.borrow_mut() = children;
                    })
                    .child(
                        MenuButton::new("column-menu-button", "Actions")
                            .menu(|_, _| Menu::new("column-menu").entry("Open", |_, _| {})),
                    ),
            )
            .child(
                div()
                    .w(px(400.))
                    .flex()
                    .flex_col()
                    .items_start()
                    .on_children_prepainted(move |children, _, _| {
                        *fit_out.borrow_mut() = children;
                    })
                    .child(
                        MenuButton::new("fit-menu-button", "Actions")
                            .menu(|_, _| Menu::new("fit-menu").entry("Open", |_, _| {})),
                    ),
            )
            .into_any_element()
    });
    let col = column_bounds.borrow();
    let fit = fit_bounds.borrow();
    assert_eq!(col.len(), 1);
    assert_eq!(fit.len(), 1);
    let menu_col = col[0].size.width;
    let menu_fit = fit[0].size.width;
    assert!(
        menu_fit > px(0.) && menu_fit < px(400.),
        "content-fitted menu button width should be smaller than the 400px column, got {menu_fit:?}"
    );
    assert_eq!(
        menu_col, menu_fit,
        "MenuButton stretched in flex column: got {menu_col:?} instead of content width plus padding {menu_fit:?}"
    );
}

#[gpui::test]
fn menu_placement_accounts_for_non_zero_host_origin(cx: &mut TestAppContext) {
    use gpui::{Context, FocusHandle, Render, VisualTestContext, Window, size};

    struct InsetHost {
        root: FocusHandle,
    }
    impl Render for InsetHost {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            // Mirrors Linux client-side decorations: a 10px frame around the shell
            // shifts the overlay host's layout origin to (10, 10).
            div().size_full().p(px(10.)).track_focus(&self.root).child(
                div()
                    .size_full()
                    .relative()
                    .child(yard_ui::render_menu_overlay(&self.root, window, cx)),
            )
        }
    }

    cx.update(yard_ui::init);
    let viewport = size(px(430.), px(260.));
    let window = cx.open_window(viewport, |_, cx| InsetHost {
        root: cx.focus_handle(),
    });
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let draw = |visual: &mut VisualTestContext| {
        visual.run_until_parked();
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
    };
    visual.update(|window, _| window.activate_window());
    draw(&mut visual);

    // Flipped above and left of the pointer: must not overlap the pointer.
    let flipped_at = point(px(260.), px(240.));
    visual.update(|window, cx| {
        Menu::new("csd-flipped")
            .entry("One", |_, _| {})
            .entry("Two", |_, _| {})
            .entry("Three", |_, _| {})
            .open(window, cx, flipped_at);
    });
    draw(&mut visual);
    let menu = visual
        .debug_bounds("menu-surface")
        .expect("flipped menu was not drawn");
    assert!(
        !menu.contains(&flipped_at),
        "menu {menu:?} in inset host overlapped pointer {flipped_at:?}"
    );
    assert!(
        menu.right() <= flipped_at.x && menu.bottom() <= flipped_at.y,
        "flipped menu {menu:?} did not stay left of and above {flipped_at:?}"
    );

    // Near bottom-right edge: must stay inside the 8px window margin (not clipped).
    let corner_at = point(px(428.), px(258.));
    visual.update(|window, cx| {
        Menu::new("csd-corner")
            .entry("Corner", |_, _| {})
            .open(window, cx, corner_at);
    });
    draw(&mut visual);
    let menu = visual
        .debug_bounds("menu-surface")
        .expect("corner menu was not drawn");
    assert!(
        menu.left() >= px(8.) && menu.top() >= px(8.),
        "corner menu {menu:?} violated top-left 8px margin"
    );
    assert!(
        menu.right() <= viewport.width - px(8.) && menu.bottom() <= viewport.height - px(8.),
        "corner menu {menu:?} violated bottom-right 8px margin in {viewport:?}"
    );
    assert!(
        !menu.contains(&corner_at),
        "corner menu {menu:?} overlapped pointer {corner_at:?}"
    );
}

#[gpui::test]
fn tiny_window_pointer_menu_never_covers_pointer(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open_sized(cx, gpui::size(px(240.), px(54.)), |_, _, _| {
        div()
            .id("tiny-target")
            .size_full()
            .context_menu(|menu, _, _| long_menu(menu))
            .into_any_element()
    });
    let at = point(px(120.), px(27.));
    fixture.right_click(at, Modifiers::default());
    let menu = fixture.bounds("menu-surface");
    assert!(
        menu.size.height > px(0.),
        "tiny-window pointer menu {menu:?} had non-positive height"
    );
    assert!(
        !menu.contains(&at),
        "tiny-window pointer menu {menu:?} landed under pointer {at:?}"
    );
    assert!(
        menu.left() >= px(8.)
            && menu.top() >= px(8.)
            && menu.right() <= px(232.)
            && menu.bottom() <= px(46.),
        "tiny-window pointer menu {menu:?} violated 8px margins"
    );
}

#[gpui::test]
fn zero_size_window_draws_no_menu_surface(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open_sized(cx, gpui::size(px(0.), px(0.)), |_, _, _| {
        div().into_any_element()
    });
    fixture.visual.update(|window, cx| {
        Menu::new("zero-viewport")
            .entry("Item", |_, _| {})
            .open(window, cx, point(px(0.), px(0.)));
    });
    fixture.draw();
    assert!(
        fixture.visual.debug_bounds("menu-surface").is_none(),
        "zero-size window drew menu surface {:?}",
        fixture.visual.debug_bounds("menu-surface")
    );
}

#[gpui::test]
fn moving_focus_in_same_update_as_menu_open_does_not_steal_focus_back(cx: &mut TestAppContext) {
    let mut fixture = open(cx);
    let outside = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.outside.clone());
    fixture.visual.update(|window, cx| {
        Menu::new("same-update")
            .entry("Item", |_, _| {})
            .open(window, cx, point(px(40.), px(40.)));
        outside.focus(window, cx);
    });
    fixture
        .visual
        .update(|window, cx| window.simulate_next_frame(cx));
    fixture.draw();
    fixture.draw();
    assert_eq!(
        fixture.focused(),
        Some(outside),
        "menu stole focus back after focus moved in the same update"
    );
    assert_closed(&mut fixture);
}

#[gpui::test]
fn opening_scrollable_menu_scrolls_first_selectable_row_into_view(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |_, _, _| div().into_any_element());
    fixture.visual.update(|window, cx| {
        let mut menu = Menu::new("leading-non-selectable");
        for index in 0..7 {
            menu = menu.header(format!("Section {index}"));
        }
        for index in 0..7 {
            menu = menu
                .entry(format!("Disabled {index}"), |_, _| {})
                .disabled(true);
        }
        menu = menu
            .entry("First selectable", |_, _| {})
            .entry("Second selectable", |_, _| {});
        menu.open(window, cx, point(px(40.), px(30.)));
    });
    fixture.draw();
    assert_eq!(selected(&mut fixture), "First selectable");
    let viewport = fixture.bounds("menu-surface");
    let first_selectable = fixture.bounds("menu-row-14");
    assert!(
        viewport.top() <= first_selectable.top() && viewport.bottom() >= first_selectable.bottom(),
        "selected row {first_selectable:?} is outside visible menu viewport {viewport:?} right after opening"
    );
}

#[gpui::test]
fn closing_menu_by_outside_click_prunes_closed_overlay_record_once_focus_moves(
    cx: &mut TestAppContext,
) {
    let mut fixture = open(cx);
    let outside = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.outside.clone());

    // Sanity check: closing via escape leaves no retained focus handle.
    fixture.key("shift-f10");
    let escaped_menu_focus = fixture.focused().expect("menu focused").downgrade();
    fixture.key("escape");
    fixture
        .visual
        .update(|window, cx| window.simulate_next_frame(cx));
    fixture.draw();
    cx.update(|_| {});
    assert!(
        escaped_menu_focus.upgrade().is_none(),
        "escaped menu should not retain its focus handle"
    );

    // Closing via outside click records a ClosedOverlay while the menu handle is
    // still focused; once focus moves to `outside`, that record should be pruned.
    let at = fixture.bounds("context-target").center();
    fixture.right_click(at, Modifiers::default());
    let outside_menu_focus = fixture.focused().expect("menu focused").downgrade();
    fixture.click("outside");
    fixture
        .visual
        .update(|window, cx| window.simulate_next_frame(cx));
    fixture.draw();
    fixture.draw();
    cx.update(|_| {});
    assert_closed(&mut fixture);
    assert_eq!(fixture.focused(), Some(outside));
    assert!(
        outside_menu_focus.upgrade().is_none(),
        "closed overlay record still retains the dismissed menu's focus handle after focus moved"
    );
}

#[gpui::test]
fn removing_source_view_while_menu_is_open_does_not_restore_unmounted_handle(
    cx: &mut TestAppContext,
) {
    use std::{cell::Cell, rc::Rc};

    let show = Rc::new(Cell::new(true));
    let show_in_render = show.clone();
    let root_focus: Rc<std::cell::RefCell<Option<gpui::FocusHandle>>> = Rc::default();
    let root_slot = root_focus.clone();
    let mut fixture = Fixture::open(cx, move |host, _, cx| {
        let root = root_slot
            .borrow_mut()
            .get_or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone();
        let target_focus = host.target.clone();
        div()
            .id("removable-host-root")
            .size_full()
            .relative()
            .track_focus(&root)
            .when(show_in_render.get(), |el| {
                el.child(
                    div()
                        .id("removable-context-target")
                        .debug_selector(|| "removable-context-target".into())
                        .absolute()
                        .top(px(40.))
                        .left(px(40.))
                        .w(px(120.))
                        .h(px(34.))
                        .track_focus(&target_focus)
                        .context_menu(|_, _, _| Menu::new("removable").entry("Run", |_, _| {}))
                        .child("Removable"),
                )
            })
            .into_any_element()
    });
    let root = root_focus.borrow().clone().expect("root focus created");
    let removed_focus = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.target.clone());

    fixture.key("shift-f10");
    fixture.bounds("menu-surface");

    // Unmount the source view while its menu is still open.
    show.set(false);
    fixture.draw();
    assert!(
        fixture
            .visual
            .debug_bounds("removable-context-target")
            .is_none()
    );
    fixture.bounds("menu-surface");

    fixture.key("escape");
    assert_closed(&mut fixture);
    if let Some(after) = fixture.focused() {
        assert_ne!(
            after, removed_focus,
            "escape restored the unmounted source view's dead focus handle"
        );
        assert!(
            fixture
                .visual
                .update(|window, _| root.contains(&after, window)),
            "escape left focus on an unmounted handle {after:?}"
        );
    }
}

gpui::actions!(
    menu_implicit_dispatch_tests,
    [
        ImplicitRootAction,
        ImplicitMouseAction,
        ImplicitPlainControlAction
    ]
);

#[gpui::test]
fn implicit_menu_action_with_no_focus_dispatches_to_root_not_overlay_host(cx: &mut TestAppContext) {
    use gpui::{Context, FocusHandle, Render, VisualTestContext, Window, size};
    use std::{cell::RefCell, rc::Rc};

    struct OverlaySubtreeHost {
        root: FocusHandle,
        hits: Rc<RefCell<Vec<&'static str>>>,
    }

    impl Render for OverlaySubtreeHost {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let overlay_hits = self.hits.clone();
            div().size_full().relative().track_focus(&self.root).child(
                div()
                    .id("overlay-host-subtree")
                    .size_full()
                    .on_action(move |_: &ImplicitRootAction, _, _| {
                        overlay_hits.borrow_mut().push("overlay-host");
                    })
                    .child(yard_ui::render_menu_overlay(&self.root, window, cx)),
            )
        }
    }

    let hits: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let root_hits = hits.clone();
    cx.update(|cx| {
        yard_ui::init(cx);
        cx.on_action(move |_: &ImplicitRootAction, _| {
            root_hits.borrow_mut().push("root");
        });
    });
    let host_hits = hits.clone();
    let window = cx.open_window(size(px(430.), px(260.)), |_, cx| OverlaySubtreeHost {
        root: cx.focus_handle(),
        hits: host_hits,
    });
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let draw = |visual: &mut VisualTestContext| {
        visual.run_until_parked();
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
    };
    visual.update(|window, cx| {
        window.activate_window();
        window.blur(cx);
    });
    draw(&mut visual);
    assert!(
        visual.update(|window, cx| window.focused(cx)).is_none(),
        "window should start with no focused control"
    );

    visual.update(|window, cx| {
        Menu::new("implicit-no-focus")
            .action("Run", Box::new(ImplicitRootAction), None)
            .open(window, cx, point(px(40.), px(40.)));
    });
    draw(&mut visual);
    assert!(visual.debug_bounds("menu-surface").is_some());

    visual.simulate_keystrokes("enter");
    draw(&mut visual);
    assert!(visual.debug_bounds("menu-surface").is_none());
    assert_eq!(
        hits.borrow().as_slice(),
        ["root"],
        "implicit menu action with no focus should reach the root/global handler, not the overlay host subtree"
    );
}

#[gpui::test]
fn clicking_menu_action_completes_mouse_up_and_closes_menu(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |host, _, _| {
        let focus = host.target.clone();
        let hits = host.hits.clone();
        div()
            .id("mouse-action-target")
            .debug_selector(|| "mouse-action-target".into())
            .absolute()
            .top(px(55.))
            .left(px(35.))
            .w(px(120.))
            .h(px(34.))
            .track_focus(&focus)
            .on_action(move |_: &ImplicitMouseAction, _, _| {
                hits.borrow_mut().push("mouse-action");
            })
            .context_menu(|_, _, _| {
                Menu::new("mouse-action").action("Run", Box::new(ImplicitMouseAction), None)
            })
            .child("Target")
            .into_any_element()
    });

    let at = fixture.bounds("mouse-action-target").center();
    fixture.right_click(at, Modifiers::default());
    let row = fixture.bounds("menu-row-0").center();

    fixture
        .visual
        .simulate_mouse_down(row, MouseButton::Left, Modifiers::default());
    let mouse_up = fixture.visual.update(|window, cx| {
        window.dispatch_event(
            gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                button: MouseButton::Left,
                position: row,
                modifiers: Modifiers::default(),
                click_count: 1,
            }),
            cx,
        )
    });
    fixture.draw();

    assert!(
        mouse_up.propagate,
        "running an implicit Menu::action by mouse stopped propagation of the row's own MouseUp"
    );
    assert_closed(&mut fixture);
    assert_eq!(
        fixture
            .root
            .read_with(&fixture.visual, |host, _| host.hits.borrow().clone()),
        ["mouse-action"]
    );
}

#[gpui::test]
fn closing_menu_by_clicking_blank_area_releases_closed_overlay_record_on_redraw(
    cx: &mut TestAppContext,
) {
    let mut fixture = open(cx);
    let at = fixture.bounds("context-target").center();
    fixture.right_click(at, Modifiers::default());
    let menu_bounds = fixture.bounds("menu-surface");
    let menu_focus = fixture.focused().expect("menu focused").downgrade();

    let blank = point(px(380.), px(220.));
    assert!(!menu_bounds.contains(&blank));
    assert!(!fixture.bounds("context-target").contains(&blank));
    assert!(!fixture.bounds("outside").contains(&blank));

    fixture.visual.simulate_click(blank, Modifiers::default());
    fixture
        .visual
        .update(|window, cx| window.simulate_next_frame(cx));
    fixture.draw();
    fixture.draw();
    cx.update(|_| {});

    assert_closed(&mut fixture);
    assert!(
        menu_focus.upgrade().is_none(),
        "closed overlay record still retains the dismissed menu's focus handle after clicking a blank non-focusable area and redrawing"
    );
}

#[gpui::test]
fn escape_restores_context_target_focus_when_shift_f10_is_unbound(cx: &mut TestAppContext) {
    let mut fixture = open(cx);
    fixture.visual.update(|_, cx| {
        cx.bind_keys([gpui::KeyBinding::new("shift-f10", gpui::NoAction, None)]);
        #[cfg(not(target_os = "macos"))]
        cx.bind_keys([gpui::KeyBinding::new("menu", gpui::NoAction, None)]);
    });

    let target_focus = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.target.clone());
    fixture.focus(&target_focus);
    assert_eq!(fixture.focused(), Some(target_focus.clone()));

    fixture.key("shift-f10");
    assert_closed(&mut fixture);

    let at = fixture.bounds("context-target").center();
    fixture.right_click(at, Modifiers::default());
    fixture.bounds("menu-surface");
    assert_ne!(fixture.focused(), Some(target_focus.clone()));

    fixture.key("escape");
    assert_closed(&mut fixture);
    assert_eq!(
        fixture.focused(),
        Some(target_focus),
        "escape should restore focus to the mounted context target even when OpenContextMenu has no key binding"
    );
}

#[gpui::test]
fn menu_open_from_code_restores_focus_and_dispatches_implicit_action_to_plain_control(
    cx: &mut TestAppContext,
) {
    let mut fixture = Fixture::open(cx, |host, _, _| {
        let focus = host.target.clone();
        let hits = host.hits.clone();
        div()
            .id("plain-control")
            .debug_selector(|| "plain-control".into())
            .absolute()
            .top(px(55.))
            .left(px(35.))
            .w(px(120.))
            .h(px(34.))
            .track_focus(&focus)
            .on_action(move |_: &ImplicitPlainControlAction, _, _| {
                hits.borrow_mut().push("plain-control");
            })
            .child("Plain control")
            .into_any_element()
    });
    let control = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.target.clone());
    fixture.focus(&control);
    assert_eq!(fixture.focused(), Some(control.clone()));

    fixture.visual.update(|window, cx| {
        Menu::new("code-opened-escape")
            .action("Run", Box::new(ImplicitPlainControlAction), None)
            .open(window, cx, point(px(180.), px(90.)));
    });
    fixture.draw();
    fixture.bounds("menu-surface");
    assert_ne!(fixture.focused(), Some(control.clone()));

    fixture.key("escape");
    assert_closed(&mut fixture);
    assert_eq!(
        fixture.focused(),
        Some(control.clone()),
        "escape should return focus to the ordinary mounted control"
    );

    fixture.visual.update(|window, cx| {
        Menu::new("code-opened-implicit-action")
            .action("Run", Box::new(ImplicitPlainControlAction), None)
            .open(window, cx, point(px(180.), px(90.)));
    });
    fixture.draw();
    fixture.bounds("menu-surface");
    assert_ne!(fixture.focused(), Some(control.clone()));

    fixture.key("enter");
    assert_closed(&mut fixture);
    assert_eq!(
        fixture.focused(),
        Some(control),
        "running an implicit action should restore focus to the ordinary mounted control"
    );
    assert_eq!(
        fixture
            .root
            .read_with(&fixture.visual, |host, _| host.hits.borrow().clone()),
        ["plain-control"],
        "implicit Menu::action with no explicit focus should reach the handler on the ordinary mounted control"
    );
}

gpui::actions!(
    menu_part_a_tests,
    [
        CheckedWrap,
        UncheckedMinimap,
        PlainCommand,
        TargetScopedAction,
        GlobalMenuAction,
        LongLabelCommand,
    ]
);

#[gpui::test]
fn checked_action_exposes_check_state_and_key_hint_and_runs_action(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |host, _, _| {
        let focus = host.target.clone();
        let hits = host.hits.clone();
        div()
            .id("checked-action-target")
            .absolute()
            .top(px(55.))
            .left(px(35.))
            .w(px(120.))
            .h(px(34.))
            .key_context("MenuCheckedTarget")
            .track_focus(&focus)
            .on_action({
                let hits = hits.clone();
                move |_: &CheckedWrap, _, _| hits.borrow_mut().push("wrap")
            })
            .on_action({
                let hits = hits.clone();
                move |_: &UncheckedMinimap, _, _| hits.borrow_mut().push("minimap")
            })
            .on_action(move |_: &PlainCommand, _, _| hits.borrow_mut().push("plain"))
            .child("Target")
            .into_any_element()
    });
    let target = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.target.clone());
    fixture.visual.update(|_, cx| {
        cx.bind_keys([
            gpui::KeyBinding::new("f8", CheckedWrap, Some("MenuCheckedTarget")),
            gpui::KeyBinding::new("f9", UncheckedMinimap, Some("MenuCheckedTarget")),
        ]);
    });
    fixture.focus(&target);

    fixture.visual.update(|window, cx| {
        Menu::new("checked-actions")
            .action("Word Wrap", Box::new(CheckedWrap), Some(target.clone()))
            .checked(true)
            .action("Minimap", Box::new(UncheckedMinimap), Some(target.clone()))
            .checked(false)
            .action("Plain", Box::new(PlainCommand), Some(target.clone()))
            .open(window, cx, point(px(40.), px(40.)));
    });
    fixture.draw();

    let (_, _, rows) = nodes(&mut fixture);
    let row = |label: &str| {
        &rows
            .iter()
            .find(|(_, node)| node.label() == Some(label))
            .unwrap_or_else(|| panic!("missing row {label:?}"))
            .1
    };

    let wrap = row("Word Wrap");
    assert_eq!(wrap.role(), Role::MenuItemCheckBox);
    assert_eq!(wrap.toggled(), Some(Toggled::True));
    assert_eq!(
        wrap.keyboard_shortcut().map(str::to_lowercase).as_deref(),
        Some("f8")
    );
    assert!(!wrap.is_disabled());

    let minimap = row("Minimap");
    assert_eq!(minimap.role(), Role::MenuItemCheckBox);
    assert_eq!(minimap.toggled(), Some(Toggled::False));
    assert_eq!(
        minimap
            .keyboard_shortcut()
            .map(str::to_lowercase)
            .as_deref(),
        Some("f9")
    );
    assert!(!minimap.is_disabled());

    let plain = row("Plain");
    assert_eq!(plain.role(), Role::MenuItem);
    assert_eq!(plain.toggled(), None);

    fixture.click("menu-row-0");
    assert_closed(&mut fixture);
    assert_eq!(fixture.focused(), Some(target));
    assert_eq!(
        fixture
            .root
            .read_with(&fixture.visual, |host, _| host.hits.borrow().clone()),
        ["wrap"]
    );
}

#[gpui::test]
fn action_availability_disables_unhandled_actions_in_focus_context(cx: &mut TestAppContext) {
    use std::{cell::Cell, rc::Rc};

    let global_hits = Rc::new(Cell::new(0usize));
    let global_counter = global_hits.clone();
    let mut fixture = Fixture::open(cx, |host, _, _| {
        let focus = host.target.clone();
        let hits = host.hits.clone();
        div()
            .id("availability-target")
            .absolute()
            .top(px(55.))
            .left(px(35.))
            .w(px(120.))
            .h(px(34.))
            .track_focus(&focus)
            .on_action(move |_: &TargetScopedAction, _, _| {
                hits.borrow_mut().push("scoped");
            })
            .child("Target")
            .into_any_element()
    });
    fixture.visual.update(|_, cx| {
        cx.on_action(move |_: &GlobalMenuAction, _| {
            global_counter.set(global_counter.get() + 1);
        });
    });
    let (target, outside) = fixture.root.read_with(&fixture.visual, |host, _| {
        (host.target.clone(), host.outside.clone())
    });

    // Explicit focus without a handler disables the scoped action while keeping global actions enabled.
    fixture.visual.update(|window, cx| {
        Menu::new("availability-explicit-outside")
            .action(
                "Scoped",
                Box::new(TargetScopedAction),
                Some(outside.clone()),
            )
            .action("Global", Box::new(GlobalMenuAction), Some(outside.clone()))
            .open(window, cx, point(px(40.), px(40.)));
    });
    fixture.draw();
    let (_, _, rows) = nodes(&mut fixture);
    assert!(
        rows[0].1.is_disabled(),
        "scoped action should be disabled for focus without a handler"
    );
    assert!(
        !rows[1].1.is_disabled(),
        "global action should stay enabled regardless of focus"
    );
    assert_eq!(selected(&mut fixture), "Global");
    fixture.click("menu-row-0");
    assert!(
        fixture.visual.debug_bounds("menu-surface").is_some(),
        "clicking an unavailable action must not run or close the menu"
    );
    assert!(
        fixture
            .root
            .read_with(&fixture.visual, |host, _| host.hits.borrow().is_empty())
    );
    fixture.click("menu-row-1");
    assert_closed(&mut fixture);
    assert_eq!(global_hits.get(), 1);

    // Explicit focus with a handler enables the scoped action and runs it there.
    fixture.visual.update(|window, cx| {
        Menu::new("availability-explicit-target")
            .action("Scoped", Box::new(TargetScopedAction), Some(target.clone()))
            .open(window, cx, point(px(40.), px(40.)));
    });
    fixture.draw();
    let (_, _, rows) = nodes(&mut fixture);
    assert!(
        !rows[0].1.is_disabled(),
        "scoped action should be enabled when its focus handles it"
    );
    fixture.click("menu-row-0");
    assert_closed(&mut fixture);
    assert_eq!(
        fixture
            .root
            .read_with(&fixture.visual, |host, _| host.hits.borrow().clone()),
        ["scoped"]
    );

    // Implicit focus (None) follows the focus held before the menu opened.
    fixture.focus(&outside);
    fixture.visual.update(|window, cx| {
        Menu::new("availability-implicit-outside")
            .action("Scoped", Box::new(TargetScopedAction), None)
            .open(window, cx, point(px(40.), px(40.)));
    });
    fixture.draw();
    let (_, _, rows) = nodes(&mut fixture);
    assert!(
        rows[0].1.is_disabled(),
        "implicit action should be disabled when prior focus has no handler"
    );
    fixture.key("escape");

    fixture.focus(&target);
    fixture.visual.update(|window, cx| {
        Menu::new("availability-implicit-target")
            .action("Scoped", Box::new(TargetScopedAction), None)
            .open(window, cx, point(px(40.), px(40.)));
    });
    fixture.draw();
    let (_, _, rows) = nodes(&mut fixture);
    assert!(
        !rows[0].1.is_disabled(),
        "implicit action should be enabled when prior focus handles it"
    );
    fixture.key("enter");
    assert_closed(&mut fixture);
    assert_eq!(
        fixture
            .root
            .read_with(&fixture.visual, |host, _| host.hits.borrow().clone()),
        ["scoped", "scoped"]
    );
}

#[gpui::test]
fn submenu_row_exposes_expand_and_collapse_accessibility_actions(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |_, _, _| div().into_any_element());
    fixture.visual.update(|window, cx| {
        Menu::new("submenu-a11y-actions")
            .entry("Rename", |_, _| {})
            .submenu("Share", |menu| menu.entry("Mail", |_, _| {}))
            .submenu("Locked", |menu| menu.entry("Hidden", |_, _| {}))
            .disabled(true)
            .open(window, cx, point(px(40.), px(40.)));
    });
    fixture.draw();

    let (_, _, rows) = nodes(&mut fixture);
    let row = |label: &str| {
        &rows
            .iter()
            .find(|(_, node)| node.label() == Some(label))
            .unwrap_or_else(|| panic!("missing row {label:?}"))
            .1
    };

    let rename = row("Rename");
    assert!(rename.supports_action(Action::Click));
    assert!(!rename.supports_action(Action::Expand));
    assert!(!rename.supports_action(Action::Collapse));

    // Submenu rows expose HasPopup + Expanded, so Windows UIA uses ExpandCollapse
    // and sends Action::Expand / Action::Collapse rather than Invoke (Click).
    // Note: GPUI's TestPlatform does not activate AccessKit and Window::handle_a11y_action
    // is pub(crate); once Menu exposes an a11y action dispatch helper, also assert that
    // dispatching Action::Expand opens "menu-submenu" and Action::Collapse closes it.
    let share = row("Share");
    assert_eq!(share.has_popup(), Some(HasPopup::Menu));
    assert_eq!(share.is_expanded(), Some(false));
    assert!(share.supports_action(Action::Click));
    assert!(
        share.supports_action(Action::Expand),
        "enabled submenu row must support Action::Expand"
    );
    assert!(
        share.supports_action(Action::Collapse),
        "enabled submenu row must support Action::Collapse"
    );

    let locked = row("Locked");
    assert!(locked.is_disabled());
    assert!(!locked.supports_action(Action::Click));
    assert!(!locked.supports_action(Action::Expand));
    assert!(!locked.supports_action(Action::Collapse));
}

const LONG_MENU_LABEL: &str = "Open Automatically Saved Workspace Draft";
const LONG_SUBMENU_LABEL: &str = "Export Workspace Diagnostics Archive Now";

fn measure_menu_text(fixture: &mut Fixture, text: &str) -> gpui::Pixels {
    fixture.visual.update(|window, _| {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        window
            .text_system()
            .shape_line(
                text.to_owned().into(),
                font_size,
                &[style.to_run(text.len())],
                None,
            )
            .width()
    })
}

fn open_long_label_menu(cx: &mut TestAppContext, viewport: gpui::Size<gpui::Pixels>) -> Fixture {
    let mut fixture = Fixture::open_sized(cx, viewport, |host, _, _| {
        let focus = host.target.clone();
        div()
            .id("long-label-target")
            .size_full()
            .key_context("LongMenuLabelTarget")
            .track_focus(&focus)
            .on_action(|_: &LongLabelCommand, _, _| {})
            .into_any_element()
    });
    let target = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.target.clone());
    fixture.visual.update(|_, cx| {
        cx.bind_keys([gpui::KeyBinding::new(
            "shift-f8",
            LongLabelCommand,
            Some("LongMenuLabelTarget"),
        )]);
    });
    fixture.focus(&target);
    fixture.visual.update(|window, cx| {
        Menu::new("long-labels")
            .action(
                LONG_MENU_LABEL,
                Box::new(LongLabelCommand),
                Some(target.clone()),
            )
            .checked(true)
            .entry("Run Sample", |_, _| {})
            .submenu(LONG_SUBMENU_LABEL, |menu| menu.entry("Inner", |_, _| {}))
            .open(window, cx, point(px(20.), px(20.)));
    });
    fixture.draw();
    fixture
}

#[gpui::test]
fn long_label_and_key_hint_widen_menu_and_stay_on_one_line(cx: &mut TestAppContext) {
    let viewport = gpui::size(px(800.), px(260.));
    let mut fixture = open_long_label_menu(cx, viewport);

    let (_, _, rows) = nodes(&mut fixture);
    let hint = rows[0]
        .1
        .keyboard_shortcut()
        .expect("long label action exposes its key hint")
        .to_owned();
    let label_width = measure_menu_text(&mut fixture, LONG_MENU_LABEL);
    let submenu_width = measure_menu_text(&mut fixture, LONG_SUBMENU_LABEL);
    let hint_width = measure_menu_text(&mut fixture, &hint);

    let surface = fixture.bounds("menu-surface");
    assert!(
        surface.size.width > px(200.),
        "menu surface stayed at {:?} instead of growing past 200px for a 40-char label + key hint",
        surface.size.width
    );
    assert!(
        surface.size.width >= label_width + hint_width,
        "menu surface width {:?} is too narrow for label ({label_width:?}) + key hint ({hint_width:?})",
        surface.size.width
    );
    assert!(
        surface.left() >= px(8.) && surface.right() <= viewport.width - px(8.),
        "menu surface {surface:?} violated 8px horizontal margins in {viewport:?}"
    );

    let row0 = fixture.bounds("menu-row-0");
    let row1 = fixture.bounds("menu-row-1");
    let row2 = fixture.bounds("menu-row-2");
    for (index, row) in [row0, row1, row2].into_iter().enumerate() {
        assert_eq!(
            row.size.height,
            px(28.),
            "row {index} height changed from 28px: {row:?}"
        );
    }
    assert!(row0.bottom() <= row1.top(), "{row0:?} overlaps {row1:?}");
    assert!(row1.bottom() <= row2.top(), "{row1:?} overlaps {row2:?}");

    // Each row's label box (debug selector `menu-row-{index}-label`) must stay on one line
    // within its row height and leave room for the key hint without overlap.
    let label0 = fixture.bounds("menu-row-0-label");
    let label1 = fixture.bounds("menu-row-1-label");
    let label2 = fixture.bounds("menu-row-2-label");
    for (index, (row, label)) in [(row0, label0), (row1, label1), (row2, label2)]
        .into_iter()
        .enumerate()
    {
        assert!(
            label.size.height <= row.size.height
                && label.top() >= row.top()
                && label.bottom() <= row.bottom(),
            "row {index} label {label:?} wrapped outside its 28px row {row:?}"
        );
    }
    assert!(
        label0.bottom() <= label1.top() && label1.bottom() <= label2.top(),
        "adjacent row labels overlapped: {label0:?}, {label1:?}, {label2:?}"
    );
    assert!(
        label0.size.width >= label_width.floor(),
        "row 0 label {label0:?} was narrower than shaped label width {label_width:?}"
    );
    assert!(
        label0.right() + hint_width <= row0.right(),
        "row 0 label {label0:?} leaves too little room inside {row0:?} for key hint width {hint_width:?}"
    );
    assert!(
        label2.size.width >= submenu_width.floor() && label2.right() < row2.right(),
        "submenu row label {label2:?} did not fit shaped width {submenu_width:?} inside {row2:?}"
    );
}

#[gpui::test]
fn oversized_menu_label_clamps_to_window_margins_without_wrapping(cx: &mut TestAppContext) {
    let viewport = gpui::size(px(300.), px(260.));
    let mut fixture = open_long_label_menu(cx, viewport);

    let (_, _, rows) = nodes(&mut fixture);
    let hint = rows[0]
        .1
        .keyboard_shortcut()
        .expect("long label action exposes its key hint")
        .to_owned();
    let hint_width = measure_menu_text(&mut fixture, &hint);

    let surface = fixture.bounds("menu-surface");
    assert!(
        surface.left() >= px(8.) && surface.right() <= viewport.width - px(8.),
        "clamped menu surface {surface:?} violated 8px horizontal margins in {viewport:?}"
    );
    assert!(
        surface.size.width <= viewport.width - px(16.),
        "clamped menu surface width {:?} exceeded window width minus 8px margins ({:?})",
        surface.size.width,
        viewport.width - px(16.)
    );
    assert!(
        surface.size.width > px(200.),
        "menu surface stayed at {:?} instead of expanding up to available window width {:?}",
        surface.size.width,
        viewport.width - px(16.)
    );

    let row0 = fixture.bounds("menu-row-0");
    let row1 = fixture.bounds("menu-row-1");
    assert_eq!(row0.size.height, px(28.));
    assert_eq!(row1.size.height, px(28.));
    assert!(row0.bottom() <= row1.top(), "{row0:?} overlaps {row1:?}");

    let label0 = fixture.bounds("menu-row-0-label");
    let label1 = fixture.bounds("menu-row-1-label");
    assert!(
        label0.size.height <= row0.size.height
            && label0.top() >= row0.top()
            && label0.bottom() <= row0.bottom(),
        "clamped row 0 label {label0:?} wrapped outside its 28px row {row0:?}"
    );
    assert!(
        label0.bottom() <= label1.top(),
        "clamped row 0 label {label0:?} overlapped row 1 label {label1:?}"
    );
    assert!(
        label0.right() + hint_width <= row0.right(),
        "clamped row 0 label {label0:?} overlapped key hint width {hint_width:?} inside {row0:?}"
    );
}

#[gpui::test]
fn menu_labels_with_line_breaks_open_and_draw_on_one_line(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |_, _, _| div().into_any_element());
    fixture.visual.update(|window, cx| {
        Menu::new("line-breaks")
            .header("Section\nHeader")
            .entry("First\nSecond", |_, _| {})
            .entry("Third\r\nFourth", |_, _| {})
            .open(window, cx, point(px(20.), px(20.)));
    });
    fixture.draw();

    fixture.bounds("menu-surface");
    let rows = [
        (
            fixture.bounds("menu-row-0"),
            fixture.bounds("menu-row-0-label"),
        ),
        (
            fixture.bounds("menu-row-1"),
            fixture.bounds("menu-row-1-label"),
        ),
        (
            fixture.bounds("menu-row-2"),
            fixture.bounds("menu-row-2-label"),
        ),
    ];
    for (index, (row, label)) in rows.iter().enumerate() {
        assert_eq!(
            row.size.height,
            px(28.),
            "row {index} with line break in label changed height from 28px: {row:?}"
        );
        assert!(
            label.size.height <= row.size.height
                && label.top() >= row.top()
                && label.bottom() <= row.bottom(),
            "row {index} label {label:?} did not stay on one line inside {row:?}"
        );
    }
    for pair in rows.windows(2) {
        assert!(
            pair[0].0.bottom() <= pair[1].0.top(),
            "adjacent rows overlapped: {:?} vs {:?}",
            pair[0].0,
            pair[1].0
        );
        assert!(
            pair[0].1.bottom() <= pair[1].1.top(),
            "adjacent row labels overlapped: {:?} vs {:?}",
            pair[0].1,
            pair[1].1
        );
    }
    let (_, _, a11y_rows) = nodes(&mut fixture);
    for (_, node) in &a11y_rows {
        if let Some(label) = node.label() {
            assert!(
                !label.contains(['\r', '\n']),
                "menu item label still contains a line break: {label:?}"
            );
        }
    }
}

const WIDE_SUBMENU_LABEL: &str =
    "Open Automatically Saved Workspace Diagnostics Archive And Export Full Report Now For Review";

fn open_hover_submenu_fixture(
    cx: &mut TestAppContext,
    viewport: gpui::Size<gpui::Pixels>,
    open_at: gpui::Point<gpui::Pixels>,
    sub_label: &'static str,
) -> (
    Fixture,
    gpui::Bounds<gpui::Pixels>,
    gpui::Bounds<gpui::Pixels>,
    gpui::Point<gpui::Pixels>,
) {
    let mut fixture = Fixture::open_sized(cx, viewport, |_, _, _| div().into_any_element());
    fixture.visual.update(|window, cx| {
        Menu::new("wide-submenu-parent")
            .entry("First", |_, _| {})
            .submenu("More", |menu| menu.entry(sub_label, |_, _| {}))
            .open(window, cx, open_at);
    });
    fixture.draw();
    let parent = fixture.bounds("menu-surface");
    let parent_row = fixture.bounds("menu-row-1");
    let pointer = parent_row.center();
    fixture
        .visual
        .simulate_mouse_move(pointer, None, Modifiers::default());
    fixture.draw();
    cx.dispatcher.advance_clock(Duration::from_millis(160));
    fixture.draw();
    (fixture, parent, parent_row, pointer)
}

fn assert_truncated_submenu_row(
    fixture: &mut Fixture,
    submenu: gpui::Bounds<gpui::Pixels>,
    full_label_width: gpui::Pixels,
) {
    let row = fixture.bounds("menu-row-0");
    let label = fixture.bounds("menu-row-0-label");
    assert!(
        submenu.contains(&row.center()),
        "submenu row 0 {row:?} is not inside submenu {submenu:?}"
    );
    assert_eq!(
        row.size.height,
        px(28.),
        "submenu row height changed: {row:?}"
    );
    assert!(
        label.size.height <= row.size.height
            && label.top() >= row.top()
            && label.bottom() <= row.bottom(),
        "truncated submenu label {label:?} wrapped outside 28px row {row:?}"
    );
    assert!(
        label.right() <= row.right() && label.size.width < full_label_width,
        "submenu label {label:?} did not truncate inside {row:?} (full text width {full_label_width:?})"
    );
}

#[gpui::test]
fn wide_submenu_opened_by_hover_never_covers_parent_or_pointer(cx: &mut TestAppContext) {
    // Left side wider than right side in a 600px viewport: parent at x=350..550 leaves
    // 340px on the left and 40px on the right; a submenu wanting 584px must open on the
    // left taking the 340px available width and never cover the parent row or pointer.
    let viewport = gpui::size(px(600.), px(260.));
    let (mut fixture, parent, parent_row, pointer) =
        open_hover_submenu_fixture(cx, viewport, point(px(348.), px(40.)), WIDE_SUBMENU_LABEL);
    let label_width = measure_menu_text(&mut fixture, WIDE_SUBMENU_LABEL);
    assert!(
        label_width >= viewport.width - px(16.),
        "test label width {label_width:?} should exceed viewport minus margins"
    );
    assert_eq!(parent.left(), px(350.));
    assert_eq!(parent.size.width, px(200.));
    let left_room = parent.left() - px(2.) - px(8.);

    let child = fixture.bounds("menu-submenu");
    assert!(
        !child.contains(&pointer),
        "wide submenu {child:?} opened under hovered pointer {pointer:?}"
    );
    assert!(
        child.right() <= parent_row.left(),
        "wide submenu {child:?} overlapped parent row {parent_row:?} instead of opening on the wider left side"
    );
    assert!(
        child.left() >= px(8.) && child.right() <= viewport.width - px(8.),
        "wide submenu {child:?} violated 8px horizontal margins in {viewport:?}"
    );
    assert!(
        (child.size.width - left_room).abs() <= px(2.),
        "wide submenu width {:?} did not take the wider left side's available width {left_room:?}",
        child.size.width
    );
    assert_truncated_submenu_row(&mut fixture, child, label_width);

    // Neither side has 200px in this 430px viewport, so the submenu stacks
    // above or below the parent row and stays clear of the pointer.
    let narrow_viewport = gpui::size(px(430.), px(260.));
    let (mut narrow, parent, parent_row, pointer) = open_hover_submenu_fixture(
        cx,
        narrow_viewport,
        point(px(98.), px(40.)),
        WIDE_SUBMENU_LABEL,
    );
    let narrow_label_width = measure_menu_text(&mut narrow, WIDE_SUBMENU_LABEL);
    assert_eq!(parent.left(), px(100.));
    assert_eq!(parent.size.width, px(200.));
    let child = narrow.bounds("menu-submenu");
    assert!(
        !child.contains(&pointer),
        "narrow-viewport submenu {child:?} opened under hovered pointer {pointer:?}"
    );
    assert!(
        (child.bottom() <= parent_row.top() || child.top() >= parent_row.bottom())
            && child.left() < parent_row.right()
            && child.right() > parent_row.left(),
        "narrow-viewport submenu {child:?} did not stack above or below parent row {parent_row:?}"
    );
    assert!(
        child.left() >= px(8.) && child.right() <= narrow_viewport.width - px(8.),
        "narrow-viewport submenu {child:?} violated 8px margins in {narrow_viewport:?}"
    );
    assert!(
        child.size.width == narrow_viewport.width - px(16.),
        "narrow-viewport submenu width {:?} did not use the viewport width inside its margins",
        child.size.width
    );
    assert_truncated_submenu_row(&mut narrow, child, narrow_label_width);
}

#[gpui::test]
fn wide_submenu_opens_on_right_when_old_200px_width_fits_on_right(cx: &mut TestAppContext) {
    // 600px viewport, 200px parent at x=100..300 -> 290px on the right (>= 200px) and
    // 90px on the left. A submenu whose widest row wants 584px must open on the right,
    // take the 290px available width (truncating its label), and never cover parent/pointer.
    let viewport = gpui::size(px(600.), px(260.));
    let (mut fixture, parent, parent_row, pointer) =
        open_hover_submenu_fixture(cx, viewport, point(px(98.), px(40.)), WIDE_SUBMENU_LABEL);
    let label_width = measure_menu_text(&mut fixture, WIDE_SUBMENU_LABEL);
    assert!(
        label_width >= viewport.width - px(16.),
        "test label width {label_width:?} should exceed viewport minus margins"
    );
    assert_eq!(parent.left(), px(100.));
    assert_eq!(parent.size.width, px(200.));
    let right_room = viewport.width - px(8.) - (parent.right() + px(2.));
    assert!(right_room >= px(200.));

    let child = fixture.bounds("menu-submenu");
    assert!(
        !child.contains(&pointer),
        "wide submenu {child:?} opened under hovered pointer {pointer:?}"
    );
    assert!(
        child.left() >= parent_row.right(),
        "wide submenu {child:?} did not open on the right of parent row {parent_row:?}"
    );
    assert!(
        child.right() <= viewport.width - px(8.),
        "wide submenu {child:?} exceeded right margin in {viewport:?}"
    );
    assert!(
        (child.size.width - right_room).abs() <= px(2.),
        "wide submenu width {:?} did not take the right side's available width {right_room:?}",
        child.size.width
    );
    assert_truncated_submenu_row(&mut fixture, child, label_width);

    // When a 200px-width submenu fits on the right (even if the left side is wider:
    // 700px viewport, parent at x=280..480 -> left 270px, right 210px), it opens on the right.
    let wide_viewport = gpui::size(px(700.), px(260.));
    let (mut short_sub, parent, parent_row, pointer) =
        open_hover_submenu_fixture(cx, wide_viewport, point(px(278.), px(40.)), "Open");
    assert_eq!(parent.left(), px(280.));
    assert_eq!(parent.size.width, px(200.));
    let child = short_sub.bounds("menu-submenu");
    assert!(!child.contains(&pointer));
    assert!(
        child.left() >= parent_row.right(),
        "200px submenu {child:?} did not open on the right of {parent_row:?} when 210px fit there"
    );
    assert_eq!(child.size.width, px(200.));
    assert!(child.right() <= wide_viewport.width - px(8.));
}

#[gpui::test]
fn narrow_window_submenu_stacks_vertically_with_visible_label(cx: &mut TestAppContext) {
    // 250px viewport with a 200px parent at x=8..208 leaves exactly 32px on the right,
    // which is below surface_min_width (200px). The submenu must stack above or below
    // its parent row with a visible label and cover neither the parent row nor pointer.
    let viewport = gpui::size(px(250.), px(260.));
    let mut fixture = Fixture::open_sized(cx, viewport, |host, _, _| {
        let focus = host.target.clone();
        div()
            .id("narrow-submenu-target")
            .size_full()
            .key_context("NarrowSubmenuTarget")
            .track_focus(&focus)
            .on_action(|_: &CheckedWrap, _, _| {})
            .into_any_element()
    });
    let target = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.target.clone());
    fixture.visual.update(|_, cx| {
        cx.bind_keys([gpui::KeyBinding::new(
            "f8",
            CheckedWrap,
            Some("NarrowSubmenuTarget"),
        )]);
    });
    fixture.focus(&target);

    fixture.visual.update(|window, cx| {
        let target = target.clone();
        Menu::new("narrow-submenu-parent")
            .entry("First", |_, _| {})
            .submenu("More", move |menu| {
                menu.action("Run Sample", Box::new(CheckedWrap), Some(target.clone()))
                    .checked(true)
            })
            .open(window, cx, point(px(6.), px(40.)));
    });
    fixture.draw();

    let parent = fixture.bounds("menu-surface");
    assert_eq!(parent.left(), px(8.));
    assert_eq!(parent.right(), px(208.));
    assert_eq!(parent.size.width, px(200.));

    let parent_row = fixture.bounds("menu-row-1");
    let pointer = parent_row.center();
    fixture
        .visual
        .simulate_mouse_move(pointer, None, Modifiers::default());
    fixture.draw();
    cx.dispatcher.advance_clock(Duration::from_millis(160));
    fixture.draw();

    let (_, _, sub_nodes) = fixture
        .visual
        .update(|window, cx| Menu::submenu_a11y_nodes(window, cx).expect("open submenu"));
    let run_sample = &sub_nodes[0].1;
    assert_eq!(run_sample.label(), Some("Run Sample"));
    assert_eq!(run_sample.role(), Role::MenuItemCheckBox);
    assert_eq!(run_sample.toggled(), Some(Toggled::True));
    assert_eq!(
        run_sample
            .keyboard_shortcut()
            .map(str::to_lowercase)
            .as_deref(),
        Some("f8")
    );

    let child = fixture.bounds("menu-submenu");
    let sub_row = fixture.bounds("menu-row-0");
    let sub_label = fixture.bounds("menu-row-0-label");
    assert!(
        child.contains(&sub_row.center()),
        "submenu row 0 {sub_row:?} is not inside submenu {child:?}"
    );

    let above_or_below = child.bottom() <= parent_row.top() || child.top() >= parent_row.bottom();
    let to_the_side = child.left() >= parent_row.right() || child.right() <= parent_row.left();
    assert!(
        above_or_below && !to_the_side,
        "narrow-window submenu {child:?} should open above or below parent row {parent_row:?}, not to the side (label bounds: {sub_label:?})"
    );
    assert!(
        child.left() >= px(8.)
            && child.right() <= viewport.width - px(8.)
            && child.top() >= px(8.)
            && child.bottom() <= viewport.height - px(8.),
        "narrow-window submenu {child:?} violated 8px margins in {viewport:?}"
    );

    assert!(
        sub_label.size.width > px(0.),
        "submenu label {sub_label:?} has no visible width inside row {sub_row:?} (submenu {child:?})"
    );
    assert!(
        sub_label.left() >= sub_row.left()
            && sub_label.right() <= sub_row.right()
            && sub_label.top() >= sub_row.top()
            && sub_label.bottom() <= sub_row.bottom(),
        "submenu label {sub_label:?} escaped row bounds {sub_row:?}"
    );

    let overlaps_parent_row = child.left() < parent_row.right()
        && child.right() > parent_row.left()
        && child.top() < parent_row.bottom()
        && child.bottom() > parent_row.top();
    assert!(
        !overlaps_parent_row,
        "narrow-window submenu {child:?} covered parent row {parent_row:?}"
    );
    assert!(
        !child.contains(&pointer),
        "narrow-window submenu {child:?} covered pointer {pointer:?}"
    );
}

#[gpui::test]
fn leaving_submenu_row_for_disabled_row_cancels_pending_submenu_open(cx: &mut TestAppContext) {
    use std::{cell::Cell, rc::Rc};

    // 430px viewport with a 200px parent at x=100..300 leaves 90px on the left and
    // 120px on the right, so the submenu stacks below its row, covering the next row.
    let viewport = gpui::size(px(430.), px(260.));
    let child_hits = Rc::new(Cell::new(0u32));
    let hits = child_hits.clone();
    let mut fixture = Fixture::open_sized(cx, viewport, |_, _, _| div().into_any_element());
    fixture.visual.update(|window, cx| {
        Menu::new("hover-cancel-submenu")
            .entry("First", |_, _| {})
            .submenu("More", move |menu| {
                menu.entry("Run child", move |_, _| {
                    hits.set(hits.get() + 1);
                })
            })
            .entry("Disabled", |_, _| {})
            .disabled(true)
            .open(window, cx, point(px(98.), px(40.)));
    });
    fixture.draw();

    let parent = fixture.bounds("menu-surface");
    assert_eq!(parent.left(), px(100.));
    assert_eq!(parent.size.width, px(200.));
    let submenu_row = fixture.bounds("menu-row-1");
    let disabled_row = fixture.bounds("menu-row-2");

    // Hover the submenu row, then move onto the disabled row before the 150ms delay ends.
    fixture
        .visual
        .simulate_mouse_move(submenu_row.center(), None, Modifiers::default());
    fixture.draw();
    cx.dispatcher.advance_clock(Duration::from_millis(50));
    fixture.draw();
    assert!(
        fixture.visual.debug_bounds("menu-submenu").is_none(),
        "submenu opened before the 150ms hover delay elapsed"
    );
    fixture
        .visual
        .simulate_mouse_move(disabled_row.center(), None, Modifiers::default());
    fixture.draw();
    cx.dispatcher.advance_clock(Duration::from_millis(160));
    fixture.draw();
    assert!(
        fixture.visual.debug_bounds("menu-submenu").is_none(),
        "submenu opened after pointer left submenu row {submenu_row:?} for disabled row {disabled_row:?} before the hover delay"
    );

    // Clicking the disabled row under the pointer must not run a child command.
    fixture
        .visual
        .simulate_click(disabled_row.center(), Modifiers::default());
    fixture.draw();
    assert_eq!(child_hits.get(), 0);
    fixture.bounds("menu-surface");

    // Hovering and staying on the submenu row still opens it after the 150ms delay.
    fixture
        .visual
        .simulate_mouse_move(submenu_row.center(), None, Modifiers::default());
    fixture.draw();
    cx.dispatcher.advance_clock(Duration::from_millis(160));
    fixture.draw();
    let child = fixture.bounds("menu-submenu");
    assert!(
        child.top() >= submenu_row.bottom() && !child.contains(&submenu_row.center()),
        "submenu {child:?} did not stack below submenu row {submenu_row:?}"
    );
    assert!(
        child.contains(&disabled_row.center()),
        "stacked submenu {child:?} should cover disabled row {disabled_row:?} once open"
    );

    // Moving from the open submenu's parent row across the gap into the submenu
    // keeps it open and lets the user activate its child item.
    for at in [
        point(
            submenu_row.center().x,
            (submenu_row.bottom() + child.top()) / 2.,
        ),
        child.center(),
    ] {
        fixture
            .visual
            .simulate_mouse_move(at, None, Modifiers::default());
        fixture.draw();
    }
    cx.dispatcher.advance_clock(Duration::from_millis(160));
    fixture.draw();
    fixture.bounds("menu-submenu");
    fixture
        .visual
        .simulate_click(child.center(), Modifiers::default());
    fixture.draw();
    assert_eq!(child_hits.get(), 1);
    assert_closed(&mut fixture);
}

// A dropdown currently accepts plain options. Compare the entry geometry it
// actually renders with the context menu, which exercises all three row kinds.
#[cfg(feature = "dev")]
#[gpui::test]
fn context_and_dropdown_rows_scale_and_share_drawn_hit_and_accessibility_bounds(
    cx: &mut TestAppContext,
) {
    use gpui::{Bounds, Pixels, accesskit::Rect, size};
    use std::{cell::Cell, rc::Rc};

    let mut heights = Vec::new();
    for (density, font) in [
        ("compact", 16.),
        ("default", 16.),
        ("comfortable", 16.),
        ("default", 24.),
    ] {
        let chosen = Rc::new(Cell::new(None));
        let selected = chosen.clone();
        let mut app = cx.new_app();
        let mut fixture =
            Fixture::open_sized(&mut app, size(px(630.), px(420.)), move |host, _, _| {
                let selected = selected.clone();
                let dropdown_selection = selected.clone();
                div()
                    .child(
                        div()
                            .id("metric-context")
                            .debug_selector(|| "metric-context".into())
                            .absolute()
                            .top(px(30.))
                            .left(px(25.))
                            .w(px(145.))
                            .h(px(30.))
                            .track_focus(&host.target)
                            .context_menu(move |_, _, _| {
                                let selected = selected.clone();
                                Menu::new("metric-menu")
                                    .header("Group")
                                    .entry("First", move |_, _| selected.set(Some(0)))
                                    .separator()
                                    .entry("Second", |_, _| {})
                            }),
                    )
                    .child(
                        div().absolute().top(px(30.)).left(px(230.)).child(
                            yard_ui::Dropdown::new(
                                "metric-dropdown",
                                "Options",
                                vec!["First".into(), "Second".into()],
                                None,
                            )
                            .on_select(move |index, _, _| dropdown_selection.set(Some(index))),
                        ),
                    )
                    .into_any_element()
            });

        let path = std::env::temp_dir().join(format!(
            "yard-menu-metrics-{}-{density}-{font}.json",
            std::process::id()
        ));
        let settings = serde_json::json!({
            "theme": { "ui_density": density, "ui_font_size": font, "mode": "dark" }
        });
        std::fs::write(&path, settings.to_string()).unwrap();
        fixture.visual.update(|window, cx| {
            yard_settings::init(cx);
            yard_settings::load(cx, path.clone());
            yard_ui::apply_theme_setting(cx);
            let font_size = yard_ui::ui_font_size(cx);
            assert_eq!(font_size, px(font));
            window.set_rem_size(font_size);
        });
        std::fs::remove_file(path).unwrap();
        fixture.draw();

        let context = fixture.bounds("metric-context").center();
        fixture.right_click(context, Modifiers::default());
        let selectors = ["menu-row-0", "menu-row-1", "menu-row-2", "menu-row-3"];
        let drawn = selectors.map(|selector| fixture.bounds(selector));
        let [header, entry, separator, second] = drawn;
        assert_eq!(entry.size.height, second.size.height);
        if density == "default" && font == 16. {
            assert_eq!(entry.size.height, px(28.));
        }
        assert!(
            px(0.) < separator.size.height && separator.size.height < entry.size.height,
            "{density}, {font}: {separator:?}, {entry:?}",
        );
        for pair in drawn.windows(2) {
            assert_eq!(pair[0].bottom(), pair[1].top(), "{density}, {font}");
        }
        heights.push([header.size.height, entry.size.height]);

        let expected_rect = |bounds: Bounds<Pixels>, scale: f32| {
            let at = |value: Pixels| f64::from(value.as_f32() * scale);
            Rect::new(
                at(bounds.left()),
                at(bounds.top()),
                at(bounds.right()),
                at(bounds.bottom()),
            )
        };
        let scale = fixture.visual.update(|window, _| window.scale_factor());
        let (_, _, rows) = nodes(&mut fixture);
        assert_eq!(rows.len(), drawn.len());
        for ((_, node), bounds) in rows.iter().zip(drawn) {
            assert_eq!(
                node.bounds(),
                Some(expected_rect(bounds, scale)),
                "{density}, {font}: {:?}",
                node.role(),
            );
        }

        // Probe both sides of the boundary between the entry and separator.
        for (y, expected) in [
            (header.center().y, None),
            (separator.top() + px(0.5), None),
            (entry.bottom() - px(0.5), Some(0)),
        ] {
            fixture
                .visual
                .simulate_click(point(entry.center().x, y), Modifiers::default());
            fixture.draw();
            assert_eq!(chosen.get(), expected, "{density}, {font}, y={y:?}");
        }
        assert_closed(&mut fixture);

        chosen.set(None);
        fixture.click("metric-dropdown");
        let options = [fixture.bounds("menu-row-0"), fixture.bounds("menu-row-1")];
        let (_, _, rows) = nodes(&mut fixture);
        assert_eq!(rows.len(), options.len());
        for ((_, node), bounds) in rows.iter().zip(options) {
            assert_eq!(bounds.size.height, entry.size.height, "{density}, {font}");
            assert_eq!(node.bounds(), Some(expected_rect(bounds, scale)));
        }
        fixture.visual.simulate_click(
            point(options[1].center().x, options[1].top() + px(0.5)),
            Modifiers::default(),
        );
        fixture.draw();
        assert_eq!(chosen.get(), Some(1), "{density}, {font}");
    }

    for (index, kind) in ["header", "entry"].into_iter().enumerate() {
        let [compact, default, comfortable, large] = [
            heights[0][index],
            heights[1][index],
            heights[2][index],
            heights[3][index],
        ];
        assert!(
            compact < default && default < comfortable,
            "{kind}: {heights:?}"
        );
        assert!(default < large, "{kind}: {heights:?}");
    }
}

fn open_fractional_submenu(
    cx: &mut TestAppContext,
    width: f32,
    fill: impl FnOnce(Menu) -> Menu,
) -> (Fixture, gpui::Bounds<gpui::Pixels>) {
    let mut fixture = Fixture::open_sized(cx, gpui::size(px(width), px(420.)), |_, _, _| {
        div().into_any_element()
    });
    fixture.visual.update(|window, cx| {
        window.set_rem_size(px(16.3));
        Menu::new("fractional-submenu-parent")
            .submenu("More", fill)
            .open(window, cx, point(px(30.), px(40.)));
    });
    fixture.draw();
    let row = fixture.bounds("menu-row-0");
    fixture.key("right");
    (fixture, row)
}

#[gpui::test]
fn viewport_height_submenu_places_beside_its_parent_at_fractional_scale(cx: &mut TestAppContext) {
    let (mut fixture, parent_row) = open_fractional_submenu(cx, 760., |menu| {
        (0..30).fold(menu, |menu, index| {
            menu.entry(format!("Choice {index}"), |_, _| {})
        })
    });
    let submenu = fixture.bounds("menu-submenu");
    assert!(submenu.left() >= parent_row.right(), "{submenu:?}");
    assert!(
        submenu.size.height > px(400.) && submenu.bottom() <= px(420.),
        "{submenu:?}"
    );
}

#[gpui::test]
fn viewport_width_submenu_stacks_below_its_parent_at_fractional_scale(cx: &mut TestAppContext) {
    let (mut fixture, parent_row) =
        open_fractional_submenu(cx, 320., |menu| menu.entry(WIDE_SUBMENU_LABEL, |_, _| {}));
    let submenu = fixture.bounds("menu-submenu");
    assert!(submenu.top() >= parent_row.bottom(), "{submenu:?}");
    assert!(
        submenu.size.width > px(300.) && submenu.right() <= px(320.),
        "{submenu:?}"
    );
}

#[gpui::test]
fn open_dropdown_follows_its_trigger_when_the_layout_moves(cx: &mut TestAppContext) {
    let left = std::rc::Rc::new(std::cell::Cell::new(px(40.)));
    let layout = left.clone();
    let mut fixture = Fixture::open_sized(cx, gpui::size(px(760.), px(420.)), move |_, _, _| {
        div()
            .absolute()
            .top(px(30.))
            .left(layout.get())
            .child(
                yard_ui::Dropdown::new("moving-dropdown", "Choice", vec!["First".into()], None)
                    .on_select(|_, _, _| {}),
            )
            .into_any_element()
    });
    fixture.click("moving-dropdown");
    let before = fixture.bounds("menu-surface").left() - fixture.bounds("moving-dropdown").left();

    left.set(px(200.));
    fixture
        .root
        .update(&mut fixture.visual, |_, cx| cx.notify());
    fixture.draw();
    fixture.draw();

    let trigger = fixture.bounds("moving-dropdown");
    assert_eq!(trigger.left(), px(200.));
    assert_eq!(
        fixture.bounds("menu-surface").left() - trigger.left(),
        before
    );
}

#[gpui::test]
fn removing_a_focused_dropdown_trigger_dismisses_its_menu(cx: &mut TestAppContext) {
    let show = std::rc::Rc::new(std::cell::Cell::new(true));
    let layout = show.clone();
    let mut fixture = Fixture::open(cx, move |_, _, _| {
        div()
            .children(layout.get().then(|| {
                yard_ui::Dropdown::new("removed-dropdown", "Choice", vec!["First".into()], None)
                    .on_select(|_, _, _| {})
            }))
            .into_any_element()
    });
    fixture.click("removed-dropdown");
    focus_open_dropdown(&mut fixture);
    fixture.bounds("menu-surface");

    show.set(false);
    fixture
        .root
        .update(&mut fixture.visual, |_, cx| cx.notify());
    fixture.draw();
    fixture.draw();

    assert!(fixture.visual.debug_bounds("removed-dropdown").is_none());
    assert_closed(&mut fixture);
}

fn focus_open_dropdown(fixture: &mut Fixture) {
    for _ in 0..3 {
        fixture
            .visual
            .update(|window, cx| window.simulate_next_frame(cx));
        fixture.draw();
    }
}

#[gpui::test]
fn selected_accessibility_bounds_follow_scrolled_context_and_dropdown_rows(
    cx: &mut TestAppContext,
) {
    use gpui::accesskit::Rect;

    const LAST: usize = 39;
    let mut fixture = Fixture::open(cx, |_, _, _| {
        div()
            .absolute()
            .left(px(35.))
            .top(px(40.))
            .child(
                yard_ui::Dropdown::new(
                    "scrolling-dropdown",
                    "Options",
                    (0..=LAST)
                        .map(|index| format!("Option {index}").into())
                        .collect(),
                    Some(LAST),
                )
                .on_select(|_, _, _| {}),
            )
            .into_any_element()
    });
    fixture.visual.update(|window, cx| {
        window.set_rem_size(px(20.));
        (0..=LAST)
            .fold(Menu::new("scrolling-context"), |menu, index| {
                menu.entry(format!("Option {index}"), |_, _| {})
            })
            .open(window, cx, point(px(35.), px(40.)));
    });
    fixture.draw();
    let (_, root, rows) = nodes(&mut fixture);
    assert_eq!(root.active_descendant(), Some(rows[0].0));
    assert!(rows[LAST].1.bounds().is_none());
    fixture.key("end");

    let assert_bounds = |fixture: &mut Fixture| {
        let drawn = fixture.bounds("menu-row-39");
        let surface = fixture.bounds("menu-surface");
        assert!(
            surface.contains(&drawn.center()),
            "{drawn:?} outside {surface:?}"
        );
        let scale = fixture.visual.update(|window, _| window.scale_factor());
        let screen = |position: gpui::Pixels| f64::from(position.as_f32() * scale);
        let (_, root, rows) = nodes(fixture);
        assert_eq!(root.active_descendant(), Some(rows[LAST].0));
        assert_eq!(rows[LAST].1.label(), Some("Option 39"));
        assert_eq!(
            rows[LAST].1.bounds(),
            Some(Rect::new(
                screen(drawn.left()),
                screen(drawn.top()),
                screen(drawn.right()),
                screen(drawn.bottom())
            )),
        );
        assert!(
            rows[0].1.bounds().is_none(),
            "first row remains outside the viewport"
        );
    };
    assert_bounds(&mut fixture);
    fixture.key("escape");

    fixture.click("scrolling-dropdown");
    focus_open_dropdown(&mut fixture);
    assert_bounds(&mut fixture);
}
