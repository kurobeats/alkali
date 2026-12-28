//! Depth features: native dialogs, packed-project unpack, recent
//! projects/templates, autosave recovery, beatmapper editor, surround
//! XY keyframes, plug-in presets, recording/device settings UI, live
//! audition and MIDI clock/MTC chase. Kept separate from gui.rs core.

use super::*;
use serde::{Deserialize, Serialize};

pub(crate) fn is_explorer_media(path: &str) -> bool {
    let l = path.to_lowercase();
    is_video_path(path)
        || [
            ".wav", ".aif", ".aiff", ".flac", ".mp3", ".ogg", ".opus", ".mid", ".midi", ".acd",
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

#[derive(Default, Serialize, Deserialize)]
struct SettingsFile {
    #[serde(default)]
    recent: Vec<String>,
    #[serde(default)]
    device: DeviceSettings,
}

pub struct ExtState {
    pub recent: Vec<String>,
    pub device: DeviceSettings,
    pub show_beatmapper: bool,
    pub beat_step: usize,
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
    beat_drag: Option<usize>,
    pub live_synth: std::sync::Arc<std::sync::Mutex<alkali_engine::LiveSynth>>,
    pub live_plugin: std::sync::Arc<std::sync::Mutex<Option<alkali_plugins::LivePluginInstrument>>>,
    /// Identity (path|id|state) of the loaded live plug-in, to reopen on change.
    pub live_plugin_key: String,
    /// Track whose instrument is auditioning (for note-off/CC routing).
    pub audition_track: Option<usize>,
    pub audition: Option<alkali_engine::StreamingPlayer>,
    pub monitor_player: Option<alkali_engine::StreamingPlayer>,
}

impl ExtState {
    pub fn load() -> Self {
        let file: SettingsFile = std::fs::read_to_string(settings_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            recent: file.recent,
            device: file.device,
            show_beatmapper: false,
            beat_step: 0,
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
            beat_drag: None,
            live_synth: std::sync::Arc::new(std::sync::Mutex::new(alkali_engine::LiveSynth::new(
                SR,
            ))),
            live_plugin: std::sync::Arc::new(std::sync::Mutex::new(None)),
            live_plugin_key: String::new(),
            audition_track: None,
            audition: None,
            monitor_player: None,
        }
    }
    fn persist(&self) {
        let file = SettingsFile {
            recent: self.recent.clone(),
            device: self.device.clone(),
        };
        if let Ok(s) = serde_json::to_string_pretty(&file) {
            let _ = std::fs::write(settings_path(), s);
        }
    }
    pub fn note_recent(&mut self, path: &str) {
        self.recent.retain(|p| p != path);
        self.recent.insert(0, path.to_string());
        self.recent.truncate(10);
        self.persist();
    }
}

fn settings_path() -> std::path::PathBuf {
    std::env::var_os("HOME")
        .map(|h| std::path::PathBuf::from(h).join(".config/alkali/settings.json"))
        .unwrap_or_else(|| std::path::PathBuf::from("alkali-settings.json"))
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
    let bytes: Vec<u8> = s.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
    if !bytes.len().is_multiple_of(4) {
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
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut bytes).map_err(|e| e.to_string())?;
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
        if self.drift_threshold <= 0.0 {
            self.drift_threshold = 0.5;
        }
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
                        self.clock_ticks += 1;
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
                .pick_file()
            {
                self.project_path = path.to_string_lossy().into_owned();
                self.load();
            }
            ui.close();
        }
        if ui.button("Save project as...").clicked() {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("Alkali project", &["json"])
                .set_file_name("alkali-project.json")
                .save_file()
            {
                self.project_path = path.to_string_lossy().into_owned();
                self.save();
            }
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
                self.project_path = path;
                self.load();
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
                    self.push_undo();
                    self.restore(&s);
                    self.status = format!("New project from template {}", path.display());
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

    fn open_packed_dialog(&mut self) {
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
        match unpack_project_zip(&zip_path, &dest) {
            Ok(json) => {
                self.push_undo();
                self.restore(&json);
                self.project_path = dest.join("project.json").to_string_lossy().into_owned();
                self.ext.note_recent(&self.project_path.clone());
                self.status = format!("Unpacked to {} (media paths rewritten)", dest.display());
            }
            Err(e) => self.status = format!("Unpack failed: {e}"),
        }
    }

    // ----- Tools menu / windows -----
    pub(crate) fn tools_menu_ext(&mut self, ui: &mut egui::Ui) {
        ui.toggle_value(&mut self.ext.show_beatmapper, "Beatmapper editor");
        ui.toggle_value(&mut self.ext.show_recording, "Recording");
        ui.toggle_value(&mut self.ext.sync_chase, "Chase MIDI clock/MTC input");
        if !self.ext.sync_status.is_empty() {
            ui.label(&self.ext.sync_status);
        }
    }

    pub(crate) fn ext_windows(&mut self, ctx: &egui::Context) {
        // Autosave recovery check once at startup.
        if !self.ext.recovery_checked {
            self.ext.recovery_checked = true;
            let autosave = std::path::Path::new("alkali-autosave.json");
            let project = std::path::Path::new(&self.project_path);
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
            egui::Window::new("Recover autosave?").show(ctx, |ui| {
                ui.label("An autosave newer than the project file was found.");
                ui.horizontal(|ui| {
                    if ui.button("Restore autosave").clicked() {
                        if let Ok(s) = std::fs::read_to_string("alkali-autosave.json") {
                            self.restore(&s);
                            self.status = "Recovered autosave".into();
                        }
                        self.ext.recovery_prompt = false;
                    }
                    if ui.button("Discard").clicked() {
                        let _ = std::fs::remove_file("alkali-autosave.json");
                        self.ext.recovery_prompt = false;
                    }
                });
            });
        }
        if self.ext.show_beatmapper {
            egui::Window::new("Beatmapper Wizard")
                .default_size([560.0, 420.0])
                .show(ctx, |ui| self.beatmapper_ui(ui));
        }
        if self.ext.show_recording {
            egui::Window::new("Recording").show(ctx, |ui| self.recording_ui(ui));
        }
    }

    fn beatmapper_ui(&mut self, ui: &mut egui::Ui) {
        super::gui_dialogs::style_dialog_ui(ui);
        ui.horizontal(|ui| {
            for (i, label) in ["Start", "Step 1", "Step 2", "Step 3", "Finished"]
                .iter()
                .enumerate()
            {
                if ui
                    .selectable_label(self.ext.beat_step == i, *label)
                    .clicked()
                {
                    self.ext.beat_step = i;
                }
            }
        });
        ui.separator();
        match self.ext.beat_step {
            0 => {
                ui.label("This file has no tempo information. The wizard will");
                ui.label("determine its tempo so it plays in sync with the project.");
                ui.checkbox(
                    &mut self.explorer_auto_preview,
                    "Automatically start the wizard for long files",
                );
            }
            1 => {
                ui.label("Step 1: verify the location of the first downbeat.");
            }
            2 => {
                ui.label("Step 2: verify the length of one measure.");
            }
            3 => {
                ui.label("Step 3: verify each measure against the grid.");
            }
            _ => {
                ui.label("Finished! The file is now beat-mapped.");
                ui.label("Choose tempo to match track (beat-mapped),");
                ui.label("preserve pitch when tempo changes, and save");
                ui.label("beat-mapping information with the file.");
            }
        }
        let Some(track) = self.tracks.get(self.current_track) else {
            ui.label("No track selected.");
            return;
        };
        ui.label(format!("Track: {} ({})", track.name, track.source));
        let Some(wav) = load_source(&track.source) else {
            ui.label("Source is not loadable audio.");
            return;
        };
        let duration = wav.duration_seconds().max(0.01);
        // Waveform + draggable beat markers.
        let (rect, resp) = ui.allocate_exact_size(
            egui::vec2(ui.available_width().max(320.0), 110.0),
            egui::Sense::click_and_drag(),
        );
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 4.0, egui::Color32::from_gray(28));
        let ch = wav.channels.max(1) as usize;
        let frames = wav.frames().max(1);
        let cols = rect.width() as usize;
        for x in 0..cols {
            let start = x * frames / cols.max(1);
            let end = ((x + 1) * frames / cols.max(1)).max(start + 1).min(frames);
            let mut peak = 0.0f32;
            for f in start..end {
                for c in 0..ch {
                    peak = peak.max(wav.samples[f * ch + c].abs());
                }
            }
            let mid = rect.center().y;
            let h = peak.clamp(0.0, 1.0) * rect.height() * 0.48;
            painter.line_segment(
                [
                    egui::pos2(rect.left() + x as f32, mid - h),
                    egui::pos2(rect.left() + x as f32, mid + h),
                ],
                egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(110, 180, 230)),
            );
        }
        let track = &mut self.tracks[self.current_track];
        if track.beat_map.is_empty() {
            if let Some((bpm, _sure, beats)) = beat_map(&wav) {
                track.detected_bpm = Some(bpm);
                track.beat_map = beats;
            }
        }
        let x_of = |t: f32| rect.left() + (t as f64 / duration) as f32 * rect.width();
        let t_of = |x: f32| (((x - rect.left()) / rect.width()) as f64 * duration) as f32;
        for (i, &t) in track.beat_map.iter().enumerate() {
            let x = x_of(t);
            let col = if self.ext.beat_drag == Some(i) {
                egui::Color32::YELLOW
            } else {
                egui::Color32::from_rgb(240, 120, 90)
            };
            painter.line_segment(
                [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
                egui::Stroke::new(1.5_f32, col),
            );
        }
        if let Some(pos) = resp.interact_pointer_pos() {
            let t = t_of(pos.x).clamp(0.0, duration as f32);
            if resp.drag_started() {
                self.ext.beat_drag = track
                    .beat_map
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, &bt)| ((bt - t).abs() * 1000.0) as i32)
                    .filter(|(_, &bt)| (bt - t).abs() < 0.15)
                    .map(|(i, _)| i);
            }
            if resp.dragged() {
                if let Some(i) = self.ext.beat_drag {
                    if i < track.beat_map.len() {
                        track.beat_map[i] = t;
                    }
                }
            }
            if resp.drag_stopped() {
                track.beat_map.sort_by(|a, b| a.partial_cmp(b).unwrap());
                self.ext.beat_drag = None;
                self.status = "Beat marker moved".into();
            }
            if resp.clicked() && self.ext.beat_drag.is_none() {
                track.beat_map.push(t);
                track.beat_map.sort_by(|a, b| a.partial_cmp(b).unwrap());
                self.status = format!("Beat marker added at {t:.3}s");
            }
            if resp.secondary_clicked() {
                if let Some((i, _)) = track
                    .beat_map
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, &bt)| ((bt - t).abs() * 1000.0) as i32)
                {
                    track.beat_map.remove(i);
                    self.status = "Beat marker deleted".into();
                }
            }
        }
        ui.label("Drag markers to adjust, click to add, right-click to delete.");
        ui.horizontal(|ui| {
            let bpm = track.detected_bpm.unwrap_or(0.0);
            ui.label(format!(
                "Detected {bpm:.1} BPM, {} beats",
                track.beat_map.len()
            ));
            if ui.button("Half").clicked() {
                track.detected_bpm = Some((bpm / 2.0).max(20.0));
            }
            if ui.button("Double").clicked() {
                track.detected_bpm = Some((bpm * 2.0).min(400.0));
            }
            if ui.button("Re-detect").clicked() {
                if let Some((b, _s, beats)) = beat_map(&wav) {
                    track.detected_bpm = Some(b);
                    track.beat_map = beats;
                }
            }
        });
        ui.horizontal(|ui| {
            ui.add(
                egui::DragValue::new(&mut track.loop_beats)
                    .range(0.25..=128.0)
                    .prefix("Loop beats "),
            );
            let mut root = track.root_note.map(|n| n as i32).unwrap_or(-1);
            if ui
                .add(
                    egui::DragValue::new(&mut root)
                        .range(-1..=127)
                        .prefix("Root note "),
                )
                .changed()
            {
                track.root_note = if root < 0 { None } else { Some(root as u8) };
            }
            if ui.button("Apply as beat-mapped").clicked() {
                track.kind = "beatmapped".into();
                self.status = "Track set to beat-mapped with edited markers".into();
            }
        });
        ui.horizontal(|ui| {
            if ui
                .add_enabled(self.ext.beat_step > 0, egui::Button::new("< Back"))
                .clicked()
            {
                self.ext.beat_step -= 1;
            }
            if self.ext.beat_step < 4 {
                if ui.button("Next >").clicked() {
                    self.ext.beat_step += 1;
                }
            } else if ui.button("Finish").clicked() {
                self.ext.show_beatmapper = false;
                if let Some(track) = self.tracks.get_mut(self.current_track) {
                    track.kind = "beatmapped".into();
                }
                self.status = "Beatmapper finished: track is beat-mapped".into();
            }
            if ui.button("Cancel").clicked() {
                self.ext.show_beatmapper = false;
            }
        });
    }

    // ----- Surround XY + keyframes -----
    pub(crate) fn surround_ui(&mut self, ui: &mut egui::Ui) {
        let beat = self.cursor_beat;
        let Some(track) = self.tracks.get_mut(self.current_track) else {
            ui.label("No track selected.");
            return;
        };
        ui.label(&track.name);
        let (rect, resp) =
            ui.allocate_exact_size(egui::vec2(220.0, 220.0), egui::Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 4.0, egui::Color32::from_gray(30));
        painter.line_segment(
            [rect.center_top(), rect.center_bottom()],
            egui::Stroke::new(1.0_f32, egui::Color32::from_gray(80)),
        );
        painter.line_segment(
            [rect.left_center(), rect.right_center()],
            egui::Stroke::new(1.0_f32, egui::Color32::from_gray(80)),
        );
        painter.text(
            rect.center_top() + egui::vec2(0.0, 8.0),
            egui::Align2::CENTER_TOP,
            "Front",
            egui::FontId::default(),
            egui::Color32::GRAY,
        );
        painter.text(
            rect.center_bottom() - egui::vec2(0.0, 8.0),
            egui::Align2::CENTER_BOTTOM,
            "Rear",
            egui::FontId::default(),
            egui::Color32::GRAY,
        );
        // Keyframe path.
        let keys: Vec<(f32, f32, f32)> = {
            let mut beats: Vec<f32> = track
                .surround_env
                .iter()
                .chain(track.surround_y_env.iter())
                .map(|p| p.0)
                .collect();
            beats.sort_by(|a, b| a.partial_cmp(b).unwrap());
            beats.dedup();
            beats
                .iter()
                .map(|&b| {
                    (
                        b,
                        env_at(&track.surround_env, b, track.surround_x),
                        env_at(&track.surround_y_env, b, track.surround_y),
                    )
                })
                .collect()
        };
        for w in keys.windows(2) {
            let p = |x: f32, y: f32| {
                egui::pos2(
                    rect.left() + (x + 1.0) / 2.0 * rect.width(),
                    rect.top() + (y + 1.0) / 2.0 * rect.height(),
                )
            };
            painter.line_segment(
                [p(w[0].1, w[0].2), p(w[1].1, w[1].2)],
                egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(240, 200, 90)),
            );
        }
        let px = env_at(&track.surround_env, beat, track.surround_x);
        let py = env_at(&track.surround_y_env, beat, track.surround_y);
        let dot = egui::pos2(
            rect.left() + (px + 1.0) / 2.0 * rect.width(),
            rect.top() + (py + 1.0) / 2.0 * rect.height(),
        );
        painter.circle_filled(dot, 7.0, egui::Color32::from_rgb(120, 220, 140));
        if resp.dragged() || resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                track.surround_x =
                    (((pos.x - rect.left()) / rect.width()) * 2.0 - 1.0).clamp(-1.0, 1.0);
                track.surround_y =
                    (((pos.y - rect.top()) / rect.height()) * 2.0 - 1.0).clamp(-1.0, 1.0);
            }
        }
        ui.horizontal(|ui| {
            if ui
                .button(format!("Add keyframe at beat {beat:.1}"))
                .clicked()
            {
                set_env_point(&mut track.surround_env, beat, track.surround_x);
                set_env_point(&mut track.surround_y_env, beat, track.surround_y);
                set_env_point(&mut track.lfe_env, beat, track.lfe_gain);
            }
            if ui.button("Clear keyframes").clicked() {
                track.surround_env.clear();
                track.surround_y_env.clear();
                track.lfe_env.clear();
            }
        });
        ui.add(egui::Slider::new(&mut track.surround_x, -1.0..=1.0).text("Left / right"));
        ui.add(egui::Slider::new(&mut track.surround_y, -1.0..=1.0).text("Front / rear"));
        ui.add(egui::Slider::new(&mut track.lfe_gain, 0.0..=1.5).text("LFE send"));
        ui.label(format!(
            "{} XY keyframes, {} LFE keyframes (applied in 5.1 render)",
            track.surround_env.len().max(track.surround_y_env.len()),
            track.lfe_env.len()
        ));
    }

    // ----- Plug-in state / presets -----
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
        if ui.button("Record now").clicked() {
            self.record_armed();
        }
        ui.label("Takes are kept as files on the armed track; latest take is placed at the cursor/punch-in.");
    }

    fn record_armed(&mut self) {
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
        let seconds = beats_duration_seconds(beats as f64, self.bpm);
        let mut recorder = alkali_engine::Recorder::new(self.ext.device.to_engine());
        recorder.set_armed(true);
        let monitor = self.tracks.iter().any(|t| t.monitor);
        recorder.set_monitor(monitor);
        // Monitor pass-through: drain the recorder ring into an output
        // stream for the duration of the take.
        if monitor {
            if let Some(consumer) = recorder.monitor_consumer() {
                let settings = self.ext.device.to_engine();
                match alkali_engine::StreamingPlayer::start_with_settings(
                    &settings,
                    8192,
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
        let captured = recorder.start().map(|()| {
            std::thread::sleep(std::time::Duration::from_secs_f32(seconds));
            recorder.stop();
            (recorder.captured(), recorder.sample_rate)
        });
        self.ext.monitor_player = None;
        match captured {
            Ok((mut samples, sr)) => {
                // Latency compensation: drop/ pad leading frames.
                let offset_frames =
                    (self.ext.device.latency_ms as f64 * sr as f64 / 1000.0) as isize;
                if offset_frames > 0 {
                    let drop = (offset_frames as usize * 2).min(samples.len());
                    samples.drain(..drop);
                } else if offset_frames < 0 {
                    let pad = (-offset_frames) as usize * 2;
                    let mut padded = vec![0.0f32; pad];
                    padded.extend(samples);
                    samples = padded;
                }
                let take_no = self.tracks.iter().map(|t| t.takes.len()).max().unwrap_or(0) + 1;
                let path = format!("alkali-take-{take_no}.wav");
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
                let armed: Vec<usize> = self
                    .tracks
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| t.audio_armed)
                    .map(|(i, _)| i)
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
                        if self.ext.overdub {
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
                    self.ext.device.latency_ms
                );
            }
            Err(e) => self.status = format!("Record: {e}"),
        }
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
        match alkali_engine::StreamingPlayer::start_with_settings(&settings, 8192, move |rate| {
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
        }) {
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

fn set_env_point(env: &mut Vec<(f32, f32)>, beat: f32, value: f32) {
    if let Some(p) = env.iter_mut().find(|p| (p.0 - beat).abs() < 0.01) {
        p.1 = value;
    } else {
        env.push((beat, value));
        env.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    }
}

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
            sample_rate: Some(self.sample_rate),
            buffer_frames: Some(self.buffer_frames),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explorer_media_extensions() {
        for p in [
            "a.wav", "a.AIFF", "a.flac", "a.mp3", "a.ogg", "a.opus", "a.mid", "a.acd", "a.mp4",
        ] {
            assert!(is_explorer_media(p), "{p}");
        }
        assert!(!is_explorer_media("a.txt"));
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
        ext.recent.clear();
        for i in 0..12 {
            ext.note_recent(&format!("p{i}.json"));
        }
        ext.note_recent("p5.json");
        assert_eq!(ext.recent.len(), 10);
        assert_eq!(ext.recent[0], "p5.json");
    }
}
