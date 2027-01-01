//! Shared formatting for `yard_log_capture` traces in `yard_shell` integration tests.
#![allow(dead_code)]

use std::{borrow::Cow, collections::BTreeMap, fmt::Write as _};
use yard_log_capture::{Trace, TraceGroup};

#[derive(Clone, Copy, Debug)]
pub enum Quotes {
    Keep,
    Trim,
    StripAll,
}

impl Quotes {
    pub fn apply<'a>(self, value: &'a str) -> Cow<'a, str> {
        match self {
            Self::Keep => Cow::Borrowed(value),
            Self::Trim => Cow::Borrowed(value.trim_matches('"')),
            Self::StripAll => Cow::Owned(value.replace('"', "")),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct FieldFormat {
    pub quotes: Quotes,
    pub shorten_paths: bool,
}

impl FieldFormat {
    pub const KEEP: Self = Self {
        quotes: Quotes::Keep,
        shorten_paths: false,
    };
    pub const KEEP_PATHS: Self = Self {
        quotes: Quotes::Keep,
        shorten_paths: true,
    };
    pub const TRIM: Self = Self {
        quotes: Quotes::Trim,
        shorten_paths: false,
    };
    pub const TRIM_PATHS: Self = Self {
        quotes: Quotes::Trim,
        shorten_paths: true,
    };
    pub const STRIP_ALL: Self = Self {
        quotes: Quotes::StripAll,
        shorten_paths: false,
    };
    pub const STRIP_ALL_PATHS: Self = Self {
        quotes: Quotes::StripAll,
        shorten_paths: true,
    };
}

#[derive(Clone, Copy, Debug)]
pub struct GroupFormat {
    pub with_level: bool,
    pub include_fields: bool,
    pub fields: FieldFormat,
}

impl GroupFormat {
    pub const NAME: Self = Self {
        with_level: false,
        include_fields: true,
        fields: FieldFormat::KEEP,
    };
    pub const NAME_ONLY: Self = Self {
        with_level: false,
        include_fields: false,
        fields: FieldFormat::KEEP,
    };
    pub const NAME_PATHS: Self = Self {
        with_level: false,
        include_fields: true,
        fields: FieldFormat::KEEP_PATHS,
    };
    pub const NAME_TRIM: Self = Self {
        with_level: false,
        include_fields: true,
        fields: FieldFormat::TRIM,
    };
    pub const NAME_TRIM_PATHS: Self = Self {
        with_level: false,
        include_fields: true,
        fields: FieldFormat::TRIM_PATHS,
    };
    pub const NAME_STRIP_ALL: Self = Self {
        with_level: false,
        include_fields: true,
        fields: FieldFormat::STRIP_ALL,
    };
    pub const NAME_STRIP_ALL_PATHS: Self = Self {
        with_level: false,
        include_fields: true,
        fields: FieldFormat::STRIP_ALL_PATHS,
    };
    pub const LEVEL_NAME: Self = Self {
        with_level: true,
        include_fields: true,
        fields: FieldFormat::KEEP,
    };
    pub const LEVEL_NAME_STRIP_ALL: Self = Self {
        with_level: true,
        include_fields: true,
        fields: FieldFormat::STRIP_ALL,
    };
}

#[derive(Clone, Copy, Debug)]
pub enum RecordLevels {
    Standard,
    OtherAsInfo,
    AssertError,
}

#[derive(Clone, Copy, Debug)]
pub struct RecordFilter {
    pub targets: &'static [&'static str],
    pub min_level: log::Level,
    pub levels: RecordLevels,
    pub message_quotes: Quotes,
}

#[derive(Clone, Copy, Debug)]
pub struct LineOptions {
    pub targets: &'static [&'static str],
    pub min_level: tracing::Level,
    pub group: GroupFormat,
    pub fields: FieldFormat,
    pub message_quotes: Quotes,
    pub records: Option<RecordFilter>,
}

fn matches_target(target: &str, prefixes: &[&str]) -> bool {
    prefixes.is_empty() || prefixes.iter().any(|prefix| target.starts_with(prefix))
}

pub fn format_field(name: &str, value: &str, fmt: FieldFormat) -> String {
    let unquoted = fmt.quotes.apply(value);
    let rendered = if fmt.shorten_paths && matches!(name, "path" | "file") {
        unquoted.rsplit(['/', '\\']).next().unwrap_or("")
    } else {
        unquoted.as_ref()
    };
    format!("{name}={rendered}")
}

pub fn group_label(group: &TraceGroup, fmt: GroupFormat) -> String {
    let mut out = if fmt.with_level {
        format!("{} {}", group.level, group.name)
    } else {
        group.name.clone()
    };
    if fmt.include_fields {
        for (key, value) in &group.fields {
            out.push(' ');
            out.push_str(&format_field(key, value, fmt.fields));
        }
    }
    out
}

pub fn collect_lines(trace: &Trace, opts: &LineOptions) -> Vec<String> {
    let groups = trace.groups();
    let by_id: BTreeMap<u64, &TraceGroup> = groups.iter().map(|group| (group.id, group)).collect();
    let group_of = |group_id: Option<u64>| {
        group_id
            .and_then(|id| by_id.get(&id))
            .map(|group| group_label(group, opts.group))
            .unwrap_or_else(|| "none".to_string())
    };

    let mut entries: Vec<(u64, String)> = Vec::new();
    for line in trace.lines() {
        if !matches_target(&line.target, opts.targets) || line.level > opts.min_level {
            continue;
        }
        let mut out = format!("{}: {}", group_of(line.group), line.level);
        if !line.message.is_empty() {
            write!(out, " message={}", opts.message_quotes.apply(&line.message)).unwrap();
        }
        for (key, value) in &line.fields {
            out.push(' ');
            out.push_str(&format_field(key, value, opts.fields));
        }
        entries.push((line.order, out));
    }

    if let Some(records) = opts.records {
        for record in trace.records() {
            if !matches_target(&record.target, records.targets) || record.level > records.min_level
            {
                continue;
            }
            let level = match records.levels {
                RecordLevels::Standard => match record.level {
                    log::Level::Error => "ERROR",
                    log::Level::Warn => "WARN",
                    log::Level::Info => "INFO",
                    log::Level::Debug => "DEBUG",
                    log::Level::Trace => "TRACE",
                },
                RecordLevels::OtherAsInfo => match record.level {
                    log::Level::Error => "ERROR",
                    log::Level::Warn => "WARN",
                    _ => "INFO",
                },
                RecordLevels::AssertError => {
                    assert_eq!(record.level, log::Level::Error);
                    "ERROR"
                }
            };
            entries.push((
                record.order,
                format!(
                    "{}: {level} message={}",
                    group_of(record.group),
                    records.message_quotes.apply(&record.message)
                ),
            ));
        }
    }

    entries.sort_by_key(|(order, _)| *order);
    entries.into_iter().map(|(_, text)| text).collect()
}
