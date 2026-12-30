//! Standard MIDI File parsing and a small built-in synth, so MIDI
//! tracks sound without plug-ins.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Note {
    pub start_beat: f64,
    pub length_beats: f64,
    pub pitch: u8,
    pub velocity: u8,
    pub channel: u8,
    /// Note-off (release) velocity 0..=127; 0 when unknown.
    pub off_velocity: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MidiEventKind {
    /// Controller change (0xB0..=0xBF).
    ControlChange { controller: u8, value: u8 },
    /// Program change (0xC0..=0xCF).
    ProgramChange { program: u8 },
    /// Channel pressure (0xD0..=0xDF).
    ChannelPressure { pressure: u8 },
    /// Polyphonic key pressure (0xA0..=0xAF).
    PolyAftertouch { pitch: u8, pressure: u8 },
    /// Pitch bend (0xE0..=0xEF), raw 14-bit value (0..=16383, center 8192).
    PitchBend { value: u16 },
    /// SysEx payload bytes (0xF0 / 0xF7), as stored in the track.
    SysEx { data: Vec<u8> },
}

/// A non-note channel/system event, timed in beats (quarter notes).
/// `channel` is 0 for system events such as SysEx.
#[derive(Clone, Debug, PartialEq)]
pub struct MidiEvent {
    pub beat: f64,
    pub channel: u8,
    pub kind: MidiEventKind,
}

#[derive(Clone, Debug, Default)]
pub struct MidiFile {
    pub notes: Vec<Note>,
    pub events: Vec<MidiEvent>,
    /// Every tempo event as `(beat, bpm)`, sorted by beat.
    pub tempo_map: Vec<(f64, f64)>,
    pub tempo_bpm: Option<f64>,
    pub beats: f64,
}

/// Cap on rendered frames (~25 min at 44.1 kHz): extreme
/// bpm/total_beats combinations truncate instead of allocating
/// without bound (or panicking on an inf-sized vec).
pub const MAX_RENDER_FRAMES: usize = 1 << 26;

fn render_frames(bpm: f64, sample_rate: u32, total_beats: f64) -> Option<usize> {
    if !bpm.is_finite()
        || bpm <= 0.0
        || sample_rate == 0
        || !total_beats.is_finite()
        || total_beats < 0.0
    {
        return None;
    }
    let frames = total_beats * 60.0 / bpm * sample_rate as f64;
    if !frames.is_finite() || frames >= MAX_RENDER_FRAMES as f64 {
        Some(MAX_RENDER_FRAMES)
    } else {
        Some(frames as usize)
    }
}

fn clean(value: f32) -> f32 {
    if value.is_finite() {
        value
    } else {
        0.0
    }
}

fn read_vlq(bytes: &[u8], pos: &mut usize) -> Option<u32> {
    let mut value = 0u32;
    loop {
        let b = *bytes.get(*pos)?;
        *pos += 1;
        value = value.checked_mul(128)?.checked_add((b & 0x7f) as u32)?;
        if b & 0x80 == 0 {
            return Some(value);
        }
    }
}

/// Parse a format 0/1 Standard MIDI File. Note timing is in beats (quarter
/// notes); all tempo events are kept in `tempo_map` while `tempo_bpm` holds
/// the first tempo event.
pub fn parse_smf(bytes: &[u8]) -> Option<MidiFile> {
    if bytes.get(0..4)? != b"MThd" {
        return None;
    }
    let header_len = u32::from_be_bytes(bytes.get(4..8)?.try_into().ok()?) as usize;
    if header_len < 6 {
        return None;
    }
    let format = u16::from_be_bytes(bytes.get(8..10)?.try_into().ok()?);
    if format > 1 {
        return None; // format 2 (independent patterns) is not supported
    }
    let division = u16::from_be_bytes(bytes.get(12..14)?.try_into().ok()?) as f64;
    if division == 0.0 || division >= 0x8000 as f64 {
        return None;
    }
    let mut pos = 8 + header_len;
    let mut out = MidiFile::default();
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let len = u32::from_be_bytes(bytes[pos + 4..pos + 8].try_into().ok()?) as usize;
        let track = bytes.get(pos + 8..pos + 8 + len)?;
        pos += 8 + len;
        if id != b"MTrk" {
            continue;
        }
        let mut p = 0usize;
        let mut tick = 0u32;
        let mut running: Option<u8> = None;
        let mut active: Vec<(u8, u8, u32, u8)> = Vec::new(); // ch, pitch, start, vel
        while p < track.len() {
            tick = tick.checked_add(read_vlq(track, &mut p)?)?;
            let mut status = *track.get(p)?;
            if status & 0x80 != 0 {
                p += 1;
                if status < 0xf0 {
                    running = Some(status);
                }
            } else {
                status = running?;
            }
            match status {
                0x80..=0x9f => {
                    let pitch = *track.get(p)?;
                    let vel = *track.get(p + 1)?;
                    if pitch >= 0x80 || vel >= 0x80 {
                        return None; // data bytes must be 7-bit
                    }
                    p += 2;
                    let ch = status & 0x0f;
                    if status & 0xf0 == 0x90 && vel > 0 {
                        // Cap polyphony: an unbounded active list makes
                        // note-off lookup quadratic on corrupt files.
                        // The oldest voice is closed at this tick.
                        if active.len() >= 4_096 {
                            let (c, n, start, v) = active.remove(0);
                            out.notes.push(Note {
                                start_beat: start as f64 / division,
                                length_beats: ((tick.saturating_sub(start)) as f64 / division)
                                    .max(0.05),
                                pitch: n,
                                velocity: v,
                                channel: c,
                                off_velocity: 0,
                            });
                        }
                        active.push((ch, pitch, tick, vel));
                    } else if let Some(idx) = active
                        .iter()
                        .position(|&(c, n, _, _)| c == ch && n == pitch)
                    {
                        let (c, n, start, v) = active.remove(idx);
                        out.notes.push(Note {
                            start_beat: start as f64 / division,
                            length_beats: ((tick - start) as f64 / division).max(0.05),
                            pitch: n,
                            velocity: v,
                            channel: c,
                            off_velocity: vel.min(127),
                        });
                    }
                }
                0xa0..=0xaf => {
                    let pitch = *track.get(p)?;
                    let pressure = *track.get(p + 1)?;
                    if pitch >= 0x80 || pressure >= 0x80 {
                        return None;
                    }
                    p += 2;
                    out.events.push(MidiEvent {
                        beat: tick as f64 / division,
                        channel: status & 0x0f,
                        kind: MidiEventKind::PolyAftertouch { pitch, pressure },
                    });
                }
                0xb0..=0xbf => {
                    let controller = *track.get(p)?;
                    let value = *track.get(p + 1)?;
                    if controller >= 0x80 || value >= 0x80 {
                        return None;
                    }
                    p += 2;
                    out.events.push(MidiEvent {
                        beat: tick as f64 / division,
                        channel: status & 0x0f,
                        kind: MidiEventKind::ControlChange { controller, value },
                    });
                }
                0xc0..=0xcf => {
                    let program = *track.get(p)?;
                    if program >= 0x80 {
                        return None;
                    }
                    p += 1;
                    out.events.push(MidiEvent {
                        beat: tick as f64 / division,
                        channel: status & 0x0f,
                        kind: MidiEventKind::ProgramChange { program },
                    });
                }
                0xd0..=0xdf => {
                    let pressure = *track.get(p)?;
                    if pressure >= 0x80 {
                        return None;
                    }
                    p += 1;
                    out.events.push(MidiEvent {
                        beat: tick as f64 / division,
                        channel: status & 0x0f,
                        kind: MidiEventKind::ChannelPressure { pressure },
                    });
                }
                0xe0..=0xef => {
                    let lsb = *track.get(p)?;
                    let msb = *track.get(p + 1)?;
                    if lsb >= 0x80 || msb >= 0x80 {
                        return None;
                    }
                    p += 2;
                    out.events.push(MidiEvent {
                        beat: tick as f64 / division,
                        channel: status & 0x0f,
                        kind: MidiEventKind::PitchBend {
                            value: (lsb as u16) | ((msb as u16) << 7),
                        },
                    });
                }
                0xff => {
                    running = None; // meta events cancel running status
                    let meta = *track.get(p)?;
                    p += 1;
                    let mlen = read_vlq(track, &mut p)? as usize;
                    let end = p.checked_add(mlen)?;
                    if end > track.len() {
                        return None;
                    }
                    if meta == 0x51 && mlen == 3 {
                        let mpqn = ((track[p] as u32) << 16)
                            | ((track[p + 1] as u32) << 8)
                            | track[p + 2] as u32;
                        if mpqn > 0 {
                            let bpm = (60_000_000.0 / mpqn as f64).clamp(1.0, 1_000.0);
                            out.tempo_map.push((tick as f64 / division, bpm));
                            if out.tempo_bpm.is_none() {
                                out.tempo_bpm = Some(bpm);
                            }
                        }
                    }
                    p = end;
                }
                0xf0 | 0xf7 => {
                    running = None; // SysEx cancels running status
                    let slen = read_vlq(track, &mut p)? as usize;
                    let end = p.checked_add(slen)?;
                    if end > track.len() {
                        return None;
                    }
                    out.events.push(MidiEvent {
                        beat: tick as f64 / division,
                        channel: 0,
                        kind: MidiEventKind::SysEx {
                            data: track[p..end].to_vec(),
                        },
                    });
                    p = end;
                }
                _ => return None,
            }
        }
        // Notes still sounding at track end are closed there rather
        // than dropped (truncated/corrupt files, missing note-offs).
        for (c, n, start, v) in active.drain(..) {
            out.notes.push(Note {
                start_beat: start as f64 / division,
                length_beats: ((tick.saturating_sub(start)) as f64 / division).max(0.05),
                pitch: n,
                velocity: v,
                channel: c,
                off_velocity: 0,
            });
        }
        out.beats = out.beats.max(tick as f64 / division);
    }
    out.notes
        .sort_by(|a, b| a.start_beat.partial_cmp(&b.start_beat).unwrap());
    out.events
        .sort_by(|a, b| a.beat.partial_cmp(&b.beat).unwrap());
    out.tempo_map.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    Some(out)
}

fn note_hz(pitch: u8) -> f64 {
    440.0 * 2f64.powf((pitch as f64 - 69.0) / 12.0)
}

/// Render notes to interleaved stereo with a simple two-oscillator
/// synth (sine + triangle-ish harmonic, exponential decay envelope).
/// Channel 9 (drums) renders as short noise/sine hits by pitch class.
pub fn render(notes: &[Note], bpm: f64, sample_rate: u32, total_beats: f64) -> Vec<f32> {
    let Some(frames) = render_frames(bpm, sample_rate, total_beats) else {
        return Vec::new();
    };
    let mut out = vec![0.0f32; frames * 2];
    let frames_per_beat = sample_rate as f64 * 60.0 / bpm;
    let mut noise_state = 0x2545_f491u32;
    let mut noise = move || {
        noise_state ^= noise_state << 13;
        noise_state ^= noise_state >> 17;
        noise_state ^= noise_state << 5;
        (noise_state as f32 / u32::MAX as f32) * 2.0 - 1.0
    };
    for note in notes.iter().take(262_144) {
        if !note.start_beat.is_finite()
            || !note.length_beats.is_finite()
            || note.length_beats <= 0.0
        {
            continue;
        }
        // Clip notes that start before the timeline instead of
        // shifting them to frame 0 at full length.
        let end_beat = note.start_beat + note.length_beats;
        if end_beat <= 0.0 {
            continue;
        }
        let clipped_start = note.start_beat.max(0.0);
        let start = (clipped_start * frames_per_beat) as usize;
        if start >= frames {
            continue;
        }
        let len = (((end_beat - clipped_start) * frames_per_beat) as usize).min(frames - start);
        let gain = note.velocity.min(127) as f32 / 127.0 * 0.35;
        let freq = note_hz(note.pitch.min(127));
        for i in 0..len {
            let f = start + i;
            if f >= frames {
                break;
            }
            let t = i as f64 / sample_rate as f64;
            let env = (-t * 3.0).exp() as f32 * (1.0 - (-t * 200.0).exp() as f32);
            let v = if note.channel == 9 {
                if note.pitch <= 36 {
                    (2.0 * std::f64::consts::PI * 60.0 * t).sin() as f32 * (-t * 25.0).exp() as f32
                } else {
                    noise() * (-t * 60.0).exp() as f32 * 0.7
                }
            } else {
                ((2.0 * std::f64::consts::PI * freq * t).sin()
                    + 0.3 * (4.0 * std::f64::consts::PI * freq * t).sin()
                    + 0.1 * (6.0 * std::f64::consts::PI * freq * t).sin()) as f32
                    * env
            };
            out[f * 2] += v * gain;
            out[f * 2 + 1] += v * gain;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiny_smf() -> Vec<u8> {
        // Format 0, 480 ppq, one note C4 for one beat at 120 BPM.
        let mut track = Vec::new();
        track.extend([0x00, 0xff, 0x51, 0x03, 0x07, 0xa1, 0x20]); // 500000 mpqn
        track.extend([0x00, 0x90, 60, 100]);
        track.extend([0x83, 0x60, 0x80, 60, 0]); // delta 480
        track.extend([0x00, 0xff, 0x2f, 0x00]);
        let mut out = Vec::new();
        out.extend(b"MThd");
        out.extend(6u32.to_be_bytes());
        out.extend(0u16.to_be_bytes());
        out.extend(1u16.to_be_bytes());
        out.extend(480u16.to_be_bytes());
        out.extend(b"MTrk");
        out.extend((track.len() as u32).to_be_bytes());
        out.extend(track);
        out
    }

    #[test]
    fn parses_note_and_tempo() {
        let midi = parse_smf(&tiny_smf()).unwrap();
        assert_eq!(midi.notes.len(), 1);
        assert_eq!(midi.notes[0].pitch, 60);
        assert!((midi.notes[0].length_beats - 1.0).abs() < 0.01);
        assert!((midi.tempo_bpm.unwrap() - 120.0).abs() < 0.1);
    }

    #[test]
    fn synth_renders_audible() {
        let midi = parse_smf(&tiny_smf()).unwrap();
        let audio = render(&midi.notes, 120.0, 44_100, 4.0);
        assert_eq!(audio.len(), 44_100 * 2 * 2);
        assert!(audio.iter().any(|s| s.abs() > 0.05));
    }
}

/// List external MIDI input/output port names (midir, MIT).
pub fn list_ports() -> (Vec<String>, Vec<String>) {
    let inputs = midir::MidiInput::new("alkali")
        .map(|m| {
            m.ports()
                .iter()
                .filter_map(|p| m.port_name(p).ok())
                .collect()
        })
        .unwrap_or_default();
    let outputs = midir::MidiOutput::new("alkali")
        .map(|m| {
            m.ports()
                .iter()
                .filter_map(|p| m.port_name(p).ok())
                .collect()
        })
        .unwrap_or_default();
    (inputs, outputs)
}

/// Send MIDI clock (24 ppqn) + start/stop to first output for `beats`.
pub fn send_clock(bpm: f64, beats: u32) -> Result<String, String> {
    // Duration::from_secs_f64 panics on negative/NaN/inf intervals.
    if !bpm.is_finite() || !(1.0..=1_000.0).contains(&bpm) {
        return Err("bpm must be between 1 and 1000".to_string());
    }
    let ticks = beats
        .checked_mul(24)
        .ok_or_else(|| "too many beats".to_string())?;
    let out = midir::MidiOutput::new("alkali").map_err(|e| e.to_string())?;
    let ports = out.ports();
    let port = ports.first().ok_or("no MIDI output ports")?;
    let name = out.port_name(port).unwrap_or_default();
    let mut conn = out
        .connect(port, "alkali-clock")
        .map_err(|e| e.to_string())?;
    let interval = std::time::Duration::from_secs_f64(60.0 / bpm / 24.0);
    std::thread::spawn(move || {
        let _ = conn.send(&[0xfa]);
        for _ in 0..ticks {
            let _ = conn.send(&[0xf8]);
            std::thread::sleep(interval);
        }
        let _ = conn.send(&[0xfc]);
    });
    Ok(name)
}

/// Send MTC quarter-frame messages for `seconds` at 25fps.
pub fn send_mtc(seconds: u32) -> Result<String, String> {
    if seconds > 86_400 {
        return Err("MTC duration capped at 24 hours".to_string());
    }
    let out = midir::MidiOutput::new("alkali").map_err(|e| e.to_string())?;
    let ports = out.ports();
    let port = ports.first().ok_or("no MIDI output ports")?;
    let name = out.port_name(port).unwrap_or_default();
    let mut conn = out.connect(port, "alkali-mtc").map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        // Full-frame SysEx then quarter frames: F1 0n / F1 1n ...
        let _ = conn.send(&[0xf0, 0x7f, 0x7f, 0x01, 0x01, 0x01, 0, 0, 0, 0, 0xf7]);
        let start = std::time::Instant::now();
        let mut piece = 0u8;
        while start.elapsed().as_secs() < seconds as u64 {
            let elapsed = start.elapsed().as_secs_f64();
            let frames = (elapsed * 25.0) as u32;
            let ff = (frames % 25) as u8;
            let ss = ((frames / 25) % 60) as u8;
            let mm = ((frames / 1500) % 60) as u8;
            let hh = ((frames / 90000) % 24) as u8;
            let values = [
                ff & 0x0f,
                ff >> 4,
                ss & 0x0f,
                ss >> 4,
                mm & 0x0f,
                mm >> 4,
                hh & 0x0f,
                (hh >> 4) | 0x02,
            ];
            let _ = conn.send(&[0xf1, (piece << 4) | values[piece as usize]]);
            piece = (piece + 1) % 8;
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    });
    Ok(name)
}

/// Monophonic audio-to-MIDI via autocorrelation pitch tracking.
pub fn audio_to_notes(samples: &[f32], sample_rate: u32, bpm: f64) -> Vec<(f32, f32, u8)> {
    if sample_rate == 0 || sample_rate > 768_000 || !bpm.is_finite() || bpm <= 0.0 {
        return Vec::new();
    }
    let bpm = bpm.clamp(1.0, 1_000.0);
    let window = 2048usize;
    let hop = 1024usize;
    let frames_per_beat = sample_rate as f64 * 60.0 / bpm;
    let mut notes: Vec<(f32, f32, u8)> = Vec::new();
    let mut pos = 0;
    while pos + window <= samples.len() / 2 {
        let frame: Vec<f32> = (0..window).map(|i| clean(samples[(pos + i) * 2])).collect();
        let rms = (frame.iter().map(|s| s * s).sum::<f32>() / window as f32).sqrt();
        if rms > 0.02 {
            let min_lag = (sample_rate as usize / 1000).max(1);
            let max_lag = sample_rate as usize / 50;
            let mut best_lag = 0;
            let mut best = f32::MIN;
            for lag in min_lag..max_lag.min(window / 2) {
                let mut corr = 0.0f32;
                for i in 0..window - lag {
                    corr += frame[i] * frame[i + lag];
                }
                if corr > best {
                    best = corr;
                    best_lag = lag;
                }
            }
            if best_lag > 0 {
                let freq = sample_rate as f32 / best_lag as f32;
                let note = (69.0 + 12.0 * (freq / 440.0).log2())
                    .round()
                    .clamp(0.0, 127.0) as u8;
                let start = (pos as f64 / frames_per_beat) as f32;
                let len = (hop as f64 / frames_per_beat) as f32;
                if let Some(last) = notes.last_mut() {
                    if last.2 == note && (last.0 + last.1 - start).abs() < 0.01 {
                        last.1 += len;
                        pos += hop;
                        continue;
                    }
                }
                notes.push((start, len, note));
            }
        }
        pos += hop;
    }
    notes
}

/// Minimal MusicXML 3.1 score-partwise export.
pub type ScoreTrack = (String, Vec<(f32, f32, u8)>);

pub fn notes_to_musicxml(tracks: &[ScoreTrack], bpm: f64) -> String {
    fn xml_escape(s: &str) -> String {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&apos;")
    }
    let steps = ["C", "C", "D", "D", "E", "F", "F", "G", "G", "A", "A", "B"];
    let alters = [0, 1, 0, 1, 0, 0, 1, 0, 1, 0, 1, 0];
    let mut xml = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<score-partwise version=\"3.1\">\n<part-list>\n");
    for (i, (name, _)) in tracks.iter().enumerate() {
        xml += &format!(
            "<score-part id=\"P{}\"><part-name>{}</part-name></score-part>\n",
            i + 1,
            xml_escape(name)
        );
    }
    xml += "</part-list>\n";
    for (i, (_name, notes)) in tracks.iter().enumerate() {
        xml += &format!("<part id=\"P{}\"><measure number=\"1\">\n", i + 1);
        let bpm = if bpm.is_finite() && bpm > 0.0 {
            bpm.clamp(1.0, 1_000.0)
        } else {
            120.0
        };
        xml += &format!("<attributes><divisions>4</divisions><key><fifths>0</fifths></key><time><beats>4</beats><beat-type>4</beat-type></time><clef><sign>G</sign><line>2</line></clef></attributes>\n<direction><sound tempo=\"{bpm:.0}\"/></direction>\n");
        let mut sorted: Vec<(f32, f32, u8)> = notes
            .iter()
            .copied()
            .filter(|(start, len, _)| start.is_finite() && len.is_finite())
            .collect();
        sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut cursor = 0i64;
        for (start, len, note) in sorted {
            let note = note.min(127);
            // Tick positions saturate: an absurd start beat must not
            // overflow the cursor arithmetic.
            let start_ticks = (((start.max(0.0) as f64) * 4.0).round() as i64).min(4_000_000);
            let duration = ((len.max(0.0) * 4.0).round() as i64).clamp(1, 4_000_000);
            if start_ticks > cursor {
                xml += &format!(
                    "<forward><duration>{}</duration></forward>\n",
                    start_ticks - cursor
                );
                cursor = start_ticks;
            } else if start_ticks < cursor {
                xml += &format!(
                    "<backup><duration>{}</duration></backup>\n",
                    cursor - start_ticks
                );
                cursor = start_ticks;
            }
            let step = steps[(note % 12) as usize];
            let alter = alters[(note % 12) as usize];
            let octave = note / 12 - 1;
            xml += "<note><pitch>";
            xml += &format!("<step>{step}</step>");
            if alter != 0 {
                xml += &format!("<alter>{alter}</alter>");
            }
            xml += &format!(
                "<octave>{octave}</octave></pitch><duration>{duration}</duration></note>\n"
            );
            cursor += duration;
        }
        xml += "</measure></part>\n";
    }
    xml += "</score-partwise>\n";
    xml
}

#[cfg(test)]
mod audio_tests {
    #[test]
    fn detects_440() {
        let sr = 44100;
        let samples: Vec<f32> = (0..sr)
            .flat_map(|i| {
                let s = (i as f32 * 440.0 * std::f32::consts::TAU / sr as f32).sin() * 0.5;
                [s, s]
            })
            .collect();
        let notes = super::audio_to_notes(&samples, sr, 120.0);
        assert!(notes.iter().any(|n| n.2 == 69), "{notes:?}");
        let xml = super::notes_to_musicxml(&[("Lead".into(), notes)], 120.0);
        assert!(xml.contains("<score-partwise"));
    }
}

/// Render notes through a DLS/SF2 soundfont (fluidsynth-rs, pure Rust).
pub fn render_soundfont(
    notes: &[Note],
    font_bytes: &[u8],
    bpm: f64,
    sample_rate: u32,
    total_beats: f64,
) -> Option<Vec<f32>> {
    let frames = render_frames(bpm, sample_rate, total_beats)?;
    let settings = fluidsynth_rs::Settings {
        sample_rate: sample_rate.clamp(1_000, 192_000) as f32,
        ..Default::default()
    };
    let mut synth = fluidsynth_rs::Synth::new(settings);
    synth.load_soundfont(font_bytes).ok()?;
    let frames_per_beat = sample_rate as f64 * 60.0 / bpm;
    let mut events: Vec<(usize, bool, u8, u8, u8)> = Vec::new();
    for n in notes.iter().take(262_144) {
        if !n.start_beat.is_finite() || !n.length_beats.is_finite() || n.length_beats <= 0.0 {
            continue;
        }
        let end_beat = n.start_beat + n.length_beats;
        if end_beat <= 0.0 {
            continue;
        }
        let start_beat = n.start_beat.max(0.0);
        events.push((
            ((start_beat * frames_per_beat) as usize).min(frames),
            true,
            n.channel.min(15),
            n.pitch.min(127),
            n.velocity.min(127),
        ));
        events.push((
            ((end_beat * frames_per_beat) as usize).min(frames),
            false,
            n.channel.min(15),
            n.pitch.min(127),
            0,
        ));
    }
    events.sort_by_key(|e| e.0);
    let mut out = vec![0.0f32; frames * 2];
    let mut pos = 0usize;
    for (at, on, channel, pitch, velocity) in events {
        let at = at.min(frames);
        if at > pos {
            synth.render(&mut out[pos * 2..at * 2]);
            pos = at;
        }
        if on {
            let _ = synth.note_on(channel, pitch, velocity);
        } else {
            let _ = synth.note_off(channel, pitch);
        }
    }
    if pos < frames {
        synth.render(&mut out[pos * 2..]);
    }
    for sample in &mut out {
        *sample = clean(*sample);
    }
    Some(out)
}

/// A real-time input event from a MIDI controller. Channels are 0-based
/// (0..=15), matching the rest of this crate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MidiInputEvent {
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
    ProgramChange {
        channel: u8,
        program: u8,
    },
    PitchBend {
        channel: u8,
        value: u16,
    },
    ChannelPressure {
        channel: u8,
        pressure: u8,
    },
    PolyAftertouch {
        channel: u8,
        pitch: u8,
        pressure: u8,
    },
}

impl MidiInputEvent {
    pub fn channel(&self) -> u8 {
        match *self {
            MidiInputEvent::NoteOn { channel, .. }
            | MidiInputEvent::NoteOff { channel, .. }
            | MidiInputEvent::ControlChange { channel, .. }
            | MidiInputEvent::ProgramChange { channel, .. }
            | MidiInputEvent::PitchBend { channel, .. }
            | MidiInputEvent::ChannelPressure { channel, .. }
            | MidiInputEvent::PolyAftertouch { channel, .. } => channel,
        }
    }
}

/// Parse one raw MIDI message (as delivered by midir) into an input event.
/// Note-on with velocity 0 becomes note-off. System messages (clock,
/// SysEx, active sensing, …) and malformed/truncated messages return
/// `None`. Pure; no hardware needed.
pub fn parse_midi_message(bytes: &[u8]) -> Option<MidiInputEvent> {
    let status = *bytes.first()?;
    let channel = status & 0x0f;
    let data = |i: usize| bytes.get(i).copied().filter(|b| b < &0x80);
    Some(match status & 0xf0 {
        0x80 => MidiInputEvent::NoteOff {
            channel,
            pitch: data(1)?,
            velocity: data(2)?,
        },
        0x90 => {
            let (pitch, velocity) = (data(1)?, data(2)?);
            if velocity == 0 {
                MidiInputEvent::NoteOff {
                    channel,
                    pitch,
                    velocity: 0,
                }
            } else {
                MidiInputEvent::NoteOn {
                    channel,
                    pitch,
                    velocity,
                }
            }
        }
        0xa0 => MidiInputEvent::PolyAftertouch {
            channel,
            pitch: data(1)?,
            pressure: data(2)?,
        },
        0xb0 => MidiInputEvent::ControlChange {
            channel,
            controller: data(1)?,
            value: data(2)?,
        },
        0xc0 => MidiInputEvent::ProgramChange {
            channel,
            program: data(1)?,
        },
        0xd0 => MidiInputEvent::ChannelPressure {
            channel,
            pressure: data(1)?,
        },
        0xe0 => MidiInputEvent::PitchBend {
            channel,
            value: (data(1)? as u16) | ((data(2)? as u16) << 7),
        },
        _ => return None,
    })
}

/// Route input events to tracks. `track_channels[i]` is the 0-based MIDI
/// channel track `i` listens on, or `None` for omni (first such track is
/// the armed fallback). An event goes to every track matching its channel;
/// if none match, it goes to the first omni track if one exists, otherwise
/// it is dropped. Returns `(track_index, event)` pairs in input order.
pub fn route_events(
    events: &[MidiInputEvent],
    track_channels: &[Option<u8>],
) -> Vec<(usize, MidiInputEvent)> {
    let omni = track_channels.iter().position(|c| c.is_none());
    let mut out = Vec::new();
    for &event in events {
        let mut matched = false;
        for (i, &want) in track_channels.iter().enumerate() {
            if want == Some(event.channel()) {
                out.push((i, event));
                matched = true;
            }
        }
        if !matched {
            if let Some(i) = omni {
                out.push((i, event));
            }
        }
    }
    out
}

/// Live MIDI input from a controller (midir). Events parsed on midir's
/// callback thread are queued over an mpsc channel; call
/// [`MidiInputListener::poll_events`] from the UI/audio-prep thread.
/// Dropping the listener closes the port.
pub struct MidiInputListener {
    port_name: String,
    rx: std::sync::mpsc::Receiver<MidiInputEvent>,
    raw_rx: std::sync::mpsc::Receiver<Vec<u8>>,
    // Kept alive for the connection; dropping it disconnects.
    _conn: midir::MidiInputConnection<()>,
}

impl MidiInputListener {
    /// Open the first input port, or the first whose name contains
    /// `name_contains` (case-insensitive) when given.
    pub fn open(name_contains: Option<&str>) -> Result<Self, String> {
        let input = midir::MidiInput::new("alkali").map_err(|e| e.to_string())?;
        let ports = input.ports();
        let port = ports
            .iter()
            .find(|p| match name_contains {
                None => true,
                Some(needle) => input
                    .port_name(p)
                    .map(|n| n.to_lowercase().contains(&needle.to_lowercase()))
                    .unwrap_or(false),
            })
            .ok_or("no matching MIDI input ports")?;
        let port_name = input.port_name(port).unwrap_or_default();
        let (tx, rx) = std::sync::mpsc::channel();
        let (raw_tx, raw_rx) = std::sync::mpsc::channel::<Vec<u8>>();
        let conn = input
            .connect(
                port,
                "alkali-input",
                move |_stamp, bytes, _| {
                    // System-common / real-time bytes (clock 0xF8, start
                    // 0xFA, MTC quarter-frame 0xF1, SysEx, ...) are queued
                    // raw for sync chase; channel messages are parsed.
                    if bytes.first().is_some_and(|b| *b >= 0xf0) {
                        let _ = raw_tx.send(bytes.to_vec());
                    } else if let Some(event) = parse_midi_message(bytes) {
                        let _ = tx.send(event);
                    }
                },
                (),
            )
            .map_err(|e| e.to_string())?;
        Ok(Self {
            port_name,
            rx,
            raw_rx,
            _conn: conn,
        })
    }

    pub fn port_name(&self) -> &str {
        &self.port_name
    }

    /// Drain all queued events without blocking.
    pub fn poll_events(&self) -> Vec<MidiInputEvent> {
        self.rx.try_iter().collect()
    }

    /// Drain queued raw system messages (status >= 0xF0: MIDI clock,
    /// start/stop/continue, MTC quarter-frames, SysEx) without blocking,
    /// one Vec per received message.
    pub fn poll_raw(&self) -> Vec<Vec<u8>> {
        self.raw_rx.try_iter().collect()
    }

    /// As [`poll_raw`](Self::poll_raw), flattened into one byte stream
    /// suitable for clock/MTC chase parsers.
    pub fn poll_system_bytes(&self) -> Vec<u8> {
        self.raw_rx.try_iter().flatten().collect()
    }
}

// ---------------------------------------------------------------------
// MIDI output: clock / MTC generation and thru encoding
// ---------------------------------------------------------------------

/// Real-time transport bytes.
pub const MIDI_CLOCK: u8 = 0xf8;
pub const MIDI_START: u8 = 0xfa;
pub const MIDI_CONTINUE: u8 = 0xfb;
pub const MIDI_STOP: u8 = 0xfc;

/// Encode a parsed input event back to wire bytes (MIDI thru).
pub fn encode_midi_event(event: &MidiInputEvent) -> Vec<u8> {
    use MidiInputEvent as E;
    let ch = event.channel() & 0x0f;
    match *event {
        E::NoteOn {
            pitch, velocity, ..
        } => vec![0x90 | ch, pitch & 0x7f, velocity & 0x7f],
        E::NoteOff {
            pitch, velocity, ..
        } => vec![0x80 | ch, pitch & 0x7f, velocity & 0x7f],
        E::ControlChange {
            controller, value, ..
        } => vec![0xb0 | ch, controller & 0x7f, value & 0x7f],
        E::ProgramChange { program, .. } => vec![0xc0 | ch, program & 0x7f],
        E::PitchBend { value, .. } => {
            let v = value.min(16_383);
            vec![0xe0 | ch, (v & 0x7f) as u8, (v >> 7) as u8]
        }
        E::ChannelPressure { pressure, .. } => vec![0xd0 | ch, pressure & 0x7f],
        E::PolyAftertouch {
            pitch, pressure, ..
        } => vec![0xa0 | ch, pitch & 0x7f, pressure & 0x7f],
    }
}

/// MTC rate code for the hour byte: 24=0, 25=1, 29.97 drop=2, 30=3.
pub fn mtc_rate_code(fps: f64) -> u8 {
    if !fps.is_finite() {
        1 // 25 fps default, matching mtc_parts
    } else if fps < 24.5 {
        0
    } else if fps < 27.0 {
        1
    } else if fps < 29.99 {
        2
    } else {
        3
    }
}

fn mtc_parts(seconds: f64, fps: f64) -> (u8, u8, u8, u8) {
    let fps = if fps.is_finite() && fps > 0.0 {
        fps.clamp(1.0, 120.0)
    } else {
        25.0
    };
    let seconds = if seconds.is_finite() {
        seconds.clamp(0.0, 86_400.0)
    } else {
        0.0
    };
    let total_frames = (seconds * fps).floor() as u64;
    let frames_per_sec = fps.round().max(1.0) as u64;
    let ff = (total_frames % frames_per_sec) as u8;
    let total_secs = total_frames / frames_per_sec;
    let ss = (total_secs % 60) as u8;
    let mm = ((total_secs / 60) % 60) as u8;
    let hh = ((total_secs / 3600) % 24) as u8;
    (hh, mm, ss, ff)
}

/// One MTC quarter-frame message (`F1 nn`) for `piece` 0..=7 at the
/// given time/rate. Pieces cycle low/high nibbles of frames, seconds,
/// minutes, hours (with the rate code in the top hour piece).
pub fn mtc_quarter_frame(seconds: f64, fps: f64, piece: u8) -> [u8; 2] {
    let (hh, mm, ss, ff) = mtc_parts(seconds, fps);
    let values = [
        ff & 0x0f,
        ff >> 4,
        ss & 0x0f,
        ss >> 4,
        mm & 0x0f,
        mm >> 4,
        hh & 0x0f,
        (hh >> 4) | (mtc_rate_code(fps) << 1),
    ];
    let piece = piece & 0x07;
    [0xf1, (piece << 4) | values[piece as usize]]
}

/// MTC full-frame SysEx (locate/trigger): `F0 7F 7F 01 01 hr mn sc fr F7`
/// with the rate code packed into the hour byte.
pub fn mtc_full_frame(seconds: f64, fps: f64) -> [u8; 10] {
    let (hh, mm, ss, ff) = mtc_parts(seconds, fps);
    [
        0xf0,
        0x7f,
        0x7f,
        0x01,
        0x01,
        hh | (mtc_rate_code(fps) << 5),
        mm,
        ss,
        ff,
        0xf7,
    ]
}

/// How many 24-ppqn clock ticks are due at `beat` (floor).
pub fn clock_ticks_due(beat: f64) -> i64 {
    (beat.max(0.0) * 24.0).floor() as i64
}

/// A held-open MIDI output connection (midir). Dropping it closes the
/// port. Used for clock/MTC generation and thru routing to the
/// user-selected output port.
pub struct MidiOut {
    port_name: String,
    conn: midir::MidiOutputConnection,
}

impl MidiOut {
    /// Open the first output port, or the first whose name contains
    /// `name_contains` (case-insensitive) when given. An exact name
    /// match wins over a substring match.
    pub fn open(name_contains: Option<&str>) -> Result<Self, String> {
        let out = midir::MidiOutput::new("alkali").map_err(|e| e.to_string())?;
        let ports = out.ports();
        let named: Vec<(String, &midir::MidiOutputPort)> = ports
            .iter()
            .map(|p| (out.port_name(p).unwrap_or_default(), p))
            .collect();
        let chosen = match name_contains {
            None => named.first(),
            Some(needle) => named.iter().find(|(name, _)| name == needle).or_else(|| {
                named
                    .iter()
                    .find(|(name, _)| name.to_lowercase().contains(&needle.to_lowercase()))
            }),
        }
        .ok_or("no matching MIDI output ports")?;
        let port_name = chosen.0.clone();
        let conn = out
            .connect(chosen.1, "alkali-out")
            .map_err(|e| e.to_string())?;
        Ok(Self { port_name, conn })
    }

    pub fn port_name(&self) -> &str {
        &self.port_name
    }

    pub fn send(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.conn.send(bytes).map_err(|e| e.to_string())
    }

    pub fn send_clock(&mut self) -> Result<(), String> {
        self.send(&[MIDI_CLOCK])
    }
    pub fn send_start(&mut self) -> Result<(), String> {
        self.send(&[MIDI_START])
    }
    pub fn send_continue(&mut self) -> Result<(), String> {
        self.send(&[MIDI_CONTINUE])
    }
    pub fn send_stop(&mut self) -> Result<(), String> {
        self.send(&[MIDI_STOP])
    }
}

#[cfg(test)]
mod out_tests {
    use super::*;

    #[test]
    fn thru_encoding_round_trips() {
        for bytes in [
            vec![0x90, 60, 100],
            vec![0x81, 60, 40],
            vec![0xb2, 7, 99],
            vec![0xc3, 12],
            vec![0xe0, 0x00, 0x40],
            vec![0xd1, 55],
            vec![0xa4, 61, 33],
        ] {
            let event = parse_midi_message(&bytes).unwrap();
            assert_eq!(encode_midi_event(&event), bytes);
        }
    }

    #[test]
    fn mtc_quarter_and_full_frame() {
        // 1:02:03:04 at 25 fps = 3723.16 s.
        let secs = 3723.0 + 4.0 / 25.0;
        assert_eq!(mtc_quarter_frame(secs, 25.0, 0), [0xf1, 0x04]);
        assert_eq!(mtc_quarter_frame(secs, 25.0, 2), [0xf1, 0x23]);
        assert_eq!(mtc_quarter_frame(secs, 25.0, 7), [0xf1, 0x72]);
        assert_eq!(
            mtc_full_frame(secs, 25.0),
            [0xf0, 0x7f, 0x7f, 0x01, 0x01, 0x21, 2, 3, 4, 0xf7]
        );
        assert_eq!(mtc_rate_code(24.0), 0);
        assert_eq!(mtc_rate_code(29.97), 2);
        assert_eq!(mtc_rate_code(30.0), 3);
        assert_eq!(clock_ticks_due(1.0), 24);
        assert_eq!(clock_ticks_due(0.5), 12);
    }
}
