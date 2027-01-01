//! Loads and watches Zed and VS Code themes in the user's configuration folder.

use gpui::{App, Global, Task};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};
use tracing::Instrument;

use crate::{
    theme_catalog::{
        Catalog, Format, Source, ThemeEntry, WarningKey, Warnings, low_contrast, vscode,
    },
    theming::themes::family,
};

#[derive(Default)]
struct UserThemes {
    folders: BTreeMap<PathBuf, Arc<Folder>>,
    watchers: BTreeMap<PathBuf, Task<()>>,
}

impl Global for UserThemes {}

#[derive(Clone, Default)]
struct Folder {
    files: BTreeMap<PathBuf, FileState>,
    scan_error: Option<String>,
}

#[derive(Clone)]
struct FileState {
    dependencies: BTreeMap<FileKey, FileRead>,
    // Keep each root's current diagnostics so removing the last reference clears them.
    warnings: BTreeMap<WarningKey, Option<FileRead>>,
    good_count: usize,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct FileKey {
    path: PathBuf,
    include: bool,
}

type FileRead = Result<(PathBuf, Arc<[u8]>), String>;

struct CachedRead {
    result: FileRead,
    stamp: Option<(u64, SystemTime)>,
    used: bool,
}

#[derive(Default)]
struct Disk {
    root: PathBuf,
    reads: BTreeMap<FileKey, CachedRead>,
}

impl Disk {
    fn poll(
        &mut self,
        dir: &Path,
        previous: &Folder,
        bases: &Bases,
    ) -> Option<(tracing::Span, Batch)> {
        let update = Scan::check(self, dir, previous, false).map(|scan| {
            let group = load_span(dir);
            let batch = group.in_scope(|| scan.load(dir, previous, bases));
            (group, batch)
        });
        self.reads
            .retain(|_, cached| std::mem::take(&mut cached.used));
        update
    }

    #[allow(
        clippy::disallowed_methods,
        reason = "scoped worker or background executor"
    )]
    fn read(&mut self, key: FileKey) -> FileRead {
        let previous = self.reads.get(&key);
        if let Some(cached) = previous.filter(|cached| cached.used) {
            return cached.result.clone();
        }
        let mut stamp = None;
        let result = key
            .path
            .canonicalize()
            .map_err(|error| {
                if key.include {
                    format!("VS Code theme include cannot be resolved: {error}")
                } else {
                    error.to_string()
                }
            })
            .and_then(|path| {
                if key.include && !path.starts_with(&self.root) {
                    return Err("VS Code theme include escapes the themes folder".into());
                }
                let mut file = fs::File::open(&path).map_err(|error| error.to_string())?;
                // A second save can share the first save's timestamp on coarse clocks.
                if let Ok(metadata) = file.metadata()
                    && let Ok(modified) = metadata.modified()
                    && modified
                        .elapsed()
                        .is_ok_and(|age| age >= Duration::from_secs(2))
                {
                    stamp = Some((metadata.len(), modified));
                    if let Some(cached) = previous
                        && cached.stamp == stamp
                        && let Ok((canonical, _)) = &cached.result
                        && canonical == &path
                    {
                        return cached.result.clone();
                    }
                }
                tracing::trace!(file = %path.display(), "theme file read");
                let mut bytes = Vec::new();
                file.read_to_end(&mut bytes)
                    .map_err(|error| error.to_string())?;
                Ok((path, bytes.into()))
            });
        self.reads.insert(
            key,
            CachedRead {
                result: result.clone(),
                stamp,
                used: true,
            },
        );
        result
    }
}

struct Scan<'a> {
    disk: &'a mut Disk,
    changed: Vec<PathBuf>,
    removed: Vec<PathBuf>,
    error: Option<String>,
    missing: bool,
}

impl<'a> Scan<'a> {
    fn check(disk: &'a mut Disk, dir: &Path, previous: &Folder, initial: bool) -> Option<Self> {
        let mut scan = Self {
            disk,
            changed: Vec::new(),
            removed: Vec::new(),
            error: None,
            missing: false,
        };
        let paths = match list_files(dir) {
            Ok((root, paths)) => {
                scan.disk.root = root;
                paths
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                scan.missing = true;
                BTreeSet::new()
            }
            Err(error) => {
                let error = error.to_string();
                if previous.scan_error.as_ref() == Some(&error) {
                    return None;
                }
                scan.error = Some(error);
                return Some(scan);
            }
        };
        scan.removed.extend(
            previous
                .files
                .keys()
                .filter(|path| !paths.contains(*path))
                .cloned(),
        );
        for path in paths {
            if previous.files.get(&path).is_none_or(|file| {
                file.dependencies
                    .iter()
                    .any(|(key, read)| scan.disk.read(key.clone()) != *read)
            }) {
                scan.changed.push(path);
            }
        }
        (initial
            || !scan.removed.is_empty()
            || !scan.changed.is_empty()
            || previous.scan_error.is_some())
        .then_some(scan)
    }

    fn load(self, dir: &Path, previous: &Folder, bases: &Bases) -> Batch {
        let mut batch = Batch {
            missing: self.missing,
            ..Batch::default()
        };
        if let Some(error) = self.error {
            let mut warnings = Warnings::default();
            warnings.warn(dir, &error);
            batch.loaded.push((
                dir.to_owned(),
                None,
                warnings.into_entries().into_values().collect(),
            ));
            batch.scan_error = Some(error);
            return batch;
        }
        for path in self.removed {
            if previous.files[&path].good_count > 0 {
                batch.removed += 1;
                batch
                    .updates
                    .push((Source::UserFile(path.clone()), Vec::new()));
            }
            batch.files.insert(path, None);
        }
        let root = self.disk.root.clone();
        let previous_warnings: BTreeMap<_, _> = previous
            .files
            .values()
            .flat_map(|file| file.warnings.iter())
            .collect();
        let mut reported = BTreeSet::new();
        for path in self.changed {
            let mut dependencies = BTreeMap::new();
            let mut read = |path: &Path, include| {
                let key = FileKey {
                    path: path.to_owned(),
                    include,
                };
                let result = self.disk.read(key.clone());
                dependencies.insert(key, result.clone());
                result
            };
            let file = path.strip_prefix(dir).unwrap_or(&path);
            let mut warnings = Warnings::default();
            let entries = load_file(&root, &path, file, &mut read, bases, &mut warnings);
            batch.unused.append(&mut warnings.unused);
            let mut diagnostics = Vec::new();
            let mut active_warnings = BTreeMap::new();
            let mut record = |warning: WarningKey, version, message| {
                if previous_warnings.get(&warning).copied() != Some(&version)
                    && reported.insert(warning.clone())
                {
                    diagnostics.push(message);
                }
                active_warnings.insert(warning, version);
            };
            for ((file, reason), message) in warnings.into_entries() {
                // A child can report a problem in an included file. Its version
                // is the included file's observation, independent of this root.
                let owner = root.join(&file);
                let lexical = dir.join(&file);
                let (owner, version) = dependencies
                    .iter()
                    .find_map(|(key, read)| {
                        if let Ok((canonical, _)) = read
                            && (canonical == &owner || key.path == lexical)
                        {
                            return Some((canonical.clone(), Some(read.clone())));
                        }
                        (key.path == lexical).then(|| (owner.clone(), Some(read.clone())))
                    })
                    .unwrap_or((owner, None));
                record((owner, reason), version, message);
            }
            if let Some((entries, _)) = &entries {
                let mut contrast = Warnings::default();
                for entry in entries {
                    if let Some(ratio) = low_contrast(&entry.theme) {
                        contrast.low_contrast(file, &entry.theme.name, ratio);
                    }
                }
                for ((file, reason), message) in contrast.into_entries() {
                    record((root.join(file), reason), None, message);
                }
            }
            batch.loaded.push((
                file.to_owned(),
                entries.as_ref().map(|(entries, _)| entries.len()),
                diagnostics,
            ));
            let old_count = previous
                .files
                .get(&path)
                .map_or(0, |state| state.good_count);
            let mut good_count = old_count;
            if let Some((entries, ignored)) = entries {
                good_count = entries.len();
                batch.count += good_count;
                batch.ignored += ignored;
                match (old_count > 0, good_count > 0) {
                    (false, true) => batch.added += 1,
                    (true, true) => batch.changed += 1,
                    (true, false) => batch.removed += 1,
                    (false, false) => {}
                }
                if old_count > 0 || good_count > 0 {
                    batch
                        .updates
                        .push((Source::UserFile(path.clone()), entries));
                }
            }
            batch.files.insert(
                path,
                Some(FileState {
                    dependencies,
                    warnings: active_warnings,
                    good_count,
                }),
            );
        }
        batch
    }
}

fn list_files(dir: &Path) -> io::Result<(PathBuf, BTreeSet<PathBuf>)> {
    #[allow(
        clippy::disallowed_methods,
        reason = "scoped worker or background executor"
    )]
    let entries = fs::read_dir(dir)?;
    #[allow(
        clippy::disallowed_methods,
        reason = "scoped worker or background executor"
    )]
    let root = dir.canonicalize()?;
    let files = entries
        .map(|entry| {
            let path = entry?.path();
            #[allow(
                clippy::disallowed_methods,
                reason = "scoped worker or background executor"
            )]
            Ok(
                (path.extension().is_some_and(|ext| ext == "json") && !path.is_dir())
                    .then_some(path),
            )
        })
        .filter_map(Result::transpose)
        .collect::<io::Result<BTreeSet<_>>>()?;
    Ok((root, files))
}

struct Bases {
    dark: Arc<ThemeEntry>,
    light: Arc<ThemeEntry>,
}

impl Bases {
    fn get(cx: &App) -> Self {
        Self {
            dark: Catalog::bundled_base(cx, theme::Appearance::Dark).expect("bundled One Dark"),
            light: Catalog::bundled_base(cx, theme::Appearance::Light).expect("bundled One Light"),
        }
    }
}

fn load_file(
    root: &Path,
    path: &Path,
    file: &Path,
    read: &mut impl FnMut(&Path, bool) -> FileRead,
    bases: &Bases,
    warnings: &mut Warnings,
) -> Option<(Vec<ThemeEntry>, usize)> {
    let document = read(path, false).and_then(|(canonical, bytes)| {
        vscode::parse_document(&bytes).map(|document| (canonical, document))
    });
    let (canonical, document) = match document {
        Ok(document) => document,
        Err(error) => {
            warnings.warn(file, error);
            return None;
        }
    };
    match Format::classify(&document) {
        Format::Zed(entries) => {
            let themes = family(entries, file, warnings);
            (themes.len() == entries.len()).then_some((themes, 0))
        }
        Format::VsCode => {
            let parsed = vscode::load(root, &canonical, &document, warnings, |path| {
                read(path, true)
            })?;
            let name = document["name"]
                .as_str()
                .map(Into::into)
                .unwrap_or_else(|| file.file_stem().expect("JSON theme file").to_string_lossy());
            let base = match parsed.appearance() {
                theme::Appearance::Dark => &bases.dark,
                theme::Appearance::Light => &bases.light,
            };
            let (entry, ignored) = parsed.into_entry(&name, &base.theme);
            Some((vec![entry], ignored))
        }
        Format::Unknown => {
            warnings.warn(file, "not a theme in Zed or VS Code format");
            None
        }
    }
}

#[derive(Default)]
struct Batch {
    files: BTreeMap<PathBuf, Option<FileState>>,
    updates: Vec<(Source, Vec<ThemeEntry>)>,
    loaded: Vec<(PathBuf, Option<usize>, Vec<String>)>,
    unused: BTreeSet<(PathBuf, String)>,
    scan_error: Option<String>,
    missing: bool,
    count: usize,
    ignored: usize,
    added: usize,
    changed: usize,
    removed: usize,
}

impl Batch {
    fn publish(self, cx: &mut App, dir: &Path, span: &tracing::Span, reload: bool) {
        if self.missing {
            tracing::debug!("no themes folder");
        }
        crate::theme_catalog::log_unused(self.unused);
        for (file, count, warnings) in self.loaded {
            for warning in warnings {
                log::warn!("{warning}");
            }
            if let Some(themes) = count {
                tracing::debug!(file = %file.display(), themes, "theme file loaded");
            }
        }
        span.record("count", self.count);
        tracing::debug!(count = self.count, "user themes loaded");
        if self.ignored > 0 {
            tracing::debug!(ignored = self.ignored, "ignored VS Code color IDs");
        }
        let mut next = (*folder(cx, dir)).clone();
        next.scan_error = self.scan_error;
        for (path, file) in self.files {
            if let Some(file) = file {
                next.files.insert(path, file);
            } else {
                next.files.remove(&path);
            }
        }
        cx.default_global::<UserThemes>()
            .folders
            .insert(dir.to_owned(), Arc::new(next));

        if !self.updates.is_empty() {
            let _group = reload.then(|| {
                tracing::info_span!(
                    "themes-reconcile",
                    added = self.added,
                    changed = self.changed,
                    removed = self.removed,
                )
                .entered()
            });
            let previous_choices = crate::theme_list(cx);
            Catalog::replace(cx, self.updates);
            let choices_changed = previous_choices != crate::theme_list(cx);
            crate::theme_list::refresh(cx, choices_changed);
        }
    }
}

fn folder(cx: &App, dir: &Path) -> Arc<Folder> {
    cx.try_global::<UserThemes>()
        .and_then(|themes| themes.folders.get(dir))
        .cloned()
        .unwrap_or_default()
}

fn load_span(dir: &Path) -> tracing::Span {
    tracing::info_span!(
        "theme-load", source = "user", path = %dir.display(), count = tracing::field::Empty
    )
}

/// Loads changes in `dir` and returns how many of its themes are registered.
/// This waits for the initial load so the configured theme can be applied before opening a window.
pub fn load_user_themes(cx: &mut App, dir: &Path) -> usize {
    let group = load_span(dir);
    let _entered = group.enter();
    let previous = folder(cx, dir);
    let bases = Bases::get(cx);
    // TODO(foreground-blocking): The UI waits for the theme worker. Await the initial scan before applying the theme.
    // https://github.com/Riso-platform-factory/YARD/issues/223
    let batch = std::thread::scope(|scope| {
        scope
            .spawn(|| {
                Scan::check(&mut Disk::default(), dir, &previous, true)
                    .map(|scan| scan.load(dir, &previous, &bases))
            })
            .join()
            .expect("theme loading thread")
    });
    if let Some(batch) = batch {
        batch.publish(cx, dir, &group, false);
    } else {
        group.record("count", 0);
        tracing::debug!(count = 0, "user themes unchanged");
    }
    folder(cx, dir)
        .files
        .values()
        .map(|file| file.good_count)
        .sum()
}

/// Checks the themes folder once a second for the lifetime of the app.
pub fn watch_user_themes(cx: &mut App, dir: PathBuf) {
    let span = tracing::info_span!("themes-watch", path = %dir.display());
    let _group = span.enter();
    let themes = cx.default_global::<UserThemes>();
    if themes.watchers.contains_key(&dir) {
        return;
    }
    let first_watcher = themes.watchers.is_empty();
    themes.folders.entry(dir.clone()).or_default();
    tracing::debug!("started");
    let task_span = span.clone();
    let bases = Arc::new(Bases::get(cx));
    let watched_dir = dir.clone();
    let task = cx.spawn(async move |cx| {
        async move {
            let mut disk = Disk::default();
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let previous = cx.update(|cx| folder(cx, &dir));
                let (next_disk, update) = {
                    let dir = dir.clone();
                    let previous = previous.clone();
                    let bases = bases.clone();
                    cx.background_executor()
                        .spawn(
                            async move {
                                let update = disk.poll(&dir, &previous, &bases);
                                (disk, update)
                            }
                            .in_current_span(),
                        )
                        .await
                };
                disk = next_disk;
                let Some((group, batch)) = update else {
                    continue;
                };
                let _entered = group.enter();
                cx.update(|cx| {
                    if Arc::ptr_eq(&folder(cx, &dir), &previous) {
                        batch.publish(cx, &dir, &group, true);
                    }
                });
            }
        }
        .instrument(task_span)
        .await;
    });
    cx.global_mut::<UserThemes>()
        .watchers
        .insert(watched_dir, task);
    if first_watcher {
        cx.on_app_quit(|cx| {
            cx.global_mut::<UserThemes>().watchers.clear();
            std::future::ready(())
        })
        .detach();
    }
}
