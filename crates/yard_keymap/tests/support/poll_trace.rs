//! Tracing subscriber for `keymap_reload` that checks `is_main_thread()` inside
//! `Subscriber::event` when `yard_paths` emits a `checked` event.

use std::{
    cell::RefCell,
    path::Path,
    sync::{Arc, Mutex},
};

#[derive(Clone, Debug)]
pub struct CheckedPoll {
    pub path: String,
    pub on_main_thread: Option<bool>,
}

#[derive(Default)]
pub struct PollEvents {
    pub checked: Vec<CheckedPoll>,
    pub reloads: usize,
}

type SharedPollEvents = Arc<Mutex<PollEvents>>;
type DispatcherSlot = RefCell<Option<Arc<dyn gpui::PlatformDispatcher>>>;

thread_local! {
    static ACTIVE_DISPATCHER: DispatcherSlot = const { RefCell::new(None) };
}

pub struct DispatcherGuard;

impl DispatcherGuard {
    pub fn install(executor: &gpui::BackgroundExecutor) -> Self {
        let dispatcher = executor.dispatcher().clone();
        ACTIVE_DISPATCHER.with(|slot| {
            *slot.borrow_mut() = Some(dispatcher);
        });
        Self
    }
}

impl Drop for DispatcherGuard {
    fn drop(&mut self) {
        ACTIVE_DISPATCHER.with(|slot| {
            *slot.borrow_mut() = None;
        });
    }
}

#[derive(Default)]
struct PathVisitor {
    message: Option<String>,
    path: Option<String>,
}

impl tracing::field::Visit for PathVisitor {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        match field.name() {
            "message" => self.message = Some(value.to_owned()),
            "path" => self.path = Some(value.to_owned()),
            _ => {}
        }
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        match field.name() {
            "message" => self.message = Some(format!("{value:?}")),
            "path" => self.path = Some(format!("{value:?}")),
            _ => {}
        }
    }
}

#[derive(Clone, Default)]
pub struct PollTrace {
    pub events: SharedPollEvents,
}

impl PollTrace {
    pub fn checked_count(&self, path: &Path) -> usize {
        self.events
            .lock()
            .unwrap()
            .checked
            .iter()
            .filter(|event| path_matches(&event.path, path))
            .count()
    }

    pub fn checked_len(&self) -> usize {
        self.events.lock().unwrap().checked.len()
    }

    pub fn reloads(&self) -> usize {
        self.events.lock().unwrap().reloads
    }
}

impl tracing::Subscriber for PollTrace {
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
        if attributes.metadata().target().starts_with("yard_keymap")
            && attributes.metadata().name() == "keymap-reload"
        {
            self.events.lock().unwrap().reloads += 1;
        }
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        if !event.metadata().target().starts_with("yard_paths") {
            return;
        }
        let mut visitor = PathVisitor::default();
        event.record(&mut visitor);
        if visitor.message.as_deref() == Some("checked")
            && let Some(path) = visitor.path
        {
            let on_main_thread =
                ACTIVE_DISPATCHER.with(|slot| slot.borrow().as_ref().map(|d| d.is_main_thread()));
            self.events.lock().unwrap().checked.push(CheckedPoll {
                path,
                on_main_thread,
            });
        }
    }

    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

pub fn path_matches(recorded: &str, path: &Path) -> bool {
    let display_path = path.display().to_string();
    let debug_path = format!("{path:?}");
    recorded == display_path || recorded == debug_path
}
