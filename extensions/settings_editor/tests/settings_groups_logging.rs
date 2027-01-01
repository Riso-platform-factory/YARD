#[path = "support/groups.rs"]
mod support;
use gpui::TestAppContext;
use support::*;

yard_log_capture::install_before_main!();

#[gpui::test]
fn page_selection_and_advanced_log_levels_fields_and_no_private_text(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        let mut f = fixture(cx, r#"{"sample":{"greeting":"VALUE_SECRET_814"}}"#);
        f.open();
        click(&mut f, "settings-nav:appearance");
        click(&mut f, "settings-advanced:appearance.advanced");
        click(&mut f, "settings-advanced:appearance.advanced");
        f.search("SEARCH_SECRET_273");
        f.search("");
        click(&mut f, "settings-nav:app:sample");
        f.edit("field:sample.greeting", "UPDATED_SECRET_903");

        let groups = trace.groups();
        let selected: Vec<_> = groups
            .iter()
            .filter(|s| s.name == "settings-page-select")
            .collect();
        assert!(
            !selected.is_empty(),
            "missing settings-page-select INFO group"
        );
        for page in ["appearance", "sample"] {
            assert!(
                selected.iter().any(|s| s.level == tracing::Level::INFO
                    && s.entered
                    && s.fields
                        .get("page")
                        .is_some_and(|p| p.trim_matches('"') == page)),
                "entered INFO page select for {page}: {selected:?}"
            );
        }
        let lines = trace.lines();
        for expanded in ["true", "false"] {
            assert!(
                lines.iter().any(|e| e.level == tracing::Level::DEBUG
                    && e.fields
                        .get("page")
                        .is_some_and(|p| p.trim_matches('"') == "appearance")
                    && e.fields
                        .get("expanded")
                        .is_some_and(|v| v.trim_matches('"') == expanded)),
                "Advanced DEBUG page and expanded={expanded}"
            );
        }
        trace.assert_absent(
            &[
                "VALUE_SECRET_814",
                "UPDATED_SECRET_903",
                "SEARCH_SECRET_273",
            ],
            "private text logged",
        );
    });
}
