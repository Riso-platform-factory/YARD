use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

pub struct LockDirState {
    pub dir: PathBuf,
    pub backup: PathBuf,
    pub next_id: AtomicU64,
    pub backup_span_id: AtomicU64,
    pub locked: AtomicBool,
}

#[derive(Clone)]
pub struct LockDirAfterBackup(pub Arc<LockDirState>);

impl tracing::Subscriber for LockDirAfterBackup {
    fn register_callsite(
        &self,
        _: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::always()
    }

    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let id = self.0.next_id.fetch_add(1, Ordering::SeqCst) + 1;
        if attributes.metadata().name() == "file-backup" {
            self.0.backup_span_id.store(id, Ordering::SeqCst);
        }
        tracing::span::Id::from_u64(id)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, _: &tracing::Event<'_>) {}
    fn enter(&self, _: &tracing::span::Id) {}

    fn exit(&self, span: &tracing::span::Id) {
        let id = span.into_u64();
        if self
            .0
            .backup_span_id
            .compare_exchange(id, 0, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            assert!(
                self.0.backup.is_file(),
                "backup file must already exist when `file-backup` exits"
            );
            fs::set_permissions(&self.0.dir, fs::Permissions::from_mode(0o555)).unwrap();
            self.0.locked.store(true, Ordering::SeqCst);
        }
    }
}
