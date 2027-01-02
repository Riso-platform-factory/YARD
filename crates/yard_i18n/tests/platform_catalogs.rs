use gpui::TestAppContext;
use serde_json::{Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

/// Platform owners and the sample application, as `(namespace, workspace-relative crate dir)`.
const OWNERS: &[(&str, &str)] = &[
    ("yard_ui", "crates/yard_ui"),
    ("yard_shell", "crates/yard_shell"),
    ("yard_update", "crates/yard_update"),
    ("command_palette", "extensions/command_palette"),
    ("settings_editor", "extensions/settings_editor"),
    ("app", "app/yard"),
    ("tour_list", "app/yard/src/dev/tour_list"),
    ("yard_dev", "app/yard/src/dev/inspector"),
];

/// Scaffolded app template (ships `locales/en.json` and `locales/vi.json`, under the `app` namespace).
const NEW_APP_TEMPLATE_DIR: &str = "tooling/xtask/templates/new-app";

/// Catalog entries allowed to stay identical between `en` and `vi`, as `(namespace, key)`.
const ALLOWED_SAME_EN_VI: &[(&str, &str)] = &[
    // This pattern contains only placeholders, and both locales use the same order.
    ("yard_shell", "background_jobs.summary"),
    ("yard_shell", "background_jobs.percent"),
    ("yard_shell", "background_jobs.ended"),
    ("yard_ui", "badge_count"),
    // Placeholder-only date range pattern shared by both locales.
    ("yard_ui", "date_picker_range_value"),
];

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("crates/yard_i18n sits two levels below the workspace root")
        .to_path_buf()
}

fn read_catalog(rel_dir: &str, locale: &str) -> (PathBuf, String, Map<String, Value>) {
    let subdir = match rel_dir {
        "app/yard/src/dev/tour_list" | "app/yard/src/dev/inspector" => "",
        _ => "locales",
    };
    let path = workspace_root()
        .join(rel_dir)
        .join(subdir)
        .join(format!("{locale}.json"));
    let source = fs::read_to_string(&path).unwrap_or_else(|error| {
        panic!(
            "catalog {} must exist and be readable: {error}",
            path.display()
        )
    });
    let value: Value = serde_json::from_str(&source)
        .unwrap_or_else(|error| panic!("catalog {} must be valid JSON: {error}", path.display()));
    let object = value
        .as_object()
        .unwrap_or_else(|| panic!("catalog {} must be a JSON object", path.display()))
        .clone();
    (path, source, object)
}

fn assert_en_vi_catalogs_parse_and_match(cx: &mut TestAppContext, namespace: &str, rel_dir: &str) {
    let (en_path, en_source, en) = read_catalog(rel_dir, "en");
    let (vi_path, vi_source, vi) = read_catalog(rel_dir, "vi");

    cx.update(|cx| {
        yard_i18n::register(cx, namespace, "en", &en_source).unwrap_or_else(|error| {
            panic!("{} failed yard_i18n::register: {error}", en_path.display())
        });
        yard_i18n::register(cx, namespace, "vi", &vi_source).unwrap_or_else(|error| {
            panic!("{} failed yard_i18n::register: {error}", vi_path.display())
        });
    });

    assert!(
        !en.is_empty(),
        "{} must contain at least one key",
        en_path.display()
    );

    let en_keys: BTreeSet<&str> = en.keys().map(String::as_str).collect();
    let vi_keys: BTreeSet<&str> = vi.keys().map(String::as_str).collect();
    let missing_in_vi: Vec<&str> = en_keys.difference(&vi_keys).copied().collect();
    let extra_in_vi: Vec<&str> = vi_keys.difference(&en_keys).copied().collect();
    assert!(
        missing_in_vi.is_empty() && extra_in_vi.is_empty(),
        "{namespace} ({rel_dir}): en.json and vi.json keys differ (missing in vi: {missing_in_vi:?}, extra in vi: {extra_in_vi:?})"
    );

    for (key, en_value) in &en {
        let vi_value = &vi[key];
        match (en_value, vi_value) {
            (Value::String(_), Value::String(_)) => {}
            (Value::Object(en_plural), Value::Object(vi_plural)) => {
                let en_cats: BTreeSet<&str> = en_plural.keys().map(String::as_str).collect();
                let vi_cats: BTreeSet<&str> = vi_plural.keys().map(String::as_str).collect();
                assert_eq!(
                    en_cats, vi_cats,
                    "{namespace} ({rel_dir}).{key}: plural categories differ between en.json and vi.json"
                );
            }
            _ => panic!(
                "{namespace} ({rel_dir}).{key}: en.json ({en_value:?}) and vi.json ({vi_value:?}) must have the same value shape"
            ),
        }
    }
}

#[gpui::test]
fn en_and_vi_catalogs_parse_and_have_matching_keys_and_plural_categories(cx: &mut TestAppContext) {
    for &(namespace, rel_dir) in OWNERS {
        assert_en_vi_catalogs_parse_and_match(cx, namespace, rel_dir);
    }

    assert_en_vi_catalogs_parse_and_match(cx, "app", NEW_APP_TEMPLATE_DIR);
}

#[test]
fn no_vi_value_equals_its_en_value_except_allowed_proper_names() {
    for (namespace, rel_dir) in OWNERS
        .iter()
        .copied()
        .chain([("app", NEW_APP_TEMPLATE_DIR)])
    {
        let (_, _, en) = read_catalog(rel_dir, "en");
        let (_, _, vi) = read_catalog(rel_dir, "vi");

        for (key, en_value) in &en {
            if ALLOWED_SAME_EN_VI.contains(&(namespace, key.as_str())) {
                continue;
            }
            let Some(vi_value) = vi.get(key) else {
                continue;
            };
            match (en_value, vi_value) {
                (Value::String(en_text), Value::String(vi_text)) => {
                    assert_ne!(
                        vi_text, en_text,
                        "{namespace} ({rel_dir}).{key}: vi value equals en value ({en_text:?}); translate it or list it in ALLOWED_SAME_EN_VI if it is a proper name"
                    );
                }
                (Value::Object(en_plural), Value::Object(vi_plural)) => {
                    for (category, en_branch) in en_plural {
                        if let (Some(en_text), Some(vi_text)) = (
                            en_branch.as_str(),
                            vi_plural.get(category).and_then(Value::as_str),
                        ) {
                            assert_ne!(
                                vi_text, en_text,
                                "{namespace} ({rel_dir}).{key}.{category}: vi plural branch equals en value ({en_text:?}); translate it or list it in ALLOWED_SAME_EN_VI"
                            );
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Ident(String),
    Str(String),
    Punct(char),
}

fn lex_rust(source: &str) -> Vec<Token> {
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;

    while i < bytes.len() {
        let ch = source[i..].chars().next().unwrap();
        if ch.is_whitespace() {
            i += ch.len_utf8();
            continue;
        }
        // Line comment.
        if bytes[i..].starts_with(b"//") {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Nested block comment.
        if bytes[i..].starts_with(b"/*") {
            i += 2;
            let mut depth = 1usize;
            while i < bytes.len() && depth > 0 {
                if bytes[i..].starts_with(b"/*") {
                    depth += 1;
                    i += 2;
                } else if bytes[i..].starts_with(b"*/") {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            continue;
        }
        // Raw string literal: r"...", r#"..."#, br"...", br#"..."#.
        if let Some((literal, next_i)) = try_lex_raw_string(source, i) {
            tokens.push(Token::Str(literal));
            i = next_i;
            continue;
        }
        // Normal or byte string literal.
        if bytes[i] == b'"' || (bytes[i] == b'b' && bytes.get(i + 1) == Some(&b'"')) {
            if bytes[i] == b'b' {
                i += 1;
            }
            let (literal, next_i) = lex_quoted_string(source, i);
            tokens.push(Token::Str(literal));
            i = next_i;
            continue;
        }
        // Character literal (avoid confusing lifetimes like `'static` with char literals).
        if bytes[i] == b'\'' {
            if let Some(next_i) = try_skip_char_literal(source, i) {
                i = next_i;
                continue;
            }
            tokens.push(Token::Punct('\''));
            i += 1;
            continue;
        }
        // Identifier.
        if ch == '_' || ch.is_alphabetic() {
            let start = i;
            i += ch.len_utf8();
            while i < bytes.len() {
                let c = source[i..].chars().next().unwrap();
                if c == '_' || c.is_alphanumeric() {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
            tokens.push(Token::Ident(source[start..i].to_owned()));
            continue;
        }
        tokens.push(Token::Punct(ch));
        i += ch.len_utf8();
    }
    tokens
}

fn try_lex_raw_string(source: &str, start: usize) -> Option<(String, usize)> {
    let bytes = source.as_bytes();
    let mut i = start;
    if bytes.get(i) == Some(&b'b') {
        i += 1;
    }
    if bytes.get(i) != Some(&b'r') {
        return None;
    }
    i += 1;
    let mut hashes = 0usize;
    while bytes.get(i) == Some(&b'#') {
        hashes += 1;
        i += 1;
    }
    if bytes.get(i) != Some(&b'"') {
        return None;
    }
    i += 1;
    let content_start = i;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            let mut matched = 0usize;
            while matched < hashes && bytes.get(i + 1 + matched) == Some(&b'#') {
                matched += 1;
            }
            if matched == hashes {
                let text = source[content_start..i].to_owned();
                return Some((text, i + 1 + hashes));
            }
        }
        i += 1;
    }
    None
}

fn lex_quoted_string(source: &str, quote_start: usize) -> (String, usize) {
    let bytes = source.as_bytes();
    let mut i = quote_start + 1;
    let mut out = String::new();
    while i < bytes.len() {
        let ch = source[i..].chars().next().unwrap();
        if ch == '\\' {
            i += 1;
            if i >= bytes.len() {
                break;
            }
            let esc = source[i..].chars().next().unwrap();
            i += esc.len_utf8();
            match esc {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                '\\' => out.push('\\'),
                '"' => out.push('"'),
                '\'' => out.push('\''),
                '\n' => {
                    while i < bytes.len() && source[i..].chars().next().unwrap().is_whitespace() {
                        i += source[i..].chars().next().unwrap().len_utf8();
                    }
                }
                other => {
                    out.push('\\');
                    out.push(other);
                }
            }
        } else if ch == '"' {
            return (out, i + 1);
        } else {
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    (out, i)
}

fn try_skip_char_literal(source: &str, start: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut i = start + 1;
    if i >= bytes.len() {
        return None;
    }
    if bytes[i] == b'\\' {
        i += 1;
        while i < bytes.len() && bytes[i] != b'\'' && bytes[i] != b'\n' {
            i += 1;
        }
        return (bytes.get(i) == Some(&b'\'')).then_some(i + 1);
    }
    let ch = source[i..].chars().next()?;
    if ch == '\'' || ch == '\n' {
        return None;
    }
    i += ch.len_utf8();
    (bytes.get(i) == Some(&b'\'')).then_some(i + 1)
}

fn skip_balanced(tokens: &[Token], start: usize, open: char, close: char) -> usize {
    let mut depth = 0usize;
    let mut i = start;
    while i < tokens.len() {
        match tokens[i] {
            Token::Punct(c) if c == open => depth += 1,
            Token::Punct(c) if c == close => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    tokens.len()
}

fn is_cfg_test_attribute(tokens: &[Token], start: usize) -> Option<usize> {
    if tokens.get(start) != Some(&Token::Punct('#'))
        || tokens.get(start + 1) != Some(&Token::Punct('['))
    {
        return None;
    }
    let end = skip_balanced(tokens, start + 1, '[', ']');
    let inner = &tokens[start + 2..end.saturating_sub(1)];
    if inner
        == [
            Token::Ident("cfg".into()),
            Token::Punct('('),
            Token::Ident("test".into()),
            Token::Punct(')'),
        ]
    {
        Some(end)
    } else {
        None
    }
}

fn skip_item(tokens: &[Token], start: usize) -> usize {
    let mut i = start;
    while i < tokens.len() {
        match tokens[i] {
            Token::Punct('#') if tokens.get(i + 1) == Some(&Token::Punct('[')) => {
                i = skip_balanced(tokens, i + 1, '[', ']');
            }
            Token::Punct('{') => return skip_balanced(tokens, i, '{', '}'),
            Token::Punct(';') => return i + 1,
            _ => i += 1,
        }
    }
    tokens.len()
}

/// Scans Rust source for `t(<expr>, "…")`, `t_with(<expr>, "…", …)`, and
/// `t_count(<expr>, "…", …)` calls, skipping comments and `#[cfg(test)]` items.
fn extract_translation_keys(source: &str) -> Vec<String> {
    let tokens = lex_rust(source);
    let mut keys = Vec::new();
    let mut i = 0;

    while i < tokens.len() {
        if let Some(after_attr) = is_cfg_test_attribute(&tokens, i) {
            i = skip_item(&tokens, after_attr);
            continue;
        }
        let is_lookup = matches!(
            &tokens[i],
            Token::Ident(name) if matches!(name.as_str(), "t" | "t_with" | "t_count")
        );
        let preceded_by_dot_or_fn = i > 0
            && (matches!(&tokens[i - 1], Token::Punct('.'))
                || matches!(&tokens[i - 1], Token::Ident(prev) if prev == "fn"));
        if is_lookup && !preceded_by_dot_or_fn && tokens.get(i + 1) == Some(&Token::Punct('(')) {
            let mut j = i + 2;
            let mut paren = 0usize;
            let mut bracket = 0usize;
            let mut brace = 0usize;
            let mut found_comma = false;
            while j < tokens.len() {
                match tokens[j] {
                    Token::Punct('(') => paren += 1,
                    Token::Punct(')') => {
                        if paren == 0 {
                            break;
                        }
                        paren -= 1;
                    }
                    Token::Punct('[') => bracket += 1,
                    Token::Punct(']') => bracket = bracket.saturating_sub(1),
                    Token::Punct('{') => brace += 1,
                    Token::Punct('}') => brace = brace.saturating_sub(1),
                    Token::Punct(',') if paren == 0 && bracket == 0 && brace == 0 => {
                        found_comma = true;
                        j += 1;
                        break;
                    }
                    _ => {}
                }
                j += 1;
            }
            if found_comma && let Some(Token::Str(key)) = tokens.get(j) {
                keys.push(key.clone());
            }
        }
        i += 1;
    }

    keys
}

fn collect_src_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(dir)
        .unwrap_or_else(|error| panic!("read_dir {} failed: {error}", dir.display()));
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect_src_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let file_name = path.file_name().unwrap().to_string_lossy();
            if file_name == "tests.rs"
                || file_name == "testing.rs"
                || file_name.ends_with("_tests.rs")
            {
                continue;
            }
            out.push(path);
        }
    }
}

#[test]
fn every_key_used_in_src_exists_in_its_owners_en_catalog() {
    let mut catalogs: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for &(namespace, rel_dir) in OWNERS {
        let (_, _, en) = read_catalog(rel_dir, "en");
        catalogs.insert(namespace, en.keys().cloned().collect());
    }

    let root = workspace_root();
    for &(namespace, rel_dir) in OWNERS {
        let mut files = Vec::new();
        match namespace {
            "yard_dev" => files.push(root.join("app/yard/src/dev/inspector.rs")),
            "tour_list" => collect_src_files(&root.join("app/yard/src/dev"), &mut files),
            _ => collect_src_files(&root.join(rel_dir).join("src"), &mut files),
        }
        files.sort();

        let mut found_in_crate = 0usize;
        let mut missing = Vec::new();
        for file in files {
            let source = fs::read_to_string(&file).unwrap();
            for key in extract_translation_keys(&source) {
                found_in_crate += 1;
                let rel_file = file.strip_prefix(&root).unwrap().display();
                let Some((key_ns, local_key)) = key.split_once('.') else {
                    missing.push(format!("{rel_file}: key {key:?} has no namespace dot"));
                    continue;
                };
                match catalogs.get(key_ns) {
                    Some(keys) if keys.contains(local_key) => {}
                    Some(_) => missing.push(format!(
                        "{rel_file}: key {key:?} is missing from {key_ns}'s locales/en.json"
                    )),
                    None => missing.push(format!(
                        "{rel_file}: key {key:?} names unknown owner namespace {key_ns:?}"
                    )),
                }
            }
        }

        assert!(
            found_in_crate > 0,
            "{namespace} ({rel_dir}/src/) made no t/t_with/t_count calls with string literal keys"
        );
        assert!(
            missing.is_empty(),
            "{namespace}: unknown translation keys used in {rel_dir}/src/:\n  {}",
            missing.join("\n  ")
        );
    }

    // Also check the new-app template's `src/` strictly against its own `locales/en.json`
    // and `locales/vi.json`.
    let (_, _, template_en) = read_catalog(NEW_APP_TEMPLATE_DIR, "en");
    let (_, _, template_vi) = read_catalog(NEW_APP_TEMPLATE_DIR, "vi");
    let template_en_keys: BTreeSet<String> = template_en.keys().cloned().collect();
    let template_vi_keys: BTreeSet<String> = template_vi.keys().cloned().collect();
    let template_src = root.join(NEW_APP_TEMPLATE_DIR).join("src");
    let mut template_files = Vec::new();
    collect_src_files(&template_src, &mut template_files);
    template_files.sort();

    let mut found_in_template = 0usize;
    let mut template_missing = Vec::new();
    for file in template_files {
        let source = fs::read_to_string(&file).unwrap();
        for key in extract_translation_keys(&source) {
            found_in_template += 1;
            let rel_file = file.strip_prefix(&root).unwrap().display();
            let Some((key_ns, local_key)) = key.split_once('.') else {
                template_missing.push(format!("{rel_file}: key {key:?} has no namespace dot"));
                continue;
            };
            if key_ns != "app" {
                template_missing.push(format!(
                    "{rel_file}: template key {key:?} must use the \"app\" namespace"
                ));
            } else {
                if !template_en_keys.contains(local_key) {
                    template_missing.push(format!(
                        "{rel_file}: key {key:?} is missing from {NEW_APP_TEMPLATE_DIR}/locales/en.json"
                    ));
                }
                if !template_vi_keys.contains(local_key) {
                    template_missing.push(format!(
                        "{rel_file}: key {key:?} is missing from {NEW_APP_TEMPLATE_DIR}/locales/vi.json"
                    ));
                }
            }
        }
    }
    assert!(
        found_in_template > 0,
        "{NEW_APP_TEMPLATE_DIR}/src/ made no t/t_with/t_count calls with string literal keys"
    );
    assert!(
        template_missing.is_empty(),
        "unknown translation keys used in {NEW_APP_TEMPLATE_DIR}/src/:\n  {}",
        template_missing.join("\n  ")
    );
}

#[test]
fn key_scanner_handles_multiline_calls_comments_and_cfg_test() {
    let sample = r#"
        // t(cx, "ignored.comment")
        /* t(cx, "ignored.block") */
        fn t(cx: &App, key: &str) {}
        fn demo(cx: &App) {
            let _ = yard_i18n::t(cx, "yard_ui.close");
            let _ = t(
                &*cx,
                "yard_ui.dismiss",
            );
            let _ = yard_i18n::t_with(cx, "yard_update.installed", &[("name", "A")]);
            let _ = t_count(get_cx(cx), r"app.items", 3);
            let _ = other.t(cx, "ignored.method");
        }
        #[cfg(test)]
        mod tests {
            fn check(cx: &App) {
                let _ = t(cx, "ignored.test_only");
            }
        }
    "#;
    assert_eq!(
        extract_translation_keys(sample),
        vec![
            "yard_ui.close",
            "yard_ui.dismiss",
            "yard_update.installed",
            "app.items",
        ]
    );
}

fn assert_en_vi_entry(
    catalog_name: &str,
    en: &Map<String, Value>,
    vi: &Map<String, Value>,
    en_candidates: &[&str],
) {
    let matched: Vec<(&str, &str)> = en
        .iter()
        .filter_map(|(key, value)| {
            let text = value.as_str()?;
            en_candidates
                .contains(&text)
                .then_some((key.as_str(), text))
        })
        .collect();
    assert!(
        !matched.is_empty(),
        "{catalog_name}/locales/en.json must define one of {en_candidates:?}"
    );
    for (key, en_text) in matched {
        let vi_text = vi
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("{catalog_name}/locales/vi.json missing key {key:?}"));
        assert!(
            !vi_text.trim().is_empty(),
            "{catalog_name}.{key}: vi translation must not be empty"
        );
        assert_ne!(
            vi_text, en_text,
            "{catalog_name}.{key}: vi translation must differ from en ({en_text:?})"
        );
        if en_text.contains("{name}") {
            assert!(
                vi_text.contains("{name}"),
                "{catalog_name}.{key}: vi translation must preserve `{{name}}` placeholder, got {vi_text:?}"
            );
        }
    }
}

#[test]
fn standard_menu_and_action_strings_exist_in_en_and_vi_catalogs() {
    // 1. Sample app catalogs (`app/yard/locales/{en,vi}.json`).
    let (_, _, app_en) = read_catalog("app/yard", "en");
    let (_, _, app_vi) = read_catalog("app/yard", "vi");
    let required_menu_labels = [
        "Hide {name}",
        "Hide Others",
        "Show All",
        "Quit {name}",
        "File",
        "New Window",
        "Close Window",
        "Edit",
        "Undo",
        "Redo",
        "Cut",
        "Copy",
        "Paste",
        "Select All",
        "View",
        "Minimize",
        "Zoom",
        "Window",
    ];
    for label in required_menu_labels {
        assert_en_vi_entry("app/yard", &app_en, &app_vi, &[label]);
    }

    // 2. Scaffolded template catalogs (`tooling/xtask/templates/new-app/locales/{en,vi}.json`).
    let (_, _, template_en) = read_catalog(NEW_APP_TEMPLATE_DIR, "en");
    let (_, _, template_vi) = read_catalog(NEW_APP_TEMPLATE_DIR, "vi");
    for label in required_menu_labels {
        assert_en_vi_entry(NEW_APP_TEMPLATE_DIR, &template_en, &template_vi, &[label]);
    }

    // 3. `yard_shell` catalog holds the macOS Window menu title translation.
    let (_, _, shell_en) = read_catalog("crates/yard_shell", "en");
    let (_, _, shell_vi) = read_catalog("crates/yard_shell", "vi");
    assert_en_vi_entry("crates/yard_shell", &shell_en, &shell_vi, &["Window"]);

    // 4. `yard_shell` and `yard_ui` catalogs hold English and Vietnamese action names
    //    under the unified `action.<snake>` and `action.<namespace>.<snake>` keys.
    let (_, _, ui_en) = read_catalog("crates/yard_ui", "en");
    let (_, _, ui_vi) = read_catalog("crates/yard_ui", "vi");
    for candidates in [
        &["yard: minimize", "yard: minimize window"][..],
        &["yard: zoom", "yard: zoom window"][..],
        &["yard: close window"][..],
        &["yard: hide app", "yard: hide application"][..],
        &[
            "yard: hide others",
            "yard: hide other apps",
            "yard: hide other applications",
        ][..],
        &[
            "yard: show all",
            "yard: show all apps",
            "yard: show all windows",
        ][..],
        &["Undo"][..],
        &["Redo"][..],
    ] {
        assert_en_vi_entry("crates/yard_shell", &shell_en, &shell_vi, candidates);
    }
    for candidates in [
        &["text input: cut"][..],
        &["text input: copy"][..],
        &["text input: paste"][..],
        &["text input: select all"][..],
    ] {
        assert_en_vi_entry("crates/yard_ui", &ui_en, &ui_vi, candidates);
    }
}
