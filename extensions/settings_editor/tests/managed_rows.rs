#![cfg(feature = "dev")]

//! Expected seam: `settings_editor::debug_a11y_snapshot(window, cx)` returns
//! `Option<gpui::accesskit::TreeUpdate>` from the active editor entity's current-frame
//! semantics, built by the same function used in the real accessibility attachment.
//! Managed value selectors are `managed:<section>.<field>`; `field:` remains an edit control.
//! Fixture sections deliberately put an ordinary editable sibling beside each policy field.

use gpui::{AppContext, IntoElement, Styled, TestAppContext, VisualTestContext};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use yard_settings::{PolicyRead, PolicySource, Settings, WriteOutcome, WriteRefusal};
use yard_shell::Extension;

const PROXY: &str = "http://managed-editor-canary.internal:8437";
static LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
#[schemars(extend("x-yard-page" = "appearance"))]
struct Theme {
    mode: String,
    enabled: bool,
}
impl Settings for Theme {
    const KEY: &'static str = "theme";
}
#[derive(Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
#[schemars(extend("x-yard-page" = "network", "x-yard-groups" = [
    {"key": "proxy", "fields": ["proxy"]}
]))]
struct Network {
    proxy: String,
    enabled: bool,
}
impl Settings for Network {
    const KEY: &'static str = "network";
}
#[derive(Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
#[schemars(extend("x-yard-page" = "general"))]
struct Updates {
    automatic: bool,
    enabled: bool,
}
impl Settings for Updates {
    const KEY: &'static str = "updates";
}
struct Source;
impl PolicySource for Source {
    fn name(&self) -> &'static str {
        "fake"
    }
    fn read(&self) -> PolicyRead {
        PolicyRead::Loaded(BTreeMap::from([
            ("ThemeMode".into(), json!("dark")),
            ("ProxyUrl".into(), json!(PROXY)),
            ("AutomaticUpdates".into(), json!(false)),
            (
                "UNKNOWN_EDITOR_CANARY".into(),
                json!("UNKNOWN_VALUE_CANARY"),
            ),
        ]))
    }
}
struct Card;
impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().size_full()
    }
}

struct Fixture {
    cx: TestAppContext,
    window: gpui::WindowHandle<yard_shell::Shell>,
    path: PathBuf,
    text: RecordingTextSystem,
    ext: Extension,
}
impl Fixture {
    fn new(locale: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "managed-editor-canary-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        fs::write(&path, json!({"language":{"locale":locale}, "theme":{"mode":"light","enabled":true},"network":{"proxy":"user-choice","enabled":true},"updates":{"automatic":true,"enabled":true}}).to_string()).unwrap();
        let text = RecordingTextSystem::default();
        let cx = TestAppContext::build_with_text_system(
            gpui::TestDispatcher::new(0),
            None,
            Arc::new(text.clone()),
        );
        let ext = cx.update(|cx| {
            yard_settings::init(cx);
            yard_settings::load_policies(cx, &Source);
            yard_settings::load(cx, path.clone());
            yard_settings::watch(cx);
            yard_i18n::init(cx);
            yard_i18n::set_system_locale_for_tests(cx, None);
            yard_ui::init(cx);
            yard_shell::bind_default_keys(cx);
            yard_ui::bind_text_input_keys(cx);
            let editor = Extension::new(cx, "settings_editor").unwrap();
            settings_editor::init(cx, &editor);
            let fixture = Extension::new(cx, "managed_fixture").unwrap();
            yard_settings::register_described::<Theme>(cx);
            yard_settings::register_described::<Network>(cx);
            yard_settings::register_described::<Updates>(cx);
            fixture.register(cx, "managed_fixture.card", &[], |_, _, _, cx| {
                cx.new(|_| Card).into()
            });
            fixture.place_root(cx, "root", "managed_fixture.card");
            fixture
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
        cx.simulate_window_resize(window.into(), gpui::size(gpui::px(1000.), gpui::px(800.)));
        let mut result = Self {
            cx,
            window,
            path,
            text,
            ext,
        };
        result
            .visual()
            .update(yard_ui::debug_enable_production_a11y);
        result.draw();
        result.visual().dispatch_action(settings_editor::Open);
        result.draw();
        result
    }
    fn visual(&self) -> VisualTestContext {
        VisualTestContext::from_window(self.window.into(), &self.cx)
    }
    fn draw(&mut self) {
        for _ in 0..2 {
            gpui::AnyWindowHandle::from(self.window)
                .update(&mut self.cx, |_, window, cx| {
                    window.simulate_next_frame(cx);
                    window.refresh();
                    let _ = window.draw(cx);
                })
                .unwrap();
            self.cx.run_until_parked();
        }
    }
    fn click(&mut self, selector: &'static str) {
        let mut visual = self.visual();
        let bounds = visual.debug_bounds(selector).expect(selector);
        visual.simulate_click(bounds.center(), gpui::Modifiers::default());
        self.draw();
    }
    fn lines(&mut self) -> String {
        self.text.clear(&self.cx);
        self.draw();
        self.text.snapshot().join("\n")
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.cx.quit();
        self.cx.run_until_parked();
        let _ = fs::remove_dir_all(self.path.parent().unwrap());
    }
}

// Inspect the payload of the shared producer, using its synthetic-child identity.
fn managed_value_id(parent: gpui::accesskit::NodeId) -> gpui::accesskit::NodeId {
    use std::hash::{Hash, Hasher};
    let mut hash = std::hash::DefaultHasher::new();
    parent.0.hash(&mut hash);
    "value".hash(&mut hash);
    gpui::accesskit::NodeId(hash.finish())
}
fn assert_managed_row_semantics(visual: &mut VisualTestContext, value: &str, message: &str) {
    let tree = visual
        .update(|window, cx| settings_editor::debug_a11y_snapshot(window, cx))
        .expect("current editor semantics");
    let mut by_id = std::collections::HashMap::with_capacity(tree.nodes.len());
    for (id, node) in &tree.nodes {
        assert!(
            by_id.insert(*id, node).is_none(),
            "duplicate node id {id:?} in debug_a11y_snapshot"
        );
    }
    let groups: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, node)| {
            node.role() == gpui::accesskit::Role::Group && node.description() == Some(message)
        })
        .collect();
    assert_eq!(
        groups.len(),
        1,
        "no managed rows left from another frame or editor"
    );
    assert_eq!(
        tree.nodes
            .iter()
            .filter(|(_, node)| node.description() == Some(message))
            .count(),
        1,
        "one managed description from this frame"
    );
    let (row_id, row) = groups[0];
    // S44 keeps policy semantics inside the same card row as the field title.
    let field = if value == "Dark" || value == "Tối" {
        "theme.mode"
    } else {
        "network.proxy"
    };
    let selector: &'static str = Box::leak(format!("settings-row:{field}").into_boxed_str());
    let bounds = visual
        .debug_bounds(selector)
        .expect("managed field remains a Settings row");
    let scale = visual.update(|w, _| f64::from(w.scale_factor()));
    let managed = row.bounds().expect("managed row bounds");
    assert!(
        managed.x0 >= f64::from(f32::from(bounds.left())) * scale - 1.
            && managed.x1 <= f64::from(f32::from(bounds.right())) * scale + 1.
    );
    assert_eq!(row.description(), Some(message));
    assert!(row.label().is_some_and(|label| !label.is_empty()));
    assert_eq!(
        row.value(),
        None,
        "managed Group row must have no value (the value belongs on its Label child)"
    );
    // TODO(a11y-headless-capture): restore Group.children == [Label id] when GPUI exposes the synthetic attachment it assembles.
    // https://github.com/Riso-platform-factory/YARD/issues/82
    let child_id = managed_value_id(*row_id);
    assert_ne!(child_id, *row_id, "managed Group row must not own itself");
    let child = by_id
        .get(&child_id)
        .expect("managed row Label child in snapshot");
    assert_eq!(child.role(), gpui::accesskit::Role::Label);
    assert_eq!(child.value(), Some(value));
    assert!(
        child.children().is_empty(),
        "managed Label child must carry its value directly without children"
    );
    let value_nodes: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, node)| node.value() == Some(value))
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(
        value_nodes,
        vec![child_id],
        "one managed value Label from this frame"
    );
    // Do not infer the absence of controls from this semantic-only snapshot.
    // That is checked against GPUI's rendered elements in the caller.
}

#[test]
fn attachment_and_snapshot_use_one_managed_semantics_builder() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut f = Fixture::new("en");
    f.visual().update(yard_ui::debug_enable_production_a11y);
    f.click("settings-nav:network");
    let mut visual = f.visual();
    assert_managed_row_semantics(&mut visual, PROXY, "Managed by your organization");
    let snapshot = visual
        .update(|w, cx| settings_editor::debug_a11y_snapshot(w, cx))
        .unwrap();
    let frames = visual.update(yard_ui::debug_take_production_a11y_updates);
    let payload = frames.last().expect("recorded production frame");
    for (id, node) in snapshot
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == gpui::Role::Group || n.value() == Some(PROXY))
    {
        let produced = &payload
            .nodes
            .iter()
            .find(|(candidate, _)| candidate == id)
            .expect("same production identity")
            .1;
        assert_eq!(produced.role(), node.role());
        assert_eq!(produced.label(), node.label());
        assert_eq!(produced.description(), node.description());
        assert_eq!(produced.value(), node.value());
    }
}

struct OtherModal(gpui::FocusHandle);
impl gpui::EventEmitter<gpui::DismissEvent> for OtherModal {}
impl gpui::Focusable for OtherModal {
    fn focus_handle(&self, _: &gpui::App) -> gpui::FocusHandle {
        self.0.clone()
    }
}
impl yard_ui::ModalView for OtherModal {}
impl gpui::Render for OtherModal {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().size_full()
    }
}

#[test]
fn snapshot_does_not_reuse_settings_rows_for_another_modal() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut f = Fixture::new("en");
    f.click("settings-nav:network");
    assert!(
        f.visual()
            .update(|window, cx| settings_editor::debug_a11y_snapshot(window, cx))
            .is_some()
    );
    f.visual().dispatch_action(yard_shell::ClosePage);
    f.draw();
    assert!(
        f.visual()
            .update(|window, cx| settings_editor::debug_a11y_snapshot(window, cx))
            .is_none()
    );
    f.visual().update(|window, cx| {
        f.ext
            .toggle_modal(window, cx, |_, cx| OtherModal(cx.focus_handle()));
        assert!(yard_shell::has_modal(window, cx));
    });
    f.draw();
    let snapshot = f
        .visual()
        .update(|window, cx| settings_editor::debug_a11y_snapshot(window, cx));
    assert!(
        snapshot.is_none_or(|tree| tree
            .nodes
            .iter()
            .all(|(_, node)| node.value() != Some(PROXY)
                && node.description() != Some("Managed by your organization"))),
        "another modal must not inherit settings rows"
    );
}

#[test]
fn snapshot_is_scoped_to_each_windows_editor() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut f = Fixture::new("en");
    f.click("settings-nav:network");
    let first = f.window;
    let second = {
        let __yard_open =
            f.cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        f.cx.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        f.cx.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    f.cx.simulate_window_resize(second.into(), gpui::size(gpui::px(1000.), gpui::px(800.)));
    f.window = second;
    f.visual().update(yard_ui::debug_enable_production_a11y);
    f.draw();
    f.visual().dispatch_action(settings_editor::Open);
    f.draw();
    f.click("settings-nav:appearance");
    for (window, expected, excluded) in [(first, PROXY, "Dark"), (second, "Dark", PROXY)] {
        f.window = window;
        f.draw();
        let tree = f
            .visual()
            .update(|window, cx| settings_editor::debug_a11y_snapshot(window, cx))
            .expect("this window's editor");
        assert!(
            tree.nodes
                .iter()
                .any(|(_, node)| node.value() == Some(expected))
        );
        assert!(
            tree.nodes
                .iter()
                .all(|(_, node)| node.value() != Some(excluded))
        );
    }
}

#[test]
fn rendered_editor_owner_is_released_on_dismiss_replace_and_window_close() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut failures = Vec::new();
    for ending in ["dismiss", "replace", "window-close"] {
        let mut f = Fixture::new("en");
        f.visual().dispatch_action(yard_shell::ClosePage);
        f.draw();
        let owner = std::rc::Rc::new(std::cell::RefCell::new(None));
        let recorded = owner.clone();
        let ext = f.ext.clone();
        f.visual().update(|window, cx| {
            f.ext.toggle_modal(window, cx, move |window, cx| {
                *recorded.borrow_mut() = Some(cx.weak_entity());
                settings_editor::SettingsEditor::new(ext, window, cx)
            });
        });
        f.draw();
        f.click("settings-nav:network");
        assert!(owner.borrow().as_ref().unwrap().upgrade().is_some());
        assert_managed_row_semantics(&mut f.visual(), PROXY, "Managed by your organization");
        f.visual().update(|window, cx| match ending {
            "dismiss" => {
                f.ext.hide_modal(window, cx);
            }
            "replace" => f
                .ext
                .toggle_modal(window, cx, |_, cx| OtherModal(cx.focus_handle())),
            "window-close" => window.remove_window(),
            _ => unreachable!(),
        });
        f.cx.run_until_parked();
        if ending != "window-close" {
            f.draw();
            if f.visual()
                .update(|window, cx| settings_editor::debug_a11y_snapshot(window, cx))
                .is_some()
            {
                failures.push(format!("{ending} must discard the editor snapshot"));
            }
        }
        if owner.borrow().as_ref().unwrap().upgrade().is_some() {
            failures.push(format!(
                "{ending} must not retain the rendered editor owner"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("; "));
}

// Capture a caller-owned strong handle independently of the modal layer's owner.
fn retain_network_editor(f: &mut Fixture) -> gpui::Entity<settings_editor::SettingsEditor> {
    f.visual().dispatch_action(yard_shell::ClosePage);
    f.draw();
    let owner = std::rc::Rc::new(std::cell::RefCell::new(None));
    let recorded = owner.clone();
    let ext = f.ext.clone();
    f.visual().update(|window, cx| {
        f.ext.toggle_modal(window, cx, move |window, cx| {
            *recorded.borrow_mut() = Some(cx.weak_entity());
            settings_editor::SettingsEditor::new(ext, window, cx)
        });
    });
    f.draw();
    f.click("settings-nav:network");
    assert_managed_row_semantics(&mut f.visual(), PROXY, "Managed by your organization");
    owner.borrow().as_ref().unwrap().upgrade().unwrap()
}

#[test]
fn retained_editor_hidden_then_window_closed_does_not_expose_rows_in_other_windows() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut f = Fixture::new("en");
    let held = retain_network_editor(&mut f);
    let closed_window = f.window;
    let others: Vec<_> = (0..2)
        .map(|_| {
            let __yard_open = f
                .cx
                .update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
            let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let __yard_out = __yard_slot.clone();
            f.cx.update(|__yard_cx| {
                __yard_cx
                    .spawn(async move |_| {
                        *__yard_out.borrow_mut() = Some(__yard_open.await);
                    })
                    .detach();
            });
            f.cx.run_until_parked();
            __yard_slot
                .borrow_mut()
                .take()
                .expect("window open task completed")
                .unwrap()
        })
        .collect();
    f.visual().update(|window, cx| {
        f.ext.hide_modal(window, cx);
        window.remove_window();
    });
    f.cx.run_until_parked();
    assert!(!f.cx.windows().contains(&closed_window.into()));
    // Keep the old entity alive throughout the other windows' snapshots.
    assert!(held.downgrade().upgrade().is_some());
    for &window in &others {
        f.window = window;
        f.visual().update(yard_ui::debug_enable_production_a11y);
        f.cx.simulate_window_resize(window.into(), gpui::size(gpui::px(1000.), gpui::px(800.)));
        f.draw();
        assert!(
            f.visual()
                .update(|window, cx| settings_editor::debug_a11y_snapshot(window, cx))
                .is_none(),
            "a window without an editor must not return the closed window's rows"
        );
    }
    f.window = others[0];
    f.visual().dispatch_action(settings_editor::Open);
    f.draw();
    f.click("settings-nav:appearance");
    assert_managed_row_semantics(&mut f.visual(), "Dark", "Managed by your organization");
    let snapshot = f
        .visual()
        .update(|window, cx| settings_editor::debug_a11y_snapshot(window, cx))
        .expect("the surviving window's editor");
    assert!(
        snapshot
            .nodes
            .iter()
            .all(|(_, node)| node.value() != Some(PROXY))
    );
    f.window = others[1];
    assert!(
        f.visual()
            .update(|window, cx| settings_editor::debug_a11y_snapshot(window, cx))
            .is_none()
    );
    drop(held);
    f.window = others[0];
    f.draw();
    assert_managed_row_semantics(&mut f.visual(), "Dark", "Managed by your organization");
}

#[test]
fn retained_editor_handle_does_not_make_dismissed_rows_current() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut f = Fixture::new("en");
    let held = retain_network_editor(&mut f);
    f.visual().simulate_keystrokes("escape");
    f.draw();
    assert!(
        !f.visual()
            .update(|window, cx| yard_shell::has_modal(window, cx))
    );
    let snapshot = f
        .visual()
        .update(|window, cx| settings_editor::debug_a11y_snapshot(window, cx));
    assert!(
        snapshot.is_none(),
        "dismissed editor must not have a current snapshot while its Entity is retained"
    );
    drop(held);
}

#[test]
fn retained_editor_handle_does_not_make_replaced_rows_current() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut failures = Vec::new();
    for replacement in ["other modal", "settings editor"] {
        let mut f = Fixture::new("en");
        let held = retain_network_editor(&mut f);
        let ext = f.ext.clone();
        f.visual().update(|window, cx| {
            if replacement == "other modal" {
                f.ext
                    .toggle_modal(window, cx, |_, cx| OtherModal(cx.focus_handle()));
            } else {
                // Toggling the same type only closes it. Hide and open within
                // one update so the next drawn frame contains the new editor.
                f.ext.hide_modal(window, cx);
                f.ext.toggle_modal(window, cx, move |window, cx| {
                    settings_editor::SettingsEditor::new(ext, window, cx)
                });
            }
            assert!(yard_shell::has_modal(window, cx));
        });
        f.draw();
        let snapshot = f
            .visual()
            .update(|window, cx| settings_editor::debug_a11y_snapshot(window, cx));
        if snapshot.as_ref().is_some_and(|tree| {
            tree.nodes
                .iter()
                .any(|(_, node)| node.value() == Some(PROXY))
        }) {
            failures.push(format!(
                "{replacement} must not return the retained editor's proxy row"
            ));
        }
        if replacement == "other modal" && snapshot.is_some() {
            failures.push("non-settings replacement must have no settings snapshot".into());
        }
        if replacement == "settings editor" {
            f.click("settings-nav:appearance");
            assert_managed_row_semantics(&mut f.visual(), "Dark", "Managed by your organization");
        }
        // Releasing the old editor must also leave the new registration intact.
        drop(held);
        f.draw();
        if replacement == "settings editor" {
            assert_managed_row_semantics(&mut f.visual(), "Dark", "Managed by your organization");
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("; "));
}

#[test]
fn retained_editor_handle_does_not_make_reopened_rows_stale() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut f = Fixture::new("en");
    let held = retain_network_editor(&mut f);
    f.visual().simulate_keystrokes("escape");
    f.draw();
    assert!(
        !f.visual()
            .update(|window, cx| yard_shell::has_modal(window, cx))
    );
    // Check the closed frame too, but finish exercising reopening even when
    // this frame exposes the old rows. No sleeps or watcher timing is involved.
    let dismissed_snapshot = f
        .visual()
        .update(|window, cx| settings_editor::debug_a11y_snapshot(window, cx));
    f.visual().dispatch_action(settings_editor::Open);
    f.draw();
    let initial = f
        .visual()
        .update(|window, cx| settings_editor::debug_a11y_snapshot(window, cx))
        .expect("new editor's first drawn frame");
    assert!(
        initial
            .nodes
            .iter()
            .all(|(_, node)| node.value() != Some(PROXY)),
        "reopening must immediately replace the retained editor's rows"
    );
    f.click("settings-nav:appearance");
    assert_managed_row_semantics(&mut f.visual(), "Dark", "Managed by your organization");
    let reopened = f
        .visual()
        .update(|window, cx| settings_editor::debug_a11y_snapshot(window, cx))
        .expect("reopened editor's current rows");
    assert!(
        reopened
            .nodes
            .iter()
            .all(|(_, node)| node.value() != Some(PROXY)),
        "reopened editor must exclude the retained editor's proxy row"
    );
    drop(held);
    f.draw();
    assert_managed_row_semantics(&mut f.visual(), "Dark", "Managed by your organization");
    assert!(
        dismissed_snapshot.is_none(),
        "dismissed frame before reopening must not expose the retained editor's rows"
    );
}

#[test]
fn locked_rows_show_effective_values_localized_description_and_no_controls() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("locales");
    let en: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("en.json")).unwrap()).unwrap();
    let key = en
        .as_object()
        .unwrap()
        .iter()
        .find(|(_, v)| v.as_str() == Some("Managed by your organization"))
        .map(|(k, _)| k)
        .expect("English managed message in catalog");
    let vi: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("vi.json")).unwrap()).unwrap();
    let translated = vi[key].as_str().expect("Vietnamese managed message");
    assert_ne!(translated, "Managed by your organization");
    for (locale, message) in [("en", "Managed by your organization"), ("vi", translated)] {
        let mut f = Fixture::new(locale);
        for (section, field, value) in [
            ("theme", "mode", if locale == "vi" { "Tối" } else { "Dark" }),
            ("network", "proxy", PROXY),
        ] {
            f.click(if section == "theme" {
                "settings-nav:appearance"
            } else {
                "settings-nav:network"
            });
            let lines = f.lines();
            assert!(lines.contains(value) && lines.contains(message), "{lines}");
            let mut visual = f.visual();
            assert!(
                visual
                    .debug_bounds(Box::leak(
                        format!("managed:{section}.{field}").into_boxed_str()
                    ))
                    .is_some()
            );
            // These selectors come from GPUI's rendered_frame.debug_bounds,
            // populated by the elements actually prepainted in this window.
            // Check deployed edit/reset elements here, never by filtering the
            // semantic snapshot down to managed nodes. Editable siblings below
            // are positive controls for the same selectors and render frame.
            assert!(
                visual
                    .debug_bounds(Box::leak(
                        format!("field:{section}.{field}").into_boxed_str()
                    ))
                    .is_none()
            );
            assert!(
                visual
                    .debug_bounds(Box::leak(
                        format!("reset:{section}.{field}").into_boxed_str()
                    ))
                    .is_none()
            );
            assert_managed_row_semantics(&mut visual, value, message);
            let sibling = if section == "theme" {
                "field:theme.enabled"
            } else {
                "field:network.enabled"
            };
            let reset = if section == "theme" {
                "reset:theme.enabled"
            } else {
                "reset:network.enabled"
            };
            assert!(visual.debug_bounds(sibling).is_some());
            assert!(visual.debug_bounds(reset).is_some());
            f.click(sibling);
            f.cx.read(|cx| {
                assert_eq!(
                    yard_settings::described_sections(cx)
                        .into_iter()
                        .find(|s| s.key == section)
                        .unwrap()
                        .value["enabled"],
                    json!(false)
                )
            });
            let task =
                f.cx.update(|cx| yard_settings::write_value(cx, section, "enabled", json!(true)));
            assert_eq!(settle(&f.cx, task), WriteOutcome::Written);
            f.draw();
            f.click(reset);
            let saved: serde_json::Value =
                serde_json::from_slice(&fs::read(&f.path).unwrap()).unwrap();
            assert!(saved[section].get("enabled").is_none());
        }
    }
}

#[test]
fn refused_other_caller_and_external_file_reload_keep_policy_values_in_rows() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut f = Fixture::new("en");
    let before = fs::read(&f.path).unwrap();

    for (section, field) in [("theme", "mode"), ("network", "proxy")] {
        let (write_task, reset_task) = f.cx.update(|cx| {
            assert!(yard_settings::is_managed(cx, section, field));
            (
                yard_settings::write_value(cx, section, field, json!("light")),
                yard_settings::reset_value(cx, section, field),
            )
        });
        assert_eq!(
            settle(&f.cx, write_task),
            WriteOutcome::Refused(WriteRefusal::Managed)
        );
        assert_eq!(
            settle(&f.cx, reset_task),
            WriteOutcome::Refused(WriteRefusal::Managed)
        );
    }
    assert_eq!(fs::read(&f.path).unwrap(), before);
    fs::write(
        &f.path,
        r#"{"theme":{"mode":"system"},"network":{"proxy":"outside-edit"}}"#,
    )
    .unwrap();
    f.cx.executor().advance_clock(Duration::from_secs(1));
    f.cx.run_until_parked();
    for (selector, value) in [
        ("settings-nav:appearance", "Dark"),
        ("settings-nav:network", PROXY),
    ] {
        f.click(selector);
        assert!(f.lines().contains(value));
    }
}

use gpui::{
    Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId, LineLayout, NoopTextSystem,
    Pixels, PlatformTextSystem, RenderGlyphParams, Result, Size, TextRenderingMode,
};
use std::borrow::Cow;
#[derive(Clone, Default)]
struct RecordingTextSystem {
    lines: Arc<Mutex<Vec<String>>>,
}

impl RecordingTextSystem {
    fn clear(&self, cx: &TestAppContext) {
        self.lines.lock().unwrap_or_else(|e| e.into_inner()).clear();
        cx.read(|cx| cx.text_system().add_fonts(vec![]).unwrap());
    }

    fn snapshot(&self) -> Vec<String> {
        self.lines.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl PlatformTextSystem for RecordingTextSystem {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        NoopTextSystem.add_fonts(fonts)
    }

    fn all_font_names(&self) -> Vec<String> {
        NoopTextSystem.all_font_names()
    }

    fn font_id(&self, descriptor: &Font) -> Result<FontId> {
        NoopTextSystem.font_id(descriptor)
    }

    fn font_metrics(&self, font_id: FontId) -> FontMetrics {
        NoopTextSystem.font_metrics(font_id)
    }

    fn typographic_bounds(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Bounds<f32>> {
        NoopTextSystem.typographic_bounds(font_id, glyph_id)
    }

    fn advance(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Size<f32>> {
        NoopTextSystem.advance(font_id, glyph_id)
    }

    fn glyph_for_char(&self, font_id: FontId, ch: char) -> Option<GlyphId> {
        NoopTextSystem.glyph_for_char(font_id, ch)
    }

    fn glyph_raster_bounds(&self, params: &RenderGlyphParams) -> Result<Bounds<DevicePixels>> {
        NoopTextSystem.glyph_raster_bounds(params)
    }

    fn rasterize_glyph(
        &self,
        params: &RenderGlyphParams,
        raster_bounds: Bounds<DevicePixels>,
    ) -> Result<(Size<DevicePixels>, Vec<u8>)> {
        NoopTextSystem.rasterize_glyph(params, raster_bounds)
    }

    fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
        self.lines
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(text.to_owned());
        NoopTextSystem.layout_line(text, font_size, runs)
    }

    fn recommended_rendering_mode(&self, font_id: FontId, font_size: Pixels) -> TextRenderingMode {
        NoopTextSystem.recommended_rendering_mode(font_id, font_size)
    }
}

use gpui::{Hsla, Quad, px};
fn has_border(quad: &Quad) -> bool {
    quad.border_widths.top.as_f32() > 0.
        || quad.border_widths.right.as_f32() > 0.
        || quad.border_widths.bottom.as_f32() > 0.
        || quad.border_widths.left.as_f32() > 0.
}

fn has_focus_ring_in(
    quads: &[Quad],
    bounds: Bounds<Pixels>,
    scale_factor: f32,
    border_focused: Hsla,
) -> bool {
    const TOLERANCE: f32 = 4.0;
    quads.iter().any(|quad| {
        if quad.border_color != border_focused || !has_border(quad) {
            return false;
        }
        let in_pixels = quad.bounds.map(|edge| px(edge.as_f32() / scale_factor));
        f32::from(in_pixels.left()) >= f32::from(bounds.left()) - TOLERANCE
            && f32::from(in_pixels.top()) >= f32::from(bounds.top()) - TOLERANCE
            && f32::from(in_pixels.right()) <= f32::from(bounds.right()) + TOLERANCE
            && f32::from(in_pixels.bottom()) <= f32::from(bounds.bottom()) + TOLERANCE
    })
}

fn ring_visible_on(visual: &mut VisualTestContext, selector: &'static str) -> bool {
    let Some(bounds) = visual.debug_bounds(selector) else {
        return false;
    };
    let (quads, scale, border_focused) = visual.update(|window, cx| {
        (
            window.painted_quads(),
            window.scale_factor(),
            yard_ui::palette(cx).border_focused,
        )
    });
    has_focus_ring_in(&quads, bounds, scale, border_focused)
}

fn focused_selector(
    visual: &mut VisualTestContext,
    candidates: &[&'static str],
) -> Option<&'static str> {
    candidates
        .iter()
        .copied()
        .find(|selector| ring_visible_on(visual, selector))
}

#[allow(dead_code)] // Debug formatting checks every captured field for leaks.
#[derive(Clone, Debug)]
struct SpanRecord {
    target: &'static str,
    id: u64,
    parent: Option<u64>,
    entered: bool,
    level: tracing::Level,
    name: &'static str,
    fields: BTreeMap<&'static str, String>,
}

#[allow(dead_code)] // Debug formatting checks every captured field for leaks.
#[derive(Clone, Debug)]
struct EventRecord {
    stack: Vec<u64>,
    level: tracing::Level,
    target: &'static str,
    message: Option<String>,
    fields: BTreeMap<&'static str, String>,
}

#[derive(Default)]
struct Captured {
    spans: BTreeMap<u64, SpanRecord>,
    entered: Vec<u64>,
    events: Vec<EventRecord>,
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Captured>>);

#[derive(Default)]
struct Fields {
    message: Option<String>,
    values: BTreeMap<&'static str, String>,
}

impl Fields {
    fn insert(&mut self, field: &tracing::field::Field, value: String) {
        if field.name() == "message" {
            self.message = Some(value);
        } else {
            self.values.insert(field.name(), value);
        }
    }
}

impl tracing::field::Visit for Fields {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.insert(field, value.to_owned());
    }

    fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
        self.insert(field, value.to_string());
    }

    fn record_i64(&mut self, field: &tracing::field::Field, value: i64) {
        self.insert(field, value.to_string());
    }

    fn record_bool(&mut self, field: &tracing::field::Field, value: bool) {
        self.insert(field, value.to_string());
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.insert(field, format!("{value:?}"));
    }
}

impl tracing::Subscriber for Trace {
    fn register_callsite(
        &self,
        _: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::sometimes()
    }

    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        let mut captured = self.0.lock().unwrap();
        let id = captured.spans.len() as u64 + 1;
        let parent = captured.entered.last().copied();
        captured.spans.insert(
            id,
            SpanRecord {
                target: attributes.metadata().target(),
                id,
                parent,
                entered: false,
                level: *attributes.metadata().level(),
                name: attributes.metadata().name(),
                fields: fields.values,
            },
        );
        tracing::span::Id::from_u64(id)
    }

    fn record(&self, span: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let mut fields = Fields::default();
        values.record(&mut fields);
        if let Some(record) = self.0.lock().unwrap().spans.get_mut(&span.into_u64()) {
            record.fields.extend(fields.values);
        }
    }

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        let mut captured = self.0.lock().unwrap();
        let stack = captured.entered.clone();
        captured.events.push(EventRecord {
            stack,
            level: *event.metadata().level(),
            target: event.metadata().target(),
            message: fields.message,
            fields: fields.values,
        });
    }

    fn enter(&self, id: &tracing::span::Id) {
        let id = id.into_u64();
        let mut captured = self.0.lock().unwrap();
        if let Some(span) = captured.spans.get_mut(&id) {
            span.entered = true;
        }
        captured.entered.push(id);
    }

    fn exit(&self, id: &tracing::span::Id) {
        assert_eq!(self.0.lock().unwrap().entered.pop(), Some(id.into_u64()));
    }
}

static DIAGNOSTICS: Mutex<Vec<(log::Level, String)>> = Mutex::new(Vec::new());

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("settings_editor")
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            DIAGNOSTICS
                .lock()
                .unwrap()
                .push((record.level(), record.args().to_string()));
        }
    }

    fn flush(&self) {}
}

#[test]
fn tab_reaches_editable_sibling_and_reset_but_never_a_managed_edit_control() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut f = Fixture::new("en");
    for (section, sibling, reset, locked) in [
        (
            "settings-nav:appearance",
            "field:theme.enabled",
            "reset:theme.enabled",
            "field:theme.mode",
        ),
        (
            "settings-nav:network",
            "field:network.enabled",
            "reset:network.enabled",
            "field:network.proxy",
        ),
    ] {
        f.click(section);
        let mut visual = f.visual();
        assert!(
            visual.debug_bounds(locked).is_none(),
            "managed rows contain no edit control"
        );
        let mut visited = Vec::new();
        let mut first = None;
        for _ in 0..40 {
            visual.simulate_keystrokes("tab");
            f.draw();
            let focused = visual.update(|window, cx| window.focused(cx));
            if first.is_none() {
                first = focused.clone();
            } else if first == focused {
                break;
            }
            if let Some(selector) =
                focused_selector(&mut visual, &[section, sibling, reset, locked])
            {
                visited.push(selector);
            }
        }
        assert_eq!(
            visited.iter().filter(|&&s| s == sibling).count(),
            1,
            "{visited:?}"
        );
        assert_eq!(
            visited.iter().filter(|&&s| s == reset).count(),
            1,
            "{visited:?}"
        );
        assert_eq!(
            visited.iter().filter(|&&s| s == section).count(),
            1,
            "active section stays reachable: {visited:?}"
        );
        assert!(!visited.contains(&locked));
    }
}

#[test]
fn editor_logging_redacts_policy_inputs_over_twenty_runs() {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        log::set_logger(&Diagnostics).unwrap();
        log::set_max_level(log::LevelFilter::Trace);
    });
    for _ in 0..20 {
        DIAGNOSTICS.lock().unwrap().clear();
        let trace = Trace::default();
        let trace_for_capture = trace.clone();
        tracing::subscriber::with_default(trace_for_capture, || {
            tracing::callsite::rebuild_interest_cache();
            let mut f = Fixture::new("en");
            for section in ["settings-nav:appearance", "settings-nav:network"] {
                f.click(section);
                f.lines();
            }
            let task = f.cx.update(|cx| {
                yard_settings::write_value(cx, "network", "proxy", json!("outside-value-canary"))
            });
            let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let out = slot.clone();
            f.cx.update(|cx| {
                cx.spawn(async move |_| {
                    *out.borrow_mut() = Some(task.await);
                })
                .detach();
            });
            f.cx.run_until_parked();
            assert_eq!(
                slot.borrow_mut().take().expect("task did not complete"),
                WriteOutcome::Refused(WriteRefusal::Managed)
            );
            fs::write(&f.path, r#"{"network":{"proxy":"outside-value-canary"}}"#).unwrap();
            f.cx.executor().advance_clock(Duration::from_secs(1));
            f.cx.run_until_parked();
            f.draw();
            let captured = trace.0.lock().unwrap();
            let output = format!(
                "{:?}{:?}{:?}",
                captured
                    .spans
                    .values()
                    .filter(|span| span.target.starts_with("settings_editor"))
                    .collect::<Vec<_>>(),
                captured
                    .events
                    .iter()
                    .filter(|event| event.target.starts_with("settings_editor"))
                    .collect::<Vec<_>>(),
                *DIAGNOSTICS.lock().unwrap()
            );
            for secret in [
                PROXY,
                "dark",
                "managed-editor-canary.internal",
                "8437",
                "UNKNOWN_EDITOR_CANARY",
                "UNKNOWN_VALUE_CANARY",
                "outside-value-canary",
                f.path.to_str().unwrap(),
            ] {
                assert!(!output.contains(secret), "editor log leaked {secret}");
            }
        });
    }
}

struct ManagedRowExpectation {
    section_selector: &'static str,
    managed_selector: &'static str,
    field_selector: &'static str,
    reset_selector: &'static str,
    title: &'static str,
    value: &'static str,
}

// YARD#43: on Linux, AccessKit's AT-SPI adapter drops string Node::value on Role::Group
// because Group does not support text ranges and does not derive its name from value.
// Contract form: the managed row is a Role::Group with the field's localized label, the
// localized "Managed by your organization" description, and no value; it owns one
// Role::Label child whose Node::value is the value in effect in the editor's words.
fn assert_managed_rows_readable_on_every_system(
    locale: &str,
    managed_message: &str,
    rows: &[ManagedRowExpectation],
) {
    let _lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut f = Fixture::new(locale);
    let mut failures = Vec::new();
    let forbidden_actions = [
        gpui::accesskit::Action::Click,
        gpui::accesskit::Action::SetValue,
        gpui::accesskit::Action::ReplaceSelectedText,
        gpui::accesskit::Action::Increment,
        gpui::accesskit::Action::Decrement,
        gpui::accesskit::Action::Expand,
        gpui::accesskit::Action::Collapse,
        gpui::accesskit::Action::CustomAction,
    ];
    let forbidden_roles = [
        gpui::accesskit::Role::Button,
        gpui::accesskit::Role::CheckBox,
        gpui::accesskit::Role::Switch,
        gpui::accesskit::Role::ComboBox,
        gpui::accesskit::Role::EditableComboBox,
        gpui::accesskit::Role::TextInput,
        gpui::accesskit::Role::MultilineTextInput,
        gpui::accesskit::Role::SearchInput,
        gpui::accesskit::Role::NumberInput,
        gpui::accesskit::Role::Slider,
        gpui::accesskit::Role::SpinButton,
        gpui::accesskit::Role::RadioButton,
        gpui::accesskit::Role::MenuItem,
    ];

    for expected in rows {
        f.click(expected.section_selector);
        let lines = f.lines();
        if !lines.contains(expected.title)
            || !lines.contains(expected.value)
            || !lines.contains(managed_message)
        {
            failures.push(format!(
                "{locale} {}: visible lines must still show {:?}, {:?}, and {:?}; got {lines:?}",
                expected.managed_selector, expected.title, expected.value, managed_message
            ));
        }

        let mut visual = f.visual();
        if visual.debug_bounds(expected.managed_selector).is_none() {
            failures.push(format!(
                "{locale} {}: missing managed row element",
                expected.managed_selector
            ));
        }
        if visual.debug_bounds(expected.field_selector).is_some() {
            failures.push(format!(
                "{locale} {}: managed row must have no edit control ({})",
                expected.managed_selector, expected.field_selector
            ));
        }
        if visual.debug_bounds(expected.reset_selector).is_some() {
            failures.push(format!(
                "{locale} {}: managed row must have no reset control ({})",
                expected.managed_selector, expected.reset_selector
            ));
        }

        let tree = visual
            .update(|window, cx| settings_editor::debug_a11y_snapshot(window, cx))
            .expect("current editor semantics");
        let mut by_id = std::collections::HashMap::with_capacity(tree.nodes.len());
        for (id, node) in &tree.nodes {
            assert!(
                by_id.insert(*id, node).is_none(),
                "duplicate node id {id:?} in debug_a11y_snapshot"
            );
        }

        let managed_bounds = visual
            .debug_bounds(expected.managed_selector)
            .expect("managed row bounds");
        let scale = visual.update(|window, _| f64::from(window.scale_factor()));
        let matching: Vec<_> = tree
            .nodes
            .iter()
            .filter(|(_, node)| {
                node.role() == gpui::accesskit::Role::Group
                    && node.label() == Some(expected.title)
                    && node.bounds().is_some_and(|bounds| {
                        bounds.x0 >= f64::from(f32::from(managed_bounds.left())) * scale - 1.
                            && bounds.y0 >= f64::from(f32::from(managed_bounds.top())) * scale - 1.
                            && bounds.x1
                                <= f64::from(f32::from(managed_bounds.right())) * scale + 1.
                            && bounds.y1
                                <= f64::from(f32::from(managed_bounds.bottom())) * scale + 1.
                    })
            })
            .collect();
        if matching.len() != 1 {
            failures.push(format!(
                "{locale} {}: expected 1 Group row labeled {:?}, found {}: {:?}",
                expected.managed_selector,
                expected.title,
                matching.len(),
                tree.nodes
            ));
            continue;
        }
        let (row_id, row) = matching[0];

        if row.description() != Some(managed_message) {
            failures.push(format!(
                "{locale} {}: Group description must be {:?}, got {:?}",
                expected.managed_selector,
                managed_message,
                row.description()
            ));
        }
        if row.value().is_some() {
            failures.push(format!(
                "{locale} {}: managed Group row must have no value, got {:?}",
                expected.managed_selector,
                row.value()
            ));
        }

        let mut descendants = Vec::new();
        let mut stack: Vec<_> = vec![managed_value_id(*row_id)];
        let mut visited = std::collections::HashSet::from([*row_id]);
        while let Some(id) = stack.pop() {
            assert!(
                visited.insert(id),
                "{locale} {}: cycle in accessibility children at {id:?}",
                expected.managed_selector
            );
            let child = *by_id.get(&id).unwrap_or_else(|| {
                panic!(
                    "{locale} {}: missing child node {id:?} in debug_a11y_snapshot",
                    expected.managed_selector
                )
            });
            descendants.push(child);
            if child.role() != gpui::accesskit::Role::Group {
                stack.extend(child.children().iter().rev().copied());
            }
        }

        for node in std::iter::once(row).chain(descendants.iter().copied()) {
            for action in forbidden_actions {
                if node.supports_action(action) {
                    failures.push(format!(
                        "{locale} {}: managed row must not expose action {action:?}: {node:?}",
                        expected.managed_selector
                    ));
                }
            }
            if forbidden_roles.contains(&node.role()) {
                failures.push(format!(
                    "{locale} {}: managed row must not expose interactive role {:?}: {node:?}",
                    expected.managed_selector,
                    node.role()
                ));
            }
        }

        // TODO(a11y-headless-capture): restore the assertion that GPUI attaches exactly this synthetic Label to the Group.
        // https://github.com/Riso-platform-factory/YARD/issues/82
        let child = by_id[&managed_value_id(*row_id)];
        if child.role() != gpui::accesskit::Role::Label
            || child.value() != Some(expected.value)
            || !child.children().is_empty()
        {
            failures.push(format!(
                "{locale} {} ({:?}): child must be Role::Label with value {:?} and no children; got role={:?}, value={:?}, children={:?}",
                expected.managed_selector,
                expected.title,
                expected.value,
                child.role(),
                child.value(),
                child.children()
            ));
        }
    }

    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn managed_rows_expose_readable_values_on_every_system_in_english() {
    assert_managed_rows_readable_on_every_system(
        "en",
        "Managed by your organization",
        &[
            ManagedRowExpectation {
                section_selector: "settings-nav:appearance",
                managed_selector: "managed:theme.mode",
                field_selector: "field:theme.mode",
                reset_selector: "reset:theme.mode",
                title: "Mode",
                value: "Dark",
            },
            ManagedRowExpectation {
                section_selector: "settings-nav:network",
                managed_selector: "managed:network.proxy",
                field_selector: "field:network.proxy",
                reset_selector: "reset:network.proxy",
                title: "Proxy",
                value: PROXY,
            },
            ManagedRowExpectation {
                section_selector: "settings-nav:general",
                managed_selector: "managed:updates.automatic",
                field_selector: "field:updates.automatic",
                reset_selector: "reset:updates.automatic",
                title: "Automatic updates",
                value: "Off",
            },
        ],
    );
}

#[test]
fn managed_rows_expose_readable_values_on_every_system_in_vietnamese() {
    assert_managed_rows_readable_on_every_system(
        "vi",
        "Được quản lý bởi tổ chức của bạn",
        &[
            ManagedRowExpectation {
                section_selector: "settings-nav:appearance",
                managed_selector: "managed:theme.mode",
                field_selector: "field:theme.mode",
                reset_selector: "reset:theme.mode",
                title: "Chế độ",
                value: "Tối",
            },
            ManagedRowExpectation {
                section_selector: "settings-nav:network",
                managed_selector: "managed:network.proxy",
                field_selector: "field:network.proxy",
                reset_selector: "reset:network.proxy",
                title: "Máy chủ proxy",
                value: PROXY,
            },
            ManagedRowExpectation {
                section_selector: "settings-nav:general",
                managed_selector: "managed:updates.automatic",
                field_selector: "field:updates.automatic",
                reset_selector: "reset:updates.automatic",
                title: "Tự động cập nhật",
                value: "Tắt",
            },
        ],
    );
}

fn settle<T: 'static>(cx: &TestAppContext, task: gpui::Task<T>) -> T {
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
}
