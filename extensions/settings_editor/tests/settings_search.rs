#[path = "support/contracts.rs"]
mod support;
use gpui::TestAppContext;
use support::Fixture;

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
