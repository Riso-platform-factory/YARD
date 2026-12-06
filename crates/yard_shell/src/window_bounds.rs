//! The main window's place, size, and screen, saved when they change and
//! used at the next start, as Zed's workspace saves its window bounds.

use gpui::{
    App, AppContext as _, Bounds, Context, DisplayId, Task, Window, WindowBounds, point, px, size,
};
use serde::{Deserialize, Serialize};
use std::{
    cell::Cell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};
use tracing::Instrument as _;
use yard_migrate::{Format, LoadStatus};
use yard_paths::write_atomic;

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
const SAVE_DELAY: Duration = Duration::from_millis(100);

/// Tracks the restore rectangle even on X11, where GPUI reports fullscreen
/// geometry as ordinary bounds.
#[derive(Default)]
pub(super) struct WindowPlacement {
    normal: Cell<Option<Bounds<gpui::Pixels>>>,
    normal_outer_size: Cell<Option<gpui::Size<gpui::Pixels>>>,
    fullscreen_size: Cell<Option<gpui::Size<gpui::Pixels>>>,
    pub(super) fullscreen_target: Cell<Option<bool>>,
}

impl WindowPlacement {
    pub(super) fn capture(&self, window: &Window) -> WindowBounds {
        let reported = window.inner_window_bounds();
        let outer_size = window.bounds().size;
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
        let still_fullscreen_size = self.fullscreen_size.get() == Some(outer_size);
        if self.fullscreen_target.get() == Some(true) || still_fullscreen_size {
            return self.normal.get().map_or(reported, |normal| match reported {
                WindowBounds::Maximized(_) => WindowBounds::Maximized(normal),
                _ => WindowBounds::Windowed(normal),
            });
        }
        self.fullscreen_size.set(None);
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

#[derive(Serialize, Deserialize)]
struct SavedBounds {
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

/// The saved bounds and screen for the next window, or `None` for the default.
pub fn saved_window_bounds(cx: &App, file: &Path) -> Option<(WindowBounds, DisplayId)> {
    let _group = tracing::info_span!("window-bounds-restore", file = %file.display()).entered();
    let loaded = yard_migrate::load(file, &WINDOW_FORMAT, |value| {
        serde_json::from_value::<SavedWindow>(value).map_err(|error| error.to_string())
    });
    record_saved_file(cx, file, &loaded);
    if loaded.status == LoadStatus::Missing {
        tracing::debug!("no saved window bounds");
    }
    let saved = loaded.value?;
    let display = cx.displays().into_iter().find(|display| {
        display
            .uuid()
            .is_ok_and(|uuid| uuid.to_string().eq_ignore_ascii_case(&saved.display))
    });
    let Some(display) = display else {
        tracing::info!(
            display = saved.display.as_str(),
            "no screen has the saved UUID; the window opens at the default place"
        );
        return None;
    };
    tracing::debug!(
        state = saved.bounds.state.name(),
        display = saved.display.as_str(),
        "restored"
    );
    Some(((&saved.bounds).into(), display.id()))
}

/// Saves `window`'s bounds to `file` when they change, as described above.
pub fn track_window_bounds(window: &mut Window, cx: &mut App, file: PathBuf) {
    cx.default_global::<SavedFiles>();
    // A standalone tracker can start before its parent directory exists.
    // An ancestor that is a file precludes any saved bounds at this path,
    // but the write should still be retried if the obstruction is removed.
    if !saved_file_checked(cx, &file)
        && !file
            .symlink_metadata()
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotADirectory)
    {
        saved_window_bounds(cx, &file);
    }
    let placement = window_placement(window, cx).unwrap_or_default();
    placement.capture(window);
    let tracker = cx.new(|cx| {
        // The window is gone: write the save that waits, with the last
        // bounds it saw.
        cx.on_release(|tracker: &mut BoundsTracker, cx| {
            if let Some(write) = tracker.write_pending(cx) {
                write.detach();
            }
        })
        .detach();
        // The application quits: write the save that waits, and keep the
        // process until it is written. The window's release then finds no
        // save waiting, so the file is not written twice.
        cx.on_app_quit(|tracker: &mut BoundsTracker, cx| {
            let write = tracker.write_pending(cx);
            async move {
                if let Some(write) = write {
                    write.await;
                }
            }
        })
        .detach();
        BoundsTracker {
            file,
            placement,
            pending: None,
            latest: None,
            sequence: 0,
            written: Arc::default(),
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

struct BoundsTracker {
    file: PathBuf,
    placement: Rc<WindowPlacement>,
    /// The save that waits, as Zed's `bounds_save_task_queued`.
    pending: Option<Task<()>>,
    /// The window's bounds and screen UUID at its last change while active.
    latest: Option<(SavedBounds, Option<String>)>,
    /// The number of the last write started.
    sequence: u64,
    /// The number of the last write done, so that an older write never
    /// replaces a newer one.
    written: Arc<Mutex<u64>>,
}

impl BoundsTracker {
    fn bounds_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let bounds = self.placement.capture(window);
        let active = window.is_window_active();
        if !active {
            tracing::trace!(active, "window bounds changed");
            return;
        }
        let display = window
            .display(cx)
            .and_then(|display| display.uuid().ok())
            .map(|uuid| uuid.to_string());
        self.latest = Some((bounds.into(), display));
        if self.pending.is_some() {
            tracing::trace!(active, "window bounds changed");
            return;
        }
        self.pending = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            this.update(cx, |this, cx| {
                this.pending.take();
                if let Some(write) = this.write(cx) {
                    write.detach();
                }
            })
            .ok();
        }));
    }

    /// Writes the save that waits now, if one waits.
    fn write_pending(&mut self, cx: &App) -> Option<Task<()>> {
        // Dropping the waiting task cancels its timer.
        drop(self.pending.take()?);
        self.write(cx)
    }

    /// Writes the last bounds on the background executor, inside the save's
    /// group.
    fn write(&mut self, cx: &App) -> Option<Task<()>> {
        let (bounds, display) = self.latest.take()?;
        let save_group = || tracing::info_span!("window-bounds-save", state = bounds.state.name());
        if skip_saved_file(cx, &self.file, save_group) {
            return None;
        }
        let group = save_group();
        let Some(display) = display else {
            group.in_scope(|| tracing::debug!("not saved: the window's screen has no UUID"));
            return None;
        };
        let saved = SavedWindow {
            version: WINDOW_FORMAT.current,
            display,
            bounds,
        };
        let bytes = serde_json::to_vec_pretty(&saved).expect("window bounds encode as JSON");
        self.sequence += 1;
        let sequence = self.sequence;
        let written = self.written.clone();
        let file = self.file.clone();
        Some(
            cx.background_executor().spawn(
                async move {
                    let mut written = written.lock().unwrap_or_else(PoisonError::into_inner);
                    if *written > sequence {
                        tracing::debug!("skipped: a newer save is written");
                        return;
                    }
                    if write_atomic(&file, &bytes).is_ok() {
                        tracing::debug!("saved");
                    }
                    *written = sequence;
                }
                .instrument(group),
            ),
        )
    }
}
