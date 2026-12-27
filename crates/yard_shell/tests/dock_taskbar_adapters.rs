//! Cross-platform adapter tests for `yard_shell/dock_taskbar` (#72 part A) with
//! injected fakes below each native adapter (macOS, Windows, and Linux).
//!
//! All three adapters are exercised on every host OS through pure functions
//! and trait seams exposed under `yard_shell::dock_taskbar_adapters`:
//!
//! - `macos`:
//!   - `format_badge_label(count: u32) -> Option<String>`
//!   - `MacTileColors`, `resolve_tile_colors(cx, system_high_contrast, system_contrast)`
//!   - `trait MacDockTileApi` (`has_dock_tile`, `set_badge_label`,
//!     `install_progress_view`, `restore_default_view`, `draw_progress`)
//!   - `MacDockAdapter<T>` (`new`, `set_badge`, `set_progress`,
//!     `tick_animation`, `set_reduced_motion`, `is_animating`, `clear`, `tile`,
//!     `tile_mut`)
//! - `windows`:
//!   - `WinEarlyMessageDelivery::{Sent, Posted { removed }}`
//!   - `probe_early_taskbar_button_message(delivery)` (`#[cfg(windows)]`)
//!   - `resolve_overlay_colors(cx, high_contrast, system_contrast)`
//!   - `WinTaskbarProgressState::{NoProgress, Indeterminate, Normal, Error, Paused}`
//!   - `map_progress(TaskbarProgress) -> Option<(WinTaskbarProgressState, Option<(u64, u64)>)>`
//!   - `OverlayBitmap { width, height, pixels, label }`
//!   - `format_overlay_label(count: u32) -> Option<String>`
//!   - `rasterize_overlay_badge(count: u32, dpi: u32, high_contrast: bool) -> Option<OverlayBitmap>`
//!   - `rasterize_overlay_badge_with_colors(count, dpi, foreground, background)`
//!   - `trait WinTaskbarApi` (`set_progress_state`, `set_progress_value`,
//!     `create_overlay_icon`, `set_overlay_icon`, `destroy_icon`,
//!     `is_window_alive`, `is_window_eligible`, `overlay_colors`, `repair_failed`)
//!   - `WinTaskbarAdapter<T>` (`new`, `register_window`,
//!     `on_taskbar_button_created`, `on_early_taskbar_button_message`,
//!     `on_taskbar_button_lost`, `on_taskbar_disappeared`, `on_window_destroyed`,
//!     `set_badge`, `set_progress`, `clear`, `active_window`, `api`, `api_mut`)
//! - `linux`:
//!   - `LAUNCHER_ENTRY_BUS_NAME`, `LAUNCHER_ENTRY_INTERFACE`,
//!     `LAUNCHER_ENTRY_SIGNAL`
//!   - `LauncherEntryValue::{Int64(i64), Bool(bool), Float64(f64)}`
//!   - `LauncherEntryProperties { count, count_visible, progress, progress_visible }`
//!     with `to_dbus_fields(&self) -> [(&'static str, LauncherEntryValue); 4]`
//!   - `LauncherEntryMessage { app_uri, properties }`
//!   - `build_launcher_entry_message(desktop_id: &str, count: u32, progress: TaskbarProgress)
//!      -> Result<LauncherEntryMessage, DockTaskbarUnavailable>`
//!   - `trait LinuxLauncherBus` and `LinuxDockAdapter<B>`
//!   - `trait LinuxLauncherTransport` and `AsyncLinuxDockAdapter<B>` (the
//!     production async Linux state machine)

use futures::{FutureExt as _, channel::oneshot};
use gpui::{TestAppContext, rgb};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, VecDeque},
    rc::Rc,
    time::Duration,
};
use yard_shell::{
    DockTaskbarFailure, DockTaskbarResult, DockTaskbarUnavailable, TaskbarProgress,
    dock_taskbar_adapters::{
        linux::{
            AsyncLinuxDockAdapter, LAUNCHER_ENTRY_BUS_NAME, LAUNCHER_ENTRY_INTERFACE,
            LAUNCHER_ENTRY_SIGNAL, LauncherEntryMessage, LauncherEntryProperties,
            LauncherEntryValue, LinuxDockAdapter, LinuxLauncherBus, LinuxLauncherTransport,
            build_launcher_entry_message,
        },
        macos::{
            MacDockAdapter, MacDockTileApi, MacTileColors, format_badge_label, resolve_tile_colors,
        },
        windows::{
            OverlayBitmap, WinEarlyMessageDelivery, WinHwnd, WinIconHandle, WinTaskbarAdapter,
            WinTaskbarApi, WinTaskbarProgressState, format_overlay_label, map_progress,
            rasterize_overlay_badge, rasterize_overlay_badge_with_colors, resolve_overlay_colors,
        },
    },
};

// ---------------------------------------------------------------------------
// macOS adapter tests
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
struct MacDrawCall {
    progress: TaskbarProgress,
    phase: f32,
    reduced_motion: bool,
}

struct FakeMacDockTile {
    has_dock_tile: bool,
    badge_label: Option<String>,
    badge_calls: Vec<Option<String>>,
    view_installed: bool,
    install_count: usize,
    restore_count: usize,
    draws: Vec<MacDrawCall>,
    fail_next_badge: Option<DockTaskbarFailure>,
    fail_next_draw: Option<DockTaskbarFailure>,
}

impl Default for FakeMacDockTile {
    fn default() -> Self {
        Self {
            has_dock_tile: true,
            badge_label: None,
            badge_calls: Vec::new(),
            view_installed: false,
            install_count: 0,
            restore_count: 0,
            draws: Vec::new(),
            fail_next_badge: None,
            fail_next_draw: None,
        }
    }
}

impl MacDockTileApi for FakeMacDockTile {
    fn has_dock_tile(&self) -> bool {
        self.has_dock_tile
    }

    fn set_badge_label(&mut self, label: Option<&str>) -> Result<(), DockTaskbarFailure> {
        if let Some(err) = self.fail_next_badge.take() {
            return Err(err);
        }
        let owned = label.map(str::to_owned);
        self.badge_label = owned.clone();
        self.badge_calls.push(owned);
        Ok(())
    }

    fn install_progress_view(&mut self) -> Result<(), DockTaskbarFailure> {
        self.view_installed = true;
        self.install_count += 1;
        Ok(())
    }

    fn restore_default_view(&mut self) -> Result<(), DockTaskbarFailure> {
        self.view_installed = false;
        self.restore_count += 1;
        Ok(())
    }

    fn draw_progress(
        &mut self,
        progress: TaskbarProgress,
        phase: f32,
        reduced_motion: bool,
    ) -> Result<(), DockTaskbarFailure> {
        if let Some(err) = self.fail_next_draw.take() {
            return Err(err);
        }
        self.draws.push(MacDrawCall {
            progress,
            phase,
            reduced_motion,
        });
        Ok(())
    }
}

#[test]
fn macos_badge_label_formats_counts_and_caps_at_99_plus() {
    assert_eq!(format_badge_label(0), None);
    assert_eq!(format_badge_label(1).as_deref(), Some("1"));
    assert_eq!(format_badge_label(9).as_deref(), Some("9"));
    assert_eq!(format_badge_label(99).as_deref(), Some("99"));
    assert_eq!(format_badge_label(100).as_deref(), Some("99+"));
    assert_eq!(format_badge_label(120).as_deref(), Some("99+"));
    assert_eq!(format_badge_label(u32::MAX).as_deref(), Some("99+"));
}

#[test]
fn macos_adapter_unavailable_without_dock_tile() {
    let tile = FakeMacDockTile {
        has_dock_tile: false,
        ..Default::default()
    };
    let mut adapter = MacDockAdapter::new(tile);

    assert_eq!(
        adapter.set_badge(5),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::NoSurface)
    );
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Normal(40), false),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::NoSurface)
    );
    assert!(!adapter.is_animating());
    assert_eq!(adapter.tile().install_count, 0);
    assert!(adapter.tile().draws.is_empty());
    assert!(adapter.tile().badge_calls.is_empty());
}

#[test]
fn macos_adapter_badge_and_progress_view_are_independent_and_restore_on_none() {
    let mut adapter = MacDockAdapter::new(FakeMacDockTile::default());

    assert_eq!(adapter.set_badge(120), DockTaskbarResult::Submitted);
    assert_eq!(adapter.tile().badge_label.as_deref(), Some("99+"));
    assert!(!adapter.tile().view_installed);

    // Setting progress installs the custom view once and keeps the badge label intact.
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Normal(40), false),
        DockTaskbarResult::Submitted
    );
    assert_eq!(adapter.tile().install_count, 1);
    assert!(adapter.tile().view_installed);
    assert_eq!(adapter.tile().badge_label.as_deref(), Some("99+"));

    // Updating progress across Error and Paused reuses the installed view.
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Error(40), false),
        DockTaskbarResult::Submitted
    );
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Paused(40), false),
        DockTaskbarResult::Submitted
    );
    assert_eq!(adapter.tile().install_count, 1);
    assert_eq!(adapter.tile().draws.len(), 3);
    assert_eq!(
        adapter.tile().draws[0].progress,
        TaskbarProgress::Normal(40)
    );
    assert_eq!(adapter.tile().draws[1].progress, TaskbarProgress::Error(40));
    assert_eq!(
        adapter.tile().draws[2].progress,
        TaskbarProgress::Paused(40)
    );

    // Clearing progress restores the default Dock view without clearing the badge.
    assert_eq!(
        adapter.set_progress(TaskbarProgress::None, false),
        DockTaskbarResult::Submitted
    );
    assert!(!adapter.tile().view_installed);
    assert_eq!(adapter.tile().restore_count, 1);
    assert_eq!(adapter.tile().badge_label.as_deref(), Some("99+"));

    // Clearing the badge passes None.
    assert_eq!(adapter.set_badge(0), DockTaskbarResult::Submitted);
    assert_eq!(adapter.tile().badge_label, None);
}

#[test]
fn macos_tile_view_redraw_stops_when_progress_ends_and_on_clear() {
    let mut adapter = MacDockAdapter::new(FakeMacDockTile::default());

    assert_eq!(
        adapter.set_progress(TaskbarProgress::Indeterminate, false),
        DockTaskbarResult::Submitted
    );
    assert!(
        adapter.is_animating(),
        "indeterminate progress without reduced motion must animate"
    );
    let initial_draws = adapter.tile().draws.len();
    assert_eq!(initial_draws, 1);

    // Advancing the clock redraws with a moving phase.
    assert!(adapter.tick_animation(Duration::from_millis(250), false));
    assert!(adapter.tick_animation(Duration::from_millis(250), false));
    assert_eq!(adapter.tile().draws.len(), 3);
    assert_ne!(
        adapter.tile().draws[1].phase,
        adapter.tile().draws[2].phase,
        "indeterminate redraw must advance the segment phase"
    );

    // Transitioning to determinate progress stops animation immediately.
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Normal(55), false),
        DockTaskbarResult::Submitted
    );
    assert!(!adapter.is_animating());
    let draws_after_normal = adapter.tile().draws.len();
    assert!(
        !adapter.tick_animation(Duration::from_millis(250), false),
        "tick after leaving indeterminate must report stopped"
    );
    assert_eq!(
        adapter.tile().draws.len(),
        draws_after_normal,
        "no redraw may happen after determinate transition"
    );

    // Restart indeterminate, then end with None -> redraw stops and view restores.
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Indeterminate, false),
        DockTaskbarResult::Submitted
    );
    assert!(adapter.is_animating());
    assert_eq!(
        adapter.set_progress(TaskbarProgress::None, false),
        DockTaskbarResult::Submitted
    );
    assert!(!adapter.is_animating());
    assert!(!adapter.tile().view_installed);
    let draws_after_none = adapter.tile().draws.len();
    assert!(!adapter.tick_animation(Duration::from_millis(250), false));
    assert_eq!(adapter.tile().draws.len(), draws_after_none);

    // Clear during indeterminate stops animation, restores view, and clears badge.
    assert_eq!(adapter.set_badge(4), DockTaskbarResult::Submitted);
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Indeterminate, false),
        DockTaskbarResult::Submitted
    );
    assert!(adapter.is_animating());
    assert_eq!(adapter.clear(), DockTaskbarResult::Submitted);
    assert!(!adapter.is_animating());
    assert!(!adapter.tile().view_installed);
    assert_eq!(adapter.tile().badge_label, None);
    let draws_after_clear = adapter.tile().draws.len();
    assert!(!adapter.tick_animation(Duration::from_millis(250), false));
    assert_eq!(adapter.tile().draws.len(), draws_after_clear);
}

#[test]
fn macos_tile_view_stands_still_under_reduced_motion() {
    let mut adapter = MacDockAdapter::new(FakeMacDockTile::default());

    // Starting indeterminate with reduced motion on draws once stationary and never schedules ticks.
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Indeterminate, true),
        DockTaskbarResult::Submitted
    );
    assert!(
        !adapter.is_animating(),
        "indeterminate progress must stand still under reduced motion"
    );
    assert_eq!(adapter.tile().draws.len(), 1);
    assert!(adapter.tile().draws[0].reduced_motion);

    for _ in 0..5 {
        assert!(!adapter.tick_animation(Duration::from_millis(200), true));
    }
    assert_eq!(
        adapter.tile().draws.len(),
        1,
        "ticks under reduced motion must not redraw"
    );

    // Turning reduced motion off while indeterminate is active starts animating.
    adapter.set_reduced_motion(false);
    assert!(adapter.is_animating());
    assert!(adapter.tick_animation(Duration::from_millis(200), false));
    let draws_before_pause = adapter.tile().draws.len();
    assert!(draws_before_pause >= 2);

    // Turning reduced motion back on mid-animation immediately halts redraws.
    adapter.set_reduced_motion(true);
    assert!(!adapter.is_animating());
    let draws_at_reduced = adapter.tile().draws.len();
    assert!(
        adapter.tile().draws.last().unwrap().reduced_motion,
        "switching reduced motion on must redraw once in stationary mode"
    );
    for _ in 0..5 {
        assert!(!adapter.tick_animation(Duration::from_millis(200), true));
    }
    assert_eq!(
        adapter.tile().draws.len(),
        draws_at_reduced,
        "no further redraws may run once reduced motion is enabled"
    );
}

#[test]
fn macos_adapter_failure_keeps_last_working_state() {
    let mut adapter = MacDockAdapter::new(FakeMacDockTile::default());
    assert_eq!(adapter.set_badge(7), DockTaskbarResult::Submitted);
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Normal(30), false),
        DockTaskbarResult::Submitted
    );

    adapter.tile_mut().fail_next_badge = Some(DockTaskbarFailure::Badge);
    assert_eq!(
        adapter.set_badge(15),
        DockTaskbarResult::Failed(DockTaskbarFailure::Badge)
    );
    assert_eq!(adapter.tile().badge_label.as_deref(), Some("7"));

    adapter.tile_mut().fail_next_draw = Some(DockTaskbarFailure::Progress);
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Error(90), false),
        DockTaskbarResult::Failed(DockTaskbarFailure::Progress)
    );
    assert_eq!(
        adapter.tile().draws.last().unwrap().progress,
        TaskbarProgress::Normal(30)
    );
}

// ---------------------------------------------------------------------------
// Windows adapter tests
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
enum WinCall {
    ProgressState(WinHwnd, WinTaskbarProgressState),
    ProgressValue(WinHwnd, u64, u64),
    OverlayIcon(WinHwnd, Option<String>, String),
}

struct FakeWinTaskbar {
    alive_windows: BTreeSet<WinHwnd>,
    ineligible_windows: BTreeSet<WinHwnd>,
    next_icon_id: WinIconHandle,
    live_icons: BTreeMap<WinIconHandle, String>,
    created_icons: usize,
    destroyed_icons: usize,
    calls: Vec<WinCall>,
    window_progress_state: BTreeMap<WinHwnd, WinTaskbarProgressState>,
    window_progress_value: BTreeMap<WinHwnd, (u64, u64)>,
    window_overlay: BTreeMap<WinHwnd, Option<String>>,
    fail_next_overlay: Option<DockTaskbarFailure>,
    fail_next_progress: Option<DockTaskbarFailure>,
    fail_progress_state_queue: VecDeque<DockTaskbarFailure>,
    repair_failures: RefCell<Vec<DockTaskbarFailure>>,
    theme_overlay_colors: Option<([u8; 4], [u8; 4])>,
    system_contrast_colors: Option<([u8; 4], [u8; 4])>,
    last_overlay_bitmap: Option<OverlayBitmap>,
}

impl Default for FakeWinTaskbar {
    fn default() -> Self {
        Self {
            alive_windows: BTreeSet::new(),
            ineligible_windows: BTreeSet::new(),
            next_icon_id: 1,
            live_icons: BTreeMap::new(),
            created_icons: 0,
            destroyed_icons: 0,
            calls: Vec::new(),
            window_progress_state: BTreeMap::new(),
            window_progress_value: BTreeMap::new(),
            window_overlay: BTreeMap::new(),
            fail_next_overlay: None,
            fail_next_progress: None,
            fail_progress_state_queue: VecDeque::new(),
            repair_failures: RefCell::new(Vec::new()),
            theme_overlay_colors: None,
            system_contrast_colors: None,
            last_overlay_bitmap: None,
        }
    }
}

impl FakeWinTaskbar {
    fn add_alive(&mut self, hwnd: WinHwnd) {
        self.alive_windows.insert(hwnd);
    }

    fn kill_window(&mut self, hwnd: WinHwnd) {
        self.alive_windows.remove(&hwnd);
    }

    fn set_eligible(&mut self, hwnd: WinHwnd, eligible: bool) {
        if eligible {
            self.ineligible_windows.remove(&hwnd);
        } else {
            self.ineligible_windows.insert(hwnd);
        }
    }

    /// Simulates Explorer restarting: the shell loses all active taskbar progress & overlays.
    fn simulate_explorer_restart(&mut self) {
        self.window_progress_state.clear();
        self.window_progress_value.clear();
        self.window_overlay.clear();
    }

    fn assert_no_leaked_icons(&self) {
        assert!(
            self.live_icons.is_empty(),
            "leaked HICON handles: {:?} (created={}, destroyed={})",
            self.live_icons,
            self.created_icons,
            self.destroyed_icons
        );
    }
}

impl WinTaskbarApi for FakeWinTaskbar {
    fn set_progress_state(
        &mut self,
        hwnd: WinHwnd,
        state: WinTaskbarProgressState,
    ) -> Result<(), DockTaskbarFailure> {
        assert!(
            self.alive_windows.contains(&hwnd),
            "must never call SetProgressState on destroyed HWND {hwnd:#x}"
        );
        if let Some(err) = self
            .fail_progress_state_queue
            .pop_front()
            .or_else(|| self.fail_next_progress.take())
        {
            return Err(err);
        }
        self.window_progress_state.insert(hwnd, state);
        self.calls.push(WinCall::ProgressState(hwnd, state));
        Ok(())
    }

    fn set_progress_value(
        &mut self,
        hwnd: WinHwnd,
        completed: u64,
        total: u64,
    ) -> Result<(), DockTaskbarFailure> {
        assert!(
            self.alive_windows.contains(&hwnd),
            "must never call SetProgressValue on destroyed HWND {hwnd:#x}"
        );
        if let Some(err) = self.fail_next_progress.take() {
            return Err(err);
        }
        // Mirrors Win32 ITaskbarList3::SetProgressValue: when current state is
        // NoProgress or Indeterminate, SetProgressValue transitions it to Normal.
        if matches!(
            self.window_progress_state.get(&hwnd),
            None | Some(
                WinTaskbarProgressState::NoProgress | WinTaskbarProgressState::Indeterminate
            )
        ) {
            self.window_progress_state
                .insert(hwnd, WinTaskbarProgressState::Normal);
        }
        self.window_progress_value.insert(hwnd, (completed, total));
        self.calls
            .push(WinCall::ProgressValue(hwnd, completed, total));
        Ok(())
    }

    fn create_overlay_icon(
        &mut self,
        bitmap: &OverlayBitmap,
    ) -> Result<WinIconHandle, DockTaskbarFailure> {
        let id = self.next_icon_id;
        self.next_icon_id += 1;
        self.created_icons += 1;
        self.live_icons.insert(id, bitmap.label.clone());
        self.last_overlay_bitmap = Some(OverlayBitmap {
            width: bitmap.width,
            height: bitmap.height,
            pixels: bitmap.pixels.clone(),
            label: bitmap.label.clone(),
        });
        Ok(id)
    }

    fn set_overlay_icon(
        &mut self,
        hwnd: WinHwnd,
        icon: Option<WinIconHandle>,
        description: &str,
    ) -> Result<(), DockTaskbarFailure> {
        assert!(
            self.alive_windows.contains(&hwnd),
            "must never call SetOverlayIcon on destroyed HWND {hwnd:#x}"
        );
        if let Some(err) = self.fail_next_overlay.take() {
            return Err(err);
        }
        let label = icon.map(|id| {
            self.live_icons
                .get(&id)
                .cloned()
                .expect("overlay HICON must be live when passed to SetOverlayIcon")
        });
        self.window_overlay.insert(hwnd, label.clone());
        self.calls
            .push(WinCall::OverlayIcon(hwnd, label, description.to_owned()));
        Ok(())
    }

    fn destroy_icon(&mut self, icon: WinIconHandle) {
        assert!(
            self.live_icons.remove(&icon).is_some(),
            "double-destroy or unknown HICON {icon}"
        );
        self.destroyed_icons += 1;
    }

    fn is_window_alive(&self, hwnd: WinHwnd) -> bool {
        self.alive_windows.contains(&hwnd)
    }

    fn is_window_eligible(&self, hwnd: WinHwnd) -> bool {
        !self.ineligible_windows.contains(&hwnd)
    }

    fn overlay_colors(&self, high_contrast: bool) -> ([u8; 4], [u8; 4]) {
        if high_contrast {
            if let Some(colors) = self.system_contrast_colors {
                return colors;
            }
            return ([255, 255, 255, 255], [0, 0, 0, 255]);
        }
        self.theme_overlay_colors
            .unwrap_or(([255, 255, 255, 255], [166, 29, 57, 255]))
    }

    fn repair_failed(&self, failure: DockTaskbarFailure) {
        self.repair_failures.borrow_mut().push(failure);
    }
}

#[test]
fn windows_progress_mapping_covers_all_states_and_rejects_over_100() {
    assert_eq!(
        map_progress(TaskbarProgress::None),
        Some((WinTaskbarProgressState::NoProgress, None))
    );
    assert_eq!(
        map_progress(TaskbarProgress::Indeterminate),
        Some((WinTaskbarProgressState::Indeterminate, None))
    );
    assert_eq!(
        map_progress(TaskbarProgress::Normal(0)),
        Some((WinTaskbarProgressState::Normal, Some((0, 100))))
    );
    assert_eq!(
        map_progress(TaskbarProgress::Normal(40)),
        Some((WinTaskbarProgressState::Normal, Some((40, 100))))
    );
    assert_eq!(
        map_progress(TaskbarProgress::Normal(100)),
        Some((WinTaskbarProgressState::Normal, Some((100, 100))))
    );
    assert_eq!(
        map_progress(TaskbarProgress::Error(40)),
        Some((WinTaskbarProgressState::Error, Some((40, 100))))
    );
    assert_eq!(
        map_progress(TaskbarProgress::Paused(40)),
        Some((WinTaskbarProgressState::Paused, Some((40, 100))))
    );
    assert_eq!(map_progress(TaskbarProgress::Normal(101)), None);
    assert_eq!(map_progress(TaskbarProgress::Error(101)), None);
    assert_eq!(map_progress(TaskbarProgress::Paused(u8::MAX)), None);
}

#[test]
fn windows_overlay_icon_rasterizes_digits_plus_99_plus_dpi_and_high_contrast() {
    assert_eq!(format_overlay_label(0), None);
    assert_eq!(format_overlay_label(1).as_deref(), Some("1"));
    assert_eq!(format_overlay_label(99).as_deref(), Some("99"));
    assert_eq!(format_overlay_label(100).as_deref(), Some("99+"));
    assert_eq!(format_overlay_label(120).as_deref(), Some("99+"));
    assert_eq!(format_overlay_label(u32::MAX).as_deref(), Some("99+"));

    assert_eq!(rasterize_overlay_badge(0, 96, false), None);

    // Every digit 0..=9 and '+' must produce a valid non-empty raster at 96 DPI.
    let mut rendered = Vec::new();
    for count in [1u32, 10, 23, 45, 67, 89, 99, 100] {
        let bmp = rasterize_overlay_badge(count, 96, false)
            .unwrap_or_else(|| panic!("expected bitmap for count {count}"));
        assert_eq!(bmp.width, 16);
        assert_eq!(bmp.height, 16);
        assert_eq!(bmp.pixels.len(), (bmp.width * bmp.height * 4) as usize);
        let opaque_pixels = bmp
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] > 0)
            .count();
        assert!(
            opaque_pixels > 0,
            "overlay bitmap for {count} must draw visible pixels"
        );
        // Must contain at least two distinct visible colors (background badge + glyph foreground).
        let unique_colors: BTreeSet<[u8; 4]> = bmp
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] > 0)
            .map(|px| [px[0], px[1], px[2], px[3]])
            .collect();
        assert!(
            unique_colors.len() >= 2,
            "overlay bitmap for {count} must have distinct badge and digit/plus colors"
        );
        rendered.push((count, bmp));
    }

    // Distinct labels produce distinct rasters; 100 and 120 both render "99+".
    let bmp_1 = &rendered[0].1;
    let bmp_99 = &rendered[6].1;
    let bmp_100 = &rendered[7].1;
    let bmp_120 = rasterize_overlay_badge(120, 96, false).unwrap();
    assert_ne!(bmp_1.pixels, bmp_99.pixels);
    assert_ne!(bmp_99.pixels, bmp_100.pixels);
    assert_eq!(bmp_100.label, "99+");
    assert_eq!(bmp_120.label, "99+");
    assert_eq!(bmp_100.pixels, bmp_120.pixels);

    // Scales cleanly at high DPI (150% = 144 DPI, 200% = 192 DPI).
    let bmp_150 = rasterize_overlay_badge(120, 144, false).unwrap();
    let bmp_200 = rasterize_overlay_badge(120, 192, false).unwrap();
    assert!(bmp_150.width > bmp_100.width && bmp_150.height > bmp_100.height);
    assert!(bmp_200.width > bmp_150.width && bmp_200.height > bmp_150.height);

    // High-contrast mode renders a distinct high-contrast palette.
    let bmp_hc = rasterize_overlay_badge(120, 96, true).unwrap();
    assert_eq!(bmp_hc.width, 16);
    assert_eq!(bmp_hc.label, "99+");
    assert_ne!(
        bmp_hc.pixels, bmp_100.pixels,
        "high-contrast overlay should use a high-contrast palette"
    );
}

#[test]
fn windows_adapter_progress_calls_and_overlay_icon_cleanup() {
    let hwnd: WinHwnd = 0x1001;
    let mut api = FakeWinTaskbar::default();
    api.add_alive(hwnd);
    let mut adapter = WinTaskbarAdapter::new(api);
    adapter.register_window(hwnd, 96, false);
    adapter.on_taskbar_button_created(hwnd);

    // All five ITaskbarList3 progress states.
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Indeterminate),
        DockTaskbarResult::Submitted
    );
    assert_eq!(
        adapter.api().window_progress_state.get(&hwnd),
        Some(&WinTaskbarProgressState::Indeterminate)
    );

    assert_eq!(
        adapter.set_progress(TaskbarProgress::Normal(40)),
        DockTaskbarResult::Submitted
    );
    assert_eq!(
        adapter.api().window_progress_state.get(&hwnd),
        Some(&WinTaskbarProgressState::Normal)
    );
    assert_eq!(
        adapter.api().window_progress_value.get(&hwnd),
        Some(&(40, 100))
    );

    // Error and Paused must end in Error/Paused state with the value set (not overwritten by Normal).
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Error(40)),
        DockTaskbarResult::Submitted
    );
    assert_eq!(
        adapter.api().window_progress_state.get(&hwnd),
        Some(&WinTaskbarProgressState::Error)
    );
    assert_eq!(
        adapter.api().window_progress_value.get(&hwnd),
        Some(&(40, 100))
    );

    assert_eq!(
        adapter.set_progress(TaskbarProgress::Paused(65)),
        DockTaskbarResult::Submitted
    );
    assert_eq!(
        adapter.api().window_progress_state.get(&hwnd),
        Some(&WinTaskbarProgressState::Paused)
    );
    assert_eq!(
        adapter.api().window_progress_value.get(&hwnd),
        Some(&(65, 100))
    );

    assert_eq!(
        adapter.set_progress(TaskbarProgress::None),
        DockTaskbarResult::Submitted
    );
    assert_eq!(
        adapter.api().window_progress_state.get(&hwnd),
        Some(&WinTaskbarProgressState::NoProgress)
    );

    // Overlay icon creation, 99+ cap, and immediate HICON destruction on success AND failure.
    assert_eq!(adapter.set_badge(120), DockTaskbarResult::Submitted);
    assert_eq!(
        adapter
            .api()
            .window_overlay
            .get(&hwnd)
            .and_then(Option::as_deref),
        Some("99+")
    );
    adapter.api().assert_no_leaked_icons();
    assert_eq!(adapter.api().created_icons, 1);
    assert_eq!(adapter.api().destroyed_icons, 1);

    // Failed SetOverlayIcon must destroy the temporary HICON and preserve "99+".
    adapter.api_mut().fail_next_overlay = Some(DockTaskbarFailure::Badge);
    assert_eq!(
        adapter.set_badge(5),
        DockTaskbarResult::Failed(DockTaskbarFailure::Badge)
    );
    adapter.api().assert_no_leaked_icons();
    assert_eq!(
        adapter
            .api()
            .window_overlay
            .get(&hwnd)
            .and_then(Option::as_deref),
        Some("99+"),
        "failed overlay write must keep the last working overlay"
    );
    assert_eq!(adapter.api().created_icons, 2);
    assert_eq!(adapter.api().destroyed_icons, 2);

    // Clearing the badge passes None without creating a new HICON.
    assert_eq!(adapter.set_badge(0), DockTaskbarResult::Submitted);
    assert_eq!(adapter.api().window_overlay.get(&hwnd), Some(&None));
    assert_eq!(adapter.api().created_icons, 2);
    adapter.api().assert_no_leaked_icons();
}

#[test]
fn windows_taskbar_button_created_late_and_twice() {
    let hwnd: WinHwnd = 0x2002;
    let mut api = FakeWinTaskbar::default();
    api.add_alive(hwnd);
    let mut adapter = WinTaskbarAdapter::new(api);
    adapter.register_window(hwnd, 96, false);

    // Production readiness rule: before TaskbarButtonCreated, writes must never
    // report Submitted and must not touch ITaskbarList3.
    assert_eq!(adapter.active_window(), None);
    assert_eq!(
        adapter.set_badge(7),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::NoSurface),
        "must not return Submitted before the taskbar button is ready"
    );
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Normal(55)),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::NoSurface),
        "must not return Submitted before the taskbar button is ready"
    );
    assert!(
        adapter.api().calls.is_empty(),
        "ITaskbarList3 must not be called before TaskbarButtonCreated"
    );

    // Once TaskbarButtonCreated arrives late, the window becomes active and writes succeed.
    adapter.on_taskbar_button_created(hwnd);
    assert_eq!(adapter.active_window(), Some(hwnd));
    assert!(
        adapter.api().calls.is_empty(),
        "refused writes before readiness must not be replayed as committed state"
    );
    assert_eq!(adapter.set_badge(7), DockTaskbarResult::Submitted);
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Normal(55)),
        DockTaskbarResult::Submitted
    );
    assert_eq!(
        adapter
            .api()
            .window_overlay
            .get(&hwnd)
            .and_then(Option::as_deref),
        Some("7")
    );
    assert_eq!(
        adapter.api().window_progress_state.get(&hwnd),
        Some(&WinTaskbarProgressState::Normal)
    );
    assert_eq!(
        adapter.api().window_progress_value.get(&hwnd),
        Some(&(55, 100))
    );
    adapter.api().assert_no_leaked_icons();

    // Duplicate TaskbarButtonCreated on the same HWND stays safe and leaks zero icons.
    adapter.on_taskbar_button_created(hwnd);
    assert_eq!(
        adapter
            .api()
            .window_overlay
            .get(&hwnd)
            .and_then(Option::as_deref),
        Some("7")
    );
    assert_eq!(
        adapter.api().window_progress_value.get(&hwnd),
        Some(&(55, 100))
    );
    adapter.api().assert_no_leaked_icons();

    // After clearing, another TaskbarButtonCreated must not resurrect cleared state.
    assert_eq!(adapter.set_badge(0), DockTaskbarResult::Submitted);
    assert_eq!(
        adapter.set_progress(TaskbarProgress::None),
        DockTaskbarResult::Submitted
    );
    adapter.api_mut().calls.clear();
    adapter.on_taskbar_button_created(hwnd);
    assert_eq!(adapter.api().window_overlay.get(&hwnd), Some(&None));
    assert_eq!(
        adapter.api().window_progress_state.get(&hwnd),
        Some(&WinTaskbarProgressState::NoProgress)
    );
    adapter.api().assert_no_leaked_icons();
}

#[test]
fn windows_destroyed_window_migrates_or_becomes_unavailable_without_touching_dead_hwnd() {
    let hwnd_1: WinHwnd = 0x3001;
    let hwnd_2: WinHwnd = 0x3002;
    let mut api = FakeWinTaskbar::default();
    api.add_alive(hwnd_1);
    api.add_alive(hwnd_2);
    let mut adapter = WinTaskbarAdapter::new(api);
    adapter.register_window(hwnd_1, 96, false);
    adapter.on_taskbar_button_created(hwnd_1);
    adapter.register_window(hwnd_2, 144, false);
    adapter.on_taskbar_button_created(hwnd_2);

    // One stable taskbar window receives updates.
    assert_eq!(adapter.active_window(), Some(hwnd_1));
    assert_eq!(adapter.set_badge(12), DockTaskbarResult::Submitted);
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Normal(30)),
        DockTaskbarResult::Submitted
    );
    assert!(
        !adapter.api().window_overlay.contains_key(&hwnd_2),
        "secondary window must not receive duplicate overlays"
    );

    // Destroy hwnd_1: adapter must never touch dead hwnd_1 and must replay onto hwnd_2.
    adapter.api_mut().kill_window(hwnd_1);
    adapter.on_window_destroyed(hwnd_1);
    assert_eq!(adapter.active_window(), Some(hwnd_2));
    assert_eq!(
        adapter
            .api()
            .window_overlay
            .get(&hwnd_2)
            .and_then(Option::as_deref),
        Some("12")
    );
    assert_eq!(
        adapter.api().window_progress_state.get(&hwnd_2),
        Some(&WinTaskbarProgressState::Normal)
    );
    assert_eq!(
        adapter.api().window_progress_value.get(&hwnd_2),
        Some(&(30, 100))
    );
    adapter.api().assert_no_leaked_icons();

    // Destroy hwnd_2 without notifying first (liveness race): adapter checks is_window_alive.
    adapter.api_mut().kill_window(hwnd_2);
    assert_eq!(
        adapter.set_badge(13),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::NoSurface),
        "dead HWND must return Unavailable(NoSurface) without invoking ITaskbarList3"
    );
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Error(90)),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::NoSurface)
    );
    adapter.on_window_destroyed(hwnd_2);
    assert_eq!(adapter.active_window(), None);
    adapter.api().assert_no_leaked_icons();
}

#[test]
fn windows_explorer_restart_replays_live_state_and_not_cleared_state() {
    let hwnd: WinHwnd = 0x4004;
    let mut api = FakeWinTaskbar::default();
    api.add_alive(hwnd);
    let mut adapter = WinTaskbarAdapter::new(api);
    adapter.register_window(hwnd, 96, false);
    adapter.on_taskbar_button_created(hwnd);

    assert_eq!(adapter.set_badge(120), DockTaskbarResult::Submitted);
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Paused(60)),
        DockTaskbarResult::Submitted
    );

    // Explorer restarts: fake shell loses all state, then delivers TaskbarButtonCreated again.
    adapter.api_mut().simulate_explorer_restart();
    assert!(adapter.api().window_overlay.is_empty());
    assert!(adapter.api().window_progress_state.is_empty());

    adapter.on_taskbar_button_created(hwnd);
    assert_eq!(
        adapter
            .api()
            .window_overlay
            .get(&hwnd)
            .and_then(Option::as_deref),
        Some("99+"),
        "Explorer restart must replay the active overlay badge"
    );
    assert_eq!(
        adapter.api().window_progress_state.get(&hwnd),
        Some(&WinTaskbarProgressState::Paused),
        "Explorer restart must replay the active progress state"
    );
    assert_eq!(
        adapter.api().window_progress_value.get(&hwnd),
        Some(&(60, 100)),
        "Explorer restart must replay the active progress value"
    );
    adapter.api().assert_no_leaked_icons();

    // Clear on quit clears taskbar state; a subsequent Explorer restart replays nothing.
    assert_eq!(adapter.clear(), DockTaskbarResult::Submitted);
    adapter.api().assert_no_leaked_icons();

    adapter.api_mut().simulate_explorer_restart();
    adapter.on_taskbar_button_created(hwnd);
    assert!(
        adapter
            .api()
            .window_overlay
            .get(&hwnd)
            .and_then(Option::as_ref)
            .is_none(),
        "cleared badge must not be replayed after Explorer restart"
    );
    assert!(
        matches!(
            adapter.api().window_progress_state.get(&hwnd),
            None | Some(WinTaskbarProgressState::NoProgress)
        ),
        "cleared progress must not be replayed after Explorer restart"
    );
    adapter.api().assert_no_leaked_icons();
}

#[test]
fn windows_two_windows_reversed_readiness_selects_ready_b_and_keeps_it() {
    let hwnd_a: WinHwnd = 0x5001;
    let hwnd_b: WinHwnd = 0x5002;
    let mut api = FakeWinTaskbar::default();
    api.add_alive(hwnd_a);
    api.add_alive(hwnd_b);
    let mut adapter = WinTaskbarAdapter::new(api);

    // Register A first (unready), then B (unready).
    adapter.register_window(hwnd_a, 96, false);
    adapter.register_window(hwnd_b, 144, false);
    assert_eq!(adapter.active_window(), None);
    assert_eq!(
        adapter.set_badge(4),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::NoSurface)
    );

    // B becomes ready while A is still unready: B MUST be selected as the target.
    adapter.on_taskbar_button_created(hwnd_b);
    assert_eq!(
        adapter.active_window(),
        Some(hwnd_b),
        "ready window B must not be blocked by earlier unready window A"
    );
    assert_eq!(adapter.set_badge(12), DockTaskbarResult::Submitted);
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Normal(40)),
        DockTaskbarResult::Submitted
    );
    assert_eq!(
        adapter
            .api()
            .window_overlay
            .get(&hwnd_b)
            .and_then(Option::as_deref),
        Some("12")
    );
    assert!(!adapter.api().window_overlay.contains_key(&hwnd_a));
    assert_eq!(
        adapter.api().window_progress_state.get(&hwnd_b),
        Some(&WinTaskbarProgressState::Normal)
    );
    assert!(!adapter.api().window_progress_state.contains_key(&hwnd_a));

    // When A later becomes ready, B stays the target while it remains ready and eligible.
    adapter.on_taskbar_button_created(hwnd_a);
    assert_eq!(
        adapter.active_window(),
        Some(hwnd_b),
        "existing ready and eligible target B must be kept when A later becomes ready"
    );
    assert_eq!(adapter.set_badge(19), DockTaskbarResult::Submitted);
    assert_eq!(
        adapter
            .api()
            .window_overlay
            .get(&hwnd_b)
            .and_then(Option::as_deref),
        Some("19")
    );
    assert!(!adapter.api().window_overlay.contains_key(&hwnd_a));
    adapter.api().assert_no_leaked_icons();
}

#[test]
fn windows_target_loses_eligibility_or_is_destroyed_replaces_and_replays() {
    let hwnd_a: WinHwnd = 0x5101;
    let hwnd_b: WinHwnd = 0x5102;
    let hwnd_c: WinHwnd = 0x5103;
    let mut api = FakeWinTaskbar::default();
    api.add_alive(hwnd_a);
    api.add_alive(hwnd_b);
    api.add_alive(hwnd_c);
    let mut adapter = WinTaskbarAdapter::new(api);

    for hwnd in [hwnd_a, hwnd_b, hwnd_c] {
        adapter.register_window(hwnd, 96, false);
        adapter.on_taskbar_button_created(hwnd);
    }
    assert_eq!(adapter.active_window(), Some(hwnd_a));
    assert_eq!(adapter.set_badge(25), DockTaskbarResult::Submitted);
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Paused(70)),
        DockTaskbarResult::Submitted
    );

    // Target A loses taskbar eligibility -> replaced with B and live state replayed.
    adapter.api_mut().set_eligible(hwnd_a, false);
    adapter.on_taskbar_button_lost(hwnd_a);
    assert_eq!(adapter.active_window(), Some(hwnd_b));
    assert_eq!(
        adapter
            .api()
            .window_overlay
            .get(&hwnd_b)
            .and_then(Option::as_deref),
        Some("25")
    );
    assert_eq!(
        adapter.api().window_progress_state.get(&hwnd_b),
        Some(&WinTaskbarProgressState::Paused)
    );
    assert_eq!(
        adapter.api().window_progress_value.get(&hwnd_b),
        Some(&(70, 100))
    );

    // Target B loses eligibility before the next write -> write detects it, replaces with C,
    // replays progress onto C, and submits the new badge onto C.
    adapter.api_mut().set_eligible(hwnd_b, false);
    assert_eq!(adapter.set_badge(30), DockTaskbarResult::Submitted);
    assert_eq!(adapter.active_window(), Some(hwnd_c));
    assert_eq!(
        adapter
            .api()
            .window_overlay
            .get(&hwnd_c)
            .and_then(Option::as_deref),
        Some("30")
    );
    assert_eq!(
        adapter.api().window_progress_state.get(&hwnd_c),
        Some(&WinTaskbarProgressState::Paused)
    );
    assert_eq!(
        adapter.api().window_progress_value.get(&hwnd_c),
        Some(&(70, 100))
    );

    // Destroying the last eligible window C leaves no target and refuses writes cleanly.
    adapter.api_mut().kill_window(hwnd_c);
    adapter.on_window_destroyed(hwnd_c);
    assert_eq!(adapter.active_window(), None);
    assert_eq!(
        adapter.set_badge(31),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::NoSurface)
    );
    adapter.api().assert_no_leaked_icons();
}

#[test]
fn windows_explorer_restart_write_between_disappearance_and_recreation() {
    let hwnd: WinHwnd = 0x5201;
    let mut api = FakeWinTaskbar::default();
    api.add_alive(hwnd);
    let mut adapter = WinTaskbarAdapter::new(api);
    adapter.register_window(hwnd, 96, false);
    adapter.on_taskbar_button_created(hwnd);

    assert_eq!(adapter.set_badge(12), DockTaskbarResult::Submitted);
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Paused(60)),
        DockTaskbarResult::Submitted
    );

    // Explorer disappears before recreation: cached readiness MUST be cleared.
    adapter.api_mut().simulate_explorer_restart();
    adapter.on_taskbar_disappeared();
    adapter.api_mut().calls.clear();
    assert_eq!(adapter.active_window(), None);

    // Writes between disappearance and recreation must not report Submitted or call COM.
    assert_eq!(
        adapter.set_badge(42),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::NoSurface),
        "write while taskbar is absent must be Unavailable(NoSurface)"
    );
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Normal(80)),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::NoSurface),
        "progress write while taskbar is absent must be Unavailable(NoSurface)"
    );
    assert!(
        adapter.api().calls.is_empty(),
        "no ITaskbarList3 calls may happen while taskbar is absent"
    );

    // Explorer restarts and delivers TaskbarButtonCreated: last working state replays.
    adapter.on_taskbar_button_created(hwnd);
    assert_eq!(adapter.active_window(), Some(hwnd));
    assert_eq!(
        adapter
            .api()
            .window_overlay
            .get(&hwnd)
            .and_then(Option::as_deref),
        Some("12"),
        "replay after Explorer restart must restore last working badge, not refused write"
    );
    assert_eq!(
        adapter.api().window_progress_state.get(&hwnd),
        Some(&WinTaskbarProgressState::Paused)
    );
    assert_eq!(
        adapter.api().window_progress_value.get(&hwnd),
        Some(&(60, 100))
    );

    // Subsequent writes succeed normally.
    assert_eq!(adapter.set_badge(42), DockTaskbarResult::Submitted);
    assert_eq!(
        adapter
            .api()
            .window_overlay
            .get(&hwnd)
            .and_then(Option::as_deref),
        Some("42")
    );
    adapter.api().assert_no_leaked_icons();
}

#[test]
fn windows_second_progress_call_failure_with_failed_rollback_repairs_next_usable_moment() {
    let hwnd: WinHwnd = 0x5301;
    let mut api = FakeWinTaskbar::default();
    api.add_alive(hwnd);
    let mut adapter = WinTaskbarAdapter::new(api);
    adapter.register_window(hwnd, 96, false);
    adapter.on_taskbar_button_created(hwnd);

    assert_eq!(
        adapter.set_progress(TaskbarProgress::Indeterminate),
        DockTaskbarResult::Submitted
    );
    assert_eq!(
        adapter.api().window_progress_state.get(&hwnd),
        Some(&WinTaskbarProgressState::Indeterminate)
    );

    // SetProgressValue succeeds (mutating taskbar state from Indeterminate -> Normal),
    // then SetProgressState(Error) fails AND the rollback SetProgressState(Indeterminate) fails.
    adapter
        .api_mut()
        .fail_progress_state_queue
        .push_back(DockTaskbarFailure::Progress);
    adapter
        .api_mut()
        .fail_progress_state_queue
        .push_back(DockTaskbarFailure::Progress);
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Error(40)),
        DockTaskbarResult::Failed(DockTaskbarFailure::Progress)
    );
    assert_eq!(
        adapter.api().window_progress_state.get(&hwnd),
        Some(&WinTaskbarProgressState::Normal),
        "successful SetProgressValue left the external taskbar button in a drifted state"
    );
    assert_eq!(
        *adapter.api().repair_failures.borrow(),
        vec![DockTaskbarFailure::Progress],
        "failed rollback must report repair failure with fixed failure kind"
    );

    // At the next usable moment (an unrelated badge write), pending progress repair restores
    // the last working Indeterminate state before completing the badge write.
    adapter.api_mut().calls.clear();
    assert_eq!(adapter.set_badge(5), DockTaskbarResult::Submitted);
    assert_eq!(
        adapter.api().window_progress_state.get(&hwnd),
        Some(&WinTaskbarProgressState::Indeterminate),
        "pending repair must restore Indeterminate at the next usable moment"
    );
    assert_eq!(
        adapter
            .api()
            .window_overlay
            .get(&hwnd)
            .and_then(Option::as_deref),
        Some("5")
    );

    // Once repaired, subsequent badge writes do not redundantly re-apply progress.
    adapter.api_mut().calls.clear();
    assert_eq!(adapter.set_badge(6), DockTaskbarResult::Submitted);
    assert!(
        adapter
            .api()
            .calls
            .iter()
            .all(|call| !matches!(call, WinCall::ProgressState(..))),
        "repaired progress must not keep replaying on later unrelated writes: {:?}",
        adapter.api().calls
    );
    adapter.api().assert_no_leaked_icons();
}

#[test]
fn windows_early_readiness_sent_and_removed_posted_activate_and_peek_is_ignored() {
    // 1. Sent message (WH_CALLWNDPROC / SendMessageW) before register_window marks window ready.
    let hwnd_sent: WinHwnd = 0x5401;
    let mut api = FakeWinTaskbar::default();
    api.add_alive(hwnd_sent);
    let mut adapter = WinTaskbarAdapter::new(api);

    adapter.on_early_taskbar_button_message(hwnd_sent, WinEarlyMessageDelivery::Sent);
    assert_eq!(
        adapter.active_window(),
        None,
        "unregistered window must not become active before register_window"
    );
    assert_eq!(
        adapter.set_badge(1),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::NoSurface)
    );
    adapter.register_window(hwnd_sent, 96, false);
    assert_eq!(
        adapter.active_window(),
        Some(hwnd_sent),
        "early Sent TaskbarButtonCreated before register_window must activate once registered"
    );
    assert_eq!(adapter.set_badge(3), DockTaskbarResult::Submitted);
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Normal(25)),
        DockTaskbarResult::Submitted
    );
    adapter.api().assert_no_leaked_icons();

    // 2. Posted message with PM_REMOVE (removed: true) before register_window marks window ready.
    let hwnd_posted: WinHwnd = 0x5402;
    let mut api = FakeWinTaskbar::default();
    api.add_alive(hwnd_posted);
    let mut adapter = WinTaskbarAdapter::new(api);

    adapter.on_early_taskbar_button_message(
        hwnd_posted,
        WinEarlyMessageDelivery::Posted { removed: true },
    );
    assert_eq!(adapter.active_window(), None);
    adapter.register_window(hwnd_posted, 144, false);
    assert_eq!(
        adapter.active_window(),
        Some(hwnd_posted),
        "early Posted(removed: true) TaskbarButtonCreated before register_window must activate once registered"
    );
    assert_eq!(adapter.set_badge(7), DockTaskbarResult::Submitted);
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Paused(50)),
        DockTaskbarResult::Submitted
    );
    adapter.api().assert_no_leaked_icons();

    // 3. Posted message with PM_NOREMOVE (removed: false) is a peek only and MUST be ignored,
    // both before register_window and after register_window.
    let hwnd_peek: WinHwnd = 0x5403;
    let mut api = FakeWinTaskbar::default();
    api.add_alive(hwnd_peek);
    let mut adapter = WinTaskbarAdapter::new(api);

    adapter.on_early_taskbar_button_message(
        hwnd_peek,
        WinEarlyMessageDelivery::Posted { removed: false },
    );
    adapter.register_window(hwnd_peek, 96, false);
    assert_eq!(
        adapter.active_window(),
        None,
        "peeked-only Posted(removed: false) before registration must be ignored"
    );
    assert_eq!(
        adapter.set_badge(9),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::NoSurface)
    );
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Normal(10)),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::NoSurface)
    );
    assert!(
        adapter.api().calls.is_empty(),
        "ignored peek must not cause any ITaskbarList3 calls"
    );

    // Still ignored after registration until actually delivered (removed: true).
    adapter.on_early_taskbar_button_message(
        hwnd_peek,
        WinEarlyMessageDelivery::Posted { removed: false },
    );
    assert_eq!(adapter.active_window(), None);
    adapter.on_early_taskbar_button_message(
        hwnd_peek,
        WinEarlyMessageDelivery::Posted { removed: true },
    );
    assert_eq!(adapter.active_window(), Some(hwnd_peek));
    assert_eq!(adapter.set_badge(9), DockTaskbarResult::Submitted);
    adapter.api().assert_no_leaked_icons();

    // 4. Stale early readiness is cleared if the window is destroyed or the taskbar disappears
    // before registration completes.
    let hwnd_gone: WinHwnd = 0x5404;
    let hwnd_reset: WinHwnd = 0x5405;
    let mut api = FakeWinTaskbar::default();
    api.add_alive(hwnd_gone);
    api.add_alive(hwnd_reset);
    let mut adapter = WinTaskbarAdapter::new(api);

    adapter.on_early_taskbar_button_message(hwnd_gone, WinEarlyMessageDelivery::Sent);
    adapter.on_window_destroyed(hwnd_gone);
    adapter.register_window(hwnd_gone, 96, false);
    assert_eq!(adapter.active_window(), None);

    adapter.on_early_taskbar_button_message(
        hwnd_reset,
        WinEarlyMessageDelivery::Posted { removed: true },
    );
    adapter.on_taskbar_disappeared();
    adapter.register_window(hwnd_reset, 96, false);
    assert_eq!(adapter.active_window(), None);
}

#[cfg(windows)]
#[test]
fn windows_native_hooks_capture_sent_and_removed_posted_early_messages_and_ignore_peek() {
    use yard_shell::dock_taskbar_adapters::windows::probe_early_taskbar_button_message;

    let sent = probe_early_taskbar_button_message(WinEarlyMessageDelivery::Sent)
        .expect("SendMessageW probe must succeed");
    assert_eq!(
        sent,
        Some(WinEarlyMessageDelivery::Sent),
        "WH_CALLWNDPROC hook must capture early SendMessageW(TaskbarButtonCreated)"
    );

    let posted_removed =
        probe_early_taskbar_button_message(WinEarlyMessageDelivery::Posted { removed: true })
            .expect("PostMessageW + PM_REMOVE probe must succeed");
    assert_eq!(
        posted_removed,
        Some(WinEarlyMessageDelivery::Posted { removed: true }),
        "WH_GETMESSAGE hook must capture early PostMessageW(TaskbarButtonCreated) with PM_REMOVE"
    );

    let posted_peek =
        probe_early_taskbar_button_message(WinEarlyMessageDelivery::Posted { removed: false })
            .expect("PostMessageW + PM_NOREMOVE probe must succeed");
    assert_eq!(
        posted_peek, None,
        "WH_GETMESSAGE hook must ignore peeked-only (PM_NOREMOVE) TaskbarButtonCreated"
    );

    // Feed each observed delivery through WinTaskbarAdapter to verify end-to-end readiness.
    for (hwnd, observed) in [(0x5411, sent), (0x5412, posted_removed)] {
        let mut api = FakeWinTaskbar::default();
        api.add_alive(hwnd);
        let mut adapter = WinTaskbarAdapter::new(api);
        adapter.on_early_taskbar_button_message(hwnd, observed.expect("observed delivery"));
        adapter.register_window(hwnd, 96, false);
        assert_eq!(adapter.active_window(), Some(hwnd));
        assert_eq!(adapter.set_badge(4), DockTaskbarResult::Submitted);
        adapter.api().assert_no_leaked_icons();
    }
}

fn hsla_to_rgba_bytes(color: gpui::Hsla) -> [u8; 4] {
    u32::from(gpui::Rgba::from(color)).to_be_bytes()
}

fn unique_opaque_colors(bitmap: &OverlayBitmap) -> BTreeSet<[u8; 4]> {
    bitmap
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[3] > 0)
        .map(|px| [px[0], px[1], px[2], px[3]])
        .collect()
}

#[gpui::test]
fn windows_overlay_colors_follow_named_theme_roles_and_system_contrast_seam(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::TempDir::new().expect("create temp settings dir");
    let settings_file = dir.path().join("settings.json");
    std::fs::write(&settings_file, r#"{"theme":{"mode":"dark"}}"#).unwrap();

    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings_file);
        yard_ui::init(cx);
        yard_ui::apply_theme_setting(cx);
        yard_ui::describe_theme_settings(cx);
    });
    cx.run_until_parked();

    let system_contrast = ([0xFF, 0xFF, 0x00, 0xFF], [0x00, 0x00, 0x80, 0xFF]);

    // Default dark theme: resolve_overlay_colors reads the named "text" and "element_background" roles.
    let (default_roles, expected_default) = cx.read(|cx| {
        (
            resolve_overlay_colors(cx, false, system_contrast),
            (
                hsla_to_rgba_bytes(yard_ui::color("text", cx).expect("text role")),
                hsla_to_rgba_bytes(
                    yard_ui::color("element_background", cx).expect("element_background role"),
                ),
            ),
        )
    });
    assert_eq!(
        default_roles, expected_default,
        "resolve_overlay_colors must follow the named text and element_background theme roles"
    );
    assert_ne!(
        default_roles, system_contrast,
        "default theme must not use the system contrast fallback"
    );

    // Apply a custom palette override for the named theme roles.
    let task = cx.update(|cx| {
        yard_settings::write_value(
            cx,
            "theme",
            "color_customizations",
            serde_json::json!({"text": "#123456", "element_background": "#654321"}),
        )
    });
    cx.run_until_parked();
    assert_eq!(
        task.now_or_never(),
        Some(yard_settings::WriteOutcome::Written)
    );

    let custom_roles = cx.read(|cx| resolve_overlay_colors(cx, false, system_contrast));
    assert_eq!(custom_roles.0, hsla_to_rgba_bytes(rgb(0x123456).into()));
    assert_eq!(custom_roles.1, hsla_to_rgba_bytes(rgb(0x654321).into()));
    assert_ne!(
        custom_roles, default_roles,
        "custom palette must change the colors returned by resolve_overlay_colors"
    );

    // High contrast via OS flag returns the system contrast colors even with a custom palette.
    let os_hc_roles = cx.read(|cx| resolve_overlay_colors(cx, true, system_contrast));
    assert_eq!(
        os_hc_roles, system_contrast,
        "OS high contrast must override custom theme colors with system contrast colors"
    );

    // High contrast via yard_ui preference also returns the system contrast colors.
    cx.update(|cx| yard_ui::set_high_contrast(cx, true));
    let app_hc_roles = cx.read(|cx| resolve_overlay_colors(cx, false, system_contrast));
    assert_eq!(
        app_hc_roles, system_contrast,
        "yard_ui high contrast must override custom theme colors with system contrast colors"
    );
    cx.update(|cx| yard_ui::set_high_contrast(cx, false));
    assert_eq!(
        cx.read(|cx| resolve_overlay_colors(cx, false, system_contrast)),
        custom_roles,
        "turning high contrast off must restore the customized theme palette"
    );

    // Verify rendered OverlayBitmap pixels match the resolved colors in each mode.
    let hwnd: WinHwnd = 0x5501;
    let mut api = FakeWinTaskbar::default();
    api.add_alive(hwnd);
    api.theme_overlay_colors = Some(default_roles);
    api.system_contrast_colors = Some(os_hc_roles);
    let mut adapter = WinTaskbarAdapter::new(api);
    adapter.register_window(hwnd, 96, false);
    adapter.on_taskbar_button_created(hwnd);

    assert_eq!(adapter.set_badge(9), DockTaskbarResult::Submitted);
    let default_bmp = adapter.api().last_overlay_bitmap.as_ref().unwrap();
    let default_colors = unique_opaque_colors(default_bmp);
    assert!(default_colors.contains(&default_roles.0));
    assert!(default_colors.contains(&default_roles.1));

    adapter.api_mut().theme_overlay_colors = Some(custom_roles);
    assert_eq!(adapter.set_badge(9), DockTaskbarResult::Submitted);
    let custom_bmp = adapter.api().last_overlay_bitmap.as_ref().unwrap();
    let custom_colors = unique_opaque_colors(custom_bmp);
    assert!(custom_colors.contains(&custom_roles.0));
    assert!(custom_colors.contains(&custom_roles.1));
    assert_ne!(
        custom_bmp.pixels,
        rasterize_overlay_badge_with_colors(9, 96, default_roles.0, default_roles.1)
            .unwrap()
            .pixels,
        "custom theme palette must change the rendered overlay pixels"
    );

    adapter.register_window(hwnd, 96, true);
    assert_eq!(adapter.set_badge(9), DockTaskbarResult::Submitted);
    let hc_bmp = adapter.api().last_overlay_bitmap.as_ref().unwrap();
    let hc_colors = unique_opaque_colors(hc_bmp);
    assert!(
        hc_colors.contains(&system_contrast.0) && hc_colors.contains(&system_contrast.1),
        "high contrast must draw with the system contrast colors: {hc_colors:?}"
    );
    assert!(
        !hc_colors.contains(&custom_roles.0) && !hc_colors.contains(&custom_roles.1),
        "high contrast must override custom theme colors with system contrast colors"
    );
    adapter.api().assert_no_leaked_icons();
}

#[gpui::test]
fn macos_tile_colors_follow_named_theme_roles_and_system_contrast_seam(cx: &mut TestAppContext) {
    let dir = tempfile::TempDir::new().expect("create temp settings dir");
    let settings_file = dir.path().join("settings.json");
    let themes_dir = dir.path().join("themes");
    std::fs::create_dir_all(&themes_dir).unwrap();
    std::fs::write(&settings_file, r#"{"theme":{"mode":"dark"}}"#).unwrap();

    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings_file);
        yard_ui::init(cx);
        yard_ui::apply_theme_setting(cx);
        yard_ui::describe_theme_settings(cx);
    });
    cx.run_until_parked();

    let system_contrast = MacTileColors {
        track: [0x10, 0x11, 0x12, 0xFF],
        accent: [0x20, 0x21, 0x22, 0xFF],
        warning: [0x30, 0x31, 0x32, 0xFF],
        error: [0x40, 0x41, 0x42, 0xFF],
    };

    // Default dark theme resolves all four named roles from the active theme.
    let (default_tile, expected_default) = cx.read(|cx| {
        (
            resolve_tile_colors(cx, false, system_contrast),
            MacTileColors {
                track: hsla_to_rgba_bytes(
                    yard_ui::color("element_background", cx).expect("element_background role"),
                ),
                accent: hsla_to_rgba_bytes(
                    yard_ui::color("text_accent", cx).expect("text_accent role"),
                ),
                warning: hsla_to_rgba_bytes(yard_ui::TextColor::Warning.hsla(cx)),
                error: hsla_to_rgba_bytes(yard_ui::TextColor::Error.hsla(cx)),
            },
        )
    });
    assert_eq!(
        default_tile, expected_default,
        "resolve_tile_colors must follow named theme roles for track, accent, warning, and error"
    );
    assert_ne!(
        default_tile, system_contrast,
        "default theme must not use the system contrast fallback"
    );

    // Loading and activating a custom theme palette changes all four tile roles.
    std::fs::write(
        themes_dir.join("custom-tile.json"),
        r##"{"name":"Custom Tile","author":"Test","themes":[{
            "name":"Custom Tile",
            "appearance":"dark",
            "style":{
                "element.background":"#223344",
                "text.accent":"#55aaee",
                "warning":"#d4a017",
                "error":"#c0392b"
            }
        }]}"##,
    )
    .unwrap();
    let task = cx.update(|cx| {
        assert_eq!(yard_ui::load_user_themes(cx, &themes_dir), 1);
        yard_settings::write_value(cx, "theme", "dark", serde_json::json!("Custom Tile"))
    });
    cx.run_until_parked();
    assert_eq!(
        task.now_or_never(),
        Some(yard_settings::WriteOutcome::Written)
    );

    let custom_theme_tile = cx.read(|cx| resolve_tile_colors(cx, false, system_contrast));
    assert_eq!(
        custom_theme_tile,
        MacTileColors {
            track: hsla_to_rgba_bytes(rgb(0x223344).into()),
            accent: hsla_to_rgba_bytes(rgb(0x55aaee).into()),
            warning: hsla_to_rgba_bytes(rgb(0xd4a017).into()),
            error: hsla_to_rgba_bytes(rgb(0xc0392b).into()),
        },
        "switching to a custom theme must update track, accent, warning, and error"
    );
    assert_ne!(custom_theme_tile.track, default_tile.track);
    assert_ne!(custom_theme_tile.accent, default_tile.accent);
    assert_ne!(custom_theme_tile.warning, default_tile.warning);
    assert_ne!(custom_theme_tile.error, default_tile.error);

    // User color_customizations overrides track and accent on top of the active theme.
    let task = cx.update(|cx| {
        yard_settings::write_value(
            cx,
            "theme",
            "color_customizations",
            serde_json::json!({"element_background": "#112233", "text_accent": "#44bbff"}),
        )
    });
    cx.run_until_parked();
    assert_eq!(
        task.now_or_never(),
        Some(yard_settings::WriteOutcome::Written)
    );

    let customized_tile = cx.read(|cx| resolve_tile_colors(cx, false, system_contrast));
    assert_eq!(
        customized_tile,
        MacTileColors {
            track: hsla_to_rgba_bytes(rgb(0x112233).into()),
            accent: hsla_to_rgba_bytes(rgb(0x44bbff).into()),
            warning: hsla_to_rgba_bytes(rgb(0xd4a017).into()),
            error: hsla_to_rgba_bytes(rgb(0xc0392b).into()),
        },
        "theme.color_customizations must override track and accent in resolve_tile_colors"
    );

    // High contrast via OS flag returns the system contrast colors even with custom palette active.
    assert_eq!(
        cx.read(|cx| resolve_tile_colors(cx, true, system_contrast)),
        system_contrast,
        "OS high contrast must override custom tile colors with system contrast colors"
    );

    // High contrast via yard_ui preference also returns the system contrast colors.
    cx.update(|cx| yard_ui::set_high_contrast(cx, true));
    assert_eq!(
        cx.read(|cx| resolve_tile_colors(cx, false, system_contrast)),
        system_contrast,
        "yard_ui high contrast must override custom tile colors with system contrast colors"
    );

    // Turning high contrast off restores the customized tile colors.
    cx.update(|cx| yard_ui::set_high_contrast(cx, false));
    assert_eq!(
        cx.read(|cx| resolve_tile_colors(cx, false, system_contrast)),
        customized_tile,
        "turning high contrast off must restore customized tile colors"
    );
}

// ---------------------------------------------------------------------------
// Linux LauncherEntry adapter tests
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum LinuxBusOp {
    Emit(LauncherEntryMessage),
    Close,
}

struct FakeLinuxLauncherBus {
    has_owner: bool,
    installed_desktops: BTreeSet<String>,
    ops: Vec<LinuxBusOp>,
    closed: bool,
    fail_next_emit: Option<DockTaskbarFailure>,
}

impl FakeLinuxLauncherBus {
    fn ready(desktop_id: &str) -> Self {
        let mut installed_desktops = BTreeSet::new();
        installed_desktops.insert(desktop_id.to_owned());
        Self {
            has_owner: true,
            installed_desktops,
            ops: Vec::new(),
            closed: false,
            fail_next_emit: None,
        }
    }

    fn emitted(&self) -> Vec<LauncherEntryMessage> {
        self.ops
            .iter()
            .filter_map(|op| match op {
                LinuxBusOp::Emit(msg) => Some(msg.clone()),
                LinuxBusOp::Close => None,
            })
            .collect()
    }
}

impl LinuxLauncherBus for FakeLinuxLauncherBus {
    fn has_launcher_owner(&self) -> bool {
        self.has_owner
    }

    fn desktop_file_installed(&self, desktop_id: &str) -> bool {
        self.installed_desktops.contains(desktop_id)
    }

    fn emit_update(&mut self, message: &LauncherEntryMessage) -> Result<(), DockTaskbarFailure> {
        assert!(
            !self.closed,
            "must not emit after closing the D-Bus connection"
        );
        if let Some(err) = self.fail_next_emit.take() {
            return Err(err);
        }
        self.ops.push(LinuxBusOp::Emit(message.clone()));
        Ok(())
    }

    fn close(&mut self) {
        self.closed = true;
        self.ops.push(LinuxBusOp::Close);
    }
}

#[test]
fn linux_launcher_entry_message_and_dbus_properties() {
    assert_eq!(LAUNCHER_ENTRY_BUS_NAME, "com.canonical.Unity");
    assert_eq!(
        LAUNCHER_ENTRY_INTERFACE,
        "com.canonical.Unity.LauncherEntry"
    );
    assert_eq!(LAUNCHER_ENTRY_SIGNAL, "Update");

    // Real count (120, not 99) and determinate progress (40% -> 0.4).
    let msg =
        build_launcher_entry_message("org.riso.mail", 120, TaskbarProgress::Normal(40)).unwrap();
    assert_eq!(msg.app_uri, "application://org.riso.mail.desktop");
    assert_eq!(
        msg.properties,
        LauncherEntryProperties {
            count: 120,
            count_visible: true,
            progress: 0.4,
            progress_visible: true,
        }
    );
    assert_eq!(
        msg.properties.to_dbus_fields(),
        [
            ("count", LauncherEntryValue::Int64(120)),
            ("count-visible", LauncherEntryValue::Bool(true)),
            ("progress", LauncherEntryValue::Float64(0.4)),
            ("progress-visible", LauncherEntryValue::Bool(true)),
        ]
    );

    // Counts above i32::MAX - 1 are clamped on the wire (KDE Plasma rejects i32::MAX).
    let at_cap = build_launcher_entry_message(
        "org.riso.mail",
        (i32::MAX - 1) as u32,
        TaskbarProgress::Normal(100),
    )
    .unwrap();
    assert_eq!(at_cap.properties.count, i64::from(i32::MAX - 1));
    assert!(at_cap.properties.count_visible);

    let signed_max = build_launcher_entry_message(
        "org.riso.mail",
        i32::MAX as u32,
        TaskbarProgress::Normal(100),
    )
    .unwrap();
    assert_eq!(signed_max.properties.count, i64::from(i32::MAX - 1));

    let max_msg =
        build_launcher_entry_message("org.riso.mail", u32::MAX, TaskbarProgress::Normal(100))
            .unwrap();
    assert_eq!(max_msg.properties.count, i64::from(i32::MAX - 1));
    assert!(max_msg.properties.count_visible);
    assert_eq!(max_msg.properties.progress, 1.0);
    assert!(max_msg.properties.progress_visible);

    // Clear state sets both visibility flags to false.
    let clear = build_launcher_entry_message("org.riso.mail", 0, TaskbarProgress::None).unwrap();
    assert_eq!(
        clear.properties.to_dbus_fields(),
        [
            ("count", LauncherEntryValue::Int64(0)),
            ("count-visible", LauncherEntryValue::Bool(false)),
            ("progress", LauncherEntryValue::Float64(0.0)),
            ("progress-visible", LauncherEntryValue::Bool(false)),
        ]
    );

    // Normal(0) keeps progress-visible = true at 0.0.
    let zero_pct =
        build_launcher_entry_message("org.riso.mail", 0, TaskbarProgress::Normal(0)).unwrap();
    assert_eq!(zero_pct.properties.progress, 0.0);
    assert!(zero_pct.properties.progress_visible);
}

#[test]
fn linux_indeterminate_paused_and_error_progress_are_unavailable() {
    for unsupported in [
        TaskbarProgress::Indeterminate,
        TaskbarProgress::Paused(40),
        TaskbarProgress::Error(40),
    ] {
        assert_eq!(
            build_launcher_entry_message("org.riso.mail", 0, unsupported),
            Err(DockTaskbarUnavailable::UnsupportedMode),
            "{unsupported:?} must be unavailable on Linux"
        );
    }

    let mut adapter = LinuxDockAdapter::new(
        "org.riso.mail",
        FakeLinuxLauncherBus::ready("org.riso.mail"),
    );
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Normal(40)),
        DockTaskbarResult::Submitted
    );
    assert_eq!(adapter.bus().emitted().len(), 1);

    for unsupported in [
        TaskbarProgress::Indeterminate,
        TaskbarProgress::Paused(40),
        TaskbarProgress::Error(40),
    ] {
        assert_eq!(
            adapter.set_progress(unsupported),
            DockTaskbarResult::Unavailable(DockTaskbarUnavailable::UnsupportedMode)
        );
    }
    assert_eq!(
        adapter.bus().emitted().len(),
        1,
        "unsupported Linux progress modes must emit no D-Bus messages"
    );

    // Subsequent badge update still carries the last working Normal(40) progress.
    assert_eq!(adapter.set_badge(5), DockTaskbarResult::Submitted);
    let last = adapter.bus().emitted().pop().unwrap();
    assert_eq!(last.properties.count, 5);
    assert!(last.properties.count_visible);
    assert_eq!(last.properties.progress, 0.4);
    assert!(last.properties.progress_visible);
}

#[test]
fn linux_missing_desktop_file_returns_unavailable() {
    let mut bus = FakeLinuxLauncherBus::ready("org.riso.other");
    bus.has_owner = true;
    let mut adapter = LinuxDockAdapter::new("org.riso.mail", bus);

    assert_eq!(
        adapter.set_badge(3),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::MissingDesktopFile)
    );
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Normal(50)),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::MissingDesktopFile)
    );
    assert!(
        adapter.bus().emitted().is_empty(),
        "missing desktop file must not emit LauncherEntry updates"
    );
}

#[test]
fn linux_launcher_appearing_leaving_and_reappearing() {
    let mut bus = FakeLinuxLauncherBus::ready("org.riso.mail");
    bus.has_owner = false;
    let mut adapter = LinuxDockAdapter::new("org.riso.mail", bus);

    // No launcher owning com.canonical.Unity -> unavailable.
    assert_eq!(
        adapter.set_badge(10),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::NoLauncher)
    );
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Normal(25)),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::NoLauncher)
    );
    assert!(adapter.bus().emitted().is_empty());

    // Launcher appears on the bus -> writes now succeed.
    adapter.bus_mut().has_owner = true;
    adapter.on_launcher_owner_changed(true);
    assert_eq!(adapter.set_badge(10), DockTaskbarResult::Submitted);
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Normal(25)),
        DockTaskbarResult::Submitted
    );
    assert_eq!(adapter.bus().emitted().len(), 2);

    // Launcher leaves the bus -> further writes return Unavailable(NoLauncher).
    adapter.bus_mut().has_owner = false;
    adapter.on_launcher_owner_changed(false);
    assert_eq!(
        adapter.set_badge(11),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::NoLauncher)
    );
    assert_eq!(adapter.bus().emitted().len(), 2);

    // Launcher reappears -> adapter revalidates desktop file and replays live state (10, 0.25).
    adapter.bus_mut().has_owner = true;
    adapter.on_launcher_owner_changed(true);
    let emitted = adapter.bus().emitted();
    assert_eq!(emitted.len(), 3);
    assert_eq!(emitted[2].properties.count, 10);
    assert!(emitted[2].properties.count_visible);
    assert_eq!(emitted[2].properties.progress, 0.25);
    assert!(emitted[2].properties.progress_visible);
}

#[test]
fn linux_ordered_writes_and_clear_on_quit_before_closing_bus() {
    let mut adapter = LinuxDockAdapter::new(
        "org.riso.mail",
        FakeLinuxLauncherBus::ready("org.riso.mail"),
    );

    assert_eq!(adapter.set_badge(1), DockTaskbarResult::Submitted);
    assert_eq!(adapter.set_badge(120), DockTaskbarResult::Submitted);
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Normal(25)),
        DockTaskbarResult::Submitted
    );
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Normal(80)),
        DockTaskbarResult::Submitted
    );

    let snapshots: Vec<(i64, bool, f64, bool)> = adapter
        .bus()
        .emitted()
        .into_iter()
        .map(|m| {
            (
                m.properties.count,
                m.properties.count_visible,
                m.properties.progress,
                m.properties.progress_visible,
            )
        })
        .collect();
    assert_eq!(
        snapshots,
        vec![
            (1, true, 0.0, false),
            (120, true, 0.0, false),
            (120, true, 0.25, true),
            (120, true, 0.80, true),
        ],
        "writes must be emitted in strict FIFO order with combined state"
    );

    // Quit clears both badge and progress BEFORE closing the bus connection.
    assert_eq!(adapter.quit_clear_and_close(), DockTaskbarResult::Submitted);
    assert!(adapter.bus().closed);
    let ops = &adapter.bus().ops;
    assert_eq!(ops.len(), 6);
    assert_eq!(
        ops[4],
        LinuxBusOp::Emit(LauncherEntryMessage {
            app_uri: "application://org.riso.mail.desktop".to_owned(),
            properties: LauncherEntryProperties {
                count: 0,
                count_visible: false,
                progress: 0.0,
                progress_visible: false,
            },
        }),
        "final message before bus close must clear count-visible and progress-visible"
    );
    assert_eq!(ops[5], LinuxBusOp::Close);

    // Any write after quit is refused with ShuttingDown.
    assert_eq!(
        adapter.set_badge(2),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::ShuttingDown)
    );
    assert_eq!(
        adapter.set_progress(TaskbarProgress::Normal(10)),
        DockTaskbarResult::Unavailable(DockTaskbarUnavailable::ShuttingDown)
    );
}

// ---------------------------------------------------------------------------
// Production async Linux state machine tests (via LinuxLauncherTransport)
// ---------------------------------------------------------------------------

#[derive(Clone, PartialEq)]
enum AsyncLinuxOp {
    Emit {
        owner: String,
        message: LauncherEntryMessage,
    },
    Close,
}

struct AsyncTransportState {
    owner: Option<String>,
    /// Optional scripted sequence of `launcher_owner()` results before falling back to `owner`.
    owner_responses: VecDeque<Result<Option<String>, DockTaskbarFailure>>,
    /// Installed `.desktop` filenames (e.g. `"org.example.desktop.desktop"`).
    installed_desktop_files: BTreeSet<String>,
    checked_desktop_ids: Vec<String>,
    ops: Vec<AsyncLinuxOp>,
    closed: bool,
    /// Per-emit gates: when present, `emit_update` awaits this receiver before completing.
    emit_gates: VecDeque<oneshot::Receiver<Result<(), DockTaskbarFailure>>>,
    /// Signalled as soon as a gated `emit_update` has started writing a frame.
    emit_started: VecDeque<oneshot::Sender<()>>,
    /// Optional owner mutation applied right after `emit_update` begins.
    owner_change_on_next_emit: Option<Option<String>>,
    in_flight_emits: usize,
    max_concurrent_emits: usize,
    partial_frames: usize,
}

impl AsyncTransportState {
    fn new(desktop_file: &str, owner: Option<&str>) -> Rc<RefCell<Self>> {
        let mut installed_desktop_files = BTreeSet::new();
        installed_desktop_files.insert(desktop_file.to_owned());
        Rc::new(RefCell::new(Self {
            owner: owner.map(str::to_owned),
            owner_responses: VecDeque::new(),
            installed_desktop_files,
            checked_desktop_ids: Vec::new(),
            ops: Vec::new(),
            closed: false,
            emit_gates: VecDeque::new(),
            emit_started: VecDeque::new(),
            owner_change_on_next_emit: None,
            in_flight_emits: 0,
            max_concurrent_emits: 0,
            partial_frames: 0,
        }))
    }
}

struct FrameGuard {
    state: Rc<RefCell<AsyncTransportState>>,
    finished: bool,
}

impl Drop for FrameGuard {
    fn drop(&mut self) {
        let mut state = self.state.borrow_mut();
        state.in_flight_emits = state.in_flight_emits.saturating_sub(1);
        if !self.finished {
            state.partial_frames += 1;
        }
    }
}

#[derive(Clone)]
struct FakeAsyncLinuxTransport(Rc<RefCell<AsyncTransportState>>);

impl LinuxLauncherTransport for FakeAsyncLinuxTransport {
    fn desktop_file_installed(&self, desktop_id: &str) -> bool {
        let mut state = self.0.borrow_mut();
        state.checked_desktop_ids.push(desktop_id.to_owned());
        let filename = format!("{desktop_id}.desktop");
        state.installed_desktop_files.contains(&filename)
    }

    async fn launcher_owner(&mut self) -> Result<Option<String>, DockTaskbarFailure> {
        let mut state = self.0.borrow_mut();
        if let Some(scripted) = state.owner_responses.pop_front() {
            return scripted;
        }
        Ok(state.owner.clone())
    }

    async fn emit_update(
        &mut self,
        owner: &str,
        message: &LauncherEntryMessage,
    ) -> Result<(), DockTaskbarFailure> {
        let (gate, started) = {
            let mut state = self.0.borrow_mut();
            assert!(
                !state.closed,
                "must never emit after closing the D-Bus connection"
            );
            state.in_flight_emits += 1;
            state.max_concurrent_emits = state.max_concurrent_emits.max(state.in_flight_emits);
            if let Some(next_owner) = state.owner_change_on_next_emit.take() {
                state.owner = next_owner;
            }
            (state.emit_gates.pop_front(), state.emit_started.pop_front())
        };

        let mut guard = FrameGuard {
            state: self.0.clone(),
            finished: false,
        };
        if let Some(started) = started {
            let _ = started.send(());
        }
        let outcome = if let Some(gate) = gate {
            gate.await.unwrap_or(Ok(()))
        } else {
            Ok(())
        };
        guard.finished = true;
        drop(guard);

        outcome?;
        self.0.borrow_mut().ops.push(AsyncLinuxOp::Emit {
            owner: owner.to_owned(),
            message: message.clone(),
        });
        Ok(())
    }

    async fn close(&mut self) -> Result<(), DockTaskbarFailure> {
        let mut state = self.0.borrow_mut();
        assert_eq!(
            state.in_flight_emits, 0,
            "close must wait until any in-flight emit completes"
        );
        state.closed = true;
        state.ops.push(AsyncLinuxOp::Close);
        Ok(())
    }
}

#[gpui::test]
fn linux_product_identifier_ending_in_desktop_is_preserved_in_lookup_and_uri(
    cx: &mut TestAppContext,
) {
    // Pure message builder preserves `.desktop` in the product identifier and appends `.desktop` once.
    let msg = build_launcher_entry_message("org.example.desktop", 5, TaskbarProgress::Normal(50))
        .unwrap();
    assert_eq!(msg.app_uri, "application://org.example.desktop.desktop");

    // Through the production async adapter: a stray `org.example.desktop` file must NOT match
    // product identifier `org.example.desktop`; only `org.example.desktop.desktop` matches.
    let state = AsyncTransportState::new("org.example.desktop", Some(":1.10"));
    let adapter = Rc::new(AsyncLinuxDockAdapter::new(
        "org.example.desktop",
        FakeAsyncLinuxTransport(state.clone()),
    ));

    let missing = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.set_badge(5).await
    });
    cx.run_until_parked();
    assert_eq!(
        missing.now_or_never(),
        Some(DockTaskbarResult::Unavailable(
            DockTaskbarUnavailable::MissingDesktopFile
        )),
        "stray file at truncated name org.example.desktop must not satisfy org.example.desktop"
    );
    assert_eq!(
        state.borrow().checked_desktop_ids,
        vec!["org.example.desktop".to_owned()],
        "lookup must receive the product identifier unchanged without stripping .desktop"
    );
    assert!(state.borrow().ops.is_empty());

    // Installing `org.example.desktop.desktop` succeeds and emits the unchanged URI.
    state
        .borrow_mut()
        .installed_desktop_files
        .insert("org.example.desktop.desktop".to_owned());
    let ok = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.set_badge(5).await
    });
    cx.run_until_parked();
    assert_eq!(ok.now_or_never(), Some(DockTaskbarResult::Submitted));

    let ops = &state.borrow().ops;
    assert_eq!(ops.len(), 1);
    match &ops[0] {
        AsyncLinuxOp::Emit { owner, message } => {
            assert_eq!(owner, ":1.10");
            assert_eq!(message.app_uri, "application://org.example.desktop.desktop");
            assert_eq!(message.properties.count, 5);
        }
        AsyncLinuxOp::Close => panic!("expected Emit, got Close"),
    }
}

#[gpui::test]
fn linux_async_owner_loss_between_validation_and_send_replays_to_replacement(
    cx: &mut TestAppContext,
) {
    let state = AsyncTransportState::new("org.riso.mail.desktop", Some(":1.10"));
    let adapter = Rc::new(AsyncLinuxDockAdapter::new(
        "org.riso.mail",
        FakeAsyncLinuxTransport(state.clone()),
    ));

    // Case 1: owner switches from :1.10 to :1.20 between validation and send completing.
    // The replacement launcher (:1.20) must receive the replay before the write succeeds.
    state.borrow_mut().owner_change_on_next_emit = Some(Some(":1.20".to_owned()));
    let task = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.set_badge(42).await
    });
    cx.run_until_parked();
    assert_eq!(task.now_or_never(), Some(DockTaskbarResult::Submitted));

    {
        let ops = &state.borrow().ops;
        assert_eq!(
            ops.len(),
            2,
            "owner change during send must emit to original owner then replay to replacement"
        );
        match (&ops[0], &ops[1]) {
            (
                AsyncLinuxOp::Emit {
                    owner: first_owner,
                    message: first_msg,
                },
                AsyncLinuxOp::Emit {
                    owner: second_owner,
                    message: second_msg,
                },
            ) => {
                assert_eq!(first_owner, ":1.10");
                assert_eq!(first_msg.properties.count, 42);
                assert_eq!(second_owner, ":1.20");
                assert_eq!(second_msg.properties.count, 42);
                assert!(second_msg.properties.count_visible);
            }
            _ => panic!("expected two Emit ops"),
        }
    }

    // Case 2: owner disappears completely (None) between validation and send for count=99.
    // The unconfirmed write must fail with Unavailable(NoLauncher) and keep last working state (42);
    // when a replacement launcher (:1.30) later appears, it receives the replay of 42.
    state.borrow_mut().ops.clear();
    state.borrow_mut().owner_change_on_next_emit = Some(None);
    let lost_write = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.set_badge(99).await
    });
    cx.run_until_parked();
    assert_eq!(
        lost_write.now_or_never(),
        Some(DockTaskbarResult::Unavailable(
            DockTaskbarUnavailable::NoLauncher
        )),
        "owner loss between validation and send must not commit an unconfirmed write"
    );

    state.borrow_mut().ops.clear();
    state.borrow_mut().owner = Some(":1.30".to_owned());
    let replay = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.on_launcher_owner_changed().await
    });
    cx.run_until_parked();
    assert_eq!(replay.now_or_never(), Some(DockTaskbarResult::Submitted));

    let ops = &state.borrow().ops;
    assert_eq!(ops.len(), 1);
    match &ops[0] {
        AsyncLinuxOp::Emit { owner, message } => {
            assert_eq!(owner, ":1.30");
            assert_eq!(
                message.properties.count, 42,
                "replacement launcher must receive replay of last confirmed count (42), not unconfirmed 99"
            );
            assert!(message.properties.count_visible);
        }
        AsyncLinuxOp::Close => panic!("expected replay Emit to :1.30"),
    }
}

#[gpui::test]
fn linux_async_ordered_writes_serialize_through_production_state_machine(cx: &mut TestAppContext) {
    let state = AsyncTransportState::new("org.riso.mail.desktop", Some(":1.10"));
    let (gate_tx_1, gate_rx_1) = oneshot::channel();
    let (gate_tx_2, gate_rx_2) = oneshot::channel();
    let (started_tx_1, started_rx_1) = oneshot::channel();
    {
        let mut s = state.borrow_mut();
        s.emit_gates.push_back(gate_rx_1);
        s.emit_gates.push_back(gate_rx_2);
        s.emit_started.push_back(started_tx_1);
    }

    let adapter = Rc::new(AsyncLinuxDockAdapter::new(
        "org.riso.mail",
        FakeAsyncLinuxTransport(state.clone()),
    ));

    let t1 = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.set_badge(1).await
    });
    let t2 = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.set_badge(120).await
    });
    let t3 = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.set_progress(TaskbarProgress::Normal(25)).await
    });
    let t4 = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.set_progress(TaskbarProgress::Normal(80)).await
    });

    cx.run_until_parked();
    assert!(
        started_rx_1.now_or_never().is_some(),
        "first write must enter emit_update"
    );
    assert_eq!(
        state.borrow().in_flight_emits,
        1,
        "only one write may be on the wire at a time"
    );
    assert!(!t1.is_ready() && !t2.is_ready() && !t3.is_ready() && !t4.is_ready());

    gate_tx_1.send(Ok(())).unwrap();
    cx.run_until_parked();
    assert_eq!(t1.now_or_never(), Some(DockTaskbarResult::Submitted));
    assert!(!t2.is_ready());

    gate_tx_2.send(Ok(())).unwrap();
    cx.run_until_parked();
    assert_eq!(t2.now_or_never(), Some(DockTaskbarResult::Submitted));
    assert_eq!(t3.now_or_never(), Some(DockTaskbarResult::Submitted));
    assert_eq!(t4.now_or_never(), Some(DockTaskbarResult::Submitted));

    assert_eq!(
        state.borrow().max_concurrent_emits,
        1,
        "production async state machine must never interleave concurrent emits"
    );
    assert_eq!(state.borrow().partial_frames, 0);

    let snapshots: Vec<(i64, bool, f64, bool)> = state
        .borrow()
        .ops
        .iter()
        .map(|op| match op {
            AsyncLinuxOp::Emit { message, .. } => (
                message.properties.count,
                message.properties.count_visible,
                message.properties.progress,
                message.properties.progress_visible,
            ),
            AsyncLinuxOp::Close => panic!("unexpected Close"),
        })
        .collect();
    assert_eq!(
        snapshots,
        vec![
            (1, true, 0.0, false),
            (120, true, 0.0, false),
            (120, true, 0.25, true),
            (120, true, 0.80, true),
        ],
        "writes must complete in strict submission order with combined state"
    );
}

#[gpui::test]
fn linux_async_quit_during_in_flight_update_finishes_write_then_clears_and_closes(
    cx: &mut TestAppContext,
) {
    let state = AsyncTransportState::new("org.riso.mail.desktop", Some(":1.10"));
    let (gate_tx, gate_rx) = oneshot::channel();
    let (started_tx, started_rx) = oneshot::channel();
    {
        let mut s = state.borrow_mut();
        s.emit_gates.push_back(gate_rx);
        s.emit_started.push_back(started_tx);
    }

    let adapter = Rc::new(AsyncLinuxDockAdapter::new(
        "org.riso.mail",
        FakeAsyncLinuxTransport(state.clone()),
    ));

    // Start an update and pause it mid-frame inside emit_update.
    let in_flight = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.set_badge(42).await
    });
    cx.run_until_parked();
    assert!(
        started_rx.now_or_never().is_some(),
        "in-flight write must have entered emit_update"
    );
    assert_eq!(state.borrow().in_flight_emits, 1);

    // Queue a second write behind the in-flight frame, then start quit before either finishes.
    let queued_before_quit = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.set_badge(99).await
    });
    cx.run_until_parked();

    adapter.start_quit();
    let quit = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.quit_clear_and_close().await
    });
    let after_quit = cx.spawn({
        let adapter = adapter.clone();
        async move |_| adapter.set_progress(TaskbarProgress::Normal(10)).await
    });
    cx.run_until_parked();

    // Post-quit write is refused immediately, while quit waits for the in-flight frame to finish.
    assert_eq!(
        after_quit.now_or_never(),
        Some(DockTaskbarResult::Unavailable(
            DockTaskbarUnavailable::ShuttingDown
        ))
    );
    assert!(
        !quit.is_ready(),
        "quit must wait for the in-flight write to reach its frame boundary before clearing"
    );
    assert!(!state.borrow().closed);
    assert_eq!(
        state.borrow().partial_frames,
        0,
        "in-flight write must not be cancelled mid-frame"
    );

    // Let the in-flight frame finish cleanly: then clear runs, then close runs.
    gate_tx.send(Ok(())).unwrap();
    cx.run_until_parked();

    assert_eq!(in_flight.now_or_never(), Some(DockTaskbarResult::Submitted));
    assert_eq!(
        queued_before_quit.now_or_never(),
        Some(DockTaskbarResult::Unavailable(
            DockTaskbarUnavailable::ShuttingDown
        )),
        "writes queued behind an in-flight update must be refused once quit starts"
    );
    assert_eq!(quit.now_or_never(), Some(DockTaskbarResult::Submitted));

    let s = state.borrow();
    assert_eq!(
        s.partial_frames, 0,
        "no D-Bus frame may be cut in half during quit"
    );
    assert!(s.closed);
    assert_eq!(
        s.ops.len(),
        3,
        "expected exact sequence: in-flight write, clear, close"
    );
    match (&s.ops[0], &s.ops[1], &s.ops[2]) {
        (
            AsyncLinuxOp::Emit {
                owner: write_owner,
                message: write_msg,
            },
            AsyncLinuxOp::Emit {
                owner: clear_owner,
                message: clear_msg,
            },
            AsyncLinuxOp::Close,
        ) => {
            assert_eq!(write_owner, ":1.10");
            assert_eq!(write_msg.properties.count, 42);
            assert!(write_msg.properties.count_visible);
            assert_eq!(clear_owner, ":1.10");
            assert_eq!(
                clear_msg.properties,
                LauncherEntryProperties {
                    count: 0,
                    count_visible: false,
                    progress: 0.0,
                    progress_visible: false,
                }
            );
        }
        _ => panic!("expected [Emit(write), Emit(clear), Close]"),
    }
}
