use std::{
    collections::{BTreeSet, HashSet},
    fs,
    path::{Path, PathBuf},
};

/// Files allowed to define raw pixel sizes because they implement YARD's
/// theming or spacing scales.
const RAW_PX_ALLOWED_FILES: &[&str] = &[
    "crates/yard_ui/src/theming.rs",
    "crates/yard_ui/src/theming/spacing.rs",
];

/// Files allowed to construct literal colors because they define or parse
/// themes, palettes, or color customizations.
const LITERAL_COLOR_ALLOWED_FILES: &[&str] = &[
    "crates/yard_ui/src/colors.rs",
    "crates/yard_ui/src/colors/builtin.rs",
    "crates/yard_ui/src/colors/customizations.rs",
    "crates/yard_ui/src/theme_catalog.rs",
    "crates/yard_ui/src/theme_catalog/asset.rs",
    "crates/yard_ui/src/theme_catalog/vscode.rs",
    "crates/yard_ui/src/theming.rs",
    "crates/yard_ui/src/theming/themes.rs",
    "crates/yard_ui/src/user_themes.rs",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rule {
    RawPx,
    LiteralColor,
    AdHocTextSize,
}

impl Rule {
    fn slug(self) -> &'static str {
        match self {
            Self::RawPx => "raw-px",
            Self::LiteralColor => "literal-color",
            Self::AdHocTextSize => "ad-hoc-text-size",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Violation {
    file: String,
    line: usize,
    rule: Rule,
    snippet: String,
}

impl Violation {
    fn format(&self) -> String {
        format!(
            "{}:{}: {}: {}",
            self.file,
            self.line,
            self.rule.slug(),
            self.snippet
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TokenKind {
    Ident(String),
    Number(String),
    StringLit(String),
    CharLit,
    Punct(char),
    ColonColon,
    Arrow,
    Hash,
}

#[derive(Debug, Clone)]
struct Token {
    kind: TokenKind,
    line: usize,
}

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the repository root exists")
        .to_path_buf()
}

fn is_test_file(path: &Path) -> bool {
    let name = path.file_name().unwrap().to_string_lossy();
    name == "tests.rs"
        || name == "testing.rs"
        || name.ends_with("_tests.rs")
        || path.components().any(|part| part.as_os_str() == "tests")
}

fn collect_rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rust_files(&path, out);
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs")
            && !is_test_file(&path)
        {
            out.push(path);
        }
    }
}

fn decode_escape(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Option<char> {
    match chars.next()? {
        '\\' => Some('\\'),
        '"' => Some('"'),
        '\'' => Some('\''),
        'n' => Some('\n'),
        'r' => Some('\r'),
        't' => Some('\t'),
        '0' => Some('\0'),
        'u' if chars.peek() == Some(&'{') => {
            chars.next();
            let mut hex = String::new();
            while let Some(&ch) = chars.peek() {
                chars.next();
                if ch == '}' {
                    break;
                }
                if ch != '_' {
                    hex.push(ch);
                }
            }
            u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32)
        }
        other => Some(other),
    }
}

fn lex(source: &str) -> (Vec<Token>, HashSet<usize>, HashSet<usize>) {
    let mut tokens = Vec::new();
    let mut same_line_exempt = HashSet::new();
    let mut next_line_exempt = HashSet::new();
    let mut chars = source.chars().peekable();
    let mut line = 1usize;

    while let Some(ch) = chars.next() {
        if ch == '\n' {
            line += 1;
            continue;
        }
        if ch.is_whitespace() {
            continue;
        }
        // Line comment.
        if ch == '/' && chars.peek() == Some(&'/') {
            let comment_line = line;
            let mut comment = String::from("/");
            for c in chars.by_ref() {
                if c == '\n' {
                    line += 1;
                    break;
                }
                comment.push(c);
            }
            if comment
                .split_once("// ui-rules:")
                .is_some_and(|(_, reason)| !reason.trim().is_empty())
            {
                let has_code_on_line = tokens
                    .last()
                    .is_some_and(|tok: &Token| tok.line == comment_line);
                if has_code_on_line {
                    same_line_exempt.insert(comment_line);
                } else {
                    next_line_exempt.insert(comment_line + 1);
                }
            }
            continue;
        }
        // Nested block comment.
        if ch == '/' && chars.peek() == Some(&'*') {
            chars.next();
            let mut depth = 1usize;
            while depth > 0 {
                let Some(c) = chars.next() else {
                    break;
                };
                if c == '\n' {
                    line += 1;
                } else if c == '/' && chars.peek() == Some(&'*') {
                    chars.next();
                    depth += 1;
                } else if c == '*' && chars.peek() == Some(&'/') {
                    chars.next();
                    depth -= 1;
                }
            }
            continue;
        }
        // Raw string literal: r"...", r#"..."#, br#"..."#, cr#"..."#.
        if matches!(ch, 'r' | 'b' | 'c') {
            let mut probe = chars.clone();
            let is_raw = if ch == 'r' {
                true
            } else if probe.peek() == Some(&'r') {
                probe.next();
                true
            } else {
                false
            };
            if is_raw {
                let mut hashes = 0usize;
                while probe.peek() == Some(&'#') {
                    probe.next();
                    hashes += 1;
                }
                if probe.peek() == Some(&'"') {
                    if ch != 'r' {
                        chars.next();
                    }
                    for _ in 0..=hashes {
                        chars.next();
                    }
                    let start_line = line;
                    let mut value = String::new();
                    while let Some(c) = chars.next() {
                        if c == '\n' {
                            line += 1;
                        }
                        if c == '"' {
                            let mut end_probe = chars.clone();
                            let mut matched = 0usize;
                            while matched < hashes && end_probe.peek() == Some(&'#') {
                                end_probe.next();
                                matched += 1;
                            }
                            if matched == hashes {
                                for _ in 0..hashes {
                                    chars.next();
                                }
                                break;
                            }
                        }
                        value.push(c);
                    }
                    tokens.push(Token {
                        kind: TokenKind::StringLit(value),
                        line: start_line,
                    });
                    continue;
                }
            } else if probe.peek() == Some(&'"') {
                // Byte or C string literal: b"...", c"...".
                chars.next();
                let start_line = line;
                let value = consume_normal_string(&mut chars, &mut line);
                tokens.push(Token {
                    kind: TokenKind::StringLit(value),
                    line: start_line,
                });
                continue;
            }
        }
        // Normal string literal.
        if ch == '"' {
            let start_line = line;
            let value = consume_normal_string(&mut chars, &mut line);
            tokens.push(Token {
                kind: TokenKind::StringLit(value),
                line: start_line,
            });
            continue;
        }
        // Char literal (distinguished from lifetime tokens like 'a or 'static).
        if ch == '\'' {
            let mut probe = chars.clone();
            let is_char = match probe.next() {
                Some('\\') => {
                    let _ = decode_escape(&mut probe);
                    probe.next() == Some('\'')
                }
                Some(c) if c != '\'' && c != '\n' => probe.next() == Some('\''),
                _ => false,
            };
            if is_char {
                chars = probe;
                tokens.push(Token {
                    kind: TokenKind::CharLit,
                    line,
                });
                continue;
            }
            tokens.push(Token {
                kind: TokenKind::Punct('\''),
                line,
            });
            continue;
        }
        // Numeric literal.
        if ch.is_ascii_digit() {
            let start_line = line;
            let mut num = String::from(ch);
            if ch == '0' && matches!(chars.peek(), Some('x' | 'X' | 'b' | 'B' | 'o' | 'O')) {
                num.push(chars.next().unwrap());
                while let Some(&c) = chars.peek() {
                    if c.is_ascii_alphanumeric() || c == '_' {
                        num.push(chars.next().unwrap());
                    } else {
                        break;
                    }
                }
            } else {
                while let Some(&c) = chars.peek() {
                    if c.is_ascii_digit() || c == '_' {
                        num.push(chars.next().unwrap());
                    } else {
                        break;
                    }
                }
                // Fractional part: consume `.` when not `..` range and not `.method()`.
                if chars.peek() == Some(&'.') {
                    let mut after_dot = chars.clone();
                    after_dot.next();
                    let next_ch = after_dot.peek().copied();
                    if next_ch != Some('.')
                        && !next_ch.is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                    {
                        num.push(chars.next().unwrap());
                        while let Some(&c) = chars.peek() {
                            if c.is_ascii_digit() || c == '_' {
                                num.push(chars.next().unwrap());
                            } else {
                                break;
                            }
                        }
                    }
                }
                // Optional exponent (e.g. `1e3`, `1.5e-2`).
                if matches!(chars.peek(), Some('e' | 'E')) {
                    let mut exp = chars.clone();
                    exp.next();
                    if matches!(exp.peek(), Some('+' | '-')) {
                        exp.next();
                    }
                    if exp.peek().is_some_and(|c| c.is_ascii_digit()) {
                        num.push(chars.next().unwrap());
                        if matches!(chars.peek(), Some('+' | '-')) {
                            num.push(chars.next().unwrap());
                        }
                        while let Some(&c) = chars.peek() {
                            if c.is_ascii_digit() || c == '_' {
                                num.push(chars.next().unwrap());
                            } else {
                                break;
                            }
                        }
                    }
                }
                // Optional type suffix (e.g. `12_f32`, `12f32`, `10u32`).
                if chars
                    .peek()
                    .is_some_and(|c| c.is_ascii_alphabetic() || *c == '_')
                {
                    while let Some(&c) = chars.peek() {
                        if c.is_ascii_alphanumeric() || c == '_' {
                            num.push(chars.next().unwrap());
                        } else {
                            break;
                        }
                    }
                }
            }
            tokens.push(Token {
                kind: TokenKind::Number(num),
                line: start_line,
            });
            continue;
        }
        // Identifier.
        if ch.is_ascii_alphabetic() || ch == '_' {
            let start_line = line;
            let mut ident = String::from(ch);
            while let Some(&c) = chars.peek() {
                if c.is_ascii_alphanumeric() || c == '_' {
                    ident.push(chars.next().unwrap());
                } else {
                    break;
                }
            }
            tokens.push(Token {
                kind: TokenKind::Ident(ident),
                line: start_line,
            });
            continue;
        }
        // Multi-char punctuation.
        if ch == ':' && chars.peek() == Some(&':') {
            chars.next();
            tokens.push(Token {
                kind: TokenKind::ColonColon,
                line,
            });
            continue;
        }
        if ch == '-' && chars.peek() == Some(&'>') {
            chars.next();
            tokens.push(Token {
                kind: TokenKind::Arrow,
                line,
            });
            continue;
        }
        if ch == '#' {
            tokens.push(Token {
                kind: TokenKind::Hash,
                line,
            });
            continue;
        }
        tokens.push(Token {
            kind: TokenKind::Punct(ch),
            line,
        });
    }

    (tokens, same_line_exempt, next_line_exempt)
}

fn consume_normal_string(
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
    line: &mut usize,
) -> String {
    let mut value = String::new();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if chars.peek() == Some(&'\n') {
                chars.next();
                *line += 1;
                continue;
            }
            if let Some(decoded) = decode_escape(chars) {
                value.push(decoded);
            }
        } else if c == '"' {
            break;
        } else {
            if c == '\n' {
                *line += 1;
            }
            value.push(c);
        }
    }
    value
}

fn is_cfg_test_attr(tokens: &[Token], i: usize) -> Option<usize> {
    if !matches!(tokens.get(i).map(|t| &t.kind), Some(TokenKind::Hash))
        || !matches!(
            tokens.get(i + 1).map(|t| &t.kind),
            Some(TokenKind::Punct('['))
        )
        || !matches!(
            tokens.get(i + 2).map(|t| &t.kind),
            Some(TokenKind::Ident(s)) if s == "cfg"
        )
        || !matches!(
            tokens.get(i + 3).map(|t| &t.kind),
            Some(TokenKind::Punct('('))
        )
        || !matches!(
            tokens.get(i + 4).map(|t| &t.kind),
            Some(TokenKind::Ident(s)) if s == "test"
        )
        || !matches!(
            tokens.get(i + 5).map(|t| &t.kind),
            Some(TokenKind::Punct(')'))
        )
        || !matches!(
            tokens.get(i + 6).map(|t| &t.kind),
            Some(TokenKind::Punct(']'))
        )
    {
        return None;
    }
    Some(i + 7)
}

fn skip_cfg_test_item(tokens: &[Token], mut i: usize) -> usize {
    // Skip any stacked attributes following `#[cfg(test)]`.
    while matches!(tokens.get(i).map(|t| &t.kind), Some(TokenKind::Hash))
        && matches!(
            tokens.get(i + 1).map(|t| &t.kind),
            Some(TokenKind::Punct('['))
        )
    {
        i += 2;
        let mut depth = 1usize;
        while i < tokens.len() && depth > 0 {
            match tokens[i].kind {
                TokenKind::Punct('[') => depth += 1,
                TokenKind::Punct(']') => depth -= 1,
                _ => {}
            }
            i += 1;
        }
    }

    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    let mut seen_brace = false;
    while i < tokens.len() {
        match tokens[i].kind {
            TokenKind::Punct('(') => paren += 1,
            TokenKind::Punct(')') => paren = paren.saturating_sub(1),
            TokenKind::Punct('[') => bracket += 1,
            TokenKind::Punct(']') => bracket = bracket.saturating_sub(1),
            TokenKind::Punct('{') => {
                brace += 1;
                seen_brace = true;
            }
            TokenKind::Punct('}') => {
                if !seen_brace && paren == 0 && bracket == 0 && brace == 0 {
                    // Closing an enclosing block/struct after a comma-less field.
                    return i;
                }
                brace = brace.saturating_sub(1);
                i += 1;
                if seen_brace && brace == 0 {
                    return i;
                }
                continue;
            }
            TokenKind::Punct(';' | ',')
                if !seen_brace && paren == 0 && bracket == 0 && brace == 0 =>
            {
                return i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    i
}

fn find_matching_paren(tokens: &[Token], open: usize) -> Option<usize> {
    if !matches!(
        tokens.get(open).map(|t| &t.kind),
        Some(TokenKind::Punct('('))
    ) {
        return None;
    }
    let mut depth = 0usize;
    for (idx, tok) in tokens.iter().enumerate().skip(open) {
        match tok.kind {
            TokenKind::Punct('(') => depth += 1,
            TokenKind::Punct(')') => {
                depth -= 1;
                if depth == 0 {
                    return Some(idx);
                }
            }
            _ => {}
        }
    }
    None
}

fn is_numeric_cast_type(ty: &str) -> bool {
    matches!(ty, "f32" | "f64" | "i32" | "u32" | "usize" | "isize")
}

/// Evaluates whether `expr` consists solely of numeric literals, identifiers
/// bound to numeric literals in `known`, numeric `as` casts, and basic
/// arithmetic operators. Returns `(all_constant, uses_bound_ident)`.
fn classify_numeric_expr(expr: &[Token], known: &HashSet<String>) -> (bool, bool) {
    if expr.is_empty() {
        return (false, false);
    }
    let mut has_atom = false;
    let mut uses_bound_ident = false;
    let mut i = 0usize;
    while i < expr.len() {
        match &expr[i].kind {
            TokenKind::Number(_) => {
                has_atom = true;
                i += 1;
            }
            TokenKind::Ident(s) if s == "as" => {
                if matches!(
                    expr.get(i + 1).map(|t| &t.kind),
                    Some(TokenKind::Ident(ty)) if is_numeric_cast_type(ty)
                ) {
                    i += 2;
                } else {
                    return (false, false);
                }
            }
            TokenKind::Ident(s) if known.contains(s) => {
                has_atom = true;
                uses_bound_ident = true;
                i += 1;
            }
            TokenKind::Punct('+' | '-' | '*' | '/' | '(' | ')') => {
                i += 1;
            }
            _ => return (false, false),
        }
    }
    (has_atom, uses_bound_ident)
}

fn is_const_numeric_arg(args: &[Token], known: &HashSet<String>) -> bool {
    classify_numeric_expr(args, known).0
}

fn is_bound_numeric_arg(args: &[Token], known: &HashSet<String>) -> bool {
    let (all_const, uses_ident) = classify_numeric_expr(args, known);
    all_const && uses_ident
}

fn find_stmt_end(tokens: &[Token], start: usize) -> Option<usize> {
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    for (idx, tok) in tokens.iter().enumerate().skip(start) {
        match tok.kind {
            TokenKind::Punct('(') => paren += 1,
            TokenKind::Punct(')') => paren = paren.saturating_sub(1),
            TokenKind::Punct('[') => bracket += 1,
            TokenKind::Punct(']') => bracket = bracket.saturating_sub(1),
            TokenKind::Punct('{') => brace += 1,
            TokenKind::Punct('}') => {
                if paren == 0 && bracket == 0 && brace == 0 {
                    return None;
                }
                brace = brace.saturating_sub(1);
            }
            TokenKind::Punct(';') if paren == 0 && bracket == 0 && brace == 0 => {
                return Some(idx);
            }
            _ => {}
        }
    }
    None
}

fn collect_numeric_bindings(tokens: &[Token]) -> HashSet<String> {
    let mut candidates: Vec<(String, &[Token])> = Vec::new();
    let mut i = 0usize;
    while i < tokens.len() {
        if let Some(after_attr) = is_cfg_test_attr(tokens, i) {
            i = skip_cfg_test_item(tokens, after_attr);
            continue;
        }
        let prev = i.checked_sub(1).map(|idx| &tokens[idx].kind);
        if !matches!(prev, Some(TokenKind::Punct('.') | TokenKind::ColonColon))
            && let TokenKind::Ident(kw) = &tokens[i].kind
        {
            if kw == "const" {
                if let Some(TokenKind::Ident(name)) = tokens.get(i + 1).map(|t| &t.kind)
                    && !matches!(name.as_str(), "fn" | "unsafe" | "extern" | "_")
                    && matches!(
                        tokens.get(i + 2).map(|t| &t.kind),
                        Some(TokenKind::Punct(':'))
                    )
                {
                    let mut j = i + 3;
                    let mut depth = 0usize;
                    while j < tokens.len() {
                        match tokens[j].kind {
                            TokenKind::Punct('(' | '[' | '<') => depth += 1,
                            TokenKind::Punct(')' | ']' | '>') => depth = depth.saturating_sub(1),
                            TokenKind::Punct('=') if depth == 0 => {
                                if let Some(semi) = find_stmt_end(tokens, j + 1) {
                                    candidates.push((name.clone(), &tokens[j + 1..semi]));
                                    i = semi + 1;
                                    break;
                                }
                                break;
                            }
                            TokenKind::Punct(';' | '{') if depth == 0 => break,
                            _ => {}
                        }
                        j += 1;
                    }
                    if i > j {
                        continue;
                    }
                }
            } else if kw == "let" {
                let mut j = i + 1;
                if matches!(tokens.get(j).map(|t| &t.kind), Some(TokenKind::Ident(s)) if s == "mut")
                {
                    j += 1;
                }
                if let Some(TokenKind::Ident(name)) = tokens.get(j).map(|t| &t.kind)
                    && name != "_"
                {
                    j += 1;
                    let eq =
                        if matches!(tokens.get(j).map(|t| &t.kind), Some(TokenKind::Punct('='))) {
                            Some(j)
                        } else if matches!(
                            tokens.get(j).map(|t| &t.kind),
                            Some(TokenKind::Punct(':'))
                        ) {
                            j += 1;
                            let mut depth = 0usize;
                            let mut found_eq = None;
                            while j < tokens.len() {
                                match tokens[j].kind {
                                    TokenKind::Punct('(' | '[' | '<') => depth += 1,
                                    TokenKind::Punct(')' | ']' | '>') => {
                                        depth = depth.saturating_sub(1);
                                    }
                                    TokenKind::Punct('=') if depth == 0 => {
                                        found_eq = Some(j);
                                        break;
                                    }
                                    TokenKind::Punct(';' | '{') if depth == 0 => break,
                                    _ => {}
                                }
                                j += 1;
                            }
                            found_eq
                        } else {
                            None
                        };
                    if let Some(eq_idx) = eq
                        && let Some(semi) = find_stmt_end(tokens, eq_idx + 1)
                    {
                        candidates.push((name.clone(), &tokens[eq_idx + 1..semi]));
                        i = semi + 1;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }

    let mut known = HashSet::new();
    loop {
        let before = known.len();
        for (name, rhs) in &candidates {
            if !known.contains(name) && classify_numeric_expr(rhs, &known).0 {
                known.insert(name.clone());
            }
        }
        if known.len() == before {
            break;
        }
    }
    known
}

fn parse_use_tree(
    tokens: &[Token],
    mut i: usize,
    prefix: &[String],
    px_alias_decls: &mut Vec<(usize, String)>,
    rems_aliases: &mut HashSet<String>,
) -> usize {
    if matches!(tokens.get(i).map(|t| &t.kind), Some(TokenKind::ColonColon)) {
        i += 1;
    }
    let mut path = prefix.to_vec();
    while i < tokens.len() {
        match &tokens[i].kind {
            TokenKind::Ident(seg) => {
                if seg != "self" {
                    path.push(seg.clone());
                }
                let seg_line = tokens[i].line;
                i += 1;
                if matches!(tokens.get(i).map(|t| &t.kind), Some(TokenKind::ColonColon)) {
                    i += 1;
                    if matches!(tokens.get(i).map(|t| &t.kind), Some(TokenKind::Punct('{'))) {
                        i += 1;
                        while i < tokens.len() {
                            if matches!(tokens[i].kind, TokenKind::Punct('}')) {
                                i += 1;
                                break;
                            }
                            if matches!(tokens[i].kind, TokenKind::Punct(',')) {
                                i += 1;
                                continue;
                            }
                            let next =
                                parse_use_tree(tokens, i, &path, px_alias_decls, rems_aliases);
                            if next <= i {
                                i += 1;
                            } else {
                                i = next;
                            }
                        }
                        break;
                    } else if matches!(tokens.get(i).map(|t| &t.kind), Some(TokenKind::Punct('*')))
                    {
                        i += 1;
                        break;
                    }
                    continue;
                }
                if matches!(tokens.get(i).map(|t| &t.kind), Some(TokenKind::Ident(s)) if s == "as")
                    && let Some(TokenKind::Ident(alias)) = tokens.get(i + 1).map(|t| &t.kind)
                {
                    if path.len() == 2 && path[0] == "gpui" {
                        match path[1].as_str() {
                            "px" | "rems_from_px" => {
                                px_alias_decls.push((seg_line, alias.clone()));
                            }
                            "rems" => {
                                rems_aliases.insert(alias.clone());
                            }
                            _ => {}
                        }
                    }
                    i += 2;
                }
                break;
            }
            TokenKind::Punct('*') => {
                i += 1;
                break;
            }
            _ => break,
        }
    }
    i
}

fn is_hex_color_number(num: &str) -> bool {
    let Some(rest) = num.strip_prefix("0x").or_else(|| num.strip_prefix("0X")) else {
        return false;
    };
    let mut digits = 0usize;
    for ch in rest.chars() {
        if ch == '_' {
            continue;
        }
        if ch.is_ascii_hexdigit() {
            digits += 1;
        } else {
            // Stop at type suffix like `u32`.
            break;
        }
    }
    matches!(digits, 6 | 8)
}

fn is_hex_color_string(value: &str) -> bool {
    let trimmed = value.trim();
    let Some(digits) = trimmed.strip_prefix('#') else {
        return false;
    };
    matches!(digits.len(), 6 | 8) && digits.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_ad_hoc_text_size_method(name: &str) -> bool {
    if matches!(
        name,
        "text_xs" | "text_sm" | "text_base" | "text_lg" | "text_xl"
    ) {
        return true;
    }
    name.strip_prefix("text_")
        .and_then(|rest| rest.strip_suffix("xl"))
        .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

fn is_exempt(
    line: usize,
    same_line_exempt: &HashSet<usize>,
    next_line_exempt: &HashSet<usize>,
) -> bool {
    same_line_exempt.contains(&line) || next_line_exempt.contains(&line)
}

fn scan_source(relative_path: &str, source: &str) -> Vec<Violation> {
    let allow_px = RAW_PX_ALLOWED_FILES.contains(&relative_path);
    let allow_color = LITERAL_COLOR_ALLOWED_FILES.contains(&relative_path);

    let lines: Vec<&str> = source.lines().collect();
    let (tokens, same_line_exempt, next_line_exempt) = lex(source);
    let numeric_bindings = collect_numeric_bindings(&tokens);
    let mut px_aliases: HashSet<String> = HashSet::new();
    let mut rems_aliases: HashSet<String> = HashSet::new();
    let mut found = BTreeSet::new();
    let mut record = |line: usize, rule: Rule| {
        if !is_exempt(line, &same_line_exempt, &next_line_exempt) {
            let snippet = lines
                .get(line.saturating_sub(1))
                .copied()
                .unwrap_or_default()
                .trim()
                .to_owned();
            found.insert(Violation {
                file: relative_path.to_owned(),
                line,
                rule,
                snippet,
            });
        }
    };

    let mut i = 0usize;
    while i < tokens.len() {
        // Skip `#[cfg(test)]` items cleanly.
        if let Some(after_attr) = is_cfg_test_attr(&tokens, i) {
            i = skip_cfg_test_item(&tokens, after_attr);
            continue;
        }

        let prev = i.checked_sub(1).map(|idx| &tokens[idx].kind);

        // Parse `use ...;` import items (not Rust 2024 `+ use<...>` bounds) so `use gpui::rgb;` is
        // never flagged, while `use gpui::px as <alias>` is refused and tracked.
        if matches!(&tokens[i].kind, TokenKind::Ident(s) if s == "use")
            && !matches!(
                prev,
                Some(TokenKind::Punct('.' | '+') | TokenKind::ColonColon)
            )
            && matches!(
                tokens.get(i + 1).map(|t| &t.kind),
                Some(TokenKind::Ident(_) | TokenKind::ColonColon)
            )
        {
            let mut px_alias_decls = Vec::new();
            let after_tree =
                parse_use_tree(&tokens, i + 1, &[], &mut px_alias_decls, &mut rems_aliases);
            for (line, alias) in px_alias_decls {
                if !allow_px {
                    record(line, Rule::RawPx);
                }
                px_aliases.insert(alias);
            }
            i = after_tree;
            let mut brace = 0usize;
            while i < tokens.len() {
                match tokens[i].kind {
                    TokenKind::Punct('{') => brace += 1,
                    TokenKind::Punct('}') => brace = brace.saturating_sub(1),
                    TokenKind::Punct(';') if brace == 0 => {
                        i += 1;
                        break;
                    }
                    _ => {}
                }
                i += 1;
            }
            continue;
        }

        // Rule 1: raw pixel literals, `Pixels(<lit>)`, `Pixels::from(<lit>)`, aliased `px`,
        // and `px(<IDENT>)` / `rems(<IDENT>)` backed by same-file numeric `const`/`let` bindings.
        if !allow_px
            && let TokenKind::Ident(name) = &tokens[i].kind
            && !matches!(prev, Some(TokenKind::Punct('.')))
            && !matches!(prev, Some(TokenKind::Ident(p)) if p == "fn")
        {
            if matches!(name.as_str(), "px" | "rems_from_px")
                && let Some(close) = find_matching_paren(&tokens, i + 1)
                && is_const_numeric_arg(&tokens[i + 2..close], &numeric_bindings)
            {
                record(tokens[i].line, Rule::RawPx);
            } else if px_aliases.contains(name) && find_matching_paren(&tokens, i + 1).is_some() {
                record(tokens[i].line, Rule::RawPx);
            } else if (name == "rems" || rems_aliases.contains(name))
                && let Some(close) = find_matching_paren(&tokens, i + 1)
                && is_bound_numeric_arg(&tokens[i + 2..close], &numeric_bindings)
            {
                record(tokens[i].line, Rule::RawPx);
            } else if name == "Pixels" {
                if let Some(close) = find_matching_paren(&tokens, i + 1)
                    && is_const_numeric_arg(&tokens[i + 2..close], &numeric_bindings)
                {
                    record(tokens[i].line, Rule::RawPx);
                } else if matches!(
                    tokens.get(i + 1).map(|t| &t.kind),
                    Some(TokenKind::ColonColon)
                ) && matches!(
                    tokens.get(i + 2).map(|t| &t.kind),
                    Some(TokenKind::Ident(s)) if s == "from"
                ) && let Some(close) = find_matching_paren(&tokens, i + 3)
                    && is_const_numeric_arg(&tokens[i + 4..close], &numeric_bindings)
                {
                    record(tokens[i].line, Rule::RawPx);
                }
            }
        }

        // Rule 2: literal colors.
        if !allow_color {
            // `gpui::rgb`, `gpui::rgba`, `gpui::hsla`, `gpui::black`, `gpui::white` (with or without `(`).
            if matches!(&tokens[i].kind, TokenKind::Ident(s) if s == "gpui")
                && matches!(
                    tokens.get(i + 1).map(|t| &t.kind),
                    Some(TokenKind::ColonColon)
                )
                && matches!(
                    tokens.get(i + 2).map(|t| &t.kind),
                    Some(TokenKind::Ident(s))
                        if matches!(s.as_str(), "rgb" | "rgba" | "hsla" | "black" | "white")
                )
            {
                record(tokens[i].line, Rule::LiteralColor);
                i += 3;
                continue;
            }

            // Free/qualified `rgb(`, `rgba(`, `hsla(`.
            if let TokenKind::Ident(name) = &tokens[i].kind
                && matches!(name.as_str(), "rgb" | "rgba" | "hsla")
                && !matches!(prev, Some(TokenKind::Punct('.')))
                && !matches!(prev, Some(TokenKind::Ident(p)) if p == "fn")
                && matches!(
                    tokens.get(i + 1).map(|t| &t.kind),
                    Some(TokenKind::Punct('('))
                )
            {
                record(tokens[i].line, Rule::LiteralColor);
            }

            // Free/qualified `black()` and `white()` color constructors.
            if let TokenKind::Ident(name) = &tokens[i].kind
                && matches!(name.as_str(), "black" | "white")
                && !matches!(prev, Some(TokenKind::Punct('.')))
                && !matches!(prev, Some(TokenKind::Ident(p)) if p == "fn")
                && matches!(
                    tokens.get(i + 1).map(|t| &t.kind),
                    Some(TokenKind::Punct('('))
                )
                && matches!(
                    tokens.get(i + 2).map(|t| &t.kind),
                    Some(TokenKind::Punct(')'))
                )
            {
                record(tokens[i].line, Rule::LiteralColor);
            }

            // `Hsla { ... }` or `Rgba { ... }` struct literal (not `-> Hsla {` return type).
            if let TokenKind::Ident(name) = &tokens[i].kind
                && matches!(name.as_str(), "Hsla" | "Rgba")
                && !matches!(prev, Some(TokenKind::Arrow))
                && !matches!(prev, Some(TokenKind::Ident(p)) if matches!(p.as_str(), "struct" | "impl"))
                && matches!(
                    tokens.get(i + 1).map(|t| &t.kind),
                    Some(TokenKind::Punct('{'))
                )
            {
                record(tokens[i].line, Rule::LiteralColor);
            }

            // `0x` 24/32-bit color literal passed to a color constructor (`Rgba::from(0x...)`, etc.).
            if let TokenKind::Ident(ty) = &tokens[i].kind
                && matches!(ty.as_str(), "Rgba" | "Hsla" | "Color" | "Background")
                && matches!(
                    tokens.get(i + 1).map(|t| &t.kind),
                    Some(TokenKind::ColonColon)
                )
                && matches!(
                    tokens.get(i + 2).map(|t| &t.kind),
                    Some(TokenKind::Ident(_))
                )
                && let Some(close) = find_matching_paren(&tokens, i + 3)
            {
                for arg in &tokens[i + 4..close] {
                    if let TokenKind::Number(num) = &arg.kind
                        && is_hex_color_number(num)
                    {
                        record(arg.line, Rule::LiteralColor);
                    }
                }
            }

            // `"#rrggbb"` / `"#rrggbbaa"` hex color string literals.
            if let TokenKind::StringLit(value) = &tokens[i].kind
                && is_hex_color_string(value)
            {
                record(tokens[i].line, Rule::LiteralColor);
            }
        }

        // Rule 3: ad hoc text sizes and literal line heights.
        if matches!(prev, Some(TokenKind::Punct('.')))
            && let TokenKind::Ident(method) = &tokens[i].kind
        {
            if (method == "text_size" || is_ad_hoc_text_size_method(method))
                && matches!(
                    tokens.get(i + 1).map(|t| &t.kind),
                    Some(TokenKind::Punct('('))
                )
            {
                record(tokens[i].line, Rule::AdHocTextSize);
            } else if method == "line_height"
                && let Some(close) = find_matching_paren(&tokens, i + 1)
            {
                let args = &tokens[i + 2..close];
                if !args.is_empty()
                    && args
                        .iter()
                        .any(|tok| matches!(tok.kind, TokenKind::Number(_)))
                {
                    record(tokens[i].line, Rule::AdHocTextSize);
                }
            }
        }

        i += 1;
    }

    found.into_iter().collect()
}

#[test]
fn scanner_self_test() {
    let sample = r##"
use gpui::{Hsla, px, rgb, rgba};

// Comments with px(12.), rgb(0x112233), "#aabbcc", and .text_xs() are ignored.
/* Block comments with px(8.), hsla(0., 0., 0., 1.), and .text_size(px(14.)) are ignored. */
fn draw() {
    let prose = "Use px(12.) or rgb(0xff0000) or .text_sm() in prose";
    let issue = "#80";
    let padding = div().px(Space::S8.rems(cx));
    let dynamic = px(width);
    let getter = layout.line_height();
    let scaled_lh = div().line_height(line_height);
    let return_type = || -> Hsla { color };

    let bad_px = px(12.);
    let bad_px_cast = px(16 as f32);
    let bad_rems_from_px = rems_from_px(14.);
    let bad_rgb = rgb(0x2563eb);
    let bad_gpui_rgb = gpui::rgb(0x112233);
    let bad_rgba = rgba(0x112233ff);
    let bad_hsla = hsla(0., 0., 0., 0.5);
    let bad_hsla_lit = Hsla { h: 0., s: 0., l: 0., a: 0.4 };
    let bad_ctor_hex = Rgba::from(0x2563eb);
    let bad_hex_str = "#282c33";
    let bad_text_size = div().text_size(font_size);
    let bad_text_sm = div().text_sm();
    let bad_text_2xl = div().text_2xl();
    let bad_line_height = div().line_height(rems(1.5));

    let same_line_ok = px(1.); // ui-rules: 1 px hairline
    // ui-rules: platform geometry
    let above_line_ok = px(9.);
    let empty_reason = px(4.); // ui-rules:
    let fake_marker_in_str = "// ui-rules: fake";
    let still_bad = px(6.);
}

fn precise_capture() -> impl Sized + use<> {
    px(7.)
}

#[cfg(test)]
mod tests {
    fn helper() {
        let ignored = (px(42.), rgb(0xffffff), "#ffffff", div().text_xl());
    }
}
"##;

    let actual: Vec<String> = scan_source("examples/sample/src/lib.rs", sample)
        .into_iter()
        .map(|v| v.format())
        .collect();

    let expected = vec![
        "examples/sample/src/lib.rs:15: raw-px: let bad_px = px(12.);",
        "examples/sample/src/lib.rs:16: raw-px: let bad_px_cast = px(16 as f32);",
        "examples/sample/src/lib.rs:17: raw-px: let bad_rems_from_px = rems_from_px(14.);",
        "examples/sample/src/lib.rs:18: literal-color: let bad_rgb = rgb(0x2563eb);",
        "examples/sample/src/lib.rs:19: literal-color: let bad_gpui_rgb = gpui::rgb(0x112233);",
        "examples/sample/src/lib.rs:20: literal-color: let bad_rgba = rgba(0x112233ff);",
        "examples/sample/src/lib.rs:21: literal-color: let bad_hsla = hsla(0., 0., 0., 0.5);",
        "examples/sample/src/lib.rs:22: literal-color: let bad_hsla_lit = Hsla { h: 0., s: 0., l: 0., a: 0.4 };",
        "examples/sample/src/lib.rs:23: literal-color: let bad_ctor_hex = Rgba::from(0x2563eb);",
        "examples/sample/src/lib.rs:24: literal-color: let bad_hex_str = \"#282c33\";",
        "examples/sample/src/lib.rs:25: ad-hoc-text-size: let bad_text_size = div().text_size(font_size);",
        "examples/sample/src/lib.rs:26: ad-hoc-text-size: let bad_text_sm = div().text_sm();",
        "examples/sample/src/lib.rs:27: ad-hoc-text-size: let bad_text_2xl = div().text_2xl();",
        "examples/sample/src/lib.rs:28: ad-hoc-text-size: let bad_line_height = div().line_height(rems(1.5));",
        "examples/sample/src/lib.rs:33: raw-px: let empty_reason = px(4.); // ui-rules:",
        "examples/sample/src/lib.rs:35: raw-px: let still_bad = px(6.);",
        "examples/sample/src/lib.rs:39: raw-px: px(7.)",
    ];
    assert_eq!(actual, expected);

    // Allowed files suppress only their permitted rule.
    assert!(scan_source("crates/yard_ui/src/theming.rs", "let x = px(15.);").is_empty());
    assert!(scan_source("crates/yard_ui/src/theming/spacing.rs", "let x = px(8.);").is_empty());
    assert!(
        !scan_source("crates/yard_ui/src/theming.rs", "let x = div().text_sm();").is_empty(),
        "theming.rs is not exempt from ad-hoc-text-size"
    );
    assert!(
        scan_source(
            "crates/yard_ui/src/colors/customizations.rs",
            "let c = rgb(0x112233);"
        )
        .is_empty()
    );
    // `text.rs`, `text_area.rs`, `text_input.rs`, and `theme_setting.rs` are not whole-file exempt.
    assert!(
        !scan_source("crates/yard_ui/src/text.rs", "const W: Pixels = px(2.);").is_empty(),
        "text.rs must not be whole-file exempt from raw-px"
    );
    assert!(
        !scan_source(
            "crates/yard_ui/src/text_area.rs",
            "let t = div().text_size(font_size);"
        )
        .is_empty(),
        "text_area.rs must not be whole-file exempt from ad-hoc-text-size"
    );
    assert!(
        !scan_source(
            "crates/yard_ui/src/text_input.rs",
            "let t = div().text_size(font_size);"
        )
        .is_empty(),
        "text_input.rs must not be whole-file exempt from ad-hoc-text-size"
    );
    assert!(
        !scan_source("crates/yard_ui/src/theme_setting.rs", "let x = px(12.);").is_empty(),
        "theme_setting.rs must not be whole-file exempt from raw-px"
    );
}

#[test]
fn scanner_self_test_bypass_hardening() {
    let sample = r##"
use gpui::{Pixels, black, px, rems, transparent_black, white};
use gpui::px as alias_px;
use gpui::px as marked_px; // ui-rules: documented alias
use gpui::{App, px as grouped_px};

const CONST_PX: f32 = 12.;
const CONST_REM: f32 = 0.75;

fn draw(dynamic_px: f32, dynamic_rem: f32) {
    let let_px = 8.;
    let let_rem: f32 = 1.25;

    let ok_dynamic_px = px(dynamic_px);
    let ok_dynamic_rem = rems(dynamic_rem);
    let ok_pixels_expr = Pixels::from(dynamic_px.next_down());
    let ok_transparent = transparent_black();

    let bad_alias_call = alias_px(12.);
    let ok_alias_call = marked_px(1.); // ui-rules: 1 px hairline
    let bad_grouped_alias_call = grouped_px(4.);
    let ok_grouped_alias_call = grouped_px(1.); // ui-rules: 1 px hairline

    let bad_pixels_ctor = Pixels(12.);
    let ok_pixels_ctor = Pixels(1.); // ui-rules: 1 px hairline
    let bad_pixels_from = Pixels::from(16.);
    let ok_pixels_from = Pixels::from(1.); // ui-rules: 1 px hairline

    let bad_const_px = px(CONST_PX);
    let ok_const_px = px(CONST_PX); // ui-rules: platform geometry
    let bad_let_px = px(let_px);
    let ok_let_px = px(let_px); // ui-rules: platform geometry

    let bad_const_rems = rems(CONST_REM);
    let ok_const_rems = rems(CONST_REM); // ui-rules: documented scale step
    let bad_let_rems = rems(let_rem);
    let ok_let_rems = rems(let_rem); // ui-rules: documented scale step

    let bad_gpui_black = gpui::black().opacity(0.4);
    let ok_gpui_black = gpui::black().opacity(0.4); // ui-rules: platform shadow
    let bad_gpui_white = gpui::white();
    let ok_gpui_white = gpui::white(); // ui-rules: platform highlight
    let bad_black = black();
    let ok_black = black(); // ui-rules: platform shadow
    let bad_white = white();
    let ok_white = white(); // ui-rules: platform highlight
}
"##;

    let actual: Vec<String> = scan_source("examples/sample/src/bypass.rs", sample)
        .into_iter()
        .map(|v| v.format())
        .collect();

    let expected = vec![
        "examples/sample/src/bypass.rs:3: raw-px: use gpui::px as alias_px;",
        "examples/sample/src/bypass.rs:5: raw-px: use gpui::{App, px as grouped_px};",
        "examples/sample/src/bypass.rs:19: raw-px: let bad_alias_call = alias_px(12.);",
        "examples/sample/src/bypass.rs:21: raw-px: let bad_grouped_alias_call = grouped_px(4.);",
        "examples/sample/src/bypass.rs:24: raw-px: let bad_pixels_ctor = Pixels(12.);",
        "examples/sample/src/bypass.rs:26: raw-px: let bad_pixels_from = Pixels::from(16.);",
        "examples/sample/src/bypass.rs:29: raw-px: let bad_const_px = px(CONST_PX);",
        "examples/sample/src/bypass.rs:31: raw-px: let bad_let_px = px(let_px);",
        "examples/sample/src/bypass.rs:34: raw-px: let bad_const_rems = rems(CONST_REM);",
        "examples/sample/src/bypass.rs:36: raw-px: let bad_let_rems = rems(let_rem);",
        "examples/sample/src/bypass.rs:39: literal-color: let bad_gpui_black = gpui::black().opacity(0.4);",
        "examples/sample/src/bypass.rs:41: literal-color: let bad_gpui_white = gpui::white();",
        "examples/sample/src/bypass.rs:43: literal-color: let bad_black = black();",
        "examples/sample/src/bypass.rs:45: literal-color: let bad_white = white();",
    ];
    assert_eq!(actual, expected);
}

#[test]
fn drawing_code_follows_ui_design_rules() {
    let root = repository();
    let mut scan_roots = vec![root.join("crates/yard_ui/src")];
    let examples_dir = root.join("examples");
    for entry in fs::read_dir(&examples_dir)
        .expect("examples directory exists")
        .flatten()
    {
        let src = entry.path().join("src");
        if src.is_dir() {
            scan_roots.push(src);
        }
    }

    let mut files = Vec::new();
    for dir in &scan_roots {
        collect_rust_files(dir, &mut files);
    }
    files.sort();
    assert!(!files.is_empty(), "expected source files to scan");

    let mut violations = Vec::new();
    for path in files {
        let source = fs::read_to_string(&path).expect("read Rust source");
        let relative = path
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        violations.extend(scan_source(&relative, &source));
    }
    violations.sort();

    assert!(
        violations.is_empty(),
        "UI design rule violations ({} total; mark documented exceptions with `// ui-rules: <reason>`):\n{}",
        violations.len(),
        violations
            .iter()
            .map(Violation::format)
            .collect::<Vec<_>>()
            .join("\n")
    );
}
