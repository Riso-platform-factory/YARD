use gpui::{App, IntoElement, Render, TestAppContext, accesskit::Role, point, px};
use yard_shell::Extension;
use yard_ui::Menu;

gpui::actions!(context_contribution_test, [Base, Early, Disabled]);

struct Host;
impl Render for Host {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div()
    }
}

fn register(cx: &mut App, name: &str, order: i32, label: &'static str) -> Extension {
    let extension = Extension::new(cx, name).unwrap();
    extension.contribute_context_menu(cx, "shared-local-id", order, move |menu, _, _| {
        menu.action(label, Box::new(Early), None)
    });
    extension
}

#[gpui::test]
fn contributions_merge_in_order_and_removal_is_scoped_to_owner(cx: &mut TestAppContext) {
    let (owner, early, late) = cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::init(cx);
        let owner = Extension::new(cx, "owner").unwrap();
        let late = register(cx, "late", 20, "Late");
        let early = register(cx, "early", 10, "Early");
        (owner, early, late)
    });
    let window = cx.add_window(|_, _| Host);
    let show = |cx: &mut TestAppContext| {
        window
            .update(cx, |_, window, cx| {
                owner.show_context_menu(
                    window,
                    cx,
                    point(px(10.), px(10.)),
                    Menu::new("acceptance-menu").action("Base", Box::new(Base), None),
                );
                window.refresh();
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |_, window, cx| {
                let (_, _, rows) = Menu::a11y_nodes(window, cx).expect("menu is open");
                rows.into_iter()
                    .filter(|(_, node)| node.role() == Role::MenuItem)
                    .map(|(_, node)| node.label().unwrap().to_owned())
                    .collect::<Vec<_>>()
            })
            .unwrap()
    };
    assert_eq!(show(cx), ["Base", "Early", "Late"]);
    cx.update(|cx| early.remove_context_menu_contribution(cx, "shared-local-id"));
    assert_eq!(show(cx), ["Base", "Late"]);
    cx.update(|cx| late.remove_context_menu_contribution(cx, "shared-local-id"));
    assert_eq!(show(cx), ["Base"]);
}

#[gpui::test]
fn disabled_startup_extension_cannot_contribute_callbacks(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::init(cx);
        let disabled = Extension::new_for_startup(cx, "disabled", false).unwrap();
        disabled.contribute_context_menu(cx, "disabled", 0, |_, _, _| {
            panic!("disabled extension callback must not run")
        });
    });
    let window = cx.add_window(|_, _| Host);
    window
        .update(cx, |_, window, cx| {
            let owner = Extension::new(cx, "owner").unwrap();
            owner.show_context_menu(
                window,
                cx,
                point(px(10.), px(10.)),
                Menu::new("base").action("Base", Box::new(Base), None),
            );
            window.refresh();
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |_, window, cx| {
            let (_, _, rows) = Menu::a11y_nodes(window, cx).unwrap();
            assert_eq!(
                rows.iter()
                    .filter(|(_, node)| node.role() == Role::MenuItem)
                    .count(),
                1
            );
        })
        .unwrap();
}

#[gpui::test]
fn contributed_enabled_state_is_recomputed_when_opening_the_menu(cx: &mut TestAppContext) {
    let enabled = std::rc::Rc::new(std::cell::Cell::new(false));
    let state = enabled.clone();
    let owner = cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::init(cx);
        let owner = Extension::new(cx, "owner").unwrap();
        cx.on_action(|_: &Disabled, _| {});
        let extension = Extension::new(cx, "dynamic").unwrap();
        extension.contribute_context_menu(cx, "dynamic", 0, move |menu, _, _| {
            menu.action_disabled("Dynamic", Box::new(Disabled), None, !state.get())
        });
        owner
    });
    let window = cx.add_window(|_, _| Host);
    for available in [false, true, false] {
        enabled.set(available);
        window
            .update(cx, |_, window, cx| {
                owner.show_context_menu(
                    window,
                    cx,
                    point(px(10.), px(10.)),
                    Menu::new("dynamic-menu"),
                );
                window.refresh();
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |_, window, cx| {
                let (_, _, rows) = Menu::a11y_nodes(window, cx).unwrap();
                let row = rows
                    .iter()
                    .find(|(_, node)| node.label() == Some("Dynamic"))
                    .unwrap();
                assert_eq!(row.1.is_disabled(), !available);
            })
            .unwrap();
    }
}
