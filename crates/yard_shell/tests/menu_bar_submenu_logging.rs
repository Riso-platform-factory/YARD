use gpui::{
    AppContext, IntoElement, KeyUpEvent, Keystroke, Modifiers, Render, Styled, TestAppContext,
    VisualTestContext, Window, div, px, size,
};
use yard_shell::{Bars, Extension};
use yard_test::capture_trace;

yard_test::install_before_main!();

gpui::actions!(menu_bar_submenu_logging_tests, [LeafAction]);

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

fn press_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .unwrap()
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(KeyUpEvent { keystroke });
    draw(visual);
}

#[gpui::test]
fn application_menu_nested_submenus_log_no_error(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_shell::force_menu_bar(cx, true);
        yard_shell::configure_bars(cx, Bars::default());
        cx.on_action(|_: &LeafAction, _| {});
        let ext = Extension::new(cx, "menu-bar-submenu-logging-test").unwrap();
        ext.register(
            cx,
            "menu-bar-submenu-logging-test.blank",
            &[],
            |_, _, _, cx| cx.new(|_| Blank).into(),
        );
        ext.place_root(cx, "menu-bar-submenu-root", "yard.row");
        ext.place(
            cx,
            "menu-bar-submenu-blank",
            "menu-bar-submenu-logging-test.blank",
            "menu-bar-submenu-root",
            "children",
        );
    });
    let window = {
        let open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let out = slot.clone();
        cx.update(|cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(open.await);
            })
            .detach();
        });
        cx.run_until_parked();
        slot.borrow_mut().take().unwrap().unwrap()
    };
    cx.simulate_window_resize(window.into(), size(px(1000.), px(600.)));
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, _| window.activate_window());
    draw(&mut visual);

    capture_trace(|trace| {
        cx.update(|cx| {
            yard_shell::set_menus(
                cx,
                vec![
                    gpui::Menu::new("File").items(vec![gpui::MenuItem::submenu(
                        gpui::Menu::new("Recent").items(vec![gpui::MenuItem::submenu(
                            gpui::Menu::new("Older")
                                .items(vec![gpui::MenuItem::action("Item", LeafAction)]),
                        )]),
                    )]),
                    gpui::Menu::new("Edit")
                        .items(vec![gpui::MenuItem::action("Edit Item", LeafAction)]),
                    gpui::Menu::new("View")
                        .items(vec![gpui::MenuItem::action("View Item", LeafAction)]),
                    gpui::Menu::new("Window")
                        .items(vec![gpui::MenuItem::action("Window Item", LeafAction)]),
                    gpui::Menu::new("Help")
                        .items(vec![gpui::MenuItem::action("Help Item", LeafAction)]),
                ],
            );
        });
        draw(&mut visual);

        // Wide bar: open File and expand Recent.
        let file = visual.debug_bounds("app-menu-0").expect("app-menu-0");
        visual.simulate_click(file.center(), Modifiers::default());
        draw(&mut visual);
        press_key(&mut visual, "home");
        press_key(&mut visual, "right");
        visual.debug_bounds("menu-submenu").expect("menu-submenu");
        press_key(&mut visual, "escape");
        press_key(&mut visual, "escape");

        // Collapsed bar: open Application menu and expand File.
        cx.simulate_window_resize(window.into(), size(px(180.), px(600.)));
        draw(&mut visual);
        let overflow = visual
            .debug_bounds("yard-menu-bar-overflow")
            .expect("yard-menu-bar-overflow");
        visual.simulate_click(overflow.center(), Modifiers::default());
        draw(&mut visual);
        press_key(&mut visual, "home");
        press_key(&mut visual, "right");
        visual.debug_bounds("menu-submenu").expect("menu-submenu");

        trace.assert_no_errors();
        let has_error_line = trace
            .lines()
            .into_iter()
            .any(|line| line.level == tracing::Level::ERROR);
        assert!(
            !has_error_line,
            "application menu must log no ERROR trace lines: {:?}",
            trace.lines()
        );
    });
}
