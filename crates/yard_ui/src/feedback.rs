//! Inline progress indicators and persistent feedback.

mod messages;
mod progress;

#[cfg(any(debug_assertions, feature = "test-support"))]
mod debug;
#[cfg(any(debug_assertions, feature = "test-support"))]
pub use debug::{debug_a11y_snapshot, debug_visible_text};

pub(crate) use messages::copy_message_button;
pub use messages::{Badge, Callout, EmptyState, Severity};
pub use progress::{Progress, ProgressBar, Spinner};

use gpui::{
    Div, ElementId, InteractiveElement, SharedString, Stateful, StatefulInteractiveElement,
    accesskit::{Live, Node, Role},
    div,
};

#[derive(Clone)]
struct Semantics {
    role: Role,
    label: SharedString,
    description: Option<SharedString>,
    live: Option<Live>,
    range: Option<(f64, f64)>,
}

impl Semantics {
    fn new(role: Role, label: SharedString) -> Self {
        Self {
            role,
            label,
            description: None,
            live: None,
            range: None,
        }
    }

    fn write(&self, node: &mut Node) {
        // A live group's child already announces the title.
        if self.role != Role::Group || self.live.is_none() {
            node.set_label(self.label.as_ref());
        }
        if self.role == Role::Label {
            // Native static text also exposes its text as the value.
            node.set_value(self.label.as_ref());
        }
        if let Some(description) = &self.description {
            node.set_description(description.as_ref());
        }
        if let Some((value, max)) = self.range {
            node.set_numeric_value(value);
            node.set_min_numeric_value(0.);
            node.set_max_numeric_value(max);
        }
    }

    fn announcement(&self) -> Option<Node> {
        let live = self.live?;
        let mut node = Node::new(match live {
            Live::Assertive => Role::Alert,
            _ => Role::Status,
        });
        let text = match &self.description {
            Some(body) => format!("{}. {body}", self.label),
            None => self.label.to_string(),
        };
        node.set_label(text.as_str());
        // The macOS adapter announces the live node's string value.
        node.set_value(text);
        node.set_live(live);
        node.set_live_atomic();
        Some(node)
    }

    fn attach(self, element: Stateful<Div>) -> Stateful<Div> {
        element
            .role(self.role)
            .a11y_synthetic_children(move |builder| {
                self.write(builder.parent_node());
                if let Some(node) = self.announcement() {
                    builder.push_child(builder.synthetic_node_id("feedback-announcement"), node);
                }
            })
    }
}

fn part(id: &ElementId, name: &'static str) -> Div {
    div().debug_selector(|| format!("{id}/{name}"))
}
