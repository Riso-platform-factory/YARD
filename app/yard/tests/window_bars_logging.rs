mod window_bars_support;

use gpui::TestAppContext;
use tracing::Level;
use window_bars_support::*;
use yard_app::{Bars, Meet, SideBar};
use yard_test::{TraceGroup, capture_logs, press_key};

fn field<'a>(group: &'a TraceGroup, name: &str) -> &'a str {
    group
        .fields
        .get(name)
        .unwrap_or_else(|| panic!("missing {name}: {group:?}"))
}

#[gpui::test]
fn registration_selection_and_focus_are_operations_and_drawing_is_quiet(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        let app = large_app(
            cx,
            Bars::default()
                .title_bar(Meet::Joined)
                .status_bar(Meet::Joined),
            with_bars,
        );
        let mut visual = app.visual(cx);
        let groups = trace.groups();
        let mut views: Vec<_> = groups
            .iter()
            .filter(|g| g.name == "view-register")
            .map(|g| {
                assert_eq!(g.level, Level::INFO);
                (
                    field(g, "extension"),
                    field(g, "id"),
                    field(g, "side_bar").to_ascii_lowercase(),
                )
            })
            .collect();
        views.sort();
        assert_eq!(
            views,
            [
                ("probe", "explorer", String::from("left")),
                ("probe", "favorites", String::from("left")),
                ("probe", "history", String::from("right")),
                ("probe", "outline", String::from("right")),
                ("probe", "search", String::from("left")),
            ]
        );

        let mark = groups.len();
        for icon in [
            "yard-view-icon-explorer",
            "yard-view-icon-search",
            "yard-view-icon-search",
        ] {
            click(&mut visual, icon);
            app.draw(cx);
        }
        let groups = trace.groups();
        let changes: Vec<_> = groups[mark..]
            .iter()
            .filter(|g| g.name == "side-bar-show")
            .map(|g| {
                assert_eq!(g.level, Level::INFO);
                assert_eq!(field(g, "side_bar").to_ascii_lowercase(), "left");
                (field(g, "view"), field(g, "open"))
            })
            .collect();
        assert_eq!(
            changes,
            [
                ("explorer", "true"),
                ("search", "true"),
                ("search", "false")
            ]
        );

        visual.update(|window, cx| {
            yard_shell::node_focus_handle(cx, "probe-title-left")
                .unwrap()
                .focus(window, cx)
        });
        app.draw(cx);
        let mark = trace.groups().len();
        press_key(&mut visual, "f6");
        app.draw(cx);
        let groups = trace.groups();
        let focus: Vec<_> = groups[mark..]
            .iter()
            .filter(|g| g.name == "window-focus-region")
            .map(|g| {
                assert_eq!(g.level, Level::INFO);
                field(g, "region")
                    .to_ascii_lowercase()
                    .replace(['-', '_'], "")
            })
            .collect();
        assert_eq!(focus, ["activitybar"]);

        click(&mut visual, TOGGLE_RIGHT);
        app.draw(cx);
        assert_state(&mut visual, SideBar::Right, true, "outline");
        let groups_before = trace.groups().len();
        let lines_before = trace.lines().len();
        let records_before = trace.records().len();
        visual.update(|window, cx| {
            for _ in 0..5 {
                window.refresh();
                window.draw(cx).clear(cx);
            }
        });
        let belongs_to_yard = |target: &str| target.starts_with("yard_");
        let groups = trace.groups();
        let lines = trace.lines();
        let records = trace.records();
        let loud_groups: Vec<_> = groups[groups_before..]
            .iter()
            .filter(|g| belongs_to_yard(&g.target) && g.level != Level::TRACE)
            .collect();
        let loud_lines: Vec<_> = lines[lines_before..]
            .iter()
            .filter(|l| belongs_to_yard(&l.target) && l.level != Level::TRACE)
            .collect();
        let loud_records: Vec<_> = records[records_before..]
            .iter()
            .filter(|r| belongs_to_yard(&r.target) && r.level != log::Level::Trace)
            .collect();
        assert!(
            loud_groups.is_empty() && loud_lines.is_empty() && loud_records.is_empty(),
            "{loud_groups:?} {loud_lines:?} {loud_records:?}"
        );
        trace.assert_no_errors();
    });
}

#[gpui::test]
fn a_duplicate_registration_reports_an_error_in_the_losing_extensions_group(
    cx: &mut TestAppContext,
) {
    fn first(cx: &mut gpui::App, ext: &yard_shell::Extension) {
        root(cx, ext);
        register(cx, ext, "shared", SideBar::Left, "First", 0);
    }
    fn second(cx: &mut gpui::App, ext: &yard_shell::Extension) {
        register(cx, ext, "shared", SideBar::Left, "Second", 0);
    }
    capture_logs(|trace| {
        let _app = builder(Bars::default(), first)
            .extension("second", second)
            .boot(cx);
        let groups = trace.groups();
        for (owner, refused) in [("probe", false), ("second", true)] {
            let registrations: Vec<_> = groups
                .iter()
                .filter(|group| {
                    group.name == "view-register"
                        && field(group, "extension") == owner
                        && field(group, "id") == "shared"
                })
                .collect();
            assert_eq!(registrations.len(), 1);
            let errors: Vec<_> = trace
                .lines_in(registrations[0])
                .into_iter()
                .filter(|line| line.level == Level::ERROR)
                .collect();
            assert_eq!(errors.len(), usize::from(refused), "{owner}: {errors:?}");
        }
    });
}

#[gpui::test]
fn required_regions_ignore_exclusion_with_one_warning_each(cx: &mut TestAppContext) {
    use yard_app::Region;

    capture_logs(|trace| {
        let app = large_app(
            cx,
            both_open()
                .title_bar(Meet::Joined)
                .without(Region::TitleBar)
                .without(Region::Body),
            with_bars,
        );
        let lines = trace.lines();
        let warnings = trace.warnings();
        let count = |region: &str| {
            let names_region = |s: &str| {
                s.to_ascii_lowercase()
                    .replace(['-', '_', ' '], "")
                    .contains(region)
            };
            let structured = lines
                .iter()
                .filter(|line| {
                    line.level == Level::WARN
                        && (names_region(&line.message)
                            || line.fields.values().any(|value| names_region(value)))
                })
                .count();
            structured.max(
                warnings
                    .iter()
                    .filter(|message| names_region(message))
                    .count(),
            )
        };
        let mut visual = app.visual(cx);
        let observed = (
            count("titlebar"),
            count("body"),
            visual.debug_bounds(TITLE).is_some(),
            visual.debug_bounds(BODY).is_some(),
            visual.debug_bounds("document").is_some(),
            visual.debug_bounds(TOGGLE_LEFT).is_some(),
            visual.debug_bounds(TOGGLE_RIGHT).is_some(),
        );
        assert_eq!(observed, (1, 1, true, true, true, true, true));
        let title = bounds(&mut visual, TITLE);
        let caption = visual.update(|window, cx| yard_ui::caption_footprint(window, cx));
        if cfg!(target_os = "macos") {
            assert!(bounds(&mut visual, "probe-title-left").left() >= title.left() + caption[0]);
        }
        if cfg!(target_os = "windows") {
            assert!(bounds(&mut visual, TOGGLE_RIGHT).right() <= title.right() - caption[1]);
        }
    });
}

#[gpui::test]
fn window_bar_colors_use_the_standard_registration_group_and_counts(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        let _app = large_app(cx, Bars::default(), root);
        let groups = trace.groups();
        let registrations: Vec<_> = groups
            .iter()
            .filter(|group| group.name == "color-register" && field(group, "extension") == "yard")
            .collect();
        assert_eq!(registrations.len(), 1, "one platform color registration");
        let group = registrations[0];
        assert_eq!(group.level, Level::INFO);
        assert_eq!(field(group, "count"), "4");
        assert!(trace.lines_in(group).iter().any(|line| {
            line.level == Level::DEBUG
                && line
                    .fields
                    .get("accepted")
                    .is_some_and(|count| count == "4")
                && line.fields.get("refused").is_some_and(|count| count == "0")
        }));
    });
}

#[gpui::test]
fn the_region_focus_span_contains_the_shell_focus_change(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        let app = large_app(cx, Bars::default(), with_bars);
        let mut visual = app.visual(cx);
        visual.update(|window, cx| {
            yard_shell::node_focus_handle(cx, "probe-status-left")
                .unwrap()
                .focus(window, cx);
        });
        app.draw(cx);
        let start = trace.groups().len();
        press_key(&mut visual, "f6");
        app.draw(cx);
        visual.update(|window, cx| {
            assert!(
                yard_shell::node_focus_handle(cx, "probe-title-left")
                    .unwrap()
                    .is_focused(window)
            );
        });
        let groups = trace.groups();
        let moved = &groups[start..];
        let region = moved
            .iter()
            .find(|group| group.name == "window-focus-region")
            .unwrap();
        let change = moved
            .iter()
            .find(|group| {
                group.name == "focus-change" && field(group, "node") == "probe-title-left"
            })
            .expect("shell logs the new focus");
        assert!(
            trace
                .lines_in(change)
                .iter()
                .any(|line| line.message == "focused")
        );
        let mut parent = change.parent;
        while let Some(id) = parent {
            if id == region.id {
                return;
            }
            parent = groups
                .iter()
                .find(|group| group.id == id)
                .and_then(|group| group.parent);
        }
        panic!("focus change {change:?} was outside {region:?}");
    });
}

#[gpui::test]
fn width_only_drag_and_reset_do_not_log_a_side_bar_show(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        let app = large_app(cx, both_open(), populated);
        let mut visual = app.visual(cx);
        let start = trace.groups().len();
        let from = bounds(&mut visual, SASH_LEFT).center();
        drag(
            &mut visual,
            from,
            gpui::point(from.x + gpui::px(48.), from.y),
        );
        app.draw(cx);
        assert_eq!(state(&mut visual, SideBar::Left).width_rems, 19.);
        let from = bounds(&mut visual, SASH_LEFT).center();
        double_click(&mut visual, from);
        app.draw(cx);
        assert_eq!(state(&mut visual, SideBar::Left).width_rems, 16.);
        assert!(
            trace.groups()[start..]
                .iter()
                .all(|group| group.name != "side-bar-show")
        );
    });
}

#[gpui::test]
fn retired_anchor_ids_are_refused_in_startup_and_live_creations(cx: &mut TestAppContext) {
    fn child_ids(cx: &mut gpui::App, ext: &yard_shell::Extension) {
        cx.set_global(Probe(ext.clone()));
        ext.place_root(cx, "document", "yard.row");
        for id in REMOVED {
            ext.place(cx, id, "yard.row", "document", "children");
        }
    }

    capture_logs(|trace| {
        let app = large_app(cx, Bars::default(), child_ids);
        let mut visual = app.visual(cx);
        let startup_end = trace.groups().len();
        visual.update(|window, cx| {
            let ext = cx.global::<Probe>().0.clone();
            for id in REMOVED {
                ext.add(window, cx, id, "yard.row", "document", "children");
            }
        });
        app.draw(cx);
        let groups = trace.groups();
        let rejected = |groups: &[TraceGroup], id: &str, operation: &str| {
            groups.iter().any(|group| {
                group.name == operation
                    && group.fields.get("node").is_some_and(|node| node == id)
                    && trace.lines_in(group).iter().any(|line| {
                        line.level == Level::INFO
                            && (line.message.contains("reserv")
                                || line.message.contains("retir")
                                || line.fields.values().any(|value| {
                                    value.contains("reserv") || value.contains("retir")
                                }))
                    })
            })
        };
        for id in REMOVED {
            assert!(
                rejected(&groups[..startup_end], id, "node-place"),
                "place {id}"
            );
            assert!(
                rejected(&groups[startup_end..], id, "layout-op"),
                "add {id}"
            );
        }
        visual.update(|window, cx| {
            assert_eq!(yard_shell::window_user_layer_len(window, cx), 0);
            assert!(
                yard_shell::inspect(cx)
                    .iter()
                    .all(|node| !REMOVED.contains(&node.id.as_str()))
            );
        });
        trace.assert_no_errors();
    });
}

#[gpui::test]
fn retired_anchor_ids_are_refused_as_extension_roots(cx: &mut TestAppContext) {
    fn root_ids(cx: &mut gpui::App, ext: &yard_shell::Extension) {
        for id in REMOVED {
            ext.place_root(cx, id, "yard.row");
        }
        ext.place_root(cx, "document", "yard.row");
    }
    capture_logs(|trace| {
        let app = large_app(cx, Bars::default(), root_ids);
        let mut visual = app.visual(cx);
        let groups = trace.groups();
        for id in REMOVED {
            let group = groups
                .iter()
                .find(|group| {
                    group.name == "root-place"
                        && group.fields.get("node").is_some_and(|node| node == id)
                })
                .unwrap();
            assert!(
                trace
                    .lines_in(group)
                    .iter()
                    .any(|line| line.level == Level::INFO
                        && (line.message.contains("reserv")
                            || line.message.contains("retir")
                            || line
                                .fields
                                .values()
                                .any(|value| value.contains("reserv") || value.contains("retir")))),
                "root-place {id}"
            );
        }
        visual.update(|_, cx| {
            let tree = yard_shell::inspect(cx);
            assert_eq!(tree.len(), 1);
            assert_eq!(tree[0].id, "document");
        });
        trace.assert_no_errors();
    });
}
