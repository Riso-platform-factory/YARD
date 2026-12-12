use krilla::text::GlyphId;
use rustybuzz::ttf_parser::{Face, GlyphId as TtfGlyphId, Tag};

/// Append exact copies of the selected TrueType glyph data and metrics.
pub(super) fn with_aliases(font: &Face<'_>, aliases: &[GlyphId]) -> Vec<u8> {
    let raw = font.raw_face();
    let table = |tag: &[u8; 4]| {
        raw.table(Tag::from_bytes(tag))
            .expect("bundled print font has the required TrueType table")
    };

    let mut head = table(b"head").to_vec();
    let mut hhea = table(b"hhea").to_vec();
    let mut maxp = table(b"maxp").to_vec();
    let mut post = table(b"post")[..32].to_vec();
    let original_glyf = table(b"glyf");
    let original_loca = table(b"loca");
    let count = font.number_of_glyphs();
    let total = count + aliases.len() as u16;

    // Use long loca offsets so the aliases can extend a short loca font.
    let mut locations: Vec<u32> = if head[50..52] == [0, 0] {
        original_loca
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&offset| u32::from(u16::from_be_bytes(offset)) * 2)
            .collect()
    } else {
        original_loca
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&offset| u32::from_be_bytes(offset))
            .collect()
    };
    locations.truncate(usize::from(count) + 1);
    let mut glyf = original_glyf[..locations[usize::from(count)] as usize].to_vec();
    for alias in aliases {
        let glyph = alias.to_u32() as usize;
        glyf.extend_from_slice(
            &original_glyf[locations[glyph] as usize..locations[glyph + 1] as usize],
        );
        locations.push(glyf.len() as u32);
    }
    let loca: Vec<u8> = locations.into_iter().flat_map(u32::to_be_bytes).collect();

    // Store full metrics for every glyph, including faces with a compact hmtx.
    let mut hmtx = Vec::with_capacity(4 * usize::from(total));
    let originals = (0..count).map(TtfGlyphId);
    let copies = aliases.iter().map(|id| TtfGlyphId(id.to_u32() as u16));
    for id in originals.chain(copies) {
        let advance = font
            .glyph_hor_advance(id)
            .expect("bundled glyph has an advance");
        let bearing = font
            .glyph_hor_side_bearing(id)
            .expect("bundled glyph has a bearing");
        hmtx.extend_from_slice(&advance.to_be_bytes());
        hmtx.extend_from_slice(&bearing.to_be_bytes());
    }

    head[8..12].fill(0); // checkSumAdjustment is written after the directory.
    head[50..52].copy_from_slice(&1_u16.to_be_bytes());
    hhea[34..36].copy_from_slice(&total.to_be_bytes());
    maxp[4..6].copy_from_slice(&total.to_be_bytes());
    post[..4].copy_from_slice(&0x0003_0000_u32.to_be_bytes()); // no glyph names

    // Copy the tables needed for horizontal TrueType rendering and
    // subsetting. Shaping still reads the complete, original font.
    let tables = [
        (b"OS/2", table(b"OS/2")),
        (b"cmap", table(b"cmap")),
        (b"cvt ", table(b"cvt ")),
        (b"fpgm", table(b"fpgm")),
        (b"gasp", table(b"gasp")),
        (b"glyf", &glyf),
        (b"head", &head),
        (b"hhea", &hhea),
        (b"hmtx", &hmtx),
        (b"loca", &loca),
        (b"maxp", &maxp),
        (b"name", table(b"name")),
        (b"post", &post),
        (b"prep", table(b"prep")),
    ];
    write_sfnt(&tables)
}

fn write_sfnt(tables: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let count = tables.len() as u16;
    let entry_selector = count.ilog2() as u16;
    let search_range = (1 << entry_selector) * 16;
    let range_shift = count * 16 - search_range;
    let mut result = vec![0, 1, 0, 0];
    for field in [count, search_range, entry_selector, range_shift] {
        result.extend_from_slice(&field.to_be_bytes());
    }

    let directory = result.len();
    result.resize(directory + tables.len() * 16, 0);
    let mut head_offset = 0;
    for (index, &(tag, data)) in tables.iter().enumerate() {
        let offset = result.len();
        if tag == b"head" {
            head_offset = offset;
        }
        result.extend_from_slice(data);
        result.resize(result.len().next_multiple_of(4), 0);

        let record = directory + 16 * index;
        result[record..record + 4].copy_from_slice(tag);
        for (field, value) in [
            (4, checksum(&result[offset..])),
            (8, offset as u32),
            (12, data.len() as u32),
        ] {
            result[record + field..record + field + 4].copy_from_slice(&value.to_be_bytes());
        }
    }
    let adjustment = 0xB1B0_AFBA_u32.wrapping_sub(checksum(&result));
    result[head_offset + 8..head_offset + 12].copy_from_slice(&adjustment.to_be_bytes());
    result
}

fn checksum(bytes: &[u8]) -> u32 {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&word| u32::from_be_bytes(word))
        .fold(0, u32::wrapping_add)
}
