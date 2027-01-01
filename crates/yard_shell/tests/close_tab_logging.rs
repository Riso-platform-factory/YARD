use gpui::{AppContext, IntoElement, Styled, TestAppContext, px};
use yard_log_capture::{TraceGroup, TraceLine};
use yard_shell as shell;

yard_log_capture::install_before_main!();

fn group_label(group: &TraceGroup) -> String {
    let mut s = group.name.clone();
    for (k, v) in &group.fields {
        use std::fmt::Write;
        write!(s, " {k}={v}").unwrap();
    }
    s
}

fn line_label(groups: &[TraceGroup], line: &TraceLine) -> String {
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
    s.replace('"', "")
}

struct Card;

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().size_full()
    }
}

fn draw(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            window.refresh();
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
    draw(window, app);
    window
}

// The lines captured since a mark, with quotes stripped.
fn lines_since(trace: &yard_log_capture::Trace, mark: usize) -> Vec<String> {
    let groups = trace.groups();
    trace.lines()[mark..]
        .iter()
        .filter(|l| {
            (l.target.starts_with("yard_shell") || l.target.starts_with("yard_layout"))
                && l.level != tracing::Level::TRACE
        })
        .map(|l| line_label(&groups, l))
        .collect()
}

#[gpui::test]
fn closing_a_tab_logs_tab_close_then_the_remove_op_and_each_dropped_view(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        app.update(|cx| {
            yard_ui::init(cx);
            let host = shell::Extension::new(cx, "tour").unwrap();
            host.register(cx, "tour.card", &[], |_, _, _, cx| cx.new(|_| Card).into());
            host.register(cx, "tour.required", &[], |_, _, _, cx| {
                cx.new(|_| Card).into()
            });
            host.require(cx, "tour.required");
            host.place_root(cx, "tabs", "yard.tabs");
            host.place(cx, "alpha", "tour.card", "tabs", "children");
            host.place(cx, "beta", "tour.card", "tabs", "children");
            // `pair` holds two cards, so closing it drops three views.
            host.place(cx, "pair", "yard.row", "tabs", "children");
            host.place(cx, "sub-one", "tour.card", "pair", "children");
            host.place(cx, "sub-two", "tour.card", "pair", "children");
            host.place(cx, "pinned", "tour.required", "tabs", "children");
        });
        let window = open_and_draw(&mut app);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);

        // Resting the pointer on a tab draws its close button: nothing beyond
        // the tab's own trace lines is logged.
        let before = trace.lines().len();
        let beta_tab = visual
            .debug_bounds("TAB-beta")
            .expect("beta's tab draws")
            .center();
        visual.simulate_mouse_move(beta_tab, None, gpui::Modifiers::default());
        draw(window, &mut app);
        let lines = lines_since(trace, before);
        assert!(
            lines.is_empty(),
            "drawing the button adds nothing: {lines:#?}"
        );

        // A middle click on the required node's tab does nothing, not even a
        // `tab close` or a refused remove.
        let before = trace.lines().len();
        let pinned_tab = visual
            .debug_bounds("TAB-pinned")
            .expect("the required tab draws")
            .center();
        visual.simulate_mouse_down(
            pinned_tab,
            gpui::MouseButton::Middle,
            gpui::Modifiers::default(),
        );
        visual.simulate_mouse_up(
            pinned_tab,
            gpui::MouseButton::Middle,
            gpui::Modifiers::default(),
        );
        draw(window, &mut app);
        let lines = lines_since(trace, before);
        assert!(
            !lines
                .iter()
                .any(|line| line.contains("tab close") || line.starts_with("layout-op")),
            "a middle click on a required node's tab does nothing: {lines:#?}"
        );

        // A middle click closes beta: `tab close`, then the remove's group.
        let before = trace.lines().len();
        visual.simulate_mouse_down(
            beta_tab,
            gpui::MouseButton::Middle,
            gpui::Modifiers::default(),
        );
        visual.simulate_mouse_up(
            beta_tab,
            gpui::MouseButton::Middle,
            gpui::Modifiers::default(),
        );
        let lines = lines_since(trace, before);
        let close = lines.iter().position(|line| {
            line.contains("DEBUG")
                && line.contains("message=tab close")
                && line.contains("node=beta")
        });
        let remove = lines
            .iter()
            .position(|line| line.starts_with("layout-op extension=yard node=beta op=remove:"));
        let Some(close) = close else {
            panic!("the `tab close` debug is missing: {lines:#?}");
        };
        let Some(remove) = remove else {
            panic!("the remove's group is missing: {lines:#?}");
        };
        assert!(
            close < remove,
            "`tab close` comes before the remove: {lines:#?}"
        );
        for expected in [
            "layout-op extension=yard node=beta op=remove: DEBUG message=node removed node=beta removed=1",
            "layout-op extension=yard node=beta op=remove: DEBUG message=view dropped node=beta",
        ] {
            assert!(
                lines.iter().any(|line| line.as_str() == expected),
                "missing {expected:?} in {lines:#?}"
            );
        }

        // Closing `pair` drops every view under it.
        let before = trace.lines().len();
        let pair_tab = visual
            .debug_bounds("TAB-pair")
            .expect("pair's tab draws")
            .center();
        visual.simulate_mouse_down(
            pair_tab,
            gpui::MouseButton::Middle,
            gpui::Modifiers::default(),
        );
        visual.simulate_mouse_up(
            pair_tab,
            gpui::MouseButton::Middle,
            gpui::Modifiers::default(),
        );
        let lines = lines_since(trace, before);
        let close = lines.iter().position(|line| {
            line.contains("DEBUG")
                && line.contains("message=tab close")
                && line.contains("node=pair")
        });
        let remove = lines
            .iter()
            .position(|line| line.starts_with("layout-op extension=yard node=pair op=remove:"));
        let Some(close) = close else {
            panic!("the `tab close` debug is missing: {lines:#?}");
        };
        let Some(remove) = remove else {
            panic!("the remove's group is missing: {lines:#?}");
        };
        assert!(
            close < remove,
            "`tab close` comes before the remove: {lines:#?}"
        );
        for expected in [
            "layout-op extension=yard node=pair op=remove: DEBUG message=node removed node=pair removed=3",
            "layout-op extension=yard node=pair op=remove: DEBUG message=view dropped node=pair",
            "layout-op extension=yard node=pair op=remove: DEBUG message=view dropped node=sub-one",
            "layout-op extension=yard node=pair op=remove: DEBUG message=view dropped node=sub-two",
        ] {
            assert!(
                lines.iter().any(|line| line.as_str() == expected),
                "missing {expected:?} in {lines:#?}"
            );
        }

        for g in trace
            .groups()
            .into_iter()
            .filter(|g| g.target.starts_with("yard_shell") && g.name == "layout-op")
        {
            assert!(g.entered, "`layout-op` must be entered: {g:#?}");
        }
    });
}
