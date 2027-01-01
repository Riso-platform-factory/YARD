#[path = "support/random.rs"]
mod random;
#[path = "support/tree_view_part_b.rs"]
mod support;

use futures::channel::oneshot;
use gpui::{
    Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, SharedString, TestAppContext,
    VisualTestContext,
};
use random::{Rng, format_ops, minimize_prefix, selected_seeds};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
};
use support::{
    LoadResult, Loader, PRIMARY, SELECT_ALL, TestNode, TreeEntity, active, draw, fixture, focus,
    lazy, leaf, press_key, show, visible,
};
use yard_ui::TreeSelectionMode;

const FIXED_SEEDS: &[u64] = &[
    0x243f_6a88_85a3_08d3,
    0x1319_8a2e_0370_7344,
    0xa409_3822_299f_31d0,
    0x082e_fa98_ec4e_6c89,
    0x4528_21e6_38d0_1377,
];
const DEFAULT_OPS_PER_SEED: usize = 55;
const MAX_BUILT_ROWS: usize = 40;

#[derive(Clone, Debug)]
enum ModelChildren {
    Leaf,
    Branch(Vec<ModelNode>),
    Lazy,
}

#[derive(Clone, Debug)]
struct ModelNode {
    id: usize,
    children: ModelChildren,
    is_lazy: bool,
    loaded: bool,
    needs_reload: bool,
    expanded: bool,
    load_mark: Option<LoadMark>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LoadMark {
    Pending,
    Failed,
}

impl ModelNode {
    fn new_leaf(id: usize) -> Self {
        Self {
            id,
            children: ModelChildren::Leaf,
            is_lazy: false,
            loaded: true,
            needs_reload: false,
            expanded: false,
            load_mark: None,
        }
    }

    fn new_branch(id: usize, children: Vec<ModelNode>) -> Self {
        Self {
            id,
            children: ModelChildren::Branch(children),
            is_lazy: false,
            loaded: true,
            needs_reload: false,
            expanded: false,
            load_mark: None,
        }
    }

    fn new_lazy(id: usize) -> Self {
        Self {
            id,
            children: ModelChildren::Lazy,
            is_lazy: true,
            loaded: false,
            needs_reload: false,
            expanded: false,
            load_mark: None,
        }
    }

    fn is_branch(&self) -> bool {
        !matches!(self.children, ModelChildren::Leaf)
    }

    fn to_test_node(&self) -> TestNode {
        match &self.children {
            ModelChildren::Leaf => leaf(self.id),
            ModelChildren::Lazy => lazy(self.id),
            ModelChildren::Branch(children) => support::branch(
                self.id,
                children.iter().map(ModelNode::to_test_node).collect(),
            ),
        }
    }
}

#[derive(Clone, Debug)]
enum LoadReply {
    Ok(Vec<ModelNode>),
    Err,
}

#[derive(Clone, Debug)]
enum Op {
    ExpandKnown(usize),
    CollapseKnown(usize),
    ReloadKnown(usize),
    CompletePending {
        slot: usize,
        reply_kind: u8, // 0 = two children (leaf + lazy), 1 = empty, 2 = error
    },
    ClickRow {
        vis_index: usize,
        extend: bool,
        toggle: bool,
    },
    SelectAll,
    PressKey(&'static str),
}

struct PendingLoad {
    branch_id: usize,
    epoch: u64,
    tx: oneshot::Sender<LoadResult>,
}

struct Model {
    roots: Vec<ModelNode>,
    next_id: usize,
    mode: TreeSelectionMode,
    active: Option<usize>,
    /// Tracks whether active row sits on a retry placeholder (owner branch id).
    active_retry: Option<usize>,
    selected: HashSet<usize>,
    anchor: Option<usize>,
    /// Current cancellation epoch per branch id. Bumped whenever collapse/reload cancels loads.
    epoch: Rc<RefCell<HashMap<usize, u64>>>,
    /// Known ids in insertion order so generated ops hit real nodes frequently.
    known_ids: Vec<usize>,
}

impl Model {
    fn new(
        roots: Vec<ModelNode>,
        next_id: usize,
        mode: TreeSelectionMode,
        epoch: Rc<RefCell<HashMap<usize, u64>>>,
    ) -> Self {
        let mut model = Self {
            roots,
            next_id,
            mode,
            active: None,
            active_retry: None,
            selected: HashSet::new(),
            anchor: None,
            epoch,
            known_ids: Vec::new(),
        };
        model.refresh_known_ids();
        model
    }

    fn bump_epoch(&self, id: usize) {
        let mut map = self.epoch.borrow_mut();
        let entry = map.entry(id).or_insert(0);
        *entry += 1;
    }

    fn current_epoch(&self, id: usize) -> u64 {
        *self.epoch.borrow().get(&id).unwrap_or(&0)
    }

    fn refresh_known_ids(&mut self) {
        fn rec(nodes: &[ModelNode], out: &mut Vec<usize>) {
            for n in nodes {
                out.push(n.id);
                if let ModelChildren::Branch(cs) = &n.children {
                    rec(cs, out);
                }
            }
        }
        self.known_ids.clear();
        rec(&self.roots, &mut self.known_ids);
    }

    fn find(&self, id: usize) -> Option<&ModelNode> {
        fn rec(nodes: &[ModelNode], id: usize) -> Option<&ModelNode> {
            for n in nodes {
                if n.id == id {
                    return Some(n);
                }
                if let ModelChildren::Branch(cs) = &n.children
                    && let Some(found) = rec(cs, id)
                {
                    return Some(found);
                }
            }
            None
        }
        rec(&self.roots, id)
    }

    fn find_mut(&mut self, id: usize) -> Option<&mut ModelNode> {
        fn rec(nodes: &mut [ModelNode], id: usize) -> Option<&mut ModelNode> {
            for n in nodes {
                if n.id == id {
                    return Some(n);
                }
                if let ModelChildren::Branch(cs) = &mut n.children
                    && let Some(found) = rec(cs, id)
                {
                    return Some(found);
                }
            }
            None
        }
        rec(&mut self.roots, id)
    }

    fn pick_id(&self, index: usize) -> usize {
        self.known_ids[index % self.known_ids.len()]
    }

    fn visible_rows(&self) -> Vec<Option<usize>> {
        fn rec(nodes: &[ModelNode], out: &mut Vec<Option<usize>>) {
            for n in nodes {
                out.push(Some(n.id));
                if n.expanded {
                    // Placeholder row sits before existing children during reload/retry.
                    if n.load_mark.is_some() {
                        out.push(None);
                    }
                    if let ModelChildren::Branch(cs) = &n.children {
                        rec(cs, out);
                    }
                }
            }
        }
        let mut out = Vec::new();
        rec(&self.roots, &mut out);
        out
    }

    fn visible_kinds(&self) -> Vec<VisKind> {
        fn rec(nodes: &[ModelNode], out: &mut Vec<VisKind>) {
            for n in nodes {
                out.push(VisKind::Node(n.id));
                if n.expanded {
                    match n.load_mark {
                        Some(LoadMark::Pending) => out.push(VisKind::Loading(n.id)),
                        Some(LoadMark::Failed) => out.push(VisKind::Error(n.id)),
                        None => {}
                    }
                    if let ModelChildren::Branch(cs) = &n.children {
                        rec(cs, out);
                    }
                }
            }
        }
        let mut out = Vec::new();
        rec(&self.roots, &mut out);
        out
    }

    fn visible_node_ids(&self) -> Vec<usize> {
        self.visible_rows().into_iter().flatten().collect()
    }

    fn parent_of(&self, target: usize) -> Option<usize> {
        fn rec(nodes: &[ModelNode], parent: Option<usize>, target: usize) -> Option<usize> {
            for n in nodes {
                if n.id == target {
                    return parent;
                }
                if let ModelChildren::Branch(cs) = &n.children
                    && let Some(found) = rec(cs, Some(n.id), target)
                {
                    return Some(found);
                }
            }
            None
        }
        rec(&self.roots, None, target)
    }

    fn cancel_subtree_loads(&mut self, branch_id: usize) {
        let mut stack = vec![branch_id];
        while let Some(id) = stack.pop() {
            self.bump_epoch(id);
            if let Some(n) = self.find_mut(id) {
                if n.load_mark == Some(LoadMark::Pending) {
                    n.load_mark = None;
                    n.needs_reload = true;
                }
                if let ModelChildren::Branch(cs) = &n.children {
                    for c in cs {
                        stack.push(c.id);
                    }
                }
            }
        }
    }

    fn prune_hidden(&mut self, fallback: Option<usize>) {
        let vis: HashSet<usize> = self.visible_node_ids().into_iter().collect();
        self.selected.retain(|id| vis.contains(id));
        if let Some(retry_owner) = self.active_retry {
            let still_failed = self.find(retry_owner).is_some_and(|n| {
                n.expanded && n.load_mark == Some(LoadMark::Failed) && vis.contains(&retry_owner)
            });
            if !still_failed {
                self.active_retry = None;
                self.active = fallback
                    .filter(|id| vis.contains(id))
                    .or_else(|| self.visible_node_ids().first().copied());
            }
        } else if let Some(act) = self.active
            && !vis.contains(&act)
        {
            self.active = fallback
                .filter(|id| vis.contains(id))
                .or_else(|| self.visible_node_ids().first().copied());
        }
        if let Some(anc) = self.anchor
            && !vis.contains(&anc)
        {
            self.anchor = None;
        }
    }

    fn reconcile_focused_active(&mut self) {
        if self.active.is_none()
            && self.active_retry.is_none()
            && let Some(first) = self.visible_node_ids().first().copied()
        {
            self.active = Some(first);
        }
    }

    fn restart_visible_reloads(&mut self, id: usize) {
        let mut stack = vec![id];
        while let Some(cur) = stack.pop() {
            let mut children = Vec::new();
            if let Some(n) = self.find_mut(cur)
                && n.expanded
            {
                if n.is_lazy && n.load_mark.is_none() && (n.needs_reload || !n.loaded) {
                    n.needs_reload = false;
                    n.load_mark = Some(LoadMark::Pending);
                }
                if let ModelChildren::Branch(cs) = &n.children {
                    for c in cs {
                        children.push(c.id);
                    }
                }
            }
            stack.extend(children);
        }
    }

    fn expand(&mut self, id: usize, _starts_load: &mut Option<usize>) {
        let Some(node) = self.find(id) else {
            return;
        };
        if !node.is_branch() || node.expanded {
            return;
        }
        let visible = self.visible_node_ids().contains(&id);
        let n = self.find_mut(id).unwrap();
        n.expanded = true;
        if n.is_lazy && n.load_mark.is_none() && (n.needs_reload || !n.loaded) {
            n.needs_reload = false;
            n.load_mark = Some(LoadMark::Pending);
        }
        if visible {
            self.restart_visible_reloads(id);
            self.reconcile_focused_active();
        }
    }

    fn collapse(&mut self, id: usize) {
        let Some(node) = self.find(id) else {
            return;
        };
        if !node.expanded {
            return;
        }
        let visible = self.visible_node_ids().contains(&id);
        self.find_mut(id).unwrap().expanded = false;
        self.cancel_subtree_loads(id);
        self.prune_hidden(Some(id));
        if visible {
            self.reconcile_focused_active();
        }
    }

    fn reload(&mut self, id: usize, starts_load: &mut Option<usize>) {
        let Some(node) = self.find(id) else {
            return;
        };
        if !node.is_lazy {
            return;
        }
        let visible = self.visible_node_ids().contains(&id);
        let expanded = node.expanded;
        self.bump_epoch(id);
        let n = self.find_mut(id).unwrap();
        n.loaded = false;
        n.load_mark = None;
        if expanded {
            n.needs_reload = false;
            n.load_mark = Some(LoadMark::Pending);
            *starts_load = Some(id);
            if visible {
                self.reconcile_focused_active();
            }
        } else {
            n.needs_reload = true;
            self.prune_hidden(Some(id));
        }
    }

    fn make_reply(&mut self, reply_kind: u8) -> LoadReply {
        match reply_kind {
            0 => {
                let a = self.next_id;
                let b = self.next_id + 1;
                self.next_id += 2;
                LoadReply::Ok(vec![ModelNode::new_leaf(a), ModelNode::new_lazy(b)])
            }
            1 => LoadReply::Ok(vec![]),
            _ => LoadReply::Err,
        }
    }

    fn apply_completion(&mut self, branch_id: usize, load_epoch: u64, reply: &LoadReply) -> bool {
        if self.current_epoch(branch_id) != load_epoch {
            return false;
        }
        let Some(node) = self.find(branch_id) else {
            return false;
        };
        if !node.expanded || node.load_mark != Some(LoadMark::Pending) {
            return false;
        }
        self.bump_epoch(branch_id);
        match reply {
            LoadReply::Err => {
                self.find_mut(branch_id).unwrap().load_mark = Some(LoadMark::Failed);
            }
            LoadReply::Ok(children) => {
                let visible = self.visible_node_ids().contains(&branch_id);
                let n = self.find_mut(branch_id).unwrap();
                n.children = ModelChildren::Branch(children.clone());
                n.loaded = true;
                n.needs_reload = false;
                n.load_mark = None;
                self.refresh_known_ids();
                if visible {
                    self.prune_hidden(Some(branch_id));
                    self.reconcile_focused_active();
                }
            }
        }
        true
    }

    fn select_node(&mut self, id: usize, extend: bool, toggle: bool) {
        // A retry row extends from its owning node.
        let prev_active = self.active.or(self.active_retry);
        self.active = Some(id);
        self.active_retry = None;
        match self.mode {
            TreeSelectionMode::None => {}
            TreeSelectionMode::Single => {
                self.selected.clear();
                self.selected.insert(id);
                self.anchor = Some(id);
            }
            TreeSelectionMode::Multiple => {
                if extend {
                    let vis = self.visible_node_ids();
                    let start_id = self.anchor.filter(|a| vis.contains(a)).or(prev_active);
                    if let Some(anchor) = start_id
                        && let (Some(a), Some(b)) = (
                            vis.iter().position(|x| *x == anchor),
                            vis.iter().position(|x| *x == id),
                        )
                    {
                        self.selected.clear();
                        let (lo, hi) = (a.min(b), a.max(b));
                        for &rid in &vis[lo..=hi] {
                            self.selected.insert(rid);
                        }
                        if self.anchor.is_none() {
                            self.anchor = Some(anchor);
                        }
                        return;
                    }
                    self.selected.clear();
                    self.selected.insert(id);
                    self.anchor = Some(id);
                } else if toggle {
                    if !self.selected.remove(&id) {
                        self.selected.insert(id);
                    }
                    self.anchor = Some(id);
                } else {
                    self.selected.clear();
                    self.selected.insert(id);
                    self.anchor = Some(id);
                }
            }
        }
    }

    fn active_vis_index(&self, kinds: &[VisKind]) -> Option<usize> {
        if let Some(owner) = self.active_retry {
            return kinds.iter().position(|k| *k == VisKind::Error(owner));
        }
        let id = self.active?;
        kinds.iter().position(|k| *k == VisKind::Node(id))
    }

    fn press_key(&mut self, key: &str, starts_load: &mut Option<usize>) {
        let kinds = self.visible_kinds();
        if kinds.is_empty() {
            return;
        }
        if self.active.is_none()
            && self.active_retry.is_none()
            && let Some(first_node) = kinds.iter().find_map(|k| match *k {
                VisKind::Node(id) => Some(id),
                _ => None,
            })
        {
            self.active = Some(first_node);
        }
        let cur = self.active_vis_index(&kinds);
        let selectable = |k: &VisKind| matches!(k, VisKind::Node(_) | VisKind::Error(_));
        let set_from_kind = |m: &mut Self, k: &VisKind| match *k {
            VisKind::Node(id) => {
                m.active = Some(id);
                m.active_retry = None;
            }
            VisKind::Error(owner) => {
                m.active = None;
                m.active_retry = Some(owner);
            }
            VisKind::Loading(_) => {}
        };
        match key {
            "up" => {
                let start = cur.unwrap_or(0);
                if let Some(idx) = (0..start).rev().find(|&i| selectable(&kinds[i])) {
                    set_from_kind(self, &kinds[idx]);
                }
            }
            "down" => {
                let start = cur.map_or(0, |i| i + 1);
                if let Some(idx) = (start..kinds.len()).find(|&i| selectable(&kinds[i])) {
                    set_from_kind(self, &kinds[idx]);
                }
            }
            "home" => {
                if let Some(k) = kinds.iter().find(|k| selectable(k)) {
                    set_from_kind(self, k);
                }
            }
            "end" => {
                if let Some(k) = kinds.iter().rev().find(|k| selectable(k)) {
                    set_from_kind(self, k);
                }
            }
            "right" => {
                if let Some(id) = self.active {
                    let is_branch = self.find(id).is_some_and(ModelNode::is_branch);
                    let expanded = self.find(id).is_some_and(|n| n.expanded);
                    if is_branch && !expanded {
                        self.expand(id, starts_load);
                    } else if is_branch
                        && expanded
                        && let Some(pos) = cur
                        && let Some(next) = kinds.get(pos + 1)
                    {
                        let is_child = match *next {
                            VisKind::Node(child) => self.parent_of(child) == Some(id),
                            VisKind::Error(owner) => owner == id,
                            VisKind::Loading(_) => false,
                        };
                        if is_child {
                            set_from_kind(self, next);
                        }
                    }
                }
            }
            "left" => {
                if let Some(owner) = self.active_retry {
                    self.active = Some(owner);
                    self.active_retry = None;
                } else if let Some(id) = self.active {
                    if self.find(id).is_some_and(|n| n.expanded) {
                        self.collapse(id);
                    } else if let Some(parent) = self.parent_of(id) {
                        self.active = Some(parent);
                    }
                }
            }
            "space" => {
                if let Some(owner) = self.active_retry {
                    // Space on a failed placeholder retries it.
                    if self
                        .find(owner)
                        .is_some_and(|n| n.load_mark == Some(LoadMark::Failed))
                    {
                        self.find_mut(owner).unwrap().load_mark = Some(LoadMark::Pending);
                        self.active_retry = None;
                        self.active = Some(owner);
                        *starts_load = Some(owner);
                    }
                } else if let Some(id) = self.active {
                    match self.mode {
                        TreeSelectionMode::None => {}
                        TreeSelectionMode::Single => {
                            self.selected.clear();
                            self.selected.insert(id);
                            self.anchor = Some(id);
                        }
                        TreeSelectionMode::Multiple => {
                            if !self.selected.remove(&id) {
                                self.selected.insert(id);
                            }
                            self.anchor = Some(id);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VisKind {
    Node(usize),
    Loading(usize),
    Error(usize),
}

fn initial_tree() -> (Vec<ModelNode>, usize) {
    let roots = vec![
        ModelNode::new_branch(1, vec![ModelNode::new_leaf(2), ModelNode::new_lazy(3)]),
        ModelNode::new_lazy(4),
        ModelNode::new_branch(5, vec![ModelNode::new_lazy(6), ModelNode::new_leaf(7)]),
        ModelNode::new_leaf(8),
    ];
    (roots, 100)
}

fn random_ops(rng: &mut Rng, count: usize) -> Vec<Op> {
    let mut ops = Vec::with_capacity(count);
    for _ in 0..count {
        let op = match rng.pick(12) {
            0..=2 => Op::ExpandKnown(rng.pick(100)),
            3..=4 => Op::CollapseKnown(rng.pick(100)),
            5 => Op::ReloadKnown(rng.pick(100)),
            6..=7 => Op::CompletePending {
                slot: rng.pick(8),
                reply_kind: match rng.pick(5) {
                    0..=2 => 0,
                    3 => 1,
                    _ => 2,
                },
            },
            8 => Op::ClickRow {
                vis_index: rng.pick(12),
                extend: rng.chance(1, 4),
                toggle: rng.chance(1, 3),
            },
            9 => Op::SelectAll,
            _ => {
                let keys = ["up", "down", "left", "right", "space", "home", "end"];
                Op::PressKey(keys[rng.pick(keys.len())])
            }
        };
        ops.push(op);
    }
    ops
}

fn settle(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    draw(visual);
    visual.run_until_parked();
    draw(visual);
}

fn click_row_at(
    visual: &mut VisualTestContext,
    selector: String,
    modifiers: Modifiers,
    prefer_right: bool,
) -> bool {
    let key: &'static str = Box::leak(selector.into_boxed_str());
    let Some(bounds) = visual.debug_bounds(key) else {
        return false;
    };
    let mut position = bounds.center();
    if prefer_right {
        position.x = (bounds.right() - gpui::px(20.)).max(bounds.center().x);
    }
    if position.y < gpui::px(2.) || position.y > gpui::px(298.) {
        return false;
    }
    visual.simulate_mouse_move(position, None, modifiers);
    visual.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position,
        modifiers,
        click_count: 1,
        first_mouse: false,
    });
    visual.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position,
        modifiers,
        click_count: 1,
    });
    draw(visual);
    true
}

fn run_ops(
    base_cx: &mut TestAppContext,
    mode: TreeSelectionMode,
    ops: &[Op],
) -> Result<(), String> {
    let mut app = base_cx.new_app();
    let (roots, next_id) = initial_tree();
    let test_roots: Vec<TestNode> = roots.iter().map(ModelNode::to_test_node).collect();
    let epoch: Rc<RefCell<HashMap<usize, u64>>> = Rc::new(RefCell::new(HashMap::new()));
    let mut model = Model::new(roots, next_id, mode, epoch.clone());

    let pending: Rc<RefCell<Vec<PendingLoad>>> = Rc::new(RefCell::new(Vec::new()));
    let pending_for_loader = pending.clone();
    let epoch_for_loader = epoch.clone();
    let loader: Loader = Rc::new(move |&id, cx| {
        let (tx, rx) = oneshot::channel();
        let load_epoch = *epoch_for_loader.borrow().get(&id).unwrap_or(&0);
        pending_for_loader.borrow_mut().push(PendingLoad {
            branch_id: id,
            epoch: load_epoch,
            tx,
        });
        cx.spawn(async move |_| {
            rx.await
                .unwrap_or_else(|_| Err(SharedString::from("cancelled")))
        })
    });

    let (tree, _events, _sub): (TreeEntity, _, _) =
        fixture(&mut app, test_roots, mode, Some(loader));
    let mut visual = show(&mut app, &tree, 300.);
    focus(&mut visual, &tree);
    settle(&mut visual);
    model.active = active(&visual, &tree);

    type TreeSnapshot = (Vec<Option<usize>>, Option<usize>, HashSet<usize>);

    for (step, op) in ops.iter().enumerate() {
        let mut _ignored_load: Option<usize> = None;
        let mut stale_completion_check: Option<TreeSnapshot> = None;

        match op {
            Op::ExpandKnown(idx) => {
                let id = model.pick_id(*idx);
                model.expand(id, &mut _ignored_load);
                visual.update(|_, cx| tree.update(cx, |t, cx| t.expand(&id, cx)));
            }
            Op::CollapseKnown(idx) => {
                let id = model.pick_id(*idx);
                model.collapse(id);
                visual.update(|_, cx| tree.update(cx, |t, cx| t.collapse(&id, cx)));
            }
            Op::ReloadKnown(idx) => {
                let id = model.pick_id(*idx);
                model.reload(id, &mut _ignored_load);
                visual.update(|_, cx| tree.update(cx, |t, cx| t.reload_children(&id, cx)));
            }
            Op::CompletePending { slot, reply_kind } => {
                let len = pending.borrow().len();
                if len == 0 {
                    continue;
                }
                let idx = slot % len;
                let entry = pending.borrow_mut().remove(idx);
                let reply = model.make_reply(*reply_kind);
                let is_current = model.apply_completion(entry.branch_id, entry.epoch, &reply);
                if !is_current {
                    stale_completion_check = Some((
                        visible(&visual, &tree),
                        active(&visual, &tree),
                        visual.read(|cx| tree.read(cx).selected_ids().clone()),
                    ));
                }
                let payload = match reply {
                    LoadReply::Ok(children) => {
                        Ok(children.iter().map(ModelNode::to_test_node).collect())
                    }
                    LoadReply::Err => Err(SharedString::from("simulated failure")),
                };
                // Ignore send error: cancelled loads drop their oneshot receiver.
                let _ = entry.tx.send(payload);
            }
            Op::ClickRow {
                vis_index,
                extend,
                toggle,
            } => {
                let kinds = model.visible_kinds();
                if *vis_index >= kinds.len() {
                    continue;
                }
                // Scroll row into view if needed; only click visible rows in the built range.
                let built = visual.read(|cx| tree.read(cx).built_range());
                if !built.contains(vis_index) {
                    continue;
                }
                match kinds[*vis_index] {
                    VisKind::Node(id) => {
                        let mut mods = Modifiers::default();
                        if *extend {
                            mods.shift = true;
                        }
                        if *toggle {
                            mods.platform = PRIMARY.platform;
                            mods.control = PRIMARY.control;
                        }
                        if click_row_at(&mut visual, format!("tree/row/{vis_index}"), mods, true) {
                            model.select_node(id, *extend, *toggle);
                        } else {
                            continue;
                        }
                    }
                    VisKind::Error(owner) => {
                        // Clicking an error row retries it; bump epoch before the click invokes the loader synchronously.
                        let sel = format!("tree/error/{vis_index}");
                        let key: &'static str = Box::leak(sel.clone().into_boxed_str());
                        let clickable = visual.debug_bounds(key).is_some_and(|b| {
                            b.center().y >= gpui::px(2.) && b.center().y <= gpui::px(298.)
                        });
                        if !clickable {
                            continue;
                        }
                        model.bump_epoch(owner);
                        if click_row_at(&mut visual, sel, Modifiers::default(), false) {
                            model.find_mut(owner).unwrap().load_mark = Some(LoadMark::Pending);
                            if model.active_retry == Some(owner) {
                                model.active_retry = None;
                                model.active = Some(owner);
                            }
                        } else {
                            continue;
                        }
                    }
                    VisKind::Loading(_) => continue,
                }
            }
            Op::SelectAll => {
                if mode == TreeSelectionMode::Multiple {
                    model.selected = model.visible_node_ids().into_iter().collect();
                }
                press_key(&mut visual, SELECT_ALL);
            }
            Op::PressKey(key) => {
                model.press_key(key, &mut _ignored_load);
                press_key(&mut visual, key);
            }
        }

        settle(&mut visual);

        if let Some((before_vis, before_act, before_sel)) = stale_completion_check {
            let after_vis = visible(&visual, &tree);
            let after_act = active(&visual, &tree);
            let after_sel = visual.read(|cx| tree.read(cx).selected_ids().clone());
            if (after_vis.clone(), after_act, after_sel.clone())
                != (before_vis.clone(), before_act, before_sel.clone())
            {
                return Err(format!(
                    "step {step} stale {op:?} mutated tree:\n  before: vis={before_vis:?} act={before_act:?} sel={before_sel:?}\n  after:  vis={after_vis:?} act={after_act:?} sel={after_sel:?}"
                ));
            }
        }

        let actual_vis = visible(&visual, &tree);
        let expected_vis = model.visible_rows();
        if actual_vis != expected_vis {
            return Err(format!(
                "step {step} {op:?}: visible mismatch\n  actual:   {actual_vis:?}\n  expected: {expected_vis:?}"
            ));
        }

        let actual_count = visual.read(|cx| tree.read(cx).visible_count());
        if actual_count != expected_vis.len() {
            return Err(format!(
                "step {step} {op:?}: visible_count {actual_count} != expected {}",
                expected_vis.len()
            ));
        }

        let actual_active = active(&visual, &tree);
        if actual_active != model.active {
            return Err(format!(
                "step {step} {op:?}: active_id {actual_active:?} != expected {:?} (scroll={:?}, built={:?}, vis={actual_vis:?})",
                model.active,
                visual.read(|cx| tree.read(cx).scroll_offset()),
                visual.read(|cx| tree.read(cx).built_range()),
            ));
        }

        let actual_sel = visual.read(|cx| tree.read(cx).selected_ids().clone());
        if actual_sel != model.selected {
            return Err(format!(
                "step {step} {op:?}: selected_ids {actual_sel:?} != expected {:?}",
                model.selected
            ));
        }

        let built = visual.read(|cx| tree.read(cx).built_range());
        if built.start > built.end || built.end > actual_count {
            return Err(format!(
                "step {step} {op:?}: invalid built_range {built:?} for visible_count {actual_count}"
            ));
        }
        if built.len() > MAX_BUILT_ROWS {
            return Err(format!(
                "step {step} {op:?}: built_range {built:?} ({} rows) exceeds bound {MAX_BUILT_ROWS}",
                built.len()
            ));
        }
    }

    Ok(())
}

fn run_suite(cx: &mut TestAppContext, mode: TreeSelectionMode) {
    for seed in selected_seeds(FIXED_SEEDS) {
        let mut rng = Rng(seed);
        let ops = random_ops(&mut rng, DEFAULT_OPS_PER_SEED);
        if run_ops(cx, mode, &ops).is_err() {
            let (len, err) = minimize_prefix(&ops, |prefix| run_ops(cx, mode, prefix));
            panic!(
                "random_tree_view ({mode:?}) failed\nseed=0x{seed:016x} ({seed}) prefix_len={len}\n{err}\noperations:\n{}",
                format_ops(&ops[..len])
            );
        }
    }
}

#[gpui::test]
fn random_tree_view_single_matches_model(cx: &mut TestAppContext) {
    run_suite(cx, TreeSelectionMode::Single);
}

#[gpui::test]
fn random_tree_view_multiple_matches_model(cx: &mut TestAppContext) {
    run_suite(cx, TreeSelectionMode::Multiple);
}
