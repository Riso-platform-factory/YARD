//! Logging and privacy tests for `locale-formats` (#74), part B:
//! verifies `settings-editor-change{section, field}` on language changes and that
//! planted configured language tags never appear in any trace group, trace line,
//! or diagnostic log record.
//!
//! Kept in its own integration test file so `yard_test::capture_logs` owns the
//! binary's tracing router and diagnostic logger cleanly across repeated runs.

use gpui::{
    AnyWindowHandle, Bounds, Hsla, Modifiers, Pixels, Quad, TestAppContext, VisualTestContext,
    WindowHandle, px, size,
};
use serde_json::json;
use std::collections::BTreeMap;
use yard_shell::Shell;
use yard_test::{TestApp, Trace, TraceGroup, capture_logs, press_key};

yard_test::install_before_main!();

const PLANTED_INITIAL_TAG: &str = "qaa-x-sntl74b";
const PLANTED_INITIAL_TOKEN: &str = "sntl74b";
const PLANTED_UPDATED_TAG: &str = "fr-x-priv74c";
const PLANTED_UPDATED_TOKEN: &str = "priv74c";

fn draw_frames(window: WindowHandle<Shell>, cx: &mut TestAppContext, frames: usize) {
    for _ in 0..frames {
        AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| {
                window.simulate_next_frame(cx);
                window.refresh();
                let _ = window.draw(cx);
            })
            .unwrap();
        cx.run_until_parked();
    }
}

const MENU_ROWS: &[&str] = &["menu-row-0", "menu-row-1", "menu-row-2", "menu-row-3"];

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} has bounds"));
    visual.simulate_click(bounds.center(), Modifiers::default());
}

fn has_border(quad: &Quad) -> bool {
    quad.border_widths.top.as_f32() > 0.
        || quad.border_widths.right.as_f32() > 0.
        || quad.border_widths.bottom.as_f32() > 0.
        || quad.border_widths.left.as_f32() > 0.
}

fn has_focus_ring_in(
    quads: &[Quad],
    bounds: Bounds<Pixels>,
    scale_factor: f32,
    border_focused: Hsla,
) -> bool {
    const TOLERANCE: f32 = 4.0;
    quads.iter().any(|quad| {
        if quad.border_color != border_focused || !has_border(quad) {
            return false;
        }
        let in_pixels = quad.bounds.map(|edge| px(edge.as_f32() / scale_factor));
        f32::from(in_pixels.left()) >= f32::from(bounds.left()) - TOLERANCE
            && f32::from(in_pixels.top()) >= f32::from(bounds.top()) - TOLERANCE
            && f32::from(in_pixels.right()) <= f32::from(bounds.right()) + TOLERANCE
            && f32::from(in_pixels.bottom()) <= f32::from(bounds.bottom()) + TOLERANCE
    })
}

fn ring_visible_on(visual: &mut VisualTestContext, selector: &'static str) -> bool {
    let Some(bounds) = visual.debug_bounds(selector) else {
        return false;
    };
    let (quads, scale, border_focused) = visual.update(|window, cx| {
        (
            window.painted_quads(),
            window.scale_factor(),
            yard_ui::palette(cx).border_focused,
        )
    });
    has_focus_ring_in(&quads, bounds, scale, border_focused)
}

fn focus_language_dropdown(
    visual: &mut VisualTestContext,
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
) {
    for _ in 0..20 {
        if ring_visible_on(visual, "field:language.locale") {
            return;
        }
        visual.simulate_keystrokes("tab");
        draw_frames(window, cx, 1);
    }
    panic!("Tab must reach field:language.locale");
}

fn find_menu_row_index(
    visual: &mut VisualTestContext,
    item_selector: &'static str,
    max_rows: usize,
) -> usize {
    let item_bounds = visual
        .debug_bounds(item_selector)
        .unwrap_or_else(|| panic!("expected dropdown option {item_selector:?}"));
    for (index, &row_selector) in MENU_ROWS.iter().take(max_rows).enumerate() {
        if visual
            .debug_bounds(row_selector)
            .is_some_and(|row_bounds| row_bounds.intersect(&item_bounds) == item_bounds)
        {
            return index;
        }
    }
    panic!("could not find row index for {item_selector:?} among {max_rows} rows");
}

fn clean_field(value: &str) -> &str {
    value.trim_matches('"')
}

fn has_ancestor(groups: &BTreeMap<u64, TraceGroup>, start: u64, ancestor: u64) -> bool {
    let mut current = groups.get(&start).and_then(|group| group.parent);
    while let Some(id) = current {
        if id == ancestor {
            return true;
        }
        current = groups.get(&id).and_then(|group| group.parent);
    }
    false
}

fn assert_no_planted_tags(trace: &Trace, sentinels: &[&str]) {
    let contains_any = |text: &str| {
        let lower = text.to_ascii_lowercase();
        sentinels
            .iter()
            .copied()
            .find(|sentinel| lower.contains(&sentinel.to_ascii_lowercase()))
    };

    for group in trace.groups() {
        if let Some(leaked) = contains_any(&group.name).or_else(|| contains_any(&group.target)) {
            panic!("trace group leaked configured tag {leaked:?}: {group:#?}");
        }
        for (key, value) in &group.fields {
            if let Some(leaked) = contains_any(key).or_else(|| contains_any(value)) {
                panic!("trace group field leaked configured tag {leaked:?}: {group:#?}");
            }
        }
    }

    for line in trace.lines() {
        if let Some(leaked) = contains_any(&line.target).or_else(|| contains_any(&line.message)) {
            panic!("trace line leaked configured tag {leaked:?}: {line:#?}");
        }
        for (key, value) in &line.fields {
            if let Some(leaked) = contains_any(key).or_else(|| contains_any(value)) {
                panic!("trace line field leaked configured tag {leaked:?}: {line:#?}");
            }
        }
    }

    for record in trace.records() {
        if let Some(leaked) = contains_any(&record.target).or_else(|| contains_any(&record.message))
        {
            panic!("diagnostic record leaked configured tag {leaked:?}: {record:#?}");
        }
    }
}

#[gpui::test]
fn language_dropdown_logs_settings_editor_change_and_never_logs_configured_tags(
    cx: &mut TestAppContext,
) {
    capture_logs(|trace| {
        // 1. Boot with a planted unsupported tag so startup `locale-apply` and initial
        //    settings rendering run inside the capture.
        let app = TestApp::builder()
            .settings(json!({"language": {"locale": PLANTED_INITIAL_TAG}}))
            .extension("settings_editor", settings_editor::init)
            .boot(cx);
        let window = app.window();
        cx.simulate_window_resize(window.into(), size(px(1000.), px(800.)));
        draw_frames(window, cx, 1);

        let mut visual = app.visual(cx);
        visual.dispatch_action(settings_editor::Open);
        draw_frames(window, cx, 2);
        click(&mut visual, "settings-nav:general");
        draw_frames(window, cx, 1);

        // 2. Open the dropdown and confirm the kept planted tag (no rewrite).
        focus_language_dropdown(&mut visual, window, cx);
        press_key(&mut visual, "enter");
        draw_frames(window, cx, 3);
        visual.simulate_keystrokes("enter");
        draw_frames(window, cx, 3);

        // 3. Choose `Tiếng Việt` from the keyboard -> `settings-editor-change{section="language", field="locale"}`
        //    wrapping `settings-write`.
        focus_language_dropdown(&mut visual, window, cx);
        press_key(&mut visual, "enter");
        draw_frames(window, cx, 3);
        let vi_index = find_menu_row_index(&mut visual, "MENU_ITEM-Tiếng Việt", 4);
        visual.simulate_keystrokes("home");
        for _ in 0..vi_index {
            visual.simulate_keystrokes("down");
        }
        visual.simulate_keystrokes("enter");
        draw_frames(window, cx, 3);
        cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), "vi"));

        // 4. Choose Follow system from the keyboard -> `settings-editor-change{section="language", field="locale"}`
        //    wrapping `settings-reset`.
        focus_language_dropdown(&mut visual, window, cx);
        press_key(&mut visual, "enter");
        draw_frames(window, cx, 3);
        visual.simulate_keystrokes("home enter");
        draw_frames(window, cx, 3);
        cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), "en"));

        // 5. Write a second planted configured tag to disk while the editor stays open so
        //    watcher reload + `locale-apply` + re-render run under capture.
        app.write_settings(cx, json!({"language": {"locale": PLANTED_UPDATED_TAG}}));
        draw_frames(window, cx, 2);

        trace.assert_no_errors();

        let groups = trace.groups();
        let by_id: BTreeMap<u64, TraceGroup> = groups
            .iter()
            .cloned()
            .map(|group| (group.id, group))
            .collect();

        let language_changes: Vec<&TraceGroup> = groups
            .iter()
            .filter(|group| {
                group.name == "settings-editor-change"
                    && group.level == tracing::Level::INFO
                    && group.fields.get("section").map(|s| clean_field(s)) == Some("language")
                    && group.fields.get("field").map(|s| clean_field(s)) == Some("locale")
            })
            .collect();
        assert!(
            language_changes.len() >= 2,
            "expected settings-editor-change{{section=\"language\", field=\"locale\"}} for choosing a language and for Follow system, got {language_changes:#?}"
        );

        let language_write = groups
            .iter()
            .find(|group| {
                group.name == "settings-write"
                    && group.fields.get("section").map(|s| clean_field(s)) == Some("language")
                    && group.fields.get("field").map(|s| clean_field(s)) == Some("locale")
            })
            .unwrap_or_else(|| {
                panic!("expected settings-write{{section=\"language\", field=\"locale\"}} in {groups:#?}")
            });
        assert!(
            language_changes.iter().any(|change| has_ancestor(
                &by_id,
                language_write.id,
                change.id
            )),
            "settings-editor-change must wrap settings-write: changes={language_changes:#?}, write={language_write:#?}"
        );

        let language_reset = groups
            .iter()
            .find(|group| {
                group.name == "settings-reset"
                    && group.fields.get("section").map(|s| clean_field(s)) == Some("language")
                    && group.fields.get("field").map(|s| clean_field(s)) == Some("locale")
            })
            .unwrap_or_else(|| {
                panic!("expected settings-reset{{section=\"language\", field=\"locale\"}} in {groups:#?}")
            });
        assert!(
            language_changes.iter().any(|change| has_ancestor(
                &by_id,
                language_reset.id,
                change.id
            )),
            "settings-editor-change must wrap settings-reset: changes={language_changes:#?}, reset={language_reset:#?}"
        );

        let apply_statuses: Vec<&str> = groups
            .iter()
            .filter(|group| group.name == "locale-apply" && group.level == tracing::Level::INFO)
            .filter_map(|group| group.fields.get("status").map(|s| clean_field(s)))
            .collect();
        for expected_status in ["fallback", "matched", "default"] {
            assert!(
                apply_statuses.contains(&expected_status),
                "expected locale-apply with status={expected_status:?}, got {apply_statuses:?}"
            );
        }

        assert_no_planted_tags(
            trace,
            &[
                PLANTED_INITIAL_TAG,
                PLANTED_INITIAL_TOKEN,
                PLANTED_UPDATED_TAG,
                PLANTED_UPDATED_TOKEN,
            ],
        );
    });
}

#[gpui::test]
fn reserved_endonym_key_excluded_from_lookups_missing_logs_and_registration_count(
    cx: &mut TestAppContext,
) {
    capture_logs(|trace| {
        let _app = TestApp::builder()
            .settings(json!({"language": {"locale": "en"}}))
            .boot(cx);

        cx.update(|cx| {
            yard_i18n::register(
                cx,
                "probe",
                "en",
                r#"{
                    "@language": "English (Probe)",
                    "hello": "Hello {who}",
                    "sub.@language": "Nested dotted value",
                    "@language.extra": "Prefixed dotted value"
                }"#,
            )
            .unwrap();
        });

        cx.read(|cx| {
            // Real keys (ordinary and similar dotted keys) resolve normally.
            assert_eq!(yard_i18n::t(cx, "probe.hello").as_str(), "Hello {who}");
            assert_eq!(
                yard_i18n::try_t(cx, "probe.hello").as_deref(),
                Some("Hello {who}")
            );
            assert_eq!(
                yard_i18n::t_with(cx, "probe.hello", &[("who", "YARD")]).as_str(),
                "Hello YARD"
            );
            assert_eq!(
                yard_i18n::t(cx, "probe.sub.@language").as_str(),
                "Nested dotted value"
            );
            assert_eq!(
                yard_i18n::try_t(cx, "probe.sub.@language").as_deref(),
                Some("Nested dotted value")
            );
            assert_eq!(
                yard_i18n::t(cx, "probe.@language.extra").as_str(),
                "Prefixed dotted value"
            );
            assert_eq!(
                yard_i18n::try_t(cx, "probe.@language.extra").as_deref(),
                Some("Prefixed dotted value")
            );

            // Reserved `@language` lookups return nothing / raw key across every entry point.
            assert_eq!(yard_i18n::try_t(cx, "probe.@language"), None);
            assert_eq!(yard_i18n::try_t(cx, "@language"), None);
            assert_eq!(
                yard_i18n::t(cx, "probe.@language").as_str(),
                "probe.@language"
            );
            assert_eq!(yard_i18n::t(cx, "@language").as_str(), "@language");
            assert_eq!(
                yard_i18n::t_with(cx, "probe.@language", &[("who", "YARD")]).as_str(),
                "probe.@language"
            );
            assert_eq!(
                yard_i18n::t_count(cx, "probe.@language", 2).as_str(),
                "probe.@language"
            );
        });

        trace.assert_no_errors();

        // Registration count must exclude `@language` (3 message keys, not 4).
        let register_groups: Vec<TraceGroup> = trace
            .groups()
            .into_iter()
            .filter(|group| {
                group.name == "catalog-register"
                    && group.level == tracing::Level::INFO
                    && group.fields.get("namespace").map(|s| clean_field(s)) == Some("probe")
                    && group.fields.get("locale").map(|s| clean_field(s)) == Some("en")
            })
            .collect();
        assert_eq!(
            register_groups.len(),
            1,
            "expected one catalog-register group for probe/en, got {register_groups:#?}"
        );
        assert_eq!(
            register_groups[0]
                .fields
                .get("keys")
                .map(|s| clean_field(s)),
            Some("3"),
            "catalog-register.keys must exclude @language: {register_groups:#?}"
        );

        // Reserved `@language` lookups must log no missing-translation warning anywhere.
        let missing_warnings: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|line| {
                line.level == tracing::Level::WARN
                    && (line.message.contains("missing translation")
                        || line
                            .fields
                            .values()
                            .any(|value| value.contains("@language")))
            })
            .collect();
        assert!(
            missing_warnings.is_empty(),
            "reserved @language lookups must not emit tracing warnings: {missing_warnings:#?}"
        );
        let missing_records: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| {
                record.level <= log::Level::Warn
                    && (record.message.contains("missing translation")
                        || record.message.contains("@language"))
            })
            .collect();
        assert!(
            missing_records.is_empty(),
            "reserved @language lookups must not emit diagnostic warnings: {missing_records:#?}"
        );
    });
}

fn matching_language_groups(trace: &Trace, name: &str) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|group| {
            group.name == name
                && group.level == tracing::Level::INFO
                && group.fields.get("section").map(|s| clean_field(s)) == Some("language")
                && group.fields.get("field").map(|s| clean_field(s)) == Some("locale")
        })
        .collect()
}

#[gpui::test]
fn language_dropdown_logs_exact_change_write_and_reset_groups_without_reconfirm_writes(
    cx: &mut TestAppContext,
) {
    capture_logs(|trace| {
        let app = TestApp::builder()
            .settings(json!({"language": {"locale": "fr-CA"}}))
            .extension("settings_editor", settings_editor::init)
            .boot(cx);
        let window = app.window();
        cx.simulate_window_resize(window.into(), size(px(1000.), px(800.)));
        draw_frames(window, cx, 1);

        let mut visual = app.visual(cx);
        visual.dispatch_action(settings_editor::Open);
        draw_frames(window, cx, 2);
        click(&mut visual, "settings-nav:general");
        draw_frames(window, cx, 1);

        // 1. Re-confirming the synthetic custom tag produces zero change/write/reset groups.
        focus_language_dropdown(&mut visual, window, cx);
        press_key(&mut visual, "enter");
        draw_frames(window, cx, 3);
        visual.simulate_keystrokes("enter");
        draw_frames(window, cx, 3);

        assert!(
            matching_language_groups(trace, "settings-editor-change").is_empty(),
            "re-confirming custom tag must not open settings-editor-change"
        );
        assert!(
            matching_language_groups(trace, "settings-write").is_empty(),
            "re-confirming custom tag must not open settings-write"
        );
        assert!(
            matching_language_groups(trace, "settings-reset").is_empty(),
            "re-confirming custom tag must not open settings-reset"
        );

        // 2. Choosing Tiếng Việt produces exactly 1 change + 1 write and 0 resets.
        focus_language_dropdown(&mut visual, window, cx);
        press_key(&mut visual, "enter");
        draw_frames(window, cx, 3);
        let vi_index = find_menu_row_index(&mut visual, "MENU_ITEM-Tiếng Việt", 4);
        visual.simulate_keystrokes("home");
        for _ in 0..vi_index {
            visual.simulate_keystrokes("down");
        }
        visual.simulate_keystrokes("enter");
        draw_frames(window, cx, 3);
        cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), "vi"));

        assert_eq!(
            matching_language_groups(trace, "settings-editor-change").len(),
            1,
            "choosing vi must open exactly one settings-editor-change group"
        );
        assert_eq!(
            matching_language_groups(trace, "settings-write").len(),
            1,
            "choosing vi must open exactly one settings-write group"
        );
        assert_eq!(
            matching_language_groups(trace, "settings-reset").len(),
            0,
            "choosing vi must not open settings-reset"
        );

        // 3. Re-confirming the already-selected registered language (`vi`) must not write again.
        focus_language_dropdown(&mut visual, window, cx);
        press_key(&mut visual, "enter");
        draw_frames(window, cx, 3);
        visual.simulate_keystrokes("enter");
        draw_frames(window, cx, 3);

        assert_eq!(
            matching_language_groups(trace, "settings-editor-change").len(),
            1,
            "re-confirming already-selected vi must not open another settings-editor-change"
        );
        assert_eq!(
            matching_language_groups(trace, "settings-write").len(),
            1,
            "re-confirming already-selected vi must not open another settings-write"
        );

        // 4. Choosing Follow system produces exactly 1 more change + 1 reset (2 changes total).
        focus_language_dropdown(&mut visual, window, cx);
        press_key(&mut visual, "enter");
        draw_frames(window, cx, 3);
        visual.simulate_keystrokes("home enter");
        draw_frames(window, cx, 3);

        trace.assert_no_errors();

        let by_id: BTreeMap<u64, TraceGroup> = trace
            .groups()
            .into_iter()
            .map(|group| (group.id, group))
            .collect();
        let changes = matching_language_groups(trace, "settings-editor-change");
        let writes = matching_language_groups(trace, "settings-write");
        let resets = matching_language_groups(trace, "settings-reset");

        assert_eq!(
            changes.len(),
            2,
            "expected exact count of 2 settings-editor-change groups (write + reset), got {changes:#?}"
        );
        assert_eq!(
            writes.len(),
            1,
            "expected exact count of 1 settings-write group, got {writes:#?}"
        );
        assert_eq!(
            resets.len(),
            1,
            "expected exact count of 1 settings-reset group, got {resets:#?}"
        );
        assert!(
            has_ancestor(&by_id, writes[0].id, changes[0].id),
            "first settings-editor-change must wrap settings-write"
        );
        assert!(
            has_ancestor(&by_id, resets[0].id, changes[1].id),
            "second settings-editor-change must wrap settings-reset"
        );
    });
}

#[gpui::test]
fn explicit_null_follow_system_logs_exact_change_and_reset_groups(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        let app = TestApp::builder()
            .settings(json!({"language": {"locale": null}}))
            .extension("settings_editor", settings_editor::init)
            .boot(cx);
        let window = app.window();
        cx.simulate_window_resize(window.into(), size(px(1000.), px(800.)));
        draw_frames(window, cx, 1);

        let mut visual = app.visual(cx);
        visual.dispatch_action(settings_editor::Open);
        draw_frames(window, cx, 2);
        click(&mut visual, "settings-nav:general");
        draw_frames(window, cx, 1);

        focus_language_dropdown(&mut visual, window, cx);
        press_key(&mut visual, "enter");
        draw_frames(window, cx, 3);
        visual.simulate_keystrokes("enter");
        draw_frames(window, cx, 3);

        trace.assert_no_errors();

        let by_id: BTreeMap<u64, TraceGroup> = trace
            .groups()
            .into_iter()
            .map(|group| (group.id, group))
            .collect();
        let changes = matching_language_groups(trace, "settings-editor-change");
        let writes = matching_language_groups(trace, "settings-write");
        let resets = matching_language_groups(trace, "settings-reset");

        assert_eq!(
            changes.len(),
            1,
            "explicit null Follow system opens 1 change"
        );
        assert_eq!(
            writes.len(),
            0,
            "explicit null Follow system opens 0 writes"
        );
        assert_eq!(resets.len(), 1, "explicit null Follow system opens 1 reset");
        assert!(
            has_ancestor(&by_id, resets[0].id, changes[0].id),
            "settings-editor-change must wrap settings-reset for explicit null"
        );
    });
}
