#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{
    AppContext, InteractiveElement, IntoElement, ParentElement, Styled, TestAppContext, px,
};
use serde_json::json;
use std::{
    cell::RefCell,
    fs,
    path::PathBuf,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_log_capture::Trace;
use yard_shell::{self as shell, Hide};

yard_log_capture::install_before_main!();

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-shell-required-{}-{}-{nanos:x}",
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

fn errors(trace: &Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| {
            record.target.starts_with("yard_shell") && record.level == log::Level::Error
        })
        .map(|record| record.message)
        .collect()
}

fn collect_lines(trace: &Trace) -> Vec<String> {
    trace_text::collect_lines(
        trace,
        &trace_text::LineOptions {
            targets: &["yard_shell"],
            min_level: tracing::Level::DEBUG,
            group: trace_text::GroupFormat::NAME_PATHS,
            fields: trace_text::FieldFormat::KEEP_PATHS,
            message_quotes: trace_text::Quotes::Keep,
            records: None,
        },
    )
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct CardProps {
    tint: String,
}

type Shown = Rc<RefCell<Vec<String>>>;
type Told = Rc<RefCell<Vec<(String, CardProps)>>>;

struct Card {
    node: String,
    shown: Shown,
    told: Told,
}

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        let shown = self.shown.clone();
        gpui::div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full()
            .child(
                gpui::canvas(
                    move |_, _, _| shown.borrow_mut().push(node),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
    }
}

impl shell::PropsView<CardProps> for Card {
    fn set_props(&mut self, props: CardProps, _: &mut gpui::Context<Self>) {
        self.told.borrow_mut().push((self.node.clone(), props));
    }
}

// Draw without forcing a refresh: operations must schedule it themselves.
fn draw(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext, shown: &Shown) {
    shown.borrow_mut().clear();
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            let _ = window.draw(cx);
        })
        .unwrap();
}

fn open_and_draw(app: &mut TestAppContext, shown: &Shown) -> gpui::WindowHandle<shell::Shell> {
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
    draw(window, app, shown);
    window
}

/// The node the dev shell says has the focus, if any.
fn focused(visual: &mut gpui::VisualTestContext) -> Option<String> {
    visual.update(|window, cx| shell::focused_node(window, cx).map(|node| node.to_string()))
}

// The default layout: a required `editor` inside `main` inside `wrap`, a `side`
// card beside them, and `notes` as the required node's sibling.
fn setup(app: &mut TestAppContext) -> (shell::Extension, shell::Extension, Told, Shown) {
    let told = Told::default();
    let shown = Shown::default();
    let (host, guest) = app.update(|cx| {
        yard_ui::init(cx);
        let host = shell::Extension::new(cx, "tour").unwrap();
        let guest = shell::Extension::new(cx, "guest").unwrap();
        let shown = shown.clone();
        let told = told.clone();
        let card_shown = shown.clone();
        let card_told = told.clone();
        host.register_with_props::<CardProps, Card>(
            cx,
            "tour.editor",
            &[],
            move |_, node, _, _, _| Card {
                node: node.to_string(),
                shown: shown.clone(),
                told: told.clone(),
            },
        );
        host.require(cx, "tour.editor");
        host.register(cx, "tour.card", &[], move |node, _, _, cx| {
            cx.new(|_| Card {
                node: node.to_string(),
                shown: card_shown.clone(),
                told: card_told.clone(),
            })
            .into()
        });
        guest.register(cx, "guest.card", &[], |_, _, _, cx| {
            cx.new(|_| gpui::Empty).into()
        });
        host.place_root(cx, "root", "yard.row");
        host.place(cx, "side", "tour.card", "root", "children");
        host.place(cx, "wrap", "yard.column", "root", "children");
        host.place(cx, "main", "yard.row", "wrap", "children");
        host.place(cx, "editor", "tour.editor", "main", "children");
        host.place(cx, "notes", "tour.card", "main", "children");
        (host, guest)
    });
    (host, guest, told, shown)
}

#[gpui::test]
fn hiding_and_removing_a_required_node_are_refused_and_change_nothing(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let (host, _guest, _told, shown) = setup(&mut app);
        let window = open_and_draw(&mut app, &shown);
        assert_eq!(*shown.borrow(), ["side", "editor", "notes"]);
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "editor", true);
                host.remove(window, cx, "editor");
            })
            .unwrap();
        draw(window, &mut app, &shown);
        // Both are refused with an INFO: the tree is unchanged and nothing was
        // recorded in the user layer.
        assert_eq!(*shown.borrow(), ["side", "editor", "notes"]);
        assert!(
            !gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::is_hidden(
                    window, cx, "editor"
                ))
                .unwrap()
        );
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            0
        );
        let lines = collect_lines(trace);
        for (op, words) in [
            ("hide", "editor cannot be hidden: it is required"),
            ("remove", "editor cannot be removed: it is required"),
        ] {
            let group = format!("layout-op extension=tour node=editor op={op}: INFO");
            assert!(
                lines
                    .iter()
                    .any(|line| line.starts_with(&group) && line.contains(words)),
                "missing the refused {op} in {lines:#?}"
            );
        }
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

#[gpui::test]
fn hiding_and_removing_ancestors_of_a_required_node_are_refused_naming_it(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let (host, _guest, _told, shown) = setup(&mut app);
        let window = open_and_draw(&mut app, &shown);
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "main", true);
                host.remove(window, cx, "main");
                host.set_hidden(window, cx, "wrap", true);
                host.remove(window, cx, "wrap");
            })
            .unwrap();
        draw(window, &mut app, &shown);
        assert_eq!(*shown.borrow(), ["side", "editor", "notes"]);
        for node in ["main", "wrap"] {
            assert!(
                !gpui::AnyWindowHandle::from(window)
                    .update(&mut app, |_, window, cx| shell::is_hidden(window, cx, node))
                    .unwrap(),
                "{node}"
            );
        }
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            0
        );
        let lines = collect_lines(trace);
        for (node, op, words) in [
            (
                "main",
                "hide",
                "main cannot be hidden: it holds the required node editor",
            ),
            (
                "main",
                "remove",
                "main cannot be removed: it holds the required node editor",
            ),
            (
                "wrap",
                "hide",
                "wrap cannot be hidden: it holds the required node editor",
            ),
            (
                "wrap",
                "remove",
                "wrap cannot be removed: it holds the required node editor",
            ),
        ] {
            let group = format!("layout-op extension=tour node={node} op={op}: INFO");
            assert!(
                lines
                    .iter()
                    .any(|line| line.starts_with(&group) && line.contains(words)),
                "missing the refused {op} of {node} in {lines:#?}"
            );
        }
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

#[gpui::test]
fn a_sibling_of_the_required_node_can_be_hidden_and_removed(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let (host, _guest, _told, shown) = setup(&mut app);
        let window = open_and_draw(&mut app, &shown);
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "notes", true)
            })
            .unwrap();
        draw(window, &mut app, &shown);
        assert!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::is_hidden(
                    window, cx, "notes"
                ))
                .unwrap()
        );
        assert_eq!(*shown.borrow(), ["side", "editor"]);
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| host.remove(window, cx, "notes"))
            .unwrap();
        draw(window, &mut app, &shown);
        assert_eq!(*shown.borrow(), ["side", "editor"]);
        // The sibling is removed, not just hidden: a show is refused and nothing
        // comes back.
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "notes", false)
            })
            .unwrap();
        draw(window, &mut app, &shown);
        assert_eq!(*shown.borrow(), ["side", "editor"]);
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            2
        );
        assert!(
            !gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::is_hidden(
                    window, cx, "editor"
                ))
                .unwrap()
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

#[gpui::test]
fn the_required_node_can_be_moved_zoomed_and_have_its_props_set(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let (host, _guest, told, shown) = setup(&mut app);
        let window = open_and_draw(&mut app, &shown);
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.move_node(window, cx, "editor", "root", "children", 0);
                host.set_props(window, cx, "editor", json!({"tint": "warning"}));
            })
            .unwrap();
        draw(window, &mut app, &shown);
        assert_eq!(*shown.borrow(), ["editor", "side", "notes"]);
        assert_eq!(
            *told.borrow(),
            [(
                "editor".to_string(),
                CardProps {
                    tint: "warning".into()
                }
            )]
        );
        // The required node can also be zoomed: it fills the body alone.
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.set_zoomed(window, cx, "editor")
            })
            .unwrap();
        draw(window, &mut app, &shown);
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::zoomed(window, cx))
                .unwrap()
                .as_deref(),
            Some("editor")
        );
        assert_eq!(*shown.borrow(), ["editor"]);
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            2
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

#[gpui::test]
fn the_hide_action_on_the_focused_required_node_is_refused(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let (_host, _guest, _told, shown) = setup(&mut app);
        let window = open_and_draw(&mut app, &shown);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
        let card = visual
            .debug_bounds("CARD-editor")
            .expect("editor's card draws");
        visual.simulate_click(card.center(), gpui::Modifiers::default());
        draw(window, &mut app, &shown);
        assert_eq!(focused(&mut visual).as_deref(), Some("editor"));
        // `yard::Hide` has no default key; it is dispatched on the focus.
        visual.dispatch_action(Hide);
        draw(window, &mut app, &shown);
        assert_eq!(*shown.borrow(), ["side", "editor", "notes"]);
        assert!(!visual.update(|window, cx| shell::is_hidden(window, cx, "editor")));
        assert_eq!(focused(&mut visual).as_deref(), Some("editor"));
        assert_eq!(
            visual.update(|window, cx| shell::user_layer_len(window, cx)),
            0
        );
        let lines = collect_lines(trace);
        assert!(
            lines.iter().any(|line| line
                .starts_with("layout-op extension=yard node=editor op=hide: INFO")
                && line.contains("editor cannot be hidden: it is required")),
            "missing the refused Hide action in {lines:#?}"
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

#[gpui::test]
fn a_saved_hide_of_a_required_node_is_skipped_at_restore(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let layout_path = temp.path().join("layout.json");
    fs::write(
        &layout_path,
        r#"{"version": 1, "operations": [
            {"op": "hide", "node": "editor"},
            {"op": "remove", "node": "main"},
            {"op": "hide", "node": "side"}
        ]}"#,
    )
    .unwrap();
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        app.update(|cx| shell::set_layout_file(cx, layout_path.clone()));
        let (_host, _guest, _told, shown) = setup(&mut app);
        let window = open_and_draw(&mut app, &shown);
        // The required node's hide and its ancestor's remove are skipped; the
        // next operation is still applied.
        assert!(
            !gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::is_hidden(
                    window, cx, "editor"
                ))
                .unwrap()
        );
        assert!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::is_hidden(
                    window, cx, "side"
                ))
                .unwrap()
        );
        assert_eq!(*shown.borrow(), ["editor", "notes"]);
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            1
        );
        let lines = collect_lines(trace);
        for skipped in [
            "node=editor op=hide reason=editor cannot be hidden: it is required",
            "node=main op=remove reason=main cannot be removed: it holds the required node editor",
        ] {
            assert!(
                lines.iter().any(
                    |line| line.starts_with("layout-restore file=layout.json: INFO")
                        && line.contains("skipped")
                        && line.contains(skipped)
                ),
                "missing {skipped} in {lines:#?}"
            );
        }
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

#[gpui::test]
fn require_before_and_after_register_both_work(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let (host, _guest, told, shown) = setup(&mut app);
        app.update(|cx| {
            let shown = shown.clone();
            let told = told.clone();
            let late_shown = shown.clone();
            let late_told = told.clone();
            // tour.early is declared required before it is registered.
            host.require(cx, "tour.early");
            host.register(cx, "tour.early", &[], move |node, _, _, cx| {
                cx.new(|_| Card {
                    node: node.to_string(),
                    shown: shown.clone(),
                    told: told.clone(),
                })
                .into()
            });
            // tour.late is declared required after it is registered.
            host.register(cx, "tour.late", &[], move |node, _, _, cx| {
                cx.new(|_| Card {
                    node: node.to_string(),
                    shown: late_shown.clone(),
                    told: late_told.clone(),
                })
                .into()
            });
            host.require(cx, "tour.late");
            host.place(cx, "early", "tour.early", "root", "children");
            host.place(cx, "late", "tour.late", "root", "children");
        });
        let window = open_and_draw(&mut app, &shown);
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "early", true);
                host.set_hidden(window, cx, "late", true);
            })
            .unwrap();
        draw(window, &mut app, &shown);
        assert_eq!(
            *shown.borrow(),
            ["side", "editor", "notes", "early", "late"]
        );
        for node in ["early", "late"] {
            assert!(
                !gpui::AnyWindowHandle::from(window)
                    .update(&mut app, |_, window, cx| shell::is_hidden(window, cx, node))
                    .unwrap(),
                "{node}"
            );
        }
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

#[gpui::test]
fn require_is_refused_for_another_extensions_component_an_invalid_id_and_a_second_time(
    cx: &mut TestAppContext,
) {
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let (host, _guest, _told, shown) = setup(&mut app);
        app.update(|cx| {
            host.require(cx, "bad component");
            host.require(cx, "guest.card");
            // tour.editor was declared required in the setup; a second time refuses.
            host.require(cx, "tour.editor");
        });
        let errors = errors(trace);
        assert_eq!(errors.len(), 3, "{errors:?}");
        for component in ["bad component", "guest.card", "tour.editor"] {
            assert!(
                errors.iter().any(|message| message.contains(component)),
                "missing an ERROR for {component} in {errors:?}"
            );
        }
        // The declaration that stands still protects its nodes.
        let window = open_and_draw(&mut app, &shown);
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "editor", true)
            })
            .unwrap();
        draw(window, &mut app, &shown);
        assert!(
            !gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::is_hidden(
                    window, cx, "editor"
                ))
                .unwrap()
        );
        assert_eq!(*shown.borrow(), ["side", "editor", "notes"]);
    });
}
