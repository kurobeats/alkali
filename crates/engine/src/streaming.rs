//! Real-time streaming: a producer thread renders blocks from a
//! [`BlockMixer`] (or any closure) into a wait-free SPSC ring (`rtrb`);
//! the cpal callback only drains the ring — no allocation, no locks.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, StreamTrait};

use crate::conv::ConvState;
use crate::devices::{choose_config, find_output_device, AudioSettings};
use crate::fx::{FxParams, FxState};
use crate::fx2::{Fx2Params, Fx2State};
use crate::fx3::{Fx3Params, Fx3State};
use crate::{clamp_finite, clean_sample, sanitize_sample_rate};

/// Cap on per-track latency-compensation delay (~24 s at 44.1 kHz): a
/// plug-in reporting u32::MAX latency must not size a delay line.
pub(crate) const MAX_DELAY_FRAMES: usize = 1 << 20;

fn sanitize_gain(gain: f32) -> f32 {
    clamp_finite(gain, 0.0, -16.0, 16.0)
}
fn sanitize_send(level: f32) -> f32 {
    clamp_finite(level, 0.0, -4.0, 4.0)
}

/// Shared peak accumulator for per-track and per-bus meters.
pub type MeterSink = Arc<Mutex<Vec<(f32, f32)>>>;

/// Combined per-track FX parameters (fx -> fx2 -> fx3, as in offline render).
#[derive(Clone, Copy, Debug, Default)]
pub struct ChainParams {
    pub fx: FxParams,
    pub fx2: Fx2Params,
    pub fx3: Fx3Params,
}

/// Stateful FX chain; state persists across blocks.
pub struct FxChainState {
    fx: FxState,
    fx2: Fx2State,
    fx3: Fx3State,
}

impl FxChainState {
    pub fn new(sample_rate: u32, params: ChainParams) -> Self {
        Self {
            fx: FxState::new(sample_rate, params.fx),
            fx2: Fx2State::new(sample_rate, params.fx2),
            fx3: Fx3State::new(sample_rate, params.fx3),
        }
    }
    pub fn set_params(&mut self, params: ChainParams) {
        self.fx.set_params(params.fx);
        self.fx2.set_params(params.fx2);
        self.fx3.set_params(params.fx3);
    }
    pub fn reset(&mut self) {
        self.fx.reset();
        self.fx2.reset();
        self.fx3.reset();
    }
    pub fn process(&mut self, samples: &mut [f32]) {
        self.fx.process(samples);
        self.fx2.process(samples);
        self.fx3.process(samples);
    }
}

/// Granular pitch shifter: two crossfaded read taps chasing through a
/// delay line (Hann windows summing to unity, taps half a grain apart).
/// Simple and click-free enough for key-envelope work; expect the
/// usual granular smearing on transients and roughly half a grain
/// (~25 ms) of latency while engaged.
///
/// `set_semitones(0.0)` is a true bypass (identity, no latency) but
/// history keeps recording, so engaging the shift later has material.
pub struct PitchShiftState {
    sample_rate: u32,
    semitones: f32,
    /// Interleaved stereo ring.
    history: Vec<f32>,
    write_idx: usize,
    /// Grain phase in [0, 1): delay of tap 1 is `phase * grain`.
    phase: f32,
    grain: usize,
}

impl PitchShiftState {
    pub fn new(sample_rate: u32) -> Self {
        let sample_rate = sample_rate.max(1);
        // ~50 ms grain, clamped so very low/high rates stay sane.
        let grain = ((sample_rate / 20) as usize).clamp(256, 4096);
        Self {
            sample_rate,
            semitones: 0.0,
            history: vec![0.0; grain * 2 * 2],
            write_idx: 0,
            phase: 0.0,
            grain,
        }
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
    pub fn semitones(&self) -> f32 {
        self.semitones
    }

    /// Shift amount, clamped to +/-36 semitones. Non-finite = 0.
    pub fn set_semitones(&mut self, semitones: f32) {
        self.semitones = if semitones.is_finite() {
            semitones.clamp(-36.0, 36.0)
        } else {
            0.0
        };
    }

    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        if sample_rate == 0 {
            return;
        }
        let sample_rate = sanitize_sample_rate(sample_rate);
        if sample_rate == self.sample_rate {
            return;
        }
        let semitones = self.semitones;
        *self = Self::new(sample_rate);
        self.semitones = semitones;
    }

    pub fn reset(&mut self) {
        self.history.fill(0.0);
        self.write_idx = 0;
        self.phase = 0.0;
    }

    fn read(&self, delay_frames: f32) -> [f32; 2] {
        let capacity = self.history.len() / 2;
        let pos = self.write_idx as f32 - delay_frames;
        let base = pos.floor();
        let frac = pos - base;
        let i0 = (base as i64).rem_euclid(capacity as i64) as usize;
        let i1 = (i0 + 1) % capacity;
        [
            self.history[i0 * 2] * (1.0 - frac) + self.history[i1 * 2] * frac,
            self.history[i0 * 2 + 1] * (1.0 - frac) + self.history[i1 * 2 + 1] * frac,
        ]
    }

    /// Shift one stereo frame.
    pub fn process_frame(&mut self, l: f32, r: f32) -> (f32, f32) {
        let (l, r) = (clean_sample(l), clean_sample(r));
        let capacity = self.history.len() / 2;
        self.history[self.write_idx * 2] = l;
        self.history[self.write_idx * 2 + 1] = r;
        let out = if self.semitones.abs() < 0.001 {
            (l, r)
        } else {
            let grain = self.grain as f32;
            let p1 = self.phase;
            let p2 = (self.phase + 0.5) % 1.0;
            let g1 = (std::f32::consts::PI * p1).sin().powi(2);
            let g2 = (std::f32::consts::PI * p2).sin().powi(2);
            let a = self.read(p1 * grain);
            let b = self.read(p2 * grain);
            (a[0] * g1 + b[0] * g2, a[1] * g1 + b[1] * g2)
        };
        // Delay must shrink at rate (ratio - 1) to raise pitch by
        // `ratio`; phase is delay/grain, so dphase = (1 - ratio)/grain.
        let ratio = 2f32.powf(self.semitones / 12.0);
        self.phase = (self.phase + (1.0 - ratio) / self.grain as f32).rem_euclid(1.0);
        self.write_idx = (self.write_idx + 1) % capacity;
        out
    }

    /// Process interleaved stereo in place. A trailing odd sample is
    /// left untouched.
    pub fn process(&mut self, samples: &mut [f32]) {
        for frame in samples.chunks_mut(2) {
            if frame.len() < 2 {
                continue;
            }
            let (l, r) = self.process_frame(frame[0], frame[1]);
            frame[0] = l;
            frame[1] = r;
        }
    }
}

/// One mixer track: pre-rendered/conformed stereo source plus strip params.
/// The GUI rebuilds `source` when arrangement/tempo/key changes; gain, pan,
/// mute/solo, bus send and FX params can be mutated live via the mixer.
/// Per-track insert processor (e.g. a plug-in instance), run in place
/// on the track's stereo block after the FX chain and convolution,
/// before sidechain ducking and bus sends.
pub type TrackInsert = Box<dyn FnMut(&mut [f32]) + Send>;

pub struct MixTrack {
    pub source: Arc<[f32]>,
    pub gain: f32,
    /// -1.0 (left) .. 1.0 (right), constant-power law, centre = unity.
    pub pan: f32,
    pub mute: bool,
    pub solo: bool,
    /// Send level into the shared reverb bus (0 = dry only).
    pub bus_send: f32,
    pub fx: ChainParams,
    /// Sends into named buses (see [`BlockMixer::add_bus`]):
    /// `(bus_index, level)`. Post-FX, post-gain/pan, post-sidechain.
    /// Invalid bus indices are ignored.
    pub bus_sends: Vec<(usize, f32)>,
    /// Sidechain source track index: this track is ducked by that
    /// track's post-FX level. `None` (or an invalid index) = no ducking.
    pub sidechain_from: Option<usize>,
    /// Ducking depth 0..=1: at full source level the track gain is
    /// reduced to `1 - sidechain_amount`.
    pub sidechain_amount: f32,
    /// Convolution reverb mix (0 = bypass), applied after the FX chain.
    pub conv_mix: f32,
    /// Convolution IR decay length in seconds (capped at 1 s).
    pub conv_decay_seconds: f32,
    /// Optional insert processor; see [`TrackInsert`].
    pub insert: Option<TrackInsert>,
    /// Stable identity (e.g. project track index) used to carry FX
    /// state and the insert instance across snapshot swaps.
    /// `usize::MAX` = anonymous (matched by position).
    pub id: usize,
    /// Plug-in latency compensation: delay this track (post-insert,
    /// so master, bus sends and sidechain source all shift together)
    /// by this many frames. Set to `max_insert_latency - own_latency`.
    pub delay_frames: usize,
    /// Latency reported by this track's insert, in frames (0 = none).
    /// Informational; the GUI uses it to compute `delay_frames`.
    pub insert_latency_frames: usize,
}

impl MixTrack {
    pub fn new(source: Arc<[f32]>) -> Self {
        Self {
            source,
            gain: 1.0,
            pan: 0.0,
            mute: false,
            solo: false,
            bus_send: 0.0,
            fx: ChainParams::default(),
            bus_sends: Vec::new(),
            sidechain_from: None,
            sidechain_amount: 0.0,
            conv_mix: 0.0,
            conv_decay_seconds: 1.0,
            insert: None,
            id: usize::MAX,
            delay_frames: 0,
            insert_latency_frames: 0,
        }
    }
}

/// A named bus track: receives sends from [`MixTrack::bus_sends`], runs
/// its own stateful FX chain, then `gain` (return fader, post-FX) into
/// the master. Muted buses still process FX so tails stay continuous.
#[derive(Clone, Debug)]
pub struct MixBus {
    pub name: String,
    pub fx: ChainParams,
    pub gain: f32,
    pub mute: bool,
}

impl MixBus {
    pub fn new(name: impl Into<String>, fx: ChainParams, gain: f32) -> Self {
        Self {
            name: name.into(),
            fx,
            gain,
            mute: false,
        }
    }
}

/// Block-based mixer with persistent per-track FX state and a shared
/// reverb bus. Call `process_block` with sequential `start_frame`s for
/// correct FX tails; call `reset_fx` after seeking.
///
/// Signal order per block: each track's source (tempo-mapped when
/// tempo markers are set) -> gain/pan -> FX chain -> convolution ->
/// sidechain ducking -> master sum + legacy reverb bus send + named
/// bus sends. Named buses run their FX chain and return gain into the
/// master; the metronome click is added; the sum is tanh soft-clipped
/// and scaled by `master_gain`; the key-envelope pitch shift applies
/// to the master; finally the punch region silences everything
/// outside it (all FX/pitch state still runs).
///
/// Musical positions (tempo, metronome, key envelope, punch) are
/// computed from the loop-mapped timeline frame.
pub struct BlockMixer {
    pub tracks: Vec<MixTrack>,
    pub buses: Vec<MixBus>,
    pub sample_rate: u32,
    /// (start_frame, end_frame); timeline frames at/after start wrap inside.
    pub loop_region: Option<(usize, usize)>,
    pub master_gain: f32,
    /// Wet level of the shared reverb bus return.
    pub bus_return: f32,
    /// Metronome click on/off.
    pub metronome: bool,
    /// Metronome tempo when no tempo markers are set (with markers,
    /// clicks follow the tempo map instead).
    pub bpm: f64,
    /// Beats per bar; the first beat of each bar is accented.
    pub beats_per_bar: u32,
    /// (start_frame, end_frame): output is silenced outside this
    /// region. FX state still runs. `None` = no punch gating.
    pub punch_region: Option<(usize, usize)>,
    /// Tempo the track sources were rendered at. With no tempo
    /// markers the sources play back 1:1 exactly as before.
    pub project_bpm: f64,
    /// Tempo changes as `(beat, bpm)`, any order; a marker's bpm
    /// applies from its beat until the next marker. Before the first
    /// marker the tempo is `project_bpm`. Markers with non-positive
    /// or non-finite bpm are ignored; on duplicate beats the later
    /// entry wins.
    pub tempo_markers: Vec<(f64, f64)>,
    /// Key envelope as `(beat, semitones)`, applied to the master via
    /// a granular pitch shifter. Piecewise-linear between points,
    /// held before the first / after the last. Beats follow the tempo
    /// map, or `project_bpm` when no markers are set. Empty (or
    /// all-zero) bypasses the shifter entirely.
    pub key_env: Vec<(f32, f32)>,
    /// Overall insert latency the graph is compensating for; the
    /// metronome is delayed by this so clicks align with tracks.
    pub latency_frames: usize,
    /// Shared peak sink for per-track and per-bus meters:
    /// `[tracks..., buses...]`. Values accumulate until the GUI reads
    /// them (the producer thread updates this, not the audio callback).
    pub meter_sink: Option<MeterSink>,
    states: Vec<FxChainState>,
    conv_states: Vec<ConvState>,
    sidechain_envs: Vec<f32>,
    delay_lines: Vec<Vec<f32>>,
    delay_idx: Vec<usize>,
    track_bufs: Vec<Vec<f32>>,
    duck_bufs: Vec<Vec<f32>>,
    bus_states: Vec<FxChainState>,
    bus_bufs: Vec<Vec<f32>>,
    bus: FxState,
    bus_buf: Vec<f32>,
    pitch: PitchShiftState,
    metro_click_remaining: usize,
    metro_click_total: usize,
    metro_click_freq: f32,
    metro_click_amp: f32,
    metro_last_frame: Option<usize>,
    metro_last_beat_floor: i64,
}

/// Piecewise tempo-map integration: frame -> beat.
fn frame_to_beat_calc(sr: f64, project_bpm: f64, markers: &[(f64, f64)], frame: usize) -> f64 {
    let mut beat = 0.0f64;
    let mut cursor = 0.0f64; // frame at `beat`
    let mut bpm = project_bpm;
    for &(marker_beat, marker_bpm) in markers {
        if marker_beat <= beat {
            bpm = marker_bpm;
            continue;
        }
        let segment_frames = (marker_beat - beat) * sr * 60.0 / bpm;
        if (frame as f64) < cursor + segment_frames {
            return beat + (frame as f64 - cursor) * bpm / (sr * 60.0);
        }
        cursor += segment_frames;
        beat = marker_beat;
        bpm = marker_bpm;
    }
    beat + (frame as f64 - cursor) * bpm / (sr * 60.0)
}

impl BlockMixer {
    pub fn new(sample_rate: u32) -> Self {
        let sample_rate = sanitize_sample_rate(sample_rate);
        Self {
            tracks: Vec::new(),
            buses: Vec::new(),
            sample_rate,
            loop_region: None,
            master_gain: 1.0,
            bus_return: 1.0,
            metronome: false,
            bpm: 120.0,
            beats_per_bar: 4,
            punch_region: None,
            project_bpm: 120.0,
            tempo_markers: Vec::new(),
            key_env: Vec::new(),
            latency_frames: 0,
            meter_sink: None,
            states: Vec::new(),
            conv_states: Vec::new(),
            sidechain_envs: Vec::new(),
            delay_lines: Vec::new(),
            delay_idx: Vec::new(),
            track_bufs: Vec::new(),
            duck_bufs: Vec::new(),
            bus_states: Vec::new(),
            bus_bufs: Vec::new(),
            bus: FxState::new(
                sample_rate,
                FxParams {
                    reverb_mix: 1.0,
                    ..FxParams::default()
                },
            ),
            bus_buf: Vec::new(),
            pitch: PitchShiftState::new(sample_rate),
            metro_click_remaining: 0,
            metro_click_total: 1,
            metro_click_freq: 1_200.0,
            metro_click_amp: 0.0,
            metro_last_frame: None,
            metro_last_beat_floor: i64::MIN,
        }
    }

    pub fn add_track(&mut self, track: MixTrack) -> usize {
        self.sync_state_vecs();
        self.states
            .push(FxChainState::new(self.sample_rate, track.fx));
        self.conv_states.push(ConvState::new(
            self.sample_rate,
            track.conv_mix,
            track.conv_decay_seconds,
        ));
        self.sidechain_envs.push(0.0);
        self.delay_lines.push(Vec::new());
        self.delay_idx.push(0);
        self.track_bufs.push(Vec::new());
        self.duck_bufs.push(Vec::new());
        self.tracks.push(track);
        self.tracks.len() - 1
    }

    /// Add a named bus track; returns its index for
    /// [`MixTrack::bus_sends`].
    pub fn add_bus(&mut self, name: impl Into<String>, fx: ChainParams, gain: f32) -> usize {
        self.sync_state_vecs();
        self.bus_states
            .push(FxChainState::new(self.sample_rate, fx));
        self.bus_bufs.push(Vec::new());
        self.buses.push(MixBus::new(name, fx, gain));
        self.buses.len() - 1
    }

    /// Rebuild all FX state at a new sample rate (device rate adaptation).
    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        if sample_rate == 0 {
            return;
        }
        let sample_rate = sanitize_sample_rate(sample_rate);
        if sample_rate == self.sample_rate {
            return;
        }
        self.sample_rate = sample_rate;
        self.states = self
            .tracks
            .iter()
            .map(|t| FxChainState::new(sample_rate, t.fx))
            .collect();
        self.conv_states = self
            .tracks
            .iter()
            .map(|t| ConvState::new(sample_rate, t.conv_mix, t.conv_decay_seconds))
            .collect();
        self.bus_states = self
            .buses
            .iter()
            .map(|b| FxChainState::new(sample_rate, b.fx))
            .collect();
        self.bus = FxState::new(
            sample_rate,
            FxParams {
                reverb_mix: 1.0,
                ..FxParams::default()
            },
        );
        self.pitch.set_sample_rate(sample_rate);
        self.metro_click_remaining = 0;
        self.metro_last_frame = None;
    }

    pub fn reset_fx(&mut self) {
        for s in &mut self.states {
            s.reset();
        }
        for s in &mut self.conv_states {
            s.reset();
        }
        for s in &mut self.bus_states {
            s.reset();
        }
        self.sidechain_envs.fill(0.0);
        for line in &mut self.delay_lines {
            line.fill(0.0);
        }
        self.bus.reset();
        self.pitch.reset();
        self.metro_click_remaining = 0;
        self.metro_last_frame = None;
    }

    /// Longest track source, in frames.
    pub fn total_frames(&self) -> usize {
        self.tracks
            .iter()
            .map(|t| t.source.len() / 2)
            .max()
            .unwrap_or(0)
    }

    fn map_frame(&self, frame: usize) -> usize {
        match self.loop_region {
            Some((s, e)) if e > s && frame >= s => s + (frame - s) % (e - s),
            _ => frame,
        }
    }

    fn valid_project_bpm(&self) -> f64 {
        if self.project_bpm.is_finite() && self.project_bpm > 0.0 {
            self.project_bpm.clamp(1.0, 1_000.0)
        } else {
            120.0
        }
    }

    /// Effective rate for musical math even if the pub field was
    /// poked directly after construction.
    fn effective_sample_rate(&self) -> u32 {
        sanitize_sample_rate(self.sample_rate)
    }

    /// Sorted, sanitised tempo markers (later duplicate beat wins).
    fn sorted_markers(&self) -> Vec<(f64, f64)> {
        let mut markers: Vec<(f64, f64)> = self
            .tempo_markers
            .iter()
            .copied()
            .filter(|(beat, bpm)| beat.is_finite() && bpm.is_finite() && *bpm > 0.0)
            .map(|(beat, bpm)| (beat, bpm.clamp(1.0, 1_000.0)))
            .collect();
        markers.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        markers.dedup_by(|later, earlier| {
            if later.0 == earlier.0 {
                *earlier = *later;
                true
            } else {
                false
            }
        });
        markers
    }

    /// Timeline frame -> beat position, integrating the tempo map
    /// piecewise. With no markers this is `frame` at `project_bpm`.
    pub fn frame_to_beat(&self, frame: usize) -> f64 {
        self.frame_to_beat_with(&self.sorted_markers(), frame)
    }

    fn frame_to_beat_with(&self, markers: &[(f64, f64)], frame: usize) -> f64 {
        frame_to_beat_calc(
            self.effective_sample_rate() as f64,
            self.valid_project_bpm(),
            markers,
            frame,
        )
    }

    /// Beat position -> timeline frame (fractional; round as needed).
    /// Inverse of [`frame_to_beat`](Self::frame_to_beat).
    pub fn beat_to_frame(&self, beat: f64) -> f64 {
        if !beat.is_finite() {
            return 0.0;
        }
        let sr = self.effective_sample_rate() as f64;
        let markers = self.sorted_markers();
        let mut cur_beat = 0.0f64;
        let mut cursor = 0.0f64;
        let mut bpm = self.valid_project_bpm();
        for (marker_beat, marker_bpm) in markers {
            if marker_beat <= cur_beat {
                bpm = marker_bpm;
                continue;
            }
            if beat < marker_beat {
                return (cursor + (beat - cur_beat) * sr * 60.0 / bpm).clamp(-f64::MAX, f64::MAX);
            }
            cursor += (marker_beat - cur_beat) * sr * 60.0 / bpm;
            cur_beat = marker_beat;
            bpm = marker_bpm;
        }
        (cursor + (beat - cur_beat) * sr * 60.0 / bpm).clamp(-f64::MAX, f64::MAX)
    }

    /// Tempo in effect at a beat position.
    pub fn bpm_at_beat(&self, beat: f64) -> f64 {
        self.bpm_at_beat_with(&self.sorted_markers(), beat)
    }

    fn bpm_at_beat_with(&self, markers: &[(f64, f64)], beat: f64) -> f64 {
        let mut bpm = self.valid_project_bpm();
        for &(marker_beat, marker_bpm) in markers {
            if marker_beat <= beat {
                bpm = marker_bpm;
            } else {
                break;
            }
        }
        bpm
    }

    /// Beat position: the tempo map when markers exist, otherwise
    /// `fallback_bpm` (`bpm` for the metronome, `project_bpm` for the
    /// key envelope).
    fn musical_beat_with(
        &self,
        markers: &[(f64, f64)],
        mapped_frame: usize,
        fallback_bpm: f64,
    ) -> f64 {
        if !markers.is_empty() {
            self.frame_to_beat_with(markers, mapped_frame)
        } else {
            let bpm = if fallback_bpm.is_finite() && fallback_bpm > 0.0 {
                fallback_bpm.clamp(1.0, 1_000.0)
            } else {
                self.valid_project_bpm()
            };
            mapped_frame as f64 * bpm / (self.effective_sample_rate() as f64 * 60.0)
        }
    }

    fn sorted_key_points(&self) -> Vec<(f32, f32)> {
        let mut points: Vec<(f32, f32)> = self
            .key_env
            .iter()
            .copied()
            .filter(|(b, s)| b.is_finite() && s.is_finite())
            .map(|(b, s)| (b, s.clamp(-36.0, 36.0)))
            .collect();
        points.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        points
    }

    fn key_semitones_at(points: &[(f32, f32)], beat: f64) -> f32 {
        if points.is_empty() {
            return 0.0;
        }
        let beat = beat as f32;
        if beat <= points[0].0 {
            return points[0].1;
        }
        for pair in points.windows(2) {
            let (b0, s0) = pair[0];
            let (b1, s1) = pair[1];
            if beat <= b1 {
                if b1 <= b0 {
                    return s1;
                }
                let t = (beat - b0) / (b1 - b0);
                return s0 + (s1 - s0) * t;
            }
        }
        points[points.len() - 1].1
    }

    fn sync_state_vecs(&mut self) {
        // Deleting tracks/buses (directly, via the pub vecs) must drop
        // their DSP state too, or the next track added inherits a
        // stale (possibly NaN-poisoned) FX chain by position.
        let n = self.tracks.len();
        self.states.truncate(n);
        self.conv_states.truncate(n);
        self.sidechain_envs.truncate(n);
        self.delay_lines.truncate(n);
        self.delay_idx.truncate(n);
        self.track_bufs.truncate(n);
        self.duck_bufs.truncate(n);
        let b = self.buses.len();
        self.bus_states.truncate(b);
        self.bus_bufs.truncate(b);
        // Keep state vecs in sync if caller pushed tracks/buses directly.
        while self.states.len() < self.tracks.len() {
            let i = self.states.len();
            self.states
                .push(FxChainState::new(self.sample_rate, self.tracks[i].fx));
            self.conv_states.push(ConvState::new(
                self.sample_rate,
                self.tracks[i].conv_mix,
                self.tracks[i].conv_decay_seconds,
            ));
            self.sidechain_envs.push(0.0);
            self.delay_lines.push(Vec::new());
            self.delay_idx.push(0);
            self.track_bufs.push(Vec::new());
            self.duck_bufs.push(Vec::new());
        }
        while self.bus_states.len() < self.buses.len() {
            let i = self.bus_states.len();
            self.bus_states
                .push(FxChainState::new(self.sample_rate, self.buses[i].fx));
            self.bus_bufs.push(Vec::new());
        }
    }

    /// Mix `out.len()/2` frames starting at timeline `start_frame` into
    /// interleaved stereo `out` (overwritten, tanh soft-clipped master).
    pub fn process_block(&mut self, out: &mut [f32], start_frame: usize) {
        let frames = out.len() / 2;
        out.fill(0.0);
        if frames == 0 {
            return;
        }
        self.sync_state_vecs();
        for buf in self
            .track_bufs
            .iter_mut()
            .chain(self.bus_bufs.iter_mut())
            .chain(self.duck_bufs.iter_mut())
        {
            buf.resize(frames * 2, 0.0);
            buf.fill(0.0);
        }
        self.bus_buf.resize(frames * 2, 0.0);
        self.bus_buf.fill(0.0);
        let any_solo = self.tracks.iter().any(|t| t.solo && !t.mute);
        let markers = self.sorted_markers();
        let has_markers = !markers.is_empty();
        let sr = self.effective_sample_rate() as f64;
        let project_bpm = self.valid_project_bpm();

        // 1. Render every track into its own buffer (post gain/pan,
        //    post FX, post convolution), before any ducking/summing.
        for (i, track) in self.tracks.iter_mut().enumerate() {
            let audible = !track.mute && (!any_solo || track.solo);
            let pan = clamp_finite(track.pan, 0.0, -1.0, 1.0);
            let gain = sanitize_gain(track.gain);
            let gl = gain * ((1.0 - pan) / 2.0).sqrt() * std::f32::consts::SQRT_2;
            let gr = gain * ((1.0 + pan) / 2.0).sqrt() * std::f32::consts::SQRT_2;
            let src_frames = track.source.len() / 2;
            let loop_region = self.loop_region;
            for f in 0..frames {
                let timeline = start_frame.saturating_add(f);
                let mapped = match loop_region {
                    Some((ls, le)) if le > ls && timeline >= ls => ls + (timeline - ls) % (le - ls),
                    _ => timeline,
                };
                let (l, r) = if !audible || src_frames == 0 {
                    (0.0, 0.0)
                } else if has_markers {
                    // Source was rendered at project_bpm: one beat of
                    // source spans sr*60/project_bpm frames, so the
                    // source position is beat * sr*60/project_bpm.
                    // At double tempo the beat advances twice as fast
                    // per output frame and the source is consumed at
                    // twice the rate (half the duration).
                    let beat = frame_to_beat_calc(sr, project_bpm, &markers, mapped);
                    let pos = beat * sr * 60.0 / project_bpm;
                    if pos < 0.0 || pos >= src_frames as f64 {
                        (0.0, 0.0)
                    } else {
                        let i0 = pos.floor() as usize;
                        let frac = (pos - i0 as f64) as f32;
                        let i1 = (i0 + 1).min(src_frames - 1);
                        (
                            (clean_sample(track.source[i0 * 2]) * (1.0 - frac)
                                + clean_sample(track.source[i1 * 2]) * frac)
                                * gl,
                            (clean_sample(track.source[i0 * 2 + 1]) * (1.0 - frac)
                                + clean_sample(track.source[i1 * 2 + 1]) * frac)
                                * gr,
                        )
                    }
                } else if mapped < src_frames {
                    (
                        clean_sample(track.source[mapped * 2]) * gl,
                        clean_sample(track.source[mapped * 2 + 1]) * gr,
                    )
                } else {
                    (0.0, 0.0)
                };
                self.track_bufs[i][f * 2] = l;
                self.track_bufs[i][f * 2 + 1] = r;
            }
            // FX runs even when muted so tails/state stay continuous.
            self.states[i].set_params(track.fx);
            self.states[i].process(&mut self.track_bufs[i]);
            self.conv_states[i].set_params(track.conv_mix, track.conv_decay_seconds);
            self.conv_states[i].process(&mut self.track_bufs[i]);
            if let Some(insert) = track.insert.as_mut() {
                insert(&mut self.track_bufs[i]);
                // A plug-in emitting NaN/inf must not poison the bus,
                // sidechain envelope or meters downstream.
                for sample in &mut self.track_bufs[i] {
                    *sample = clean_sample(*sample);
                }
            }
            // Latency compensation delay line (post-insert).
            let delay = track.delay_frames.min(MAX_DELAY_FRAMES);
            if delay > 0 {
                let cap = delay * 2;
                if self.delay_lines[i].len() != cap {
                    self.delay_lines[i] = vec![0.0; cap];
                    self.delay_idx[i] = 0;
                }
                let mut idx = self.delay_idx[i] % delay;
                for f in 0..frames {
                    let l = self.track_bufs[i][f * 2];
                    let r = self.track_bufs[i][f * 2 + 1];
                    self.track_bufs[i][f * 2] = self.delay_lines[i][idx * 2];
                    self.track_bufs[i][f * 2 + 1] = self.delay_lines[i][idx * 2 + 1];
                    self.delay_lines[i][idx * 2] = l;
                    self.delay_lines[i][idx * 2 + 1] = r;
                    idx = (idx + 1) % delay;
                }
                self.delay_idx[i] = idx;
            } else if !self.delay_lines[i].is_empty() {
                self.delay_lines[i].clear();
                self.delay_idx[i] = 0;
            }
        }

        // 2. Sidechain ducking. Gains are computed for every track
        //    first, from pre-duck source buffers, so chains
        //    (A ducks B ducks C) don't depend on track order.
        let attack = 1.0 - (-1.0 / (0.001 * self.effective_sample_rate() as f32)).exp();
        let release = 1.0 - (-1.0 / (0.100 * self.effective_sample_rate() as f32)).exp();
        for i in 0..self.tracks.len() {
            let (source, amount) = (
                self.tracks[i].sidechain_from,
                clamp_finite(self.tracks[i].sidechain_amount, 0.0, 0.0, 1.0),
            );
            let source = source.filter(|&s| s < self.tracks.len() && amount > 0.0);
            match source {
                None => {
                    self.sidechain_envs[i] = clean_sample(self.sidechain_envs[i] * (1.0 - release));
                    self.duck_bufs[i].fill(1.0);
                }
                Some(source) => {
                    let mut env = clean_sample(self.sidechain_envs[i]);
                    for f in 0..frames {
                        let level = self.track_bufs[source][f * 2]
                            .abs()
                            .max(self.track_bufs[source][f * 2 + 1].abs());
                        let coeff = if level > env { attack } else { release };
                        env = clean_sample(env + (clean_sample(level) - env) * coeff);
                        self.duck_bufs[i][f] = 1.0 - amount * env.clamp(0.0, 1.0);
                    }
                    self.sidechain_envs[i] = env;
                }
            }
        }
        for i in 0..self.tracks.len() {
            if self.tracks[i].sidechain_from.is_some()
                && clamp_finite(self.tracks[i].sidechain_amount, 0.0, 0.0, 1.0) > 0.0
            {
                for f in 0..frames {
                    let duck = self.duck_bufs[i][f];
                    self.track_bufs[i][f * 2] *= duck;
                    self.track_bufs[i][f * 2 + 1] *= duck;
                }
            }
        }

        // 3. Sum tracks to master, legacy reverb bus and named buses.
        let mut track_peaks = vec![(0.0f32, 0.0f32); self.tracks.len()];
        for (i, track) in self.tracks.iter().enumerate() {
            let audible = !track.mute && (!any_solo || track.solo);
            if !audible {
                continue;
            }
            let mut peak_l = 0.0f32;
            let mut peak_r = 0.0f32;
            for f in 0..frames {
                let l = self.track_bufs[i][f * 2];
                let r = self.track_bufs[i][f * 2 + 1];
                peak_l = peak_l.max(l.abs());
                peak_r = peak_r.max(r.abs());
                out[f * 2] += l;
                out[f * 2 + 1] += r;
                let bus_send = sanitize_send(track.bus_send);
                if bus_send != 0.0 {
                    self.bus_buf[f * 2] += l * bus_send;
                    self.bus_buf[f * 2 + 1] += r * bus_send;
                }
                for &(bus_idx, level) in &track.bus_sends {
                    let level = sanitize_send(level);
                    if level != 0.0 {
                        if let Some(buf) = self.bus_bufs.get_mut(bus_idx) {
                            buf[f * 2] += l * level;
                            buf[f * 2 + 1] += r * level;
                        }
                    }
                }
            }
            track_peaks[i] = (peak_l, peak_r);
        }

        // 4. Named buses: FX chain, then return gain, into master.
        //    Processed every block (even muted) for tails.
        let mut bus_peaks = vec![(0.0f32, 0.0f32); self.buses.len()];
        for (i, bus) in self.buses.iter().enumerate() {
            self.bus_states[i].set_params(bus.fx);
            self.bus_states[i].process(&mut self.bus_bufs[i]);
            let bus_gain = sanitize_gain(bus.gain);
            if !bus.mute && bus_gain != 0.0 {
                let mut peak_l = 0.0f32;
                let mut peak_r = 0.0f32;
                for f in 0..frames {
                    let l = clean_sample(self.bus_bufs[i][f * 2]) * bus_gain;
                    let r = clean_sample(self.bus_bufs[i][f * 2 + 1]) * bus_gain;
                    peak_l = peak_l.max(l.abs());
                    peak_r = peak_r.max(r.abs());
                    out[f * 2] += l;
                    out[f * 2 + 1] += r;
                }
                bus_peaks[i] = (peak_l, peak_r);
            }
        }
        if let Some(sink) = &self.meter_sink {
            if let Ok(mut values) = sink.lock() {
                let total = self.tracks.len() + self.buses.len();
                if values.len() < total {
                    values.resize(total, (0.0, 0.0));
                } else {
                    values.truncate(total);
                }
                for (i, (l, r)) in track_peaks.iter().enumerate() {
                    values[i].0 = values[i].0.max(*l);
                    values[i].1 = values[i].1.max(*r);
                }
                let offset = self.tracks.len();
                for (i, (l, r)) in bus_peaks.iter().enumerate() {
                    values[offset + i].0 = values[offset + i].0.max(*l);
                    values[offset + i].1 = values[offset + i].1.max(*r);
                }
            }
        }

        // 5. Shared reverb bus (processed every block for tails).
        self.bus.process(&mut self.bus_buf);
        let bus_return = sanitize_send(self.bus_return);
        for (o, b) in out.iter_mut().zip(self.bus_buf.iter()) {
            *o += clean_sample(*b) * bus_return;
        }

        // 6. Metronome click, triggered statefully at beat boundaries.
        if self.metronome {
            let click_len = ((self.effective_sample_rate() as f32 * 0.03) as usize).max(1);
            for f in 0..frames {
                // Clicks delayed by the compensated insert latency so
                // they align with the (delayed) tracks.
                let mapped = self
                    .map_frame(start_frame.saturating_add(f))
                    .saturating_sub(self.latency_frames);
                let beat = self
                    .musical_beat_with(&markers, mapped, self.bpm)
                    .clamp(-4.0e15, 4.0e15);
                let floor = beat.floor() as i64;
                let contiguous = self.metro_last_frame == Some(mapped.wrapping_sub(1));
                let trigger = if contiguous {
                    floor > self.metro_last_beat_floor
                } else {
                    // Seek / loop wrap / first block: click only when
                    // landing within about a frame past a beat (or a
                    // hair before one, from float rounding).
                    let frac = beat - floor as f64;
                    let eff_bpm = if markers.is_empty() {
                        if self.bpm.is_finite() && self.bpm > 0.0 {
                            self.bpm.clamp(1.0, 1_000.0)
                        } else {
                            self.valid_project_bpm()
                        }
                    } else {
                        self.bpm_at_beat_with(&markers, beat)
                    };
                    let beat_per_frame = eff_bpm / (sr.max(1.0) * 60.0);
                    frac <= beat_per_frame * 1.5 || frac > 1.0 - 1e-9
                };
                if trigger {
                    let per_bar = self.beats_per_bar.max(1) as i64;
                    let accent = floor.rem_euclid(per_bar) == 0;
                    self.metro_click_remaining = click_len;
                    self.metro_click_total = click_len;
                    self.metro_click_freq = if accent { 2_000.0 } else { 1_200.0 };
                    self.metro_click_amp = if accent { 0.5 } else { 0.35 };
                }
                self.metro_last_frame = Some(mapped);
                self.metro_last_beat_floor = floor;
                if self.metro_click_remaining > 0 {
                    let elapsed = self.metro_click_total - self.metro_click_remaining;
                    let t = elapsed as f32 / self.effective_sample_rate() as f32;
                    let env = (-t * 90.0).exp();
                    let click = (std::f32::consts::TAU * self.metro_click_freq * t).sin()
                        * env
                        * self.metro_click_amp;
                    out[f * 2] += click;
                    out[f * 2 + 1] += click;
                    self.metro_click_remaining -= 1;
                }
            }
        } else {
            self.metro_last_frame = None;
            self.metro_click_remaining = 0;
        }

        // 7. Master soft clip + gain.
        let master_gain = sanitize_gain(self.master_gain);
        for sample in out.iter_mut() {
            *sample = clean_sample(*sample).tanh() * master_gain;
        }

        // 8. Key-envelope pitch shift on the master.
        let key_points = self.sorted_key_points();
        let key_active = key_points.iter().any(|(_, s)| s.abs() > 0.001);
        if key_active {
            for f in 0..frames {
                let mapped = self.map_frame(start_frame.saturating_add(f));
                let beat = self.musical_beat_with(&markers, mapped, project_bpm);
                self.pitch
                    .set_semitones(Self::key_semitones_at(&key_points, beat));
                let (l, r) = self.pitch.process_frame(out[f * 2], out[f * 2 + 1]);
                out[f * 2] = l;
                out[f * 2 + 1] = r;
            }
        }

        // 9. Punch gate last, so pitch/FX tails can't leak outside.
        if let Some((punch_start, punch_end)) = self.punch_region {
            for f in 0..frames {
                let mapped = self.map_frame(start_frame.saturating_add(f));
                if mapped < punch_start || mapped >= punch_end {
                    out[f * 2] = 0.0;
                    out[f * 2 + 1] = 0.0;
                }
            }
        }
    }
}

impl BlockMixer {
    /// Carry DSP state (FX chains, convolution, sidechain envelopes,
    /// delay lines, bus state, pitch shifter, metronome) and insert
    /// instances over from a previous snapshot, matching tracks by
    /// `id` (position when anonymous) and buses by name. Params come
    /// from `self`; only state moves. Used on snapshot swap so tails
    /// and plug-in instances survive live edits.
    pub fn adopt_state_from(&mut self, old: &mut BlockMixer) {
        self.sync_state_vecs();
        old.sync_state_vecs();
        for (i, track) in self.tracks.iter_mut().enumerate() {
            let j = if track.id != usize::MAX {
                old.tracks.iter().position(|o| o.id == track.id)
            } else if i < old.tracks.len() {
                Some(i)
            } else {
                None
            };
            let Some(j) = j else { continue };
            std::mem::swap(&mut self.states[i], &mut old.states[j]);
            std::mem::swap(&mut self.conv_states[i], &mut old.conv_states[j]);
            self.sidechain_envs[i] = old.sidechain_envs[j];
            std::mem::swap(&mut self.delay_lines[i], &mut old.delay_lines[j]);
            self.delay_idx[i] = old.delay_idx[j];
            if old.tracks[j].insert.is_some() {
                // Keep the running plug-in instance; drop the fresh one.
                track.insert = old.tracks[j].insert.take();
                track.insert_latency_frames = old.tracks[j].insert_latency_frames;
            }
        }
        for (i, bus) in self.buses.iter().enumerate() {
            if let Some(j) = old.buses.iter().position(|o| o.name == bus.name) {
                std::mem::swap(&mut self.bus_states[i], &mut old.bus_states[j]);
            }
        }
        std::mem::swap(&mut self.bus, &mut old.bus);
        std::mem::swap(&mut self.pitch, &mut old.pitch);
        self.metro_click_remaining = old.metro_click_remaining;
        self.metro_click_total = old.metro_click_total;
        self.metro_click_freq = old.metro_click_freq;
        self.metro_click_amp = old.metro_click_amp;
        self.metro_last_frame = old.metro_last_frame;
        self.metro_last_beat_floor = old.metro_last_beat_floor;
    }

    /// Max insert latency across tracks, in frames.
    pub fn max_insert_latency(&self) -> usize {
        self.tracks
            .iter()
            .map(|t| t.insert_latency_frames)
            .max()
            .unwrap_or(0)
    }

    /// Set per-track compensation delays from insert latencies:
    /// every track delayed by `max - own`, metronome by `max`.
    /// Returns the max latency.
    pub fn apply_latency_compensation(&mut self) -> usize {
        let max = self.max_insert_latency().min(MAX_DELAY_FRAMES);
        for track in &mut self.tracks {
            track.delay_frames = max.saturating_sub(track.insert_latency_frames);
        }
        self.latency_frames = max;
        max
    }
}

/// Shared slot the GUI posts rebuilt mixer snapshots into; the
/// producer installs them at a block boundary.
pub type SnapshotSlot = Arc<Mutex<Option<BlockMixer>>>;

pub fn snapshot_slot() -> SnapshotSlot {
    Arc::new(Mutex::new(None))
}

/// Mixer source with session-snapshot live edits: renders from the
/// current [`BlockMixer`], checks the slot between blocks, and on a
/// new snapshot crossfades (equal-power, `fade_frames`) from old to
/// new at the same frame position, carrying DSP state/inserts over
/// via [`BlockMixer::adopt_state_from`].
pub struct SnapshotMixer {
    current: BlockMixer,
    fading: Option<(BlockMixer, usize)>,
    slot: SnapshotSlot,
    frame: usize,
    fade_frames: usize,
    scratch: Vec<f32>,
    pub swaps: usize,
}

impl SnapshotMixer {
    pub fn new(mixer: BlockMixer, slot: SnapshotSlot, start_frame: usize) -> Self {
        Self {
            current: mixer,
            fading: None,
            slot,
            frame: start_frame,
            fade_frames: 128,
            scratch: Vec::new(),
            swaps: 0,
        }
    }
    pub fn set_fade_frames(&mut self, frames: usize) {
        self.fade_frames = frames.min(MAX_DELAY_FRAMES);
    }
    pub fn frame(&self) -> usize {
        self.frame
    }
    /// Install a pending snapshot now (also done automatically in
    /// `process_block`). Returns true if one was installed.
    pub fn poll_snapshot(&mut self) -> bool {
        let pending = self.slot.try_lock().ok().and_then(|mut s| s.take());
        match pending {
            Some(mut next) => {
                next.adopt_state_from(&mut self.current);
                let old = std::mem::replace(&mut self.current, next);
                self.fading = if self.fade_frames > 0 {
                    Some((old, 0))
                } else {
                    None
                };
                self.swaps += 1;
                true
            }
            None => false,
        }
    }
    pub fn process_block(&mut self, out: &mut [f32]) {
        self.poll_snapshot();
        let frames = out.len() / 2;
        self.current.process_block(out, self.frame);
        if let Some((old, done)) = &mut self.fading {
            let n = (self.fade_frames - *done).min(frames);
            if n > 0 {
                self.scratch.resize(n * 2, 0.0);
                old.process_block(&mut self.scratch[..n * 2], self.frame);
                for f in 0..n {
                    let t = (*done + f) as f32 / self.fade_frames as f32;
                    let (g_old, g_new) = (
                        (t * std::f32::consts::FRAC_PI_2).cos(),
                        (t * std::f32::consts::FRAC_PI_2).sin(),
                    );
                    out[f * 2] = self.scratch[f * 2] * g_old + out[f * 2] * g_new;
                    out[f * 2 + 1] = self.scratch[f * 2 + 1] * g_old + out[f * 2 + 1] * g_new;
                }
                *done += n;
            }
            if *done >= self.fade_frames {
                self.fading = None;
            }
        }
        self.frame = self.frame.saturating_add(frames);
    }
}

/// Producer half: renders from a closure into the ring. Factored out so
/// ring logic is testable without an audio device.
pub struct RingFiller<F: FnMut(&mut [f32])> {
    producer: rtrb::Producer<f32>,
    source: F,
    block: Vec<f32>,
    pub frames_written: usize,
}

impl<F: FnMut(&mut [f32])> RingFiller<F> {
    pub fn new(producer: rtrb::Producer<f32>, source: F) -> Self {
        Self {
            producer,
            source,
            block: vec![0.0; 512 * 2],
            frames_written: 0,
        }
    }

    /// Fill all free ring space; returns frames written this call.
    pub fn fill_available(&mut self) -> usize {
        let mut written = 0;
        loop {
            let free_frames = self.producer.slots() / 2;
            if free_frames == 0 {
                break;
            }
            let n = free_frames.min(512);
            (self.source)(&mut self.block[..n * 2]);
            for &s in &self.block[..n * 2] {
                // slots() guaranteed room; ignore the impossible error.
                let _ = self.producer.push(s);
            }
            written += n;
            self.frames_written += n;
        }
        written
    }
}

/// Consumer half: drains the ring into an output slice, silence on
/// underrun. This is all the cpal callback does.
pub struct RingDrainer {
    consumer: rtrb::Consumer<f32>,
    pub underrun_frames: Arc<AtomicUsize>,
    pub position_frames: Arc<AtomicUsize>,
    /// Output gain (f32 bits), settable live from the GUI thread.
    pub gain: Arc<AtomicU32>,
    /// Peak |sample| since last read (f32 bits), per channel.
    pub peak_l: Arc<AtomicU32>,
    pub peak_r: Arc<AtomicU32>,
}

impl RingDrainer {
    pub fn new(consumer: rtrb::Consumer<f32>) -> Self {
        Self {
            consumer,
            underrun_frames: Arc::new(AtomicUsize::new(0)),
            position_frames: Arc::new(AtomicUsize::new(0)),
            gain: Arc::new(AtomicU32::new(1.0f32.to_bits())),
            peak_l: Arc::new(AtomicU32::new(0)),
            peak_r: Arc::new(AtomicU32::new(0)),
        }
    }

    /// Fill interleaved output with `channels` per frame from stereo ring.
    pub fn drain_into(&mut self, out: &mut [f32], channels: usize) {
        let channels = channels.max(1);
        let gain = sanitize_gain(f32::from_bits(self.gain.load(Ordering::Relaxed)));
        let mut peak_l = 0.0f32;
        let mut peak_r = 0.0f32;
        let mut underruns = 0usize;
        let mut frames = 0usize;
        for chunk in out.chunks_mut(channels) {
            let l = self.consumer.pop().ok();
            let r = self.consumer.pop().ok();
            match (l, r) {
                (Some(l), Some(r)) => {
                    let (l, r) = (clean_sample(l) * gain, clean_sample(r) * gain);
                    peak_l = peak_l.max(l.abs());
                    peak_r = peak_r.max(r.abs());
                    for (c, s) in chunk.iter_mut().enumerate() {
                        *s = if c == 0 { l } else { r };
                    }
                }
                _ => {
                    underruns += 1;
                    chunk.fill(0.0);
                }
            }
            frames += 1;
        }
        if underruns > 0 {
            self.underrun_frames.fetch_add(underruns, Ordering::Relaxed);
        }
        self.position_frames.fetch_add(frames, Ordering::Relaxed);
        // f32 bits order like magnitude for non-negative values.
        self.peak_l.fetch_max(peak_l.to_bits(), Ordering::Relaxed);
        self.peak_r.fetch_max(peak_r.to_bits(), Ordering::Relaxed);
    }
}

/// Streaming player: producer thread -> rtrb ring -> cpal callback.
pub struct StreamingPlayer {
    stop: Arc<AtomicBool>,
    underruns: Arc<AtomicUsize>,
    position: Arc<AtomicUsize>,
    gain: Arc<AtomicU32>,
    peak_l: Arc<AtomicU32>,
    peak_r: Arc<AtomicU32>,
    pub sample_rate: u32,
    /// Settings this player was started with (requested, not
    /// necessarily honoured — see `sample_rate` for the actual rate).
    pub settings: AudioSettings,
    producer_thread: Option<std::thread::JoinHandle<()>>,
    _stream: cpal::Stream,
}

impl StreamingPlayer {
    /// Start with a source factory that receives the device sample rate
    /// (so mixers/FX can be built at the right rate).
    pub fn start_with<F, S>(ring_frames: usize, make_source: F) -> Result<Self, String>
    where
        F: FnOnce(u32) -> S,
        S: FnMut(&mut [f32]) + Send + 'static,
    {
        Self::start_with_settings(&AudioSettings::default(), ring_frames, make_source)
    }

    /// As [`start_with`](Self::start_with), honouring `settings`:
    /// named output device (unknown name = default device), sample
    /// rate and buffer size where a supported config range covers
    /// them, device defaults otherwise. The factory receives the
    /// actual device sample rate.
    pub fn start_with_settings<F, S>(
        settings: &AudioSettings,
        ring_frames: usize,
        make_source: F,
    ) -> Result<Self, String>
    where
        F: FnOnce(u32) -> S,
        S: FnMut(&mut [f32]) + Send + 'static,
    {
        let device =
            find_output_device(settings).ok_or_else(|| "no audio output device".to_string())?;
        let (config, channels, sample_rate) = choose_config(&device, settings, false)?;

        let ring_frames = ring_frames.clamp(1024, 1 << 20);
        let (producer, consumer) = rtrb::RingBuffer::<f32>::new(ring_frames * 2);
        let mut drainer = RingDrainer::new(consumer);
        let underruns = drainer.underrun_frames.clone();
        let position = drainer.position_frames.clone();
        let gain = drainer.gain.clone();
        let peak_l = drainer.peak_l.clone();
        let peak_r = drainer.peak_r.clone();

        let stop = Arc::new(AtomicBool::new(false));
        let stop_prod = stop.clone();
        let mut filler = RingFiller::new(producer, make_source(sample_rate));
        filler.fill_available(); // prefill before stream starts
        let producer_thread = std::thread::spawn(move || {
            while !stop_prod.load(Ordering::Relaxed) {
                if filler.fill_available() == 0 {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
            }
        });

        let stream = device
            .build_output_stream(
                config,
                move |out: &mut [f32], _| drainer.drain_into(out, channels),
                |err| eprintln!("audio stream error: {err}"),
                None,
            )
            .map_err(|e| {
                stop.store(true, Ordering::Relaxed);
                format!("could not open audio stream: {e}")
            })?;
        stream.play().map_err(|e| {
            stop.store(true, Ordering::Relaxed);
            format!("could not play: {e}")
        })?;

        Ok(Self {
            stop,
            underruns,
            position,
            gain,
            peak_l,
            peak_r,
            sample_rate,
            settings: settings.clone(),
            producer_thread: Some(producer_thread),
            _stream: stream,
        })
    }

    /// Start streaming a [`BlockMixer`] from `start_frame`, adapting the
    /// mixer to the device sample rate. The mixer is owned by the producer
    /// thread; rebuild/restart to change arrangement, or share state via
    /// your own atomics in a `start_with` closure for live tweaks.
    pub fn start_mixer(mut mixer: BlockMixer, start_frame: usize) -> Result<Self, String> {
        Self::start_with(8192, move |device_rate| {
            mixer.set_sample_rate(device_rate);
            mixer.reset_fx();
            let mut frame = start_frame;
            move |out: &mut [f32]| {
                mixer.process_block(out, frame);
                frame = frame.saturating_add(out.len() / 2);
            }
        })
    }

    /// As [`start_mixer`](Self::start_mixer) with explicit settings.
    pub fn start_mixer_with_settings(
        settings: &AudioSettings,
        mixer: BlockMixer,
        start_frame: usize,
    ) -> Result<Self, String> {
        Self::start_mixer_with_settings_ring(settings, 8192, mixer, start_frame)
    }

    /// As [`start_mixer_with_settings`](Self::start_mixer_with_settings)
    /// with an explicit streaming-ring size in frames (the caller's
    /// playback-buffering preference).
    pub fn start_mixer_with_settings_ring(
        settings: &AudioSettings,
        ring_frames: usize,
        mut mixer: BlockMixer,
        start_frame: usize,
    ) -> Result<Self, String> {
        Self::start_with_settings(settings, ring_frames, move |device_rate| {
            mixer.set_sample_rate(device_rate);
            mixer.reset_fx();
            let mut frame = start_frame;
            move |out: &mut [f32]| {
                mixer.process_block(out, frame);
                frame = frame.saturating_add(out.len() / 2);
            }
        })
    }

    /// Frames consumed by the device since start.
    pub fn position_frames(&self) -> usize {
        self.position.load(Ordering::Relaxed)
    }
    /// Live output gain applied in the device callback.
    pub fn set_gain(&self, gain: f32) {
        self.gain
            .store(sanitize_gain(gain).to_bits(), Ordering::Relaxed);
    }
    pub fn gain(&self) -> f32 {
        f32::from_bits(self.gain.load(Ordering::Relaxed))
    }
    /// Peak level per channel since the last call (resets to 0).
    pub fn take_peaks(&self) -> (f32, f32) {
        (
            f32::from_bits(self.peak_l.swap(0, Ordering::Relaxed)),
            f32::from_bits(self.peak_r.swap(0, Ordering::Relaxed)),
        )
    }
    pub fn underruns(&self) -> usize {
        self.underruns.load(Ordering::Relaxed)
    }
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.producer_thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for StreamingPlayer {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pitch_shift_octave_up_doubles_zero_crossings() {
        let sr = 44_100u32;
        let frames = sr as usize;
        let input: Vec<f32> = (0..frames)
            .flat_map(|i| {
                let v = (std::f32::consts::TAU * 440.0 * i as f32 / sr as f32).sin() * 0.5;
                [v, v]
            })
            .collect();
        let crossings = |s: &[f32]| -> usize {
            s[s.len() / 2..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|f| f[0])
                .collect::<Vec<_>>()
                .windows(2)
                .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
                .count()
        };
        let mut shifted = input.clone();
        let mut state = PitchShiftState::new(sr);
        state.set_semitones(12.0);
        for chunk in shifted.chunks_mut(512 * 2) {
            state.process(chunk);
        }
        assert!(shifted.iter().all(|s| s.is_finite()));
        let before = crossings(&input) as f32;
        let after = crossings(&shifted) as f32;
        assert!(after > before * 1.6, "crossings {before} -> {after}");
        assert!(after < before * 2.5, "crossings {before} -> {after}");
        let rms = (shifted.iter().map(|s| s * s).sum::<f32>() / shifted.len() as f32).sqrt();
        assert!(rms > 0.05, "shifted rms {rms}");

        // Zero semitones is identity.
        let mut bypass = input.clone();
        PitchShiftState::new(sr).process(&mut bypass);
        assert_eq!(bypass, input);
    }
}
