//! S19: a refused saved window must not prevent startup or destroy its session.

#[allow(dead_code)]
#[path = "support/keyboard_layout_trace.rs"]
mod capture;
#[allow(dead_code)]
#[path = "support/window_sizes.rs"]
mod support;

use gpui::{App, AppContext as _, DisplayId, IntoElement, TestAppContext, WindowBounds};
use serde_json::{Value, json};
use std::{cell::RefCell, fs, rc::Rc, sync::Mutex, time::Duration};
use support::{Fixture, application, bounds, dimensions, rect, save_window, saved_rect};
use yard_shell::NodeState;

type Placement = (Option<WindowBounds>, Option<DisplayId>);
type Placements = Rc<RefCell<Vec<Placement>>>;
type Diagnostic = (log::Level, String);

const FALLBACK_WARNING: &str = "a saved window could not be opened; opened with default bounds";
static LOCK: Mutex<()> = Mutex::new(());
static DIAGNOSTICS: Mutex<Vec<Diagnostic>> = Mutex::new(Vec::new());

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&Logger).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct Logger;

impl log::Log for Logger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("yard")
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            DIAGNOSTICS
                .lock()
                .unwrap()
                .push((record.level(), record.args().to_string()));
        }
    }

    fn flush(&self) {}
}

fn settle(cx: &mut TestAppContext) {
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
}

fn run_restore(root: &mut TestAppContext, refuse_all: bool) {
    let _guard = LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
    DIAGNOSTICS.lock().unwrap().clear();
    let fixture = Fixture::new();
    let mut cx = root.new_app();
    let mut baseline = root.new_app();
    let app = application();
    baseline.update(yard_ui::init);
    let pending = baseline.update(|cx| yard_app::open_window(cx, app, None, None));
    baseline.run_until_parked();
    let default = futures::FutureExt::now_or_never(pending).expect("window open completed");
    let default_bounds = bounds(&mut baseline, default);
    let session_file = fixture.paths.session_file();
    let backup = session_file.with_file_name("session.json.failed.bak");
    let observed: Placements = Rc::new(RefCell::new(Vec::new()));
    let original = cx.update(|cx| {
        fixture.init(cx, app);
        let display = cx.primary_display().unwrap().uuid().unwrap().to_string();
        let windows: Vec<_> = [
            saved_rect(71., 83., 731., 541.),
            saved_rect(91., 113., 811., 611.),
        ]
        .into_iter()
        .map(|bounds| {
            json!({
                "display": display,
                "bounds": bounds,
                "layout": "yard.default",
                "layers": {"yard.default": []}
            })
        })
        .collect();
        // Preserve formatting too: re-encoding the parsed value is not a backup.
        let original = format!(
            "  {}\n\n",
            serde_json::to_string_pretty(&json!({
                "version": 1, "windows": windows
            }))
            .unwrap()
        )
        .into_bytes();
        fs::create_dir_all(session_file.parent().unwrap()).unwrap();
        fs::write(&session_file, &original).unwrap();
        // A retry must bypass window.json as well as the saved session placement.
        save_window(
            &fixture.paths.window_file(),
            &display,
            saved_rect(121., 143., 951., 721.),
        );
        let captured = observed.clone();
        yard_app::observe_window_creation(cx, move |options| {
            captured
                .borrow_mut()
                .push((options.window_bounds, options.display_id));
        });
        if refuse_all {
            // Two saved opens and their default retries fail; the fresh fifth
            // attempt succeeds. This hook extends refuse_window_creation.
            yard_app::refuse_window_creations(cx, 4);
        } else {
            yard_app::refuse_window_creation(cx);
        }
        original
    });
    let trace = capture::Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        // Any panic here is an acceptance failure; do not catch it and continue.
        cx.update(|cx| yard_app::open_initial_windows(cx, app, &fixture.paths));
        cx.run_until_parked();
        let windows = cx.windows();
        assert_eq!(windows.len(), if refuse_all { 1 } else { 2 });
        assert_eq!(bounds(&mut cx, windows[0]), default_bounds);
        let placements = observed.borrow();
        assert_eq!(placements.len(), if refuse_all { 5 } else { 3 });
        assert_eq!(
            placements[0].0,
            Some(WindowBounds::Windowed(rect(71., 83., 731., 541.)))
        );
        assert_eq!(placements[1], (None, None), "retry has no saved placement");
        if refuse_all {
            assert_eq!(
                placements[2].0,
                Some(WindowBounds::Windowed(rect(91., 113., 811., 611.)))
            );
            assert_eq!(placements[3], (None, None));
            assert_eq!(placements[4], (None, None));
        } else {
            assert_eq!(bounds(&mut cx, windows[1]), rect(91., 113., 811., 611.));
        }
        drop(placements);

        settle(&mut cx);
        assert_eq!(
            fs::read(&backup).expect("failed session backup exists before save"),
            original
        );
        let saved: Value = serde_json::from_slice(&fs::read(&session_file).unwrap()).unwrap();
        assert_eq!(saved["windows"].as_array().unwrap().len(), windows.len());
        assert_eq!(
            saved["windows"][0]["bounds"],
            saved_rect(
                default_bounds.origin.x.into(),
                default_bounds.origin.y.into(),
                default_bounds.size.width.into(),
                default_bounds.size.height.into()
            )
        );
        assert_eq!(saved["windows"][0]["layout"], "yard.default");
        assert_eq!(saved["windows"][0]["layers"], json!({"yard.default": []}));

        // Move the backup aside: another write, even of identical bytes, is
        // observable without depending on filesystem timestamp resolution.
        let preserved = backup.with_file_name("original-session-preserved.bak");
        fs::rename(&backup, &preserved).unwrap();
        // The last window is the active one, whose bounds are recorded.
        cx.simulate_window_resize(*windows.last().unwrap(), dimensions(677., 477.));
        settle(&mut cx);
        let next: Value = serde_json::from_slice(&fs::read(&session_file).unwrap()).unwrap();
        assert_ne!(saved, next, "a second session save actually ran");
        assert!(
            !backup.exists(),
            "the failed backup is written only once per run"
        );
        assert_eq!(fs::read(&preserved).unwrap(), original);
        cx.quit();
        assert!(
            !backup.exists(),
            "the quit save must not write the backup again"
        );
    });
    if !refuse_all {
        let diagnostics = DIAGNOSTICS.lock().unwrap();
        let warnings: Vec<_> = diagnostics
            .iter()
            .filter(|(_, message)| message.contains(FALLBACK_WARNING))
            .collect();
        assert_eq!(warnings.len(), 1, "{diagnostics:?}");
        assert_eq!(warnings[0], &(log::Level::Warn, FALLBACK_WARNING.into()));
        let captured = trace.0.lock().unwrap();
        let warnings: Vec<_> = captured
            .lines
            .iter()
            .filter(|line| {
                line.fields
                    .get("message")
                    .is_some_and(|message| message == FALLBACK_WARNING)
            })
            .collect();
        assert_eq!(warnings.len(), 1, "{:?}", captured.lines);
        assert_eq!(warnings[0].level, tracing::Level::WARN);
        let fields = &warnings[0].fields;
        assert!(
            fields.keys().all(|key| ![
                "bounds", "display", "path", "file", "width", "height", "x", "y"
            ]
            .contains(&key.as_str())),
            "warning exposes saved geometry or a path: {fields:?}"
        );
        assert!(
            fields
                .values()
                .all(|value| !value.contains(&session_file.display().to_string())
                    && !value.contains("731")
                    && !value.contains("541")),
            "warning exposes saved geometry or a path: {fields:?}"
        );
    }
}

#[gpui::test(iterations = 20)]
fn refused_saved_window_opens_at_defaults_and_preserves_original_session_once(
    cx: &mut TestAppContext,
) {
    run_restore(cx, false);
}

#[gpui::test(iterations = 20)]
fn every_saved_window_and_retry_refused_opens_one_fresh_window_and_preserves_session_once(
    cx: &mut TestAppContext,
) {
    run_restore(cx, true);
}

struct StatefulCard(Value);

impl gpui::Render for StatefulCard {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div()
    }
}

impl NodeState for StatefulCard {
    fn save_state(&self, _: &App) -> Value {
        self.0.clone()
    }

    fn restore_state(&mut self, state: Value, _: &mut gpui::Window, _: &mut gpui::Context<Self>) {
        self.0 = state;
    }
}

#[gpui::test(iterations = 20)]
fn skipped_saved_window_keeps_the_next_windows_node_state(cx: &mut TestAppContext) {
    restore_with_state(cx, RestoreCase::SkipFirst);
}

#[gpui::test]
fn fresh_fallback_ignores_surplus_startup_state(cx: &mut TestAppContext) {
    restore_with_state(cx, RestoreCase::RefuseBoth);
}

#[gpui::test]
fn fresh_fallback_replaces_closed_first_and_refused_second_window(cx: &mut TestAppContext) {
    restore_with_state(cx, RestoreCase::CloseFirst);
}

#[derive(Clone, Copy)]
enum RestoreCase {
    SkipFirst,
    RefuseBoth,
    CloseFirst,
}

fn restore_with_state(cx: &mut TestAppContext, case: RestoreCase) {
    let _guard = LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
    let fixture = Fixture::new();
    let mut cx = cx.new_app();
    let app = application();
    let state_a = json!({"count": 11});
    let state_b = json!({"count": 22});
    let card = Rc::new(RefCell::new(None));
    cx.update(|cx| {
        let display = cx.primary_display().unwrap().uuid().unwrap().to_string();
        let windows: Vec<_> = [
            saved_rect(71., 83., 731., 541.),
            saved_rect(91., 113., 811., 611.),
        ]
        .into_iter()
        .map(|bounds| {
            json!({
                "display": display,
                "bounds": bounds,
                "layout": "yard.default",
                "layers": {"yard.default": []}
            })
        })
        .collect();
        support::write_json(
            &fixture.paths.session_file(),
            json!({"version": 1, "windows": windows}),
        );
        support::write_json(
            &fixture.paths.state_file(),
            json!({
                "version": 1,
                "windows": [
                    {"card": {"component": "size-probe.card", "state": state_a}},
                    {"card": {"component": "size-probe.card", "state": state_b}},
                    {"card": {"component": "size-probe.card", "state": {"count": 33}}}
                ]
            }),
        );
        let extension = fixture.init(cx, app);
        let created = card.clone();
        extension.register(cx, "size-probe.card", &[], move |_, _, _, cx| {
            let entity = cx.new(|_| StatefulCard(Value::Null));
            *created.borrow_mut() = Some(entity.downgrade());
            entity.into()
        });
        extension.register_state::<StatefulCard>(cx, "size-probe.card");
        extension.place_root(cx, "root", "yard.row");
        extension.place(cx, "card", "size-probe.card", "root", "children");
        match case {
            RestoreCase::SkipFirst => yard_app::refuse_window_creations(cx, 2),
            RestoreCase::RefuseBoth => yard_app::refuse_window_creations(cx, 4),
            RestoreCase::CloseFirst => {
                yard_shell::set_last_window_policy(cx, yard_shell::LastWindowPolicy::KeepAlive);
                extension.on_open_files(cx, &["note"], |_, cx| {
                    yard_app::refuse_window_creations(cx, 2);
                    cx.windows()[0]
                        .update(cx, |_, window, cx| {
                            window.defer(cx, |window, _| window.remove_window());
                        })
                        .unwrap();
                });
                let file = fixture.paths.data_dir().join("kick.note");
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(&file, b"x").unwrap();
                yard_shell::open_files(cx, vec![file]);
            }
        }
        yard_app::open_initial_windows(cx, app, &fixture.paths);
    });
    cx.run_until_parked();
    let windows = cx.windows();
    assert_eq!(windows.len(), 1, "startup must leave one live window");
    if matches!(case, RestoreCase::SkipFirst) {
        assert_eq!(bounds(&mut cx, windows[0]), rect(91., 113., 811., 611.));
    }
    windows[0]
        .update(&mut cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    let restored = cx.read(|cx| {
        card.borrow()
            .as_ref()
            .expect("live window's card was created")
            .upgrade()
            .unwrap()
            .read(cx)
            .0
            .clone()
    });

    if !matches!(case, RestoreCase::SkipFirst) {
        assert_eq!(restored, Value::Null, "a fresh fallback has no saved state");
        return;
    }

    // Force the next state save, and check both observations together so a
    // restore failure also shows whether the save overwrote B's real state.
    cx.update(yard_shell::state_changed);
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    let saved: Value =
        serde_json::from_slice(&fs::read(fixture.paths.state_file()).unwrap()).unwrap();
    assert_eq!(saved["windows"].as_array().unwrap().len(), 1);
    assert_eq!(
        (restored, saved["windows"][0]["card"]["state"].clone()),
        (state_b.clone(), state_b),
        "B must restore and then save its own state, rather than A's"
    );
}
