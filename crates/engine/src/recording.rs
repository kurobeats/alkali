//! Recording: [`RecordBuffer`] is the pure, testable logic (punch
//! window, latency compensation, overdub vs replace, takes);
//! [`Recorder`] is the cpal input stream feeding it.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, StreamTrait};

use crate::devices::{choose_config, find_input_device, AudioSettings};

/// One captured take: the dry input samples actually written to the
/// timeline, and the destination frame of the first sample. Take
/// samples are pre-overdub (the raw input), so a take can be re-applied
/// later without the material it was recorded over baked in.
#[derive(Clone, Debug, PartialEq)]
pub struct Take {
    pub start_frame: usize,
    pub samples: Vec<f32>,
}

impl Take {
    pub fn frames(&self) -> usize {
        self.samples.len() / 2
    }
    pub fn end_frame(&self) -> usize {
        self.start_frame.saturating_add(self.frames())
    }
}

/// Timeline recording buffer (interleaved stereo).
///
/// [`write_block`](RecordBuffer::write_block) applies, in order:
/// 1. **Latency shift** — destination frame = `start_frame -
///    latency_frames`. Positive latency means the input arrived late
///    (typical round-trip), so it is shifted *earlier* onto the
///    timeline; negative values shift later. Frames landing before 0
///    are dropped.
/// 2. **Punch window** — only destination frames inside
///    `punch = (start, end)` are written; `None` writes everywhere.
///    An empty/inverted window writes nothing.
/// 3. **Overdub vs replace** — overdub adds input onto `existing`,
///    replace overwrites it. `existing` grows (zero-filled) as needed.
///
/// Written frames also accumulate into a *current take*; a gap in the
/// destination timeline finishes the current take automatically.
/// [`finish_take`](RecordBuffer::finish_take) stores and returns it.
#[derive(Clone, Debug, Default)]
pub struct RecordBuffer {
    pub existing: Vec<f32>,
    pub punch: Option<(usize, usize)>,
    pub latency_frames: i32,
    pub overdub: bool,
    takes: Vec<Take>,
    current_take: Option<Take>,
}

impl RecordBuffer {
    pub fn new(existing: Vec<f32>) -> Self {
        Self {
            existing,
            ..Default::default()
        }
    }

    /// Length of `existing` in frames.
    pub fn frames(&self) -> usize {
        self.existing.len() / 2
    }

    /// Stored (finished) takes, oldest first.
    pub fn takes(&self) -> &[Take] {
        &self.takes
    }

    /// The in-progress take, if any frames have been written since the
    /// last finish.
    pub fn current_take(&self) -> Option<&Take> {
        self.current_take.as_ref()
    }

    pub fn clear_takes(&mut self) {
        self.takes.clear();
    }

    /// Write interleaved stereo `input` whose first frame was captured
    /// at timeline `start_frame` (before latency compensation).
    /// Returns the number of frames actually written. A trailing odd
    /// sample in `input` is ignored.
    pub fn write_block(&mut self, start_frame: usize, input: &[f32]) -> usize {
        // Destination cap (~25 min at 44.1 kHz): a bogus start frame
        // must not resize `existing` to an unbounded allocation.
        const MAX_DEST_FRAME: i128 = 1 << 26;
        let mut written = 0usize;
        for (i, frame) in input.as_chunks::<2>().0.iter().enumerate() {
            // i128: start_frame near usize::MAX wrapped negative as i64.
            let dest = start_frame as i128 + i as i128 - self.latency_frames as i128;
            if !(0..=MAX_DEST_FRAME).contains(&dest) {
                continue;
            }
            let dest = dest as usize;
            if let Some((punch_start, punch_end)) = self.punch {
                if dest < punch_start || dest >= punch_end {
                    continue;
                }
            }
            if self.existing.len() < (dest + 1) * 2 {
                self.existing.resize((dest + 1) * 2, 0.0);
            }
            let (l, r) = (crate::clean_sample(frame[0]), crate::clean_sample(frame[1]));
            if self.overdub {
                self.existing[dest * 2] = crate::clean_sample(self.existing[dest * 2] + l);
                self.existing[dest * 2 + 1] = crate::clean_sample(self.existing[dest * 2 + 1] + r);
            } else {
                self.existing[dest * 2] = l;
                self.existing[dest * 2 + 1] = r;
            }
            // Accumulate into the current take; a destination gap
            // finishes the previous take first.
            let contiguous = self
                .current_take
                .as_ref()
                .map(|t| t.end_frame() == dest)
                .unwrap_or(false);
            if !contiguous {
                self.finish_take();
                self.current_take = Some(Take {
                    start_frame: dest,
                    samples: Vec::new(),
                });
            }
            if let Some(take) = &mut self.current_take {
                take.samples.push(l);
                take.samples.push(r);
            }
            written += 1;
        }
        written
    }

    /// Finish the current take: store it in [`takes`](Self::takes) and
    /// return a copy. `None` when nothing was written.
    pub fn finish_take(&mut self) -> Option<Take> {
        let take = self.current_take.take()?;
        if take.samples.is_empty() {
            return None;
        }
        self.takes.push(take.clone());
        Some(take)
    }

    /// Discard the in-progress take without storing it. Note the audio
    /// already written into `existing` stays written.
    pub fn discard_current_take(&mut self) -> Option<Take> {
        self.current_take.take()
    }
}

/// cpal input recorder with arm/monitor flags, a level meter and an
/// optional [`RecordBuffer`] applied on stop.
///
/// - **Armed** gates capture: [`start`](Recorder::start) opens the
///   stream either way (so monitoring/metering work unarmed), but
///   samples are only captured while armed.
/// - **Monitor** passes input through into an rtrb ring; take the
///   consumer once via [`monitor_consumer`](Recorder::monitor_consumer)
///   and drain it into the output path. Frames are dropped when the
///   ring is full.
/// - The level meter is the peak absolute sample with slow decay,
///   stored as f32 bits in an [`AtomicU32`].
///
/// Capture appends to a mutex-guarded vec in the callback (simple, not
/// strictly real-time-safe); the monitor ring is the RT path.
pub struct Recorder {
    settings: AudioSettings,
    stream: Option<cpal::Stream>,
    armed: Arc<AtomicBool>,
    monitor: Arc<AtomicBool>,
    recording: Arc<AtomicBool>,
    level: Arc<AtomicU32>,
    captured: Arc<Mutex<Vec<f32>>>,
    monitor_producer: Arc<Mutex<rtrb::Producer<f32>>>,
    monitor_consumer: Option<rtrb::Consumer<f32>>,
    record_buffer: Option<RecordBuffer>,
    record_start_frame: usize,
    /// Device sample rate once started; the requested/default rate
    /// before that.
    pub sample_rate: u32,
}

impl Recorder {
    pub fn new(settings: AudioSettings) -> Self {
        let sample_rate = crate::sanitize_sample_rate(settings.sample_rate.unwrap_or(44_100));
        let (producer, consumer) = rtrb::RingBuffer::<f32>::new(8192 * 2);
        Self {
            settings,
            stream: None,
            armed: Arc::new(AtomicBool::new(false)),
            monitor: Arc::new(AtomicBool::new(false)),
            recording: Arc::new(AtomicBool::new(false)),
            level: Arc::new(AtomicU32::new(0)),
            captured: Arc::new(Mutex::new(Vec::new())),
            monitor_producer: Arc::new(Mutex::new(producer)),
            monitor_consumer: Some(consumer),
            record_buffer: None,
            record_start_frame: 0,
            sample_rate,
        }
    }

    pub fn settings(&self) -> &AudioSettings {
        &self.settings
    }

    pub fn set_armed(&self, armed: bool) {
        self.armed.store(armed, Ordering::Relaxed);
    }
    pub fn armed(&self) -> bool {
        self.armed.load(Ordering::Relaxed)
    }
    pub fn set_monitor(&self, monitor: bool) {
        self.monitor.store(monitor, Ordering::Relaxed);
    }
    pub fn monitor(&self) -> bool {
        self.monitor.load(Ordering::Relaxed)
    }
    pub fn is_recording(&self) -> bool {
        self.stream.is_some() && self.recording.load(Ordering::Relaxed)
    }

    /// Current input peak level, 0.0.. (may exceed 1.0 on clipping).
    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }

    /// Shared handle to the level meter (f32 bits), for a GUI thread.
    pub fn level_handle(&self) -> Arc<AtomicU32> {
        self.level.clone()
    }

    /// Take the monitor ring consumer (stereo interleaved). Returns
    /// `None` after the first call.
    pub fn monitor_consumer(&mut self) -> Option<rtrb::Consumer<f32>> {
        self.monitor_consumer.take()
    }

    /// Attach a [`RecordBuffer`]: on [`stop`](Recorder::stop) the
    /// captured audio is written into it at `start_frame` (punch /
    /// latency / overdub applied there) and the take is finished.
    pub fn set_record_buffer(&mut self, buffer: RecordBuffer, start_frame: usize) {
        self.record_buffer = Some(buffer);
        self.record_start_frame = start_frame;
    }

    pub fn set_record_start_frame(&mut self, start_frame: usize) {
        self.record_start_frame = start_frame;
    }

    pub fn record_buffer(&self) -> Option<&RecordBuffer> {
        self.record_buffer.as_ref()
    }

    pub fn take_record_buffer(&mut self) -> Option<RecordBuffer> {
        self.record_buffer.take()
    }

    /// Raw captured stereo samples since the last start (pre-punch,
    /// pre-latency, pre-overdub).
    pub fn captured(&self) -> Vec<f32> {
        self.captured.lock().map(|c| c.clone()).unwrap_or_default()
    }

    pub fn captured_frames(&self) -> usize {
        self.captured.lock().map(|c| c.len() / 2).unwrap_or(0)
    }

    pub fn clear_captured(&self) {
        if let Ok(mut c) = self.captured.lock() {
            c.clear();
        }
    }

    /// Open the input stream and begin (capture gated by armed).
    /// Clears previously captured audio. `Err` with a human message
    /// when no input device exists (headless), never panics.
    pub fn start(&mut self) -> Result<(), String> {
        if self.stream.is_some() {
            return Ok(());
        }
        let device =
            find_input_device(&self.settings).ok_or_else(|| "no audio input device".to_string())?;
        let (config, channels, sample_rate) = choose_config(&device, &self.settings, true)?;
        self.sample_rate = sample_rate;
        self.clear_captured();

        let armed = self.armed.clone();
        let monitor = self.monitor.clone();
        let recording = self.recording.clone();
        let recording_cb = recording.clone();
        let level = self.level.clone();
        let captured = self.captured.clone();
        let monitor_producer = self.monitor_producer.clone();
        recording.store(true, Ordering::Relaxed);

        let stream = device
            .build_input_stream(
                config,
                move |data: &[f32], _| {
                    let mut peak = 0.0f32;
                    let capture =
                        recording_cb.load(Ordering::Relaxed) && armed.load(Ordering::Relaxed);
                    let pass_through = monitor.load(Ordering::Relaxed);
                    let mut captured_guard = if capture { captured.lock().ok() } else { None };
                    let mut producer_guard = if pass_through {
                        monitor_producer.lock().ok()
                    } else {
                        None
                    };
                    for frame in data.chunks(channels) {
                        let l = frame.first().copied().unwrap_or(0.0);
                        let r = frame.get(1).copied().unwrap_or(l);
                        peak = peak
                            .max(crate::clean_sample(l).abs())
                            .max(crate::clean_sample(r).abs());
                        if let Some(buf) = captured_guard.as_mut() {
                            buf.push(l);
                            buf.push(r);
                        }
                        if let Some(producer) = producer_guard.as_mut() {
                            let _ = producer.push(l);
                            let _ = producer.push(r);
                        }
                    }
                    let prev = crate::clean_sample(f32::from_bits(level.load(Ordering::Relaxed)));
                    level.store(peak.max(prev * 0.9).min(16.0).to_bits(), Ordering::Relaxed);
                },
                |err| eprintln!("audio input stream error: {err}"),
                None,
            )
            .map_err(|e| {
                recording.store(false, Ordering::Relaxed);
                format!("could not open audio input stream: {e}")
            })?;
        stream.play().map_err(|e| {
            recording.store(false, Ordering::Relaxed);
            format!("could not play input stream: {e}")
        })?;
        self.stream = Some(stream);
        Ok(())
    }

    /// Stop the stream. If a [`RecordBuffer`] is attached, the captured
    /// audio is written into it (at the configured start frame) and the
    /// resulting take finished. Raw audio stays available via
    /// [`captured`](Recorder::captured).
    pub fn stop(&mut self) {
        self.recording.store(false, Ordering::Relaxed);
        self.stream = None;
        self.level.store(0, Ordering::Relaxed);
        if self.record_buffer.is_some() {
            let captured = self.captured();
            if !captured.is_empty() {
                if let Some(buffer) = &mut self.record_buffer {
                    buffer.write_block(self.record_start_frame, &captured);
                    buffer.finish_take();
                }
            }
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.recording.store(false, Ordering::Relaxed);
        self.stream = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn punch_window_and_replace() {
        let mut buf = RecordBuffer::new(vec![1.0; 20]);
        buf.punch = Some((2, 5));
        let written = buf.write_block(0, &[0.5; 20]);
        assert_eq!(written, 3);
        assert_eq!(&buf.existing[0..4], &[1.0, 1.0, 1.0, 1.0]);
        assert_eq!(&buf.existing[4..10], &[0.5; 6]);
        assert_eq!(&buf.existing[10..], &[1.0; 10]);
        let take = buf.finish_take().unwrap();
        assert_eq!(take.start_frame, 2);
        assert_eq!(take.frames(), 3);
        assert_eq!(buf.takes().len(), 1);
        assert!(buf.finish_take().is_none());
    }

    #[test]
    fn overdub_adds_and_grows() {
        let mut buf = RecordBuffer::new(vec![0.25; 4]);
        buf.overdub = true;
        buf.write_block(1, &[0.5; 8]);
        assert_eq!(&buf.existing[0..2], &[0.25, 0.25]);
        assert_eq!(&buf.existing[2..4], &[0.75, 0.75]);
        assert_eq!(&buf.existing[4..10], &[0.5; 6]);
        assert_eq!(buf.frames(), 5);
    }

    #[test]
    fn latency_shifts_earlier_and_drops_negative() {
        let mut buf = RecordBuffer::new(vec![0.0; 20]);
        buf.latency_frames = 2;
        // Captured at frame 4, lands at frame 2.
        buf.write_block(4, &[0.5, 0.5]);
        assert_eq!(buf.existing[4], 0.5);
        assert_eq!(buf.existing[8], 0.0);
        // Captured at 0 with latency 2 would land at -2: dropped.
        assert_eq!(buf.write_block(0, &[0.9, 0.9, 0.9, 0.9, 0.9, 0.9]), 1);
        assert_eq!(buf.existing[0], 0.9);
        // Negative latency shifts later.
        buf.latency_frames = -3;
        buf.write_block(0, &[0.7, 0.7]);
        assert_eq!(buf.existing[6], 0.7);
    }

    #[test]
    fn gap_finishes_take_automatically() {
        let mut buf = RecordBuffer::default();
        buf.write_block(0, &[0.1; 4]);
        buf.write_block(10, &[0.2; 4]);
        assert_eq!(buf.takes().len(), 1);
        assert_eq!(buf.takes()[0].start_frame, 0);
        let take = buf.finish_take().unwrap();
        assert_eq!(take.start_frame, 10);
        assert_eq!(buf.takes().len(), 2);
    }

    #[test]
    fn recorder_headless_is_graceful() {
        let mut recorder = Recorder::new(AudioSettings::default());
        assert!(!recorder.armed());
        recorder.set_armed(true);
        recorder.set_monitor(true);
        assert!(recorder.armed() && recorder.monitor());
        assert!(recorder.monitor_consumer().is_some());
        assert!(recorder.monitor_consumer().is_none());
        assert_eq!(recorder.level(), 0.0);
        match recorder.start() {
            Ok(()) => {
                assert!(recorder.is_recording());
                recorder.stop();
                assert!(!recorder.is_recording());
            }
            Err(message) => assert!(!message.is_empty()),
        }
        assert_eq!(recorder.captured().len() % 2, 0);
    }
}
