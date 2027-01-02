#![allow(dead_code)]

#[path = "contracts.rs"]
pub mod contracts;
pub use contracts::Fixture;
use gpui::{Bounds, Pixels, Role, TestAppContext, accesskit::TreeUpdate, px};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub type Rect = Bounds<Pixels>;
pub type PageSpec = (
    &'static str,
    &'static str,
    &'static [(&'static str, &'static [&'static str])],
);
pub const PAGES: &[PageSpec] = &[
    (
        "general",
        "General",
        &[
            ("language", &["language.locale"]),
            ("updates", &["updates.automatic"]),
        ],
    ),
    (
        "appearance",
        "Appearance",
        &[
            (
                "theme",
                &[
                    "theme.mode",
                    "theme.light",
                    "theme.dark",
                    "theme.product_icon_theme",
                ],
            ),
            (
                "font",
                &[
                    "theme.ui_font_family",
                    "theme.code_font_family",
                    "theme.font_fallbacks",
                    "theme.ui_font_size",
                    "theme.ui_density",
                ],
            ),
            ("advanced", &[]),
        ],
    ),
    (
        "accessibility",
        "Accessibility",
        &[(
            "accessibility",
            &[
                "accessibility.high_contrast",
                "accessibility.reduce_motion",
                "accessibility.text_scale",
            ],
        )],
    ),
    ("network", "Network", &[("proxy", &["network.proxy"])]),
    (
        "extensions",
        "Extensions",
        &[("extensions", &["extensions.sample"])],
    ),
];

#[derive(Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
#[schemars(extend("x-yard-page" = "network", "x-yard-groups" = [
    {"key": "proxy", "fields": ["proxy"]}
]))]
struct Network {
    proxy: Option<String>,
}
impl yard_settings::Settings for Network {
    const KEY: &'static str = "network";
}
#[derive(Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
#[schemars(extend("x-yard-page" = "general"))]
struct Updates {
    automatic: bool,
}
impl yard_settings::Settings for Updates {
    const KEY: &'static str = "updates";
}

#[derive(Default, Deserialize, Serialize, JsonSchema)]
#[schemars(
    title = "Zeta tools",
    description = "Tools belonging to the application."
)]
pub struct Zeta {
    pub enabled: bool,
    pub dimensions: Dimensions,
    pub notes: String,
}
#[derive(Default, Deserialize, Serialize, JsonSchema)]
pub struct Dimensions {
    pub width: u32,
    pub height: u32,
}
impl yard_settings::Settings for Zeta {
    const KEY: &'static str = "zeta";
}
#[derive(Default, Deserialize, Serialize, JsonSchema)]
pub struct Alpha {
    pub enabled: bool,
}
impl yard_settings::Settings for Alpha {
    const KEY: &'static str = "alpha";
}

pub fn fixture(cx: &mut TestAppContext, bytes: &str) -> Fixture {
    Fixture::with(cx, bytes, |cx| {
        cx.set_app_identity("test.settings.groups", "S44 Product");
        yard_shell::set_window_title(cx, "S44 Product");
        yard_settings::register_described::<Network>(cx);
        yard_settings::register_described::<Updates>(cx);
        yard_ui::register_theme_setting(cx);
        yard_ui::describe_theme_settings(cx);
        yard_ui::register_accessibility_setting(cx);
    })
}
pub fn bounds(f: &mut Fixture, selector: &str) -> Rect {
    drawn_bounds(&mut f.visual, selector)
}
pub fn drawn_bounds(visual: &mut gpui::VisualTestContext, selector: &str) -> Rect {
    visual
        .debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
        .unwrap_or_else(|| panic!("S44 missing {selector}"))
}
pub fn click(f: &mut Fixture, selector: &str) {
    let at = bounds(f, selector).center();
    f.visual.simulate_click(at, Default::default());
    f.draw();
}
pub fn contains(outer: Rect, inner: Rect) {
    assert!(
        outer.dilate(px(1.)).contains(&inner.origin)
            && outer.dilate(px(1.)).contains(&inner.bottom_right()),
        "{inner:?} outside {outer:?}"
    );
}
pub fn node_at<'a>(
    f: &mut Fixture,
    tree: &'a TreeUpdate,
    selector: &str,
    role: Role,
) -> &'a gpui::accesskit::Node {
    let b = bounds(f, selector);
    let scale = f.visual.update(|w, _| f64::from(w.scale_factor()));
    let x = f64::from(f32::from(b.center().x)) * scale;
    let y = f64::from(f32::from(b.center().y)) * scale;
    let nodes: Vec<_> = tree
        .nodes
        .iter()
        .map(|(_, n)| n)
        .filter(|n| {
            n.role() == role
                && n.bounds()
                    .is_some_and(|b| b.x0 <= x && x <= b.x1 && b.y0 <= y && y <= b.y1)
        })
        .collect();
    assert!(!nodes.is_empty(), "one {role:?} at {selector}");
    // A named sub-group contains named field groups. Choose its own envelope.
    nodes
        .into_iter()
        .min_by(|a, c| {
            let distance = |n: &gpui::accesskit::Node| {
                let n = n.bounds().unwrap();
                (n.x0 - f64::from(f32::from(b.left())) * scale).abs()
                    + (n.y0 - f64::from(f32::from(b.top())) * scale).abs()
                    + (n.x1 - f64::from(f32::from(b.right())) * scale).abs()
                    + (n.y1 - f64::from(f32::from(b.bottom())) * scale).abs()
            };
            distance(a).total_cmp(&distance(c))
        })
        .unwrap()
}
pub fn text_at(f: &mut Fixture, selector: &str, expected: &str) {
    let tree = f.tree();
    let b = bounds(f, selector);
    let scale = f.visual.update(|w, _| f64::from(w.scale_factor()));
    assert!(
        tree.nodes.iter().any(|(_, n)| (n.label() == Some(expected)
            || n.value() == Some(expected))
            && n.bounds()
                .is_some_and(|n| n.x0 >= f64::from(f32::from(b.left())) * scale - 1.
                    && n.y0 >= f64::from(f32::from(b.top())) * scale - 1.
                    && n.x1 <= f64::from(f32::from(b.right())) * scale + 1.
                    && n.y1 <= f64::from(f32::from(b.bottom())) * scale + 1.)),
        "{selector} must contain {expected:?}"
    );
}
pub fn frame(f: &mut Fixture, selector: &str) {
    let card = bounds(f, selector);
    let edges = f.visual.update(|w, cx| {
        let scale = w.scale_factor();
        w.painted_quads()
            .into_iter()
            .filter(|q| {
                let b = q.bounds.map(|v| px(v.as_f32() / scale));
                (f32::from(b.left() - card.left())).abs() < 1.
                    && (f32::from(b.right() - card.right())).abs() < 1.
                    && (f32::from(b.top() - card.top())).abs() < 1.
                    && (f32::from(b.bottom() - card.bottom())).abs() < 1.
                    && q.border_color
                        == yard_ui::color("border_variant", cx).expect("border_variant")
                    && q.border_widths.top.as_f32() > 0.
                    && q.content_mask.bounds.contains(&gpui::point(
                        q.bounds.center().x,
                        q.bounds.top() + q.border_widths.top / 2.,
                    ))
            })
            .count()
    });
    assert_eq!(edges, 1, "one border_variant frame at {selector}");
}
