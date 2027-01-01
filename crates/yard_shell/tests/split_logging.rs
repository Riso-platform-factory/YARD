use gpui::{AppContext, TestAppContext};
use std::{collections::BTreeMap, fmt::Write as _};
use yard_log_capture::{Trace, TraceGroup};

yard_log_capture::install_before_main!();

fn format_fields(fields: &BTreeMap<String, String>) -> String {
    let mut text = String::new();
    for (key, value) in fields {
        write!(text, " {key}={}", value.trim_matches('"')).unwrap();
    }
    text
}

fn collect_lines(trace: &Trace) -> Vec<String> {
    let groups = trace.groups();
    let by_id: BTreeMap<u64, &TraceGroup> = groups.iter().map(|g| (g.id, g)).collect();
    let mut items = Vec::new();
    for group in &groups {
        if group.target.starts_with("yard_shell") {
            items.push((
                group.order,
                format!(
                    "{} {}{}",
                    group.level,
                    group.name,
                    format_fields(&group.fields)
                ),
            ));
        }
    }
    for line in trace.lines() {
        if line.level == tracing::Level::TRACE
            || (!line.target.starts_with("yard_shell") && !line.target.starts_with("yard_layout"))
        {
            continue;
        }
        let group = line
            .group
            .and_then(|id| by_id.get(&id))
            .map(|g| g.name.as_str())
            .expect("operation event inside a group");
        let mut text = format!("  {group}: {}", line.level);
        if !line.message.is_empty() {
            write!(text, " message={}", line.message).unwrap();
        }
        text.push_str(&format_fields(&line.fields));
        items.push((line.order, text));
    }
    for record in trace.records() {
        if !record.target.starts_with("yard_shell") {
            continue;
        }
        assert_eq!(record.level, log::Level::Error);
        let group = record
            .group
            .and_then(|id| by_id.get(&id))
            .map(|g| g.name.as_str())
            .expect("diagnostic record inside a group");
        items.push((
            record.order,
            format!("  {group}: ERROR message={}", record.message),
        ));
    }
    items.sort_by_key(|(order, _)| *order);
    items.into_iter().map(|(_, text)| text).collect()
}

fn collect_creation_parents(trace: &Trace) -> Vec<(String, Option<String>)> {
    let groups = trace.groups();
    let by_id: BTreeMap<u64, &TraceGroup> = groups.iter().map(|g| (g.id, g)).collect();
    groups
        .iter()
        .filter(|group| group.target.starts_with("yard_shell") && group.name == "component-create")
        .map(|group| {
            let mut parent = None;
            let mut cur = group.parent;
            while let Some(id) = cur {
                let Some(ancestor) = by_id.get(&id) else {
                    break;
                };
                if ancestor.name == "component-create" {
                    parent = Some(format_fields(&ancestor.fields));
                    break;
                }
                cur = ancestor.parent;
            }
            (format_fields(&group.fields), parent)
        })
        .collect()
}

#[gpui::test]
fn splits_are_built_in_and_log_the_shown_tree(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let (lines, parents) = yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| {
            let _group = tracing::info_span!("extension-init", extension = "tour").entered();
            assert!(yard_shell::Extension::new(cx, "yard").is_none());
            let host = yard_shell::Extension::new(cx, "tour").unwrap();
            let guest = yard_shell::Extension::new(cx, "guest").unwrap();
            host.register(cx, "yard.badge", &[], |_, _, _, _| {
                panic!("reserved registration accepted")
            });
            host.register(cx, "yard.row", &[], |_, _, _, _| {
                panic!("built-in replaced")
            });
            host.register(cx, "tour.card", &[], |_, _, _, cx| {
                cx.new(|_| gpui::Empty).into()
            });
            guest.place_root(cx, "root", "yard.row");
            host.place(cx, "right", "yard.column", "root", "children");
            host.place(cx, "card", "tour.card", "right", "children");
            guest.place(cx, "empty", "yard.row", "right", "children");
            host.place(cx, "missing", "tour.missing", "root", "children");
        });
        let window = {
            let __yard_open = cx
                .update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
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
        gpui::AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| {
                window.refresh();
                let _ = window.draw(cx);
            })
            .unwrap();
        (collect_lines(trace), collect_creation_parents(trace))
    });
    for line in [
        "  extension-init: ERROR message=yard is the shell's own namespace",
        "  component-register: ERROR message=extension tour cannot register component yard.badge",
        "  component-register: ERROR message=extension tour cannot register component yard.row",
        "  component-create: DEBUG message=split created axis=row children=0",
        "  component-create: DEBUG message=split created axis=column children=2",
        "  component-create: DEBUG message=split created axis=row children=1",
    ] {
        assert!(
            lines.iter().any(|actual| actual == line),
            "missing {line:?} in {lines:#?}"
        );
    }
    assert_eq!(
        lines
            .iter()
            .filter(|line| line.contains("split created"))
            .count(),
        3
    );
    let root = " component=yard.row extension=guest node=root";
    let right = " component=yard.column extension=tour node=right";
    assert_eq!(
        parents,
        [
            (
                " component=yard.window extension=yard node=window".into(),
                None
            ),
            (
                " component=yard.title_bar extension=yard node=title_bar".into(),
                Some(" component=yard.window extension=yard node=window".into())
            ),
            (
                " component=yard.body extension=yard node=body".into(),
                Some(" component=yard.window extension=yard node=window".into())
            ),
            (
                root.into(),
                Some(" component=yard.body extension=yard node=body".into())
            ),
            (right.into(), Some(root.into())),
            (
                " component=tour.card extension=tour node=card".into(),
                Some(right.into())
            ),
            (
                " component=yard.row extension=guest node=empty".into(),
                Some(right.into())
            ),
            (
                " component=tour.missing extension=tour node=missing".into(),
                Some(root.into())
            ),
            (
                " component=yard.status_bar extension=yard node=status_bar".into(),
                Some(" component=yard.window extension=yard node=window".into())
            ),
        ]
    );
}
