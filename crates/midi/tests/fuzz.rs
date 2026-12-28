use std::panic::{catch_unwind, AssertUnwindSafe};

use alkali_midi::{parse_smf, MidiFile};

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed)
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: u32) -> u32 {
        (self.next() as u32) % n
    }
    fn byte(&mut self) -> u8 {
        self.next() as u8
    }
    fn bool(&mut self) -> bool {
        self.next() & 1 != 0
    }
}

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

fn multi_track_fixture() -> Vec<u8> {
    let t0 = track(&[
        tempo(0, 500_000),
        meta(0, 0x03, b"lead"),
        note_on(0, 0, 60, 100),
        sysex(0, &[0x7e, 0x7f, 0x09, 0x01, 0xf7]),
        ev(0, &[0xf7, 0x02, 0xde, 0xad]),
        meta(120, 0x01, b"text"),
        note_off(360, 0, 60),
        eot(0),
    ]);
    let t1 = track(&[
        note_on(0, 1, 67, 90),
        ev(240, &[69, 80]), // running status
        ev(240, &[67, 0]),
        ev(0, &[69, 0]),
        eot(0),
    ]);
    let t2 = track(&[
        tempo(0, 1_000_000), // later tempo is ignored
        note_on(0, 9, 36, 110),
        note_off(240, 9, 36),
        ev(0, &[0x91, 50, 70]),
        note_off(480, 1, 50),
        eot(0),
    ]);
    smf(1, 480, &[t0, t1, t2])
}

fn assert_midi_invariants(midi: &MidiFile, ctx: &str) {
    assert!(
        midi.beats.is_finite() && midi.beats >= 0.0,
        "{ctx}: invalid beats {}",
        midi.beats
    );
    if let Some(bpm) = midi.tempo_bpm {
        assert!(bpm.is_finite() && bpm > 0.0, "{ctx}: invalid tempo {bpm}");
    }
    for pair in midi.notes.windows(2) {
        assert!(
            pair[0].start_beat <= pair[1].start_beat,
            "{ctx}: notes unsorted: {} > {}",
            pair[0].start_beat,
            pair[1].start_beat
        );
    }
    for note in &midi.notes {
        assert!(
            note.start_beat.is_finite() && note.start_beat >= 0.0,
            "{ctx}: invalid start {}",
            note.start_beat
        );
        assert!(
            note.length_beats.is_finite() && note.length_beats >= 0.05,
            "{ctx}: invalid length {}",
            note.length_beats
        );
        assert!(note.channel <= 15, "{ctx}: channel {}", note.channel);
        assert!(note.velocity > 0, "{ctx}: zero velocity note");
    }
    for event in &midi.events {
        assert!(
            event.beat.is_finite() && event.beat >= 0.0,
            "{ctx}: invalid event beat {}",
            event.beat
        );
        assert!(
            event.channel <= 15,
            "{ctx}: event channel {}",
            event.channel
        );
    }
    for &(beat, bpm) in &midi.tempo_map {
        assert!(
            beat.is_finite() && beat >= 0.0,
            "{ctx}: invalid tempo beat {beat}"
        );
        assert!(bpm.is_finite() && bpm > 0.0, "{ctx}: invalid tempo {bpm}");
    }
}

fn check_no_panic(bytes: &[u8], ctx: &str) {
    let result = catch_unwind(AssertUnwindSafe(|| parse_smf(bytes)))
        .unwrap_or_else(|_| panic!("parse_smf panicked on {ctx}"));
    if let Some(midi) = result {
        assert_midi_invariants(&midi, ctx);
    }
}

#[test]
fn parse_smf_never_panics_on_random_truncated_and_mutated_inputs() {
    let valid = multi_track_fixture();
    let baseline = parse_smf(&valid).expect("multi-track fixture must parse");
    assert_midi_invariants(&baseline, "fixture");

    for len in 0..=valid.len() {
        check_no_panic(&valid[..len], &format!("truncated to {len}"));
    }

    for idx in 0..valid.len() {
        for mask in [0x01u8, 0x80, 0xff] {
            let mut mutated = valid.clone();
            mutated[idx] ^= mask;
            check_no_panic(&mutated, &format!("byte {idx} xor {mask:#x}"));
        }
    }

    let mut rng = Rng::new(0x243f_6a88_85a3_08d3);
    for case in 0..300 {
        let len = rng.below(300) as usize;
        let bytes: Vec<u8> = (0..len).map(|_| rng.byte()).collect();
        check_no_panic(&bytes, &format!("random case {case}"));

        // Also seed MThd + a valid 6-byte header with random body bytes so
        // the track/event walker is exercised.
        let mut seeded = header(
            rng.below(2) as u16,
            1 + rng.below(3) as u16,
            1 + rng.below(0x7ffe) as u16,
        );
        let body_len = rng.below(200) as usize;
        seeded.extend((0..body_len).map(|_| rng.byte()));
        check_no_panic(&seeded, &format!("seeded random case {case}"));
    }
}

#[test]
fn parse_smf_large_vlq_delta_overflow_regression() {
    let mut events = Vec::new();
    // Delta u32::MAX then note-on, followed by delta 1 note-off: tick += 1
    // overflows u32 in debug builds.
    events.extend_from_slice(&[0x8f, 0xff, 0xff, 0xff, 0x7f, 0x90, 60, 100]);
    events.extend_from_slice(&[0x01, 0x80, 60, 0]);
    events.extend_from_slice(&[0x00, 0xff, 0x2f, 0x00]);
    let parsed = parse_smf(&smf(0, 480, &[events]));
    if let Some(midi) = parsed {
        assert_midi_invariants(&midi, "large delta");
    }
}

type ExpectedNote = (f64, f64, u8, u8, u8);

fn generated_smf_case(rng: &mut Rng) -> (Vec<u8>, Vec<ExpectedNote>, Option<f64>, f64) {
    let ppqs = [96u16, 120, 240, 480, 960, 1000];
    let ppq = ppqs[rng.below(ppqs.len() as u32) as usize];
    let format = rng.below(2) as u16;
    let ntracks = if format == 0 {
        1
    } else {
        1 + rng.below(2) as usize
    };
    let include_tempo = rng.bool();
    let mpqn = [250_000u32, 400_000, 500_000, 600_000, 1_000_000][rng.below(5) as usize];

    let mut tracks = Vec::new();
    let mut expected = Vec::new();
    let mut beats = 0.0f64;

    for track_idx in 0..ntracks {
        let mut events = Vec::new();
        let mut tick = 0u32;
        if track_idx == 0 && include_tempo {
            events.push(tempo(0, mpqn));
        }
        let note_count = rng.below(8) as usize;
        for _ in 0..note_count {
            let gap = if rng.bool() { rng.below(481) } else { 0 };
            let pitch = rng.below(128) as u8;
            let channel = rng.below(16) as u8;
            let velocity = 1 + rng.below(127) as u8;
            events.push(note_on(gap, channel, pitch, velocity));
            tick = tick.saturating_add(gap);
            let start_tick = tick;
            let duration = if rng.below(5) == 0 { 0 } else { rng.below(961) };
            events.push(note_off(duration, channel, pitch));
            tick = tick.saturating_add(duration);
            expected.push((
                start_tick as f64 / ppq as f64,
                (duration as f64 / ppq as f64).max(0.05),
                pitch,
                velocity,
                channel,
            ));
        }
        events.push(eot(0));
        beats = beats.max(tick as f64 / ppq as f64);
        tracks.push(track(&events));
    }

    expected.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    let tempo_bpm = include_tempo.then_some(60_000_000.0 / mpqn as f64);
    (smf(format, ppq, &tracks), expected, tempo_bpm, beats)
}

#[test]
fn parse_smf_roundtrips_random_generated_format_0_and_1_notes() {
    let mut rng = Rng::new(0x1319_8a2e_0370_7344);
    for case in 0..150 {
        let (bytes, expected, expected_tempo, expected_beats) = generated_smf_case(&mut rng);
        let midi =
            parse_smf(&bytes).unwrap_or_else(|| panic!("case {case}: generated SMF rejected"));
        assert_midi_invariants(&midi, &format!("generated case {case}"));

        assert_eq!(midi.notes.len(), expected.len(), "case {case}");
        for (idx, (actual, (start, length, pitch, velocity, channel))) in
            midi.notes.iter().zip(&expected).enumerate()
        {
            assert!(
                (actual.start_beat - start).abs() <= 1e-9,
                "case {case} note {idx}: start {} vs {start}",
                actual.start_beat
            );
            assert!(
                (actual.length_beats - length).abs() <= 1e-9,
                "case {case} note {idx}: length {} vs {length}",
                actual.length_beats
            );
            assert_eq!(actual.pitch, *pitch, "case {case} note {idx}");
            assert_eq!(actual.velocity, *velocity, "case {case} note {idx}");
            assert_eq!(actual.channel, *channel, "case {case} note {idx}");
        }

        match (midi.tempo_bpm, expected_tempo) {
            (Some(actual), Some(expected)) => assert!(
                (actual - expected).abs() <= 1e-9,
                "case {case}: tempo {actual} vs {expected}"
            ),
            (None, None) => {}
            (actual, expected) => panic!("case {case}: tempo {actual:?} vs {expected:?}"),
        }
        assert!(
            (midi.beats - expected_beats).abs() <= 1e-9,
            "case {case}: beats {} vs {expected_beats}",
            midi.beats
        );
    }
}
