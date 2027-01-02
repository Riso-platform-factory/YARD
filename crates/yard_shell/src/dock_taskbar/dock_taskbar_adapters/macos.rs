use super::super::{
    DockTaskbarFailure, DockTaskbarResult, DockTaskbarResult as ResultCode, DockTaskbarUnavailable,
    TaskbarProgress,
};
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MacTileColors {
    pub track: [u8; 4],
    pub accent: [u8; 4],
    pub warning: [u8; 4],
    pub error: [u8; 4],
}

pub fn resolve_tile_colors(
    cx: &gpui::App,
    system_high_contrast: bool,
    system_contrast: MacTileColors,
) -> MacTileColors {
    use super::rgba_bytes;
    use yard_ui::{TextColor, color};
    if system_high_contrast || yard_ui::high_contrast(cx) {
        return system_contrast;
    }
    let Some(track) = color("element_background", cx) else {
        return system_contrast;
    };
    MacTileColors {
        track: rgba_bytes(track),
        accent: color("text_accent", cx).map_or(system_contrast.accent, rgba_bytes),
        warning: rgba_bytes(TextColor::Warning.hsla(cx)),
        error: rgba_bytes(TextColor::Error.hsla(cx)),
    }
}

pub fn format_badge_label(count: u32) -> Option<String> {
    super::badge_label(count)
}

pub trait MacDockTileApi {
    fn has_dock_tile(&self) -> bool;
    fn set_badge_label(&mut self, label: Option<&str>) -> Result<(), DockTaskbarFailure>;
    fn install_progress_view(&mut self) -> Result<(), DockTaskbarFailure>;
    fn restore_default_view(&mut self) -> Result<(), DockTaskbarFailure>;
    fn draw_progress(
        &mut self,
        progress: TaskbarProgress,
        phase: f32,
        reduced_motion: bool,
    ) -> Result<(), DockTaskbarFailure>;
}

pub struct MacDockAdapter<T> {
    tile: T,
    progress: TaskbarProgress,
    reduced_motion: bool,
    phase: f32,
}

impl<T: MacDockTileApi> MacDockAdapter<T> {
    pub fn new(tile: T) -> Self {
        Self {
            tile,
            progress: TaskbarProgress::None,
            reduced_motion: false,
            phase: 0.0,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn tile(&self) -> &T {
        &self.tile
    }

    pub fn tile_mut(&mut self) -> &mut T {
        &mut self.tile
    }

    pub fn set_badge(&mut self, count: u32) -> ResultCode {
        if !self.tile.has_dock_tile() {
            return ResultCode::Unavailable(DockTaskbarUnavailable::NoSurface);
        }
        self.tile
            .set_badge_label(format_badge_label(count).as_deref())
            .into()
    }

    pub fn set_progress(&mut self, progress: TaskbarProgress, reduced_motion: bool) -> ResultCode {
        if !progress.is_valid() {
            return ResultCode::InvalidProgress;
        }
        if !self.tile.has_dock_tile() {
            return ResultCode::Unavailable(DockTaskbarUnavailable::NoSurface);
        }
        let result = self.update_tile(progress, reduced_motion);
        if result.is_ok() {
            self.progress = progress;
            self.reduced_motion = reduced_motion;
            self.phase = 0.0;
        }
        result.into()
    }

    fn update_tile(
        &mut self,
        progress: TaskbarProgress,
        reduced_motion: bool,
    ) -> Result<(), DockTaskbarFailure> {
        let has_view = self.progress != TaskbarProgress::None;
        if progress == TaskbarProgress::None {
            return if has_view {
                self.tile.restore_default_view()
            } else {
                Ok(())
            };
        }
        if !has_view {
            self.tile.install_progress_view()?;
        }
        let result = self.tile.draw_progress(progress, 0.0, reduced_motion);
        if result.is_err() && !has_view && self.tile.restore_default_view().is_err() {
            log::warn!("could not restore default Dock tile view");
        }
        result
    }

    pub fn is_animating(&self) -> bool {
        self.progress == TaskbarProgress::Indeterminate && !self.reduced_motion
    }

    pub fn set_reduced_motion(&mut self, reduced_motion: bool) {
        if self.reduced_motion != reduced_motion {
            self.reduced_motion = reduced_motion;
            if self.progress == TaskbarProgress::Indeterminate && reduced_motion {
                let _redrawn = self.redraw(0.0);
            }
        }
    }

    pub fn tick_animation(&mut self, elapsed: Duration, reduced_motion: bool) -> bool {
        self.set_reduced_motion(reduced_motion);
        if !self.is_animating() {
            return false;
        }
        self.phase = (self.phase + elapsed.as_secs_f32() / 1.4).fract();
        self.redraw(self.phase)
    }

    fn redraw(&mut self, phase: f32) -> bool {
        tracing::trace!("redrawing Dock progress");
        self.tile
            .draw_progress(self.progress, phase, self.reduced_motion)
            .is_ok()
    }

    pub fn clear(&mut self) -> ResultCode {
        let progress = self.set_progress(TaskbarProgress::None, self.reduced_motion);
        let badge = self.set_badge(0);
        if progress == ResultCode::Submitted {
            badge
        } else {
            progress
        }
    }
}

pub type MacAttentionRequestId = isize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MacAttentionType {
    Informational,
}

pub trait MacAttentionApi {
    fn has_dock_tile(&self) -> bool;
    fn request_user_attention(
        &mut self,
        kind: MacAttentionType,
    ) -> Result<MacAttentionRequestId, DockTaskbarFailure>;
    fn cancel_user_attention_request(
        &mut self,
        request_id: MacAttentionRequestId,
    ) -> Result<(), DockTaskbarFailure>;
}

pub struct MacAttentionAdapter<T> {
    api: T,
    active: Option<MacAttentionRequestId>,
}

impl<T: MacAttentionApi> MacAttentionAdapter<T> {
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
    pub fn active_request_id(&self) -> Option<MacAttentionRequestId> {
        self.active
    }

    pub fn request(&mut self) -> Result<MacAttentionRequestId, DockTaskbarResult> {
        if let Some(id) = self.active {
            return Ok(id);
        }
        if !self.api.has_dock_tile() {
            return Err(DockTaskbarResult::Unavailable(
                DockTaskbarUnavailable::NoSurface,
            ));
        }
        let id = self
            .api
            .request_user_attention(MacAttentionType::Informational)
            .map_err(DockTaskbarResult::Failed)?;
        self.active = Some(id);
        Ok(id)
    }

    pub fn cancel(&mut self, id: MacAttentionRequestId) -> DockTaskbarResult {
        if self.active != Some(id) {
            return DockTaskbarResult::Submitted;
        }
        let result = self.api.cancel_user_attention_request(id).into();
        if result == DockTaskbarResult::Submitted {
            self.active = None;
        }
        result
    }

    pub fn clear(&mut self) -> DockTaskbarResult {
        self.active
            .map_or(DockTaskbarResult::Submitted, |id| self.cancel(id))
    }
}
