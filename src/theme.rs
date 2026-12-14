//! Semantic cell tones shared with discovery/targets and GPUI theme configuration.

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::gpui::{App, Window};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CellTone {
    #[default]
    Text,
    Muted,
    Green,
    Amber,
}

/// Apply Dark or Light GPUI theme with crisp Windows UI typography and calm rounded geometry.
pub fn apply_gpui_theme(dark: bool, window: Option<&mut Window>, cx: &mut App) {
    let mode = if dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    Theme::change(mode, window, cx);
    Theme::update(cx, |theme| {
        theme.font_family = "Segoe UI".into();
        theme.mono_font_family = "Consolas".into();
    });
}
