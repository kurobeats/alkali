//! Real-time streaming: a producer thread renders blocks from a
//! [`BlockMixer`] (or any closure) into a wait-free SPSC ring (`rtrb`);
//! the cpal callback only drains the ring — no allocation, no locks.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use crate::fx::{FxParams, FxState};
use crate::fx2::{Fx2Params, Fx2State};
use crate::fx3::{Fx3Params, Fx3State};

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

/// One mixer track: pre-rendered/conformed stereo source plus strip params.
/// The GUI rebuilds `source` when arrangement/tempo/key changes; gain, pan,
/// mute/solo, bus send and FX params can be mutated live via the mixer.
#[derive(Clone)]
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
        }
    }
}

/// Block-based mixer with persistent per-track FX state and a shared
/// reverb bus. Call `process_block` with sequential `start_frame`s for
/// correct FX tails; call `reset_fx` after seeking.
pub struct BlockMixer {
    pub tracks: Vec<MixTrack>,
    pub sample_rate: u32,
    /// (start_frame, end_frame); timeline frames at/after start wrap inside.
    pub loop_region: Option<(usize, usize)>,
    pub master_gain: f32,
    /// Wet level of the shared reverb bus return.
    pub bus_return: f32,
    states: Vec<FxChainState>,
    bus: FxState,
    scratch: Vec<f32>,
    bus_buf: Vec<f32>,
}

impl BlockMixer {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            tracks: Vec::new(),
            sample_rate,
            loop_region: None,
            master_gain: 1.0,
            bus_return: 1.0,
            states: Vec::new(),
            bus: FxState::new(
                sample_rate,
                FxParams {
                    reverb_mix: 1.0,
                    ..FxParams::default()
                },
            ),
            scratch: Vec::new(),
            bus_buf: Vec::new(),
        }
    }

    pub fn add_track(&mut self, track: MixTrack) -> usize {
        self.states
            .push(FxChainState::new(self.sample_rate, track.fx));
        self.tracks.push(track);
        self.tracks.len() - 1
    }

    /// Rebuild all FX state at a new sample rate (device rate adaptation).
    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        if sample_rate == self.sample_rate {
            return;
        }
        self.sample_rate = sample_rate;
        self.states = self
            .tracks
            .iter()
            .map(|t| FxChainState::new(sample_rate, t.fx))
            .collect();
        self.bus = FxState::new(
            sample_rate,
            FxParams {
                reverb_mix: 1.0,
                ..FxParams::default()
            },
        );
    }

    pub fn reset_fx(&mut self) {
        for s in &mut self.states {
            s.reset();
        }
        self.bus.reset();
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

    /// Mix `out.len()/2` frames starting at timeline `start_frame` into
    /// interleaved stereo `out` (overwritten, tanh soft-clipped master).
    pub fn process_block(&mut self, out: &mut [f32], start_frame: usize) {
        let frames = out.len() / 2;
        out.fill(0.0);
        if frames == 0 {
            return;
        }
        // Keep state vec in sync if caller pushed tracks directly.
        while self.states.len() < self.tracks.len() {
            let i = self.states.len();
            self.states
                .push(FxChainState::new(self.sample_rate, self.tracks[i].fx));
        }
        self.scratch.resize(frames * 2, 0.0);
        self.bus_buf.resize(frames * 2, 0.0);
        self.bus_buf.fill(0.0);
        let any_solo = self.tracks.iter().any(|t| t.solo && !t.mute);

        for (i, track) in self.tracks.iter().enumerate() {
            let audible = !track.mute && (!any_solo || track.solo);
            let pan = track.pan.clamp(-1.0, 1.0);
            let gl = track.gain * ((1.0 - pan) / 2.0).sqrt() * std::f32::consts::SQRT_2;
            let gr = track.gain * ((1.0 + pan) / 2.0).sqrt() * std::f32::consts::SQRT_2;
            let src_frames = track.source.len() / 2;
            for f in 0..frames {
                let src = self.map_frame(start_frame + f);
                let (l, r) = if audible && src < src_frames {
                    (track.source[src * 2] * gl, track.source[src * 2 + 1] * gr)
                } else {
                    (0.0, 0.0)
                };
                self.scratch[f * 2] = l;
                self.scratch[f * 2 + 1] = r;
            }
            // FX runs even when muted so tails/state stay continuous.
            self.states[i].set_params(track.fx);
            self.states[i].process(&mut self.scratch);
            if audible {
                for f in 0..frames {
                    out[f * 2] += self.scratch[f * 2];
                    out[f * 2 + 1] += self.scratch[f * 2 + 1];
                    if track.bus_send != 0.0 {
                        self.bus_buf[f * 2] += self.scratch[f * 2] * track.bus_send;
                        self.bus_buf[f * 2 + 1] += self.scratch[f * 2 + 1] * track.bus_send;
                    }
                }
            }
        }

        // Shared reverb bus (processed every block for tails).
        self.bus.process(&mut self.bus_buf);
        for (o, b) in out.iter_mut().zip(self.bus_buf.iter()) {
            *o = (*o + b * self.bus_return).tanh() * self.master_gain;
        }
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
}

impl RingDrainer {
    pub fn new(consumer: rtrb::Consumer<f32>) -> Self {
        Self {
            consumer,
            underrun_frames: Arc::new(AtomicUsize::new(0)),
            position_frames: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// Fill interleaved output with `channels` per frame from stereo ring.
    pub fn drain_into(&mut self, out: &mut [f32], channels: usize) {
        let channels = channels.max(1);
        let mut underruns = 0usize;
        let mut frames = 0usize;
        for chunk in out.chunks_mut(channels) {
            let l = self.consumer.pop().ok();
            let r = self.consumer.pop().ok();
            match (l, r) {
                (Some(l), Some(r)) => {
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
    }
}

/// Streaming player: producer thread -> rtrb ring -> cpal callback.
pub struct StreamingPlayer {
    stop: Arc<AtomicBool>,
    underruns: Arc<AtomicUsize>,
    position: Arc<AtomicUsize>,
    pub sample_rate: u32,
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
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or_else(|| "no audio output device".to_string())?;
        let config = device
            .default_output_config()
            .map_err(|e| format!("no output config: {e}"))?;
        let channels = config.channels() as usize;
        let sample_rate = config.sample_rate();

        let (producer, consumer) = rtrb::RingBuffer::<f32>::new(ring_frames.max(1024) * 2);
        let mut drainer = RingDrainer::new(consumer);
        let underruns = drainer.underrun_frames.clone();
        let position = drainer.position_frames.clone();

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
                config.into(),
                move |out: &mut [f32], _| drainer.drain_into(out, channels),
                |err| eprintln!("audio stream error: {err}"),
                None,
            )
            .map_err(|e| format!("could not open audio stream: {e}"))?;
        stream.play().map_err(|e| format!("could not play: {e}"))?;

        Ok(Self {
            stop,
            underruns,
            position,
            sample_rate,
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
                frame += out.len() / 2;
            }
        })
    }

    /// Frames consumed by the device since start.
    pub fn position_frames(&self) -> usize {
        self.position.load(Ordering::Relaxed)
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
