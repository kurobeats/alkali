use alkali_midi::{render, Note};

fn note(start_beat: f64, length_beats: f64, pitch: u8, velocity: u8, channel: u8) -> Note {
    Note {
        start_beat,
        length_beats,
        pitch,
        velocity,
        channel,
        off_velocity: 0,
    }
}

fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0f32, |max, s| max.max(s.abs()))
}

#[test]
fn render_frame_count_follows_beats_bpm_and_rate() {
    let empty: [Note; 0] = [];

    let audio = render(&empty, 120.0, 48_000, 2.0);
    assert_eq!(audio.len(), 48_000 * 2);

    let slow = render(&empty, 60.0, 48_000, 2.0);
    assert_eq!(slow.len(), 96_000 * 2);

    assert!(render(&empty, 120.0, 44_100, 0.0).is_empty());
}

#[test]
fn render_without_notes_is_silence() {
    let audio = render(&[], 120.0, 44_100, 1.0);
    assert_eq!(audio.len(), 44_100);
    assert!(audio.iter().all(|&sample| sample == 0.0));
}

#[test]
fn render_velocity_scales_amplitude_linearly() {
    let full = render(&[note(0.0, 0.25, 69, 127, 0)], 120.0, 8_000, 0.5);
    let soft = render(&[note(0.0, 0.25, 69, 64, 0)], 120.0, 8_000, 0.5);

    assert_eq!(full.len(), soft.len());
    let full_peak = peak(&full);
    let soft_peak = peak(&soft);
    assert!(full_peak > 0.0, "rendered note must be audible");
    assert!(soft_peak > 0.0, "rendered note must be audible");
    let expected = 64.0 / 127.0;
    assert!(
        ((soft_peak / full_peak) - expected).abs() < 1e-5,
        "ratio {}, expected {expected}",
        soft_peak / full_peak
    );
}

#[test]
fn render_truncates_long_notes_at_total_length() {
    // 60 BPM at 1 kHz => 1000 frames per beat; total 1 beat => 1000 frames.
    let audio = render(&[note(0.0, 2.0, 60, 100, 0)], 60.0, 1_000, 1.0);

    assert_eq!(audio.len(), 1_000 * 2);
    assert!(
        audio[1_800..].iter().any(|s| s.abs() > 0.0),
        "note should still sound near the end of the buffer"
    );
}

#[test]
fn render_leaves_silent_tail_after_note_ends() {
    // 0.1 beat = 100 frames; output is 1000 frames.
    let audio = render(&[note(0.0, 0.1, 60, 100, 0)], 60.0, 1_000, 1.0);

    assert_eq!(audio.len(), 1_000 * 2);
    assert!(audio[..200].iter().any(|s| s.abs() > 0.0));
    assert!(
        audio[200..].iter().all(|&s| s == 0.0),
        "frames after the note must be silent"
    );
}

#[test]
fn render_ignores_notes_starting_at_or_past_total_beats() {
    let at_end = render(&[note(1.0, 0.5, 60, 100, 0)], 60.0, 1_000, 1.0);
    assert_eq!(at_end.len(), 1_000 * 2);
    assert!(at_end.iter().all(|&s| s == 0.0));

    let past_end = render(&[note(5.0, 0.5, 60, 100, 0)], 60.0, 1_000, 1.0);
    assert_eq!(past_end.len(), 1_000 * 2);
    assert!(past_end.iter().all(|&s| s == 0.0));
}

#[test]
fn render_sums_polyphonic_notes() {
    let a = note(0.0, 0.25, 60, 100, 0);
    let b = note(0.0, 0.25, 67, 100, 0);

    let solo_a = render(&[a], 120.0, 8_000, 0.5);
    let solo_b = render(&[b], 120.0, 8_000, 0.5);
    let both = render(&[a, b], 120.0, 8_000, 0.5);

    assert_eq!(solo_a.len(), 4_000);
    assert_eq!(solo_b.len(), 4_000);
    assert_eq!(both.len(), 4_000);
    assert!(peak(&both) > 0.0);
    for i in 0..both.len() {
        let expected = solo_a[i] + solo_b[i];
        assert!(
            (both[i] - expected).abs() < 1e-6,
            "sample {i}: {} != {expected}",
            both[i]
        );
    }
}

#[test]
fn render_channel_9_drums_are_non_silent() {
    let kick = render(&[note(0.0, 0.25, 36, 120, 9)], 120.0, 8_000, 0.5);
    assert!(peak(&kick) > 0.01, "low drum hit must be audible");

    let hat = render(&[note(0.0, 0.25, 42, 120, 9)], 120.0, 8_000, 0.5);
    assert!(peak(&hat) > 0.01, "noise drum hit must be audible");
}

#[test]
fn render_bpm_controls_duration() {
    let rate = 44_100;

    let fast = render(&[], 120.0, rate, 2.0);
    let slow = render(&[], 60.0, rate, 2.0);

    assert_eq!(
        fast.len(),
        ((2.0 * 60.0 / 120.0 * rate as f64) as usize) * 2
    );
    assert_eq!(slow.len(), fast.len() * 2);
}

#[test]
fn render_respects_channel_drums_vs_melodic() {
    // Same pitch/velocity: channel 9 (drums) renders a short hit,
    // a melodic channel sustains, so their samples must differ and
    // the drum hit must decay faster.
    let melodic = render(&[note(0.0, 2.0, 36, 127, 0)], 120.0, 44_100, 2.0);
    let drums = render(&[note(0.0, 2.0, 36, 127, 9)], 120.0, 44_100, 2.0);
    assert_ne!(melodic, drums);
    let tail = |v: &[f32]| v[v.len() / 2..].iter().fold(0.0f32, |m, s| m.max(s.abs()));
    assert!(
        tail(&drums) < tail(&melodic),
        "drum tail {} vs melodic {}",
        tail(&drums),
        tail(&melodic)
    );
}
