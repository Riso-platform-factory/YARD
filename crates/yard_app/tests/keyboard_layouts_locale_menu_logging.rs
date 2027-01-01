#![cfg(feature = "dev")]

#[allow(dead_code)]
#[path = "support/keyboard_layouts.rs"]
mod support;

use gpui::{KeyBinding, TestAppContext};
use std::{fs, time::Duration};
use support::{TestPaths, assert_menu_installed, bindings, start};
use yard_settings::WriteOutcome;
use yard_shell::Quit;

yard_log_capture::install_before_main!();

#[gpui::test]
fn locale_menu_install_updates_the_baseline_for_the_next_keymap_reload(cx: &mut TestAppContext) {
    let test = TestPaths::with_keymap("[]");
    fs::write(
        test.paths.settings_file(),
        r#"{"language":{"locale":"en"}}"#,
    )
    .unwrap();

    yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| {
            start(cx, &test.paths, &[]);
            assert_menu_installed(cx);
            assert_eq!(yard_i18n::locale(cx).as_str(), "en");
        });
        cx.run_until_parked();

        let install_mark = trace.groups().len();
        let with_shortcut = cx.update(|cx| {
            cx.bind_keys([KeyBinding::new("ctrl-alt-q", Quit, Some("Shell"))]);
            bindings(cx)
        });
        let installs = trace.groups()[install_mark..]
            .iter()
            .filter(|g| g.name == "menus-set")
            .count();
        assert_eq!(installs, 0);

        let task = cx.update(|cx| {
            yard_settings::write_value(cx, "language", "locale", serde_json::json!("vi"))
        });
        let outcome = {
            let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let out = slot.clone();
            cx.update(|cx| {
                cx.spawn(async move |_| {
                    *out.borrow_mut() = Some(task.await);
                })
                .detach();
            });
            cx.run_until_parked();
            slot.borrow_mut().take().expect("task did not complete")
        };
        assert_eq!(outcome, WriteOutcome::Written);
        cx.read(|cx| {
            assert_eq!(yard_i18n::locale(cx).as_str(), "vi");
            assert_menu_installed(cx);
            assert_eq!(bindings(cx), with_shortcut);
        });
        let installs = trace.groups()[install_mark..]
            .iter()
            .filter(|g| g.name == "menus-set")
            .count();
        assert_eq!(installs, 1);

        let group_mark = trace.groups().len();
        let line_mark = trace.lines().len();
        fs::write(test.paths.keymap_file(), "[]\n").unwrap();
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        cx.read(|cx| assert_eq!(bindings(cx), with_shortcut));

        let groups = trace.groups();
        let lines = trace.lines();
        assert_eq!(
            groups[group_mark..]
                .iter()
                .filter(|g| g.name == "keymap-reload")
                .count(),
            1
        );
        let rebuilds = lines[line_mark..]
            .iter()
            .filter(|line| {
                line.level == tracing::Level::DEBUG && line.message == "bindings rebuilt"
            })
            .count();
        let menu_installs = groups[group_mark..]
            .iter()
            .filter(|group| group.name == "menus-set")
            .count();
        assert_eq!(
            (rebuilds, menu_installs),
            (1, 0),
            "keymap reload after locale menu install (rebuilds, menu installs)"
        );
    });
}
