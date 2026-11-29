use gpui::{App, Rgba, TestAppContext};
use serde_json::json;
use yard_test::TestApp;
use yard_ui::{active_theme, color};

fn rgba(cx: &App, id: &str) -> Rgba {
    Rgba::from(color(id, cx).unwrap_or_else(|| panic!("missing audited color {id}")))
}

fn channels(color: Rgba) -> [f64; 3] {
    [color.r, color.g, color.b].map(f64::from)
}

// WCAG 2.1 relative luminance for sRGB, after compositing the paint colors.
fn luminance(channels: [f64; 3]) -> f64 {
    let [r, g, b] = channels.map(|channel| {
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn over(color: Rgba, background: [f64; 3]) -> [f64; 3] {
    let alpha = f64::from(color.a);
    let [r, g, b] = channels(color);
    let [br, bg, bb] = background;
    [
        r * alpha + br * (1.0 - alpha),
        g * alpha + bg * (1.0 - alpha),
        b * alpha + bb * (1.0 - alpha),
    ]
}

fn audit(cx: &App, name: &str) {
    assert_eq!(active_theme(cx), name);
    let root = rgba(cx, "background");
    assert_eq!(root.a, 1.0, "{name}: the audited root must be opaque");
    let mut failures = Vec::new();

    for surface in [
        "background",
        "surface_background",
        "panel_background",
        "elevated_surface_background",
    ] {
        let background = over(rgba(cx, surface), channels(root));
        let background_luminance = luminance(background);
        for (foreground, minimum) in [
            ("text", 4.5),
            ("text_muted", 4.5),
            ("text_placeholder", 4.5),
            ("text_accent", 4.5),
            ("icon", 4.5),
            ("border", 3.0),
            ("border_variant", 3.0),
            ("border_focused", 3.0),
        ] {
            let painted = luminance(over(rgba(cx, foreground), background));
            let ratio = (painted.max(background_luminance) + 0.05)
                / (painted.min(background_luminance) + 0.05);
            if ratio < minimum {
                failures.push(format!(
                    "{foreground} over {surface}: {ratio:.3} < {minimum}"
                ));
            }
        }
    }

    assert!(failures.is_empty(), "{name}\n{}", failures.join("\n"));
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
