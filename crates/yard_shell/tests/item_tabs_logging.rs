use gpui::{AppContext, IntoElement, ParentElement, SharedString, Styled, TestAppContext, px};
use yard_log_capture::{TraceGroup, TraceLine};
use yard_shell as shell;

yard_log_capture::install_before_main!();

fn group_label(group: &TraceGroup) -> String {
    let mut s = group.name.clone();
    for (k, v) in &group.fields {
        use std::fmt::Write;
        let rendered = v.replace('"', "");
        let rendered = match k.as_str() {
            "path" | "file" => rendered.rsplit(['/', '\\']).next().unwrap().to_owned(),
            _ => rendered,
        };
        write!(s, " {k}={rendered}").unwrap();
    }
    s
}

fn stack_labels(groups: &[TraceGroup], group_id: Option<u64>) -> Vec<String> {
    let mut stack = Vec::new();
    let mut cur = group_id;
    while let Some(id) = cur {
        let Some(found) = groups.iter().find(|cand| cand.id == id) else {
            break;
        };
        stack.push(group_label(found));
        cur = found.parent;
    }
    stack.reverse();
    stack
}

fn line_label(groups: &[TraceGroup], line: &TraceLine) -> String {
    let group = line
        .group
        .and_then(|id| groups.iter().find(|g| g.id == id))
        .map(group_label)
        .unwrap_or_else(|| "none".to_string());
    let mut s = if line.message.is_empty() {
        format!("{group}: {}", line.level)
    } else {
        format!("{group}: {} message={}", line.level, line.message)
    };
    for (k, v) in &line.fields {
        use std::fmt::Write;
        let rendered = v.replace('"', "");
        let rendered = match k.as_str() {
            "path" | "file" => rendered.rsplit(['/', '\\']).next().unwrap().to_owned(),
            _ => rendered,
        };
        write!(s, " {k}={rendered}").unwrap();
    }
    s
}

fn combined_since(
    trace: &yard_log_capture::Trace,
    marks: (usize, usize, usize),
) -> (Vec<String>, Vec<Vec<String>>, Vec<Vec<String>>) {
    let (lmark, rmark, gmark) = marks;
    let groups = trace.groups();
    let mut events = Vec::new();
    for l in &trace.lines()[lmark..] {
        if l.target.starts_with("yard_shell") && l.level != tracing::Level::TRACE {
            events.push((
                l.order,
                line_label(&groups, l),
                stack_labels(&groups, l.group),
            ));
        }
    }
    for r in &trace.records()[rmark..] {
        if r.target.starts_with("yard_shell") {
            let stack = stack_labels(&groups, r.group);
            let group = stack.last().map(String::as_str).unwrap_or("none");
            let level = match r.level {
                log::Level::Error => "ERROR",
                log::Level::Warn => "WARN",
                log::Level::Info => "INFO",
                log::Level::Debug => "DEBUG",
                log::Level::Trace => "TRACE",
            };
            events.push((
                r.order,
                format!("{group}: {level} message={}", r.message).replace('"', ""),
                stack,
            ));
        }
    }
    events.sort_by_key(|(order, _, _)| *order);
    let mut lines = Vec::with_capacity(events.len());
    let mut line_stacks = Vec::with_capacity(events.len());
    for (_, line, stack) in events {
        lines.push(line);
        line_stacks.push(stack);
    }
    let span_stacks = groups[gmark..]
        .iter()
        .filter(|g| g.target.starts_with("yard_shell"))
        .map(|g| stack_labels(&groups, Some(g.id)))
        .collect();
    (lines, line_stacks, span_stacks)
}

fn marks(trace: &yard_log_capture::Trace) -> (usize, usize, usize) {
    (
        trace.lines().len(),
        trace.records().len(),
        trace.groups().len(),
    )
}

// The model the item tabs are over: a list of names. `close_item` removes
// the key, except `ada`, which it keeps; `new_item` adds `new-1`, except
// while `still`, when it adds nothing — each a change the contract logs for.
struct Names {
    names: Vec<SharedString>,
    still: bool,
}

impl shell::Items for Names {
    fn items(&self) -> Vec<SharedString> {
        self.names.clone()
    }
}

impl shell::ItemTabs for Names {
    fn close_item(
        &mut self,
        key: &SharedString,
        _: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if key.as_str() != "ada" {
            self.names.retain(|name| name != key);
        }
        cx.notify();
    }

    fn new_item(&mut self, _: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
        if !self.still {
            self.names.push("new-1".into());
        }
        cx.notify();
    }
}

struct Card;

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().size_full()
    }
}

struct Frame(shell::Slots);

impl gpui::Render for Frame {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().size_full().flex().flex_col().children(
            self.0
                .views("children")
                .into_iter()
                .map(|view| gpui::div().flex_1().min_h_0().child(view)),
        )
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

// True when `stack` holds each group of `chain` inside the one before it.
fn inside(stack: &[String], chain: &[&str]) -> bool {
    let mut from = 0;
    for group in chain {
        match stack[from..]
            .iter()
            .position(|label| label.starts_with(*group))
        {
            Some(at) => from += at + 1,
            None => return false,
        }
    }
    true
}

// True when a line holding every part of `parts` was logged while a group
// named `group` holding `group_part` was open.
fn held_by(
    lines: &[String],
    stacks: &[Vec<String>],
    group: &str,
    group_part: &str,
    parts: &[&str],
) -> bool {
    lines.iter().zip(stacks.iter()).any(|(line, stack)| {
        parts.iter().all(|part| line.contains(part))
            && stack
                .iter()
                .any(|label| label.starts_with(group) && label.contains(group_part))
    })
}

#[gpui::test]
fn item_close_and_item_new_hold_what_the_models_notify_causes(cx: &mut TestAppContext) {
    let (groups, lines, close_data, kept_data, added_data, still_data) =
        yard_log_capture::capture_logs(|trace| {
            let mut app = cx.new_app();
            let model = app.update(|cx| {
                yard_ui::init(cx);
                let host = shell::Extension::new(cx, "tour").unwrap();
                let model = cx.new(|_| Names {
                    names: vec!["ada".into(), "bob".into(), "cy".into()],
                    still: false,
                });
                host.provide_window(cx, model.clone());
                host.register(cx, "tour.frame", &["children"], |_, slots, _, cx| {
                    cx.new(|_| Frame(slots)).into()
                });
                host.register(cx, "tour.card", &[], |_, _, _, cx| cx.new(|_| Card).into());
                host.place_root(cx, "root", "tour.frame");
                host.place(cx, "tabs", "yard.tabs", "root", "children");
                host.item_tabs::<Names>(cx, "tabs");
                host.place(cx, "name", "tour.card", "tabs", "children");
                // A node that is not a `yard.tabs`: an ERROR inside the
                // declaration's own group.
                host.place(cx, "row", "yard.row", "root", "children");
                host.item_tabs::<Names>(cx, "row");
                model
            });
            let window = open_and_draw(&mut app);
            let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);

            // `bob`'s close: `item-close{tabs, key}` holds the `items-changed`
            // the model's notify causes and the dropped copy's `view dropped`.
            let close = marks(trace);
            let bob = visual
                .debug_bounds("TAB-name@bob")
                .expect("bob's tab draws")
                .center();
            visual.simulate_mouse_move(bob, None, gpui::Modifiers::default());
            draw(window, &mut app);
            let button = visual
                .debug_bounds("CLOSE-name@bob")
                .expect("bob's close button draws on hover")
                .center();
            visual.simulate_click(button, gpui::Modifiers::default());
            draw(window, &mut app);

            // `ada`, which the model keeps: `item-close` holds `items
            // unchanged`.
            let kept = marks(trace);
            let ada = visual
                .debug_bounds("TAB-name@ada")
                .expect("ada's tab draws")
                .center();
            visual.simulate_mouse_move(ada, None, gpui::Modifiers::default());
            draw(window, &mut app);
            let button = visual
                .debug_bounds("CLOSE-name@ada")
                .expect("ada's close button draws on hover")
                .center();
            visual.simulate_click(button, gpui::Modifiers::default());
            draw(window, &mut app);

            // The new button, found as `NEW-<tabs>`: `item-new{tabs}` holds
            // the `items-changed` with the new key's `item-copy`, and `tab
            // selected` for the new item.
            let added = marks(trace);
            let button = visual
                .debug_bounds("NEW-tabs")
                .expect("the new button draws")
                .center();
            visual.simulate_click(button, gpui::Modifiers::default());
            draw(window, &mut app);

            // A model that adds nothing: `item-new` holds `items unchanged`.
            app.update(|cx| model.update(cx, |names, _| names.still = true));
            let still = marks(trace);
            let button = visual
                .debug_bounds("NEW-tabs")
                .expect("the new button draws")
                .center();
            visual.simulate_click(button, gpui::Modifiers::default());
            draw(window, &mut app);
            let groups = trace.groups();
            let (lines, _, _) = combined_since(trace, (0, 0, 0));
            (
                groups,
                lines,
                combined_since(trace, close),
                combined_since(trace, kept),
                combined_since(trace, added),
                combined_since(trace, still),
            )
        });
    for g in groups.iter().filter(|g| {
        matches!(
            g.name.as_str(),
            "item-slot-declare" | "item-close" | "item-new" | "items-changed" | "item-copy"
        )
    }) {
        assert!(g.entered, "`{}` must be entered: {g:#?}", g.name);
    }

    // Declaring item tabs opens `item-slot-declare{node, slot, model}` and
    // logs `item tabs`; a refused one logs its ERROR inside its own group.
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("item-slot-declare ")
                && line.contains("node=tabs")
                && line.contains("slot=children")
                && line.contains("model=")
                && line.contains("Names")
                && line.contains("DEBUG")
                && line.contains("item tabs")),
        "missing `item tabs` inside tabs's item-slot-declare: {lines:#?}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("item-slot-declare ")
                && line.contains("node=row")
                && line.contains("slot=children")
                && line.contains("ERROR")),
        "missing the refused declaration's ERROR inside its group: {lines:#?}"
    );

    // bob's `item-close{tabs, key}` holds `items-changed` with bob removed,
    // and `view dropped` for its copy.
    assert!(
        close_data.2.iter().any(|stack| {
            inside(stack, &["item-close", "items-changed"])
                && stack.iter().any(|label| {
                    label.starts_with("item-close")
                        && label.contains("tabs=tabs")
                        && label.contains("key=bob")
                })
                && stack.last().is_some_and(|label| {
                    label.starts_with("items-changed")
                        && label.contains("removed")
                        && label.contains("bob")
                })
        }),
        "missing items-changed{{removed=bob}} inside item-close{{tabs, key=bob}}: {:#?}",
        close_data.2
    );
    assert!(
        held_by(
            &close_data.0,
            &close_data.1,
            "item-close",
            "key=bob",
            &["DEBUG", "view dropped", "name@bob"]
        ),
        "missing `view dropped` for name@bob inside item-close: {:#?}",
        close_data.0
    );

    // The kept item's `item-close` holds `items unchanged`, and no
    // `items-changed`.
    assert!(
        held_by(
            &kept_data.0,
            &kept_data.1,
            "item-close",
            "key=ada",
            &["DEBUG", "items unchanged"]
        ),
        "missing `items unchanged` inside item-close{{key=ada}}: {:#?}",
        kept_data.0
    );
    assert!(
        !kept_data.2.iter().any(|stack| {
            inside(stack, &["item-close", "items-changed"])
                && stack
                    .iter()
                    .any(|label| label.starts_with("item-close") && label.contains("key=ada"))
        }),
        "a kept item has no items-changed inside item-close: {:#?}",
        kept_data.2
    );

    // `item-new{tabs}` holds `items-changed` with the new key's `item-copy`,
    // and `tab selected` for the new item.
    assert!(
        added_data.2.iter().any(|stack| {
            inside(stack, &["item-new", "items-changed", "item-copy"])
                && stack
                    .iter()
                    .any(|label| label.starts_with("item-new") && label.contains("tabs=tabs"))
                && stack.iter().any(|label| {
                    label.starts_with("items-changed")
                        && label.contains("added")
                        && label.contains("new-1")
                })
                && stack.last().is_some_and(|label| {
                    label.starts_with("item-copy") && label.contains("key=new-1")
                })
        }),
        "missing item-copy{{key=new-1}} inside items-changed inside item-new: {:#?}",
        added_data.2
    );
    assert!(
        held_by(
            &added_data.0,
            &added_data.1,
            "item-new",
            "tabs=tabs",
            &["DEBUG", "tab selected", "name@new-1"]
        ),
        "missing `tab selected` for the new item inside item-new: {:#?}",
        added_data.0
    );

    // The still model's `item-new` holds `items unchanged`, and no
    // `items-changed`.
    assert!(
        held_by(
            &still_data.0,
            &still_data.1,
            "item-new",
            "tabs=tabs",
            &["DEBUG", "items unchanged"]
        ),
        "missing `items unchanged` inside item-new: {:#?}",
        still_data.0
    );
    assert!(
        !still_data
            .2
            .iter()
            .any(|stack| inside(stack, &["item-new", "items-changed"])),
        "an unchanged model has no items-changed inside item-new: {:#?}",
        still_data.2
    );
}
