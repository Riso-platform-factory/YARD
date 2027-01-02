#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{AppContext, IntoElement, Styled, TestAppContext, px};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_log_capture::Trace;
use yard_shell as shell;

yard_log_capture::install_before_main!();

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-shell-required-log-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn collect_lines(trace: &Trace) -> Vec<String> {
    trace_text::collect_lines(
        trace,
        &trace_text::LineOptions {
            targets: &["yard_shell"],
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

// `side` and the required `editor` in a row.
fn setup(app: &mut TestAppContext) -> shell::Extension {
    app.update(|cx| {
        yard_ui::init(cx);
        let host = shell::Extension::new(cx, "tour").unwrap();
        host.register(cx, "tour.editor", &[], |_, _, _, cx| {
            cx.new(|_| Card).into()
        });
        host.register(cx, "tour.card", &[], |_, _, _, cx| cx.new(|_| Card).into());
        host.require(cx, "tour.editor");
        host.place_root(cx, "root", "yard.row");
        host.place(cx, "side", "tour.card", "root", "children");
        host.place(cx, "editor", "tour.editor", "root", "children");
        host
    })
}

#[gpui::test]
fn required_nodes_log_the_require_group_and_each_refusal(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let lines = yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let host = setup(&mut app);
        app.update(|cx| {
            // A `require` that is refused is a bug of the extension: an ERROR
            // inside the component's own group.
            host.require(cx, "bad component");
            host.require(cx, "guest.card");
            host.register(cx, "tour.late", &[], |_, _, _, cx| cx.new(|_| Card).into());
            host.require(cx, "tour.late");
            host.require(cx, "tour.late");
        });
        let window = open_and_draw(&mut app);
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "editor", true)
            })
            .unwrap();
        draw(window, &mut app);

        // A saved `hide` the rule refuses is skipped at the next start.
        let layout_path = temp.path().join("layout.json");
        fs::write(
            &layout_path,
            r#"{"version": 1, "operations": [
                {"op": "hide", "node": "editor"},
                {"op": "hide", "node": "side"}
            ]}"#,
        )
        .unwrap();
        let mut restored = cx.new_app();
        restored.update(|cx| shell::set_layout_file(cx, layout_path.clone()));
        setup(&mut restored);
        let _window = open_and_draw(&mut restored);
        collect_lines(trace)
    });
    // A component declared required says so inside its own group.
    for component in ["tour.editor", "tour.late"] {
        let group = format!("component-require component={component}:");
        assert!(
            lines
                .iter()
                .any(|line| line.starts_with(&group) && line.contains("DEBUG message=required")),
            "{component}'s group logs `required`: {lines:#?}"
        );
    }
    // Each refused `require` is an ERROR inside the component's group.
    for component in ["bad component", "guest.card", "tour.late"] {
        assert!(
            lines.iter().any(|line| line
                .starts_with(&format!("component-require component={component}:"))
                && line.contains("ERROR")),
            "{component}'s group logs the refusal: {lines:#?}"
        );
    }
    // The second `require` of tour.late gives no second `required`.
    assert_eq!(
        lines
            .iter()
            .filter(
                |line| line.starts_with("component-require component=tour.late:")
                    && line.contains("DEBUG message=required")
            )
            .count(),
        1,
        "{lines:#?}"
    );
    // The refused hide logs its INFO inside layout-op{op=hide}.
    assert!(
        lines.iter().any(|line| line
            .starts_with("layout-op extension=tour node=editor op=hide: INFO")
            && line.contains("editor cannot be hidden: it is required")),
        "the refused hide: {lines:#?}"
    );
    // The saved hide of the required node is skipped, with the same reason.
    assert!(
        lines.iter().any(
            |line| line.starts_with("layout-restore file=layout.json: INFO")
                && line.contains("skipped")
                && line.contains("node=editor")
                && line.contains("op=hide")
                && line.contains("reason=editor cannot be hidden: it is required")
        ),
        "the skipped restore: {lines:#?}"
    );
}
