#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{AppContext, IntoElement, Styled, TestAppContext};
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_log_capture::{Trace, TraceGroup};
use yard_shell::{Bar, Item, Side};

yard_log_capture::install_before_main!();

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-shell-status-bar-log-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const LINE_OPTIONS: trace_text::LineOptions = trace_text::LineOptions {
    targets: &[],
    min_level: tracing::Level::TRACE,
    group: trace_text::GroupFormat::NAME_STRIP_ALL_PATHS,
    fields: trace_text::FieldFormat::STRIP_ALL_PATHS,
    message_quotes: trace_text::Quotes::StripAll,
    records: Some(trace_text::RecordFilter {
        targets: &["yard"],
        min_level: log::Level::Trace,
        levels: trace_text::RecordLevels::AssertError,
        message_quotes: trace_text::Quotes::StripAll,
    }),
};

fn collect_lines(trace: &Trace) -> Vec<String> {
    trace_text::collect_lines(trace, &LINE_OPTIONS)
}

fn collect_stacks(trace: &Trace) -> Vec<Vec<String>> {
    let groups = trace.groups();
    let by_id: BTreeMap<u64, &TraceGroup> = groups.iter().map(|group| (group.id, group)).collect();
    groups
        .iter()
        .map(|group| {
            let mut stack = vec![trace_text::group_label(
                group,
                trace_text::GroupFormat::NAME_STRIP_ALL_PATHS,
            )];
            let mut parent = group.parent;
            while let Some(id) = parent {
                let Some(ancestor) = by_id.get(&id) else {
                    break;
                };
                stack.push(trace_text::group_label(
                    ancestor,
                    trace_text::GroupFormat::NAME_STRIP_ALL_PATHS,
                ));
                parent = ancestor.parent;
            }
            stack.reverse();
            stack
        })
        .collect()
}

struct Card;
impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().size_full()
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

/// The lines captured while `run` executes.
fn lines_of(trace: &Trace, run: impl FnOnce()) -> Vec<String> {
    let before = collect_lines(trace).len();
    run();
    collect_lines(trace)[before..].to_vec()
}

/// A trace line about the status bar's draw: the bar's own line, or any other
/// crate's line about the bar. The title bar's draw line also has `left` and
/// `right`; its `center` and `title` fields mark it.
fn is_bar_draw(line: &str) -> bool {
    if !line.contains(": TRACE") {
        return false;
    }
    line.contains("status bar")
        || (line.contains(" left=")
            && line.contains(" right=")
            && !line.contains(" center=")
            && !line.contains(" title="))
}

/// The `(left, right)` shown counts of the one trace line a draw may log about
/// the status bar, counted by its content whatever its target, over every
/// crate's lines.
fn drawn_bar(lines: &[String]) -> (usize, usize) {
    let about: Vec<&String> = lines
        .iter()
        .filter(|line| is_bar_draw(line.as_str()))
        .collect();
    assert_eq!(
        about.len(),
        1,
        "a draw must log exactly one trace line about the status bar, in {lines:#?}"
    );
    let line = about[0];
    assert!(
        line.contains(" left=") && line.contains(" right="),
        "the bar's draw line holds the shown counts: {line}"
    );
    let value = |field: &str| {
        line.split(format!(" {field}=").as_str())
            .nth(1)
            .and_then(|rest| rest.split_whitespace().next())
            .unwrap()
    };
    (
        value("left").parse().unwrap(),
        value("right").parse().unwrap(),
    )
}

/// No trace line about the status bar while it is not drawn.
fn assert_no_bar_draw(lines: &[String], when: &str) {
    let about: Vec<&String> = lines
        .iter()
        .filter(|line| is_bar_draw(line.as_str()))
        .collect();
    assert!(
        about.is_empty(),
        "{when}: the status bar is not drawn but logged {about:?} in {lines:#?}"
    );
}

#[gpui::test]
fn the_status_bar_logs_its_frame_refusals_and_draws(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let layout_path = temp.0.join("layout.json");
    fs::write(
        &layout_path,
        r#"{
  "version": 1,
  "operations": [
    {"op": "move", "node": "a", "parent": "window", "slot": "status_bar", "index": 0},
    {"op": "add", "node": "planted", "component": "tour.card", "extension": "tour", "parent": "window", "slot": "status_bar"},
    {"op": "hide", "node": "status_bar"},
    {"op": "remove", "node": "status_bar"}
  ]
}"#,
    )
    .unwrap();
    let (lines, stacks, yard_ui_lines) = yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        app.update(yard_ui::init);
        let ext = app.update(|cx| {
            yard_shell::set_layout_file(cx, layout_path);
            let ext = yard_shell::Extension::new(cx, "tour").unwrap();
            ext.register(cx, "tour.card", &[], |_, _, _, cx| cx.new(|_| Card).into());
            ext.place_root(cx, "root", "yard.row");
            ext.place(cx, "a", "tour.card", "root", "children");
            ext.register_item(
                cx,
                Item::new("in_left")
                    .at(Bar::Status(Side::Left))
                    .text("Item"),
            );
            ext.register_item(
                cx,
                Item::new("in_right")
                    .at(Bar::Status(Side::Right))
                    .text("Item"),
            );
            ext.place(cx, "p_status_slot", "tour.card", "window", "status_bar");
            ext.place(cx, "p_frame_comp", "yard.status_bar", "root", "children");
            ext
        });
        let window = {
            let __yard_open = app
                .update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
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
        app.simulate_window_resize(window.into(), gpui::size(gpui::px(800.), gpui::px(600.)));
        let drawn = lines_of(trace, || draw(window, &mut app));
        assert_eq!(drawn_bar(&drawn), (1, 1), "one item shown in each slot");
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                for node in ["window", "title_bar", "body", "status_bar"] {
                    ext.remove(window, cx, node);
                    ext.move_node(window, cx, node, "root", "children", 0);
                    ext.set_hidden(window, cx, node, true);
                    ext.set_hidden(window, cx, node, false);
                    ext.set_zoomed(window, cx, node);
                }
                ext.set_zoomed(window, cx, "root");
                ext.move_node(window, cx, "a", "body", "children", 0);
                ext.move_node(window, cx, "a", "window", "title_bar", 0);
                ext.move_node(window, cx, "a", "window", "body", 0);
                ext.move_node(window, cx, "a", "window", "status_bar", 0);
            })
            .unwrap();
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                ext.add(window, cx, "add_body", "tour.card", "body", "children");
                ext.add(
                    window,
                    cx,
                    "add_status",
                    "tour.card",
                    "window",
                    "status_bar",
                );
                ext.add(
                    window,
                    cx,
                    "add_frame",
                    "yard.status_bar",
                    "root",
                    "children",
                );
            })
            .unwrap();
        let drawn = lines_of(trace, || draw(window, &mut app));
        assert_eq!(drawn_bar(&drawn), (1, 1));
        app.update(|cx| ext.set_item_hidden(cx, "in_left", true));
        let drawn = lines_of(trace, || draw(window, &mut app));
        assert_eq!(drawn_bar(&drawn), (0, 1), "a hidden item leaves the count");
        app.update(|cx| ext.set_item_hidden(cx, "in_right", true));
        let drawn = lines_of(trace, || draw(window, &mut app));
        assert_no_bar_draw(&drawn, "no item of either slot is shown");
        app.update(|cx| ext.set_item_hidden(cx, "in_left", false));
        let drawn = lines_of(trace, || draw(window, &mut app));
        assert_eq!(drawn_bar(&drawn), (1, 0), "a shown item is counted again");
        let yard_ui_lines = trace_text::collect_lines(
            trace,
            &trace_text::LineOptions {
                targets: &["yard_ui"],
                records: None,
                ..LINE_OPTIONS
            },
        );
        (collect_lines(trace), collect_stacks(trace), yard_ui_lines)
    });
    // The frame's four nodes are placed inside `window-frame`, as any placement.
    for expected in [
        "root-place component=yard.window node=window",
        "node-place component=yard.title_bar node=title_bar parent=window slot=title_bar",
        "node-place component=yard.body node=body parent=window slot=body",
        "node-place component=yard.status_bar node=status_bar parent=window slot=status_bar",
    ] {
        assert!(
            stacks.iter().any(|stack| {
                stack.windows(2).any(|pair| {
                    pair[0].split_whitespace().next() == Some("window-frame")
                        && pair[1].as_str() == expected
                })
            }),
            "missing {expected:?} inside window-frame in {stacks:#?}"
        );
    }
    for line in [
        "root-place component=yard.window node=window: DEBUG message=root placed component=yard.window extension=yard node=window",
        "node-place component=yard.title_bar node=title_bar parent=window slot=title_bar: DEBUG message=node placed component=yard.title_bar extension=yard node=title_bar parent=window slot=title_bar",
        "node-place component=yard.body node=body parent=window slot=body: DEBUG message=node placed component=yard.body extension=yard node=body parent=window slot=body",
        "node-place component=yard.status_bar node=status_bar parent=window slot=status_bar: DEBUG message=node placed component=yard.status_bar extension=yard node=status_bar parent=window slot=status_bar",
    ] {
        assert!(
            lines.iter().any(|actual| actual.as_str() == line),
            "missing {line:?} in {lines:#?}"
        );
    }
    assert!(
        lines
            .iter()
            .any(|line| line.as_str() == "none: DEBUG message=layout file set path=layout.json"),
        "missing the layout-file line in {lines:#?}"
    );
    // Startup placements into the frame's new slot, and of its component, are
    // refused inside their `node-place` group.
    for (node, component, parent, slot) in [
        ("p_status_slot", "tour.card", "window", "status_bar"),
        ("p_frame_comp", "yard.status_bar", "root", "children"),
    ] {
        let prefix = format!(
            "node-place component={component} node={node} parent={parent} slot={slot}: INFO"
        );
        assert!(
            lines.iter().any(|line| {
                line.starts_with(&prefix)
                    && line.contains("the window's frame belongs to the shell")
            }),
            "missing {prefix:?} frame refusal in {lines:#?}"
        );
    }
    // Every refused change of a frame node is an INFO with the frame's reason.
    for node in ["window", "title_bar", "body", "status_bar"] {
        for op in ["remove", "move", "hide", "show"] {
            let prefix = format!("layout-op extension=tour node={node} op={op}: INFO");
            assert!(
                lines.iter().any(|line| {
                    line.starts_with(&prefix)
                        && line.contains("the window's frame belongs to the shell")
                }),
                "missing {prefix:?} frame refusal in {lines:#?}"
            );
        }
        let prefix = format!("zoom extension=tour node={node}: INFO");
        assert!(
            lines.iter().any(|line| {
                line.starts_with(&prefix)
                    && line.contains("the window's frame belongs to the shell")
            }),
            "missing {prefix:?} frame refusal in {lines:#?}"
        );
    }
    assert!(
        lines.iter().any(|line| {
            line.starts_with("zoom extension=tour node=root: INFO")
                && line.contains("the root already fills the body")
        }),
        "missing the zoomed-root refusal in {lines:#?}"
    );
    // Each move into a frame slot logs the frame's reason inside its layout-op.
    assert_eq!(
        lines
            .iter()
            .filter(|line| {
                line.starts_with("layout-op extension=tour node=a op=move: INFO")
                    && line.contains("the window's frame belongs to the shell")
            })
            .count(),
        4,
        "each move into a frame slot logs the frame's reason in {lines:#?}"
    );
    // Adds into the frame's slots, and of a frame component, are refused.
    for node in ["add_body", "add_status", "add_frame"] {
        let prefix = format!("layout-op extension=tour node={node} op=add: INFO");
        assert!(
            lines.iter().any(|line| {
                line.starts_with(&prefix)
                    && line.contains("the window's frame belongs to the shell")
            }),
            "missing {prefix:?} frame refusal in {lines:#?}"
        );
    }
    // Frame changes from the saved layout are skipped inside `layout-restore`.
    for (op, node) in [
        ("move", "a"),
        ("add", "planted"),
        ("hide", "status_bar"),
        ("remove", "status_bar"),
    ] {
        let expected = format!(
            "layout-restore file=layout.json: INFO message=skipped node={node} op={op} reason=the window's frame belongs to the shell"
        );
        assert!(
            lines.iter().any(|line| line.as_str() == expected),
            "missing {expected} in {lines:#?}"
        );
    }
    assert!(
        lines.iter().any(|line| {
            line.as_str()
                == "layout-restore file=layout.json: DEBUG message=restored applied=0 kept=0 skipped=4"
        }),
        "missing the restore summary in {lines:#?}"
    );
    // yard_ui's `StatusBar` logs nothing of its own: no yard_ui line may
    // mention the bar, so the draw line above counted the shell's line alone.
    for line in &yard_ui_lines {
        assert!(
            !(is_bar_draw(line) || line.contains("status bar") || line.contains("status_bar")),
            "a yard_ui line mentions the status bar: {line}"
        );
    }
    assert_eq!(
        lines.iter().filter(|line| line.contains(": ERROR")).count(),
        0,
        "nothing at ERROR in {lines:#?}"
    );
}
