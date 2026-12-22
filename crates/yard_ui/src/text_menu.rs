use super::menu::{attach_context_menu, focused_text_menu};
use crate::text_input::context_menu::{BuildMenu, EditorMenu, PreparedMenu, Provider};
use crate::{Menu, NumberFieldBuilder, TextArea, TextField, TextInput};
use gpui::{App, Div, Stateful, Task, Window};
use std::{ops::Range, rc::Rc};

type ExtendMenu = dyn Fn(Menu, &mut Window, &mut App) -> Menu;
struct Extension(Box<ExtendMenu>);
pub(crate) type MenuSection = Box<dyn FnOnce(Menu, &mut App) -> (Menu, Task<Menu>)>;
pub(crate) type SuggestionFits<E> = fn(&E, &Range<usize>, &str) -> bool;

/// Registers the default editor context menus for a dev app.
pub fn register_text_menu_provider(cx: &mut App) {
    cx.set_global(Provider {
        attach: attach_text_menu,
        focused: focused_text_menu,
    });
}

impl TextInput {
    pub fn context_menu(self, enabled: bool) -> Self {
        self.menu.0.borrow_mut().enabled = enabled;
        self
    }

    pub fn extend_context_menu(
        self,
        build: impl Fn(Menu, &mut Window, &mut App) -> Menu + 'static,
    ) -> Self {
        self.menu
            .0
            .borrow_mut()
            .extensions
            .push(Rc::new(Extension(Box::new(build))));
        self
    }
}

impl TextArea {
    pub fn context_menu(self, enabled: bool) -> Self {
        self.menu.0.borrow_mut().enabled = enabled;
        self
    }

    pub fn extend_context_menu(
        self,
        build: impl Fn(Menu, &mut Window, &mut App) -> Menu + 'static,
    ) -> Self {
        self.menu
            .0
            .borrow_mut()
            .extensions
            .push(Rc::new(Extension(Box::new(build))));
        self
    }
}

impl TextField {
    pub fn context_menu(self, enabled: bool) -> Self {
        self.menu.0.borrow_mut().enabled = enabled;
        self
    }

    pub fn extend_context_menu(
        self,
        build: impl Fn(Menu, &mut Window, &mut App) -> Menu + 'static,
    ) -> Self {
        self.menu
            .0
            .borrow_mut()
            .extensions
            .push(Rc::new(Extension(Box::new(build))));
        self
    }
}

impl NumberFieldBuilder<'_> {
    pub fn context_menu(self, enabled: bool) -> Self {
        self.0.menu.0.borrow_mut().enabled = enabled;
        self
    }

    pub fn extend_context_menu(
        self,
        build: impl Fn(Menu, &mut Window, &mut App) -> Menu + 'static,
    ) -> Self {
        self.0
            .menu
            .0
            .borrow_mut()
            .extensions
            .push(Rc::new(Extension(Box::new(build))));
        self
    }
}

fn attach_text_menu(element: Stateful<Div>, full_target: bool, build: BuildMenu) -> Stateful<Div> {
    attach_context_menu(element, full_target, move |position, window, cx| {
        let EditorMenu {
            prepared:
                PreparedMenu {
                    focus,
                    enabled,
                    anchor,
                    spelling,
                },
            actions,
            extensions,
        } = build(position, window, cx)?;
        let keys = ["undo", "redo", "cut", "copy", "paste", "select_all"];
        let mut menu = Menu::new("text-context-menu");
        if let Some(spelling) = spelling {
            let (section, rows) = spelling(menu, cx);
            menu = section.update_first_row(rows);
        }
        for ((key, action), enabled) in keys.into_iter().zip(actions).zip(enabled) {
            let label = yard_i18n::t(cx, &format!("yard_ui.{key}"));
            menu = menu.action_disabled(label, action, Some(focus.clone()), !enabled);
        }
        for extension in extensions {
            if let Some(extend) = extension.downcast_ref::<Extension>() {
                menu = (extend.0)(menu, window, cx);
            }
        }
        menu.text_origin = Some(focus);
        Some((menu, anchor))
    })
}
