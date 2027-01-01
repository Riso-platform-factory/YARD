use gpui::{AppContext, InteractiveElement, IntoElement, Styled, TestAppContext, px};
use serde_json::json;
use std::{cell::RefCell, collections::BTreeMap, fs, path::Path, rc::Rc, time::Duration};
use yard_log_capture::Trace;
use yard_shell as shell;

yard_log_capture::install_before_main!();

fn errors(trace: &Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| {
            record.level == log::Level::Error
                && (record.target.starts_with("yard_shell")
                    || record.target.starts_with("yard_state")
                    || record.target.starts_with("yard_paths"))
        })
        .map(|record| record.message)
        .collect()
}

fn state_saves(trace: &Trace) -> usize {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.name.starts_with("state-save"))
        .count()
}

fn captured(cx: &mut TestAppContext, test: impl FnOnce(&mut TestAppContext, &Trace)) {
    yard_log_capture::capture_logs(|trace| test(cx, trace));
}

// A card fills the zone its container gives it and is found as `CARD-<node>`;
// its `count` is the state it gives the shell as JSON and takes back.
struct Card {
    node: String,
    count: u64,
}

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full()
    }
}

impl shell::NodeState for Card {
    fn save_state(&self, _: &gpui::App) -> serde_json::Value {
        json!({"count": self.count})
    }
    fn restore_state(
        &mut self,
        state: serde_json::Value,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) {
        if let Some(count) = state.get("count").and_then(serde_json::Value::as_u64) {
            self.count = count;
        }
    }
}

// The view each node's card got in each window: window ID, then node ID.
type Views = Rc<RefCell<BTreeMap<u64, BTreeMap<String, gpui::WeakEntity<Card>>>>>;

// `host` registers `tour.card` with its state, and places the default
// `yard.row` of three cards.
fn extension(app: &mut TestAppContext) -> (shell::Extension, Views) {
    let views = Views::default();
    let host = app.update(|cx| {
        yard_ui::init(cx);
        let host = shell::Extension::new(cx, "tour").unwrap();
        let created = views.clone();
        host.register(cx, "tour.card", &[], move |node, _, window, cx| {
            let window_id = window.window_handle().window_id().as_u64();
            let card = cx.new(|_| Card {
                node: node.to_string(),
                count: 0,
            });
            created
                .borrow_mut()
                .entry(window_id)
                .or_default()
                .insert(node.to_string(), card.downgrade());
            card.into()
        });
        host.register_state::<Card>(cx, "tour.card");
        host.place_root(cx, "root", "yard.row");
        for node in ["a", "b", "c"] {
            host.place(cx, node, "tour.card", "root", "children");
        }
        host
    });
    (host, views)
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

fn window_id(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext) -> u64 {
    window
        .update(app, |_, window, _| {
            window.window_handle().window_id().as_u64()
        })
        .unwrap()
}

fn card(views: &Views, window: u64, node: &str) -> gpui::Entity<Card> {
    views.borrow()[&window][node]
        .upgrade()
        .unwrap_or_else(|| panic!("{node} has a view in window {window}"))
}

fn count(views: &Views, app: &mut TestAppContext, window: u64, node: &str) -> u64 {
    let card = card(views, window, node);
    app.update(|cx| card.read(cx).count)
}

// A change as the card makes one: the state moves, and the component says it
// changed.
fn change(views: &Views, app: &mut TestAppContext, window: u64, node: &str, count: u64) {
    let card = card(views, window, node);
    app.update(|cx| {
        card.update(cx, |card, _| card.count = count);
        shell::state_changed(cx);
    });
}

// The changes made so far reach the state file: deferred work runs, the
// 300 ms wait of a save passes, and the write itself finishes.
fn settle(app: &mut TestAppContext) {
    app.run_until_parked();
    app.executor().advance_clock(Duration::from_millis(400));
    app.run_until_parked();
}

fn saved_count(file: &Path, node: &str) -> u64 {
    let json: serde_json::Value = serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap();
    json["windows"][0][node]["state"]["count"]
        .as_u64()
        .unwrap_or_else(|| panic!("no count for {node} in {json}"))
}

// Ten changes 10 ms apart are one burst: the file is written once, when no
// change has come for 300 ms, and holds the last count.
#[gpui::test]
fn ten_changes_ten_ms_apart_write_the_file_once(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("state.json");
        let mut app = cx.new_app();
        let (_host, views) = extension(&mut app);
        app.update(|cx| shell::set_state_file(cx, file.clone()));
        let window = open_and_draw(&mut app);
        let id = window_id(window, &mut app);

        for count in 1..=10u64 {
            change(&views, &mut app, id, "a", count);
            if count < 10 {
                app.executor().advance_clock(Duration::from_millis(10));
            }
        }
        assert!(
            !file.exists(),
            "a burst of ten changes wrote before its last change"
        );

        app.executor().advance_clock(Duration::from_millis(299));
        app.run_until_parked();
        assert!(
            !file.exists(),
            "the save did not wait until no change had come for 300 ms"
        );

        app.executor().advance_clock(Duration::from_millis(10));
        app.run_until_parked();
        assert_eq!(saved_count(&file, "a"), 10);
        assert_eq!(
            state_saves(trace),
            1,
            "a burst of ten changes wrote the file more than once"
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// A steady stream of changes still saves: about every 2 s, never more
// often, and the wait after the stream holds the last count.
#[gpui::test]
fn a_steady_stream_of_changes_saves_about_every_2_s(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("state.json");
        let mut app = cx.new_app();
        let (_host, views) = extension(&mut app);
        app.update(|cx| shell::set_state_file(cx, file.clone()));
        let window = open_and_draw(&mut app);
        let id = window_id(window, &mut app);

        for count in 1..=50u64 {
            change(&views, &mut app, id, "a", count);
            app.executor().advance_clock(Duration::from_millis(100));
            if count == 25 {
                assert!(
                    file.exists(),
                    "no save had come by 2.5 s into a steady stream"
                );
            }
        }
        let saves = state_saves(trace);
        assert!(
            (2..=3).contains(&saves),
            "5 s of changes every 100 ms wrote {saves} times, not about every 2 s"
        );

        settle(&mut app);
        assert_eq!(saved_count(&file, "a"), 50);
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// The file written after the wait holds the latest states, and a new run
// from it gives them back — without the first run having quit.
#[gpui::test]
fn the_wait_writes_states_a_new_run_gives_back(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("state.json");
        let mut app = cx.new_app();
        let (_host, views) = extension(&mut app);
        app.update(|cx| shell::set_state_file(cx, file.clone()));
        let window = open_and_draw(&mut app);
        let id = window_id(window, &mut app);
        change(&views, &mut app, id, "a", 7);
        change(&views, &mut app, id, "b", 4);
        settle(&mut app);
        assert_eq!(saved_count(&file, "a"), 7);
        assert_eq!(saved_count(&file, "b"), 4);

        let mut restart = cx.new_app();
        let (_host, views) = extension(&mut restart);
        restart.update(|cx| shell::set_state_file(cx, file.clone()));
        let window = open_and_draw(&mut restart);
        let id = window_id(window, &mut restart);
        assert_eq!(count(&views, &mut restart, id, "a"), 7);
        assert_eq!(count(&views, &mut restart, id, "b"), 4);
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// A change while a save is being written leads to one more save after it,
// holding the newer state. The scheduler's steps run one at a time, and the
// clock moves to each timer as they run dry, so the change lands while the
// save's group is open and its write is still queued on the scheduler.
#[gpui::test]
fn a_change_while_a_save_is_written_leads_to_one_more_save(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("state.json");
        let mut app = cx.new_app();
        let (_host, views) = extension(&mut app);
        app.update(|cx| shell::set_state_file(cx, file.clone()));
        let window = open_and_draw(&mut app);
        let id = window_id(window, &mut app);

        change(&views, &mut app, id, "a", 1);
        app.run_until_parked();
        let mut ticks = 0;
        while state_saves(trace) == 0 && ticks < 50 {
            if !app.executor().tick()
                && !app
                    .executor()
                    .dispatcher()
                    .as_test()
                    .unwrap()
                    .advance_clock_to_next_timer()
            {
                break;
            }
            ticks += 1;
        }
        assert!(state_saves(trace) >= 1, "the save never started");
        // The write is on the scheduler, not yet run: the save is being
        // written.
        change(&views, &mut app, id, "a", 2);
        settle(&mut app);

        assert_eq!(
            state_saves(trace),
            2,
            "a change while the save was being written led to no more save"
        );
        assert_eq!(
            saved_count(&file, "a"),
            2,
            "the newer state did not reach the file"
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// Quitting with a save waiting writes the file once: the wait is cancelled
// and the quit's own write holds the states as they were at the quit.
#[gpui::test]
fn quitting_with_a_save_waiting_writes_the_file_once(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("state.json");
        let mut app = cx.new_app();
        let (_host, views) = extension(&mut app);
        app.update(|cx| shell::set_state_file(cx, file.clone()));
        let window = open_and_draw(&mut app);
        let id = window_id(window, &mut app);
        change(&views, &mut app, id, "a", 5);

        app.quit();
        app.run_until_parked();

        assert_eq!(saved_count(&file, "a"), 5);
        assert_eq!(
            state_saves(trace),
            1,
            "quitting with a save waiting wrote the file more than once"
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}
