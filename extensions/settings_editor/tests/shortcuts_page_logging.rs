#[path = "support/groups.rs"]
mod support;

use gpui::TestAppContext;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use support::{Fixture, click};
use yard_keymap::{
    BindingSource, BindingSpec, load_user_keymap, register_bindings, watch_user_keymap,
};
use yard_shell::Extension;

yard_test::install_before_main!();

gpui::actions!(shortcut_log_test, [Save]);

const SAVE: &str = "shortcut_log_test::Save";

#[cfg(target_os = "macos")]
const SAVE_KEY: &str = "cmd-s";
#[cfg(not(target_os = "macos"))]
const SAVE_KEY: &str = "ctrl-s";

#[cfg(target_os = "macos")]
const NEW_KEY: &str = "cmd-alt-j";
#[cfg(not(target_os = "macos"))]
const NEW_KEY: &str = "ctrl-alt-j";

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-shortcuts-log-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn setup(cx: &mut TestAppContext, keymap_path: &Path) -> Fixture {
    Fixture::with(cx, "{}", |cx| {
        cx.set_app_identity("test.settings.shortcuts_log", "Shortcuts Log Product");
        yard_shell::set_window_title(cx, "Shortcuts Log Product");
        let ext = Extension::new(cx, "shortcut_log_test").unwrap();
        ext.register_strings(cx, "en", r#"{"action.save": "Save"}"#)
            .unwrap();
        ext.on_action::<Save>(cx, |_, _, _| {});
        register_bindings(
            cx,
            vec![BindingSpec::new(
                SAVE_KEY,
                Box::new(Save),
                Some("Shell"),
                BindingSource::Shell,
            )],
        );
        load_user_keymap(cx, keymap_path);
        watch_user_keymap(cx, keymap_path.to_path_buf());
    })
}

#[gpui::test]
fn shortcuts_page_adds_no_new_group_and_refused_save_logs_no_error(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let keymap_path = temp.path().join("keymap.json");
    let secret_content = "SHORTCUT_SECRET_CONTENT_9421";
    fs::write(&keymap_path, "[]").unwrap();

    let mut f = setup(cx, &keymap_path);
    let path_text = keymap_path.display().to_string();

    yard_test::capture_trace(|trace| {
        f.open();
        click(&mut f, "settings-nav:shortcuts");
        f.search(SAVE);

        // Save a valid change through capture.
        click(&mut f, &format!("shortcut-change:{SAVE}"));
        f.visual.simulate_keystrokes(NEW_KEY);
        f.draw();
        f.visual.simulate_keystrokes("enter");
        f.draw();
        cx.executor().advance_clock(Duration::from_secs(1));
        f.visual.run_until_parked();
        f.draw();

        // Break the file after capture starts so saving is refused.
        click(&mut f, &format!("shortcut-change:{SAVE}"));
        fs::write(&keymap_path, format!("{{broken {secret_content}")).unwrap();
        f.visual.simulate_keystrokes(SAVE_KEY);
        f.draw();
        f.visual.simulate_keystrokes("enter");
        f.draw();

        trace.assert_no_errors();

        let group_names: BTreeSet<String> = trace
            .groups()
            .into_iter()
            .filter(|group| group.target.starts_with("settings_editor"))
            .map(|group| group.name)
            .collect();
        for name in &group_names {
            assert!(
                matches!(
                    name.as_str(),
                    "settings-editor-open" | "settings-page-select" | "settings-editor-change"
                ),
                "Shortcuts page must not add a new tracing group: {group_names:#?}"
            );
        }

        let shortcut_change_groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| group.name == "shortcut-change")
            .collect();
        assert!(
            !shortcut_change_groups.is_empty(),
            "expected Part A shortcut-change group during save"
        );
        for group in &shortcut_change_groups {
            let text = format!("{group:?} {:?}", trace.lines_in(group));
            assert!(
                !text.contains(&path_text),
                "shortcut-change must never log the keymap path: {text}"
            );
            assert!(
                !text.contains(secret_content),
                "shortcut-change must never log keymap contents: {text}"
            );
        }
    });
}
