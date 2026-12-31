#[path = "support/contracts.rs"]
mod support;

use gpui::{
    TestAppContext,
    accesskit::{Live, TreeUpdate},
};
use serde_json::{Map, Value};
use std::fs;
#[cfg(unix)]
use std::path::PathBuf;
use support::Fixture;

const RESET_FILE: &str = "settings-file-reset";
const CONFIRM_RESET: &str = "settings-file-reset-confirm";

fn drain(f: &mut Fixture) -> Vec<TreeUpdate> {
    f.visual.update(yard_ui::debug_take_production_a11y_updates)
}

fn live_texts(frames: &[TreeUpdate]) -> Vec<String> {
    frames
        .iter()
        .flat_map(|t| &t.nodes)
        .filter(|(_, n)| n.live().is_some_and(|live| live != Live::Off))
        .map(|(_, n)| n.label().or(n.value()).unwrap_or_default().to_owned())
        .collect()
}

#[cfg(unix)]
struct RestorePermissions {
    path: PathBuf,
    mode: u32,
}

#[cfg(unix)]
impl RestorePermissions {
    fn set(path: PathBuf, new_mode: u32, restore_mode: u32) -> Self {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(new_mode)).unwrap();
        Self {
            path,
            mode: restore_mode,
        }
    }
}

#[cfg(unix)]
impl Drop for RestorePermissions {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&self.path, fs::Permissions::from_mode(self.mode));
    }
}

#[cfg(unix)]
#[gpui::test]
fn refused_reset_keeps_callout_announces_failure_and_focuses_reset_button(cx: &mut TestAppContext) {
    const CALLOUT: &str = "settings-file-problem";
    let broken = "{\n  \"a\": ?\n}";
    let mut f = Fixture::new(cx, broken);
    let before = f.bytes();
    f.open();
    f.click("settings-nav:app:sample");
    drain(&mut f);

    let restore = RestorePermissions::set(f.path.parent().unwrap().to_path_buf(), 0o555, 0o700);
    f.click(RESET_FILE);
    f.click(CONFIRM_RESET);
    drop(restore);

    assert_eq!(f.bytes(), before);
    assert!(f.visual.debug_bounds(CALLOUT).is_some());
    assert!(f.visual.debug_bounds(RESET_FILE).is_some());

    let announcements = live_texts(&drain(&mut f));
    assert!(
        announcements
            .iter()
            .any(|text| text.contains("Could not reset settings.json.")),
        "expected an announcement saying the file could not be reset, got: {announcements:?}"
    );
    support::assert_native_focus(&mut f, RESET_FILE);
}

#[gpui::test]
fn reset_result_is_announced_even_if_settings_closes_before_write_finishes(
    cx: &mut TestAppContext,
) {
    let broken = "{\n  \"a\": ?\n}";
    let mut f = Fixture::new(cx, broken);
    let before = f.bytes();
    f.open();
    f.click("settings-nav:app:sample");
    drain(&mut f);

    let gate = f
        .visual
        .update(|_, cx| yard_settings::hold_writes(cx))
        .expect("hold_writes must return a gate in tests");

    f.click(RESET_FILE);
    f.click(CONFIRM_RESET);

    f.visual.dispatch_action(yard_shell::ClosePage);
    f.draw();
    assert!(
        !f.visual.update(|window, cx| yard_shell::page_is_visible(
            window,
            cx,
            "settings_editor.settings"
        )),
        "Settings page must be closed before releasing the write gate"
    );

    f.visual.update(|_, cx| gate.release(cx));
    f.draw();

    assert_eq!(
        serde_json::from_slice::<Value>(&f.bytes()).unwrap(),
        Value::Object(Map::new())
    );
    let backup = f.path.parent().unwrap().join("settings.json.bak");
    assert_eq!(fs::read(&backup).unwrap(), before);

    assert!(
        f.visual
            .update(|window, cx| yard_shell::has_toast(window, cx)),
        "expected a toast naming settings.json.bak even after Settings closed"
    );
    let frames = drain(&mut f);
    let snapshot = f
        .visual
        .update(|window, cx| yard_ui::debug_production_a11y_snapshot(window, cx));
    let has_backup_text = live_texts(&frames)
        .iter()
        .any(|text| text.contains("settings.json.bak"))
        || snapshot.nodes.iter().any(|(_, node)| {
            node.label()
                .or(node.value())
                .is_some_and(|text| text.contains("settings.json.bak"))
        });
    assert!(
        has_backup_text,
        "expected toast or announcement naming settings.json.bak, live={:?}",
        live_texts(&frames)
    );
}
