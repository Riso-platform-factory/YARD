use gpui::{AppContext, InteractiveElement, IntoElement, Styled, TestAppContext, px};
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

// Hints of a `min` of `width` by `height` rems, and a `preferred` width of
// `preferred` rems where one is given.
fn hints(width: f32, height: f32, preferred: Option<f32>) -> shell::SizeHints {
    shell::SizeHints {
        min: gpui::size(gpui::rems(width), gpui::rems(height)),
        preferred: gpui::size(preferred.map(gpui::rems), None),
    }
}

// Declaring a component's size hints opens the `size-hints` group, named for
// the component, and logs the declared sizes at debug; a refusal logs an
// ERROR in the group of the component it names; and the split's layout traces
// the children's minimums, in pixels, on every frame.
#[gpui::test]
fn size_hints_opens_its_group_logs_declared_and_each_refusal_an_error(cx: &mut TestAppContext) {
    let (groups, lines, records) = yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        app.update(|cx| {
            yard_ui::init(cx);
            let host = shell::Extension::new(cx, "tour").unwrap();
            // Declared before the component is registered.
            host.size_hints(cx, "tour.wide", hints(20., 6.25, None));
            host.register(cx, "tour.wide", &[], |node, _, _, cx| {
                cx.new(|_| Card {
                    node: node.to_string(),
                })
                .into()
            });
            host.register(cx, "tour.card", &[], |node, _, _, cx| {
                cx.new(|_| Card {
                    node: node.to_string(),
                })
                .into()
            });
            host.place_root(cx, "root", "yard.row");
            host.place(cx, "wide", "tour.wide", "root", "children");
            host.place(cx, "plain", "tour.card", "root", "children");
            // Two refusals: a second declaration, and a foreign component.
            host.size_hints(cx, "tour.wide", hints(8., 6.25, None));
            host.size_hints(cx, "other.card", hints(5., 6.25, None));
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
        window
            .update(&mut app, |_, window, _| window.refresh())
            .unwrap();
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                let _ = window.draw(cx);
            })
            .unwrap();
        let groups = trace.groups();
        let lines = trace
            .lines()
            .into_iter()
            .filter(|l| {
                let t = l.target.as_str();
                t.starts_with("yard_shell")
                    || t.starts_with("yard_layout")
                    || t.starts_with("yard_paths")
                    || t.starts_with("yard_ui")
            })
            .map(|l| line_label(&groups, &l))
            .collect::<Vec<_>>();
        let records = trace
            .records()
            .into_iter()
            .filter(|r| r.target.starts_with("yard_shell"))
            .collect::<Vec<_>>();
        (groups, lines, records)
    });
    // The group's name, and the component it names.
    let size_hint_groups: Vec<&TraceGroup> = groups
        .iter()
        .filter(|g| {
            (g.target.starts_with("yard_shell") || g.target.starts_with("yard_paths"))
                && g.name == "size-hints"
        })
        .collect();
    for g in &size_hint_groups {
        assert!(g.entered, "`size-hints` must be entered: {g:#?}");
    }
    assert!(
        size_hint_groups.iter().any(|g| g
            .fields
            .get("component")
            .is_some_and(|v| v.contains("tour.wide"))),
        "{size_hint_groups:#?}"
    );
    // `declared` inside the group, with the min and the preferred.
    let declared: Vec<&String> = lines
        .iter()
        .filter(|line| {
            line.starts_with("size-hints") && line.contains("DEBUG") && line.contains("declared")
        })
        .collect();
    assert_eq!(declared.len(), 1, "{lines:#?}");
    assert!(
        declared[0].contains("min") && declared[0].contains("preferred"),
        "{}",
        declared[0]
    );
    // The two refusals: an ERROR each, inside a size-hints group.
    let refused: Vec<_> = records
        .iter()
        .filter(|r| {
            r.level == log::Level::Error
                && r.group
                    .and_then(|id| groups.iter().find(|g| g.id == id))
                    .is_some_and(|g| g.name == "size-hints")
        })
        .collect();
    assert_eq!(refused.len(), 2, "{records:#?}");
    // A split's layout traces the children's minimums, in pixels.
    let minimums: Vec<&String> = lines
        .iter()
        .filter(|line| line.contains("TRACE") && line.contains("child minimums"))
        .collect();
    assert!(!minimums.is_empty(), "{lines:#?}");
    for line in &minimums {
        assert!(line.contains("split") && line.contains("root"), "{line}");
        let mins = line.split_once("mins=").map(|(_, rest)| rest).unwrap_or("");
        // `wide`'s 320 px and `plain`'s 80 px at the 16 px font.
        assert!(mins.contains("320") && mins.contains("80"), "{line}");
    }
}
