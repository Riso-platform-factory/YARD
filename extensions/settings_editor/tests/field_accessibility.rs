#[path = "support/contracts.rs"]
mod support;
use gpui::{TestAppContext, accesskit::Invalid};
use support::Fixture;

#[gpui::test]
fn control_says_title_help_then_error_and_clears_invalid_after_acceptance(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, "{}");
    f.open();
    f.click("settings-nav:app:sample");
    assert_eq!(
        support::named(&f.tree(), "Greeting").description(),
        Some(support::GREETING_HELP)
    );
    let before = f.bytes();
    f.edit("field:sample.greeting", "REFUSED_PRIVATE");
    assert_eq!(f.bytes(), before);
    let tree = f.tree();
    let field = support::named(&tree, "Greeting");
    assert_eq!(field.role(), gpui::Role::TextInput);
    let description = field.description().unwrap();
    assert!(description.starts_with(support::GREETING_HELP));
    assert!(description.find(support::GREETING_ERROR).unwrap() >= support::GREETING_HELP.len());
    assert_eq!(field.invalid(), Some(Invalid::True));
    f.edit("field:sample.greeting", "accepted");
    let tree = f.tree();
    let field = support::named(&tree, "Greeting");
    assert_ne!(field.invalid(), Some(Invalid::True));
    assert_eq!(field.description(), Some(support::GREETING_HELP));
}
