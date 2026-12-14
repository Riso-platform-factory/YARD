//! Shared WCAG 2.1 contrast audit helpers for high-contrast theme tests.
#![allow(dead_code)]

use gpui::{App, Rgba};
use yard_ui::color;

pub fn rgba(cx: &App, id: &str) -> Rgba {
    Rgba::from(color(id, cx).unwrap_or_else(|| panic!("missing audited color {id}")))
}

pub fn channels(color: Rgba) -> [f64; 3] {
    [color.r, color.g, color.b].map(f64::from)
}

// WCAG 2.1 relative luminance for sRGB, after compositing the paint colors.
pub fn luminance(channels: [f64; 3]) -> f64 {
    let [r, g, b] = channels.map(|channel| {
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

pub fn over(color: Rgba, background: [f64; 3]) -> [f64; 3] {
    let alpha = f64::from(color.a);
    let [r, g, b] = channels(color);
    let [br, bg, bb] = background;
    [
        r * alpha + br * (1.0 - alpha),
        g * alpha + bg * (1.0 - alpha),
        b * alpha + bb * (1.0 - alpha),
    ]
}

pub fn contrast_ratio(foreground: Rgba, surface: Rgba, root: Rgba) -> f64 {
    let background = over(surface, channels(root));
    let background_luminance = luminance(background);
    let painted = luminance(over(foreground, background));
    (painted.max(background_luminance) + 0.05) / (painted.min(background_luminance) + 0.05)
}

pub fn audit_standard_surfaces(cx: &App, name: &str) {
    let root = rgba(cx, "background");
    assert_eq!(root.a, 1.0, "{name}: the audited root must be opaque");
    let mut failures = Vec::new();

    for surface in [
        "background",
        "surface_background",
        "panel_background",
        "elevated_surface_background",
    ] {
        let surface_color = rgba(cx, surface);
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
            let ratio = contrast_ratio(rgba(cx, foreground), surface_color, root);
            if ratio < minimum {
                failures.push(format!(
                    "{foreground} over {surface}: {ratio:.3} < {minimum}"
                ));
            }
        }
    }

    assert!(failures.is_empty(), "{name}\n{}", failures.join("\n"));
}
