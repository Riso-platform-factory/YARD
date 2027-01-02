#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{AppContext, IntoElement, Styled, TestAppContext, px};
use yard_layout::{NodeId, Position};
use yard_log_capture::Trace;
use yard_shell as shell;

yard_log_capture::install_before_main!();

fn collect_lines(trace: &Trace) -> Vec<String> {
    trace_text::collect_lines(
        trace,
        &trace_text::LineOptions {
            targets: &["yard_shell", "yard_layout"],
            min_level: tracing::Level::DEBUG,
            group: trace_text::GroupFormat::NAME_TRIM_PATHS,
            fields: trace_text::FieldFormat::TRIM_PATHS,
            message_quotes: trace_text::Quotes::Keep,
            records: Some(trace_text::RecordFilter {
                targets: &["yard_shell"],
                min_level: log::Level::Debug,
                levels: trace_text::RecordLevels::Standard,
                message_quotes: trace_text::Quotes::Keep,
            }),
        },
    )
}

struct Card;

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().size_full()
    }
}

fn id(value: &str) -> NodeId {
    NodeId::parse(value).unwrap()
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

// A line in `group` that logs the resolved `index` for `verb` (`placed` or
// `moved`), whether the index is a field or inside the message.
fn resolved(lines: &[String], group: &str, verb: &str, index: usize) -> bool {
    lines.iter().any(|line| {
        line.starts_with(group)
            && line.contains(verb)
            && (line.contains(&format!("index={index}"))
                || line.contains(&format!("{verb} {index}")))
    })
}

#[gpui::test]
fn placement_order_logs_the_resolved_index_and_each_refusal(cx: &mut TestAppContext) {
    let lines = yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let host = app.update(|cx| {
            yard_ui::init(cx);
            let host = shell::Extension::new(cx, "tour").unwrap();
            host.register(cx, "tour.card", &[], |_, _, _, cx| cx.new(|_| Card).into());
            host.place_root(cx, "root", "yard.row");
            for name in ["a", "b", "c"] {
                host.place(cx, name, "tour.card", "root", "children");
            }
            // A named position at startup: `d` before `b`, resolved to index 1.
            host.place_at(
                cx,
                "d",
                "tour.card",
                "root",
                "children",
                Position::Before(id("b")),
            );
            // A placement naming a node that is not in the slot is refused
            // inside node-place.
            host.place_at(
                cx,
                "lost",
                "tour.card",
                "root",
                "children",
                Position::After(id("ghost")),
            );
            host
        });
        let window = open_and_draw(&mut app);
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                // The slot is now [a, d, b, c]: `a` moves right after `b`,
                // resolved to index 2.
                host.move_to(
                    window,
                    cx,
                    "a",
                    "root",
                    "children",
                    Position::After(id("b")),
                );
                // A move beside a node that is not in the slot, and beside
                // itself, are refused inside layout-op.
                host.move_to(
                    window,
                    cx,
                    "d",
                    "root",
                    "children",
                    Position::Before(id("ghost")),
                );
                host.move_to(
                    window,
                    cx,
                    "d",
                    "root",
                    "children",
                    Position::After(id("d")),
                );
            })
            .unwrap();
        collect_lines(trace)
    });
    // The model logs the resolved index at debug inside the change's group.
    assert!(
        resolved(
            &lines,
            "node-place component=tour.card node=d parent=root slot=children: DEBUG",
            "placed",
            1,
        ),
        "the resolved index of the place: {lines:#?}"
    );
    assert!(
        resolved(
            &lines,
            "layout-op extension=tour node=a op=move: DEBUG",
            "moved",
            2,
        ),
        "the resolved index of the move: {lines:#?}"
    );
    // A position whose node is not in the slot, or a node beside itself, is
    // an INFO in the same group.
    assert!(
        lines.iter().any(|line| line.starts_with(
            "node-place component=tour.card node=lost parent=root slot=children: INFO"
        ) && line.contains("ghost is not in root.children")),
        "the refused place: {lines:#?}"
    );
    assert!(
        lines.iter().any(
            |line| line.starts_with("layout-op extension=tour node=d op=move: INFO")
                && line.contains("ghost is not in root.children")
        ),
        "the refused move: {lines:#?}"
    );
    assert!(
        lines.iter().any(
            |line| line.starts_with("layout-op extension=tour node=d op=move: INFO")
                && line.contains("d cannot be placed beside itself")
        ),
        "the move beside itself: {lines:#?}"
    );
    // Refusals are expected: no ERROR.
    assert!(
        !lines.iter().any(|line| line.contains(": ERROR")),
        "{lines:#?}"
    );
}
