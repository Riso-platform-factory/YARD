#![cfg(feature = "dev")]

#[allow(dead_code)]
#[path = "support/keyboard_layouts.rs"]
mod support;

use gpui::{App, KeybindingKeystroke, Keystroke, TestAppContext};
use std::{fs, time::Duration};
use support::{
    First, Late, Survivor, TestPaths, assert_menu_installed, bindings, simulate_layout_change,
    start,
};
use yard_keymap::{layout_changed, rebuild_bindings, rebuild_bindings_with_mapper};
use yard_log_capture::{TraceGroup, TraceLine};
use yard_shell::Extension;

yard_log_capture::install_before_main!();

fn invalid_between_two_valid_bindings(cx: &mut App, extension: &Extension) {
    extension.bind_keys(
        cx,
        &[
            ("ctrl-alt-i", Box::new(First), "Shell"),
            ("ctrl-alt-", Box::new(First), "Shell"),
            ("ctrl-alt-j", Box::new(Survivor), "Shell"),
        ],
    );
}

fn map_extension_key(keystroke: Keystroke, use_key_equivalents: bool) -> KeybindingKeystroke {
    let mut binding = KeybindingKeystroke::from_keystroke(keystroke);
    if use_key_equivalents && binding.key() == "i" {
        binding.set_key("ö".into());
    }
    binding
}

fn assert_invalid_binding_logged(lines: &[TraceLine]) {
    let invalid: Vec<_> = lines
        .iter()
        .filter(|line| {
            std::iter::once(line.message.as_str())
                .chain(line.fields.values().map(String::as_str))
                .any(|value| {
                    value
                        .split(|character: char| {
                            character.is_whitespace() || matches!(character, '"' | '\'' | ':')
                        })
                        .any(|word| word == "ctrl-alt-")
                })
        })
        .collect();
    assert_eq!(invalid.len(), 1, "one invalid binding event in {lines:#?}");
    assert_eq!(invalid[0].level, tracing::Level::INFO);
}

fn group_since<'a>(groups: &'a [TraceGroup], mark: usize, name: &str) -> &'a TraceGroup {
    let matching: Vec<_> = groups[mark..]
        .iter()
        .filter(|group| group.name == name)
        .collect();
    let [group] = matching.as_slice() else {
        panic!("expected one {name} group, got {matching:#?}");
    };
    assert_eq!(group.level, tracing::Level::INFO);
    group
}

fn work_since(
    groups: &[TraceGroup],
    lines: &[TraceLine],
    group_mark: usize,
    line_mark: usize,
) -> (usize, usize) {
    let rebuilds = lines[line_mark..]
        .iter()
        .filter(|line| line.level == tracing::Level::DEBUG && line.message == "bindings rebuilt")
        .count();
    let menu_installs = groups[group_mark..]
        .iter()
        .filter(|group| group.name == "menus-set")
        .count();
    (rebuilds, menu_installs)
}

#[gpui::test]
fn startup_layout_change_and_file_reload_log_their_binding_work(cx: &mut TestAppContext) {
    let test = TestPaths::with_keymap(r#"[{"bindings":{"ctrl-alt-k":"layout_probe::First"}}]"#);

    yard_log_capture::capture_logs(|trace| {
        let (layout_id, layout_name, initial) = cx.update(|cx| {
            start(
                cx,
                &test.paths,
                &[("layout_probe", invalid_between_two_valid_bindings)],
            );
            let initial = bindings(cx);
            let tail = &initial[initial.len() - 3..];
            assert_eq!(
                tail.iter()
                    .map(|binding| binding.action)
                    .collect::<Vec<_>>(),
                [
                    "layout_probe::First",
                    "layout_probe::Survivor",
                    "layout_probe::First"
                ],
                "the invalid extension binding was skipped",
            );
            assert!(
                initial
                    .iter()
                    .flat_map(|binding| &binding.keys)
                    .all(|key| !key.key().is_empty())
            );
            assert_menu_installed(cx);
            (
                cx.keyboard_layout().id().to_owned(),
                cx.keyboard_layout().name().to_owned(),
                initial,
            )
        });
        cx.run_until_parked();
        {
            let groups = trace.groups();
            let lines = trace.lines();
            let group = group_since(&groups, 0, "keyboard-layout");
            assert!(group.fields.contains_key("layout"), "{group:#?}");
            let debug: Vec<_> = lines
                .iter()
                .filter(|line| line.group == Some(group.id) && line.level == tracing::Level::DEBUG)
                .collect();
            let layout_values: Vec<_> = debug
                .iter()
                .flat_map(|line| {
                    std::iter::once(line.message.as_str())
                        .chain(line.fields.values().map(String::as_str))
                })
                .collect();
            // GPUI's test layout uses the same string for both metadata values.
            let expected_mentions = if layout_id == layout_name { 2 } else { 1 };
            for value in [&layout_id, &layout_name] {
                assert!(
                    layout_values
                        .iter()
                        .map(|field| field.matches(value.as_str()).count())
                        .sum::<usize>()
                        >= expected_mentions,
                    "{debug:#?}"
                );
            }
            assert_invalid_binding_logged(&lines);
        }

        let group_mark = trace.groups().len();
        let line_mark = trace.lines().len();
        cx.update(|cx| {
            let version = cx.key_bindings().borrow().version();
            layout_changed(cx);
            assert!(
                cx.key_bindings().borrow().version() == version,
                "the identical layout rebuilt keys"
            );
            assert_menu_installed(cx);
        });
        {
            let groups = trace.groups();
            let lines = trace.lines();
            assert_eq!(
                work_since(&groups, &lines, group_mark, line_mark),
                (0, 0),
                "unchanged layout (rebuilds, menu installs)"
            );
            assert!(
                groups[group_mark..]
                    .iter()
                    .all(|group| group.name != "keyboard-layout-change")
            );
            let events: Vec<_> = lines[line_mark..]
                .iter()
                .filter(|line| {
                    line.target.starts_with("yard_keymap") || line.target.starts_with("yard_app")
                })
                .collect();
            assert!(!events.is_empty(), "the unchanged callback logs at TRACE");
            assert!(
                events
                    .iter()
                    .all(|line| line.level == tracing::Level::TRACE),
                "{events:#?}"
            );
        }

        let group_mark = trace.groups().len();
        let line_mark = trace.lines().len();
        cx.update(|cx| {
            let version = cx.key_bindings().borrow().version();
            simulate_layout_change(cx);
            assert!(cx.key_bindings().borrow().version() != version);
            assert_eq!(
                bindings(cx),
                initial,
                "the test platform's mapper is unchanged"
            );
            assert_menu_installed(cx);
        });
        cx.update(simulate_layout_change);
        let layout_work = {
            let groups = trace.groups();
            let lines = trace.lines();
            let group = group_since(&groups, group_mark, "keyboard-layout-change");
            assert!(group.fields.contains_key("layout"), "{group:#?}");
            let count = initial.len().to_string();
            let summaries: Vec<_> = lines[line_mark..]
                .iter()
                .filter(|line| {
                    line.group == Some(group.id)
                        && line.level == tracing::Level::DEBUG
                        && line.fields.get("count") == Some(&count)
                })
                .collect();
            assert_eq!(
                summaries.len(),
                1,
                "one debug summary of the bindings rebuilt"
            );
            work_since(&groups, &lines, group_mark, line_mark)
        };

        cx.update(|cx| {
            let extension = Extension::new(cx, "layout_late").unwrap();
            extension.bind_keys(cx, &[("ctrl-alt-l", Box::new(Late), "Shell")]);
        });
        let updated_keymap =
            r#"[{"context":"Shell","bindings":{"ctrl-alt-m":"layout_probe::Survivor"}}]"#;
        fs::write(test.paths.keymap_file(), updated_keymap).unwrap();

        let group_mark = trace.groups().len();
        let line_mark = trace.lines().len();
        cx.update(|cx| cx.set_menus([]));
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        let reloaded = cx.update(|cx| {
            let reloaded = bindings(cx);
            let defaults_end = initial.len() - 1;
            assert_eq!(&reloaded[..defaults_end], &initial[..defaults_end]);
            assert_eq!(reloaded.len(), initial.len() + 1);
            assert_eq!(reloaded[defaults_end].action, "layout_late::Late");
            let user = &reloaded[defaults_end + 1];
            assert_eq!(user.action, "layout_probe::Survivor");
            assert_eq!(user.context.as_deref(), Some("Shell"));
            assert_eq!(user.keys[0].key(), "m");
            reloaded
        });
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        {
            let groups = trace.groups();
            let lines = trace.lines();
            assert_eq!(
                work_since(&groups, &lines, group_mark, line_mark),
                (1, 1),
                "keymap.json reload with changed bindings (rebuilds, menu installs)"
            );
            let group = group_since(&groups, group_mark, "keymap-reload");
            let reloads = lines[line_mark..]
                .iter()
                .filter(|line| {
                    line.group == Some(group.id)
                        && line.level == tracing::Level::DEBUG
                        && line.message == "defaults bound"
                })
                .count();
            assert_eq!(
                reloads, 1,
                "one reload of defaults after editing the keymap"
            );
        }
        assert_eq!(layout_work.0, 1, "rebuilds after the layout notification");
        let mut menu_counts = vec![("layout notification with identical bindings", layout_work.1)];
        for (case, content) in [
            ("identical keymap save", updated_keymap.to_owned()),
            (
                "changed bytes with the same bindings",
                format!("{updated_keymap}\n"),
            ),
        ] {
            let mark = trace.groups().len();
            fs::write(test.paths.keymap_file(), content).unwrap();
            cx.executor().advance_clock(Duration::from_secs(1));
            cx.run_until_parked();
            cx.update(|cx| assert_eq!(bindings(cx), reloaded));
            let installs = trace.groups()[mark..]
                .iter()
                .filter(|g| g.name == "menus-set")
                .count();
            menu_counts.push((case, installs));
        }

        let mark = trace.groups().len();
        cx.update(|cx| {
            assert_menu_installed(cx);
            rebuild_bindings(cx);
            assert_eq!(bindings(cx), reloaded);
        });
        let installs = trace.groups()[mark..]
            .iter()
            .filter(|g| g.name == "menus-set")
            .count();
        menu_counts.push(("rebuild with identical bindings", installs));

        let mark = trace.groups().len();
        cx.update(|cx| {
            rebuild_bindings_with_mapper(cx, &map_extension_key);
            let mapped = bindings(cx);
            assert_ne!(mapped, reloaded);
            assert!(mapped.iter().any(|binding| {
                binding.action == "layout_probe::First" && binding.keys[0].key() == "ö"
            }));
            assert_menu_installed(cx);
        });
        let installs = trace.groups()[mark..]
            .iter()
            .filter(|g| g.name == "menus-set")
            .count();
        menu_counts.push(("rebuild with a mapped binding", installs));

        assert_eq!(
            menu_counts,
            [
                ("layout notification with identical bindings", 0),
                ("identical keymap save", 0),
                ("changed bytes with the same bindings", 0),
                ("rebuild with identical bindings", 0),
                ("rebuild with a mapped binding", 1),
            ]
        );
    });
}
