mod window_bars_support;

use gpui::{
    App, AppContext, Context, FocusHandle, Focusable, InteractiveElement, Render, Styled,
    TestAppContext, Window, div, px,
};
use tracing::Level;
use window_bars_support::*;
use yard_app::{Bar, Bars, Click, End, Item, Side};
use yard_shell::Extension;
use yard_test::{TraceGroup, capture_logs, press_key};
use yard_ui::IconName;

yard_test::install_before_main!();

gpui::actions!(probe, [LogItemAction]);

struct Popup(FocusHandle);
impl Focusable for Popup {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.0.clone()
    }
}
impl gpui::EventEmitter<gpui::DismissEvent> for Popup {}
impl Render for Popup {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl gpui::IntoElement {
        div()
            .id("log-popup")
            .w(px(100.))
            .h(px(80.))
            .track_focus(&self.0)
    }
}

fn first(cx: &mut App, ext: &Extension) {
    root(cx, ext);
    ext.register_item(
        cx,
        Item::new("action")
            .at(Bar::Title(Side::Left))
            .text("Run")
            .on_click(Click::action(LogItemAction)),
    );
    ext.on_action(cx, |_: &LogItemAction, _, _| {
        tracing::info!("item action handled")
    });
    ext.register_item(
        cx,
        Item::new("popup")
            .at(Bar::Status(Side::Right))
            .text("Details")
            .on_click(Click::popup(|_, cx| {
                let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                cx.new(|_| Popup(focus)).into()
            })),
    );
    ext.register_item(cx, Item::new("empty").at(Bar::Title(Side::Center)));
    ext.register_item(
        cx,
        Item::new("no-icon")
            .at(Bar::Activity(End::Top))
            .text("No icon"),
    );
    ext.register_item(
        cx,
        Item::new("activity")
            .at(Bar::Activity(End::Bottom))
            .icon(IconName::Check.into()),
    );
}

fn second(cx: &mut App, ext: &Extension) {
    ext.register_item(
        cx,
        Item::new("action")
            .at(Bar::Status(Side::Left))
            .text("Duplicate"),
    );
}

fn field<'a>(group: &'a TraceGroup, name: &str) -> &'a str {
    group
        .fields
        .get(name)
        .unwrap_or_else(|| panic!("missing {name}: {group:?}"))
}

fn bar_name(value: &str) -> String {
    value
        .to_ascii_lowercase()
        .replace([' ', '-', '_'], "")
        .trim_end_matches("bar")
        .to_owned()
}

#[gpui::test]
fn item_operations_have_context_and_refusals_are_the_only_errors(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        let app = builder(Bars::default(), first)
            .extension("second", second)
            .boot(cx);
        resize(app.window().into(), cx, 1200., 900.);
        let mut visual = app.visual(cx);
        let groups = trace.groups();
        let registrations: Vec<_> = groups
            .iter()
            .filter(|g| {
                g.name == "item-register" && matches!(field(g, "extension"), "probe" | "second")
            })
            .collect();
        assert_eq!(registrations.len(), 6);
        let mut refusal_lines = Vec::new();
        for (extension, id, bar, side, refused) in [
            ("probe", "action", "title", "left", false),
            ("probe", "popup", "status", "right", false),
            ("probe", "empty", "title", "center", true),
            ("probe", "no-icon", "activity", "top", true),
            ("probe", "activity", "activity", "bottom", false),
            ("second", "action", "status", "left", true),
        ] {
            let matches: Vec<_> = registrations
                .iter()
                .filter(|g| field(g, "extension") == extension && field(g, "id") == id)
                .collect();
            assert_eq!(matches.len(), 1, "{extension}/{id}");
            let group = matches[0];
            assert_eq!(group.level, Level::INFO);
            assert_eq!(bar_name(field(group, "bar")), bar);
            assert_eq!(field(group, "side").to_ascii_lowercase(), side);
            let errors: Vec<_> = trace
                .lines_in(group)
                .into_iter()
                .filter(|line| line.level == Level::ERROR)
                .collect();
            assert_eq!(
                errors.len(),
                usize::from(refused),
                "{extension}/{id}: {errors:?}"
            );
            refusal_lines.extend(errors);
        }

        let mark = groups.len();
        visual.update(|_, cx| {
            let ext = cx.global::<Probe>().0.clone();
            ext.update_item(cx, "action", |item| item.text("Run now"));
            ext.set_item_hidden(cx, "activity", true);
            ext.set_item_hidden(cx, "activity", false);
        });
        app.draw(cx);
        click(&mut visual, "yard-item-action");
        app.draw(cx);
        click(&mut visual, "yard-item-popup");
        app.draw(cx);
        press_key(&mut visual, "escape");
        app.draw(cx);

        let groups = trace.groups();
        let mut operations = Vec::new();
        for group in &groups[mark..] {
            if !matches!(
                group.name.as_str(),
                "item-update" | "item-popup" | "item-click"
            ) {
                continue;
            }
            assert_eq!(group.level, Level::INFO);
            assert_eq!(field(group, "extension"), "probe");
            if group.name == "item-click" {
                let handler = groups
                    .iter()
                    .find(|candidate| {
                        candidate.name == "extension-action" && candidate.parent == Some(group.id)
                    })
                    .expect("action handler ran inside item-click");
                assert!(
                    trace
                        .lines_in(handler)
                        .iter()
                        .any(|line| line.message == "item action handled")
                );
            }
            operations.push((
                group.name.as_str(),
                field(group, "id"),
                group.fields.get("open").map(String::as_str),
            ));
        }
        assert_eq!(
            operations,
            [
                ("item-update", "action", None),
                ("item-update", "activity", None),
                ("item-update", "activity", None),
                ("item-click", "action", None),
                ("item-popup", "popup", Some("true")),
                ("item-popup", "popup", Some("false")),
            ]
        );
        let errors: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|line| line.level == Level::ERROR)
            .collect();
        assert_eq!(errors.len(), refusal_lines.len(), "{errors:?}");
        let diagnostics: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| record.level == log::Level::Error)
            .collect();
        assert_eq!(diagnostics.len(), refusal_lines.len(), "{diagnostics:?}");
    });
}

#[gpui::test]
fn drawing_closed_or_open_popups_logs_nothing_above_trace(cx: &mut TestAppContext) {
    fn fixture(cx: &mut App, ext: &Extension) {
        root(cx, ext);
        ext.register_item(
            cx,
            Item::new("popup")
                .at(Bar::Status(Side::Right))
                .text("Details")
                .on_click(Click::popup(|_, cx| {
                    let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                    cx.new(|_| Popup(focus)).into()
                })),
        );
    }

    capture_logs(|trace| {
        let app = large_app(cx, Bars::default(), fixture);
        let mut visual = app.visual(cx);
        for open in [false, true] {
            if open {
                click(&mut visual, "yard-item-popup");
                app.draw(cx);
                bounds(&mut visual, "yard-popup-popup");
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
                "{groups:?}"
            );
            assert!(
                lines
                    .iter()
                    .all(|l| !l.target.starts_with("yard_") || l.level == Level::TRACE),
                "{lines:?}"
            );
            assert!(
                records
                    .iter()
                    .all(|r| !r.target.starts_with("yard_") || r.level == log::Level::Trace),
                "{records:?}"
            );
        }
        trace.assert_no_errors();
    });
}

fn hover_tooltip_titles(
    visual: &mut gpui::VisualTestContext,
    cx: &mut TestAppContext,
    trace: &yard_test::Trace,
    selector: &'static str,
) -> Vec<String> {
    let off = gpui::point(px(2.), px(2.));
    visual.simulate_mouse_move(off, None, Default::default());
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
    let mark = trace.groups().len();
    let at = bounds(visual, selector).center();
    visual.simulate_mouse_move(at, None, Default::default());
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let early = trace.groups()[mark..]
        .iter()
        .filter(|g| g.name == "tooltip-show")
        .count();
    assert_eq!(early, 0, "{selector}: tooltip showed before hover delay");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(600));
    cx.run_until_parked();
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    trace.groups()[mark..]
        .iter()
        .filter(|g| g.name == "tooltip-show")
        .map(|g| field(g, "title").to_owned())
        .collect()
}

#[gpui::test]
fn item_tooltips_on_hover_follow_truncation_override_and_popup_state(cx: &mut TestAppContext) {
    let long_auto = "Long item without tooltip ".repeat(8);
    fn fixture(cx: &mut App, ext: &Extension) {
        let long_auto = "Long item without tooltip ".repeat(8);
        let long_own = "Long item with own tooltip ".repeat(8);
        root(cx, ext);
        ext.register_item(
            cx,
            Item::new("cut-auto")
                .at(Bar::Status(Side::Left))
                .text(long_auto),
        );
        ext.register_item(
            cx,
            Item::new("cut-own")
                .at(Bar::Status(Side::Left))
                .text(long_own)
                .tooltip("Own tip"),
        );
        ext.register_item(cx, Item::new("fits").at(Bar::Status(Side::Left)).text("Ok"));
        ext.register_item(
            cx,
            Item::new("pop")
                .at(Bar::Status(Side::Right))
                .text("Menu")
                .tooltip("Menu tip")
                .on_click(Click::popup(|_, cx| {
                    let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                    cx.new(|_| Popup(focus)).into()
                })),
        );
    }

    capture_logs(|trace| {
        let app = large_app(cx, Bars::default(), fixture);
        let mut visual = app.visual(cx);
        assert_eq!(
            hover_tooltip_titles(&mut visual, cx, trace, "yard-item-cut-auto"),
            [long_auto]
        );
        assert_eq!(
            hover_tooltip_titles(&mut visual, cx, trace, "yard-item-cut-own"),
            ["Own tip"]
        );
        assert!(
            hover_tooltip_titles(&mut visual, cx, trace, "yard-item-fits").is_empty(),
            "text that fits without a tooltip must show none"
        );
        assert_eq!(
            hover_tooltip_titles(&mut visual, cx, trace, "yard-item-pop"),
            ["Menu tip"]
        );

        click(&mut visual, "yard-item-pop");
        app.draw(cx);
        bounds(&mut visual, "yard-popup-pop");
        assert!(
            hover_tooltip_titles(&mut visual, cx, trace, "yard-item-pop").is_empty(),
            "no tooltip may show while the item's popup is open"
        );

        press_key(&mut visual, "escape");
        app.draw(cx);
        absent(&mut visual, &["yard-popup-pop"]);
        assert_eq!(
            hover_tooltip_titles(&mut visual, cx, trace, "yard-item-pop"),
            ["Menu tip"],
            "tooltip must show again after the popup closes"
        );
        trace.assert_no_errors();
    });
}

#[gpui::test]
fn equal_update_logs_single_debug_line_and_open_popup_update_logs_no_close(
    cx: &mut TestAppContext,
) {
    struct SavedClick(Click);
    impl gpui::Global for SavedClick {}

    capture_logs(|trace| {
        let app = large_app(cx, Bars::default(), |cx, ext| {
            root(cx, ext);
            let click = Click::popup(|_, cx| {
                let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                cx.new(|_| Popup(focus)).into()
            });
            cx.set_global(SavedClick(click.clone()));
            ext.register_item(
                cx,
                Item::new("pop")
                    .at(Bar::Status(Side::Right))
                    .icon(IconName::Check.into())
                    .text("Details")
                    .tooltip("Tip")
                    .order(1)
                    .on_click(click),
            );
            ext.register_item(
                cx,
                Item::new("act")
                    .at(Bar::Status(Side::Left))
                    .icon(IconName::Check.into())
                    .text("Run")
                    .tooltip("Run tip")
                    .order(2)
                    .on_click(Click::action(LogItemAction)),
            );
        });
        let mut visual = app.visual(cx);
        click(&mut visual, "yard-item-pop");
        app.draw(cx);
        bounds(&mut visual, "yard-popup-pop");

        let equal_mark = trace.groups().len();
        let saved_click = cx.read(|cx| cx.global::<SavedClick>().0.clone());
        cx.update(|cx| {
            let ext = cx.global::<Probe>().0.clone();
            ext.update_item(cx, "pop", move |item| {
                item.at(Bar::Status(Side::Right))
                    .icon(IconName::Check.into())
                    .text("Details")
                    .tooltip("Tip")
                    .order(1)
                    .on_click(saved_click)
            });
            ext.update_item(cx, "act", |item| {
                item.at(Bar::Status(Side::Left))
                    .icon(IconName::Check.into())
                    .text("Run")
                    .tooltip("Run tip")
                    .order(2)
                    .on_click(Click::action(LogItemAction))
            });
        });
        app.draw(cx);
        let groups = trace.groups();
        let equal_updates: Vec<_> = groups[equal_mark..]
            .iter()
            .filter(|g| g.name == "item-update")
            .collect();
        assert_eq!(equal_updates.len(), 2, "{equal_updates:?}");
        for (group, id) in equal_updates.iter().zip(["pop", "act"]) {
            assert_eq!(group.level, Level::INFO);
            assert_eq!(field(group, "extension"), "probe");
            assert_eq!(field(group, "id"), id);
            let debug_lines = trace
                .lines_in(group)
                .into_iter()
                .filter(|line| line.level == Level::DEBUG)
                .count();
            assert_eq!(debug_lines, 1, "{id}: {:?}", trace.lines_in(group));
        }
        assert!(
            groups[equal_mark..].iter().all(|g| g.name != "item-popup"
                || g.fields.get("open").map(String::as_str) != Some("false")),
            "equal update must not log item-popup open=false: {:?}",
            &groups[equal_mark..]
        );

        let change_mark = groups.len();
        cx.update(|cx| {
            cx.global::<Probe>()
                .0
                .clone()
                .update_item(cx, "pop", |item| item.text("Changed"));
        });
        app.draw(cx);
        bounds(&mut visual, "yard-popup-pop");
        let groups = trace.groups();
        assert!(
            groups[change_mark..]
                .iter()
                .any(|g| g.name == "item-update" && field(g, "id") == "pop")
        );
        assert!(
            groups[change_mark..].iter().all(|g| g.name != "item-popup"
                || g.fields.get("open").map(String::as_str) != Some("false")),
            "updating an item with an open popup must not log item-popup open=false: {:?}",
            &groups[change_mark..]
        );

        let close_mark = groups.len();
        press_key(&mut visual, "escape");
        app.draw(cx);
        absent(&mut visual, &["yard-popup-pop"]);
        assert!(
            trace.groups()[close_mark..].iter().any(|g| {
                g.name == "item-popup"
                    && field(g, "id") == "pop"
                    && g.fields.get("open").map(String::as_str) == Some("false")
            }),
            "closing the popup must log item-popup open=false"
        );
        trace.assert_no_errors();
    });
}
