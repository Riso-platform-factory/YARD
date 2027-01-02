use std::cell::Cell;

thread_local! {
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
