#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;
#[allow(dead_code)]
#[path = "support/menu.rs"]
mod support;

use gpui::{
    Background, InteractiveElement, IntoElement, Modifiers, MouseButton, ParentElement, Styled,
    TestAppContext,
    accesskit::{Action, HasPopup, Role},
    div, point, px,
};
use support::Fixture;
use yard_ui::{Button, Menu, MenuButton};

fn background_in(fixture: &mut Fixture, selector: &'static str) -> Option<Background> {
    let area = fixture.bounds(selector);
    fixture.visual.update(|window, _| {
        let scale = window.scale_factor();
        window.painted_quads().into_iter().rev().find_map(|quad| {
            let rect = quad.bounds.map(|pixel| px(pixel.as_f32() / scale));
            (rect.contains(&area.center())
                && rect.size.width <= area.size.width + px(1.)
                && rect.size.height <= area.size.height + px(1.)
                && !quad.background.is_transparent())
            .then_some(quad.background)
        })
    })
}

fn open_menu_button_fixture(cx: &mut TestAppContext, with_reference: bool) -> Fixture {
    Fixture::open(cx, move |host, _, _| {
        let hits = host.hits.clone();
        div()
            .size_full()
            .relative()
            .child(
                div()
                    .absolute()
                    .top(px(24.))
                    .left(px(35.))
                    .debug_selector(|| "menu-btn".into())
                    .child(
                        MenuButton::new("test-menu-btn", "Actions").menu(move |_, _| {
                            let hits = hits.clone();
                            Menu::new("btn-menu")
                                .entry("Run", move |_, _| hits.borrow_mut().push("run"))
                        }),
                    ),
            )
            .children(with_reference.then(|| {
                div()
                    .absolute()
                    .top(px(24.))
                    .left(px(160.))
                    .debug_selector(|| "ref-btn".into())
                    .child(Button::new("ref-button", "Actions"))
            }))
            .into_any_element()
    })
}

#[gpui::test]
fn menu_button_hover_and_pressed_differ_from_rest_and_match_default_button(
    cx: &mut TestAppContext,
) {
    let mut fixture = open_menu_button_fixture(cx, true);

    // Move pointer away so both buttons rest.
    fixture
        .visual
        .simulate_mouse_move(point(px(400.), px(220.)), None, Modifiers::default());
    fixture.draw();

    let btn_bounds = fixture.bounds("menu-btn");
    let ref_bounds = fixture.bounds("ref-btn");
    let rest = background_in(&mut fixture, "menu-btn");

    fixture.hover("menu-btn");
    let hover = background_in(&mut fixture, "menu-btn");
    assert_ne!(
        hover, rest,
        "MenuButton hover background must differ from rest: rest={rest:?}, hover={hover:?}"
    );

    let center = btn_bounds.center();
    fixture
        .visual
        .simulate_mouse_down(center, MouseButton::Left, Modifiers::default());
    fixture.draw();
    let pressed = background_in(&mut fixture, "menu-btn");
    assert_ne!(
        pressed, rest,
        "MenuButton pressed background must differ from rest: rest={rest:?}, pressed={pressed:?}"
    );
    assert_ne!(
        pressed, hover,
        "MenuButton pressed background must differ from hover: hover={hover:?}, pressed={pressed:?}"
    );

    assert_eq!(
        btn_bounds.size.height, ref_bounds.size.height,
        "MenuButton should use the shared Button's default height: menu={btn_bounds:?}, ref={ref_bounds:?}"
    );
}

#[gpui::test]
fn menu_button_press_and_release_elsewhere_opens_nothing(cx: &mut TestAppContext) {
    let mut fixture = open_menu_button_fixture(cx, false);
    let center = fixture.bounds("menu-btn").center();
    let elsewhere = point(px(360.), px(200.));

    fixture
        .visual
        .simulate_mouse_down(center, MouseButton::Left, Modifiers::default());
    fixture.draw();
    assert!(
        fixture.visual.debug_bounds("menu-surface").is_none(),
        "pressing MenuButton must not open the menu before release"
    );

    fixture
        .visual
        .simulate_mouse_move(elsewhere, Some(MouseButton::Left), Modifiers::default());
    fixture
        .visual
        .simulate_mouse_up(elsewhere, MouseButton::Left, Modifiers::default());
    fixture.draw();

    assert!(
        fixture.visual.debug_bounds("menu-surface").is_none(),
        "releasing elsewhere must not open the MenuButton's menu"
    );
}

#[gpui::test]
fn menu_button_exposes_role_popup_expanded_keys_and_toggle(cx: &mut TestAppContext) {
    let mut fixture = open_menu_button_fixture(cx, false);
    let node = |fixture: &mut Fixture| {
        fixture
            .visual
            .update(|window, cx| MenuButton::new("test-menu-btn", "Actions").a11y_node(window, cx))
    };

    let closed = node(&mut fixture);
    assert_eq!(closed.role(), Role::Button);
    assert_eq!(closed.label(), Some("Actions"));
    assert_eq!(closed.has_popup(), Some(HasPopup::Menu));
    assert_eq!(closed.is_expanded(), Some(false));

    // Click opens; second click toggles closed.
    fixture.click("menu-btn");
    fixture.bounds("menu-surface");
    assert_eq!(node(&mut fixture).is_expanded(), Some(true));
    fixture.click("menu-btn");
    assert!(fixture.visual.debug_bounds("menu-surface").is_none());
    assert_eq!(node(&mut fixture).is_expanded(), Some(false));

    // Focus via keyboard navigation; down, enter, and space each open the menu.
    let outside = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.outside.clone());
    fixture.focus(&outside);
    fixture.key("shift-tab");
    fixture.visual.update(|window, cx| window.focus_prev(cx));
    fixture.draw();
    let btn_focus = fixture.focused().expect("MenuButton focused via shift-tab");
    assert_ne!(
        btn_focus, outside,
        "precondition: focus moved to MenuButton"
    );
    for key in ["down", "enter", "space"] {
        fixture.key(key);
        fixture.bounds("menu-surface");
        assert_eq!(node(&mut fixture).is_expanded(), Some(true), "{key}");
        assert_ne!(fixture.focused(), Some(btn_focus.clone()), "{key}");
        fixture.key("escape");
        assert!(
            fixture.visual.debug_bounds("menu-surface").is_none(),
            "{key}"
        );
        assert_eq!(node(&mut fixture).is_expanded(), Some(false), "{key}");
        assert_eq!(fixture.focused(), Some(btn_focus.clone()), "{key}");
    }
}

#[gpui::test]
fn menu_button_draws_focus_ring_for_keyboard_only(cx: &mut TestAppContext) {
    let mut fixture = open_menu_button_fixture(cx, false);
    let outside = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.outside.clone());

    // Pointer click opens and closes: last input is pointer, so no focus ring.
    fixture.click("menu-btn");
    fixture.click("menu-btn");
    assert!(
        !fixture
            .visual
            .update(|window, _| window.last_input_was_keyboard()),
        "precondition: last input was pointer"
    );
    assert!(
        !fixture.ring("menu-btn"),
        "pointer interaction must not paint a focus ring on MenuButton"
    );

    // Keyboard navigation into MenuButton paints a focus ring.
    fixture.focus(&outside);
    fixture.key("shift-tab");
    fixture.visual.update(|window, cx| window.focus_prev(cx));
    fixture.draw();
    assert_ne!(
        fixture.focused(),
        Some(outside),
        "precondition: focus moved to MenuButton"
    );
    assert!(
        fixture
            .visual
            .update(|window, _| window.last_input_was_keyboard()),
        "precondition: last input was keyboard"
    );
    assert!(
        fixture.ring("menu-btn"),
        "keyboard focus must paint a focus ring on MenuButton"
    );
}

#[gpui::test]
fn menu_button_publishes_click_action_in_accessibility_tree(cx: &mut TestAppContext) {
    let mut fixture = open_menu_button_fixture(cx, false);
    let tree = a11y::draw_tree(&mut fixture.visual);
    let (_, node) = a11y::find_in(&tree, a11y::root_id(&tree), Role::Button, "Actions");
    assert_eq!(node.has_popup(), Some(HasPopup::Menu));
    assert!(!node.is_disabled());
    assert!(node.supports_action(Action::Click));
}
