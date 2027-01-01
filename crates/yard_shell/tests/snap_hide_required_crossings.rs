use gpui::{AppContext, InteractiveElement, IntoElement, Styled, TestAppContext, px};
use serde_json::json;
use std::fmt::Write as _;
use yard_log_capture::Trace;
use yard_shell as shell;

yard_log_capture::install_before_main!();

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

fn lines_since(trace: &Trace, mark: usize) -> Vec<String> {
    trace.lines()[mark..]
        .iter()
        .map(|line| {
            let mut text = format!("{}", line.level);
            if !line.message.is_empty() {
                write!(text, " message={}", line.message).unwrap();
            }
            for (key, value) in &line.fields {
                write!(text, " {key}={}", value.trim_matches('"')).unwrap();
            }
            text
        })
        .collect()
}

#[gpui::test]
fn required_refusals_log_once_per_threshold_entry_and_gesture(cx: &mut TestAppContext) {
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
            host.place_root_with_props(cx, "root", "yard.row", json!({"sizes": {"side": 240}}));
            host.place(cx, "side", "tour.card", "root", "children");
            host.place(cx, "main", "tour.card", "root", "children");
            host.require(cx, "tour.card");
        });
        let window = open_and_draw(&mut app);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
        let at = handle(&mut visual, "CARD-side");
        let start = trace.lines().len();
        let count = || {
            lines_since(trace, start)
                .iter()
                .filter(|line| line.contains("required child kept"))
                .count()
        };
        for gesture in 0..2 {
            visual.simulate_mouse_move(at, None, Default::default());
            visual.simulate_mouse_down(at, gpui::MouseButton::Left, Default::default());
            for x in [10., 15., 20.] {
                visual.simulate_mouse_move(
                    gpui::point(px(x), at.y),
                    gpui::MouseButton::Left,
                    Default::default(),
                );
                draw(window, &mut app);
            }
            assert_eq!(
                count(),
                gesture * 2 + 1,
                "one refusal while below threshold"
            );
            visual.simulate_mouse_move(
                gpui::point(px(100.), at.y),
                gpui::MouseButton::Left,
                Default::default(),
            );
            for x in [10., 15.] {
                visual.simulate_mouse_move(
                    gpui::point(px(x), at.y),
                    gpui::MouseButton::Left,
                    Default::default(),
                );
            }
            assert_eq!(count(), gesture * 2 + 2, "one more on reentry");
            visual.simulate_mouse_move(at, gpui::MouseButton::Left, Default::default());
            visual.simulate_mouse_up(at, gpui::MouseButton::Left, Default::default());
            draw(window, &mut app);
        }
        let lines = lines_since(trace, start);
        let kept: Vec<_> = lines
            .iter()
            .filter(|line| line.contains("required child kept"))
            .collect();
        assert!(
            kept.iter().all(|line| line.contains("DEBUG")
                && line.contains("split=root")
                && line.contains("child=side")),
            "{kept:?}"
        );
    });
}
