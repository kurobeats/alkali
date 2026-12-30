//! Clean-room GUI parity helpers: level meters, context-menu data,
//! media-browser roots, a slice ("chopper") waveform view with zoom,
//! scroll, draggable slice markers and audition/chop actions, a beat-map
//! wizard (file select, downbeat, measure length, grid verify, finish),
//! and loop-bar hit testing.
//!
//! Colours, menu labels/shortcuts, and the meter scale are taken from the
//! functional reference report (layout/colour/menu observations only; no
//! artwork or other assets). Reference captures: `14-chopper.png`
//! (stereo waveform, beat ruler above, time ruler below, Insert button,
//! transport row) and `15a`-`15e-beatmapper.png` (intro page, then
//! downbeat / measure-length / inspect-measures steps and a finish page
//! with three option checkboxes). Product names from the reference are
//! not used in UI text; the wizard is labelled "Beat Map Wizard".
//!
//! All drawing uses `eframe::egui` (egui 0.34) and Phosphor icons
//! (`egui_phosphor::regular`; the app must register the font, as it
//! already does). The non-drawing helpers and state machines
//! ([`meter_db`], [`loop_bar_hit`], [`ChopperState`], [`BeatMapWizard`],
//! [`tap_tempo`], [`beat_grid_lines`]) are pure and unit-tested at the
//! bottom of this file. The `show_*` functions mutate only the state
//! passed in and report everything else as action enums for the caller
//! (audition/preview playback, inserting events, writing metadata).

use std::path::{Path, PathBuf};

use eframe::egui;
use egui_phosphor::regular as ph;

use super::gui_theme::{is_dark, palette, remap};

// ---------------------------------------------------------------------------
// Colours (sampled values from the reference report)
// ---------------------------------------------------------------------------

/// Meter fill at low level.
pub const METER_LOW: egui::Color32 = egui::Color32::from_rgb(0x00, 0xFF, 0x55);
/// Meter fill at high level (yellow-green, near the top of the scale).
pub const METER_HIGH: egui::Color32 = egui::Color32::from_rgb(0xC9, 0xFC, 0x11);
/// Unlit meter scale / background.
pub const METER_UNLIT: egui::Color32 = egui::Color32::from_rgb(0x6E, 0x78, 0x6A);
/// Peak-hold segment.
pub const METER_HOLD: egui::Color32 = egui::Color32::from_rgb(0x7F, 0xFF, 0xAA);
/// Latched clip/over box.
pub const METER_CLIP: egui::Color32 = egui::Color32::from_rgb(0xFF, 0x00, 0x00);
/// Loop-region shading on the loop bar.
pub const LOOP_BAR_FILL: egui::Color32 = egui::Color32::from_rgb(0xA0, 0xA0, 0xA0);
/// Loop end handles (triangles).
pub const LOOP_HANDLE: egui::Color32 = egui::Color32::from_rgb(0xF9, 0xF4, 0x00);
/// Slice marker line in the chopper view.
pub const SLICE_MARKER: egui::Color32 = egui::Color32::from_rgb(0x54, 0x9E, 0x65);
/// Selected-slice tint in the chopper view (time-selection blue).
pub const CHOPPER_SELECTION: egui::Color32 = egui::Color32::from_rgb(0x89, 0xBD, 0xE6);
/// Chopper waveform background (empty timeline grey).
pub const CHOPPER_BG: egui::Color32 = egui::Color32::from_rgb(0xC8, 0xC8, 0xC8);

// ---------------------------------------------------------------------------
// Level meter
// ---------------------------------------------------------------------------

/// Bottom of the meter scale, in dB (scale is marked -57..0/3).
pub const METER_MIN_DB: f32 = -57.0;
/// Top of the meter scale, in dB.
pub const METER_MAX_DB: f32 = 3.0;
/// How long a peak is held before it starts to fall, in seconds.
pub const METER_HOLD_SECS: f32 = 1.5;
/// Peak-hold fall rate after the hold time, in dB per second.
pub const METER_FALL_DB_PER_SEC: f32 = 20.0;

/// Convert a linear peak amplitude to dBFS: `20 * log10(|level|)`.
///
/// `meter_db(1.0) == 0.0`, `meter_db(0.5) ~= -6.02`. Zero, negative-zero,
/// and non-finite inputs give `f32::NEG_INFINITY`; use [`db_fraction`] to
/// clamp a dB value onto the visible meter scale.
pub fn meter_db(level: f32) -> f32 {
    let level = level.abs();
    if level > 0.0 && level.is_finite() {
        20.0 * level.log10()
    } else if level.is_infinite() {
        f32::INFINITY
    } else {
        f32::NEG_INFINITY
    }
}

/// Map a dB value to a `0.0..=1.0` fraction of the meter scale
/// ([`METER_MIN_DB`]..=[`METER_MAX_DB`]), clamped at both ends.
pub fn db_fraction(db: f32) -> f32 {
    if db.is_nan() {
        return 0.0;
    }
    ((db - METER_MIN_DB) / (METER_MAX_DB - METER_MIN_DB)).clamp(0.0, 1.0)
}

/// Meter fill colour at a scale fraction: a gradient from [`METER_LOW`]
/// (green, `0.0`) to [`METER_HIGH`] (yellow-green, `1.0`). There is no
/// separate yellow threshold line; the colour simply warms towards the top.
pub fn meter_color_at(fraction: f32) -> egui::Color32 {
    METER_LOW.lerp_to_gamma(METER_HIGH, fraction.clamp(0.0, 1.0))
}

/// Stereo peak-hold / clip state for a pair of level meters.
///
/// `peak_hold` stores linear peak amplitudes (convert with [`meter_db`]),
/// `clip` latches when a peak reaches 0 dBFS and stays set until cleared
/// (see [`MeterState::reset_clip`] or clicking the meter in
/// [`draw_meter`]), and `hold_until` is the time (on this state's own
/// clock, advanced by [`MeterState::update`]) at which each held peak
/// starts to fall.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeterState {
    /// Held peak amplitude per channel (left, right), linear.
    pub peak_hold: (f32, f32),
    /// Latched clip/over flag per channel (left, right).
    pub clip: (bool, bool),
    /// Clock time until which each peak is held before falling.
    pub hold_until: (f32, f32),
    /// This state's clock, in seconds, advanced by `update`.
    pub elapsed: f32,
}

impl Default for MeterState {
    fn default() -> Self {
        Self {
            peak_hold: (0.0, 0.0),
            clip: (false, false),
            hold_until: (0.0, 0.0),
            elapsed: 0.0,
        }
    }
}

impl MeterState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed the latest per-channel linear peaks and the frame delta.
    ///
    /// A peak at or above 1.0 (0 dBFS) latches that channel's clip flag.
    /// A new maximum is held for [`METER_HOLD_SECS`], then falls at
    /// [`METER_FALL_DB_PER_SEC`]; a peak above the falling hold takes over
    /// and restarts the hold. Non-finite peaks and negative/non-finite
    /// `dt` are treated as zero.
    pub fn update(&mut self, peaks: (f32, f32), dt: f32) {
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        self.elapsed += dt;
        update_channel(
            peaks.0,
            dt,
            self.elapsed,
            &mut self.peak_hold.0,
            &mut self.clip.0,
            &mut self.hold_until.0,
        );
        update_channel(
            peaks.1,
            dt,
            self.elapsed,
            &mut self.peak_hold.1,
            &mut self.clip.1,
            &mut self.hold_until.1,
        );
    }

    /// Held peaks in dBFS, ready to pass as `hold_db` to [`draw_meter`].
    pub fn hold_db(&self) -> (f32, f32) {
        (meter_db(self.peak_hold.0), meter_db(self.peak_hold.1))
    }

    /// True if either channel has a latched clip.
    pub fn is_clipped(&self) -> bool {
        self.clip.0 || self.clip.1
    }

    /// Clear both latched clip flags (peak hold is kept).
    pub fn reset_clip(&mut self) {
        self.clip = (false, false);
    }

    /// Clear clip flags and held peaks.
    pub fn reset(&mut self) {
        self.clip = (false, false);
        self.peak_hold = (0.0, 0.0);
        self.hold_until = (self.elapsed, self.elapsed);
    }

    /// Draw the stereo pair side by side inside `rect` (2 px gap),
    /// using `levels_db` as the current per-channel level. Clicking a
    /// channel's meter clears that channel's latched clip. Returns the
    /// two channels' responses (left, right).
    pub fn draw_stereo(
        &mut self,
        ui: &mut egui::Ui,
        rect: egui::Rect,
        levels_db: (f32, f32),
    ) -> (egui::Response, egui::Response) {
        let gap = 2.0;
        let w = ((rect.width() - gap) / 2.0).max(1.0);
        let left = egui::Rect::from_min_size(rect.min, egui::vec2(w, rect.height()));
        let right = egui::Rect::from_min_size(
            egui::pos2(rect.left() + w + gap, rect.top()),
            egui::vec2(w, rect.height()),
        );
        let hold = self.hold_db();
        let resp_l = draw_meter(ui, left, levels_db.0, hold.0, &mut self.clip.0);
        let resp_r = draw_meter(ui, right, levels_db.1, hold.1, &mut self.clip.1);
        (resp_l, resp_r)
    }
}

fn update_channel(
    peak: f32,
    dt: f32,
    elapsed: f32,
    peak_hold: &mut f32,
    clip: &mut bool,
    hold_until: &mut f32,
) {
    let peak = if peak.is_finite() { peak.abs() } else { 0.0 };
    if peak >= 1.0 {
        *clip = true;
    }
    if peak >= *peak_hold {
        *peak_hold = peak;
        *hold_until = elapsed + METER_HOLD_SECS;
    } else if elapsed >= *hold_until {
        // Only the part of this frame past the hold expiry falls, so a
        // single long frame does not drop the peak by the full dt.
        let fall_dt = dt.min(elapsed - *hold_until);
        let fall = 10f32.powf(-METER_FALL_DB_PER_SEC * fall_dt / 20.0);
        *peak_hold *= fall;
        if *peak_hold < peak {
            *peak_hold = peak;
            *hold_until = elapsed + METER_HOLD_SECS;
        } else if meter_db(*peak_hold) <= METER_MIN_DB {
            *peak_hold = 0.0;
        }
    }
}

/// Draw one channel of level meter inside `rect`.
///
/// Orientation follows the rect: taller than wide draws a vertical meter
/// with the clip box above the bar (mixer style); wider than tall draws a
/// horizontal meter with the clip box at the right end. The bar is the
/// unlit scale colour ([`METER_UNLIT`]) with the lit portion filled by
/// the green-to-yellow-green gradient ([`meter_color_at`]), a
/// [`METER_HOLD`] segment at `hold_db`, and a clip box that fills
/// [`METER_CLIP`] red while `*clip` is latched.
///
/// Clicking the meter clears `*clip`. The returned [`egui::Response`]
/// reports the click/hover as usual.
pub fn draw_meter(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    level_db: f32,
    hold_db: f32,
    clip: &mut bool,
) -> egui::Response {
    let id = ui.id().with((
        "gui_parity_meter",
        rect.left().to_bits(),
        rect.top().to_bits(),
        rect.width().to_bits(),
        rect.height().to_bits(),
    ));
    let response = ui.interact(rect, id, egui::Sense::click());
    if response.clicked() {
        *clip = false;
    }

    let painter = ui.painter_at(rect);
    let vertical = rect.height() >= rect.width();
    // Clip box takes a slice of the long axis, capped so short meters
    // still show a bar.
    let long = if vertical {
        rect.height()
    } else {
        rect.width()
    };
    let clip_len = (long * 0.12).clamp(4.0, 12.0).min(long * 0.5);
    let gap = 1.0;

    let (bar, clip_box) = if vertical {
        let clip_box =
            egui::Rect::from_min_max(rect.min, egui::pos2(rect.right(), rect.top() + clip_len));
        let bar = egui::Rect::from_min_max(
            egui::pos2(rect.left(), rect.top() + clip_len + gap),
            rect.max,
        );
        (bar, clip_box)
    } else {
        let clip_box =
            egui::Rect::from_min_max(egui::pos2(rect.right() - clip_len, rect.top()), rect.max);
        let bar = egui::Rect::from_min_max(
            rect.min,
            egui::pos2(rect.right() - clip_len - gap, rect.bottom()),
        );
        (bar, clip_box)
    };

    // Unlit scale, then gradient strips for the lit portion. Strips are
    // coloured by their position on the scale, so the top of the lit
    // portion warms towards yellow-green as the level rises.
    let unlit = palette().meter_unlit;
    painter.rect_filled(bar, 0.0, unlit);
    let lit = db_fraction(level_db);
    const STRIPS: usize = 32;
    for i in 0..STRIPS {
        let f0 = i as f32 / STRIPS as f32;
        let f1 = (i + 1) as f32 / STRIPS as f32;
        if f0 >= lit {
            break;
        }
        let f1 = f1.min(lit);
        let colour = meter_color_at((f0 + f1) / 2.0);
        let strip = if vertical {
            egui::Rect::from_min_max(
                egui::pos2(bar.left(), bar.bottom() - bar.height() * f1),
                egui::pos2(bar.right(), bar.bottom() - bar.height() * f0),
            )
        } else {
            egui::Rect::from_min_max(
                egui::pos2(bar.left() + bar.width() * f0, bar.top()),
                egui::pos2(bar.left() + bar.width() * f1, bar.bottom()),
            )
        };
        painter.rect_filled(strip, 0.0, colour);
    }

    // Peak-hold segment.
    let hold = db_fraction(hold_db);
    if hold > 0.0 {
        let thickness = 2.0;
        let segment = if vertical {
            let y = bar.bottom() - bar.height() * hold;
            egui::Rect::from_min_max(
                egui::pos2(bar.left(), (y - thickness / 2.0).max(bar.top())),
                egui::pos2(bar.right(), (y + thickness / 2.0).min(bar.bottom())),
            )
        } else {
            let x = bar.left() + bar.width() * hold;
            egui::Rect::from_min_max(
                egui::pos2((x - thickness / 2.0).max(bar.left()), bar.top()),
                egui::pos2((x + thickness / 2.0).min(bar.right()), bar.bottom()),
            )
        };
        painter.rect_filled(segment, 0.0, METER_HOLD);
    }

    // Clip box: solid red while latched, dark red otherwise. It is
    // a push-button (click clears), so it indents while held.
    let clip_fill = if *clip { METER_CLIP } else { unlit };
    painter.rect_filled(clip_box, 0.0, clip_fill);
    if response.is_pointer_button_down_on() {
        super::gui_theme::paint_bevel(&painter, clip_box, true);
    }
    painter.rect_stroke(
        rect,
        0.0,
        egui::Stroke::new(1.0_f32, remap(egui::Color32::from_rgb(0x64, 0x64, 0x64))),
        egui::StrokeKind::Inside,
    );

    response.on_hover_text(if *clip {
        "Clipped (click to clear)"
    } else {
        "Level (click to clear clip)"
    })
}

// ---------------------------------------------------------------------------
// Context menus (label, shortcut) — transcribed from the reference report.
// An empty shortcut means the item shows none. Submenu items are listed by
// label only; the caller renders their children.
// ---------------------------------------------------------------------------

/// Track-header context menu. "Use Original Tempo" carries the track's
/// tempo in the reference UI (e.g. "Use Original Tempo (127.903 BPM)");
/// format that suffix at render time if wanted.
pub const TRACK_CTX: &[(&str, &str)] = &[
    ("Rename", "F2"),
    ("Use Original Tempo", ""),
    ("Cut", "Ctrl+X"),
    ("Copy", "Ctrl+C"),
    ("Paste", "Ctrl+V"),
    ("Delete", "Delete"),
    ("Duplicate Track", ""),
    ("Pitch Shift Track", ""),
    ("Insert/Remove Envelope", ""),
    ("FX Automation Envelopes", ""),
    ("Color", ""),
    ("Set Default Track Properties...", ""),
    ("Beat Map Wizard...", ""),
    ("Properties...", ""),
];

/// Event (clip on the timeline) context menu.
pub const EVENT_CTX: &[(&str, &str)] = &[
    ("Select in Chopper", ""),
    ("Select All on Track", ""),
    ("Select Events to End", ""),
    ("Cut", "Ctrl+X"),
    ("Copy", "Ctrl+C"),
    ("Paste", "Ctrl+V"),
    ("Delete", "Delete"),
    ("Split at Cursor", "S"),
    ("Join", "J"),
    ("Pitch Shift", ""),
    ("Insert/Remove Envelope", ""),
    ("FX Automation Envelopes", ""),
    ("Quick Fade Edges", ""),
    ("Properties...", ""),
];

/// Ruler / loop-bar context menu.
pub const RULER_CTX: &[(&str, &str)] = &[
    ("Insert Region", "R"),
    ("Loop Playback", "Q"),
    ("Zoom to Loop Region", "Ctrl+Up"),
    ("Set Loop Region to View", ""),
    ("Set Loop Region to Project", ""),
    ("Time Select Loop Region", "Shift+L"),
    ("Render to New Track...", "Ctrl+M"),
];

/// Media-browser (explorer) file context menu.
pub const EXPLORER_CTX: &[(&str, &str)] = &[
    ("Add to Project", ""),
    ("Play Media", ""),
    ("Open with Player", ""),
    ("Explore Current Folder", ""),
    ("Add Folder to My Favorites", ""),
    ("Delete", ""),
    ("Rename", ""),
    ("Beat Map Wizard...", ""),
    ("Properties", ""),
];

/// Envelope-point context menu. The fade-type items are a radio group
/// ("Smooth Fade" is the default); checked state is the caller's concern.
pub const ENVELOPE_CTX: &[(&str, &str)] = &[
    ("Set to 6.0 dB", ""),
    ("Set to 0.0 dB", ""),
    ("Set to -Inf dB", ""),
    ("Set To...", ""),
    ("Cut", ""),
    ("Copy", ""),
    ("Paste", ""),
    ("Delete", ""),
    ("Linear Fade", ""),
    ("Fast Fade", ""),
    ("Slow Fade", ""),
    ("Smooth Fade", ""),
    ("Sharp Fade", ""),
    ("Hold", ""),
    ("Select All", ""),
    ("Reset All", ""),
];

/// Mixer-strip context menu. No shortcut hints: F2/Delete are not
/// scoped to the mixer. Rename/Delete must be disabled for
/// Preview/Master strips via [`context_menu_items_enabled`].
pub const MIXER_CTX: &[(&str, &str)] = &[
    ("Rename", ""),
    ("Delete", ""),
    ("Project Audio Properties...", ""),
];

/// Render context-menu items (label left, shortcut right) inside an egui
/// menu/context-menu closure. Returns the index of the clicked item, if
/// any, and closes the menu on click.
pub fn context_menu_items(ui: &mut egui::Ui, items: &[(&str, &str)]) -> Option<usize> {
    context_menu_items_enabled(ui, items, &[])
}

/// Like [`context_menu_items`], with per-item enabled flags (missing
/// entries count as enabled) so e.g. mixer Rename/Delete can be
/// honestly disabled for Preview/Master instead of lying enabled.
pub fn context_menu_items_enabled(
    ui: &mut egui::Ui,
    items: &[(&str, &str)],
    enabled: &[bool],
) -> Option<usize> {
    context_menu_items_dynamic(ui, items, enabled, &|_, fallback| fallback.to_string())
}

/// Like [`context_menu_items_enabled`], but each item's shortcut
/// label is resolved by `shortcut_for(label, reference_fallback)` so
/// menus reflect the user's current key bindings instead of the
/// hardcoded reference labels in the item tables.
pub fn context_menu_items_dynamic(
    ui: &mut egui::Ui,
    items: &[(&str, &str)],
    enabled: &[bool],
    shortcut_for: &dyn Fn(&str, &str) -> String,
) -> Option<usize> {
    let mut clicked = None;
    ui.spacing_mut().item_spacing.y = 0.0;
    for (i, (label, shortcut)) in items.iter().enumerate() {
        if label.is_empty() {
            ui.separator();
            continue;
        }
        // Reference separator positions, keyed by the following label.
        if matches!(
            *label,
            "Cut"
                | "Duplicate Track"
                | "Pitch Shift Track"
                | "Set Default Track Properties..."
                | "Split at Cursor"
                | "Pitch Shift"
                | "Quick Fade Edges"
                | "Properties..."
                | "Zoom to Loop Region"
                | "Render to New Track..."
                | "Explore Current Folder"
                | "Delete"
                | "Properties"
                | "Project Audio Properties..."
        ) && i > 0
        {
            ui.separator();
        }
        let mut btn = egui::Button::new(format!("      {label}")).min_size(egui::vec2(0.0, 20.0));
        let shortcut = shortcut_for(label, shortcut);
        if !shortcut.is_empty() {
            btn = btn.shortcut_text(shortcut);
        }
        let response = ui.add_enabled(enabled.get(i).copied().unwrap_or(true), btn);
        if response.clicked() {
            clicked = Some(i);
            ui.close();
        }
    }
    clicked
}

// ---------------------------------------------------------------------------
// Media-browser roots
// ---------------------------------------------------------------------------

/// Candidate paths per root label, in preference order. Kept separate
/// from the existence check so the mapping is unit-testable.
fn explorer_candidates(home: &Path, network: &Path) -> Vec<(String, Vec<PathBuf>)> {
    let xdg = |var: &str, fallback: &str| -> Vec<PathBuf> {
        let mut paths = Vec::new();
        if let Some(dir) = std::env::var_os(var) {
            let dir = PathBuf::from(dir);
            if dir.is_absolute() {
                paths.push(dir);
            }
        }
        paths.push(home.join(fallback));
        paths
    };
    vec![
        ("Desktop".to_string(), xdg("XDG_DESKTOP_DIR", "Desktop")),
        ("This PC".to_string(), vec![home.to_path_buf()]),
        (
            "My Documents".to_string(),
            xdg("XDG_DOCUMENTS_DIR", "Documents"),
        ),
        ("Network".to_string(), vec![network.to_path_buf()]),
        (
            "My Favorites".to_string(),
            vec![
                home.join("Favorites"),
                home.join(".local/share/alkali/favorites"),
                home.join("Library/Favorites"),
            ],
        ),
    ]
}

/// Pick the first existing candidate per label, dropping labels with no
/// existing directory and de-duplicating identical paths.
fn pick_existing(
    candidates: Vec<(String, Vec<PathBuf>)>,
    exists: &dyn Fn(&Path) -> bool,
) -> Vec<(String, PathBuf)> {
    let mut roots: Vec<(String, PathBuf)> = Vec::new();
    for (label, paths) in candidates {
        if let Some(path) = paths.into_iter().find(|p| exists(p)) {
            if !roots.iter().any(|(_, existing)| *existing == path) {
                roots.push((label, path));
            }
        }
    }
    roots
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
}

/// Root entries for the media-browser folder tree, in display order:
/// Desktop, This PC (the home directory), Documents, Network (the
/// filesystem root), and My Favorites. Each label is mapped to a real
/// directory (XDG user-dir overrides are honoured for Desktop/Documents)
/// and omitted when no candidate exists, so every returned path is a
/// directory that can be listed.
pub fn explorer_roots() -> Vec<(String, PathBuf)> {
    #[cfg(windows)]
    let network = PathBuf::from(r"\\");
    #[cfg(not(windows))]
    let network = PathBuf::from("/");
    // Always show the five reference roots; fall back to the home
    // directory when a named folder does not exist yet.
    match home_dir() {
        Some(home) => explorer_candidates(&home, &network)
            .into_iter()
            .map(|(label, paths)| {
                let path = paths
                    .into_iter()
                    .find(|p| p.is_dir())
                    .unwrap_or_else(|| home.clone());
                (label, path)
            })
            .collect(),
        None => vec![("Network".to_string(), network)],
    }
}

// ---------------------------------------------------------------------------
// Chopper (slice) waveform view
// ---------------------------------------------------------------------------

/// Default height allocated by [`draw_chopper`].
pub const CHOPPER_HEIGHT: f32 = 120.0;

/// Finite, non-negative, capped magnitude (an infinite duration
/// made the chopper time-ruler `while t <= duration` loop forever).
fn finite_nonneg(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1_000_000.0)
    } else {
        0.0
    }
}

/// Normalise slice-marker positions: clamp to `0.0..=1.0`, drop
/// non-finite values, sort, and de-duplicate (within 1e-4).
pub fn normalized_slices(slices: &[f32]) -> Vec<f32> {
    let mut out: Vec<f32> = slices
        .iter()
        .copied()
        .filter(|s| s.is_finite())
        .map(|s| s.clamp(0.0, 1.0))
        .collect();
    out.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    out.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
    out
}

/// Segment boundaries implied by slice markers: `0.0`, the markers, and
/// `1.0`, normalised. Segment `i` spans `bounds[i]..bounds[i + 1]`.
fn segment_boundaries(slices: &[f32]) -> Vec<f32> {
    let mut bounds = vec![0.0];
    bounds.extend(normalized_slices(slices));
    bounds.push(1.0);
    bounds.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
    bounds
}

/// The `(start, end)` fractions of segment `selected`, or `None` if the
/// index is out of range. Segments are the regions between slice
/// markers (see [`segment_boundaries`]).
pub fn segment_bounds(slices: &[f32], selected: usize) -> Option<(f32, f32)> {
    let bounds = segment_boundaries(slices);
    match (
        bounds.get(selected),
        selected.checked_add(1).and_then(|i| bounds.get(i)),
    ) {
        (Some(&start), Some(&end)) => Some((start, end)),
        _ => None,
    }
}

/// Index of the segment containing `fraction` (clamped to `0.0..=1.0`).
/// With no markers there is a single segment, index 0.
pub fn chopper_segment_at(slices: &[f32], fraction: f32) -> usize {
    let fraction = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let bounds = segment_boundaries(slices);
    // Last boundary at or before the fraction starts the segment; the
    // final boundary (1.0) belongs to the last segment.
    let mut segment = 0;
    for (i, &bound) in bounds.iter().enumerate() {
        if bound <= fraction {
            segment = i;
        }
    }
    segment.min(bounds.len().saturating_sub(2))
}

/// Fraction (`0.0..=1.0`) of `x` across `rect`, clamped.
pub fn chopper_fraction(x: f32, rect: egui::Rect) -> f32 {
    if rect.width() <= 0.0 || !x.is_finite() {
        return 0.0;
    }
    ((x - rect.left()) / rect.width()).clamp(0.0, 1.0)
}

/// Draw the chopper waveform in an allocated area (available width ×
/// [`CHOPPER_HEIGHT`]). See [`draw_chopper_in`].
pub fn draw_chopper(
    ui: &mut egui::Ui,
    peaks: &[f32],
    slices: &[f32],
    selected: Option<usize>,
) -> Option<f32> {
    let width = ui.available_width().max(40.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, CHOPPER_HEIGHT), egui::Sense::hover());
    draw_chopper_in(ui, rect, peaks, slices, selected)
}

/// Draw the chopper waveform inside `rect`: peak waveform (one peak
/// amplitude per bin, `0.0..=1.0`, drawn symmetrically about the centre
/// line), slice markers at `slices` (fractions of the width), and the
/// `selected` segment tinted. Returns the clicked fraction
/// (`0.0..=1.0`) on the frame the view is clicked, else `None`; pair it
/// with [`chopper_segment_at`] to select a segment.
pub fn draw_chopper_in(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    peaks: &[f32],
    slices: &[f32],
    selected: Option<usize>,
) -> Option<f32> {
    let id = ui.id().with((
        "gui_parity_chopper",
        rect.left().to_bits(),
        rect.top().to_bits(),
        rect.width().to_bits(),
        rect.height().to_bits(),
    ));
    let response = ui
        .interact(rect, id, egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::Crosshair);

    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, remap(CHOPPER_BG));

    // Selected segment tint, under the waveform.
    if let Some((start, end)) = selected.and_then(|i| segment_bounds(slices, i)) {
        let tint = egui::Rect::from_min_max(
            egui::pos2(rect.left() + rect.width() * start, rect.top()),
            egui::pos2(rect.left() + rect.width() * end, rect.bottom()),
        );
        painter.rect_filled(
            tint,
            0.0,
            egui::Color32::from_rgba_unmultiplied(
                CHOPPER_SELECTION.r(),
                CHOPPER_SELECTION.g(),
                CHOPPER_SELECTION.b(),
                110,
            ),
        );
    }

    // Centre line.
    let mid_y = rect.center().y;
    painter.line_segment(
        [
            egui::pos2(rect.left(), mid_y),
            egui::pos2(rect.right(), mid_y),
        ],
        egui::Stroke::new(1.0_f32, remap(egui::Color32::from_rgb(0x64, 0x64, 0x64))),
    );

    // Waveform: one vertical line per pixel column, taking the largest
    // peak in the bins that column covers.
    if !peaks.is_empty() && rect.width() > 0.0 {
        let half = (rect.height() / 2.0 - 2.0).max(1.0);
        let columns = rect.width().ceil().max(1.0) as usize;
        let wave = remap(egui::Color32::from_rgb(0x20, 0x20, 0x20));
        for col in 0..columns {
            let bin0 = col * peaks.len() / columns;
            let bin1 = ((col + 1) * peaks.len() / columns)
                .max(bin0 + 1)
                .min(peaks.len());
            let peak = peaks[bin0..bin1]
                .iter()
                .fold(0.0f32, |acc, p| acc.max(p.abs()))
                .clamp(0.0, 1.0);
            if !peak.is_finite() || peak <= 0.0 {
                continue;
            }
            let x = rect.left() + col as f32 + 0.5;
            let extent = (peak * half).max(0.5);
            painter.line_segment(
                [egui::pos2(x, mid_y - extent), egui::pos2(x, mid_y + extent)],
                egui::Stroke::new(1.0_f32, wave),
            );
        }
    }

    // Slice markers: line plus a small triangle flag at the top.
    for slice in normalized_slices(slices) {
        let x = rect.left() + rect.width() * slice;
        painter.line_segment(
            [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
            egui::Stroke::new(1.0_f32, SLICE_MARKER),
        );
        painter.add(egui::Shape::convex_polygon(
            vec![
                egui::pos2(x, rect.top()),
                egui::pos2(x + 7.0, rect.top()),
                egui::pos2(x, rect.top() + 7.0),
            ],
            LOOP_HANDLE,
            egui::Stroke::new(1.0_f32, remap(egui::Color32::from_rgb(0x64, 0x64, 0x64))),
        ));
    }

    painter.rect_stroke(
        rect,
        0.0,
        egui::Stroke::new(1.0_f32, remap(egui::Color32::from_rgb(0xA0, 0xA0, 0xA0))),
        egui::StrokeKind::Inside,
    );

    if response.clicked() {
        response
            .interact_pointer_pos()
            .map(|pos| chopper_fraction(pos.x, rect))
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Chopper state, actions, and full view (reference 14)
// ---------------------------------------------------------------------------

/// Height of the waveform area in [`show_chopper`].
pub const CHOPPER_WAVE_HEIGHT: f32 = 140.0;
/// Maximum chopper zoom (1.0 shows the whole file).
pub const CHOPPER_MAX_ZOOM: f32 = 64.0;
/// Smallest gap kept between neighbouring slice markers, as a fraction.
pub const CHOPPER_MIN_SLICE_GAP: f32 = 0.0005;
/// Chopper waveform colour (steel blue, as in the reference capture).
pub const CHOPPER_WAVE: egui::Color32 = egui::Color32::from_rgb(0x4A, 0x6F, 0xA5);
/// Beat-mapped region fill (teal from the reference colour table).
pub const BEATMAP_FILL: egui::Color32 = egui::Color32::from_rgb(0x33, 0x89, 0x7C);

/// One segment produced by chopping at the slice markers: everything the
/// caller needs to create a timeline event from it. Fractions and
/// seconds describe the source file; the beat fields are filled by
/// [`ChopperState::chop_events_for_event`] (or relative to beat 0 with
/// the state's beat count by [`ChopperState::chop_events`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChopEvent {
    /// Segment index, 0-based, in file order.
    pub index: usize,
    /// Segment start/end as fractions of the source file (`0.0..=1.0`).
    pub start_frac: f32,
    pub end_frac: f32,
    /// Segment start/end in seconds into the source file.
    pub start_secs: f32,
    pub end_secs: f32,
    /// Timeline start beat for the new event.
    pub start_beat: f32,
    /// Length of the new event in beats.
    pub length_beats: f32,
    /// Offset into the source, in beats (the event's `source_start`).
    pub source_offset_beats: f32,
}

/// What [`show_chopper`] / [`ChopperState::handle_key`] ask the caller
/// to do. Playback and timeline edits stay with the caller.
#[derive(Clone, Debug, PartialEq)]
pub enum ChopperAction {
    /// Play the given segment once (clicking a slice, arrow keys, or
    /// the transport play button).
    Audition {
        segment: usize,
        start_frac: f32,
        end_frac: f32,
        start_secs: f32,
        end_secs: f32,
    },
    /// Stop audition playback (transport stop button).
    StopAudition,
    /// Insert the selected segment as a new event at the cursor
    /// (Insert button / Enter). Same payload shape as `Audition`.
    InsertSlice {
        segment: usize,
        start_frac: f32,
        end_frac: f32,
        start_secs: f32,
        end_secs: f32,
    },
    /// Replace/split the target event into these segments, in order
    /// (scissors button). Beat fields are relative to beat 0; remap
    /// with [`ChopperState::chop_events_for_event`] if the target
    /// event does not start at 0.
    ChopToEvents(Vec<ChopEvent>),
    /// Slice markers changed (drag finished, marker added/removed or
    /// nudged): a cue to mark the project dirty / push undo.
    SlicesChanged,
}

/// Fraction of the file visible at `zoom` (`1.0` = whole file).
pub fn chopper_visible_span(zoom: f32) -> f32 {
    1.0 / zoom.clamp(1.0, CHOPPER_MAX_ZOOM)
}

/// Clamp a scroll offset (file fraction at the left edge) so the
/// visible span stays inside the file.
pub fn chopper_clamp_scroll(scroll: f32, zoom: f32) -> f32 {
    let max = (1.0 - chopper_visible_span(zoom)).max(0.0);
    if scroll.is_finite() {
        scroll.clamp(0.0, max)
    } else {
        0.0
    }
}

/// Format a beat position as `measure.beat.tick` (1000 ticks per beat),
/// matching the position readouts elsewhere in the app.
pub fn format_measure_beat(beat: f32, beats_per_bar: u32) -> String {
    let per_bar = beats_per_bar.max(1) as f32;
    let beat = if beat.is_finite() { beat.max(0.0) } else { 0.0 };
    format!(
        "{}.{}.{:03}",
        ((beat / per_bar) as u64).saturating_add(1),
        ((beat % per_bar) as u64).saturating_add(1),
        (beat.fract() * 1000.0) as u32
    )
}

/// Format seconds as `HH:MM:SS.mmm` for the chopper time ruler.
pub fn format_time_hms(secs: f32) -> String {
    let secs = if secs.is_finite() { secs.max(0.0) } else { 0.0 };
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        (secs / 3600.0) as u32,
        ((secs / 60.0) % 60.0) as u32,
        (secs % 60.0) as u32,
        ((secs.fract()) * 1000.0) as u32
    )
}

/// Detect slice markers at transient onsets in peak bins: local
/// maxima rising well above the recent average, at most
/// `max_slices`, at least 1% of the file apart. Fractions of file.
pub fn detect_transient_slices(peaks: &[f32], max_slices: usize) -> Vec<f32> {
    if peaks.len() < 16 || max_slices == 0 {
        return Vec::new();
    }
    let mut slices = Vec::new();
    let window = (peaks.len() / 64).max(4);
    let mut i = window;
    while i + window < peaks.len() && slices.len() < max_slices {
        let peak = peaks[i].abs();
        let before: f32 = peaks[i - window..i].iter().map(|p| p.abs()).sum::<f32>() / window as f32;
        let is_local_max = peaks[i - 1].abs() <= peak && peaks[i + 1].abs() <= peak;
        if is_local_max && peak > 0.15 && peak > before * 2.0 + 0.05 {
            let frac = i as f32 / peaks.len() as f32;
            if frac > 0.01
                && frac < 0.99
                && slices.last().is_none_or(|last: &f32| frac - last >= 0.01)
            {
                slices.push(frac);
            }
            i += window;
        } else {
            i += 1;
        }
    }
    slices
}

/// State for the chopper view: zoom/scroll, slice markers, and the
/// selected segment ("slice"). Markers are fractions of the source
/// file; segment `i` is the region between marker `i - 1` and marker
/// `i` (file start/end count as implicit markers), so there are always
/// `slices.len() + 1` segments.
#[derive(Clone, Debug, PartialEq)]
pub struct ChopperState {
    /// Zoom factor; 1.0 shows the whole file.
    pub zoom: f32,
    /// File fraction at the left edge of the view.
    pub scroll: f32,
    /// Slice marker positions, fractions of the file, sorted.
    pub slices: Vec<f32>,
    /// Selected segment index, if any.
    pub selected: Option<usize>,
    /// Source duration in seconds (0 if unknown).
    pub duration_secs: f32,
    /// Source length in beats (0 if unknown; enables the beat ruler
    /// and beat fields in chop events).
    pub beats: f32,
    /// Beats per bar for ruler labels/grid.
    pub beats_per_bar: u32,
    /// Marker being dragged, if any (set by [`show_chopper`]).
    drag_slice: Option<usize>,
    /// Slices saved per source (key = title+duration+beats+peaks
    /// fingerprint), so slicing one track does not destroy another's
    /// markers when switching. In-session only until the caller
    /// persists slices in the project (see report).
    slices_by_source: Vec<(String, Vec<f32>, Option<usize>)>,
    /// Source key currently shown.
    source_key: Option<String>,
    /// Click audition deferred briefly so a double-click (add
    /// marker) does not first audition/hijack playback.
    pending_audition: Option<(usize, f64)>,
    /// We started an audition; Stop only stops then, instead of
    /// killing unrelated timeline playback.
    auditioning: bool,
    /// Ui time when the audition should be over (Stop auto-disables
    /// so it cannot later kill unrelated timeline playback).
    audition_until: Option<f64>,
    /// Waveform clicked: keyboard-focus hint ring.
    focused: bool,
    /// Consecutive same-marker nudges coalesce into one undo entry.
    nudge_coalesce: Option<(usize, i32)>,
    /// Segment count for the Equal slices button.
    pub equal_segments: usize,
}

impl Default for ChopperState {
    fn default() -> Self {
        Self::new(0.0, 0.0)
    }
}

impl ChopperState {
    pub fn new(duration_secs: f32, beats: f32) -> Self {
        Self {
            zoom: 1.0,
            scroll: 0.0,
            slices: Vec::new(),
            selected: Some(0),
            duration_secs: finite_nonneg(duration_secs),
            beats: finite_nonneg(beats),
            beats_per_bar: 4,
            drag_slice: None,
            slices_by_source: Vec::new(),
            source_key: None,
            pending_audition: None,
            auditioning: false,
            audition_until: None,
            focused: false,
            nudge_coalesce: None,
            equal_segments: 4,
        }
    }

    /// Point the state at a (new) source file, keeping markers.
    pub fn set_source(&mut self, duration_secs: f32, beats: f32) {
        self.duration_secs = finite_nonneg(duration_secs);
        self.beats = finite_nonneg(beats);
        self.clamp_view();
    }

    /// Forget the in-session per-source slice cache. The caller
    /// seeds `slices` from persisted project state on a target
    /// change and calls this so `show_chopper` treats the seeded
    /// markers as authoritative instead of restoring its own cache
    /// (or reseeding defaults) for the new source.
    pub fn forget_source_cache(&mut self) {
        self.slices_by_source.clear();
        self.source_key = None;
        self.pending_audition = None;
        self.nudge_coalesce = None;
    }

    /// Number of segments implied by the markers.
    pub fn segment_count(&self) -> usize {
        normalized_slices(&self.slices).len() + 1
    }

    /// `(start, end)` fractions of segment `index`.
    pub fn segment_bounds(&self, index: usize) -> Option<(f32, f32)> {
        segment_bounds(&self.slices, index)
    }

    /// `(start, end)` fractions of the selected segment.
    pub fn selected_bounds(&self) -> Option<(f32, f32)> {
        self.selected.and_then(|i| self.segment_bounds(i))
    }

    /// Visible file-fraction range `(left, right)`.
    pub fn visible_range(&self) -> (f32, f32) {
        let left = chopper_clamp_scroll(self.scroll, self.zoom);
        (left, left + chopper_visible_span(self.zoom))
    }

    fn clamp_view(&mut self) {
        self.duration_secs = finite_nonneg(self.duration_secs);
        self.beats = finite_nonneg(self.beats);
        self.zoom = if self.zoom.is_finite() {
            self.zoom.clamp(1.0, CHOPPER_MAX_ZOOM)
        } else {
            1.0
        };
        self.scroll = chopper_clamp_scroll(self.scroll, self.zoom);
        self.slices = normalized_slices(&self.slices);
        if let Some(sel) = self.selected {
            self.selected = Some(sel.min(self.segment_count() - 1));
        }
    }

    /// X coordinate of file fraction `frac` inside `rect`.
    pub fn frac_to_x(&self, frac: f32, rect: egui::Rect) -> f32 {
        let (left, right) = self.visible_range();
        rect.left() + (frac - left) / (right - left) * rect.width()
    }

    /// File fraction at x coordinate `x` inside `rect` (clamped).
    pub fn x_to_frac(&self, x: f32, rect: egui::Rect) -> f32 {
        if rect.width() <= 0.0 || !x.is_finite() {
            return self.visible_range().0;
        }
        let (left, right) = self.visible_range();
        (left + (x - rect.left()) / rect.width() * (right - left)).clamp(0.0, 1.0)
    }

    /// Zoom by `factor` (>1 zooms in), keeping `anchor_frac` at the
    /// same screen position where possible.
    pub fn zoom_by(&mut self, factor: f32, anchor_frac: f32) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let (left, right) = self.visible_range();
        let anchor = anchor_frac.clamp(left, right);
        // Where the anchor sits across the view, 0..=1.
        let across = if right > left {
            (anchor - left) / (right - left)
        } else {
            0.5
        };
        self.zoom = (self.zoom * factor).clamp(1.0, CHOPPER_MAX_ZOOM);
        self.scroll = anchor - across * chopper_visible_span(self.zoom);
        self.clamp_view();
    }

    /// Scroll by a file-fraction delta (positive moves right).
    pub fn scroll_by(&mut self, delta_frac: f32) {
        if delta_frac.is_finite() {
            self.scroll += delta_frac;
            self.clamp_view();
        }
    }

    /// Scroll the minimum amount so `frac` is visible.
    pub fn ensure_visible(&mut self, frac: f32) {
        let (left, right) = self.visible_range();
        if frac < left {
            self.scroll = frac;
        } else if frac > right {
            self.scroll = frac - chopper_visible_span(self.zoom);
        }
        self.clamp_view();
    }

    /// Select a segment (clamped) and scroll it into view.
    pub fn select_segment(&mut self, index: usize) {
        let index = index.min(self.segment_count() - 1);
        self.selected = Some(index);
        if let Some((start, end)) = self.segment_bounds(index) {
            self.ensure_visible(start);
            // If the segment is wider than the view, show its start.
            if end - start <= chopper_visible_span(self.zoom) {
                self.ensure_visible(end);
            }
        }
    }

    /// Add a marker at `frac`. Returns the marker index, or `None` if
    /// it would land on an endpoint or within
    /// [`CHOPPER_MIN_SLICE_GAP`] of an existing marker. The segment
    /// starting at the new marker becomes selected.
    pub fn add_slice(&mut self, frac: f32) -> Option<usize> {
        if !frac.is_finite() || frac <= CHOPPER_MIN_SLICE_GAP || frac >= 1.0 - CHOPPER_MIN_SLICE_GAP
        {
            return None;
        }
        self.slices = normalized_slices(&self.slices);
        if self
            .slices
            .iter()
            .any(|s| (s - frac).abs() < CHOPPER_MIN_SLICE_GAP)
        {
            return None;
        }
        let index = self.slices.partition_point(|s| *s < frac);
        self.slices.insert(index, frac);
        self.selected = Some(index + 1);
        Some(index)
    }

    /// Remove marker `index`. Returns true if one was removed; the
    /// selection is clamped to the remaining segments.
    pub fn remove_slice(&mut self, index: usize) -> bool {
        self.slices = normalized_slices(&self.slices);
        if index >= self.slices.len() {
            return false;
        }
        self.slices.remove(index);
        self.clamp_view();
        true
    }

    /// Move marker `index` towards `frac`, clamped between its
    /// neighbours (keeping [`CHOPPER_MIN_SLICE_GAP`]). Returns the
    /// marker's actual new position.
    pub fn move_slice(&mut self, index: usize, frac: f32) -> Option<f32> {
        self.slices = normalized_slices(&self.slices);
        let current = *self.slices.get(index)?;
        if !frac.is_finite() {
            return Some(current);
        }
        let lo = if index == 0 {
            CHOPPER_MIN_SLICE_GAP
        } else {
            self.slices[index - 1] + CHOPPER_MIN_SLICE_GAP
        };
        let hi = if index + 1 >= self.slices.len() {
            1.0 - CHOPPER_MIN_SLICE_GAP
        } else {
            self.slices[index + 1] - CHOPPER_MIN_SLICE_GAP
        };
        let moved = frac.clamp(lo.min(hi), hi.max(lo));
        self.slices[index] = moved;
        Some(moved)
    }

    /// Replace markers with `segments - 1` evenly spaced markers
    /// (`segments` clamped to 1..=64).
    pub fn set_equal_slices(&mut self, segments: usize) {
        let segments = segments.clamp(1, 64);
        self.slices = (1..segments).map(|i| i as f32 / segments as f32).collect();
        self.selected = Some(0);
        self.clamp_view();
    }

    /// Index of the marker within `tolerance_px` of x in `rect`.
    pub fn slice_at_x(&self, x: f32, rect: egui::Rect, tolerance_px: f32) -> Option<usize> {
        normalized_slices(&self.slices)
            .iter()
            .enumerate()
            .filter_map(|(i, frac)| {
                let dx = (self.frac_to_x(*frac, rect) - x).abs();
                (dx <= tolerance_px).then_some((i, dx))
            })
            .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(i, _)| i)
    }

    fn segment_action(&self, segment: usize, insert: bool) -> Option<ChopperAction> {
        let (start_frac, end_frac) = self.segment_bounds(segment)?;
        let payload = (
            segment,
            start_frac,
            end_frac,
            start_frac * self.duration_secs,
            end_frac * self.duration_secs,
        );
        Some(if insert {
            ChopperAction::InsertSlice {
                segment: payload.0,
                start_frac: payload.1,
                end_frac: payload.2,
                start_secs: payload.3,
                end_secs: payload.4,
            }
        } else {
            ChopperAction::Audition {
                segment: payload.0,
                start_frac: payload.1,
                end_frac: payload.2,
                start_secs: payload.3,
                end_secs: payload.4,
            }
        })
    }

    /// Audition action for the selected segment, if any.
    pub fn audition_selected(&self) -> Option<ChopperAction> {
        self.selected.and_then(|i| self.segment_action(i, false))
    }

    /// Insert action for the selected segment, if any.
    pub fn insert_selected(&self) -> Option<ChopperAction> {
        self.selected.and_then(|i| self.segment_action(i, true))
    }

    /// All segments as chop events, beat fields relative to beat 0
    /// using the state's beat count.
    pub fn chop_events(&self) -> Vec<ChopEvent> {
        self.chop_events_for_event(0.0, self.beats)
    }

    /// All segments as chop events for a timeline event starting at
    /// `event_start_beat`. Slice fractions are of the whole source
    /// shown in the waveform, so beat fields scale by the source
    /// length (`self.beats`), not by a possibly trimmed event length:
    /// segment events tile the source from the event start, each
    /// with its true source offset. Falls back to
    /// `event_length_beats` when the source beat count is unknown.
    pub fn chop_events_for_event(
        &self,
        event_start_beat: f32,
        event_length_beats: f32,
    ) -> Vec<ChopEvent> {
        let source_beats = if self.beats > 0.0 {
            self.beats
        } else {
            event_length_beats
        };
        let bounds = segment_boundaries(&self.slices);
        bounds
            .windows(2)
            .enumerate()
            .map(|(index, w)| ChopEvent {
                index,
                start_frac: w[0],
                end_frac: w[1],
                start_secs: w[0] * self.duration_secs,
                end_secs: w[1] * self.duration_secs,
                start_beat: event_start_beat + w[0] * source_beats,
                length_beats: (w[1] - w[0]) * source_beats,
                source_offset_beats: w[0] * source_beats,
            })
            .collect()
    }

    /// Insert action for the selected segment, then advance the
    /// selection to the next segment so repeated Insert walks the
    /// slices instead of stacking the same one. (Advancing the
    /// timeline cursor by the inserted length is the caller's part.)
    pub fn insert_and_advance(&mut self) -> Option<ChopperAction> {
        let action = self.insert_selected()?;
        if let Some(sel) = self.selected {
            if sel + 1 < self.segment_count() {
                self.selected = Some(sel + 1);
            }
        }
        self.nudge_coalesce = None;
        Some(action)
    }

    fn source_key_for(&self, title: &str, peaks: &[f32]) -> String {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for (i, peak) in peaks.iter().enumerate().step_by(16) {
            hash ^= peak.to_bits() as u64 ^ i as u64;
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        let _ = title; // key by source, not track name (rename-safe)
        format!(
            "{}|{}|{}|{hash:x}",
            self.duration_secs.to_bits(),
            self.beats.to_bits(),
            peaks.len()
        )
    }

    /// Per-source slice bookkeeping for `show_chopper`: on a source
    /// switch restore that source's markers (default quarters for a
    /// never-sliced source, not the previous track's markers the
    /// caller seeded), and record the current markers.
    fn sync_source_slices(&mut self, title: &str, peaks: &[f32]) {
        let key = self.source_key_for(title, peaks);
        if self.source_key.as_deref() != Some(key.as_str()) {
            let switching = self.source_key.is_some();
            self.source_key = Some(key.clone());
            self.pending_audition = None;
            self.nudge_coalesce = None;
            if switching {
                match self.slices_by_source.iter().find(|(k, ..)| *k == key) {
                    Some((_, slices, selected)) => {
                        self.slices = slices.clone();
                        self.selected = *selected;
                    }
                    None => {
                        self.slices = vec![0.25, 0.5, 0.75];
                        self.selected = Some(0);
                    }
                }
                self.zoom = 1.0;
                self.scroll = 0.0;
            }
        }
        if let Some(entry) = self.slices_by_source.iter_mut().find(|(k, ..)| *k == key) {
            *entry = (key, self.slices.clone(), self.selected);
        } else {
            self.slices_by_source
                .push((key, self.slices.clone(), self.selected));
            if self.slices_by_source.len() > 32 {
                self.slices_by_source.remove(0);
            }
        }
    }

    /// Keyboard control, for the caller to invoke when the chopper
    /// has focus (the show function does not consume keys itself, so
    /// global shortcuts keep working):
    ///
    /// - Left/Right: select previous/next segment and audition it.
    ///   With Shift, nudge the selected segment's start marker
    ///   instead (Ctrl makes the nudge fine).
    /// - Up/Down: zoom in/out around the selected segment.
    /// - Delete/Backspace: remove the marker at the start of the
    ///   selected segment (its end marker for the first segment).
    /// - Enter: insert the selected segment. Home/End: first/last.
    pub fn handle_key(
        &mut self,
        key: egui::Key,
        modifiers: egui::Modifiers,
    ) -> Option<ChopperAction> {
        let selected = self.selected.unwrap_or(0);
        match key {
            egui::Key::ArrowLeft | egui::Key::ArrowRight => {
                let dir = if key == egui::Key::ArrowRight {
                    1.0
                } else {
                    -1.0
                };
                if modifiers.shift {
                    // Nudge the marker that starts the selected
                    // segment; the first segment nudges its end marker.
                    let marker = if selected == 0 { 0 } else { selected - 1 };
                    let step = if modifiers.ctrl { 0.0001 } else { 0.001 };
                    let slices = normalized_slices(&self.slices);
                    let current = *slices.get(marker)?;
                    self.move_slice(marker, current + dir * step);
                    // Coalesce a burst of same-marker nudges into
                    // one undo entry (first nudge reports, rest don't).
                    if self.nudge_coalesce == Some((marker, dir as i32)) {
                        None
                    } else {
                        self.nudge_coalesce = Some((marker, dir as i32));
                        Some(ChopperAction::SlicesChanged)
                    }
                } else {
                    self.nudge_coalesce = None;
                    let next = (selected as i32 + dir as i32)
                        .clamp(0, self.segment_count() as i32 - 1)
                        as usize;
                    self.select_segment(next);
                    self.auditioning = true;
                    self.audition_selected()
                }
            }
            egui::Key::ArrowUp | egui::Key::ArrowDown => {
                let anchor = self
                    .selected_bounds()
                    .map(|(s, e)| (s + e) / 2.0)
                    .unwrap_or(0.5);
                let factor = if key == egui::Key::ArrowUp { 1.25 } else { 0.8 };
                self.zoom_by(factor, anchor);
                None
            }
            egui::Key::Delete | egui::Key::Backspace => {
                let marker = if selected == 0 { 0 } else { selected - 1 };
                self.remove_slice(marker)
                    .then_some(ChopperAction::SlicesChanged)
            }
            egui::Key::Enter => self.insert_and_advance(),
            egui::Key::Home => {
                self.nudge_coalesce = None;
                self.select_segment(0);
                self.auditioning = true;
                self.audition_selected()
            }
            egui::Key::End => {
                self.nudge_coalesce = None;
                self.select_segment(self.segment_count() - 1);
                self.auditioning = true;
                self.audition_selected()
            }
            _ => None,
        }
    }
}

/// Paint peak bins (`0.0..=1.0` amplitudes) into `rect`, showing the
/// file-fraction window `view_start..view_end`, symmetrically about
/// the centre line. Shared by the chopper and beat-map views.
fn paint_peaks(
    painter: &egui::Painter,
    rect: egui::Rect,
    peaks: &[f32],
    view_start: f32,
    view_end: f32,
    colour: egui::Color32,
) {
    let mid_y = rect.center().y;
    painter.line_segment(
        [
            egui::pos2(rect.left(), mid_y),
            egui::pos2(rect.right(), mid_y),
        ],
        egui::Stroke::new(1.0_f32, remap(egui::Color32::from_gray(0x64))),
    );
    if peaks.is_empty() || rect.width() <= 0.0 || view_end <= view_start {
        return;
    }
    let half = (rect.height() / 2.0 - 2.0).max(1.0);
    let columns = rect.width().ceil().max(1.0) as usize;
    for col in 0..columns {
        let frac0 = view_start + (view_end - view_start) * col as f32 / columns as f32;
        let frac1 = view_start + (view_end - view_start) * (col + 1) as f32 / columns as f32;
        let bin0 = ((frac0.clamp(0.0, 1.0) * peaks.len() as f32) as usize).min(peaks.len() - 1);
        let bin1 = ((frac1.clamp(0.0, 1.0) * peaks.len() as f32).ceil() as usize)
            .max(bin0 + 1)
            .min(peaks.len());
        let peak = peaks[bin0..bin1]
            .iter()
            .fold(0.0f32, |acc, p| acc.max(p.abs()))
            .clamp(0.0, 1.0);
        if !peak.is_finite() || peak <= 0.0 {
            continue;
        }
        let x = rect.left() + col as f32 + 0.5;
        let extent = (peak * half).max(0.5);
        painter.line_segment(
            [egui::pos2(x, mid_y - extent), egui::pos2(x, mid_y + extent)],
            egui::Stroke::new(1.0_f32, colour),
        );
    }
}

/// Full chopper view (reference 14): title + Insert/chop buttons, beat
/// ruler, stereo (or mono) waveform with zoom/scroll, draggable slice
/// markers, time ruler, scrollbar, and a transport row. Clicking a
/// segment selects and auditions it; double-clicking adds a marker
/// there; dragging a marker moves it; plain wheel zooms around the
/// pointer, Shift+wheel scrolls. Keyboard is left to the caller via
/// [`ChopperState::handle_key`]. Wrap in `ui.push_id` if more than
/// one chopper is shown at once.
pub fn show_chopper(
    ui: &mut egui::Ui,
    state: &mut ChopperState,
    title: &str,
    peaks: &[f32],
    peaks_right: Option<&[f32]>,
    footer_reserve: f32,
) -> Option<ChopperAction> {
    state.sync_source_slices(title, peaks);
    state.clamp_view();
    let mut action = None;
    let has_source = state.duration_secs > 0.0 && !peaks.is_empty();
    if state.auditioning {
        let now = ui.input(|i| i.time);
        match state.audition_until {
            Some(until) if now > until => {
                state.auditioning = false;
                state.audition_until = None;
            }
            None => {
                // Keyboard-started audition: arm expiry from slice length.
                if let Some((start, end)) = state.selected_bounds() {
                    state.audition_until =
                        Some(now + ((end - start) * state.duration_secs) as f64 + 0.5);
                }
            }
            _ => {}
        }
    }
    // Deferred click-audition lands here unless a double-click
    // (add marker) cancelled it in the meantime.
    if let Some((segment, since)) = state.pending_audition {
        let now = ui.input(|i| i.time);
        if now - since > 0.35 {
            state.pending_audition = None;
            state.selected = Some(segment);
            state.auditioning = true;
            state.audition_until = None;
            action = state.audition_selected();
        } else {
            ui.ctx().request_repaint();
        }
    }

    // Header left-to-right so tab order matches visual order.
    ui.horizontal(|ui| {
        ui.add(
            egui::Label::new(egui::RichText::new(format!("Chopper: {title}")).strong()).truncate(),
        );
        let spacer = (ui.available_width() - 300.0).max(0.0);
        ui.add_space(spacer);
        if ui
            .button(ph::MAGNIFYING_GLASS_MINUS)
            .on_hover_text("Zoom out")
            .clicked()
        {
            let anchor = state
                .selected_bounds()
                .map(|(s, e)| (s + e) / 2.0)
                .unwrap_or(0.5);
            state.zoom_by(1.0 / 1.5, anchor);
        }
        if ui
            .button(ph::MAGNIFYING_GLASS_PLUS)
            .on_hover_text("Zoom in")
            .clicked()
        {
            let anchor = state
                .selected_bounds()
                .map(|(s, e)| (s + e) / 2.0)
                .unwrap_or(0.5);
            state.zoom_by(1.5, anchor);
        }
        if ui
            .add_enabled(
                has_source,
                egui::Button::new(format!("{} Chop", ph::SCISSORS)),
            )
            .on_hover_text(format!(
                "Chop the selected event on {title} into one event per slice"
            ))
            .clicked()
        {
            state.nudge_coalesce = None;
            action = Some(ChopperAction::ChopToEvents(state.chop_events()));
        }
        if ui
            .add_enabled(
                has_source,
                egui::Button::new(format!("{} Insert", ph::PLUS)),
            )
            .on_hover_text("Insert selected slice at cursor and advance to the next slice (Enter)")
            .clicked()
        {
            action = state.insert_and_advance();
        }
    });
    ui.weak(format!(
        "Insert/Chop target: {title}. Double-click waveform to add a marker, drag markers to move, right-click a marker to delete it. Click a slice to audition it."
    ));
    if !has_source {
        ui.colored_label(
            egui::Color32::from_rgb(0xB0, 0x5A, 0x00),
            "No loadable audio source on this track: Insert/Chop/audition are disabled.",
        );
    }
    // Slice creation controls (previously double-click only).
    ui.horizontal_wrapped(|ui| {
        ui.label("Slices:");
        ui.add(
            egui::DragValue::new(&mut state.equal_segments)
                .range(1..=64)
                .prefix("equal "),
        );
        if ui.button("Equal slices").clicked() {
            state.set_equal_slices(state.equal_segments);
            state.nudge_coalesce = None;
            action = Some(ChopperAction::SlicesChanged);
        }
        if ui
            .add_enabled(has_source, egui::Button::new("Transient slices"))
            .on_hover_text("Place markers at detected onsets")
            .clicked()
        {
            let found = detect_transient_slices(peaks, 32);
            if found.is_empty() {
                state.slices = vec![0.25, 0.5, 0.75];
            } else {
                state.slices = found;
            }
            state.selected = Some(0);
            state.nudge_coalesce = None;
            action = Some(ChopperAction::SlicesChanged);
        }
        if ui
            .button("Add marker")
            .on_hover_text("Split the selected slice at its midpoint")
            .clicked()
        {
            if let Some((start, end)) = state.selected_bounds() {
                if state.add_slice((start + end) / 2.0).is_some() {
                    state.nudge_coalesce = None;
                    action = Some(ChopperAction::SlicesChanged);
                }
            }
        }
        let marker = state.selected.map(|sel| if sel == 0 { 0 } else { sel - 1 });
        if ui
            .add_enabled(
                marker.is_some_and(|m| m < state.slices.len()),
                egui::Button::new("Delete marker"),
            )
            .clicked()
        {
            if let Some(m) = marker {
                if state.remove_slice(m) {
                    state.nudge_coalesce = None;
                    action = Some(ChopperAction::SlicesChanged);
                }
            }
        }
        ui.weak(format!(
            "{} marker(s), {} slice(s)",
            state.slices.len(),
            state.segment_count()
        ));
    });

    let width = ui.available_width().max(80.0);
    let (beat_ruler, _) = ui.allocate_exact_size(egui::vec2(width, 14.0), egui::Sense::hover());
    // Waveform fills whatever height the dock/window gives it,
    // leaving room for the rulers/scrollbar/footer below it plus any
    // footer the caller draws after us (window sliders).
    let wave_h = (ui.available_height() - 56.0 - footer_reserve).max(40.0);
    let (wave, wave_resp) =
        ui.allocate_exact_size(egui::vec2(width, wave_h), egui::Sense::click_and_drag());
    let (time_ruler, _) = ui.allocate_exact_size(egui::vec2(width, 14.0), egui::Sense::hover());
    let (scrollbar, scroll_resp) =
        ui.allocate_exact_size(egui::vec2(width, 12.0), egui::Sense::click_and_drag());

    // Wheel: plain zooms (app-wide semantics), Shift scrolls.
    if wave_resp.hovered() {
        let (delta, shift) = ui.input(|i| (i.smooth_scroll_delta.y, i.modifiers.shift));
        if delta != 0.0 {
            if shift {
                state.scroll_by(-delta / width * chopper_visible_span(state.zoom));
            } else if let Some(pos) = wave_resp.hover_pos() {
                let anchor = state.x_to_frac(pos.x, wave);
                state.zoom_by((delta * 0.002).exp(), anchor);
            }
        }
    }

    // Marker dragging / segment click / double-click to add.
    if wave_resp.drag_started() {
        if let Some(pos) = wave_resp.interact_pointer_pos() {
            state.drag_slice = state.slice_at_x(pos.x, wave, 5.0);
            if let Some(marker) = state.drag_slice {
                state.selected = Some(marker + 1);
            }
        }
    }
    if wave_resp.dragged() {
        if let (Some(marker), Some(pos)) = (state.drag_slice, wave_resp.interact_pointer_pos()) {
            let frac = state.x_to_frac(pos.x, wave);
            state.move_slice(marker, frac);
        }
    }
    if wave_resp.drag_stopped() && state.drag_slice.take().is_some() {
        action = Some(ChopperAction::SlicesChanged);
    }
    if wave_resp.clicked() || wave_resp.drag_started() {
        state.focused = true;
        state.nudge_coalesce = None;
    }
    if wave_resp.double_clicked() {
        // Adding a marker must not first audition the segment.
        state.pending_audition = None;
        if let Some(pos) = wave_resp.interact_pointer_pos() {
            let frac = state.x_to_frac(pos.x, wave);
            if state.add_slice(frac).is_some() {
                action = Some(ChopperAction::SlicesChanged);
            }
        }
    } else if wave_resp.clicked() && has_source {
        if let Some(pos) = wave_resp.interact_pointer_pos() {
            let frac = state.x_to_frac(pos.x, wave);
            let segment = chopper_segment_at(&state.slices, frac);
            state.selected = Some(segment);
            // Deferred: a second click turns this into add-marker.
            state.pending_audition = Some((segment, ui.input(|i| i.time)));
            ui.ctx().request_repaint();
        }
    }
    if wave_resp.secondary_clicked() {
        if let Some(pos) = wave_resp.interact_pointer_pos() {
            if let Some(marker) = state.slice_at_x(pos.x, wave, 6.0) {
                if state.remove_slice(marker) {
                    state.nudge_coalesce = None;
                    action = Some(ChopperAction::SlicesChanged);
                }
            }
        }
    }
    let hover_cursor = if wave_resp
        .hover_pos()
        .is_some_and(|pos| state.slice_at_x(pos.x, wave, 5.0).is_some())
    {
        egui::CursorIcon::ResizeHorizontal
    } else {
        egui::CursorIcon::Crosshair
    };
    wave_resp.on_hover_cursor(hover_cursor);

    // Scrollbar: thumb width is the visible span; drag or click to move.
    if (scroll_resp.dragged() || scroll_resp.clicked()) && state.zoom > 1.0 {
        if let Some(pos) = scroll_resp.interact_pointer_pos() {
            let span = chopper_visible_span(state.zoom);
            state.scroll = (pos.x - scrollbar.left()) / scrollbar.width() - span / 2.0;
            state.clamp_view();
        }
    }

    // ---- Painting -------------------------------------------------
    let (view_left, view_right) = state.visible_range();
    let painter = ui.painter_at(wave.union(beat_ruler).union(time_ruler));
    painter.rect_filled(wave, 0.0, palette().timeline_bg);

    // Selected segment tint.
    if let Some((start, end)) = state.selected_bounds() {
        let tint = egui::Rect::from_min_max(
            egui::pos2(state.frac_to_x(start, wave).max(wave.left()), wave.top()),
            egui::pos2(state.frac_to_x(end, wave).min(wave.right()), wave.bottom()),
        );
        if tint.width() > 0.0 {
            painter.rect_filled(
                tint,
                0.0,
                egui::Color32::from_rgba_unmultiplied(
                    CHOPPER_SELECTION.r(),
                    CHOPPER_SELECTION.g(),
                    CHOPPER_SELECTION.b(),
                    90,
                ),
            );
        }
    }

    // Beat grid + ruler labels (only when the beat count is known).
    if state.beats > 0.0 {
        let px_per_beat = wave.width() / ((view_right - view_left) * state.beats);
        let first_beat = (view_left * state.beats).floor() as i32;
        // Cap the iteration span: beats is sanitised, but a huge
        // beat count at zoom 1 would still iterate 1e6 times/frame.
        let last_beat =
            ((view_right * state.beats).ceil() as i32).min(first_beat.saturating_add(4096));
        for beat in first_beat..=last_beat {
            if beat < 0 || beat as f32 > state.beats {
                continue;
            }
            let x = state.frac_to_x(beat as f32 / state.beats, wave);
            if x < wave.left() || x > wave.right() {
                continue;
            }
            let is_bar = beat % state.beats_per_bar.max(1) as i32 == 0;
            painter.line_segment(
                [egui::pos2(x, wave.top()), egui::pos2(x, wave.bottom())],
                egui::Stroke::new(
                    1.0_f32,
                    if is_bar {
                        remap(egui::Color32::from_gray(0xA0))
                    } else {
                        remap(egui::Color32::from_gray(0xD8))
                    },
                ),
            );
            if px_per_beat >= 34.0 || (is_bar && px_per_beat >= 12.0) {
                painter.text(
                    egui::pos2(x + 2.0, beat_ruler.top()),
                    egui::Align2::LEFT_TOP,
                    format_measure_beat(beat as f32, state.beats_per_bar),
                    egui::FontId::proportional(9.0),
                    palette().text,
                );
            }
        }
    }

    // Waveform lane(s).
    match peaks_right {
        Some(right) => {
            let lane_h = wave.height() / 2.0;
            let top = egui::Rect::from_min_size(wave.min, egui::vec2(wave.width(), lane_h));
            let bottom =
                egui::Rect::from_min_size(egui::pos2(wave.left(), wave.top() + lane_h), top.size());
            paint_peaks(&painter, top, peaks, view_left, view_right, CHOPPER_WAVE);
            paint_peaks(&painter, bottom, right, view_left, view_right, CHOPPER_WAVE);
            painter.line_segment(
                [
                    egui::pos2(wave.left(), wave.top() + lane_h),
                    egui::pos2(wave.right(), wave.top() + lane_h),
                ],
                egui::Stroke::new(1.0_f32, remap(egui::Color32::from_gray(0x64))),
            );
        }
        None => paint_peaks(&painter, wave, peaks, view_left, view_right, CHOPPER_WAVE),
    }

    // Slice markers with flags.
    for frac in normalized_slices(&state.slices) {
        let x = state.frac_to_x(frac, wave);
        if x < wave.left() - 8.0 || x > wave.right() + 8.0 {
            continue;
        }
        painter.line_segment(
            [egui::pos2(x, wave.top()), egui::pos2(x, wave.bottom())],
            egui::Stroke::new(1.0_f32, SLICE_MARKER),
        );
        painter.add(egui::Shape::convex_polygon(
            vec![
                egui::pos2(x, wave.top()),
                egui::pos2(x + 7.0, wave.top()),
                egui::pos2(x, wave.top() + 7.0),
            ],
            LOOP_HANDLE,
            egui::Stroke::new(1.0_f32, remap(egui::Color32::from_gray(0x64))),
        ));
    }
    painter.rect_stroke(
        wave,
        0.0,
        egui::Stroke::new(1.0_f32, remap(egui::Color32::from_gray(0xA0))),
        egui::StrokeKind::Inside,
    );
    if state.focused {
        painter.rect_stroke(
            wave.expand(1.0),
            0.0,
            egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(0x1B, 0x4F, 0x9E)),
            egui::StrokeKind::Outside,
        );
    }

    // Time ruler labels, stepped to a readable interval.
    if state.duration_secs > 0.0 {
        let visible_secs = (view_right - view_left) * state.duration_secs;
        let step = [0.05f32, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0]
            .into_iter()
            .find(|s| visible_secs / s <= 8.0)
            .unwrap_or(60.0);
        let mut t = (view_left * state.duration_secs / step).ceil() * step;
        let mut guard = 0;
        while t <= view_right * state.duration_secs && guard < 64 {
            guard += 1;
            let x = state.frac_to_x(t / state.duration_secs, wave);
            painter.line_segment(
                [
                    egui::pos2(x, time_ruler.top()),
                    egui::pos2(x, time_ruler.top() + 4.0),
                ],
                egui::Stroke::new(1.0_f32, remap(egui::Color32::from_gray(0x64))),
            );
            painter.text(
                egui::pos2(x + 2.0, time_ruler.top() + 3.0),
                egui::Align2::LEFT_TOP,
                format_time_hms(t),
                egui::FontId::proportional(9.0),
                palette().text,
            );
            t += step;
        }
    }

    // Scrollbar track + thumb.
    let sb_painter = ui.painter_at(scrollbar);
    sb_painter.rect_filled(scrollbar, 0.0, remap(egui::Color32::from_gray(0xE8)));
    let span = chopper_visible_span(state.zoom);
    let thumb = egui::Rect::from_min_size(
        egui::pos2(
            scrollbar.left() + view_left * scrollbar.width(),
            scrollbar.top() + 1.0,
        ),
        egui::vec2(
            (span * scrollbar.width()).max(16.0),
            scrollbar.height() - 2.0,
        ),
    );
    sb_painter.rect_filled(thumb, 2.0, remap(egui::Color32::from_gray(0xB0)));

    // Transport row + position readout (reference bottom strip).
    ui.horizontal(|ui| {
        if ui
            .add_enabled(has_source, egui::Button::new(ph::PLAY))
            .on_hover_text("Audition selected slice")
            .clicked()
        {
            state.pending_audition = None;
            state.auditioning = true;
            state.audition_until = None;
            action = state.audition_selected();
        }
        if ui
            .add_enabled(state.auditioning, egui::Button::new(ph::STOP))
            .on_hover_text("Stop slice audition (does not stop timeline playback)")
            .clicked()
        {
            state.auditioning = false;
            state.audition_until = None;
            state.pending_audition = None;
            action = Some(ChopperAction::StopAudition);
        }
        if ui
            .add_enabled(has_source, egui::Button::new(ph::SKIP_BACK))
            .on_hover_text("First slice")
            .clicked()
        {
            state.select_segment(0);
            state.auditioning = true;
            state.audition_until = None;
            action = state.audition_selected();
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let readout = match (state.selected, state.selected_bounds()) {
                (Some(sel), Some((start, end))) => {
                    let pos = if state.beats > 0.0 {
                        format_measure_beat(start * state.beats, state.beats_per_bar)
                    } else {
                        format_time_hms(start * state.duration_secs)
                    };
                    format!(
                        "Slice {}/{} at {} ({:.2}s)",
                        sel + 1,
                        state.segment_count(),
                        pos,
                        (end - start) * state.duration_secs
                    )
                }
                _ => "-".to_string(),
            };
            ui.add(egui::Label::new(readout).selectable(false));
        });
    });

    state.sync_source_slices(title, peaks);
    action
}

// ---------------------------------------------------------------------------
// Beat-map wizard (reference 15a-15e)
// ---------------------------------------------------------------------------

/// Wizard pages, in order. The reference shows an intro page (15a),
/// three numbered steps (15b downbeat, 15c measure length, 15d inspect
/// measures) and a finish page (15e); file selection lives on the
/// intro page here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BeatMapStep {
    /// Intro / file select: use the wizard? auto-start for long files?
    FileSelect,
    /// Step 1: place the first downbeat (drag, click, or tap).
    Downbeat,
    /// Step 2: verify the length of one measure / tempo.
    MeasureLength,
    /// Step 3: inspect each measure against the computed grid.
    GridVerify,
    /// Finish page: summary plus the three option checkboxes.
    Finish,
}

impl BeatMapStep {
    pub const ALL: [BeatMapStep; 5] = [
        BeatMapStep::FileSelect,
        BeatMapStep::Downbeat,
        BeatMapStep::MeasureLength,
        BeatMapStep::GridVerify,
        BeatMapStep::Finish,
    ];

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|s| *s == self).unwrap_or(0)
    }

    pub fn title(self) -> &'static str {
        match self {
            BeatMapStep::FileSelect => "Beat Map Wizard",
            BeatMapStep::Downbeat => "Step 1 - First downbeat",
            BeatMapStep::MeasureLength => "Step 2 - Measure length",
            BeatMapStep::GridVerify => "Step 3 - Inspect measures",
            BeatMapStep::Finish => "Finished",
        }
    }
}

/// One computed grid line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BeatGridLine {
    /// Time in seconds into the file.
    pub secs: f64,
    /// 1-based measure number (measure 1 starts at the downbeat).
    pub measure: usize,
    /// 0-based beat within the measure.
    pub beat_in_measure: u32,
    /// True on measure starts.
    pub is_downbeat: bool,
}

/// Result handed to the caller when the wizard finishes.
#[derive(Clone, Debug, PartialEq)]
pub struct BeatMapResult {
    /// File name the map belongs to.
    pub file_name: String,
    /// Detected/verified tempo.
    pub tempo_bpm: f64,
    /// First downbeat, seconds into the file.
    pub downbeat_offset_secs: f64,
    /// Length of one measure in seconds.
    pub measure_secs: f64,
    pub beats_per_measure: u32,
    /// Every beat time in seconds, from the first grid beat at or
    /// after 0 (grid extended backwards from the downbeat) to the end
    /// of the file. Matches the `Vec<f32>` beat-map shape tracks use.
    pub beats: Vec<f32>,
    /// Beats from the downbeat to the end of the file (fractional).
    pub total_beats: f64,
    /// Whole measures from the downbeat to the end of the file.
    pub measures: usize,
    /// Finish-page options. `write_loop_metadata` asks the caller to
    /// save the beat-map information with the file (loop metadata).
    pub change_project_tempo: bool,
    pub preserve_pitch: bool,
    pub write_loop_metadata: bool,
}

/// What [`show_beat_map_wizard`] asks the caller to do.
#[derive(Clone, Debug, PartialEq)]
pub enum BeatMapAction {
    /// Open a file picker; report the choice back with
    /// [`BeatMapWizard::set_file`].
    BrowseFile,
    /// Play `start_secs..end_secs` of the file, with metronome clicks
    /// on the grid if `metronome` is set.
    Preview {
        start_secs: f64,
        end_secs: f64,
        metronome: bool,
    },
    /// Stop preview playback.
    StopPreview,
    /// The user answered "No" on the intro page: add the file without
    /// beat mapping.
    Declined,
    /// Wizard cancelled; discard it.
    Cancelled,
    /// Wizard finished with this result.
    Finished(BeatMapResult),
}

/// Tempo from tap times (seconds, any monotonic clock): median
/// interval, outliers outside 0.5x-1.5x of the median discarded, mean
/// of the rest. `None` with fewer than two taps or no sane interval.
pub fn tap_tempo(taps: &[f64]) -> Option<f64> {
    let mut intervals: Vec<f64> = taps
        .windows(2)
        .map(|w| w[1] - w[0])
        .filter(|d| d.is_finite() && *d > 0.05 && *d < 4.0)
        .collect();
    if intervals.is_empty() {
        return None;
    }
    intervals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let median = intervals[intervals.len() / 2];
    let kept: Vec<f64> = intervals
        .into_iter()
        .filter(|d| *d >= median * 0.5 && *d <= median * 1.5)
        .collect();
    if kept.is_empty() {
        return None;
    }
    let mean = kept.iter().sum::<f64>() / kept.len() as f64;
    (mean > 0.0).then_some(60.0 / mean)
}

/// Measure length in seconds for a tempo and meter.
pub fn measure_secs_for_tempo(tempo_bpm: f64, beats_per_measure: u32) -> f64 {
    if tempo_bpm > 0.0 && tempo_bpm.is_finite() {
        beats_per_measure.max(1) as f64 * 60.0 / tempo_bpm
    } else {
        0.0
    }
}

/// Tempo implied by a measure length and meter.
pub fn tempo_for_measure_secs(measure_secs: f64, beats_per_measure: u32) -> f64 {
    if measure_secs > 0.0 && measure_secs.is_finite() {
        beats_per_measure.max(1) as f64 * 60.0 / measure_secs
    } else {
        0.0
    }
}

/// Computed beat grid for a downbeat/measure/meter over a file.
/// Lines before the downbeat are omitted; measure 1 starts there.
pub fn beat_grid_lines(
    downbeat_secs: f64,
    measure_secs: f64,
    beats_per_measure: u32,
    duration_secs: f64,
) -> Vec<BeatGridLine> {
    let beats_per_measure = beats_per_measure.max(1);
    if !(measure_secs > 0.0
        && measure_secs.is_finite()
        && duration_secs > 0.0
        && duration_secs.is_finite()
        && downbeat_secs.is_finite())
    {
        return Vec::new();
    }
    let beat_secs = measure_secs / beats_per_measure as f64;
    let mut lines = Vec::new();
    let mut beat = 0usize;
    loop {
        let secs = downbeat_secs + beat as f64 * beat_secs;
        if secs > duration_secs + 1e-9 {
            break;
        }
        lines.push(BeatGridLine {
            secs,
            measure: beat / beats_per_measure as usize + 1,
            beat_in_measure: (beat % beats_per_measure as usize) as u32,
            is_downbeat: beat.is_multiple_of(beats_per_measure as usize),
        });
        beat += 1;
        if beat > 1_000_000 {
            break; // pathological measure length; never loop forever
        }
    }
    lines
}

/// Beat-map wizard state machine. Pure transitions
/// ([`advance`](BeatMapWizard::advance) / [`retreat`](BeatMapWizard::retreat)),
/// tap-tempo and grid math, and a [`finish`](BeatMapWizard::finish)
/// that produces a [`BeatMapResult`]; [`show_beat_map_wizard`] renders
/// one page at a time and reports playback/file/finish as actions.
#[derive(Clone, Debug, PartialEq)]
pub struct BeatMapWizard {
    pub step: BeatMapStep,
    pub file_name: String,
    pub duration_secs: f64,
    /// Intro page: run the wizard on this file?
    pub use_wizard: bool,
    /// Intro checkbox; the caller seeds it from preferences and
    /// persists changes when the wizard closes.
    pub auto_start_long_files: bool,
    /// First downbeat, seconds into the file.
    pub downbeat_secs: f64,
    pub beats_per_measure: u32,
    /// Length of one measure; kept in sync with `tempo_bpm`.
    pub measure_secs: f64,
    pub tempo_bpm: f64,
    /// Metronome click during preview (steps 2-3 checkbox).
    pub metronome: bool,
    /// Measure being inspected on the grid-verify page, 1-based.
    pub verify_measure: usize,
    /// Finish-page options (see [`BeatMapResult`]).
    pub change_project_tempo: bool,
    pub preserve_pitch: bool,
    pub save_with_file: bool,
    /// Tap times for tap tempo (caller's clock; see `tap`).
    pub taps: Vec<f64>,
    /// Last validation error, shown by the UI.
    pub error: Option<String>,
    /// Measure-edge drag in progress (measure-length page).
    drag_measure_edge: bool,
    /// Browse clicked once on an already-targeted wizard; browsing
    /// retargets to a new file/track, so it needs confirmation.
    browse_confirm: bool,
    /// Preview playback started here (ui time + file position), for
    /// tap-along sync and to keep Stop from killing other playback.
    preview_started_at: Option<f64>,
    preview_start_secs: f64,
    preview_end_secs: f64,
    /// Waveform zoom window in seconds for downbeat/measure pages;
    /// `None` = whole file.
    zoom_window_secs: Option<f64>,
}

impl BeatMapWizard {
    /// New wizard for a file, defaulting to 120 BPM in 4/4 with the
    /// downbeat at 0. Seed a detector estimate with
    /// [`with_estimate`](Self::with_estimate) when one is available.
    pub fn new(file_name: impl Into<String>, duration_secs: f64) -> Self {
        let mut wiz = Self {
            step: BeatMapStep::FileSelect,
            file_name: file_name.into(),
            duration_secs: if duration_secs.is_finite() {
                duration_secs.clamp(0.0, 1_000_000.0)
            } else {
                0.0
            },
            use_wizard: true,
            auto_start_long_files: true,
            downbeat_secs: 0.0,
            beats_per_measure: 4,
            measure_secs: 0.0,
            tempo_bpm: 120.0,
            metronome: true,
            verify_measure: 1,
            // Destructive/side-effecting options default OFF: Finish
            // must not rewrite the source file or change project
            // tempo unless the user explicitly opts in.
            change_project_tempo: false,
            preserve_pitch: false,
            save_with_file: false,
            taps: Vec::new(),
            error: None,
            drag_measure_edge: false,
            browse_confirm: false,
            preview_started_at: None,
            preview_start_secs: 0.0,
            preview_end_secs: 0.0,
            zoom_window_secs: None,
        };
        wiz.measure_secs = measure_secs_for_tempo(wiz.tempo_bpm, wiz.beats_per_measure);
        wiz
    }

    /// New wizard seeded with a detected downbeat/tempo estimate.
    pub fn with_estimate(
        file_name: impl Into<String>,
        duration_secs: f64,
        downbeat_secs: f64,
        tempo_bpm: f64,
        beats_per_measure: u32,
    ) -> Self {
        let mut wiz = Self::new(file_name, duration_secs);
        wiz.beats_per_measure = beats_per_measure.max(1);
        wiz.set_downbeat(downbeat_secs);
        wiz.set_tempo_bpm(tempo_bpm);
        wiz
    }

    /// Report a newly picked file (answer to
    /// [`BeatMapAction::BrowseFile`]); resets position/measure.
    pub fn set_file(&mut self, file_name: impl Into<String>, duration_secs: f64) {
        self.file_name = file_name.into();
        self.duration_secs = if duration_secs.is_finite() {
            duration_secs.clamp(0.0, 1_000_000.0)
        } else {
            0.0
        };
        self.downbeat_secs = 0.0;
        self.taps.clear();
        self.verify_measure = 1;
        self.error = None;
        self.set_tempo_bpm(self.tempo_bpm);
    }

    pub fn set_downbeat(&mut self, secs: f64) {
        self.downbeat_secs = if secs.is_finite() {
            secs.clamp(0.0, self.duration_secs.max(0.0))
        } else {
            0.0
        };
    }

    /// Set tempo, deriving the measure length.
    pub fn set_tempo_bpm(&mut self, tempo_bpm: f64) {
        if tempo_bpm.is_finite() && tempo_bpm > 0.0 {
            self.tempo_bpm = tempo_bpm.clamp(20.0, 400.0);
            self.measure_secs = measure_secs_for_tempo(self.tempo_bpm, self.beats_per_measure);
        }
    }

    /// Set measure length, deriving the tempo.
    pub fn set_measure_secs(&mut self, measure_secs: f64) {
        if measure_secs.is_finite() && measure_secs > 0.0 {
            self.measure_secs = measure_secs;
            self.tempo_bpm =
                tempo_for_measure_secs(measure_secs, self.beats_per_measure).clamp(20.0, 400.0);
            // Re-derive so the pair stays exactly consistent after
            // clamping the tempo.
            self.measure_secs = measure_secs_for_tempo(self.tempo_bpm, self.beats_per_measure);
        }
    }

    pub fn set_beats_per_measure(&mut self, beats_per_measure: u32) {
        self.beats_per_measure = beats_per_measure.clamp(1, 16);
        self.set_tempo_bpm(self.tempo_bpm);
    }

    /// Register a tap at time `now_secs` on any monotonic clock
    /// (e.g. `ui.input(|i| i.time)`). A gap over 4 s starts a new
    /// tap sequence. Updates the tempo once two taps exist and
    /// returns it. Use [`tap_at_file_position`](Self::tap_at_file_position)
    /// instead when tapping along to playback.
    pub fn tap(&mut self, now_secs: f64) -> Option<f64> {
        if !now_secs.is_finite() {
            return None;
        }
        if let Some(&last) = self.taps.last() {
            if now_secs - last > 4.0 || now_secs <= last {
                self.taps.clear();
            }
        }
        self.taps.push(now_secs);
        if self.taps.len() > 16 {
            self.taps.remove(0);
        }
        let tempo = tap_tempo(&self.taps)?;
        self.set_tempo_bpm(tempo);
        Some(self.tempo_bpm)
    }

    /// Tap along to playback: `file_secs` is the playhead position.
    /// The first tap of a sequence also places the downbeat there.
    /// Do not mix with [`tap`](Self::tap)'s clock in one sequence.
    pub fn tap_at_file_position(&mut self, file_secs: f64) -> Option<f64> {
        let fresh = match self.taps.last() {
            Some(&last) => file_secs - last > 4.0 || file_secs <= last,
            None => true,
        };
        if fresh {
            self.set_downbeat(file_secs);
        }
        self.tap(file_secs)
    }

    /// Reset button (downbeat page): downbeat to 0, taps cleared.
    pub fn reset_downbeat(&mut self) {
        self.downbeat_secs = 0.0;
        self.taps.clear();
    }

    /// Whole measures from the downbeat to the end of the file
    /// (at least 1 when a duration is known).
    pub fn measure_count(&self) -> usize {
        if !(self.measure_secs > 0.0 && self.measure_secs.is_finite())
            || !self.duration_secs.is_finite()
            || !self.downbeat_secs.is_finite()
            || self.duration_secs <= self.downbeat_secs
        {
            return 1;
        }
        (((self.duration_secs - self.downbeat_secs) / self.measure_secs).ceil() as usize).max(1)
    }

    /// `(start, end)` seconds of 1-based measure `measure`, end
    /// clamped to the file duration.
    pub fn measure_range(&self, measure: usize) -> (f64, f64) {
        let measure = measure.max(1);
        let start = self.downbeat_secs + (measure - 1) as f64 * self.measure_secs;
        let end = (start + self.measure_secs).min(self.duration_secs.max(start));
        (start, end)
    }

    /// Computed grid lines for the current settings.
    pub fn grid_lines(&self) -> Vec<BeatGridLine> {
        beat_grid_lines(
            self.downbeat_secs,
            self.measure_secs,
            self.beats_per_measure,
            self.duration_secs,
        )
    }

    /// Why the current page cannot advance, if it cannot.
    pub fn validation_error(&self) -> Option<String> {
        match self.step {
            BeatMapStep::FileSelect | BeatMapStep::Downbeat => {
                if self.duration_secs <= 0.0 {
                    Some("Choose an audio file first.".to_string())
                } else if self.downbeat_secs >= self.duration_secs {
                    Some("The downbeat must be inside the file.".to_string())
                } else {
                    None
                }
            }
            BeatMapStep::MeasureLength | BeatMapStep::GridVerify | BeatMapStep::Finish => {
                if self.duration_secs <= 0.0 {
                    Some("Choose an audio file first.".to_string())
                } else if !(20.0..=400.0).contains(&self.tempo_bpm) || self.measure_secs <= 0.0 {
                    Some("Tempo must be between 20 and 400 BPM.".to_string())
                } else if self.downbeat_secs >= self.duration_secs {
                    Some("The downbeat must be inside the file.".to_string())
                } else {
                    // A partial final measure is allowed (short
                    // loops): the UI warns, but Next/Finish work.
                    None
                }
            }
        }
    }

    pub fn can_advance(&self) -> bool {
        self.validation_error().is_none()
    }

    /// Move to the next page if valid; records `error` otherwise.
    pub fn advance(&mut self) -> bool {
        if let Some(error) = self.validation_error() {
            self.error = Some(error);
            return false;
        }
        self.error = None;
        let next = (self.step.index() + 1).min(BeatMapStep::ALL.len() - 1);
        self.step = BeatMapStep::ALL[next];
        if self.step == BeatMapStep::GridVerify {
            self.verify_measure = self.verify_measure.clamp(1, self.measure_count());
        }
        true
    }

    /// Move to the previous page (no-op on the first).
    pub fn retreat(&mut self) -> bool {
        let index = self.step.index();
        if index == 0 {
            return false;
        }
        self.step = BeatMapStep::ALL[index - 1];
        self.error = None;
        true
    }

    /// Warning (not a blocker) when less than one full measure fits
    /// after the downbeat.
    pub fn partial_measure_warning(&self) -> Option<String> {
        if self.duration_secs > 0.0
            && self.downbeat_secs < self.duration_secs
            && self.downbeat_secs + self.measure_secs > self.duration_secs + 1e-9
        {
            Some(format!(
                "Only {:.2}s after the downbeat: the final measure will be partial.",
                self.duration_secs - self.downbeat_secs
            ))
        } else {
            None
        }
    }

    /// Visible waveform window `(start_secs, end_secs)` centred on
    /// `centre_secs` at the current zoom (whole file when unzoomed).
    pub fn zoom_window(&self, centre_secs: f64) -> (f64, f64) {
        let duration = self.duration_secs.max(0.0);
        match self.zoom_window_secs {
            Some(window) if window > 0.0 && window.is_finite() && window < duration => {
                let centre = if centre_secs.is_finite() {
                    centre_secs
                } else {
                    duration / 2.0
                };
                let start = (centre - window / 2.0).clamp(0.0, duration - window);
                (start, start + window)
            }
            _ => (0.0, duration),
        }
    }

    /// Zoom the waveform window in/out around the current window
    /// (factor < 1 zooms in). Zooming out past the file = whole file.
    pub fn zoom_waveform(&mut self, factor: f64) {
        if self.duration_secs <= 0.0 || !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let current = self.zoom_window_secs.unwrap_or(self.duration_secs);
        let next = current * factor;
        self.zoom_window_secs = if next >= self.duration_secs {
            None
        } else {
            Some(next.max(0.05))
        };
    }

    /// Note preview start (ui clock + file position) for tap-along.
    pub fn note_preview_started(&mut self, now_secs: f64, file_secs: f64, end_secs: f64) {
        self.preview_started_at = Some(now_secs);
        self.preview_start_secs = file_secs;
        self.preview_end_secs = end_secs;
    }

    /// Clear preview state once playback should have finished.
    pub fn expire_preview(&mut self, now_secs: f64) {
        if let Some(started) = self.preview_started_at {
            if now_secs > started + (self.preview_end_secs - self.preview_start_secs).max(0.0) + 0.5
            {
                self.preview_started_at = None;
            }
        }
    }

    pub fn note_preview_stopped(&mut self) {
        self.preview_started_at = None;
    }

    pub fn previewing(&self) -> bool {
        self.preview_started_at.is_some()
    }

    /// Tap button: during preview, tap at the estimated playhead
    /// position (first tap places the downbeat there); otherwise a
    /// plain tap-tempo tap. Returns tempo once known.
    pub fn tap_button(&mut self, now_secs: f64) -> Option<f64> {
        match self.preview_started_at {
            Some(started) => {
                let file_pos = self.preview_start_secs + (now_secs - started).max(0.0);
                if file_pos <= self.duration_secs {
                    self.tap_at_file_position(file_pos)
                } else {
                    self.preview_started_at = None;
                    self.tap(now_secs)
                }
            }
            None => self.tap(now_secs),
        }
    }

    /// Modal keyboard: Esc cancels, Enter advances/finishes (or
    /// continues without mapping when "No" is chosen).
    pub fn key_action(&mut self, key: egui::Key) -> Option<BeatMapAction> {
        match key {
            egui::Key::Escape => Some(BeatMapAction::Cancelled),
            egui::Key::Enter => match self.step {
                BeatMapStep::Finish => match self.finish() {
                    Some(result) => Some(BeatMapAction::Finished(result)),
                    None => {
                        self.error = self.validation_error();
                        None
                    }
                },
                BeatMapStep::FileSelect if !self.use_wizard => Some(BeatMapAction::Declined),
                _ => {
                    self.advance();
                    None
                }
            },
            _ => None,
        }
    }

    /// Produce the final result, or `None` if the settings are not
    /// valid (see [`validation_error`](Self::validation_error)).
    pub fn finish(&self) -> Option<BeatMapResult> {
        if self.validation_error().is_some() {
            return None;
        }
        let beat_secs = self.measure_secs / self.beats_per_measure.max(1) as f64;
        // Extend the grid backwards from the downbeat to >= 0 so the
        // beat list covers the whole file.
        let back = (self.downbeat_secs / beat_secs).floor();
        let first = self.downbeat_secs - back * beat_secs;
        let mut beats = Vec::new();
        let mut t = first;
        while t <= self.duration_secs + 1e-9 && beats.len() <= 1_000_000 {
            beats.push(t as f32);
            t += beat_secs;
        }
        let total_beats = (self.duration_secs - self.downbeat_secs) / beat_secs;
        Some(BeatMapResult {
            file_name: self.file_name.clone(),
            tempo_bpm: self.tempo_bpm,
            downbeat_offset_secs: self.downbeat_secs,
            measure_secs: self.measure_secs,
            beats_per_measure: self.beats_per_measure,
            beats,
            total_beats,
            measures: self.measure_count(),
            change_project_tempo: self.change_project_tempo,
            preserve_pitch: self.preserve_pitch,
            write_loop_metadata: self.save_with_file,
        })
    }
}

/// Waveform strip for the wizard pages: peaks over the file-fraction
/// window `view`, with an optional teal region and grid markers drawn
/// by the caller through `decorate`. Returns the interact response.
fn beat_map_wave(
    ui: &mut egui::Ui,
    peaks: &[f32],
    view: (f32, f32),
    region: Option<(f32, f32)>,
    id_salt: &str,
) -> (egui::Rect, egui::Response) {
    let width = ui.available_width().max(80.0);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, 150.0), egui::Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, palette().timeline_bg);
    let frac_x =
        |frac: f32| rect.left() + (frac - view.0) / (view.1 - view.0).max(1e-6) * rect.width();
    // Two lanes (reference stereo pane); peaks are a mono mix, so
    // both lanes show the same envelope.
    let lanes = [
        egui::Rect::from_min_max(rect.left_top(), egui::pos2(rect.right(), rect.center().y)),
        egui::Rect::from_min_max(
            egui::pos2(rect.left(), rect.center().y),
            rect.right_bottom(),
        ),
    ];
    if let Some((start, end)) = region {
        let region_rect = egui::Rect::from_min_max(
            egui::pos2(frac_x(start).clamp(rect.left(), rect.right()), rect.top()),
            egui::pos2(frac_x(end).clamp(rect.left(), rect.right()), rect.bottom()),
        );
        painter.rect_filled(region_rect, 0.0, BEATMAP_FILL);
        // White waveform inside the region, teal outside (reference).
        for lane in lanes {
            paint_peaks(&painter, lane, peaks, view.0, view.1, BEATMAP_FILL);
            let clip = painter.with_clip_rect(region_rect);
            paint_peaks(&clip, lane, peaks, view.0, view.1, palette().event_waveform);
        }
    } else {
        for lane in lanes {
            paint_peaks(&painter, lane, peaks, view.0, view.1, BEATMAP_FILL);
        }
    }
    painter.line_segment(
        [
            egui::pos2(rect.left(), rect.center().y),
            egui::pos2(rect.right(), rect.center().y),
        ],
        egui::Stroke::new(1.0_f32, remap(egui::Color32::from_gray(0x64))),
    );
    painter.rect_stroke(
        rect,
        0.0,
        egui::Stroke::new(1.0_f32, remap(egui::Color32::from_gray(0xA0))),
        egui::StrokeKind::Inside,
    );
    let _ = id_salt; // ids come from allocation order; see push_id note
    (rect, response)
}

fn downbeat_flag(painter: &egui::Painter, x: f32, rect: egui::Rect, label: &str) {
    painter.line_segment(
        [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
        egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(0x00, 0x00, 0x8B)),
    );
    let text_rect = painter.text(
        egui::pos2(x + 3.0, rect.top() + 2.0),
        egui::Align2::LEFT_TOP,
        label,
        egui::FontId::proportional(10.0),
        egui::Color32::WHITE,
    );
    painter.rect_filled(
        text_rect.expand(2.0),
        0.0,
        egui::Color32::from_rgb(0x00, 0x00, 0x8B),
    );
    painter.text(
        egui::pos2(x + 3.0, rect.top() + 2.0),
        egui::Align2::LEFT_TOP,
        label,
        egui::FontId::proportional(10.0),
        egui::Color32::WHITE,
    );
}

/// Orange banner strip across the top of every wizard page
/// (reference 15a-15e), drawn in Alkali branding.
fn beat_map_banner(ui: &mut egui::Ui) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 44.0), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    // Horizontal orange gradient bands.
    let bands = 24;
    for i in 0..bands {
        let t = i as f32 / bands as f32;
        let x0 = rect.left() + rect.width() * t;
        let x1 = rect.left() + rect.width() * (t + 1.0 / bands as f32);
        let colour = egui::Color32::from_rgb(
            (0xF5 as f32 - t * 0x30 as f32) as u8,
            (0xA0 as f32 + (t - 0.5).abs() * -0x30 as f32) as u8,
            0x10,
        );
        painter.rect_filled(
            egui::Rect::from_min_max(egui::pos2(x0, rect.top()), egui::pos2(x1, rect.bottom())),
            egui::CornerRadius::ZERO,
            colour,
        );
    }
    painter.text(
        egui::pos2(rect.left() + 14.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        ph::METRONOME,
        egui::FontId::proportional(26.0),
        egui::Color32::from_rgb(0x7A, 0x3A, 0x00),
    );
    painter.text(
        egui::pos2(rect.left() + 52.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        "beat map wizard",
        egui::FontId::proportional(24.0),
        egui::Color32::from_rgb(0x5A, 0x2A, 0x00),
    );
    painter.text(
        egui::pos2(rect.right() - 14.0, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        "ALKALI",
        egui::FontId::proportional(20.0),
        egui::Color32::from_rgb(0x3A, 0x1E, 0x00),
    );
    ui.add_space(8.0);
}

/// Scrollbar strip under the wizard waveform with zoom +/- buttons
/// at the right (reference). The thumb shows the zoom window.
fn beat_map_scrollbar(ui: &mut egui::Ui, wiz: &mut BeatMapWizard, view: (f32, f32)) {
    ui.horizontal(|ui| {
        let bar_w = (ui.available_width() - 76.0).max(120.0);
        let (rect, resp) =
            ui.allocate_exact_size(egui::vec2(bar_w, 16.0), egui::Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(
            rect,
            egui::CornerRadius::ZERO,
            remap(egui::Color32::from_gray(0xE4)),
        );
        painter.rect_stroke(
            rect,
            egui::CornerRadius::ZERO,
            egui::Stroke::new(1.0_f32, remap(egui::Color32::from_gray(0xA0))),
            egui::StrokeKind::Inside,
        );
        let thumb = egui::Rect::from_min_max(
            egui::pos2(
                rect.left() + rect.width() * view.0.clamp(0.0, 1.0),
                rect.top() + 1.0,
            ),
            egui::pos2(
                rect.left() + rect.width() * view.1.clamp(0.0, 1.0),
                rect.bottom() - 1.0,
            ),
        );
        painter.rect_filled(
            thumb,
            egui::CornerRadius::ZERO,
            remap(egui::Color32::from_gray(0xC8)),
        );
        painter.rect_stroke(
            thumb,
            egui::CornerRadius::ZERO,
            egui::Stroke::new(1.0_f32, remap(egui::Color32::from_gray(0x90))),
            egui::StrokeKind::Inside,
        );
        if (resp.clicked() || resp.dragged()) && wiz.duration_secs > 0.0 {
            if let Some(pos) = resp.interact_pointer_pos() {
                let frac = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0) as f64;
                // Centre the zoom window on the click by moving the
                // downbeat view anchor through zoom state: simplest
                // honest behaviour is to set the downbeat there on
                // the downbeat page only; elsewhere just zoom in.
                if wiz.step == BeatMapStep::Downbeat {
                    wiz.set_downbeat(frac * wiz.duration_secs);
                }
            }
        }
        if super::gui_dialogs::tool_square(ui, ph::CARET_RIGHT, "Zoom to end", true).clicked() {
            wiz.zoom_window_secs = None;
        }
        if super::gui_dialogs::tool_square(ui, ph::PLUS, "Zoom in", true).clicked() {
            wiz.zoom_waveform(0.5);
        }
        if super::gui_dialogs::tool_square(ui, ph::MINUS, "Zoom out", true).clicked() {
            wiz.zoom_waveform(2.0);
        }
    });
}

/// Play/stop icon row under the waveform (reference transport).
fn beat_map_transport(
    ui: &mut egui::Ui,
    wiz: &mut BeatMapWizard,
    start_secs: f64,
    end_secs: f64,
    action: &mut Option<BeatMapAction>,
) {
    ui.horizontal(|ui| {
        if super::gui_dialogs::tool_square(ui, ph::PLAY, "Preview", true).clicked() {
            wiz.note_preview_started(ui.input(|i| i.time), start_secs, end_secs);
            *action = Some(BeatMapAction::Preview {
                start_secs,
                end_secs,
                metronome: wiz.metronome,
            });
        }
        if super::gui_dialogs::tool_square(ui, ph::STOP, "Stop preview", wiz.previewing()).clicked()
        {
            wiz.note_preview_stopped();
            *action = Some(BeatMapAction::StopPreview);
        }
    });
}

/// Render the current wizard page (reference 15a-15e) with banner,
/// Back / Next / Finish / Cancel footer. `peaks` are whole-file
/// peak bins. Playback, file picking, and applying the result are
/// reported as [`BeatMapAction`]s; the caller owns the window
/// around this. Superset controls fold into closed More sections.
pub fn show_beat_map_wizard(
    ui: &mut egui::Ui,
    wiz: &mut BeatMapWizard,
    peaks: &[f32],
) -> Option<BeatMapAction> {
    super::gui_dialogs::style_dialog_ui(ui);
    let mut action = None;
    wiz.expire_preview(ui.input(|i| i.time));
    if ui.ctx().memory(|m| m.focused().is_none()) && !ui.ctx().egui_wants_keyboard_input() {
        let keys: Vec<egui::Key> = ui.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Key {
                        key, pressed: true, ..
                    } => Some(*key),
                    _ => None,
                })
                .collect()
        });
        for key in keys {
            if let Some(a) = wiz.key_action(key) {
                action = Some(a);
            }
        }
    }
    beat_map_banner(ui);

    match wiz.step {
        BeatMapStep::FileSelect => {
            if wiz.duration_secs > 0.0 && wiz.duration_secs < 30.0 {
                ui.label(format!(
                    "This is a short file ({:.1} s). Beat mapping it will let it \
                     play in sync with other tracks; a partial final measure is fine.",
                    wiz.duration_secs
                ));
            } else {
                ui.label(
                    "The Beat Map Wizard has detected that this file may be a full-length \
                     song. Beat mapping this track will allow you to synchronize it to \
                     other tracks in the project.",
                );
            }
            ui.add_space(8.0);
            ui.label("Would you like to use the Beat Map Wizard on this file?");
            ui.radio_value(&mut wiz.use_wizard, true, "Yes");
            ui.radio_value(&mut wiz.use_wizard, false, "No");
            ui.add_space(24.0);
            ui.checkbox(
                &mut wiz.auto_start_long_files,
                "Automatically start the Beat Map Wizard for long files",
            );
            super::gui_dialogs::more_section(ui, "beatmap-intro-more", "More: file", |ui| {
                ui.horizontal(|ui| {
                    ui.label("File:");
                    let shown = std::path::Path::new(&wiz.file_name)
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .filter(|n| !n.is_empty())
                        .unwrap_or_else(|| {
                            if wiz.file_name.is_empty() {
                                "(none)".to_string()
                            } else {
                                wiz.file_name.clone()
                            }
                        });
                    ui.monospace(shown).on_hover_text(&wiz.file_name);
                    if wiz.duration_secs > 0.0 {
                        ui.label(format!("({:.1} s)", wiz.duration_secs));
                    }
                    let browse_label = if wiz.browse_confirm {
                        "Browse — replace target?"
                    } else {
                        "Browse..."
                    };
                    if ui
                        .button(format!("{} {browse_label}", ph::FOLDER_OPEN))
                        .on_hover_text(
                            "Choose a different file (this retargets the wizard to a new file/track)",
                        )
                        .clicked()
                    {
                        if wiz.file_name.is_empty() || wiz.browse_confirm {
                            wiz.browse_confirm = false;
                            action = Some(BeatMapAction::BrowseFile);
                        } else {
                            wiz.browse_confirm = true;
                        }
                    }
                });
                if wiz.browse_confirm {
                    ui.colored_label(
                        egui::Color32::from_rgb(0xB0, 0x5A, 0x00),
                        "Browsing replaces the current target with a new file/track instead of mapping the selected one. Click Browse again to confirm.",
                    );
                }
            });
        }
        BeatMapStep::Downbeat => {
            ui.label(egui::RichText::new("Step 1").strong().size(15.0));
            ui.label(
                "The Beat Map Wizard has determined the location of the first downbeat. \
                 Verify and change if necessary.",
            );
            ui.add_space(6.0);
            let dur = wiz.duration_secs.max(1e-9);
            let (win_start, win_end) = wiz.zoom_window(wiz.downbeat_secs);
            let view = ((win_start / dur) as f32, (win_end / dur) as f32);
            let (rect, resp) = beat_map_wave(ui, peaks, view, None, "downbeat");
            if (resp.clicked() || resp.dragged()) && wiz.duration_secs > 0.0 {
                if let Some(pos) = resp.interact_pointer_pos() {
                    let frac = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0) as f64;
                    wiz.set_downbeat(win_start + frac * (win_end - win_start));
                }
            }
            if resp.hovered() {
                let delta = ui.input(|i| i.smooth_scroll_delta.y);
                if delta != 0.0 {
                    wiz.zoom_waveform((delta * -0.002).exp() as f64);
                }
            }
            let painter = ui.painter_at(rect);
            let down_x = rect.left()
                + ((wiz.downbeat_secs - win_start) / (win_end - win_start).max(1e-9)) as f32
                    * rect.width();
            if (rect.left()..=rect.right()).contains(&down_x) {
                downbeat_flag(&painter, down_x, rect, "Downbeat");
            }
            beat_map_scrollbar(ui, wiz, view);
            beat_map_transport(ui, wiz, wiz.downbeat_secs, wiz.duration_secs, &mut action);
            if super::gui_dialogs::dialog_button(ui, "Reset").clicked() {
                wiz.reset_downbeat();
            }
            super::gui_dialogs::more_section(
                ui,
                "beatmap-downbeat-more",
                "More: tap and numeric entry",
                |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .button(format!("{} Tap", ph::METRONOME))
                            .on_hover_text(
                                "Tap repeatedly to set tempo; during Preview the first tap places the downbeat",
                            )
                            .clicked()
                        {
                            let now = ui.input(|i| i.time);
                            wiz.tap_button(now);
                        }
                        ui.label(match wiz.taps.len() {
                            0 => "No taps yet".to_string(),
                            1 => "Tap 1 — keep tapping".to_string(),
                            n => format!("{n} taps: {:.1} BPM", wiz.tempo_bpm),
                        });
                        ui.label("Downbeat (s):");
                        let mut secs = wiz.downbeat_secs;
                        if ui
                            .add(
                                egui::DragValue::new(&mut secs)
                                    .range(0.0..=wiz.duration_secs.max(0.0))
                                    .speed(0.001)
                                    .fixed_decimals(3),
                            )
                            .changed()
                        {
                            wiz.set_downbeat(secs);
                        }
                        if ui.button("Whole file").clicked() {
                            wiz.zoom_window_secs = None;
                        }
                        ui.weak(format!("Showing {:.2}–{:.2}s", win_start, win_end));
                    });
                },
            );
        }
        BeatMapStep::MeasureLength => {
            ui.label(egui::RichText::new("Step 2").strong().size(15.0));
            ui.label(
                "The Beat Map Wizard has estimated the length of one measure. \
                 Verify and change if necessary.",
            );
            ui.add_space(6.0);
            let dur = wiz.duration_secs.max(1e-9);
            let centre = wiz.downbeat_secs + wiz.measure_secs / 2.0;
            let (win_start, win_end) = wiz.zoom_window(centre);
            let view = ((win_start / dur) as f32, (win_end / dur) as f32);
            let region = (
                (wiz.downbeat_secs / dur) as f32,
                ((wiz.downbeat_secs + wiz.measure_secs) / dur) as f32,
            );
            let (rect, resp) = beat_map_wave(ui, peaks, view, Some(region), "measure");
            let frac_x = |secs: f64| {
                rect.left()
                    + ((secs - win_start) / (win_end - win_start).max(1e-9)) as f32 * rect.width()
            };
            let edge_x = frac_x(wiz.downbeat_secs + wiz.measure_secs);
            if resp.hovered()
                && resp
                    .hover_pos()
                    .is_some_and(|pos| (pos.x - edge_x).abs() <= 8.0)
            {
                resp.clone()
                    .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
            }
            if resp.drag_started() {
                wiz.drag_measure_edge = resp
                    .interact_pointer_pos()
                    .is_some_and(|pos| (pos.x - edge_x).abs() <= 8.0);
            }
            if resp.dragged() && wiz.drag_measure_edge {
                if let Some(pos) = resp.interact_pointer_pos() {
                    let frac = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0) as f64;
                    wiz.set_measure_secs(
                        win_start + frac * (win_end - win_start) - wiz.downbeat_secs,
                    );
                }
            }
            if resp.drag_stopped() {
                wiz.drag_measure_edge = false;
            }
            if resp.hovered() {
                let delta = ui.input(|i| i.smooth_scroll_delta.y);
                if delta != 0.0 {
                    wiz.zoom_waveform((delta * -0.002).exp() as f64);
                }
            }
            let painter = ui.painter_at(rect);
            for beat in 0..=wiz.beats_per_measure {
                let secs = wiz.downbeat_secs
                    + wiz.measure_secs * beat as f64 / wiz.beats_per_measure.max(1) as f64;
                let x = frac_x(secs);
                if x < rect.left() || x > rect.right() {
                    continue;
                }
                painter.line_segment(
                    [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
                    egui::Stroke::new(
                        1.0_f32,
                        if beat == 0 || beat == wiz.beats_per_measure {
                            egui::Color32::from_rgb(0x00, 0x00, 0x8B)
                        } else {
                            egui::Color32::from_rgba_unmultiplied(255, 255, 255, 160)
                        },
                    ),
                );
            }
            beat_map_scrollbar(ui, wiz, view);
            beat_map_transport(
                ui,
                wiz,
                wiz.downbeat_secs,
                wiz.downbeat_secs + wiz.measure_secs,
                &mut action,
            );
            ui.horizontal(|ui| {
                ui.label("Tempo (BPM):");
                let mut bpm = wiz.tempo_bpm;
                if ui
                    .add(
                        egui::DragValue::new(&mut bpm)
                            .range(20.0..=400.0)
                            .speed(0.1)
                            .fixed_decimals(3),
                    )
                    .changed()
                {
                    wiz.set_tempo_bpm(bpm);
                }
            });
            ui.checkbox(&mut wiz.metronome, "Metronome");
            super::gui_dialogs::more_section(
                ui,
                "beatmap-measure-more",
                "More: measure length and meter",
                |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Measure (s):");
                        let mut measure = wiz.measure_secs;
                        if ui
                            .add(
                                egui::DragValue::new(&mut measure)
                                    .range(0.05..=60.0)
                                    .speed(0.001)
                                    .fixed_decimals(3),
                            )
                            .changed()
                        {
                            wiz.set_measure_secs(measure);
                        }
                        ui.label("Beats per measure:");
                        let mut beats = wiz.beats_per_measure;
                        if ui
                            .add(egui::DragValue::new(&mut beats).range(1..=16))
                            .changed()
                        {
                            wiz.set_beats_per_measure(beats);
                        }
                        if ui.button("Whole file").clicked() {
                            wiz.zoom_window_secs = None;
                        }
                    });
                    if let Some(warning) = wiz.partial_measure_warning() {
                        ui.weak(warning);
                    }
                },
            );
        }
        BeatMapStep::GridVerify => {
            ui.label(egui::RichText::new("Step 3").strong().size(15.0));
            ui.label("Inspect each measure to ensure accuracy.");
            ui.add_space(6.0);
            let count = wiz.measure_count();
            wiz.verify_measure = wiz.verify_measure.clamp(1, count);
            let (start, end) = wiz.measure_range(wiz.verify_measure);
            let dur = wiz.duration_secs.max(1e-9);
            let view = ((start / dur) as f32, (end / dur) as f32);
            let (rect, _resp) = beat_map_wave(ui, peaks, view, Some(view), "verify");
            let painter = ui.painter_at(rect);
            for beat in 0..=wiz.beats_per_measure {
                let x =
                    rect.left() + rect.width() * beat as f32 / wiz.beats_per_measure.max(1) as f32;
                painter.line_segment(
                    [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
                    egui::Stroke::new(
                        1.0_f32,
                        if beat == 0 || beat == wiz.beats_per_measure {
                            egui::Color32::from_rgb(0x00, 0x00, 0x8B)
                        } else {
                            egui::Color32::from_rgba_unmultiplied(255, 255, 255, 160)
                        },
                    ),
                );
                let label = if beat == 0 {
                    None
                } else if beat == wiz.beats_per_measure {
                    (wiz.verify_measure < count).then(|| format!("{}.1", wiz.verify_measure + 1))
                } else {
                    Some(format!("{}.{}", wiz.verify_measure, beat + 1))
                };
                if let Some(label) = label {
                    painter.text(
                        egui::pos2(x + 2.0, rect.top() + 2.0),
                        egui::Align2::LEFT_TOP,
                        label,
                        egui::FontId::proportional(10.0),
                        palette().text,
                    );
                }
            }
            downbeat_flag(&painter, rect.left(), rect, "Downbeat");
            beat_map_scrollbar(ui, wiz, view);
            beat_map_transport(ui, wiz, start, end, &mut action);
            ui.horizontal(|ui| {
                ui.label(format!("Tempo (BPM): {:.3}", wiz.tempo_bpm));
                ui.add_space(12.0);
                ui.label("Measure:");
                let mut measure = wiz.verify_measure as f32;
                let slider_w = (ui.available_width() - 150.0).max(80.0);
                ui.style_mut().spacing.slider_width = slider_w;
                if super::gui_dialogs::classic_slider(
                    ui,
                    egui::Slider::new(&mut measure, 1.0..=count.max(1) as f32)
                        .step_by(1.0)
                        .show_value(false),
                )
                .changed()
                {
                    wiz.verify_measure = (measure.round() as usize).clamp(1, count);
                }
                if super::gui_dialogs::tool_square(ui, ph::CARET_LEFT, "Previous measure", true)
                    .clicked()
                {
                    wiz.verify_measure = wiz.verify_measure.saturating_sub(1).max(1);
                }
                if super::gui_dialogs::tool_square(ui, ph::CARET_RIGHT, "Next measure", true)
                    .clicked()
                {
                    wiz.verify_measure = (wiz.verify_measure + 1).min(count);
                }
                let mut measure_num = wiz.verify_measure as i32;
                if ui
                    .add(egui::DragValue::new(&mut measure_num).range(1..=count.max(1) as i32))
                    .changed()
                {
                    wiz.verify_measure = (measure_num.max(1) as usize).min(count);
                }
            });
            ui.checkbox(&mut wiz.metronome, "Metronome");
            super::gui_dialogs::more_section(
                ui,
                "beatmap-verify-more",
                "More: adjust downbeat and measure",
                |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Adjust:");
                        if ui.button("Downbeat -10ms").clicked() {
                            wiz.set_downbeat(wiz.downbeat_secs - 0.01);
                        }
                        if ui.button("Downbeat +10ms").clicked() {
                            wiz.set_downbeat(wiz.downbeat_secs + 0.01);
                        }
                        if ui.button("Measure -10ms").clicked() {
                            wiz.set_measure_secs(wiz.measure_secs - 0.01);
                        }
                        if ui.button("Measure +10ms").clicked() {
                            wiz.set_measure_secs(wiz.measure_secs + 0.01);
                        }
                        ui.label("Tempo (BPM):");
                        let mut bpm = wiz.tempo_bpm;
                        if ui
                            .add(
                                egui::DragValue::new(&mut bpm)
                                    .range(20.0..=400.0)
                                    .speed(0.1)
                                    .fixed_decimals(3),
                            )
                            .changed()
                        {
                            wiz.set_tempo_bpm(bpm);
                        }
                    });
                },
            );
        }
        BeatMapStep::Finish => {
            ui.label(egui::RichText::new("Finished!").strong().size(15.0));
            ui.label(
                "This file is now beat mapped and will play back in sync with \
                 the rest of your project.",
            );
            ui.add_space(8.0);
            ui.label(
                "The options below allow you to further customize how the file \
                 is handled in the project:",
            );
            ui.checkbox(
                &mut wiz.change_project_tempo,
                "Change project tempo to match beat-mapped track",
            );
            ui.checkbox(
                &mut wiz.preserve_pitch,
                "Preserve pitch of the beat-mapped track when tempo changes",
            );
            ui.checkbox(
                &mut wiz.save_with_file,
                "Save beat-map information with file",
            );
            ui.weak(
                "All three are off by default: Finish only stores the beat map in the \
                 project unless you opt in. Saving with the file rewrites the source file.",
            );
            super::gui_dialogs::more_section(ui, "beatmap-finish-more", "More: summary", |ui| {
                if let Some(result) = wiz.finish() {
                    egui::Grid::new("beatmap-summary")
                        .num_columns(2)
                        .show(ui, |ui| {
                            ui.label("Tempo:");
                            ui.monospace(format!("{:.3} BPM", result.tempo_bpm));
                            ui.end_row();
                            ui.label("First downbeat:");
                            ui.monospace(format!("{:.3} s", result.downbeat_offset_secs));
                            ui.end_row();
                            ui.label("Measure:");
                            ui.monospace(format!(
                                "{:.3} s ({} beats)",
                                result.measure_secs, result.beats_per_measure
                            ));
                            ui.end_row();
                            ui.label("Length:");
                            ui.monospace(format!(
                                "{} measures (incl. partial), {:.1} beats",
                                result.measures, result.total_beats
                            ));
                            ui.end_row();
                        });
                }
            });
        }
    }

    // Inline validation reason (not only after clicking Next).
    let validation = wiz.validation_error();
    if let Some(error) = validation.as_ref().or(wiz.error.as_ref()) {
        let error_red = if is_dark() {
            egui::Color32::from_rgb(0xFF, 0x6E, 0x6E)
        } else {
            egui::Color32::from_rgb(0xB0, 0x00, 0x00)
        };
        ui.colored_label(error_red, error);
    } else if let Some(warning) = wiz.partial_measure_warning() {
        if wiz.step != BeatMapStep::MeasureLength {
            ui.weak(warning);
        }
    }

    ui.add_space(8.0);
    ui.separator();
    // Reference footer: < Back | Next > / Finish | Cancel, bottom right.
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if super::gui_dialogs::dialog_button(ui, "Cancel").clicked() {
            action = Some(BeatMapAction::Cancelled);
        }
        match wiz.step {
            BeatMapStep::Finish => {
                if super::gui_dialogs::dialog_button_enabled(ui, validation.is_none(), "Finish")
                    .clicked()
                {
                    match wiz.finish() {
                        Some(result) => action = Some(BeatMapAction::Finished(result)),
                        None => wiz.error = wiz.validation_error(),
                    }
                }
            }
            BeatMapStep::FileSelect if !wiz.use_wizard => {
                if super::gui_dialogs::dialog_button(ui, "Next >").clicked() {
                    action = Some(BeatMapAction::Declined);
                }
            }
            _ => {
                if super::gui_dialogs::dialog_button_enabled(ui, validation.is_none(), "Next >")
                    .clicked()
                {
                    wiz.advance();
                }
            }
        }
        if super::gui_dialogs::dialog_button_enabled(ui, wiz.step.index() > 0, "< Back").clicked() {
            wiz.retreat();
        }
    });

    action
}

// ---------------------------------------------------------------------------
// Loop bar
// ---------------------------------------------------------------------------

/// Half-width, in points, of a loop handle's hit area.
pub const LOOP_HANDLE_TOLERANCE: f32 = 6.0;

/// What part of the loop bar a point hits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoopHit {
    /// The start (left) triangular handle: drag to move the loop start.
    StartHandle,
    /// The end (right) triangular handle: drag to move the loop end.
    EndHandle,
    /// The shaded bar between the handles: drag to move the whole loop.
    Bar,
    /// Outside the loop bar.
    None,
}

/// Hit-test `pos` against the loop bar occupying `rect`, with loop start
/// and end at absolute x coordinates `start_x` / `end_x` (order does not
/// matter). Handles win over the bar within [`LOOP_HANDLE_TOLERANCE`];
/// if both handles are in range (a very short loop) the nearer one wins,
/// ties going to the start handle. The point's y must lie within `rect`.
pub fn loop_bar_hit(pos: egui::Pos2, rect: egui::Rect, start_x: f32, end_x: f32) -> LoopHit {
    if !pos.x.is_finite() || !pos.y.is_finite() || pos.y < rect.top() || pos.y > rect.bottom() {
        return LoopHit::None;
    }
    let (lo, hi) = if start_x <= end_x {
        (start_x, end_x)
    } else {
        (end_x, start_x)
    };
    let d_start = (pos.x - lo).abs();
    let d_end = (pos.x - hi).abs();
    let near_start = d_start <= LOOP_HANDLE_TOLERANCE;
    let near_end = d_end <= LOOP_HANDLE_TOLERANCE;
    // Handles are reported in loop terms, so a swapped start/end still
    // maps the left handle to whichever endpoint is actually leftmost.
    let left_is_start = start_x <= end_x;
    if near_start && near_end {
        if d_start <= d_end {
            if left_is_start {
                LoopHit::StartHandle
            } else {
                LoopHit::EndHandle
            }
        } else if left_is_start {
            LoopHit::EndHandle
        } else {
            LoopHit::StartHandle
        }
    } else if near_start {
        if left_is_start {
            LoopHit::StartHandle
        } else {
            LoopHit::EndHandle
        }
    } else if near_end {
        if left_is_start {
            LoopHit::EndHandle
        } else {
            LoopHit::StartHandle
        }
    } else if pos.x >= lo && pos.x <= hi && rect.contains(pos) {
        LoopHit::Bar
    } else {
        LoopHit::None
    }
}

/// Draw the loop bar inside `rect`: [`LOOP_BAR_FILL`] shading between
/// `start_x` and `end_x` with yellow triangular handles at each end.
/// Pair with [`loop_bar_hit`] for interaction.
pub fn draw_loop_bar(ui: &mut egui::Ui, rect: egui::Rect, start_x: f32, end_x: f32) {
    let painter = ui.painter_at(rect);
    let (lo, hi) = if start_x <= end_x {
        (start_x, end_x)
    } else {
        (end_x, start_x)
    };
    let lo = lo.clamp(rect.left(), rect.right());
    let hi = hi.clamp(rect.left(), rect.right());
    if hi > lo {
        painter.rect_filled(
            egui::Rect::from_min_max(egui::pos2(lo, rect.top()), egui::pos2(hi, rect.bottom())),
            0.0,
            remap(LOOP_BAR_FILL),
        );
    }
    let mid_y = rect.center().y;
    let handle_w = 7.0_f32.min(rect.width());
    let outline = egui::Stroke::new(1.0_f32, remap(egui::Color32::from_rgb(0x64, 0x64, 0x64)));
    // Inward-pointing triangles at each end of the shaded region.
    painter.add(egui::Shape::convex_polygon(
        vec![
            egui::pos2(lo, rect.top()),
            egui::pos2(lo, rect.bottom()),
            egui::pos2(lo + handle_w, mid_y),
        ],
        LOOP_HANDLE,
        outline,
    ));
    painter.add(egui::Shape::convex_polygon(
        vec![
            egui::pos2(hi, rect.top()),
            egui::pos2(hi, rect.bottom()),
            egui::pos2(hi - handle_w, mid_y),
        ],
        LOOP_HANDLE,
        outline,
    ));
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: f32, b: f32, eps: f32) -> bool {
        (a - b).abs() <= eps
    }

    #[test]
    fn meter_db_conversion() {
        assert!(approx(meter_db(1.0), 0.0, 1e-6));
        assert!(approx(meter_db(0.5), -6.0206, 1e-3));
        assert!(approx(meter_db(-0.5), -6.0206, 1e-3));
        assert!(approx(meter_db(2.0), 6.0206, 1e-3));
        assert_eq!(meter_db(0.0), f32::NEG_INFINITY);
        assert_eq!(meter_db(f32::NAN), f32::NEG_INFINITY);
    }

    #[test]
    fn db_fraction_clamps_to_scale() {
        assert_eq!(db_fraction(METER_MIN_DB), 0.0);
        assert_eq!(db_fraction(METER_MAX_DB), 1.0);
        assert_eq!(db_fraction(-120.0), 0.0);
        assert_eq!(db_fraction(f32::NEG_INFINITY), 0.0);
        assert_eq!(db_fraction(24.0), 1.0);
        assert_eq!(db_fraction(f32::NAN), 0.0);
        // 0 dB sits near, but not at, the top of a -57..+3 scale.
        assert!(approx(db_fraction(0.0), 57.0 / 60.0, 1e-6));
    }

    #[test]
    fn meter_gradient_endpoints() {
        assert_eq!(meter_color_at(0.0), METER_LOW);
        assert_eq!(meter_color_at(1.0), METER_HIGH);
        assert_eq!(meter_color_at(-1.0), METER_LOW);
        assert_eq!(meter_color_at(2.0), METER_HIGH);
        let mid = meter_color_at(0.5);
        assert!(mid.r() > METER_LOW.r() && mid.r() < METER_HIGH.r());
    }

    #[test]
    fn meter_state_hold_clip_and_fall() {
        let mut m = MeterState::new();
        m.update((0.5, 0.25), 0.016);
        assert_eq!(m.peak_hold, (0.5, 0.25));
        assert!(!m.is_clipped());
        assert!(approx(m.hold_db().0, -6.0206, 1e-3));

        // Quieter peaks do not lower the hold during the hold time.
        m.update((0.1, 0.1), 0.5);
        assert_eq!(m.peak_hold, (0.5, 0.25));

        // Clip latches at 0 dBFS and survives quiet frames.
        m.update((1.0, 0.1), 0.016);
        assert_eq!(m.clip, (true, false));
        m.update((0.0, 0.0), 0.016);
        assert!(m.clip.0);
        m.reset_clip();
        assert!(!m.is_clipped());
        assert_eq!(m.peak_hold.0, 1.0, "reset_clip keeps the hold");

        // After the hold expires the peak falls (20 dB/s: 1 s -> x0.1).
        let mut m = MeterState::new();
        m.update((1.0, 0.0), 0.0);
        m.update((0.0, 0.0), METER_HOLD_SECS + 1.0);
        assert!(approx(m.peak_hold.0, 0.1, 0.02), "got {}", m.peak_hold.0);

        // A peak above the falling hold takes over and re-holds.
        m.update((0.8, 0.0), 0.016);
        assert_eq!(m.peak_hold.0, 0.8);
        m.update((0.0, 0.0), 0.5);
        assert_eq!(m.peak_hold.0, 0.8);

        // Non-finite input is ignored rather than poisoning the state.
        m.update((f32::NAN, f32::INFINITY), f32::NAN);
        assert_eq!(m.peak_hold.0, 0.8);
        assert!(!m.clip.1);
    }

    #[test]
    fn context_menus_match_reference() {
        // Spot-check labels, shortcuts, and lengths from the report.
        assert_eq!(TRACK_CTX.len(), 14);
        assert_eq!(TRACK_CTX[0], ("Rename", "F2"));
        assert!(TRACK_CTX.contains(&("Duplicate Track", "")));
        assert!(TRACK_CTX.contains(&("Properties...", "")));

        assert_eq!(EVENT_CTX.len(), 14);
        assert_eq!(EVENT_CTX[0].0, "Select in Chopper");
        assert!(EVENT_CTX.contains(&("Split at Cursor", "S")));
        assert!(EVENT_CTX.contains(&("Quick Fade Edges", "")));

        assert_eq!(RULER_CTX.len(), 7);
        assert!(RULER_CTX.contains(&("Loop Playback", "Q")));
        assert!(RULER_CTX.contains(&("Zoom to Loop Region", "Ctrl+Up")));
        assert!(RULER_CTX.contains(&("Render to New Track...", "Ctrl+M")));

        assert_eq!(EXPLORER_CTX.len(), 9);
        assert_eq!(EXPLORER_CTX[0].0, "Add to Project");
        assert!(EXPLORER_CTX.contains(&("Add Folder to My Favorites", "")));

        assert_eq!(ENVELOPE_CTX.len(), 16);
        assert_eq!(ENVELOPE_CTX[0].0, "Set to 6.0 dB");
        assert!(ENVELOPE_CTX.contains(&("Smooth Fade", "")));
        assert!(ENVELOPE_CTX.contains(&("Reset All", "")));

        assert_eq!(
            MIXER_CTX,
            &[
                ("Rename", ""),
                ("Delete", ""),
                ("Project Audio Properties...", ""),
            ],
            "no unscoped shortcut hints"
        );

        // No empty labels anywhere.
        for menu in [
            TRACK_CTX,
            EVENT_CTX,
            RULER_CTX,
            EXPLORER_CTX,
            ENVELOPE_CTX,
            MIXER_CTX,
        ] {
            assert!(menu.iter().all(|(label, _)| !label.is_empty()));
        }
    }

    #[test]
    fn explorer_roots_map_to_existing_dirs() {
        let home = Path::new("/home/example");
        let candidates = explorer_candidates(home, Path::new("/"));
        let labels: Vec<&str> = candidates.iter().map(|(l, _)| l.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Desktop",
                "This PC",
                "My Documents",
                "Network",
                "My Favorites"
            ]
        );

        // Everything exists: This PC is home, Network is the root.
        let all = pick_existing(candidates.clone(), &|_| true);
        assert_eq!(all.len(), 5);
        assert_eq!(all[1], ("This PC".to_string(), home.to_path_buf()));
        assert_eq!(all[3], ("Network".to_string(), PathBuf::from("/")));
        assert!(all[0].1.ends_with("Desktop") || all[0].1.is_absolute());
        assert!(all[2].1.ends_with("Documents") || all[2].1.is_absolute());

        // Only home and root exist: the rest are omitted, order kept.
        let some = pick_existing(candidates.clone(), &|p: &Path| {
            p == home || p == Path::new("/")
        });
        assert_eq!(
            some.iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>(),
            ["This PC", "Network"]
        );

        // Favorites falls back to the app data directory.
        let fav = pick_existing(candidates, &|p: &Path| {
            p.ends_with(".local/share/alkali/favorites")
        });
        assert_eq!(fav.len(), 1);
        assert_eq!(fav[0].0, "My Favorites");

        // The live version only returns directories that exist.
        for (_, path) in explorer_roots() {
            assert!(path.is_dir(), "{path:?} should be an existing directory");
        }
    }

    #[test]
    fn chopper_segments_and_fraction() {
        let slices = [0.75, 0.25, 0.5, 0.5, -1.0, 2.0];
        assert_eq!(normalized_slices(&slices), vec![0.0, 0.25, 0.5, 0.75, 1.0]);
        assert_eq!(segment_bounds(&[0.25, 0.5], 0), Some((0.0, 0.25)));
        assert_eq!(segment_bounds(&[0.25, 0.5], 1), Some((0.25, 0.5)));
        assert_eq!(segment_bounds(&[0.25, 0.5], 2), Some((0.5, 1.0)));
        assert_eq!(segment_bounds(&[0.25, 0.5], 3), None);
        assert_eq!(segment_bounds(&[], 0), Some((0.0, 1.0)));

        assert_eq!(chopper_segment_at(&[0.25, 0.5], 0.0), 0);
        assert_eq!(chopper_segment_at(&[0.25, 0.5], 0.24), 0);
        assert_eq!(chopper_segment_at(&[0.25, 0.5], 0.25), 1);
        assert_eq!(chopper_segment_at(&[0.25, 0.5], 0.9), 2);
        assert_eq!(chopper_segment_at(&[0.25, 0.5], 1.0), 2);
        assert_eq!(chopper_segment_at(&[], 0.5), 0);

        let rect = egui::Rect::from_min_max(egui::pos2(100.0, 0.0), egui::pos2(300.0, 50.0));
        assert_eq!(chopper_fraction(100.0, rect), 0.0);
        assert_eq!(chopper_fraction(200.0, rect), 0.5);
        assert_eq!(chopper_fraction(400.0, rect), 1.0);
        assert_eq!(chopper_fraction(0.0, rect), 0.0);
    }

    #[test]
    fn loop_bar_hit_testing() {
        let rect = egui::Rect::from_min_max(egui::pos2(0.0, 10.0), egui::pos2(400.0, 19.0));
        let hit = |x: f32, y: f32| loop_bar_hit(egui::pos2(x, y), rect, 100.0, 300.0);
        assert_eq!(hit(100.0, 14.0), LoopHit::StartHandle);
        assert_eq!(hit(95.0, 14.0), LoopHit::StartHandle);
        assert_eq!(hit(300.0, 14.0), LoopHit::EndHandle);
        assert_eq!(hit(305.0, 14.0), LoopHit::EndHandle);
        assert_eq!(hit(200.0, 14.0), LoopHit::Bar);
        assert_eq!(hit(50.0, 14.0), LoopHit::None);
        assert_eq!(hit(350.0, 14.0), LoopHit::None);
        // Outside the bar's vertical span, even over a handle.
        assert_eq!(hit(100.0, 9.0), LoopHit::None);
        assert_eq!(hit(200.0, 20.0), LoopHit::None);

        // Swapped endpoints still report start/end correctly.
        assert_eq!(
            loop_bar_hit(egui::pos2(100.0, 14.0), rect, 300.0, 100.0),
            LoopHit::EndHandle
        );
        assert_eq!(
            loop_bar_hit(egui::pos2(300.0, 14.0), rect, 300.0, 100.0),
            LoopHit::StartHandle
        );
        assert_eq!(
            loop_bar_hit(egui::pos2(200.0, 14.0), rect, 300.0, 100.0),
            LoopHit::Bar
        );

        // Very short loop: nearer handle wins, tie goes to start.
        assert_eq!(
            loop_bar_hit(egui::pos2(101.0, 14.0), rect, 100.0, 104.0),
            LoopHit::StartHandle
        );
        assert_eq!(
            loop_bar_hit(egui::pos2(103.0, 14.0), rect, 100.0, 104.0),
            LoopHit::EndHandle
        );
        assert_eq!(
            loop_bar_hit(egui::pos2(102.0, 14.0), rect, 100.0, 104.0),
            LoopHit::StartHandle
        );
    }

    #[test]
    fn chopper_zoom_scroll_and_coordinate_mapping() {
        let mut state = ChopperState::new(8.0, 16.0);
        assert_eq!(state.visible_range(), (0.0, 1.0));

        // Zoom 4x around the centre: a quarter of the file visible,
        // anchored fraction stays centred.
        state.zoom_by(4.0, 0.5);
        assert!(approx(state.zoom, 4.0, 1e-6));
        let (left, right) = state.visible_range();
        assert!(approx(left, 0.375, 1e-6) && approx(right, 0.625, 1e-6));

        // Scroll clamps at both ends; zoom clamps to 1..=64.
        state.scroll_by(10.0);
        assert!(approx(state.visible_range().1, 1.0, 1e-6));
        state.scroll_by(-10.0);
        assert_eq!(state.visible_range().0, 0.0);
        state.zoom_by(1000.0, 0.0);
        assert_eq!(state.zoom, CHOPPER_MAX_ZOOM);
        state.zoom_by(0.0001, 0.0);
        assert_eq!(state.zoom, 1.0);
        assert_eq!(state.scroll, 0.0);

        // Coordinate mapping round-trips through the view.
        state.zoom_by(2.0, 0.25); // anchor stays 1/4 across: view 0.125..0.625
        let rect = egui::Rect::from_min_max(egui::pos2(100.0, 0.0), egui::pos2(500.0, 50.0));
        assert!(approx(state.frac_to_x(0.125, rect), 100.0, 1e-4));
        assert!(approx(state.frac_to_x(0.625, rect), 500.0, 1e-4));
        assert!(approx(state.x_to_frac(300.0, rect), 0.375, 1e-6));
        assert!(approx(
            state.x_to_frac(state.frac_to_x(0.3, rect), rect),
            0.3,
            1e-6
        ));
        // Off-view x clamps to the file ends.
        assert_eq!(state.x_to_frac(-1000.0, rect), 0.0);
        assert_eq!(state.x_to_frac(10000.0, rect), 1.0);

        // ensure_visible scrolls the minimum amount.
        state.ensure_visible(0.9);
        let (left, right) = state.visible_range();
        assert!(left <= 0.9 && approx(right, 0.9, 1e-6));
    }

    #[test]
    fn chopper_slice_editing_and_chop_events() {
        let mut state = ChopperState::new(8.0, 16.0);
        state.set_equal_slices(4);
        assert_eq!(state.slices, vec![0.25, 0.5, 0.75]);
        assert_eq!(state.segment_count(), 4);
        assert_eq!(state.selected_bounds(), Some((0.0, 0.25)));

        // Adding on an endpoint / existing marker is rejected.
        assert_eq!(state.add_slice(0.0), None);
        assert_eq!(state.add_slice(0.5), None);
        assert_eq!(state.add_slice(0.375), Some(1));
        assert_eq!(state.selected, Some(2));
        assert_eq!(state.selected_bounds(), Some((0.375, 0.5)));

        // Dragging clamps between neighbours.
        let moved = state.move_slice(1, 0.9).unwrap();
        assert!(moved < 0.5 && moved > 0.49);
        let moved = state.move_slice(1, -1.0).unwrap();
        assert!(moved > 0.25 && moved < 0.26);
        state.move_slice(1, 0.375);

        assert!(state.remove_slice(1));
        assert!(!state.remove_slice(99));
        assert_eq!(state.slices, vec![0.25, 0.5, 0.75]);

        // Chop events tile a target event with source offsets.
        let events = state.chop_events_for_event(8.0, 16.0);
        assert_eq!(events.len(), 4);
        assert_eq!(events[0].start_beat, 8.0);
        assert_eq!(events[1].start_beat, 12.0);
        assert_eq!(events[1].length_beats, 4.0);
        assert_eq!(events[1].source_offset_beats, 4.0);
        assert_eq!(events[3].end_frac, 1.0);
        assert_eq!(events[2].start_secs, 4.0);
        assert_eq!(events[2].end_secs, 6.0);
        // Relative version starts at beat 0 with the state's beats.
        assert_eq!(state.chop_events()[0].start_beat, 0.0);
        assert_eq!(state.chop_events()[3].start_beat, 12.0);
    }

    #[test]
    fn chopper_keyboard_actions() {
        let mut state = ChopperState::new(8.0, 16.0);
        state.set_equal_slices(4);
        let none = egui::Modifiers::NONE;

        // Right selects and auditions the next segment.
        match state.handle_key(egui::Key::ArrowRight, none) {
            Some(ChopperAction::Audition {
                segment,
                start_secs,
                end_secs,
                ..
            }) => {
                assert_eq!(segment, 1);
                assert_eq!((start_secs, end_secs), (2.0, 4.0));
            }
            other => panic!("expected audition, got {other:?}"),
        }
        // Left at the first segment stays put.
        state.handle_key(egui::Key::Home, none);
        state.handle_key(egui::Key::ArrowLeft, none);
        assert_eq!(state.selected, Some(0));
        state.handle_key(egui::Key::End, none);
        assert_eq!(state.selected, Some(3));

        // Enter inserts the selected segment.
        match state.handle_key(egui::Key::Enter, none) {
            Some(ChopperAction::InsertSlice { segment, .. }) => assert_eq!(segment, 3),
            other => panic!("expected insert, got {other:?}"),
        }

        // Shift+Right nudges the selected segment's start marker.
        let shift = egui::Modifiers {
            shift: true,
            ..Default::default()
        };
        assert_eq!(
            state.handle_key(egui::Key::ArrowRight, shift),
            Some(ChopperAction::SlicesChanged)
        );
        assert!(approx(state.slices[2], 0.751, 1e-6));

        // Delete removes that marker; selection clamps.
        assert_eq!(
            state.handle_key(egui::Key::Delete, none),
            Some(ChopperAction::SlicesChanged)
        );
        assert_eq!(state.slices.len(), 2);
        assert_eq!(state.selected, Some(2));

        // Up/Down zoom without an action.
        let zoom = state.zoom;
        assert_eq!(state.handle_key(egui::Key::ArrowUp, none), None);
        assert!(state.zoom > zoom);
        assert_eq!(state.handle_key(egui::Key::ArrowDown, none), None);
        assert!(approx(state.zoom, zoom, 1e-4));
    }

    #[test]
    fn tap_tempo_math() {
        assert_eq!(tap_tempo(&[]), None);
        assert_eq!(tap_tempo(&[1.0]), None);
        // Steady 120 BPM: 0.5 s intervals.
        let bpm = tap_tempo(&[0.0, 0.5, 1.0, 1.5]).unwrap();
        assert!((bpm - 120.0).abs() < 1e-9);
        // Jitter averages out.
        let bpm = tap_tempo(&[0.0, 0.48, 1.01, 1.49, 2.0]).unwrap();
        assert!((bpm - 120.0).abs() < 2.0, "got {bpm}");
        // A missed beat (double interval) is discarded as an outlier.
        let bpm = tap_tempo(&[0.0, 0.5, 1.0, 2.0, 2.5, 3.0]).unwrap();
        assert!((bpm - 120.0).abs() < 1e-9, "got {bpm}");
        // 60 BPM and 180 BPM.
        assert!((tap_tempo(&[0.0, 1.0, 2.0]).unwrap() - 60.0).abs() < 1e-9);
        assert!((tap_tempo(&[0.0, 1.0 / 3.0, 2.0 / 3.0]).unwrap() - 180.0).abs() < 1e-6);
    }

    #[test]
    fn beat_map_measure_tempo_and_grid() {
        // 122.048 BPM in 4/4 (reference project) -> ~1.9665 s measure.
        let measure = measure_secs_for_tempo(122.048, 4);
        assert!((measure - 240.0 / 122.048).abs() < 1e-12);
        assert!((tempo_for_measure_secs(measure, 4) - 122.048).abs() < 1e-9);
        assert_eq!(measure_secs_for_tempo(0.0, 4), 0.0);
        assert_eq!(tempo_for_measure_secs(-1.0, 4), 0.0);

        // Grid: downbeat 0.5, measure 2 s, 4/4, 10 s file.
        let lines = beat_grid_lines(0.5, 2.0, 4, 10.0);
        assert_eq!(lines.len(), 20); // 0.5, 1.0, ..., 10.0
        assert_eq!(
            lines[0],
            BeatGridLine {
                secs: 0.5,
                measure: 1,
                beat_in_measure: 0,
                is_downbeat: true
            }
        );
        assert_eq!(lines[1].secs, 1.0);
        assert_eq!(lines[1].beat_in_measure, 1);
        assert!(!lines[1].is_downbeat);
        assert_eq!(lines[4].measure, 2);
        assert!(lines[4].is_downbeat);
        assert_eq!(lines[19].secs, 10.0);
        assert!(beat_grid_lines(0.0, 0.0, 4, 10.0).is_empty());
        assert!(beat_grid_lines(0.0, 2.0, 4, 0.0).is_empty());
    }

    #[test]
    fn beat_map_wizard_flow_and_finish() {
        let mut wiz = BeatMapWizard::with_estimate("long.wav", 60.0, 0.5, 120.0, 4);
        assert_eq!(wiz.step, BeatMapStep::FileSelect);
        assert!(approx(wiz.measure_secs as f32, 2.0, 1e-6));
        assert!(!wiz.retreat(), "no page before the first");

        // Walk the pages.
        assert!(wiz.advance());
        assert_eq!(wiz.step, BeatMapStep::Downbeat);
        // Tap along at 100 BPM (0.6 s apart) from file position 0.5:
        // first tap re-places the downbeat, tempo follows.
        wiz.tap_at_file_position(0.5);
        wiz.tap_at_file_position(1.1);
        let bpm = wiz.tap_at_file_position(1.7).unwrap();
        assert!((bpm - 100.0).abs() < 1e-9);
        assert_eq!(wiz.downbeat_secs, 0.5);
        assert!((wiz.measure_secs - 2.4).abs() < 1e-9);
        // A long gap restarts the tap sequence.
        wiz.tap(100.0);
        assert_eq!(wiz.taps, vec![100.0]);

        assert!(wiz.advance());
        assert_eq!(wiz.step, BeatMapStep::MeasureLength);
        // Editing the measure derives the tempo and vice versa.
        wiz.set_measure_secs(2.0);
        assert!((wiz.tempo_bpm - 120.0).abs() < 1e-9);
        wiz.set_beats_per_measure(3);
        assert!((wiz.measure_secs - 1.5).abs() < 1e-9);
        wiz.set_beats_per_measure(4);

        assert!(wiz.advance());
        assert_eq!(wiz.step, BeatMapStep::GridVerify);
        assert_eq!(wiz.measure_count(), 30); // ceil(59.5 / 2)
        assert_eq!(wiz.measure_range(1), (0.5, 2.5));
        assert_eq!(wiz.measure_range(2), (2.5, 4.5));
        assert_eq!(wiz.grid_lines().len(), 120); // 0.5..60.0 step 0.5

        assert!(wiz.advance());
        assert_eq!(wiz.step, BeatMapStep::Finish);
        let result = wiz.finish().expect("valid wizard finishes");
        assert_eq!(result.file_name, "long.wav");
        assert!((result.tempo_bpm - 120.0).abs() < 1e-9);
        assert_eq!(result.downbeat_offset_secs, 0.5);
        assert_eq!(result.beats_per_measure, 4);
        // Grid extended back to 0.0, then every 0.5 s to 60.0.
        assert_eq!(result.beats.len(), 121);
        assert_eq!(result.beats[0], 0.0);
        assert_eq!(result.beats[1], 0.5);
        assert_eq!(*result.beats.last().unwrap(), 60.0);
        assert!((result.total_beats - 119.0).abs() < 1e-9);
        assert_eq!(result.measures, 30, "unified with measure_count (ceil)");
        assert!(!result.change_project_tempo, "defaults off");
        assert!(!result.preserve_pitch);
        assert!(
            !result.write_loop_metadata,
            "must not rewrite source by default"
        );

        // Option flags pass through.
        wiz.save_with_file = false;
        wiz.preserve_pitch = true;
        let result = wiz.finish().unwrap();
        assert!(!result.write_loop_metadata);
        assert!(result.preserve_pitch);

        // Invalid states cannot advance or finish.
        let mut bad = BeatMapWizard::new("", 0.0);
        assert!(!bad.can_advance());
        assert!(!bad.advance());
        assert!(bad.error.is_some());
        assert!(bad.finish().is_none());
        bad.set_file("short.wav", 1.0);
        bad.set_downbeat(0.5);
        assert!(bad.advance()); // to Downbeat
        assert!(bad.advance()); // to MeasureLength (2 s measure, 1 s file)
                                // Short loop: partial measure warns but does not trap.
        assert!(bad.partial_measure_warning().is_some());
        assert!(bad.advance(), "partial measure can advance");
        assert!(bad.finish().is_some());
    }

    #[test]
    fn chopper_per_source_slices_insert_advance_and_transients() {
        let mut state = ChopperState::new(8.0, 16.0);
        let peaks_a = vec![0.5f32; 256];
        let mut peaks_b = vec![0.1f32; 256];
        peaks_b[128] = 0.9;
        state.sync_source_slices("A", &peaks_a);
        state.set_equal_slices(4);
        state.sync_source_slices("A", &peaks_a);
        // Switch to B: caller seeds A's slices, state must not keep them.
        state.sync_source_slices("B", &peaks_b);
        assert_eq!(state.slices, vec![0.25, 0.5, 0.75]);
        state.set_equal_slices(2);
        state.sync_source_slices("B", &peaks_b);
        // Back to A: its markers return.
        state.sync_source_slices("A", &peaks_a);
        assert_eq!(state.slices, vec![0.25, 0.5, 0.75]);
        assert_eq!(state.segment_count(), 4);

        // Insert advances selection; at the last slice it stays.
        state.selected = Some(0);
        match state.insert_and_advance() {
            Some(ChopperAction::InsertSlice { segment, .. }) => assert_eq!(segment, 0),
            other => panic!("expected insert, got {other:?}"),
        }
        assert_eq!(state.selected, Some(1));
        state.selected = Some(3);
        state.insert_and_advance();
        assert_eq!(state.selected, Some(3));

        // Nudge coalescing: first reports, consecutive same-direction don't.
        let shift = egui::Modifiers {
            shift: true,
            ..Default::default()
        };
        state.selected = Some(1);
        assert_eq!(
            state.handle_key(egui::Key::ArrowRight, shift),
            Some(ChopperAction::SlicesChanged)
        );
        assert_eq!(state.handle_key(egui::Key::ArrowRight, shift), None);

        // Transient detection finds the spike in B, none in flat A.
        let found = detect_transient_slices(&peaks_b, 32);
        assert_eq!(found.len(), 1);
        assert!((found[0] - 0.5).abs() < 0.02);
        assert!(detect_transient_slices(&peaks_a, 32).is_empty());

        // Chop scales by source beats, not trimmed event length.
        let mut state = ChopperState::new(8.0, 16.0);
        state.set_equal_slices(4);
        let events = state.chop_events_for_event(4.0, 4.0);
        assert_eq!(events[1].start_beat, 8.0);
        assert_eq!(events[1].length_beats, 4.0);
        assert_eq!(events[1].source_offset_beats, 4.0);
    }

    #[test]
    fn beat_map_defaults_zoom_tap_sync_and_keys() {
        let mut wiz = BeatMapWizard::with_estimate("song.wav", 240.0, 10.0, 120.0, 4);
        assert!(!wiz.change_project_tempo && !wiz.save_with_file);
        // Zoom window centres on the downbeat and clamps.
        wiz.zoom_waveform(0.01);
        let (start, end) = wiz.zoom_window(wiz.downbeat_secs);
        assert!(end - start < 3.0 && start <= 10.0 && end >= 10.0);
        wiz.zoom_waveform(1000.0);
        assert_eq!(wiz.zoom_window(10.0), (0.0, 240.0));
        // Tap during preview places downbeat at playhead estimate.
        wiz.note_preview_started(100.0, 10.0, 240.0);
        wiz.tap_button(100.5);
        assert!((wiz.downbeat_secs - 10.5).abs() < 1e-9);
        wiz.tap_button(101.0);
        let bpm = wiz.tap_button(101.5).unwrap();
        assert!((bpm - 120.0).abs() < 1e-6);
        wiz.note_preview_stopped();
        assert!(!wiz.previewing());
        // Modal keys.
        assert_eq!(
            wiz.key_action(egui::Key::Escape),
            Some(BeatMapAction::Cancelled)
        );
        assert_eq!(wiz.key_action(egui::Key::Enter), None);
        assert_eq!(wiz.step, BeatMapStep::Downbeat);
        let mut declined = BeatMapWizard::new("x.wav", 10.0);
        declined.use_wizard = false;
        assert_eq!(
            declined.key_action(egui::Key::Enter),
            Some(BeatMapAction::Declined)
        );
    }

    #[test]
    fn adversarial_chopper_beatmap_extremes() {
        assert_eq!(segment_bounds(&[0.5], usize::MAX), None);
        let _ = format_measure_beat(1e30, 4);
        // Infinite/NaN source: sanitised, synthetic frame returns.
        let mut state = ChopperState::new(f32::INFINITY, f32::NAN);
        assert_eq!((state.duration_secs, state.beats), (0.0, 0.0));
        state.set_source(1e30, 1e30);
        assert!(state.duration_secs.is_finite() && state.beats.is_finite());
        state.zoom = f32::NAN;
        state.scroll = f32::INFINITY;
        state.slices = vec![f32::NAN, -1.0, 2.0, 0.5, 0.5];
        state.selected = Some(usize::MAX);
        let ctx = egui::Context::default();
        let peaks = vec![0.5f32; 64];
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(900.0, 600.0),
                )),
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().show_inside(ui, |ui| {
                    let _ = show_chopper(ui, &mut state, "x", &peaks, None, 0.0);
                });
            });
        }
        assert!(state.zoom.is_finite() && state.scroll.is_finite());
        assert!(state.selected.is_some_and(|i| i < state.segment_count()));
        // Delete every marker, then keyboard storms stay in range.
        while state.remove_slice(0) {}
        for _ in 0..50 {
            let _ = state.handle_key(egui::Key::Delete, egui::Modifiers::default());
            let _ = state.handle_key(egui::Key::ArrowRight, egui::Modifiers::default());
            let _ = state.handle_key(egui::Key::ArrowUp, egui::Modifiers::default());
        }
        assert!(state.zoom <= CHOPPER_MAX_ZOOM);
        // Beat-mapper: non-finite inputs produce no grid / no hang.
        assert!(beat_grid_lines(f64::NAN, 2.0, 4, 60.0).is_empty());
        assert!(beat_grid_lines(0.0, 2.0, 4, f64::INFINITY).is_empty());
        assert!(beat_grid_lines(-1e9, 1e-9, 4, 60.0).len() <= 1_000_001);
        let mut wiz = BeatMapWizard::new("x.wav", f64::INFINITY);
        assert_eq!(wiz.duration_secs, 0.0);
        assert!(!wiz.can_advance());
        wiz.set_file("y.wav", 120.0);
        wiz.zoom_waveform(0.01);
        let (a, b) = wiz.zoom_window(f64::NAN);
        assert!(a.is_finite() && b.is_finite() && b > a);
        for _ in 0..100 {
            wiz.tap(1000.0); // rapid identical taps
        }
        assert!(wiz.taps.len() <= 16 && wiz.tempo_bpm.is_finite());
    }
}
