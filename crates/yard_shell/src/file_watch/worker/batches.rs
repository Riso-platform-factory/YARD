use super::{
    FileWatchClock, FileWatchEvent, RawWatchEvent, Watch, backend::same_name, shared_warning,
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread::Thread,
    time::{Duration, Instant},
};

const BATCH_WINDOW: Duration = Duration::from_millis(100);
const RAW_EVENT_LIMIT: usize = 1024;

/// Only registered folders have an inbox entry. The native callback can
/// replace a full batch with one rescan without queuing more work.
pub(super) struct Inbox {
    clock: Option<Arc<dyn FileWatchClock>>,
    worker: Thread,
    folders: Mutex<HashMap<PathBuf, Slot>>,
}

struct Slot {
    watches: Vec<Arc<Watch>>,
    case_sensitive: bool,
    batch: Option<Batch>,
}

impl Inbox {
    pub(super) fn new(worker: Thread, clock: Option<Arc<dyn FileWatchClock>>) -> Self {
        Self {
            worker,
            clock,
            folders: Mutex::default(),
        }
    }

    pub(super) fn now(&self) -> Instant {
        self.clock
            .as_ref()
            .map_or_else(Instant::now, |clock| clock.now())
    }

    pub(super) fn set_watches(
        &self,
        folder: &Path,
        case_sensitive: bool,
        watches: Vec<Arc<Watch>>,
    ) {
        self.folders
            .lock()
            .unwrap()
            .entry(folder.to_owned())
            .and_modify(|slot| slot.watches.clone_from(&watches))
            .or_insert(Slot {
                watches,
                case_sensitive,
                batch: None,
            });
    }

    pub(super) fn unregister(&self, folder: &Path) {
        self.folders.lock().unwrap().remove(folder);
    }

    pub(super) fn push(&self, event: RawWatchEvent) {
        let now = self.now();
        let event = Arc::new(event);
        let mut folders = self.folders.lock().unwrap();
        let mut affected = None;
        let mut wake = false;

        let mut push = |folder: &Path, slot: &mut Slot| {
            wake |= slot.batch.is_none();
            let batch = slot.batch.get_or_insert_with(|| Batch {
                deadline: now + BATCH_WINDOW,
                events: Some(Vec::new()),
                folder_removed: false,
            });
            batch.push(folder, &event, slot.case_sensitive);
        };

        if let RawWatchEvent::BackendFailed { paths } = &*event {
            let mut watches = Vec::new();
            for (path, slot) in &mut *folders {
                if paths.is_empty() || paths.iter().any(|scope| in_scope(path, scope)) {
                    watches.extend(slot.watches.iter().cloned());
                    push(path, slot);
                }
            }
            affected = Some(watches);
        } else if let RawWatchEvent::Rescan { folder } = &*event {
            for (path, slot) in &mut *folders {
                if folder.as_ref().is_none_or(|scope| in_scope(path, scope)) {
                    push(path, slot);
                }
            }
        } else {
            let (first, second) = match &*event {
                RawWatchEvent::Changed(path)
                | RawWatchEvent::Removed(path)
                | RawWatchEvent::RenamedFrom(path)
                | RawWatchEvent::RenamedTo(path)
                | RawWatchEvent::RenamedAny(path) => (path, None),
                RawWatchEvent::Renamed { from, to } => (from, Some(to)),
                RawWatchEvent::Rescan { .. } | RawWatchEvent::BackendFailed { .. } => {
                    unreachable!()
                }
            };
            let mut visited = [None; 4];
            let mut index = 0;
            for path in [Some(first), second].into_iter().flatten() {
                for folder in [Some(path.as_path()), path.parent()].into_iter().flatten() {
                    if !visited.contains(&Some(folder)) {
                        visited[index] = Some(folder);
                        index += 1;
                        if let Some(slot) = folders.get_mut(folder) {
                            push(folder, slot);
                        } else {
                            for (canonical, slot) in &mut *folders {
                                if !slot.case_sensitive && same_path(canonical, folder, false) {
                                    push(canonical, slot);
                                }
                            }
                        }
                    }
                }
            }
        }
        drop(folders);
        if let Some(affected) = affected {
            shared_warning(&affected, "file watch backend failed (unavailable)");
        }
        if wake {
            self.worker.unpark();
        }
    }

    pub(super) fn take_due(&self, now: Instant) -> Vec<(PathBuf, Batch)> {
        self.folders
            .lock()
            .unwrap()
            .iter_mut()
            .filter_map(|(folder, slot)| {
                if slot
                    .batch
                    .as_ref()
                    .is_some_and(|batch| batch.deadline <= now)
                {
                    slot.batch.take().map(|batch| (folder.clone(), batch))
                } else {
                    None
                }
            })
            .collect()
    }

    pub(super) fn next_deadline(&self) -> Option<Instant> {
        self.folders
            .lock()
            .unwrap()
            .values()
            .filter_map(|slot| slot.batch.as_ref().map(|batch| batch.deadline))
            .min()
    }
}

fn in_scope(path: &Path, scope: &Path) -> bool {
    path.starts_with(scope) || scope.parent() == Some(path)
}

fn same_path(left: &Path, right: &Path, case_sensitive: bool) -> bool {
    same_name(left.as_os_str(), right.as_os_str(), case_sensitive)
}

pub(super) struct Batch {
    deadline: Instant,
    events: Option<Vec<Arc<RawWatchEvent>>>,
    pub(super) folder_removed: bool,
}

impl Batch {
    fn push(&mut self, folder: &Path, event: &Arc<RawWatchEvent>, case_sensitive: bool) {
        self.folder_removed |= match &**event {
            RawWatchEvent::Removed(path) | RawWatchEvent::RenamedFrom(path) => {
                same_path(path, folder, case_sensitive)
            }
            RawWatchEvent::Renamed { from, .. } => same_path(from, folder, case_sensitive),
            _ => false,
        };
        if let Some(events) = &mut self.events {
            if events.len() >= RAW_EVENT_LIMIT
                || matches!(
                    &**event,
                    RawWatchEvent::Rescan { .. } | RawWatchEvent::BackendFailed { .. }
                )
            {
                self.events = None;
            } else {
                events.push(event.clone());
            }
        }
    }

    pub(super) fn classify(
        &self,
        folder: &Path,
        file: &Path,
        case_sensitive: bool,
    ) -> Option<Change> {
        let Some(events) = &self.events else {
            return Some(Change::Rescan);
        };
        let name = file.file_name()?;
        let parent = file.parent()?;
        let same_parent = |path: &Path| {
            path.parent()
                .is_some_and(|parent| same_path(parent, folder, case_sensitive))
        };
        let matches = |path: &Path| {
            same_parent(path)
                && path
                    .file_name()
                    .is_some_and(|candidate| same_name(name, candidate, case_sensitive))
        };
        let mut touched = false;
        let mut folder_moved = false;
        let mut renames = Vec::new();
        let mut moved_to_same_name = false;
        let mut possible_replacement = false;
        for event in events {
            match &**event {
                RawWatchEvent::Renamed { from, to } if matches(from) && from != to => {
                    touched = true;
                    moved_to_same_name = matches(to);
                    possible_replacement = false;
                    renames.push(FileWatchEvent::Renamed {
                        from: file.to_owned(),
                        to: if same_parent(to) {
                            parent.join(to.file_name().expect("rename has a destination name"))
                        } else {
                            to.strip_prefix(folder)
                                .map_or_else(|_| to.clone(), |suffix| parent.join(suffix))
                        },
                    });
                }
                RawWatchEvent::Renamed { to, .. }
                | RawWatchEvent::RenamedTo(to)
                | RawWatchEvent::Changed(to)
                    if matches(to) =>
                {
                    touched = true;
                    possible_replacement = true;
                }
                RawWatchEvent::Removed(path)
                | RawWatchEvent::RenamedFrom(path)
                | RawWatchEvent::RenamedAny(path)
                    if matches(path) =>
                {
                    touched = true;
                }
                RawWatchEvent::RenamedAny(path) if same_path(path, folder, case_sensitive) => {
                    folder_moved = true
                }
                _ => {}
            }
        }
        if touched {
            Some(Change::Touched {
                renames,
                report_present: !moved_to_same_name || possible_replacement,
            })
        } else {
            folder_moved.then_some(Change::CheckFolder)
        }
    }
}

pub(super) enum Change {
    Rescan,
    CheckFolder,
    Touched {
        renames: Vec<FileWatchEvent>,
        report_present: bool,
    },
}

impl Change {
    // A target rename changes the link's contents or leaves it dangling.
    // It never renames the subscribed path.
    pub(super) fn through_link(self) -> Self {
        match self {
            Self::Touched { .. } => Self::Touched {
                renames: Vec::new(),
                report_present: true,
            },
            other => other,
        }
    }

    pub(super) fn events(self, present: bool) -> Vec<FileWatchEvent> {
        let (mut renames, report_present) = match self {
            Change::Rescan => return vec![FileWatchEvent::Rescan],
            Change::CheckFolder => return Vec::new(),
            Change::Touched {
                renames,
                report_present,
            } => (renames, report_present),
        };
        if present && report_present {
            renames.push(FileWatchEvent::Changed);
        } else if renames.is_empty() {
            renames.push(FileWatchEvent::Removed);
        }
        renames
    }
}
