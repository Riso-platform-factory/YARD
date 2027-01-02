use gpui::{AppContext, TestAppContext};
use std::cell::RefCell;
use std::{cell::Cell, collections::BTreeMap, fmt::Write as _, rc::Rc};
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
    let by_id: BTreeMap<u64, &TraceGroup> = groups.iter().map(|group| (group.id, group)).collect();
    let mut items: Vec<(u64, String)> = Vec::new();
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
        if line.level == tracing::Level::TRACE {
            continue;
        }
        if !line.target.starts_with("yard_shell") && !line.target.starts_with("yard_layout") {
            continue;
        }
        let group = line
            .group
            .and_then(|id| by_id.get(&id))
            .map(|group| group.name.as_str())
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
            .map(|group| group.name.as_str())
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
    let by_id: BTreeMap<u64, &TraceGroup> = groups.iter().map(|group| (group.id, group)).collect();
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

struct Probe {
    bounds: Rc<Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
    renders: Rc<Cell<usize>>,
}
impl gpui::Render for Probe {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        self.renders.set(self.renders.get() + 1);
        let bounds = self.bounds.clone();
        // No size on the view: the shell must stretch it in both axes.
        gpui::canvas(
            move |measured, _, _| bounds.set(Some(measured)),
            |_, _, _, _| {},
        )
    }
}

fn open(cx: &TestAppContext) -> gpui::WindowHandle<yard_shell::Shell> {
    {
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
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
    }
}

#[gpui::test]
fn component_operations_log_in_order_and_create_once(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let creates = Rc::new(Cell::new(0));
    let bounds = Rc::new(Cell::new(None));
    let renders = Rc::new(Cell::new(0));
    let lines = yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| {
            let ext = yard_shell::Extension::new(cx, "tour").unwrap();
            let factory_ext = ext.clone();
            let creates = creates.clone();
            let bounds = bounds.clone();
            let renders = renders.clone();
            ext.register(cx, "tour.card", &[], move |node, _, _, cx| {
                assert_eq!(node.as_str(), "root");
                creates.set(creates.get() + 1);
                // The global borrow must be released before invoking the factory.
                factory_ext.register(cx, "tour.extra", &[], |_, _, _, cx| {
                    cx.new(|_| gpui::Empty).into()
                });
                cx.new(|_| Probe {
                    bounds: bounds.clone(),
                    renders: renders.clone(),
                })
                .into()
            });
            ext.register(cx, "tour.card", &[], |_, _, _, _| {
                panic!("duplicate replaced first factory")
            });
            ext.register(cx, "Bad.Card", &[], |_, _, _, _| {
                panic!("invalid factory was registered")
            });
            ext.place_root(cx, "0root", "tour.card");
            ext.place_root(cx, "root", "Bad.Card");
            ext.place_root(cx, "root", "tour.card");
            ext.place_root(cx, "second", "tour.card");
        });
        let window = open(cx);
        for _ in 0..2 {
            gpui::AnyWindowHandle::from(window)
                .update(cx, |_, window, cx| {
                    window.refresh();
                    let _ = window.draw(cx);
                    assert_eq!(
                        bounds.get().unwrap().size,
                        yard_shell::node_bounds(window, cx, "body").unwrap().size
                    );
                })
                .unwrap();
        }
        assert!(renders.get() >= 2);
        assert_eq!(creates.get(), 1);
        let empty = cx.new_app();
        empty.update(yard_ui::init);
        let _window = open(&empty);
        let mut missing = cx.new_app();
        missing.update(yard_ui::init);
        missing.update(|cx| {
            let ext = yard_shell::Extension::new(cx, "tour").unwrap();
            ext.place_root(cx, "missing", "tour.missing");
        });
        let window = open(&missing);
        for _ in 0..2 {
            gpui::AnyWindowHandle::from(window)
                .update(&mut missing, |_, window, cx| {
                    window.refresh();
                    let _ = window.draw(cx);
                })
                .unwrap();
        }
        collect_lines(trace)
    });
    assert_eq!(
        lines,
        [
            "INFO window-frame",
            "INFO root-place component=yard.window node=window",
            "  root-place: DEBUG message=root placed component=yard.window extension=yard node=window",
            "INFO node-place component=yard.title_bar node=title_bar parent=window slot=title_bar",
            "  node-place: DEBUG message=node placed component=yard.title_bar extension=yard node=title_bar parent=window slot=title_bar",
            "INFO node-place component=yard.body node=body parent=window slot=body",
            "  node-place: DEBUG message=node placed component=yard.body extension=yard node=body parent=window slot=body",
            "INFO node-place component=yard.status_bar node=status_bar parent=window slot=status_bar",
            "  node-place: DEBUG message=node placed component=yard.status_bar extension=yard node=status_bar parent=window slot=status_bar",
            "INFO component-register component=tour.card slots=",
            "  component-register: DEBUG message=registered",
            "INFO component-register component=tour.card slots=",
            "  component-register: ERROR message=component tour.card is already registered",
            "INFO component-register component=Bad.Card slots=",
            "  component-register: ERROR message=invalid component ID \"Bad.Card\": a slug must start with a lowercase ASCII letter",
            "INFO root-place component=tour.card node=0root",
            "  root-place: ERROR message=invalid node ID \"0root\": a slug must start with a lowercase ASCII letter",
            "INFO root-place component=Bad.Card node=root",
            "  root-place: ERROR message=invalid component ID \"Bad.Card\": a slug must start with a lowercase ASCII letter",
            "INFO root-place component=tour.card node=root",
            "  root-place: DEBUG message=node placed component=tour.card extension=tour node=root parent=body slot=children",
            "INFO root-place component=tour.card node=second",
            "  root-place: INFO message=a root is already placed component=tour.card extension=tour node=second root=root",
            "INFO state-register component=yard.tabs",
            "  state-register: DEBUG message=registered",
            "INFO state-register component=yard.window",
            "  state-register: DEBUG message=registered",
            "INFO window id=4294967297",
            "INFO shell-create root=root window=4294967297",
            "INFO component-create component=yard.window extension=yard node=window",
            "INFO component-create component=yard.title_bar extension=yard node=title_bar",
            "INFO component-create component=yard.body extension=yard node=body",
            "INFO component-create component=tour.card extension=tour node=root",
            "INFO component-register component=tour.extra slots=",
            "  component-register: DEBUG message=registered",
            "INFO component-create component=yard.status_bar extension=yard node=status_bar",
            "INFO window-frame",
            "INFO root-place component=yard.window node=window",
            "  root-place: DEBUG message=root placed component=yard.window extension=yard node=window",
            "INFO node-place component=yard.title_bar node=title_bar parent=window slot=title_bar",
            "  node-place: DEBUG message=node placed component=yard.title_bar extension=yard node=title_bar parent=window slot=title_bar",
            "INFO node-place component=yard.body node=body parent=window slot=body",
            "  node-place: DEBUG message=node placed component=yard.body extension=yard node=body parent=window slot=body",
            "INFO node-place component=yard.status_bar node=status_bar parent=window slot=status_bar",
            "  node-place: DEBUG message=node placed component=yard.status_bar extension=yard node=status_bar parent=window slot=status_bar",
            "INFO state-register component=yard.tabs",
            "  state-register: DEBUG message=registered",
            "INFO state-register component=yard.window",
            "  state-register: DEBUG message=registered",
            "INFO window id=4294967297",
            "INFO shell-create root=none window=4294967297",
            "  shell-create: INFO message=no root placed; the window shows the background",
            "INFO component-create component=yard.window extension=yard node=window",
            "INFO component-create component=yard.title_bar extension=yard node=title_bar",
            "INFO component-create component=yard.body extension=yard node=body",
            "INFO component-create component=yard.status_bar extension=yard node=status_bar",
            "INFO window-frame",
            "INFO root-place component=yard.window node=window",
            "  root-place: DEBUG message=root placed component=yard.window extension=yard node=window",
            "INFO node-place component=yard.title_bar node=title_bar parent=window slot=title_bar",
            "  node-place: DEBUG message=node placed component=yard.title_bar extension=yard node=title_bar parent=window slot=title_bar",
            "INFO node-place component=yard.body node=body parent=window slot=body",
            "  node-place: DEBUG message=node placed component=yard.body extension=yard node=body parent=window slot=body",
            "INFO node-place component=yard.status_bar node=status_bar parent=window slot=status_bar",
            "  node-place: DEBUG message=node placed component=yard.status_bar extension=yard node=status_bar parent=window slot=status_bar",
            "INFO root-place component=tour.missing node=missing",
            "  root-place: DEBUG message=node placed component=tour.missing extension=tour node=missing parent=body slot=children",
            "INFO state-register component=yard.tabs",
            "  state-register: DEBUG message=registered",
            "INFO state-register component=yard.window",
            "  state-register: DEBUG message=registered",
            "INFO window id=4294967297",
            "INFO shell-create root=missing window=4294967297",
            "INFO component-create component=yard.window extension=yard node=window",
            "INFO component-create component=yard.title_bar extension=yard node=title_bar",
            "INFO component-create component=yard.body extension=yard node=body",
            "INFO component-create component=tour.missing extension=tour node=missing",
            "  component-create: ERROR message=node missing names unregistered component tour.missing",
            "INFO component-create component=yard.status_bar extension=yard node=status_bar",
        ]
    );
    slots_contract(cx);
    extensions_contract(cx);
}

fn slots_contract(cx: &mut TestAppContext) {
    let handles = Rc::new(RefCell::new(BTreeMap::new()));
    let created = Rc::new(RefCell::new(Vec::new()));
    let weak_views = Rc::new(RefCell::new(Vec::new()));
    let (lines, parents) = yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        app.update(yard_ui::init);
        app.update(|cx| {
            let ext = yard_shell::Extension::new(cx, "tour").unwrap();
            let handles = handles.clone();
            let created = created.clone();
            let weak_views = weak_views.clone();
            ext.register(
                cx,
                "tour.card",
                &["body", "other"],
                move |node, slots, _, cx| {
                    // Parent-first creation: no child has been created yet.
                    assert!(slots.views("body").is_empty());
                    assert!(slots.views("unknown").is_empty());
                    handles.borrow_mut().insert(node.to_string(), slots);
                    created.borrow_mut().push(node.to_string());
                    let view: gpui::AnyView = cx.new(|_| gpui::Empty).into();
                    weak_views.borrow_mut().push(view.downgrade());
                    view
                },
            );
            for (component, slots) in [
                ("tour.badslot", vec!["Bad"]),
                ("tour.double", vec!["body", "body"]),
            ] {
                ext.register(cx, component, &slots, |_, _, _, _| {
                    panic!("refused registration used")
                });
                // Refusal must leave the ID free for a valid registration.
                ext.register(cx, component, &[], |_, _, _, cx| {
                    cx.new(|_| gpui::Empty).into()
                });
            }
            ext.place_root(cx, "root", "tour.card");
            for (node, component, parent, slot) in [
                ("Bad", "tour.card", "root", "body"),
                ("bad-component", "Bad.Card", "root", "body"),
                ("bad-parent", "tour.card", "Bad", "body"),
                ("bad-slot", "tour.card", "root", "Bad"),
                ("lost", "tour.card", "nowhere", "body"),
                ("root", "tour.card", "root", "body"),
                ("left", "tour.card", "root", "body"),
                ("inner", "tour.card", "left", "body"),
                ("left", "tour.card", "root", "other"),
                ("missing", "tour.missing", "root", "body"),
                ("hidden", "tour.card", "missing", "body"),
                ("aside", "tour.card", "root", "side"),
                ("hidden-aside", "tour.card", "aside", "body"),
                ("right", "tour.card", "root", "body"),
                ("last", "tour.card", "root", "other"),
            ] {
                ext.place(cx, node, component, parent, slot);
            }
        });
        let window = open(&app);
        assert_eq!(
            *created.borrow(),
            ["root", "left", "inner", "right", "last"]
        );
        {
            let handles = handles.borrow();
            let root = &handles["root"];
            let root_body = root.views("body");
            assert_eq!(root_body.len(), 2);
            let left_body = handles["left"].views("body");
            let other = root.views("other");
            assert_eq!(
                root.nodes("body")
                    .iter()
                    .map(|id| id.as_str())
                    .collect::<Vec<_>>(),
                ["left", "right"]
            );
            assert_eq!(
                handles["left"]
                    .nodes("body")
                    .iter()
                    .map(|id| id.as_str())
                    .collect::<Vec<_>>(),
                ["inner"]
            );
            assert_eq!(
                root.nodes("other")
                    .iter()
                    .map(|id| id.as_str())
                    .collect::<Vec<_>>(),
                ["last"]
            );
            assert_eq!(left_body.len(), 1);
            assert_eq!(other.len(), 1);
            for (view, again) in root_body.iter().zip(root.views("body")) {
                assert_eq!(view.entity_id(), again.entity_id());
            }
            assert_eq!(
                left_body[0].entity_id(),
                handles["left"].views("body")[0].entity_id()
            );
            assert_eq!(other[0].entity_id(), root.views("other")[0].entity_id());
            assert!(root.views("side").is_empty());
            assert!(root.views("unknown").is_empty());
            assert!(handles["right"].views("body").is_empty());
            drop(root_body);
            drop(left_body);
            drop(other);
        }
        handles.borrow_mut().clear();
        let weak = weak_views.borrow();
        // The views are retained even though Empty never renders or keeps the slots.
        for _ in 0..2 {
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| {
                    window.refresh();
                    let _ = window.draw(cx);
                })
                .unwrap();
        }
        assert!(weak.iter().all(|view| view.upgrade().is_some()));
        assert_eq!(created.borrow().len(), 5);
        (collect_lines(trace), collect_creation_parents(trace))
    });
    for fragment in [
        "component-register component=tour.card slots=body,other",
        "component-register: ERROR message=invalid slot name \"Bad\"",
        "component-register: ERROR message=component tour.double declares slot body twice",
        "node-place: ERROR message=invalid node ID \"Bad\"",
        "node-place: ERROR message=invalid component ID \"Bad.Card\"",
        "node-place: ERROR message=invalid parent ID \"Bad\"",
        "node-place: ERROR message=invalid slot name \"Bad\"",
        "node-place: INFO message=the parent is not in the tree component=tour.card extension=tour node=lost",
        "node-place: INFO message=the node ID is already in the tree component=tour.card extension=tour node=root",
        "node-place: INFO message=the node ID is already in the tree component=tour.card extension=tour node=left",
        "node-place: DEBUG message=node placed component=tour.card extension=tour node=left parent=root slot=body",
        "component-create: ERROR message=node missing names unregistered component tour.missing",
        concat!(
            "component-create: ERROR message=node aside is placed in slot ",
            "side not declared by parent component tour.card",
        ),
    ] {
        assert!(
            lines.iter().any(|line| line.contains(fragment)),
            "missing {fragment:?} in {lines:#?}"
        );
    }
    assert_eq!(
        lines.iter().filter(|line| line.contains(": ERROR")).count(),
        8
    );
    let root = " component=tour.card extension=tour node=root";
    let left = " component=tour.card extension=tour node=left";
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
            (left.into(), Some(root.into())),
            (
                " component=tour.card extension=tour node=inner".into(),
                Some(left.into())
            ),
            (
                " component=tour.missing extension=tour node=missing".into(),
                Some(root.into())
            ),
            (
                " component=tour.card extension=tour node=right".into(),
                Some(root.into())
            ),
            (
                " component=tour.card extension=tour node=aside".into(),
                Some(root.into())
            ),
            (
                " component=tour.card extension=tour node=last".into(),
                Some(root.into())
            ),
            (
                " component=yard.status_bar extension=yard node=status_bar".into(),
                Some(" component=yard.window extension=yard node=window".into())
            ),
        ]
    );
}

fn extensions_contract(cx: &mut TestAppContext) {
    let created = Rc::new(RefCell::new(Vec::new()));
    let handles = Rc::new(RefCell::new(BTreeMap::new()));
    let (lines, parents) = yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        app.update(yard_ui::init);
        app.update(|cx| {
            let _group = tracing::info_span!("extension-init", extension = "tour").entered();
            let host = yard_shell::Extension::new(cx, "tour").unwrap();
            for invalid in ["", "Tour", "0tour", "tour.bad", "tour name", "tøur"] {
                assert!(yard_shell::Extension::new(cx, invalid).is_none());
            }
            assert!(yard_shell::Extension::new(cx, "tour").is_none());
            let guest = yard_shell::Extension::new(cx, "tour_extra").unwrap();
            host.register(cx, "tour_extra.card", &[], |_, _, _, _| {
                panic!("foreign registration accepted")
            });
            guest.register(cx, "tour.card", &[], |_, _, _, _| {
                panic!("foreign registration accepted")
            });
            // A foreign root must not occupy the root or reserve its node ID.
            guest.place_root(cx, "root", "tour.card");
            let saved_created = created.clone();
            let saved_handles = handles.clone();
            host.clone()
                .register(cx, "tour.card", &["body"], move |node, slots, _, cx| {
                    saved_created.borrow_mut().push(node.to_string());
                    saved_handles.borrow_mut().insert(node.to_string(), slots);
                    cx.new(|_| gpui::Empty).into()
                });
            host.clone().place_root(cx, "root", "tour.card");
            let saved_created = created.clone();
            let saved_handles = handles.clone();
            guest.register(
                cx,
                "tour_extra.card",
                &["body"],
                move |node, slots, _, cx| {
                    saved_created.borrow_mut().push(node.to_string());
                    saved_handles.borrow_mut().insert(node.to_string(), slots);
                    cx.new(|_| gpui::Empty).into()
                },
            );
            // A foreign child must leave the node ID free for a valid contribution.
            guest.place(cx, "guest", "tour.card", "root", "body");
            host.place(cx, "prefix", "tour_extra.card", "root", "body");
            guest
                .clone()
                .place(cx, "guest", "tour_extra.card", "root", "body");
            host.place(cx, "own", "tour.card", "guest", "body");
            // Node IDs remain global across extensions.
            guest.place(cx, "own", "tour_extra.card", "root", "body");
            host.place(cx, "guest", "tour.card", "root", "body");
        });
        let window = open(&app);
        assert_eq!(*created.borrow(), ["root", "guest", "own"]);
        assert_eq!(handles.borrow()["root"].views("body").len(), 1);
        assert_eq!(handles.borrow()["guest"].views("body").len(), 1);
        for _ in 0..2 {
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| {
                    window.refresh();
                    let _ = window.draw(cx);
                })
                .unwrap();
        }
        assert_eq!(*created.borrow(), ["root", "guest", "own"]);
        // A guest loaded before its host is refused without reserving the ID.
        let early = cx.new_app();
        early.update(yard_ui::init);
        early.update(|cx| {
            let guest = yard_shell::Extension::new(cx, "tour_extra").unwrap();
            guest.register(cx, "tour_extra.card", &[], |_, _, _, cx| {
                cx.new(|_| gpui::Empty).into()
            });
            guest.place(cx, "early", "tour_extra.card", "root", "body");
        });
        let _window = open(&early);
        (collect_lines(trace), collect_creation_parents(trace))
    });
    for fragment in [
        "extension-init: ERROR message=invalid extension name",
        "extension-init: ERROR message=extension tour is already initialized",
        concat!(
            "component-register: ERROR message=extension tour cannot register ",
            "component tour_extra.card",
        ),
        concat!(
            "component-register: ERROR message=extension tour_extra cannot ",
            "register component tour.card",
        ),
        "root-place: ERROR message=extension tour_extra cannot place component tour.card",
        "node-place: ERROR message=extension tour_extra cannot place component tour.card",
        "node-place: ERROR message=extension tour cannot place component tour_extra.card",
        "node-place: INFO message=the node ID is already in the tree component=tour_extra.card extension=tour_extra node=own",
        "node-place: INFO message=the node ID is already in the tree component=tour.card extension=tour node=guest",
        "node-place: INFO message=the parent is not in the tree component=tour_extra.card extension=tour_extra node=early",
        "INFO component-create component=tour_extra.card extension=tour_extra node=guest",
        "INFO component-create component=tour.card extension=tour node=own",
        "INFO shell-create root=none",
    ] {
        assert!(
            lines.iter().any(|line| line.contains(fragment)),
            "missing {fragment:?} in {lines:#?}"
        );
    }
    let root = " component=tour.card extension=tour node=root";
    let guest = " component=tour_extra.card extension=tour_extra node=guest";
    assert!(parents.contains(&(guest.into(), Some(root.into()))));
    assert!(parents.contains(&(
        " component=tour.card extension=tour node=own".into(),
        Some(guest.into())
    )));
}
