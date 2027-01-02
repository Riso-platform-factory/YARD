#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{AppContext, InteractiveElement, IntoElement, Styled, TestAppContext, px};
use std::collections::BTreeMap;
use yard_log_capture::{Trace, TraceGroup};
use yard_shell as shell;

yard_log_capture::install_before_main!();

fn collect_lines(trace: &Trace) -> Vec<String> {
    trace_text::collect_lines(
        trace,
        &trace_text::LineOptions {
            targets: &["yard_shell", "yard_layout"],
            min_level: tracing::Level::DEBUG,
            group: trace_text::GroupFormat::NAME,
            fields: trace_text::FieldFormat::KEEP,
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

fn collect_stacks(trace: &Trace) -> Vec<Vec<String>> {
    let groups = trace.groups();
    let by_id: BTreeMap<u64, &TraceGroup> = groups.iter().map(|group| (group.id, group)).collect();
    groups
        .iter()
        .filter(|group| group.target.starts_with("yard_shell"))
        .map(|group| {
            let mut stack = vec![trace_text::group_label(
                group,
                trace_text::GroupFormat::NAME,
            )];
            let mut parent = group.parent;
            while let Some(id) = parent {
                let Some(ancestor) = by_id.get(&id) else {
                    break;
                };
                stack.push(trace_text::group_label(
                    ancestor,
                    trace_text::GroupFormat::NAME,
                ));
                parent = ancestor.parent;
            }
            stack.reverse();
            stack
        })
        .collect()
}

// The `name=value` field of a span label or a captured line. A captured line
// puts `:` after the group label, so a trailing colon is dropped first.
fn field<'a>(label: &'a str, name: &str) -> Option<&'a str> {
    let key = format!("{name}=");
    label.split(' ').find_map(|part| {
        part.strip_suffix(':')
            .unwrap_or(part)
            .strip_prefix(key.as_str())
    })
}

fn field_is(label: &str, name: &str, value: &str) -> bool {
    field(label, name).is_some_and(|found| found.trim_matches('"') == value)
}

// The id a window's groups name it by, in the encodings a `WindowId` takes:
// the raw or quoted number, or the debug form of the ID.
fn id_variants(id: u64) -> [String; 4] {
    let window = gpui::WindowId::from(id);
    [
        id.to_string(),
        format!("\"{id}\""),
        format!("{window:?}"),
        format!("\"{window:?}\""),
    ]
}

fn window_field_is(label: &str, name: &str, id: u64) -> bool {
    field(label, name).is_some_and(|found| {
        id_variants(id)
            .iter()
            .any(|variant| variant.as_str() == found)
    })
}

// True when `line` holds `node` as a `node` field, quoted or not.
fn node_field(line: &str, node: &str) -> bool {
    line.contains(&format!("node=\"{node}\""))
        || line.contains(&format!("node={node} "))
        || line.ends_with(&format!("node={node}"))
}

// A card fills the zone its container gives it and is found as `CARD-<node>`.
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

// Draw without forcing a refresh: operations must schedule it themselves.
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

// An operation that needs the window runs inside it.
fn window_update(
    window: gpui::WindowHandle<shell::Shell>,
    app: &mut TestAppContext,
    f: impl FnOnce(&mut gpui::Window, &mut gpui::App),
) {
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| f(window, cx))
        .unwrap();
}

// A GPUI window without a shell.
fn open_plain(app: &mut TestAppContext) -> gpui::WindowHandle<gpui::Empty> {
    let __yard_open =
        app.update(|cx| cx.open_window(Default::default(), |_, cx| cx.new(|_| gpui::Empty)));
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
}

fn activate(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext) {
    window
        .update(app, |_, window, _| window.activate_window())
        .unwrap();
    app.run_until_parked();
}

fn window_id(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext) -> u64 {
    window
        .update(app, |_, window, _| {
            window.window_handle().window_id().as_u64()
        })
        .unwrap()
}

// A `shell-create` group names `id` as its `window`, with the root it placed.
fn shell_create_names(trace: &Trace, id: u64) -> bool {
    collect_stacks(trace).iter().flatten().any(|label| {
        label.starts_with("shell-create")
            && field_is(label, "root", "root")
            && window_field_is(label, "window", id)
    })
}

// A span whose label starts with `group` was created as the operation's own
// group inside `window{id}` for `id`, in a stack opened since `mark`:
// `window{id}` wraps the whole call — it is the stack's first group and its
// only `window` group — so the operation's own groups inside it are
// unchanged.
fn inside_window(trace: &Trace, mark: usize, group: &str, id: u64) -> bool {
    collect_stacks(trace)[mark..].iter().any(|stack| {
        let [window, operation] = stack.as_slice() else {
            return false;
        };
        window.starts_with("window ")
            && window_field_is(window, "id", id)
            && operation.starts_with(group)
    })
}

// A `window-close` group names `id` as its `window`, in a stack since `mark`.
fn window_close_names(trace: &Trace, mark: usize, id: u64) -> bool {
    collect_stacks(trace)[mark..]
        .iter()
        .flatten()
        .any(|label| label.starts_with("window-close") && window_field_is(label, "window", id))
}

// The logging contract: each window's `shell-create` names its window; an
// operation's `layout-op` and a reset's `layout-reset` run inside `window{id}`
// with the window's own ID; a window's close opens `window-close{window}`
// with `view dropped` for each of its views; and a call with no window to act
// on logs `no window` at INFO in the call's group.
#[gpui::test]
fn every_windows_layout_work_runs_inside_its_own_window_group(cx: &mut TestAppContext) {
    let lines = yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let host = app.update(|cx| {
            yard_ui::init(cx);
            let host = shell::Extension::new(cx, "tour").unwrap();
            host.register(cx, "tour.card", &[], |node, _, _, cx| {
                cx.new(|_| Card {
                    node: node.to_string(),
                })
                .into()
            });
            host.place_root(cx, "root", "yard.row");
            host.place(cx, "a", "tour.card", "root", "children");
            host.place(cx, "b", "tour.card", "root", "children");
            host
        });
        let first = open_and_draw(&mut app);
        let second = open_and_draw(&mut app);
        let first_id = window_id(first, &mut app);
        let second_id = window_id(second, &mut app);
        for id in [first_id, second_id] {
            assert!(
                shell_create_names(trace, id),
                "no shell-create group names window {id}"
            );
        }

        // A call given the active window runs its `layout-op` inside
        // `window{id}` with that window's ID.
        activate(first, &mut app);
        let mark = collect_stacks(trace).len();
        gpui::AnyWindowHandle::from(first)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "a", true)
            })
            .unwrap();
        assert!(
            inside_window(trace, mark, "layout-op", first_id),
            "the hide's layout-op is not inside the first window's group"
        );

        // A call given a window acts on that window, even while the other
        // is active.
        activate(second, &mut app);
        let mark = collect_stacks(trace).len();
        window_update(first, &mut app, |window, cx| {
            host.add(window, cx, "added", "tour.card", "root", "children")
        });
        assert!(
            inside_window(trace, mark, "layout-op", first_id),
            "the add's layout-op followed the active window, not the given one"
        );

        // A call given the second window while it is active.
        let mark = collect_stacks(trace).len();
        gpui::AnyWindowHandle::from(second)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "a", true)
            })
            .unwrap();
        assert!(
            inside_window(trace, mark, "layout-op", second_id),
            "the hide's layout-op is not inside the second window's group"
        );

        // A reset's group is inside the window it was given too, even while
        // the other is active.
        activate(first, &mut app);
        let mark = collect_stacks(trace).len();
        window_update(second, &mut app, |window, cx| host.reset_layout(window, cx));
        assert!(
            inside_window(trace, mark, "layout-reset", second_id),
            "the reset's group is not inside the second window's group"
        );

        // Closing a window opens `window-close{window}` and logs `view
        // dropped` for each of its views inside it.
        let stacks = collect_stacks(trace).len();
        let lines_mark = collect_lines(trace).len();
        second
            .update(&mut app, |_, window, _| window.remove_window())
            .unwrap();
        app.run_until_parked();
        assert!(
            window_close_names(trace, stacks, second_id),
            "no window-close group names the second window"
        );
        let dropped = collect_lines(trace)[lines_mark..].to_vec();
        for node in ["a", "b"] {
            assert!(
                dropped.iter().any(|line| {
                    line.starts_with("window-close")
                        && window_field_is(line, "window", second_id)
                        && line.contains("view dropped")
                        && node_field(line, node)
                }),
                "the second window's close did not log `view dropped` for {node}: {dropped:#?}"
            );
        }

        // The first window's close drops its own views — `added` is its own.
        let lines_mark = collect_lines(trace).len();
        first
            .update(&mut app, |_, window, _| window.remove_window())
            .unwrap();
        app.run_until_parked();
        let dropped = collect_lines(trace)[lines_mark..].to_vec();
        assert!(
            dropped.iter().any(|line| {
                line.starts_with("window-close")
                    && window_field_is(line, "window", first_id)
                    && line.contains("view dropped")
                    && node_field(line, "added")
            }),
            "the first window's close did not log `view dropped` for `added`: {dropped:#?}"
        );

        // A call given a window without a shell is refused with `no window` in
        // the call's group.
        let plain = open_plain(&mut app);
        let mark = collect_lines(trace).len();
        gpui::AnyWindowHandle::from(plain)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "a", false)
            })
            .unwrap();
        let lines = collect_lines(trace)[mark..].to_vec();
        assert!(
            lines.iter().any(|line| {
                line.starts_with("layout-op")
                    && line.contains(": INFO")
                    && line.contains("no window")
            }),
            "a call with no window did not log `no window` at INFO: {lines:#?}"
        );
        let nested_windows: Vec<_> = collect_stacks(trace)
            .into_iter()
            .filter(|stack| stack.iter().filter(|l| l.starts_with("window ")).count() > 1)
            .collect();
        assert!(
            nested_windows.is_empty(),
            "a window group opened inside another window group: {nested_windows:#?}"
        );
        collect_lines(trace)
    });
    assert!(
        !lines.iter().any(|line| line.contains(": ERROR")),
        "unexpected ERRORs: {lines:#?}"
    );
}
