#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;
#[allow(dead_code)]
#[path = "support/quads.rs"]
mod quads;
use gpui::{
    Bounds, Context, IntoElement, ParentElement, Pixels, Render, Role, Styled, TestAppContext,
    VisualTestContext, Window,
    accesskit::{Action, Live, Node, NodeId, TreeUpdate},
    div, px, size,
};
use std::{cell::Cell, rc::Rc};
use theme::ActiveTheme;
use yard_ui::feedback::{Badge, Callout, EmptyState, Progress, ProgressBar, Severity, Spinner};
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
    a11y::draw_tree(cx)
}

fn named<'a>(tree: &'a TreeUpdate, label: &str) -> &'a Node {
    &tree
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some(label))
        .unwrap_or_else(|| panic!("missing accessible node {label:?}"))
        .1
}

fn parent_of(tree: &TreeUpdate, child_id: NodeId) -> &Node {
    &tree
        .nodes
        .iter()
        .find(|(_, node)| node.children().contains(&child_id))
        .unwrap_or_else(|| panic!("missing parent for accessible node {child_id:?}"))
        .1
}

fn has_live_child(tree: &TreeUpdate, node: &Node) -> bool {
    node.children().iter().any(|child_id| {
        tree.nodes
            .iter()
            .find(|(id, _)| id == child_id)
            .is_some_and(|(_, child)| child.live().unwrap_or(Live::Off) != Live::Off)
    })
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
    assert!(!has_live_child(&tree, info));
    let success = named(&tree, "Import completed");
    assert_eq!(success.role(), Role::Group);
    assert_eq!(success.live().unwrap_or(Live::Off), Live::Off);
    assert!(!has_live_child(&tree, success));
    for (title, mode, live_role) in [
        ("Import delayed", Live::Polite, Role::Status),
        ("Import failed", Live::Assertive, Role::Alert),
    ] {
        let (live_id, live) = tree
            .nodes
            .iter()
            .find(|(_, node)| node.live() == Some(mode) && node.label() == Some(title))
            .map(|(id, node)| (*id, node))
            .unwrap_or_else(|| panic!("missing {mode:?} live node {title:?}"));
        assert_eq!(live.role(), live_role);
        assert_eq!(live.value(), Some(title));
        let group = parent_of(&tree, live_id);
        assert_eq!(group.role(), Role::Group);
        assert!(
            group.label().is_none_or(|label| !label.contains(title)),
            "{mode:?} callout group label {:?} must not repeat title {title:?}",
            group.label()
        );
    }
    let expected = visual.update(|_, cx| {
        let status = cx.theme().status();
        [
            ("info/surface", status.info_background, status.info_border),
            (
                "success/surface",
                status.success_background,
                status.success_border,
            ),
            (
                "warning/surface",
                status.warning_background,
                status.warning_border,
            ),
            (
                "error/surface",
                status.error_background,
                status.error_border,
            ),
        ]
    });
    let painted = visual.update(|w, _| {
        let scale = w.scale_factor();
        let unscale = |value: gpui::ScaledPixels| px(value.as_f32() / scale);
        quads::reconstruct_quads(&w.painted_quads())
            .into_iter()
            .map(|quad| {
                (
                    quad.bounds.map(unscale),
                    quad.background.as_solid().filter(|color| color.a > 1e-3),
                    quad.border_widths.top.as_f32() / scale,
                    quad.border_color,
                )
            })
            .collect::<Vec<_>>()
    });
    for (selector, background, border) in expected {
        let surface = bounds(&mut visual, selector).dilate(px(2.));
        let inside: Vec<_> = painted
            .iter()
            .filter(|(rect, _, _, _)| {
                rect.left() >= surface.left()
                    && rect.right() <= surface.right()
                    && rect.top() >= surface.top()
                    && rect.bottom() <= surface.bottom()
            })
            .collect();
        assert!(
            inside.iter().any(|(_, bg, _, _)| *bg == Some(background)),
            "{selector}: expected background {background:?}, got {inside:?}"
        );
        assert!(
            inside
                .iter()
                .any(|(_, _, top_width, color)| *top_width > 0. && *color == border),
            "{selector}: expected top border {border:?}, got {inside:?}"
        );
    }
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
        assert_eq!(quiet.role(), Role::Group);
        assert_eq!(quiet.description(), Some(text));
        assert_eq!(quiet.live().unwrap_or(Live::Off), Live::Off);
        assert!(!has_live_child(&tree, quiet));
        let mut live_nodes: Vec<_> = tree
            .nodes
            .iter()
            .filter_map(|(id, node)| match node.live() {
                Some(mode @ (Live::Polite | Live::Assertive)) => Some((
                    *id,
                    mode,
                    node.role(),
                    node.label().unwrap_or_default().to_owned(),
                    node.value().unwrap_or_default().to_owned(),
                )),
                _ => None,
            })
            .collect();
        live_nodes.sort_by_key(|(_, mode, _, _, _)| *mode == Live::Assertive);
        assert_eq!(
            live_nodes.len(),
            2,
            "only the two opted-in callouts announce"
        );
        for ((id, mode, role, label, value), (expected_mode, expected_role, title)) in
            live_nodes.iter().zip([
                (Live::Polite, Role::Status, "Import delayed"),
                (Live::Assertive, Role::Alert, "Import failed"),
            ])
        {
            let expected = format!("{title}. {text}");
            assert_eq!(*mode, expected_mode);
            assert_eq!(*role, expected_role);
            assert_eq!(label, &expected);
            assert_eq!(value, &expected);
            assert_eq!(named(&tree, &expected).value(), Some(expected.as_str()));
            let group = parent_of(&tree, *id);
            assert_eq!(group.role(), Role::Group);
            assert!(
                group.label().is_none_or(|l| !l.contains(title)),
                "{mode:?} callout group label {:?} must not repeat title {title:?}",
                group.label()
            );
        }
        announcements.push(
            live_nodes
                .into_iter()
                .map(|(_, mode, _, label, value)| (mode, label, value))
                .collect::<Vec<_>>(),
        );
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
        for (selector, count) in [
            ("zero/count", 0),
            ("one/count", 1),
            ("limit/count", 99),
            ("over/count", 100),
        ] {
            let rect = bounds(&mut visual, selector);
            assert!(
                rect.size.width > px(0.) && rect.size.height > px(0.),
                "{selector} should have non-empty bounds: {rect:?}"
            );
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
        let (_, group) = a11y::find_in(&tree, a11y::root_id(&tree), Role::Group, "No files");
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
