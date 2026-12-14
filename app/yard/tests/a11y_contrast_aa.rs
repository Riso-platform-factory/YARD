mod contrast_support;

use contrast_support::audit_standard_surfaces;
use gpui::{App, TestAppContext};
use serde_json::json;
use yard_test::TestApp;
use yard_ui::active_theme;

fn audit(cx: &App, name: &str) {
    assert_eq!(active_theme(cx), name);
    audit_standard_surfaces(cx, name);
}

#[gpui::test]
fn bundled_dark_high_contrast_meets_aa_on_yard_surfaces(cx: &mut TestAppContext) {
    let name = "Dark High Contrast";
    let _app = TestApp::builder()
        .settings(json!({
            "theme": {"mode": "dark", "dark": name},
            "accessibility": {"high_contrast": "off"},
        }))
        .boot(cx);
    cx.read(|cx| audit(cx, name));
}

#[gpui::test]
fn bundled_light_high_contrast_meets_aa_on_yard_surfaces(cx: &mut TestAppContext) {
    let name = "Light High Contrast";
    let _app = TestApp::builder()
        .settings(json!({
            "theme": {"mode": "light", "light": name},
            "accessibility": {"high_contrast": "off"},
        }))
        .boot(cx);
    cx.read(|cx| audit(cx, name));
}
