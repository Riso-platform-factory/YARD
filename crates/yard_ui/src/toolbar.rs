mod navigation;
mod roving;

pub(crate) use navigation::{ToolbarMember, toolbar_control};
pub(crate) use roving::{Activate, RovingGroup, RovingKind, WithoutRoving, roving_member};

use gpui::{
    AnyElement, App, Div, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce,
    Role, SharedString, Stateful, StatefulInteractiveElement, Window,
};
use navigation::ToolbarElement;

/// A horizontal group whose enabled controls keep their own Tab stops.
///
/// Left and Right move between enabled buttons, switches, and dropdown
/// triggers, including those rendered by cached child views.
#[derive(IntoElement)]
pub struct Toolbar {
    id: ElementId,
    label: Option<SharedString>,
    children: Vec<AnyElement>,
}

impl Toolbar {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            label: None,
            children: Vec::new(),
        }
    }

    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub(crate) fn navigation(bar: Stateful<Div>) -> impl IntoElement {
        // TODO(keyboard-navigation): make a toolbar one tab stop. Unblocked when GPUI lets an element set the tab stops of cached descendants.
        // https://github.com/Riso-platform-factory/YARD/issues/66
        ToolbarElement::new(bar.role(Role::Toolbar))
    }
}

impl ParentElement for Toolbar {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Toolbar {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let bar = crate::h_flex().id(self.id).children(self.children);
        let bar = match self.label {
            Some(label) => bar.aria_label(label),
            None => bar,
        };
        Self::navigation(bar)
    }
}
