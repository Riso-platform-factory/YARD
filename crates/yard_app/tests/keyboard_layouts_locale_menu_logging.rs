#![cfg(feature = "dev")]

#[allow(dead_code)]
#[path = "support/keyboard_layouts.rs"]
mod support;

#[allow(dead_code)]
#[path = "support/keyboard_layout_trace.rs"]
mod trace;

use gpui::{KeyBinding, TestAppContext};
use std::{fs, time::Duration};
use support::{TestPaths, assert_menu_installed, bindings, start};
use trace::Trace;
use yard_settings::WriteOutcome;
use yard_shell::Quit;

#[gpui::test]
fn locale_menu_install_updates_the_baseline_for_the_next_keymap_reload(cx: &mut TestAppContext) {
    let test = TestPaths::with_keymap("[]");
    fs::write(
        test.paths.settings_file(),
        r#"{"language":{"locale":"en"}}"#,
    )
    .unwrap();
    let trace = Trace::default();

    tracing::subscriber::with_default(trace.clone(), || {
        cx.update(|cx| {
            start(cx, &test.paths, &[]);
            assert_menu_installed(cx);
            assert_eq!(yard_i18n::locale(cx).as_str(), "en");
        });
        cx.run_until_parked();

        let install_mark = trace.0.lock().unwrap().groups.len();
        let with_shortcut = cx.update(|cx| {
            cx.bind_keys([KeyBinding::new("ctrl-alt-q", Quit, Some("Shell"))]);
            bindings(cx)
        });
        assert_eq!(trace.0.lock().unwrap().menu_installs_since(install_mark), 0);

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
        assert_eq!(trace.0.lock().unwrap().menu_installs_since(install_mark), 1);

        let (group_mark, line_mark) = {
            let records = trace.0.lock().unwrap();
            (records.groups.len(), records.lines.len())
        };
        // Change only the file bytes so the watcher actually reloads it.
        fs::write(test.paths.keymap_file(), "[]\n").unwrap();
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        cx.read(|cx| assert_eq!(bindings(cx), with_shortcut));

        let records = trace.0.lock().unwrap();
        records.group_since(group_mark, "keymap-reload");
        assert_eq!(
            records.work_since(group_mark, line_mark),
            (1, 0),
            "keymap reload after locale menu install (rebuilds, menu installs)"
        );
    });
}
