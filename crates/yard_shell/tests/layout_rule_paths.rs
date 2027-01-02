//! Table test comparing live extension operations against saved-layer replay.

use gpui::{
    AnyWindowHandle, AppContext as _, Context, IntoElement, Render, Styled, TestAppContext, Window,
    WindowHandle, WindowOptions, px, size,
};
use serde_json::{Value, json};
use std::{cell::RefCell, rc::Rc};
use yard_layout::Position;
use yard_shell::{self as shell, Bars, Extension, Items, Origin, Region, Shell};
use yard_test::capture_trace;

yard_test::install_before_main!();

struct Project;

struct Names;

impl Items for Names {
    fn items(&self) -> Vec<gpui::SharedString> {
        vec!["one".into(), "two".into()]
    }
}

struct Card;

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui::div().size_full()
    }
}

type TreeSnapshot = Vec<(
    String,
    usize,
    Option<String>,
    String,
    String,
    Value,
    bool,
    Origin,
)>;

fn snapshot(window: &Window, cx: &gpui::App) -> TreeSnapshot {
    shell::inspect(window, cx)
        .into_iter()
        .map(|node| {
            (
                node.id.to_string(),
                node.depth,
                node.slot.map(|slot| slot.to_string()),
                node.component.to_string(),
                node.extension.to_string(),
                node.props,
                node.hidden,
                node.origin,
            )
        })
        .collect()
}

fn open_and_draw(app: &mut TestAppContext) -> WindowHandle<Shell> {
    let open = app.update(|cx| cx.open_window(WindowOptions::default(), shell::new_shell));
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    app.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(open.await);
        })
        .detach();
    });
    app.run_until_parked();
    let window = slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap();
    app.simulate_window_resize(window.into(), size(px(1200.), px(800.)));
    AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    app.run_until_parked();
    window
}

#[derive(Clone, Copy)]
enum Actor {
    Alpha,
    Beta,
    Yard,
}

#[derive(Clone)]
enum Op {
    Add {
        node: &'static str,
        component: &'static str,
        parent: &'static str,
        slot: &'static str,
        at: Position,
    },
    Move {
        node: &'static str,
        parent: &'static str,
        slot: &'static str,
        at: Position,
    },
    Remove {
        node: &'static str,
    },
    SetHidden {
        node: &'static str,
        hidden: bool,
    },
    SetProps {
        node: &'static str,
        props: Value,
    },
}

#[derive(Clone)]
struct Row {
    name: &'static str,
    without_status_bar: bool,
    actor: Actor,
    op: Op,
    allowed: bool,
    expected_reason: Option<&'static str>,
}

fn position_fields(at: &Position, map: &mut serde_json::Map<String, Value>) {
    match at {
        Position::Last => {}
        Position::First => {
            map.insert("first".into(), Value::Bool(true));
        }
        Position::Index(index) => {
            map.insert("index".into(), json!(index));
        }
        Position::Before(id) => {
            map.insert("before".into(), json!(id.as_str()));
        }
        Position::After(id) => {
            map.insert("after".into(), json!(id.as_str()));
        }
    }
}

fn op_to_json(actor: Actor, op: &Op) -> Value {
    let mut map = serde_json::Map::new();
    match op {
        Op::Add {
            node,
            component,
            parent,
            slot,
            at,
        } => {
            let ext = match actor {
                Actor::Alpha => "alpha",
                Actor::Beta => "beta",
                Actor::Yard => "yard",
            };
            map.insert("op".into(), json!("add"));
            map.insert("node".into(), json!(node));
            map.insert("component".into(), json!(component));
            map.insert("extension".into(), json!(ext));
            map.insert("parent".into(), json!(parent));
            map.insert("slot".into(), json!(slot));
            position_fields(at, &mut map);
        }
        Op::Move {
            node,
            parent,
            slot,
            at,
        } => {
            map.insert("op".into(), json!("move"));
            map.insert("node".into(), json!(node));
            map.insert("parent".into(), json!(parent));
            map.insert("slot".into(), json!(slot));
            position_fields(at, &mut map);
        }
        Op::Remove { node } => {
            map.insert("op".into(), json!("remove"));
            map.insert("node".into(), json!(node));
        }
        Op::SetHidden { node, hidden } => {
            map.insert("op".into(), json!(if *hidden { "hide" } else { "show" }));
            map.insert("node".into(), json!(node));
        }
        Op::SetProps { node, props } => {
            map.insert("op".into(), json!("props"));
            map.insert("node".into(), json!(node));
            map.insert("props".into(), props.clone());
        }
    }
    Value::Object(map)
}

fn setup_extensions(app: &mut TestAppContext, without_status_bar: bool) -> (Extension, Extension) {
    app.update(|cx| {
        yard_ui::init(cx);
        if without_status_bar {
            shell::configure_bars(cx, Bars::default().without(Region::StatusBar));
        } else {
            shell::configure_bars(cx, Bars::default());
        }
        let alpha = Extension::new(cx, "alpha").unwrap();
        let beta = Extension::new(cx, "beta").unwrap();
        for (ext, component) in [
            (&alpha, "alpha.card"),
            (&alpha, "alpha.giver"),
            (&alpha, "alpha.needs"),
            (&alpha, "alpha.single"),
            (&alpha, "alpha.req"),
            (&beta, "beta.card"),
        ] {
            ext.register(cx, component, &["body"], |_, _, _, cx| {
                cx.new(|_| Card).into()
            });
        }
        alpha.provide::<Project>(cx, "alpha.giver", |_, cx| cx.new(|_| Project));
        alpha.require_context::<Project>(cx, "alpha.needs");
        alpha.slot_for_one(cx, "alpha.single", "body");
        alpha.require(cx, "alpha.req");
        let names = cx.new(|_| Names);
        alpha.provide_window(cx, names);

        alpha.place_root(cx, "root", "yard.row");
        alpha.place(cx, "provider", "alpha.giver", "root", "children");
        alpha.place(cx, "tabs", "yard.tabs", "provider", "body");
        alpha.place(cx, "a", "alpha.card", "tabs", "children");
        alpha.place(cx, "needs", "alpha.needs", "tabs", "children");
        alpha.place(cx, "plain", "alpha.card", "root", "children");
        alpha.place(cx, "req_holder", "alpha.card", "plain", "body");
        alpha.place(cx, "req_node", "alpha.req", "req_holder", "body");
        alpha.place(cx, "single_box", "alpha.single", "root", "children");
        alpha.place(cx, "only", "alpha.card", "single_box", "body");
        alpha.place(cx, "items_box", "yard.row", "root", "children");
        alpha.item_slot::<Names>(cx, "items_box", "children");
        alpha.place(cx, "tpl", "alpha.card", "items_box", "children");
        alpha.place(cx, "sibling", "alpha.card", "root", "children");
        (alpha, beta)
    })
}

fn run_live_op(
    window: WindowHandle<Shell>,
    app: &mut TestAppContext,
    alpha: &Extension,
    beta: &Extension,
    actor: Actor,
    op: &Op,
) {
    let ext = match actor {
        Actor::Alpha | Actor::Yard => alpha,
        Actor::Beta => beta,
    };
    AnyWindowHandle::from(window)
        .update(app, |_, window, cx| match op {
            Op::Add {
                node,
                component,
                parent,
                slot,
                at,
            } => ext.add_at(window, cx, node, component, parent, slot, at.clone()),
            Op::Move {
                node,
                parent,
                slot,
                at,
            } => ext.move_to(window, cx, node, parent, slot, at.clone()),
            Op::Remove { node } => ext.remove(window, cx, node),
            Op::SetHidden { node, hidden } => ext.set_hidden(window, cx, node, *hidden),
            Op::SetProps { node, props } => ext.set_props(window, cx, node, props.clone()),
        })
        .unwrap();
    app.run_until_parked();
}

struct PathResult {
    accepted: bool,
    tree: TreeSnapshot,
    user_layer_len: usize,
    sibling_hidden: bool,
    reason: Option<String>,
}

fn run_live_row(cx: &mut TestAppContext, row: &Row) -> PathResult {
    capture_trace(|trace| {
        let mut app = cx.new_app();
        let (alpha, beta) = setup_extensions(&mut app, row.without_status_bar);
        let window = open_and_draw(&mut app);
        let before_tree = AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| snapshot(window, cx))
            .unwrap();
        let before_lines = trace.lines().len();

        run_live_op(window, &mut app, &alpha, &beta, row.actor, &row.op);

        let lines = trace.lines();
        let infos: Vec<_> = lines[before_lines..]
            .iter()
            .filter(|line| line.level == tracing::Level::INFO)
            .collect();
        let reason = infos.first().map(|line| {
            line.fields
                .get("reason")
                .cloned()
                .unwrap_or_else(|| line.message.clone())
        });
        let accepted_len = AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
            .unwrap();
        let accepted = accepted_len == 1;
        if !accepted {
            assert_eq!(
                AnyWindowHandle::from(window)
                    .update(&mut app, |_, window, cx| snapshot(window, cx))
                    .unwrap(),
                before_tree,
                "live refusal must not change tree for {}",
                row.name
            );
        }

        // Apply the same trailing operation that the replay file carries.
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                alpha.set_hidden(window, cx, "sibling", true);
            })
            .unwrap();
        app.run_until_parked();

        PathResult {
            accepted,
            tree: AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| snapshot(window, cx))
                .unwrap(),
            user_layer_len: AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            sibling_hidden: AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| {
                    shell::is_hidden(window, cx, "sibling")
                })
                .unwrap(),
            reason,
        }
    })
}

fn op_uses_copy_id(op: &Op) -> bool {
    let is_copy = |s: &str| s.contains('@');
    let at_copy = |at: &Position| match at {
        Position::Before(id) | Position::After(id) => is_copy(id.as_str()),
        _ => false,
    };
    match op {
        Op::Add {
            node, parent, at, ..
        } => is_copy(node) || is_copy(parent) || at_copy(at),
        Op::Move {
            node, parent, at, ..
        } => is_copy(node) || is_copy(parent) || at_copy(at),
        Op::Remove { node } | Op::SetHidden { node, .. } | Op::SetProps { node, .. } => {
            is_copy(node)
        }
    }
}

fn run_replay_row(cx: &mut TestAppContext, row: &Row) -> PathResult {
    // `yard_layout::decode` rejects copy IDs (`template@key`) in `layout.json`
    // because `@` is not a slug character, so copy-id replay goes through
    // `named_layout` (which reaches `apply_replayed_operation` -> `shell_rule_error`).
    if op_uses_copy_id(&row.op) {
        return run_named_replay_row(cx, row);
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("layout.json");
    let content = json!({
        "version": 1,
        "operations": [
            op_to_json(row.actor, &row.op),
            { "op": "hide", "node": "sibling" }
        ]
    });
    std::fs::write(&path, serde_json::to_vec(&content).unwrap()).unwrap();

    capture_trace(|trace| {
        let mut app = cx.new_app();
        app.update(|cx| shell::set_layout_file(cx, path.clone()));
        let (_alpha, _beta) = setup_extensions(&mut app, row.without_status_bar);
        let window = open_and_draw(&mut app);

        let lines = trace.lines();
        let skipped: Vec<_> = lines
            .iter()
            .filter(|line| line.level == tracing::Level::INFO && line.message == "skipped")
            .collect();
        let reason = skipped
            .first()
            .and_then(|line| line.fields.get("reason").cloned());
        let (user_layer_len, sibling_hidden, tree) = AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                (
                    shell::user_layer_len(window, cx),
                    shell::is_hidden(window, cx, "sibling"),
                    snapshot(window, cx),
                )
            })
            .unwrap();
        let accepted = user_layer_len == 2;
        assert!(
            sibling_hidden,
            "replay must still apply trailing hide after {} (skipped={skipped:?})",
            row.name
        );

        PathResult {
            accepted,
            tree,
            user_layer_len,
            sibling_hidden,
            reason,
        }
    })
}

fn run_named_replay_row(cx: &mut TestAppContext, row: &Row) -> PathResult {
    capture_trace(|trace| {
        let mut app = cx.new_app();
        let (alpha, beta) = setup_extensions(&mut app, row.without_status_bar);
        let ext = match row.actor {
            Actor::Alpha | Actor::Yard => &alpha,
            Actor::Beta => &beta,
        };
        let op = row.op.clone();
        app.update(|cx| {
            ext.named_layout(cx, "alpha.replay", move |layout| {
                match &op {
                    Op::Add {
                        node,
                        component,
                        parent,
                        slot,
                        at,
                    } => {
                        if let Position::Last = at {
                            layout.add(node, component, parent, slot);
                        } else {
                            panic!("unexpected position on named replay add");
                        }
                    }
                    Op::Move {
                        node,
                        parent,
                        slot,
                        at,
                    } => {
                        let index = match at {
                            Position::Last | Position::First => 0,
                            Position::Index(index) => *index,
                            Position::Before(_) | Position::After(_) => {
                                panic!("NamedLayout does not support Before/After anchors")
                            }
                        };
                        layout.move_node(node, parent, slot, index);
                    }
                    Op::Remove { node } => layout.remove(node),
                    Op::SetHidden { node, hidden } => layout.set_hidden(node, *hidden),
                    Op::SetProps { node, props } => layout.set_props(node, props.clone()),
                }
                layout.set_hidden("sibling", true);
            });
        });
        let window = open_and_draw(&mut app);
        let before_lines = trace.lines().len();
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                ext.show_layout(window, cx, "alpha.replay");
            })
            .unwrap();
        app.run_until_parked();

        let lines = trace.lines();
        let skipped: Vec<_> = lines[before_lines..]
            .iter()
            .filter(|line| line.level == tracing::Level::INFO && line.message == "skipped")
            .collect();
        let reason = skipped
            .first()
            .and_then(|line| line.fields.get("reason").cloned());
        let (sibling_hidden, tree) = AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                (
                    shell::is_hidden(window, cx, "sibling"),
                    snapshot(window, cx),
                )
            })
            .unwrap();
        assert!(
            sibling_hidden,
            "named replay must still apply trailing hide after {} (skipped={skipped:?})",
            row.name
        );
        // Named layout ops become part of the new default, not the user layer,
        // so mirror the expected user_layer_len from whether the op was skipped.
        let accepted = reason.is_none();
        let user_layer_len = if accepted { 2 } else { 1 };

        PathResult {
            accepted,
            tree,
            user_layer_len,
            sibling_hidden,
            reason,
        }
    })
}

fn check_row(cx: &mut TestAppContext, row: &Row, check_wording_parity: bool) {
    let live = run_live_row(cx, row);
    let replay = run_replay_row(cx, row);

    assert_eq!(
        live.accepted, row.allowed,
        "{}: live accepted={} expected={}; reason={:?}",
        row.name, live.accepted, row.allowed, live.reason
    );
    assert_eq!(
        replay.accepted, row.allowed,
        "{}: replay accepted={} expected={}; reason={:?}",
        row.name, replay.accepted, row.allowed, replay.reason
    );
    assert!(live.sibling_hidden, "{}: live trailing hide", row.name);
    assert!(replay.sibling_hidden, "{}: replay trailing hide", row.name);
    assert_eq!(
        live.user_layer_len, replay.user_layer_len,
        "{}: user_layer_len live={} replay={}",
        row.name, live.user_layer_len, replay.user_layer_len
    );
    // When hiding the template itself (`tpl`), live already ran `sync_items`
    // before the hide so its copies remain as hidden nodes; replay runs
    // `sync_items` after the hide so it does not create copies for `tpl`.
    let hide_template = matches!(
        &row.op,
        Op::SetHidden {
            node: "tpl",
            hidden: true,
        }
    );
    let project = |tree: &TreeSnapshot| {
        tree.iter()
            .filter(|(_, _, _, _, _, _, _, origin)| {
                !hide_template || !matches!(origin, Origin::Copy(_))
            })
            .map(|(id, depth, slot, comp, ext, props, hidden, _)| {
                (
                    id.clone(),
                    *depth,
                    slot.clone(),
                    comp.clone(),
                    ext.clone(),
                    props.clone(),
                    *hidden,
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        project(&live.tree),
        project(&replay.tree),
        "{}: tree differs between live and replay",
        row.name
    );
    if !op_uses_copy_id(&row.op) && !hide_template {
        assert_eq!(
            live.tree, replay.tree,
            "{}: tree origins differ between live and replay",
            row.name
        );
    }

    if let Some(expected) = row.expected_reason {
        let live_reason = live.reason.as_deref().unwrap_or("");
        assert!(
            live_reason.contains(expected),
            "{}: live reason {live_reason:?} does not contain {expected:?}",
            row.name
        );
        if check_wording_parity {
            assert_eq!(
                live.reason, replay.reason,
                "{}: live reason {:?} != replay reason {:?}",
                row.name, live.reason, replay.reason
            );
        } else {
            let replay_reason = replay.reason.as_deref().unwrap_or("");
            assert!(
                !replay_reason.is_empty(),
                "{}: replay must log a skip reason",
                row.name
            );
        }
    } else {
        assert!(
            live.reason.is_none(),
            "{}: unexpected live refusal {:?}",
            row.name,
            live.reason
        );
        assert!(
            replay.reason.is_none(),
            "{}: unexpected replay refusal {:?}",
            row.name,
            replay.reason
        );
    }
}

fn non_root_rows() -> Vec<Row> {
    vec![
        // Copy of an item slot as node, parent, and relative anchor (+ allowed counterparts).
        Row {
            name: "copy as hide node (refused)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::SetHidden {
                node: "tpl@one",
                hidden: true,
            },
            allowed: false,
            expected_reason: Some("copy of an item slot"),
        },
        Row {
            name: "copy as remove node (refused)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Remove { node: "tpl@one" },
            allowed: false,
            expected_reason: Some("copy of an item slot"),
        },
        Row {
            name: "copy as add parent (refused)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Add {
                node: "fresh",
                component: "alpha.card",
                parent: "tpl@one",
                slot: "body",
                at: Position::Last,
            },
            allowed: false,
            expected_reason: Some("copy of an item slot"),
        },
        Row {
            name: "copy as move parent (refused)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Move {
                node: "a",
                parent: "tpl@one",
                slot: "body",
                at: Position::Last,
            },
            allowed: false,
            expected_reason: Some("copy of an item slot"),
        },
        Row {
            name: "template node as hide target (allowed)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::SetHidden {
                node: "tpl",
                hidden: true,
            },
            allowed: true,
            expected_reason: None,
        },
        Row {
            name: "normal container as add parent (allowed)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Add {
                node: "fresh",
                component: "alpha.card",
                parent: "plain",
                slot: "body",
                at: Position::Last,
            },
            allowed: true,
            expected_reason: None,
        },
        // Bar as parent (+ allowed counterpart).
        Row {
            name: "add into title_bar (refused)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Add {
                node: "fresh",
                component: "alpha.card",
                parent: "title_bar",
                slot: "left",
                at: Position::Last,
            },
            allowed: false,
            expected_reason: Some("the bars take only items"),
        },
        Row {
            name: "move into status_bar (refused)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Move {
                node: "a",
                parent: "status_bar",
                slot: "right",
                at: Position::Last,
            },
            allowed: false,
            expected_reason: Some("the bars take only items"),
        },
        Row {
            name: "move into root.children (allowed)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Move {
                node: "a",
                parent: "root",
                slot: "children",
                at: Position::Last,
            },
            allowed: true,
            expected_reason: None,
        },
        // Region left out (status_bar hits bar rule first today on both paths).
        Row {
            name: "add into excluded status_bar (refused)",
            without_status_bar: true,
            actor: Actor::Alpha,
            op: Op::Add {
                node: "fresh",
                component: "alpha.card",
                parent: "status_bar",
                slot: "left",
                at: Position::Last,
            },
            allowed: false,
            expected_reason: Some("the bars take only items"),
        },
        Row {
            name: "add into root.children with status_bar excluded (allowed)",
            without_status_bar: true,
            actor: Actor::Alpha,
            op: Op::Add {
                node: "fresh",
                component: "alpha.card",
                parent: "root",
                slot: "children",
                at: Position::Last,
            },
            allowed: true,
            expected_reason: None,
        },
        // Full slot + move inside same full slot.
        Row {
            name: "add into full slot (refused)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Add {
                node: "extra",
                component: "alpha.card",
                parent: "single_box",
                slot: "body",
                at: Position::Last,
            },
            allowed: false,
            expected_reason: Some("holds one node, and already holds only"),
        },
        Row {
            name: "move other node into full slot (refused)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Move {
                node: "a",
                parent: "single_box",
                slot: "body",
                at: Position::Last,
            },
            allowed: false,
            expected_reason: Some("holds one node, and already holds only"),
        },
        Row {
            name: "move occupant inside same full slot (allowed)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Move {
                node: "only",
                parent: "single_box",
                slot: "body",
                at: Position::First,
            },
            allowed: true,
            expected_reason: None,
        },
        // Another extension's component (+ allowed counterpart).
        Row {
            name: "add another extension component (refused)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Add {
                node: "foreign",
                component: "beta.card",
                parent: "root",
                slot: "children",
                at: Position::Last,
            },
            allowed: false,
            expected_reason: Some("component is not in the extension's namespace"),
        },
        Row {
            name: "beta adds alpha component (refused)",
            without_status_bar: false,
            actor: Actor::Beta,
            op: Op::Add {
                node: "foreign_beta",
                component: "alpha.card",
                parent: "root",
                slot: "children",
                at: Position::Last,
            },
            allowed: false,
            expected_reason: Some("component is not in the extension's namespace"),
        },
        Row {
            name: "add own extension component (allowed)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Add {
                node: "own",
                component: "alpha.card",
                parent: "root",
                slot: "children",
                at: Position::Last,
            },
            allowed: true,
            expected_reason: None,
        },
        Row {
            name: "add built-in yard component (allowed)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Add {
                node: "builtin",
                component: "yard.tabs",
                parent: "root",
                slot: "children",
                at: Position::Last,
            },
            allowed: true,
            expected_reason: None,
        },
        // Frame component, frame slot, frame node (+ allowed counterparts).
        Row {
            name: "add frame component yard.window (refused)",
            without_status_bar: false,
            actor: Actor::Yard,
            op: Op::Add {
                node: "win2",
                component: "yard.window",
                parent: "root",
                slot: "children",
                at: Position::Last,
            },
            allowed: false,
            expected_reason: Some("the window's frame belongs to the shell"),
        },
        Row {
            name: "add into frame slot body.children (refused)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Add {
                node: "top",
                component: "alpha.card",
                parent: "body",
                slot: "children",
                at: Position::Last,
            },
            allowed: false,
            expected_reason: Some("the window's frame belongs to the shell"),
        },
        Row {
            name: "move into frame slot window.body (refused)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Move {
                node: "a",
                parent: "window",
                slot: "body",
                at: Position::Last,
            },
            allowed: false,
            expected_reason: Some("the window's frame belongs to the shell"),
        },
        Row {
            name: "move frame node body (refused)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Move {
                node: "body",
                parent: "root",
                slot: "children",
                at: Position::Last,
            },
            allowed: false,
            expected_reason: Some("the window's frame belongs to the shell"),
        },
        Row {
            name: "remove frame node status_bar (refused)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Remove { node: "status_bar" },
            allowed: false,
            expected_reason: Some("the window's frame belongs to the shell"),
        },
        Row {
            name: "hide frame node title_bar (refused)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::SetHidden {
                node: "title_bar",
                hidden: true,
            },
            allowed: false,
            expected_reason: Some("the window's frame belongs to the shell"),
        },
        Row {
            name: "set props on frame node window (refused)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::SetProps {
                node: "window",
                props: json!({"k": 1}),
            },
            allowed: false,
            expected_reason: Some("the window's frame belongs to the shell"),
        },
        Row {
            name: "set props on normal node (allowed)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::SetProps {
                node: "a",
                props: json!({"k": 1}),
            },
            allowed: true,
            expected_reason: None,
        },
        // Unregistered component (+ allowed counterpart).
        Row {
            name: "add unregistered component (refused)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Add {
                node: "ghost",
                component: "alpha.missing",
                parent: "root",
                slot: "children",
                at: Position::Last,
            },
            allowed: false,
            expected_reason: Some("component is not registered"),
        },
        // Undeclared slot (+ allowed counterpart).
        Row {
            name: "add into undeclared slot (refused)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Add {
                node: "fresh",
                component: "alpha.card",
                parent: "plain",
                slot: "nope",
                at: Position::Last,
            },
            allowed: false,
            expected_reason: Some("parent component does not declare slot"),
        },
        Row {
            name: "move into undeclared slot (refused)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Move {
                node: "a",
                parent: "plain",
                slot: "nope",
                at: Position::Last,
            },
            allowed: false,
            expected_reason: Some("parent component does not declare slot"),
        },
        Row {
            name: "move into declared slot body (allowed)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Move {
                node: "a",
                parent: "plain",
                slot: "body",
                at: Position::Last,
            },
            allowed: true,
            expected_reason: None,
        },
        // Missing context (+ allowed counterparts).
        Row {
            name: "add node requiring missing context (refused)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Add {
                node: "needs2",
                component: "alpha.needs",
                parent: "plain",
                slot: "body",
                at: Position::Last,
            },
            allowed: false,
            expected_reason: Some("requires a Project model, and none is above plain"),
        },
        Row {
            name: "move node out of context provider (refused)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Move {
                node: "needs",
                parent: "plain",
                slot: "body",
                at: Position::Last,
            },
            allowed: false,
            expected_reason: Some("requires a Project model, and none is above plain"),
        },
        Row {
            name: "move container holding node requiring context out of provider (refused)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Move {
                node: "tabs",
                parent: "plain",
                slot: "body",
                at: Position::Last,
            },
            allowed: false,
            expected_reason: Some("requires a Project model, and none is above plain"),
        },
        Row {
            name: "add node under context provider (allowed)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Add {
                node: "needs2",
                component: "alpha.needs",
                parent: "provider",
                slot: "body",
                at: Position::Last,
            },
            allowed: true,
            expected_reason: None,
        },
        Row {
            name: "move node inside context provider (allowed)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Move {
                node: "needs",
                parent: "provider",
                slot: "body",
                at: Position::Last,
            },
            allowed: true,
            expected_reason: None,
        },
        // Required node and ancestor removed/hidden (+ show allowed).
        Row {
            name: "remove required node (refused)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Remove { node: "req_node" },
            allowed: false,
            expected_reason: Some("req_node cannot be removed: it is required"),
        },
        Row {
            name: "hide required node (refused)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::SetHidden {
                node: "req_node",
                hidden: true,
            },
            allowed: false,
            expected_reason: Some("req_node cannot be hidden: it is required"),
        },
        Row {
            name: "show required node (allowed)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::SetHidden {
                node: "req_node",
                hidden: false,
            },
            allowed: true,
            expected_reason: None,
        },
        Row {
            name: "remove ancestor of required node (refused)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Remove { node: "plain" },
            allowed: false,
            expected_reason: Some("plain cannot be removed: it holds the required node req_node"),
        },
        Row {
            name: "hide ancestor of required node (refused)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::SetHidden {
                node: "plain",
                hidden: true,
            },
            allowed: false,
            expected_reason: Some("plain cannot be hidden: it holds the required node req_node"),
        },
        Row {
            name: "show ancestor of required node (allowed)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::SetHidden {
                node: "plain",
                hidden: false,
            },
            allowed: true,
            expected_reason: None,
        },
        Row {
            name: "remove non-required node (allowed)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Remove { node: "a" },
            allowed: true,
            expected_reason: None,
        },
    ]
}

fn root_rows() -> Vec<Row> {
    vec![
        Row {
            name: "move extension root (refused)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Move {
                node: "root",
                parent: "plain",
                slot: "body",
                at: Position::Last,
            },
            allowed: false,
            expected_reason: Some("the root cannot be moved"),
        },
        Row {
            name: "remove extension root (refused)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::Remove { node: "root" },
            allowed: false,
            expected_reason: Some("the root cannot be removed"),
        },
        Row {
            name: "hide extension root (refused)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::SetHidden {
                node: "root",
                hidden: true,
            },
            allowed: false,
            expected_reason: Some("the root cannot be hidden or shown"),
        },
        Row {
            name: "show extension root (refused)",
            without_status_bar: false,
            actor: Actor::Alpha,
            op: Op::SetHidden {
                node: "root",
                hidden: false,
            },
            allowed: false,
            expected_reason: Some("the root cannot be hidden or shown"),
        },
    ]
}

#[gpui::test]
fn layout_rule_paths_match_live_and_replay(cx: &mut TestAppContext) {
    for row in non_root_rows() {
        check_row(cx, &row, true);
    }
}

#[gpui::test]
fn root_refusals_match_outcome_and_tree_on_both_paths(cx: &mut TestAppContext) {
    for row in root_rows() {
        check_row(cx, &row, false);
    }
}

// Contract (c5-layout-core-proposal.html, slice 1):
// "A wording that differed between the two becomes the live one."
// Expected to FAIL on today's code until check_shell_rules and shell_rule_error
// are unified into layout_rule.
#[gpui::test]
fn root_refusal_wording_matches_live_on_replay(cx: &mut TestAppContext) {
    for row in root_rows() {
        check_row(cx, &row, true);
    }
}
