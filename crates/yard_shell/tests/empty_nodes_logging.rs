use gpui::{AppContext, InteractiveElement, IntoElement, Styled, TestAppContext, px};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
use yard_log_capture::{TraceGroup, TraceLine};
use yard_shell as shell;

yard_log_capture::install_before_main!();

fn group_label(group: &TraceGroup) -> String {
    let mut s = group.name.clone();
    for (k, v) in &group.fields {
        use std::fmt::Write;
        write!(s, " {k}={v}").unwrap();
    }
    s.replace('"', "")
}

fn line_label(groups: &[TraceGroup], line: &TraceLine) -> String {
    let group = line
        .group
        .and_then(|id| groups.iter().find(|g| g.id == id))
        .map(group_label)
        .unwrap_or_else(|| "none".to_string());
    let mut s = format!("{group}: {} message={}", line.level, line.message);
    for (k, v) in &line.fields {
        use std::fmt::Write;
        write!(s, " {k}={v}").unwrap();
    }
    s.replace('"', "")
}

fn combined_lines(
    trace: &yard_log_capture::Trace,
    line_mark: usize,
    rec_mark: usize,
) -> Vec<String> {
    let groups = trace.groups();
    let mut out = Vec::new();
    for l in &trace.lines()[line_mark..] {
        if l.target.starts_with("yard_shell") || l.target.starts_with("yard_layout") {
            out.push((l.order, line_label(&groups, l)));
        }
    }
    for r in &trace.records()[rec_mark..] {
        if r.target.starts_with("yard_shell") {
            let group = r
                .group
                .and_then(|id| groups.iter().find(|g| g.id == id))
                .map(group_label)
                .unwrap_or_else(|| "none".to_string());
            let level = match r.level {
                log::Level::Error => "ERROR",
                log::Level::Warn => "WARN",
                _ => "INFO",
            };
            out.push((
                r.order,
                format!("{group}: {level} message={}", r.message).replace('"', ""),
            ));
        }
    }
    out.sort_by_key(|(order, _)| *order);
    out.into_iter().map(|(_, s)| s).collect()
}

// A card whose `empty` flag is the state its view reports through `Emptiable`.
struct Card {
    node: String,
    empty: bool,
}

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full()
    }
}

impl shell::Emptiable for Card {
    fn is_empty(&self, _: &gpui::App) -> bool {
        self.empty
    }
}

// The view each node got, so the test can change its state and notify.
type Views = Rc<RefCell<BTreeMap<String, gpui::WeakEntity<Card>>>>;

// Draw with a forced refresh: every call is a frame.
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

// The view changes its state and notifies.
fn set_empty(app: &mut TestAppContext, views: &Views, node: &str, empty: bool) {
    app.update(|cx| {
        views
            .borrow()
            .get(node)
            .and_then(|view| view.upgrade())
            .expect("the node has a view")
            .update(cx, |card, cx| {
                card.empty = empty;
                cx.notify();
            });
    });
}

#[gpui::test]
fn emptiness_logs_its_register_group_each_read_and_one_line_per_change(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let views = Views::default();
        app.update(|cx| {
            yard_ui::init(cx);
            let host = shell::Extension::new(cx, "tour").unwrap();
            let guest = shell::Extension::new(cx, "guest").unwrap();
            let card_views = views.clone();
            host.register(cx, "tour.card", &[], move |node, _, _, cx| {
                let card = cx.new(|_| Card {
                    node: node.to_string(),
                    empty: false,
                });
                card_views
                    .borrow_mut()
                    .insert(node.to_string(), card.downgrade());
                card.into()
            });
            // tour.card says it can be empty, in its own group.
            host.register_empty::<Card>(cx, "tour.card");
            guest.register(cx, "guest.card", &[], move |node, _, _, cx| {
                cx.new(|_| Card {
                    node: node.to_string(),
                    empty: false,
                })
                .into()
            });
            // Refused: a component outside the extension's namespace, and a
            // second declaration of the same component.
            host.register_empty::<Card>(cx, "guest.card");
            host.register_empty::<Card>(cx, "tour.card");
            host.place_root(cx, "root", "yard.row");
            host.place(cx, "a", "tour.card", "root", "children");
            host.place(cx, "b", "tour.card", "root", "children");
        });
        let window = open_and_draw(&mut app);

        // A component that says it can be empty opens `empty-register{component}`
        // and logs `can be empty` at debug; a refusal logs an ERROR in its own
        // group and declares nothing.
        {
            let lines = combined_lines(trace, 0, 0);
            assert!(
                lines.iter().any(
                    |line| line.starts_with("empty-register component=tour.card:")
                        && line.contains("DEBUG")
                        && line.contains("message=can be empty")
                ),
                "the group's `can be empty` at debug: {lines:#?}"
            );
            for component in ["guest.card", "tour.card"] {
                assert!(
                    lines.iter().any(|line| line
                        .starts_with(&format!("empty-register component={component}:"))
                        && line.contains("ERROR")),
                    "the refusal names {component}: {lines:#?}"
                );
            }
            assert!(
                !lines.iter().any(
                    |line| line.starts_with("empty-register component=guest.card:")
                        && line.contains("can be empty")
                ),
                "a refused component declares nothing: {lines:#?}"
            );
        }

        // A node's emptiness is read when its container lays out: a trace
        // `empty {node, empty}` on every frame.
        let (bl, br) = (trace.lines().len(), trace.records().len());
        for _ in 0..3 {
            draw(window, &mut app);
        }
        {
            let lines = combined_lines(trace, bl, br);
            // One `empty` read per frame for each node a container lays
            // out: `a` and `b`, the children of `root`, and no other.
            let reads = |node: &str| {
                lines
                    .iter()
                    .filter(|line| {
                        line.contains("TRACE")
                            && line.contains("message=empty")
                            && line.contains(&format!("node={node}"))
                    })
                    .count()
            };
            assert_eq!(
                reads("a"),
                3,
                "an `empty` trace read for `a` on each of three frames: {lines:#?}"
            );
            assert_eq!(
                reads("b"),
                3,
                "an `empty` trace read for `b` on each of three frames: {lines:#?}"
            );
            assert_eq!(
                lines
                    .iter()
                    .filter(|line| line.contains("TRACE") && line.contains("message=empty"))
                    .count(),
                6,
                "only `a` and `b` are laid out by a container: {lines:#?}"
            );
            assert!(
                !lines
                    .iter()
                    .any(|line| line.contains("message=empty") && !line.contains("TRACE")),
                "an `empty` read above trace: {lines:#?}"
            );
        }

        // `a` becomes empty: one `emptiness changed` at debug, and a frame
        // without a change logs none.
        let (bl, br) = (trace.lines().len(), trace.records().len());
        set_empty(&mut app, &views, "a", true);
        draw(window, &mut app);
        {
            let lines = combined_lines(trace, bl, br);
            let changes: Vec<&String> = lines
                .iter()
                .filter(|line| line.contains("message=emptiness changed"))
                .collect();
            assert_eq!(changes.len(), 1, "once per change: {lines:#?}");
            assert!(changes[0].contains("DEBUG"), "{}", changes[0]);
            assert!(changes[0].contains("node=a"), "{}", changes[0]);
            assert!(changes[0].contains("empty=true"), "{}", changes[0]);
        }
        let (bl, br) = (trace.lines().len(), trace.records().len());
        draw(window, &mut app);
        assert!(
            !combined_lines(trace, bl, br)
                .iter()
                .any(|line| line.contains("message=emptiness changed")),
            "a frame without a change logs none"
        );
        // `a` stops being empty: one more line, the other way.
        let (bl, br) = (trace.lines().len(), trace.records().len());
        set_empty(&mut app, &views, "a", false);
        draw(window, &mut app);
        {
            let lines = combined_lines(trace, bl, br);
            let changes: Vec<&String> = lines
                .iter()
                .filter(|line| line.contains("message=emptiness changed"))
                .collect();
            assert_eq!(changes.len(), 1, "{lines:#?}");
            assert!(changes[0].contains("DEBUG"), "{}", changes[0]);
            assert!(changes[0].contains("node=a"), "{}", changes[0]);
            assert!(changes[0].contains("empty=false"), "{}", changes[0]);
        }

        for g in trace
            .groups()
            .into_iter()
            .filter(|g| g.target.starts_with("yard_shell") && g.name == "empty-register")
        {
            assert!(g.entered, "`empty-register` must be entered: {g:#?}");
        }
    });
}
