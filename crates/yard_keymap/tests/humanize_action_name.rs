use gpui::TestAppContext;
use yard_keymap::{humanize_action_name, shortcuts};

#[test]
fn humanize_formats_namespaces_underscores_words_and_acronyms() {
    assert_eq!(
        humanize_action_name("editor::GoToDefinition"),
        "editor: go to definition"
    );
    assert_eq!(
        humanize_action_name("editor::Backspace"),
        "editor: backspace"
    );
    assert_eq!(
        humanize_action_name("go_to_line::Toggle"),
        "go to line: toggle"
    );
    assert_eq!(
        humanize_action_name("yard::ToggleZoom"),
        "yard: toggle zoom"
    );
    assert_eq!(
        humanize_action_name("editor::FormatHTML"),
        "editor: format HTML"
    );
    assert_eq!(
        humanize_action_name("editor::HTMLFormat"),
        "editor: HTML format"
    );
    assert_eq!(
        humanize_action_name("zed::OpenURLInBrowser"),
        "zed: open URL in browser"
    );
}

#[gpui::test]
fn shortcuts_uses_humanize_action_name_for_title(cx: &mut TestAppContext) {
    cx.read(|cx| {
        let rows = shortcuts(cx);
        for row in rows {
            assert_eq!(
                row.title,
                humanize_action_name(&row.action),
                "Shortcut title for {} must use humanize_action_name",
                row.action
            );
        }
    });
}
