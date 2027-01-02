#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{AppContext, IntoElement, ParentElement, SharedString, Styled, TestAppContext, px};
use yard_log_capture::{TraceGroup, TraceLine};
use yard_shell as shell;

yard_log_capture::install_before_main!();

fn group_label(group: &TraceGroup) -> String {
    trace_text::group_label(group, trace_text::GroupFormat::NAME_STRIP_ALL_PATHS)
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

fn combined_lines(trace: &yard_log_capture::Trace, lmark: usize, rmark: usize) -> Vec<String> {
    let groups = trace.groups();
    let mut items = Vec::new();
    for l in &trace.lines()[lmark..] {
        if l.target.starts_with("yard_shell") && l.level != tracing::Level::TRACE {
            items.push((l.order, line_label(&groups, l)));
        }
    }
    for r in &trace.records()[rmark..] {
        if r.target.starts_with("yard_shell") {
            let group = r
                .group
                .and_then(|id| groups.iter().find(|g| g.id == id))
                .map(group_label)
                .unwrap_or_else(|| "none".to_string());
            let level = match r.level {
                log::Level::Error => "ERROR",
                log::Level::Warn => "WARN",
                log::Level::Info => "INFO",
                log::Level::Debug => "DEBUG",
                log::Level::Trace => "TRACE",
            };
            items.push((
                r.order,
                format!("{group}: {level} message={}", r.message).replace('"', ""),
            ));
        }
    }
    items.sort_by_key(|(order, _)| *order);
    items.into_iter().map(|(_, s)| s).collect()
}

fn group_stacks(groups: &[TraceGroup]) -> Vec<Vec<String>> {
    groups
        .iter()
        .filter(|g| g.target.starts_with("yard_shell"))
        .map(|g| {
            let mut stack = Vec::new();
            let mut cur = Some(g.id);
            while let Some(id) = cur {
                let Some(found) = groups.iter().find(|cand| cand.id == id) else {
                    break;
                };
                stack.push(group_label(found));
                cur = found.parent;
            }
            stack.reverse();
            stack
        })
        .collect()
}

// The model the item slot is over: a list of names.
struct Names(Vec<SharedString>);

impl shell::Items for Names {
    fn items(&self) -> Vec<SharedString> {
        self.0.clone()
    }
}

struct Card;

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().size_full()
    }
}

struct Container {
    slots: shell::Slots,
}

impl gpui::Render for Container {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().size_full().flex().flex_col().children(
            self.slots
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
    window.update(app, |_, window, _| window.refresh()).unwrap();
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

#[gpui::test]
fn item_slots_log_their_groups_and_each_refusal(cx: &mut TestAppContext) {
    let (groups, lines, stacks, mark_change, mark_refusal, mark_bare) =
        yard_log_capture::capture_logs(|trace| {
            let mut app = cx.new_app();
            let host = app.update(|cx| {
                yard_ui::init(cx);
                let host = shell::Extension::new(cx, "tour").unwrap();
                let guest = shell::Extension::new(cx, "guest").unwrap();
                host.register(cx, "tour.names", &["children"], |_, slots, _, cx| {
                    cx.new(|_| Container { slots }).into()
                });
                host.provide::<Names>(cx, "tour.names", |_, cx| {
                    cx.new(|_| Names(vec!["ada".into(), "bob".into(), "cy".into()]))
                });
                host.register(cx, "tour.card", &[], |_, _, _, cx| cx.new(|_| Card).into());
                guest.register(cx, "guest.card", &["body"], |_, _, _, cx| {
                    cx.new(|_| Card).into()
                });
                host.place_root(cx, "root", "tour.names");
                host.place(cx, "row", "yard.row", "root", "children");
                host.item_slot::<Names>(cx, "row", "children");
                host.place(cx, "name", "tour.card", "row", "children");
                // Declaring an item slot on a node another extension placed
                // is a bug: an ERROR inside the declaration's own group.
                guest.place(cx, "theirs", "guest.card", "root", "children");
                host.item_slot::<Names>(cx, "theirs", "body");
                host
            });
            let window = open_and_draw(&mut app);
            let names = window
                .update(&mut app, |_, window, cx| {
                    shell::context::<Names>(window, cx, "name").unwrap()
                })
                .unwrap();
            // `cy` stays, `dee` and `eve` arrive, `ada` and `bob` leave.
            let mark_change = (trace.lines().len(), trace.records().len());
            app.update(|cx| {
                names.update(cx, |model, cx| {
                    model.0 = vec!["cy".into(), "dee".into(), "eve".into()];
                    cx.notify();
                });
            });
            draw(window, &mut app);
            window
                .update(&mut app, |_, window, cx| {
                    assert_eq!(
                        shell::item(window, cx, "name@dee"),
                        Some(SharedString::from("dee"))
                    );
                    assert!(shell::item(window, cx, "name@ada").is_none());
                })
                .unwrap();
            // An operation that names a copy is refused with an INFO.
            let mark_refusal = (trace.lines().len(), trace.records().len());
            window
                .update(&mut app, |_, window, cx| {
                    host.set_hidden(window, cx, "name@dee", true)
                })
                .unwrap();
            // A slot whose model is found nowhere warns once, however many
            // frames it sits through.
            let mut bare = cx.new_app();
            bare.update(|cx| {
                yard_ui::init(cx);
                let host = shell::Extension::new(cx, "tour").unwrap();
                host.register(cx, "tour.card", &[], |_, _, _, cx| cx.new(|_| Card).into());
                host.place_root(cx, "root", "yard.row");
                host.item_slot::<Names>(cx, "root", "children");
                host.place(cx, "name", "tour.card", "root", "children");
            });
            let mark_bare = (trace.lines().len(), trace.records().len());
            let bare_window = open_and_draw(&mut bare);
            draw(bare_window, &mut bare);
            let groups = trace.groups();
            let lines = combined_lines(trace, 0, 0);
            let stacks = group_stacks(&groups);
            let change_lines = combined_lines(trace, mark_change.0, mark_change.1);
            let refusal_lines = combined_lines(trace, mark_refusal.0, mark_refusal.1);
            let bare_lines = combined_lines(trace, mark_bare.0, mark_bare.1);
            (
                groups,
                lines,
                stacks,
                change_lines,
                refusal_lines,
                bare_lines,
            )
        });
    for g in groups.iter().filter(|g| {
        matches!(
            g.name.as_str(),
            "item-slot-declare" | "items-changed" | "item-copy" | "layout-op"
        )
    }) {
        assert!(g.entered, "`{}` must be entered: {g:#?}", g.name);
    }
    // Each declaration opens `item-slot-declare{node, slot, model}` and logs
    // `declared`; a refused one logs its ERROR inside its own group.
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("item-slot-declare model=")
                && line.contains("node=row")
                && line.contains("slot=children")
                && line.contains("Names")
                && line.contains("DEBUG")
                && line.contains("declared")),
        "missing `declared` inside row's item-slot-declare: {lines:#?}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("item-slot-declare ")
                && line.contains("node=theirs")
                && line.contains("slot=body")
                && line.contains("ERROR")),
        "missing the refused declaration's ERROR inside its group: {lines:#?}"
    );
    // `items-changed{slot, added, removed}` names the slot and the keys that
    // came and went.
    assert!(
        stacks.iter().any(|stack| stack.last().is_some_and(|label| {
            label.starts_with("items-changed")
                && label.contains("slot")
                && label.contains("added")
                && label.contains("removed")
                && label.contains("dee")
                && label.contains("eve")
                && label.contains("ada")
                && label.contains("bob")
        })),
        "missing items-changed{{slot, added, removed}}: {stacks:#?}"
    );
    // It holds an `item-copy{slot, key}` for each new key.
    for key in ["dee", "eve"] {
        assert!(
            stacks.iter().any(|stack| {
                stack
                    .last()
                    .is_some_and(|label| label.starts_with("item-copy") && label.contains(key))
                    && inside(&stack[..stack.len() - 1], &["items-changed"])
            }),
            "missing item-copy {{{key}}} inside items-changed: {stacks:#?}"
        );
    }
    // The new copy's view is created inside its `item-copy`.
    assert!(
        stacks.iter().any(|stack| {
            stack.last().is_some_and(|label| {
                label.starts_with("component-create") && label.contains("name@dee")
            }) && inside(&stack[..stack.len() - 1], &["items-changed", "item-copy"])
                && stack
                    .iter()
                    .any(|label| label.starts_with("item-copy") && label.contains("dee"))
        }),
        "missing name@dee's component-create inside item-copy: {stacks:#?}"
    );
    // And a `view dropped` for each key that left.
    for copy in ["name@ada", "name@bob"] {
        assert!(
            mark_change.iter().any(|line| {
                line.starts_with("items-changed")
                    && line.contains("DEBUG")
                    && line.contains("view dropped")
                    && line.contains(copy)
            }),
            "missing `view dropped` for {copy} inside items-changed: {mark_change:#?}"
        );
    }
    // A copy is not a node of the tree: naming it is refused with an INFO
    // inside layout-op.
    assert!(
        mark_refusal.iter().any(|line| {
            line.starts_with("layout-op extension=tour node=name@dee op=hide: INFO")
                && line.contains("name@dee is a copy of an item slot")
        }),
        "missing the refused op's INFO: {mark_refusal:#?}"
    );
    // The item slot that finds no model warns once.
    let warns: Vec<&String> = mark_bare
        .iter()
        .filter(|line| line.contains(": WARN"))
        .collect();
    assert_eq!(warns.len(), 1, "{mark_bare:#?}");
    assert!(
        warns[0].contains("model"),
        "the one WARN is the missing-model one: {warns:?}"
    );
}
