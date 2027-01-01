use gpui::{AppContext, InteractiveElement, IntoElement, Styled, TestAppContext, px};
use serde_json::json;
use std::{collections::BTreeMap, fmt::Write as _};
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
            (l.target.starts_with("yard_shell")
                || l.target.starts_with("yard_layout")
                || l.target.starts_with("yard_paths")
                || l.target.starts_with("yard_ui"))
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
        .filter(|g| g.target.starts_with("yard_shell") || g.target.starts_with("yard_paths"))
        .map(|g| ancestor_stack(&by_id, g.id))
        .collect()
}

// A card fills the zone its split gives it and is found as `CARD-<node>`.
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

// The handle's 4px hitbox is centered on the child's edge, so the edge itself
// is inside it.
fn handle(visual: &mut gpui::VisualTestContext, before: &'static str) -> gpui::Point<gpui::Pixels> {
    let bounds = visual.debug_bounds(before).expect("the child draws");
    gpui::point(bounds.right(), bounds.center().y)
}

// The collapsed line of a hidden first child sits at the split's left edge,
// between the edge and the next child: the next child's leading edge is
// inside its hitbox.
fn collapsed_line(
    visual: &mut gpui::VisualTestContext,
    next: &'static str,
) -> gpui::Point<gpui::Pixels> {
    let bounds = visual.debug_bounds(next).expect("the next child draws");
    gpui::point(bounds.left(), bounds.center().y)
}

fn mark(trace: &Trace) -> (usize, usize) {
    (trace.lines().len(), trace.groups().len())
}

// A snap shut gives one `layout-op{op=hide, extension=yard}` and a snap open
// one `layout-op{op=show, extension=yard}` with the set-props of the resize;
// each time a child crosses half its minimum in a drag, `snap preview` logs
// once; a required child is kept, never snapped.
#[gpui::test]
fn snaps_log_their_operations_and_one_preview_per_crossing(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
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
            host.place_root_with_props(cx, "root", "yard.row", json!({"sizes": {"side": 240}}));
            host.place(cx, "side", "tour.card", "root", "children");
            host.place(cx, "main", "tour.card", "root", "children");
            host
        });
        let window = open_and_draw(&mut app);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);

        // Dragging there and back before releasing: one `snap preview` each
        // time `side` crosses half its minimum, and no `hide`.
        let (lines_mark, stacks_mark) = mark(trace);
        let at = handle(&mut visual, "CARD-side");
        let shut = gpui::point(px(30.), at.y);
        let back = gpui::point(px(200.), at.y);
        visual.simulate_mouse_move(at, None, Default::default());
        visual.simulate_mouse_down(at, gpui::MouseButton::Left, Default::default());
        visual.simulate_mouse_move(shut, gpui::MouseButton::Left, Default::default());
        visual.simulate_mouse_move(back, gpui::MouseButton::Left, Default::default());
        visual.simulate_mouse_up(back, gpui::MouseButton::Left, Default::default());
        {
            let lines = lines_since(trace, lines_mark);
            let previews: Vec<&String> = lines
                .iter()
                .filter(|line| line.contains("DEBUG") && line.contains("snap preview"))
                .collect();
            assert_eq!(previews.len(), 2, "one preview per crossing: {lines:#?}");
            assert!(previews[0].contains("shut=true"), "{}", previews[0]);
            assert!(previews[1].contains("shut=false"), "{}", previews[1]);
            let stacks = stacks_since(trace, stacks_mark);
            assert!(
                !stacks.iter().flatten().any(|span| {
                    span.starts_with("layout-op ")
                        && span.contains("op=hide")
                        && span.contains("node=side")
                }),
                "a snap taken back records no hide: {stacks:#?}"
            );
        }

        // A snap shut: one more preview, and `layout-op{op=hide, node=side,
        // extension=yard}` at the mouse up.
        let (lines_mark, stacks_mark) = mark(trace);
        let at = handle(&mut visual, "CARD-side");
        let target = gpui::point(px(30.), at.y);
        visual.simulate_mouse_move(at, None, Default::default());
        visual.simulate_mouse_down(at, gpui::MouseButton::Left, Default::default());
        visual.simulate_mouse_move(target, gpui::MouseButton::Left, Default::default());
        visual.simulate_mouse_up(target, gpui::MouseButton::Left, Default::default());
        {
            let lines = lines_since(trace, lines_mark);
            let previews: Vec<&String> = lines
                .iter()
                .filter(|line| line.contains("DEBUG") && line.contains("snap preview"))
                .collect();
            assert_eq!(
                previews.len(),
                1,
                "one preview for the one crossing: {lines:#?}"
            );
            assert!(previews[0].contains("shut=true"), "{}", previews[0]);
            let stacks = stacks_since(trace, stacks_mark);
            let hides = stacks
                .iter()
                .filter(|stack| {
                    stack
                        .last()
                        .is_some_and(|span| span == "layout-op extension=yard node=side op=hide")
                })
                .count();
            assert_eq!(hides, 1, "one hide operation: {stacks:#?}");
        }

        // A snap open on the collapsed line: one preview the other way, and
        // `layout-op{op=show, node=side, extension=yard}` at the mouse up,
        // with the set-props that records the size.
        draw(window, &mut app);
        let (lines_mark, stacks_mark) = mark(trace);
        let at = collapsed_line(&mut visual, "CARD-main");
        let target = gpui::point(px(300.), at.y);
        visual.simulate_mouse_move(at, None, Default::default());
        visual.simulate_mouse_down(at, gpui::MouseButton::Left, Default::default());
        visual.simulate_mouse_move(target, gpui::MouseButton::Left, Default::default());
        visual.simulate_mouse_up(target, gpui::MouseButton::Left, Default::default());
        {
            let lines = lines_since(trace, lines_mark);
            let previews: Vec<&String> = lines
                .iter()
                .filter(|line| line.contains("DEBUG") && line.contains("snap preview"))
                .collect();
            assert_eq!(
                previews.len(),
                1,
                "one preview for the one crossing: {lines:#?}"
            );
            assert!(previews[0].contains("shut=false"), "{}", previews[0]);
            let stacks = stacks_since(trace, stacks_mark);
            let shows = stacks
                .iter()
                .filter(|stack| {
                    stack
                        .last()
                        .is_some_and(|span| span == "layout-op extension=yard node=side op=show")
                })
                .count();
            assert_eq!(shows, 1, "one show operation: {stacks:#?}");
            assert!(
                stacks.iter().flatten().any(|span| {
                    span.starts_with("layout-op ")
                        && span.contains("op=props")
                        && span.contains("node=root")
                        && span.contains("extension=yard")
                }),
                "the size dragged to is recorded with a set-props: {stacks:#?}"
            );
        }

        // A required child is never snapped: dragging its handle past half
        // its minimum logs `required child kept` and no `hide` runs.
        app.update(|cx| host.require(cx, "tour.card"));
        let (lines_mark, stacks_mark) = mark(trace);
        let at = handle(&mut visual, "CARD-side");
        let target = gpui::point(px(10.), at.y);
        visual.simulate_mouse_move(at, None, Default::default());
        visual.simulate_mouse_down(at, gpui::MouseButton::Left, Default::default());
        visual.simulate_mouse_move(target, gpui::MouseButton::Left, Default::default());
        visual.simulate_mouse_up(target, gpui::MouseButton::Left, Default::default());
        {
            let lines = lines_since(trace, lines_mark);
            let kept: Vec<&String> = lines
                .iter()
                .filter(|line| line.contains("DEBUG") && line.contains("required child kept"))
                .collect();
            assert!(!kept.is_empty(), "{lines:#?}");
            assert!(kept[0].contains("side"), "{}", kept[0]);
            let stacks = stacks_since(trace, stacks_mark);
            assert!(
                !stacks.iter().flatten().any(|span| {
                    span.starts_with("layout-op ")
                        && span.contains("op=hide")
                        && span.contains("node=side")
                }),
                "a required child is never snapped shut: {stacks:#?}"
            );
        }

        trace.assert_no_errors();
    });
}
