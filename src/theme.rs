//! Semantic cell tones shared with discovery/targets and GPUI theme configuration.
//!
//! Palette is derived directly from the procedural app icon in `build.rs`:
//! - Deep navy badge: `#121A2E` → `#1F2E52` (border `#597AA6`)
//! - Backup arrow (Rust orange): `#FA751F`
//! - Restore arrow (Amber gold): `#FAB838`
//! - Drive tray (Cyan/teal): `#12A6DE`
//! - Status LED (Mint): `#A6F5D9`

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::gpui::{rgb, rgba, App, Hsla, Window};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CellTone {
    #[default]
    Text,
    Muted,
    Green,
    Amber,
}

#[inline]
fn hex(value: u32) -> Hsla {
    rgb(value).into()
}

#[inline]
fn hexa(value: u32) -> Hsla {
    rgba(value).into()
}

fn apply_dark_palette(theme: &mut Theme) {
    let c = &mut theme.colors;

    // Surfaces inspired by the icon's deep navy-slate badge (#121A2E -> #1F2E52).
    c.background = hex(0x0E1422);
    c.foreground = hex(0xEBF1FA);
    c.title_bar = hex(0x121A2C);
    c.title_bar_border = hex(0x24314A);
    c.status_bar = hex(0x121A2C);
    c.status_bar_border = hex(0x24314A);
    c.popover = hex(0x131B2D);
    c.popover_foreground = hex(0xEBF1FA);
    c.window_border = hex(0x24314A);

    c.secondary = hex(0x151E32);
    c.secondary_hover = hex(0x1D2942);
    c.secondary_active = hex(0x243352);
    c.secondary_foreground = hex(0xE6EDF7);
    c.button_secondary = c.secondary;
    c.button_secondary_hover = c.secondary_hover;
    c.button_secondary_active = c.secondary_active;
    c.button_secondary_foreground = c.secondary_foreground;

    c.button = hex(0x182339);
    c.button_hover = hex(0x212F4C);
    c.button_active = hex(0x293A5C);
    c.button_foreground = c.foreground;

    c.border = hex(0x23304A);
    c.input = hex(0x2D3D5C);
    c.muted = hex(0x1A243B);
    c.muted_foreground = hex(0x8FA1BC);
    c.accent = hex(0x1B2B47);
    c.accent_foreground = hex(0xF2F7FF);

    // Primary accent: Rust orange from the icon's backup arrow (#FA751F).
    // Dark navy ink on #FA751F keeps contrast at ~6.7:1.
    c.primary = hex(0xFA751F);
    c.primary_hover = hex(0xFB8B42);
    c.primary_active = hex(0xDF6214);
    c.primary_foreground = hex(0x0E1422);
    c.button_primary = c.primary;
    c.button_primary_hover = c.primary_hover;
    c.button_primary_active = c.primary_active;
    c.button_primary_foreground = c.primary_foreground;
    c.caret = hex(0xFB8B42);

    // Secondary cool accent: cyan/teal from the icon's drive tray (#12A6DE).
    c.info = hex(0x29B4E8);
    c.info_hover = hex(0x45C4F5);
    c.info_active = hex(0x1799CB);
    c.info_foreground = hex(0x071B2B);
    c.button_info = c.info;
    c.button_info_hover = c.info_hover;
    c.button_info_active = c.info_active;
    c.button_info_foreground = c.info_foreground;
    c.link = hex(0x45C4F5);
    c.link_hover = hex(0x6AD2FA);
    c.link_active = hex(0x1FA6DB);
    c.progress_bar = hex(0x29B4E8);
    c.ring = hexa(0x29B4E8B3);
    c.drag_border = hex(0x29B4E8);
    c.drop_target = hexa(0x12A6DE33);
    c.selection = hexa(0x12A6DE47);

    // Lists & tables: cool cyan selection tint and subtle slate hover.
    c.list = c.background;
    c.list_even = hexa(0x141D3080);
    c.list_head = c.secondary;
    c.list_hover = hexa(0x29B4E818);
    c.list_active = hexa(0x12A6DE2E);
    c.list_active_border = hexa(0x29B4E88C);
    c.list_highlight_foreground = hex(0x55CCF8);
    c.table = c.background;
    c.table_even = c.list_even;
    c.table_head = c.secondary;
    c.table_head_foreground = c.muted_foreground;
    c.table_hover = c.list_hover;
    c.table_active = c.list_active;
    c.table_active_border = c.list_active_border;
    c.table_row_border = c.border;

    // Segmented tabs & controls.
    c.tab_bar = c.secondary;
    c.tab_bar_segmented = hex(0x0B101C);
    c.tab_active = hex(0x1D2A44);
    c.tab_active_foreground = hex(0xF2F7FF);
    c.tab_foreground = hex(0x93A5C0);
    c.switch = hex(0x2A3955);
    c.switch_thumb = hex(0xF0F5FC);
    c.slider_bar = c.primary;
    c.slider_thumb = hex(0x0E1422);
    c.scrollbar_thumb = hexa(0x3D4F70CC);
    c.scrollbar_thumb_hover = hex(0x526890);

    // Semantic statuses echoing the icon's mint LED (#A6F5D9) & amber arrow (#FAB838).
    c.success = hex(0x34D399);
    c.success_hover = hex(0x4EE0AA);
    c.success_active = hex(0x1CB880);
    c.success_foreground = hex(0x072318);
    c.button_success = c.success;
    c.button_success_hover = c.success_hover;
    c.button_success_active = c.success_active;
    c.button_success_foreground = c.success_foreground;

    c.warning = hex(0xFBBF24);
    c.warning_hover = hex(0xFCCE4D);
    c.warning_active = hex(0xE0A20F);
    c.warning_foreground = hex(0x241704);
    c.button_warning = c.warning;
    c.button_warning_hover = c.warning_hover;
    c.button_warning_active = c.warning_active;
    c.button_warning_foreground = c.warning_foreground;

    c.danger = hex(0xF87171);
    c.danger_hover = hex(0xFA8B8B);
    c.danger_active = hex(0xE25555);
    c.danger_foreground = hex(0x2A0808);
    c.button_danger = c.danger;
    c.button_danger_hover = c.danger_hover;
    c.button_danger_active = c.danger_active;
    c.button_danger_foreground = c.danger_foreground;

    c.cyan = hex(0x29B4E8);
    c.cyan_light = hex(0x7AD9FA);
    c.yellow = hex(0xFBBF24);
    c.yellow_light = hex(0xFDE07C);
    c.green = hex(0x34D399);
    c.green_light = hex(0xA6F5D9);
}

fn apply_light_palette(theme: &mut Theme) {
    let c = &mut theme.colors;

    // Clean cool-slate surfaces inspired by the icon's navy steel border (#597AA6).
    c.background = hex(0xFFFFFF);
    c.foreground = hex(0x141D2E);
    c.title_bar = hex(0xF2F5F9);
    c.title_bar_border = hex(0xDCE3EC);
    c.status_bar = hex(0xF2F5F9);
    c.status_bar_border = hex(0xDCE3EC);
    c.popover = hex(0xFFFFFF);
    c.popover_foreground = hex(0x141D2E);
    c.window_border = hex(0xDCE3EC);

    c.secondary = hex(0xF1F5F9);
    c.secondary_hover = hex(0xE6ECF3);
    c.secondary_active = hex(0xDAE3EE);
    c.secondary_foreground = hex(0x172235);
    c.button_secondary = c.secondary;
    c.button_secondary_hover = c.secondary_hover;
    c.button_secondary_active = c.secondary_active;
    c.button_secondary_foreground = c.secondary_foreground;

    c.button = hex(0xFFFFFF);
    c.button_hover = hex(0xEEF3F8);
    c.button_active = hex(0xE2E9F2);
    c.button_foreground = c.foreground;

    c.border = hex(0xDDE4EE);
    c.input = hex(0xD2DBE6);
    c.muted = hex(0xEEF2F7);
    c.muted_foreground = hex(0x5B6B82);
    c.accent = hex(0xE8F4FA);
    c.accent_foreground = hex(0x0E2A3F);

    // Primary accent: deep Rust orange tuned for 4.7:1 AA contrast with white text.
    c.primary = hex(0xC44F09);
    c.primary_hover = hex(0xAD4507);
    c.primary_active = hex(0x953B05);
    c.primary_foreground = hex(0xFFFFFF);
    c.button_primary = c.primary;
    c.button_primary_hover = c.primary_hover;
    c.button_primary_active = c.primary_active;
    c.button_primary_foreground = c.primary_foreground;
    c.caret = hex(0xC44F09);

    // Secondary cool accent: drive-tray cyan/teal tuned for 4.76:1 AA contrast on white.
    c.info = hex(0x097BA8);
    c.info_hover = hex(0x086991);
    c.info_active = hex(0x065778);
    c.info_foreground = hex(0xFFFFFF);
    c.button_info = c.info;
    c.button_info_hover = c.info_hover;
    c.button_info_active = c.info_active;
    c.button_info_foreground = c.info_foreground;
    c.link = hex(0x097BA8);
    c.link_hover = hex(0x076287);
    c.link_active = hex(0x054B68);
    c.progress_bar = hex(0x1098CE);
    c.ring = hexa(0x12A6DEA6);
    c.drag_border = hex(0x12A6DE);
    c.drop_target = hexa(0x12A6DE29);
    c.selection = hexa(0x12A6DE3D);

    // Lists & tables: cool cyan selection tint and subtle slate hover.
    c.list = c.background;
    c.list_even = hex(0xF8FAFC);
    c.list_head = c.secondary;
    c.list_hover = hexa(0x0E7EB312);
    c.list_active = hexa(0x12A6DE24);
    c.list_active_border = hexa(0x12A6DE8C);
    c.list_highlight_foreground = hex(0x097BA8);
    c.table = c.background;
    c.table_even = c.list_even;
    c.table_head = c.secondary;
    c.table_head_foreground = c.muted_foreground;
    c.table_hover = c.list_hover;
    c.table_active = c.list_active;
    c.table_active_border = c.list_active_border;
    c.table_row_border = c.border;

    // Segmented tabs & controls.
    c.tab_bar = c.secondary;
    c.tab_bar_segmented = hex(0xE8EEF5);
    c.tab_active = hex(0xFFFFFF);
    c.tab_active_foreground = hex(0x141D2E);
    c.tab_foreground = hex(0x52627A);
    c.switch = hex(0xCBD5E1);
    c.switch_thumb = hex(0xFFFFFF);
    c.slider_bar = c.primary;
    c.slider_thumb = hex(0xFFFFFF);
    c.scrollbar_thumb = hexa(0x94A3B8B3);
    c.scrollbar_thumb_hover = hex(0x64748B);

    // Semantic statuses harmonized with the icon's mint LED & amber arrow (AA >= 4.5:1).
    c.success = hex(0x0C8059);
    c.success_hover = hex(0x0A6B4A);
    c.success_active = hex(0x08573C);
    c.success_foreground = hex(0xFFFFFF);
    c.button_success = c.success;
    c.button_success_hover = c.success_hover;
    c.button_success_active = c.success_active;
    c.button_success_foreground = c.success_foreground;

    c.warning = hex(0x9F6704);
    c.warning_hover = hex(0x875703);
    c.warning_active = hex(0x704802);
    c.warning_foreground = hex(0xFFFFFF);
    c.button_warning = c.warning;
    c.button_warning_hover = c.warning_hover;
    c.button_warning_active = c.warning_active;
    c.button_warning_foreground = c.warning_foreground;

    c.danger = hex(0xDC2626);
    c.danger_hover = hex(0xB91C1C);
    c.danger_active = hex(0x991B1B);
    c.danger_foreground = hex(0xFFFFFF);
    c.button_danger = c.danger;
    c.button_danger_hover = c.danger_hover;
    c.button_danger_active = c.danger_active;
    c.button_danger_foreground = c.danger_foreground;

    c.cyan = hex(0x097BA8);
    c.cyan_light = hex(0x38BDF8);
    c.yellow = hex(0x9F6704);
    c.yellow_light = hex(0xF59E0B);
    c.green = hex(0x0C8059);
    c.green_light = hex(0x34D399);
}

/// Apply Dark or Light GPUI theme with crisp Windows UI typography and icon-derived accents.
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
        if dark {
            apply_dark_palette(theme);
        } else {
            apply_light_palette(theme);
        }
    });
}
