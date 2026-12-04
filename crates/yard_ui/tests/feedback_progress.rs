#![cfg(feature = "dev")]

use gpui::{
    App, Bounds, Context, IntoElement, ParentElement, Pixels, Render, Role, Styled, TestAppContext,
    VisualTestContext, Window, div, px, size,
};
use std::time::Duration;
use yard_ui::feedback::{Progress, ProgressBar, Spinner, debug_a11y_snapshot, debug_visible_text};
use yard_ui::{IconSize, ProductIconTheme, Space, icon_id, reduced_motion};

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"))
}

fn near(actual: Pixels, expected: Pixels) {
    assert!(
        (f32::from(actual - expected)).abs() <= 0.5,
        "{actual:?} vs {expected:?}"
    );
}

struct Bars {
    progress: Progress,
}

impl Render for Bars {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(240.))
            .flex()
            .flex_col()
            .child(ProgressBar::new("bar", "Downloading", self.progress).show_percentage(true))
            .child(ProgressBar::new(
                "quiet",
                "Uploading",
                Progress::Determinate { value: 1., max: 2. },
            ))
    }
}

#[gpui::test]
fn determinate_fill_and_accesskit_range_follow_clamped_value(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
        yard_ui::init(cx);
    });
    let window = cx.open_window(size(px(400.), px(300.)), |_, _| Bars {
        progress: Progress::Indeterminate,
    });
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    for (value, expected) in [
        (0., 0.),
        (10., 10.),
        (40., 40.),
        (70., 40.),
        (-3., 0.),
        (f64::NAN, 0.),
        (f64::INFINITY, 0.),
        (f64::NEG_INFINITY, 0.),
    ] {
        cx.update(|cx| {
            window
                .update(cx, |view, window, cx| {
                    view.progress = Progress::Determinate { value, max: 40. };
                    window.set_rem_size(px(20.));
                    cx.notify();
                })
                .unwrap();
        });
        draw(&mut visual);
        let track = bounds(&mut visual, "bar/track");
        near(track.size.width, px(240.));
        near(
            track.size.height,
            visual.update(|w, cx| Space::S8.px(w, cx)),
        );
        assert!(visual.debug_bounds("bar/percentage").is_some());
        assert!(visual.debug_bounds("quiet/percentage").is_none());
        visual.update(|w, cx| {
            let percentage = debug_visible_text("bar/percentage", w, cx).unwrap();
            assert_eq!(
                percentage.as_ref(),
                format!("{:.0}%", expected / 40. * 100.)
            );
        });
        if expected == 0. {
            assert!(
                visual
                    .debug_bounds("bar/fill")
                    .is_none_or(|fill| fill.size.width == px(0.)),
                "empty fill for {value}"
            );
        } else {
            let fill = bounds(&mut visual, "bar/fill");
            near(fill.origin.x, track.origin.x);
            near(fill.size.width, track.size.width * (expected / 40.) as f32);
        }
        let tree = visual.update(|w, cx| debug_a11y_snapshot(w, cx));
        let indicators: Vec<_> = tree
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == Role::ProgressIndicator)
            .collect();
        assert_eq!(indicators.len(), 2);
        let (_, node) = indicators
            .into_iter()
            .find(|(_, node)| node.label() == Some("Downloading"))
            .unwrap();
        assert_eq!(node.numeric_value(), Some(expected), "{value}");
        assert_eq!(node.min_numeric_value(), Some(0.));
        assert_eq!(node.max_numeric_value(), Some(40.));
    }

    for progress in [Progress::Indeterminate].into_iter().chain(
        [0., -1., f64::NAN, f64::INFINITY, f64::NEG_INFINITY]
            .map(|max| Progress::Determinate { value: 10., max }),
    ) {
        cx.update(|cx| {
            window
                .update(cx, |view, _, cx| {
                    view.progress = progress;
                    cx.notify();
                })
                .unwrap()
        });
        draw(&mut visual);
        assert!(visual.debug_bounds("bar/segment").is_some());
        assert!(visual.debug_bounds("bar/percentage").is_none());
        let tree = visual.update(|w, cx| debug_a11y_snapshot(w, cx));
        let (_, node) = tree
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some("Downloading"))
            .unwrap();
        assert_eq!(node.role(), Role::ProgressIndicator);
        assert_eq!(node.numeric_value(), None);
        assert_eq!(node.min_numeric_value(), None);
        assert_eq!(node.max_numeric_value(), None);
    }
}

struct Loading;

impl Render for Loading {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(240.))
            .flex()
            .flex_col()
            .items_start()
            .child(ProgressBar::new(
                "work",
                "Indexing",
                Progress::Indeterminate,
            ))
            .child(Spinner::new("spinner", "Loading files"))
            .child(
                Spinner::new("small", "Decorative fixture")
                    .small()
                    .decorative(),
            )
    }
}

fn loading(cx: &mut TestAppContext) -> VisualTestContext {
    let window = cx.open_window(size(px(400.), px(300.)), |_, _| Loading);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    draw(&mut visual);
    visual
}

fn sample(cx: &mut VisualTestContext) -> (Pixels, f32) {
    let center = bounds(cx, "work/segment").center().x;
    let angle = cx.update(|w, cx| {
        Spinner::debug_paint("spinner", w, cx)
            .unwrap()
            .rotation_turns
    });
    (center, angle)
}

fn advance(cx: &TestAppContext, visual: &mut VisualTestContext, millis: u64) {
    cx.executor().advance_clock(Duration::from_millis(millis));
    visual.update(|w, cx| w.simulate_next_frame(cx));
    draw(visual);
}

#[gpui::test]
fn loading_motion_repeats_and_a_preference_change_applies_on_the_next_frame(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        yard_ui::init(cx);
        cx.set_reduce_motion(false);
    });
    let mut visual = loading(cx);
    let start = sample(&mut visual);
    advance(cx, &mut visual, 500);
    let quarter = sample(&mut visual);
    assert_ne!(quarter.0, start.0);
    assert!((quarter.1 - start.1).abs() > 0.1);
    advance(cx, &mut visual, 500);
    let half = sample(&mut visual);
    assert_ne!(half.0, start.0, "segment must not wrap at one second");
    let half_rotation = (half.1 - start.1).rem_euclid(1.);
    assert!((half_rotation - 0.5).abs() < 0.001);
    advance(cx, &mut visual, 1000);
    let cycle = sample(&mut visual);
    near(cycle.0, start.0);
    let rotation = (cycle.1 - start.1).rem_euclid(1.);
    assert!(rotation.min(1. - rotation) < 0.001);
    advance(cx, &mut visual, 250);
    visual.update(|_, cx| cx.set_reduce_motion(true));
    draw(&mut visual);
    let still = sample(&mut visual);
    near(still.0, bounds(&mut visual, "work/track").center().x);
    advance(cx, &mut visual, 700);
    assert_eq!(sample(&mut visual), still);
    visual.update(|_, cx| cx.set_reduce_motion(false));
    draw(&mut visual);
    let resumed = sample(&mut visual);
    advance(cx, &mut visual, 400);
    let moving = sample(&mut visual);
    assert_ne!(moving.0, resumed.0);
    assert_ne!(moving.1, resumed.1);
}

fn register_override(cx: &mut App) {
    let owner = yard_ui::claim_color_namespace(cx, "feedback-test").unwrap();
    owner.with_icon_init(cx, |cx| {
        yard_ui::register_owned_product_icon_theme(
            cx,
            "feedback-test",
            Some(&owner),
            ProductIconTheme::new("Feedback test").icon("yard.load_circle", OVERRIDE),
        );
    });
}

const OVERRIDE: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M2 2h12v12H2z"/></svg>"#;

#[gpui::test]
fn startup_reduced_motion_spinner_sizes_and_product_icon_override(cx: &mut TestAppContext) {
    for override_icon in [false, true] {
        let mut app = cx.new_app();
        let settings = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(
            settings.path(),
            r#"{"theme":{"product_icon_theme":"Feedback test"}}"#,
        )
        .unwrap();
        app.update(|cx| {
            yard_settings::init(cx);
            yard_ui::init(cx);
            if override_icon {
                yard_settings::load(cx, settings.path().to_path_buf());
                register_override(cx);
                yard_ui::apply_theme_setting(cx);
            }
            cx.set_reduce_motion(true);
            assert!(reduced_motion(cx));
            assert!(icon_id(cx, "yard.load_circle").is_some());
        });
        let mut visual = loading(&mut app);
        let still = sample(&mut visual);
        near(still.0, bounds(&mut visual, "work/track").center().x);
        advance(&app, &mut visual, 700);
        assert_eq!(sample(&mut visual), still);
        visual.update(|w, cx| {
            for (id, size) in [("spinner", IconSize::Medium), ("small", IconSize::XSmall)] {
                let paint = Spinner::debug_paint(id, w, cx).expect("loading circle painted");
                assert_eq!(paint.icon_id.as_str(), "yard.load_circle");
                assert_eq!(paint.svg == OVERRIDE, override_icon);
                near(paint.size, size.rems().to_pixels(w.rem_size()));
            }
        });
        assert!(visual.debug_bounds("spinner/label").is_some());
        let tree = visual.update(|w, cx| debug_a11y_snapshot(w, cx));
        let indicators: Vec<_> = tree
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == Role::ProgressIndicator)
            .collect();
        assert_eq!(indicators.len(), 2);
        let (_, spinner) = indicators
            .into_iter()
            .find(|(_, n)| n.label() == Some("Loading files"))
            .unwrap();
        assert_eq!(spinner.numeric_value(), None);
        assert_eq!(spinner.min_numeric_value(), None);
        assert_eq!(spinner.max_numeric_value(), None);
        assert!(
            tree.nodes
                .iter()
                .all(|(_, n)| n.label() != Some("Decorative fixture"))
        );
    }
}
