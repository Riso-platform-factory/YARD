#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{AppContext, TestAppContext, px};
use std::{cell::Cell, rc::Rc};
use yard_log_capture::{TraceGroup, TraceLine};
use yard_shell as shell;

yard_log_capture::install_before_main!();

fn group_label(group: &TraceGroup) -> String {
    trace_text::group_label(group, trace_text::GroupFormat::NAME)
}

fn format_line(groups: &[TraceGroup], line: &TraceLine) -> String {
    let group = line
        .group
        .and_then(|id| groups.iter().find(|g| g.id == id))
        .map(group_label)
        .unwrap_or_else(|| "none".to_string());
    let mut s = format!("{group}: {} message={}", line.level, line.message);
    for (k, v) in &line.fields {
        use std::fmt::Write;
        write!(s, " {k}={v}").unwrap();
    }
    s
}

fn lines_since(trace: &yard_log_capture::Trace, mark: usize) -> Vec<String> {
    let groups = trace.groups();
    trace.lines()[mark..]
        .iter()
        .filter(|l| {
            (l.target.starts_with("yard_shell") || l.target.starts_with("yard_layout"))
                && l.level != tracing::Level::TRACE
        })
        .map(|l| format_line(&groups, l))
        .collect()
}

fn draw(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            let _ = window.draw(cx);
        })
        .unwrap();
}

fn open_and_draw(app: &mut TestAppContext) -> gpui::WindowHandle<shell::Shell> {
    let window = {
        let __yard_open =
            app.update(|cx| cx.open_window(gpui::WindowOptions::default(), shell::new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        app.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        app.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    app.simulate_window_resize(window.into(), gpui::size(px(900.), px(600.)));
    window.update(app, |_, window, _| window.refresh()).unwrap();
    draw(window, app);
    window
}

// Calling the layout observers after a change logs `layout observers {count}`
// at `debug`, inside the change's own group.
#[gpui::test]
fn calling_the_observers_logs_their_count_inside_the_changes_group(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let host = app.update(|cx| {
            yard_ui::init(cx);
            let host = shell::Extension::new(cx, "tour").unwrap();
            host.register(cx, "tour.card", &[], |_, _, _, cx| {
                cx.new(|_| gpui::Empty).into()
            });
            host.place_root(cx, "root", "yard.row");
            host.place(cx, "a", "tour.card", "root", "children");
            host.place(cx, "b", "tour.card", "root", "children");
            host
        });
        let window = open_and_draw(&mut app);
        let calls = Rc::new(Cell::new(0usize));
        let _one = window
            .update(&mut app, |_, window, cx| {
                let calls = calls.clone();
                shell::observe_layout(window, cx, move |_, _| calls.set(calls.get() + 1))
            })
            .unwrap();

        // One observer: the hide operation's own group holds `count=1`.
        let before = trace.lines().len();
        let before_calls = calls.get();
        window
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "a", true)
            })
            .unwrap();
        let expected =
            "layout-op extension=tour node=a op=hide: DEBUG message=layout observers count=1";
        let lines = lines_since(trace, before);
        assert!(
            lines.iter().any(|line| line == expected),
            "missing {expected} in {lines:#?}"
        );
        assert_eq!(calls.get(), before_calls + 1);

        // A second registered observer joins the count.
        let _two = window
            .update(&mut app, |_, window, cx| {
                shell::observe_layout(window, cx, |_, _| {})
            })
            .unwrap();
        let before = trace.lines().len();
        let before_calls = calls.get();
        window
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "a", false)
            })
            .unwrap();
        let expected =
            "layout-op extension=tour node=a op=show: DEBUG message=layout observers count=2";
        let lines = lines_since(trace, before);
        assert!(
            lines.iter().any(|line| line == expected),
            "missing {expected} in {lines:#?}"
        );
        assert_eq!(calls.get(), before_calls + 1);
        for g in trace
            .groups()
            .into_iter()
            .filter(|g| g.target.starts_with("yard_shell") && g.name == "layout-op")
        {
            assert!(g.entered, "`layout-op` must be entered: {g:#?}");
        }
        assert!(
            trace
                .records()
                .into_iter()
                .filter(|r| r.target.starts_with("yard_shell"))
                .all(|r| r.level == log::Level::Error)
        );
    });
}
