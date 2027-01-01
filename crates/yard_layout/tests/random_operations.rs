use serde_json::{Map, Value};
use std::collections::BTreeMap;
use yard_layout::{
    ComponentId, Layers, Node, NodeId, OpError, Operation, Position, Props, SlotName, Tree, decode,
    encode,
};

const FIXED_SEEDS: &[u64] = &[
    0x1a2b_3c4d_5e6f_7081,
    0x2f4e_6d8c_0b1a_3957,
    0x9e37_79b9_7f4a_7c15,
    0xd1b5_4a32_d192_ed03,
    0x5851_f42d_4c95_7f2d,
    0x0000_0000_0000_0001,
    0xcafe_babe_dead_beef,
    0x7369_7874_6565_6e30,
    0x0f1e_2d3c_4b5a_6978,
    0x8899_aabb_ccdd_eeff,
];
const DEFAULT_OPS_PER_SEED: usize = 80;
const NODE_NAMES: &[&str] = &["root", "a", "b", "c", "d", "e", "f", "g", "h", "ghost"];
const SLOT_NAMES: &[&str] = &["children", "body", "side"];
const PROP_KEYS: &[&str] = &["title", "tint", "count", "flag"];

#[derive(Clone)]
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn pick(&mut self, len: usize) -> usize {
        (self.next_u64() as usize) % len
    }

    fn chance(&mut self, numerator: usize, denominator: usize) -> bool {
        self.pick(denominator) < numerator
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct NodeSnapshot {
    id: String,
    component: String,
    extension: String,
    props: Props,
    hidden: bool,
    slots: BTreeMap<String, Vec<NodeSnapshot>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ModelNode {
    id: String,
    component: String,
    extension: String,
    props: Props,
    hidden: bool,
    slots: BTreeMap<String, Vec<ModelNode>>,
}

impl ModelNode {
    fn from_layout(node: &Node, hidden: bool) -> Self {
        Self {
            id: node.id.to_string(),
            component: node.component.to_string(),
            extension: node.extension.clone(),
            props: node.props.clone(),
            hidden,
            slots: BTreeMap::new(),
        }
    }

    fn snapshot(&self) -> NodeSnapshot {
        NodeSnapshot {
            id: self.id.clone(),
            component: self.component.clone(),
            extension: self.extension.clone(),
            props: self.props.clone(),
            hidden: self.hidden,
            slots: self
                .slots
                .iter()
                .filter(|(_, children)| !children.is_empty())
                .map(|(slot, children)| {
                    (
                        slot.clone(),
                        children.iter().map(ModelNode::snapshot).collect(),
                    )
                })
                .collect(),
        }
    }

    fn contains(&self, id: &str) -> bool {
        self.id == id
            || self
                .slots
                .values()
                .any(|children| children.iter().any(|c| c.contains(id)))
    }

    fn find_mut(&mut self, id: &str) -> Option<&mut ModelNode> {
        if self.id == id {
            return Some(self);
        }
        for children in self.slots.values_mut() {
            for child in children.iter_mut() {
                if let Some(found) = child.find_mut(id) {
                    return Some(found);
                }
            }
        }
        None
    }

    fn find(&self, id: &str) -> Option<&ModelNode> {
        if self.id == id {
            return Some(self);
        }
        for children in self.slots.values() {
            for child in children {
                if let Some(found) = child.find(id) {
                    return Some(found);
                }
            }
        }
        None
    }

    fn collect_ids(&self, out: &mut Vec<String>) {
        out.push(self.id.clone());
        for children in self.slots.values() {
            for child in children {
                child.collect_ids(out);
            }
        }
    }

    fn remove_child(&mut self, id: &str) -> Option<ModelNode> {
        for children in self.slots.values_mut() {
            if let Some(pos) = children.iter().position(|c| c.id == id) {
                let removed = children.remove(pos);
                return Some(removed);
            }
            for child in children.iter_mut() {
                if let Some(removed) = child.remove_child(id) {
                    return Some(removed);
                }
            }
        }
        self.slots.retain(|_, children| !children.is_empty());
        None
    }
}

#[derive(Clone)]
struct Model {
    default: ModelNode,
    current: ModelNode,
    history: Vec<Operation>,
}

impl Model {
    fn new(default: ModelNode) -> Self {
        Self {
            current: default.clone(),
            default,
            history: Vec::new(),
        }
    }

    fn resolve_index(
        &self,
        parent: &str,
        slot: &str,
        at: &Position,
        moving: Option<&str>,
    ) -> Result<usize, OpError> {
        let children = self
            .current
            .find(parent)
            .and_then(|node| node.slots.get(slot));
        let len = children.map_or(0, |list| {
            list.iter()
                .filter(|c| Some(c.id.as_str()) != moving)
                .count()
        });
        match at {
            Position::Last => Ok(len),
            Position::First => Ok(0),
            Position::Index(i) => Ok((*i).min(len)),
            Position::Before(anchor) => {
                if moving == Some(anchor.as_str()) {
                    return Err(OpError::BesideItself);
                }
                let pos = children.and_then(|list| {
                    list.iter()
                        .filter(|c| Some(c.id.as_str()) != moving)
                        .position(|c| c.id == anchor.as_str())
                });
                pos.ok_or(OpError::MissingAnchor)
            }
            Position::After(anchor) => {
                if moving == Some(anchor.as_str()) {
                    return Err(OpError::BesideItself);
                }
                let pos = children.and_then(|list| {
                    list.iter()
                        .filter(|c| Some(c.id.as_str()) != moving)
                        .position(|c| c.id == anchor.as_str())
                });
                pos.map(|i| i + 1).ok_or(OpError::MissingAnchor)
            }
        }
    }

    fn apply(&mut self, op: &Operation) -> Result<(), OpError> {
        match op {
            Operation::Add {
                node,
                parent,
                slot,
                at,
            } => {
                if self.current.contains(node.id.as_str()) {
                    return Err(OpError::DuplicateId);
                }
                if !self.current.contains(parent.as_str()) {
                    return Err(OpError::MissingParent);
                }
                let index = self.resolve_index(parent.as_str(), slot.as_str(), at, None)?;
                let target = self.current.find_mut(parent.as_str()).unwrap();
                let list = target.slots.entry(slot.to_string()).or_default();
                list.insert(index, ModelNode::from_layout(node, false));
            }
            Operation::Remove { node } => {
                if !self.current.contains(node.as_str()) {
                    return Err(OpError::MissingNode);
                }
                if self.current.id == node.as_str() {
                    return Err(OpError::Root);
                }
                self.current.remove_child(node.as_str());
                self.current.slots.retain(|_, list| !list.is_empty());
            }
            Operation::Move {
                node,
                parent,
                slot,
                at,
            } => {
                if !self.current.contains(node.as_str()) {
                    return Err(OpError::MissingNode);
                }
                if self.current.id == node.as_str() {
                    return Err(OpError::Root);
                }
                if !self.current.contains(parent.as_str()) {
                    return Err(OpError::MissingParent);
                }
                if self
                    .current
                    .find(node.as_str())
                    .is_some_and(|sub| sub.contains(parent.as_str()))
                {
                    return Err(OpError::Cycle);
                }
                let index =
                    self.resolve_index(parent.as_str(), slot.as_str(), at, Some(node.as_str()))?;
                let taken = self.current.remove_child(node.as_str()).unwrap();
                let target = self.current.find_mut(parent.as_str()).unwrap();
                let list = target.slots.entry(slot.to_string()).or_default();
                list.insert(index, taken);
            }
            Operation::SetHidden { node, hidden } => {
                if !self.current.contains(node.as_str()) {
                    return Err(OpError::MissingNode);
                }
                if self.current.id == node.as_str() {
                    return Err(OpError::Root);
                }
                self.current.find_mut(node.as_str()).unwrap().hidden = *hidden;
            }
            Operation::SetProps { node, props } => {
                let target = self
                    .current
                    .find_mut(node.as_str())
                    .ok_or(OpError::MissingNode)?;
                for (k, v) in props {
                    if v.is_null() {
                        target.props.remove(k);
                    } else {
                        target.props.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        self.history.push(op.clone());
        Ok(())
    }

    fn reset(&mut self) -> usize {
        let dropped = self.history.len();
        self.current = self.default.clone();
        self.history.clear();
        dropped
    }
}

fn id(name: &str) -> NodeId {
    NodeId::parse(name).unwrap()
}

fn slot(name: &str) -> SlotName {
    SlotName::parse(name).unwrap()
}

fn make_node(name: &str, props: Props) -> Node {
    Node {
        id: id(name),
        component: ComponentId::parse("tour.card").unwrap(),
        extension: "tour".into(),
        props,
    }
}

fn snapshot_tree(tree: &Tree) -> Option<NodeSnapshot> {
    fn visit(tree: &Tree, node: &Node) -> NodeSnapshot {
        let mut slots = BTreeMap::new();
        for (slot, children) in tree.slots(&node.id) {
            if !children.is_empty() {
                slots.insert(
                    slot.to_string(),
                    children.iter().map(|c| visit(tree, c)).collect(),
                );
            }
        }
        NodeSnapshot {
            id: node.id.to_string(),
            component: node.component.to_string(),
            extension: node.extension.clone(),
            props: node.props.clone(),
            hidden: tree.is_hidden(&node.id),
            slots,
        }
    }
    tree.root().map(|root| visit(tree, root))
}

type RawWalk = Vec<(
    String,
    String,
    String,
    Props,
    bool,
    Vec<(String, Vec<String>)>,
)>;

fn raw_walk(tree: &Tree) -> RawWalk {
    fn visit(tree: &Tree, node: &Node, out: &mut RawWalk) {
        let slots = tree
            .slots(&node.id)
            .map(|(slot, children)| {
                (
                    slot.to_string(),
                    children.iter().map(|c| c.id.to_string()).collect(),
                )
            })
            .collect();
        out.push((
            node.id.to_string(),
            node.component.to_string(),
            node.extension.clone(),
            node.props.clone(),
            tree.is_hidden(&node.id),
            slots,
        ));
        for (_, children) in tree.slots(&node.id) {
            for child in children {
                visit(tree, child, out);
            }
        }
    }
    let mut out = Vec::new();
    if let Some(root) = tree.root() {
        visit(tree, root, &mut out);
    }
    out
}

fn default_tree() -> (Tree, ModelNode) {
    let mut tree = Tree::default();
    let mut root_props = Props::new();
    root_props.insert("title".into(), Value::String("Root".into()));
    tree.place_root(make_node("root", root_props.clone()))
        .unwrap();

    let mut a_props = Props::new();
    a_props.insert("title".into(), Value::String("A".into()));
    a_props.insert("tint".into(), Value::String("accent".into()));
    tree.place(
        make_node("a", a_props.clone()),
        &id("root"),
        slot("children"),
    )
    .unwrap();
    tree.place(make_node("b", Props::new()), &id("root"), slot("children"))
        .unwrap();
    tree.place(make_node("c", Props::new()), &id("root"), slot("side"))
        .unwrap();
    tree.place(make_node("d", Props::new()), &id("a"), slot("body"))
        .unwrap();
    tree.set_hidden(&id("d"), true).unwrap();

    let mut model_root = ModelNode::from_layout(&make_node("root", root_props), false);
    let mut model_a = ModelNode::from_layout(&make_node("a", a_props), false);
    model_a.slots.insert(
        "body".into(),
        vec![ModelNode::from_layout(&make_node("d", Props::new()), true)],
    );
    model_root.slots.insert(
        "children".into(),
        vec![
            model_a,
            ModelNode::from_layout(&make_node("b", Props::new()), false),
        ],
    );
    model_root.slots.insert(
        "side".into(),
        vec![ModelNode::from_layout(&make_node("c", Props::new()), false)],
    );
    (tree, model_root)
}

#[derive(Clone, Debug)]
enum Step {
    Apply(Box<Operation>),
    Reset,
}

fn random_props(rng: &mut Rng) -> Props {
    let count = rng.pick(4);
    let mut props = Map::new();
    for _ in 0..count {
        let key = PROP_KEYS[rng.pick(PROP_KEYS.len())].to_owned();
        let val = match rng.pick(5) {
            0 => Value::Null,
            1 => Value::String(format!("v{}", rng.pick(5))),
            2 => Value::Number((rng.pick(10) as u64).into()),
            3 => Value::Bool(rng.chance(1, 2)),
            _ => Value::String(String::new()),
        };
        props.insert(key, val);
    }
    props
}

fn random_existing_or_any(rng: &mut Rng, existing: &[String]) -> NodeId {
    if !existing.is_empty() && rng.chance(3, 4) {
        id(&existing[rng.pick(existing.len())])
    } else {
        id(NODE_NAMES[rng.pick(NODE_NAMES.len())])
    }
}

fn random_position_biased(rng: &mut Rng, existing: &[String]) -> Position {
    match rng.pick(7) {
        0 => Position::Last,
        1 => Position::First,
        2 => Position::Index(rng.pick(6)),
        3 => Position::Index(99),
        4 => Position::Index(usize::MAX),
        5 => Position::Before(random_existing_or_any(rng, existing)),
        _ => Position::After(random_existing_or_any(rng, existing)),
    }
}

fn random_step(rng: &mut Rng, existing: &[String]) -> Step {
    if rng.chance(1, 25) {
        return Step::Reset;
    }
    let op = match rng.pick(6) {
        0 => Operation::Add {
            node: make_node(NODE_NAMES[rng.pick(NODE_NAMES.len())], random_props(rng)),
            parent: random_existing_or_any(rng, existing),
            slot: slot(SLOT_NAMES[rng.pick(SLOT_NAMES.len())]),
            at: random_position_biased(rng, existing),
        },
        1 => Operation::Remove {
            node: random_existing_or_any(rng, existing),
        },
        2 => Operation::Move {
            node: random_existing_or_any(rng, existing),
            parent: random_existing_or_any(rng, existing),
            slot: slot(SLOT_NAMES[rng.pick(SLOT_NAMES.len())]),
            at: random_position_biased(rng, existing),
        },
        3 => Operation::SetHidden {
            node: random_existing_or_any(rng, existing),
            hidden: true,
        },
        4 => Operation::SetHidden {
            node: random_existing_or_any(rng, existing),
            hidden: false,
        },
        _ => Operation::SetProps {
            node: random_existing_or_any(rng, existing),
            props: random_props(rng),
        },
    };
    Step::Apply(Box::new(op))
}

fn run_steps(steps: &[Step]) -> Result<(), String> {
    let (default, model_default) = default_tree();
    let mut layers = Layers::new(default.clone());
    layers.set_default();
    let mut model = Model::new(model_default);

    for (index, step) in steps.iter().enumerate() {
        match step {
            Step::Reset => {
                let expected = model.reset();
                let actual = layers.reset();
                if actual != expected {
                    return Err(format!(
                        "step {index} Reset: dropped {actual} != expected {expected}"
                    ));
                }
                if !layers.user_layer().is_empty() {
                    return Err(format!(
                        "step {index} Reset: user_layer not empty: {:?}",
                        layers.user_layer()
                    ));
                }
            }
            Step::Apply(op) => {
                let before_walk = raw_walk(layers.current());
                let before_layer = layers.user_layer().to_vec();
                let expected = model.apply(op);
                let actual = layers.apply((**op).clone());
                match (&actual, &expected) {
                    (Ok(_), Ok(())) => {}
                    (Err(actual_err), Err(expected_err)) => {
                        if actual_err != expected_err {
                            return Err(format!(
                                "step {index} {op:?}: error {actual_err:?} != expected {expected_err:?}"
                            ));
                        }
                        if raw_walk(layers.current()) != before_walk {
                            return Err(format!("step {index} refused {op:?}: tree changed"));
                        }
                        if layers.user_layer() != before_layer.as_slice() {
                            return Err(format!("step {index} refused {op:?}: user_layer changed"));
                        }
                    }
                    _ => {
                        return Err(format!(
                            "step {index} {op:?}: outcome {actual:?} != expected {expected:?}"
                        ));
                    }
                }
            }
        }

        let actual_snap = snapshot_tree(layers.current());
        let expected_snap = Some(model.current.snapshot());
        if actual_snap != expected_snap {
            return Err(format!(
                "step {index}: tree mismatch\n  actual:   {actual_snap:?}\n  expected: {expected_snap:?}"
            ));
        }

        // Verify exact hidden flags for every existing node, independent of ancestors.
        let mut ids = Vec::new();
        model.current.collect_ids(&mut ids);
        for node_id in &ids {
            let expected_hidden = model.current.find(node_id).unwrap().hidden;
            let actual_hidden = layers.current().is_hidden(&id(node_id));
            if actual_hidden != expected_hidden {
                return Err(format!(
                    "step {index}: hidden flag for {node_id} is {actual_hidden}, expected {expected_hidden}"
                ));
            }
        }

        if layers.user_layer() != model.history.as_slice() {
            return Err(format!(
                "step {index}: user_layer mismatch\n  actual:   {:?}\n  expected: {:?}",
                layers.user_layer(),
                model.history
            ));
        }

        // Save/decode/replay into fresh Layers must yield the exact same walk.
        let encoded = encode(layers.user_layer());
        let decoded = decode(&encoded)
            .map_err(|err| format!("step {index}: decode failed: {err}\n{encoded}"))?;
        let mut replayed = Layers::new(default.clone());
        replayed.set_default();
        for (ri, rop) in decoded.iter().enumerate() {
            replayed
                .apply(rop.clone())
                .map_err(|err| format!("step {index}: replay op {ri} {rop:?} failed: {err:?}"))?;
        }
        let replayed_walk = raw_walk(replayed.current());
        let live_walk = raw_walk(layers.current());
        if replayed_walk != live_walk {
            return Err(format!(
                "step {index}: replayed tree differs from live tree\n  replayed: {replayed_walk:?}\n  live:     {live_walk:?}"
            ));
        }
    }
    Ok(())
}

fn format_prefix(steps: &[Step]) -> String {
    let mut out = String::new();
    for (i, step) in steps.iter().enumerate() {
        out.push_str(&format!("  [{i}] {step:?}\n"));
    }
    out
}

fn minimize_prefix(steps: &[Step]) -> (&[Step], String) {
    let mut hi = steps.len();
    for len in 1..=steps.len() {
        if run_steps(&steps[..len]).is_err() {
            hi = len;
            break;
        }
    }
    let err = run_steps(&steps[..hi]).unwrap_err();
    (&steps[..hi], err)
}

fn parse_env_u64(name: &str) -> Option<u64> {
    std::env::var(name).ok().map(|raw| {
        if let Some(hex) = raw.strip_prefix("0x").or_else(|| raw.strip_prefix("0X")) {
            u64::from_str_radix(hex, 16)
                .unwrap_or_else(|e| panic!("invalid hex {name}={raw:?}: {e}"))
        } else {
            raw.parse::<u64>()
                .unwrap_or_else(|e| panic!("invalid {name}={raw:?}: {e}"))
        }
    })
}

fn selected_seeds() -> Vec<u64> {
    let base_seed = parse_env_u64("YARD_TEST_SEED");
    let count = parse_env_u64("YARD_TEST_ITERATIONS").map(|n| n as usize);
    match (base_seed, count) {
        (Some(seed), Some(n)) => (0..n).map(|i| seed.wrapping_add(i as u64)).collect(),
        (Some(seed), None) => vec![seed],
        (None, Some(n)) => {
            let mut rng = Rng(FIXED_SEEDS[0]);
            (0..n).map(|_| rng.next_u64()).collect()
        }
        (None, None) => FIXED_SEEDS.to_vec(),
    }
}

#[test]
fn random_layout_operations_match_model_and_round_trip() {
    for seed in selected_seeds() {
        let mut rng = Rng(seed);
        let (_, model_default) = default_tree();
        let mut sim = Model::new(model_default);
        let mut steps = Vec::with_capacity(DEFAULT_OPS_PER_SEED);
        for _ in 0..DEFAULT_OPS_PER_SEED {
            let mut existing = Vec::new();
            sim.current.collect_ids(&mut existing);
            let step = random_step(&mut rng, &existing);
            match &step {
                Step::Reset => {
                    sim.reset();
                }
                Step::Apply(op) => {
                    let _ = sim.apply(op);
                }
            }
            steps.push(step);
        }
        if run_steps(&steps).is_err() {
            let (prefix, err) = minimize_prefix(&steps);
            panic!(
                "random_operations failed\nseed=0x{seed:016x} ({seed}) prefix_len={}\n{err}\noperations:\n{}",
                prefix.len(),
                format_prefix(prefix)
            );
        }
    }
}
