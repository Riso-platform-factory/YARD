//! Logging tests for `Extension::show_view`, `toggle_view`, `focus_view`, and `View::on_visible`.

use gpui::{
    AnyWindowHandle, App, AppContext, Context, InteractiveElement, IntoElement, Render, Styled,
    TestAppContext, Window, div, px, size,
};
use std::{cell::RefCell, rc::Rc, time::Duration};
use tracing::Level;
use yard_shell::{Bars, Extension, Region, View, track_session};
use yard_test::{TraceGroup, TraceLine, capture_trace};

yard_test::install_before_main!();

struct Marker(&'static str);

impl Render for Marker {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let selector = self.0;
        div()
            .id(selector)
            .debug_selector(move || selector.into())
            .size_full()
    }
}

fn draw(window: AnyWindowHandle, cx: &mut TestAppContext) {
    cx.run_until_parked();
    window
        .update(cx, |_, window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn open_window(cx: &mut TestAppContext) -> AnyWindowHandle {
    let task =
        cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let window: AnyWindowHandle = slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap()
        .into();
    cx.simulate_window_resize(window, size(px(1200.), px(900.)));
    draw(window, cx);
    window
}

fn field<'a>(group: &'a TraceGroup, name: &str) -> &'a str {
    group
        .fields
        .get(name)
        .unwrap_or_else(|| panic!("missing field {name} in {group:?}"))
}

fn line_field<'a>(line: &'a TraceLine, name: &str) -> &'a str {
    line.fields
        .get(name)
        .unwrap_or_else(|| panic!("missing field {name} in {line:?}"))
}

fn register_view(cx: &mut App, ext: &Extension, id: &'static str, side: yard_shell::SideBar) {
    ext.register_view(
        cx,
        View::new(id).at(side).title(id).on_visible(|_, _, _| {}),
        move |_, cx| cx.new(|_| Marker(id)).into(),
    );
}

fn settle_session(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
}

fn assert_no_extra_session_change(lines: &[TraceLine], label: &str) {
    let extra: Vec<_> = lines
        .iter()
        .filter(|line| line.message == "session changed")
        .collect();
    assert!(
        extra.is_empty(),
        "{label} must queue at most one session change, found: {extra:?}"
    );
}

fn assert_view_show(
    groups: &[TraceGroup],
    id: &str,
    by: &str,
    expected_side_bar: Option<(&str, &str, &str)>,
) -> TraceGroup {
    let matches: Vec<_> = groups
        .iter()
        .filter(|group| {
            group.name == "view-show"
                && group.level == Level::INFO
                && field(group, "extension") == "owner"
                && field(group, "id") == id
                && field(group, "by") == by
        })
        .collect();
    assert_eq!(
        matches.len(),
        1,
        "expected one view-show({id}, {by}) group in {groups:?}"
    );
    let view_show = matches[0].clone();
    let nested: Vec<_> = groups
        .iter()
        .filter(|group| group.name == "side-bar-show" && group.parent == Some(view_show.id))
        .collect();
    match expected_side_bar {
        Some((side_bar, view, open)) => {
            assert_eq!(
                nested.len(),
                1,
                "expected one nested side-bar-show inside {view_show:?}, got {groups:?}"
            );
            assert_eq!(nested[0].level, Level::INFO);
            assert_eq!(field(nested[0], "side_bar"), side_bar);
            assert_eq!(field(nested[0], "view"), view);
            assert_eq!(field(nested[0], "open"), open);
        }
        None => {
            assert!(
                nested.is_empty(),
                "expected no nested side-bar-show inside {view_show:?}, got {nested:?}"
            );
        }
    }
    view_show
}

fn visible_lines(lines: &[TraceLine]) -> Vec<(&str, &str)> {
    lines
        .iter()
        .filter(|line| line.message == "view visible")
        .map(|line| {
            assert_eq!(line.level, Level::DEBUG, "{line:?}");
            (line_field(line, "id"), line_field(line, "visible"))
        })
        .collect()
}

#[gpui::test]
fn view_show_groups_nesting_visible_debug_lines_and_info_refusals(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let session_file = temp.path().join("session.json");

    capture_trace(|trace| {
        let (owner, _) = cx.update(|cx| {
            yard_ui::init(cx);
            yard_shell::bind_default_keys(cx);
            yard_shell::configure_bars(cx, Bars::default().without(Region::RightSideBar));
            yard_shell::set_window_title(cx, "Workspace");
            let owner = Extension::new(cx, "owner").unwrap();
            let other = Extension::new(cx, "other").unwrap();
            owner.register(cx, "owner.root", &[], |_, _, _, cx| {
                cx.new(|_| Marker("root")).into()
            });
            owner.place_root(cx, "root", "owner.root");
            register_view(cx, &owner, "alpha", yard_shell::SideBar::Left);
            register_view(cx, &owner, "beta", yard_shell::SideBar::Left);
            register_view(cx, &other, "peer", yard_shell::SideBar::Left);
            register_view(cx, &owner, "excluded", yard_shell::SideBar::Right);
            track_session(cx, session_file.clone());
            (owner, other)
        });

        let window = open_window(cx);
        settle_session(cx);

        // 1. show_view opening a closed bar.
        let group_mark = trace.groups().len();
        let line_mark = trace.lines().len();
        window
            .update(cx, |_, window, cx| {
                owner.show_view(window, cx, "alpha");
            })
            .unwrap();
        draw(window, cx);
        let groups = trace.groups();
        let lines = trace.lines();
        assert_view_show(
            &groups[group_mark..],
            "alpha",
            "show",
            Some(("left", "alpha", "true")),
        );
        assert_eq!(visible_lines(&lines[line_mark..]), [("alpha", "true")]);
        assert_no_extra_session_change(&lines[line_mark..], "show_view open");
        settle_session(cx);

        // 2. show_view on already-shown view opens view-show with no side-bar-show or visible line.
        let group_mark = trace.groups().len();
        let line_mark = trace.lines().len();
        window
            .update(cx, |_, window, cx| {
                owner.show_view(window, cx, "alpha");
            })
            .unwrap();
        draw(window, cx);
        let groups = trace.groups();
        let lines = trace.lines();
        assert_view_show(&groups[group_mark..], "alpha", "show", None);
        assert!(visible_lines(&lines[line_mark..]).is_empty());
        assert_no_extra_session_change(&lines[line_mark..], "show_view repeat");

        // 3. toggle_view closing the shown view.
        let group_mark = trace.groups().len();
        let line_mark = trace.lines().len();
        window
            .update(cx, |_, window, cx| {
                owner.toggle_view(window, cx, "alpha");
            })
            .unwrap();
        draw(window, cx);
        let groups = trace.groups();
        let lines = trace.lines();
        assert_view_show(
            &groups[group_mark..],
            "alpha",
            "toggle",
            Some(("left", "alpha", "false")),
        );
        assert_eq!(visible_lines(&lines[line_mark..]), [("alpha", "false")]);
        assert_no_extra_session_change(&lines[line_mark..], "toggle_view close");
        settle_session(cx);

        // 4. focus_view opening a different view in one step.
        let group_mark = trace.groups().len();
        let line_mark = trace.lines().len();
        window
            .update(cx, |_, window, cx| {
                owner.focus_view(window, cx, "beta");
            })
            .unwrap();
        draw(window, cx);
        let groups = trace.groups();
        let lines = trace.lines();
        assert_view_show(
            &groups[group_mark..],
            "beta",
            "focus",
            Some(("left", "beta", "true")),
        );
        assert_eq!(visible_lines(&lines[line_mark..]), [("beta", "true")]);
        assert_no_extra_session_change(&lines[line_mark..], "focus_view open");
        settle_session(cx);

        // 5. show_view switching from beta to alpha logs beta=false before alpha=true.
        let group_mark = trace.groups().len();
        let line_mark = trace.lines().len();
        window
            .update(cx, |_, window, cx| {
                owner.show_view(window, cx, "alpha");
            })
            .unwrap();
        draw(window, cx);
        let groups = trace.groups();
        let lines = trace.lines();
        assert_view_show(
            &groups[group_mark..],
            "alpha",
            "show",
            Some(("left", "alpha", "true")),
        );
        assert_eq!(
            visible_lines(&lines[line_mark..]),
            [("beta", "false"), ("alpha", "true")]
        );
        assert_no_extra_session_change(&lines[line_mark..], "show_view switch");

        // 6. Refusals: unknown id, another extension's view, and excluded side bar.
        for id in ["unknown", "peer", "excluded"] {
            for (by, call) in [("show", 0), ("toggle", 1), ("focus", 2)] {
                let group_mark = trace.groups().len();
                let line_mark = trace.lines().len();
                window
                    .update(cx, |_, window, cx| match call {
                        0 => owner.show_view(window, cx, id),
                        1 => owner.toggle_view(window, cx, id),
                        _ => owner.focus_view(window, cx, id),
                    })
                    .unwrap();
                draw(window, cx);
                let groups = trace.groups();
                let lines = trace.lines();
                let group = assert_view_show(&groups[group_mark..], id, by, None);
                let inside = trace.lines_in(&group);
                assert!(
                    inside.iter().any(|line| line.level == Level::INFO),
                    "refusal for {id} ({by}) must log an INFO line inside view-show: {inside:?}"
                );
                assert!(visible_lines(&lines[line_mark..]).is_empty());
            }
        }

        // No warnings or errors anywhere in trace or diagnostics.
        assert!(
            trace.warnings().is_empty(),
            "unexpected warnings: {:?}",
            trace.warnings()
        );
        trace.assert_no_errors();
        assert!(
            trace
                .lines()
                .iter()
                .all(|line| line.level != Level::WARN && line.level != Level::ERROR),
            "unexpected WARN/ERROR trace lines"
        );
        assert!(
            trace
                .records()
                .iter()
                .all(|record| record.level != log::Level::Warn && record.level != log::Level::Error),
            "unexpected WARN/ERROR diagnostic records"
        );
    });
}
