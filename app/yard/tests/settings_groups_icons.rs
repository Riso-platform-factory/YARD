use gpui::{TestAppContext, px, size};
use yard_test::TestApp;
use yard_ui::{IconId, IconName};
#[path = "../../../extensions/settings_editor/tests/support/recording_text.rs"]
mod recording_text;

// The production Icon draw recorder is enabled by yard's existing test-support feature.
#[gpui::test]
fn grouped_navigation_draws_real_icons_and_dims_unmatched_pages(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .extension("settings_editor", settings_editor::init)
        .boot(cx);
    let mut visual = app.visual(cx);
    cx.simulate_window_resize(app.window().into(), size(px(1100.), px(1000.)));
    visual.dispatch_action(settings_editor::Open);
    let draw = |visual: &mut gpui::VisualTestContext| {
        visual.update(|w, cx| {
            yard_ui::clear_icon_draws_for_test(cx);
            w.refresh();
            w.simulate_next_frame(cx);
            w.draw(cx).clear(cx);
        });
    };
    draw(&mut visual);
    assert!(
        visual.debug_bounds("settings-sidebar").is_some(),
        "S44 missing settings-sidebar"
    );
    let before = visual.read(yard_ui::icon_draws_for_test);
    assert!(
        before.len() >= 5,
        "each of the five platform pages draws an Icon: {before:?}"
    );
    let search = visual.debug_bounds("settings-search").unwrap();
    visual.simulate_click(search.center(), Default::default());
    visual.simulate_input("network.proxy");
    draw(&mut visual);
    for selector in [
        "settings-nav:general",
        "settings-nav:appearance",
        "settings-nav:accessibility",
        "settings-nav:network",
        "settings-nav:extensions",
    ] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "unmatched navigation remains visible"
        );
    }
    let after = visual.read(yard_ui::icon_draws_for_test);
    let muted = visual.read(|cx| yard_ui::color("icon_muted", cx).unwrap());
    let disabled = visual.read(|cx| yard_ui::color("icon_disabled", cx).unwrap());
    assert!(
        after
            .iter()
            .any(|icon| (icon.color == muted || icon.color == disabled)
                && before
                    .iter()
                    .any(|old| old.id == icon.id && old.color != icon.color)),
        "search visibly dims unmatched page icons"
    );
    // Clear, then compact: all page icons remain and text is represented by tooltips.
    visual.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    });
    visual.simulate_keystrokes("backspace");
    cx.simulate_window_resize(app.window().into(), size(px(560.), px(1000.)));
    draw(&mut visual);
    let compact = visual.read(yard_ui::icon_draws_for_test);
    assert!(compact.len() >= 5);
    assert!(compact.iter().all(|icon| !icon.bytes.is_empty()));
    // A positive control for the recorder's public generic settings identity.
    assert_ne!(
        IconId::from(IconName::Settings),
        IconId::from(IconName::ChevronRight)
    );
}

#[test]
fn compact_pages_hide_titles_and_show_translated_tooltips() {
    for (locale, title) in [("en", "Network"), ("vi", "Mạng")] {
        let recorder = recording_text::RecordingTextSystem::default();
        let mut cx = TestAppContext::build_with_text_system(
            gpui::TestDispatcher::new(0),
            None,
            std::sync::Arc::new(recorder.clone()),
        );
        let app = TestApp::builder()
            .extension("settings_editor", settings_editor::init)
            .settings(serde_json::json!({"language":{"locale":locale}}))
            .boot(&mut cx);
        cx.simulate_window_resize(app.window().into(), size(px(560.), px(900.)));
        let mut visual = app.visual(&cx);
        visual.dispatch_action(settings_editor::Open);
        visual.update(|w, cx| {
            w.refresh();
            w.draw(cx).clear(cx);
        });
        recorder.clear(&visual);
        visual.update(|w, cx| {
            w.refresh();
            w.draw(cx).clear(cx);
        });
        assert!(
            !recorder.snapshot().iter().any(|line| line == title),
            "compact navigation is icon only"
        );
        let nav = visual
            .debug_bounds("settings-nav:network")
            .expect("S44 missing settings-nav:network");
        visual.simulate_mouse_move(nav.center(), None::<gpui::MouseButton>, Default::default());
        visual
            .executor()
            .advance_clock(std::time::Duration::from_millis(600));
        visual.run_until_parked();
        visual.update(|w, cx| {
            w.refresh();
            w.draw(cx).clear(cx);
        });
        assert!(
            recorder.snapshot().iter().any(|line| line == title),
            "{locale} tooltip shows page title"
        );
    }
}
