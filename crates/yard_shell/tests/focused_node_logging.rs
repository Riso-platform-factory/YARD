use gpui::{AppContext, InteractiveElement, IntoElement, Styled, TestAppContext};
use yard_log_capture::{TraceGroup, TraceLine};

yard_log_capture::install_before_main!();

fn group_label(group: &TraceGroup) -> String {
    let mut s = format!("{} {}", group.level, group.name);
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

struct Card {
    node: String,
}

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full()
    }
}

fn draw(window: gpui::WindowHandle<yard_shell::Shell>, cx: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}

fn click(visual: &mut gpui::VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} has bounds"));
    visual.simulate_click(bounds.center(), gpui::Modifiers::default());
}

#[gpui::test]
fn focus_changes_and_blurs_log_a_focus_change_group(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let (groups, lines, records) = yard_log_capture::capture_logs(|trace| {
        let ext = cx.update(|cx| {
            let ext = yard_shell::Extension::new(cx, "tour").unwrap();
            ext.register(cx, "tour.card", &[], |node, _, _, cx| {
                cx.new(|_| Card {
                    node: node.to_string(),
                })
                .into()
            });
            ext.place_root(cx, "root", "yard.row");
            for node in ["a", "b", "c"] {
                ext.place(cx, node, "tour.card", "root", "children");
            }
            ext
        });
        let window = {
            let __yard_open = cx
                .update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
            let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let __yard_out = __yard_slot.clone();
            cx.update(|__yard_cx| {
                __yard_cx
                    .spawn(async move |_| {
                        *__yard_out.borrow_mut() = Some(__yard_open.await);
                    })
                    .detach();
            });
            cx.run_until_parked();
            __yard_slot
                .borrow_mut()
                .take()
                .expect("window open task completed")
                .unwrap()
        };
        cx.simulate_window_resize(window.into(), gpui::size(gpui::px(640.), gpui::px(480.)));
        draw(window, cx);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        click(&mut visual, "CARD-b");
        click(&mut visual, "CARD-c");
        // Inside the node that already has the focus: nothing is logged.
        click(&mut visual, "CARD-c");
        cx.update(|cx| ext.set_hidden(cx, "c", true));
        draw(window, cx);
        click(&mut visual, "CARD-b");
        cx.update(|cx| ext.remove(cx, "b"));
        draw(window, cx);
        let groups = trace.groups();
        let lines = trace
            .lines()
            .into_iter()
            .filter(|l| l.target.starts_with("yard_shell") && l.level != tracing::Level::TRACE)
            .map(|l| line_label(&groups, &l))
            .collect::<Vec<_>>();
        let records = trace
            .records()
            .into_iter()
            .filter(|r| r.target.starts_with("yard_shell"))
            .collect::<Vec<_>>();
        (groups, lines, records)
    });
    for g in groups.iter().filter(|g| g.name == "focus-change") {
        assert!(g.entered, "`focus-change` must be entered: {g:#?}");
    }
    let changes: Vec<&str> = lines
        .iter()
        .map(String::as_str)
        .filter(|line| line.contains("focus-change"))
        .collect();
    assert_eq!(
        changes,
        [
            "INFO focus-change node=b: DEBUG message=focused",
            "INFO focus-change node=c: DEBUG message=focused",
            "INFO focus-change node=b: DEBUG message=focused",
            "INFO focus-change node=a: DEBUG message=focused",
        ]
    );
    assert!(
        !lines.iter().any(|line| line.contains(": ERROR")),
        "unexpected error in {lines:#?}"
    );
    assert!(
        records.is_empty(),
        "unexpected diagnostic record in {records:#?}"
    );
}
