#[path = "support/groups.rs"]
mod support;
use gpui::{Role, TestAppContext};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use support::*;

const HELP: &str = "Folders shown in the workspace.";
const ERROR: &str = "Choose a nonempty folder.";

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct RepairDrafts {
    /// Folders shown in the workspace.
    folders: Vec<String>,
}
impl Default for RepairDrafts {
    fn default() -> Self {
        Self {
            folders: vec!["default".into()],
        }
    }
}
impl yard_settings::Settings for RepairDrafts {
    const KEY: &'static str = "repair_drafts";
    fn validate(&self) -> Result<(), &'static str> {
        if self.folders.iter().any(|s| s.trim().is_empty()) {
            Err(ERROR)
        } else {
            Ok(())
        }
    }
}

fn repair_discards_drafts(cx: &mut TestAppContext, section: bool) {
    let mut f = Fixture::with(cx, r#"{"repair_drafts":{"folders":42}}"#, |cx| {
        yard_shell::Extension::new(cx, "repair_drafts")
            .unwrap()
            .register_editable_settings::<RepairDrafts>(cx);
    });
    f.open();
    f.click("settings-nav:app:repair_drafts");
    assert_eq!(
        f.visual
            .read(|cx| yard_settings::get::<RepairDrafts>(cx).folders.clone()),
        ["default"]
    );
    f.focus("add:repair_drafts.folders");
    f.visual.simulate_keystrokes("enter");
    f.draw();
    f.focus("draft:repair_drafts.folders");
    f.visual.simulate_input("HALF_TYPED_ENTRY");
    f.draw();
    f.edit_with_keyboard("item:repair_drafts.folders:0", " ");
    let tree = f.tree();
    let refused = node_at(
        &mut f,
        &tree,
        "item:repair_drafts.folders:0",
        Role::TextInput,
    );
    assert_eq!(refused.value(), Some(" "));
    assert_eq!(refused.invalid(), Some(gpui::accesskit::Invalid::True));
    assert!(refused.description().unwrap().contains(ERROR));
    assert_eq!(
        node_at(
            &mut f,
            &tree,
            "draft:repair_drafts.folders",
            Role::TextInput
        )
        .value(),
        Some("HALF_TYPED_ENTRY")
    );
    assert_eq!(
        f.json()["repair_drafts"]["folders"],
        42,
        "refusal leaves the malformed override untouched"
    );

    if section {
        f.focus("repair-section:repair_drafts");
        f.visual.simulate_keystrokes("enter");
        f.draw();
        f.focus("repair-confirm");
    } else {
        f.focus("repair-field:repair_drafts.folders");
    }
    f.visual.simulate_keystrokes("enter");
    f.draw();
    assert!(
        f.json().get("repair_drafts").is_none(),
        "successful repair removes the malformed override"
    );
    assert_eq!(
        f.visual
            .read(|cx| yard_settings::get::<RepairDrafts>(cx).folders.clone()),
        ["default"]
    );
    assert!(
        f.visual
            .debug_bounds("draft:repair_drafts.folders")
            .is_none(),
        "repair closes the half-typed add entry even when the effective list did not change"
    );
    let tree = f.tree();
    let control = node_at(
        &mut f,
        &tree,
        "item:repair_drafts.folders:0",
        Role::TextInput,
    );
    assert_eq!(
        control.value(),
        Some("default"),
        "repair discards the refused structured text"
    );
    assert_eq!(
        control.invalid(),
        None,
        "repair clears the owning field error"
    );
    assert_eq!(control.description(), Some(HELP));
    assert!(
        f.visual
            .debug_bounds("item:repair_drafts.folders:1")
            .is_none()
    );
}

#[gpui::test]
fn field_repair_discards_half_entry_refused_text_and_error(cx: &mut TestAppContext) {
    repair_discards_drafts(cx, false);
}

#[gpui::test]
fn section_repair_discards_half_entry_refused_text_and_error(cx: &mut TestAppContext) {
    repair_discards_drafts(cx, true);
}
