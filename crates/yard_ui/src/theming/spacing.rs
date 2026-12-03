//! Wraps Zed's GPL-3.0-or-later UI spacing scale.

use gpui::{App, Pixels, Rems, Window};
use ui::DynamicSpacing;

/// Spacing steps named for their size at default density and a 16 px UI font.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Space {
    S2,
    S4,
    S6,
    S8,
    S12,
    S16,
    S20,
    S24,
    S32,
    S40,
    S48,
}

impl Space {
    /// Resolves the step at the current UI density.
    pub fn rems(self, cx: &App) -> Rems {
        match self {
            Self::S2 => DynamicSpacing::Base02,
            Self::S4 => DynamicSpacing::Base04,
            Self::S6 => DynamicSpacing::Base06,
            Self::S8 => DynamicSpacing::Base08,
            Self::S12 => DynamicSpacing::Base12,
            Self::S16 => DynamicSpacing::Base16,
            Self::S20 => DynamicSpacing::Base20,
            Self::S24 => DynamicSpacing::Base24,
            Self::S32 => DynamicSpacing::Base32,
            Self::S40 => DynamicSpacing::Base40,
            Self::S48 => DynamicSpacing::Base48,
        }
        .rems(cx)
    }

    /// Resolves the step at the current UI density and window rem size.
    pub fn px(self, window: &Window, cx: &App) -> Pixels {
        self.rems(cx).to_pixels(window.rem_size())
    }
}
