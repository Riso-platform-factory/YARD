use yard_log_capture::Trace;

#[derive(Debug)]
pub enum Record {
    Group {
        id: tracing::span::Id,
        parent: Option<tracing::span::Id>,
        name: String,
        fields: Vec<(String, String)>,
    },
    Line {
        group: Option<tracing::span::Id>,
        level: tracing::Level,
        message: String,
        fields: Vec<(String, String)>,
        diagnostic: bool,
    },
}

impl Record {
    pub fn privacy_fields(&self) -> (&str, Vec<(&String, &String)>) {
        match self {
            Self::Group { name, fields, .. } => {
                let mut values: Vec<_> = fields.iter().map(|(k, v)| (k, v)).collect();
                values.push((name, name));
                ("span", values)
            }
            Self::Line {
                fields, message, ..
            } => {
                let mut values: Vec<_> = fields.iter().map(|(k, v)| (k, v)).collect();
                values.push((message, message));
                ("event", values)
            }
        }
    }
}

fn unquote(value: String) -> String {
    value
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .map(str::to_owned)
        .unwrap_or(value)
}

fn snapshot(trace: &Trace) -> Vec<Record> {
    let mut records = Vec::new();
    for group in trace.groups() {
        records.push((
            group.order,
            Record::Group {
                id: tracing::span::Id::from_u64(group.id),
                parent: group.parent.map(tracing::span::Id::from_u64),
                name: group.name,
                fields: group
                    .fields
                    .into_iter()
                    .map(|(k, v)| (k, unquote(v)))
                    .collect(),
            },
        ));
    }
    for mut line in trace.lines() {
        if !line.message.is_empty() {
            line.fields.insert("message".into(), line.message.clone());
        }
        records.push((
            line.order,
            Record::Line {
                group: line.group.map(tracing::span::Id::from_u64),
                level: line.level,
                message: unquote(line.message),
                fields: line
                    .fields
                    .into_iter()
                    .map(|(k, v)| (k, unquote(v)))
                    .collect(),
                diagnostic: false,
            },
        ));
    }
    for record in trace.records() {
        records.push((
            record.order,
            Record::Line {
                group: record.group.map(tracing::span::Id::from_u64),
                level: match record.level {
                    log::Level::Error => tracing::Level::ERROR,
                    log::Level::Warn => tracing::Level::WARN,
                    log::Level::Info => tracing::Level::INFO,
                    log::Level::Debug => tracing::Level::DEBUG,
                    log::Level::Trace => tracing::Level::TRACE,
                },
                fields: vec![("message".into(), record.message.clone())],
                message: record.message,
                diagnostic: true,
            },
        ));
    }
    records.sort_by_key(|(order, _)| *order);
    records.into_iter().map(|(_, record)| record).collect()
}

pub fn capture<R>(work: impl FnOnce() -> R) -> (R, Vec<Record>) {
    yard_log_capture::capture_logs(|trace| {
        let result = work();
        (result, snapshot(trace))
    })
}

pub fn text(records: &[Record]) -> String {
    records
        .iter()
        .map(|record| {
            let (kind, fields) = record.privacy_fields();
            let mut text = format!("{kind}\n");
            for (key, value) in fields {
                text.push_str(&format!("{key}={value}\n"));
            }
            text
        })
        .collect()
}

pub fn diagnostic_text(records: &[Record]) -> String {
    records
        .iter()
        .filter_map(|record| match record {
            Record::Line {
                level,
                message,
                diagnostic: true,
                ..
            } => Some(format!("{level} {message}\n")),
            _ => None,
        })
        .collect()
}

pub fn lines_in_named_group(records: &[Record], name: &str) -> Vec<(bool, tracing::Level, String)> {
    records
        .iter()
        .filter_map(|record| match record {
            Record::Line {
                group,
                level,
                message,
                ..
            } => {
                let in_group = records.iter().any(|record| {
                    matches!(record,
                        Record::Group { id, name: group_name, .. }
                        if Some(id) == group.as_ref() && group_name == name
                    )
                });
                Some((in_group, *level, message.clone()))
            }
            _ => None,
        })
        .collect()
}
