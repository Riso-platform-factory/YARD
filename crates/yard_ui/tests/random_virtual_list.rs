#[path = "support/random.rs"]
mod random;
#[path = "support/virtual_list.rs"]
mod support;

use gpui::{AppContext, ElementId, Entity, InteractiveElement, Styled, TestAppContext, div, px};
use random::{Rng, format_ops, minimize_prefix, selected_seeds};
use std::{cell::RefCell, rc::Rc};
use support::{assert_near, bounds, draw, open_list, wheel};
use yard_ui::{Reveal, VirtualList, VirtualListRow};

const FIXED_SEEDS: &[u64] = &[
    0x1029_3847_56af_becd,
    0x9e37_79b9_7f4a_7c15,
    0xc0ff_ee00_dead_beef,
    0x0000_0000_0000_0007,
    0x517c_c1b7_2722_0a95,
    0xe312_74fd_1022_6784,
    0x19d7_baa4_48a7_9118,
];
const DEFAULT_OPS_PER_SEED: usize = 65;
const VIEWPORT_W: f32 = 320.;
const VIEWPORT_H: f32 = 240.;
const HEIGHTS: &[f32] = &[24., 32., 48., 72., 120., 280.];
// Minimum row height is 24px (10 visible rows in 240px viewport). Allowing generous
// overdraw margin while still catching unbounded builds when list grows past 100 rows.
const MAX_BUILT_ROWS: usize = 48;

#[derive(Clone, Debug)]
enum Op {
    Push(Vec<f32>),
    Prepend(Vec<f32>),
    Splice {
        start: usize,
        end: usize,
        heights: Vec<f32>,
    },
    Reset(Vec<f32>),
    ChangeHeight {
        index: usize,
        height: f32,
    },
    ScrollToItem(usize),
    ScrollToEnd,
    WheelUp(f32),
    WheelDown(f32),
    SetKeepAtBottom(bool),
    PauseFollowing,
    SetActive {
        index: Option<usize>,
        reveal_nearest: bool,
    },
}

fn random_heights(rng: &mut Rng, max_len: usize) -> Vec<f32> {
    let len = if max_len == 0 {
        0
    } else {
        1 + rng.pick(max_len)
    };
    (0..len).map(|_| HEIGHTS[rng.pick(HEIGHTS.len())]).collect()
}

fn random_ops(rng: &mut Rng, count_steps: usize) -> Vec<Op> {
    let mut ops = Vec::with_capacity(count_steps);
    let mut est_len = 25usize;
    for _ in 0..count_steps {
        let op = match rng.pick(16) {
            0..=2 => {
                let hs = random_heights(rng, 5);
                est_len += hs.len();
                Op::Push(hs)
            }
            3..=4 => {
                let hs = random_heights(rng, 4);
                est_len += hs.len();
                Op::Prepend(hs)
            }
            5..=7 => {
                if rng.chance(1, 5) || est_len == 0 {
                    // Occasionally generate an invalid splice range.
                    let start = est_len + 1 + rng.pick(3);
                    let end = start + rng.pick(2);
                    Op::Splice {
                        start,
                        end,
                        heights: random_heights(rng, 2),
                    }
                } else if rng.chance(1, 6) {
                    let start = rng.pick(est_len + 1);
                    let end = start.saturating_sub(1);
                    if start > end {
                        Op::Splice {
                            start,
                            end,
                            heights: vec![],
                        }
                    } else {
                        Op::Splice {
                            start,
                            end: est_len + 2,
                            heights: vec![],
                        }
                    }
                } else {
                    let start = rng.pick(est_len + 1);
                    let remove_max = (est_len - start).min(4);
                    let end = start + rng.pick(remove_max + 1);
                    let heights = if rng.chance(1, 3) {
                        vec![]
                    } else {
                        random_heights(rng, 3)
                    };
                    est_len = est_len - (end - start) + heights.len();
                    Op::Splice {
                        start,
                        end,
                        heights,
                    }
                }
            }
            8 => {
                let len = match rng.pick(4) {
                    0 => 0,
                    1 => 1 + rng.pick(3),
                    _ => 12 + rng.pick(24),
                };
                est_len = len;
                Op::Reset((0..len).map(|_| HEIGHTS[rng.pick(HEIGHTS.len())]).collect())
            }
            9 => {
                let idx = if est_len == 0 { 0 } else { rng.pick(est_len) };
                Op::ChangeHeight {
                    index: idx,
                    height: HEIGHTS[rng.pick(HEIGHTS.len())],
                }
            }
            10 => {
                let idx = if est_len == 0 { 0 } else { rng.pick(est_len) };
                Op::ScrollToItem(idx)
            }
            11 => Op::ScrollToEnd,
            12 => Op::WheelUp(30. + (rng.pick(5) as f32) * 40.),
            13 => Op::WheelDown(30. + (rng.pick(5) as f32) * 40.),
            14 => {
                if rng.chance(2, 3) {
                    Op::SetKeepAtBottom(rng.chance(1, 2))
                } else {
                    Op::PauseFollowing
                }
            }
            _ => {
                let idx = if rng.chance(1, 8) || est_len == 0 {
                    None
                } else {
                    Some(rng.pick(est_len))
                };
                Op::SetActive {
                    index: idx,
                    reveal_nearest: rng.chance(1, 2),
                }
            }
        };
        ops.push(op);
    }
    ops
}

struct Model {
    rows: Vec<(u64, f32)>,
    next_id: u64,
    active: Option<usize>,
    active_moved: bool,
    keep_at_bottom: bool,
    following: bool,
}

impl Model {
    fn new(heights: Vec<f32>) -> Self {
        let mut next_id = 1u64;
        let rows: Vec<_> = heights
            .into_iter()
            .map(|h| {
                let id = next_id;
                next_id += 1;
                (id, h)
            })
            .collect();
        let active = (!rows.is_empty()).then_some(0);
        Self {
            rows,
            next_id,
            active,
            active_moved: false,
            keep_at_bottom: false,
            following: false,
        }
    }

    fn alloc(&mut self, heights: &[f32]) -> Vec<(u64, f32)> {
        heights
            .iter()
            .map(|&h| {
                let id = self.next_id;
                self.next_id += 1;
                (id, h)
            })
            .collect()
    }

    fn total_height(&self) -> f32 {
        self.rows.iter().map(|(_, h)| *h).sum()
    }

    fn default_active(&self) -> Option<usize> {
        self.rows
            .len()
            .checked_sub(1)
            .map(|last| if self.keep_at_bottom { last } else { 0 })
    }

    fn active_after_edit(&self, shifted: Option<usize>) -> Option<usize> {
        self.rows.len().checked_sub(1).map(|last| {
            if !self.active_moved && self.following {
                last
            } else {
                shifted.unwrap_or(0).min(last)
            }
        })
    }
}

fn check_near_err(actual: f32, expected: f32, tol: f32, msg: &str) -> Result<(), String> {
    if (actual - expected).abs() > tol {
        Err(format!(
            "{msg}: actual {actual:.2} vs expected {expected:.2} (tol {tol})"
        ))
    } else {
        Ok(())
    }
}

fn run_ops(base_cx: &mut TestAppContext, ops: &[Op]) -> Result<(), String> {
    let mut app = base_cx.new_app();
    let initial_heights = vec![32., 48., 24., 72., 32., 48., 24., 120., 32., 48., 24., 72.];
    let mut model = Model::new(initial_heights);
    let data = Rc::new(RefCell::new(model.rows.clone()));
    let built_ids: Rc<RefCell<Vec<(usize, u64)>>> = Rc::new(RefCell::new(Vec::new()));

    let list: Entity<VirtualList> = app.update(|cx| {
        yard_ui::init(cx);
        let id_data = data.clone();
        let render_data = data.clone();
        let built_log = built_ids.clone();
        let count = data.borrow().len();
        cx.new(|cx| {
            VirtualList::new(
                "random-virtual-list",
                "Random virtual list",
                count,
                move |index, _| ElementId::Integer(id_data.borrow()[index].0),
                move |index, _, _, _| {
                    let (id, h) = render_data.borrow()[index];
                    built_log.borrow_mut().push((index, id));
                    VirtualListRow::new(
                        div()
                            .debug_selector(move || format!("ROW/{id}"))
                            .w_full()
                            .h(px(h)),
                    )
                },
                cx,
            )
        })
    });

    let mut visual = open_list(&mut app, list.clone(), VIEWPORT_W, VIEWPORT_H);
    built_ids.borrow_mut().clear();
    draw(&mut visual);

    for (step, op) in ops.iter().enumerate() {
        let prev_area = bounds(&mut visual, "LIST");
        let prev_visible = visual.read(|cx| list.read(cx).visible_range());
        let prev_built = visual.read(|cx| list.read(cx).built_range());
        let prev_count = visual.read(|cx| list.read(cx).count());
        let prev_active = visual.read(|cx| list.read(cx).active_index());
        let prev_follow = visual.read(|cx| list.read(cx).is_following_bottom());

        // Capture top anchor for prepend check.
        let prepend_anchor = if matches!(op, Op::Prepend(hs) if !hs.is_empty())
            && !prev_follow
            && prev_visible.start < prev_count
        {
            let anchor_id = data.borrow()[prev_visible.start].0;
            visual
                .debug_bounds(Box::leak(format!("ROW/{anchor_id}").into_boxed_str()))
                .map(|b| (anchor_id, b.top()))
        } else {
            None
        };

        let mut check_top_for_item: Option<u64> = None;
        let mut check_bottom_for_end = false;
        let mut check_following_exact: Option<bool> = None;

        match op {
            Op::Push(hs) => {
                let inserted = model.alloc(hs);
                let added = inserted.len();
                model.rows.extend(inserted);
                *data.borrow_mut() = model.rows.clone();
                let shifted = model.active;
                model.active = model.active_after_edit(shifted);
                visual.update(|_, cx| list.update(cx, |l, cx| l.push(added, cx)));
                if model.following && model.total_height() > VIEWPORT_H {
                    check_bottom_for_end = true;
                }
            }
            Op::Prepend(hs) => {
                let inserted = model.alloc(hs);
                let added = inserted.len();
                model.rows.splice(0..0, inserted);
                *data.borrow_mut() = model.rows.clone();
                let shifted = model.active.map(|i| i + added);
                model.active = model.active_after_edit(shifted);
                visual
                    .update(|_, cx| list.update(cx, |l, cx| l.prepend_keeping_position(added, cx)));
            }
            Op::Splice {
                start,
                end,
                heights,
            } => {
                let count = model.rows.len();
                let valid = *start <= *end && *end <= count;
                if valid {
                    let removed = end - start;
                    let inserted = model.alloc(heights);
                    let added = inserted.len();
                    model.rows.splice(*start..*end, inserted);
                    *data.borrow_mut() = model.rows.clone();
                    let active_removed = model.active.is_some_and(|i| (*start..*end).contains(&i));
                    let shifted = model.active.map(|i| {
                        if i >= *end {
                            i - removed + added
                        } else if active_removed {
                            *start
                        } else {
                            i
                        }
                    });
                    model.active = model.active_after_edit(shifted);
                    let res = visual
                        .update(|_, cx| list.update(cx, |l, cx| l.splice(*start..*end, added, cx)));
                    if res.is_err() {
                        return Err(format!("step {step} valid {op:?} was refused: {res:?}"));
                    }
                } else {
                    let res = visual.update(|_, cx| {
                        list.update(cx, |l, cx| l.splice(*start..*end, heights.len(), cx))
                    });
                    if res.is_ok() {
                        return Err(format!("step {step} invalid {op:?} was accepted"));
                    }
                    let (c, a, f, b) = visual.read(|cx| {
                        let l = list.read(cx);
                        (
                            l.count(),
                            l.active_index(),
                            l.is_following_bottom(),
                            l.built_range(),
                        )
                    });
                    if (c, a, f, &b) != (prev_count, prev_active, prev_follow, &prev_built) {
                        return Err(format!(
                            "step {step} refused {op:?} changed state: ({c},{a:?},{f},{b:?}) != ({prev_count},{prev_active:?},{prev_follow},{prev_built:?})"
                        ));
                    }
                    continue;
                }
            }
            Op::Reset(hs) => {
                model.rows = model.alloc(hs);
                *data.borrow_mut() = model.rows.clone();
                let shifted = model.active;
                model.active = model.active_after_edit(shifted);
                let count = model.rows.len();
                visual.update(|_, cx| list.update(cx, |l, cx| l.reset(count, cx)));
            }
            Op::ChangeHeight { index, height } => {
                if *index < model.rows.len() {
                    model.rows[*index].1 = *height;
                    *data.borrow_mut() = model.rows.clone();
                    visual.update(|_, cx| list.update(cx, |l, cx| l.remeasure_item(*index, cx)));
                    if model.following && model.total_height() > VIEWPORT_H {
                        check_bottom_for_end = true;
                    }
                }
            }
            Op::ScrollToItem(index) => {
                let count = model.rows.len();
                if *index < count && !(*index == count - 1 && model.following) {
                    model.following = false;
                    check_following_exact = Some(false);
                    check_top_for_item = Some(model.rows[*index].0);
                    visual.update(|_, cx| list.update(cx, |l, cx| l.scroll_to_item(*index, cx)));
                }
            }
            Op::ScrollToEnd => {
                if model.keep_at_bottom {
                    model.following = true;
                    check_following_exact = Some(true);
                }
                if model.total_height() > VIEWPORT_H {
                    check_bottom_for_end = true;
                }
                visual.update(|_, cx| list.update(cx, |l, cx| l.scroll_to_end(cx)));
            }
            Op::WheelUp(delta) => {
                let was_overflowing = model.total_height() > VIEWPORT_H;
                wheel(&mut visual, prev_area.center(), 0., *delta);
                if model.keep_at_bottom && was_overflowing {
                    let now_follow = visual.read(|cx| list.read(cx).is_following_bottom());
                    model.following = now_follow;
                }
            }
            Op::WheelDown(delta) => {
                wheel(&mut visual, prev_area.center(), 0., -*delta);
                if model.keep_at_bottom {
                    model.following = visual.read(|cx| list.read(cx).is_following_bottom());
                }
            }
            Op::SetKeepAtBottom(enabled) => {
                if model.keep_at_bottom != *enabled {
                    model.keep_at_bottom = *enabled;
                    model.following = *enabled;
                    if !model.active_moved {
                        model.active = model.default_active();
                    }
                    check_following_exact = Some(*enabled);
                }
                visual.update(|_, cx| list.update(cx, |l, cx| l.set_keep_at_bottom(*enabled, cx)));
            }
            Op::PauseFollowing => {
                model.following = false;
                check_following_exact = Some(false);
                visual.update(|_, cx| list.update(cx, |l, cx| l.pause_following(cx)));
            }
            Op::SetActive {
                index,
                reveal_nearest,
            } => {
                model.active_moved = true;
                let clamped = model
                    .rows
                    .len()
                    .checked_sub(1)
                    .and_then(|last| index.map(|i| i.min(last)));
                if *reveal_nearest
                    && model.following
                    && let Some(target) = clamped
                {
                    let last = model.rows.len() - 1;
                    let moved_up = model.active.is_some_and(|prev| target < prev);
                    let below: f32 = model.rows[target..].iter().map(|(_, h)| *h).sum();
                    if moved_up || (target != last && below > VIEWPORT_H + 1.0) {
                        // Moving the active row up pauses following even when the end stays in
                        // view; any other reveal pauses when it scrolls the end out of view.
                        model.following = false;
                        check_following_exact = Some(false);
                    } else if target == last || below <= VIEWPORT_H - 1.0 {
                        // A reveal that leaves the end in view without moving up keeps following.
                        check_following_exact = Some(true);
                    }
                }
                model.active = clamped;
                let reveal = if *reveal_nearest {
                    Reveal::Nearest
                } else {
                    Reveal::Keep
                };
                visual.update(|_, cx| list.update(cx, |l, cx| l.set_active(*index, reveal, cx)));
            }
        }

        built_ids.borrow_mut().clear();
        draw(&mut visual);
        // Settle a second draw in case deferred reveal or measurement ran.
        if check_top_for_item.is_some() || check_bottom_for_end {
            built_ids.borrow_mut().clear();
            draw(&mut visual);
        }

        let area = bounds(&mut visual, "LIST");
        let (count, active, built, visible, following) = visual.read(|cx| {
            let l = list.read(cx);
            (
                l.count(),
                l.active_index(),
                l.built_range(),
                l.visible_range(),
                l.is_following_bottom(),
            )
        });

        if count != model.rows.len() {
            return Err(format!(
                "step {step} {op:?}: count {count} != expected {}",
                model.rows.len()
            ));
        }
        if active != model.active {
            return Err(format!(
                "step {step} {op:?}: active {active:?} != expected {:?}",
                model.active
            ));
        }
        if let Some(expected_follow) = check_following_exact
            && following != expected_follow
        {
            return Err(format!(
                "step {step} {op:?}: is_following_bottom {following} != expected {expected_follow}"
            ));
        }
        if built.start > built.end || built.end > count {
            return Err(format!(
                "step {step} {op:?}: invalid built_range {built:?} for count {count}"
            ));
        }
        if visible.start > visible.end || visible.end > count {
            return Err(format!(
                "step {step} {op:?}: invalid visible_range {visible:?} for count {count}"
            ));
        }
        if !visible.is_empty() && (built.start > visible.start || built.end < visible.end) {
            return Err(format!(
                "step {step} {op:?}: visible_range {visible:?} not covered by built_range {built:?}"
            ));
        }
        if built.len() > MAX_BUILT_ROWS {
            return Err(format!(
                "step {step} {op:?}: built_range {built:?} ({} rows) exceeds bound {MAX_BUILT_ROWS}",
                built.len()
            ));
        }

        // Verify drawn row identities match the model.
        for &(ix, id) in built_ids.borrow().iter() {
            let Some((expected_id, _)) = model.rows.get(ix) else {
                return Err(format!(
                    "step {step} {op:?}: built out-of-range row index {ix} (count={count})"
                ));
            };
            if id != *expected_id {
                return Err(format!(
                    "step {step} {op:?}: built row {ix} has id {id}, expected {expected_id}"
                ));
            }
        }
        for ix in visible.clone() {
            let expected_id = model.rows[ix].0;
            let key: &'static str = Box::leak(format!("ROW/{expected_id}").into_boxed_str());
            if visual.debug_bounds(key).is_none() {
                return Err(format!(
                    "step {step} {op:?}: visible row index {ix} (id={expected_id}) has no debug bounds"
                ));
            }
        }

        // Position promises from the contract.
        if !model.rows.is_empty() && model.total_height() <= VIEWPORT_H {
            let first_id = model.rows[0].0;
            let key: &'static str = Box::leak(format!("ROW/{first_id}").into_boxed_str());
            if let Some(first_bounds) = visual.debug_bounds(key) {
                check_near_err(
                    f32::from(first_bounds.top()),
                    f32::from(area.top()),
                    1.0,
                    &format!("step {step} {op:?}: short list must start at top"),
                )?;
            }
        }

        if check_bottom_for_end && !model.rows.is_empty() && model.total_height() > VIEWPORT_H {
            let last_id = model.rows.last().unwrap().0;
            let key: &'static str = Box::leak(format!("ROW/{last_id}").into_boxed_str());
            let last_bounds = visual.debug_bounds(key).ok_or_else(|| {
                format!("step {step} {op:?}: expected last row {last_id} to be drawn at bottom")
            })?;
            check_near_err(
                f32::from(last_bounds.bottom()),
                f32::from(area.bottom()),
                1.5,
                &format!("step {step} {op:?}: last row bottom must sit at viewport bottom"),
            )?;
        }

        if let Some(target_id) = check_top_for_item {
            let ix = model
                .rows
                .iter()
                .position(|(id, _)| *id == target_id)
                .unwrap();
            let below: f32 = model.rows[ix..].iter().map(|(_, h)| *h).sum();
            let key: &'static str = Box::leak(format!("ROW/{target_id}").into_boxed_str());
            let target_bounds = visual.debug_bounds(key).ok_or_else(|| {
                format!("step {step} {op:?}: scroll_to_item target {target_id} (ix={ix}) not drawn")
            })?;
            if below >= VIEWPORT_H {
                check_near_err(
                    f32::from(target_bounds.top()),
                    f32::from(area.top()),
                    1.5,
                    &format!(
                        "step {step} {op:?}: scroll_to_item({ix}) should align row top with viewport top"
                    ),
                )?;
            } else if model.total_height() > VIEWPORT_H {
                let last_id = model.rows.last().unwrap().0;
                let last_key: &'static str = Box::leak(format!("ROW/{last_id}").into_boxed_str());
                if let Some(last_bounds) = visual.debug_bounds(last_key) {
                    check_near_err(
                        f32::from(last_bounds.bottom()),
                        f32::from(area.bottom()),
                        1.5,
                        &format!(
                            "step {step} {op:?}: scroll_to_item({ix}) near end should align last row bottom"
                        ),
                    )?;
                }
            }
        }

        if let Some((anchor_id, before_top)) = prepend_anchor {
            let key: &'static str = Box::leak(format!("ROW/{anchor_id}").into_boxed_str());
            if let Some(after) = visual.debug_bounds(key)
                && model.total_height() > VIEWPORT_H
                && let Some(ix) = model.rows.iter().position(|(id, _)| *id == anchor_id)
            {
                let below: f32 = model.rows[ix..].iter().map(|(_, h)| *h).sum();
                let expected_top = f32::from(before_top).max(f32::from(area.bottom()) - below);
                check_near_err(
                    f32::from(after.top()),
                    expected_top,
                    1.0,
                    &format!(
                        "step {step} {op:?}: prepend_keeping_position moved anchor row {anchor_id}"
                    ),
                )?;
            }
        }

        // Suppress unused helper warning if assert_near isn't hit directly.
        let _ = assert_near;
    }

    Ok(())
}

#[gpui::test]
fn random_virtual_list_operations_match_model(cx: &mut TestAppContext) {
    for seed in selected_seeds(FIXED_SEEDS) {
        let mut rng = Rng(seed);
        let ops = random_ops(&mut rng, DEFAULT_OPS_PER_SEED);
        if run_ops(cx, &ops).is_err() {
            let (len, err) = minimize_prefix(&ops, |prefix| run_ops(cx, prefix));
            panic!(
                "random_virtual_list failed\nseed=0x{seed:016x} ({seed}) prefix_len={len}\n{err}\noperations:\n{}",
                format_ops(&ops[..len])
            );
        }
    }
}
