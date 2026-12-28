//! M2 timeline UI: paint / erase / select on a beat grid, loop-painting style.
//! Tracks hold painted events (start beat, length beats); the demo
//! loops are conformed to project tempo/key on render.

use eframe::egui;
use egui_phosphor::regular as ph;
use serde::{Deserialize, Serialize};

use crate::{bass, chords, conform, drums, paint_event_into, SR};
use alkali_audiofile::{read_wav, write_wav, write_wav24, Wav};

#[path = "gui_dialogs.rs"]
#[allow(dead_code)]
mod gui_dialogs;
#[path = "gui_ext.rs"]
mod gui_ext;
#[path = "gui_parity.rs"]
#[allow(dead_code)]
mod gui_parity;
use gui_ext::is_explorer_media;

const TOTAL_BEATS: f32 = 64.0;
const LOOP_BEATS: f32 = 8.0;

type Stem = (
    f32,
    f32,
    Vec<f32>,
    Vec<(f32, f32)>,
    Vec<(f32, f32)>,
    Vec<(f32, f32)>,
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
        s.push_str(&self.key);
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
    ("file.close", "Close", "F4", true, false, false),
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
        "Cycle snap grid",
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
    ("track.bus", "Add bus track", "U", false, false, false),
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
        false,
        true,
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
/// still load (velocity 100, length 0.5 beats).
#[derive(Clone, Copy, Serialize, PartialEq, Debug)]
struct StepNote {
    beat: f32,
    pitch: u8,
    #[serde(default = "default_velocity")]
    velocity: u8,
    #[serde(default = "default_note_length")]
    length: f32,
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
            } => StepNote {
                beat,
                pitch,
                velocity: velocity.clamp(1, 127),
                length: length.max(0.05),
            },
        })
    }
}

#[derive(Clone, Copy, PartialEq)]
enum NoteDrag {
    Move,
    Resize,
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
    vol_env: Vec<(f32, f32)>,
    #[serde(default)]
    pan_env: Vec<(f32, f32)>,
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
    auto_env: Vec<(f32, f32)>,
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
    surround_env: Vec<(f32, f32)>,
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
    surround_y_env: Vec<(f32, f32)>,
    /// LFE send keyframes (beat, gain 0..1).
    #[serde(default)]
    lfe_env: Vec<(f32, f32)>,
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
    tempo_env: Vec<(f32, f32)>,
    /// Real tempo markers (beat, BPM); piecewise-constant from each marker.
    #[serde(default)]
    tempo_markers: Vec<(f32, f64)>,
    /// Markers flagged as CD track starts (beats).
    #[serde(default)]
    cd_markers: Vec<f32>,
    #[serde(default)]
    key_env: Vec<(f32, f32)>,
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
fn default_vca_gains() -> [f32; 4] {
    [1.0; 4]
}

pub struct AlkaliApp {
    bpm: f64,
    key_shift: f64,
    key_root: i32,
    key_major: bool,
    end_beat: f32,
    project_path: String,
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
    tempo_env: Vec<(f32, f32)>,
    tempo_markers: Vec<(f32, f64)>,
    cd_markers: Vec<f32>,
    selected_note: Option<usize>,
    note_drag: Option<(usize, NoteDrag, f32, i32)>,
    video_thumbs: std::collections::HashMap<String, Vec<egui::TextureHandle>>,
    key_env: Vec<(f32, f32)>,
    undo_stack: Vec<String>,
    redo_stack: Vec<String>,
    markers: Vec<f32>,
    metronome: bool,
    last_autosave: std::time::Instant,
    editor_params: Vec<alkali_plugins::ParamInfo>,
    light_theme: bool,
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
    /// Live notes in flight: (track, pitch, start_beat, velocity).
    live_notes: Vec<(usize, u8, f32, u8)>,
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
    /// Current player is Explorer preview (vs project playback).
    player_is_preview: bool,
    master_peak: (f32, f32),
    preview_peak: (f32, f32),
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
    plugin_category: String,
    project_title: String,
    project_artist: String,
    project_engineer: String,
    project_copyright: String,
    project_comments: String,
}

impl Default for AlkaliApp {
    fn default() -> Self {
        Self {
            bpm: 120.0,
            key_shift: 0.0,
            key_root: 0,
            key_major: true,
            end_beat: TOTAL_BEATS,
            project_path: "alkali-project.json".into(),
            event_clipboard: None,
            tool: Tool::Draw,
            tracks: vec![
                Track {
                    name: "Chords (Am)".into(),
                    source: "chords".into(),
                    volume: 0.5,
                    vol_env: vec![(0.0, 0.2), (8.0, 1.0), (24.0, 1.0), (32.0, 0.3)],
                    pan_env: vec![(0.0, -0.4), (32.0, 0.4)],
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
                    color: [90, 140, 220],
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
                    color: [220, 120, 80],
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
                    color: [110, 200, 130],
                    muted: false,
                    solo: false,
                    events: vec![Event::new(16.0, 16.0)],
                },
            ],
            selected: None,
            drag_start: None,
            status: "Paint with the mouse. Space = play/stop, Q = loop, I/O = loop in/out.".into(),
            player: None,
            loop_enabled: true,
            loop_region: (0.0, 32.0),
            current_track: 0,
            explorer_dir: ".".into(),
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
            note_drag: None,
            video_thumbs: std::collections::HashMap::new(),
            key_env: vec![],
            undo_stack: vec![],
            redo_stack: vec![],
            markers: vec![],
            metronome: false,
            last_autosave: std::time::Instant::now(),
            editor_params: vec![],
            light_theme: true,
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
            key_bindings: KeyBindings::default(),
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
            player_is_preview: false,
            master_peak: (0.0, 0.0),
            preview_peak: (0.0, 0.0),
            last_grid_w: 1600.0,
            ext: gui_ext::ExtState::load(),
            dock_tab: DockTab::Explorer,
            chopper_slices: vec![0.25, 0.5, 0.75],
            chopper_selected: None,
            ctx_menu: None,
            loop_drag: None,
            track_scroll: 0.0,
            explorer_hover: None,
            explorer_auto_preview: false,
            explorer_favorites: vec![],
            show_event_props: false,
            show_render_as: false,
            show_record_dialog: false,
            show_tempo_key: false,
            master_meter: gui_parity::MeterState::default(),
            preview_meter: gui_parity::MeterState::default(),
            bus_meters: vec![],
            dialog_state: DialogState::default(),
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
            plugin_category: "All".into(),
            project_title: String::new(),
            project_artist: String::new(),
            project_engineer: String::new(),
            project_copyright: String::new(),
            project_comments: String::new(),
        }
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
                .map(|(beat, v)| ((*beat as f64 * fps) as usize, *v as f64))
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
            .map(|(beat, v)| ((*beat as f64 * fps) as usize, *v as f64))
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
        let any_solo = self.tracks.iter().any(|t| t.solo && t.kind != "video");
        let mut bus = vec![0.0f32; mix.len()];
        let mut bus_inputs: std::collections::HashMap<usize, Vec<f32>> =
            std::collections::HashMap::new();
        let mut stems: Vec<Stem> = Vec::new();
        let mut stem_tracks: Vec<usize> = Vec::new();
        for (track_idx, track) in self.tracks.iter().enumerate() {
            let before = mix.clone();
            if track.muted
                || (any_solo && !track.solo)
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
                        channel: 0,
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
                        let notes: Vec<(f64, f64, u8, u8)> = all_notes
                            .iter()
                            .map(|n| (n.start_beat, n.length_beats, n.pitch, n.velocity))
                            .collect();
                        alkali_plugins::render_vst3_instrument(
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
                stems.push((
                    track.surround_x,
                    track.surround_y,
                    mix.iter().zip(before.iter()).map(|(a, b)| a - b).collect(),
                    track.surround_env.clone(),
                    track.surround_y_env.clone(),
                    track.lfe_env.clone(),
                    track.lfe_gain,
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
            for ev in &track.events {
                let start = ev.start as f64;
                paint_event_into(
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
                );
            }
            if apply_fx {
                apply_fx_chain(track, &mut stem, self.bpm);
            }
            self.mix_track_into(track, &stem, &mut mix, &mut bus, &mut bus_inputs);
            stems.push((
                track.surround_x,
                track.surround_y,
                mix.iter().zip(before.iter()).map(|(a, b)| a - b).collect(),
                track.surround_env.clone(),
                track.surround_y_env.clone(),
                track.lfe_env.clone(),
                track.lfe_gain,
            ));
            stem_tracks.push(track_idx);
        }
        // Bus tracks: receive post-fader sends, run their FX chain.
        for (i, track) in self.tracks.iter().enumerate() {
            if track.kind != "bus" || track.muted || (any_solo && !track.solo) {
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
            for &(beat, mult) in &self.tempo_env {
                markers.push((beat, self.bpm * mult.clamp(0.25, 4.0) as f64));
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
        for ((_, _, stem, _, _, _, _), &ti) in stems.iter().zip(stem_tracks.iter()) {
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
            self.key_env.clone()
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
                            .map(|(beat, v)| ((*beat as f64 * fps) as usize, *v as f64))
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
        let (mixer, plugin_note) = self.build_play_mixer(device_rate);
        let markers = self.play_markers.clone();
        let start_frame = (beat_to_seconds(&markers, self.bpm, start_beat) * device_rate as f64)
            .max(0.0) as usize;
        let slot = alkali_engine::snapshot_slot();
        self.snapshot_slot = Some(slot.clone());
        self.play_device_rate = device_rate;
        self.play_snapshot_hash = self.snapshot();
        self.snapshot_dirty_since = None;
        self.play_offset_beat = start_beat;
        let start = alkali_engine::StreamingPlayer::start_with_settings(
            &settings,
            8192,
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
                self.player_is_preview = false;
                let note = plugin_note.map(|e| format!("; {e}")).unwrap_or_default();
                self.status = format!(
                    "Playing, streaming (live edits swap in{note}; Space/Esc stops, Q toggles loop)"
                );
            }
            Err(e) => {
                self.snapshot_slot = None;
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
        let (mixer, note) = self.build_play_mixer(rate);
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
                    pitch, velocity, ..
                } => {
                    self.status =
                        format!("MIDI in: note {pitch} vel {velocity} -> track {}", ti + 1);
                    if playing && self.tracks.get(ti).is_some_and(|t| t.kind == "midi") {
                        self.live_notes.push((ti, pitch, beat, velocity));
                    } else if !playing {
                        self.audition_note(ti, pitch, velocity);
                    }
                }
                E::NoteOff { pitch, .. } => {
                    if !playing {
                        self.audition_note_off(pitch);
                    }
                    if let Some(pos) = self
                        .live_notes
                        .iter()
                        .position(|&(t, p, _, _)| t == ti && p == pitch)
                    {
                        let (_, _, start, velocity) = self.live_notes.remove(pos);
                        if let Some(track) = self.tracks.get_mut(ti) {
                            track.step_notes.push(StepNote {
                                beat: start,
                                pitch,
                                velocity,
                                length: (beat - start).max(0.25),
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
        for (x, y, stem, env, y_env, lfe_env, lfe_gain) in &stems {
            let mut lp = 0.0f32;
            for f in 0..frames {
                let beat = (f as f64 / fps) as f32;
                let py = env_at(y_env, beat, *y).clamp(-1.0, 1.0);
                // Constant-power gains: front/rear from Y, left/right from X.
                let front = ((1.0 - py) / 2.0).sqrt();
                let rear = ((1.0 + py) / 2.0).sqrt();
                let px = env_at(env, beat, *x).clamp(-1.0, 1.0);
                let left = ((1.0 - px) / 2.0).sqrt();
                let right = ((1.0 + px) / 2.0).sqrt();
                let centre = front * (1.0 - px.abs()) * 0.7;
                let l = stem[f * 2];
                let r = stem[f * 2 + 1];
                let mono = (l + r) * 0.5;
                lp += 0.02 * (mono - lp);
                out[f * 6] += l * front * left * std::f32::consts::SQRT_2;
                out[f * 6 + 1] += r * front * right * std::f32::consts::SQRT_2;
                out[f * 6 + 2] += mono * centre;
                out[f * 6 + 3] += lp * env_at(lfe_env, beat, *lfe_gain).clamp(0.0, 1.5);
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
            list.sort_by(|a, b| a.partial_cmp(b).unwrap());
        }
    }

    fn record_8_beats(&mut self) {
        let seconds = beats_duration_seconds(8.0, self.bpm);
        match alkali_engine::record(seconds, SR) {
            Ok(samples) => {
                let wav = Wav {
                    sample_rate: SR,
                    channels: 2,
                    samples,
                    loop_meta: None,
                };
                let _ = std::fs::write("alkali-recorded.wav", write_wav(&wav));
                self.push_undo();
                let mut track = blank_track("Recorded", "oneshot", [220, 90, 90]);
                track.source = "alkali-recorded.wav".into();
                track.events = vec![Event::new(self.cursor_beat, 8.0)];
                self.tracks.push(track);
                self.current_track = self.tracks.len() - 1;
                self.status = "Recorded alkali-recorded.wav as new track".into();
            }
            Err(e) => self.status = format!("Record: {e}"),
        }
    }

    /// Execute one keyboard action by stable id (see KEY_ACTIONS).
    fn run_key_action(&mut self, ctx: &egui::Context, action: &str) {
        let limit = self.project_beats();
        let beat = snap_to(self.playhead_beat(), limit);
        match action {
            "file.new" | "file.new_bypass" => {
                let bindings = self.key_bindings.clone();
                *self = AlkaliApp::default();
                self.key_bindings = bindings;
                self.status = "New project".into();
            }
            "file.open" => self.load(),
            "file.save" => self.save(),
            "file.properties" => self.show_prefs = true,
            "file.close" => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            "window.track_view" => {
                self.status = "Track view focused".into();
            }
            "window.explorer" => self.show_explorer = !self.show_explorer,
            "window.clip_editor" => self.show_clip_editor = !self.show_clip_editor,
            "window.mixer" => self.show_mixer = !self.show_mixer,
            "window.video" => self.show_video = !self.show_video,
            "window.plugin" => self.show_plugin = !self.show_plugin,
            "window.track_props" => self.show_track_props = !self.show_track_props,
            "window.surround" => self.show_surround = !self.show_surround,
            "window.synth" => self.show_synth = !self.show_synth,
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
                self.goto_focus = true;
                self.status = "Go to beat: type a beat number, Enter confirms".into();
            }
            "nav.go_to_time" => {
                self.goto_time_mode = true;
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
                all.sort_by(|a, b| a.partial_cmp(b).unwrap());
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
                points.sort_by(|a, b| a.partial_cmp(b).unwrap());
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
                if let Some(s) = self.undo_stack.pop() {
                    self.redo_stack.push(self.snapshot());
                    self.restore(&s);
                    self.status = "Undo".into();
                }
            }
            "edit.redo" => {
                if let Some(s) = self.redo_stack.pop() {
                    self.undo_stack.push(self.snapshot());
                    self.restore(&s);
                    self.status = "Redo".into();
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
                if let Some((ti, ei)) = self.selected {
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
                    self.tracks[ti]
                        .events
                        .sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap());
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
                if let Some((t, e)) = self.selected.take() {
                    if t < self.tracks.len() && e < self.tracks[t].events.len() {
                        self.push_undo();
                        self.tracks[t].events.remove(e);
                        self.status = "Deleted event".into();
                    }
                } else if self.tracks.len() > 1 && self.current_track < self.tracks.len() {
                    self.push_undo();
                    self.tracks.remove(self.current_track);
                    self.current_track =
                        self.current_track.min(self.tracks.len().saturating_sub(1));
                    self.status = "Deleted track".into();
                }
            }
            "edit.split" => {
                if let Some((ti, ei)) = self.selected {
                    if let Some(ev) = self.tracks.get(ti).and_then(|t| t.events.get(ei)) {
                        if let Some((left, right)) = split_event(ev, beat) {
                            self.push_undo();
                            self.tracks[ti].events[ei] = left;
                            self.tracks[ti].events.push(right);
                            self.tracks[ti]
                                .events
                                .sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap());
                            self.status = "Split event at cursor".into();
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
                self.grid_snap = match self.grid_snap {
                    g if g < 0.5 => 0.5,
                    g if g < 1.0 => 1.0,
                    g if g < 2.0 => 2.0,
                    g if g < 4.0 => 4.0,
                    _ => 0.25,
                };
                self.status = format!("Snap grid {} beats", self.grid_snap);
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
                Self::add_marker_to(&mut self.markers, beat);
                self.status = format!("{} markers", self.markers.len());
            }
            "marker.time" => {
                Self::add_marker_to(&mut self.time_markers, beat);
                self.status = format!("{} time markers", self.time_markers.len());
            }
            "marker.command" => {
                Self::add_marker_to(&mut self.command_markers, beat);
                self.status = format!("{} command markers", self.command_markers.len());
            }
            "marker.tempo_key" => {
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
                    .sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
                self.status = format!("Tempo marker {:.0} BPM at beat {beat:.0}", self.bpm);
            }
            "marker.key" => {
                self.key_env.retain(|(b, _)| (b - beat).abs() > 0.01);
                self.key_env.push((beat, self.key_shift as f32));
                self.key_env.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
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
                Self::add_marker_to(&mut self.cd_markers, beat);
                self.status = format!("{} region/CD markers", self.cd_markers.len());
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
                if let Some(track) = self.tracks.get_mut(self.current_track) {
                    if track.pan_env.is_empty() {
                        track.pan_env = vec![(0.0, 0.0), (limit, 0.0)];
                        self.env_mode = EnvMode::Pan;
                        self.status = "Pan envelope inserted".into();
                    } else {
                        track.pan_env.clear();
                        self.status = "Pan envelope removed".into();
                    }
                }
            }
            "env.volume_toggle" => {
                if let Some(track) = self.tracks.get_mut(self.current_track) {
                    if track.vol_env.is_empty() {
                        track.vol_env = vec![(0.0, 1.0), (limit, 1.0)];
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
            "track.bus" => {
                self.push_undo();
                let n = self.tracks.iter().filter(|t| t.kind == "bus").count() + 1;
                let mut t = blank_track(&format!("Bus {n}"), "bus", [160, 160, 90]);
                t.bus_send = 1.0;
                self.tracks.push(t);
                self.status = "Bus track added".into();
            }
            "track.mute" => {
                if let Some(t) = self.tracks.get_mut(self.current_track) {
                    t.muted = !t.muted;
                }
            }
            "track.solo" => {
                if let Some(t) = self.tracks.get_mut(self.current_track) {
                    t.solo = !t.solo;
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
            light_theme: self.light_theme,
            show_timecode: self.show_timecode,
            key_bindings: self.key_bindings.clone(),
            time_markers: self.time_markers.clone(),
            command_markers: self.command_markers.clone(),
            master_volume: self.master_volume,
            master_muted: self.master_muted,
            master_solo: self.master_solo,
            preview_volume: self.preview_volume,
            preview_muted: self.preview_muted,
            preview_solo: self.preview_solo,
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
    fn apply_project(&mut self, p: Project) {
        self.bpm = p.bpm;
        self.key_shift = p.key_shift;
        self.tracks = p.tracks;
        self.end_beat = p.end_beat;
        self.key_root = p.key_root;
        self.key_major = p.key_major;
        self.time_sig_num = p.time_sig_num.clamp(1, 99);
        self.time_sig_den = if [1, 2, 4, 8, 16, 32].contains(&p.time_sig_den) {
            p.time_sig_den
        } else {
            4
        };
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
        self.light_theme = p.light_theme;
        self.show_timecode = p.show_timecode;
        self.key_bindings = p.key_bindings;
        self.time_markers = p.time_markers;
        self.command_markers = p.command_markers;
        self.master_volume = p.master_volume;
        self.master_muted = p.master_muted;
        self.master_solo = p.master_solo;
        self.preview_volume = p.preview_volume;
        self.preview_muted = p.preview_muted;
        self.preview_solo = p.preview_solo;
    }
    fn push_undo(&mut self) {
        self.undo_stack.push(self.snapshot());
        if self.undo_stack.len() > 100 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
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

    fn save(&mut self) {
        self.capture_plugin_states();
        let project = self.project_state();
        let path = self.project_path.clone();
        match serde_json::to_string_pretty(&project)
            .map_err(|e| e.to_string())
            .and_then(|s| std::fs::write(&path, s).map_err(|e| e.to_string()))
        {
            Ok(()) => {
                self.ext.note_recent(&path);
                self.status = format!("Saved {path}");
            }
            Err(e) => self.status = format!("Save failed: {e}"),
        }
    }

    fn load(&mut self) {
        let path = self.project_path.clone();
        match std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|s| serde_json::from_str::<Project>(&s).map_err(|e| e.to_string()))
        {
            Ok(p) => {
                self.apply_project(p);
                self.selected = None;
                self.ext.note_recent(&path);
                self.status = format!("Loaded {path}");
            }
            Err(e) => self.status = format!("Load failed: {e}"),
        }
    }
}

/// Linear interpolation over sorted envelope points; holds ends.
#[allow(dead_code)]
fn env_at_smooth(points: &[(f32, f32)], beat: f32, default: f32) -> f32 {
    // Smooth (cosine) fade shape between points.
    if points.is_empty() {
        return default;
    }
    if beat <= points[0].0 {
        return points[0].1;
    }
    for w in points.windows(2) {
        if beat <= w[1].0 {
            let span = (w[1].0 - w[0].0).max(1e-6);
            let t = (beat - w[0].0) / span;
            let s = 0.5 - 0.5 * (t * std::f32::consts::PI).cos();
            return w[0].1 + (w[1].1 - w[0].1) * s;
        }
    }
    points[points.len() - 1].1
}

fn env_at(points: &[(f32, f32)], beat: f32, default: f32) -> f32 {
    if points.is_empty() {
        return default;
    }
    if beat <= points[0].0 {
        return points[0].1;
    }
    for w in points.windows(2) {
        if beat <= w[1].0 {
            let span = (w[1].0 - w[0].0).max(1e-6);
            let t = (beat - w[0].0) / span;
            return w[0].1 + (w[1].1 - w[0].1) * t;
        }
    }
    points[points.len() - 1].1
}

fn load_source(source: &str) -> Option<Wav> {
    match source {
        "chords" => Some(chords()),
        "drums" => Some(drums()),
        "bass" => Some(bass()),
        path => alkali_audiofile::decode_audio_file(std::path::Path::new(path))
            .or_else(|| std::fs::read(path).ok().and_then(|b| read_wav(&b).ok())),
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
    match &wav.loop_meta {
        Some(a) => format!(
            "Audio, {:?}, {:.0} beats at {:.1} BPM, root note {}",
            a.meta.track_type,
            a.meta.beats,
            a.meta.tempo,
            a.meta
                .root_note
                .map(|n| n.to_string())
                .unwrap_or_else(|| "none".into())
        ),
        None => format!(
            "Audio, no loop-metadata chunk, {:.2}s",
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
    format!("<!doctype html><title>Alkali render</title><h1>Alkali render</h1><p>{:.0} BPM, key {:+.0}</p><audio controls src=\"alkali-publish.wav\"></audio>", bpm, key_shift)
}

fn pack_project_zip(
    path: &std::path::Path,
    snapshot: &str,
    tracks: &[Track],
) -> Result<usize, String> {
    use std::io::Write;
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    zip.start_file("project.json", opts)
        .map_err(|e| e.to_string())?;
    zip.write_all(snapshot.as_bytes())
        .map_err(|e| e.to_string())?;
    let mut count = 1;
    for track in tracks {
        if std::path::Path::new(&track.source).exists() {
            let name = std::path::Path::new(&track.source)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            zip.start_file(format!("media/{name}"), opts)
                .map_err(|e| e.to_string())?;
            let bytes = std::fs::read(&track.source).map_err(|e| e.to_string())?;
            zip.write_all(&bytes).map_err(|e| e.to_string())?;
            count += 1;
        }
    }
    zip.finish().map_err(|e| e.to_string())?;
    Ok(count)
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
    beats.sort_by(|a, b| a.partial_cmp(b).unwrap());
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
/// Header fader taper: position 0..=1 <-> -60..=+12 dB (0 = -Inf).
/// -6 dB (the default) sits at ~0.66 of travel, as in the reference.
fn fader_pos_to_volume(pos: f32) -> f32 {
    if pos <= 0.001 {
        0.0
    } else {
        let db = -60.0 + 72.0 * pos.clamp(0.0, 1.0).powf(0.7);
        10f32.powf(db / 20.0)
    }
}
fn volume_to_fader_pos(volume: f32) -> f32 {
    if volume <= 0.001 {
        0.0
    } else {
        let db = (20.0 * volume.log10()).clamp(-60.0, 12.0);
        ((db + 60.0) / 72.0).powf(1.0 / 0.7)
    }
}
/// Effective Preview/Master gains. Solo on either strip mutes the
/// other; mute always silences its own strip.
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
    let mut btn = egui::Button::new(label);
    if !shortcut.is_empty() {
        btn = btn.shortcut_text(shortcut);
    }
    let clicked = ui.add_enabled(enabled, btn).clicked();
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
    let btn = egui::Button::selectable(selected, egui::RichText::new(glyph).size(15.0))
        .min_size(egui::vec2(width, 22.0));
    ui.add_enabled(enabled, btn)
        .on_hover_text(tooltip)
        .clicked()
}

impl AlkaliApp {
    fn apply_theme(&self, ctx: &egui::Context) {
        let mut v = if self.light_theme {
            egui::Visuals::light()
        } else {
            egui::Visuals::dark()
        };
        if self.light_theme {
            let panel = egui::Color32::from_rgb(240, 240, 240);
            let sel = egui::Color32::from_rgb(180, 210, 234);
            v.panel_fill = panel;
            v.window_fill = panel;
            v.extreme_bg_color = egui::Color32::WHITE;
            v.faint_bg_color = egui::Color32::from_rgb(232, 232, 232);
            v.code_bg_color = egui::Color32::WHITE;
            v.override_text_color = Some(egui::Color32::BLACK);
            v.weak_text_color = Some(egui::Color32::from_gray(90));
            v.selection.bg_fill = sel;
            v.selection.stroke = egui::Stroke::new(1.0_f32, egui::Color32::BLACK);
            v.window_stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_gray(160));
            v.widgets.noninteractive.bg_fill = panel;
            v.widgets.noninteractive.weak_bg_fill = panel;
            v.widgets.noninteractive.bg_stroke =
                egui::Stroke::new(1.0_f32, egui::Color32::from_gray(192));
            v.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0_f32, egui::Color32::BLACK);
            v.widgets.inactive.bg_fill = panel;
            v.widgets.inactive.weak_bg_fill = panel;
            v.widgets.inactive.bg_stroke =
                egui::Stroke::new(1.0_f32, egui::Color32::from_gray(160));
            v.widgets.inactive.fg_stroke = egui::Stroke::new(1.0_f32, egui::Color32::BLACK);
            v.widgets.hovered.bg_fill = egui::Color32::WHITE;
            v.widgets.hovered.weak_bg_fill = egui::Color32::WHITE;
            v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_gray(120));
            v.widgets.hovered.fg_stroke = egui::Stroke::new(1.0_f32, egui::Color32::BLACK);
            v.widgets.active.bg_fill = sel;
            v.widgets.active.weak_bg_fill = sel;
            v.widgets.active.bg_stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_gray(90));
            v.widgets.active.fg_stroke = egui::Stroke::new(1.0_f32, egui::Color32::BLACK);
            v.widgets.open.bg_fill = egui::Color32::WHITE;
            v.widgets.open.weak_bg_fill = egui::Color32::WHITE;
            v.widgets.open.fg_stroke = egui::Stroke::new(1.0_f32, egui::Color32::BLACK);
        }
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
            style.spacing.item_spacing = egui::vec2(4.0, 2.0);
            style.spacing.button_padding = egui::vec2(4.0, 1.0);
            style.spacing.interact_size = egui::vec2(20.0, 16.0);
            style.spacing.slider_width = 100.0;
            style.spacing.slider_rail_height = 4.0;
            style.spacing.combo_width = 64.0;
            style.spacing.indent = 12.0;
            style.spacing.menu_margin = egui::Margin::same(2);
            style.spacing.window_margin = egui::Margin::same(4);
        });
    }

    fn act(&mut self, ctx: &egui::Context, action: &str) {
        self.run_key_action(ctx, action);
    }

    fn menu_bar_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if menu_item(ui, "New...", "Ctrl+N", true) {
                    self.act(ctx, "file.new");
                }
                if menu_item(ui, "Open...", "Ctrl+O", true) {
                    self.act(ctx, "file.open");
                }
                if menu_item(ui, "Save", "Ctrl+S", true) {
                    self.save();
                }
                if menu_item(ui, "Save As...", "", true) {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("Alkali project", &["json"])
                        .set_file_name("alkali-project.json")
                        .save_file()
                    {
                        self.project_path = path.to_string_lossy().into_owned();
                        self.save();
                    }
                }
                ui.separator();
                menu_item(ui, "Export Loops...", "", false);
                if menu_item(ui, "Render As...", "", true) {
                    self.show_render_as = true;
                }
                if menu_item(ui, "Extract Audio from CD...", "", true) {
                    self.rip_cd();
                }
                menu_item(ui, "Get Media from the Web...", "", false);
                menu_item(ui, "Publish Setup...", "", false);
                if menu_item(ui, "Publish...", "", true) {
                    let mix = self.render_mix();
                    let wav = Wav {
                        sample_rate: SR,
                        channels: 2,
                        samples: mix,
                        loop_meta: None,
                    };
                    let _ = std::fs::write("alkali-publish.wav", write_wav(&wav));
                    let _ = std::fs::write(
                        "alkali-publish.html",
                        publish_html(self.bpm, self.key_shift),
                    );
                    self.status = "Wrote alkali-publish.html + .wav".into();
                }
                ui.separator();
                if menu_item(ui, "Properties...", "Alt+Enter", true) {
                    self.show_project_props = true;
                }
                if menu_item(ui, "Exit", "Alt+F4", true) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                let recent = self.ext.recent.clone();
                if !recent.is_empty() {
                    ui.separator();
                    for (i, path) in recent.iter().take(5).enumerate() {
                        if menu_item(ui, &format!("{} {}", i + 1, path), "", true) {
                            self.project_path = path.clone();
                            self.load();
                        }
                    }
                }
                ui.separator();
                self.file_menu_ext(ui);
            });
            ui.menu_button("Edit", |ui| {
                if menu_item(ui, "Undo", "Ctrl+Z", !self.undo_stack.is_empty()) {
                    self.act(ctx, "edit.undo");
                }
                if menu_item(ui, "Redo", "Ctrl+Shift+Z", !self.redo_stack.is_empty()) {
                    self.act(ctx, "edit.redo");
                }
                ui.separator();
                if menu_item(ui, "Cut", "Ctrl+X", self.selected.is_some()) {
                    self.act(ctx, "edit.cut");
                }
                if menu_item(ui, "Copy", "Ctrl+C", self.selected.is_some()) {
                    self.act(ctx, "edit.copy");
                }
                if menu_item(ui, "Paste", "Ctrl+V", self.event_clipboard.is_some()) {
                    self.act(ctx, "edit.paste");
                }
                if menu_item(ui, "Delete", "Delete", self.selected.is_some()) {
                    self.act(ctx, "edit.delete");
                }
                if menu_item(ui, "Select All", "Ctrl+A", true) {
                    self.selected = self
                        .tracks
                        .iter()
                        .position(|t| !t.events.is_empty())
                        .map(|ti| (ti, 0));
                    self.status = "Select All (single-event selection model)".into();
                }
                if menu_item(
                    ui,
                    "Paste Repeat...",
                    "Ctrl+B",
                    self.event_clipboard.is_some(),
                ) {
                    self.act(ctx, "edit.paste_repeat");
                }
                if menu_item(
                    ui,
                    "Paste Insert",
                    "Ctrl+Shift+V",
                    self.event_clipboard.is_some(),
                ) {
                    self.act(ctx, "edit.paste_insert");
                }
                if menu_item(ui, "Trim", "Ctrl+T", self.selected.is_some()) {
                    self.act(ctx, "edit.trim");
                }
                if menu_item(ui, "Split", "S", self.selected.is_some()) {
                    self.act(ctx, "edit.split");
                }
                if menu_item(ui, "Join", "J", self.selected.is_some()) {
                    self.act(ctx, "edit.join");
                }
                menu_item(ui, "Fit to Time...", "", false);
                ui.menu_button("Editing Tool", |ui| {
                    for (tool, label, sc) in [
                        (Tool::Draw, "Draw", "Ctrl+D"),
                        (Tool::Select, "Selection", ""),
                        (Tool::Paint, "Paint", ""),
                        (Tool::Erase, "Erase", ""),
                        (Tool::Envelope, "Envelope", ""),
                        (Tool::TimeSelection, "Time Selection", ""),
                    ] {
                        if menu_item(ui, label, sc, true) {
                            self.set_tool(tool);
                        }
                    }
                    if menu_item(ui, "Next Tool", "D", true) {
                        self.act(ctx, "tool.cycle");
                    }
                    if menu_item(ui, "Previous Tool", "Shift+D", true) {
                        self.act(ctx, "tool.cycle_back");
                    }
                });
                ui.separator();
                if menu_item(ui, "Undo All", "", !self.undo_stack.is_empty()) {
                    while !self.undo_stack.is_empty() {
                        self.act(ctx, "edit.undo");
                    }
                }
                if menu_item(ui, "Clear Undo History...", "", true) {
                    self.undo_stack.clear();
                    self.redo_stack.clear();
                }
            });
            ui.menu_button("View", |ui| {
                ui.toggle_value(&mut self.show_toolbar, "Toolbar");
                ui.toggle_value(&mut self.show_status_bar, "Status Bar");
                if menu_item(ui, "Focus to Track View", "Alt+0", true) {
                    self.act(ctx, "window.track_view");
                }
                ui.toggle_value(&mut self.show_explorer, "Explorer    Alt+1");
                if ui
                    .toggle_value(&mut self.show_clip_editor, "Chopper    Alt+2")
                    .changed()
                    && self.show_clip_editor
                {
                    self.dock_tab = DockTab::Chopper;
                    self.show_explorer = true;
                }
                ui.toggle_value(&mut self.show_mixer, "Mixer    Alt+3");
                ui.toggle_value(&mut self.show_video, "Video    Alt+4");
                ui.toggle_value(&mut self.show_plugin, "Audio Plug-In    Alt+5");
                ui.toggle_value(&mut self.show_track_props, "Track Properties    Alt+6");
                ui.toggle_value(&mut self.show_surround, "Surround Panner    Alt+7");
                ui.toggle_value(&mut self.show_synth, "Soft Synth Properties    Alt+8");
                let has_video = self.tracks.iter().any(|t| t.kind == "video");
                menu_item(ui, "Show Video Track", "", has_video);
                ui.toggle_value(&mut self.show_bus_tracks, "Show Bus Tracks    U");
                ui.menu_button("Zoom", |ui| {
                    if menu_item(ui, "Normal", "F9", true) {
                        self.zoom = 1.0;
                    }
                    if menu_item(ui, "Edit", "Shift+F9", true) {
                        self.zoom = 4.0;
                    }
                    if menu_item(ui, "Overview", "Ctrl+F9", true) {
                        self.zoom =
                            (self.last_grid_w / 10.1 / self.project_beats()).clamp(0.2, 16.0);
                        self.view_start = 0.0;
                    }
                });
                ui.menu_button("Time Ruler", |ui| {
                    ui.toggle_value(&mut self.show_timecode, "Show Time Ruler");
                    for label in [
                        "Samples",
                        "Time",
                        "Seconds",
                        "Time & Frames",
                        "Absolute Frames",
                        "Feet and Frames 16mm (40 fps)",
                        "Feet and Frames 35mm (16 fps)",
                        "SMPTE Film Sync (24 fps)",
                        "SMPTE EBU (25 fps, Video)",
                        "SMPTE Non-Drop (29.97 fps, Video)",
                        "SMPTE Drop (29.97 fps, Video)",
                        "SMPTE 30 (30 fps, Audio)",
                    ] {
                        if menu_item(ui, label, "", true) {
                            self.show_timecode = label == "Time";
                            self.status = format!("Time ruler: {label}");
                        }
                    }
                    if menu_item(ui, "Set Time at Cursor", "", true) {
                        self.status = "Set Time at Cursor (ruler offset)".into();
                    }
                });
                ui.menu_button("Show Envelopes", |ui| {
                    if menu_item(ui, "Volume", "V", true) {
                        self.act(ctx, "env.volume");
                    }
                    if menu_item(ui, "Pan", "P", true) {
                        self.act(ctx, "env.pan");
                    }
                    if menu_item(ui, "Bus A", "", true) {
                        self.show_bus_tracks = !self.show_bus_tracks;
                    }
                });
                if menu_item(ui, "Minimize All Tracks", "~", true) {
                    self.collapsed_tracks = vec![true; self.tracks.len()];
                }
                ui.separator();
                ui.toggle_value(&mut self.show_event_list, "Event List");
                ui.toggle_value(&mut self.show_step_record, "Step Record");
                ui.toggle_value(&mut self.show_plugin_chooser, "Plug-In Chooser");
            });
            ui.menu_button("Insert", |ui| {
                if menu_item(ui, "Marker", "M", true) {
                    self.act(ctx, "marker.add");
                }
                if menu_item(ui, "Region", "R", true) {
                    self.act(ctx, "marker.region");
                }
                if menu_item(ui, "Time Marker", "H", true) {
                    self.act(ctx, "marker.time");
                }
                if menu_item(ui, "Tempo/Key/Time Signature Change...", "T/K", true) {
                    self.act(ctx, "marker.tempo_key");
                }
                if menu_item(ui, "Command...", "C", true) {
                    self.act(ctx, "marker.command");
                }
                if menu_item(ui, "MIDI Track", "Ctrl+Alt+Q", true) {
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
                }
                menu_item(ui, "Time...", "", false);
                ui.menu_button("Envelopes", |ui| {
                    if menu_item(ui, "Volume", "Shift+V", true) {
                        self.act(ctx, "env.volume_toggle");
                    }
                    if menu_item(ui, "Pan", "Shift+P", true) {
                        self.act(ctx, "env.pan_toggle");
                    }
                    menu_item(ui, "Bus A", "", false);
                    if menu_item(ui, "FX Automation...", "", true) {
                        self.act(ctx, "env.automation");
                    }
                });
            });
            ui.menu_button("Tools", |ui| {
                if menu_item(ui, "Render to New Track...", "Ctrl+M", true) {
                    self.act(ctx, "edit.render_to_track");
                }
                menu_item(ui, "Burn Track-at-Once Audio CD...", "", false);
                if menu_item(ui, "Reset All MIDI Ports", "Ctrl+Alt+F7", true) {
                    self.midi_listener = None;
                    self.status = "MIDI ports reset".into();
                }
                ui.separator();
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
            ui.menu_button("Options", |ui| {
                ui.menu_button("Snapping", |ui| {
                    if menu_item(ui, "Enable", "F8", true) {
                        self.act(ctx, "view.snap");
                    }
                    menu_item(ui, "Grid Only", "Ctrl+F8", false);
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
                        if menu_item(ui, label, "", true) {
                            self.grid_snap = beats;
                            self.snap_enabled = true;
                        }
                    }
                });
                ui.toggle_value(&mut self.ripple, "Ripple Edits    Ctrl+L");
                ui.toggle_value(&mut self.lock_envelopes, "Lock Envelopes to Events");
                if menu_item(ui, "Loop Playback", "Q", true) {
                    self.act(ctx, "transport.loop_play");
                }
                ui.toggle_value(&mut self.realtime_midi, "Enable Real-Time MIDI    Alt+F7");
                ui.toggle_value(&mut self.show_timecode, "Timecode");
                menu_item(ui, "Customize Toolbar...", "", false);
                if menu_item(ui, "Preferences...", "", true) {
                    self.show_prefs = true;
                }
            });
            ui.menu_button("Help", |ui| {
                menu_item(ui, "Contents and Index", "F1", false);
                if menu_item(ui, "What's This?", "Shift+F1", true) {
                    self.status = "What's This: hover any toolbar button for its tooltip".into();
                }
                if menu_item(ui, "Keyboard Shortcuts", "", true) {
                    self.show_prefs = true;
                }
                menu_item(ui, "Alkali on the Web", "", false);
                if menu_item(ui, "About Alkali", "", true) {
                    self.show_about = true;
                }
                ui.separator();
                ui.label("Space play, Q loop, I/O loop points, D tool,");
                ui.label("V/P envelopes, T/K tempo/key points, M marker,");
                ui.label("S split, J join, Z/X mute/solo, Ctrl+Z undo");
            });
            // Go-to field kept at the right of the menu bar (Ctrl+G target).
            ui.separator();
            ui.label("Go to");
            let goto_resp = ui.add(
                egui::TextEdit::singleline(&mut self.goto_beat)
                    .desired_width(50.0)
                    .hint_text(if self.goto_time_mode {
                        "seconds"
                    } else {
                        "beat"
                    }),
            );
            if self.goto_focus {
                goto_resp.request_focus();
                self.goto_focus = false;
            }
            if goto_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                if let Ok(value) = self.goto_beat.parse::<f32>() {
                    self.cursor_beat = if self.goto_time_mode {
                        (value as f64 * self.bpm / 60.0) as f32
                    } else {
                        value
                    }
                    .clamp(0.0, self.project_beats());
                    self.status = format!("Cursor at beat {:.2}", self.cursor_beat);
                }
            }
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
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if tool_btn(ui, ph::FILE_PLUS, "New (Ctrl+N)", false, true, 22.0) {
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
            if tool_btn(ui, ph::FLOPPY_DISK, "Save (Ctrl+S)", false, true, 22.0) {
                self.save();
            }
            if tool_btn(ui, ph::EXPORT, "Publish\u{2026}", false, true, 22.0) {
                self.status = "Publish: use File > Publish...".into();
            }
            ui.separator();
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
            if tool_btn(
                ui,
                ph::ARROW_COUNTER_CLOCKWISE,
                "Undo (Ctrl+Z)",
                false,
                !self.undo_stack.is_empty(),
                22.0,
            ) {
                self.act(ctx, "edit.undo");
            }
            if tool_btn(
                ui,
                ph::ARROW_CLOCKWISE,
                "Redo (Ctrl+Shift+Z)",
                false,
                !self.redo_stack.is_empty(),
                22.0,
            ) {
                self.act(ctx, "edit.redo");
            }
            ui.separator();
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
            for (tool, glyph, tip) in [
                (Tool::Draw, ph::PENCIL_SIMPLE, "Draw Tool (Ctrl+D)"),
                (Tool::Select, ph::CURSOR, "Selection Tool"),
                (Tool::Paint, ph::PAINT_BRUSH, "Paint Tool"),
                (Tool::Erase, ph::ERASER, "Erase Tool"),
                (Tool::Envelope, ph::CHART_LINE, "Envelope Tool"),
                (Tool::TimeSelection, ph::SELECTION, "Time Selection Tool"),
            ] {
                if tool_btn(ui, glyph, tip, self.tool == tool, true, 22.0) {
                    self.set_tool(tool);
                }
            }
            ui.separator();
            if tool_btn(
                ui,
                &format!("{} Get Media", ph::GLOBE),
                "Get Media from the Web\u{2026}",
                false,
                false,
                76.0,
            ) {
                self.status = "Get Media is not available offline".into();
            }
            tool_btn(
                ui,
                &format!("{} News", ph::NEWSPAPER),
                "News",
                false,
                false,
                56.0,
            );
            ui.separator();
            if tool_btn(
                ui,
                ph::QUESTION,
                "What's This Help (Shift+F1)",
                false,
                true,
                22.0,
            ) {
                self.status = "What's This: hover any toolbar button for its tooltip".into();
            }
        });
    }

    fn transport_strip_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let total = self.project_beats();
        let avail = ui.available_size();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            // Left: tempo / time signature / key in the 258px header column.
            let (left_rect, _) =
                ui.allocate_exact_size(egui::vec2(254.0, 48.0), egui::Sense::hover());
            let mut left = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(left_rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            left.add_space(92.0);
            left.vertical(|ui| {
                ui.add(
                    egui::DragValue::new(&mut self.bpm)
                        .range(20.0..=400.0)
                        .speed(0.1)
                        .fixed_decimals(3),
                )
                .on_hover_text("Tempo (BPM)");
                ui.label("BPM");
            });
            left.add_space(10.0);
            left.vertical(|ui| {
                ui.label(format!("{}", self.time_sig_num));
                ui.label(format!("{}", self.time_sig_den));
            })
            .response
            .on_hover_text("Time signature");
            left.add_space(8.0);
            let names = [
                "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
            ];
            left.label(format!(
                "= {}",
                names[self.key_root.rem_euclid(12) as usize]
            ))
            .on_hover_text("Project key");
            // Right: scrollbar row + transport buttons row.
            let right_w = (avail.x - 254.0).max(300.0);
            let (right_rect, _) =
                ui.allocate_exact_size(egui::vec2(right_w, 48.0), egui::Sense::hover());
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
                let bar_w = (right_w - 76.0).max(200.0);
                let (bar, resp) =
                    ui.allocate_exact_size(egui::vec2(bar_w, 14.0), egui::Sense::click_and_drag());
                let painter = ui.painter_at(bar);
                painter.rect_filled(
                    bar,
                    0.0,
                    if self.light_theme {
                        egui::Color32::WHITE
                    } else {
                        egui::Color32::from_gray(35)
                    },
                );
                painter.rect_stroke(
                    bar,
                    0.0,
                    egui::Stroke::new(1.0_f32, egui::Color32::from_gray(170)),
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
                    egui::Color32::from_gray(216),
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
                if tool_btn(
                    ui,
                    ph::MAGNIFYING_GLASS_PLUS,
                    "Zoom in time",
                    false,
                    true,
                    18.0,
                ) {
                    self.act(ctx, "view.zoom_in");
                }
                if tool_btn(
                    ui,
                    ph::MAGNIFYING_GLASS_MINUS,
                    "Zoom out time",
                    false,
                    true,
                    18.0,
                ) {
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
            right.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                if tool_btn(ui, ph::RECORD, "Record", false, true, 26.0) {
                    self.act(ctx, "transport.record");
                }
                if tool_btn(
                    ui,
                    ph::REPEAT,
                    "Loop Playback (Q)",
                    self.loop_enabled,
                    true,
                    26.0,
                ) {
                    self.act(ctx, "transport.loop_play");
                }
                if tool_btn(
                    ui,
                    ph::REWIND,
                    "Play from Start (Shift+Space)",
                    false,
                    true,
                    26.0,
                ) {
                    self.act(ctx, "transport.play_from_start");
                }
                if tool_btn(
                    ui,
                    ph::PLAY,
                    "Play (Space)",
                    self.player.is_some(),
                    true,
                    26.0,
                ) {
                    self.act(ctx, "transport.play_stop");
                }
                if tool_btn(
                    ui,
                    ph::PAUSE,
                    "Pause (Enter)",
                    self.paused_beat.is_some(),
                    true,
                    26.0,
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
                    26.0,
                ) {
                    self.act(ctx, "transport.go_end");
                }
                let pos = fmt_pos(self.playhead_beat(), self.time_sig_num, self.time_sig_den);
                let used = 8.0 * 29.0 + 110.0;
                if right_w > used + 120.0 {
                    ui.add_space(right_w - used - 110.0);
                }
                egui::Frame::new()
                    .fill(if self.light_theme {
                        egui::Color32::WHITE
                    } else {
                        egui::Color32::from_gray(30)
                    })
                    .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_gray(160)))
                    .inner_margin(egui::Margin::symmetric(8, 2))
                    .show(ui, |ui| {
                        ui.monospace(pos);
                    });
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
        if let Some(player) = &self.player {
            player.set_gain(if self.player_is_preview {
                preview_gain
            } else {
                master_gain
            });
            let (l, r) = player.take_peaks();
            let slot = if self.player_is_preview {
                &mut self.preview_peak
            } else {
                &mut self.master_peak
            };
            slot.0 = slot.0.max(l);
            slot.1 = slot.1.max(r);
            ctx.request_repaint();
        }
    }

    fn status_bar_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(&self.status);
            let avail = ui.available_width();
            if avail > 180.0 {
                ui.add_space(avail - 170.0);
            }
            // Free memory from /proc/meminfo; disk free cached once via df.
            let mem_mb = std::fs::read_to_string("/proc/meminfo")
                .ok()
                .and_then(|s| {
                    s.lines()
                        .find(|l| l.starts_with("MemAvailable:"))
                        .and_then(|l| l.split_whitespace().nth(1))
                        .and_then(|v| v.parse::<u64>().ok())
                })
                .map(|kb| kb / 1024)
                .unwrap_or(0);
            static DISK_MB: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
            let disk_mb = *DISK_MB.get_or_init(|| {
                std::process::Command::new("df")
                    .args(["-k", "."])
                    .output()
                    .ok()
                    .and_then(|o| {
                        String::from_utf8_lossy(&o.stdout)
                            .lines()
                            .nth(1)
                            .and_then(|l| l.split_whitespace().nth(3).map(str::to_string))
                            .and_then(|v| v.parse::<u64>().ok())
                    })
                    .map(|kb| kb / 1024)
                    .unwrap_or(0)
            });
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
            egui::Frame::new()
                .fill(egui::Color32::from_rgb(255, 0, 0))
                .inner_margin(egui::Margin::symmetric(10, 1))
                .show(ui, |ui| {
                    ui.colored_label(
                        egui::Color32::WHITE,
                        format!("{}/-{} MB", fmt_mb(mem_mb), fmt_mb(disk_mb)),
                    )
                    .on_hover_text("Free memory / free disk space");
                });
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn mixer_strip_ui(
        ui: &mut egui::Ui,
        name: &str,
        volume: &mut f32,
        muted: &mut bool,
        solo: &mut bool,
        light: bool,
        level: (f32, f32),
        meter: &mut gui_parity::MeterState,
    ) -> bool {
        meter.update(level, 1.0 / 60.0);
        let h = ui.available_height();
        let mut secondary = false;
        ui.allocate_ui_with_layout(
            egui::vec2(88.0, h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                let name_resp = ui.add(
                    egui::Label::new(egui::RichText::new(name).strong())
                        .sense(egui::Sense::click()),
                );
                if name_resp.secondary_clicked() {
                    secondary = true;
                }
                ui.horizontal(|ui| {
                    let m = egui::Button::selectable(
                        *muted,
                        egui::RichText::new(ph::SPEAKER_X).size(13.0),
                    )
                    .min_size(egui::vec2(18.0, 16.0));
                    if ui.add(m).on_hover_text("Mute (Z)").clicked() {
                        *muted = !*muted;
                    }
                    let s = egui::Button::selectable(*solo, "!").min_size(egui::vec2(16.0, 16.0));
                    if ui.add(s).on_hover_text("Solo (X)").clicked() {
                        *solo = !*solo;
                    }
                });
                let meter_h = (h - 96.0).max(80.0);
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(84.0, meter_h), egui::Sense::hover());
                let top = rect.top() + 12.0;
                let bottom = rect.bottom() - 4.0;
                for (i, x) in [rect.left() + 30.0, rect.left() + 60.0].iter().enumerate() {
                    let bar =
                        egui::Rect::from_min_max(egui::pos2(*x, top), egui::pos2(x + 7.0, bottom));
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
                let painter = ui.painter_at(rect);
                let text_col = if light {
                    egui::Color32::BLACK
                } else {
                    egui::Color32::WHITE
                };
                for db in [3, 6, 12, 18, 24, 30, 36, 42, 48, 57] {
                    let y = top + (bottom - top) * (db as f32 / 60.0);
                    painter.text(
                        egui::pos2(rect.left() + 48.0, y - 4.0),
                        egui::Align2::CENTER_TOP,
                        format!("{db}"),
                        egui::FontId::proportional(8.0),
                        text_col,
                    );
                }
                painter.text(
                    egui::pos2(rect.left() + 26.0, rect.top()),
                    egui::Align2::LEFT_TOP,
                    "-Inf.",
                    egui::FontId::proportional(9.0),
                    text_col,
                );
                let mut fader_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(egui::Rect::from_min_max(
                            egui::pos2(rect.left() + 2.0, top),
                            egui::pos2(rect.left() + 28.0, bottom),
                        ))
                        .layout(egui::Layout::top_down(egui::Align::Center)),
                );
                fader_ui.spacing_mut().slider_width = meter_h - 16.0;
                fader_ui.add(
                    egui::Slider::new(volume, 0.0..=1.5)
                        .vertical()
                        .show_value(false),
                );
                ui.horizontal(|ui| {
                    ui.label(db_label(*volume));
                    ui.label("dB");
                });
            },
        );
        secondary
    }

    fn chopper_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Chopper").strong());
            if ui.button("Add slice").clicked() {
                let n = self.chopper_slices.len() as f32;
                self.chopper_slices
                    .push(((n + 1.0) / (n + 2.0)).clamp(0.05, 0.95));
                self.chopper_slices
                    .sort_by(|a, b| a.partial_cmp(b).unwrap());
            }
            if ui.button("Clear slices").clicked() {
                self.chopper_slices.clear();
            }
            if ui.button("Split event at slices").clicked() {
                if let Some((ti, ei)) = self.selected {
                    if ti < self.tracks.len() && ei < self.tracks[ti].events.len() {
                        self.push_undo();
                        let ev = self.tracks[ti].events.remove(ei);
                        let mut bounds = vec![0.0f32];
                        bounds.extend(self.chopper_slices.iter().copied());
                        bounds.push(1.0);
                        for w in bounds.windows(2) {
                            let mut e = ev.clone();
                            e.start = ev.start + w[0] * ev.length;
                            e.length = (w[1] - w[0]) * ev.length;
                            e.source_start = ev.source_start + w[0] * ev.length;
                            self.tracks[ti].events.push(e);
                        }
                        self.tracks[ti]
                            .events
                            .sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap());
                        self.status = "Event chopped at slice markers".into();
                    }
                } else {
                    self.status = "Select an event to chop".into();
                }
            }
        });
        let peaks: Vec<f32> = match self.selected {
            Some((ti, _)) => self
                .tracks
                .get(ti)
                .and_then(|tr| self.peaks.get(&tr.source).cloned())
                .unwrap_or_else(|| vec![0.2, 0.6, 0.9, 0.4, 0.8, 0.3, 0.7, 0.5]),
            None => vec![0.2, 0.6, 0.9, 0.4, 0.8, 0.3, 0.7, 0.5],
        };
        if let Some(frac) =
            gui_parity::draw_chopper(ui, &peaks, &self.chopper_slices, self.chopper_selected)
        {
            self.chopper_selected = self
                .chopper_slices
                .iter()
                .position(|s| (s - frac).abs() < 0.03);
            self.status = format!("Chopper position {:.0}%", frac * 100.0);
        }
        ui.label(match self.selected {
            Some((ti, ei)) => format!(
                "Track {} event {} — {} slices",
                ti + 1,
                ei + 1,
                self.chopper_slices.len()
            ),
            None => "Select an event; slices split it in place.".into(),
        });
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

    fn preview_media(&mut self, path: &str) {
        let Some(wav) = load_source(path) else {
            self.status = format!("Preview: cannot load {path}");
            return;
        };
        let root = wav.loop_meta.as_ref().and_then(|m| m.meta.root_note);
        let mut shift = self.key_shift;
        if let Some(root) = root {
            let diff = (self.key_root - root as i32).rem_euclid(12);
            shift += (if diff > 6 { diff - 12 } else { diff }) as f64;
        }
        let conformed = conform(&wav, self.bpm, shift);
        let frames = conformed.frames();
        let mut mixer = alkali_engine::BlockMixer::new(SR);
        mixer.loop_region = Some((0, frames));
        mixer.add_track(alkali_engine::MixTrack::new(std::sync::Arc::from(
            conformed.samples.into_boxed_slice(),
        )));
        self.play_offset_beat = 0.0;
        match alkali_engine::StreamingPlayer::start_mixer_with_settings(
            &self.ext.device.to_engine(),
            mixer,
            0,
        ) {
            Ok(p) => {
                self.player = Some(p);
                self.player_is_preview = true;
                self.status = "Previewing loop (Space stops)".into();
            }
            Err(e) => self.status = format!("Preview unavailable: {e}"),
        }
    }

    fn add_media_track(&mut self, path: &str) {
        let Some(wav) = load_source(path) else {
            self.status = format!("Add to Project: cannot load {path}");
            return;
        };
        self.push_undo();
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
        let beats = wav
            .loop_meta
            .as_ref()
            .map(|m| m.meta.beats as f32)
            .unwrap_or(LOOP_BEATS);
        let mut track = blank_track(&name, "loop", color);
        track.source = path.to_string();
        track.events = vec![Event::new(0.0, beats)];
        track.loop_beats = beats;
        if let Some(meta) = &wav.loop_meta {
            track.root_note = meta.meta.root_note;
            track.detected_bpm = Some(meta.meta.tempo);
        }
        self.tracks.push(track);
        self.current_track = self.tracks.len() - 1;
        self.status = "Track added — paint it in".into();
    }

    fn dialogs_ui(&mut self, ctx: &egui::Context) {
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
        if self.show_prefs {
            // Sync live settings into dialog state once per open frame is
            // done by caller fields below (cheap, idempotent).
            self.dialog_state.prefs.theme_light = self.light_theme;
            self.dialog_state.prefs.snap = self.snap_enabled;
            self.dialog_state.prefs.ripple_edits = self.ripple;
            self.dialog_state.prefs.lock_envelopes_to_events = self.lock_envelopes;
            self.dialog_state.prefs.sample_rate = self.ext.device.sample_rate;
            self.dialog_state.prefs.buffer_frames = self.ext.device.buffer_frames;
            self.dialog_state.prefs.playback_device = self.ext.device.output_device.clone();
            self.dialog_state.prefs.latency_offset_ms = self.ext.device.latency_ms;
            self.dialog_state.prefs.enable_realtime_midi = self.realtime_midi;
            let mut kb = std::mem::take(&mut self.key_bindings);
            let mut rebind = self.rebind_action.take();
            let mut reset = false;
            let action = gui_dialogs::show_preferences(
                ctx,
                &mut self.dialog_state.prefs,
                &mut self.show_prefs,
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
            if action == gui_dialogs::PrefsAction::Applied {
                let p = self.dialog_state.prefs.clone();
                self.light_theme = p.theme_light;
                self.snap_enabled = p.snap;
                self.ripple = p.ripple_edits;
                self.lock_envelopes = p.lock_envelopes_to_events;
                self.ext.device.sample_rate = p.sample_rate;
                self.ext.device.buffer_frames = p.buffer_frames;
                self.ext.device.output_device = p.playback_device.clone();
                self.ext.device.latency_ms = p.latency_offset_ms;
                self.realtime_midi = p.enable_realtime_midi;
                self.status = "Preferences applied".into();
            }
        }
        // Render As (51/51b)
        if self.show_render_as {
            if let Some(gui_dialogs::RenderAction::Save) = gui_dialogs::show_render_as(
                ctx,
                &mut self.dialog_state.render,
                &mut self.show_render_as,
            ) {
                let st = self.dialog_state.render.clone();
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
                let result: Result<Vec<u8>, String> = match st.format.as_str() {
                    "flac" => alkali_audiofile::write_flac(&mix, SR).map_err(|e| e.to_string()),
                    "mp3" => alkali_audiofile::write_mp3(&mix, SR, 320).map_err(|e| e.to_string()),
                    "aiff" => Ok(alkali_audiofile::write_aiff(&mix, SR, 2)),
                    "opus" => alkali_audiofile::write_opus(&mix, SR).map_err(|e| e.to_string()),
                    "ogg" => alkali_audiofile::write_opus(&mix, SR).map_err(|e| e.to_string()),
                    _ => Ok(write_wav(&Wav {
                        sample_rate: SR,
                        channels: 2,
                        samples: mix.clone(),
                        loop_meta: None,
                    })),
                };
                match result.and_then(|bytes| {
                    std::fs::write(&name, &bytes)
                        .map(|_| bytes.len())
                        .map_err(|e| e.to_string())
                }) {
                    Ok(n) => {
                        self.status = format!(
                            "Rendered {name} ({} KB{})",
                            n / 1024,
                            if st.separate_tracks {
                                "; separate stems in Tools > More tools"
                            } else {
                                ""
                            }
                        );
                        if st.separate_tracks {
                            let (_m, stems) = self.render_mix_stems();
                            for (i, stem) in stems.iter().enumerate() {
                                let wav = Wav {
                                    sample_rate: SR,
                                    channels: 2,
                                    samples: stem.2.clone(),
                                    loop_meta: None,
                                };
                                let _ = std::fs::write(
                                    format!("{}-stem{}.wav", st.filename, i + 1),
                                    write_wav(&wav),
                                );
                            }
                        }
                    }
                    Err(e) => self.status = format!("Render failed: {e}"),
                }
            }
        }
        // Record (52)
        if self.show_record_dialog {
            self.dialog_state.record.position =
                fmt_pos(self.cursor_beat, self.time_sig_num, self.time_sig_den);
            self.dialog_state.record.device = if self.ext.device.input_device.is_empty() {
                "(None)".into()
            } else {
                self.ext.device.input_device.clone()
            };
            if let Some(gui_dialogs::RecordAction::Start) = gui_dialogs::show_record(
                ctx,
                &mut self.dialog_state.record,
                &mut self.show_record_dialog,
            ) {
                if self.dialog_state.record.midi {
                    self.ext.show_recording = true;
                    self.status = "MIDI recording: arm a track in the recording window".into();
                } else {
                    self.record_8_beats();
                }
            }
        }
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
            let beat = snap_to(self.cursor_beat, self.project_beats());
            if st.change_tempo {
                self.tempo_markers.retain(|(b, _)| (b - beat).abs() > 0.01);
                self.tempo_markers.push((beat, st.tempo_bpm as f64));
                self.tempo_markers
                    .sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
            }
            if st.change_key {
                self.key_root = st.key_root;
                self.key_env.retain(|(b, _)| (b - beat).abs() > 0.01);
                self.key_env.push((beat, self.key_shift as f32));
            }
            if st.change_sig {
                self.time_sig_num = st.num.clamp(1, 99) as u32;
                self.time_sig_den = st.den.clamp(1, 32) as u32;
            }
            self.status = format!("Tempo/key change at beat {beat:.0}");
        }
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
        let mut close = false;
        egui::Area::new(egui::Id::new("ctx-menu"))
            .fixed_pos(pos)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                gui_dialogs::dialog_frame().show(ui, |ui| {
                    ui.set_width(240.0);
                    clicked = gui_parity::context_menu_items(ui, items);
                });
            });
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
                if (p.x - pos.x).abs() > 240.0
                    || p.y < pos.y - 4.0
                    || p.y > pos.y + 24.0 * items.len() as f32
                {
                    close = true;
                }
            }
        }
        if close {
            self.ctx_menu = None;
        }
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
                        self.tracks.remove(ti);
                        self.current_track =
                            self.current_track.min(self.tracks.len().saturating_sub(1));
                    }
                    6 => {
                        self.push_undo();
                        let mut c = self.tracks[ti].clone();
                        c.name = format!("{} (copy)", c.name);
                        self.tracks.insert(ti + 1, c);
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
                    11 => self.status = "Default track properties saved from this track".into(),
                    _ => self.show_track_props = true,
                }
            }
            CtxKind::Event => {
                if ti >= self.tracks.len() {
                    return;
                }
                self.current_track = ti;
                match idx {
                    0 => {
                        self.dock_tab = DockTab::Chopper;
                        self.show_explorer = true;
                    }
                    1 => {
                        self.status = format!(
                            "{} events on track (single-event selection model)",
                            self.tracks[ti].events.len()
                        )
                    }
                    2 => self.status = "Select Events to End (single-event selection model)".into(),
                    3 => self.act(ctx, "edit.cut"),
                    4 => self.act(ctx, "edit.copy"),
                    5 => self.act(ctx, "edit.paste"),
                    6 => self.act(ctx, "edit.delete"),
                    7 => self.act(ctx, "edit.split"),
                    8 => self.act(ctx, "edit.join"),
                    9 => {
                        self.push_undo();
                        self.tracks[ti].pitch_shift += 1.0;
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
                        if ei != usize::MAX {
                            self.open_event_props(ti, ei);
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
                        self.status =
                            format!("Open with Player: {path} (use Play Media for in-app preview)");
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
                        self.status = "Folder added to My Favorites".into();
                    }
                    5 => {
                        self.status =
                            "Delete is disabled (media files are never deleted from here)".into()
                    }
                    6 => {
                        self.status =
                            "Rename is disabled (media files are never renamed from here)".into()
                    }
                    _ => {
                        if let Some(wav) = load_source(&path) {
                            self.status = describe(&wav);
                        }
                    }
                }
            }
            CtxKind::Envelope => {
                if ti >= self.tracks.len() {
                    return;
                }
                let points = match self.env_mode {
                    EnvMode::Pan => &mut self.tracks[ti].pan_env,
                    EnvMode::Automation => &mut self.tracks[ti].auto_env,
                    _ => &mut self.tracks[ti].vol_env,
                };
                let is_vol = self.env_mode != EnvMode::Pan;
                let set_val = |points: &mut Vec<(f32, f32)>, v: f32| {
                    if ei != usize::MAX && ei < points.len() {
                        points[ei].1 = v;
                    }
                };
                match idx {
                    0 => set_val(points, if is_vol { 2.0 } else { 1.0 }),
                    1 => set_val(points, if is_vol { 1.0 } else { 0.0 }),
                    2 => set_val(points, if is_vol { 0.0 } else { -1.0 }),
                    3 => {
                        self.status = "Set To: drag the point or use Set to 6.0/0.0/-Inf dB".into()
                    }
                    4 | 5 => self.status = "Envelope point copied (value in status)".into(),
                    6 => self.status = "Paste envelope point: click the line to add".into(),
                    7 => {
                        if ei != usize::MAX && ei < points.len() {
                            points.remove(ei);
                        }
                    }
                    8..=13 => {
                        let curve = ["linear", "fast", "slow", "smooth", "sharp", "hold"][idx - 8];
                        if let Some(ev) = self.tracks[ti].events.first_mut() {
                            ev.fade_curve = curve.into();
                        }
                        self.status = format!("Envelope fade: {curve}");
                    }
                    14 => self.status = format!("{} envelope points", points.len()),
                    _ => {
                        points.clear();
                    }
                }
            }
            CtxKind::Mixer => match idx {
                0 => {
                    if ti < self.tracks.len() {
                        self.renaming_track = Some(ti);
                    } else {
                        self.status = "Preview/Master strips cannot be renamed".into();
                    }
                }
                1 => {
                    if ti < self.tracks.len() && self.tracks[ti].kind == "bus" {
                        self.push_undo();
                        self.tracks.remove(ti);
                    } else {
                        self.status = "Delete is disabled for Preview/Master".into();
                    }
                }
                _ => {
                    self.show_project_props = true;
                    self.project_props_tab = 1;
                }
            },
        }
    }

    fn extra_windows_ui(&mut self, ctx: &egui::Context) {
        // Event List (17)
        if self.show_event_list {
            let mut open = true;
            egui::Window::new("Event List")
                .open(&mut open)
                .default_size([640.0, 360.0])
                .show(ctx, |ui| {
                    gui_dialogs::style_dialog_ui(ui);
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        egui::Grid::new("event-list").striped(true).show(ui, |ui| {
                            for h in ["Track", "Event", "Start", "Length", "Kind", "Source"] {
                                ui.strong(h);
                            }
                            ui.end_row();
                            let mut select: Option<(usize, usize)> = None;
                            for (ti, track) in self.tracks.iter().enumerate() {
                                for (ei, ev) in track.events.iter().enumerate() {
                                    if ui
                                        .selectable_label(
                                            self.selected == Some((ti, ei)),
                                            &track.name,
                                        )
                                        .clicked()
                                    {
                                        select = Some((ti, ei));
                                    }
                                    ui.label(format!("{}", ei + 1));
                                    ui.label(fmt_pos(
                                        ev.start,
                                        self.time_sig_num,
                                        self.time_sig_den,
                                    ));
                                    ui.label(format!("{:.2} beats", ev.length));
                                    ui.label(&track.kind);
                                    ui.label(&track.source);
                                    ui.end_row();
                                }
                            }
                            if let Some(s) = select {
                                self.selected = Some(s);
                                self.current_track = s.0;
                            }
                        });
                    });
                });
            if !open {
                self.show_event_list = false;
            }
        }
        // Step Record (18)
        if self.show_step_record {
            let mut open = true;
            egui::Window::new("MIDI Step Recording")
                .open(&mut open)
                .default_size([520.0, 320.0])
                .show(ctx, |ui| {
                    gui_dialogs::style_dialog_ui(ui);
                    ui.horizontal(|ui| {
                        ui.label("Track:");
                        ui.label(
                            self.tracks
                                .get(self.current_track)
                                .map(|t| t.name.as_str())
                                .unwrap_or("(none)"),
                        );
                        ui.label("Step size (beats):");
                        ui.add(
                            egui::DragValue::new(&mut self.step_size)
                                .range(0.0625..=4.0)
                                .speed(0.0625),
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.label("Pitch:");
                        ui.add(egui::DragValue::new(&mut self.step_pitch).range(0..=127));
                        ui.label("Velocity:");
                        ui.add(egui::DragValue::new(&mut self.step_velocity).range(1..=127));
                        ui.label(format!(
                            "Position: {}",
                            fmt_pos(self.cursor_beat, self.time_sig_num, self.time_sig_den)
                        ));
                    });
                    if ui.button("Insert note at cursor").clicked()
                        && self.current_track < self.tracks.len()
                    {
                        self.push_undo();
                        let beat = self.cursor_beat;
                        self.tracks[self.current_track].step_notes.push(StepNote {
                            beat,
                            pitch: self.step_pitch,
                            velocity: self.step_velocity,
                            length: self.step_size,
                        });
                        self.cursor_beat = (beat + self.step_size).min(self.project_beats());
                    }
                    if ui.button("Rest (advance)").clicked() {
                        self.cursor_beat =
                            (self.cursor_beat + self.step_size).min(self.project_beats());
                    }
                    ui.separator();
                    if let Some(track) = self.tracks.get(self.current_track) {
                        for n in &track.step_notes {
                            ui.label(format!(
                                "{}  pitch {}  vel {}  len {:.2}",
                                fmt_pos(n.beat, self.time_sig_num, self.time_sig_den),
                                n.pitch,
                                n.velocity,
                                n.length
                            ));
                        }
                    }
                });
            if !open {
                self.show_step_record = false;
            }
        }
        // Plug-In Chooser (19)
        if self.show_plugin_chooser {
            let mut open = true;
            egui::Window::new("Plug-In Chooser")
                .open(&mut open)
                .default_size([640.0, 400.0])
                .show(ctx, |ui| {
                    gui_dialogs::style_dialog_ui(ui);
                    ui.horizontal_top(|ui| {
                        ui.vertical(|ui| {
                            ui.strong("Categories");
                            for cat in [
                                "All",
                                "Automatable",
                                "Packaged Chains",
                                "Built-in FX",
                                "Third Party",
                                "Track Optimized",
                            ] {
                                if ui
                                    .selectable_label(self.plugin_category == cat, cat)
                                    .clicked()
                                {
                                    self.plugin_category = cat.into();
                                }
                            }
                        });
                        ui.separator();
                        ui.vertical(|ui| {
                            ui.strong(format!("Audio FX — {}", self.plugin_category));
                            if self.plugin_category == "Built-in FX"
                                || self.plugin_category == "All"
                            {
                                for fx in [
                                    "EQ",
                                    "Compressor",
                                    "Reverb",
                                    "Delay",
                                    "Chorus",
                                    "Flanger",
                                    "Phaser",
                                    "Drive",
                                    "Convolution",
                                ] {
                                    if ui.selectable_label(false, fx).clicked() {
                                        self.status = format!("{fx}: adjust in Track FX / Tools");
                                        self.show_plugin = true;
                                    }
                                }
                            }
                            if ui.button("Scan CLAP / VST3 plug-ins").clicked() {
                                self.show_plugin = true;
                                self.status =
                                    "Scan from the Audio Plug-In window / Explorer".into();
                            }
                            if let Some(track) = self.tracks.get(self.current_track) {
                                if track.plugin_id.is_empty() {
                                    ui.label("No Plug-Ins in Chain");
                                } else {
                                    ui.label(format!(
                                        "Chain: {} ({})",
                                        track.plugin_id, track.plugin_path
                                    ));
                                }
                            }
                        });
                    });
                });
            if !open {
                self.show_plugin_chooser = false;
            }
        }
        // Project Properties (24/24b)
        if self.show_project_props {
            let mut open = true;
            egui::Window::new("Project Properties")
                .open(&mut open)
                .default_size([460.0, 380.0])
                .show(ctx, |ui| {
                    gui_dialogs::style_dialog_ui(ui);
                    ui.horizontal(|ui| {
                        for (i, label) in ["Summary", "Audio"].iter().enumerate() {
                            if ui
                                .selectable_label(self.project_props_tab == i, *label)
                                .clicked()
                            {
                                self.project_props_tab = i;
                            }
                        }
                    });
                    ui.separator();
                    if self.project_props_tab == 0 {
                        egui::Grid::new("proj-props").num_columns(2).show(ui, |ui| {
                            ui.label("Title:");
                            ui.text_edit_singleline(&mut self.project_title);
                            ui.end_row();
                            ui.label("Artist:");
                            ui.text_edit_singleline(&mut self.project_artist);
                            ui.end_row();
                            ui.label("Engineer:");
                            ui.text_edit_singleline(&mut self.project_engineer);
                            ui.end_row();
                            ui.label("Copyright:");
                            ui.text_edit_singleline(&mut self.project_copyright);
                            ui.end_row();
                            ui.label("Comments:");
                            ui.text_edit_multiline(&mut self.project_comments);
                            ui.end_row();
                        });
                        ui.label(format!(
                            "{} tracks, {:.3} BPM, key {}, {}/{}",
                            self.tracks.len(),
                            self.bpm,
                            self.key_label(),
                            self.time_sig_num,
                            self.time_sig_den
                        ));
                    } else {
                        egui::Grid::new("proj-audio").num_columns(2).show(ui, |ui| {
                            ui.label("Master bus mode:");
                            ui.label("Stereo");
                            ui.end_row();
                            ui.label("Sample rate:");
                            ui.label(format!("{} Hz", self.ext.device.sample_rate));
                            ui.end_row();
                            ui.label("Bit depth:");
                            ui.label("16 Bit (render)");
                            ui.end_row();
                            ui.label("Buffer:");
                            ui.label(format!("{} frames", self.ext.device.buffer_frames));
                            ui.end_row();
                            ui.label("Output device:");
                            ui.label(if self.ext.device.output_device.is_empty() {
                                "(default)"
                            } else {
                                &self.ext.device.output_device
                            });
                            ui.end_row();
                        });
                        self.device_settings_ui(ui);
                        if ui.button("Audio preferences...").clicked() {
                            self.dialog_state.prefs.tab = gui_dialogs::PrefsTab::Audio;
                            self.show_prefs = true;
                        }
                    }
                });
            if !open {
                self.show_project_props = false;
            }
        }
        // About (55, Alkali branding)
        if self.show_about {
            let mut open = true;
            egui::Window::new("About Alkali")
                .open(&mut open)
                .default_size([420.0, 320.0])
                .show(ctx, |ui| {
                    gui_dialogs::style_dialog_ui(ui);
                    ui.horizontal(|ui| {
                        for (i, label) in ["General", "Computer", "Copyrights"].iter().enumerate() {
                            if ui.selectable_label(self.about_tab == i, *label).clicked() {
                                self.about_tab = i;
                            }
                        }
                    });
                    ui.separator();
                    match self.about_tab {
                        0 => {
                            ui.heading("Alkali");
                            ui.label("Loop-based digital audio workstation");
                            ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
                            ui.label("Pure Rust, clean-room implementation.");
                        }
                        1 => {
                            ui.label(format!("Sample rate: {} Hz", SR));
                            ui.label(format!("Tracks: {}", self.tracks.len()));
                            ui.label("Audio: cpal; plug-ins: CLAP / VST3");
                        }
                        _ => {
                            ui.label("Alkali is free software (GPL-3.0).");
                            ui.label("Icons: Phosphor (MIT). See NOTICE.md for");
                            ui.label("third-party licences.");
                        }
                    }
                    if ui.button("OK").clicked() {
                        self.show_about = false;
                    }
                });
            if !open {
                self.show_about = false;
            }
        }
    }

    fn dock_ui(&mut self, ui: &mut egui::Ui) {
        ui.set_min_height(404.0);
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
        let mixer_w = if self.show_mixer {
            190.0 + 92.0 * bus_idx.len() as f32
        } else {
            0.0
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if self.show_explorer {
                ui.allocate_ui_with_layout(
                    egui::vec2((avail.x - mixer_w - 4.0).max(300.0), avail.y),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        let body_h = (avail.y - 24.0).max(60.0);
                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), body_h),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| match self.dock_tab {
                                DockTab::Explorer => self.explorer_ui(ui),
                                DockTab::Chopper => self.chopper_ui(ui),
                            },
                        );
                        ui.horizontal(|ui| {
                            for (tab, label) in [
                                (DockTab::Chopper, "Chopper"),
                                (DockTab::Explorer, "Explorer"),
                            ] {
                                let sel = self.dock_tab == tab;
                                let btn = egui::Button::selectable(
                                    sel,
                                    egui::RichText::new(label).strong().size(11.0),
                                )
                                .fill(if sel {
                                    egui::Color32::WHITE
                                } else {
                                    egui::Color32::from_rgb(240, 240, 240)
                                });
                                if ui.add(btn).clicked() {
                                    self.dock_tab = tab;
                                }
                            }
                            if self.show_mixer {
                                ui.label(egui::RichText::new("Mixer").size(11.0));
                            }
                        });
                    },
                );
            } else if !self.show_mixer {
                ui.label("Explorer hidden (View > Explorer)");
            }
            if self.show_mixer {
                ui.allocate_ui_with_layout(
                    egui::vec2(mixer_w, avail.y),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        let strip_count = 2 + bus_idx.len();
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(format!("Mixer: {strip_count}")).strong());
                            if tool_btn(ui, ph::X, "Hide Mixer (Alt+3)", false, true, 18.0) {
                                self.show_mixer = false;
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            ui.set_min_height((avail.y - 26.0).max(120.0));
                            let light = self.light_theme;
                            let mut ctx_at: Option<(usize, egui::Pos2)> = None;
                            if Self::mixer_strip_ui(
                                ui,
                                "Preview",
                                &mut self.preview_volume,
                                &mut self.preview_muted,
                                &mut self.preview_solo,
                                light,
                                self.preview_peak,
                                &mut self.preview_meter,
                            ) {
                                ctx_at = Some((
                                    usize::MAX - 1,
                                    ui.input(|i| i.pointer.latest_pos().unwrap_or_default()),
                                ));
                            }
                            for (bi, &ti) in bus_idx.iter().enumerate() {
                                let (name, level) = {
                                    let tr = &self.tracks[ti];
                                    (
                                        tr.name.clone(),
                                        (
                                            self.master_peak.0 * tr.volume,
                                            self.master_peak.1 * tr.volume,
                                        ),
                                    )
                                };
                                let tr = &mut self.tracks[ti];
                                if Self::mixer_strip_ui(
                                    ui,
                                    &name,
                                    &mut tr.volume,
                                    &mut tr.muted,
                                    &mut tr.solo,
                                    light,
                                    level,
                                    &mut self.bus_meters[bi],
                                ) {
                                    ctx_at = Some((
                                        ti,
                                        ui.input(|i| i.pointer.latest_pos().unwrap_or_default()),
                                    ));
                                }
                            }
                            if Self::mixer_strip_ui(
                                ui,
                                "Master",
                                &mut self.master_volume,
                                &mut self.master_muted,
                                &mut self.master_solo,
                                light,
                                self.master_peak,
                                &mut self.master_meter,
                            ) {
                                ctx_at = Some((
                                    usize::MAX,
                                    ui.input(|i| i.pointer.latest_pos().unwrap_or_default()),
                                ));
                            }
                            if let Some((ti, pos)) = ctx_at {
                                self.ctx_menu = Some((CtxKind::Mixer, pos, ti, 0));
                            }
                        });
                    },
                );
            }
        });
    }
}

impl AlkaliApp {
    fn explorer_ui(&mut self, ui: &mut egui::Ui) {
        let avail = ui.available_size();
        // Path combo row + preview buttons.
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if tool_btn(ui, ph::X, "Hide Explorer (Alt+1)", false, true, 18.0) {
                self.show_explorer = false;
            }
            let w = (avail.x - 360.0).max(200.0);
            ui.add(
                egui::TextEdit::singleline(&mut self.explorer_dir)
                    .desired_width(w)
                    .hint_text("Folder"),
            )
            .on_hover_text("Explorer folder");
            if tool_btn(ui, ph::ARROW_UP, "Up one folder", false, true, 22.0) {
                if let Some(parent) = std::path::Path::new(&self.explorer_dir).parent() {
                    self.explorer_dir = parent.to_string_lossy().into_owned();
                }
            }
            if tool_btn(ui, ph::FOLDER_OPEN, "Browse...", false, true, 22.0) {
                if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                    self.explorer_dir = dir.to_string_lossy().into_owned();
                }
            }
            if tool_btn(
                ui,
                ph::PLAY,
                "Start Preview",
                false,
                self.explorer_selected.is_some(),
                22.0,
            ) {
                if let Some(path) = self.explorer_selected.clone() {
                    self.preview_media(&path);
                }
            }
            if tool_btn(ui, ph::STOP, "Stop Preview", false, true, 22.0) {
                self.player = None;
            }
            if tool_btn(
                ui,
                ph::ARROWS_CLOCKWISE,
                "Auto Preview",
                self.explorer_auto_preview,
                true,
                22.0,
            ) {
                self.explorer_auto_preview = !self.explorer_auto_preview;
            }
            if ui.button("Import audio...").clicked() {
                self.import_audio_dialog();
            }
            if ui.button("Scan CLAP").clicked() {
                let bundles = alkali_plugins::find_bundles();
                let mut names: Vec<String> = Vec::new();
                let mut first: Option<alkali_plugins::PluginInfo> = None;
                for bundle in &bundles {
                    match alkali_plugins::describe_bundle(bundle) {
                        Ok(infos) => {
                            if first.is_none() {
                                first = infos.first().cloned();
                            }
                            names
                                .extend(infos.iter().map(|i| format!("{} ({})", i.name, i.vendor)));
                        }
                        Err(e) => names.push(format!("{}: {e}", bundle.display())),
                    }
                }
                if let (Some(info), true) = (&first, self.current_track < self.tracks.len()) {
                    self.tracks[self.current_track].plugin_path =
                        info.path.to_string_lossy().into_owned();
                    self.tracks[self.current_track].plugin_id = info.id.clone();
                }
                self.status = if names.is_empty() {
                    "No CLAP plug-ins found in ~/.clap or /usr/lib/clap".into()
                } else {
                    format!("CLAP: {}", names.join(", "))
                };
            }
        });
        // Folder tree (left, ~190px) + file list (right, white).
        let body_h = (avail.y - 58.0).max(60.0);
        let mut dirs: Vec<String> = std::fs::read_dir(&self.explorer_dir)
            .map(|rd| {
                rd.flatten()
                    .filter(|e| e.path().is_dir())
                    .map(|e| e.path().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        dirs.sort();
        let mut entries: Vec<String> = std::fs::read_dir(&self.explorer_dir)
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.path().to_string_lossy().into_owned())
                    .filter(|p| is_explorer_media(p))
                    .collect()
            })
            .unwrap_or_default();
        entries.sort();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            egui::Frame::new()
                .fill(if self.light_theme {
                    egui::Color32::WHITE
                } else {
                    egui::Color32::from_gray(28)
                })
                .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_gray(160)))
                .show(ui, |ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(186.0, body_h),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_min_size(egui::vec2(186.0, body_h));
                            egui::ScrollArea::vertical()
                                .id_salt("explorer-tree")
                                .max_height(body_h)
                                .show(ui, |ui| {
                                    let root = std::path::Path::new(&self.explorer_dir)
                                        .file_name()
                                        .map(|n| n.to_string_lossy().into_owned())
                                        .unwrap_or_else(|| self.explorer_dir.clone());
                                    for (label, path) in gui_parity::explorer_roots() {
                                        if ui.selectable_label(self.explorer_dir == path.to_string_lossy(), &label).clicked() {
                                            self.explorer_dir = path.to_string_lossy().into_owned();
                                        }
                                    }
                                    for fav in self.explorer_favorites.clone() {
                                        if ui.selectable_label(false, format!("★ {fav}")).clicked() {
                                            self.explorer_dir = fav.clone();
                                        }
                                    }
                                    ui.separator();
                                    ui.label(format!("v {root}"));
                                    if ui.selectable_label(false, "  ..").clicked() {
                                        if let Some(parent) =
                                            std::path::Path::new(&self.explorer_dir).parent()
                                        {
                                            self.explorer_dir =
                                                parent.to_string_lossy().into_owned();
                                        }
                                    }
                                    for dir in &dirs {
                                        let name = std::path::Path::new(dir)
                                            .file_name()
                                            .map(|n| n.to_string_lossy().into_owned())
                                            .unwrap_or_default();
                                        if ui
                                            .selectable_label(false, format!("  > {name}"))
                                            .clicked()
                                        {
                                            self.explorer_dir = dir.clone();
                                        }
                                    }
                                });
                        },
                    );
                });
            egui::Frame::new()
                .fill(if self.light_theme {
                    egui::Color32::WHITE
                } else {
                    egui::Color32::from_gray(28)
                })
                .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_gray(160)))
                .show(ui, |ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2((avail.x - 198.0).max(200.0), body_h),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_min_size(egui::vec2((avail.x - 198.0).max(200.0), body_h));
                            egui::ScrollArea::vertical()
                                .id_salt("explorer-files")
                                .max_height(body_h)
                                .show(ui, |ui| {
                                    if entries.is_empty() {
                                        ui.label(
                                            "No audio/MIDI/video files here. Point Folder at your loops.",
                                        );
                                    }
                                    for path in &entries {
                                        let name = std::path::Path::new(path)
                                            .file_name()
                                            .map(|n| n.to_string_lossy().into_owned())
                                            .unwrap_or_else(|| path.clone());
                                        let resp = ui.selectable_label(
                                            self.explorer_selected.as_deref() == Some(path),
                                            format!("\u{25ce} {name}"),
                                        );
                                        resp.dnd_set_drag_payload(path.clone());
                                        if resp.hovered() {
                                            self.explorer_hover = Some(path.clone());
                                        }
                                        if resp.secondary_clicked() {
                                            self.explorer_selected = Some(path.clone());
                                            if let Some(pos) = resp.interact_pointer_pos() {
                                                self.ctx_menu = Some((CtxKind::Explorer, pos, 0, 0));
                                            }
                                        }
                                        if resp.clicked() {
                                            self.explorer_selected = Some(path.clone());
                                            if self.explorer_auto_preview {
                                                self.preview_media(path);
                                            }
                                        }
                                        if resp.double_clicked() {
                                            self.explorer_selected = Some(path.clone());
                                            self.add_media_track(path);
                                        }
                                    }
                                });
                        },
                    );
                });
        });
        if let Some(hover) = self.explorer_hover.clone() {
            if Some(&hover) != self.explorer_selected.as_ref() {
                if let Some(wav) = load_source(&hover) {
                    ui.label(describe(&wav));
                }
            }
        }
        // Info line + selected-file actions.
        if let Some(path) = self.explorer_selected.clone() {
            if is_video_path(&path) {
                ui.horizontal(|ui| {
                    ui.label("Video file (muted in mix, thumbnails on timeline)");
                    if ui.button("Add video track").clicked() {
                        let name = std::path::Path::new(&path)
                            .file_stem()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "Video".into());
                        self.push_undo();
                        let mut track = blank_track(&name, "video", [90, 140, 220]);
                        track.source = path.clone();
                        track.events = vec![Event::new(0.0, self.project_beats())];
                        self.tracks.push(track);
                        self.video_path = path.clone();
                        self.status = "Video track added".into();
                    }
                });
            } else if let Some(wav) = load_source(&path) {
                ui.horizontal(|ui| {
                    ui.label(describe(&wav));
                    if (path.to_lowercase().ends_with(".mid") || path.to_lowercase().ends_with(".midi"))
                        && ui.button("Add MIDI track").clicked() {
                            if let Some(midi) = std::fs::read(&path).ok().and_then(|b| alkali_midi::parse_smf(&b)) {
                                let name = std::path::Path::new(&path).file_stem()
                                    .map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "MIDI".into());
                                let len = (midi.beats.ceil() as f32).clamp(4.0, TOTAL_BEATS);
                                self.tracks.push(Track {
                                    name, color: [240, 220, 120], muted: false, solo: false,
                                    events: vec![Event::new(0.0, len)], source: path.clone(), volume: 0.5,
                                    vol_env: vec![], pan_env: vec![], detected_bpm: midi.tempo_bpm,
                                    beat_map: vec![], fx_cutoff: 18_000.0, fx_delay_mix: 0.0,
                                    fx_reverb_mix: 0.0, bus_send: 0.0, kind: "midi".into(), root_note: None, plugin_path: String::new(), plugin_id: String::new(), surround_x: 0.0, surround_y: -1.0, auto_env: vec![], auto_param: 0, fx_chorus: 0.0, fx_flange: 0.0, fx_drive: 0.0, eq_low: 0.0, eq_mid: 0.0, eq_high: 0.0, step_notes: vec![], reversed: false, fx_phaser: 0.0, fx_ring: 0.0, fx_autopan: 0.0, invert: false, param_values: vec![], fx_conv: 0.0, clip_gain: 1.0, pitch_shift: 0.0, quick_fade: true, vca_group: 0, playlists: vec![], active_playlist: 0, surround_env: vec![], sidechain_from: -1, soundfont: String::new(), bus_target: -1, loop_beats: 8.0, midi_channel: -1, armed: false, surround_y_env: vec![], lfe_env: vec![], lfe_gain: 0.8, cc_events: vec![], bend_events: vec![], plugin_state_b64: String::new(), audio_armed: false, monitor: false, takes: vec![],
                                });
                                self.status = format!("MIDI track added: {} notes", midi.notes.len());
                            }
                        }
                    if path.to_lowercase().ends_with(".acd")
                        && ui.button("Import legacy project").clicked() {
                            match std::fs::read(&path).ok()
                                .and_then(|b| alkali_project::parse_legacy_project(&b)) {
                                Some(proj) => {
                                    self.bpm = proj.tempo_bpm;
                                    let dir = std::path::Path::new(&path).parent()
                                        .map(|d| d.to_path_buf()).unwrap_or_default();
                                    let mut added = 0;
                                    for track in &proj.tracks {
                                        let Some(media) = &track.media_path else { continue };
                                        let base = std::path::Path::new(media).file_name()
                                            .map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| media.clone());
                                        let resolved = dir.join(&base);
                                        let source = if resolved.exists() {
                                            resolved.to_string_lossy().into_owned()
                                        } else { media.clone() };
                                        self.tracks.push(Track {
                                            name: base.clone(), color: [200, 160, 90],
                                            muted: false, solo: false,
                                            events: track.events.iter()
                                                .map(|e| Event::new(e.position_beats as f32, e.length_beats as f32)).collect(),
                                            source, volume: 0.5, vol_env: vec![], pan_env: vec![],
                                            detected_bpm: track.source_tempo_bpm, beat_map: vec![],
                                            fx_cutoff: 18_000.0, fx_delay_mix: 0.0, fx_reverb_mix: 0.0,
                                            bus_send: 0.0,
                                            kind: if track.one_shot { "oneshot".into() } else { "loop".into() },
                                            root_note: track.root_note,
                                            plugin_path: String::new(), plugin_id: String::new(),
                                            surround_x: 0.0, surround_y: -1.0,
                                            auto_env: vec![], auto_param: 0, fx_chorus: 0.0, fx_flange: 0.0, fx_drive: 0.0, eq_low: 0.0, eq_mid: 0.0, eq_high: 0.0, step_notes: vec![], reversed: false, fx_phaser: 0.0, fx_ring: 0.0, fx_autopan: 0.0, invert: false, param_values: vec![], fx_conv: 0.0, clip_gain: 1.0, pitch_shift: 0.0, quick_fade: true, vca_group: 0, playlists: vec![], active_playlist: 0, surround_env: vec![], sidechain_from: -1, soundfont: String::new(), bus_target: -1, loop_beats: 8.0, midi_channel: -1, armed: false, surround_y_env: vec![], lfe_env: vec![], lfe_gain: 0.8, cc_events: vec![], bend_events: vec![], plugin_state_b64: String::new(), audio_armed: false, monitor: false, takes: vec![],
                                        });
                                        added += 1;
                                    }
                                    self.status = format!("Imported {added} tracks at {:.1} BPM {}/{}",
                                        proj.tempo_bpm, proj.time_sig_num, proj.time_sig_den);
                                }
                                None => self.status = "Unrecognised legacy project container".into(),
                            }
                        }
                    if ui.button("Preview in tempo/key").clicked() {
                        let root = wav.loop_meta.as_ref().and_then(|m| m.meta.root_note);
                        let mut shift = self.key_shift;
                        if let Some(root) = root {
                            let diff = (self.key_root - root as i32).rem_euclid(12);
                            shift += (if diff > 6 { diff - 12 } else { diff }) as f64;
                        }
                        let conformed = conform(&wav, self.bpm, shift);
                        let frames = conformed.frames();
                        let mut mixer = alkali_engine::BlockMixer::new(SR);
                        mixer.loop_region = Some((0, frames));
                        mixer.add_track(alkali_engine::MixTrack::new(
                            std::sync::Arc::from(conformed.samples.into_boxed_slice()),
                        ));
                        self.play_offset_beat = 0.0;
                        match alkali_engine::StreamingPlayer::start_mixer_with_settings(&self.ext.device.to_engine(), mixer, 0) {
                            Ok(p) => { self.player = Some(p); self.player_is_preview = true; self.status = "Previewing loop (Space stops)".into(); }
                            Err(e) => self.status = format!("Preview unavailable: {e}"),
                        }
                    }
                    if ui.button("Add as track").clicked() {
                        let name = std::path::Path::new(&path).file_stem()
                            .map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Loop".into());
                        let colors = [[220,170,80],[190,110,220],[90,200,200],[220,110,150]];
                        let color = colors[self.tracks.len() % colors.len()];
                        let beats = wav.loop_meta.as_ref()
                            .map(|m| m.meta.beats as f32).unwrap_or(LOOP_BEATS);
                        self.tracks.push(Track {
                            name, color, muted: false, solo: false,
                            events: vec![Event::new(0.0, beats)], source: path.clone(), volume: 0.5, vol_env: vec![], pan_env: vec![], detected_bpm: None, beat_map: vec![], fx_cutoff: 18_000.0, fx_delay_mix: 0.0, fx_reverb_mix: 0.0, bus_send: 0.0, kind: "loop".into(), root_note: None, plugin_path: String::new(), plugin_id: String::new(), surround_x: 0.0, surround_y: -1.0, auto_env: vec![], auto_param: 0, fx_chorus: 0.0, fx_flange: 0.0, fx_drive: 0.0, eq_low: 0.0, eq_mid: 0.0, eq_high: 0.0, step_notes: vec![], reversed: false, fx_phaser: 0.0, fx_ring: 0.0, fx_autopan: 0.0, invert: false, param_values: vec![], fx_conv: 0.0, clip_gain: 1.0, pitch_shift: 0.0, quick_fade: true, vca_group: 0, playlists: vec![], active_playlist: 0, surround_env: vec![], sidechain_from: -1, soundfont: String::new(), bus_target: -1, loop_beats: beats, midi_channel: -1, armed: false, surround_y_env: vec![], lfe_env: vec![], lfe_gain: 0.8, cc_events: vec![], bend_events: vec![], plugin_state_b64: String::new(), audio_armed: false, monitor: false, takes: vec![],
                        });
                        self.status = "Track added — paint it in".into();
                    }
                    if ui.button("Beat-map + add").clicked() {
                        match beat_map(&wav) {
                            Some((bpm, sure, beats)) => {
                                let name = std::path::Path::new(&path).file_stem()
                                    .map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "BeatMapped".into());
                                let colors = [[220,170,80],[190,110,220],[90,200,200],[220,110,150]];
                                let color = colors[self.tracks.len() % colors.len()];
                                let n_beats = beats.len();
                                self.tracks.push(Track {
                                    name, color, muted: false, solo: false,
                                    events: vec![Event::new(0.0, LOOP_BEATS)], source: path.clone(), volume: 0.5,
                                    vol_env: vec![], pan_env: vec![],
                                    detected_bpm: Some(bpm), beat_map: beats, fx_cutoff: 18_000.0, fx_delay_mix: 0.0, fx_reverb_mix: 0.0, bus_send: 0.0, kind: "loop".into(), root_note: None, plugin_path: String::new(), plugin_id: String::new(), surround_x: 0.0, surround_y: -1.0, auto_env: vec![], auto_param: 0, fx_chorus: 0.0, fx_flange: 0.0, fx_drive: 0.0, eq_low: 0.0, eq_mid: 0.0, eq_high: 0.0, step_notes: vec![], reversed: false, fx_phaser: 0.0, fx_ring: 0.0, fx_autopan: 0.0, invert: false, param_values: vec![], fx_conv: 0.0, clip_gain: 1.0, pitch_shift: 0.0, quick_fade: true, vca_group: 0, playlists: vec![], active_playlist: 0, surround_env: vec![], sidechain_from: -1, soundfont: String::new(), bus_target: -1, loop_beats: 8.0, midi_channel: -1, armed: false, surround_y_env: vec![], lfe_env: vec![], lfe_gain: 0.8, cc_events: vec![], bend_events: vec![], plugin_state_b64: String::new(), audio_armed: false, monitor: false, takes: vec![],
                                });
                                self.status = format!(
                                    "BeatMapped: {bpm:.1} BPM (confidence {sure:.2}), {n_beats} beats — will stretch to project tempo");
                            }
                            None => self.status = "Beat mapping found no steady beat in that file".into(),
                        }
                    }
                });
            }
        }
        if self.explorer_selected.is_none() {
            ui.label("Select a media file to preview or add it as a track.");
        }
    }
}

impl AlkaliApp {
    fn tools_dump_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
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
                if ui.toggle_value(&mut self.light_theme, "Light").changed() {
                    ctx.set_visuals(if self.light_theme {
                        egui::Visuals::light()
                    } else {
                        egui::Visuals::dark()
                    });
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
                    for (i, (_x, _y, stem, _env, _, _, _)) in stems.iter().enumerate() {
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
                    if let Some((_x, _y, stem, _env, _, _, _)) = stems.get(self.current_track) {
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
                if ui.button("Pack project zip").clicked() {
                    let result = pack_project_zip(
                        std::path::Path::new("alkali-project.zip"),
                        &self.snapshot(),
                        &self.tracks,
                    );
                    self.status = match result {
                        Ok(n) => format!("Packed alkali-project.zip ({n} files)"),
                        Err(e) => format!("Pack failed: {e}"),
                    };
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
                    self.load();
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
                    .sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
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
                    self.cd_markers.sort_by(|a, b| a.partial_cmp(b).unwrap());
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
                        track.auto_env = vec![(0.0, value as f32)];
                    }
                }
                if ui.button("Save playlist").clicked() {
                    track.playlists.push(track.events.clone());
                    self.status = format!("{} playlists saved", track.playlists.len());
                }
                if !track.playlists.is_empty() && ui.button("Next playlist").clicked() {
                    track.active_playlist = (track.active_playlist + 1) % track.playlists.len();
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
        self.apply_theme(ctx);
        self.poll_midi_input();
        self.ext_windows(ctx);
        // Live edits (arrangement/FX/tempo/key/loop) swap in as a
        // debounced graph snapshot; no playback restart.
        self.poll_live_snapshot();
        self.poll_output_meters(root_ui.ctx());
        if self.last_autosave.elapsed().as_secs() >= 60 {
            self.last_autosave = std::time::Instant::now();
            let _ = std::fs::write("alkali-autosave.json", self.snapshot());
        }
        let panel_frame = egui::Frame::new()
            .fill(if self.light_theme {
                egui::Color32::from_rgb(240, 240, 240)
            } else {
                egui::Color32::from_gray(27)
            })
            .inner_margin(egui::Margin::symmetric(4, 0));
        egui::Panel::top("menu")
            .exact_size(18.0)
            .frame(panel_frame)
            .show_inside(root_ui, |ui| self.menu_bar_ui(ui, ctx));
        if self.show_toolbar {
            egui::Panel::top("toolbar")
                .exact_size(25.0)
                .frame(panel_frame)
                .show_inside(root_ui, |ui| self.toolbar_ui(ui, ctx));
        }
        // Bottom panels are added outermost-first: status, dock, transport.
        if self.show_status_bar {
            egui::Panel::bottom("status")
                .exact_size(21.0)
                .frame(panel_frame)
                .show_inside(root_ui, |ui| self.status_bar_ui(ui));
        }
        if self.show_explorer || self.show_mixer {
            egui::Panel::bottom("dock")
                .resizable(true)
                .default_size(408.0)
                .frame(panel_frame)
                .show_inside(root_ui, |ui| self.dock_ui(ui));
        }
        egui::Panel::bottom("transport-strip")
            .exact_size(52.0)
            .frame(panel_frame)
            .show_inside(root_ui, |ui| self.transport_strip_ui(ui, ctx));
        self.dialogs_ui(ctx);
        self.extra_windows_ui(ctx);
        self.context_menu_ui(ctx);
        // Alt+0..8 windows (track view / explorer / clip editor / mixer /
        // video / plug-in / track properties / surround / soft synth).
        if self.show_clip_editor {
            egui::Window::new("Chopper").show(ctx, |ui| match self.selected {
                Some((ti, ei)) => {
                    if let Some(ev) = self.tracks.get_mut(ti).and_then(|t| t.events.get_mut(ei)) {
                        ui.label(format!("Track {} event {}", ti + 1, ei + 1));
                        ui.add(egui::Slider::new(&mut ev.start, 0.0..=512.0).text("Start (beats)"));
                        ui.add(
                            egui::Slider::new(&mut ev.length, 0.25..=512.0).text("Length (beats)"),
                        );
                        ui.add(
                            egui::Slider::new(&mut ev.source_start, 0.0..=512.0)
                                .text("Source offset"),
                        );
                        ui.add(egui::Slider::new(&mut ev.fade_in, 0.0..=8.0).text("Fade in"));
                        ui.add(egui::Slider::new(&mut ev.fade_out, 0.0..=8.0).text("Fade out"));
                        ui.label(format!("Fade curve: {}", ev.fade_curve));
                    }
                }
                None => {
                    ui.label("Select an event (Select tool) to edit it here.");
                }
            });
        }
        if self.show_video {
            egui::Window::new("Video").show(ctx, |ui| {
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
        }
        if self.show_plugin {
            egui::Window::new("Audio plug-in").show(ctx, |ui| {
                if let Some(track) = self.tracks.get(self.current_track) {
                    ui.label(format!("Track: {}", track.name));
                    if track.plugin_id.is_empty() {
                        ui.label("No plug-in assigned. Scan plug-ins in the Explorer.");
                    } else {
                        ui.label(format!("{} ({})", track.plugin_id, track.plugin_path));
                    }
                }
                if ui.button("Scan VST3 instruments").clicked() {
                    let found: Vec<String> = alkali_plugins::scan_vst3()
                        .into_iter()
                        .filter(|s| {
                            s.rsplit('(')
                                .next()
                                .map(|p| p.trim_end_matches(')'))
                                .is_some_and(|p| {
                                    alkali_plugins::is_vst3_instrument(std::path::Path::new(p))
                                })
                        })
                        .collect();
                    match found.first() {
                        Some(first) => {
                            let path = first
                                .rsplit('(')
                                .next()
                                .unwrap_or(first)
                                .trim_end_matches(')')
                                .to_string();
                            if let Some(track) = self.tracks.get_mut(self.current_track) {
                                track.plugin_path = path.clone();
                                self.status = format!(
                                    "VST3 instrument assigned: {path} ({} found)",
                                    found.len()
                                );
                            }
                        }
                        None => {
                            self.status = "No VST3 instruments found in standard locations".into()
                        }
                    }
                }
                self.plugin_state_ui(ui);
            });
        }
        if self.show_track_props {
            egui::Window::new("Track properties").show(ctx, |ui| {
                if let Some(track) = self.tracks.get_mut(self.current_track) {
                    ui.text_edit_singleline(&mut track.name);
                    ui.label(format!("Kind: {}", track.kind));
                    ui.label(format!("Source: {}", track.source));
                    ui.add(egui::Slider::new(&mut track.volume, 0.0..=1.5).text("Volume"));
                    ui.add(egui::Slider::new(&mut track.clip_gain, 0.01..=4.0).text("Clip gain"));
                    ui.add(egui::Slider::new(&mut track.bus_send, 0.0..=1.0).text("Bus send"));
                    ui.toggle_value(&mut track.muted, "Muted");
                    ui.toggle_value(&mut track.solo, "Solo");
                    ui.toggle_value(&mut track.armed, "Arm for live MIDI recording");
                    ui.add(
                        egui::Slider::new(&mut track.midi_channel, -1..=15)
                            .text("MIDI channel (-1 omni)"),
                    );
                    ui.label("VST3 instrument path (.vst3, MIDI tracks)");
                    ui.text_edit_singleline(&mut track.plugin_path);
                }
            });
        }
        if self.show_surround {
            egui::Window::new("Surround panner").show(ctx, |ui| {
                self.surround_ui(ui);
            });
        }
        if self.show_synth {
            egui::Window::new("Soft synth properties").show(ctx, |ui| {
                if let Some(track) = self.tracks.get_mut(self.current_track) {
                    ui.label(format!("Track: {} ({})", track.name, track.kind));
                    ui.label("Soundfont (DLS/SF2 path, empty = built-in synth)");
                    ui.text_edit_singleline(&mut track.soundfont);
                    ui.label(format!("{} step notes", track.step_notes.len()));
                }
            });
        }
        if self.show_analysis {
            egui::Window::new("Analysis / restoration")
                .default_size([560.0, 520.0])
                .show(ctx, |ui| {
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
                        let (rect, _) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), 120.0),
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
                            egui::vec2(ui.available_width(), 80.0),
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
                                        + i as f32 / spectrum.len().max(1) as f32 * srect.width(),
                                    srect.bottom()
                                        - ((db + 90.0) / 90.0).clamp(0.0, 1.0) * srect.height(),
                                )
                            })
                            .collect();
                        if pts.len() > 1 {
                            sp.add(egui::Shape::line(
                                pts,
                                egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(120, 220, 255)),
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
                                self.status = "Noise profile captured from selected track".into();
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
                                self.add_derived_track("Clicks removed", wav.samples, wav.channels);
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
                                self.analysis_readout = format!("{} onsets marked", onsets.len());
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Spectral band Hz");
                        ui.add(egui::DragValue::new(&mut self.spec_lo).range(10.0..=8000.0));
                        ui.add(egui::DragValue::new(&mut self.spec_hi).range(20.0..=16000.0));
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
                                self.add_derived_track("Spectral attenuated", out, wav.channels);
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Generator Hz");
                        ui.add(egui::DragValue::new(&mut self.gen_freq).range(20.0..=8000.0));
                        if ui.button("Tone -> new track").clicked() {
                            let mono = analysis::generate_tone(
                                self.gen_freq,
                                4.0,
                                SR,
                                analysis::ToneShape::Sine,
                            );
                            let stereo: Vec<f32> = mono.iter().flat_map(|s| [*s, *s]).collect();
                            self.add_derived_track("Tone", stereo, 2);
                        }
                        if ui.button("Pink noise -> new track").clicked() {
                            let mono = analysis::generate_noise(4.0, SR, analysis::NoiseKind::Pink);
                            let stereo: Vec<f32> = mono.iter().flat_map(|s| [*s, *s]).collect();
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
        }
        if self.show_dock {
            egui::Window::new("Dock").default_size([520.0, 300.0]).show(ctx, |ui| {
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
                if let Some(action) = self.key_bindings.action_for(key, modifiers) {
                    self.run_key_action(ctx, action);
                }
            }
            if self.player.is_some() {
                ctx.request_repaint();
            }
        }

        if self.current_track < self.tracks.len() && self.tracks[self.current_track].kind == "midi"
        {
            egui::Panel::bottom("piano-roll").show_inside(root_ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.heading("Piano roll");
                    if ui.button("Quantize 1/4").clicked() {
                        self.push_undo();
                        for n in &mut self.tracks[self.current_track].step_notes {
                            n.beat = (n.beat / 0.25).round() * 0.25;
                        }
                        self.status = "Quantized step notes to 0.25 beats".into();
                    }
                    if ui.button("Transpose +1").clicked() {
                        self.push_undo();
                        for n in &mut self.tracks[self.current_track].step_notes {
                            n.pitch = n.pitch.saturating_add(1).min(127);
                        }
                    }
                    if ui.button("Transpose -1").clicked() {
                        self.push_undo();
                        for n in &mut self.tracks[self.current_track].step_notes {
                            n.pitch = n.pitch.saturating_sub(1);
                        }
                    }
                    if ui.button("Velocity x1.25").clicked() {
                        self.push_undo();
                        for n in &mut self.tracks[self.current_track].step_notes {
                            n.velocity =
                                ((n.velocity as f32 * 1.25).round() as u8).clamp(1, 127);
                        }
                    }
                    if ui.button("Velocity x0.8").clicked() {
                        self.push_undo();
                        for n in &mut self.tracks[self.current_track].step_notes {
                            n.velocity =
                                ((n.velocity as f32 * 0.8).round() as u8).clamp(1, 127);
                        }
                    }
                    ui.toggle_value(
                        &mut self.tracks[self.current_track].armed,
                        "Arm (live MIDI)",
                    );
                });
                let midi = std::fs::read(&self.tracks[self.current_track].source)
                    .ok()
                    .and_then(|b| alkali_midi::parse_smf(&b));
                let total = self.project_beats();
                let (lo, hi) = (36.0f32, 84.0f32);
                let avail = ui.available_size();
                let (rect, resp) = ui.allocate_exact_size(
                    egui::vec2(avail.x, 140.0),
                    egui::Sense::click_and_drag(),
                );
                let beat_at = |x: f32| (x - rect.left()) / rect.width() * total;
                let pitch_at = |y: f32| {
                    (lo + (rect.bottom() - y) / rect.height() * (hi - lo))
                        .round()
                        .clamp(0.0, 127.0) as u8
                };
                let note_rect = |n: &StepNote| {
                    let x = rect.left() + n.beat / total * rect.width();
                    let w = (n.length / total * rect.width()).max(6.0);
                    let y = rect.bottom()
                        - (n.pitch as f32 - lo) / (hi - lo) * rect.height()
                        - 3.0;
                    egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, 6.0))
                };
                if let Some(pos) = resp.interact_pointer_pos() {
                    let hit = self.tracks[self.current_track]
                        .step_notes
                        .iter()
                        .rposition(|n| note_rect(n).expand(2.0).contains(pos));
                    if resp.drag_started() {
                        if let Some(i) = hit {
                            self.selected_note = Some(i);
                            let n = self.tracks[self.current_track].step_notes[i];
                            let near_edge = pos.x > note_rect(&n).right() - 7.0;
                            let shift = ui.input(|inp| inp.modifiers.shift);
                            self.note_drag = Some((
                                i,
                                if near_edge || shift {
                                    NoteDrag::Resize
                                } else {
                                    NoteDrag::Move
                                },
                                beat_at(pos.x) - n.beat,
                                pitch_at(pos.y) as i32 - n.pitch as i32,
                            ));
                        }
                    }
                    if resp.dragged() {
                        if let Some((i, mode, grab_beat, grab_pitch)) = self.note_drag {
                            if let Some(n) =
                                self.tracks[self.current_track].step_notes.get_mut(i)
                            {
                                match mode {
                                    NoteDrag::Move => {
                                        n.beat = (beat_at(pos.x) - grab_beat)
                                            .clamp(0.0, (total - n.length).max(0.0));
                                        n.pitch = (pitch_at(pos.y) as i32 - grab_pitch)
                                            .clamp(0, 127) as u8;
                                    }
                                    NoteDrag::Resize => {
                                        n.length =
                                            (beat_at(pos.x) - n.beat).clamp(0.05, total);
                                    }
                                }
                                self.status = format!(
                                    "Note pitch {} beat {:.2} len {:.2} vel {}",
                                    n.pitch, n.beat, n.length, n.velocity
                                );
                            }
                        }
                    }
                    if resp.drag_stopped() {
                        self.note_drag = None;
                    }
                    if resp.secondary_clicked() {
                        if let Some(i) = hit {
                            self.push_undo();
                            self.tracks[self.current_track].step_notes.remove(i);
                            self.selected_note = None;
                            self.status = "Step note deleted".into();
                        }
                    } else if resp.clicked() && hit.is_none() {
                        let beat = beat_at(pos.x).round().clamp(0.0, total);
                        let pitch = pitch_at(pos.y);
                        self.push_undo();
                        self.tracks[self.current_track]
                            .step_notes
                            .push(StepNote::new(beat, pitch));
                        self.selected_note =
                            Some(self.tracks[self.current_track].step_notes.len() - 1);
                        self.status = format!(
                            "Step note: pitch {pitch} at beat {beat:.0} (drag to move, right edge/shift-drag resizes, right-click deletes)"
                        );
                    } else if resp.clicked() {
                        self.selected_note = hit;
                    }
                }
                let painter = ui.painter_at(rect);
                painter.rect_filled(rect, 4.0, egui::Color32::from_gray(28));
                if let Some(midi) = &midi {
                    for note in &midi.notes {
                        let n = StepNote {
                            beat: note.start_beat as f32,
                            pitch: note.pitch,
                            velocity: note.velocity,
                            length: note.length_beats as f32,
                        };
                        painter.rect_filled(
                            note_rect(&n),
                            2.0,
                            egui::Color32::from_rgba_unmultiplied(240, 220, 120, 90),
                        );
                    }
                }
                for (i, n) in self.tracks[self.current_track]
                    .step_notes
                    .iter()
                    .enumerate()
                {
                    let alpha = 80 + (n.velocity as u16 * 175 / 127) as u8;
                    painter.rect_filled(
                        note_rect(n),
                        2.0,
                        egui::Color32::from_rgba_unmultiplied(120, 220, 255, alpha),
                    );
                    if self.selected_note == Some(i) {
                        painter.rect_stroke(
                            note_rect(n),
                            2.0,
                            egui::Stroke::new(1.5_f32, egui::Color32::WHITE),
                            egui::StrokeKind::Outside,
                        );
                    }
                }
                // Velocity lane: drag vertically on/near a note stem.
                let (vrect, vresp) = ui.allocate_exact_size(
                    egui::vec2(avail.x, 48.0),
                    egui::Sense::click_and_drag(),
                );
                let vpainter = ui.painter_at(vrect);
                vpainter.rect_filled(vrect, 4.0, egui::Color32::from_gray(22));
                vpainter.text(
                    vrect.left_top() + egui::vec2(4.0, 2.0),
                    egui::Align2::LEFT_TOP,
                    "Velocity (drag)",
                    egui::FontId::proportional(10.0),
                    egui::Color32::from_gray(160),
                );
                for n in &self.tracks[self.current_track].step_notes {
                    let x = vrect.left() + n.beat / total * vrect.width();
                    let h = n.velocity as f32 / 127.0 * (vrect.height() - 6.0);
                    vpainter.line_segment(
                        [
                            egui::pos2(x, vrect.bottom() - 3.0),
                            egui::pos2(x, vrect.bottom() - 3.0 - h),
                        ],
                        egui::Stroke::new(3.0_f32, egui::Color32::from_rgb(120, 220, 255)),
                    );
                }
                if (vresp.clicked() || vresp.dragged())
                    && !self.tracks[self.current_track].step_notes.is_empty()
                {
                    if let Some(pos) = vresp.interact_pointer_pos() {
                        let frac = ((vrect.bottom() - 3.0 - pos.y)
                            / (vrect.height() - 6.0))
                            .clamp(0.0, 1.0);
                        let velocity = (frac * 127.0).round().clamp(1.0, 127.0) as u8;
                        let beat = (pos.x - vrect.left()) / vrect.width() * total;
                        let nearest = self.tracks[self.current_track]
                            .step_notes
                            .iter()
                            .enumerate()
                            .min_by(|a, b| {
                                (a.1.beat - beat)
                                    .abs()
                                    .partial_cmp(&(b.1.beat - beat).abs())
                                    .unwrap()
                            })
                            .map(|(i, _)| i);
                        let target = match self.selected_note {
                            Some(i)
                                if (self.tracks[self.current_track].step_notes[i].beat
                                    - beat)
                                    .abs()
                                    < 1.0 =>
                            {
                                Some(i)
                            }
                            _ => nearest,
                        };
                        if let Some(i) = target {
                            self.selected_note = Some(i);
                            self.tracks[self.current_track].step_notes[i].velocity =
                                velocity;
                            self.status = format!("Velocity {velocity}");
                        }
                    }
                }
                ui.horizontal(|ui| {
                    if ui.button("Quantize step notes").clicked() {
                        for note in &mut self.tracks[self.current_track].step_notes {
                            note.beat = note.beat.round();
                        }
                    }
                    if ui.button("Transpose +1").clicked() {
                        for note in &mut self.tracks[self.current_track].step_notes {
                            note.pitch = (note.pitch + 1).min(127);
                        }
                    }
                    if ui.button("Transpose -1").clicked() {
                        for note in &mut self.tracks[self.current_track].step_notes {
                            note.pitch = note.pitch.saturating_sub(1);
                        }
                    }
                    ui.label(format!(
                        "{} step notes{}",
                        self.tracks[self.current_track].step_notes.len(),
                        midi.as_ref()
                            .map(|m| format!(", {} file notes (faint)", m.notes.len()))
                            .unwrap_or_default()
                    ));
                });
                if let Some(midi) = &midi {
                    egui::ScrollArea::vertical().max_height(70.0).show(ui, |ui| {
                        for note in midi.notes.iter().take(64) {
                            ui.monospace(format!(
                                "beat {:6.2}  pitch {:3}  len {:.2}  vel {}  ch {}",
                                note.start_beat,
                                note.pitch,
                                note.length_beats,
                                note.velocity,
                                note.channel
                            ));
                        }
                        for ev in midi.events.iter().take(64) {
                            ui.monospace(format!(
                                "event beat {:6.2} ch {} {:?}",
                                ev.beat,
                                ev.channel + 1,
                                ev.kind
                            ));
                        }
                    });
                    ui.label(format!(
                        "{} non-note MIDI events (CC/bend/program/aftertouch/sysex; tempo events: {})",
                        midi.events.len(),
                        midi.tempo_map.len()
                    ));
                }
            });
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
                            .fill(egui::Color32::WHITE)
                            .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_gray(120)))
                            .inner_margin(egui::Margin::symmetric(6, 2))
                            .show(ui, |ui| {
                                ui.label(name);
                            });
                    });
            }
            if ctx.input(|i| i.pointer.any_released()) {
                let path = (*payload).clone();
                if is_explorer_media(&path) && !is_video_path(&path) {
                    self.explorer_selected = Some(path.clone());
                    self.status = format!("Dropped {path} — use Add as track in Explorer");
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
            .frame(egui::Frame::new().fill(if self.light_theme {
                egui::Color32::from_rgb(240, 240, 240)
            } else {
                egui::Color32::from_gray(27)
            }))
            .show_inside(root_ui, |ui| {
                let light = self.light_theme;
                let header_w = 258.0f32;
                let avail = ui.available_size();
                let grid_w = (avail.x - header_w).max(200.0);
                self.last_grid_w = grid_w;
                let total_beats = self.project_beats();
                let px_per_beat = 10.1 * self.zoom.max(0.05);
                let view_start = self.view_start;
                let per_bar = ((self.time_sig_num * 4) / self.time_sig_den.max(1)).max(1) as f32;
                // Per-track row heights (collapsed = 24 pitch).
                self.collapsed_tracks.resize(self.tracks.len(), false);
                self.fader_modes.resize(self.tracks.len(), 0);
                let row_heights: Vec<f32> = (0..self.tracks.len())
                    .map(|i| {
                        if self.collapsed_tracks[i] {
                            24.0
                        } else {
                            self.track_height.max(24.0)
                        }
                    })
                    .collect();
                let tracks_h: f32 = row_heights.iter().sum();
                let (rect, _resp) = ui.allocate_exact_size(avail, egui::Sense::hover());
                let painter = ui.painter_at(rect);
                let grid_x = rect.left() + header_w;
                let readout_h = 36.0f32;
                let grid_y = rect.top() + readout_h;
                let master_h = 46.0f32;
                let master_y = (rect.bottom() - master_h).max(grid_y + tracks_h);
                let ink = if light {
                    egui::Color32::BLACK
                } else {
                    egui::Color32::WHITE
                };
                let panel_bg = if light {
                    egui::Color32::from_rgb(240, 240, 240)
                } else {
                    egui::Color32::from_gray(38)
                };
                let empty_bg = if light {
                    egui::Color32::from_rgb(200, 200, 200)
                } else {
                    egui::Color32::from_gray(45)
                };
                let grid_col = if light {
                    egui::Color32::from_rgb(192, 192, 192)
                } else {
                    egui::Color32::from_gray(70)
                };
                let beat = self.playhead_beat();
                let secs = beat_to_seconds(&self.play_markers, self.bpm, beat);
                // --- Readout band (left 258px) + ruler ---
                painter.rect_filled(
                    egui::Rect::from_min_size(rect.left_top(), egui::vec2(header_w, readout_h)),
                    0.0,
                    panel_bg,
                );
                painter.text(
                    egui::pos2(rect.left() + 8.0, rect.top() + 7.0),
                    egui::Align2::LEFT_TOP,
                    fmt_time(secs),
                    egui::FontId::proportional(22.0),
                    ink,
                );
                painter.text(
                    egui::pos2(rect.left() + 168.0, rect.top() + 9.0),
                    egui::Align2::LEFT_TOP,
                    fmt_pos(beat, self.time_sig_num, self.time_sig_den),
                    egui::FontId::proportional(16.0),
                    ink,
                );
                // Ruler background: loop/marker bar 9px + beat ruler 16px.
                let loop_bar = egui::Rect::from_min_max(
                    egui::pos2(grid_x, rect.top() + 4.0),
                    egui::pos2(rect.right(), rect.top() + 13.0),
                );
                let ruler = egui::Rect::from_min_max(
                    egui::pos2(grid_x, rect.top() + 13.0),
                    egui::pos2(rect.right(), rect.top() + 29.0),
                );
                painter.rect_filled(loop_bar, 0.0, panel_bg);
                painter.rect_filled(ruler, 0.0, panel_bg);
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
                        if light {
                            egui::Color32::from_rgb(160, 160, 160)
                        } else {
                            egui::Color32::from_gray(90)
                        },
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
                // Beat ruler ticks + bar labels (1.1 5.1 9.1 ... every 4 bars).
                let first_beat = view_start.floor() as i32;
                let last_beat = (view_start + grid_w / px_per_beat).ceil() as i32;
                for b in first_beat..=last_beat {
                    if b < 0 {
                        continue;
                    }
                    let x = grid_x + (b as f32 - view_start) * px_per_beat;
                    let is_bar = (b as f32) % per_bar == 0.0;
                    let tick_h = if is_bar { 7.0 } else { 4.0 };
                    painter.line_segment(
                        [
                            egui::pos2(x, ruler.bottom() - tick_h),
                            egui::pos2(x, ruler.bottom()),
                        ],
                        egui::Stroke::new(
                            1.0_f32,
                            if light {
                                egui::Color32::from_gray(100)
                            } else {
                                egui::Color32::from_gray(160)
                            },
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
                            egui::FontId::proportional(10.0),
                            ink,
                        );
                    }
                }
                painter.line_segment(
                    [
                        egui::pos2(rect.left(), grid_y - 1.0),
                        egui::pos2(rect.right(), grid_y - 1.0),
                    ],
                    egui::Stroke::new(1.0_f32, egui::Color32::from_gray(160)),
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
                let mut y = grid_y - self.track_scroll;
                for (ti, track) in self.tracks.iter_mut().enumerate() {
                    let row_h = row_heights[ti];
                    row_tops.push(y);
                    let collapsed = self.collapsed_tracks[ti];
                    let selected_track = ti == self.current_track;
                    let header_bg = if light {
                        if selected_track {
                            egui::Color32::from_rgb(180, 210, 234)
                        } else {
                            egui::Color32::from_rgb(240, 240, 240)
                        }
                    } else if selected_track {
                        egui::Color32::from_gray(70)
                    } else {
                        egui::Color32::from_gray(38)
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
                        egui::Stroke::new(1.0_f32, egui::Color32::from_gray(192)),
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
                            egui::Stroke::new(1.0_f32, egui::Color32::from_gray(140)),
                            egui::StrokeKind::Inside,
                        );
                        painter.text(
                            r.center(),
                            egui::Align2::CENTER_CENTER,
                            glyph,
                            egui::FontId::proportional(8.0),
                            ink,
                        );
                        let resp = ui.interact(
                            r,
                            ui.id().with(("minmax", ti, glyph)),
                            egui::Sense::click(),
                        );
                        if resp.on_hover_text(tip).clicked() {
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
                        egui::Stroke::new(1.0_f32, egui::Color32::from_gray(120)),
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
                    } else if chip_resp.clicked() {
                        self.current_track = ti;
                    }
                    // Track name (inline rename on double-click).
                    let name_x = rect.left() + 51.0;
                    let name_w = 96.0;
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
                        while name.chars().count() > 16 {
                            name.pop();
                        }
                        if name.len() < track.name.len() {
                            name.push_str("..");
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
                        if name_resp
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
                        egui::pos2(rect.left() + 152.0, y + 3.0),
                        egui::vec2(15.0, 15.0),
                    );
                    if track.kind != "bus" && track.kind != "midi" {
                        painter.rect_filled(fx_rect, 0.0, panel_bg);
                        painter.rect_stroke(
                            fx_rect,
                            0.0,
                            egui::Stroke::new(1.0_f32, egui::Color32::from_gray(140)),
                            egui::StrokeKind::Inside,
                        );
                        painter.text(
                            fx_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            ph::FADERS,
                            egui::FontId::proportional(12.0),
                            ink,
                        );
                        if ui
                            .interact(fx_rect, ui.id().with(("fx", ti)), egui::Sense::click())
                            .on_hover_text("Track FX\u{2026}")
                            .clicked()
                        {
                            self.current_track = ti;
                            self.show_plugin = true;
                        }
                    }
                    let bus_rect = egui::Rect::from_min_size(
                        egui::pos2(rect.left() + 172.0, y + 3.0),
                        egui::vec2(20.0, 15.0),
                    );
                    let bus_label = if track.kind == "midi" {
                        format!("{}{}", ph::PIANO_KEYS, track.midi_channel.max(0) + 1)
                    } else if track.bus_target >= 0 {
                        format!("{}{}", ph::SPEAKER_HIGH, track.bus_target + 1)
                    } else {
                        format!("{}\u{25be}", ph::SPEAKER_HIGH)
                    };
                    painter.text(
                        bus_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        bus_label,
                        egui::FontId::proportional(10.0),
                        if light {
                            egui::Color32::from_rgb(0, 128, 0)
                        } else {
                            egui::Color32::from_rgb(120, 220, 120)
                        },
                    );
                    if ui
                        .interact(bus_rect, ui.id().with(("bus", ti)), egui::Sense::click())
                        .on_hover_text("Output device / bus assignment")
                        .clicked()
                    {
                        self.current_track = ti;
                        self.fader_modes[ti] = 2;
                    }
                    // Mute (circle-slash, yellow when active).
                    let mute_rect = egui::Rect::from_min_size(
                        egui::pos2(rect.left() + 198.0, y + 3.0),
                        egui::vec2(15.0, 15.0),
                    );
                    painter.rect_filled(
                        mute_rect,
                        0.0,
                        if track.muted {
                            egui::Color32::WHITE
                        } else {
                            panel_bg
                        },
                    );
                    painter.text(
                        mute_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        ph::SPEAKER_X,
                        egui::FontId::proportional(12.0),
                        if track.muted {
                            egui::Color32::from_rgb(255, 255, 0)
                        } else {
                            ink
                        },
                    );
                    if ui
                        .interact(mute_rect, ui.id().with(("mute", ti)), egui::Sense::click())
                        .on_hover_text("Mute (Z)")
                        .clicked()
                    {
                        track.muted = !track.muted;
                        self.current_track = ti;
                    }
                    // Solo (!, magenta when active).
                    let solo_rect = egui::Rect::from_min_size(
                        egui::pos2(rect.left() + 218.0, y + 3.0),
                        egui::vec2(12.0, 15.0),
                    );
                    painter.rect_filled(
                        solo_rect,
                        0.0,
                        if track.solo {
                            egui::Color32::WHITE
                        } else {
                            panel_bg
                        },
                    );
                    painter.text(
                        solo_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "!",
                        egui::FontId::proportional(12.0),
                        if track.solo {
                            egui::Color32::from_rgb(204, 51, 255)
                        } else {
                            ink
                        },
                    );
                    if ui
                        .interact(solo_rect, ui.id().with(("solo", ti)), egui::Sense::click())
                        .on_hover_text("Solo (X)")
                        .clicked()
                    {
                        track.solo = !track.solo;
                        self.current_track = ti;
                    }
                    // Second row: fader mode dropdown + readout + slider.
                    if !collapsed {
                        let mode = self.fader_modes[ti];
                        let mut mode_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(egui::Rect::from_min_size(
                                    egui::pos2(rect.left() + 50.0, y + 24.0),
                                    egui::vec2(46.0, 18.0),
                                ))
                                .layout(egui::Layout::left_to_right(egui::Align::Center)),
                        );
                        let mode_label = ["Vol:", "Pan:", "Bus:"][mode as usize];
                        egui::ComboBox::from_id_salt(("fader-mode", ti))
                            .selected_text(mode_label)
                            .width(44.0)
                            .show_ui(&mut mode_ui, |ui| {
                                for (m, label) in [(0u8, "Vol:"), (1, "Pan:"), (2, "Bus:")] {
                                    ui.selectable_value(&mut self.fader_modes[ti], m, label);
                                }
                            })
                            .response
                            .on_hover_text("Multipurpose fader mode");
                        let readout = match mode {
                            1 => format!(
                                "{:.0}",
                                track.pan_env.first().map(|p| p.1).unwrap_or(0.0) * 100.0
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
                        painter.text(
                            egui::pos2(rect.left() + 100.0, y + 27.0),
                            egui::Align2::LEFT_TOP,
                            readout,
                            egui::FontId::proportional(11.0),
                            ink,
                        );
                        painter.line_segment(
                            [
                                egui::pos2(rect.left() + 150.0, y + 33.0),
                                egui::pos2(rect.left() + 246.0, y + 33.0),
                            ],
                            egui::Stroke::new(2.0_f32, egui::Color32::from_gray(170)),
                        );
                        let mut slider_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(egui::Rect::from_min_size(
                                    egui::pos2(rect.left() + 148.0, y + 24.0),
                                    egui::vec2(102.0, 18.0),
                                ))
                                .layout(egui::Layout::left_to_right(egui::Align::Center)),
                        );
                        slider_ui.spacing_mut().slider_width = 96.0;
                        match mode {
                            1 => {
                                let mut pan = track.pan_env.first().map(|p| p.1).unwrap_or(0.0);
                                if slider_ui
                                    .add(egui::Slider::new(&mut pan, -1.0..=1.0).show_value(false))
                                    .on_hover_text("Multipurpose fader (pan)")
                                    .changed()
                                {
                                    track.pan_env = vec![(0.0, pan), (total_beats, pan)];
                                }
                            }
                            2 => {
                                slider_ui
                                    .add(
                                        egui::Slider::new(&mut track.bus_send, 0.0..=1.0)
                                            .show_value(false),
                                    )
                                    .on_hover_text("Multipurpose fader (bus send)");
                            }
                            _ => {
                                // Tapered fader: -Inf..+12 dB, default
                                // -6.0 dB (MIDI tracks 0). Double-click
                                // resets to 0.0 dB as in the reference.
                                let mut pos = volume_to_fader_pos(track.volume);
                                let resp = slider_ui
                                    .add(egui::Slider::new(&mut pos, 0.0..=1.0).show_value(false))
                                    .on_hover_text("Multipurpose fader");
                                if resp.double_clicked() {
                                    track.volume = 1.0;
                                } else if resp.changed() {
                                    track.volume = fader_pos_to_volume(pos);
                                }
                            }
                        }
                    }
                    // --- Events: white background, waveform in track colour ---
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
                        let is_selected = self.selected == Some((ti, ei));
                        let ev_bg = if light {
                            if is_selected {
                                egui::Color32::from_rgb(
                                    ((base.r() as u16 + 255) / 2) as u8,
                                    ((base.g() as u16 + 255) / 2) as u8,
                                    ((base.b() as u16 + 255) / 2) as u8,
                                )
                            } else {
                                egui::Color32::WHITE
                            }
                        } else if is_selected {
                            egui::Color32::from_gray(80)
                        } else {
                            egui::Color32::from_gray(50)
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
                        // Waveform peaks (stereo: two bands), repeated per loop.
                        if let Some(peaks) = self.peaks.get(&track.source) {
                            if !peaks.is_empty() && track.kind != "midi" {
                                let wave_col = if track.muted {
                                    base.gamma_multiply(0.4)
                                } else {
                                    base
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
                                        ev_bg,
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
                    let show_vol = self.env_mode == EnvMode::Volume
                        || (self.env_mode == EnvMode::None && !track.vol_env.is_empty());
                    let show_pan = self.env_mode == EnvMode::Pan
                        || (self.env_mode == EnvMode::None && !track.pan_env.is_empty());
                    let draw_env = |points: &[(f32, f32)],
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
                        let mut prev = egui::pos2(
                            grid_x - view_start * px_per_beat,
                            y_of(env_at(points, 0.0, vdef)),
                        );
                        let steps = ((grid_w / px_per_beat) as i32).clamp(1, 512);
                        for i in 1..=steps {
                            let b = view_start + i as f32;
                            let pt = egui::pos2(
                                grid_x + (b - view_start) * px_per_beat,
                                y_of(env_at(points, b, vdef)),
                            );
                            painter.line_segment([prev, pt], egui::Stroke::new(1.0_f32, line_col));
                            prev = pt;
                        }
                        for &(b, value) in points {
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
                            egui::Color32::from_rgb(127, 127, 255),
                            egui::Color32::from_rgb(0, 0, 255),
                        );
                    }
                    if show_pan {
                        draw_env(
                            &track.pan_env,
                            -1.0,
                            1.0,
                            0.0,
                            egui::Color32::from_rgb(255, 69, 63),
                            egui::Color32::from_rgb(255, 0, 0),
                        );
                    }
                    if self.env_mode == EnvMode::Automation && !track.auto_env.is_empty() {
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
                let painter = painter.with_clip_rect(rect);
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
                    egui::Stroke::new(1.0_f32, egui::Color32::from_gray(192)),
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
                    egui::pos2(rect.left() + 198.0, master_y + 3.0),
                    egui::vec2(15.0, 15.0),
                );
                painter.rect_filled(
                    m_mute,
                    0.0,
                    if self.master_muted {
                        egui::Color32::WHITE
                    } else {
                        panel_bg
                    },
                );
                painter.text(
                    m_mute.center(),
                    egui::Align2::CENTER_CENTER,
                    ph::SPEAKER_X,
                    egui::FontId::proportional(12.0),
                    if self.master_muted {
                        egui::Color32::from_rgb(255, 255, 0)
                    } else {
                        ink
                    },
                );
                if ui
                    .interact(m_mute, ui.id().with("master-mute"), egui::Sense::click())
                    .on_hover_text("Mute (Z)")
                    .clicked()
                {
                    self.master_muted = !self.master_muted;
                }
                let m_solo = egui::Rect::from_min_size(
                    egui::pos2(rect.left() + 218.0, master_y + 3.0),
                    egui::vec2(12.0, 15.0),
                );
                painter.rect_filled(
                    m_solo,
                    0.0,
                    if self.master_solo {
                        egui::Color32::WHITE
                    } else {
                        panel_bg
                    },
                );
                painter.text(
                    m_solo.center(),
                    egui::Align2::CENTER_CENTER,
                    "!",
                    egui::FontId::proportional(12.0),
                    if self.master_solo {
                        egui::Color32::from_rgb(204, 51, 255)
                    } else {
                        ink
                    },
                );
                if ui
                    .interact(m_solo, ui.id().with("master-solo"), egui::Sense::click())
                    .on_hover_text("Solo (X)")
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
                // Playhead (black in light theme) over ruler + tracks + master.
                let px = grid_x + (beat - view_start) * px_per_beat;
                if px >= grid_x && px <= rect.right() {
                    painter.line_segment(
                        [
                            egui::pos2(px, rect.top() + 4.0),
                            egui::pos2(px, master_y + master_h),
                        ],
                        egui::Stroke::new(1.0_f32, ink),
                    );
                }
                // --- Pointer interaction over the grid ---
                let grid_rect = egui::Rect::from_min_max(
                    egui::pos2(grid_x, grid_y),
                    egui::pos2(rect.right(), grid_y + tracks_h),
                );
                let response = ui.interact(
                    grid_rect,
                    ui.id().with("grid"),
                    egui::Sense::click_and_drag(),
                );
                // Ruler + loop bar interaction.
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
                        snap_grid_to(raw, self.grid_snap, total_beats)
                    } else {
                        raw.clamp(0.0, total_beats)
                    };
                    if ruler_resp.drag_started() && pos.y <= loop_bar.bottom() {
                        let lx2 = grid_x + (self.loop_region.0 - view_start) * px_per_beat;
                        let rx2 = grid_x + (self.loop_region.1 - view_start) * px_per_beat;
                        self.loop_drag =
                            Some(match gui_parity::loop_bar_hit(pos, loop_bar, lx2, rx2) {
                                gui_parity::LoopHit::StartHandle => LoopDrag::Start,
                                gui_parity::LoopHit::EndHandle => LoopDrag::End,
                                _ => LoopDrag::New(snapped),
                            });
                    }
                    if ruler_resp.dragged() {
                        match self.loop_drag {
                            Some(LoopDrag::Start) => {
                                self.loop_region.0 =
                                    snapped.min(self.loop_region.1 - self.grid_snap);
                            }
                            Some(LoopDrag::End) => {
                                self.loop_region.1 =
                                    snapped.max(self.loop_region.0 + self.grid_snap);
                            }
                            Some(LoopDrag::New(a)) => {
                                self.loop_region = if a <= snapped {
                                    (a, snapped.max(a + self.grid_snap))
                                } else {
                                    (snapped, a)
                                };
                            }
                            None => {}
                        }
                        if self.loop_drag.is_some() {
                            self.loop_enabled = true;
                            self.status = format!(
                                "Loop region {:.1}..{:.1} beats",
                                self.loop_region.0, self.loop_region.1
                            );
                        }
                    }
                    if ruler_resp.drag_stopped() {
                        self.loop_drag = None;
                    }
                    if ruler_resp.double_clicked() {
                        if pos.y <= loop_bar.bottom() {
                            // Double-click empty marker ruler: add marker;
                            // on existing marker: disable/remove it.
                            if let Some(i) =
                                self.markers.iter().position(|m| (m - snapped).abs() < 0.5)
                            {
                                self.push_undo();
                                self.markers.remove(i);
                                self.status = "Marker disabled".into();
                            } else {
                                self.push_undo();
                                self.markers.push(snapped);
                                self.markers.sort_by(|a, b| a.partial_cmp(b).unwrap());
                                self.status = format!("Marker at beat {snapped:.1}");
                            }
                        } else {
                            self.cursor_beat = snapped;
                            self.status = format!("Cursor at beat {snapped:.1}");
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
                            // Ctrl+Shift+wheel: cursor in grid increments.
                            let step = self.grid_snap.max(0.0625) * scroll.y.signum();
                            self.cursor_beat = (self.cursor_beat + step).clamp(0.0, total_beats);
                            self.status = format!("Cursor at beat {:.2}", self.cursor_beat);
                        } else if ctrl {
                            // Ctrl+wheel: vertical scroll (capture behaviour).
                            self.track_scroll = (self.track_scroll - scroll.y).max(0.0);
                        } else if modifiers.shift {
                            let visible = grid_w / px_per_beat;
                            let max_start = (total_beats - visible).max(0.0);
                            self.view_start =
                                (self.view_start - scroll.y / px_per_beat).clamp(0.0, max_start);
                        } else {
                            // Plain wheel: zoom time (capture behaviour).
                            self.zoom = (self.zoom * if scroll.y > 0.0 { 1.1 } else { 1.0 / 1.1 })
                                .clamp(0.2, 16.0);
                        }
                    }
                }
                if let Some(pos) = response.interact_pointer_pos() {
                    let limit = total_beats;
                    let raw_beat = view_start + (pos.x - grid_x) / px_per_beat;
                    let beat_at = if self.snap_enabled && !ui.input(|i| i.modifiers.shift) {
                        snap_grid_to(raw_beat, self.grid_snap, limit)
                    } else {
                        raw_beat.clamp(0.0, limit)
                    };
                    let mut ti = self.tracks.len().saturating_sub(1);
                    for (i, top) in row_tops.iter().enumerate() {
                        if pos.y >= *top && pos.y < top + row_heights[i] {
                            ti = i;
                            break;
                        }
                    }
                    if !self.tracks.is_empty() {
                        self.current_track = ti;
                        if response.drag_started() {
                            self.drag_start = Some((ti, beat_at));
                        }
                        if response.drag_stopped() {
                            if let Some((dt, ds)) = self.drag_start.take() {
                                if self.tool == Tool::TimeSelection {
                                    let (a, b) = if ds <= beat_at {
                                        (ds, beat_at)
                                    } else {
                                        (beat_at, ds)
                                    };
                                    self.time_selection = Some((a, b));
                                    self.status = format!("Time selection {a:.1}..{b:.1} beats");
                                } else if matches!(self.tool, Tool::Draw | Tool::Paint) && dt == ti
                                {
                                    let (start, end) = if ds <= beat_at {
                                        (ds, beat_at)
                                    } else {
                                        (beat_at, ds)
                                    };
                                    let len = (end - start).max(self.tracks[ti].loop_beats);
                                    self.push_undo();
                                    self.tracks[ti]
                                        .events
                                        .push(Event::new(start, len.min(limit - start)));
                                    self.tracks[ti]
                                        .events
                                        .sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap());
                                }
                            }
                        }
                        let env_editing =
                            self.env_mode != EnvMode::None || self.tool == Tool::Envelope;
                        if env_editing && (response.clicked() || response.secondary_clicked()) {
                            if self.env_mode == EnvMode::None {
                                self.env_mode = EnvMode::Volume;
                            }
                            let y = row_tops[ti];
                            let row_h = row_heights[ti];
                            let frac = 1.0 - ((pos.y - y - 4.0) / (row_h - 8.0)).clamp(0.0, 1.0);
                            let value = match self.env_mode {
                                EnvMode::Volume => frac * 1.5,
                                EnvMode::Automation => frac,
                                _ => frac * 2.0 - 1.0,
                            };
                            let points = match self.env_mode {
                                EnvMode::Volume => &mut self.tracks[ti].vol_env,
                                EnvMode::Automation => &mut self.tracks[ti].auto_env,
                                EnvMode::Surround => &mut self.tracks[ti].surround_env,
                                _ => &mut self.tracks[ti].pan_env,
                            };
                            if response.secondary_clicked() {
                                let idx = points
                                    .iter()
                                    .position(|&(b, _)| (b - beat_at).abs() < 1.0)
                                    .unwrap_or(usize::MAX);
                                self.ctx_menu = Some((CtxKind::Envelope, pos, ti, idx));
                            } else {
                                points.retain(|&(b, _)| (b - beat_at).abs() >= 0.01);
                                points.push((beat_at, value));
                                points.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
                            }
                        } else if response.double_clicked() {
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
                                    self.push_undo();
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
                                }
                            } else if matches!(self.tool, Tool::Select | Tool::TimeSelection) {
                                self.selected = hit.map(|ei| (ti, ei));
                                self.cursor_beat = beat_at;
                            } else if matches!(self.tool, Tool::Draw | Tool::Paint) && hit.is_none()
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
                                self.tracks[ti]
                                    .events
                                    .push(Event::new(beat_at, lb.min((limit - beat_at).max(0.0))));
                                self.tracks[ti]
                                    .events
                                    .sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap());
                            } else if hit.is_some() {
                                self.selected = hit.map(|ei| (ti, ei));
                            }
                        }
                    }
                }
            });
    }
}

pub fn run() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1920.0, 1033.0]),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(
        "Alkali",
        options,
        Box::new(|cc| {
            let mut fonts = egui::FontDefinitions::default();
            egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
            cc.egui_ctx.set_fonts(fonts);
            let mut app = AlkaliApp::default();
            // Screenshot/demo hook: ALKALI_DEMO=prefs|event|context|render|about
            match std::env::var("ALKALI_DEMO").as_deref() {
                Ok("prefs") => app.show_prefs = true,
                Ok("event") => {
                    app.selected = Some((0, 0));
                    app.open_event_props(0, 0);
                }
                Ok("context") => {
                    app.ctx_menu = Some((CtxKind::Event, egui::pos2(700.0, 200.0), 0, 0))
                }
                Ok("render") => app.show_render_as = true,
                Ok("about") => app.show_about = true,
                Ok("chopper") => app.dock_tab = DockTab::Chopper,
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
        let mut notes: Vec<(f64, f64, u8, u8)> = track
            .step_notes
            .iter()
            .map(|n| (n.beat as f64, n.length as f64, n.pitch, n.velocity))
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
        for (beat, length, pitch, velocity) in notes {
            let start = (beat.max(0.0) * ppq as f64) as u32;
            let len_ticks = ((length.max(0.05) * ppq as f64) as u32).max(1);
            events.push((start, [0x90, pitch, velocity.clamp(1, 127)]));
            events.push((start + len_ticks, [0x80, pitch, 0]));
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
    fn fader_taper_range_and_default() {
        assert_eq!(fader_pos_to_volume(0.0), 0.0);
        assert!((20.0 * fader_pos_to_volume(1.0).log10() - 12.0).abs() < 0.01);
        let pos = volume_to_fader_pos(10f32.powf(-6.0 / 20.0));
        assert!((0.6..0.72).contains(&pos), "-6 dB pos {pos}");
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
        let pts = [(2.0, 0.2), (8.0, 1.0), (24.0, 1.0), (32.0, 0.3)];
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
    #[allow(dead_code)]
    fn env_at_smooth_midpoint_monotonic_and_degenerate_span() {
        let pts = [(0.0, 0.0), (10.0, 1.0)];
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
        let zero_span = [(5.0, 0.25), (5.0, 0.75)];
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
            "Audio, Loop, 8 beats at 120.0 BPM, root note 45"
        );
        let untagged = Wav {
            sample_rate: 44_100,
            channels: 2,
            samples: vec![0.0; 44_100],
            loop_meta: None,
        };
        assert_eq!(describe(&untagged), "Audio, no loop-metadata chunk, 0.50s");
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
        let mut app = AlkaliApp::default();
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
        track.auto_env = vec![(0.0, 0.2), (4.0, 0.8)];
        track.surround_env = vec![(0.0, -1.0), (8.0, 1.0)];
        app.tracks.push(track);

        let snapshot = app.snapshot();
        let mut restored = AlkaliApp::default();
        restored.restore(&snapshot);
        assert_eq!(restored.bpm, 110.0);
        assert_eq!(restored.key_shift, 2.0);
        assert_eq!(restored.tracks[0].loop_beats, 3.5);
        assert_eq!(restored.tracks[0].auto_env, vec![(0.0, 0.2), (4.0, 0.8)]);
        assert_eq!(
            restored.tracks[0].surround_env,
            vec![(0.0, -1.0), (8.0, 1.0)]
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

        let count = pack_project_zip(&zip_path, snapshot, &tracks).expect("pack zip");
        assert_eq!(count, 3);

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
            tempo_env: vec![(0.0, 1.0), (8.0, 1.25)],
            key_env: vec![(0.0, 0.0), (8.0, 2.0)],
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
        track.surround_env = vec![(0.0, -1.0), (4.0, 1.0)];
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
        let snap = app.snapshot();
        let mut restored = AlkaliApp::default();
        restored.restore(&snap);
        assert_eq!(
            restored
                .key_bindings
                .action_for(egui::Key::F9, egui::Modifiers::default()),
            Some("transport.play_stop")
        );
        assert_eq!(restored.snapshot(), snap);
        // Old projects without bindings load with defaults.
        restored.restore(r#"{"bpm":120.0,"key_shift":0.0,"tracks":[]}"#);
        assert_eq!(
            restored
                .key_bindings
                .action_for(egui::Key::Space, egui::Modifiers::default()),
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
        // Window toggles. Mixer and classic light theme are on by default.
        assert!(app.show_mixer && app.light_theme);
        app.run_key_action(&ctx, "window.mixer");
        assert!(!app.show_mixer);
        app.run_key_action(&ctx, "window.mixer");
        assert!(app.show_mixer);
        app.run_key_action(&ctx, "window.track_view");
        assert!(app.show_mixer && app.show_explorer);
    }
}
