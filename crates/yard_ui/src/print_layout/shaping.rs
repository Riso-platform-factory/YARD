use krilla::text::{GlyphId, KrillaGlyph};
use rustybuzz::{BufferClusterLevel, BufferFlags, Direction, UnicodeBuffer};
use unicode_bidi::{BidiClass, bidi_class};
use unicode_properties::{EmojiStatus, UnicodeEmoji};

use super::{BODY_PT, PageRun, Refused, ShapedGlyph, SpanStyle};

#[derive(Clone, Copy, Debug)]
pub(super) struct Face(usize);

impl Face {
    pub(super) const FONTS: [&'static [u8]; 8] = [
        include_bytes!("../../assets/fonts/ibm-plex-sans/IBMPlexSans-Regular.ttf"),
        include_bytes!("../../assets/fonts/ibm-plex-sans/IBMPlexSans-Italic.ttf"),
        include_bytes!("../../assets/fonts/ibm-plex-sans/IBMPlexSans-SemiBold.ttf"),
        include_bytes!("../../assets/fonts/ibm-plex-sans/IBMPlexSans-SemiBoldItalic.ttf"),
        include_bytes!("../../assets/fonts/lilex/Lilex-Regular.ttf"),
        include_bytes!("../../assets/fonts/lilex/Lilex-Italic.ttf"),
        include_bytes!("../../assets/fonts/lilex/Lilex-Bold.ttf"),
        include_bytes!("../../assets/fonts/lilex/Lilex-BoldItalic.ttf"),
    ];

    fn for_style(style: SpanStyle) -> Self {
        Self(4 * usize::from(style.code) + 2 * usize::from(style.bold) + usize::from(style.italic))
    }

    pub(super) fn index(self) -> usize {
        self.0
    }

    pub(super) fn bytes(self) -> &'static [u8] {
        Self::FONTS[self.0]
    }
}

pub(super) fn validate_text(text: &str) -> Result<(), Refused> {
    for ch in text.chars() {
        if matches!(bidi_class(ch), BidiClass::R | BidiClass::AL | BidiClass::AN)
            || matches!(ch, '\u{061C}' | '\u{200E}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
        {
            return Err(Refused::UnsupportedScript);
        }
        if (ch.is_control() && !matches!(ch, '\n' | '\u{000B}' | '\u{000C}'))
            || matches!(
                ch,
                '\u{200C}' | '\u{200D}' | '\u{20E3}' | '\u{FE00}'..='\u{FE0F}'
                    | '\u{E0020}'..='\u{E007F}' | '\u{E0100}'..='\u{E01EF}'
            )
            || matches!(
                ch.emoji_status(),
                EmojiStatus::EmojiPresentation
                    | EmojiStatus::EmojiPresentationAndModifierBase
                    | EmojiStatus::EmojiPresentationAndEmojiComponent
                    | EmojiStatus::EmojiPresentationAndModifierAndEmojiComponent
            )
        {
            return Err(Refused::UnsupportedGlyph);
        }
    }
    Ok(())
}

#[cfg(feature = "test-support")]
thread_local! { pub(super) static SHAPE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

pub(super) struct Shaper([rustybuzz::Face<'static>; Face::FONTS.len()]);

impl Shaper {
    pub(super) fn new() -> Self {
        Self(Face::FONTS.map(|bytes| {
            rustybuzz::Face::from_slice(bytes, 0).expect("bundled print font must be readable")
        }))
    }

    pub(super) fn shape(&self, text: &str, style: SpanStyle) -> Result<PageRun, Refused> {
        #[cfg(feature = "test-support")]
        let before = SHAPE_COUNT.with(|count| count.get());
        let result = self
            .shape_until(text, style, &|| false)
            .map(|run| run.expect("uncancelled shaping"));
        #[cfg(feature = "test-support")]
        SHAPE_COUNT.with(|count| count.set(before));
        result
    }

    pub(super) fn shape_until(
        &self,
        text: &str,
        style: SpanStyle,
        should_stop: &dyn Fn() -> bool,
    ) -> Result<Option<PageRun>, Refused> {
        if should_stop() {
            return Ok(None);
        }
        #[cfg(feature = "test-support")]
        SHAPE_COUNT.with(|count| count.set(count.get() + 1));
        let face = Face::for_style(style);
        let font = &self.0[face.index()];
        let units = font.units_per_em() as f32;
        let mut glyphs = Vec::new();
        let mut width = 0.0;
        let mut offset = 0;
        while offset < text.len() {
            let mut budget = 1024;
            let (shaped, end, count) = loop {
                if should_stop() {
                    return Ok(None);
                }
                let end = text[offset..]
                    .char_indices()
                    .nth(budget)
                    .map_or(text.len(), |(index, _)| offset + index);
                let mut buffer = UnicodeBuffer::new();
                buffer.push_str(&text[offset..end]);
                buffer.set_pre_context(&text[..offset]);
                buffer.set_post_context(&text[end..]);
                buffer.set_direction(Direction::LeftToRight);
                buffer.set_cluster_level(BufferClusterLevel::MonotoneCharacters);
                buffer.set_flags(BufferFlags::DO_NOT_INSERT_DOTTED_CIRCLE);
                buffer.guess_segment_properties();
                let shaped = rustybuzz::shape(font, &[], buffer);
                let cut = if end == text.len() {
                    Some((shaped.len(), end))
                } else {
                    // Retain lookahead and split only where the shaper says both
                    // sides keep their glyphs, including kerning and ligatures.
                    shaped
                        .glyph_infos()
                        .iter()
                        .enumerate()
                        .rev()
                        .find(|(index, info)| {
                            !info.unsafe_to_break()
                                && *index > 0
                                && shaped.glyph_infos()[index - 1].cluster != info.cluster
                                && info.cluster > 0
                                && (info.cluster as usize) < (end - offset) / 2
                        })
                        .map(|(count, info)| (count, offset + info.cluster as usize))
                };
                if let Some((count, end)) = cut {
                    break (shaped, end, count);
                }
                // An indivisible cluster may exceed the usual chunk. Poll before
                // extending it rather than changing its shaping at an unsafe cut.
                budget = budget.saturating_mul(2);
            };

            // Monotone character clusters let marks retain their own source ranges.
            // When shaping merges a range, partition it in logical text order.
            let mut clusters = shaped.glyph_infos()[..count]
                .chunk_by(|left, right| left.cluster == right.cluster)
                .peekable();
            let mut positions = shaped.glyph_positions().iter();
            while let Some(cluster) = clusters.next() {
                if glyphs.len().is_multiple_of(1024) && should_stop() {
                    return Ok(None);
                }
                let start = offset + cluster[0].cluster as usize;
                let end = clusters
                    .peek()
                    .map_or(end, |next| offset + next[0].cluster as usize);
                let cluster_text = &text[start..end];
                let char_count = cluster_text.chars().count();
                let mut ends = cluster_text
                    .char_indices()
                    .skip(1 + char_count.saturating_sub(cluster.len()))
                    .map(|(i, _)| start + i)
                    .chain([end]);
                // Font substitutions can expand a single scalar to more than one
                // outline. Map each emitted code and retain the original cluster
                // in ActualText so a reader can copy the expansion as one unit.
                let actual_text = (char_count < cluster.len()).then_some(start..end);
                let mut cursor = start;
                for (info, position) in cluster.iter().zip(positions.by_ref()) {
                    if info.glyph_id == 0 {
                        return Err(Refused::UnsupportedGlyph);
                    }
                    let advance = position.x_advance as f32 / units;
                    width += advance * BODY_PT;
                    let range = if let Some(part_end) = ends.next() {
                        let range = cursor..part_end;
                        cursor = part_end;
                        range
                    } else {
                        start..end
                    };
                    let glyph = KrillaGlyph::new(
                        GlyphId::new(info.glyph_id),
                        advance,
                        position.x_offset as f32 / units,
                        position.y_offset as f32 / units,
                        position.y_advance as f32 / units,
                        range,
                        None,
                    );
                    glyphs.push(ShapedGlyph {
                        glyph,
                        actual_text: actual_text.clone(),
                        cluster: start..end,
                        unsafe_to_break: info.unsafe_to_break(),
                    });
                }
            }
            offset = end;
        }
        Ok(Some(PageRun {
            text: text.to_owned(),
            style,
            face,
            glyphs,
            width,
        }))
    }
}
