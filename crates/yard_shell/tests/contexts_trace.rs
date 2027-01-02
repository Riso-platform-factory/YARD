#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{AppContext, TestAppContext};
use yard_shell as shell;

yard_log_capture::install_before_main!();

struct Model;

fn group_label(group: &yard_log_capture::TraceGroup) -> String {
    trace_text::group_label(group, trace_text::GroupFormat::NAME)
}

fn line_text(
    groups: &[yard_log_capture::TraceGroup],
    line: &yard_log_capture::TraceLine,
) -> String {
    let group = line
        .group
        .and_then(|id| groups.iter().find(|g| g.id == id))
        .map(group_label)
        .unwrap_or_default();
    let mut s = format!("{group}: {} message={}", line.level, line.message);
    for (k, v) in &line.fields {
        use std::fmt::Write;
        write!(s, " {k}={v}").unwrap();
    }
    s
}

#[gpui::test]
fn contexts_capture_declaration_creation_lookup_and_rule_groups(cx: &mut TestAppContext) {
    let lines = yard_log_capture::capture_logs(|trace| {
        let ext = cx.update(|cx| {
            yard_ui::init(cx);
            let ext = shell::Extension::new(cx, "edge").unwrap();
            ext.provide::<Model>(cx, "edge.giver", |_, cx| cx.new(|_| Model));
            ext.require_context::<Model>(cx, "edge.leaf");
            for component in ["edge.giver", "edge.leaf"] {
                ext.register(cx, component, &["body"], |_, _, _, cx| {
                    cx.new(|_| gpui::Empty).into()
                });
            }
            ext.place_root(cx, "root", "yard.row");
            ext.place(cx, "giver", "edge.giver", "root", "children");
            ext.place(cx, "leaf", "edge.leaf", "giver", "body");
            ext.place(cx, "stray", "edge.leaf", "root", "children");
            ext
        });
        let window = {
            let __yard_open =
                cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), shell::new_shell));
            let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let __yard_out = __yard_slot.clone();
            cx.update(|__yard_cx| {
                __yard_cx
                    .spawn(async move |_| {
                        *__yard_out.borrow_mut() = Some(__yard_open.await);
                    })
                    .detach();
            });
            cx.run_until_parked();
            __yard_slot
                .borrow_mut()
                .take()
                .expect("window open task completed")
                .unwrap()
        };
        window
            .update(cx, |_, window, cx| {
                ext.add(window, cx, "added", "edge.leaf", "root", "children");
                assert_eq!(shell::user_layer_len(window, cx), 0);
                assert!(shell::context::<Model>(window, cx, "added").is_none());
                assert!(shell::context::<Model>(window, cx, "leaf").is_some());
                ext.move_node(window, cx, "leaf", "root", "children", 0);
                assert_eq!(shell::user_layer_len(window, cx), 0);
                assert!(shell::context::<Model>(window, cx, "stray").is_none());
                assert!(shell::context::<Model>(window, cx, "root").is_none());
                let model = cx.new(|_| Model);
                ext.provide_window(cx, model.clone());
                assert_eq!(
                    shell::context::<Model>(window, cx, "root")
                        .unwrap()
                        .entity_id(),
                    model.entity_id()
                );
            })
            .unwrap();
        let groups = trace.groups();
        for g in &groups {
            if g.target.starts_with("yard_shell") {
                assert!(g.entered, "group {} must be entered: {g:#?}", g.name);
            }
        }
        trace
            .lines()
            .into_iter()
            .filter(|l| l.target.starts_with("yard_shell"))
            .map(|l| line_text(&groups, &l))
            .collect::<Vec<_>>()
    });
    for kind in ["provide", "require", "window"] {
        assert!(
            lines.iter().any(|line| line.starts_with("context-declare")
                && line.contains(kind)
                && line.contains("Model")
                && line.contains("DEBUG message=declared")),
            "{lines:?}"
        );
    }
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("component-create ")
                && line.contains("node=giver")
                && line.contains("DEBUG")
                && line.contains("context created")
                && line.contains("model=Model")),
        "{lines:?}"
    );
    for from in ["giver", "none", "window"] {
        assert!(
            lines.iter().any(|line| line.contains("TRACE")
                && line.contains("message=context")
                && line.contains(&format!("from={from}"))),
            "{lines:?}"
        );
    }
    for (group, message) in [
        (
            "node-place component=edge.leaf node=stray parent=root slot=children: INFO",
            "stray requires a Model model, and none is above root",
        ),
        (
            "layout-op extension=edge node=added op=add: INFO",
            "added requires a Model model, and none is above root",
        ),
    ] {
        assert!(
            lines
                .iter()
                .any(|line| line.starts_with(group) && line.contains(message)),
            "{lines:?}"
        );
    }
    assert!(
        lines.iter().any(|line| line
            .starts_with("layout-op extension=edge node=leaf op=move: INFO")
            && line.contains("leaf requires a Model model, and none is above root")),
        "{lines:?}"
    );
}
