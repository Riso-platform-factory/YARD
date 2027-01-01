//! The main window's place, size, and screen, saved when they change and
//! used at the next start, as Zed's workspace saves its window bounds.

use gpui::{
    App, AppContext as _, Bounds, Context, DisplayId, Global, PlatformDisplay, Window,
    WindowBounds, point, px, size,
};
use serde::{Deserialize, Serialize};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};
use yard_migrate::{Format, LoadStatus};

use super::save_queue::{OnQuit, SaveQueue, SaveReason, Write};
use super::shell::{
    SavedFiles, record_saved_file, saved_file_checked, skip_saved_file, window_placement,
};

/// The version of the file's format.
pub const WINDOW_FORMAT: Format = Format {
    name: "window",
    current: 1,
    steps: &[],
};

/// How long a save waits after a change, so that a drag or a resize writes
/// once at its end.
pub(super) const SAVE_DELAY: Duration = Duration::from_millis(100);

/// Tracks the restore rectangle even on X11, where GPUI reports fullscreen
/// geometry as ordinary bounds.
#[derive(Default)]
pub(super) struct WindowPlacement {
    normal: Cell<Option<Bounds<gpui::Pixels>>>,
    normal_outer_size: Cell<Option<gpui::Size<gpui::Pixels>>>,
    fullscreen_size: Cell<Option<gpui::Size<gpui::Pixels>>>,
    pub(super) fullscreen_target: Cell<Option<bool>>,
    fullscreen_confirmed: Cell<bool>,
}

impl WindowPlacement {
    pub(super) fn confirm_fullscreen(&self, window: &mut Window, cx: &mut App) {
        // GPUI calls both observers synchronously, in either registration order.
        self.fullscreen_confirmed.set(true);
        window.bounds_changed(cx);
        self.fullscreen_confirmed.set(false);
    }

    pub(super) fn seed(&self, bounds: Option<WindowBounds>) {
        if let Some(WindowBounds::Maximized(normal)) = bounds {
            self.normal.set(Some(normal));
            self.normal_outer_size.set(Some(normal.size));
        }
    }

    pub(super) fn capture(&self, window: &Window) -> WindowBounds {
        let reported = window.window_bounds();
        let outer = window.bounds();
        let outer_size = outer.size;
        if window.is_fullscreen() {
            let normal = match reported {
                WindowBounds::Fullscreen(normal) => {
                    self.fullscreen_size.set(None);
                    normal
                }
                _ => {
                    // On exit, a restore resize can also precede the fullscreen property.
                    if self.fullscreen_target.get() != Some(false)
                        && self
                            .normal_outer_size
                            .get()
                            .is_some_and(|size| size != outer_size)
                    {
                        self.fullscreen_size.set(Some(outer_size));
                    }
                    self.normal.get().unwrap_or_else(|| {
                        self.normal_outer_size.set(Some(outer_size));
                        reported.get_bounds()
                    })
                }
            };
            self.normal.set(Some(normal));
            return WindowBounds::Fullscreen(normal);
        }
        // X11 can resize before confirming entry and clear the flag before
        // restoring the size. The outer size is independent of decoration insets.
        let transitioning = self.fullscreen_target.get() == Some(true)
            || self.fullscreen_size.get() == Some(outer_size);
        if !transitioning {
            self.fullscreen_size.set(None);
        }
        if let WindowBounds::Maximized(normal) = reported {
            // TODO(gpui-x11-restore-bounds): Matching the current frame means GPUI X11
            // supplied no restore rectangle. Remove when it keeps one.
            // https://github.com/Riso-platform-factory/YARD/issues/234
            if normal == outer {
                return self.normal.get().map_or(reported, WindowBounds::Maximized);
            }
            self.seed(Some(reported));
            return reported;
        }
        if transitioning {
            return self.normal.get().map_or(reported, WindowBounds::Windowed);
        }
        if matches!(reported, WindowBounds::Windowed(_)) || self.normal.get().is_none() {
            self.normal.set(Some(reported.get_bounds()));
            self.normal_outer_size.set(Some(outer_size));
        }
        reported
    }
}

#[derive(Serialize, Deserialize)]
struct SavedWindow {
    version: u64,
    display: String,
    bounds: SavedBounds,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub(super) struct SavedBounds {
    state: State,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum State {
    Windowed,
    Maximized,
    Fullscreen,
}

impl State {
    fn name(self) -> &'static str {
        match self {
            State::Windowed => "windowed",
            State::Maximized => "maximized",
            State::Fullscreen => "fullscreen",
        }
    }
}

impl From<WindowBounds> for SavedBounds {
    fn from(bounds: WindowBounds) -> Self {
        let (state, bounds) = match bounds {
            WindowBounds::Windowed(bounds) => (State::Windowed, bounds),
            WindowBounds::Maximized(bounds) => (State::Maximized, bounds),
            WindowBounds::Fullscreen(bounds) => (State::Fullscreen, bounds),
        };
        SavedBounds {
            state,
            x: bounds.origin.x.into(),
            y: bounds.origin.y.into(),
            width: bounds.size.width.into(),
            height: bounds.size.height.into(),
        }
    }
}

impl From<&SavedBounds> for WindowBounds {
    fn from(saved: &SavedBounds) -> Self {
        let bounds = Bounds::new(
            point(px(saved.x), px(saved.y)),
            size(px(saved.width), px(saved.height)),
        );
        match saved.state {
            State::Windowed => WindowBounds::Windowed(bounds),
            State::Maximized => WindowBounds::Maximized(bounds),
            State::Fullscreen => WindowBounds::Fullscreen(bounds),
        }
    }
}

pub(super) fn display_uuid(window: &Window, cx: &App) -> Option<String> {
    // Wayland cannot supply a UUID for an unnamed display.
    window.display(cx)?.uuid().ok().map(|uuid| uuid.to_string())
}

pub(super) fn restore_display(
    displays: &[Rc<dyn PlatformDisplay>],
    saved: Option<&str>,
) -> Option<DisplayId> {
    let saved = saved?;
    let display = displays.iter().find(|display| {
        display
            .uuid()
            .is_ok_and(|uuid| uuid.to_string().eq_ignore_ascii_case(saved))
    });
    if display.is_none() {
        tracing::info!(
            display = saved,
            "no screen has the saved UUID; the window opens on the primary display"
        );
    }
    display.map(|display| display.id())
}

pub(super) fn should_record_bounds(window: &Window, cx: &App, known: bool) -> bool {
    let active = window.is_window_active();
    if active
        || !known
        || window_placement(window, cx).is_some_and(|p| p.fullscreen_confirmed.get())
    {
        return true;
    }
    tracing::trace!(active, "window bounds changed");
    false
}

/// The saved bounds and screen for the next window, or `None` for the default.
pub fn saved_window_bounds(cx: &App, file: &Path) -> Option<(WindowBounds, Option<DisplayId>)> {
    let restored = load_window_bounds(cx, file);
    // A standalone tracker can start before the shell, after the file was checked.
    if let Some(files) = cx.try_global::<SavedFiles>() {
        let mut pending = files.pending_window_bounds.borrow_mut();
        if let Some((bounds @ WindowBounds::Maximized(_), _)) = restored {
            pending.insert(file.to_owned(), bounds);
        } else {
            pending.remove(file);
        }
    }
    restored
}

fn load_window_bounds(cx: &App, file: &Path) -> Option<(WindowBounds, Option<DisplayId>)> {
    let _group = tracing::info_span!("window-bounds-restore", file = %file.display()).entered();
    let loaded = yard_migrate::load(file, &WINDOW_FORMAT, |value| {
        serde_json::from_value::<SavedWindow>(value).map_err(|error| error.to_string())
    });
    record_saved_file(cx, file, &loaded);
    if loaded.status == LoadStatus::Missing {
        tracing::debug!("no saved window bounds");
    }
    let saved = loaded.value?;
    let display = restore_display(&cx.displays(), Some(&saved.display));
    tracing::debug!(
        state = saved.bounds.state.name(),
        display = saved.display.as_str(),
        "restored"
    );
    Some(((&saved.bounds).into(), display))
}

/// Saves `window`'s bounds to `file` when they change, as described above.
pub fn track_window_bounds(window: &mut Window, cx: &mut App, file: PathBuf) {
    cx.default_global::<SavedFiles>();
    // A standalone tracker can start before its parent directory exists.
    // An ancestor that is a file precludes any saved bounds at this path,
    // but the write should still be retried if the obstruction is removed.
    // TODO(foreground-blocking): Tracking window bounds reads file metadata. Moved off the UI thread by #223.
    // https://github.com/Riso-platform-factory/YARD/issues/223
    #[allow(
        clippy::disallowed_methods,
        reason = "TODO(foreground-blocking): window bounds path check"
    )]
    if !saved_file_checked(cx, &file)
        && !file
            .symlink_metadata()
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotADirectory)
    {
        saved_window_bounds(cx, &file);
    }
    let restored = cx
        .global::<SavedFiles>()
        .pending_window_bounds
        .borrow_mut()
        .remove(&file);
    let placement = window_placement(window, cx).unwrap_or_default();
    if placement.normal.get().is_none() {
        placement.seed(restored);
    }
    placement.capture(window);
    // A reopened main window can share the path of a still-running close
    // write. Keep the queue with the file, independent of either window.
    let tracked = cx.default_global::<BoundsFiles>().0.get(&file).cloned();
    let tracked = tracked.unwrap_or_else(|| {
        let path = file.clone();
        let saves = SaveQueue::new(cx, SAVE_DELAY, None, OnQuit::Pending, move |cx, reason| {
            capture_bounds(cx, &path, reason)
        });
        let tracked = Rc::new(BoundsFile {
            latest: RefCell::default(),
            saves,
        });
        cx.global_mut::<BoundsFiles>()
            .0
            .insert(file, tracked.clone());
        tracked
    });
    let tracker = cx.new(|cx| {
        cx.on_release(|tracker: &mut BoundsTracker, cx| {
            tracker.file.saves.flush_waiting(cx);
        })
        .detach();
        BoundsTracker {
            file: tracked,
            placement,
        }
    });
    let keep_alive = tracker.clone();
    tracker.update(cx, |_, cx| {
        cx.observe_window_bounds(window, move |tracker, window, cx| {
            // The observer lives as long as the window, and keeps the
            // tracker, with its pending save, alive as long.
            let _ = &keep_alive;
            tracker.bounds_changed(window, cx);
        })
        .detach();
    });
}

#[derive(Default)]
struct BoundsFiles(BTreeMap<PathBuf, Rc<BoundsFile>>);

impl Global for BoundsFiles {}

struct BoundsFile {
    saves: SaveQueue,
    latest: RefCell<Option<(SavedBounds, Option<String>)>>,
}

struct BoundsTracker {
    file: Rc<BoundsFile>,
    placement: Rc<WindowPlacement>,
}

impl BoundsTracker {
    fn bounds_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let bounds = self.placement.capture(window);
        // Tracking always captures the opening bounds before installing this observer.
        if !should_record_bounds(window, cx, true) {
            return;
        }
        let display = display_uuid(window, cx);
        self.file.latest.replace(Some((bounds.into(), display)));
        let saves = &self.file.saves;
        if saves.waiting() {
            tracing::trace!(active = window.is_window_active(), "window bounds changed");
        }
        saves.changed(cx);
    }
}

fn capture_bounds(cx: &App, file: &Path, reason: SaveReason) -> Option<Write> {
    let (bounds, display) = cx.global::<BoundsFiles>().0[file].latest.borrow().clone()?;
    let save_group = move || tracing::info_span!("window-bounds-save", state = bounds.state.name());
    if skip_saved_file(cx, file, reason, save_group) {
        return None;
    }
    let Some(display) = display else {
        save_group().in_scope(|| tracing::debug!("not saved: the window's screen has no UUID"));
        return None;
    };
    let saved = SavedWindow {
        version: WINDOW_FORMAT.current,
        display,
        bounds,
    };
    let bytes = serde_json::to_vec_pretty(&saved).expect("window bounds encode as JSON");
    let file = file.to_path_buf();
    let group = (reason == SaveReason::Change).then(save_group);
    Some(Box::new(move || {
        let _group = group.unwrap_or_else(save_group).entered();
        if reason.write(&file, &bytes).is_err() {
            return false;
        }
        tracing::debug!("saved");
        true
    }))
}
