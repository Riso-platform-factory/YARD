use super::humanize_action_name;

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
