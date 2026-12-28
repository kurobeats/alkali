//! M2 timeline UI: paint / erase / select on a beat grid, loop-painting style.
//! Tracks hold painted events (start beat, length beats); the demo
//! loops are conformed to project tempo/key on render.

use eframe::egui;
use serde::{Deserialize, Serialize};

use crate::{bass, chords, conform, drums, paint_into, SR};
use alkali_audiofile::{read_wav, write_wav, Wav};

const TOTAL_BEATS: f32 = 64.0;
const LOOP_BEATS: f32 = 8.0;

type Stem = (f32, f32, Vec<f32>);

#[derive(Clone, Copy, PartialEq)]
enum EnvMode {
    None,
    Volume,
    Pan,
    Automation,
    Surround,
}

#[derive(Clone, Copy, PartialEq)]
enum Tool {
    Paint,
    Erase,
    Select,
}

#[derive(Clone, Serialize, Deserialize)]
struct Track {
    name: String,
    color: [u8; 3],
    muted: bool,
    solo: bool,
    /// (start_beat, length_beats)
    events: Vec<(f32, f32)>,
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
    /// Step-recorded notes (start_beat, pitch) for MIDI tracks.
    #[serde(default)]
    step_notes: Vec<(f32, u8)>,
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
    vca_group: u32,
    #[serde(default)]
    playlists: Vec<Vec<(f32, f32)>>,
    #[serde(default)]
    surround_env: Vec<(f32, f32)>,
    #[serde(default)]
    sidechain_from: i32,
    #[serde(default = "default_loop_beats")]
    loop_beats: f32,
    #[serde(default)]
    active_playlist: usize,
}

fn default_volume() -> f32 {
    1.0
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
}

pub struct AlkaliApp {
    bpm: f64,
    key_shift: f64,
    tool: Tool,
    tracks: Vec<Track>,
    selected: Option<(usize, usize)>,
    drag_start: Option<(usize, f32)>,
    status: String,
    player: Option<alkali_engine::Player>,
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
    /// Tempo envelope points (beat, bpm multiplier).
    tempo_env: Vec<(f32, f32)>,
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
}

impl Default for AlkaliApp {
    fn default() -> Self {
        Self {
            bpm: 120.0,
            key_shift: 0.0,
            tool: Tool::Paint,
            tracks: vec![
                Track {
                    name: "Chords (Am)".into(),
                    source: "chords".into(),
                    volume: 1.0,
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
                    vca_group: 0,
                    playlists: vec![],
                    active_playlist: 0,
                    surround_env: vec![],
                    sidechain_from: -1,
                    loop_beats: 8.0,
                    color: [90, 140, 220],
                    muted: false,
                    solo: false,
                    events: vec![(0.0, 32.0)],
                },
                Track {
                    name: "Drums".into(),
                    source: "drums".into(),
                    volume: 1.0,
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
                    vca_group: 0,
                    playlists: vec![],
                    active_playlist: 0,
                    surround_env: vec![],
                    sidechain_from: -1,
                    loop_beats: 8.0,
                    color: [220, 120, 80],
                    muted: false,
                    solo: false,
                    events: vec![(8.0, 24.0)],
                },
                Track {
                    name: "Bass (A)".into(),
                    source: "bass".into(),
                    volume: 1.0,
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
                    vca_group: 0,
                    playlists: vec![],
                    active_playlist: 0,
                    surround_env: vec![],
                    sidechain_from: -1,
                    loop_beats: 8.0,
                    color: [110, 200, 130],
                    muted: false,
                    solo: false,
                    events: vec![(16.0, 16.0)],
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
            env_mode: EnvMode::Volume,
            ripple: false,
            video_path: String::new(),
            time_sig_num: 4,
            tempo_env: vec![],
            key_env: vec![],
            undo_stack: vec![],
            redo_stack: vec![],
            markers: vec![],
            metronome: false,
            last_autosave: std::time::Instant::now(),
            editor_params: vec![],
            light_theme: false,
            vca_gains: [1.0; 4],
            show_timecode: false,
            punch_enabled: false,
            goto_beat: String::new(),
            grid_snap: 1.0,
            show_mixer: false,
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
        }
    }
}

fn default_gain() -> f32 {
    1.0
}
fn default_loop_beats() -> f32 {
    8.0
}
fn snap(beat: f32) -> f32 {
    beat.round().clamp(0.0, TOTAL_BEATS)
}
fn snap_grid(beat: f32, grid: f32) -> f32 {
    let g = grid.max(0.05);
    ((beat / g).round() * g).clamp(0.0, TOTAL_BEATS)
}

impl AlkaliApp {
    fn render_mix(&self) -> Vec<f32> {
        self.render_mix_stems().0
    }

    /// Mix plus per-track stereo contributions with surround position,
    /// for the 5.1 render.
    fn render_mix_stems(&self) -> (Vec<f32>, Vec<Stem>) {
        let total_beats = TOTAL_BEATS as f64;
        let frames = (total_beats * 60.0 / self.bpm * SR as f64) as usize;
        let mut mix = vec![0.0f32; frames * 2];
        let any_solo = self.tracks.iter().any(|t| t.solo);
        let mut bus = vec![0.0f32; mix.len()];
        let mut stems: Vec<(f32, f32, Vec<f32>)> = Vec::new();
        for track in self.tracks.iter() {
            let before = mix.clone();
            if track.muted || (any_solo && !track.solo) {
                continue;
            }
            if track.kind == "midi" {
                let Some(midi) = std::fs::read(&track.source)
                    .ok()
                    .and_then(|b| alkali_midi::parse_smf(&b))
                else {
                    continue;
                };
                let mut stem = vec![0.0f32; mix.len()];
                if !track.step_notes.is_empty() {
                    let notes: Vec<alkali_midi::Note> = track
                        .step_notes
                        .iter()
                        .map(|(beat, pitch)| alkali_midi::Note {
                            start_beat: *beat as f64,
                            length_beats: 0.5,
                            pitch: *pitch,
                            velocity: 100,
                            channel: 0,
                        })
                        .collect();
                    let audio = alkali_midi::render(&notes, self.bpm, SR, TOTAL_BEATS as f64);
                    for (s, a) in stem.iter_mut().zip(audio.iter()) {
                        *s += a;
                    }
                }
                for &(start, len) in &track.events {
                    let notes: Vec<alkali_midi::Note> = midi
                        .notes
                        .iter()
                        .filter(|n| n.start_beat < len as f64)
                        .map(|n| alkali_midi::Note {
                            start_beat: n.start_beat + start as f64,
                            ..*n
                        })
                        .collect();
                    let audio = alkali_midi::render(&notes, self.bpm, SR, TOTAL_BEATS as f64);
                    for (s, a) in stem.iter_mut().zip(audio.iter()) {
                        *s += a;
                    }
                }
                alkali_engine::fx::process(
                    &mut stem,
                    SR,
                    &alkali_engine::fx::FxParams {
                        cutoff_hz: track.fx_cutoff,
                        delay_seconds: (60.0 / self.bpm * 0.75) as f32,
                        delay_mix: track.fx_delay_mix,
                        delay_feedback: 0.35,
                        reverb_mix: track.fx_reverb_mix,
                    },
                );
                let frames_per_beat = SR as f64 * 60.0 / self.bpm;
                for f in 0..mix.len() / 2 {
                    let beat = (f as f64 / frames_per_beat) as f32;
                    let gain = track.volume
                        * self.vca_gains[(track.vca_group as usize).min(3)]
                        * env_at(&track.vol_env, beat, 1.0);
                    let pan = env_at(&track.pan_env, beat, 0.0).clamp(-1.0, 1.0);
                    let angle = (pan + 1.0) * std::f32::consts::FRAC_PI_4;
                    let l = stem[f * 2] * gain * angle.cos() * std::f32::consts::SQRT_2;
                    let r = stem[f * 2 + 1] * gain * angle.sin() * std::f32::consts::SQRT_2;
                    mix[f * 2] += l;
                    mix[f * 2 + 1] += r;
                    bus[f * 2] += l * track.bus_send;
                    bus[f * 2 + 1] += r * track.bus_send;
                }
                stems.push((
                    track.surround_x,
                    track.surround_y,
                    mix.iter().zip(before.iter()).map(|(a, b)| a - b).collect(),
                ));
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
            let mut conformed = conform(&wav, self.bpm, self.key_shift);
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
            for &(start, len) in &track.events {
                paint_into(
                    &mut stem,
                    &conformed,
                    start as f64,
                    (start + len) as f64,
                    0.9 * track.clip_gain,
                    self.bpm,
                );
            }
            alkali_engine::fx::process(
                &mut stem,
                SR,
                &alkali_engine::fx::FxParams {
                    cutoff_hz: track.fx_cutoff,
                    delay_seconds: (60.0 / self.bpm * 0.75) as f32,
                    delay_mix: track.fx_delay_mix,
                    delay_feedback: 0.35,
                    reverb_mix: track.fx_reverb_mix,
                },
            );
            alkali_engine::fx2::process(
                &mut stem,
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
                &mut stem,
                SR,
                &alkali_engine::fx3::Fx3Params {
                    phaser_mix: track.fx_phaser,
                    ring_mix: track.fx_ring,
                    autopan_depth: track.fx_autopan,
                    invert: track.invert,
                    dc_remove: true,
                },
            );
            alkali_engine::conv::process(&mut stem, SR, track.fx_conv, 1.2);
            if !track.plugin_id.is_empty() {
                let frames_per_beat = SR as f64 * 60.0 / self.bpm;
                let points: Vec<(usize, f64)> = track
                    .auto_env
                    .iter()
                    .map(|(beat, v)| ((*beat as f64 * frames_per_beat) as usize, *v as f64))
                    .collect();
                let automation = if points.is_empty() {
                    None
                } else {
                    Some((track.auto_param, points.as_slice()))
                };
                if let Ok(processed) = alkali_plugins::process_stereo_automated(
                    &std::path::PathBuf::from(&track.plugin_path),
                    &track.plugin_id,
                    &stem,
                    SR,
                    automation,
                ) {
                    stem = processed;
                    // Delay compensation: shift back by reported latency.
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
            let frames_per_beat = SR as f64 * 60.0 / self.bpm;
            for f in 0..mix.len() / 2 {
                let beat = (f as f64 / frames_per_beat) as f32;
                let gain = track.volume
                    * self.vca_gains[(track.vca_group as usize).min(3)]
                    * env_at(&track.vol_env, beat, 1.0);
                let pan = env_at(&track.pan_env, beat, 0.0).clamp(-1.0, 1.0);
                // Equal-power pan law
                let angle = (pan + 1.0) * std::f32::consts::FRAC_PI_4;
                let l = stem[f * 2] * gain * angle.cos() * std::f32::consts::SQRT_2;
                let r = stem[f * 2 + 1] * gain * angle.sin() * std::f32::consts::SQRT_2;
                mix[f * 2] += l;
                mix[f * 2 + 1] += r;
                bus[f * 2] += l * track.bus_send;
                bus[f * 2 + 1] += r * track.bus_send;
            }
            stems.push((
                track.surround_x,
                track.surround_y,
                mix.iter().zip(before.iter()).map(|(a, b)| a - b).collect(),
            ));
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
            for beat in 0..TOTAL_BEATS as usize {
                let start = (beat as f64 * frames_per_beat) as usize;
                let freq = if beat % self.time_sig_num as usize == 0 {
                    2000.0
                } else {
                    1000.0
                };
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
        for s in &mut mix {
            *s = s.tanh() * 0.95;
        }
        (mix, stems)
    }

    fn toggle_play(&mut self) {
        if self.player.take().is_some() {
            self.status = "Stopped".into();
            return;
        }
        let mix = self.render_mix();
        let frames_per_beat = SR as f64 * 60.0 / self.bpm;
        let region = if self.loop_enabled {
            Some((
                (self.loop_region.0 as f64 * frames_per_beat) as usize,
                (self.loop_region.1 as f64 * frames_per_beat) as usize,
            ))
        } else {
            None
        };
        match alkali_engine::play_buffer(mix, SR, region) {
            Ok(p) => {
                self.player = Some(p);
                self.status = "Playing (Space/Esc stops, Q toggles loop)".into();
            }
            Err(e) => self.status = format!("Playback unavailable: {e}"),
        }
    }

    /// 5.1 render: each track placed by its surround X/Y with
    /// constant-power gains to L/R/Ls/Rs, centre from front-centre
    /// proximity, LFE fed a lowpassed sum.
    fn render_surround(&self) -> Vec<f32> {
        let (mix, stems) = self.render_mix_stems();
        let frames = mix.len() / 2;
        let mut out = vec![0.0f32; frames * 6];
        for (x, y, stem) in &stems {
            // Constant-power gains: front/rear from Y, left/right from X.
            let front = ((1.0 - y) / 2.0).sqrt();
            let rear = ((1.0 + y) / 2.0).sqrt();
            let left = ((1.0 - x) / 2.0).sqrt();
            let right = ((1.0 + x) / 2.0).sqrt();
            let centre = front * (1.0 - x.abs()) * 0.7;
            let mut lp = 0.0f32;
            for f in 0..frames {
                let l = stem[f * 2];
                let r = stem[f * 2 + 1];
                let mono = (l + r) * 0.5;
                lp += 0.02 * (mono - lp);
                out[f * 6] += l * front * left * std::f32::consts::SQRT_2;
                out[f * 6 + 1] += r * front * right * std::f32::consts::SQRT_2;
                out[f * 6 + 2] += mono * centre;
                out[f * 6 + 3] += lp * 0.8;
                out[f * 6 + 4] += l * rear * left * std::f32::consts::SQRT_2;
                out[f * 6 + 5] += r * rear * right * std::f32::consts::SQRT_2;
            }
        }
        for s in &mut out {
            *s = s.tanh() * 0.95;
        }
        out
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

    fn snapshot(&self) -> String {
        let project = Project {
            bpm: self.bpm,
            key_shift: self.key_shift,
            tracks: self.tracks.clone(),
        };
        serde_json::to_string(&project).unwrap_or_default()
    }
    fn restore(&mut self, s: &str) {
        if let Ok(p) = serde_json::from_str::<Project>(s) {
            self.bpm = p.bpm;
            self.key_shift = p.key_shift;
            self.tracks = p.tracks;
            self.selected = None;
        }
    }
    fn push_undo(&mut self) {
        self.undo_stack.push(self.snapshot());
        if self.undo_stack.len() > 100 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    fn save(&mut self) {
        let project = Project {
            bpm: self.bpm,
            key_shift: self.key_shift,
            tracks: self.tracks.clone(),
        };
        match serde_json::to_string_pretty(&project)
            .map_err(|e| e.to_string())
            .and_then(|s| std::fs::write("alkali-project.json", s).map_err(|e| e.to_string()))
        {
            Ok(()) => self.status = "Saved alkali-project.json".into(),
            Err(e) => self.status = format!("Save failed: {e}"),
        }
    }

    fn load(&mut self) {
        match std::fs::read_to_string("alkali-project.json")
            .map_err(|e| e.to_string())
            .and_then(|s| serde_json::from_str::<Project>(&s).map_err(|e| e.to_string()))
        {
            Ok(p) => {
                self.bpm = p.bpm;
                self.key_shift = p.key_shift;
                self.tracks = p.tracks;
                self.selected = None;
                self.status = "Loaded alkali-project.json".into();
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
        path => std::fs::read(path).ok().and_then(|b| read_wav(&b).ok()),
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
    track.events = vec![(0.0, TOTAL_BEATS)];
}

fn tracks_to_musicxml(tracks: &[Track], bpm: f64) -> String {
    let score_tracks: Vec<alkali_midi::ScoreTrack> = tracks
        .iter()
        .map(|tr| {
            (
                tr.name.clone(),
                tr.step_notes.iter().map(|(b, p)| (*b, 0.5, *p)).collect(),
            )
        })
        .collect();
    alkali_midi::notes_to_musicxml(&score_tracks, bpm)
}

fn audio_to_step_notes(samples: &[f32], sample_rate: u32, bpm: f64) -> Vec<(f32, u8)> {
    alkali_midi::audio_to_notes(samples, sample_rate, bpm)
        .into_iter()
        .map(|(beat, _len, pitch)| (beat, pitch))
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

impl eframe::App for AlkaliApp {
    fn ui(&mut self, root_ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &root_ui.ctx().clone();
        if self.player.is_some()
            && ((self.bpm - self.last_bpm).abs() > 0.01
                || (self.key_shift - self.last_key).abs() > 0.01)
        {
            // Live tempo/key: re-render and restart playback in place.
            self.last_bpm = self.bpm;
            self.last_key = self.key_shift;
            self.player = None;
            self.toggle_play();
            self.status = format!("Live: {:.0} BPM, key {:+.0}", self.bpm, self.key_shift);
        }
        if self.last_autosave.elapsed().as_secs() >= 60 {
            self.last_autosave = std::time::Instant::now();
            let _ = std::fs::write("alkali-autosave.json", self.snapshot());
        }
        egui::Panel::top("menu").show_inside(root_ui, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                ui.menu_button("File", |ui| {
                    if ui.button("Save project (Ctrl+S)").clicked() {
                        self.save();
                        ui.close();
                    }
                    if ui.button("Load project (Ctrl+O)").clicked() {
                        self.load();
                        ui.close();
                    }
                    if ui.button("Render WAV").clicked() {
                        self.render();
                        ui.close();
                    }
                });
                ui.menu_button("Edit", |ui| {
                    if ui.button("Undo (Ctrl+Z)").clicked() {
                        if let Some(s) = self.undo_stack.pop() {
                            self.redo_stack.push(self.snapshot());
                            self.restore(&s);
                        }
                        ui.close();
                    }
                    if ui.button("Clear undo history").clicked() {
                        self.undo_stack.clear();
                        self.redo_stack.clear();
                        ui.close();
                    }
                    if ui
                        .button("Chop selected event into 1-beat clones")
                        .clicked()
                    {
                        if let Some((ti, ei)) = self.selected {
                            self.push_undo();
                            let (start, len) = self.tracks[ti].events.remove(ei);
                            let mut b = start;
                            while b < start + len {
                                self.tracks[ti]
                                    .events
                                    .push((b, 1.0f32.min(start + len - b)));
                                b += 1.0;
                            }
                            self.status = "Chopped into 1-beat clones (chopper)".into();
                        }
                        ui.close();
                    }
                });
                ui.menu_button("View", |ui| {
                    ui.toggle_value(&mut self.show_mixer, "Mixer");
                    ui.toggle_value(&mut self.show_dock, "Dock");
                    ui.toggle_value(&mut self.show_timecode, "Timecode ruler");
                    ui.label("Grid snap (beats)");
                    ui.add(egui::Slider::new(&mut self.grid_snap, 0.25..=4.0));
                });
                ui.menu_button("Insert", |ui| {
                    if ui.button("Marker (M)").clicked() {
                        self.markers.push(0.0);
                        ui.close();
                    }
                });
                ui.menu_button("Tools", |ui| {
                    if ui.button("Go To beat...").clicked() {
                        if let Ok(beat) = self.goto_beat.parse::<f32>() {
                            self.loop_region.0 = beat.clamp(0.0, TOTAL_BEATS);
                            self.status = format!("Cursor at beat {beat}");
                        }
                        ui.close();
                    }
                });
                ui.menu_button("Options", |ui| {
                    ui.toggle_value(&mut self.show_prefs, "Preferences");
                    ui.toggle_value(&mut self.metronome, "Metronome");
                    ui.toggle_value(&mut self.punch_enabled, "Punch region");
                });
                ui.menu_button("Help", |ui| {
                    ui.label("Space play, Q loop, I/O loop points, D tool,");
                    ui.label("V/P envelopes, T/K tempo/key points, M marker,");
                    ui.label("S split, J join, Z/X mute/solo, Ctrl+Z undo");
                });
                ui.separator();
                ui.label("Go to");
                ui.add(egui::TextEdit::singleline(&mut self.goto_beat).desired_width(50.0));
            });
        });
        if self.show_prefs {
            egui::Window::new("Preferences").show(ctx, |ui| {
                ui.label("General");
                ui.toggle_value(&mut self.light_theme, "Light theme");
                if ui.button("Larger text").clicked() {
                    ui.ctx().set_pixels_per_point(1.25);
                }
                if ui.button("Normal text").clicked() {
                    ui.ctx().set_pixels_per_point(1.0);
                }
                ui.label("Keyboard: Space play, D tools, S split, J join, M marker, [ ] trim, Ctrl+Z undo");
                ui.label("Audio");
                ui.label(format!("Sample rate {SR} Hz, cpal default device"));
                ui.label("Editing");
                ui.add(egui::Slider::new(&mut self.grid_snap, 0.25..=4.0).text("Grid snap"));
                ui.toggle_value(&mut self.metronome, "Metronome");
                ui.label("MIDI");
                if ui.button("List MIDI ports").clicked() {
                    let (ins, outs) = alkali_midi::list_ports();
                    self.status = format!("MIDI in: {:?} out: {:?}", ins, outs);
                }
                ui.label("Sync");
                ui.label("MIDI clock out at project tempo (toolbar)");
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
        if self.show_mixer {
            egui::Panel::bottom("mixer").show_inside(root_ui, |ui| {
                ui.horizontal(|ui| {
                    ui.heading("Mixer");
                    for track in &mut self.tracks {
                        ui.vertical(|ui| {
                            ui.label(&track.name);
                            ui.add(egui::Slider::new(&mut track.volume, 0.0..=1.5).vertical());
                            ui.toggle_value(&mut track.muted, "M");
                            ui.toggle_value(&mut track.solo, "S");
                            ui.label(format!("bus {:.2}", track.bus_send));
                            ui.add(
                                egui::Slider::new(&mut track.bus_send, 0.0..=1.0).show_value(false),
                            );
                        });
                    }
                    ui.vertical(|ui| {
                        ui.label("Master");
                        ui.label(format!("{:.0} BPM", self.bpm));
                        ui.label(format!("key {:+.0}", self.key_shift));
                    });
                });
            });
        }
        egui::Panel::top("transport").show_inside(root_ui, |ui| {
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
                    .selected_text(format!("{}/4", self.time_sig_num))
                    .show_ui(ui, |ui| {
                        for n in [2u32, 3, 4, 5, 6, 7] {
                            ui.selectable_value(&mut self.time_sig_num, n, format!("{n}/4"));
                        }
                    });
                ui.toggle_value(&mut self.loop_enabled, "Loop");
                ui.toggle_value(&mut self.metronome, "Click");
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
                    for (i, (_x, _y, stem)) in stems.iter().enumerate() {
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
                    if let Some((_x, _y, stem)) = stems.get(self.current_track) {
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
            let mut clone_requested = false;
            let mut delete_requested = false;
            let mut move_delta = 0i32;
            if self.current_track < self.tracks.len() {
                let track = &mut self.tracks[self.current_track];
                ui.horizontal(|ui| {
                    ui.label(format!("FX: {}", track.name));
                    egui::ComboBox::from_id_salt("track-kind")
                        .selected_text(track.kind.clone())
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut track.kind, "loop".to_string(), "Loop");
                            ui.selectable_value(&mut track.kind, "oneshot".to_string(), "One-shot");
                            ui.selectable_value(&mut track.kind, "beatmapped".to_string(), "Beat-mapped");
                        });
                    ui.label("Filter");
                    ui.add(egui::Slider::new(&mut track.fx_cutoff, 100.0..=18_000.0).logarithmic(true).suffix(" Hz"));
                    ui.label("Delay");
                    ui.add(egui::Slider::new(&mut track.fx_delay_mix, 0.0..=0.8));
                    ui.label("Reverb");
                    ui.add(egui::Slider::new(&mut track.fx_reverb_mix, 0.0..=0.8));
                    ui.label("Bus send");
                    ui.add(egui::Slider::new(&mut track.bus_send, 0.0..=1.0));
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
                            if let Some(b) = &mut track.detected_bpm { *b = (*b / 2.0).max(20.0); }
                        }
                        if ui.button("BPM+").clicked() {
                            if let Some(b) = &mut track.detected_bpm { *b = (*b * 2.0).min(400.0); }
                        }
                        if ui.button("BPM -0.1").clicked() {
                            if let Some(b) = &mut track.detected_bpm { *b -= 0.1; }
                        }
                        if ui.button("BPM +0.1").clicked() {
                            if let Some(b) = &mut track.detected_bpm { *b += 0.1; }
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
                        .selected_text(if track.sidechain_from < 0 { "none".into() } else { format!("{}", track.sidechain_from + 1) })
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
                    ui.label("Conv");
                    ui.add(egui::Slider::new(&mut track.fx_conv, 0.0..=0.8));
                    if !track.plugin_id.is_empty() && ui.button("Native editor").clicked() {
                        match alkali_plugins::open_editor(
                            &std::path::PathBuf::from(&track.plugin_path), &track.plugin_id) {
                            Ok(msg) => self.status = msg,
                            Err(e) => self.status = format!("Native editor: {e}"),
                        }
                    }
                    if !track.plugin_id.is_empty() && ui.button("Plug-in editor").clicked() {
                        match alkali_plugins::list_params(
                            &std::path::PathBuf::from(&track.plugin_path), &track.plugin_id) {
                            Ok(params) => {
                                self.status = format!("{} parameters", params.len());
                                self.editor_params = params;
                            }
                            Err(e) => self.status = format!("Editor: {e}"),
                        }
                    }
                    for param in self.editor_params.clone() {
                        let entry = track.param_values.iter_mut().find(|(id, _)| *id == param.id);
                        let mut value = entry.map(|e| e.1).unwrap_or(param.default);
                        ui.label(&param.name);
                        if ui.add(egui::Slider::new(&mut value, param.min..=param.max)).changed() {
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
                    if ui.button("Delete track").clicked() { delete_requested = true; }
                    if ui.button("Move up").clicked() { move_delta = -1; }
                    if ui.button("Move down").clicked() { move_delta = 1; }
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
        });

        // Keyboard map from the the original manual (see docs/keyboard-map.md)
        let (ctrl_s, ctrl_o, d_key, f8) = ctx.input(|i| {
            (
                i.modifiers.ctrl && i.key_pressed(egui::Key::S),
                i.modifiers.ctrl && i.key_pressed(egui::Key::O),
                !i.modifiers.ctrl && i.key_pressed(egui::Key::D),
                i.key_pressed(egui::Key::F8),
            )
        });
        if ctrl_s {
            self.save();
        }
        if ctrl_o {
            self.load();
        }
        if d_key {
            self.tool = match self.tool {
                Tool::Paint => Tool::Erase,
                Tool::Erase => Tool::Select,
                Tool::Select => Tool::Paint,
            };
        }
        if f8 {
            self.status =
                "Snapping is always on in M2 (F8 toggle lands with free placement)".into();
        }
        let (space, esc, q, i_key, o_key, z_key, x_key) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::Space),
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::Q),
                i.key_pressed(egui::Key::I),
                i.key_pressed(egui::Key::O),
                i.key_pressed(egui::Key::Z),
                i.key_pressed(egui::Key::X),
            )
        });
        if space {
            self.toggle_play();
        }
        if esc {
            self.player = None;
        }
        if q {
            self.loop_enabled = !self.loop_enabled;
        }
        let playhead_beat = self
            .player
            .as_ref()
            .map(|p| (p.position_frames() as f64 / (SR as f64 * 60.0 / self.bpm)) as f32)
            .unwrap_or(0.0);
        if i_key {
            self.loop_region.0 = snap(playhead_beat);
        }
        if o_key {
            self.loop_region.1 = snap(playhead_beat).max(self.loop_region.0 + 1.0);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::V)) {
            self.env_mode = if self.env_mode == EnvMode::Volume {
                EnvMode::None
            } else {
                EnvMode::Volume
            };
        }
        if ctx.input(|i| i.key_pressed(egui::Key::P)) {
            self.env_mode = if self.env_mode == EnvMode::Pan {
                EnvMode::None
            } else {
                EnvMode::Pan
            };
        }
        if ctx.input(|i| i.key_pressed(egui::Key::A)) {
            self.env_mode = if self.env_mode == EnvMode::Automation {
                EnvMode::None
            } else {
                EnvMode::Automation
            };
            self.status = "Automation envelope (plug-in parameter)".into();
        }
        if ctx.input(|i| i.key_pressed(egui::Key::U)) {
            self.env_mode = if self.env_mode == EnvMode::Surround {
                EnvMode::None
            } else {
                EnvMode::Surround
            };
            self.status = "Surround X envelope".into();
        }
        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::L)) {
            self.ripple = !self.ripple;
            self.status = format!("Ripple editing {}", if self.ripple { "on" } else { "off" });
        }
        if ctx.input(|i| !i.modifiers.ctrl && i.key_pressed(egui::Key::S)) {
            if let Some((ti, ei)) = self.selected {
                let beat = snap(playhead_beat);
                let (start, len) = self.tracks[ti].events[ei];
                if beat > start && beat < start + len {
                    self.tracks[ti].events[ei] = (start, beat - start);
                    self.tracks[ti].events.push((beat, start + len - beat));
                    self.tracks[ti]
                        .events
                        .sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
                    self.status = "Split event at playhead".into();
                }
            }
        }
        if ctx.input(|i| i.key_pressed(egui::Key::J)) {
            if let Some((ti, ei)) = self.selected {
                let (start, len) = self.tracks[ti].events[ei];
                if let Some(next) = self.tracks[ti]
                    .events
                    .iter()
                    .position(|&(s, _)| (s - (start + len)).abs() < 0.01)
                {
                    let joined = len + self.tracks[ti].events[next].1;
                    self.tracks[ti].events[ei] = (start, joined);
                    self.tracks[ti].events.remove(next);
                    self.status = "Joined events".into();
                }
            }
        }
        if ctx.input(|i| i.key_pressed(egui::Key::T)) {
            let beat = snap(playhead_beat);
            self.tempo_env.retain(|(b, _)| (b - beat).abs() > 0.01);
            self.tempo_env.push((beat, 1.0));
            self.tempo_env
                .sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
            self.status = format!(
                "Tempo point at beat {beat:.0} ({} points; edit values in project JSON for now)",
                self.tempo_env.len()
            );
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Z)) {
            if let Some(s) = self.undo_stack.pop() {
                self.redo_stack.push(self.snapshot());
                self.restore(&s);
                self.status = "Undo".into();
            }
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Y)) {
            if let Some(s) = self.redo_stack.pop() {
                self.undo_stack.push(self.snapshot());
                self.restore(&s);
                self.status = "Redo".into();
            }
        }
        if ctx.input(|i| i.modifiers.command && i.modifiers.shift && i.key_pressed(egui::Key::V)) {
            if let Some((ti, ei)) = self.selected {
                self.push_undo();
                let (start, len) = self.tracks[ti].events[ei];
                let mut b = start + len;
                while b + len <= TOTAL_BEATS {
                    self.tracks[ti].events.push((b, len));
                    b += len;
                }
                self.status = "Paste repeat to end".into();
            }
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::D)) {
            if let Some((ti, ei)) = self.selected {
                self.push_undo();
                let (start, len) = self.tracks[ti].events[ei];
                let new_start = (start + len).min(TOTAL_BEATS - len);
                self.tracks[ti].events.push((new_start, len));
                self.status = "Duplicated event".into();
            }
        }
        for (key, delta) in [
            (egui::Key::OpenBracket, -1.0f32),
            (egui::Key::CloseBracket, 1.0f32),
        ] {
            if ctx.input(|i| i.key_pressed(key)) {
                if let Some((ti, ei)) = self.selected {
                    let ev = &mut self.tracks[ti].events[ei];
                    ev.1 = (ev.1 + delta).clamp(1.0, TOTAL_BEATS - ev.0);
                    self.status = format!("Trimmed to {:.0} beats", ev.1);
                }
            }
        }
        for (key, delta) in [(egui::Key::Comma, -0.25f32), (egui::Key::Period, 0.25f32)] {
            if ctx.input(|i| i.key_pressed(key)) {
                if let Some((ti, ei)) = self.selected {
                    let ev = &mut self.tracks[ti].events[ei];
                    ev.0 = (ev.0 + delta).clamp(0.0, TOTAL_BEATS - ev.1);
                    self.status = format!("Nudged to beat {:.2}", ev.0);
                }
            }
        }
        if ctx.input(|i| i.key_pressed(egui::Key::M)) {
            let beat = snap(playhead_beat);
            if self.markers.contains(&beat) {
                self.markers.retain(|b| *b != beat);
            } else {
                self.markers.push(beat);
                self.markers.sort_by(|a, b| a.partial_cmp(b).unwrap());
            }
            self.status = format!("{} markers", self.markers.len());
        }
        if ctx.input(|i| i.key_pressed(egui::Key::K)) {
            let beat = snap(playhead_beat);
            self.key_env.retain(|(b, _)| (b - beat).abs() > 0.01);
            self.key_env.push((beat, self.key_shift as f32));
            self.key_env.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
            self.status = format!("Key point {:+.0} st at beat {beat:.0}", self.key_shift);
        }
        if z_key {
            let t = &mut self.tracks[self.current_track];
            t.muted = !t.muted;
        }
        if x_key {
            let t = &mut self.tracks[self.current_track];
            t.solo = !t.solo;
        }
        if self.player.is_some() {
            ctx.request_repaint();
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Delete)) {
            if let Some((t, e)) = self.selected.take() {
                if e < self.tracks[t].events.len() {
                    self.tracks[t].events.remove(e);
                }
            }
        }

        if self.current_track < self.tracks.len() && self.tracks[self.current_track].kind == "midi"
        {
            egui::Panel::bottom("piano-roll").show_inside(root_ui, |ui| {
                ui.heading("Piano roll");
                if let Some(midi) = std::fs::read(&self.tracks[self.current_track].source).ok()
                    .and_then(|b| alkali_midi::parse_smf(&b)) {
                    let avail = ui.available_size();
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(avail.x, 140.0), egui::Sense::click());
                    if resp.clicked() {
                        if let Some(pos) = resp.interact_pointer_pos() {
                            let beat = ((pos.x - rect.left()) / rect.width() * TOTAL_BEATS).round();
                            let frac = (rect.bottom() - pos.y) / rect.height();
                            let pitch = (48.0 + frac * 24.0).round().clamp(24.0, 96.0) as u8;
                            self.tracks[self.current_track].step_notes.push((beat, pitch));
                            self.status = format!("Step note: pitch {pitch} at beat {beat:.0} (click piano roll to add)");
                        }
                    }
                    let painter = ui.painter_at(rect);
                    painter.rect_filled(rect, 4.0, egui::Color32::from_gray(28));
                    let (lo, hi) = midi.notes.iter().fold((127u8, 0u8), |(lo, hi), n| (lo.min(n.pitch), hi.max(n.pitch)));
                    let span = (hi - lo).max(12) as f32;
                    for note in &midi.notes {
                        let x = rect.left() + (note.start_beat as f32 / TOTAL_BEATS) * rect.width();
                        let w = (note.length_beats as f32 / TOTAL_BEATS * rect.width()).max(3.0);
                        let y = rect.bottom() - ((note.pitch - lo) as f32 / span) * (rect.height() - 8.0) - 6.0;
                        painter.rect_filled(
                            egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, 5.0)),
                            2.0, egui::Color32::from_rgb(240, 220, 120));
                    }
                    ui.label(format!("{} notes, pitch {}-{} — click to step-record", midi.notes.len(), lo, hi));
                    ui.horizontal(|ui| {
                        if ui.button("Quantize step notes").clicked() {
                            let track = &mut self.tracks[self.current_track];
                            for note in &mut track.step_notes { note.0 = note.0.round(); }
                        }
                        if ui.button("Transpose +1").clicked() {
                            let track = &mut self.tracks[self.current_track];
                            for note in &mut track.step_notes { note.1 = (note.1 + 1).min(127); }
                        }
                        if ui.button("Transpose -1").clicked() {
                            let track = &mut self.tracks[self.current_track];
                            for note in &mut track.step_notes { note.1 = note.1.saturating_sub(1); }
                        }
                    });
                    egui::ScrollArea::vertical().max_height(70.0).show(ui, |ui| {
                        for note in midi.notes.iter().take(64) {
                            ui.monospace(format!("beat {:6.2}  pitch {:3}  len {:.2}  vel {}  ch {}",
                                note.start_beat, note.pitch, note.length_beats, note.velocity, note.channel));
                        }
                    });
                }
            });
        }

        egui::Panel::bottom("explorer").resizable(true).show_inside(root_ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Explorer");
                ui.label("Folder");
                ui.text_edit_singleline(&mut self.explorer_dir);
                if ui.button("Scan CLAP plug-ins").clicked() {
                    let bundles = alkali_plugins::find_bundles();
                    let mut names = Vec::new();
                    let mut first: Option<alkali_plugins::PluginInfo> = None;
                    for bundle in &bundles {
                        match alkali_plugins::describe_bundle(bundle) {
                            Ok(infos) => {
                                if first.is_none() { first = infos.first().cloned(); }
                                names.extend(infos.iter().map(|i| format!("{} ({})", i.name, i.vendor)))
                            }
                            Err(e) => names.push(format!("{}: {e}", bundle.display())),
                        }
                    }
                    if let (Some(info), true) = (&first, self.current_track < self.tracks.len()) {
                        self.tracks[self.current_track].plugin_path = info.path.to_string_lossy().into_owned();
                        self.tracks[self.current_track].plugin_id = info.id.clone();
                    }
                    self.status = if names.is_empty() {
                        "No CLAP plug-ins found in ~/.clap or /usr/lib/clap".into()
                    } else {
                        format!("CLAP: {}", names.join(", "))
                    };
                }
            });
            // Folder navigation: parent + subdirectories.
            ui.horizontal(|ui| {
                if ui.button("..").clicked() {
                    if let Some(parent) = std::path::Path::new(&self.explorer_dir).parent() {
                        self.explorer_dir = parent.to_string_lossy().into_owned();
                    }
                }
                let mut dirs: Vec<String> = std::fs::read_dir(&self.explorer_dir)
                    .map(|rd| rd.flatten()
                        .filter(|e| e.path().is_dir())
                        .map(|e| e.path().to_string_lossy().into_owned()).collect())
                    .unwrap_or_default();
                dirs.sort();
                for dir in dirs.iter().take(12) {
                    let name = std::path::Path::new(dir).file_name()
                        .map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    if ui.button(format!("[{name}]")).clicked() {
                        self.explorer_dir = dir.clone();
                    }
                }
            });
            let mut entries: Vec<String> = std::fs::read_dir(&self.explorer_dir)
                .map(|rd| rd.flatten().map(|e| e.path().to_string_lossy().into_owned())
                    .filter(|p| { let l = p.to_lowercase(); l.ends_with(".wav") || l.ends_with(".mid") || l.ends_with(".midi") || l.ends_with(".acd") }).collect())
                .unwrap_or_default();
            entries.sort();
            egui::ScrollArea::vertical().max_height(90.0).show(ui, |ui| {
                if entries.is_empty() {
                    ui.label("No .wav/.mid files here. Point Folder at your loops.");
                }
                for path in &entries {
                    let name = std::path::Path::new(path).file_name()
                        .map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.clone());
                    let resp = ui.selectable_label(self.explorer_selected.as_deref() == Some(path), name);
                    resp.dnd_set_drag_payload(path.clone());
                    if resp.clicked() {
                        self.explorer_selected = Some(path.clone());
                    }
                }
            });
            if let Some(path) = self.explorer_selected.clone() {
                if let Some(wav) = load_source(&path) {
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
                                        events: vec![(0.0, len)], source: path.clone(), volume: 1.0,
                                        vol_env: vec![], pan_env: vec![], detected_bpm: midi.tempo_bpm,
                                        beat_map: vec![], fx_cutoff: 18_000.0, fx_delay_mix: 0.0,
                                        fx_reverb_mix: 0.0, bus_send: 0.0, kind: "midi".into(), root_note: None, plugin_path: String::new(), plugin_id: String::new(), surround_x: 0.0, surround_y: -1.0, auto_env: vec![], auto_param: 0, fx_chorus: 0.0, fx_flange: 0.0, fx_drive: 0.0, eq_low: 0.0, eq_mid: 0.0, eq_high: 0.0, step_notes: vec![], reversed: false, fx_phaser: 0.0, fx_ring: 0.0, fx_autopan: 0.0, invert: false, param_values: vec![], fx_conv: 0.0, clip_gain: 1.0, vca_group: 0, playlists: vec![], active_playlist: 0, surround_env: vec![], sidechain_from: -1, loop_beats: 8.0,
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
                                                    .map(|e| (e.position_beats as f32, e.length_beats as f32)).collect(),
                                                source, volume: 1.0, vol_env: vec![], pan_env: vec![],
                                                detected_bpm: track.source_tempo_bpm, beat_map: vec![],
                                                fx_cutoff: 18_000.0, fx_delay_mix: 0.0, fx_reverb_mix: 0.0,
                                                bus_send: 0.0,
                                                kind: if track.one_shot { "oneshot".into() } else { "loop".into() },
                                                root_note: track.root_note,
                                                plugin_path: String::new(), plugin_id: String::new(),
                                                surround_x: 0.0, surround_y: -1.0,
                                                auto_env: vec![], auto_param: 0, fx_chorus: 0.0, fx_flange: 0.0, fx_drive: 0.0, eq_low: 0.0, eq_mid: 0.0, eq_high: 0.0, step_notes: vec![], reversed: false, fx_phaser: 0.0, fx_ring: 0.0, fx_autopan: 0.0, invert: false, param_values: vec![], fx_conv: 0.0, clip_gain: 1.0, vca_group: 0, playlists: vec![], active_playlist: 0, surround_env: vec![], sidechain_from: -1, loop_beats: 8.0,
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
                            let conformed = conform(&wav, self.bpm, self.key_shift);
                            let frames = conformed.frames();
                            match alkali_engine::play_buffer(conformed.samples, SR, Some((0, frames))) {
                                Ok(p) => { self.player = Some(p); self.status = "Previewing loop (Space stops)".into(); }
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
                                events: vec![(0.0, beats)], source: path.clone(), volume: 1.0, vol_env: vec![], pan_env: vec![], detected_bpm: None, beat_map: vec![], fx_cutoff: 18_000.0, fx_delay_mix: 0.0, fx_reverb_mix: 0.0, bus_send: 0.0, kind: "loop".into(), root_note: None, plugin_path: String::new(), plugin_id: String::new(), surround_x: 0.0, surround_y: -1.0, auto_env: vec![], auto_param: 0, fx_chorus: 0.0, fx_flange: 0.0, fx_drive: 0.0, eq_low: 0.0, eq_mid: 0.0, eq_high: 0.0, step_notes: vec![], reversed: false, fx_phaser: 0.0, fx_ring: 0.0, fx_autopan: 0.0, invert: false, param_values: vec![], fx_conv: 0.0, clip_gain: 1.0, vca_group: 0, playlists: vec![], active_playlist: 0, surround_env: vec![], sidechain_from: -1, loop_beats: beats,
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
                                        events: vec![(0.0, LOOP_BEATS)], source: path.clone(), volume: 1.0,
                                        vol_env: vec![], pan_env: vec![],
                                        detected_bpm: Some(bpm), beat_map: beats, fx_cutoff: 18_000.0, fx_delay_mix: 0.0, fx_reverb_mix: 0.0, bus_send: 0.0, kind: "loop".into(), root_note: None, plugin_path: String::new(), plugin_id: String::new(), surround_x: 0.0, surround_y: -1.0, auto_env: vec![], auto_param: 0, fx_chorus: 0.0, fx_flange: 0.0, fx_drive: 0.0, eq_low: 0.0, eq_mid: 0.0, eq_high: 0.0, step_notes: vec![], reversed: false, fx_phaser: 0.0, fx_ring: 0.0, fx_autopan: 0.0, invert: false, param_values: vec![], fx_conv: 0.0, clip_gain: 1.0, vca_group: 0, playlists: vec![], active_playlist: 0, surround_env: vec![], sidechain_from: -1, loop_beats: 8.0,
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
        });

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
            if ctx.input(|i| i.pointer.any_released()) {
                let path = (*payload).clone();
                if path.to_lowercase().ends_with(".wav") {
                    self.explorer_selected = Some(path.clone());
                    self.status = format!("Dropped {path} — use Add as track in Explorer");
                }
            }
        }
        egui::CentralPanel::default().show_inside(root_ui, |ui| {
            let header_w = 150.0;
            let row_h = 56.0;
            let avail = ui.available_size();
            let grid_w = (avail.x - header_w).max(200.0);
            let px_per_beat = grid_w / TOTAL_BEATS;
            let (rect, _resp) = ui.allocate_exact_size(
                egui::vec2(avail.x, row_h * self.tracks.len() as f32 + 24.0),
                egui::Sense::hover(),
            );
            let painter = ui.painter_at(rect);
            let grid_x = rect.left() + header_w;
            let grid_y = rect.top() + 24.0;

            // Beat ruler: bar lines every 4 beats, loop shading every 8.
            for beat in 0..=TOTAL_BEATS as i32 {
                let x = grid_x + beat as f32 * px_per_beat;
                let bar = self.time_sig_num as i32;
                let (w, col) = if beat % (bar * 2) == 0 {
                    (1.5, egui::Color32::from_gray(140))
                } else if beat % bar == 0 {
                    (1.0, egui::Color32::from_gray(90))
                } else {
                    (0.5_f32, egui::Color32::from_gray(55))
                };
                painter.line_segment(
                    [egui::pos2(x, grid_y), egui::pos2(x, rect.bottom())],
                    egui::Stroke::new(w, col),
                );
                if beat % bar == 0 {
                    painter.text(
                        egui::pos2(x + 2.0, rect.top() + 4.0),
                        egui::Align2::LEFT_TOP,
                        if self.show_timecode {
                            let secs = beat as f64 * 60.0 / self.bpm;
                            format!("{:02}:{:02}:{:02}:{:02}",
                                (secs / 3600.0) as u32, ((secs / 60.0) % 60.0) as u32,
                                (secs % 60.0) as u32, ((secs.fract() * 25.0) as u32))
                        } else {
                            format!("{}", beat / bar + 1)
                        },
                        egui::FontId::proportional(11.0),
                        egui::Color32::from_gray(170),
                    );
                }
            }

            if self.loop_enabled {
                let lx = grid_x + self.loop_region.0 * px_per_beat;
                let lw = (self.loop_region.1 - self.loop_region.0) * px_per_beat;
                painter.rect_filled(
                    egui::Rect::from_min_size(egui::pos2(lx, grid_y), egui::vec2(lw, row_h * self.tracks.len() as f32)),
                    0.0, egui::Color32::from_rgba_unmultiplied(255, 210, 80, 22));
            }
            if let Some(player) = &self.player {
                let beat = (player.position_frames() as f64 / (SR as f64 * 60.0 / self.bpm)) as f32;
                let x = grid_x + beat * px_per_beat;
                painter.line_segment(
                    [egui::pos2(x, grid_y), egui::pos2(x, rect.bottom())],
                    egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(255, 210, 80)));
            }
            for (ti, track) in self.tracks.iter_mut().enumerate() {
                let y = grid_y + ti as f32 * row_h;
                // Track header
                painter.rect_filled(
                    egui::Rect::from_min_size(egui::pos2(rect.left(), y), egui::vec2(header_w, row_h)),
                    4.0,
                    egui::Color32::from_gray(38),
                );
                painter.text(
                    egui::pos2(rect.left() + 8.0, y + 6.0),
                    egui::Align2::LEFT_TOP,
                    &track.name,
                    egui::FontId::proportional(13.0),
                    egui::Color32::WHITE,
                );
                let mut header_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(egui::Rect::from_min_size(
                            egui::pos2(rect.left() + 8.0, y + 28.0),
                            egui::vec2(header_w - 16.0, 22.0),
                        ))
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                header_ui.toggle_value(&mut track.muted, "M");
                header_ui.toggle_value(&mut track.solo, "S");
                header_ui.add(egui::Slider::new(&mut track.volume, 0.0..=1.5).show_value(false));
                let db = if track.volume > 0.001 { format!("{:+.1}", 20.0 * track.volume.log10()) } else { "-inf".into() };
                header_ui.label(db);

                // Events, with loop-repeat ticks every LOOP_BEATS.
                for (ei, &(start, len)) in track.events.iter().enumerate() {
                    let ex = grid_x + start * px_per_beat;
                    let ew = len * px_per_beat;
                    let ev_rect = egui::Rect::from_min_size(
                        egui::pos2(ex, y + 6.0),
                        egui::vec2(ew.max(4.0), row_h - 12.0),
                    );
                    let base = egui::Color32::from_rgb(track.color[0], track.color[1], track.color[2]);
                    let fill = if track.muted { base.gamma_multiply(0.35) } else { base };
                    painter.rect_filled(ev_rect, 5.0, fill);
                    // Waveform peaks, repeated per loop iteration.
                    if let Some(peaks) = self.peaks.get(&track.source) {
                        if !peaks.is_empty() {
                            let mid_y = ev_rect.center().y;
                            let half = (row_h - 16.0) / 2.0;
                            let px_per_peak = (track.loop_beats * px_per_beat) / peaks.len() as f32;
                            let reps = (len / track.loop_beats).ceil() as i32;
                            for rep in 0..reps {
                                for (pi, &peak) in peaks.iter().enumerate() {
                                    let x = ex + (rep as f32 * track.loop_beats * px_per_beat)
                                        + pi as f32 * px_per_peak;
                                    if x > ex + ew { break; }
                                    let h = (peak * half).max(0.5);
                                    painter.line_segment(
                                        [egui::pos2(x, mid_y - h), egui::pos2(x, mid_y + h)],
                                        egui::Stroke::new(1.0_f32, egui::Color32::from_black_alpha(110)));
                                }
                            }
                        }
                    }
                    if self.selected == Some((ti, ei)) {
                        painter.rect_stroke(ev_rect, 5.0, egui::Stroke::new(2.0_f32, egui::Color32::WHITE), egui::StrokeKind::Outside);
                    }
                    let mut tick = start + track.loop_beats;
                    while tick < start + len {
                        let tx = grid_x + tick * px_per_beat;
                        painter.line_segment(
                            [egui::pos2(tx, y + 6.0), egui::pos2(tx, y + row_h - 6.0)],
                            egui::Stroke::new(1.0_f32, egui::Color32::from_black_alpha(90)),
                        );
                        tick += track.loop_beats;
                    }
                }
                painter.line_segment(
                    [egui::pos2(rect.left(), y + row_h), egui::pos2(rect.right(), y + row_h)],
                    egui::Stroke::new(0.5_f32, egui::Color32::from_gray(60)),
                );
            }

            // Envelope overlay
            if self.env_mode != EnvMode::None {
                for (ti, track) in self.tracks.iter().enumerate() {
                    let y = grid_y + ti as f32 * row_h;
                    let points = match self.env_mode {
                        EnvMode::Volume => &track.vol_env,
                        EnvMode::Automation => &track.auto_env,
                        EnvMode::Surround => &track.surround_env,
                        _ => &track.pan_env,
                    };
                    let (vmin, vmax, vdef) = match self.env_mode {
                        EnvMode::Volume => (0.0, 1.5, 1.0),
                        EnvMode::Automation => (0.0, 1.0, 0.5),
                        _ => (-1.0, 1.0, 0.0),
                    };
                    let y_of = |v: f32| y + row_h - 4.0 - (v - vmin) / (vmax - vmin) * (row_h - 8.0);
                    let col = if self.env_mode == EnvMode::Volume {
                        egui::Color32::from_rgb(255, 230, 120)
                    } else { egui::Color32::from_rgb(140, 255, 220) };
                    let mut prev = egui::pos2(grid_x, y_of(env_at(points, 0.0, vdef)));
                    for beat in 1..=TOTAL_BEATS as i32 {
                        let pt = egui::pos2(grid_x + beat as f32 * px_per_beat, y_of(env_at(points, beat as f32, vdef)));
                        painter.line_segment([prev, pt], egui::Stroke::new(1.5_f32, col));
                        prev = pt;
                    }
                    for &(beat, value) in points {
                        painter.circle_filled(
                            egui::pos2(grid_x + beat * px_per_beat, y_of(value)), 4.0, col);
                    }
                }
            }

            // Pointer interaction over the grid.
            let grid_rect = egui::Rect::from_min_max(
                egui::pos2(grid_x, grid_y),
                egui::pos2(grid_x + grid_w, grid_y + row_h * self.tracks.len() as f32),
            );
            let response = ui.interact(grid_rect, ui.id().with("grid"), egui::Sense::click_and_drag());
            if let Some(pos) = response.interact_pointer_pos() {
                let beat = snap_grid((pos.x - grid_x) / px_per_beat, self.grid_snap);
                let ti = (((pos.y - grid_y) / row_h) as usize).min(self.tracks.len() - 1);
                self.current_track = ti;
                if response.drag_started() {
                    self.drag_start = Some((ti, beat));
                }
                if response.drag_stopped() {
                    if let Some((dt, ds)) = self.drag_start.take() {
                        if self.tool == Tool::Paint && dt == ti {
                            let (start, end) = if ds <= beat { (ds, beat) } else { (beat, ds) };
                            let len = (end - start).max(self.tracks[ti].loop_beats);
                            self.push_undo();
                            self.tracks[ti].events.push((start, len.min(TOTAL_BEATS - start)));
                            self.tracks[ti].events.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
                        }
                    }
                }
                if self.env_mode != EnvMode::None && (response.clicked() || response.secondary_clicked()) {
                    let y = grid_y + ti as f32 * row_h;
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
                        if let Some(idx) = points.iter().position(|&(b, _)| (b - beat).abs() < 1.0) {
                            points.remove(idx);
                        }
                    } else {
                        points.retain(|&(b, _)| (b - beat).abs() >= 0.01);
                        points.push((beat, value));
                        points.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
                    }
                } else if response.clicked() || response.secondary_clicked() {
                    let erase = self.tool == Tool::Erase || response.secondary_clicked();
                    let hit = self.tracks[ti]
                        .events
                        .iter()
                        .position(|&(s, l)| beat >= s && beat < s + l);
                    if erase {
                        if let Some(ei) = hit {
                            let (start, len) = self.tracks[ti].events.remove(ei);
                            if self.ripple {
                                for ev in &mut self.tracks[ti].events {
                                    if ev.0 > start { ev.0 = (ev.0 - len).max(start); }
                                }
                            }
                            self.selected = None;
                        }
                    } else if self.tool == Tool::Select {
                        self.selected = hit.map(|ei| (ti, ei));
                    } else if self.tool == Tool::Paint && hit.is_none() {
                        if self.ripple {
                            let lb = self.tracks[ti].loop_beats;
                            for ev in &mut self.tracks[ti].events {
                                if ev.0 >= beat { ev.0 += lb; }
                            }
                        }
                        self.push_undo();
                        let lb = self.tracks[ti].loop_beats; self.tracks[ti].events.push((beat, lb.min(TOTAL_BEATS - beat)));
                        self.tracks[ti].events.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
                    }
                }
            }
            ui.label("V = volume envelope, P = pan envelope (click adds point, right-click removes). Paint: click/drag on a track (snaps to beats, min one 8-beat loop). Erase: Erase tool or right-click. Select + Delete removes. M/S = mute/solo. Render conforms loops to tempo/key.");
        });
    }
}

pub fn run() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1180.0, 420.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Alkali",
        options,
        Box::new(|_cc| Ok(Box::new(AlkaliApp::default()))),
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
            .map(|&(beat, pitch)| (beat as f64, 0.5, pitch, 100))
            .collect();
        if track.kind == "midi" && !track.source.is_empty() {
            if let Some(midi) = std::fs::read(&track.source)
                .ok()
                .and_then(|b| alkali_midi::parse_smf(&b))
            {
                for &(start, len) in &track.events {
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
        if notes.is_empty() {
            continue;
        }
        let mut events: Vec<(u32, [u8; 3])> = Vec::new();
        for (beat, length, pitch, velocity) in notes {
            let start = (beat.max(0.0) * ppq as f64) as u32;
            let len_ticks = ((length.max(0.05) * ppq as f64) as u32).max(1);
            events.push((start, [0x90, pitch, velocity.clamp(1, 127)]));
            events.push((start + len_ticks, [0x80, pitch, 0]));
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
        app.tracks[0].events = vec![(0.0, 4.0), (4.0, 2.5)];
        let mut midi = test_track("song.mid");
        midi.kind = "midi".into();
        midi.events = vec![(0.0, 8.0)];
        midi.step_notes = vec![(0.0, 60), (1.5, 67)];
        app.tracks.push(midi);

        let snapshot = app.snapshot();
        let mut restored = AlkaliApp::default();
        restored.restore(&snapshot);
        assert_eq!(restored.bpm, 96.5);
        assert_eq!(restored.key_shift, -3.0);
        assert_eq!(restored.tracks.len(), app.tracks.len());
        assert_eq!(restored.tracks[0].events, vec![(0.0, 4.0), (4.0, 2.5)]);
        let last = restored.tracks.last().unwrap();
        assert_eq!(last.source, "song.mid");
        assert_eq!(last.kind, "midi");
        assert_eq!(last.events, vec![(0.0, 8.0)]);
        assert_eq!(last.step_notes, vec![(0.0, 60), (1.5, 67)]);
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
        track.step_notes = vec![(1.0, 62), (0.0, 60)];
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
        muted.events = vec![(0.0, 8.0)];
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
        track.events = vec![(0.0, 4.0)];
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
        track.events = vec![(0.0, 8.0)];
        freeze_track(&mut track, frozen_track_filename(2));
        assert_eq!(track.source, "alkali-frozen-2.wav");
        assert_eq!(track.kind, "oneshot");
        assert_eq!(track.events, vec![(0.0, TOTAL_BEATS)]);
    }

    #[test]
    fn tracks_to_musicxml_writes_parts_tempo_and_notes() {
        let mut lead = test_track("chords");
        lead.name = "Lead & Synth".into();
        lead.step_notes = vec![(0.0, 60), (1.0, 67)];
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
        assert!(notes.iter().any(|(_, pitch)| *pitch == 69), "{notes:?}");
        assert!(notes
            .iter()
            .all(|(beat, pitch)| beat.is_finite() && *beat >= 0.0 && *pitch <= 127));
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
}
