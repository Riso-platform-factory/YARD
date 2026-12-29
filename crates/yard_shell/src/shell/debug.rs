use gpui::{SharedString, Window, WindowId};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

type Record = (WindowId, Weak<Option<SharedString>>);

thread_local! {
    static RECORDS: RefCell<Vec<Record>> = const { RefCell::new(Vec::new()) };
    static DROP_TARGET_SEARCHES: Cell<usize> = const { Cell::new(0) };
}

pub(super) fn record_drop_target_search() {
    DROP_TARGET_SEARCHES.set(DROP_TARGET_SEARCHES.get() + 1);
}

/// Number of tab drop-target searches on this thread.
#[doc(hidden)]
pub fn debug_drop_target_searches() -> usize {
    DROP_TARGET_SEARCHES.get()
}

pub(super) fn record(label: Option<SharedString>, window: &mut Window) {
    let record = Rc::new(label);
    // Frame-owned state survives cached painting and expires when the landmark
    // disappears, without retaining a closed window or its title.
    let key = ("main-landmark-debug", Rc::as_ptr(&record) as usize).into();
    window.with_global_id(key, |id, window| {
        window.with_element_state(id, |_: Option<Rc<Option<SharedString>>>, _| {
            ((), record.clone())
        });
    });
    RECORDS.with_borrow_mut(|records| {
        records.retain(|(_, record)| record.strong_count() > 0);
        records.push((window.window_handle().window_id(), Rc::downgrade(&record)));
    });
}

/// Returns the real main landmark label from this window's last drawn frame.
/// Returns `None` for an unnamed or absent landmark. Available only with debug
/// assertions or the `test-support` feature; this does not inspect native AccessKit.
// TODO(a11y-test-activation): Retire this snapshot once tests call
// VisualTestContext::simulate_accessibility_activation and read the last
// frame's Main label via Window::last_a11y_tree_update (gpui/src/window/a11y.rs).
// https://github.com/Riso-platform-factory/YARD/issues/49
#[doc(hidden)]
pub fn debug_main_landmark_label(window: &Window) -> Option<SharedString> {
    let window_id = window.window_handle().window_id();
    RECORDS.with_borrow_mut(|records| {
        records.retain(|(_, record)| record.strong_count() > 0);
        records
            .iter()
            .rev()
            .filter(|(id, _)| *id == window_id)
            .find_map(|(_, record)| record.upgrade())
            .and_then(|record| (*record).clone())
    })
}
