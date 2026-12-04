#![cfg(feature = "dev")]

use gpui::{
    Bounds, Context, IntoElement, ParentElement, Pixels, Render, Role, Styled, TestAppContext,
    VisualTestContext, Window,
    accesskit::{Action, Live, Node, TreeUpdate},
    div, px, size,
};
use std::{cell::Cell, rc::Rc};
use theme::ActiveTheme;
use yard_ui::feedback::{
    Badge, Callout, EmptyState, Progress, ProgressBar, Severity, Spinner, debug_a11y_snapshot,
    debug_visible_text,
};
use yard_ui::{Button, IconName};

fn open(cx: &mut TestAppContext, view: impl Render + 'static) -> VisualTestContext {
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_ui::init(cx);
    });
    let window = cx.open_window(size(px(1000.), px(800.)), |_, _| view);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    draw(&mut visual, 16.);
    visual
}

fn draw(cx: &mut VisualTestContext, font: f32) {
    cx.update(|w, cx| {
        w.set_rem_size(px(font));
        w.refresh();
        w.draw(cx).clear(cx);
    });
}

fn snapshot(cx: &mut VisualTestContext) -> TreeUpdate {
    cx.update(|w, cx| debug_a11y_snapshot(w, cx))
}

fn named<'a>(tree: &'a TreeUpdate, label: &str) -> &'a Node {
    &tree
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some(label))
        .unwrap_or_else(|| panic!("missing accessible node {label:?}"))
        .1
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"))
}

struct Notices {
    narrow: bool,
    actions: Rc<Cell<u32>>,
    dismissals: Rc<Cell<u32>>,
}

const BODY: &str =
    "Review the import settings and try again when the connection becomes available.";

impl Render for Notices {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let actions = self.actions.clone();
        let dismissals = self.dismissals.clone();
        div()
            .flex()
            .flex_col()
            .w(px(if self.narrow { 220. } else { 680. }))
            .child(
                Callout::new("info", Severity::Info, "Import details")
                    .body(BODY)
                    .action(
                        Button::new("retry", "Retry")
                            .on_click(move |_, _| actions.set(actions.get() + 1)),
                    )
                    .on_dismiss(move |_, _| dismissals.set(dismissals.get() + 1)),
            )
            .child(Callout::new(
                "success",
                Severity::Success,
                "Import completed",
            ))
            .child(Callout::new("warning", Severity::Warning, "Import delayed").announce_politely())
            .child(Callout::new("error", Severity::Error, "Import failed").announce_urgently())
    }
}

#[gpui::test]
fn callout_uses_theme_status_triplets_and_explicit_live_modes(cx: &mut TestAppContext) {
    let mut visual = open(
        cx,
        Notices {
            narrow: false,
            actions: Rc::default(),
            dismissals: Rc::default(),
        },
    );
    let tree = snapshot(&mut visual);
    let info = named(&tree, "Import details");
    assert_eq!(info.role(), Role::Group);
    assert_eq!(info.description(), Some(BODY));
    assert_eq!(info.live().unwrap_or(Live::Off), Live::Off);
    assert_eq!(
        named(&tree, "Import completed").live().unwrap_or(Live::Off),
        Live::Off
    );
    for title in ["Import delayed", "Import failed"] {
        assert_eq!(named(&tree, title).role(), Role::Group);
    }
    visual.update(|w, cx| {
        let theme = cx.theme();
        let status = theme.status();
        for (id, icon, foreground, background, border) in [
            (
                "info",
                IconName::Info,
                status.info,
                status.info_background,
                status.info_border,
            ),
            (
                "success",
                IconName::Check,
                status.success,
                status.success_background,
                status.success_border,
            ),
            (
                "warning",
                IconName::Warning,
                status.warning,
                status.warning_background,
                status.warning_border,
            ),
            (
                "error",
                IconName::XCircle,
                status.error,
                status.error_background,
                status.error_border,
            ),
        ] {
            let paint = Callout::debug_paint(id, w, cx).expect("callout painted");
            let expected_id: yard_ui::IconId = icon.into();
            assert_eq!(paint.icon_id.as_str(), expected_id.as_str(), "{id}");
            assert_eq!(paint.icon_color, foreground, "{id}");
            assert_eq!(paint.background, background, "{id}");
            assert_eq!(paint.border, border, "{id}");
        }
    });
}

struct AnnouncedNotices(Rc<Cell<&'static str>>);

impl Render for AnnouncedNotices {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let body = self.0.get();
        div()
            .child(Callout::new("quiet", Severity::Info, "Import details").body(body))
            .child(
                Callout::new("polite", Severity::Warning, "Import delayed")
                    .body(body)
                    .announce_politely(),
            )
            .child(
                Callout::new("urgent", Severity::Error, "Import failed")
                    .body(body)
                    .announce_urgently(),
            )
    }
}

#[gpui::test]
fn callout_live_names_include_the_body_and_follow_body_changes(cx: &mut TestAppContext) {
    let bodies = [
        "The server is unavailable.",
        "The server rejected the credentials.",
    ];
    let body = Rc::new(Cell::new(bodies[0]));
    let mut visual = open(cx, AnnouncedNotices(body.clone()));
    let mut announcements = Vec::new();
    for text in bodies {
        body.set(text);
        draw(&mut visual, 16.);
        let tree = snapshot(&mut visual);
        let quiet = named(&tree, "Import details");
        assert_eq!(quiet.description(), Some(text));
        assert_eq!(quiet.live().unwrap_or(Live::Off), Live::Off);
        let mut names: Vec<_> = tree
            .nodes
            .iter()
            .filter_map(|(_, node)| match node.live() {
                Some(mode @ (Live::Polite | Live::Assertive)) => {
                    Some((mode, node.label().unwrap_or_default().to_owned()))
                }
                _ => None,
            })
            .collect();
        names.sort_by_key(|(mode, _)| *mode == Live::Assertive);
        assert_eq!(names.len(), 2, "only the two opted-in callouts announce");
        announcements.push(names);
    }
    for (names, body) in announcements.iter().zip(bodies) {
        for ((mode, name), (expected_mode, title)) in names.iter().zip([
            (Live::Polite, "Import delayed"),
            (Live::Assertive, "Import failed"),
        ]) {
            assert_eq!(*mode, expected_mode);
            assert!(
                name.contains(title) && name.contains(body),
                "{mode:?} live name {name:?} must include {title:?} and {body:?}",
            );
        }
    }
    assert_ne!(announcements[0], announcements[1]);
}

struct LoadingIndicator {
    mounted: Rc<Cell<bool>>,
    spinner: bool,
}

impl Render for LoadingIndicator {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let mut view = div().w(px(240.));
        if self.mounted.get() {
            view = if self.spinner {
                view.child(Spinner::new("spinner", "Loading"))
            } else {
                view.child(ProgressBar::new(
                    "progress",
                    "Loading",
                    Progress::Indeterminate,
                ))
            };
        }
        view
    }
}

#[gpui::test]
fn loading_indicators_stop_scheduling_frames_when_static_or_removed(cx: &mut TestAppContext) {
    for spinner in [false, true] {
        let mut app = cx.new_app();
        let mounted = Rc::new(Cell::new(true));
        let mut visual = open(
            &mut app,
            LoadingIndicator {
                mounted: mounted.clone(),
                spinner,
            },
        );
        let next_frame =
            |visual: &mut VisualTestContext| visual.update(|w, cx| w.simulate_next_frame(cx));

        visual.update(|_, cx| cx.set_reduce_motion(false));
        draw(&mut visual, 16.);
        assert!(next_frame(&mut visual) > 0, "animation schedules a frame");

        visual.update(|_, cx| cx.set_reduce_motion(true));
        draw(&mut visual, 16.);
        // Deliver any callbacks already queued by the preceding animated frame.
        next_frame(&mut visual);
        draw(&mut visual, 16.);
        assert_eq!(
            next_frame(&mut visual),
            0,
            "reduced motion schedules no frame"
        );

        visual.update(|_, cx| cx.set_reduce_motion(false));
        draw(&mut visual, 16.);
        assert!(next_frame(&mut visual) > 0, "animation resumes scheduling");

        mounted.set(false);
        draw(&mut visual, 16.);
        next_frame(&mut visual);
        draw(&mut visual, 16.);
        assert_eq!(
            next_frame(&mut visual),
            0,
            "removed animation schedules no frame"
        );
    }
}

#[gpui::test]
fn narrow_callout_wraps_at_large_text_and_both_controls_work(cx: &mut TestAppContext) {
    let actions = Rc::new(Cell::new(0));
    let dismissals = Rc::new(Cell::new(0));
    let mut heights = Vec::new();
    for narrow in [false, true] {
        let mut app = cx.new_app();
        let mut visual = open(
            &mut app,
            Notices {
                narrow,
                actions: actions.clone(),
                dismissals: dismissals.clone(),
            },
        );
        visual.update(|_, cx| yard_i18n::set_system_locale_for_tests(cx, Some("en")));
        draw(&mut visual, 32.);
        let body = bounds(&mut visual, "info/body");
        heights.push(body.size.height);
        let surface = bounds(&mut visual, "info/surface");
        let tree = snapshot(&mut visual);
        for label in ["Retry", "Dismiss"] {
            let button = named(&tree, label);
            assert_eq!(button.role(), Role::Button);
            assert!(button.supports_action(Action::Focus));
            assert!(button.supports_action(Action::Click));
        }
        for selector in ["info/body", "info/action", "info/dismiss"] {
            let child = bounds(&mut visual, selector);
            assert!(child.origin.x >= surface.origin.x);
            assert!(child.origin.x + child.size.width <= surface.origin.x + surface.size.width);
        }
        if narrow {
            for (selector, label) in [("info/action", "Retry"), ("info/dismiss", "Dismiss")] {
                visual.update(|window, cx| window.focus_next(cx));
                draw(&mut visual, 32.);
                let tree = snapshot(&mut visual);
                assert_eq!(
                    tree.nodes
                        .iter()
                        .find(|(id, _)| *id == tree.focus)
                        .and_then(|(_, node)| node.label()),
                    Some(label),
                );
                let center = bounds(&mut visual, selector).center();
                visual.simulate_click(center, gpui::Modifiers::default());
                draw(&mut visual, 32.);
            }
        }
    }
    assert!(
        heights[1] > heights[0],
        "body should wrap at the narrow width: {heights:?}"
    );
    assert_eq!(actions.get(), 1);
    assert_eq!(dismissals.get(), 1);
}

struct Counts(&'static str);

impl Render for Counts {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().flex().children(
            [("zero", 0), ("one", 1), ("limit", 99), ("over", 100)]
                .map(|(id, count)| Badge::count(id, count, self.0)),
        )
    }
}

#[gpui::test]
fn badge_caps_visual_count_and_keeps_the_full_localized_accessible_name(cx: &mut TestAppContext) {
    for (locale, label) in [("en", "unread"), ("vi", "tin chưa đọc")] {
        let mut app = cx.new_app();
        let mut visual = open(&mut app, Counts(label));
        visual.update(|_, cx| yard_i18n::set_system_locale_for_tests(cx, Some(locale)));
        draw(&mut visual, 16.);
        let tree = snapshot(&mut visual);
        for (selector, visible, count) in [
            ("zero/count", "0", 0),
            ("one/count", "1", 1),
            ("limit/count", "99", 99),
            ("over/count", "99+", 100),
        ] {
            let text = visual
                .update(|w, cx| debug_visible_text(selector, w, cx))
                .unwrap();
            assert_eq!(text.as_ref(), visible);
            let name = format!("{count} {label}");
            assert_eq!(named(&tree, &name).label(), Some(name.as_str()));
        }
        assert!(tree.nodes.iter().all(|(_, n)| n.label() != Some("99+")));
    }
}

struct Empty {
    width: f32,
    options: bool,
    activations: Rc<Cell<u32>>,
}

impl Render for Empty {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        use gpui::InteractiveElement as _;
        let mut empty = EmptyState::new("empty", "No files");
        if self.options {
            let activations = self.activations.clone();
            empty = empty.icon(IconName::Info).body(BODY).button(
                Button::new("add", "Add files")
                    .on_click(move |_, _| activations.set(activations.get() + 1)),
            );
        }
        div()
            .debug_selector(|| "pane".into())
            .w(px(self.width))
            .h(px(560.))
            .child(empty)
    }
}

#[gpui::test]
fn empty_state_is_centered_and_bounded_with_or_without_optional_content(cx: &mut TestAppContext) {
    let activations = Rc::new(Cell::new(0));
    let mut wide_content_width = None;
    for (width, options) in [(900., true), (640., true), (520., false)] {
        let mut app = cx.new_app();
        let mut visual = open(
            &mut app,
            Empty {
                width,
                options,
                activations: activations.clone(),
            },
        );
        let pane = bounds(&mut visual, "pane");
        let content = bounds(&mut visual, "empty/content");
        let delta = content.center() - pane.center();
        assert!(f32::from(delta.x).abs() <= 1.);
        assert!(f32::from(delta.y).abs() <= 1.);
        assert!(content.size.width < pane.size.width);
        if options {
            if let Some(wide_width) = wide_content_width {
                assert_eq!(
                    content.size.width, wide_width,
                    "content should stop growing in wide panes"
                );
            } else {
                wide_content_width = Some(content.size.width);
            }
        }
        for selector in ["empty/icon", "empty/body", "empty/button"] {
            assert_eq!(
                visual.debug_bounds(selector).is_some(),
                options,
                "{selector}"
            );
        }
        let tree = snapshot(&mut visual);
        let group = named(&tree, "No files");
        assert_eq!(group.role(), Role::Group);
        assert_eq!(group.description(), options.then_some(BODY));
        assert!(!group.supports_action(Action::Click));
        if options {
            let button = named(&tree, "Add files");
            assert_eq!(button.role(), Role::Button);
            assert!(button.supports_action(Action::Click));
            let center = bounds(&mut visual, "empty/button").center();
            visual.simulate_click(center, gpui::Modifiers::default());
        } else {
            assert!(tree.nodes.iter().all(|(_, n)| n.role() != Role::Button));
        }
    }
    assert_eq!(activations.get(), 2);
}
