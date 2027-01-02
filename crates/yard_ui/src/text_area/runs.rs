//! The text area's AccessKit text runs, in the text's logical order, and the
//! selection as run positions.
//!
//! One pass over the value's graphemes builds every run: each grapheme goes
//! whole to the run of the visual row its start is on, so a wrap inside a
//! cluster never publishes a slot inside it. A row of more than 255 slots is
//! split into runs linked on the same line, and a grapheme of more than 255
//! bytes is published as pieces that end on character boundaries. Runs and
//! their AccessKit nodes are built once per text revision and layout, and only
//! when they are asked for.

use super::layout::{Affinity, Layout, LayoutKey};
use crate::text_input::editing::{Class, class};
use gpui::{
    Pixels, SharedString,
    accesskit::{Node, NodeId, Role, TextPosition, TextSelection},
};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    rc::Rc,
};
use unicode_segmentation::UnicodeSegmentation;

/// A run endpoint: the run's index in logical order and the slot in it,
/// which may be the run's length.
pub(crate) type Endpoint = (usize, usize);

/// AccessKit indexes a run's characters, and counts their bytes, in a byte.
const SLOTS: usize = u8::MAX as usize;

/// One AccessKit text run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunInfo {
    /// Stable while the run's logical line keeps its index and its text.
    pub id_key: u64,
    /// The run's text, with the `LF` on the run that ends a logical line.
    pub text: String,
    /// The bytes of each slot: a grapheme, or a piece of a long one.
    pub character_lengths: Vec<u8>,
    /// The slots where words start, within this run.
    pub word_starts: Vec<u8>,
    /// The bytes the run covers, with its `LF`.
    start: usize,
    end: usize,
    /// Where a caret at the run's end lands: its end, or the start of the
    /// grapheme the run ends inside.
    end_snap: usize,
    /// The visual row the run is on.
    row: usize,
    /// Where each slot starts, and where a caret at it lands: the start of
    /// its grapheme.
    piece_starts: Vec<usize>,
    piece_snaps: Vec<usize>,
    /// The runs before and after on the same visual row.
    previous_on_line: Option<usize>,
    next_on_line: Option<usize>,
}

impl RunInfo {
    fn new(start: usize, row: usize) -> Self {
        Self {
            id_key: 0,
            text: String::new(),
            character_lengths: Vec::new(),
            word_starts: Vec::new(),
            start,
            end: start,
            end_snap: start,
            row,
            piece_starts: Vec::new(),
            piece_snaps: Vec::new(),
            previous_on_line: None,
            next_on_line: None,
        }
    }

    fn ends_line(&self) -> bool {
        self.text.ends_with('\n')
    }

    /// Adds one slot: `piece`, starting at `start`, of the grapheme that
    /// starts at `grapheme_start` and ends at `grapheme_end`.
    fn push_piece(
        &mut self,
        start: usize,
        piece: &str,
        (grapheme_start, grapheme_end): (usize, usize),
        word_start: bool,
    ) {
        if word_start && let Ok(slot) = u8::try_from(self.character_lengths.len()) {
            self.word_starts.push(slot);
        }
        self.piece_starts.push(start);
        self.piece_snaps.push(grapheme_start);
        self.character_lengths.push(piece.len() as u8);
        self.text.push_str(piece);
        self.end = start + piece.len();
        // A run that ends inside a grapheme ends, for a caret, at its start.
        self.end_snap = if self.end == grapheme_end {
            self.end
        } else {
            grapheme_start
        };
    }
}

/// A grapheme's slots: itself, or pieces of at most 255 bytes that end on
/// character boundaries.
fn pieces(grapheme: &str) -> impl Iterator<Item = std::ops::Range<usize>> {
    let mut start = 0;
    std::iter::from_fn(move || {
        if start == grapheme.len() {
            return None;
        }
        let mut end = (start + SLOTS).min(grapheme.len());
        while !grapheme.is_char_boundary(end) {
            end -= 1;
        }
        let piece = start..end;
        start = end;
        Some(piece)
    })
}

/// Each logical line's text hash and generation, from the last build. A
/// line keeps its generation, and so its runs' ids, while its index and text
/// stay the same.
#[derive(Default)]
struct Generations {
    lines: Vec<(u64, u64)>,
    next: u64,
}

impl Generations {
    fn of(&mut self, line: usize, text: &str, previous: &[(u64, u64)]) -> u64 {
        let mut hasher = DefaultHasher::new();
        text.hash(&mut hasher);
        let hash = hasher.finish();
        let generation = match previous.get(line) {
            Some((previous, generation)) if *previous == hash => *generation,
            _ => {
                self.next += 1;
                self.next
            }
        };
        self.lines.push((hash, generation));
        generation
    }
}

/// Builds every run in one pass over the value's graphemes. Returns the runs
/// and the bytes examined.
fn build(
    layout: &Layout,
    text: &str,
    visible_rows: usize,
    generations: &mut Generations,
) -> (Vec<RunInfo>, usize) {
    let previous = std::mem::take(&mut generations.lines);
    let mut graphemes = text.grapheme_indices(true).peekable();
    #[cfg(any(test, feature = "test-support"))]
    let mut scanned = 0;
    let mut runs: Vec<RunInfo> = Vec::new();
    for line in 0..layout.line_count() {
        let visual_rows = layout.rows_of_line(line);
        if visual_rows.start >= visible_rows {
            break;
        }
        let bytes = layout.line_bytes(line);
        let generation = generations.of(line, &text[bytes.clone()], &previous);
        let first_run = runs.len();
        // Rows in byte order: right-to-left rows are put back in it.
        let mut rows: Vec<usize> = visual_rows.collect();
        rows.sort_by_key(|row| layout.row_range(*row).start);
        let mut row = 0;
        let mut previous_class = None;
        let mut current: Option<RunInfo> = None;
        while let Some(&(start, grapheme)) = graphemes.peek() {
            let lf = start == bytes.end && grapheme == "\n";
            if start >= bytes.end && !lf {
                break;
            }
            graphemes.next();
            #[cfg(any(test, feature = "test-support"))]
            {
                scanned += grapheme.len();
            }
            if !lf {
                while row + 1 < rows.len() && start >= layout.row_range(rows[row]).end {
                    row += 1;
                }
            }
            let visual_row = rows[row];
            let kind = class(grapheme);
            let word_start = kind != Class::Space && previous_class != Some(kind);
            previous_class = Some(kind);
            if visual_row >= visible_rows {
                if lf {
                    break;
                }
                continue;
            }
            // The real, scalar-aligned pieces decide what fits.
            let piece_count = if grapheme.len() <= SLOTS {
                1
            } else {
                pieces(grapheme).count()
            };
            let fits = current.as_ref().is_some_and(|run| {
                run.character_lengths.len() + piece_count <= SLOTS && (run.row == visual_row || lf)
            });
            if !fits {
                next_run(&mut current, &mut runs, start, visual_row);
            }
            let bounds = (start, start + grapheme.len());
            for (index, piece) in pieces(grapheme).enumerate() {
                if current
                    .as_ref()
                    .is_some_and(|run| run.character_lengths.len() == SLOTS)
                {
                    // A grapheme larger than a run continues in the next run on
                    // the same line.
                    next_run(&mut current, &mut runs, start + piece.start, visual_row);
                }
                if let Some(run) = &mut current {
                    run.push_piece(
                        start + piece.start,
                        &grapheme[piece],
                        bounds,
                        word_start && index == 0,
                    );
                }
            }
            if lf {
                break;
            }
        }
        runs.extend(current.take());
        if runs.len() == first_run && rows[0] < visible_rows {
            // An empty line still has a run to hold the caret.
            runs.push(RunInfo::new(bytes.start, rows[0]));
        }
        // A run keeps its id while its line's text and its own span are the
        // same; a reflow that moves the span gives it a new one.
        for run in &mut runs[first_run..] {
            let mut hasher = DefaultHasher::new();
            (generation, run.start - bytes.start, run.end - bytes.start).hash(&mut hasher);
            run.id_key = hasher.finish();
        }
    }
    #[cfg(any(test, feature = "test-support"))]
    return (runs, scanned);
    #[cfg(not(any(test, feature = "test-support")))]
    (runs, 0)
}

/// Ends the current run and starts one at `start` on `row`, linked to the
/// one before when both are on the same row.
fn next_run(current: &mut Option<RunInfo>, runs: &mut Vec<RunInfo>, start: usize, row: usize) {
    let same_row = current.as_ref().is_some_and(|run| run.row == row);
    runs.extend(current.take());
    let mut run = RunInfo::new(start, row);
    if same_row {
        let previous = runs.len() - 1;
        run.previous_on_line = Some(previous);
        runs[previous].next_on_line = Some(previous + 1);
    }
    *current = Some(run);
}

/// What runs are built from.
#[derive(Clone, Debug, PartialEq)]
struct RunsKey {
    revision: u64,
    visible_rows: usize,
    width: Pixels,
    font_size: Pixels,
    font: gpui::Font,
}

impl RunsKey {
    fn of(revision: u64, visible_rows: usize, key: &LayoutKey) -> Self {
        Self {
            revision,
            visible_rows,
            width: key.width,
            font_size: key.font_size,
            font: key.font.clone(),
        }
    }
}

/// Runs of one revision and layout, with their prepared nodes.
struct Built {
    key: RunsKey,
    runs: Rc<Vec<RunInfo>>,
    nodes: Rc<Vec<Node>>,
}

/// The ids last published to assistive technology, and what they were
/// built from. Requests are resolved against them only.
struct Published {
    key: RunsKey,
    ids: Vec<NodeId>,
}

/// Run nodes with their ids, in logical order, and the parent's selection.
type PublishedNodes = (Vec<(NodeId, Node)>, Option<TextSelection>);

/// The latest frame's text and the visual rows it exposes.
struct Source {
    layout: Rc<Layout>,
    value: SharedString,
    key: RunsKey,
}

/// The accessibility state the frame and the AccessKit callback share. Each
/// frame updates the source; the runs are built from it on first use.
#[derive(Default)]
pub(crate) struct A11yRuns {
    source: Option<Source>,
    /// The selection's anchor and caret offsets, and the caret's row.
    selection: (usize, usize, Affinity),
    built: Option<Built>,
    generations: Generations,
    #[cfg(any(test, feature = "test-support"))]
    builds: usize,
    #[cfg(any(test, feature = "test-support"))]
    scanned: usize,
    published: Option<Published>,
}

impl A11yRuns {
    pub(crate) fn set_source(
        &mut self,
        layout: Rc<Layout>,
        value: SharedString,
        revision: u64,
        visible_rows: usize,
    ) {
        let key = RunsKey::of(revision, visible_rows, &layout.key);
        self.source = Some(Source { layout, value, key });
    }

    pub(crate) fn set_selection(&mut self, anchor: usize, caret: usize, affinity: Affinity) {
        self.selection = (anchor, caret, affinity);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn builds(&self) -> usize {
        self.builds
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn scanned(&self) -> usize {
        self.scanned
    }

    fn key(&self) -> Option<RunsKey> {
        Some(self.source.as_ref()?.key.clone())
    }

    fn built(&mut self) -> Option<&Built> {
        let key = self.key()?;
        if self.built.as_ref().is_none_or(|built| built.key != key) {
            let source = self.source.as_ref()?;
            let (runs, scanned) = build(
                &source.layout,
                &source.value,
                key.visible_rows,
                &mut self.generations,
            );
            #[cfg(any(test, feature = "test-support"))]
            {
                self.scanned += scanned;
                self.builds += 1;
            }
            #[cfg(not(any(test, feature = "test-support")))]
            let _ = scanned;
            let nodes = runs.iter().map(node).collect();
            tracing::trace!(runs = runs.len(), "text area accessibility runs built");
            self.built = Some(Built {
                key,
                runs: Rc::new(runs),
                nodes: Rc::new(nodes),
            });
        }
        self.built.as_ref()
    }

    /// The runs of the latest source, built once per revision and layout.
    pub(crate) fn runs(&mut self) -> Option<Rc<Vec<RunInfo>>> {
        self.built().map(|built| built.runs.clone())
    }

    fn layout(&self) -> Option<Rc<Layout>> {
        self.source.as_ref().map(|source| source.layout.clone())
    }

    /// The run position of `offset` on the row `affinity` picks. An offset
    /// on an unexposed row maps to the nearest preceding exposed endpoint,
    /// or to the first exposed position if no run precedes it.
    fn endpoint(layout: &Layout, runs: &[RunInfo], offset: usize, affinity: Affinity) -> Endpoint {
        let row = layout.row_of(offset, affinity);
        let index = runs
            .partition_point(|run| run.start <= offset)
            .saturating_sub(1);
        // At a run boundary the offset ends one run and starts the next: the
        // caret's row decides.
        let index = if index > 0
            && runs[index].start == offset
            && runs[index - 1].end == offset
            && runs[index].row != row
            && runs[index - 1].row == row
        {
            index - 1
        } else {
            index
        };
        let run = &runs[index];
        let slot = if offset >= run.end {
            run.character_lengths.len()
        } else {
            run.piece_starts.partition_point(|start| *start < offset)
        };
        (index, slot)
    }

    /// The anchor and the focus as run positions. A caret keeps its row at a
    /// soft wrap; a selection's anchor takes the row after it.
    pub(super) fn selection(&mut self) -> Option<(Endpoint, Endpoint)> {
        let runs = self.runs()?;
        if runs.is_empty() {
            return None;
        }
        let layout = self.layout()?;
        let (anchor, caret, affinity) = self.selection;
        let focus = Self::endpoint(&layout, &runs, caret, affinity);
        let anchor = if anchor == caret {
            focus
        } else {
            Self::endpoint(&layout, &runs, anchor, Affinity::Downstream)
        };
        Some((anchor, focus))
    }

    /// The byte offset of a run position, and the caret's row there, or
    /// `None` when the run or the slot does not exist. A slot inside a long
    /// grapheme lands at the grapheme's start.
    pub(crate) fn resolve(&mut self, (run, slot): Endpoint) -> Option<(usize, Affinity)> {
        let runs = self.runs()?;
        let info = runs.get(run)?;
        let len = info.character_lengths.len();
        if slot > len {
            return None;
        }
        let offset = if slot == len {
            info.end_snap
        } else {
            info.piece_snaps[slot]
        };
        let at_soft_end = slot == len && slot > 0 && !info.ends_line();
        let affinity = if at_soft_end {
            Affinity::Upstream
        } else {
            Affinity::Downstream
        };
        Some((offset, affinity))
    }

    /// The run a node of the last published tree belongs to, if that tree
    /// was built from the current text and layout.
    pub(crate) fn published_run(&mut self, node: NodeId) -> Result<usize, &'static str> {
        let current = self.key().ok_or("no layout")?;
        let published = self.published.as_ref().ok_or("nothing published")?;
        if published.key != current {
            return Err("the published runs are out of date");
        }
        published
            .ids
            .iter()
            .position(|id| *id == node)
            .ok_or("unknown text run")
    }

    /// The runs as AccessKit nodes with `id_of`'s ids, the selection, and the
    /// ids in logical order. The ids are recorded as published. Only copies
    /// the prepared nodes.
    pub(crate) fn nodes(&mut self, id_of: impl Fn(u64) -> NodeId) -> Option<PublishedNodes> {
        let built = self.built()?;
        let (key, runs, prepared) = (built.key.clone(), built.runs.clone(), built.nodes.clone());
        let ids: Vec<NodeId> = runs.iter().map(|run| id_of(run.id_key)).collect();
        let nodes = runs
            .iter()
            .zip(prepared.iter())
            .zip(&ids)
            .map(|((run, node), id)| {
                let mut node = node.clone();
                if let Some(previous) = run.previous_on_line {
                    node.set_previous_on_line(ids[previous]);
                }
                if let Some(next) = run.next_on_line {
                    node.set_next_on_line(ids[next]);
                }
                (*id, node)
            })
            .collect();
        let selection = self.selection().map(|(anchor, focus)| {
            let position = |(run, slot): Endpoint| TextPosition {
                node: ids[run],
                character_index: slot,
            };
            TextSelection {
                anchor: position(anchor),
                focus: position(focus),
            }
        });
        self.published = Some(Published { key, ids });
        Some((nodes, selection))
    }
}

/// A run's AccessKit node, without its links to other runs.
fn node(run: &RunInfo) -> Node {
    debug_assert!(
        run.character_lengths.len() <= SLOTS,
        "a run holds at most 255 slots"
    );
    let mut node = Node::new(Role::TextRun);
    node.set_value(run.text.clone());
    node.set_character_lengths(run.character_lengths.clone());
    node.set_word_starts(run.word_starts.clone());
    node
}

/// Builds the single-line variant of the text-run model from shaped positions.
pub(crate) fn single_line_node(text: &str, position: impl Fn(usize) -> f32) -> Node {
    let mut run = RunInfo::new(0, 0);
    let mut positions = Vec::new();
    let mut widths = Vec::new();
    let mut previous = None;
    for (start, grapheme) in text.grapheme_indices(true) {
        let kind = class(grapheme);
        let word_start = kind != Class::Space && previous != Some(kind);
        previous = Some(kind);
        for (index, piece) in pieces(grapheme).enumerate() {
            run.push_piece(
                start + piece.start,
                &grapheme[piece.clone()],
                (start, start + grapheme.len()),
                word_start && index == 0,
            );
            let x = position(start + piece.start);
            positions.push(x);
            widths.push((position(start + piece.end) - x).abs());
        }
    }
    let mut result = Node::new(Role::TextRun);
    result.set_value(run.text);
    result.set_character_lengths(run.character_lengths);
    result.set_word_starts(run.word_starts);
    result.set_character_positions(positions);
    result.set_character_widths(widths);
    result
}

/// Slot starts and grapheme-safe source boundaries for a single text run.
pub(crate) fn single_line_boundaries(text: &str, masked: bool) -> (Vec<usize>, Vec<usize>) {
    let mut starts = Vec::new();
    let mut snaps = Vec::new();
    for (start, grapheme) in text.grapheme_indices(true) {
        if masked {
            starts.push(start);
            snaps.push(start);
        } else {
            for piece in pieces(grapheme) {
                starts.push(start + piece.start);
                snaps.push(start);
            }
        }
    }
    starts.push(text.len());
    snaps.push(text.len());
    (starts, snaps)
}
