//! Clean-room piano-roll and MIDI step-record parity (reference
//! captures `16-piano-roll.png` and `18-step-record.png`).
//!
//! Layout facts taken from the captures: piano keys down the left with
//! note-name labels at each C, a measure.beat ruler above the grid,
//! dark-red note rectangles on a light grid with pale octave bands, a
//! velocity lane underneath (red stems, 127/64/0 scale), and a step
//! recording dialog with track/input-port, step-size and duration
//! divisions, auto-advance, start time / channel / note / on- and
//! off-velocity / duration fields, an entered-notes table
//! (M.B.T, Channel, Note, On Velocity, Off Velocity, Duration), and
//! Clear All / Delete Selection / OK / Cancel buttons. No artwork or
//! product names from the reference are used.
//!
//! [`PianoNote`] mirrors the app's existing step-note struct field for
//! field (`beat: f32, pitch: u8, velocity: u8, length: f32`, defaults
//! velocity 100 / length 0.5) so conversion is a plain field copy;
//! tuple conversions are provided and the exact mapping is documented
//! on [`PianoNote`]. This module is self-contained: declare it next to
//! the other GUI modules, e.g.
//! `#[path = "gui_piano_step.rs"] #[allow(dead_code)] mod gui_piano_step;`
//! inside `gui.rs`. Drawing uses `eframe::egui` (0.34), the classic
//! light theme, and Phosphor icons (the app registers the font).
//! The `show_*` functions mutate only the state/notes passed in and
//! report everything else as action enums; keyboard entry is separate
//! ([`StepRecordState::handle_key`]) so global shortcuts keep working
//! until the caller routes keys here.

use eframe::egui;
use egui_phosphor::regular as ph;

use super::gui_theme::{is_dark, palette, remap};

// ---------------------------------------------------------------------------
// Notes
// ---------------------------------------------------------------------------

/// Octave number assigned to middle C (MIDI pitch 60) by
/// [`note_name`], matching the reference editor's key labels
/// (C1/C2/C3 down the left of the piano roll).
pub const MIDDLE_C_OCTAVE: i32 = 3;

const NOTE_NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

/// Name of a MIDI pitch, e.g. `note_name(60) == "C3"`,
/// `note_name(61) == "C#3"`, `note_name(59) == "B2"`.
pub fn note_name(pitch: u8) -> String {
    note_name_with_octave(pitch, MIDDLE_C_OCTAVE)
}

/// [`note_name`] with a chosen octave number for middle C (use 4 for
/// scientific pitch notation).
pub fn note_name_with_octave(pitch: u8, middle_c_octave: i32) -> String {
    let octave = middle_c_octave + (pitch as i32 - 60).div_euclid(12);
    format!("{}{}", NOTE_NAMES[(pitch % 12) as usize], octave)
}

/// True for black-key pitches (C#, D#, F#, G#, A#).
pub fn is_black_key(pitch: u8) -> bool {
    matches!(pitch % 12, 1 | 3 | 6 | 8 | 10)
}

/// A note in the piano roll / step recorder. Mirrors the app's
/// step-note struct exactly:
///
/// ```text
/// PianoNote { beat, pitch, velocity, length, channel, off_velocity }
///     <-> StepNote { beat, pitch, velocity, length, channel, off_velocity }
/// ```
///
/// so conversion at the integration point is a plain field copy
/// (and the reverse). Defaults match too: velocity 100, length 0.5,
/// channel 0, off-velocity 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PianoNote {
    /// Start position in beats.
    pub beat: f32,
    /// MIDI pitch 0..=127.
    pub pitch: u8,
    /// Note-on velocity 1..=127.
    pub velocity: u8,
    /// Length in beats.
    pub length: f32,
    /// MIDI channel 0..=15.
    pub channel: u8,
    /// Note-off velocity 0..=127 (0 = unknown/default).
    pub off_velocity: u8,
}

impl PianoNote {
    /// Note with the app defaults (velocity 100, length 0.5 beats).
    pub fn new(beat: f32, pitch: u8) -> Self {
        Self {
            beat,
            pitch: pitch.min(127),
            velocity: 100,
            length: 0.5,
            channel: 0,
            off_velocity: 0,
        }
    }

    /// Clamp every field into range (beat >= 0, pitch <= 127,
    /// velocity 1..=127, length >= 0.05).
    pub fn normalized(self) -> Self {
        Self {
            beat: if self.beat.is_finite() {
                self.beat.max(0.0)
            } else {
                0.0
            },
            pitch: self.pitch.min(127),
            velocity: self.velocity.clamp(1, 127),
            length: if self.length.is_finite() {
                self.length.max(0.05)
            } else {
                0.5
            },
            channel: self.channel.min(15),
            off_velocity: self.off_velocity.min(127),
        }
    }

    /// End position in beats.
    pub fn end_beat(&self) -> f32 {
        self.beat + self.length
    }
}

impl From<(f32, u8, u8, f32)> for PianoNote {
    /// `(beat, pitch, velocity, length)`.
    fn from((beat, pitch, velocity, length): (f32, u8, u8, f32)) -> Self {
        Self {
            beat,
            pitch,
            velocity,
            length,
            channel: 0,
            off_velocity: 0,
        }
        .normalized()
    }
}

impl From<PianoNote> for (f32, u8, u8, f32) {
    fn from(note: PianoNote) -> Self {
        (note.beat, note.pitch, note.velocity, note.length)
    }
}

impl From<(f32, u8)> for PianoNote {
    /// `(beat, pitch)` with default velocity/length, as in old
    /// project files.
    fn from((beat, pitch): (f32, u8)) -> Self {
        Self::new(beat, pitch)
    }
}

/// Format a beat position as `measure.beat.tick` (1000 ticks per
/// beat), e.g. `format_mbt(0.0, 4) == "1.1.000"`.
pub fn format_mbt(beat: f32, beats_per_bar: u32) -> String {
    let per_bar = beats_per_bar.max(1) as f32;
    let beat = if beat.is_finite() { beat.max(0.0) } else { 0.0 };
    format!(
        "{}.{}.{:03}",
        ((beat / per_bar) as u64).saturating_add(1),
        ((beat % per_bar) as u64).saturating_add(1),
        (beat.fract() * 1000.0) as u32
    )
}

/// Format a *duration* in beats (not a position): "1.00 beats",
/// "0.25 beats". `format_mbt` on a duration gives nonsense like
/// "1.1.250" for a quarter note.
pub fn format_duration_beats(beats: f32) -> String {
    let beats = if beats.is_finite() {
        beats.max(0.0)
    } else {
        0.0
    };
    format!("{beats:.2} beats")
}

/// Snap a beat position to a grid (`snap_beats <= 0` disables).
pub fn snap_beat(beat: f32, snap_beats: f32) -> f32 {
    if snap_beats > 0.0 && snap_beats.is_finite() && beat.is_finite() {
        let snapped = (beat / snap_beats).round() * snap_beats;
        if snapped.is_finite() {
            snapped.max(0.0)
        } else {
            beat.max(0.0)
        }
    } else if beat.is_finite() {
        beat.max(0.0)
    } else {
        0.0
    }
}

/// Finite beat position clamped to a sane project extent; used
/// wherever a caller/persisted value could be NaN or infinite
/// (a NaN scroll/zoom otherwise sticks forever: every clamp of
/// NaN returns NaN).
fn finite_beat(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1_000_000.0)
    } else {
        fallback
    }
}

// ---------------------------------------------------------------------------
// Piano roll
// ---------------------------------------------------------------------------

/// Piano-roll editing tool (toolbar in the reference editor).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PianoTool {
    /// Click to select, drag to move, drag right edge to resize,
    /// double-click a note to delete it.
    Select,
    /// Click empty grid to draw a note; drag notes to move/resize.
    Draw,
    /// Click or drag over notes to erase them.
    Erase,
}

/// What [`show_piano_roll`] asks the caller to do (undo pushes,
/// audition playback, status text). The notes themselves are already
/// mutated in place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PianoAction {
    NoteAdded {
        index: usize,
        note: PianoNote,
    },
    NoteDeleted {
        index: usize,
        note: PianoNote,
    },
    NoteMoved {
        index: usize,
        note: PianoNote,
    },
    NoteResized {
        index: usize,
        note: PianoNote,
    },
    VelocityChanged {
        index: usize,
        velocity: u8,
    },
    SelectionChanged(Option<usize>),
    /// A piano key was clicked: audition this pitch.
    AuditionPitch(u8),
}

/// Rectangles of the piano-roll regions inside an outer rect: keys
/// column, ruler, note grid, and velocity lane. The grid and velocity
/// lane share x extents so stems line up with notes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PianoLayout {
    pub keys: egui::Rect,
    pub ruler: egui::Rect,
    pub grid: egui::Rect,
    pub velocity: egui::Rect,
}

/// Width of the piano-keys column.
pub const PIANO_KEYS_WIDTH: f32 = 110.0;
/// Height of the ruler strip above the grid.
pub const PIANO_RULER_HEIGHT: f32 = 16.0;
/// Height of the velocity lane.
pub const PIANO_VELOCITY_HEIGHT: f32 = 70.0;

/// Split `rect` into keys / ruler / grid / velocity regions for a
/// state with `row_count` visible pitch rows.
#[cfg(test)]
pub fn piano_layout(rect: egui::Rect, row_count: usize, row_height: f32) -> PianoLayout {
    piano_layout_sized(
        rect,
        row_count,
        row_height,
        PIANO_KEYS_WIDTH,
        PIANO_VELOCITY_HEIGHT,
    )
}

/// [`piano_layout`] with draggable keys-column width and velocity
/// lane height. The grid fills whatever height `rect` gives it
/// (rows taller than the grid are clipped, scrollable by range).
pub fn piano_layout_sized(
    rect: egui::Rect,
    row_count: usize,
    row_height: f32,
    keys_width: f32,
    velocity_height: f32,
) -> PianoLayout {
    let keys_w =
        super::gui_layout::clamp_piano_keys_width(keys_width).min((rect.width() * 0.5).max(40.0));
    let vel_h = super::gui_layout::clamp_piano_velocity_height(velocity_height)
        .min((rect.height() - PIANO_RULER_HEIGHT - 40.0).max(40.0));
    let _ = (row_count, row_height);
    let grid_h = (rect.height() - PIANO_RULER_HEIGHT - vel_h).max(40.0);
    let keys = egui::Rect::from_min_size(
        egui::pos2(rect.left(), rect.top() + PIANO_RULER_HEIGHT),
        egui::vec2(keys_w, grid_h),
    );
    let ruler = egui::Rect::from_min_size(
        egui::pos2(rect.left() + keys_w, rect.top()),
        egui::vec2((rect.width() - keys_w).max(0.0), PIANO_RULER_HEIGHT),
    );
    let grid = egui::Rect::from_min_size(
        egui::pos2(rect.left() + keys_w, rect.top() + PIANO_RULER_HEIGHT),
        egui::vec2((rect.width() - keys_w).max(0.0), grid_h),
    );
    let velocity = egui::Rect::from_min_size(
        egui::pos2(rect.left() + keys_w, grid.bottom()),
        egui::vec2(grid.width(), vel_h),
    );
    PianoLayout {
        keys,
        ruler,
        grid,
        velocity,
    }
}

/// Piano-roll view/edit state. Notes live with the caller.
#[derive(Clone, Debug, PartialEq)]
pub struct PianoRollState {
    pub tool: PianoTool,
    /// Lowest / highest visible pitch (inclusive).
    pub low_pitch: u8,
    pub high_pitch: u8,
    /// Height of one pitch row in points.
    pub row_height: f32,
    /// Horizontal zoom.
    pub px_per_beat: f32,
    /// Beat at the left edge of the grid.
    pub scroll_beat: f32,
    /// Snap grid in beats (0.25 = 16ths in 4/4); 0 disables. The
    /// caller overwrites this from the global grid every frame, so the
    /// toolbar combo edits `snap_choice` instead (see
    /// [`Self::effective_snap`]).
    pub snap_beats: f32,
    /// Toolbar snap override: `None` follows `snap_beats` (global
    /// grid), `Some(0.0)` is Off, `Some(s)` snaps to `s` beats.
    pub snap_choice: Option<f32>,
    /// Length of newly drawn notes, in beats.
    pub note_length: f32,
    /// Velocity of newly drawn notes.
    pub velocity: u8,
    pub beats_per_bar: u32,
    /// Selected note index, if any.
    pub selected: Option<usize>,
    /// Note drag in progress: (index, resize?, grab offset in beats).
    drag: Option<(usize, bool, f32)>,
    /// Velocity-lane drag target.
    velocity_drag: Option<usize>,
    /// Undo for the current drag/erase/velocity gesture has already
    /// been reported; further frames report SelectionChanged (which
    /// still writes notes back) so one drag = one undo step.
    gesture_undo_reported: bool,
    /// Panel closed via its Close button (caller height follows
    /// `total_height`, so the timeline gets its space back).
    pub closed: bool,
    /// `set_range_around` has seeded the range once; later calls are
    /// track switches and must not reset the user's range.
    range_seeded: bool,
    /// A track switch happened; restore that track's saved range on
    /// the next `show_piano_roll` (keyed by notes fingerprint, since
    /// the caller passes no track id).
    pending_range_restore: bool,
    /// Saved (low, high, row_height) per notes fingerprint.
    range_by_notes: Vec<(u64, u8, u8, f32)>,
    /// Last pitch auditioned during a keys-column glissando.
    glissando_pitch: Option<u8>,
    /// Keys column width (draggable, 70..=180, persisted by caller).
    pub keys_width: f32,
    /// Velocity lane height (draggable, 40..=160, persisted).
    pub velocity_height: f32,
    /// Set when a geometry splitter drag ends / resets: the caller
    /// persists keys_width/velocity_height and clears this.
    pub geometry_finished: bool,
}

impl Default for PianoRollState {
    fn default() -> Self {
        Self {
            tool: PianoTool::Draw,
            low_pitch: 36,
            high_pitch: 71,
            row_height: 11.0,
            px_per_beat: 48.0,
            scroll_beat: 0.0,
            snap_beats: 0.25,
            snap_choice: None,
            note_length: 0.5,
            velocity: 100,
            beats_per_bar: 4,
            selected: None,
            drag: None,
            velocity_drag: None,
            gesture_undo_reported: false,
            closed: false,
            range_seeded: false,
            pending_range_restore: false,
            range_by_notes: Vec::new(),
            glissando_pitch: None,
            keys_width: PIANO_KEYS_WIDTH,
            velocity_height: PIANO_VELOCITY_HEIGHT,
            geometry_finished: false,
        }
    }
}

impl PianoRollState {
    pub fn row_count(&self) -> usize {
        (self.high_pitch.max(self.low_pitch) - self.low_pitch) as usize + 1
    }

    /// Cap on panel height so Ctrl+wheel row height cannot crush the
    /// timeline (the caller sizes the panel from `total_height`).
    pub const MAX_PANEL_HEIGHT: f32 = 520.0;

    /// Row height actually used, capped so the panel fits
    /// [`Self::MAX_PANEL_HEIGHT`].
    pub fn effective_row_height(&self) -> f32 {
        let vel = if self.velocity_height.is_finite() {
            self.velocity_height
        } else {
            PIANO_VELOCITY_HEIGHT
        };
        let budget = Self::MAX_PANEL_HEIGHT - 26.0 - PIANO_RULER_HEIGHT - vel;
        (if self.row_height.is_finite() {
            self.row_height
        } else {
            11.0
        })
        .clamp(6.0, 28.0)
        .min((budget / self.row_count().max(1) as f32).max(6.0))
    }

    /// Total height [`show_piano_roll`] will allocate (toolbar +
    /// ruler + grid + velocity lane), capped; small when closed.
    #[cfg(test)]
    pub fn total_height(&self) -> f32 {
        if self.closed {
            return 30.0;
        }
        (26.0
            + PIANO_RULER_HEIGHT
            + self.row_count() as f32 * self.effective_row_height()
            + self.velocity_height)
            .min(Self::MAX_PANEL_HEIGHT)
    }

    /// Snap actually applied: toolbar override if chosen, else the
    /// caller-supplied global grid.
    pub fn effective_snap(&self) -> f32 {
        self.snap_choice.unwrap_or(self.snap_beats)
    }

    /// Centre the visible range on `pitch`, spanning `rows` rows.
    /// The caller calls this on every track switch; only the first
    /// call seeds the range. Later calls mark a pending restore so
    /// each track keeps its own range (see `show_piano_roll`) and
    /// reopen a closed panel.
    pub fn set_range_around(&mut self, pitch: u8, rows: u8) {
        self.closed = false;
        if self.range_seeded {
            self.pending_range_restore = true;
            return;
        }
        self.range_seeded = true;
        let rows = rows.clamp(12, 88);
        let low = (pitch as i32 - rows as i32 / 2).clamp(0, 127 - rows as i32 + 1);
        self.low_pitch = low as u8;
        self.high_pitch = (low + rows as i32 - 1) as u8;
    }

    /// Force-centre the range (Fit / explicit user action), bypassing
    /// the seed-once guard in [`Self::set_range_around`].
    pub fn centre_range(&mut self, pitch: u8, rows: u8) {
        self.range_seeded = false;
        self.set_range_around(pitch, rows);
    }

    /// Scroll the visible pitch range by `delta_rows` (positive =
    /// higher pitches), preserving the row count.
    pub fn scroll_range(&mut self, delta_rows: i32) {
        let rows = self.row_count() as i32;
        let low = (self.low_pitch as i32 + delta_rows).clamp(0, (128 - rows).max(0));
        self.low_pitch = low as u8;
        self.high_pitch = (low + rows - 1).min(127) as u8;
    }

    /// Fit the visible range to the notes (with a small margin),
    /// keeping at least an octave. No-op with no notes.
    pub fn fit_to_notes(&mut self, notes: &[PianoNote]) {
        if notes.is_empty() {
            return;
        }
        let lo = notes.iter().map(|n| n.pitch.min(127)).min().unwrap_or(60) as i32;
        let hi = notes.iter().map(|n| n.pitch.min(127)).max().unwrap_or(60) as i32;
        let rows = (hi - lo + 5).clamp(12, 64);
        self.centre_range(((lo + hi) / 2).clamp(0, 127) as u8, rows as u8);
        // centre_range may shift at the edges; guarantee visibility.
        if (self.low_pitch as i32) > lo {
            self.scroll_range(lo - self.low_pitch as i32);
        }
        if (self.high_pitch as i32) < hi {
            self.scroll_range(hi - self.high_pitch as i32);
        }
    }

    fn notes_key(notes: &[PianoNote]) -> u64 {
        // FNV-1a over note fields: identifies a track's note set well
        // enough to restore its saved pitch range on switch-back.
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let mut mix = |v: u64| {
            hash ^= v;
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        };
        mix(notes.len() as u64);
        for n in notes {
            mix(n.beat.to_bits() as u64);
            mix(n.pitch as u64);
            mix(n.velocity as u64);
            mix(n.length.to_bits() as u64);
        }
        hash
    }

    /// Track-switch bookkeeping called by `show_piano_roll`: restore
    /// this note set's saved range (or fit its notes), then record
    /// the current range against it.
    fn sync_range_for_notes(&mut self, notes: &[PianoNote]) {
        let key = Self::notes_key(notes);
        if self.pending_range_restore {
            self.pending_range_restore = false;
            match self.range_by_notes.iter().find(|(k, ..)| *k == key) {
                Some(&(_, low, high, row_height)) => {
                    self.low_pitch = low;
                    self.high_pitch = high;
                    self.row_height = row_height;
                }
                None => {
                    // New track: fit its notes so e.g. a bass line at
                    // C2 is visible instead of an empty middle-C grid.
                    if !notes.is_empty() {
                        self.fit_to_notes(notes);
                    }
                }
            }
        }
        if let Some(entry) = self.range_by_notes.iter_mut().find(|(k, ..)| *k == key) {
            *entry = (key, self.low_pitch, self.high_pitch, self.row_height);
        } else {
            self.range_by_notes
                .push((key, self.low_pitch, self.high_pitch, self.row_height));
            if self.range_by_notes.len() > 32 {
                self.range_by_notes.remove(0);
            }
        }
    }

    fn clamp_view(&mut self, total_beats: f32) {
        if self.high_pitch < self.low_pitch {
            std::mem::swap(&mut self.low_pitch, &mut self.high_pitch);
        }
        self.high_pitch = self.high_pitch.min(127);
        self.low_pitch = self.low_pitch.min(self.high_pitch);
        if !self.row_height.is_finite() {
            self.row_height = 11.0;
        }
        if !self.velocity_height.is_finite() {
            self.velocity_height = PIANO_VELOCITY_HEIGHT;
        }
        self.row_height = self.effective_row_height();
        self.px_per_beat = if self.px_per_beat.is_finite() {
            self.px_per_beat.clamp(4.0, 400.0)
        } else {
            48.0
        };
        let total = finite_beat(total_beats, 0.0);
        self.scroll_beat = finite_beat(self.scroll_beat, 0.0).clamp(0.0, total);
        self.note_length = if self.note_length.is_finite() {
            self.note_length.clamp(0.05, 16.0)
        } else {
            0.5
        };
        self.velocity = self.velocity.clamp(1, 127);
        if let Some(snap) = self.snap_choice {
            if !snap.is_finite() || snap < 0.0 {
                self.snap_choice = None;
            }
        }
        if !self.snap_beats.is_finite() || self.snap_beats < 0.0 {
            self.snap_beats = 0.0;
        }
    }

    /// X coordinate of a beat inside the grid rect.
    pub fn x_for_beat(&self, beat: f32, grid: egui::Rect) -> f32 {
        grid.left() + (beat - self.scroll_beat) * self.px_per_beat
    }

    /// Beat at an x coordinate inside the grid rect.
    pub fn beat_at_x(&self, x: f32, grid: egui::Rect) -> f32 {
        self.scroll_beat + (x - grid.left()) / self.px_per_beat
    }

    /// Y coordinate of the top of a pitch row inside the grid rect.
    pub fn y_for_pitch(&self, pitch: u8, grid: egui::Rect) -> f32 {
        grid.top() + (self.high_pitch as f32 - pitch as f32) * self.row_height
    }

    /// Pitch whose row contains y (clamped to the visible range).
    pub fn pitch_at_y(&self, y: f32, grid: egui::Rect) -> u8 {
        let (lo, hi) = (
            self.low_pitch.min(self.high_pitch) as i32,
            self.low_pitch.max(self.high_pitch).min(127) as i32,
        );
        let row_h = if self.row_height.is_finite() && self.row_height > 0.0 {
            self.row_height
        } else {
            11.0
        };
        if !y.is_finite() {
            return hi as u8;
        }
        let row = ((y - grid.top()) / row_h).floor() as i32;
        (hi - row).clamp(lo, hi) as u8
    }

    /// Screen rectangle of a note.
    pub fn note_rect(&self, note: &PianoNote, grid: egui::Rect) -> egui::Rect {
        egui::Rect::from_min_size(
            egui::pos2(
                self.x_for_beat(note.beat, grid),
                self.y_for_pitch(note.pitch, grid) + 1.0,
            ),
            egui::vec2(
                (note.length * self.px_per_beat).max(4.0),
                (self.row_height - 2.0).max(3.0),
            ),
        )
    }

    /// Report a drag-gesture action: the first change of a gesture
    /// reports the real action (caller pushes one undo snapshot);
    /// later frames report SelectionChanged, which the caller still
    /// writes notes back for but does not push undo for. One drag =
    /// one undo step instead of dozens.
    fn gesture_action(&mut self, real: PianoAction) -> PianoAction {
        if self.gesture_undo_reported {
            PianoAction::SelectionChanged(self.selected)
        } else {
            self.gesture_undo_reported = true;
            real
        }
    }

    /// Velocity (1..=127) for a y inside the velocity lane.
    pub fn velocity_at_y(&self, y: f32, lane: egui::Rect) -> u8 {
        let frac = ((lane.bottom() - 3.0 - y) / (lane.height() - 6.0).max(1.0)).clamp(0.0, 1.0);
        (frac * 127.0).round().clamp(1.0, 127.0) as u8
    }
}

/// Index of the topmost note containing `pos`, if any.
pub fn piano_hit_note(
    state: &PianoRollState,
    notes: &[PianoNote],
    grid: egui::Rect,
    pos: egui::Pos2,
) -> Option<usize> {
    notes
        .iter()
        .rposition(|n| state.note_rect(n, grid).expand(1.0).contains(pos))
}

/// Piano-roll editor (reference 16): tool toolbar, keys column with
/// note names, beat grid with octave bands, notes, and a velocity
/// lane. `notes` are edited in place; the returned action tells the
/// caller what happened (for undo/audition/status). Plain wheel over
/// the grid zooms time, Shift+wheel scrolls, Ctrl+wheel changes row
/// height. Wrap in `ui.push_id` for multiple piano rolls.
pub fn show_piano_roll(
    ui: &mut egui::Ui,
    state: &mut PianoRollState,
    notes: &mut Vec<PianoNote>,
    total_beats: f32,
) -> Option<PianoAction> {
    // A zero/negative/NaN project length must not reach the
    // clamp(0.0, total_beats) calls below (min > max panics).
    let total_beats = finite_beat(total_beats, 0.0);
    state.sync_range_for_notes(notes);
    state.clamp_view(total_beats);
    // Undo/delete-all while a drag is in flight can shrink or
    // replace the note list under a stored index; drop stale
    // gesture targets instead of moving a different note.
    if state.drag.is_some_and(|(i, ..)| i >= notes.len()) {
        state.drag = None;
        state.gesture_undo_reported = false;
    }
    if state.velocity_drag.is_some_and(|i| i >= notes.len()) {
        state.velocity_drag = None;
        state.gesture_undo_reported = false;
    }
    if let Some(sel) = state.selected {
        if sel >= notes.len() {
            state.selected = None;
        }
    }
    let mut action = None;
    if state.closed {
        ui.horizontal(|ui| {
            ui.label(format!("{} Piano roll (closed)", ph::PIANO_KEYS));
            if ui.button("Reopen").clicked() {
                state.closed = false;
            }
        });
        return None;
    }

    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(format!("{} Piano roll", ph::PIANO_KEYS)).strong());
        for (tool, icon, label) in [
            (PianoTool::Select, ph::CURSOR, "Select"),
            (PianoTool::Draw, ph::PENCIL_SIMPLE, "Draw"),
            (PianoTool::Erase, ph::ERASER, "Erase"),
        ] {
            if ui
                .selectable_label(state.tool == tool, format!("{icon} {label}"))
                .clicked()
            {
                state.tool = tool;
            }
        }
        ui.separator();
        ui.label("Snap:");
        egui::ComboBox::from_id_salt("piano-snap")
            .selected_text(match state.snap_choice {
                None => "Grid".to_string(),
                Some(0.0) => "Off".to_string(),
                Some(1.0) => "1 beat".to_string(),
                Some(s) => format!("1/{}", (4.0 / s).round() as u32),
            })
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut state.snap_choice, None, "Grid (follow timeline)");
                for (snap, label) in [
                    (0.0, "Off"),
                    (1.0, "1 beat"),
                    (0.5, "1/8"),
                    (0.25, "1/16"),
                    (0.125, "1/32"),
                ] {
                    ui.selectable_value(&mut state.snap_choice, Some(snap), label);
                }
            });
        ui.label("Length:");
        ui.add(
            egui::DragValue::new(&mut state.note_length)
                .range(0.05..=16.0)
                .speed(0.05)
                .suffix(" beats"),
        );
        ui.label("Velocity:");
        ui.add(egui::DragValue::new(&mut state.velocity).range(1..=127));
        if ui
            .button("Fit notes")
            .on_hover_text("Fit pitch range to this track's notes")
            .clicked()
        {
            state.fit_to_notes(notes);
        }
        if ui
            .button(ph::CARET_UP)
            .on_hover_text("Scroll pitch range up an octave (wheel over keys scrolls)")
            .clicked()
        {
            state.scroll_range(12);
        }
        if ui
            .button(ph::CARET_DOWN)
            .on_hover_text("Scroll pitch range down an octave (wheel over keys scrolls)")
            .clicked()
        {
            state.scroll_range(-12);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button(ph::X).on_hover_text("Close piano roll").clicked() {
                state.closed = true;
            }
            ui.monospace(format!(
                "{} - {}",
                note_name(state.low_pitch),
                note_name(state.high_pitch)
            ));
        });
    });

    let width = ui.available_width().max(120.0);
    // Fill the panel height the caller gave us (resizable splitter
    // on the panel), falling back to the natural content height.
    let natural =
        PIANO_RULER_HEIGHT + state.row_count() as f32 * state.row_height + state.velocity_height;
    let height = if ui.available_height() > 130.0 {
        ui.available_height()
    } else {
        natural
    };
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let layout = piano_layout_sized(
        rect,
        state.row_count(),
        state.row_height,
        state.keys_width,
        state.velocity_height,
    );
    let grid_resp = ui.interact(
        layout.grid,
        ui.id().with("piano-grid"),
        egui::Sense::click_and_drag(),
    );
    let keys_resp = ui.interact(
        layout.keys,
        ui.id().with("piano-keys"),
        egui::Sense::click_and_drag(),
    );
    // Vertical pitch scrollbar on the grid's right edge.
    let scrollbar_rect = egui::Rect::from_min_max(
        egui::pos2(layout.grid.right() - 12.0, layout.grid.top()),
        layout.grid.right_bottom(),
    );
    let scrollbar_resp = ui.interact(
        scrollbar_rect,
        ui.id().with("piano-pitch-scrollbar"),
        egui::Sense::click_and_drag(),
    );
    if scrollbar_resp.dragged() || scrollbar_resp.clicked() {
        if let Some(pos) = scrollbar_resp.interact_pointer_pos() {
            // Top of track = highest pitches.
            let rows = state.row_count() as i32;
            let frac = ((pos.y - scrollbar_rect.top()) / scrollbar_rect.height()).clamp(0.0, 1.0);
            let low = ((1.0 - frac) * (128 - rows).max(0) as f32).round() as i32;
            state.scroll_range(low - state.low_pitch as i32);
        }
    }
    let vel_resp = ui.interact(
        layout.velocity,
        ui.id().with("piano-velocity"),
        egui::Sense::click_and_drag(),
    );
    // Geometry splitters, registered after grid/keys/velocity so
    // they win the pointer on their strips: keys|grid vertical,
    // grid|velocity horizontal. Double-click resets each.
    {
        let keys_edge = egui::Rect::from_min_max(
            egui::pos2(layout.keys.right() - 3.0, layout.keys.top()),
            egui::pos2(layout.keys.right() + 3.0, layout.velocity.bottom()),
        );
        let ev = super::gui_layout::vertical_splitter(
            ui,
            keys_edge,
            ui.id().with("piano-keys-splitter"),
        );
        if ev.double_clicked {
            state.keys_width = PIANO_KEYS_WIDTH;
        } else if ev.drag_delta_x != 0.0 {
            state.keys_width =
                super::gui_layout::clamp_piano_keys_width(state.keys_width + ev.drag_delta_x);
        }
        if ev.finished {
            state.geometry_finished = true;
        }
        let vel_edge = egui::Rect::from_min_max(
            egui::pos2(layout.keys.left(), layout.velocity.top() - 3.0),
            egui::pos2(layout.velocity.right(), layout.velocity.top() + 3.0),
        );
        let ev = super::gui_layout::horizontal_splitter(
            ui,
            vel_edge,
            ui.id().with("piano-velocity-splitter"),
        );
        if ev.double_clicked {
            state.velocity_height = PIANO_VELOCITY_HEIGHT;
        } else if ev.drag_delta_x != 0.0 {
            // Dragging up grows the lane.
            state.velocity_height = super::gui_layout::clamp_piano_velocity_height(
                state.velocity_height - ev.drag_delta_x,
            );
        }
        if ev.finished {
            state.geometry_finished = true;
        }
    }

    // Wheel over the grid: zoom / scroll / row height.
    if grid_resp.hovered() {
        let (delta, modifiers) = ui.input(|i| (i.smooth_scroll_delta.y, i.modifiers));
        if delta != 0.0 {
            if modifiers.shift {
                state.scroll_beat =
                    (state.scroll_beat - delta / state.px_per_beat).clamp(0.0, total_beats);
            } else if modifiers.ctrl {
                state.row_height = (state.row_height + delta.signum()).clamp(6.0, 28.0);
            } else if let Some(pos) = grid_resp.hover_pos() {
                let anchor_beat = state.beat_at_x(pos.x, layout.grid);
                let factor = (delta * 0.002).exp();
                state.px_per_beat = (state.px_per_beat * factor).clamp(4.0, 400.0);
                state.scroll_beat = (anchor_beat
                    - (pos.x - layout.grid.left()) / state.px_per_beat)
                    .clamp(0.0, total_beats);
            }
        }
    }

    // Keys column: wheel scrolls the pitch range; click/drag
    // auditions (glissando across keys).
    if keys_resp.hovered() {
        let delta = ui.input(|i| i.smooth_scroll_delta.y);
        if delta != 0.0 {
            state.scroll_range((delta / 12.0).round() as i32);
        }
    }
    if keys_resp.clicked() || keys_resp.dragged() {
        if let Some(pos) = keys_resp.interact_pointer_pos() {
            let pitch = state.pitch_at_y(pos.y, layout.grid);
            if keys_resp.clicked() || state.glissando_pitch != Some(pitch) {
                state.glissando_pitch = Some(pitch);
                action = Some(PianoAction::AuditionPitch(pitch));
            }
        }
    }
    if keys_resp.drag_stopped() {
        state.glissando_pitch = None;
    }

    // Keyboard for the selected note while hovering the grid:
    // Delete removes, arrows nudge (Shift = octave / bar).
    if grid_resp.hovered() && !ui.ctx().egui_wants_keyboard_input() {
        let keys: Vec<(egui::Key, egui::Modifiers)> = ui.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } => Some((*key, *modifiers)),
                    _ => None,
                })
                .collect()
        });
        for (key, modifiers) in keys {
            let Some(index) = state.selected.filter(|i| *i < notes.len()) else {
                break;
            };
            match key {
                egui::Key::Delete | egui::Key::Backspace => {
                    let note = notes.remove(index);
                    state.selected = None;
                    action = Some(PianoAction::NoteDeleted { index, note });
                }
                egui::Key::ArrowLeft | egui::Key::ArrowRight => {
                    let step = if modifiers.shift {
                        state.beats_per_bar.max(1) as f32
                    } else if state.effective_snap() > 0.0 {
                        state.effective_snap()
                    } else {
                        0.25
                    };
                    let dir = if key == egui::Key::ArrowRight {
                        step
                    } else {
                        -step
                    };
                    let note = &mut notes[index];
                    note.beat = (note.beat + dir).clamp(0.0, (total_beats - note.length).max(0.0));
                    action = Some(PianoAction::NoteMoved { index, note: *note });
                }
                egui::Key::ArrowUp | egui::Key::ArrowDown => {
                    let step = if modifiers.shift { 12 } else { 1 };
                    let dir = if key == egui::Key::ArrowUp {
                        step
                    } else {
                        -step
                    };
                    let note = &mut notes[index];
                    note.pitch = (note.pitch as i32 + dir).clamp(0, 127) as u8;
                    action = Some(PianoAction::NoteMoved { index, note: *note });
                }
                _ => {}
            }
        }
    }

    // Grid editing (not when the pitch scrollbar owns the pointer).
    if let Some(pos) = grid_resp
        .interact_pointer_pos()
        .filter(|pos| pos.x < layout.grid.right() - 12.0)
    {
        let hit = piano_hit_note(state, notes, layout.grid, pos);
        if grid_resp.drag_started() {
            state.gesture_undo_reported = false;
            if let Some(index) = hit {
                if state.tool != PianoTool::Erase {
                    let note = notes[index];
                    let near_edge = pos.x > state.note_rect(&note, layout.grid).right() - 6.0;
                    state.drag = Some((
                        index,
                        near_edge,
                        state.beat_at_x(pos.x, layout.grid) - note.beat,
                    ));
                    state.selected = Some(index);
                }
            }
        }
        if grid_resp.dragged() {
            match state.tool {
                PianoTool::Erase => {
                    if let Some(index) = hit {
                        let note = notes.remove(index);
                        state.selected = None;
                        action =
                            Some(state.gesture_action(PianoAction::NoteDeleted { index, note }));
                    }
                }
                _ => {
                    if let Some((index, resize, grab_offset)) = state.drag {
                        if let Some(note) = notes.get_mut(index) {
                            if resize {
                                let end = snap_beat(
                                    state.beat_at_x(pos.x, layout.grid),
                                    state.effective_snap(),
                                );
                                note.length = (end - note.beat).clamp(0.05, total_beats.max(0.05));
                                let note = *note;
                                action = Some(
                                    state.gesture_action(PianoAction::NoteResized { index, note }),
                                );
                            } else {
                                note.beat = snap_beat(
                                    state.beat_at_x(pos.x, layout.grid) - grab_offset,
                                    state.effective_snap(),
                                )
                                .clamp(0.0, (total_beats - note.length).max(0.0));
                                note.pitch = state.pitch_at_y(pos.y, layout.grid);
                                let note = *note;
                                action = Some(
                                    state.gesture_action(PianoAction::NoteMoved { index, note }),
                                );
                            }
                        }
                    }
                }
            }
        }
        if grid_resp.drag_stopped() {
            state.drag = None;
            state.gesture_undo_reported = false;
        }
        if grid_resp.double_clicked() && state.tool == PianoTool::Select {
            if let Some(index) = hit {
                let note = notes.remove(index);
                state.selected = None;
                action = Some(PianoAction::NoteDeleted { index, note });
            }
        } else if grid_resp.clicked() {
            match (state.tool, hit) {
                (PianoTool::Erase, Some(index)) => {
                    let note = notes.remove(index);
                    state.selected = None;
                    action = Some(PianoAction::NoteDeleted { index, note });
                }
                (PianoTool::Draw, _) => {
                    let note = PianoNote {
                        beat: snap_beat(
                            state.beat_at_x(pos.x, layout.grid),
                            state.effective_snap(),
                        )
                        .clamp(0.0, (total_beats - state.note_length).max(0.0)),
                        pitch: state.pitch_at_y(pos.y, layout.grid),
                        velocity: state.velocity,
                        length: state.note_length,
                        channel: 0,
                        off_velocity: 0,
                    }
                    .normalized();
                    if let Some(index) = notes
                        .iter()
                        .position(|n| n.pitch == note.pitch && (n.beat - note.beat).abs() < 1e-4)
                    {
                        state.selected = Some(index);
                        action = Some(PianoAction::SelectionChanged(Some(index)));
                    } else {
                        notes.push(note);
                        let index = notes.len() - 1;
                        state.selected = Some(index);
                        action = Some(PianoAction::NoteAdded { index, note });
                    }
                }
                (_, hit) => {
                    if state.selected != hit {
                        state.selected = hit;
                        action = Some(PianoAction::SelectionChanged(hit));
                    }
                }
            }
        }
    }

    // Velocity lane: drag a stem to set that note's velocity.
    if vel_resp.drag_started() {
        state.gesture_undo_reported = false;
    }
    if vel_resp.drag_started() || vel_resp.clicked() {
        if let Some(pos) = vel_resp.interact_pointer_pos() {
            let beat = state.beat_at_x(pos.x, layout.grid);
            state.velocity_drag = notes
                .iter()
                .enumerate()
                .filter(|(_, n)| (state.x_for_beat(n.beat, layout.grid) - pos.x).abs() <= 8.0)
                .min_by(|a, b| {
                    (a.1.beat - beat)
                        .abs()
                        .partial_cmp(&(b.1.beat - beat).abs())
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|(i, _)| i);
        }
    }
    if vel_resp.dragged() || vel_resp.clicked() {
        if let (Some(index), Some(pos)) = (state.velocity_drag, vel_resp.interact_pointer_pos()) {
            if let Some(note) = notes.get_mut(index) {
                note.velocity = state.velocity_at_y(pos.y, layout.velocity);
                state.selected = Some(index);
                let velocity = note.velocity;
                action =
                    Some(state.gesture_action(PianoAction::VelocityChanged { index, velocity }));
            }
        }
    }
    if vel_resp.drag_stopped() {
        state.velocity_drag = None;
        state.gesture_undo_reported = false;
    }

    // ---- Painting -------------------------------------------------
    let painter = ui.painter_at(rect).with_clip_rect(rect);
    painter.rect_filled(rect, 0.0, palette().face);

    // Octave bands + black-key row shading (pale tints, reference 16).
    const BANDS: [egui::Color32; 3] = [
        egui::Color32::from_rgb(0xE6, 0xF0, 0xE6),
        egui::Color32::from_rgb(0xF0, 0xE6, 0xEE),
        egui::Color32::from_rgb(0xE2, 0xEC, 0xF2),
    ];
    for pitch in state.low_pitch..=state.high_pitch {
        let y = state.y_for_pitch(pitch, layout.grid);
        let row = egui::Rect::from_min_size(
            egui::pos2(layout.grid.left(), y),
            egui::vec2(layout.grid.width(), state.row_height),
        );
        let band = BANDS[((pitch / 12) % 3) as usize];
        painter.rect_filled(row, 0.0, remap(band));
        if is_black_key(pitch) {
            painter.rect_filled(
                row,
                0.0,
                remap(egui::Color32::from_rgba_unmultiplied(0, 0, 0, 14)),
            );
        }
        if pitch % 12 == 0 {
            painter.line_segment(
                [row.left_bottom(), row.right_bottom()],
                egui::Stroke::new(1.0_f32, remap(egui::Color32::from_gray(0xB8))),
            );
        }
    }

    // Beat / bar grid lines and ruler labels.
    let first_beat = state.scroll_beat.floor() as i32;
    let last_beat = state.beat_at_x(layout.grid.right(), layout.grid).ceil() as i32;
    for beat in first_beat..=last_beat {
        if beat < 0 || beat as f32 > total_beats {
            continue;
        }
        let x = state.x_for_beat(beat as f32, layout.grid);
        if x < layout.grid.left() || x > layout.grid.right() {
            continue;
        }
        let is_bar = beat % state.beats_per_bar.max(1) as i32 == 0;
        painter.line_segment(
            [
                egui::pos2(x, layout.grid.top()),
                egui::pos2(x, layout.grid.bottom()),
            ],
            egui::Stroke::new(
                1.0_f32,
                if is_bar {
                    remap(egui::Color32::from_gray(0x98))
                } else {
                    remap(egui::Color32::from_gray(0xC8))
                },
            ),
        );
        if state.px_per_beat >= 30.0 || (is_bar && state.px_per_beat >= 10.0) {
            painter.text(
                egui::pos2(x + 2.0, layout.ruler.top() + 2.0),
                egui::Align2::LEFT_TOP,
                format_mbt(beat as f32, state.beats_per_bar),
                egui::FontId::proportional(9.0),
                palette().text,
            );
        }
    }

    // Piano keys: white rows full width, black keys shorter/dark,
    // C labels at the right of the column (reference 16). In dark mode
    // the white keys go mid-grey; black keys stay near-black either way.
    let white_key = if is_dark() {
        egui::Color32::from_gray(0x3C)
    } else {
        egui::Color32::WHITE
    };
    let black_key = egui::Color32::from_gray(0x18);
    for pitch in state.low_pitch..=state.high_pitch {
        let y = state.y_for_pitch(pitch, layout.grid);
        let key = egui::Rect::from_min_size(
            egui::pos2(layout.keys.left(), y),
            egui::vec2(layout.keys.width(), state.row_height),
        );
        if is_black_key(pitch) {
            painter.rect_filled(key, 0.0, white_key);
            let black = egui::Rect::from_min_size(
                key.min,
                egui::vec2(layout.keys.width() * 0.62, state.row_height),
            );
            painter.rect_filled(black, 0.0, black_key);
        } else {
            painter.rect_filled(key, 0.0, white_key);
        }
        painter.line_segment(
            [key.left_bottom(), key.right_bottom()],
            egui::Stroke::new(1.0_f32, remap(egui::Color32::from_gray(0xC0))),
        );
        if pitch % 12 == 0 {
            painter.text(
                egui::pos2(key.right() - 3.0, y + state.row_height / 2.0),
                egui::Align2::RIGHT_CENTER,
                note_name(pitch),
                egui::FontId::proportional(9.0),
                palette().text,
            );
        }
    }

    // Notes: dark red, selected outlined (reference 16).
    let note_fill = egui::Color32::from_rgb(0x9E, 0x1B, 0x1B);
    for (index, note) in notes.iter().enumerate() {
        if note.pitch < state.low_pitch || note.pitch > state.high_pitch {
            continue;
        }
        let note_rect = state.note_rect(note, layout.grid);
        if note_rect.right() < layout.grid.left() || note_rect.left() > layout.grid.right() {
            continue;
        }
        let alpha = 120 + (note.velocity as u16 * 135 / 127) as u8;
        painter.rect_filled(
            note_rect,
            1.0,
            egui::Color32::from_rgba_unmultiplied(
                note_fill.r(),
                note_fill.g(),
                note_fill.b(),
                alpha,
            ),
        );
        if state.selected == Some(index) {
            painter.rect_stroke(
                note_rect,
                1.0,
                egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(0x1B, 0x4F, 0x9E)),
                egui::StrokeKind::Outside,
            );
        }
    }
    painter.rect_stroke(
        layout.grid,
        0.0,
        egui::Stroke::new(1.0_f32, remap(egui::Color32::from_gray(0xA0))),
        egui::StrokeKind::Inside,
    );
    // Pitch scrollbar: thumb = visible range within 0..=127.
    {
        let track = egui::Rect::from_min_max(
            egui::pos2(layout.grid.right() - 12.0, layout.grid.top()),
            layout.grid.right_bottom(),
        );
        painter.rect_filled(track, 0.0, remap(egui::Color32::from_gray(0xE8)));
        let frac_h = state.row_count() as f32 / 128.0;
        let frac_top = 1.0 - (state.high_pitch as f32 + 1.0) / 128.0;
        let thumb = egui::Rect::from_min_size(
            egui::pos2(track.left() + 1.0, track.top() + frac_top * track.height()),
            egui::vec2(10.0, (frac_h * track.height()).max(16.0)),
        );
        painter.rect_filled(thumb, 2.0, remap(egui::Color32::from_gray(0xB0)));
    }

    // Velocity lane: scale labels left, red stems (reference 16).
    let lane = layout.velocity;
    painter.rect_filled(lane, 0.0, palette().sunken);
    for (value, frac) in [(127u8, 1.0f32), (64, 64.0 / 127.0), (0, 0.0)] {
        let y = lane.bottom() - 3.0 - frac * (lane.height() - 6.0);
        painter.line_segment(
            [egui::pos2(lane.left(), y), egui::pos2(lane.right(), y)],
            egui::Stroke::new(1.0_f32, remap(egui::Color32::from_gray(0xD8))),
        );
        painter.text(
            egui::pos2(layout.keys.right() - 3.0, y),
            egui::Align2::RIGHT_CENTER,
            value.to_string(),
            egui::FontId::proportional(9.0),
            palette().text,
        );
    }
    painter.text(
        egui::pos2(layout.keys.left() + 2.0, lane.top() + 2.0),
        egui::Align2::LEFT_TOP,
        "Velocity",
        egui::FontId::proportional(9.0),
        palette().text,
    );
    for (index, note) in notes.iter().enumerate() {
        let x = state.x_for_beat(note.beat, layout.grid);
        if x < lane.left() || x > lane.right() {
            continue;
        }
        let h = note.velocity as f32 / 127.0 * (lane.height() - 6.0);
        let selected = state.selected == Some(index);
        painter.line_segment(
            [
                egui::pos2(x, lane.bottom() - 3.0),
                egui::pos2(x, lane.bottom() - 3.0 - h),
            ],
            egui::Stroke::new(
                if selected { 3.0_f32 } else { 1.5_f32 },
                if selected {
                    egui::Color32::from_rgb(0x1B, 0x4F, 0x9E)
                } else {
                    egui::Color32::from_rgb(0xC0, 0x20, 0x20)
                },
            ),
        );
    }
    painter.rect_stroke(
        lane,
        0.0,
        egui::Stroke::new(1.0_f32, remap(egui::Color32::from_gray(0xA0))),
        egui::StrokeKind::Inside,
    );

    action
}

// ---------------------------------------------------------------------------
// Step record (reference 18)
// ---------------------------------------------------------------------------

/// Note-value division for step size / note duration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepDivision {
    Whole,
    Half,
    Quarter,
    Eighth,
    Sixteenth,
    ThirtySecond,
    QuarterTriplet,
    EighthTriplet,
    SixteenthTriplet,
}

impl StepDivision {
    pub const ALL: [StepDivision; 9] = [
        StepDivision::Whole,
        StepDivision::Half,
        StepDivision::Quarter,
        StepDivision::Eighth,
        StepDivision::Sixteenth,
        StepDivision::ThirtySecond,
        StepDivision::QuarterTriplet,
        StepDivision::EighthTriplet,
        StepDivision::SixteenthTriplet,
    ];

    /// Length in beats (quarter note = 1).
    pub fn beats(self) -> f32 {
        match self {
            StepDivision::Whole => 4.0,
            StepDivision::Half => 2.0,
            StepDivision::Quarter => 1.0,
            StepDivision::Eighth => 0.5,
            StepDivision::Sixteenth => 0.25,
            StepDivision::ThirtySecond => 0.125,
            StepDivision::QuarterTriplet => 2.0 / 3.0,
            StepDivision::EighthTriplet => 1.0 / 3.0,
            StepDivision::SixteenthTriplet => 1.0 / 6.0,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            StepDivision::Whole => "Whole Note",
            StepDivision::Half => "Half Note",
            StepDivision::Quarter => "Quarter Note",
            StepDivision::Eighth => "Eighth Note",
            StepDivision::Sixteenth => "Sixteenth Note",
            StepDivision::ThirtySecond => "Thirty-second Note",
            StepDivision::QuarterTriplet => "Quarter Note Triplet",
            StepDivision::EighthTriplet => "Eighth Note Triplet",
            StepDivision::SixteenthTriplet => "Sixteenth Note Triplet",
        }
    }

    /// Nearest division to a beat length (for seeding from an
    /// existing beats-valued step size).
    pub fn from_beats(beats: f32) -> Self {
        Self::ALL
            .into_iter()
            .min_by(|a, b| {
                (a.beats() - beats)
                    .abs()
                    .partial_cmp(&(b.beats() - beats).abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .unwrap_or(StepDivision::Quarter)
    }
}

/// One entered step-record row: the note (which itself carries
/// channel and off-velocity) plus the same values mirrored for the
/// table display.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StepEntry {
    pub note: PianoNote,
    /// MIDI channel 0..=15 (displayed 1..=16). Stored 0-based to
    /// match the track's `midi_channel`, which the caller assigns
    /// directly from this field — 1-based storage played everything
    /// one channel high.
    pub channel: u8,
    pub off_velocity: u8,
}

impl StepEntry {
    /// Channel as shown to the user, 1..=16.
    pub fn channel_display(&self) -> u8 {
        self.channel.min(15) + 1
    }
}

/// What [`show_step_record`] / [`StepRecordState::handle_key`] ask
/// the caller to do. Entries accumulate in the state until committed.
#[derive(Clone, Debug, PartialEq)]
pub enum StepRecordAction {
    /// A note was entered (already in `state.entries`); audition it.
    Inserted(PianoNote),
    /// A rest advanced the position.
    Rest { beat: f32, length: f32 },
    /// OK pressed: commit these entries to the track.
    Committed(Vec<StepEntry>),
    /// Cancel pressed: discard the dialog.
    Cancelled,
    /// Entries were cleared / selection deleted.
    EntriesChanged,
}

/// Computer-keyboard pitch mapping (two rows, like a piano):
/// lower row `Z S X D C V G B H N J M ,` starts at `base_pitch`,
/// upper row `Q 2 W 3 E R 5 T 6 Y 7 U I` starts an octave above.
/// Returns the MIDI pitch, or `None` for unmapped keys / out of range.
pub fn computer_key_pitch(key: egui::Key, base_pitch: u8) -> Option<u8> {
    let offset: i32 = match key {
        // Lower row from base_pitch.
        egui::Key::Z => 0,
        egui::Key::S => 1,
        egui::Key::X => 2,
        egui::Key::D => 3,
        egui::Key::C => 4,
        egui::Key::V => 5,
        egui::Key::G => 6,
        egui::Key::B => 7,
        egui::Key::H => 8,
        egui::Key::N => 9,
        egui::Key::J => 10,
        egui::Key::M => 11,
        egui::Key::Comma => 12,
        egui::Key::L => 13,
        egui::Key::Period => 14,
        // Upper row, one octave up.
        egui::Key::Q => 12,
        egui::Key::Num2 => 13,
        egui::Key::W => 14,
        egui::Key::Num3 => 15,
        egui::Key::E => 16,
        egui::Key::R => 17,
        egui::Key::Num5 => 18,
        egui::Key::T => 19,
        egui::Key::Num6 => 20,
        egui::Key::Y => 21,
        egui::Key::Num7 => 22,
        egui::Key::U => 23,
        egui::Key::I => 24,
        _ => return None,
    };
    let pitch = base_pitch as i32 + offset;
    (0..=127).contains(&pitch).then_some(pitch as u8)
}

/// Step-recording state (reference 18): step/duration divisions,
/// current position and pitch, and the entries made so far.
#[derive(Clone, Debug, PartialEq)]
pub struct StepRecordState {
    /// Advance per inserted note/rest.
    pub step_size: StepDivision,
    /// Length of inserted notes (independent of step size).
    pub duration: StepDivision,
    /// Current insert position in beats ("Start time").
    pub current_beat: f32,
    /// Pitch for the next inserted note.
    pub pitch: u8,
    /// Note-on velocity for the next note.
    pub velocity: u8,
    /// Note-off velocity recorded with entries.
    pub off_velocity: u8,
    /// MIDI channel 0..=15 recorded with entries (displayed +1).
    pub channel: u8,
    /// Advance `current_beat` after inserting a note.
    pub auto_advance: bool,
    pub beats_per_bar: u32,
    /// Base pitch (the `Z` key) for computer-keyboard entry.
    pub base_pitch: u8,
    /// Notes entered in this session, in entry order.
    pub entries: Vec<StepEntry>,
    /// Selected table row, if any.
    pub selected: Option<usize>,
    /// Track name pinned when the dialog first showed; a change
    /// mid-entry requires confirmation before OK commits elsewhere.
    pinned_track: Option<String>,
    /// Cancel/Clear/target-change two-click confirmations.
    confirm_discard: bool,
    confirm_clear: bool,
    confirm_target_change: bool,
}

impl Default for StepRecordState {
    fn default() -> Self {
        // Defaults from the reference dialog: quarter-note step and
        // duration, auto-advance on, note 60, on-velocity 64.
        Self {
            step_size: StepDivision::Quarter,
            duration: StepDivision::Quarter,
            current_beat: 0.0,
            pitch: 60,
            velocity: 64,
            off_velocity: 0,
            channel: 0,
            auto_advance: true,
            beats_per_bar: 4,
            base_pitch: 60,
            entries: Vec::new(),
            selected: None,
            pinned_track: None,
            confirm_discard: false,
            confirm_clear: false,
            confirm_target_change: false,
        }
    }
}

impl StepRecordState {
    /// Start a session at `current_beat` (e.g. the edit cursor).
    pub fn new(current_beat: f32) -> Self {
        Self {
            current_beat: finite_beat(current_beat, 0.0),
            ..Self::default()
        }
    }

    /// Insert the current pitch at the current position, advancing
    /// by the step size if auto-advance is on. Returns the note.
    pub fn insert_note(&mut self) -> PianoNote {
        self.insert_pitch(self.pitch, self.velocity)
    }

    /// Insert an explicit pitch/velocity (keyboard / MIDI entry);
    /// also makes it the current pitch/velocity.
    pub fn insert_pitch(&mut self, pitch: u8, velocity: u8) -> PianoNote {
        self.pitch = pitch.min(127);
        self.velocity = velocity.clamp(1, 127);
        let note = PianoNote {
            beat: finite_beat(self.current_beat, 0.0),
            pitch: self.pitch,
            velocity: self.velocity,
            length: self.duration.beats(),
            channel: self.channel.min(15),
            off_velocity: self.off_velocity.min(127),
        }
        .normalized();
        self.entries.push(StepEntry {
            note,
            channel: self.channel.min(15),
            off_velocity: self.off_velocity,
        });
        self.selected = Some(self.entries.len() - 1);
        self.confirm_discard = false;
        self.confirm_clear = false;
        if self.auto_advance {
            self.current_beat = finite_beat(
                finite_beat(self.current_beat, 0.0) + self.step_size.beats(),
                0.0,
            );
        }
        note
    }

    /// Insert a rest: advance one step without a note. Always
    /// advances (that is its purpose), regardless of auto-advance.
    /// Returns `(beat, length)` of the rest.
    pub fn insert_rest(&mut self) -> (f32, f32) {
        let beat = finite_beat(self.current_beat, 0.0);
        let length = self.step_size.beats();
        self.current_beat = finite_beat(beat + length, beat);
        (beat, length)
    }

    /// Move the insert position by whole steps (negative = back),
    /// clamped at beat 0.
    pub fn step_by(&mut self, steps: i32) {
        self.current_beat = finite_beat(
            finite_beat(self.current_beat, 0.0) + steps as f32 * self.step_size.beats(),
            0.0,
        );
    }

    /// Remove the most recent entry and return the position to its
    /// beat. Returns the removed entry.
    pub fn delete_last(&mut self) -> Option<StepEntry> {
        let entry = self.entries.pop()?;
        self.current_beat = entry.note.beat;
        self.selected = self.entries.len().checked_sub(1);
        Some(entry)
    }

    /// Delete the selected table row, if any.
    pub fn delete_selected(&mut self) -> Option<StepEntry> {
        let index = self.selected.filter(|i| *i < self.entries.len())?;
        let entry = self.entries.remove(index);
        self.selected = if self.entries.is_empty() {
            None
        } else {
            Some(index.min(self.entries.len() - 1))
        };
        Some(entry)
    }

    pub fn clear_all(&mut self) {
        self.entries.clear();
        self.selected = None;
        self.confirm_clear = false;
        self.confirm_discard = false;
    }

    /// Distinct entry channels (0-based), sorted.
    pub fn entry_channels(&self) -> Vec<u8> {
        let mut channels: Vec<u8> = self.entries.iter().map(|e| e.channel.min(15)).collect();
        channels.sort_unstable();
        channels.dedup();
        channels
    }

    /// Feed a live MIDI note-on: inserts it (and advances) like
    /// keyboard entry. Velocity 0 is a note-off and is ignored.
    /// Returns the inserted note.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn midi_note_input(&mut self, pitch: u8, velocity: u8) -> Option<PianoNote> {
        if velocity == 0 || pitch > 127 {
            return None;
        }
        Some(self.insert_pitch(pitch, velocity))
    }

    /// As [`StepRecordState::midi_note_input`], recording the live
    /// event's channel on the entry (the dialog channel follows it).
    pub fn midi_note_input_channel(
        &mut self,
        pitch: u8,
        velocity: u8,
        channel: u8,
    ) -> Option<PianoNote> {
        if velocity == 0 || pitch > 127 {
            return None;
        }
        self.channel = channel.min(15);
        Some(self.insert_pitch(pitch, velocity))
    }

    /// Keyboard entry, for the caller to route here while the dialog
    /// has focus:
    ///
    /// - Piano keys (see [`computer_key_pitch`]): insert that pitch.
    /// - Enter: insert the current pitch. Space: rest.
    /// - Backspace: delete the last entry and step back to it.
    /// - Left/Right: move the insert position by one step.
    /// - Up/Down: current pitch +/- 1 (Shift: +/- octave).
    /// - PageUp/PageDown: shift the keyboard base octave.
    pub fn handle_key(
        &mut self,
        key: egui::Key,
        modifiers: egui::Modifiers,
    ) -> Option<StepRecordAction> {
        if let Some(pitch) = computer_key_pitch(key, self.base_pitch) {
            let note = self.insert_pitch(pitch, self.velocity);
            return Some(StepRecordAction::Inserted(note));
        }
        match key {
            egui::Key::Escape => {
                if self.entries.is_empty() || self.confirm_discard {
                    Some(StepRecordAction::Cancelled)
                } else {
                    // First Esc arms the discard confirmation (the
                    // dialog shows it); second Esc discards.
                    self.confirm_discard = true;
                    Some(StepRecordAction::EntriesChanged)
                }
            }
            egui::Key::Enter => Some(StepRecordAction::Inserted(self.insert_note())),
            egui::Key::Space => {
                let (beat, length) = self.insert_rest();
                Some(StepRecordAction::Rest { beat, length })
            }
            egui::Key::Backspace => self.delete_last().map(|_| StepRecordAction::EntriesChanged),
            egui::Key::ArrowLeft => {
                self.step_by(-1);
                None
            }
            egui::Key::ArrowRight => {
                self.step_by(1);
                None
            }
            egui::Key::ArrowUp | egui::Key::ArrowDown => {
                let step = if modifiers.shift { 12 } else { 1 };
                let dir = if key == egui::Key::ArrowUp {
                    step
                } else {
                    -step
                };
                self.pitch = (self.pitch as i32 + dir).clamp(0, 127) as u8;
                None
            }
            egui::Key::PageUp => {
                self.base_pitch = (self.base_pitch as i32 + 12).clamp(0, 115) as u8;
                None
            }
            egui::Key::PageDown => {
                self.base_pitch = (self.base_pitch as i32 - 12).clamp(0, 115) as u8;
                None
            }
            _ => None,
        }
    }
}

/// Step-recording dialog body (reference 18). The caller owns the
/// window; `track_name` and `input_port` are display labels. Entries
/// accumulate in the state; OK reports them as
/// [`StepRecordAction::Committed`]. The target track is pinned on
/// first show: if the caller later passes a different track name,
/// OK requires confirmation. Cancel/Clear with entries require a
/// second confirming click. Keyboard entry is routed by the caller
/// through [`StepRecordState::handle_key`].
pub fn show_step_record(
    ui: &mut egui::Ui,
    state: &mut StepRecordState,
    track_name: &str,
    input_port: &str,
) -> Option<StepRecordAction> {
    let mut action = None;
    if state.pinned_track.is_none() {
        state.pinned_track = Some(track_name.to_string());
    }
    let pinned = state.pinned_track.clone().unwrap_or_default();
    let target_changed = pinned != track_name;
    if target_changed && state.entries.is_empty() {
        // Nothing entered yet: follow the new track silently.
        state.pinned_track = Some(track_name.to_string());
    }
    let target_changed = state.pinned_track.as_deref() != Some(track_name);

    ui.horizontal(|ui| {
        ui.label("Track:");
        ui.monospace(track_name);
        ui.separator();
        ui.label("Input port:");
        ui.monospace(input_port);
    });
    ui.weak(
        "OK commits to this track if it is a MIDI track; otherwise OK creates a new MIDI track.",
    );
    if target_changed {
        ui.colored_label(
            egui::Color32::from_rgb(0xB0, 0x5A, 0x00),
            format!(
                "Track changed from {pinned} to {track_name} while entering. \
                 OK will ask before committing to the new target."
            ),
        );
    }
    ui.horizontal(|ui| {
        ui.label("Step size:");
        egui::ComboBox::from_id_salt("step-size")
            .selected_text(state.step_size.label())
            .show_ui(ui, |ui| {
                for division in StepDivision::ALL {
                    ui.selectable_value(&mut state.step_size, division, division.label());
                }
            });
        ui.label("Duration:");
        egui::ComboBox::from_id_salt("step-duration")
            .selected_text(state.duration.label())
            .show_ui(ui, |ui| {
                for division in StepDivision::ALL {
                    ui.selectable_value(&mut state.duration, division, division.label());
                }
            });
    });
    ui.checkbox(&mut state.auto_advance, "Auto advance on insert and record");

    ui.horizontal(|ui| {
        ui.label("Start time:");
        ui.monospace(format_mbt(state.current_beat, state.beats_per_bar));
        if ui.button("<").on_hover_text("Back one step").clicked() {
            state.step_by(-1);
        }
        if ui.button(">").on_hover_text("Forward one step").clicked() {
            state.step_by(1);
        }
        ui.label("Channel:");
        // Stored 0-based, displayed 1..=16.
        ui.add(
            egui::DragValue::new(&mut state.channel)
                .range(0..=15)
                .custom_formatter(|v, _| format!("{}", v as i32 + 1))
                .custom_parser(|text| {
                    text.trim()
                        .parse::<f64>()
                        .ok()
                        .map(|v| (v - 1.0).clamp(0.0, 15.0))
                }),
        );
        ui.label("Note:");
        ui.add(egui::DragValue::new(&mut state.pitch).range(0..=127));
        ui.label(format!("({})", note_name(state.pitch)));
    });
    ui.horizontal(|ui| {
        ui.label("On velocity:");
        ui.add(egui::DragValue::new(&mut state.velocity).range(1..=127));
        ui.label("Off velocity:");
        ui.add(egui::DragValue::new(&mut state.off_velocity).range(0..=127));
        ui.label("Duration:");
        ui.monospace(format!(
            "{} ({})",
            state.duration.label(),
            format_duration_beats(state.duration.beats())
        ));
        if ui.button("Insert").clicked() {
            action = Some(StepRecordAction::Inserted(state.insert_note()));
        }
        if ui.button("Rest").clicked() {
            let (beat, length) = state.insert_rest();
            action = Some(StepRecordAction::Rest { beat, length });
        }
    });

    // Keyboard entry must be discoverable, with its base pitch and a
    // way to take focus back from the fields above.
    ui.horizontal_wrapped(|ui| {
        ui.weak(format!(
            "Computer keyboard: Z row from {} (Q row an octave up), Space = rest, \
             Enter = insert, Backspace = delete last, Left/Right = step, \
             Up/Down = pitch, PageUp/PageDown = base octave (now {}), Esc = cancel.",
            note_name(state.base_pitch),
            note_name(state.base_pitch)
        ));
        if ui
            .button("Use keyboard entry")
            .on_hover_text("Release field focus so piano keys enter notes")
            .clicked()
        {
            if let Some(focused) = ui.ctx().memory(|m| m.focused()) {
                ui.ctx().memory_mut(|m| m.surrender_focus(focused));
            }
        }
    });
    if ui.ctx().egui_wants_keyboard_input() {
        ui.weak("A field has keyboard focus: piano keys are paused until you click \"Use keyboard entry\" or click outside the field.");
    }

    ui.separator();
    // Entered-notes table: one grid so header and rows align; whole
    // row clickable; durations shown as durations.
    egui::ScrollArea::vertical()
        .max_height((ui.available_height() - 90.0).clamp(80.0, 700.0))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Grid::new("step-entries")
                .num_columns(6)
                .striped(true)
                .show(ui, |ui| {
                    for heading in [
                        "M.B.T",
                        "Channel",
                        "Note",
                        "On Velocity",
                        "Off Velocity",
                        "Duration",
                    ] {
                        ui.label(egui::RichText::new(heading).strong());
                    }
                    ui.end_row();
                    for (index, entry) in state.entries.iter().enumerate() {
                        let selected = state.selected == Some(index);
                        let cells = [
                            format_mbt(entry.note.beat, state.beats_per_bar),
                            entry.channel_display().to_string(),
                            format!("{} ({})", entry.note.pitch, note_name(entry.note.pitch)),
                            entry.note.velocity.to_string(),
                            entry.off_velocity.to_string(),
                            format_duration_beats(entry.note.length),
                        ];
                        for cell in cells {
                            if ui.selectable_label(selected, cell).clicked() {
                                state.selected = Some(index);
                            }
                        }
                        ui.end_row();
                    }
                });
            if state.entries.is_empty() {
                ui.weak("No notes entered yet - play the computer keyboard or a MIDI input.");
            }
        });

    let channels = state.entry_channels();
    if channels.len() > 1 {
        let shown: Vec<String> = channels.iter().map(|c| (c + 1).to_string()).collect();
        ui.colored_label(
            egui::Color32::from_rgb(0xB0, 0x5A, 0x00),
            format!(
                "Entries span channels {}; each note keeps its own channel and off-velocity when committed.",
                shown.join(", ")
            ),
        );
    }
    if state.confirm_discard {
        ui.colored_label(
            egui::Color32::from_rgb(0xB0, 0x00, 0x00),
            format!(
                "Discard {} entered note(s)? Click Cancel again (or Esc) to discard, or keep entering to stay.",
                state.entries.len()
            ),
        );
    }
    if state.confirm_target_change {
        ui.colored_label(
            egui::Color32::from_rgb(0xB0, 0x00, 0x00),
            format!("Commit to {track_name} instead of {pinned}? Click OK again to confirm."),
        );
    }

    // Footer left-to-right (tab order = visual order).
    ui.horizontal(|ui| {
        let clear_label = if state.confirm_clear {
            "Clear All — sure?"
        } else {
            "Clear All"
        };
        if ui
            .add_enabled(!state.entries.is_empty(), egui::Button::new(clear_label))
            .clicked()
        {
            if state.confirm_clear {
                state.clear_all();
                action = Some(StepRecordAction::EntriesChanged);
            } else {
                state.confirm_clear = true;
            }
        }
        let delete = ui.add_enabled(
            state.selected.is_some_and(|i| i < state.entries.len()),
            egui::Button::new("Delete Selection"),
        );
        if delete.clicked() && state.delete_selected().is_some() {
            action = Some(StepRecordAction::EntriesChanged);
        }
        let spacer = (ui.available_width() - 190.0).max(0.0);
        ui.add_space(spacer);
        let cancel_label = if state.confirm_discard {
            "Discard notes"
        } else {
            "Cancel"
        };
        if ui.button(cancel_label).clicked() {
            if state.entries.is_empty() || state.confirm_discard {
                action = Some(StepRecordAction::Cancelled);
            } else {
                state.confirm_discard = true;
            }
        }
        let ok_label = if state.confirm_target_change {
            "OK — new target"
        } else {
            "OK"
        };
        if ui
            .add_enabled(!state.entries.is_empty(), egui::Button::new(ok_label))
            .on_hover_text(if state.entries.is_empty() {
                "Enter at least one note first"
            } else {
                "Commit entered notes"
            })
            .clicked()
        {
            if target_changed && !state.confirm_target_change {
                state.confirm_target_change = true;
            } else {
                action = Some(StepRecordAction::Committed(state.entries.clone()));
            }
        }
    });

    action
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
    fn note_names_and_black_keys() {
        assert_eq!(note_name(60), "C3");
        assert_eq!(note_name(61), "C#3");
        assert_eq!(note_name(59), "B2");
        assert_eq!(note_name(72), "C4");
        assert_eq!(note_name(0), "C-2");
        assert_eq!(note_name_with_octave(60, 4), "C4");
        assert!(is_black_key(61) && is_black_key(63) && is_black_key(70));
        assert!(!is_black_key(60) && !is_black_key(65) && !is_black_key(71));
    }

    #[test]
    fn piano_note_defaults_conversion_and_normalize() {
        let note = PianoNote::new(1.5, 67);
        assert_eq!((note.velocity, note.length), (100, 0.5));
        assert_eq!(note.end_beat(), 2.0);
        assert_eq!(
            PianoNote::from((1.5, 67, 42, 0.25)),
            PianoNote {
                beat: 1.5,
                pitch: 67,
                velocity: 42,
                length: 0.25,
                channel: 0,
                off_velocity: 0
            }
        );
        assert_eq!(PianoNote::from((2.0, 60)), PianoNote::new(2.0, 60));
        let tuple: (f32, u8, u8, f32) = note.into();
        assert_eq!(tuple, (1.5, 67, 100, 0.5));
        let clamped = PianoNote {
            beat: -1.0,
            pitch: 200,
            velocity: 0,
            length: 0.0,
            channel: 99,
            off_velocity: 200,
        }
        .normalized();
        assert_eq!(
            clamped,
            PianoNote {
                channel: 15,
                off_velocity: 127,
                ..PianoNote::from((0.0, 127, 1, 0.05))
            }
        );
    }

    #[test]
    fn mbt_and_snap() {
        assert_eq!(format_mbt(0.0, 4), "1.1.000");
        assert_eq!(format_mbt(4.5, 4), "2.1.500");
        assert_eq!(format_mbt(7.25, 4), "2.4.250");
        assert_eq!(format_mbt(3.0, 3), "2.1.000");
        assert_eq!(snap_beat(1.13, 0.25), 1.25);
        assert_eq!(snap_beat(1.12, 0.25), 1.0);
        assert_eq!(snap_beat(1.13, 0.0), 1.13);
    }

    #[test]
    fn piano_layout_and_geometry() {
        let rect = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(800.0, 600.0));
        let state = PianoRollState::default();
        let layout = piano_layout(rect, state.row_count(), state.row_height);
        // Keys left, grid right of them, velocity aligned under grid.
        assert_eq!(layout.keys.left(), 0.0);
        assert_eq!(layout.grid.left(), layout.keys.right());
        assert_eq!(layout.velocity.left(), layout.grid.left());
        assert_eq!(layout.velocity.width(), layout.grid.width());
        assert_eq!(layout.velocity.top(), layout.grid.bottom());
        assert_eq!(layout.ruler.left(), layout.grid.left());
        assert_eq!(layout.ruler.bottom(), layout.grid.top());
        // Grid fills the rect between ruler and velocity lane
        // (resizable panel: taller panel = taller grid, rows are
        // clipped/scrolled by pitch range, not stretched).
        assert!(approx(
            layout.grid.height(),
            rect.height() - layout.ruler.height() - layout.velocity.height(),
            1e-4
        ));
        // At the natural content height the grid is exactly the rows.
        let natural = egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(
                800.0,
                layout.ruler.height()
                    + state.row_count() as f32 * state.row_height
                    + layout.velocity.height(),
            ),
        );
        let layout2 = piano_layout(natural, state.row_count(), state.row_height);
        assert!(approx(
            layout2.grid.height(),
            state.row_count() as f32 * state.row_height,
            1e-4
        ));

        // Beat/pitch mapping round-trips.
        let grid = layout.grid;
        assert!(approx(
            state.beat_at_x(state.x_for_beat(8.0, grid), grid),
            8.0,
            1e-5
        ));
        for pitch in [36u8, 48, 60, 71] {
            let y = state.y_for_pitch(pitch, grid) + state.row_height / 2.0;
            assert_eq!(state.pitch_at_y(y, grid), pitch);
        }
        // Higher pitch is higher on screen.
        assert!(state.y_for_pitch(71, grid) < state.y_for_pitch(36, grid));

        // Note rect + hit test.
        let notes = vec![PianoNote::new(4.0, 60), PianoNote::new(4.0, 62)];
        let note_rect = state.note_rect(&notes[0], grid);
        assert_eq!(
            piano_hit_note(&state, &notes, grid, note_rect.center()),
            Some(0)
        );
        assert_eq!(
            piano_hit_note(
                &state,
                &notes,
                grid,
                egui::pos2(grid.left() + 2.0, grid.top() + 2.0)
            ),
            None
        );

        // Velocity lane mapping: top = 127, bottom = 1.
        assert_eq!(
            state.velocity_at_y(layout.velocity.top(), layout.velocity),
            127
        );
        assert_eq!(
            state.velocity_at_y(layout.velocity.bottom(), layout.velocity),
            1
        );

        // Range centring keeps the pitch visible.
        let mut state = PianoRollState::default();
        state.set_range_around(60, 36);
        assert!(state.low_pitch <= 60 && 60 <= state.high_pitch);
        assert_eq!(state.row_count(), 36);
    }

    #[test]
    fn step_divisions() {
        assert_eq!(StepDivision::Quarter.beats(), 1.0);
        assert_eq!(StepDivision::Whole.beats(), 4.0);
        assert_eq!(StepDivision::Sixteenth.beats(), 0.25);
        assert!(approx(StepDivision::EighthTriplet.beats(), 1.0 / 3.0, 1e-6));
        assert_eq!(StepDivision::from_beats(0.25), StepDivision::Sixteenth);
        assert_eq!(StepDivision::from_beats(1.0), StepDivision::Quarter);
        assert_eq!(StepDivision::from_beats(0.45), StepDivision::Eighth);
        assert_eq!(StepDivision::from_beats(0.34), StepDivision::EighthTriplet);
        assert_eq!(StepDivision::Quarter.label(), "Quarter Note");
    }

    #[test]
    fn step_record_insert_rest_and_delete() {
        let mut state = StepRecordState::new(4.0);
        // Reference defaults.
        assert_eq!(state.pitch, 60);
        assert_eq!(state.velocity, 64);
        assert_eq!(state.step_size, StepDivision::Quarter);

        let note = state.insert_note();
        assert_eq!(
            note,
            PianoNote {
                beat: 4.0,
                pitch: 60,
                velocity: 64,
                length: 1.0,
                channel: 0,
                off_velocity: 0
            }
        );
        assert_eq!(state.current_beat, 5.0, "auto-advance by step size");
        assert_eq!(state.entries.len(), 1);
        assert_eq!(state.entries[0].channel, 0, "stored 0-based");
        assert_eq!(state.entries[0].channel_display(), 1);

        // Step size and duration are independent.
        state.step_size = StepDivision::Eighth;
        state.duration = StepDivision::Sixteenth;
        let note = state.insert_pitch(64, 90);
        assert_eq!(note.length, 0.25);
        assert_eq!(state.current_beat, 5.5);
        assert_eq!(state.pitch, 64);

        // Rest advances without an entry.
        assert_eq!(state.insert_rest(), (5.5, 0.5));
        assert_eq!(state.current_beat, 6.0);
        assert_eq!(state.entries.len(), 2);

        // Auto-advance off: insert stays, rest still advances.
        state.auto_advance = false;
        state.insert_note();
        assert_eq!(state.current_beat, 6.0);
        state.insert_rest();
        assert_eq!(state.current_beat, 6.5);

        // Delete last returns to its beat; delete selected works.
        let removed = state.delete_last().unwrap();
        assert_eq!(removed.note.beat, 6.0);
        assert_eq!(state.current_beat, 6.0);
        state.selected = Some(0);
        assert!(state.delete_selected().is_some());
        assert_eq!(state.entries.len(), 1);
        state.clear_all();
        assert!(state.entries.is_empty() && state.selected.is_none());
        assert!(state.delete_last().is_none());

        // Stepping clamps at 0.
        state.current_beat = 0.25;
        state.step_by(-4);
        assert_eq!(state.current_beat, 0.0);
    }

    #[test]
    fn piano_snap_choice_survives_caller_overwrite() {
        let mut state = PianoRollState {
            snap_beats: 0.25,
            ..PianoRollState::default()
        };
        assert_eq!(state.effective_snap(), 0.25, "follows grid by default");
        state.snap_choice = Some(0.0);
        state.snap_beats = 1.0; // caller overwrites from global grid
        assert_eq!(state.effective_snap(), 0.0, "Off sticks");
        state.snap_choice = Some(0.125);
        state.snap_beats = 0.5;
        assert_eq!(state.effective_snap(), 0.125, "1/32 sticks");
    }

    #[test]
    fn piano_range_scroll_fit_persist_and_cap() {
        let mut state = PianoRollState::default();
        state.set_range_around(60, 24);
        let (low, high) = (state.low_pitch, state.high_pitch);
        // Track switch must not reset the range.
        state.set_range_around(60, 24);
        assert_eq!((state.low_pitch, state.high_pitch), (low, high));
        // Scroll preserves row count and clamps.
        state.scroll_range(-12);
        assert_eq!(state.low_pitch, low - 12);
        state.scroll_range(-1000);
        assert_eq!(state.low_pitch, 0);
        state.scroll_range(1000);
        assert_eq!(state.high_pitch, 127);
        // Fit makes a bass line visible.
        let bass = vec![PianoNote::new(0.0, 36), PianoNote::new(1.0, 41)];
        state.fit_to_notes(&bass);
        assert!(state.low_pitch <= 36 && state.high_pitch >= 41);
        // Per-track restore via notes fingerprint.
        let mut state = PianoRollState::default();
        state.set_range_around(60, 24);
        let track_a = vec![PianoNote::new(0.0, 60)];
        state.sync_range_for_notes(&track_a);
        state.scroll_range(-12);
        state.sync_range_for_notes(&track_a);
        let a_low = state.low_pitch;
        state.set_range_around(60, 24); // switch to bass track
        state.sync_range_for_notes(&bass);
        assert!(
            state.low_pitch <= 36,
            "bass fitted, got {}",
            state.low_pitch
        );
        state.set_range_around(60, 24); // switch back
        state.sync_range_for_notes(&track_a);
        assert_eq!(state.low_pitch, a_low, "track A range restored");
        // Panel height capped even at max row height; closed is small.
        state.row_height = 28.0;
        assert!(state.total_height() <= PianoRollState::MAX_PANEL_HEIGHT);
        state.closed = true;
        assert!(state.total_height() < 40.0);
        state.set_range_around(60, 24);
        assert!(!state.closed, "track switch reopens");
    }

    #[test]
    fn piano_gesture_coalesces_undo() {
        let mut state = PianoRollState {
            selected: Some(0),
            ..PianoRollState::default()
        };
        let moved = PianoAction::NoteMoved {
            index: 0,
            note: PianoNote::new(1.0, 60),
        };
        assert_eq!(state.gesture_action(moved), moved, "first reports real");
        assert_eq!(
            state.gesture_action(moved),
            PianoAction::SelectionChanged(Some(0)),
            "later frames write back without undo"
        );
    }

    #[test]
    fn step_channel_zero_based_and_escape_confirm() {
        let mut state = StepRecordState::new(0.0);
        assert_eq!(state.channel, 0);
        state.channel = 15;
        state.insert_note();
        assert_eq!(state.entries[0].channel, 15);
        assert_eq!(state.entries[0].channel_display(), 16);
        state.channel = 2;
        state.insert_note();
        assert_eq!(state.entry_channels(), vec![2, 15]);
        // First Esc arms confirmation, second cancels.
        let none = egui::Modifiers::NONE;
        assert_eq!(
            state.handle_key(egui::Key::Escape, none),
            Some(StepRecordAction::EntriesChanged)
        );
        assert_eq!(
            state.handle_key(egui::Key::Escape, none),
            Some(StepRecordAction::Cancelled)
        );
        // Empty: Esc cancels immediately.
        let mut empty = StepRecordState::new(0.0);
        assert_eq!(
            empty.handle_key(egui::Key::Escape, none),
            Some(StepRecordAction::Cancelled)
        );
        assert_eq!(format_duration_beats(0.25), "0.25 beats");
        assert_eq!(format_duration_beats(1.0), "1.00 beats");
    }

    #[test]
    fn step_record_keyboard_and_midi_entry() {
        // Two-row mapping from base pitch 60.
        assert_eq!(computer_key_pitch(egui::Key::Z, 60), Some(60));
        assert_eq!(computer_key_pitch(egui::Key::S, 60), Some(61));
        assert_eq!(computer_key_pitch(egui::Key::C, 60), Some(64));
        assert_eq!(computer_key_pitch(egui::Key::M, 60), Some(71));
        assert_eq!(computer_key_pitch(egui::Key::Comma, 60), Some(72));
        assert_eq!(computer_key_pitch(egui::Key::Q, 60), Some(72));
        assert_eq!(computer_key_pitch(egui::Key::W, 60), Some(74));
        assert_eq!(computer_key_pitch(egui::Key::I, 60), Some(84));
        assert_eq!(computer_key_pitch(egui::Key::F1, 60), None);
        assert_eq!(computer_key_pitch(egui::Key::I, 120), None, "out of range");

        let mut state = StepRecordState::new(0.0);
        let none = egui::Modifiers::NONE;
        // Piano key inserts and advances.
        match state.handle_key(egui::Key::Z, none) {
            Some(StepRecordAction::Inserted(note)) => {
                assert_eq!((note.beat, note.pitch), (0.0, 60));
            }
            other => panic!("expected insert, got {other:?}"),
        }
        assert_eq!(state.current_beat, 1.0);
        // Space rests, Enter inserts current pitch.
        assert_eq!(
            state.handle_key(egui::Key::Space, none),
            Some(StepRecordAction::Rest {
                beat: 1.0,
                length: 1.0
            })
        );
        state.handle_key(egui::Key::ArrowUp, none);
        assert_eq!(state.pitch, 61);
        match state.handle_key(egui::Key::Enter, none) {
            Some(StepRecordAction::Inserted(note)) => {
                assert_eq!((note.beat, note.pitch), (2.0, 61));
            }
            other => panic!("expected insert, got {other:?}"),
        }
        // Backspace deletes the last entry and steps back to it.
        assert_eq!(
            state.handle_key(egui::Key::Backspace, none),
            Some(StepRecordAction::EntriesChanged)
        );
        assert_eq!(state.current_beat, 2.0);
        assert_eq!(state.entries.len(), 1);
        // Octave shift moves the keyboard base.
        state.handle_key(egui::Key::PageDown, none);
        assert_eq!(state.base_pitch, 48);
        match state.handle_key(egui::Key::Z, none) {
            Some(StepRecordAction::Inserted(note)) => assert_eq!(note.pitch, 48),
            other => panic!("expected insert, got {other:?}"),
        }

        // MIDI input: note-on inserts, velocity 0 (note-off) ignored.
        let mut state = StepRecordState::new(0.0);
        assert_eq!(state.midi_note_input(67, 0), None);
        assert!(state.entries.is_empty());
        let note = state.midi_note_input(67, 100).unwrap();
        assert_eq!((note.pitch, note.velocity), (67, 100));
        assert_eq!(state.current_beat, 1.0);
        assert_eq!(state.pitch, 67);
    }

    #[test]
    fn step_record_captures_channel_and_off_velocity() {
        let mut state = StepRecordState::new(0.0);
        state.channel = 9;
        state.off_velocity = 42;
        let note = state.insert_note();
        assert_eq!((note.channel, note.off_velocity), (9, 42));
        assert_eq!(state.entries[0].channel, 9);
        assert_eq!(state.entries[0].off_velocity, 42);
        state.channel = 3;
        state.off_velocity = 7;
        let note = state.midi_note_input(62, 90).unwrap();
        assert_eq!((note.channel, note.off_velocity), (3, 7));
    }

    #[test]
    fn adversarial_extremes_do_not_panic_or_stick() {
        // Huge / non-finite positions format without overflow.
        let _ = format_mbt(1e30, 4);
        assert_eq!(format_mbt(f32::NAN, 0), "1.1.000");
        assert_eq!(snap_beat(f32::NAN, 0.25), 0.0);
        assert_eq!(snap_beat(1e30, 1e-30), 1e30);
        // Reversed pitch range + zero row height: no clamp panic.
        let mut state = PianoRollState {
            low_pitch: 90,
            high_pitch: 30,
            row_height: 0.0,
            px_per_beat: f32::NAN,
            scroll_beat: f32::INFINITY,
            note_length: f32::NAN,
            ..Default::default()
        };
        let grid = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 300.0));
        assert!((30..=90).contains(&state.pitch_at_y(10.0, grid)));
        // Synthetic frames: zero-length project, delete-everything
        // under a stale drag, drag far outside the window.
        let ctx = egui::Context::default();
        let mut notes = vec![PianoNote::new(0.0, 60)];
        state.drag = Some((99, false, 0.0));
        state.velocity_drag = Some(99);
        state.selected = Some(99);
        for total in [0.0, -5.0, f32::NAN, f32::INFINITY] {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(900.0, 600.0),
                )),
                events: vec![
                    egui::Event::PointerMoved(egui::pos2(-5000.0, 9000.0)),
                    egui::Event::PointerButton {
                        pos: egui::pos2(-5000.0, 9000.0),
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::default(),
                    },
                    egui::Event::PointerButton {
                        pos: egui::pos2(-5000.0, 9000.0),
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::default(),
                    },
                ],
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().show_inside(ui, |ui| {
                    let _ = show_piano_roll(ui, &mut state, &mut notes, total);
                });
            });
            assert!(state.px_per_beat.is_finite() && state.scroll_beat.is_finite());
            assert!(state.drag.is_none() && state.velocity_drag.is_none());
        }
        notes.clear();
        state.fit_to_notes(&notes); // delete everything: no-op
                                    // Step recorder at non-finite positions stays finite.
        let mut step = StepRecordState::new(f32::INFINITY);
        assert!(step.current_beat.is_finite());
        step.current_beat = f32::NAN;
        let note = step.insert_note();
        assert!(note.beat.is_finite() && step.current_beat.is_finite());
        step.step_by(i32::MAX);
        assert!(step.current_beat.is_finite());
    }
}
