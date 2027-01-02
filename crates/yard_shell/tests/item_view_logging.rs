use gpui::{
    AnyWindowHandle, AppContext, Context, IntoElement, Render, Styled, TestAppContext, Window,
    WindowOptions, div, px, size,
};
use std::{cell::RefCell, rc::Rc};
use tracing::Level;
use yard_shell::{Bar, Bars, Extension, Item, Side};
use yard_test::{TraceGroup, capture_logs};

yard_test::install_before_main!();

struct Card;

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

struct Mini;

impl Render for Mini {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(px(20.)).h(px(12.))
    }
}

fn open_and_draw(cx: &mut TestAppContext) -> AnyWindowHandle {
    let task = cx.update(|cx| cx.open_window(WindowOptions::default(), yard_shell::new_shell));
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let window: AnyWindowHandle = slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap()
        .into();
    cx.simulate_window_resize(window, size(px(800.), px(600.)));
    draw(window, cx);
    window
}

fn draw(window: AnyWindowHandle, cx: &mut TestAppContext) {
    cx.run_until_parked();
    window
        .update(cx, |_, window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn field<'a>(group: &'a TraceGroup, name: &str) -> &'a str {
    group
        .fields
        .get(name)
        .unwrap_or_else(|| panic!("missing field {name} in {group:?}"))
}

#[gpui::test]
fn item_view_logs_registration_per_window_creation_and_refusal(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        cx.update(|cx| {
            yard_ui::init(cx);
            yard_shell::bind_default_keys(cx);
            yard_shell::configure_bars(cx, Bars::default());
            let ext = Extension::new(cx, "probe").unwrap();
            ext.register(cx, "probe.card", &[], |_, _, _, cx| cx.new(|_| Card).into());
            ext.place_root(cx, "root", "probe.card");
            ext.register_item(
                cx,
                Item::new("status-view")
                    .at(Bar::Status(Side::Left))
                    .text("Status")
                    .view(|_, cx| cx.new(|_| Mini).into()),
            );
            ext.register_item(
                cx,
                Item::new("refused-view")
                    .at(Bar::Status(Side::Left))
                    .view(|_, cx| cx.new(|_| Mini).into()),
            );
        });

        let first = open_and_draw(cx);
        let second = open_and_draw(cx);
        draw(first, cx);
        draw(second, cx);

        let groups = trace.groups();
        let registrations: Vec<_> = groups
            .iter()
            .filter(|g| g.name == "item-register" && field(g, "extension") == "probe")
            .collect();
        assert_eq!(registrations.len(), 2, "{registrations:#?}");

        let valid = registrations
            .iter()
            .find(|g| field(g, "id") == "status-view")
            .expect("status-view item-register group");
        assert_eq!(field(valid, "view"), "true");
        assert!(
            trace
                .lines_in(valid)
                .iter()
                .all(|l| l.level != Level::ERROR)
        );

        let refused = registrations
            .iter()
            .find(|g| field(g, "id") == "refused-view")
            .expect("refused-view item-register group");
        assert_eq!(field(refused, "view"), "true");
        let refusal_lines: Vec<_> = trace
            .lines_in(refused)
            .into_iter()
            .filter(|l| l.level == Level::ERROR)
            .collect();
        assert_eq!(refusal_lines.len(), 1, "{refusal_lines:#?}");
        let reason = refusal_lines[0]
            .fields
            .get("reason")
            .expect("refusal reason field")
            .trim_matches('"');
        assert!(
            reason.starts_with("a ") || reason.starts_with("an "),
            "reason follows existing refusal style: {reason:?}"
        );
        assert!(
            !reason.ends_with('.'),
            "reason has no trailing period: {reason:?}"
        );
        assert!(
            reason.contains("text") && reason.contains("tooltip"),
            "reason names text and tooltip: {reason:?}"
        );

        let created: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|line| line.message == "item view created")
            .collect();
        assert_eq!(
            created.len(),
            2,
            "item view created logged once per window: {created:#?}"
        );
        for line in &created {
            assert_eq!(line.level, Level::DEBUG, "{line:?}");
            assert_eq!(
                line.fields.get("id").map(|v| v.trim_matches('"')),
                Some("status-view"),
                "{line:?}"
            );
        }

        let all_trace_errors: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|l| l.level == Level::ERROR)
            .collect();
        assert_eq!(all_trace_errors.len(), 1, "{all_trace_errors:#?}");

        let all_trace_warnings: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|l| l.level == Level::WARN)
            .collect();
        assert!(
            all_trace_warnings.is_empty(),
            "unexpected trace WARN: {all_trace_warnings:#?}"
        );

        let all_diag_errors: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|r| r.level == log::Level::Error)
            .collect();
        assert_eq!(all_diag_errors.len(), 1, "{all_diag_errors:#?}");
        assert!(
            all_diag_errors[0].message.contains("refused-view")
                && all_diag_errors[0].message.contains(reason),
            "{:?}",
            all_diag_errors[0]
        );

        let all_diag_warnings: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|r| r.level == log::Level::Warn)
            .collect();
        assert!(
            all_diag_warnings.is_empty(),
            "unexpected diagnostic WARN: {all_diag_warnings:#?}"
        );
    });
}
