#![cfg(feature = "dev")]

#[allow(dead_code)]
#[path = "support/keyboard_layouts.rs"]
mod support;

use gpui::{KeyBinding, TestAppContext};
use std::fs;
use support::{TestPaths, assert_menu_installed, bindings, start};
use yard_keymap::{BindingSource, binding_specs};
use yard_shell::{Extension, Quit};

yard_log_capture::install_before_main!();

#[gpui::test]
fn appending_a_late_extension_binding_refreshes_its_menu_item_once(cx: &mut TestAppContext) {
    let test = TestPaths::with_keymap("[]");
    fs::remove_file(test.paths.keymap_file()).unwrap();

    yard_log_capture::capture_logs(|trace| {
        let initial = cx.update(|cx| {
            start(cx, &test.paths, &[]);
            assert_menu_installed(cx);
            let live = bindings(cx);
            let specs = binding_specs(cx);
            assert!(specs.iter().all(|spec| spec.source != BindingSource::User));
            assert_eq!(live.len(), specs.len());
            live
        });
        cx.run_until_parked();

        let group_mark = trace.groups().len();
        let line_mark = trace.lines().len();
        cx.update(|cx| {
            let extension = Extension::new(cx, "layout_late").unwrap();
            extension.bind_keys(cx, &[("ctrl-alt-q", Box::new(Quit), "Shell")]);

            let updated = bindings(cx);
            let [appended] = &updated[initial.len()..] else {
                panic!("expected one binding to be appended");
            };
            assert_eq!(&updated[..initial.len()], initial);
            assert_eq!(appended.action, "yard::Quit");
            assert_eq!(appended.context.as_deref(), Some("Shell"));
            let expected = KeyBinding::new("ctrl-alt-q", Quit, Some("Shell"));
            assert_eq!(appended.keys, expected.keystrokes());
            assert_menu_installed(cx);
        });

        let rebuilds = trace.lines()[line_mark..]
            .iter()
            .filter(|line| {
                line.level == tracing::Level::DEBUG && line.message == "bindings rebuilt"
            })
            .count();
        let menu_installs = trace.groups()[group_mark..]
            .iter()
            .filter(|group| group.name == "menus-set")
            .count();
        assert_eq!(
            (rebuilds, menu_installs),
            (0, 1),
            "late append (full rebuilds, menu installs)"
        );
    });
}
