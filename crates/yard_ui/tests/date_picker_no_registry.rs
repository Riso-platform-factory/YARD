//! Source check for YARD#165 item 8: `date_pickers` keeps its accessibility
//! record, `PickerRegistry`, and test hooks behind
//! `cfg(any(test, feature = "test-support"))`.

const CFG_GATE: &str = r#"cfg(any(test,feature="test-support"))"#;

fn strip_ws(input: &str) -> String {
    input.chars().filter(|ch| !ch.is_whitespace()).collect()
}

fn has_cfg_gate(prefix: &str) -> bool {
    let mut lines = prefix.lines().rev();
    let mut attrs = Vec::new();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        if trimmed.starts_with("#[") {
            attrs.push(trimmed);
            continue;
        }
        // Multi-line attribute ending on this line.
        if trimmed.ends_with(']') {
            let mut chunk = trimmed.to_owned();
            let mut found = trimmed.starts_with("#[");
            if !found {
                for prev in lines.by_ref() {
                    let prev_trimmed = prev.trim();
                    chunk.insert_str(0, prev_trimmed);
                    if prev_trimmed.starts_with("#[") {
                        found = true;
                        break;
                    }
                }
            }
            if found {
                attrs.push(trimmed);
                if strip_ws(&chunk).contains(CFG_GATE) {
                    return true;
                }
                continue;
            }
        }
        break;
    }
    attrs
        .into_iter()
        .any(|attr| strip_ws(attr).contains(CFG_GATE))
}

fn matching_brace(source: &str, open_brace: usize) -> usize {
    let bytes = source.as_bytes();
    let mut depth = 0usize;
    let mut i = open_brace;
    while i < bytes.len() {
        match bytes[i] {
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'/' => {
                i += 2;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'*' => {
                i += 2;
                while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    i += 1;
                }
                i += 2;
            }
            b'"' => {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == b'"' {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
            }
            b'{' => {
                depth += 1;
                i += 1;
            }
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    panic!("unclosed brace starting at byte {open_brace}");
}

fn enclosing_impl_is_gated(source: &str, item_pos: usize) -> bool {
    let mut search_from = 0;
    while let Some(rel) = source[search_from..item_pos].find("impl") {
        let impl_pos = search_from + rel;
        let before = impl_pos
            .checked_sub(1)
            .and_then(|idx| source.as_bytes().get(idx))
            .copied();
        let after = source.as_bytes().get(impl_pos + 4).copied();
        let is_word = before.is_none_or(|b| !b.is_ascii_alphanumeric() && b != b'_')
            && after.is_some_and(|b| b.is_ascii_whitespace() || b == b'<');
        if is_word {
            let line_start = source[..impl_pos].rfind('\n').map_or(0, |i| i + 1);
            let line_prefix = &source[line_start..impl_pos];
            if (line_prefix.trim().is_empty() || line_prefix.trim().starts_with("pub"))
                && let Some(open_rel) = source[impl_pos..].find('{')
            {
                let open = impl_pos + open_rel;
                if open < item_pos {
                    let close = matching_brace(source, open);
                    if item_pos < close && has_cfg_gate(&source[..line_start]) {
                        return true;
                    }
                }
            }
        }
        search_from = impl_pos + 4;
    }
    false
}

fn item_is_gated(source: &str, item_pos: usize) -> bool {
    let line_start = source[..item_pos].rfind('\n').map_or(0, |i| i + 1);
    has_cfg_gate(&source[..line_start]) || enclosing_impl_is_gated(source, item_pos)
}

fn find_occurrences(source: &str, needle: &str) -> Vec<usize> {
    source
        .match_indices(needle)
        .filter(|(idx, _)| {
            let line_start = source[..*idx].rfind('\n').map_or(0, |i| i + 1);
            !source[line_start..*idx].trim_start().starts_with("//")
        })
        .map(|(idx, _)| idx)
        .collect()
}

fn assert_item_gated(file: &str, source: &str, needle: &str) {
    let hits = find_occurrences(source, needle);
    assert!(!hits.is_empty(), "{file}: expected to find `{needle}`");
    for pos in hits {
        let line = source[..pos].lines().count() + 1;
        assert!(
            item_is_gated(source, pos),
            "{file}:{line}: `{needle}` must sit behind `#[cfg(any(test, feature = \"test-support\"))]`",
        );
    }
}

fn assert_record_canvas_gated(file: &str, source: &str) {
    let hits = find_occurrences(source, "fn record(");
    assert!(!hits.is_empty(), "{file}: expected to find `fn record(`");
    let mut saw_canvas = false;
    for pos in hits {
        let fn_gated = item_is_gated(source, pos);
        let open_brace = pos
            + source[pos..]
                .find('{')
                .unwrap_or_else(|| panic!("{file}: `fn record(` has no body"));
        let close_brace = matching_brace(source, open_brace);
        let body = &source[open_brace + 1..close_brace];
        for canvas_pos in find_occurrences(body, "canvas(") {
            saw_canvas = true;
            if fn_gated {
                continue;
            }
            // Also accept a `#[cfg(any(test, feature = "test-support"))]` block
            // directly inside `fn record` wrapping the `canvas(` call.
            let line_start = body[..canvas_pos].rfind('\n').map_or(0, |i| i + 1);
            let inner_gated = has_cfg_gate(&body[..line_start])
                || find_occurrences(&body[..canvas_pos], "cfg(any(test,")
                    .into_iter()
                    .any(|cfg_pos| {
                        let attr_end = body[cfg_pos..]
                            .find(']')
                            .map(|rel| cfg_pos + rel + 1)
                            .unwrap_or(canvas_pos);
                        if !strip_ws(&body[cfg_pos..attr_end]).contains(CFG_GATE) {
                            return false;
                        }
                        if let Some(rel_open) = body[attr_end..].find('{') {
                            let block_open = attr_end + rel_open;
                            if block_open < canvas_pos {
                                return canvas_pos < matching_brace(body, block_open);
                            }
                        }
                        false
                    });
            let line = source[..open_brace + 1 + canvas_pos].lines().count() + 1;
            assert!(
                inner_gated,
                "{file}:{line}: `fn record`'s `canvas(` must sit behind `#[cfg(any(test, feature = \"test-support\"))]`",
            );
        }
    }
    assert!(saw_canvas, "{file}: expected `canvas(` inside `fn record(`");
}

#[test]
fn date_picker_record_canvas_registry_and_debug_hooks_are_behind_test_support() {
    let accessibility = include_str!("../src/date_pickers/accessibility.rs");
    let time = include_str!("../src/date_pickers/time.rs");
    let range = include_str!("../src/date_pickers/range.rs");

    assert_record_canvas_gated("date_pickers/accessibility.rs", accessibility);
    assert_item_gated(
        "date_pickers/accessibility.rs",
        accessibility,
        "struct PickerRegistry",
    );

    for (file, source) in [
        ("date_pickers/accessibility.rs", accessibility),
        ("date_pickers/time.rs", time),
        ("date_pickers/range.rs", range),
    ] {
        assert!(
            !source.contains("pub fn debug_a11y_snapshot("),
            "{file}: remove `pub fn debug_a11y_snapshot(` now that tests read the drawn tree"
        );
        assert_item_gated(file, source, "pub fn dispatch_a11y_action(");
    }
}
