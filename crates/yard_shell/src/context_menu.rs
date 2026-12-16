use crate::Extension;
use gpui::{App, Global, Pixels, Point, Window};
use std::rc::Rc;

type Contribution = Rc<dyn Fn(yard_ui::Menu, &mut Window, &mut App) -> yard_ui::Menu>;

#[derive(Default)]
struct Contributions(Vec<(String, String, i32, Contribution)>);
impl Global for Contributions {}

impl Extension {
    /// Registers or replaces this owner's contribution. Lower orders run first.
    pub fn contribute_context_menu(
        &self,
        cx: &mut App,
        id: &str,
        order: i32,
        contribute: impl Fn(yard_ui::Menu, &mut Window, &mut App) -> yard_ui::Menu + 'static,
    ) {
        if !self.context_menu_enabled(cx) {
            return;
        }
        self.remove_context_menu_contribution(cx, id);
        cx.default_global::<Contributions>().0.push((
            self.name.clone(),
            id.into(),
            order,
            Rc::new(contribute),
        ));
    }

    /// Removes only the contribution owned by this extension.
    pub fn remove_context_menu_contribution(&self, cx: &mut App, id: &str) {
        cx.default_global::<Contributions>()
            .0
            .retain(|(owner, local, _, _)| owner != &self.name || local != id);
    }

    /// Opens the base menu followed by the currently enabled contributions.
    pub fn show_context_menu(
        &self,
        window: &mut Window,
        cx: &mut App,
        position: Point<Pixels>,
        mut menu: yard_ui::Menu,
    ) {
        let _span = tracing::info_span!("context-menu-open", owner = %self.name).entered();
        let mut contributions = cx.default_global::<Contributions>().0.clone();
        contributions.sort_by_key(|(_, _, order, _)| *order);
        for (owner, _, _, contribute) in contributions {
            if self.context_menu_owner_enabled(cx, &owner) {
                menu = contribute(menu, window, cx);
            }
        }
        menu.open(window, cx, position);
    }
}
