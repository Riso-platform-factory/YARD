#![cfg(feature = "dev")]

// GPUI headless windows use a deterministic executor. Exercise the runtime
// predicate seam and check that the production guard runs before any mutation.
// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
#[test]
fn runtime_executor_is_not_a_test_even_with_test_support_compiled() {
    let dispatcher = std::sync::Arc::new(gpui::ThreadedDispatcher::new());
    let runtime = gpui::BackgroundExecutor::new(dispatcher);
    assert!(!runtime.is_test());
    let test = gpui::BackgroundExecutor::new(std::sync::Arc::new(gpui::TestDispatcher::new(0)));
    assert!(test.is_test());
    let source = include_str!("../src/a11y_producer.rs");
    let enable = source
        .split("pub fn debug_enable_production_a11y")
        .nth(1)
        .unwrap()
        .split("// TODO")
        .next()
        .unwrap();
    let guard = enable.find("if !cx.is_test()").expect("runtime guard");
    let stop = enable[guard..].find("return;").expect("runtime returns");
    let mutation = enable.find("cx.default_global").expect("test activation");
    assert!(guard + stop < mutation);
}
