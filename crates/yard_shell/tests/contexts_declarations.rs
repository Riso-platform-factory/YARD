use gpui::{AppContext, TestAppContext};
use yard_shell as shell;

yard_log_capture::install_before_main!();

struct Model(u32);

#[gpui::test]
fn declarations_refuse_bugs_and_keep_first_models_with_window_fallback(cx: &mut TestAppContext) {
    let errors_of = |trace: &yard_log_capture::Trace| -> Vec<String> {
        trace
            .records()
            .into_iter()
            .filter(|r| r.target.starts_with("yard_shell") && r.level == log::Level::Error)
            .map(|r| r.message)
            .collect()
    };
    yard_log_capture::capture_logs(|trace| {
        let (ext, slot) = cx.update(|cx| {
            yard_ui::init(cx);
            let ext = shell::Extension::new(cx, "edge").unwrap();
            // Declarations may precede registration.
            ext.provide::<Model>(cx, "edge.giver", |_, cx| cx.new(|_| Model(10)));
            ext.require_context::<Model>(cx, "edge.leaf");
            for component in ["edge.giver", "edge.leaf"] {
                ext.register(cx, component, &["body"], |_, _, _, cx| {
                    cx.new(|_| gpui::Empty).into()
                });
            }
            let first = cx.new(|_| Model(1));
            ext.provide_window(cx, first);
            ext.place_root(cx, "root", "yard.row");
            ext.place(cx, "giver", "edge.giver", "root", "children");
            ext.place(cx, "inside", "edge.leaf", "giver", "body");
            ext.place(cx, "outside", "edge.leaf", "root", "children");
            let task = cx.open_window(gpui::WindowOptions::default(), shell::new_shell);
            let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let out = slot.clone();
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(task.await);
            })
            .detach();
            (ext, slot)
        });
        cx.run_until_parked();
        let window = slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap();
        window
            .update(cx, |_, window, cx| {
                assert!(errors_of(trace).is_empty());
                ext.provide::<Model>(cx, "bad component", |_, cx| cx.new(|_| Model(0)));
                ext.provide::<Model>(cx, "guest.giver", |_, cx| cx.new(|_| Model(0)));
                ext.provide::<Model>(cx, "edge.giver", |_, cx| cx.new(|_| Model(0)));
                ext.require_context::<Model>(cx, "bad component");
                ext.require_context::<Model>(cx, "guest.leaf");
                ext.require_context::<Model>(cx, "edge.leaf");
                let second = cx.new(|_| Model(2));
                ext.provide_window(cx, second);
                let errors = errors_of(trace);
                assert_eq!(errors.len(), 7, "{errors:?}");
                for (text, count) in [
                    ("bad component", 2),
                    ("guest", 2),
                    ("edge.giver", 1),
                    ("edge.leaf", 1),
                    ("window", 1),
                ] {
                    assert_eq!(
                        errors.iter().filter(|line| line.contains(text)).count(),
                        count,
                        "{errors:?}"
                    );
                }
                assert_eq!(
                    shell::context::<Model>(window, cx, "inside")
                        .unwrap()
                        .read(cx)
                        .0,
                    10
                );
                assert_eq!(
                    shell::context::<Model>(window, cx, "outside")
                        .unwrap()
                        .read(cx)
                        .0,
                    1
                );
                assert!(shell::context::<String>(window, cx, "inside").is_none());
            })
            .unwrap();
    });
}
