//! Depth features: native dialogs, packed-project unpack, recent
//! projects/templates, autosave recovery, beatmapper editor, surround
//! XY keyframes, plug-in presets, recording/device settings UI, live
//! audition and MIDI clock/MTC chase. Kept separate from gui.rs core.

use super::*;
use serde::{Deserialize, Serialize};

/// Full-parity windows (plug-in chooser, soft synth, surround panner,
/// track properties, time-ruler formats, envelope clipboard, synthetic
/// playback). Declared here so no `gui.rs` change is needed to build or
/// test it; from `gui.rs` it is `gui_ext::gui_full_c::…`.
#[path = "gui_full_c.rs"]
#[allow(dead_code)] // window hooks are wired by the coordinator
pub(crate) mod gui_full_c;

pub(crate) fn is_explorer_media(path: &str) -> bool {
    let l = path.to_lowercase();
    is_video_path(path)
        || alkali_project::is_legacy_project_path(path)
        || [
            ".wav", ".aif", ".aiff", ".flac", ".mp3", ".ogg", ".opus", ".mid", ".midi",
        ]
        .iter()
        .any(|e| l.ends_with(e))
}

// ---------- persisted app settings (recent, devices, recording) ----------

#[derive(Clone, Serialize, Deserialize)]
pub struct DeviceSettings {
    #[serde(default)]
    pub output_device: String,
    #[serde(default)]
    pub input_device: String,
    #[serde(default = "default_sr")]
    pub sample_rate: u32,
    #[serde(default = "default_buffer")]
    pub buffer_frames: u32,
    /// Recording latency compensation, milliseconds (positive = shift earlier).
    #[serde(default)]
    pub latency_ms: f32,
}
fn default_sr() -> u32 {
    SR
}
fn default_buffer() -> u32 {
    512
}
impl Default for DeviceSettings {
    fn default() -> Self {
        Self {
            output_device: String::new(),
            input_device: String::new(),
            sample_rate: SR,
            buffer_frames: 512,
            latency_ms: 0.0,
        }
    }
}

/// Persisted resizable-region sizes (dock height, mixer / explorer
/// tree / track-header widths). Every field is serde-defaulted so
/// settings files written before these existed load with the
/// reference defaults.
#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct LayoutPrefs {
    #[serde(default = "default_dock_h")]
    pub dock_height: f32,
    #[serde(default = "default_mixer_w")]
    pub mixer_width: f32,
    #[serde(default = "default_tree_w")]
    pub explorer_tree_width: f32,
    #[serde(default = "default_header_w")]
    pub track_header_width: f32,
    #[serde(default = "default_piano_h")]
    pub piano_height: f32,
    #[serde(default = "default_piano_keys_w")]
    pub piano_keys_width: f32,
    #[serde(default = "default_piano_vel_h")]
    pub piano_velocity_height: f32,
}
fn default_dock_h() -> f32 {
    super::gui_layout::DOCK_DEFAULT_H
}
fn default_mixer_w() -> f32 {
    super::gui_layout::MIXER_DEFAULT_W
}
fn default_tree_w() -> f32 {
    super::gui_layout::EXPLORER_TREE_DEFAULT_W
}
fn default_header_w() -> f32 {
    super::gui_layout::HEADER_DEFAULT_W
}
fn default_piano_h() -> f32 {
    super::gui_layout::PIANO_DEFAULT_H
}
fn default_piano_keys_w() -> f32 {
    super::gui_layout::PIANO_KEYS_DEFAULT_W
}
fn default_piano_vel_h() -> f32 {
    super::gui_layout::PIANO_VELOCITY_DEFAULT_H
}
impl Default for LayoutPrefs {
    fn default() -> Self {
        Self {
            dock_height: default_dock_h(),
            mixer_width: default_mixer_w(),
            explorer_tree_width: default_tree_w(),
            track_header_width: default_header_w(),
            piano_height: default_piano_h(),
            piano_keys_width: default_piano_keys_w(),
            piano_velocity_height: default_piano_vel_h(),
        }
    }
}
impl LayoutPrefs {
    /// Clamp every field into its allowed range (window-independent
    /// bounds; per-frame code applies the window-relative caps).
    pub fn normalized(mut self) -> Self {
        // NaN survives f32::clamp; a hand-edited settings file
        // must not stick the layout at NaN forever.
        let d = Self::default();
        for (v, fallback) in [
            (&mut self.dock_height, d.dock_height),
            (&mut self.mixer_width, d.mixer_width),
            (&mut self.explorer_tree_width, d.explorer_tree_width),
            (&mut self.track_header_width, d.track_header_width),
            (&mut self.piano_height, d.piano_height),
            (&mut self.piano_keys_width, d.piano_keys_width),
            (&mut self.piano_velocity_height, d.piano_velocity_height),
        ] {
            if !v.is_finite() {
                *v = fallback;
            }
        }
        self.dock_height = super::gui_layout::clamp_dock_height(self.dock_height, f32::MAX);
        self.mixer_width = super::gui_layout::clamp_mixer_width(self.mixer_width, f32::MAX);
        self.explorer_tree_width =
            super::gui_layout::clamp_tree_width(self.explorer_tree_width, f32::MAX);
        self.track_header_width = super::gui_layout::clamp_header_width(self.track_header_width);
        self.piano_height = super::gui_layout::clamp_piano_height(self.piano_height);
        self.piano_keys_width = super::gui_layout::clamp_piano_keys_width(self.piano_keys_width);
        self.piano_velocity_height =
            super::gui_layout::clamp_piano_velocity_height(self.piano_velocity_height);
        self
    }
}

#[derive(Default, Serialize, Deserialize)]
struct SettingsFile {
    #[serde(default)]
    recent: Vec<String>,
    #[serde(default)]
    device: DeviceSettings,
    /// Full preferences (gui_dialogs::PrefsState). `None` in settings
    /// files written before preferences were embedded; load() then
    /// falls back to the standalone preferences file, then defaults.
    #[serde(default)]
    prefs: Option<super::gui_dialogs::PrefsState>,
    #[serde(default)]
    pub favorites: Vec<String>,
    #[serde(default)]
    pub key_bindings: Option<super::KeyBindings>,
    #[serde(default)]
    pub layout: LayoutPrefs,
}

/// An armed-track recording in flight (started by "Record now",
/// finished by [`AlkaliApp::poll_armed_record`] at its deadline).
/// Previously `record_armed` slept on the UI thread for the whole
/// take — a punch loop of 100k beats froze the app for hours and
/// `Duration::from_secs_f32` panicked on non-finite lengths.
pub struct PendingArmedRecord {
    recorder: alkali_engine::Recorder,
    deadline: std::time::Instant,
    beats: f32,
    start_beat: f32,
    armed: Vec<usize>,
    overdub: bool,
    latency_ms: f32,
}

pub struct ExtState {
    pub recent: Vec<String>,
    /// Recent-project cap from preferences (0 = list disabled).
    pub recent_limit: usize,
    pub device: DeviceSettings,
    /// Persisted preferences; the dialog edits a copy and writes back
    /// here on Apply (see AlkaliApp::apply_prefs_effects).
    pub prefs: super::gui_dialogs::PrefsState,
    pub favorites: Vec<String>,
    pub key_bindings: super::KeyBindings,
    /// Persisted splitter sizes; see [`LayoutPrefs`].
    pub layout: LayoutPrefs,
    pub show_beatmapper: bool,
    pub show_recording: bool,
    pub recovery_prompt: bool,
    recovery_checked: bool,
    pub record_beats: f32,
    pub punch_record: bool,
    pub overdub: bool,
    pub sync_chase: bool,
    pub sync_status: String,
    pub sync: SyncChase,
    pub preset_name: String,
    pub live_synth: std::sync::Arc<std::sync::Mutex<alkali_engine::LiveSynth>>,
    pub live_plugin: std::sync::Arc<std::sync::Mutex<Option<alkali_plugins::LivePluginInstrument>>>,
    /// Identity (path|id|state) of the loaded live plug-in, to reopen on change.
    pub live_plugin_key: String,
    /// Track whose instrument is auditioning (for note-off/CC routing).
    pub audition_track: Option<usize>,
    pub audition: Option<alkali_engine::StreamingPlayer>,
    pub monitor_player: Option<alkali_engine::StreamingPlayer>,
    /// Explorer/chopper/beat-map preview on its own output stream,
    /// independent of timeline playback (`AlkaliApp::player`):
    /// starting or stopping one never touches the other.
    pub preview_player: Option<alkali_engine::StreamingPlayer>,
    /// State for the gui_full_c windows (chooser/synth/surround/track
    /// properties/ruler format/envelope clipboard). Not persisted.
    pub full_c: gui_full_c::FullCState,
    pub pending_record: Option<PendingArmedRecord>,
}

impl ExtState {
    pub fn load() -> Self {
        let file = read_settings();
        // Preferences: embedded copy wins; otherwise the standalone
        // preferences file (older installs / hand edits); else defaults.
        let prefs = resolve_prefs(file.prefs);
        let recent_limit = prefs.effects().recent_limit.unwrap_or(0);
        Self {
            recent: file.recent,
            recent_limit,
            device: file.device,
            favorites: file.favorites,
            key_bindings: file.key_bindings.unwrap_or_default(),
            layout: file.layout.normalized(),
            prefs,
            show_beatmapper: false,
            show_recording: false,
            recovery_prompt: false,
            recovery_checked: false,
            record_beats: 8.0,
            punch_record: false,
            overdub: true,
            sync_chase: false,
            sync_status: String::new(),
            sync: SyncChase::new(),
            preset_name: String::new(),
            live_synth: std::sync::Arc::new(std::sync::Mutex::new(alkali_engine::LiveSynth::new(
                SR,
            ))),
            live_plugin: std::sync::Arc::new(std::sync::Mutex::new(None)),
            live_plugin_key: String::new(),
            audition_track: None,
            audition: None,
            monitor_player: None,
            preview_player: None,
            full_c: gui_full_c::FullCState::default(),
            pending_record: None,
        }
    }
    pub(crate) fn persist(&self) {
        let file = SettingsFile {
            recent: self.recent.clone(),
            device: self.device.clone(),
            favorites: self.favorites.clone(),
            key_bindings: Some(self.key_bindings.clone()),
            prefs: Some(self.prefs.clone()),
            layout: self.layout.normalized(),
        };
        if let Ok(s) = serde_json::to_string_pretty(&file) {
            let path = settings_path();
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                let _ = std::fs::create_dir_all(parent);
            }
            let tmp = path.with_extension("json.tmp");
            if std::fs::write(&tmp, s).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        }
    }
    pub fn note_recent(&mut self, path: &str) {
        if self.recent_limit == 0 {
            return;
        }
        self.recent.retain(|p| p != path);
        self.recent.insert(0, path.to_string());
        self.recent.truncate(self.recent_limit);
        self.persist();
    }
}

fn settings_path() -> std::path::PathBuf {
    std::env::var_os("HOME")
        .map(|h| std::path::PathBuf::from(h).join(".config/alkali/settings.json"))
        .unwrap_or_else(|| std::path::PathBuf::from("alkali-settings.json"))
}

fn read_settings() -> SettingsFile {
    std::fs::read_to_string(settings_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn resolve_prefs(
    embedded: Option<super::gui_dialogs::PrefsState>,
) -> super::gui_dialogs::PrefsState {
    let mut prefs = embedded.unwrap_or_else(|| {
        super::gui_dialogs::PrefsState::load_from_path(
            &super::gui_dialogs::PrefsState::default_prefs_path(),
        )
        .unwrap_or_default()
    });
    prefs.normalize();
    prefs
}

/// Preferences as persisted, for non-GUI paths (CLI/MCP) that need
/// a setting without constructing the full GUI state.
pub(crate) fn load_prefs() -> super::gui_dialogs::PrefsState {
    resolve_prefs(read_settings().prefs)
}

fn templates_dir() -> std::path::PathBuf {
    std::env::var_os("HOME")
        .map(|h| std::path::PathBuf::from(h).join(".config/alkali/templates"))
        .unwrap_or_else(|| std::path::PathBuf::from("alkali-templates"))
}

// ---------- base64 (plug-in state) ----------

#[allow(dead_code)] // used when host exposes state bytes
pub(crate) fn b64_encode(data: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

pub(crate) fn b64_decode(s: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some((c - b'A') as u32),
            b'a'..=b'z' => Some((c - b'a' + 26) as u32),
            b'0'..=b'9' => Some((c - b'0' + 52) as u32),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    if s.len() > 24 * 1024 * 1024 {
        return None; // plug-in state blob cap (~18 MB decoded)
    }
    let bytes: Vec<u8> = s.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    // Padding only as the final 1-2 chars ("====" / "A=AA" are
    // not valid encodings and previously decoded to junk bytes).
    let pad_total = bytes.iter().filter(|&&c| c == b'=').count();
    if pad_total > 2 || bytes[..bytes.len().saturating_sub(pad_total)].contains(&b'=') {
        return None;
    }
    let mut out = Vec::new();
    for chunk in bytes.chunks(4) {
        let pad = chunk.iter().filter(|&&c| c == b'=').count();
        let mut n = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            if c != b'=' {
                n |= val(c)? << (18 - 6 * i);
            }
        }
        out.push((n >> 16) as u8);
        if pad < 2 {
            out.push((n >> 8) as u8);
        }
        if pad < 1 {
            out.push(n as u8);
        }
    }
    Some(out)
}

// ---------- packed project unpack ----------

/// Extract a packed project zip into `dest`, load its project.json and
/// rewrite track media paths to the extracted files. Returns project JSON.
pub(crate) fn unpack_project_zip(
    zip_path: &std::path::Path,
    dest: &std::path::Path,
) -> Result<String, String> {
    let file = std::fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    // Zip-bomb guards: entry count, per-entry and total size.
    const MAX_ENTRIES: usize = 4096;
    const MAX_ENTRY_BYTES: u64 = 512 * 1024 * 1024;
    const MAX_TOTAL_BYTES: u64 = 1024 * 1024 * 1024;
    if archive.len() > MAX_ENTRIES {
        return Err(format!("zip has too many entries ({})", archive.len()));
    }
    let mut total_bytes: u64 = 0;
    let mut project_json = None;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let Some(name) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            continue; // skip path-traversal entries
        };
        let out_path = dest.join(&name);
        if entry.is_dir() {
            std::fs::create_dir_all(&out_path).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        if entry.size() > MAX_ENTRY_BYTES {
            return Err(format!("zip entry {} is too large", entry.name()));
        }
        total_bytes = total_bytes.saturating_add(entry.size());
        if total_bytes > MAX_TOTAL_BYTES {
            return Err("zip expands to more than 1 GiB".into());
        }
        // Stream with a hard cap: the declared size can lie.
        let mut bytes = Vec::new();
        use std::io::Read as _;
        std::io::Read::take(&mut entry, MAX_ENTRY_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_ENTRY_BYTES {
            return Err("zip entry expands beyond the size cap".into());
        }
        std::fs::write(&out_path, &bytes).map_err(|e| e.to_string())?;
        if name.file_name().is_some_and(|n| n == "project.json") {
            project_json = Some(String::from_utf8_lossy(&bytes).into_owned());
        }
    }
    let json = project_json.ok_or("zip contains no project.json")?;
    rewrite_media_paths(&json, dest)
}

/// Point each track's source at `dest/media/<basename>` when that file
/// exists there; leaves built-in loop names and missing media untouched.
pub(crate) fn rewrite_media_paths(json: &str, dest: &std::path::Path) -> Result<String, String> {
    let mut value: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    if let Some(tracks) = value.get_mut("tracks").and_then(|t| t.as_array_mut()) {
        for track in tracks {
            for key in ["source", "soundfont"] {
                if let Some(src) = track.get(key).and_then(|s| s.as_str()).map(str::to_string) {
                    if let Some(base) = std::path::Path::new(&src).file_name() {
                        let candidate = dest.join("media").join(base);
                        if candidate.exists() {
                            track[key] =
                                serde_json::Value::String(candidate.to_string_lossy().into_owned());
                        }
                    }
                }
            }
        }
    }
    serde_json::to_string(&value).map_err(|e| e.to_string())
}

// ---------- MIDI clock / MTC sync chase (pure state machine) ----------

/// Transport actions decoded from external MIDI sync bytes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SyncAction {
    /// 0xFA: start from beat 0 (or SPP position if just received).
    Start,
    /// 0xFB: resume from current position.
    Continue,
    /// 0xFC: stop.
    Stop,
    /// Song Position Pointer / MTC while stopped: move cursor.
    SetBeat(f32),
    /// Clock/MTC position drifted from ours while playing: jump.
    ChaseBeat(f32),
}

/// Pure decoder for MIDI clock (24 ppqn), transport (FA/FB/FC),
/// Song Position Pointer (F2, 16th-note units) and MTC quarter
/// frames (F1, 25 fps assumed). Feed raw system bytes plus our
/// current beat/playing state; get transport actions back.
#[derive(Clone, Debug, Default)]
pub(crate) struct SyncChase {
    clock_ticks: u32,
    /// Beat position corresponding to clock_ticks = 0 anchor.
    anchor_beat: f32,
    running: bool,
    spp_pending: Option<u8>,
    mtc_pieces: [u8; 8],
    mtc_seen: [bool; 8],
    pending_mtc: Option<u8>,
    /// Drift (beats) tolerated before a chase jump is emitted.
    pub drift_threshold: f32,
}

impl SyncChase {
    pub(crate) fn new() -> Self {
        Self {
            drift_threshold: 0.5,
            ..Self::default()
        }
    }

    fn clock_beat(&self) -> f32 {
        self.anchor_beat + self.clock_ticks as f32 / 24.0
    }

    pub(crate) fn feed(
        &mut self,
        bytes: &[u8],
        playing: bool,
        our_beat: f32,
        bpm: f64,
    ) -> Vec<SyncAction> {
        if !(self.drift_threshold > 0.0 && self.drift_threshold.is_finite()) {
            self.drift_threshold = 0.5;
        }
        let our_beat = if our_beat.is_finite() { our_beat } else { 0.0 };
        let bpm = if bpm.is_finite() && bpm > 0.0 {
            bpm.clamp(20.0, 400.0)
        } else {
            120.0
        };
        let mut actions = Vec::new();
        for &b in bytes {
            if self.spp_pending == Some(0xFF) && b < 0x80 {
                self.spp_pending = Some(b);
                continue;
            }
            if let Some(lsb) = self.spp_pending.take() {
                if b < 0x80 {
                    // SPP value in 16th notes; 4 per beat.
                    let value = (lsb as u32) | ((b as u32) << 7);
                    let beat = value as f32 / 4.0;
                    self.anchor_beat = beat;
                    self.clock_ticks = 0;
                    actions.push(if playing {
                        SyncAction::ChaseBeat(beat)
                    } else {
                        SyncAction::SetBeat(beat)
                    });
                    continue;
                }
                // Malformed: fall through and process b as status.
            }
            match b {
                0xFA => {
                    self.clock_ticks = 0;
                    self.anchor_beat = 0.0;
                    self.running = true;
                    actions.push(SyncAction::Start);
                }
                0xFB => {
                    self.running = true;
                    actions.push(SyncAction::Continue);
                }
                0xFC => {
                    self.running = false;
                    actions.push(SyncAction::Stop);
                }
                0xF2 => {
                    self.spp_pending = Some(0xFF); // sentinel: awaiting lsb
                }
                0xF8 => {
                    if self.running || playing {
                        self.clock_ticks = self.clock_ticks.saturating_add(1);
                        if playing {
                            let theirs = self.clock_beat();
                            if (theirs - our_beat).abs() > self.drift_threshold {
                                actions.push(SyncAction::ChaseBeat(theirs));
                                // Re-anchor so we don't spam jumps.
                                self.anchor_beat = theirs;
                                self.clock_ticks = 0;
                            }
                        }
                    }
                }
                0xF1 => {
                    self.pending_mtc = Some(1);
                }
                _ if b < 0x80 && self.pending_mtc.is_some() => {
                    self.pending_mtc = None;
                    let piece = ((b >> 4) & 0x07) as usize;
                    self.mtc_pieces[piece] = b & 0x0F;
                    self.mtc_seen[piece] = true;
                    if piece == 7 && self.mtc_seen.iter().all(|s| *s) {
                        self.mtc_seen = [false; 8];
                        let p = self.mtc_pieces;
                        let frames = p[0] | (p[1] << 4);
                        let secs = p[2] | (p[3] << 4);
                        let mins = p[4] | (p[5] << 4);
                        let hours = p[6] | ((p[7] & 0x01) << 4);
                        let total = hours as f64 * 3600.0
                            + mins as f64 * 60.0
                            + secs as f64
                            + frames as f64 / 25.0;
                        let beat = (total * bpm / 60.0) as f32;
                        if playing {
                            if (beat - our_beat).abs() > self.drift_threshold {
                                actions.push(SyncAction::ChaseBeat(beat));
                            }
                        } else {
                            actions.push(SyncAction::SetBeat(beat));
                        }
                    }
                }
                _ => {}
            }
        }
        actions
    }
}

impl AlkaliApp {
    // ----- File menu / dialogs -----
    pub(crate) fn file_menu_ext(&mut self, ui: &mut egui::Ui) {
        if ui.button("Open project...").clicked() {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("Alkali project", &["json"])
                .add_filter("ACID project (.acd, .acd.bak)", &["acd", "bak"])
                .pick_file()
            {
                self.open_project_path(path.to_string_lossy().into_owned());
            }
            ui.close();
        }
        if ui.button("Save project as...").clicked() {
            self.save_as_dialog();
            ui.close();
        }
        if ui.button("Pack project (.zip)...").clicked() {
            self.pack_project_dialog();
            ui.close();
        }
        if ui.button("Import audio...").clicked() {
            self.import_audio_dialog();
            ui.close();
        }
        if ui.button("Export mix WAV as...").clicked() {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("WAV audio", &["wav"])
                .set_file_name("alkali-render.wav")
                .save_file()
            {
                let mix = self.render_mix();
                let wav = Wav {
                    sample_rate: SR,
                    channels: 2,
                    samples: mix,
                    loop_meta: None,
                };
                match std::fs::write(&path, write_wav(&wav)) {
                    Ok(()) => self.status = format!("Exported {}", path.display()),
                    Err(e) => self.status = format!("Export failed: {e}"),
                }
            }
            ui.close();
        }
        if ui.button("Open packed project (.zip)...").clicked() {
            self.open_packed_dialog();
            ui.close();
        }
        ui.separator();
        ui.label("Recent projects");
        let recent = self.ext.recent.clone();
        if recent.is_empty() {
            ui.label("(none yet)");
        }
        for path in recent {
            if ui.button(&path).clicked() {
                self.open_project_path(path);
                ui.close();
            }
        }
        ui.separator();
        if ui.button("Save as template...").clicked() {
            let dir = templates_dir();
            let _ = std::fs::create_dir_all(&dir);
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("Alkali template", &["json"])
                .set_directory(&dir)
                .set_file_name("template.json")
                .save_file()
            {
                match std::fs::write(&path, self.snapshot()) {
                    Ok(()) => self.status = format!("Template saved: {}", path.display()),
                    Err(e) => self.status = format!("Template save failed: {e}"),
                }
            }
            ui.close();
        }
        ui.label("New from template");
        let mut templates: Vec<std::path::PathBuf> = std::fs::read_dir(templates_dir())
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.path())
                    .filter(|p| p.extension().is_some_and(|e| e == "json"))
                    .collect()
            })
            .unwrap_or_default();
        templates.sort();
        if templates.is_empty() {
            ui.label("(no templates saved)");
        }
        for path in templates {
            let name = path
                .file_stem()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if ui.button(name).clicked() {
                if let Ok(s) = std::fs::read_to_string(&path) {
                    self.request_action(super::PendingAction::Replace {
                        json: s,
                        path: String::new(),
                        status: format!("New project from template {}", path.display()),
                    });
                }
                ui.close();
            }
        }
    }

    pub(crate) fn import_audio_dialog(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter(
                "Audio",
                &[
                    "wav", "aif", "aiff", "flac", "mp3", "ogg", "opus", "mid", "midi",
                ],
            )
            .pick_file()
        else {
            return;
        };
        let path_str = path.to_string_lossy().into_owned();
        match load_source(&path_str) {
            Some(wav) => {
                self.push_undo();
                let name = path
                    .file_stem()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "Imported".into());
                let beats = wav
                    .loop_meta
                    .as_ref()
                    .map(|m| m.meta.beats as f32)
                    .unwrap_or(LOOP_BEATS);
                let mut track = blank_track(&name, "loop", [220, 170, 80]);
                track.source = path_str.clone();
                track.loop_beats = beats;
                track.events = vec![Event::new(0.0, beats)];
                self.tracks.push(track);
                self.current_track = self.tracks.len() - 1;
                self.explorer_selected = Some(path_str);
                self.status = format!("Imported {name} ({})", describe(&wav));
            }
            None => self.status = format!("Could not decode {}", path.display()),
        }
    }

    pub(crate) fn open_packed_dialog(&mut self) {
        let Some(zip_path) = rfd::FileDialog::new()
            .add_filter("Packed project", &["zip"])
            .pick_file()
        else {
            return;
        };
        let stem = zip_path
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "unpacked".into());
        let dest = zip_path
            .parent()
            .map(|p| p.join(format!("{stem}-unpacked")))
            .unwrap_or_else(|| std::path::PathBuf::from(format!("{stem}-unpacked")));
        if dest.exists() && std::fs::read_dir(&dest).is_ok_and(|mut d| d.next().is_some()) {
            // Never silently overwrite an earlier extraction: pick a
            // fresh numbered folder instead and say so.
            let mut n = 2;
            let mut alt = dest.clone();
            while alt.exists() {
                alt = zip_path
                    .parent()
                    .map(|p| p.join(format!("{stem}-unpacked-{n}")))
                    .unwrap_or_else(|| std::path::PathBuf::from(format!("{stem}-unpacked-{n}")));
                n += 1;
            }
            self.status = format!(
                "{} already exists; unpacking to {} instead",
                dest.display(),
                alt.display()
            );
            return self.unpack_to(&zip_path, &alt);
        }
        self.unpack_to(&zip_path, &dest);
    }

    fn unpack_to(&mut self, zip_path: &std::path::Path, dest: &std::path::Path) {
        match unpack_project_zip(zip_path, dest) {
            Ok(json) => {
                let path = dest.join("project.json").to_string_lossy().into_owned();
                self.request_action(super::PendingAction::Replace {
                    json,
                    path,
                    status: format!("Unpacked to {} (media paths rewritten)", dest.display()),
                });
            }
            Err(e) => {
                self.status = format!("Unpack failed: {e}");
                self.error_dialog = Some(format!("Unpack failed: {e}"));
            }
        }
    }

    // ----- Tools menu / windows -----
    pub(crate) fn tools_menu_ext(&mut self, ui: &mut egui::Ui) {
        if ui.button("Beat Map Wizard...").clicked() {
            let ti = self.current_track;
            self.open_beat_map_wizard_track(ti);
            ui.close();
        }
        if ui.button("Plug-In Chooser...").clicked() {
            self.show_plugin_chooser = true;
            ui.close();
        }
        ui.toggle_value(&mut self.ext.show_recording, "Recording");
        ui.toggle_value(&mut self.ext.sync_chase, "Chase MIDI clock/MTC input");
        if !self.ext.sync_status.is_empty() {
            ui.label(&self.ext.sync_status);
        }
    }

    pub(crate) fn ext_windows(&mut self, ctx: &egui::Context) {
        self.poll_armed_record(ctx);
        // Autosave recovery check once at startup.
        if !self.ext.recovery_checked {
            self.ext.recovery_checked = true;
            let autosave = std::path::Path::new("alkali-autosave.json");
            let project = std::path::Path::new(if self.project_path.is_empty() {
                "alkali-project.json"
            } else {
                &self.project_path
            });
            let newer = match (
                std::fs::metadata(autosave).and_then(|m| m.modified()),
                std::fs::metadata(project).and_then(|m| m.modified()),
            ) {
                (Ok(a), Ok(p)) => a > p,
                (Ok(_), Err(_)) => true,
                _ => false,
            };
            self.ext.recovery_prompt = newer;
        }
        if self.ext.recovery_prompt {
            let mut open = true;
            gui_dialogs::DialogWindow::new("Recover autosave?")
                .open(&mut open)
                .resizable(false)
                .modal(true)
                .default_width(360.0)
                .help(false)
                .show(ctx, |ui| {
                    ui.label("An autosave newer than the project file was found.");
                    ui.horizontal(|ui| {
                        if gui_dialogs::dialog_button(ui, "Restore autosave").clicked() {
                            if let Ok(s) = std::fs::read_to_string("alkali-autosave.json") {
                                self.request_action(super::PendingAction::Replace {
                                    json: s,
                                    path: String::new(),
                                    status: "Recovered autosave (unsaved)".into(),
                                });
                            }
                            self.ext.recovery_prompt = false;
                        }
                        if gui_dialogs::dialog_button(ui, "Discard").clicked() {
                            let _ = std::fs::remove_file("alkali-autosave.json");
                            self.ext.recovery_prompt = false;
                        }
                    });
                });
            if !open {
                self.ext.recovery_prompt = false;
            }
        }
        if self.ext.show_beatmapper {
            // Legacy flag: open the real wizard for the current track.
            self.ext.show_beatmapper = false;
            if self.beat_map_wizard.is_none() {
                let ti = self.current_track;
                self.open_beat_map_wizard_track(ti);
            }
        }
        if self.ext.show_recording {
            let mut open = true;
            gui_dialogs::DialogWindow::new("Recording")
                .id("recording-ext-window")
                .open(&mut open)
                .default_pos([520.0, 160.0])
                .default_size([460.0, 360.0])
                .min_size([380.0, 300.0])
                .resizable(true)
                .help(false)
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| self.recording_ui(ui));
                });
            if !open {
                self.ext.show_recording = false;
            }
        }
    }

    pub(crate) fn plugin_state_ui(&mut self, ui: &mut egui::Ui) {
        ui.separator();
        ui.label("Plug-in state / presets");
        let Some(track) = self.tracks.get_mut(self.current_track) else {
            return;
        };
        ui.label(format!(
            "{} parameter values, state {}",
            track.param_values.len(),
            if track.plugin_state_b64.is_empty() {
                "not captured"
            } else {
                "captured (base64 in project)"
            }
        ));
        ui.horizontal(|ui| {
            ui.text_edit_singleline(&mut self.ext.preset_name);
            if ui.button("Capture state now").clicked() {
                match capture_plugin_state(track) {
                    Ok(Some(state)) => {
                        track.plugin_state_b64 = state;
                        self.status = "Plug-in state captured".into();
                    }
                    Ok(None) => {
                        self.status = "No state captured (no plug-in, or host exposes none)".into()
                    }
                    Err(e) => self.status = format!("State capture failed: {e}"),
                }
            }
            if ui.button("Save preset").clicked() {
                if let Ok(Some(state)) = capture_plugin_state(track) {
                    track.plugin_state_b64 = state;
                }
                let name = if self.ext.preset_name.is_empty() {
                    "preset".to_string()
                } else {
                    self.ext.preset_name.clone()
                };
                let preset = serde_json::json!({
                    "plugin_path": track.plugin_path,
                    "plugin_id": track.plugin_id,
                    "param_values": track.param_values,
                    "state_b64": track.plugin_state_b64,
                });
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Alkali preset", &["json"])
                    .set_file_name(format!("{name}.json"))
                    .save_file()
                {
                    match std::fs::write(&path, preset.to_string()) {
                        Ok(()) => self.status = format!("Preset saved: {}", path.display()),
                        Err(e) => self.status = format!("Preset save failed: {e}"),
                    }
                }
            }
            if ui.button("Load preset...").clicked() {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Alkali preset", &["json"])
                    .pick_file()
                {
                    match std::fs::read_to_string(&path)
                        .ok()
                        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                    {
                        Some(v) => {
                            if let Some(p) = v.get("plugin_path").and_then(|x| x.as_str()) {
                                track.plugin_path = p.to_string();
                            }
                            if let Some(p) = v.get("plugin_id").and_then(|x| x.as_str()) {
                                track.plugin_id = p.to_string();
                            }
                            if let Some(p) = v.get("param_values") {
                                if let Ok(vals) =
                                    serde_json::from_value::<Vec<(u32, f64)>>(p.clone())
                                {
                                    track.param_values = vals;
                                }
                            }
                            if let Some(s) = v.get("state_b64").and_then(|x| x.as_str()) {
                                if s.is_empty() || b64_decode(s).is_some() {
                                    track.plugin_state_b64 = s.to_string();
                                }
                            }
                            self.status = format!("Preset loaded: {}", path.display());
                        }
                        None => self.status = "Preset load failed".into(),
                    }
                }
            }
        });
        ui.label("State is captured on project/preset save and restored on playback/render; parameter values always save too.");
    }

    // ----- Device settings -----
    // Superseded by Project Properties > Audio > More (gui_dialogs);
    // kept as the device-settings reference implementation.
    #[allow(dead_code)]
    pub(crate) fn device_settings_ui(&mut self, ui: &mut egui::Ui) {
        let (ins, outs) = audio_device_names();
        ui.horizontal(|ui| {
            ui.label("Output");
            egui::ComboBox::from_id_salt("out-device")
                .selected_text(if self.ext.device.output_device.is_empty() {
                    "System default".to_string()
                } else {
                    self.ext.device.output_device.clone()
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut self.ext.device.output_device,
                        String::new(),
                        "System default",
                    );
                    for name in &outs {
                        ui.selectable_value(&mut self.ext.device.output_device, name.clone(), name);
                    }
                });
        });
        ui.horizontal(|ui| {
            ui.label("Input");
            egui::ComboBox::from_id_salt("in-device")
                .selected_text(if self.ext.device.input_device.is_empty() {
                    "System default".to_string()
                } else {
                    self.ext.device.input_device.clone()
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut self.ext.device.input_device,
                        String::new(),
                        "System default",
                    );
                    for name in &ins {
                        ui.selectable_value(&mut self.ext.device.input_device, name.clone(), name);
                    }
                });
        });
        ui.horizontal(|ui| {
            ui.label("Sample rate");
            for rate in [44_100u32, 48_000, 88_200, 96_000] {
                ui.selectable_value(&mut self.ext.device.sample_rate, rate, format!("{rate}"));
            }
        });
        ui.horizontal(|ui| {
            ui.label("Buffer (frames)");
            for buf in [64u32, 128, 256, 512, 1024, 2048] {
                ui.selectable_value(&mut self.ext.device.buffer_frames, buf, format!("{buf}"));
            }
        });
        ui.add(
            egui::Slider::new(&mut self.ext.device.latency_ms, -100.0..=100.0)
                .text("Record latency offset (ms)"),
        );
        if ui.button("Save device settings").clicked() {
            // Keep the embedded preferences in step, or they would
            // override the device settings at next startup.
            let none = super::gui_dialogs::NO_DEVICE.to_string();
            self.ext.prefs.playback_device = if self.ext.device.output_device.is_empty() {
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
        ui.label("Project audio is rendered at 44.1 kHz; device rate is honoured by resampling on playback.");
    }

    // ----- Recording -----
    fn recording_ui(&mut self, ui: &mut egui::Ui) {
        ui.label(format!(
            "Input: {}",
            if self.ext.device.input_device.is_empty() {
                "system default"
            } else {
                &self.ext.device.input_device
            }
        ));
        ui.add(
            egui::Slider::new(&mut self.ext.record_beats, 1.0..=64.0).text("Record length (beats)"),
        );
        ui.toggle_value(&mut self.ext.punch_record, "Punch record (loop region)");
        ui.toggle_value(&mut self.ext.overdub, "Overdub (keep existing events)");
        ui.add(
            egui::Slider::new(&mut self.ext.device.latency_ms, -100.0..=100.0)
                .text("Latency offset (ms)"),
        );
        ui.separator();
        ui.label("Arm / monitor per track:");
        for (i, track) in self.tracks.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.label(format!("{}. {}", i + 1, track.name));
                ui.toggle_value(&mut track.audio_armed, "Arm");
                ui.toggle_value(&mut track.monitor, "Monitor");
                if !track.takes.is_empty() {
                    ui.label(format!("{} takes", track.takes.len()));
                }
            });
        }
        let recording = self.ext.pending_record.is_some();
        if ui.button("Record now").clicked() {
            // record_armed no-ops with a status while a take is
            // already recording (rapid-click safe).
            self.record_armed();
        }
        if recording {
            ui.label("Recording... (UI stays live; take lands at the deadline)");
        }
        ui.label("Takes are kept as files on the armed track; latest take is placed at the cursor/punch-in.");
    }

    fn record_armed(&mut self) {
        if self.ext.pending_record.is_some() {
            self.status = "Record: a take is already recording".into();
            return;
        }
        let beats = if self.ext.punch_record {
            (self.loop_region.1 - self.loop_region.0).max(1.0)
        } else {
            self.ext.record_beats
        };
        let start_beat = if self.ext.punch_record {
            self.loop_region.0
        } else {
            self.cursor_beat
        };
        if !beats.is_finite() || beats <= 0.0 || !start_beat.is_finite() {
            self.status = "Record: invalid record length/position".into();
            return;
        }
        let seconds = beats_duration_seconds(beats as f64, self.bpm);
        if !seconds.is_finite() || seconds <= 0.0 || seconds > 3600.0 {
            self.status =
                format!("Record: {beats:.0} beats is {seconds:.0}s; capped at 3600s per take");
            return;
        }
        let mut recorder = alkali_engine::Recorder::new(self.ext.device.to_engine());
        recorder.set_armed(true);
        let monitor = self.tracks.iter().any(|t| t.monitor);
        recorder.set_monitor(monitor);
        if monitor {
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
        // No device / busy device: report and stay usable, with no
        // stuck monitor stream or pending state.
        if let Err(e) = recorder.start() {
            self.ext.monitor_player = None;
            self.status = format!("Record: {e}");
            return;
        }
        let armed: Vec<usize> = self
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| t.audio_armed)
            .map(|(i, _)| i)
            .collect();
        self.ext.pending_record = Some(PendingArmedRecord {
            recorder,
            deadline: std::time::Instant::now()
                + std::time::Duration::try_from_secs_f32(seconds)
                    .unwrap_or(std::time::Duration::from_secs(1)),
            beats,
            start_beat: start_beat.max(0.0),
            armed,
            overdub: self.ext.overdub,
            latency_ms: if self.ext.device.latency_ms.is_finite() {
                self.ext.device.latency_ms.clamp(-1000.0, 1000.0)
            } else {
                0.0
            },
        });
        self.status = format!("Recording {beats:.0} beats...");
    }

    /// Finish an armed take whose deadline passed (called every
    /// frame from `ext_windows`, so closing the Recording window
    /// does not strand the recorder).
    pub(crate) fn poll_armed_record(&mut self, ctx: &egui::Context) {
        let Some(pending) = &self.ext.pending_record else {
            return;
        };
        if std::time::Instant::now() < pending.deadline {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
            return;
        }
        let Some(mut pending) = self.ext.pending_record.take() else {
            return;
        };
        self.ext.monitor_player = None;
        pending.recorder.stop();
        let sr = pending.recorder.sample_rate.max(1);
        let mut samples = pending.recorder.captured();
        let beats = pending.beats;
        let start_beat = pending.start_beat;
        // Latency compensation: drop/pad leading frames.
        let offset_frames = (pending.latency_ms as f64 * sr as f64 / 1000.0) as isize;
        if offset_frames > 0 {
            let drop = (offset_frames as usize * 2).min(samples.len());
            samples.drain(..drop);
        } else if offset_frames < 0 {
            let pad = (-offset_frames) as usize * 2;
            let mut padded = vec![0.0f32; pad];
            padded.extend(samples);
            samples = padded;
        }
        // Never overwrite an earlier take file that the current
        // project does not know about (fresh project, same folder).
        let mut take_no = self.tracks.iter().map(|t| t.takes.len()).max().unwrap_or(0) + 1;
        let path = loop {
            let candidate = format!("alkali-take-{take_no}.wav");
            if !std::path::Path::new(&candidate).exists() || take_no > 9999 {
                break candidate;
            }
            take_no += 1;
        };
        let wav = Wav {
            sample_rate: sr,
            channels: 2,
            samples,
            loop_meta: None,
        };
        if let Err(e) = std::fs::write(&path, write_wav(&wav)) {
            self.status = format!("Record write failed: {e}");
            return;
        }
        self.push_undo();
        // Armed indices were snapshotted at start; tracks may have
        // been deleted during the take.
        let armed: Vec<usize> = pending
            .armed
            .into_iter()
            .filter(|&ti| ti < self.tracks.len())
            .collect();
        if armed.is_empty() {
            let mut track = blank_track("Recorded", "oneshot", [220, 90, 90]);
            track.source = path.clone();
            track.events = vec![Event::new(start_beat, beats)];
            track.takes.push(path.clone());
            self.tracks.push(track);
            self.current_track = self.tracks.len() - 1;
        } else {
            for ti in armed {
                let track = &mut self.tracks[ti];
                track.takes.push(path.clone());
                track.source = path.clone();
                if pending.overdub {
                    track.events.push(Event::new(start_beat, beats));
                } else {
                    track.events.retain(|e| {
                        e.start + e.length <= start_beat || e.start >= start_beat + beats
                    });
                    track.events.push(Event::new(start_beat, beats));
                }
            }
        }
        self.status = format!(
            "Recorded {path} ({beats:.0} beats at {sr} Hz, latency {:+.0} ms)",
            pending.latency_ms
        );
    }

    // ----- Live audition (stopped) -----
    /// Ensure the audition output stream is running; it mixes the
    /// built-in synth and the live plug-in instrument.
    fn ensure_audition_player(&mut self) {
        use alkali_engine::LiveInstrument;
        if self.ext.audition.is_some() {
            return;
        }
        let synth = self.ext.live_synth.clone();
        let plugin = self.ext.live_plugin.clone();
        let settings = self.ext.device.to_engine();
        match alkali_engine::StreamingPlayer::start_with_settings(
            &settings,
            self.ring_frames(),
            move |rate| {
                if let Ok(mut s) = synth.lock() {
                    s.set_sample_rate(rate);
                }
                let mut scratch: Vec<f32> = Vec::new();
                move |out: &mut [f32]| {
                    for s in out.iter_mut() {
                        *s = 0.0;
                    }
                    if let Ok(mut s) = synth.lock() {
                        s.process_block(out);
                    }
                    if let Ok(mut slot) = plugin.lock() {
                        if let Some(inst) = slot.as_mut() {
                            scratch.clear();
                            scratch.resize(out.len(), 0.0);
                            if inst.process_block(&mut scratch).is_ok() {
                                for (o, s) in out.iter_mut().zip(scratch.iter()) {
                                    *o += *s;
                                }
                            }
                        }
                    }
                }
            },
        ) {
            Ok(p) => self.ext.audition = Some(p),
            Err(e) => self.status = format!("Audition unavailable: {e}"),
        }
    }

    /// Load (or reuse) the live instrument for a MIDI track with a
    /// .vst3/.clap plug-in. Returns true when notes should go to it.
    fn ensure_live_plugin(&mut self, track_idx: usize) -> bool {
        let Some(track) = self.tracks.get(track_idx) else {
            return false;
        };
        let lower = track.plugin_path.to_lowercase();
        if track.kind != "midi" || !(lower.ends_with(".vst3") || lower.ends_with(".clap")) {
            return false;
        }
        let key = format!(
            "{}|{}|{}",
            track.plugin_path, track.plugin_id, track.plugin_state_b64
        );
        if key == self.ext.live_plugin_key
            && self
                .ext
                .live_plugin
                .lock()
                .map(|s| s.is_some())
                .unwrap_or(false)
        {
            return true;
        }
        let rate = self.ext.device.sample_rate.max(8_000);
        match open_track_plugin(track, rate) {
            Ok(instance) => {
                if let Ok(mut slot) = self.ext.live_plugin.lock() {
                    *slot = Some(alkali_plugins::LivePluginInstrument::new(instance));
                }
                self.ext.live_plugin_key = key;
                true
            }
            Err(e) => {
                self.status = format!("Live instrument unavailable ({e}); using synth");
                self.ext.live_plugin_key = key; // don't retry every note
                false
            }
        }
    }

    pub(crate) fn audition_note(&mut self, track_idx: usize, pitch: u8, velocity: u8) {
        use alkali_engine::LiveInstrument;
        self.ext.audition_track = Some(track_idx);
        if self.ensure_live_plugin(track_idx) {
            if let Ok(mut slot) = self.ext.live_plugin.lock() {
                if let Some(inst) = slot.as_mut() {
                    inst.note_on(pitch, velocity);
                }
            }
        } else if let Ok(mut synth) = self.ext.live_synth.lock() {
            synth.note_on(pitch, velocity);
        }
        self.ensure_audition_player();
    }

    pub(crate) fn audition_note_off(&mut self, pitch: u8) {
        use alkali_engine::LiveInstrument;
        if let Ok(mut slot) = self.ext.live_plugin.lock() {
            if let Some(inst) = slot.as_mut() {
                inst.note_off(pitch);
            }
        }
        if let Ok(mut synth) = self.ext.live_synth.lock() {
            synth.note_off(pitch);
        }
    }

    pub(crate) fn audition_cc(&mut self, controller: u8, value: u8) {
        use alkali_engine::LiveInstrument;
        if let Ok(mut slot) = self.ext.live_plugin.lock() {
            if let Some(inst) = slot.as_mut() {
                inst.cc(controller, value);
            }
        }
        if let Ok(mut synth) = self.ext.live_synth.lock() {
            synth.control_change(controller, value);
        }
    }

    pub(crate) fn audition_bend(&mut self, value: u16) {
        use alkali_engine::LiveInstrument;
        if let Ok(mut slot) = self.ext.live_plugin.lock() {
            if let Some(inst) = slot.as_mut() {
                inst.pitch_bend(value as i16 - 8192);
            }
        }
        if let Ok(mut synth) = self.ext.live_synth.lock() {
            synth.pitch_bend(value as i16 - 8192);
        }
    }

    /// Chase external clock/MTC bytes from the MIDI listener's raw
    /// system-byte queue.
    pub(crate) fn chase_sync_bytes(&mut self, bytes: &[u8]) {
        let playing = self.player.is_some();
        let our_beat = self.playhead_beat();
        let actions = self.ext.sync.feed(bytes, playing, our_beat, self.bpm);
        for action in actions {
            match action {
                SyncAction::Start => {
                    self.ext.sync_status = "Sync: start".into();
                    self.cursor_beat = 0.0;
                    self.paused_beat = None;
                    self.player = None;
                    self.play_from_beat(0.0);
                }
                SyncAction::Continue => {
                    self.ext.sync_status = "Sync: continue".into();
                    if self.player.is_none() {
                        let at = self.paused_beat.take().unwrap_or(self.cursor_beat);
                        self.play_from_beat(at);
                    }
                }
                SyncAction::Stop => {
                    self.ext.sync_status = "Sync: stop".into();
                    if self.player.is_some() {
                        self.cursor_beat = self.playhead_beat();
                        self.paused_beat = Some(self.cursor_beat);
                        self.player = None;
                        self.snapshot_slot = None;
                    }
                }
                SyncAction::SetBeat(beat) => {
                    let beat = beat.clamp(0.0, self.project_beats());
                    self.ext.sync_status = format!("Sync position: beat {beat:.2}");
                    self.cursor_beat = beat;
                    self.paused_beat = Some(beat);
                }
                SyncAction::ChaseBeat(beat) => {
                    let beat = beat.clamp(0.0, self.project_beats());
                    self.ext.sync_status = format!("Sync chase jump: beat {beat:.2}");
                    self.cursor_beat = beat;
                    if self.player.is_some() {
                        self.player = None;
                        self.play_from_beat(beat);
                    }
                }
            }
        }
    }
}

fn set_env_point(env: &mut Vec<super::EnvPoint>, beat: f32, value: f32) {
    if !beat.is_finite() || !value.is_finite() {
        return;
    }
    let beat = beat.max(0.0);
    if let Some(p) = env.iter_mut().find(|p| (p.0 - beat).abs() < 0.01) {
        p.1 = value;
    } else {
        env.push(super::EnvPoint::new(beat, value));
        // partial_cmp().unwrap() panicked if a legacy point had a
        // NaN beat; keep NaN points last instead.
        env.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    }
}

#[allow(dead_code)]
fn audio_device_names() -> (Vec<String>, Vec<String>) {
    (
        alkali_engine::list_input_devices()
            .into_iter()
            .map(|d| d.name)
            .collect(),
        alkali_engine::list_output_devices()
            .into_iter()
            .map(|d| d.name)
            .collect(),
    )
}

impl DeviceSettings {
    pub fn to_engine(&self) -> alkali_engine::AudioSettings {
        alkali_engine::AudioSettings {
            output_device: (!self.output_device.is_empty()).then(|| self.output_device.clone()),
            input_device: (!self.input_device.is_empty()).then(|| self.input_device.clone()),
            // Hand-edited settings: 0 / absurd rates must not
            // reach the audio engine.
            sample_rate: Some(if self.sample_rate == 0 {
                SR
            } else {
                self.sample_rate.clamp(8_000, 192_000)
            }),
            buffer_frames: Some(self.buffer_frames.clamp(16, 16_384)),
        }
    }
}

// ---------- plug-in instance helpers (state capture/restore) ----------

/// Whether a track carries an insert plug-in (CLAP id, or a .clap/.vst3
/// path on a non-MIDI track; MIDI-track .vst3 is an instrument rendered
/// into the stem, not an insert).
pub(crate) fn track_has_insert(track: &Track) -> bool {
    if !track.plugin_id.is_empty() {
        return true;
    }
    let lower = track.plugin_path.to_lowercase();
    track.kind != "midi" && (lower.ends_with(".vst3") || lower.ends_with(".clap"))
}

/// Open a track's insert/instrument plug-in and restore saved state
/// (base64 state blob first, then parameter values).
pub(crate) fn open_track_plugin(
    track: &Track,
    sample_rate: u32,
) -> Result<alkali_plugins::PluginInstance, String> {
    let mut instance = alkali_plugins::PluginInstance::open(
        std::path::Path::new(&track.plugin_path),
        (!track.plugin_id.is_empty()).then_some(track.plugin_id.as_str()),
        sample_rate,
        4096,
    )?;
    if !track.plugin_state_b64.is_empty() {
        if let Some(bytes) = b64_decode(&track.plugin_state_b64) {
            instance.load_state(&bytes)?;
        }
    }
    if !track.param_values.is_empty() {
        let _ = instance.restore_param_snapshot(&track.param_values);
    }
    Ok(instance)
}

/// Capture plug-in state for project/preset storage: opens the plug-in,
/// applies current parameter values, and reads its state blob. Existing
/// captured state is preserved when there are no parameter values to
/// apply (it may hold editor-only tweaks we cannot reproduce).
pub(crate) fn capture_plugin_state(track: &Track) -> Result<Option<String>, String> {
    if track.plugin_path.is_empty() && track.plugin_id.is_empty() {
        return Ok(None);
    }
    if !track.plugin_state_b64.is_empty() && track.param_values.is_empty() {
        return Ok(None);
    }
    let mut instance = alkali_plugins::PluginInstance::open(
        std::path::Path::new(&track.plugin_path),
        (!track.plugin_id.is_empty()).then_some(track.plugin_id.as_str()),
        SR,
        4096,
    )?;
    if !track.plugin_state_b64.is_empty() {
        if let Some(bytes) = b64_decode(&track.plugin_state_b64) {
            let _ = instance.load_state(&bytes);
        }
    }
    if !track.param_values.is_empty() {
        instance.restore_param_snapshot(&track.param_values)?;
    }
    // No state support: parameter values already persist separately.
    Ok(instance.save_state().ok().map(|bytes| b64_encode(&bytes)))
}

// ---------- scope A1 helpers (chopper persistence, envelopes, dock tabs) ----------

/// Default slice markers for a source that has never been sliced.
pub(crate) const DEFAULT_CHOPPER_SLICES: [f32; 3] = [0.25, 0.5, 0.75];

/// Normalise persisted slice markers: finite, strictly inside the
/// source, sorted, de-duplicated (same rules as the chopper view).
pub(crate) fn normalized_chopper_slices(slices: &[f32]) -> Vec<f32> {
    let mut out: Vec<f32> = slices
        .iter()
        .copied()
        .filter(|f| f.is_finite() && *f > 0.0005 && *f < 0.9995)
        .collect();
    out.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    out.dedup_by(|a, b| (*a - *b).abs() < 0.0005);
    out
}

/// Slices stored on `track` for `source`; `None` when that
/// track/source pair was never sliced (caller seeds defaults). An
/// explicitly cleared marker set is `Some(vec![])`, not `None`.
pub(crate) fn track_chopper_slices(track: &Track, source: &str) -> Option<Vec<f32>> {
    track
        .chopper_slices_by_source
        .iter()
        .find(|(src, _)| src == source)
        .map(|(_, slices)| normalized_chopper_slices(slices))
}

/// Store `slices` on `track` under `source`, replacing any previous
/// set for that source and leaving other sources untouched.
pub(crate) fn set_track_chopper_slices(track: &mut Track, source: &str, slices: &[f32]) {
    let slices = normalized_chopper_slices(slices);
    if let Some(entry) = track
        .chopper_slices_by_source
        .iter_mut()
        .find(|(src, _)| src == source)
    {
        entry.1 = slices;
    } else {
        track
            .chopper_slices_by_source
            .push((source.to_string(), slices));
    }
}

/// Beat extent covered by a track's events (and step notes on MIDI
/// tracks): first start .. last end. `None` for an empty track.
/// Beat span an envelope line may be drawn over: the points' own range
/// clipped to the visible view. Reference captures show lines extending
/// across empty timeline, so this is not clipped to the track's events.
pub(crate) fn envelope_draw_span(
    points: &[EnvPoint],
    view_start: f32,
    view_end: f32,
) -> Option<(f32, f32)> {
    let first = points.first()?.0;
    let last = points.last()?.0;
    let start = first.max(view_start);
    let end = last.min(view_end);
    (end > start).then_some((start, end))
}

/// Parallelogram/trapezoid points for a bottom dock tab: the top
/// edge (attached to the dock body) is offset right of the bottom
/// edge by `slant` on both sides, as in the reference capture.
/// Order: top-left, top-right, bottom-right, bottom-left.
pub(crate) fn dock_tab_points(rect: egui::Rect, slant: f32) -> [egui::Pos2; 4] {
    let slant = slant.clamp(0.0, rect.width() / 2.0);
    [
        rect.left_top(),
        rect.right_top(),
        egui::pos2(rect.right() - slant, rect.bottom()),
        egui::pos2(rect.left() + slant, rect.bottom()),
    ]
}

/// Slant of the dock-tab sides, in points.
pub(crate) const DOCK_TAB_SLANT: f32 = 10.0;

/// One bottom dock tab in the reference trapezoid shape. The active
/// tab merges with the dock body above (no top border, bold text);
/// inactive tabs sit 2px lower with a top border. Returns
/// `(selected_clicked, close_clicked)`; the close cross is only
/// drawn when `closable`.
pub(crate) fn dock_tab_ui(
    ui: &mut egui::Ui,
    label: &str,
    selected: bool,
    closable: bool,
) -> (bool, bool) {
    let pal = gui_theme::palette();
    let font = if selected {
        bold_font(11.0)
    } else {
        egui::FontId::proportional(11.0)
    };
    let text_w = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), pal.text)
        .size()
        .x;
    let close_w = if closable { 14.0 } else { 0.0 };
    let width = text_w + 24.0 + close_w + DOCK_TAB_SLANT;
    let height = 20.0;
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    // Inactive tabs sit lower, leaving a strip of dock body above.
    let rect = if selected {
        rect
    } else {
        egui::Rect::from_min_max(
            egui::pos2(rect.left(), rect.top() + 2.0),
            rect.right_bottom(),
        )
    };
    let points = dock_tab_points(rect, DOCK_TAB_SLANT);
    let indented = super::gui_theme::is_indented(&response, true, false);
    let fill = if indented {
        pal.pressed
    } else if selected {
        pal.tab_active
    } else {
        pal.tab_inactive
    };
    let painter = ui.painter();
    painter.add(egui::Shape::convex_polygon(
        points.to_vec(),
        fill,
        egui::Stroke::NONE,
    ));
    let border = egui::Stroke::new(1.0_f32, pal.border_mid);
    // Slanted sides + bottom always; top only when inactive (the
    // active tab is continuous with the body above it).
    painter.line_segment([points[0], points[3]], border);
    painter.line_segment([points[3], points[2]], border);
    painter.line_segment([points[2], points[1]], border);
    if !selected {
        painter.line_segment([points[0], points[1]], border);
    }
    if indented {
        super::gui_theme::paint_bevel(painter, rect, true);
    }
    let text_pos = egui::pos2(rect.left() + DOCK_TAB_SLANT + 7.0, rect.center().y)
        + super::gui_theme::pressed_offset(true, response.is_pointer_button_down_on(), false);
    painter.text(text_pos, egui::Align2::LEFT_CENTER, label, font, pal.text);
    let mut close_clicked = false;
    if closable {
        let close_rect = egui::Rect::from_center_size(
            egui::pos2(rect.right() - DOCK_TAB_SLANT - 8.0, rect.center().y),
            egui::vec2(12.0, 12.0),
        );
        painter.text(
            close_rect.center()
                + super::gui_theme::pressed_offset(
                    true,
                    response.is_pointer_button_down_on(),
                    false,
                ),
            egui::Align2::CENTER_CENTER,
            "\u{00d7}",
            egui::FontId::proportional(11.0),
            pal.text,
        );
        if response.clicked() {
            if let Some(pos) = response.interact_pointer_pos() {
                close_clicked = close_rect.contains(pos);
            }
        }
    }
    (response.clicked() && !close_clicked, close_clicked)
}

/// Shortcut label for a context-menu item, resolved from the current
/// key bindings by item label. Items without a bindable action keep
/// their reference `fallback` label.
pub(crate) fn context_shortcut(bindings: &KeyBindings, label: &str, fallback: &str) -> String {
    let action = match label {
        "Cut" => Some("edit.cut"),
        "Copy" => Some("edit.copy"),
        "Paste" => Some("edit.paste"),
        "Delete" => Some("edit.delete"),
        "Split at Cursor" => Some("edit.split"),
        "Join" => Some("edit.join"),
        "Rename" => Some("track.rename"),
        "Insert Region" => Some("marker.region"),
        "Loop Playback" => Some("transport.loop_play"),
        // Ctrl+Up is the large-zoom binding; it is also the ruler
        // menu's zoom-to-loop key in the reference.
        "Zoom to Loop Region" => Some("view.zoom_in_large"),
        "Time Select Loop Region" => Some("loop.time_select"),
        "Render to New Track..." => Some("edit.render_to_track"),
        _ => None,
    };
    match action.and_then(|a| bindings.binding(a)) {
        Some(binding) => binding.label(),
        None => fallback.to_string(),
    }
}

/// Display label for an action's current binding ("" when unbound).
pub(crate) fn binding_label(bindings: &KeyBindings, action: &str) -> String {
    bindings
        .binding(action)
        .map(|binding| binding.label())
        .unwrap_or_default()
}

impl AlkaliApp {
    /// Stop Explorer/chopper/beat-map preview only. Timeline
    /// playback (`self.player`) is untouched. Returns true when a
    /// preview was actually playing.
    pub(crate) fn stop_preview(&mut self) -> bool {
        self.ext.preview_player.take().is_some()
    }

    /// Whether a preview stream is currently open.
    pub(crate) fn preview_playing(&self) -> bool {
        self.ext.preview_player.is_some()
    }

    /// Slice markers to seed the chopper with for track `ti` /
    /// `source`: the persisted per-track/source set, or the default
    /// quarters for a never-sliced pair.
    pub(crate) fn seed_chopper_slices(&self, ti: usize, source: &str) -> Vec<f32> {
        self.tracks
            .get(ti)
            .and_then(|track| track_chopper_slices(track, source))
            .unwrap_or_else(|| DEFAULT_CHOPPER_SLICES.to_vec())
    }

    /// Persist the chopper's current markers on track `ti` under
    /// `source` (project JSON, via the track field).
    pub(crate) fn persist_chopper_slices(&mut self, ti: usize, source: &str, slices: &[f32]) {
        if let Some(track) = self.tracks.get_mut(ti) {
            set_track_chopper_slices(track, source, slices);
        }
        self.chopper_slices = slices.to_vec();
    }

    /// Current binding label for a menu action id (dynamic menu
    /// shortcut text; empty when the action is unknown/unbound).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn shortcut_label(&self, action: &str) -> String {
        binding_label(&self.key_bindings, action)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explorer_media_extensions() {
        for p in [
            "a.wav",
            "a.AIFF",
            "a.flac",
            "a.mp3",
            "a.ogg",
            "a.opus",
            "a.mid",
            "a.acd",
            "a.acd.bak",
            "a.ACD.BAK",
            "a.mp4",
        ] {
            assert!(is_explorer_media(p), "{p}");
        }
        assert!(!is_explorer_media("a.txt"));
        assert!(!is_explorer_media("a.bak"));
    }

    #[test]
    fn b64_roundtrip() {
        for data in [&b""[..], b"a", b"ab", b"abc", b"\x00\xff\x10\x80hello"] {
            assert_eq!(b64_decode(&b64_encode(data)).unwrap(), data);
        }
        assert!(b64_decode("!!!").is_none());
    }

    #[test]
    fn unpack_rewrites_media_paths() {
        let dir = std::env::temp_dir().join("alkali-unpack-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("media")).unwrap();
        std::fs::write(dir.join("media/loop.wav"), b"RIFF").unwrap();
        let json = r#"{"tracks":[{"source":"/old/place/loop.wav"},{"source":"chords"}]}"#;
        let out = rewrite_media_paths(json, &dir).unwrap();
        let value: serde_json::Value = serde_json::from_str(&out).unwrap();
        let rewritten = value["tracks"][0]["source"].as_str().unwrap();
        assert!(std::path::Path::new(rewritten).ends_with("media/loop.wav"));
        assert_eq!(value["tracks"][1]["source"], "chords");
        // Full zip round-trip via pack helper in parent module.
        let zip_path = dir.join("packed.zip");
        {
            use std::io::Write;
            let f = std::fs::File::create(&zip_path).unwrap();
            let mut z = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            z.start_file("project.json", opts).unwrap();
            z.write_all(json.as_bytes()).unwrap();
            z.start_file("media/loop.wav", opts).unwrap();
            z.write_all(b"RIFF").unwrap();
            z.finish().unwrap();
        }
        let dest = dir.join("out");
        let loaded = unpack_project_zip(&zip_path, &dest).unwrap();
        assert!(loaded.contains("loop.wav"));
        assert!(dest.join("media/loop.wav").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn chase_clock_and_mtc() {
        let mut sync = SyncChase::new();
        assert_eq!(
            sync.feed(&[0xFA], false, 0.0, 120.0),
            vec![SyncAction::Start]
        );
        // 24 ticks = 1 beat; playing at beat 1 -> no drift jump.
        let mut actions = Vec::new();
        for _ in 0..24 {
            actions = sync.feed(&[0xF8], true, 1.0, 120.0);
        }
        assert!(actions.is_empty(), "{actions:?}");
        // Drift: external at beat 2, we are at 0 -> chase.
        let mut chase = Vec::new();
        for _ in 0..24 {
            chase.extend(sync.feed(&[0xF8], true, 0.0, 120.0));
        }
        assert!(
            chase.iter().any(|a| matches!(a, SyncAction::ChaseBeat(_))),
            "{chase:?}"
        );
        // SPP: 16 sixteenths = beat 4.
        assert_eq!(
            sync.feed(&[0xF2, 16, 0], false, 0.0, 120.0),
            vec![SyncAction::SetBeat(4.0)]
        );
        // Continue / Stop.
        assert_eq!(
            sync.feed(&[0xFB], false, 4.0, 120.0),
            vec![SyncAction::Continue]
        );
        assert_eq!(sync.feed(&[0xFC], true, 4.0, 120.0), vec![SyncAction::Stop]);
        // MTC: 00:00:02:00 at 25fps, 120bpm -> beat 4 (stopped).
        let pieces = [0u8, 0, 2, 0, 0, 0, 0, 0];
        let mut bytes = Vec::new();
        for (i, v) in pieces.iter().enumerate() {
            bytes.push(0xF1);
            bytes.push(((i as u8) << 4) | v);
        }
        assert_eq!(
            sync.feed(&bytes, false, 0.0, 120.0),
            vec![SyncAction::SetBeat(4.0)]
        );
        // MTC while playing in sync: no jump; out of sync: chase.
        assert!(sync.feed(&bytes, true, 4.0, 120.0).is_empty());
        assert_eq!(
            sync.feed(&bytes, true, 0.0, 120.0),
            vec![SyncAction::ChaseBeat(4.0)]
        );
    }

    #[test]
    fn recent_list_dedups_and_caps() {
        let mut ext = ExtState::load();
        ext.recent_limit = 10;
        ext.recent.clear();
        for i in 0..12 {
            ext.note_recent(&format!("p{i}.json"));
        }
        ext.note_recent("p5.json");
        assert_eq!(ext.recent.len(), 10);
        assert_eq!(ext.recent[0], "p5.json");
    }

    #[test]
    fn chopper_slices_stored_per_track_source() {
        let mut track = blank_track("T", "loop", [1, 2, 3]);
        assert_eq!(track_chopper_slices(&track, "a.wav"), None);
        set_track_chopper_slices(&mut track, "a.wav", &[0.75, 0.25, 0.25, 2.0, -1.0]);
        set_track_chopper_slices(&mut track, "b.wav", &[0.5]);
        assert_eq!(
            track_chopper_slices(&track, "a.wav"),
            Some(vec![0.25, 0.75])
        );
        assert_eq!(track_chopper_slices(&track, "b.wav"), Some(vec![0.5]));
        // Explicitly cleared stays cleared (not reseeded to defaults).
        set_track_chopper_slices(&mut track, "a.wav", &[]);
        assert_eq!(track_chopper_slices(&track, "a.wav"), Some(vec![]));
        assert_eq!(track_chopper_slices(&track, "b.wav"), Some(vec![0.5]));
    }

    #[test]
    fn envelope_span_clipped_to_view_not_track_events() {
        let points = vec![EnvPoint::new(0.0, 1.0), EnvPoint::new(64.0, 1.0)];
        assert_eq!(envelope_draw_span(&points, 0.0, 64.0), Some((0.0, 64.0)));
        assert_eq!(envelope_draw_span(&points, 16.0, 24.0), Some((16.0, 24.0)));
        assert_eq!(envelope_draw_span(&[], 0.0, 64.0), None);
        let outside = vec![EnvPoint::new(40.0, 1.0), EnvPoint::new(48.0, 1.0)];
        assert_eq!(envelope_draw_span(&outside, 0.0, 32.0), None);
        assert_eq!(envelope_draw_span(&outside, 40.0, 48.0), Some((40.0, 48.0)));
    }

    #[test]
    fn dock_tab_points_are_trapezoid() {
        let rect = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(100.0, 20.0));
        let pts = dock_tab_points(rect, DOCK_TAB_SLANT);
        assert_eq!(pts[0], egui::pos2(10.0, 20.0));
        assert_eq!(pts[1], egui::pos2(110.0, 20.0));
        assert_eq!(pts[2], egui::pos2(100.0, 40.0));
        assert_eq!(pts[3], egui::pos2(20.0, 40.0));
        // Bottom edge is narrower than the top edge.
        assert!(pts[2].x - pts[3].x < pts[1].x - pts[0].x);
    }

    #[test]
    fn context_shortcut_follows_bindings() {
        let mut bindings = KeyBindings::default();
        assert_eq!(context_shortcut(&bindings, "Cut", "Ctrl+X"), "Ctrl+X");
        bindings
            .map
            .insert("edit.cut".into(), KeyBinding::new("K", true, true, false));
        assert_eq!(context_shortcut(&bindings, "Cut", "Ctrl+X"), "Ctrl+Shift+K");
        // Unbindable items keep the reference fallback.
        assert_eq!(context_shortcut(&bindings, "Color", ""), "");
    }

    #[test]
    fn layout_prefs_serde_defaults_and_roundtrip() {
        // Settings files from before layout persistence load with
        // the reference defaults.
        let old: LayoutPrefs = serde_json::from_str("{}").unwrap();
        assert_eq!(old.dock_height, super::gui_layout::DOCK_DEFAULT_H);
        assert_eq!(old.mixer_width, super::gui_layout::MIXER_DEFAULT_W);
        assert_eq!(old.piano_height, super::gui_layout::PIANO_DEFAULT_H);
        let custom = LayoutPrefs {
            dock_height: 250.0,
            mixer_width: 320.0,
            explorer_tree_width: 240.0,
            track_header_width: 300.0,
            piano_height: 400.0,
            piano_keys_width: 90.0,
            piano_velocity_height: 100.0,
        };
        let back: LayoutPrefs =
            serde_json::from_str(&serde_json::to_string(&custom).unwrap()).unwrap();
        assert_eq!(back.dock_height, 250.0);
        assert_eq!(back.piano_velocity_height, 100.0);
        // Out-of-range values normalize into range.
        let wild = LayoutPrefs {
            dock_height: 99999.0,
            track_header_width: 1.0,
            ..Default::default()
        }
        .normalized();
        assert!(wild.dock_height <= 99999.0);
        assert_eq!(wild.track_header_width, super::gui_layout::HEADER_MIN_W);
    }

    #[test]
    fn stop_preview_without_preview_is_noop() {
        let mut app = AlkaliApp::default();
        assert!(!app.preview_playing());
        assert!(!app.stop_preview());
        assert!(app.player.is_none());
    }

    #[test]
    fn adversarial_ext_inputs() {
        // Strict base64 padding.
        assert_eq!(b64_decode("===="), None);
        assert_eq!(b64_decode("A=AA"), None);
        assert!(b64_decode("QQ==").is_some());
        // NaN layout does not stick.
        let layout = LayoutPrefs {
            dock_height: f32::NAN,
            mixer_width: f32::INFINITY,
            ..Default::default()
        }
        .normalized();
        assert!(layout.dock_height.is_finite() && layout.mixer_width.is_finite());
        // Absurd device settings are normalised for the engine.
        let settings = DeviceSettings {
            sample_rate: 0,
            buffer_frames: u32::MAX,
            ..Default::default()
        }
        .to_engine();
        assert_eq!(settings.sample_rate, Some(SR));
        assert_eq!(settings.buffer_frames, Some(16_384));
        // Sync chase: NaN bpm / drift, clock storm, no panic.
        let mut chase = SyncChase::new();
        chase.drift_threshold = f32::NAN;
        let _ = chase.feed(&[0xFA], false, f32::NAN, f64::NAN);
        for _ in 0..100 {
            let _ = chase.feed(&[0xF8; 256], true, 0.0, 120.0);
        }
        // Envelope point insertion over a NaN legacy point.
        let mut env = vec![super::EnvPoint::new(f32::NAN, 0.5)];
        set_env_point(&mut env, 4.0, 0.7);
        set_env_point(&mut env, f32::NAN, 0.7);
        assert_eq!(env.len(), 2);
        // Record with an absurd punch length refuses immediately
        // instead of freezing the UI thread (no device needed:
        // validation happens before the recorder starts).
        let mut app = AlkaliApp::default();
        app.ext.punch_record = true;
        app.loop_region = (0.0, 100_000.0);
        app.bpm = 20.0;
        app.record_armed();
        assert!(app.ext.pending_record.is_none());
        assert!(app.status.contains("capped"), "{}", app.status);
        app.ext.punch_record = false;
        app.ext.record_beats = f32::NAN;
        app.record_armed();
        assert!(app.ext.pending_record.is_none());
    }
}
