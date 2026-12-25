# Testing an Extension

`yard_test` boots the real application startup with your extensions in a test, headless, with a temporary home folder, a real SQLite file, and in-memory stand-ins for the credential store, tray, and autostart. Add it as a dev-dependency, with GPUI's `test-support` feature (the `new-app` template already does).

```rust
use gpui::{App, TestAppContext};
use yard_shell::Extension;
use yard_test::{TestApp, capture_logs};

yard_test::install_before_main!();

fn init(_: &mut App, _: &Extension) {}

#[gpui::test]
fn boots(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        let _app = TestApp::builder().extension("notes", init).boot(cx);
        assert_eq!(cx.windows().len(), 1);
        assert!(trace.group("test-app-boot").is_some());
        trace.assert_no_errors();
    });
}
```

## The Builder

- `TestApp::builder()` with `.extension(name, init)`, `.menus(fn)`, `.settings(json)`, `.application(app)`, `.asset_source(prefix, source)`, and `.http_client(client)`, which installs a client built with `yard_http::HttpClient::with_transport(user_agent, &network, transport)` around `http_client::FakeHttpClient` (test-support only; it stays in place when the `network` settings change); then `.boot(cx)` (one drawn window) or `.boot_headless()` (for asset tests).
- The booted app gives `paths()`, `window()`, `tray_backend()`, `visual(cx)` for clicks and keys, `draw(cx)`, and `write_settings(cx, json)` (which advances virtual time by a second). `yard_test::press_key(visual, "cmd-s")` sends a key.

## Checking Logs

- `capture_logs(|trace| …)` captures the lifecycle trace and the diagnostic log; `capture_trace` the trace only. `trace.group(name)`, `groups()`, `lines_in(group)`, `errors()`, `warnings()`, and `assert_no_errors()` check them.
- A test file that captures logs writes `yard_test::install_before_main!();` once, at its top: it installs the kit's logger before GPUI's test runner sets up one of its own. A file that installs its own `log` logger does it in a `#[ctor::ctor(unsafe)]` function, not inside a test.
- Captures take a shared lock and cannot nest, so tests that use them can share a test binary. A test of work on other threads uses `capture_logs_on_all_threads`, alone in its own test file.
- Run new logging tests many times (for example 20) before trusting them.

## What It Does Not Do

There is no restart helper or fake file system, and it proves nothing about the real desktop: run the application for that. The contract is [`extension-test-kit.md`](../development/extension-test-kit.md).
