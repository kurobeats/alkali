//! CLAP plug-in discovery and hosting via clack-host (MIT/Apache-2.0).

use clack_host::prelude::PluginInstance as ClapPluginInstance;
use clack_host::prelude::*;
use std::path::PathBuf;

pub mod editor;
pub mod instance;
pub use editor::open_editor;
pub use instance::{LivePluginInstrument, MidiEventAt, MidiKind, PluginInstance, PluginKind};

#[derive(Clone, Debug)]
pub struct PluginInfo {
    pub path: PathBuf,
    pub id: String,
    pub name: String,
    pub vendor: String,
}

/// Standard CLAP search paths on Linux.
pub fn search_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        paths.push(PathBuf::from(home).join(".clap"));
    }
    if let Some(extra) = std::env::var_os("CLAP_PATH") {
        paths.extend(std::env::split_paths(&extra).filter(|p| !p.as_os_str().is_empty()));
    }
    if std::env::var_os("ALKALI_CLAP_IGNORE_SYSTEM").is_none() {
        paths.push(PathBuf::from("/usr/lib/clap"));
        paths.push(PathBuf::from("/usr/local/lib/clap"));
    }
    paths
}

/// Find .clap bundles/shared objects in the search paths (no loading).
pub fn find_bundles() -> Vec<PathBuf> {
    let mut found = Vec::new();
    for dir in search_paths() {
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let is_clap = path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("clap"));
                if is_clap {
                    // On Linux a .clap may be a file or a bundle directory
                    // containing Contents/<arch>/lib<name>.so; resolve both.
                    if path.is_file() {
                        found.push(path);
                    } else if let Ok(inner) = std::fs::read_dir(path.join("Contents")) {
                        for arch in inner.flatten() {
                            if let Ok(libs) = std::fs::read_dir(arch.path()) {
                                for lib in libs.flatten() {
                                    let lib_path = lib.path();
                                    let is_lib = lib_path.is_file()
                                        && lib_path
                                            .extension()
                                            .and_then(|e| e.to_str())
                                            .is_some_and(|e| {
                                                matches!(
                                                    e.to_ascii_lowercase().as_str(),
                                                    "so" | "dylib" | "dll"
                                                )
                                            });
                                    if is_lib {
                                        found.push(lib_path);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    found.sort();
    // The same bundle reachable via several search paths (e.g.
    // CLAP_PATH overlapping ~/.clap, or via symlinks) is listed once.
    let mut seen = std::collections::HashSet::new();
    found.retain(|path| {
        let key = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
        seen.insert(key)
    });
    found
}

/// Load a bundle and list the plug-ins it contains. Loading executes
/// the plug-in's entry point, so only call on paths the user chose.
pub fn describe_bundle(path: &PathBuf) -> Result<Vec<PluginInfo>, String> {
    let entry = unsafe { PluginEntry::load(path) }.map_err(|e| e.to_string())?;
    let factory = entry.get_plugin_factory().ok_or("no plug-in factory")?;
    let mut infos = Vec::new();
    for descriptor in factory.plugin_descriptors().take(1_024) {
        infos.push(PluginInfo {
            path: path.clone(),
            id: descriptor
                .id()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
            name: descriptor
                .name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
            vendor: descriptor
                .vendor()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
        });
    }
    Ok(infos)
}

/// Thread-safe host handler. Carries the editor state shared with the
/// main-thread handler and (for editor instances) the editor loop, which
/// is where GUI resize/show/hide/closed requests and timer/fd
/// registrations are serviced; see [`editor::EditorShared`]. Non-editor
/// instances simply never have their requests serviced, which is fine:
/// they have no window, and a timer/fd registration is still accepted and
/// recorded rather than refused.
#[derive(Default)]
pub(crate) struct AlkaliHostShared {
    pub(crate) editor: std::sync::Arc<std::sync::Mutex<editor::EditorShared>>,
}

impl AlkaliHostShared {
    pub(crate) fn with_editor(
        editor: std::sync::Arc<std::sync::Mutex<editor::EditorShared>>,
    ) -> Self {
        Self { editor }
    }
}

impl<'a> SharedHandler<'a> for AlkaliHostShared {
    fn request_restart(&self) {}
    fn request_process(&self) {}
    fn request_callback(&self) {
        if let Ok(mut state) = self.editor.lock() {
            state.callback_requested = true;
        }
    }
}

impl clack_extensions::gui::HostGuiImpl for AlkaliHostShared {
    fn resize_hints_changed(&self) {
        if let Ok(mut state) = self.editor.lock() {
            state.resize_hints_changed = true;
        }
    }

    fn request_resize(
        &self,
        new_size: clack_extensions::gui::GuiSize,
    ) -> Result<(), clack_host::host::HostError> {
        // Acknowledged now, applied asynchronously by the editor loop on
        // the editor's own thread (the CLAP GUI extension allows this).
        match self.editor.lock() {
            Ok(mut state) => {
                state.resize_request = Some(new_size);
                Ok(())
            }
            Err(_) => Err(clack_host::host::HostError::Message(
                "editor state lock poisoned",
            )),
        }
    }

    fn request_show(&self) -> Result<(), clack_host::host::HostError> {
        match self.editor.lock() {
            Ok(mut state) => {
                state.show_requested = true;
                Ok(())
            }
            Err(_) => Err(clack_host::host::HostError::Message(
                "editor state lock poisoned",
            )),
        }
    }

    fn request_hide(&self) -> Result<(), clack_host::host::HostError> {
        match self.editor.lock() {
            Ok(mut state) => {
                state.hide_requested = true;
                Ok(())
            }
            Err(_) => Err(clack_host::host::HostError::Message(
                "editor state lock poisoned",
            )),
        }
    }

    fn closed(&self, was_destroyed: bool) {
        if let Ok(mut state) = self.editor.lock() {
            state.closed = Some(was_destroyed);
        }
    }
}

/// Main-thread host handler. The timer and posix-fd host extensions are
/// main-thread extensions in clack, so their registrations land here;
/// they are recorded in the same [`editor::EditorShared`] the editor
/// loop services.
pub(crate) struct AlkaliHostMainThread {
    editor: std::sync::Arc<std::sync::Mutex<editor::EditorShared>>,
}

impl AlkaliHostMainThread {
    pub(crate) fn from_shared(shared: &AlkaliHostShared) -> Self {
        Self {
            editor: std::sync::Arc::clone(&shared.editor),
        }
    }
}

impl MainThreadHandler<'_> for AlkaliHostMainThread {}

impl clack_extensions::timer::HostTimerImpl for AlkaliHostMainThread {
    fn register_timer(
        &self,
        period_ms: u32,
    ) -> Result<clack_extensions::timer::TimerId, clack_host::host::HostError> {
        match self.editor.lock() {
            Ok(mut state) => Ok(state.register_timer(period_ms, std::time::Instant::now())),
            Err(_) => Err(clack_host::host::HostError::Message(
                "editor state lock poisoned",
            )),
        }
    }

    fn unregister_timer(
        &self,
        timer_id: clack_extensions::timer::TimerId,
    ) -> Result<(), clack_host::host::HostError> {
        match self.editor.lock() {
            Ok(mut state) => {
                state.unregister_timer(timer_id);
                Ok(())
            }
            Err(_) => Err(clack_host::host::HostError::Message(
                "editor state lock poisoned",
            )),
        }
    }
}

/// The posix-fd extension only exists on Unix (clack-extensions does not
/// expose it on Windows, where plug-ins cannot register fds at all).
#[cfg(unix)]
impl clack_extensions::posix_fd::HostPosixFdImpl for AlkaliHostMainThread {
    fn register_fd(
        &self,
        fd: std::os::unix::io::RawFd,
        flags: clack_extensions::posix_fd::FdFlags,
    ) -> Result<(), clack_host::host::HostError> {
        match self.editor.lock() {
            Ok(mut state) => {
                state.register_fd(fd, flags);
                Ok(())
            }
            Err(_) => Err(clack_host::host::HostError::Message(
                "editor state lock poisoned",
            )),
        }
    }

    fn modify_fd(
        &self,
        fd: std::os::unix::io::RawFd,
        flags: clack_extensions::posix_fd::FdFlags,
    ) -> Result<(), clack_host::host::HostError> {
        match self.editor.lock() {
            Ok(mut state) => {
                state.modify_fd(fd, flags);
                Ok(())
            }
            Err(_) => Err(clack_host::host::HostError::Message(
                "editor state lock poisoned",
            )),
        }
    }

    fn unregister_fd(
        &self,
        fd: std::os::unix::io::RawFd,
    ) -> Result<(), clack_host::host::HostError> {
        match self.editor.lock() {
            Ok(mut state) => {
                state.unregister_fd(fd);
                Ok(())
            }
            Err(_) => Err(clack_host::host::HostError::Message(
                "editor state lock poisoned",
            )),
        }
    }
}

pub(crate) struct AlkaliHost;
impl HostHandlers for AlkaliHost {
    type Shared<'a> = AlkaliHostShared;
    type MainThread<'a> = AlkaliHostMainThread;
    type AudioProcessor<'a> = ();

    fn declare_extensions(builder: &mut HostExtensions<Self>, _shared: &Self::Shared<'_>) {
        builder
            .register::<clack_extensions::gui::HostGui>()
            .register::<clack_extensions::timer::HostTimer>();
        #[cfg(unix)]
        builder.register::<clack_extensions::posix_fd::HostPosixFd>();
    }
}

/// Process interleaved stereo audio through a CLAP effect plug-in,
/// offline, in 512-frame blocks. Returns processed interleaved audio.
pub fn process_stereo(
    path: &PathBuf,
    plugin_id: &str,
    samples: &[f32],
    sample_rate: u32,
) -> Result<Vec<f32>, String> {
    process_stereo_automated(path, plugin_id, samples, sample_rate, None)
}

/// As `process_stereo`, with parameter automation: `automation` is
/// (parameter id, points as (frame, value)); a ParamValueEvent is
/// sent at each block containing a point.
pub fn process_stereo_automated(
    path: &PathBuf,
    plugin_id: &str,
    samples: &[f32],
    sample_rate: u32,
    automation: Option<(u32, &[(usize, f64)])>,
) -> Result<Vec<f32>, String> {
    if sample_rate == 0 || sample_rate > 768_000 {
        return Err("sample rate out of range".to_string());
    }
    if plugin_id.is_empty() {
        return Err("plug-in id must not be empty".to_string());
    }
    // Sort/filter automation once: scanning every point per block is
    // quadratic on long renders, and non-finite values must not reach
    // the plug-in.
    let automation_points: Vec<(usize, f64)> = match automation {
        Some((_, points)) => {
            let mut pts: Vec<(usize, f64)> = points
                .iter()
                .copied()
                .filter(|(_, value)| value.is_finite())
                .collect();
            pts.sort_by_key(|(frame, _)| *frame);
            pts
        }
        None => Vec::new(),
    };
    let mut next_point = 0usize;
    let entry = unsafe { PluginEntry::load(path) }.map_err(|e| e.to_string())?;
    let factory = entry.get_plugin_factory().ok_or("no plug-in factory")?;
    let descriptor = factory
        .plugin_descriptors()
        .find(|d| d.id().is_some_and(|id| id.to_string_lossy() == plugin_id))
        .ok_or_else(|| format!("plug-in {plugin_id} not in bundle"))?;
    let host_info = HostInfo::new("Alkali", "Alkali", "", "0.1.0").map_err(|e| e.to_string())?;
    let mut instance = ClapPluginInstance::<AlkaliHost>::new(
        |_| AlkaliHostShared::default(),
        AlkaliHostMainThread::from_shared,
        &entry,
        descriptor.id().ok_or("plug-in has no id")?,
        &host_info,
    )
    .map_err(|e| e.to_string())?;

    const BLOCK: usize = 512;
    let config = PluginAudioConfiguration {
        sample_rate: sample_rate as f64,
        min_frames_count: 1,
        max_frames_count: BLOCK as u32,
    };
    let stopped = instance
        .activate(|_, _| (), config)
        .map_err(|e| e.to_string())?;
    let mut processor = stopped.start_processing().map_err(|e| e.to_string())?;

    let frames = samples.len() / 2;
    let mut out = vec![0.0f32; frames * 2];
    let mut input_ports = AudioPorts::with_capacity(2, 1);
    let mut output_ports = AudioPorts::with_capacity(2, 1);
    let mut output_events_buffer = EventBuffer::new();
    use clack_host::events::event_types::ParamValueEvent;
    use clack_host::utils::ClapId;

    let mut pos = 0;
    while pos < frames {
        let n = BLOCK.min(frames - pos);
        let mut in_l = vec![0.0f32; n];
        let mut in_r = vec![0.0f32; n];
        for i in 0..n {
            in_l[i] = samples[(pos + i) * 2];
            in_r[i] = samples[(pos + i) * 2 + 1];
        }
        let mut out_l = vec![0.0f32; n];
        let mut out_r = vec![0.0f32; n];
        {
            let param_events: Vec<ParamValueEvent> = match automation {
                Some((param_id, _)) => {
                    let mut events = Vec::new();
                    while next_point < automation_points.len()
                        && automation_points[next_point].0 < pos + n
                    {
                        let (frame, value) = automation_points[next_point];
                        if frame >= pos {
                            if let Some(id) = ClapId::from_raw(param_id) {
                                events.push(ParamValueEvent::new(
                                    (frame - pos) as u32,
                                    id,
                                    Pckn::match_all(),
                                    value,
                                ));
                            }
                        }
                        next_point += 1;
                    }
                    events
                }
                None => Vec::new(),
            };
            let input_events = InputEvents::from_buffer(&param_events);
            let mut output_events = OutputEvents::from_buffer(&mut output_events_buffer);
            let input_audio = input_ports.with_input_buffers([AudioPortBuffer {
                latency: 0,
                channels: AudioPortBufferType::f32_input_only(
                    [&mut in_l, &mut in_r]
                        .into_iter()
                        .map(InputChannel::variable),
                ),
            }]);
            let mut output_audio = output_ports.with_output_buffers([AudioPortBuffer {
                latency: 0,
                channels: AudioPortBufferType::f32_output_only(
                    [&mut out_l, &mut out_r]
                        .into_iter()
                        .map(|b| b.as_mut_slice()),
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
                .map_err(|e| e.to_string())?;
        }
        for i in 0..n {
            out[(pos + i) * 2] = if out_l[i].is_finite() { out_l[i] } else { 0.0 };
            out[(pos + i) * 2 + 1] = if out_r[i].is_finite() { out_r[i] } else { 0.0 };
        }
        pos += n;
    }

    let stopped = processor.stop_processing();
    instance.deactivate(stopped);
    Ok(out)
}

#[derive(Clone, Debug)]
pub struct ParamInfo {
    pub id: u32,
    pub name: String,
    pub min: f64,
    pub max: f64,
    pub default: f64,
}

/// Instantiate a plug-in and list its parameters (for automation UI).
pub fn list_params(path: &PathBuf, plugin_id: &str) -> Result<Vec<ParamInfo>, String> {
    if plugin_id.is_empty() {
        return Err("plug-in id must not be empty".to_string());
    }
    use clack_extensions::params::{ParamInfoBuffer, PluginParams};
    let entry = unsafe { PluginEntry::load(path) }.map_err(|e| e.to_string())?;
    let factory = entry.get_plugin_factory().ok_or("no plug-in factory")?;
    let descriptor = factory
        .plugin_descriptors()
        .find(|d| d.id().is_some_and(|id| id.to_string_lossy() == plugin_id))
        .ok_or("plug-in not in bundle")?;
    let host_info = HostInfo::new("Alkali", "Alkali", "", "0.1.0").map_err(|e| e.to_string())?;
    let mut instance = ClapPluginInstance::<AlkaliHost>::new(
        |_| AlkaliHostShared::default(),
        AlkaliHostMainThread::from_shared,
        &entry,
        descriptor.id().ok_or("no id")?,
        &host_info,
    )
    .map_err(|e| e.to_string())?;
    let handle = instance.plugin_handle();
    let Some(params) = handle.get_extension::<PluginParams>() else {
        return Ok(Vec::new());
    };
    // A corrupt/malicious plug-in reporting u32::MAX parameters must
    // not hang the chooser.
    let count = params.count(&handle).min(100_000);
    let mut out = Vec::new();
    for i in 0..count {
        let mut buffer = ParamInfoBuffer::new();
        if let Some(info) = params.get_info(&handle, i, &mut buffer) {
            let finite = |v: f64| if v.is_finite() { v } else { 0.0 };
            out.push(ParamInfo {
                id: info.id.get(),
                name: String::from_utf8_lossy(info.name).into_owned(),
                min: finite(info.min_value),
                max: finite(info.max_value),
                default: finite(info.default_value),
            });
        }
    }
    Ok(out)
}

/// Discover VST3 plug-ins via vst3-host (MIT).
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
pub fn scan_vst3() -> Vec<String> {
    let mut host = match vst3_host::Vst3Host::new() {
        Ok(h) => h,
        Err(_) => return Vec::new(),
    };
    match host.discover_plugins() {
        Ok(infos) => infos
            .iter()
            .map(|i| format!("{} ({})", i.name, i.path.display()))
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// Discover VST3 plug-ins (unsupported on this platform).
#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
pub fn scan_vst3() -> Vec<String> {
    Vec::new()
}

/// Process interleaved stereo through a VST3 effect, offline.
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
pub fn process_vst3_stereo(
    path: &PathBuf,
    samples: &[f32],
    sample_rate: u32,
) -> Result<Vec<f32>, String> {
    if sample_rate == 0 || sample_rate > 768_000 {
        return Err("sample rate out of range".to_string());
    }
    let mut host = vst3_host::Vst3Host::builder()
        .sample_rate(sample_rate as f64)
        .block_size(512)
        .build()
        .map_err(|e| e.to_string())?;
    let mut plugin = host.load_plugin(path).map_err(|e| e.to_string())?;
    let frames = samples.len() / 2;
    let mut out = vec![0.0f32; frames * 2];
    let mut pos = 0;
    while pos < frames {
        let n = 512.min(frames - pos);
        let mut buffers = vst3_host::AudioBuffers::new(2, 2, n, sample_rate as f64);
        for i in 0..n {
            if let Some(channel) = buffers.inputs.first_mut() {
                if let Some(slot) = channel.get_mut(i) {
                    *slot = samples[(pos + i) * 2];
                }
            }
            if let Some(channel) = buffers.inputs.get_mut(1) {
                if let Some(slot) = channel.get_mut(i) {
                    *slot = samples[(pos + i) * 2 + 1];
                }
            }
        }
        plugin
            .process_audio(&mut buffers)
            .map_err(|e| e.to_string())?;
        for i in 0..n {
            let l = buffers
                .outputs
                .first()
                .and_then(|c| c.get(i))
                .copied()
                .unwrap_or(0.0);
            let r = buffers
                .outputs
                .get(1)
                .or_else(|| buffers.outputs.first())
                .and_then(|c| c.get(i))
                .copied()
                .unwrap_or(0.0);
            out[(pos + i) * 2] = if l.is_finite() { l } else { 0.0 };
            out[(pos + i) * 2 + 1] = if r.is_finite() { r } else { 0.0 };
        }
        pos += n;
    }
    Ok(out)
}

/// Process VST3 (unsupported on this platform).
#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
pub fn process_vst3_stereo(
    _path: &PathBuf,
    _samples: &[f32],
    _sample_rate: u32,
) -> Result<Vec<f32>, String> {
    Err("VST3 hosting is not supported on this platform".into())
}

/// One scheduled instrument note event: `(sample, is_note_on, pitch, velocity)`.
pub type ScheduledNoteEvent = (usize, bool, u8, u8);

/// Channel-aware scheduled event:
/// `(sample, is_note_on, pitch, velocity, channel)`. For note-offs
/// `velocity` is the release (off) velocity.
pub type ScheduledChannelNoteEvent = (usize, bool, u8, u8, u8);

/// Convert `(start_beat, length_beats, pitch, velocity)` notes to sample-timed
/// note on/off events at `bpm`/`sample_rate`, clipped to `total_frames`.
/// Pure and hardware-free so scheduling is unit-testable. Note-offs sort
/// before note-ons at the same sample (clean retrigger of the same pitch).
/// Zero-velocity notes and notes starting at/after the end are dropped;
/// pitches/velocities are clamped to 127.
pub fn schedule_note_events(
    notes: &[(f64, f64, u8, u8)],
    bpm: f64,
    sample_rate: u32,
    total_frames: usize,
) -> Vec<ScheduledNoteEvent> {
    let with_channel: Vec<(f64, f64, u8, u8, u8, u8)> = notes
        .iter()
        .map(|&(start, length, pitch, velocity)| (start, length, pitch, velocity, 0, 0))
        .collect();
    schedule_channel_note_events(&with_channel, bpm, sample_rate, total_frames)
        .into_iter()
        .map(|(sample, on, pitch, velocity, _channel)| (sample, on, pitch, velocity))
        .collect()
}

/// As [`schedule_note_events`], with per-note channel (0..=15) and
/// note-off velocity: notes are
/// `(start_beat, length_beats, pitch, velocity, channel, off_velocity)`.
pub fn schedule_channel_note_events(
    notes: &[(f64, f64, u8, u8, u8, u8)],
    bpm: f64,
    sample_rate: u32,
    total_frames: usize,
) -> Vec<ScheduledChannelNoteEvent> {
    if bpm <= 0.0 || !bpm.is_finite() || sample_rate == 0 || total_frames == 0 {
        return Vec::new();
    }
    let frames_per_beat = 60.0 / bpm * sample_rate as f64;
    let mut events = Vec::with_capacity(notes.len().min(262_144) * 2);
    for &(start, length, pitch, velocity, channel, off_velocity) in notes.iter().take(262_144) {
        if velocity == 0 || !start.is_finite() || !length.is_finite() || length <= 0.0 {
            continue;
        }
        let on = (start.max(0.0) * frames_per_beat).round() as usize;
        if on >= total_frames {
            continue;
        }
        let off = (((start.max(0.0) + length) * frames_per_beat).round() as usize)
            .clamp(on + 1, total_frames);
        let channel = channel.min(15);
        events.push((on, true, pitch.min(127), velocity.min(127), channel));
        events.push((off, false, pitch.min(127), off_velocity.min(127), channel));
    }
    // Off (false) before on (true) at equal samples.
    events.sort_by_key(|&(sample, on, pitch, _, channel)| (sample, on, pitch, channel));
    events
}

/// Whether a VST3 bundle's main class is an instrument (category contains
/// "Instrument", or it accepts MIDI with no audio input bus). Returns
/// `false` for unreadable/missing bundles.
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
pub fn is_vst3_instrument(path: &std::path::Path) -> bool {
    match vst3_host::get_detailed_plugin_info(path) {
        Ok(info) => {
            info.info.category.to_lowercase().contains("instrument")
                || (info.info.has_midi_input && info.info.audio_inputs == 0)
        }
        Err(_) => false,
    }
}

/// Classes exported by a VST3 bundle as `(name, category)` pairs, e.g.
/// `("Synth", "Audio Module Class")`. Empty for unreadable bundles.
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
pub fn vst3_classes(path: &std::path::Path) -> Vec<(String, String)> {
    match vst3_host::get_detailed_plugin_info(path) {
        Ok(info) => info
            .classes
            .into_iter()
            .map(|c| (c.name, c.category))
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// Render a VST3 instrument offline: schedule `notes`
/// (`(start_beat, length_beats, pitch, velocity)`, channel 1) with
/// sample-accurate offsets inside 512-frame blocks and return interleaved
/// stereo f32 of `total_beats` at `bpm`. A release tail is not added;
/// extend `total_beats` if the patch rings out.
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
pub fn render_vst3_instrument(
    path: &std::path::Path,
    notes: &[(f64, f64, u8, u8)],
    bpm: f64,
    sample_rate: u32,
    total_beats: f64,
) -> Result<Vec<f32>, String> {
    let with_channel: Vec<(f64, f64, u8, u8, u8, u8)> = notes
        .iter()
        .map(|&(start, length, pitch, velocity)| (start, length, pitch, velocity, 0, 0))
        .collect();
    render_vst3_instrument_channel(path, &with_channel, bpm, sample_rate, total_beats)
}

/// As [`render_vst3_instrument`], with per-note channel (0..=15) and
/// note-off velocity: notes are
/// `(start_beat, length_beats, pitch, velocity, channel, off_velocity)`.
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
pub fn render_vst3_instrument_channel(
    path: &std::path::Path,
    notes: &[(f64, f64, u8, u8, u8, u8)],
    bpm: f64,
    sample_rate: u32,
    total_beats: f64,
) -> Result<Vec<f32>, String> {
    if bpm <= 0.0
        || !bpm.is_finite()
        || sample_rate == 0
        || total_beats <= 0.0
        || !total_beats.is_finite()
    {
        return Err("invalid bpm, sample rate or length".into());
    }
    if sample_rate > 768_000 || bpm > 1_000.0 {
        return Err("invalid bpm, sample rate or length".into());
    }
    let total_frames_f = (total_beats * 60.0 / bpm * sample_rate as f64).round();
    if !total_frames_f.is_finite() || total_frames_f > (1 << 26) as f64 {
        return Err("render length too large".into());
    }
    let total_frames = total_frames_f as usize;
    let events = schedule_channel_note_events(notes, bpm, sample_rate, total_frames);
    let mut host = vst3_host::Vst3Host::builder()
        .sample_rate(sample_rate as f64)
        .block_size(512)
        .build()
        .map_err(|e| e.to_string())?;
    let mut plugin = host.load_plugin(path).map_err(|e| e.to_string())?;
    let _ = plugin.set_tempo(bpm);
    let _ = plugin.set_playing(true);
    plugin.start_processing().map_err(|e| e.to_string())?;
    let mut out = vec![0.0f32; total_frames * 2];
    let mut next = 0usize;
    let mut pos = 0usize;
    while pos < total_frames {
        let n = 512.min(total_frames - pos);
        while next < events.len() && events[next].0 < pos + n {
            let (sample, on, pitch, velocity, channel) = events[next];
            let offset = sample.saturating_sub(pos) as i32;
            let channel = vst3_host::MidiChannel::from_index(channel.min(15))
                .unwrap_or(vst3_host::MidiChannel::Ch1);
            let event = if on {
                vst3_host::MidiEvent::NoteOn {
                    channel,
                    note: pitch,
                    velocity,
                }
            } else {
                vst3_host::MidiEvent::NoteOff {
                    channel,
                    note: pitch,
                    velocity,
                }
            };
            plugin
                .send_midi_event_at(event, offset)
                .map_err(|e| e.to_string())?;
            next += 1;
        }
        // Instruments may have no audio input; still offer silent stereo in.
        let mut buffers = vst3_host::AudioBuffers::new(2, 2, n, sample_rate as f64);
        plugin
            .process_audio(&mut buffers)
            .map_err(|e| e.to_string())?;
        for i in 0..n {
            let l = buffers
                .outputs
                .first()
                .and_then(|c| c.get(i))
                .copied()
                .unwrap_or(0.0);
            let r = buffers
                .outputs
                .get(1)
                .or_else(|| buffers.outputs.first())
                .and_then(|c| c.get(i))
                .copied()
                .unwrap_or(0.0);
            out[(pos + i) * 2] = if l.is_finite() { l } else { 0.0 };
            out[(pos + i) * 2 + 1] = if r.is_finite() { r } else { 0.0 };
        }
        pos += n;
    }
    let _ = plugin.stop_processing();
    Ok(out)
}

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
pub fn is_vst3_instrument(_path: &std::path::Path) -> bool {
    false
}

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
pub fn vst3_classes(_path: &std::path::Path) -> Vec<(String, String)> {
    Vec::new()
}

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
pub fn render_vst3_instrument(
    _path: &std::path::Path,
    _notes: &[(f64, f64, u8, u8)],
    _bpm: f64,
    _sample_rate: u32,
    _total_beats: f64,
) -> Result<Vec<f32>, String> {
    Err("VST3 hosting is not supported on this platform".into())
}

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
pub fn render_vst3_instrument_channel(
    _path: &std::path::Path,
    _notes: &[(f64, f64, u8, u8, u8, u8)],
    _bpm: f64,
    _sample_rate: u32,
    _total_beats: f64,
) -> Result<Vec<f32>, String> {
    Err("VST3 hosting is not supported on this platform".into())
}

/// Plug-in latency in samples (for delay compensation).
pub fn plugin_latency(path: &PathBuf, plugin_id: &str) -> u32 {
    use clack_extensions::latency::PluginLatency;
    let Ok(entry) = (unsafe { PluginEntry::load(path) }) else {
        return 0;
    };
    let Some(factory) = entry.get_plugin_factory() else {
        return 0;
    };
    let Some(descriptor) = factory
        .plugin_descriptors()
        .find(|d| d.id().is_some_and(|id| id.to_string_lossy() == plugin_id))
    else {
        return 0;
    };
    let Ok(host_info) = HostInfo::new("Alkali", "Alkali", "", "0.1.0") else {
        return 0;
    };
    let Some(id) = descriptor.id() else { return 0 };
    let Ok(mut instance) = ClapPluginInstance::<AlkaliHost>::new(
        |_| AlkaliHostShared::default(),
        AlkaliHostMainThread::from_shared,
        &entry,
        id,
        &host_info,
    ) else {
        return 0;
    };
    let handle = instance.plugin_handle();
    handle
        .get_extension::<PluginLatency>()
        .map(|l| l.get(&handle))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_paths_include_home() {
        assert!(search_paths().iter().any(|p| p.ends_with(".clap")));
    }
}
