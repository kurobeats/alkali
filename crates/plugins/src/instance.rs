//! Unified, stateful plug-in instances (CLAP and VST3).
//!
//! [`PluginInstance`] owns everything needed to keep one plug-in alive and
//! processing between blocks: for CLAP the loaded entry, the main-thread
//! instance and the started audio processor; for VST3 the host and plug-in.
//! It is the stateful counterpart of the one-shot offline helpers in the
//! crate root (`process_stereo`, `render_vst3_instrument`, ...), which keep
//! working unchanged.
//!
//! Threading: a `PluginInstance` is [`Send`] but not `Sync`. Every operation
//! takes `&mut self`, so an instance can be moved to (and then used on) an
//! audio thread, but it can never be used from two threads at once.
//! `process_block` is the audio-thread operation; `params`, `get_param`,
//! `set_param`, `save_state` and `load_state` may allocate and call into
//! plug-in main-thread code, so call them between blocks, not from inside a
//! realtime callback that cannot tolerate that. Parameter/state calls made
//! after moving the instance happen on the thread that now owns it; some
//! plug-ins are picky about main-thread affinity (notably with a GUI editor
//! open), so prefer opening, configuring and only then moving an instance,
//! and do not move it while an editor window is attached to it.

use crate::{AlkaliHost, AlkaliHostMainThread, AlkaliHostShared, ParamInfo};
use clack_host::events::event_types::{
    MidiEvent as ClapMidiEvent, NoteOffEvent, NoteOnEvent, ParamValueEvent,
};
use clack_host::events::Match;
use clack_host::prelude::PluginInstance as ClapPluginInstance;
use clack_host::prelude::*;
use clack_host::utils::ClapId;
use std::path::Path;

/// Which plug-in format a [`PluginInstance`] was opened from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PluginKind {
    Clap,
    Vst3,
}

/// A MIDI event scheduled at a frame offset within a process block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MidiEventAt {
    /// Frame offset within the block passed to `process_block`.
    /// Events at or past the end of the block are dropped.
    pub offset: usize,
    pub kind: MidiKind,
}

impl MidiEventAt {
    pub fn new(offset: usize, kind: MidiKind) -> Self {
        Self { offset, kind }
    }

    pub fn note_on(offset: usize, channel: u8, pitch: u8, velocity: u8) -> Self {
        Self::new(
            offset,
            MidiKind::NoteOn {
                channel,
                pitch,
                velocity,
            },
        )
    }

    pub fn note_off(offset: usize, channel: u8, pitch: u8, velocity: u8) -> Self {
        Self::new(
            offset,
            MidiKind::NoteOff {
                channel,
                pitch,
                velocity,
            },
        )
    }
}

/// One MIDI channel message. Channels are 0-based (`0..=15`); channel, pitch,
/// velocity, controller, value and program are clamped to their MIDI ranges
/// when the event is delivered to a plug-in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MidiKind {
    NoteOn {
        channel: u8,
        pitch: u8,
        velocity: u8,
    },
    NoteOff {
        channel: u8,
        pitch: u8,
        velocity: u8,
    },
    ControlChange {
        channel: u8,
        controller: u8,
        value: u8,
    },
    /// Pitch bend, `-8192..=8191` with `0` at centre (clamped on delivery).
    PitchBend {
        channel: u8,
        value: i16,
    },
    ProgramChange {
        channel: u8,
        program: u8,
    },
}

impl MidiKind {
    /// The raw MIDI 1.0 bytes for this message (status, data1, data2).
    /// Program change has no second data byte; it is sent as `0`.
    pub fn to_midi_bytes(&self) -> [u8; 3] {
        fn ch(channel: u8) -> u8 {
            channel.min(15)
        }
        fn d(value: u8) -> u8 {
            value.min(127)
        }
        match *self {
            MidiKind::NoteOn {
                channel,
                pitch,
                velocity,
            } => [0x90 | ch(channel), d(pitch), d(velocity)],
            MidiKind::NoteOff {
                channel,
                pitch,
                velocity,
            } => [0x80 | ch(channel), d(pitch), d(velocity)],
            MidiKind::ControlChange {
                channel,
                controller,
                value,
            } => [0xB0 | ch(channel), d(controller), d(value)],
            MidiKind::PitchBend { channel, value } => {
                let raw = (i32::from(value.clamp(-8192, 8191)) + 8192) as u16;
                [0xE0 | ch(channel), (raw & 0x7F) as u8, (raw >> 7) as u8]
            }
            MidiKind::ProgramChange { channel, program } => [0xC0 | ch(channel), d(program), 0],
        }
    }
}

/// Magic prefix of an encoded parameter snapshot (see
/// [`encode_param_snapshot`]).
const PARAM_SNAPSHOT_MAGIC: &[u8; 6] = b"ALKPS1";

/// Encode a parameter snapshot (`(id, value)` pairs, as returned by
/// [`PluginInstance::save_param_snapshot`]) into bytes for project storage.
/// This is a host-side fallback for plug-ins without usable state support;
/// it is not plug-in state and [`PluginInstance::load_state`] will not
/// accept it — pair it with [`decode_param_snapshot`] and
/// [`PluginInstance::restore_param_snapshot`].
pub fn encode_param_snapshot(snapshot: &[(u32, f64)]) -> Vec<u8> {
    let mut out = Vec::with_capacity(PARAM_SNAPSHOT_MAGIC.len() + 4 + snapshot.len() * 12);
    out.extend_from_slice(PARAM_SNAPSHOT_MAGIC);
    out.extend_from_slice(&(snapshot.len() as u32).to_le_bytes());
    for (id, value) in snapshot {
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&value.to_bits().to_le_bytes());
    }
    out
}

/// Decode bytes produced by [`encode_param_snapshot`].
pub fn decode_param_snapshot(bytes: &[u8]) -> Result<Vec<(u32, f64)>, String> {
    let header = PARAM_SNAPSHOT_MAGIC.len() + 4;
    if bytes.len() < header || &bytes[..PARAM_SNAPSHOT_MAGIC.len()] != PARAM_SNAPSHOT_MAGIC {
        return Err("not an Alkali parameter snapshot".into());
    }
    let count = u32::from_le_bytes(
        bytes[PARAM_SNAPSHOT_MAGIC.len()..header]
            .try_into()
            .expect("4-byte count"),
    ) as usize;
    let expected = header
        .checked_add(
            count
                .checked_mul(12)
                .ok_or("parameter snapshot too large")?,
        )
        .ok_or("parameter snapshot too large")?;
    if bytes.len() != expected {
        return Err(format!(
            "parameter snapshot has {} bytes, expected {expected}",
            bytes.len()
        ));
    }
    let mut out = Vec::with_capacity(count);
    let mut pos = header;
    for _ in 0..count {
        let id = u32::from_le_bytes(bytes[pos..pos + 4].try_into().expect("4-byte id"));
        let bits = u64::from_le_bytes(bytes[pos + 4..pos + 12].try_into().expect("8-byte value"));
        out.push((id, f64::from_bits(bits)));
        pos += 12;
    }
    Ok(out)
}

fn validate_config(sample_rate: u32, max_block: usize) -> Result<(), String> {
    if sample_rate == 0 {
        return Err("sample rate must be greater than zero".into());
    }
    if sample_rate > 768_000 {
        return Err("sample rate is too large".into());
    }
    if max_block == 0 {
        return Err("max block size must be greater than zero".into());
    }
    // Scratch buffers are sized by max_block up front; an absurd value
    // would allocate gigabytes before the plug-in even loads.
    if max_block > (1 << 20) {
        return Err("max block size is too large".into());
    }
    Ok(())
}

/// A live, stateful plug-in instance. See the module docs for threading.
pub struct PluginInstance {
    kind: PluginKind,
    name: String,
    latency: u32,
    is_instrument: bool,
    sample_rate: u32,
    max_block: usize,
    inner: Inner,
}

// SAFETY: clack's main-thread `PluginInstance` is `!Send` to enforce CLAP's
// main-thread rules, and that is the only `!Send` part here (the CLAP audio
// processor and entry, and the VST3 plug-in/host, are already `Send`).
// Moving the whole wrapper moves entry, instance and processor together, and
// every method takes `&mut self`, so no two threads can ever call into the
// plug-in concurrently and no reference into it can outlive a call. What
// `Send` cannot guarantee is a plug-in's own main-thread affinity for
// params/state calls after a move; that is documented at module level as a
// caller obligation, the same one every host that owns instances on an audio
// thread already has.
unsafe impl Send for PluginInstance {}

enum Inner {
    Clap(Box<ClapInner>),
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    Vst3(Box<Vst3Inner>),
}

impl std::fmt::Debug for PluginInstance {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginInstance")
            .field("kind", &self.kind)
            .field("name", &self.name)
            .field("latency", &self.latency)
            .field("is_instrument", &self.is_instrument)
            .field("sample_rate", &self.sample_rate)
            .field("max_block", &self.max_block)
            .finish_non_exhaustive()
    }
}

impl PluginInstance {
    /// Open the CLAP plug-in `plugin_id` from the bundle/library at `path`,
    /// activated and started at `sample_rate` for blocks of up to
    /// `max_block` frames (larger blocks are chunked internally).
    ///
    /// Loading executes the bundle's entry point, so only call this on paths
    /// the user chose.
    pub fn open_clap(
        path: &Path,
        plugin_id: &str,
        sample_rate: u32,
        max_block: usize,
    ) -> Result<Self, String> {
        validate_config(sample_rate, max_block)?;
        if plugin_id.is_empty() {
            return Err("CLAP plug-in id must not be empty".into());
        }
        let entry = unsafe { PluginEntry::load(path) }
            .map_err(|e| format!("failed to load CLAP bundle {}: {e}", path.display()))?;
        let factory = entry
            .get_plugin_factory()
            .ok_or_else(|| format!("no plug-in factory in {}", path.display()))?;
        let descriptor = factory
            .plugin_descriptors()
            .find(|d| d.id().is_some_and(|id| id.to_string_lossy() == plugin_id))
            .ok_or_else(|| {
                let available: Vec<String> = factory
                    .plugin_descriptors()
                    .filter_map(|d| d.id().map(|id| id.to_string_lossy().into_owned()))
                    .collect();
                format!(
                    "plug-in {plugin_id} not in {}; available: {}",
                    path.display(),
                    if available.is_empty() {
                        "(none)".to_string()
                    } else {
                        available.join(", ")
                    }
                )
            })?;
        let name = descriptor
            .name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| plugin_id.to_string());
        let is_instrument = descriptor
            .features()
            .any(|f| f.to_string_lossy().eq_ignore_ascii_case("instrument"));
        let id = descriptor.id().ok_or("plug-in has no id")?.to_owned();

        let host_info =
            HostInfo::new("Alkali", "Alkali", "", "0.1.0").map_err(|e| e.to_string())?;
        let mut instance = ClapPluginInstance::<AlkaliHost>::new(
            |_| AlkaliHostShared::default(),
            AlkaliHostMainThread::from_shared,
            &entry,
            id.as_c_str(),
            &host_info,
        )
        .map_err(|e| format!("failed to instantiate {plugin_id}: {e}"))?;
        let config = PluginAudioConfiguration {
            sample_rate: f64::from(sample_rate),
            min_frames_count: 1,
            max_frames_count: max_block as u32,
        };
        let stopped = instance
            .activate(|_, _| (), config)
            .map_err(|e| format!("failed to activate {plugin_id}: {e}"))?;
        // Latency may be set during activation; read it before starting.
        let latency = {
            use clack_extensions::latency::PluginLatency;
            let handle = instance.plugin_handle();
            handle
                .get_extension::<PluginLatency>()
                .map(|l| l.get(&handle))
                .unwrap_or(0)
        };
        let processor = match stopped.start_processing() {
            Ok(processor) => processor,
            Err(e) => {
                instance.deactivate(e.into_stopped_processor());
                return Err(format!("failed to start processing {plugin_id}"));
            }
        };
        Ok(Self {
            kind: PluginKind::Clap,
            name,
            latency,
            is_instrument,
            sample_rate,
            max_block,
            inner: Inner::Clap(Box::new(ClapInner {
                processor: Some(processor),
                instance: Some(instance),
                _entry: entry,
                pending_params: Vec::new(),
                in_l: vec![0.0; max_block],
                in_r: vec![0.0; max_block],
                out_l: vec![0.0; max_block],
                out_r: vec![0.0; max_block],
                input_ports: AudioPorts::with_capacity(2, 1),
                output_ports: AudioPorts::with_capacity(2, 1),
                input_event_buffer: EventBuffer::with_capacity(64),
                output_event_buffer: EventBuffer::with_capacity(64),
            })),
        })
    }

    /// Open the VST3 plug-in at `path`, started at `sample_rate` for blocks
    /// of up to `max_block` frames (larger blocks are chunked internally).
    /// The bundle's main audio class is loaded; there is no class selection.
    ///
    /// Loading executes plug-in code, so only call this on paths the user
    /// chose. VST3 hosting is only available on Linux, Windows and macOS.
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    pub fn open_vst3(path: &Path, sample_rate: u32, max_block: usize) -> Result<Self, String> {
        validate_config(sample_rate, max_block)?;
        let mut host = vst3_host::Vst3Host::builder()
            .sample_rate(f64::from(sample_rate))
            .block_size(max_block)
            .build()
            .map_err(|e| e.to_string())?;
        let mut plugin = host
            .load_plugin(path)
            .map_err(|e| format!("failed to load VST3 plug-in {}: {e}", path.display()))?;
        let info = plugin.info().clone();
        let name = if info.name.is_empty() {
            path.file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "VST3 plug-in".to_string())
        } else {
            info.name.clone()
        };
        let is_instrument = info.category.to_lowercase().contains("instrument")
            || (info.has_midi_input && info.audio_inputs == 0);
        plugin
            .start_processing()
            .map_err(|e| format!("failed to start processing {}: {e}", path.display()))?;
        let latency = plugin.latency_samples();
        Ok(Self {
            kind: PluginKind::Vst3,
            name,
            latency,
            is_instrument,
            sample_rate,
            max_block,
            inner: Inner::Vst3(Box::new(Vst3Inner {
                plugin,
                buffers: vst3_host::AudioBuffers::new(2, 2, max_block, f64::from(sample_rate)),
                _host: host,
            })),
        })
    }

    /// Open a VST3 plug-in (unsupported on this platform).
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    pub fn open_vst3(_path: &Path, _sample_rate: u32, _max_block: usize) -> Result<Self, String> {
        Err("VST3 hosting is not supported on this platform".into())
    }

    /// Open a plug-in by file extension: `.clap` (requires `plugin_id`) or
    /// `.vst3` (`plugin_id` is ignored). Anything else is an error; use
    /// [`PluginInstance::open_clap`] directly for a bare shared library.
    pub fn open(
        path: &Path,
        plugin_id: Option<&str>,
        sample_rate: u32,
        max_block: usize,
    ) -> Result<Self, String> {
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase());
        match ext.as_deref() {
            Some("clap") => {
                let plugin_id = plugin_id.filter(|id| !id.is_empty()).ok_or_else(|| {
                    format!("CLAP bundle {} requires a plug-in id", path.display())
                })?;
                Self::open_clap(path, plugin_id, sample_rate, max_block)
            }
            Some("vst3") => Self::open_vst3(path, sample_rate, max_block),
            other => Err(format!(
                "unsupported plug-in extension {} for {} (expected .clap or .vst3)",
                other
                    .map(|e| format!(".{e}"))
                    .unwrap_or_else(|| "(none)".into()),
                path.display()
            )),
        }
    }

    pub fn kind(&self) -> PluginKind {
        self.kind
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Reported processing latency in samples, as read when the plug-in was
    /// opened (after activation). It is not re-queried if the plug-in later
    /// reports a change.
    pub fn latency(&self) -> u32 {
        self.latency
    }

    /// Whether the plug-in describes itself as an instrument (CLAP
    /// descriptor feature, or VST3 category / MIDI-in with no audio input).
    pub fn is_instrument(&self) -> bool {
        self.is_instrument
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn max_block(&self) -> usize {
        self.max_block
    }

    /// Process one block of interleaved stereo audio in place: the buffer
    /// holds the input on entry (silence for an instrument) and is replaced
    /// by the plug-in's output. `events` are delivered at their frame
    /// offsets; events at or past the end of the block are dropped. Blocks
    /// larger than `max_block` are processed in chunks, with event offsets
    /// rebased per chunk. An odd-length buffer is an error. An empty buffer
    /// is a no-op (queued parameter changes stay queued).
    pub fn process_block(
        &mut self,
        interleaved_stereo: &mut [f32],
        events: &[MidiEventAt],
    ) -> Result<(), String> {
        if !interleaved_stereo.len().is_multiple_of(2) {
            return Err("interleaved stereo buffer has an odd number of samples".into());
        }
        if interleaved_stereo.is_empty() {
            return Ok(());
        }
        match &mut self.inner {
            Inner::Clap(inner) => inner.process(interleaved_stereo, events, self.max_block),
            #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
            Inner::Vst3(inner) => inner.process(interleaved_stereo, events, self.max_block),
        }
    }

    /// The plug-in's parameters. CLAP values are in each parameter's plain
    /// range (`min..=max` as reported); VST3 values are normalized
    /// `0.0..=1.0`. Empty if the plug-in exposes no parameters (or, for
    /// CLAP, has no params extension).
    pub fn params(&mut self) -> Vec<ParamInfo> {
        match &mut self.inner {
            Inner::Clap(inner) => inner.params(),
            #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
            Inner::Vst3(inner) => inner.params(),
        }
    }

    /// Current value of parameter `id`, or `None` if unknown. For CLAP a
    /// value queued by [`PluginInstance::set_param`] but not yet delivered
    /// in a block is reported, since that is what the plug-in is about to
    /// receive.
    pub fn get_param(&mut self, id: u32) -> Option<f64> {
        match &mut self.inner {
            Inner::Clap(inner) => inner.get_param(id),
            #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
            Inner::Vst3(inner) => inner.plugin.get_parameter(id).ok(),
        }
    }

    /// Set parameter `id`. CLAP: queued as a parameter-value event at offset
    /// 0 of the next processed block (repeated sets before a block collapse
    /// to the last value); plain-range value, not clamped. VST3: applied
    /// immediately, value clamped to the normalized `0.0..=1.0` range.
    pub fn set_param(&mut self, id: u32, value: f64) -> Result<(), String> {
        if !value.is_finite() {
            return Err(format!("parameter {id} value must be finite"));
        }
        match &mut self.inner {
            Inner::Clap(inner) => inner.set_param(id, value),
            #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
            Inner::Vst3(inner) => inner
                .plugin
                .set_parameter(id, value.clamp(0.0, 1.0))
                .map_err(|e| e.to_string()),
        }
    }

    /// Opaque plug-in state bytes for project storage, to be restored with
    /// [`PluginInstance::load_state`] on the same plug-in.
    ///
    /// CLAP uses the state extension and errors if the plug-in does not
    /// implement it. VST3 uses vst3-host's real component+controller state
    /// blob and errors if the plug-in does not support state saving. In
    /// either error case [`PluginInstance::save_param_snapshot`] is the
    /// fallback that always works (parameters only, no other state).
    pub fn save_state(&mut self) -> Result<Vec<u8>, String> {
        match &mut self.inner {
            Inner::Clap(inner) => inner.save_state(),
            #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
            Inner::Vst3(inner) => inner
                .plugin
                .save_state()
                .map_err(|e| format!("failed to save VST3 state: {e}")),
        }
    }

    /// Restore state bytes previously produced by
    /// [`PluginInstance::save_state`] on the same plug-in. Call between
    /// blocks; the plug-in stays activated/started.
    pub fn load_state(&mut self, bytes: &[u8]) -> Result<(), String> {
        match &mut self.inner {
            Inner::Clap(inner) => inner.load_state(bytes),
            #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
            Inner::Vst3(inner) => inner
                .plugin
                .load_state(bytes)
                .map_err(|e| format!("failed to load VST3 state: {e}")),
        }
    }

    /// Snapshot of every parameter's current `(id, value)`. Always works,
    /// including for plug-ins with no state support; it captures parameters
    /// only, not samples, wavetables or other internal state. Persist with
    /// [`encode_param_snapshot`] if bytes are needed.
    pub fn save_param_snapshot(&mut self) -> Vec<(u32, f64)> {
        self.params()
            .into_iter()
            .filter_map(|param| self.get_param(param.id).map(|value| (param.id, value)))
            .collect()
    }

    /// Apply a snapshot from [`PluginInstance::save_param_snapshot`]. Every
    /// entry is attempted; if any fail, the first failure is returned after
    /// the rest have been applied. For CLAP the values take effect at the
    /// next processed block.
    pub fn restore_param_snapshot(&mut self, snapshot: &[(u32, f64)]) -> Result<(), String> {
        let mut first_error: Option<String> = None;
        for &(id, value) in snapshot {
            if let Err(e) = self.set_param(id, value) {
                first_error.get_or_insert(e);
            }
        }
        match first_error {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

/// CLAP state. Field order is the drop order for the fields the manual
/// `Drop` impl does not take first: the entry (which keeps the bundle loaded)
/// is declared last so it outlives the instance and processor.
struct ClapInner {
    processor: Option<StartedPluginAudioProcessor<AlkaliHost>>,
    instance: Option<ClapPluginInstance<AlkaliHost>>,
    /// Never read: held only to keep the bundle loaded, and declared
    /// after `instance` so it drops last.
    _entry: PluginEntry,
    pending_params: Vec<(u32, f64)>,
    in_l: Vec<f32>,
    in_r: Vec<f32>,
    out_l: Vec<f32>,
    out_r: Vec<f32>,
    input_ports: AudioPorts,
    output_ports: AudioPorts,
    input_event_buffer: EventBuffer,
    output_event_buffer: EventBuffer,
}

impl Drop for ClapInner {
    fn drop(&mut self) {
        // Stop and deactivate in CLAP lifecycle order; simply dropping the
        // started processor / instance would leak the plug-in instead of
        // destroying it. The entry field drops after this, last.
        if let (Some(processor), Some(instance)) = (self.processor.take(), self.instance.as_mut()) {
            let stopped = processor.stop_processing();
            instance.deactivate(stopped);
        }
        // `instance` (now deactivated) and then `entry` drop as fields.
    }
}

impl ClapInner {
    fn process(
        &mut self,
        interleaved_stereo: &mut [f32],
        events: &[MidiEventAt],
        max_block: usize,
    ) -> Result<(), String> {
        let frames = interleaved_stereo.len() / 2;
        let Self {
            processor,
            pending_params,
            in_l,
            in_r,
            out_l,
            out_r,
            input_ports,
            output_ports,
            input_event_buffer,
            output_event_buffer,
            ..
        } = self;
        let processor = processor
            .as_mut()
            .ok_or("CLAP plug-in processor is not running")?;

        let mut pos = 0;
        let mut first_chunk = true;
        while pos < frames {
            let n = max_block.min(frames - pos);
            for i in 0..n {
                in_l[i] = interleaved_stereo[(pos + i) * 2];
                in_r[i] = interleaved_stereo[(pos + i) * 2 + 1];
            }
            input_event_buffer.clear();
            if first_chunk {
                for (id, value) in pending_params.drain(..) {
                    if let Some(id) = ClapId::from_raw(id) {
                        input_event_buffer.push(&ParamValueEvent::new(
                            0,
                            id,
                            Pckn::match_all(),
                            value,
                        ));
                    }
                }
            }
            for event in events
                .iter()
                .filter(|e| e.offset >= pos && e.offset < pos + n)
            {
                push_clap_event(input_event_buffer, event, (event.offset - pos) as u32);
            }
            input_event_buffer.sort();
            output_event_buffer.clear();
            {
                let input_events = InputEvents::from_buffer(input_event_buffer);
                let mut output_events = OutputEvents::from_buffer(output_event_buffer);
                let input_audio = input_ports.with_input_buffers([AudioPortBuffer {
                    latency: 0,
                    channels: AudioPortBufferType::f32_input_only(
                        [&mut in_l[..n], &mut in_r[..n]]
                            .into_iter()
                            .map(InputChannel::variable),
                    ),
                }]);
                let mut output_audio = output_ports.with_output_buffers([AudioPortBuffer {
                    latency: 0,
                    channels: AudioPortBufferType::f32_output_only(
                        [&mut out_l[..n], &mut out_r[..n]].into_iter(),
                    ),
                }]);
                processor
                    .process(
                        &input_audio,
                        &mut output_audio,
                        &input_events,
                        &mut output_events,
                        None,
                        None,
                    )
                    .map_err(|e| format!("CLAP plug-in failed to process: {e}"))?;
            }
            for i in 0..n {
                interleaved_stereo[(pos + i) * 2] =
                    if out_l[i].is_finite() { out_l[i] } else { 0.0 };
                interleaved_stereo[(pos + i) * 2 + 1] =
                    if out_r[i].is_finite() { out_r[i] } else { 0.0 };
            }
            pos += n;
            first_chunk = false;
        }
        Ok(())
    }

    fn params(&mut self) -> Vec<ParamInfo> {
        use clack_extensions::params::{ParamInfoBuffer, PluginParams};
        let Some(instance) = self.instance.as_mut() else {
            return Vec::new();
        };
        let handle = instance.plugin_handle();
        let Some(params) = handle.get_extension::<PluginParams>() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for i in 0..params.count(&handle).min(100_000) {
            let mut buffer = ParamInfoBuffer::new();
            if let Some(info) = params.get_info(&handle, i, &mut buffer) {
                out.push(ParamInfo {
                    id: info.id.get(),
                    name: String::from_utf8_lossy(info.name).into_owned(),
                    min: info.min_value,
                    max: info.max_value,
                    default: info.default_value,
                });
            }
        }
        out
    }

    fn get_param(&mut self, id: u32) -> Option<f64> {
        if let Some((_, value)) = self.pending_params.iter().rev().find(|(pid, _)| *pid == id) {
            return Some(*value);
        }
        use clack_extensions::params::PluginParams;
        let clap_id = ClapId::from_raw(id)?;
        let handle = self.instance.as_mut()?.plugin_handle();
        handle
            .get_extension::<PluginParams>()?
            .get_value(&handle, clap_id)
    }

    fn set_param(&mut self, id: u32, value: f64) -> Result<(), String> {
        use clack_extensions::params::PluginParams;
        if ClapId::from_raw(id).is_none() {
            return Err(format!("invalid CLAP parameter id {id}"));
        }
        let handle = self
            .instance
            .as_mut()
            .ok_or("CLAP plug-in instance is gone")?
            .plugin_handle();
        if handle.get_extension::<PluginParams>().is_none() {
            return Err("CLAP plug-in has no params extension".into());
        }
        if self.pending_params.len() >= 100_000
            && !self.pending_params.iter().any(|(pid, _)| *pid == id)
        {
            return Err("too many pending parameter changes".into());
        }
        // Collapse repeated sets before the next block to the last value.
        self.pending_params.retain(|(pid, _)| *pid != id);
        self.pending_params.push((id, value));
        Ok(())
    }

    fn save_state(&mut self) -> Result<Vec<u8>, String> {
        use clack_extensions::state::PluginState;
        let handle = self
            .instance
            .as_mut()
            .ok_or("CLAP plug-in instance is gone")?
            .plugin_handle();
        let state = handle
            .get_extension::<PluginState>()
            .ok_or("CLAP plug-in has no state extension; use save_param_snapshot instead")?;
        let mut bytes = Vec::new();
        state
            .save(&handle, &mut bytes)
            .map_err(|e| format!("failed to save CLAP state: {e}"))?;
        Ok(bytes)
    }

    fn load_state(&mut self, bytes: &[u8]) -> Result<(), String> {
        use clack_extensions::state::PluginState;
        let handle = self
            .instance
            .as_mut()
            .ok_or("CLAP plug-in instance is gone")?
            .plugin_handle();
        let state = handle
            .get_extension::<PluginState>()
            .ok_or("CLAP plug-in has no state extension; use restore_param_snapshot instead")?;
        let mut reader = std::io::Cursor::new(bytes);
        state
            .load(&handle, &mut reader)
            .map_err(|e| format!("failed to load CLAP state: {e}"))
    }
}

fn push_clap_event(buffer: &mut EventBuffer, event: &MidiEventAt, offset: u32) {
    match event.kind {
        MidiKind::NoteOn {
            channel,
            pitch,
            velocity,
        } => buffer.push(&NoteOnEvent::new(
            offset,
            Pckn::new(
                0u16,
                u16::from(channel.min(15)),
                u16::from(pitch.min(127)),
                Match::All,
            ),
            f64::from(velocity.min(127)) / 127.0,
        )),
        MidiKind::NoteOff {
            channel,
            pitch,
            velocity,
        } => buffer.push(&NoteOffEvent::new(
            offset,
            Pckn::new(
                0u16,
                u16::from(channel.min(15)),
                u16::from(pitch.min(127)),
                Match::All,
            ),
            f64::from(velocity.min(127)) / 127.0,
        )),
        // CC, pitch bend and program change go out as raw MIDI 1.0; CLAP
        // has no dedicated core events for them.
        kind => buffer.push(&ClapMidiEvent::new(offset, 0, kind.to_midi_bytes())),
    }
}

/// VST3 state. `plugin` is declared before `_host` so the plug-in drops
/// before the host that loaded it.
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
struct Vst3Inner {
    plugin: vst3_host::Plugin,
    buffers: vst3_host::AudioBuffers,
    _host: vst3_host::Vst3Host,
}

#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
impl Drop for Vst3Inner {
    fn drop(&mut self) {
        let _ = self.plugin.stop_processing();
    }
}

#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
impl Vst3Inner {
    fn process(
        &mut self,
        interleaved_stereo: &mut [f32],
        events: &[MidiEventAt],
        max_block: usize,
    ) -> Result<(), String> {
        let frames = interleaved_stereo.len() / 2;
        let mut pos = 0;
        while pos < frames {
            let n = max_block.min(frames - pos);
            for event in events
                .iter()
                .filter(|e| e.offset >= pos && e.offset < pos + n)
            {
                self.plugin
                    .send_midi_event_at(to_vst3_event(event.kind), (event.offset - pos) as i32)
                    .map_err(|e| e.to_string())?;
            }
            // Reuse the scratch buffers, resizing (capacity is retained) so
            // they always look like a fresh `AudioBuffers::new(2, 2, n, ..)`.
            self.buffers.block_size = n;
            for channel in self.buffers.inputs.iter_mut() {
                channel.resize(n, 0.0);
            }
            for channel in self.buffers.outputs.iter_mut() {
                channel.resize(n, 0.0);
                channel.fill(0.0);
            }
            for i in 0..n {
                if let Some(slot) = self.buffers.inputs.first_mut().and_then(|c| c.get_mut(i)) {
                    *slot = interleaved_stereo[(pos + i) * 2];
                }
                if let Some(slot) = self.buffers.inputs.get_mut(1).and_then(|c| c.get_mut(i)) {
                    *slot = interleaved_stereo[(pos + i) * 2 + 1];
                }
            }
            self.plugin
                .process_audio(&mut self.buffers)
                .map_err(|e| format!("VST3 plug-in failed to process: {e}"))?;
            for i in 0..n {
                let l = self
                    .buffers
                    .outputs
                    .first()
                    .and_then(|c| c.get(i))
                    .copied()
                    .unwrap_or(0.0);
                let r = self
                    .buffers
                    .outputs
                    .get(1)
                    .or_else(|| self.buffers.outputs.first())
                    .and_then(|c| c.get(i))
                    .copied()
                    .unwrap_or(0.0);
                interleaved_stereo[(pos + i) * 2] = if l.is_finite() { l } else { 0.0 };
                interleaved_stereo[(pos + i) * 2 + 1] = if r.is_finite() { r } else { 0.0 };
            }
            pos += n;
        }
        Ok(())
    }

    fn params(&mut self) -> Vec<ParamInfo> {
        match self.plugin.get_parameters() {
            Ok(params) => params
                .into_iter()
                .map(|p| ParamInfo {
                    id: p.id,
                    name: p.name,
                    // VST3 parameter values are normalized; p.min/p.max are
                    // 0.0/1.0 in that space.
                    min: p.min,
                    max: p.max,
                    default: p.default,
                })
                .collect(),
            Err(_) => Vec::new(),
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
fn to_vst3_event(kind: MidiKind) -> vst3_host::MidiEvent {
    fn channel(channel: u8) -> vst3_host::MidiChannel {
        vst3_host::MidiChannel::from_index(channel.min(15)).unwrap_or(vst3_host::MidiChannel::Ch1)
    }
    match kind {
        MidiKind::NoteOn {
            channel: ch,
            pitch,
            velocity,
        } => vst3_host::MidiEvent::NoteOn {
            channel: channel(ch),
            note: pitch.min(127),
            velocity: velocity.min(127),
        },
        MidiKind::NoteOff {
            channel: ch,
            pitch,
            velocity,
        } => vst3_host::MidiEvent::NoteOff {
            channel: channel(ch),
            note: pitch.min(127),
            velocity: velocity.min(127),
        },
        MidiKind::ControlChange {
            channel: ch,
            controller,
            value,
        } => vst3_host::MidiEvent::ControlChange {
            channel: channel(ch),
            controller: controller.min(127),
            value: value.min(127),
        },
        MidiKind::PitchBend { channel: ch, value } => vst3_host::MidiEvent::PitchBend {
            channel: channel(ch),
            value: (i32::from(value.clamp(-8192, 8191)) + 8192) as u16,
        },
        MidiKind::ProgramChange {
            channel: ch,
            program,
        } => vst3_host::MidiEvent::ProgramChange {
            channel: channel(ch),
            program: program.min(127),
        },
    }
}

/// Live-instrument adapter over a [`PluginInstance`]: note/CC/pitch-bend
/// calls queue events at offset 0, and `process_block` delivers everything
/// queued since the last block. Method names mirror the engine's live
/// instrument interface without depending on the engine crate.
#[derive(Debug)]
pub struct LivePluginInstrument {
    instance: PluginInstance,
    pending: Vec<MidiEventAt>,
}

impl LivePluginInstrument {
    pub fn new(instance: PluginInstance) -> Self {
        Self {
            instance,
            pending: Vec::new(),
        }
    }

    /// Open a plug-in (by extension, see [`PluginInstance::open`]) and wrap
    /// it as a live instrument.
    pub fn open(
        path: &Path,
        plugin_id: Option<&str>,
        sample_rate: u32,
        max_block: usize,
    ) -> Result<Self, String> {
        Ok(Self::new(PluginInstance::open(
            path,
            plugin_id,
            sample_rate,
            max_block,
        )?))
    }

    pub fn instance(&mut self) -> &mut PluginInstance {
        &mut self.instance
    }

    pub fn into_instance(self) -> PluginInstance {
        self.instance
    }

    /// Events queued for the next block.
    pub fn pending_len(&self) -> usize {
        self.pending.len()
    }

    pub fn note_on(&mut self, pitch: u8, velocity: u8) {
        self.note_on_channel(0, pitch, velocity);
    }

    pub fn note_off(&mut self, pitch: u8) {
        self.note_off_channel(0, pitch, 0);
    }

    fn queue(&mut self, event: MidiEventAt) {
        // Bound the queue if blocks stop being processed: oldest
        // events are dropped rather than growing without limit.
        if self.pending.len() >= 65_536 {
            self.pending.drain(..32_768);
        }
        self.pending.push(event);
    }

    pub fn note_on_channel(&mut self, channel: u8, pitch: u8, velocity: u8) {
        self.queue(MidiEventAt::note_on(0, channel, pitch, velocity));
    }

    pub fn note_off_channel(&mut self, channel: u8, pitch: u8, velocity: u8) {
        self.queue(MidiEventAt::note_off(0, channel, pitch, velocity));
    }

    pub fn cc(&mut self, controller: u8, value: u8) {
        self.cc_channel(0, controller, value);
    }

    pub fn cc_channel(&mut self, channel: u8, controller: u8, value: u8) {
        self.queue(MidiEventAt::new(
            0,
            MidiKind::ControlChange {
                channel,
                controller,
                value,
            },
        ));
    }

    /// Queue a pitch bend (`-8192..=8191`, `0` = centre) on channel 0.
    pub fn pitch_bend(&mut self, value: i16) {
        self.pitch_bend_channel(0, value);
    }

    pub fn pitch_bend_channel(&mut self, channel: u8, value: i16) {
        self.queue(MidiEventAt::new(0, MidiKind::PitchBend { channel, value }));
    }

    pub fn program_change(&mut self, program: u8) {
        self.queue(MidiEventAt::new(
            0,
            MidiKind::ProgramChange {
                channel: 0,
                program,
            },
        ));
    }

    /// Queue all-notes-off (CC 123) on channel 0.
    pub fn all_notes_off(&mut self) {
        self.cc(123, 0);
    }

    /// Process one interleaved-stereo block, delivering every queued event
    /// at offset 0. The buffer's contents are **replaced** by the plug-in's
    /// output (not added to): pre-zero it for an instrument, or fill it with
    /// input audio for an effect, and mix the result yourself. Queued
    /// events are consumed even if processing returns an error.
    pub fn process_block(&mut self, interleaved_stereo: &mut [f32]) -> Result<(), String> {
        let pending = std::mem::take(&mut self.pending);
        self.instance.process_block(interleaved_stereo, &pending)
    }
}
