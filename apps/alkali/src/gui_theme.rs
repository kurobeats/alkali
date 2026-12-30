//! Central UI palette. Every themed colour in the GUI comes from here;
//! layout/sizes are identical in both themes, only colours change.
//! Light = reference capture palette; Dark mirrors it with dark greys.

use eframe::egui::{self, Color32};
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
        // Settings files are hand-editable: tolerate case and
        // surrounding whitespace instead of silently flipping a
        // stored " Dark " back to Light.
        let s = s.trim();
        if s.eq_ignore_ascii_case("dark") {
            ThemeMode::Dark
        } else if s.eq_ignore_ascii_case("auto") {
            ThemeMode::Auto
        } else {
            ThemeMode::Light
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
    /// The legacy `light_theme` / Preferences `theme_light`
    /// mirror for this mode. Auto mirrors its *resolved* value
    /// (the last OS theme seen), not a blanket "light": on a
    /// dark system Auto must read as dark there, or the
    /// Preferences checkbox and old settings files disagree
    /// with what is on screen.
    pub fn mirror_light(self, system_dark: Option<bool>) -> bool {
        !self.resolve_dark(system_dark)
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
    remap_in(c, is_dark())
}

/// [`remap`] against an explicit theme, so tests do not have to
/// flip the process-global dark flag (which races other tests
/// rendering frames in parallel).
pub fn remap_in(c: Color32, dark: bool) -> Color32 {
    if !dark {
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

/// Content offset for a push-button: 1px down-right while the mouse
/// is down on it, or while a toggle is active; zero otherwise.
/// Disabled buttons never indent.
pub fn pressed_offset(enabled: bool, pointer_down: bool, toggle_active: bool) -> egui::Vec2 {
    if enabled && (pointer_down || toggle_active) {
        egui::vec2(1.0, 1.0)
    } else {
        egui::Vec2::ZERO
    }
}

/// Is this response visually indented right now? True while the
/// pointer is held down on it, or while `toggle_active`.
pub fn is_indented(resp: &egui::Response, enabled: bool, toggle_active: bool) -> bool {
    enabled && (toggle_active || resp.is_pointer_button_down_on())
}

/// Classic bevel around `rect`: raised (light top/left, dark
/// bottom/right) normally, sunken (dark top/left, light
/// bottom/right) while pressed/active. Drawn inside the rect so
/// layout never shifts.
pub fn paint_bevel(painter: &egui::Painter, rect: egui::Rect, indented: bool) {
    // Degenerate rects from extreme resizes / corrupt layout state
    // must not paint inverted or NaN geometry.
    if !rect.is_finite() || rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }
    let pal = palette();
    let (tl, br) = if indented {
        (pal.border_dark, pal.border_light)
    } else {
        (pal.border_light, pal.border_dark)
    };
    let w = 1.0_f32;
    painter.line_segment(
        [rect.left_top(), rect.right_top()],
        egui::Stroke::new(w, tl),
    );
    painter.line_segment(
        [rect.left_top(), rect.left_bottom()],
        egui::Stroke::new(w, tl),
    );
    painter.line_segment(
        [
            egui::pos2(rect.left(), rect.bottom() - 0.5),
            egui::pos2(rect.right(), rect.bottom() - 0.5),
        ],
        egui::Stroke::new(w, br),
    );
    painter.line_segment(
        [
            egui::pos2(rect.right() - 0.5, rect.top()),
            egui::pos2(rect.right() - 0.5, rect.bottom()),
        ],
        egui::Stroke::new(w, br),
    );
    if indented {
        // Inner shadow line along top/left sells the sunken look.
        let inner =
            egui::Rect::from_min_max(rect.left_top() + egui::vec2(1.0, 1.0), rect.right_bottom());
        painter.line_segment(
            [inner.left_top(), inner.right_top()],
            egui::Stroke::new(1.0_f32, pal.border_mid),
        );
        painter.line_segment(
            [inner.left_top(), inner.left_bottom()],
            egui::Stroke::new(1.0_f32, pal.border_mid),
        );
    }
}

/// Fill colour for a button face in each state.
pub fn button_face(enabled: bool, hovered: bool, indented: bool) -> Color32 {
    let pal = palette();
    if !enabled {
        pal.face
    } else if indented {
        pal.pressed
    } else if hovered {
        pal.hover
    } else {
        pal.face
    }
}

/// Point egui's own widget visuals at the same pressed look, so
/// plain egui buttons, menu buttons, selectable labels,
/// checkboxes etc. (which we do not custom-paint) also indent
/// visually while held: sunken fill, dark stroke, and a -1px
/// expansion so the face pulls in instead of growing.
pub fn apply_pressed_visuals(v: &mut egui::Visuals) {
    apply_pressed_visuals_with(v, palette());
}

fn apply_pressed_visuals_with(v: &mut egui::Visuals, pal: Palette) {
    v.widgets.active.bg_fill = pal.pressed;
    v.widgets.active.weak_bg_fill = pal.pressed;
    v.widgets.active.bg_stroke = egui::Stroke::new(1.0_f32, pal.border_dark);
    v.widgets.active.fg_stroke = egui::Stroke::new(1.0_f32, pal.text);
    v.widgets.active.expansion = -1.0;
    // Open (menu/combo popped) reads as held down too.
    v.widgets.open.bg_fill = pal.pressed;
    v.widgets.open.weak_bg_fill = pal.pressed;
    v.widgets.open.bg_stroke = egui::Stroke::new(1.0_f32, pal.border_dark);
    v.widgets.open.expansion = -1.0;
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
        // Mirror: Auto follows the resolved theme, never a
        // blanket light.
        assert!(ThemeMode::Light.mirror_light(Some(true)));
        assert!(!ThemeMode::Dark.mirror_light(Some(false)));
        assert!(!ThemeMode::Auto.mirror_light(Some(true)));
        assert!(ThemeMode::Auto.mirror_light(Some(false)));
        assert!(ThemeMode::Auto.mirror_light(None));
    }

    #[test]
    fn pressed_offset_rules() {
        assert_eq!(pressed_offset(true, true, false), egui::vec2(1.0, 1.0));
        assert_eq!(pressed_offset(true, false, true), egui::vec2(1.0, 1.0));
        assert_eq!(pressed_offset(true, false, false), egui::Vec2::ZERO);
        // Disabled never indents, even held or toggled.
        assert_eq!(pressed_offset(false, true, true), egui::Vec2::ZERO);
    }

    #[test]
    fn pressed_visuals_are_sunken() {
        // Explicit palette: reading the global here races tests
        // that switch the theme while frames render in parallel.
        let pal = palette();
        let mut v = egui::Visuals::light();
        apply_pressed_visuals_with(&mut v, pal);
        assert_eq!(v.widgets.active.bg_fill, pal.pressed);
        assert_eq!(v.widgets.active.expansion, -1.0);
        assert_eq!(v.widgets.open.expansion, -1.0);
    }

    #[test]
    fn remap_only_greys_in_dark() {
        assert_eq!(remap_in(Color32::WHITE, true), Color32::from_gray(30));
        assert_eq!(remap_in(Color32::BLACK, true), Color32::from_gray(232));
        let blue = Color32::from_rgb(0, 120, 215);
        assert_eq!(remap_in(blue, true), blue);
        assert_eq!(remap_in(Color32::WHITE, false), Color32::WHITE);
        // Alpha survives the remap; near-grey tints still remap,
        // saturated colours never do.
        let translucent = Color32::from_rgba_unmultiplied(240, 240, 240, 128);
        assert_eq!(remap_in(translucent, true).a(), 128);
    }

    #[test]
    fn mode_from_str_tolerates_hand_edited_settings() {
        assert_eq!(ThemeMode::from_str(" Dark "), ThemeMode::Dark);
        assert_eq!(ThemeMode::from_str("AUTO"), ThemeMode::Auto);
        assert_eq!(ThemeMode::from_str(""), ThemeMode::Light);
        assert_eq!(ThemeMode::from_str("sepia"), ThemeMode::Light);
        assert_eq!(ThemeMode::from_str("\u{0}dark"), ThemeMode::Light);
    }
}
