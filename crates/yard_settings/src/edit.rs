//! JSONC settings and edits against the exact bytes of one file snapshot.

use jsonc_parser::{
    CollectOptions, CommentCollectionStrategy, ParseOptions,
    ast::{self, Object, ObjectProp},
    common::Ranged,
    tokens::{Token, TokenAndRange},
};
use serde::{Serialize, ser::Error as _};
use serde_json::{Map, Value};
use std::{collections::HashSet, fmt};

type Content = Map<String, Value>;
pub(crate) type FieldAliases = &'static [(&'static str, &'static str)];

pub(crate) fn former_names(aliases: FieldAliases, key: &str) -> impl Iterator<Item = &'static str> {
    aliases
        .iter()
        .filter_map(move |&(old, new)| (new == key && old != new).then_some(old))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseErrorKind {
    InvalidUtf8,
    Syntax,
    NonObject,
    DuplicateKey,
}

/// Only the classification and one-based position may leave the parser.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParseError {
    kind: ParseErrorKind,
    position: Option<(usize, usize)>,
}

impl ParseError {
    pub fn kind(&self) -> ParseErrorKind {
        self.kind
    }

    pub fn line(&self) -> Option<usize> {
        self.position.map(|(line, _)| line)
    }

    pub fn column(&self) -> Option<usize> {
        self.position.map(|(_, column)| column)
    }

    fn at(kind: ParseErrorKind, text: &str, offset: usize) -> Self {
        let prefix = &text[..offset];
        let line = prefix.matches('\n').count() + 1;
        let column = prefix.chars().rev().take_while(|&c| c != '\n').count() + 1;
        Self {
            kind,
            position: Some((line, column)),
        }
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.kind {
            ParseErrorKind::InvalidUtf8 => "the file is not valid UTF-8",
            ParseErrorKind::Syntax => "the file is not valid JSON",
            ParseErrorKind::NonObject => "the file is not a JSON object",
            ParseErrorKind::DuplicateKey => "the file contains a duplicate key",
        })?;
        if let Some((line, column)) = self.position {
            write!(f, " at line {line}, column {column}")?;
        }
        Ok(())
    }
}

impl std::error::Error for ParseError {}

/// Reads a settings object, allowing comments and trailing commas.
pub fn parse_object(bytes: &[u8]) -> Result<Map<String, Value>, ParseError> {
    Document::parse(bytes).map(|(_, content)| content)
}

// Keep the parser's concrete tokens alongside the tree. Its high-level CST
// removal also removes adjacent trivia, including the user's comments.
pub(crate) struct Document<'a> {
    text: &'a str,
    root: Object<'a>,
    tokens: Vec<TokenAndRange<'a>>,
}

impl<'a> Document<'a> {
    pub(crate) fn parse(bytes: &'a [u8]) -> Result<(Self, Content), ParseError> {
        let text = std::str::from_utf8(bytes).map_err(|_| ParseError {
            kind: ParseErrorKind::InvalidUtf8,
            position: None,
        })?;
        let parsed = jsonc_parser::parse_to_ast(
            text,
            &CollectOptions {
                comments: CommentCollectionStrategy::AsTokens,
                tokens: true,
            },
            &ParseOptions {
                allow_comments: true,
                allow_trailing_commas: true,
                allow_loose_object_property_names: false,
                allow_missing_commas: false,
                allow_single_quoted_strings: false,
                allow_hexadecimal_numbers: false,
                allow_unary_plus_numbers: false,
                allow_bare_decimal_point_numbers: false,
                allow_non_finite_numbers: false,
                allow_extended_string_escapes: false,
            },
        )
        .map_err(|error| ParseError {
            kind: ParseErrorKind::Syntax,
            position: Some((error.line_display(), error.column_display())),
        })?;
        let root = match parsed.value {
            Some(ast::Value::Object(root)) => root,
            Some(value) => {
                return Err(ParseError::at(
                    ParseErrorKind::NonObject,
                    text,
                    value.start(),
                ));
            }
            None => return Err(ParseError::at(ParseErrorKind::Syntax, text, text.len())),
        };
        let tokens = parsed.tokens.expect("token collection enabled");
        // The scanner also accepts raw control characters in strings and
        // non-JSON whitespace between tokens, even with JSON5 switched off.
        let mut end = 0;
        for token in &tokens {
            check_whitespace(text, end, token.start())?;
            if matches!(token.token, Token::String(_))
                && let Some(index) = token.text(text).bytes().position(|b| b < 0x20)
            {
                return Err(ParseError::at(
                    ParseErrorKind::Syntax,
                    text,
                    token.start() + index,
                ));
            }
            end = token.end();
        }
        check_whitespace(text, end, text.len())?;
        let document = Self { text, root, tokens };
        let content = document.object(&document.root)?;
        Ok((document, content))
    }

    fn object(&self, object: &Object) -> Result<Content, ParseError> {
        let mut names = HashSet::new();
        for prop in &object.properties {
            if !names.insert(prop.name.as_str()) {
                return Err(ParseError::at(
                    ParseErrorKind::DuplicateKey,
                    self.text,
                    prop.start(),
                ));
            }
        }
        object
            .properties
            .iter()
            .map(|prop| Ok((prop.name.as_str().to_owned(), self.value(&prop.value)?)))
            .collect()
    }

    fn value(&self, value: &ast::Value) -> Result<Value, ParseError> {
        Ok(match value {
            ast::Value::Object(object) => Value::Object(self.object(object)?),
            ast::Value::Array(array) => Value::Array(
                array
                    .elements
                    .iter()
                    .map(|item| self.value(item))
                    .collect::<Result<_, _>>()?,
            ),
            ast::Value::NumberLit(number) => {
                Value::Number(number.value.parse().map_err(|_| {
                    ParseError::at(ParseErrorKind::Syntax, self.text, number.start())
                })?)
            }
            ast::Value::StringLit(string) => Value::String(string.value.to_string()),
            ast::Value::BooleanLit(boolean) => Value::Bool(boolean.value),
            ast::Value::NullKeyword(_) => Value::Null,
        })
    }

    pub(crate) fn apply(
        &self,
        section: &str,
        field: Option<&str>,
        aliases: FieldAliases,
        content: &Content,
    ) -> Result<Vec<u8>, serde_json::Error> {
        self.apply_with_deferred(section, field, aliases, content, &[])
    }

    pub(crate) fn apply_fields(
        &self,
        section: &str,
        fields: &[&str],
        aliases: FieldAliases,
        content: &Content,
    ) -> Result<Vec<u8>, serde_json::Error> {
        if fields.len() <= 1
            || content.get(section).is_none()
            || self.root.get_object(section).is_none()
        {
            return self.apply(section, fields.first().copied(), aliases, content);
        }
        let mut bytes = Vec::new();
        for (index, &key) in fields.iter().enumerate() {
            // Keep former names of fields updated later in this batch so each
            // field can still reuse its own position in the file.
            let deferred: Vec<&str> = fields[index + 1..]
                .iter()
                .flat_map(|later| former_names(aliases, later))
                .collect();
            bytes = if index == 0 {
                self.apply_with_deferred(section, Some(key), aliases, content, &deferred)?
            } else {
                let (doc, _) = Document::parse(&bytes).map_err(serde_json::Error::custom)?;
                doc.apply_with_deferred(section, Some(key), aliases, content, &deferred)?
            };
        }
        Ok(bytes)
    }

    fn apply_with_deferred(
        &self,
        section: &str,
        field: Option<&str>,
        aliases: FieldAliases,
        content: &Content,
        deferred: &[&str],
    ) -> Result<Vec<u8>, serde_json::Error> {
        let Some(new_section) = content.get(section) else {
            return self.edit_object(&self.root, content, None, &[]);
        };
        let Some(object) = self.root.get_object(section) else {
            return self.append(&self.root, section, new_section);
        };
        let fields = new_section
            .as_object()
            .expect("section edits produce an object");
        if let Some(key) = field
            && let Some(value) = fields.get(key)
        {
            // If only a former name was saved, reuse its position so the surrounding
            // comments and the last sibling's comma stay where the user put them.
            let Some(prop) = object.get(key).or_else(|| {
                former_names(aliases, key)
                    .filter(|old| !fields.contains_key(*old))
                    .find_map(|old| object.get(old))
            }) else {
                if object.properties.iter().any(|p| {
                    !fields.contains_key(p.name.as_str()) && !deferred.contains(&p.name.as_str())
                }) {
                    // Removing properties changes the offsets and the last separator for append.
                    let bytes = self.edit_object(object, fields, None, deferred)?;
                    let (trimmed, _) =
                        Document::parse(&bytes).map_err(serde_json::Error::custom)?;
                    let object = trimmed
                        .root
                        .get_object(section)
                        .expect("only fields were removed");
                    return trimmed.append(object, key, value);
                }
                return self.append(object, key, value);
            };
            return self.edit_object(
                object,
                fields,
                Some((prop.name.as_str(), key, value)),
                deferred,
            );
        }
        self.edit_object(object, fields, None, deferred)
    }

    fn comma_after(&self, prop: &ObjectProp) -> Option<usize> {
        let start = self.tokens.partition_point(|t| t.start() < prop.end());
        let next = self.tokens[start..]
            .iter()
            .find(|t| !is_comment(&t.token))?;
        matches!(next.token, Token::Comma).then(|| next.start())
    }

    fn edit_object(
        &self,
        object: &Object,
        kept: &Content,
        replacement: Option<(&str, &str, &Value)>,
        deferred: &[&str],
    ) -> Result<Vec<u8>, serde_json::Error> {
        let trailing = object
            .properties
            .last()
            .and_then(|p| self.comma_after(p))
            .is_some();
        let keep = |p: &ObjectProp| {
            kept.contains_key(p.name.as_str())
                || deferred.contains(&p.name.as_str())
                || replacement.is_some_and(|(old, _, _)| p.name.as_str() == old)
        };
        let last = object.properties.iter().rposition(keep);
        let mut result = String::with_capacity(self.text.len());
        let mut cursor = 0;
        for (index, prop) in object.properties.iter().enumerate() {
            let remove = !keep(prop);
            if let Some((old, new, value)) = replacement
                && prop.name.as_str() == old
            {
                if old != new {
                    result.push_str(&self.text[cursor..prop.name.start()]);
                    result.push_str(&serde_json::to_string(new)?);
                    cursor = prop.name.end();
                }
                result.push_str(&self.text[cursor..prop.value.start()]);
                if old != new {
                    self.keep_comments(&prop.value, &mut result);
                }
                result.push_str(&serde_json::to_string(value)?);
                cursor = prop.value.end();
            } else if remove {
                result.push_str(&self.text[cursor..prop.start()]);
                if !self.keep_comments(prop, &mut result)
                    && let Some(end) = self.remove_field_line(prop, &mut result)
                {
                    cursor = end;
                    continue;
                }
                cursor = prop.end();
            }
            // A comma belongs to the preceding member, except when the last
            // survivor must lose its separator in a file without a final comma.
            if (remove || (!trailing && last == Some(index)))
                && let Some(comma) = self.comma_after(prop)
            {
                result.push_str(&self.text[cursor..comma]);
                cursor = comma + 1;
            }
        }
        result.push_str(&self.text[cursor..]);
        Ok(result.into_bytes())
    }

    // A removed section or structured value may contain comments of its own.
    // Drop its syntax, retaining the comments and their line breaks.
    fn keep_comments(&self, range: &impl Ranged, result: &mut String) -> bool {
        let start = self.tokens.partition_point(|t| t.start() < range.start());
        let tokens = self.tokens[start..]
            .iter()
            .take_while(|t| t.end() <= range.end());
        if !tokens.clone().any(|t| is_comment(&t.token)) {
            return false;
        }
        let mut cursor = range.start();
        for token in tokens.filter(|t| !is_comment(&t.token)) {
            result.push_str(&self.text[cursor..token.start()]);
            cursor = token.end();
        }
        true
    }

    fn remove_field_line(&self, prop: &ObjectProp, result: &mut String) -> Option<usize> {
        let indent = self.indent(prop.start())?;
        let (tail, _) = self.text[prop.end()..].split_once('\n')?;
        let end = prop.end() + tail.len();
        let line = tail.strip_suffix('\r').unwrap_or(tail);
        if line.contains('\r') || self.comma_after(prop).is_some_and(|offset| offset >= end) {
            return None;
        }
        let start = self.tokens.partition_point(|t| t.start() < prop.end());
        let mut comment = None;
        for token in self.tokens[start..].iter().take_while(|t| t.start() < end) {
            if is_comment(&token.token) && token.end() <= end && comment.is_none() {
                comment = Some(token.text(self.text));
            } else if !matches!(token.token, Token::Comma) {
                return None;
            }
        }
        if let Some(comment) = comment {
            result.push_str(comment.trim_end_matches([' ', '\t']));
            Some(prop.end() + line.len())
        } else {
            result.truncate(result.len() - indent.len());
            Some(end + 1)
        }
    }

    fn append(
        &self,
        object: &Object,
        name: &str,
        value: &Value,
    ) -> Result<Vec<u8>, serde_json::Error> {
        let mut result = self.text.to_owned();
        let close = object.end() - 1;
        let last = object.properties.last();
        let trailing = last.and_then(|p| self.comma_after(p)).is_some();
        let name = serde_json::to_string(name)?;
        let comma = if trailing { "," } else { "" };
        if object.text(self.text).contains('\n') {
            let newline = if self.text.contains("\r\n") {
                "\r\n"
            } else {
                "\n"
            };
            let unit = self
                .root
                .properties
                .iter()
                .find_map(|p| self.indent(p.start()))
                .filter(|indent| !indent.is_empty())
                .unwrap_or("  ");
            let base = self.indent(close).unwrap_or_default();
            let indent = object
                .properties
                .iter()
                .find_map(|p| self.indent(p.start()))
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{base}{unit}"));
            let mut bytes = Vec::new();
            let formatter = serde_json::ser::PrettyFormatter::with_indent(unit.as_bytes());
            value.serialize(&mut serde_json::Serializer::with_formatter(
                &mut bytes, formatter,
            ))?;
            let encoded = String::from_utf8(bytes)
                .expect("JSON is UTF-8")
                .replace('\n', &format!("{newline}{indent}"));
            let prefix = if self.indent(close).is_some() {
                ""
            } else {
                newline
            };
            result.insert_str(
                close - base.len(),
                &format!("{prefix}{indent}{name}: {encoded}{comma}{newline}"),
            );
        } else {
            let space = if last.is_some() { " " } else { "" };
            result.insert_str(
                close,
                &format!("{space}{name}: {}{comma}", serde_json::to_string(value)?),
            );
        }
        if !trailing && let Some(last) = last {
            result.insert(last.end(), ',');
        }
        Ok(result.into_bytes())
    }

    fn indent(&self, offset: usize) -> Option<&'a str> {
        let line = self.text[..offset].rsplit('\n').next()?;
        line.bytes()
            .all(|b| matches!(b, b' ' | b'\t'))
            .then_some(line)
    }
}

fn is_comment(token: &Token) -> bool {
    matches!(token, Token::CommentLine(_) | Token::CommentBlock(_))
}

fn check_whitespace(text: &str, start: usize, end: usize) -> Result<(), ParseError> {
    if let Some(index) = text[start..end]
        .bytes()
        .position(|b| !matches!(b, b' ' | b'\r' | b'\n' | b'\t'))
    {
        return Err(ParseError::at(ParseErrorKind::Syntax, text, start + index));
    }
    Ok(())
}
