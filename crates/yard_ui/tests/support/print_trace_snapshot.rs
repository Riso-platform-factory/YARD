use std::collections::BTreeMap;
use tracing::Level;
#[derive(Clone, Debug, Default)]
pub struct Fields {
    pub numeric: BTreeMap<String, u128>,
    pub non_numeric: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
pub struct SpanRecord {
    pub id: u64,
    pub name: String,
    pub target: String,
    pub level: Level,
    pub fields: Fields,
    pub entered: bool,
}

#[derive(Clone, Debug)]
pub struct EventRecord {
    pub group: Option<u64>,
    pub target: String,
    pub level: Level,
    pub fields: Fields,
}

#[derive(Clone, Debug)]
pub struct DiagnosticRecord {
    #[allow(dead_code)]
    pub level: log::Level,
    pub target: String,
    #[allow(dead_code)]
    pub line: String,
}

#[derive(Clone, Debug)]
pub struct Captured {
    pub spans: Vec<SpanRecord>,
    pub events: Vec<EventRecord>,
    pub diagnostics: Vec<DiagnosticRecord>,
}

fn fields(values: BTreeMap<String, String>) -> Fields {
    let mut fields = Fields::default();
    for (key, value) in values {
        if let Ok(count) = value.parse::<u128>() {
            fields.numeric.insert(key, count);
        } else {
            fields.non_numeric.insert(key, value);
        }
    }
    fields
}

pub fn capture_scoped<R>(body: impl FnOnce() -> R) -> (R, Captured) {
    yard_log_capture::capture_logs(|trace| {
        let result = body();
        let captured = Captured {
            spans: trace
                .groups()
                .into_iter()
                .map(|g| SpanRecord {
                    id: g.id,
                    name: g.name.clone(),
                    target: g.target.clone(),
                    level: g.level,
                    fields: fields(g.fields),
                    entered: g.entered,
                })
                .collect(),
            events: trace
                .lines()
                .into_iter()
                .map(|l| EventRecord {
                    group: l.group,
                    target: l.target,
                    level: l.level,
                    fields: {
                        let mut values = l.fields;
                        values.insert("message".into(), l.message);
                        fields(values)
                    },
                })
                .collect(),
            diagnostics: trace
                .records()
                .into_iter()
                .map(|r| DiagnosticRecord {
                    target: r.target,
                    level: r.level,
                    line: r.message,
                })
                .collect(),
        };
        (result, captured)
    })
}
