//! window-bars part C: lifecycle groups, INFO refusals, and quiet per-frame drawing.
#[path = "window_bars_support/pages.rs"]
mod pages;
mod window_bars_support;

use gpui::{
    AnyWindowHandle, App, AppContext, Context, DismissEvent, EventEmitter, FocusHandle, Focusable,
    Global, InteractiveElement, IntoElement, Render, Styled, TestAppContext, Window, div, px,
};
use pages::*;
use tracing::Level;
use window_bars_support::*;
use yard_app::{Bars, Click, Item};
use yard_shell::Extension;
use yard_test::{Trace, TraceGroup, capture_logs};

struct SecondProbe(Extension);
impl Global for SecondProbe {}

fn second_pages(cx: &mut App, ext: &Extension) {
    cx.set_global(SecondProbe(ext.clone()));
    register_page(cx, ext, "other", "Other Page");
}

fn disabled_pages(cx: &mut App, ext: &Extension) {
    register_page(cx, ext, "disabled-page", "Disabled Page");
}

fn field<'a>(group: &'a TraceGroup, name: &str) -> &'a str {
    group
        .fields
        .get(name)
        .unwrap_or_else(|| panic!("missing {name}: {group:?}"))
}

fn assert_info_refusal(trace: &Trace, groups_mark: usize, lines_mark: usize, label: &str) {
    let groups = trace.groups();
    let lines = trace.lines();
    let new_lines = &lines[lines_mark..];
    assert!(
        new_lines.iter().any(|line| line.level == Level::INFO),
        "{label}: expected an INFO refusal in {new_lines:?} (groups: {:?})",
        &groups[groups_mark..]
    );
    assert!(
        new_lines
            .iter()
            .all(|line| line.level != Level::WARN && line.level != Level::ERROR),
        "{label}: unexpected WARN/ERROR in {new_lines:?}"
    );
}

#[gpui::test]
fn page_registration_open_close_and_bar_claims_log_groups_and_fields(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        let app = builder(Bars::default(), pages)
            .extension("second", second_pages)
            .extension("disabled", disabled_pages)
            .settings(serde_json::json!({
                "extensions": {"disabled": false},
                "theme": {"ui_font_size": 16}
            }))
            .boot(cx);
        let window: AnyWindowHandle = app.window().into();
        resize(window, cx, 1200., 900.);

        let groups = trace.groups();
        let mut registrations: Vec<_> = groups
            .iter()
            .filter(|g| g.name == "page-register")
            .map(|g| {
                assert_eq!(g.level, Level::INFO);
                (field(g, "extension"), field(g, "id"))
            })
            .collect();
        registrations.sort();
        assert_eq!(
            registrations,
            [
                ("probe", "one"),
                ("probe", "three"),
                ("probe", "two"),
                ("second", "other"),
            ]
        );

        let mark = trace.groups().len();
        open(window, cx, "one");
        open(window, cx, "two");
        open(window, cx, "one");
        let groups = trace.groups();
        let opens: Vec<_> = groups[mark..]
            .iter()
            .filter(|g| g.name == "page-open")
            .map(|g| {
                assert_eq!(g.level, Level::INFO);
                field(g, "page")
            })
            .collect();
        assert_eq!(opens, ["one", "two", "one"]);

        let mark = trace.groups().len();
        set_bars(
            window,
            cx,
            "one",
            PageBars::new()
                .title_bar(Tabs::new([tab("a"), tab("b")]).selected("a"))
                .status_bar([status_item("branch", "main")]),
        );
        set_bars(
            window,
            cx,
            "one",
            PageBars::new()
                .title_bar([status_item("swap", "Swapped")])
                .status_bar(Tabs::new([tab("s1")])),
        );
        set_bars(
            window,
            cx,
            "one",
            PageBars::new().title_bar(Tabs::new([tab("a")])),
        );
        set_bars(
            window,
            cx,
            "one",
            PageBars::new().status_bar([status_item("branch", "main")]),
        );
        set_bars(window, cx, "one", PageBars::new());

        let groups = trace.groups();
        let claims: Vec<_> = groups[mark..]
            .iter()
            .filter(|g| g.name == "page-bars")
            .map(|g| {
                assert_eq!(g.level, Level::INFO);
                (
                    field(g, "page").to_owned(),
                    field(g, "title_bar").to_ascii_lowercase(),
                    field(g, "status_bar").to_ascii_lowercase(),
                )
            })
            .collect();
        assert_eq!(
            claims,
            [
                ("one".into(), "tabs".into(), "items".into()),
                ("one".into(), "items".into(), "tabs".into()),
                ("one".into(), "tabs".into(), "none".into()),
                ("one".into(), "none".into(), "items".into()),
                ("one".into(), "none".into(), "none".into()),
            ]
        );

        let mark = trace.groups().len();
        close(window, cx, "one");
        close(window, cx, "two");
        let groups = trace.groups();
        let closes: Vec<_> = groups[mark..]
            .iter()
            .filter(|g| g.name == "page-close")
            .map(|g| {
                assert_eq!(g.level, Level::INFO);
                field(g, "page")
            })
            .collect();
        assert_eq!(closes, ["one", "two"]);

        assert!(trace.warnings().is_empty(), "{:?}", trace.warnings());
        trace.assert_no_errors();
    });
}

#[gpui::test]
fn page_and_layout_refusals_log_at_info_without_warnings_or_errors(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        let app = builder(Bars::default(), split_pages)
            .extension("second", second_pages)
            .boot(cx);
        let window: AnyWindowHandle = app.window().into();
        resize(window, cx, 1200., 900.);
        let mut visual = app.visual(cx);

        // `open_page` refusals: unknown id and another extension's page.
        for id in ["no-such-page", "other"] {
            let (g_mark, l_mark) = (trace.groups().len(), trace.lines().len());
            open(window, cx, id);
            assert_info_refusal(trace, g_mark, l_mark, &format!("open {id}"));
            let groups = trace.groups();
            let open_groups: Vec<_> = groups[g_mark..]
                .iter()
                .filter(|g| g.name == "page-open")
                .collect();
            assert_eq!(open_groups.len(), 1, "open {id}");
            assert_eq!(field(open_groups[0], "page"), id);
        }

        // `close_page` refusals: unopened page, unknown id, root id, and another extension's open page.
        window
            .update(cx, |_, window, cx| {
                let ext = cx.global::<SecondProbe>().0.clone();
                ext.open_page(window, cx, "other");
            })
            .unwrap();
        draw(window, cx);
        for id in ["one", "no-such-page", "document", "other"] {
            let (g_mark, l_mark) = (trace.groups().len(), trace.lines().len());
            close(window, cx, id);
            assert_info_refusal(trace, g_mark, l_mark, &format!("close {id}"));
            let groups = trace.groups();
            let close_groups: Vec<_> = groups[g_mark..]
                .iter()
                .filter(|g| g.name == "page-close")
                .collect();
            assert_eq!(close_groups.len(), 1, "close {id}");
            assert_eq!(field(close_groups[0], "page"), id);
        }

        // `set_page_bars` refusals: unknown id and another extension's page.
        for id in ["no-such-page", "other"] {
            let (g_mark, l_mark) = (trace.groups().len(), trace.lines().len());
            set_bars(
                window,
                cx,
                id,
                PageBars::new().title_bar([status_item("stolen", "Stolen")]),
            );
            assert_info_refusal(trace, g_mark, l_mark, &format!("set_page_bars {id}"));
        }

        // Zoom and directional focus moves refuse at `INFO` while a page shows.
        open(window, cx, "one");
        let page = focus_of(window, cx, "one");
        visual.update(|window, cx| page.focus(window, cx));
        for (action, expected) in [
            ("yard::ToggleZoom", "ToggleZoom"),
            ("yard::FocusLeft", "FocusLeft"),
            ("yard::FocusRight", "FocusRight"),
            ("yard::FocusUp", "FocusUp"),
            ("yard::FocusDown", "FocusDown"),
        ] {
            let (g_mark, l_mark) = (trace.groups().len(), trace.lines().len());
            dispatch(&mut visual, action);
            draw(window, cx);
            assert_info_refusal(trace, g_mark, l_mark, action);
            let groups = trace.groups();
            assert!(
                groups[g_mark..]
                    .iter()
                    .any(|g| g.name == "layout-action" && field(g, "action") == expected),
                "missing layout-action group for {action}: {:?}",
                &groups[g_mark..]
            );
        }

        control_focus(&mut visual, "yard-item-probe-title-left");
        draw(window, cx);
        for (action, expected) in [
            ("yard::FocusDown", "FocusDown"),
            ("yard::ToggleZoom", "ToggleZoom"),
        ] {
            let (g_mark, l_mark) = (trace.groups().len(), trace.lines().len());
            dispatch(&mut visual, action);
            draw(window, cx);
            assert_info_refusal(trace, g_mark, l_mark, action);
            let groups = trace.groups();
            assert!(
                groups[g_mark..]
                    .iter()
                    .any(|g| g.name == "layout-action" && field(g, "action") == expected),
                "missing layout-action group from bar item for {action}"
            );
        }

        assert!(trace.warnings().is_empty(), "{:?}", trace.warnings());
        trace.assert_no_errors();
    });
}

struct LogPopup(FocusHandle);
impl Focusable for LogPopup {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.0.clone()
    }
}
impl EventEmitter<DismissEvent> for LogPopup {}
impl Render for LogPopup {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("log-page-popup")
            .w(px(100.))
            .h(px(60.))
            .track_focus(&self.0)
    }
}

#[gpui::test]
fn drawing_pages_tabs_and_page_items_logs_nothing_above_trace(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        let (app, window) = app(cx, pages);
        let mut visual = app.visual(cx);

        for stage in 0..4 {
            match stage {
                0 => {}
                1 => open(window, cx, "one"),
                2 => set_bars(
                    window,
                    cx,
                    "one",
                    PageBars::new()
                        .title_bar(Tabs::new(MANY.map(tab)).selected("t00"))
                        .status_bar([Item::new("p-popup").text("Details").on_click(Click::popup(
                            |_, cx| {
                                let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                                cx.new(|_| LogPopup(focus)).into()
                            },
                        ))]),
                ),
                _ => {
                    click(&mut visual, "yard-item-p-popup");
                    app.draw(cx);
                    bounds(&mut visual, "yard-popup-p-popup");
                }
            }

            let (groups, lines, records) = (
                trace.groups().len(),
                trace.lines().len(),
                trace.records().len(),
            );
            visual.update(|window, cx| {
                for _ in 0..5 {
                    window.refresh();
                    window.draw(cx).clear(cx);
                }
            });
            let groups = trace.groups().split_off(groups);
            let lines = trace.lines().split_off(lines);
            let records = trace.records().split_off(records);
            assert!(
                groups
                    .iter()
                    .all(|g| !g.target.starts_with("yard_") || g.level == Level::TRACE),
                "stage {stage}: {groups:?}"
            );
            assert!(
                lines
                    .iter()
                    .all(|l| !l.target.starts_with("yard_") || l.level == Level::TRACE),
                "stage {stage}: {lines:?}"
            );
            assert!(
                records
                    .iter()
                    .all(|r| !r.target.starts_with("yard_") || r.level == log::Level::Trace),
                "stage {stage}: {records:?}"
            );
        }
        trace.assert_no_errors();
    });
}
