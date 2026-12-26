use gpui::{
    AppContext, Bounds, Hsla, IntoElement, Modifiers, Pixels, Render, Styled, TestAppContext,
    VisualTestContext, Window, div, px, size,
};
use yard_shell::{Bars, Extension};
use yard_ui::TextColor;

gpui::actions!(menu_bar_always_underline_tests, [FirstAction, SecondAction]);

struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

fn draw(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    for _ in 0..2 {
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
    }
}

fn bounds(visual: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} was not drawn"))
}

fn underlines_in(
    visual: &mut VisualTestContext,
    area: Bounds<Pixels>,
) -> Vec<(Bounds<Pixels>, Hsla, bool)> {
    visual.update(|window, _| {
        let scale = window.scale_factor();
        window
            .painted_underlines()
            .into_iter()
            .filter_map(|underline| {
                let rect = underline.bounds.map(|pixel| px(pixel.as_f32() / scale));
                let intersects = rect.left() < area.right()
                    && rect.right() > area.left()
                    && rect.top() < area.bottom()
                    && rect.bottom() > area.top();
                intersects.then_some((rect, underline.color, underline.wavy != false.into()))
            })
            .collect()
    })
}

fn assert_no_bar_underlines(visual: &mut VisualTestContext, context: &str) {
    let bar = bounds(visual, "yard-menu-bar");
    let found = underlines_in(visual, bar);
    assert!(
        found.is_empty(),
        "{context}: expected no underlines in menu bar {bar:?}, found {found:?}"
    );
}

fn open_shell_window(cx: &mut TestAppContext) -> VisualTestContext {
    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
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
    cx.simulate_window_resize(window.into(), size(px(1000.), px(600.)));
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    draw(&mut visual);
    visual.update(|window, _| window.activate_window());
    draw(&mut visual);
    visual
}

fn assert_single_letter_underline_in(
    visual: &mut VisualTestContext,
    selector: &'static str,
    expected_color: Hsla,
    context: &str,
) {
    let area = bounds(visual, selector);
    let found = underlines_in(visual, area);
    assert_eq!(
        found.len(),
        1,
        "{context}: expected one access-key underline inside {selector} ({area:?}), found {found:?}"
    );
    let (rect, color, wavy) = found[0];
    assert_eq!(color, expected_color, "{context}: underline color");
    assert!(!wavy, "{context}: underline must not be wavy");
    assert!(
        rect.size.width > px(0.) && rect.size.width < area.size.width * 0.65,
        "{context}: underline {rect:?} inside {selector} ({area:?}) should cover one letter"
    );
}

#[gpui::test]
fn windows_always_underline_setting_draws_underlines_at_rest_and_in_open_menus(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_shell::force_menu_bar(cx, true);
        yard_shell::set_menu_bar_always_underline(cx, false);
        yard_shell::configure_bars(cx, Bars::default());
        cx.on_action(|_: &FirstAction, _| {});
        cx.on_action(|_: &SecondAction, _| {});
        let ext = Extension::new(cx, "menu-bar-underline-test").unwrap();
        ext.register(cx, "menu-bar-underline-test.blank", &[], |_, _, _, cx| {
            cx.new(|_| Blank).into()
        });
        ext.place_root(cx, "menu-bar-underline-root", "yard.row");
        ext.place(
            cx,
            "menu-bar-underline-blank",
            "menu-bar-underline-test.blank",
            "menu-bar-underline-root",
            "children",
        );
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("&File").items(vec![
                    gpui::MenuItem::action("&New", FirstAction),
                    gpui::MenuItem::action("E&xit", SecondAction),
                ]),
                gpui::Menu::new("E&dit").items(vec![gpui::MenuItem::action("&Undo", SecondAction)]),
            ],
        );
    });
    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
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
    cx.simulate_window_resize(window.into(), size(px(1000.), px(600.)));
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, _| window.activate_window());
    draw(&mut visual);
    let text_color = visual.read(|cx| TextColor::Default.hsla(cx));

    // With always-underline off, resting bar draws no underlines.
    let bar = bounds(&mut visual, "yard-menu-bar");
    assert!(
        underlines_in(&mut visual, bar).is_empty(),
        "with always-underline off, resting bar must draw no underlines"
    );

    // Turning the Windows system setting seam on underlines top-level menus at rest (no Alt held, bar not entered).
    cx.update(|cx| yard_shell::set_menu_bar_always_underline(cx, true));
    draw(&mut visual);
    assert_single_letter_underline_in(&mut visual, "app-menu-0", text_color, "always-underline on");
    assert_single_letter_underline_in(&mut visual, "app-menu-1", text_color, "always-underline on");

    // Opening a menu via pointer click while always-underline is on also underlines menu rows.
    let at = bounds(&mut visual, "app-menu-0").center();
    visual.simulate_click(at, Modifiers::default());
    draw(&mut visual);
    assert_single_letter_underline_in(
        &mut visual,
        "menu-row-0-label",
        text_color,
        "always-underline open menu row 0",
    );
    assert_single_letter_underline_in(
        &mut visual,
        "menu-row-1-label",
        text_color,
        "always-underline open menu row 1",
    );
    visual.simulate_click(at, Modifiers::default());
    draw(&mut visual);

    // Turning the seam back off removes resting underlines.
    cx.update(|cx| yard_shell::set_menu_bar_always_underline(cx, false));
    draw(&mut visual);
    assert_no_bar_underlines(
        &mut visual,
        "turning always-underline off must hide resting underlines",
    );
}

#[gpui::test]
fn windows_keyboard_cues_refreshes_on_window_activation_and_applies_to_new_windows(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_shell::force_menu_bar(cx, true);
        yard_shell::set_menu_bar_system_always_underline(cx, false);
        yard_shell::configure_bars(cx, Bars::default());
        cx.on_action(|_: &FirstAction, _| {});
        cx.on_action(|_: &SecondAction, _| {});
        let ext = Extension::new(cx, "menu-bar-underline-refresh-test").unwrap();
        ext.register(
            cx,
            "menu-bar-underline-refresh-test.blank",
            &[],
            |_, _, _, cx| cx.new(|_| Blank).into(),
        );
        ext.place_root(cx, "menu-bar-underline-refresh-root", "yard.row");
        ext.place(
            cx,
            "menu-bar-underline-refresh-blank",
            "menu-bar-underline-refresh-test.blank",
            "menu-bar-underline-refresh-root",
            "children",
        );
        yard_shell::set_menus(
            cx,
            vec![
                gpui::Menu::new("&File").items(vec![
                    gpui::MenuItem::action("&New", FirstAction),
                    gpui::MenuItem::action("E&xit", SecondAction),
                ]),
                gpui::Menu::new("E&dit").items(vec![gpui::MenuItem::action("&Undo", SecondAction)]),
            ],
        );
    });

    let mut first = open_shell_window(cx);
    let text_color = first.read(|cx| TextColor::Default.hsla(cx));

    // Initial simulated system setting is off: no resting underlines.
    assert_no_bar_underlines(&mut first, "initial system keyboard cues off");

    // Flip the simulated system value to on while the app runs; until window activation
    // rereads the system value, the existing bar keeps its prior state.
    first.deactivate_window();
    cx.update(|cx| yard_shell::set_menu_bar_system_always_underline(cx, true));
    draw(&mut first);
    assert_no_bar_underlines(
        &mut first,
        "simulated system value change must wait for window activation to reread",
    );

    // Activating the window rereads the simulated system value and redraws resting underlines.
    first.update(|window, _| window.activate_window());
    draw(&mut first);
    assert_single_letter_underline_in(
        &mut first,
        "app-menu-0",
        text_color,
        "window 1 activated after system cues turned on",
    );
    assert_single_letter_underline_in(
        &mut first,
        "app-menu-1",
        text_color,
        "window 1 activated after system cues turned on",
    );

    // A newly opened window uses the updated value without restart.
    let mut second = open_shell_window(cx);
    assert_single_letter_underline_in(
        &mut second,
        "app-menu-0",
        text_color,
        "newly opened window 2 with system cues on",
    );
    assert_single_letter_underline_in(
        &mut second,
        "app-menu-1",
        text_color,
        "newly opened window 2 with system cues on",
    );

    // Flip the simulated system value back to off while running: activating window 1
    // clears its resting underlines, and a newly opened window also has them off.
    second.deactivate_window();
    cx.update(|cx| yard_shell::set_menu_bar_system_always_underline(cx, false));
    draw(&mut first);
    assert_single_letter_underline_in(
        &mut first,
        "app-menu-0",
        text_color,
        "window 1 keeps resting underlines until activated",
    );

    first.update(|window, _| window.activate_window());
    draw(&mut first);
    assert_no_bar_underlines(
        &mut first,
        "window 1 activated after system cues turned off",
    );

    let mut third = open_shell_window(cx);
    assert_no_bar_underlines(
        &mut third,
        "newly opened window 3 after system cues turned off",
    );

    // Flip back to on without reactivating any prior window: a newly opened window
    // rereads the updated value on activation and shows resting underlines.
    third.deactivate_window();
    cx.update(|cx| yard_shell::set_menu_bar_system_always_underline(cx, true));
    let mut fourth = open_shell_window(cx);
    assert_single_letter_underline_in(
        &mut fourth,
        "app-menu-0",
        text_color,
        "newly opened window 4 reads updated system cues on activation",
    );
    assert_single_letter_underline_in(
        &mut fourth,
        "app-menu-1",
        text_color,
        "newly opened window 4 reads updated system cues on activation",
    );
}
