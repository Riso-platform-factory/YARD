use gpui::{App, Div, Role, SharedString, Stateful, StatefulInteractiveElement};

pub(super) struct RowAccessibility {
    index: usize,
    label: SharedString,
    description: Option<SharedString>,
}

impl RowAccessibility {
    pub fn new(
        index: usize,
        count: usize,
        label: Option<SharedString>,
        active: bool,
        cx: &App,
    ) -> Self {
        let position = (active || label.is_none()).then(|| {
            yard_i18n::t_with(
                cx,
                "yard_ui.list_item_position",
                &[
                    ("position", &(index + 1).to_string()),
                    ("total", &count.to_string()),
                ],
            )
        });
        Self {
            index,
            label: label.unwrap_or_else(|| position.clone().unwrap()),
            description: if active { position } else { None },
        }
    }

    pub fn attach(self, row: Stateful<Div>, control_focused: bool) -> Stateful<Div> {
        let row = row
            .role(Role::ListItem)
            .aria_label(self.label)
            .aria_position_in_set(self.index + 1);
        if let Some(description) = self.description {
            let row = row.aria_description(description);
            if control_focused {
                row
            } else {
                row.aria_active_descendant()
            }
        } else {
            row
        }
    }
}
