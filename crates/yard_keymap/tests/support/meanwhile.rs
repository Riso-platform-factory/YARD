//! Fault-injection subscriber for concurrent-edit retry tests in `yard_keymap`.
//!
//! Hooks `new_span("file-write")` to overwrite the keymap file between reading and
//! atomic replacement.

use std::{
    collections::VecDeque,
    fs,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

type Replacement = Box<dyn FnOnce() + Send>;
type Replacements = Arc<Mutex<VecDeque<Replacement>>>;

#[derive(Clone, Default)]
pub struct Meanwhile {
    pub replacements: Replacements,
    pub writes: Arc<AtomicUsize>,
}

impl Meanwhile {
    pub fn edit(&self, path: &Path, content: &'static str) {
        let path = path.to_owned();
        self.replacements
            .lock()
            .unwrap()
            .push_back(Box::new(move || fs::write(path, content).unwrap()));
    }
}

impl tracing::Subscriber for Meanwhile {
    fn register_callsite(
        &self,
        _: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::sometimes()
    }

    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        if attributes.metadata().name() == "file-write" {
            self.writes.fetch_add(1, Ordering::Relaxed);
            let replacement = self.replacements.lock().unwrap().pop_front();
            if let Some(replacement) = replacement {
                replacement();
            }
        }
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, _: &tracing::Event<'_>) {}
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}
