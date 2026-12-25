use gpui::TestAppContext;
use std::{cell::Cell, rc::Rc, sync::Mutex};
use yard_shell::{self as shell, NewWindow};

static ERRORS: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&Diagnostics).is_ok() {
        log::set_max_level(log::LevelFilter::Error);
    }
}

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() == log::Level::Error && metadata.target().starts_with("yard_shell")
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            ERRORS.lock().unwrap().push(record.args().to_string());
        }
    }

    fn flush(&self) {}
}

#[gpui::test]
fn duplicate_app_handler_logs_an_error_and_keeps_one_listener(cx: &mut TestAppContext) {
    let opened = Rc::new(Cell::new(0));
    let replacement_hits = Rc::new(Cell::new(0));
    cx.update(|cx| {
        shell::init(cx);
        let opened = opened.clone();
        shell::set_window_opener(cx, move |_| opened.set(opened.get() + 1));
        let replacement_hits = replacement_hits.clone();
        shell::set_app_action_handler(cx, move |_: &NewWindow, _| {
            replacement_hits.set(replacement_hits.get() + 1);
        });
        // GPUI would run the first handler twice if another listener were installed.
        cx.dispatch_action(&NewWindow);
    });
    cx.run_until_parked();

    assert_eq!(
        ERRORS.lock().unwrap().as_slice(),
        ["yard::NewWindow already has an application handler"]
    );
    assert_eq!(opened.get(), 1);
    assert_eq!(replacement_hits.get(), 0);
}
