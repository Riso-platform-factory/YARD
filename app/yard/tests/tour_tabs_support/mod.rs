#![allow(dead_code)]

#[allow(dead_code)]
#[path = "../../../../crates/yard_ui/tests/support/a11y.rs"]
pub mod a11y;
use gpui::{TestAppContext, VisualTestContext};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    path::{Path, PathBuf},
};
use yard_test::{TestApp, TestAppBuilder, Trace};

pub mod driver;
pub mod expected;
pub use expected::*;

// Each binary uses capture_trace/capture_logs for every test that boots GPUI.
// These guards must be created inside the capture closure (the shared lock).
pub struct Environment(Vec<(OsString, Option<OsString>)>);
impl Environment {
    pub fn new(values: &[(&str, &str)]) -> Self {
        let mut keys: Vec<String> = EXPECTED.iter().map(|e| e.variable.into()).collect();
        keys.extend(
            [
                "LAYOUT_GUEST",
                "LAYOUT_INSPECTOR",
                "YARD_POLICY_FILE",
                "YARD_HOME",
            ]
            .map(String::from),
        );
        keys.extend(values.iter().map(|(k, _)| k.to_string()));
        keys.sort();
        keys.dedup();
        let saved = keys
            .into_iter()
            .map(|key| {
                let old = std::env::var_os(&key);
                // SAFETY: all tests in this binary hold yard_test's capture lock.
                unsafe {
                    std::env::remove_var(&key);
                }
                (key.into(), old)
            })
            .collect();
        for (key, value) in values {
            // SAFETY: same capture lock, held until this guard drops.
            unsafe {
                std::env::set_var(key, value);
            }
        }
        Self(saved)
    }
}
impl Drop for Environment {
    fn drop(&mut self) {
        for (key, old) in &self.0 {
            // SAFETY: the capture lock still encloses this guard.
            unsafe {
                match old {
                    Some(v) => std::env::set_var(key, v),
                    None => std::env::remove_var(key),
                }
            }
        }
    }
}

pub fn builder(locale: &str) -> TestAppBuilder {
    let mut builder = TestApp::builder()
        .application(yard::startup::application())
        .settings(serde_json::json!({"language":{"locale":locale}}));
    for (name, init) in driver::instrument_extensions(&yard::dev::extensions()) {
        builder = builder.extension(name, init);
    }
    builder
}
pub fn boot(cx: &mut TestAppContext) -> TestApp {
    let app = builder("en").boot(cx);
    crate::window_bars_support::resize(app.window().into(), cx, 1400., 1800.);
    app
}
pub fn selector(value: impl Into<String>) -> &'static str {
    Box::leak(value.into().into_boxed_str())
}
pub fn open(app: &TestApp, cx: &mut TestAppContext, name: &str) {
    let id = format!("tour:{name}");
    driver::open_page(app.window().into(), cx, name);
    app.draw(cx);
    assert!(
        app.visual(cx)
            .update(|window, cx| yard_shell::open_pages(window, cx))
            .contains(&id),
        "tour page {id} must be registered without its variable"
    );
}
pub fn close(app: &TestApp, cx: &mut TestAppContext, name: &str) {
    driver::close_page(app.window().into(), cx, name);
    app.draw(cx);
}
pub fn click(app: &TestApp, cx: &mut TestAppContext, id: impl Into<String>) {
    let mut visual = app.visual(cx);
    let id = selector(id);
    assert!(
        visual.debug_bounds(id).is_some(),
        "missing contract selector {id}"
    );
    crate::window_bars_support::click(&mut visual, id);
    app.draw(cx);
}
pub fn nodes(
    app: &TestApp,
    cx: &mut TestAppContext,
) -> Vec<(gpui::accesskit::NodeId, gpui::accesskit::Node)> {
    app.visual(cx).simulate_accessibility_activation();
    app.draw(cx);
    app.visual(cx)
        .update(|window, _| a11y::last_tree(window))
        .nodes
}
pub fn click_named(app: &TestApp, cx: &mut TestAppContext, label: &str) {
    let bounds = nodes(app, cx)
        .iter()
        .find(|(_, node)| node.role() == gpui::Role::Button && node.label() == Some(label))
        .and_then(|(_, node)| node.bounds())
        .unwrap_or_else(|| panic!("missing button {label}"));
    let scale = app.visual(cx).update(|window, _| window.scale_factor()) as f64;
    app.visual(cx).simulate_click(
        gpui::point(
            gpui::px(((bounds.x0 + bounds.x1) / 2. / scale) as f32),
            gpui::px(((bounds.y0 + bounds.y1) / 2. / scale) as f32),
        ),
        Default::default(),
    );
    app.draw(cx);
}
pub fn selected(app: &TestApp, cx: &mut TestAppContext, title: &str) {
    assert!(
        nodes(app, cx)
            .iter()
            .any(|(_, n)| n.role() == gpui::Role::Tab
                && n.label() == Some(title)
                && n.is_selected() == Some(true)),
        "selected tab {title}"
    );
}

pub fn activate_case(app: &TestApp, cx: &mut TestAppContext, case: &str) {
    let tree = nodes(app, cx);
    let bounds = tree
        .iter()
        .find(|(_, n)| n.role() == gpui::Role::Tab && n.label() == Some(case))
        .and_then(|(_, n)| n.bounds())
        .unwrap_or_else(|| panic!("missing accessible case tab {case}"));
    let scale = app.visual(cx).update(|window, _| window.scale_factor()) as f64;
    app.visual(cx).simulate_click(
        gpui::point(
            gpui::px(((bounds.x0 + bounds.x1) / 2. / scale) as f32),
            gpui::px(((bounds.y0 + bounds.y1) / 2. / scale) as f32),
        ),
        Default::default(),
    );
    app.draw(cx);
}
pub fn group(trace: &Trace, name: &str, level: tracing::Level, fields: &[(&str, &str)]) {
    assert!(
        trace.groups().iter().any(|g| g.name == name
            && g.level == level
            && fields
                .iter()
                .all(|(k, v)| g.fields.get(*k).map(String::as_str) == Some(*v))),
        "missing {name} {level} {fields:?}; groups: {:?}",
        trace.groups()
    );
}
pub fn type_text(visual: &mut VisualTestContext, text: &str) {
    visual.simulate_input(text);
    visual.run_until_parked();
}
pub type Files = BTreeMap<PathBuf, Vec<u8>>;
pub fn files(root: &Path) -> Files {
    fn visit(root: &Path, dir: &Path, out: &mut Files) {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries {
                let p = entry.unwrap().path();
                if p.is_dir() {
                    visit(root, &p, out);
                } else {
                    out.insert(
                        p.strip_prefix(root).unwrap().into(),
                        std::fs::read(&p).unwrap(),
                    );
                }
            }
        }
    }
    let mut out = Files::new();
    visit(root, root, &mut out);
    out
}
