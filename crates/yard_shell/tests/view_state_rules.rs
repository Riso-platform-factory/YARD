#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{AppContext, InteractiveElement, IntoElement, SharedString, Styled, TestAppContext, px};
use serde_json::json;
use std::{collections::BTreeSet, fs, path::Path, sync::Mutex, time::Duration};
use yard_layout::NodeId;
use yard_log_capture::Trace;
use yard_shell as shell;

yard_log_capture::install_before_main!();

// The cards that say they are empty.
static EMPTY: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

fn warnings(trace: &Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| {
            record.target.starts_with("yard_shell") && record.level <= log::Level::Warn
        })
        .map(|record| format!("{} {}", record.level, record.message))
        .collect()
}

fn set_empty(node: &str, empty: bool) {
    let mut set = EMPTY.lock().unwrap_or_else(|error| error.into_inner());
    if empty {
        set.insert(node.to_string());
    } else {
        set.remove(node);
    }
}

fn trace_lines(trace: &Trace) -> Vec<String> {
    trace
        .lines()
        .into_iter()
        .filter(|line| line.target.starts_with("yard_shell"))
        .map(|line| {
            let mut out = format!("{}", line.level);
            if !line.message.is_empty() {
                out.push_str(&format!(
                    " message={}",
                    trace_text::Quotes::StripAll.apply(&line.message)
                ));
            }
            for (k, v) in &line.fields {
                out.push(' ');
                out.push_str(&trace_text::format_field(
                    k,
                    v,
                    trace_text::FieldFormat::STRIP_ALL,
                ));
            }
            out
        })
        .collect()
}

fn state_saves(trace: &Trace) -> usize {
    trace
        .groups()
        .iter()
        .filter(|group| group.name == "state-save")
        .count()
}

fn captured(cx: &mut TestAppContext, test: impl FnOnce(&mut TestAppContext, &Trace)) {
    yard_log_capture::capture_logs(|trace| {
        EMPTY
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clear();
        test(cx, trace);
    });
}

struct Card {
    node: String,
}

impl shell::Emptiable for Card {
    fn is_empty(&self, _: &gpui::App) -> bool {
        EMPTY
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .contains(&self.node)
    }
}

// The names an item tabs container shows one tab for each.
struct Names(Vec<SharedString>);

impl shell::Items for Names {
    fn items(&self) -> Vec<SharedString> {
        self.0.clone()
    }
}

impl shell::ItemTabs for Names {
    fn close_item(&mut self, _: &SharedString, _: &mut gpui::Window, _: &mut gpui::Context<Self>) {}
    fn new_item(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) {}
}

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full()
    }
}

// `tour.card` and a row of `a` and the `right` container, of `container`,
// over `b`, `c`, `d`; the state file is set.
fn extension(app: &mut TestAppContext, container: &str, file: &Path) -> shell::Extension {
    app.update(|cx| {
        yard_ui::init(cx);
        let host = shell::Extension::new(cx, "tour").unwrap();
        host.register(cx, "tour.card", &[], |node, _, _, cx| {
            cx.new(|_| Card {
                node: node.to_string(),
            })
            .into()
        });
        host.register_empty::<Card>(cx, "tour.card");
        host.place_root(cx, "root", "yard.row");
        host.place(cx, "a", "tour.card", "root", "children");
        host.place(cx, "right", container, "root", "children");
        for node in ["b", "c", "d"] {
            host.place(cx, node, "tour.card", "right", "children");
        }
        shell::set_state_file(cx, file.to_path_buf());
        host
    })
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

fn settle(app: &mut TestAppContext) {
    app.run_until_parked();
    app.executor().advance_clock(Duration::from_millis(400));
    app.run_until_parked();
}

fn click(visual: &mut gpui::VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} has bounds"));
    visual.simulate_click(bounds.center(), gpui::Modifiers::default());
}

fn id(value: &str) -> NodeId {
    NodeId::parse(value).unwrap()
}

fn saved_view_state(file: &Path) -> serde_json::Value {
    let text = fs::read_to_string(file).unwrap();
    serde_json::from_str::<serde_json::Value>(&text).unwrap()["windows"][0].clone()
}

fn write_state(file: &Path, window: serde_json::Value) {
    fs::write(file, json!({"version": 1, "windows": [window]}).to_string()).unwrap();
}

// A named layout switch clears the given zoom, and the tabs containers it
// creates again start from their defaults: the saved tab is given once.
#[gpui::test]
fn a_named_layout_switch_clears_the_zoom_and_tabs_start_from_defaults(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("state.json");
        write_state(
            &file,
            json!({
                "right": {"component": "yard.tabs", "state": {"selected": "d"}},
                "window": {"component": "yard.window", "state": {"zoomed": "a"}},
            }),
        );
        let mut app = cx.new_app();
        let host = extension(&mut app, "yard.tabs", &file);
        // `tour.other` has no `right`: switching back creates it again.
        app.update(|cx| host.named_layout(cx, "tour.other", |layout| layout.remove("right")));
        let window = open_and_draw(&mut app);
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::selected_tab(
                    window, cx, "right"
                ))
                .unwrap(),
            Some(id("d"))
        );
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::zoomed(window, cx))
                .unwrap()
                .as_deref(),
            Some("a")
        );

        window
            .update(&mut app, |_, window, cx| {
                host.show_layout(window, cx, "tour.other")
            })
            .unwrap();
        draw(window, &mut app);
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::zoomed(window, cx))
                .unwrap(),
            None
        );
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::selected_tab(
                    window, cx, "right"
                ))
                .unwrap(),
            None
        );
        window
            .update(&mut app, |_, window, cx| {
                host.show_layout(window, cx, "yard.default")
            })
            .unwrap();
        draw(window, &mut app);
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::zoomed(window, cx))
                .unwrap(),
            None
        );
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::selected_tab(
                    window, cx, "right"
                ))
                .unwrap(),
            Some(id("b")),
            "the recreated tabs container did not start from its default"
        );
        let lines = trace_lines(trace);
        let given = lines
            .iter()
            .filter(|line| line.contains("tab given"))
            .count();
        assert_eq!(given, 1, "{lines:#?}");
        app.quit();
        app.run_until_parked();
        let saved = saved_view_state(&file);
        assert_eq!(saved["right"]["state"], json!({"selected": "b"}), "{saved}");
        assert_eq!(saved["window"]["state"], json!({"zoomed": null}), "{saved}");
    });
}

// A tabs container removed during the run drops its saved selection: the
// next save has no entry for it.
#[gpui::test]
fn a_removed_tabs_container_drops_its_saved_selection(cx: &mut TestAppContext) {
    captured(cx, |cx, _| {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("state.json");
        let mut app = cx.new_app();
        let host = extension(&mut app, "yard.tabs", &file);
        let window = open_and_draw(&mut app);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
        click(&mut visual, "TAB-d");
        draw(window, &mut app);
        settle(&mut app);
        assert_eq!(
            saved_view_state(&file)["right"]["state"],
            json!({"selected": "d"})
        );

        visual.update(|window, cx| host.remove(window, cx, "right"));
        draw(window, &mut app);
        app.quit();
        app.run_until_parked();
        let saved = saved_view_state(&file);
        assert!(saved.get("right").is_none(), "{saved}");
        assert_eq!(saved["window"]["component"], "yard.window", "{saved}");
    });
}

// A saved `yard.tabs` state given to a node that is now of another
// component is skipped, with feature 1's `state skipped`.
#[gpui::test]
fn a_saved_tab_for_a_node_of_another_component_is_skipped(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("state.json");
        write_state(
            &file,
            json!({"right": {"component": "yard.tabs", "state": {"selected": "d"}}}),
        );
        let mut app = cx.new_app();
        let _host = extension(&mut app, "yard.column", &file);
        let _window = open_and_draw(&mut app);
        let lines = trace_lines(trace);
        assert!(
            lines.iter().any(|line| {
                line.starts_with("DEBUG")
                    && line.contains("state skipped")
                    && line.contains("node=right")
                    && line.contains("saved=yard.tabs")
                    && line.contains("component=yard.column")
            }),
            "{lines:#?}"
        );
        assert!(
            !lines
                .iter()
                .any(|line| line.contains("tab given") || line.contains("saved tab has no tab")),
            "{lines:#?}"
        );
        assert!(
            !lines
                .iter()
                .any(|line| line.starts_with("WARN") || line.starts_with("ERROR")),
            "{lines:#?}"
        );
    });
}

// Clicking the tab that is already selected changes nothing, and saves
// nothing.
#[gpui::test]
fn clicking_the_selected_tab_does_not_save(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("state.json");
        let mut app = cx.new_app();
        let _host = extension(&mut app, "yard.tabs", &file);
        let window = open_and_draw(&mut app);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
        settle(&mut app);
        let saves = state_saves(trace);

        click(&mut visual, "TAB-b");
        draw(window, &mut app);
        settle(&mut app);
        assert_eq!(
            visual.update(|window, cx| shell::selected_tab(window, cx, "right")),
            Some(id("b"))
        );
        assert_eq!(state_saves(trace), saves, "the selected tab's click saved");

        click(&mut visual, "TAB-c");
        draw(window, &mut app);
        settle(&mut app);
        assert_eq!(
            state_saves(trace),
            saves + 1,
            "a new selection did not save"
        );
        app.quit();
        app.run_until_parked();
    });
}

// An item tab's selection is saved as its copy's ID, `template@key`, and
// given back at the next run, once the copies exist, without a warning.
#[gpui::test]
fn a_selected_item_tab_is_selected_again_at_the_next_run(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("state.json");
        let items = |app: &mut TestAppContext| {
            app.update(|cx| {
                yard_ui::init(cx);
                let host = shell::Extension::new(cx, "tour").unwrap();
                let names = cx.new(|_| Names(vec!["ada".into(), "bob".into(), "cy".into()]));
                host.provide_window(cx, names);
                host.register(cx, "tour.card", &[], |node, _, _, cx| {
                    cx.new(|_| Card {
                        node: node.to_string(),
                    })
                    .into()
                });
                host.place_root(cx, "root", "yard.row");
                host.place(cx, "tabs", "yard.tabs", "root", "children");
                host.item_tabs::<Names>(cx, "tabs");
                host.place(cx, "name", "tour.card", "tabs", "children");
                shell::set_state_file(cx, file.clone());
            })
        };
        let selected = |window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext| {
            gpui::AnyWindowHandle::from(window)
                .update(app, |_, window, cx| {
                    shell::selected_tab(window, cx, "tabs").map(|node| node.to_string())
                })
                .unwrap()
        };

        let mut app = cx.new_app();
        items(&mut app);
        let window = open_and_draw(&mut app);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
        click(&mut visual, "TAB-name@bob");
        draw(window, &mut app);
        assert_eq!(selected(window, &mut app).as_deref(), Some("name@bob"));
        app.quit();
        app.run_until_parked();
        assert_eq!(
            saved_view_state(&file)["tabs"]["state"],
            json!({"selected": "name@bob"})
        );

        let mut restart = cx.new_app();
        items(&mut restart);
        let _window = open_and_draw(&mut restart);
        assert_eq!(selected(window, &mut restart).as_deref(), Some("name@bob"));
        let lines = trace_lines(trace);
        assert!(
            lines
                .iter()
                .any(|line| line.contains("tab given") && line.contains("tab=name@bob")),
            "{lines:#?}"
        );
        let warns = warnings(trace);
        assert!(warns.is_empty(), "{warns:?}");
    });
}

// A saved tab that has no tab when the window's views are created waits
// for its container's first layout, here held off by a zoom: until then
// `selected_tab` gives what is selected and a save keeps the saved tab; the
// layout then gives it, once.
#[gpui::test]
fn a_saved_tab_with_no_tab_at_start_waits_for_the_first_layout(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("state.json");
        write_state(
            &file,
            json!({
                "right": {"component": "yard.tabs", "state": {"selected": "d"}},
                "window": {"component": "yard.window", "state": {"zoomed": "a"}},
            }),
        );
        set_empty("d", true);
        let mut app = cx.new_app();
        let host = extension(&mut app, "yard.tabs", &file);
        let window = open_and_draw(&mut app);
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::zoomed(window, cx))
                .unwrap()
                .as_deref(),
            Some("a")
        );
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::selected_tab(
                    window, cx, "right"
                ))
                .unwrap(),
            Some(id("b")),
            "the waiting tab is not what is selected"
        );
        app.update(shell::state_changed);
        settle(&mut app);
        assert_eq!(
            saved_view_state(&file)["right"]["state"],
            json!({"selected": "d"}),
            "a save while the tab waits must keep it"
        );

        set_empty("d", false);
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| host.zoom_out(window, cx))
            .unwrap();
        draw(window, &mut app);
        draw(window, &mut app);
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::selected_tab(
                    window, cx, "right"
                ))
                .unwrap(),
            Some(id("d"))
        );
        let lines = trace_lines(trace);
        let decisions = lines
            .iter()
            .filter(|line| line.contains("tab given") || line.contains("saved tab has no tab"))
            .collect::<Vec<_>>();
        assert_eq!(decisions.len(), 1, "{lines:#?}");
        assert!(decisions[0].contains("tab given"), "{lines:#?}");
        let warns = warnings(trace);
        assert!(warns.is_empty(), "{warns:?}");
    });
}

// A named layout switch that clears a zoom saves it after the wait, so the
// file does not keep the old zoom.
#[gpui::test]
fn a_layout_switch_that_clears_the_zoom_saves(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("state.json");
        let mut app = cx.new_app();
        let host = extension(&mut app, "yard.tabs", &file);
        app.update(|cx| host.named_layout(cx, "tour.other", |_| ()));
        let window = open_and_draw(&mut app);
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| host.set_zoomed(window, cx, "a"))
            .unwrap();
        settle(&mut app);
        assert_eq!(
            saved_view_state(&file)["window"]["state"],
            json!({"zoomed": "a"})
        );
        let saves = state_saves(trace);
        window
            .update(&mut app, |_, window, cx| {
                host.show_layout(window, cx, "tour.other")
            })
            .unwrap();
        settle(&mut app);
        assert_eq!(state_saves(trace), saves + 1);
        assert_eq!(
            saved_view_state(&file)["window"]["state"],
            json!({"zoomed": null})
        );
    });
}

// Zooming the node already zoomed changes nothing, and saves nothing.
#[gpui::test]
fn zooming_the_zoomed_node_again_does_not_save(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("state.json");
        let mut app = cx.new_app();
        let host = extension(&mut app, "yard.tabs", &file);
        let window = open_and_draw(&mut app);
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| host.set_zoomed(window, cx, "a"))
            .unwrap();
        settle(&mut app);
        let saves = state_saves(trace);
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| host.set_zoomed(window, cx, "a"))
            .unwrap();
        settle(&mut app);
        assert_eq!(state_saves(trace), saves, "zooming the zoomed node saved");
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| host.set_zoomed(window, cx, "b"))
            .unwrap();
        settle(&mut app);
        assert_eq!(state_saves(trace), saves + 1, "a new zoom did not save");
    });
}

fn draw_without_refresh(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            let _ = window.draw(cx);
        })
        .unwrap();
}

// Resetting with no layout change clears zoom, redraws the whole layout
// without a forced refresh, and writes no zoom to `state.json`.
#[gpui::test]
fn a_reset_with_no_layout_change_clears_the_zoom_and_saves_it(cx: &mut TestAppContext) {
    captured(cx, |cx, _| {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("state.json");
        let mut app = cx.new_app();
        let host = extension(&mut app, "yard.tabs", &file);
        let window = open_and_draw(&mut app);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);

        visual.update(|window, cx| host.set_zoomed(window, cx, "a"));
        draw_without_refresh(window, &mut app);
        settle(&mut app);
        assert!(visual.debug_bounds("CARD-a").is_some());
        assert!(visual.debug_bounds("CARD-b").is_none());
        assert_eq!(
            saved_view_state(&file)["window"]["state"],
            json!({"zoomed": "a"})
        );
        assert_eq!(
            visual.update(|window, cx| shell::user_layer_len(window, cx)),
            0
        );

        window
            .update(&mut app, |_, window, cx| host.reset_layout(window, cx))
            .unwrap();
        assert_eq!(visual.update(|window, cx| shell::zoomed(window, cx)), None);
        draw_without_refresh(window, &mut app);
        assert!(visual.debug_bounds("CARD-a").is_some());
        assert!(
            visual.debug_bounds("CARD-b").is_some(),
            "reset must redraw the whole layout without a forced refresh"
        );
        settle(&mut app);
        assert_eq!(
            saved_view_state(&file)["window"]["state"],
            json!({"zoomed": null})
        );
    });
}

// Resetting when neither the layout nor the zoom needs clearing saves nothing.
#[gpui::test]
fn a_reset_with_nothing_to_clear_saves_nothing(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("state.json");
        let mut app = cx.new_app();
        let host = extension(&mut app, "yard.tabs", &file);
        let window = open_and_draw(&mut app);
        settle(&mut app);
        let saves = state_saves(trace);

        window
            .update(&mut app, |_, window, cx| host.reset_layout(window, cx))
            .unwrap();
        settle(&mut app);
        assert_eq!(state_saves(trace), saves, "an empty reset must not save");
    });
}

// The same reset behavior holds on a named layout.
#[gpui::test]
fn a_reset_with_no_layout_change_clears_the_zoom_on_a_named_layout(cx: &mut TestAppContext) {
    captured(cx, |cx, _| {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("state.json");
        let mut app = cx.new_app();
        let host = extension(&mut app, "yard.tabs", &file);
        app.update(|cx| host.named_layout(cx, "tour.other", |_| ()));
        let window = open_and_draw(&mut app);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);

        window
            .update(&mut app, |_, window, cx| {
                host.show_layout(window, cx, "tour.other")
            })
            .unwrap();
        draw_without_refresh(window, &mut app);
        visual.update(|window, cx| host.set_zoomed(window, cx, "a"));
        draw_without_refresh(window, &mut app);
        settle(&mut app);
        assert_eq!(
            saved_view_state(&file)["window"]["state"],
            json!({"zoomed": "a"})
        );
        assert_eq!(
            visual.update(|window, cx| shell::user_layer_len(window, cx)),
            0
        );

        window
            .update(&mut app, |_, window, cx| host.reset_layout(window, cx))
            .unwrap();
        assert_eq!(visual.update(|window, cx| shell::zoomed(window, cx)), None);
        draw_without_refresh(window, &mut app);
        assert!(visual.debug_bounds("CARD-a").is_some());
        assert!(
            visual.debug_bounds("CARD-b").is_some(),
            "reset on a named layout must redraw the whole layout without a forced refresh"
        );
        settle(&mut app);
        assert_eq!(
            saved_view_state(&file)["window"]["state"],
            json!({"zoomed": null})
        );
    });
}

// On a named layout with no user layer and no zoom, reset saves nothing.
#[gpui::test]
fn a_reset_with_nothing_to_clear_on_a_named_layout_saves_nothing(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("state.json");
        let mut app = cx.new_app();
        let host = extension(&mut app, "yard.tabs", &file);
        app.update(|cx| host.named_layout(cx, "tour.other", |_| ()));
        let window = open_and_draw(&mut app);
        window
            .update(&mut app, |_, window, cx| {
                host.show_layout(window, cx, "tour.other")
            })
            .unwrap();
        draw_without_refresh(window, &mut app);
        settle(&mut app);
        let saves = state_saves(trace);

        window
            .update(&mut app, |_, window, cx| host.reset_layout(window, cx))
            .unwrap();
        settle(&mut app);
        assert_eq!(
            state_saves(trace),
            saves,
            "an empty reset on a named layout must not save"
        );
    });
}
