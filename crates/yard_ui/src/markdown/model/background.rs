use super::*;
use std::sync::Arc;

#[derive(PartialEq)]
pub(in crate::markdown) struct Signature {
    source: usize,
    value: SharedString,
    heading: usize,
    code: bool,
    muted: bool,
    mapping: Vec<(Range<usize>, Range<usize>)>,
    spans: Vec<(Range<usize>, crate::rich_text::SpanStyle)>,
    links: Vec<(Range<usize>, SharedString, SharedString)>,
}
pub(in crate::markdown) struct SourceLeaf {
    pub key: u64,
    pub source: usize,
    pub unchanged: bool,
    pub start: usize,
    pub value: SharedString,
    pub source_map: Vec<(Range<usize>, Range<usize>)>,
}
pub(in crate::markdown) struct Document {
    pub generation: u64,
    pub plain: String,
    pub source_leaves: Arc<Vec<SourceLeaf>>,
    pub blocks: Vec<ParsedBlock>,
    pub live_keys: std::collections::HashSet<u64>,
    pub signatures: Arc<HashMap<u64, Signature>>,
}
pub(in crate::markdown) struct ParsedBlock {
    key: u64,
    source: usize,
    range: Range<usize>,
    kind: Kind,
    children: Vec<ParsedBlock>,
    leaf: Option<ParsedLeaf>,
    task: Option<bool>,
    quoted: bool,
}
struct ParsedLeaf {
    key: u64,
    source: usize,
    start: usize,
    value: SharedString,
    parts: (Vec<Span>, String, bool),
    heading: usize,
    code: bool,
    muted: bool,
    source_map: Vec<(Range<usize>, Range<usize>)>,
    links: Vec<crate::rich_text::RichTextLink>,
    reuse: bool,
}
pub(in crate::markdown) fn parse(
    source: &str,
    generation: u64,
    previous: &HashMap<u64, Signature>,
    reason: &'static str,
) -> Document {
    let span = tracing::info_span!(
        "markdown-parse",
        bytes = source.len(),
        blocks = tracing::field::Empty
    );
    let _group = span.enter();
    tracing::debug!(reason, "full parse");
    let mut blocks = super::parse(source, generation);
    span.record("blocks", blocks.len());
    let mut plain = String::new();
    for block in &mut blocks {
        if block.has_text() && !plain.is_empty() {
            plain.push_str("\n\n");
        }
        block.project(&mut plain);
    }
    let mut signatures = HashMap::new();
    let mut source_leaves = Vec::new();
    let mut live_keys = std::collections::HashSet::new();
    let blocks = blocks
        .into_iter()
        .map(|b| {
            transfer(
                b,
                previous,
                &mut signatures,
                &mut live_keys,
                &mut source_leaves,
            )
        })
        .collect();
    Document {
        generation,
        plain,
        source_leaves: Arc::new(source_leaves),
        blocks,
        live_keys,
        signatures: Arc::new(signatures),
    }
}
fn transfer(
    block: Block,
    previous: &HashMap<u64, Signature>,
    signatures: &mut HashMap<u64, Signature>,
    live_keys: &mut std::collections::HashSet<u64>,
    source_leaves: &mut Vec<SourceLeaf>,
) -> ParsedBlock {
    live_keys.insert(block.key);
    live_keys.insert(crate::a11y_producer::synthetic(gpui::accesskit::NodeId(block.key), "copy").0);
    let leaf = block.leaf.map(|leaf| {
        let leaf = Rc::try_unwrap(leaf).ok().expect("unshared parse result");
        for index in 0..leaf.links.len() {
            live_keys.insert(
                crate::a11y_producer::synthetic(gpui::accesskit::NodeId(leaf.key), ("link", index))
                    .0,
            );
        }
        let signature = Signature {
            source: leaf.source,
            value: leaf.value.clone(),
            heading: leaf.heading,
            code: leaf.code,
            muted: leaf.muted,
            mapping: leaf.source_map.clone(),
            spans: leaf
                .content
                .span_snapshot()
                .1
                .map(|span| (span.range, span.style))
                .collect(),
            links: leaf
                .links
                .iter()
                .map(|link| (link.range.clone(), link.url.clone(), link.label.clone()))
                .collect(),
        };
        let reuse = previous.get(&leaf.key) == Some(&signature);
        signatures.insert(leaf.key, signature);
        if !leaf.value.is_empty() {
            source_leaves.push(SourceLeaf {
                key: leaf.key,
                source: leaf.source,
                unchanged: reuse,
                start: leaf.start,
                value: leaf.value.clone(),
                source_map: leaf.source_map.clone(),
            });
        }
        ParsedLeaf {
            key: leaf.key,
            source: leaf.source,
            start: leaf.start,
            value: leaf.value,
            parts: leaf.content.into_markdown_parts(),
            heading: leaf.heading,
            code: leaf.code,
            muted: leaf.muted,
            source_map: leaf.source_map,
            links: leaf.links,
            reuse,
        }
    });
    ParsedBlock {
        key: block.key,
        source: block.source,
        range: block.range,
        kind: block.kind,
        children: block
            .children
            .into_iter()
            .map(|b| transfer(b, previous, signatures, live_keys, source_leaves))
            .collect(),
        leaf,
        task: block.task,
        quoted: block.quoted,
    }
}
impl ParsedBlock {
    pub(in crate::markdown) fn bind(self, old: &HashMap<u64, Rc<Leaf>>) -> Block {
        let leaf = self.leaf.map(|leaf| {
            let focus = old
                .get(&leaf.key)
                .map(|old| old.focus.take())
                .unwrap_or_default();
            let old = old.get(&leaf.key).filter(|_| leaf.reuse);
            if let Some(old) = old
                && old.start == leaf.start
            {
                *old.focus.borrow_mut() = focus;
                return old.clone();
            }
            Rc::new(Leaf {
                key: leaf.key,
                source: leaf.source,
                start: leaf.start,
                value: leaf.value,
                content: RichText::from_markdown_parts(leaf.parts).color(
                    if leaf.muted || leaf.heading == 6 {
                        TextColor::Muted
                    } else {
                        TextColor::Default
                    },
                ),
                heading: leaf.heading,
                code: leaf.code,
                muted: leaf.muted,
                cache: RefCell::new(
                    old.map(|old| old.cache.borrow().clone())
                        .unwrap_or_default(),
                ),
                style: RefCell::new(old.and_then(|old| old.style.take())),
                final_width: Cell::new(old.and_then(|old| old.final_width.get())),
                frame: RefCell::new(old.and_then(|old| old.frame.take())),
                clip: Cell::new(old.and_then(|old| old.clip.get())),
                runs: RefCell::new(old.map(|old| old.runs.take()).unwrap_or_default()),
                focus: RefCell::new(focus),
                align: Cell::new(old.map_or(TextAlign::Left, |old| old.align.get())),
                source_map: leaf.source_map,
                links: leaf.links,
            })
        });
        Block {
            key: self.key,
            source: self.source,
            range: self.range,
            kind: self.kind,
            children: self.children.into_iter().map(|b| b.bind(old)).collect(),
            leaf,
            task: self.task,
            quoted: self.quoted,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resolving_an_earlier_reference_preserves_later_layout_when_plain_offsets_move() {
        let source = "[word][ref]\n\nstable";
        let before = parse(source, 1, &HashMap::new(), "set-text");
        let after = parse(
            &format!("{source}\n\n[ref]: u"),
            1,
            &before.signatures,
            "append",
        );
        let first = before.blocks[1].leaf.as_ref().unwrap();
        let second = after.blocks[1].leaf.as_ref().unwrap();
        assert_ne!(first.start, second.start);
        assert!(second.reuse);
    }
}
