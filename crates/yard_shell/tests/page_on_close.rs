use gpui::{App, AppContext, Context, Global, IntoElement, Render, TestAppContext, Window, div};
use yard_shell::{CloseDecision, Extension, Page, PageClose};
use yard_test::{TestApp, capture_trace};

yard_test::install_before_main!();

#[derive(Default)]
struct Closed(Vec<(String, Vec<String>)>);
impl Global for Closed {}
type ClosedWindowPages = Vec<(u64, String)>;
#[derive(Default)]
struct ClosedWindows(ClosedWindowPages);
impl Global for ClosedWindows {}
#[derive(Default)]
struct Reasons(Vec<PageClose>);
impl Global for Reasons {}
struct View;
impl Render for View {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
#[derive(Clone)]
struct Handle(Extension);
impl Global for Handle {}
fn pages(cx: &mut App, ext: &Extension) {
    cx.default_global::<Closed>();
    cx.default_global::<ClosedWindows>();
    cx.set_global(Handle(ext.clone()));
    for id in ["one", "two"] {
        ext.register_page(
            cx,
            Page::new(id).on_close(move |reason, window, cx| {
                cx.default_global::<Reasons>().0.push(reason);
                let remaining = yard_shell::open_pages(window, cx);
                cx.default_global::<Closed>().0.push((id.into(), remaining));
                cx.default_global::<ClosedWindows>()
                    .0
                    .push((window.window_handle().window_id().as_u64(), id.into()));
            }),
            |_, cx| cx.new(|_| View).into(),
        );
    }
}
#[gpui::test]
fn tab_close_calls_only_that_page_once_after_removal(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let app = TestApp::builder().extension("pages", pages).boot(cx);
        app.visual(cx).update(|window, cx| {
            let ext = cx.global::<Handle>().0.clone();
            ext.open_page(window, cx, "one");
            ext.open_page(window, cx, "two");
            ext.close_page(window, cx, "one");
            ext.close_page(window, cx, "one");
            assert_eq!(
                cx.global::<Closed>().0,
                [("one".into(), vec!["two".into()])]
            );
            ext.close_page(window, cx, "two");
            assert_eq!(cx.global::<Closed>().0[1], ("two".into(), vec![]));
            assert_eq!(cx.global::<Closed>().0.len(), 2);
            assert_eq!(cx.global::<Reasons>().0, [PageClose::Tab; 2]);
        });
    });
}
#[gpui::test]
fn shell_and_guard_window_removal_close_open_pages_once_after_removal(cx: &mut TestAppContext) {
    capture_trace(|_| {
        for guarded in [false, true] {
            let mut run = cx.new_app();
            let app = TestApp::builder().extension("pages", pages).boot(&mut run);
            let mut visual = app.visual(&run);
            visual.update(|window, cx| {
                let ext = cx.global::<Handle>().0.clone();
                ext.open_page(window, cx, "one");
                ext.open_page(window, cx, "two");
                if guarded {
                    ext.on_close_request(cx, |_, _, _| CloseDecision::Allow);
                }
            });
            assert!(!visual.simulate_close());
            assert!(!visual.simulate_close());
            run.run_until_parked();
            assert!(run.windows().is_empty());
            run.read(|cx| {
                let mut closed = cx.global::<Closed>().0.clone();
                closed.sort();
                assert_eq!(closed, [("one".into(), vec![]), ("two".into(), vec![])]);
                assert_eq!(cx.global::<Reasons>().0, [PageClose::Window; 2]);
            });
        }
    });
}

#[gpui::test]
fn every_quit_path_closes_each_open_tab_once(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let mut observed = Vec::new();
        for path in 0..3 {
            let mut run = cx.new_app();
            // The app harness installs the background-jobs quit hook. A raw
            // shell exercises the separate shell-only quit path.
            let app =
                (path != 0).then(|| TestApp::builder().extension("pages", pages).boot(&mut run));
            let window = if let Some(app) = &app {
                app.window().into()
            } else {
                let task = run.update(|cx| {
                    yard_ui::init(cx);
                    yard_shell::bind_default_keys(cx);
                    yard_shell::handle_quit(cx);
                    let ext = Extension::new(cx, "pages").unwrap();
                    pages(cx, &ext);
                    cx.open_window(Default::default(), yard_shell::new_shell)
                });
                let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
                let out = slot.clone();
                run.update(|cx| {
                    cx.spawn(async move |_| {
                        *out.borrow_mut() = Some(task.await);
                    })
                    .detach();
                });
                run.run_until_parked();
                gpui::AnyWindowHandle::from(
                    slot.borrow_mut()
                        .take()
                        .expect("window open task completed")
                        .unwrap(),
                )
            };
            let mut visual = gpui::VisualTestContext::from_window(window, &run);
            visual.update(|window, cx| {
                let ext = cx.global::<Handle>().0.clone();
                ext.open_page(window, cx, "one");
                ext.open_page(window, cx, "two");
                if path == 2 {
                    ext.on_close_request(cx, |_, _, _| CloseDecision::Allow);
                }
                window.activate_window();
                window.refresh();
                let _ = window.draw(cx);
            });
            let task = run.update(|cx| cx.open_window(Default::default(), yard_shell::new_shell));
            let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let out = slot.clone();
            run.update(|cx| {
                cx.spawn(async move |_| {
                    *out.borrow_mut() = Some(task.await);
                })
                .detach();
            });
            run.run_until_parked();
            let other: gpui::AnyWindowHandle = slot
                .borrow_mut()
                .take()
                .expect("window open task completed")
                .unwrap()
                .into();
            other
                .update(&mut run, |_, window, cx| {
                    let ext = cx.global::<Handle>().0.clone();
                    ext.open_page(window, cx, "one");
                    ext.open_page(window, cx, "two");
                })
                .unwrap();
            visual.dispatch_action(yard_shell::Quit);
            run.run_until_parked();
            observed.push(run.read(|cx| {
                assert_eq!(cx.global::<Reasons>().0, [PageClose::Quit; 4]);
                let closed = &cx.global::<Closed>().0;
                [
                    closed.len(),
                    closed
                        .iter()
                        .filter(|(name, remaining)| name == "one" && remaining.is_empty())
                        .count(),
                    closed
                        .iter()
                        .filter(|(name, remaining)| name == "two" && remaining.is_empty())
                        .count(),
                    cx.global::<ClosedWindows>()
                        .0
                        .iter()
                        .collect::<std::collections::HashSet<_>>()
                        .len(),
                ]
            }));
        }
        assert_eq!(
            observed,
            [[4, 2, 2, 4]; 3],
            "shell, empty close guard, guarded quit callback counts"
        );
    });
}

#[gpui::test]
fn close_callback_cannot_start_a_page_in_the_closing_window(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let app = TestApp::builder()
            .extension("pages", |cx, ext| {
                pages(cx, ext);
                let owner = ext.clone();
                ext.register_page(
                    cx,
                    Page::new("reentrant").on_close(move |reason, window, cx| {
                        assert_eq!(reason, PageClose::Window);
                        owner.open_page(window, cx, "unbuilt");
                    }),
                    |_, cx| cx.new(|_| View).into(),
                );
                ext.register_page(cx, Page::new("unbuilt"), |_, _| {
                    panic!("closing window must refuse before construction")
                });
            })
            .boot(cx);
        let mut visual = app.visual(cx);
        visual.update(|window, cx| {
            cx.global::<Handle>()
                .0
                .clone()
                .open_page(window, cx, "reentrant");
        });
        visual.simulate_close();
        cx.run_until_parked();
        assert!(
            trace
                .lines()
                .iter()
                .any(|line| line.level == tracing::Level::INFO
                    && line.message == "refused"
                    && line.fields.get("reason").map(String::as_str) == Some("window is closing"))
        );
    });
}
