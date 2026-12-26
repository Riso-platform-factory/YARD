#![allow(dead_code)]

use gpui::{
    AppContext, FocusHandle, InteractiveElement, IntoElement, Styled, TestAppContext,
    VisualTestContext,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
use yard_settings::Settings;
use yard_shell::Extension;

#[cfg(target_os = "macos")]
pub const ALL: &str = "cmd-a";
#[cfg(not(target_os = "macos"))]
pub const ALL: &str = "ctrl-a";

pub const ERROR: &str = "Use a nonempty folder name.";
pub const HELP: &str = "Folders included in the workspace.";
pub const GREETING_HELP: &str = "A greeting shown in the workspace.";
pub const GREETING_ERROR: &str = "Choose a different greeting.";

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
pub struct Sample {
    /// Folders included in the workspace.
    pub folders: Vec<String>,
    pub colours: BTreeMap<String, String>,
    pub switches: BTreeMap<String, bool>,
    pub sample: Option<String>,
    pub enabled: Option<bool>,
    /// A greeting shown in the workspace.
    pub greeting: String,
}
impl Default for Sample {
    fn default() -> Self {
        Self {
            folders: vec!["one".into(), "two".into()],
            colours: BTreeMap::new(),
            switches: BTreeMap::new(),
            sample: None,
            enabled: None,
            greeting: "hello".into(),
        }
    }
}
impl Settings for Sample {
    const KEY: &'static str = "sample";
    fn validate(&self) -> Result<(), &'static str> {
        if self.greeting.starts_with("REFUSED") {
            return Err(GREETING_ERROR);
        }
        if self.folders.iter().any(|item| item.trim().is_empty()) {
            Err(ERROR)
        } else {
            Ok(())
        }
    }
}

pub struct Card {
    pub focus: FocusHandle,
}
impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div()
            .id("previous-control")
            .debug_selector(|| "previous-control".into())
            .track_focus(&self.focus)
            .size_full()
    }
}

pub struct Fixture {
    pub path: PathBuf,
    pub window: gpui::WindowHandle<yard_shell::Shell>,
    pub previous: FocusHandle,
    pub ext: Extension,
    pub visual: VisualTestContext,
}
impl Fixture {
    pub fn new(cx: &mut TestAppContext, bytes: &str) -> Self {
        Self::with(cx, bytes, |_| {})
    }
    pub fn with(cx: &mut TestAppContext, bytes: &str, init: impl FnOnce(&mut gpui::App)) -> Self {
        Self::build(cx, bytes, None, true, true, init)
    }
    pub fn with_policies(
        cx: &mut TestAppContext,
        bytes: &str,
        policies: &dyn yard_settings::PolicySource,
        init: impl FnOnce(&mut gpui::App),
    ) -> Self {
        Self::build(cx, bytes, Some(policies), true, true, init)
    }
    pub fn without_recording(cx: &mut TestAppContext) -> Self {
        Self::build(cx, "{}", None, false, true, |_| {})
    }
    pub fn without_app_section(cx: &mut TestAppContext) -> Self {
        Self::build(cx, "{}", None, true, false, |_| {})
    }
    fn build(
        cx: &mut TestAppContext,
        bytes: &str,
        policies: Option<&dyn yard_settings::PolicySource>,
        recording: bool,
        app_section: bool,
        init: impl FnOnce(&mut gpui::App),
    ) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "settings-contract-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        fs::write(&path, bytes).unwrap();
        let (ext, previous) = cx.update(|cx| {
            yard_settings::init(cx);
            yard_settings::load(cx, path.clone());
            if let Some(policies) = policies {
                yard_settings::load_policies(cx, policies);
            }
            yard_i18n::init(cx);
            yard_i18n::set_system_locale_for_tests(cx, None);
            yard_ui::init(cx);
            yard_shell::bind_default_keys(cx);
            yard_ui::bind_text_input_keys(cx);
            let editor = Extension::new(cx, "settings_editor").unwrap();
            settings_editor::init(cx, &editor);
            let ext = Extension::new(cx, "sample").unwrap();
            if app_section {
                ext.register_editable_settings::<Sample>(cx);
            // A homogeneous map of strings with a colour item schema.
            yard_settings::update_described_schema::<Sample>(cx, |schema| {
                schema.as_object_mut().unwrap().get_mut("properties").unwrap()["colours"] = serde_json::json!({"type":"object", "additionalProperties":{"type":"string", "format":"color"}});
                true
            });
            }
            let previous = cx.focus_handle();
            let focus = previous.clone();
            ext.register(cx, "sample.card", &[], move |_, _, _, cx| cx.new(|_| Card { focus: focus.clone() }).into());
            ext.place_root(cx, "root", "sample.card");
            init(cx);
            (ext, previous)
        });
        let window = {
            let __yard_open = cx
                .update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
            let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let __yard_out = __yard_slot.clone();
            cx.update(|__yard_cx| {
                __yard_cx
                    .spawn(async move |_| {
                        *__yard_out.borrow_mut() = Some(__yard_open.await);
                    })
                    .detach();
            });
            cx.run_until_parked();
            __yard_slot
                .borrow_mut()
                .take()
                .expect("window open task completed")
                .unwrap()
        };
        cx.simulate_window_resize(window.into(), gpui::size(gpui::px(1100.), gpui::px(900.)));
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        visual.update(|window, cx| {
            window.activate_window();
            if recording {
                yard_ui::debug_enable_production_a11y(window, cx);
            }
            window.focus(&previous, cx);
        });
        let mut result = Self {
            path,
            window,
            previous,
            ext,
            visual,
        };
        result.draw();
        result
    }
    pub fn draw(&mut self) {
        for _ in 0..3 {
            self.visual.update(|window, cx| {
                window.simulate_next_frame(cx);
                window.refresh();
                let _ = window.draw(cx);
            });
            self.visual.run_until_parked();
        }
    }
    pub fn open(&mut self) {
        self.visual.dispatch_action(settings_editor::Open);
        self.draw();
    }
    pub fn click(&mut self, selector: &'static str) {
        let bounds = self
            .visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing {selector}"));
        self.visual
            .simulate_click(bounds.center(), gpui::Modifiers::default());
        self.draw();
    }
    pub fn edit(&mut self, selector: &'static str, text: &str) {
        self.click(selector);
        self.visual.simulate_keystrokes(ALL);
        self.visual.simulate_input(text);
        self.visual.simulate_keystrokes("enter");
        self.draw();
    }
    pub fn edit_with_keyboard(&mut self, selector: &str, text: &str) {
        self.focus(selector);
        self.visual.simulate_keystrokes(ALL);
        self.visual.simulate_input(text);
        self.visual.simulate_keystrokes("enter");
        self.draw();
    }
    pub fn search(&mut self, text: &str) {
        self.click("settings-search");
        self.visual.simulate_keystrokes(ALL);
        if text.is_empty() {
            self.visual.simulate_keystrokes("backspace");
        } else {
            self.visual.simulate_input(text);
        }
        self.draw();
    }
    pub fn focus(&mut self, selector: &str) {
        self.visual.update(|window, cx| {
            let focus = settings_editor::debug_control_focus(window, cx, selector)
                .expect("focusable control");
            window.focus(&focus, cx);
        });
        self.draw();
    }
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.bytes()).unwrap()
    }
    pub fn bytes(&self) -> Vec<u8> {
        fs::read(&self.path).unwrap()
    }
    pub fn tree(&mut self) -> gpui::accesskit::TreeUpdate {
        self.visual
            .update(|window, cx| settings_editor::debug_a11y_snapshot(window, cx))
            .expect("rendered Settings semantics")
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.path.parent().unwrap());
    }
}

pub fn named<'a>(tree: &'a gpui::accesskit::TreeUpdate, label: &str) -> &'a gpui::accesskit::Node {
    &tree
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some(label))
        .unwrap_or_else(|| panic!("missing {label} in {tree:?}"))
        .1
}

// Resolve a control's production identity once, then inspect that exact node.
// TODO(a11y-headless-capture): also assert TreeUpdate.focus after GPUI supports capture.
// https://github.com/Riso-platform-factory/YARD/issues/82
pub fn control_id(
    tree: &gpui::accesskit::TreeUpdate,
    label: &str,
    role: gpui::Role,
) -> gpui::accesskit::NodeId {
    let ids: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, n)| n.label() == Some(label) && n.role() == role)
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(ids.len(), 1, "unique produced control {label}: {tree:?}");
    assert_ne!(ids[0], gpui::accesskit::NodeId(0));
    ids[0]
}

pub fn assert_native_focus(f: &mut Fixture, selector: &str) {
    assert!(f.visual.update(|window, cx| {
        settings_editor::debug_control_focus(window, cx, selector)
            .expect("rendered control")
            .is_focused(window)
    }));
}

pub fn control_at(
    f: &mut Fixture,
    tree: &gpui::accesskit::TreeUpdate,
    selector: &'static str,
    label: &str,
    role: gpui::Role,
) -> gpui::accesskit::NodeId {
    let bounds = f.visual.debug_bounds(selector).expect("rendered selector");
    let scale = f.visual.update(|w, _| w.scale_factor());
    let center = bounds.center();
    let x = f32::from(center.x) as f64 * scale as f64;
    let y = f32::from(center.y) as f64 * scale as f64;
    let ids: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, n)| {
            n.role() == role
                && n.label() == Some(label)
                && n.bounds()
                    .is_some_and(|b| b.x0 <= x && x <= b.x1 && b.y0 <= y && y <= b.y1)
        })
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(ids.len(), 1, "one produced control at {selector}");
    assert_ne!(ids[0], gpui::accesskit::NodeId(0));
    ids[0]
}
