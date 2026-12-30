//! Pure layout maths for the resizable regions (dock, mixer,
//! explorer panes, track header column, track rows) plus the shared
//! splitter widget. Keeping the clamp/split calculations pure makes
//! them unit-testable without a frame; the egui code in gui.rs only
//! feeds pointer deltas in and persists the results.

use eframe::egui;

pub const DOCK_DEFAULT_H: f32 = 409.0;
pub const DOCK_MIN_H: f32 = 120.0;
pub const MIXER_DEFAULT_W: f32 = 212.0;
pub const MIXER_MIN_W: f32 = 120.0;
pub const EXPLORER_TREE_DEFAULT_W: f32 = 180.0;
pub const EXPLORER_TREE_MIN_W: f32 = 100.0;
pub const HEADER_DEFAULT_W: f32 = 258.0;
pub const HEADER_MIN_W: f32 = 160.0;
pub const HEADER_MAX_W: f32 = 480.0;
pub const ROW_MIN_H: f32 = 24.0;
pub const ROW_MAX_H: f32 = 160.0;
pub const ROW_DEFAULT_H: f32 = 46.0;
/// Width of every draggable splitter grab strip.
pub const SPLITTER_W: f32 = 6.0;
/// Minimum mixer strip pitch (Kdenlive-style dense strips);
/// strips flex wider than this to fill the mixer and scroll
/// horizontally once they would go narrower. 72px still fits
/// the button row, balance slider, fader and both meters with
/// padding, so neither meter ever clips.
pub const MIXER_STRIP_MIN_W: f32 = 72.0;
/// Strips never stretch past this (Kdenlive channels stay dense;
/// extra mixer width is empty space / more visible strips).
pub const MIXER_STRIP_MAX_W: f32 = 96.0;
pub const PIANO_DEFAULT_H: f32 = 320.0;
pub const PIANO_MIN_H: f32 = 180.0;
pub const PIANO_MAX_H: f32 = 520.0;
pub const PIANO_KEYS_DEFAULT_W: f32 = 110.0;
pub const PIANO_VELOCITY_DEFAULT_H: f32 = 70.0;

/// Piano-roll panel height: 180 ..= 520.
pub fn clamp_piano_height(v: f32) -> f32 {
    sane(v, PIANO_DEFAULT_H).clamp(PIANO_MIN_H, PIANO_MAX_H)
}
/// Piano keys column width: 70 ..= 180.
pub fn clamp_piano_keys_width(v: f32) -> f32 {
    sane(v, PIANO_KEYS_DEFAULT_W).clamp(70.0, 180.0)
}
/// Piano velocity lane height: 40 ..= 160.
pub fn clamp_piano_velocity_height(v: f32) -> f32 {
    sane(v, PIANO_VELOCITY_DEFAULT_H).clamp(40.0, 160.0)
}

fn sane(v: f32, default: f32) -> f32 {
    if v.is_finite() && v > 0.0 {
        v
    } else {
        default
    }
}

/// Largest window/pane extent layout maths will trust. Anything
/// beyond this (inf, 1e30, a corrupt persisted size) is treated
/// as this cap instead of propagating into egui allocations.
pub const MAX_EXTENT: f32 = 100_000.0;

/// A window/pane extent from the OS or persisted state: finite
/// values clamp into `0..=MAX_EXTENT`, NaN becomes 0.
fn extent(v: f32) -> f32 {
    if v.is_nan() {
        0.0
    } else {
        v.clamp(0.0, MAX_EXTENT)
    }
}

/// Dock height: at least [`DOCK_MIN_H`], at most 70% of the window.
pub fn clamp_dock_height(v: f32, window_h: f32) -> f32 {
    let max = (extent(window_h) * 0.7).max(DOCK_MIN_H);
    sane(v, DOCK_DEFAULT_H).clamp(DOCK_MIN_H, max)
}

/// Mixer width: 120 ..= 60% of the dock width.
pub fn clamp_mixer_width(v: f32, dock_w: f32) -> f32 {
    let max = (extent(dock_w) * 0.6).max(MIXER_MIN_W);
    sane(v, MIXER_DEFAULT_W).clamp(MIXER_MIN_W, max)
}

/// Explorer folder-tree width: 100 ..= 50% of the explorer width.
pub fn clamp_tree_width(v: f32, explorer_w: f32) -> f32 {
    let max = (extent(explorer_w) * 0.5).max(EXPLORER_TREE_MIN_W);
    sane(v, EXPLORER_TREE_DEFAULT_W).clamp(EXPLORER_TREE_MIN_W, max)
}

/// Track-list (header column) width: 160 ..= 480.
pub fn clamp_header_width(v: f32) -> f32 {
    sane(v, HEADER_DEFAULT_W).clamp(HEADER_MIN_W, HEADER_MAX_W)
}

/// Per-track row height: 24 ..= 160.
pub fn clamp_row_height(v: f32) -> f32 {
    sane(v, ROW_DEFAULT_H).clamp(ROW_MIN_H, ROW_MAX_H)
}

/// Split the dock width between explorer and mixer. Returns
/// `(explorer_w, mixer_w)`; the splitter strip sits between them
/// when both are shown. Either side is 0 when hidden, and the
/// visible side then takes the whole width.
pub fn dock_split(total_w: f32, mixer_w: f32, show_explorer: bool, show_mixer: bool) -> (f32, f32) {
    let total = extent(total_w);
    match (show_explorer, show_mixer) {
        (true, true) => {
            let mixer = clamp_mixer_width(mixer_w, total).min((total - SPLITTER_W).max(0.0));
            ((total - mixer - SPLITTER_W).max(0.0), mixer)
        }
        (true, false) => (total, 0.0),
        (false, true) => (0.0, total),
        (false, false) => (0.0, 0.0),
    }
}

/// Mixer strip width: flex to fill the mixer when there are few
/// strips, never below the reference 86px pitch (the strip row
/// scrolls horizontally past that point).
pub fn mixer_strip_width(mixer_w: f32, strip_count: usize) -> f32 {
    if strip_count == 0 || !mixer_w.is_finite() {
        // NaN width used to slip through `clamp` (NaN.clamp is
        // NaN) and poison every strip rect downstream.
        return MIXER_STRIP_MIN_W;
    }
    (extent(mixer_w) / strip_count as f32).clamp(MIXER_STRIP_MIN_W, MIXER_STRIP_MAX_W)
}

/// Explorer panes: `(tree_w, file_w)` inside `avail_w`, with the
/// splitter strip between them and small fixed insets either side
/// (16px left for the close box, 4px right).
pub fn explorer_split(avail_w: f32, tree_w: f32) -> (f32, f32) {
    let avail_w = extent(avail_w);
    let inner = (avail_w - 20.0).max(0.0);
    let tree = clamp_tree_width(tree_w, avail_w).min((inner - SPLITTER_W).max(0.0));
    (tree, (inner - tree - SPLITTER_W).max(0.0))
}

/// How much toolbar text survives at a given window width. Labels
/// (Get Media / News) go first, then the bar wraps to two rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolbarMode {
    Full,
    IconLabels,
    Wrapped,
}

pub fn toolbar_mode(window_w: f32) -> ToolbarMode {
    let window_w = extent(window_w);
    if window_w >= 1050.0 {
        ToolbarMode::Full
    } else if window_w >= 720.0 {
        ToolbarMode::IconLabels
    } else {
        ToolbarMode::Wrapped
    }
}

/// Transport strip split: `(left_w, right_w, show_sig, show_key)`.
/// The left readout block tracks the header column width but never
/// starves the transport buttons/scrollbar on the right; the time
/// signature and key readouts drop out (key first) when it gets
/// narrow, and the preview slider groove flexes with what remains.
pub fn transport_split(window_w: f32, header_w: f32) -> (f32, f32, bool, bool) {
    let total = extent(window_w);
    // Reserve at least 300px (or half the window, whichever is
    // smaller) for scrollbar + transport buttons.
    let right_min = 300.0f32.min(total * 0.55);
    let left = clamp_header_width(header_w)
        .min((total - right_min).max(120.0))
        .max(120.0)
        .min(total);
    let right = (total - left).max(0.0);
    (left, right, left >= 190.0, left >= 230.0)
}

/// Readout band (above the track headers): whether the bar/beat
/// position readout fits beside the time readout, and the width
/// available for the Ctrl+G goto edit.
pub fn readout_layout(header_w: f32) -> (bool, f32) {
    let w = clamp_header_width(header_w);
    (w >= 220.0, (w - 170.0).clamp(56.0, 92.0))
}

/// Outcome of one splitter interaction this frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct SplitterEvent {
    /// Pointer movement along x while dragging (0 otherwise).
    pub drag_delta_x: f32,
    pub double_clicked: bool,
    pub drag_started: bool,
    /// Drag ended (or double-click reset): persist now.
    pub finished: bool,
}

/// Interact with a vertical splitter occupying `rect`, painting the
/// grab line. Caller applies `drag_delta_x` to its stored size
/// (sign depends on which side the sized pane is on), resets to the
/// default on `double_clicked`, and persists on `finished`.
pub fn vertical_splitter(ui: &mut egui::Ui, rect: egui::Rect, id: egui::Id) -> SplitterEvent {
    if !rect.is_finite() || rect.width() <= 0.0 || rect.height() <= 0.0 {
        return SplitterEvent::default();
    }
    let resp = ui.interact(rect, id, egui::Sense::click_and_drag());
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    let pal = super::gui_theme::palette();
    let col = if resp.dragged() {
        pal.selection
    } else if resp.hovered() {
        pal.border_dark
    } else {
        pal.separator
    };
    let cx = rect.center().x;
    ui.painter().line_segment(
        [egui::pos2(cx, rect.top()), egui::pos2(cx, rect.bottom())],
        egui::Stroke::new(
            if resp.hovered() || resp.dragged() {
                2.0
            } else {
                1.0_f32
            },
            col,
        ),
    );
    SplitterEvent {
        drag_delta_x: if resp.dragged() && resp.drag_delta().x.is_finite() {
            resp.drag_delta().x
        } else {
            0.0
        },
        double_clicked: resp.double_clicked(),
        drag_started: resp.drag_started(),
        finished: resp.drag_stopped() || resp.double_clicked(),
    }
}

/// Horizontal variant (track-row bottom edge): same contract along y.
pub fn horizontal_splitter(ui: &mut egui::Ui, rect: egui::Rect, id: egui::Id) -> SplitterEvent {
    if !rect.is_finite() || rect.width() <= 0.0 || rect.height() <= 0.0 {
        return SplitterEvent::default();
    }
    let resp = ui.interact(rect, id, egui::Sense::click_and_drag());
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
    }
    if resp.hovered() || resp.dragged() {
        let pal = super::gui_theme::palette();
        let cy = rect.center().y;
        ui.painter().line_segment(
            [egui::pos2(rect.left(), cy), egui::pos2(rect.right(), cy)],
            egui::Stroke::new(2.0_f32, pal.selection),
        );
    }
    SplitterEvent {
        drag_delta_x: if resp.dragged() && resp.drag_delta().y.is_finite() {
            resp.drag_delta().y
        } else {
            0.0
        },
        double_clicked: resp.double_clicked(),
        drag_started: resp.drag_started(),
        finished: resp.drag_stopped() || resp.double_clicked(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dock_height_clamps() {
        assert_eq!(clamp_dock_height(409.0, 1000.0), 409.0);
        assert_eq!(clamp_dock_height(10.0, 1000.0), DOCK_MIN_H);
        assert_eq!(clamp_dock_height(5000.0, 1000.0), 700.0);
        // Tiny window: min wins over the 70% cap.
        assert_eq!(clamp_dock_height(409.0, 150.0), 120.0);
        assert_eq!(clamp_dock_height(f32::NAN, 1000.0), DOCK_DEFAULT_H);
        assert_eq!(clamp_dock_height(0.0, 1000.0), DOCK_DEFAULT_H);
    }

    #[test]
    fn mixer_and_tree_clamps() {
        assert_eq!(clamp_mixer_width(212.0, 1600.0), 212.0);
        assert_eq!(clamp_mixer_width(50.0, 1600.0), MIXER_MIN_W);
        assert_eq!(clamp_mixer_width(5000.0, 1000.0), 600.0);
        assert_eq!(clamp_tree_width(180.0, 900.0), 180.0);
        assert_eq!(clamp_tree_width(20.0, 900.0), EXPLORER_TREE_MIN_W);
        assert_eq!(clamp_tree_width(5000.0, 900.0), 450.0);
    }

    #[test]
    fn header_and_row_clamps() {
        assert_eq!(clamp_header_width(258.0), 258.0);
        assert_eq!(clamp_header_width(0.0), HEADER_DEFAULT_W);
        assert_eq!(clamp_header_width(100.0), HEADER_MIN_W);
        assert_eq!(clamp_header_width(900.0), HEADER_MAX_W);
        assert_eq!(clamp_row_height(46.0), 46.0);
        assert_eq!(clamp_row_height(1.0), ROW_MIN_H);
        assert_eq!(clamp_row_height(999.0), ROW_MAX_H);
    }

    #[test]
    fn dock_split_cases() {
        let (e, m) = dock_split(1600.0, 212.0, true, true);
        assert_eq!((e, m), (1600.0 - 212.0 - SPLITTER_W, 212.0));
        assert_eq!(dock_split(1600.0, 212.0, true, false), (1600.0, 0.0));
        assert_eq!(dock_split(1600.0, 212.0, false, true), (0.0, 1600.0));
        assert_eq!(dock_split(1600.0, 212.0, false, false), (0.0, 0.0));
        // Mixer capped at 60% even if a huge width was persisted.
        let (e, m) = dock_split(900.0, 5000.0, true, true);
        assert_eq!(m, 540.0);
        assert!(e > 300.0);
    }

    #[test]
    fn mixer_strips_flex_then_scroll() {
        // Few strips in a wide mixer: fill the width.
        assert_eq!(mixer_strip_width(360.0, 5), 72.0);
        assert_eq!(mixer_strip_width(450.0, 5), 90.0);
        // Very wide mixer: strips cap instead of stretching.
        assert_eq!(mixer_strip_width(900.0, 5), MIXER_STRIP_MAX_W);
        // Many strips: floor at the dense pitch (scrolls).
        assert_eq!(mixer_strip_width(212.0, 10), MIXER_STRIP_MIN_W);
        assert_eq!(mixer_strip_width(212.0, 0), MIXER_STRIP_MIN_W);
    }

    #[test]
    fn explorer_split_reflows() {
        let (tree, file) = explorer_split(1000.0, 180.0);
        assert_eq!(tree, 180.0);
        assert_eq!(tree + file + SPLITTER_W, 980.0);
        let (tree, file) = explorer_split(1000.0, 5000.0);
        assert_eq!(tree, 500.0);
        assert!(file > 400.0);
    }

    #[test]
    fn piano_geometry_clamps() {
        assert_eq!(clamp_piano_height(10.0), PIANO_MIN_H);
        assert_eq!(clamp_piano_height(9999.0), PIANO_MAX_H);
        assert_eq!(clamp_piano_keys_width(10.0), 70.0);
        assert_eq!(clamp_piano_keys_width(999.0), 180.0);
        assert_eq!(clamp_piano_velocity_height(1.0), 40.0);
        assert_eq!(clamp_piano_velocity_height(999.0), 160.0);
    }

    #[test]
    fn narrow_width_modes() {
        assert_eq!(toolbar_mode(1280.0), ToolbarMode::Full);
        assert_eq!(toolbar_mode(900.0), ToolbarMode::IconLabels);
        assert_eq!(toolbar_mode(640.0), ToolbarMode::Wrapped);
        // 900 wide with default header: both sides fit, key shown.
        let (l, r, sig, key) = transport_split(900.0, 258.0);
        assert_eq!(l + r, 900.0);
        assert!(sig && key);
        // Header dragged wide at 900: transport keeps its reserve.
        let (l, r, _, _) = transport_split(900.0, 480.0);
        assert!(r >= 300.0, "right reserve kept: l={l} r={r}");
        // Narrow header: key/sig drop out instead of overlapping.
        let (_, _, sig, key) = transport_split(900.0, 160.0);
        assert!(!sig && !key);
        assert_eq!(readout_layout(258.0), (true, 88.0));
        assert!(!readout_layout(160.0).0);
    }
    #[test]
    fn extreme_inputs_stay_finite_and_bounded() {
        for v in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0, 1e30] {
            for out in [
                clamp_dock_height(v, v),
                clamp_dock_height(409.0, v),
                clamp_mixer_width(v, v),
                clamp_tree_width(v, v),
                clamp_header_width(v),
                clamp_row_height(v),
                clamp_piano_height(v),
                clamp_piano_keys_width(v),
                clamp_piano_velocity_height(v),
                mixer_strip_width(v, 5),
                mixer_strip_width(v, usize::MAX),
            ] {
                assert!(out.is_finite() && out >= 0.0, "v={v} out={out}");
            }
            let (e, m) = dock_split(v, v, true, true);
            assert!(e.is_finite() && m.is_finite() && e >= 0.0 && m >= 0.0);
            assert!(e + m <= MAX_EXTENT);
            let (tree, file) = explorer_split(v, v);
            assert!(tree.is_finite() && file.is_finite() && tree >= 0.0 && file >= 0.0);
            let (l, r, _, _) = transport_split(v, v);
            assert!(l.is_finite() && r.is_finite() && l >= 0.0 && r >= 0.0);
            assert!(l + r <= MAX_EXTENT);
            let (show, w) = readout_layout(v);
            assert!(w.is_finite());
            let _ = show;
            let _ = toolbar_mode(v);
        }
        assert_eq!(mixer_strip_width(f32::NAN, 5), MIXER_STRIP_MIN_W);
        assert_eq!(toolbar_mode(f32::NAN), ToolbarMode::Wrapped);
        assert_eq!(dock_split(f32::NAN, f32::NAN, true, true), (0.0, 0.0));
        // Tiny windows: splits never exceed the total.
        for total in [0.0, 1.0, 10.0, 50.0, 119.0, 120.0, 200.0] {
            let (e, m) = dock_split(total, 212.0, true, true);
            assert!(e + m <= total + 0.01, "dock {total}: {e}+{m}");
            let (l, r, _, _) = transport_split(total, 480.0);
            assert!((l + r - total).abs() < 0.01, "transport {total}: {l}+{r}");
            let (tree, file) = explorer_split(total, 180.0);
            assert!(tree + file <= total, "explorer {total}: {tree}+{file}");
        }
    }
}
