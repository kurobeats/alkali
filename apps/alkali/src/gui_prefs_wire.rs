//! Preferences wiring: every stored Preferences field that used to be
//! inert, connected to real behaviour.
//!
//! Covered here: undo-for-FX-params, close-media/ports-when-inactive,
//! multimedia keyboard, prompt-for-marker-names, rear/centre-LFE
//! surround devices, buffer-seconds ring sizing, quick-fade length,
//! MIDI out/thru/clock generation, sync device/frame-rate (MTC
//! generate + trigger), editing apps + detect-external-editors,
//! default track kind, disabled-instruments filtering (chooser side
//! lives in gui_full_c), browser multi-preview, and context-sensitive
//! undo labels. Large-render 64-bit accumulation lives in the render
//! path in gui.rs (`mix_track_into64`).

use super::*;
use std::collections::{HashMap, HashSet};

/// A pending "name this marker/region" prompt.
pub(crate) struct MarkerPrompt {
    pub region: bool,
    pub beat: f32,
    pub name: String,
}

/// Live wiring state (not persisted except marker names, which ride
/// in the project file).
#[derive(Default)]
pub(crate) struct WireState {
    /// Parallel to `undo_stack` / `redo_stack`; `None` = infer the
    /// label from the snapshot diff at display time.
    pub undo_labels: Vec<Option<String>>,
    pub redo_labels: Vec<Option<String>>,
    pub pending_undo_label: Option<String>,
    /// An FX gesture already pushed its undo point.
    pub fx_gesture_pushed: bool,
    pub was_focused: Option<bool>,
    pub marker_prompt: Option<MarkerPrompt>,
    /// The marker prompt's name field has been focused for this
    /// prompt (focus is requested once, not every frame).
    pub marker_prompt_focused: bool,
    /// `(beat, name)` for markers / regions (CD markers).
    pub marker_names: Vec<(f32, String)>,
    pub region_names: Vec<(f32, String)>,
    /// Held-open MIDI outputs keyed by requested port name ("" =
    /// first port).
    pub midi_outs: HashMap<String, alkali_midi::MidiOut>,
    pub midi_out_error_shown: HashSet<String>,
    /// Last 24-ppqn tick / MTC quarter-frame piece sent.
    pub clock_last_tick: i64,
    pub mtc_last_piece: i64,
    pub was_playing: bool,
    /// Editors found by scanning PATH (display name, program).
    pub detected_editors: Vec<(String, String)>,
    pub editors_scanned: bool,
    /// Surround rear (Ls/Rs) and centre/LFE device players.
    pub rear_player: Option<alkali_engine::StreamingPlayer>,
    pub center_player: Option<alkali_engine::StreamingPlayer>,
}

// ---------------------------------------------------------------------
// Pure helpers
// ---------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MediaAction {
    PlayPause,
    Stop,
    Next,
    Previous,
}

/// Map a multimedia-key name to a transport action. egui 0.34 has no
/// media-key variants and egui-winit drops winit's `Media*` named
/// keys, so the names that can actually arrive today are the F13-F16
/// keys many multimedia keyboards send (play/pause, stop, next,
/// previous) plus BrowserBack; the `Media*`/`XF86Audio*` names are
/// mapped too so the handler is correct the moment the toolkit
/// forwards them.
pub(crate) fn media_key_action(name: &str) -> Option<MediaAction> {
    Some(match name {
        "MediaPlayPause" | "MediaPlay" | "MediaPause" | "XF86AudioPlay" | "XF86AudioPause"
        | "F13" => MediaAction::PlayPause,
        "MediaStop" | "XF86AudioStop" | "F14" => MediaAction::Stop,
        "MediaNextTrack" | "MediaTrackNext" | "XF86AudioNext" | "F15" => MediaAction::Next,
        "MediaPreviousTrack" | "MediaTrackPrevious" | "XF86AudioPrev" | "BrowserBack" | "F16" => {
            MediaAction::Previous
        }
        _ => return None,
    })
}

/// Known external editors looked for on PATH, `(program, display)`.
pub(crate) const KNOWN_EDITORS: &[(&str, &str)] = &[
    ("audacity", "Audacity"),
    ("ocenaudio", "ocenaudio"),
    ("ardour8", "Ardour"),
    ("ardour", "Ardour"),
    ("reaper", "REAPER"),
    ("lmms", "LMMS"),
    ("waveform", "Waveform"),
    ("bitwig-studio", "Bitwig Studio"),
    ("kdenlive", "Kdenlive"),
    ("olive-editor", "Olive"),
    ("shotcut", "Shotcut"),
    ("vlc", "VLC"),
    ("mpv", "mpv"),
    ("gimp", "GIMP"),
    ("inkscape", "Inkscape"),
];

/// Scan a PATH string for known editors. `exists` decides whether a
/// candidate file is an executable, so this is unit-testable without
/// touching the real filesystem.
pub(crate) fn detect_editors_in_path(
    path_var: &str,
    exists: impl Fn(&std::path::Path) -> bool,
) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = Vec::new();
    for (program, display) in KNOWN_EDITORS {
        if found.iter().any(|(name, _)| name == display) {
            continue;
        }
        // Relative PATH entries (".", "bin") would resolve
        // editors from the current directory: skip them so a
        // stray ./audacity in a project folder is never offered
        // as the system editor.
        for dir in std::env::split_paths(path_var).filter(|d| d.is_absolute()) {
            let candidate = dir.join(program);
            if exists(&candidate) {
                found.push((
                    display.to_string(),
                    candidate.to_string_lossy().into_owned(),
                ));
                break;
            }
        }
    }
    found
}

/// Fingerprint of every track's FX parameters (built-in chain,
/// plug-in parameter values and chain JSON, bus send). A change
/// during a frame is an FX parameter edit.
pub(crate) fn fx_fingerprint(tracks: &[Track]) -> String {
    // Hash, not a formatted dump: plug-in chain JSON can be
    // megabytes and this runs twice per frame while the
    // undo-for-FX preference is on.
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for t in tracks {
        for value in [
            t.fx_cutoff,
            t.fx_delay_mix,
            t.fx_reverb_mix,
            t.fx_chorus,
            t.fx_flange,
            t.fx_drive,
            t.fx_phaser,
            t.fx_ring,
            t.fx_autopan,
            t.fx_conv,
            t.eq_low,
            t.eq_mid,
            t.eq_high,
            t.bus_send,
        ] {
            value.to_bits().hash(&mut hasher);
        }
        t.param_values.len().hash(&mut hasher);
        for (id, value) in &t.param_values {
            id.hash(&mut hasher);
            value.to_bits().hash(&mut hasher);
        }
        t.plugin_chain_json.hash(&mut hasher);
    }
    format!("{:016x}", hasher.finish())
}

/// Infer a context-sensitive undo action name by diffing the undo
/// snapshot against the current project JSON.
pub(crate) fn undo_label_from_diff(before_json: &str, after_json: &str) -> String {
    if before_json.len() > 8_000_000 || after_json.len() > 8_000_000 {
        return "Edit".into();
    }
    let (Ok(before), Ok(after)) = (
        serde_json::from_str::<serde_json::Value>(before_json),
        serde_json::from_str::<serde_json::Value>(after_json),
    ) else {
        return "Edit".into();
    };
    let tracks = |v: &serde_json::Value| {
        v.get("tracks")
            .and_then(|t| t.as_array())
            .cloned()
            .unwrap_or_default()
    };
    let (bt, at) = (tracks(&before), tracks(&after));
    if at.len() > bt.len() {
        return "Add Track".into();
    }
    if at.len() < bt.len() {
        return "Delete Track".into();
    }
    let count = |v: &serde_json::Value, key: &str| {
        v.get(key)
            .and_then(|x| x.as_array())
            .map(|a| a.len())
            .unwrap_or(0)
    };
    for key in ["markers", "time_markers", "command_markers", "cd_markers"] {
        if count(&after, key) > count(&before, key) {
            return if key == "cd_markers" {
                "Insert Region".into()
            } else {
                "Insert Marker".into()
            };
        }
        if count(&after, key) < count(&before, key) {
            return "Delete Marker".into();
        }
    }
    if count(&after, "tempo_markers") != count(&before, "tempo_markers") {
        return "Tempo Marker".into();
    }
    let events = |ts: &[serde_json::Value]| {
        ts.iter()
            .map(|t| {
                t.get("events")
                    .and_then(|e| e.as_array())
                    .map(|a| a.len())
                    .unwrap_or(0)
            })
            .sum::<usize>()
    };
    if events(&at) > events(&bt) {
        return "Draw Event".into();
    }
    if events(&at) < events(&bt) {
        return "Delete Event".into();
    }
    if before.get("bpm") != after.get("bpm") {
        return "Tempo Change".into();
    }
    if before.get("loop_region") != after.get("loop_region") {
        return "Loop Region".into();
    }
    const FX_FIELDS: &[&str] = &[
        "fx_cutoff",
        "fx_delay_mix",
        "fx_reverb_mix",
        "fx_chorus",
        "fx_flange",
        "fx_drive",
        "fx_phaser",
        "fx_ring",
        "fx_autopan",
        "fx_conv",
        "eq_low",
        "eq_mid",
        "eq_high",
        "param_values",
        "plugin_chain_json",
        "plugin_path",
        "plugin_id",
    ];
    for (b, a) in bt.iter().zip(at.iter()) {
        if FX_FIELDS.iter().any(|f| b.get(f) != a.get(f)) {
            return "FX Parameter Change".into();
        }
        if b.get("vol_env") != a.get("vol_env") || b.get("pan_env") != a.get("pan_env") {
            return "Envelope Edit".into();
        }
        if b.get("name") != a.get("name") {
            return "Rename Track".into();
        }
        if b.get("color") != a.get("color") {
            return "Track Color".into();
        }
        if b.get("volume") != a.get("volume") || b.get("bus_send") != a.get("bus_send") {
            return "Track Volume".into();
        }
        if b.get("kind") != a.get("kind") {
            return "Track Type".into();
        }
        if b.get("step_notes") != a.get("step_notes") {
            return "Edit Notes".into();
        }
        if b.get("events") != a.get("events") {
            return "Edit Event".into();
        }
    }
    "Edit".into()
}

/// Sum preview buffers for browser multi-preview (simultaneous,
/// tempo/key-conformed loops playing together), scaled by
/// 1/sqrt(n) so a stack does not clip harder than one file.
pub(crate) fn mix_preview_samples(buffers: &[Vec<f32>]) -> Vec<f32> {
    let frames = buffers.iter().map(|b| b.len()).max().unwrap_or(0);
    let mut out = vec![0.0f32; frames];
    for buffer in buffers {
        for (o, s) in out.iter_mut().zip(buffer.iter()) {
            // One NaN sample must not poison the whole mix.
            *o += if s.is_finite() {
                s.clamp(-8.0, 8.0)
            } else {
                0.0
            };
        }
    }
    if buffers.len() > 1 {
        let scale = 1.0 / (buffers.len() as f32).sqrt();
        for s in &mut out {
            *s *= scale;
        }
    }
    out
}

/// Extract a stereo pair (`ch_a`, `ch_b`) from an interleaved 5.1
/// render starting at `start_frame`.
pub(crate) fn surround_channel_pair(
    samples6: &[f32],
    ch_a: usize,
    ch_b: usize,
    start_frame: usize,
) -> Vec<f32> {
    let frames = samples6.len() / 6;
    let mut out = Vec::with_capacity(frames.saturating_sub(start_frame).saturating_mul(2));
    for f in start_frame..frames {
        out.push(samples6[f * 6 + ch_a.min(5)]);
        out.push(samples6[f * 6 + ch_b.min(5)]);
    }
    out
}

/// Split a configured editor entry into program + arguments.
/// A program that is an existing file path is used whole, so
/// paths containing spaces ("C:\\Program Files\\...") are not
/// chopped at the first space; otherwise the first whitespace-
/// separated token is the program and the rest are arguments.
pub(crate) fn parse_editor_program(program: &str) -> Option<(String, Vec<String>)> {
    let program = program.trim();
    if program.is_empty() {
        return None;
    }
    if std::path::Path::new(program).is_file() {
        return Some((program.to_string(), Vec::new()));
    }
    let mut parts = program.split_whitespace();
    let exe = parts.next()?.to_string();
    Some((exe, parts.take(32).map(str::to_string).collect()))
}

impl AlkaliApp {
    /// Streaming ring size in frames from the Audio-tab buffering
    /// preference (buffer-seconds × sample rate).
    pub(crate) fn ring_frames(&self) -> usize {
        self.dialog_state
            .prefs
            .streaming_ring_frames()
            .clamp(1024, 1_048_576)
    }

    /// Quick-fade edge length in frames for a track: the Audio-tab
    /// length when both the preference and the track's Quick Fade
    /// Edges toggle are on, else 0 (no quick fade).
    pub(super) fn quick_fade_frames(&self, track: &Track) -> usize {
        let prefs = &self.dialog_state.prefs;
        if track.quick_fade && prefs.quick_fade_edges {
            ((prefs.quick_fade_ms.min(1000) as u64 * SR as u64) / 1000) as usize
        } else {
            0
        }
    }

    /// Push an undo point with an explicit action label.
    pub(crate) fn push_undo_labeled(&mut self, label: &str) {
        self.wire.pending_undo_label = Some(label.to_string());
        self.push_undo();
    }

    /// Keep label stacks the same length as the snapshot stacks
    /// (direct stack manipulation elsewhere can desync them).
    pub(crate) fn sync_undo_labels(&mut self) {
        self.wire.undo_labels.resize(self.undo_stack.len(), None);
        self.wire.redo_labels.resize(self.redo_stack.len(), None);
    }

    /// Context-sensitive label for the next undo ("Draw Event", …).
    pub(crate) fn undo_action_label(&mut self) -> Option<String> {
        self.sync_undo_labels();
        let snapshot = self.undo_stack.last()?.clone();
        if let Some(Some(label)) = self.wire.undo_labels.last() {
            return Some(label.clone());
        }
        Some(undo_label_from_diff(&snapshot, &self.snapshot()))
    }

    pub(crate) fn redo_action_label(&mut self) -> Option<String> {
        self.sync_undo_labels();
        let snapshot = self.redo_stack.last()?.clone();
        if let Some(Some(label)) = self.wire.redo_labels.last() {
            return Some(label.clone());
        }
        Some(undo_label_from_diff(&self.snapshot(), &snapshot))
    }

    /// Frame-start FX capture for undo-for-FX-params: the pre-frame
    /// snapshot, FX fingerprint and undo depth. `None` when the
    /// preference is off (no snapshot cost).
    pub(crate) fn fx_frame_capture(&self) -> Option<(String, String, usize)> {
        if !self.dialog_state.prefs.undo_for_fx_params {
            return None;
        }
        Some((
            self.snapshot(),
            fx_fingerprint(&self.tracks),
            self.undo_stack.len(),
        ))
    }

    /// Frame-end FX check: if FX parameters changed during the frame
    /// and no other undo point was pushed, push the pre-frame
    /// snapshot once per gesture (coalesced until pointer release).
    /// Returns true when an undo point was pushed.
    pub(crate) fn fx_frame_finish(
        &mut self,
        capture: Option<(String, String, usize)>,
        pointer_down: bool,
    ) -> bool {
        if !pointer_down {
            self.wire.fx_gesture_pushed = false;
        }
        let Some((snapshot, before, depth)) = capture else {
            return false;
        };
        if fx_fingerprint(&self.tracks) == before {
            return false;
        }
        if self.wire.fx_gesture_pushed || self.undo_stack.len() != depth {
            return false;
        }
        self.wire.pending_undo_label = Some("FX Parameter Change".into());
        self.push_undo_snapshot(snapshot);
        self.wire.fx_gesture_pushed = true;
        true
    }

    /// Focus loss: close the preview player (close-media) and/or the
    /// MIDI listener + held outputs and audition/monitor streams
    /// (close-ports), per the General-tab preferences.
    pub(crate) fn on_focus_lost(&mut self) {
        let prefs = self.dialog_state.prefs.clone();
        let mut closed = Vec::new();
        if prefs.close_media_when_inactive && self.stop_preview() {
            closed.push("preview");
        }
        if prefs.close_ports_when_inactive {
            if self.midi_listener.take().is_some() {
                closed.push("MIDI input");
            }
            if !self.wire.midi_outs.is_empty() {
                self.wire.midi_outs.clear();
                closed.push("MIDI output");
            }
            if self.ext.audition.take().is_some() {
                closed.push("audition");
            }
            if self.ext.monitor_player.take().is_some() {
                closed.push("monitor");
            }
        }
        if !closed.is_empty() {
            self.status = format!("Inactive: closed {}", closed.join(", "));
        }
    }

    /// Multimedia keyboard: play/pause, stop, next/previous marker.
    /// Returns true when the key was handled.
    pub(crate) fn handle_media_key(&mut self, ctx: &egui::Context, key: egui::Key) -> bool {
        if !self.dialog_state.prefs.multimedia_keyboard {
            return false;
        }
        let Some(action) = media_key_action(&format!("{key:?}")) else {
            return false;
        };
        match action {
            MediaAction::PlayPause => self.toggle_play(),
            MediaAction::Stop => self.act(ctx, "transport.stop"),
            MediaAction::Next => self.act(ctx, "nav.next_marker"),
            MediaAction::Previous => self.act(ctx, "nav.prev_marker"),
        }
        true
    }

    /// Insert a marker (`region=false`) or region/CD marker at
    /// `beat`, prompting for a name first when the preference is on.
    /// Toggling an existing marker off never prompts.
    pub(crate) fn request_marker(&mut self, region: bool, beat: f32) {
        if !beat.is_finite() {
            self.status = "Marker position is not finite".into();
            return;
        }
        let beat = beat.clamp(0.0, 10_000_000.0);
        let exists = if region {
            self.cd_markers.contains(&beat)
        } else {
            self.markers.contains(&beat)
        };
        if !exists && self.dialog_state.prefs.prompt_region_marker_names {
            let n = if region {
                self.cd_markers.len() + 1
            } else {
                self.markers.len() + 1
            };
            self.wire.marker_prompt = Some(MarkerPrompt {
                region,
                beat,
                name: format!("{} {n}", if region { "Region" } else { "Marker" }),
            });
            self.wire.marker_prompt_focused = false;
            return;
        }
        self.add_marker_named(region, beat, "");
    }

    pub(crate) fn add_marker_named(&mut self, region: bool, beat: f32, name: &str) {
        if !beat.is_finite() {
            return;
        }
        let beat = beat.clamp(0.0, 10_000_000.0);
        let name: String = name.chars().take(256).collect();
        let name = name.as_str();
        self.push_undo_labeled(if region {
            "Insert Region"
        } else {
            "Insert Marker"
        });
        if region {
            Self::add_marker_to(&mut self.cd_markers, beat);
            self.wire.region_names.retain(|(b, _)| *b != beat);
            if !name.trim().is_empty() && self.cd_markers.contains(&beat) {
                self.wire.region_names.push((beat, name.trim().to_string()));
            }
            self.status = if name.trim().is_empty() {
                format!("{} region/CD markers", self.cd_markers.len())
            } else {
                format!("Region \"{}\" at beat {beat:.1}", name.trim())
            };
        } else {
            Self::add_marker_to(&mut self.markers, beat);
            self.wire.marker_names.retain(|(b, _)| *b != beat);
            if !name.trim().is_empty() && self.markers.contains(&beat) {
                self.wire.marker_names.push((beat, name.trim().to_string()));
            }
            self.status = if name.trim().is_empty() {
                format!("{} markers", self.markers.len())
            } else {
                format!("Marker \"{}\" at beat {beat:.1}", name.trim())
            };
        }
    }

    /// Name prompt dialog for marker/region insertion.
    pub(crate) fn marker_prompt_ui(&mut self, ctx: &egui::Context) {
        if self.wire.marker_prompt.is_none() {
            return;
        }
        let mut open = true;
        let mut confirm = false;
        let mut cancel = false;
        let title = if self.wire.marker_prompt.as_ref().is_some_and(|p| p.region) {
            "Insert Region"
        } else {
            "Insert Marker"
        };
        gui_dialogs::DialogWindow::new(title)
            .open(&mut open)
            .resizable(false)
            .modal(true)
            .default_width(340.0)
            .help(true)
            .show(ctx, |ui| {
                gui_dialogs::style_dialog_ui(ui);
                if let Some(prompt) = &mut self.wire.marker_prompt {
                    ui.horizontal(|ui| {
                        ui.label("Name:");
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut prompt.name)
                                .desired_width(220.0)
                                .min_size(egui::vec2(220.0, 21.0))
                                .char_limit(256)
                                .background_color(super::gui_theme::palette().field_bg),
                        );
                        // Focus once per prompt. Requesting focus
                        // every frame stole it back from the
                        // buttons and made Enter (which surrenders
                        // focus) never register as lost_focus, so
                        // neither Enter nor Esc worked here.
                        if !self.wire.marker_prompt_focused {
                            resp.request_focus();
                            self.wire.marker_prompt_focused = true;
                        }
                    });
                    ui.weak(format!("At beat {:.1}", prompt.beat));
                }
                ui.add_space(6.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if gui_dialogs::dialog_button(ui, "Cancel").clicked() {
                        cancel = true;
                    }
                    if gui_dialogs::dialog_button(ui, "OK").clicked() {
                        confirm = true;
                    }
                });
            });
        if !confirm && !cancel && open {
            if gui_dialogs::esc_pressed_unconditional(ctx) {
                cancel = true;
            } else if gui_dialogs::enter_pressed_unconditional(ctx) {
                confirm = true;
            }
        }
        if confirm {
            if let Some(prompt) = self.wire.marker_prompt.take() {
                self.add_marker_named(prompt.region, prompt.beat, &prompt.name);
            }
            self.wire.marker_prompt_focused = false;
        } else if cancel || !open {
            self.wire.marker_prompt = None;
            self.wire.marker_prompt_focused = false;
            self.status = "Marker insertion cancelled".into();
        }
    }

    /// Send bytes to a MIDI output port (`None` = first port),
    /// opening and caching the connection. Errors surface once per
    /// port in the status line instead of every tick.
    pub(crate) fn send_midi(&mut self, port: Option<&str>, bytes: &[u8]) {
        let key = port.unwrap_or("").to_string();
        if !self.wire.midi_outs.contains_key(&key) {
            match alkali_midi::MidiOut::open(port) {
                Ok(out) => {
                    self.wire.midi_outs.insert(key.clone(), out);
                }
                Err(e) => {
                    if self.wire.midi_out_error_shown.insert(key.clone()) {
                        self.status =
                            format!("MIDI output {}: {e}", port.unwrap_or("(first port)"));
                    }
                    return;
                }
            }
        }
        if let Some(out) = self.wire.midi_outs.get_mut(&key) {
            if let Err(e) = out.send(bytes) {
                self.wire.midi_outs.remove(&key);
                if self.wire.midi_out_error_shown.insert(key) {
                    self.status = format!("MIDI output send failed: {e}");
                }
            }
        }
    }

    /// Ports that should receive MIDI clock/start/stop: the MIDI-tab
    /// output when clock generation is on, plus the Sync-tab clock
    /// device when set (deduplicated).
    pub(crate) fn clock_ports(&self) -> Vec<Option<String>> {
        let fx = self.dialog_state.prefs.effects();
        let mut ports: Vec<Option<String>> = Vec::new();
        if fx.generate_midi_clock {
            ports.push(fx.midi_out.clone());
        }
        if let Some(device) = &fx.sync.generate_clock_device {
            let entry = Some(device.clone());
            if !ports.contains(&entry) {
                ports.push(entry);
            }
        }
        ports
    }

    /// Playback started at `start_beat`: send start/continue to the
    /// clock ports and the MTC trigger (full-frame locate + start)
    /// to the Sync trigger device at its frame rate.
    pub(crate) fn on_playback_started(&mut self, start_beat: f32) {
        let fx = self.dialog_state.prefs.effects();
        let transport = if start_beat <= 0.01 {
            alkali_midi::MIDI_START
        } else {
            alkali_midi::MIDI_CONTINUE
        };
        for port in self.clock_ports() {
            self.send_midi(port.as_deref(), &[transport]);
        }
        if let Some(device) = &fx.sync.trigger_device {
            let seconds = beat_to_seconds(&self.play_markers, self.bpm, start_beat);
            let frame = alkali_midi::mtc_full_frame(seconds, fx.sync.trigger_frame_rate as f64);
            self.send_midi(Some(device), &frame);
            self.send_midi(Some(device), &[transport]);
        }
        self.wire.clock_last_tick = alkali_midi::clock_ticks_due(start_beat as f64);
        let fps = fx.sync.generate_frame_rate as f64;
        let seconds = beat_to_seconds(&self.play_markers, self.bpm, start_beat);
        self.wire.mtc_last_piece = if seconds.is_finite() && fps.is_finite() {
            (seconds * fps * 4.0).floor() as i64
        } else {
            0
        };
    }

    pub(crate) fn on_playback_stopped(&mut self) {
        for port in self.clock_ports() {
            self.send_midi(port.as_deref(), &[alkali_midi::MIDI_STOP]);
        }
        let fx = self.dialog_state.prefs.effects();
        if let Some(device) = &fx.sync.trigger_device {
            self.send_midi(Some(device), &[alkali_midi::MIDI_STOP]);
        }
        self.stop_surround_players();
    }

    /// Per-frame clock/MTC generation while playing: 24-ppqn clock
    /// ticks to the clock ports, MTC quarter-frames to the Sync
    /// generate device at its frame rate. Catch-up is capped so a
    /// stall cannot flood the port.
    pub(crate) fn poll_sync_generation(&mut self) {
        if self.player.is_none() {
            return;
        }
        let fx = self.dialog_state.prefs.effects();
        let beat = self.playhead_beat() as f64;
        let ports = self.clock_ports();
        if !ports.is_empty() {
            let due = alkali_midi::clock_ticks_due(beat);
            let send = due.saturating_sub(self.wire.clock_last_tick).clamp(0, 96);
            for _ in 0..send {
                for port in &ports {
                    self.send_midi(port.as_deref(), &[alkali_midi::MIDI_CLOCK]);
                }
            }
            if due > self.wire.clock_last_tick {
                self.wire.clock_last_tick = due;
            }
        }
        if let Some(device) = &fx.sync.generate_timecode_device {
            let fps = fx.sync.generate_frame_rate as f64;
            let seconds = beat_to_seconds(&self.play_markers, self.bpm, beat as f32);
            let piece_due = if seconds.is_finite() && fps.is_finite() {
                (seconds * fps * 4.0).floor() as i64
            } else {
                self.wire.mtc_last_piece
            };
            let send = piece_due
                .saturating_sub(self.wire.mtc_last_piece)
                .clamp(0, 32);
            for i in 0..send {
                let piece = self.wire.mtc_last_piece.saturating_add(1 + i).rem_euclid(8) as u8;
                let msg = alkali_midi::mtc_quarter_frame(seconds, fps, piece);
                self.send_midi(Some(device), &msg);
            }
            if piece_due > self.wire.mtc_last_piece {
                self.wire.mtc_last_piece = piece_due;
            }
        }
    }

    /// MIDI thru: forward parsed input events to the selected
    /// output port when the MIDI-tab thru preference is on.
    pub(crate) fn midi_thru(&mut self, events: &[alkali_midi::MidiInputEvent]) {
        let fx = self.dialog_state.prefs.effects();
        if !fx.midi_thru || !fx.enable_realtime_midi {
            return;
        }
        for event in events {
            let bytes = alkali_midi::encode_midi_event(event);
            self.send_midi(fx.midi_out.as_deref(), &bytes);
        }
    }

    /// Rescan PATH for known external editors (detect-external-
    /// editors preference). Cheap enough to run on prefs apply.
    pub(crate) fn refresh_detected_editors(&mut self) {
        self.wire.editors_scanned = true;
        if !self.dialog_state.prefs.detect_external_editors {
            self.wire.detected_editors.clear();
            return;
        }
        let path_var = std::env::var("PATH").unwrap_or_default();
        self.wire.detected_editors = detect_editors_in_path(&path_var, |candidate| {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::metadata(candidate)
                    .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
                    .unwrap_or(false)
            }
            #[cfg(not(unix))]
            {
                std::fs::metadata(candidate)
                    .map(|m| {
                        m.is_file()
                            && candidate
                                .extension()
                                .and_then(|e| e.to_str())
                                .is_some_and(|e| {
                                    matches!(
                                        e.to_ascii_lowercase().as_str(),
                                        "exe" | "bat" | "cmd" | "com"
                                    )
                                })
                    })
                    .unwrap_or(false)
            }
        });
    }

    /// All editing apps for menus: configured slots first, then
    /// detected editors not already configured.
    pub(crate) fn editing_apps_all(&mut self) -> Vec<(String, String)> {
        if !self.wire.editors_scanned {
            self.refresh_detected_editors();
        }
        let mut apps = self.dialog_state.prefs.editing_app_list();
        for (name, program) in &self.wire.detected_editors {
            if !apps.iter().any(|(_, p)| p == program) {
                apps.push((name.clone(), program.clone()));
            }
        }
        apps
    }

    pub(crate) fn launch_editor(&mut self, app_name: &str, program: &str, path: &str) {
        let Some((exe, args)) = parse_editor_program(program) else {
            self.status = format!("Editing app {app_name}: empty program");
            return;
        };
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        match std::process::Command::new(exe)
            .args(&args)
            .arg(path)
            .spawn()
        {
            Ok(_) => self.status = format!("Opened {path} in {app_name}"),
            Err(e) => self.status = format!("Open in {app_name} failed: {e}"),
        }
    }

    /// Preview one or more Explorer files. With browser multi-
    /// preview on, several selected files play together (each
    /// conformed to tempo/key, summed); with it off, only the
    /// first/selected file plays.
    pub(crate) fn preview_media_multi(&mut self, paths: &[String]) {
        if paths.is_empty() {
            return;
        }
        if !self.dialog_state.prefs.browser_multi_preview || paths.len() == 1 {
            self.preview_media(&paths[0]);
            return;
        }
        let buffers: Vec<Vec<f32>> = paths
            .iter()
            .filter_map(|p| self.preview_samples(p))
            .collect();
        if buffers.is_empty() {
            self.status = "Preview: no loadable files in selection".into();
            return;
        }
        let count = buffers.len();
        let mixed = mix_preview_samples(&buffers);
        self.play_preview_samples(mixed, false, &format!("Previewing {count} files together"));
    }

    /// New blank track of the Editing-tab default kind.
    pub(crate) fn add_default_track(&mut self) {
        let kind = self.dialog_state.prefs.default_track_kind.clone();
        self.push_undo_labeled("Add Track");
        let colors = [
            [89, 115, 168],
            [124, 52, 65],
            [89, 156, 168],
            [93, 65, 129],
            [51, 137, 124],
        ];
        let color = colors[self.tracks.len() % colors.len()];
        let name = format!("Track {}", self.tracks.len() + 1);
        let mut track = blank_track(&name, &kind, color);
        if kind == "midi" {
            track.midi_channel = 0;
        }
        if let Some(volume) = self.default_track_volume {
            track.volume = volume;
        }
        track.quick_fade = self.dialog_state.prefs.quick_fade_edges;
        self.tracks.push(track);
        self.current_track = self.tracks.len() - 1;
        self.status = format!("{kind} track added");
    }

    pub(crate) fn stop_surround_players(&mut self) {
        self.wire.rear_player = None;
        self.wire.center_player = None;
    }

    /// Surround device routing: when the project is 5.1, open the
    /// rear (Ls/Rs) and centre/LFE pairs on their Audio-tab devices
    /// alongside the front player. Returns a status note. The pairs
    /// play the rendered surround mix from `start_beat`; live edits
    /// swap only the front graph, so rear/centre restart on the
    /// next play (device clocks also drift independently — the
    /// reference had the same constraint with separate devices).
    pub(crate) fn start_surround_players(&mut self, start_beat: f32) -> Option<String> {
        self.stop_surround_players();
        if !self.master_bus_surround {
            return None;
        }
        let fx = self.dialog_state.prefs.effects();
        if fx.rear_device.is_none() && fx.center_lfe_device.is_none() {
            return Some("5.1: rear/centre devices not assigned".into());
        }
        let samples6 = self.render_surround();
        let start_frame = (beat_to_seconds(&self.play_markers, self.bpm, start_beat) * SR as f64)
            .max(0.0) as usize;
        let ring = self.ring_frames();
        let mut notes = Vec::new();
        let mut open_pair = |device: &Option<String>,
                             ch_a: usize,
                             ch_b: usize,
                             label: &str|
         -> Option<alkali_engine::StreamingPlayer> {
            let device = device.as_ref()?;
            let pair = surround_channel_pair(&samples6, ch_a, ch_b, start_frame);
            let settings = alkali_engine::AudioSettings {
                output_device: Some(device.clone()),
                input_device: None,
                sample_rate: Some(fx.sample_rate),
                buffer_frames: Some(fx.buffer_frames),
            };
            let mut frame = 0usize;
            match alkali_engine::StreamingPlayer::start_with_settings(
                &settings,
                ring,
                move |_rate| {
                    move |out: &mut [f32]| {
                        for s in out.iter_mut() {
                            *s = pair.get(frame).copied().unwrap_or(0.0);
                            frame += 1;
                        }
                    }
                },
            ) {
                Ok(player) => {
                    notes.push(format!("{label} -> {device}"));
                    Some(player)
                }
                Err(e) => {
                    notes.push(format!("{label} device {device} unavailable: {e}"));
                    None
                }
            }
        };
        self.wire.rear_player = open_pair(&fx.rear_device, 4, 5, "Rear");
        self.wire.center_player = open_pair(&fx.center_lfe_device, 2, 3, "Centre/LFE");
        (!notes.is_empty()).then(|| notes.join("; "))
    }

    /// Per-frame wiring poll: focus transitions, playback
    /// start/stop edges for clock generation, sync generation.
    pub(crate) fn poll_wire(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| i.focused);
        if self.wire.was_focused == Some(true) && !focused {
            self.on_focus_lost();
        }
        self.wire.was_focused = Some(focused);

        let playing = self.player.is_some();
        if playing && !self.wire.was_playing {
            let start = self.play_offset_beat;
            self.on_playback_started(start);
        } else if !playing && self.wire.was_playing {
            self.on_playback_stopped();
        }
        self.wire.was_playing = playing;
        if playing {
            self.poll_sync_generation();
        }
        if self.player.is_none()
            && (self.wire.rear_player.is_some() || self.wire.center_player.is_some())
        {
            self.stop_surround_players();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_key_names_map_to_transport() {
        assert_eq!(media_key_action("F13"), Some(MediaAction::PlayPause));
        assert_eq!(media_key_action("MediaStop"), Some(MediaAction::Stop));
        assert_eq!(media_key_action("XF86AudioNext"), Some(MediaAction::Next));
        assert_eq!(media_key_action("BrowserBack"), Some(MediaAction::Previous));
        assert_eq!(media_key_action("Space"), None);
    }

    #[test]
    fn detect_editors_scans_path() {
        // Absolute directories on every platform: Windows rejects
        // Unix-style `/usr/bin` entries as non-absolute.
        let tools_dir = std::env::temp_dir().join("alkali-path-tools");
        let bin_dir = std::env::temp_dir().join("alkali-path-bin");
        let path_var = std::env::join_paths([&bin_dir, &tools_dir])
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let audacity = tools_dir.join("audacity").to_string_lossy().into_owned();
        let vlc = bin_dir.join("vlc").to_string_lossy().into_owned();
        let found = detect_editors_in_path(&path_var, |p| {
            p == tools_dir.join("audacity") || p == bin_dir.join("vlc")
        });
        assert_eq!(
            found,
            vec![("Audacity".to_string(), audacity), ("VLC".to_string(), vlc)]
        );
    }

    #[test]
    fn undo_labels_from_diff() {
        let before =
            r#"{"bpm":120.0,"tracks":[{"name":"A","events":[],"fx_delay_mix":0.0}],"markers":[]}"#;
        let drawn = r#"{"bpm":120.0,"tracks":[{"name":"A","events":[{"start":0.0,"length":8.0}],"fx_delay_mix":0.0}],"markers":[]}"#;
        assert_eq!(undo_label_from_diff(before, drawn), "Draw Event");
        let fx =
            r#"{"bpm":120.0,"tracks":[{"name":"A","events":[],"fx_delay_mix":0.4}],"markers":[]}"#;
        assert_eq!(undo_label_from_diff(before, fx), "FX Parameter Change");
        let marker = r#"{"bpm":120.0,"tracks":[{"name":"A","events":[],"fx_delay_mix":0.0}],"markers":[4.0]}"#;
        assert_eq!(undo_label_from_diff(before, marker), "Insert Marker");
        assert_eq!(undo_label_from_diff(before, before), "Edit");
    }

    #[test]
    fn multi_preview_mix_and_surround_pairs() {
        let mixed = mix_preview_samples(&[vec![1.0, 0.0], vec![1.0, 2.0, 3.0]]);
        assert_eq!(mixed.len(), 3);
        assert!((mixed[0] - std::f32::consts::SQRT_2).abs() < 1e-6);
        let six: Vec<f32> = (0..12).map(|i| i as f32).collect();
        assert_eq!(surround_channel_pair(&six, 4, 5, 1), vec![10.0, 11.0]);
        assert_eq!(
            surround_channel_pair(&six, 2, 3, 0),
            vec![2.0, 3.0, 8.0, 9.0]
        );
    }

    #[test]
    fn fx_undo_respects_preference_and_coalesces() {
        let mut app = AlkaliApp::default();
        app.dialog_state.prefs.undo_for_fx_params = false;
        assert!(app.fx_frame_capture().is_none());
        app.tracks[0].fx_delay_mix = 0.5;
        assert!(!app.fx_frame_finish(None, true));
        assert!(app.undo_stack.is_empty());

        app.dialog_state.prefs.undo_for_fx_params = true;
        let capture = app.fx_frame_capture();
        app.tracks[0].fx_delay_mix = 0.7;
        assert!(app.fx_frame_finish(capture, true));
        assert_eq!(app.undo_stack.len(), 1);
        assert_eq!(
            app.undo_action_label().as_deref(),
            Some("FX Parameter Change")
        );
        // Same gesture: no second point; after release, a new one.
        let capture = app.fx_frame_capture();
        app.tracks[0].fx_delay_mix = 0.8;
        assert!(!app.fx_frame_finish(capture, true));
        assert_eq!(app.undo_stack.len(), 1);
        let capture = app.fx_frame_capture();
        assert!(!app.fx_frame_finish(capture, false));
        let capture = app.fx_frame_capture();
        app.tracks[0].fx_delay_mix = 0.9;
        assert!(app.fx_frame_finish(capture, true));
        assert_eq!(app.undo_stack.len(), 2);
    }

    #[test]
    fn marker_prompt_and_names() {
        let mut app = AlkaliApp::default();
        app.dialog_state.prefs.prompt_region_marker_names = true;
        app.request_marker(false, 4.0);
        assert!(app.markers.is_empty(), "prompt defers insertion");
        let prompt = app.wire.marker_prompt.take().unwrap();
        app.add_marker_named(prompt.region, prompt.beat, "Chorus");
        assert_eq!(app.markers, vec![4.0]);
        assert_eq!(app.wire.marker_names, vec![(4.0, "Chorus".to_string())]);
        // Prompt off: inserts immediately.
        app.dialog_state.prefs.prompt_region_marker_names = false;
        app.request_marker(true, 8.0);
        assert_eq!(app.cd_markers, vec![8.0]);
    }

    #[test]
    fn default_track_kind_and_quick_fade_and_ring() {
        let mut app = AlkaliApp::default();
        app.dialog_state.prefs.default_track_kind = "oneshot".into();
        let before = app.tracks.len();
        app.add_default_track();
        assert_eq!(app.tracks.len(), before + 1);
        assert_eq!(app.tracks[before].kind, "oneshot");

        app.dialog_state.prefs.quick_fade_edges = true;
        app.dialog_state.prefs.quick_fade_ms = 10;
        assert_eq!(app.quick_fade_frames(&app.tracks[0].clone()), 441);
        app.dialog_state.prefs.quick_fade_edges = false;
        assert_eq!(app.quick_fade_frames(&app.tracks[0].clone()), 0);

        app.dialog_state.prefs.buffer_seconds = 0.5;
        app.dialog_state.prefs.sample_rate = 48_000;
        assert_eq!(app.ring_frames(), 24_000);
    }
    #[test]
    fn adversarial_wire_helpers() {
        // Relative PATH entries are never searched.
        let path_var = std::env::join_paths([".", "relative/bin", "/usr/bin"])
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let found = detect_editors_in_path(&path_var, |_| true);
        assert!(
            found
                .iter()
                .all(|(_, program)| program.starts_with("/usr/bin/")),
            "{found:?}"
        );
        // Editor program parsing keeps spaced paths whole.
        assert_eq!(parse_editor_program(""), None);
        assert_eq!(parse_editor_program("   "), None);
        assert_eq!(
            parse_editor_program("audacity --flag"),
            Some(("audacity".to_string(), vec!["--flag".to_string()]))
        );
        let dir = std::env::temp_dir().join(format!("alkali-editor-space-{}", std::process::id()));
        let spaced = dir.join("my editor");
        std::fs::create_dir_all(&spaced).unwrap();
        let exe = spaced.join("edit");
        std::fs::write(&exe, b"#!/bin/sh\n").unwrap();
        assert_eq!(
            parse_editor_program(&exe.to_string_lossy()),
            Some((exe.to_string_lossy().into_owned(), Vec::new()))
        );
        let _ = std::fs::remove_dir_all(&dir);
        // NaN samples do not poison a preview mix.
        let mixed = mix_preview_samples(&[vec![f32::NAN, 1.0], vec![1.0, f32::INFINITY]]);
        assert!(mixed.iter().all(|s| s.is_finite()), "{mixed:?}");
        // Surround pair with absurd start frame is empty, not a panic.
        assert!(surround_channel_pair(&[0.0; 12], 4, 5, usize::MAX).is_empty());
        assert_eq!(surround_channel_pair(&[0.0; 12], 99, 99, 0).len(), 4);
        // Marker beats are sanitised.
        let mut app = AlkaliApp::default();
        app.dialog_state.prefs.prompt_region_marker_names = false;
        app.request_marker(false, f32::NAN);
        assert!(app.markers.iter().all(|b| b.is_finite()));
        app.request_marker(false, f32::INFINITY);
        assert!(app.markers.iter().all(|b| b.is_finite()));
        // Undo label on absurd JSON does not parse it.
        let huge = " ".repeat(8_000_001);
        assert_eq!(undo_label_from_diff(&huge, "{}"), "Edit");
    }
}
