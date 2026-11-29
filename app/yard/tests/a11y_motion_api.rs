use gpui::{App, TestAppContext};
use yard_test::TestApp;
use yard_ui::{A11yPreferences, reduced_motion, set_system_a11y_preferences_for_test};

#[gpui::test]
fn extensions_read_the_effective_motion_preference(cx: &mut TestAppContext) {
    let detect = |cx: &mut App, value| {
        set_system_a11y_preferences_for_test(
            cx,
            A11yPreferences {
                reduce_motion: value,
                ..A11yPreferences::default()
            },
        );
    };
    cx.update(|cx| detect(cx, Some(true)));
    let _app = TestApp::builder().boot(cx);
    assert!(cx.read(reduced_motion));
    for (detected, expected) in [(Some(true), true), (Some(false), false), (None, false)] {
        cx.update(|cx| detect(cx, detected));
        cx.read(|cx| {
            assert_eq!(reduced_motion(cx), expected);
            assert_eq!(reduced_motion(cx), cx.reduce_motion());
        });
    }
}
