#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{AppContext, IntoElement, ParentElement, Styled, TestAppContext, px};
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
            "yard-shell-slot-count-log-{}-{}-{nanos:x}",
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

struct Frame {
    slots: shell::Slots,
}

impl gpui::Render for Frame {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().size_full().flex().flex_col().children(
            self.slots
                .views("content")
                .into_iter()
                .map(|view| gpui::div().flex_1().min_h_0().child(view)),
        )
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

// `frame`, a tour.frame whose `content` slot is declared for one and holds
// `first`, beside `loose` in a row.
fn setup(app: &mut TestAppContext) -> shell::Extension {
    app.update(|cx| {
        yard_ui::init(cx);
        let host = shell::Extension::new(cx, "tour").unwrap();
        host.register(cx, "tour.card", &[], |_, _, _, cx| cx.new(|_| Card).into());
        host.register(cx, "tour.frame", &["content"], move |_, slots, _, cx| {
            cx.new(|_| Frame { slots }).into()
        });
        host.slot_for_one(cx, "tour.frame", "content");
        host.place_root(cx, "root", "yard.row");
        host.place(cx, "frame", "tour.frame", "root", "children");
        host.place(cx, "first", "tour.card", "frame", "content");
        host.place(cx, "loose", "tour.card", "root", "children");
        host
    })
}

#[gpui::test]
fn slot_count_logs_the_declare_group_and_each_refusal(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let lines = yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let host = setup(&mut app);
        app.update(|cx| {
            // A `slot_for_one` that is refused is a bug of the extension: an
            // ERROR inside the declaration's own group.
            host.slot_for_one(cx, "guest.card", "content");
            host.slot_for_one(cx, "tour.frame", "content");
            host.register(cx, "tour.panel", &["content"], |_, slots, _, cx| {
                cx.new(|_| Frame { slots }).into()
            });
            host.slot_for_one(cx, "tour.panel", "content");
            host.slot_for_one(cx, "tour.panel", "content");
            // A second node placed at startup is refused inside node-place.
            host.place(cx, "extra", "tour.card", "frame", "content");
        });
        let window = open_and_draw(&mut app);
        // An `add` into the full slot is refused inside layout-op{op=add}.
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.add(window, cx, "second", "tour.card", "frame", "content");
            })
            .unwrap();

        // A saved `move` the rule refuses is skipped at the next start.
        let layout_path = temp.path().join("layout.json");
        fs::write(
            &layout_path,
            r#"{"version": 1, "operations": [
                {"op": "move", "node": "loose", "parent": "frame", "slot": "content", "index": 0},
                {"op": "hide", "node": "loose"}
            ]}"#,
        )
        .unwrap();
        let mut restored = cx.new_app();
        restored.update(|cx| shell::set_layout_file(cx, layout_path.clone()));
        setup(&mut restored);
        let _window = open_and_draw(&mut restored);
        collect_lines(trace)
    });
    // A slot declared for one says so inside its own group, whether the
    // declaration comes before or after the component is registered.
    for component in ["tour.frame", "tour.panel"] {
        let group = format!("slot-declare component={component} slot=content:");
        assert!(
            lines
                .iter()
                .any(|line| line.starts_with(&group)
                    && line.contains("DEBUG message=slot for one")),
            "{component}'s group logs `slot for one`: {lines:#?}"
        );
    }
    // Each refused declaration is an ERROR inside the slot's own group.
    for component in ["guest.card", "tour.frame", "tour.panel"] {
        assert!(
            lines.iter().any(|line| line
                .starts_with(&format!("slot-declare component={component} slot=content:"))
                && line.contains("ERROR")),
            "{component}'s group logs the refusal: {lines:#?}"
        );
    }
    // The second `slot_for_one` of tour.panel's content gives no second
    // `slot for one`. tour.frame's declaration is not counted: the second
    // application's setup declares it again.
    assert_eq!(
        lines
            .iter()
            .filter(
                |line| line.starts_with("slot-declare component=tour.panel slot=content:")
                    && line.contains("DEBUG message=slot for one")
            )
            .count(),
        1,
        "{lines:#?}"
    );
    // The refused place logs its INFO inside node-place{node, …}.
    assert!(
        lines.iter().any(|line| line.starts_with(
            "node-place component=tour.card node=extra parent=frame slot=content: INFO"
        ) && line
            .contains("frame.content holds one node, and already holds first")),
        "the refused place: {lines:#?}"
    );
    // The refused add logs its INFO inside layout-op{op=add}.
    assert!(
        lines.iter().any(|line| line
            .starts_with("layout-op extension=tour node=second op=add: INFO")
            && line.contains("frame.content holds one node, and already holds first")),
        "the refused add: {lines:#?}"
    );
    // The saved move into the full slot is skipped, with the same reason.
    assert!(
        lines.iter().any(
            |line| line.starts_with("layout-restore file=layout.json: INFO")
                && line.contains("skipped")
                && line.contains("node=loose")
                && line.contains("op=move")
                && line.contains("reason=frame.content holds one node, and already holds first")
        ),
        "the skipped restore: {lines:#?}"
    );
}
