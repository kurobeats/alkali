//! M2 timeline UI: paint / erase / select on a beat grid, loop-painting style.
//! Tracks hold painted events (start beat, length beats); the demo
//! loops are conformed to project tempo/key on render.

use eframe::egui;
use egui_phosphor::regular as ph;
use serde::{Deserialize, Serialize};

#[cfg(test)]
use crate::paint_event_into;
use crate::{bass, chords, conform, drums, paint_event_into_qf, SR};
use alkali_audiofile::{read_wav, write_wav, write_wav24, Wav};

#[cfg(test)]
#[path = "click_audit_tests.rs"]
mod click_audit_tests;
#[path = "gui_brand.rs"]
mod gui_brand;
#[path = "gui_dialogs.rs"]
#[allow(dead_code)]
mod gui_dialogs;
#[path = "gui_explorer_full.rs"]
mod gui_explorer_full;
#[path = "gui_ext.rs"]
mod gui_ext;
#[path = "gui_layout.rs"]
mod gui_layout;
#[path = "gui_parity.rs"]
#[allow(dead_code)]
mod gui_parity;
#[path = "gui_piano_step.rs"]
mod gui_piano_step;
#[path = "gui_prefs_wire.rs"]
mod gui_prefs_wire;
#[path = "gui_theme.rs"]
mod gui_theme;
use gui_ext::is_explorer_media;

const TOTAL_BEATS: f32 = 64.0;
/// Track colour palette (reference track fills first).
const TRACK_COLORS: [[u8; 3]; 12] = [
    [89, 115, 168],
    [124, 52, 65],
    [89, 156, 168],
    [93, 65, 129],
    [51, 137, 124],
    [200, 160, 90],
    [220, 110, 150],
    [120, 200, 160],
    [190, 110, 220],
    [90, 200, 200],
    [220, 170, 80],
    [140, 140, 150],
];
const LOOP_BEATS: f32 = 8.0;

/// (surround x, y, stereo samples, x env, y env, LFE env, LFE gain,
/// centre amount, keyframe smoothness)
type Stem = (
    f32,
    f32,
    Vec<f32>,
    Vec<EnvPoint>,
    Vec<EnvPoint>,
    Vec<EnvPoint>,
    f32,
    f32,
    f32,
);

#[derive(Clone, Copy, PartialEq)]
enum EnvMode {
    None,
    Volume,
    Pan,
    Automation,
    Surround,
}

#[derive(Default)]
struct DialogState {
    event: gui_dialogs::EventPropsState,
    prefs: gui_dialogs::PrefsState,
    render: gui_dialogs::RenderAsState,
    record: gui_dialogs::RecordState,
    tempo_key: gui_dialogs::TempoKeyState,
}

/// What a finished beat-map wizard applies to.
#[derive(Clone)]
enum BeatMapTarget {
    Track(usize),
    File(String),
}

/// A recording in progress (Record dialog Start..Stop/Cancel).
struct RecordSession {
    plan: gui_dialogs::RecordPlan,
    /// Audio capture (None for MIDI takes).
    recorder: Option<alkali_engine::Recorder>,
    started: std::time::Instant,
    /// When the count-in ends and the take proper begins.
    record_after: std::time::Instant,
    prev_metronome: bool,
    started_playback: bool,
    /// MIDI notes currently held: (pitch, velocity, start beat offset, channel).
    midi_open: Vec<(u8, u8, f64, u8)>,
    /// Finished MIDI notes:
    /// (pitch, velocity, start offset, length beats, channel, off velocity).
    midi_notes: Vec<(u8, u8, f64, f64, u8, u8)>,
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum CtxKind {
    Track,
    Event,
    Ruler,
    Explorer,
    Envelope,
    Mixer,
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum LoopDrag {
    Start,
    End,
    New(f32),
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum DockTab {
    Chopper,
    Explorer,
    TrackProps,
    Surround,
    Synth,
}

#[derive(Clone, Debug, PartialEq)]
enum PendingAction {
    New,
    OpenDialog,
    OpenPath(String),
    Exit,
    /// Replace current project with parsed JSON (unpack/template/recovery).
    Replace {
        json: String,
        path: String,
        status: String,
    },
}

#[derive(Clone, Copy, PartialEq)]
enum Tool {
    Draw,
    Select,
    Paint,
    Erase,
    Envelope,
    TimeSelection,
}

/// One keyboard binding: an egui key (by name, for stable JSON) plus
/// modifiers. `ctrl` matches Ctrl on Windows/Linux and Cmd on macOS.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Debug)]
struct KeyBinding {
    key: String,
    #[serde(default)]
    ctrl: bool,
    #[serde(default)]
    shift: bool,
    #[serde(default)]
    alt: bool,
}

impl KeyBinding {
    fn new(key: &str, ctrl: bool, shift: bool, alt: bool) -> Self {
        Self {
            key: key.into(),
            ctrl,
            shift,
            alt,
        }
    }
    fn label(&self) -> String {
        // Shift+` is "~" on the reference menus.
        if self.key == "Backtick" && self.shift && !self.ctrl && !self.alt {
            return "~".into();
        }
        let mut s = String::new();
        if self.ctrl {
            s.push_str("Ctrl+");
        }
        if self.alt {
            s.push_str("Alt+");
        }
        if self.shift {
            s.push_str("Shift+");
        }
        s.push_str(match self.key.as_str() {
            "ArrowUp" => "Up",
            "ArrowDown" => "Down",
            "ArrowLeft" => "Left",
            "ArrowRight" => "Right",
            "Backtick" => "`",
            "Comma" => ",",
            "Period" => ".",
            "Slash" => "/",
            "Backslash" => "\\",
            "Semicolon" => ";",
            "Quote" => "'",
            "Minus" => "-",
            "Plus" | "Equals" => "+",
            "OpenBracket" => "[",
            "CloseBracket" => "]",
            key if key.starts_with("Num") && key.len() == 4 => &key[3..],
            key => key,
        });
        s
    }
    fn matches(&self, key: egui::Key, m: egui::Modifiers) -> bool {
        key_from_name(&self.key) == Some(key)
            && self.ctrl == (m.ctrl || m.command)
            && self.shift == m.shift
            && self.alt == m.alt
    }
}

fn key_from_name(name: &str) -> Option<egui::Key> {
    use egui::Key::*;
    Some(match name {
        "ArrowDown" => ArrowDown,
        "ArrowLeft" => ArrowLeft,
        "ArrowRight" => ArrowRight,
        "ArrowUp" => ArrowUp,
        "Escape" => Escape,
        "Tab" => Tab,
        "Backspace" => Backspace,
        "Enter" => Enter,
        "Space" => Space,
        "Insert" => Insert,
        "Delete" => Delete,
        "Home" => Home,
        "End" => End,
        "PageUp" => PageUp,
        "PageDown" => PageDown,
        "Comma" => Comma,
        "Backslash" => Backslash,
        "Slash" => Slash,
        "OpenBracket" => OpenBracket,
        "CloseBracket" => CloseBracket,
        "Backtick" => Backtick,
        "Minus" => Minus,
        "Period" => Period,
        "Plus" => Plus,
        "Equals" => Equals,
        "Semicolon" => Semicolon,
        "Quote" => Quote,
        "Num0" => Num0,
        "Num1" => Num1,
        "Num2" => Num2,
        "Num3" => Num3,
        "Num4" => Num4,
        "Num5" => Num5,
        "Num6" => Num6,
        "Num7" => Num7,
        "Num8" => Num8,
        "Num9" => Num9,
        "F1" => F1,
        "F2" => F2,
        "F3" => F3,
        "F4" => F4,
        "F5" => F5,
        "F6" => F6,
        "F7" => F7,
        "F8" => F8,
        "F9" => F9,
        "F10" => F10,
        "F11" => F11,
        "F12" => F12,
        s if s.len() == 1 => match s.chars().next().unwrap() {
            'A' => A,
            'B' => B,
            'C' => C,
            'D' => D,
            'E' => E,
            'F' => F,
            'G' => G,
            'H' => H,
            'I' => I,
            'J' => J,
            'K' => K,
            'L' => L,
            'M' => M,
            'N' => N,
            'O' => O,
            'P' => P,
            'Q' => Q,
            'R' => R,
            'S' => S,
            'T' => T,
            'U' => U,
            'V' => V,
            'W' => W,
            'X' => X,
            'Y' => Y,
            'Z' => Z,
            _ => return None,
        },
        _ => return None,
    })
}

/// (stable action id, display label, default key, ctrl, shift, alt).
/// Defaults follow docs/keyboard-map.md. egui has no distinct numpad
/// keys, so numpad actions bind the equivalent main-keyboard keys
/// (Plus/Minus/Num4/Num6, Shift+Num8 for '*', Slash for '/').
const KEY_ACTIONS: &[(&str, &str, &str, bool, bool, bool)] = &[
    ("file.new", "New project", "N", true, false, false),
    (
        "file.new_bypass",
        "New project (bypass properties)",
        "N",
        true,
        true,
        false,
    ),
    ("file.open", "Open project", "O", true, false, false),
    ("file.save", "Save project", "S", true, false, false),
    (
        "file.properties",
        "Project properties",
        "Enter",
        false,
        false,
        true,
    ),
    ("file.close", "Close", "F4", false, false, true),
    (
        "window.track_view",
        "Track view window",
        "Num0",
        false,
        false,
        true,
    ),
    (
        "window.explorer",
        "Explorer window",
        "Num1",
        false,
        false,
        true,
    ),
    (
        "window.clip_editor",
        "Clip editor window",
        "Num2",
        false,
        false,
        true,
    ),
    ("window.mixer", "Mixer window", "Num3", false, false, true),
    ("window.video", "Video window", "Num4", false, false, true),
    (
        "window.plugin",
        "Audio plug-in window",
        "Num5",
        false,
        false,
        true,
    ),
    (
        "window.track_props",
        "Track properties window",
        "Num6",
        false,
        false,
        true,
    ),
    (
        "window.surround",
        "Surround panner window",
        "Num7",
        false,
        false,
        true,
    ),
    (
        "window.synth",
        "Soft synth properties window",
        "Num8",
        false,
        false,
        true,
    ),
    (
        "transport.play_stop",
        "Play / stop",
        "Space",
        false,
        false,
        false,
    ),
    ("transport.stop", "Stop", "Escape", false, false, false),
    (
        "transport.loop_play",
        "Looped playback toggle",
        "Q",
        false,
        false,
        false,
    ),
    (
        "transport.play_from_start",
        "Play from start",
        "Space",
        false,
        true,
        false,
    ),
    (
        "transport.play_from_cursor",
        "Play from cursor",
        "Space",
        true,
        false,
        false,
    ),
    (
        "transport.pause",
        "Pause / resume",
        "Enter",
        false,
        false,
        false,
    ),
    ("transport.record", "Record", "R", true, false, false),
    (
        "transport.go_start",
        "Go to start",
        "W",
        false,
        false,
        false,
    ),
    (
        "transport.go_start_home",
        "Go to start (Home combo)",
        "Home",
        true,
        false,
        false,
    ),
    ("transport.go_end", "Go to end", "End", true, false, false),
    (
        "transport.skip_back",
        "Skip back",
        "PageUp",
        false,
        false,
        false,
    ),
    (
        "transport.skip_forward",
        "Skip forward",
        "PageDown",
        false,
        false,
        false,
    ),
    (
        "nav.loop_start",
        "Go to loop region start",
        "Home",
        false,
        false,
        false,
    ),
    (
        "nav.loop_end",
        "Go to loop region end",
        "End",
        false,
        false,
        false,
    ),
    (
        "nav.go_to",
        "Go to (measures/beats)",
        "G",
        true,
        false,
        false,
    ),
    (
        "nav.go_to_time",
        "Go to (absolute time)",
        "G",
        false,
        true,
        false,
    ),
    (
        "nav.prev_marker",
        "Previous marker",
        "ArrowLeft",
        true,
        false,
        false,
    ),
    (
        "nav.next_marker",
        "Next marker",
        "ArrowRight",
        true,
        false,
        false,
    ),
    (
        "nav.prev_edit",
        "Previous event edit point",
        "ArrowLeft",
        true,
        false,
        true,
    ),
    (
        "nav.next_edit",
        "Next event edit point",
        "ArrowRight",
        true,
        false,
        true,
    ),
    (
        "loop.set_in",
        "Loop region in point",
        "I",
        false,
        false,
        false,
    ),
    (
        "loop.set_out",
        "Loop region out point",
        "O",
        false,
        false,
        false,
    ),
    (
        "loop.double",
        "Double loop region",
        "Quote",
        false,
        false,
        false,
    ),
    (
        "loop.halve",
        "Halve loop region",
        "Semicolon",
        false,
        false,
        false,
    ),
    (
        "loop.shift_left",
        "Shift loop region left",
        "Comma",
        false,
        false,
        false,
    ),
    (
        "loop.shift_right",
        "Shift loop region right",
        "Period",
        false,
        false,
        false,
    ),
    (
        "loop.restore",
        "Restore previous loop region",
        "Backspace",
        false,
        false,
        false,
    ),
    ("loop.select", "Select loop region", "Q", false, true, false),
    ("edit.undo", "Undo", "Z", true, false, false),
    ("edit.redo", "Redo", "Z", true, true, false),
    ("edit.cut", "Cut event", "X", true, false, false),
    ("edit.copy", "Copy event", "C", true, false, false),
    ("edit.paste", "Paste event", "V", true, false, false),
    ("edit.paste_repeat", "Paste repeat", "B", true, false, false),
    ("edit.paste_insert", "Paste insert", "V", true, true, false),
    (
        "edit.delete",
        "Delete event / track",
        "Delete",
        false,
        false,
        false,
    ),
    (
        "edit.split",
        "Split event at cursor",
        "S",
        false,
        false,
        false,
    ),
    ("edit.join", "Join events", "J", false, false, false),
    ("edit.fades", "Toggle event fades", "F", false, false, false),
    (
        "edit.render_to_track",
        "Render to new track",
        "M",
        true,
        false,
        false,
    ),
    (
        "edit.trim",
        "Trim event to selection/loop",
        "T",
        true,
        false,
        false,
    ),
    ("edit.duplicate", "Duplicate event", "D", true, true, false),
    (
        "edit.trim_shorter",
        "Trim event shorter",
        "OpenBracket",
        false,
        false,
        false,
    ),
    (
        "edit.trim_longer",
        "Trim event longer",
        "CloseBracket",
        false,
        false,
        false,
    ),
    (
        "pitch.up",
        "Pitch up semitone (numpad +)",
        "Plus",
        false,
        false,
        false,
    ),
    (
        "pitch.down",
        "Pitch down semitone (numpad -)",
        "Minus",
        false,
        false,
        false,
    ),
    (
        "pitch.up_octave",
        "Pitch up octave",
        "Plus",
        true,
        false,
        false,
    ),
    (
        "pitch.down_octave",
        "Pitch down octave",
        "Minus",
        true,
        false,
        false,
    ),
    (
        "pitch.up_four",
        "Pitch up 4 semitones",
        "Plus",
        false,
        true,
        false,
    ),
    (
        "pitch.down_four",
        "Pitch down 4 semitones",
        "Minus",
        false,
        true,
        false,
    ),
    (
        "edit.nudge_left",
        "Nudge event left (numpad 4)",
        "Num4",
        false,
        false,
        false,
    ),
    (
        "edit.nudge_right",
        "Nudge event right (numpad 6)",
        "Num6",
        false,
        false,
        false,
    ),
    (
        "edit.gain_up",
        "Event gain up (numpad *)",
        "Num8",
        false,
        true,
        false,
    ),
    (
        "edit.gain_down",
        "Event gain down (numpad /)",
        "Slash",
        false,
        false,
        false,
    ),
    (
        "view.ripple",
        "Ripple editing toggle",
        "L",
        true,
        false,
        false,
    ),
    ("view.snap", "Snapping toggle", "F8", false, false, false),
    (
        "view.snap_mode",
        "Snap grid only toggle",
        "F8",
        true,
        false,
        false,
    ),
    ("tool.draw", "Draw tool", "D", true, false, false),
    ("tool.cycle", "Cycle tools", "D", false, false, false),
    (
        "tool.cycle_back",
        "Cycle tools backwards",
        "D",
        false,
        true,
        false,
    ),
    ("marker.add", "Add marker", "M", false, false, false),
    ("marker.time", "Add time marker", "H", false, false, false),
    (
        "marker.command",
        "Add command marker",
        "C",
        false,
        false,
        false,
    ),
    ("marker.tempo", "Add tempo marker", "T", false, false, false),
    ("marker.key", "Add key marker", "K", false, false, false),
    (
        "marker.tempo_key",
        "Add tempo + key markers",
        "T",
        false,
        true,
        false,
    ),
    (
        "marker.time_sig",
        "Cycle time signature",
        "K",
        false,
        true,
        false,
    ),
    (
        "marker.region",
        "Add region / CD marker",
        "R",
        false,
        false,
        false,
    ),
    ("env.pan", "Pan envelope", "P", false, false, false),
    ("env.volume", "Volume envelope", "V", false, false, false),
    (
        "env.pan_toggle",
        "Insert/remove pan envelope",
        "P",
        false,
        true,
        false,
    ),
    (
        "env.volume_toggle",
        "Insert/remove volume envelope",
        "V",
        false,
        true,
        false,
    ),
    ("env.fx", "FX automation envelope", "E", false, false, false),
    (
        "env.automation",
        "Plug-in automation envelope",
        "A",
        false,
        false,
        false,
    ),
    ("env.surround", "Surround envelope", "U", false, true, false),
    ("view.show_bus", "Show bus tracks", "U", false, false, false),
    ("track.mute", "Mute current track", "Z", false, false, false),
    ("track.solo", "Solo current track", "X", false, false, false),
    (
        "track.prev",
        "Select previous track",
        "ArrowUp",
        false,
        false,
        true,
    ),
    (
        "track.next",
        "Select next track",
        "ArrowDown",
        false,
        false,
        true,
    ),
    (
        "view.zoom_in",
        "Zoom time in",
        "ArrowUp",
        false,
        false,
        false,
    ),
    (
        "view.zoom_out",
        "Zoom time out",
        "ArrowDown",
        false,
        false,
        false,
    ),
    (
        "view.zoom_in_large",
        "Zoom time in (large)",
        "ArrowUp",
        true,
        false,
        false,
    ),
    (
        "view.zoom_out_large",
        "Zoom time out (large)",
        "ArrowDown",
        true,
        false,
        false,
    ),
    (
        "view.track_height_up",
        "Increase track height",
        "ArrowUp",
        false,
        true,
        false,
    ),
    (
        "view.track_height_down",
        "Decrease track height",
        "ArrowDown",
        false,
        true,
        false,
    ),
    ("midi.mtc", "Generate MTC", "F7", false, false, false),
    ("midi.mtc_trigger", "MTC trigger", "F7", true, false, false),
    (
        "midi.clock",
        "Generate MIDI clock",
        "F7",
        false,
        true,
        false,
    ),
    (
        "midi.realtime",
        "Real-time MIDI toggle",
        "F7",
        false,
        false,
        true,
    ),
    (
        "midi.panic",
        "MIDI panic (all notes off)",
        "F7",
        true,
        true,
        true,
    ),
    (
        "edit.select_all",
        "Select all events",
        "A",
        true,
        false,
        false,
    ),
    ("view.zoom_normal", "Zoom normal", "F9", false, false, false),
    ("view.zoom_edit", "Zoom edit", "F9", false, true, false),
    (
        "view.zoom_overview",
        "Zoom overview",
        "F9",
        true,
        false,
        false,
    ),
    (
        "view.minimize_tracks",
        "Minimize all tracks",
        "Backtick",
        false,
        true,
        false,
    ),
    ("track.midi", "Add MIDI track", "Q", true, false, true),
    ("track.rename", "Rename track", "F2", false, false, false),
    (
        "midi.reset_ports",
        "Reset all MIDI ports",
        "F7",
        true,
        false,
        true,
    ),
    ("help.contents", "Help contents", "F1", false, false, false),
    (
        "help.whats_this",
        "What's this help",
        "F1",
        false,
        true,
        false,
    ),
    (
        "loop.time_select",
        "Time select loop region",
        "L",
        false,
        true,
        false,
    ),
];

/// User-modifiable keyboard bindings, keyed by stable action id.
/// Missing entries fall back to the defaults in KEY_ACTIONS, so old
/// projects and partial binding sets load fine.
#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
struct KeyBindings {
    #[serde(default)]
    map: std::collections::BTreeMap<String, KeyBinding>,
}

impl Default for KeyBindings {
    fn default() -> Self {
        Self {
            map: KEY_ACTIONS
                .iter()
                .map(|(id, _, key, ctrl, shift, alt)| {
                    (id.to_string(), KeyBinding::new(key, *ctrl, *shift, *alt))
                })
                .collect(),
        }
    }
}

impl KeyBindings {
    fn binding(&self, action: &str) -> Option<KeyBinding> {
        if let Some(b) = self.map.get(action) {
            return Some(b.clone());
        }
        KEY_ACTIONS
            .iter()
            .find(|(id, ..)| *id == action)
            .map(|(_, _, key, ctrl, shift, alt)| KeyBinding::new(key, *ctrl, *shift, *alt))
    }
    fn action_for(&self, key: egui::Key, m: egui::Modifiers) -> Option<&'static str> {
        KEY_ACTIONS
            .iter()
            .find_map(|(id, ..)| self.binding(id).filter(|b| b.matches(key, m)).map(|_| *id))
    }
    fn conflicts(&self) -> Vec<String> {
        let mut seen: std::collections::BTreeMap<String, Vec<&str>> =
            std::collections::BTreeMap::new();
        for (id, ..) in KEY_ACTIONS {
            if let Some(b) = self.binding(id) {
                seen.entry(b.label()).or_default().push(id);
            }
        }
        seen.into_iter()
            .filter(|(_, ids)| ids.len() > 1)
            .map(|(label, ids)| format!("{label}: {}", ids.join(", ")))
            .collect()
    }
}

/// Step-recorded note. Old projects stored `(beat, pitch)` pairs; those
/// still load (velocity 100, length 0.5 beats, channel 0,
/// off-velocity 0). Channel/off-velocity are serde-defaulted so
/// projects written before they existed load unchanged.
#[derive(Clone, Copy, Serialize, PartialEq, Debug)]
struct StepNote {
    beat: f32,
    pitch: u8,
    #[serde(default = "default_velocity")]
    velocity: u8,
    #[serde(default = "default_note_length")]
    length: f32,
    /// MIDI channel 0..=15.
    #[serde(default)]
    channel: u8,
    /// Note-off velocity 0..=127 (0 = unknown/default).
    #[serde(default)]
    off_velocity: u8,
}

fn default_velocity() -> u8 {
    100
}
fn default_note_length() -> f32 {
    0.5
}

impl StepNote {
    fn new(beat: f32, pitch: u8) -> Self {
        Self {
            beat,
            pitch,
            velocity: default_velocity(),
            length: default_note_length(),
            channel: 0,
            off_velocity: 0,
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum StepNoteWire {
    Pair((f32, u8)),
    Triple((f32, u8, u8)),
    Full {
        beat: f32,
        pitch: u8,
        #[serde(default = "default_velocity")]
        velocity: u8,
        #[serde(default = "default_note_length")]
        length: f32,
        #[serde(default)]
        channel: u8,
        #[serde(default)]
        off_velocity: u8,
    },
}

impl<'de> Deserialize<'de> for StepNote {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(match StepNoteWire::deserialize(d)? {
            StepNoteWire::Pair((beat, pitch)) => StepNote::new(beat, pitch),
            StepNoteWire::Triple((beat, pitch, velocity)) => StepNote {
                velocity: velocity.clamp(1, 127),
                ..StepNote::new(beat, pitch)
            },
            StepNoteWire::Full {
                beat,
                pitch,
                velocity,
                length,
                channel,
                off_velocity,
            } => StepNote {
                beat,
                pitch,
                velocity: velocity.clamp(1, 127),
                length: length.max(0.05),
                channel: channel.min(15),
                off_velocity: off_velocity.min(127),
            },
        })
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(untagged)]
enum EventWire {
    Pair((f32, f32)),
    Full(EventData),
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
struct EventData {
    start: f32,
    length: f32,
    #[serde(default)]
    source_start: f32,
    #[serde(default)]
    fade_in: f32,
    #[serde(default)]
    fade_out: f32,
    #[serde(default = "default_fade_curve")]
    fade_curve: String,
}

#[derive(Clone, Serialize, PartialEq, Debug)]
struct Event {
    start: f32,
    length: f32,
    source_start: f32,
    fade_in: f32,
    fade_out: f32,
    fade_curve: String,
}

impl Event {
    fn new(start: f32, length: f32) -> Self {
        Self {
            start,
            length,
            source_start: 0.0,
            fade_in: 0.0,
            fade_out: 0.0,
            fade_curve: default_fade_curve(),
        }
    }
    fn end(&self) -> f32 {
        self.start + self.length
    }
}

fn split_event(ev: &Event, beat: f32) -> Option<(Event, Event)> {
    if beat <= ev.start || beat >= ev.end() {
        return None;
    }
    let left_len = beat - ev.start;
    let mut left = ev.clone();
    left.length = left_len;
    left.fade_out = 0.0;
    let mut right = ev.clone();
    right.start = beat;
    right.length = ev.length - left_len;
    right.source_start += left_len;
    right.fade_in = 0.0;
    Some((left, right))
}

impl<'de> Deserialize<'de> for Event {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match EventWire::deserialize(d)? {
            EventWire::Pair((start, length)) => Ok(Event::new(start, length)),
            EventWire::Full(e) => Ok(Event {
                start: e.start,
                length: e.length,
                source_start: e.source_start,
                fade_in: e.fade_in,
                fade_out: e.fade_out,
                fade_curve: e.fade_curve,
            }),
        }
    }
}

fn default_fade_curve() -> String {
    "smooth".into()
}

/// One envelope point: `(beat, value, fade_curve)`. The curve names
/// the shape of the segment *starting* at this point (to the next
/// point): "linear" | "fast" | "slow" | "smooth" | "sharp" | "hold",
/// matching the envelope context menu. Serde is backward compatible:
/// old projects store `[beat, value]` pairs (curve defaults to
/// "linear", preserving their sound); a point is only written in the
/// 3-element form when its curve is not linear. A map form
/// `{"beat":..,"value":..,"curve":..}` is also accepted on read.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct EnvPoint(pub f32, pub f32, pub String);

impl EnvPoint {
    pub(crate) fn new(beat: f32, value: f32) -> Self {
        Self(beat, value, "linear".into())
    }
    pub(crate) fn with_curve(beat: f32, value: f32, curve: &str) -> Self {
        Self(beat, value, curve.to_string())
    }
}

impl From<(f32, f32)> for EnvPoint {
    fn from((beat, value): (f32, f32)) -> Self {
        Self::new(beat, value)
    }
}

impl From<EnvPoint> for (f32, f32) {
    fn from(p: EnvPoint) -> Self {
        (p.0, p.1)
    }
}

impl Serialize for EnvPoint {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeTuple;
        if self.2 == "linear" || self.2.is_empty() {
            let mut tup = serializer.serialize_tuple(2)?;
            tup.serialize_element(&self.0)?;
            tup.serialize_element(&self.1)?;
            tup.end()
        } else {
            let mut tup = serializer.serialize_tuple(3)?;
            tup.serialize_element(&self.0)?;
            tup.serialize_element(&self.1)?;
            tup.serialize_element(&self.2)?;
            tup.end()
        }
    }
}

impl<'de> Deserialize<'de> for EnvPoint {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Wire {
            Triple(f32, f32, String),
            Pair(f32, f32),
            Map {
                beat: f32,
                value: f32,
                #[serde(default = "default_env_curve")]
                curve: String,
            },
        }
        fn default_env_curve() -> String {
            "linear".into()
        }
        Ok(match Wire::deserialize(d)? {
            Wire::Triple(beat, value, curve) => EnvPoint(beat, value, curve),
            Wire::Pair(beat, value) => EnvPoint::new(beat, value),
            Wire::Map { beat, value, curve } => EnvPoint(beat, value, curve),
        })
    }
}

/// Shape of an envelope segment at fraction `t` for a fade curve.
pub(crate) fn env_shape(t: f32, curve: &str) -> f32 {
    let t = t.clamp(0.0, 1.0);
    match curve {
        "fast" => 1.0 - (1.0 - t) * (1.0 - t),
        "slow" => t * t,
        "smooth" => 0.5 - 0.5 * (t * std::f32::consts::PI).cos(),
        "sharp" => t * t * t,
        "hold" => {
            if t >= 1.0 {
                1.0
            } else {
                0.0
            }
        }
        _ => t, // linear
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Track {
    name: String,
    color: [u8; 3],
    muted: bool,
    solo: bool,
    /// Painted audio/MIDI events with source offset and fades.
    events: Vec<Event>,
    /// "chords" | "drums" | "bass" | path to a WAV file
    #[serde(default)]
    source: String,
    /// Linear gain 0.0..=1.5
    #[serde(default = "default_volume")]
    volume: f32,
    /// Envelope points (beat, value). Volume 0..1.5, pan -1..1.
    #[serde(default)]
    vol_env: Vec<EnvPoint>,
    #[serde(default)]
    pan_env: Vec<EnvPoint>,
    /// Beat mapping-detected tempo for files without a loop-metadata chunk.
    #[serde(default)]
    detected_bpm: Option<f64>,
    /// Beat mapping beat times in seconds.
    #[serde(default)]
    beat_map: Vec<f32>,
    #[serde(default = "default_cutoff")]
    fx_cutoff: f32,
    #[serde(default)]
    fx_delay_mix: f32,
    #[serde(default)]
    fx_reverb_mix: f32,
    /// Send level to the shared reverb bus.
    #[serde(default)]
    bus_send: f32,
    /// "loop" | "oneshot" | "beatmapped" — overrides file metadata.
    #[serde(default = "default_track_kind")]
    kind: String,
    #[serde(default)]
    root_note: Option<u8>,
    #[serde(default)]
    plugin_path: String,
    #[serde(default)]
    plugin_id: String,
    /// Surround position: -1 left .. 1 right, -1 front .. 1 rear.
    #[serde(default)]
    surround_x: f32,
    #[serde(default)]
    surround_y: f32,
    /// Plug-in parameter automation points (beat, value).
    #[serde(default)]
    auto_env: Vec<EnvPoint>,
    #[serde(default)]
    auto_param: u32,
    #[serde(default)]
    fx_chorus: f32,
    #[serde(default)]
    fx_flange: f32,
    #[serde(default)]
    fx_drive: f32,
    #[serde(default)]
    eq_low: f32,
    #[serde(default)]
    eq_mid: f32,
    #[serde(default)]
    eq_high: f32,
    /// Step-recorded notes for MIDI tracks.
    #[serde(default)]
    step_notes: Vec<StepNote>,
    #[serde(default)]
    reversed: bool,
    #[serde(default)]
    fx_phaser: f32,
    #[serde(default)]
    fx_ring: f32,
    #[serde(default)]
    fx_autopan: f32,
    #[serde(default)]
    invert: bool,
    /// Generic editor parameter values (param id, value).
    #[serde(default)]
    param_values: Vec<(u32, f64)>,
    #[serde(default)]
    fx_conv: f32,
    #[serde(default = "default_gain")]
    clip_gain: f32,
    #[serde(default)]
    pitch_shift: f32,
    #[serde(default = "default_true")]
    quick_fade: bool,
    #[serde(default)]
    vca_group: u32,
    #[serde(default)]
    playlists: Vec<Vec<Event>>,
    #[serde(default)]
    surround_env: Vec<EnvPoint>,
    #[serde(default)]
    sidechain_from: i32,
    /// Optional DLS/SF2 soundfont path for MIDI tracks.
    #[serde(default)]
    soundfont: String,
    /// Bus track index target for post-fader sends (-1 = shared reverb bus).
    #[serde(default)]
    bus_target: i32,
    #[serde(default = "default_loop_beats")]
    loop_beats: f32,
    #[serde(default)]
    active_playlist: usize,
    /// Live MIDI input channel 0..=15, -1 = omni.
    #[serde(default = "default_midi_channel")]
    midi_channel: i32,
    /// Armed for live MIDI recording.
    #[serde(default)]
    armed: bool,
    /// Surround Y keyframes (beat, -1 front..1 rear).
    #[serde(default)]
    surround_y_env: Vec<EnvPoint>,
    /// LFE send keyframes (beat, gain 0..1).
    #[serde(default)]
    lfe_env: Vec<EnvPoint>,
    #[serde(default = "default_lfe_gain")]
    lfe_gain: f32,
    /// Recorded MIDI CC events (beat, controller, value, channel).
    #[serde(default)]
    cc_events: Vec<(f32, u8, u8, u8)>,
    /// Recorded pitch-bend events (beat, value 0..16383, channel).
    #[serde(default)]
    bend_events: Vec<(f32, u16, u8)>,
    /// Plug-in state bytes, base64 (empty = none captured).
    #[serde(default)]
    plugin_state_b64: String,
    /// Armed for audio recording.
    #[serde(default)]
    audio_armed: bool,
    /// Input monitoring enabled.
    #[serde(default)]
    monitor: bool,
    /// Recorded take file paths (most recent last).
    #[serde(default)]
    takes: Vec<String>,
    /// Full plug-in chain (JSON, gui_full_c::PluginChain preset form),
    /// including bypassed slots. The first active slot is mirrored into
    /// plugin_path/plugin_id/param_values/plugin_state_b64 for the
    /// engine paths that only know a single insert.
    #[serde(default)]
    plugin_chain_json: String,
    /// Soft-synth voice: bank MSB/LSB (CC 0/32) and program.
    #[serde(default)]
    synth_bank_msb: u8,
    #[serde(default)]
    synth_bank_lsb: u8,
    #[serde(default)]
    synth_program: u8,
    /// Surround centre-channel amount 0..=1.
    #[serde(default = "default_surround_center")]
    surround_center: f32,
    /// Surround keyframe interpolation smoothness 0..=1.
    #[serde(default = "default_surround_smoothness")]
    surround_smoothness: f32,
    /// Chopper slice markers per source: `(source, fractions)`.
    /// Absent in old projects (never sliced -> default quarters);
    /// an entry with an empty list means explicitly cleared.
    #[serde(default)]
    chopper_slices_by_source: Vec<(String, Vec<f32>)>,
    /// Per-track row height in px (dragged on the row's bottom
    /// edge); 0 = follow the global track height. Absent in old
    /// projects.
    #[serde(default)]
    row_height: f32,
}
fn default_surround_center() -> f32 {
    0.7
}
fn default_surround_smoothness() -> f32 {
    1.0
}
fn default_lfe_gain() -> f32 {
    0.8
}
fn default_midi_channel() -> i32 {
    -1
}

fn default_true() -> bool {
    true
}
fn default_volume() -> f32 {
    0.5
}
fn default_cutoff() -> f32 {
    18_000.0
}
fn default_track_kind() -> String {
    "loop".into()
}

#[derive(Serialize, Deserialize)]
struct Project {
    bpm: f64,
    key_shift: f64,
    tracks: Vec<Track>,
    #[serde(default = "default_end_beat")]
    end_beat: f32,
    #[serde(default)]
    key_root: i32,
    #[serde(default = "default_key_major")]
    key_major: bool,
    #[serde(default = "default_time_sig_num")]
    time_sig_num: u32,
    #[serde(default = "default_time_sig_den")]
    time_sig_den: u32,
    #[serde(default)]
    markers: Vec<f32>,
    #[serde(default)]
    tempo_env: Vec<EnvPoint>,
    /// Real tempo markers (beat, BPM); piecewise-constant from each marker.
    #[serde(default)]
    tempo_markers: Vec<(f32, f64)>,
    /// Markers flagged as CD track starts (beats).
    #[serde(default)]
    cd_markers: Vec<f32>,
    #[serde(default)]
    key_env: Vec<EnvPoint>,
    #[serde(default = "default_grid_snap")]
    grid_snap: f32,
    #[serde(default)]
    loop_enabled: bool,
    #[serde(default = "default_loop_region")]
    loop_region: (f32, f32),
    #[serde(default)]
    punch_enabled: bool,
    #[serde(default = "default_vca_gains")]
    vca_gains: [f32; 4],
    #[serde(default = "default_light_theme")]
    light_theme: bool,
    /// "light" | "dark" | "auto"; absent in old projects (then
    /// `light_theme` decides, see apply_project).
    #[serde(default = "default_theme_mode")]
    theme_mode: String,
    #[serde(default)]
    show_timecode: bool,
    #[serde(default)]
    key_bindings: KeyBindings,
    #[serde(default)]
    time_markers: Vec<f32>,
    #[serde(default)]
    command_markers: Vec<f32>,
    #[serde(default = "default_gain")]
    master_volume: f32,
    #[serde(default)]
    master_muted: bool,
    #[serde(default)]
    master_solo: bool,
    #[serde(default = "default_volume")]
    preview_volume: f32,
    #[serde(default)]
    preview_muted: bool,
    #[serde(default)]
    preview_solo: bool,
    /// Named markers / regions: `(beat, name)`.
    #[serde(default)]
    marker_names: Vec<(f32, String)>,
    #[serde(default)]
    region_names: Vec<(f32, String)>,
}

fn default_end_beat() -> f32 {
    TOTAL_BEATS
}
fn default_key_major() -> bool {
    true
}
fn default_time_sig_num() -> u32 {
    4
}
fn default_time_sig_den() -> u32 {
    4
}
fn default_grid_snap() -> f32 {
    1.0
}
fn default_loop_region() -> (f32, f32) {
    (0.0, 32.0)
}
fn default_light_theme() -> bool {
    true
}
fn default_theme_mode() -> String {
    "light".into()
}
fn default_vca_gains() -> [f32; 4] {
    [1.0; 4]
}

/// (grid left, pixels per beat, header width, row (top,bottom) spans, grid rect)
type DropGeometry = (f32, f32, f32, Vec<(f32, f32)>, egui::Rect);

type ExplorerCache = (
    String,
    Option<std::time::SystemTime>,
    bool,
    std::rc::Rc<Vec<String>>,
    std::rc::Rc<Vec<String>>,
    // Count of would-be-listed items hidden for non-UTF-8 names.
    usize,
);
type ExplorerInfoCache = (String, Option<(std::time::SystemTime, u64)>, String);

pub struct AlkaliApp {
    bpm: f64,
    key_shift: f64,
    key_root: i32,
    key_major: bool,
    end_beat: f32,
    project_path: String,
    /// Legacy file (.acd/.acd.bak) this project was opened from;
    /// drives the Save-As default name. Empty otherwise.
    legacy_source_path: String,
    window_title: String,
    event_clipboard: Option<Event>,
    tool: Tool,
    tracks: Vec<Track>,
    selected: Option<(usize, usize)>,
    drag_start: Option<(usize, f32)>,
    status: String,
    player: Option<alkali_engine::StreamingPlayer>,
    loop_enabled: bool,
    loop_region: (f32, f32),
    current_track: usize,
    explorer_dir: String,
    explorer_selected: Option<String>,
    peaks: std::collections::HashMap<String, Vec<f32>>,
    env_mode: EnvMode,
    ripple: bool,
    video_path: String,
    time_sig_num: u32,
    time_sig_den: u32,
    /// Tempo envelope points (beat, bpm multiplier).
    tempo_env: Vec<EnvPoint>,
    tempo_markers: Vec<(f32, f64)>,
    cd_markers: Vec<f32>,
    selected_note: Option<usize>,
    video_thumbs: std::collections::HashMap<String, Vec<egui::TextureHandle>>,
    key_env: Vec<EnvPoint>,
    undo_stack: Vec<String>,
    redo_stack: Vec<String>,
    markers: Vec<f32>,
    metronome: bool,
    last_autosave: std::time::Instant,
    editor_params: Vec<alkali_plugins::ParamInfo>,
    /// Compat mirror of the resolved theme (Preferences checkbox,
    /// old project files): Light = true, Dark = false, Auto =
    /// whatever the OS theme last resolved to. Drawing reads
    /// gui_theme::palette().
    light_theme: bool,
    theme_mode: gui_theme::ThemeMode,
    vca_gains: [f32; 4],
    show_timecode: bool,
    punch_enabled: bool,
    goto_beat: String,
    grid_snap: f32,
    show_mixer: bool,
    last_bpm: f64,
    last_key: f64,
    show_prefs: bool,
    time_selection: Option<(f32, f32)>,
    dock_state: egui_dock::DockState<String>,
    show_dock: bool,
    /// Whether the optional dock tabs (Track Props / Surround / Soft Synth)
    /// have been opened; keeps the default dock strip to Chopper/Explorer.
    dock_open: [bool; 3],
    key_bindings: KeyBindings,
    rebind_action: Option<String>,
    cursor_beat: f32,
    paused_beat: Option<f32>,
    snap_enabled: bool,
    loop_history: Vec<(f32, f32)>,
    zoom: f32,
    view_start: f32,
    track_height: f32,
    show_explorer: bool,
    show_clip_editor: bool,
    show_video: bool,
    show_plugin: bool,
    show_track_props: bool,
    show_surround: bool,
    show_synth: bool,
    goto_focus: bool,
    goto_time_mode: bool,
    time_markers: Vec<f32>,
    command_markers: Vec<f32>,
    realtime_midi: bool,
    midi_listener: Option<alkali_midi::MidiInputListener>,
    /// Live notes in flight: (track, pitch, start_beat, velocity, channel).
    live_notes: Vec<(usize, u8, f32, u8, u8)>,
    /// Beat playback started from (streaming position is relative).
    play_offset_beat: f32,
    /// Effective tempo markers for the current playback (for playhead).
    play_markers: Vec<(f32, f64)>,
    /// Live-edit snapshot slot shared with the producer thread.
    snapshot_slot: Option<alkali_engine::SnapshotSlot>,
    play_device_rate: u32,
    play_snapshot_hash: String,
    snapshot_dirty_since: Option<std::time::Instant>,
    show_analysis: bool,
    collapsed_tracks: Vec<bool>,
    fader_modes: Vec<u8>,
    lock_envelopes: bool,
    show_toolbar: bool,
    show_status_bar: bool,
    show_bus_tracks: bool,
    renaming_track: Option<usize>,
    master_volume: f32,
    master_muted: bool,
    master_solo: bool,
    preview_volume: f32,
    preview_muted: bool,
    preview_solo: bool,
    master_peak: (f32, f32),
    preview_peak: (f32, f32),
    track_peaks: Vec<(f32, f32)>,
    bus_peaks: Vec<(f32, f32)>,
    play_meter_sink: Option<alkali_engine::MeterSink>,
    last_grid_w: f32,
    noise_profile: Option<Vec<f32>>,
    spec_lo: f32,
    spec_hi: f32,
    gen_freq: f32,
    analysis_readout: String,
    ext: gui_ext::ExtState,
    dock_tab: DockTab,
    chopper_slices: Vec<f32>,
    chopper_selected: Option<usize>,
    ctx_menu: Option<(CtxKind, egui::Pos2, usize, usize)>,
    loop_drag: Option<LoopDrag>,
    track_scroll: f32,
    explorer_hover: Option<String>,
    explorer_auto_preview: bool,
    explorer_favorites: Vec<String>,
    show_event_props: bool,
    show_render_as: bool,
    show_record_dialog: bool,
    show_tempo_key: bool,
    master_meter: gui_parity::MeterState,
    preview_meter: gui_parity::MeterState,
    bus_meters: Vec<gui_parity::MeterState>,
    track_meters: Vec<gui_parity::MeterState>,
    dialog_state: DialogState,
    show_event_list: bool,
    show_step_record: bool,
    show_plugin_chooser: bool,
    show_project_props: bool,
    show_about: bool,
    project_props_tab: usize,
    about_tab: usize,
    step_size: f32,
    step_pitch: u8,
    step_velocity: u8,
    project_title: String,
    project_artist: String,
    project_engineer: String,
    project_copyright: String,
    project_comments: String,
    // --- full-parity wiring state ---
    drop_choice: gui_explorer_full::DropChoiceState,
    delete_confirm: gui_explorer_full::DeleteConfirmState,
    rename_state: gui_explorer_full::RenameState,
    chopper: gui_parity::ChopperState,
    /// Source key the chopper state/peaks were seeded from.
    chopper_source: String,
    chopper_slice_undo: Vec<Vec<f32>>,
    chopper_focused: bool,
    peaks_right: std::collections::HashMap<String, Vec<f32>>,
    beat_map_wizard: Option<gui_parity::BeatMapWizard>,
    beat_map_target: Option<BeatMapTarget>,
    piano: gui_piano_step::PianoRollState,
    piano_track: Option<usize>,
    /// Pending audition note-off: (pitch, when).
    audition_off: Option<(u8, std::time::Instant)>,
    step_record: gui_piano_step::StepRecordState,
    step_record_was_open: bool,
    prefs_was_open: bool,
    prefs_snapshot: Option<gui_dialogs::PrefsState>,
    prefs_audio_outputs: Vec<String>,
    prefs_audio_inputs: Vec<String>,
    prefs_midi_inputs: Vec<String>,
    prefs_midi_outputs: Vec<String>,
    prefs_instruments: Vec<gui_dialogs::InstrumentInfo>,
    record_was_open: bool,
    record_inputs: Vec<String>,
    record_midi_inputs: Vec<String>,
    record_session: Option<RecordSession>,
    /// Input stream opened while the Record dialog is up, for metering
    /// (and reused as the take recorder on Start).
    record_meter: Option<alkali_engine::Recorder>,
    record_meter_tried: bool,
    explorer_right_drag: Option<(String, egui::Pos2)>,
    timeline_rect: Option<egui::Rect>,
    env_select_all: bool,
    // Live copies of preference effects (see apply_prefs_effects).
    autosave_interval: Option<std::time::Duration>,
    undo_limit: Option<usize>,
    confirm_media_delete: bool,
    tempo_min_bpm: f32,
    tempo_max_bpm: f32,
    midi_input_channel: Option<u8>,
    draw_event_contents: bool,
    show_splash_window: bool,
    splash_opened: Option<std::time::Instant>,
    // --- audit-fix wiring state ---
    selected_events: Vec<(usize, usize)>,
    snap_grid_only: bool,
    show_video_track: bool,
    bus_env_visible: bool,
    publish_title: String,
    publish_author: String,
    show_publish_setup: bool,
    show_fit_to_time: bool,
    fit_to_time_beats: f32,
    show_insert_time: bool,
    insert_time_beats: f32,
    show_help_contents: bool,
    show_shortcuts: bool,
    show_customize_toolbar: bool,
    toolbar_groups: [bool; 6],
    env_set_to: Option<(usize, usize, String)>,
    default_track_volume: Option<f32>,
    explorer_multi: Vec<String>,
    master_bus_surround: bool,
    additional_buses: u32,
    lfe_filter: bool,
    lfe_cutoff: String,
    lfe_quality: String,
    start_new_projects: bool,
    /// Preferences-wiring live state (gui_prefs_wire).
    wire: gui_prefs_wire::WireState,
    saved_snapshot: String,
    pending_action: Option<PendingAction>,
    error_dialog: Option<String>,
    explorer_focused: bool,
    explorer_tree_scroll: f32,
    explorer_file_scroll: f32,
    explorer_view_details: bool,
    /// Cached Explorer listing: (dir, dir mtime, readable, subdirs,
    /// media entries). Re-scanning + sorting a huge folder twice
    /// per frame froze the UI; mtime invalidation still picks up
    /// files deleted/added while browsing.
    explorer_cache: Option<ExplorerCache>,
    /// Cached Explorer info line: (path, (mtime, len), text). The
    /// info line previously decoded the whole selected file (and
    /// parsed legacy projects) on every frame.
    explorer_info_cache: Option<ExplorerInfoCache>,
    env_drag: Option<(usize, u8, usize)>,
    select_drag: Option<(usize, f32)>,
    prefs_kb_snapshot: Option<KeyBindings>,
    render_overwrite: Option<gui_dialogs::RenderAsState>,
    suppress_grid_until_release: bool,
    /// (grid_x, px_per_beat, view_start, row tops+heights, grid rect)
    drop_geometry: Option<DropGeometry>,
    loop_drag_before: Option<(f32, f32, bool)>,
    bus_menu_track: Option<usize>,
    /// Last dock panel rect + edge-press tracking, for persisting
    /// the dock height and double-click-to-reset on its top edge.
    dock_rect: Option<egui::Rect>,
    dock_edge_press: Option<(f64, egui::Pos2)>,
    dock_resizing: bool,
    piano_rect: Option<egui::Rect>,
    piano_edge_press: Option<(f64, egui::Pos2)>,
    piano_resizing: bool,
}

impl Default for AlkaliApp {
    fn default() -> Self {
        let ext = gui_ext::ExtState::load();
        let loaded_prefs = ext.prefs.clone();
        let loaded_kb = ext.key_bindings.clone();
        let loaded_favorites = ext.favorites.clone();
        let mut app = Self {
            bpm: 120.0,
            key_shift: 0.0,
            key_root: 0,
            key_major: true,
            end_beat: TOTAL_BEATS,
            project_path: String::new(),
            legacy_source_path: String::new(),
            window_title: "Alkali".into(),
            event_clipboard: None,
            tool: Tool::Draw,
            tracks: vec![
                Track {
                    name: "Chords (Am)".into(),
                    source: "chords".into(),
                    volume: 0.5,
                    vol_env: vec![
                        EnvPoint::new(0.0, 0.2),
                        EnvPoint::new(8.0, 1.0),
                        EnvPoint::new(24.0, 1.0),
                        EnvPoint::new(32.0, 0.3),
                    ],
                    pan_env: vec![EnvPoint::new(0.0, -0.4), EnvPoint::new(32.0, 0.4)],
                    detected_bpm: None,
                    beat_map: vec![],
                    fx_cutoff: 18_000.0,
                    fx_delay_mix: 0.0,
                    fx_reverb_mix: 0.0,
                    bus_send: 0.0,
                    kind: "loop".into(),
                    root_note: None,
                    plugin_path: String::new(),
                    plugin_id: String::new(),
                    surround_x: 0.0,
                    surround_y: -1.0,
                    auto_env: vec![],
                    auto_param: 0,
                    fx_chorus: 0.0,
                    fx_flange: 0.0,
                    fx_drive: 0.0,
                    eq_low: 0.0,
                    eq_mid: 0.0,
                    eq_high: 0.0,
                    step_notes: vec![],
                    reversed: false,
                    fx_phaser: 0.0,
                    fx_ring: 0.0,
                    fx_autopan: 0.0,
                    invert: false,
                    param_values: vec![],
                    fx_conv: 0.0,
                    clip_gain: 1.0,
                    pitch_shift: 0.0,
                    quick_fade: true,
                    vca_group: 0,
                    playlists: vec![],
                    active_playlist: 0,
                    surround_env: vec![],
                    sidechain_from: -1,
                    soundfont: String::new(),
                    bus_target: -1,
                    loop_beats: 8.0,
                    midi_channel: -1,
                    armed: false,
                    surround_y_env: vec![],
                    lfe_env: vec![],
                    lfe_gain: 0.8,
                    cc_events: vec![],
                    bend_events: vec![],
                    plugin_state_b64: String::new(),
                    audio_armed: false,
                    monitor: false,
                    takes: vec![],
                    plugin_chain_json: String::new(),
                    synth_bank_msb: 0,
                    synth_bank_lsb: 0,
                    synth_program: 0,
                    surround_center: 0.7,
                    surround_smoothness: 1.0,
                    chopper_slices_by_source: vec![],
                    row_height: 0.0,
                    color: [89, 115, 168],
                    muted: false,
                    solo: false,
                    events: vec![Event::new(0.0, 32.0)],
                },
                Track {
                    name: "Drums".into(),
                    source: "drums".into(),
                    volume: 0.5,
                    vol_env: vec![],
                    pan_env: vec![],
                    detected_bpm: None,
                    beat_map: vec![],
                    fx_cutoff: 18_000.0,
                    fx_delay_mix: 0.0,
                    fx_reverb_mix: 0.0,
                    bus_send: 0.0,
                    kind: "loop".into(),
                    root_note: None,
                    plugin_path: String::new(),
                    plugin_id: String::new(),
                    surround_x: 0.0,
                    surround_y: -1.0,
                    auto_env: vec![],
                    auto_param: 0,
                    fx_chorus: 0.0,
                    fx_flange: 0.0,
                    fx_drive: 0.0,
                    eq_low: 0.0,
                    eq_mid: 0.0,
                    eq_high: 0.0,
                    step_notes: vec![],
                    reversed: false,
                    fx_phaser: 0.0,
                    fx_ring: 0.0,
                    fx_autopan: 0.0,
                    invert: false,
                    param_values: vec![],
                    fx_conv: 0.0,
                    clip_gain: 1.0,
                    pitch_shift: 0.0,
                    quick_fade: true,
                    vca_group: 0,
                    playlists: vec![],
                    active_playlist: 0,
                    surround_env: vec![],
                    sidechain_from: -1,
                    soundfont: String::new(),
                    bus_target: -1,
                    loop_beats: 8.0,
                    midi_channel: -1,
                    armed: false,
                    surround_y_env: vec![],
                    lfe_env: vec![],
                    lfe_gain: 0.8,
                    cc_events: vec![],
                    bend_events: vec![],
                    plugin_state_b64: String::new(),
                    audio_armed: false,
                    monitor: false,
                    takes: vec![],
                    plugin_chain_json: String::new(),
                    synth_bank_msb: 0,
                    synth_bank_lsb: 0,
                    synth_program: 0,
                    surround_center: 0.7,
                    surround_smoothness: 1.0,
                    chopper_slices_by_source: vec![],
                    row_height: 0.0,
                    color: [124, 52, 65],
                    muted: false,
                    solo: false,
                    events: vec![Event::new(8.0, 24.0)],
                },
                Track {
                    name: "Bass (A)".into(),
                    source: "bass".into(),
                    volume: 0.5,
                    vol_env: vec![],
                    pan_env: vec![],
                    detected_bpm: None,
                    beat_map: vec![],
                    fx_cutoff: 18_000.0,
                    fx_delay_mix: 0.0,
                    fx_reverb_mix: 0.0,
                    bus_send: 0.0,
                    kind: "loop".into(),
                    root_note: None,
                    plugin_path: String::new(),
                    plugin_id: String::new(),
                    surround_x: 0.0,
                    surround_y: -1.0,
                    auto_env: vec![],
                    auto_param: 0,
                    fx_chorus: 0.0,
                    fx_flange: 0.0,
                    fx_drive: 0.0,
                    eq_low: 0.0,
                    eq_mid: 0.0,
                    eq_high: 0.0,
                    step_notes: vec![],
                    reversed: false,
                    fx_phaser: 0.0,
                    fx_ring: 0.0,
                    fx_autopan: 0.0,
                    invert: false,
                    param_values: vec![],
                    fx_conv: 0.0,
                    clip_gain: 1.0,
                    pitch_shift: 0.0,
                    quick_fade: true,
                    vca_group: 0,
                    playlists: vec![],
                    active_playlist: 0,
                    surround_env: vec![],
                    sidechain_from: -1,
                    soundfont: String::new(),
                    bus_target: -1,
                    loop_beats: 8.0,
                    midi_channel: -1,
                    armed: false,
                    surround_y_env: vec![],
                    lfe_env: vec![],
                    lfe_gain: 0.8,
                    cc_events: vec![],
                    bend_events: vec![],
                    plugin_state_b64: String::new(),
                    audio_armed: false,
                    monitor: false,
                    takes: vec![],
                    plugin_chain_json: String::new(),
                    synth_bank_msb: 0,
                    synth_bank_lsb: 0,
                    synth_program: 0,
                    surround_center: 0.7,
                    surround_smoothness: 1.0,
                    chopper_slices_by_source: vec![],
                    row_height: 0.0,
                    color: [51, 137, 124],
                    muted: false,
                    solo: false,
                    events: vec![Event::new(16.0, 16.0)],
                },
            ],
            selected: None,
            drag_start: None,
            status: "Demo project (not saved). Paint with the mouse, Space = play/stop. Ctrl+N = new empty project, Ctrl+S = save a copy.".into(),
            player: None,
            loop_enabled: true,
            loop_region: (0.0, 32.0),
            current_track: 0,
            explorer_dir: gui_parity::explorer_roots()
                .first()
                .map(|(_, p)| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| ".".into()),
            explorer_selected: None,
            peaks: std::collections::HashMap::new(),
            env_mode: EnvMode::None,
            ripple: false,
            video_path: String::new(),
            time_sig_num: 4,
            time_sig_den: 4,
            tempo_env: vec![],
            tempo_markers: vec![],
            cd_markers: vec![],
            selected_note: None,
            video_thumbs: std::collections::HashMap::new(),
            key_env: vec![],
            undo_stack: vec![],
            redo_stack: vec![],
            markers: vec![],
            metronome: false,
            last_autosave: std::time::Instant::now(),
            editor_params: vec![],
            light_theme: true,
            theme_mode: gui_theme::ThemeMode::Light,
            vca_gains: [1.0; 4],
            show_timecode: false,
            punch_enabled: false,
            goto_beat: String::new(),
            grid_snap: 1.0,
            show_mixer: true,
            last_bpm: 120.0,
            last_key: 0.0,
            show_prefs: false,
            time_selection: None,
            dock_state: egui_dock::DockState::new(vec![
                "Explorer".into(),
                "Mixer".into(),
                "Notes".into(),
            ]),
            show_dock: false,
            dock_open: [false; 3],
            key_bindings: loaded_kb,
            rebind_action: None,
            cursor_beat: 0.0,
            paused_beat: None,
            snap_enabled: true,
            loop_history: vec![],
            zoom: 1.0,
            view_start: 0.0,
            track_height: 46.0,
            show_explorer: true,
            show_clip_editor: false,
            show_video: false,
            show_plugin: false,
            show_track_props: false,
            show_surround: false,
            show_synth: false,
            goto_focus: false,
            goto_time_mode: false,
            time_markers: vec![],
            command_markers: vec![],
            realtime_midi: false,
            midi_listener: None,
            live_notes: vec![],
            play_offset_beat: 0.0,
            play_markers: vec![],
            snapshot_slot: None,
            play_device_rate: SR,
            play_snapshot_hash: String::new(),
            snapshot_dirty_since: None,
            show_analysis: false,
            noise_profile: None,
            spec_lo: 50.0,
            spec_hi: 400.0,
            gen_freq: 440.0,
            analysis_readout: String::new(),
            collapsed_tracks: vec![],
            fader_modes: vec![],
            lock_envelopes: false,
            show_toolbar: true,
            show_status_bar: true,
            show_bus_tracks: true,
            renaming_track: None,
            master_volume: 1.0,
            master_muted: false,
            master_solo: false,
            preview_volume: 0.5,
            preview_muted: false,
            preview_solo: false,
            master_peak: (0.0, 0.0),
            preview_peak: (0.0, 0.0),
            track_peaks: vec![],
            bus_peaks: vec![],
            play_meter_sink: None,
            last_grid_w: 1600.0,
            ext,
            dock_tab: DockTab::Explorer,
            chopper_slices: vec![0.25, 0.5, 0.75],
            chopper_selected: None,
            ctx_menu: None,
            loop_drag: None,
            track_scroll: 0.0,
            explorer_hover: None,
            explorer_auto_preview: false,
            explorer_favorites: loaded_favorites,
            show_event_props: false,
            show_render_as: false,
            show_record_dialog: false,
            show_tempo_key: false,
            master_meter: gui_parity::MeterState::default(),
            preview_meter: gui_parity::MeterState::default(),
            bus_meters: vec![],
            track_meters: vec![],
            dialog_state: DialogState {
                prefs: loaded_prefs,
                ..DialogState::default()
            },
            show_event_list: false,
            show_step_record: false,
            show_plugin_chooser: false,
            show_project_props: false,
            show_about: false,
            project_props_tab: 0,
            about_tab: 0,
            step_size: 0.25,
            step_pitch: 60,
            step_velocity: 100,
            project_title: String::new(),
            project_artist: String::new(),
            project_engineer: String::new(),
            project_copyright: String::new(),
            project_comments: String::new(),
            drop_choice: gui_explorer_full::DropChoiceState::default(),
            delete_confirm: gui_explorer_full::DeleteConfirmState::default(),
            rename_state: gui_explorer_full::RenameState::default(),
            chopper: {
                let mut state = gui_parity::ChopperState::default();
                state.slices = vec![0.25, 0.5, 0.75];
                state
            },
            chopper_source: String::new(),
            chopper_slice_undo: Vec::new(),
            chopper_focused: false,
            peaks_right: std::collections::HashMap::new(),
            beat_map_wizard: None,
            beat_map_target: None,
            piano: gui_piano_step::PianoRollState::default(),
            piano_track: None,
            audition_off: None,
            step_record: gui_piano_step::StepRecordState::default(),
            step_record_was_open: false,
            prefs_was_open: false,
            prefs_snapshot: None,
            prefs_audio_outputs: Vec::new(),
            prefs_audio_inputs: Vec::new(),
            prefs_midi_inputs: Vec::new(),
            prefs_midi_outputs: Vec::new(),
            prefs_instruments: Vec::new(),
            record_was_open: false,
            record_inputs: Vec::new(),
            record_midi_inputs: Vec::new(),
            record_session: None,
            record_meter: None,
            record_meter_tried: false,
            explorer_right_drag: None,
            timeline_rect: None,
            env_select_all: false,
            autosave_interval: Some(std::time::Duration::from_secs(300)),
            undo_limit: None,
            confirm_media_delete: true,
            tempo_min_bpm: 70.0,
            tempo_max_bpm: 200.0,
            midi_input_channel: None,
            draw_event_contents: true,
            show_splash_window: false,
            splash_opened: None,
            selected_events: Vec::new(),
            snap_grid_only: false,
            show_video_track: true,
            bus_env_visible: true,
            publish_title: String::new(),
            publish_author: String::new(),
            show_publish_setup: false,
            show_fit_to_time: false,
            fit_to_time_beats: 8.0,
            show_insert_time: false,
            insert_time_beats: 4.0,
            show_help_contents: false,
            show_shortcuts: false,
            show_customize_toolbar: false,
            toolbar_groups: [true; 6],
            env_set_to: None,
            default_track_volume: None,
            explorer_multi: Vec::new(),
            master_bus_surround: false,
            additional_buses: 4,
            lfe_filter: true,
            lfe_cutoff: "120 (Dolby pro/film)".to_string(),
            lfe_quality: "Good".to_string(),
            start_new_projects: false,
            wire: gui_prefs_wire::WireState::default(),
            saved_snapshot: String::new(),
            pending_action: None,
            error_dialog: None,
            explorer_focused: false,
            explorer_tree_scroll: 0.0,
            explorer_file_scroll: 0.0,
            explorer_view_details: false,
            explorer_cache: None,
            explorer_info_cache: None,
            env_drag: None,
            select_drag: None,
            prefs_kb_snapshot: None,
            render_overwrite: None,
            suppress_grid_until_release: false,
            drop_geometry: None,
            loop_drag_before: None,
            bus_menu_track: None,
            dock_rect: None,
            dock_edge_press: None,
            dock_resizing: false,
            piano_rect: None,
            piano_edge_press: None,
            piano_resizing: false,
        };
        // Persisted preferences take effect from startup.
        app.apply_prefs_effects(false);
        app.saved_snapshot = app.snapshot();
        app
    }
}

fn default_gain() -> f32 {
    1.0
}
fn default_loop_beats() -> f32 {
    8.0
}
fn blank_track(name: &str, kind: &str, color: [u8; 3]) -> Track {
    Track {
        name: name.into(),
        color,
        muted: false,
        solo: false,
        events: vec![],
        source: String::new(),
        volume: 0.5,
        vol_env: vec![],
        pan_env: vec![],
        detected_bpm: None,
        beat_map: vec![],
        fx_cutoff: 18_000.0,
        fx_delay_mix: 0.0,
        fx_reverb_mix: 0.0,
        bus_send: 0.0,
        kind: kind.into(),
        root_note: None,
        plugin_path: String::new(),
        plugin_id: String::new(),
        surround_x: 0.0,
        surround_y: -1.0,
        auto_env: vec![],
        auto_param: 0,
        fx_chorus: 0.0,
        fx_flange: 0.0,
        fx_drive: 0.0,
        eq_low: 0.0,
        eq_mid: 0.0,
        eq_high: 0.0,
        step_notes: vec![],
        reversed: false,
        fx_phaser: 0.0,
        fx_ring: 0.0,
        fx_autopan: 0.0,
        invert: false,
        param_values: vec![],
        fx_conv: 0.0,
        clip_gain: 1.0,
        pitch_shift: 0.0,
        quick_fade: true,
        vca_group: 0,
        playlists: vec![],
        active_playlist: 0,
        surround_env: vec![],
        sidechain_from: -1,
        soundfont: String::new(),
        bus_target: -1,
        loop_beats: 8.0,
        midi_channel: -1,
        armed: false,
        surround_y_env: vec![],
        lfe_env: vec![],
        lfe_gain: 0.8,
        cc_events: vec![],
        bend_events: vec![],
        plugin_state_b64: String::new(),
        audio_armed: false,
        monitor: false,
        takes: vec![],
        plugin_chain_json: String::new(),
        synth_bank_msb: 0,
        synth_bank_lsb: 0,
        synth_program: 0,
        surround_center: 0.7,
        surround_smoothness: 1.0,
        chopper_slices_by_source: vec![],
        row_height: 0.0,
    }
}
#[cfg(test)]
fn snap(beat: f32) -> f32 {
    beat.round().clamp(0.0, TOTAL_BEATS)
}
#[cfg(test)]
fn snap_grid(beat: f32, grid: f32) -> f32 {
    let g = grid.max(0.05);
    ((beat / g).round() * g).clamp(0.0, TOTAL_BEATS)
}
fn snap_to(beat: f32, limit: f32) -> f32 {
    beat.round().clamp(0.0, limit)
}
fn snap_grid_to(beat: f32, grid: f32, limit: f32) -> f32 {
    let g = grid.max(0.05);
    ((beat / g).round() * g).clamp(0.0, limit)
}

/// Per-track FX parameters for the streaming (stateful) chain. Convolution
/// and plug-in processing stay offline-only; playback falls back to the
/// rendered mix when a track uses them.
fn chain_params(track: &Track, bpm: f64) -> alkali_engine::ChainParams {
    alkali_engine::ChainParams {
        fx: alkali_engine::fx::FxParams {
            cutoff_hz: track.fx_cutoff,
            delay_seconds: (60.0 / bpm * 0.75) as f32,
            delay_mix: track.fx_delay_mix,
            delay_feedback: 0.35,
            reverb_mix: track.fx_reverb_mix,
        },
        fx2: alkali_engine::fx2::Fx2Params {
            chorus_mix: track.fx_chorus,
            flange_mix: track.fx_flange,
            drive: track.fx_drive,
            eq_low_db: track.eq_low,
            eq_mid_db: track.eq_mid,
            eq_high_db: track.eq_high,
        },
        fx3: alkali_engine::fx3::Fx3Params {
            phaser_mix: track.fx_phaser,
            ring_mix: track.fx_ring,
            autopan_depth: track.fx_autopan,
            invert: track.invert,
            dc_remove: true,
        },
    }
}

fn apply_fx_chain(track: &Track, stem: &mut Vec<f32>, bpm: f64) {
    alkali_engine::fx::process(
        stem,
        SR,
        &alkali_engine::fx::FxParams {
            cutoff_hz: track.fx_cutoff,
            delay_seconds: (60.0 / bpm * 0.75) as f32,
            delay_mix: track.fx_delay_mix,
            delay_feedback: 0.35,
            reverb_mix: track.fx_reverb_mix,
        },
    );
    alkali_engine::fx2::process(
        stem,
        SR,
        &alkali_engine::fx2::Fx2Params {
            chorus_mix: track.fx_chorus,
            flange_mix: track.fx_flange,
            drive: track.fx_drive,
            eq_low_db: track.eq_low,
            eq_mid_db: track.eq_mid,
            eq_high_db: track.eq_high,
        },
    );
    alkali_engine::fx3::process(
        stem,
        SR,
        &alkali_engine::fx3::Fx3Params {
            phaser_mix: track.fx_phaser,
            ring_mix: track.fx_ring,
            autopan_depth: track.fx_autopan,
            invert: track.invert,
            dc_remove: true,
        },
    );
    alkali_engine::conv::process(stem, SR, track.fx_conv, 1.2);
    if gui_ext::track_has_insert(track)
        && (!track.plugin_state_b64.is_empty() || track.plugin_id.is_empty())
    {
        // Stateful instance path: restores saved state/params, applies
        // parameter automation at block boundaries, latency-compensates.
        if let Ok(mut instance) = gui_ext::open_track_plugin(track, SR) {
            let fps = SR as f64 * 60.0 / bpm;
            let mut points: Vec<(usize, f64)> = track
                .auto_env
                .iter()
                .map(|p| ((p.0 as f64 * fps) as usize, p.1 as f64))
                .collect();
            points.sort_by_key(|p| p.0);
            let latency = instance.latency() as usize;
            let mut next = 0usize;
            let mut frame = 0usize;
            for chunk in stem.chunks_mut(1024) {
                while next < points.len() && points[next].0 < frame + chunk.len() / 2 {
                    let _ = instance.set_param(track.auto_param, points[next].1);
                    next += 1;
                }
                if instance.process_block(chunk, &[]).is_err() {
                    break;
                }
                frame += chunk.len() / 2;
            }
            if latency > 0 && latency * 2 < stem.len() {
                stem.copy_within(latency * 2.., 0);
                let tail = stem.len() - latency * 2;
                stem[tail..].fill(0.0);
            }
            return;
        }
    }
    if !track.plugin_id.is_empty() {
        let fps = SR as f64 * 60.0 / bpm;
        let points: Vec<(usize, f64)> = track
            .auto_env
            .iter()
            .map(|p| ((p.0 as f64 * fps) as usize, p.1 as f64))
            .collect();
        let automation = if points.is_empty() {
            None
        } else {
            Some((track.auto_param, points.as_slice()))
        };
        if let Ok(processed) = alkali_plugins::process_stereo_automated(
            &std::path::PathBuf::from(&track.plugin_path),
            &track.plugin_id,
            stem,
            SR,
            automation,
        ) {
            *stem = processed;
            let latency = alkali_plugins::plugin_latency(
                &std::path::PathBuf::from(&track.plugin_path),
                &track.plugin_id,
            ) as usize;
            if latency > 0 && latency * 2 < stem.len() {
                stem.copy_within(latency * 2.., 0);
                let tail = stem.len() - latency * 2;
                stem[tail..].fill(0.0);
            }
        }
    }
}

impl AlkaliApp {
    fn playhead_beat(&self) -> f32 {
        match &self.player {
            Some(p) => {
                // Streaming position counts device frames since start;
                // sources are at SR, so scale back to project time.
                let secs = beat_to_seconds(&self.play_markers, self.bpm, self.play_offset_beat)
                    + p.position_frames() as f64 / p.sample_rate.max(1) as f64;
                let beat = seconds_to_beat(&self.play_markers, self.bpm, secs);
                if self.loop_enabled && beat >= self.loop_region.1 {
                    let len = (self.loop_region.1 - self.loop_region.0).max(0.01);
                    self.loop_region.0 + (beat - self.loop_region.0).rem_euclid(len)
                } else {
                    beat
                }
            }
            None => self.cursor_beat,
        }
    }

    fn project_beats(&self) -> f32 {
        self.end_beat.max(1.0)
    }
    fn effective_key_shift(&self, track: &Track) -> f64 {
        let mut shift = self.key_shift;
        if let Some(root) = track.root_note {
            let diff = (self.key_root - root as i32).rem_euclid(12);
            let delta = if diff > 6 { diff - 12 } else { diff };
            shift += delta as f64;
        }
        shift + track.pitch_shift as f64
    }
    fn key_label(&self) -> String {
        const NAMES: [&str; 12] = [
            "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
        ];
        format!(
            "{} {}",
            NAMES[self.key_root.rem_euclid(12) as usize],
            if self.key_major { "major" } else { "minor" }
        )
    }
    fn mix_track_into(
        &self,
        track: &Track,
        stem: &[f32],
        mix: &mut [f32],
        reverb: &mut [f32],
        bus_inputs: &mut std::collections::HashMap<usize, Vec<f32>>,
    ) {
        let fps = SR as f64 * 60.0 / self.bpm;
        let bus_idx = if track.bus_target >= 0
            && (track.bus_target as usize) < self.tracks.len()
            && self.tracks[track.bus_target as usize].kind == "bus"
        {
            Some(track.bus_target as usize)
        } else {
            None
        };
        if let Some(bi) = bus_idx {
            bus_inputs
                .entry(bi)
                .or_insert_with(|| vec![0.0f32; mix.len()]);
        }
        for f in 0..mix.len() / 2 {
            let beat = (f as f64 / fps) as f32;
            let gain = track.volume
                * self.vca_gains[(track.vca_group as usize).min(3)]
                * env_at(&track.vol_env, beat, 1.0);
            let pan = env_at(&track.pan_env, beat, 0.0).clamp(-1.0, 1.0);
            let angle = (pan + 1.0) * std::f32::consts::FRAC_PI_4;
            let l = stem[f * 2] * gain * angle.cos() * std::f32::consts::SQRT_2;
            let r = stem[f * 2 + 1] * gain * angle.sin() * std::f32::consts::SQRT_2;
            mix[f * 2] += l;
            mix[f * 2 + 1] += r;
            if let Some(bi) = bus_idx {
                if let Some(target) = bus_inputs.get_mut(&bi) {
                    target[f * 2] += l * track.bus_send;
                    target[f * 2 + 1] += r * track.bus_send;
                }
            } else {
                reverb[f * 2] += l * track.bus_send;
                reverb[f * 2 + 1] += r * track.bus_send;
            }
        }
    }

    /// Float64-accumulation twin of `mix_track_into` (Preferences >
    /// General > render large files in 64-bit): track summing, bus
    /// sends and the reverb feed accumulate in f64 and are only
    /// narrowed to f32 for the master processes.
    #[allow(clippy::too_many_arguments)]
    fn mix_track_into64(
        &self,
        track: &Track,
        stem: &[f32],
        mix: &mut [f64],
        reverb: &mut [f64],
        bus_inputs: &mut std::collections::HashMap<usize, Vec<f64>>,
    ) {
        let fps = SR as f64 * 60.0 / self.bpm;
        let bus_idx = if track.bus_target >= 0
            && (track.bus_target as usize) < self.tracks.len()
            && self.tracks[track.bus_target as usize].kind == "bus"
        {
            Some(track.bus_target as usize)
        } else {
            None
        };
        if let Some(bi) = bus_idx {
            bus_inputs
                .entry(bi)
                .or_insert_with(|| vec![0.0f64; mix.len()]);
        }
        for f in 0..mix.len() / 2 {
            let beat = (f as f64 / fps) as f32;
            let gain = track.volume as f64
                * self.vca_gains[(track.vca_group as usize).min(3)] as f64
                * env_at(&track.vol_env, beat, 1.0) as f64;
            let pan = env_at(&track.pan_env, beat, 0.0).clamp(-1.0, 1.0) as f64;
            let angle = (pan + 1.0) * std::f64::consts::FRAC_PI_4;
            let l = stem[f * 2] as f64 * gain * angle.cos() * std::f64::consts::SQRT_2;
            let r = stem[f * 2 + 1] as f64 * gain * angle.sin() * std::f64::consts::SQRT_2;
            mix[f * 2] += l;
            mix[f * 2 + 1] += r;
            if let Some(bi) = bus_idx {
                if let Some(target) = bus_inputs.get_mut(&bi) {
                    target[f * 2] += l * track.bus_send as f64;
                    target[f * 2 + 1] += r * track.bus_send as f64;
                }
            } else {
                reverb[f * 2] += l * track.bus_send as f64;
                reverb[f * 2 + 1] += r * track.bus_send as f64;
            }
        }
    }

    fn missing_media(&self) -> Vec<String> {
        self.tracks
            .iter()
            .filter(|t| {
                !t.muted
                    && t.kind != "bus"
                    && t.kind != "video"
                    && !t.events.is_empty()
                    && !t.source.is_empty()
                    && !["chords", "drums", "bass"].contains(&t.source.as_str())
                    && load_source(&t.source).is_none()
                    && !(t.kind == "midi"
                        && std::fs::read(&t.source)
                            .ok()
                            .and_then(|b| alkali_midi::parse_smf(&b))
                            .is_some())
            })
            .map(|t| format!("{} ({})", t.name, t.source))
            .collect()
    }
    fn warn_missing_media(&mut self, context: &str) {
        let missing = self.missing_media();
        if !missing.is_empty() {
            self.status = format!(
                "{context}: {} track(s) silent, media not found: {}",
                missing.len(),
                missing.join(", ")
            );
        }
    }
    fn render_mix(&self) -> Vec<f32> {
        self.render_mix_stems().0
    }

    /// Mix plus per-track stereo contributions with surround position,
    /// for the 5.1 render.
    fn render_mix_stems(&self) -> (Vec<f32>, Vec<Stem>) {
        self.render_mix_stems_fx(true).0
    }

    /// With `apply_fx` false, stems are dry (gain/pan envelopes baked) so
    /// streaming playback can run each track's FX statefully in real time;
    /// also returns the track index for each stem. The mix still includes
    /// master processes (bus return, sidechain, warps, metronome, tanh).
    fn render_mix_stems_fx(&self, apply_fx: bool) -> ((Vec<f32>, Vec<Stem>), Vec<usize>) {
        let total_beats = self.project_beats() as f64;
        let frames = (total_beats * 60.0 / self.bpm * SR as f64) as usize;
        let mut mix = vec![0.0f32; frames * 2];
        // One solo rule for render and live: a soloed track keeps its
        // bus returns; a soloed bus solos its senders.
        let any_solo = self.tracks.iter().any(|t| t.solo && t.kind != "video");
        let solo_audible = |idx: usize, track: &Track| -> bool {
            if !any_solo || track.solo {
                return true;
            }
            if track.kind == "bus" {
                // Bus return audible if any sender is soloed.
                return self
                    .tracks
                    .iter()
                    .any(|t| t.solo && t.bus_target == idx as i32 && t.bus_send > 0.0);
            }
            // Sender audible if its bus is soloed.
            track.bus_target >= 0
                && self
                    .tracks
                    .get(track.bus_target as usize)
                    .is_some_and(|b| b.kind == "bus" && b.solo)
        };
        let mut bus = vec![0.0f32; mix.len()];
        let mut bus_inputs: std::collections::HashMap<usize, Vec<f32>> =
            std::collections::HashMap::new();
        // Large-render 64-bit: parallel f64 accumulators for track
        // summing (the f32 mix is still kept for stem extraction).
        type Accum64 = (
            Vec<f64>,
            Vec<f64>,
            std::collections::HashMap<usize, Vec<f64>>,
        );
        let mut accum64: Option<Accum64> = self.dialog_state.prefs.large_render_64bit.then(|| {
            (
                vec![0.0f64; mix.len()],
                vec![0.0f64; mix.len()],
                std::collections::HashMap::new(),
            )
        });
        let mut stems: Vec<Stem> = Vec::new();
        let mut stem_tracks: Vec<usize> = Vec::new();
        for (track_idx, track) in self.tracks.iter().enumerate() {
            let before = mix.clone();
            if track.muted
                || !solo_audible(track_idx, track)
                || track.kind == "bus"
                || track.kind == "video"
            {
                continue;
            }
            if track.kind == "midi" {
                let mut all_notes: Vec<alkali_midi::Note> = track
                    .step_notes
                    .iter()
                    .map(|n| alkali_midi::Note {
                        start_beat: n.beat as f64,
                        length_beats: n.length as f64,
                        pitch: n.pitch,
                        velocity: n.velocity,
                        channel: n.channel.min(15),
                        off_velocity: n.off_velocity.min(127),
                    })
                    .collect();
                if let Some(midi) = std::fs::read(&track.source)
                    .ok()
                    .and_then(|b| alkali_midi::parse_smf(&b))
                {
                    for ev in &track.events {
                        let start = ev.start as f64;
                        let source_start = ev.source_start as f64;
                        let source_end = source_start + ev.length as f64;
                        all_notes.extend(
                            midi.notes
                                .iter()
                                .filter(|n| {
                                    n.start_beat >= source_start && n.start_beat < source_end
                                })
                                .map(|n| alkali_midi::Note {
                                    start_beat: n.start_beat - source_start + start,
                                    ..*n
                                }),
                        );
                    }
                }
                let mut stem = vec![0.0f32; mix.len()];
                if !all_notes.is_empty() {
                    // VST3 instrument assigned to this MIDI track wins over
                    // soundfont/built-in synth; fall through on any error.
                    let vst_audio = if track.plugin_path.to_lowercase().ends_with(".vst3")
                        && alkali_plugins::is_vst3_instrument(std::path::Path::new(
                            &track.plugin_path,
                        )) {
                        let notes: Vec<(f64, f64, u8, u8, u8, u8)> = all_notes
                            .iter()
                            .map(|n| {
                                (
                                    n.start_beat,
                                    n.length_beats,
                                    n.pitch,
                                    n.velocity,
                                    n.channel,
                                    n.off_velocity,
                                )
                            })
                            .collect();
                        alkali_plugins::render_vst3_instrument_channel(
                            std::path::Path::new(&track.plugin_path),
                            &notes,
                            self.bpm,
                            SR,
                            self.project_beats() as f64,
                        )
                        .ok()
                    } else {
                        None
                    };
                    let audio = if let Some(audio) = vst_audio {
                        audio
                    } else if !track.soundfont.is_empty() {
                        std::fs::read(&track.soundfont)
                            .ok()
                            .and_then(|font| {
                                alkali_midi::render_soundfont(
                                    &all_notes,
                                    &font,
                                    self.bpm,
                                    SR,
                                    self.project_beats() as f64,
                                )
                            })
                            .unwrap_or_else(|| {
                                alkali_midi::render(
                                    &all_notes,
                                    self.bpm,
                                    SR,
                                    self.project_beats() as f64,
                                )
                            })
                    } else {
                        alkali_midi::render(&all_notes, self.bpm, SR, self.project_beats() as f64)
                    };
                    for (s, a) in stem.iter_mut().zip(audio.iter()) {
                        *s += a;
                    }
                }
                if apply_fx {
                    apply_fx_chain(track, &mut stem, self.bpm);
                }
                self.mix_track_into(track, &stem, &mut mix, &mut bus, &mut bus_inputs);
                if let Some((mix64, bus64, inputs64)) = &mut accum64 {
                    self.mix_track_into64(track, &stem, mix64, bus64, inputs64);
                }
                stems.push((
                    track.surround_x,
                    track.surround_y,
                    mix.iter().zip(before.iter()).map(|(a, b)| a - b).collect(),
                    track.surround_env.clone(),
                    track.surround_y_env.clone(),
                    track.lfe_env.clone(),
                    track.lfe_gain,
                    track.surround_center,
                    track.surround_smoothness,
                ));
                stem_tracks.push(track_idx);
                continue;
            }
            let Some(mut wav) = load_source(&track.source) else {
                continue;
            };
            if wav.loop_meta.is_none() {
                if let Some(bpm) = track.detected_bpm {
                    wav.loop_meta = Some(alkali_audiofile::LoopChunk::new(alkali_core::LoopMeta {
                        track_type: alkali_core::TrackType::BeatMapped,
                        root_note: None,
                        beats: (wav.duration_seconds() * bpm / 60.0),
                        meter_num: 4,
                        meter_den: 4,
                        tempo: bpm,
                    }));
                }
            }
            if let Some(chunk) = &mut wav.loop_meta {
                chunk.meta.track_type = match track.kind.as_str() {
                    "oneshot" => alkali_core::TrackType::OneShot,
                    "beatmapped" => alkali_core::TrackType::BeatMapped,
                    _ => alkali_core::TrackType::Loop,
                };
                if track.root_note.is_some() {
                    chunk.meta.root_note = track.root_note;
                }
            } else if track.kind == "oneshot" {
                wav.loop_meta = Some(alkali_audiofile::LoopChunk::new(alkali_core::LoopMeta {
                    track_type: alkali_core::TrackType::OneShot,
                    root_note: None,
                    beats: 0.0,
                    meter_num: 4,
                    meter_den: 4,
                    tempo: self.bpm,
                }));
            }
            let shifted = self.effective_key_shift(track);
            let mut conformed = conform(&wav, self.bpm, shifted);
            if track.reversed {
                let frames = conformed.samples.len() / 2;
                for f in 0..frames / 2 {
                    let a = f * 2;
                    let b = (frames - 1 - f) * 2;
                    conformed.samples.swap(a, b);
                    conformed.samples.swap(a + 1, b + 1);
                }
            }
            let mut stem = vec![0.0f32; mix.len()];
            let quick_fade = self.quick_fade_frames(track);
            for ev in &track.events {
                let start = ev.start as f64;
                paint_event_into_qf(
                    &mut stem,
                    &conformed,
                    start,
                    start + ev.length as f64,
                    ev.source_start as f64,
                    ev.fade_in as f64,
                    ev.fade_out as f64,
                    &ev.fade_curve,
                    0.9 * track.clip_gain,
                    self.bpm,
                    quick_fade,
                );
            }
            if apply_fx {
                apply_fx_chain(track, &mut stem, self.bpm);
            }
            self.mix_track_into(track, &stem, &mut mix, &mut bus, &mut bus_inputs);
            if let Some((mix64, bus64, inputs64)) = &mut accum64 {
                self.mix_track_into64(track, &stem, mix64, bus64, inputs64);
            }
            stems.push((
                track.surround_x,
                track.surround_y,
                mix.iter().zip(before.iter()).map(|(a, b)| a - b).collect(),
                track.surround_env.clone(),
                track.surround_y_env.clone(),
                track.lfe_env.clone(),
                track.lfe_gain,
                track.surround_center,
                track.surround_smoothness,
            ));
            stem_tracks.push(track_idx);
        }
        if let Some((mix64, bus64, inputs64)) = accum64.take() {
            mix = mix64.iter().map(|s| *s as f32).collect();
            bus = bus64.iter().map(|s| *s as f32).collect();
            bus_inputs = inputs64
                .into_iter()
                .map(|(k, v)| (k, v.iter().map(|s| *s as f32).collect()))
                .collect();
        }
        // Bus tracks: receive post-fader sends, run their FX chain.
        for (i, track) in self.tracks.iter().enumerate() {
            if track.kind != "bus" || track.muted || !solo_audible(i, track) {
                continue;
            }
            let Some(mut bus_stem) = bus_inputs.remove(&i) else {
                continue;
            };
            let before = mix.clone();
            if apply_fx {
                apply_fx_chain(track, &mut bus_stem, self.bpm);
            }
            let vca = self.vca_gains[(track.vca_group as usize).min(3)];
            for (m, s) in mix.iter_mut().zip(bus_stem.iter()) {
                *m += *s * track.volume * vca;
            }
            stems.push((
                track.surround_x,
                track.surround_y,
                mix.iter().zip(before.iter()).map(|(a, b)| a - b).collect(),
                track.surround_env.clone(),
                track.surround_y_env.clone(),
                track.lfe_env.clone(),
                track.lfe_gain,
                track.surround_center,
                track.surround_smoothness,
            ));
            stem_tracks.push(i);
        }
        // Sidechain ducking: attenuate a track by another track's envelope.
        for (i, track) in self.tracks.iter().enumerate() {
            if track.sidechain_from >= 0
                && (track.sidechain_from as usize) < stems.len()
                && i < stems.len()
            {
                let src = stems[track.sidechain_from as usize].2.clone();
                let mut env = 0.0f32;
                for f in 0..mix.len() / 2 {
                    let level = src[f * 2].abs().max(src[f * 2 + 1].abs());
                    env += if level > env { 0.01 } else { 0.0005 } * (level - env);
                    let duck = (1.0 - env * 2.0).clamp(0.1, 1.0);
                    let stem_l = stems[i].2[f * 2];
                    let stem_r = stems[i].2[f * 2 + 1];
                    mix[f * 2] -= stem_l * (1.0 - duck);
                    mix[f * 2 + 1] -= stem_r * (1.0 - duck);
                }
            }
        }
        // Shared reverb bus return.
        alkali_engine::fx::process(
            &mut bus,
            SR,
            &alkali_engine::fx::FxParams {
                cutoff_hz: 12_000.0,
                delay_seconds: 0.0,
                delay_mix: 0.0,
                delay_feedback: 0.0,
                reverb_mix: 1.0,
            },
        );
        for (m, b) in mix.iter_mut().zip(bus.iter()) {
            *m += b * 0.8;
        }
        if self.tempo_env.len() >= 2 {
            // Time-warp: output frame f maps to source frame via the
            // integral of the tempo multiplier curve (linear interp).
            let frames = mix.len() / 2;
            let frames_per_beat = SR as f64 * 60.0 / self.bpm;
            let mut warped = vec![0.0f32; mix.len()];
            let mut src = 0.0f64;
            for f in 0..frames {
                let beat = (f as f64 / frames_per_beat) as f32;
                let mult = env_at(&self.tempo_env, beat, 1.0).clamp(0.25, 4.0) as f64;
                let si = src as usize;
                if si + 1 < frames {
                    let frac = (src - si as f64) as f32;
                    for ch in 0..2 {
                        warped[f * 2 + ch] =
                            mix[si * 2 + ch] * (1.0 - frac) + mix[(si + 1) * 2 + ch] * frac;
                    }
                }
                src += mult;
            }
            mix = warped;
        }
        if self.key_env.len() >= 2 {
            // Segment-wise pitch shift following the key envelope.
            let frames_per_beat = SR as f64 * 60.0 / self.bpm;
            let mut out = mix.clone();
            for w in self.key_env.windows(2) {
                let start = (w[0].0 as f64 * frames_per_beat) as usize;
                let end = ((w[1].0 as f64 * frames_per_beat) as usize).min(mix.len() / 2);
                if end > start && w[0].1.abs() > 0.01 {
                    let seg =
                        alkali_stretch::pitch_shift(&mix[start * 2..end * 2], 2, w[0].1 as f64);
                    let n = seg.len().min((end - start) * 2);
                    out[start * 2..start * 2 + n].copy_from_slice(&seg[..n]);
                }
            }
            mix = out;
        }
        if self.punch_enabled {
            {
                let (ls, le) = self.loop_region;
                let frames_per_beat = SR as f64 * 60.0 / self.bpm;
                let start = (ls as f64 * frames_per_beat) as usize;
                let end = (le as f64 * frames_per_beat) as usize;
                for f in 0..mix.len() / 2 {
                    if f < start || f >= end {
                        mix[f * 2] = 0.0;
                        mix[f * 2 + 1] = 0.0;
                    }
                }
            }
        }
        if self.metronome {
            let frames_per_beat = SR as f64 * 60.0 / self.bpm;
            for beat in 0..self.project_beats() as usize {
                let start = (beat as f64 * frames_per_beat) as usize;
                let bar = ((self.time_sig_num * 4) / self.time_sig_den.max(1)).max(1) as usize;
                let freq = if beat % bar == 0 { 2000.0 } else { 1000.0 };
                for i in 0..(SR as usize / 50) {
                    let f = start + i;
                    if f * 2 + 1 < mix.len() {
                        let v = (2.0 * std::f32::consts::PI * freq * i as f32 / SR as f32).sin()
                            * 0.3
                            * (1.0 - i as f32 / (SR as f32 / 50.0));
                        mix[f * 2] += v;
                        mix[f * 2 + 1] += v;
                    }
                }
            }
        }
        // Real tempo markers drive final timing (stems stay at project BPM).
        if !self.tempo_markers.is_empty() {
            mix = warp_tempo_markers(&mix, &self.tempo_markers, self.bpm, self.project_beats());
        }
        for s in &mut mix {
            *s = s.tanh() * 0.95;
        }
        if apply_fx {
            let (_, master_gain) = strip_gains(
                self.preview_volume,
                self.preview_muted,
                self.preview_solo,
                self.master_volume,
                self.master_muted,
                self.master_solo,
            );
            for s in &mut mix {
                *s *= master_gain;
            }
        }
        ((mix, stems), stem_tracks)
    }

    /// Effective tempo markers: tempo-env multiplier points become
    /// BPM markers; explicit markers appended after so they win ties.
    fn effective_markers(&self) -> Vec<(f32, f64)> {
        let mut markers: Vec<(f32, f64)> = Vec::new();
        if self.tempo_env.len() >= 2 {
            for point in &self.tempo_env {
                markers.push((point.0, self.bpm * point.1.clamp(0.25, 4.0) as f64));
            }
        }
        markers.extend(self.tempo_markers.iter().copied());
        markers
    }

    /// Build a streaming graph snapshot at `device_rate`: per-track
    /// dry stems -> BlockMixer with stateful FX, convolution, plug-in
    /// inserts (latency-compensated), sidechain, named buses + shared
    /// reverb, metronome, punch, tempo markers and key envelope.
    /// Returns the mixer plus a note if a plug-in failed to open
    /// (that track plays dry). Used for initial playback and for
    /// live-edit snapshot swaps.
    fn build_play_mixer(
        &mut self,
        device_rate: u32,
    ) -> (alkali_engine::BlockMixer, Option<String>) {
        struct PlayTrack {
            orig: usize,
            samples: Vec<f32>,
            params: alkali_engine::ChainParams,
            bus_send: f32,
            bus_target: Option<usize>,
            sidechain_from: Option<usize>,
            conv_mix: f32,
            plugin: Option<Track>,
        }
        let markers = self.effective_markers();
        self.play_markers = markers.clone();
        let frames_at = |beat: f32| -> usize {
            (beat_to_seconds(&markers, self.bpm, beat) * device_rate as f64).max(0.0) as usize
        };
        let region = self
            .loop_enabled
            .then(|| (frames_at(self.loop_region.0), frames_at(self.loop_region.1)));
        let punch = self
            .punch_enabled
            .then(|| (frames_at(self.loop_region.0), frames_at(self.loop_region.1)));
        let ((_mix, stems), stem_tracks) = self.render_mix_stems_fx(false);
        let mut play_tracks: Vec<PlayTrack> = Vec::new();
        for ((_, _, stem, _, _, _, _, _, _), &ti) in stems.iter().zip(stem_tracks.iter()) {
            let Some(track) = self.tracks.get(ti) else {
                continue;
            };
            if track.kind == "bus" || track.kind == "video" {
                continue;
            }
            let bus_target = (track.bus_target >= 0
                && self
                    .tracks
                    .get(track.bus_target as usize)
                    .is_some_and(|t| t.kind == "bus"))
            .then_some(track.bus_target as usize);
            play_tracks.push(PlayTrack {
                orig: ti,
                samples: stem.clone(),
                params: chain_params(track, self.bpm),
                bus_send: track.bus_send,
                bus_target,
                sidechain_from: (track.sidechain_from >= 0)
                    .then_some(track.sidechain_from as usize),
                conv_mix: track.fx_conv,
                plugin: gui_ext::track_has_insert(track).then(|| track.clone()),
            });
        }
        let buses: Vec<(usize, String, alkali_engine::ChainParams, f32, bool)> = self
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| t.kind == "bus")
            .map(|(i, t)| {
                (
                    i,
                    t.name.clone(),
                    chain_params(t, self.bpm),
                    t.volume * self.vca_gains[(t.vca_group as usize).min(3)],
                    t.muted,
                )
            })
            .collect();
        let bpm = self.bpm;
        let ratio = device_rate as f64 / SR as f64;
        let mut mixer = alkali_engine::BlockMixer::new(device_rate);
        mixer.loop_region = region;
        mixer.punch_region = punch;
        mixer.bpm = bpm;
        mixer.project_bpm = bpm;
        mixer.tempo_markers = markers.iter().map(|&(b, m)| (b as f64, m)).collect();
        mixer.key_env = if self.key_env.len() >= 2 {
            self.key_env.iter().map(|p| (p.0, p.1)).collect()
        } else {
            Vec::new()
        };
        mixer.metronome = self.metronome;
        mixer.beats_per_bar = ((self.time_sig_num * 4) / self.time_sig_den.max(1)).max(1);
        mixer.bus_return = 0.8;
        mixer.master_gain = 0.95;
        let mut bus_index: std::collections::HashMap<usize, usize> =
            std::collections::HashMap::new();
        for (orig, name, params, gain, muted) in buses {
            let idx = mixer.add_bus(name, params, gain);
            mixer.buses[idx].mute = muted;
            bus_index.insert(orig, idx);
        }
        let mut track_index: std::collections::HashMap<usize, usize> =
            std::collections::HashMap::new();
        for (i, pt) in play_tracks.iter().enumerate() {
            track_index.insert(pt.orig, i);
        }
        let mut plugin_note: Option<String> = None;
        for pt in play_tracks {
            let samples = if (ratio - 1.0).abs() > 0.001 {
                alkali_stretch::resample(&pt.samples, 2, ratio)
            } else {
                pt.samples
            };
            let mut mt =
                alkali_engine::MixTrack::new(std::sync::Arc::from(samples.into_boxed_slice()));
            mt.id = pt.orig;
            mt.gain = 1.0;
            mt.pan = 0.0;
            mt.fx = pt.params;
            mt.conv_mix = pt.conv_mix;
            mt.conv_decay_seconds = 1.2;
            match pt.bus_target.and_then(|b| bus_index.get(&b).copied()) {
                Some(bi) => mt.bus_sends = vec![(bi, pt.bus_send)],
                None => mt.bus_send = pt.bus_send,
            }
            if let Some(src) = pt.sidechain_from.and_then(|s| track_index.get(&s).copied()) {
                mt.sidechain_from = Some(src);
                mt.sidechain_amount = 0.9;
            }
            if let Some(track) = pt.plugin {
                match gui_ext::open_track_plugin(&track, device_rate) {
                    Ok(mut instance) => {
                        mt.insert_latency_frames = instance.latency() as usize;
                        let fps = device_rate as f64 * 60.0 / bpm;
                        let mut points: Vec<(usize, f64)> = track
                            .auto_env
                            .iter()
                            .map(|p| ((p.0 as f64 * fps) as usize, p.1 as f64))
                            .collect();
                        points.sort_by_key(|p| p.0);
                        let auto_param = track.auto_param;
                        // Automation counter is timeline-frame based;
                        // snapshot swaps carry the insert (and counter)
                        // over, so points don't retrigger on edit.
                        let mut frame = 0usize;
                        let mut next = 0usize;
                        mt.insert = Some(Box::new(move |buf: &mut [f32]| {
                            let frames = buf.len() / 2;
                            while next < points.len() && points[next].0 < frame + frames {
                                let _ = instance.set_param(auto_param, points[next].1);
                                next += 1;
                            }
                            let _ = instance.process_block(buf, &[]);
                            frame += frames;
                        }));
                    }
                    Err(e) => {
                        plugin_note.get_or_insert(format!(
                            "plug-in {} failed ({e}), track dry",
                            track.plugin_path
                        ));
                    }
                }
            }
            mixer.add_track(mt);
        }
        let latency = mixer.apply_latency_compensation();
        if latency > 0 {
            let note = format!("latency comp {latency} frames");
            plugin_note = Some(match plugin_note {
                Some(n) => format!("{n}; {note}"),
                None => note,
            });
        }
        (mixer, plugin_note)
    }

    fn play_from_beat(&mut self, start_beat: f32) {
        // Streaming playback via SnapshotMixer: edits while playing
        // rebuild a graph snapshot (debounced, see
        // poll_live_snapshot) and swap it in at a block boundary
        // with a short crossfade — no restart.
        let settings = self.ext.device.to_engine();
        let device_rate = alkali_engine::output_sample_rate(&settings).unwrap_or(SR);
        let meter_sink: alkali_engine::MeterSink =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let (mut mixer, plugin_note) = self.build_play_mixer(device_rate);
        mixer.meter_sink = Some(meter_sink.clone());
        self.play_meter_sink = Some(meter_sink);
        let markers = self.play_markers.clone();
        let start_frame = (beat_to_seconds(&markers, self.bpm, start_beat) * device_rate as f64)
            .max(0.0) as usize;
        let slot = alkali_engine::snapshot_slot();
        self.snapshot_slot = Some(slot.clone());
        self.play_device_rate = device_rate;
        self.play_snapshot_hash = self.snapshot();
        self.snapshot_dirty_since = None;
        self.play_offset_beat = start_beat;
        let ring = self.ring_frames();
        let start = alkali_engine::StreamingPlayer::start_with_settings(
            &settings,
            ring,
            move |actual_rate| {
                let mut mixer = mixer;
                if actual_rate != device_rate {
                    mixer.set_sample_rate(actual_rate);
                }
                let mut snap = alkali_engine::SnapshotMixer::new(mixer, slot, start_frame);
                move |out: &mut [f32]| snap.process_block(out)
            },
        );
        match start {
            Ok(p) => {
                self.player = Some(p);
                let surround_note = self.start_surround_players(start_beat);
                let note = plugin_note.map(|e| format!("; {e}")).unwrap_or_default();
                let surround = surround_note.map(|n| format!("; {n}")).unwrap_or_default();
                self.status = format!(
                    "Playing, streaming (live edits swap in{note}{surround}; Space/Esc stops, Q toggles loop)"
                );
            }
            Err(e) => {
                self.snapshot_slot = None;
                self.play_meter_sink = None;
                self.status = format!("Playback unavailable: {e}");
            }
        }
    }

    /// Live edits during playback: hash the project each frame; on
    /// change, debounce 150 ms, rebuild the graph snapshot and post
    /// it to the producer (crossfade swap, position preserved).
    fn poll_live_snapshot(&mut self) {
        if self.player.is_none() {
            self.snapshot_dirty_since = None;
            return;
        }
        let hash = self.snapshot();
        if hash != self.play_snapshot_hash {
            self.play_snapshot_hash = hash;
            self.snapshot_dirty_since = Some(std::time::Instant::now());
            self.last_bpm = self.bpm;
            self.last_key = self.key_shift;
            return;
        }
        let Some(since) = self.snapshot_dirty_since else {
            return;
        };
        if since.elapsed() < std::time::Duration::from_millis(150) {
            return;
        }
        self.snapshot_dirty_since = None;
        let Some(slot) = self.snapshot_slot.clone() else {
            return;
        };
        let rate = self.play_device_rate;
        let (mut mixer, note) = self.build_play_mixer(rate);
        mixer.meter_sink = self.play_meter_sink.clone();
        if let Ok(mut s) = slot.lock() {
            *s = Some(mixer);
        }
        self.status = format!(
            "Live edit applied{}",
            note.map(|n| format!(" ({n})")).unwrap_or_default()
        );
    }

    /// Drain live MIDI input, route by per-track channel (armed track is
    /// the omni fallback), record notes into MIDI tracks while playing,
    /// audition through the track instrument/synth when stopped, and
    /// chase external clock/MTC when sync chase is enabled.
    fn poll_midi_input(&mut self) {
        let (system, events) = match &self.midi_listener {
            Some(listener) => (listener.poll_system_bytes(), listener.poll_events()),
            None => return,
        };
        // Raw system bytes (clock/MTC) for sync chase.
        if !system.is_empty() && self.ext.sync_chase {
            self.chase_sync_bytes(&system);
        }
        if events.is_empty() {
            return;
        }
        // MIDI thru routes the raw input to the selected output,
        // independent of the input-channel filter below.
        self.midi_thru(&events);
        // Preferences MIDI input channel filter (None = omni).
        let events: Vec<_> = match self.midi_input_channel {
            Some(channel) => events
                .into_iter()
                .filter(|e| e.channel() == channel)
                .collect(),
            None => events,
        };
        if events.is_empty() {
            return;
        }
        // Step recording captures notes into the step entries.
        if self.show_step_record {
            use alkali_midi::MidiInputEvent as E;
            for event in &events {
                match *event {
                    E::NoteOn {
                        channel,
                        pitch,
                        velocity,
                    } if velocity > 0 => {
                        if let Some(note) = self
                            .step_record
                            .midi_note_input_channel(pitch, velocity, channel)
                        {
                            self.audition_pitch(note.pitch, note.velocity);
                            self.status = format!(
                                "Step note {} at beat {:.2}",
                                gui_piano_step::note_name(note.pitch),
                                note.beat
                            );
                        }
                    }
                    E::NoteOff { pitch, .. } => self.audition_note_off(pitch),
                    _ => {}
                }
            }
            return;
        }
        // MIDI record session captures notes against the take clock.
        if self.record_session.as_ref().is_some_and(|s| s.plan.midi) {
            use alkali_midi::MidiInputEvent as E;
            let bpm = self.bpm;
            for event in &events {
                match *event {
                    E::NoteOn {
                        channel,
                        pitch,
                        velocity,
                    } if velocity > 0 => {
                        self.audition_note(self.current_track, pitch, velocity);
                        if let Some(session) = &mut self.record_session {
                            let now = std::time::Instant::now();
                            if now >= session.record_after {
                                let offset =
                                    (now - session.record_after).as_secs_f64() * bpm / 60.0;
                                session.midi_open.push((pitch, velocity, offset, channel));
                            }
                        }
                    }
                    E::NoteOff {
                        channel,
                        pitch,
                        velocity: off_velocity,
                    } => {
                        self.audition_note_off(pitch);
                        if let Some(session) = &mut self.record_session {
                            let now = std::time::Instant::now();
                            let end = if now >= session.record_after {
                                (now - session.record_after).as_secs_f64() * bpm / 60.0
                            } else {
                                0.0
                            };
                            if let Some(pos) = session
                                .midi_open
                                .iter()
                                .position(|&(p, _, _, c)| p == pitch && c == channel)
                            {
                                let (p, v, start, c) = session.midi_open.remove(pos);
                                session.midi_notes.push((
                                    p,
                                    v,
                                    start,
                                    (end - start).max(0.05),
                                    c,
                                    off_velocity,
                                ));
                            }
                        }
                    }
                    _ => {}
                }
            }
            return;
        }
        let channels: Vec<Option<u8>> = self
            .tracks
            .iter()
            .map(|t| {
                if t.armed && t.kind == "midi" {
                    None
                } else if (0..=15).contains(&t.midi_channel) {
                    Some(t.midi_channel as u8)
                } else {
                    Some(255) // never matches; not the omni fallback
                }
            })
            .collect();
        let routed = alkali_midi::route_events(&events, &channels);
        let playing = self.player.is_some();
        let beat = self.playhead_beat();
        for (ti, event) in routed {
            use alkali_midi::MidiInputEvent as E;
            match event {
                E::NoteOn {
                    channel,
                    pitch,
                    velocity,
                } => {
                    self.status =
                        format!("MIDI in: note {pitch} vel {velocity} -> track {}", ti + 1);
                    if playing && self.tracks.get(ti).is_some_and(|t| t.kind == "midi") {
                        self.live_notes.push((ti, pitch, beat, velocity, channel));
                    } else if !playing {
                        self.audition_note(ti, pitch, velocity);
                    }
                }
                E::NoteOff {
                    channel,
                    pitch,
                    velocity: off_velocity,
                } => {
                    if !playing {
                        self.audition_note_off(pitch);
                    }
                    if let Some(pos) = self
                        .live_notes
                        .iter()
                        .position(|&(t, p, _, _, c)| t == ti && p == pitch && c == channel)
                    {
                        let (_, _, start, velocity, channel) = self.live_notes.remove(pos);
                        if let Some(track) = self.tracks.get_mut(ti) {
                            track.step_notes.push(StepNote {
                                beat: start,
                                pitch,
                                velocity,
                                length: (beat - start).max(0.25),
                                channel: channel.min(15),
                                off_velocity: off_velocity.min(127),
                            });
                            self.status = format!(
                                "Recorded note {pitch} at beat {start:.2} on track {}",
                                ti + 1
                            );
                        }
                    }
                }
                E::ControlChange {
                    channel,
                    controller,
                    value,
                } => {
                    self.status = format!("MIDI in: CC{controller} = {value}");
                    self.audition_cc(controller, value);
                    if playing {
                        if let Some(track) = self.tracks.get_mut(ti) {
                            track.cc_events.push((beat, controller, value, channel));
                        }
                    }
                }
                E::PitchBend { channel, value } => {
                    self.status = format!("MIDI in: pitch bend {value}");
                    self.audition_bend(value);
                    if playing {
                        if let Some(track) = self.tracks.get_mut(ti) {
                            track.bend_events.push((beat, value, channel));
                        }
                    }
                }
                other => {
                    self.status = format!("MIDI in: {other:?}");
                }
            }
        }
    }

    /// Selected track's source audio, if it is a loadable WAV/loop.
    fn selected_source_wav(&self) -> Option<Wav> {
        let track = self.tracks.get(self.current_track)?;
        load_source(&track.source)
    }

    /// Write derived audio to a new file and add it as a track (never
    /// overwrites the source).
    fn add_derived_track(&mut self, label: &str, samples: Vec<f32>, channels: u16) {
        let safe: String = label
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { '-' })
            .collect();
        let path = format!("alkali-{safe}.wav");
        let wav = Wav {
            sample_rate: SR,
            channels,
            samples,
            loop_meta: None,
        };
        match std::fs::write(&path, write_wav(&wav)) {
            Ok(()) => {
                self.push_undo();
                let mut track = blank_track(label, "oneshot", [150, 200, 170]);
                track.source = path.clone();
                track.events = vec![Event::new(0.0, self.project_beats())];
                self.tracks.push(track);
                self.current_track = self.tracks.len() - 1;
                self.status = format!("Added {path} as a new track");
            }
            Err(e) => self.status = format!("Could not write {path}: {e}"),
        }
    }

    fn toggle_play(&mut self) {
        if self.player.is_some() {
            self.cursor_beat = self.play_offset_beat.max(0.0);
            self.player = None;
            self.paused_beat = None;
            self.status = "Stopped".into();
            return;
        }
        let start = self.paused_beat.take().unwrap_or(self.cursor_beat);
        self.play_from_beat(start);
    }

    /// 5.1 render: each track placed by its surround X/Y with
    /// constant-power gains to L/R/Ls/Rs, centre from front-centre
    /// proximity, LFE fed a lowpassed sum.
    fn render_surround(&self) -> Vec<f32> {
        let (mix, stems) = self.render_mix_stems();
        let frames = mix.len() / 2;
        let mut out = vec![0.0f32; frames * 6];
        let fps = SR as f64 * 60.0 / self.bpm;
        for (x, y, stem, env, y_env, lfe_env, lfe_gain, center, smoothness) in &stems {
            let mut lp = 0.0f32;
            for f in 0..frames {
                let beat = (f as f64 / fps) as f32;
                let smooth = smoothness.clamp(0.0, 1.0);
                let blend = |points: &[EnvPoint], default: f32| {
                    let linear = env_at(points, beat, default);
                    linear + (env_at_smooth(points, beat, default) - linear) * smooth
                };
                let py = blend(y_env, *y).clamp(-1.0, 1.0);
                // Constant-power gains: front/rear from Y, left/right from X.
                let front = ((1.0 - py) / 2.0).sqrt();
                let rear = ((1.0 + py) / 2.0).sqrt();
                let px = blend(env, *x).clamp(-1.0, 1.0);
                let left = ((1.0 - px) / 2.0).sqrt();
                let right = ((1.0 + px) / 2.0).sqrt();
                let centre = front * (1.0 - px.abs()) * center.clamp(0.0, 1.0);
                let l = stem[f * 2];
                let r = stem[f * 2 + 1];
                let mono = (l + r) * 0.5;
                lp += 0.02 * (mono - lp);
                out[f * 6] += l * front * left * std::f32::consts::SQRT_2;
                out[f * 6 + 1] += r * front * right * std::f32::consts::SQRT_2;
                out[f * 6 + 2] += mono * centre;
                out[f * 6 + 3] += lp * blend(lfe_env, *lfe_gain).clamp(0.0, 1.5);
                out[f * 6 + 4] += l * rear * left * std::f32::consts::SQRT_2;
                out[f * 6 + 5] += r * rear * right * std::f32::consts::SQRT_2;
            }
        }
        let (_, master_gain) = strip_gains(
            self.preview_volume,
            self.preview_muted,
            self.preview_solo,
            self.master_volume,
            self.master_muted,
            self.master_solo,
        );
        for s in &mut out {
            *s = s.tanh() * 0.95 * master_gain;
        }
        out
    }

    fn rip_cd(&mut self) {
        let found = find_rip_tool(|tool| {
            std::process::Command::new("which")
                .arg(tool)
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
        });
        match found {
            None => {
                self.status =
                    "Extract Audio from CD: no ripping tool found (install cd-paranoia)".into()
            }
            Some(tool) => {
                let dir = std::path::Path::new("alkali-rip");
                let _ = std::fs::create_dir_all(dir);
                match std::process::Command::new(tool)
                    .args(["-B", "-w", "-d", "/dev/sr0"])
                    .current_dir(dir)
                    .output()
                {
                    Ok(o) if o.status.success() => {
                        self.explorer_dir = dir.to_string_lossy().into_owned();
                        self.dock_tab = DockTab::Explorer;
                        self.status = "CD extracted to alkali-rip/ (shown in Explorer)".into();
                    }
                    Ok(o) => {
                        self.status = format!(
                            "CD extraction failed: {}",
                            String::from_utf8_lossy(&o.stderr)
                                .lines()
                                .last()
                                .unwrap_or("")
                        )
                    }
                    Err(e) => self.status = format!("CD extraction failed: {e}"),
                }
            }
        }
    }
    fn render(&mut self) {
        let mix = self.render_mix();
        let wav = Wav {
            sample_rate: SR,
            channels: 2,
            samples: mix,
            loop_meta: None,
        };
        match std::fs::write("alkali-render.wav", write_wav(&wav)) {
            Ok(()) => {
                self.status = format!(
                    "Rendered alkali-render.wav ({:.1}s at {:.0} BPM, key {:+.0})",
                    wav.duration_seconds(),
                    self.bpm,
                    self.key_shift
                )
            }
            Err(e) => self.status = format!("Render failed: {e}"),
        }
    }

    fn set_loop_region(&mut self, region: (f32, f32)) {
        let limit = self.project_beats();
        let start = region.0.clamp(0.0, (limit - 0.25).max(0.0));
        let end = region.1.clamp(start + 0.25, limit.max(start + 0.25));
        if (start, end) != self.loop_region {
            self.loop_history.push(self.loop_region);
            if self.loop_history.len() > 32 {
                self.loop_history.remove(0);
            }
            self.loop_region = (start, end);
        }
        self.status = format!("Loop region {:.2}-{:.2} beats", start, end);
    }

    fn add_marker_to(list: &mut Vec<f32>, beat: f32) {
        if list.contains(&beat) {
            list.retain(|b| *b != beat);
        } else {
            list.push(beat);
            list.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        }
    }

    fn run_key_action(&mut self, ctx: &egui::Context, action: &str) {
        let limit = self.project_beats();
        let beat = if self.snap_enabled {
            self.snap_beat_app(self.playhead_beat(), limit)
        } else {
            self.playhead_beat().clamp(0.0, limit)
        };
        match action {
            "file.new" | "file.new_bypass" => self.request_action(PendingAction::New),
            "file.open" => self.open_project_dialog(),
            "file.save" => {
                self.save();
            }
            "file.properties" => self.show_project_props = true,
            "file.close" => {
                if self.is_dirty() {
                    self.pending_action = Some(PendingAction::Exit);
                } else {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            "window.track_view" => {
                self.status = "Track view focused".into();
            }
            "window.explorer" => {
                self.show_explorer = !self.show_explorer;
                if self.show_explorer {
                    self.dock_tab = DockTab::Explorer;
                }
            }
            "window.clip_editor" => {
                self.show_clip_editor = !self.show_clip_editor;
                if self.show_clip_editor {
                    self.show_explorer = true;
                    self.dock_tab = DockTab::Chopper;
                }
            }
            "window.mixer" => self.show_mixer = !self.show_mixer,
            "window.video" => self.show_video = !self.show_video,
            "window.plugin" => self.show_plugin = !self.show_plugin,
            "window.track_props" => {
                self.show_track_props = !self.show_track_props;
                if self.show_track_props {
                    self.dock_open[0] = true;
                    self.show_explorer = true;
                    self.dock_tab = DockTab::TrackProps;
                } else if self.dock_tab == DockTab::TrackProps {
                    self.dock_tab = DockTab::Explorer;
                }
            }
            "window.surround" => {
                self.show_surround = !self.show_surround;
                if self.show_surround {
                    self.dock_open[1] = true;
                    self.show_explorer = true;
                    self.dock_tab = DockTab::Surround;
                } else if self.dock_tab == DockTab::Surround {
                    self.dock_tab = DockTab::Explorer;
                }
            }
            "window.synth" => {
                self.show_synth = !self.show_synth;
                if self.show_synth {
                    self.dock_open[2] = true;
                    self.show_explorer = true;
                    self.dock_tab = DockTab::Synth;
                } else if self.dock_tab == DockTab::Synth {
                    self.dock_tab = DockTab::Explorer;
                }
            }
            "transport.play_stop" => self.toggle_play(),
            "transport.stop" => {
                if self.player.is_some() {
                    self.cursor_beat = self.play_offset_beat.clamp(0.0, limit);
                }
                self.player = None;
                self.paused_beat = None;
                self.status = "Stopped".into();
            }
            "transport.loop_play" => {
                self.loop_enabled = !self.loop_enabled;
                self.status = format!(
                    "Loop playback {}",
                    if self.loop_enabled { "on" } else { "off" }
                );
                if self.player.is_some() {
                    let at = self.playhead_beat();
                    self.player = None;
                    self.play_from_beat(at);
                }
            }
            "transport.play_from_start" => {
                self.cursor_beat = 0.0;
                self.paused_beat = None;
                self.player = None;
                self.play_from_beat(0.0);
            }
            "transport.play_from_cursor" => {
                self.paused_beat = None;
                self.player = None;
                self.play_from_beat(self.cursor_beat);
            }
            "transport.pause" => {
                if self.player.is_some() {
                    self.paused_beat = Some(self.playhead_beat());
                    self.cursor_beat = self.paused_beat.unwrap_or(0.0);
                    self.player = None;
                    self.status = "Paused (Enter resumes)".into();
                } else if let Some(at) = self.paused_beat.take() {
                    self.play_from_beat(at);
                }
            }
            "transport.record" => {
                self.show_record_dialog = true;
            }
            "transport.go_start" | "transport.go_start_home" => {
                self.cursor_beat = 0.0;
                self.view_start = 0.0;
                self.status = "Cursor at start".into();
            }
            "transport.go_end" => {
                self.cursor_beat = limit;
                self.status = "Cursor at end".into();
            }
            "transport.skip_back" => {
                self.cursor_beat = (self.playhead_beat() - 8.0).clamp(0.0, limit);
                if self.player.is_some() {
                    let at = self.cursor_beat;
                    self.player = None;
                    self.play_from_beat(at);
                }
                self.status = format!("Cursor beat {:.0}", self.cursor_beat);
            }
            "transport.skip_forward" => {
                self.cursor_beat = (self.playhead_beat() + 8.0).clamp(0.0, limit);
                if self.player.is_some() {
                    let at = self.cursor_beat;
                    self.player = None;
                    self.play_from_beat(at);
                }
                self.status = format!("Cursor beat {:.0}", self.cursor_beat);
            }
            "nav.loop_start" => self.cursor_beat = self.loop_region.0,
            "nav.loop_end" => self.cursor_beat = self.loop_region.1,
            "nav.go_to" => {
                self.goto_time_mode = false;
                self.goto_beat = fmt_pos(self.cursor_beat, self.time_sig_num, self.time_sig_den);
                self.goto_focus = true;
                self.status = "Go to: type measure.beat.tick, Enter confirms".into();
            }
            "nav.go_to_time" => {
                self.goto_time_mode = true;
                self.goto_beat = format!("{:.3}", self.cursor_beat as f64 * 60.0 / self.bpm);
                self.goto_focus = true;
                self.status = "Go to time: type seconds, Enter confirms".into();
            }
            "nav.prev_marker" | "nav.next_marker" => {
                let mut all: Vec<f32> = self
                    .markers
                    .iter()
                    .chain(self.time_markers.iter())
                    .chain(self.command_markers.iter())
                    .chain(self.cd_markers.iter())
                    .copied()
                    .collect();
                all.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                let cur = self.playhead_beat();
                let target = if action == "nav.prev_marker" {
                    all.iter().rev().find(|b| **b < cur - 0.01).copied()
                } else {
                    all.iter().find(|b| **b > cur + 0.01).copied()
                };
                if let Some(b) = target {
                    self.cursor_beat = b;
                    self.status = format!("Marker at beat {b:.0}");
                } else {
                    self.status = "No marker in that direction".into();
                }
            }
            "nav.prev_edit" | "nav.next_edit" => {
                let mut points: Vec<f32> = self
                    .tracks
                    .iter()
                    .flat_map(|t| t.events.iter().flat_map(|e| [e.start, e.end()]))
                    .collect();
                points.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                let cur = self.playhead_beat();
                let target = if action == "nav.prev_edit" {
                    points.iter().rev().find(|b| **b < cur - 0.01).copied()
                } else {
                    points.iter().find(|b| **b > cur + 0.01).copied()
                };
                if let Some(b) = target {
                    self.cursor_beat = b;
                    self.status = format!("Edit point at beat {b:.2}");
                }
            }
            "loop.set_in" => {
                let end = self.loop_region.1.max(beat + 1.0);
                self.set_loop_region((beat, end));
            }
            "loop.set_out" => {
                let start = self.loop_region.0.min((beat - 1.0).max(0.0));
                self.set_loop_region((start, beat.max(start + 1.0)));
            }
            "loop.double" => {
                let (s, e) = self.loop_region;
                self.set_loop_region((s, s + (e - s) * 2.0));
            }
            "loop.halve" => {
                let (s, e) = self.loop_region;
                self.set_loop_region((s, s + (e - s) / 2.0));
            }
            "loop.shift_left" => {
                let (s, e) = self.loop_region;
                let len = e - s;
                self.set_loop_region(((s - len).max(0.0), (s - len).max(0.0) + len));
            }
            "loop.shift_right" => {
                let (s, e) = self.loop_region;
                let len = e - s;
                self.set_loop_region((s + len, e + len));
            }
            "loop.restore" => {
                if let Some(prev) = self.loop_history.pop() {
                    self.loop_region = prev;
                    self.status = format!("Loop region restored {:.2}-{:.2}", prev.0, prev.1);
                } else {
                    self.status = "No previous loop region".into();
                }
            }
            "loop.select" => {
                self.status = select_loop_region(&mut self.time_selection, self.loop_region);
            }
            "edit.undo" => {
                let label = self.undo_action_label();
                if let Some(s) = self.undo_stack.pop() {
                    self.sync_undo_labels();
                    let entry = self.wire.undo_labels.pop().unwrap_or(None);
                    self.redo_stack.push(self.snapshot());
                    self.wire.redo_labels.push(entry);
                    self.restore(&s);
                    self.status = match label {
                        Some(label) => format!("Undo {label}"),
                        None => "Undo".into(),
                    };
                }
            }
            "edit.redo" => {
                let label = self.redo_action_label();
                if let Some(s) = self.redo_stack.pop() {
                    self.sync_undo_labels();
                    let entry = self.wire.redo_labels.pop().unwrap_or(None);
                    self.undo_stack.push(self.snapshot());
                    self.wire.undo_labels.push(entry);
                    self.restore(&s);
                    self.status = match label {
                        Some(label) => format!("Redo {label}"),
                        None => "Redo".into(),
                    };
                }
            }
            "edit.copy" => {
                if let Some((ti, ei)) = self.selected {
                    self.event_clipboard =
                        self.tracks.get(ti).and_then(|t| t.events.get(ei)).cloned();
                    self.status = "Copied event".into();
                }
            }
            "edit.cut" => {
                if self.selected_events.len() > 1 {
                    let mut events = self.selected_events.clone();
                    events.sort_unstable_by(|a, b| b.cmp(a));
                    self.push_undo();
                    let mut removed = 0;
                    for (ti, ei) in events {
                        if ti < self.tracks.len() && ei < self.tracks[ti].events.len() {
                            self.event_clipboard = Some(self.tracks[ti].events.remove(ei));
                            removed += 1;
                        }
                    }
                    self.selected = None;
                    self.selected_events.clear();
                    self.status = format!("Cut {removed} events");
                } else if let Some((ti, ei)) = self.selected {
                    if let Some(ev) = self.tracks.get(ti).and_then(|t| t.events.get(ei)).cloned() {
                        self.push_undo();
                        self.event_clipboard = Some(ev);
                        self.tracks[ti].events.remove(ei);
                        self.selected = None;
                        self.status = "Cut event".into();
                    }
                }
            }
            "edit.paste" | "edit.paste_insert" => {
                if let Some(mut ev) = self.event_clipboard.clone() {
                    let ti = self.current_track.min(self.tracks.len().saturating_sub(1));
                    ev.start = beat;
                    self.push_undo();
                    if action == "edit.paste_insert" {
                        for other in &mut self.tracks[ti].events {
                            if other.start >= ev.start {
                                other.start += ev.length;
                            }
                        }
                    }
                    self.tracks[ti].events.push(ev);
                    self.tracks[ti].events.sort_by(|a, b| {
                        a.start
                            .partial_cmp(&b.start)
                            .unwrap_or(std::cmp::Ordering::Equal)
                    });
                    self.status = if action == "edit.paste_insert" {
                        "Paste insert".into()
                    } else {
                        "Pasted event".into()
                    };
                }
            }
            "edit.paste_repeat" => {
                let source = self
                    .selected
                    .and_then(|(ti, ei)| {
                        self.tracks
                            .get(ti)
                            .and_then(|t| t.events.get(ei))
                            .map(|e| (ti, e.clone()))
                    })
                    .or_else(|| {
                        self.event_clipboard
                            .clone()
                            .map(|e| (self.current_track, e))
                    });
                if let Some((ti, ev)) = source {
                    if ti < self.tracks.len() && ev.length > 0.0 {
                        self.push_undo();
                        let mut b = ev.end();
                        while b + ev.length <= limit {
                            let mut copy = ev.clone();
                            copy.start = b;
                            self.tracks[ti].events.push(copy);
                            b += ev.length;
                        }
                        self.status = "Paste repeat to end".into();
                    }
                }
            }
            "edit.delete" => {
                if self.selected_events.len() > 1 {
                    let mut events = self.selected_events.clone();
                    events.sort_unstable_by(|a, b| b.cmp(a));
                    self.push_undo();
                    let mut removed = 0;
                    for (ti, ei) in events {
                        if ti < self.tracks.len() && ei < self.tracks[ti].events.len() {
                            self.tracks[ti].events.remove(ei);
                            removed += 1;
                        }
                    }
                    self.selected = None;
                    self.selected_events.clear();
                    self.status = format!("Deleted {removed} events");
                } else if let Some((t, e)) = self.selected.take() {
                    if t < self.tracks.len() && e < self.tracks[t].events.len() {
                        self.push_undo();
                        self.tracks[t].events.remove(e);
                        self.status = "Deleted event".into();
                    }
                } else {
                    self.status =
                        "Delete: select an event first (tracks are deleted from the track menu)"
                            .into();
                }
            }
            "edit.split" => {
                if self.selected.is_none() {
                    self.status = "Split: select an event first".into();
                }
                if let Some((ti, ei)) = self.selected {
                    if let Some(ev) = self.tracks.get(ti).and_then(|t| t.events.get(ei)) {
                        if let Some((left, right)) = split_event(ev, beat) {
                            self.push_undo();
                            self.tracks[ti].events[ei] = left;
                            self.tracks[ti].events.push(right);
                            self.tracks[ti].events.sort_by(|a, b| {
                                a.start
                                    .partial_cmp(&b.start)
                                    .unwrap_or(std::cmp::Ordering::Equal)
                            });
                            self.status = format!("Split event at beat {beat:.2}");
                        } else {
                            self.status = format!(
                                "Split: move the cursor inside the selected event (cursor beat {beat:.2})"
                            );
                        }
                    }
                }
            }
            "edit.join" => {
                if let Some((ti, ei)) = self.selected {
                    if let Some(ev) = self.tracks.get(ti).and_then(|t| t.events.get(ei)).cloned() {
                        if let Some(next) = self.tracks[ti]
                            .events
                            .iter()
                            .position(|e| (e.start - ev.end()).abs() < 0.01)
                        {
                            let next_ev = self.tracks[ti].events[next].clone();
                            self.push_undo();
                            let mut joined = ev;
                            joined.length += next_ev.length;
                            joined.fade_out = next_ev.fade_out;
                            self.tracks[ti].events[ei] = joined;
                            self.tracks[ti].events.remove(next);
                            self.status = "Joined events".into();
                        }
                    }
                }
            }
            "edit.fades" => {
                if let Some((ti, ei)) = self.selected {
                    if let Some(ev) = self.tracks.get_mut(ti).and_then(|t| t.events.get_mut(ei)) {
                        if ev.fade_in > 0.0 || ev.fade_out > 0.0 {
                            ev.fade_in = 0.0;
                            ev.fade_out = 0.0;
                            self.status = "Fades off".into();
                        } else {
                            ev.fade_in = 0.5f32.min(ev.length / 2.0);
                            ev.fade_out = 0.5f32.min(ev.length / 2.0);
                            self.status = format!("Fades on ({})", ev.fade_curve);
                        }
                    }
                }
            }
            "edit.render_to_track" => {
                let mix = self.render_mix();
                let wav = Wav {
                    sample_rate: SR,
                    channels: 2,
                    samples: mix,
                    loop_meta: None,
                };
                let path = "alkali-render-track.wav";
                match std::fs::write(path, write_wav(&wav)) {
                    Ok(()) => {
                        self.push_undo();
                        let mut track = blank_track("Rendered mix", "oneshot", [200, 200, 120]);
                        track.source = path.into();
                        track.events = vec![Event::new(0.0, limit)];
                        self.tracks.push(track);
                        self.current_track = self.tracks.len() - 1;
                        self.status = "Rendered mix to new track".into();
                    }
                    Err(e) => self.status = format!("Render to track failed: {e}"),
                }
            }
            "edit.trim" => {
                let (sel_start, sel_end) = self.time_selection.unwrap_or(self.loop_region);
                if let Some((ti, ei)) = self.selected {
                    if let Some(ev) = self.tracks.get_mut(ti).and_then(|t| t.events.get_mut(ei)) {
                        let new_start = ev.start.max(sel_start);
                        let new_end = ev.end().min(sel_end);
                        if new_end > new_start {
                            ev.source_start += new_start - ev.start;
                            ev.start = new_start;
                            ev.length = new_end - new_start;
                            self.status = "Trimmed event to selection".into();
                        }
                    }
                }
            }
            "edit.duplicate" => {
                if let Some((ti, ei)) = self.selected {
                    if let Some(ev) = self.tracks.get(ti).and_then(|t| t.events.get(ei)).cloned() {
                        self.push_undo();
                        let mut copy = ev.clone();
                        copy.start = ev.end().min((limit - ev.length).max(0.0));
                        self.tracks[ti].events.push(copy);
                        self.status = "Duplicated event".into();
                    }
                }
            }
            "edit.trim_shorter" | "edit.trim_longer" => {
                let delta = if action == "edit.trim_shorter" {
                    -1.0f32
                } else {
                    1.0
                };
                if let Some((ti, ei)) = self.selected {
                    if let Some(ev) = self.tracks.get_mut(ti).and_then(|t| t.events.get_mut(ei)) {
                        ev.length = (ev.length + delta).clamp(0.25, (limit - ev.start).max(0.25));
                        self.status = format!("Trimmed to {:.2} beats", ev.length);
                    }
                }
            }
            "pitch.up" | "pitch.down" | "pitch.up_octave" | "pitch.down_octave"
            | "pitch.up_four" | "pitch.down_four" => {
                let delta: i32 = match action {
                    "pitch.up" => 1,
                    "pitch.down" => -1,
                    "pitch.up_octave" => 12,
                    "pitch.down_octave" => -12,
                    "pitch.up_four" => 4,
                    _ => -4,
                };
                if let Some(track) = self.tracks.get_mut(self.current_track) {
                    let root = track.root_note.unwrap_or(60) as i32;
                    track.root_note = Some((root + delta).clamp(0, 127) as u8);
                    self.status = format!(
                        "Track root note {} ({delta:+} st)",
                        track.root_note.unwrap_or(60)
                    );
                }
            }
            "edit.nudge_left" | "edit.nudge_right" => {
                let delta = if action == "edit.nudge_left" {
                    -0.05f32
                } else {
                    0.05
                };
                if let Some((ti, ei)) = self.selected {
                    if let Some(ev) = self.tracks.get_mut(ti).and_then(|t| t.events.get_mut(ei)) {
                        ev.start = (ev.start + delta).clamp(0.0, (limit - ev.length).max(0.0));
                        self.status = format!("Nudged to beat {:.2}", ev.start);
                    }
                }
            }
            "edit.gain_up" | "edit.gain_down" => {
                if let Some(track) = self.tracks.get_mut(self.current_track) {
                    track.clip_gain = if action == "edit.gain_up" {
                        (track.clip_gain * 1.122).min(4.0)
                    } else {
                        (track.clip_gain / 1.122).max(0.01)
                    };
                    self.status = format!("Clip gain {:.2}", track.clip_gain);
                }
            }
            "view.ripple" => {
                self.ripple = !self.ripple;
                self.status = format!("Ripple editing {}", if self.ripple { "on" } else { "off" });
            }
            "view.snap" => {
                self.snap_enabled = !self.snap_enabled;
                self.status = format!("Snapping {}", if self.snap_enabled { "on" } else { "off" });
            }
            "view.snap_mode" => {
                // Options > Snapping > Grid Only.
                self.snap_grid_only = !self.snap_grid_only;
                self.snap_enabled = true;
                self.dialog_state.prefs.snap_grid_only = self.snap_grid_only;
                self.status = format!(
                    "Grid Only snapping {}",
                    if self.snap_grid_only { "on" } else { "off" }
                );
            }
            "tool.draw" => {
                self.tool = Tool::Draw;
                self.status = "Draw tool".into();
            }
            "tool.cycle" => {
                self.tool = match self.tool {
                    Tool::Draw => Tool::Select,
                    Tool::Select => Tool::Paint,
                    Tool::Paint => Tool::Erase,
                    Tool::Erase => Tool::Envelope,
                    Tool::Envelope => Tool::TimeSelection,
                    Tool::TimeSelection => Tool::Draw,
                };
            }
            "tool.cycle_back" => {
                self.tool = match self.tool {
                    Tool::Draw => Tool::TimeSelection,
                    Tool::Select => Tool::Draw,
                    Tool::Paint => Tool::Select,
                    Tool::Erase => Tool::Paint,
                    Tool::Envelope => Tool::Erase,
                    Tool::TimeSelection => Tool::Envelope,
                };
            }
            "marker.add" => {
                self.request_marker(false, beat);
            }
            "marker.time" => {
                Self::add_marker_to(&mut self.time_markers, beat);
                self.status = format!(
                    "Time marker toggled at beat {beat:.2} ({} total)",
                    self.time_markers.len()
                );
            }
            "marker.command" => {
                Self::add_marker_to(&mut self.command_markers, beat);
                self.status = format!(
                    "Command marker toggled at beat {beat:.2} ({} total)",
                    self.command_markers.len()
                );
            }
            "marker.tempo_key" => {
                self.dialog_state.tempo_key.change_tempo = true;
                self.dialog_state.tempo_key.change_key = false;
                self.dialog_state.tempo_key.change_sig = false;
                self.dialog_state.tempo_key.tempo_bpm = self.bpm as f32;
                self.dialog_state.tempo_key.key_root = self.key_root;
                self.dialog_state.tempo_key.num = self.time_sig_num as i32;
                self.dialog_state.tempo_key.den = self.time_sig_den as i32;
                self.show_tempo_key = true;
            }
            "marker.tempo" => {
                self.push_undo();
                self.tempo_markers.retain(|(b, _)| (b - beat).abs() > 0.01);
                self.tempo_markers.push((beat, self.bpm));
                self.tempo_markers
                    .sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
                self.status = format!("Tempo marker {:.0} BPM at beat {beat:.0}", self.bpm);
            }
            "marker.key" => {
                self.key_env.retain(|p| (p.0 - beat).abs() > 0.01);
                self.key_env
                    .push(EnvPoint::new(beat, self.key_shift as f32));
                self.key_env
                    .sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
                self.status = format!("Key point {:+.0} st at beat {beat:.0}", self.key_shift);
            }
            "marker.time_sig" => {
                self.time_sig_num = match self.time_sig_num {
                    2 => 3,
                    3 => 4,
                    4 => 5,
                    5 => 6,
                    6 => 7,
                    _ => 2,
                };
                self.status = format!("Time signature {}/{}", self.time_sig_num, self.time_sig_den);
            }
            "marker.region" => {
                self.request_marker(true, beat);
            }
            "env.pan" => {
                self.env_mode = if self.env_mode == EnvMode::Pan {
                    EnvMode::None
                } else {
                    EnvMode::Pan
                };
            }
            "env.volume" => {
                self.env_mode = if self.env_mode == EnvMode::Volume {
                    EnvMode::None
                } else {
                    EnvMode::Volume
                };
            }
            "env.pan_toggle" => {
                self.push_undo();
                if let Some(track) = self.tracks.get_mut(self.current_track) {
                    if track.pan_env.is_empty() {
                        track.pan_env = vec![EnvPoint::new(0.0, 0.0), EnvPoint::new(limit, 0.0)];
                        self.env_mode = EnvMode::Pan;
                        self.status = "Pan envelope inserted".into();
                    } else {
                        track.pan_env.clear();
                        self.status = "Pan envelope removed".into();
                    }
                }
            }
            "env.volume_toggle" => {
                self.push_undo();
                if let Some(track) = self.tracks.get_mut(self.current_track) {
                    if track.vol_env.is_empty() {
                        track.vol_env = vec![EnvPoint::new(0.0, 1.0), EnvPoint::new(limit, 1.0)];
                        self.env_mode = EnvMode::Volume;
                        self.status = "Volume envelope inserted".into();
                    } else {
                        track.vol_env.clear();
                        self.status = "Volume envelope removed".into();
                    }
                }
            }
            "env.fx" | "env.automation" => {
                self.env_mode = if self.env_mode == EnvMode::Automation {
                    EnvMode::None
                } else {
                    EnvMode::Automation
                };
                self.status = "FX automation envelope".into();
            }
            "env.surround" => {
                self.env_mode = if self.env_mode == EnvMode::Surround {
                    EnvMode::None
                } else {
                    EnvMode::Surround
                };
                self.status = "Surround X envelope".into();
            }
            "view.show_bus" => {
                self.show_bus_tracks = !self.show_bus_tracks;
                self.status = format!(
                    "Bus tracks {}",
                    if self.show_bus_tracks {
                        "shown"
                    } else {
                        "hidden"
                    }
                );
            }
            "edit.select_all" => {
                let all: Vec<(usize, usize)> = self
                    .tracks
                    .iter()
                    .enumerate()
                    .flat_map(|(ti, t)| (0..t.events.len()).map(move |ei| (ti, ei)))
                    .collect();
                self.select_events(all, "Select All");
            }
            "view.zoom_normal" => self.zoom = 1.0,
            "view.zoom_edit" => self.zoom = 4.0,
            "view.zoom_overview" => {
                self.zoom = (self.last_grid_w / 10.1 / self.project_beats()).clamp(0.2, 16.0);
                self.view_start = 0.0;
            }
            "view.minimize_tracks" => {
                self.collapsed_tracks = vec![true; self.tracks.len()];
                self.status = "All tracks minimized".into();
            }
            "track.midi" => {
                self.push_undo();
                let mut t = blank_track("MIDI track", "midi", [124, 118, 52]);
                t.midi_channel = 0;
                self.tracks.push(t);
                self.status = "MIDI track added".into();
            }
            "track.rename" => {
                if self.current_track < self.tracks.len() {
                    self.renaming_track = Some(self.current_track);
                }
            }
            "midi.reset_ports" => {
                self.midi_listener = None;
                self.status = "MIDI ports reset".into();
            }
            "help.contents" => {
                self.show_help_contents = true;
            }
            "help.whats_this" => {
                self.status = "What's This: hover any toolbar button for its tooltip".into();
            }
            "loop.time_select" => {
                self.status = select_loop_region(&mut self.time_selection, self.loop_region);
            }
            "track.mute" => {
                if let Some(t) = self.tracks.get_mut(self.current_track) {
                    t.muted = !t.muted;
                    self.status =
                        format!("{} {}", t.name, if t.muted { "muted" } else { "unmuted" });
                }
            }
            "track.solo" => {
                if let Some(t) = self.tracks.get_mut(self.current_track) {
                    t.solo = !t.solo;
                    self.status = format!("{} solo {}", t.name, if t.solo { "on" } else { "off" });
                }
            }
            "track.prev" => {
                self.current_track = self.current_track.saturating_sub(1);
            }
            "track.next" => {
                if !self.tracks.is_empty() {
                    self.current_track = (self.current_track + 1).min(self.tracks.len() - 1);
                }
            }
            "view.zoom_in" => self.zoom = (self.zoom * 1.25).min(16.0),
            "view.zoom_out" => {
                self.zoom = (self.zoom / 1.25).max(0.2);
                if self.zoom <= 1.0 {
                    self.view_start = 0.0;
                }
            }
            "view.zoom_in_large" => self.zoom = (self.zoom * 2.0).min(16.0),
            "view.zoom_out_large" => {
                self.zoom = (self.zoom / 2.0).max(0.2);
                if self.zoom <= 1.0 {
                    self.view_start = 0.0;
                }
            }
            "view.track_height_up" => self.track_height = (self.track_height + 8.0).min(160.0),
            "view.track_height_down" => self.track_height = (self.track_height - 8.0).max(24.0),
            "midi.mtc" => {
                self.status = midi_sync_status("MTC", alkali_midi::send_mtc(64));
            }
            "midi.mtc_trigger" => {
                self.status = midi_sync_status("MTC trigger", alkali_midi::send_mtc(1));
            }
            "midi.clock" => {
                self.status = midi_sync_status("MIDI clock", alkali_midi::send_clock(self.bpm, 64));
            }
            "midi.realtime" => {
                self.realtime_midi = !self.realtime_midi;
                self.status = format!(
                    "Real-time MIDI {}",
                    if self.realtime_midi { "on" } else { "off" }
                );
            }
            "midi.panic" => {
                self.player = None;
                self.paused_beat = None;
                self.status =
                    "MIDI panic: playback stopped (no live output routing to silence)".into();
            }
            _ => {}
        }
    }

    fn project_state(&self) -> Project {
        Project {
            bpm: self.bpm,
            key_shift: self.key_shift,
            tracks: self.tracks.clone(),
            end_beat: self.end_beat,
            key_root: self.key_root,
            key_major: self.key_major,
            time_sig_num: self.time_sig_num,
            time_sig_den: self.time_sig_den,
            markers: self.markers.clone(),
            tempo_env: self.tempo_env.clone(),
            tempo_markers: self.tempo_markers.clone(),
            cd_markers: self.cd_markers.clone(),
            key_env: self.key_env.clone(),
            grid_snap: self.grid_snap,
            loop_enabled: self.loop_enabled,
            loop_region: self.loop_region,
            punch_enabled: self.punch_enabled,
            vca_gains: self.vca_gains,
            // Theme + key bindings are application preferences: kept in
            // the file only for backward compatibility, never applied
            // on load/undo (they used to override the user's settings).
            light_theme: true,
            theme_mode: "light".into(),
            show_timecode: self.show_timecode,
            key_bindings: KeyBindings::default(),
            time_markers: self.time_markers.clone(),
            command_markers: self.command_markers.clone(),
            master_volume: self.master_volume,
            master_muted: self.master_muted,
            master_solo: self.master_solo,
            preview_volume: self.preview_volume,
            preview_muted: self.preview_muted,
            preview_solo: self.preview_solo,
            marker_names: self.wire.marker_names.clone(),
            region_names: self.wire.region_names.clone(),
        }
    }
    fn snapshot(&self) -> String {
        serde_json::to_string(&self.project_state()).unwrap_or_default()
    }
    fn restore(&mut self, s: &str) {
        if let Ok(p) = serde_json::from_str::<Project>(s) {
            self.apply_project(p);
            self.selected = None;
        }
    }
    fn apply_project(&mut self, mut p: Project) {
        sanitize_project(&mut p);
        self.bpm = p.bpm;
        self.key_shift = p.key_shift;
        self.tracks = p.tracks;
        self.end_beat = p.end_beat;
        self.key_root = p.key_root;
        self.key_major = p.key_major;
        self.time_sig_num = p.time_sig_num;
        self.time_sig_den = p.time_sig_den;
        self.markers = p.markers;
        self.tempo_env = p.tempo_env;
        self.tempo_markers = p.tempo_markers;
        self.cd_markers = p.cd_markers;
        self.key_env = p.key_env;
        self.grid_snap = p.grid_snap;
        self.loop_enabled = p.loop_enabled;
        self.loop_region = p.loop_region;
        self.punch_enabled = p.punch_enabled;
        self.vca_gains = p.vca_gains;
        // Theme and key bindings deliberately NOT applied: they are
        // app preferences (persisted in settings), so opening a
        // project or undoing must not change them.
        self.show_timecode = p.show_timecode;
        self.time_markers = p.time_markers;
        self.command_markers = p.command_markers;
        self.master_volume = p.master_volume;
        self.master_muted = p.master_muted;
        self.master_solo = p.master_solo;
        self.preview_volume = p.preview_volume;
        self.preview_muted = p.preview_muted;
        self.preview_solo = p.preview_solo;
        self.wire.marker_names = p.marker_names;
        self.wire.region_names = p.region_names;
        self.current_track = self.current_track.min(self.tracks.len().saturating_sub(1));
        self.selected = self
            .selected
            .filter(|(ti, ei)| *ti < self.tracks.len() && *ei < self.tracks[*ti].events.len());
        self.selected_events
            .retain(|(ti, ei)| *ti < self.tracks.len() && *ei < self.tracks[*ti].events.len());
        self.cursor_beat = self.cursor_beat.clamp(0.0, self.end_beat);
        self.view_start = self.view_start.clamp(0.0, self.end_beat);
        // Chopper markers come from the loaded tracks: force a
        // reseed even when track/source look unchanged (undo/load).
        self.chopper_source.clear();
        self.chopper.forget_source_cache();
    }
    fn is_dirty(&self) -> bool {
        !self.saved_snapshot.is_empty() && self.snapshot() != self.saved_snapshot
    }
    fn modal_open(&self) -> bool {
        self.show_prefs
            || self.show_render_as
            || self.show_record_dialog
            || self.show_tempo_key
            || self.show_event_props
            || self.show_project_props
            || self.show_about
            || self.show_publish_setup
            || self.show_fit_to_time
            || self.show_insert_time
            || self.show_help_contents
            || self.show_shortcuts
            || self.show_customize_toolbar
            || self.drop_choice.open
            || self.delete_confirm.open
            || self.rename_state.open
            || self.beat_map_wizard.is_some()
            || self.pending_action.is_some()
            || self.error_dialog.is_some()
            || self.render_overwrite.is_some()
            || self.ext.recovery_prompt
            || self.wire.marker_prompt.is_some()
    }
    fn request_action(&mut self, action: PendingAction) {
        if self.is_dirty() {
            self.pending_action = Some(action);
        } else {
            self.do_action(action, None);
        }
    }
    fn do_action(&mut self, action: PendingAction, ctx: Option<&egui::Context>) {
        match action {
            PendingAction::New => self.new_empty_project(),
            PendingAction::OpenDialog => self.open_project_dialog_direct(),
            PendingAction::OpenPath(path) => self.open_project_path_direct(path),
            PendingAction::Exit => {
                if let Some(ctx) = ctx {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                } else {
                    self.pending_action = Some(PendingAction::Exit);
                    // Force the confirm dialog path to re-run with ctx;
                    // mark clean so it proceeds immediately there.
                    self.saved_snapshot = self.snapshot();
                }
            }
            PendingAction::Replace { json, path, status } => {
                match serde_json::from_str::<Project>(&json) {
                    Ok(project) => {
                        self.apply_project(project);
                        self.project_path = path;
                        self.legacy_source_path = String::new();
                        self.undo_stack.clear();
                        self.redo_stack.clear();
                        self.selected = None;
                        self.selected_events.clear();
                        self.current_track = 0;
                        self.cursor_beat = 0.0;
                        self.view_start = 0.0;
                        self.saved_snapshot = if self.project_path.is_empty() {
                            String::new()
                        } else {
                            self.snapshot()
                        };
                        if self.saved_snapshot.is_empty() {
                            // Untitled replacement counts as unsaved work.
                            self.saved_snapshot = "{}".into();
                        }
                        self.status = status;
                    }
                    Err(e) => {
                        self.status = format!("Could not load project: {e}");
                        self.error_dialog = Some(format!("Could not load project: {e}"));
                    }
                }
            }
        }
    }
    fn new_empty_project(&mut self) {
        self.tracks.clear();
        self.bpm = 120.0;
        self.key_shift = 0.0;
        self.key_root = 0;
        self.key_major = true;
        self.end_beat = TOTAL_BEATS;
        self.project_path = String::new();
        self.legacy_source_path = String::new();
        self.selected = None;
        self.selected_events.clear();
        self.current_track = 0;
        self.cursor_beat = 0.0;
        self.view_start = 0.0;
        self.loop_enabled = false;
        self.loop_region = (0.0, 32.0);
        self.markers.clear();
        self.time_markers.clear();
        self.command_markers.clear();
        self.cd_markers.clear();
        self.tempo_env.clear();
        self.tempo_markers.clear();
        self.key_env.clear();
        self.time_selection = None;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.chopper_source.clear();
        self.chopper.forget_source_cache();
        self.chopper_slice_undo.clear();
        self.player = None;
        self.paused_beat = None;
        self.project_title.clear();
        self.project_artist.clear();
        self.saved_snapshot = self.snapshot();
        self.status = "New empty project — add media from the Explorer or Insert > Track".into();
    }
    /// Remove track `ti`, remapping bus/sidechain/current/selection indices.
    fn remove_track_remap(&mut self, ti: usize) {
        if ti >= self.tracks.len() {
            return;
        }
        self.tracks.remove(ti);
        for track in &mut self.tracks {
            for idx in [&mut track.bus_target, &mut track.sidechain_from] {
                if *idx == ti as i32 {
                    *idx = -1;
                } else if *idx > ti as i32 {
                    *idx -= 1;
                }
            }
        }
        if self.current_track > ti {
            self.current_track -= 1;
        }
        self.current_track = self.current_track.min(self.tracks.len().saturating_sub(1));
        self.selected = None;
        self.selected_events.clear();
    }
    fn push_undo(&mut self) {
        let snapshot = self.snapshot();
        self.push_undo_snapshot(snapshot);
    }

    /// Push a previously taken snapshot (for editors that mutate
    /// notes in place before reporting the action).
    fn push_undo_snapshot(&mut self, snapshot: String) {
        self.sync_undo_labels();
        // Rapid clicking pushed identical full-project snapshots;
        // skip duplicates (redo still clears below).
        if self.undo_stack.last() == Some(&snapshot) {
            self.redo_stack.clear();
            self.wire.redo_labels.clear();
            return;
        }
        self.undo_stack.push(snapshot);
        self.wire
            .undo_labels
            .push(self.wire.pending_undo_label.take());
        // Preferences undo limit; 0/unlimited still caps memory.
        let limit = self.undo_limit.unwrap_or(10_000).max(1);
        // Count cap alone allowed 10k full snapshots (GBs with
        // plug-in state); also cap total bytes at 64 MiB, keeping
        // at least the newest snapshot.
        const MAX_UNDO_BYTES: usize = 64 * 1024 * 1024;
        let mut total: usize = self.undo_stack.iter().map(String::len).sum();
        let mut drop = 0;
        while drop + 1 < self.undo_stack.len()
            && (self.undo_stack.len() - drop > limit || total > MAX_UNDO_BYTES)
        {
            total -= self.undo_stack[drop].len();
            drop += 1;
        }
        if drop > 0 {
            self.undo_stack.drain(..drop);
            let label_drop = drop.min(self.wire.undo_labels.len());
            self.wire.undo_labels.drain(..label_drop);
        }
        self.redo_stack.clear();
        self.wire.redo_labels.clear();
    }

    /// Capture plug-in state blobs into tracks before saving/preset.
    fn capture_plugin_states(&mut self) {
        for track in &mut self.tracks {
            if gui_ext::track_has_insert(track)
                || (track.kind == "midi" && !track.plugin_path.is_empty())
            {
                if let Ok(Some(state)) = gui_ext::capture_plugin_state(track) {
                    track.plugin_state_b64 = state;
                }
            }
        }
    }

    fn save(&mut self) -> bool {
        // Legacy projects (incl. .acd.bak backups) are never
        // overwritten: Save always goes through Save As.
        if self.project_path.is_empty()
            || alkali_project::is_legacy_project_path(&self.project_path)
        {
            return self.save_as_dialog();
        }
        let path = self.project_path.clone();
        self.save_to(&path)
    }
    fn save_as_dialog(&mut self) -> bool {
        // Default name: current file, else the legacy source name
        // with .bak stripped (+ .json), else the generic name.
        let (default_name, default_dir) = if !self.project_path.is_empty()
            && !alkali_project::is_legacy_project_path(&self.project_path)
        {
            let p = std::path::Path::new(&self.project_path);
            (
                p.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "alkali-project.json".into()),
                p.parent().map(|d| d.to_path_buf()),
            )
        } else if let Some(name) =
            alkali_project::legacy_project_save_as_name(&self.legacy_source_path)
        {
            (
                name,
                std::path::Path::new(&self.legacy_source_path)
                    .parent()
                    .map(|d| d.to_path_buf()),
            )
        } else {
            ("alkali-project.json".into(), None)
        };
        let mut dialog = rfd::FileDialog::new()
            .add_filter("Alkali project", &["json"])
            .set_file_name(&default_name);
        if let Some(dir) = default_dir.filter(|d| d.is_dir()) {
            dialog = dialog.set_directory(dir);
        }
        let Some(path) = dialog.save_file() else {
            self.status = "Save cancelled".into();
            return false;
        };
        self.save_to(&path.to_string_lossy())
    }
    /// Atomic save; project_path only changes after a successful write.
    fn save_to(&mut self, path: &str) -> bool {
        if alkali_project::is_legacy_project_path(path) {
            // Alkali saves JSON; writing it over a legacy project
            // or its .acd.bak backup would destroy the original.
            self.status = format!("Refusing to overwrite legacy project {path}; save as .json");
            self.error_dialog = Some(format!(
                "{path} is a legacy project file. Alkali saves its own .json format, so choose a .json name instead of overwriting it."
            ));
            return false;
        }
        self.capture_plugin_states();
        let project = self.project_state();
        let result = serde_json::to_string_pretty(&project)
            .map_err(|e| e.to_string())
            .and_then(|text| atomic_write(std::path::Path::new(path), text.as_bytes()));
        match result {
            Ok(()) => {
                self.project_path = path.to_string();
                self.legacy_source_path = String::new();
                self.saved_snapshot = self.snapshot();
                self.ext.note_recent(path);
                self.status = format!("Saved {path}");
                true
            }
            Err(e) => {
                self.status = format!("Save failed: {e}");
                self.error_dialog = Some(format!("Save failed: {e}"));
                false
            }
        }
    }
    /// Load JSON project; on failure the current project and its path
    /// are untouched (so a later Ctrl+S cannot overwrite the bad file).
    fn load_from(&mut self, path: &str) -> bool {
        // Regular-file + size guard: a FIFO named *.json blocked
        // forever and a multi-GB file OOMed before parse failed.
        let parsed = read_regular_capped(std::path::Path::new(path), 256 * 1024 * 1024)
            .ok_or_else(|| "not a regular file, missing, or over 256 MiB".to_string())
            .and_then(|bytes| String::from_utf8(bytes).map_err(|e| e.to_string()))
            .and_then(|text| serde_json::from_str::<Project>(&text).map_err(|e| e.to_string()));
        match parsed {
            Ok(project) => {
                self.apply_project(project);
                self.project_path = path.to_string();
                self.legacy_source_path = String::new();
                self.undo_stack.clear();
                self.redo_stack.clear();
                self.selected = None;
                self.selected_events.clear();
                self.current_track = 0;
                self.cursor_beat = 0.0;
                self.view_start = 0.0;
                self.saved_snapshot = self.snapshot();
                self.ext.note_recent(path);
                self.status = format!("Loaded {path}");
                true
            }
            Err(e) => {
                self.status = format!("Load failed ({path}): {e}");
                self.error_dialog = Some(format!(
                    "Could not open {path}:\n{e}\n\nYour current project is unchanged."
                ));
                false
            }
        }
    }
    fn open_project_dialog(&mut self) {
        self.request_action(PendingAction::OpenDialog);
    }
    fn open_project_dialog_direct(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Alkali project", &["json"])
            .add_filter("ACID project (.acd, .acd.bak)", &["acd", "bak"])
            .pick_file()
        else {
            return;
        };
        self.open_project_path_direct(path.to_string_lossy().into_owned());
    }
    fn open_project_path(&mut self, path: String) {
        self.request_action(PendingAction::OpenPath(path));
    }
    fn open_project_path_direct(&mut self, path: String) {
        if alkali_project::is_legacy_project_path(&path) {
            self.load_legacy_project(&path, true);
        } else {
            self.load_from(&path);
        }
    }
    fn pack_project_dialog(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Packed project", &["zip"])
            .set_file_name("alkali-project.zip")
            .save_file()
        else {
            self.status = "Pack cancelled".into();
            return;
        };
        match pack_project_zip(&path, &self.snapshot(), &self.tracks) {
            Ok(report) => {
                self.status = report.summary(&path);
                if !report.missing.is_empty() {
                    self.error_dialog = Some(format!(
                        "Packed, but {} media file(s) were missing and skipped:\n{}",
                        report.missing.len(),
                        report.missing.join("\n")
                    ));
                }
            }
            Err(e) => {
                self.status = format!("Pack failed: {e}");
                self.error_dialog = Some(format!("Pack failed: {e}"));
            }
        }
    }

    /// Import an ACID `.acd` project; `replace` clears the current
    /// tracks (File > Open) vs appending (Explorer button).
    fn load_legacy_project(&mut self, path: &str, replace: bool) {
        let Some(proj) = read_regular_capped(std::path::Path::new(path), 256 * 1024 * 1024)
            .and_then(|b| alkali_project::parse_legacy_project(&b))
        else {
            self.status = format!("Unrecognised legacy project container: {path}");
            self.error_dialog = Some(format!("Unrecognised legacy project container: {path}"));
            return;
        };
        let dir = std::path::Path::new(path)
            .parent()
            .map(|d| d.to_path_buf())
            .unwrap_or_default();
        // Sibling .dls soundfonts by role, matching the CLI renderer.
        let dls_files: Vec<std::path::PathBuf> = std::fs::read_dir(&dir)
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.path())
                    .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dls")))
                    .collect()
            })
            .unwrap_or_default();
        // A parseable container with no importable (media) tracks
        // must not destroy the current project in replace mode.
        if replace && proj.tracks.iter().all(|t| t.media_path.is_none()) {
            self.status = format!("Legacy project has no importable tracks: {path}");
            self.error_dialog = Some(format!(
                "Could not import {path}: it contains no tracks with media.\n\nYour current project is unchanged."
            ));
            return;
        }
        let max_end = (proj
            .tracks
            .iter()
            .flat_map(|t| t.events.iter().map(|e| e.position_beats + e.length_beats))
            .filter(|v| v.is_finite())
            .fold(0.0f64, f64::max) as f32)
            .clamp(0.0, 100_000.0);
        if replace {
            self.tracks.clear();
            self.selected = None;
            self.selected_events.clear();
            self.bpm = if proj.tempo_bpm.is_finite() && proj.tempo_bpm > 0.0 {
                proj.tempo_bpm.clamp(20.0, 400.0)
            } else {
                120.0
            };
            self.time_sig_num = (proj.time_sig_num as u32).clamp(1, 99);
            self.time_sig_den = if [1, 2, 4, 8, 16, 32].contains(&(proj.time_sig_den as u32)) {
                proj.time_sig_den as u32
            } else {
                4
            };
            let per_bar = self.per_bar().max(1.0);
            self.end_beat = ((max_end / per_bar).ceil() * per_bar).clamp(TOTAL_BEATS, 100_000.0);
            self.loop_region = (0.0, self.end_beat);
            self.loop_enabled = false;
            self.cursor_beat = 0.0;
            self.view_start = 0.0;
            self.current_track = 0;
            self.markers.clear();
            self.time_markers.clear();
            self.command_markers.clear();
            self.cd_markers.clear();
            self.tempo_env.clear();
            self.tempo_markers.clear();
            self.key_env.clear();
            self.undo_stack.clear();
            self.redo_stack.clear();
            // Untitled: first Ctrl+S asks where to save instead of
            // silently writing next to the legacy file.
            self.project_path = String::new();
            self.legacy_source_path = path.to_string();
            self.ext.note_recent(path);
        } else {
            self.push_undo();
            if max_end > self.end_beat {
                self.end_beat = max_end.ceil().min(100_000.0);
            }
        }
        let mut added = 0;
        let mut missing: Vec<String> = Vec::new();
        for track in &proj.tracks {
            let Some(media) = &track.media_path else {
                continue;
            };
            let base = std::path::Path::new(media)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| media.clone());
            let name = std::path::Path::new(&base)
                .file_stem()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| base.clone());
            let resolved = dir.join(&base);
            let source = if is_regular_file(&resolved) {
                resolved.to_string_lossy().into_owned()
            } else {
                missing.push(base.clone());
                media.clone()
            };
            let lower = base.to_lowercase();
            let kind = if lower.ends_with(".mid") || lower.ends_with(".midi") {
                "midi"
            } else if track.one_shot {
                "oneshot"
            } else {
                "loop"
            };
            let color = TRACK_COLORS[self.tracks.len() % TRACK_COLORS.len()];
            let mut t = blank_track(&name, kind, color);
            t.source = source;
            t.events = track
                .events
                .iter()
                .filter(|e| e.position_beats.is_finite() && e.length_beats.is_finite())
                .map(|e| {
                    Event::new(
                        (e.position_beats as f32).clamp(0.0, 100_000.0),
                        (e.length_beats as f32).clamp(0.0625, 100_000.0),
                    )
                })
                .collect();
            t.detected_bpm = track
                .source_tempo_bpm
                .filter(|b| b.is_finite() && *b > 0.0)
                .map(|b| b.clamp(20.0, 400.0));
            t.root_note = track.root_note.map(|n| n.min(127));
            if kind == "midi" {
                t.midi_channel = 0;
                let role = if lower.contains("drum") {
                    "drum"
                } else if lower.contains("bass") {
                    "bass"
                } else if lower.contains("piano") {
                    "piano"
                } else {
                    ""
                };
                if let Some(font) = dls_files
                    .iter()
                    .find(|f| {
                        let fname = f
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .to_lowercase();
                        !role.is_empty() && fname.contains(role)
                    })
                    .or_else(|| {
                        if dls_files.len() == 1 {
                            dls_files.first()
                        } else {
                            None
                        }
                    })
                {
                    t.soundfont = font.to_string_lossy().into_owned();
                }
            }
            self.tracks.push(t);
            added += 1;
        }
        if replace {
            // Imported project is unsaved until Ctrl+S writes the JSON.
            self.saved_snapshot = "{}".into();
        }
        self.status = format!(
            "Imported {added} tracks at {:.1} BPM {}/{} ({} beats{})",
            proj.tempo_bpm,
            proj.time_sig_num,
            proj.time_sig_den,
            self.end_beat as i64,
            if missing.is_empty() {
                String::new()
            } else {
                format!("; missing media: {}", missing.join(", "))
            }
        );
        if !missing.is_empty() {
            self.error_dialog = Some(format!(
                "Imported, but these media files were not found next to the project and will be silent:\n{}",
                missing.join("\n")
            ));
        }
    }
}

/// Linear interpolation over sorted envelope points; holds ends.
#[allow(dead_code)]
fn env_at_smooth(points: &[EnvPoint], beat: f32, default: f32) -> f32 {
    // Smooth (cosine) fade shape between points, ignoring per-point
    // curves (surround keyframe smoothness blends toward this).
    env_at_shaped(points, beat, default, Some("smooth"))
}

/// Envelope value at `beat`; each segment follows the fade curve
/// stored on its starting point. Holds the end values.
fn env_at(points: &[EnvPoint], beat: f32, default: f32) -> f32 {
    env_at_shaped(points, beat, default, None)
}

fn env_at_shaped(points: &[EnvPoint], beat: f32, default: f32, force_curve: Option<&str>) -> f32 {
    if points.is_empty() {
        return default;
    }
    if beat <= points[0].0 {
        return points[0].1;
    }
    for w in points.windows(2) {
        if beat <= w[1].0 {
            let span = (w[1].0 - w[0].0).max(1e-6);
            let t = ((beat - w[0].0) / span).clamp(0.0, 1.0);
            let curve = force_curve.unwrap_or(&w[0].2);
            return w[0].1 + (w[1].1 - w[0].1) * env_shape(t, curve);
        }
    }
    points[points.len() - 1].1
}

/// Per-channel peak buckets (left, right) for waveform views.
fn stereo_peaks(wav: &Wav, buckets: usize) -> (Vec<f32>, Vec<f32>) {
    let ch = wav.channels.max(1) as usize;
    let frames = wav.frames().max(1);
    let mut left = vec![0.0f32; buckets];
    let mut right = vec![0.0f32; buckets];
    for b in 0..buckets {
        let start = b * frames / buckets.max(1);
        let end = ((b + 1) * frames / buckets.max(1))
            .max(start + 1)
            .min(frames);
        for f in start..end {
            left[b] = left[b].max(wav.samples[f * ch].abs());
            let r = if ch > 1 {
                wav.samples[f * ch + 1].abs()
            } else {
                wav.samples[f * ch].abs()
            };
            right[b] = right[b].max(r);
        }
    }
    (left, right)
}

/// Write beat-map loop metadata back into a WAV file (the wizard's
/// "save with file" option). Only plain WAV sources are rewritten;
/// anything else is reported, never silently converted.
fn write_loop_metadata(
    source: &str,
    result: &gui_parity::BeatMapResult,
    meter_den: u32,
) -> Result<(), String> {
    if !source.to_lowercase().ends_with(".wav") {
        return Err("source is not a WAV file".into());
    }
    let bytes = std::fs::read(source).map_err(|e| e.to_string())?;
    let mut wav = read_wav(&bytes).map_err(|e| e.to_string())?;
    let root_note = wav.loop_meta.as_ref().and_then(|m| m.meta.root_note);
    wav.loop_meta = Some(alkali_audiofile::LoopChunk::new(alkali_core::LoopMeta {
        track_type: alkali_core::TrackType::BeatMapped,
        root_note,
        beats: result.total_beats.round().max(1.0),
        meter_num: result.beats_per_measure.min(255) as u8,
        meter_den: meter_den.min(255) as u8,
        tempo: result.tempo_bpm,
    }));
    std::fs::write(source, write_wav(&wav)).map_err(|e| e.to_string())
}

/// Free memory in MiB (Linux `/proc/meminfo`, Windows `GlobalMemoryStatusEx`).
fn free_memory_mb() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        return std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|s| {
                s.lines()
                    .find(|l| l.starts_with("MemAvailable:"))
                    .and_then(|l| l.split_whitespace().nth(1))
                    .and_then(|v| v.parse::<u64>().ok())
            })
            .map(|kb| kb / 1024);
    }
    #[cfg(windows)]
    {
        #[repr(C)]
        struct MemoryStatusEx {
            length: u32,
            memory_load: u32,
            total_phys: u64,
            avail_phys: u64,
            total_page_file: u64,
            avail_page_file: u64,
            total_virtual: u64,
            avail_virtual: u64,
            avail_extended_virtual: u64,
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GlobalMemoryStatusEx(buffer: *mut MemoryStatusEx) -> i32;
        }
        let mut status = MemoryStatusEx {
            length: std::mem::size_of::<MemoryStatusEx>() as u32,
            memory_load: 0,
            total_phys: 0,
            avail_phys: 0,
            total_page_file: 0,
            avail_page_file: 0,
            total_virtual: 0,
            avail_virtual: 0,
            avail_extended_virtual: 0,
        };
        let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
        return (ok != 0).then_some(status.avail_phys / (1024 * 1024));
    }
    #[allow(unreachable_code)]
    None
}

/// Free space on the filesystem holding `folder`, in MiB.
fn free_disk_mb(folder: &str) -> Option<u64> {
    let folder = if folder.trim().is_empty() {
        "."
    } else {
        folder
    };
    #[cfg(unix)]
    {
        let output = std::process::Command::new("df")
            .args(["-kP", folder])
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&output.stdout);
        let line = text.lines().nth(1)?;
        let fields: Vec<&str> = line.split_whitespace().collect();
        return fields
            .get(3)
            .and_then(|v| v.parse::<u64>().ok())
            .map(|kb| kb / 1024);
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        extern "system" {
            #[allow(non_snake_case)]
            fn GetDiskFreeSpaceExW(
                directory: *const u16,
                free_bytes_available: *mut u64,
                total_bytes: *mut u64,
                total_free_bytes: *mut u64,
            ) -> i32;
        }
        let path: Vec<u16> = std::ffi::OsStr::new(folder)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut available = 0u64;
        let mut total = 0u64;
        let mut total_free = 0u64;
        let ok = unsafe {
            GetDiskFreeSpaceExW(path.as_ptr(), &mut available, &mut total, &mut total_free)
        };
        return (ok != 0).then_some(available / (1024 * 1024));
    }
    #[allow(unreachable_code)]
    None
}

/// Free space on the filesystem holding `folder`, formatted for dialogs.
fn free_space_string(folder: &str) -> String {
    free_disk_mb(folder)
        .map(|mb| format!("{:.1} GB free", mb as f64 / 1024.0))
        .unwrap_or_default()
}

fn load_source(source: &str) -> Option<Wav> {
    load_source_result(source).ok()
}

/// [`load_source`] with the failure reason, so Add to Project can
/// tell the user a file was rejected by the decoded-size cap
/// instead of a bare "cannot load". (The old fallback re-read
/// the whole file and retried native WAV after any failure,
/// including the cap; `try_decode_audio_file` already tries
/// native WAV first, so it only wasted the read.)
fn load_source_result(source: &str) -> Result<Wav, String> {
    match source {
        "chords" => Ok(chords()),
        "drums" => Ok(drums()),
        "bass" => Ok(bass()),
        path => {
            // Never open FIFOs/devices/directories (blocks or
            // worse); a missing file also short-circuits here.
            if !is_regular_file(std::path::Path::new(path)) {
                return Err(format!("cannot load {path}"));
            }
            alkali_audiofile::try_decode_audio_file(std::path::Path::new(path)).map_err(|e| match e
            {
                alkali_audiofile::DecodeError::TooLarge => {
                    format!("cannot load {path}: {e}")
                }
                alkali_audiofile::DecodeError::Unsupported => {
                    format!("cannot load {path}")
                }
            })
        }
    }
}

/// Beat mapping: taktus onset/tempo/beat analysis (Apache-2.0, pure Rust).
fn beat_map(wav: &Wav) -> Option<(f64, f32, Vec<f32>)> {
    let ch = wav.channels.max(1) as usize;
    let mut ear = taktus::Ear::new(wav.sample_rate);
    let mut onsets = Vec::new();
    for frame in wav.samples.chunks(ch) {
        let mono = frame.iter().sum::<f32>() / ch as f32;
        if let Some(o) = ear.hear(mono) {
            onsets.push(o);
        }
    }
    let beat = taktus::tempo_of(&onsets)?;
    let beats: Vec<f32> = taktus::beats_of(&onsets, beat.period)
        .iter()
        .map(|b| *b as f32)
        .collect();
    Some((beat.bpm(), beat.sure as f32, beats))
}

fn describe(wav: &Wav) -> String {
    // Reference info line, e.g. "Audio: Loop, 4 beats at 127.9 BPM,
    // Root note: None, 44,100 Hz, 16 Bit, Stereo, Uncompressed".
    let rate = {
        let s = wav.sample_rate.to_string();
        let mut out = String::new();
        for (i, c) in s.chars().enumerate() {
            if i > 0 && (s.len() - i).is_multiple_of(3) {
                out.push(',');
            }
            out.push(c);
        }
        out
    };
    let channels = match wav.channels {
        1 => "Mono",
        2 => "Stereo",
        _ => "Multichannel",
    };
    match &wav.loop_meta {
        Some(a) => {
            let kind = match a.meta.track_type {
                alkali_core::TrackType::Loop => "Loop",
                alkali_core::TrackType::OneShot => "One-shot",
                alkali_core::TrackType::BeatMapped => "Beatmapped",
                alkali_core::TrackType::Midi => "MIDI",
                alkali_core::TrackType::Bus => "Bus",
                alkali_core::TrackType::Video => "Video",
            };
            let root = a
                .meta
                .root_note
                .map(|n| {
                    let names = [
                        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
                    ];
                    format!("{}{}", names[(n % 12) as usize], n / 12 - 1)
                })
                .unwrap_or_else(|| "None".into());
            format!(
                "Audio: {kind}, {:.0} beats at {:.1} BPM, Root note: {root}, {rate} Hz, 16 Bit, {channels}, Uncompressed",
                a.meta.beats, a.meta.tempo
            )
        }
        None => format!(
            "Audio: {:.2} seconds, {rate} Hz, 16 Bit, {channels}, Uncompressed",
            wav.duration_seconds()
        ),
    }
}

/// Peak-normalisation gain to hit -0.3 dBFS.
fn peak_normalise_gain(peak_dbfs: f32) -> f32 {
    10f32.powf((-0.3 - peak_dbfs) / 20.0)
}

/// Apply peak normalisation in place; returns (original peak dBFS, gain).
fn normalise_peak(samples: &mut [f32]) -> (f32, f32) {
    let peak = alkali_audiofile::peak_dbfs(samples);
    let gain = peak_normalise_gain(peak);
    for s in samples {
        *s *= gain;
    }
    (peak, gain)
}

/// LUFS-normalisation gain to hit -14 LUFS, capped at +12 dB.
fn lufs_normalise_gain(lufs: f32) -> f32 {
    10f32.powf((-14.0 - lufs) / 20.0).min(4.0)
}

/// Apply -14 LUFS normalisation with [-0.99, 0.99] clamping in place;
/// returns (original LUFS, gain).
fn normalise_lufs(samples: &mut [f32]) -> (f32, f32) {
    let lufs = alkali_audiofile::loudness_lufs_approx(samples);
    let gain = lufs_normalise_gain(lufs);
    for s in samples {
        *s = (*s * gain).clamp(-0.99, 0.99);
    }
    (lufs, gain)
}

fn safe_stem_filename(index: usize, name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect();
    format!("{index:02}-{safe}.wav")
}

fn frozen_track_filename(index: usize) -> String {
    format!("alkali-frozen-{index}.wav")
}

fn freeze_track(track: &mut Track, path: String) {
    track.source = path;
    track.kind = "oneshot".into();
    track.events = vec![Event::new(0.0, TOTAL_BEATS)];
}

fn tracks_to_musicxml(tracks: &[Track], bpm: f64) -> String {
    let score_tracks: Vec<alkali_midi::ScoreTrack> = tracks
        .iter()
        .map(|tr| {
            (
                tr.name.clone(),
                tr.step_notes
                    .iter()
                    .map(|n| (n.beat, n.length, n.pitch))
                    .collect(),
            )
        })
        .collect();
    alkali_midi::notes_to_musicxml(&score_tracks, bpm)
}

fn audio_to_step_notes(samples: &[f32], sample_rate: u32, bpm: f64) -> Vec<StepNote> {
    alkali_midi::audio_to_notes(samples, sample_rate, bpm)
        .into_iter()
        .map(|(beat, len, pitch)| StepNote {
            length: len.max(0.05),
            ..StepNote::new(beat, pitch)
        })
        .collect()
}

fn publish_html(bpm: f64, key_shift: f64) -> String {
    publish_html_titled("Alkali render", "", bpm, key_shift)
}

fn publish_html_titled(title: &str, author: &str, bpm: f64, key_shift: f64) -> String {
    let esc = |t: &str| {
        t.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    let byline = if author.trim().is_empty() {
        String::new()
    } else {
        format!("<p>by {}</p>", esc(author))
    };
    format!(
        "<!doctype html><title>{0}</title><h1>{0}</h1>{byline}<p>{bpm:.0} BPM, key {key_shift:+.0}</p><audio controls src=\"alkali-publish.wav\"></audio>",
        esc(title)
    )
}

/// True when `path` exists and is a regular file (symlinks to a
/// regular file count; FIFOs/devices/sockets/directories and
/// symlink loops do not). Opening a FIFO named `x.wav` blocks
/// forever, so every GUI file read goes through this check.
fn is_regular_file(path: &std::path::Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file())
}

/// Read a regular file with a size cap; `None` for non-regular
/// files, missing files, and files over `max_bytes`.
fn read_regular_capped(path: &std::path::Path, max_bytes: u64) -> Option<Vec<u8>> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > max_bytes {
        return None;
    }
    use std::io::Read as _;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(max_bytes + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= max_bytes).then_some(bytes)
}

/// One Explorer directory scan: (readable, subdirs, media files,
/// hidden non-UTF-8 count), both lists natural-sorted. Only
/// regular files are listed as media (a directory/FIFO/socket
/// named `x.wav` is not playable and opening a FIFO hangs),
/// symlink loops/broken links are skipped via metadata failure,
/// and non-UTF-8 names are never lossy-mapped onto a different
/// real file (which Delete could then remove). They are counted
/// instead, so the Explorer can show a display-only placeholder
/// row; the count carries no path, so nothing can select, drag,
/// rename or delete through it.
fn explorer_listing(dir: &str) -> (bool, Vec<String>, Vec<String>, usize) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return (false, Vec::new(), Vec::new(), 0);
    };
    let mut dirs = Vec::new();
    let mut entries = Vec::new();
    let mut hidden_non_utf8 = 0usize;
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::metadata(&path) else {
            continue; // broken link / symlink loop / vanished
        };
        let Some(path_str) = path.to_str() else {
            // Would this have been listed with a UTF-8 name?
            // (Extension check on the lossy form is only used
            // for counting, never as a path.)
            let lossy = path.to_string_lossy();
            let would_list = if meta.is_dir() {
                !path
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with('.'))
            } else {
                meta.is_file() && is_explorer_media(&lossy)
            };
            if would_list {
                hidden_non_utf8 += 1;
            }
            continue;
        };
        if meta.is_dir() {
            if !path
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with('.'))
            {
                dirs.push(path_str.to_string());
            }
        } else if meta.is_file() && is_explorer_media(path_str) {
            entries.push(path_str.to_string());
        }
    }
    dirs.sort_by(|a, b| natural_cmp(a, b));
    entries.sort_by(|a, b| natural_cmp(a, b));
    (true, dirs, entries, hidden_non_utf8)
}

fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (mut ai, mut bi) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (ai.peek(), bi.peek()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let mut na = String::new();
                let mut nb = String::new();
                while ai.peek().is_some_and(|c| c.is_ascii_digit()) {
                    na.push(ai.next().unwrap_or_default());
                }
                while bi.peek().is_some_and(|c| c.is_ascii_digit()) {
                    nb.push(bi.next().unwrap_or_default());
                }
                let ord = na
                    .trim_start_matches('0')
                    .len()
                    .cmp(&nb.trim_start_matches('0').len())
                    .then_with(|| na.trim_start_matches('0').cmp(nb.trim_start_matches('0')));
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
            }
            (Some(x), Some(y)) => {
                let ord = x.to_lowercase().cmp(y.to_lowercase());
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
                ai.next();
                bi.next();
            }
        }
    }
}
fn finite_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        fallback
    }
}
/// Clamp/repair numbers from a hand-edited or corrupt project file so
/// load/render can never panic or divide by zero.
fn sanitize_project(p: &mut Project) {
    if !p.bpm.is_finite() || p.bpm <= 0.0 {
        p.bpm = 120.0;
    }
    p.bpm = p.bpm.clamp(20.0, 400.0);
    p.key_shift = if p.key_shift.is_finite() {
        p.key_shift.clamp(-48.0, 48.0)
    } else {
        0.0
    };
    p.end_beat = finite_or(p.end_beat, TOTAL_BEATS).clamp(1.0, 100_000.0);
    p.key_root = p.key_root.rem_euclid(12);
    p.time_sig_num = p.time_sig_num.clamp(1, 99);
    if ![1, 2, 4, 8, 16, 32].contains(&p.time_sig_den) {
        p.time_sig_den = 4;
    }
    p.grid_snap = finite_or(p.grid_snap, 1.0).clamp(0.0625, 64.0);
    p.loop_region.0 = finite_or(p.loop_region.0, 0.0).clamp(0.0, p.end_beat);
    p.loop_region.1 = finite_or(p.loop_region.1, p.end_beat)
        .clamp(p.loop_region.0, p.end_beat.max(p.loop_region.0));
    if p.loop_region.1 <= p.loop_region.0 {
        p.loop_region = (0.0, p.end_beat);
    }
    for list in [
        &mut p.markers,
        &mut p.time_markers,
        &mut p.command_markers,
        &mut p.cd_markers,
    ] {
        list.retain(|b| b.is_finite());
        for b in list.iter_mut() {
            *b = b.clamp(0.0, p.end_beat);
        }
        list.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    }
    p.tempo_markers
        .retain(|(b, bpm)| b.is_finite() && bpm.is_finite() && *bpm > 0.0);
    for (beat, bpm) in &mut p.tempo_markers {
        *beat = beat.clamp(0.0, p.end_beat);
        *bpm = bpm.clamp(20.0, 400.0);
    }
    p.tempo_markers
        .sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    for list in [&mut p.marker_names, &mut p.region_names] {
        list.retain(|(b, _)| b.is_finite());
        for (b, _) in list.iter_mut() {
            *b = b.clamp(0.0, p.end_beat);
        }
    }
    for gain in &mut p.vca_gains {
        *gain = finite_or(*gain, 1.0).clamp(0.0, 4.0);
    }
    for points in [&mut p.tempo_env, &mut p.key_env] {
        points.retain(|pt| pt.0.is_finite() && pt.1.is_finite());
        points.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    }
    p.master_volume = finite_or(p.master_volume, 1.0).clamp(0.0, 4.0);
    p.preview_volume = finite_or(p.preview_volume, 0.5).clamp(0.0, 4.0);
    for track in &mut p.tracks {
        track.volume = finite_or(track.volume, 0.5).clamp(0.0, 4.0);
        track.loop_beats = finite_or(track.loop_beats, 8.0).clamp(0.0625, 100_000.0);
        track.clip_gain = finite_or(track.clip_gain, 1.0).clamp(0.0, 16.0);
        track.bus_send = finite_or(track.bus_send, 0.0).clamp(0.0, 4.0);
        for ev in &mut track.events {
            ev.start = finite_or(ev.start, 0.0).clamp(0.0, p.end_beat);
            ev.length = finite_or(ev.length, 1.0).clamp(0.0625, p.end_beat.max(1.0));
            ev.source_start = finite_or(ev.source_start, 0.0).clamp(0.0, 100_000.0);
            ev.fade_in = finite_or(ev.fade_in, 0.0).clamp(0.0, 100_000.0);
            ev.fade_out = finite_or(ev.fade_out, 0.0).clamp(0.0, 100_000.0);
        }
        // Envelope beats AND values clamped to each lane's range:
        // a crafted vol_env value of 1e30 otherwise explodes the
        // render, and a NaN pan point sticks the mixer balance.
        for (points, lo, hi) in [
            (&mut track.vol_env, 0.0, 1.5),
            (&mut track.pan_env, -1.0, 1.0),
            (&mut track.auto_env, 0.0, 1.0),
            (&mut track.surround_env, -1.0, 1.0),
            (&mut track.surround_y_env, -1.0, 1.0),
            (&mut track.lfe_env, 0.0, 1.5),
        ] {
            points.retain(|pt| pt.0.is_finite() && pt.1.is_finite());
            for pt in points.iter_mut() {
                pt.0 = pt.0.clamp(0.0, p.end_beat);
                pt.1 = pt.1.clamp(lo, hi);
            }
            points.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        }
        track
            .step_notes
            .retain(|n| n.beat.is_finite() && n.length.is_finite());
        for note in &mut track.step_notes {
            note.channel = note.channel.min(15);
            note.off_velocity = note.off_velocity.min(127);
            note.velocity = note.velocity.clamp(1, 127);
            note.pitch = note.pitch.min(127);
            note.length = note.length.max(0.05);
            note.beat = note.beat.max(0.0);
        }
        for (_, slices) in &mut track.chopper_slices_by_source {
            *slices = gui_ext::normalized_chopper_slices(slices);
        }
        // Everything else numeric that reaches render/mixer/UI.
        track.fx_cutoff = finite_or(track.fx_cutoff, 18_000.0).clamp(20.0, 24_000.0);
        for (v, hi) in [
            (&mut track.fx_delay_mix, 1.0),
            (&mut track.fx_reverb_mix, 1.0),
            (&mut track.fx_chorus, 1.0),
            (&mut track.fx_flange, 1.0),
            (&mut track.fx_drive, 1.0),
            (&mut track.fx_phaser, 1.0),
            (&mut track.fx_ring, 1.0),
            (&mut track.fx_autopan, 1.0),
            (&mut track.fx_conv, 1.0),
        ] {
            *v = finite_or(*v, 0.0).clamp(0.0, hi);
        }
        for v in [&mut track.eq_low, &mut track.eq_mid, &mut track.eq_high] {
            *v = finite_or(*v, 0.0).clamp(-24.0, 24.0);
        }
        track.pitch_shift = finite_or(track.pitch_shift, 0.0).clamp(-48.0, 48.0);
        track.surround_x = finite_or(track.surround_x, 0.0).clamp(-1.0, 1.0);
        track.surround_y = finite_or(track.surround_y, 0.0).clamp(-1.0, 1.0);
        track.surround_center = finite_or(track.surround_center, 0.7).clamp(0.0, 1.0);
        track.surround_smoothness = finite_or(track.surround_smoothness, 1.0).clamp(0.0, 1.0);
        track.lfe_gain = finite_or(track.lfe_gain, 0.8).clamp(0.0, 1.5);
        track.row_height = if track.row_height.is_finite() {
            track.row_height.clamp(0.0, 512.0)
        } else {
            0.0
        };
        track.detected_bpm = track
            .detected_bpm
            .filter(|b| b.is_finite() && *b > 0.0)
            .map(|b| b.clamp(20.0, 400.0));
        track.beat_map.retain(|b| b.is_finite());
        for b in &mut track.beat_map {
            *b = b.clamp(0.0, 1_000_000.0);
        }
        track.root_note = track.root_note.map(|n| n.min(127));
        track.midi_channel = track.midi_channel.clamp(-1, 15);
        track.vca_group = track.vca_group.min(3);
        track.synth_program = track.synth_program.min(127);
        track.synth_bank_msb = track.synth_bank_msb.min(127);
        track.synth_bank_lsb = track.synth_bank_lsb.min(127);
        track.param_values.retain(|(_, v)| v.is_finite());
        track.param_values.truncate(4096);
        if track.plugin_state_b64.len() > 24 * 1024 * 1024 {
            track.plugin_state_b64.clear();
        }
        track.cc_events.retain(|(b, ..)| b.is_finite());
        for (b, cc, val, ch) in &mut track.cc_events {
            *b = b.clamp(0.0, p.end_beat);
            *cc = (*cc).min(127);
            *val = (*val).min(127);
            *ch = (*ch).min(15);
        }
        track.bend_events.retain(|(b, ..)| b.is_finite());
        for (b, val, ch) in &mut track.bend_events {
            *b = b.clamp(0.0, p.end_beat);
            *val = (*val).min(16_383);
            *ch = (*ch).min(15);
        }
        // Playlists were never sanitised: active_playlist =
        // usize::MAX overflowed on "Next playlist", and playlist
        // events bypassed every event clamp above.
        for playlist in &mut track.playlists {
            for ev in playlist.iter_mut() {
                ev.start = finite_or(ev.start, 0.0).clamp(0.0, p.end_beat);
                ev.length = finite_or(ev.length, 1.0).clamp(0.0625, p.end_beat.max(1.0));
                ev.source_start = finite_or(ev.source_start, 0.0).clamp(0.0, 100_000.0);
                ev.fade_in = finite_or(ev.fade_in, 0.0).clamp(0.0, 100_000.0);
                ev.fade_out = finite_or(ev.fade_out, 0.0).clamp(0.0, 100_000.0);
            }
        }
        if track.active_playlist >= track.playlists.len() {
            track.active_playlist = 0;
        }
        for note in &mut track.step_notes {
            note.beat = note.beat.clamp(0.0, p.end_beat);
            note.length = note.length.clamp(0.05, p.end_beat.max(1.0));
        }
    }
    // Bus/sidechain targets: usage sites bounds-check, and a
    // target past the current track count may become valid when
    // bus tracks are added, so preserve it; only absurd values
    // (negative other than -1, huge) reset.
    for track in &mut p.tracks {
        for idx in [&mut track.bus_target, &mut track.sidechain_from] {
            if *idx < -1 || *idx > 100_000 {
                *idx = -1;
            }
        }
    }
}
fn atomic_write(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write as _;
    // Symlinks are written through (rename would replace the
    // link itself), matching the CLI's write_atomic.
    if std::fs::symlink_metadata(path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        return std::fs::write(path, bytes).map_err(|e| e.to_string());
    }
    // create_new with a unique suffix: the old predictable tmp
    // name let a pre-planted symlink redirect the write.
    let mut last_err = String::new();
    for attempt in 0..100 {
        let tmp = path.with_extension(format!("tmp-{}-{attempt}", std::process::id()));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(mut file) => {
                let result = file
                    .write_all(bytes)
                    .and_then(|()| file.sync_all())
                    .and_then(|()| std::fs::rename(&tmp, path));
                if result.is_err() {
                    let _ = std::fs::remove_file(&tmp);
                }
                return match result {
                    Ok(()) => Ok(()),
                    // Only a permission failure (read-only dir)
                    // may fall back; e.g. disk-full must not
                    // truncate the existing file via direct write.
                    Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                        direct_write_fallback(path, bytes, e.to_string())
                    }
                    Err(e) => Err(e.to_string()),
                };
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                last_err = e.to_string();
                continue;
            }
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                return direct_write_fallback(path, bytes, e.to_string())
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    direct_write_fallback(
        path,
        bytes,
        format!("could not create temp file: {last_err}"),
    )
}

/// Read-only-directory fallback: the temp file cannot be created
/// (or renamed) in a directory the user cannot write, but an
/// existing writable file there can still be overwritten in
/// place. Only for existing files — never creates a new file
/// the atomic path could not, and the original error is kept
/// when the direct write fails too.
fn direct_write_fallback(
    path: &std::path::Path,
    bytes: &[u8],
    original_err: String,
) -> Result<(), String> {
    if path.exists() && std::fs::write(path, bytes).is_ok() {
        Ok(())
    } else {
        Err(original_err)
    }
}
#[derive(Debug, Default)]
struct PackReport {
    files: usize,
    missing: Vec<String>,
    renamed: Vec<String>,
}
impl PackReport {
    fn summary(&self, path: &std::path::Path) -> String {
        let mut s = format!("Packed {} ({} files)", path.display(), self.files);
        if !self.missing.is_empty() {
            s += &format!("; {} missing media skipped", self.missing.len());
        }
        if !self.renamed.is_empty() {
            s += &format!("; renamed collisions: {}", self.renamed.join(", "));
        }
        s
    }
}
fn pack_project_zip(
    path: &std::path::Path,
    snapshot: &str,
    tracks: &[Track],
) -> Result<PackReport, String> {
    use std::io::Write;
    // Collect media first so collisions get unique names and the
    // packed project.json can point at the renamed files.
    let mut used: std::collections::HashSet<String> = Default::default();
    let mut entries: Vec<(String, String)> = Vec::new(); // (source, zip name)
    let mut report = PackReport::default();
    let mut renames: Vec<(String, String)> = Vec::new();
    let mut consider = |source: &str,
                        report: &mut PackReport,
                        entries: &mut Vec<(String, String)>,
                        renames: &mut Vec<(String, String)>| {
        if source.is_empty() || entries.iter().any(|(src, _)| src == source) {
            return;
        }
        if !is_regular_file(std::path::Path::new(source)) {
            // Built-in loop names (chords/drums/bass) are not files.
            if source.contains('/') || source.contains('\\') || source.contains('.') {
                report.missing.push(source.to_string());
            }
            return;
        }
        let base = std::path::Path::new(source)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "media".into());
        let mut name = base.clone();
        if used.contains(&name.to_lowercase()) {
            let (stem, ext) = match base.rsplit_once('.') {
                Some((stem, ext)) => (stem.to_string(), format!(".{ext}")),
                None => (base.clone(), String::new()),
            };
            let mut n = 2;
            loop {
                name = format!("{stem}-{n}{ext}");
                if !used.contains(&name.to_lowercase()) {
                    break;
                }
                n += 1;
            }
            report.renamed.push(format!("{base} -> {name}"));
            renames.push((source.to_string(), name.clone()));
        }
        used.insert(name.to_lowercase());
        entries.push((source.to_string(), name));
    };
    for track in tracks {
        consider(&track.source, &mut report, &mut entries, &mut renames);
        consider(&track.soundfont, &mut report, &mut entries, &mut renames);
        for take in &track.takes {
            consider(take, &mut report, &mut entries, &mut renames);
        }
    }
    // Rewrite renamed paths in the packed JSON to media/<new name>
    // (unpack rewrites basenames, so keep the basename in sync).
    let mut json = snapshot.to_string();
    if !renames.is_empty() {
        if let Ok(mut value) = serde_json::from_str::<serde_json::Value>(&json) {
            if let Some(tracks_json) = value.get_mut("tracks").and_then(|t| t.as_array_mut()) {
                for track in tracks_json {
                    for key in ["source", "soundfont"] {
                        if let Some(src) =
                            track.get(key).and_then(|v| v.as_str()).map(str::to_string)
                        {
                            if let Some((_, new_name)) = renames.iter().find(|(old, _)| *old == src)
                            {
                                track[key] = serde_json::Value::String(new_name.clone());
                            }
                        }
                    }
                    if let Some(takes) = track.get_mut("takes").and_then(|t| t.as_array_mut()) {
                        for take in takes {
                            if let Some(src) = take.as_str().map(str::to_string) {
                                if let Some((_, new_name)) =
                                    renames.iter().find(|(old, _)| *old == src)
                                {
                                    *take = serde_json::Value::String(new_name.clone());
                                }
                            }
                        }
                    }
                }
            }
            json = serde_json::to_string(&value).unwrap_or(json);
        }
    }
    let tmp = path.with_extension(format!("zip.tmp-{}", std::process::id()));
    let write_result = (|| -> Result<usize, String> {
        let file = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
        let mut zip = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zip.start_file("project.json", opts)
            .map_err(|e| e.to_string())?;
        zip.write_all(json.as_bytes()).map_err(|e| e.to_string())?;
        let mut count = 1;
        for (source, name) in &entries {
            zip.start_file(format!("media/{name}"), opts)
                .map_err(|e| e.to_string())?;
            // Streamed: whole-file read of a multi-GB take OOMed.
            let mut file = std::fs::File::open(source).map_err(|e| e.to_string())?;
            std::io::copy(&mut file, &mut zip).map_err(|e| e.to_string())?;
            count += 1;
        }
        zip.finish().map_err(|e| e.to_string())?;
        Ok(count)
    })();
    match write_result {
        Ok(count) => {
            std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
            report.files = count;
            Ok(report)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// BPM in force at `beat`: last marker at or before it, else project BPM.
fn bpm_at_beat(markers: &[(f32, f64)], project_bpm: f64, beat: f32) -> f64 {
    let mut bpm = project_bpm.max(1.0);
    for &(b, m) in markers {
        if b <= beat {
            bpm = m.clamp(20.0, 400.0);
        }
    }
    bpm
}

/// Seconds from beat 0 to `beat`, integrating piecewise-constant marker BPMs.
fn beat_to_seconds(markers: &[(f32, f64)], project_bpm: f64, beat: f32) -> f64 {
    let mut secs = 0.0;
    let mut prev_beat = 0.0f32;
    let mut bpm = project_bpm.max(1.0);
    for &(b, m) in markers {
        if b >= beat {
            break;
        }
        if b > prev_beat {
            secs += (b - prev_beat) as f64 * 60.0 / bpm;
            prev_beat = b;
        }
        bpm = m.clamp(20.0, 400.0);
    }
    secs + (beat - prev_beat).max(0.0) as f64 * 60.0 / bpm
}

/// Inverse of `beat_to_seconds`.
fn seconds_to_beat(markers: &[(f32, f64)], project_bpm: f64, secs: f64) -> f32 {
    let mut remaining = secs.max(0.0);
    let mut prev_beat = 0.0f32;
    let mut bpm = project_bpm.max(1.0);
    for &(b, m) in markers {
        if b > prev_beat {
            let span = (b - prev_beat) as f64 * 60.0 / bpm;
            if remaining < span {
                return prev_beat + (remaining * bpm / 60.0) as f32;
            }
            remaining -= span;
            prev_beat = b;
        }
        bpm = m.clamp(20.0, 400.0);
    }
    prev_beat + (remaining * bpm / 60.0) as f32
}

/// Time-warp a stereo mix rendered at project BPM so marker BPMs drive
/// timing. Output length changes with the integrated tempo.
fn warp_tempo_markers(
    mix: &[f32],
    markers: &[(f32, f64)],
    project_bpm: f64,
    total_beats: f32,
) -> Vec<f32> {
    if markers.is_empty() {
        return mix.to_vec();
    }
    let src_frames = mix.len() / 2;
    let out_frames = (beat_to_seconds(markers, project_bpm, total_beats) * SR as f64) as usize;
    let mut out = vec![0.0f32; out_frames * 2];
    for f in 0..out_frames {
        let beat = seconds_to_beat(markers, project_bpm, f as f64 / SR as f64);
        let src = beat as f64 * 60.0 / project_bpm.max(1.0) * SR as f64;
        let si = src as usize;
        if si + 1 < src_frames {
            let frac = (src - si as f64) as f32;
            for ch in 0..2 {
                out[f * 2 + ch] = mix[si * 2 + ch] * (1.0 - frac) + mix[(si + 1) * 2 + ch] * frac;
            }
        }
    }
    out
}

fn is_video_path(path: &str) -> bool {
    let l = path.to_lowercase();
    [".mp4", ".mov", ".mkv", ".webm", ".avi"]
        .iter()
        .any(|e| l.ends_with(e))
}

/// Parse a binary PPM (P6, maxval 255) as written by ffmpeg.
fn parse_ppm(bytes: &[u8]) -> Option<egui::ColorImage> {
    let mut parts = bytes.splitn(4, |b| b.is_ascii_whitespace());
    if parts.next()? != b"P6" {
        return None;
    }
    let w: usize = std::str::from_utf8(parts.next()?).ok()?.parse().ok()?;
    let h: usize = std::str::from_utf8(parts.next()?).ok()?.parse().ok()?;
    let rest = parts.next()?;
    // rest starts with maxval then one whitespace byte then pixels.
    let nl = rest.iter().position(|b| b.is_ascii_whitespace())?;
    if &rest[..nl] != b"255" {
        return None;
    }
    let pixels = &rest[nl + 1..];
    if pixels.len() < w * h * 3 {
        return None;
    }
    Some(egui::ColorImage::from_rgb([w, h], &pixels[..w * h * 3]))
}

/// Extract up to 8 thumbnail frames with ffmpeg; empty if unavailable.
fn extract_video_thumbs(ctx: &egui::Context, path: &str) -> Vec<egui::TextureHandle> {
    let dir = std::env::temp_dir().join(format!("alkali-thumbs-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let pattern = dir.join("thumb%02d.ppm");
    let ok = std::process::Command::new("ffmpeg")
        .args([
            "-y",
            "-v",
            "error",
            "-i",
            path,
            "-vf",
            "fps=1/4,scale=128:72",
        ])
        .args(["-frames:v", "8"])
        .arg(&pattern)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !ok {
        return Vec::new();
    }
    let mut thumbs = Vec::new();
    for i in 1..=8 {
        let file = dir.join(format!("thumb{i:02}.ppm"));
        if let Some(img) = std::fs::read(&file).ok().and_then(|b| parse_ppm(&b)) {
            thumbs.push(ctx.load_texture(
                format!("video-thumb-{path}-{i}"),
                img,
                egui::TextureOptions::LINEAR,
            ));
        }
        let _ = std::fs::remove_file(&file);
    }
    thumbs
}

fn find_rip_tool(check: impl Fn(&str) -> bool) -> Option<&'static str> {
    ["cd-paranoia", "cdparanoia"]
        .into_iter()
        .find(|tool| check(tool))
}

/// Cue sheet for CD track markers (beats -> mm:ss:ff at 75 fps).
fn cue_sheet(
    markers: &[(f32, f64)],
    cd_markers: &[f32],
    project_bpm: f64,
    bin_file: &str,
) -> String {
    let mut beats: Vec<f32> = cd_markers.to_vec();
    beats.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    if beats.first().is_none_or(|b| *b > 0.0) {
        beats.insert(0, 0.0);
    }
    let mut out = format!("FILE \"{bin_file}\" BINARY\n");
    for (i, beat) in beats.iter().enumerate() {
        let secs = beat_to_seconds(markers, project_bpm, *beat);
        let frames = (secs * 75.0).round() as u64;
        out += &format!(
            "  TRACK {:02} AUDIO\n    INDEX 01 {:02}:{:02}:{:02}\n",
            i + 1,
            frames / (75 * 60),
            (frames / 75) % 60,
            frames % 75
        );
    }
    out
}

fn find_cd_tool(check: impl Fn(&str) -> bool) -> Option<&'static str> {
    ["wodim", "cdrecord", "cdrdao", "xorriso"]
        .into_iter()
        .find(|tool| check(tool))
}

fn beats_duration_seconds(beats: f64, bpm: f64) -> f32 {
    (beats * 60.0 / bpm) as f32
}

fn select_loop_region(selection: &mut Option<(f32, f32)>, loop_region: (f32, f32)) -> String {
    *selection = Some(loop_region);
    format!(
        "Time selection {:.0}-{:.0} beats",
        loop_region.0, loop_region.1
    )
}

fn midi_sync_status(kind: &str, result: Result<String, String>) -> String {
    match result {
        Ok(name) => format!("Sending {kind} to {name}"),
        Err(e) => format!("{kind}: {e}"),
    }
}

// ---------- classic light theme + menu/toolbar/transport/dock ----------
fn fmt_time(secs: f64) -> String {
    let secs = secs.max(0.0);
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        (secs / 3600.0) as u32,
        ((secs / 60.0) % 60.0) as u32,
        (secs % 60.0) as u32,
        (secs.fract() * 1000.0) as u32
    )
}
fn fmt_pos(beat: f32, sig_num: u32, sig_den: u32) -> String {
    let per_bar = ((sig_num * 4) / sig_den.max(1)).max(1) as f32;
    let beat = beat.max(0.0);
    format!(
        "{}.{}.{:03}",
        (beat / per_bar) as u32 + 1,
        (beat % per_bar) as u32 + 1,
        (beat.fract() * 1000.0) as u32
    )
}
fn db_label(volume: f32) -> String {
    if volume <= 0.001 {
        "-Inf".into()
    } else {
        format!("{:.1}", 20.0 * volume.log10())
    }
}
/// Header/mixer fader taper: position 0..=1 <-> -60..=+12 dB
/// (0 = -Inf), piecewise-linear in dB through the thumb positions
/// measured in the reference captures: -6 dB (the default) sits at
/// 0.32 of travel (header thumb centre x190 in a 162..246 groove;
/// Preview thumb 0.30 from the bottom) and 0 dB at 0.65 (Master
/// thumb centre 0.65 from the bottom of its groove).
fn fader_pos_to_volume(pos: f32) -> f32 {
    if pos <= 0.001 {
        0.0
    } else {
        let pos = pos.clamp(0.0, 1.0);
        let db = if pos < 0.32 {
            -60.0 + 54.0 * pos / 0.32
        } else if pos < 0.65 {
            -6.0 + 6.0 * (pos - 0.32) / 0.33
        } else {
            12.0 * (pos - 0.65) / 0.35
        };
        10f32.powf(db / 20.0)
    }
}
fn volume_to_fader_pos(volume: f32) -> f32 {
    if volume <= 0.001 {
        0.0
    } else {
        let db = (20.0 * volume.log10()).clamp(-60.0, 12.0);
        if db < -6.0 {
            0.32 * (db + 60.0) / 54.0
        } else if db < 0.0 {
            0.32 + 0.33 * (db + 6.0) / 6.0
        } else {
            0.65 + 0.35 * db / 12.0
        }
    }
}
/// Effective Preview/Master gains. Solo on either strip mutes the
/// other; mute always silences its own strip.
#[derive(Default)]
struct MixerStripAction {
    secondary: bool,
    solo_shift: Option<bool>,
    fx_clicked: bool,
}

fn strip_gains(
    preview_vol: f32,
    preview_muted: bool,
    preview_solo: bool,
    master_vol: f32,
    master_muted: bool,
    master_solo: bool,
) -> (f32, f32) {
    let preview = if preview_muted || master_solo {
        0.0
    } else {
        preview_vol
    };
    let master = if master_muted || preview_solo {
        0.0
    } else {
        master_vol
    };
    (preview, master)
}
fn menu_item(ui: &mut egui::Ui, label: &str, shortcut: &str, enabled: bool) -> bool {
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut btn = egui::Button::new(format!("      {label}")).min_size(egui::vec2(0.0, 20.0));
    if !shortcut.is_empty() {
        btn = btn.shortcut_text(shortcut);
    }
    let resp = ui.add_enabled(enabled, btn);
    if gui_theme::is_indented(&resp, enabled, false) {
        gui_theme::paint_bevel(&ui.painter_at(resp.rect), resp.rect, true);
    }
    let clicked = resp.clicked();
    if clicked {
        ui.close();
    }
    clicked
}
/// Menu item with a check/radio gutter mark (reference menus show
/// \u{2713} / \u{2022} beside the active entry).
fn menu_item_marked(
    ui: &mut egui::Ui,
    label: &str,
    shortcut: &str,
    marked: bool,
    radio: bool,
) -> bool {
    // Check/radio sits in the same 22px gutter menu_item reserves.
    let label = if marked {
        format!("{}   {label}", if radio { "\u{2022}" } else { "\u{2713}" })
    } else {
        format!("      {label}")
    };
    let mut btn = egui::Button::new(label).min_size(egui::vec2(0.0, 20.0));
    if !shortcut.is_empty() {
        btn = btn.shortcut_text(shortcut);
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    let resp = ui.add(btn);
    if gui_theme::is_indented(&resp, true, marked) {
        gui_theme::paint_bevel(&ui.painter_at(resp.rect), resp.rect, true);
    }
    let clicked = resp.clicked();
    if clicked {
        ui.close();
    }
    clicked
}
fn tool_btn(
    ui: &mut egui::Ui,
    glyph: &str,
    tooltip: &str,
    selected: bool,
    enabled: bool,
    width: f32,
) -> bool {
    // Custom-painted so the button visibly indents while the mouse
    // is down (sunken bevel + content shifted 1px), stays indented
    // while a toggle is active, and never indents when disabled.
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 22.0), egui::Sense::click());
    let indented = gui_theme::is_indented(&resp, enabled, selected);
    let pal = gui_theme::palette();
    let painter = ui.painter_at(rect);
    if indented || (enabled && resp.hovered()) {
        painter.rect_filled(
            rect,
            0.0,
            gui_theme::button_face(enabled, resp.hovered(), indented),
        );
        gui_theme::paint_bevel(&painter, rect, indented);
    }
    // Shrink long labels (Get Media / News) to fit their button.
    let mut font = egui::FontId::proportional(16.0);
    let text_w = painter
        .layout_no_wrap(glyph.to_string(), font.clone(), pal.text)
        .size()
        .x;
    if text_w > width - 4.0 && text_w > 0.0 {
        font.size = (16.0 * (width - 4.0) / text_w).max(9.0);
    }
    let offset = gui_theme::pressed_offset(enabled, resp.is_pointer_button_down_on(), selected);
    painter.text(
        rect.center() + offset,
        egui::Align2::CENTER_CENTER,
        glyph,
        font,
        if enabled { pal.text } else { pal.disabled_text },
    );
    let clicked = enabled && resp.clicked();
    resp.on_hover_text(tooltip);
    clicked
}

/// Small custom-painted header/mixer button: indents (sunken bevel
/// + 1px content shift) while held, stays indented while `active`
///   (mute/solo toggles), flat otherwise.
#[allow(clippy::too_many_arguments)]
fn indent_btn(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    rect: egui::Rect,
    id: egui::Id,
    glyph: &str,
    font_size: f32,
    col: egui::Color32,
    active: bool,
    tooltip: &str,
) -> egui::Response {
    let resp = ui
        .interact(rect, id, egui::Sense::click())
        .on_hover_text(tooltip);
    let indented = gui_theme::is_indented(&resp, true, active);
    if indented || resp.hovered() {
        painter.rect_filled(
            rect,
            0.0,
            gui_theme::button_face(true, resp.hovered(), indented),
        );
        gui_theme::paint_bevel(painter, rect, indented);
    }
    painter.text(
        rect.center() + gui_theme::pressed_offset(true, resp.is_pointer_button_down_on(), active),
        egui::Align2::CENTER_CENTER,
        glyph,
        egui::FontId::proportional(font_size),
        col,
    );
    resp
}

fn bold_font(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name("bold".into()))
}
fn sunken(painter: &egui::Painter, rect: egui::Rect, fill: egui::Color32) {
    painter.rect_filled(rect, 0.0, fill);
    let pal = gui_theme::palette();
    let dark = pal.border_dark;
    let mid = pal.border_mid;
    let light = pal.border_light;
    painter.line_segment(
        [rect.left_top(), rect.right_top()],
        egui::Stroke::new(1.0_f32, mid),
    );
    painter.line_segment(
        [rect.left_top(), rect.left_bottom()],
        egui::Stroke::new(1.0_f32, mid),
    );
    painter.line_segment(
        [
            rect.left_top() + egui::vec2(1.0, 1.0),
            rect.right_top() + egui::vec2(-1.0, 1.0),
        ],
        egui::Stroke::new(1.0_f32, dark),
    );
    painter.line_segment(
        [
            rect.left_top() + egui::vec2(1.0, 1.0),
            rect.left_bottom() + egui::vec2(1.0, -1.0),
        ],
        egui::Stroke::new(1.0_f32, dark),
    );
    painter.line_segment(
        [
            rect.left_bottom() + egui::vec2(0.0, -1.0),
            rect.right_bottom() + egui::vec2(0.0, -1.0),
        ],
        egui::Stroke::new(1.0_f32, light),
    );
    painter.line_segment(
        [
            rect.right_top() + egui::vec2(-1.0, 0.0),
            rect.right_bottom() + egui::vec2(-1.0, 0.0),
        ],
        egui::Stroke::new(1.0_f32, light),
    );
}

impl AlkaliApp {
    /// Set the theme mode and keep the compat mirrors in sync.
    /// Auto mirrors its last resolved value (gui_theme::is_dark,
    /// refreshed every frame by apply_theme), not a blanket
    /// "light" — on a dark system the Preferences checkbox and
    /// persisted `theme_light` must read dark.
    fn set_theme_mode(&mut self, mode: gui_theme::ThemeMode) {
        self.theme_mode = mode;
        self.light_theme = mode.mirror_light(Some(gui_theme::is_dark()));
        self.dialog_state.prefs.theme_light = self.light_theme;
        self.dialog_state.prefs.theme_mode = mode.as_str().into();
    }
    /// Theme change from UI: persist immediately so a restart keeps it.
    fn set_theme_mode_persisted(&mut self, mode: gui_theme::ThemeMode) {
        self.set_theme_mode(mode);
        self.ext.prefs = self.dialog_state.prefs.clone();
        self.ext.persist();
    }

    /// Called every frame (cheap: one atomic store + Visuals/style
    /// rebuild, as before). Resolves Auto against the OS theme and
    /// publishes the result via gui_theme::set_dark so palette() /
    /// remap() in this file and the sibling modules agree.
    fn apply_theme(&mut self, ctx: &egui::Context) {
        let dark = self
            .theme_mode
            .resolve_dark(ctx.system_theme().map(|t| t == egui::Theme::Dark));
        gui_theme::set_dark(dark);
        // Keep the compat mirrors on the resolved value, so an
        // OS theme flip while in Auto (or the first frame after
        // choosing Auto, before the system theme was known)
        // cannot leave `light_theme` / the Preferences checkbox
        // claiming light on a dark screen.
        self.light_theme = !dark;
        self.dialog_state.prefs.theme_light = !dark;
        // Keep egui's own theme slot in step so set_visuals /
        // global_style_mut below land on the active style.
        ctx.set_theme(match self.theme_mode {
            gui_theme::ThemeMode::Light => egui::ThemePreference::Light,
            gui_theme::ThemeMode::Dark => egui::ThemePreference::Dark,
            gui_theme::ThemeMode::Auto => egui::ThemePreference::System,
        });
        let pal = gui_theme::palette();
        let mut v = if dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        v.panel_fill = pal.face;
        v.window_fill = pal.face;
        v.extreme_bg_color = pal.sunken;
        v.faint_bg_color = pal.faint;
        v.code_bg_color = pal.sunken;
        v.text_edit_bg_color = Some(pal.field_bg);
        v.override_text_color = Some(pal.text);
        v.weak_text_color = Some(pal.weak_text);
        v.selection.bg_fill = pal.selection;
        v.selection.stroke = egui::Stroke::new(1.0_f32, pal.text);
        v.window_stroke = egui::Stroke::new(1.0_f32, pal.border_mid);
        v.widgets.noninteractive.bg_fill = pal.face;
        v.widgets.noninteractive.weak_bg_fill = pal.face;
        v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, pal.separator);
        v.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0_f32, pal.text);
        // Flat classic buttons; grooves drawn manually.
        v.widgets.inactive.bg_fill = pal.face;
        v.widgets.inactive.weak_bg_fill = pal.face;
        v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, pal.border_mid);
        v.widgets.inactive.fg_stroke = egui::Stroke::new(1.0_f32, pal.text);
        v.widgets.hovered.bg_fill = pal.hover;
        v.widgets.hovered.weak_bg_fill = pal.hover;
        v.widgets.hovered.bg_stroke =
            egui::Stroke::new(1.0_f32, gui_theme::remap(egui::Color32::from_gray(120)));
        v.widgets.hovered.fg_stroke = egui::Stroke::new(1.0_f32, pal.text);
        v.widgets.active.bg_fill = pal.selection_soft;
        v.widgets.active.weak_bg_fill = pal.selection_soft;
        v.widgets.active.bg_stroke = egui::Stroke::new(1.0_f32, pal.weak_text);
        v.widgets.active.fg_stroke = egui::Stroke::new(1.0_f32, pal.text);
        v.widgets.open.bg_fill = pal.hover;
        v.widgets.open.weak_bg_fill = pal.hover;
        v.widgets.open.fg_stroke = egui::Stroke::new(1.0_f32, pal.text);
        v.window_corner_radius = egui::CornerRadius::ZERO;
        v.menu_corner_radius = egui::CornerRadius::ZERO;
        v.window_shadow = egui::Shadow::NONE;
        v.popup_shadow = egui::Shadow::NONE;
        v.handle_shape = egui::style::HandleShape::Rect { aspect_ratio: 0.7 };
        for w in [
            &mut v.widgets.noninteractive,
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
            &mut v.widgets.open,
        ] {
            w.corner_radius = egui::CornerRadius::ZERO;
            w.expansion = 0.0;
        }
        // Held-down / open widgets indent (sunken) everywhere,
        // including plain egui buttons and menu buttons.
        gui_theme::apply_pressed_visuals(&mut v);
        ctx.set_visuals(v);
        ctx.global_style_mut(|style| {
            use egui::{FontFamily, FontId, TextStyle};
            style
                .text_styles
                .insert(TextStyle::Body, FontId::new(11.0, FontFamily::Proportional));
            style.text_styles.insert(
                TextStyle::Button,
                FontId::new(11.0, FontFamily::Proportional),
            );
            style.text_styles.insert(
                TextStyle::Small,
                FontId::new(10.0, FontFamily::Proportional),
            );
            style.text_styles.insert(
                TextStyle::Heading,
                FontId::new(13.0, FontFamily::Proportional),
            );
            style.text_styles.insert(
                TextStyle::Monospace,
                FontId::new(11.0, FontFamily::Monospace),
            );
            style.spacing.item_spacing = egui::vec2(4.0, 1.0);
            style.spacing.button_padding = egui::vec2(6.0, 1.0);
            style.spacing.interact_size = egui::vec2(20.0, 16.0);
            style.spacing.slider_width = 100.0;
            style.spacing.slider_rail_height = 4.0;
            style.spacing.combo_width = 64.0;
            style.spacing.indent = 12.0;
            style.spacing.menu_margin = egui::Margin::same(2);
            style.spacing.window_margin = egui::Margin::same(4);
            style.animation_time = 0.0;
        });
    }

    fn act(&mut self, ctx: &egui::Context, action: &str) {
        self.run_key_action(ctx, action);
    }

    /// Snap a beat: to the grid, and (unless Grid Only) also to nearby
    /// markers and event edges, whichever is closest.
    fn snap_beat_app(&self, raw: f32, limit: f32) -> f32 {
        let grid = snap_grid_to(raw, self.grid_snap, limit);
        if self.snap_grid_only {
            return grid;
        }
        let mut best = grid;
        let mut best_dist = (grid - raw).abs();
        let mut consider = |candidate: f32| {
            let d = (candidate - raw).abs();
            if d < best_dist && d <= 0.25 {
                best = candidate.clamp(0.0, limit);
                best_dist = d;
            }
        };
        for m in &self.markers {
            consider(*m);
        }
        consider(self.loop_region.0);
        consider(self.loop_region.1);
        for track in &self.tracks {
            for ev in &track.events {
                consider(ev.start);
                consider(ev.end());
            }
        }
        best
    }

    fn apply_project_props(&mut self) {
        // Additional stereo busses become bus tracks (Bus A, B, ...).
        let existing = self.tracks.iter().filter(|t| t.kind == "bus").count() as u32;
        if self.additional_buses > existing {
            self.push_undo();
            for n in existing..self.additional_buses {
                let letter = (b'A' + (n % 26) as u8) as char;
                let mut t = blank_track(&format!("Bus {letter}"), "bus", [143, 148, 170]);
                t.bus_send = 1.0;
                t.volume = 1.0;
                self.tracks.push(t);
            }
        }
        self.dialog_state.prefs.sample_rate = self.ext.device.sample_rate;
        if self.start_new_projects {
            self.ext.prefs = self.dialog_state.prefs.clone();
            self.ext.key_bindings = self.key_bindings.clone();
            self.ext.favorites = self.explorer_favorites.clone();
            self.ext.persist();
        }
        self.status = format!(
            "Project audio: {} mode, {} Hz, {} bit",
            if self.master_bus_surround {
                "5.1 surround"
            } else {
                "stereo"
            },
            self.ext.device.sample_rate,
            self.dialog_state.prefs.record_bit_depth
        );
    }

    fn select_events(&mut self, mut events: Vec<(usize, usize)>, label: &str) {
        events.sort_unstable();
        events.dedup();
        self.selected = events.first().copied();
        self.status = format!("{label}: {} events selected", events.len());
        self.selected_events = events;
    }

    fn publish_project(&mut self) {
        let mix = self.render_mix();
        let wav = Wav {
            sample_rate: SR,
            channels: 2,
            samples: mix,
            loop_meta: None,
        };
        let _ = std::fs::write("alkali-publish.wav", write_wav(&wav));
        let title = if self.publish_title.trim().is_empty() {
            if self.project_title.trim().is_empty() {
                "Alkali render".to_string()
            } else {
                self.project_title.clone()
            }
        } else {
            self.publish_title.clone()
        };
        let author = if self.publish_author.trim().is_empty() {
            self.project_artist.clone()
        } else {
            self.publish_author.clone()
        };
        let _ = std::fs::write(
            "alkali-publish.html",
            publish_html_titled(&title, &author, self.bpm, self.key_shift),
        );
        self.status = "Wrote alkali-publish.html + .wav".into();
    }

    fn export_loops(&mut self) {
        let Some(dir) = rfd::FileDialog::new().pick_folder() else {
            return;
        };
        let mut count = 0usize;
        let mut skipped: Vec<String> = Vec::new();
        let mut overwritten = 0usize;
        for (i, track) in self.tracks.iter().enumerate() {
            if track.kind == "midi" || track.kind == "bus" || track.kind == "video" {
                skipped.push(format!("{} ({})", track.name, track.kind));
                continue;
            }
            let Some(mut wav) = load_source(&track.source) else {
                skipped.push(format!("{} (media not found)", track.name));
                continue;
            };
            wav.loop_meta = Some(alkali_audiofile::LoopChunk::new(alkali_core::LoopMeta {
                track_type: match track.kind.as_str() {
                    "oneshot" => alkali_core::TrackType::OneShot,
                    "beatmapped" => alkali_core::TrackType::BeatMapped,
                    _ => alkali_core::TrackType::Loop,
                },
                root_note: track.root_note,
                beats: track.loop_beats.max(0.25) as f64,
                meter_num: self.time_sig_num.min(255) as u8,
                meter_den: self.time_sig_den.min(255) as u8,
                tempo: track.detected_bpm.unwrap_or(self.bpm),
            }));
            let name = safe_stem_filename(i, &track.name);
            if dir.join(&name).exists() {
                overwritten += 1;
            }
            if atomic_write(&dir.join(&name), &write_wav(&wav)).is_ok() {
                count += 1;
            }
        }
        self.status = format!(
            "Exported {count} source loops to {}{}{}",
            dir.display(),
            if overwritten > 0 {
                format!(" ({overwritten} existing file(s) overwritten)")
            } else {
                String::new()
            },
            if skipped.is_empty() {
                String::new()
            } else {
                format!("; skipped: {}", skipped.join(", "))
            }
        );
    }

    fn burn_cd(&mut self) {
        // Track-at-once: one disc image + cue sheet with a track marker
        // per project marker (or a single track), then hand to a burner.
        let mix = self.render_mix();
        let mut raw = Vec::with_capacity(mix.len() * 2);
        for s in &mix {
            raw.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
        }
        let _ = std::fs::write("alkali-disc.bin", &raw);
        let cue = cue_sheet(&[], &self.cd_markers, self.bpm, "alkali-disc.bin");
        let _ = std::fs::write("alkali-disc.cue", cue);
        let found = find_cd_tool(|tool| {
            std::process::Command::new("which")
                .arg(tool)
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
        });
        self.status = match found {
            Some(tool) => {
                let spawned = std::process::Command::new(tool)
                    .args(["-v", "dev=/dev/sr0", "-tao", "alkali-disc.cue"])
                    .spawn();
                match spawned {
                    Ok(_) => format!("Burning alkali-disc.cue with {tool} (track-at-once)"),
                    Err(e) => format!("Wrote alkali-disc.cue/.bin; {tool} failed to start: {e}"),
                }
            }
            None => "Wrote alkali-disc.cue/.bin (no CD burning tool found: install wodim/cdrdao/xorriso)".into(),
        };
    }

    fn fit_selected_to_time(&mut self, beats: f32) {
        let Some((ti, ei)) = self.selected else {
            self.status = "Fit to Time: select an event first".into();
            return;
        };
        if ti >= self.tracks.len() || ei >= self.tracks[ti].events.len() {
            return;
        }
        self.push_undo();
        self.tracks[ti].events[ei].length = beats.max(0.0625);
        self.status = format!("Event fitted to {beats:.2} beats");
    }

    fn insert_time(&mut self, beats: f32) {
        let at = self.cursor_beat;
        let beats = beats.max(0.0);
        if beats == 0.0 {
            return;
        }
        self.push_undo();
        for track in &mut self.tracks {
            for ev in &mut track.events {
                if ev.start >= at {
                    ev.start += beats;
                }
            }
            for points in [&mut track.vol_env, &mut track.pan_env, &mut track.auto_env] {
                for pt in points.iter_mut() {
                    if pt.0 >= at {
                        pt.0 += beats;
                    }
                }
            }
            for note in &mut track.step_notes {
                if note.beat >= at {
                    note.beat += beats;
                }
            }
        }
        for list in [
            &mut self.markers,
            &mut self.time_markers,
            &mut self.command_markers,
            &mut self.cd_markers,
        ] {
            for b in list.iter_mut() {
                if *b >= at {
                    *b += beats;
                }
            }
        }
        for m in &mut self.tempo_markers {
            if m.0 >= at {
                m.0 += beats;
            }
        }
        for names in [&mut self.wire.marker_names, &mut self.wire.region_names] {
            for (beat, _) in names.iter_mut() {
                if *beat >= at {
                    *beat += beats;
                }
            }
        }
        self.end_beat += beats;
        self.status = format!("Inserted {beats:.2} beats at beat {at:.2}");
    }

    fn menu_bar_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        // Shortcut labels come from the current bindings, so a
        // rebind in Preferences is reflected here immediately.
        let kb = self.key_bindings.clone();
        let sc = |action: &str| gui_ext::binding_label(&kb, action);
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if menu_item(ui, "New", &sc("file.new"), true) {
                    self.act(ctx, "file.new");
                }
                if menu_item(ui, "Open...", &sc("file.open"), true) {
                    self.act(ctx, "file.open");
                }
                ui.separator();
                if menu_item(ui, "Save", &sc("file.save"), true) {
                    self.save();
                }
                if menu_item(ui, "Save As...", "", true) {
                    self.save_as_dialog();
                }
                if menu_item(ui, "Pack Project (.zip)...", "", true) {
                    self.pack_project_dialog();
                }
                if menu_item(ui, "Open Packed Project (.zip)...", "", true) {
                    self.open_packed_dialog();
                }
                if menu_item(ui, "Export Loops...", "", true) {
                    self.export_loops();
                }
                if menu_item(ui, "Render As...", "", true) {
                    self.show_render_as = true;
                }
                ui.separator();
                if menu_item(ui, "Extract Audio from CD...", "", true) {
                    self.rip_cd();
                }
                if menu_item(ui, "Get Media from the Web...", "", true) {
                    ctx.open_url(egui::OpenUrl::new_tab("https://freesound.org"));
                }
                ui.separator();
                if menu_item(ui, "Publish Setup...", "", true) {
                    self.show_publish_setup = true;
                }
                if menu_item(ui, "Publish...", "", true) {
                    self.publish_project();
                }
                ui.separator();
                // Alkali extras live below the reference items.
                ui.menu_button("More", |ui| {
                    self.file_menu_ext(ui);
                });
                ui.separator();
                if menu_item(ui, "Properties...", &sc("file.properties"), true) {
                    self.show_project_props = true;
                }
                if menu_item(ui, "Exit", &sc("file.close"), true) {
                    self.act(ctx, "file.close");
                }
                let recent = self.ext.recent.clone();
                if !recent.is_empty() {
                    ui.separator();
                    for (i, path) in recent.iter().take(self.ext.recent_limit.max(1)).enumerate() {
                        if menu_item(ui, &format!("{} {}", i + 1, path), "", true) {
                            self.open_project_path(path.clone());
                        }
                    }
                }
            });
            ui.menu_button("Edit", |ui| {
                let undo_label = match self.undo_action_label() {
                    Some(action) => format!("Undo {action}"),
                    None => "Undo".into(),
                };
                if menu_item(
                    ui,
                    &undo_label,
                    &sc("edit.undo"),
                    !self.undo_stack.is_empty(),
                ) {
                    self.act(ctx, "edit.undo");
                }
                let redo_label = match self.redo_action_label() {
                    Some(action) => format!("Redo {action}"),
                    None => "Redo".into(),
                };
                if menu_item(
                    ui,
                    &redo_label,
                    &sc("edit.redo"),
                    !self.redo_stack.is_empty(),
                ) {
                    self.act(ctx, "edit.redo");
                }
                ui.separator();
                if menu_item(ui, "Cut", &sc("edit.cut"), self.selected.is_some()) {
                    self.act(ctx, "edit.cut");
                }
                if menu_item(ui, "Copy", &sc("edit.copy"), self.selected.is_some()) {
                    self.act(ctx, "edit.copy");
                }
                if menu_item(
                    ui,
                    "Paste",
                    &sc("edit.paste"),
                    self.event_clipboard.is_some(),
                ) {
                    self.act(ctx, "edit.paste");
                }
                if menu_item(ui, "Delete", &sc("edit.delete"), self.selected.is_some()) {
                    self.act(ctx, "edit.delete");
                }
                ui.separator();
                if menu_item(ui, "Select All", &sc("edit.select_all"), true) {
                    let all: Vec<(usize, usize)> = self
                        .tracks
                        .iter()
                        .enumerate()
                        .flat_map(|(ti, t)| (0..t.events.len()).map(move |ei| (ti, ei)))
                        .collect();
                    self.select_events(all, "Select All");
                }
                if menu_item(
                    ui,
                    "Paste Repeat...",
                    &sc("edit.paste_repeat"),
                    self.event_clipboard.is_some(),
                ) {
                    self.act(ctx, "edit.paste_repeat");
                }
                if menu_item(
                    ui,
                    "Paste Insert",
                    &sc("edit.paste_insert"),
                    self.event_clipboard.is_some(),
                ) {
                    self.act(ctx, "edit.paste_insert");
                }
                if menu_item(ui, "Trim", &sc("edit.trim"), self.selected.is_some()) {
                    self.act(ctx, "edit.trim");
                }
                if menu_item(ui, "Split", &sc("edit.split"), self.selected.is_some()) {
                    self.act(ctx, "edit.split");
                }
                if menu_item(ui, "Join", &sc("edit.join"), self.selected.is_some()) {
                    self.act(ctx, "edit.join");
                }
                if menu_item(ui, "Fit to Time...", "", self.selected.is_some()) {
                    self.show_fit_to_time = true;
                }
                ui.separator();
                ui.menu_button("Editing Tool", |ui| {
                    for (tool, label, sc) in [
                        (Tool::Draw, "Draw", "tool.draw"),
                        (Tool::Select, "Selection", ""),
                        (Tool::Paint, "Paint", ""),
                        (Tool::Erase, "Erase", ""),
                        (Tool::Envelope, "Envelope", ""),
                        (Tool::TimeSelection, "Time Selection", ""),
                    ] {
                        let shortcut = if sc.is_empty() {
                            String::new()
                        } else {
                            gui_ext::binding_label(&kb, sc)
                        };
                        if menu_item_marked(ui, label, &shortcut, self.tool == tool, false) {
                            self.set_tool(tool);
                        }
                    }
                    ui.separator();
                    if menu_item(ui, "Next Tool", &sc("tool.cycle"), true) {
                        self.act(ctx, "tool.cycle");
                    }
                    if menu_item(ui, "Previous Tool", &sc("tool.cycle_back"), true) {
                        self.act(ctx, "tool.cycle_back");
                    }
                });
                ui.separator();
                if menu_item(ui, "Undo All", "", !self.undo_stack.is_empty()) {
                    while !self.undo_stack.is_empty() {
                        self.act(ctx, "edit.undo");
                    }
                }
                if menu_item(
                    ui,
                    "Clear Undo History",
                    "",
                    !self.undo_stack.is_empty() || !self.redo_stack.is_empty(),
                ) {
                    self.undo_stack.clear();
                    self.redo_stack.clear();
                    self.wire.undo_labels.clear();
                    self.wire.redo_labels.clear();
                    self.status = "Undo history cleared".into();
                }
            });
            ui.menu_button("View", |ui| {
                if menu_item_marked(ui, "Toolbar", "", self.show_toolbar, false) {
                    self.show_toolbar = !self.show_toolbar;
                }
                if menu_item_marked(ui, "Status Bar", "", self.show_status_bar, false) {
                    self.show_status_bar = !self.show_status_bar;
                }
                ui.menu_button("Theme", |ui| {
                    for (mode, label) in [
                        (gui_theme::ThemeMode::Light, "Light"),
                        (gui_theme::ThemeMode::Dark, "Dark"),
                        (gui_theme::ThemeMode::Auto, "Auto"),
                    ] {
                        if menu_item_marked(ui, label, "", self.theme_mode == mode, true) {
                            self.set_theme_mode_persisted(mode);
                            self.status = format!("Theme: {label}");
                        }
                    }
                });
                ui.separator();
                if menu_item(ui, "Focus to Track View", &sc("window.track_view"), true) {
                    self.act(ctx, "window.track_view");
                }
                if ui
                    .toggle_value(
                        &mut self.show_explorer,
                        format!("Explorer    {}", sc("window.explorer")),
                    )
                    .changed()
                    && self.show_explorer
                {
                    self.dock_tab = DockTab::Explorer;
                }
                if ui
                    .toggle_value(
                        &mut self.show_clip_editor,
                        format!("Chopper    {}", sc("window.clip_editor")),
                    )
                    .changed()
                    && self.show_clip_editor
                {
                    self.dock_tab = DockTab::Chopper;
                    self.show_explorer = true;
                }
                ui.toggle_value(
                    &mut self.show_mixer,
                    format!("Mixer    {}", sc("window.mixer")),
                );
                ui.toggle_value(
                    &mut self.show_video,
                    format!("Video    {}", sc("window.video")),
                );
                ui.toggle_value(
                    &mut self.show_plugin,
                    format!("Audio Plug-In    {}", sc("window.plugin")),
                );
                if ui
                    .toggle_value(
                        &mut self.show_track_props,
                        format!("Track Properties    {}", sc("window.track_props")),
                    )
                    .changed()
                    && self.show_track_props
                {
                    self.dock_open[0] = true;
                    self.show_explorer = true;
                    self.dock_tab = DockTab::TrackProps;
                }
                if ui
                    .toggle_value(
                        &mut self.show_surround,
                        format!("Surround Panner    {}", sc("window.surround")),
                    )
                    .changed()
                    && self.show_surround
                {
                    self.dock_open[1] = true;
                    self.show_explorer = true;
                    self.dock_tab = DockTab::Surround;
                }
                if ui
                    .toggle_value(
                        &mut self.show_synth,
                        format!("Soft Synth Properties    {}", sc("window.synth")),
                    )
                    .changed()
                    && self.show_synth
                {
                    self.dock_open[2] = true;
                    self.show_explorer = true;
                    self.dock_tab = DockTab::Synth;
                }
                let has_video = self.tracks.iter().any(|t| t.kind == "video");
                if menu_item(ui, "Show Video Track", "", has_video) {
                    self.show_video_track = !self.show_video_track;
                }
                ui.toggle_value(
                    &mut self.show_bus_tracks,
                    format!("Show Bus Tracks    {}", sc("view.show_bus")),
                );
                ui.menu_button("Zoom", |ui| {
                    if menu_item(ui, "Normal", &sc("view.zoom_normal"), true) {
                        self.zoom = 1.0;
                    }
                    if menu_item(ui, "Edit", &sc("view.zoom_edit"), true) {
                        self.zoom = 4.0;
                    }
                    if menu_item(ui, "Overview", &sc("view.zoom_overview"), true) {
                        self.zoom =
                            (self.last_grid_w / 10.1 / self.project_beats()).clamp(0.2, 16.0);
                        self.view_start = 0.0;
                    }
                });
                ui.menu_button("Time Ruler", |ui| {
                    if gui_ext::gui_full_c::time_ruler_menu_ui(
                        ui,
                        &mut self.ext.full_c.ruler_format,
                        &mut self.show_timecode,
                    ) {
                        self.status =
                            format!("Time ruler: {}", self.ext.full_c.ruler_format.label());
                    }
                    ui.separator();
                    if menu_item(ui, "Set Time at Cursor", "", true) {
                        self.ext.full_c.ruler_offset_secs =
                            -(self.cursor_beat as f64 * 60.0 / self.bpm);
                        self.show_timecode = true;
                        self.status = format!(
                            "Time at cursor set to {}",
                            self.ruler_readout_c(self.cursor_beat)
                        );
                        ui.close();
                    }
                    if menu_item(ui, "Clear Time Offset", "", true) {
                        self.ext.full_c.ruler_offset_secs = 0.0;
                        self.status = "Time ruler offset cleared".into();
                        ui.close();
                    }
                });
                ui.menu_button("Show Envelopes", |ui| {
                    if menu_item_marked(
                        ui,
                        "Volume",
                        &sc("env.volume"),
                        self.env_mode == EnvMode::Volume,
                        false,
                    ) {
                        self.act(ctx, "env.volume");
                    }
                    if menu_item_marked(
                        ui,
                        "Pan",
                        &sc("env.pan"),
                        self.env_mode == EnvMode::Pan,
                        false,
                    ) {
                        self.act(ctx, "env.pan");
                    }
                    if menu_item_marked(ui, "Bus A", "", self.bus_env_visible, false) {
                        self.bus_env_visible = !self.bus_env_visible;
                        self.status = format!(
                            "Bus A envelope {}",
                            if self.bus_env_visible {
                                "shown"
                            } else {
                                "hidden"
                            }
                        );
                    }
                });
                if menu_item(ui, "Minimize All Tracks", &sc("view.minimize_tracks"), true) {
                    self.collapsed_tracks = vec![true; self.tracks.len()];
                }
                ui.separator();
                ui.menu_button("More", |ui| {
                    ui.toggle_value(&mut self.show_event_list, "Event List");
                    ui.toggle_value(&mut self.show_step_record, "Step Record");
                    ui.toggle_value(&mut self.show_plugin_chooser, "Plug-In Chooser");
                    ui.toggle_value(&mut self.show_analysis, "Analysis");
                });
            });
            ui.menu_button("Insert", |ui| {
                if menu_item(ui, "Marker", &sc("marker.add"), true) {
                    self.act(ctx, "marker.add");
                }
                if menu_item(ui, "Region", &sc("marker.region"), true) {
                    self.act(ctx, "marker.region");
                }
                if menu_item(ui, "Time Marker", &sc("marker.time"), true) {
                    self.act(ctx, "marker.time");
                }
                if menu_item(
                    ui,
                    "Tempo/Key/Time Signature Change...",
                    &sc("marker.tempo_key"),
                    true,
                ) {
                    self.act(ctx, "marker.tempo_key");
                }
                if menu_item(ui, "Command...", &sc("marker.command"), true) {
                    self.act(ctx, "marker.command");
                }
                ui.separator();
                if menu_item(ui, "MIDI Track", &sc("track.midi"), true) {
                    self.push_undo();
                    let mut t = blank_track("MIDI track", "midi", [124, 118, 52]);
                    t.midi_channel = 0;
                    self.tracks.push(t);
                    self.status = "MIDI track added".into();
                }
                if menu_item(ui, "Assignable FX...", "", true) {
                    self.show_plugin_chooser = true;
                }
                if menu_item(ui, "Bus", "", true) {
                    self.push_undo();
                    let n = self.tracks.iter().filter(|t| t.kind == "bus").count();
                    let letter = (b'A' + (n % 26) as u8) as char;
                    let mut t = blank_track(&format!("Bus {letter}"), "bus", [143, 148, 170]);
                    t.bus_send = 1.0;
                    t.volume = 1.0;
                    self.tracks.push(t);
                    self.status = "Bus track added".into();
                }
                if menu_item(ui, "Soft Synth...", "", true) {
                    self.show_synth = true;
                    self.dock_open[2] = true;
                    self.show_explorer = true;
                    self.dock_tab = DockTab::Synth;
                }
                if menu_item(ui, "Time...", "", self.selected.is_some()) {
                    self.show_insert_time = true;
                }
                ui.separator();
                ui.menu_button("More", |ui| {
                    if menu_item(ui, "Track", "", true) {
                        self.add_default_track();
                    }
                });
                ui.menu_button("Envelopes", |ui| {
                    if menu_item(ui, "Volume", &sc("env.volume_toggle"), true) {
                        self.act(ctx, "env.volume_toggle");
                    }
                    if menu_item(ui, "Pan", &sc("env.pan_toggle"), true) {
                        self.act(ctx, "env.pan_toggle");
                    }
                    if menu_item(ui, "Bus A", "", true) {
                        self.bus_env_visible = true;
                        let total = self.project_beats();
                        if let Some(track) = self.tracks.get_mut(self.current_track) {
                            if track.auto_env.is_empty() {
                                track.auto_env = vec![
                                    EnvPoint::new(0.0, track.bus_send),
                                    EnvPoint::new(total, track.bus_send),
                                ];
                            }
                        }
                        self.env_mode = EnvMode::Automation;
                        self.status = "Bus A send envelope inserted".into();
                    }
                    if menu_item(ui, "FX Automation...", "", true) {
                        self.act(ctx, "env.automation");
                    }
                });
            });
            ui.menu_button("Tools", |ui| {
                if menu_item(
                    ui,
                    "Render to New Track...",
                    &sc("edit.render_to_track"),
                    true,
                ) {
                    self.act(ctx, "edit.render_to_track");
                }
                if menu_item(ui, "Burn Track-at-Once Audio CD...", "", true) {
                    self.burn_cd();
                }
                ui.separator();
                if menu_item(ui, "Reset All MIDI Ports", &sc("midi.reset_ports"), true) {
                    self.midi_listener = None;
                    self.status = "MIDI ports reset".into();
                }
                ui.separator();
                ui.menu_button("More", |ui| {
                    ui.menu_button("Analysis / restoration", |ui| {
                        ui.toggle_value(&mut self.show_analysis, "Show analysis window");
                    });
                    if ui
                        .button(if self.midi_listener.is_some() {
                            "MIDI in: on (click to close)"
                        } else {
                            "MIDI in: open first input"
                        })
                        .clicked()
                    {
                        if self.midi_listener.is_some() {
                            self.midi_listener = None;
                            self.status = "MIDI input closed".into();
                        } else {
                            match alkali_midi::MidiInputListener::open(None) {
                                Ok(l) => {
                                    self.status = format!("MIDI input open: {}", l.port_name());
                                    self.midi_listener = Some(l);
                                }
                                Err(e) => self.status = format!("MIDI input: {e}"),
                            }
                        }
                        ui.close();
                    }
                    ui.menu_button("Edit Selected Media With", |ui| {
                        let media = self.explorer_selected.clone().or_else(|| {
                            self.tracks
                                .get(self.current_track)
                                .map(|t| t.source.clone())
                                .filter(|s| !s.is_empty())
                        });
                        let apps = self.editing_apps_all();
                        if apps.is_empty() {
                            ui.weak("No editing apps configured or detected");
                            ui.weak("Preferences > Editing");
                        }
                        for (name, program) in apps {
                            if menu_item(ui, &name, "", media.is_some()) {
                                if let Some(path) = &media {
                                    self.launch_editor(&name, &program, path);
                                }
                            }
                        }
                    });
                    ui.menu_button("More tools", |ui| {
                        self.tools_menu_ext(ui);
                        ui.separator();
                        egui::ScrollArea::vertical()
                            .max_height(640.0)
                            .show(ui, |ui| {
                                ui.set_width(560.0);
                                self.tools_dump_ui(ui);
                            });
                    });
                });
            });
            ui.menu_button("Options", |ui| {
                ui.menu_button("Snapping", |ui| {
                    if menu_item_marked(ui, "Enable", &sc("view.snap"), self.snap_enabled, false) {
                        self.act(ctx, "view.snap");
                    }
                    if menu_item_marked(
                        ui,
                        "Grid Only",
                        &sc("view.snap_mode"),
                        self.snap_grid_only,
                        false,
                    ) {
                        self.snap_grid_only = !self.snap_grid_only;
                        self.snap_enabled = true;
                        self.dialog_state.prefs.snap_grid_only = self.snap_grid_only;
                        self.status = format!(
                            "Grid Only snapping {}",
                            if self.snap_grid_only { "on" } else { "off" }
                        );
                    }
                });
                ui.menu_button("Grid Spacing", |ui| {
                    for (label, beats) in [
                        ("Ruler Marks", 1.0f32),
                        ("Measures", 4.0),
                        ("Half Notes", 2.0),
                        ("Quarter Notes", 1.0),
                        ("Quarter Note Triplets", 2.0 / 3.0),
                        ("8th Notes", 0.5),
                        ("8th Note Triplets", 1.0 / 3.0),
                        ("16th Notes", 0.25),
                        ("16th Note Triplets", 1.0 / 6.0),
                        ("32nd Notes", 0.125),
                        ("32nd Note Triplets", 1.0 / 12.0),
                        ("64th Notes", 0.0625),
                        ("64th Note Triplets", 1.0 / 24.0),
                    ] {
                        let current = self.dialog_state.prefs.grid == label;
                        if menu_item_marked(ui, label, "", current, true) {
                            self.grid_snap = if label == "Measures" {
                                self.per_bar()
                            } else {
                                beats
                            };
                            self.snap_enabled = true;
                            self.dialog_state.prefs.grid = label.to_string();
                            self.dialog_state.prefs.snap = true;
                            self.apply_prefs_effects(true);
                            self.status = format!("Grid spacing: {label}");
                        }
                    }
                });
                ui.menu_button("Quick Fade Edges", |ui| {
                    let prefs = self.dialog_state.prefs.clone();
                    if menu_item_marked(ui, "Off", "", !prefs.quick_fade_edges, true) {
                        self.dialog_state.prefs.quick_fade_edges = false;
                        self.apply_prefs_effects(true);
                        self.status = "Quick fade edges off".into();
                    }
                    for ms in [5u32, 10, 20, 50] {
                        let current = prefs.quick_fade_edges && prefs.quick_fade_ms == ms;
                        if menu_item_marked(ui, &format!("{ms} ms"), "", current, true) {
                            self.dialog_state.prefs.quick_fade_edges = true;
                            self.dialog_state.prefs.quick_fade_ms = ms;
                            self.apply_prefs_effects(true);
                            self.status = format!("Quick fade edges: {ms} ms");
                        }
                    }
                });
                ui.separator();
                ui.toggle_value(
                    &mut self.ripple,
                    format!("Ripple Edits    {}", sc("view.ripple")),
                );
                ui.toggle_value(&mut self.lock_envelopes, "Lock Envelopes to Events");
                if menu_item(ui, "Loop Playback", &sc("transport.loop_play"), true) {
                    self.act(ctx, "transport.loop_play");
                }
                ui.toggle_value(
                    &mut self.realtime_midi,
                    format!("Enable Real-Time MIDI    {}", sc("midi.realtime")),
                );
                ui.toggle_value(&mut self.show_timecode, "Timecode");
                ui.separator();
                if menu_item(ui, "Customize Toolbar...", "", true) {
                    self.show_customize_toolbar = true;
                }
                if menu_item(ui, "Preferences...", "", true) {
                    self.show_prefs = true;
                }
            });
            ui.menu_button("Help", |ui| {
                if menu_item(ui, "Contents and Index", &sc("help.contents"), true) {
                    self.show_help_contents = true;
                }
                if menu_item(ui, "What's This?", &sc("help.whats_this"), true) {
                    self.status = "What's This: hover any toolbar button for its tooltip".into();
                }
                if menu_item(ui, "Keyboard Shortcuts", "", true) {
                    self.show_shortcuts = true;
                }
                ui.separator();
                if menu_item(ui, "Alkali on the Web", "", true) {
                    ctx.open_url(egui::OpenUrl::new_tab(
                        "https://github.com/kurobeats/alkali",
                    ));
                }
                if menu_item(ui, "Community on the Web", "", true) {
                    ctx.open_url(egui::OpenUrl::new_tab(
                        "https://github.com/kurobeats/alkali/discussions",
                    ));
                }
                ui.separator();
                if menu_item(ui, "About Alkali", "", true) {
                    self.show_about = true;
                }
            });
        });
    }

    fn set_tool(&mut self, tool: Tool) {
        self.tool = tool;
        if tool == Tool::Envelope && self.env_mode == EnvMode::None {
            self.env_mode = EnvMode::Volume;
        }
        self.status = match tool {
            Tool::Draw => "Draw tool",
            Tool::Select => "Selection tool",
            Tool::Paint => "Paint tool",
            Tool::Erase => "Erase tool",
            Tool::Envelope => "Envelope tool",
            Tool::TimeSelection => "Time Selection tool",
        }
        .into();
    }

    fn toolbar_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        // Narrow windows: text labels drop first (Get Media / News
        // become icon-only), then the bar wraps to a second row
        // (the panel grows to fit, see update()).
        let mode = gui_layout::toolbar_mode(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let groups = self.toolbar_groups;
            if groups[0] {
                if tool_btn(ui, ph::FILE_PLUS, "New (Ctrl+N)", false, true, 24.0) {
                    self.act(ctx, "file.new");
                }
                if tool_btn(
                    ui,
                    ph::FOLDER_OPEN,
                    "Open\u{2026} (Ctrl+O)",
                    false,
                    true,
                    22.0,
                ) {
                    self.act(ctx, "file.open");
                }
                if tool_btn(ui, ph::FLOPPY_DISK, "Save (Ctrl+S)", false, true, 24.0) {
                    self.save();
                }
                if tool_btn(ui, ph::EXPORT, "Publish\u{2026}", false, true, 24.0) {
                    self.publish_project();
                }
                ui.separator();
            }
            if groups[1] {
                if tool_btn(
                    ui,
                    ph::SCISSORS,
                    "Cut (Ctrl+X)",
                    false,
                    self.selected.is_some(),
                    22.0,
                ) {
                    self.act(ctx, "edit.cut");
                }
                if tool_btn(
                    ui,
                    ph::COPY,
                    "Copy (Ctrl+C)",
                    false,
                    self.selected.is_some(),
                    22.0,
                ) {
                    self.act(ctx, "edit.copy");
                }
                if tool_btn(
                    ui,
                    ph::CLIPBOARD_TEXT,
                    "Paste (Ctrl+V)",
                    false,
                    self.event_clipboard.is_some(),
                    22.0,
                ) {
                    self.act(ctx, "edit.paste");
                }
                ui.separator();
            }
            if groups[2] {
                let undo_tip = match self.undo_action_label() {
                    Some(action) => format!("Undo {action} (Ctrl+Z)"),
                    None => "Undo (Ctrl+Z)".into(),
                };
                if tool_btn(
                    ui,
                    ph::ARROW_COUNTER_CLOCKWISE,
                    &undo_tip,
                    false,
                    !self.undo_stack.is_empty(),
                    22.0,
                ) {
                    self.act(ctx, "edit.undo");
                }
                ui.menu_button(ph::CARET_DOWN, |ui| {
                    let depth = self.undo_stack.len();
                    if depth == 0 {
                        ui.label("Nothing to undo");
                    }
                    for step in 1..=depth.min(10) {
                        if ui
                            .button(format!(
                                "Undo {step} step{}",
                                if step == 1 { "" } else { "s" }
                            ))
                            .clicked()
                        {
                            for _ in 0..step {
                                self.act(ctx, "edit.undo");
                            }
                            ui.close();
                        }
                    }
                })
                .response
                .on_hover_text("Undo history");
                let redo_tip = match self.redo_action_label() {
                    Some(action) => format!("Redo {action} (Ctrl+Shift+Z)"),
                    None => "Redo (Ctrl+Shift+Z)".into(),
                };
                if tool_btn(
                    ui,
                    ph::ARROW_CLOCKWISE,
                    &redo_tip,
                    false,
                    !self.redo_stack.is_empty(),
                    22.0,
                ) {
                    self.act(ctx, "edit.redo");
                }
                ui.menu_button(ph::CARET_DOWN, |ui| {
                    let depth = self.redo_stack.len();
                    if depth == 0 {
                        ui.label("Nothing to redo");
                    }
                    for step in 1..=depth.min(10) {
                        if ui
                            .button(format!(
                                "Redo {step} step{}",
                                if step == 1 { "" } else { "s" }
                            ))
                            .clicked()
                        {
                            for _ in 0..step {
                                self.act(ctx, "edit.redo");
                            }
                            ui.close();
                        }
                    }
                })
                .response
                .on_hover_text("Redo history");
                ui.separator();
            }
            if groups[3] {
                if tool_btn(
                    ui,
                    ph::MAGNET,
                    "Enable Snapping (F8, Hold Shift to Override)",
                    self.snap_enabled,
                    true,
                    22.0,
                ) {
                    self.act(ctx, "view.snap");
                }
                if tool_btn(
                    ui,
                    ph::LOCK_SIMPLE,
                    "Lock Envelopes to Events",
                    self.lock_envelopes,
                    true,
                    22.0,
                ) {
                    self.lock_envelopes = !self.lock_envelopes;
                }
                ui.separator();
            }
            if groups[4] {
                for (tool, glyph, tip) in [
                    (Tool::Draw, ph::PENCIL_SIMPLE, "Draw Tool (Ctrl+D)"),
                    (Tool::Select, ph::CURSOR, "Selection Tool"),
                    (Tool::Paint, ph::PAINT_BRUSH, "Paint Tool"),
                    (Tool::Erase, ph::ERASER, "Erase Tool"),
                    (Tool::Envelope, ph::CHART_LINE, "Envelope Tool"),
                    (Tool::TimeSelection, ph::SELECTION, "Time Selection Tool"),
                ] {
                    if tool_btn(ui, glyph, tip, self.tool == tool, true, 24.0) {
                        self.set_tool(tool);
                    }
                }
                ui.separator();
            }
            if groups[5] {
                let (get_label, get_w) = if mode == gui_layout::ToolbarMode::Full {
                    (format!("{} Get Media", ph::GLOBE), 92.0)
                } else {
                    (ph::GLOBE.to_string(), 24.0)
                };
                if tool_btn(
                    ui,
                    &get_label,
                    "Get Media from the Web\u{2026}",
                    false,
                    true,
                    get_w,
                ) {
                    ctx.open_url(egui::OpenUrl::new_tab("https://freesound.org"));
                }
                let (news_label, news_w) = if mode == gui_layout::ToolbarMode::Full {
                    (format!("{} News", ph::NEWSPAPER), 72.0)
                } else {
                    (ph::NEWSPAPER.to_string(), 24.0)
                };
                if tool_btn(ui, &news_label, "News", false, true, news_w) {
                    ctx.open_url(egui::OpenUrl::new_tab(
                        "https://github.com/kurobeats/alkali/releases",
                    ));
                }
                ui.separator();
                if tool_btn(
                    ui,
                    ph::QUESTION,
                    "What's This Help (Shift+F1)",
                    false,
                    true,
                    22.0,
                ) {
                    self.show_help_contents = true;
                }
            }
        });
    }

    fn transport_strip_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let total = self.project_beats();
        let avail = ui.available_size();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            // Left: master slider + tempo / time signature / key in
            // the 258px header column, at the reference guides:
            // preview slider groove x16..112, BPM right-aligned to x164
            // with "BPM" under it, signature x176, key x196.
            // Left block tracks the header column; signature/key
            // drop out when narrow instead of overlapping.
            let (left_w, right_w, show_sig, show_key) =
                gui_layout::transport_split(avail.x, self.ext.layout.track_header_width);
            let (left_rect, _) =
                ui.allocate_exact_size(egui::vec2(left_w, 52.0), egui::Sense::hover());
            {
                let painter = ui.painter_at(left_rect);
                let ink = gui_theme::palette().text;
                let cy = left_rect.top() + 30.0;
                let gl = left_rect.left() + 16.0;
                let gr = left_rect.left()
                    + if show_sig {
                        (left_w - 142.0).clamp(36.0, 160.0)
                    } else {
                        (left_w - 84.0).clamp(36.0, 160.0)
                    };
                painter.line_segment(
                    [egui::pos2(gl, cy), egui::pos2(gr, cy)],
                    egui::Stroke::new(3.0_f32, gui_theme::remap(egui::Color32::from_gray(192))),
                );
                let thumb = egui::Rect::from_center_size(
                    egui::pos2(
                        gl + volume_to_fader_pos(self.preview_volume) * (gr - gl),
                        cy,
                    ),
                    egui::vec2(12.0, 18.0),
                );
                painter.rect_filled(thumb, 0.0, gui_theme::palette().face);
                painter.rect_stroke(
                    thumb,
                    0.0,
                    egui::Stroke::new(1.0_f32, gui_theme::remap(egui::Color32::from_gray(100))),
                    egui::StrokeKind::Inside,
                );
                let resp = ui
                    .interact(
                        egui::Rect::from_min_max(
                            egui::pos2(gl - 6.0, cy - 10.0),
                            egui::pos2(gr + 6.0, cy + 10.0),
                        ),
                        ui.id().with("transport-master-slider"),
                        egui::Sense::click_and_drag(),
                    )
                    .on_hover_text("Preview volume");
                if resp.double_clicked() {
                    self.preview_volume = 0.5;
                } else if resp.dragged() || resp.clicked() {
                    if let Some(pos) = resp.interact_pointer_pos() {
                        let f = ((pos.x - gl) / (gr - gl)).clamp(0.0, 1.0);
                        self.preview_volume = fader_pos_to_volume(f);
                    }
                }
                // Tempo readout: drag vertically to change, click
                // opens the tempo/key dialog.
                painter.text(
                    egui::pos2(
                        left_rect.left() + left_w - if show_sig { 90.0 } else { 8.0 },
                        left_rect.top() + 12.0,
                    ),
                    egui::Align2::RIGHT_TOP,
                    format!("{:.3}", self.bpm),
                    egui::FontId::proportional(11.0),
                    ink,
                );
                painter.text(
                    egui::pos2(
                        left_rect.left() + left_w - if show_sig { 90.0 } else { 8.0 },
                        left_rect.top() + 26.0,
                    ),
                    egui::Align2::RIGHT_TOP,
                    "BPM",
                    egui::FontId::proportional(11.0),
                    ink,
                );
                let bpm_resp = ui
                    .interact(
                        egui::Rect::from_min_size(
                            egui::pos2(
                                left_rect.left() + left_w - if show_sig { 136.0 } else { 54.0 },
                                left_rect.top() + 10.0,
                            ),
                            egui::vec2(50.0, 30.0),
                        ),
                        ui.id().with("transport-bpm"),
                        egui::Sense::click_and_drag(),
                    )
                    .on_hover_text("Tempo (BPM) - drag, or click to change");
                if bpm_resp.dragged() {
                    let lo = (self.tempo_min_bpm as f64).min(self.bpm).min(20.0);
                    let hi = (self.tempo_max_bpm as f64).max(self.bpm).max(400.0);
                    self.bpm = (self.bpm - bpm_resp.drag_delta().y as f64 * 0.1).clamp(lo, hi);
                    self.status = format!("Project tempo {:.3} BPM", self.bpm);
                } else if bpm_resp.clicked() {
                    self.act(ctx, "marker.tempo_key");
                }
                if show_sig {
                    painter.text(
                        egui::pos2(left_rect.left() + left_w - 78.0, left_rect.top() + 12.0),
                        egui::Align2::LEFT_TOP,
                        format!("{}\n{}", self.time_sig_num, self.time_sig_den),
                        egui::FontId::proportional(11.0),
                        ink,
                    );
                    if ui
                        .interact(
                            egui::Rect::from_min_size(
                                egui::pos2(
                                    left_rect.left() + left_w - 82.0,
                                    left_rect.top() + 10.0,
                                ),
                                egui::vec2(18.0, 30.0),
                            ),
                            ui.id().with("transport-sig"),
                            egui::Sense::click(),
                        )
                        .on_hover_text("Time signature - click to change")
                        .clicked()
                    {
                        self.act(ctx, "marker.tempo_key");
                        self.dialog_state.tempo_key.change_tempo = false;
                        self.dialog_state.tempo_key.change_sig = true;
                    }
                }
                if show_key {
                    let names = [
                        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
                    ];
                    painter.text(
                        egui::pos2(left_rect.left() + left_w - 58.0, left_rect.top() + 16.0),
                        egui::Align2::LEFT_TOP,
                        format!(
                            "{} = {}",
                            ph::MUSIC_NOTE,
                            names[self.key_root.rem_euclid(12) as usize]
                        ),
                        egui::FontId::proportional(11.0),
                        ink,
                    );
                    if ui
                        .interact(
                            egui::Rect::from_min_size(
                                egui::pos2(
                                    left_rect.left() + left_w - 62.0,
                                    left_rect.top() + 10.0,
                                ),
                                egui::vec2(52.0, 30.0),
                            ),
                            ui.id().with("transport-key"),
                            egui::Sense::click(),
                        )
                        .on_hover_text("Project key - click to change")
                        .clicked()
                    {
                        self.act(ctx, "marker.tempo_key");
                        self.dialog_state.tempo_key.change_tempo = false;
                        self.dialog_state.tempo_key.change_key = true;
                    }
                }
            }

            // Right: scrollbar row + transport buttons row.
            let (right_rect, _) =
                ui.allocate_exact_size(egui::vec2(right_w, 52.0), egui::Sense::hover());
            let mut right = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(right_rect)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            right.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                // Horizontal scrollbar look: track + thumb, drag to scroll.
                let visible = (self.last_grid_w / (10.1 * self.zoom.max(0.05))).max(4.0);
                let max_start = (total - visible).max(0.0);
                let bar_w = (right_w - 76.0).max(60.0);
                let (bar, resp) =
                    ui.allocate_exact_size(egui::vec2(bar_w, 14.0), egui::Sense::click_and_drag());
                let painter = ui.painter_at(bar);
                painter.rect_filled(bar, 0.0, gui_theme::palette().sunken);
                painter.rect_stroke(
                    bar,
                    0.0,
                    egui::Stroke::new(1.0_f32, gui_theme::remap(egui::Color32::from_gray(170))),
                    egui::StrokeKind::Inside,
                );
                let thumb_frac = (visible / total.max(1.0)).clamp(0.05, 1.0);
                let thumb_w = bar_w * thumb_frac;
                let thumb_x = if max_start > 0.0 {
                    bar.left() + (bar_w - thumb_w) * (self.view_start / max_start).clamp(0.0, 1.0)
                } else {
                    bar.left()
                };
                painter.rect_filled(
                    egui::Rect::from_min_size(
                        egui::pos2(thumb_x, bar.top() + 1.0),
                        egui::vec2(thumb_w, 12.0),
                    ),
                    0.0,
                    gui_theme::remap(egui::Color32::from_gray(216)),
                );
                if (resp.dragged() || resp.clicked()) && max_start > 0.0 {
                    if let Some(pos) = resp.interact_pointer_pos() {
                        let frac = ((pos.x - bar.left() - thumb_w / 2.0)
                            / (bar_w - thumb_w).max(1.0))
                        .clamp(0.0, 1.0);
                        self.view_start = frac * max_start;
                    }
                }
                resp.on_hover_text("Horizontal scroll");
                if tool_btn(ui, ph::PLUS, "Zoom in time", false, true, 18.0) {
                    self.act(ctx, "view.zoom_in");
                }
                if tool_btn(ui, ph::MINUS, "Zoom out time", false, true, 18.0) {
                    self.act(ctx, "view.zoom_out");
                }
                if tool_btn(
                    ui,
                    ph::MAGNIFYING_GLASS,
                    "Zoom to Normal (F9)",
                    false,
                    true,
                    18.0,
                ) {
                    self.zoom = 1.0;
                    self.view_start = 0.0;
                }
            });
            right.add_space(6.0);
            right.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.add_space(7.0);
                if tool_btn(ui, ph::RECORD, "Record", false, true, 24.0) {
                    self.act(ctx, "transport.record");
                }
                if tool_btn(
                    ui,
                    ph::REPEAT,
                    "Loop Playback (Q)",
                    self.loop_enabled,
                    true,
                    24.0,
                ) {
                    self.act(ctx, "transport.loop_play");
                }
                if tool_btn(
                    ui,
                    ph::REWIND,
                    "Play from Start (Shift+Space)",
                    false,
                    true,
                    24.0,
                ) {
                    self.act(ctx, "transport.play_from_start");
                }
                if tool_btn(
                    ui,
                    ph::PLAY,
                    "Play (Space)",
                    self.player.is_some(),
                    true,
                    24.0,
                ) {
                    self.act(ctx, "transport.play_stop");
                }
                if tool_btn(
                    ui,
                    ph::PAUSE,
                    "Pause (Enter)",
                    self.paused_beat.is_some(),
                    true,
                    24.0,
                ) {
                    self.act(ctx, "transport.pause");
                }
                if tool_btn(ui, ph::STOP, "Stop (Esc)", false, true, 26.0) {
                    self.act(ctx, "transport.stop");
                }
                if tool_btn(ui, ph::SKIP_BACK, "Go to Start (W)", false, true, 26.0) {
                    self.act(ctx, "transport.go_start");
                }
                if tool_btn(
                    ui,
                    ph::SKIP_FORWARD,
                    "Go to End (Ctrl+End)",
                    false,
                    true,
                    24.0,
                ) {
                    self.act(ctx, "transport.go_end");
                }
            });
        });
    }

    /// Apply Preview/Master mute/solo/volume to the live player and
    /// decay meter peaks (actual output signal; -Inf when stopped).
    fn poll_output_meters(&mut self, ctx: &egui::Context) {
        let (preview_gain, master_gain) = strip_gains(
            self.preview_volume,
            self.preview_muted,
            self.preview_solo,
            self.master_volume,
            self.master_muted,
            self.master_solo,
        );
        let decay = 0.82f32;
        self.master_peak = (self.master_peak.0 * decay, self.master_peak.1 * decay);
        self.preview_peak = (self.preview_peak.0 * decay, self.preview_peak.1 * decay);
        for (l, r) in &mut self.track_peaks {
            *l *= decay;
            *r *= decay;
        }
        for (l, r) in &mut self.bus_peaks {
            *l *= decay;
            *r *= decay;
        }
        // Timeline and preview are separate streams with separate
        // strip gains/peaks; both may run at once.
        if let Some(player) = &self.player {
            player.set_gain(master_gain);
            let (l, r) = player.take_peaks();
            self.master_peak.0 = self.master_peak.0.max(l);
            self.master_peak.1 = self.master_peak.1.max(r);
            ctx.request_repaint();
        }
        if let Some(player) = &self.ext.preview_player {
            player.set_gain(preview_gain);
            let (l, r) = player.take_peaks();
            self.preview_peak.0 = self.preview_peak.0.max(l);
            self.preview_peak.1 = self.preview_peak.1.max(r);
            ctx.request_repaint();
        }
        if self.player.is_some() {
            let values = self
                .play_meter_sink
                .as_ref()
                .and_then(|sink| sink.lock().ok())
                .map(|mut v| std::mem::take(&mut *v))
                .unwrap_or_default();
            for (ti, slot) in self.track_peaks.iter_mut().enumerate() {
                if let Some(&(l, r)) = values.get(ti) {
                    slot.0 = slot.0.max(l);
                    slot.1 = slot.1.max(r);
                }
            }
            let bus_offset = self.tracks.len();
            for (bi, slot) in self.bus_peaks.iter_mut().enumerate() {
                if let Some(&(l, r)) = values.get(bus_offset + bi) {
                    slot.0 = slot.0.max(l);
                    slot.1 = slot.1.max(r);
                }
            }
        }
    }

    /// Exclusive/additive solo across every mixer strip.
    /// `target` is a track index, `usize::MAX - 1` for Preview or
    /// `usize::MAX` for Master. Plain click solos only that strip
    /// (clicking the sole solo again clears it); Shift+click
    /// toggles additively (Kdenlive behaviour).
    fn apply_mixer_solo(&mut self, target: usize, shift: bool) {
        let current = match target {
            usize::MAX => self.master_solo,
            t if t == usize::MAX - 1 => self.preview_solo,
            ti => self.tracks.get(ti).map(|t| t.solo).unwrap_or(false),
        };
        if shift {
            match target {
                usize::MAX => self.master_solo = !current,
                t if t == usize::MAX - 1 => self.preview_solo = !current,
                ti => {
                    if let Some(t) = self.tracks.get_mut(ti) {
                        t.solo = !current;
                    }
                }
            }
            return;
        }
        self.preview_solo = false;
        self.master_solo = false;
        for t in &mut self.tracks {
            t.solo = false;
        }
        if !current {
            match target {
                usize::MAX => self.master_solo = true,
                t if t == usize::MAX - 1 => self.preview_solo = true,
                ti => {
                    if let Some(t) = self.tracks.get_mut(ti) {
                        t.solo = true;
                    }
                }
            }
        }
    }

    fn status_bar_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            // Status text is the primary feedback channel: always shown.
            let dirty = if self.is_dirty() { "● " } else { "" };
            let avail = ui.available_width();
            let text_w = (avail - 190.0).max(80.0);
            let resp = ui.add_sized(
                [text_w, 16.0],
                egui::Label::new(format!("{dirty}{}", self.status)).truncate(),
            );
            resp.on_hover_text(&self.status);
            let mem_mb = free_memory_mb();
            static DISK_MB: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
            let disk_mb = *DISK_MB.get_or_init(|| free_disk_mb("."));
            let fmt_mb = |mb: u64| {
                let s = mb.to_string();
                let mut out = String::new();
                for (i, c) in s.chars().enumerate() {
                    if i > 0 && (s.len() - i).is_multiple_of(3) {
                        out.push(',');
                    }
                    out.push(c);
                }
                out
            };
            let text = match (mem_mb, disk_mb) {
                (Some(mem), Some(disk)) => {
                    format!("{} MB free / {} MB disk", fmt_mb(mem), fmt_mb(disk))
                }
                (Some(mem), None) => format!("{} MB free", fmt_mb(mem)),
                _ => "memory n/a".to_string(),
            };
            ui.label(text)
                .on_hover_text("Free memory / free disk space");
        });
    }

    /// Kdenlive-style mixer strip: narrow dense channel with
    /// name/number on top, mute/solo/record/effects button row,
    /// balance slider, then a long fader with the stereo meter
    /// immediately beside it sharing the same travel. Clip dots
    /// sit above the meters (click resets), hovering the meter
    /// shows per-channel dB, middle/right-click (or double-click)
    /// on the fader resets it, and solo is exclusive unless
    /// Shift is held (additive) — the caller applies solo so it
    /// can clear the other strips. Scale numbers stay visible at
    /// every mixer width/count.
    #[allow(clippy::too_many_arguments)]
    fn mixer_strip_ui(
        ui: &mut egui::Ui,
        strip_w: f32,
        channel: &str,
        name: &str,
        // Unique per strip: egui IDs keyed by display name made
        // duplicate-named tracks (and a track named "Master")
        // share mute/solo/fader interaction state.
        strip_id: usize,
        volume: &mut f32,
        default_volume: f32,
        muted: &mut bool,
        solo: &mut bool,
        level: (f32, f32),
        meter: &mut gui_parity::MeterState,
        pan: Option<&mut f32>,
        armed: Option<&mut bool>,
        fx_enabled: bool,
    ) -> MixerStripAction {
        meter.update(level, 1.0 / 60.0);
        let mut action = MixerStripAction::default();
        let h = ui.available_height();
        let strip_w = strip_w.max(gui_layout::MIXER_STRIP_MIN_W);
        let compact = h < 200.0;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(strip_w, h), egui::Sense::hover());
        let pal = gui_theme::palette();
        let ink = pal.text;
        let painter = ui.painter_at(rect);
        let x0 = rect.left();
        let y0 = rect.top();
        let right = rect.right();
        // --- Channel number chip + name (top) ---
        let chip =
            egui::Rect::from_min_size(egui::pos2(x0 + 4.0, y0 + 2.0), egui::vec2(18.0, 16.0));
        painter.rect_filled(chip, 0.0, egui::Color32::from_rgb(143, 148, 170));
        painter.rect_stroke(
            chip,
            0.0,
            egui::Stroke::new(1.0_f32, gui_theme::remap(egui::Color32::from_gray(100))),
            egui::StrokeKind::Inside,
        );
        painter.text(
            chip.center(),
            egui::Align2::CENTER_CENTER,
            channel,
            egui::FontId::proportional(10.0),
            egui::Color32::WHITE,
        );
        let name_x = x0 + 25.0;
        let name_w = (right - name_x - 3.0).max(10.0);
        if name == "Master" {
            painter.rect_filled(
                egui::Rect::from_min_size(
                    egui::pos2(name_x - 2.0, y0 + 2.0),
                    egui::vec2(name_w + 2.0, 16.0),
                ),
                0.0,
                pal.selection_soft,
            );
        }
        let max_chars = (name_w / 6.0) as usize;
        let short_name: String = if name.chars().count() > max_chars.max(3) {
            format!(
                "{}…",
                name.chars()
                    .take(max_chars.saturating_sub(1).max(2))
                    .collect::<String>()
            )
        } else {
            name.to_string()
        };
        painter.text(
            egui::pos2(name_x, y0 + 4.0),
            egui::Align2::LEFT_TOP,
            short_name,
            egui::FontId::proportional(11.0),
            ink,
        );
        let name_rect = egui::Rect::from_min_max(
            egui::pos2(x0 + 2.0, y0 + 1.0),
            egui::pos2(right - 2.0, y0 + 19.0),
        );
        action.secondary = ui
            .interact(
                name_rect,
                ui.id().with(("mixer-name", strip_id)),
                egui::Sense::click(),
            )
            .on_hover_text(name)
            .secondary_clicked();
        // --- Button row: mute / solo / record-arm / effects ---
        let btn_y = y0 + 21.0;
        let btn_h = 16.0;
        let gap = 2.0;
        let btn_w = ((strip_w - 8.0 - gap * 3.0) / 4.0).max(12.0);
        let btn = |i: usize| {
            egui::Rect::from_min_size(
                egui::pos2(x0 + 4.0 + i as f32 * (btn_w + gap), btn_y),
                egui::vec2(btn_w, btn_h),
            )
        };
        let mute_resp = indent_btn(
            ui,
            &painter,
            btn(0),
            ui.id().with(("mixer-mute", strip_id)),
            ph::SPEAKER_X,
            12.0,
            if *muted {
                egui::Color32::from_rgb(200, 170, 0)
            } else {
                ink
            },
            *muted,
            "Mute (Z)",
        );
        if mute_resp.clicked() {
            *muted = !*muted;
        }
        let solo_resp = indent_btn(
            ui,
            &painter,
            btn(1),
            ui.id().with(("mixer-solo", strip_id)),
            "!",
            12.0,
            if *solo {
                egui::Color32::from_rgb(204, 51, 255)
            } else {
                ink
            },
            *solo,
            "Solo (X) — Shift+click for additive",
        );
        if solo_resp.clicked() {
            action.solo_shift = Some(ui.input(|i| i.modifiers.shift));
        }
        let arm_active = armed.as_deref().copied().unwrap_or(false);
        let arm_resp = indent_btn(
            ui,
            &painter,
            btn(2),
            ui.id().with(("mixer-arm", strip_id)),
            ph::RECORD,
            11.0,
            if arm_active {
                egui::Color32::from_rgb(220, 40, 40)
            } else if armed.is_some() {
                ink
            } else {
                pal.disabled_text
            },
            arm_active,
            if armed.is_some() {
                "Record arm"
            } else {
                "Record arm (tracks only)"
            },
        );
        if arm_resp.clicked() {
            if let Some(armed) = armed {
                *armed = !*armed;
            }
        }
        let fx_resp = indent_btn(
            ui,
            &painter,
            btn(3),
            ui.id().with(("mixer-fx", strip_id)),
            ph::FADERS,
            12.0,
            if fx_enabled { ink } else { pal.disabled_text },
            false,
            if fx_enabled {
                "Effects…"
            } else {
                "Effects (tracks/buses only)"
            },
        );
        if fx_resp.clicked() && fx_enabled {
            action.fx_clicked = true;
        }
        // --- Balance (pan) slider ---
        let bal_y = btn_y + btn_h + 4.0;
        if !compact {
            let gl = x0 + 7.0;
            let gr = right - 7.0;
            let cy = bal_y + 5.0;
            painter.line_segment(
                [egui::pos2(gl, cy), egui::pos2(gr, cy)],
                egui::Stroke::new(3.0_f32, gui_theme::remap(egui::Color32::from_gray(208))),
            );
            painter.line_segment(
                [
                    egui::pos2((gl + gr) / 2.0, cy - 4.0),
                    egui::pos2((gl + gr) / 2.0, cy + 4.0),
                ],
                egui::Stroke::new(1.0_f32, ink),
            );
            let pan_val = pan.as_deref().copied().unwrap_or(0.0);
            let thumb = egui::Rect::from_center_size(
                egui::pos2(gl + (pan_val + 1.0) / 2.0 * (gr - gl), cy),
                egui::vec2(7.0, 11.0),
            );
            painter.rect_filled(thumb, 0.0, pal.face);
            painter.rect_stroke(
                thumb,
                0.0,
                egui::Stroke::new(1.0_f32, gui_theme::remap(egui::Color32::from_gray(100))),
                egui::StrokeKind::Inside,
            );
            if let Some(pan) = pan {
                let resp = ui
                    .interact(
                        egui::Rect::from_min_max(
                            egui::pos2(gl - 3.0, bal_y),
                            egui::pos2(gr + 3.0, bal_y + 11.0),
                        ),
                        ui.id().with(("mixer-pan", strip_id)),
                        egui::Sense::click_and_drag(),
                    )
                    .on_hover_text(format!(
                        "Balance {:.0} (double/middle-click centres)",
                        *pan * 100.0
                    ));
                if resp.double_clicked() || resp.middle_clicked() {
                    *pan = 0.0;
                } else if resp.dragged() || resp.clicked() {
                    if let Some(pos) = resp.interact_pointer_pos() {
                        *pan = (((pos.x - gl) / (gr - gl)).clamp(0.0, 1.0) * 2.0 - 1.0)
                            .clamp(-1.0, 1.0);
                    }
                }
            }
        }
        // --- Fader + stereo meter sharing one travel ---
        let meter_top = if compact { y0 + 46.0 } else { bal_y + 16.0 };
        let meter_bottom = (rect.bottom() - 17.0).max(meter_top + 30.0);
        // Meters anchored to the right edge with padding so the
        // right bar can never clip; fader on the left.
        let meter_w = 7.0;
        let meter_gap = 2.0;
        let right_meter_x = right - 5.0 - meter_w;
        let left_meter_x = right_meter_x - meter_gap - meter_w;
        let fader_x = x0 + 15.0;
        // Clip dots above each meter, latching red, click resets.
        for (i, mx) in [left_meter_x, right_meter_x].iter().enumerate() {
            let centre = egui::pos2(mx + meter_w / 2.0, meter_top - 6.0);
            let clip = if i == 0 { meter.clip.0 } else { meter.clip.1 };
            let dot_rect = egui::Rect::from_center_size(centre, egui::vec2(11.0, 11.0));
            let resp = ui
                .interact(
                    dot_rect,
                    ui.id().with(("mixer-clip", strip_id, i)),
                    egui::Sense::click(),
                )
                .on_hover_text(if clip {
                    "Clipped (click to reset)"
                } else {
                    "Clip indicator"
                });
            if resp.clicked() {
                if i == 0 {
                    meter.clip.0 = false;
                } else {
                    meter.clip.1 = false;
                }
            }
            let fill = if clip {
                egui::Color32::from_rgb(255, 0, 0)
            } else {
                pal.meter_unlit
            };
            painter.circle_filled(centre, 3.5, fill);
            painter.circle_stroke(
                centre,
                3.5,
                egui::Stroke::new(1.0_f32, gui_theme::remap(egui::Color32::from_gray(100))),
            );
        }
        // Meter bars (draw_meter's own clip box is suppressed by
        // giving it the bar area only via a thin top slice: use
        // the parity drawer on the full rect but dots above are
        // the user-facing clip indicator; clicking bar also resets).
        for (i, mx) in [left_meter_x, right_meter_x].iter().enumerate() {
            let bar = egui::Rect::from_min_max(
                egui::pos2(*mx, meter_top),
                egui::pos2(mx + meter_w, meter_bottom),
            );
            let peak = if i == 0 { level.0 } else { level.1 };
            let hold = if i == 0 {
                meter.peak_hold.0
            } else {
                meter.peak_hold.1
            };
            let clip = if i == 0 {
                &mut meter.clip.0
            } else {
                &mut meter.clip.1
            };
            gui_parity::draw_meter(
                ui,
                bar,
                gui_parity::meter_db(peak),
                gui_parity::meter_db(hold),
                clip,
            );
        }
        // Hover over meters: per-channel dB.
        let hover_rect = egui::Rect::from_min_max(
            egui::pos2(left_meter_x - 2.0, meter_top - 12.0),
            egui::pos2(right - 2.0, meter_bottom),
        );
        let db_of = |v: f32| {
            if v <= 0.000_1 {
                "-Inf".to_string()
            } else {
                format!("{:.1}", 20.0 * v.log10())
            }
        };
        ui.interact(
            hover_rect,
            ui.id().with(("mixer-hover", strip_id)),
            egui::Sense::hover(),
        )
        .on_hover_text(format!(
            "{name}\nL {} dB   R {} dB\nFader {} dB",
            db_of(level.0),
            db_of(level.1),
            db_label(*volume)
        ));
        // Scale ticks against the meters; numbers only when not crowded.
        let bar_top = meter_top + 13.0;
        let bar_h = meter_bottom - bar_top;
        for db in [0, 6, 12, 18, 24, 30, 36, 42, 48, 54] {
            let y = bar_top + bar_h * (db as f32 + 3.0) / 60.0;
            if y > meter_bottom - 2.0 {
                continue;
            }
            let tick = egui::Stroke::new(1.0_f32, ink);
            painter.line_segment(
                [
                    egui::pos2(left_meter_x - 3.0, y),
                    egui::pos2(left_meter_x - 1.0, y),
                ],
                tick,
            );
            painter.text(
                egui::pos2(left_meter_x - 5.0, y),
                egui::Align2::RIGHT_CENTER,
                format!("{db}"),
                egui::FontId::proportional(8.0),
                ink,
            );
        }
        // Fader groove + thumb sharing the meter travel.
        painter.line_segment(
            [
                egui::pos2(fader_x, meter_top),
                egui::pos2(fader_x, meter_bottom),
            ],
            egui::Stroke::new(3.0_f32, gui_theme::remap(egui::Color32::from_gray(192))),
        );
        // Unity tick.
        let unity_y = meter_bottom - volume_to_fader_pos(1.0) * (meter_bottom - meter_top);
        painter.line_segment(
            [
                egui::pos2(fader_x - 6.0, unity_y),
                egui::pos2(fader_x + 6.0, unity_y),
            ],
            egui::Stroke::new(1.0_f32, ink),
        );
        let pos = volume_to_fader_pos(*volume);
        let thumb = egui::Rect::from_center_size(
            egui::pos2(fader_x, meter_bottom - pos * (meter_bottom - meter_top)),
            egui::vec2(20.0, 12.0),
        );
        painter.rect_filled(thumb, 0.0, pal.face);
        painter.rect_stroke(
            thumb,
            0.0,
            egui::Stroke::new(1.0_f32, gui_theme::remap(egui::Color32::from_gray(100))),
            egui::StrokeKind::Inside,
        );
        painter.line_segment(
            [
                egui::pos2(thumb.left() + 2.0, thumb.center().y),
                egui::pos2(thumb.right() - 2.0, thumb.center().y),
            ],
            egui::Stroke::new(1.0_f32, gui_theme::remap(egui::Color32::from_gray(160))),
        );
        let resp = ui
            .interact(
                egui::Rect::from_min_max(
                    egui::pos2(x0 + 2.0, meter_top - 6.0),
                    egui::pos2(fader_x + 13.0, meter_bottom + 6.0),
                ),
                ui.id().with(("mixer-fader", strip_id)),
                egui::Sense::click_and_drag(),
            )
            .on_hover_text(format!(
                "{} dB (middle/right/double-click resets)",
                db_label(*volume)
            ));
        if resp.double_clicked() || resp.middle_clicked() || resp.secondary_clicked() {
            *volume = default_volume;
        } else if resp.dragged() || resp.clicked() {
            if let Some(p) = resp.interact_pointer_pos() {
                let f = ((meter_bottom - p.y) / (meter_bottom - meter_top)).clamp(0.0, 1.0);
                *volume = fader_pos_to_volume(f);
            }
        }
        // Bottom dB readout, centred under fader+meters, clamped.
        let label = db_label(*volume);
        let w = painter
            .layout_no_wrap(label.clone(), egui::FontId::proportional(9.0), ink)
            .size()
            .x;
        let cx = ((fader_x + right_meter_x + meter_w) / 2.0)
            .clamp(rect.left() + w / 2.0 + 1.0, rect.right() - w / 2.0 - 2.0);
        painter.text(
            egui::pos2(cx, meter_bottom + 3.0),
            egui::Align2::CENTER_TOP,
            label,
            egui::FontId::proportional(9.0),
            ink,
        );
        painter.line_segment(
            [
                egui::pos2(rect.right() - 0.5, y0 + 2.0),
                egui::pos2(rect.right() - 0.5, rect.bottom() - 2.0),
            ],
            egui::Stroke::new(1.0_f32, pal.separator),
        );
        action
    }

    fn chopper_ui(&mut self, ui: &mut egui::Ui, footer_reserve: f32) {
        self.chopper_focused = ui.ui_contains_pointer();
        let ti = self.chopper_track_index();
        let (title, source, loop_beats) = self
            .tracks
            .get(ti)
            .map(|t| (t.name.clone(), t.source.clone(), t.loop_beats))
            .unwrap_or_default();
        // Seed duration/beats/peaks when the chopper target changes.
        // Markers come from the track's persisted per-source set.
        let key = format!("{ti}:{source}");
        if self.chopper_source != key {
            self.chopper_source = key;
            self.chopper.slices = self.seed_chopper_slices(ti, &source);
            self.chopper_slices = self.chopper.slices.clone();
            self.chopper.forget_source_cache();
            self.chopper.beats_per_bar = self.per_bar() as u32;
            match load_source(&source) {
                Some(wav) => {
                    self.chopper
                        .set_source(wav.duration_seconds() as f32, loop_beats);
                    let (left, right) = stereo_peaks(&wav, 1024);
                    self.peaks.insert(source.clone(), left);
                    self.peaks_right.insert(source.clone(), right);
                }
                None => self.chopper.set_source(0.0, loop_beats),
            }
        }
        self.chopper.beats_per_bar = self.per_bar() as u32;
        let peaks = self.peaks.get(&source).cloned().unwrap_or_default();
        let peaks_right = self.peaks_right.get(&source).cloned();
        let prev_slices = self.chopper.slices.clone();
        let action = gui_parity::show_chopper(
            ui,
            &mut self.chopper,
            &title,
            &peaks,
            peaks_right.as_deref(),
            footer_reserve,
        );
        self.chopper_slices = self.chopper.slices.clone();
        self.chopper_selected = self.chopper.selected;
        if self.chopper.slices != prev_slices {
            // Marker edit (drag/buttons): persist on the track.
            // SlicesChanged below still pushes the pre-edit undo.
            let slices = self.chopper.slices.clone();
            self.persist_chopper_slices(ti, &source, &slices);
        }
        if let Some(action) = action {
            self.handle_chopper_action(action, prev_slices);
        }
    }

    fn open_event_props(&mut self, ti: usize, ei: usize) {
        if let Some(track) = self.tracks.get(ti) {
            if let Some(ev) = track.events.get(ei) {
                self.dialog_state.event = gui_dialogs::EventPropsState {
                    track_name: track.name.clone(),
                    event_index: ei,
                    start: ev.start as f64,
                    length: ev.length as f64,
                    source_start_samples: (ev.source_start as f64 * 60.0 / self.bpm * SR as f64)
                        as i64,
                    pitch_semitones: track.pitch_shift,
                    quick_fade: track.quick_fade,
                    gain_db: 20.0 * track.clip_gain.max(0.001).log10(),
                    track_kind: track.kind.clone(),
                    root_note: track
                        .root_note
                        .map(|r| gui_dialogs::key_name(r as i32).to_string())
                        .unwrap_or_else(|| "None".into()),
                    tempo_bpm: track.detected_bpm.unwrap_or(0.0) as f32,
                    beats: track.loop_beats,
                };
                self.show_event_props = true;
            }
        }
    }

    /// Conformed preview samples for one Explorer file, honouring
    /// the Other-tab preview length/repeats.
    fn preview_samples(&self, path: &str) -> Option<Vec<f32>> {
        let wav = load_source(path)?;
        let root = wav.loop_meta.as_ref().and_then(|m| m.meta.root_note);
        let mut shift = self.key_shift;
        if let Some(root) = root {
            let diff = (self.key_root - root as i32).rem_euclid(12);
            shift += (if diff > 6 { diff - 12 } else { diff }) as f64;
        }
        let conformed = conform(&wav, self.bpm, shift);
        // Preview length/repeats from the Other preferences tab.
        let kind = match wav.loop_meta.as_ref().map(|m| m.meta.track_type) {
            Some(alkali_core::TrackType::OneShot) => "oneshot",
            Some(alkali_core::TrackType::BeatMapped) => "beatmapped",
            _ => "loop",
        };
        let plan = self.dialog_state.prefs.preview_plan(
            kind,
            conformed.duration_seconds(),
            self.bpm,
            self.per_bar() as f64,
        );
        let cap_frames = ((plan.max_seconds.min(120.0) * SR as f64) as usize).max(1);
        let mut samples: Vec<f32> = Vec::new();
        for _ in 0..plan.repeats.max(1) {
            samples.extend_from_slice(&conformed.samples);
            if samples.len() / 2 >= cap_frames {
                break;
            }
        }
        samples.truncate(cap_frames * 2);
        Some(samples)
    }

    fn preview_media(&mut self, path: &str) {
        if alkali_project::is_legacy_project_path(path) {
            self.status = "Legacy project: double-click to open".into();
            return;
        }
        match self.preview_samples(path) {
            Some(samples) => self.play_preview_samples(samples, false, "Previewing"),
            None => self.status = format!("Preview: cannot load {path}"),
        }
    }

    fn add_media_track(&mut self, path: &str) {
        if alkali_project::is_legacy_project_path(path) {
            // Explorer double-click / Enter on a legacy project
            // opens it (with unsaved-changes confirm), not a track.
            self.open_project_path(path.to_string());
            return;
        }
        let lower = path.to_lowercase();
        if lower.ends_with(".mid") || lower.ends_with(".midi") {
            self.add_media_as(path, "midi");
            return;
        }
        if is_video_path(path) {
            self.add_media_as(path, "video");
            return;
        }
        // Classify by length using the Audio preferences loop range.
        let kind = load_source(path)
            .map(|wav| {
                self.dialog_state
                    .prefs
                    .classify_import(wav.duration_seconds() as f32)
                    .kind_str()
            })
            .unwrap_or("loop");
        self.add_media_as(path, kind);
    }

    fn per_bar(&self) -> f32 {
        ((self.time_sig_num * 4) / self.time_sig_den.max(1)).max(1) as f32
    }

    fn project_display_name(&self) -> String {
        if !self.project_title.trim().is_empty() {
            return self.project_title.trim().to_string();
        }
        std::path::Path::new(&self.project_path)
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Project".into())
    }

    /// Copy preference effects into live app state. Called once at
    /// startup (persist=false) and on Preferences OK/Apply
    /// (persist=true, which also writes the settings file with the
    /// embedded preferences).
    fn apply_prefs_effects(&mut self, persist: bool) {
        self.dialog_state.prefs.normalize();
        let fx = self.dialog_state.prefs.effects();
        // Prefs carry the full mode; effects() derives it from
        // theme_light for old settings, and set_theme_mode keeps
        // prefs in sync so unrelated calls (grid spacing, quick
        // fade, ...) re-apply the same mode instead of clobbering.
        self.set_theme_mode(gui_theme::ThemeMode::from_str(&fx.theme_mode));
        self.snap_enabled = fx.snap_enabled;
        self.snap_grid_only = fx.snap_grid_only;
        self.grid_snap = self.dialog_state.prefs.grid_beats(self.per_bar());
        self.ripple = fx.ripple_edits;
        self.lock_envelopes = fx.lock_envelopes_to_events;
        self.realtime_midi = fx.enable_realtime_midi;
        self.autosave_interval = fx.autosave_interval;
        self.undo_limit = fx.undo_limit;
        self.confirm_media_delete = fx.confirm_media_delete;
        alkali_audiofile::set_decoded_audio_limit_gb(fx.decoded_audio_limit_gb);
        self.tempo_min_bpm = fx.tempo_min_bpm;
        self.tempo_max_bpm = fx.tempo_max_bpm;
        self.midi_input_channel = fx.midi_input_channel;
        self.draw_event_contents = fx.draw_event_contents;
        self.ext.device.output_device = fx.playback_device.clone().unwrap_or_default();
        self.ext.device.input_device = fx.record_device.clone().unwrap_or_default();
        self.ext.device.sample_rate = fx.sample_rate;
        self.ext.device.buffer_frames = fx.buffer_frames;
        self.ext.device.latency_ms = fx.latency_offset_ms;
        self.ext.recent_limit = fx.recent_limit.unwrap_or(0);
        self.ext.recent.truncate(self.ext.recent_limit);
        self.ext.prefs = self.dialog_state.prefs.clone();
        // Wiring: detected editors + disabled-instrument filter.
        self.refresh_detected_editors();
        self.ext.full_c.plugin_chooser.disabled_instruments = fx.disabled_instruments.clone();
        if persist {
            // Tempo prefs bound the drag field only; never snap the
            // project tempo into range on Apply.
            self.ext.persist();
        }
    }

    /// Refresh the device/port lists shown in Preferences. Instrument
    /// scanning only happens when asked (it loads plug-in bundles).
    fn refresh_prefs_lists(&mut self, scan_instruments: bool) {
        self.prefs_audio_inputs = alkali_engine::list_input_devices()
            .into_iter()
            .map(|d| d.name)
            .collect();
        self.prefs_audio_outputs = alkali_engine::list_output_devices()
            .into_iter()
            .map(|d| d.name)
            .collect();
        let (midi_in, midi_out) = alkali_midi::list_ports();
        self.prefs_midi_inputs = midi_in;
        self.prefs_midi_outputs = midi_out;
        if scan_instruments {
            self.rescan_instruments();
        }
    }

    /// Rescan plug-ins (standard locations plus the preference search
    /// folders) into the Preferences instrument list and the plug-in
    /// chooser's entry list.
    fn rescan_instruments(&mut self) {
        use gui_ext::gui_full_c as full_c;
        let mut report = full_c::scan_all_plugins();
        // Preference search folders: one level of .clap/.vst3 bundles.
        for dir in self.dialog_state.prefs.plugin_paths() {
            let Ok(entries) = std::fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let lower = path.to_string_lossy().to_lowercase();
                if lower.ends_with(".clap") {
                    match alkali_plugins::describe_bundle(&path) {
                        Ok(infos) => report
                            .entries
                            .extend(infos.iter().map(full_c::PluginEntry::from_clap)),
                        Err(e) => report.errors.push(format!("{}: {e}", path.display())),
                    }
                } else if lower.ends_with(".vst3") {
                    let name = path
                        .file_stem()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "Plug-in".into());
                    let is_instrument = alkali_plugins::is_vst3_instrument(&path);
                    report.entries.push(full_c::PluginEntry {
                        category: full_c::infer_category(&name, is_instrument).into(),
                        name,
                        vendor: String::new(),
                        path: path.to_string_lossy().into_owned(),
                        id: String::new(),
                        format: full_c::PluginFormat::Vst3,
                        is_instrument,
                        automatable: true,
                    });
                }
            }
        }
        report.entries = full_c::dedup_entries(report.entries);
        self.prefs_instruments = report
            .entries
            .iter()
            .filter(|e| e.is_instrument)
            .map(|e| gui_dialogs::InstrumentInfo {
                name: e.name.clone(),
                vendor: e.vendor.clone(),
                location: e.path.clone(),
            })
            .collect();
        let found = self.prefs_instruments.len();
        let errors = report.errors.len();
        self.ext.full_c.plugin_chooser.entries = report.entries;
        self.ext.full_c.plugin_chooser.errors = report.errors;
        self.ext.full_c.plugin_chooser.scanned = true;
        self.status = format!("Plug-in scan: {found} instruments, {errors} errors");
    }

    /// Add a media file as a new track of the given kind
    /// ("loop" | "oneshot" | "beatmapped" | "midi" | "video").
    fn add_media_as(&mut self, path: &str, kind: &str) {
        let name = std::path::Path::new(path)
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Loop".into());
        let colors = [
            [89, 115, 168],
            [124, 52, 65],
            [89, 156, 168],
            [93, 65, 129],
            [51, 137, 124],
        ];
        let color = colors[self.tracks.len() % colors.len()];
        let lower = path.to_lowercase();
        if kind == "midi" || lower.ends_with(".mid") || lower.ends_with(".midi") {
            let Some(midi) = std::fs::read(path)
                .ok()
                .and_then(|b| alkali_midi::parse_smf(&b))
            else {
                self.status = format!("Add MIDI track: cannot parse {path}");
                return;
            };
            let len = (midi.beats.ceil() as f32).clamp(4.0, TOTAL_BEATS);
            self.push_undo();
            let mut track = blank_track(&name, "midi", color);
            track.source = path.to_string();
            track.events = vec![Event::new(0.0, len)];
            track.loop_beats = len;
            track.detected_bpm = midi.tempo_bpm;
            track.midi_channel = 0;
            self.tracks.push(track);
            self.current_track = self.tracks.len() - 1;
            self.selected = Some((self.current_track, 0));
            self.status = format!("MIDI track added: {} notes", midi.notes.len());
            return;
        }
        if kind == "video" || is_video_path(path) {
            self.push_undo();
            let mut track = blank_track(&name, "video", color);
            track.source = path.to_string();
            track.events = vec![Event::new(0.0, self.project_beats())];
            self.tracks.push(track);
            self.current_track = self.tracks.len() - 1;
            self.video_path = path.to_string();
            self.status = "Video track added".into();
            return;
        }
        let wav = match load_source_result(path) {
            Ok(wav) => wav,
            Err(detail) => {
                self.status = format!("Add to Project: {detail}");
                return;
            }
        };
        let mut track = blank_track(&name, kind, color);
        track.source = path.to_string();
        track.quick_fade = self.dialog_state.prefs.quick_fade_edges;
        let mut beats = wav
            .loop_meta
            .as_ref()
            .map(|m| m.meta.beats as f32)
            .unwrap_or_else(|| {
                // Untagged: derive from duration at project tempo,
                // snapped to whole beats (min 1).
                ((wav.duration_seconds() * self.bpm / 60.0) as f32)
                    .round()
                    .clamp(1.0, 512.0)
            });
        if let Some(meta) = &wav.loop_meta {
            track.root_note = meta.meta.root_note;
            track.detected_bpm = Some(meta.meta.tempo);
        }
        match kind {
            "oneshot" => {
                beats = (wav.duration_seconds() * self.bpm / 60.0) as f32;
                beats = beats.clamp(0.25, self.project_beats());
            }
            "beatmapped" => {
                if track.detected_bpm.is_none() {
                    if let Some((bpm, _sure, map)) = beat_map(&wav) {
                        track.detected_bpm = Some(bpm);
                        beats = (wav.duration_seconds() * bpm / 60.0) as f32;
                        track.beat_map = map;
                    } else {
                        beats = (wav.duration_seconds() * self.bpm / 60.0) as f32;
                    }
                } else {
                    beats = (wav.duration_seconds() * track.detected_bpm.unwrap_or(self.bpm) / 60.0)
                        as f32;
                }
                beats = beats.clamp(1.0, 512.0);
            }
            _ => {}
        }
        track.loop_beats = beats.max(0.25);
        let mut event = Event::new(0.0, track.loop_beats);
        event.fade_curve = self.dialog_state.prefs.default_fade_curve.clone();
        track.events = vec![event];
        self.push_undo();
        self.tracks.push(track);
        self.current_track = self.tracks.len() - 1;
        self.selected = Some((self.current_track, 0));
        self.status = format!("Track added as {kind} at beat 0 ({beats:.2} beats)");
    }

    /// Add media dropped at a timeline position: onto an existing
    /// track row (event at snapped beat) or as a new track below.
    fn add_media_at(&mut self, path: &str, target: Option<(usize, f32)>) {
        if alkali_project::is_legacy_project_path(path) {
            self.open_project_path(path.to_string());
            return;
        }
        let Some((ti, beat)) = target else {
            self.add_media_track(path);
            return;
        };
        if ti >= self.tracks.len() {
            self.add_media_track(path);
            let limit = self.project_beats();
            if let Some(track) = self.tracks.last_mut() {
                if let Some(ev) = track.events.first_mut() {
                    ev.start = beat.clamp(0.0, limit);
                }
            }
            self.status = format!("Track added at beat {beat:.2}");
            return;
        }
        // Existing track: point it at the media if empty, else just
        // paint an event of the media's loop length at the drop beat.
        let before = self.tracks.len();
        self.add_media_track(path);
        if self.tracks.len() > before {
            let added = self.tracks.pop().expect("just added");
            let len = added
                .events
                .first()
                .map(|e| e.length)
                .unwrap_or(added.loop_beats);
            if self.tracks[ti].source.is_empty()
                || ["chords", "drums", "bass"].contains(&self.tracks[ti].source.as_str())
                    && self.tracks[ti].events.is_empty()
            {
                self.tracks[ti].source = added.source.clone();
                self.tracks[ti].kind = added.kind.clone();
                self.tracks[ti].loop_beats = added.loop_beats;
                self.tracks[ti].soundfont = added.soundfont.clone();
            }
            let start = beat.clamp(0.0, (self.project_beats() - 0.25).max(0.0));
            self.tracks[ti].events.push(Event::new(start, len));
            self.tracks[ti].events.sort_by(|a, b| {
                a.start
                    .partial_cmp(&b.start)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            let ei = self.tracks[ti]
                .events
                .iter()
                .position(|e| (e.start - start).abs() < 0.001)
                .unwrap_or(0);
            self.current_track = ti;
            self.selected = Some((ti, ei));
            self.status = format!(
                "Added {} to track {} at beat {start:.2}",
                added.name,
                ti + 1
            );
        }
    }
    fn drop_target_at(&self, pos: egui::Pos2) -> Option<Option<(usize, f32)>> {
        let (grid_x, px_per_beat, view_start, rows, grid_rect) = self.drop_geometry.as_ref()?;
        if !grid_rect.contains(pos) || pos.x < *grid_x {
            return None;
        }
        let raw = view_start + (pos.x - grid_x) / px_per_beat.max(0.01);
        let beat = if self.snap_enabled {
            self.snap_beat_app(raw, self.project_beats())
        } else {
            raw.clamp(0.0, self.project_beats())
        };
        for (i, (top, h)) in rows.iter().enumerate() {
            if pos.y >= *top && pos.y < top + h {
                return Some(Some((i, beat)));
            }
        }
        // Below last row: new track at beat.
        Some(Some((usize::MAX, beat)))
    }

    /// Apply the outcome of an Explorer delete/rename to app state:
    /// selection, peak caches, and every track source path.
    fn handle_explorer_action(&mut self, action: gui_explorer_full::ExplorerAction) {
        use gui_explorer_full::ExplorerAction;
        match action {
            ExplorerAction::Deleted(path) => {
                let path = path.to_string_lossy().into_owned();
                if self.explorer_selected.as_deref() == Some(path.as_str()) {
                    self.explorer_selected = None;
                }
                self.peaks.remove(&path);
                self.peaks_right.remove(&path);
                self.status = format!("Deleted {path}");
            }
            ExplorerAction::DeleteFailed { path, error } => {
                self.status = format!("Delete {} failed: {error}", path.display());
            }
            ExplorerAction::Renamed { from, to } => {
                let from = from.to_string_lossy().into_owned();
                let to = to.to_string_lossy().into_owned();
                for track in &mut self.tracks {
                    if track.source == from {
                        track.source = to.clone();
                    }
                    if track.soundfont == from {
                        track.soundfont = to.clone();
                    }
                    for take in &mut track.takes {
                        if *take == from {
                            *take = to.clone();
                        }
                    }
                }
                if self.explorer_selected.as_deref() == Some(from.as_str()) {
                    self.explorer_selected = Some(to.clone());
                }
                if self.video_path == from {
                    self.video_path = to.clone();
                }
                if let Some(peaks) = self.peaks.remove(&from) {
                    self.peaks.insert(to.clone(), peaks);
                }
                if let Some(peaks) = self.peaks_right.remove(&from) {
                    self.peaks_right.insert(to.clone(), peaks);
                }
                self.status = format!("Renamed to {to}");
            }
            ExplorerAction::RenameFailed { path, error } => {
                self.status = format!("Rename {} failed: {error}", path.display());
            }
            ExplorerAction::Cancelled => {
                self.status = "Cancelled".into();
            }
        }
    }

    /// Play stereo samples once (or looped) through the preview
    /// path, on its own stream mixed by the device alongside any
    /// timeline playback.
    fn play_preview_samples(&mut self, samples: Vec<f32>, looped: bool, label: &str) {
        let frames = samples.len() / 2;
        if frames == 0 {
            self.status = format!("{label}: nothing to play");
            return;
        }
        let mut mixer = alkali_engine::BlockMixer::new(SR);
        if looped {
            mixer.loop_region = Some((0, frames));
        }
        mixer.add_track(alkali_engine::MixTrack::new(std::sync::Arc::from(
            samples.into_boxed_slice(),
        )));
        // Separate preview stream: timeline playback (self.player)
        // and its playhead offset are left exactly as they were.
        match alkali_engine::StreamingPlayer::start_mixer_with_settings_ring(
            &self.ext.device.to_engine(),
            self.ring_frames(),
            mixer,
            0,
        ) {
            Ok(p) => {
                self.ext.preview_player = Some(p);
                self.status = format!("{label} (Stop Preview button stops it)");
            }
            Err(e) => self.status = format!("{label} unavailable: {e}"),
        }
    }

    /// Play `start_secs..end_secs` of a wav, optionally with metronome
    /// clicks on the beat grid (`(downbeat_secs, tempo_bpm)`).
    fn play_wav_slice(
        &mut self,
        wav: &Wav,
        start_secs: f64,
        end_secs: f64,
        metronome: Option<(f64, f64)>,
        label: &str,
    ) {
        let ch = wav.channels.max(1) as usize;
        let sr = wav.sample_rate.max(1) as f64;
        let start_frame = (start_secs.max(0.0) * sr) as usize;
        let end_frame = ((end_secs.max(start_secs) * sr) as usize).min(wav.frames());
        if end_frame <= start_frame {
            self.status = format!("{label}: empty slice");
            return;
        }
        // Extract as stereo, resampling naively to the project rate.
        let out_frames = ((end_frame - start_frame) as f64 * SR as f64 / sr) as usize;
        let mut samples = vec![0.0f32; out_frames * 2];
        for f in 0..out_frames {
            let src = start_frame + (f as f64 * sr / SR as f64) as usize;
            let base = src.min(wav.frames().saturating_sub(1)) * ch;
            let l = wav.samples.get(base).copied().unwrap_or(0.0);
            let r = if ch > 1 {
                wav.samples.get(base + 1).copied().unwrap_or(l)
            } else {
                l
            };
            samples[f * 2] = l;
            samples[f * 2 + 1] = r;
        }
        if let Some((downbeat, bpm)) = metronome {
            if bpm > 0.0 {
                let beat_secs = 60.0 / bpm;
                let mut t = downbeat;
                while t < start_secs {
                    t += beat_secs;
                }
                while t < end_secs {
                    let at = ((t - start_secs) * SR as f64) as usize;
                    let accent =
                        ((t - downbeat) / beat_secs).round() as i64 % self.per_bar() as i64 == 0;
                    let freq = if accent { 2000.0 } else { 1200.0 };
                    for i in 0..(SR as usize / 33) {
                        let frame = at + i;
                        if frame >= out_frames {
                            break;
                        }
                        let env = 1.0 - i as f32 / (SR as f32 / 33.0);
                        let click = (2.0 * std::f32::consts::PI * freq * i as f32 / SR as f32)
                            .sin()
                            * 0.35
                            * env;
                        samples[frame * 2] += click;
                        samples[frame * 2 + 1] += click;
                    }
                    t += beat_secs;
                }
            }
        }
        self.play_preview_samples(samples, false, label);
    }

    /// Audition a pitch on the current track, auto note-off shortly after.
    fn audition_pitch(&mut self, pitch: u8, velocity: u8) {
        if let Some((old, _)) = self.audition_off.take() {
            if old != pitch {
                self.audition_note_off(old);
            }
        }
        self.audition_note(self.current_track, pitch, velocity);
        self.audition_off = Some((
            pitch,
            std::time::Instant::now() + std::time::Duration::from_millis(450),
        ));
    }

    fn chopper_track_index(&self) -> usize {
        self.selected
            .map(|(ti, _)| ti)
            .unwrap_or(self.current_track)
            .min(self.tracks.len().saturating_sub(1))
    }

    fn handle_chopper_action(&mut self, action: gui_parity::ChopperAction, prev_slices: Vec<f32>) {
        use gui_parity::ChopperAction;
        let ti = self.chopper_track_index();
        match action {
            ChopperAction::Audition {
                segment,
                start_secs,
                end_secs,
                ..
            } => {
                let source = self
                    .tracks
                    .get(ti)
                    .map(|t| t.source.clone())
                    .unwrap_or_default();
                match load_source(&source) {
                    Some(wav) => self.play_wav_slice(
                        &wav,
                        start_secs as f64,
                        end_secs as f64,
                        None,
                        &format!("Auditioning slice {}", segment + 1),
                    ),
                    None => self.status = "Chopper: source is not loadable audio".into(),
                }
            }
            ChopperAction::StopAudition => {
                // Preview stream only; timeline playback keeps going.
                self.stop_preview();
                self.status = "Chopper audition stopped".into();
            }
            ChopperAction::InsertSlice {
                segment,
                start_frac,
                end_frac,
                ..
            } => {
                if ti >= self.tracks.len() {
                    return;
                }
                let (base_len, base_off) = match self.selected {
                    Some((sti, ei)) if sti == ti => self.tracks[ti]
                        .events
                        .get(ei)
                        .map(|ev| (ev.length, ev.source_start))
                        .unwrap_or((self.tracks[ti].loop_beats, 0.0)),
                    _ => (self.tracks[ti].loop_beats, 0.0),
                };
                self.push_undo();
                let mut event = Event::new(
                    self.cursor_beat,
                    ((end_frac - start_frac) * base_len).max(0.0625),
                );
                event.source_start = base_off + start_frac * base_len;
                event.fade_curve = self.dialog_state.prefs.default_fade_curve.clone();
                let start = event.start;
                self.tracks[ti].events.push(event);
                self.tracks[ti].events.sort_by(|a, b| {
                    a.start
                        .partial_cmp(&b.start)
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
                if let Some(ei) = self.tracks[ti]
                    .events
                    .iter()
                    .position(|e| (e.start - start).abs() < 0.001)
                {
                    self.selected = Some((ti, ei));
                }
                self.status = format!(
                    "Inserted slice {} at beat {:.2}",
                    segment + 1,
                    self.cursor_beat
                );
            }
            ChopperAction::ChopToEvents(_) => {
                let Some((sti, ei)) = self.selected else {
                    self.status = "Select an event to chop".into();
                    return;
                };
                if sti >= self.tracks.len() || ei >= self.tracks[sti].events.len() {
                    self.status = "Select an event to chop".into();
                    return;
                }
                self.push_undo();
                let ev = self.tracks[sti].events.remove(ei);
                let segments = self.chopper.chop_events_for_event(ev.start, ev.length);
                let count = segments.len();
                for (i, seg) in segments.iter().enumerate() {
                    let mut e = ev.clone();
                    e.start = seg.start_beat;
                    e.length = seg.length_beats.max(0.0625);
                    e.source_start = ev.source_start + seg.source_offset_beats;
                    if i > 0 {
                        e.fade_in = 0.0;
                    }
                    if i + 1 < count {
                        e.fade_out = 0.0;
                    }
                    self.tracks[sti].events.push(e);
                }
                self.tracks[sti].events.sort_by(|a, b| {
                    a.start
                        .partial_cmp(&b.start)
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
                self.selected = self.tracks[sti]
                    .events
                    .iter()
                    .position(|e| (e.start - ev.start).abs() < 0.001)
                    .map(|i| (sti, i));
                self.status = format!("Event chopped into {count} slices");
            }
            ChopperAction::SlicesChanged => {
                self.chopper_slice_undo.push(prev_slices.clone());
                if self.chopper_slice_undo.len() > 100 {
                    self.chopper_slice_undo.remove(0);
                }
                // Undo snapshot must hold the pre-edit markers, so
                // briefly restore them on the track, snapshot, then
                // persist the new set.
                let source = self
                    .tracks
                    .get(ti)
                    .map(|t| t.source.clone())
                    .unwrap_or_default();
                let new_slices = self.chopper.slices.clone();
                self.persist_chopper_slices(ti, &source, &prev_slices);
                self.push_undo();
                self.persist_chopper_slices(ti, &source, &new_slices);
                self.status = format!("{} slice markers", self.chopper.slices.len());
            }
        }
        self.chopper_slices = self.chopper.slices.clone();
        self.chopper_selected = self.chopper.selected;
    }

    /// Open the beat-map wizard for a track, seeded with any existing
    /// beat map / detected tempo or a fresh estimate.
    fn open_beat_map_wizard_track(&mut self, ti: usize) {
        let Some(track) = self.tracks.get(ti) else {
            return;
        };
        let source = track.source.clone();
        let name = track.name.clone();
        let existing = (track.detected_bpm, track.beat_map.first().copied());
        let Some(wav) = load_source(&source) else {
            self.status = "Beat Map Wizard: track source is not loadable audio".into();
            return;
        };
        let (downbeat, tempo) = match existing {
            (Some(bpm), first) => (first.unwrap_or(0.0) as f64, bpm),
            _ => match beat_map(&wav) {
                Some((bpm, _sure, beats)) => (beats.first().copied().unwrap_or(0.0) as f64, bpm),
                None => (0.0, self.bpm),
            },
        };
        let mut wiz = gui_parity::BeatMapWizard::with_estimate(
            name,
            wav.duration_seconds(),
            downbeat,
            tempo,
            self.per_bar() as u32,
        );
        wiz.auto_start_long_files = self.dialog_state.prefs.beatmap_auto_start_long_files;
        self.beat_map_wizard = Some(wiz);
        self.beat_map_target = Some(BeatMapTarget::Track(ti));
        self.current_track = ti;
    }

    /// Open the beat-map wizard for an Explorer file (adds a track on finish).
    fn open_beat_map_wizard_file(&mut self, path: &str) {
        let Some(wav) = load_source(path) else {
            self.status = format!("Beat Map Wizard: cannot load {path}");
            return;
        };
        let (downbeat, tempo) = match beat_map(&wav) {
            Some((bpm, _sure, beats)) => (beats.first().copied().unwrap_or(0.0) as f64, bpm),
            None => (0.0, self.bpm),
        };
        let mut wiz = gui_parity::BeatMapWizard::with_estimate(
            path.to_string(),
            wav.duration_seconds(),
            downbeat,
            tempo,
            self.per_bar() as u32,
        );
        wiz.auto_start_long_files = self.dialog_state.prefs.beatmap_auto_start_long_files;
        self.beat_map_wizard = Some(wiz);
        self.beat_map_target = Some(BeatMapTarget::File(path.to_string()));
    }

    fn apply_beat_map_result(&mut self, result: gui_parity::BeatMapResult) {
        let Some(target) = self.beat_map_target.take() else {
            return;
        };
        self.push_undo();
        let ti = match &target {
            BeatMapTarget::Track(ti) => *ti,
            BeatMapTarget::File(path) => {
                let name = std::path::Path::new(path)
                    .file_stem()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "BeatMapped".into());
                let colors = [[220, 170, 80], [190, 110, 220], [90, 200, 200]];
                let mut track = blank_track(&name, "beatmapped", colors[self.tracks.len() % 3]);
                track.source = path.clone();
                track.events = vec![Event::new(0.0, result.total_beats.max(1.0) as f32)];
                self.tracks.push(track);
                self.tracks.len() - 1
            }
        };
        if ti >= self.tracks.len() {
            return;
        }
        let source = self.tracks[ti].source.clone();
        let per_bar = self.per_bar();
        {
            let track = &mut self.tracks[ti];
            track.kind = "beatmapped".into();
            track.detected_bpm = Some(result.tempo_bpm);
            track.beat_map = result.beats.clone();
            track.loop_beats =
                ((result.measures.max(1) * result.beats_per_measure as usize) as f32).max(per_bar);
            if result.preserve_pitch {
                track.root_note = None;
            }
        }
        self.current_track = ti;
        self.selected = self.tracks[ti].events.first().map(|_| (ti, 0));
        if result.change_project_tempo {
            self.bpm = result.tempo_bpm;
        }
        let mut metadata_note = String::new();
        if result.write_loop_metadata {
            metadata_note = match write_loop_metadata(&source, &result, self.time_sig_den) {
                Ok(()) => "; loop metadata written to file".into(),
                Err(e) => format!("; loop metadata not written ({e})"),
            };
        }
        self.status = format!(
            "Beat-mapped at {:.1} BPM, {} beats{metadata_note}",
            result.tempo_bpm,
            result.beats.len()
        );
    }

    fn beat_map_window_ui(&mut self, ctx: &egui::Context) {
        if self.beat_map_wizard.is_none() {
            return;
        }
        // Peaks for the target source (cached in the shared peak map).
        let source = match &self.beat_map_target {
            Some(BeatMapTarget::Track(ti)) => self
                .tracks
                .get(*ti)
                .map(|t| t.source.clone())
                .unwrap_or_default(),
            Some(BeatMapTarget::File(path)) => path.clone(),
            None => String::new(),
        };
        if !source.is_empty() && !self.peaks.contains_key(&source) {
            if let Some(wav) = load_source(&source) {
                let (peaks, _) = stereo_peaks(&wav, 512);
                self.peaks.insert(source.clone(), peaks);
            }
        }
        let peaks = self.peaks.get(&source).cloned().unwrap_or_default();
        let file_label = self
            .beat_map_wizard
            .as_ref()
            .map(|w| {
                std::path::Path::new(&w.file_name)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| w.file_name.clone())
            })
            .unwrap_or_default();
        let mut open = true;
        let mut close = false;
        let mut action = None;
        egui::Window::new("Beat Map Wizard")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .frame(gui_dialogs::dialog_frame())
            .open(&mut open)
            .default_size([540.0, 500.0])
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                gui_dialogs::style_dialog_ui(ui);
                if let Some(gui_dialogs::DialogTitleAction::Close) = gui_dialogs::dialog_title_bar(
                    ui,
                    &format!("Beat Map Wizard - {file_label}"),
                    false,
                ) {
                    close = true;
                }
                if let Some(wiz) = &mut self.beat_map_wizard {
                    action = gui_parity::show_beat_map_wizard(ui, wiz, &peaks);
                }
            });
        // Persist the intro auto-start checkbox whenever it changes.
        if let Some(wiz) = &self.beat_map_wizard {
            if wiz.auto_start_long_files != self.dialog_state.prefs.beatmap_auto_start_long_files {
                self.dialog_state.prefs.beatmap_auto_start_long_files = wiz.auto_start_long_files;
                self.ext.prefs.beatmap_auto_start_long_files = wiz.auto_start_long_files;
                self.ext.persist();
            }
        }
        match action {
            Some(gui_parity::BeatMapAction::BrowseFile) => {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter(
                        "Audio",
                        &["wav", "aif", "aiff", "flac", "mp3", "ogg", "opus"],
                    )
                    .pick_file()
                {
                    let path = path.to_string_lossy().into_owned();
                    if let Some(wav) = load_source(&path) {
                        let estimate = beat_map(&wav);
                        if let Some(wiz) = &mut self.beat_map_wizard {
                            wiz.set_file(path.clone(), wav.duration_seconds());
                            if let Some((bpm, _sure, beats)) = estimate {
                                wiz.set_downbeat(beats.first().copied().unwrap_or(0.0) as f64);
                                wiz.set_tempo_bpm(bpm);
                            }
                        }
                        self.beat_map_target = Some(BeatMapTarget::File(path));
                    } else {
                        self.status = format!("Beat Map Wizard: cannot load {path}");
                    }
                }
            }
            Some(gui_parity::BeatMapAction::Preview {
                start_secs,
                end_secs,
                metronome,
            }) => {
                let clicks = if metronome {
                    self.beat_map_wizard
                        .as_ref()
                        .map(|w| (w.downbeat_secs, w.tempo_bpm))
                } else {
                    None
                };
                match load_source(&source) {
                    Some(wav) => {
                        self.play_wav_slice(&wav, start_secs, end_secs, clicks, "Beat-map preview")
                    }
                    None => self.status = "Beat-map preview: source not loadable".into(),
                }
            }
            Some(gui_parity::BeatMapAction::StopPreview) => {
                self.stop_preview();
            }
            Some(gui_parity::BeatMapAction::Declined) => {
                self.beat_map_wizard = None;
                if let Some(BeatMapTarget::File(path)) = self.beat_map_target.take() {
                    let kind = load_source(&path)
                        .map(|wav| {
                            self.dialog_state
                                .prefs
                                .classify_import(wav.duration_seconds() as f32)
                                .kind_str()
                        })
                        .unwrap_or("loop");
                    self.add_media_as(&path, kind);
                } else {
                    self.beat_map_target = None;
                    self.status = "Beat mapping skipped".into();
                }
            }
            Some(gui_parity::BeatMapAction::Cancelled) => {
                self.beat_map_wizard = None;
                self.beat_map_target = None;
                self.stop_preview();
                self.status = "Beat Map Wizard cancelled".into();
            }
            Some(gui_parity::BeatMapAction::Finished(result)) => {
                self.beat_map_wizard = None;
                self.apply_beat_map_result(result);
            }
            None => {}
        }
        if (!open || close) && self.beat_map_wizard.is_some() {
            self.beat_map_wizard = None;
            self.beat_map_target = None;
            self.stop_preview();
        }
    }

    /// Start a recording from the Record dialog's validated plan:
    /// count-in playback (metronome on), punch region honoured on
    /// stop, take named from the template.
    fn start_record_session(&mut self, plan: gui_dialogs::RecordPlan) {
        if !plan.midi && self.record_inputs.is_empty() && plan.device.is_none() {
            self.dialog_state.record.recording = false;
            self.status =
                "Record: no input device found — connect a microphone/interface first".into();
            self.error_dialog = Some(
                "No input device found. Connect a microphone or audio interface, then reopen Record.".into(),
            );
            return;
        }
        if plan.midi && self.record_midi_inputs.is_empty() && plan.device.is_none() {
            self.dialog_state.record.recording = false;
            self.status = "Record: no MIDI input device found".into();
            self.error_dialog =
                Some("No MIDI input device found. Connect one, then reopen Record.".into());
            return;
        }
        // Take overwrite: bump take number until the name is free.
        let mut plan = plan;
        if plan.output_path.exists() {
            let mut n = self.dialog_state.record.take_number + 1;
            loop {
                self.dialog_state.record.take_number = n;
                let name = self
                    .dialog_state
                    .record
                    .take_file_name(&self.project_display_name());
                let candidate = plan
                    .output_path
                    .parent()
                    .map(|p| p.join(&name))
                    .unwrap_or_else(|| std::path::PathBuf::from(&name));
                if !candidate.exists() || n > 999 {
                    plan.file_name = name;
                    plan.output_path = candidate;
                    break;
                }
                n += 1;
            }
            self.status = format!("Take name existed; recording as {}", plan.file_name);
        }
        let count_in_secs = plan.count_in_beats * 60.0 / self.bpm;
        let now = std::time::Instant::now();
        let mut session = RecordSession {
            plan: plan.clone(),
            recorder: None,
            started: now,
            record_after: now + std::time::Duration::from_secs_f64(count_in_secs),
            prev_metronome: self.metronome,
            started_playback: false,
            midi_open: Vec::new(),
            midi_notes: Vec::new(),
        };
        if plan.midi {
            if self.midi_listener.is_none() {
                match alkali_midi::MidiInputListener::open(plan.device.as_deref()) {
                    Ok(listener) => {
                        self.status = format!("MIDI input open: {}", listener.port_name());
                        self.midi_listener = Some(listener);
                    }
                    Err(e) => {
                        self.dialog_state.record.recording = false;
                        self.status = format!("Record: {e}");
                        return;
                    }
                }
            }
        } else {
            // Reuse the metering stream when it is on the same device.
            let mut recorder = match self.record_meter.take() {
                Some(recorder)
                    if plan.device.as_deref() == Some(self.ext.device.input_device.as_str())
                        || (plan.device.is_none() && self.ext.device.input_device.is_empty()) =>
                {
                    recorder
                }
                _ => {
                    let mut settings = self.ext.device.to_engine();
                    settings.input_device = plan.device.clone();
                    settings.sample_rate = Some(plan.sample_rate);
                    alkali_engine::Recorder::new(settings)
                }
            };
            recorder.set_armed(true);
            recorder.set_monitor(plan.monitor);
            recorder.clear_captured();
            if plan.monitor {
                if let Some(consumer) = recorder.monitor_consumer() {
                    let settings = self.ext.device.to_engine();
                    match alkali_engine::StreamingPlayer::start_with_settings(
                        &settings,
                        self.ring_frames(),
                        move |_rate| {
                            let mut drainer = alkali_engine::RingDrainer::new(consumer);
                            move |out: &mut [f32]| drainer.drain_into(out, 2)
                        },
                    ) {
                        Ok(p) => self.ext.monitor_player = Some(p),
                        Err(e) => self.status = format!("Monitor unavailable: {e}"),
                    }
                }
            }
            if let Err(e) = recorder.start() {
                self.dialog_state.record.recording = false;
                self.ext.monitor_player = None;
                self.status = format!("Record: {e}");
                return;
            }
            session.recorder = Some(recorder);
        }
        // Count-in / backing playback from before the record point.
        if plan.count_in_beats > 0.0 {
            self.metronome = true;
        }
        let play_from = (plan.start_beat - plan.count_in_beats).max(0.0) as f32;
        self.play_from_beat(play_from);
        session.started_playback = self.player.is_some();
        self.status = if plan.count_in_beats > 0.0 {
            format!(
                "Count-in ({:.0} beats), then recording {}",
                plan.count_in_beats, plan.file_name
            )
        } else {
            format!("Recording {}", plan.file_name)
        };
        self.record_session = Some(session);
    }

    /// Stop (keep) or cancel (discard) the current recording.
    fn finish_record_session(&mut self, keep: bool) {
        let Some(mut session) = self.record_session.take() else {
            return;
        };
        self.metronome = session.prev_metronome;
        if session.started_playback {
            self.player = None;
            self.paused_beat = None;
        }
        self.ext.monitor_player = None;
        self.dialog_state.record.recording = false;
        if !keep {
            if let Some(recorder) = &mut session.recorder {
                recorder.stop();
            }
            self.status = "Recording discarded".into();
            return;
        }
        let plan = session.plan.clone();
        self.dialog_state.record.take_number += 1;
        if plan.midi {
            // Close any held notes at the stop point.
            let elapsed_beats = (session.started.elapsed().as_secs_f64()
                - plan.count_in_beats * 60.0 / self.bpm)
                .max(0.0)
                * self.bpm
                / 60.0;
            for (pitch, velocity, start, channel) in session.midi_open.drain(..) {
                session.midi_notes.push((
                    pitch,
                    velocity,
                    start,
                    (elapsed_beats - start).max(0.25),
                    channel,
                    0,
                ));
            }
            let notes: Vec<StepNote> = session
                .midi_notes
                .iter()
                .filter(|(_, _, start, _, _, _)| {
                    plan.punch.is_none_or(|(a, b)| {
                        let beat = plan.start_beat + start;
                        beat >= a && beat < b
                    })
                })
                .map(
                    |&(pitch, velocity, start, length, channel, off_velocity)| StepNote {
                        beat: (plan.start_beat + start) as f32,
                        pitch,
                        velocity,
                        length: length as f32,
                        channel: channel.min(15),
                        off_velocity: off_velocity.min(127),
                    },
                )
                .collect();
            self.push_undo();
            let ti = if self
                .tracks
                .get(self.current_track)
                .is_some_and(|t| t.kind == "midi")
            {
                self.current_track
            } else {
                let mut track = blank_track(
                    &self.dialog_state.record.track_name.clone(),
                    "midi",
                    [124, 118, 52],
                );
                track.midi_channel = 0;
                self.tracks.push(track);
                self.tracks.len() - 1
            };
            let count = notes.len();
            self.tracks[ti].step_notes.extend(notes);
            // Also write the take as a .mid file named from the template.
            let mut path = plan.output_path.clone();
            if path.extension().is_none() {
                path.set_extension("mid");
            }
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                let _ = std::fs::create_dir_all(parent);
            }
            let bytes = export_midi(&[self.tracks[ti].clone()], self.bpm);
            match std::fs::write(&path, bytes) {
                Ok(()) => {
                    self.tracks[ti]
                        .takes
                        .push(path.to_string_lossy().into_owned());
                    self.status = format!("Kept MIDI take {} ({count} notes)", path.display());
                }
                Err(e) => {
                    self.status = format!("Kept {count} MIDI notes; take file failed: {e}");
                }
            }
            self.current_track = ti;
            return;
        }
        // Audio take.
        let Some(recorder) = &mut session.recorder else {
            self.status = "Recording stopped (no capture)".into();
            return;
        };
        recorder.stop();
        let sr = recorder.sample_rate.max(1);
        let mut samples = recorder.captured();
        // Trim the count-in from the front.
        let count_in_frames = (plan.count_in_beats * 60.0 / self.bpm * sr as f64) as usize;
        let drop = (count_in_frames * 2).min(samples.len());
        samples.drain(..drop);
        // Latency compensation from preferences.
        let offset_frames = (self.ext.device.latency_ms as f64 * sr as f64 / 1000.0) as isize;
        if offset_frames > 0 {
            let drop = (offset_frames as usize * 2).min(samples.len());
            samples.drain(..drop);
        } else if offset_frames < 0 {
            let pad = (-offset_frames) as usize * 2;
            let mut padded = vec![0.0f32; pad];
            padded.extend(samples);
            samples = padded;
        }
        // Punch: keep only the punch region of the take.
        let mut place_beat = plan.start_beat;
        if let Some((punch_in, punch_out)) = plan.punch {
            let frames_per_beat = 60.0 / self.bpm * sr as f64;
            let from = ((punch_in - plan.start_beat).max(0.0) * frames_per_beat) as usize;
            let to = ((punch_out - plan.start_beat).max(0.0) * frames_per_beat) as usize;
            let from = (from * 2).min(samples.len());
            let to = (to * 2).clamp(from, samples.len());
            samples = samples[from..to].to_vec();
            place_beat = punch_in;
        }
        // Input channel selection.
        match plan.input_channel.as_str() {
            "left" => {
                for frame in samples.chunks_mut(2) {
                    frame[1] = frame[0];
                }
            }
            "right" => {
                for frame in samples.chunks_mut(2) {
                    frame[0] = frame[1];
                }
            }
            "mono" => {
                for frame in samples.chunks_mut(2) {
                    let mono = (frame[0] + frame[1]) * 0.5;
                    frame[0] = mono;
                    frame[1] = mono;
                }
            }
            _ => {}
        }
        if samples.is_empty() {
            self.status = "Recording stopped: no audio captured".into();
            return;
        }
        let mut path = plan.output_path.clone();
        if path.extension().is_none() {
            path.set_extension("wav");
        }
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            let _ = std::fs::create_dir_all(parent);
        }
        let bytes = if plan.bit_depth >= 24 {
            alkali_audiofile::write_wav24(&samples, sr, 2)
        } else {
            write_wav(&Wav {
                sample_rate: sr,
                channels: 2,
                samples: samples.clone(),
                loop_meta: None,
            })
        };
        if let Err(e) = std::fs::write(&path, bytes) {
            self.status = format!("Record write failed: {e}");
            return;
        }
        let beats = (samples.len() / 2) as f64 / sr as f64 * self.bpm / 60.0;
        self.push_undo();
        let kind = if plan.beatmapped {
            "beatmapped"
        } else {
            "oneshot"
        };
        let ti =
            if self.tracks.get(self.current_track).is_some_and(|t| {
                t.audio_armed || !matches!(t.kind.as_str(), "midi" | "bus" | "video")
            }) {
                self.current_track
            } else {
                let track = blank_track(
                    &self.dialog_state.record.track_name.clone(),
                    kind,
                    [220, 90, 90],
                );
                self.tracks.push(track);
                self.tracks.len() - 1
            };
        let path_string = path.to_string_lossy().into_owned();
        {
            let track = &mut self.tracks[ti];
            track.takes.push(path_string.clone());
            track.source = path_string;
            track.kind = kind.into();
            track.loop_beats = beats.max(0.25) as f32;
            if plan.beatmapped {
                track.detected_bpm = Some(self.bpm);
            }
            track
                .events
                .push(Event::new(place_beat as f32, beats as f32));
            track.events.sort_by(|a, b| {
                a.start
                    .partial_cmp(&b.start)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        }
        self.current_track = ti;
        self.status = format!("Kept take {} ({beats:.1} beats at {sr} Hz)", path.display());
    }

    /// Small dialogs wired by the screenshot audit: Publish Setup,
    /// Fit to Time, Insert Time, Help contents, Keyboard Shortcuts,
    /// Customize Toolbar, and envelope Set To.
    fn audit_dialogs_ui(&mut self, ctx: &egui::Context) {
        // Esc closes these dialogs (shortcuts are already suppressed
        // while any of them is open, via modal_open()).
        if self.pending_action.is_none()
            && self.error_dialog.is_none()
            && ctx.input(|i| i.key_pressed(egui::Key::Escape))
        {
            if self.show_publish_setup {
                self.show_publish_setup = false;
            } else if self.show_fit_to_time {
                self.show_fit_to_time = false;
            } else if self.show_insert_time {
                self.show_insert_time = false;
            } else if self.show_help_contents {
                self.show_help_contents = false;
            } else if self.show_shortcuts {
                self.show_shortcuts = false;
            } else if self.show_customize_toolbar {
                self.show_customize_toolbar = false;
            }
        }
        if self.show_publish_setup {
            let mut open = true;
            gui_dialogs::DialogWindow::new("Publish Setup")
                .open(&mut open)
                .resizable(false)
                .modal(true)
                .default_width(360.0)
                .help(true)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Title:");
                        ui.text_edit_singleline(&mut self.publish_title);
                    });
                    ui.horizontal(|ui| {
                        ui.label("Author:");
                        ui.text_edit_singleline(&mut self.publish_author);
                    });
                    ui.weak("Used by File > Publish... for the exported page.");
                    ui.horizontal(|ui| {
                        if ui.button("Publish").clicked() {
                            self.publish_project();
                            self.show_publish_setup = false;
                        }
                        if ui.button("OK").clicked() {
                            self.show_publish_setup = false;
                        }
                    });
                });
            if !open {
                self.show_publish_setup = false;
            }
        }
        if self.show_fit_to_time {
            let mut open = true;
            gui_dialogs::DialogWindow::new("Fit to Time")
                .open(&mut open)
                .resizable(false)
                .modal(true)
                .default_width(380.0)
                .help(true)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Fit selected event to (beats):");
                        ui.add(
                            egui::DragValue::new(&mut self.fit_to_time_beats)
                                .range(0.0625..=512.0)
                                .speed(0.25),
                        );
                    });
                    if let Some((a, b)) = self.time_selection {
                        if ui
                            .button(format!("Use time selection ({:.2} beats)", b - a))
                            .clicked()
                        {
                            self.fit_to_time_beats = (b - a).max(0.0625);
                        }
                    }
                    ui.horizontal(|ui| {
                        if ui.button("OK").clicked() {
                            let beats = self.fit_to_time_beats;
                            self.fit_selected_to_time(beats);
                            self.show_fit_to_time = false;
                        }
                        if ui.button("Cancel").clicked() {
                            self.show_fit_to_time = false;
                        }
                    });
                });
            if !open {
                self.show_fit_to_time = false;
            }
        }
        if self.show_insert_time {
            let mut open = true;
            gui_dialogs::DialogWindow::new("Insert Time")
                .open(&mut open)
                .resizable(false)
                .modal(true)
                .default_width(380.0)
                .help(true)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Insert at cursor (beats):");
                        ui.add(
                            egui::DragValue::new(&mut self.insert_time_beats)
                                .range(0.25..=512.0)
                                .speed(0.25),
                        );
                    });
                    ui.weak("Events, envelopes and markers at or after the cursor shift right.");
                    ui.horizontal(|ui| {
                        if ui.button("OK").clicked() {
                            let beats = self.insert_time_beats;
                            self.insert_time(beats);
                            self.show_insert_time = false;
                        }
                        if ui.button("Cancel").clicked() {
                            self.show_insert_time = false;
                        }
                    });
                });
            if !open {
                self.show_insert_time = false;
            }
        }
        if self.show_help_contents {
            let mut open = true;
            gui_dialogs::DialogWindow::new("Contents and Index")
                .id("contents-and-index")
                .open(&mut open)
                .default_size([420.0, 480.0])
                .min_size([300.0, 300.0])
                .resizable(true)
                .help(true)
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                        for (head, body) in [
                            ("Getting started", "Paint loops into tracks with the Draw tool; drag media from the Explorer, or double-click a file to add it as a track. Right-drag from the Explorer to choose Loop, One-shot or tempo-mapped."),
                            ("Editing", "Draw, Selection, Paint, Erase, Envelope and Time Selection tools are on the toolbar (D cycles). S splits at the cursor, J joins, Ctrl+A selects all events; Ctrl/Shift-click adds to the selection."),
                            ("Envelopes", "Insert > Envelopes adds Volume (Shift+V), Pan (Shift+P), Bus A or FX automation. V/P show and hide volume/pan. Right-click a point for Set to, Cut/Copy/Paste and fade types."),
                            ("Explorer and Chopper", "Alt+1 Explorer, Alt+2 Chopper. Start Preview plays the selected file at project tempo and key; Auto Preview plays on selection. In the Chopper, click slices to audition, Enter inserts, Chop splits the selected event."),
                            ("Mixer", "Alt+3 shows Preview, track, bus and Master strips with mute, solo, fader and peak meters. Click a clip indicator to clear it."),
                            ("Beat mapping", "Long files can be tempo-mapped with the Beat Map Wizard (Track Properties or Explorer): confirm the first downbeat, the measure length, then inspect each measure."),
                            ("MIDI", "Insert > MIDI Track, then use the piano roll in Track Properties or View > Step Record. Alt+8 opens Soft Synth Properties."),
                            ("Recording", "The Record dialog records audio or MIDI from the start of the project or the cursor position, optionally as a tempo-mapped track."),
                            ("Rendering", "File > Render As exports the mix; Export Loops writes each track loop with tempo information; Tools can render to a new track or burn a track-at-once CD image."),
                            ("Preferences", "Options > Preferences covers General, Audio, MIDI, Instruments, Video, Editing, Sync and Other, including autosave, snapping and envelope colours."),
                        ] {
                            ui.strong(head);
                            ui.label(body);
                            ui.add_space(6.0);
                        }
                    });
                });
            if !open {
                self.show_help_contents = false;
            }
        }
        if self.show_shortcuts {
            let mut open = true;
            gui_dialogs::DialogWindow::new("Keyboard Shortcuts")
                .id("keyboard-shortcuts")
                .open(&mut open)
                .default_size([440.0, 520.0])
                .min_size([340.0, 300.0])
                .resizable(true)
                .help(true)
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height((ui.available_height() - 24.0).max(80.0))
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for (id, label, ..) in KEY_ACTIONS {
                                ui.horizontal(|ui| {
                                    ui.label(*label);
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.monospace(
                                                self.key_bindings
                                                    .binding(id)
                                                    .map(|b| b.label())
                                                    .unwrap_or_default(),
                                            );
                                        },
                                    );
                                });
                            }
                        });
                    ui.weak("Rebind in Options > Preferences > General > Keyboard.");
                });
            if !open {
                self.show_shortcuts = false;
            }
        }
        if self.show_customize_toolbar {
            let mut open = true;
            gui_dialogs::DialogWindow::new("Customize Toolbar")
                .open(&mut open)
                .resizable(false)
                .modal(true)
                .default_width(320.0)
                .help(true)
                .show(ctx, |ui| {
                    for (i, label) in [
                        "File",
                        "Clipboard",
                        "Undo/Redo",
                        "Snapping and lock",
                        "Editing tools",
                        "Web and help",
                    ]
                    .iter()
                    .enumerate()
                    {
                        ui.checkbox(&mut self.toolbar_groups[i], *label);
                    }
                    if ui.button("Reset").clicked() {
                        self.toolbar_groups = [true; 6];
                    }
                    if ui.button("OK").clicked() {
                        self.show_customize_toolbar = false;
                    }
                });
            if !open {
                self.show_customize_toolbar = false;
            }
        }
        if let Some((ti, ei, mut text)) = self.env_set_to.clone() {
            let mut open = true;
            let mut done = false;
            gui_dialogs::DialogWindow::new("Set Envelope Point")
                .open(&mut open)
                .resizable(false)
                .modal(true)
                .default_width(340.0)
                .help(true)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Value (dB for volume, -1..1 for pan):");
                        ui.text_edit_singleline(&mut text);
                    });
                    ui.horizontal(|ui| {
                        if ui.button("OK").clicked() {
                            if let Ok(db) = text.trim().parse::<f32>() {
                                self.run_env_action(
                                    ti,
                                    ei,
                                    gui_ext::gui_full_c::EnvMenuAction::SetGainDb(db),
                                );
                            }
                            done = true;
                        }
                        if ui.button("Cancel").clicked() {
                            done = true;
                        }
                    });
                });
            if done || !open {
                self.env_set_to = None;
            } else {
                self.env_set_to = Some((ti, ei, text));
            }
        }
    }

    fn request_render(&mut self, st: gui_dialogs::RenderAsState) {
        if st.loop_only && self.loop_region.1 <= self.loop_region.0 {
            self.status =
                "Render loop region only: loop region is empty — set a loop region first".into();
            self.error_dialog = Some(
                "Render loop region only is checked, but the loop region is empty. Set a loop region (I/O keys or drag on the ruler) and try again.".into(),
            );
            return;
        }
        let name = st.file_name_with_extension();
        let out_path = if st.folder.trim().is_empty() {
            std::path::PathBuf::from(&name)
        } else {
            std::path::Path::new(st.folder.trim()).join(&name)
        };
        if out_path.exists() {
            self.render_overwrite = Some(st);
            return;
        }
        self.do_render(st);
    }
    fn do_render(&mut self, st: gui_dialogs::RenderAsState) {
        self.warn_missing_media("Render");
        let missing_note = self.status.clone();
        let mut mix = self.render_mix();
        if st.loop_only {
            let fpb = SR as f64 * 60.0 / self.bpm;
            let a = (self.loop_region.0 as f64 * fpb) as usize * 2;
            let b = ((self.loop_region.1 as f64 * fpb) as usize * 2).min(mix.len());
            if a < b {
                mix = mix[a..b].to_vec();
            }
        }
        let name = st.file_name_with_extension();
        let folder = if st.folder.trim().is_empty() {
            std::path::PathBuf::from(".")
        } else {
            std::path::PathBuf::from(st.folder.trim())
        };
        let out_path = folder.join(&name);
        let (rate, bits) = if st.template.contains("96,000") {
            (
                96_000u32,
                if st.template.contains("24 Bit") {
                    24
                } else {
                    16
                },
            )
        } else if st.template.contains("48,000") {
            (
                48_000,
                if st.template.contains("24 Bit") {
                    24
                } else {
                    16
                },
            )
        } else {
            (
                44_100,
                if st.template.contains("24 Bit") {
                    24
                } else {
                    16
                },
            )
        };
        let resample = |samples: &[f32]| -> Vec<f32> {
            if rate == SR {
                return samples.to_vec();
            }
            let frames = samples.len() / 2;
            let out_frames = (frames as f64 * rate as f64 / SR as f64) as usize;
            let mut out = vec![0.0f32; out_frames * 2];
            for f in 0..out_frames {
                let src =
                    ((f as f64 * SR as f64 / rate as f64) as usize).min(frames.saturating_sub(1));
                out[f * 2] = samples[src * 2];
                out[f * 2 + 1] = samples[src * 2 + 1];
            }
            out
        };
        let mix_at_rate = resample(&mix);
        let result: Result<Vec<u8>, String> = match st.format.as_str() {
            "flac" => alkali_audiofile::write_flac(&mix_at_rate, rate).map_err(|e| e.to_string()),
            "mp3" => {
                alkali_audiofile::write_mp3(&mix_at_rate, rate, 320).map_err(|e| e.to_string())
            }
            "aiff" => Ok(alkali_audiofile::write_aiff(&mix_at_rate, rate, 2)),
            "opus" | "ogg" => {
                alkali_audiofile::write_opus(&mix_at_rate, rate).map_err(|e| e.to_string())
            }
            _ if bits == 24 => Ok(alkali_audiofile::write_wav24(&mix_at_rate, rate, 2)),
            _ => Ok(write_wav(&Wav {
                sample_rate: rate,
                channels: 2,
                samples: mix_at_rate,
                loop_meta: None,
            })),
        };
        match result.and_then(|bytes| atomic_write(&out_path, &bytes).map(|_| bytes.len())) {
            Ok(n) => {
                let mut stem_note = String::new();
                if st.separate_tracks {
                    let (_m, stems) = self.render_mix_stems();
                    let stem_dir = folder.join(format!(
                        "{}-stems",
                        std::path::Path::new(&name)
                            .file_stem()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "render".into())
                    ));
                    let _ = std::fs::create_dir_all(&stem_dir);
                    let mut written = 0;
                    for (i, stem) in stems.iter().enumerate() {
                        let track_name = self
                            .tracks
                            .get(i)
                            .map(|t| t.name.clone())
                            .unwrap_or_else(|| format!("track{}", i + 1));
                        let file = stem_dir.join(safe_stem_filename(i, &track_name));
                        let wav = Wav {
                            sample_rate: SR,
                            channels: 2,
                            samples: stem.2.clone(),
                            loop_meta: None,
                        };
                        if atomic_write(&file, &write_wav(&wav)).is_ok() {
                            written += 1;
                        }
                    }
                    stem_note = format!("; {written} stems in {}", stem_dir.display());
                }
                if st.markers && !self.markers.is_empty() {
                    let cue = cue_sheet(&[], &self.markers, self.bpm, &name);
                    let _ = atomic_write(&out_path.with_extension("cue"), cue.as_bytes());
                }
                self.status = format!(
                    "Rendered {} ({} KB){stem_note}{}",
                    out_path.display(),
                    n / 1024,
                    if missing_note.contains("silent") {
                        format!(" — {missing_note}")
                    } else {
                        String::new()
                    }
                );
            }
            Err(e) => {
                self.status = format!("Render failed: {e}");
                self.error_dialog = Some(format!("Render failed: {e}"));
            }
        }
    }
    fn dialogs_ui(&mut self, ctx: &egui::Context) {
        if let Some(action) = self.pending_action.clone() {
            if !self.is_dirty() {
                self.pending_action = None;
                self.do_action(action, Some(ctx));
            } else {
                let mut decision: Option<&str> = None;
                let mut open = true;
                gui_dialogs::DialogWindow::new("Unsaved changes")
                    .open(&mut open)
                    .resizable(false)
                    .modal(true)
                    .default_width(330.0)
                    .help(false)
                    .show(ctx, |ui| {
                        ui.label("The current project has unsaved changes.");
                        ui.horizontal(|ui| {
                            if ui.button("Save").clicked() {
                                decision = Some("save");
                            }
                            if ui.button("Discard").clicked() {
                                decision = Some("discard");
                            }
                            if ui.button("Cancel").clicked() {
                                decision = Some("cancel");
                            }
                        });
                    });
                if !open && decision.is_none() {
                    decision = Some("cancel");
                }
                if gui_dialogs::esc_pressed(ctx) {
                    decision = Some("cancel");
                } else if gui_dialogs::enter_pressed(ctx) {
                    decision = Some("save");
                }
                match decision {
                    Some("save") => {
                        if self.save() {
                            self.pending_action = None;
                            self.do_action(action, Some(ctx));
                        }
                    }
                    Some("discard") => {
                        self.pending_action = None;
                        self.saved_snapshot = self.snapshot();
                        self.do_action(action, Some(ctx));
                    }
                    Some("cancel") => {
                        self.pending_action = None;
                        self.status = "Cancelled — unsaved changes kept".into();
                    }
                    _ => {}
                }
            }
        }
        if let Some(message) = self.error_dialog.clone() {
            let mut close = false;
            let mut open = true;
            gui_dialogs::DialogWindow::new("Alkali")
                .id("alkali-error-dialog")
                .open(&mut open)
                .resizable(false)
                .modal(true)
                .default_width(360.0)
                .help(false)
                .show(ctx, |ui| {
                    ui.label(&message);
                    if ui.button("OK").clicked() {
                        close = true;
                    }
                });
            if !open || gui_dialogs::esc_pressed(ctx) || gui_dialogs::enter_pressed(ctx) {
                close = true;
            }
            if close {
                self.error_dialog = None;
            }
        }
        self.audit_dialogs_ui(ctx);
        // Event Properties (22)
        if self.show_event_props {
            let changed = gui_dialogs::show_event_properties(
                ctx,
                &mut self.dialog_state.event,
                &mut self.show_event_props,
            );
            if changed {
                if let Some((ti, ei)) = self.selected {
                    let st = self.dialog_state.event.clone();
                    let total = self.project_beats();
                    if let Some(track) = self.tracks.get_mut(ti) {
                        track.pitch_shift = st.pitch_semitones;
                        track.quick_fade = st.quick_fade;
                        track.clip_gain = 10f32.powf(st.gain_db / 20.0);
                        track.kind = st.track_kind.clone();
                        track.loop_beats = st.beats.max(0.25);
                        if let Some(ev) = track.events.get_mut(ei) {
                            ev.start = (st.start as f32).clamp(0.0, total);
                            ev.length = (st.length as f32).clamp(0.0625, total);
                            ev.source_start = (st.source_start_samples as f64 / SR as f64
                                * self.bpm
                                / 60.0) as f32;
                        }
                    }
                }
            }
        }
        // Preferences 8 tabs (50-*)
        if self.show_prefs && !self.prefs_was_open {
            // Sync live settings into the dialog once, on open, so
            // per-frame sync never fights the user's edits. Snapshot
            // for Cancel-restore; refresh device/port lists.
            // Theme mirrors: resolved light/dark; mode as-is.
            self.dialog_state.prefs.theme_light = self.light_theme;
            self.dialog_state.prefs.theme_mode = self.theme_mode.as_str().into();
            self.dialog_state.prefs.snap = self.snap_enabled;
            self.dialog_state.prefs.ripple_edits = self.ripple;
            self.dialog_state.prefs.lock_envelopes_to_events = self.lock_envelopes;
            self.dialog_state.prefs.sample_rate = self.ext.device.sample_rate;
            self.dialog_state.prefs.buffer_frames = self.ext.device.buffer_frames;
            self.dialog_state.prefs.playback_device = if self.ext.device.output_device.is_empty() {
                gui_dialogs::NO_DEVICE.to_string()
            } else {
                self.ext.device.output_device.clone()
            };
            self.dialog_state.prefs.record_device = if self.ext.device.input_device.is_empty() {
                gui_dialogs::NO_DEVICE.to_string()
            } else {
                self.ext.device.input_device.clone()
            };
            if !self.dialog_state.prefs.auto_latency_offset {
                self.dialog_state.prefs.latency_offset_ms = self.ext.device.latency_ms;
            }
            self.dialog_state.prefs.enable_realtime_midi = self.realtime_midi;
            self.prefs_snapshot = Some(self.dialog_state.prefs.clone());
            self.prefs_kb_snapshot = Some(self.key_bindings.clone());
            self.refresh_prefs_lists(false);
        }
        if self.show_prefs {
            let lists = gui_dialogs::PrefsLists {
                audio_outputs: &self.prefs_audio_outputs,
                audio_inputs: &self.prefs_audio_inputs,
                midi_inputs: &self.prefs_midi_inputs,
                midi_outputs: &self.prefs_midi_outputs,
                instruments: &self.prefs_instruments,
            };
            // Apply greys out while nothing differs from the
            // opened/last-applied snapshot (key bindings included).
            let kb_dirty = self
                .prefs_kb_snapshot
                .as_ref()
                .is_some_and(|snap| snap != &self.key_bindings);
            let mut kb = std::mem::take(&mut self.key_bindings);
            let mut rebind = self.rebind_action.take();
            let mut reset = false;
            let action = gui_dialogs::show_preferences_dirty(
                ctx,
                &mut self.dialog_state.prefs,
                &mut self.show_prefs,
                &lists,
                self.prefs_snapshot.as_ref(),
                kb_dirty,
                |ui| {
                    ui.label("Click Rebind, then press the new key combination (Esc cancels).");
                    if ui.button("Reset all to defaults").clicked() {
                        reset = true;
                    }
                    for conflict in kb.conflicts() {
                        ui.colored_label(
                            egui::Color32::from_rgb(180, 120, 0),
                            format!("Conflict: {conflict}"),
                        );
                    }
                    egui::ScrollArea::vertical()
                        .max_height(220.0)
                        .id_salt("prefs-keys")
                        .show(ui, |ui| {
                            for (id, label, ..) in KEY_ACTIONS {
                                ui.horizontal(|ui| {
                                    ui.label(*label);
                                    ui.monospace(
                                        kb.binding(id)
                                            .map(|b| b.label())
                                            .unwrap_or_else(|| "unbound".into()),
                                    );
                                    if rebind.as_deref() == Some(id) {
                                        ui.label("press a key...");
                                        if ui.button("Cancel").clicked() {
                                            rebind = None;
                                        }
                                    } else if ui.button("Rebind").clicked() {
                                        rebind = Some(id.to_string());
                                    }
                                });
                            }
                        });
                    ui.separator();
                    ui.label("Audio device settings are on the Audio tab; project file:");
                },
            );
            if reset {
                kb = KeyBindings::default();
                rebind = None;
            }
            self.key_bindings = kb;
            self.rebind_action = rebind;
            match action {
                gui_dialogs::PrefsAction::Applied => {
                    self.apply_prefs_effects(true);
                    // Cancel after Apply reverts to the applied state.
                    self.prefs_snapshot = Some(self.dialog_state.prefs.clone());
                    self.prefs_kb_snapshot = Some(self.key_bindings.clone());
                    self.status = "Preferences applied and saved".into();
                }
                gui_dialogs::PrefsAction::DefaultAll => {
                    // Dialog fields already reset; key bindings are
                    // caller-owned. Nothing persists until OK/Apply.
                    self.key_bindings = KeyBindings::default();
                    self.rebind_action = None;
                    self.status = "Preferences reset to defaults (OK or Apply to save)".into();
                }
                gui_dialogs::PrefsAction::RescanPlugins => {
                    self.rescan_instruments();
                }
                gui_dialogs::PrefsAction::None => {}
            }
        }
        if self.show_prefs {
            // Live theme preview; Cancel restores the snapshot theme.
            let preview = gui_theme::ThemeMode::from_str(&self.dialog_state.prefs.theme_mode);
            if preview != self.theme_mode {
                self.set_theme_mode(preview);
            }
        }
        if !self.show_prefs && self.prefs_was_open {
            // Closed without applying since the snapshot: restore it
            // (including keyboard rebinds and theme preview).
            if let Some(snapshot) = self.prefs_snapshot.take() {
                let mode = gui_theme::ThemeMode::from_str(&snapshot.theme_mode);
                self.dialog_state.prefs = snapshot;
                self.set_theme_mode(mode);
            }
            if let Some(kb) = self.prefs_kb_snapshot.take() {
                self.key_bindings = kb;
                self.rebind_action = None;
            }
        }
        self.prefs_was_open = self.show_prefs;
        // Render As (51/51b)
        if self.show_render_as {
            if let Some(gui_dialogs::RenderAction::Save) = gui_dialogs::show_render_as(
                ctx,
                &mut self.dialog_state.render,
                &mut self.show_render_as,
            ) {
                let st = self.dialog_state.render.clone();
                self.request_render(st);
            }
        }
        if let Some(st) = self.render_overwrite.clone() {
            let name = st.file_name_with_extension();
            let mut decision: Option<bool> = None;
            let mut open = true;
            gui_dialogs::DialogWindow::new("Overwrite file?")
                .open(&mut open)
                .resizable(false)
                .modal(true)
                .default_width(340.0)
                .help(false)
                .show(ctx, |ui| {
                    ui.label(format!("{name} already exists. Overwrite it?"));
                    ui.horizontal(|ui| {
                        if ui.button("Overwrite").clicked() {
                            decision = Some(true);
                        }
                        if ui.button("Cancel").clicked() {
                            decision = Some(false);
                        }
                    });
                });
            if !open && decision.is_none() {
                decision = Some(false);
            }
            if gui_dialogs::esc_pressed(ctx) {
                decision = Some(false);
            }
            if let Some(overwrite) = decision {
                self.render_overwrite = None;
                if overwrite {
                    self.do_render(st);
                } else {
                    self.status = "Render cancelled (file exists)".into();
                }
            }
        }
        // Record (52)
        if self.show_record_dialog && !self.record_was_open {
            // Sync from live state once, on open.
            self.dialog_state.record.position =
                fmt_pos(self.cursor_beat, self.time_sig_num, self.time_sig_den);
            self.dialog_state.record.device = if self.ext.device.input_device.is_empty() {
                gui_dialogs::NO_DEVICE.to_string()
            } else {
                self.ext.device.input_device.clone()
            };
            self.dialog_state.record.track_name = self
                .tracks
                .get(self.current_track)
                .map(|t| t.name.clone())
                .unwrap_or_else(|| "Record".into());
            self.dialog_state.record.sample_rate = self.ext.device.sample_rate;
            self.dialog_state.record.bit_depth = self.dialog_state.prefs.record_bit_depth;
            if self.dialog_state.record.folder.trim().is_empty() {
                let home = std::env::var_os("HOME")
                    .map(std::path::PathBuf::from)
                    .unwrap_or_default();
                let docs = home.join("Documents");
                self.dialog_state.record.folder = if docs.is_dir() {
                    docs.to_string_lossy().into_owned()
                } else {
                    home.to_string_lossy().into_owned()
                };
            }
            self.dialog_state.record.count_in_bars = 0;
            self.dialog_state.record.punch_enabled = false;
            self.dialog_state.record.free_space =
                free_space_string(&self.dialog_state.record.folder);
            self.dialog_state.record.time_recorded = "00:00:00".into();
            self.record_inputs = alkali_engine::list_input_devices()
                .into_iter()
                .map(|d| d.name)
                .collect();
            self.record_midi_inputs = alkali_midi::list_ports().0;
            self.record_meter_tried = false;
        }
        if self.show_record_dialog {
            // Open the input for live metering while the dialog is up
            // (once; a missing device just leaves the meter at zero).
            if self.record_session.is_none()
                && self.record_meter.is_none()
                && !self.record_meter_tried
                && !self.dialog_state.record.midi
            {
                self.record_meter_tried = true;
                let mut recorder = alkali_engine::Recorder::new(self.ext.device.to_engine());
                recorder.set_armed(false);
                recorder.set_monitor(false);
                match recorder.start() {
                    Ok(()) => self.record_meter = Some(recorder),
                    Err(e) => {
                        self.status =
                            format!("Record: no input available ({e}) — check the record device");
                    }
                }
            }
            // Punch-out auto-stop keeps the take.
            let punch_done = self.record_session.as_ref().is_some_and(|session| {
                session.plan.punch.is_some_and(|(_, punch_out)| {
                    let secs = (punch_out - session.plan.start_beat).max(0.0) * 60.0 / self.bpm;
                    std::time::Instant::now()
                        >= session.record_after + std::time::Duration::from_secs_f64(secs)
                })
            });
            if punch_done {
                self.finish_record_session(true);
                self.show_record_dialog = false;
            }
            if let Some(session) = &self.record_session {
                let elapsed = session.started.elapsed().as_secs();
                self.dialog_state.record.time_recorded = format!(
                    "{:02}:{:02}:{:02}",
                    elapsed / 3600,
                    (elapsed / 60) % 60,
                    elapsed % 60
                );
                ctx.request_repaint();
            }
            let level = self
                .record_session
                .as_ref()
                .and_then(|s| s.recorder.as_ref())
                .map(|r| r.level())
                .or_else(|| self.record_meter.as_ref().map(|r| r.level()))
                .unwrap_or(0.0)
                .clamp(0.0, 1.0);
            let project_name = self.project_display_name();
            let lists = gui_dialogs::RecordLists {
                input_devices: &self.record_inputs,
                midi_inputs: &self.record_midi_inputs,
                level_l: level,
                level_r: level,
                project_name: &project_name,
                beats_per_measure: self.per_bar() as f64,
            };
            let action = gui_dialogs::show_record_full(
                ctx,
                &mut self.dialog_state.record,
                &mut self.show_record_dialog,
                &lists,
            );
            match action {
                Some(gui_dialogs::RecordAction::Start) => {
                    match self
                        .dialog_state
                        .record
                        .plan(self.per_bar() as f64, &project_name)
                    {
                        Ok(plan) => self.start_record_session(plan),
                        Err(e) => {
                            self.dialog_state.record.recording = false;
                            self.status = format!("Record: {e}");
                        }
                    }
                }
                Some(gui_dialogs::RecordAction::Stop) => {
                    self.finish_record_session(true);
                }
                Some(gui_dialogs::RecordAction::Cancel) => {
                    self.finish_record_session(false);
                }
                None => {}
            }
        }
        if !self.show_record_dialog && self.record_was_open {
            // Dialog closed (window X): discard any take in progress
            // and release the metering stream.
            if self.record_session.is_some() {
                self.finish_record_session(false);
            }
            if let Some(mut meter) = self.record_meter.take() {
                meter.stop();
            }
        }
        self.record_was_open = self.show_record_dialog;
        // Tempo/Key (54)
        if self.show_tempo_key
            && gui_dialogs::show_tempo_key(
                ctx,
                &mut self.dialog_state.tempo_key,
                &mut self.show_tempo_key,
            )
            .is_some()
        {
            let st = self.dialog_state.tempo_key.clone();
            self.push_undo();
            let beat = if self.snap_enabled {
                self.snap_beat_app(self.cursor_beat, self.project_beats())
            } else {
                self.cursor_beat.clamp(0.0, self.project_beats())
            };
            let mut parts: Vec<String> = Vec::new();
            if st.change_tempo {
                if beat <= 0.001 {
                    self.bpm = (st.tempo_bpm as f64).clamp(20.0, 400.0);
                    parts.push(format!("project tempo {:.1} BPM", self.bpm));
                } else {
                    self.tempo_markers.retain(|(b, _)| (b - beat).abs() > 0.01);
                    self.tempo_markers.push((beat, st.tempo_bpm as f64));
                    self.tempo_markers
                        .sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
                    parts.push(format!("tempo {:.1} BPM at beat {beat:.2}", st.tempo_bpm));
                }
            }
            if st.change_key {
                // Project key applies globally; no key_env point (that
                // double-counted the shift).
                self.key_root = st.key_root.rem_euclid(12);
                parts.push(format!("project key {}", self.key_label()));
            }
            if st.change_sig {
                self.time_sig_num = st.num.clamp(1, 99) as u32;
                self.time_sig_den = if [1, 2, 4, 8, 16, 32].contains(&st.den) {
                    st.den as u32
                } else {
                    4
                };
                parts.push(format!(
                    "time signature {}/{} (whole project)",
                    self.time_sig_num, self.time_sig_den
                ));
            }
            self.status = if parts.is_empty() {
                "Tempo/key: nothing selected to change".into()
            } else {
                parts.join("; ")
            };
        }
        self.explorer_dialogs_ui(ctx);
    }

    /// Explorer drop-choice / delete-confirm / rename dialogs and the
    /// beat-map wizard window. Called every frame from dialogs_ui.
    fn explorer_dialogs_ui(&mut self, ctx: &egui::Context) {
        if let Some(kind) = gui_explorer_full::show_drop_choice(ctx, &mut self.drop_choice) {
            let path = self.drop_choice.path.to_string_lossy().into_owned();
            self.drop_choice.close();
            self.explorer_selected = Some(path.clone());
            let target: Option<(usize, f32)> =
                ctx.data(|d| d.get_temp(egui::Id::new("drop-target")));
            match target {
                Some((ti, beat)) => {
                    // Add as chosen kind, then move to drop position/track.
                    let before = self.tracks.len();
                    self.add_media_as(&path, kind.kind_str());
                    if self.tracks.len() > before {
                        let added = self.tracks.pop().expect("just added");
                        if ti >= self.tracks.len() {
                            let mut track = added;
                            if let Some(ev) = track.events.first_mut() {
                                ev.start = beat;
                            }
                            self.tracks.push(track);
                            self.current_track = self.tracks.len() - 1;
                        } else {
                            let len = added
                                .events
                                .first()
                                .map(|e| e.length)
                                .unwrap_or(added.loop_beats);
                            if self.tracks[ti].events.is_empty() {
                                self.tracks[ti].source = added.source.clone();
                                self.tracks[ti].kind = added.kind.clone();
                                self.tracks[ti].loop_beats = added.loop_beats;
                                self.tracks[ti].soundfont = added.soundfont.clone();
                            }
                            self.tracks[ti].events.push(Event::new(beat, len));
                            self.current_track = ti;
                        }
                        self.status = format!("Added as {} at beat {beat:.2}", kind.kind_str());
                    }
                }
                None => self.add_media_as(&path, kind.kind_str()),
            }
        }
        if let Some(action) = gui_explorer_full::show_delete_confirm(ctx, &mut self.delete_confirm)
        {
            self.handle_explorer_action(action);
        }
        if let Some(action) = gui_explorer_full::show_rename(ctx, &mut self.rename_state) {
            self.handle_explorer_action(action);
        }
        self.beat_map_window_ui(ctx);
    }

    fn context_menu_ui(&mut self, ctx: &egui::Context) {
        let Some((kind, pos, ti, ei)) = self.ctx_menu else {
            return;
        };
        let items: &[(&str, &str)] = match kind {
            CtxKind::Track => gui_parity::TRACK_CTX,
            CtxKind::Event => gui_parity::EVENT_CTX,
            CtxKind::Ruler => gui_parity::RULER_CTX,
            CtxKind::Explorer => gui_parity::EXPLORER_CTX,
            CtxKind::Envelope => gui_parity::ENVELOPE_CTX,
            CtxKind::Mixer => gui_parity::MIXER_CTX,
        };
        let mut clicked: Option<usize> = None;
        let mut env_action: Option<gui_ext::gui_full_c::EnvMenuAction> = None;
        let mut close = false;
        let clipboard_empty = self.ext.full_c.env_clipboard.is_empty();
        // Current envelope segment curve for the menu check mark.
        let env_curve: String = if kind == CtxKind::Envelope {
            self.tracks
                .get(ti)
                .and_then(|t| {
                    let points = match self.env_mode {
                        EnvMode::Pan => &t.pan_env,
                        EnvMode::Automation => &t.auto_env,
                        EnvMode::Surround => &t.surround_env,
                        _ => &t.vol_env,
                    };
                    points.get(ei).map(|p| p.2.clone())
                })
                .unwrap_or_else(|| "linear".into())
        } else {
            String::new()
        };
        let track_color = self.tracks.get(ti).map(|t| t.color);
        let quick_fade_on = self.tracks.get(ti).is_some_and(|t| t.quick_fade);
        let editing_apps = if kind == CtxKind::Explorer {
            self.editing_apps_all()
        } else {
            Vec::new()
        };
        let mut color_pick: Option<[u8; 3]> = None;
        let mut editor_pick: Option<(String, String)> = None;
        let menu_w = match kind {
            CtxKind::Envelope => 170.0,
            CtxKind::Ruler => 278.0,
            CtxKind::Mixer => 266.0,
            CtxKind::Explorer => 261.0,
            CtxKind::Track => 256.0,
            CtxKind::Event => 248.0,
        };
        let menu_h = (items.len() as f32 * 20.0 + 16.0).min(560.0);
        let screen = ctx.content_rect();
        let pos = egui::pos2(
            pos.x.min(screen.right() - menu_w - 4.0).max(screen.left()),
            pos.y.min(screen.bottom() - menu_h - 4.0).max(screen.top()),
        );
        let kb = self.key_bindings.clone();
        let shortcut_for =
            |label: &str, fallback: &str| gui_ext::context_shortcut(&kb, label, fallback);
        egui::Area::new(egui::Id::new("ctx-menu"))
            .fixed_pos(pos)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                gui_dialogs::dialog_frame().show(ui, |ui| {
                    ui.set_width(match kind {
                        CtxKind::Envelope => 170.0,
                        CtxKind::Ruler => 278.0,
                        CtxKind::Mixer => 266.0,
                        CtxKind::Explorer => 261.0,
                        CtxKind::Track => 256.0,
                        CtxKind::Event => 248.0,
                    });
                    if kind == CtxKind::Envelope {
                        env_action = gui_ext::gui_full_c::envelope_point_menu_ui(
                            ui,
                            clipboard_empty,
                            &env_curve,
                        );
                    } else if kind == CtxKind::Track {
                        // Reference order, with Color as a palette
                        // submenu of swatches (check on current).
                        clicked = gui_parity::context_menu_items_dynamic(
                            ui,
                            &items[..10],
                            &[],
                            &shortcut_for,
                        );
                        ui.menu_button("Color", |ui| {
                            egui::Grid::new("track-color-palette")
                                .spacing([4.0, 4.0])
                                .show(ui, |ui| {
                                    for (i, color) in TRACK_COLORS.iter().enumerate() {
                                        let fill =
                                            egui::Color32::from_rgb(color[0], color[1], color[2]);
                                        let label = if track_color == Some(*color) {
                                            "\u{2713}"
                                        } else {
                                            " "
                                        };
                                        let btn = egui::Button::new(
                                            egui::RichText::new(label).color(egui::Color32::WHITE),
                                        )
                                        .fill(fill)
                                        .min_size(egui::vec2(26.0, 20.0));
                                        if ui.add(btn).clicked() {
                                            color_pick = Some(*color);
                                            ui.close();
                                        }
                                        if i % 4 == 3 {
                                            ui.end_row();
                                        }
                                    }
                                });
                        });
                        if let Some(rest) = gui_parity::context_menu_items_dynamic(
                            ui,
                            &items[11..],
                            &[],
                            &shortcut_for,
                        ) {
                            clicked = Some(rest + 11);
                        }
                    } else if kind == CtxKind::Event {
                        clicked = gui_parity::context_menu_items_dynamic(
                            ui,
                            &items[..12],
                            &[],
                            &shortcut_for,
                        );
                        let label = if quick_fade_on {
                            "\u{2713} Quick Fade Edges"
                        } else {
                            "   Quick Fade Edges"
                        };
                        if ui.selectable_label(false, label).clicked() {
                            clicked = Some(12);
                            ui.close();
                        }
                        if let Some(rest) = gui_parity::context_menu_items_dynamic(
                            ui,
                            &items[13..],
                            &[],
                            &shortcut_for,
                        ) {
                            clicked = Some(rest + 13);
                        }
                    } else if kind == CtxKind::Explorer {
                        clicked =
                            gui_parity::context_menu_items_dynamic(ui, items, &[], &shortcut_for);
                        if !editing_apps.is_empty() {
                            ui.separator();
                            ui.menu_button("Open With Editing App", |ui| {
                                for (name, program) in &editing_apps {
                                    if ui.button(name).clicked() {
                                        editor_pick = Some((name.clone(), program.clone()));
                                        ui.close();
                                    }
                                }
                            });
                        }
                    } else {
                        clicked =
                            gui_parity::context_menu_items_dynamic(ui, items, &[], &shortcut_for);
                    }
                });
            });
        if let Some(color) = color_pick {
            close = true;
            if ti < self.tracks.len() {
                self.push_undo_labeled("Track Color");
                self.tracks[ti].color = color;
                self.status = "Track color changed".into();
            }
        }
        if let Some((name, program)) = editor_pick {
            close = true;
            if let Some(path) = self.explorer_selected.clone() {
                self.launch_editor(&name, &program, &path);
            }
        }
        if let Some(action) = env_action {
            close = true;
            self.run_env_action(ti, ei, action);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            close = true;
        }
        if let Some(idx) = clicked {
            close = true;
            self.run_ctx_action(ctx, kind, idx, ti, ei);
        } else if ctx.input(|i| i.pointer.any_pressed()) {
            // Click elsewhere closes (next frame's press outside menu is
            // approximated by any press not consumed as an item).
            if let Some(p) = ctx.input(|i| i.pointer.latest_pos()) {
                let menu_rect = egui::Rect::from_min_size(pos, egui::vec2(menu_w + 8.0, menu_h));
                if !menu_rect.contains(p) {
                    close = true;
                    // Swallow the dismiss click so it doesn't paint/select.
                    self.suppress_grid_until_release = true;
                }
            }
        }
        if close {
            self.ctx_menu = None;
        }
    }

    /// Dispatch an envelope-point context menu action against the
    /// active envelope, using the full_c clipboard helpers.
    fn run_env_action(&mut self, ti: usize, ei: usize, action: gui_ext::gui_full_c::EnvMenuAction) {
        use gui_ext::gui_full_c as full_c;
        if ti >= self.tracks.len() {
            return;
        }
        let mode = self.env_mode;
        let (range, default_value): ((f32, f32), f32) = match mode {
            EnvMode::Pan | EnvMode::Surround => ((-1.0, 1.0), 0.0),
            EnvMode::Automation => ((0.0, 1.0), 0.0),
            _ => ((0.0, 1.5), 1.0),
        };
        // Indices the action applies to: all points after Select All,
        // else the clicked point, else every point.
        let point_count = match mode {
            EnvMode::Pan => self.tracks[ti].pan_env.len(),
            EnvMode::Automation => self.tracks[ti].auto_env.len(),
            EnvMode::Surround => self.tracks[ti].surround_env.len(),
            _ => self.tracks[ti].vol_env.len(),
        };
        // A miss (ei == MAX) is NOT "all points": only an explicit
        // Select All widens the target. Point actions on a miss no-op.
        if ei == usize::MAX && !self.env_select_all {
            match action {
                full_c::EnvMenuAction::SelectAll => {
                    self.env_select_all = true;
                    self.status = format!("{point_count} envelope points selected");
                }
                full_c::EnvMenuAction::Paste => {}
                _ => {
                    self.status =
                        "Envelope: right-click a point first (or Select All for every point)"
                            .into();
                    return;
                }
            }
        }
        let indices: Vec<usize> = if self.env_select_all {
            (0..point_count).collect()
        } else if ei < point_count {
            vec![ei]
        } else {
            Vec::new()
        };
        let paste_at = if ei != usize::MAX && ei < point_count {
            match mode {
                EnvMode::Pan => self.tracks[ti].pan_env[ei].0,
                EnvMode::Automation => self.tracks[ti].auto_env[ei].0,
                EnvMode::Surround => self.tracks[ti].surround_env[ei].0,
                _ => self.tracks[ti].vol_env[ei].0,
            }
        } else {
            self.cursor_beat
        };
        // Undo snapshot before borrowing the envelope mutably.
        let needs_undo = matches!(
            action,
            full_c::EnvMenuAction::SetGainDb(_)
                | full_c::EnvMenuAction::Cut
                | full_c::EnvMenuAction::Delete
                | full_c::EnvMenuAction::ResetAll
                | full_c::EnvMenuAction::Fade(_)
        ) || (matches!(action, full_c::EnvMenuAction::Paste)
            && !self.ext.full_c.env_clipboard.is_empty());
        if needs_undo {
            self.push_undo();
        }
        // Take the clipboard out while mutating the track envelope.
        let mut clipboard = std::mem::take(&mut self.ext.full_c.env_clipboard);
        let points = match mode {
            EnvMode::Pan => &mut self.tracks[ti].pan_env,
            EnvMode::Automation => &mut self.tracks[ti].auto_env,
            EnvMode::Surround => &mut self.tracks[ti].surround_env,
            _ => &mut self.tracks[ti].vol_env,
        };
        match action {
            full_c::EnvMenuAction::SetGainDb(db) => {
                let value = if mode == EnvMode::Pan || mode == EnvMode::Surround {
                    if db > 0.0 {
                        1.0
                    } else if db == 0.0 {
                        0.0
                    } else {
                        -1.0
                    }
                } else {
                    full_c::gain_from_db(db).clamp(range.0, range.1)
                };
                full_c::env_set_value(points, &indices, value);
                self.status = format!("Envelope point set to {value:.2}");
            }
            full_c::EnvMenuAction::SetTo => {
                let current = points
                    .get(indices.first().copied().unwrap_or(0))
                    .map(|p| p.1)
                    .unwrap_or(default_value);
                let text = if mode == EnvMode::Pan || mode == EnvMode::Surround {
                    format!("{current:.2}")
                } else if current > 0.0 {
                    format!("{:.1}", 20.0 * current.log10())
                } else {
                    "-60".to_string()
                };
                self.env_set_to = Some((ti, ei, text));
            }
            full_c::EnvMenuAction::Cut => {
                clipboard = full_c::env_cut(points, &indices);
                self.status = format!("Cut {} envelope points", clipboard.points.len());
            }
            full_c::EnvMenuAction::Copy => {
                clipboard = full_c::env_copy(points, &indices);
                self.status = format!("Copied {} envelope points", clipboard.points.len());
            }
            full_c::EnvMenuAction::Paste => {
                if clipboard.is_empty() {
                    self.status = "Envelope clipboard is empty".into();
                } else {
                    let pasted = clipboard.paste(points, paste_at, Some(range));
                    self.status = format!(
                        "Pasted {} envelope points at beat {paste_at:.1}",
                        pasted.len()
                    );
                }
            }
            full_c::EnvMenuAction::Delete => {
                let removed = full_c::env_delete(points, &indices);
                self.status = format!("Deleted {removed} envelope points");
            }
            full_c::EnvMenuAction::Fade(label) => {
                let curve = match label {
                    "Linear Fade" => "linear",
                    "Fast Fade" => "fast",
                    "Slow Fade" => "slow",
                    "Sharp Fade" => "sharp",
                    "Hold" => "hold",
                    _ => "smooth",
                };
                // Per-segment curve stored on the point itself.
                for &i in &indices {
                    if let Some(point) = points.get_mut(i) {
                        point.2 = curve.to_string();
                    }
                }
                self.status = format!("Envelope fade: {curve}");
            }
            full_c::EnvMenuAction::SelectAll => {
                self.env_select_all = true;
                self.status = format!("{point_count} envelope points selected");
                self.ext.full_c.env_clipboard = clipboard;
                return;
            }
            full_c::EnvMenuAction::ResetAll => {
                full_c::env_reset(points, default_value);
                self.status = "Envelope reset".into();
            }
        }
        self.env_select_all = false;
        self.ext.full_c.env_clipboard = clipboard;
    }

    fn run_ctx_action(
        &mut self,
        ctx: &egui::Context,
        kind: CtxKind,
        idx: usize,
        ti: usize,
        ei: usize,
    ) {
        match kind {
            CtxKind::Track => {
                if ti >= self.tracks.len() {
                    return;
                }
                self.current_track = ti;
                match idx {
                    0 => self.renaming_track = Some(ti),
                    1 => {
                        if let Some(bpm) = self.tracks[ti].detected_bpm {
                            self.bpm = bpm;
                            self.status = format!("Project tempo set to original {bpm:.3} BPM");
                        } else {
                            self.status = "No original tempo known for this track".into();
                        }
                    }
                    2 => {
                        self.selected = self.tracks[ti].events.first().map(|_| (ti, 0));
                        self.act(ctx, "edit.cut");
                    }
                    3 => {
                        self.selected = self.tracks[ti].events.first().map(|_| (ti, 0));
                        self.act(ctx, "edit.copy");
                    }
                    4 => self.act(ctx, "edit.paste"),
                    5 => {
                        self.push_undo();
                        let name = self.tracks[ti].name.clone();
                        self.remove_track_remap(ti);
                        self.status = format!("Deleted track {name} (Ctrl+Z undoes)");
                    }
                    6 => {
                        self.push_undo();
                        let mut c = self.tracks[ti].clone();
                        c.name = format!("{} (copy)", c.name);
                        // Inserting shifts later indices: remap targets.
                        for track in &mut self.tracks {
                            for idx in [&mut track.bus_target, &mut track.sidechain_from] {
                                if *idx > ti as i32 {
                                    *idx += 1;
                                }
                            }
                        }
                        if c.bus_target > ti as i32 {
                            c.bus_target += 1;
                        }
                        if c.sidechain_from > ti as i32 {
                            c.sidechain_from += 1;
                        }
                        self.tracks.insert(ti + 1, c);
                        self.status = "Track duplicated".into();
                    }
                    7 => {
                        self.push_undo();
                        self.tracks[ti].pitch_shift += 1.0;
                        self.status = format!("Pitch shift {:+.0} st", self.tracks[ti].pitch_shift);
                    }
                    8 => {
                        self.env_mode = if self.env_mode == EnvMode::Volume {
                            EnvMode::None
                        } else {
                            EnvMode::Volume
                        };
                    }
                    9 => {
                        self.env_mode = EnvMode::Automation;
                    }
                    10 => {
                        let colors = [
                            [89, 115, 168],
                            [124, 52, 65],
                            [89, 156, 168],
                            [93, 65, 129],
                            [51, 137, 124],
                            [200, 160, 90],
                        ];
                        let cur = colors
                            .iter()
                            .position(|c| *c == self.tracks[ti].color)
                            .unwrap_or(0);
                        self.tracks[ti].color = colors[(cur + 1) % colors.len()];
                    }
                    11 => {
                        self.default_track_volume = Some(self.tracks[ti].volume);
                        self.dialog_state.prefs.default_track_kind = self.tracks[ti].kind.clone();
                        self.status = format!(
                            "Default track properties saved ({} at {:.1} dB)",
                            self.tracks[ti].kind,
                            20.0 * self.tracks[ti].volume.max(0.0001).log10()
                        );
                    }
                    12 => self.open_beat_map_wizard_track(ti),
                    _ => {
                        self.show_track_props = true;
                        self.dock_open[0] = true;
                        self.show_explorer = true;
                        self.dock_tab = DockTab::TrackProps;
                    }
                }
            }
            CtxKind::Event => {
                if ti >= self.tracks.len() {
                    return;
                }
                self.current_track = ti;
                if ei == usize::MAX && matches!(idx, 2 | 3 | 4 | 6 | 7 | 8 | 9) {
                    self.status = "Select an event first".into();
                    return;
                }
                if ei != usize::MAX && ei < self.tracks[ti].events.len() {
                    self.selected = Some((ti, ei));
                    self.selected_events = vec![(ti, ei)];
                }
                match idx {
                    0 => {
                        self.dock_tab = DockTab::Chopper;
                        self.show_explorer = true;
                    }
                    1 => {
                        let all: Vec<(usize, usize)> = (0..self.tracks[ti].events.len())
                            .map(|ei| (ti, ei))
                            .collect();
                        self.select_events(all, "Select All on Track");
                    }
                    2 => {
                        let from = self.tracks[ti]
                            .events
                            .get(ei)
                            .map(|ev| ev.start)
                            .unwrap_or(self.cursor_beat);
                        let rest: Vec<(usize, usize)> = self.tracks[ti]
                            .events
                            .iter()
                            .enumerate()
                            .filter(|(_, ev)| ev.start >= from - 0.001)
                            .map(|(i, _)| (ti, i))
                            .collect();
                        self.select_events(rest, "Select Events to End");
                    }
                    3 => self.act(ctx, "edit.cut"),
                    4 => self.act(ctx, "edit.copy"),
                    5 => self.act(ctx, "edit.paste"),
                    6 => self.act(ctx, "edit.delete"),
                    7 => self.act(ctx, "edit.split"),
                    8 => self.act(ctx, "edit.join"),
                    9 => {
                        self.push_undo();
                        self.tracks[ti].pitch_shift += 1.0;
                        self.status = format!("Pitch shift {:+.0} st", self.tracks[ti].pitch_shift);
                    }
                    10 => {
                        self.env_mode = EnvMode::Volume;
                    }
                    11 => {
                        self.env_mode = EnvMode::Automation;
                    }
                    12 => {
                        self.tracks[ti].quick_fade = !self.tracks[ti].quick_fade;
                        self.status = format!(
                            "Quick Fade Edges {}",
                            if self.tracks[ti].quick_fade {
                                "on"
                            } else {
                                "off"
                            }
                        );
                    }
                    _ => {
                        if ei != usize::MAX && ei < self.tracks[ti].events.len() {
                            self.open_event_props(ti, ei);
                        } else {
                            self.status = "Properties: select an event first".into();
                        }
                    }
                }
            }
            CtxKind::Ruler => match idx {
                0 => self.act(ctx, "marker.region"),
                1 => self.act(ctx, "transport.loop_play"),
                2 => {
                    let span = (self.loop_region.1 - self.loop_region.0).max(1.0);
                    self.zoom = (self.last_grid_w / 10.1 / span).clamp(0.2, 16.0);
                    self.view_start = self.loop_region.0;
                }
                3 => {
                    let visible = self.last_grid_w / (10.1 * self.zoom);
                    self.loop_region = (self.view_start, self.view_start + visible);
                    self.loop_enabled = true;
                }
                4 => {
                    self.loop_region = (0.0, self.project_beats());
                    self.loop_enabled = true;
                }
                5 => {
                    self.time_selection = Some(self.loop_region);
                }
                _ => self.act(ctx, "edit.render_to_track"),
            },
            CtxKind::Explorer => {
                let Some(path) = self.explorer_selected.clone() else {
                    return;
                };
                match idx {
                    0 => self.add_media_track(&path),
                    1 => self.preview_media(&path),
                    2 => {
                        let editor = self
                            .dialog_state
                            .prefs
                            .editing_apps
                            .iter()
                            .find(|a| !a.trim().is_empty())
                            .cloned();
                        let spawned = match &editor {
                            Some(app) => std::process::Command::new(app).arg(&path).spawn(),
                            None => std::process::Command::new("xdg-open").arg(&path).spawn(),
                        };
                        self.status = match spawned {
                            Ok(_) => format!("Opened {path} in external player"),
                            Err(e) => format!("Open with Player failed: {e}"),
                        };
                    }
                    3 => {
                        if let Some(parent) = std::path::Path::new(&path).parent() {
                            self.explorer_dir = parent.to_string_lossy().into_owned();
                        }
                    }
                    4 => {
                        if !self.explorer_favorites.contains(&self.explorer_dir) {
                            self.explorer_favorites.push(self.explorer_dir.clone());
                        }
                        self.ext.favorites = self.explorer_favorites.clone();
                        self.ext.persist();
                        self.status = "Folder added to My Favorites".into();
                    }
                    5 => {
                        let in_use = self.tracks.iter().any(|t| {
                            t.source == path || t.soundfont == path || t.takes.contains(&path)
                        });
                        if let Some(action) = gui_explorer_full::request_delete(
                            std::path::Path::new(&path),
                            self.confirm_media_delete,
                            in_use,
                            &mut self.delete_confirm,
                        ) {
                            self.handle_explorer_action(action);
                        }
                    }
                    6 => {
                        self.rename_state.open_for(std::path::PathBuf::from(&path));
                    }
                    7 => self.open_beat_map_wizard_file(&path),
                    _ => {
                        // Properties: full media description in status,
                        // plus file size / modified time when available.
                        let meta = std::fs::metadata(&path).ok();
                        let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
                        let desc = load_source(&path)
                            .map(|wav| describe(&wav))
                            .unwrap_or_else(|| "Not loadable audio".into());
                        self.status = format!("{path} ({size} bytes): {desc}");
                    }
                }
            }
            CtxKind::Envelope => {
                // The menu itself renders via envelope_point_menu_ui;
                // this index mapping mirrors ENVELOPE_CTX order.
                use gui_ext::gui_full_c::EnvMenuAction as EnvAction;
                let action = match idx {
                    0 => EnvAction::SetGainDb(6.0),
                    1 => EnvAction::SetGainDb(0.0),
                    2 => EnvAction::SetGainDb(f32::NEG_INFINITY),
                    3 => EnvAction::SetTo,
                    4 => EnvAction::Cut,
                    5 => EnvAction::Copy,
                    6 => EnvAction::Paste,
                    7 => EnvAction::Delete,
                    8..=13 => EnvAction::Fade(
                        [
                            "Linear Fade",
                            "Fast Fade",
                            "Slow Fade",
                            "Smooth Fade",
                            "Sharp Fade",
                            "Hold",
                        ][idx - 8],
                    ),
                    14 => EnvAction::SelectAll,
                    _ => EnvAction::ResetAll,
                };
                self.run_env_action(ti, ei, action);
            }
            CtxKind::Mixer => {
                match idx {
                    0 => {
                        if ti < self.tracks.len() {
                            self.current_track = ti;
                            self.renaming_track = Some(ti);
                            self.status = "Rename in the track header (left)".into();
                        } else {
                            self.status = "Preview/Master strips cannot be renamed".into();
                        }
                    }
                    1 => {
                        if ti < self.tracks.len() && self.tracks[ti].kind == "bus" {
                            self.push_undo();
                            let name = self.tracks[ti].name.clone();
                            self.remove_track_remap(ti);
                            self.status = format!("Deleted bus {name} (Ctrl+Z undoes)");
                        } else if ti < self.tracks.len() {
                            self.status = "Mixer Delete removes bus strips; delete tracks from the track menu".into();
                        } else {
                            self.status = "Delete is disabled for Preview/Master".into();
                        }
                    }
                    _ => {
                        self.show_project_props = true;
                        self.project_props_tab = 1;
                    }
                }
            }
        }
    }

    /// Step-record actions from the dialog, keyboard and MIDI input.
    fn handle_step_action(&mut self, action: gui_piano_step::StepRecordAction) {
        use gui_piano_step::StepRecordAction as StepAction;
        match action {
            StepAction::Inserted(note) => {
                self.audition_pitch(note.pitch, note.velocity);
                self.status = format!(
                    "Step note {} at beat {:.2}",
                    gui_piano_step::note_name(note.pitch),
                    note.beat
                );
            }
            StepAction::Rest { beat, .. } => {
                self.status = format!("Step rest at beat {beat:.2}");
            }
            StepAction::EntriesChanged => {}
            StepAction::Cancelled => {
                self.show_step_record = false;
                self.status = "Step recording cancelled".into();
            }
            StepAction::Committed(entries) => {
                if entries.is_empty() {
                    self.show_step_record = false;
                    self.status = "Step recording: no notes entered, nothing committed".into();
                    return;
                }
                self.push_undo();
                let ti = if self
                    .tracks
                    .get(self.current_track)
                    .is_some_and(|t| t.kind == "midi")
                {
                    self.current_track
                } else {
                    let name = format!("MIDI {}", self.tracks.len() + 1);
                    self.tracks.push(blank_track(&name, "midi", [124, 118, 52]));
                    self.tracks.len() - 1
                };
                let count = entries.len();
                for entry in entries {
                    // Channel/off-velocity are per note (0-based
                    // channel, as stored in the entry); the track's
                    // own input channel is left alone.
                    self.tracks[ti].step_notes.push(StepNote {
                        beat: entry.note.beat,
                        pitch: entry.note.pitch,
                        velocity: entry.note.velocity,
                        length: entry.note.length,
                        channel: entry.channel.min(15),
                        off_velocity: entry.off_velocity.min(127),
                    });
                }
                self.tracks[ti].step_notes.sort_by(|a, b| {
                    a.beat
                        .partial_cmp(&b.beat)
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
                self.current_track = ti;
                self.cursor_beat = self.step_record.current_beat;
                self.step_size = self.step_record.step_size.beats();
                self.step_pitch = self.step_record.pitch;
                self.step_velocity = self.step_record.velocity;
                self.show_step_record = false;
                self.status = format!("Step recording: {count} notes committed");
            }
        }
    }

    fn extra_windows_ui(&mut self, ctx: &egui::Context) {
        // Event List (17): list-editor columns over conductor, MIDI
        // note/controller/bend and timeline-event rows.
        if self.show_event_list {
            use gui_dialogs::{EventListAction, EventListRow, EventListRowKind};
            let bpm = self.bpm.max(1.0);
            let hmsf = |beat: f32| {
                let secs = (beat.max(0.0) as f64) * 60.0 / bpm;
                let frames = ((secs.fract()) * 30.0) as u32;
                let total = secs as u64;
                format!(
                    "{:02}:{:02}:{:02}:{:02}",
                    total / 3600,
                    (total / 60) % 60,
                    total % 60,
                    frames
                )
            };
            let mbt = |beat: f32| fmt_pos(beat, self.time_sig_num, self.time_sig_den);
            let mut rows: Vec<EventListRow> = vec![
                EventListRow {
                    track: 0,
                    beat: 0.0,
                    hmsf: hmsf(0.0),
                    mbt: mbt(0.0),
                    channel: "-".into(),
                    message: "Sequence Name".into(),
                    data: [
                        String::new(),
                        String::new(),
                        String::new(),
                        if self.project_title.is_empty() {
                            "Untitled".into()
                        } else {
                            self.project_title.clone()
                        },
                    ],
                    kind: EventListRowKind::Meta,
                    select: None,
                },
                EventListRow {
                    track: 0,
                    beat: 0.0,
                    hmsf: hmsf(0.0),
                    mbt: mbt(0.0),
                    channel: "-".into(),
                    message: "Tempo".into(),
                    data: [
                        format!("{:.3} BPM", self.bpm),
                        String::new(),
                        String::new(),
                        String::new(),
                    ],
                    kind: EventListRowKind::Meta,
                    select: None,
                },
                EventListRow {
                    track: 0,
                    beat: 0.0,
                    hmsf: hmsf(0.0),
                    mbt: mbt(0.0),
                    channel: "-".into(),
                    message: "Time Signature".into(),
                    data: [
                        format!("{}/{}", self.time_sig_num, self.time_sig_den),
                        String::new(),
                        String::new(),
                        String::new(),
                    ],
                    kind: EventListRowKind::Meta,
                    select: None,
                },
                EventListRow {
                    track: 0,
                    beat: 0.0,
                    hmsf: hmsf(0.0),
                    mbt: mbt(0.0),
                    channel: "-".into(),
                    message: "Key Signature".into(),
                    data: [
                        gui_dialogs::key_name(self.key_root).to_string(),
                        if self.key_major { "Major" } else { "Minor" }.into(),
                        String::new(),
                        String::new(),
                    ],
                    kind: EventListRowKind::Meta,
                    select: None,
                },
            ];
            for (ti, track) in self.tracks.iter().enumerate() {
                // Reference Event List is MIDI-only (conductor rows plus
                // note/controller/bend events); audio tracks are excluded.
                if track.kind != "midi" {
                    continue;
                }
                let channel = (track.midi_channel.clamp(0, 15) + 1).to_string();
                for note in &track.step_notes {
                    rows.push(EventListRow {
                        track: ti + 1,
                        beat: note.beat,
                        hmsf: hmsf(note.beat),
                        mbt: mbt(note.beat),
                        channel: channel.clone(),
                        message: "Note".into(),
                        data: [
                            gui_piano_step::note_name(note.pitch),
                            format!("On Velocity ({})", note.velocity),
                            "Off Velocity (0)".into(),
                            format!("{:.3}", note.length as f64 * 60.0 / bpm),
                        ],
                        kind: EventListRowKind::Note,
                        select: None,
                    });
                }
                for &(beat, controller, value, chan) in &track.cc_events {
                    let name = match controller {
                        0 => "Bank MSB",
                        1 => "Modulation MSB",
                        7 => "Volume MSB",
                        10 => "Pan MSB",
                        11 => "Expression MSB",
                        32 => "Bank LSB",
                        64 => "Sustain Pedal",
                        _ => "Controller",
                    };
                    rows.push(EventListRow {
                        track: ti + 1,
                        beat,
                        hmsf: hmsf(beat),
                        mbt: mbt(beat),
                        channel: (chan + 1).to_string(),
                        message: name.into(),
                        data: [
                            controller.to_string(),
                            value.to_string(),
                            String::new(),
                            String::new(),
                        ],
                        kind: EventListRowKind::Controller,
                        select: None,
                    });
                }
                for &(beat, value, chan) in &track.bend_events {
                    rows.push(EventListRow {
                        track: ti + 1,
                        beat,
                        hmsf: hmsf(beat),
                        mbt: mbt(beat),
                        channel: (chan + 1).to_string(),
                        message: "Pitch Bend".into(),
                        data: [
                            value.to_string(),
                            String::new(),
                            String::new(),
                            String::new(),
                        ],
                        kind: EventListRowKind::Controller,
                        select: None,
                    });
                }
                for (ei, ev) in track.events.iter().enumerate() {
                    rows.push(EventListRow {
                        track: ti + 1,
                        beat: ev.start,
                        hmsf: hmsf(ev.start),
                        mbt: mbt(ev.start),
                        channel: "-".into(),
                        message: "Event".into(),
                        data: [
                            track.kind.clone(),
                            format!("{:.2} beats", ev.length),
                            String::new(),
                            std::path::Path::new(&track.source)
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| track.source.clone()),
                        ],
                        kind: EventListRowKind::Note,
                        select: Some((ti, ei)),
                    });
                }
            }
            rows.sort_by(|a, b| {
                a.beat
                    .partial_cmp(&b.beat)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(a.track.cmp(&b.track))
            });
            rows.truncate(5000);
            let track_names: Vec<String> = self.tracks.iter().map(|t| t.name.clone()).collect();
            let title = self
                .tracks
                .get(self.current_track)
                .map(|t| format!("Track Properties - {}", t.name))
                .unwrap_or_else(|| "Event List".into());
            let position = mbt(self.cursor_beat);
            let loop_labels = (mbt(self.loop_region.0), mbt(self.loop_region.1));
            let playing = self.player.is_some();
            let mut open = true;
            let mut actions = Vec::new();
            gui_dialogs::caller_window(
                ctx,
                "Event List",
                [1060.0, 600.0],
                [760.0, 360.0],
                [300.0, 80.0],
                true,
            )
            .id(egui::Id::new("event-list-window"))
            .open(&mut open)
            .show(ctx, |ui| {
                actions = gui_dialogs::scrollable_caller_body(
                    ui,
                    "event-list-scroll",
                    [1040.0, 586.0],
                    |ui| {
                        gui_dialogs::show_event_list(
                            ui,
                            &title,
                            &track_names,
                            &rows,
                            &position,
                            self.loop_region,
                            loop_labels,
                            playing,
                        )
                    },
                );
            });
            for action in actions {
                match action {
                    EventListAction::RowClicked {
                        beat,
                        select,
                        track,
                    } => {
                        self.cursor_beat = beat.max(0.0);
                        if track > 0 && track <= self.tracks.len() {
                            self.current_track = track - 1;
                        }
                        if let Some(s) = select {
                            self.selected = Some(s);
                            self.current_track = s.0;
                        }
                    }
                    EventListAction::Play => {
                        if self.player.is_none() {
                            self.toggle_play();
                        }
                    }
                    EventListAction::Stop => {
                        if self.player.is_some() {
                            self.toggle_play();
                        }
                    }
                    EventListAction::GoToStart => self.cursor_beat = 0.0,
                    EventListAction::GoToEnd => self.cursor_beat = self.project_beats(),
                    EventListAction::PrevMeasure => {
                        self.cursor_beat = (self.cursor_beat - self.per_bar()).max(0.0)
                    }
                    EventListAction::NextMeasure => {
                        self.cursor_beat =
                            (self.cursor_beat + self.per_bar()).min(self.project_beats())
                    }
                    EventListAction::LoopEdited(start, end) => {
                        self.set_loop_region((start, end));
                    }
                    EventListAction::Help => {
                        self.show_help_contents = true;
                        self.status =
                            "Event List: click a row to move the cursor and select its event"
                                .into();
                    }
                    EventListAction::Close => open = false,
                }
            }
            if !open {
                self.show_event_list = false;
            }
        }
        // Step Record (18)
        if self.show_step_record && !self.step_record_was_open {
            // Seed the step recorder from the cursor + legacy fields.
            self.step_record = gui_piano_step::StepRecordState::new(self.cursor_beat);
            self.step_record.step_size = gui_piano_step::StepDivision::from_beats(self.step_size);
            self.step_record.duration = self.step_record.step_size;
            self.step_record.pitch = self.step_pitch;
            self.step_record.velocity = self.step_velocity;
            self.step_record.channel = self
                .tracks
                .get(self.current_track)
                .map(|t| t.midi_channel.clamp(0, 15) as u8)
                .unwrap_or(0);
            self.step_record.beats_per_bar = self.per_bar() as u32;
            if self.midi_listener.is_none() && self.realtime_midi {
                if let Ok(listener) = alkali_midi::MidiInputListener::open(
                    self.dialog_state
                        .prefs
                        .midi_in
                        .split(' ')
                        .next()
                        .filter(|s| !s.is_empty() && *s != "(None)"),
                ) {
                    self.status = format!("MIDI step input: {}", listener.port_name());
                    self.midi_listener = Some(listener);
                }
            }
        }
        if self.show_step_record {
            let track_name = self
                .tracks
                .get(self.current_track)
                .map(|t| t.name.clone())
                .unwrap_or_else(|| "(none)".into());
            let input_port = self
                .midi_listener
                .as_ref()
                .map(|l| l.port_name().to_string())
                .unwrap_or_else(|| "(no MIDI input — keyboard entry works)".into());
            let mut open = true;
            let mut action = None;
            gui_dialogs::DialogWindow::new("MIDI Step Recording")
                .id("midi-step-recording")
                .open(&mut open)
                .default_pos([560.0, 180.0])
                .default_size([485.0, 410.0])
                .min_size([440.0, 380.0])
                .resizable(true)
                .help(true)
                .show(ctx, |ui| {
                    gui_dialogs::style_dialog_ui(ui);
                    action = gui_piano_step::show_step_record(
                        ui,
                        &mut self.step_record,
                        &track_name,
                        &input_port,
                    );
                });
            if let Some(action) = action {
                self.handle_step_action(action);
            }
            if !open {
                self.show_step_record = false;
            }
        }
        self.step_record_was_open = self.show_step_record;
        // Plug-In Chooser (19) — full chain window from gui_full_c.
        if self.show_plugin_chooser {
            self.ext.full_c.plugin_chooser.disabled_instruments =
                self.dialog_state.prefs.disabled_instruments.clone();
            self.plugin_chooser_window_c(ctx);
        }
        // Splash (Preferences > General > Show splash screen).
        if self.show_splash_window {
            let mut open = true;
            let mut close_splash = self
                .splash_opened
                .is_some_and(|t| t.elapsed() >= std::time::Duration::from_millis(1200));
            if !close_splash {
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
            }
            gui_dialogs::DialogWindow::new("Alkali")
                .id("alkali-splash-dialog")
                .open(&mut open)
                .resizable(false)
                .modal(true)
                .default_width(260.0)
                .help(false)
                .show(ctx, |ui| {
                    gui_dialogs::style_dialog_ui(ui);
                    ui.horizontal(|ui| {
                        let (rect, _) =
                            ui.allocate_exact_size(egui::vec2(64.0, 64.0), egui::Sense::hover());
                        gui_brand::draw_logo(&ui.painter_at(rect), rect, gui_theme::is_dark());
                        ui.vertical(|ui| {
                            ui.heading("ALKALI");
                            ui.label("loop-based music studio");
                        });
                    });
                    ui.label("Loop-based multitrack audio editor.");
                    ui.label(format!("{} tracks, {:.1} BPM", self.tracks.len(), self.bpm));
                    if ui.button("OK").clicked() {
                        close_splash = true;
                    }
                });
            if !open || close_splash {
                self.show_splash_window = false;
                self.splash_opened = None;
            }
        }
        // Project Properties (24/24b)
        if self.show_project_props {
            use gui_dialogs::ProjectPropsAction;
            let summary = format!(
                "{} tracks, {:.3} BPM, key {}, {}/{}",
                self.tracks.len(),
                self.bpm,
                self.key_label(),
                self.time_sig_num,
                self.time_sig_den
            );
            let inputs: Vec<String> = alkali_engine::list_input_devices()
                .into_iter()
                .map(|d| d.name)
                .collect();
            let outputs: Vec<String> = alkali_engine::list_output_devices()
                .into_iter()
                .map(|d| d.name)
                .collect();
            let mut open = true;
            let mut actions = Vec::new();
            gui_dialogs::caller_window(
                ctx,
                "Project Properties",
                [430.0, 470.0],
                [430.0, 470.0],
                [620.0, 180.0],
                false,
            )
            .open(&mut open)
            .show(ctx, |ui| {
                actions = gui_dialogs::scrollable_caller_body(
                    ui,
                    "project-props-scroll",
                    [410.0, 456.0],
                    |ui| {
                        gui_dialogs::show_project_properties(
                            ui,
                            &mut self.project_props_tab,
                            gui_dialogs::ProjectPropsFields {
                                title: &mut self.project_title,
                                artist: &mut self.project_artist,
                                engineer: &mut self.project_engineer,
                                copyright: &mut self.project_copyright,
                                comments: &mut self.project_comments,
                                master_surround: &mut self.master_bus_surround,
                                additional_buses: &mut self.additional_buses,
                                sample_rate: &mut self.ext.device.sample_rate,
                                bit_depth: &mut self.dialog_state.prefs.record_bit_depth,
                                lfe_filter: &mut self.lfe_filter,
                                lfe_cutoff: &mut self.lfe_cutoff,
                                lfe_quality: &mut self.lfe_quality,
                                start_new_projects: &mut self.start_new_projects,
                                output_device: &mut self.ext.device.output_device,
                                input_device: &mut self.ext.device.input_device,
                                buffer_frames: &mut self.ext.device.buffer_frames,
                                latency_ms: &mut self.ext.device.latency_ms,
                            },
                            &summary,
                            &inputs,
                            &outputs,
                        )
                    },
                );
            });
            for action in actions {
                match action {
                    ProjectPropsAction::Ok => {
                        self.apply_project_props();
                        self.show_project_props = false;
                    }
                    ProjectPropsAction::Cancel | ProjectPropsAction::Close => {
                        self.show_project_props = false;
                    }
                    ProjectPropsAction::Apply => self.apply_project_props(),
                    ProjectPropsAction::Help => {
                        self.show_help_contents = true;
                        self.status =
                            "Project Properties: Summary tags the project, Audio sets the master bus"
                                .into();
                    }
                    ProjectPropsAction::AudioPreferences => {
                        self.dialog_state.prefs.tab = gui_dialogs::PrefsTab::Audio;
                        self.show_prefs = true;
                    }
                    ProjectPropsAction::SaveDevices => {
                        // Same persistence as the device settings
                        // section: keep embedded preferences in step.
                        let none = gui_dialogs::NO_DEVICE.to_string();
                        self.ext.prefs.playback_device = if self.ext.device.output_device.is_empty()
                        {
                            none.clone()
                        } else {
                            self.ext.device.output_device.clone()
                        };
                        self.ext.prefs.record_device = if self.ext.device.input_device.is_empty() {
                            none
                        } else {
                            self.ext.device.input_device.clone()
                        };
                        self.ext.prefs.sample_rate = self.ext.device.sample_rate;
                        self.ext.prefs.buffer_frames = self.ext.device.buffer_frames;
                        self.ext.prefs.latency_offset_ms = self.ext.device.latency_ms;
                        self.dialog_state.prefs = self.ext.prefs.clone();
                        self.ext.persist();
                        self.status = format!(
                            "Device settings saved ({} Hz, {}-frame buffer). Applied on next playback/record where the engine supports it.",
                            self.ext.device.sample_rate, self.ext.device.buffer_frames
                        );
                    }
                }
            }
            if !open {
                self.show_project_props = false;
            }
        }
        // About (55, Alkali branding)
        if self.show_about {
            let mem_gb = std::fs::read_to_string("/proc/meminfo")
                .ok()
                .and_then(|text| {
                    text.lines()
                        .find(|l| l.starts_with("MemTotal:"))
                        .and_then(|l| l.split_whitespace().nth(1))
                        .and_then(|kb| kb.parse::<f64>().ok())
                })
                .map(|kb| format!("{:.1} GB", kb / 1_048_576.0))
                .unwrap_or_else(|| "unknown".into());
            let info = gui_dialogs::AboutInfo {
                version: env!("CARGO_PKG_VERSION").to_string(),
                computer: vec![
                    (
                        "Operating system".into(),
                        format!("{} ({})", std::env::consts::OS, std::env::consts::ARCH),
                    ),
                    (
                        "CPU cores".into(),
                        std::thread::available_parallelism()
                            .map(|n| n.get().to_string())
                            .unwrap_or_else(|_| "unknown".into()),
                    ),
                    ("Memory".into(), mem_gb),
                    ("Sample rate".into(), format!("{} Hz", SR)),
                    ("Tracks".into(), self.tracks.len().to_string()),
                    (
                        "Project".into(),
                        format!(
                            "{:.3} BPM, key {}, {}/{}",
                            self.bpm,
                            self.key_label(),
                            self.time_sig_num,
                            self.time_sig_den
                        ),
                    ),
                    ("Audio".into(), "cpal; plug-ins: CLAP / VST3".into()),
                ],
            };
            let mut open = true;
            let mut actions = Vec::new();
            gui_dialogs::caller_window(
                ctx,
                "About Alkali",
                [454.0, 400.0],
                [454.0, 400.0],
                [680.0, 220.0],
                false,
            )
            .open(&mut open)
            .show(ctx, |ui| {
                actions =
                    gui_dialogs::scrollable_caller_body(ui, "about-scroll", [434.0, 386.0], |ui| {
                        gui_dialogs::show_about(ui, &mut self.about_tab, &info)
                    });
            });
            if !actions.is_empty() {
                self.show_about = false;
            }
            if !open {
                self.show_about = false;
            }
        }
    }

    fn dock_ui(&mut self, ui: &mut egui::Ui) {
        // No forced minimum height: the panel owns the height
        // (resizable, persisted) and every pane below sizes itself
        // from the available rect, so dragging the dock edge
        // smaller actually sticks instead of snapping back.
        ui.spacing_mut().item_spacing.y = 0.0;
        let avail = ui.available_size();
        let bus_idx: Vec<usize> = self
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| t.kind == "bus")
            .map(|(i, _)| i)
            .collect();
        self.bus_meters
            .resize(bus_idx.len(), gui_parity::MeterState::default());
        self.track_meters
            .resize(self.tracks.len(), gui_parity::MeterState::default());
        self.track_peaks.resize(self.tracks.len(), (0.0, 0.0));
        self.bus_peaks.resize(bus_idx.len(), (0.0, 0.0));
        let (explorer_w, mixer_w) = gui_layout::dock_split(
            avail.x,
            self.ext.layout.mixer_width,
            self.show_explorer,
            self.show_mixer,
        );
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            if self.show_explorer {
                ui.allocate_ui_with_layout(
                    egui::vec2(explorer_w, avail.y),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        let body_h = (avail.y - 20.0).max(30.0);
                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), body_h),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| match self.dock_tab {
                                DockTab::Explorer => self.explorer_ui(ui),
                                DockTab::Chopper => self.chopper_ui(ui, 0.0),
                                DockTab::TrackProps => {
                                    egui::ScrollArea::vertical()
                                        .id_salt("dock-track-props")
                                        .auto_shrink([false, false])
                                        .show(ui, |ui| self.track_properties_body_c(ui));
                                }
                                DockTab::Surround => {
                                    egui::ScrollArea::vertical()
                                        .id_salt("dock-surround")
                                        .auto_shrink([false, false])
                                        .show(ui, |ui| self.surround_body_c(ui));
                                }
                                DockTab::Synth => {
                                    egui::ScrollArea::vertical()
                                        .id_salt("dock-synth")
                                        .auto_shrink([false, false])
                                        .show(ui, |ui| self.soft_synth_body_c(ui));
                                }
                            },
                        );
                        ui.horizontal(|ui| {
                            let mut tabs = vec![
                                (DockTab::Chopper, "Chopper"),
                                (DockTab::Explorer, "Explorer"),
                            ];
                            if self.dock_open[0] || self.dock_tab == DockTab::TrackProps {
                                tabs.push((DockTab::TrackProps, "Track Properties"));
                            }
                            if self.dock_open[1] || self.dock_tab == DockTab::Surround {
                                tabs.push((DockTab::Surround, "Surround Panner"));
                            }
                            if self.dock_open[2] || self.dock_tab == DockTab::Synth {
                                tabs.push((DockTab::Synth, "Soft Synth Properties"));
                            }
                            // Trapezoid tabs sharing slanted edges.
                            ui.spacing_mut().item_spacing.x = -gui_ext::DOCK_TAB_SLANT;
                            for (tab, label) in tabs {
                                let sel = self.dock_tab == tab;
                                let closable = match tab {
                                    DockTab::TrackProps => Some(0usize),
                                    DockTab::Surround => Some(1),
                                    DockTab::Synth => Some(2),
                                    _ => None,
                                };
                                let (clicked, close_clicked) =
                                    gui_ext::dock_tab_ui(ui, label, sel, closable.is_some());
                                if clicked {
                                    self.dock_tab = tab;
                                }
                                if close_clicked {
                                    if let Some(idx) = closable {
                                        self.dock_open[idx] = false;
                                        match idx {
                                            0 => self.show_track_props = false,
                                            1 => self.show_surround = false,
                                            _ => self.show_synth = false,
                                        }
                                        if self.dock_tab == tab {
                                            self.dock_tab = DockTab::Explorer;
                                        }
                                    }
                                }
                            }
                        });
                    },
                );
            } else if !self.show_mixer {
                ui.label("Explorer hidden (View > Explorer)");
            }
            if self.show_explorer && self.show_mixer {
                // Draggable explorer|mixer splitter (double-click resets).
                let (split_rect, _) = ui.allocate_exact_size(
                    egui::vec2(gui_layout::SPLITTER_W, avail.y),
                    egui::Sense::hover(),
                );
                let ev =
                    gui_layout::vertical_splitter(ui, split_rect, ui.id().with("mixer-splitter"));
                if ev.double_clicked {
                    self.ext.layout.mixer_width = gui_layout::MIXER_DEFAULT_W;
                } else if ev.drag_delta_x != 0.0 {
                    self.ext.layout.mixer_width =
                        gui_layout::clamp_mixer_width(mixer_w - ev.drag_delta_x, avail.x);
                }
                if ev.finished {
                    self.ext.persist();
                }
            }
            if self.show_mixer {
                ui.allocate_ui_with_layout(
                    egui::vec2(mixer_w, avail.y),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        let strip_count = 2
                            + bus_idx.len()
                            + self
                                .tracks
                                .iter()
                                .filter(|t| t.kind != "bus" && t.kind != "video")
                                .count();
                        let header = ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 3.0;
                            if tool_btn(ui, ph::X, "Hide Mixer (Alt+3)", false, true, 14.0) {
                                self.show_mixer = false;
                            }
                            if mixer_w >= 150.0 {
                                ui.label(
                                    egui::RichText::new(format!("Mixer: {strip_count}"))
                                        .strong()
                                        .size(12.0),
                                )
                                .on_hover_text("Preview, track, bus and Master strips");
                                ui.separator();
                            }
                            if tool_btn(ui, ph::FADERS, "Track properties", false, true, 21.0) {
                                self.act(&ui.ctx().clone(), "window.track_props");
                            }
                            if tool_btn(ui, ph::SPEAKER_HIGH, "Surround panner", false, true, 21.0)
                            {
                                self.act(&ui.ctx().clone(), "window.surround");
                            }
                            if mixer_w >= 130.0
                                && tool_btn(ui, ph::PIANO_KEYS, "Soft synth", false, true, 21.0)
                            {
                                self.act(&ui.ctx().clone(), "window.synth");
                            }
                            if mixer_w >= 130.0
                                && tool_btn(
                                    ui,
                                    ph::CHART_BAR,
                                    "Analysis / meters",
                                    self.show_analysis,
                                    true,
                                    21.0,
                                )
                            {
                                self.show_analysis = !self.show_analysis;
                            }
                        });
                        ui.add_space(6.0);
                        // Reserve the horizontal scrollbar's 14px so
                        // strips end above it, not under the status bar.
                        let body_h =
                            (avail.y - header.response.rect.height() - 6.0 - 14.0).max(40.0);
                        // Kdenlive-style strips flex to fill a wide
                        // mixer and scroll at the dense minimum pitch.
                        // Scale numbers stay visible even when crowded.
                        let strip_w = gui_layout::mixer_strip_width(mixer_w, strip_count);
                        egui::ScrollArea::horizontal()
                            .id_salt("mixer-strips")
                            .scroll_bar_visibility(
                                egui::scroll_area::ScrollBarVisibility::AlwaysVisible,
                            )
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 0.0;
                                    ui.set_min_height(body_h);
                                    let mut ctx_at: Option<(usize, egui::Pos2)> = None;
                                    let mut solo_at: Option<(usize, bool)> = None;
                                    let mut fx_at: Option<usize> = None;
                                    let act = Self::mixer_strip_ui(
                                        ui,
                                        strip_w,
                                        "P",
                                        "Preview",
                                        usize::MAX - 1,
                                        &mut self.preview_volume,
                                        0.5,
                                        &mut self.preview_muted,
                                        &mut self.preview_solo,
                                        self.preview_peak,
                                        &mut self.preview_meter,
                                        None,
                                        None,
                                        false,
                                    );
                                    if act.secondary {
                                        ctx_at = Some((
                                            usize::MAX - 1,
                                            ui.input(|i| {
                                                i.pointer.latest_pos().unwrap_or_default()
                                            }),
                                        ));
                                    }
                                    if let Some(shift) = act.solo_shift {
                                        solo_at = Some((usize::MAX - 1, shift));
                                    }
                                    let track_ids: Vec<usize> = self
                                        .tracks
                                        .iter()
                                        .enumerate()
                                        .filter(|(_, t)| t.kind != "bus" && t.kind != "video")
                                        .map(|(i, _)| i)
                                        .collect();
                                    for (n, ti) in track_ids.into_iter().enumerate() {
                                        let name = self.tracks[ti].name.clone();
                                        let level =
                                            self.track_peaks.get(ti).copied().unwrap_or((0.0, 0.0));
                                        let mut pan =
                                            env_at(&self.tracks[ti].pan_env, self.cursor_beat, 0.0);
                                        let old_pan = pan;
                                        let is_midi = self.tracks[ti].kind == "midi";
                                        let tr = &mut self.tracks[ti];
                                        let armed = if is_midi {
                                            &mut tr.armed
                                        } else {
                                            &mut tr.audio_armed
                                        };
                                        let act = Self::mixer_strip_ui(
                                            ui,
                                            strip_w,
                                            &format!("{}", n + 1),
                                            &name,
                                            ti,
                                            &mut tr.volume,
                                            0.501_187_2,
                                            &mut tr.muted,
                                            &mut tr.solo,
                                            level,
                                            &mut self.track_meters[ti],
                                            Some(&mut pan),
                                            Some(armed),
                                            true,
                                        );
                                        if (pan - old_pan).abs() > f32::EPSILON {
                                            let delta = pan - old_pan;
                                            if self.tracks[ti].pan_env.is_empty() {
                                                let total = self.project_beats();
                                                self.tracks[ti].pan_env = vec![
                                                    EnvPoint::new(0.0, pan),
                                                    EnvPoint::new(total, pan),
                                                ];
                                            } else {
                                                for pt in &mut self.tracks[ti].pan_env {
                                                    pt.1 = (pt.1 + delta).clamp(-1.0, 1.0);
                                                }
                                            }
                                        }
                                        if act.secondary {
                                            ctx_at = Some((
                                                ti,
                                                ui.input(|i| {
                                                    i.pointer.latest_pos().unwrap_or_default()
                                                }),
                                            ));
                                        }
                                        if let Some(shift) = act.solo_shift {
                                            solo_at = Some((ti, shift));
                                        }
                                        if act.fx_clicked {
                                            fx_at = Some(ti);
                                        }
                                    }
                                    for (bi, &ti) in bus_idx.iter().enumerate() {
                                        let name = self.tracks[ti].name.clone();
                                        let level =
                                            self.bus_peaks.get(bi).copied().unwrap_or((0.0, 0.0));
                                        let mut pan =
                                            env_at(&self.tracks[ti].pan_env, self.cursor_beat, 0.0);
                                        let old_pan = pan;
                                        let letter = ((b'A' + (bi % 26) as u8) as char).to_string();
                                        let tr = &mut self.tracks[ti];
                                        let act = Self::mixer_strip_ui(
                                            ui,
                                            strip_w,
                                            &letter,
                                            &name,
                                            ti | (1usize << 40),
                                            &mut tr.volume,
                                            1.0,
                                            &mut tr.muted,
                                            &mut tr.solo,
                                            level,
                                            &mut self.bus_meters[bi],
                                            Some(&mut pan),
                                            None,
                                            true,
                                        );
                                        if (pan - old_pan).abs() > f32::EPSILON {
                                            let delta = pan - old_pan;
                                            if self.tracks[ti].pan_env.is_empty() {
                                                let total = self.project_beats();
                                                self.tracks[ti].pan_env = vec![
                                                    EnvPoint::new(0.0, pan),
                                                    EnvPoint::new(total, pan),
                                                ];
                                            } else {
                                                for pt in &mut self.tracks[ti].pan_env {
                                                    pt.1 = (pt.1 + delta).clamp(-1.0, 1.0);
                                                }
                                            }
                                        }
                                        if act.secondary {
                                            ctx_at = Some((
                                                ti,
                                                ui.input(|i| {
                                                    i.pointer.latest_pos().unwrap_or_default()
                                                }),
                                            ));
                                        }
                                        if let Some(shift) = act.solo_shift {
                                            solo_at = Some((ti, shift));
                                        }
                                        if act.fx_clicked {
                                            fx_at = Some(ti);
                                        }
                                    }
                                    let act = Self::mixer_strip_ui(
                                        ui,
                                        strip_w,
                                        "M",
                                        "Master",
                                        usize::MAX,
                                        &mut self.master_volume,
                                        1.0,
                                        &mut self.master_muted,
                                        &mut self.master_solo,
                                        self.master_peak,
                                        &mut self.master_meter,
                                        None,
                                        None,
                                        false,
                                    );
                                    if act.secondary {
                                        ctx_at = Some((
                                            usize::MAX,
                                            ui.input(|i| {
                                                i.pointer.latest_pos().unwrap_or_default()
                                            }),
                                        ));
                                    }
                                    if let Some(shift) = act.solo_shift {
                                        solo_at = Some((usize::MAX, shift));
                                    }
                                    if let Some((target, shift)) = solo_at {
                                        self.apply_mixer_solo(target, shift);
                                    }
                                    if let Some(ti) = fx_at {
                                        self.current_track = ti;
                                        self.show_plugin_chooser = true;
                                    }
                                    if let Some((ti, pos)) = ctx_at {
                                        self.ctx_menu = Some((CtxKind::Mixer, pos, ti, 0));
                                    }
                                });
                            });
                    },
                );
            }
        });
    }
}

impl AlkaliApp {
    fn explorer_ui(&mut self, ui: &mut egui::Ui) {
        // Reference Explorer (12-explorer.png): 23px sunken path combo
        // with icon buttons at right, 180px folder tree + file list in
        // sunken white panes, 16px rows, info line underneath. No
        // extra buttons or helper text.
        let avail = ui.available_size();
        let pal = gui_theme::palette();
        let ink = pal.text;
        let pane_fill = pal.sunken;
        let sel_fill = pal.selection;
        let (rect, _) = ui.allocate_exact_size(avail, egui::Sense::hover());
        if ui.input(|i| i.pointer.any_pressed()) {
            if let Some(pos) = ui.input(|i| i.pointer.latest_pos()) {
                self.explorer_focused = rect.contains(pos);
            }
        }
        let painter = ui.painter_at(rect);
        // --- Path combo row (y 0..23) ---
        let btn_w = 22.0;
        let combo_w = (avail.x - 16.0 - 7.0 * (btn_w + 2.0)).max(60.0);
        let combo = egui::Rect::from_min_size(
            egui::pos2(rect.left() + 16.0, rect.top()),
            egui::vec2(combo_w, 20.0),
        );
        sunken(&painter, combo, pane_fill);
        let folder_name = std::path::Path::new(&self.explorer_dir)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| self.explorer_dir.clone());
        // Yellow folder icon in the combo.
        let fi = egui::Rect::from_min_size(
            egui::pos2(combo.left() + 4.0, combo.top() + 6.0),
            egui::vec2(14.0, 11.0),
        );
        painter.rect_filled(
            egui::Rect::from_min_size(fi.left_top(), egui::vec2(6.0, 3.0)),
            0.0,
            egui::Color32::from_rgb(245, 178, 3),
        );
        painter.rect_filled(
            egui::Rect::from_min_max(egui::pos2(fi.left(), fi.top() + 2.0), fi.right_bottom()),
            0.0,
            egui::Color32::from_rgb(255, 202, 40),
        );
        painter.rect_stroke(
            fi,
            0.0,
            egui::Stroke::new(0.5_f32, egui::Color32::from_rgb(160, 110, 0)),
            egui::StrokeKind::Inside,
        );
        painter.text(
            egui::pos2(combo.left() + 22.0, combo.top() + 4.0),
            egui::Align2::LEFT_TOP,
            &folder_name,
            egui::FontId::proportional(11.0),
            ink,
        );
        // Combo dropdown arrow (right end, raised button look).
        let dd = egui::Rect::from_min_size(
            egui::pos2(combo.right() - 17.0, combo.top() + 2.0),
            egui::vec2(15.0, 19.0),
        );
        let dd_resp = ui.interact(dd, ui.id().with("explorer-combo"), egui::Sense::click());
        let dd_ind = gui_theme::is_indented(&dd_resp, true, false);
        painter.rect_filled(
            dd,
            0.0,
            gui_theme::button_face(true, dd_resp.hovered(), dd_ind),
        );
        gui_theme::paint_bevel(&painter, dd, dd_ind);
        painter.text(
            dd.center()
                + gui_theme::pressed_offset(true, dd_resp.is_pointer_button_down_on(), false),
            egui::Align2::CENTER_CENTER,
            ph::CARET_DOWN,
            egui::FontId::proportional(9.0),
            ink,
        );
        if dd_resp.clicked() {
            if let Some(dir) = rfd::FileDialog::new()
                .set_directory(&self.explorer_dir)
                .pick_folder()
            {
                self.explorer_dir = dir.to_string_lossy().into_owned();
            }
        }
        dd_resp.on_hover_text(&self.explorer_dir);
        // Close (x) at far left of the dock header, as captured.
        let close_rect = egui::Rect::from_min_size(rect.left_top(), egui::vec2(14.0, 14.0));
        let close_resp = ui
            .interact(
                close_rect,
                ui.id().with("explorer-close"),
                egui::Sense::click(),
            )
            .on_hover_text("Hide Explorer (Alt+1)");
        if gui_theme::is_indented(&close_resp, true, false) {
            painter.rect_filled(close_rect, 0.0, gui_theme::palette().pressed);
            gui_theme::paint_bevel(&painter, close_rect, true);
        }
        painter.text(
            close_rect.center()
                + gui_theme::pressed_offset(true, close_resp.is_pointer_button_down_on(), false),
            egui::Align2::CENTER_CENTER,
            "\u{00d7}",
            egui::FontId::proportional(11.0),
            ink,
        );
        if close_resp.clicked() {
            self.show_explorer = false;
        }
        // Icon buttons right of combo: Up, Browse, (greyed), Start
        // Preview, Stop Preview, Auto Preview, View.
        let mut bx = combo.right() + 6.0;
        let mut icon_btn = |ui: &mut egui::Ui,
                            glyph: &str,
                            tip: &str,
                            selected: bool,
                            enabled: bool,
                            col: egui::Color32|
         -> bool {
            let r = egui::Rect::from_min_size(
                egui::pos2(bx, rect.top() + 1.0),
                egui::vec2(btn_w, 21.0),
            );
            bx += btn_w + 2.0;
            let resp = ui
                .interact(r, ui.id().with(("explorer-btn", tip)), egui::Sense::click())
                .on_hover_text(tip);
            // Indents while held; toggles (auto-preview, view,
            // favourite) stay indented while active.
            let indented = gui_theme::is_indented(&resp, enabled, selected);
            if indented || (enabled && resp.hovered()) {
                painter.rect_filled(
                    r,
                    0.0,
                    gui_theme::button_face(enabled, resp.hovered(), indented),
                );
                gui_theme::paint_bevel(&painter, r, indented);
            }
            painter.text(
                r.center()
                    + gui_theme::pressed_offset(
                        enabled,
                        resp.is_pointer_button_down_on(),
                        selected,
                    ),
                egui::Align2::CENTER_CENTER,
                glyph,
                egui::FontId::proportional(14.0),
                if enabled {
                    col
                } else {
                    gui_theme::remap(egui::Color32::from_gray(170))
                },
            );
            resp.clicked() && enabled
        };
        if icon_btn(
            ui,
            ph::ARROW_BEND_UP_LEFT,
            "Up one folder",
            false,
            true,
            ink,
        ) {
            if let Some(parent) = std::path::Path::new(&self.explorer_dir).parent() {
                self.explorer_dir = parent.to_string_lossy().into_owned();
            }
        }
        if icon_btn(ui, ph::FOLDER_OPEN, "Browse...", false, true, ink) {
            if let Some(dir) = rfd::FileDialog::new()
                .set_directory(&self.explorer_dir)
                .pick_folder()
            {
                self.explorer_dir = dir.to_string_lossy().into_owned();
            }
        }
        let is_fav = self.explorer_favorites.contains(&self.explorer_dir);
        if icon_btn(
            ui,
            ph::STAR,
            if is_fav {
                "Remove Folder from My Favorites"
            } else {
                "Add Folder to My Favorites"
            },
            is_fav,
            true,
            ink,
        ) {
            if is_fav {
                self.explorer_favorites.retain(|f| f != &self.explorer_dir);
                self.status = "Removed from My Favorites".into();
            } else {
                self.explorer_favorites.push(self.explorer_dir.clone());
                self.status = format!("Added {} to My Favorites", self.explorer_dir);
            }
            self.ext.favorites = self.explorer_favorites.clone();
            self.ext.persist();
        }
        if icon_btn(
            ui,
            ph::PLAY,
            "Start Preview",
            false,
            self.explorer_selected.is_some(),
            egui::Color32::from_rgb(0, 160, 60),
        ) {
            if let Some(path) = self.explorer_selected.clone() {
                self.preview_media(&path);
            }
        }
        if icon_btn(
            ui,
            ph::STOP,
            "Stop Preview",
            false,
            self.preview_playing(),
            ink,
        ) {
            self.stop_preview();
            self.status = "Preview stopped".into();
        }
        if icon_btn(
            ui,
            ph::CURSOR_CLICK,
            "Auto Preview",
            self.explorer_auto_preview,
            true,
            ink,
        ) {
            self.explorer_auto_preview = !self.explorer_auto_preview;
        }
        if icon_btn(
            ui,
            ph::SQUARES_FOUR,
            "View: toggle details",
            self.explorer_view_details,
            true,
            ink,
        ) {
            self.explorer_view_details = !self.explorer_view_details;
            self.status = if self.explorer_view_details {
                "Explorer view: details (name, type, size)".into()
            } else {
                "Explorer view: list".into()
            };
        }
        // --- Panes ---
        let panes_top = rect.top() + 28.0;
        let info_h = 12.0;
        let panes_h = (avail.y - 28.0 - info_h - 2.0).max(30.0);
        // Draggable tree|file splitter; both panes reflow.
        let (tree_w, file_w) =
            gui_layout::explorer_split(avail.x, self.ext.layout.explorer_tree_width);
        let tree_rect = egui::Rect::from_min_size(
            egui::pos2(rect.left() + 16.0, panes_top),
            egui::vec2(tree_w, panes_h),
        );
        let file_rect = egui::Rect::from_min_size(
            egui::pos2(tree_rect.right() + gui_layout::SPLITTER_W, panes_top),
            egui::vec2(file_w, panes_h),
        );
        sunken(&painter, tree_rect, pane_fill);
        sunken(&painter, file_rect, pane_fill);
        {
            let split_rect = egui::Rect::from_min_size(
                egui::pos2(tree_rect.right(), panes_top),
                egui::vec2(gui_layout::SPLITTER_W, panes_h),
            );
            let ev =
                gui_layout::vertical_splitter(ui, split_rect, ui.id().with("explorer-splitter"));
            if ev.double_clicked {
                self.ext.layout.explorer_tree_width = gui_layout::EXPLORER_TREE_DEFAULT_W;
            } else if ev.drag_delta_x != 0.0 {
                self.ext.layout.explorer_tree_width =
                    gui_layout::clamp_tree_width(tree_w + ev.drag_delta_x, avail.x);
            }
            if ev.finished {
                self.ext.persist();
            }
        }
        let row_h = 17.0;
        // Folder tree: roots with +/- boxes and dotted connectors;
        // the current folder's subfolders nest under it.
        let roots = gui_parity::explorer_roots();
        // Cached listing (dir + mtime key): rescanning/sorting
        // twice per frame froze huge folders; mtime still picks
        // up additions/deletions while browsing.
        let dir_mtime = std::fs::metadata(&self.explorer_dir)
            .and_then(|m| m.modified())
            .ok();
        let cache_hit = self
            .explorer_cache
            .as_ref()
            .is_some_and(|(d, m, ..)| d == &self.explorer_dir && *m == dir_mtime);
        if !cache_hit {
            let (readable, dirs, entries, hidden_non_utf8) = explorer_listing(&self.explorer_dir);
            self.explorer_cache = Some((
                self.explorer_dir.clone(),
                dir_mtime,
                readable,
                std::rc::Rc::new(dirs),
                std::rc::Rc::new(entries),
                hidden_non_utf8,
            ));
        }
        let (explorer_readable, dirs, entries, hidden_non_utf8) = self
            .explorer_cache
            .as_ref()
            .map(|(_, _, readable, dirs, entries, hidden)| {
                (*readable, dirs.clone(), entries.clone(), *hidden)
            })
            .unwrap_or((false, Default::default(), Default::default(), 0));
        // File-pane rows: media entries plus, when present, one
        // display-only placeholder row for hidden non-UTF-8 items.
        let file_rows = entries.len() + usize::from(hidden_non_utf8 > 0);
        // (depth, label, path, has_children, expanded, icon glyph, icon colour)
        let mut tree_rows: Vec<(
            usize,
            String,
            String,
            bool,
            bool,
            &'static str,
            egui::Color32,
        )> = Vec::new();
        let mut root_expanded = false;
        for (label, path) in &roots {
            let p = path.to_string_lossy().into_owned();
            let matches = self.explorer_dir == p
                || std::path::Path::new(&self.explorer_dir).starts_with(path);
            let is_current_root = matches && !root_expanded;
            if is_current_root {
                root_expanded = true;
            }
            tree_rows.push((
                0,
                label.clone(),
                p.clone(),
                true,
                is_current_root,
                match label.as_str() {
                    "Desktop" => ph::DESKTOP,
                    "This PC" => ph::MONITOR,
                    "My Documents" => ph::FILE_TEXT,
                    "Network" => ph::GLOBE_HEMISPHERE_WEST,
                    _ => ph::STAR,
                },
                egui::Color32::from_rgb(70, 110, 160),
            ));
            if is_current_root && self.explorer_dir != p {
                tree_rows.push((
                    1,
                    folder_name.clone(),
                    self.explorer_dir.clone(),
                    !dirs.is_empty(),
                    true,
                    ph::FOLDER,
                    egui::Color32::from_rgb(245, 178, 3),
                ));
            }
            if is_current_root {
                for dir in dirs.iter() {
                    let name = std::path::Path::new(dir)
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    tree_rows.push((
                        if self.explorer_dir == p { 1 } else { 2 },
                        name,
                        dir.clone(),
                        true,
                        false,
                        ph::FOLDER,
                        egui::Color32::from_rgb(245, 178, 3),
                    ));
                }
            }
        }
        for fav in self.explorer_favorites.clone() {
            let name = std::path::Path::new(&fav)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| fav.clone());
            tree_rows.push((
                1,
                name,
                fav,
                false,
                false,
                ph::FOLDER,
                egui::Color32::from_rgb(245, 178, 3),
            ));
        }
        // Scroll panes with the wheel (rows beyond the pane stay reachable).
        let scroll_delta = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll_delta != 0.0 {
            if let Some(pos) = ui.input(|i| i.pointer.latest_pos()) {
                if tree_rect.contains(pos) {
                    let max = (tree_rows.len() as f32 * row_h - tree_rect.height()).max(0.0);
                    self.explorer_tree_scroll =
                        (self.explorer_tree_scroll - scroll_delta).clamp(0.0, max);
                }
            }
        }
        // Clamp every frame, not only on wheel: deleting files
        // while scrolled down left a blank, stuck pane.
        if !self.explorer_tree_scroll.is_finite() {
            self.explorer_tree_scroll = 0.0;
        }
        let tree_max = (tree_rows.len() as f32 * row_h - tree_rect.height()).max(0.0);
        self.explorer_tree_scroll = self.explorer_tree_scroll.clamp(0.0, tree_max);
        if !self.explorer_file_scroll.is_finite() {
            self.explorer_file_scroll = 0.0;
        }
        let file_max = (file_rows as f32 * row_h - file_rect.height()).max(0.0);
        self.explorer_file_scroll = self.explorer_file_scroll.clamp(0.0, file_max);
        let mut tree_selected_seen = false;
        let tree_painter = painter.with_clip_rect(tree_rect.shrink(2.0));
        for (i, (depth, label, path, has_children, expanded, glyph, col)) in
            tree_rows.iter().enumerate()
        {
            let y = tree_rect.top() + 3.0 + i as f32 * row_h - self.explorer_tree_scroll;
            if y + row_h < tree_rect.top() || y > tree_rect.bottom() - 2.0 {
                continue;
            }
            let indent = 20.0 + *depth as f32 * 18.0;
            // Dotted connector lines.
            if *depth > 0 {
                let cx = tree_rect.left() + indent - 9.0;
                let mut yy = y - row_h / 2.0;
                while yy < y + row_h / 2.0 {
                    tree_painter.rect_filled(
                        egui::Rect::from_min_size(egui::pos2(cx, yy), egui::vec2(1.0, 1.0)),
                        0.0,
                        gui_theme::remap(egui::Color32::from_gray(160)),
                    );
                    yy += 2.0;
                }
                let mut xx = cx;
                while xx < tree_rect.left() + indent + 2.0 {
                    tree_painter.rect_filled(
                        egui::Rect::from_min_size(
                            egui::pos2(xx, y + row_h / 2.0),
                            egui::vec2(1.0, 1.0),
                        ),
                        0.0,
                        gui_theme::remap(egui::Color32::from_gray(160)),
                    );
                    xx += 2.0;
                }
            }
            if *has_children {
                let bxr = egui::Rect::from_min_size(
                    egui::pos2(tree_rect.left() + indent - 13.0, y + 3.5),
                    egui::vec2(9.0, 9.0),
                );
                tree_painter.rect_filled(bxr, 0.0, pal.sunken);
                tree_painter.rect_stroke(
                    bxr,
                    0.0,
                    egui::Stroke::new(1.0_f32, gui_theme::remap(egui::Color32::from_gray(140))),
                    egui::StrokeKind::Inside,
                );
                tree_painter.text(
                    bxr.center(),
                    egui::Align2::CENTER_CENTER,
                    if *expanded { "\u{2212}" } else { "+" },
                    egui::FontId::proportional(8.0),
                    ink,
                );
            }
            tree_painter.text(
                egui::pos2(tree_rect.left() + indent + 7.0, y + 8.0),
                egui::Align2::CENTER_CENTER,
                *glyph,
                egui::FontId::proportional(13.0),
                *col,
            );
            let selected = &self.explorer_dir == path && !tree_selected_seen;
            if selected {
                tree_selected_seen = true;
            }
            let label_w = tree_painter
                .layout_no_wrap(label.clone(), egui::FontId::proportional(11.0), ink)
                .size()
                .x;
            if selected {
                tree_painter.rect_filled(
                    egui::Rect::from_min_size(
                        egui::pos2(tree_rect.left() + indent + 15.0, y),
                        egui::vec2(label_w + 4.0, row_h),
                    ),
                    0.0,
                    sel_fill,
                );
            }
            tree_painter.text(
                egui::pos2(tree_rect.left() + indent + 17.0, y + 2.0),
                egui::Align2::LEFT_TOP,
                label,
                egui::FontId::proportional(11.0),
                if selected { pal.selection_text } else { ink },
            );
            let row_rect = egui::Rect::from_min_size(
                egui::pos2(tree_rect.left() + 2.0, y),
                egui::vec2(tree_rect.width() - 4.0, row_h),
            );
            if ui
                .interact(
                    row_rect,
                    ui.id().with(("tree-row", i)),
                    egui::Sense::click(),
                )
                .clicked()
            {
                self.explorer_dir = path.clone();
            }
        }
        // File list: media in current folder (folders shown when the
        // folder has no media, as in the Desktop capture).
        // Entries come from the cached listing above.
        if scroll_delta != 0.0 {
            if let Some(pos) = ui.input(|i| i.pointer.latest_pos()) {
                if file_rect.contains(pos) {
                    let max = (file_rows as f32 * row_h - file_rect.height()).max(0.0);
                    self.explorer_file_scroll =
                        (self.explorer_file_scroll - scroll_delta).clamp(0.0, max);
                }
            }
        }
        let show_folders = entries.is_empty() && hidden_non_utf8 == 0;
        let file_painter = painter.with_clip_rect(file_rect.shrink(2.0));
        if show_folders {
            for (i, (label, path)) in roots.iter().enumerate() {
                let y = file_rect.top() + 3.0 + i as f32 * row_h;
                if y + row_h > file_rect.bottom() - 2.0 {
                    break;
                }
                file_painter.text(
                    egui::pos2(file_rect.left() + 11.0, y + 8.0),
                    egui::Align2::CENTER_CENTER,
                    match label.as_str() {
                        "This PC" => ph::MONITOR,
                        "My Documents" => ph::FILE_TEXT,
                        "Network" => ph::GLOBE_HEMISPHERE_WEST,
                        "My Favorites" => ph::STAR,
                        _ => ph::DESKTOP,
                    },
                    egui::FontId::proportional(13.0),
                    egui::Color32::from_rgb(70, 110, 160),
                );
                file_painter.text(
                    egui::pos2(file_rect.left() + 21.0, y + 2.0),
                    egui::Align2::LEFT_TOP,
                    label,
                    egui::FontId::proportional(11.0),
                    ink,
                );
                let row_rect = egui::Rect::from_min_size(
                    egui::pos2(file_rect.left() + 2.0, y),
                    egui::vec2(file_rect.width() - 4.0, row_h),
                );
                let resp = ui.interact(
                    row_rect,
                    ui.id().with(("file-root", i)),
                    egui::Sense::click(),
                );
                if resp.double_clicked() || resp.clicked() {
                    self.explorer_dir = path.to_string_lossy().into_owned();
                }
            }
        }
        for (i, path) in entries.iter().enumerate() {
            let y = file_rect.top() + 3.0 + i as f32 * row_h - self.explorer_file_scroll;
            if y + row_h < file_rect.top() || y > file_rect.bottom() - 2.0 {
                continue;
            }
            let name = std::path::Path::new(path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone());
            let stem = if self.explorer_view_details {
                let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
                format!("{name}  ({} KB)", size / 1024)
            } else {
                name.clone()
            };
            let lower = path.to_lowercase();
            let is_midi = lower.ends_with(".mid") || lower.ends_with(".midi");
            let is_legacy = alkali_project::is_legacy_project_path(path);
            let selected = self.explorer_selected.as_deref() == Some(path.as_str())
                || self.explorer_multi.contains(path);
            // Small type icon: loop disc / MIDI keyboard.
            file_painter.text(
                egui::pos2(file_rect.left() + 11.0, y + 8.0),
                egui::Align2::CENTER_CENTER,
                if is_legacy {
                    ph::FILE
                } else if is_midi {
                    ph::PIANO_KEYS
                } else {
                    ph::RECORD
                },
                egui::FontId::proportional(12.0),
                if is_legacy {
                    egui::Color32::from_rgb(90, 70, 150)
                } else if is_midi {
                    egui::Color32::from_rgb(60, 100, 170)
                } else {
                    egui::Color32::from_rgb(150, 60, 60)
                },
            );
            let label_w = file_painter
                .layout_no_wrap(stem.clone(), egui::FontId::proportional(11.0), ink)
                .size()
                .x;
            if selected {
                file_painter.rect_filled(
                    egui::Rect::from_min_size(
                        egui::pos2(file_rect.left() + 19.0, y),
                        egui::vec2(label_w + 4.0, row_h),
                    ),
                    0.0,
                    sel_fill,
                );
            }
            file_painter.text(
                egui::pos2(file_rect.left() + 21.0, y + 2.0),
                egui::Align2::LEFT_TOP,
                &stem,
                egui::FontId::proportional(11.0),
                if selected { pal.selection_text } else { ink },
            );
            let row_rect = egui::Rect::from_min_size(
                egui::pos2(file_rect.left() + 2.0, y),
                egui::vec2(file_rect.width() - 4.0, row_h),
            );
            let resp = ui.interact(
                row_rect,
                ui.id().with(("file-row", i)),
                egui::Sense::click_and_drag(),
            );
            resp.dnd_set_drag_payload(path.clone());
            if resp.hovered() {
                self.explorer_hover = Some(path.clone());
                if ui.input(|inp| inp.pointer.button_pressed(egui::PointerButton::Secondary)) {
                    if let Some(pos) = ui.input(|inp| inp.pointer.latest_pos()) {
                        self.explorer_right_drag = Some((path.clone(), pos));
                        self.explorer_selected = Some(path.clone());
                    }
                }
            }
            if resp.secondary_clicked() {
                self.explorer_selected = Some(path.clone());
                if let Some(pos) = resp.interact_pointer_pos() {
                    self.ctx_menu = Some((CtxKind::Explorer, pos, 0, 0));
                }
            }
            if resp.clicked() {
                let mods = ui.input(|inp| inp.modifiers);
                if mods.ctrl || mods.command {
                    if self.explorer_multi.contains(path) {
                        self.explorer_multi.retain(|p| p != path);
                    } else {
                        self.explorer_multi.push(path.clone());
                    }
                    self.explorer_selected = Some(path.clone());
                    if self.explorer_auto_preview {
                        let paths = self.explorer_multi.clone();
                        self.preview_media_multi(&paths);
                    }
                } else if mods.shift {
                    let anchor = self
                        .explorer_selected
                        .as_ref()
                        .and_then(|sel| entries.iter().position(|e| e == sel))
                        .unwrap_or(0);
                    let here = entries.iter().position(|e| e == path).unwrap_or(anchor);
                    let (lo, hi) = (anchor.min(here), anchor.max(here));
                    self.explorer_multi = entries[lo..=hi].to_vec();
                    self.explorer_selected = Some(path.clone());
                    if self.explorer_auto_preview {
                        let paths = self.explorer_multi.clone();
                        self.preview_media_multi(&paths);
                    }
                } else {
                    self.explorer_multi = vec![path.clone()];
                    self.explorer_selected = Some(path.clone());
                    if self.explorer_auto_preview {
                        self.preview_media(path);
                    }
                }
            }
            if resp.double_clicked() {
                self.explorer_selected = Some(path.clone());
                self.add_media_track(path);
            }
        }
        if hidden_non_utf8 > 0 {
            // Display-only placeholder: painted text with no
            // interact/drag payload and no path behind it, so it
            // cannot be selected or acted on as a different file.
            let y =
                file_rect.top() + 3.0 + entries.len() as f32 * row_h - self.explorer_file_scroll;
            if y + row_h >= file_rect.top() && y <= file_rect.bottom() - 2.0 {
                file_painter.text(
                    egui::pos2(file_rect.left() + 21.0, y + 2.0),
                    egui::Align2::LEFT_TOP,
                    format!(
                        "{hidden_non_utf8} item(s) with non-UTF-8 names hidden (rename to use)"
                    ),
                    egui::FontId::proportional(11.0),
                    pal.weak_text,
                );
            }
        }
        // Scrollbar thumbs.
        for (pane, scroll, total_rows) in [
            (tree_rect, self.explorer_tree_scroll, tree_rows.len()),
            (file_rect, self.explorer_file_scroll, file_rows),
        ] {
            let content_h = total_rows as f32 * row_h;
            if content_h > pane.height() {
                let thumb_h = (pane.height() * pane.height() / content_h).max(24.0);
                let frac = scroll / (content_h - pane.height()).max(1.0);
                let thumb_y = pane.top() + frac * (pane.height() - thumb_h);
                painter.rect_filled(
                    egui::Rect::from_min_size(
                        egui::pos2(pane.right() - 8.0, thumb_y),
                        egui::vec2(6.0, thumb_h),
                    ),
                    0.0,
                    gui_theme::remap(egui::Color32::from_gray(170)),
                );
            }
        }
        // Info line under the file pane.
        let info_path = self
            .explorer_hover
            .clone()
            .filter(|h| Some(h) != self.explorer_selected.as_ref())
            .or_else(|| self.explorer_selected.clone());
        if !explorer_readable {
            painter.text(
                egui::pos2(file_rect.left(), file_rect.bottom() + 3.0),
                egui::Align2::LEFT_TOP,
                "Folder cannot be read (missing or no permission)",
                egui::FontId::proportional(11.0),
                ink,
            );
        } else if let Some(path) = info_path {
            // Cached by (path, mtime, len): decoding the selected
            // file / parsing the legacy project every frame froze
            // the UI on large files.
            let key = std::fs::metadata(&path)
                .ok()
                .and_then(|m| m.modified().ok().map(|mtime| (mtime, m.len())));
            let cached = self
                .explorer_info_cache
                .as_ref()
                .filter(|(p, k, _)| p == &path && *k == key)
                .map(|(_, _, text)| text.clone());
            let info = if let Some(text) = cached {
                text
            } else {
                let text = if alkali_project::is_legacy_project_path(&path) {
                    match read_regular_capped(std::path::Path::new(&path), 256 * 1024 * 1024)
                        .and_then(|b| alkali_project::parse_legacy_project(&b))
                    {
                        Some(proj) => format!(
                            "Legacy project: {:.1} BPM, {}/{}, {} tracks (double-click to open)",
                            proj.tempo_bpm,
                            proj.time_sig_num,
                            proj.time_sig_den,
                            proj.tracks.len()
                        ),
                        None => "Legacy project (double-click to open)".to_string(),
                    }
                } else if is_video_path(&path) {
                    "Video".to_string()
                } else if let Some(wav) = load_source(&path) {
                    describe(&wav)
                } else {
                    String::new()
                };
                self.explorer_info_cache = Some((path.clone(), key, text.clone()));
                text
            };
            if !info.is_empty() {
                painter.text(
                    egui::pos2(file_rect.left(), file_rect.bottom() + 3.0),
                    egui::Align2::LEFT_TOP,
                    info,
                    egui::FontId::proportional(11.0),
                    ink,
                );
            }
        }
        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
        let ctrl = ui.input(|i| i.modifiers.ctrl || i.modifiers.command);
        if enter
            && self.explorer_focused
            && !self.modal_open()
            && !ui.ctx().egui_wants_keyboard_input()
        {
            if ctrl {
                if let Some(path) = self.explorer_selected.clone() {
                    self.add_media_track(&path);
                }
            } else if !self.explorer_multi.is_empty() {
                for path in self.explorer_multi.clone() {
                    self.add_media_track(&path);
                }
            } else if let Some(path) = self.explorer_selected.clone() {
                self.add_media_track(&path);
            }
        }
    }
}

impl AlkaliApp {
    fn tools_dump_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
                ui.heading("Alkali");
                let beat = self.player.as_ref().map(|p| {
                    p.position_frames() as f64 / (SR as f64 * 60.0 / self.bpm)
                }).unwrap_or(0.0);
                let secs = beat * 60.0 / self.bpm;
                ui.monospace(format!("{:02}:{:02}:{:02}.{:03}",
                    (secs / 3600.0) as u32, ((secs / 60.0) % 60.0) as u32,
                    (secs % 60.0) as u32, ((secs.fract()) * 1000.0) as u32));
                ui.monospace(format!("{}.{}.{:03}",
                    (beat / 4.0) as u32 + 1, (beat % 4.0) as u32 + 1,
                    ((beat.fract()) * 1000.0) as u32));
                ui.separator();
                ui.label("Tempo");
                ui.add(egui::Slider::new(&mut self.bpm, 60.0..=180.0).suffix(" BPM"));
                ui.label("Key");
                egui::ComboBox::from_id_salt("key-root")
                    .selected_text(self.key_label())
                    .show_ui(ui, |ui| {
                        for r in 0..12i32 {
                            let names = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
                            ui.selectable_value(&mut self.key_root, r, names[r as usize]);
                        }
                    });
                ui.checkbox(&mut self.key_major, "Major");
                ui.add(egui::Slider::new(&mut self.key_shift, -6.0..=6.0).step_by(1.0).suffix(" st"));
                ui.separator();
                ui.selectable_value(&mut self.tool, Tool::Paint, "Paint");
                ui.selectable_value(&mut self.tool, Tool::Erase, "Erase");
                ui.selectable_value(&mut self.tool, Tool::Select, "Select");
                ui.separator();
                if ui.button(if self.player.is_some() { "Stop" } else { "Play" }).clicked() {
                    self.toggle_play();
                }
                ui.label("Meter");
                egui::ComboBox::from_id_salt("meter")
                    .selected_text(format!("{}/{}", self.time_sig_num, self.time_sig_den))
                    .show_ui(ui, |ui| {
                        for n in 1u32..=99 {
                            ui.selectable_value(&mut self.time_sig_num, n, format!("{n}/{}", self.time_sig_den));
                        }
                    });
                egui::ComboBox::from_id_salt("meter-den")
                    .selected_text(format!("1/{}", self.time_sig_den))
                    .show_ui(ui, |ui| {
                        for d in [1u32, 2, 4, 8, 16, 32] {
                            ui.selectable_value(&mut self.time_sig_den, d, format!("1/{d}"));
                        }
                    });
                ui.add(egui::DragValue::new(&mut self.end_beat).range(1.0..=2048.0).suffix(" beats"));
                ui.toggle_value(&mut self.loop_enabled, "Loop");
                ui.toggle_value(&mut self.metronome, format!("{} Click", ph::METRONOME));
                ui.toggle_value(&mut self.show_timecode, "TC");
                ui.toggle_value(&mut self.punch_enabled, "Punch");
                if ui
                    .button(format!("Theme: {}", self.theme_mode.as_str()))
                    .on_hover_text("Cycle Light / Dark / Auto (persisted)")
                    .clicked()
                {
                    let next = match self.theme_mode {
                        gui_theme::ThemeMode::Light => gui_theme::ThemeMode::Dark,
                        gui_theme::ThemeMode::Dark => gui_theme::ThemeMode::Auto,
                        gui_theme::ThemeMode::Auto => gui_theme::ThemeMode::Light,
                    };
                    self.set_theme_mode_persisted(next);
                    self.status = format!("Theme: {}", next.as_str());
                }
                if ui.button("Render WAV").clicked() {
                    self.render();
                }
                if ui.button("Render WAV 24-bit").clicked() {
                    let mix = self.render_mix();
                    let bytes = write_wav24(&mix, SR, 2);
                    let _ = std::fs::write("alkali-render-24.wav", &bytes);
                    self.status = format!("Rendered alkali-render-24.wav ({} KB, 24-bit)", bytes.len() / 1024);
                }
                if ui.button("FLAC").clicked() {
                    let mix = self.render_mix();
                    match alkali_audiofile::write_flac(&mix, SR) {
                        Ok(bytes) => {
                            let _ = std::fs::write("alkali-render.flac", &bytes);
                            self.status = format!("Rendered alkali-render.flac ({} KB)", bytes.len() / 1024);
                        }
                        Err(e) => self.status = format!("FLAC render failed: {e}"),
                    }
                }
                if ui.button("MP3").clicked() {
                    let mix = self.render_mix();
                    match alkali_audiofile::write_mp3(&mix, SR, 320) {
                        Ok(bytes) => {
                            let _ = std::fs::write("alkali-render.mp3", &bytes);
                            self.status = format!("Rendered alkali-render.mp3 ({} KB)", bytes.len() / 1024);
                        }
                        Err(e) => self.status = format!("MP3 render failed: {e}"),
                    }
                }
                ui.label("Video");
                ui.add(egui::TextEdit::singleline(&mut self.video_path).desired_width(140.0));
                if ui.button("Render with video").clicked() {
                    let mix = self.render_mix();
                    let wav = Wav { sample_rate: SR, channels: 2, samples: mix, loop_meta: None };
                    let _ = std::fs::write("/tmp/alkali-mix.wav", write_wav(&wav));
                    let status = std::process::Command::new("ffmpeg")
                        .args(["-y", "-i", &self.video_path, "-i", "/tmp/alkali-mix.wav",
                               "-map", "0:v", "-map", "1:a", "-c:v", "copy", "-c:a", "aac",
                               "-shortest", "alkali-render.mp4"])
                        .output();
                    self.status = match status {
                        Ok(o) if o.status.success() => "Rendered alkali-render.mp4".into(),
                        Ok(o) => format!("ffmpeg: {}", String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("failed")),
                        Err(e) => format!("ffmpeg unavailable: {e}"),
                    };
                }
                if ui.button("Video thumb").clicked() {
                    let status = std::process::Command::new("ffmpeg")
                        .args(["-y", "-i", &self.video_path, "-frames:v", "1",
                               "-vf", "scale=320:-1", "alkali-video-thumb.png"])
                        .output();
                    self.status = match status {
                        Ok(o) if o.status.success() => "Wrote alkali-video-thumb.png".into(),
                        _ => "Thumbnail failed (check Video path/ffmpeg)".into(),
                    };
                }
                if ui.button("Disc image").clicked() {
                    // Red Book: 44.1kHz 16-bit stereo raw + cue sheet.
                    let mix = self.render_mix();
                    let mut raw = Vec::with_capacity(mix.len() * 2);
                    for s in &mix {
                        raw.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
                    }
                    let _ = std::fs::write("alkali-disc.bin", &raw);
                    let cue = "FILE \"alkali-disc.bin\" BINARY\n  TRACK 01 AUDIO\n    INDEX 01 00:00:00\n";
                    let _ = std::fs::write("alkali-disc.cue", cue);
                    self.status = "Wrote alkali-disc.cue/.bin (burn with any disc tool)".into();
                }
                for (i, gain) in self.vca_gains.iter_mut().enumerate() {
                    ui.label(format!("VCA{}", i + 1));
                    ui.add(egui::Slider::new(gain, 0.0..=1.5).show_value(false));
                }
                if ui.button("RF64").clicked() {
                    let mix = self.render_mix();
                    let bytes = alkali_audiofile::write_rf64(&mix, SR);
                    let _ = std::fs::write("alkali-render-rf64.wav", &bytes);
                    self.status = "Rendered RF64 WAV".into();
                }
                if ui.button("BWF").clicked() {
                    let mix = self.render_mix();
                    let bytes = alkali_audiofile::write_bwf(&mix, SR, "Alkali render");
                    let _ = std::fs::write("alkali-render-bwf.wav", &bytes);
                    self.status = "Rendered Broadcast WAV with bext chunk".into();
                }
                if ui.button("AIFF").clicked() {
                    let mix = self.render_mix();
                    let bytes = alkali_audiofile::write_aiff(&mix, SR, 2);
                    let _ = std::fs::write("alkali-render.aiff", &bytes);
                    self.status = format!("Rendered AIFF — peak {:.1} dBFS, loudness ~{:.1} LUFS",
                        alkali_audiofile::peak_dbfs(&mix),
                        alkali_audiofile::loudness_lufs_approx(&mix));
                }
                if ui.button("Opus").clicked() {
                    let mix = self.render_mix();
                    match alkali_audiofile::write_opus(&mix, SR) {
                        Ok(bytes) => {
                            let _ = std::fs::write("alkali-render.opus", &bytes);
                            self.status = format!("Rendered alkali-render.opus ({} KB)", bytes.len() / 1024);
                        }
                        Err(e) => self.status = format!("Opus render failed: {e}"),
                    }
                }
                if ui.button("5.1 WAV").clicked() {
                    let mix = self.render_surround();
                    let bytes = alkali_audiofile::write_wav_multichannel(&mix, 6, SR);
                    let _ = std::fs::write("alkali-render-51.wav", &bytes);
                    self.status = format!("Rendered alkali-render-51.wav ({} KB, L R C LFE Ls Rs)", bytes.len() / 1024);
                }

                if ui.button("Stems").clicked() {
                    let (_mix, stems) = self.render_mix_stems();
                    let _ = std::fs::create_dir_all("alkali-stems");
                    for (i, (_x, _y, stem, _env, _, _, _, _, _)) in stems.iter().enumerate() {
                        let name = self.tracks.get(i).map(|tr| tr.name.as_str()).unwrap_or("");
                        let wav = Wav { sample_rate: SR, channels: 2, samples: stem.clone(), loop_meta: None };
                        let _ = std::fs::write(format!("alkali-stems/{}", safe_stem_filename(i, name)), write_wav(&wav));
                    }
                    self.status = format!("Wrote {} stems to alkali-stems/", stems.len());
                }
                if ui.button("MIDI out").clicked() {
                    let bytes = export_midi(&self.tracks, self.bpm);
                    let _ = std::fs::write("alkali-render.mid", &bytes);
                    self.status = format!("Wrote alkali-render.mid ({} bytes)", bytes.len());
                }
                if ui.button("MusicXML").clicked() {
                    let xml = tracks_to_musicxml(&self.tracks, self.bpm);
                    let _ = std::fs::write("alkali-score.musicxml", xml);
                    self.status = "Wrote alkali-score.musicxml".into();
                }
                if ui.button("Audio to MIDI").clicked() {
                    let mix = self.render_mix();
                    let notes = audio_to_step_notes(&mix, SR, self.bpm);
                    let count = notes.len();
                    self.push_undo();
                    if let Some(track) = self.tracks.get_mut(self.current_track) {
                        track.step_notes = notes;
                        track.kind = "midi".into();
                    }
                    self.status = format!("Detected {count} notes into current track");
                }
                if ui.button("Normalise peak").clicked() {
                    let mut mix = self.render_mix();
                    let (peak, _gain) = normalise_peak(&mut mix);
                    let wav = Wav { sample_rate: SR, channels: 2, samples: mix, loop_meta: None };
                    let _ = std::fs::write("alkali-render-normalised.wav", write_wav(&wav));
                    self.status = format!("Normalised to -0.3 dBFS (was {peak:.1})");
                }
                if ui.button("Normalise -14 LUFS").clicked() {
                    let mut mix = self.render_mix();
                    let (lufs, _gain) = normalise_lufs(&mut mix);
                    let wav = Wav { sample_rate: SR, channels: 2, samples: mix, loop_meta: None };
                    let _ = std::fs::write("alkali-render-lufs.wav", write_wav(&wav));
                    self.status = format!("Normalised toward -14 LUFS (was ~{lufs:.1})");
                }
                if ui.button("Freeze track").clicked() {
                    let (_mix, stems) = self.render_mix_stems();
                    if let Some((_x, _y, stem, _env, _, _, _, _, _)) = stems.get(self.current_track) {
                        let wav = Wav { sample_rate: SR, channels: 2, samples: stem.clone(), loop_meta: None };
                        let path = frozen_track_filename(self.current_track);
                        let _ = std::fs::write(&path, write_wav(&wav));
                        self.push_undo();
                        freeze_track(&mut self.tracks[self.current_track], path.clone());
                        self.status = format!("Frozen to {path}");
                    }
                }
                if ui.button("Select loop region").clicked() {
                    self.status = select_loop_region(&mut self.time_selection, self.loop_region);
                }
                if ui.button("Pack project zip...").clicked() {
                    self.pack_project_dialog();
                }
                if ui.button("Publish HTML").clicked() {
                    let mix = self.render_mix();
                    let wav = Wav { sample_rate: SR, channels: 2, samples: mix, loop_meta: None };
                    let _ = std::fs::write("alkali-publish.wav", write_wav(&wav));
                    let html = publish_html(self.bpm, self.key_shift);
                    let _ = std::fs::write("alkali-publish.html", html);
                    self.status = "Wrote alkali-publish.html + .wav".into();
                }
                if ui.button("Burn CD").clicked() {
                    let found = find_cd_tool(|tool| {
                        std::process::Command::new("which").arg(tool).output()
                            .map(|o| o.status.success()).unwrap_or(false)
                    });
                    self.status = match found {
                        Some(tool) => format!("CD tool found: {tool}. Render disc image first, then: {tool} -v dev=/dev/sr0 alkali-disc.bin"),
                        None => "No CD burning tool found (install wodim/cdrdao/xorriso)".into(),
                    };
                }
                if ui.button("Record 8 beats").clicked() {
                    let seconds = beats_duration_seconds(8.0, self.bpm);
                    match alkali_engine::record(seconds, SR) {
                        Ok(samples) => {
                            let wav = Wav { sample_rate: SR, channels: 2, samples, loop_meta: None };
                            let _ = std::fs::write("alkali-recorded.wav", write_wav(&wav));
                            self.status = "Recorded alkali-recorded.wav".into();
                        }
                        Err(e) => self.status = format!("Record: {e}"),
                    }
                }
                if ui.button("MIDI clock").clicked() {
                    self.status = midi_sync_status("MIDI clock", alkali_midi::send_clock(self.bpm, 64));
                }
                if ui.button("MTC out").clicked() {
                    self.status = midi_sync_status("MTC", alkali_midi::send_mtc(64));
                }
                if ui.button("Save").clicked() {
                    self.save();
                }
                if ui.button("Load").clicked() {
                    if self.project_path.is_empty() {
                        self.open_project_dialog();
                    } else {
                        self.open_project_path(self.project_path.clone());
                    }
                }
            });
        ui.label(&self.status);
        // Tempo markers (real BPM) and CD track markers.
        ui.horizontal_wrapped(|ui| {
            ui.label(format!(
                "Tempo markers (now {:.0} BPM):",
                bpm_at_beat(&self.tempo_markers, self.bpm, self.playhead_beat())
            ));
            if ui.button("Add at playhead (T)").clicked() {
                let beat = snap_to(self.playhead_beat(), self.project_beats());
                self.push_undo();
                self.tempo_markers.retain(|(b, _)| (b - beat).abs() > 0.01);
                self.tempo_markers.push((beat, self.bpm));
                self.tempo_markers
                    .sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
                self.status = format!("Tempo marker {:.0} BPM at beat {beat:.0}", self.bpm);
            }
            let mut delete_tempo = None;
            for (i, (beat, bpm)) in self.tempo_markers.iter_mut().enumerate() {
                ui.label(format!("@{beat:.0}"));
                ui.add(egui::DragValue::new(bpm).range(20.0..=400.0).suffix(" BPM"));
                if ui.small_button("x").clicked() {
                    delete_tempo = Some(i);
                }
            }
            if let Some(i) = delete_tempo {
                self.push_undo();
                self.tempo_markers.remove(i);
            }
            ui.separator();
            ui.label("CD markers:");
            if ui.button("Add CD marker at playhead").clicked() {
                let beat = snap_to(self.playhead_beat(), self.project_beats());
                if !self.cd_markers.contains(&beat) {
                    self.push_undo();
                    self.cd_markers.push(beat);
                    self.cd_markers
                        .sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                }
                self.status = format!("{} CD track markers", self.cd_markers.len());
            }
            let mut delete_cd = None;
            for (i, beat) in self.cd_markers.iter().enumerate() {
                let secs = beat_to_seconds(&self.tempo_markers, self.bpm, *beat);
                ui.label(format!(
                    "#{} beat {beat:.0} ({:02}:{:02})",
                    i + 1,
                    (secs / 60.0) as u32,
                    (secs % 60.0) as u32
                ));
                if ui.small_button("x").clicked() {
                    delete_cd = Some(i);
                }
            }
            if let Some(i) = delete_cd {
                self.push_undo();
                self.cd_markers.remove(i);
            }
            if ui.button("Export cue sheet").clicked() {
                let cue = cue_sheet(
                    &self.tempo_markers,
                    &self.cd_markers,
                    self.bpm,
                    "alkali-disc.bin",
                );
                match std::fs::write("alkali-disc.cue", cue) {
                    Ok(()) => {
                        self.status =
                            "Wrote alkali-disc.cue (render Disc image for the .bin)".into()
                    }
                    Err(e) => self.status = format!("Cue export failed: {e}"),
                }
            }
            if ui.button("Rip CD").clicked() {
                let found = find_rip_tool(|tool| {
                    std::process::Command::new("which")
                        .arg(tool)
                        .output()
                        .map(|o| o.status.success())
                        .unwrap_or(false)
                });
                match found {
                    None => self.status = "No CD ripping tool found (install cd-paranoia)".into(),
                    Some(tool) => {
                        let dir = std::path::Path::new("alkali-rip");
                        let _ = std::fs::create_dir_all(dir);
                        // Batch mode: one WAV per track in alkali-rip/.
                        let out = std::process::Command::new(tool)
                            .args(["-B", "-w", "-d", "/dev/sr0"])
                            .current_dir(dir)
                            .output();
                        match out {
                            Ok(o) if o.status.success() => {
                                let mut wavs: Vec<String> = std::fs::read_dir(dir)
                                    .map(|rd| {
                                        rd.flatten()
                                            .map(|e| e.path().to_string_lossy().into_owned())
                                            .filter(|p| p.to_lowercase().ends_with(".wav"))
                                            .collect()
                                    })
                                    .unwrap_or_default();
                                wavs.sort();
                                let n = wavs.len();
                                self.push_undo();
                                for path in wavs {
                                    let name = std::path::Path::new(&path)
                                        .file_stem()
                                        .map(|s| s.to_string_lossy().into_owned())
                                        .unwrap_or_else(|| "CD track".into());
                                    let mut track = blank_track(&name, "oneshot", [120, 200, 160]);
                                    track.source = path;
                                    track.events = vec![Event::new(0.0, self.project_beats())];
                                    self.tracks.push(track);
                                }
                                self.status = format!("Ripped {n} tracks into alkali-rip/");
                            }
                            Ok(o) => {
                                self.status = format!(
                                    "Rip failed: {}",
                                    String::from_utf8_lossy(&o.stderr)
                                        .lines()
                                        .last()
                                        .unwrap_or("unknown error")
                                )
                            }
                            Err(e) => self.status = format!("Rip failed: {e}"),
                        }
                    }
                }
            }
        });
        let mut clone_requested = false;
        let mut delete_requested = false;
        let mut move_delta = 0i32;
        let bus_options: Vec<(i32, String)> = self
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| t.kind == "bus")
            .map(|(i, t)| (i as i32, t.name.clone()))
            .collect();
        if self.current_track < self.tracks.len() {
            let track = &mut self.tracks[self.current_track];
            ui.horizontal(|ui| {
                ui.label(format!("FX: {}", track.name));
                egui::ComboBox::from_id_salt("track-kind")
                    .selected_text(track.kind.clone())
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut track.kind, "loop".to_string(), "Loop");
                        ui.selectable_value(&mut track.kind, "oneshot".to_string(), "One-shot");
                        ui.selectable_value(
                            &mut track.kind,
                            "beatmapped".to_string(),
                            "Beat-mapped",
                        );
                        ui.selectable_value(&mut track.kind, "midi".to_string(), "MIDI");
                        ui.selectable_value(&mut track.kind, "bus".to_string(), "Bus");
                    });
                ui.label("Filter");
                ui.add(
                    egui::Slider::new(&mut track.fx_cutoff, 100.0..=18_000.0)
                        .logarithmic(true)
                        .suffix(" Hz"),
                );
                ui.label("Delay");
                ui.add(egui::Slider::new(&mut track.fx_delay_mix, 0.0..=0.8));
                ui.label("Reverb");
                ui.add(egui::Slider::new(&mut track.fx_reverb_mix, 0.0..=0.8));
                ui.label("Bus send");
                ui.add(egui::Slider::new(&mut track.bus_send, 0.0..=1.0));
                ui.label("Bus target");
                egui::ComboBox::from_id_salt("bus-target")
                    .selected_text(if track.bus_target < 0 {
                        "shared reverb".into()
                    } else {
                        format!("track {}", track.bus_target + 1)
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut track.bus_target, -1, "shared reverb");
                        for (bi, name) in &bus_options {
                            ui.selectable_value(&mut track.bus_target, *bi, name.clone());
                        }
                    });
                if track.kind == "midi" {
                    ui.label("Soundfont path (DLS/SF2)");
                    ui.add(egui::TextEdit::singleline(&mut track.soundfont).desired_width(200.0));
                }
                ui.label("Surround X/Y");
                ui.add(egui::Slider::new(&mut track.surround_x, -1.0..=1.0));
                ui.add(egui::Slider::new(&mut track.surround_y, -1.0..=1.0));
                ui.label("Chorus");
                ui.add(egui::Slider::new(&mut track.fx_chorus, 0.0..=0.8));
                ui.label("Flange");
                ui.add(egui::Slider::new(&mut track.fx_flange, 0.0..=0.8));
                ui.label("Drive");
                ui.add(egui::Slider::new(&mut track.fx_drive, 0.0..=1.0));
                ui.label("EQ L/M/H");
                ui.add(egui::Slider::new(&mut track.eq_low, -15.0..=15.0));
                ui.add(egui::Slider::new(&mut track.eq_mid, -15.0..=15.0));
                ui.add(egui::Slider::new(&mut track.eq_high, -15.0..=15.0));
                if track.detected_bpm.is_some() {
                    if ui.button("BPM-").clicked() {
                        if let Some(b) = &mut track.detected_bpm {
                            *b = (*b / 2.0).max(20.0);
                        }
                    }
                    if ui.button("BPM+").clicked() {
                        if let Some(b) = &mut track.detected_bpm {
                            *b = (*b * 2.0).min(400.0);
                        }
                    }
                    if ui.button("BPM -0.1").clicked() {
                        if let Some(b) = &mut track.detected_bpm {
                            *b -= 0.1;
                        }
                    }
                    if ui.button("BPM +0.1").clicked() {
                        if let Some(b) = &mut track.detected_bpm {
                            *b += 0.1;
                        }
                    }
                }
                ui.label("Phaser");
                ui.add(egui::Slider::new(&mut track.fx_phaser, 0.0..=0.9));
                ui.label("Ring");
                ui.add(egui::Slider::new(&mut track.fx_ring, 0.0..=1.0));
                ui.label("AutoPan");
                ui.add(egui::Slider::new(&mut track.fx_autopan, 0.0..=1.0));
                ui.toggle_value(&mut track.invert, "Invert");
                ui.label("Sidechain from");
                egui::ComboBox::from_id_salt("sidechain")
                    .selected_text(if track.sidechain_from < 0 {
                        "none".into()
                    } else {
                        format!("{}", track.sidechain_from + 1)
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut track.sidechain_from, -1, "none");
                        for g in 0..8i32 {
                            ui.selectable_value(&mut track.sidechain_from, g, format!("{}", g + 1));
                        }
                    });
                ui.label("VCA");
                egui::ComboBox::from_id_salt("vca")
                    .selected_text(format!("{}", track.vca_group + 1))
                    .show_ui(ui, |ui| {
                        for g in 0..4u32 {
                            ui.selectable_value(&mut track.vca_group, g, format!("{}", g + 1));
                        }
                    });
                ui.label("Clip gain");
                ui.add(egui::Slider::new(&mut track.clip_gain, 0.0..=2.0));
                if let Some((sti, sei)) = self.selected {
                    if sti == self.current_track && sei < track.events.len() {
                        let ev = &mut track.events[sei];
                        ui.label("Event source offset / fades");
                        ui.add(egui::Slider::new(&mut ev.source_start, 0.0..=64.0).text("offset"));
                        ui.add(egui::Slider::new(&mut ev.fade_in, 0.0..=4.0).text("fade in"));
                        ui.add(egui::Slider::new(&mut ev.fade_out, 0.0..=4.0).text("fade out"));
                        egui::ComboBox::from_id_salt("fade-curve")
                            .selected_text(ev.fade_curve.clone())
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut ev.fade_curve, "smooth".into(), "smooth");
                                ui.selectable_value(&mut ev.fade_curve, "sharp".into(), "sharp");
                                ui.selectable_value(&mut ev.fade_curve, "hold".into(), "hold");
                            });
                    }
                }
                ui.label("Conv");
                ui.add(egui::Slider::new(&mut track.fx_conv, 0.0..=0.8));
                if !track.plugin_id.is_empty() && ui.button("Native editor").clicked() {
                    match alkali_plugins::open_editor(
                        &std::path::PathBuf::from(&track.plugin_path),
                        &track.plugin_id,
                    ) {
                        Ok(msg) => self.status = msg,
                        Err(e) => self.status = format!("Native editor: {e}"),
                    }
                }
                if !track.plugin_id.is_empty() && ui.button("Plug-in editor").clicked() {
                    match alkali_plugins::list_params(
                        &std::path::PathBuf::from(&track.plugin_path),
                        &track.plugin_id,
                    ) {
                        Ok(params) => {
                            self.status = format!("{} parameters", params.len());
                            self.editor_params = params;
                        }
                        Err(e) => self.status = format!("Editor: {e}"),
                    }
                }
                for param in self.editor_params.clone() {
                    let entry = track
                        .param_values
                        .iter_mut()
                        .find(|(id, _)| *id == param.id);
                    let mut value = entry.map(|e| e.1).unwrap_or(param.default);
                    ui.label(&param.name);
                    if ui
                        .add(egui::Slider::new(&mut value, param.min..=param.max))
                        .changed()
                    {
                        track.param_values.retain(|(id, _)| *id != param.id);
                        track.param_values.push((param.id, value));
                        track.auto_param = param.id;
                        track.auto_env = vec![EnvPoint::new(0.0, value as f32)];
                    }
                }
                if ui.button("Save playlist").clicked() {
                    track.playlists.push(track.events.clone());
                    self.status = format!("{} playlists saved", track.playlists.len());
                }
                if !track.playlists.is_empty() && ui.button("Next playlist").clicked() {
                    track.active_playlist =
                        track.active_playlist.wrapping_add(1) % track.playlists.len();
                    track.events = track.playlists[track.active_playlist].clone();
                    self.status = format!("Playlist {}", track.active_playlist + 1);
                }
                ui.text_edit_singleline(&mut track.name);
                if ui.button("Colour").clicked() {
                    track.color = [track.color[2], track.color[0], track.color[1]];
                }
                if ui.button("Delete track").clicked() {
                    delete_requested = true;
                }
                if ui.button("Move up").clicked() {
                    move_delta = -1;
                }
                if ui.button("Move down").clicked() {
                    move_delta = 1;
                }
                if ui.button("Clone track").clicked() {
                    clone_requested = true;
                }
            });
        }
        if delete_requested && self.tracks.len() > 1 {
            self.push_undo();
            self.tracks.remove(self.current_track);
            self.current_track = 0;
        }
        if move_delta != 0 {
            let target = self.current_track as i32 + move_delta;
            if target >= 0 && (target as usize) < self.tracks.len() {
                self.tracks.swap(self.current_track, target as usize);
                self.current_track = target as usize;
            }
        }
        if clone_requested {
            let mut clone = self.tracks[self.current_track].clone();
            clone.name = format!("{} (clone)", clone.name);
            self.tracks.push(clone);
            self.status = "Track cloned".into();
        }
        ui.toggle_value(&mut self.ripple, "Ripple (Ctrl+L)");
    }
}

impl eframe::App for AlkaliApp {
    fn ui(&mut self, root_ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &root_ui.ctx().clone();
        // Undo-for-FX-params: capture pre-frame state (only when the
        // preference is on and input could change a parameter).
        let fx_capture = if ctx.input(|i| i.pointer.any_down() || !i.events.is_empty()) {
            self.fx_frame_capture()
        } else {
            None
        };
        self.apply_theme(ctx);
        let dirty_mark = if self.is_dirty() { "● " } else { "" };
        let title = if self.project_path.is_empty() {
            format!("{dirty_mark}Untitled - Alkali")
        } else {
            let name = std::path::Path::new(&self.project_path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| self.project_path.clone());
            format!("{dirty_mark}{name} - Alkali")
        };
        if ctx.input(|i| i.viewport().close_requested()) && self.is_dirty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if self.pending_action.is_none() {
                self.pending_action = Some(PendingAction::Exit);
            }
        }
        if self.suppress_grid_until_release && !ctx.input(|i| i.pointer.any_down()) {
            self.suppress_grid_until_release = false;
        }
        if title != self.window_title {
            self.window_title = title.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }
        self.poll_wire(ctx);
        self.poll_midi_input();
        self.ext_windows(ctx);
        // Live edits (arrangement/FX/tempo/key/loop) swap in as a
        // debounced graph snapshot; no playback restart.
        self.poll_live_snapshot();
        self.poll_output_meters(root_ui.ctx());
        if let Some(interval) = self.autosave_interval {
            if self.last_autosave.elapsed() >= interval {
                self.last_autosave = std::time::Instant::now();
                if self.is_dirty() {
                    let _ = atomic_write(
                        std::path::Path::new("alkali-autosave.json"),
                        self.snapshot().as_bytes(),
                    );
                }
            }
        }
        // Expire a pending piano/step audition note-off.
        if let Some((pitch, at)) = self.audition_off {
            if std::time::Instant::now() >= at {
                self.audition_off = None;
                self.audition_note_off(pitch);
            } else {
                ctx.request_repaint();
            }
        }
        // Panel sizes include the reference 2px separator gaps
        // between regions (menu 18 + gap, toolbar 25, transport
        // 52, dock 408, status 21), so every region boundary lands
        // on its measured guide at 1920x1033.
        let top_frame = egui::Frame::new()
            .fill(gui_theme::palette().face)
            .inner_margin(egui::Margin {
                left: 8,
                right: 4,
                top: 0,
                bottom: 2,
            });
        egui::Panel::top("menu")
            .exact_size(20.0)
            .frame(top_frame)
            .show_inside(root_ui, |ui| self.menu_bar_ui(ui, ctx));
        if self.show_toolbar {
            let toolbar_h = if gui_layout::toolbar_mode(ctx.content_rect().width())
                == gui_layout::ToolbarMode::Wrapped
            {
                52.0
            } else {
                27.0
            };
            egui::Panel::top("toolbar")
                .exact_size(toolbar_h)
                .frame(
                    egui::Frame::new()
                        .fill(gui_theme::palette().face)
                        .inner_margin(egui::Margin {
                            left: 8,
                            right: 4,
                            top: 2,
                            bottom: 0,
                        }),
                )
                .show_inside(root_ui, |ui| self.toolbar_ui(ui, ctx));
        }
        // Bottom panels are added outermost-first: status, dock, transport.
        if self.show_status_bar {
            egui::Panel::bottom("status")
                .exact_size(23.0)
                .frame(
                    egui::Frame::new()
                        .fill(gui_theme::palette().face)
                        .inner_margin(egui::Margin {
                            left: 4,
                            right: 4,
                            top: 3,
                            bottom: 0,
                        }),
                )
                .show_inside(root_ui, |ui| self.status_bar_ui(ui));
        }
        if self.show_explorer || self.show_mixer {
            let window_h = ctx.content_rect().height();
            // Double-click on the dock's top edge resets its height.
            if let Some(dock_rect) = self.dock_rect {
                let (now, pressed_at) = ctx.input(|i| {
                    (
                        i.time,
                        i.events.iter().find_map(|e| match e {
                            egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed: true,
                                ..
                            } => Some(*pos),
                            _ => None,
                        }),
                    )
                });
                if let Some(pos) = pressed_at {
                    let on_edge = (pos.y - dock_rect.top()).abs() <= 4.0
                        && pos.x >= dock_rect.left()
                        && pos.x <= dock_rect.right();
                    if on_edge {
                        let double = self
                            .dock_edge_press
                            .is_some_and(|(t, p)| now - t < 0.45 && p.distance(pos) < 8.0);
                        if double {
                            self.ext.layout.dock_height = gui_layout::DOCK_DEFAULT_H;
                            self.ext.persist();
                            ctx.data_mut(|d| {
                                d.remove::<egui::containers::panel::PanelState>(egui::Id::new(
                                    "dock",
                                ))
                            });
                            self.dock_edge_press = None;
                            self.dock_resizing = false;
                        } else {
                            self.dock_edge_press = Some((now, pos));
                            self.dock_resizing = true;
                        }
                    }
                }
            }
            let dock_resp = egui::Panel::bottom("dock")
                .resizable(true)
                .default_size(gui_layout::clamp_dock_height(
                    self.ext.layout.dock_height,
                    window_h,
                ))
                .min_size(gui_layout::DOCK_MIN_H)
                .max_size((window_h * 0.7).max(gui_layout::DOCK_MIN_H))
                .frame(
                    egui::Frame::new()
                        .fill(gui_theme::palette().face)
                        .inner_margin(egui::Margin {
                            left: 4,
                            right: 4,
                            top: 2,
                            bottom: 0,
                        }),
                )
                .show_inside(root_ui, |ui| self.dock_ui(ui));
            self.dock_rect = Some(dock_resp.response.rect);
            if self.dock_resizing {
                self.ext.layout.dock_height =
                    gui_layout::clamp_dock_height(dock_resp.response.rect.height(), window_h);
                if !ctx.input(|i| i.pointer.any_down()) {
                    self.dock_resizing = false;
                    self.ext.persist();
                }
            }
        }
        egui::Panel::bottom("transport-strip")
            .exact_size(53.0)
            .frame(
                egui::Frame::new()
                    .fill(gui_theme::palette().face)
                    .inner_margin(egui::Margin {
                        left: 4,
                        right: 4,
                        top: 1,
                        bottom: 0,
                    }),
            )
            .show_inside(root_ui, |ui| self.transport_strip_ui(ui, ctx));
        self.dialogs_ui(ctx);
        self.marker_prompt_ui(ctx);
        self.extra_windows_ui(ctx);
        self.context_menu_ui(ctx);
        // Alt+0..8 windows (track view / explorer / clip editor / mixer /
        // video / plug-in / track properties / surround / soft synth).
        if self.show_clip_editor {
            let mut open = true;
            gui_dialogs::DialogWindow::new("Chopper")
                .id("chopper-window-dialog")
                .open(&mut open)
                .default_pos([360.0, 120.0])
                .default_size([760.0, 460.0])
                .min_size([560.0, 420.0])
                .resizable(true)
                .help(true)
                .show(ctx, |ui| {
                    ui.push_id("chopper-window", |ui| {
                        // Separator + label + sliders below.
                        self.chopper_ui(ui, 96.0);
                    });
                    ui.separator();
                    match self.selected {
                        Some((ti, ei)) => {
                            if let Some(ev) =
                                self.tracks.get_mut(ti).and_then(|t| t.events.get_mut(ei))
                            {
                                ui.label(format!("Track {} event {}", ti + 1, ei + 1));
                                ui.add(
                                    egui::Slider::new(&mut ev.start, 0.0..=512.0)
                                        .text("Start (beats)"),
                                );
                                ui.add(
                                    egui::Slider::new(&mut ev.length, 0.25..=512.0)
                                        .text("Length (beats)"),
                                );
                                ui.add(
                                    egui::Slider::new(&mut ev.source_start, 0.0..=512.0)
                                        .text("Source offset"),
                                );
                                ui.add(
                                    egui::Slider::new(&mut ev.fade_in, 0.0..=8.0).text("Fade in"),
                                );
                                ui.add(
                                    egui::Slider::new(&mut ev.fade_out, 0.0..=8.0).text("Fade out"),
                                );
                                ui.label(format!("Fade curve: {}", ev.fade_curve));
                            }
                        }
                        None => {
                            ui.label("Select an event (Select tool) to edit it here.");
                        }
                    }
                });
            if !open {
                self.show_clip_editor = false;
            }
        }
        if self.show_video {
            let mut open = true;
            gui_dialogs::DialogWindow::new("Video")
                .id("video-window")
                .open(&mut open)
                .default_pos([620.0, 220.0])
                .default_size([420.0, 300.0])
                .min_size([320.0, 240.0])
                .resizable(true)
                .help(true)
                .show(ctx, |ui| {
                    let videos: Vec<String> = self
                        .tracks
                        .iter()
                        .filter(|t| t.kind == "video")
                        .map(|t| format!("{} ({})", t.name, t.source))
                        .collect();
                    if videos.is_empty() {
                        ui.label("No video track. Add one from the Explorer (.mp4/.mov/.mkv).");
                    } else {
                        for v in videos {
                            ui.label(v);
                        }
                        ui.label(format!("Cursor beat {:.2}", self.cursor_beat));
                    }
                });
            if !open {
                self.show_video = false;
            }
        }
        if self.show_plugin {
            let mut open = true;
            gui_dialogs::DialogWindow::new("Audio plug-in")
                .id("audio-plugin-window")
                .open(&mut open)
                .default_pos([560.0, 180.0])
                .default_size([420.0, 300.0])
                .min_size([360.0, 260.0])
                .resizable(true)
                .help(true)
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            if let Some(track) = self.tracks.get(self.current_track) {
                                ui.label(format!("Track: {}", track.name));
                                if track.plugin_id.is_empty() {
                                    ui.label(
                                        "No plug-in assigned. Scan below and pick an instrument.",
                                    );
                                } else {
                                    ui.label(format!(
                                        "{} ({})",
                                        track.plugin_id, track.plugin_path
                                    ));
                                }
                            }
                            if ui.button("Scan VST3 instruments").clicked() {
                                let disabled = self.dialog_state.prefs.disabled_instruments.clone();
                                let found: Vec<String> = alkali_plugins::scan_vst3()
                                    .into_iter()
                                    .filter(|s| {
                                        !disabled
                                            .iter()
                                            .any(|d| s.to_lowercase().contains(&d.to_lowercase()))
                                    })
                                    .filter(|s| {
                                        s.rsplit('(')
                                            .next()
                                            .map(|p| p.trim_end_matches(')'))
                                            .is_some_and(|p| {
                                                alkali_plugins::is_vst3_instrument(
                                                    std::path::Path::new(p),
                                                )
                                            })
                                    })
                                    .collect();
                                self.status = if found.is_empty() {
                                    "No VST3 instruments found in standard locations".into()
                                } else {
                                    format!(
                                        "Scan found {} instrument(s) — pick one to assign",
                                        found.len()
                                    )
                                };
                                ui.ctx().data_mut(|d| {
                                    d.insert_temp(egui::Id::new("vst3-scan-results"), found)
                                });
                            }
                            let scan_results: Vec<String> = ui
                                .ctx()
                                .data(|d| d.get_temp(egui::Id::new("vst3-scan-results")))
                                .unwrap_or_default();
                            for entry in &scan_results {
                                if ui.button(format!("Assign {entry}")).clicked() {
                                    let path = entry
                                        .rsplit('(')
                                        .next()
                                        .unwrap_or(entry)
                                        .trim_end_matches(')')
                                        .to_string();
                                    self.push_undo();
                                    if let Some(track) = self.tracks.get_mut(self.current_track) {
                                        track.plugin_path = path.clone();
                                        track.plugin_id = entry.clone();
                                        self.status = format!("VST3 instrument assigned: {path}");
                                    }
                                }
                            }
                            self.plugin_state_ui(ui);
                        });
                });
            if !open {
                self.show_plugin = false;
            }
        }
        // Full windows from gui_full_c (track props / surround /
        // soft synth), replacing the earlier stubs.
        if self.show_track_props {
            self.track_properties_window_c(ctx);
        }
        if self.show_surround {
            self.surround_window_c(ctx);
        }
        if self.show_synth {
            self.soft_synth_window_c(ctx);
        }
        if self.show_analysis {
            let mut open = true;
            gui_dialogs::DialogWindow::new("Analysis / restoration")
                .id("analysis-window")
                .open(&mut open)
                .default_size([560.0, 520.0])
                .min_size([480.0, 480.0])
                .resizable(true)
                .help(true)
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            use alkali_audiofile::analysis;
                            let track_name = self
                                .tracks
                                .get(self.current_track)
                                .map(|t| t.name.clone())
                                .unwrap_or_default();
                            ui.label(format!("Selected track: {track_name}"));
                            if !self.analysis_readout.is_empty() {
                                ui.label(&self.analysis_readout);
                            }
                            // Spectrogram + spectrum of the selected source.
                            if let Some(wav) = self.selected_source_wav() {
                                let ch = wav.channels.max(1) as usize;
                                let spec = analysis::spectrogram(&wav.samples, ch, 1024, 512);
                                let plot_h = (ui.available_height() * 0.28).clamp(80.0, 260.0);
                                let (rect, _) = ui.allocate_exact_size(
                                    egui::vec2(ui.available_width(), plot_h),
                                    egui::Sense::hover(),
                                );
                                let painter = ui.painter_at(rect);
                                painter.rect_filled(rect, 4.0, egui::Color32::from_gray(16));
                                if !spec.is_empty() {
                                    let cols = spec.len().min(160);
                                    let rows = 48usize;
                                    let cw = rect.width() / cols as f32;
                                    let rh = rect.height() / rows as f32;
                                    for (ci, frame) in spec.iter().take(cols).enumerate() {
                                        for row in 0..rows {
                                            let bin = row * frame.len() / rows;
                                            let db = frame.get(bin).copied().unwrap_or(-90.0);
                                            let v = ((db + 90.0) / 90.0).clamp(0.0, 1.0);
                                            if v > 0.05 {
                                                let c = egui::Color32::from_rgb(
                                                    (v * 255.0) as u8,
                                                    (v * v * 180.0) as u8,
                                                    ((1.0 - v) * 120.0) as u8,
                                                );
                                                painter.rect_filled(
                                                    egui::Rect::from_min_size(
                                                        egui::pos2(
                                                            rect.left() + ci as f32 * cw,
                                                            rect.bottom() - (row + 1) as f32 * rh,
                                                        ),
                                                        egui::vec2(cw + 1.0, rh + 1.0),
                                                    ),
                                                    0.0,
                                                    c,
                                                );
                                            }
                                        }
                                    }
                                }
                                ui.label("Spectrogram (low frequencies at bottom)");
                                let spectrum = analysis::spectrum(&wav.samples, ch, SR, 2048);
                                let (srect, _) = ui.allocate_exact_size(
                                    egui::vec2(
                                        ui.available_width(),
                                        (ui.available_height() * 0.2).clamp(60.0, 180.0),
                                    ),
                                    egui::Sense::hover(),
                                );
                                let sp = ui.painter_at(srect);
                                sp.rect_filled(srect, 4.0, egui::Color32::from_gray(16));
                                let pts: Vec<egui::Pos2> = spectrum
                                    .iter()
                                    .enumerate()
                                    .map(|(i, (_, db))| {
                                        egui::pos2(
                                            srect.left()
                                                + i as f32 / spectrum.len().max(1) as f32
                                                    * srect.width(),
                                            srect.bottom()
                                                - ((db + 90.0) / 90.0).clamp(0.0, 1.0)
                                                    * srect.height(),
                                        )
                                    })
                                    .collect();
                                if pts.len() > 1 {
                                    sp.add(egui::Shape::line(
                                        pts,
                                        egui::Stroke::new(
                                            1.5_f32,
                                            egui::Color32::from_rgb(120, 220, 255),
                                        ),
                                    ));
                                }
                                ui.label("Spectrum");
                            } else {
                                ui.label("Selected track has no loadable audio source.");
                            }
                            ui.separator();
                            ui.horizontal_wrapped(|ui| {
                                if ui.button("Capture noise profile").clicked() {
                                    if let Some(wav) = self.selected_source_wav() {
                                        self.noise_profile = Some(analysis::noise_profile(
                                            &wav.samples,
                                            wav.channels.max(1) as usize,
                                            2048,
                                        ));
                                        self.status =
                                            "Noise profile captured from selected track".into();
                                    }
                                }
                                if ui.button("Reduce noise -> new track").clicked() {
                                    if let (Some(wav), Some(profile)) =
                                        (self.selected_source_wav(), self.noise_profile.clone())
                                    {
                                        let out = analysis::reduce_noise(
                                            &wav.samples,
                                            wav.channels.max(1) as usize,
                                            &profile,
                                            12.0,
                                        );
                                        self.add_derived_track("Noise reduced", out, wav.channels);
                                    } else {
                                        self.status = "Capture a noise profile first".into();
                                    }
                                }
                                if ui.button("Remove clicks -> new track").clicked() {
                                    if let Some(mut wav) = self.selected_source_wav() {
                                        let fixed = analysis::remove_clicks(
                                            &mut wav.samples,
                                            wav.channels.max(1) as usize,
                                            0.3,
                                        );
                                        self.analysis_readout = format!("Clicks repaired: {fixed}");
                                        self.add_derived_track(
                                            "Clicks removed",
                                            wav.samples,
                                            wav.channels,
                                        );
                                    }
                                }
                                if ui.button("Find clipping").clicked() {
                                    if let Some(wav) = self.selected_source_wav() {
                                        let ranges = analysis::find_clipping(
                                            &wav.samples,
                                            wav.channels.max(1) as usize,
                                            0.999,
                                        );
                                        self.analysis_readout = format!(
                                            "Clipping ranges: {} (first: {:?})",
                                            ranges.len(),
                                            ranges.first()
                                        );
                                    }
                                }
                                if ui.button("Silence -> markers").clicked() {
                                    if let Some(wav) = self.selected_source_wav() {
                                        let regions = analysis::find_silence(
                                            &wav.samples,
                                            wav.channels.max(1) as usize,
                                            SR,
                                            -45.0,
                                            0.5,
                                        );
                                        for (start, _) in &regions {
                                            self.markers.push((*start * self.bpm / 60.0) as f32);
                                        }
                                        self.analysis_readout =
                                            format!("{} silent regions marked", regions.len());
                                    }
                                }
                                if ui.button("Onsets -> markers").clicked() {
                                    if let Some(wav) = self.selected_source_wav() {
                                        let onsets = analysis::detect_onsets(
                                            &wav.samples,
                                            wav.channels.max(1) as usize,
                                            SR,
                                            0.5,
                                        );
                                        for s in &onsets {
                                            self.markers.push((*s * self.bpm / 60.0) as f32);
                                        }
                                        self.analysis_readout =
                                            format!("{} onsets marked", onsets.len());
                                    }
                                }
                            });
                            ui.horizontal(|ui| {
                                ui.label("Spectral band Hz");
                                ui.add(
                                    egui::DragValue::new(&mut self.spec_lo).range(10.0..=8000.0),
                                );
                                ui.add(
                                    egui::DragValue::new(&mut self.spec_hi).range(20.0..=16000.0),
                                );
                                if ui.button("Attenuate -24 dB -> new track").clicked() {
                                    if let Some(wav) = self.selected_source_wav() {
                                        let out = analysis::spectral_attenuate(
                                            &wav.samples,
                                            wav.channels.max(1) as usize,
                                            SR,
                                            self.spec_lo,
                                            self.spec_hi.max(self.spec_lo + 1.0),
                                            -24.0,
                                        );
                                        self.add_derived_track(
                                            "Spectral attenuated",
                                            out,
                                            wav.channels,
                                        );
                                    }
                                }
                            });
                            ui.horizontal(|ui| {
                                ui.label("Generator Hz");
                                ui.add(
                                    egui::DragValue::new(&mut self.gen_freq).range(20.0..=8000.0),
                                );
                                if ui.button("Tone -> new track").clicked() {
                                    let mono = analysis::generate_tone(
                                        self.gen_freq,
                                        4.0,
                                        SR,
                                        analysis::ToneShape::Sine,
                                    );
                                    let stereo: Vec<f32> =
                                        mono.iter().flat_map(|s| [*s, *s]).collect();
                                    self.add_derived_track("Tone", stereo, 2);
                                }
                                if ui.button("Pink noise -> new track").clicked() {
                                    let mono = analysis::generate_noise(
                                        4.0,
                                        SR,
                                        analysis::NoiseKind::Pink,
                                    );
                                    let stereo: Vec<f32> =
                                        mono.iter().flat_map(|s| [*s, *s]).collect();
                                    self.add_derived_track("Pink noise", stereo, 2);
                                }
                            });
                            if ui.button("Mix loudness (gated LUFS + true peak)").clicked() {
                                let mix = self.render_mix();
                                self.analysis_readout = format!(
                                    "Mix: {:.1} LUFS gated, {:.1} dBTP true peak",
                                    analysis::lufs_gated(&mix, 2, SR),
                                    analysis::true_peak_db(&mix, 2)
                                );
                            }
                        });
                });
            if !open {
                self.show_analysis = false;
            }
        }
        if self.show_dock {
            let mut open = true;
            gui_dialogs::DialogWindow::new("Dock")
                .id("dock-demo-window")
                .open(&mut open)
                .default_size([520.0, 300.0])
                .min_size([400.0, 240.0])
                .resizable(true)
                .help(false)
                .show(ctx, |ui| {
                struct Viewer<'a> { status: &'a str, tracks: usize, bpm: f64 }
                impl egui_dock::TabViewer for Viewer<'_> {
                    type Tab = String;
                    fn title(&mut self, tab: &mut Self::Tab) -> egui::WidgetText {
                        tab.as_str().into()
                    }
                    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Self::Tab) {
                        match tab.as_str() {
                            "Explorer" => { ui.label("Use the Explorer panel below to browse, preview and add media. Drag files toward the timeline."); }
                            "Mixer" => { ui.label(format!("{} tracks at {:.0} BPM. Toggle View > Mixer for channel strips.", self.tracks, self.bpm)); }
                            _ => { ui.label(self.status); }
                        }
                    }
                }
                let mut viewer = Viewer { status: &self.status.clone(), tracks: self.tracks.len(), bpm: self.bpm };
                egui_dock::DockArea::new(&mut self.dock_state)
                    .show_inside(ui, &mut viewer);
            });
            if !open {
                self.show_dock = false;
            }
        }
        // Keyboard: all shortcuts go through the user-modifiable
        // bindings table (Preferences > Keyboard). Skipped while a
        // text field has keyboard focus, except Escape.
        {
            let events: Vec<(egui::Key, egui::Modifiers)> = ctx.input(|i| {
                i.events
                    .iter()
                    .filter_map(|e| match e {
                        egui::Event::Key {
                            key,
                            pressed: true,
                            repeat: false,
                            modifiers,
                            ..
                        } => Some((*key, *modifiers)),
                        _ => None,
                    })
                    .collect()
            });
            let typing = ctx.egui_wants_keyboard_input();
            for (key, modifiers) in events {
                if let Some(action_id) = self.rebind_action.clone() {
                    if key == egui::Key::Escape {
                        self.rebind_action = None;
                        self.status = "Rebind cancelled".into();
                    } else if !matches!(key, egui::Key::Tab) {
                        let binding = KeyBinding::new(
                            &format!("{key:?}"),
                            modifiers.ctrl || modifiers.command,
                            modifiers.shift,
                            modifiers.alt,
                        );
                        self.status = format!("{action_id} bound to {}", binding.label());
                        self.key_bindings.map.insert(action_id, binding);
                        self.rebind_action = None;
                    }
                    continue;
                }
                if typing && key != egui::Key::Escape {
                    continue;
                }
                // Modal dialogs own the keyboard.
                if self.modal_open() {
                    continue;
                }
                if self.explorer_focused && key == egui::Key::Enter {
                    continue;
                }
                if self.ctx_menu.is_some() && key == egui::Key::Escape {
                    self.ctx_menu = None;
                    continue;
                }
                // Step recording: computer-piano + entry keys.
                if self.show_step_record {
                    if let Some(action) = self.step_record.handle_key(key, modifiers) {
                        self.handle_step_action(action);
                        continue;
                    }
                    if key == egui::Key::Escape {
                        self.show_step_record = false;
                        continue;
                    }
                }
                // Chopper dock keys while it is focused.
                if self.show_explorer && self.dock_tab == DockTab::Chopper && self.chopper_focused {
                    if (modifiers.ctrl || modifiers.command)
                        && key == egui::Key::Z
                        && !modifiers.shift
                    {
                        if let Some(slices) = self.chopper_slice_undo.pop() {
                            self.chopper.slices = slices.clone();
                            let ti = self.chopper_track_index();
                            let source = self
                                .tracks
                                .get(ti)
                                .map(|t| t.source.clone())
                                .unwrap_or_default();
                            self.persist_chopper_slices(ti, &source, &slices);
                            self.status = "Chopper slice edit undone".into();
                        }
                        continue;
                    }
                    if matches!(
                        key,
                        egui::Key::ArrowLeft
                            | egui::Key::ArrowRight
                            | egui::Key::ArrowUp
                            | egui::Key::ArrowDown
                            | egui::Key::Delete
                            | egui::Key::Backspace
                            | egui::Key::Enter
                            | egui::Key::Home
                            | egui::Key::End
                    ) {
                        let prev_slices = self.chopper.slices.clone();
                        if let Some(action) = self.chopper.handle_key(key, modifiers) {
                            self.handle_chopper_action(action, prev_slices);
                        }
                        continue;
                    }
                }
                if self.handle_media_key(ctx, key) {
                    continue;
                }
                if let Some(action) = self.key_bindings.action_for(key, modifiers) {
                    self.run_key_action(ctx, action);
                }
            }
            if self.player.is_some() || self.preview_playing() {
                ctx.request_repaint();
            }
        }

        if self.current_track < self.tracks.len() && self.tracks[self.current_track].kind == "midi"
        {
            // Resizable piano panel (180..=520, persisted,
            // double-click its top edge to reset).
            if let Some(piano_rect) = self.piano_rect {
                let (now, pressed_at) = ctx.input(|i| {
                    (
                        i.time,
                        i.events.iter().find_map(|e| match e {
                            egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed: true,
                                ..
                            } => Some(*pos),
                            _ => None,
                        }),
                    )
                });
                if let Some(pos) = pressed_at {
                    let on_edge = (pos.y - piano_rect.top()).abs() <= 4.0
                        && pos.x >= piano_rect.left()
                        && pos.x <= piano_rect.right();
                    if on_edge {
                        let double = self
                            .piano_edge_press
                            .is_some_and(|(t, p)| now - t < 0.45 && p.distance(pos) < 8.0);
                        if double {
                            self.ext.layout.piano_height = gui_layout::PIANO_DEFAULT_H;
                            self.ext.persist();
                            ctx.data_mut(|d| {
                                d.remove::<egui::containers::panel::PanelState>(egui::Id::new(
                                    "piano-roll",
                                ))
                            });
                            self.piano_edge_press = None;
                            self.piano_resizing = false;
                        } else {
                            self.piano_edge_press = Some((now, pos));
                            self.piano_resizing = true;
                        }
                    }
                }
            }
            let piano_resp = egui::Panel::bottom("piano-roll")
                .resizable(true)
                .default_size(gui_layout::clamp_piano_height(self.ext.layout.piano_height))
                .min_size(gui_layout::PIANO_MIN_H)
                .max_size(gui_layout::PIANO_MAX_H)
                .show_inside(root_ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(format!("Track: {}", self.current_track + 1));
                        if tool_btn(ui, ph::MAGNET, "Quantize 1/4", false, true, 20.0) {
                            self.push_undo();
                            for n in &mut self.tracks[self.current_track].step_notes {
                                n.beat = (n.beat / 0.25).round() * 0.25;
                            }
                            self.status = "Quantized step notes to 0.25 beats".into();
                        }
                        if tool_btn(ui, ph::ARROW_UP, "Transpose +1", false, true, 20.0) {
                            self.push_undo();
                            for n in &mut self.tracks[self.current_track].step_notes {
                                n.pitch = n.pitch.saturating_add(1).min(127);
                            }
                        }
                        if tool_btn(ui, ph::ARROW_DOWN, "Transpose -1", false, true, 20.0) {
                            self.push_undo();
                            for n in &mut self.tracks[self.current_track].step_notes {
                                n.pitch = n.pitch.saturating_sub(1);
                            }
                        }
                        if tool_btn(ui, ph::GAUGE, "Velocity x1.25", false, true, 20.0) {
                            self.push_undo();
                            for n in &mut self.tracks[self.current_track].step_notes {
                                n.velocity =
                                    ((n.velocity as f32 * 1.25).round() as u8).clamp(1, 127);
                            }
                        }
                        if tool_btn(ui, ph::RECORD, "Step Record...", false, true, 20.0) {
                            self.show_step_record = true;
                        }
                    });
                    // Full piano roll (gui_piano_step): convert step_notes,
                    // edit in place, write back with undo.
                    if self.piano_track != Some(self.current_track) {
                        self.piano_track = Some(self.current_track);
                        self.piano.set_range_around(60, 24);
                        // Row height is the user's zoom: a track
                        // switch must not reset it.
                        self.piano.selected = self.selected_note;
                    }
                    self.piano.keys_width = self.ext.layout.piano_keys_width;
                    self.piano.velocity_height = self.ext.layout.piano_velocity_height;
                    self.piano.beats_per_bar = self.per_bar() as u32;
                    self.piano.snap_beats = self.grid_snap.max(0.0625);
                    let total = self.project_beats();
                    let mut notes: Vec<gui_piano_step::PianoNote> = self.tracks[self.current_track]
                        .step_notes
                        .iter()
                        .map(|n| gui_piano_step::PianoNote {
                            beat: n.beat,
                            pitch: n.pitch,
                            velocity: n.velocity,
                            length: n.length,
                            channel: n.channel,
                            off_velocity: n.off_velocity,
                        })
                        .collect();
                    let snapshot = self.snapshot();
                    let action =
                        gui_piano_step::show_piano_roll(ui, &mut self.piano, &mut notes, total);
                    self.ext.layout.piano_keys_width =
                        gui_layout::clamp_piano_keys_width(self.piano.keys_width);
                    self.ext.layout.piano_velocity_height =
                        gui_layout::clamp_piano_velocity_height(self.piano.velocity_height);
                    if self.piano.geometry_finished {
                        self.piano.geometry_finished = false;
                        self.ext.persist();
                    }
                    if let Some(action) = action {
                        use gui_piano_step::PianoAction;
                        match action {
                            PianoAction::NoteAdded { index, note } => {
                                // New notes take the track's channel.
                                if let Some(added) = notes.get_mut(index) {
                                    added.channel =
                                        self.tracks[self.current_track].midi_channel.clamp(0, 15)
                                            as u8;
                                }
                                self.push_undo_snapshot(snapshot);
                                self.audition_pitch(note.pitch, note.velocity);
                                self.status = format!(
                                    "Note {} at beat {:.2}",
                                    gui_piano_step::note_name(note.pitch),
                                    note.beat
                                );
                            }
                            PianoAction::NoteDeleted { .. }
                            | PianoAction::NoteMoved { .. }
                            | PianoAction::NoteResized { .. }
                            | PianoAction::VelocityChanged { .. } => {
                                self.push_undo_snapshot(snapshot);
                            }
                            PianoAction::SelectionChanged(selected) => {
                                self.selected_note = selected;
                            }
                            PianoAction::AuditionPitch(pitch) => {
                                self.audition_pitch(pitch, self.piano.velocity);
                            }
                        }
                        self.selected_note = self.piano.selected;
                        self.tracks[self.current_track].step_notes = notes
                            .into_iter()
                            .map(|n| StepNote {
                                beat: n.beat,
                                pitch: n.pitch,
                                velocity: n.velocity,
                                length: n.length,
                                channel: n.channel.min(15),
                                off_velocity: n.off_velocity.min(127),
                            })
                            .collect();
                    }
                });
            self.piano_rect = Some(piano_resp.response.rect);
            if self.piano_resizing {
                self.ext.layout.piano_height =
                    gui_layout::clamp_piano_height(piano_resp.response.rect.height());
                if !ctx.input(|i| i.pointer.any_down()) {
                    self.piano_resizing = false;
                    self.ext.persist();
                }
            }
        }

        for track in &self.tracks {
            if !self.peaks.contains_key(&track.source) {
                if let Some(wav) = load_source(&track.source) {
                    let ch = wav.channels.max(1) as usize;
                    let frames = wav.frames();
                    let buckets = 256usize;
                    let mut peaks = vec![0.0f32; buckets];
                    for (b, slot) in peaks.iter_mut().enumerate() {
                        let start = b * frames / buckets;
                        let end = ((b + 1) * frames / buckets).max(start + 1).min(frames);
                        let mut peak = 0.0f32;
                        for f in start..end {
                            for c in 0..ch {
                                peak = peak.max(wav.samples[f * ch + c].abs());
                            }
                        }
                        *slot = peak;
                    }
                    self.peaks.insert(track.source.clone(), peaks);
                }
            }
        }

        if let Some(payload) = egui::DragAndDrop::payload::<String>(ctx) {
            if let Some(pos) = ctx.input(|i| i.pointer.latest_pos()) {
                let name = std::path::Path::new(payload.as_str())
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| (*payload).clone());
                egui::Area::new(egui::Id::new("explorer-drag-ghost"))
                    .fixed_pos(pos + egui::vec2(12.0, 12.0))
                    .order(egui::Order::Tooltip)
                    .show(ctx, |ui| {
                        egui::Frame::new()
                            .fill(gui_theme::palette().sunken)
                            .stroke(egui::Stroke::new(
                                1.0_f32,
                                gui_theme::remap(egui::Color32::from_gray(120)),
                            ))
                            .inner_margin(egui::Margin::symmetric(6, 2))
                            .show(ui, |ui| {
                                ui.label(name);
                            });
                    });
            }
            if ctx.input(|i| i.pointer.any_released()) {
                let path = (*payload).clone();
                let pos = ctx.input(|i| i.pointer.latest_pos());
                let over_timeline = match (pos, self.timeline_rect) {
                    (Some(pos), Some(rect)) => rect.contains(pos),
                    _ => true,
                };
                if is_explorer_media(&path) && over_timeline {
                    self.explorer_selected = Some(path.clone());
                    match pos.and_then(|p| self.drop_target_at(p)) {
                        Some(Some((ti, beat))) => {
                            let ti = if ti == usize::MAX {
                                self.tracks.len()
                            } else {
                                ti
                            };
                            self.add_media_at(&path, Some((ti, beat)));
                        }
                        _ => {
                            self.status =
                                "Drop on a track row (or below the last track) to add media".into()
                        }
                    }
                }
            }
        }
        // Right-drag from Explorer: release over the timeline opens
        // the drop-type menu; a plain right-click still opens the
        // context menu (handled in the file list).
        if let Some((path, start)) = self.explorer_right_drag.clone() {
            if ctx.input(|i| i.pointer.button_released(egui::PointerButton::Secondary)) {
                self.explorer_right_drag = None;
                if let Some(pos) = ctx.input(|i| i.pointer.latest_pos()) {
                    let moved = pos.distance(start) > 8.0;
                    let over_timeline = self
                        .timeline_rect
                        .map(|rect| rect.contains(pos))
                        .unwrap_or(true);
                    if moved && over_timeline && alkali_project::is_legacy_project_path(&path) {
                        self.open_project_path(path.clone());
                    } else if moved && over_timeline {
                        self.ctx_menu = None;
                        // Remember drop track/beat for the choice handler.
                        if let Some(Some((ti, beat))) = self.drop_target_at(pos) {
                            let ti = if ti == usize::MAX {
                                self.tracks.len()
                            } else {
                                ti
                            };
                            ctx.data_mut(|d| {
                                d.insert_temp(egui::Id::new("drop-target"), (ti, beat))
                            });
                        }
                        self.drop_choice
                            .open_at(pos, std::path::PathBuf::from(path));
                    }
                }
            }
        }
        // Load video thumbnails once per source (ffmpeg; empty = placeholder).
        let video_sources: Vec<String> = self
            .tracks
            .iter()
            .filter(|tr| tr.kind == "video" && !self.video_thumbs.contains_key(&tr.source))
            .map(|tr| tr.source.clone())
            .collect();
        for source in video_sources {
            let thumbs = extract_video_thumbs(ctx, &source);
            self.video_thumbs.insert(source, thumbs);
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(gui_theme::palette().face))
            .show_inside(root_ui, |ui| {
                let pal = gui_theme::palette();
                let light = !pal.dark;
                self.timeline_rect = Some(ui.max_rect());
                let header_w = gui_layout::clamp_header_width(self.ext.layout.track_header_width);
                let avail = ui.available_size();
                let grid_w = (avail.x - header_w).max(120.0);
                self.last_grid_w = grid_w;
                let total_beats = self.project_beats();
                // NaN/inf view state survives clamp/max and would
                // stick the timeline blank forever; repair it here.
                if !self.zoom.is_finite() {
                    self.zoom = 1.0;
                }
                self.zoom = self.zoom.clamp(0.2, 16.0);
                if !self.view_start.is_finite() {
                    self.view_start = 0.0;
                }
                self.view_start = self.view_start.clamp(0.0, total_beats);
                if !self.cursor_beat.is_finite() {
                    self.cursor_beat = 0.0;
                }
                self.cursor_beat = self.cursor_beat.clamp(0.0, total_beats);
                if !self.track_scroll.is_finite() {
                    self.track_scroll = 0.0;
                }
                let px_per_beat = 10.1 * self.zoom.max(0.05);
                let view_start = self.view_start;
                let per_bar = ((self.time_sig_num * 4) / self.time_sig_den.max(1)).max(1) as f32;
                // Per-track row heights (collapsed = 24 pitch).
                self.collapsed_tracks.resize(self.tracks.len(), false);
                self.fader_modes.resize(self.tracks.len(), 0);
                let row_heights: Vec<f32> = (0..self.tracks.len())
                    .map(|i| {
                        let kind = self.tracks[i].kind.as_str();
                        if (kind == "bus" && !self.show_bus_tracks)
                            || (kind == "video" && !self.show_video_track)
                        {
                            0.0
                        } else if self.collapsed_tracks[i] {
                            24.0
                        } else if self.tracks[i].row_height > 0.0 {
                            gui_layout::clamp_row_height(self.tracks[i].row_height)
                        } else {
                            gui_layout::clamp_row_height(self.track_height)
                        }
                    })
                    .collect();
                let tracks_h: f32 = row_heights.iter().sum();
                let (rect, _resp) = ui.allocate_exact_size(avail, egui::Sense::hover());
                let painter = ui.painter_at(rect);
                let grid_x = rect.left() + header_w;
                let readout_h = 38.0f32;
                let grid_y = rect.top() + readout_h;
                let master_h = 46.0f32;
                let master_y = (rect.bottom() - master_h).max(grid_y + tracks_h);
                let ink = pal.text;
                let panel_bg = pal.face;
                let empty_bg = pal.empty_bg;
                let grid_col = pal.separator;
                let beat = self.playhead_beat();
                let secs = beat_to_seconds(&self.play_markers, self.bpm, beat);
                // --- Readout band (left 258px) + ruler ---
                painter.rect_filled(
                    egui::Rect::from_min_size(rect.left_top(), egui::vec2(header_w, readout_h)),
                    0.0,
                    panel_bg,
                );
                let (show_pos, goto_w) = gui_layout::readout_layout(header_w);
                painter.text(
                    egui::pos2(rect.left() + 10.0, rect.top() + 8.0),
                    egui::Align2::LEFT_TOP,
                    fmt_time(secs),
                    bold_font(if show_pos { 20.0 } else { 16.0 }),
                    ink,
                );
                if self.goto_focus {
                    // Ctrl+G: inline position edit in the readout (53).
                    let edit_rect = egui::Rect::from_min_size(
                        egui::pos2(rect.left() + header_w - goto_w - 4.0, rect.top() + 5.0),
                        egui::vec2(goto_w, 24.0),
                    );
                    let resp = ui.put(
                        edit_rect,
                        egui::TextEdit::singleline(&mut self.goto_beat)
                            .font(egui::FontId::proportional(16.0)),
                    );
                    resp.request_focus();
                    if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        let parsed = if self.goto_time_mode {
                            self.goto_beat
                                .trim()
                                .parse::<f64>()
                                .map(|secs| (secs * self.bpm / 60.0) as f32)
                                .map_err(|e| e.to_string())
                        } else {
                            gui_dialogs::parse_position_beats(
                                &self.goto_beat,
                                self.per_bar() as f64,
                            )
                            .map(|b| b as f32)
                        };
                        match parsed {
                            Ok(value) => {
                                self.cursor_beat = value.clamp(0.0, self.project_beats());
                                self.status = format!(
                                    "Cursor at {}",
                                    fmt_pos(self.cursor_beat, self.time_sig_num, self.time_sig_den)
                                );
                            }
                            Err(e) => self.status = format!("Go to: {e}"),
                        }
                        self.goto_focus = false;
                    } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        self.goto_focus = false;
                    }
                } else if show_pos {
                    painter.text(
                        egui::pos2(rect.left() + header_w - 86.0, rect.top() + 10.0),
                        egui::Align2::LEFT_TOP,
                        if self.show_timecode {
                            self.ruler_readout_c(beat)
                        } else {
                            fmt_pos(beat, self.time_sig_num, self.time_sig_den)
                        },
                        bold_font(16.0),
                        ink,
                    );
                }
                // Ruler background: loop/marker bar 9px + beat ruler 16px.
                // Loop bar 9px at readout+11, beat ruler 17px below
                // it, 1px divider, then track rows (reference guides
                // relative to the readout band top).
                let loop_bar = egui::Rect::from_min_max(
                    egui::pos2(grid_x, rect.top() + 13.0),
                    egui::pos2(rect.right(), rect.top() + 22.0),
                );
                let ruler = egui::Rect::from_min_max(
                    egui::pos2(grid_x, rect.top() + 22.0),
                    egui::pos2(rect.right(), rect.top() + 37.0),
                );
                painter.rect_filled(loop_bar, 0.0, pal.ruler_bg);
                painter.rect_filled(ruler, 0.0, pal.ruler_bg);
                // Loop region shading + yellow triangle handles (loop bar only).
                let lx = grid_x + (self.loop_region.0 - view_start) * px_per_beat;
                let rx = grid_x + (self.loop_region.1 - view_start) * px_per_beat;
                if rx > grid_x && lx < rect.right() {
                    painter.rect_filled(
                        egui::Rect::from_min_max(
                            egui::pos2(lx.max(grid_x), loop_bar.top()),
                            egui::pos2(rx.min(rect.right()), loop_bar.bottom()),
                        ),
                        0.0,
                        gui_theme::remap(egui::Color32::from_rgb(160, 160, 160)),
                    );
                    for hx in [lx, rx] {
                        if hx >= grid_x && hx <= rect.right() {
                            painter.add(egui::Shape::convex_polygon(
                                vec![
                                    egui::pos2(hx, loop_bar.top()),
                                    egui::pos2(hx + 7.0, loop_bar.top()),
                                    egui::pos2(hx, loop_bar.bottom()),
                                ],
                                egui::Color32::from_rgb(249, 244, 0),
                                egui::Stroke::new(0.5_f32, egui::Color32::BLACK),
                            ));
                        }
                    }
                }
                // Marker flags in the loop bar.
                for (i, m) in self.markers.iter().enumerate() {
                    let x = grid_x + (m - view_start) * px_per_beat;
                    if x < grid_x || x > rect.right() {
                        continue;
                    }
                    let col = if i % 2 == 0 {
                        egui::Color32::from_rgb(84, 158, 101)
                    } else {
                        egui::Color32::from_rgb(219, 142, 87)
                    };
                    painter.rect_filled(
                        egui::Rect::from_min_size(
                            egui::pos2(x, loop_bar.top()),
                            egui::vec2(8.0, 9.0),
                        ),
                        0.0,
                        col,
                    );
                    painter.text(
                        egui::pos2(x + 1.0, loop_bar.top()),
                        egui::Align2::LEFT_TOP,
                        format!("{}", i + 1),
                        egui::FontId::proportional(8.0),
                        egui::Color32::WHITE,
                    );
                    if let Some((_, name)) = self.wire.marker_names.iter().find(|(b, _)| b == m) {
                        painter.text(
                            egui::pos2(x + 10.0, loop_bar.top()),
                            egui::Align2::LEFT_TOP,
                            name,
                            egui::FontId::proportional(8.0),
                            ink,
                        );
                    }
                }
                for m in self.time_markers.iter().chain(self.command_markers.iter()) {
                    let x = grid_x + (m - view_start) * px_per_beat;
                    if x >= grid_x && x <= rect.right() {
                        painter.line_segment(
                            [egui::pos2(x, loop_bar.top()), egui::pos2(x, ruler.bottom())],
                            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(219, 142, 87)),
                        );
                    }
                }
                // Beat ruler ticks + bar labels, or the selected
                // time-ruler format when Show Time Ruler is on.
                let first_beat = view_start.floor() as i32;
                let last_beat = (view_start + grid_w / px_per_beat).ceil() as i32;
                if self.show_timecode {
                    self.draw_time_ruler_c(ui, ruler, view_start, px_per_beat);
                } else {
                    // Beat ruler ticks + bar labels (1.1 5.1 9.1 ... every 4 bars).
                    for b in first_beat..=last_beat {
                        if b < 0 {
                            continue;
                        }
                        let x = grid_x + (b as f32 - view_start) * px_per_beat;
                        let is_bar = (b as f32) % per_bar == 0.0;
                        let tick_h = if is_bar { 6.0 } else { 3.0 };
                        painter.line_segment(
                            [
                                egui::pos2(x, ruler.bottom() - tick_h),
                                egui::pos2(x, ruler.bottom()),
                            ],
                            egui::Stroke::new(
                                1.0_f32,
                                gui_theme::remap(egui::Color32::from_gray(100)),
                            ),
                        );
                        let bar_no = (b as f32 / per_bar) as i32;
                        if is_bar && (bar_no % 4 == 0 || px_per_beat > 25.0) {
                            painter.text(
                                egui::pos2(x + 2.0, ruler.top() + 1.0),
                                egui::Align2::LEFT_TOP,
                                if self.show_timecode {
                                    fmt_time(b as f64 * 60.0 / self.bpm)
                                } else {
                                    format!("{}.1", bar_no + 1)
                                },
                                egui::FontId::proportional(9.0),
                                ink,
                            );
                        }
                    }
                }
                painter.line_segment(
                    [
                        egui::pos2(rect.left(), grid_y - 1.0),
                        egui::pos2(rect.right(), grid_y - 1.0),
                    ],
                    egui::Stroke::new(1.0_f32, pal.border_mid),
                );
                // --- Timeline background ---
                // Track rows area.
                painter.rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(grid_x, grid_y),
                        egui::pos2(rect.right(), grid_y + tracks_h),
                    ),
                    0.0,
                    panel_bg,
                );
                // Empty area below tracks.
                if master_y > grid_y + tracks_h {
                    painter.rect_filled(
                        egui::Rect::from_min_max(
                            egui::pos2(grid_x, grid_y + tracks_h),
                            egui::pos2(rect.right(), master_y),
                        ),
                        0.0,
                        empty_bg,
                    );
                    painter.rect_filled(
                        egui::Rect::from_min_max(
                            egui::pos2(rect.left(), grid_y + tracks_h),
                            egui::pos2(grid_x, master_y),
                        ),
                        0.0,
                        panel_bg,
                    );
                }
                // Time selection shading.
                if let Some((a, b)) = self.time_selection {
                    let x1 = grid_x + (a - view_start) * px_per_beat;
                    let x2 = grid_x + (b - view_start) * px_per_beat;
                    painter.rect_filled(
                        egui::Rect::from_min_max(
                            egui::pos2(x1.max(grid_x), grid_y),
                            egui::pos2(x2.min(rect.right()), master_y),
                        ),
                        0.0,
                        egui::Color32::from_rgba_unmultiplied(137, 189, 230, 90),
                    );
                }
                // Grid lines.
                for b in first_beat..=last_beat {
                    if b < 0 {
                        continue;
                    }
                    let x = grid_x + (b as f32 - view_start) * px_per_beat;
                    if x < grid_x || x > rect.right() {
                        continue;
                    }
                    let is_bar = (b as f32) % per_bar == 0.0;
                    if is_bar || px_per_beat > 22.0 {
                        painter.line_segment(
                            [egui::pos2(x, grid_y), egui::pos2(x, master_y + master_h)],
                            egui::Stroke::new(1.0_f32, grid_col),
                        );
                    }
                }
                // --- Track rows + headers (vertical scroll offset) ---
                let max_scroll = (tracks_h - (master_y - grid_y)).max(0.0);
                self.track_scroll = self.track_scroll.clamp(0.0, max_scroll);
                let painter = painter.with_clip_rect(egui::Rect::from_min_max(
                    egui::pos2(rect.left(), grid_y),
                    egui::pos2(rect.right(), master_y),
                ));
                let mut row_tops: Vec<f32> = Vec::new();
                let bus_names: Vec<(usize, String)> = self
                    .tracks
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| t.kind == "bus")
                    .map(|(i, t)| (i, t.name.clone()))
                    .collect();
                let mut y = grid_y - self.track_scroll;
                for (ti, track) in self.tracks.iter_mut().enumerate() {
                    let row_h = row_heights[ti];
                    row_tops.push(y);
                    if row_h <= 0.0 {
                        continue;
                    }
                    let collapsed = self.collapsed_tracks[ti];
                    let selected_track = ti == self.current_track;
                    let header_bg = if selected_track {
                        pal.selection_soft
                    } else {
                        pal.face
                    };
                    painter.rect_filled(
                        egui::Rect::from_min_size(
                            egui::pos2(rect.left(), y),
                            egui::vec2(header_w, row_h),
                        ),
                        0.0,
                        header_bg,
                    );
                    painter.rect_stroke(
                        egui::Rect::from_min_size(
                            egui::pos2(rect.left(), y),
                            egui::vec2(header_w, row_h),
                        ),
                        0.0,
                        egui::Stroke::new(1.0_f32, pal.separator),
                        egui::StrokeKind::Inside,
                    );
                    let header_resp = ui.interact(
                        egui::Rect::from_min_size(
                            egui::pos2(rect.left(), y),
                            egui::vec2(header_w, row_h),
                        ),
                        ui.id().with(("header-ctx", ti)),
                        egui::Sense::click(),
                    );
                    if header_resp.secondary_clicked() {
                        if let Some(pos) = header_resp.interact_pointer_pos() {
                            self.current_track = ti;
                            self.ctx_menu = Some((CtxKind::Track, pos, ti, 0));
                        }
                    }
                    // Minimize / maximize small buttons (left).
                    let min_rect = egui::Rect::from_min_size(
                        egui::pos2(rect.left() + 3.0, y + 4.0),
                        egui::vec2(9.0, 9.0),
                    );
                    let max_rect = egui::Rect::from_min_size(
                        egui::pos2(rect.left() + 3.0, y + 15.0),
                        egui::vec2(9.0, 9.0),
                    );
                    for (r, glyph, tip) in [
                        (min_rect, "\u{2212}", "Minimize Track Height"),
                        (max_rect, "\u{25a1}", "Maximize Track Height"),
                    ] {
                        painter.rect_filled(r, 0.0, panel_bg);
                        painter.rect_stroke(
                            r,
                            0.0,
                            egui::Stroke::new(
                                1.0_f32,
                                gui_theme::remap(egui::Color32::from_gray(140)),
                            ),
                            egui::StrokeKind::Inside,
                        );
                        let resp = indent_btn(
                            ui,
                            &painter,
                            r,
                            ui.id().with(("minmax", ti, glyph)),
                            glyph,
                            8.0,
                            ink,
                            false,
                            tip,
                        );
                        if resp.clicked() {
                            self.collapsed_tracks[ti] = glyph == "\u{2212}";
                            self.current_track = ti;
                        }
                    }
                    // Coloured type/number chip 32x25.
                    let chip_h = if collapsed { 18.0 } else { 25.0 };
                    let chip = egui::Rect::from_min_size(
                        egui::pos2(rect.left() + 15.0, y + 3.0),
                        egui::vec2(32.0, chip_h),
                    );
                    let chip_col =
                        egui::Color32::from_rgb(track.color[0], track.color[1], track.color[2]);
                    painter.rect_filled(chip, 0.0, chip_col);
                    painter.rect_stroke(
                        chip,
                        0.0,
                        egui::Stroke::new(1.0_f32, gui_theme::remap(egui::Color32::from_gray(120))),
                        egui::StrokeKind::Inside,
                    );
                    let chip_label = if track.kind == "bus" {
                        track
                            .name
                            .chars()
                            .last()
                            .map(|c| c.to_string())
                            .unwrap_or_else(|| "A".into())
                    } else {
                        format!("{}", ti + 1)
                    };
                    painter.text(
                        chip.left_top() + egui::vec2(2.0, 1.0),
                        egui::Align2::LEFT_TOP,
                        chip_label,
                        egui::FontId::proportional(9.0),
                        egui::Color32::WHITE,
                    );
                    let kind_glyph = match track.kind.as_str() {
                        "oneshot" => "1",
                        "beatmapped" => "B",
                        "midi" => ph::PIANO_KEYS,
                        "bus" => "A",
                        "video" => "V",
                        _ => ph::REPEAT,
                    };
                    painter.text(
                        chip.center() + egui::vec2(3.0, 2.0),
                        egui::Align2::CENTER_CENTER,
                        kind_glyph,
                        egui::FontId::proportional(14.0),
                        egui::Color32::WHITE,
                    );
                    let chip_resp =
                        ui.interact(chip, ui.id().with(("chip", ti)), egui::Sense::click());
                    if chip_resp
                        .clone()
                        .on_hover_text(format!("{} ({})", track.name, track.kind))
                        .double_clicked()
                    {
                        self.current_track = ti;
                        self.show_track_props = true;
                        self.dock_open[0] = true;
                    } else if chip_resp.clicked() {
                        self.current_track = ti;
                    }
                    // Track name (inline rename on double-click).
                    let name_x = rect.left() + 51.0;
                    let name_w = (header_w - 162.0).clamp(44.0, 260.0);
                    let name_rect = egui::Rect::from_min_size(
                        egui::pos2(name_x, y + 2.0),
                        egui::vec2(name_w, 16.0),
                    );
                    if self.renaming_track == Some(ti) {
                        let mut edit_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(name_rect)
                                .layout(egui::Layout::left_to_right(egui::Align::Center)),
                        );
                        let resp = edit_ui.add(
                            egui::TextEdit::singleline(&mut track.name)
                                .font(egui::FontId::proportional(11.0))
                                .desired_width(name_w)
                                .margin(egui::Margin::ZERO),
                        );
                        if !resp.has_focus() && self.renaming_track == Some(ti) {
                            resp.request_focus();
                        }
                        if resp.lost_focus() || edit_ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            self.renaming_track = None;
                        }
                    } else {
                        let mut name = track.name.clone();
                        while name.chars().count() > ((name_w / 6.5) as usize).max(4) {
                            name.pop();
                        }
                        if name.len() < track.name.len() {
                            name.push_str("..");
                        }
                        if selected_track {
                            painter.rect_filled(
                                egui::Rect::from_min_size(
                                    egui::pos2(name_x - 2.0, y + 2.0),
                                    egui::vec2(name_w, 16.0),
                                ),
                                0.0,
                                pal.sunken,
                            );
                        }
                        painter.text(
                            egui::pos2(name_x, y + 4.0),
                            egui::Align2::LEFT_TOP,
                            &name,
                            egui::FontId::proportional(11.0),
                            ink,
                        );
                        let name_resp = ui.interact(
                            name_rect,
                            ui.id().with(("tname", ti)),
                            egui::Sense::click(),
                        );
                        if name_resp.secondary_clicked() {
                            if let Some(pos) = name_resp.interact_pointer_pos() {
                                self.current_track = ti;
                                self.ctx_menu = Some((CtxKind::Track, pos, ti, 0));
                            }
                        } else if name_resp
                            .clone()
                            .on_hover_text(&track.name)
                            .double_clicked()
                        {
                            self.current_track = ti;
                            self.renaming_track = Some(ti);
                        } else if name_resp.clicked() {
                            self.current_track = ti;
                        }
                    }
                    // FX / bus selector / mute / solo cluster.
                    let fx_rect = egui::Rect::from_min_size(
                        egui::pos2(rect.left() + header_w - 100.0, y + 3.0),
                        egui::vec2(15.0, 15.0),
                    );
                    {
                        let _ = &track.kind;
                        painter.rect_filled(fx_rect, 0.0, panel_bg);
                        painter.rect_stroke(
                            fx_rect,
                            0.0,
                            egui::Stroke::new(
                                1.0_f32,
                                gui_theme::remap(egui::Color32::from_gray(140)),
                            ),
                            egui::StrokeKind::Inside,
                        );
                        if indent_btn(
                            ui,
                            &painter,
                            fx_rect,
                            ui.id().with(("fx", ti)),
                            ph::FADERS,
                            12.0,
                            ink,
                            false,
                            "Track FX\u{2026}",
                        )
                        .clicked()
                        {
                            self.current_track = ti;
                            self.show_plugin_chooser = true;
                        }
                    }
                    let bus_rect = egui::Rect::from_min_size(
                        egui::pos2(rect.left() + header_w - 82.0, y + 3.0),
                        egui::vec2(28.0, 15.0),
                    );
                    let bus_label = if track.kind == "midi" {
                        format!("{}{}", ph::PIANO_KEYS, track.midi_channel.max(0) + 1)
                    } else if track.bus_target >= 0 {
                        let letter = bus_names
                            .iter()
                            .position(|(i, _)| *i == track.bus_target as usize)
                            .map(|n| ((b'A' + (n % 26) as u8) as char).to_string())
                            .unwrap_or_else(|| "?".into());
                        format!("{}{}", ph::SPEAKER_HIGH, letter)
                    } else {
                        format!("{}\u{25be}", ph::SPEAKER_HIGH)
                    };
                    let bus_resp = indent_btn(
                        ui,
                        &painter,
                        bus_rect,
                        ui.id().with(("bus", ti)),
                        &bus_label,
                        10.0,
                        if light {
                            egui::Color32::from_rgb(0, 128, 0)
                        } else {
                            egui::Color32::from_rgb(120, 220, 120)
                        },
                        self.bus_menu_track == Some(ti),
                        "Bus assignment — click to choose send target",
                    );
                    if bus_resp.clicked() {
                        self.current_track = ti;
                        self.bus_menu_track = if self.bus_menu_track == Some(ti) {
                            None
                        } else {
                            Some(ti)
                        };
                    }
                    if self.bus_menu_track == Some(ti) {
                        let mut choice: Option<Option<i32>> = None;
                        egui::Area::new(egui::Id::new(("bus-menu", ti)))
                            .fixed_pos(egui::pos2(bus_rect.left(), bus_rect.bottom() + 2.0))
                            .order(egui::Order::Foreground)
                            .show(ui.ctx(), |ui| {
                                gui_dialogs::dialog_frame().show(ui, |ui| {
                                    ui.set_width(180.0);
                                    if ui
                                        .selectable_label(track.bus_target < 0, "Shared reverb")
                                        .clicked()
                                    {
                                        choice = Some(Some(-1));
                                    }
                                    for (bi, name) in &bus_names {
                                        if ui
                                            .selectable_label(
                                                track.bus_target == *bi as i32,
                                                name,
                                            )
                                            .clicked()
                                        {
                                            choice = Some(Some(*bi as i32));
                                        }
                                    }
                                    if bus_names.is_empty() {
                                        ui.weak("No bus tracks (Insert > Bus)");
                                    }
                                    if ui.button("Bus send fader").clicked() {
                                        choice = Some(None);
                                    }
                                });
                            });
                        if let Some(choice) = choice {
                            self.bus_menu_track = None;
                            match choice {
                                Some(target) => {
                                    track.bus_target = target;
                                    self.status = if target < 0 {
                                        format!("{} sends to shared reverb", track.name)
                                    } else {
                                        format!("{} sends to bus {}", track.name, target + 1)
                                    };
                                }
                                None => self.fader_modes[ti] = 2,
                            }
                        }
                    }
                    // Mute (circle-slash, yellow when active).
                    let mute_rect = egui::Rect::from_min_size(
                        egui::pos2(rect.left() + header_w - 44.0, y + 3.0),
                        egui::vec2(15.0, 15.0),
                    );
                    if indent_btn(
                        ui,
                        &painter,
                        mute_rect,
                        ui.id().with(("mute", ti)),
                        ph::PROHIBIT,
                        13.0,
                        if track.muted {
                            egui::Color32::from_rgb(255, 255, 0)
                        } else {
                            ink
                        },
                        track.muted,
                        "Mute (Z)",
                    )
                    .clicked()
                    {
                        track.muted = !track.muted;
                        self.current_track = ti;
                        self.status = format!(
                            "{} {}",
                            track.name,
                            if track.muted { "muted" } else { "unmuted" }
                        );
                    }
                    // Solo (!, magenta when active).
                    let solo_rect = egui::Rect::from_min_size(
                        egui::pos2(rect.left() + header_w - 24.0, y + 3.0),
                        egui::vec2(12.0, 15.0),
                    );
                    if indent_btn(
                        ui,
                        &painter,
                        solo_rect,
                        ui.id().with(("solo", ti)),
                        "!",
                        12.0,
                        if track.solo {
                            egui::Color32::from_rgb(204, 51, 255)
                        } else {
                            ink
                        },
                        track.solo,
                        "Solo (X)",
                    )
                    .clicked()
                    {
                        track.solo = !track.solo;
                        self.current_track = ti;
                        self.status = format!(
                            "{} solo {}",
                            track.name,
                            if track.solo { "on" } else { "off" }
                        );
                    }
                    // Second row: fader mode + readout + slider, at the
                    // reference guides: caret x62, "Vol:" x78, readout
                    // right-aligned to x154, groove x162..246 centred
                    // on y+33, thumb 12x18.
                    if !collapsed {
                        let mode = self.fader_modes[ti];
                        let mode_label = ["Vol:", "Pan:", "Bus:"][mode as usize];
                        painter.text(
                            egui::pos2(rect.left() + 62.0, y + 27.0),
                            egui::Align2::LEFT_TOP,
                            ph::CARET_DOWN,
                            egui::FontId::proportional(9.0),
                            ink,
                        );
                        painter.text(
                            egui::pos2(rect.left() + 78.0, y + 26.0),
                            egui::Align2::LEFT_TOP,
                            mode_label,
                            egui::FontId::proportional(11.0),
                            ink,
                        );
                        let mode_rect = egui::Rect::from_min_size(
                            egui::pos2(rect.left() + 58.0, y + 24.0),
                            egui::vec2(46.0, 18.0),
                        );
                        if ui
                            .interact(mode_rect, ui.id().with(("fmode", ti)), egui::Sense::click())
                            .on_hover_text("Multipurpose fader mode (click to cycle Vol/Pan/Bus)")
                            .clicked()
                        {
                            self.fader_modes[ti] = (mode + 1) % 3;
                        }
                        let readout = match mode {
                            1 => format!(
                                "{:.0}",
                                env_at(&track.pan_env, self.cursor_beat, 0.0) * 100.0
                            ),
                            2 => format!("{:.0}%", track.bus_send * 100.0),
                            _ => {
                                if track.kind == "midi" {
                                    format!("{:.0}", 20.0 * track.volume.max(0.001).log10())
                                } else {
                                    format!("{} dB", db_label(track.volume))
                                }
                            }
                        };
                        let groove_l = rect.left() + (header_w - 96.0).clamp(104.0, 320.0);
                        let groove_r = rect.left() + header_w - 12.0;
                        painter.text(
                            egui::pos2(groove_l - 8.0, y + 26.0),
                            egui::Align2::RIGHT_TOP,
                            readout,
                            egui::FontId::proportional(11.0),
                            ink,
                        );
                        // Groove + thumb, custom-drawn so the thumb
                        // centre lands on the measured taper position.
                        let frac = match mode {
                            1 => (env_at(&track.pan_env, self.cursor_beat, 0.0) + 1.0) / 2.0,
                            2 => track.bus_send.clamp(0.0, 1.0),
                            _ => volume_to_fader_pos(track.volume),
                        };
                        painter.line_segment(
                            [
                                egui::pos2(groove_l, y + 33.0),
                                egui::pos2(groove_r, y + 33.0),
                            ],
                            egui::Stroke::new(
                                4.0_f32,
                                gui_theme::remap(egui::Color32::from_rgb(208, 208, 208)),
                            ),
                        );
                        let thumb = egui::Rect::from_center_size(
                            egui::pos2(groove_l + frac.clamp(0.0, 1.0) * (groove_r - groove_l), y + 33.0),
                            egui::vec2(12.0, 18.0),
                        );
                        painter.rect_filled(thumb, 0.0, pal.face);
                        painter.rect_stroke(
                            thumb,
                            0.0,
                            egui::Stroke::new(
                                1.0_f32,
                                gui_theme::remap(egui::Color32::from_gray(100)),
                            ),
                            egui::StrokeKind::Inside,
                        );
                        painter.line_segment(
                            [
                                egui::pos2(thumb.center().x, thumb.top() + 1.0),
                                egui::pos2(thumb.center().x, thumb.bottom() - 1.0),
                            ],
                            egui::Stroke::new(
                                1.0_f32,
                                gui_theme::remap(egui::Color32::from_gray(160)),
                            ),
                        );
                        let slider_rect = egui::Rect::from_min_max(
                            egui::pos2(groove_l - 6.0, y + 24.0),
                            egui::pos2(groove_r + 6.0, y + 42.0),
                        );
                        let resp = ui
                            .interact(
                                slider_rect,
                                ui.id().with(("hfader", ti)),
                                egui::Sense::click_and_drag(),
                            )
                            .on_hover_text("Multipurpose fader");
                        if resp.double_clicked() {
                            match mode {
                                1 => {
                                    let old = env_at(&track.pan_env, self.cursor_beat, 0.0);
                                    for pt in &mut track.pan_env {
                                        pt.1 = (pt.1 - old).clamp(-1.0, 1.0);
                                    }
                                }
                                2 => track.bus_send = 1.0,
                                _ => track.volume = 1.0,
                            }
                        } else if resp.dragged() || resp.clicked() {
                            if let Some(pos) = resp.interact_pointer_pos() {
                                let f = ((pos.x - groove_l) / (groove_r - groove_l))
                                    .clamp(0.0, 1.0);
                                match mode {
                                    1 => {
                                        let pan = f * 2.0 - 1.0;
                                        let old =
                                            env_at(&track.pan_env, self.cursor_beat, 0.0);
                                        if track.pan_env.is_empty() {
                                            track.pan_env = vec![
                                                EnvPoint::new(0.0, pan),
                                                EnvPoint::new(total_beats, pan),
                                            ];
                                        } else {
                                            for pt in &mut track.pan_env {
                                                pt.1 =
                                                    (pt.1 + pan - old).clamp(-1.0, 1.0);
                                            }
                                        }
                                    }
                                    2 => track.bus_send = f,
                                    _ => track.volume = fader_pos_to_volume(f),
                                }
                            }
                        }
                    }

                    // --- Events: track-colour fill, white waveform
                    // (MIDI events stay white with coloured note marks) ---
                    for (ei, ev) in track.events.iter().enumerate() {
                        let (start, len) = (ev.start, ev.length);
                        let ex = grid_x + (start - view_start) * px_per_beat;
                        let ew = len * px_per_beat;
                        if ex + ew < grid_x || ex > rect.right() {
                            continue;
                        }
                        let ev_rect = egui::Rect::from_min_size(
                            egui::pos2(ex, y + 2.0),
                            egui::vec2(ew.max(4.0), (row_h - 4.0).max(8.0)),
                        );
                        let base =
                            egui::Color32::from_rgb(track.color[0], track.color[1], track.color[2]);
                        let is_selected = self.selected == Some((ti, ei))
                            || self.selected_events.contains(&(ti, ei));
                        let ev_bg = if track.kind == "midi" {
                            if is_selected {
                                pal.selection_soft
                            } else {
                                pal.sunken
                            }
                        } else if is_selected {
                            // 50% white blend, as observed in the reference.
                            egui::Color32::from_rgb(
                                ((base.r() as u16 + 255) / 2) as u8,
                                ((base.g() as u16 + 255) / 2) as u8,
                                ((base.b() as u16 + 255) / 2) as u8,
                            )
                        } else if track.muted {
                            base.gamma_multiply(0.55)
                        } else {
                            base
                        };
                        painter.rect_filled(ev_rect, 0.0, ev_bg);
                        painter.rect_stroke(
                            ev_rect,
                            0.0,
                            egui::Stroke::new(
                                1.0_f32,
                                if track.muted {
                                    base.gamma_multiply(0.4)
                                } else {
                                    base
                                },
                            ),
                            egui::StrokeKind::Inside,
                        );
                        if track.kind == "video" {
                            match self.video_thumbs.get(&track.source) {
                                Some(thumbs) if !thumbs.is_empty() => {
                                    let tw = ev_rect.height() * 16.0 / 9.0;
                                    let mut x = ev_rect.left();
                                    let mut i = 0;
                                    while x < ev_rect.right() {
                                        let thumb = &thumbs[i % thumbs.len()];
                                        let r = egui::Rect::from_min_size(
                                            egui::pos2(x, ev_rect.top()),
                                            egui::vec2(
                                                tw.min(ev_rect.right() - x),
                                                ev_rect.height(),
                                            ),
                                        );
                                        painter.image(
                                            thumb.id(),
                                            r,
                                            egui::Rect::from_min_max(
                                                egui::pos2(0.0, 0.0),
                                                egui::pos2(1.0, 1.0),
                                            ),
                                            egui::Color32::WHITE,
                                        );
                                        x += tw;
                                        i += 1;
                                    }
                                }
                                _ => {
                                    painter.text(
                                        ev_rect.left_top() + egui::vec2(6.0, 6.0),
                                        egui::Align2::LEFT_TOP,
                                        format!("VIDEO {}", track.name),
                                        egui::FontId::proportional(11.0),
                                        ink,
                                    );
                                }
                            }
                        }
                        // Waveform peaks (stereo: two bands), repeated
                        // per loop. Preferences can hide event contents.
                        if self.draw_event_contents {
                            if let Some(peaks) = self.peaks.get(&track.source) {
                                if !peaks.is_empty() && track.kind != "midi" {
                                    let wave_col = if is_selected {
                                        base.gamma_multiply(0.55)
                                    } else {
                                        pal.event_waveform
                                    };
                                    let px_per_peak =
                                        (track.loop_beats * px_per_beat) / peaks.len() as f32;
                                    let reps = (len / track.loop_beats).ceil() as i32;
                                    for band in 0..2 {
                                        let mid_y = ev_rect.top()
                                            + ev_rect.height() * (0.25 + 0.5 * band as f32);
                                        let half = ev_rect.height() * 0.22;
                                        for rep in 0..reps {
                                            for (pi, &peak) in peaks.iter().enumerate() {
                                                let x = ex
                                                    + rep as f32 * track.loop_beats * px_per_beat
                                                    + pi as f32 * px_per_peak;
                                                if x > ex + ew || x < grid_x {
                                                    continue;
                                                }
                                                let h = (peak * half).max(0.5);
                                                painter.line_segment(
                                                    [
                                                        egui::pos2(x, mid_y - h),
                                                        egui::pos2(x, mid_y + h),
                                                    ],
                                                    egui::Stroke::new(1.0_f32, wave_col),
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if track.kind == "midi" {
                            // Note marks on white.
                            let note_col = egui::Color32::from_rgb(124, 118, 52);
                            for n in &track.step_notes {
                                let x = grid_x + (start + n.beat - view_start) * px_per_beat;
                                if x < ev_rect.left() || x > ev_rect.right() {
                                    continue;
                                }
                                let ny = ev_rect.bottom()
                                    - 4.0
                                    - ((n.pitch as f32 - 36.0) / 48.0).clamp(0.0, 1.0)
                                        * (ev_rect.height() - 8.0);
                                painter.rect_filled(
                                    egui::Rect::from_min_size(
                                        egui::pos2(x, ny),
                                        egui::vec2((n.length * px_per_beat).max(2.0), 2.0),
                                    ),
                                    0.0,
                                    note_col,
                                );
                            }
                        }
                        // Loop-repeat notches (triangles top/bottom).
                        let mut tick = start + track.loop_beats;
                        while tick < start + len {
                            let tx = grid_x + (tick - view_start) * px_per_beat;
                            if tx >= grid_x && tx <= rect.right() {
                                for (ty, dir) in [(ev_rect.top(), 1.0f32), (ev_rect.bottom(), -1.0)]
                                {
                                    painter.add(egui::Shape::convex_polygon(
                                        vec![
                                            egui::pos2(tx - 4.0, ty),
                                            egui::pos2(tx + 4.0, ty),
                                            egui::pos2(tx, ty + dir * 5.0),
                                        ],
                                        egui::Color32::WHITE,
                                        egui::Stroke::new(1.0_f32, base),
                                    ));
                                }
                            }
                            tick += track.loop_beats;
                        }
                    }
                    painter.line_segment(
                        [
                            egui::pos2(rect.left(), y + row_h),
                            egui::pos2(rect.right(), y + row_h),
                        ],
                        egui::Stroke::new(1.0_f32, grid_col),
                    );
                    y += row_h;
                }
                // --- Envelope overlays: blue volume / red pan, square points ---
                for (ti, track) in self.tracks.iter().enumerate() {
                    let y = row_tops[ti];
                    let row_h = row_heights[ti];
                    if row_h <= 0.0 {
                        continue;
                    }
                    let show_vol = self.env_mode == EnvMode::Volume
                        || (self.env_mode == EnvMode::None && !track.vol_env.is_empty());
                    let show_pan = self.env_mode == EnvMode::Pan
                        || (self.env_mode == EnvMode::None && !track.pan_env.is_empty());
                    let draw_env = |points: &[EnvPoint],
                                    vmin: f32,
                                    vmax: f32,
                                    vdef: f32,
                                    line_col: egui::Color32,
                                    pt_col: egui::Color32| {
                        if points.is_empty() {
                            return;
                        }
                        let y_of =
                            |v: f32| y + row_h - 4.0 - (v - vmin) / (vmax - vmin) * (row_h - 8.0);
                        let view_end = view_start + grid_w / px_per_beat;
                        if let Some((start_b, end_b)) =
                            gui_ext::envelope_draw_span(points, view_start, view_end)
                        {
                            let steps = (((end_b - start_b) * px_per_beat) as i32).clamp(1, 1024);
                            let mut prev = egui::pos2(
                                grid_x + (start_b - view_start) * px_per_beat,
                                y_of(env_at(points, start_b, vdef)),
                            );
                            for i in 1..=steps {
                                let b = start_b + (end_b - start_b) * i as f32 / steps as f32;
                                let pt = egui::pos2(
                                    grid_x + (b - view_start) * px_per_beat,
                                    y_of(env_at(points, b, vdef)),
                                );
                                painter.line_segment(
                                    [prev, pt],
                                    egui::Stroke::new(1.0_f32, line_col),
                                );
                                prev = pt;
                            }
                        }
                        for point in points {
                            let (b, value) = (point.0, point.1);
                            let cx = grid_x + (b - view_start) * px_per_beat;
                            if cx < grid_x || cx > rect.right() {
                                continue;
                            }
                            let cy = y_of(value);
                            painter.rect_filled(
                                egui::Rect::from_center_size(
                                    egui::pos2(cx, cy),
                                    egui::vec2(7.0, 7.0),
                                ),
                                0.0,
                                pt_col,
                            );
                        }
                    };
                    if show_vol {
                        draw_env(
                            &track.vol_env,
                            0.0,
                            1.5,
                            1.0,
                            self.dialog_state.prefs.envelope_color("Volume"),
                            egui::Color32::from_rgb(0, 0, 255),
                        );
                    }
                    if show_pan {
                        draw_env(
                            &track.pan_env,
                            -1.0,
                            1.0,
                            0.0,
                            self.dialog_state.prefs.envelope_color("Pan"),
                            egui::Color32::from_rgb(255, 0, 0),
                        );
                    }
                    if self.bus_env_visible
                        && self.env_mode == EnvMode::Automation
                        && !track.auto_env.is_empty()
                    {
                        draw_env(
                            &track.auto_env,
                            0.0,
                            1.0,
                            0.5,
                            egui::Color32::from_rgb(0, 160, 0),
                            egui::Color32::from_rgb(0, 128, 0),
                        );
                    }
                    if self.env_mode == EnvMode::Surround && !track.surround_env.is_empty() {
                        draw_env(
                            &track.surround_env,
                            -1.0,
                            1.0,
                            0.0,
                            egui::Color32::from_rgb(160, 0, 200),
                            egui::Color32::from_rgb(128, 0, 160),
                        );
                    }
                }
                let painter = ui.painter_at(rect);
                // --- Master row above transport ---
                painter.rect_filled(
                    egui::Rect::from_min_size(
                        egui::pos2(rect.left(), master_y),
                        egui::vec2(header_w, master_h),
                    ),
                    0.0,
                    panel_bg,
                );
                painter.rect_stroke(
                    egui::Rect::from_min_size(
                        egui::pos2(rect.left(), master_y),
                        egui::vec2(header_w, master_h),
                    ),
                    0.0,
                    egui::Stroke::new(1.0_f32, pal.separator),
                    egui::StrokeKind::Inside,
                );
                painter.rect_filled(
                    egui::Rect::from_min_size(
                        egui::pos2(rect.left() + 15.0, master_y + 3.0),
                        egui::vec2(32.0, 25.0),
                    ),
                    0.0,
                    egui::Color32::from_rgb(143, 148, 170),
                );
                painter.text(
                    egui::pos2(rect.left() + 51.0, master_y + 4.0),
                    egui::Align2::LEFT_TOP,
                    "Master",
                    egui::FontId::proportional(11.0),
                    ink,
                );
                painter.text(
                    egui::pos2(rect.left() + 51.0, master_y + 24.0),
                    egui::Align2::LEFT_TOP,
                    format!("Vol: {} dB", db_label(self.master_volume)),
                    egui::FontId::proportional(11.0),
                    ink,
                );
                let m_mute = egui::Rect::from_min_size(
                    egui::pos2(rect.left() + header_w - 44.0, master_y + 3.0),
                    egui::vec2(15.0, 15.0),
                );
                if indent_btn(
                    ui,
                    &painter,
                    m_mute,
                    ui.id().with("master-mute"),
                    ph::PROHIBIT,
                    13.0,
                    if self.master_muted {
                        egui::Color32::from_rgb(255, 255, 0)
                    } else {
                        ink
                    },
                    self.master_muted,
                    "Mute (Z)",
                )
                .clicked()
                {
                    self.master_muted = !self.master_muted;
                }
                let m_solo = egui::Rect::from_min_size(
                    egui::pos2(rect.left() + header_w - 24.0, master_y + 3.0),
                    egui::vec2(12.0, 15.0),
                );
                if indent_btn(
                    ui,
                    &painter,
                    m_solo,
                    ui.id().with("master-solo"),
                    "!",
                    12.0,
                    if self.master_solo {
                        egui::Color32::from_rgb(204, 51, 255)
                    } else {
                        ink
                    },
                    self.master_solo,
                    "Solo (X)",
                )
                .clicked()
                {
                    self.master_solo = !self.master_solo;
                }
                painter.rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(grid_x, master_y),
                        egui::pos2(rect.right(), master_y + master_h),
                    ),
                    0.0,
                    panel_bg,
                );
                for b in first_beat..=last_beat {
                    if b < 0 || (b as f32) % per_bar != 0.0 {
                        continue;
                    }
                    let x = grid_x + (b as f32 - view_start) * px_per_beat;
                    if x >= grid_x && x <= rect.right() {
                        painter.line_segment(
                            [egui::pos2(x, master_y), egui::pos2(x, master_y + master_h)],
                            egui::Stroke::new(1.0_f32, grid_col),
                        );
                    }
                }
                // Playhead over ruler + tracks + master.
                let px = grid_x + (beat - view_start) * px_per_beat;
                if px >= grid_x && px <= rect.right() {
                    painter.line_segment(
                        [
                            egui::pos2(px, rect.top() + 4.0),
                            egui::pos2(px, master_y + master_h),
                        ],
                        egui::Stroke::new(1.0_f32, pal.playhead),
                    );
                }
                // --- Pointer interaction over the grid ---
                let grid_rect = egui::Rect::from_min_max(
                    egui::pos2(grid_x, grid_y),
                    egui::pos2(rect.right(), (grid_y + tracks_h).max(master_y)),
                );
                self.drop_geometry = Some((
                    grid_x,
                    px_per_beat,
                    view_start,
                    row_tops
                        .iter()
                        .zip(row_heights.iter())
                        .map(|(t, h)| (*t, *h))
                        .collect(),
                    grid_rect,
                ));
                // Paint/select ghost preview while dragging.
                if let Some((dt, ds)) = self.drag_start {
                    if dt < row_tops.len() {
                        if let Some(pos) = ui.input(|i| i.pointer.latest_pos()) {
                            let cur = view_start + (pos.x - grid_x) / px_per_beat;
                            let (a, b) = if ds <= cur { (ds, cur) } else { (cur, ds) };
                            let ghost = egui::Rect::from_min_max(
                                egui::pos2(
                                    grid_x + (a - view_start) * px_per_beat,
                                    row_tops[dt] + 2.0,
                                ),
                                egui::pos2(
                                    grid_x + (b - view_start) * px_per_beat,
                                    row_tops[dt] + row_heights[dt] - 2.0,
                                ),
                            );
                            painter.rect_filled(
                                ghost,
                                0.0,
                                egui::Color32::from_rgba_unmultiplied(80, 140, 220, 90),
                            );
                            painter.rect_stroke(
                                ghost,
                                0.0,
                                egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(40, 90, 180)),
                                egui::StrokeKind::Inside,
                            );
                        }
                    }
                }
                let response = ui.interact(
                    grid_rect,
                    ui.id().with("grid"),
                    egui::Sense::click_and_drag(),
                );
                let ruler_resp = ui.interact(
                    egui::Rect::from_min_max(loop_bar.left_top(), ruler.right_bottom()),
                    ui.id().with("ruler"),
                    egui::Sense::click_and_drag(),
                );
                if ruler_resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                }
                if let Some(pos) = ruler_resp.interact_pointer_pos() {
                    let raw = view_start + (pos.x - grid_x) / px_per_beat;
                    let snapped = if self.snap_enabled {
                        self.snap_beat_app(raw, total_beats)
                    } else {
                        raw.clamp(0.0, total_beats)
                    };
                    if ruler_resp.drag_started() && pos.y <= loop_bar.bottom() {
                        let lx2 = grid_x + (self.loop_region.0 - view_start) * px_per_beat;
                        let rx2 = grid_x + (self.loop_region.1 - view_start) * px_per_beat;
                        self.loop_drag_before =
                            Some((self.loop_region.0, self.loop_region.1, self.loop_enabled));
                        self.loop_drag =
                            Some(match gui_parity::loop_bar_hit(pos, loop_bar, lx2, rx2) {
                                gui_parity::LoopHit::StartHandle => LoopDrag::Start,
                                gui_parity::LoopHit::EndHandle => LoopDrag::End,
                                _ => LoopDrag::New(snapped),
                            });
                    }
                    if ruler_resp.dragged() {
                        let min_len = self.grid_snap.max(0.0625);
                        match self.loop_drag {
                            Some(LoopDrag::Start) => {
                                self.loop_region.0 = snapped
                                    .clamp(0.0, (self.loop_region.1 - min_len).max(0.0));
                            }
                            Some(LoopDrag::End) => {
                                self.loop_region.1 = snapped
                                    .clamp((self.loop_region.0 + min_len).min(total_beats), total_beats);
                            }
                            Some(LoopDrag::New(a)) => {
                                self.loop_region = if a <= snapped {
                                    (a.clamp(0.0, total_beats), (snapped.max(a + min_len)).min(total_beats))
                                } else {
                                    (snapped.clamp(0.0, total_beats), a.clamp(0.0, total_beats))
                                };
                                if self.loop_region.1 - self.loop_region.0 < min_len {
                                    self.loop_region.1 =
                                        (self.loop_region.0 + min_len).min(total_beats);
                                }
                            }
                            None => {}
                        }
                        if self.loop_drag.is_some() {
                            // Dragging a region does not force loop playback on.
                            self.status = format!(
                                "Loop region {:.2}..{:.2} beats{}",
                                self.loop_region.0,
                                self.loop_region.1,
                                if self.loop_enabled { "" } else { " (loop playback off, Q to enable)" }
                            );
                        }
                    }
                    if ruler_resp.drag_stopped() {
                        if let Some((a, b, _)) = self.loop_drag_before.take() {
                            if (a, b) != self.loop_region {
                                self.loop_history.push((a, b));
                                if self.loop_history.len() > 32 {
                                    self.loop_history.remove(0);
                                }
                            }
                        }
                        self.loop_drag = None;
                    }
                    if ruler_resp.double_clicked() {
                        if pos.y <= loop_bar.bottom() {
                            if let Some(i) =
                                self.markers.iter().position(|m| (m - snapped).abs() < 0.5)
                            {
                                self.push_undo();
                                self.markers.remove(i);
                                self.status = "Marker removed".into();
                            } else {
                                self.request_marker(false, snapped);
                            }
                        } else {
                            self.cursor_beat = snapped;
                            self.status = format!("Cursor at beat {snapped:.2}");
                        }
                    } else if ruler_resp.clicked() && pos.y > loop_bar.bottom() {
                        self.cursor_beat = snapped;
                    }
                    if ruler_resp.secondary_clicked() {
                        self.ctx_menu = Some((CtxKind::Ruler, pos, 0, 0));
                    }
                }
                if response.hovered() {
                    let (scroll, modifiers) = ui.input(|i| (i.smooth_scroll_delta, i.modifiers));
                    if scroll.y != 0.0 {
                        let ctrl = modifiers.ctrl || modifiers.command;
                        if ctrl && modifiers.shift {
                            let step = self.grid_snap.max(0.0625) * scroll.y.signum();
                            self.cursor_beat = (self.cursor_beat + step).clamp(0.0, total_beats);
                            self.status = format!("Cursor at beat {:.2}", self.cursor_beat);
                        } else if ctrl {
                            self.track_scroll = (self.track_scroll - scroll.y).max(0.0);
                        } else if modifiers.shift {
                            let visible = grid_w / px_per_beat;
                            let max_start = (total_beats - visible).max(0.0);
                            self.view_start =
                                (self.view_start - scroll.y / px_per_beat).clamp(0.0, max_start);
                        } else {
                            self.zoom = (self.zoom * if scroll.y > 0.0 { 1.1 } else { 1.0 / 1.1 })
                                .clamp(0.2, 16.0);
                        }
                    }
                }
                if let Some(pos) = response.interact_pointer_pos() {
                    let limit = total_beats;
                    let raw_beat = view_start + (pos.x - grid_x) / px_per_beat;
                    let beat_at = if self.snap_enabled && !ui.input(|i| i.modifiers.shift) {
                        self.snap_beat_app(raw_beat, limit)
                    } else {
                        raw_beat.clamp(0.0, limit)
                    };
                    let mut ti = self.tracks.len().saturating_sub(1);
                    let mut on_row = false;
                    for (i, top) in row_tops.iter().enumerate() {
                        if row_heights[i] > 0.0 && pos.y >= *top && pos.y < top + row_heights[i] {
                            ti = i;
                            on_row = true;
                            break;
                        }
                    }
                    let env_editing =
                        self.env_mode != EnvMode::None || self.tool == Tool::Envelope;
                    if !self.tracks.is_empty()
                        && on_row
                        && pos.x >= grid_x + 3.0
                        && !self.modal_open()
                        && !self.suppress_grid_until_release
                    {
                        // current_track follows clicks/drags, never mere hover.
                        let interacting = response.clicked()
                            || response.double_clicked()
                            || response.secondary_clicked()
                            || response.drag_started()
                            || response.dragged();
                        if interacting {
                            self.current_track = ti;
                            self.explorer_focused = false;
                        }
                        let y = row_tops[ti];
                        let row_h = row_heights[ti].max(8.0);
                        let frac = 1.0 - ((pos.y - y - 4.0) / (row_h - 8.0)).clamp(0.0, 1.0);
                        // Which envelope line is nearest the pointer?
                        let env_hit = |app: &Self| -> Option<(u8, usize, f32)> {
                            // (mode code, point idx or MAX, distance px)
                            let track = app.tracks.get(ti)?;
                            let mut best: Option<(u8, usize, f32)> = None;
                            let mut consider = |code: u8,
                                                points: &[EnvPoint],
                                                vmin: f32,
                                                vmax: f32,
                                                vdef: f32| {
                                if points.is_empty() {
                                    return;
                                }
                                let y_of = |v: f32| {
                                    y + row_h - 4.0 - (v - vmin) / (vmax - vmin) * (row_h - 8.0)
                                };
                                for (idx, pt) in points.iter().enumerate() {
                                    let px = grid_x + (pt.0 - view_start) * px_per_beat;
                                    let py = y_of(pt.1);
                                    let d = ((pos.x - px).powi(2) + (pos.y - py).powi(2)).sqrt();
                                    if best.is_none_or(|(_, _, bd)| d < bd) {
                                        best = Some((code, idx, d));
                                    }
                                }
                                if raw_beat >= points[0].0 && raw_beat <= points[points.len() - 1].0 {
                                    let line_y =
                                        y_of(env_at(points, raw_beat.clamp(0.0, limit), vdef));
                                    let d = (pos.y - line_y).abs();
                                    if best.is_none_or(|(_, _, bd)| d < bd) {
                                        best = Some((code, usize::MAX, d));
                                    }
                                }
                            };
                            match app.env_mode {
                                EnvMode::Volume => consider(0, &track.vol_env, 0.0, 1.5, 1.0),
                                EnvMode::Pan => consider(1, &track.pan_env, -1.0, 1.0, 0.0),
                                EnvMode::Automation => consider(2, &track.auto_env, 0.0, 1.0, 0.5),
                                EnvMode::Surround => consider(3, &track.surround_env, -1.0, 1.0, 0.0),
                                EnvMode::None => {
                                    if !track.vol_env.is_empty() {
                                        consider(0, &track.vol_env, 0.0, 1.5, 1.0);
                                    }
                                    if !track.pan_env.is_empty() {
                                        consider(1, &track.pan_env, -1.0, 1.0, 0.0);
                                    }
                                    if best.is_none() {
                                        best = Some((0, usize::MAX, f32::MAX));
                                    }
                                }
                            }
                            best
                        };
                        if env_editing {
                            if response.drag_started() {
                                if let Some((code, idx, dist)) = env_hit(self) {
                                    if idx != usize::MAX && dist <= 10.0 {
                                        self.push_undo();
                                        self.env_drag = Some((ti, code, idx));
                                        self.env_mode = match code {
                                            1 => EnvMode::Pan,
                                            2 => EnvMode::Automation,
                                            3 => EnvMode::Surround,
                                            _ => EnvMode::Volume,
                                        };
                                    }
                                }
                            }
                            if response.dragged() {
                                if let Some((dti, code, idx)) = self.env_drag {
                                    if dti == ti {
                                        let value = match code {
                                            0 => frac * 1.5,
                                            2 => frac,
                                            _ => frac * 2.0 - 1.0,
                                        };
                                        let points = match code {
                                            0 => &mut self.tracks[ti].vol_env,
                                            2 => &mut self.tracks[ti].auto_env,
                                            3 => &mut self.tracks[ti].surround_env,
                                            _ => &mut self.tracks[ti].pan_env,
                                        };
                                        // Remove + reinsert keeps the
                                        // dragged point's identity;
                                        // sort + position() jumped to
                                        // a duplicate-beat neighbour.
                                        if idx < points.len() {
                                            let mut pt = points.remove(idx);
                                            pt.0 = beat_at;
                                            pt.1 = value;
                                            let new_idx = points
                                                .partition_point(|p| p.0 <= beat_at);
                                            points.insert(new_idx, pt);
                                            self.env_drag = Some((ti, code, new_idx));
                                            self.status = format!(
                                                "Envelope point beat {beat_at:.2}, value {value:.2}"
                                            );
                                        }
                                    }
                                }
                            }
                            if response.drag_stopped() {
                                self.env_drag = None;
                                self.drag_start = None;
                            }
                            if response.secondary_clicked() {
                                let (code, idx, dist) =
                                    env_hit(self).unwrap_or((0, usize::MAX, f32::MAX));
                                self.env_mode = match code {
                                    1 => EnvMode::Pan,
                                    2 => EnvMode::Automation,
                                    3 => EnvMode::Surround,
                                    _ => EnvMode::Volume,
                                };
                                let idx = if dist <= 10.0 { idx } else { usize::MAX };
                                self.ctx_menu = Some((CtxKind::Envelope, pos, ti, idx));
                            } else if response.clicked() && self.env_drag.is_none() {
                                let (code, idx, dist) =
                                    env_hit(self).unwrap_or((0, usize::MAX, f32::MAX));
                                if idx != usize::MAX && dist <= 10.0 {
                                    self.status =
                                        "Envelope point selected — drag to move, right-click for menu"
                                            .into();
                                } else {
                                    self.env_mode = match code {
                                        1 => EnvMode::Pan,
                                        2 => EnvMode::Automation,
                                        3 => EnvMode::Surround,
                                        _ => EnvMode::Volume,
                                    };
                                    let value = match code {
                                        0 => frac * 1.5,
                                        2 => frac,
                                        _ => frac * 2.0 - 1.0,
                                    };
                                    self.push_undo();
                                    let curve =
                                        self.dialog_state.prefs.default_fade_curve.clone();
                                    let points = match code {
                                        0 => &mut self.tracks[ti].vol_env,
                                        2 => &mut self.tracks[ti].auto_env,
                                        3 => &mut self.tracks[ti].surround_env,
                                        _ => &mut self.tracks[ti].pan_env,
                                    };
                                    points.retain(|p| (p.0 - beat_at).abs() >= 0.01);
                                    points.push(EnvPoint::with_curve(beat_at, value, &curve));
                                    points.sort_by(|a, b| {
                                        a.0.partial_cmp(&b.0)
                                            .unwrap_or(std::cmp::Ordering::Equal)
                                    });
                                    self.status = format!(
                                        "Envelope point added at beat {beat_at:.2}, value {value:.2}"
                                    );
                                }
                            }
                        } else {
                            // Non-envelope tools.
                            if response.drag_started() {
                                self.drag_start = Some((ti, beat_at));
                                if self.tool == Tool::Select {
                                    self.select_drag = Some((ti, beat_at));
                                }
                                if self.tool == Tool::Erase {
                                    self.push_undo();
                                }
                            }
                            if response.dragged() && self.tool == Tool::Erase {
                                // Drag-erase every event swept over.
                                let before = self.tracks[ti].events.len();
                                self.tracks[ti]
                                    .events
                                    .retain(|ev| !(beat_at >= ev.start && beat_at < ev.end()));
                                let removed = before - self.tracks[ti].events.len();
                                if removed > 0 {
                                    self.selected = None;
                                    self.selected_events.clear();
                                    self.status = format!("Erased {removed} event(s)");
                                }
                            }
                            if response.drag_stopped() {
                                if let Some((dt, ds)) = self.drag_start.take() {
                                    if self.tool == Tool::TimeSelection {
                                        let (a, b) =
                                            if ds <= beat_at { (ds, beat_at) } else { (beat_at, ds) };
                                        self.time_selection = Some((a, b));
                                        self.status =
                                            format!("Time selection {a:.2}..{b:.2} beats");
                                    } else if self.tool == Tool::Select {
                                        let (a, b) =
                                            if ds <= beat_at { (ds, beat_at) } else { (beat_at, ds) };
                                        let (lo_t, hi_t) = (dt.min(ti), dt.max(ti));
                                        let mut picked = Vec::new();
                                        for (t, track) in self
                                            .tracks
                                            .iter()
                                            .enumerate()
                                            .take(hi_t + 1)
                                            .skip(lo_t)
                                        {
                                            for (ei, ev) in track.events.iter().enumerate() {
                                                if ev.end() > a && ev.start < b {
                                                    picked.push((t, ei));
                                                }
                                            }
                                        }
                                        if picked.is_empty() {
                                            self.selected = None;
                                            self.selected_events.clear();
                                            self.status = "Selection: no events in marquee".into();
                                        } else {
                                            self.select_events(picked, "Marquee");
                                        }
                                        self.select_drag = None;
                                    } else if matches!(self.tool, Tool::Draw | Tool::Paint)
                                        && dt == ti
                                        && (beat_at - ds).abs() > 0.001
                                    {
                                        let (start, end) = if ds <= beat_at {
                                            (ds, beat_at)
                                        } else {
                                            (beat_at, ds)
                                        };
                                        // Paint exactly the dragged span; refuse overlaps.
                                        let overlaps = self.tracks[ti]
                                            .events
                                            .iter()
                                            .any(|ev| ev.start < end && start < ev.end());
                                        if overlaps {
                                            self.status =
                                                "Paint: span overlaps an existing event".into();
                                        } else {
                                            self.push_undo();
                                            self.tracks[ti].events.push(Event::new(
                                                start,
                                                (end - start).min(limit - start),
                                            ));
                                            self.tracks[ti].events.sort_by(|a, b| {
                                                a.start
                                                    .partial_cmp(&b.start)
                                                    .unwrap_or(std::cmp::Ordering::Equal)
                                            });
                                            let ei = self.tracks[ti]
                                                .events
                                                .iter()
                                                .position(|e| (e.start - start).abs() < 0.001)
                                                .unwrap_or(0);
                                            self.selected = Some((ti, ei));
                                            self.selected_events = vec![(ti, ei)];
                                            self.status = format!(
                                                "Painted event {start:.2}..{end:.2} beats"
                                            );
                                        }
                                    }
                                }
                            }
                            if response.double_clicked() {
                                let hit = self.tracks[ti]
                                    .events
                                    .iter()
                                    .position(|ev| beat_at >= ev.start && beat_at < ev.end());
                                if let Some(ei) = hit {
                                    self.selected = Some((ti, ei));
                                    self.open_event_props(ti, ei);
                                } else {
                                    self.cursor_beat = beat_at;
                                }
                            } else if response.secondary_clicked() {
                                let hit = self.tracks[ti]
                                    .events
                                    .iter()
                                    .position(|ev| beat_at >= ev.start && beat_at < ev.end());
                                if let Some(ei) = hit {
                                    self.selected = Some((ti, ei));
                                    self.selected_events = vec![(ti, ei)];
                                }
                                self.ctx_menu =
                                    Some((CtxKind::Event, pos, ti, hit.unwrap_or(usize::MAX)));
                            } else if response.clicked() {
                                let erase = self.tool == Tool::Erase;
                                let hit = self.tracks[ti]
                                    .events
                                    .iter()
                                    .position(|ev| beat_at >= ev.start && beat_at < ev.end());
                                if erase {
                                    if let Some(ei) = hit {
                                        // Undo already pushed on drag start; a plain
                                        // click also drag-starts in egui, so no
                                        // second push here.
                                        let ev = self.tracks[ti].events.remove(ei);
                                        if self.ripple {
                                            for other in &mut self.tracks[ti].events {
                                                if other.start > ev.start {
                                                    other.start =
                                                        (other.start - ev.length).max(ev.start);
                                                }
                                            }
                                        }
                                        self.selected = None;
                                        self.selected_events.clear();
                                        self.status = "Erased event".into();
                                    } else {
                                        self.status = "Erase: no event there".into();
                                    }
                                } else if matches!(self.tool, Tool::Select | Tool::TimeSelection)
                                {
                                    let mods = response.ctx.input(|i| i.modifiers);
                                    if let Some(ei) = hit {
                                        if mods.ctrl || mods.command {
                                            if self.selected_events.contains(&(ti, ei)) {
                                                self.selected_events
                                                    .retain(|e| *e != (ti, ei));
                                            } else {
                                                self.selected_events.push((ti, ei));
                                            }
                                            self.selected = Some((ti, ei));
                                        } else if mods.shift {
                                            if let Some((sti, sei)) = self.selected {
                                                let (lo_t, hi_t) = (sti.min(ti), sti.max(ti));
                                                let mut range = Vec::new();
                                                for (t, track) in self
                                                    .tracks
                                                    .iter()
                                                    .enumerate()
                                                    .take(hi_t + 1)
                                                    .skip(lo_t)
                                                {
                                                    for e in 0..track.events.len() {
                                                        if sti == ti
                                                            && ((t == sti && e < sei.min(ei))
                                                                || (t == ti && e > sei.max(ei)))
                                                        {
                                                            continue;
                                                        }
                                                        range.push((t, e));
                                                    }
                                                }
                                                self.select_events(range, "Select range");
                                                self.selected = Some((ti, ei));
                                            } else {
                                                self.selected = Some((ti, ei));
                                                self.selected_events = vec![(ti, ei)];
                                            }
                                        } else {
                                            self.selected = Some((ti, ei));
                                            self.selected_events = vec![(ti, ei)];
                                        }
                                    } else {
                                        self.selected = None;
                                        self.selected_events.clear();
                                    }
                                    self.cursor_beat = beat_at;
                                } else if matches!(self.tool, Tool::Draw | Tool::Paint)
                                    && hit.is_none()
                                {
                                    if self.ripple {
                                        let lb = self.tracks[ti].loop_beats;
                                        for ev in &mut self.tracks[ti].events {
                                            if ev.start >= beat_at {
                                                ev.start += lb;
                                            }
                                        }
                                    }
                                    self.push_undo();
                                    let lb = self.tracks[ti].loop_beats;
                                    self.tracks[ti].events.push(Event::new(
                                        beat_at,
                                        lb.min((limit - beat_at).max(0.0)),
                                    ));
                                    self.tracks[ti].events.sort_by(|a, b| {
                                        a.start
                                            .partial_cmp(&b.start)
                                            .unwrap_or(std::cmp::Ordering::Equal)
                                    });
                                    let ei = self.tracks[ti]
                                        .events
                                        .iter()
                                        .position(|e| (e.start - beat_at).abs() < 0.001)
                                        .unwrap_or(0);
                                    self.selected = Some((ti, ei));
                                    self.selected_events = vec![(ti, ei)];
                                    self.status =
                                        format!("Painted event at beat {beat_at:.2} ({lb:.2} beats)");
                                } else if let Some(ei) = hit {
                                    self.selected = Some((ti, ei));
                                    self.selected_events = vec![(ti, ei)];
                                    self.status = "Event selected".into();
                                }
                            }
                        }
                    }
                }
                // --- Splitters (registered last so they win the
                // pointer over the grid/headers beneath them) ---
                // Track-list width at the header|timeline boundary.
                {
                    let split_rect = egui::Rect::from_min_max(
                        egui::pos2(grid_x - 3.0, rect.top()),
                        egui::pos2(grid_x + 3.0, master_y + master_h),
                    );
                    let ev = gui_layout::vertical_splitter(
                        ui,
                        split_rect,
                        ui.id().with("header-splitter"),
                    );
                    if ev.double_clicked {
                        self.ext.layout.track_header_width = gui_layout::HEADER_DEFAULT_W;
                    } else if ev.drag_delta_x != 0.0 {
                        self.ext.layout.track_header_width =
                            gui_layout::clamp_header_width(header_w + ev.drag_delta_x);
                    }
                    if ev.finished {
                        self.ext.persist();
                    }
                }
                // Per-track row height: drag a row's bottom edge in
                // the header column (double-click = back to the
                // global height). Persisted per track in the project.
                for ti in 0..self.tracks.len() {
                    let row_h = row_heights[ti];
                    if row_h <= 0.0 {
                        continue;
                    }
                    let bottom = row_tops[ti] + row_h;
                    if bottom < grid_y || bottom > master_y {
                        continue;
                    }
                    let edge = egui::Rect::from_min_max(
                        egui::pos2(rect.left(), bottom - 3.0),
                        egui::pos2(grid_x - 3.0, bottom + 3.0),
                    );
                    let ev = gui_layout::horizontal_splitter(
                        ui,
                        edge,
                        ui.id().with(("row-height", ti)),
                    );
                    if ev.double_clicked {
                        self.push_undo();
                        self.tracks[ti].row_height = 0.0;
                        self.collapsed_tracks[ti] = false;
                    } else if ev.drag_delta_x != 0.0 {
                        // Undo point at gesture start; the first
                        // delta frame may follow a zero-delta
                        // drag_started frame, so also push while the
                        // track still follows the global height.
                        if ev.drag_started || self.tracks[ti].row_height == 0.0 {
                            self.push_undo();
                        }
                        self.collapsed_tracks[ti] = false;
                        self.tracks[ti].row_height =
                            gui_layout::clamp_row_height(row_h + ev.drag_delta_x);
                    }
                }
            });
        // Undo-for-FX-params: push one coalesced point per gesture.
        let pointer_down = ctx.input(|i| i.pointer.any_down());
        self.fx_frame_finish(fx_capture, pointer_down);
    }
}

/// Decoded-audio cap from the persisted preferences, for CLI/MCP
/// decode paths that do not construct the GUI state.
pub(crate) fn saved_decoded_audio_limit_gb() -> u32 {
    gui_ext::load_prefs().decoded_audio_limit_gb
}

pub fn run() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_icon(gui_brand::window_icon())
            .with_inner_size([1600.0, 900.0])
            .with_min_inner_size([900.0, 600.0])
            .with_maximized(true),
        ..Default::default()
    };
    eframe::run_native(
        "Alkali",
        options,
        Box::new(|cc| {
            let mut fonts = egui::FontDefinitions::default();
            fonts.font_data.insert(
                "liberation".into(),
                std::sync::Arc::new(egui::FontData::from_static(include_bytes!(
                    "../assets/LiberationSans-Regular.ttf"
                ))),
            );
            fonts.font_data.insert(
                "liberation-bold".into(),
                std::sync::Arc::new(egui::FontData::from_static(include_bytes!(
                    "../assets/LiberationSans-Bold.ttf"
                ))),
            );
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "liberation".into());
            fonts.families.insert(
                egui::FontFamily::Name("bold".into()),
                vec!["liberation-bold".into(), "liberation".into()],
            );
            egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
            cc.egui_ctx.set_fonts(fonts);
            let mut app = AlkaliApp::default();
            // Screenshot hook: ALKALI_THEME=dark|light|auto wins over
            // the persisted preference/project for this run.
            if let Ok(theme) = std::env::var("ALKALI_THEME") {
                app.set_theme_mode(gui_theme::ThemeMode::from_str(
                    theme.trim().to_ascii_lowercase().as_str(),
                ));
            }
            // Startup preferences: reopen last project, scan plug-ins,
            // splash screen (suppressed in demo/screenshot mode).
            let demo = std::env::var("ALKALI_DEMO").ok();
            if demo.is_none() {
                let prefs = app.dialog_state.prefs.clone();
                if prefs.open_last_project {
                    if let Some(last) = app.ext.recent.first().cloned() {
                        if std::path::Path::new(&last).exists() {
                            app.open_project_path(last);
                        }
                    }
                }
                if prefs.plugin_scan_on_startup {
                    app.rescan_instruments();
                }
                if prefs.show_splash {
                    app.show_splash_window = true;
                    app.splash_opened = Some(std::time::Instant::now());
                }
            }
            // Screenshot/demo hooks.
            match demo.as_deref() {
                Some("prefs") => app.show_prefs = true,
                Some("event") => {
                    app.selected = Some((0, 0));
                    app.open_event_props(0, 0);
                }
                Some("context") => {
                    app.ctx_menu = Some((CtxKind::Event, egui::pos2(700.0, 200.0), 0, 0))
                }
                Some("render") => app.show_render_as = true,
                Some("about") => app.show_about = true,
                Some("chopper") => {
                    app.show_explorer = true;
                    app.dock_tab = DockTab::Chopper;
                    app.selected = Some((0, 0));
                    app.current_track = 0;
                }
                Some("beatmapper") => {
                    app.selected = Some((0, 0));
                    app.open_beat_map_wizard_track(0);
                }
                Some("record") => app.show_record_dialog = true,
                Some("plugin") => app.show_plugin_chooser = true,
                Some("synth") => {
                    app.show_synth = true;
                    app.dock_open[2] = true;
                    app.show_explorer = true;
                    app.dock_tab = DockTab::Synth;
                }
                Some("surround") => {
                    app.show_surround = true;
                    app.dock_open[1] = true;
                    app.show_explorer = true;
                    app.dock_tab = DockTab::Surround;
                }
                Some("trackprops") => {
                    app.show_track_props = true;
                    app.dock_open[0] = true;
                    app.show_explorer = true;
                    app.dock_tab = DockTab::TrackProps;
                }
                Some("step") => app.show_step_record = true,
                Some("eventlist") => app.show_event_list = true,
                Some("surround51") => {
                    app.master_bus_surround = true;
                    app.show_surround = true;
                }
                Some("projectprops") => app.show_project_props = true,
                Some("projectprops-audio") => {
                    app.show_project_props = true;
                    app.project_props_tab = 1;
                }
                Some("about-computer") => {
                    app.show_about = true;
                    app.about_tab = 1;
                }
                Some("about-copyrights") => {
                    app.show_about = true;
                    app.about_tab = 2;
                }
                Some(name) if name.starts_with("beatmapper") && name.len() == 11 => {
                    // beatmapper1..4: wizard pages Step 1..Finished.
                    app.selected = Some((0, 0));
                    app.open_beat_map_wizard_track(0);
                    let steps = name[10..].parse::<usize>().unwrap_or(0);
                    if let Some(wiz) = &mut app.beat_map_wizard {
                        for _ in 0..steps {
                            wiz.advance();
                        }
                    }
                }
                Some("explorer") => {
                    if let Ok(dir) = std::env::var("ALKALI_DEMO_DIR") {
                        app.explorer_dir = dir;
                    }
                    let mut files: Vec<String> = std::fs::read_dir(&app.explorer_dir)
                        .map(|rd| {
                            rd.flatten()
                                .map(|e| e.path().to_string_lossy().into_owned())
                                .filter(|p| is_explorer_media(p))
                                .collect()
                        })
                        .unwrap_or_default();
                    files.sort();
                    if let Some(first) = files.first() {
                        app.explorer_selected = Some(first.clone());
                        app.explorer_multi = vec![first.clone()];
                    }
                }
                _ => {}
            }
            Ok(Box::new(app))
        }),
    )
}

/// Export step-recorded notes + MIDI track notes as a format-1 SMF.
fn export_midi(tracks: &[Track], bpm: f64) -> Vec<u8> {
    fn vlq(mut v: u32, out: &mut Vec<u8>) {
        let mut buf = vec![(v & 0x7f) as u8];
        v >>= 7;
        while v > 0 {
            buf.push(((v & 0x7f) | 0x80) as u8);
            v >>= 7;
        }
        buf.reverse();
        out.extend(buf);
    }
    let ppq = 480u32;
    let mut track_chunks: Vec<Vec<u8>> = Vec::new();
    // Tempo track
    let mut tempo = Vec::new();
    vlq(0, &mut tempo);
    let mpqn = (60_000_000.0 / bpm) as u32;
    tempo.extend([
        0xff,
        0x51,
        0x03,
        (mpqn >> 16) as u8,
        (mpqn >> 8) as u8,
        mpqn as u8,
    ]);
    vlq(0, &mut tempo);
    tempo.extend([0xff, 0x2f, 0x00]);
    track_chunks.push(tempo);
    for track in tracks {
        let mut notes: Vec<(f64, f64, u8, u8, u8, u8)> = track
            .step_notes
            .iter()
            .map(|n| {
                (
                    n.beat as f64,
                    n.length as f64,
                    n.pitch,
                    n.velocity,
                    n.channel.min(15),
                    n.off_velocity.min(127),
                )
            })
            .collect();
        if track.kind == "midi" && !track.source.is_empty() {
            if let Some(midi) = std::fs::read(&track.source)
                .ok()
                .and_then(|b| alkali_midi::parse_smf(&b))
            {
                for ev in &track.events {
                    let start = ev.start;
                    let len = ev.length;
                    notes.extend(midi.notes.iter().filter(|n| n.start_beat < len as f64).map(
                        |n| {
                            (
                                n.start_beat + start as f64,
                                n.length_beats,
                                n.pitch,
                                n.velocity,
                                n.channel.min(15),
                                n.off_velocity.min(127),
                            )
                        },
                    ));
                }
            }
        }
        if notes.is_empty() && track.cc_events.is_empty() && track.bend_events.is_empty() {
            continue;
        }
        let mut events: Vec<(u32, [u8; 3])> = Vec::new();
        for (beat, length, pitch, velocity, channel, off_velocity) in notes {
            let start = (beat.max(0.0) * ppq as f64) as u32;
            let len_ticks = ((length.max(0.05) * ppq as f64) as u32).max(1);
            events.push((
                start,
                [0x90 | (channel & 0x0F), pitch, velocity.clamp(1, 127)],
            ));
            events.push((
                start + len_ticks,
                [0x80 | (channel & 0x0F), pitch, off_velocity.min(127)],
            ));
        }
        for &(beat, controller, value, channel) in &track.cc_events {
            let tick = (beat.max(0.0) as f64 * ppq as f64) as u32;
            events.push((
                tick,
                [0xB0 | (channel & 0x0F), controller & 0x7F, value & 0x7F],
            ));
        }
        for &(beat, value, channel) in &track.bend_events {
            let tick = (beat.max(0.0) as f64 * ppq as f64) as u32;
            let v = value.min(16383);
            events.push((
                tick,
                [0xE0 | (channel & 0x0F), (v & 0x7F) as u8, (v >> 7) as u8],
            ));
        }
        events.sort_by_key(|e| e.0);
        let mut chunk = Vec::new();
        let mut last = 0u32;
        for (tick, bytes) in events {
            vlq(tick - last, &mut chunk);
            last = tick;
            chunk.extend(bytes);
        }
        vlq(0, &mut chunk);
        chunk.extend([0xff, 0x2f, 0x00]);
        track_chunks.push(chunk);
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"MThd");
    out.extend(6u32.to_be_bytes());
    out.extend(1u16.to_be_bytes());
    out.extend((track_chunks.len() as u16).to_be_bytes());
    out.extend((ppq as u16).to_be_bytes());
    for chunk in track_chunks {
        out.extend_from_slice(b"MTrk");
        out.extend((chunk.len() as u32).to_be_bytes());
        out.extend(chunk);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use alkali_audiofile::LoopChunk;
    use alkali_core::{LoopMeta, TrackType};
    use std::io::Read;

    fn test_track(source: &str) -> Track {
        serde_json::from_value(serde_json::json!({
            "name": "Test",
            "color": [1, 2, 3],
            "muted": false,
            "solo": false,
            "events": [],
            "source": source,
        }))
        .unwrap()
    }

    fn temp_path(name: &str) -> std::path::PathBuf {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "alkali-gui-test-{}-{}-{name}",
            std::process::id(),
            n
        ))
    }

    fn temp_wav_path(name: &str) -> std::path::PathBuf {
        temp_path(&format!("{name}.wav"))
    }

    fn assert_close(got: f32, want: f32) {
        assert!((got - want).abs() < 1e-5, "{got} != {want}");
    }

    fn click_track_wav(seconds: usize, sample_rate: u32) -> Wav {
        let step = sample_rate as usize / 2;
        let mut samples = Vec::with_capacity(sample_rate as usize * seconds * 2);
        for i in 0..sample_rate as usize * seconds {
            let since = (i % step) as f32 / sample_rate as f32;
            let v = if since < 0.05 {
                (since * 600.0).sin() * (1.0 - since / 0.05)
            } else {
                0.0
            };
            samples.push(v);
            samples.push(v);
        }
        Wav {
            sample_rate,
            channels: 2,
            samples,
            loop_meta: None,
        }
    }

    #[test]
    fn mixer_solo_exclusive_and_shift_additive() {
        let mut app = AlkaliApp::default();
        assert!(app.tracks.len() >= 2);
        app.apply_mixer_solo(0, false);
        assert!(app.tracks[0].solo);
        // Plain click on another strip: exclusive.
        app.apply_mixer_solo(1, false);
        assert!(!app.tracks[0].solo && app.tracks[1].solo);
        // Shift+click: additive, then toggles back off.
        app.apply_mixer_solo(0, true);
        assert!(app.tracks[0].solo && app.tracks[1].solo);
        app.apply_mixer_solo(0, true);
        assert!(!app.tracks[0].solo && app.tracks[1].solo);
        // Plain click on the sole solo clears it.
        app.apply_mixer_solo(1, false);
        assert!(app.tracks.iter().all(|t| !t.solo));
        // Preview/Master participate in exclusivity.
        app.apply_mixer_solo(usize::MAX, false);
        assert!(app.master_solo);
        app.apply_mixer_solo(0, false);
        assert!(!app.master_solo && app.tracks[0].solo);
    }

    #[test]
    fn fader_taper_range_and_default() {
        assert_eq!(fader_pos_to_volume(0.0), 0.0);
        assert!((20.0 * fader_pos_to_volume(1.0).log10() - 12.0).abs() < 0.01);
        let pos = volume_to_fader_pos(10f32.powf(-6.0 / 20.0));
        assert!((0.28..0.36).contains(&pos), "-6 dB pos {pos}");
        for db in [-40.0f32, -20.0, -6.0, 0.0, 12.0] {
            let vol = 10f32.powf(db / 20.0);
            let back = fader_pos_to_volume(volume_to_fader_pos(vol));
            assert!((20.0 * (back / vol).log10()).abs() < 0.05, "db {db}");
        }
    }

    #[test]
    fn strip_gain_mute_solo_semantics() {
        assert_eq!(
            strip_gains(0.5, false, false, 1.0, false, false),
            (0.5, 1.0)
        );
        assert_eq!(strip_gains(0.5, true, false, 1.0, false, false), (0.0, 1.0));
        assert_eq!(strip_gains(0.5, false, false, 1.0, true, false), (0.5, 0.0));
        // Preview solo mutes master; master solo mutes preview.
        assert_eq!(strip_gains(0.5, false, true, 1.0, false, false), (0.5, 0.0));
        assert_eq!(strip_gains(0.5, false, false, 1.0, false, true), (0.0, 1.0));
    }

    #[test]
    fn master_mute_and_volume_apply_to_offline_render() {
        let mut app = AlkaliApp::default();
        let peak = |m: &[f32]| m.iter().fold(0.0f32, |a, s| a.max(s.abs()));
        let full = peak(&app.render_mix());
        assert!(full > 0.01, "demo mix audible: {full}");
        app.master_volume = 0.5;
        let half = peak(&app.render_mix());
        assert!((half - full * 0.5).abs() < 0.01, "{half} vs {}", full * 0.5);
        app.master_muted = true;
        assert_eq!(peak(&app.render_mix()), 0.0);
        app.master_muted = false;
        app.preview_solo = true;
        assert_eq!(peak(&app.render_mix()), 0.0);
    }

    #[test]
    fn env_at_holds_ends_and_interpolates_linearly() {
        let pts = [
            EnvPoint::new(2.0, 0.2),
            EnvPoint::new(8.0, 1.0),
            EnvPoint::new(24.0, 1.0),
            EnvPoint::new(32.0, 0.3),
        ];
        assert_close(env_at(&[], 5.0, 0.7), 0.7);
        assert_close(env_at(&pts, -1.0, 0.0), 0.2);
        assert_close(env_at(&pts, 0.0, 0.0), 0.2);
        assert_close(env_at(&pts, 2.0, 0.0), 0.2);
        assert_close(env_at(&pts, 8.0, 0.0), 1.0);
        assert_close(env_at(&pts, 24.0, 0.0), 1.0);
        assert_close(env_at(&pts, 32.0, 0.0), 0.3);
        assert_close(env_at(&pts, 5.0, 0.0), 0.6);
        assert_close(env_at(&pts, 64.0, 0.0), 0.3);
    }

    #[test]
    fn envelope_segment_curves_and_serde_compat() {
        // Per-segment fade curve shapes the segment from its point.
        for (curve, mid) in [
            ("linear", 0.5),
            ("fast", 0.75),
            ("slow", 0.25),
            ("smooth", 0.5),
            ("sharp", 0.125),
            ("hold", 0.0),
        ] {
            let pts = [
                EnvPoint::with_curve(0.0, 0.0, curve),
                EnvPoint::new(10.0, 1.0),
            ];
            assert_close(env_at(&pts, 5.0, 0.0), mid);
        }
        // Old projects stored [beat, value]; they load as linear and
        // re-save in the old form. Non-linear points gain a third item.
        let old: EnvPoint = serde_json::from_str("[4.0, 0.6]").unwrap();
        assert_eq!(old, EnvPoint::new(4.0, 0.6));
        assert_eq!(serde_json::to_string(&old).unwrap(), "[4.0,0.6]");
        let curved = EnvPoint::with_curve(4.0, 0.6, "smooth");
        let json = serde_json::to_string(&curved).unwrap();
        assert_eq!(json, "[4.0,0.6,\"smooth\"]");
        assert_eq!(serde_json::from_str::<EnvPoint>(&json).unwrap(), curved);
        let map: EnvPoint = serde_json::from_str("{\"beat\":2.0,\"value\":0.5}").unwrap();
        assert_eq!(map, EnvPoint::new(2.0, 0.5));
    }

    #[test]
    #[allow(dead_code)]
    fn env_at_smooth_midpoint_monotonic_and_degenerate_span() {
        let pts = [EnvPoint::new(0.0, 0.0), EnvPoint::new(10.0, 1.0)];
        assert_close(env_at_smooth(&[], 5.0, 0.7), 0.7);
        assert_close(env_at_smooth(&pts, -2.0, 0.0), 0.0);
        assert_close(env_at_smooth(&pts, 0.0, 0.0), 0.0);
        assert_close(env_at_smooth(&pts, 10.0, 0.0), 1.0);
        assert_close(env_at_smooth(&pts, 20.0, 0.0), 1.0);
        assert_close(env_at_smooth(&pts, 5.0, 0.0), 0.5);
        let mut prev = f32::NEG_INFINITY;
        for i in 0..=100 {
            let v = env_at_smooth(&pts, i as f32 / 10.0, 0.0);
            assert!(v >= prev, "not monotonic at {i}: {v} < {prev}");
            prev = v;
        }
        let zero_span = [EnvPoint::new(5.0, 0.25), EnvPoint::new(5.0, 0.75)];
        assert_close(env_at_smooth(&zero_span, 4.0, 0.0), 0.25);
        assert!(env_at_smooth(&zero_span, 5.0, 0.0).is_finite());
        assert_close(env_at_smooth(&zero_span, 5.0, 0.0), 0.25);
        assert!(env_at_smooth(&zero_span, 5.5, 0.0).is_finite());
        assert_close(env_at_smooth(&zero_span, 5.5, 0.0), 0.75);
    }

    #[test]
    fn snap_rounds_clamps_and_keeps_exact_integers() {
        assert_eq!(snap(1.4), 1.0);
        assert_eq!(snap(1.5), 2.0);
        assert_eq!(snap(2.5), 3.0);
        assert_eq!(snap(-0.4), 0.0);
        assert_eq!(snap(-10.0), 0.0);
        assert_eq!(snap(0.0), 0.0);
        assert_eq!(snap(3.0), 3.0);
        assert_eq!(snap(63.49), 63.0);
        assert_eq!(snap(TOTAL_BEATS), TOTAL_BEATS);
        assert_eq!(snap(100.0), TOTAL_BEATS);
    }

    #[test]
    fn describe_formats_tagged_and_untagged_wav() {
        let tagged = Wav {
            sample_rate: 44_100,
            channels: 2,
            samples: vec![0.0; 4],
            loop_meta: Some(LoopChunk::new(LoopMeta {
                track_type: TrackType::Loop,
                root_note: Some(45),
                beats: 8.0,
                meter_num: 4,
                meter_den: 4,
                tempo: 120.0,
            })),
        };
        assert_eq!(
            describe(&tagged),
            "Audio: Loop, 8 beats at 120.0 BPM, Root note: A2, 44,100 Hz, 16 Bit, Stereo, Uncompressed"
        );
        let untagged = Wav {
            sample_rate: 44_100,
            channels: 2,
            samples: vec![0.0; 44_100],
            loop_meta: None,
        };
        assert_eq!(
            describe(&untagged),
            "Audio: 0.50 seconds, 44,100 Hz, 16 Bit, Stereo, Uncompressed"
        );
    }

    #[test]
    fn beat_map_detects_click_track_and_rejects_silence() {
        let click = click_track_wav(12, 44_100);
        let (bpm, confidence, beats) = beat_map(&click).expect("click track has tempo");
        assert!((bpm - 120.0).abs() < 2.0, "bpm {bpm}");
        assert!(
            confidence.is_finite() && confidence >= 0.0,
            "confidence {confidence}"
        );
        assert!(!beats.is_empty());
        assert!(beats.iter().all(|b| b.is_finite()));
        let silence = Wav {
            sample_rate: 44_100,
            channels: 2,
            samples: vec![0.0; 44_100 * 4],
            loop_meta: None,
        };
        assert!(beat_map(&silence).is_none());
    }

    #[test]
    fn snapshot_restore_roundtrip_and_invalid_json_preserves_state() {
        let mut app = AlkaliApp {
            bpm: 96.5,
            key_shift: -3.0,
            ..Default::default()
        };
        app.tracks[0].events = vec![Event::new(0.0, 4.0), Event::new(4.0, 2.5)];
        let mut midi = test_track("song.mid");
        midi.kind = "midi".into();
        midi.events = vec![Event::new(0.0, 8.0)];
        midi.step_notes = vec![StepNote::new(0.0, 60), StepNote::new(1.5, 67)];
        app.tracks.push(midi);

        let snapshot = app.snapshot();
        let mut restored = AlkaliApp::default();
        restored.restore(&snapshot);
        assert_eq!(restored.bpm, 96.5);
        assert_eq!(restored.key_shift, -3.0);
        assert_eq!(restored.tracks.len(), app.tracks.len());
        assert_eq!(
            restored.tracks[0].events,
            vec![Event::new(0.0, 4.0), Event::new(4.0, 2.5)]
        );
        let last = restored.tracks.last().unwrap();
        assert_eq!(last.source, "song.mid");
        assert_eq!(last.kind, "midi");
        assert_eq!(last.events, vec![Event::new(0.0, 8.0)]);
        assert_eq!(
            last.step_notes,
            vec![StepNote::new(0.0, 60), StepNote::new(1.5, 67)]
        );
        assert_eq!(restored.snapshot(), snapshot);

        let before = restored.snapshot();
        restored.restore("{ not json");
        restored.restore("{}");
        assert_eq!(restored.snapshot(), before);
    }

    #[test]
    fn push_undo_caps_at_100_and_clears_redo() {
        // Preferences undo depth drives the cap (0 = unlimited).
        let mut app = AlkaliApp {
            undo_limit: Some(100),
            ..Default::default()
        };
        app.redo_stack.push("redo".into());
        app.push_undo();
        assert!(app.redo_stack.is_empty());
        assert_eq!(app.undo_stack.len(), 1);
        app.undo_stack.clear();

        for i in 0..105 {
            app.bpm = 60.0 + i as f64;
            app.push_undo();
        }
        assert_eq!(app.undo_stack.len(), 100);
        let first: serde_json::Value = serde_json::from_str(&app.undo_stack[0]).unwrap();
        let last: serde_json::Value = serde_json::from_str(&app.undo_stack[99]).unwrap();
        assert_eq!(first["bpm"], 65.0);
        assert_eq!(last["bpm"], 164.0);
    }

    #[test]
    fn export_midi_writes_format1_tempo_track_and_sorted_note_events() {
        let mut track = test_track("midi");
        track.kind = "midi".into();
        track.step_notes = vec![StepNote::new(1.0, 62), StepNote::new(0.0, 60)];
        let bytes = export_midi(&[test_track("empty"), track], 120.0);

        assert_eq!(&bytes[0..4], b"MThd");
        assert_eq!(u32::from_be_bytes(bytes[4..8].try_into().unwrap()), 6);
        assert_eq!(u16::from_be_bytes(bytes[8..10].try_into().unwrap()), 1);
        assert_eq!(u16::from_be_bytes(bytes[10..12].try_into().unwrap()), 2);
        assert_eq!(u16::from_be_bytes(bytes[12..14].try_into().unwrap()), 480);

        let tempo_chunk = &bytes[22..33];
        assert_eq!(
            tempo_chunk,
            &[0x00, 0xff, 0x51, 0x03, 0x07, 0xa1, 0x20, 0x00, 0xff, 0x2f, 0x00]
        );

        let note_chunk_header = 33;
        assert_eq!(&bytes[note_chunk_header..note_chunk_header + 4], b"MTrk");
        let note_len = u32::from_be_bytes(
            bytes[note_chunk_header + 4..note_chunk_header + 8]
                .try_into()
                .unwrap(),
        ) as usize;
        let note_data = &bytes[note_chunk_header + 8..note_chunk_header + 8 + note_len];
        assert_eq!(
            note_data,
            &[
                0x00, 0x90, 60, 100, // C4 on at tick 0
                0x81, 0x70, 0x80, 60, 0, // off at tick 240
                0x81, 0x70, 0x90, 62, 100, // D4 on at tick 480
                0x81, 0x70, 0x80, 62, 0, // off at tick 720
                0x00, 0xff, 0x2f, 0x00,
            ]
        );

        let midi = alkali_midi::parse_smf(&bytes).expect("valid SMF");
        assert!((midi.tempo_bpm.unwrap() - 120.0).abs() < 0.01);
        assert_eq!(midi.notes.len(), 2);
        assert_eq!(midi.notes[0].pitch, 60);
        assert_eq!(midi.notes[0].start_beat, 0.0);
        assert!((midi.notes[0].length_beats - 0.5).abs() < 1e-6);
        assert_eq!(midi.notes[1].pitch, 62);
        assert_eq!(midi.notes[1].start_beat, 1.0);
        assert!((midi.notes[1].length_beats - 0.5).abs() < 1e-6);
    }

    #[test]
    fn render_surround_and_mix_stay_bounded_on_empty_muted_and_no_event_tracks() {
        let path = temp_wav_path("no-events");
        let wav = Wav {
            sample_rate: 44_100,
            channels: 2,
            samples: vec![0.75; 32 * 2],
            loop_meta: None,
        };
        std::fs::write(&path, write_wav(&wav)).unwrap();

        let mut app = AlkaliApp {
            bpm: 1000.0,
            ..Default::default()
        };
        app.tracks.clear();
        let frames = (TOTAL_BEATS as f64 * 60.0 / app.bpm * SR as f64) as usize;

        let empty_mix = app.render_mix();
        assert_eq!(empty_mix.len(), frames * 2);
        assert!(empty_mix.iter().all(|s| s.is_finite() && s.abs() <= 0.95));
        assert!(empty_mix.iter().all(|s| *s == 0.0));
        let empty_surround = app.render_surround();
        assert_eq!(empty_surround.len(), frames * 6);
        assert!(empty_surround.iter().all(|s| *s == 0.0));

        let mut muted = test_track("chords");
        muted.muted = true;
        muted.events = vec![Event::new(0.0, 8.0)];
        app.tracks.push(muted);

        let mut no_events = test_track(path.to_str().unwrap());
        no_events.kind = "oneshot".into();
        no_events.events.clear();
        app.tracks.push(no_events);

        let mix = app.render_mix();
        assert_eq!(mix.len(), frames * 2);
        assert!(mix.iter().all(|s| s.is_finite() && s.abs() <= 0.95));
        assert!(
            mix.iter().all(|s| *s == 0.0),
            "muted/no-event tracks must stay silent"
        );

        let surround = app.render_surround();
        assert_eq!(surround.len(), frames * 6);
        assert!(surround.iter().all(|s| s.is_finite() && s.abs() <= 0.95));
        assert!(
            surround.iter().all(|s| *s == 0.0),
            "muted/no-event tracks must stay silent"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn track_loop_beats_defaults_and_roundtrips_through_snapshot() {
        let default_track = test_track("chords");
        assert_eq!(default_track.loop_beats, 8.0);

        let mut app = AlkaliApp {
            bpm: 110.0,
            key_shift: 2.0,
            ..Default::default()
        };
        app.tracks.clear();
        let mut track = test_track("chords");
        track.loop_beats = 3.5;
        track.auto_env = vec![
            EnvPoint::new(0.0, 0.2),
            EnvPoint::with_curve(4.0, 0.8, "fast"),
        ];
        track.surround_env = vec![EnvPoint::new(0.0, -1.0), EnvPoint::new(8.0, 1.0)];
        app.tracks.push(track);

        let snapshot = app.snapshot();
        let mut restored = AlkaliApp::default();
        restored.restore(&snapshot);
        assert_eq!(restored.bpm, 110.0);
        assert_eq!(restored.key_shift, 2.0);
        assert_eq!(restored.tracks[0].loop_beats, 3.5);
        assert_eq!(
            restored.tracks[0].auto_env,
            vec![
                EnvPoint::new(0.0, 0.2),
                EnvPoint::with_curve(4.0, 0.8, "fast")
            ]
        );
        assert_eq!(
            restored.tracks[0].surround_env,
            vec![EnvPoint::new(0.0, -1.0), EnvPoint::new(8.0, 1.0)]
        );
    }

    #[test]
    fn export_midi_includes_midi_track_events() {
        let source = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/hybrid/Hybrid Drums.mid"
        );
        let mut track = test_track(source);
        track.kind = "midi".into();
        track.events = vec![Event::new(0.0, 4.0)];
        let bytes = export_midi(&[track], 120.0);
        let midi = alkali_midi::parse_smf(&bytes).expect("valid exported SMF");
        assert!(!midi.notes.is_empty());
        assert!(midi.notes.iter().all(|n| n.start_beat < 4.0));
        assert_eq!(
            midi.notes.len(),
            alkali_midi::parse_smf(&std::fs::read(source).expect("read fixture midi"))
                .expect("parse fixture midi")
                .notes
                .iter()
                .filter(|n| n.start_beat < 4.0)
                .count()
        );
    }

    #[test]
    fn chopper_slices_roundtrip_per_track_source_and_old_projects_load() {
        let mut app = AlkaliApp::default();
        assert!(app.tracks.len() >= 2);
        let src0 = app.tracks[0].source.clone();
        let src1 = app.tracks[1].source.clone();
        app.persist_chopper_slices(0, &src0, &[0.2, 0.6]);
        app.persist_chopper_slices(0, "other.wav", &[0.5]);
        app.persist_chopper_slices(1, &src1, &[]); // explicitly cleared
        let json = app.snapshot();
        assert!(json.contains("chopper_slices_by_source"));

        let mut restored = AlkaliApp::default();
        restored.restore(&json);
        assert_eq!(restored.seed_chopper_slices(0, &src0), vec![0.2, 0.6]);
        assert_eq!(restored.seed_chopper_slices(0, "other.wav"), vec![0.5]);
        // Cleared stays cleared, not reset to the default quarters.
        assert!(restored.seed_chopper_slices(1, &src1).is_empty());
        // Never-sliced pair seeds the defaults.
        assert_eq!(
            restored.seed_chopper_slices(1, "never.wav"),
            gui_ext::DEFAULT_CHOPPER_SLICES.to_vec()
        );

        // Old project JSON without the field loads and seeds defaults.
        let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
        for track in value["tracks"].as_array_mut().unwrap() {
            track
                .as_object_mut()
                .unwrap()
                .remove("chopper_slices_by_source");
        }
        let mut old = AlkaliApp::default();
        old.restore(&value.to_string());
        assert_eq!(
            old.seed_chopper_slices(0, &src0),
            gui_ext::DEFAULT_CHOPPER_SLICES.to_vec()
        );
    }

    #[test]
    fn step_note_channel_off_velocity_serde_compat() {
        // Pair/triple/full-without-new-fields forms default to 0/0.
        let pair: StepNote = serde_json::from_str("[1.0, 60]").unwrap();
        assert_eq!((pair.channel, pair.off_velocity), (0, 0));
        let triple: StepNote = serde_json::from_str("[1.0, 60, 90]").unwrap();
        assert_eq!((triple.channel, triple.off_velocity), (0, 0));
        let old_full: StepNote =
            serde_json::from_str(r#"{"beat":1.0,"pitch":60,"velocity":90,"length":0.5}"#).unwrap();
        assert_eq!((old_full.channel, old_full.off_velocity), (0, 0));
        // New fields roundtrip and clamp.
        let note = StepNote {
            channel: 9,
            off_velocity: 64,
            ..StepNote::new(2.0, 61)
        };
        let back: StepNote = serde_json::from_str(&serde_json::to_string(&note).unwrap()).unwrap();
        assert_eq!(back, note);
        let clamped: StepNote =
            serde_json::from_str(r#"{"beat":0.0,"pitch":60,"channel":99,"off_velocity":200}"#)
                .unwrap();
        assert_eq!((clamped.channel, clamped.off_velocity), (15, 127));
    }

    #[test]
    fn export_midi_respects_step_note_channel_and_off_velocity() {
        let mut track = test_track("midi");
        track.kind = "midi".into();
        track.step_notes = vec![StepNote {
            channel: 9,
            off_velocity: 64,
            ..StepNote::new(0.0, 38)
        }];
        let bytes = export_midi(&[track], 120.0);
        assert!(bytes.windows(3).any(|w| w == [0x99, 38, 100]));
        assert!(bytes.windows(3).any(|w| w == [0x89, 38, 64]));
        let midi = alkali_midi::parse_smf(&bytes).expect("valid SMF");
        assert_eq!(midi.notes.len(), 1);
        assert_eq!(midi.notes[0].channel, 9);
        assert_eq!(midi.notes[0].off_velocity, 64);
    }

    #[test]
    fn menu_shortcut_label_follows_rebind() {
        let mut app = AlkaliApp::default();
        assert_eq!(app.shortcut_label("file.new"), "Ctrl+N");
        app.key_bindings
            .map
            .insert("file.new".into(), KeyBinding::new("M", true, true, false));
        assert_eq!(app.shortcut_label("file.new"), "Ctrl+Shift+M");
        assert_eq!(
            gui_ext::context_shortcut(&app.key_bindings, "Cut", "Ctrl+X"),
            app.shortcut_label("edit.cut")
        );
        // New reference actions exist with their defaults.
        assert_eq!(app.shortcut_label("edit.select_all"), "Ctrl+A");
        assert_eq!(app.shortcut_label("view.zoom_normal"), "F9");
        assert_eq!(app.shortcut_label("view.minimize_tracks"), "~");
        assert_eq!(app.shortcut_label("track.rename"), "F2");
        assert_eq!(app.shortcut_label("help.contents"), "F1");
        assert_eq!(app.shortcut_label("view.show_bus"), "U");
        assert_eq!(app.shortcut_label("view.snap_mode"), "Ctrl+F8");
    }

    #[test]
    fn snap_grid_rounds_to_configured_grid_and_clamps() {
        assert_eq!(snap_grid(1.12, 0.25), 1.0);
        assert_eq!(snap_grid(1.13, 0.25), 1.25);
        assert_eq!(snap_grid(3.9, 1.0), 4.0);
        assert_eq!(snap_grid(-10.0, 0.5), 0.0);
        assert_eq!(snap_grid(1000.0, 2.0), TOTAL_BEATS);
        assert!(snap_grid(1.0, 0.0).is_finite());
    }
    #[test]
    fn normalise_peak_hits_target_and_attenuates_loud_signal() {
        let mut quiet = vec![0.25f32; 16];
        let (was, gain) = normalise_peak(&mut quiet);
        assert!((was - alkali_audiofile::peak_dbfs(&[0.25f32; 16])).abs() < 1e-4);
        assert!(gain > 1.0);
        assert!((alkali_audiofile::peak_dbfs(&quiet) - (-0.3)).abs() < 0.01);
        assert!(quiet.iter().all(|s| s.is_finite() && s.abs() < 1.0));

        let mut loud = vec![1.0f32, -1.0];
        let (_was, gain) = normalise_peak(&mut loud);
        assert!(gain < 1.0);
        assert!((alkali_audiofile::peak_dbfs(&loud) - (-0.3)).abs() < 0.01);
    }

    #[test]
    fn normalise_lufs_hits_target_caps_gain_and_clamps_samples() {
        let mut steady = vec![0.1f32; 1024];
        let (was, gain) = normalise_lufs(&mut steady);
        assert!((was - alkali_audiofile::loudness_lufs_approx(&[0.1f32; 1024])).abs() < 1e-4);
        assert!(gain > 1.0);
        assert!(gain < 4.0);
        assert!((alkali_audiofile::loudness_lufs_approx(&steady) - (-14.0)).abs() < 0.01);
        assert!(steady.iter().all(|s| s.abs() <= 0.99));

        let mut quiet = vec![0.0f32; 1024];
        quiet[0] = 0.5;
        quiet[1] = -0.5;
        let (_was, capped) = normalise_lufs(&mut quiet);
        assert_close(capped, 4.0);
        assert_close(quiet[0], 0.99);
        assert_close(quiet[1], -0.99);
        assert!(quiet.iter().all(|s| s.abs() <= 0.99));
    }

    #[test]
    fn safe_stem_filename_sanitises_unsafe_characters() {
        assert_eq!(safe_stem_filename(0, "Chords (Am)"), "00-Chords--Am-.wav");
        assert_eq!(safe_stem_filename(3, "Lead/Vox:*?"), "03-Lead-Vox---.wav");
        assert_eq!(safe_stem_filename(12, "Bass"), "12-Bass.wav");
        assert_eq!(safe_stem_filename(0, ""), "00-.wav");
        for name in ["Chords (Am)", "Lead/Vox:*?", "..\\..\\evil"] {
            let out = safe_stem_filename(7, name);
            assert!(out.ends_with(".wav"));
            assert!(!out.contains('/') && !out.contains('\\') && !out.contains(".."));
            assert!(out
                .trim_end_matches(".wav")
                .chars()
                .all(|c| c.is_alphanumeric() || c == '-'));
        }
    }

    #[test]
    fn frozen_track_naming_and_state_update() {
        assert_eq!(frozen_track_filename(0), "alkali-frozen-0.wav");
        assert_eq!(frozen_track_filename(12), "alkali-frozen-12.wav");

        let mut track = test_track("chords");
        track.events = vec![Event::new(0.0, 8.0)];
        freeze_track(&mut track, frozen_track_filename(2));
        assert_eq!(track.source, "alkali-frozen-2.wav");
        assert_eq!(track.kind, "oneshot");
        assert_eq!(track.events, vec![Event::new(0.0, TOTAL_BEATS)]);
    }

    #[test]
    fn tracks_to_musicxml_writes_parts_tempo_and_notes() {
        let mut lead = test_track("chords");
        lead.name = "Lead & Synth".into();
        lead.step_notes = vec![StepNote::new(0.0, 60), StepNote::new(1.0, 67)];
        let xml = tracks_to_musicxml(&[lead], 120.0);
        assert!(xml.contains("<score-partwise version=\"3.1\">"));
        assert!(xml.contains("<part-name>Lead &amp; Synth</part-name>"));
        assert!(xml.contains("<sound tempo=\"120\"/>"));
        assert!(xml.contains("<step>C</step>"));
        assert!(xml.contains("<step>G</step>"));
        assert!(xml.contains("<octave>4</octave>"));
    }

    #[test]
    fn audio_to_step_notes_detects_a440_and_ignores_silence() {
        let sr = 44_100u32;
        let samples: Vec<f32> = (0..sr as usize / 2)
            .flat_map(|i| {
                let s = (i as f32 * 440.0 * std::f32::consts::TAU / sr as f32).sin() * 0.5;
                [s, s]
            })
            .collect();
        let notes = audio_to_step_notes(&samples, sr, 120.0);
        assert!(!notes.is_empty());
        assert!(notes.iter().any(|n| n.pitch == 69), "{notes:?}");
        assert!(notes
            .iter()
            .all(|n| n.beat.is_finite() && n.beat >= 0.0 && n.pitch <= 127));
        assert!(audio_to_step_notes(&[], sr, 120.0).is_empty());
        assert!(audio_to_step_notes(&vec![0.0f32; 4096], sr, 120.0).is_empty());
    }

    #[test]
    fn publish_html_contains_bpm_key_and_audio_filename() {
        let html = publish_html(128.0, -3.0);
        assert!(html.starts_with("<!doctype html>"));
        assert!(html.contains("128 BPM"));
        assert!(html.contains("key -3"));
        assert!(html.contains("<audio controls src=\"alkali-publish.wav\"></audio>"));
        let sharp = publish_html(120.4, 2.0);
        assert!(sharp.contains("120 BPM"));
        assert!(sharp.contains("key +2"));
    }

    #[test]
    fn pack_project_zip_writes_project_json_and_referenced_media() {
        let dir = temp_path("zip-dir");
        std::fs::create_dir_all(&dir).unwrap();
        let drums = dir.join("drums.wav");
        let vox = dir.join("vox.wav");
        std::fs::write(&drums, b"drums-bytes").unwrap();
        std::fs::write(&vox, b"vox-bytes").unwrap();
        let zip_path = temp_path("project.zip");
        let snapshot = r#"{"bpm":120.0,"key_shift":0.0,"tracks":[]}"#;
        let missing = dir.join("missing.wav");
        let tracks = vec![
            test_track(drums.to_str().unwrap()),
            test_track("chords"),
            test_track(vox.to_str().unwrap()),
            test_track(missing.to_str().unwrap()),
        ];

        let report = pack_project_zip(&zip_path, snapshot, &tracks).expect("pack zip");
        assert_eq!(report.files, 3);
        assert_eq!(report.missing.len(), 1);
        assert!(report.missing[0].contains("missing.wav"));

        let file = std::fs::File::open(&zip_path).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        let mut names: Vec<String> = archive.file_names().map(str::to_string).collect();
        names.sort();
        assert_eq!(names, ["media/drums.wav", "media/vox.wav", "project.json"]);

        let mut project = String::new();
        archive
            .by_name("project.json")
            .unwrap()
            .read_to_string(&mut project)
            .unwrap();
        assert_eq!(project, snapshot);

        let mut media = Vec::new();
        archive
            .by_name("media/drums.wav")
            .unwrap()
            .read_to_end(&mut media)
            .unwrap();
        assert_eq!(media, b"drums-bytes");
        drop(archive);

        let _ = std::fs::remove_file(&zip_path);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn find_cd_tool_checks_in_priority_order_without_host_tools() {
        assert_eq!(find_cd_tool(|_| false), None);
        assert_eq!(find_cd_tool(|_| true), Some("wodim"));
        assert_eq!(
            find_cd_tool(|tool| tool == "cdrecord" || tool == "xorriso"),
            Some("cdrecord")
        );
        assert_eq!(
            find_cd_tool(|tool| tool == "cdrdao" || tool == "xorriso"),
            Some("cdrdao")
        );
        assert_eq!(find_cd_tool(|tool| tool == "xorriso"), Some("xorriso"));
    }

    #[test]
    fn beats_duration_seconds_matches_tempo() {
        assert_close(beats_duration_seconds(8.0, 120.0), 4.0);
        assert_close(beats_duration_seconds(8.0, 60.0), 8.0);
        assert_close(beats_duration_seconds(8.0, 240.0), 2.0);
        assert_close(beats_duration_seconds(4.0, 120.0), 2.0);
    }

    #[test]
    fn select_loop_region_sets_selection_and_formats_status() {
        let mut selection = None;
        let status = select_loop_region(&mut selection, (0.0, 32.0));
        assert_eq!(selection, Some((0.0, 32.0)));
        assert_eq!(status, "Time selection 0-32 beats");

        let status = select_loop_region(&mut selection, (1.4, 8.6));
        assert_eq!(selection, Some((1.4, 8.6)));
        assert_eq!(status, "Time selection 1-9 beats");
    }

    #[test]
    fn midi_sync_status_formats_success_and_errors() {
        assert_eq!(
            midi_sync_status("MIDI clock", Ok("Port A".into())),
            "Sending MIDI clock to Port A"
        );
        assert_eq!(
            midi_sync_status("MIDI clock", Err("no port".into())),
            "MIDI clock: no port"
        );
        assert_eq!(
            midi_sync_status("MTC", Ok("Port B".into())),
            "Sending MTC to Port B"
        );
        assert_eq!(
            midi_sync_status("MTC", Err("no port".into())),
            "MTC: no port"
        );
    }

    #[test]
    fn event_wire_accepts_legacy_pair_and_full_state_roundtrips() {
        let old: Event = serde_json::from_value(serde_json::json!([2.0, 4.0])).unwrap();
        assert_eq!(old, Event::new(2.0, 4.0));
        let mut ev = Event::new(1.0, 4.0);
        ev.source_start = 0.5;
        ev.fade_in = 0.25;
        ev.fade_out = 0.5;
        ev.fade_curve = "sharp".into();
        let json = serde_json::to_value(ev.clone()).unwrap();
        let back: Event = serde_json::from_value(json).unwrap();
        assert_eq!(back, ev);
    }

    #[test]
    fn split_event_preserves_source_offset_and_edge_fades() {
        let mut ev = Event::new(2.0, 8.0);
        ev.source_start = 1.0;
        ev.fade_in = 0.5;
        ev.fade_out = 0.75;
        assert!(split_event(&ev, 2.0).is_none());
        assert!(split_event(&ev, 10.0).is_none());
        let (left, right) = split_event(&ev, 5.0).unwrap();
        assert_eq!(left.start, 2.0);
        assert_eq!(left.length, 3.0);
        assert_eq!(left.source_start, 1.0);
        assert_eq!(left.fade_in, 0.5);
        assert_eq!(left.fade_out, 0.0);
        assert_eq!(right.start, 5.0);
        assert_eq!(right.length, 5.0);
        assert_eq!(right.source_start, 4.0);
        assert_eq!(right.fade_in, 0.0);
        assert_eq!(right.fade_out, 0.75);
        assert_eq!(right.end(), ev.end());
    }

    #[test]
    fn full_project_state_roundtrips_through_snapshot() {
        let mut app = AlkaliApp {
            bpm: 132.0,
            key_shift: 2.0,
            key_root: 9,
            key_major: false,
            end_beat: 96.0,
            time_sig_num: 7,
            time_sig_den: 8,
            markers: vec![4.0, 12.0],
            tempo_env: vec![EnvPoint::new(0.0, 1.0), EnvPoint::new(8.0, 1.25)],
            key_env: vec![EnvPoint::new(0.0, 0.0), EnvPoint::new(8.0, 2.0)],
            grid_snap: 0.25,
            loop_enabled: false,
            loop_region: (4.0, 16.0),
            punch_enabled: true,
            vca_gains: [0.5, 0.75, 1.0, 1.25],
            light_theme: true,
            show_timecode: true,
            ..Default::default()
        };
        let mut track = test_track("x.wav");
        track.soundfont = "kit.dls".into();
        track.bus_target = 2;
        track.surround_env = vec![EnvPoint::new(0.0, -1.0), EnvPoint::new(4.0, 1.0)];
        let mut ev = Event::new(1.0, 4.0);
        ev.source_start = 2.0;
        ev.fade_in = 0.5;
        ev.fade_out = 1.0;
        ev.fade_curve = "hold".into();
        track.events = vec![ev];
        app.tracks = vec![track];
        let snapshot = app.snapshot();
        let mut restored = AlkaliApp::default();
        restored.restore(&snapshot);
        assert_eq!(restored.snapshot(), snapshot);
        assert_eq!(restored.key_root, 9);
        assert!(!restored.key_major);
        assert_eq!(restored.end_beat, 96.0);
        assert_eq!((restored.time_sig_num, restored.time_sig_den), (7, 8));
        assert_eq!(restored.markers, vec![4.0, 12.0]);
        assert_eq!(restored.tracks[0].soundfont, "kit.dls");
        assert_eq!(restored.tracks[0].bus_target, 2);
        assert_eq!(restored.tracks[0].events[0].source_start, 2.0);
        assert_eq!(restored.tracks[0].events[0].fade_curve, "hold");
    }

    #[test]
    fn effective_key_shift_adds_project_root_delta_for_rooted_tracks() {
        let app = AlkaliApp {
            key_root: 0,
            key_shift: 1.0,
            ..Default::default()
        };
        let mut track = test_track("rooted.wav");
        track.root_note = Some(69); // A
        assert_close(app.effective_key_shift(&track) as f32, 4.0); // +3 to C, +1 manual
        let mut drums = test_track("drums.wav");
        drums.root_note = None;
        assert_close(app.effective_key_shift(&drums) as f32, 1.0);
        assert_eq!(app.key_label(), "C major");
    }

    #[test]
    fn paint_event_source_offset_and_curve_fades() {
        let frames = 44_100usize;
        let mut samples = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let v = i as f32 / frames as f32;
            samples.extend_from_slice(&[v, v]);
        }
        let wav = Wav {
            sample_rate: SR,
            channels: 2,
            samples,
            loop_meta: None,
        };
        let mut mix = vec![0.0f32; SR as usize * 2];
        // 60 BPM => 44100 frames per beat. 0.005 beat offset = 220 frames.
        paint_event_into(
            &mut mix, &wav, 0.0, 0.02, 0.005, 0.005, 0.005, "smooth", 1.0, 60.0,
        );
        assert!(mix[0].abs() < 1e-4, "fade-in starts at zero: {}", mix[0]);
        assert!(mix[2] > 0.0);
        let mut sharp = vec![0.0f32; SR as usize * 2];
        paint_event_into(
            &mut sharp, &wav, 0.0, 0.02, 0.005, 0.005, 0.005, "sharp", 1.0, 60.0,
        );
        assert!(sharp[2] < mix[2], "sharp fade is quieter early than smooth");
    }

    #[test]
    fn bus_track_receives_routed_send_and_mute_removes_it() {
        let path = temp_wav_path("bus-src");
        let wav = click_track_wav(1, SR);
        std::fs::write(&path, write_wav(&wav)).unwrap();
        let mut app = AlkaliApp {
            bpm: 120.0,
            end_beat: 4.0,
            ..Default::default()
        };
        let mut src = test_track(path.to_str().unwrap());
        src.events = vec![Event::new(0.0, 4.0)];
        src.bus_send = 1.0;
        src.bus_target = 1;
        let mut bus = blank_track("Bus", "bus", [1, 2, 3]);
        bus.volume = 1.0;
        app.tracks = vec![src, bus];
        let with_bus = app.render_mix();
        let energy_with: f32 = with_bus.iter().map(|s| s * s).sum();
        app.tracks[1].muted = true;
        let muted = app.render_mix();
        let energy_muted: f32 = muted.iter().map(|s| s * s).sum();
        assert!(energy_with.is_finite() && energy_muted.is_finite());
        assert!(
            energy_with > energy_muted * 1.1,
            "bus should add signal: {energy_with} vs {energy_muted}"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn midi_track_uses_soundfont_path_when_set() {
        let mid = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/hybrid/Hybrid Drums.mid"
        );
        let font = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/hybrid/LoFi Drum Kit.dls"
        );
        let mut app = AlkaliApp {
            bpm: 122.0,
            end_beat: 4.0,
            ..Default::default()
        };
        let mut track = test_track(mid);
        track.kind = "midi".into();
        track.soundfont = font.into();
        track.events = vec![Event::new(0.0, 4.0)];
        app.tracks = vec![track];
        let mix = app.render_mix();
        assert!(mix.iter().all(|s| s.is_finite()));
        assert!(
            mix.iter().any(|s| s.abs() > 1e-4),
            "soundfont render should produce audio"
        );
    }
    #[test]
    fn step_note_old_pair_json_still_loads() {
        let n: StepNote = serde_json::from_str("[1.5, 67]").unwrap();
        assert_eq!(n, StepNote::new(1.5, 67));
        let n: StepNote = serde_json::from_str("[1.5, 67, 42]").unwrap();
        assert_eq!(n.velocity, 42);
        let n: StepNote =
            serde_json::from_str(r#"{"beat":2.0,"pitch":60,"velocity":9,"length":1.25}"#).unwrap();
        assert_eq!((n.velocity, n.length), (9, 1.25));
        // Track JSON with old step_notes pairs.
        let track: Track = serde_json::from_value(serde_json::json!({
            "name": "M", "color": [1,2,3], "muted": false, "solo": false,
            "events": [], "kind": "midi", "step_notes": [[0.0, 60], [1.0, 62]]
        }))
        .unwrap();
        assert_eq!(track.step_notes[1].velocity, 100);
    }

    #[test]
    fn tempo_markers_integrate_and_invert() {
        let markers = [(8.0, 60.0)];
        // 8 beats at 120 = 4s, then 8 beats at 60 = 8s.
        assert!((beat_to_seconds(&markers, 120.0, 16.0) - 12.0).abs() < 1e-9);
        assert!((seconds_to_beat(&markers, 120.0, 12.0) - 16.0).abs() < 1e-4);
        assert_eq!(bpm_at_beat(&markers, 120.0, 4.0), 120.0);
        assert_eq!(bpm_at_beat(&markers, 120.0, 8.0), 60.0);
        assert!((beat_to_seconds(&[], 120.0, 8.0) - 4.0).abs() < 1e-9);
        let mix = vec![0.5f32; SR as usize * 2 * 8];
        let warped = warp_tempo_markers(&mix, &markers, 120.0, 16.0);
        assert_eq!(warped.len() / 2, SR as usize * 12);
    }

    #[test]
    fn cue_sheet_and_rip_tool_and_video_paths() {
        let cue = cue_sheet(&[], &[8.0], 120.0, "alkali-disc.bin");
        assert!(cue.contains("TRACK 01 AUDIO"));
        assert!(cue.contains("TRACK 02 AUDIO"));
        assert!(cue.contains("INDEX 01 00:04:00"), "{cue}");
        assert_eq!(find_rip_tool(|t| t == "cdparanoia"), Some("cdparanoia"));
        assert_eq!(find_rip_tool(|_| false), None);
        assert!(is_video_path("clip.MP4"));
        assert!(!is_video_path("loop.wav"));
        let ppm = b"P6\n2 1\n255\n\xff\x00\x00\x00\xff\x00";
        let img = parse_ppm(ppm).unwrap();
        assert_eq!(img.size, [2, 1]);
        assert!(parse_ppm(b"nope").is_none());
    }

    #[test]
    fn tempo_and_cd_markers_persist_in_snapshot() {
        let app = AlkaliApp {
            tempo_markers: vec![(8.0, 90.0)],
            cd_markers: vec![0.0, 16.0],
            ..Default::default()
        };
        let snap = app.snapshot();
        let mut restored = AlkaliApp::default();
        restored.restore(&snap);
        assert_eq!(restored.tempo_markers, vec![(8.0, 90.0)]);
        assert_eq!(restored.cd_markers, vec![0.0, 16.0]);
        // Old project JSON without the new fields loads with defaults.
        let old = r#"{"bpm":120.0,"key_shift":0.0,"tracks":[]}"#;
        restored.restore(old);
        assert!(restored.tempo_markers.is_empty());
        assert!(restored.cd_markers.is_empty());
    }

    #[test]
    fn key_bindings_defaults_cover_map_without_conflicts() {
        let bindings = KeyBindings::default();
        assert!(KEY_ACTIONS.len() >= 90, "{}", KEY_ACTIONS.len());
        assert_eq!(bindings.conflicts(), Vec::<String>::new());
        // Every default key name parses back to an egui key.
        for (id, _, key, ..) in KEY_ACTIONS {
            assert!(key_from_name(key).is_some(), "{id}: {key}");
            assert!(bindings.binding(id).is_some(), "{id}");
        }
        // Spot-check original defaults.
        let m = egui::Modifiers::default();
        assert_eq!(
            bindings.action_for(egui::Key::Space, m),
            Some("transport.play_stop")
        );
        assert_eq!(
            bindings.action_for(
                egui::Key::Num3,
                egui::Modifiers {
                    alt: true,
                    ..Default::default()
                }
            ),
            Some("window.mixer")
        );
        assert_eq!(
            bindings.action_for(
                egui::Key::Z,
                egui::Modifiers {
                    ctrl: true,
                    shift: true,
                    ..Default::default()
                }
            ),
            Some("edit.redo")
        );
        // Exact modifier match: plain S is split, Ctrl+S is save.
        assert_eq!(bindings.action_for(egui::Key::S, m), Some("edit.split"));
        assert_eq!(
            bindings.action_for(
                egui::Key::S,
                egui::Modifiers {
                    ctrl: true,
                    ..Default::default()
                }
            ),
            Some("file.save")
        );
    }

    #[test]
    fn key_bindings_rebind_conflict_and_persistence() {
        let mut app = AlkaliApp::default();
        app.key_bindings.map.insert(
            "transport.play_stop".into(),
            KeyBinding::new("F9", false, false, false),
        );
        // Bindings are app preferences (persisted via ext settings),
        // not project data: snapshots carry defaults and restoring a
        // project/undo snapshot never overrides the user's bindings.
        let snap = app.snapshot();
        let mut restored = AlkaliApp::default();
        restored.key_bindings.map.insert(
            "transport.play_stop".into(),
            KeyBinding::new("F9", false, false, false),
        );
        restored.restore(&snap);
        assert_eq!(
            restored
                .key_bindings
                .action_for(egui::Key::F9, egui::Modifiers::default()),
            Some("transport.play_stop")
        );
        assert_eq!(restored.snapshot(), snap);
        // Old projects without bindings load fine and leave the
        // user's bindings alone.
        restored.restore(r#"{"bpm":120.0,"key_shift":0.0,"tracks":[]}"#);
        assert_eq!(
            restored
                .key_bindings
                .action_for(egui::Key::F9, egui::Modifiers::default()),
            Some("transport.play_stop")
        );
        // Conflict detection.
        let mut bindings = KeyBindings::default();
        bindings.map.insert(
            "edit.split".into(),
            KeyBinding::new("Space", false, false, false),
        );
        assert!(bindings
            .conflicts()
            .iter()
            .any(|c| c.contains("edit.split")));
    }

    #[test]
    fn key_actions_drive_loop_markers_and_editing() {
        let ctx = egui::Context::default();
        let mut app = AlkaliApp {
            cursor_beat: 8.0,
            ..Default::default()
        };
        app.run_key_action(&ctx, "loop.set_in");
        assert_eq!(app.loop_region.0, 8.0);
        app.run_key_action(&ctx, "loop.double");
        let doubled = app.loop_region;
        app.run_key_action(&ctx, "loop.restore");
        assert_ne!(app.loop_region, doubled);
        app.run_key_action(&ctx, "marker.add");
        assert_eq!(app.markers, vec![8.0]);
        app.run_key_action(&ctx, "marker.time");
        app.run_key_action(&ctx, "marker.command");
        app.run_key_action(&ctx, "marker.region");
        assert_eq!(app.time_markers, vec![8.0]);
        assert_eq!(app.command_markers, vec![8.0]);
        assert_eq!(app.cd_markers, vec![8.0]);
        app.run_key_action(&ctx, "view.snap");
        assert!(!app.snap_enabled);
        app.run_key_action(&ctx, "view.zoom_in");
        assert!(app.zoom > 1.0);
        // Fades toggle on selected event.
        app.selected = Some((0, 0));
        app.run_key_action(&ctx, "edit.fades");
        assert!(app.tracks[0].events[0].fade_in > 0.0);
        app.run_key_action(&ctx, "edit.fades");
        assert_eq!(app.tracks[0].events[0].fade_in, 0.0);
        // Pitch / gain / mute / solo.
        app.run_key_action(&ctx, "pitch.up_octave");
        assert_eq!(app.tracks[0].root_note, Some(72));
        let gain = app.tracks[0].clip_gain;
        app.run_key_action(&ctx, "edit.gain_up");
        assert!(app.tracks[0].clip_gain > gain);
        app.run_key_action(&ctx, "track.mute");
        assert!(app.tracks[0].muted);
        // Window toggles (set explicitly: persisted prefs may vary).
        app.show_mixer = true;
        app.light_theme = true;
        assert!(app.show_mixer && app.light_theme);
        app.run_key_action(&ctx, "window.mixer");
        assert!(!app.show_mixer);
        app.run_key_action(&ctx, "window.mixer");
        assert!(app.show_mixer);
        app.run_key_action(&ctx, "window.track_view");
        assert!(app.show_mixer && app.show_explorer);
    }
    #[test]
    fn old_track_json_gets_new_field_defaults() {
        let track = test_track("loop.wav");
        assert_eq!(track.plugin_chain_json, "");
        assert_eq!(track.synth_bank_msb, 0);
        assert_eq!(track.synth_bank_lsb, 0);
        assert_eq!(track.synth_program, 0);
        assert_close(track.surround_center, 0.7);
        assert_close(track.surround_smoothness, 1.0);
    }

    #[test]
    fn add_media_as_assigns_requested_kind() {
        let path = temp_wav_path("kind");
        let wav = Wav {
            sample_rate: SR,
            channels: 2,
            samples: vec![0.25; SR as usize * 2],
            loop_meta: None,
        };
        std::fs::write(&path, write_wav(&wav)).unwrap();
        let mut app = AlkaliApp::default();
        let before = app.tracks.len();
        app.add_media_as(&path.to_string_lossy(), "oneshot");
        assert_eq!(app.tracks.len(), before + 1);
        let track = app.tracks.last().unwrap();
        assert_eq!(track.kind, "oneshot");
        assert_eq!(track.source, path.to_string_lossy());
        app.add_media_as(&path.to_string_lossy(), "loop");
        assert_eq!(app.tracks.last().unwrap().kind, "loop");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn explorer_rename_updates_track_sources() {
        let mut app = AlkaliApp::default();
        app.tracks[0].source = "/tmp/old-name.wav".into();
        app.tracks[0].takes = vec!["/tmp/old-name.wav".into()];
        app.explorer_selected = Some("/tmp/old-name.wav".into());
        app.handle_explorer_action(gui_explorer_full::ExplorerAction::Renamed {
            from: std::path::PathBuf::from("/tmp/old-name.wav"),
            to: std::path::PathBuf::from("/tmp/new-name.wav"),
        });
        assert_eq!(app.tracks[0].source, "/tmp/new-name.wav");
        assert_eq!(app.tracks[0].takes, vec!["/tmp/new-name.wav".to_string()]);
        assert_eq!(app.explorer_selected.as_deref(), Some("/tmp/new-name.wav"));
    }

    #[test]
    fn beat_map_result_applies_to_track_and_project_tempo() {
        let mut app = AlkaliApp {
            beat_map_target: Some(BeatMapTarget::Track(0)),
            ..Default::default()
        };
        let result = gui_parity::BeatMapResult {
            file_name: "chords".into(),
            tempo_bpm: 128.0,
            downbeat_offset_secs: 0.1,
            measure_secs: 1.875,
            beats_per_measure: 4,
            beats: vec![0.1, 0.57, 1.04, 1.51],
            total_beats: 16.0,
            measures: 4,
            change_project_tempo: true,
            preserve_pitch: false,
            write_loop_metadata: false,
        };
        app.apply_beat_map_result(result);
        assert_eq!(app.tracks[0].kind, "beatmapped");
        assert_eq!(app.tracks[0].detected_bpm, Some(128.0));
        assert_eq!(app.tracks[0].beat_map.len(), 4);
        assert!((app.bpm - 128.0).abs() < 0.01);
    }

    #[test]
    fn chopper_insert_and_chop_events() {
        let mut app = AlkaliApp {
            selected: Some((0, 0)),
            current_track: 0,
            ..Default::default()
        };
        app.chopper.set_source(2.0, 8.0);
        app.chopper.slices = vec![0.25, 0.5, 0.75];
        let events_before = app.tracks[0].events.len();
        app.handle_chopper_action(
            gui_parity::ChopperAction::InsertSlice {
                segment: 1,
                start_frac: 0.25,
                end_frac: 0.5,
                start_secs: 0.5,
                end_secs: 1.0,
            },
            vec![0.25, 0.5, 0.75],
        );
        assert_eq!(app.tracks[0].events.len(), events_before + 1);
        // Chop the original first event into slice events.
        app.selected = Some((0, 0));
        let first_len = app.tracks[0].events[0].length;
        let pieces = app
            .chopper
            .chop_events_for_event(app.tracks[0].events[0].start, first_len);
        assert_eq!(pieces.len(), 4);
        app.handle_chopper_action(
            gui_parity::ChopperAction::ChopToEvents(pieces),
            vec![0.25, 0.5, 0.75],
        );
        assert!(app.tracks[0].events.len() > events_before + 1);
    }

    #[test]
    fn audit_multi_select_fit_and_insert_time() {
        let mut app = AlkaliApp::default();
        let total: usize = app.tracks.iter().map(|t| t.events.len()).sum();
        assert!(total >= 3);
        let all: Vec<(usize, usize)> = app
            .tracks
            .iter()
            .enumerate()
            .flat_map(|(ti, t)| (0..t.events.len()).map(move |ei| (ti, ei)))
            .collect();
        app.select_events(all, "Select All");
        assert_eq!(app.selected_events.len(), total);
        // Fit to Time resizes the selected event.
        app.selected = Some((0, 0));
        app.fit_selected_to_time(3.5);
        assert!((app.tracks[0].events[0].length - 3.5).abs() < 0.001);
        // Insert Time shifts later events and markers.
        app.cursor_beat = 0.0;
        let first_start = app.tracks[0].events[0].start;
        app.markers.push(2.0);
        app.insert_time(4.0);
        assert!((app.tracks[0].events[0].start - first_start - 4.0).abs() < 0.001);
        assert!(app.markers.contains(&6.0));
        // Multi-delete removes every selected event.
        let all: Vec<(usize, usize)> = app
            .tracks
            .iter()
            .enumerate()
            .flat_map(|(ti, t)| (0..t.events.len()).map(move |ei| (ti, ei)))
            .collect();
        app.select_events(all, "Select All");
        let ctx = egui::Context::default();
        app.act(&ctx, "edit.delete");
        assert!(app.tracks.iter().all(|t| t.events.is_empty()));
        assert!(app.selected_events.is_empty());
    }

    #[test]
    fn audit_snap_grid_only_ignores_markers() {
        let mut app = AlkaliApp {
            grid_snap: 1.0,
            markers: vec![2.2],
            snap_grid_only: false,
            ..Default::default()
        };
        assert!((app.snap_beat_app(2.18, 64.0) - 2.2).abs() < 0.001);
        app.snap_grid_only = true;
        assert!((app.snap_beat_app(2.18, 64.0) - 2.0).abs() < 0.001);
    }

    #[test]
    fn audit_publish_html_escapes_title() {
        let html = publish_html_titled("A <B>", "C & D", 120.0, 0.0);
        assert!(html.contains("A &lt;B&gt;"));
        assert!(html.contains("by C &amp; D"));
    }

    #[test]
    fn prefs_effects_apply_to_live_state() {
        let mut app = AlkaliApp::default();
        app.dialog_state.prefs.snap = false;
        app.dialog_state.prefs.ripple_edits = true;
        app.dialog_state.prefs.theme_light = false;
        app.dialog_state.prefs.decoded_audio_limit_gb = 4;
        app.apply_prefs_effects(false);
        assert!(!app.snap_enabled);
        assert!(app.ripple);
        assert!(!app.light_theme);
        assert_eq!(app.theme_mode, gui_theme::ThemeMode::Dark);
        assert!(app.ext.prefs.ripple_edits);
        assert_eq!(
            alkali_audiofile::decoded_audio_sample_limit(),
            (4u64 << 30) / 4
        );
        app.dialog_state.prefs.decoded_audio_limit_gb = 2;
        app.apply_prefs_effects(false);
        assert_eq!(
            alkali_audiofile::decoded_audio_sample_limit(),
            (2u64 << 30) / 4
        );
    }

    #[test]
    fn theme_is_app_pref_not_project_or_undo_data() {
        let mut app = AlkaliApp::default();
        app.set_theme_mode(gui_theme::ThemeMode::Auto);
        // Auto mirrors the resolved theme, not blanket light.
        assert_eq!(app.light_theme, !gui_theme::is_dark());
        assert_eq!(app.dialog_state.prefs.theme_light, app.light_theme);
        // Unrelated prefs apply must not clobber Auto.
        app.apply_prefs_effects(false);
        assert_eq!(app.theme_mode, gui_theme::ThemeMode::Auto);
        // Project snapshots carry neutral theme/bindings, and
        // restoring one (open or undo) never overrides the app pref.
        let snapshot = app.snapshot();
        assert!(snapshot.contains("\"theme_mode\":\"light\""));
        let mut restored = AlkaliApp::default();
        restored.set_theme_mode(gui_theme::ThemeMode::Dark);
        restored.restore(&snapshot);
        assert_eq!(restored.theme_mode, gui_theme::ThemeMode::Dark);
        assert!(!restored.light_theme);
        // Choosing Auto in Preferences reaches the live mode.
        app.dialog_state.prefs.set_theme_mode("auto");
        app.apply_prefs_effects(false);
        assert_eq!(app.theme_mode, gui_theme::ThemeMode::Auto);
    }

    #[test]
    fn legacy_open_replaces_tracks_and_sets_tempo() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/hybrid/Hybrid.acd"
        );
        let mut app = AlkaliApp::default();
        app.load_legacy_project(path, true);
        assert_eq!(app.tracks.len(), 8);
        assert!((app.bpm - 122.0).abs() < 1.0);
        // Full project length, loop off: no 32-beat intro loop.
        assert!(app.end_beat >= 244.0, "end_beat {}", app.end_beat);
        assert!(!app.loop_enabled);
        assert_eq!(app.loop_region, (0.0, app.end_beat));
        // MIDI tracks keep their kind (not silent audio tracks).
        let midi: Vec<_> = app.tracks.iter().filter(|t| t.kind == "midi").collect();
        assert_eq!(midi.len(), 3);
        // Untitled + unsaved: Ctrl+S will ask, New/Open will confirm.
        assert!(app.project_path.is_empty());
        assert!(app.is_dirty());
        assert!(app.status.starts_with("Imported "));
    }

    #[test]
    fn legacy_acd_bak_opens_and_save_never_overwrites_backup() {
        let fixture = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/hybrid/Hybrid.acd"
        );
        let bak = temp_path("Hybrid.ACD.BAK");
        std::fs::copy(fixture, &bak).unwrap();
        let before = std::fs::read(&bak).unwrap();
        let mut app = AlkaliApp::default();
        app.ext.recent_limit = 0;
        app.open_project_path_direct(bak.to_string_lossy().into_owned());
        assert_eq!(app.tracks.len(), 8);
        assert!((app.bpm - 122.0).abs() < 1.0);
        assert!(app.project_path.is_empty(), "untitled, Save asks");
        assert_eq!(app.legacy_source_path, bak.to_string_lossy());
        assert!(
            alkali_project::legacy_project_save_as_name(&app.legacy_source_path)
                .is_some_and(|n| n.ends_with("-Hybrid.ACD.json")),
            "save-as name strips .bak"
        );
        // Even an explicit save_to the backup is refused, untouched.
        assert!(!app.save_to(&bak.to_string_lossy()));
        assert_eq!(std::fs::read(&bak).unwrap(), before);
        let _ = std::fs::remove_file(&bak);
    }

    #[test]
    fn first_launch_demo_is_untitled_and_not_dirty() {
        let app = AlkaliApp::default();
        assert!(app.project_path.is_empty());
        assert!(!app.is_dirty());
        assert!(app.status.contains("Demo project (not saved)"));
    }

    #[test]
    fn new_empty_project_is_empty_and_clean() {
        let mut app = AlkaliApp::default();
        app.new_empty_project();
        assert!(app.tracks.is_empty());
        assert!(!app.loop_enabled);
        assert!(!app.is_dirty());
        assert!(app.project_path.is_empty());
    }

    #[test]
    fn dirty_tracking_save_and_failed_open() {
        let mut app = AlkaliApp::default();
        app.new_empty_project();
        app.bpm = 99.0;
        assert!(app.is_dirty());
        let path = temp_path("dirty.json");
        let path_s = path.to_string_lossy().into_owned();
        assert!(app.save_to(&path_s));
        assert!(!app.is_dirty());
        assert_eq!(app.project_path, path_s);
        // Corrupt file: open fails, path + project untouched.
        let bad = temp_path("corrupt.json");
        std::fs::write(&bad, "{not json").unwrap();
        app.bpm = 88.0;
        assert!(!app.load_from(&bad.to_string_lossy()));
        assert_eq!(app.project_path, path_s);
        assert_eq!(app.bpm, 88.0);
        assert!(app.error_dialog.is_some());
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&bad);
    }

    #[test]
    fn sanitize_repairs_corrupt_project_numbers() {
        let mut app = AlkaliApp::default();
        app.new_empty_project();
        let mut proj: Project = serde_json::from_str(&app.snapshot()).unwrap();
        proj.bpm = 0.0;
        proj.end_beat = f32::NAN;
        proj.loop_region = (50.0, 10.0);
        sanitize_project(&mut proj);
        assert_eq!(proj.bpm, 120.0);
        assert!(proj.end_beat.is_finite() && proj.end_beat >= 1.0);
        assert!(proj.loop_region.1 > proj.loop_region.0);
    }

    #[test]
    fn env_delete_on_miss_is_noop_until_select_all() {
        use gui_ext::gui_full_c::EnvMenuAction;
        let mut app = AlkaliApp::default();
        assert!(!app.tracks.is_empty());
        app.tracks[0].vol_env = vec![(0.0, 1.0).into(), (4.0, 0.5).into(), (8.0, 1.0).into()];
        app.env_mode = EnvMode::Volume;
        app.env_select_all = false;
        app.run_env_action(0, usize::MAX, EnvMenuAction::Delete);
        assert_eq!(app.tracks[0].vol_env.len(), 3, "miss must not delete all");
        app.run_env_action(0, usize::MAX, EnvMenuAction::SelectAll);
        app.run_env_action(0, usize::MAX, EnvMenuAction::Delete);
        assert!(app.tracks[0].vol_env.is_empty());
    }

    #[test]
    fn natural_cmp_orders_numbers() {
        use std::cmp::Ordering::*;
        assert_eq!(natural_cmp("take2.wav", "take10.wav"), Less);
        assert_eq!(natural_cmp("take10.wav", "take2.wav"), Greater);
        assert_eq!(natural_cmp("a.wav", "a.wav"), Equal);
    }

    #[test]
    fn pack_reports_collisions_and_packs_soundfont() {
        let dir = temp_path("pack-collide");
        let a = dir.join("a");
        let b = dir.join("b");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("loop.wav"), b"one").unwrap();
        std::fs::write(b.join("loop.wav"), b"two").unwrap();
        std::fs::write(a.join("kit.dls"), b"dls").unwrap();
        let mut t1 = test_track(&a.join("loop.wav").to_string_lossy());
        t1.soundfont = a.join("kit.dls").to_string_lossy().into_owned();
        let t2 = test_track(&b.join("loop.wav").to_string_lossy());
        let zip_path = temp_path("collide.zip");
        let report = pack_project_zip(&zip_path, "{\"tracks\":[]}", &[t1, t2]).expect("pack");
        assert_eq!(report.files, 4); // project.json + 2 loops + dls
        assert_eq!(report.renamed.len(), 1);
        assert!(report.missing.is_empty());
        let file = std::fs::File::open(&zip_path).unwrap();
        let archive = zip::ZipArchive::new(file).unwrap();
        let names: Vec<String> = archive.file_names().map(str::to_string).collect();
        assert!(names.iter().any(|n| n == "media/loop.wav"));
        assert!(names.iter().any(|n| n == "media/loop-2.wav"));
        assert!(names.iter().any(|n| n == "media/kit.dls"));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_file(&zip_path);
    }

    #[test]
    fn adversarial_sanitize_crafted_project() {
        let mut app = AlkaliApp::default();
        let mut project = app.project_state();
        project.vca_gains = [f32::NAN, 1e30, 1.0, 1.0];
        project.tempo_markers = vec![(-5.0, 120.0), (1e30, f64::INFINITY)];
        project.marker_names = vec![(f32::NAN, "x".into()), (-1.0, "y".into())];
        let track = &mut project.tracks[0];
        track.fx_cutoff = f32::NAN;
        track.fx_drive = 1e30;
        track.eq_low = -1e30;
        track.pitch_shift = f32::INFINITY;
        track.surround_x = 99.0;
        track.row_height = f32::NAN;
        track.detected_bpm = Some(f64::INFINITY);
        track.root_note = Some(255);
        track.midi_channel = 999;
        track.vca_group = 999;
        track.bus_target = 999_999;
        track.sidechain_from = -99;
        track.vol_env = vec![EnvPoint::new(-4.0, 1e30)];
        track.pan_env = vec![EnvPoint::new(0.0, -99.0)];
        track.playlists = vec![vec![Event::new(f32::NAN, f32::INFINITY)]];
        track.active_playlist = usize::MAX;
        track.cc_events = vec![(f32::NAN, 200, 200, 200)];
        sanitize_project(&mut project);
        assert!(project.vca_gains.iter().all(|g| g.is_finite() && *g <= 4.0));
        assert_eq!(project.marker_names.len(), 1);
        let track = &project.tracks[0];
        assert!(track.fx_cutoff.is_finite());
        assert!(track.fx_drive <= 1.0 && track.eq_low >= -24.0);
        assert!(track.pitch_shift.is_finite() && track.surround_x <= 1.0);
        assert_eq!(track.detected_bpm, None);
        assert_eq!(track.root_note, Some(127));
        assert_eq!(track.midi_channel, 15);
        assert_eq!(track.bus_target, -1);
        assert_eq!(track.sidechain_from, -1);
        assert_eq!(track.vol_env[0].1, 1.5);
        assert_eq!(track.pan_env[0].1, -1.0);
        assert_eq!(track.active_playlist, 0);
        assert!(track.playlists[0][0].start.is_finite());
        assert!(track.cc_events.is_empty());
        // Applying it must not panic either.
        app.apply_project(project);
    }

    /// GUI atomic_write: read-only directory + writable file
    /// falls back to in-place write; symlinks are written
    /// through, not replaced. (As root the temp path succeeds
    /// despite the mode bits; non-root run proves the fallback.)
    #[cfg(unix)]
    #[test]
    fn atomic_write_readonly_dir_and_symlink() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = temp_path("atomic-ro");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("project.json");
        std::fs::write(&file, b"old").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o666)).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        let result = atomic_write(&file, b"new-content");
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755));
        result.unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"new-content");
        // Symlink: target updated, link itself preserved.
        let target = dir.join("real.json");
        std::fs::write(&target, b"old").unwrap();
        let link = dir.join("link.json");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        atomic_write(&link, b"through").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"through");
        assert!(std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn adversarial_explorer_listing_and_fifo_guards() {
        let dir = temp_path("explorer-weird");
        std::fs::create_dir_all(dir.join("fake.wav")).unwrap(); // dir named .wav
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("unicod\u{00e9}-\u{1f3b5}.wav"), b"x").unwrap();
        std::fs::write(dir.join("notes.txt"), b"x").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("loop-b.wav", dir.join("loop-a.wav")).unwrap();
            std::os::unix::fs::symlink("loop-a.wav", dir.join("loop-b.wav")).unwrap();
            std::os::unix::fs::symlink("missing.wav", dir.join("broken.wav")).unwrap();
            let _ = std::process::Command::new("mkfifo")
                .arg(dir.join("pipe.wav"))
                .status();
            // Non-UTF-8 names: a media file and a folder count
            // as hidden; a non-media file does not (it would not
            // be listed anyway). None may appear as a path.
            use std::os::unix::ffi::OsStrExt as _;
            let bad_wav = std::ffi::OsStr::from_bytes(b"bad-\xff.wav");
            std::fs::write(dir.join(bad_wav), b"x").unwrap();
            let bad_dir = std::ffi::OsStr::from_bytes(b"dir-\xfe");
            std::fs::create_dir_all(dir.join(bad_dir)).unwrap();
            let bad_txt = std::ffi::OsStr::from_bytes(b"notes-\xff.txt");
            std::fs::write(dir.join(bad_txt), b"x").unwrap();
        }
        let (readable, dirs, entries, hidden) = explorer_listing(dir.to_str().unwrap());
        assert!(readable);
        assert!(dirs.iter().any(|d| d.ends_with("sub")));
        assert_eq!(entries.len(), 1, "{entries:?}");
        assert!(entries[0].contains("unicod"));
        #[cfg(unix)]
        assert_eq!(hidden, 2, "non-UTF-8 media + folder counted, not listed");
        #[cfg(not(unix))]
        assert_eq!(hidden, 0);
        // Missing / no-perm style dir reports unreadable.
        let (readable, _, _, _) = explorer_listing("/nonexistent-alkali-dir-xyz");
        assert!(!readable);
        // FIFO / directory sources never block or decode.
        assert!(load_source(dir.join("fake.wav").to_str().unwrap()).is_none());
        #[cfg(unix)]
        {
            let fifo = dir.join("pipe.wav");
            if fifo.exists() {
                assert!(load_source(fifo.to_str().unwrap()).is_none());
                // Opening a FIFO project must fail fast, unchanged.
                let mut app = AlkaliApp::default();
                let before = app.tracks.len();
                assert!(!app.load_from(fifo.to_str().unwrap()));
                app.load_legacy_project(fifo.to_str().unwrap(), true);
                assert_eq!(app.tracks.len(), before);
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn adversarial_undo_storm_dedup_and_byte_cap() {
        let mut app = AlkaliApp::default();
        app.push_undo_snapshot("same".into());
        app.push_undo_snapshot("same".into());
        app.push_undo_snapshot("same".into());
        assert_eq!(app.undo_stack.len(), 1);
        // 3 x 30 MiB distinct snapshots: total capped at 64 MiB.
        for i in 0..3 {
            app.push_undo_snapshot(format!("{i}").repeat(30 * 1024 * 1024));
        }
        let total: usize = app.undo_stack.iter().map(String::len).sum();
        assert!(total <= 64 * 1024 * 1024, "undo bytes {total}");
        assert!(!app.undo_stack.is_empty());
    }

    #[test]
    fn adversarial_mixer_duplicate_names_frame() {
        // Two strips with the same display name (and one named
        // "Master") render with distinct strip ids, all solo/mute
        // extremes, without panic.
        let ctx = egui::Context::default();
        let mut vols = [0.0f32, 4.0, f32::NAN];
        let mut mutes = [true, true, false];
        let mut solos = [true, true, true];
        let mut meters: Vec<gui_parity::MeterState> =
            (0..3).map(|_| gui_parity::MeterState::default()).collect();
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show_inside(ui, |ui| {
                ui.horizontal(|ui| {
                    for i in 0..3 {
                        let name = if i == 2 { "Master" } else { "Loop" };
                        AlkaliApp::mixer_strip_ui(
                            ui,
                            64.0,
                            "1",
                            name,
                            i,
                            &mut vols[i],
                            0.5,
                            &mut mutes[i],
                            &mut solos[i],
                            (1.0, 1.0),
                            &mut meters[i],
                            None,
                            None,
                            false,
                        );
                    }
                });
            });
        });
    }
}
