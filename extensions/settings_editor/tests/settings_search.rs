#[path = "support/recording_text.rs"]
mod recording_text;
#[path = "support/contracts.rs"]
mod support;
use gpui::TestAppContext;
use recording_text::RecordingTextSystem;
use std::sync::Arc;
use support::Fixture;

fn recorded_app() -> (TestAppContext, RecordingTextSystem) {
    let recorder = RecordingTextSystem::default();
    let cx = TestAppContext::build_with_text_system(
        gpui::TestDispatcher::new(0),
        None,
        Arc::new(recorder.clone()),
    );
    (cx, recorder)
}

fn rendered_lines(f: &mut Fixture, recorder: &RecordingTextSystem) -> Vec<String> {
    // Flush shaping caches so each snapshot describes this frame, including absences.
    recorder.clear(&f.visual);
    f.draw();
    recorder.snapshot()
}

fn assert_search_semantics(f: &mut Fixture, label: &str, query: &str) {
    let tree = f.tree();
    let id = support::control_id(&tree, label, gpui::Role::TextInput);
    let node = &tree
        .nodes
        .iter()
        .find(|(candidate, _)| *candidate == id)
        .unwrap()
        .1;
    assert_eq!(node.label(), Some(label));
    assert_eq!(node.value(), Some(query));
    assert_eq!(
        node.placeholder(),
        Some(label),
        "localized search placeholder"
    );
}

fn assert_empty_search_placeholder(locale: &str, expected: &str) {
    let (mut cx, recorder) = recorded_app();
    let mut f = Fixture::new(
        &mut cx,
        &format!(r#"{{"language":{{"locale":"{locale}"}}}}"#),
    );
    f.open();
    assert_search_semantics(&mut f, expected, "");
    assert!(
        rendered_lines(&mut f, &recorder)
            .iter()
            .any(|line| line == expected),
        "empty {locale} search must visibly render {expected:?}"
    );
}

#[test]
fn empty_search_shows_english_placeholder_and_keeps_accessible_label() {
    assert_empty_search_placeholder("en", "Search settings");
}

#[test]
fn empty_search_shows_vietnamese_placeholder_and_keeps_accessible_label() {
    assert_empty_search_placeholder("vi", "Tìm cài đặt");
}

#[test]
fn search_placeholder_updates_when_language_changes_while_page_is_open() {
    let (mut cx, recorder) = recorded_app();
    let mut f = Fixture::new(&mut cx, r#"{"language":{"locale":"en"}}"#);
    f.open();
    let pages = f.visual.read(yard_shell::open_pages);
    let search_id = support::control_id(&f.tree(), "Search settings", gpui::Role::TextInput);
    for (locale, expected, previous) in [
        ("vi", "Tìm cài đặt", "Search settings"),
        ("en", "Search settings", "Tìm cài đặt"),
    ] {
        let outcome = f.visual.update(|_, cx| {
            yard_settings::write_value(cx, "language", "locale", serde_json::json!(locale))
        });
        assert_eq!(outcome, yard_settings::WriteOutcome::Written);
        f.draw();
        assert_eq!(f.visual.read(yard_shell::open_pages), pages);
        assert_eq!(
            support::control_id(&f.tree(), expected, gpui::Role::TextInput),
            search_id,
            "language changes must update the existing search control"
        );
        assert_search_semantics(&mut f, expected, "");
        let lines = rendered_lines(&mut f, &recorder);
        assert!(
            lines.iter().any(|line| line == expected),
            "{locale}: {lines:?}"
        );
        assert!(
            !lines.iter().any(|line| line == previous),
            "stale placeholder: {lines:?}"
        );
    }
}

#[test]
fn typing_hides_search_placeholder_and_clearing_restores_it() {
    for (locale, expected) in [("en", "Search settings"), ("vi", "Tìm cài đặt")] {
        let (mut cx, recorder) = recorded_app();
        let mut f = Fixture::new(
            &mut cx,
            &format!(r#"{{"language":{{"locale":"{locale}"}}}}"#),
        );
        f.open();
        f.search("folders");
        let lines = rendered_lines(&mut f, &recorder);
        assert!(
            lines.iter().any(|line| line == "folders"),
            "typed query must render"
        );
        assert!(
            !lines.iter().any(|line| line == expected),
            "placeholder must hide while typing"
        );
        let tree = f.tree();
        assert_eq!(support::named(&tree, expected).value(), Some("folders"));
        f.search("");
        let lines = rendered_lines(&mut f, &recorder);
        assert!(
            lines.iter().any(|line| line == expected),
            "clearing {locale} search must restore {expected:?}: {lines:?}"
        );
        assert_search_semantics(&mut f, expected, "");
    }
}

#[gpui::test]
fn filters_title_help_and_key_in_english_and_vietnamese_without_writing(cx: &mut TestAppContext) {
    for (locale, title, help) in [
        ("en", "Résumé folders", "Choose café locations"),
        ("vi", "Thư mục", "Chọn địa điểm lưu trữ"),
    ] {
        let mut app = cx.new_app();
        let mut f = Fixture::with(
            &mut app,
            &format!(r#"{{"language":{{"locale":"{locale}"}}}}"#),
            |cx| {
                let catalog = serde_json::json!({"settings.folders.title": title,"settings.folders.help": help}).to_string();
                yard_i18n::register(cx, "sample", locale, &catalog).unwrap();
            },
        );
        let before = f.bytes();
        f.open();
        for query in if locale == "en" {
            ["RESUME", "CAFE", "FOLDERS"]
        } else {
            ["THU MUC", "DIA DIEM", "FOLDERS"]
        } {
            f.search(query);
            assert!(
                f.visual.debug_bounds("field:sample.folders").is_some(),
                "{locale}: {query}"
            );
            assert!(f.visual.debug_bounds("field:sample.greeting").is_none());
        }
        f.search("no-such-setting-7e2");
        assert!(f.visual.debug_bounds("section:sample").is_none());
        assert!(f.visual.debug_bounds("field:sample.folders").is_none());
        if locale == "en" {
            support::named(&f.tree(), "No settings match");
        } else {
            assert!(f.visual.debug_bounds("settings-no-matches").is_some());
        }
        assert_eq!(f.bytes(), before);
    }
}
