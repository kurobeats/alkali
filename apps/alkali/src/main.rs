//! Alkali CLI. For now: `alkali demo [out.wav]` renders a short
//! painted arrangement from generated loop-tagged loops (drums / bass /
//! chords, all synthesised here — no bundled content), proving the
//! M1 path end to end: paint model -> WSOLA conform -> mix -> WAV.
//! Loops are generated at 120 BPM in A minor and stretched/shifted
//! to the requested project tempo and key, loop-painting style.

use alkali_audiofile::{write_wav, LoopChunk, Wav};
use alkali_core::{paint, LoopMeta, TrackType};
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
                add(&mut s, at + i, (2.0 * std::f64::consts::PI * f * t).sin() as f32 * (-t * 18.0).exp() as f32 * 0.9);
            }
        }
        if step % 8 == 4 {
            // snare: noise burst
            for i in 0..(SR as usize / 8) {
                let t = i as f64 / SR as f64;
                add(&mut s, at + i, noise.next() * (-t * 35.0).exp() as f32 * 0.45);
            }
        }
        // hats on off-8ths, quieter 16ths between
        let gain = if step % 2 == 1 { 0.16 } else { 0.05 };
        for i in 0..(SR as usize / 20) {
            let t = i as f64 / SR as f64;
            add(&mut s, at + i, noise.next() * (-t * 160.0).exp() as f32 * gain);
        }
    }
    Wav { sample_rate: SR, channels: 2, samples: s, loop_meta: Some(meta(None)) }
}

fn note_hz(midi: u8) -> f64 {
    440.0 * 2f64.powf((midi as f64 - 69.0) / 12.0)
}

pub(crate) fn bass() -> Wav {
    let frames = loop_frames();
    let mut s = vec![0.0f32; frames * 2];
    let beat = SR as f64 * 60.0 / BPM;
    // A minor eighth-note line, root A (MIDI 45)
    let line = [45u8, 45, 48, 45, 43, 43, 45, 47, 45, 45, 48, 45, 50, 48, 47, 45];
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
    Wav { sample_rate: SR, channels: 2, samples: s, loop_meta: Some(meta(Some(45))) }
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
    Wav { sample_rate: SR, channels: 2, samples: s, loop_meta: Some(meta(Some(57))) }
}

/// Paint `track`'s loop over [from_beat, to_beat) into the mix.
pub(crate) fn paint_into(mix: &mut [f32], track: &Wav, from_beat: f64, to_beat: f64, gain: f32, bpm: f64) {
    let frames_per_beat = SR as f64 * 60.0 / bpm;
    let start = (from_beat * frames_per_beat) as usize;
    let end = (to_beat * frames_per_beat) as usize;
    let track_frames = track.samples.len() / 2;
    if track_frames == 0 { return; }
    // Equal-power crossfade at event edges (0.05 beat) to avoid clicks
    // where painted events butt against each other.
    let fade = (frames_per_beat * 0.05) as usize;
    for f in start..end.min(mix.len() / 2) {
        let src = (f - start) % track_frames;
        let mut g = gain;
        if f - start < fade {
            let t = (f - start) as f32 / fade as f32;
            g *= (t * std::f32::consts::FRAC_PI_2).sin();
        }
        if end - f < fade {
            let t = (end - f) as f32 / fade as f32;
            g *= (t * std::f32::consts::FRAC_PI_2).sin();
        }
        mix[f * 2] += track.samples[src * 2] * g;
        mix[f * 2 + 1] += track.samples[src * 2 + 1] * g;
    }
}

pub(crate) fn conform(track: &Wav, bpm: f64, semitones: f64) -> Wav {
    // Loop behaviour: loops follow project tempo (WSOLA) and key
    // (pitch-shift); drums have no root note so they only stretch.
    if matches!(track.loop_meta.as_ref().map(|a| a.meta.track_type), Some(TrackType::OneShot)) {
        let ch = track.channels.max(1) as usize;
        let samples = if ch == 2 { track.samples.clone() }
            else if ch == 1 { track.samples.iter().flat_map(|&s| [s, s]).collect() }
            else { track.samples.chunks(ch).flat_map(|f| [f[0], f[1]]).collect() };
        return Wav { sample_rate: track.sample_rate, channels: 2, samples, loop_meta: track.loop_meta.clone() };
    }
    let orig_tempo = track.loop_meta.as_ref().map(|a| a.meta.tempo).unwrap_or(BPM);
    let ch = track.channels.max(1) as usize;
    let shift = if track.loop_meta.as_ref().and_then(|a| a.meta.root_note).is_some() {
        semitones
    } else { 0.0 };
    // High-quality backend first (timestretch-rs), WSOLA fallback.
    let shifted = alkali_stretch::conform_hq(
        &track.samples, ch, track.sample_rate, orig_tempo, bpm, shift,
    ).unwrap_or_else(|| {
        let stretched = time_stretch(&track.samples, ch, orig_tempo / bpm);
        if shift != 0.0 { pitch_shift(&stretched, ch, shift) } else { stretched }
    });
    // Normalise to stereo for the mixer.
    let samples = if ch == 2 {
        shifted
    } else if ch == 1 {
        shifted.iter().flat_map(|&s| [s, s]).collect()
    } else {
        shifted.chunks(ch).flat_map(|f| [f[0], f[1]]).collect()
    };
    Wav { sample_rate: track.sample_rate, channels: 2, samples, loop_meta: track.loop_meta.clone() }
}

fn demo(out: &str, bpm: f64, semitones: f64) {
    let total_beats = 32.0;
    let frames = (total_beats * 60.0 / bpm * SR as f64) as usize;
    let mut mix = vec![0.0f32; frames * 2];
    let (d, b, c) = (conform(&drums(), bpm, semitones), conform(&bass(), bpm, semitones), conform(&chords(), bpm, semitones));
    paint_into(&mut mix, &c, 0.0, 32.0, 0.9, bpm);
    paint_into(&mut mix, &d, 8.0, 32.0, 0.9, bpm);
    paint_into(&mut mix, &b, 16.0, 32.0, 0.9, bpm);
    // gentle limiter: tanh keeps peaks sane without pumping
    for s in &mut mix {
        *s = s.tanh() * 0.95;
    }
    let wav = Wav { sample_rate: SR, channels: 2, samples: mix, loop_meta: None };
    std::fs::write(out, write_wav(&wav)).expect("write demo wav");
    println!(
        "wrote {out}: {:.1}s, {} BPM, painted from 3 generated loop-tagged loops ({} beats each)",
        wav.duration_seconds(),
        bpm,
        LOOP_BEATS
    );
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("demo") => demo(
            args.get(2).map(String::as_str).unwrap_or("alkali-demo.wav"),
            args.get(3).and_then(|s| s.parse().ok()).unwrap_or(BPM),
            args.get(4).and_then(|s| s.parse().ok()).unwrap_or(0.0),
        ),
        Some("mcp") => mcp::serve(),
        Some("gui") | None => {
            if let Err(e) = gui::run() {
                eprintln!("GUI failed: {e}");
            }
        }
        Some("info") => {
            let path = args.get(2).map(String::as_str).unwrap_or("");
            match std::fs::read(path).ok().and_then(|b| alkali_audiofile::read_wav(&b).ok()) {
                Some(wav) => {
                    println!("{path}: {} Hz, {} ch, {:.2}s", wav.sample_rate, wav.channels, wav.duration_seconds());
                    match &wav.loop_meta {
                        Some(c) => println!("loop metadata: {:?}, root {:?}, {} beats, {}/{}, {:.1} BPM",
                            c.meta.track_type, c.meta.root_note, c.meta.beats, c.meta.meter_num, c.meta.meter_den, c.meta.tempo),
                        None => println!("no loop metadata (try: alkali beatmap {path})"),
                    }
                }
                None => eprintln!("could not read WAV: {path}"),
            }
        }
        Some("beatmap") => {
            let path = args.get(2).map(String::as_str).unwrap_or("");
            match std::fs::read(path).ok().and_then(|b| alkali_audiofile::read_wav(&b).ok()) {
                Some(wav) => {
                    let mono: Vec<f32> = wav.samples.chunks(wav.channels.max(1) as usize)
                        .map(|f| f.iter().sum::<f32>() / f.len() as f32).collect();
                    let mut ear = taktus::Ear::new(wav.sample_rate);
                    let onsets: Vec<f32> = mono.iter().filter_map(|&s| ear.hear(s)).collect();
                    match taktus::tempo_of(&onsets) {
                        Some(beat) => {
                            let beats = taktus::beats_of(&onsets, beat.period);
                            println!("{path}: {:.1} BPM (confidence {:.2}), {} beats",
                                60.0 / beat.period, beat.sure, beats.len());
                        }
                        None => eprintln!("beat mapping found no tempo in {path}"),
                    }
                }
                None => eprintln!("could not read WAV: {path}"),
            }
        }
        Some("scan-one") => {
            // Crash-isolated helper: describe one bundle, print JSON lines.
            if let Some(path) = args.get(2) {
                match alkali_plugins::describe_bundle(&std::path::PathBuf::from(path)) {
                    Ok(infos) => for i in infos {
                        println!("{}\t{}\t{}", i.id, i.name, i.path.display());
                    },
                    Err(e) => eprintln!("{e}"),
                }
            }
        }
        Some("scan-plugins") => {
            let bundles = alkali_plugins::find_bundles();
            if bundles.is_empty() {
                println!("no CLAP plug-ins found in {:?}", alkali_plugins::search_paths());
            }
            let exe = std::env::current_exe().unwrap_or_default();
            for bundle in &bundles {
                // Each bundle scanned in a child process: a crashing
                // plug-in is skipped, not fatal (LoopCraft pattern).
                match std::process::Command::new(&exe)
                    .args(["scan-one", &bundle.display().to_string()])
                    .output()
                {
                    Ok(out) if out.status.success() => {
                        print!("{}", String::from_utf8_lossy(&out.stdout));
                    }
                    _ => eprintln!("skipped (crashed or failed): {}", bundle.display()),
                }
            }
        }
        Some("import-legacy") => {
            let path = args.get(2).map(String::as_str).unwrap_or("");
            match std::fs::read(path) {
                Ok(bytes) => {
                    if let Some(proj) = alkali_project::parse_legacy_project(&bytes) {
                        println!("{path}: {:.2} BPM, {}/{}, {} tracks",
                            proj.tempo_bpm, proj.time_sig_num, proj.time_sig_den, proj.tracks.len());
                        for (i, track) in proj.tracks.iter().enumerate() {
                            println!("  track {}: {} ({} events{})", i + 1,
                                track.media_path.as_deref().unwrap_or("<no media>"),
                                track.events.len(),
                                if track.one_shot { ", one-shot" } else { "" });
                            for ev in &track.events {
                                println!("    beat {:.2} length {:.2}", ev.position_beats, ev.length_beats);
                            }
                        }
                        return;
                    }
                    let media = alkali_project::referenced_media(&bytes);
                    println!("{path}: {} bytes, {} media references", bytes.len(), media.len());
                    for m in &media { println!("  {m}"); }
                    if media.is_empty() {
                        println!("(no embedded paths found — send a sample file for structural parsing)");
                    }
                }
                Err(e) => eprintln!("could not read {path}: {e}"),
            }
        }
        Some("convert") => {
            // alkali convert in.wav out.flac|out.mp3|out.wav
            let (inp, outp) = (args.get(2).map(String::as_str).unwrap_or(""),
                               args.get(3).map(String::as_str).unwrap_or(""));
            match std::fs::read(inp).ok().and_then(|b| alkali_audiofile::read_wav(&b).ok()) {
                Some(wav) => {
                    let stereo: Vec<f32> = if wav.channels == 2 { wav.samples.clone() }
                        else { wav.samples.iter().flat_map(|&s| [s, s]).collect() };
                    let result = if outp.ends_with(".flac") {
                        alkali_audiofile::write_flac(&stereo, wav.sample_rate)
                    } else if outp.ends_with(".mp3") {
                        alkali_audiofile::write_mp3(&stereo, wav.sample_rate, 320)
                    } else {
                        Ok(write_wav(&wav))
                    };
                    match result {
                        Ok(bytes) => {
                            let _ = std::fs::write(outp, &bytes);
                            println!("wrote {outp} ({} KB)", bytes.len() / 1024);
                        }
                        Err(e) => eprintln!("convert failed: {e}"),
                    }
                }
                None => eprintln!("could not read WAV: {inp}"),
            }
        }
        Some("render-legacy") => {
            let path = args.get(2).map(String::as_str).unwrap_or("");
            let out = args.get(3).map(String::as_str).unwrap_or("alkali-legacy-render.wav");
            let bytes = std::fs::read(path).expect("read project");
            let proj = alkali_project::parse_legacy_project(&bytes).expect("parse project");
            let dir = std::path::Path::new(path).parent().unwrap_or(std::path::Path::new("."));
            let total_beats = proj.tracks.iter()
                .flat_map(|tr| tr.events.iter().map(|e| e.position_beats + e.length_beats))
                .fold(0.0f64, f64::max);
            let frames = (total_beats * 60.0 / proj.tempo_bpm * SR as f64) as usize;
            let mut mix = vec![0.0f32; frames * 2];
            for track in &proj.tracks {
                let Some(media) = &track.media_path else { continue };
                let name = std::path::Path::new(media).file_name()
                    .map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let file = dir.join(&name);
                let Ok(wav_bytes) = std::fs::read(&file) else {
                    eprintln!("missing media: {name}");
                    continue;
                };
                if name.to_lowercase().ends_with(".mid") {
                    let Some(midi) = alkali_midi::parse_smf(&wav_bytes) else { continue };
                    for ev in &track.events {
                        let notes: Vec<alkali_midi::Note> = midi.notes.iter()
                            .filter(|n| n.start_beat < ev.length_beats)
                            .map(|n| alkali_midi::Note {
                                start_beat: n.start_beat + ev.position_beats, ..*n })
                            .collect();
                        // Pick a DLS in the project folder matching the track role.
                        let lower = name.to_lowercase();
                        let role = if lower.contains("drum") { "drum" }
                            else if lower.contains("bass") { "bass" } else { "" };
                        let font = if role.is_empty() { None } else {
                            std::fs::read_dir(dir).ok().and_then(|entries| {
                                entries.filter_map(|e| e.ok()).find_map(|e| {
                                    let fname = e.file_name().to_string_lossy().to_lowercase();
                                    if fname.ends_with(".dls") && fname.contains(role) {
                                        std::fs::read(e.path()).ok()
                                    } else { None }
                                })
                            })
                        };
                        let audio = font.as_deref()
                            .and_then(|bytes| alkali_midi::render_soundfont(
                                &notes, bytes, proj.tempo_bpm, SR, total_beats))
                            .unwrap_or_else(|| alkali_midi::render(&notes, proj.tempo_bpm, SR, total_beats));
                        for (m, a) in mix.iter_mut().zip(audio.iter()) { *m += a * 0.7; }
                    }
                    continue;
                }
                let Ok(wav) = alkali_audiofile::read_wav(&wav_bytes) else { continue };
                let conformed = conform(&wav, proj.tempo_bpm, 0.0);
                for ev in &track.events {
                    paint_into(&mut mix, &conformed, ev.position_beats, ev.position_beats + ev.length_beats, 0.7, proj.tempo_bpm);
                }
            }
            for s in &mut mix { *s = s.tanh(); }
            let wav = Wav { sample_rate: SR, channels: 2, samples: mix, loop_meta: None };
            std::fs::write(out, write_wav(&wav)).expect("write render");
            println!("Rendered {out}: {:.0} BPM, {total_beats:.0} beats, {:.1}s",
                proj.tempo_bpm, total_beats * 60.0 / proj.tempo_bpm);
        }
        _ => println!("Alkali. Usage:\n  alkali [gui]\n  alkali demo [out.wav] [bpm] [key-shift]\n  alkali info <file.wav>\n  alkali beatmap <file.wav>\n  alkali scan-plugins\n  alkali convert <in.wav> <out.flac|out.mp3|out.wav>\n  alkali import-legacy <project-file>\n  alkali render-legacy <project-file> [out.wav]"),
    }
}
