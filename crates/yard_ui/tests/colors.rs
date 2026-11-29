use gpui::TestAppContext;

#[gpui::test]
fn builtin_keys_read_the_active_theme_and_unknown_ids_are_absent(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    cx.read(|cx| {
        let palette = yard_ui::palette(cx);
        for (key, expected) in [
            ("background", palette.background),
            ("text", palette.text),
            ("border", palette.border),
            ("border_focused", palette.border_focused),
            ("drop_target_background", palette.drop_target),
        ] {
            assert_eq!(yard_ui::color(key, cx), Some(expected), "{key}");
        }
        assert!(yard_ui::color("title_bar_background", cx).is_some());
        assert_eq!(yard_ui::color("no_extension.missing", cx), None);
    });
}
