//! Clean-room GUI parity helpers: level meters, context-menu data,
//! media-browser roots, a slice ("chopper") waveform view, and loop-bar
//! hit testing.
//!
//! Colours, menu labels/shortcuts, and the meter scale are taken from the
//! functional reference report (layout/colour/menu observations only; no
//! artwork or other assets).
//!
//! All drawing uses `eframe::egui` (egui 0.34). The non-drawing helpers
//! ([`meter_db`], [`db_fraction`], [`meter_color_at`], [`loop_bar_hit`],
//! [`chopper_segment_at`], [`segment_bounds`], [`explorer_roots`]) are pure
//! and unit-tested at the bottom of this file.

use std::path::{Path, PathBuf};

use eframe::egui;

// ---------------------------------------------------------------------------
// Colours (sampled values from the reference report)
// ---------------------------------------------------------------------------

/// Meter fill at low level.
pub const METER_LOW: egui::Color32 = egui::Color32::from_rgb(0x00, 0xFF, 0x55);
/// Meter fill at high level (yellow-green, near the top of the scale).
pub const METER_HIGH: egui::Color32 = egui::Color32::from_rgb(0xC9, 0xFC, 0x11);
/// Unlit meter scale / background.
pub const METER_UNLIT: egui::Color32 = egui::Color32::from_rgb(0x00, 0x7F, 0x2A);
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
    painter.rect_filled(bar, 0.0, METER_UNLIT);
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

    // Clip box: solid red while latched, dark red otherwise.
    let clip_fill = if *clip {
        METER_CLIP
    } else {
        egui::Color32::from_rgb(0x50, 0x00, 0x00)
    };
    painter.rect_filled(clip_box, 0.0, clip_fill);
    painter.rect_stroke(
        rect,
        0.0,
        egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0x64, 0x64, 0x64)),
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

/// Mixer-strip context menu ("Delete" is disabled for the master strip).
pub const MIXER_CTX: &[(&str, &str)] = &[
    ("Rename", "F2"),
    ("Delete", "Delete"),
    ("Project Audio Properties...", ""),
];

/// Render context-menu items (label left, shortcut right) inside an egui
/// menu/context-menu closure. Returns the index of the clicked item, if
/// any, and closes the menu on click.
pub fn context_menu_items(ui: &mut egui::Ui, items: &[(&str, &str)]) -> Option<usize> {
    let mut clicked = None;
    for (i, (label, shortcut)) in items.iter().enumerate() {
        let response = ui
            .horizontal(|ui| {
                let response = ui.selectable_label(false, *label);
                if !shortcut.is_empty() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.weak(*shortcut);
                    });
                }
                response
            })
            .inner;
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
            "Documents".to_string(),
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
    let candidates = match home_dir() {
        Some(home) => explorer_candidates(&home, &network),
        None => vec![("Network".to_string(), vec![network])],
    };
    pick_existing(candidates, &|p: &Path| p.is_dir())
}

// ---------------------------------------------------------------------------
// Chopper (slice) waveform view
// ---------------------------------------------------------------------------

/// Default height allocated by [`draw_chopper`].
pub const CHOPPER_HEIGHT: f32 = 120.0;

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
    match (bounds.get(selected), bounds.get(selected + 1)) {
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
    painter.rect_filled(rect, 0.0, CHOPPER_BG);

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
        egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0x64, 0x64, 0x64)),
    );

    // Waveform: one vertical line per pixel column, taking the largest
    // peak in the bins that column covers.
    if !peaks.is_empty() && rect.width() > 0.0 {
        let half = (rect.height() / 2.0 - 2.0).max(1.0);
        let columns = rect.width().ceil().max(1.0) as usize;
        let wave = egui::Color32::from_rgb(0x20, 0x20, 0x20);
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
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0x64, 0x64, 0x64)),
        ));
    }

    painter.rect_stroke(
        rect,
        0.0,
        egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0xA0, 0xA0, 0xA0)),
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
            LOOP_BAR_FILL,
        );
    }
    let mid_y = rect.center().y;
    let handle_w = 7.0_f32.min(rect.width());
    let outline = egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0x64, 0x64, 0x64));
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
        assert_eq!(TRACK_CTX.len(), 13);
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

        assert_eq!(EXPLORER_CTX.len(), 8);
        assert_eq!(EXPLORER_CTX[0].0, "Add to Project");
        assert!(EXPLORER_CTX.contains(&("Add Folder to My Favorites", "")));

        assert_eq!(ENVELOPE_CTX.len(), 16);
        assert_eq!(ENVELOPE_CTX[0].0, "Set to 6.0 dB");
        assert!(ENVELOPE_CTX.contains(&("Smooth Fade", "")));
        assert!(ENVELOPE_CTX.contains(&("Reset All", "")));

        assert_eq!(
            MIXER_CTX,
            &[
                ("Rename", "F2"),
                ("Delete", "Delete"),
                ("Project Audio Properties...", ""),
            ]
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
            ["Desktop", "This PC", "Documents", "Network", "My Favorites"]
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
}
