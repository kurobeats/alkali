//! Alkali CLI. For now: `alkali demo [out.wav]` renders a short
//! painted arrangement from generated loop-tagged loops (drums / bass /
//! chords, all synthesised here — no bundled content), proving the
//! M1 path end to end: paint model -> WSOLA conform -> mix -> WAV.
//! Loops are generated at 120 BPM in A minor and stretched/shifted
//! to the requested project tempo and key, loop-painting style.

use alkali_audiofile::{write_wav, LoopChunk, Wav};
use alkali_core::{LoopMeta, TrackType};
use alkali_stretch::{pitch_shift, time_stretch};

mod gui;
mod mcp;

pub(crate) const SR: u32 = 44_100;
const BPM: f64 = 120.0;
const LOOP_BEATS: f64 = 8.0; // two bars of 4/4

fn loop_frames() -> usize {
    (LOOP_BEATS * 60.0 / BPM * SR as f64) as usize
}

fn meta(root: Option<u8>) -> LoopChunk {
    LoopChunk::new(LoopMeta {
        track_type: TrackType::Loop,
        root_note: root,
        beats: LOOP_BEATS,
        meter_num: 4,
        meter_den: 4,
        tempo: BPM,
    })
}

/// Deterministic noise so renders are reproducible.
struct Noise(u32);
impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

fn add(buf: &mut [f32], start: usize, sample: f32) {
    if start * 2 + 1 < buf.len() {
        buf[start * 2] += sample;
        buf[start * 2 + 1] += sample;
    }
}

pub(crate) fn drums() -> Wav {
    let frames = loop_frames();
    let mut s = vec![0.0f32; frames * 2];
    let beat = SR as f64 * 60.0 / BPM;
    let mut noise = Noise(0x1234_5678);
    for step in 0..32 {
        // 16th notes over two bars
        let at = (step as f64 * beat / 4.0) as usize;
        if step % 4 == 0 {
            // kick: pitch-dropping sine
            for i in 0..(SR as usize / 4) {
                let t = i as f64 / SR as f64;
                let f = 120.0 * (-t * 30.0).exp() + 45.0;
                add(
                    &mut s,
                    at + i,
                    (2.0 * std::f64::consts::PI * f * t).sin() as f32
                        * (-t * 18.0).exp() as f32
                        * 0.9,
                );
            }
        }
        if step % 8 == 4 {
            // snare: noise burst
            for i in 0..(SR as usize / 8) {
                let t = i as f64 / SR as f64;
                add(
                    &mut s,
                    at + i,
                    noise.next() * (-t * 35.0).exp() as f32 * 0.45,
                );
            }
        }
        // hats on off-8ths, quieter 16ths between
        let gain = if step % 2 == 1 { 0.16 } else { 0.05 };
        for i in 0..(SR as usize / 20) {
            let t = i as f64 / SR as f64;
            add(
                &mut s,
                at + i,
                noise.next() * (-t * 160.0).exp() as f32 * gain,
            );
        }
    }
    Wav {
        sample_rate: SR,
        channels: 2,
        samples: s,
        loop_meta: Some(meta(None)),
    }
}

fn note_hz(midi: u8) -> f64 {
    440.0 * 2f64.powf((midi as f64 - 69.0) / 12.0)
}

pub(crate) fn bass() -> Wav {
    let frames = loop_frames();
    let mut s = vec![0.0f32; frames * 2];
    let beat = SR as f64 * 60.0 / BPM;
    // A minor eighth-note line, root A (MIDI 45)
    let line = [
        45u8, 45, 48, 45, 43, 43, 45, 47, 45, 45, 48, 45, 50, 48, 47, 45,
    ];
    for (step, &note) in line.iter().enumerate() {
        let at = (step as f64 * beat / 2.0) as usize;
        let len = (beat / 2.0) as usize;
        for i in 0..len {
            let t = i as f64 / SR as f64;
            let env = (-t * 6.0).exp() as f32;
            let v = (2.0 * std::f64::consts::PI * note_hz(note) * t).sin() as f32 * 0.55
                + (4.0 * std::f64::consts::PI * note_hz(note) * t).sin() as f32 * 0.15;
            add(&mut s, at + i, v * env);
        }
    }
    Wav {
        sample_rate: SR,
        channels: 2,
        samples: s,
        loop_meta: Some(meta(Some(45))),
    }
}

pub(crate) fn chords() -> Wav {
    let frames = loop_frames();
    let mut s = vec![0.0f32; frames * 2];
    let beat = SR as f64 * 60.0 / BPM;
    // Am - F - C - G, one chord per two beats
    let prog: [[u8; 3]; 4] = [[57, 60, 64], [53, 57, 60], [48, 52, 55], [55, 59, 62]];
    for (bar, chord) in prog.iter().enumerate() {
        let at = (bar as f64 * beat * 2.0) as usize;
        let len = (beat * 2.0) as usize;
        for i in 0..len {
            let t = i as f64 / SR as f64;
            let env = ((i as f64 / len as f64) * std::f64::consts::PI).sin() as f32;
            let mut v = 0.0f32;
            for &note in chord {
                v += (2.0 * std::f64::consts::PI * note_hz(note) * t).sin() as f32 * 0.11;
            }
            add(&mut s, at + i, v * env);
        }
    }
    Wav {
        sample_rate: SR,
        channels: 2,
        samples: s,
        loop_meta: Some(meta(Some(57))),
    }
}

/// Paint `track`'s loop over [from_beat, to_beat) into the mix.
pub(crate) fn paint_into(
    mix: &mut [f32],
    track: &Wav,
    from_beat: f64,
    to_beat: f64,
    gain: f32,
    bpm: f64,
) {
    paint_event_into(
        mix, track, from_beat, to_beat, 0.0, 0.0, 0.0, "smooth", gain, bpm,
    );
}

pub(crate) fn fade_gain(t: f32, curve: &str) -> f32 {
    let t = t.clamp(0.0, 1.0);
    match curve {
        "linear" => t,
        // Fast fade rises quickly then settles; slow fade creeps in.
        "fast" => 1.0 - (1.0 - t) * (1.0 - t),
        "slow" => t * t,
        "sharp" => t * t * t,
        "hold" => {
            if t >= 1.0 {
                1.0
            } else {
                0.0
            }
        }
        _ => (t * std::f32::consts::FRAC_PI_2).sin(),
    }
}

/// Paint one event with source offset and fade times (beats).
/// Edges without an explicit fade get the legacy 0.05-beat quick fade.
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_event_into(
    mix: &mut [f32],
    track: &Wav,
    from_beat: f64,
    to_beat: f64,
    source_start_beat: f64,
    fade_in_beats: f64,
    fade_out_beats: f64,
    fade_curve: &str,
    gain: f32,
    bpm: f64,
) {
    let quick = (SR as f64 * 60.0 / bpm * 0.05) as usize;
    paint_event_into_qf(
        mix,
        track,
        from_beat,
        to_beat,
        source_start_beat,
        fade_in_beats,
        fade_out_beats,
        fade_curve,
        gain,
        bpm,
        quick,
    );
}

/// As [`paint_event_into`], with the quick-fade edge length in frames
/// (Preferences > Audio > Quick fade; 0 = no quick fade at all).
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_event_into_qf(
    mix: &mut [f32],
    track: &Wav,
    from_beat: f64,
    to_beat: f64,
    source_start_beat: f64,
    fade_in_beats: f64,
    fade_out_beats: f64,
    fade_curve: &str,
    gain: f32,
    bpm: f64,
    quick_fade_frames: usize,
) {
    let frames_per_beat = SR as f64 * 60.0 / bpm;
    let start = (from_beat * frames_per_beat) as usize;
    let end = (to_beat * frames_per_beat) as usize;
    let track_frames = track.samples.len() / 2;
    if track_frames == 0 {
        return;
    }
    let offset = (source_start_beat * frames_per_beat) as usize;
    let fade_in = if fade_in_beats > 0.0 {
        (fade_in_beats * frames_per_beat) as usize
    } else {
        quick_fade_frames
    };
    let fade_out = if fade_out_beats > 0.0 {
        (fade_out_beats * frames_per_beat) as usize
    } else {
        quick_fade_frames
    };
    for f in start..end.min(mix.len() / 2) {
        let src = (offset + (f - start)) % track_frames;
        let mut g = gain;
        if fade_in > 0 && f - start < fade_in {
            g *= fade_gain((f - start) as f32 / fade_in as f32, fade_curve);
        }
        if fade_out > 0 && end - f < fade_out {
            g *= fade_gain((end - f) as f32 / fade_out as f32, fade_curve);
        }
        mix[f * 2] += track.samples[src * 2] * g;
        mix[f * 2 + 1] += track.samples[src * 2 + 1] * g;
    }
}

pub(crate) fn conform(track: &Wav, bpm: f64, semitones: f64) -> Wav {
    // Loop behaviour: loops follow project tempo (WSOLA) and key
    // (pitch-shift); drums have no root note so they only stretch.
    if matches!(
        track.loop_meta.as_ref().map(|a| a.meta.track_type),
        Some(TrackType::OneShot)
    ) {
        let ch = track.channels.max(1) as usize;
        let samples = if ch == 2 {
            track.samples.clone()
        } else if ch == 1 {
            track.samples.iter().flat_map(|&s| [s, s]).collect()
        } else {
            track
                .samples
                .chunks(ch)
                .flat_map(|f| [f[0], f[1]])
                .collect()
        };
        return Wav {
            sample_rate: track.sample_rate,
            channels: 2,
            samples,
            loop_meta: track.loop_meta,
        };
    }
    let orig_tempo = track
        .loop_meta
        .as_ref()
        .map(|a| a.meta.tempo)
        .unwrap_or(BPM);
    let ch = track.channels.max(1) as usize;
    let shift = if track
        .loop_meta
        .as_ref()
        .and_then(|a| a.meta.root_note)
        .is_some()
    {
        semitones
    } else {
        0.0
    };
    // High-quality backend first (timestretch-rs), WSOLA fallback.
    let shifted = alkali_stretch::conform_hq(
        &track.samples,
        ch,
        track.sample_rate,
        orig_tempo,
        bpm,
        shift,
    )
    .unwrap_or_else(|| {
        let stretched = time_stretch(&track.samples, ch, orig_tempo / bpm);
        if shift != 0.0 {
            pitch_shift(&stretched, ch, shift)
        } else {
            stretched
        }
    });
    // Normalise to stereo for the mixer.
    let samples = if ch == 2 {
        shifted
    } else if ch == 1 {
        shifted.iter().flat_map(|&s| [s, s]).collect()
    } else {
        shifted.chunks(ch).flat_map(|f| [f[0], f[1]]).collect()
    };
    Wav {
        sample_rate: track.sample_rate,
        channels: 2,
        samples,
        loop_meta: track.loop_meta,
    }
}

pub(crate) fn demo(out: &str, bpm: f64, semitones: f64) -> Result<String, String> {
    if !bpm.is_finite() || !(1.0..=1000.0).contains(&bpm) {
        return Err(format!("invalid bpm: {bpm}"));
    }
    if !semitones.is_finite() || semitones.abs() > 48.0 {
        return Err(format!("invalid key shift: {semitones}"));
    }
    let total_beats = 32.0;
    let frames = (total_beats * 60.0 / bpm * SR as f64) as usize;
    let mut mix = vec![0.0f32; frames * 2];
    let (d, b, c) = (
        conform(&drums(), bpm, semitones),
        conform(&bass(), bpm, semitones),
        conform(&chords(), bpm, semitones),
    );
    paint_into(&mut mix, &c, 0.0, 32.0, 0.9, bpm);
    paint_into(&mut mix, &d, 8.0, 32.0, 0.9, bpm);
    paint_into(&mut mix, &b, 16.0, 32.0, 0.9, bpm);
    // gentle limiter: tanh keeps peaks sane without pumping
    for s in &mut mix {
        *s = s.tanh() * 0.95;
    }
    let wav = Wav {
        sample_rate: SR,
        channels: 2,
        samples: mix,
        loop_meta: None,
    };
    std::fs::write(out, write_wav(&wav)).map_err(|e| format!("could not write {out}: {e}"))?;
    Ok(format!(
        "wrote {out}: {:.1}s, {} BPM, painted from 3 generated loop-tagged loops ({} beats each)",
        wav.duration_seconds(),
        bpm,
        LOOP_BEATS
    ))
}

pub(crate) fn read_wav_file(path: &str) -> Result<Wav, String> {
    let bytes = std::fs::read(path).map_err(|_| format!("could not read WAV: {path}"))?;
    alkali_audiofile::read_wav(&bytes).map_err(|_| format!("could not read WAV: {path}"))
}

pub(crate) fn convert_wav(input: &str, output: &str, bitrate_kbps: u32) -> Result<String, String> {
    if !(8..=320).contains(&bitrate_kbps) {
        return Err(format!("invalid bitrate: {bitrate_kbps}"));
    }
    let bytes = std::fs::read(input).map_err(|e| format!("could not read WAV: {input}: {e}"))?;
    let wav = alkali_audiofile::read_wav(&bytes)
        .map_err(|e| format!("could not read WAV: {input}: {e}"))?;
    let ch = wav.channels.max(1) as usize;
    let stereo: Vec<f32> = if wav.channels == 2 {
        wav.samples.clone()
    } else {
        wav.samples
            .chunks(ch)
            .flat_map(|f| [f[0], *f.get(1).unwrap_or(&f[0])])
            .collect()
    };
    let lower = output.to_ascii_lowercase();
    let out_bytes = if lower.ends_with(".flac") {
        alkali_audiofile::write_flac(&stereo, wav.sample_rate)?
    } else if lower.ends_with(".mp3") {
        alkali_audiofile::write_mp3(&stereo, wav.sample_rate, bitrate_kbps)?
    } else if lower.ends_with(".opus") {
        alkali_audiofile::write_opus(&stereo, wav.sample_rate)?
    } else if lower.ends_with(".aiff") || lower.ends_with(".aif") {
        alkali_audiofile::write_aiff(&wav.samples, wav.sample_rate, wav.channels)
    } else if lower.ends_with(".bwf") {
        alkali_audiofile::write_bwf(&stereo, wav.sample_rate, "Alkali render")
    } else if lower.ends_with(".rf64") {
        alkali_audiofile::write_rf64(&stereo, wav.sample_rate)
    } else if lower.ends_with(".wav") {
        write_wav(&wav)
    } else {
        return Err(format!("unsupported output format: {output} (use .wav, .flac, .mp3, .opus, .aiff, .bwf, .rf64)"));
    };
    std::fs::write(output, &out_bytes).map_err(|e| format!("could not write {output}: {e}"))?;
    Ok(format!("wrote {output} ({} KB)", out_bytes.len() / 1024))
}

pub(crate) fn convert_format_name(output: &str) -> &'static str {
    let lower = output.to_ascii_lowercase();
    if lower.ends_with(".flac") {
        "flac"
    } else if lower.ends_with(".mp3") {
        "mp3"
    } else if lower.ends_with(".opus") {
        "opus"
    } else if lower.ends_with(".aiff") || lower.ends_with(".aif") {
        "aiff"
    } else if lower.ends_with(".bwf") {
        "bwf"
    } else if lower.ends_with(".rf64") {
        "rf64"
    } else {
        "wav"
    }
}

pub(crate) fn import_legacy_report(path: &str) -> Result<(String, Vec<String>), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("could not read {path}: {e}"))?;
    let refs = alkali_project::referenced_media(&bytes);
    let mut out = String::new();
    if let Some(proj) = alkali_project::parse_legacy_project(&bytes) {
        out += &format!(
            "{path}: {:.2} BPM, {}/{}, {} tracks\n",
            proj.tempo_bpm,
            proj.time_sig_num,
            proj.time_sig_den,
            proj.tracks.len()
        );
        for (i, track) in proj.tracks.iter().enumerate() {
            out += &format!(
                "  track {}: {} ({} events{})\n",
                i + 1,
                track.media_path.as_deref().unwrap_or("<no media>"),
                track.events.len(),
                if track.one_shot { ", one-shot" } else { "" }
            );
            for ev in &track.events {
                out += &format!(
                    "    beat {:.2} length {:.2}\n",
                    ev.position_beats, ev.length_beats
                );
            }
        }
    } else {
        out += &format!(
            "{path}: {} bytes, {} media references\n",
            bytes.len(),
            refs.len()
        );
        for m in &refs {
            out += &format!("  {m}\n");
        }
        if refs.is_empty() {
            out += "(no embedded paths found — send a sample file for structural parsing)\n";
        }
    }
    Ok((out, refs))
}

pub(crate) struct PluginScan {
    pub discovered: usize,
    pub plugins: Vec<String>,
    pub skipped: Vec<String>,
    pub searched: Vec<String>,
}

pub(crate) fn scan_plugins_isolated() -> PluginScan {
    let searched = alkali_plugins::search_paths()
        .iter()
        .map(|p| p.display().to_string())
        .collect();
    let bundles = alkali_plugins::find_bundles();
    let exe = std::env::current_exe().unwrap_or_default();
    let mut plugins = Vec::new();
    let mut skipped = Vec::new();
    for bundle in &bundles {
        // Each bundle scanned in a child process: a crashing plug-in is skipped, not fatal.
        match std::process::Command::new(&exe)
            .args(["scan-one", &bundle.display().to_string()])
            .output()
        {
            Ok(out) if out.status.success() => {
                for line in String::from_utf8_lossy(&out.stdout).lines() {
                    if !line.trim().is_empty() {
                        plugins.push(line.to_string());
                    }
                }
            }
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr);
                let detail = err.lines().next().unwrap_or("failed").trim();
                skipped.push(format!("{} ({detail})", bundle.display()));
            }
            Err(e) => skipped.push(format!("{} ({e})", bundle.display())),
        }
    }
    PluginScan {
        discovered: bundles.len(),
        plugins,
        skipped,
        searched,
    }
}

pub(crate) fn scan_single_plugin(path: &str) -> Result<Vec<String>, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let out = std::process::Command::new(&exe)
        .args(["scan-one", path])
        .output()
        .map_err(|e| format!("could not run scan-one: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() {
            "plug-in scan failed".into()
        } else {
            err
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_string)
        .collect())
}

pub(crate) fn render_legacy(path: &str, out: &str) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("could not read {path}: {e}"))?;
    let proj = alkali_project::parse_legacy_project(&bytes)
        .ok_or_else(|| format!("could not parse legacy project: {path}"))?;
    let dir = std::path::Path::new(path)
        .parent()
        .unwrap_or(std::path::Path::new("."));
    let total_beats = proj
        .tracks
        .iter()
        .flat_map(|tr| tr.events.iter().map(|e| e.position_beats + e.length_beats))
        .fold(0.0f64, f64::max);
    if !proj.tempo_bpm.is_finite() || proj.tempo_bpm <= 0.0 {
        return Err(format!("invalid project tempo: {}", proj.tempo_bpm));
    }
    let frames = (total_beats * 60.0 / proj.tempo_bpm * SR as f64) as usize;
    let mut mix = vec![0.0f32; frames * 2];
    let mut missing: Vec<String> = Vec::new();
    for track in &proj.tracks {
        let Some(media) = &track.media_path else {
            continue;
        };
        let name = std::path::Path::new(media)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let file = dir.join(&name);
        let Ok(wav_bytes) = std::fs::read(&file) else {
            missing.push(name.clone());
            continue;
        };
        if name.to_lowercase().ends_with(".mid") {
            let Some(midi) = alkali_midi::parse_smf(&wav_bytes) else {
                continue;
            };
            let mut all_notes: Vec<alkali_midi::Note> = Vec::new();
            for ev in &track.events {
                all_notes.extend(
                    midi.notes
                        .iter()
                        .filter(|n| n.start_beat < ev.length_beats)
                        .map(|n| alkali_midi::Note {
                            start_beat: n.start_beat + ev.position_beats,
                            ..*n
                        }),
                );
            }
            let lower = name.to_lowercase();
            let role = if lower.contains("drum") {
                "drum"
            } else if lower.contains("bass") {
                "bass"
            } else {
                ""
            };
            let font = if role.is_empty() {
                None
            } else {
                std::fs::read_dir(dir).ok().and_then(|entries| {
                    entries.filter_map(|e| e.ok()).find_map(|e| {
                        let fname = e.file_name().to_string_lossy().to_lowercase();
                        if fname.ends_with(".dls") && fname.contains(role) {
                            std::fs::read(e.path()).ok()
                        } else {
                            None
                        }
                    })
                })
            };
            let audio = font
                .as_deref()
                .and_then(|bytes| {
                    alkali_midi::render_soundfont(
                        &all_notes,
                        bytes,
                        proj.tempo_bpm,
                        SR,
                        total_beats,
                    )
                })
                .unwrap_or_else(|| {
                    alkali_midi::render(&all_notes, proj.tempo_bpm, SR, total_beats)
                });
            for (m, a) in mix.iter_mut().zip(audio.iter()) {
                *m += a * 0.7;
            }
            continue;
        }
        let Ok(wav) = alkali_audiofile::read_wav(&wav_bytes) else {
            continue;
        };
        let conformed = conform(&wav, proj.tempo_bpm, 0.0);
        for ev in &track.events {
            paint_into(
                &mut mix,
                &conformed,
                ev.position_beats,
                ev.position_beats + ev.length_beats,
                0.7,
                proj.tempo_bpm,
            );
        }
    }
    for s in &mut mix {
        *s = s.tanh();
    }
    let wav = Wav {
        sample_rate: SR,
        channels: 2,
        samples: mix,
        loop_meta: None,
    };
    std::fs::write(out, write_wav(&wav)).map_err(|e| format!("could not write {out}: {e}"))?;
    if !missing.is_empty() {
        return Err(format!(
            "Rendered {out} WITHOUT {} missing media file(s): {}",
            missing.len(),
            missing.join(", ")
        ));
    }
    Ok(format!(
        "Rendered {out}: {:.0} BPM, {total_beats:.0} beats, {:.1}s",
        proj.tempo_bpm,
        total_beats * 60.0 / proj.tempo_bpm
    ))
}

const USAGE: &str = "Alkali. Usage:\n  alkali [gui]\n  alkali demo [out.wav] [bpm] [key-shift]\n  alkali info <file.wav|project.acd|project.acd.bak>\n  alkali beatmap <file.wav>\n  alkali scan-plugins\n  alkali convert <in.wav> <out.flac|out.mp3|out.opus|out.aiff|out.bwf|out.rf64|out.wav> [bitrate]\n  alkali import-legacy <project.acd|project.acd.bak>\n  alkali render-legacy <project.acd|project.acd.bak> [out.wav]";

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("--help") | Some("-h") | Some("help") => {
            println!("{USAGE}");
        }
        Some("demo") => {
            let out = args.get(2).map(String::as_str).unwrap_or("alkali-demo.wav");
            let bpm = match args.get(3) {
                Some(s) => match s.parse::<f64>() {
                    Ok(v) if v.is_finite() && (1.0..=1000.0).contains(&v) => v,
                    _ => {
                        eprintln!("invalid bpm: {s}");
                        std::process::exit(1);
                    }
                },
                None => BPM,
            };
            let semitones = match args.get(4) {
                Some(s) => match s.parse::<f64>() {
                    Ok(v) if v.is_finite() && v.abs() <= 48.0 => v,
                    _ => {
                        eprintln!("invalid key shift: {s}");
                        std::process::exit(1);
                    }
                },
                None => 0.0,
            };
            match demo(out, bpm, semitones) {
                Ok(msg) => println!("{msg}"),
                Err(e) => {
                    eprintln!("demo failed: {e}");
                    std::process::exit(1);
                }
            }
        }
        Some("mcp") => mcp::serve(),
        Some("gui") | None => {
            if let Err(e) = gui::run() {
                eprintln!("GUI failed: {e}");
                std::process::exit(1);
            }
        }
        Some("info") => {
            if args.get(2).is_none() {
                eprintln!("usage: alkali info <file.wav|project.acd|project.acd.bak>");
                std::process::exit(2);
            }
            let path = args.get(2).map(String::as_str).unwrap_or("");
            if alkali_project::is_legacy_project_path(path) {
                match import_legacy_report(path) {
                    Ok((report, _)) => print!("{report}"),
                    Err(e) => {
                        eprintln!("{e}");
                        std::process::exit(1);
                    }
                }
            } else {
                match read_wav_file(path) {
                    Ok(wav) => {
                        println!(
                            "{path}: {} Hz, {} ch, {:.2}s",
                            wav.sample_rate,
                            wav.channels,
                            wav.duration_seconds()
                        );
                        match &wav.loop_meta {
                            Some(c) => println!(
                                "loop metadata: {:?}, root {:?}, {} beats, {}/{}, {:.1} BPM",
                                c.meta.track_type,
                                c.meta.root_note,
                                c.meta.beats,
                                c.meta.meter_num,
                                c.meta.meter_den,
                                c.meta.tempo
                            ),
                            None => println!("no loop metadata (try: alkali beatmap {path})"),
                        }
                    }
                    Err(msg) => {
                        eprintln!("{msg}");
                        std::process::exit(1);
                    }
                }
            }
        }
        Some("beatmap") => {
            if args.get(2).is_none() {
                eprintln!("usage: alkali beatmap <file.wav>");
                std::process::exit(2);
            }
            let path = args.get(2).map(String::as_str).unwrap_or("");
            match read_wav_file(path) {
                Ok(wav) => {
                    let mono: Vec<f32> = wav
                        .samples
                        .chunks(wav.channels.max(1) as usize)
                        .map(|f| f.iter().sum::<f32>() / f.len() as f32)
                        .collect();
                    let mut ear = taktus::Ear::new(wav.sample_rate);
                    let onsets: Vec<f32> = mono.iter().filter_map(|&s| ear.hear(s)).collect();
                    match taktus::tempo_of(&onsets) {
                        Some(beat) => {
                            let beats = taktus::beats_of(&onsets, beat.period);
                            println!(
                                "{path}: {:.1} BPM (confidence {:.2}), {} beats",
                                60.0 / beat.period,
                                beat.sure,
                                beats.len()
                            );
                        }
                        None => {
                            eprintln!("beat mapping found no tempo in {path}");
                            std::process::exit(1);
                        }
                    }
                }
                Err(msg) => {
                    eprintln!("{msg}");
                    std::process::exit(1);
                }
            }
        }
        Some("scan-one") => {
            // Crash-isolated helper: describe one bundle, print JSON lines.
            let Some(path) = args.get(2) else {
                eprintln!("scan-one needs a bundle path");
                std::process::exit(1);
            };
            match alkali_plugins::describe_bundle(&std::path::PathBuf::from(path)) {
                Ok(infos) => {
                    for i in infos {
                        println!("{}\t{}\t{}", i.id, i.name, i.path.display());
                    }
                }
                Err(e) => {
                    eprintln!("failed to load plug-in {path}: {e}");
                    std::process::exit(1);
                }
            }
        }
        Some("scan-plugins") => {
            let scan = scan_plugins_isolated();
            if scan.discovered == 0 {
                println!("no CLAP plug-ins found in {}", scan.searched.join(", "));
            }
            for line in &scan.plugins {
                println!("{line}");
            }
            for skipped in &scan.skipped {
                eprintln!("skipped (crashed or failed): {skipped}");
            }
        }
        Some("import-legacy") => {
            if args.get(2).is_none() {
                eprintln!("usage: alkali import-legacy <project-file>");
                std::process::exit(2);
            }
            let path = args.get(2).map(String::as_str).unwrap_or("");
            match import_legacy_report(path) {
                Ok((report, _)) => print!("{report}"),
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            }
        }
        Some("convert") => {
            if args.get(3).is_none() {
                eprintln!("usage: alkali convert <in.wav> <out.flac|out.mp3|out.opus|out.aiff|out.bwf|out.rf64|out.wav> [bitrate]");
                std::process::exit(2);
            }
            let inp = args.get(2).map(String::as_str).unwrap_or("");
            let outp = args.get(3).map(String::as_str).unwrap_or("");
            let bitrate = args
                .get(4)
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(320);
            match convert_wav(inp, outp, bitrate) {
                Ok(msg) => println!("{msg}"),
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            }
        }
        Some("render-legacy") => {
            if args.get(2).is_none() {
                eprintln!("usage: alkali render-legacy <project-file> [out.wav]");
                std::process::exit(2);
            }
            let path = args.get(2).map(String::as_str).unwrap_or("");
            let out = args
                .get(3)
                .map(String::as_str)
                .unwrap_or("alkali-legacy-render.wav");
            match render_legacy(path, out) {
                Ok(msg) => println!("{msg}"),
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            }
        }
        _ => {
            eprintln!("unknown command\n{USAGE}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alkali_audiofile::{LoopChunk, Wav};
    use alkali_core::{LoopMeta, TrackType};

    fn rms(samples: &[f32]) -> f32 {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32).sqrt()
    }

    fn assert_finite(samples: &[f32], label: &str) {
        assert!(
            samples.iter().all(|s| s.is_finite()),
            "{label} contains non-finite samples"
        );
    }

    fn constant_track(frames: usize, value: f32) -> Wav {
        Wav {
            sample_rate: SR,
            channels: 2,
            samples: vec![value; frames * 2],
            loop_meta: None,
        }
    }

    fn short_track(source: Wav, frames: usize) -> Wav {
        let mut wav = source;
        wav.samples.truncate(frames * 2);
        wav
    }

    #[test]
    fn generated_loops_have_expected_shape_metadata_and_are_deterministic() {
        let frames = loop_frames();
        assert_eq!(frames, (LOOP_BEATS * 60.0 / BPM * SR as f64) as usize);

        type Builder = (&'static str, fn() -> Wav, Option<u8>);
        let builders: [Builder; 3] = [
            ("drums", drums, None),
            ("bass", bass, Some(45)),
            ("chords", chords, Some(57)),
        ];
        for (name, build, root) in builders {
            let first = build();
            let second = build();
            assert_eq!(first, second, "{name} must be deterministic");
            assert_eq!(first.sample_rate, SR, "{name}");
            assert_eq!(first.channels, 2, "{name}");
            assert_eq!(first.samples.len(), frames * 2, "{name}");
            assert_finite(&first.samples, name);

            let meta = first.loop_meta.as_ref().expect("loop metadata");
            assert_eq!(meta.meta.track_type, TrackType::Loop, "{name}");
            assert_eq!(meta.meta.root_note, root, "{name}");
            assert_eq!(meta.meta.beats, LOOP_BEATS, "{name}");
            assert_eq!(meta.meta.tempo, BPM, "{name}");
            assert_eq!(meta.meta.meter_num, 4, "{name}");
            assert_eq!(meta.meta.meter_den, 4, "{name}");

            let level = rms(&first.samples);
            assert!(level > 0.01, "{name} rms too quiet: {level}");
        }
    }

    #[test]
    fn conform_leaves_one_shot_shape_and_upmixes_mono() {
        let meta = LoopChunk::new(LoopMeta {
            track_type: TrackType::OneShot,
            root_note: Some(45),
            beats: 4.0,
            meter_num: 4,
            meter_den: 4,
            tempo: BPM,
        });
        let stereo = Wav {
            sample_rate: SR,
            channels: 2,
            samples: vec![0.1, 0.2, -0.3, 0.4],
            loop_meta: Some(meta),
        };
        let out = conform(&stereo, 90.0, 5.0);
        assert_eq!(out.sample_rate, SR);
        assert_eq!(out.channels, 2);
        assert_eq!(out.samples, stereo.samples);
        assert_eq!(out.loop_meta, stereo.loop_meta);

        let mono = Wav {
            sample_rate: SR,
            channels: 1,
            samples: vec![0.25, -0.5],
            loop_meta: Some(meta),
        };
        let out = conform(&mono, 60.0, 3.0);
        assert_eq!(out.sample_rate, SR);
        assert_eq!(out.channels, 2);
        assert_eq!(out.samples, vec![0.25, 0.25, -0.5, -0.5]);
        assert_eq!(out.loop_meta, mono.loop_meta);
    }

    #[test]
    fn conform_shifts_rooted_loop_tempo_and_key_with_stereo_output() {
        let frames = SR as usize / 4;
        let track = short_track(chords(), frames);
        let natural = conform(&track, 90.0, 0.0);
        let shifted = conform(&track, 90.0, 3.0);
        let expected_frames = frames as f64 * BPM / 90.0;

        assert_eq!(natural.sample_rate, SR);
        assert_eq!(natural.channels, 2);
        assert_eq!(shifted.channels, 2);
        assert_finite(&natural.samples, "natural");
        assert_finite(&shifted.samples, "shifted");
        let ratio = natural.frames() as f64 / expected_frames;
        assert!((ratio - 1.0).abs() < 0.05, "tempo ratio {ratio}");
        let ratio = shifted.frames() as f64 / expected_frames;
        assert!((ratio - 1.0).abs() < 0.05, "shifted tempo ratio {ratio}");
        assert_ne!(
            natural.samples, shifted.samples,
            "rooted loop must pitch shift"
        );

        let mono = Wav {
            sample_rate: SR,
            channels: 1,
            samples: track.samples.iter().step_by(2).cloned().collect(),
            loop_meta: track.loop_meta,
        };
        let out = conform(&mono, 90.0, 0.0);
        assert_eq!(out.channels, 2);
        assert_eq!(out.samples.len() % 2, 0);
        let ratio = out.frames() as f64 / expected_frames;
        assert!((ratio - 1.0).abs() < 0.05, "mono loop ratio {ratio}");
    }

    #[test]
    fn conform_stretches_rootless_drums_without_pitch_shift() {
        let frames = SR as usize / 4;
        let track = short_track(drums(), frames);
        let plain = conform(&track, 90.0, 0.0);
        let shifted = conform(&track, 90.0, 5.0);
        assert_eq!(
            plain.samples, shifted.samples,
            "rootless loop must ignore key shift"
        );
        assert_eq!(plain.channels, 2);
        assert_finite(&plain.samples, "plain");
        assert_ne!(plain.samples.len(), track.samples.len());
        let expected_frames = frames as f64 * BPM / 90.0;
        let ratio = plain.frames() as f64 / expected_frames;
        assert!((ratio - 1.0).abs() < 0.05, "stretch ratio {ratio}");
    }

    #[test]
    fn paint_into_ignores_empty_track_and_clips_to_mix_bounds() {
        let empty = Wav {
            sample_rate: SR,
            channels: 2,
            samples: Vec::new(),
            loop_meta: None,
        };
        let mut mix = vec![0.0f32; 100];
        paint_into(&mut mix, &empty, 0.0, 4.0, 1.0, BPM);
        assert!(mix.iter().all(|&s| s == 0.0));

        let track = constant_track(1000, 0.5);
        let mut clipped = vec![0.0f32; 50 * 2];
        paint_into(&mut clipped, &track, 0.0, 10.0, 1.0, 60.0);
        assert_eq!(clipped.len(), 100);
        assert_finite(&clipped, "clipped");
        assert!(clipped.iter().any(|&s| s > 0.0));
        assert!(clipped.iter().all(|&s| s <= 0.5 + 1e-6));

        let mut after_end = vec![0.25f32; 20 * 2];
        paint_into(&mut after_end, &track, 100.0, 101.0, 1.0, 60.0);
        assert!(after_end.iter().all(|&s| s == 0.25));
    }

    #[test]
    fn paint_into_fades_edges_and_adds_rather_than_overwrites() {
        let frames_per_beat = SR as usize;
        let track = constant_track(1000, 1.0);
        let mut mix = vec![0.0f32; frames_per_beat * 2];
        paint_into(&mut mix, &track, 0.0, 1.0, 1.0, 60.0);

        let first = mix[0];
        let mid = mix[10_000 * 2];
        let last = mix[(frames_per_beat - 1) * 2];
        assert!((mid - 1.0).abs() < 1e-5, "mid gain {mid}");
        assert!(first.abs() < mid, "first {first} should be faded");
        assert!(last > 0.0 && last < mid, "last {last} should be faded");
        assert_eq!(mix[10_000 * 2], mix[10_000 * 2 + 1]);

        let mut additive = vec![0.25f32; 50_000 * 2];
        let half = constant_track(1000, 0.5);
        paint_into(&mut additive, &half, 0.0, 1.0, 1.0, 60.0);
        let mid = additive[10_000 * 2];
        assert!(
            (mid - 0.75).abs() < 1e-5,
            "paint must add to existing mix: {mid}"
        );
        assert_eq!(additive[45_000 * 2], 0.25);
    }

    #[test]
    fn paint_into_scales_event_length_with_bpm() {
        let track = constant_track(16, 0.5);
        let mut fast = vec![0.0f32; 50_000 * 2];
        let mut slow = vec![0.0f32; 50_000 * 2];
        paint_into(&mut fast, &track, 0.0, 1.0, 1.0, 120.0);
        paint_into(&mut slow, &track, 0.0, 1.0, 1.0, 60.0);

        assert_eq!(fast[30_000 * 2], 0.0);
        assert!(slow[30_000 * 2] > 0.4);
        let fast_nonzero = fast
            .as_chunks::<2>()
            .0
            .iter()
            .filter(|f| f[0] != 0.0)
            .count();
        let slow_nonzero = slow
            .as_chunks::<2>()
            .0
            .iter()
            .filter(|f| f[0] != 0.0)
            .count();
        assert!(
            (slow_nonzero as f64 / fast_nonzero as f64 - 2.0).abs() < 0.02,
            "{slow_nonzero} vs {fast_nonzero}"
        );
        let expected_fast = (SR as f64 * 60.0 / 120.0) as usize - 1;
        assert!(fast_nonzero.abs_diff(expected_fast) <= 2);
    }
}
