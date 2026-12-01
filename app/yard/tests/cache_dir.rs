use gpui::{Global, TestAppContext};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tracing::{Event, Metadata, Subscriber, span};
use yard_shell::Extension;
use yard_test::TestApp;

struct Thumbnails(Extension);
impl Global for Thumbnails {}

struct SearchIndex(Extension);
impl Global for SearchIndex {}

struct CacheWork {
    dir: PathBuf,
    exists_at_boundary: Arc<Mutex<Vec<bool>>>,
}

impl Subscriber for CacheWork {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.is_span() && metadata.name() == "cache-dir"
    }

    fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
        span::Id::from_u64(1)
    }

    fn record(&self, _: &span::Id, _: &span::Record<'_>) {}
    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}
    fn event(&self, _: &Event<'_>) {}

    fn enter(&self, _: &span::Id) {
        self.exists_at_boundary
            .lock()
            .unwrap()
            .push(self.dir.is_dir());
    }

    fn exit(&self, _: &span::Id) {
        self.exists_at_boundary
            .lock()
            .unwrap()
            .push(self.dir.is_dir());
    }
}

fn assert_creates_inside_cache_group(cx: &TestAppContext, ext: &Extension, dir: &Path) {
    let exists_at_boundary = Arc::new(Mutex::new(Vec::new()));
    let work = CacheWork {
        dir: dir.to_path_buf(),
        exists_at_boundary: exists_at_boundary.clone(),
    };
    let actual = tracing::subscriber::with_default(work, || cx.update(|cx| ext.cache_dir(cx)))
        .expect("cache directory can be created");
    assert_eq!(actual, dir);
    assert!(dir.is_dir());
    assert_eq!(
        *exists_at_boundary.lock().unwrap(),
        [false, true],
        "the folder must be created within the cache-dir group"
    );
}

#[gpui::test]
fn extension_caches_are_lazy_isolated_and_recreated_after_deletion(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .extension("thumbnails", |cx, ext| {
            cx.set_global(Thumbnails(ext.clone()))
        })
        .extension("search-index", |cx, ext| {
            cx.set_global(SearchIndex(ext.clone()))
        })
        .boot(cx);
    let root = app.paths().cache_dir();
    assert!(!root.exists(), "startup must leave the cache uncreated");

    let (thumbnails, search_index) = cx.read(|cx| {
        (
            cx.global::<Thumbnails>().0.clone(),
            cx.global::<SearchIndex>().0.clone(),
        )
    });
    let thumbnails_dir = root.join("thumbnails");
    assert_creates_inside_cache_group(cx, &thumbnails, &thumbnails_dir);
    assert!(!root.join("search-index").exists());
    fs::write(thumbnails_dir.join("entry.bin"), b"thumbnail").unwrap();

    let search_dir = cx.update(|cx| search_index.cache_dir(cx)).unwrap();
    assert_eq!(search_dir, root.join("search-index"));
    assert!(search_dir.is_dir());
    assert!(!search_dir.join("entry.bin").exists());
    fs::write(search_dir.join("entry.bin"), b"search index").unwrap();
    assert_eq!(
        fs::read(thumbnails_dir.join("entry.bin"))
            .unwrap()
            .as_slice(),
        b"thumbnail"
    );
    assert_eq!(
        fs::read(search_dir.join("entry.bin")).unwrap().as_slice(),
        b"search index"
    );

    fs::remove_dir_all(&search_dir).unwrap();
    assert_creates_inside_cache_group(cx, &search_index, &search_dir);
}
