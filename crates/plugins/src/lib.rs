//! CLAP plug-in discovery and hosting via clack-host (MIT/Apache-2.0).

use clack_host::prelude::PluginInstance as ClapPluginInstance;
use clack_host::prelude::*;
use std::path::PathBuf;

pub mod instance;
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
                let is_clap = path.extension().is_some_and(|e| e == "clap");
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
    found
}

/// Load a bundle and list the plug-ins it contains. Loading executes
/// the plug-in's entry point, so only call on paths the user chose.
pub fn describe_bundle(path: &PathBuf) -> Result<Vec<PluginInfo>, String> {
    let entry = unsafe { PluginEntry::load(path) }.map_err(|e| e.to_string())?;
    let factory = entry.get_plugin_factory().ok_or("no plug-in factory")?;
    let mut infos = Vec::new();
    for descriptor in factory.plugin_descriptors() {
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

pub(crate) struct AlkaliHostShared;
impl<'a> SharedHandler<'a> for AlkaliHostShared {
    fn request_restart(&self) {}
    fn request_process(&self) {}
    fn request_callback(&self) {}
}

pub(crate) struct AlkaliHost;
impl HostHandlers for AlkaliHost {
    type Shared<'a> = AlkaliHostShared;
    type MainThread<'a> = ();
    type AudioProcessor<'a> = ();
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
    let entry = unsafe { PluginEntry::load(path) }.map_err(|e| e.to_string())?;
    let factory = entry.get_plugin_factory().ok_or("no plug-in factory")?;
    let descriptor = factory
        .plugin_descriptors()
        .find(|d| d.id().is_some_and(|id| id.to_string_lossy() == plugin_id))
        .ok_or_else(|| format!("plug-in {plugin_id} not in bundle"))?;
    let host_info = HostInfo::new("Alkali", "Alkali", "", "0.1.0").map_err(|e| e.to_string())?;
    let mut instance = ClapPluginInstance::<AlkaliHost>::new(
        |_| AlkaliHostShared,
        |_| (),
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
                Some((param_id, points)) => points
                    .iter()
                    .filter(|(frame, _)| *frame >= pos && *frame < pos + n)
                    .filter_map(|(frame, value)| {
                        ClapId::from_raw(param_id).map(|id| {
                            ParamValueEvent::new(
                                (frame - pos) as u32,
                                id,
                                Pckn::match_all(),
                                *value,
                            )
                        })
                    })
                    .collect(),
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
            out[(pos + i) * 2] = out_l[i];
            out[(pos + i) * 2 + 1] = out_r[i];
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
    use clack_extensions::params::{ParamInfoBuffer, PluginParams};
    let entry = unsafe { PluginEntry::load(path) }.map_err(|e| e.to_string())?;
    let factory = entry.get_plugin_factory().ok_or("no plug-in factory")?;
    let descriptor = factory
        .plugin_descriptors()
        .find(|d| d.id().is_some_and(|id| id.to_string_lossy() == plugin_id))
        .ok_or("plug-in not in bundle")?;
    let host_info = HostInfo::new("Alkali", "Alkali", "", "0.1.0").map_err(|e| e.to_string())?;
    let mut instance = ClapPluginInstance::<AlkaliHost>::new(
        |_| AlkaliHostShared,
        |_| (),
        &entry,
        descriptor.id().ok_or("no id")?,
        &host_info,
    )
    .map_err(|e| e.to_string())?;
    let handle = instance.plugin_handle();
    let Some(params) = handle.get_extension::<PluginParams>() else {
        return Ok(Vec::new());
    };
    let count = params.count(&handle);
    let mut out = Vec::new();
    for i in 0..count {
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
            buffers.inputs[0][i] = samples[(pos + i) * 2];
            buffers.inputs[1][i] = samples[(pos + i) * 2 + 1];
        }
        plugin
            .process_audio(&mut buffers)
            .map_err(|e| e.to_string())?;
        for i in 0..n {
            out[(pos + i) * 2] = buffers.outputs[0][i];
            out[(pos + i) * 2 + 1] = buffers.outputs[1][i];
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
    if bpm <= 0.0 || !bpm.is_finite() || sample_rate == 0 || total_frames == 0 {
        return Vec::new();
    }
    let frames_per_beat = 60.0 / bpm * sample_rate as f64;
    let mut events = Vec::with_capacity(notes.len() * 2);
    for &(start, length, pitch, velocity) in notes {
        if velocity == 0 || !start.is_finite() || !length.is_finite() || length <= 0.0 {
            continue;
        }
        let on = (start.max(0.0) * frames_per_beat).round() as usize;
        if on >= total_frames {
            continue;
        }
        let off = (((start.max(0.0) + length) * frames_per_beat).round() as usize)
            .clamp(on + 1, total_frames);
        events.push((on, true, pitch.min(127), velocity.min(127)));
        events.push((off, false, pitch.min(127), 0));
    }
    // Off (false) before on (true) at equal samples.
    events.sort_by_key(|&(sample, on, pitch, _)| (sample, on, pitch));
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
    if bpm <= 0.0
        || !bpm.is_finite()
        || sample_rate == 0
        || total_beats <= 0.0
        || !total_beats.is_finite()
    {
        return Err("invalid bpm, sample rate or length".into());
    }
    let total_frames = (total_beats * 60.0 / bpm * sample_rate as f64).round() as usize;
    let events = schedule_note_events(notes, bpm, sample_rate, total_frames);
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
            let (sample, on, pitch, velocity) = events[next];
            let offset = sample.saturating_sub(pos) as i32;
            let event = if on {
                vst3_host::MidiEvent::NoteOn {
                    channel: vst3_host::MidiChannel::Ch1,
                    note: pitch,
                    velocity,
                }
            } else {
                vst3_host::MidiEvent::NoteOff {
                    channel: vst3_host::MidiChannel::Ch1,
                    note: pitch,
                    velocity: 0,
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
            out[(pos + i) * 2] = buffers.outputs.first().map_or(0.0, |c| c[i]);
            out[(pos + i) * 2 + 1] = buffers
                .outputs
                .get(1)
                .or_else(|| buffers.outputs.first())
                .map_or(0.0, |c| c[i]);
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
    let Ok(mut instance) =
        ClapPluginInstance::<AlkaliHost>::new(|_| AlkaliHostShared, |_| (), &entry, id, &host_info)
    else {
        return 0;
    };
    let handle = instance.plugin_handle();
    handle
        .get_extension::<PluginLatency>()
        .map(|l| l.get(&handle))
        .unwrap_or(0)
}

/// Open a plug-in's native editor in its own X11 window (Linux).
/// Returns a status string; the window lives on a background thread
/// pumping X events. Floating (non-embedded) CLAP GUI where supported,
/// otherwise embedded into our X11 window.
pub fn open_editor(path: &PathBuf, plugin_id: &str) -> Result<String, String> {
    use clack_extensions::gui::{GuiApiType, GuiConfiguration, PluginGui, Window};
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::*;
    use x11rb::wrapper::ConnectionExt as _;

    let entry = unsafe { PluginEntry::load(path) }.map_err(|e| e.to_string())?;
    let factory = entry.get_plugin_factory().ok_or("no factory")?;
    let descriptor = factory
        .plugin_descriptors()
        .find(|d| d.id().is_some_and(|id| id.to_string_lossy() == plugin_id))
        .ok_or("plug-in not in bundle")?;
    let host_info = HostInfo::new("Alkali", "Alkali", "", "0.1.0").map_err(|e| e.to_string())?;
    let mut instance = ClapPluginInstance::<AlkaliHost>::new(
        |_| AlkaliHostShared,
        |_| (),
        &entry,
        descriptor.id().ok_or("no id")?,
        &host_info,
    )
    .map_err(|e| e.to_string())?;
    let handle = instance.plugin_handle();
    let gui = handle
        .get_extension::<PluginGui>()
        .ok_or("plug-in has no GUI extension (use generic editor)")?;
    let config = GuiConfiguration {
        api_type: GuiApiType::X11,
        is_floating: false,
    };
    if !gui.is_api_supported(&handle, config) {
        return Err("plug-in GUI does not support X11 embedding".into());
    }
    gui.create(&handle, config).map_err(|e| format!("{e:?}"))?;
    let (conn, screen_num) = x11rb::connect(None).map_err(|e| e.to_string())?;
    let screen = &conn.setup().roots[screen_num];
    let win = conn.generate_id().map_err(|e| e.to_string())?;
    conn.create_window(
        x11rb::COPY_DEPTH_FROM_PARENT,
        win,
        screen.root,
        100,
        100,
        640,
        480,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &CreateWindowAux::new()
            .background_pixel(screen.black_pixel)
            .event_mask(EventMask::EXPOSURE | EventMask::STRUCTURE_NOTIFY),
    )
    .map_err(|e| e.to_string())?
    .check()
    .map_err(|e| e.to_string())?;
    conn.change_property8(
        PropMode::REPLACE,
        win,
        AtomEnum::WM_NAME,
        AtomEnum::STRING,
        b"Alkali plug-in editor",
    )
    .map_err(|e| e.to_string())?;
    conn.map_window(win).map_err(|e| e.to_string())?;
    conn.flush().map_err(|e| e.to_string())?;
    let window = Window::from_generic_ptr(GuiApiType::X11, win as usize as *mut std::ffi::c_void);
    unsafe { gui.set_parent(&handle, window) }.map_err(|e| format!("{e:?}"))?;
    gui.show(&handle).map_err(|e| format!("{e:?}"))?;
    // Keep instance + connection alive on a thread pumping events.
    // Instance must outlive the editor window; leak it for the session
    // (closing Alkali reclaims it). Connection pumped on a thread.
    std::mem::forget(instance);
    std::thread::spawn(move || loop {
        match conn.wait_for_event() {
            Ok(x11rb::protocol::Event::DestroyNotify(_)) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    });
    Ok("editor window opened".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_paths_include_home() {
        assert!(search_paths().iter().any(|p| p.ends_with(".clap")));
    }
}
