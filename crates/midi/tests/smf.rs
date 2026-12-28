use alkali_midi::{parse_smf, MidiEventKind, MidiFile};

const DIV: u16 = 480;

fn vlq(mut value: u32) -> Vec<u8> {
    let mut out = vec![(value & 0x7f) as u8];
    value >>= 7;
    while value > 0 {
        out.push(((value & 0x7f) as u8) | 0x80);
        value >>= 7;
    }
    out.reverse();
    out
}

fn header(format: u16, ntracks: u16, division: u16) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"MThd");
    out.extend_from_slice(&6u32.to_be_bytes());
    out.extend_from_slice(&format.to_be_bytes());
    out.extend_from_slice(&ntracks.to_be_bytes());
    out.extend_from_slice(&division.to_be_bytes());
    out
}

fn smf(format: u16, division: u16, tracks: &[Vec<u8>]) -> Vec<u8> {
    let mut out = header(format, tracks.len() as u16, division);
    for track in tracks {
        out.extend_from_slice(b"MTrk");
        out.extend_from_slice(&(track.len() as u32).to_be_bytes());
        out.extend_from_slice(track);
    }
    out
}

fn ev(delta: u32, bytes: &[u8]) -> Vec<u8> {
    let mut out = vlq(delta);
    out.extend_from_slice(bytes);
    out
}

fn meta(delta: u32, kind: u8, data: &[u8]) -> Vec<u8> {
    let mut body = vec![0xff, kind];
    body.extend_from_slice(&vlq(data.len() as u32));
    body.extend_from_slice(data);
    ev(delta, &body)
}

fn tempo(delta: u32, mpqn: u32) -> Vec<u8> {
    let bytes = mpqn.to_be_bytes();
    meta(delta, 0x51, &bytes[1..])
}

fn eot(delta: u32) -> Vec<u8> {
    meta(delta, 0x2f, &[])
}

fn note_on(delta: u32, channel: u8, pitch: u8, velocity: u8) -> Vec<u8> {
    ev(delta, &[0x90 | channel, pitch, velocity])
}

fn note_off(delta: u32, channel: u8, pitch: u8) -> Vec<u8> {
    ev(delta, &[0x80 | channel, pitch, 0])
}

fn sysex(delta: u32, payload: &[u8]) -> Vec<u8> {
    let mut body = vec![0xf0];
    body.extend_from_slice(&vlq(payload.len() as u32));
    body.extend_from_slice(payload);
    ev(delta, &body)
}

fn track(events: &[Vec<u8>]) -> Vec<u8> {
    events.concat()
}

#[test]
fn parses_format0_note_and_tempo() {
    let track = track(&[
        tempo(0, 500_000),
        note_on(0, 0, 60, 100),
        note_off(DIV as u32, 0, 60),
        eot(0),
    ]);
    let midi = parse_smf(&smf(0, DIV, &[track])).expect("valid format 0 SMF");

    assert_eq!(midi.notes.len(), 1);
    let note = midi.notes[0];
    assert_eq!(note.start_beat, 0.0);
    assert!((note.length_beats - 1.0).abs() < 1e-12);
    assert_eq!(note.pitch, 60);
    assert_eq!(note.velocity, 100);
    assert_eq!(note.channel, 0);
    assert!((midi.tempo_bpm.unwrap() - 120.0).abs() < 1e-9);
    assert!((midi.beats - 1.0).abs() < 1e-12);
}

#[test]
fn parses_format1_multiple_tracks_with_first_tempo_and_max_beats() {
    let lead = track(&[
        tempo(0, 500_000),
        note_on(0, 0, 60, 100),
        note_off(DIV as u32, 0, 60),
        eot(0),
    ]);
    let bass = track(&[
        tempo(0, 1_000_000), // later tempo must be ignored
        note_on(DIV as u32, 0, 72, 90),
        note_off(DIV as u32, 0, 72),
        eot(0),
    ]);

    let midi = parse_smf(&smf(1, DIV, &[lead, bass])).expect("valid format 1 SMF");

    assert_eq!(midi.notes.len(), 2);
    assert_eq!(midi.notes[0].pitch, 60);
    assert_eq!(midi.notes[0].start_beat, 0.0);
    assert!((midi.notes[0].length_beats - 1.0).abs() < 1e-12);
    assert_eq!(midi.notes[1].pitch, 72);
    assert!((midi.notes[1].start_beat - 1.0).abs() < 1e-12);
    assert!((midi.notes[1].length_beats - 1.0).abs() < 1e-12);
    assert_eq!(midi.notes[1].velocity, 90);
    assert!((midi.tempo_bpm.unwrap() - 120.0).abs() < 1e-9);
    assert!((midi.beats - 2.0).abs() < 1e-12);
}

#[test]
fn parses_running_status_note_events() {
    let track = track(&[
        note_on(0, 0, 60, 100), // sets running status 0x90
        ev(240, &[62, 100]),    // running note-on
        ev(240, &[60, 0]),      // running note-off (vel 0)
        ev(0, &[62, 0]),        // running note-off (vel 0)
        eot(0),
    ]);

    let midi = parse_smf(&smf(0, DIV, &[track])).expect("running status SMF");

    assert_eq!(midi.notes.len(), 2);
    let first = midi.notes.iter().find(|n| n.pitch == 60).unwrap();
    assert_eq!(first.start_beat, 0.0);
    assert!((first.length_beats - 1.0).abs() < 1e-12);
    assert_eq!(first.velocity, 100);

    let second = midi.notes.iter().find(|n| n.pitch == 62).unwrap();
    assert!((second.start_beat - 0.5).abs() < 1e-12);
    assert!((second.length_beats - 0.5).abs() < 1e-12);
    assert_eq!(second.velocity, 100);
    assert!((midi.beats - 1.0).abs() < 1e-12);
}

#[test]
fn treats_note_on_velocity_zero_as_note_off() {
    let track = track(&[
        note_on(0, 0, 60, 100),
        note_on(DIV as u32, 0, 60, 0),
        note_on(0, 0, 64, 0), // vel 0 with no active note is ignored
        eot(0),
    ]);

    let midi = parse_smf(&smf(0, DIV, &[track])).expect("valid SMF");

    assert_eq!(midi.notes.len(), 1);
    assert_eq!(midi.notes[0].pitch, 60);
    assert_eq!(midi.notes[0].velocity, 100);
    assert!((midi.notes[0].length_beats - 1.0).abs() < 1e-12);
}

#[test]
fn handles_overlapping_same_pitch_notes() {
    let track = track(&[
        note_on(0, 0, 60, 100),
        note_on(240, 0, 60, 80),
        note_off(240, 0, 60),
        note_off(240, 0, 60),
        eot(0),
    ]);

    let midi = parse_smf(&smf(0, DIV, &[track])).expect("valid SMF");

    assert_eq!(midi.notes.len(), 2);
    assert_eq!(midi.notes[0].pitch, 60);
    assert_eq!(midi.notes[0].start_beat, 0.0);
    assert!((midi.notes[0].length_beats - 1.0).abs() < 1e-12);
    assert_eq!(midi.notes[0].velocity, 100);
    assert_eq!(midi.notes[1].pitch, 60);
    assert!((midi.notes[1].start_beat - 0.5).abs() < 1e-12);
    assert!((midi.notes[1].length_beats - 1.0).abs() < 1e-12);
    assert_eq!(midi.notes[1].velocity, 80);
}

#[test]
fn preserves_multiple_channels_including_channel_9() {
    let track = track(&[
        note_on(0, 0, 60, 100),
        note_on(0, 9, 36, 110),
        note_off(240, 9, 36),
        note_off(240, 0, 60),
        eot(0),
    ]);

    let midi = parse_smf(&smf(0, DIV, &[track])).expect("valid SMF");

    assert_eq!(midi.notes.len(), 2);
    let drums = midi.notes.iter().find(|n| n.channel == 9).unwrap();
    assert_eq!(drums.pitch, 36);
    assert_eq!(drums.velocity, 110);
    assert_eq!(drums.start_beat, 0.0);
    assert!((drums.length_beats - 0.5).abs() < 1e-12);

    let melodic = midi.notes.iter().find(|n| n.channel == 0).unwrap();
    assert_eq!(melodic.pitch, 60);
    assert_eq!(melodic.start_beat, 0.0);
    assert!((melodic.length_beats - 1.0).abs() < 1e-12);
}

#[test]
fn enforces_minimum_note_length_for_zero_length_notes() {
    let track = track(&[note_on(0, 0, 60, 100), note_off(0, 0, 60), eot(0)]);

    let midi = parse_smf(&smf(0, DIV, &[track])).expect("valid SMF");

    assert_eq!(midi.notes.len(), 1);
    assert_eq!(midi.notes[0].start_beat, 0.0);
    assert_eq!(midi.notes[0].length_beats, 0.05);
    assert_eq!(midi.beats, 0.0);
}

#[test]
fn decodes_multi_byte_vlq_deltas() {
    assert_eq!(vlq(16_384), [0x81, 0x80, 0x00]);
    assert_eq!(vlq(480), [0x83, 0x60]);

    let track = track(&[
        note_on(0, 0, 60, 100),
        note_off(16_384, 0, 60),
        note_on(0, 0, 62, 100),
        note_off(480, 0, 62),
        eot(0),
    ]);

    let midi = parse_smf(&smf(0, DIV, &[track])).expect("valid SMF");

    assert_eq!(midi.notes.len(), 2);
    let first = midi.notes.iter().find(|n| n.pitch == 60).unwrap();
    assert_eq!(first.start_beat, 0.0);
    assert!((first.length_beats - 16_384.0 / DIV as f64).abs() < 1e-9);

    let second = midi.notes.iter().find(|n| n.pitch == 62).unwrap();
    assert!((second.start_beat - 16_384.0 / DIV as f64).abs() < 1e-9);
    assert!((second.length_beats - 1.0).abs() < 1e-12);
    assert!((midi.beats - 16_864.0 / DIV as f64).abs() < 1e-9);
}

#[test]
fn skips_sysex_and_meta_events_while_accumulating_ticks() {
    let track = track(&[
        tempo(0, 500_000),
        meta(0, 0x01, b"alkali"),
        note_on(0, 0, 60, 100),
        meta(120, 0x03, b"track name"),
        sysex(0, &[0x7e, 0x7f, 0x09, 0x01, 0xf7]),
        ev(0, &[0xf7, 0x02, 0xde, 0xad]), // escape sysex
        note_off(360, 0, 60),
        eot(0),
    ]);

    let midi = parse_smf(&smf(0, DIV, &[track])).expect("valid SMF");

    assert_eq!(midi.notes.len(), 1);
    let note = midi.notes[0];
    assert_eq!(note.pitch, 60);
    assert_eq!(note.start_beat, 0.0);
    assert!((note.length_beats - 1.0).abs() < 1e-12);
    assert!((midi.tempo_bpm.unwrap() - 120.0).abs() < 1e-9);
    assert!((midi.beats - 480.0 / DIV as f64).abs() < 1e-12);
}

#[test]
fn sorts_notes_by_start_beat() {
    let track = track(&[
        note_on(0, 0, 60, 100),
        note_on(240, 0, 62, 100),
        note_off(240, 0, 62), // pushed first, starts later
        note_off(240, 0, 60), // pushed second, starts earlier
        eot(0),
    ]);

    let midi = parse_smf(&smf(0, DIV, &[track])).expect("valid SMF");

    assert_eq!(midi.notes.len(), 2);
    assert_eq!(midi.notes[0].pitch, 60);
    assert_eq!(midi.notes[0].start_beat, 0.0);
    assert!((midi.notes[0].length_beats - 1.5).abs() < 1e-12);
    assert_eq!(midi.notes[1].pitch, 62);
    assert!((midi.notes[1].start_beat - 0.5).abs() < 1e-12);
    assert!((midi.notes[1].length_beats - 0.5).abs() < 1e-12);
}

#[test]
fn returns_defaults_when_no_tracks() {
    let bytes = header(0, 0, DIV);
    let midi: MidiFile = parse_smf(&bytes).expect("header-only SMF");

    assert!(midi.notes.is_empty());
    assert_eq!(midi.tempo_bpm, None);
    assert_eq!(midi.beats, 0.0);
}

#[test]
fn rejects_bad_magic_and_short_headers() {
    let valid = smf(
        0,
        DIV,
        &[track(&[
            note_on(0, 0, 60, 100),
            note_off(DIV as u32, 0, 60),
            eot(0),
        ])],
    );

    assert!(parse_smf(&[]).is_none());
    assert!(parse_smf(b"MThd").is_none());
    assert!(parse_smf(&valid[..10]).is_none());
    assert!(parse_smf(&valid[..13]).is_none());

    let mut bad_magic = valid.clone();
    bad_magic[0] = b'X';
    assert!(parse_smf(&bad_magic).is_none());
}

#[test]
fn rejects_invalid_division() {
    assert!(parse_smf(&header(0, 0, 0)).is_none());
    assert!(parse_smf(&header(0, 0, 0x8000)).is_none());
    assert!(parse_smf(&header(0, 0, 0xffff)).is_none());
    assert!(parse_smf(&header(0, 0, 0x7fff)).is_some());
}

#[test]
fn rejects_truncated_tracks_events_and_vlq() {
    // Track chunk declares more bytes than exist.
    let mut truncated_track = header(0, 1, DIV);
    truncated_track.extend_from_slice(b"MTrk");
    truncated_track.extend_from_slice(&10u32.to_be_bytes());
    truncated_track.extend_from_slice(&[0x00, 0x90, 60]);
    assert!(parse_smf(&truncated_track).is_none());

    // Note-on missing its velocity byte.
    let missing_velocity = track(&[ev(0, &[0x90, 60]), eot(0)]);
    assert!(parse_smf(&smf(0, DIV, &[missing_velocity])).is_none());

    // Delta VLQ ends mid-number.
    assert!(parse_smf(&smf(0, DIV, &[vec![0x81]])).is_none());

    // Meta length VLQ ends mid-number.
    let truncated_meta_len = track(&[ev(0, &[0xff, 0x01, 0x81])]);
    assert!(parse_smf(&smf(0, DIV, &[truncated_meta_len])).is_none());

    // Tempo meta declares 3 payload bytes but only 1 remains.
    let truncated_tempo = track(&[ev(0, &[0xff, 0x51, 0x03, 0x07])]);
    assert!(parse_smf(&smf(0, DIV, &[truncated_tempo])).is_none());

    // Meta payload shorter than declared length.
    let truncated_meta_payload = track(&[ev(0, &[0xff, 0x01, 0x05, b'A', b'B'])]);
    assert!(parse_smf(&smf(0, DIV, &[truncated_meta_payload])).is_none());

    // Sysex payload shorter than declared length.
    let truncated_sysex_payload = track(&[ev(0, &[0xf0, 0x04, 0x7e])]);
    assert!(parse_smf(&smf(0, DIV, &[truncated_sysex_payload])).is_none());
}

#[test]
fn preserves_channel_events_sysex_and_all_tempos() {
    let track = track(&[
        tempo(0, 500_000), // 120 BPM at beat 0
        ev(0, &[0xb0, 7, 100]),
        note_on(0, 0, 60, 100),
        ev(0, &[0xc0, 5]),
        ev(240, &[0xe0, 0x00, 0x40]), // pitch bend center at beat 0.5
        sysex(0, &[0x7e, 0x7f, 0x09, 0x01, 0xf7]),
        ev(0, &[0xd1, 77]),
        ev(0, &[0xa2, 64, 33]),
        tempo(0, 1_000_000), // 60 BPM at beat 0.5
        note_off(240, 0, 60),
        eot(0),
    ]);
    let midi = parse_smf(&smf(0, DIV, &[track])).expect("valid format 0 SMF");

    assert_eq!(midi.notes.len(), 1);
    assert_eq!(midi.notes[0].pitch, 60);
    assert!((midi.notes[0].length_beats - 1.0).abs() < 1e-12);

    assert!((midi.tempo_bpm.unwrap() - 120.0).abs() < 1e-9);
    assert_eq!(midi.tempo_map.len(), 2);
    assert!((midi.tempo_map[0].0 - 0.0).abs() < 1e-12);
    assert!((midi.tempo_map[0].1 - 120.0).abs() < 1e-9);
    assert!((midi.tempo_map[1].0 - 0.5).abs() < 1e-12);
    assert!((midi.tempo_map[1].1 - 60.0).abs() < 1e-9);

    assert_eq!(midi.events.len(), 6);
    for pair in midi.events.windows(2) {
        assert!(pair[0].beat <= pair[1].beat);
    }
    assert!(midi.events.iter().any(|e| e.beat == 0.0
        && e.channel == 0
        && e.kind
            == MidiEventKind::ControlChange {
                controller: 7,
                value: 100
            }));
    assert!(midi.events.iter().any(|e| e.beat == 0.0
        && e.channel == 0
        && e.kind == MidiEventKind::ProgramChange { program: 5 }));
    assert!(midi.events.iter().any(|e| e.beat == 0.5
        && e.channel == 0
        && e.kind == MidiEventKind::PitchBend { value: 8192 }));
    assert!(midi.events.iter().any(|e| e.beat == 0.5
        && e.kind
            == MidiEventKind::SysEx {
                data: vec![0x7e, 0x7f, 0x09, 0x01, 0xf7],
            }));
    assert!(midi.events.iter().any(|e| e.beat == 0.5
        && e.channel == 1
        && e.kind == MidiEventKind::ChannelPressure { pressure: 77 }));
    assert!(midi.events.iter().any(|e| e.beat == 0.5
        && e.channel == 2
        && e.kind
            == MidiEventKind::PolyAftertouch {
                pitch: 64,
                pressure: 33
            }));
}

#[test]
fn parses_running_status_controller_changes() {
    let track = track(&[
        ev(0, &[0xb3, 7, 100]), // sets running status 0xB3 (channel 3)
        ev(120, &[10, 64]),     // running CC10
        ev(120, &[7, 90]),      // running CC7
        eot(0),
    ]);
    let midi = parse_smf(&smf(0, DIV, &[track])).expect("running status CC SMF");

    assert!(midi.notes.is_empty());
    assert_eq!(midi.events.len(), 3);
    assert!(midi.events[0].beat == 0.0);
    assert!(
        midi.events[0].kind
            == MidiEventKind::ControlChange {
                controller: 7,
                value: 100
            }
    );
    assert!((midi.events[1].beat - 0.25).abs() < 1e-12);
    assert!(
        midi.events[1].kind
            == MidiEventKind::ControlChange {
                controller: 10,
                value: 64
            }
    );
    assert!((midi.events[2].beat - 0.5).abs() < 1e-12);
    assert!(
        midi.events[2].kind
            == MidiEventKind::ControlChange {
                controller: 7,
                value: 90
            }
    );
    assert!(midi.events.iter().all(|e| e.channel == 3));
}

#[test]
fn rejects_truncated_channel_event_payloads() {
    for bytes in [
        vec![0xb0, 7],    // CC missing value
        vec![0xe0, 0x00], // pitch bend missing MSB
        vec![0xa0, 60],   // poly aftertouch missing pressure
        vec![0xc0],       // program change missing program
        vec![0xd0],       // channel pressure missing pressure
    ] {
        assert!(parse_smf(&smf(0, DIV, &[ev(0, &bytes)])).is_none());
    }
}

#[test]
fn rejects_unknown_status_and_missing_running_status() {
    let unknown_status = track(&[ev(0, &[0xf1, 0x00]), eot(0)]);
    assert!(parse_smf(&smf(0, DIV, &[unknown_status])).is_none());

    let missing_running = track(&[ev(0, &[60, 100]), eot(0)]);
    assert!(parse_smf(&smf(0, DIV, &[missing_running])).is_none());
}
