#[allow(dead_code)]
mod support;

use serde_json::json;
use support::{RunningApp, assert_titles_in_order};
use yard_test::capture_logs;

#[test]
fn tasks_describes_show_done_for_the_settings_editor() {
    capture_logs(|trace| {
        let app = RunningApp::boot();
        app.cx.read(|cx| {
            let sections = yard_settings::described_sections(cx);
            let tasks = sections
                .iter()
                .find(|section| section.key == "tasks")
                .expect("tasks must be editable in Settings");
            assert!(tasks.schema["properties"].get("show_done").is_some());
            assert_eq!(tasks.defaults["show_done"], true);
            assert_eq!(tasks.value["show_done"], true);
        });
        app.quit_cleanly();
        trace.assert_no_errors();
    });
}

#[test]
fn writing_show_done_through_settings_editor_hides_completed_tasks_live() {
    capture_logs(|trace| {
        let mut app = RunningApp::boot();
        app.add_by_button("Open task");
        app.add_by_button("Completed task");
        app.toggle_row_and_wait(1, "Completed task", true);
        assert_titles_in_order(&mut app, &["Open task", "Completed task"]);
        let window = app.window;

        let task = app
            .cx
            .update(|cx| yard_settings::write_value(cx, "tasks", "show_done", json!(false)));
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let out = slot.clone();
        app.cx.update(|cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(task.await);
            })
            .detach();
        });
        app.cx.run_until_parked();
        let outcome = slot
            .borrow_mut()
            .take()
            .expect("settings write task did not complete");
        assert_eq!(outcome, yard_settings::WriteOutcome::Written);
        app.wait_until(
            "completed tasks disappear after the Settings write",
            |app| app.visible_row_count() == 1,
        );
        assert_eq!(app.window, window, "the app stays in its running window");
        assert_titles_in_order(&mut app, &["Open task"]);
        assert!(
            !app.rendered_lines()
                .iter()
                .any(|line| line == "Completed task")
        );
        assert_eq!(app.db_tasks().len(), 2, "the hidden task remains stored");
        app.quit_cleanly();
        trace.assert_no_errors();
    });
}

#[test]
fn readme_directs_users_to_settings_in_the_app() {
    let readme = include_str!("../README.md");
    assert!(
        readme.contains("Settings"),
        "describe changing Show completed tasks in Settings"
    );
    assert!(
        !readme.contains("settings.json"),
        "do not direct users to edit settings.json"
    );
}
