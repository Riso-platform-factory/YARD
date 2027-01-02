use gpui::{
    AppContext, InteractiveElement, IntoElement, ParentElement, SharedString, Styled,
    TestAppContext, px,
};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    fmt::Write as _,
    fs,
    path::PathBuf,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_log_capture::{Trace, TraceGroup};
use yard_shell as shell;

yard_log_capture::install_before_main!();

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-shell-item-slots-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn errors(trace: &Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| {
            record.target.starts_with("yard_shell") && record.level == log::Level::Error
        })
        .map(|record| record.message)
        .collect()
}

fn warnings(trace: &Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| {
            record.target.starts_with("yard_shell") && record.level == log::Level::Warn
        })
        .map(|record| record.message)
        .collect()
}

fn format_group(group: &TraceGroup) -> String {
    let mut text = group.name.clone();
    for (key, value) in &group.fields {
        write!(text, " {key}={}", value.trim_matches('"')).unwrap();
    }
    text
}

struct Marks {
    lines: usize,
    records: usize,
}

impl Marks {
    fn now(trace: &Trace) -> Self {
        Self {
            lines: trace.lines().len(),
            records: trace.records().len(),
        }
    }
}

fn lines_since(trace: &Trace, marks: &Marks) -> Vec<String> {
    let groups: BTreeMap<u64, String> = trace
        .groups()
        .into_iter()
        .map(|group| (group.id, format_group(&group)))
        .collect();
    let mut merged: Vec<(u64, String)> = Vec::new();
    for line in &trace.lines()[marks.lines..] {
        if !(line.target.starts_with("yard_shell") || line.target.starts_with("yard_layout"))
            || line.level == tracing::Level::TRACE
        {
            continue;
        }
        let group = line
            .group
            .and_then(|id| groups.get(&id))
            .map(String::as_str)
            .unwrap_or("none");
        let mut text = format!("{group}: {}", line.level);
        if !line.message.is_empty() {
            write!(text, " message={}", line.message).unwrap();
        }
        for (key, value) in &line.fields {
            write!(text, " {key}={}", value.trim_matches('"')).unwrap();
        }
        merged.push((line.order, text));
    }
    for record in &trace.records()[marks.records..] {
        if !record.target.starts_with("yard_shell") || record.level == log::Level::Trace {
            continue;
        }
        let level = match record.level {
            log::Level::Error => tracing::Level::ERROR,
            log::Level::Warn => tracing::Level::WARN,
            log::Level::Info => tracing::Level::INFO,
            log::Level::Debug => tracing::Level::DEBUG,
            log::Level::Trace => tracing::Level::TRACE,
        };
        let group = record
            .group
            .and_then(|id| groups.get(&id))
            .map(String::as_str)
            .unwrap_or("none");
        merged.push((
            record.order,
            format!("{group}: {level} message={}", record.message),
        ));
    }
    merged.sort_by_key(|(order, _)| *order);
    merged.into_iter().map(|(_, text)| text).collect()
}

fn span_stacks(trace: &Trace) -> Vec<Vec<String>> {
    let all = trace.groups();
    let by_id: BTreeMap<u64, &TraceGroup> = all.iter().map(|g| (g.id, g)).collect();
    all.iter()
        .filter(|group| group.target.starts_with("yard_shell"))
        .map(|group| {
            let mut stack = Vec::new();
            let mut cur = Some(group.id);
            while let Some(id) = cur {
                let Some(ancestor) = by_id.get(&id) else {
                    break;
                };
                stack.push(format_group(ancestor));
                cur = ancestor.parent;
            }
            stack.reverse();
            stack
        })
        .collect()
}

fn captured(cx: &mut TestAppContext, test: impl FnOnce(&mut TestAppContext, &Trace)) {
    yard_log_capture::capture_logs(|trace| test(cx, trace));
}

// The model an item slot is over: a list of names.
struct Names(Vec<SharedString>);

impl shell::Items for Names {
    fn items(&self) -> Vec<SharedString> {
        self.0.clone()
    }
}

// A second `Items` model, to check that a second declaration is refused
// whatever its model.
struct OtherNames;

impl shell::Items for OtherNames {
    fn items(&self) -> Vec<SharedString> {
        Vec::new()
    }
}

// A second model the giving component provides, so a copy's `context` can be
// checked for more than one type above the item slot.
struct Count(u32);

type Shown = Rc<RefCell<Vec<(String, Option<String>)>>>;

// The view each node or copy got, so a copy's view can be checked for being
// kept or dropped.
type Views = Rc<RefCell<BTreeMap<String, gpui::WeakEntity<Card>>>>;

// A card records its node and what `item` returns for it on every frame, and
// holds a count, so state can be given to a copy's view.
struct Card {
    node: String,
    count: u32,
    shown: Shown,
}

impl gpui::Render for Card {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl IntoElement {
        let key = shell::item(window, cx, &self.node).map(|key| key.to_string());
        let node = self.node.clone();
        let shown = self.shown.clone();
        gpui::div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full()
            .child(
                gpui::canvas(
                    move |_, _, _| shown.borrow_mut().push((node.clone(), key.clone())),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
    }
}

// A view that records its node and draws the nodes of one slot.
struct Container {
    node: String,
    slot: &'static str,
    slots: shell::Slots,
    shown: Shown,
}

impl gpui::Render for Container {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        let shown = self.shown.clone();
        gpui::div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                gpui::canvas(
                    move |_, _, _| shown.borrow_mut().push((node.clone(), None)),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .children(
                self.slots
                    .views(self.slot)
                    .into_iter()
                    .map(|view| gpui::div().flex_1().min_h_0().child(view)),
            )
    }
}

// Refresh before drawing so every view re-renders and records itself in
// `shown` again: `shown` then names every view in the tree, in draw order.
fn draw(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext, shown: &Shown) {
    shown.borrow_mut().clear();
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}

fn open_and_draw(app: &mut TestAppContext, shown: &Shown) -> gpui::WindowHandle<shell::Shell> {
    let window = {
        let __yard_open =
            app.update(|cx| cx.open_window(gpui::WindowOptions::default(), shell::new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        app.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        app.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    app.simulate_window_resize(window.into(), gpui::size(px(900.), px(600.)));
    window.update(app, |_, window, _| window.refresh()).unwrap();
    draw(window, app, shown);
    window
}

// Every node that was drawn, in draw order.
fn drawn(shown: &Shown) -> Vec<String> {
    shown
        .borrow()
        .iter()
        .map(|(node, _)| node.clone())
        .collect()
}

fn shown_pairs(entries: &[(&str, Option<&str>)]) -> Vec<(String, Option<String>)> {
    entries
        .iter()
        .map(|(node, key)| (node.to_string(), key.map(str::to_string)))
        .collect()
}

// True when `stack` holds each group of `chain` inside the one before it.
fn inside(stack: &[String], chain: &[&str]) -> bool {
    let mut from = 0;
    for group in chain {
        match stack[from..]
            .iter()
            .position(|label| label.starts_with(*group))
        {
            Some(at) => from += at + 1,
            None => return false,
        }
    }
    true
}

// The default tree: `root`, a tour.names that gives the `Names` model (and a
// `Count`), holds `row`, a yard.row node whose `children` slot is declared an
// item slot over `Names`; `name` is the slot's one template.
fn setup(app: &mut TestAppContext) -> (shell::Extension, shell::Extension, Views, Shown) {
    let shown = Shown::default();
    let views = Views::default();
    let (host, guest) = app.update(|cx| {
        yard_ui::init(cx);
        let host = shell::Extension::new(cx, "tour").unwrap();
        let guest = shell::Extension::new(cx, "guest").unwrap();
        let container_shown = shown.clone();
        host.register(
            cx,
            "tour.names",
            &["children"],
            move |node, slots, _, cx| {
                cx.new(|_| Container {
                    node: node.to_string(),
                    slot: "children",
                    slots,
                    shown: container_shown.clone(),
                })
                .into()
            },
        );
        host.provide::<Names>(cx, "tour.names", |_, cx| {
            cx.new(|_| Names(vec!["ada".into(), "bob".into(), "cy".into()]))
        });
        host.provide::<Count>(cx, "tour.names", |_, cx| cx.new(|_| Count(10)));
        let card_shown = shown.clone();
        let created = views.clone();
        host.register(cx, "tour.card", &[], move |node, _, _, cx| {
            let card = cx.new(|_| Card {
                node: node.to_string(),
                count: 0,
                shown: card_shown.clone(),
            });
            created
                .borrow_mut()
                .insert(node.to_string(), card.downgrade());
            card.into()
        });
        guest.register(cx, "guest.card", &["body"], |_, _, _, cx| {
            cx.new(|_| gpui::Empty).into()
        });
        host.place_root(cx, "root", "tour.names");
        host.place(cx, "row", "yard.row", "root", "children");
        host.item_slot::<Names>(cx, "row", "children");
        host.place(cx, "name", "tour.card", "row", "children");
        (host, guest)
    });
    (host, guest, views, shown)
}

// A yard.row whose `children` slot is an item slot shows one copy of its
// template for each item of the model above it, in the items' order, and each
// copy's `item` is its key.
#[gpui::test]
fn a_yard_row_item_slot_shows_one_copy_per_item_in_order_each_with_its_key(
    cx: &mut TestAppContext,
) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let (host, _guest, _views, shown) = setup(&mut app);
        let window = open_and_draw(&mut app, &shown);
        assert_eq!(
            *shown.borrow(),
            shown_pairs(&[
                ("root", None),
                ("name@ada", Some("ada")),
                ("name@bob", Some("bob")),
                ("name@cy", Some("cy")),
            ])
        );
        // `item` returns the copy's key; the template itself is not a copy.
        window
            .update(&mut app, |_, window, cx| {
                assert_eq!(
                    shell::item(window, cx, "name@ada"),
                    Some(SharedString::from("ada"))
                );
                assert!(shell::item(window, cx, "name").is_none());
            })
            .unwrap();
        // Each copy is one column of the row, in the items' order.
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
        let ada = visual
            .debug_bounds("CARD-name@ada")
            .expect("name@ada is drawn");
        let bob = visual
            .debug_bounds("CARD-name@bob")
            .expect("name@bob is drawn");
        let cy = visual
            .debug_bounds("CARD-name@cy")
            .expect("name@cy is drawn");
        assert!(ada.origin.x < bob.origin.x && bob.origin.x < cy.origin.x);
        // A second template makes its own copy of each item, in the items'
        // order and then the templates' order.
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.add(window, cx, "other", "tour.card", "row", "children");
            })
            .unwrap();
        draw(window, &mut app, &shown);
        assert_eq!(
            *shown.borrow(),
            shown_pairs(&[
                ("root", None),
                ("name@ada", Some("ada")),
                ("other@ada", Some("ada")),
                ("name@bob", Some("bob")),
                ("other@bob", Some("bob")),
                ("name@cy", Some("cy")),
                ("other@cy", Some("cy")),
            ])
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// A new key gets one copy of each shown template; a key that left has its
// copies' views dropped; a key that stayed keeps its copies and their state
// even when the order changes; and no item change records in the user layer.
#[gpui::test]
fn items_coming_and_going_make_and_drop_copies_while_reordering_keeps_them(
    cx: &mut TestAppContext,
) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let layout_path = temp.path().join("layout.json");
        fs::write(&layout_path, r#"{"version":1,"operations":[]}"#).unwrap();
        let mut app = cx.new_app();
        app.update(|cx| shell::set_layout_file(cx, layout_path.clone()));
        let (_host, _guest, views, shown) = setup(&mut app);
        let window = open_and_draw(&mut app, &shown);
        let names = window
            .update(&mut app, |_, window, cx| {
                shell::context::<Names>(window, cx, "name").unwrap()
            })
            .unwrap();
        let layout_on_disk = fs::read_to_string(&layout_path).unwrap();

        // A new key: one more copy, created inside `item-copy` inside
        // `items-changed`.
        app.update(|cx| {
            names.update(cx, |model, cx| {
                model.0.push("dee".into());
                cx.notify();
            });
        });
        draw(window, &mut app, &shown);
        assert_eq!(
            drawn(&shown),
            ["root", "name@ada", "name@bob", "name@cy", "name@dee"]
        );
        window
            .update(&mut app, |_, window, cx| {
                assert_eq!(
                    shell::item(window, cx, "name@dee"),
                    Some(SharedString::from("dee"))
                );
                assert_eq!(shell::user_layer_len(window, cx), 0);
            })
            .unwrap();
        app.executor()
            .advance_clock(std::time::Duration::from_millis(150));
        assert_eq!(
            fs::read_to_string(&layout_path).unwrap(),
            layout_on_disk,
            "items coming and going do not change the layout file"
        );
        {
            let stacks = span_stacks(trace);
            assert!(
                stacks.iter().any(|stack| {
                    inside(stack, &["items-changed", "item-copy", "component-create"])
                        && stack.last().is_some_and(|label| {
                            label.starts_with("component-create") && label.contains("name@dee")
                        })
                        && stack
                            .iter()
                            .any(|label| label.starts_with("item-copy") && label.contains("dee"))
                }),
                "the new key's copy is created inside item-copy inside items-changed: {stacks:#?}"
            );
        }

        // A key that left: its copy's view is dropped.
        let before = Marks::now(trace);
        app.update(|cx| {
            names.update(cx, |model, cx| {
                model.0.retain(|key| key.as_str() != "ada");
                cx.notify();
            });
        });
        draw(window, &mut app, &shown);
        assert_eq!(drawn(&shown), ["root", "name@bob", "name@cy", "name@dee"]);
        assert!(
            views
                .borrow()
                .get("name@ada")
                .and_then(|view| view.upgrade())
                .is_none(),
            "name@ada's view outlived its item"
        );
        {
            let lines = lines_since(trace, &before);
            assert!(
                lines.iter().any(|line| line.starts_with("items-changed")
                    && line.contains("DEBUG")
                    && line.contains("view dropped")
                    && line.contains("name@ada")),
                "the left key's copies are dropped inside items-changed: {lines:#?}"
            );
        }
        assert_eq!(
            window
                .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            0
        );
        app.executor()
            .advance_clock(std::time::Duration::from_millis(150));
        assert_eq!(
            fs::read_to_string(&layout_path).unwrap(),
            layout_on_disk,
            "items coming and going do not change the layout file"
        );

        // A reorder keeps the copies' views and their state.
        let bob = views
            .borrow()
            .get("name@bob")
            .and_then(|view| view.upgrade())
            .expect("name@bob has a view");
        let bob_id = bob.entity_id();
        app.update(|cx| bob.update(cx, |card, _| card.count = 42));
        let before = Marks::now(trace);
        app.update(|cx| {
            names.update(cx, |model, cx| {
                model.0 = vec!["cy".into(), "dee".into(), "bob".into()];
                cx.notify();
            });
        });
        draw(window, &mut app, &shown);
        assert_eq!(drawn(&shown), ["root", "name@cy", "name@dee", "name@bob"]);
        let bob_after = views
            .borrow()
            .get("name@bob")
            .and_then(|view| view.upgrade())
            .expect("name@bob has a view");
        assert_eq!(
            bob_after.entity_id(),
            bob_id,
            "name@bob's view was recreated"
        );
        assert_eq!(app.update(|cx| bob_after.read(cx).count), 42);
        {
            let lines = lines_since(trace, &before);
            assert!(
                !lines
                    .iter()
                    .any(|line| line.contains("view dropped") && line.contains("name@")),
                "no copy is dropped on a reorder: {lines:#?}"
            );
        }
        assert_eq!(
            window
                .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            0
        );
        app.executor()
            .advance_clock(std::time::Duration::from_millis(150));
        assert_eq!(
            fs::read_to_string(&layout_path).unwrap(),
            layout_on_disk,
            "items coming and going do not change the layout file"
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// Hiding a template hides every copy of it; removing it drops the copies'
// views. Both are ordinary operations on the template: they are recorded.
#[gpui::test]
fn hiding_a_template_hides_every_copy_and_removing_it_removes_them(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let (host, _guest, views, shown) = setup(&mut app);
        let window = open_and_draw(&mut app, &shown);
        window
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "name", true)
            })
            .unwrap();
        draw(window, &mut app, &shown);
        assert_eq!(drawn(&shown), ["root"]);
        assert!(
            window
                .update(&mut app, |_, window, cx| shell::is_hidden(
                    window, cx, "name"
                ))
                .unwrap()
        );
        window
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "name", false)
            })
            .unwrap();
        draw(window, &mut app, &shown);
        assert_eq!(
            *shown.borrow(),
            shown_pairs(&[
                ("root", None),
                ("name@ada", Some("ada")),
                ("name@bob", Some("bob")),
                ("name@cy", Some("cy")),
            ])
        );
        let before = Marks::now(trace);
        window
            .update(&mut app, |_, window, cx| host.remove(window, cx, "name"))
            .unwrap();
        draw(window, &mut app, &shown);
        assert_eq!(drawn(&shown), ["root"]);
        for copy in ["name@ada", "name@bob", "name@cy"] {
            assert!(
                views
                    .borrow()
                    .get(copy)
                    .and_then(|view| view.upgrade())
                    .is_none(),
                "{copy}'s view outlived its template"
            );
        }
        let lines = lines_since(trace, &before);
        for copy in ["name@ada", "name@bob", "name@cy"] {
            assert!(
                lines
                    .iter()
                    .any(|line| line.contains("view dropped") && line.contains(copy)),
                "missing `view dropped` for {copy} in {lines:#?}"
            );
        }
        assert_eq!(
            window
                .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            3
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// A copy has the ID `<template>@<key>` and is not a node of the tree: an
// operation that names it is refused with an INFO. An ID with `@` that is
// not `<slug>@<slug>` is an invalid ID, not a copy.
#[gpui::test]
fn an_operation_that_names_a_copy_is_refused_with_the_info(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let (host, guest, _views, shown) = setup(&mut app);
        let window = open_and_draw(&mut app, &shown);
        let before = Marks::now(trace);
        window
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "name@ada", true);
                guest.remove(window, cx, "name@ada");
                host.move_node(window, cx, "name@ada", "root", "children", 0);
                host.set_hidden(window, cx, "name@Ada", true);
                host.remove(window, cx, "name@ada@x");
            })
            .unwrap();
        draw(window, &mut app, &shown);
        // Every copy is still there, and nothing was recorded.
        assert_eq!(drawn(&shown), ["root", "name@ada", "name@bob", "name@cy"]);
        assert_eq!(
            window
                .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            0
        );
        let lines = lines_since(trace, &before);
        for (op, extension) in [("hide", "tour"), ("remove", "guest"), ("move", "tour")] {
            let group = format!("layout-op extension={extension} node=name@ada op={op}: INFO");
            assert!(
                lines.iter().any(|line| line.starts_with(&group)
                    && line.contains("name@ada is a copy of an item slot")),
                "missing the refused {op} in {lines:#?}"
            );
        }
        // `name@Ada` and `name@ada@x` are not `<slug>@<slug>`: each gets an
        // invalid-ID ERROR, and neither is called a copy.
        for bad in ["name@Ada", "name@ada@x"] {
            assert!(
                !lines
                    .iter()
                    .any(|line| line.contains(&format!("{bad} is a copy"))),
                "{bad} is not a copy: {lines:#?}"
            );
        }
        let errors = errors(trace);
        assert_eq!(errors.len(), 2, "{errors:?}");
        for bad in ["name@Ada", "name@ada@x"] {
            assert!(
                errors
                    .iter()
                    .any(|message| message.contains("invalid") && message.contains(bad)),
                "missing the invalid-ID ERROR for {bad} in {errors:?}"
            );
        }
    });
}

// An item slot whose model is found nowhere shows nothing and warns once.
#[gpui::test]
fn an_item_slot_with_no_model_shows_nothing_and_warns_once(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let shown = Shown::default();
        app.update(|cx| {
            yard_ui::init(cx);
            let host = shell::Extension::new(cx, "tour").unwrap();
            let card_shown = shown.clone();
            host.register(cx, "tour.card", &[], move |node, _, _, cx| {
                cx.new(|_| Card {
                    node: node.to_string(),
                    count: 0,
                    shown: card_shown.clone(),
                })
                .into()
            });
            host.place_root(cx, "root", "yard.row");
            host.item_slot::<Names>(cx, "root", "children");
            host.place(cx, "name", "tour.card", "root", "children");
        });
        let window = open_and_draw(&mut app, &shown);
        assert!(shown.borrow().is_empty(), "{:?}", *shown.borrow());
        assert!(
            window
                .update(&mut app, |_, window, cx| shell::item(
                    window, cx, "name@ada"
                ))
                .unwrap()
                .is_none()
        );
        // A second frame still warns nothing more: the WARN is logged once.
        draw(window, &mut app, &shown);
        let warnings = warnings(trace);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(
            warnings[0].contains("model"),
            "the one WARN is the missing-model one: {warnings:?}"
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// `context` from a copy finds the models above its item slot, as from the
// template.
#[gpui::test]
fn a_copys_context_finds_the_models_above_its_item_slot(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let (_host, _guest, _views, shown) = setup(&mut app);
        let window = open_and_draw(&mut app, &shown);
        let (copy_names, template_names, row_names, copy_count) = window
            .update(&mut app, |_, window, cx| {
                (
                    shell::context::<Names>(window, cx, "name@ada").unwrap(),
                    shell::context::<Names>(window, cx, "name").unwrap(),
                    shell::context::<Names>(window, cx, "row").unwrap(),
                    shell::context::<Count>(window, cx, "name@ada").unwrap(),
                )
            })
            .unwrap();
        // The same model the item slot reads: `root`'s.
        assert_eq!(copy_names.entity_id(), template_names.entity_id());
        assert_eq!(copy_names.entity_id(), row_names.entity_id());
        // Any model type above the item slot, for every copy.
        assert_eq!(app.update(|cx| copy_count.read(cx).0), 10);
        let bob_names = window
            .update(&mut app, |_, window, cx| {
                shell::context::<Names>(window, cx, "name@bob").unwrap()
            })
            .unwrap();
        assert_eq!(bob_names.entity_id(), copy_names.entity_id());
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// `item_slot` is refused with an ERROR for an invalid node ID or slot name,
// a node that is not in the tree or that another extension placed, a slot the
// node's component does not declare (checked when the component registers if
// it has not yet), or a second declaration for the same node and slot.
#[gpui::test]
fn the_declaration_refusals_each_log_an_error(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let (host, guest, _views, shown) = setup(&mut app);
        app.update(|cx| {
            host.item_slot::<Names>(cx, "bad node", "children");
            host.item_slot::<Names>(cx, "row", "bad slot");
            host.item_slot::<Names>(cx, "missing", "children");
            // `theirs` is in the tree but was placed by `guest`.
            guest.place(cx, "theirs", "guest.card", "root", "children");
            host.item_slot::<Names>(cx, "theirs", "body");
            // `yard.row` is registered and declares no slot `nope`.
            host.item_slot::<Names>(cx, "row", "nope");
            // `row.children` is already an item slot over `Names`, from the
            // setup: a second declaration, with any model, is refused.
            host.item_slot::<Names>(cx, "row", "children");
            host.item_slot::<OtherNames>(cx, "row", "children");
            // `frame`'s `nope` is declared before `tour.frame` registers and
            // dropped at it; its `content` stands and works.
            host.place(cx, "frame", "tour.frame", "root", "children");
            host.item_slot::<Names>(cx, "frame", "nope");
            host.item_slot::<Names>(cx, "frame", "content");
            let frame_shown = shown.clone();
            host.register(cx, "tour.frame", &["content"], move |node, slots, _, cx| {
                cx.new(|_| Container {
                    node: node.to_string(),
                    slot: "content",
                    slots,
                    shown: frame_shown.clone(),
                })
                .into()
            });
            host.item_slot::<Names>(cx, "frame", "pocket");
            host.item_slot::<Names>(cx, "frame", "content");
            host.place(cx, "other", "tour.card", "frame", "content");
        });
        let _window = open_and_draw(&mut app, &shown);
        // The declarations that stand still work: `frame.content` is an item
        // slot, and `other` is its template.
        assert_eq!(
            *shown.borrow(),
            shown_pairs(&[
                ("root", None),
                ("name@ada", Some("ada")),
                ("name@bob", Some("bob")),
                ("name@cy", Some("cy")),
                ("frame", None),
                ("other@ada", Some("ada")),
                ("other@bob", Some("bob")),
                ("other@cy", Some("cy")),
            ])
        );
        let errors = errors(trace);
        assert_eq!(errors.len(), 10, "{errors:?}");
        // Each refusal is an ERROR inside its own `item-slot-declare` group.
        let lines = lines_since(
            trace,
            &Marks {
                lines: 0,
                records: 0,
            },
        );
        for (node, slot, count) in [
            ("bad node", "children", 1),
            ("row", "bad slot", 1),
            ("missing", "children", 1),
            ("theirs", "body", 1),
            ("row", "nope", 1),
            ("row", "children", 2),
            ("frame", "nope", 1),
            ("frame", "pocket", 1),
            ("frame", "content", 1),
        ] {
            let group = format!("node={node} slot={slot}: ERROR");
            assert_eq!(
                lines
                    .iter()
                    .filter(|line| line.starts_with("item-slot-declare ") && line.contains(&group))
                    .count(),
                count,
                "the refused {node}.{slot} inside its group: {lines:#?}"
            );
        }
    });
}

// The declaration names one node, as Zed's pane is one instance: `row`'s
// `children` slot repeats its templates, and another `yard.row` node shows
// its nodes once, as before.
#[gpui::test]
fn a_declaration_on_one_yard_row_leaves_another_yard_row_unchanged(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let (host, _guest, _views, shown) = setup(&mut app);
        app.update(|cx| {
            host.place(cx, "other_row", "yard.row", "root", "children");
            host.place(cx, "plain", "tour.card", "other_row", "children");
        });
        let window = open_and_draw(&mut app, &shown);
        assert_eq!(
            *shown.borrow(),
            shown_pairs(&[
                ("root", None),
                ("name@ada", Some("ada")),
                ("name@bob", Some("bob")),
                ("name@cy", Some("cy")),
                ("plain", None),
            ])
        );
        window
            .update(&mut app, |_, window, cx| {
                assert!(shell::item(window, cx, "plain@ada").is_none());
                assert!(shell::item(window, cx, "plain").is_none());
            })
            .unwrap();
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// `yard::ToggleZoom` and `yard::Hide` on a focused copy are refused with the
// INFO, and so is `Extension::set_zoomed` naming one: a copy is not a node
// of the tree, and the layout's operations do not apply to it.
#[gpui::test]
fn zooming_or_hiding_a_focused_copy_is_refused_with_the_info(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let (host, _guest, _views, shown) = setup(&mut app);
        let window = open_and_draw(&mut app, &shown);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
        let card = visual
            .debug_bounds("CARD-name@ada")
            .expect("name@ada's card draws");
        visual.simulate_click(card.center(), gpui::Modifiers::default());
        draw(window, &mut app, &shown);
        assert_eq!(
            visual
                .update(|window, cx| {
                    shell::focused_node(window, cx).map(|node| node.to_string())
                })
                .as_deref(),
            Some("name@ada")
        );
        let before = Marks::now(trace);
        visual.dispatch_action(shell::ToggleZoom);
        assert!(
            lines_since(trace, &before).iter().any(|line| {
                line.contains(": INFO") && line.contains("name@ada is a copy of an item slot")
            }),
            "missing the refused ToggleZoom's INFO: {:#?}",
            lines_since(trace, &before)
        );
        // The Hide action runs the `hide` operation, so its INFO is inside
        // `layout-op`.
        let before = Marks::now(trace);
        visual.dispatch_action(shell::Hide);
        assert!(
            lines_since(trace, &before).iter().any(|line| {
                line.starts_with("layout-op extension=yard node=name@ada op=hide: INFO")
                    && line.contains("name@ada is a copy of an item slot")
            }),
            "missing the refused Hide's INFO: {:#?}",
            lines_since(trace, &before)
        );
        let before = Marks::now(trace);
        visual.update(|window, cx| host.set_zoomed(window, cx, "name@ada"));
        assert!(
            lines_since(trace, &before).iter().any(|line| {
                line.contains(": INFO") && line.contains("name@ada is a copy of an item slot")
            }),
            "missing the refused set_zoomed's INFO: {:#?}",
            lines_since(trace, &before)
        );
        draw(window, &mut app, &shown);
        // Nothing changed: no zoom, no hide, nothing recorded, and the copy
        // still has the focus.
        assert!(
            visual
                .update(|window, cx| shell::zoomed(window, cx))
                .is_none()
        );
        assert!(!visual.update(|window, cx| shell::is_hidden(window, cx, "name")));
        assert_eq!(drawn(&shown), ["root", "name@ada", "name@bob", "name@cy"]);
        assert_eq!(
            visual
                .update(|window, cx| {
                    shell::focused_node(window, cx).map(|node| node.to_string())
                })
                .as_deref(),
            Some("name@ada")
        );
        assert_eq!(
            visual.update(|window, cx| shell::user_layer_len(window, cx)),
            0
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// A copy's tab in a `yard.tabs` item slot has no close button, as a required
// node's does not, and a middle click on it changes nothing.
#[gpui::test]
fn a_copys_tab_has_no_close_button(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let (host, _guest, views, shown) = setup(&mut app);
        app.update(|cx| {
            host.place(cx, "tabs", "yard.tabs", "root", "children");
            host.item_slot::<Names>(cx, "tabs", "children");
            host.place(cx, "tab_card", "tour.card", "tabs", "children");
            host.place(cx, "plain_tabs", "yard.tabs", "root", "children");
            host.place(cx, "pin", "tour.card", "plain_tabs", "children");
        });
        let window = open_and_draw(&mut app, &shown);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
        assert_eq!(
            visual
                .update(|window, cx| {
                    shell::selected_tab(window, cx, "tabs").map(|node| node.to_string())
                })
                .as_deref(),
            Some("tab_card@ada")
        );
        assert!(visual.debug_bounds("TAB-tab_card@ada").is_some());
        assert!(
            visual.debug_bounds("CLOSE-pin").is_some(),
            "a plain tab's close button draws"
        );
        assert!(
            visual.debug_bounds("CLOSE-tab_card@ada").is_none(),
            "a copy's tab has no close button"
        );
        // A middle click on a copy's tab changes nothing.
        let tab = visual
            .debug_bounds("TAB-tab_card@ada")
            .expect("the copy's tab draws")
            .center();
        visual.simulate_mouse_down(tab, gpui::MouseButton::Middle, gpui::Modifiers::default());
        visual.simulate_mouse_up(tab, gpui::MouseButton::Middle, gpui::Modifiers::default());
        draw(window, &mut app, &shown);
        assert!(
            visual.debug_bounds("TAB-tab_card@ada").is_some(),
            "the copy's tab stays"
        );
        assert!(
            views
                .borrow()
                .get("tab_card@ada")
                .and_then(|view| view.upgrade())
                .is_some(),
            "the copy's view is not dropped"
        );
        assert_eq!(
            visual
                .update(|window, cx| {
                    shell::selected_tab(window, cx, "tabs").map(|node| node.to_string())
                })
                .as_deref(),
            Some("tab_card@ada"),
            "the selection does not change"
        );
        assert_eq!(
            visual.update(|window, cx| shell::user_layer_len(window, cx)),
            0
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}
