use gpui::{
    AnyWindowHandle, App, AppContext, Empty, TestAppContext, Window, WindowHandle, px, size,
};
use std::cell::Cell;
use std::rc::Rc;
use yard_log_capture::Trace;
use yard_shell::{self as shell, Extension, Shell, SideBar};

yard_log_capture::install_before_main!();

struct Note;

fn logged_no_window(trace: &Trace, start: usize) -> bool {
    trace.lines()[start..].iter().any(|line| {
        line.level == tracing::Level::INFO
            && (line.message.contains("no window")
                || line
                    .fields
                    .values()
                    .any(|value| value.contains("no window")))
    })
}

fn check_no_window_queries(
    window: AnyWindowHandle,
    cx: &mut TestAppContext,
    trace: &Trace,
    label: &str,
) {
    let mut check = |name: &str, call: &mut dyn FnMut(&Window, &App)| {
        let start = trace.lines().len();
        window.update(cx, |_, window, cx| call(window, cx)).unwrap();
        assert!(
            logged_no_window(trace, start),
            "{label}: {name} did not log `no window` at INFO"
        );
    };
    check("inspect", &mut |window, cx| {
        assert!(shell::inspect(window, cx).is_empty());
    });
    check("is_empty", &mut |window, cx| {
        assert!(!shell::is_empty(window, cx, "a"));
    });
    check("is_hidden", &mut |window, cx| {
        assert!(!shell::is_hidden(window, cx, "a"));
    });
    check("user_layer_len", &mut |window, cx| {
        assert_eq!(shell::user_layer_len(window, cx), 0);
    });
    check("zoomed", &mut |window, cx| {
        assert!(shell::zoomed(window, cx).is_none());
    });
    check("selected_tab", &mut |window, cx| {
        assert!(shell::selected_tab(window, cx, "tabs").is_none());
    });
    check("node_bounds", &mut |window, cx| {
        assert!(shell::node_bounds(window, cx, "a").is_none());
    });
    check("focus_handle", &mut |window, cx| {
        assert!(shell::focus_handle(window, cx, "a").is_none());
    });
    check("node_focus_handle", &mut |window, cx| {
        assert!(shell::node_focus_handle(window, cx, "a").is_none());
    });
    check("item", &mut |window, cx| {
        assert!(shell::item(window, cx, "entry@ada").is_none());
    });
    check("context", &mut |window, cx| {
        assert!(shell::context::<Note>(window, cx, "a").is_none());
    });
    check("open_pages", &mut |window, cx| {
        assert!(shell::open_pages(window, cx).is_empty());
    });
    check("side_bar_state", &mut |window, cx| {
        assert!(shell::side_bar_state(window, cx, SideBar::Left).is_none());
    });
}

fn open_plain(cx: &mut TestAppContext) -> AnyWindowHandle {
    let task = cx.update(|cx| cx.open_window(Default::default(), |_, cx| cx.new(|_| Empty)));
    let slot = Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    slot.borrow_mut().take().unwrap().unwrap().into()
}

fn open_shell(cx: &mut TestAppContext) -> WindowHandle<Shell> {
    let task = cx.update(|cx| cx.open_window(Default::default(), shell::new_shell));
    let slot = Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let window = slot.borrow_mut().take().unwrap().unwrap();
    cx.simulate_window_resize(window.into(), size(px(900.), px(600.)));
    window
}

#[gpui::test]
fn queries_on_a_window_without_a_shell_log_no_window_and_return_empty(cx: &mut TestAppContext) {
    yard_log_capture::capture_trace(|trace| {
        let mut app = cx.new_app();
        let ext = app.update(|cx| {
            yard_ui::init(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            ext.register(cx, "tour.panel", &["children"], |_, _, _, cx| {
                cx.new(|_| Empty).into()
            });
            ext.place_root(cx, "root", "tour.panel");
            ext.place(cx, "a", "tour.panel", "root", "children");
            ext
        });

        let plain_before = open_plain(&mut app);
        check_no_window_queries(plain_before, &mut app, trace, "before any shell window");

        let shell_window = open_shell(&mut app);
        shell_window
            .update(&mut app, |_, window, _| window.remove_window())
            .unwrap();
        app.run_until_parked();

        check_no_window_queries(plain_before, &mut app, trace, "after shell window closed");
        let _ = ext;
    });
}

#[gpui::test]
fn closing_an_observed_window_logs_no_errors_and_never_calls_its_observer_again(
    cx: &mut TestAppContext,
) {
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let ext = app.update(|cx| {
            yard_ui::init(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            ext.register(cx, "tour.panel", &["children"], |_, _, _, cx| {
                cx.new(|_| Empty).into()
            });
            ext.place_root(cx, "root", "tour.panel");
            ext.place(cx, "a", "tour.panel", "root", "children");
            ext
        });

        let first = open_shell(&mut app);
        let second = open_shell(&mut app);
        let calls = Rc::new(Cell::new(0usize));
        let count = calls.clone();
        let _sub = AnyWindowHandle::from(first)
            .update(&mut app, |_, window, cx| {
                shell::observe_layout(window, cx, move |_, _| {
                    count.set(count.get() + 1);
                })
            })
            .unwrap();

        AnyWindowHandle::from(first)
            .update(&mut app, |_, window, cx| {
                ext.add(window, cx, "queued", "tour.panel", "root", "children");
                window.remove_window();
            })
            .unwrap();
        app.run_until_parked();
        assert_eq!(calls.get(), 0);

        AnyWindowHandle::from(second)
            .update(&mut app, |_, window, cx| {
                ext.add(window, cx, "other", "tour.panel", "root", "children");
            })
            .unwrap();
        app.run_until_parked();
        assert_eq!(calls.get(), 0);

        let errors: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| {
                record.target.starts_with("yard_shell") && record.level == log::Level::Error
            })
            .map(|record| record.message)
            .chain(
                trace
                    .lines()
                    .into_iter()
                    .filter(|line| {
                        line.target.starts_with("yard_shell") && line.level == tracing::Level::ERROR
                    })
                    .map(|line| line.message),
            )
            .collect();
        assert!(errors.is_empty(), "unexpected ERROR logs: {errors:?}");
    });
}
