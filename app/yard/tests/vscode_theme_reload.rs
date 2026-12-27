use gpui::{App, TestAppContext, rgb};
use serde_json::{Value, json};
use std::{fs, path::Path, time::Duration};
use yard_test::TestApp;
use yard_ui::{active_theme, color, theme_list};

fn tick(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
}

fn write(path: &Path, document: Value) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, document.to_string()).unwrap();
}

fn expect(cx: &App, name: &str, background: u32) {
    assert_eq!(active_theme(cx), name);
    assert_eq!(color("background", cx), Some(rgb(background).into()));
}

#[gpui::test]
fn polls_includes_edits_and_broken_files_and_restores_an_active_light_theme(
    cx: &mut TestAppContext,
) {
    let app = TestApp::builder()
        .settings(json!({"theme":{"mode":"light"}}))
        .boot(cx);
    let dir = app.paths().themes_dir();
    let parent = dir.join("base/colors.json");
    let child = dir.join("child.json");
    let initial_light = cx.read(|cx| {
        assert_eq!(active_theme(cx), "One Light");
        color("background", cx)
    });
    write(
        &parent,
        json!({"type":"light","colors":{"editor.background":"#243648"}}),
    );
    let child_document = json!({"name":"Live Light","include":"./base/colors.json"});
    write(&child, child_document.clone());
    tick(cx);
    cx.update(|cx| yard_ui::choose_theme(cx, "Live Light"));
    cx.run_until_parked();
    cx.read(|cx| expect(cx, "Live Light", 0x243648));

    write(
        &parent,
        json!({"type":"light","colors":{"editor.background":"#486a9c"}}),
    );
    tick(cx);
    cx.read(|cx| expect(cx, "Live Light", 0x486a9c));

    fs::write(&child, "{ broken").unwrap();
    let new_broken = dir.join("broken.json");
    fs::write(&new_broken, "{ broken").unwrap();
    tick(cx);
    cx.read(|cx| {
        expect(cx, "Live Light", 0x486a9c);
        assert!(!theme_list(cx).iter().any(|entry| entry.name == "broken"));
    });
    fs::remove_file(&child).unwrap();
    tick(cx);
    cx.read(|cx| {
        assert_eq!(active_theme(cx), "One Light");
        assert_eq!(color("background", cx), initial_light);
        assert!(
            !theme_list(cx)
                .iter()
                .any(|entry| entry.name == "Live Light")
        );
    });
    let settings = app.paths().settings_file();
    let stored: Value = serde_json::from_slice(&fs::read(&settings).unwrap()).unwrap();
    assert_eq!(stored["theme"]["light"], "Live Light");

    write(&child, child_document);
    tick(cx);
    cx.read(|cx| expect(cx, "Live Light", 0x486a9c));
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(settings).unwrap()).unwrap(),
        stored
    );
}

#[gpui::test]
fn user_file_edit_and_removal_reveal_the_earlier_same_name_theme(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .settings(json!({"theme":{"mode":"dark"}}))
        .boot(cx);
    let dir = app.paths().themes_dir();
    let earlier = dir.join("a.json");
    let later = dir.join("z.json");
    let theme = |background| json!({"name":"Shadowed","colors":{"editor.background":background}});
    write(&later, theme("#223344"));
    write(&earlier, theme("#112233"));
    cx.executor().advance_clock(Duration::from_millis(999));
    cx.run_until_parked();
    cx.read(|cx| assert!(!theme_list(cx).iter().any(|entry| entry.name == "Shadowed")));
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    cx.update(|cx| yard_ui::choose_theme(cx, "Shadowed"));
    cx.run_until_parked();
    cx.read(|cx| expect(cx, "Shadowed", 0x223344));
    write(&later, theme("#334455"));
    tick(cx);
    cx.read(|cx| expect(cx, "Shadowed", 0x334455));
    fs::remove_file(later).unwrap();
    tick(cx);
    cx.read(|cx| expect(cx, "Shadowed", 0x112233));
    fs::remove_file(earlier).unwrap();
    tick(cx);
    cx.read(|cx| assert_eq!(active_theme(cx), "One Dark"));
}
#[gpui::test]
fn schema_is_only_rewritten_when_theme_name_suggestions_change(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .settings(json!({"theme":{"mode":"dark"}}))
        .boot(cx);
    let path = app.paths().themes_dir().join("suggested.json");
    let schema = app
        .paths()
        .settings_file()
        .with_file_name("settings.schema.json");
    let theme = |name, background| json!({"name":name,"colors":{"editor.background":background}});
    write(&path, theme("Suggested Before", "#234567"));
    tick(cx);
    let original = fs::read(&schema).unwrap();
    let dark_suggestions = |bytes: &[u8]| {
        serde_json::from_slice::<Value>(bytes).unwrap()["properties"]["theme"]["properties"]["dark"]
            .to_string()
    };
    assert!(dark_suggestions(&original).contains("Suggested Before"));
    let schema_file = fs::OpenOptions::new().write(true).open(&schema).unwrap();
    schema_file
        .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000))
        .unwrap();
    drop(schema_file);
    let mtime = || fs::metadata(&schema).unwrap().modified().unwrap();
    let original_mtime = mtime();

    cx.update(|cx| yard_ui::choose_theme(cx, "Suggested Before"));
    cx.run_until_parked();
    write(&path, theme("Suggested Before", "#345678"));
    tick(cx);
    cx.read(|cx| expect(cx, "Suggested Before", 0x345678));
    assert_eq!(fs::read(&schema).unwrap(), original);
    assert_eq!(mtime(), original_mtime, "color edit rewrote the schema");

    write(&path, theme("Suggested After", "#345678"));
    tick(cx);
    let changed = fs::read(&schema).unwrap();
    let suggestions = dark_suggestions(&changed);
    assert!(suggestions.contains("Suggested After"), "{suggestions}");
    assert!(!suggestions.contains("Suggested Before"), "{suggestions}");
    assert_ne!(changed, original);
    assert_ne!(mtime(), original_mtime);
}
