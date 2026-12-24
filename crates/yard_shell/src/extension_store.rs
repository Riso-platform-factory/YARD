//! Per-extension key/value stores persisted as JSON files.

use gpui::{App, Global};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use yard_migrate::LoadStatus;
use yard_paths::write_atomic;
use yard_state::{StoreValues, encode_store, load_store};

use super::node_state::{STATE_SAVE_DELAY, STATE_SAVE_MAX_WAIT};
use super::save_queue::{OnQuit, SaveQueue, SaveReason, Write};
use super::shell::{SavedFiles, record_saved_file, skip_saved_file};

#[derive(Default)]
struct ExtensionStores {
    dir: Option<PathBuf>,
    extensions: BTreeMap<String, ExtensionStore>,
    no_folder_logged: bool,
    quitting: bool,
}

impl Global for ExtensionStores {}

pub(super) struct ExtensionStore {
    pub(super) values: StoreValues,
    saves: SaveQueue,
}

/// Sets the folder used to load and persist extension values.
pub fn set_store_dir(cx: &mut App, dir: PathBuf) {
    cx.default_global::<SavedFiles>();
    let stores = cx.default_global::<ExtensionStores>();
    if stores.dir.is_some() || !stores.extensions.is_empty() {
        log::error!("the store folder must be set once before any extension store is read");
        return;
    }
    stores.dir = Some(dir);
    // A store first loaded by a quit observer is too late to run its own.
    cx.on_app_quit(|cx| {
        cx.global_mut::<ExtensionStores>().quitting = true;
        std::future::ready(())
    })
    .detach();
}

pub(super) fn valid_store_key(key: &str) -> bool {
    if key.is_empty() {
        tracing::info!(reason = "empty key", "refused");
        return false;
    }
    true
}

pub(super) fn extension_store<'a>(cx: &'a mut App, name: &str) -> &'a mut ExtensionStore {
    let stores = cx.default_global::<ExtensionStores>();
    if !stores.extensions.contains_key(name) {
        let values = if let Some(dir) = &stores.dir {
            let path = dir.join(format!("{name}.json"));
            read_store_file(cx, name, &path)
        } else {
            if !std::mem::replace(&mut stores.no_folder_logged, true) {
                tracing::debug!("no store folder");
            }
            StoreValues::new()
        };
        let extension = name.to_owned();
        let saves = SaveQueue::new(
            cx,
            STATE_SAVE_DELAY,
            Some(STATE_SAVE_MAX_WAIT),
            OnQuit::Pending,
            move |cx, reason| capture_store(cx, &extension, reason),
        );
        cx.global_mut::<ExtensionStores>()
            .extensions
            .insert(name.into(), ExtensionStore { values, saves });
    }
    cx.global_mut::<ExtensionStores>()
        .extensions
        .get_mut(name)
        .expect("store is loaded")
}

fn read_store_file(cx: &App, name: &str, path: &Path) -> StoreValues {
    let _group =
        tracing::info_span!("store-read", extension = name, file = %path.display()).entered();
    let loaded = load_store(path);
    record_saved_file(cx, path, &loaded);
    if loaded.status == LoadStatus::Missing {
        tracing::debug!("no saved values");
    }
    if let Some(values) = &loaded.value {
        tracing::debug!(keys = values.len(), "read");
    }
    loaded.value.unwrap_or_default()
}

pub(super) fn store_changed(cx: &mut App, name: &str) {
    let stores = cx.global::<ExtensionStores>();
    if !stores.quitting && stores.dir.is_some() {
        stores.extensions[name].saves.changed(cx);
    }
}

fn capture_store(cx: &App, name: &str, reason: SaveReason) -> Option<Write> {
    let stores = cx.global::<ExtensionStores>();
    let path = stores.dir.as_ref()?.join(format!("{name}.json"));
    let store = &stores.extensions[name];
    let values = store.values.clone();
    let extension = name.to_owned();
    let keys = values.len();
    let save_group =
        move || tracing::info_span!("store-save", extension, keys, reason = reason.as_str());
    if skip_saved_file(cx, &path, &save_group) {
        return None;
    }
    let group = (reason == SaveReason::Change).then(&save_group);
    Some(Box::new(move || {
        let _group = group.unwrap_or_else(save_group).entered();
        let text = encode_store(&values);
        if write_atomic(&path, text.as_bytes()).is_err() {
            return false;
        }
        tracing::debug!("saved");
        true
    }))
}
