use gpui::TestAppContext;
use std::{cell::Cell, rc::Rc};
use yard_shell::{self as shell, NewWindow};

yard_log_capture::install_before_main!();

#[gpui::test]
fn duplicate_app_handler_logs_an_error_and_keeps_one_listener(cx: &mut TestAppContext) {
    let opened = Rc::new(Cell::new(0));
    let replacement_hits = Rc::new(Cell::new(0));
    let errors: Vec<String> = yard_log_capture::capture_logs(|trace| {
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
        trace
            .records()
            .into_iter()
            .filter(|r| r.level == log::Level::Error && r.target.starts_with("yard_shell"))
            .map(|r| r.message)
            .collect()
    });

    assert_eq!(
        errors.as_slice(),
        ["yard::NewWindow already has an application handler"]
    );
    assert_eq!(opened.get(), 1);
    assert_eq!(replacement_hits.get(), 0);
}
