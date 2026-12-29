//! Central UI palette. Every themed colour in the GUI comes from here;
//! layout/sizes are identical in both themes, only colours change.
//! Light = reference capture palette; Dark mirrors it with dark greys.

use eframe::egui::Color32;
use std::sync::atomic::{AtomicBool, Ordering};

static DARK: AtomicBool = AtomicBool::new(false);

pub fn set_dark(dark: bool) {
    DARK.store(dark, Ordering::Relaxed);
}
pub fn is_dark() -> bool {
    DARK.load(Ordering::Relaxed)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    Light,
    Dark,
    Auto,
}

impl ThemeMode {
    pub fn as_str(self) -> &'static str {
        match self {
            ThemeMode::Light => "light",
            ThemeMode::Dark => "dark",
            ThemeMode::Auto => "auto",
        }
    }
    pub fn from_str(s: &str) -> Self {
        match s {
            "dark" => ThemeMode::Dark,
            "auto" => ThemeMode::Auto,
            _ => ThemeMode::Light,
        }
    }
    /// Resolve to dark? Auto follows the OS theme reported by egui.
    pub fn resolve_dark(self, system_dark: Option<bool>) -> bool {
        match self {
            ThemeMode::Light => false,
            ThemeMode::Dark => true,
            ThemeMode::Auto => system_dark.unwrap_or(false),
        }
    }
}

#[derive(Clone, Copy)]
#[allow(dead_code)] // full palette API; some fields reserved for future surfaces
pub struct Palette {
    pub dark: bool,
    /// Window/panel face (#F0F0F0 light, #2B2B2B dark).
    pub face: Color32,
    pub face_raised: Color32,
    /// Sunken panes: explorer tree/list, fields (#FFFFFF / #1E1E1E).
    pub sunken: Color32,
    pub faint: Color32,
    pub text: Color32,
    pub weak_text: Color32,
    pub disabled_text: Color32,
    /// Classic bevel edges. In dark mode light/dark swap roles.
    pub border_dark: Color32,
    pub border_mid: Color32,
    pub border_light: Color32,
    pub separator: Color32,
    pub selection: Color32,
    pub selection_text: Color32,
    pub selection_soft: Color32,
    pub pressed: Color32,
    pub hover: Color32,
    pub timeline_bg: Color32,
    pub empty_bg: Color32,
    pub grid_minor: Color32,
    pub grid_major: Color32,
    pub ruler_bg: Color32,
    pub playhead: Color32,
    pub event_waveform: Color32,
    pub loop_shade: Color32,
    pub time_sel_shade: Color32,
    pub meter_unlit: Color32,
    pub tab_active: Color32,
    pub tab_inactive: Color32,
    pub field_bg: Color32,
    pub menu_bg: Color32,
    pub groove: Color32,
    pub thumb: Color32,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

pub fn palette() -> Palette {
    if is_dark() {
        Palette {
            dark: true,
            face: rgb(43, 43, 43),
            face_raised: rgb(60, 60, 60),
            sunken: rgb(30, 30, 30),
            faint: rgb(51, 51, 51),
            text: rgb(232, 232, 232),
            weak_text: rgb(170, 170, 170),
            disabled_text: rgb(110, 110, 110),
            border_dark: rgb(16, 16, 16),
            border_mid: rgb(24, 24, 24),
            border_light: rgb(90, 90, 90),
            separator: rgb(70, 70, 70),
            selection: rgb(0, 120, 215),
            selection_text: Color32::WHITE,
            selection_soft: rgb(38, 79, 120),
            pressed: rgb(38, 79, 120),
            hover: rgb(62, 62, 62),
            timeline_bg: rgb(36, 36, 36),
            empty_bg: rgb(52, 52, 52),
            grid_minor: rgb(58, 58, 58),
            grid_major: rgb(78, 78, 78),
            ruler_bg: rgb(43, 43, 43),
            playhead: rgb(240, 240, 240),
            event_waveform: Color32::WHITE,
            loop_shade: rgb(70, 70, 70),
            time_sel_shade: rgb(38, 79, 120),
            meter_unlit: rgb(58, 62, 50),
            tab_active: rgb(43, 43, 43),
            tab_inactive: rgb(56, 56, 56),
            field_bg: rgb(30, 30, 30),
            menu_bg: rgb(43, 43, 43),
            groove: rgb(90, 90, 90),
            thumb: rgb(200, 200, 200),
        }
    } else {
        Palette {
            dark: false,
            face: rgb(240, 240, 240),
            face_raised: rgb(243, 243, 243),
            sunken: Color32::WHITE,
            faint: rgb(232, 232, 232),
            text: Color32::BLACK,
            weak_text: rgb(90, 90, 90),
            disabled_text: rgb(128, 128, 128),
            border_dark: rgb(105, 105, 105),
            border_mid: rgb(160, 160, 160),
            border_light: Color32::WHITE,
            separator: rgb(192, 192, 192),
            selection: rgb(0, 120, 215),
            selection_text: Color32::WHITE,
            selection_soft: rgb(180, 210, 234),
            pressed: rgb(204, 232, 255),
            hover: Color32::WHITE,
            timeline_bg: Color32::WHITE,
            empty_bg: rgb(200, 200, 200),
            grid_minor: rgb(220, 220, 220),
            grid_major: rgb(180, 180, 180),
            ruler_bg: rgb(240, 240, 240),
            playhead: Color32::BLACK,
            event_waveform: Color32::WHITE,
            loop_shade: rgb(200, 200, 200),
            time_sel_shade: rgb(180, 210, 234),
            meter_unlit: rgb(120, 124, 105),
            tab_active: Color32::WHITE,
            tab_inactive: rgb(232, 232, 232),
            field_bg: Color32::WHITE,
            menu_bg: rgb(240, 240, 240),
            groove: rgb(160, 160, 160),
            thumb: rgb(240, 240, 240),
        }
    }
}

/// Remap a light-theme grey/white/black literal to its dark counterpart.
/// Non-grey (saturated) colours pass through unchanged, so track/event/
/// envelope/meter colours stay identical in both themes.
pub fn remap(c: Color32) -> Color32 {
    if !is_dark() {
        return c;
    }
    let [r, g, b, a] = c.to_array();
    let max = r.max(g).max(b) as i32;
    let min = r.min(g).min(b) as i32;
    if max - min > 24 {
        return c; // saturated: keep
    }
    let lum = (r as u32 + g as u32 + b as u32) / 3;
    // Invert lightness around the dark face range: 255->30, 240->43,
    // 200->52, 160->80, 128->110, 90->150, 0->232.
    let mapped = match lum {
        250..=255 => 30,
        235..=249 => 43,
        225..=234 => 48,
        205..=224 => 52,
        185..=204 => 58,
        165..=184 => 68,
        145..=164 => 80,
        125..=144 => 96,
        105..=124 => 112,
        85..=104 => 132,
        65..=84 => 152,
        45..=64 => 175,
        20..=44 => 200,
        _ => 232,
    };
    Color32::from_rgba_unmultiplied(mapped, mapped, mapped, a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_roundtrip_and_resolve() {
        for m in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::Auto] {
            assert_eq!(ThemeMode::from_str(m.as_str()), m);
        }
        assert!(!ThemeMode::Light.resolve_dark(Some(true)));
        assert!(ThemeMode::Dark.resolve_dark(Some(false)));
        assert!(ThemeMode::Auto.resolve_dark(Some(true)));
        assert!(!ThemeMode::Auto.resolve_dark(None));
    }

    #[test]
    fn remap_only_greys_in_dark() {
        set_dark(true);
        assert_eq!(remap(Color32::WHITE), Color32::from_gray(30));
        assert_eq!(remap(Color32::BLACK), Color32::from_gray(232));
        let blue = Color32::from_rgb(0, 120, 215);
        assert_eq!(remap(blue), blue);
        set_dark(false);
        assert_eq!(remap(Color32::WHITE), Color32::WHITE);
    }
}
