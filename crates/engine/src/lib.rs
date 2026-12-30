//! Real-time playback engine (cpal). Plays a rendered stereo buffer,
//! optionally looping a frame region, and reports playhead position.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

pub mod devices;
pub mod live;
pub mod recording;
pub mod streaming;
pub use devices::{
    list_input_devices, list_output_devices, output_sample_rate, AudioSettings, DeviceInfo,
};
pub use live::{LiveInstrument, LiveSynth};
pub use recording::{RecordBuffer, Recorder, Take};
pub use streaming::{
    snapshot_slot, BlockMixer, ChainParams, FxChainState, MeterSink, MixBus, MixTrack,
    PitchShiftState, RingDrainer, RingFiller, SnapshotMixer, SnapshotSlot, StreamingPlayer,
    TrackInsert,
};

/// Sample rates outside this range are clamped before any buffer is
/// sized from them (a 0 Hz rate panicked the biquad clamp; a u32::MAX
/// rate sized multi-gigabyte delay/reverb lines).
pub(crate) const MAX_SAMPLE_RATE: u32 = 768_000;

pub(crate) fn sanitize_sample_rate(sample_rate: u32) -> u32 {
    sample_rate.clamp(1, MAX_SAMPLE_RATE)
}

/// Finite-or-fallback, then clamp. `f32::clamp` alone passes NaN
/// straight through, which then poisons stateful DSP forever.
pub(crate) fn clamp_finite(value: f32, fallback: f32, lo: f32, hi: f32) -> f32 {
    if value.is_finite() {
        value.clamp(lo, hi)
    } else {
        fallback
    }
}

pub(crate) fn clean_sample(value: f32) -> f32 {
    if value.is_finite() {
        value
    } else {
        0.0
    }
}

pub struct Player {
    stop: Arc<AtomicBool>,
    position_frames: Arc<AtomicUsize>,
    pub sample_rate: u32,
}

impl Player {
    pub fn position_frames(&self) -> usize {
        self.position_frames.load(Ordering::Relaxed)
    }
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Play interleaved stereo f32 `samples` at `sample_rate`.
/// `loop_region` is (start_frame, end_frame); playback wraps inside it.
/// Returns Err with a human message when no output device exists
/// (headless machines, CI) instead of panicking.
pub fn play_buffer(
    samples: Vec<f32>,
    sample_rate: u32,
    loop_region: Option<(usize, usize)>,
) -> Result<Player, String> {
    play_buffer_from(samples, sample_rate, loop_region, 0)
}

/// As `play_buffer`, starting at `start_frame` (clamped into the loop region
/// when looped) so live tempo/key re-renders can resume at the same beat.
pub fn play_buffer_from(
    samples: Vec<f32>,
    sample_rate: u32,
    loop_region: Option<(usize, usize)>,
    start_frame: usize,
) -> Result<Player, String> {
    if sample_rate == 0 {
        return Err("sample rate must be greater than zero".to_string());
    }
    let stop = Arc::new(AtomicBool::new(false));
    let position = Arc::new(AtomicUsize::new(start_frame));
    let (stop_t, pos_t) = (stop.clone(), position.clone());
    let stop_cb = stop.clone();

    // Probe device on this thread so errors surface immediately.
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| "no audio output device".to_string())?;
    let config = device
        .default_output_config()
        .map_err(|e| format!("no output config: {e}"))?;
    let channels = (config.channels() as usize).max(1);
    let device_rate = config.sample_rate().max(1);

    std::thread::spawn(move || {
        let total_frames = samples.len() / 2;
        // Only a non-empty loop region inside the buffer wraps; an
        // empty/inverted/out-of-range region plays straight through.
        let loop_region = loop_region.filter(|&(s, e)| e > s && s < total_frames);
        let mut frame = match loop_region {
            Some((s, e)) => {
                if start_frame >= s && start_frame < e {
                    start_frame
                } else {
                    s
                }
            }
            None => start_frame.min(total_frames.saturating_sub(1)),
        };
        // Simple linear resample step if device rate differs.
        let step = sample_rate as f64 / device_rate as f64;
        let mut frac = 0.0f64;
        let stream = device.build_output_stream(
            config.into(),
            move |out: &mut [f32], _| {
                for chunk in out.chunks_mut(channels) {
                    if stop_cb.load(Ordering::Relaxed) || total_frames == 0 {
                        for s in chunk.iter_mut() {
                            *s = 0.0;
                        }
                        continue;
                    }
                    let idx = (frame % total_frames) * 2;
                    for (c, s) in chunk.iter_mut().enumerate() {
                        *s = samples[idx + c.min(1)];
                    }
                    // Advance arithmetically: a huge rate ratio must
                    // not spin this loop per output frame.
                    frac += step;
                    let advance = frac.floor();
                    frac -= advance;
                    let advance = if advance.is_finite() && advance > 0.0 {
                        advance as usize
                    } else {
                        0
                    };
                    if advance > 0 {
                        match loop_region {
                            Some((ls, le)) => {
                                let span = le - ls;
                                frame = if frame >= ls {
                                    ls + (frame - ls).saturating_add(advance) % span
                                } else {
                                    frame.saturating_add(advance).min(le - 1)
                                };
                            }
                            None => {
                                frame = frame.saturating_add(advance);
                                if frame >= total_frames {
                                    stop_cb.store(true, Ordering::Relaxed);
                                }
                            }
                        }
                    }
                    pos_t.store(frame, Ordering::Relaxed);
                }
            },
            |err| eprintln!("audio stream error: {err}"),
            None,
        );
        match stream {
            Ok(stream) => {
                let _ = stream.play();
                while !stop_t.load(Ordering::Relaxed) {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
            Err(e) => eprintln!("could not open audio stream: {e}"),
        }
    });

    Ok(Player {
        stop,
        position_frames: position,
        sample_rate,
    })
}

/// Built-in track FX: biquad lowpass, feedback delay, Schroeder reverb.
/// All allocation-light, stereo, sample-rate aware.
pub mod fx {
    use crate::{clamp_finite, clean_sample, sanitize_sample_rate};

    #[derive(Clone, Copy, Debug)]
    pub struct FxParams {
        /// Lowpass cutoff Hz; >= 18000 = effectively open.
        pub cutoff_hz: f32,
        /// Delay time in beats (tempo-synced by caller via seconds).
        pub delay_seconds: f32,
        pub delay_mix: f32,
        pub delay_feedback: f32,
        pub reverb_mix: f32,
    }

    impl Default for FxParams {
        fn default() -> Self {
            Self {
                cutoff_hz: 18_000.0,
                delay_seconds: 0.375,
                delay_mix: 0.0,
                delay_feedback: 0.35,
                reverb_mix: 0.0,
            }
        }
    }

    struct Biquad {
        b0: f32,
        b1: f32,
        b2: f32,
        a1: f32,
        a2: f32,
        x1: f32,
        x2: f32,
        y1: f32,
        y2: f32,
    }
    impl Biquad {
        fn lowpass(cutoff: f32, sr: f32) -> Self {
            let sr = sr.max(100.0);
            let cutoff = clamp_finite(cutoff, 18_000.0, 40.0, sr * 0.45);
            let w = 2.0 * std::f32::consts::PI * cutoff / sr;
            let alpha = w.sin() / (2.0 * std::f32::consts::FRAC_1_SQRT_2);
            let cos = w.cos();
            let a0 = 1.0 + alpha;
            Self {
                b0: ((1.0 - cos) / 2.0) / a0,
                b1: (1.0 - cos) / a0,
                b2: ((1.0 - cos) / 2.0) / a0,
                a1: (-2.0 * cos) / a0,
                a2: (1.0 - alpha) / a0,
                x1: 0.0,
                x2: 0.0,
                y1: 0.0,
                y2: 0.0,
            }
        }
        fn process(&mut self, x: f32) -> f32 {
            let x = clean_sample(x);
            let y = self.b0 * x + self.b1 * self.x1 + self.b2 * self.x2
                - self.a1 * self.y1
                - self.a2 * self.y2;
            if !y.is_finite() {
                // Never let one bad sample poison the filter forever.
                self.x1 = 0.0;
                self.x2 = 0.0;
                self.y1 = 0.0;
                self.y2 = 0.0;
                return 0.0;
            }
            self.x2 = self.x1;
            self.x1 = x;
            self.y2 = self.y1;
            self.y1 = y;
            y
        }
    }

    struct Comb {
        buf: Vec<f32>,
        idx: usize,
        feedback: f32,
        damp: f32,
        store: f32,
    }
    impl Comb {
        fn new(len: usize, feedback: f32) -> Self {
            Self {
                buf: vec![0.0; len.max(1)],
                idx: 0,
                feedback,
                damp: 0.25,
                store: 0.0,
            }
        }
        fn process(&mut self, x: f32) -> f32 {
            let x = clean_sample(x);
            let y = clean_sample(self.buf[self.idx]);
            self.store = clean_sample(y * (1.0 - self.damp) + self.store * self.damp);
            self.buf[self.idx] = clean_sample(x + self.store * self.feedback);
            self.idx = (self.idx + 1) % self.buf.len();
            y
        }
    }

    struct Allpass {
        buf: Vec<f32>,
        idx: usize,
    }
    impl Allpass {
        fn new(len: usize) -> Self {
            Self {
                buf: vec![0.0; len.max(1)],
                idx: 0,
            }
        }
        fn process(&mut self, x: f32) -> f32 {
            let x = clean_sample(x);
            let buffered = clean_sample(self.buf[self.idx]);
            let y = -x + buffered;
            self.buf[self.idx] = clean_sample(x + buffered * 0.5);
            self.idx = (self.idx + 1) % self.buf.len();
            y
        }
    }

    /// Stateful version: filter/delay/reverb state persists across blocks,
    /// so block-wise processing matches whole-buffer processing.
    pub struct FxState {
        params: FxParams,
        sample_rate: u32,
        lp: [Biquad; 2],
        delay: [Vec<f32>; 2],
        delay_idx: usize,
        combs: Vec<Vec<Comb>>,
        allpasses: Vec<Vec<Allpass>>,
    }

    fn sanitize_params(params: FxParams) -> FxParams {
        FxParams {
            cutoff_hz: clamp_finite(params.cutoff_hz, 18_000.0, 20.0, 96_000.0),
            // Capped so the delay lines stay bounded (10 s stereo).
            delay_seconds: clamp_finite(params.delay_seconds, 0.0, 0.0, 10.0),
            delay_mix: clamp_finite(params.delay_mix, 0.0, -4.0, 4.0),
            delay_feedback: clamp_finite(params.delay_feedback, 0.0, -0.9, 0.9),
            reverb_mix: clamp_finite(params.reverb_mix, 0.0, -4.0, 4.0),
        }
    }

    impl FxState {
        pub fn new(sample_rate: u32, params: FxParams) -> Self {
            let sample_rate = sanitize_sample_rate(sample_rate);
            let params = sanitize_params(params);
            let sr = sample_rate as f32;
            let delay_len = ((params.delay_seconds * sr) as usize).max(1);
            let scale = sr / 44_100.0;
            let comb_lens = [1116usize, 1188, 1277, 1356];
            Self {
                params,
                sample_rate,
                lp: [
                    Biquad::lowpass(params.cutoff_hz, sr),
                    Biquad::lowpass(params.cutoff_hz, sr),
                ],
                delay: [vec![0.0; delay_len], vec![0.0; delay_len]],
                delay_idx: 0,
                combs: (0..2)
                    .map(|ch| {
                        comb_lens
                            .iter()
                            .map(|&l| Comb::new(((l + ch * 23) as f32 * scale) as usize, 0.78))
                            .collect()
                    })
                    .collect(),
                allpasses: (0..2)
                    .map(|ch| {
                        [556usize, 441]
                            .iter()
                            .map(|&l| Allpass::new(((l + ch * 17) as f32 * scale) as usize))
                            .collect()
                    })
                    .collect(),
            }
        }

        pub fn params(&self) -> FxParams {
            self.params
        }

        /// Update params; a changed delay length reallocates (and clears)
        /// the delay lines, other state is preserved.
        pub fn set_params(&mut self, params: FxParams) {
            let params = sanitize_params(params);
            let delay_len = ((params.delay_seconds * self.sample_rate as f32) as usize).max(1);
            if delay_len != self.delay[0].len() {
                self.delay = [vec![0.0; delay_len], vec![0.0; delay_len]];
                self.delay_idx = 0;
            }
            if (params.cutoff_hz - self.params.cutoff_hz).abs() > f32::EPSILON {
                let sr = self.sample_rate as f32;
                for lp in self.lp.iter_mut() {
                    let (x1, x2, y1, y2) = (lp.x1, lp.x2, lp.y1, lp.y2);
                    *lp = Biquad::lowpass(params.cutoff_hz, sr);
                    lp.x1 = x1;
                    lp.x2 = x2;
                    lp.y1 = y1;
                    lp.y2 = y2;
                }
            }
            self.params = params;
        }

        pub fn reset(&mut self) {
            *self = Self::new(self.sample_rate, self.params);
        }

        fn bypassed(&self) -> bool {
            self.params.cutoff_hz >= 17_999.0
                && self.params.delay_mix.abs() <= 0.001
                && self.params.reverb_mix.abs() <= 0.001
        }

        pub fn process(&mut self, samples: &mut [f32]) {
            if self.bypassed() {
                // Identity for finite audio, but never pass NaN/inf on.
                for sample in samples.iter_mut() {
                    *sample = clean_sample(*sample);
                }
                return;
            }
            let p = self.params;
            let delay_len = self.delay[0].len();
            for frame in samples.chunks_mut(2) {
                if frame.len() < 2 {
                    continue;
                }
                for (ch, sample) in frame.iter_mut().enumerate() {
                    let dry = self.lp[ch].process(*sample);
                    let delayed = self.delay[ch][self.delay_idx];
                    self.delay[ch][self.delay_idx] = clean_sample(dry + delayed * p.delay_feedback);
                    let mut wet = dry + delayed * p.delay_mix;
                    if p.reverb_mix.abs() > 0.001 {
                        let mut rev = 0.0;
                        for comb in &mut self.combs[ch] {
                            rev += comb.process(dry * 0.25);
                        }
                        for ap in &mut self.allpasses[ch] {
                            rev = ap.process(rev);
                        }
                        wet += rev * p.reverb_mix;
                    }
                    *sample = clean_sample(wet);
                }
                self.delay_idx = (self.delay_idx + 1) % delay_len;
            }
        }
    }

    /// Process interleaved stereo in place (stateless convenience).
    pub fn process(samples: &mut [f32], sample_rate: u32, p: &FxParams) {
        FxState::new(sample_rate, *p).process(samples);
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn bypass_is_identity() {
            let mut s = vec![0.5, -0.5, 0.25, -0.25];
            process(&mut s, 44_100, &FxParams::default());
            assert_eq!(s, vec![0.5, -0.5, 0.25, -0.25]);
        }

        #[test]
        fn delay_echoes() {
            let sr = 44_100;
            let mut s = vec![0.0f32; sr as usize * 2];
            s[0] = 1.0;
            s[1] = 1.0;
            let p = FxParams {
                delay_seconds: 0.1,
                delay_mix: 0.5,
                delay_feedback: 0.0,
                ..Default::default()
            };
            process(&mut s, sr, &p);
            let echo = s[(0.1 * sr as f32) as usize * 2];
            assert!(echo > 0.3, "echo {echo}");
        }

        #[test]
        fn lowpass_attenuates_highs() {
            let sr = 44_100;
            let mut s: Vec<f32> = (0..sr as usize)
                .flat_map(|i| {
                    let v = if i % 2 == 0 { 0.8 } else { -0.8 };
                    [v, v]
                })
                .collect();
            let before: f32 = s.iter().map(|x| x.abs()).sum();
            let p = FxParams {
                cutoff_hz: 200.0,
                ..Default::default()
            };
            process(&mut s, sr, &p);
            let after: f32 = s[s.len() / 2..].iter().map(|x| x.abs()).sum();
            assert!(after < before * 0.1, "{after} vs {before}");
        }
    }
}

/// Chorus/flange (modulated delay), distortion (tanh drive), 3-band EQ
/// (low shelf / peaking / high shelf biquads). Stereo, in place.
pub mod fx2 {
    use crate::{clamp_finite, clean_sample, sanitize_sample_rate};

    #[derive(Clone, Copy, Debug)]
    pub struct Fx2Params {
        pub chorus_mix: f32,
        pub flange_mix: f32,
        pub drive: f32,
        pub eq_low_db: f32,
        pub eq_mid_db: f32,
        pub eq_high_db: f32,
    }
    impl Default for Fx2Params {
        fn default() -> Self {
            Self {
                chorus_mix: 0.0,
                flange_mix: 0.0,
                drive: 0.0,
                eq_low_db: 0.0,
                eq_mid_db: 0.0,
                eq_high_db: 0.0,
            }
        }
    }

    struct Biquad {
        b0: f32,
        b1: f32,
        b2: f32,
        a1: f32,
        a2: f32,
        x1: f32,
        x2: f32,
        y1: f32,
        y2: f32,
    }
    impl Biquad {
        fn shelf(freq: f32, gain_db: f32, sr: f32, high: bool) -> Self {
            let sr = sr.max(100.0);
            let freq = clamp_finite(freq, 1_000.0, 20.0, sr * 0.45);
            let gain_db = clamp_finite(gain_db, 0.0, -48.0, 48.0);
            let a = 10f32.powf(gain_db / 40.0);
            let w = 2.0 * std::f32::consts::PI * freq / sr;
            let alpha = w.sin() / 2.0 * (2.0f32).sqrt();
            let cos = w.cos();
            let sq = 2.0 * a.sqrt() * alpha;
            let (b0, b1, b2, a0, a1, a2) = if high {
                (
                    a * ((a + 1.0) + (a - 1.0) * cos + sq),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
                    a * ((a + 1.0) + (a - 1.0) * cos - sq),
                    (a + 1.0) - (a - 1.0) * cos + sq,
                    2.0 * ((a - 1.0) - (a + 1.0) * cos),
                    (a + 1.0) - (a - 1.0) * cos - sq,
                )
            } else {
                (
                    a * ((a + 1.0) - (a - 1.0) * cos + sq),
                    2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
                    a * ((a + 1.0) - (a - 1.0) * cos - sq),
                    (a + 1.0) + (a - 1.0) * cos + sq,
                    -2.0 * ((a - 1.0) + (a + 1.0) * cos),
                    (a + 1.0) + (a - 1.0) * cos - sq,
                )
            };
            Self {
                b0: b0 / a0,
                b1: b1 / a0,
                b2: b2 / a0,
                a1: a1 / a0,
                a2: a2 / a0,
                x1: 0.0,
                x2: 0.0,
                y1: 0.0,
                y2: 0.0,
            }
        }
        fn peaking(freq: f32, gain_db: f32, sr: f32) -> Self {
            let sr = sr.max(100.0);
            let freq = clamp_finite(freq, 1_000.0, 20.0, sr * 0.45);
            let gain_db = clamp_finite(gain_db, 0.0, -48.0, 48.0);
            let a = 10f32.powf(gain_db / 40.0);
            let w = 2.0 * std::f32::consts::PI * freq / sr;
            let alpha = w.sin() / 2.0;
            let cos = w.cos();
            let a0 = 1.0 + alpha / a;
            Self {
                b0: (1.0 + alpha * a) / a0,
                b1: -2.0 * cos / a0,
                b2: (1.0 - alpha * a) / a0,
                a1: -2.0 * cos / a0,
                a2: (1.0 - alpha / a) / a0,
                x1: 0.0,
                x2: 0.0,
                y1: 0.0,
                y2: 0.0,
            }
        }
        fn process(&mut self, x: f32) -> f32 {
            let x = clean_sample(x);
            let y = self.b0 * x + self.b1 * self.x1 + self.b2 * self.x2
                - self.a1 * self.y1
                - self.a2 * self.y2;
            if !y.is_finite() {
                // Never let one bad sample poison the filter forever.
                self.x1 = 0.0;
                self.x2 = 0.0;
                self.y1 = 0.0;
                self.y2 = 0.0;
                return 0.0;
            }
            self.x2 = self.x1;
            self.x1 = x;
            self.y2 = self.y1;
            self.y1 = y;
            y
        }
    }

    /// Stateful chorus/flange/drive/EQ; LFO phase persists across blocks.
    pub struct Fx2State {
        params: Fx2Params,
        sample_rate: u32,
        eq: Vec<[Biquad; 3]>,
        delay: [Vec<f32>; 2],
        idx: usize,
        frame: u64,
    }

    fn sanitize_params(params: Fx2Params) -> Fx2Params {
        Fx2Params {
            chorus_mix: clamp_finite(params.chorus_mix, 0.0, -4.0, 4.0),
            flange_mix: clamp_finite(params.flange_mix, 0.0, -4.0, 4.0),
            drive: clamp_finite(params.drive, 0.0, 0.0, 100.0),
            eq_low_db: clamp_finite(params.eq_low_db, 0.0, -48.0, 48.0),
            eq_mid_db: clamp_finite(params.eq_mid_db, 0.0, -48.0, 48.0),
            eq_high_db: clamp_finite(params.eq_high_db, 0.0, -48.0, 48.0),
        }
    }

    impl Fx2State {
        pub fn new(sample_rate: u32, params: Fx2Params) -> Self {
            let sample_rate = sanitize_sample_rate(sample_rate);
            let params = sanitize_params(params);
            let sr = sample_rate as f32;
            let max_delay = ((sr * 0.03) as usize).max(1);
            Self {
                params,
                sample_rate,
                eq: (0..2)
                    .map(|_| {
                        [
                            Biquad::shelf(200.0, params.eq_low_db, sr, false),
                            Biquad::peaking(1000.0, params.eq_mid_db, sr),
                            Biquad::shelf(6000.0, params.eq_high_db, sr, true),
                        ]
                    })
                    .collect(),
                delay: [vec![0.0; max_delay], vec![0.0; max_delay]],
                idx: 0,
                frame: 0,
            }
        }
        pub fn params(&self) -> Fx2Params {
            self.params
        }
        pub fn set_params(&mut self, params: Fx2Params) {
            let params = sanitize_params(params);
            if params.eq_low_db != self.params.eq_low_db
                || params.eq_mid_db != self.params.eq_mid_db
                || params.eq_high_db != self.params.eq_high_db
            {
                let sr = self.sample_rate as f32;
                for bands in self.eq.iter_mut() {
                    let fresh = [
                        Biquad::shelf(200.0, params.eq_low_db, sr, false),
                        Biquad::peaking(1000.0, params.eq_mid_db, sr),
                        Biquad::shelf(6000.0, params.eq_high_db, sr, true),
                    ];
                    for (band, mut f) in bands.iter_mut().zip(fresh) {
                        f.x1 = band.x1;
                        f.x2 = band.x2;
                        f.y1 = band.y1;
                        f.y2 = band.y2;
                        *band = f;
                    }
                }
            }
            self.params = params;
        }
        pub fn reset(&mut self) {
            *self = Self::new(self.sample_rate, self.params);
        }
        fn bypassed(&self) -> bool {
            let p = &self.params;
            p.chorus_mix.abs() <= 0.001
                && p.flange_mix.abs() <= 0.001
                && p.drive <= 0.001
                && p.eq_low_db.abs() < 0.01
                && p.eq_mid_db.abs() < 0.01
                && p.eq_high_db.abs() < 0.01
        }
        pub fn process(&mut self, samples: &mut [f32]) {
            let frames = (samples.len() / 2) as u64;
            if self.bypassed() {
                for sample in samples.iter_mut() {
                    *sample = clean_sample(*sample);
                }
                self.frame += frames;
                return;
            }
            let p = self.params;
            let sr = self.sample_rate as f32;
            let max_delay = self.delay[0].len();
            for frame in samples.chunks_mut(2) {
                if frame.len() < 2 {
                    continue;
                }
                let t = self.frame as f32 / sr;
                for (ch, sample) in frame.iter_mut().enumerate() {
                    let mut x = clean_sample(*sample);
                    for band in &mut self.eq[ch] {
                        x = band.process(x);
                    }
                    if p.drive > 0.001 {
                        x = (x * (1.0 + p.drive * 9.0)).tanh() / (1.0 + p.drive * 2.0);
                    }
                    self.delay[ch][self.idx] = clean_sample(x);
                    let mut wet = x;
                    if p.chorus_mix.abs() > 0.001 {
                        let d = sr
                            * (0.015
                                + 0.007 * (2.0 * std::f32::consts::PI * 0.8 * t + ch as f32).sin());
                        let back =
                            (self.idx + max_delay - (d as usize).min(max_delay - 1)) % max_delay;
                        wet += self.delay[ch][back] * p.chorus_mix;
                    }
                    if p.flange_mix.abs() > 0.001 {
                        let d =
                            sr * (0.003 + 0.002 * (2.0 * std::f32::consts::PI * 0.25 * t).sin());
                        let back =
                            (self.idx + max_delay - (d as usize).min(max_delay - 1)) % max_delay;
                        wet += self.delay[ch][back] * p.flange_mix;
                    }
                    *sample = clean_sample(wet);
                }
                self.idx = (self.idx + 1) % max_delay;
                self.frame += 1;
            }
        }
    }

    pub fn process(samples: &mut [f32], sample_rate: u32, p: &Fx2Params) {
        Fx2State::new(sample_rate, *p).process(samples);
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn drive_saturates() {
            let mut s = vec![0.9, 0.9, -0.9, -0.9];
            process(
                &mut s,
                44_100,
                &Fx2Params {
                    drive: 1.0,
                    ..Default::default()
                },
            );
            assert!(s[0] < 0.9 && s[0] > 0.2);
        }
        #[test]
        fn eq_boosts() {
            let sr = 44_100;
            let mut s: Vec<f32> = (0..sr)
                .flat_map(|i| {
                    let v = (2.0 * std::f32::consts::PI * 100.0 * i as f32 / sr as f32).sin() * 0.3;
                    [v, v]
                })
                .collect();
            let before: f32 = s.iter().map(|x| x.abs()).sum();
            process(
                &mut s,
                sr,
                &Fx2Params {
                    eq_low_db: 12.0,
                    ..Default::default()
                },
            );
            let after: f32 = s[s.len() / 2..].iter().map(|x| x.abs()).sum();
            assert!(after > before * 0.8, "{after} vs {before}");
        }
    }
}

/// More one-knob effects: phaser, ring modulator, auto-pan, phase
/// invert, DC removal. Stereo in place.
pub mod fx3 {
    use crate::{clamp_finite, clean_sample, sanitize_sample_rate};

    #[derive(Clone, Copy, Debug, Default)]
    pub struct Fx3Params {
        pub phaser_mix: f32,
        pub ring_mix: f32,
        pub autopan_depth: f32,
        pub invert: bool,
        pub dc_remove: bool,
    }
    /// Stateful phaser/ring/auto-pan/DC; LFO phase persists across blocks.
    pub struct Fx3State {
        params: Fx3Params,
        sample_rate: u32,
        ap_state: [[[f32; 2]; 4]; 2],
        dc: [f32; 2],
        frame: u64,
    }

    fn sanitize_params(params: Fx3Params) -> Fx3Params {
        Fx3Params {
            phaser_mix: clamp_finite(params.phaser_mix, 0.0, -4.0, 4.0),
            ring_mix: clamp_finite(params.ring_mix, 0.0, -4.0, 4.0),
            // Depth past 1.0 made the constant-power law sqrt a
            // negative number and NaN the whole frame.
            autopan_depth: clamp_finite(params.autopan_depth, 0.0, -1.0, 1.0),
            ..params
        }
    }

    impl Fx3State {
        pub fn new(sample_rate: u32, params: Fx3Params) -> Self {
            Self {
                params: sanitize_params(params),
                sample_rate: sanitize_sample_rate(sample_rate),
                ap_state: [[[0.0; 2]; 4]; 2],
                dc: [0.0; 2],
                frame: 0,
            }
        }
        pub fn params(&self) -> Fx3Params {
            self.params
        }
        pub fn set_params(&mut self, params: Fx3Params) {
            self.params = sanitize_params(params);
        }
        pub fn reset(&mut self) {
            *self = Self::new(self.sample_rate, self.params);
        }
        pub fn process(&mut self, samples: &mut [f32]) {
            let p = self.params;
            let sr = self.sample_rate as f32;
            for frame in samples.chunks_mut(2) {
                if frame.len() < 2 {
                    continue;
                }
                let t = self.frame as f32 / sr;
                for (ch, sample) in frame.iter_mut().enumerate() {
                    let mut x = clean_sample(*sample);
                    if p.dc_remove {
                        self.dc[ch] = clean_sample(self.dc[ch] + 0.001 * (x - self.dc[ch]));
                        x -= self.dc[ch];
                    }
                    if p.invert {
                        x = -x;
                    }
                    if p.phaser_mix.abs() > 0.001 {
                        let coeff = (2.0
                            * std::f32::consts::PI
                            * (400.0 + 300.0 * (2.0 * std::f32::consts::PI * 0.5 * t).sin())
                            / sr)
                            .tan();
                        let a = (coeff - 1.0) / (coeff + 1.0);
                        let mut y = x;
                        for stage in &mut self.ap_state[ch] {
                            let out = clean_sample(a * y + stage[0] - a * stage[1]);
                            stage[0] = y;
                            stage[1] = out;
                            y = out;
                        }
                        x = x * (1.0 - p.phaser_mix) + y * p.phaser_mix;
                    }
                    if p.ring_mix.abs() > 0.001 {
                        let carrier = (2.0 * std::f32::consts::PI * 220.0 * t).sin();
                        x = x * (1.0 - p.ring_mix) + x * carrier * p.ring_mix;
                    }
                    *sample = clean_sample(x);
                }
                if p.autopan_depth.abs() > 0.001 {
                    let pan = (2.0 * std::f32::consts::PI * 0.25 * t).sin() * p.autopan_depth;
                    let l = ((1.0 - pan) / 2.0).sqrt() * std::f32::consts::SQRT_2;
                    let r = ((1.0 + pan) / 2.0).sqrt() * std::f32::consts::SQRT_2;
                    frame[0] *= l.min(1.4);
                    frame[1] *= r.min(1.4);
                }
                self.frame += 1;
            }
        }
    }

    pub fn process(samples: &mut [f32], sample_rate: u32, p: &Fx3Params) {
        Fx3State::new(sample_rate, *p).process(samples);
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn invert_and_dc() {
            let mut s = vec![0.5, 0.5, 0.5, 0.5];
            process(
                &mut s,
                44_100,
                &Fx3Params {
                    invert: true,
                    ..Default::default()
                },
            );
            assert_eq!(s[0], -0.5);
            let mut s = vec![0.5; 44_100 * 2];
            process(
                &mut s,
                44_100,
                &Fx3Params {
                    dc_remove: true,
                    ..Default::default()
                },
            );
            assert!(s[s.len() - 1].abs() < 0.05);
        }
    }
}

/// Direct convolution reverb with a generated exponential-decay noise IR.
pub mod conv {
    use crate::{clamp_finite, clean_sample, sanitize_sample_rate};

    /// Generate the sparse-tap IR exactly as the original offline
    /// `process` did: deterministic xorshift noise, exponential decay,
    /// length capped at one second.
    fn make_ir(sample_rate: u32, decay_seconds: f32) -> Vec<f32> {
        let decay = if decay_seconds.is_finite() {
            decay_seconds.max(0.0)
        } else {
            0.0
        };
        // Cap taps at one second of 44.1 kHz: direct convolution is
        // O(ir_len) per frame, so a huge rate must not multiply CPU.
        let ir_len = ((sample_rate as f32 * decay) as usize).min(44_100);
        let mut seed = 0x1234_5678_9abc_def0u64;
        let mut ir = vec![0.0f32; ir_len];
        for (i, v) in ir.iter_mut().enumerate() {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let noise = (seed >> 40) as f32 / (1u64 << 24) as f32 - 0.5;
            *v = noise * (-3.0 * i as f32 / ir_len as f32).exp();
        }
        ir
    }

    /// Stateful convolution reverb: a stereo history ring (one second,
    /// the maximum IR length) feeds the same sparse direct convolution
    /// (every 4th tap) as [`process`], so processing in blocks matches
    /// processing the whole buffer at once, sample for sample, when
    /// starting from a fresh state with the same parameters.
    ///
    /// History is recorded even at `mix <= 0.001` (output is then the
    /// dry signal), so raising the mix later already has material to
    /// reverberate. Changing the decay regenerates the IR but keeps
    /// the history.
    pub struct ConvState {
        sample_rate: u32,
        mix: f32,
        decay_seconds: f32,
        ir: Vec<f32>,
        /// Interleaved stereo ring, capacity = sample_rate frames.
        history: Vec<f32>,
        write_idx: usize,
        frames_seen: u64,
    }

    impl ConvState {
        pub fn new(sample_rate: u32, mix: f32, decay_seconds: f32) -> Self {
            let sample_rate = sanitize_sample_rate(sample_rate);
            Self {
                sample_rate,
                mix: clamp_finite(mix, 0.0, 0.0, 2.0),
                decay_seconds: clamp_finite(decay_seconds, 0.0, 0.0, 10.0),
                ir: make_ir(sample_rate, decay_seconds),
                history: vec![0.0; sample_rate as usize * 2],
                write_idx: 0,
                frames_seen: 0,
            }
        }

        pub fn sample_rate(&self) -> u32 {
            self.sample_rate
        }
        pub fn mix(&self) -> f32 {
            self.mix
        }
        pub fn decay_seconds(&self) -> f32 {
            self.decay_seconds
        }

        /// Update mix/decay; the IR is regenerated only when the decay
        /// actually changes. History is preserved either way.
        pub fn set_params(&mut self, mix: f32, decay_seconds: f32) {
            let decay_seconds = clamp_finite(decay_seconds, 0.0, 0.0, 10.0);
            self.mix = clamp_finite(mix, 0.0, 0.0, 2.0);
            if decay_seconds != self.decay_seconds {
                self.decay_seconds = decay_seconds;
                self.ir = make_ir(self.sample_rate, decay_seconds);
            }
        }

        pub fn set_sample_rate(&mut self, sample_rate: u32) {
            if sample_rate == self.sample_rate || sample_rate == 0 {
                return;
            }
            *self = Self::new(sample_rate, self.mix, self.decay_seconds);
        }

        pub fn reset(&mut self) {
            self.history.fill(0.0);
            self.write_idx = 0;
            self.frames_seen = 0;
        }

        /// Process interleaved stereo in place. A trailing odd sample
        /// is left untouched.
        pub fn process(&mut self, samples: &mut [f32]) {
            let capacity = self.history.len() / 2;
            for frame in samples.chunks_mut(2) {
                if frame.len() < 2 {
                    continue;
                }
                let dry = [clean_sample(frame[0]), clean_sample(frame[1])];
                self.history[self.write_idx * 2] = dry[0];
                self.history[self.write_idx * 2 + 1] = dry[1];
                if self.mix <= 0.001 {
                    frame[0] = dry[0];
                    frame[1] = dry[1];
                }
                if self.mix > 0.001 {
                    let mut acc = [0.0f32; 2];
                    let mut tap = 0usize;
                    // taps <= frames_seen mirrors the offline version's
                    // `tap <= f` (no output before the input exists).
                    while tap < self.ir.len() && (tap as u64) <= self.frames_seen {
                        let src = (self.write_idx + capacity - tap % capacity) % capacity;
                        acc[0] += self.history[src * 2] * self.ir[tap];
                        acc[1] += self.history[src * 2 + 1] * self.ir[tap];
                        tap += 4;
                    }
                    frame[0] = clean_sample(dry[0] * (1.0 - self.mix) + acc[0] * self.mix * 0.5);
                    frame[1] = clean_sample(dry[1] * (1.0 - self.mix) + acc[1] * self.mix * 0.5);
                }
                self.write_idx = (self.write_idx + 1) % capacity;
                self.frames_seen += 1;
            }
        }
    }

    pub fn process(samples: &mut [f32], sample_rate: u32, mix: f32, decay_seconds: f32) {
        if clamp_finite(mix, 0.0, 0.0, 2.0) <= 0.001 {
            for sample in samples.iter_mut() {
                *sample = clean_sample(*sample);
            }
            return;
        }
        ConvState::new(sample_rate, mix, decay_seconds).process(samples);
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn conv_adds_tail() {
            let mut s = vec![0.0f32; 44_100 * 2];
            s[0] = 1.0;
            s[1] = 1.0;
            process(&mut s, 44_100, 0.5, 0.5);
            assert!(s[20_000].abs() > 0.0);
        }

        #[test]
        fn conv_state_blocks_match_whole() {
            let sr = 8_000;
            let input: Vec<f32> = (0..4_000)
                .flat_map(|i| {
                    let v = (i as f32 * 0.021).sin() * 0.6;
                    [v, v * 0.7]
                })
                .collect();
            let mut whole = input.clone();
            process(&mut whole, sr, 0.5, 0.3);
            let mut blocked = input;
            let mut state = ConvState::new(sr, 0.5, 0.3);
            for chunk in blocked.chunks_mut(333 * 2) {
                state.process(chunk);
            }
            assert_eq!(whole, blocked);
        }
    }
}

/// Record from the default input device for `seconds`, interleaved stereo.
pub fn record(seconds: f32, sample_rate: u32) -> Result<Vec<f32>, String> {
    // Duration::from_secs_f32 panics on negative/NaN/inf seconds.
    if !seconds.is_finite() || !(0.0..=3_600.0).contains(&seconds) {
        return Err("record duration must be between 0 and 3600 seconds".to_string());
    }
    if sample_rate == 0 {
        return Err("sample rate must be greater than zero".to_string());
    }
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let host = cpal::default_host();
    let device = host.default_input_device().ok_or("no input device")?;
    let config = device.default_input_config().map_err(|e| e.to_string())?;
    let channels = (config.channels() as usize).max(1);
    let rate = config.sample_rate();
    let buffer = std::sync::Arc::new(std::sync::Mutex::new(Vec::<f32>::new()));
    let buf = buffer.clone();
    let stream = device
        .build_input_stream(
            config.into(),
            move |data: &[f32], _| {
                if let Ok(mut b) = buf.lock() {
                    for frame in data.chunks(channels) {
                        let l = frame.first().copied().unwrap_or(0.0);
                        b.push(clean_sample(l));
                        b.push(clean_sample(frame.get(1).copied().unwrap_or(l)));
                    }
                }
            },
            |_| {},
            None,
        )
        .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    std::thread::sleep(std::time::Duration::from_secs_f32(seconds));
    drop(stream);
    let mut samples = buffer.lock().map_err(|_| "record lock")?.clone();
    if rate != sample_rate && rate > 0 {
        let frames = samples.len() / 2;
        let out_frames = ((frames as f64 * sample_rate as f64 / rate as f64) as usize).min(1 << 26);
        let mut out = vec![0.0f32; out_frames * 2];
        for f in 0..out_frames {
            let src = (f as f64 * rate as f64 / sample_rate as f64) as usize;
            if src < frames {
                out[f * 2] = samples[src * 2];
                out[f * 2 + 1] = samples[src * 2 + 1];
            }
        }
        samples = out;
    }
    Ok(samples)
}
