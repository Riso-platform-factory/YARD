use super::{Completion, Failure};
use crate::SystemEventsBackend;
use gpui::{ActivityGuard, SharedString};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicUsize, Ordering},
    },
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FakeKeepAwakeMode {
    #[default]
    Grant,
    Unavailable,
    Refuse,
    Manual,
}

#[derive(Clone, Default)]
pub(in super::super) struct FakeKeepAwake(Arc<Mutex<Memory>>);

#[derive(Default)]
struct Memory {
    mode: FakeKeepAwakeMode,
    reasons: Vec<SharedString>,
    active: BTreeMap<usize, SharedString>,
    releases: usize,
    pending: VecDeque<PendingKeepAwake>,
}

impl FakeKeepAwake {
    pub(in super::super) fn request(&self, reason: SharedString, completion: Completion) {
        let mut memory = self.0.lock().unwrap();
        let pending = PendingKeepAwake {
            id: memory.reasons.len(),
            reason: reason.clone(),
            memory: Arc::downgrade(&self.0),
            completion,
        };
        memory.reasons.push(reason);
        let mode = memory.mode;
        if mode == FakeKeepAwakeMode::Manual {
            memory.pending.push_back(pending);
            return;
        }
        drop(memory);
        match mode {
            FakeKeepAwakeMode::Grant => {
                pending.grant();
            }
            FakeKeepAwakeMode::Unavailable => pending.unavailable(),
            FakeKeepAwakeMode::Refuse => pending.refuse(),
            FakeKeepAwakeMode::Manual => unreachable!(),
        }
    }
}

/// A request waiting for the fake system's response.
pub struct PendingKeepAwake {
    id: usize,
    reason: SharedString,
    memory: Weak<Mutex<Memory>>,
    completion: Completion,
}

impl PendingKeepAwake {
    pub fn reason(&self) -> &str {
        &self.reason
    }

    pub fn grant(self) -> FakeKeepAwakeAssertion {
        let releases = Arc::new(AtomicUsize::new(0));
        let assertion = FakeKeepAwakeAssertion(releases.clone());
        let memory = self.memory.upgrade();
        let id = self.id;
        if let Some(memory) = &memory {
            memory.lock().unwrap().active.insert(id, self.reason);
        }
        self.completion.finish(Ok(ActivityGuard::new(move || {
            if let Some(memory) = memory {
                let mut memory = memory.lock().unwrap();
                memory.active.remove(&id);
                memory.releases += 1;
            }
            releases.fetch_add(1, Ordering::Relaxed);
        })));
        assertion
    }

    pub fn refuse(self) {
        self.completion.finish(Err(Failure::Refused));
    }

    pub fn unavailable(self) {
        self.completion.finish(Err(Failure::Unavailable));
    }
}

/// Observes releases of one assertion from the fake system.
pub struct FakeKeepAwakeAssertion(Arc<AtomicUsize>);

impl FakeKeepAwakeAssertion {
    pub fn release_count(&self) -> usize {
        self.0.load(Ordering::Relaxed)
    }
}

impl SystemEventsBackend {
    fn with_fake_keep_awake<T: Default>(&self, f: impl FnOnce(&mut Memory) -> T) -> T {
        self.keep_awake_fake()
            .map_or_else(T::default, |fake| f(&mut fake.0.lock().unwrap()))
    }

    #[doc(hidden)]
    pub fn set_keep_awake_mode(&self, mode: FakeKeepAwakeMode) {
        self.with_fake_keep_awake(|memory| memory.mode = mode);
    }

    #[doc(hidden)]
    pub fn take_pending_keep_awake(&self) -> Option<PendingKeepAwake> {
        self.with_fake_keep_awake(|memory| memory.pending.pop_front())
    }

    #[doc(hidden)]
    pub fn keep_awake_request_count(&self) -> usize {
        self.with_fake_keep_awake(|memory| memory.reasons.len())
    }

    #[doc(hidden)]
    pub fn keep_awake_active_count(&self) -> usize {
        self.with_fake_keep_awake(|memory| memory.active.len())
    }

    #[doc(hidden)]
    pub fn keep_awake_release_count(&self) -> usize {
        self.with_fake_keep_awake(|memory| memory.releases)
    }

    #[doc(hidden)]
    pub fn keep_awake_reasons(&self) -> Vec<String> {
        self.with_fake_keep_awake(|memory| memory.reasons.iter().map(ToString::to_string).collect())
    }

    #[doc(hidden)]
    pub fn keep_awake_active_reasons(&self) -> Vec<String> {
        self.with_fake_keep_awake(|memory| {
            memory.active.values().map(ToString::to_string).collect()
        })
    }
}
