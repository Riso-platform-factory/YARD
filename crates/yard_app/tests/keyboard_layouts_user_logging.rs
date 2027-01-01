#![cfg(feature = "dev")]

#[allow(dead_code)]
#[path = "support/keyboard_layouts.rs"]
mod support;

use gpui::TestAppContext;
use std::{fs, time::Duration};
use support::{TestPaths, bindings, simulate_layout_change, start};

yard_log_capture::install_before_main!();

#[gpui::test]
fn user_empty_keys_are_refused_at_startup_reload_and_layout_change(cx: &mut TestAppContext) {
    let test = TestPaths::with_keymap(
        r#"[{"bindings":{"ctrl-alt-":"layout_probe::First","ctrl-u":"layout_probe::Survivor"}},42]"#,
    );

    yard_log_capture::capture_logs(|trace| {
        let phases = [
            ("startup", "u"),
            ("file reload", "v"),
            ("layout change", "v"),
        ];
        let mut observations = Vec::new();
        for (phase, valid_key) in phases {
            let line_mark = trace.lines().len();
            let record_mark = trace.records().len();
            match phase {
                "startup" => {
                    cx.update(|cx| start(cx, &test.paths, &[("layout_probe", support::first)]));
                    cx.run_until_parked();
                }
                "file reload" => {
                    fs::write(
                        test.paths.keymap_file(),
                        r#"[{"bindings":{"ctrl-alt-":"layout_probe::First","ctrl-v":"layout_probe::Survivor"}},42]"#,
                    ).unwrap();
                    cx.executor().advance_clock(Duration::from_secs(1));
                    cx.run_until_parked();
                }
                "layout change" => cx.update(simulate_layout_change),
                _ => unreachable!(),
            }
            let installed = cx.update(|cx| bindings(cx));
            let valid_installed = installed.iter().any(|binding| {
                binding.action == "layout_probe::Survivor" && binding.keys[0].key() == valid_key
            });
            let empty_installed = installed
                .iter()
                .any(|binding| binding.keys.iter().any(|key| key.key().is_empty()));

            let lines = &trace.lines()[line_mark..];
            let records = &trace.records()[record_mark..];
            let refusals: Vec<_> = lines
                .iter()
                .filter(|line| {
                    matches!(
                        line.level,
                        tracing::Level::INFO | tracing::Level::WARN | tracing::Level::ERROR
                    ) && (line.message.contains("ctrl-alt-")
                        || line
                            .fields
                            .values()
                            .any(|value| value.contains("ctrl-alt-")))
                })
                .map(|line| line.level)
                .collect();
            let warnings = records
                .iter()
                .filter(|record| {
                    record.target.starts_with("yard_keymap")
                        && record.level == log::Level::Warn
                        && record.message.contains("section 1")
                })
                .count();
            observations.push((phase, valid_installed, empty_installed, refusals, warnings));
        }
        assert_eq!(
            observations,
            [
                ("startup", true, false, vec![tracing::Level::INFO], 1),
                ("file reload", true, false, vec![tracing::Level::INFO], 1),
                ("layout change", true, false, vec![tracing::Level::INFO], 0),
            ],
            "valid binding, empty binding, INFO refusals, and malformed section WARNs by phase"
        );
    });
}
