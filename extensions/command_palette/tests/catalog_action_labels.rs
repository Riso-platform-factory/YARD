yard_test::install_before_main!();

gpui::actions!(catalog_test, [OpenHTTPTab, MissingCommand]);

#[gpui::test]
fn catalog_action_labels_follow_current_language_and_missing_keys_fall_back(
    cx: &mut gpui::TestAppContext,
) {
    yard_test::capture_trace(|_| {
        let app = yard_test::TestApp::builder()
            .extension("command_palette", command_palette::init)
            .extension("catalog_test", |cx, ext| {
                ext.register_strings(cx, "en", r#"{"action.open_http_tab":"Open HTTP tab"}"#)
                    .unwrap();
                ext.register_strings(cx, "vi", r#"{"action.open_http_tab":"Mở thẻ HTTP"}"#)
                    .unwrap();
                ext.on_action::<OpenHTTPTab>(cx, |_, _, _| {});
                ext.on_action::<MissingCommand>(cx, |_, _, _| {});
            })
            .boot(cx);
        let mut visual = app.visual(cx);
        visual.update(yard_ui::debug_enable_production_a11y);
        visual.dispatch_action(command_palette::Toggle);
        for (locale, translated) in [("en", "Open HTTP tab"), ("vi", "Mở thẻ HTTP")] {
            visual.update(|_, cx| yard_i18n::set_system_locale_for_tests(cx, Some(locale)));
            for expected in [translated, "catalog test: missing command"] {
                #[cfg(target_os = "macos")]
                visual.simulate_keystrokes("cmd-a");
                #[cfg(not(target_os = "macos"))]
                visual.simulate_keystrokes("ctrl-a");
                visual.simulate_input(expected);
                app.draw(cx);
                let tree = visual.update(|window, cx| {
                    command_palette::palette_input_a11y_nodes(window, cx).unwrap()
                });
                assert!(
                    tree.nodes
                        .iter()
                        .any(|(_, node)| node.role() == gpui::Role::ListBoxOption
                            && node.label() == Some(expected)),
                    "missing palette label {expected} in {locale}"
                );
            }
        }
    });
}

#[gpui::test]
fn copy_system_info_label_follows_current_language(cx: &mut gpui::TestAppContext) {
    yard_test::capture_trace(|_| {
        let app = yard_test::TestApp::builder()
            .extension("command_palette", command_palette::init)
            .boot(cx);
        let mut visual = app.visual(cx);
        let available = visual.update(|window, cx| window.available_actions(cx));
        assert!(
            available
                .iter()
                .any(|action| action.name() == "yard::CopySystemInfo"),
            "yard::CopySystemInfo must be registered as an available action"
        );
        visual.update(yard_ui::debug_enable_production_a11y);
        visual.dispatch_action(command_palette::Toggle);

        visual.update(|_, cx| yard_i18n::set_system_locale_for_tests(cx, Some("vi")));
        let vi_label = cx.read(|cx| yard_i18n::t(cx, "yard_shell.system_info.copy"));
        assert_ne!(
            vi_label.as_ref(),
            "Copy System Information",
            "yard_shell.system_info.copy must translate into Vietnamese"
        );
        assert!(
            !vi_label.starts_with("yard_shell."),
            "yard_shell.system_info.copy must not fall back to the raw key: {vi_label:?}"
        );

        for (locale, expected) in [("en", "Copy System Information"), ("vi", vi_label.as_ref())] {
            visual.update(|_, cx| yard_i18n::set_system_locale_for_tests(cx, Some(locale)));
            #[cfg(target_os = "macos")]
            visual.simulate_keystrokes("cmd-a");
            #[cfg(not(target_os = "macos"))]
            visual.simulate_keystrokes("ctrl-a");
            visual.simulate_input(expected);
            app.draw(cx);
            let tree = visual.update(|window, cx| {
                command_palette::palette_input_a11y_nodes(window, cx).unwrap()
            });
            assert!(
                tree.nodes
                    .iter()
                    .any(|(_, node)| node.role() == gpui::Role::ListBoxOption
                        && node.label() == Some(expected)),
                "missing palette label {expected:?} for yard::CopySystemInfo in {locale}"
            );
        }
    });
}
