use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use tracing::{Event, Metadata, Subscriber, field, span, subscriber::Interest};

type Fields = BTreeMap<String, String>;

#[derive(Default)]
struct Visitor(Fields);

impl field::Visit for Visitor {
    fn record_str(&mut self, field: &field::Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }

    fn record_debug(&mut self, field: &field::Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }
}

#[derive(Debug)]
pub(super) struct Group {
    pub(super) name: &'static str,
    pub(super) level: tracing::Level,
    pub(super) fields: Fields,
    #[allow(dead_code)]
    pub(super) parent: Option<span::Id>,
}

#[derive(Debug)]
pub(super) struct Line {
    pub(super) group: Option<span::Id>,
    pub(super) target: &'static str,
    pub(super) level: tracing::Level,
    pub(super) fields: Fields,
}

#[derive(Default)]
pub(super) struct Records {
    pub(super) groups: Vec<Group>,
    pub(super) entered: Vec<span::Id>,
    pub(super) lines: Vec<Line>,
}

#[derive(Clone, Default)]
pub(super) struct Trace(pub(super) Arc<Mutex<Records>>);

impl Subscriber for Trace {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &span::Attributes<'_>) -> span::Id {
        let mut visitor = Visitor::default();
        attributes.record(&mut visitor);
        let mut records = self.0.lock().unwrap();
        let parent = attributes.parent().cloned().or_else(|| {
            records
                .entered
                .last()
                .cloned()
                .filter(|_| attributes.is_contextual())
        });
        records.groups.push(Group {
            name: attributes.metadata().name(),
            level: *attributes.metadata().level(),
            fields: visitor.0,
            parent,
        });
        span::Id::from_u64(records.groups.len() as u64)
    }

    fn record(&self, id: &span::Id, values: &span::Record<'_>) {
        let mut visitor = Visitor::default();
        values.record(&mut visitor);
        self.0.lock().unwrap().groups[id.into_u64() as usize - 1]
            .fields
            .extend(visitor.0);
    }

    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut visitor = Visitor::default();
        event.record(&mut visitor);
        let mut records = self.0.lock().unwrap();
        let group = records.entered.last().cloned();
        records.lines.push(Line {
            group,
            target: event.metadata().target(),
            level: *event.metadata().level(),
            fields: visitor.0,
        });
    }

    fn enter(&self, id: &span::Id) {
        self.0.lock().unwrap().entered.push(id.clone());
    }

    fn exit(&self, id: &span::Id) {
        assert_eq!(self.0.lock().unwrap().entered.pop().as_ref(), Some(id));
    }
}

impl Records {
    pub(super) fn group_since(&self, mark: usize, name: &str) -> (span::Id, &Group) {
        let matching: Vec<_> = self
            .groups
            .iter()
            .enumerate()
            .skip(mark)
            .filter(|(_, group)| group.name == name)
            .collect();
        let [(index, group)] = matching.as_slice() else {
            panic!("expected one {name} group, got {matching:#?}");
        };
        assert_eq!(group.level, tracing::Level::INFO);
        assert!(
            !self
                .entered
                .contains(&span::Id::from_u64(*index as u64 + 1))
        );
        (span::Id::from_u64(*index as u64 + 1), group)
    }

    pub(super) fn lines_since(&self, mark: usize) -> &[Line] {
        &self.lines[mark..]
    }

    pub(super) fn menu_installs_since(&self, group_mark: usize) -> usize {
        self.groups[group_mark..]
            .iter()
            .filter(|group| group.name == "menus-set")
            .count()
    }

    pub(super) fn work_since(&self, group_mark: usize, line_mark: usize) -> (usize, usize) {
        let rebuilds = self
            .lines_since(line_mark)
            .iter()
            .filter(|line| {
                line.level == tracing::Level::DEBUG
                    && line
                        .fields
                        .get("message")
                        .is_some_and(|message| message == "bindings rebuilt")
            })
            .count();
        (rebuilds, self.menu_installs_since(group_mark))
    }
}
