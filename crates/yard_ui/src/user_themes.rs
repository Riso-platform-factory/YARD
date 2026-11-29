//! Loads Zed and VS Code theme files from the user's `themes` folder.

use gpui::App;
use std::{fs, io, path::Path};

use crate::theme_catalog::{Catalog, Format, Source, Warnings, vscode};
use crate::theming::themes::family;

/// Registers every theme file of `dir`. Returns how many themes were registered.
pub fn load_user_themes(cx: &mut App, dir: &Path) -> usize {
    let group = tracing::info_span!(
        "theme-load", source = "user", path = %dir.display(), count = tracing::field::Empty
    );
    let _entered = group.enter();
    let count = load(cx, dir);
    group.record("count", count);
    tracing::debug!(count, "user themes loaded");
    count
}

fn load(cx: &mut App, dir: &Path) -> usize {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            tracing::debug!("no themes folder");
            return 0;
        }
        Err(error) => {
            log::warn!(
                "the themes folder {} cannot be read: {error}",
                dir.display()
            );
            return 0;
        }
    };
    let root = match dir.canonicalize() {
        Ok(root) => root,
        Err(error) => {
            log::warn!(
                "the themes folder {} cannot be resolved: {error}",
                dir.display()
            );
            return 0;
        }
    };

    let mut files = Vec::new();
    for entry in entries {
        match entry {
            Ok(entry) => {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.ends_with(".json") && !path.is_dir() {
                    files.push((name, path));
                }
            }
            Err(error) => {
                log::warn!("a theme file in {} cannot be read: {error}", dir.display());
            }
        }
    }
    files.sort_by(|(left, _), (right, _)| left.cmp(right));

    let mut warnings = Warnings::default();
    let mut count = 0;
    let mut ignored = 0;
    for (file, path) in files {
        let file_path = Path::new(&file);
        let canonical = match path.canonicalize() {
            Ok(path) => path,
            Err(error) => {
                warnings.warn(file_path, error.to_string());
                continue;
            }
        };
        let document = match vscode::read_document(&canonical) {
            Ok(document) => document,
            Err(error) => {
                warnings.warn(file_path, error);
                continue;
            }
        };
        let entries = match Format::classify(&document) {
            Format::Zed(entries) => family(entries, file_path, &mut warnings),
            Format::VsCode => {
                let Some(parsed) = vscode::load(&root, &canonical, &document, &mut warnings) else {
                    continue;
                };
                let name = document["name"]
                    .as_str()
                    .unwrap_or(file.strip_suffix(".json").expect("JSON theme file"));
                let Some(base) = Catalog::bundled_base(cx, parsed.appearance()) else {
                    log::error!("the bundled base theme for {file} is unavailable");
                    continue;
                };
                let (entry, ignored_ids) = parsed.into_entry(name, base);
                ignored += ignored_ids;
                vec![entry]
            }
            Format::Unknown => {
                warnings.warn(file_path, "not a theme in Zed or VS Code format");
                continue;
            }
        };
        let themes = entries.len();
        let source = root.join(path.file_name().expect("theme directory entry"));
        Catalog::insert(cx, Source::UserFile(source), entries);
        count += themes;
        tracing::debug!(file, themes, "theme file loaded");
    }
    if ignored > 0 {
        tracing::debug!(ignored, "ignored VS Code color IDs");
    }
    if count > 0 {
        crate::theme_setting::themes_reloaded(cx);
    }
    count
}
