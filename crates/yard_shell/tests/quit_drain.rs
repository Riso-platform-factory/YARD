use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, IntoElement, Render, TestAppContext,
    VisualTestContext, Window, WindowHandle, WindowOptions, px, size,
};
use serde_json::{Value, json};
use std::{cell::Cell, fs, path::Path, rc::Rc, time::Duration};
use yard_shell::{self as shell, LastWindowPolicy, Shell};

struct Card(Value);

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui::div()
    }
}

impl shell::NodeState for Card {
    fn save_state(&self, _: &App) -> Value {
        self.0.clone()
    }

    fn restore_state(&mut self, state: Value, _: &mut Window, _: &mut Context<Self>) {
        self.0 = state;
    }
}

fn setup_shell(app: &mut TestAppContext) {
    app.update(|cx| {
        yard_ui::init(cx);
        shell::bind_default_keys(cx);
        shell::handle_quit(cx);
    });
}

fn open_window(app: &mut TestAppContext) -> WindowHandle<Shell> {
    let window = {
        let open = app.update(|cx| cx.open_window(WindowOptions::default(), shell::new_shell));
        let slot = Rc::new(std::cell::RefCell::new(None));
        let out = slot.clone();
        app.update(|cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(open.await);
            })
            .detach();
        });
        app.run_until_parked();
        slot.borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    app.simulate_window_resize(window.into(), size(px(800.), px(600.)));
    AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    window
}

fn activate(window: WindowHandle<Shell>, app: &mut TestAppContext) {
    window
        .update(app, |_, window, _| window.activate_window())
        .unwrap();
    app.run_until_parked();
}

fn settle(app: &TestAppContext) {
    app.run_until_parked();
    app.executor().advance_clock(Duration::from_millis(500));
    app.run_until_parked();
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[gpui::test]
fn quit_waits_for_settings_even_without_a_window(cx: &mut TestAppContext) {
    use yard_i18n::LanguageSettings;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let finished = Rc::new(Cell::new(false));
    let done = finished.clone();
    let gate = cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, path.clone());
        yard_settings::register::<LanguageSettings>(cx);
        let gate = yard_settings::hold_writes(cx).unwrap();
        drop(yard_settings::write::<LanguageSettings>(
            cx,
            "locale",
            json!("vi"),
        ));
        shell::prepare_to_quit(cx, move |cx| {
            assert_eq!(read_json(&path)["language"]["locale"], "vi");
            assert_eq!(
                yard_settings::get::<LanguageSettings>(cx).locale.as_deref(),
                Some("vi")
            );
            done.set(true);
        });
        gate
    });
    cx.run_until_parked();
    assert!(!finished.get());
    cx.update(|cx| gate.release(cx));
    cx.run_until_parked();
    assert!(finished.get());
}

// 7. A debounced session change made just before Quit is written before `finish` runs.
#[gpui::test]
fn debounced_session_change_is_written_before_finish_runs(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let session_file = dir.path().join("session.json");
    let mut app = cx.new_app();
    setup_shell(&mut app);

    let host = app.update(|cx| {
        let ext = shell::Extension::new(cx, "session-drain").unwrap();
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "yard.row", "root", "children");
        ext.place(cx, "b", "yard.row", "root", "children");
        shell::track_session(cx, session_file.clone());
        ext
    });
    let window = open_window(&mut app);
    activate(window, &mut app);
    settle(&app);

    if session_file.exists() {
        fs::remove_file(&session_file).unwrap();
    }

    // Queue a debounced session change and immediately quit without advancing the clock.
    let finished = Rc::new(Cell::new(false));
    let seen_hide = Rc::new(Cell::new(false));
    let finished_in_cb = finished.clone();
    let seen_hide_in_cb = seen_hide.clone();
    let check_file = session_file.clone();
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            host.set_hidden(window, cx, "b", true);
            assert!(
                !check_file.exists(),
                "debounced session change must still be waiting before prepare_to_quit"
            );
            shell::prepare_to_quit(cx, move |_| {
                let saved = read_json(&check_file);
                let ops = saved["windows"][0]["layers"]["yard.default"].clone();
                seen_hide_in_cb.set(ops == json!([{ "op": "hide", "node": "b" }]));
                finished_in_cb.set(true);
            });
        })
        .unwrap();
    app.run_until_parked();

    assert!(
        finished.get(),
        "prepare_to_quit must run finish once drained"
    );
    assert!(
        seen_hide.get(),
        "debounced session change must be persisted before finish runs"
    );
}

// 8. Node state is written with `last_closed` kept when the drain fails, so a Retry still saves it.
#[gpui::test]
fn node_state_keeps_last_closed_when_drain_fails_so_retry_saves_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let session_file = dir.path().join("session.json");
    let state_file = dir.path().join("state.json");
    let mut app = cx.new_app();
    setup_shell(&mut app);

    app.update(|cx| {
        shell::set_last_window_policy(cx, LastWindowPolicy::KeepAlive);
        shell::set_state_file(cx, state_file.clone());
        shell::track_session(cx, session_file.clone());
        let ext = shell::Extension::new(cx, "state-drain").unwrap();
        ext.register(cx, "state-drain.card", &[], |_, _, _, cx| {
            cx.new(|_| Card(json!({ "marker": "kept-across-retry" })))
                .into()
        });
        ext.register_state::<Card>(cx, "state-drain.card");
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "card", "state-drain.card", "root", "children");
    });

    let window = open_window(&mut app);
    activate(window, &mut app);
    settle(&app);

    // Close the last window under KeepAlive so StateFile holds it in `last_closed`.
    let mut visual = VisualTestContext::from_window(window.into(), &app);
    assert!(!visual.simulate_close());
    visual.run_until_parked();
    assert!(app.read(|cx| cx.windows().is_empty()));

    // Obstruct state.json so the first drain fails.
    if state_file.exists() {
        fs::remove_file(&state_file).unwrap();
    }
    fs::create_dir(&state_file).unwrap();

    let first_finished = Rc::new(Cell::new(false));
    let first_flag = first_finished.clone();
    app.update(|cx| {
        shell::prepare_to_quit(cx, move |_| first_flag.set(true));
    });
    app.run_until_parked();
    assert!(
        !first_finished.get(),
        "failed drain must keep the app open and not call finish"
    );
    assert!(state_file.is_dir());

    // Clear the obstruction and retry the drain.
    fs::remove_dir(&state_file).unwrap();
    let retry_finished = Rc::new(Cell::new(false));
    let retry_flag = retry_finished.clone();
    app.update(|cx| {
        shell::prepare_to_quit(cx, move |_| retry_flag.set(true));
    });
    app.run_until_parked();

    assert!(retry_finished.get(), "retry drain must call finish");
    let saved = read_json(&state_file);
    assert_eq!(
        saved["windows"][0]["card"]["state"],
        json!({ "marker": "kept-across-retry" }),
        "last_closed node state must survive a failed drain and be saved on retry: {saved}"
    );
}

#[gpui::test]
fn shutdown_fallback_retries_a_vetoed_quit_and_changes_after_capture(cx: &mut TestAppContext) {
    for veto in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state.json");
        let mut app = cx.new_app();
        setup_shell(&mut app);
        app.update(|cx| shell::set_state_file(cx, state.clone()));
        let _window = open_window(&mut app);
        fs::create_dir(&state).unwrap();
        app.update(|cx| {
            shell::prepare_to_quit(cx, move |cx| {
                if !veto {
                    shell::commit_saves(cx);
                }
            })
        });
        app.run_until_parked();
        assert!(app.has_pending_prompt());
        fs::remove_dir(&state).unwrap();
        if !veto {
            // This change came after the failed snapshot, while the prompt was open.
            app.update(shell::state_changed);
        }
        app.simulate_prompt_answer("Quit Anyway");
        app.run_until_parked();
        assert!(!state.exists());
        app.quit();
        assert!(
            state.is_file(),
            "shutdown must retry the unsaved version (veto={veto})"
        );
    }
}

#[gpui::test]
fn failed_settings_write_stops_quit_even_before_a_later_success(cx: &mut TestAppContext) {
    use yard_i18n::LanguageSettings;
    for later_success in [false, true] {
        let app = cx.new_app();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let finished = Rc::new(Cell::new(false));
        let done = finished.clone();
        app.update(|cx| {
            yard_settings::init(cx);
            yard_settings::load(cx, path.clone());
            yard_settings::register::<LanguageSettings>(cx);
            fs::write(&path, "{").unwrap();
            yard_settings::write::<LanguageSettings>(cx, "locale", json!("vi")).detach();
        });
        if later_success {
            app.run_until_parked();
            fs::write(&path, "{}").unwrap();
            app.update(|cx| {
                yard_settings::write::<LanguageSettings>(cx, "locale", json!("en")).detach()
            });
            app.run_until_parked();
            assert_eq!(read_json(&path)["language"]["locale"], "en");
        }
        app.update(|cx| shell::prepare_to_quit(cx, move |_| done.set(true)));
        app.run_until_parked();
        assert!(!finished.get(), "an I/O failure must stop the drain");
        let retry = finished.clone();
        app.update(|cx| shell::prepare_to_quit(cx, move |_| retry.set(true)));
        app.run_until_parked();
        assert!(finished.get(), "the next drain starts with a clean result");
    }
}

#[gpui::test]
fn managed_settings_refusal_does_not_stop_quit(cx: &mut TestAppContext) {
    use futures::FutureExt as _;
    struct Policy;
    impl yard_settings::PolicySource for Policy {
        fn name(&self) -> &'static str {
            "test"
        }
        fn read(&self) -> yard_settings::PolicyRead {
            yard_settings::PolicyRead::Loaded([("ThemeMode".into(), json!("dark"))].into())
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let finished = Rc::new(Cell::new(false));
    let done = finished.clone();
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, dir.path().join("settings.json"));
        yard_settings::load_policies(cx, &Policy);
        yard_ui::init(cx);
        yard_ui::apply_theme_setting(cx);
        yard_ui::describe_theme_settings(cx);
        let result = yard_settings::write_value(cx, "theme", "mode", json!("light"));
        assert_eq!(
            result.now_or_never(),
            Some(yard_settings::WriteOutcome::Refused(
                yard_settings::WriteRefusal::Managed
            ))
        );
        shell::prepare_to_quit(cx, move |_| done.set(true));
    });
    cx.run_until_parked();
    assert!(finished.get());
}
