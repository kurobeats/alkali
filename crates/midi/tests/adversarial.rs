use alkali_midi::*;

fn smf(track: &[u8]) -> Vec<u8> {
    let mut out = b"MThd".to_vec();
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
fn smf_rejects_non_7bit_data_bytes() {
    // Pitch/velocity 255 used to be stored verbatim.
    let bytes = smf(&[0, 0x90, 255, 255, 0, 0x80, 255, 0, 0, 0xff, 0x2f, 0]);
    assert!(parse_smf(&bytes).is_none());
    let bytes = smf(&[0, 0xb0, 7, 200, 0, 0xff, 0x2f, 0]);
    assert!(parse_smf(&bytes).is_none());
    let bytes = smf(&[0, 0xe0, 0xff, 0xff, 0, 0xff, 0x2f, 0]);
    assert!(parse_smf(&bytes).is_none());
}

#[test]
fn smf_hanging_and_zero_length_and_overlapping_notes() {
    // No note-off: closed at track end instead of dropped.
    let midi = parse_smf(&smf(&[0, 0x90, 60, 100, 0x83, 0x60, 0xff, 0x2f, 0])).unwrap();
    assert_eq!(midi.notes.len(), 1);
    assert!((midi.notes[0].length_beats - 1.0).abs() < 0.01);
    // Zero-length gets the documented minimum.
    let midi = parse_smf(&smf(&[0, 0x90, 60, 100, 0, 0x80, 60, 0, 0, 0xff, 0x2f, 0])).unwrap();
    assert_eq!(midi.notes[0].length_beats, 0.05);
    // Overlapping same pitch: FIFO pairing.
    let midi = parse_smf(&smf(&[
        0, 0x90, 60, 100, 0, 0x90, 60, 90, 0x83, 0x60, 0x80, 60, 0, 0x83, 0x60, 0x80, 60, 0, 0,
        0xff, 0x2f, 0,
    ]))
    .unwrap();
    assert_eq!(midi.notes.len(), 2);
    assert_eq!(midi.notes[0].velocity, 100);
}

#[test]
fn smf_corrupt_headers_and_tempo() {
    assert!(parse_smf(&[]).is_none());
    assert!(parse_smf(b"MThd").is_none());
    assert!(parse_smf(&[0u8; 64]).is_none());
    // Header length shorter than the fixed fields.
    let mut bytes = smf(&[0, 0xff, 0x2f, 0]);
    bytes[7] = 2;
    assert!(parse_smf(&bytes).is_none());
    // Absurd tempo (mpqn=1 -> 60M BPM) is clamped.
    let midi = parse_smf(&smf(&[0, 0xff, 0x51, 3, 0, 0, 1, 0, 0xff, 0x2f, 0])).unwrap();
    assert!(midi.tempo_bpm.unwrap() <= 1_000.0);
}

#[test]
fn render_weird_parameters() {
    let note = Note {
        start_beat: 0.0,
        length_beats: 1.0,
        pitch: 255,
        velocity: 255,
        channel: 200,
        off_velocity: 0,
    };
    for (bpm, sr, beats) in [
        (0.0, 44_100, 4.0),
        (-120.0, 44_100, 4.0),
        (f64::NAN, 44_100, 4.0),
        (f64::INFINITY, 44_100, 4.0),
        (120.0, 0, 4.0),
        (120.0, 44_100, f64::NAN),
        (120.0, 44_100, f64::INFINITY),
        (120.0, 44_100, -4.0),
    ] {
        assert!(
            render(&[note], bpm, sr, beats).is_empty(),
            "{bpm} {sr} {beats}"
        );
    }
    // NaN/negative/huge note fields are skipped or clipped, finite out.
    let notes = [
        Note {
            start_beat: f64::NAN,
            ..note
        },
        Note {
            start_beat: -0.5,
            length_beats: 1.0,
            ..note
        },
        Note {
            start_beat: 1e300,
            length_beats: 1e300,
            ..note
        },
        Note {
            length_beats: f64::INFINITY,
            ..note
        },
        Note {
            length_beats: 0.0,
            ..note
        },
    ];
    let out = render(&notes, 120.0, 8_000, 1.0);
    assert!(out.iter().all(|s| s.is_finite()));
    assert!(render_soundfont(&notes, b"garbage", 0.0, 44_100, 1.0).is_none());
    assert!(render_soundfont(&notes, b"garbage", 120.0, 0, 1.0).is_none());
}

#[test]
fn musicxml_nan_notes_do_not_panic() {
    // Regression: sort_by(partial_cmp().unwrap()) panicked on NaN.
    let xml = notes_to_musicxml(
        &[(
            "t".into(),
            vec![
                (f32::NAN, 1.0, 60),
                (0.0, f32::INFINITY, 255),
                (1e30, 1e30, 62),
            ],
        )],
        f64::NAN,
    );
    assert!(xml.contains("<score-partwise"));
    assert!(!xml.contains("NaN"));
}

#[test]
fn audio_to_notes_weird_parameters() {
    let samples = vec![0.5f32; 8192];
    assert!(audio_to_notes(&samples, 0, 120.0).is_empty());
    assert!(audio_to_notes(&samples, 44_100, f64::NAN).is_empty());
    assert!(audio_to_notes(&samples, 44_100, 0.0).is_empty());
    assert!(audio_to_notes(&samples, u32::MAX, 120.0).is_empty());
    let nan = vec![f32::NAN; 8192];
    assert!(audio_to_notes(&nan, 44_100, 120.0).is_empty());
}

#[test]
fn clock_and_mtc_weird_values() {
    assert!(send_clock(0.0, 4).is_err());
    assert!(send_clock(f64::NAN, 4).is_err());
    assert!(send_clock(120.0, u32::MAX).is_err());
    assert!(send_mtc(u32::MAX).is_err());
    for (secs, fps) in [
        (f64::NAN, f64::NAN),
        (f64::INFINITY, f64::INFINITY),
        (-1.0, -25.0),
        (1e300, 1e300),
    ] {
        let _ = mtc_quarter_frame(secs, fps, 255);
        let _ = mtc_full_frame(secs, fps);
    }
    assert_eq!(mtc_rate_code(f64::NAN), 1);
    assert_eq!(clock_ticks_due(f64::NAN), 0);
}
