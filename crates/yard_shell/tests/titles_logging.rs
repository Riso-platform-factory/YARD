#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{AppContext, IntoElement, Styled, TestAppContext, px};
use yard_shell as shell;

yard_log_capture::install_before_main!();

struct TitledCard {
    title: gpui::SharedString,
}

impl gpui::Render for TitledCard {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().size_full()
    }
}

impl shell::Titled for TitledCard {
    fn title(&self, _: &gpui::App) -> gpui::SharedString {
        self.title.clone()
    }
}

struct PlainCard;

impl gpui::Render for PlainCard {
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

#[gpui::test]
fn titles_log_their_register_group_each_read_and_one_wrong_view_error(cx: &mut TestAppContext) {
    let lines = yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let _host = app.update(|cx| {
            yard_ui::init(cx);
            let host = shell::Extension::new(cx, "tour").unwrap();
            host.register(cx, "tour.card", &[], move |node, _, _, cx| {
                cx.new(|_| TitledCard {
                    title: format!("{node}-title").into(),
                })
                .into()
            });
            host.register_title::<TitledCard>(cx, "tour.card");
            // The extension bug the contract names: tour.wrong's views are
            // PlainCard, but its title is registered for TitledCard.
            host.register(cx, "tour.wrong", &[], move |_, _, _, cx| {
                cx.new(|_| PlainCard).into()
            });
            host.register_title::<TitledCard>(cx, "tour.wrong");
            host.register(cx, "tour.plain", &[], move |_, _, _, cx| {
                cx.new(|_| PlainCard).into()
            });
            // Refused: another extension's component, and a second time.
            host.register_title::<TitledCard>(cx, "guest.card");
            host.register_title::<TitledCard>(cx, "tour.card");
            host.place_root(cx, "tabs", "yard.tabs");
            host.place(cx, "alpha", "tour.card", "tabs", "children");
            host.place(cx, "mismatch", "tour.wrong", "tabs", "children");
            host.place(cx, "gamma", "tour.plain", "tabs", "children");
            host
        });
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
        for _ in 0..3 {
            draw(window, &mut app);
        }
        trace_text::collect_lines(
            trace,
            &trace_text::LineOptions {
                targets: &["yard_shell"],
                min_level: tracing::Level::TRACE,
                group: trace_text::GroupFormat::NAME_STRIP_ALL,
                fields: trace_text::FieldFormat::STRIP_ALL,
                message_quotes: trace_text::Quotes::StripAll,
                records: Some(trace_text::RecordFilter {
                    targets: &["yard_shell"],
                    min_level: log::Level::Trace,
                    levels: trace_text::RecordLevels::Standard,
                    message_quotes: trace_text::Quotes::StripAll,
                }),
            },
        )
    });
    // A component says it gives titles inside its own group.
    for component in ["tour.card", "tour.wrong"] {
        assert!(
            lines.iter().any(|line| line
                == &format!("title-register component={component}: DEBUG message=gives titles")),
            "{component}'s group logs `gives titles`: {lines:#?}"
        );
    }
    // A refusal logs an ERROR in its group and gives no titles.
    assert!(
        lines.iter().any(
            |line| line.starts_with("title-register component=guest.card:")
                && line.contains("ERROR")
        ),
        "the namespace refusal: {lines:#?}"
    );
    assert!(
        !lines.iter().any(
            |line| line.starts_with("title-register component=guest.card:")
                && line.contains("gives titles")
        ),
        "guest.card gives no titles: {lines:#?}"
    );
    assert!(
        lines.iter().any(
            |line| line.starts_with("title-register component=tour.card:")
                && line.contains("ERROR")
        ),
        "the second-time refusal: {lines:#?}"
    );
    // A tab reads a title at trace, on every frame.
    let title_reads = lines
        .iter()
        .filter(|line| {
            line.contains("TRACE") && line.contains("tab title") && line.contains("alpha")
        })
        .count();
    assert!(
        title_reads >= 3,
        "a `tab title` trace for alpha on each of three frames: {lines:#?}"
    );
    assert!(
        !lines
            .iter()
            .any(|line| line.contains("tab title") && !line.contains("TRACE")),
        "a `tab title` read above trace: {lines:#?}"
    );
    // A view of another type is one diagnostic ERROR though it draws every
    // frame, and the lifecycle trace has it each frame.
    let errors: Vec<&String> = lines
        .iter()
        .filter(|line| line.contains("ERROR") && line.contains("view of node mismatch"))
        .collect();
    assert_eq!(errors.len(), 1, "{lines:#?}");
    assert!(
        errors[0].contains("view of node mismatch is not the type that gives its title"),
        "the diagnostic says the view is not the type: {errors:?}"
    );
    let traces = lines
        .iter()
        .filter(|line| line.contains("TRACE") && line.contains("mismatch"))
        .count();
    assert!(
        traces >= 3,
        "the wrong view is logged at trace each frame: {lines:#?}"
    );
}
