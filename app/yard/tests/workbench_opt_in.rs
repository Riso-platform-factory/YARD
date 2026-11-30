mod workbench_support;

use gpui::TestAppContext;
use workbench_support::{assert_tree, root};
use yard_test::TestApp;

#[gpui::test]
fn the_public_opt_in_works_for_an_application_using_the_test_harness(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .application(yard_app::application!().workbench())
        .extension("probe", root)
        .boot(cx);
    assert_tree(app.window().into(), cx);
}
