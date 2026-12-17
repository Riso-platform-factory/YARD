#[path = "support/contracts.rs"]
mod support;
use gpui::TestAppContext;
use support::Fixture;

#[gpui::test]
fn compiled_extensions_use_catalog_title_and_description_with_name_fallback(
    cx: &mut TestAppContext,
) {
    let mut f = Fixture::with(cx, "{}", |cx| {
        let named = yard_shell::Extension::new(cx, "catalog_probe").unwrap();
        named
            .register_strings(
                cx,
                "en",
                r#"{"title":"Catalog title","description":"Catalog description"}"#,
            )
            .unwrap();
        yard_shell::Extension::new(cx, "fallback_probe").unwrap();
    });
    f.open();
    f.click("settings-nav:extensions");
    let tree = f.tree();
    assert_eq!(
        support::named(&tree, "Catalog title").description(),
        Some("Catalog description")
    );
    support::named(&tree, "fallback_probe");
}
