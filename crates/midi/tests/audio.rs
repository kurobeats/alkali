use alkali_midi::audio_to_notes;

fn stereo_sine(freq: f32, seconds: f32, sample_rate: u32, amplitude: f32) -> Vec<f32> {
    let frames = (seconds * sample_rate as f32) as usize;
    let mut out = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let t = i as f32 / sample_rate as f32;
        let sample = (std::f32::consts::TAU * freq * t).sin() * amplitude;
        out.push(sample);
        out.push(sample);
    }
    out
}

#[test]
fn audio_to_notes_returns_empty_for_silence_and_short_input() {
    let silence = vec![0.0f32; 44_100 * 2];
    assert!(audio_to_notes(&silence, 44_100, 120.0).is_empty());
    assert!(audio_to_notes(&[], 44_100, 120.0).is_empty());

    // Shorter than one analysis window.
    let tiny_signal = vec![0.5f32; 100 * 2];
    assert!(audio_to_notes(&tiny_signal, 44_100, 120.0).is_empty());
}

#[test]
fn audio_to_notes_detects_a440_and_merges_contiguous_frames() {
    let samples = stereo_sine(440.0, 1.0, 44_100, 0.5);
    let notes = audio_to_notes(&samples, 44_100, 120.0);

    assert_eq!(notes.len(), 1, "contiguous frames must merge: {notes:?}");
    let (start, len, pitch) = notes[0];
    assert_eq!(pitch, 69);
    assert_eq!(start, 0.0);
    assert!(
        (len - 1.95).abs() < 0.05,
        "one second at 120 BPM is two beats; 42 analysis hops span about 1.95, got {len}"
    );
}

#[test]
fn audio_to_notes_detects_a220_as_note_57() {
    let samples = stereo_sine(220.0, 1.0, 44_100, 0.5);
    let notes = audio_to_notes(&samples, 44_100, 120.0);

    assert_eq!(notes.len(), 1, "expected one merged note: {notes:?}");
    assert_eq!(notes[0].2, 57);
}

#[test]
fn audio_to_notes_ignores_signal_below_rms_threshold() {
    let quiet = stereo_sine(440.0, 1.0, 44_100, 0.01);
    assert!(audio_to_notes(&quiet, 44_100, 120.0).is_empty());

    // Amplitude 0.02 has RMS 0.0141, still below the 0.02 gate.
    let just_quiet = stereo_sine(440.0, 1.0, 44_100, 0.02);
    assert!(audio_to_notes(&just_quiet, 44_100, 120.0).is_empty());
}

#[test]
fn audio_to_notes_beat_timing_is_plausible_and_scales_with_bpm() {
    let samples = stereo_sine(440.0, 1.0, 44_100, 0.5);

    let at_120 = audio_to_notes(&samples, 44_100, 120.0);
    let at_60 = audio_to_notes(&samples, 44_100, 60.0);

    assert_eq!(at_120.len(), 1);
    assert_eq!(at_60.len(), 1);
    let (start_120, len_120, pitch_120) = at_120[0];
    let (start_60, len_60, pitch_60) = at_60[0];

    assert_eq!(pitch_120, 69);
    assert_eq!(pitch_60, 69);
    assert_eq!(start_120, 0.0);
    assert_eq!(start_60, 0.0);
    assert!(len_120 > 0.0 && len_120 < 2.0, "120 BPM length {len_120}");
    assert!(len_60 > 0.0 && len_60 < 1.0, "60 BPM length {len_60}");
    assert!(
        (len_120 - len_60 * 2.0).abs() < 1e-4,
        "halving BPM should double beat length: {len_120} vs {len_60}"
    );
}
