use gpui::{AppContext, InteractiveElement, IntoElement, Styled, TestAppContext, px};
use std::{cell::RefCell, collections::BTreeMap, fmt::Write as _, rc::Rc};
use yard_log_capture::{Trace, TraceGroup};
use yard_shell as shell;

yard_log_capture::install_before_main!();

fn format_group(group: &TraceGroup) -> String {
    let mut text = group.name.clone();
    for (key, value) in &group.fields {
        write!(text, " {key}={}", value.trim_matches('"')).unwrap();
    }
    text
}

fn ancestor_stack(by_id: &BTreeMap<u64, &TraceGroup>, id: u64) -> Vec<String> {
    let mut stack = Vec::new();
    let mut cur = Some(id);
    while let Some(gid) = cur {
        let Some(group) = by_id.get(&gid) else {
            break;
        };
        stack.push(format_group(group));
        cur = group.parent;
    }
    stack.reverse();
    stack
}

fn lines_since(trace: &Trace, from: usize) -> Vec<String> {
    let groups: BTreeMap<u64, String> = trace
        .groups()
        .into_iter()
        .map(|g| (g.id, format_group(&g)))
        .collect();
    trace.lines()[from..]
        .iter()
        .filter(|l| {
            (l.target.starts_with("yard_shell") || l.target.starts_with("yard_layout"))
                && l.level != tracing::Level::TRACE
        })
        .map(|l| {
            let group = l
                .group
                .and_then(|id| groups.get(&id))
                .map(String::as_str)
                .unwrap_or("none");
            let mut text = format!("{group}: {}", l.level);
            if !l.message.is_empty() {
                write!(text, " message={}", l.message).unwrap();
            }
            for (key, value) in &l.fields {
                write!(text, " {key}={}", value.trim_matches('"')).unwrap();
            }
            text
        })
        .collect()
}

fn stacks_since(trace: &Trace, from: usize) -> Vec<Vec<String>> {
    let all = trace.groups();
    let by_id: BTreeMap<u64, &TraceGroup> = all.iter().map(|g| (g.id, g)).collect();
    all[from..]
        .iter()
        .filter(|g| g.target.starts_with("yard_shell"))
        .map(|g| ancestor_stack(&by_id, g.id))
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

fn window_id(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext) -> u64 {
    window
        .update(app, |_, window, _| {
            window.window_handle().window_id().as_u64()
        })
        .unwrap()
}

// `yard::NewWindow` dispatched on `window`.
fn dispatch_new_window(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext) {
    app.dispatch_action(window.into(), shell::NewWindow);
}

// `yard::NewWindow` opens a group `window-new`. Without an opener the action
// is refused with one WARN inside it; with an opener, `yard_shell` enters
// `window-new` synchronously around the opener callback. Real async parentage
// across `yard_app`'s opener is verified in `yard_app/tests/open_window_async.rs`.
#[gpui::test]
fn window_new_warns_without_an_opener_and_enters_window_new_for_the_opener(
    cx: &mut TestAppContext,
) {
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        app.update(|cx| {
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
        });
        let first = open_and_draw(&mut app);

        // Without an opener the action is refused with one WARN inside
        // `window-new`, and nothing opens.
        let line_mark = trace.lines().len();
        let record_mark = trace.records().len();
        dispatch_new_window(first, &mut app);
        assert_eq!(
            app.update(|cx| cx.windows().len()),
            1,
            "a window opened without an opener"
        );
        let lines = lines_since(trace, line_mark);
        let groups: BTreeMap<u64, String> = trace
            .groups()
            .into_iter()
            .map(|g| (g.id, format_group(&g)))
            .collect();
        let records = trace.records();
        let diag_warnings: Vec<_> = records[record_mark..]
            .iter()
            .filter(|r| {
                r.target.starts_with("yard_shell")
                    && r.level == log::Level::Warn
                    && r.group
                        .and_then(|id| groups.get(&id))
                        .is_some_and(|label| label.starts_with("window-new"))
            })
            .collect();
        let trace_warnings: Vec<_> = lines
            .iter()
            .filter(|line| line.starts_with("window-new") && line.contains(": WARN"))
            .collect();
        assert_eq!(
            diag_warnings.len() + trace_warnings.len(),
            1,
            "the refusal did not WARN once inside window-new: trace={lines:#?} diagnostics={diag_warnings:#?}"
        );

        // With an opener, `yard_shell` invokes the opener while `window-new`
        // is entered on the current thread. The opener owns propagating that
        // span into any asynchronous window creation work.
        let opened = Rc::new(RefCell::new(Vec::new()));
        let recorded = opened.clone();
        let opener_saw_window_new = Rc::new(std::cell::Cell::new(false));
        let saw_flag = opener_saw_window_new.clone();
        app.update(move |cx| {
            shell::set_window_opener(cx, move |cx| {
                let active_name = tracing::Span::current()
                    .metadata()
                    .map(|metadata| metadata.name());
                saw_flag.set(active_name.is_some_and(|name| name.starts_with("window-new")));
                let recorded = recorded.clone();
                let task = cx.open_window(gpui::WindowOptions::default(), shell::new_shell);
                cx.spawn(async move |_| {
                    let window = task.await.unwrap();
                    recorded.borrow_mut().push(window);
                })
                .detach();
            });
        });
        let mark = trace.groups().len();
        dispatch_new_window(first, &mut app);
        app.run_until_parked();
        assert!(
            opener_saw_window_new.get(),
            "yard_shell must invoke the window opener inside window-new"
        );
        let second = opened.borrow().first().copied().unwrap();
        let second_id = window_id(second, &mut app);
        let stacks = stacks_since(trace, mark);
        assert!(
            stacks.iter().any(|stack| stack.last().is_some_and(|label| {
                label.starts_with("window ") && window_field_is(label, "id", second_id)
            })),
            "new window must emit window{{id}}: {stacks:#?}"
        );
        assert!(
            stacks.iter().any(|stack| stack.last().is_some_and(|label| {
                label.starts_with("shell-create")
                    && field_is(label, "root", "root")
                    && window_field_is(label, "window", second_id)
            })),
            "new window must emit shell-create{{root, window}}: {stacks:#?}"
        );
        trace.assert_no_errors();
    });
}
