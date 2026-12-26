//! Colors for the Windows light and dark settings.

use gpui::{BoxShadow, Hsla, Window, WindowAppearance, point, px, rgb};

/// Fixed only for screenshots with sample data; otherwise the theme follows Windows.
pub static DEMO_DARK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

#[derive(Clone, Copy)]
pub struct Theme {
    pub bg: Hsla,
    pub panel: Hsla,
    pub sel: Hsla,
    pub line: Hsla,
    pub edge: Hsla,
    pub ink: Hsla,
    pub muted: Hsla,
    pub danger: Hsla,
}

impl Theme {
    pub fn of(window: &Window) -> Self {
        let dark = DEMO_DARK.get().copied().unwrap_or(matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ));
        let c = |light: u32, night: u32| rgb(if dark { night } else { light }).into();
        Self {
            bg: c(0xFFFFFF, 0x1E1E1E),
            panel: c(0xF4F4F4, 0x272727),
            sel: c(0xE4E4E4, 0x3A3A3A),
            line: c(0xDADADA, 0x3B3B3B),
            edge: c(0x858585, 0x858585),
            ink: c(0x1A1A1A, 0xF2F2F2),
            muted: c(0x5A5A5A, 0xADADAD),
            danger: c(0xB3261E, 0xFF9B91),
        }
    }

    /// The outline around the control that has the keyboard focus.
    pub fn ring(&self) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: self.ink,
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(1.),
            inset: false,
        }]
    }
}
