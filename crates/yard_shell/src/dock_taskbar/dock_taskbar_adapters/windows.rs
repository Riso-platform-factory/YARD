use super::super::{
    Diagnostics, DockTaskbarFailure, DockTaskbarResult, DockTaskbarUnavailable, TaskbarProgress,
};
use DockTaskbarResult::{InvalidProgress, Submitted, Unavailable};
use DockTaskbarUnavailable::NoSurface;
use std::{collections::HashSet, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WinEarlyMessageDelivery {
    Sent,
    Posted { removed: bool },
}

#[cfg(any(test, feature = "test-support"))]
impl WinEarlyMessageDelivery {
    fn is_delivered(self) -> bool {
        matches!(self, Self::Sent | Self::Posted { removed: true })
    }
}

pub fn resolve_overlay_colors(
    cx: &gpui::App,
    high_contrast: bool,
    system_contrast: ([u8; 4], [u8; 4]),
) -> ([u8; 4], [u8; 4]) {
    if high_contrast || yard_ui::high_contrast(cx) {
        return system_contrast;
    }
    let foreground = yard_ui::color("text", cx).map_or(system_contrast.0, super::rgba_bytes);
    let background =
        yard_ui::color("element_background", cx).map_or(system_contrast.1, super::rgba_bytes);
    (foreground, background)
}

pub type WinHwnd = u64;
pub type WinIconHandle = u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WinTaskbarProgressState {
    NoProgress,
    Indeterminate,
    Normal,
    Error,
    Paused,
}

pub fn map_progress(
    progress: TaskbarProgress,
) -> Option<(WinTaskbarProgressState, Option<(u64, u64)>)> {
    use WinTaskbarProgressState as State;
    if !progress.is_valid() {
        return None;
    }
    Some(match progress {
        TaskbarProgress::None => (State::NoProgress, None),
        TaskbarProgress::Indeterminate => (State::Indeterminate, None),
        TaskbarProgress::Normal(percent) => (State::Normal, Some((percent.into(), 100))),
        TaskbarProgress::Error(percent) => (State::Error, Some((percent.into(), 100))),
        TaskbarProgress::Paused(percent) => (State::Paused, Some((percent.into(), 100))),
    })
}

#[derive(PartialEq, Eq)]
pub struct OverlayBitmap {
    pub width: u32,
    pub height: u32,
    /// Top-down RGBA pixels.
    pub pixels: Vec<u8>,
    pub label: String,
}

impl std::fmt::Debug for OverlayBitmap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OverlayBitmap { .. }")
    }
}

pub fn format_overlay_label(count: u32) -> Option<String> {
    super::badge_label(count)
}

const DIGITS: [[u8; 5]; 11] = [
    [0b111, 0b101, 0b101, 0b101, 0b111],
    [0b010, 0b110, 0b010, 0b010, 0b111],
    [0b111, 0b001, 0b111, 0b100, 0b111],
    [0b111, 0b001, 0b111, 0b001, 0b111],
    [0b101, 0b101, 0b111, 0b001, 0b001],
    [0b111, 0b100, 0b111, 0b001, 0b111],
    [0b111, 0b100, 0b111, 0b101, 0b111],
    [0b111, 0b001, 0b010, 0b010, 0b010],
    [0b111, 0b101, 0b111, 0b101, 0b111],
    [0b111, 0b101, 0b111, 0b001, 0b111],
    [0b000, 0b010, 0b111, 0b010, 0b000],
];

#[cfg(any(test, feature = "test-support"))]
pub fn rasterize_overlay_badge(count: u32, dpi: u32, high_contrast: bool) -> Option<OverlayBitmap> {
    let (foreground, background) = fixture_overlay_colors(high_contrast);
    rasterize_overlay_badge_with_colors(count, dpi, foreground, background)
}

fn fixture_overlay_colors(high_contrast: bool) -> ([u8; 4], [u8; 4]) {
    let background = if high_contrast {
        [0, 0, 0, 255]
    } else {
        [166, 29, 57, 255]
    };
    ([255, 255, 255, 255], background)
}

pub fn rasterize_overlay_badge_with_colors(
    count: u32,
    dpi: u32,
    foreground: [u8; 4],
    background: [u8; 4],
) -> Option<OverlayBitmap> {
    let label = format_overlay_label(count)?;
    let size = (dpi.clamp(96, 768) + 3) / 6;
    let mut pixels = vec![0; (size * size * 4) as usize];
    let scale = if label.len() == 3 { 1 } else { 2 };
    let width = (4 * label.len() - 1) * scale;
    let start_x = (16 - width) / 2;
    let start_y = (16 - 5 * scale) / 2;
    let glyphs = label
        .bytes()
        .map(|byte| {
            if byte == b'+' {
                10
            } else {
                (byte - b'0') as usize
            }
        })
        .collect::<Vec<_>>();

    for (index, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let x = (index % size as usize) * 16 / size as usize;
        let y = (index / size as usize) * 16 / size as usize;
        if !(2..14).contains(&y) || ((y == 2 || y == 13) && !(2..14).contains(&x)) {
            continue;
        }
        pixel.copy_from_slice(&background);
        if (start_x..start_x + width).contains(&x) && (start_y..start_y + 5 * scale).contains(&y) {
            let column = (x - start_x) / scale;
            let row = (y - start_y) / scale;
            let bit = 0b1000 >> (column % 4 + 1);
            if DIGITS[glyphs[column / 4]][row] & bit != 0 {
                pixel.copy_from_slice(&foreground);
            }
        }
    }
    Some(OverlayBitmap {
        width: size,
        height: size,
        pixels,
        label,
    })
}

pub trait WinTaskbarApi {
    fn set_progress_state(
        &mut self,
        hwnd: WinHwnd,
        state: WinTaskbarProgressState,
    ) -> Result<(), DockTaskbarFailure>;
    fn set_progress_value(
        &mut self,
        hwnd: WinHwnd,
        completed: u64,
        total: u64,
    ) -> Result<(), DockTaskbarFailure>;
    fn create_overlay_icon(
        &mut self,
        bitmap: &OverlayBitmap,
    ) -> Result<WinIconHandle, DockTaskbarFailure>;
    fn set_overlay_icon(
        &mut self,
        hwnd: WinHwnd,
        icon: Option<WinIconHandle>,
        description: &str,
    ) -> Result<(), DockTaskbarFailure>;
    fn destroy_icon(&mut self, icon: WinIconHandle);
    fn is_window_alive(&self, hwnd: WinHwnd) -> bool;

    fn is_window_eligible(&self, _: WinHwnd) -> bool {
        true
    }

    fn overlay_colors(&self, high_contrast: bool) -> ([u8; 4], [u8; 4]) {
        fixture_overlay_colors(high_contrast)
    }

    fn repair_failed(&self, _: DockTaskbarFailure) {}
}

#[derive(Clone, Copy)]
struct Target {
    hwnd: WinHwnd,
    dpi: u32,
    high_contrast: bool,
    ready: bool,
}

pub struct WinTaskbarAdapter<T> {
    api: T,
    diagnostics: Arc<Diagnostics>,
    early_ready: HashSet<WinHwnd>,
    windows: Vec<Target>,
    active: Option<WinHwnd>,
    badge: u32,
    progress: TaskbarProgress,
    repair_badge: bool,
    repair_progress: bool,
}

impl<T: WinTaskbarApi> WinTaskbarAdapter<T> {
    #[cfg(any(test, feature = "test-support"))]
    pub fn new(api: T) -> Self {
        Self::with_diagnostics(api, Arc::default())
    }

    fn with_diagnostics(api: T, diagnostics: Arc<Diagnostics>) -> Self {
        Self {
            api,
            diagnostics,
            early_ready: HashSet::new(),
            windows: Vec::new(),
            active: None,
            badge: 0,
            progress: TaskbarProgress::None,
            repair_badge: false,
            repair_progress: false,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn api(&self) -> &T {
        &self.api
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn api_mut(&mut self) -> &mut T {
        &mut self.api
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn active_window(&self) -> Option<WinHwnd> {
        self.active
    }

    pub fn register_window(&mut self, hwnd: WinHwnd, dpi: u32, high_contrast: bool) {
        if self.update_registration(hwnd, dpi, high_contrast).is_err() {
            log::warn!("could not update taskbar window registration");
        }
    }

    fn update_registration(
        &mut self,
        hwnd: WinHwnd,
        dpi: u32,
        high_contrast: bool,
    ) -> Result<(), DockTaskbarFailure> {
        if let Some(target) = self.windows.iter_mut().find(|target| target.hwnd == hwnd) {
            target.dpi = dpi;
            target.high_contrast = high_contrast;
            return Ok(());
        }
        let ready = self.early_ready.remove(&hwnd);
        self.windows.push(Target {
            hwnd,
            dpi,
            high_contrast,
            ready,
        });
        if ready {
            self.refresh_target(false)?;
        }
        Ok(())
    }

    pub fn on_taskbar_button_created(&mut self, hwnd: WinHwnd) {
        if self.taskbar_button_created(hwnd).is_err() {
            log::warn!("could not handle taskbar button creation");
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn on_early_taskbar_button_message(
        &mut self,
        hwnd: WinHwnd,
        delivery: WinEarlyMessageDelivery,
    ) {
        if self.early_taskbar_button_message(hwnd, delivery).is_err() {
            log::warn!("could not handle early taskbar button message");
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    fn early_taskbar_button_message(
        &mut self,
        hwnd: WinHwnd,
        delivery: WinEarlyMessageDelivery,
    ) -> Result<(), DockTaskbarFailure> {
        if delivery.is_delivered() {
            self.taskbar_button_created(hwnd)?;
        }
        Ok(())
    }

    fn taskbar_button_created(&mut self, hwnd: WinHwnd) -> Result<(), DockTaskbarFailure> {
        if let Some(target) = self.windows.iter_mut().find(|target| target.hwnd == hwnd) {
            target.ready = true;
        } else {
            self.early_ready.insert(hwnd);
            return Ok(());
        }
        self.refresh_target(self.active == Some(hwnd)).map(|_| ())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn on_taskbar_button_lost(&mut self, hwnd: WinHwnd) {
        if self.taskbar_button_lost(hwnd).is_err() {
            log::warn!("could not handle taskbar button loss");
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    fn taskbar_button_lost(&mut self, hwnd: WinHwnd) -> Result<(), DockTaskbarFailure> {
        self.early_ready.remove(&hwnd);
        if let Some(target) = self.windows.iter_mut().find(|target| target.hwnd == hwnd) {
            target.ready = false;
        }
        self.refresh_target(false).map(|_| ())
    }

    pub fn on_taskbar_disappeared(&mut self) {
        self.early_ready.clear();
        for target in &mut self.windows {
            target.ready = false;
        }
        self.active = None;
    }

    pub fn on_window_destroyed(&mut self, hwnd: WinHwnd) {
        if self.window_destroyed(hwnd).is_err() {
            log::warn!("could not handle taskbar window destruction");
        }
    }

    fn window_destroyed(&mut self, hwnd: WinHwnd) -> Result<(), DockTaskbarFailure> {
        self.early_ready.remove(&hwnd);
        self.windows.retain(|window| window.hwnd != hwnd);
        self.refresh_target(false).map(|_| ())
    }

    fn refresh_target(&mut self, replay: bool) -> Result<Option<Target>, DockTaskbarFailure> {
        for target in &mut self.windows {
            if target.ready
                && (!self.api.is_window_alive(target.hwnd)
                    || !self.api.is_window_eligible(target.hwnd))
            {
                target.ready = false;
            }
        }
        let previous = self.active;
        let target = self
            .windows
            .iter()
            .copied()
            .filter(|target| target.ready)
            .min_by_key(|target| Some(target.hwnd) != previous);
        self.active = target.map(|target| target.hwnd);
        if let Some(target) = target {
            self.replay(target, replay || self.active != previous)?;
        }
        Ok(target)
    }

    pub fn set_badge(&mut self, count: u32) -> DockTaskbarResult {
        let target = match self.refresh_target(false) {
            Ok(Some(target)) => target,
            Ok(None) => return Unavailable(NoSurface),
            Err(failure) => return DockTaskbarResult::Failed(failure),
        };
        if let Err(failure) = self.apply_badge(target, count) {
            return DockTaskbarResult::Failed(failure);
        }
        self.badge = count;
        Submitted
    }

    pub fn set_progress(&mut self, progress: TaskbarProgress) -> DockTaskbarResult {
        if !progress.is_valid() {
            return InvalidProgress;
        }
        let target = match self.refresh_target(false) {
            Ok(Some(target)) => target,
            Ok(None) => return Unavailable(NoSurface),
            Err(failure) => return DockTaskbarResult::Failed(failure),
        };
        if let Err(failure) = self.apply_progress(target, progress) {
            if self.apply_progress(target, self.progress).is_err() {
                self.repair_progress = true;
                self.report_progress_repair_failure();
            }
            return DockTaskbarResult::Failed(failure);
        }
        self.progress = progress;
        Submitted
    }

    fn report_progress_repair_failure(&self) {
        let failure = DockTaskbarFailure::Progress;
        self.api.repair_failed(failure);
        self.diagnostics
            .failure_with_reason(failure, "progress-repair");
    }

    fn apply_badge(&mut self, target: Target, count: u32) -> Result<(), DockTaskbarFailure> {
        let (foreground, background) = self.api.overlay_colors(target.high_contrast);
        let Some(bitmap) =
            rasterize_overlay_badge_with_colors(count, target.dpi, foreground, background)
        else {
            return self.api.set_overlay_icon(target.hwnd, None, "");
        };
        let icon = self.api.create_overlay_icon(&bitmap)?;
        let result = self
            .api
            .set_overlay_icon(target.hwnd, Some(icon), &bitmap.label);
        self.api.destroy_icon(icon);
        result
    }

    fn apply_progress(
        &mut self,
        target: Target,
        progress: TaskbarProgress,
    ) -> Result<(), DockTaskbarFailure> {
        let (state, value) = map_progress(progress).ok_or(DockTaskbarFailure::Progress)?;
        if let Some((completed, total)) = value {
            self.api.set_progress_value(target.hwnd, completed, total)?;
        }
        self.api.set_progress_state(target.hwnd, state)
    }

    fn replay(&mut self, target: Target, restore: bool) -> Result<(), DockTaskbarFailure> {
        let badge = if self.repair_badge || (restore && self.badge != 0) {
            let result = self.apply_badge(target, self.badge);
            self.repair_badge = result.is_err();
            result
        } else {
            Ok(())
        };
        let progress =
            if self.repair_progress || (restore && self.progress != TaskbarProgress::None) {
                let result = self.apply_progress(target, self.progress);
                self.repair_progress = result.is_err();
                result
            } else {
                Ok(())
            };
        badge.and(progress)
    }

    pub fn clear(&mut self) -> DockTaskbarResult {
        let result = if let Some(target) = self.windows.iter().copied().find(|target| {
            Some(target.hwnd) == self.active
                && target.ready
                && self.api.is_window_alive(target.hwnd)
                && self.api.is_window_eligible(target.hwnd)
        }) {
            let badge = self.apply_badge(target, 0);
            let progress = self.apply_progress(target, TaskbarProgress::None);
            badge.and(progress)
        } else {
            Ok(())
        };
        self.badge = 0;
        self.progress = TaskbarProgress::None;
        self.repair_badge = false;
        self.repair_progress = false;
        result.into()
    }
}

#[cfg(windows)]
pub(in crate::dock_taskbar) mod native;

#[cfg(all(windows, any(test, feature = "test-support")))]
pub use native::probe_early_taskbar_button_message;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WinFlashFlags(pub u32);

pub const WIN_FLASHW_STOP: WinFlashFlags = WinFlashFlags(0);
#[cfg(any(test, feature = "test-support"))]
pub const WIN_FLASHW_CAPTION: WinFlashFlags = WinFlashFlags(1);
pub const WIN_FLASHW_TRAY: WinFlashFlags = WinFlashFlags(2);
#[cfg(any(test, feature = "test-support"))]
pub const WIN_FLASHW_ALL: WinFlashFlags = WinFlashFlags(3);
#[cfg(any(test, feature = "test-support"))]
pub const WIN_FLASHW_TIMER: WinFlashFlags = WinFlashFlags(4);
#[cfg(any(test, feature = "test-support"))]
pub const WIN_FLASHW_TIMERNOFG: WinFlashFlags = WinFlashFlags(12);

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct WinFlashInfo {
    pub hwnd: WinHwnd,
    pub flags: WinFlashFlags,
    pub count: u32,
    pub timeout_ms: u32,
}

impl std::fmt::Debug for WinFlashInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WinFlashInfo { .. }")
    }
}

pub trait WinAttentionApi {
    fn is_window_alive(&self, hwnd: WinHwnd) -> bool;
    fn flash_window_ex(&mut self, info: WinFlashInfo) -> Result<bool, DockTaskbarFailure>;
}

pub struct WinAttentionAdapter<T> {
    api: T,
    active: Option<WinHwnd>,
}

impl<T: WinAttentionApi> WinAttentionAdapter<T> {
    pub fn new(api: T) -> Self {
        Self { api, active: None }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn api(&self) -> &T {
        &self.api
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn api_mut(&mut self) -> &mut T {
        &mut self.api
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn active_window(&self) -> Option<WinHwnd> {
        self.active
    }

    pub fn request(&mut self, hwnd: WinHwnd) -> DockTaskbarResult {
        if !self.api.is_window_alive(hwnd) {
            return DockTaskbarResult::Unavailable(DockTaskbarUnavailable::NoSurface);
        }
        if self.active.is_some() {
            return DockTaskbarResult::Submitted;
        }
        let result = self.flash(hwnd, WIN_FLASHW_TRAY, 3);
        if result == DockTaskbarResult::Submitted {
            self.active = Some(hwnd);
        }
        result
    }

    pub fn cancel(&mut self, hwnd: WinHwnd) -> DockTaskbarResult {
        if self.active != Some(hwnd) {
            return DockTaskbarResult::Submitted;
        }
        let result = if self.api.is_window_alive(hwnd) {
            self.flash(hwnd, WIN_FLASHW_STOP, 0)
        } else {
            DockTaskbarResult::Submitted
        };
        if result == DockTaskbarResult::Submitted {
            self.active = None;
        }
        result
    }

    pub fn on_window_destroyed(&mut self, hwnd: WinHwnd) {
        if self.active == Some(hwnd) {
            self.active = None;
        }
    }

    pub fn clear(&mut self) -> DockTaskbarResult {
        self.active
            .map_or(DockTaskbarResult::Submitted, |hwnd| self.cancel(hwnd))
    }

    fn flash(&mut self, hwnd: WinHwnd, flags: WinFlashFlags, count: u32) -> DockTaskbarResult {
        self.api
            .flash_window_ex(WinFlashInfo {
                hwnd,
                flags,
                count,
                timeout_ms: 0,
            })
            .map(|_| ())
            .into()
    }
}
