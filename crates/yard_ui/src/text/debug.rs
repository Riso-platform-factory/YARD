use gpui::{
    GlobalElementId, SharedString, Window, WindowId,
    accesskit::{Live, Node, Role},
};
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

/// Accessibility properties captured from a drawn Headline or StatusLine.
#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct DebugTextA11yNode {
    /// The real render's global id, from which GPUI derives its AccessKit node id.
    pub id: GlobalElementId,
    pub role: Role,
    pub text: SharedString,
    pub live: Option<Live>,
}

thread_local! {
    static RECORDS: RefCell<Vec<(WindowId, Weak<DebugTextA11yNode>)>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn record(id: GlobalElementId, text: SharedString, node: &Node, window: &mut Window) {
    let record = Rc::new(DebugTextA11yNode {
        id,
        role: node.role(),
        text,
        live: node.live(),
    });
    // GPUI retains this state for the drawn frame, including cached paint, and
    // drops it when absent from the next frame. A separate key per occurrence
    // preserves duplicate real ids so tests can detect collisions.
    let key = ("text-a11y-debug", Rc::as_ptr(&record) as usize).into();
    window.with_global_id(key, |id, window| {
        window.with_element_state(id, |_: Option<Rc<DebugTextA11yNode>>, _| {
            ((), record.clone())
        });
    });
    RECORDS.with_borrow_mut(|records| {
        records.retain(|(_, record)| record.strong_count() > 0);
        records.push((window.window_handle().window_id(), Rc::downgrade(&record)));
    });
}

/// Returns every text accessibility node from this window's last drawn frame.
/// This records render properties even when accessibility is inactive.
// TODO(a11y-test-activation): Retire this snapshot once tests call
// VisualTestContext::simulate_accessibility_activation and check the last
// frame's text nodes via Window::last_a11y_tree_update (gpui/src/window/a11y.rs).
// https://github.com/Riso-platform-factory/YARD/issues/49
#[doc(hidden)]
pub fn debug_text_a11y_nodes(window: &Window) -> Vec<DebugTextA11yNode> {
    let window_id = window.window_handle().window_id();
    RECORDS.with_borrow_mut(|records| {
        records.retain(|(_, record)| record.strong_count() > 0);
        records
            .iter()
            .filter(|(id, _)| *id == window_id)
            .filter_map(|(_, record)| record.upgrade().map(|record| (*record).clone()))
            .collect()
    })
}
